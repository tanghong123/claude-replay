// The two-stamp file rule — what a clicked attachment or path may DO — is the shared module's
// (html/shared/capabilities.js, #46), read here and by the classic page alike.
import { attachmentCapability, besideAction, groupPointerRuns, isPointerAttachment, referenceAction, revealQuery } from "./shared/capabilities.js";
import { backend } from "./backend.js";
import { handOver } from "./attachment-viewer.js";
import { svg } from "./icons.js";
import { fleetGroups } from "./shared/fleet.js";
import { BADGE_CLASSES, escapeText, failedCalls, failureTally, literalText, partsHtml, peerHue, placeholderUnit } from "./view-model.js";
import { rememberCap, resultBodyHtml } from "./shared/parts.js";
import { interactionHtml } from "./shared/interaction.js";
import { headStepOf, headStepState, nextHeadStep } from "./shared/tool-head.js";
import { fmtTime, turnReading } from "./shared/time.js";
import { inboxChips, INBOX_DO_LABEL, relayHead } from "./shared/inbox.js";

/** Which floor of its own a table's cell needs (#s1205). Its words stay whole, so a table with many columns scrolls in
 *  its box instead of standing one letter to a line. Two kinds of text can't go by that alone: one with a word past 24
 *  characters (a path), which still breaks anywhere, and Chinese, Japanese or Korean, which may break after any
 *  character. A cell that holds both is `long`: its path has to break. Those characters and their full-width marks end a
 *  word, so a sentence of them is never one long word. */
export const cellKind = text => {
  if (/[^\s\u3000-\u30ff\u3400-\u9fff\uac00-\ud7af\uff00-\uffef]{25}/.test(text)) return "long";
  return (text.match(/[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]/g) || []).length >= 4 ? "cjk" : "";
};

const element = html => {
  const template = document.createElement("template");
  template.innerHTML = html.trim();
  const root = template.content.firstElementChild;
  for (const table of root.querySelectorAll(".markdown table")) {
    const scroll = document.createElement("div");
    scroll.className = "markdown-table-scroll";
    table.before(scroll);
    scroll.append(table);
    for (const cell of table.querySelectorAll("th,td")) {
      const kind = cellKind(cell.textContent);
      if (kind) cell.dataset.cell = kind;
    }
  }
  return root;
};

// An image is one click from the right pane (#s223, the owner: "if both are images, why not giving them
// a similar experience?" — a delivered file's name already opened there). Its thumbnail is drawn
// only from bytes the page already holds (`att_datauri`, as every image a tool result carried
// is), so nothing is fetched to show it; one known only by a path shows its name until it is
// opened. #80's owner ruling stands: unfolding many images must not download them all.

/** One image as a thumbnail button that opens it in the right pane (#s223). `index` is given for
 *  an image drawn in a group (#s221): the thumbnail then IS that record's row, carrying its block
 *  index and id, so a `#b…` link, a search mark and the viewport engine all find it there. */
export function imageThumbHtml(view, index = null) {
  const h = view.attachment || {};
  const name = h.att_name || "image";
  const anchor = index == null ? "" : ` data-block-index="${index}" data-record-id="${escapeText(view.id || "")}"`;
  const picture = h.att_datauri
    ? `<img src="${escapeText(h.att_datauri)}" alt="${escapeText(name)}" decoding="async">`
    : `<span class="image-thumb-name">${escapeText(name)}</span>`;
  const label = `Open ${name} in the pane`;
  return `<button type="button" class="image-thumb"${anchor} data-attachment="${escapeText(view.id || "")}" data-attachment-action="image" data-name="${escapeText(h.att_name || "")}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}" title="${escapeText(label)}" aria-label="${escapeText(label)}">${picture}</button>`;
}

/** Consecutive images in a turn (#s221, the owner: "group consecutive image blocks as a single block
 *  with counts (sendfiles already do that)"): one event saying how many, a strip of thumbnails,
 *  and Open all (#s222), which puts every one in the right pane as a tab. */
export function imageRunHtml(items) {
  const ids = items.map(({ view }) => view.id).filter(Boolean);
  const all = ids.length > 1 ? `<button type="button" class="image-run-open-all" data-open-all="${escapeText(ids.join(" "))}" title="Open all ${items.length} in the pane, one tab each">Open all</button>` : "";
  return `<div class="image-run" data-image-run="${items.length}"><div class="image-run-head"><span class="image-run-lead">${items.length} images</span>${all}</div><div class="image-run-strip">${items.map(({ index, view }) => imageThumbHtml(view, index)).join("")}</div></div>`;
}

/** A process's events with each run of consecutive images (two or more) made one (#s221). */
export function groupImageRuns(groups) {
  const isImage = group => !group.run && !!group.item?.view?.attachment
    && attachmentCapability(group.item.view.attachment, { reveal: backend().local }).action === "image";
  const out = [];
  let run = null;
  for (const group of groups) {
    if (isImage(group)) {
      if (!run) { run = { images: [] }; out.push(run); }
      run.images.push(group.item);
      continue;
    }
    run = null;
    out.push(group);
  }
  return out.map(group => (group.images && group.images.length === 1 ? { run: false, item: group.images[0] } : group));
}

/** A tool view's body with the reader's cap state applied (#108): the raw parts render at
 *  render time, so an expander opened before comes back open. */
function bodyHtml(view, state) {
  const html = view.parts ? partsHtml(view.parts, view.id, state) : view.html;
  // A bare result is nothing but what came back, so it reads as the classic page draws it:
  // the ⎿ gutter and the output beside it, from the shared module (#122).
  return view.bare ? resultBodyHtml(html, APP_RESULT) : html;
}

/** This shell's names for the shared request-for-input card (html/shared/interaction.js). */
const APP_INTERACTION = { card: "input-request", icon: "input-request-icon", copy: "input-request-copy", meta: "input-request-meta", answers: "input-answers", answer: "input-answer", question: "input-request-question", reply: "input-reply", preview: "input-preview" };

/** The record a code pane belongs to (#173): its per-block size / wrap override is keyed by it,
 *  and view-model's `codeRows` stamps it on the marked container, so the bar and the markup read
 *  the same string rather than each deriving one from the DOM. */
const codeRecordOf = element => element.closest("[data-codebox]")?.querySelector("[data-code-record]")?.dataset.codeRecord || "";

/** This shell's names for the shared result body (html/shared/parts.js). */
const APP_RESULT = { result: "renderer-result", lead: "renderer-result-lead", box: "renderer-result-box" };

/** What a click on an offered path does, in the words its title uses (`referenceAction`). */
const REFERENCE_TITLES = { preview: "Open in the preview pane", reveal: "Reveal in file manager", copy: "Copy the path" };

/** #275: every file a send DELIVERED, each an offered path the page acts on like the head's —
 *  which can name only the first and count the rest ("deck.html +2"). Nothing for one file. */
function deliveredHtml(view) {
  if (!(view.files?.length > 1)) return "";
  const files = view.files.map(offer => {
    const name = String(offer.path || "").split("/").pop() || offer.path;
    const action = referenceAction({ fileSig: offer.fsig, revealSig: offer.sig, reveal: backend().local });
    return `<span class="renderer-delivered-file" data-reference-path="${escapeText(offer.path)}" data-reference-fsig="${escapeText(offer.fsig || "")}" data-reference-sig="${escapeText(offer.sig || "")}" title="${escapeText(`${REFERENCE_TITLES[action]}: ${offer.path}`)}">${escapeText(name)}</span>`;
  }).join("");
  return `<div class="renderer-delivered"><span class="renderer-delivered-lead">Delivered</span>${files}</div>`;
}

/** #s222: Open all for a send of two or more files the pane can show (a file stamp), each a tab in
 *  the send's order. It rides the card's HEAD beside "first.png +2", the count the reader sees:
 *  the card starts folded, and the delivered list in its body is out of sight until unfolded. */
function openFilesHtml(view) {
  const shown = (view.files || []).filter(offer => offer.path && offer.fsig).map(offer => ({ path: offer.path, fsig: offer.fsig, sig: offer.sig || "" }));
  return shown.length > 1 ? `<span class="renderer-open-all" role="button" data-open-files="${escapeText(JSON.stringify(shown))}" title="Open all ${shown.length} in the pane, one tab each">Open all</span>` : "";
}

function rendererBody(view, state) {
  if (view.renderer === "fallback") {
    return `<div class="renderer-fallback"><div class="renderer-fallback-row"><span>record</span><code class="fallback-raw">${escapeText(JSON.stringify(view.raw, null, 2))}</code></div></div>`;
  }
  if (view.renderer === "queue") {
    // The queued prompt's own words, as the classic page's "⧗ queued: …" marker shows them
    // (#65): the record's body is the text the user typed while the agent was busy, rendered as
    // markdown by the same pipeline as a turn; a bare "Queued input" label told the reader
    // nothing about WHAT waits. The label stays as the mark; the text follows it.
    const text = view.html ? `<div class="renderer-queue-text">${view.html}</div>` : `<small>no text recorded</small>`;
    return `<div class="renderer-queue"><span class="renderer-queue-mark" aria-hidden="true"></span><div class="renderer-queue-copy"><strong>${escapeText(view.summary || "Queued input")}</strong>${text}</div></div>`;
  }
  if (view.renderer === "agent") {
    return `<div class="renderer-agent"><div class="renderer-agent-section renderer-agent-result"><span class="renderer-agent-label">Agent event</span><div class="renderer-agent-copy">${view.html || "No additional details recorded."}</div></div>${view.childId ? `<button class="renderer-agent-open" type="button" data-child-session="${escapeText(view.childId)}">Open child transcript</button>` : ""}</div>`;
  }
  if (view.renderer === "task") {
    return `<div class="renderer-task"><div class="renderer-task-head"><span class="renderer-task-state ${view.running ? "running" : "completed"}"></span><strong>${escapeText(view.summary || view.name)}</strong></div>${view.html ? `<div class="renderer-task-detail">${view.html}</div>` : ""}</div>`;
  }
  // The card an agent's own question wears — its words, its two states and its markup — is the
  // shared module's (#121), so the classic page draws the same one.
  if (view.interaction?.kind === "request_user_input") {
    return interactionHtml(view.interaction, view.summary, APP_INTERACTION);
  }
  if (view.attachment) {
    const h = view.attachment;
    const capability = attachmentCapability(h, { reveal: backend().local });
    // A lone image (#s223): its thumbnail, one click from the right pane. It was a "Show image"
    // line (#80) whose thumbnail opened a lightbox, whose ↗ opened the pane: three steps where a
    // delivered file's name took one. A run of images is drawn by `imageRunHtml` instead.
    if (capability.action === "image") return `<div class="renderer-image" data-image-block="${escapeText(view.id || "")}">${imageThumbHtml(view)}</div>`;
    // #254: a POINTER carries nothing to read — `ref`/`file` are what a compaction leaves
    // behind and `edited` is a truncated in-editor snippet. Rendering it as a card with a
    // heading and two buttons made four of them in a row after a compaction read as four
    // updates stripped of their content, which is what the owner reported. With no body the
    // renderer is `noninteractive` (see above) and draws as ONE head line — the kind, the
    // path, and the path itself clickable through `targetHtml`. A pointer looks like a pointer.
    if (isPointerAttachment(h)) return "";
    return `<div class="renderer-note"><strong>${escapeText(h.att_kind || "file")} · ${escapeText(h.att_name || "attachment")}</strong><p>${capability.action === "copy" ? "This session kept only the original file path." : ""}</p><button class="artifact-link" data-attachment="${escapeText(view.id || "")}" data-attachment-action="${capability.action}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}">${escapeText(capability.action === "download" ? handOver().verb : capability.label)} →</button>${besideHtml(view, h, capability)}</div>`;
  }
  if (view.renderer === "bash") return `<div class="renderer-terminal ${view.error ? "error" : ""}"><span class="output">${bodyHtml(view, state) || "No output recorded"}</span></div>`;
  // #168: a record with nothing to show renders NOTHING. A card whose only content is a sentence
  // saying it has no content is furniture — a border, a ground and ~50px of column to tell the
  // reader what the head already told them. The head stops offering a chevron for it too (see
  // `noninteractive` below), so it never opens onto emptiness either.
  return bodyHtml(view, state) || "";
}

function renderRenderer(view, index, state, inherited) {
  const children = view.children?.length ? `<div class="renderer-children">${view.children.map((child, childIndex) => renderRenderer(child, `${index}.${childIndex}`, state, inherited)).join("")}</div>` : "";
  const key = view.id || String(index);
  // Process surfaces stay open, while their completed details start as compact rows. Native
  // input requests and queued/running work remain open because they need immediate attention.
  const defaultClosed = rendererStartsClosed(view);
  // The reader's own choice for THIS record wins. Failing that, a standing "expand this section"
  // decides — which is what makes the intent reach records that did not exist when it was
  // pressed (#233). Only then does the record's own default apply.
  const closed = state.folds.has(key)
    ? state.folds.get(key)
    : inherited != null
      ? !inherited
      : defaultClosed;
  // A head is interactive when there is something under it. Asked of the BODY THAT WILL RENDER
  // rather than of `view.html`, because a record can have parts and no html, or html and a body
  // that renders to nothing — and #168 made the empty case really empty, so the two questions
  // ("is there a body" and "does the body render") had to become one.
  const bodyMarkup = deliveredHtml(view) + rendererBody(view, state);
  const noninteractive = !bodyMarkup && !children;
  const title = view.name || view.renderer || "Record";
  // An MCP tool's name is one word of up to 80 characters or so: past what any head holds, its column may wrap (#s1186).
  // One of 18 to 24 may too, but only beside a failure's word, which the narrowest heads have no room for (#s1236), or
  // with its target in full, which has a row of its own under it (#s1242, #s1246). Under a shorter one it has one only
  // where the row is too narrow to hold both (#s1264); a run, whose state is a word never drawn, keeps its own layout.
  const longTitle = title.length > 24 ? ' data-title="long"' : title.length > 17 && (view.word || state.fullTargets?.has(key)) ? ' data-title="mid"' : state.fullTargets?.has(key) && !view.children?.length ? ` data-title="${title.length > 12 ? "near" : title.length > 7 ? "short" : "tiny"}"` : "";
  // The state word and the pill are the shared head module's (#117): a failure names its word
  // and its exit code, anything else shows the chips' text.
  const status = view.error ? "failed" : view.running ? "running" : view.state || (view.renderer === "thinking" ? "reasoning" : "completed");
  // #s929: a sub-agent's report that it waits on its own background work has its own state
  // (`toolHead`), and its pill's hover says what the word means. The pill itself shows the word.
  // Beside a send's Open all the head has no column for the note that a call waited (#s1107): the state stood on a
  // line below, over the chevron. It is drawn as one that did not wait, and the state's hover says it (#s1239).
  const openAll = openFilesHtml(view), waited = openAll ? (view.change || []).filter(c => c.kind === "wait") : [];
  const badges = changeBadgeHtml((view.change || []).filter(c => !waited.includes(c)));
  const stateTitle = [view.word || (status === "waiting" ? "waiting on its own background work" : status), ...waited.map(c => c.text)].join(" · ");
  // The target is ONE string for both heads (#231). It used to be interpolated into the
  // interactive head and hard-coded EMPTY into the other, so any record whose body renders to
  // nothing lost the very thing it was about: a Read whose result is an image becomes a separate
  // attachment record, leaving the Read itself bodyless — and the owner saw a bare "Read" with no
  // path, beside a classic page that named the file. What a record IS must not depend on whether
  // it has something to unfold.
  //
  // #275: a path with NO stamp is still a link — `referenceAction` answers "copy" for it, as the
  // classic page now does. It used to be plain text here, so the path could not even be copied.
  const targetHtml = view.path
    ? `<span class="renderer-target renderer-target-link" data-reference-path="${escapeText(view.path)}" data-reference-fsig="${escapeText(view.fileSig || "")}" data-reference-sig="${escapeText(view.revealSig || "")}" title="${REFERENCE_TITLES[referenceAction({ ...view, reveal: backend().local })]}"><bdi dir="ltr">${escapeText(view.summary || "")}</bdi></span>`
    : `<span class="renderer-target"><bdi dir="ltr">${escapeText(view.summary || "")}</bdi></span>`;
  const head = noninteractive
    ? `<div class="renderer-head" aria-label="${escapeText(title)}"><span class="renderer-chevron"></span><span class="renderer-title">${escapeText(title)}</span>${targetHtml}${openAll}${badges}<span class="renderer-state"></span></div>`
    : `<button class="renderer-head" type="button"${children ? headLetters(title, view.change) : ""} aria-expanded="${!closed}"><span class="renderer-chevron"></span><span class="renderer-title">${escapeText(title)}</span>${targetHtml}${openAll}${badges}<span class="renderer-state" title="${escapeText(stateTitle)}">${view.state ? statePillHtml(view.pill, view.word) : escapeText(status === "completed" ? "" : status)}</span></button>`;
  const toolName = view.t === "tool" ? ` data-tool-name="${escapeText(view.name)}"` : "";
  // The tool `o(…)` asks of this record (#367) — session-view.js `toolNameOf`'s reading, for marks and dimming.
  const searchTool = /^(bash|read|write|edit|skill|tool)$/.test(view.raw?.kind || "") ? ` data-search-tool="${escapeText(view.raw.tool || view.raw.head?.name || "")}"` : "";
  return `<div class="turn assistant renderer-turn"${view.run ? ` data-run="${escapeText(view.run)}"` : ""} data-kind="${escapeText(view.t)}" data-record-kind="${escapeText(view.raw?.kind || view.renderer)}"${toolName}${searchTool} data-block-index="${escapeText(index)}"><div class="renderer ${noninteractive ? "noninteractive" : closed ? "closed" : ""}" data-renderer data-record-id="${escapeText(key)}" data-renderer-kind="${escapeText(view.renderer)}" data-state="${escapeText(status)}"${view.word ? ` data-state-word="${escapeText(view.word)}"` : ""}${state.fullTargets?.has(key) ? ' data-target="full"' : ""}${longTitle}>${head}${view.id && !state?.noLinks ? `<button class="spot-link renderer-spot" type="button" data-spot-link="${escapeText(view.id)}" aria-label="Copy a link to this call" title="Copy a link to this call"><span aria-hidden="true">#</span></button>` : ""}${view.children?.length ? `<button class="renderer-children-toggle" type="button" data-renderer-children-bulk aria-pressed="false" title="Expand all nested levels">${svg("expandStack")}</button>` : ""}${noninteractive ? "" : `<div class="renderer-body"><div class="renderer-output">${bodyMarkup}</div>${children}</div>`}${view.run ? fleetHtml(view.run, state) : ""}</div></div>`;
}

/** The fleet a workflow call launched (#119), as the classic page's `fillFleet` draws it: one
 *  row per member — a dot that pulses while it runs, the member's name opening its session, and
 *  its id. The members ride the META, not the record, so this is rebuilt whenever either
 *  changes; a run the meta does not know yet renders nothing. */
export function fleetHtml(run, state) {
  const members = (state?.meta?.runs || []).find(entry => String(entry.run) === String(run))?.members || [];
  if (!members.length) return "";
  const row = member => {
    const name = member.title || member.id;
    return `<div class="fleet-row"><span class="fleet-dot${member.running ? " on" : ""}" aria-hidden="true">${member.running ? "◍" : "◉"}</span><a class="fleet-name" href="?session=${encodeURIComponent(member.id)}" data-child-session="${escapeText(member.id)}" title="Open ${escapeText(name)}">${escapeText(name)}</a><span class="fleet-id">${escapeText(member.id)}</span></div>`;
  };
  // #241: phases as groups, from the SHARED grouping the classic page uses — a run that declared
  // none comes back as one unnamed group and draws the flat list unchanged.
  const rows = fleetGroups(members).map(g =>
    (g.phase ? `<div class="fleet-phase">${escapeText(g.phase)}</div>` : "") + g.members.map(row).join("")
  ).join("");
  return `<div class="fleet" data-fleet="${escapeText(run)}">${rows}</div>`;
}

// An attachment record starts OPEN (#228). Its body is nothing but ONE affordance — "Show
// image", Download, Open preview, Reveal — and a fold over a single button costs the reader a
// click that reveals no content, only the way to ask for it. The owner: "currently it takes two
// clicks to see the image, which is one click too many."
//
// This is the cheap half of the choice. The expensive half would be rendering the image itself
// on unfold, and the owner ruled that out for the right reason: "when user clicks expand all,
// that would lead to all images being downloaded." Since #s223 an image's thumbnail is drawn only
// from bytes the page already holds (`att_datauri`); one known only by a path shows its name, so
// expand-all over a hundred screenshots still fetches nothing.
//
// #s21 opened every change and exempted it from the process cap; #s23 withdrew that (the owner:
// compact everywhere) — a change is a one-line card whose head carries its `+N −N`
// (`changeBadgeHtml`), and in a run it is nested in the run, whose line carries the sum.
export const rendererStartsClosed = view =>
  !view.running && !view.interaction && !view.attachment && view.renderer !== "queue";

/** The control beside an attachment's own action (#272, #s29): the file manager for a reader at
 *  this machine, the file as a download for one elsewhere — what `besideAction` allows. */
const besideOf = h => besideAction({ path: h.att_path, sig: h.att_sig, fsig: h.att_fsig, data: h.att_datauri, text: h.att_text }, backend().local);
function besideHtml(view, h, capability) {
  const beside = besideOf(h);
  if (!beside || beside === capability.action) return "";
  return `<button class="artifact-link artifact-link-secondary" data-attachment="${escapeText(view.id || "")}" data-attachment-action="${beside}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}">${beside === "reveal" ? "Reveal in file manager" : handOver().verb}</button>`;
}

/** How many letters a run's title and its widest badge have, for the head of a run whose badges may go under its target:
 *  the room the target keeps beside them goes by the two (#s1346, production.css). */
const headLetters = (title, change) => change?.some(c => c.ids) || change?.filter(c => c.kind !== "wait" && c.kind !== "del").length > 1
  ? ` style="--title:${title.length};--badge:${Math.max(...change.map(c => c.kind === "wait" ? 0 : c.text.length))}"` : "";

/** What a change did, on its head (#s23): green `+N`, red `−N`, beside the target and never in
 *  the state pill — which a phone hides, and which is where the owner looked for it; and the marks
 *  that ride beside them (#s381 outside the sandbox, #s827 a failure the exit code hid). Empty for
 *  a record that has none. A kind it does not know is drawn as a count added. Beside another badge it says how long
 *  `−N` is, so that a narrow row can keep it beside `+N` (#s1341, production.css). */
const delLength = change => change.some(c => c.ids || c.kind === "sandbox" || c.kind === "hiddenfail") ? change.find(c => c.kind === "del")?.text.length : 0;
export const changeBadgeHtml = change => change?.length
  ? `<span class="renderer-change"${delLength(change) ? ` style="--del:${delLength(change)}"` : ""}>${change.filter(c => c.kind !== "wait").map(c => c.ids ? failJumpHtml("failcount", c.ids, c.text, "this run") : `<span class="${BADGE_CLASSES.has(c.kind) ? c.kind : "add"}">${escapeText(c.text)}</span>`).join("")}${waitNoteHtml(change.filter(c => c.kind === "wait"))}</span>`
  : "";

/** How long a call waited before it ran (#s1107), last in the badge column: a box that takes only
 *  the room the head has left, its words inside it, which drop out of sight whole where that room
 *  is too narrow for them (production.css). The command never gives way to it. That a hook allowed
 *  the call (#s1398) stands before it in the same box, and each drops by itself. */
const waitNoteHtml = notes => notes.length ? `<span class="wait">${notes.map(c => `<span>${escapeText(c.text)}</span>`).join("")}</span>` : "";

/** A count of failed calls that goes to them (#s1054): `ids` are the calls in document order, and
 *  each press lands the next one, opening whatever folds it (`landOnFailure` in session-view.js).
 *  Inside a run's head, itself a button, it is a span with a button's role, as Open all is (#s222),
 *  in the Tab order, and Enter or Space presses it (session-view.js). */
export function failJumpHtml(cls, ids, text, where, tag = "span", short = false) {
  const go = ids.length > 1 ? "go to each in turn" : "go to it";
  const role = tag === "button" ? ' type="button"' : ' role="button" tabindex="0"';
  // `short`: the words and a ✕ with the number, of which a narrow head shows the second (CSS), so a
  // long tally ("2 failed · 1 declined") never pushes the head's last control out of its card. How
  // many kinds of failure the words name (`data-kinds`) says how much room they need (#s1267).
  const inner = short
    ? `<span class="fail-words">${escapeText(text)}</span><span class="fail-sum" aria-hidden="true">✕${ids.length}</span>`
    : escapeText(text);
  const kinds = short ? ` data-kinds="${text.split(" · ").length}"` : "";
  return `<${tag} class="${cls}"${role} data-fail-jump="${escapeText(ids.join(" "))}" title="${escapeText(`${text} in ${where}: ${go}`)}" aria-label="${escapeText(`${text} in ${where}, ${go}`)}"${kinds}>${inner}</${tag}>`;
}

/** A call's state pill (#s628): a failure's own word (failed, blocked, declined, …) is drawn apart
 *  from the rest of its chips, which go in `renderer-state-more`, so a narrow row that keeps the
 *  word (a call stopped before it ran, settled on #s622 under the owner's #s599 ruling) shows the word
 *  alone, never "1 lines · blocked". The pill's text is what it always was.
 *  Where the pill has no room for them all, `renderer-state-fit` keeps the word and drops whole
 *  chips (#s1235): an ellipsis takes the end, and the word often stands there. */
export function statePillHtml(pill, word) {
  const text = String(pill || "");
  const parts = text.split(" · ");
  const at = word ? parts.indexOf(word) : -1;
  if (at < 0 || parts.length === 1) return escapeText(text);
  const more = chips => `<span class="renderer-state-more">${escapeText(chips)}</span>`;
  const before = at ? more(`${parts.slice(0, at).join(" · ")} · `) : "";
  const after = parts.slice(at + 1).map(chip => ` ${more(`· ${chip}`)}`).join("");
  return `<span class="renderer-state-fit">${before}<span class="renderer-state-word">${escapeText(word)}${after}</span></span>`;
}

function renderProcess(unit, state) {
  const key = unit.key;
  const closed = state.processFolds.get(key) || false;
  const expanded = state.processExpanded.has(key);
  const visibleLimit = 7;
  const failed = unit.views.some(({ view }) => view.error);
  // #s1054: every failed call in the section, nested ones included, counted on its head, which
  // shows while the section is shut; a press lands each in turn.
  const fails = failedCalls(unit.views.map(({ view }) => view));
  const running = unit.views.some(({ view }) => view.running);
  const queued = unit.views.some(({ view }) => view.renderer === "queue");
  const tone = failed ? "failed" : running ? "running" : queued ? "queued" : "completed";
  const updates = unit.views.filter(({ view }) => view.t === "assistant").length;
  const labels = unit.views.slice(0, 4).map(({ view }) => view.t === "assistant" ? `Progress · ${strip(view.html).slice(0, 42)}` : view.name || view.t);
  const preview = labels.join(" · ") + (unit.views.length > 4 ? ` · +${unit.views.length - 4}` : "");
  // #254: a RUN of carried-over pointers is one thing that happened, not five. They arrive
  // together after a compaction — "these files were in context" — so they collapse to a single
  // compact line naming the count, with every path still there and still clickable. A run
  // counts as ONE event against the cap below, which is the point: five pointers must not eat
  // five of the seven visible slots that real work needs.
  const groups = groupImageRuns(groupPointerRuns(unit.views, item => item.view?.attachment));
  const events = groups.map((group, position) => {
    const hidden = position >= visibleLimit && !expanded;
    const frame = inner => `<div class="process-event ${hidden ? "progressive-hidden" : ""}" data-progressive="${position >= visibleLimit}">${inner}</div>`;
    if (group.run) {
      const links = group.items.map(({ view }) => {
        const h = view.attachment || {};
        const name = h.att_name || h.att_path || "file";
        return h.att_path && (h.att_fsig || h.att_sig)
          ? `<span class="pointer-run-file" data-reference-path="${escapeText(h.att_path)}" data-reference-fsig="${escapeText(h.att_fsig || "")}" data-reference-sig="${escapeText(h.att_sig || "")}" title="${escapeText(h.att_path)}">${escapeText(name)}</span>`
          : `<span class="pointer-run-file" title="${escapeText(h.att_path || name)}">${escapeText(name)}</span>`;
      }).join("");
      return frame(`<div class="pointer-run" data-pointer-run="${group.items.length}"><span class="pointer-run-lead">${group.items.length} files carried into the context</span>${links}</div>`);
    }
    if (group.images) return frame(imageRunHtml(group.images));
    const { index, view } = group.item;
    const content = view.t === "assistant"
      ? `<div class="turn assistant process-commentary" data-kind="assistant" data-record-kind="assistant" data-phase="commentary" data-block-index="${index}" data-record-id="${escapeText(view.id || "")}"><span class="process-commentary-mark"></span><span class="process-commentary-label">Progress</span><div class="process-commentary-copy markdown">${view.html}</div></div>`
      : renderRenderer(view, index, state, state.processBulk?.get(key));
    return frame(content);
  }).join("");
  // Counted over GROUPS, not raw views (#254): a collapsed run is one event on screen, so
  // "Show N more" must agree with what the reader would actually reveal.
  const hidden = Math.max(0, groups.length - visibleLimit);
  return `<section class="process-surface process-${tone} ${closed ? "closed" : ""}" data-process-surface data-process-key="${escapeText(key)}" data-process-state="${tone}" data-turn="${escapeText(unit.turn)}" data-turn-label="${escapeText(String(unit.turn).padStart(2, "0"))}" aria-label="Agent process"><div class="process-surface-headbar"><div class="process-surface-summary"><button class="process-section-toggle" type="button" data-process-toggle aria-expanded="${!closed}" title="${closed ? "Expand" : "Collapse"} this section">${svg("chev")}</button><span class="process-surface-label" data-turn-label="${escapeText(String(unit.turn).padStart(2, "0"))}">Agent process</span><span class="process-surface-preview"><span class="process-surface-words">${escapeText(preview)}</span></span>${fails.length ? failJumpHtml("process-fail", fails.map(call => call.id), failureTally(fails), "this section", "button", true) : ""}<span class="process-surface-count"><span class="process-surface-words">${unit.views.length} ${unit.views.length === 1 ? "event" : "events"}${updates ? ` · ${updates} ${updates === 1 ? "update" : "updates"}` : ""}${unit.owed ? ` · ${unit.owed} earlier still loading` : ""}</span></span><button class="process-bulk-toggle" type="button" data-process-bulk aria-pressed="false" title="Expand every detail in this section">${svg("expandStack")}</button></div></div><div class="process-surface-body">${events}${hidden ? `<button class="process-more" type="button" data-process-more aria-expanded="${expanded}"><span>${expanded ? "Show fewer" : `Show ${hidden} more`}</span>${svg("chev")}</button>` : ""}</div></section>`;
}

/** Does this unit, drawn now, show a head that `j` and `k` stop at (#s1456)? The page asks it of units it hasn't mounted.
 *  A shut section shows none, nor does an event behind "Show N more". */
export function hasStepHead(unit, state) {
  if (unit.type !== "process" || state.processFolds.get(unit.key)) return false;
  return !!element(renderProcess(unit, state)).querySelector(".process-event:not(.progressive-hidden) button.renderer-head");
}

/** A turn shown as the record the wire carried (parity #8) — the classic `{}` toggle. What the
 *  page has is the record, not markdown source, so "raw" is the record itself, exactly as the
 *  fallback renderer already shows an unknown kind. */
export const rawTurnHtml = record => `<pre class="turn-raw">${escapeText(JSON.stringify(record ?? {}, null, 2))}</pre>`;

// An initial child protects leading LF from HTML pre parsing; CR is encoded to prevent
// HTML newline normalization from changing the original input.
/** A user turn as the text the reader typed (#109): the wire's `src`, exactly, whitespace
 *  intact — the classic page's `{}`. A record without one falls back to the record view. */
export const rawTextHtml = record => typeof record?.src === "string"
  ? `<pre class="turn-raw turn-raw-text">${record.src.startsWith("\n") ? "<span></span>" : ""}${literalText(record.src)}</pre>`
  : rawTurnHtml(record);

/** Whether this turn shows raw: the per-turn override if there is one, else — for a user turn —
 *  the global preference; an assistant turn has no global. */
export function rawFor(unit, state) {
  if (state.rawTurns?.has(unit.key)) return !!state.rawTurns.get(unit.key);
  return unit.type === "user" && !!state.rawUser;
}

/** When the turn was typed (#112): the wire's `ts` on the user record, in the shared form —
 *  a clock time today, the date on older turns. */
function turnTime(unit) {
  const ts = unit.view?.source?.ts;
  const when = typeof ts === "number" && ts > 0 ? `<span class="turn-time" title="When this turn was sent">${escapeText(fmtTime(ts))}</span>` : "";
  // #257: how long the turn took, when the transcript recorded it — 19% of turns have no
  // duration, and those show nothing rather than a zero. Same class as the time, so the chip
  // needs no rule in the GENERATED stylesheet. #s706: it says what it is, "worked 45s" as Claude
  // Code's own "Worked for 45s", since a bare "45s" under a message meant nothing on a phone, where
  // no title shows.
  const reading = turnReading(unit.view?.source?.dur, unit.view?.source?.ans);
  const took = reading ? `<span class="turn-time" data-turn-reading title="${escapeText(reading.title)}">${escapeText(reading.text)}</span>` : "";
  return when + took;
}

/** The pending head's words (#314): how much of the earlier turns has arrived, when it is known. */
export function pendingHeadText(progress) {
  if (!progress || !progress.total) return progress?.retrying ? "Loading earlier turns — the connection dropped, trying again" : "Loading earlier turns…";
  const share = `${Math.min(100, Math.round((progress.got * 100) / progress.total))}%`;
  return progress.retrying ? `Loading earlier turns — ${share}, the connection dropped, trying again` : `Loading earlier turns — ${share}`;
}

/** Stage 2 (#s277, design/slow-links.md §6.2): a unit some of whose records have not arrived. The
 *  engine draws it at its height in the sums (`placeholderAt`), so what is inside only says what is
 *  coming: a turn's prompt by its number and label from the turn index — a reader who lands here
 *  knows where they are — and an answer or a group of steps by how much of it has arrived. */
function renderPlaceholder(unit) {
  const records = unit.to - unit.from + 1;
  const words = unit.type === "user"
    ? `<span class="placeholder-turn">Turn ${escapeText(String(unit.turn))}</span><span class="placeholder-label">${escapeText(unit.label || "")}</span>`
    : unit.type === "process" && records > 1
      ? `<span class="placeholder-label">Loading — ${records - unit.owed} of ${records} steps</span>`
      : `<span class="placeholder-label">Loading…</span>`;
  const root = element(`<div class="turn unit-placeholder placeholder-${unit.type}" data-kind="placeholder" role="status" aria-busy="true">${words}</div>`);
  root.dataset.unitKey = unit.key;
  root.dataset.unitFrom = unit.from;
  if (unit.type === "user") root.dataset.blockIndex = unit.from;
  return root;
}

export function renderUnit(unit, state) {
  if (unit.type === "pending") {
    // #314: the head of a tail-first open that has not arrived yet — a short card at the top of
    // what has, which the reader scrolls up to and waits at, as a chat app's "loading earlier
    // messages" row; never a tall blank standing in for the turns' height.
    const root = element(`<div class="turn pending-head" data-kind="pending" role="status"><span class="pending-head-spinner" aria-hidden="true"></span><span class="pending-head-text" data-pending-text>${escapeText(pendingHeadText(state.headProgress))}</span></div>`);
    root.dataset.unitKey = unit.key;
    root.dataset.unitFrom = unit.from;
    return root;
  }
  if (placeholderUnit(unit)) return renderPlaceholder(unit);
  // #s772: a page whose own address is no link (the native app's scheme) and no host link: none.
  const spot = unit.view?.id && !state?.noLinks
    ? `<button class="spot-link" type="button" data-spot-link="${escapeText(unit.view.id)}" aria-label="Copy a link to here" title="Copy a link to here"><span aria-hidden="true">#</span></button>`
    : "";
  const raw = rawFor(unit, state);
  const rawWhat = unit.type === "user" ? "as raw text — exactly as typed" : "as the raw record";
  const rawToggle = unit.view?.source && (unit.type === "user" || unit.type === "assistant")
    ? `<button class="spot-link raw-toggle ${raw ? "on" : ""}" type="button" data-raw-toggle="${escapeText(unit.key)}" aria-pressed="${raw}" aria-label="${raw ? "Show this turn rendered" : `Show this turn ${rawWhat}`}" title="${raw ? "Show this turn rendered" : `Show this turn ${rawWhat}`}"><span aria-hidden="true">{}</span></button>`
    : "";
  const body = raw ? (unit.type === "user" ? rawTextHtml(unit.view.source) : rawTurnHtml(unit.view.source)) : unit.view?.html;
  let html;
  if (unit.type === "user" && unit.view.command) {
    // A slash command (#113): a turn card, folded to its badge and argument preview until the
    // reader opens it — the classic page's command fold — with the outputs inside.
    const cmd = unit.view.command;
    const expanded = state.promptExpanded.has(unit.key);
    html = `<div class="turn user command" data-kind="user" data-record-kind="command" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}" data-turn="${unit.turn}"><div class="user-prompt command-card"><button class="command-head" type="button" data-prompt-toggle="${escapeText(unit.key)}" aria-expanded="${expanded}" title="${expanded ? "Fold this command" : "Show this command's arguments and output"}"><span class="command-badge">/${escapeText(cmd.name)}</span><span class="command-preview">${escapeText(cmd.preview)}</span>${cmd.lines ? `<span class="command-chip">${escapeText(cmd.lines)}</span>` : ""}<span class="command-chevron" aria-hidden="true">${expanded ? "⌃" : "⌄"}</span></button>${expanded ? `<div class="prompt-copy-shell expanded">${resultBodyHtml(body, APP_RESULT)}</div>` : ""}${renderPromptAttachments(unit.attachments)}</div>${turnTime(unit)}${spot}${rawToggle}${promptNoticesHtml(unit.attachments)}</div>`;
  }
  else if (unit.type === "user" && unit.view.peer) {
    // Another session's message (#s79, the owner's choice: a card from the left). It counts as a turn,
    // but it is not the person's: no right-hand bubble, no "exactly as typed" raw toggle.
    const peer = unit.view.peer;
    // #s890: a message agent-monitor relay typed is the same card, saying it was relayed, from
    // where, and the task whose note (signed by its sender) holds it.
    const relay = peer.relay ? relayHead(peer.relay) : null;
    const what = relay
      ? `<span class="peer-what" data-relay title="${escapeText(relay.whatTitle)}">${escapeText(relay.what)}</span>${relay.chips.map(c => `<span class="peer-mode" data-relay-chip="${escapeText(c.cls)}" title="${escapeText(c.title)}">${escapeText(c.text)}</span>`).join("")}`
      : `<span class="peer-what">another session</span>`;
    html = `<div class="turn peer" style="--peer-hue:${peerHue(peer.from)}" data-kind="peer" data-record-kind="peer" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}" data-turn="${unit.turn}"><div class="peer-card"><div class="peer-head"><span class="peer-glyph" aria-hidden="true">⇄</span><span class="peer-from">${escapeText(peer.from)}</span>${what}${peer.mode ? `<span class="peer-mode" title="The sending session's permission mode">${escapeText(peer.mode)}</span>` : ""}</div><div class="body markdown">${unit.view.html}</div>${renderPromptAttachments(unit.attachments)}</div>${turnTime(unit)}${spot}${promptNoticesHtml(unit.attachments)}</div>`;
  }
  else if (unit.type === "user" && unit.view.inbox) {
    // A relayed message from the person, verified (#s272): their bubble, headed by what the relay
    // says of it, the words it answers quoted above, the relay's instructions folded below.
    // What was typed is the element, not these words, so it has no raw toggle and is never raw.
    html = `<div class="turn user inbox" data-kind="user" data-record-kind="user" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}" data-turn="${unit.turn}"><div class="user-prompt">${inboxHeadHtml(unit.view.inbox)}<div class="prompt-copy-shell" data-prompt-key="${escapeText(unit.key)}"><div class="body markdown">${unit.view.html}</div></div>${renderPromptAttachments(unit.attachments)}${inboxDoHtml(unit, state)}</div>${turnTime(unit)}${spot}${promptNoticesHtml(unit.attachments)}</div>`;
  }
  else if (unit.type === "user" && typeof unit.view?.source?.src === "string" && !unit.view.source.src.trim() && unit.attachments.some(view => !isChangedNotice(view))) {
    // A prompt of pictures alone (#s617): the person's turn, on their side, as its pictures alone.
    // Nothing was typed (the record's `src`, what was typed, is empty; `source` is the record), so no
    // bubble with nothing in it, and no "as typed" toggle.
    html = `<div class="turn user user-images-alone" data-kind="user" data-record-kind="user" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}" data-turn="${unit.turn}"><div class="user-prompt">${renderPromptAttachments(unit.attachments)}</div>${turnTime(unit)}${spot}${promptNoticesHtml(unit.attachments)}</div>`;
  }
  else if (unit.type === "user") {
    // Drawn whole: whether it collapses is measured once it is mounted (`clampPrompts`, #s139).
    html = `<div class="turn user" data-kind="user" data-record-kind="user" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}" data-turn="${unit.turn}"><div class="user-prompt"><div class="prompt-copy-shell" data-prompt-key="${escapeText(unit.key)}"><div class="body markdown">${body}</div></div>${renderPromptAttachments(unit.attachments)}</div>${turnTime(unit)}${spot}${rawToggle}${promptNoticesHtml(unit.attachments)}</div>`;
  }
  else if (unit.type === "assistant") {
    const final = unit.view.phase === "final";
    const plan = unit.view.presentation === "proposed_plan";
    html = `<div class="turn assistant ${final ? "final-answer" : "assistant-unknown"} ${plan ? "proposed-plan" : ""}" data-kind="assistant" data-record-kind="assistant" data-phase="${escapeText(unit.view.phase)}" data-record-id="${escapeText(unit.view?.id || "")}" data-block-index="${unit.from}">${plan ? `<div class="proposed-plan-head"><span class="proposed-plan-icon">${svg("turns")}</span><div><span>Proposed plan</span><small>Review before implementation</small></div></div>` : final ? "" : '<span class="assistant-phase-label">Assistant message</span>'}<div class="body markdown">${body}</div>${spot}${rawToggle}</div>`;
  } else html = renderProcess(unit, state);
  const root = element(html);
  // The record id is the renderer's stable deep-link contract (`b<N>` today). Virtualized
  // units are materialized on demand before navigation, so the id belongs on the unit root.
  if (spot) root.id = unit.view.id;
  root.dataset.unitKey = unit.key;
  root.dataset.unitFrom = unit.from;
  return root;
}

// #s139: a long prompt is clamped by MEASURE, as the classic page's `clampBatch` does — never by
// its character count, which cannot know the bubble's width: 600 characters were 7 lines in a
// desktop bubble, under the old 246px clamp, so "Show fewer" hid one faded line (the owner); on a
// phone the same prompt is 14. A prompt collapses to PROMPT_CLAMP_LINES only when that hides at
// least PROMPT_MIN_HIDDEN more, so a collapse always buys real room.
export const PROMPT_CLAMP_LINES = 8;
export const PROMPT_MIN_HIDDEN = 4;
/** The lines a collapse would hide, for a prompt of `lines` line-heights — 0 when it should not. */
export function promptHiddenLines(lines) {
  const hidden = Math.round(lines - PROMPT_CLAMP_LINES);
  return hidden >= PROMPT_MIN_HIDDEN ? hidden : 0;
}
export const promptExpanderHtml = (key, expanded, hidden) => `<button class="prompt-expand" type="button" data-prompt-toggle="${escapeText(key)}" aria-expanded="${expanded}"><span>${expanded ? "Show fewer" : `Show ${hidden} more lines`}</span>${svg("chev")}</button>`;

/** The viewport's `afterMount`: attached, and before the engine measures (the classic page's rule —
 *  a clamp written after the measure would shrink a unit the engine had already placed). Every
 *  read first, in one layout pass, then every write. A re-render (a toggle) mounts afresh and is
 *  decided again, with the reader's choice in `state.promptExpanded`. */
export function clampPrompts(roots, state) {
  const reads = [];
  for (const root of roots) {
    for (const shell of root.querySelectorAll(".turn.user:not(.command) .prompt-copy-shell[data-prompt-key]")) {
      const body = shell.firstElementChild, style = getComputedStyle(body);
      const lh = parseFloat(style.lineHeight) || 23, top = parseFloat(style.paddingTop) || 0;
      reads.push({ shell, top, lines: (body.scrollHeight - top - (parseFloat(style.paddingBottom) || 0)) / lh });
    }
  }
  for (const { shell, top, lines } of reads) {
    const hidden = promptHiddenLines(lines);
    if (!hidden) continue;
    const key = shell.dataset.promptKey, expanded = state.promptExpanded.has(key);
    shell.parentElement.classList.add("prompt-collapsible");
    shell.style.setProperty("--prompt-pad-top", `${top}px`);
    shell.style.setProperty("--prompt-lines", String(PROMPT_CLAMP_LINES));
    if (!expanded) shell.classList.add("collapsed");
    shell.insertAdjacentHTML("beforeend", promptExpanderHtml(key, expanded, hidden));
  }
}

/** #s272: the chips of a relayed message's head, and the words it replies to. */
function inboxHeadHtml(inbox) {
  const chips = inboxChips(inbox, fmtTime).map(c => `<span class="inbox-chip" data-chip="${escapeText(c.cls)}" title="${escapeText(c.title)}">${escapeText(c.text)}</span>`).join("");
  const q = inbox.reply_to;
  const quote = q && typeof q.text === "string" && q.text
    ? `<blockquote class="inbox-quote">${q.from ? `<span class="inbox-quote-from">${escapeText(q.from)}</span>` : ""}<span class="inbox-quote-text">${literalText(q.text)}</span></blockquote>`
    : "";
  return `<div class="inbox-head"><span class="inbox-from">${escapeText(inbox.from)}</span>${chips}</div>${quote}`;
}

/** #s272: the relay's instructions to the agent, folded until the reader opens them — the prompt
 *  toggle's own state (`promptExpanded`), under a key of their own. */
function inboxDoHtml(unit, state) {
  const text = unit.view.inbox.do;
  if (typeof text !== "string" || !text) return "";
  const key = `${unit.key}#do`, open = state.promptExpanded.has(key);
  return `<div class="inbox-do${open ? " open" : ""}"><button class="inbox-do-h" type="button" data-prompt-toggle="${escapeText(key)}" aria-expanded="${open}">${escapeText(INBOX_DO_LABEL)}</button>${open ? `<div class="inbox-do-b">${literalText(text)}</div>` : ""}</div>`;
}

/** #s296: Claude Code's notice to the MODEL that a file it had read changed on disk
 *  (`edited_text_file`, `att_kind: "edited"`), written on the first turn after the change. It
 *  lands right after a prompt, so the projection puts it with the prompt's attachments, and it was
 *  drawn as a card under the person's bubble — "edited CLAUDE.md", a file nobody attached (the owner).
 *  It is a line of its own below the turn, from the left, the file's name still opening it. */
export function isChangedNotice(view) {
  return (view?.attachment?.att_kind || "") === "edited";
}

export function promptNoticesHtml(attachments = []) {
  return attachments.filter(isChangedNotice).map(view => {
    const h = view.attachment || {};
    const name = h.att_name || String(h.att_path || "a file").split("/").pop();
    const capability = attachmentCapability(h, { reveal: backend().local });
    const file = `<button class="turn-notice-file" type="button" data-attachment="${escapeText(view.id || "")}" data-attachment-action="${capability.action}" data-name="${escapeText(h.att_name || "")}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}" title="${escapeText(h.att_path || name)}">${escapeText(name)}</button>`;
    return `<div class="turn-notice" role="note">${file} changed on disk; the agent was shown what changed</div>`;
  }).join("");
}

function renderPromptAttachments(attachments = []) {
  attachments = attachments.filter(view => !isChangedNotice(view));
  if (!attachments.length) return "";
  // #171: the card names WHY the file is here before it names what a click does. `att_kind`
  // ("edited" / "ref" / "plan" / "file") is the reason the transcript recorded, the classic page
  // has always shown it beside the name, and this card — the one a previewable file actually
  // takes — was the only place the shell dropped it. Ranking is #166's: what was DONE outranks
  // what the UI offers, so the verb joins the title row and the affordance stays in the `small`
  // below. The image card is the exception: it IS the image, and its hint already says so, so a
  // kind of "image" would only repeat the medium — any OTHER kind on an image-shaped file (a
  // `ref` to a .png) is a real reason and still shows.
  const titleCopy = (h, name) => {
    const kind = String(h.att_kind || "file");
    const verb = kind === "image" ? "" : `<span class="prompt-file-kind">${escapeText(kind)}</span>`;
    return `<span class="prompt-file-title">${verb}<strong>${escapeText(name)}</strong></span>`;
  };
  const cards = attachments.map(view => {
    const h = view.attachment || {};
    const capability = attachmentCapability(h, { reveal: backend().local });
    const isImage = capability.action === "image";
    const source = h.att_datauri || (h.att_path && h.att_fsig ? backend().url(`/file?path=${encodeURIComponent(h.att_path)}&sig=${encodeURIComponent(h.att_fsig)}`) : "");
    // `data-name` so the viewer can title itself from what the CARD says even when the record
    // lookup misses (#144) — the lightbox reading "attachment" over a card that says "image.png"
    // is the visible fingerprint of that miss.
    const action = `data-attachment="${escapeText(view.id || "")}" data-attachment-action="${capability.action}" data-name="${escapeText(h.att_name || "")}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}"`;
    const ext = String(h.att_name || "file").split(".").pop().slice(0, 4).toUpperCase();
    // #s730: a file the card hands over goes to the share sheet where a tap opens it, and says so.
    const handed = handOver();
    const glyph = capability.action === "download" ? handed.glyph : capability.action === "copy" ? "⎘" : "↗";
    const hint = capability.action === "download" && handed.verb === "Share" ? "no inline preview · tap to share" : capability.hint;
    const card = isImage && source
      ? `<button class="prompt-attachment prompt-image" type="button" ${action} title="Open ${escapeText(h.att_name || "image")} in the pane"><span class="prompt-image-thumb"><img src="${escapeText(source)}" alt=""></span><span class="prompt-file-copy">${titleCopy(h, h.att_name || "image")}<small>${escapeText(capability.hint)}</small></span><span class="prompt-file-open" aria-hidden="true">⤢</span></button>`
      : `<button class="prompt-attachment prompt-file" type="button" ${action}><span class="prompt-file-icon">${escapeText(ext)}</span><span class="prompt-file-copy">${titleCopy(h, h.att_name || "Attachment")}<small>${escapeText(hint)}</small></span><span class="prompt-file-open" aria-hidden="true">${glyph}</span></button>`;
    // The card's own action, and beside it the file manager for a reader at this machine or the
    // file as a download for one elsewhere (#272, #s29) — never the same thing twice.
    const beside = besideOf(h);
    if (!beside || beside === capability.action) return card;
    const label = beside === "reveal" ? `Reveal ${escapeText(h.att_name || "this file")} in the file manager` : `${handed.verb} ${escapeText(h.att_name || "this file")}`;
    return `<span class="prompt-attachment-pair">${card}<button class="prompt-attachment-${beside}" type="button" data-attachment="${escapeText(view.id || "")}" data-attachment-action="${beside}" data-name="${escapeText(h.att_name || "")}" data-path="${escapeText(h.att_path || "")}" data-fsig="${escapeText(h.att_fsig || "")}" data-sig="${escapeText(h.att_sig || "")}" title="${label}" aria-label="${label}">${beside === "reveal" ? svg("folder") : handed.glyph}</button></span>`;
  }).join("");
  return `<div class="prompt-attachments" aria-label="Prompt attachments">${cards}</div>`;
}

const strip = html => String(html || "").replace(/<[^>]*>/g, " ").replace(/\s+/g, " ").trim();

/** Whether the finger was on another part of a run's head than its count of failed calls, which got the
 *  click (#s1344): Safari on an iPhone moves a tap to a control within its reach, and the count's 44px
 *  pass over the name and the badges next to it. Told by the record, as a redraw between the press and
 *  the click replaces the row. */
const pressedBeside = (on, count) => {
  const head = count.closest(".renderer-head"), pressed = on?.closest?.(".renderer-head");
  return !!head && !!pressed && !on.closest("[data-fail-jump]") && pressed.parentElement?.dataset.recordId === head.parentElement.dataset.recordId;
};

export function bindComponentEvents(root, state, actions) {
  root.addEventListener("click", event => {
    const rawToggle = event.target.closest("[data-raw-toggle]");
    if (rawToggle) { event.preventDefault(); event.stopPropagation(); const key = rawToggle.dataset.rawToggle; state.rawTurns.set(key, rawToggle.getAttribute("aria-pressed") !== "true"); actions.rerender(); return; }
    const spot = event.target.closest("[data-spot-link]");
    if (spot) { event.preventDefault(); event.stopPropagation(); actions.copySpot?.(spot.dataset.spotLink, spot); return; }
    const copy = event.target.closest(".cpy");
    if (copy) {
      const code = copy.closest(".fence")?.querySelector("pre");
      if (code) {
        const original = copy.textContent;
        const operation = navigator.clipboard?.writeText(code.textContent || "");
        if (!operation) { actions.toast?.("This browser does not support copying"); return; }
        operation.then(() => {
          copy.textContent = "Copied";
          setTimeout(() => { if (copy.isConnected) copy.textContent = original; }, 1200);
        }, () => actions.toast?.("Could not copy the code"));
      }
      return;
    }
    const offered = event.target.closest("[data-reference-path]");
    if (offered) {
      event.preventDefault(); event.stopPropagation();
      actions.openReferenceOffer?.({ path: offered.dataset.referencePath, fileSig: offered.dataset.referenceFsig || "", revealSig: offered.dataset.referenceSig || "" });
      return;
    }
    const reference = event.target.closest(".markdown a");
    if (reference) {
      const href = reference.getAttribute("href") || "";
      if (href.startsWith("/") || href.startsWith("file://")) {
        event.preventDefault();
        actions.openReference?.(href.replace(/^file:\/\//, ""));
        return;
      }
    }
    const child = event.target.closest("[data-child-session]");
    if (child) {
      // A fleet row is an `<a href="?session=…">`, so ⌘/ctrl/shift-click still opens it in a tab
      // — that is the anchor earning its href, and this handler must not swallow it. But a PLAIN
      // click has to stay IN-PAGE (#143): letting the navigation happen reloads the shell, and
      // the way back to the parent is an in-memory hint, so it died the instant it was written.
      // The Agents pane never had this because its row is a button, not a link.
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
      event.preventDefault();
      actions.openChild(child.dataset.childSession);
      return;
    }
    // The per-pane code bar (#115): size and wrap move THIS BLOCK (#173) — an ephemeral override
    // keyed by the record the pane belongs to, which the marked container carries so the click
    // and the markup name the same block. They used to call the page-wide preference, so every
    // bar reported a state no single block had; the keyboard still moves that baseline. Copy
    // joins this pane's code cells — no gutters, no +/− marks.
    const sizeStep = event.target.closest("[data-code-size]");
    if (sizeStep) { event.preventDefault(); event.stopPropagation(); actions.codeSize?.(codeRecordOf(sizeStep), Number(sizeStep.dataset.codeSize) || 0); return; }
    const wrapToggle = event.target.closest("[data-code-wrap]");
    if (wrapToggle) { event.preventDefault(); event.stopPropagation(); actions.codeWrap?.(codeRecordOf(wrapToggle)); return; }
    const codeCopy = event.target.closest("[data-code-copy]");
    if (codeCopy) {
      event.preventDefault(); event.stopPropagation();
      const box = codeCopy.closest(".codebox");
      const text = box ? [...box.querySelectorAll(".codecell")].map(cell => cell.textContent).join("\n") : "";
      const operation = navigator.clipboard?.writeText(text);
      if (!operation) { actions.toast?.("This browser does not support copying"); return; }
      // #s8: the button is an icon now, so it changes colour for a moment and the toast says it.
      operation.then(() => { codeCopy.classList.add("copied"); actions.toast?.("Copied this block"); setTimeout(() => codeCopy.classList.remove("copied"), 1200); }, () => actions.toast?.("Could not copy the code"));
      return;
    }
    // A cap expander (#108): reveal in place — the rows are already there — and remember a
    // small expansion so a re-render keeps it open; the viewport's observer measures the growth.
    const capMore = event.target.closest("[data-cap-more]");
    if (capMore) {
      event.preventDefault(); event.stopPropagation();
      const scope = capMore.closest(".codebox, .renderer-terminal, .renderer-body") || capMore.parentElement;
      const hidden = scope?.querySelector(`[data-cap-id="${CSS.escape(capMore.dataset.capMore)}"]`);
      if (hidden) hidden.classList.add("shown");
      rememberCap(state.capOpen, capMore.dataset.capRecord, capMore.dataset.capOrd, Number(capMore.dataset.capLines) || 0);
      capMore.remove();
      // #185: this branch reveals in place and never reaches `rerender`, so the growth arrives at
      // the engine through the observer instead — and parked at the tail the follow rule converges
      // on it and scrolls away the very lines the click revealed. The pin is the reader's to keep.
      actions.reshaped?.();
      actions.remember?.();
      return;
    }
    // #s222: Open all — every image of a group (or every file a send delivered) as a pane tab.
    const openAll = event.target.closest("[data-open-all]");
    if (openAll) { actions.openAll?.(openAll.dataset.openAll.split(" ").filter(Boolean)); return; }
    const openFiles = event.target.closest("[data-open-files]");
    if (openFiles) { try { actions.openFiles?.(JSON.parse(openFiles.dataset.openFiles)); } catch (_) {} return; }
    // #s1054: a count of failed calls, on a run's head or a section's, goes to them; it never
    // folds or unfolds the head it sits in. A tap on the name or a badge beside it is the head's,
    // though Safari gave it to the count (#s1344).
    const failJump = event.target.closest("[data-fail-jump]");
    if (failJump && !pressedBeside(actions.fingerOn?.(event), failJump)) { event.preventDefault(); actions.landOnFailure?.(failJump.dataset.failJump.split(" ").filter(Boolean)); return; }
    // #144: hand the clicked element over too. The card was rendered from data the view already
    // held, so whatever it is SHOWING is the truthful source; re-finding the record by id at
    // click time is a second, weaker path to the same value, and when it misses (a tail rewrite
    // replacing records, a stale id in a DOM that has not re-rendered) an embedded image has no
    // path or stamp to fall back on — `src=""` loads the page, `onerror` fires, and the reader is
    // told the image "cannot be opened" while its thumbnail sits right there.
    const attachment = event.target.closest("[data-attachment]");
    if (attachment) { actions.openAttachment(attachment.dataset.attachment, attachment.dataset.path, attachment.dataset.fsig, attachment.dataset.attachmentAction, attachment.dataset.sig, { src: attachment.querySelector("img")?.getAttribute("src") || "", name: attachment.dataset.name || "" }); return; }
    const prompt = event.target.closest("[data-prompt-toggle]");
    if (prompt) { const key = prompt.dataset.promptToggle; state.promptExpanded.has(key) ? state.promptExpanded.delete(key) : state.promptExpanded.add(key); actions.note?.("prompt", key); actions.rerender(); return; }
    const process = event.target.closest("[data-process-surface]");
    if (process && event.target.closest("[data-process-toggle]")) {
      const key = process.dataset.processKey;
      state.processFolds.set(key, !process.classList.contains("closed"));
      actions.note?.("fold", { key, open: process.classList.contains("closed") });
      state.processChosen.add(key); // the reader's word on this block (#250)
      actions.rerender(); return;
    }
    if (process && event.target.closest("[data-process-more]")) {
      const key = process.dataset.processKey;
      state.processExpanded.has(key) ? state.processExpanded.delete(key) : state.processExpanded.add(key);
      state.processChosen.add(key); // the reader's word on this block (#250)
      actions.rerender(); return;
    }
    if (process && event.target.closest("[data-process-bulk]")) {
      const key = process.dataset.processKey;
      const renderers = process.querySelectorAll("[data-renderer]:not(.noninteractive)");
      const open = [...renderers].some(renderer => renderer.classList.contains("closed"));
      // A STANDING intent on the section, not a sweep of what is on screen (#233). The owner:
      // "I selected 'expand all folds' for an agent process block, but future messages are still
      // coming folded… expand the meaning of 'unfold all' for the open turn to apply to all
      // future messages." An open turn keeps producing records, and stamping only the ones that
      // existed at the click left every later arrival to fall back to its own folded default.
      state.processBulk.set(key, open);
      state.processChosen.add(key); // the reader's word on this block (#250)
      // "Expand all" means EVERYTHING, so it lifts the "Show N more" cap first (#233). The owner:
      // "Expand all means first show xxx more, and then expand everything." Expanding details the
      // reader still cannot see is a control that only half works.
      if (open) state.processExpanded.add(key);
      else state.processExpanded.delete(key);
      // …and the same reasoning one level out (#251). A COLLAPSED section hides its whole body
      // (`.process-surface.closed .process-surface-body{display:none}`), so pressing this while
      // the section was shut expanded every record inside and showed the reader nothing at all —
      // worse, it left the state out of step, since the next press then COLLAPSED them, also
      // invisibly. Expanding opens the section it is expanding.
      //
      // The collapsing direction deliberately does NOT close the section: "collapse every detail"
      // and "hide the whole section" are different intentions, and the chevron beside this button
      // already does the second.
      if (open) state.processFolds.set(key, false);
      // Per-record choices inside the section are cleared, so the intent governs uniformly and
      // the next press can flip the whole section back rather than fighting leftovers.
      renderers.forEach(renderer => state.folds.delete(renderer.dataset.recordId));
      actions.rerender(); return;
    }
    const renderer = event.target.closest("[data-renderer]");
    if (renderer && event.target.closest("[data-renderer-children-bulk]")) {
      const descendants = renderer.querySelectorAll(".renderer-children [data-renderer]:not(.noninteractive)");
      const open = [...descendants].some(item => item.classList.contains("closed"));
      descendants.forEach(item => state.folds.set(item.dataset.recordId, !open));
      actions.rerender(); return;
    }
    if (renderer && event.target.closest(".renderer-head") && !renderer.classList.contains("noninteractive")) {
      // The head's click cycle (#129, #s698, shared/tool-head.js): folded → the output → the
      // output and the whole command → folded. A target that already fits keeps the plain
      // toggle, so a short call still costs one click to open and one to close.
      const id = renderer.dataset.recordId;
      const target = renderer.querySelector(":scope > .renderer-head > .renderer-target");
      const full = !!state.fullTargets?.has(id);
      const clipped = full || (!!target && target.scrollWidth - target.clientWidth > 1);
      // The step is REMEMBERED where the click left it, and derived from what the head shows
      // only where no click did (a remembered fold, a search that showed the command).
      const at = state.headSteps?.has(id) ? state.headSteps.get(id) : headStepOf(!renderer.classList.contains("closed"), full);
      const step = nextHeadStep(at, clipped);
      state.headSteps?.set(id, step);
      const next = headStepState(step);
      state.folds.set(id, !next.open);
      actions.note?.("fold", { key: id, open: next.open });
      if (state.fullTargets) {
        if (next.full) state.fullTargets.add(id);
        else state.fullTargets.delete(id);
      }
      actions.rerender();
    }
  });
}
