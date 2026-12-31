// Row caps are the shared module's (html/shared/parts.js, #108): the split, the label, the row
// markup and the expansion memory — one implementation with the classic page.
import { capSplit, capLabel, preLines, toLineOf, numRowsHtml, diffRowsHtml, capOpenHas, contextReportHtml } from "./shared/parts.js";
import { blockIds } from "./shared/block-moves.js";
import { recordText, splitQuery, stripTags } from "./shared/search.js";
// A head's state is the shared module's reading of its chips (#117, shared/tool-head.js): the
// display name, failed / running / completed from the words the server writes, and the exit
// code and duration as facts — one vocabulary with the classic page's chips.
import { displayName, toolHead, stateLabel } from "./shared/tool-head.js";
import { inboxOf, relayOf } from "./shared/inbox.js";
import { svg } from "./icons.js";

export const escapeText = value => String(value ?? "").replace(/[&<>"']/g, ch => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[ch]);

// Character references preserve CR through HTML parser newline normalization.
export const literalText = value => escapeText(value).replace(/\r/g, "&#13;");

/** The address a record's Copy link copies (#s772): `chosen`, the host's answer, where the host
 *  gave one (`undefined` where it did not ask); else the page's own address, `page`, with the
 *  record's id as its hash, which is the record's link on the monitor's page. Only an http(s) address
 *  is a link: anything else (the native app's own scheme, an answer that is no address, a host's
 *  null) is null, nothing to copy. */
export function recordLink(page, record, chosen) {
  if (chosen === null) return null;
  try {
    const url = new URL(chosen === undefined ? page : String(chosen));
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (chosen === undefined) url.hash = String(record);
    return url.href;
  } catch { return null; }
}

/** An agent's name as the shell writes it: the session list's heads and the session view's top bar
 *  and runtime rows read the same one. */
export const agentName = id => ({ claude: "Claude Code", codex: "Codex", qoder: "Qoder", qoderwork: "QoderWork", qwenwork: "Qwenwork", antigravity: "Antigravity" })[id] || id;

/** The hue (0–359) another session's messages are drawn in (#s138): FNV-1a over the sender's
 *  name, so a sender keeps its colour in every session and on every machine, and two senders are
 *  told apart at a glance. The card and its Turns pane row take the same one. */
export function peerHue(name) {
  let h = 0x811c9dc5;
  for (const ch of String(name ?? "")) {
    h ^= ch.codePointAt(0);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h % 360;
}

/** A peer turn's label with its sender's name taken off the front (#s138): the Turns pane draws
 *  the name as a chip of its own, so the label goes on from what was said. */
export function peerLabelRest(label, from) {
  const text = String(label ?? "");
  const name = String(from ?? "");
  if (!name || !text.startsWith(name)) return text;
  return text.slice(name.length).replace(/^[:：,\s]+/, "") || text;
}

/** Validate the complete additive v1 contract; unsupported data uses ordinary body parts. */
export function replyContext(record) {
  const value = record?.reply_context;
  const object = v => v !== null && typeof v === "object" && !Array.isArray(v);
  const keys = (v, allowed) => Object.keys(v).every(key => allowed.includes(key));
  const text = v => typeof v === "string" && v.length > 0;
  if (!object(value) || !keys(value, ["version", "items", "request", "context"]) ||
      value.version !== 1 || !Array.isArray(value.items) || !value.items.length ||
      (Object.hasOwn(value, "request") && !text(value.request)) ||
      (Object.hasOwn(value, "context") && typeof value.context !== "string")) return null;
  for (const item of value.items) {
    if (!object(item) || !keys(item, ["quote", "response"]) || !text(item.quote)) return null;
    if (Object.hasOwn(item, "response")) {
      const response = item.response;
      if (!object(response) || !keys(response, ["kind", "text"]) ||
          !["comment", "following_text"].includes(response.kind) || !text(response.text)) return null;
    }
  }
  return value;
}

/** Reuse the page's Markdown quotation and paragraph styles; selections stay literal. */
export function replyHtml(context) {
  return `<section class="quoted-reply" aria-label="Reply to selected text">${context.items.map(item =>
    `<div class="reply-item"><blockquote class="reply-quote" aria-label="Selected earlier text">${literalText(item.quote)}</blockquote>${item.response ? `<p class="reply-response" data-response-kind="${item.response.kind}">${literalText(item.response.text)}</p>` : ""}</div>`
  ).join("")}${context.context ? `<p class="reply-context">${literalText(context.context)}</p>` : ""}${context.request ? `<p class="reply-request">${literalText(context.request)}</p>` : ""}</section>`;
}

// A record's searchable text is what a reader can see of it (#111, shared/search.js): heads and
// body parts, nested records included — not its JSON, whose field names matched every record.
const APP_CTX = { root: "ctx-report", head: "ctx-head", table: "ctx-table", num: "ctx-num", track: "ctx-track" };

/** App-shell search indexes the displayed quotation pairs, with the user's scope unchanged. */
export function recordForSearch(record) {
  const reply = record?.kind === "user" && replyContext(record);
  if (!reply) return record;
  const texts = [...reply.items.flatMap(item => [item.quote, item.response?.text || ""]), reply.context || "", reply.request || ""];
  return { ...record, body: texts.filter(Boolean).map(x => ({ p: "pre", x })) };
}
export const plainText = record => recordText(recordForSearch(record), stripTags).replace(/\s+/g, " ").trim();

/** What to put in a session's search box to look for `words` as they are (#s1437): a leading `:` goes in
 *  front of words the box would read as a filter there (`ua:`). */
export function plainQuery(words) {
  const text = String(words ?? "").trim(), read = splitQuery(text);
  return read.set || read.needle !== text ? `:${text}` : text;
}

/** The user-turn index the reader is AT: the last user turn at or before the unit `atKey`
 *  (the unit at the viewport top), or -1 when none is. DOM-free — the outline's focus (#52)
 *  and the `]`/`[` stepping share it, so the pane and the keys agree on "the current turn". */
export function currentTurnIndex(units = [], atKey = null) {
  const at = atKey == null ? -1 : units.findIndex(unit => unit.key === atKey);
  let current = -1;
  let turn = -1;
  for (let i = 0; i < units.length; i++) {
    if (units[i].type !== "user") continue;
    turn++;
    if (i <= at) current = turn;
    else break;
  }
  return current;
}

export function taskStatus(value) {
  const status = String(value || "pending").replace(/[\s-]+/g, "_").toLowerCase();
  if (status === "completed" || status === "done") return "completed";
  if (status === "inprogress" || status === "in_progress" || status === "running") return "in_progress";
  return "pending";
}

// Task meta deliberately carries current state, not a transcript position. Resolve each row to
// the latest record that actually mentions its stable subject/id so Outline navigation remains
// useful without inventing a second backend contract. Plan snapshots commonly resolve several
// rows to the same TodoWrite/update_plan result; that is the honest source record for all of them.
export function taskRecordTargets(tasks = [], records = []) {
  const unresolved = tasks.map((task, index) => ({
    key: String(task.id ?? index),
    subject: String(task.subject || task.title || "").trim().toLowerCase(),
    id: String(task.id ?? "").trim().toLowerCase()
  }));
  const targets = new Map();
  for (let recordIndex = records.length - 1; recordIndex >= 0 && targets.size < unresolved.length; recordIndex--) {
    const record = records[recordIndex];
    const name = String(record?.head?.name || record?.tool || "").toLowerCase();
    if (record?.kind !== "task" && record?.kind !== "tool" && !/task|todo|plan|goal/.test(name)) continue;
    const text = plainText(record).toLowerCase();
    for (const task of unresolved) {
      if (targets.has(task.key)) continue;
      const subjectHit = task.subject && text.includes(task.subject);
      const idHit = task.id && new RegExp(`(?:^|[^a-z0-9])#${task.id.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?:$|[^a-z0-9])`, "i").test(text);
      if (subjectHit || idHit) targets.set(task.key, recordIndex);
    }
  }
  return targets;
}

export function agentRecordTargets(agents = [], records = []) {
  const wanted = new Set(agents.map(agent => String(agent.id || "")).filter(Boolean));
  const targets = new Map();
  const visit = (record, recordIndex) => {
    if (!record || typeof record !== "object") return;
    const head = record.head || {};
    let child = String(head.child_id || "");
    if (!child && head.child) {
      try { child = new URL(String(head.child), "http://monitor.local/").searchParams.get("session") || ""; }
      catch (_) { child = ""; }
    }
    if (wanted.has(child) && !targets.has(child)) targets.set(child, recordIndex);
    for (const part of record.body || []) if (part?.p === "blocks") for (const item of part.items || []) visit(item, recordIndex);
  };
  records.forEach(visit);
  return targets;
}

// The tool renderers, by record kind. This is the ONE hand-written kind list left in this
// file, and the #174 contract check holds it against `BlockKind::html()` in both directions:
// every emitted kind must reach a renderer, and no member here may name a kind the emitter
// cannot produce.
//
// A second Set, `processKinds`, sat under it and was deleted for #174: eighteen strings, every
// one of them either matched by an explicit branch above or by `toolKinds`, or — `system`,
// `context`, `record`, `file`, `task` — a kind `BlockKind::html()` cannot emit at all. It had
// drifted with a traceable cause: `context` and `task` are RENDERER names, not kinds
// (`compaction` → the "context" renderer), so it was assembled from the wrong side of the
// mapping. Nothing else read it, and no record reaching `viewRecord` is built anywhere but
// from the server stream — every `kind:` literal in this UI belongs to another domain
// (navigator rows, consent outcomes, task chips, `head.interaction`). `"fallback"` below stays
// reachable for a kind nobody has taught the shell, which is what gives the contract check
// its teeth.
const toolKinds = new Set(["bash", "read", "write", "edit", "skill", "tool"]);

// The tasks pane's order (#56): three groups — completed, running, pending — and anything the
// status vocabulary does not know last, each group by id: numeric ids as numbers (2 before 10),
// taskq's plain ids before the user tier's `u12`, non-numeric ids after both by their text, and
// ties by the order the record stream carried them. Pure, so the contract pins it.
const TASK_GROUPS = Object.freeze([
  { key: "completed", label: "Completed" },
  { key: "in_progress", label: "Running" },
  { key: "pending", label: "Pending" },
  { key: "other", label: "Other" },
]);

export function taskGroupKey(status) {
  const s = String(status ?? "pending").replace(/[\s-]+/g, "_").toLowerCase();
  if (s === "completed" || s === "done") return "completed";
  if (s === "inprogress" || s === "in_progress" || s === "running") return "in_progress";
  if (s === "pending" || s === "") return "pending";
  return "other";
}

function taskIdKey(id) {
  const m = /^(u?)(\d+)$/i.exec(String(id ?? "").trim());
  return m ? [0, m[1] ? 1 : 0, Number(m[2]), ""] : [1, 0, 0, String(id ?? "")];
}

function compareIds(a, b) {
  const ka = taskIdKey(a), kb = taskIdKey(b);
  for (let i = 0; i < 3; i++) if (ka[i] !== kb[i]) return ka[i] - kb[i];
  return ka[3] < kb[3] ? -1 : ka[3] > kb[3] ? 1 : 0;
}

/** The tasks as `{ task, index }` rows (the stream's index kept for the record targets), in
 *  the pane's order. */
export function taskOrder(tasks = []) {
  const rank = Object.fromEntries(TASK_GROUPS.map((g, i) => [g.key, i]));
  return tasks
    .map((task, index) => ({ task, index, group: taskGroupKey(task?.status) }))
    .sort((a, b) => rank[a.group] - rank[b.group] || compareIds(a.task?.id, b.task?.id) || a.index - b.index);
}

/** The non-empty groups, in order, each with its rows. */
export function taskGroups(tasks = []) {
  const rows = taskOrder(tasks);
  return TASK_GROUPS.map(g => ({ ...g, rows: rows.filter(r => r.group === g.key) })).filter(g => g.rows.length);
}

/** Where the tasks pane should center (#57), over the rows `taskOrder` produced: the middle of
 *  the running run when there is one; otherwise the boundary between the completed rows and
 *  the rest — the first row after the completed ones, by its top edge — so a reader sees what
 *  is done above and what waits below. All done → the last row's bottom; all pending → the
 *  first row's top; no rows → null. `edge` says which edge of the row goes to the center. */
export function taskCenterTarget(rows = []) {
  if (!rows.length) return null;
  const running = rows.map((r, i) => (r.group === "in_progress" ? i : -1)).filter(i => i >= 0);
  if (running.length) return { index: running[Math.floor((running.length - 1) / 2)], edge: "middle", why: "running" };
  const firstOpen = rows.findIndex(r => r.group !== "completed");
  if (firstOpen < 0) return { index: rows.length - 1, edge: "bottom", why: "all-done" };
  if (firstOpen === 0) return { index: 0, edge: "top", why: "all-pending" };
  return { index: firstOpen, edge: "top", why: "boundary" };
}

/** What a task's details popover shows (#60), from the meta record's task and the record index
 *  where its status was last recorded (null when the stream did not keep it). The description
 *  is split into paragraphs on blank lines — the meta record carries it as text, not markup. */
export function taskDetails(task = {}, target = null) {
  const status = taskGroupKey(task.status);
  const label = { completed: "Completed", in_progress: "Running", pending: "Pending", other: String(task.status || "unknown") }[status];
  const text = String(task.description || "").trim();
  const paragraphs = text ? text.split(/\n\s*\n/).map(p => p.replace(/\s*\n\s*/g, " ").trim()).filter(Boolean) : [];
  return {
    id: String(task.id ?? ""),
    subject: String(task.subject || task.title || "").trim() || `Task ${task.id ?? ""}`.trim(),
    status, label,
    activeForm: String(task.active_form || task.activeForm || "").trim(),
    paragraphs,
    blockedBy: Array.isArray(task.blocked_by) ? task.blocked_by.map(String) : Array.isArray(task.blockedBy) ? task.blockedBy.map(String) : [],
    blocks: Array.isArray(task.blocks) ? task.blocks.map(String) : [],
    target: target == null ? null : Number(target),
  };
}

/** The session's published artifacts (#78), as the classic page's `collectArtifacts` groups
 *  them: one entry per URL — the stable identity; a republish keeps it — in first-seen order,
 *  with how many times it was published, the latest name / icon / description, and the index
 *  of the record that published it last. Walks nested blocks the way the classic page does.
 *  `owed` is the turn index's list of what the records still coming published (#s276), each with
 *  its record (`at`), in order: they come first in the session. */
export function artifactRoster(records = [], owed = [], start = 0) {
  const by = new Map();
  const add = (a, at) => {
    const e = by.get(a.url) || { url: a.url, count: 0, name: "", icon: "", desc: "", at };
    e.count += 1;
    e.name = a.name || e.name;
    e.icon = a.icon || e.icon;
    e.desc = a.desc || e.desc;
    e.at = at;
    by.set(a.url, e);
  };
  for (const a of owed || []) if (a && a.url) add(a, a.at);
  const scan = (block, at) => {
    const a = block?.head?.artifact;
    if (a && a.url) add(a, at);
    for (const part of block?.body || []) if (part.p === "blocks") for (const item of part.items || []) scan(item, at);
  };
  // `start`: while the index answers for the records below it (#s277, a head filled in any order),
  // only those at or above it are scanned — never both for one record.
  records.forEach((record, i) => { if (i >= start) scan(record, i); });
  return [...by.values()];
}

/** Tokens as the usage panel writes them (the html crate's `human_tokens`): 0, 999, 8.6K,
 *  594.7K, 1.20M. */
export function humanTokens(n) {
  const v = Number(n) || 0;
  if (v === 0) return "0";
  if (v >= 1e6) return `${(v / 1e6).toFixed(2)}M`;
  if (v >= 1e3) return `${(v / 1e3).toFixed(1)}K`;
  return String(v);
}

/** #s828: the causes a compaction's head may name (`compact_cause`), as the tick's title words them. */
const COMPACT_CAUSES = Object.freeze({ away: "while the person was away", cache: "after the prompt cache expired" });
/** What the turns pane draws for a compaction record (#86): a glyph for how it happened —
 *  automatic (the context filled) or by hand (`/compact`) — its tooltip, and the context size
 *  from → to when the record knows both. No prose. */
export function compactionTick(head = {}) {
  const manual = head.compact_trigger === "manual";
  const pre = Number(head.compact_pre) || 0, post = Number(head.compact_post) || 0;
  // #s828: an automatic compaction the client ran for another reason than a full context says
  // which, from the cause its notice named; "the context filled" is said only where none did.
  const why = !manual && Object.hasOwn(COMPACT_CAUSES, head.compact_cause) ? COMPACT_CAUSES[head.compact_cause] : "";
  return {
    trigger: manual ? "manual" : "auto",
    glyph: manual ? "✂" : "⟳",
    title: manual ? "Compacted by hand (/compact)" : why ? `Compacted automatically ${why}` : "Compacted automatically — the context filled",
    sizes: pre > 0 && post > 0 ? `${humanTokens(pre)} → ${humanTokens(post)}` : "",
  };
}

/** #s754: what the turns pane draws for a notice from agent-accounts: the tool's glyph and the
 *  notice's kind (moved, wait, …) in the place a compaction keeps its sizes, its headline the
 *  tooltip. */
export function noticeTick(notice = {}) {
  return {
    glyph: "⚇",
    title: notice.headline || "A notice from agent-accounts",
    sizes: String(notice.kind || "notice").replace(/-/g, " "),
    what: "notice",
  };
}

export function viewRecord(record) {
  const head = record.head || {};
  if (record.kind === "user") {
    const reply = replyContext(record);
    // #s272: a relayed message from the person, verified — what the relay says of it rides along.
    return { t: "user", id: record.id, html: reply ? replyHtml(reply) : partsHtml(record.body), reply, inbox: inboxOf(record), markdown: true, source: record };
  }
  // Another session's message (#s79): a turn like a prompt (so the Turns pane and the sticky strip
  // count it), drawn as its own card and never as the person's bubble.
  if (record.kind === "peer") return { t: "user", id: record.id, html: partsHtml(record.body), markdown: true, source: record, peer: { from: head.from || "another session", mode: head.mode || "", ...(relayOf(head) ? { relay: relayOf(head) } : {}) } };
  if (record.kind === "assistant") return { t: "assistant", id: record.id, phase: record.phase || "unknown", presentation: head.presentation || "", html: partsHtml(record.body), markdown: true, source: record };
  if (record.kind === "think") return rendererRecord(record, "thinking", "Thinking");
  if (record.kind === "act") return rendererRecord(record, "activity", "Activity");
  if (record.kind === "agent") return rendererRecord(record, "agent", head.name || head.badge || "Agent");
  if (record.kind === "queue") return rendererRecord(record, "queue", "Queued input");
  if (record.kind === "attachment") {
    // #254: a pointer's one line reads `ref  packages/core/test/renames.test.ts` — the KIND as
    // the title (the reason the transcript recorded, which the classic page has always shown)
    // and the path as the target, which `targetHtml` renders clickable. A real attachment keeps
    // its filename title and its card.
    // #254 gave a POINTER the shape a reader can read — the kind as the title, the path as the
    // target, which `targetHtml` renders clickable. #261 found the other half still broken: an
    // attachment that KEPT its bytes took the FILENAME as its title and left the target empty,
    // so the files a compaction puts back into context drew as five naked paths with no word
    // saying what they were, each measured 92px wider than the card it sat in. The head is the
    // same either way — what a record IS does not depend on whether it kept its content — and
    // only the body still turns on `isPointerAttachment` (components.js).
    // #s296: `edited` is the client telling the model a file changed on disk, not an edit.
    const view = rendererRecord(record, "attachment", head.att_kind === "edited" ? "changed on disk" : head.att_kind || "file");
    // `att_name` first: the adapter already puts the DISPLAY path there (`displayPath`), which
    // is what a reader wants to see; the absolute path is the fallback when there is no name.
    view.summary = head.att_name || head.att_path || "";
    return view;
  }
  if (record.kind === "compaction") return rendererRecord(record, "context", "Context compacted");
  // #s754: a notice from agent-accounts is a step like a compaction, never the person's turn: one
  // line headed by the tool and what the notice says, its notes, quotes and asks folded under it.
  if (record.kind === "notice") return rendererRecord(record, "notice", "agent-accounts");
  // A slash command is the user speaking (#113, the classic page's turn card): a user view with
  // the command's badge, its argument preview and the `N lines` chip as the head module reads it.
  if (record.kind === "command") return { t: "user", id: record.id, html: partsHtml(record.body), markdown: true, source: record, command: { name: String(head.badge || head.name || "command").replace(/^\//, ""), preview: head.preview || "", lines: toolHead(head).lines != null ? `${toolHead(head).lines} lines` : "" } };
  if (record.kind === "task") return rendererRecord(record, "task", head.name || "Task");
  if (toolKinds.has(record.kind)) return rendererRecord(record, record.kind, head.name || record.tool || record.kind);
  return rendererRecord(record, "fallback", `Unknown · ${record.kind || "record"}`);
}

/** The chip classes a head draws in its badge column (components.js `changeBadgeHtml`) rather
 *  than its state pill, which a phone hides: a change's counts (#s23), the sandbox mark (#s381),
 *  a failure its exit code hid (#s827), and how long the call waited before it ran (#s1107), a
 *  muted note drawn last, in whatever room the head has left once its command has all it would
 *  have without it, and hidden with the pill and its time at 620px or less. */
export const BADGE_CLASSES = new Set(["add", "del", "sandbox", "hiddenfail", "wait"]);

/** The failed calls among `views` and every record nested in them (#s1054), in document order:
 *  `{id, word}` each, the word the call's own pill shows (failed, killed, declined, blocked,
 *  cancelled). A call is red on its own row only, and a folded run or Agent process hides that row,
 *  so a session reading Done gave no sign that a command inside it had failed; the heads that fold
 *  them, and the Turns pane, count these. Read off `toolHead` through `view.error`, never off text. */
export function failedCalls(views) {
  const calls = [];
  const walk = view => {
    if (!view) return;
    if (view.error && view.id) calls.push({ id: view.id, word: view.word || "failed" });
    for (const child of view.children || []) walk(child);
  };
  for (const view of views || []) walk(view);
  return calls;
}

/** `failedCalls` as words: each call's own word with its count, in the order they first appear
 *  ("2 failed · 1 declined"), so a count never calls a declined call failed. Empty for none. */
export function failureTally(calls) {
  const counts = new Map();
  for (const { word } of calls || []) counts.set(word, (counts.get(word) || 0) + 1);
  return [...counts].map(([word, n]) => `${n} ${word}`).join(" · ");
}

function rendererRecord(record, renderer, name) {
  const head = record.head || {};
  const children = [];
  for (const part of record.body || []) if (part.p === "blocks") for (const item of part.items || []) children.push(viewRecord(item));
  // No pattern match over chip text: the head module says what the chips mean, and a chipless
  // head keeps its renderer's own word (state null → "reasoning" for a thinking). A head says
  // nothing about liveness — an async spawn's chip reads "launched" long after it finished —
  // so `running` stays false here until a record carries a real in-flight signal.
  // #s23: a change's `+N` / `−N` chips are its BADGE (components.js `changeBadgeHtml`), never
  // part of the state pill — a phone hides the pill, and a count is not a state.
  const allChips = Array.isArray(head.chips) ? head.chips : [];
  // #s381: a command that ran outside the sandbox wears its mark in the same badge column, and
  // #s827 one whose output reported a failure its exit code hid.
  // #s1107: the wait note last, after the badges, in the room the command leaves.
  const change = allChips.filter(c => c && BADGE_CLASSES.has(c.c)).sort((a, b) => (a.c === "wait") - (b.c === "wait"));
  const th = toolHead(change.length ? { ...head, chips: allChips.filter(c => !change.includes(c)) } : head);
  // #s1054: the calls nested in it that failed, counted on its head ahead of the other badges, so a
  // folded run says so: its rows, the only place a failure was drawn, are hidden while it is shut.
  const failed = failedCalls(children);
  return {
    t: renderer === "thinking" ? "thinking" : renderer === "activity" ? "activity" : renderer === "task" ? "task" : renderer === "agent" ? "agent" : "tool",
    renderer, id: record.id, name: displayName(name), summary: head.target || head.preview || head.summary || "",
    state: th.state, error: th.failed, running: false, duration: th.duration, exit: th.exit, pill: stateLabel(th),
    // #s628: a failure's own word, which a narrow row keeps for a call stopped before it ran.
    word: th.state === "failed" ? th.status || "failed" : "",
    change: [...(failed.length ? [{ kind: "failcount", text: failureTally(failed), ids: failed.map(call => call.id) }] : []), ...change.map(c => ({ kind: c.c, text: c.x }))],
    html: partsHtml((record.body || []).filter(p => p.p !== "blocks")), raw: record,
    parts: (record.body || []).filter(p => p.p !== "blocks"),
    path: head.path || head.att_path,
    revealSig: head.sig || head.att_sig,
    fileSig: head.fsig || head.att_fsig,
    // #275: every file a send delivered, `{path, sig, fsig}` each — the head can name only one.
    files: Array.isArray(head.files) ? head.files : [],
    // A BARE result (#122): a `tool_result` with no call before it. The server names it
    // `Result` with the first 70 characters as its target and writes no `tool` field — only a
    // tool CALL carries that — so its body wears the ⎿ gutter, as the classic page draws it.
    bare: record.kind === "tool" && !record.tool,
    attachment: record.kind === "attachment" ? head : null,
    interaction: head.interaction || null,
    childId: head.child_id || childFrom(head.child), children,
    // The run a workflow call launched (#38/#119): a STATIC fact of the call, so it is safe in
    // a cached record — the run's MEMBERS ride the meta and are attached at render time. It is a
    // RECORD field, not a head field (mod.rs writes it into the record object; the classic page
    // reads `b.run`) — reading it off the head found nothing on either path.
    run: record.run ? String(record.run) : "",
  };
}

function childFrom(value) {
  if (!value) return "";
  try { return new URL(value, location.href).searchParams.get("session") || ""; }
  catch (_) { return ""; }
}

const APP_ROWS = { row: "line", gut: "ln", mark: "mark", code: "codecell", add: "add", del: "del" };
const APP_MARKS = { add: "+", del: "−", ctx: "" };

/** Body parts → HTML. With a record id and the reader state, `pre`/`num`/`diff` parts honour
 *  the server's cap: the first rows show, the rest wait behind "⋯ N more lines · to line M"
 *  unless this expander was opened before (`state.capOpen`, keyed by record and ordinal). */
export function partsHtml(parts = [], recordId = "", state = null) {
  let ordinal = 0;
  const capped = (items, cap, build, toLine) => {
    const split = capSplit(items, cap);
    if (!split.hidden.length) return { shown: build(split.shown), hidden: "", button: "" };
    const ord = ordinal++;
    const key = `${recordId}:${ord}`;
    const opened = !!(state?.capOpen && capOpenHas(state.capOpen, recordId, ord));
    return {
      shown: build(split.shown),
      hidden: `<div class="cap-more ${opened ? "shown" : ""}" data-cap-id="${escapeText(key)}">${build(split.hidden)}</div>`,
      button: opened ? "" : `<button type="button" class="cap-more-btn" data-cap-more="${escapeText(key)}" data-cap-record="${escapeText(recordId)}" data-cap-ord="${ord}" data-cap-lines="${split.hidden.length}" title="${escapeText(capLabel(split.hidden.length, toLine))}">${capWords(capLabel(split.hidden.length, toLine))}</button>`
    };
  };
  return parts.map(part => {
    if (!part || typeof part !== "object") return `<pre class="fallback-raw">${escapeText(part)}</pre>`;
    if (part.p === "md" || part.p === "think") return part.h || "";
    if (part.p === "pre" && part.cap) {
      const cut = capped(preLines(part.x), part.cap, lines => `<pre>${escapeText(lines.join("\n"))}</pre>`, null);
      return cut.shown + cut.hidden + cut.button;
    }
    if (part.p === "pre" || part.p === "raw") return `<pre>${escapeText(part.x || "")}</pre>`;
    // `/context` renders as a report, from the shape the server parsed (#235).
    if (part.p === "ctx") return contextReportHtml(part, APP_CTX);
    if (part.p === "note") {
      // #s28: a file a shell command changed leads its note as an offered path, the click the
      // shell's every other path takes (components.js `[data-reference-path]`).
      const file = part.file, text = part.x || "";
      if (file?.path && file.name && text.startsWith(file.name)) {
        const link = `<span class="renderer-note-file" data-reference-path="${escapeText(file.path)}" data-reference-fsig="${escapeText(file.fsig || "")}" data-reference-sig="${escapeText(file.sig || "")}" title="${escapeText(file.path)}">${escapeText(file.name)}</span>`;
        return `<div class="renderer-note"><p>${link}${escapeText(text.slice(file.name.length))}</p></div>`;
      }
      return `<div class="renderer-note"><p>${escapeText(text)}</p></div>`;
    }
    if (part.p === "num" || part.p === "diff") return codeRows(part, capped, recordId, state);
    if (part.p === "blocks") return "";
    return `<div class="renderer-fallback"><div class="renderer-fallback-row"><span>unknown part</span><code>${escapeText(JSON.stringify(part))}</code></div></div>`;
  }).join("");
}

/** An expander's words, with the range in a span of its own (#s8): "⋯ 16 more lines" stays on a
 *  phone and " · to line 180" goes, rather than the whole label wrapping into a two-line pill. */
function capWords(label) {
  const at = label.indexOf(" · ");
  return at < 0 ? escapeText(label) : `${escapeText(label.slice(0, at))}<span class="cap-more-range">${escapeText(label.slice(at))}</span>`;
}

function codeRows(part, capped, recordId = "", state = null) {
  const build = part.p === "num" ? rows => numRowsHtml(rows, APP_ROWS) : rows => diffRowsHtml(rows, APP_ROWS, APP_MARKS);
  const cut = capped(part.rows || [], part.cap, build, toLineOf(part));
  // The per-pane code bar (#115, the classic page's): a copy of this pane's code — no gutters,
  // no marks — and, since #173, size and wrap for THIS BLOCK. They used to call the page-wide
  // preference, so a bar reported a state it did not have; the keyboard (− / + / w) still moves
  // the page-wide baseline, and these move one block off it. The expander shares the foot.
  // #s8: glyphs in the page's own font and icons — a small and a large A, the wrap and copy icons —
  // each with its words in `title` and `aria-label`; on a phone the words wrapped inside their
  // buttons ("A" over "−", "co" over "py") in the code font. The wrap button's state word sits in
  // a visually hidden span, so its accessible name says which state it is in.
  const bar = `<div class="codebar"><button type="button" class="code-size code-size-down" data-code-size="-1" title="Smaller code in this block" aria-label="Smaller code in this block">A</button><span class="code-size-val" data-code-size-val></span><button type="button" class="code-size code-size-up" data-code-size="1" title="Larger code in this block" aria-label="Larger code in this block">A</button><button type="button" class="code-wrap" data-code-wrap aria-pressed="false" title="Long lines in this block: wrap / scroll" aria-label="Long lines in this block scroll">${svg("wrap")}<span class="code-bar-word" data-code-wrap-word></span></button><button type="button" class="code-copy" data-code-copy title="Copy this block" aria-label="Copy this block">${svg("copy")}</button></div>`;
  // #173: `data-code` marks what IS code — bytes that came from a FILE ON DISK, rendered
  // structurally (a Write body, a Read's output, an Edit's diff). Size is scoped to it and to
  // nothing else in the document; wrap reaches it and the transcript's `pre` elements. It sits
  // on `.lines`, NOT on `.codebox`: the box also holds the foot, and the bar and the cap button
  // must not resize with the code. `wrap` used to be a HARDCODED class here, so every code pane
  // was permanently wrapped whatever the control said — wrapping now comes from the preference
  // and from this block's override, which rides the MARKUP (keyed by record, kept in memory
  // only) so a pane scrolled out and back comes back with it, and is MEASURED with it.
  const over = state?.codeOverrides?.get(recordId) || null;
  const size = Number.isFinite(over?.size) ? ` style="--code-size:${over.size}px"` : "";
  const wrap = over?.wrap == null ? "" : ` data-wrap="${over.wrap ? "1" : "0"}"`;
  return `<div class="codebox" data-codebox><div class="lines" data-code data-code-record="${escapeText(recordId)}"${size}${wrap}>${cut.shown}${cut.hidden}</div><div class="codefoot">${cut.button}${bar}</div></div>`;
}

/** The keys of the units, from `first` on, that hold a record whose text is of another size than it was,
 *  or one that is new (#s1361). `was` is what stood in `sizes` from record `kept` on, before it was
 *  rewritten. Not every rewritten record is another: each tool's result sends the whole open turn anew. */
export function resizedKeys(units, first, kept, was, sizes) {
  const keys = [];
  for (const unit of units.slice(first)) {
    let i = Math.max(kept, unit.from);
    while (i <= unit.to && was[i - kept] === sizes[i]) i++;
    if (i <= unit.to) keys.push(unit.key);
  }
  return keys;
}

export class Projection {
  constructor() {
    this.units = [];
    // Stage 2 (#s277, design/slow-links.md §6.2): what a record not fetched yet stands as — its
    // kind, id and, for a turn's opener, number and label, from the turn index — so the units over
    // it are the ones the records will make, keyed as they will be. Null: one card for the head.
    this.stub = null;
    // Where the tail begins (the index's `upto`): a group of steps that reaches past it is the live
    // turn's, and is drawn with what has arrived, never as a placeholder (`placeholderUnit`).
    this.upto = Infinity;
  }
  rebuild(records, changedFrom = 0) {
    // Desktop attachments are separate canonical records immediately after their prompt. When
    // one arrives in a later pull, rewind only that owning prompt unit; otherwise an incremental
    // append would briefly project the attachment as a standalone Agent Process.
    if (records[changedFrom]?.kind === "attachment") {
      const owner = [...this.units].reverse().find(unit => unit.type === "user" && unit.to === changedFrom - 1);
      if (owner) changedFrom = owner.from;
    }
    let keep = 0;
    while (keep < this.units.length && this.units[keep].to < changedFrom) keep++;
    if (keep < this.units.length) changedFrom = this.units[keep].from;
    else if (this.units.length) {
      // A pure append lands here with every unit kept, and rebuilding from `to + 1` makes the
      // new records a SECOND Agent Process beside the one they belong to (#233). The owner saw
      // it as "future messages would then form a separate agent process block (of the same
      // turn)… if I refresh the page, then it becomes one" — a reload rebuilds from zero and
      // coalesces correctly, which is the tell that the incremental path, not the fold, was
      // wrong. Rewind into the trailing process so the append EXTENDS it.
      const last = this.units.at(-1);
      if (last.type === "process") {
        keep -= 1;
        changedFrom = last.from;
      } else {
        changedFrom = last.to + 1;
      }
    }
    const prefix = this.units.slice(0, keep);
    const units = buildUnits(records, changedFrom, prefix.at(-1)?.turn || 0, records.length, this.stub, this.upto);
    this.units = prefix.concat(units);
    return keep;
  }

  /** Stage 2 (#s277, design/slow-links.md §6.3): records `[from, to)` were filled in where they
   *  stand. The units over them are rebuilt alone: their boundaries and keys are the placeholders'
   *  own, since the facts the placeholders were built from are what `buildUnits` groups by. Returns
   *  the run of unit indices rewritten, `{from, to}`, or null when the units did not come out as the
   *  placeholders were — the index and the log disagree, and nothing may be renamed. */
  fill(records, from, to) {
    const units = this.units;
    let a = 0, b = units.length - 1;
    while (a < units.length && units[a].to < from) a++;
    while (b >= 0 && units[b].from >= to) b--;
    if (a > b) return null;
    const rebuilt = buildUnits(records, units[a].from, units[a - 1]?.turn || 0, units[b].to + 1, this.stub, this.upto);
    if (rebuilt.length !== b - a + 1 || rebuilt.some((unit, k) => unit.key !== units[a + k].key || unit.to !== units[a + k].to)) return null;
    this.units = units.slice(0, a).concat(rebuilt, units.slice(b + 1));
    return { from: a, to: b + 1 };
  }
}

/** Where the units of `before` are among `after` (#s1376): a Map from each key that no longer names its
 *  unit to the one that does, null for one that is gone. A unit goes where the first of its records
 *  that is still here went (`moves`, `to` of `blockMoves`), since the record it was keyed by may be the one
 *  that left: a group that began with a queued prompt's marker. */
export function unitMoves(before, after, records, moves) {
  if (!moves) return null;
  const home = new Map(), out = new Map();
  for (const unit of after) for (let i = unit.from; i <= unit.to; i++) if (records[i]) for (const id of blockIds(records[i])) home.set(id, unit.key);
  for (const unit of before) {
    const ids = (unit.views || [unit]).map(item => item.view?.id).filter(Boolean);
    if (!ids.some(id => moves.has(id))) continue;
    const id = ids.map(own => moves.has(own) ? moves.get(own) : own).find(own => own != null && home.has(own));
    const key = id == null ? null : home.get(id);
    if (key !== unit.key) out.set(unit.key, key);
  }
  return out.size ? out : null;
}

/** #s277 (design/slow-links.md §6.2): is this unit drawn as a placeholder? One that still owes
 *  records is — except a group of steps that reaches into the tail: that is the live turn's (a tail
 *  that starts in the middle of a long turn holds nothing else), and it is drawn with what has
 *  arrived, measured as any unit is, while its earlier steps are on their way. */
export function placeholderUnit(unit) {
  return (unit?.owed || 0) > 0 && !(unit.type === "process" && unit.live);
}

function buildUnits(records, from, turn, end = records.length, stub = null, upto = Infinity) {
  const units = [];
  let process = null;
  const flush = () => { if (process) units.push(process); process = null; };
  for (let i = from; i < end; i++) {
    let record = records[i];
    // Stage 2 (#s277): a record not fetched yet stands as what the turn index says of it, and the
    // unit it joins is a placeholder (`owed` counts its records still to come) until every record
    // it spans has arrived.
    const owed = record?.kind === "pending" && stub ? stub(i) : null;
    if (owed) record = owed;
    if (record?.kind === "pending") {
      // #314: the head of a tail-first open, not arrived yet — ONE unit for the whole run, the
      // "loading earlier turns" card. It takes in the tail's leading records up to its first user
      // turn, so the first real unit on screen is a turn with its own number; a tail with no user
      // turn at all keeps them, since hiding everything would leave nothing to read.
      let end = i;
      while (end + 1 < records.length && records[end + 1]?.kind === "pending") end++;
      const pendingTo = end;
      let user = end + 1;
      while (user < records.length && !(records[user].kind === "user" || records[user].kind === "command" || records[user].kind === "peer")) user++;
      if (user < records.length) end = user - 1;
      flush();
      units.push({ type: "pending", key: "pending:head", from: i, to: end, turn: null, records: pendingTo - i + 1 });
      i = end;
      continue;
    }
    const view = owed ? null : viewRecord(record);
    const unpaid = owed ? 1 : 0;
    if (record.kind === "user" || record.kind === "command" || record.kind === "peer") {
      flush(); turn = Number(record.turn || turn + 1);
      units.push({ type: "user", key: `user:${record.id || i}`, from: i, to: i, turn, view, attachments: [], label: record.label || (owed ? "" : plainText(record).slice(0, 80)), owed: unpaid, ...(owed ? { stub: owed } : {}) });
    } else if (record.kind === "attachment" && !process && units.at(-1)?.type === "user") {
      const unit = units.at(-1);
      if (view) {
        const path = view.attachment?.att_path || "";
        const duplicate = unit.attachments.some(item => path && item.attachment?.att_path === path);
        if (!duplicate) unit.attachments.push(view);
      }
      unit.to = i; unit.owed += unpaid;
    } else if (record.kind === "assistant" && record.phase !== "commentary") {
      flush(); units.push({ type: "assistant", key: `assistant:${record.id || i}`, from: i, to: i, turn, view, owed: unpaid });
    } else {
      if (!process) process = { type: "process", key: `process:${record.id || i}`, from: i, to: i, turn, views: [], owed: 0 };
      process.to = i; process.owed += unpaid;
      if (i >= upto) process.live = true;
      if (view) process.views.push({ index: i, view });
    }
  }
  flush();
  return units;
}
