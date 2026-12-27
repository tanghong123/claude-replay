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
// What may be written may be read too: Codex's sandbox lets a command do both.
const VERBS = { write: "Read and write", read: "Read", deny: "Keep out of" };
const wordOf = (table, key) => typeof key === "string" && Object.hasOwn(table, key) ? table[key] : null;

/** Whether a value has these fields alone. One it has beside them has no words, so all of it goes as it was sent. */
const hasOnly = (value, ...names) => !!value && typeof value === "object" && Object.entries(value).every(([name, item]) => names.includes(name) || item === null || item === undefined);

// What a reader can't see, or can't tell from a plain space: controls, marks that turn the text round, spaces of other kinds,
// and the letters and symbols that are blank by their names.
const UNSEEN = /(?! )[\p{C}\p{Z}\p{Default_Ignorable_Code_Point}\u2800\ufffc\u{13441}\u{13442}\u{16fe4}\u{1d159}\u{1da7f}\u{1da80}]/gu;
const unseenSaid = text => text.replace(UNSEEN, mark => mark.split("").map(unit => `\\u${unit.charCodeAt(0).toString(16).padStart(4, "0")}`).join(""));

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
/** The place an entry names, null when there are no words for all of it. */
function placeOf(path) {
  if (path?.type === "path") return hasOnly(path, "type", "path") ? pathSaid(path.path) : null;
  if (path?.type === "glob_pattern") return hasOnly(path, "type", "pattern") ? pathSaid(path.pattern) : null;
  const place = path?.type === "special" && hasOnly(path, "type", "value") ? path.value : null;
  const words = wordOf(PLACES, place?.kind), below = place?.kind === "project_roots" ? place.subpath ?? "" : "";
  if (!words || !hasOnly(place, "kind", ...(place.kind === "project_roots" ? ["subpath"] : []))) return null;
  const folder = ELSEWHERE.test(below) ? null : pathSaid(below, /^[^\s"]/);
  return below === "" ? words : folder && `${words}, ${folder}`;
}

// The digits of scripts written from right to left; then the letters of such a script, with their marks and a single space
// between two, or such digits.
const DIGIT = "[\\u0600-\\u0605\\u0660-\\u0669\\u066b\\u066c\\u06dd\\u0890\\u0891\\u08e2\\u{10d30}-\\u{10d39}\\u{10d40}-\\u{10d49}\\u{10e60}-\\u{10e7e}]";
const LETTER = `(?!${DIGIT}|\\p{M})[\\u0590-\\u08ff\\ufb1d-\\ufdff\\ufe70-\\ufeff\\u{10800}-\\u{10fff}\\u{1e800}-\\u{1efff}]`, WORD = `${LETTER}(?:${LETTER}|\\p{M})*`;
const TURNED = new RegExp(`${WORD}(?: ${WORD})*|${DIGIT}+`, "gu");
/** What an entry names, its parts in the order they are written: beside such letters a number or a slash would change its
 *  place, and two paths draw as one. */
const inOrder = text => `<bdi dir="ltr">${escapeText(text).replace(TURNED, "<bdi>$&</bdi>")}</bdi>`;

/** What a request for permissions asks for (#s1301), as `[verb, what]`: the network, then what may be written, read and
 *  is kept out of. What there are no words for comes as it was sent, before all of it: nothing asked for goes unsaid. */
export function permissionWords(permissions) {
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
        const place = placeOf(entry?.path), verb = wordOf(VERBS, entry?.access);
        if (place && verb && hasOnly(entry, "access", "path")) add(entry.access, verb, place); else asSent(name, part, [entry]);
      }
      else asSent(name, part, item);
    }
  }
  const words = [...said.other, ...said.network, ...said.write, ...said.read, ...said.deny];
  return words.length ? words : [["Nothing is named", ""]];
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

export function requestHtml(request, index, disabled = false) {
  const kind = requestKind(request);
  const params = request.params || {};
  const disable = disabled ? " disabled" : "";
  const base = `class="ws-request ws-${kind}" data-testid="${kind === "questions" ? "question-card" : kind === "approval" || kind === "permissions" ? "approval-card" : "desktop-tool-card"}" data-request-index="${index}" data-request-id="${escapeText(request.id)}" data-request-token="${escapeText(request.requestToken || "")}"`;
  if (kind === "desktop" || kind === "unsupported") return `<article ${base}><strong>${kind === "desktop" ? "Codex desktop is handling this tool" : "Open Codex desktop to handle this request"}</strong><p>${escapeText(params.tool || request.method)}</p><small>This browser observes this request.</small></article>`;
  const heading = kind === "questions" ? "Codex needs your answer" : kind === "permissions" ? "Codex requests permissions" : request.method.includes("fileChange") ? "Approve file changes" : "Approve command execution";
  // A permissions card quotes its reason once, over its decisions (#s1301).
  const details = params.command || (kind === "permissions" && params.reason ? "" : params.reason || params.cwd) || "";
  if (kind === "questions") {
    const fields = (params.questions || []).map((question, questionIndex) => `<fieldset><legend>${escapeText(question.header || "Question")}<span>${escapeText(question.question || "")}</span></legend>${(question.options || []).map(option => `<label class="ws-question-option"><input type="radio" name="q-${index}-${questionIndex}" value="${escapeText(option.label)}" data-question-id="${escapeText(question.id)}"${disable}><span>${escapeText(option.label)}<small>${escapeText(option.description || "")}</small></span></label>`).join("")}<label class="ws-other-answer">${question.options?.length ? "Other answer" : "Your answer"}<input type="${question.isSecret ? "password" : "text"}" data-question-id="${escapeText(question.id)}" data-free-answer placeholder="Type your answer" autocomplete="off"${disable}></label></fieldset>`).join("");
    return `<form ${base}><strong>${heading}</strong>${fields}<button class="ws-primary" type="submit" data-testid="submit-answer"${disable}>Submit answer</button><small>The first answer from either client resolves this request.</small></form>`;
  }
  const choices = kind === "permissions" ? ["decline", "accept"] : approvalDecisions(request);
  const permissions = kind === "permissions" ? `<pre>${escapeText(JSON.stringify(params.permissions || {}, null, 2))}</pre>` : "";
  const allows = kind === "permissions" ? `<ul class="ws-allows">${permissionWords(params.permissions).map(([verb, what]) => `<li><b>${escapeText(verb)}</b>${what ? ` ${inOrder(what)}` : ""}</li>`).join("")}</ul>` : "";
  return `<article ${base}><strong>${heading}</strong>${allows}<p>${escapeText(params.reason || "")}</p>${details ? `<pre>${escapeText(details)}</pre>` : ""}<div class="ws-request-actions">${choices.map(decision => `<button type="button" data-decision="${decision}" data-testid="${decision === "accept" ? "approve-request" : "deny-request"}" class="${decision === "accept" ? "ws-primary" : ""}"${disable}>${decision === "accept" ? kind === "permissions" ? "Allow for this turn" : "Allow once" : decision === "cancel" ? "Deny and stop" : "Deny"}</button>`).join("")}</div><small>The first response from either client resolves this request.</small>${permissions}</article>`;
}
