// mdrev's embedded viewer, as a guest in the preview pane (#270) — design/mdrev-in-the-preview-pane.md.
//
// The monitor serves the mdrev release PINNED into it (#274, `vendor/mdrev`): the page learns the
// version from `data-mdrev` and imports the bundle from `/mdrev/<version>/` only when a text file is
// first shown, so a shell that never previews one never loads it. Since #s13 (mdrev 1.1.21) the pane
// hands it every text file, not only Markdown (`preview.js` `mdrevTakes`): mdrev shows a Markdown path
// as a document and any other as source code — highlighted, its lines numbered, no notes — deciding
// by the path, which is why held text keeps its real name. Where the file came from decides how much
// of mdrev it gets:
//
//  * Markdown the transcript CARRIES (`item.text`) — the owner: "only show a cleanly rendered
//    viewer (as a reader)". The monitor holds the text for mdrev's contract and the mount declares
//    no history, no notes and no toolbar — mdrev's own word for a document inside a page that has
//    chrome of its own. The keys stay.
//  * a Markdown FILE the page holds a `/file` stamp for — the whole viewer: redlines against the
//    file's own git history and review notes in its checkout, on mdrev's toolbar. Notes run on
//    mdrev's CLI under node; a monitor with no node refuses them and keeps the history.
//
// Both go through mdrev's HTTP contract under `/api/mdrev`; its in-process `client` seam needs
// internals the released bundle does not export (the design says why). Either goes to a tab of its
// own (#271): `/markdown` serves the viewer as the whole page, at the reader's document and range.

import { assets, backend } from "./backend.js";
import { viewRoot } from "./view-root.js";

const CONTRACT = "/api/mdrev";
// #s10: the detached tab mounts the guest under a prefix of its own, which ALSO answers mdrev's
// shared review (threads, pairing, a Push) — the owner: "maybe not in the main interface, but in the
// full detached view". The page's own calls (hold, open, resolve) stay on CONTRACT; only the guest's
// contract prefix differs, so the pane cannot reach a review store even by a crafted request.
const REVIEW_CONTRACT = "/api/mdrev-review";
const MARKDOWN = /\.(md|markdown|mdown|mkd)$/i;

/** Whether mdrev shows this name as a DOCUMENT (with notes and shared review), by extension — the
 *  same test as mdrev's own; any other text it shows as source code (#s13). */
export const isMarkdownName = name => MARKDOWN.test(String(name || ""));

/** The pinned mdrev release's version, or "" from a server that carries none; the host's own bundle's
 *  where it carries one (`assets`, #s595), whatever release each server pins. */
export const mdrevVersion = () => assets()?.mdrevVersion || backend().mdrevVersion();

/** Where a path of the bundle loads from: the host's own copy (`assets`), else the server's. */
const bundleUrl = (path, handle) => (assets() ? assets().mdrevUrl(path) : handle.mdrevUrl(path));

let loading = null;
/** The version this page found the monitor serving in place of the one it was loaded with (#s352),
 *  until the mount that found it has said so. */
let updatedTo = "";

/** One release's bundle: its stylesheet (scoped under `.mdrev-host` by mdrev's build, so nothing in
 *  it reaches the shell) and its entry module. */
function importBundle(version, handle) {
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.href = bundleUrl(`/mdrev/${version}/mdrev.css`, handle);
  viewRoot.sheets().appendChild(link);
  return import(bundleUrl(`/mdrev/${version}/mdrev.js`, handle)).catch(error => { link.remove(); throw error; });
}

/** The mdrev version the monitor serves NOW, read off its smallest page (`/markdown`, the detached
 *  page, under 2 KiB, which carries `data-mdrev` as this page does); "" when it cannot be read. */
async function servedVersion(handle) {
  try {
    const response = await handle.mdrevFetch("/markdown", { cache: "no-store" });
    if (!response.ok) return "";
    return /data-mdrev="([^"]*)"/.exec(await response.text())?.[1] || "";
  } catch { return ""; }
}

/** The bundle, once per page. A failed load is forgotten, so the next document tries again instead
 *  of inheriting the failure.
 *
 *  #s352: a page outlives the monitor that served it. The monitor serves only the release pinned
 *  into it, so after an upgrade that moved the pin (its LaunchAgent restarts it onto the new build)
 *  a page loaded before it asks for a bundle the monitor answers 404, and the pane fell back to its
 *  plain text: the owner saw a Markdown file as raw source. So a failed load asks the monitor which
 *  version it serves and, when that is another, loads that one. An older shell with a newer bundle
 *  is the safe way round: what the host passes is mdrev's embedding contract, and the bundle then
 *  talks to the routes of the monitor that shipped it. A host that carries its own bundle (`assets`,
 *  #s595) asks no server: its release is the one it pins, whatever each server serves. */
function loadMdrev(version, handle) {
  if (!loading) {
    loading = importBundle(version, handle).catch(async error => {
      if (assets()) throw error;
      const now = await servedVersion(handle);
      if (!now || now === version) throw error;
      const module = await importBundle(now, handle);
      handle.mdrevMoved(now);
      updatedTo = now;
      return module;
    }).catch(error => { loading = null; throw error; });
  }
  return loading;
}

/** #s352: the version the monitor was found to serve in place of the page's own, once — the first
 *  mount after the discovery tells the reader, and later ones do not. */
function takeUpdate() {
  const version = updatedTo;
  updatedTo = "";
  return version;
}

const theme = () => viewRoot.theme();

/** The collection name for Markdown the transcript carries (the monitor's `held` store). */
const HELD = "held";

async function answer(response) {
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  return response.json();
}

/** Hand the monitor text to hold for mdrev's contract: content-addressed, so the same text always
 *  comes back under the same path and capability. */
async function hold(name, text, handle) {
  return answer(await handle.mdrevFetch(`${CONTRACT}/hold`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ name: name || "document.md", text }),
  }));
}

/** A reader of held text: no history, no notes and no toolbar — the owner's "only show a cleanly
 *  rendered viewer (as a reader)". */
const reader = held => ({ root: held.root, path: held.path, cap: held.cap, isGit: false, review: false, annotate: false, toolbar: "none" });

/** The mount's facts for a file on this machine, from the file's own `/file` stamp. */
async function opened(path, sig, handle) {
  const open = await answer(await handle.mdrevFetch(`${CONTRACT}/open?path=${encodeURIComponent(path)}&sig=${encodeURIComponent(sig || "")}`, { cache: "no-store" }));
  // The leave is the monitor's to give: history always (from git), notes only where it has a node
  // to run mdrev's CLI — mdrev's own format is written through nothing else.
  return { root: open.root, path: open.path, cap: open.cap, isGit: open.isGit, review: open.review, annotate: open.annotate, name: open.name };
}

/** The mount's facts for one tab: which collection, which document, its capability, and how much
 *  of mdrev it gets — and whether it is the FILE (`held: false`) or text the monitor holds.
 *
 *  #s27, the owner: a file the transcript carried (a compaction's `file` attachment, which keeps the
 *  text the agent had in context) opens as ITSELF while it is still on disk with a stamp — mdrev's
 *  whole viewer, its history and display menu, as a Read target opens — where it used to open the
 *  carried text in the bare reader, which on a phone did not read as mdrev at all. The carried text
 *  is what shows when the file is gone.
 *
 *  Every step asks `handle`, the server the mount began on (#s595): the view may be mounted on
 *  another machine's while the open is out, and the carried text belongs to the first. */
async function factsFor(item, handle) {
  if (item.path && item.fsig) {
    try { return { ...(await opened(item.path, item.fsig, handle)), held: false }; }
    catch (error) { if (item.text == null) throw error; }
  }
  if (item.text != null) return { ...reader(await hold(item.name, item.text, handle)), held: true };
  return { ...(await opened(item.path || "", item.fsig, handle)), held: false };
}

/** The capability for another document of the collection the reader moved to — the one `resolve`
 *  mints for a link, asked in the name of the document the mount was given. "" when refused. */
async function capFor(root, origin, target, handle) {
  try {
    const caps = await answer(await handle.mdrevFetch(`${CONTRACT}/resolve?root=${encodeURIComponent(root)}`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ from: origin, targets: [target] }),
    }));
    return caps.caps?.[0] || "";
  } catch { return ""; }
}

/**
 * Mount mdrev on `el` and keep up with the reader: `place` is where they are — the document, the
 * capability that opens it, the range they chose — and the mount element names it (the dataset
 * mdrev's guide shapes, §10). A theme toggle remounts at that place, since mdrev cannot re-theme a
 * live mount; `moved` hears every move. `handle` is the server the mount began on, and `contract`
 * the prefix of its routes the guest is given.
 */
function mountAt(mountMdrev, el, facts, moved, handle, contract) {
  const origin = { path: facts.path, cap: facts.cap || "" };
  const place = { root: facts.root, path: facts.path, cap: origin.cap, range: facts.range || null };
  // A key pressed while the reader is engaged with it is mdrev's (shared/keymap.js tracks the same
  // engagement mdrev does: the last click or focus inside). NOT focusable: measured in Chrome, a
  // `tabindex` on mdrev's host turned a single key press into thousands of trusted keydowns on it.
  el.dataset.guestKeys = "";
  const show = () => {
    Object.assign(el.dataset, { contract, root: place.root, path: place.path, cap: place.cap });
    for (const key of ["from", "to", "since"]) {
      const value = place.range?.[key];
      if (value) el.dataset[key] = value; else delete el.dataset[key];
    }
    moved?.(place);
  };
  const onNavigate = (path, range) => {
    place.range = range || null;
    if (path && path !== place.path) {
      place.path = path;
      place.cap = path === origin.path ? origin.cap : "";
      if (!place.cap) capFor(place.root, origin, path, handle).then(cap => { if (place.path === path) { place.cap = cap; show(); } });
    }
    show();
  };
  let mounted = null;
  const mount = () => {
    const at = place.cap ? place : { ...place, ...origin };
    mounted = mountMdrev(el, { contract, ...facts, path: at.path, cap: at.cap || undefined, range: at.range || undefined, theme: theme(), onNavigate });
  };
  show();
  mount();
  const watch = new MutationObserver(() => { mounted?.unmount(); mount(); });
  watch.observe(viewRoot.themeElement(), { attributes: true, attributeFilter: ["data-theme"] });
  return {
    place,
    unmount() { watch.disconnect(); mounted?.unmount(); mounted = null; },
    /** mdrev's own print (#s30): the document alone on the paper, under its own name — on iOS too
     *  since mdrev 1.1.29 (#s58), whose isolation lasts until afterprint. */
    print() { mounted?.print?.(); },
  };
}

/**
 * Mount mdrev on `el` for `item`. Resolves to a handle — `unmount()`, the reader's `place`, and
 * `href()`, the address of a tab of its own for it (#271) — or null from a server that carries no
 * mdrev. Rejects when this document cannot be mounted — the pane then shows the text exactly as it
 * did before mdrev.
 */
export async function mountMarkdown(el, item, { review = false } = {}) {
  // The server the reader opened the document on, for every request of this mount (#s595).
  const handle = backend();
  const version = assets()?.mdrevVersion || handle.mdrevVersion();
  if (!version) return null;
  const [{ mountMdrev }, facts] = await Promise.all([loadMdrev(version, handle), factsFor(item, handle)]);
  // #s12: the phone's review sheet mounts on the review prefix (#s10); the pane never does.
  const { held, ...mount } = facts; // `held` is the pane's to know, not an option of mdrev's
  const { place, unmount, print } = mountAt(mountMdrev, el, mount, undefined, handle, handle.mdrevUrl(review ? REVIEW_CONTRACT : CONTRACT));
  const carried = held ? { name: item.name || "", text: item.text } : null;
  return {
    place,
    unmount,
    /** Whether the mount shows text the monitor holds rather than the file itself. */
    held,
    /** #s352: the mdrev version this mount loaded in place of the page's own, because the monitor
     *  was upgraded while the page was open; "" otherwise, and on every later mount. */
    updated: takeUpdate(),
    print,
    /** Whether this server offers shared review (#s733): see `reviewOffered`. */
    reviewOffered: () => reviewOffered(handle, place),
    /** The address a tab of its own finds this document by (`standaloneQuery`), for whichever page
     *  the host opens tabs at (#s433); for held text, first leave the tab its own copy (`window.open`
     *  copies this page's sessionStorage into the tab it makes), so a monitor restart that empties
     *  the store cannot strand a tab the reader keeps open. */
    query() {
      if (carried) carry(place.path, carried);
      return standaloneQuery(place);
    },
  };
}

/** Whether `handle`'s server offers shared review (#s733, the owner on #s732: the phone's Review control
 *  is "hidden where shared review is not set up"): its review prefix answers a document's review
 *  state, where a monitor with no mdrev viewer key answers 404, its prefix then being the pane's own
 *  (#s6, #s10). Anything but a 404 counts as offered, so the sheet itself says what went wrong. Only
 *  that yes is kept, once per server: a 404 (which costs the server no mdrev-cli run) is asked again
 *  with the next document, since shared review may be set up while the page stays open, and a 404 can
 *  be that one document's own (gone since it opened); so is a request that fails. */
const reviewAnswers = new WeakMap();
function reviewOffered(handle, place) {
  if (!reviewAnswers.has(handle)) {
    const query = new URLSearchParams({ root: place.root || "", path: place.path || "", cap: place.cap || "" });
    const asked = handle.mdrevFetch(`${REVIEW_CONTRACT}/review?${query}`, { cache: "no-store" })
      .then(response => response.status !== 404, () => false);
    reviewAnswers.set(handle, asked);
    asked.then(offered => { if (!offered && reviewAnswers.get(handle) === asked) reviewAnswers.delete(handle); });
  }
  return reviewAnswers.get(handle);
}

// ------------------------------------------------------------------------ a tab of its own (#271)

/** What a tab's address carries for the document the reader is on: the same collection, document
 *  and capability — nothing the tab could not already ask the routes for — and the range they
 *  chose, so it opens where they were. The query alone (#s433): the page it goes after is the host's
 *  to choose (the view's `detachTo`), the server's `/markdown` by default (`standaloneHref`). */
export function standaloneQuery({ root, path, cap, range }) {
  const query = new URLSearchParams({ root: root || "", path: path || "", cap: cap || "" });
  if (range?.from) query.set("from", range.from);
  if (range?.to && range.to !== "WORKTREE") query.set("to", range.to);
  if (range?.since) query.set("since", range.since);
  return String(query);
}

/** The server's own tab for a document: its `/markdown` page with `standaloneQuery`. */
export function standaloneHref(place) {
  return backend().mdrevUrl(`/markdown?${standaloneQuery(place)}`);
}

/** What a tab's address carries, as `standaloneHref` wrote it. */
export function standaloneFacts(search) {
  const query = new URLSearchParams(search);
  const from = query.get("from"), to = query.get("to"), since = query.get("since");
  // Any one of the three is a range: `to` alone is a plain read of the document at that revision.
  const range = from || to || since ? { from: from || null, ...(to ? { to } : {}), ...(since ? { since } : {}) } : null;
  return { root: query.get("root") || "", path: query.get("path") || "", cap: query.get("cap") || "", range };
}

const carryKey = path => `mdrev-held:${path}`;

function carry(path, held) {
  try { sessionStorage.setItem(carryKey(path), JSON.stringify(held)); } catch { /* too large for the store: the monitor's copy serves */ }
}

function carried(path) {
  try { return JSON.parse(sessionStorage.getItem(carryKey(path)) || "null"); } catch { return null; }
}

/** A document a tab cannot show, and what the reader can do about it. */
export class Unavailable extends Error {}

/** The facts for the document a tab's address names. Held text is held again from the tab's own
 *  copy when it has one — content-addressed, so it returns under the same path and capability — and
 *  otherwise must still be in the monitor's store; a file goes through `open`, the pane's own
 *  guards, with the stamp the address carries. */
async function standaloneMount(want, handle) {
  if (want.root === HELD) {
    const copy = carried(want.path);
    if (copy?.text != null) {
      const held = await hold(copy.name, copy.text, handle);
      return { ...reader(held), name: copy.name || held.name };
    }
    const probe = await handle.mdrevFetch(`${CONTRACT}/text?root=${HELD}&path=${encodeURIComponent(want.path)}&cap=${encodeURIComponent(want.cap)}`, { cache: "no-store" });
    if (probe.status === 404) throw new Unavailable("This text is no longer held — the monitor has restarted or let it go. Open it again from its session.");
    if (!probe.ok) throw new Unavailable(`This document cannot be opened here (HTTP ${probe.status}).`);
    return { ...reader(want), name: want.path.split("/").pop() };
  }
  const abs = want.root === "/" ? `/${want.path}` : `${want.root.replace(/\/+$/, "")}/${want.path}`;
  try {
    return await opened(abs, want.cap, handle);
  } catch (error) {
    if (/HTTP 401/.test(error.message)) throw new Unavailable("Reading local files requires pairing — run `agent-monitor --pair`.");
    throw new Unavailable(`This document cannot be opened here (${error.message}).`);
  }
}

/**
 * A tab's document (#s433, `mountDetached`'s Markdown): the document the address `search` names, as
 * the whole of `el`. The address follows the reader — a move to another range or document is told to
 * `moved` with the query that names the new place (`standaloneQuery`), which the page writes into its
 * own address, so a reload or a copied link lands where they were. The theme is the view root's (the
 * detached element's), and a change to it remounts at the reader's place.
 */
export async function mountStandalone(el, search = location.search, moved = () => {}) {
  const want = standaloneFacts(search);
  const handle = backend();
  const version = assets()?.mdrevVersion || handle.mdrevVersion();
  if (!version) throw new Unavailable("This server carries no Markdown viewer.");
  if (!want.root || !want.path) throw new Unavailable("This address names no document.");
  const [{ mountMdrev }, facts] = await Promise.all([loadMdrev(version, handle), standaloneMount(want, handle)]);
  const name = facts.name || want.path;
  return mountAt(mountMdrev, el, { ...facts, range: want.range }, place => moved({ title: place.path.split("/").pop() || name, query: standaloneQuery(place) }), handle, handle.mdrevUrl(REVIEW_CONTRACT));
}
