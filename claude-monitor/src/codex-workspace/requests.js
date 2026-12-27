import { escapeText } from "./model.js";

const QUESTION_METHOD = "item/tool/requestUserInput";
const APPROVAL_METHODS = new Set(["item/commandExecution/requestApproval", "item/fileChange/requestApproval"]);

export function requestKind(request) {
  if (request.canRespond === false || request.method === "item/tool/call") return "desktop";
  if (request.method === QUESTION_METHOD) return "questions";
  if (APPROVAL_METHODS.has(request.method)) return "approval";
  if (request.method === "item/permissions/requestApproval") return "permissions";
  return "unsupported";
}

/** Only native decisions advertised by this request are offered. Broader grants are omitted. Codex (0.180.0) offers `cancel`
 *  to say no to a command, never `decline`: it denies the command and ends the turn, so the card says that it stops. */
export function approvalDecisions(request) {
  const advertised = request.params?.availableDecisions;
  const allowed = Array.isArray(advertised) ? advertised.filter(decision => typeof decision === "string") : ["accept", "decline"];
  const no = ["decline", "cancel"].find(decision => allowed.includes(decision));
  return [no, "accept"].filter(decision => allowed.includes(decision));
}

export function questionResponse(request, values) {
  const answers = {};
  for (const question of request.params?.questions || []) {
    const value = values[question.id];
    const texts = (Array.isArray(value) ? value : [value]).map(text => String(text || "").trim()).filter(Boolean);
    if (!texts.length) throw new Error(`Answer “${question.header || question.question || question.id}” before submitting`);
    answers[question.id] = { answers: texts };
  }
  if (!Object.keys(answers).length) throw new Error("This request has no supported questions");
  return { answers };
}

export function permissionResponse(request, allow) {
  return { permissions: allow ? request.params?.permissions || {} : {}, scope: "turn" };
}

// Codex's special places (its app-server schema, FileSystemSpecialPath, 0.180.0), as a person says them.
const PLACES = { root: "every folder on this computer", minimal: "the system folders a command needs", project_roots: "the project's folders", tmpdir: "the temporary folder", slash_tmp: "/tmp" };
// The same for a request that runs in another environment: its root is not this computer's.
const PLACES_THERE = { ...PLACES, root: "every folder there" };
// What may be written may be read too: Codex's sandbox lets a command do both.
const VERBS = { write: "Read and write", read: "Read", deny: "Keep out of" };
const wordOf = (table, key) => typeof key === "string" && Object.hasOwn(table, key) ? table[key] : null;

/** Whether a value has these fields alone. One it has beside them has no words, so all of it goes as it was sent. */
const hasOnly = (value, ...names) => !!value && typeof value === "object" && Object.entries(value).every(([name, item]) => names.includes(name) || item === null || item === undefined);

// What a reader can't see, or can't tell from a plain space: controls, marks that turn the text round, spaces of other kinds,
// and the letters and symbols that are blank by their names.
const UNSEEN = /(?! )[\p{C}\p{Z}\p{Default_Ignorable_Code_Point}\u2800\ufffc\u{13441}\u{13442}\u{16fe4}\u{1d159}\u{1da7f}\u{1da80}]/gu;
const spelled = mark => mark.split("").map(unit => `\\u${unit.charCodeAt(0).toString(16).padStart(4, "0")}`).join("");
const unseenSaid = text => text.replace(UNSEEN, spelled);
/** A command, or a request as it was sent, in several lines: its line breaks and tabs stand as they are. */
const linesSaid = text => text.replace(UNSEEN, mark => mark === "\n" || mark === "\t" ? mark : spelled(mark));
/** A reason, which is prose: only what hides, or turns the text round, is written out. What joins emoji or Persian letters
 *  and the soft hyphen stand. */
const proseSaid = text => text.replace(/(?![\n\t\u00ad\u200c\u200d])[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, spelled);

/** A path as it is; in quotes, what can't be seen written out, where a reader could take it for another path or for words of
 *  ours; null when it names nothing. No two paths have one saying: only a quoted one starts with a quote. Letters that look
 *  alike still do. `starts` says how a plain one may begin: a folder of the project is named from there, after words that
 *  say so. */
function pathSaid(path, starts = /^(?:[/~.*\\]|[A-Za-z]:)/) {
  if (typeof path !== "string" || !path) return null;
  const plain = starts.test(path) && !/\s$|\s\s| · /.test(path) && path.search(UNSEEN) < 0;
  return plain ? path : unseenSaid(JSON.stringify(path));
}

// Codex takes such a subpath from the root or from a folder above, so it names no folder of the project.
const ELSEWHERE = /^(?:[/\\]|[A-Za-z]:)|(?:^|[/\\])\.\.(?:[/\\]|$)/;
/** The place an entry names, in the words of `places`; null when there are no words for all of it. */
function placeOf(path, places) {
  if (path?.type === "path") return hasOnly(path, "type", "path") ? pathSaid(path.path) : null;
  if (path?.type === "glob_pattern") return hasOnly(path, "type", "pattern") ? pathSaid(path.pattern) : null;
  const place = path?.type === "special" && hasOnly(path, "type", "value") ? path.value : null;
  const words = wordOf(places, place?.kind), below = place?.kind === "project_roots" ? place.subpath ?? "" : "";
  if (!words || !hasOnly(place, "kind", ...(place.kind === "project_roots" ? ["subpath"] : []))) return null;
  const folder = ELSEWHERE.test(below) ? null : pathSaid(below, /^[^\s"]/);
  return below === "" ? words : folder && `${words}, ${folder}`;
}

// The digits of scripts written from right to left; then the letters of such a script, with their marks and a single space
// between two, or such digits.
const DIGIT = "[\\u0600-\\u0605\\u0660-\\u0669\\u066b\\u066c\\u06dd\\u0890\\u0891\\u08e2\\u{10d30}-\\u{10d39}\\u{10d40}-\\u{10d49}\\u{10e60}-\\u{10e7e}]";
const LETTER = `(?!${DIGIT}|\\p{M})[\\u0590-\\u08ff\\ufb1d-\\ufdff\\ufe70-\\ufeff\\u{10800}-\\u{10fff}\\u{1e800}-\\u{1efff}]`, WORD = `${LETTER}(?:${LETTER}|\\p{M})*`;
const TURNED = new RegExp(`${WORD}(?: ${WORD})*|${DIGIT}+`, "gu");
/** Text with its parts in the order they are written: beside such letters a number or a slash would change its place, and
 *  two paths draw as one. */
const boxed = text => escapeText(text).replace(TURNED, "<bdi>$&</bdi>");
const inOrder = text => `<bdi dir="ltr">${boxed(text)}</bdi>`;

/** What a request for permissions asks for (#s1301), as `[verb, what]`: the network, then what may be written, read and
 *  is kept out of. What there are no words for comes as it was sent, before all of it: nothing asked for goes unsaid. */
export function permissionWords(permissions, places = PLACES) {
  const words = grantWords(permissions, places);
  return words.length ? words : [["Nothing is named", ""]];
}

function grantWords(permissions, places) {
  const said = { other: [], network: [], write: [], read: [], deny: [] };
  const add = (kind, verb, what) => { if (!said[kind].some(item => item[0] === verb && item[1] === what)) said[kind].push([verb, what]); };
  const asSent = (...path) => add("other", "Also", unseenSaid(JSON.stringify(path.slice(0, -1).reduceRight((value, name) => ({ [name]: value }), path.at(-1)))));
  const entries = value => value && typeof value === "object" && !Array.isArray(value) ? Object.entries(value).filter(([, item]) => item !== null && item !== undefined) : null;
  if (permissions !== null && permissions !== undefined && !entries(permissions)) add("other", "Also", unseenSaid(JSON.stringify(permissions)));
  for (const [name, value] of entries(permissions) || []) {
    const parts = entries(value);
    if (!parts || !["network", "fileSystem"].includes(name)) { asSent(name, value); continue; }
    for (const [part, item] of parts) {
      if (name === "network" && part === "enabled" && typeof item === "boolean") add("network", item ? "Network" : "No network", "");
      else if (name === "fileSystem" && ["read", "write"].includes(part) && Array.isArray(item)) for (const path of item) { const what = pathSaid(path); if (what) add(part, VERBS[part], what); else asSent(name, part, [path]); }
      else if (name === "fileSystem" && part === "entries" && Array.isArray(item)) for (const entry of item) {
        const place = placeOf(entry?.path, places), verb = wordOf(VERBS, entry?.access);
        if (place && verb && hasOnly(entry, "access", "path")) add(entry.access, verb, place); else asSent(name, part, [entry]);
      }
      else asSent(name, part, item);
    }
  }
  return [...said.other, ...said.network, ...said.write, ...said.read, ...said.deny];
}

const PROTOCOLS = { http: "HTTP", https: "HTTPS", socks5Tcp: "SOCKS5 over TCP", socks5Udp: "SOCKS5 over UDP" };
// Who asks and when, what the card shows elsewhere (the environment: `inEnvironment`), and what only another answer than
// Allow once would grant.
const SILENT = ["threadId", "turnId", "itemId", "approvalId", "environmentId", "startedAtMs", "commandActions", "proposedExecpolicyAmendment", "proposedNetworkPolicyAmendments", "availableDecisions"];
const TEXTS = ["reason", "command", "cwd"], KINDS = ["command", "humanCommand", "writeStdin"];

// Codex keeps this name for the computer it runs on (its LOCAL_ENVIRONMENT_ID, 0.180.0): no other environment may take it.
const HERE = "local";
/** The environment a request names, as its card says it: null for this computer, and for a name there are no words for. Codex
 *  lists the environments a loaded session has chosen (its thread's `environments`, each an id and a folder), but not which
 *  of them is this computer: only the name says that. */
const elsewhere = id => id === null || id === undefined || id === HERE ? null : pathSaid(id, /^[\w.-]+$/);
/** Codex's places in the environment a request is for. They are chosen before the words are made: no other text of a request
 *  is exchanged, a command that reads as one of them least of all (#s1316). */
const placesIn = id => elsewhere(id) ? PLACES_THERE : PLACES;
/** The words of a request, after the environment it is for where that is another than this computer: first, so no long
 *  command puts it out of sight. A session that is only elsewhere says it on every card. */
function inEnvironment(id, words) {
  if (id === null || id === undefined || id === HERE) return words;
  const name = elsewhere(id);
  return [name ? ["In the environment", name] : ["Also", unseenSaid(JSON.stringify({ environmentId: id }))], ...words];
}

/** What Allow once allows beside a command or a change to files, in the same words: none for a plain one. A field there are
 *  no words for comes before those there are, as it was sent. `folder` is the session's own: a request in another one says
 *  which, and so does one in another environment, where the same path is another folder. */
export function approvalWords(params, folder) {
  const other = [], more = [];
  for (const [name, item] of Object.entries(params || {})) {
    if (item === null || item === undefined || SILENT.includes(name) || (TEXTS.includes(name) && typeof item === "string") || (name === "kind" && KINDS.includes(item))) continue;
    const root = name === "grantRoot" ? pathSaid(item) : null;
    const host = name === "networkApprovalContext" && hasOnly(item, "host", "protocol") ? pathSaid(item.host, /^[\w.:[\]-]+$/) : null, protocol = host && wordOf(PROTOCOLS, item.protocol);
    if (name === "additionalPermissions" && typeof item === "object") more.push(...grantWords(item, placesIn(params.environmentId)));
    else if (root) more.push(["Read and write until the session ends", root]);
    else if (protocol) more.push(["Connect to", `${host}, ${protocol}`]);
    else other.push(["Also", unseenSaid(JSON.stringify({ [name]: item }))]);
  }
  const environment = params?.environmentId ?? HERE, place = params?.cwd !== folder || environment !== HERE ? pathSaid(params?.cwd) : null;
  if (!other.length && !more.length && !place && environment === HERE) return [];
  const command = typeof params.command === "string" && params.command ? [["Command", linesSaid(params.command)]] : [];
  return inEnvironment(environment, [...other, ...more, ...command, ...(place ? [["In the folder", place]] : [])]);
}

/** Marks each box of a card whose text goes on past its foot (`data-more`), and writes only what changed. */
export function markMore(root) {
  for (const box of root.querySelectorAll(".ws-allows,.ws-request pre")) {
    const more = box.scrollHeight - box.clientHeight - box.scrollTop > 1;
    if (box.hasAttribute("data-more") !== more) box.toggleAttribute("data-more", more);
  }
}

/** Bind an answer to the exact Gateway request, including native ID type. */
export function requestResponsePayload(request, response) {
  if (!request || typeof request.requestToken !== "string" || !request.requestToken || typeof request.params?.threadId !== "string" || !(typeof request.id === "string" || Number.isSafeInteger(request.id))) throw new Error("This runtime request needs a fresh task snapshot before it can be answered");
  return { threadId: request.params.threadId, requestId: request.id, requestToken: request.requestToken, response };
}

/** `folder` is the session's own (approvalWords). */
export function requestHtml(request, index, disabled = false, folder = undefined) {
  const kind = requestKind(request);
  const params = request.params || {};
  const disable = disabled ? " disabled" : "";
  const base = `class="ws-request ws-${kind}" data-testid="${kind === "questions" ? "question-card" : kind === "approval" || kind === "permissions" ? "approval-card" : "desktop-tool-card"}" data-request-index="${index}" data-request-id="${escapeText(request.id)}" data-request-token="${escapeText(request.requestToken || "")}"`;
  if (kind === "desktop" || kind === "unsupported") return `<article ${base}><strong>${kind === "desktop" ? "Codex desktop is handling this tool" : "Open Codex desktop to handle this request"}</strong><p>${escapeText(params.tool || request.method)}</p><small>This browser observes this request.</small></article>`;
  const heading = kind === "questions" ? "Codex needs your answer" : kind === "permissions" ? "Codex requests permissions" : request.method.includes("fileChange") ? "Approve file changes" : params.kind === "writeStdin" ? "Approve command input" : "Approve command execution";
  // A permissions card quotes its reason once, over its decisions (#s1301).
  const details = params.command || (kind === "permissions" && params.reason ? "" : params.reason || params.cwd) || "";
  if (kind === "questions") {
    const fields = (params.questions || []).map((question, questionIndex) => `<fieldset><legend>${escapeText(question.header || "Question")}<span>${escapeText(question.question || "")}</span></legend>${(question.options || []).map(option => `<label class="ws-question-option"><input type="radio" name="q-${index}-${questionIndex}" value="${escapeText(option.label)}" data-question-id="${escapeText(question.id)}"${disable}><span>${escapeText(option.label)}<small>${escapeText(option.description || "")}</small></span></label>`).join("")}<label class="ws-other-answer">${question.options?.length ? "Other answer" : "Your answer"}<input type="${question.isSecret ? "password" : "text"}" data-question-id="${escapeText(question.id)}" data-free-answer placeholder="Type your answer" autocomplete="off"${disable}></label></fieldset>`).join("");
    return `<form ${base}><strong>${heading}</strong>${fields}<button class="ws-primary" type="submit" data-testid="submit-answer"${disable}>Submit answer</button><small>The first answer from either client resolves this request.</small></form>`;
  }
  const choices = kind === "permissions" ? ["decline", "accept"] : approvalDecisions(request);
  const permissions = kind === "permissions" ? `<pre>${boxed(linesSaid(JSON.stringify(params.permissions || {}, null, 2)))}</pre>` : "";
  const words = kind === "permissions" ? inEnvironment(params.environmentId, permissionWords(params.permissions, placesIn(params.environmentId))) : approvalWords(params, folder);
  const allows = words.length ? `<ul class="ws-allows">${words.map(([verb, what]) => `<li><b>${escapeText(verb)}</b>${!what ? "" : verb === "Command" ? ` <code>${boxed(what)}</code>` : ` ${inOrder(what)}`}</li>`).join("")}</ul>` : "";
  // The command's place says what it holds as a command, whatever the reason says: who writes the one may write the other.
  // Only a change to files, which has no command, quotes its reason there.
  const quoted = !params.command && !!params.reason && request.method.includes("fileChange");
  const alone = details && (kind === "permissions" || !words.length) ? `<pre>${quoted ? escapeText(proseSaid(String(details))) : boxed(linesSaid(String(details)))}</pre>` : "";
  return `<article ${base}><strong>${heading}</strong>${allows}<p>${escapeText(typeof params.reason === "string" ? proseSaid(params.reason) : "")}</p>${alone}<div class="ws-request-actions">${choices.map(decision => `<button type="button" data-decision="${decision}" data-testid="${decision === "accept" ? "approve-request" : "deny-request"}" class="${decision === "accept" ? "ws-primary" : ""}"${disable}>${decision === "accept" ? kind === "permissions" ? "Allow for this turn" : "Allow once" : decision === "cancel" ? "Deny and stop" : "Deny"}</button>`).join("")}</div><small>The first response from either client resolves this request.</small>${permissions}</article>`;
}
