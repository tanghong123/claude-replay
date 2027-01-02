// The web app as one mount (#s551, design/app-mount.md, stage 2): `mountApp` draws the app shell
// (#s429, design/session-view-component.md, stage 3; #s430, design/session-list-component.md, stage 2)
// into an element: the app around the session list and one session view. It keeps what is the app's
// — the drawer and the sidebar's frame, the brand and its version, the theme, write mode, the session
// search layer (⌘K) and the toast — and places the session list (session-list-view.js) and the session
// view (session-view.js) in it, mounting each as a host would. The monitor's page is its first host
// (app.js); the kit carries it for the native app from a second entry, `native-app.js`, which no host
// is offered (design/app-mount.md, "Kept for the native app, as `frame` is").
import { svg } from "./icons.js";
import { checkAssets, useBackend } from "./backend.js";
import { mergedBackend } from "./merged-source.js";
import { machineNote, machineShortLabel } from "./session-list.js";
import { APP_SHELL_MARKUP } from "./app-shell-markup.js";
import { onPhone, WIDE_PHONE_QUERY } from "./shared/capabilities.js";
import { sharedKeyboardFrame } from "./phone-keyboard.js";
import { controlState, indexState, persist as persistIndex, searchState, selectedRow } from "./state.js";
import { sessionFilterBuckets, FILTER_BUCKETS, FILTER_LABELS } from "./shared/state-labels.js";
import { bindKeymap, hintFor } from "./shared/keymap.js";
import { parseJumpQuery, listHasCome, emptyJumpMessage, PAST_SHOWN, readPast, dropPast, keepPast } from "./jump-query.js";
import { ConversationSearch, scopeLine, headNote, emptyLine, nothingLine, machinesLine, whoSaid, quoted, agoText } from "./conversations.js";
import { toastTime } from "./toast-time.js";
import { escapeText } from "./view-model.js";
import { mountSessionList, OPTIONAL_CONTROLS as LIST_CONTROLS } from "./session-list-view.js";
import { mountSessionView, OPTIONAL_CONTROLS as VIEW_CONTROLS } from "./session-view.js";
import { page, viewRoot } from "./view-root.js";
import { arrangeApp, GLIDE_MS, islandSide, LIST_MIN, onScreenTurn, saysPhone } from "./pane-layout.js";

/** Every option `mountApp` takes; any other name is refused (stage 2: one server; stage 3, #s595:
 *  several machines and the assets the app carries; stage 4, #s596: the native app's own). Each is in
 *  the kit's list beside `VIEW_WITHHELD` too (`kit.rs`), which holds it out of the guide and the
 *  declarations: no host is offered the mount. */
export const MOUNT_OPTIONS = Object.freeze(["backend", "machines", "assets", "version", "theme", "show", "onMachines", "reviewSheet", "frame"]);

/** The theme the app opens in (#s596): the reader's stored "dark"; with nothing stored, the start
 *  theme the app passed ("light" or "dark"); else null, the page's own, as a stored "light" leaves it. */
export const themeToStart = (stored, start) => (stored === "dark" ? "dark" : stored == null && (start === "dark" || start === "light") ? start : null);

// The session view's handle and the session list's, once each is mounted (below). Module-wide, since
// native mode's activation reaches them after the mount (`installNativeController`). The view's is
// declared first: the drawer's set-up runs before the view mounts and asks it to close a sheet that
// cannot be open yet; the list's options read it as the list draws.
let viewHandle = null;
let listHandle = null;
// ⌘K over a list that changes while it is open (#s1424): whether a list has come, the markup last
// written into the results, whether an arrow moved the choice since the box was last typed in, and
// the press the results wait for. Module-wide, since the list's options reach them.
let listCame = false, resultsWritten = null, jumpMoved = false;
// …and (#s1437) the search in all conversations behind its second group, and whether the reader asked for
// the names past the sixth.
let conversations = null, namesOpen = false;
let jumpHeld = false, jumpWanted = false, jumpRelease = 0;
// …and (#s1483) what it was closed with (the words stand in the field), the place in the results to go back
// to until the reader moves, how far down the page put the results for it (null: not yet), and whether an
// arrow was pressed since the box was opened or typed in.
let jumpLeft = null, jumpBack = null, jumpPut = null, jumpArrowed = false;
// Whether the page holds the web app already: it is drawn once per page and never taken away.
let appMounted = false;

/** Draw the web app into `element`, a wrapper the page gives it (design/app-mount.md, "One entry
 *  point, once per page"): the app's `#app` and its three fixed layers (⌘K's, the confirm dialog and
 *  the toast) go in as siblings, as the page's body held them, and the wrapper draws no box of its own
 *  (`.app-mount`). The element must be on the page and empty (nothing in it but white space), and the
 *  page must hold no `#app` of its own, since the app finds its elements by id. It returns nothing: no
 *  member changes a mounted app. It is called once per page and never undone, since the web app is
 *  built on what a page has one of (its stores, the page's backend handle, mdrev's bundle, the ids it
 *  finds its elements by, the document's keymap, the address and the storage keys); a second call
 *  throws, and a refused call draws nothing, so it may be made again.
 *
 *  Options, each named in `MOUNT_OPTIONS`; any other name is refused. It takes `backend` or
 *  `machines`, one of the two:
 *  - `backend`: the server the web app reads, a backend handle (`backendHandle()`). The page's
 *    components read it from the start (`useBackend`), the list's index, write mode's pairing and the
 *    view alike.
 *  - `machines` (the native app's, #s595, design/app-mount.md, "One list over every machine"): the
 *    machines it reads, `[{ machine, label, handle }]` as `mergedBackend` takes them, never empty. The
 *    list reads all of them at once (`mergedBackend`), each row and project head naming its machine;
 *    the view is mounted on the first machine's handle until a row opens, and mounted again on a
 *    row's own machine when the reader opens a row of another, so every call it makes goes to the
 *    machine the session runs on. A remount loses what the view's unmount does (the draft, the
 *    pane's tabs, the search). The ids the list and the view pass each other are mapped (the address
 *    and the list hold `<machine>/<id>`, the view the machine's own); write mode follows the open
 *    session's machine (off, with no session open); ⌘K's rows name their machine. It takes `assets`.
 *    An entry may also give the machine's own `address` (#s772, design/app-mount.md, "Copy link"), an
 *    http(s) address with no user or password in it: the monitor's page there, its root (such as
 *    `https://<name>.ts.net:2727/`, never the `/pair` page the app paired at). A record's Copy link then
 *    copies that page for the session (`<address>?session=<its own id>#<record>`, the address's own
 *    path kept, its query and hash not), which opens outside the app.
 *    A machine with none offers no Copy link on a page that is not http(s), the native app's scheme,
 *    whose own address is useless outside it.
 *  - `assets`: where mdrev's bundle and the Mermaid runtime load from when the app carries them
 *    itself, `{ mdrev, mdrevVersion, mermaid }`, passed to the view as it is (the view's doc comment
 *    says each); `machines` requires it, since no one machine's bundle may serve every machine. The
 *    mount names the runtime in the page's head where the page names none.
 *  - `version`: the release the brand names (`v<version>`), "dev" without one. The view is given it
 *    too, and a saved viewport history names it as the page's own (#s1135).
 *
 *  The native app's own (stage 4, #s596, design/app-mount.md, "Kept for the native app"), each
 *  optional:
 *  - `theme`: "light" or "dark", the theme to start in where the reader has stored none (the native
 *    app sets it from the device's appearance); a stored one wins, and the theme toggle stores the
 *    reader's choice as on the monitor's page.
 *  - `show`: the optional controls the app switches off, by name, as `{ detach: false }`: the view's
 *    (`reading`, `history`, `detach`) and the list's (`filter`, `hiding`, `arrangements`), each passed
 *    on to the part that declares it; true or false only.
 *  - `onMachines`: the function a Machines row calls, in the sidebar's nav after Search, and a glyph
 *    on the rail after the filter (the owner on #s553: "A Machines row in the sidebar (native app only)"):
 *    the native app's way into its pairing and machines screens. Neither is drawn without it.
 *  - `reviewSheet`: passed on to the view (the owner on #s555): `true` offers the pane's Review and its
 *    sheet at every width, where a phone reader alone is offered them otherwise.
 *  - `frame`: passed on to the view (its doc comment says it): the native app's frame for an
 *    agent's HTML page, on a scheme of its own. */
export function mountApp(element, options = {}) {
if (appMounted) throw new Error("mountApp draws the web app once per page, and this page holds it already");
/** A value as a refusal names it: its JSON, or its kind where it has none (a function, a BigInt). */
const said = value => { try { return JSON.stringify(value) ?? `a ${typeof value}`; } catch { return `a ${typeof value}`; } };
if (options === null || typeof options !== "object" || Array.isArray(options)) throw new Error(`mountApp takes its options as an object, not ${said(options)}`);
for (const name of Object.keys(options)) if (!MOUNT_OPTIONS.includes(name)) throw new Error(`mountApp takes no option named ${name}; its options are ${MOUNT_OPTIONS.join(", ")}`);
if (options.backend != null && options.machines != null) throw new Error("mountApp reads one server (its backend) or several machines (its machines), not both");
if (options.backend == null && options.machines == null) throw new Error("mountApp needs its backend: the server the web app reads, as a backend handle (backendHandle()), or the machines it reads");
if (options.backend != null && typeof options.backend.fetch !== "function") throw new Error(`mountApp takes its backend as a backend handle (backendHandle()), not ${said(options.backend)}`);
if (options.machines != null && !(Array.isArray(options.machines) && options.machines.length)) throw new Error(`mountApp takes its machines as a list of { machine, label, handle }, never empty, not ${said(options.machines)}`);
for (const entry of options.machines || []) {
  if (entry?.address == null) continue;
  let url = null;
  try { url = new URL(String(entry.address)); } catch (_) { /* refused below */ }
  // A user or password in it would be copied into every link the reader shares; the refusal names the
  // address without them, since a host may log what a mount says.
  const credentials = !!url && !!(url.username || url.password);
  const shown = credentials ? said(`${url.protocol}//…@${url.host}${url.pathname}`) : said(entry.address);
  if (typeof entry.address !== "string" || !url || (url.protocol !== "http:" && url.protocol !== "https:") || credentials) throw new Error(`mountApp takes a machine's address as its own http(s) address, the page a copied link opens, with no user or password in it, not ${shown}`);
}
if (options.machines != null && options.assets == null) throw new Error("mountApp takes its machines with its assets: where mdrev's bundle and the Mermaid runtime load from, which no one machine may serve for every machine");
checkAssets(options.assets ?? undefined, "mountApp");
if (options.version != null && typeof options.version !== "string") throw new Error(`mountApp takes its version as a string, the release its brand names, not ${said(options.version)}`);
if (options.theme != null && options.theme !== "light" && options.theme !== "dark") throw new Error(`mountApp takes its theme as "light" or "dark", the theme to start in, not ${said(options.theme)}`);
if (options.show != null && (typeof options.show !== "object" || Array.isArray(options.show))) throw new Error(`mountApp takes show as an object naming the controls it switches off, as { detach: false }, not ${said(options.show)}`);
for (const [name, shown] of Object.entries(options.show || {})) {
  if (!VIEW_CONTROLS.includes(name) && !LIST_CONTROLS.includes(name)) throw new Error(`mountApp has no optional control named ${name}; the controls it switches off are ${[...VIEW_CONTROLS, ...LIST_CONTROLS].join(", ")}`);
  if (typeof shown !== "boolean") throw new Error(`mountApp shows ${name} or not by true or false, not ${said(shown)}`);
}
if (options.onMachines != null && typeof options.onMachines !== "function") throw new Error(`mountApp takes onMachines as the function its Machines row calls, not ${said(options.onMachines)}`);
if (options.reviewSheet != null && typeof options.reviewSheet !== "boolean") throw new Error(`mountApp offers the review sheet at every width or not by true or false, not ${said(options.reviewSheet)}`);
if (options.frame != null && typeof options.frame !== "function") throw new Error(`mountApp takes its frame as a function from a page's HTML to the address its frame loads, not ${said(options.frame)}`);
if (!element) throw new Error("mountApp draws into an element the page gives it, and none was given");
if (!element.isConnected) throw new Error("mountApp draws into an element on the page, and this one is not on it");
if (page.byId("app")) throw new Error("mountApp draws the web app's #app, and this page holds one already");
if ([...element.childNodes].some(node => !(node.nodeType === 3 && !node.data.trim()))) throw new Error("mountApp draws into an empty element; this one holds the host's nodes");
const merged = options.machines ? mergedBackend(options.machines) : null;
appMounted = true;
useBackend(options.backend || options.machines[0].handle);
element.classList.add("app-mount");
element.innerHTML = APP_SHELL_MARKUP;
// The view's diagrams load the runtime the page's head names; the app carries its own (`assets`), and
// its page need not name one (#s595).
if (options.assets && !page.$('meta[name="mermaid-runtime"]')) {
  const meta = document.createElement("meta");
  meta.name = "mermaid-runtime";
  meta.content = options.assets.mermaid;
  page.$("head").append(meta);
}
// Over several machines (#s595), the machine the view is mounted on now; "" for the one server.
let viewMachine = merged ? options.machines[0].machine : "";
/** A machine's handle; the one server's for "". Taken as the app mounts, as the merged source takes
 *  its own: a host that changes its list afterwards changes neither. */
const handles = new Map((options.machines || []).map(entry => [entry.machine, entry.handle]));
const handleOf = machine => (merged ? handles.get(machine) : options.backend);
/** Each machine's own address (#s772), as the app gave it: the monitor's page there. A machine the
 *  app gave none has no entry, nor has the one server, whose page is the monitor's own. */
const addresses = new Map((options.machines || []).filter(entry => entry.address != null).map(entry => [entry.machine, new URL(entry.address)]));
/** The link a record's Copy link copies on `machine` (#s772): the machine's own page for the
 *  session, by the machine's own id, with the record's id as its hash. Undefined for a machine with
 *  no address, so the view decides by the page's own address, which on the native app's scheme is none. */
const linkOn = machine => {
  const at = addresses.get(machine);
  if (!at) return undefined;
  return ({ session, record }) => {
    const url = new URL(at.href);
    url.search = ""; url.hash = "";
    url.searchParams.set("session", session);
    url.hash = record;
    return url.href;
  };
};
/** Where a list id is read: its machine and the machine's own id (`<machine>/<id>` over several
 *  machines, the id itself for the one server); null for an id no machine of the list holds. */
const place = id => {
  if (!merged) return { machine: "", id };
  const where = merged.locate(id);
  return where && { machine: where.machine, id: where.id };
};
/** The optional controls the app switched off that a part declares (`show`, #s596), for that part. */
const showFor = controls => Object.fromEntries(Object.entries(options.show || {}).filter(([name]) => controls.includes(name)));
// Whether the reader wants the outline, as the view says it (`onOutline`).
let viewOutlineWanted = true;
/** Remember the app's choices, and the view's with them (#s429 stage 7): the one `persist` wrote both
 *  halves' until the view kept its own, so the view's are written at the same moments as before. */
function persist() { persistIndex(); viewHandle?.persist(); }
const app = page.byId("app");
// The session view's own element (#s429, design/session-view-component.md): where the view builds
// its three parts from its own markup (the workspace, the pane's resizer and the artifact pane,
// stage 4) and the state it keeps for itself (stage 2: composing, a phone sheet open, the keyboard up,
// wrapped code, a wide transcript). The app's shell (`app-shell-markup.js`) carries it empty. In the app
// it is the second column of `#app`'s grid, a box that lays its three parts out in a grid of its own
// (#s431 stage 1, design/pane-layout.md); the pane's open, full and resizing states are copied onto
// `#app` too (`paneLayout`), for the app's rules that still read them there (a drag's cursor, a narrow
// window's pane over the session, and a phone's pane beside it).
const sessionView = page.byId("sessionView");
let toastTimer = 0;

// Every glyph the app's markup names (the session view draws its own as it builds its markup).
page.$$("[data-icon]").forEach(element => { element.innerHTML = svg(element.dataset.icon); });
// The sidebar head's controls (#75, #76): the generated shell gives the theme toggle no glyph — an
// empty 34px button, invisible until hovered — and the sidebar collapse beside it was easy to miss in
// that company. Each is named and drawn here; the list draws its own, Collapse every group among them.
for (const [id, icon, label] of [["themeBtn", "moon", "Toggle light and dark"], ["sidebarCollapse", "sidebar", "Collapse the session list into its icon rail"]]) {
  const button = page.byId(id);
  if (!button) continue;
  if (!button.querySelector("svg")) button.innerHTML = svg(icon);
  button.setAttribute("aria-label", label);
  if (id !== "sidebarCollapse") button.title = label;
}
page.$(".brand small").textContent = `v${options.version || "dev"}`;
// The tab's icon (#203) and the Home Screen's (#320) are declared by the production page head
// (`page-head.html`), not injected here: iOS reads the head to find the icon for a Home Screen
// shortcut, and the extracted shell — the hand-written demo, kept byte-identical — declares none.
function toast(message) {
  const element = page.byId("toast"); element.textContent = message; element.classList.add("show");
  clearTimeout(toastTimer); toastTimer = setTimeout(() => element.classList.remove("show"), toastTime(message));
}

// The session list (session-list-view.js, #s430): its element is `#sessionList`, which the page's shell
// carries empty in the sidebar where the tree stood (stage 3), a flex column there (#s431 stage 1); the list
// builds its markup in it and keeps its arrangement on it. Mounted here, before the drawer and the
// view, where its code ran when it was app.js's, so what it puts on the page (the rail's flyout in the
// body, its listeners, the parts it asks the app to place) comes in the order it did. What it needs of
// the view (native mode's projects) is read as it draws, once the view is mounted; it starts reading
// the index at the end, as it did.
// The rail's filter as the list places it (`placeListPart`), for the Machines glyph to follow (#s596);
// and the list's strip of controls and its filter's sheet, which the drawer moves (`placeDrawerHead`).
let railFilter = null, listControls = null, listSheet = null;
listHandle = mountSessionList(page.byId("sessionList"), {
  // Over several machines the list reads all of them at once (#s541's merged source, #s595).
  ...(merged ? { backend: merged } : {}),
  // The page's theme as it stands; the stored one, put on the root below, reaches the list through the
  // root's observer, as every later change does.
  theme: page.html().dataset.theme === "dark" ? "dark" : "light",
  // The optional controls the native app switched off (#s596); every one stays on for the monitor's
  // page. The app keeps the page's keyboard (`keyboard: "page"`, the keymap below), as it does for
  // the view.
  show: showFor(LIST_CONTROLS),
  keyboard: "page",
  // A first reading that failed comes as a toast alone, and ⌘K says it too (#s1424).
  onToast: message => { toast(message); redrawJump(); },
  persist,
  onOpen: ({ id, push }) => selectSession(id, push),
  onIndex: () => indexArrived(),
  projectTree: (filtered, all) => viewHandle.controls.projectTree?.(filtered, all),
  projectActions: () => viewHandle.controls.projectActions,
  newSession: project => viewHandle.controls.newSession?.(project),
  // The rail's flyout floats in the body, a section's menu and its scrim in the app, as they did.
  layer: kind => (kind === "flyout" ? page.body() : app),
  place: placeListPart,
});
// #s705 (the owner, on the drawer upright: "machines and theme should go to the top row (alongside the
// Agent Monitor text). The filter glyph moves to right above the session list."): the drawer's row over
// the list, which holds the list's strip of controls and hangs its filter's sheet while the drawer's
// head is one row (`placeDrawerHead`). Shown only then.
const sideListHead = Object.assign(document.createElement("div"), { className: "side-list-head", id: "sideListHead" });
page.byId("sessionList").before(sideListHead);
// The filter's sheet hangs from that row, lower in the drawer than under the head, so it is given the
// room left below the row (`--room-below`), measured as it opens and as the window changes: held
// sideways its 74vh ran past the window's foot from there.
const fitListSheet = () => {
  if (!app.classList.contains("drawer-one-row") || !listSheet || listSheet.hidden) return;
  sideListHead.style.setProperty("--room-below", `${Math.max(0, Math.floor(innerHeight - sideListHead.getBoundingClientRect().bottom))}px`);
};
if (listSheet) new MutationObserver(fitListSheet).observe(listSheet, { attributes: true, attributeFilter: ["hidden"] });
addEventListener("resize", fitListSheet);
if (options.onMachines) drawMachines(options.onMachines);

/** The native app's way into its own screens (#s596, the owner on #s553: "A Machines row in the sidebar
 *  (native app only)"): a Machines row in the nav after Search, which shows where the nav does but in
 *  the drawer (a wide phone's column, the list at a width); a glyph in the drawer's one-row head before
 *  the theme (#s705), shown there alone; and a glyph on the rail, which hides the nav, after the list's
 *  filter (after Search where the app switched the filter off). Each calls `onMachines`; drawn after
 *  the list, so its rail filter is in place. */
function drawMachines(onMachines) {
  const glyph = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>';
  const row = Object.assign(document.createElement("button"), { type: "button", className: "navbtn", id: "machinesBtn" });
  row.innerHTML = `<span>${glyph}</span><span class="label">Machines</span>`;
  const head = Object.assign(document.createElement("button"), { type: "button", className: "iconbtn", id: "machinesHead", title: "Machines" });
  head.innerHTML = glyph;
  head.setAttribute("aria-label", "Machines");
  const rail = Object.assign(document.createElement("button"), { type: "button", className: "sidebar-mini-button", id: "sidebarMiniMachines", title: "Machines" });
  rail.innerHTML = glyph;
  rail.setAttribute("aria-label", "Machines");
  row.onclick = head.onclick = rail.onclick = () => onMachines();
  page.byId("searchBtn").after(row);
  page.byId("themeBtn").before(head);
  (railFilter || page.byId("sidebarMiniSearch")).after(rail);
}

/** Where the list's parts go in the sidebar (stage 3), node for node where the list put them when it
 *  found the sidebar itself: its strip of head controls in the head's one row before the sidebar's
 *  collapse (Collapse every group, Expand every group, the filter; the strip draws no box, stage 4),
 *  the filter's sheet under the head, the
 *  rail's filter after its search, and the agent marks at the rail's end. Called as the list mounts,
 *  so it reads nothing declared below the mount. */
function placeListPart(part, node) {
  if (part === "controls") page.byId("sidebarCollapse").before(listControls = node);
  else if (part === "sheet") page.$("#app>.sidebar>.side-head").append(listSheet = node);
  else if (part === "rail-filter") page.byId("sidebarMiniSearch").after(railFilter = node);
  else if (part === "marks") page.byId("sidebarMini").append(node);
}

/** The index has new rows (the list draws them next): the app's half. Before #s430 the tree was drawn
 *  between a gone selection and the view told; nothing here reads the drawn tree. */
function indexArrived() {
  // Once ⌘K has a list to match, it keeps one (#s1424).
  listCame ||= listHasCome(indexState.machines);
  // `agent:` is asked by the ids the list knows, which it may only now have (#s1450).
  if (conversations.isOpen && !conversations.composing) askConversations();
  redrawJump();
  if (indexState.selected && indexState.selectedWasRow && !selectedRow()) sessionGone();
  // The view follows the index: its top bar, its compose box, and the open session's workers.
  viewHandle.indexChanged();
  if (!indexState.selected) {
    // A requested id is honoured even when it is not a list row: a sub-agent child never is,
    // and a link to one must open it, not the first session. A bad id shows "Cannot read
    // this session" from the record store rather than silently opening something else.
    const query = new URLSearchParams(location.search);
    const requested = query.get("session") || viewHandle.controls.sessionIdForThread?.(query.get("thread"));
    // A native UUID needs the explicitly enabled catalog before it can resolve to a rollout.
    // Keep ordinary session links authoritative and never silently replace a native link.
    if (query.get("thread") && !query.get("session") && !requested) return;
    const first = requested || [...indexState.rows.values()].find(row => !row.hidden && !row.startedBy)?.id;
    if (first) selectSession(first, false);
  }
}

function sessionUrl(id) {
  const url = new URL(location.href); url.searchParams.set("session", id);
  // A `ui=` left from when there were two shells is dropped (#s98).
  url.searchParams.delete("ui");
  url.hash = ""; return url;
}
/** Open a session: one the reader chose in the list (`onOpen`), or one the app chose (the history,
 *  ⌘K, the view's parent control, the first session). The list's half (`select`: the selection, its
 *  read mark, remembered and drawn), then the app's: the view, then the address. */
function selectSession(id, push) {
  if (!id) return;
  // On a phone choosing a session closes the drawer AT ONCE (#313) — the one already open too —
  // and the top bars take the new session before a byte of it has arrived.
  mobileShell?.setDrawer(false);
  const where = place(id);
  // An id no machine of the list holds (a bare id, a machine gone from the list) is still the
  // selection, as a single server's unreadable id is: the index's next answer does not ask for it
  // again (and shut a phone's drawer each time), and a row chosen after it opens.
  if (!where) { listHandle.select(id); viewHandle.close("Cannot read this session", "No machine of this list holds it."); paintWrite(); return; }
  if (id === indexState.selected && where.machine === viewMachine && viewHandle.session() === where.id) return;
  listHandle.select(id);
  showSession(id, push);
}
/** The app's half of a selection: the view, then the address. Over several machines (#s595) a row of
 *  another machine than the view's mounts the view again on that machine first, and the view takes
 *  the machine's own id, where the list and the address keep the list's. */
function showSession(id, push) {
  const where = place(id);
  if (where.machine !== viewMachine) remountOn(where.machine);
  // The view takes the selection before the address does: its loading veil, the pane's tabs, its
  // top bar and its compose box (a parent's Back is written from the top bar, `parentShown`).
  viewHandle.select(where.id);
  const url = new URL(location.href); url.searchParams.set("session", id); url.searchParams.delete("ui"); if (push) url.hash = ""; history[push ? "pushState" : "replaceState"]({}, "", url);
  viewHandle.open(where.id);
  paintWrite();
}
/** Mount the view again on `machine` (#s595): a confirm still open is cancelled, then the view goes as
 *  its unmount takes it (the draft, the tabs, the search, a send still out), and comes back on that
 *  machine's handle, which every call it makes then goes to. */
function remountOn(machine) {
  // A grant's confirm still open names the old machine's pane: it is cancelled, as a newer ask would,
  // and a passcode typed for that machine is not offered to the next.
  confirming?.(null);
  const passcode = page.$(".passcode-input"); if (passcode) passcode.value = "";
  viewHandle.unmount();
  viewMachine = machine;
  mountView();
}
function sessionGone() { indexState.selected = ""; viewHandle.close("Session is gone", "It may have been deleted or moved. The list keeps scanning."); paintWrite(); }
/** The browser's Back to the parent the view's top bar offers (#82, the classic view's
 *  `synthesizeBack`): a deep-linked child gets a history entry for its parent, once. */
let synthesizedFor = "";
function parentShown(parentId) {
  if (synthesizedFor === indexState.selected || history.length > 1) return;
  try { const child = location.href; history.replaceState({}, "", sessionUrl(parentId)); history.pushState({}, "", child); } catch (_) {}
  synthesizedFor = indexState.selected;
}
const jumpOpen = () => page.byId("searchLayer").classList.contains("production-open");
/** ⌘K's box opens as it was left (#s1483, agent-monitor-app#s487): the words, what they found, the place in
 *  the results. They are selected, so the next key replaces them; on a touch screen, opened by a tap, the
 *  box takes the focus and not its field, so the results have the screen and the keyboard stays down. */
function openGlobalSearch(event) {
  const field = page.byId("searchInput"), kept = field.value !== "";
  if (!jumpOpen()) {
    page.byId("searchLayer").classList.add("production-open");
    conversations.open(kept ? jumpLeft : null);
    if (kept) {
      jumpBack = jumpLeft?.place ?? null; jumpPut = null;
      arrowed(false); askConversations(); renderGlobalSearch();
      if (jumpBack) goToPlace(jumpBack);
    } else jumpFromTop();
  }
  if (kept && coarseScreen.matches && event?.type === "click") { page.$("#searchLayer .searchbox").focus({ preventScroll: true }); return; }
  field.focus(); field.select();
}
function closeGlobalSearch() {
  keepSearch();
  jumpLeft = { ...conversations.leave(), place: jumpPlace(searchState.globalResults) };
  page.byId("searchLayer").classList.remove("production-open");
  rememberJump();
}
/** The words and the place, for a page the system lets go of and loads again, as iOS does with the app's in
 *  the background. They go with the tab, or the app; what was found is asked for again. */
const JUMP_KEY = "am-jump";
function rememberJump() {
  const words = page.byId("searchInput").value;
  try {
    if (words) sessionStorage.setItem(JUMP_KEY, JSON.stringify({ words, place: jumpLeft?.place ?? null, names: namesOpen }));
    else sessionStorage.removeItem(JUMP_KEY);
  } catch (_) {}
}
function recallJump() {
  let held = null;
  try { held = JSON.parse(sessionStorage.getItem(JUMP_KEY) || "null"); } catch (_) {}
  if (typeof held?.words !== "string" || !held.words) return;
  page.byId("searchInput").value = held.words;
  jumpLeft = { place: held.place ?? null }; namesOpen = held.names === true;
}
/** The past searches, offered over the names while the field is empty (#s1493). They are this browser's own,
 *  for as long as it keeps the page's settings, and read each time, since another tab may have added one. */
const PAST_KEY = "am-prod-searches";
let pastOpen = false;
function pastSearches() { try { return readPast(localStorage.getItem(PAST_KEY)); } catch (_) { return []; } }
function storePast(list) {
  try {
    const said = JSON.stringify(list);
    if (!list.length) localStorage.removeItem(PAST_KEY);
    else if (localStorage.getItem(PAST_KEY) !== said) localStorage.setItem(PAST_KEY, said);
  } catch (_) {}
}
/** The words are a past search once the reader is done with them: the box closed or gone out of sight, its
 *  field emptied or typed over whole. Not at a key, or each beginning of them would be one. Words that found
 *  nothing are not kept, nor ones whose rows still answer the words before, nor letters an input method holds. */
function keepSearch() { if (foundSome()) storePast(keepPast(pastSearches(), page.byId("searchInput").value)); }
const foundSome = () => !conversations.composing && searchState.globalResults.some(row => !row.stale);
/** A past search's ✕, or the group's Clear. The focus goes to the field when its button had it. */
function forgetSearch(button) {
  const held = page.byId("searchResults").contains(page.active()), row = searchState.globalResults[button.dataset.forget];
  if (row) storePast(dropPast(pastSearches(), row.label)); else if (button.dataset.forget === "all") storePast([]);
  renderGlobalSearch();
  if (held) page.byId("searchInput").focus({ preventScroll: true });
}
/** Where the reader is in the results, whose rows are `rows`: the rows in sight, each with how far under the
 *  list's top it begins. Null at the top, where a new row is to be seen. */
function placeInResults(rows) {
  const list = page.byId("searchResults"); if (!list.scrollTop) return null;
  const { top, bottom } = list.getBoundingClientRect(), seen = [];
  for (const row of list.querySelectorAll("[data-global-index]")) {
    const box = row.getBoundingClientRect();
    if (box.bottom > top && box.top < bottom) seen.push([rows[row.dataset.globalIndex]?.key ?? null, box.top - top]);
  }
  return { seen, at: list.scrollTop };
}
/** The place to keep the reader at: the one the box was left at until they have moved, by whatever means (a
 *  Tab to a row, a screen reader and a key of the list's own scroll it with no press and no wheel), then the
 *  one they are at. */
function jumpPlace(rows) {
  if (jumpBack && jumpPut !== null && Math.abs(page.byId("searchResults").scrollTop - jumpPut) >= 1) jumpBack = null;
  return jumpBack || placeInResults(rows);
}
/** Put the results back at `place`: by where most of its rows are now, or as far down as it was. Not by one
 *  row: the names stand latest active first, so any one of them may go to the top, and the reader with it. */
function goToPlace(place) {
  const list = page.byId("searchResults"), rows = list.querySelectorAll("[data-global-index]"), top = list.getBoundingClientRect().top - list.scrollTop;
  const at = new Map(searchState.globalResults.map((row, index) => [row.key, rows[index]]));
  const all = (place.seen || []).filter(([key]) => at.get(key)).map(([key, gap]) => at.get(key).getBoundingClientRect().top - top - gap).sort((a, b) => a - b);
  const to = all.length ? all[all.length >> 1] : place.at;
  if (Math.abs(to - list.scrollTop) >= 1) list.scrollTop = to;
  jumpPut = list.scrollTop;
}
/** An arrow was pressed, or the box begins again: on a touch screen no row is lit until one is. */
function arrowed(on) {
  jumpArrowed = on;
  const layer = page.byId("searchLayer"); if (layer.hasAttribute("data-arrowed") !== on) layer.toggleAttribute("data-arrowed", on);
}
/** The box was just opened or typed in: the choice is the first row, and the results show it. */
function jumpFromTop() {
  jumpMoved = namesOpen = pastOpen = false; jumpBack = null; arrowed(false); renderGlobalSearch();
  const list = page.byId("searchResults"); if (list.scrollTop) list.scrollTop = 0;
}
/** Under these heights of what a touch keyboard leaves of the page, the jump-to is laid out small at its
 *  top, and its rows stand beside its field (`fitJumpTo`; the rules are production.css's). */
const JUMP_SMALL = 200, JUMP_BESIDE = 100, JUMP_ROW = 44;
/** How much of the page a touch keyboard leaves the jump-to: 0 with no keyboard, or none for its field. */
let jumpRoom = 0;
/** Keep the jump-to in what a touch keyboard leaves of the page (#s1427, docs/notes/phone.md). iOS lays
 *  its keyboard over the page without shortening it, and lifts the focused field by moving the visual
 *  viewport down the page, which carries a fixed layer off the top. The session view's ride moves `#app`
 *  back over that; this layer stands beside `#app`, so it is moved back here. A short viewport is a
 *  keyboard only while the field has the focus (#s451), and a pinch is none (`sharedKeyboardFrame`). */
function fitJumpTo() {
  // The focus is asked first: the height is a layout read, and this runs at every scroll of the viewport.
  const layer = page.byId("searchLayer"), view = window.visualViewport;
  const height = view && page.active() === page.byId("searchInput") ? layer.clientHeight : 0;
  const frame = height
    ? sharedKeyboardFrame(height, { height: view.height, scale: view.scale, pageTop: view.offsetTop }) : null;
  jumpRoom = frame?.keyboardOpen ? Math.floor(view.height) : 0;
  const size = !jumpRoom ? "" : jumpRoom < JUMP_BESIDE ? "beside" : jumpRoom < JUMP_SMALL ? "small" : "tall";
  if ((layer.dataset.keyboard || "") !== size) { if (size) layer.dataset.keyboard = size; else delete layer.dataset.keyboard; }
  for (const [name, value] of [["--jump-room", jumpRoom], ["--jump-top", frame ? Math.round(frame.shift) : 0]]) {
    const said = jumpRoom ? `${value}px` : "";
    if (layer.style.getPropertyValue(name) !== said) layer.style.setProperty(name, said);
  }
}
/** ⌘K is a JUMP-TO (#294, design/global-search.md): agents, projects and sessions by name, ranked
 *  by recency. Finding text inside the open session is the top bar's job — the Transcript tab that
 *  used to do it here, badly (plain substring, no scopes, no stepping, and it had to apologise for
 *  covering one session), is gone.
 *
 *  A row the SIDEBAR is currently hiding is still listed — its filter does not narrow this list —
 *  and marked `stale` so it reads dimmed; choosing one clears that filter (the reader picked the
 *  row, so it is their own act, not a filter moving underneath them).
 *
 *  Over several machines, a project's and a session's row of a machine that is not answering is
 *  drawn as the list draws that machine's rows (#s603): greyed, saying how the machine answers
 *  (`trouble`, `machineNote`), with the machine's words in its title. Choosing one still opens it;
 *  it moves no filter. An agent's row spans machines and names none, so it is left as it is.
 *
 *  The query: plain words match names; `agent:` and `project:` narrow, the same `key:value` shape
 *  as the in-session `tool:`. An in-session scope prefix and `tool:` tokens mean nothing here and
 *  are dropped rather than matched as text. */
function globalRows(jq) {
  const { agentAsked, projectAsked, concealed, trouble, on, ts } = jumpRules(jq);
  const rows = [];
  for (const agent of listHandle.grouped()) {
    const agentSessions = agent.projects.flatMap(project => project.sessions);
    const newest = list => [...list].sort((a, b) => ts(b) - ts(a))[0];
    const projectOf = new Map(agent.projects.flatMap(project => project.sessions.map(session => [session.id, project])));
    // A `project:` query is about projects and what is in them, so the agent row is not an answer
    // to it — listing it would put a row above the rows the reader narrowed to.
    if (agentAsked(agent) && !jq.projects.length) {
      const top = newest(agentSessions);
      if (top) rows.push({ key: `agent ${agent.id}`, kind: "agent", label: agent.name, meta: `${agent.projects.length} project${agent.projects.length === 1 ? "" : "s"}`, sid: top.id, ts: ts(top), why: concealed(top, projectOf.get(top.id)) });
    }
    for (const project of agent.projects) {
      if (!projectAsked(project) || !agentAsked(agent)) continue;
      // A project row lands on its OWN most recent session (owner, 2026-09-26): the project is the
      // address, its newest session is where the reader means to be.
      const top = newest(project.sessions);
      if (top) rows.push({ key: `project ${agent.id} ${project.id}`, kind: "project", label: project.name, meta: `${agent.name}${on(top)}`, sid: top.id, ts: ts(top), why: concealed(top, project), trouble: trouble(top) });
      for (const session of project.sessions) {
        rows.push({ key: `session ${session.id}`, kind: "session", label: session.name || session.id, meta: `${agent.name} · ${project.name}${on(session)}`, sid: session.id, ts: ts(session), why: concealed(session, project), trouble: trouble(session) });
      }
    }
  }
  const match = row => !jq.text || `${row.label} ${row.meta}`.toLowerCase().includes(jq.text);
  // Most recently active first — the list opens on what the reader was just doing — and a row with
  // no activity stamp sorts by name rather than by chance.
  return rows.filter(match).sort((a, b) => b.ts - a.ts || a.label.localeCompare(b.label));
}
/** What both groups of ⌘K read of a row: whether the box's `agent:` and `project:` ask for it, why the
 *  sidebar isn't showing it, and what its machine says. */
function jumpRules(jq) {
  const now = Date.now() / 1000;
  const agentAsked = agent => !jq.agents.length || jq.agents.some(v => agent.name.toLowerCase().includes(v) || agent.id.toLowerCase().includes(v));
  const projectAsked = project => !jq.projects.length || jq.projects.some(v => project.name.toLowerCase().includes(v) || (project.path || "").toLowerCase().includes(v));
  // Why the sidebar is not showing a session right now, in the words of its own controls: "hidden"
  // (the reader hid it, or its project) and the filter bucket the reader has unticked ("idle").
  // Empty when the sidebar shows it. The row is listed either way, dimmed, with these words.
  const concealed = (row, project) => {
    const why = [];
    if (!indexState.showHidden && (row.hidden || project.hidden)) why.push("hidden");
    const buckets = sessionFilterBuckets(row, now);
    if (listHandle.filtered() && !buckets.some(bucket => indexState.buckets.has(bucket))) why.push(FILTER_LABELS[buckets[0]].toLowerCase());
    return why;
  };
  const ts = row => Number(row.activityTs) || 0;
  // Over several machines a project and its sessions name their machine as the list does (#s561's
  // short label, #s595); an agent's row spans machines and names none.
  const machines = merged ? merged.machines() : [];
  const labels = machines.map(entry => entry.label);
  const on = session => {
    const label = machines.find(entry => entry.machine === session?.machine)?.label;
    return label ? ` · ${machineShortLabel(label, labels)}` : "";
  };
  // How the session's machine answers while it has stopped (stale, the one state the list greys its
  // rows for: a failed or waiting machine has no rows), or null: the words the list's greyed rows say
  // in their title (`<name>: <note>`, the reason included), and the note beside the row, one line
  // without the reason, which the title keeps.
  const trouble = session => {
    const entry = machines.find(each => each.machine === session?.machine);
    if (entry?.state !== "stale") return null;
    return { note: machineNote({ ...entry, error: null }), words: `${machineShortLabel(entry.label, labels)}: ${machineNote(entry)}` };
  };
  return { agentAsked, projectAsked, concealed, trouble, on, ts };
}
/** ⌘K's second group (#s1437): the sessions whose conversations hold the words, the line said last first,
 *  each with that line. The list's own row names a session; one the list doesn't hold is not drawn, and
 *  is counted instead (`unlistedSaid`, #s1450). */
function saidRows(jq) {
  const { answer } = conversations;
  if (!conversations.shown || !answer) return [];
  const { agentAsked, projectAsked, concealed, trouble, on, ts } = jumpRules(jq), rows = [];
  const held = new Map(answer.sessions.map(found => [found.id, found]));
  for (const agent of listHandle.grouped()) for (const project of agent.projects) for (const session of project.sessions) {
    const found = held.get(session.id);
    if (!found || !agentAsked(agent) || !projectAsked(project)) continue;
    rows.push({ key: `said ${session.id}`, kind: "said", label: session.name || session.id, meta: `${agent.name} · ${project.name}${on(session)}`, sid: session.id, ts: found.ts ?? ts(session), why: concealed(session, project), trouble: trouble(session), found, words: answer.words, stale: conversations.waiting });
  }
  return rows.sort((a, b) => b.ts - a.ts || a.label.localeCompare(b.label));
}
/** How many of the sessions found the list holds no row for (#s1450): the box must not say that no
 *  session says the words. */
function unlistedSaid() {
  if (!conversations.shown || !conversations.answer) return 0;
  const listed = new Set(listHandle.grouped().flatMap(agent => agent.projects.flatMap(project => project.sessions.map(session => session.id))));
  return conversations.answer.sessions.filter(found => !listed.has(found.id)).length;
}
/** What the reader typed, told to the search in all conversations. It takes agents by their ids, which
 *  the list knows; a name no agent has is passed on, and finds nothing. */
function askConversations() {
  const jq = parseJumpQuery(page.byId("searchInput").value);
  const { agentAsked } = jumpRules(jq), agents = jq.agents.length ? listHandle.grouped().filter(agentAsked).map(agent => agent.id) : [];
  conversations.type(jq.words, agents.length ? agents : jq.agents, jq.projects);
}
/** The past searches' rows, while the field is empty: the first few, and a row that brings the rest. */
function pastRows() {
  // In a low window with no touch screen two of them, or the name Enter goes to would be under the list's fold.
  const all = pastSearches(), few = !coarseScreen.matches && window.innerHeight < 720 ? 2 : PAST_SHOWN;
  const cut = !pastOpen && all.length > few + 1;
  return [
    ...(cut ? all.slice(0, few) : all).map(words => ({ key: `past ${words}`, kind: "past", label: words, why: [] })),
    ...(cut ? [{ key: "more past", kind: "more", label: `${all.length - few} more searches`, why: [] }] : []),
  ];
}
/** Names are cut here while conversations are listed under them, or a common word fills the box. */
const NAMES_CUT = 6;
function renderGlobalSearch() {
  const query = page.byId("searchInput").value.trim(), jq = parseJumpQuery(query);
  const past = query ? [] : pastRows(), names = globalRows(jq), said = saidRows(jq);
  const chosen = searchState.globalResults[searchState.globalIndex]?.key;
  // A reader already past the sixth name keeps them all when conversations arrive under them.
  if (said.length && jumpMoved && names.findIndex(row => row.key === chosen) >= NAMES_CUT) namesOpen = true;
  const cut = said.length && !namesOpen && names.length > NAMES_CUT + 1;
  const rows = [
    ...past,
    ...names.slice(0, cut ? NAMES_CUT : said.length && namesOpen ? names.length : 80),
    ...(cut ? [{ key: "more names", kind: "more", label: `${names.length - NAMES_CUT} more names`, why: [] }] : []),
    ...said,
  ];
  // The list can change under an open dialog (#s1424). A reader who moved the choice chose a ROW, so
  // it stays on that row wherever it now is (by its key: two rows can open one session), or on the
  // nearest number when it is gone. One who has only typed chose nothing: the choice stays on the
  // FIRST row, not on the row that was first, so Enter goes to the best match of what is shown. Past
  // searches stand over the choice: in an empty box Enter goes to the first name, as it did without them,
  // and nowhere while no name has come: no row is chosen then.
  let at = past.length;
  if (jumpMoved) {
    at = rows.findIndex(row => row.key === chosen);
    if (at < 0) at = Math.max(0, Math.min(searchState.globalIndex, rows.length - 1));
  }
  // A row may hold the focus: which one is read by its key, before the rows are replaced.
  const results = page.byId("searchResults"), focused = page.active(), before = searchState.globalResults;
  const forget = results.contains(focused) ? focused.dataset.forget : undefined;
  const held = results.contains(focused) ? searchState.globalResults[forget ?? focused.dataset.globalIndex]?.key ?? forget ?? null : null;
  searchState.globalResults = rows; searchState.globalIndex = at;
  const drawn = (row, index) => {
    if (row.kind === "more") return `<button class="search-result result-more ${index === at ? "active" : ""}" data-global-index="${index}">${row.label}</button>`;
    if (row.kind === "past") return `<div class="result-past"><button class="search-result ${index === at ? "active" : ""}" data-global-index="${index}"><span class="result-copy"><b>${escapeText(row.label)}</b></span></button><button class="result-forget" data-forget="${index}" title="Remove this search" aria-label="Remove the search ${escapeText(row.label)}">${svg("x")}</button></div>`;
    // A machine not answering (#s603) is said first, then what hides the row in the sidebar.
    const title = [row.trouble?.words, row.why.length ? `The sidebar is not showing this (${row.why.join(", ")}) — opening it shows it there again` : ""].filter(Boolean).join(" · ");
    // The machine's note in the list's amber, the sidebar's words beside it kept faint, then how long
    // ago a quoted line was said.
    const why = [row.trouble ? `<span class="result-machine-note">${escapeText(row.trouble.note)}</span>` : "", escapeText(row.why.join(" · ")), row.kind === "said" && row.ts ? agoText(row.ts, Date.now() / 1000) : ""].filter(Boolean).join(" · ");
    const name = `<b>${escapeText(row.label)}</b><small>${escapeText(row.meta)}</small>`;
    // The line is a transcript's own text: each of its three pieces is escaped by itself.
    const line = row.kind === "said" ? quoted(row.found).map(escapeText) : null;
    const copy = line ? `<span class="result-top">${name}</span><small class="result-line">${whoSaid(row.found.who)}${line[0]}<mark>${line[1]}</mark>${line[2]}</small>` : name;
    return `<button class="search-result ${index === at ? "active" : ""}${line ? " result-said" : ""}${row.why.length ? " search-result-stale" : ""}${row.trouble ? " search-result-machine-stale" : ""}" data-global-index="${index}"${title ? ` title="${escapeText(title)}"` : ""}><span class="result-copy">${copy}</span>${why ? `<span class="result-why">${why}</span>` : ""}${line ? "" : `<span class="result-kind">${escapeText(row.kind)}</span>`}</button>`;
  };
  // Two groups once there is something to look for and a server that looks; the names alone, as before
  // #s1437, over an older one. Until the list has come neither has a session to name.
  const group = (head, note, body) => `<div class="result-group"><b>${head}</b><small>${escapeText(note)}</small></div>${body}`;
  const there = jq.agents.length + jq.projects.length > 0;
  const labels = (conversations.answer?.machines || []).map(entry => entry.label), apart = machinesLine(conversations, label => machineShortLabel(label, labels));
  const unlisted = unlistedSaid(), scope = listCame ? scopeLine(conversations, !!merged) : "";
  // Over the names alone: with the field empty nothing was looked for in the conversations.
  const pastGroup = drawn0 => `<div class="result-group"><b>Recent searches</b><button class="result-clear" data-forget="all" aria-label="Clear the recent searches">Clear</button></div>${drawn0.join("")}`;
  const html0 = rows.map(drawn), from = rows.length - said.length, none = conversations.shown && !said.length ? emptyLine(conversations, there, unlisted) : "";
  // Words typed before anyone has said whether conversations are searched: no name, but that isn't all yet.
  const asking = listCame && conversations.served === null && conversations.path !== null;
  const html = asking && !rows.length ? `<div class="no-results">${escapeText(nothingLine(conversations, there))}</div>`
    : !conversations.shown || !listCame ? (scope && `<div class="result-note">${escapeText(scope)}</div>`) + (past.length ? pastGroup(html0.slice(0, past.length)) + (names.length ? group("Names", "", "") : "") : "") + (html0.slice(past.length).join("") || `<div class="no-results">${emptyJumpMessage(query, listCame, indexState.scanFailed, indexState.machines)}</div>`)
    : !rows.length ? `<div class="no-results">${escapeText(nothingLine(conversations, there, unlisted) + (apart && ` ${apart}.`))}</div>`
    : (from ? group("Names", "", html0.slice(0, from).join("")) : "")
      + group("In conversations", headNote(conversations, said.length, unlisted), (apart && `<div class="result-note">${escapeText(apart)}</div>`) + (html0.slice(from).join("") || (none && `<div class="result-note">${escapeText(none)}</div>`)))
      + (said.length && conversations.answer.more ? `<div class="result-note">More sessions say this. Type more of the words to narrow them.</div>` : "");
  // Written only when it reads differently: the list is read every few seconds, and a write replaces
  // every row (docs/notes/page-performance.md). A reader down the results stays at the row they are at,
  // wherever the write puts it (#s1483): what is asked again behind the rows may bring one above them.
  if (html === resultsWritten) return;
  const place = jumpPlace(before);
  results.innerHTML = html; resultsWritten = html;
  if (place) goToPlace(place);
  // The same row gets the focus back, or the box when that row is gone.
  const back = forget === "all" ? forget : rows.findIndex(row => row.key === held);
  if (held !== null) (results.querySelector(`[data-${forget === undefined ? "global-index" : "forget"}="${back}"]`) || page.byId("searchInput")).focus({ preventScroll: true });
}
/** Draw ⌘K again for what the list now holds (#s1424). Closed, nothing is computed. Under a press it
 *  is only wanted: a row replaced between a finger's touch, or a button's press, and its click gets
 *  none, and the click would land on whatever had moved there. */
function redrawJump() {
  if (!page.byId("searchLayer").classList.contains("production-open")) return;
  if (jumpHeld) { jumpWanted = true; return; }
  jumpWanted = false;
  renderGlobalSearch();
}
// The press on the results is held until 400 ms after it ends, which is after its click, and 5 s at
// most for one the page never hears end. A finger's end is read from its touch, since a finger that
// pans gets `pointercancel` while it is still down, and only the last touch that began here ends it.
function holdJump() { jumpHeld = true; clearTimeout(jumpRelease); jumpRelease = setTimeout(letJumpGo, 5000); }
function liftJump() { if (!jumpHeld) return; clearTimeout(jumpRelease); jumpRelease = setTimeout(letJumpGo, 400); }
function letJumpGo() { jumpHeld = false; if (jumpWanted) redrawJump(); }
page.byId("searchResults").addEventListener("pointerdown", () => { jumpBack = null; holdJump(); });
page.byId("searchResults").addEventListener("wheel", () => { jumpBack = null; }, { passive: true });
// A finger that drags the results puts the keyboard away (#s1483), as a list does in an iPhone's own apps:
// the app's keyboard has no key for it. Read from the finger, since the page moves the list itself as well. iOS
// stops its own scroll as the keyboard goes, so the page moves the list with the finger to the end of that drag,
// unless the browser still does; and iOS may press the row under the finger as it lifts, which opens nothing.
let dragFrom = null, dragTop = 0, dragPut = 0, dragged = false, draggedAt = 0;
page.byId("searchResults").addEventListener("touchstart", event => { dragged = false; dragTop = event.currentTarget.scrollTop; dragFrom = event.touches.length === 1 ? event.touches[0].clientY : null; }, { passive: true });
page.byId("searchResults").addEventListener("touchmove", event => {
  const list = event.currentTarget, field = page.byId("searchInput"), by = dragFrom === null ? 0 : dragFrom - event.touches[0].clientY;
  if (!dragged) {
    if (Math.abs(by) < 10 || page.active() !== field) return;
    dragged = true; dragPut = list.scrollTop; field.blur();
  } else if (Math.abs(list.scrollTop - dragPut) >= 1) dragFrom = null;
  draggedAt = event.timeStamp;
  if (dragFrom === null || Math.abs(dragTop + by - dragPut) < 1) return;
  list.scrollTop = dragTop + by; dragPut = list.scrollTop;
}, { passive: true });
page.byId("searchResults").addEventListener("touchend", event => { if (dragged) draggedAt = event.timeStamp; }, { passive: true });
// That press lands where the finger was once the box has changed its shape: on a row, or held sideways on the
// field, its ✕ or Cancel, which would bring the keyboard back, empty the words or close the box. A touch anywhere
// in the box is a press of its own.
page.byId("searchLayer").addEventListener("touchstart", () => { dragged = false; }, { capture: true, passive: true });
for (const type of ["mousedown", "click"]) page.byId("searchLayer").addEventListener(type, event => { if (dragged && event.timeStamp - draggedAt < 400) { event.preventDefault(); event.stopImmediatePropagation(); } }, { capture: true });
for (const type of ["pointerup", "pointercancel"]) addEventListener(type, event => { if (event.pointerType !== "touch") liftJump(); }, { capture: true });
for (const type of ["touchend", "touchcancel"]) page.byId("searchResults").addEventListener(type, event => { if (![...event.touches].some(touch => event.currentTarget.contains(touch.target))) liftJump(); }, { passive: true });
// The box says what it searches once the server has said that it searches conversations.
const namesHint = page.byId("searchInput").placeholder;
conversations = new ConversationSearch({
  fetch: (path, init) => (merged || options.backend).fetch(path, init),
  changed: () => {
    const hint = conversations.served ? "Search names and conversations…" : namesHint;
    if (page.byId("searchInput").placeholder !== hint) page.byId("searchInput").placeholder = hint;
    redrawJump();
  },
});
recallJump();
// A page the system lets go of is told nothing first, so an open box is remembered as the page goes out of sight.
addEventListener("visibilitychange", () => { if (document.hidden && jumpOpen()) { keepSearch(); jumpLeft = { ...jumpLeft, place: jumpPlace(searchState.globalResults) }; rememberJump(); } });
page.byId("searchBtn").onclick = openGlobalSearch; page.byId("sidebarMiniSearch").onclick = openGlobalSearch;
// On a touch screen the field's ✕ empties it to type again and Cancel closes the box, as the session's own
// search has one control for each (docs/notes/phone.md). The press leaves the focus where it is.
page.byId("searchClear").onmousedown = event => event.preventDefault();
page.byId("searchClear").onclick = () => { keepSearch(); page.byId("searchInput").value = ""; askConversations(); jumpFromTop(); page.byId("searchInput").focus(); };
page.byId("searchCancel").onclick = closeGlobalSearch;
// An input method's letters are not words yet: what they become is asked for once it commits them, which
// Chrome says after the last input and Safari before it. Until then the group says it waits for them.
// Words taken away a letter, a word or a line at a time: what they were as that began, a search once nothing is left.
let deleted = "";
page.byId("searchInput").oninput = event => {
  if (deleted && !event.target.value.trim()) { storePast(keepPast(pastSearches(), deleted)); deleted = ""; }
  if (event.isComposing) conversations.compose(); else askConversations(); jumpFromTop();
};
page.byId("searchInput").addEventListener("compositionend", () => { askConversations(); jumpFromTop(); });
// The whole of the words is about to go: typed over, deleted, or an input method begins in their place.
for (const type of ["beforeinput", "compositionstart"]) page.byId("searchInput").addEventListener(type, event => {
  const { selectionStart, selectionEnd, value } = event.target;
  const whole = value && !selectionStart && selectionEnd === value.length;
  if (!event.isComposing && whole) keepSearch();
  if (event.type === "beforeinput") deleted = whole || !/^delete/.test(event.inputType) ? "" : deleted || (foundSome() ? value : "");
});
/** Go to a ⌘K row — by click, or Enter on the highlighted one. */
function chooseGlobal(index) {
  const row = searchState.globalResults[index]; if (!row) return;
  // The rest of the names, or of the past searches, the choice on the first of them.
  if (row.kind === "more") { if (row.key === "more past") pastOpen = true; else namesOpen = true; jumpMoved = true; searchState.globalIndex = index; renderGlobalSearch(); return; }
  // A past search is made again, at once. A keyboard on the glass goes down, as at its own Search key.
  if (row.kind === "past") {
    page.byId("searchInput").value = row.label; askConversations(); conversations.now(); jumpFromTop();
    if (onGlass()) page.byId("searchInput").blur();
    return;
  }
  // The row gone to is the one chosen when the box is opened again.
  if (index !== searchState.globalIndex) { searchState.globalIndex = index; jumpMoved = true; renderGlobalSearch(); }
  closeGlobalSearch();
  // A row the sidebar is not showing: opening it clears what hides it — the bucket filter to All
  // (owner, 2026-09-26), and Include hidden for a hidden one — or the reader lands in a session
  // the list beside them does not show.
  if (row.why.includes("hidden")) { indexState.showHidden = true; listHandle.redraw(); }
  if (row.why.some(why => why !== "hidden")) listHandle.setBuckets(FILTER_BUCKETS);
  if (row.sid) selectSession(row.sid, true);
  // A quoted line (#s1437): the session, open already or not, is searched for the same words, and lands
  // on that line. The view is asked for afresh, since another machine's session mounts a new one.
  if (row.kind === "said" && viewHandle.session() && viewHandle.session() === place(row.sid)?.id) viewHandle.find(row.words, { ts: row.found.ts, who: row.found.who });
}
page.byId("searchResults").onclick = event => { const forget = event.target.closest("[data-forget]"); if (forget) { forgetSearch(forget); return; } const item = event.target.closest("[data-global-index]"); if (item) chooseGlobal(Number(item.dataset.globalIndex)); };
// A press on a row leaves the focus in the field (#s1427): taking it would put the keyboard's room away,
// and the rows would move from under the press before its release made it a click.
page.byId("searchResults").onmousedown = event => { if (event.target.closest("[data-global-index],[data-forget]")) event.preventDefault(); };
/** Whether the keyboard, if one is up, is on the glass. */
const onGlass = () => coarseScreen.matches && (onPhone() || jumpRoom > 0);
// A jump-to is done from the keyboard: ↑/↓ move the highlight, Enter goes. The demo's own handler
// never runs here, so without this Enter did nothing (#294's gap, found by #296's case).
page.byId("searchInput").onkeydown = event => {
  // A key that belongs to an input method's composition is its own: an Enter there commits the words
  // (WebKit sends it with `isComposing` false and keyCode 229), an arrow moves among the candidates.
  if (event.isComposing || event.keyCode === 229) return;
  const n = searchState.globalResults.length;
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault(); if (!n) return;
    // Where no row is lit yet, under a finger, the first arrow lights the chosen one.
    const down = event.key === "ArrowDown", step = coarseScreen.matches && !jumpArrowed ? 0 : down ? 1 : n - 1;
    // None is chosen while past searches stand alone: the arrow begins at the end it comes from.
    searchState.globalIndex = searchState.globalIndex < n ? (searchState.globalIndex + step) % n : down ? 0 : n - 1;
    jumpMoved = true; jumpBack = null; arrowed(true);
    renderGlobalSearch();
    // Keep the highlight in view by moving the LIST's own offset — never scrollIntoView, which the
    // contract bans from this file because the browser may move the transcript with it.
    const list = page.byId("searchResults"), active = list.querySelector(".search-result.active");
    if (active) {
      const r = active.getBoundingClientRect(), l = list.getBoundingClientRect();
      // The first row brings its group's head with it.
      if (!searchState.globalIndex) list.scrollTop = 0;
      else if (r.top < l.top) list.scrollTop -= l.top - r.top;
      else if (r.bottom > l.bottom) list.scrollTop += r.bottom - l.bottom;
    }
  } else if (event.key === "Enter") {
    event.preventDefault();
    // A keyboard on the glass: Return, which reads Search there, ends the typing and opens nothing (#s1483).
    // The keyboard goes down and the rows have the screen, as the find pill's does (#s287). With an arrow
    // pressed the keys are a keyboard's own, and Return goes to the row it moved to, unless none has room.
    if ((jumpRoom && jumpRoom < JUMP_ROW) || (onGlass() && !jumpArrowed)) { conversations.now(); page.byId("searchInput").blur(); return; }
    // Nothing found yet, or lines that answer the words before these: Return asks at once, and opens
    // nothing the reader has not seen.
    const row = searchState.globalResults[searchState.globalIndex];
    if (row && !(row.stale && !jumpMoved)) chooseGlobal(searchState.globalIndex); else conversations.now();
  }
};
for (const type of ["resize", "scroll"]) window.visualViewport?.addEventListener(type, fitJumpTo);
// Focus may come or go with no resize: the dialog opened with the keyboard up, a viewport that stays short.
for (const type of ["focusin", "focusout"]) page.byId("searchLayer").addEventListener(type, fitJumpTo);
page.byId("searchLayer").onclick = event => { if (event.target === page.byId("searchLayer")) closeGlobalSearch(); };
// The theme is the app's: its chrome reads it on the page's root, and the list and the view, which
// each carry their own on their element (#s430 stage 3, #s429 stage 5b), are told together, one value.
const tellTheme = theme => { listHandle.setTheme(theme); viewHandle?.setTheme(theme); };
page.byId("themeBtn").onclick = () => { const dark = page.html().dataset.theme !== "dark"; page.html().dataset.theme = dark ? "dark" : ""; tellTheme(dark ? "dark" : "light"); localStorage.setItem("am-demo-theme", dark ? "dark" : "light"); };
// The page's theme is the root's `data-theme`, however it changes (the toggle, a script, the stored
// theme just below): the list and the view follow it, as everything on the page did while they read
// the root's.
new MutationObserver(() => tellTheme(page.html().dataset.theme === "dark" ? "dark" : "light")).observe(page.html(), { attributes: true, attributeFilter: ["data-theme"] });
// The reader's stored theme, else the app's start theme (#s596), else the page's own.
const openTheme = themeToStart(localStorage.getItem("am-demo-theme"), options.theme);
if (openTheme === "dark") page.html().dataset.theme = "dark";
else if (openTheme === "light") delete page.html().dataset.theme;
// #s33: the collapsed rail is the DESKTOP's. On a phone the sidebar is the drawer, and the rail's
// rules hide its head, its nav and its list: a phone that had the rail stored (1.355 drew a phone
// held sideways as a desktop, and the owner collapsed it there) opened a blank drawer with no
// control left to expand it. So the class never goes on there; the choice stays remembered, and a
// window grown past the phone wears it again.
// The rail is the list drawn small (stage 4): the app decides when, and tells the list, which opens its
// flyouts only then and closes one open when the sidebar comes back.
//
// #s431 stage 3 (design/pane-layout.md, "The owner's order"): the app lays out its list from the window,
// beside what the view needs (`arrangeApp`): the drawer (`app-drawer`, the phone's own list, or a wide
// phone's column held sideways), the rail (`sidebar-off`), or the list at a width, which narrows toward
// 232px before the view's outline folds and gives way to the rail before the session or the pane does.
// The reader's collapse is remembered (`indexState.sidebarOpen`) and a wider window never undoes it; a
// fold the width forced comes back once there is room. A decision of the app's never glides
// (`app-holding`); the reader's own collapse and expand do.
const coarseScreen = matchMedia("(pointer:coarse)");
// A short screen is the phone query's own test (`max-height:500px`), never `innerHeight`: in the iOS
// app's web view it read the short height 60 to 90 ms after the query saw the page grow back past 500,
// so the list was laid out short as the keyboard went down and stayed a drawer (#s650).
const shortScreen = matchMedia("(max-height:500px)");
// A wide phone held sideways, whose list is a column under `app-drawer` (#s37) with a head of its own.
const wideScreen = matchMedia(WIDE_PHONE_QUERY);

// #s701 (the owner, of a phone's list held sideways: "too much space taken by write, search, machines, I'd like
// to implement fast return for those (also apply to portrait mode)"; then "Yes, quick return"): in the
// drawer and a wide phone's column (`app-drawer`) the nav's rows, Write mode, Search and Machines where it
// is a row, give way as the session list scrolls down and come back on the first scroll up, and at its
// top. They fold (`nav-away`), so the list takes their room at once and nothing lies over its rows; the
// list's offset is never written, which an iOS glide would not keep. A fold waits for the scroll to
// go on (`AWAY_AFTER`) and only where the list has more to show than the rows' room, or folding them
// would leave nothing to scroll and bring them straight back. The scroll the fold itself causes (near
// the list's end its offset comes down as the list grows) is not read as the reader's: a scroll that
// comes with a new height of the list's box, or inside the fold's glide (`NAV_QUIET_MS`), moves
// nothing; nor is iOS's bounce past either end, read as the end itself. The rows come back as the
// drawer opens, and anywhere the list is not a drawer or a column.
const NAV_AWAY_AFTER = 24, NAV_BACK_AFTER = 8, NAV_QUIET_MS = 260, NAV_GLIDE_MS = 320;
const sideNav = page.$("#app>.sidebar>.nav");
const navSeen = new WeakMap();
let navRun = 0, navQuietUntil = 0, navGlide = 0;
/** Folds the nav's rows away, or brings them back. A fold starts from the rows' height (`--nav-h`), so
 *  its glide has somewhere to come from; `nav-sliding` holds that height until a return has glided
 *  (on a clock, since a reader who asks for less motion gets no transition to end). */
function navAway(away, instant = false) {
  if (app.classList.contains("nav-away") === away) return;
  navRun = 0;
  navQuietUntil = performance.now() + NAV_QUIET_MS;
  // A fold glides from the rows' height; a return to their content's now (folded, the box has no
  // padding: 16px stands in for it), which a turn of the phone may have changed.
  sideNav.style.setProperty("--nav-h", `${away ? sideNav.offsetHeight : sideNav.scrollHeight + 16}px`);
  // `instant`: no glide, the new layout there before this returns (for the filter's sheet, below).
  if (instant) sideNav.style.transition = "none";
  app.classList.add("nav-sliding");
  sideNav.getBoundingClientRect();
  app.classList.toggle("nav-away", away);
  if (instant) { sideNav.getBoundingClientRect(); sideNav.style.transition = ""; }
  clearTimeout(navGlide);
  if (!away) navGlide = setTimeout(() => app.classList.contains("nav-away") || app.classList.remove("nav-sliding"), NAV_GLIDE_MS);
}
// The list's own scroller, its element's child: a scroll does not bubble, but its capture passes here.
const sessionListBox = page.byId("sessionList");
sessionListBox.addEventListener("scroll", event => {
  const scroller = event.target;
  if (!(scroller instanceof Element) || scroller.parentElement !== sessionListBox) return;
  const room = scroller.scrollHeight - scroller.clientHeight, height = scroller.clientHeight;
  const top = Math.min(Math.max(scroller.scrollTop, 0), Math.max(room, 0)), seen = navSeen.get(scroller);
  navSeen.set(scroller, { top, height });
  if (!app.classList.contains("app-drawer")) return;
  // While the filter's sheet hangs over the list the rows stay as they are, even at its top: the sheet
  // measured its room with them there. They come back as it closes (below).
  if (listSheet && !listSheet.hidden) return;
  if (scroller.scrollTop <= 0) return navAway(false);
  if (!seen || seen.height !== height || performance.now() < navQuietUntil) return;
  const step = top - seen.top;
  navRun = step * navRun > 0 ? navRun + step : step;
  if (navRun >= NAV_AWAY_AFTER && room > sideNav.offsetHeight + NAV_AWAY_AFTER) navAway(true);
  else if (navRun <= -NAV_BACK_AFTER) navAway(false);
}, { capture: true, passive: true });
// Where the room below the row over the list is short (a phone held sideways: in Safari with its tab
// bar the page is 292pt, the row ends at 182 and left the filter's sheet 82, #s705), the rows step
// aside as the sheet opens, at once, so that the list measures the sheet's room without them, and
// come back as it closes; so do rows the list's scroll folded, if it closes with the list at its top.
const SHEET_ROOM = 240;
let navForSheet = false;
sideListHead.addEventListener("click", event => {
  if (!listSheet?.hidden || !app.classList.contains("drawer-one-row") || app.classList.contains("nav-away")) return;
  if (!(event.target instanceof Element) || !event.target.closest("#filterBtn")) return;
  const foot = Math.min(innerHeight, sessionListBox.getBoundingClientRect().bottom);
  if (foot - sideListHead.getBoundingClientRect().bottom >= SHEET_ROOM) return;
  navForSheet = true;
  navAway(true, true);
}, { capture: true });
if (listSheet) new MutationObserver(() => {
  if (!listSheet.hidden) return;
  const atTop = ![...sessionListBox.children].some(child => child.scrollTop > 0);
  if (navForSheet || atTop) navAway(false);
  navForSheet = false;
}).observe(listSheet, { attributes: true, attributeFilter: ["hidden"] });

let listArranged = null, listGlideUntil = 0;
/** What the order reads for the list: the window, the screen, the reader's width and collapse, and what
 *  the view has said of itself (its pane, and whether the reader wants its outline). */
const listInputs = () => ({
  width: page.html()?.clientWidth || innerWidth,
  coarse: coarseScreen.matches,
  short: shortScreen.matches,
  list: readerListWidth(),
  collapsed: !indexState.sidebarOpen,
  view: { paneOpen: !app.classList.contains("preview-off"), outlineWanted: viewOutlineWanted },
});
/** Lays the list out by the order, and tells the view its box changed (`resized`, which remeasures the
 *  transcript once its width settles), except for the view's own pane and outline: the view remeasures
 *  for those itself, from the arrangement it is about to make. */
function arrangeList({ remeasure = true } = {}) {
  paintIsland();
  const decided = arrangeApp(listInputs());
  if (listArranged && JSON.stringify(decided) === JSON.stringify(listArranged)) return;
  // A window narrowed into the drawer finds it shut, over nothing: it opens from its handle.
  const intoDrawer = !!listArranged && listArranged.list !== "drawer" && decided.list === "drawer";
  listArranged = decided;
  if (intoDrawer) mobileShell?.setDrawer(false);
  const hold = performance.now() >= listGlideUntil;
  if (hold) app.classList.add("app-holding");
  app.classList.toggle("app-drawer", decided.list === "drawer");
  if (typeof decided.list === "number") drawListWidth(decided.list);
  // The drawer is a width of its own (`min(86vw, 360px)`), never one the order gave the list: a list
  // narrowed toward 232px kept its `sidebar-tight` into the drawer, whose 10px head padding then
  // put the brand under the ☰ handle (#s583).
  else if (decided.list === "drawer") app.classList.remove("sidebar-tight");
  app.classList.toggle("sidebar-off", decided.list === "rail");
  listHandle.compact(app.classList.contains("sidebar-off"));
  // After the rail's flyout has closed, which hands the filter's sheet back to its home (#s705 review:
  // laid out first, the sheet was taken from the open flyout and left open in the drawer).
  placeDrawerHead();
  paintRailExpand();
  app.getBoundingClientRect();
  if (hold) app.classList.remove("app-holding");
  if (remeasure) viewHandle?.resized();
}
/** #s705: the drawer's head is one row, the brand, Machines and the theme (`drawer-one-row`), and the
 *  list's strip of controls (Collapse all, Expand all, the filter) sits in the row over the list, its
 *  filter's sheet hanging from that row. Anywhere else (the list at a width, a wide phone's column) the
 *  strip and the sheet are back in the head, where the list placed them. Called as the list is laid out
 *  and as a wide phone turns, which lays the list out the same (`app-drawer` either way). Each part moves
 *  only from its home or from the row: a sheet the rail's flyout holds is the flyout's. */
function placeDrawerHead() {
  const oneRow = app.classList.contains("app-drawer") && !wideScreen.matches;
  app.classList.toggle("drawer-one-row", oneRow);
  // The nav's rows give way only in the drawer and a wide phone's column (#s701).
  if (!app.classList.contains("app-drawer")) navAway(false);
  if (oneRow) {
    if (listControls && listControls.parentNode === page.byId("sidebarCollapse").parentNode) sideListHead.append(listControls);
    if (listSheet && listSheet.parentNode === page.$("#app>.sidebar>.side-head")) sideListHead.append(listSheet);
    return;
  }
  if (listControls?.parentNode === sideListHead) page.byId("sidebarCollapse").before(listControls);
  if (listSheet?.parentNode === sideListHead) page.$("#app>.sidebar>.side-head").append(listSheet);
}
wideScreen.addEventListener("change", placeDrawerHead);
// The rail's expand is disabled where the list cannot open beside what the view needs (its title says
// why; `aria-disabled`, so the title still shows); the drawer's handle always opens the drawer.
function paintRailExpand() {
  const expand = page.byId("sidebarMiniExpand"), blocked = !!listArranged && !listArranged.canOpen;
  expand.setAttribute("aria-disabled", String(blocked));
  expand.title = blocked ? "Too narrow to open the sidebar beside the session: widen the window" : `Expand the sidebar  ( ${hintFor("sidebar-toggle")} )`;
}
function toggleSidebar(open) {
  if (open && listArranged && !listArranged.canOpen) return;
  indexState.sidebarOpen = open;
  listGlideUntil = performance.now() + GLIDE_MS;
  arrangeList();
  persist();
}
page.byId("sidebarCollapse").onclick = () => toggleSidebar(false); page.byId("sidebarMiniExpand").onclick = () => toggleSidebar(true);
page.byId("sidebarCollapse").title = `Collapse the sidebar into its icon rail  ( ${hintFor("sidebar-toggle")} )`;
addEventListener("resize", () => arrangeList());
coarseScreen.addEventListener("change", () => arrangeList());
shortScreen.addEventListener("change", () => arrangeList());
/** #s702: the side a phone held sideways keeps its island on (`islandSide`, the view's own rule), on
 *  `#app` as `island-left` or `island-right`: the app's chrome there (the drawer, its handle, a wide
 *  phone's column) takes the screen's whole inset on that side, and the other side keeps what its
 *  corners need (production.css, `--safe-cap-left` and `--safe-cap-right`). Read as the list is laid out and
 *  as the phone turns, which from one side to the other changes no size. */
function paintIsland() {
  const side = islandSide();
  app.classList.toggle("island-left", side === "left");
  app.classList.toggle("island-right", side === "right");
}
onScreenTurn(paintIsland);
// #s593: the layout width can change with no `resize` event. Safari's page zoom on an iPad (⌘ and =)
// took an 834px page to 725 and fired none, so the list stayed a column where the order gives the
// drawer, until a reload. The root's own box sees every change of the width, however it came.
{
  let rootWidth = page.html().clientWidth;
  new ResizeObserver(() => {
    const width = page.html().clientWidth;
    if (width === rootWidth) return;
    rootWidth = width;
    arrangeList();
  }).observe(page.html());
}
// #96: the session list is resizable, the way the preview pane is — a handle on the sidebar's
// own right edge. The width is the viewer's: it is written to `--sidebar-user` (production.css
// feeds it to the grid only above the mobile breakpoint, so a phone keeps its full-width
// sheet), remembered across reloads, reset by a double-click and nudged by the arrow keys.
const SIDEBAR_WIDTH_KEY = "am-sidebar-width";
const SIDEBAR_MIN = 232, SIDEBAR_MAX = 520, SIDEBAR_DEFAULT = 300;
// Where the head's controls stop fitting at their full size (#202/#210): the row is the shell
// switch plus five 34px glyphs with 1px between them, and the head's padding either side.
const SIDEBAR_TIGHT = 272;
const sidebarResizer = document.createElement("div");
sidebarResizer.className = "sidebar-resizer";
sidebarResizer.id = "sidebarResizer";
sidebarResizer.setAttribute("role", "separator");
sidebarResizer.setAttribute("aria-orientation", "vertical");
sidebarResizer.setAttribute("aria-label", "Resize the session list");
sidebarResizer.setAttribute("aria-valuemin", String(SIDEBAR_MIN));
sidebarResizer.setAttribute("aria-valuemax", String(SIDEBAR_MAX));
sidebarResizer.tabIndex = 0;
page.$(".sidebar").append(sidebarResizer);
// Two widths, kept apart (#s431 stage 3): the READER's, which the drag, the arrow keys and storage
// keep, and the one the list is GIVEN, which the owner's order narrows toward 232px for the view
// (`arrangeList`), and which the head's tightness and the room the app could give the view read.
let readerWidth = SIDEBAR_DEFAULT;
const clampWidth = value => {
  // A drag that reaches x=0 is a drag to the minimum, not a request for the default: 0 is a
  // width, so only a value that is not a number at all falls back.
  const asked = Number(value);
  return Math.max(SIDEBAR_MIN, Math.min(SIDEBAR_MAX, Math.round(Number.isFinite(asked) ? asked : SIDEBAR_DEFAULT)));
};
readerWidth = clampWidth(localStorage.getItem(SIDEBAR_WIDTH_KEY) || SIDEBAR_DEFAULT);
sidebarResizer.title = `Drag to resize the session list · double-click for ${SIDEBAR_DEFAULT}px`;
function readerListWidth() { return readerWidth; }
/** The list drawn at the width it is given. */
function drawListWidth(width) {
  page.html().style.setProperty("--sidebar-user", `${width}px`);
  // Below `SIDEBAR_TIGHT` the head's own row — the shell switch and five glyphs — is wider than
  // the sidebar, and the last of them (the sidebar collapse) would sit outside it. The CSS class
  // squeezes the glyphs and the head's padding so every control stays reachable at the narrowest
  // width the reader can drag to, which is what #202's sixth glyph cost (measured: the row is
  // 237px wide and needs 275 with the head's padding, against a 232px minimum).
  app.classList.toggle("sidebar-tight", width < SIDEBAR_TIGHT);
  sidebarResizer.setAttribute("aria-valuenow", String(width));
}
/** The widest the list may be drawn at now: the widest reader's width the owner's order draws as asked,
 *  so the list's edge takes room from the session and the pane down to M each and stops before a part
 *  would fold, or, on a touch screen, before the view would become the phone reader (#s478). */
function widestList() {
  if (typeof listArranged?.list !== "number") return SIDEBAR_MAX;
  const inputs = listInputs();
  for (let width = SIDEBAR_MAX; width > SIDEBAR_MIN; width--) if (arrangeApp({ ...inputs, list: width }).list === width) return width;
  return SIDEBAR_MIN;
}
/** The list's width as drawn, which a drag and the arrow keys move from. */
function sidebarWidth() { return typeof listArranged?.list === "number" ? listArranged.list : readerWidth; }
function setSidebarWidth(value, remember) {
  // The edge stops at the widest the order draws. A press or a drag past it asks for nothing the order
  // would draw, so it keeps a reader's width the window narrows, and never lowers it to what is drawn.
  const asked = clampWidth(value), limit = widestList();
  readerWidth = asked <= limit ? asked : Math.max(limit, readerWidth);
  sidebarResizer.title = `Drag to resize the session list · double-click for ${SIDEBAR_DEFAULT}px`;
  if (remember) localStorage.setItem(SIDEBAR_WIDTH_KEY, String(readerWidth));
  arrangeList();
  return readerWidth;
}
sidebarResizer.addEventListener("pointerdown", event => {
  if (!indexState.sidebarOpen) return;
  event.preventDefault();
  // A synthetic pointer (a test, an assistive tool) has no capture to take — the drag is driven
  // from the window either way, so a refused capture must not end it.
  try { sidebarResizer.setPointerCapture(event.pointerId); } catch (_) {}
  sidebarResizer.classList.add("dragging"); app.classList.add("resizing");
  let width = readerWidth;
  const move = moved => { width = setSidebarWidth(moved.clientX, false); };
  const up = () => {
    removeEventListener("pointermove", move); removeEventListener("pointerup", up);
    sidebarResizer.classList.remove("dragging"); app.classList.remove("resizing");
    localStorage.setItem(SIDEBAR_WIDTH_KEY, String(width));
  };
  addEventListener("pointermove", move); addEventListener("pointerup", up);
});
// The double-click names the default: it is the reader's width from then on, drawn as the window allows.
sidebarResizer.ondblclick = () => {
  readerWidth = SIDEBAR_DEFAULT;
  localStorage.setItem(SIDEBAR_WIDTH_KEY, String(readerWidth));
  arrangeList();
};
sidebarResizer.onkeydown = event => {
  const step = event.shiftKey ? 32 : 8;
  if (event.key === "ArrowLeft") setSidebarWidth(sidebarWidth() - step, true);
  else if (event.key === "ArrowRight") setSidebarWidth(sidebarWidth() + step, true);
  else return;
  event.preventDefault();
};
addEventListener("popstate", () => { const id = new URLSearchParams(location.search).get("session"); if (id && id !== indexState.selected) selectSession(id, false); });

// #313 — the phone shell (the owner: "it does not feel native at all"), its app half: the drawer.
//  - The session list is a DRAWER over part of the session view, never all of it. A handle fixed at
//    the top left opens and closes it, and stays where it is either way — it is a sibling of the
//    drawer in #app, not inside the top bar, whose layer sits under the drawer. A tap on the dimmed
//    part of the view closes it; choosing a session closes it at once (`selectSession`).
//    `mobile-detail` keeps its meaning from #310: present = the drawer is shut.
// The dock, its sheets and the keyboard ride are the session view's (session-view.js).
var mobileShell;
{
  const WIDE = matchMedia(WIDE_PHONE_QUERY);
  const handle = document.createElement("button");
  handle.type = "button";
  handle.className = "drawer-handle";
  handle.id = "drawerHandle";
  // ☰ for the drawer; held sideways on a wide phone, where it hides and shows a COLUMN, the sidebar
  // glyph, as an iPad keeps its sidebar button by the content (`labelHandle` swaps them).
  const DRAWER_GLYPH = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16"/></svg>';
  handle.innerHTML = DRAWER_GLYPH;
  const scrim = document.createElement("div");
  scrim.className = "drawer-scrim";
  scrim.id = "drawerScrim";
  app.append(scrim, handle);

  // #s37 (design/phone-landscape.md §3.2): on a WIDE phone held sideways the session list is a
  // column beside the session, and the handle hides and shows it. That is its own remembered choice
  // (`am-phone-column`): the drawer's `mobile-detail` and the desktop's rail mean other things, and
  // #s33 was one layout's state governing another.
  const COLUMN_KEY = "am-phone-column";
  let columnOff = (() => { try { return localStorage.getItem(COLUMN_KEY) === "0"; } catch (_) { return false; } })();
  const labelHandle = () => {
    const glyph = WIDE.matches ? svg("sidebar") : DRAWER_GLYPH;
    if (handle.dataset.glyph !== (WIDE.matches ? "column" : "drawer")) { handle.innerHTML = glyph; handle.dataset.glyph = WIDE.matches ? "column" : "drawer"; }
    const open = WIDE.matches ? !columnOff : !app.classList.contains("mobile-detail");
    const words = WIDE.matches ? (open ? "Hide the session list" : "Show the session list") : open ? "Close the session list" : "Open the session list";
    handle.setAttribute("aria-expanded", String(open));
    handle.title = words;
    handle.setAttribute("aria-label", words);
  };
  const setColumn = open => {
    columnOff = !open;
    try { localStorage.setItem(COLUMN_KEY, open ? "1" : "0"); } catch (_) {}
    app.classList.toggle("phone-column-off", columnOff);
    labelHandle();
    // Shown again, the column's list is back at its top (a hidden box keeps no offset), and so are its
    // rows (#s701 review).
    if (open) navAway(false);
  };
  app.classList.toggle("phone-column-off", columnOff);
  // The drawer keeps its own state on a wide phone too — choosing a session still shuts it — so a
  // turn to portrait finds it as a phone leaves it; only the column is shown in its place.
  const setDrawer = open => {
    app.classList.toggle("mobile-detail", !open);
    labelHandle();
    if (open) viewHandle?.closePane();
    if (open) navAway(false);
  };
  handle.onclick = () => (WIDE.matches ? setColumn(columnOff) : setDrawer(app.classList.contains("mobile-detail")));
  scrim.addEventListener("click", () => setDrawer(false));
  // Esc closes an open drawer (#s431 stage 3: a mouse reader's drawer too), unless a layer took it.
  addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.defaultPrevented || !app.classList.contains("app-drawer") || app.classList.contains("mobile-detail") || WIDE.matches) return;
    // A dialog over the drawer closes by the browser's own Escape, which a mark would take from it; ⌘K's box by its
    // own listener, which is bound after this one.
    if (page.$("dialog[open]") || jumpOpen()) return;
    event.preventDefault();
    setDrawer(false);
  });
  setDrawer(!app.classList.contains("mobile-detail"));

  // #s703 (the owner: "I'd put them to the right bottom, similar to the portrait mode"): the column holds
  // the sessions alone, and Turns, Tasks and Agents open from the dock as upright (session-view.js).
  // Across the wide layout the handle speaks of the column or of the drawer.
  WIDE.addEventListener("change", labelHandle);

  mobileShell = {
    setDrawer,
    /** What the handle does: the drawer opens or shuts, or a wide phone's column shows or hides. */
    toggle: () => handle.onclick(),
  };
}

// Write mode is the app's (#s429 stage 7): its switch in the sidebar, the rail's write button, the
// help that says writing needs a paired monitor, and the confirm layer that grants a live pane. The
// view hears whether writing is on and asks for the confirm through its `write` option, and is told
// when the switch moves (`writeChanged`). Native mode wraps the switch's handler (native-entry.js,
// native-mode.js), so it is bound before either loads.
// #s577: where this reader's writes cannot reach the monitor, the switch is drawn disabled and says
// why under it (`writeReason`), the first thing missing as the server named it (`data-write`): a
// switch that turned on and could not send looked like a broken one. A click on it, or on ⓘ, opens
// the longer help.
// `here` is the help for a reader at the monitor's own machine, who pairs from the page
// (design/pair-from-the-page.md, #s618 and #s619): its button opens `/pair`, where the monitor shows
// a code on this machine to type in. On a monitor not yet paired that pairs the monitor too, which
// the help says before the button, as `/pair` says again before it asks. `help` is for a reader
// elsewhere, whom `/pair` would show a code on a screen they cannot see (#s630): a browser there
// pairs the way a phone does, from a code the monitor's machine prints.
// The line under the switch leads with what to do: pair first. Hovering the disabled switch adds how
// (`tip`, and `tipHere` for a reader at the monitor's machine, whose help pairs from the page): a
// reader who never noticed the line still meets the advice where they point. A click there opens the
// help, so the tooltip says what the help holds, never that the click pairs: the help's button does
// that, after a code. A touch screen has no hover, so there the line is the advice and a tap on it,
// the switch or ⓘ opens the help, which says the same how at length.
// The collapsed rail's ✎ says it in its title (`rail`, `railHere`, else `tip`), which offers no
// click: on the rail the help would open inside the list the rail hides, so nothing would show.
// The help, once open, stays open, and says what writing needs NOW: over several machines a session
// of another may open beside it (#s709), so a paint draws it again while it is open, when its words
// would change (a redraw with the same words would only drop a focus or a selection inside it).
const WRITE_NEED = {
  monitor: {
    line: "Pair first to turn it on: <code>agent-monitor --pair</code>",
    tip: "Pair first to turn on write mode: run agent-monitor --pair in a terminal on the monitor's machine.",
    tipHere: "Pair first to turn on write mode. Click for how to pair this browser (it pairs the monitor too), or run agent-monitor --pair in a terminal here.",
    railHere: "Pair first to turn on write mode: run agent-monitor --pair in a terminal here.",
    help: "<b>Write mode needs a paired monitor</b><p>Run this in a terminal on the monitor's machine:</p><code>agent-monitor --pair</code>",
    here: "<b>Write mode needs a paired monitor</b><p>Pairing this browser pairs the monitor too: from then on it requires pairing for every browser and tool that reaches it.</p><p class='write-pair'></p><p>Or run this in a terminal on this machine:</p><code>agent-monitor --pair</code>",
  },
  browser: {
    line: "Pair this browser first to turn it on",
    tip: "Pair this browser first to turn on write mode. Click for the command to run on the monitor's machine.",
    tipHere: "Pair this browser first to turn on write mode. Click for how to pair it from this page, or run agent-monitor --pair in a terminal here.",
    rail: "Pair this browser first to turn on write mode: Write mode's help in the sidebar gives the command to run on the monitor's machine.",
    railHere: "Pair this browser first to turn on write mode: run agent-monitor --pair in a terminal here.",
    // A monitor a LaunchAgent starts prints no address to its log (#s204): `--pair` in a terminal
    // hands off to the running monitor and prints the address that carries the token.
    // #s630: a reader elsewhere reads the page without the token only through a relay the gate takes
    // for this user's own (tailscale serve's runs as another user and is refused), which --pair-phone
    // does not find by itself, so the command names the address this reader uses (`showPairHelp`).
    help: "<b>This browser is not paired</b><p>The monitor is paired, but this browser holds no pairing token, so the monitor would refuse what it sends. Run this in a terminal on the monitor's machine: it prints a link to open in this browser, and a short code to type at the address it names.</p><code>agent-monitor --pair-phone</code>",
    here: "<b>This browser is not paired</b><p>The monitor is paired, but this browser holds no pairing token, so the monitor would refuse what it sends. The monitor shows a code on this machine to type into its page.</p><p class='write-pair'></p><p>Or run this in a terminal on this machine: it prints the address that pairs a browser, and opens it in the default one.</p><code>agent-monitor --pair</code>",
  },
  host: {
    line: "This page only reads sessions",
    tip: "The server that serves this page offers reading only.",
    help: "<b>This page does not write</b><p>The server that serves it offers reading only.</p>",
  },
  // #s595: over several machines, writing follows the machine the open session runs on, so with no
  // session open there is none to follow.
  session: {
    line: "Open a session to write to it",
    tip: "Write mode follows the machine the open session runs on.",
    help: "<b>Open a session to write to it</b><p>Write mode follows the machine the open session runs on.</p>",
  },
};
const writeReason = document.createElement("div");
writeReason.id = "writeReason";
writeReason.className = "write-reason";
page.byId("writeBtn").after(writeReason);
writeReason.onclick = () => showPairHelp();
// The hover advice: the reference's tooltip (`.nav-tooltip`, the attention filter's), shown only
// while the switch is disabled and never on a touch screen (production.css).
const writeTip = document.createElement("span");
writeTip.id = "writeTip";
writeTip.className = "nav-tooltip";
writeTip.setAttribute("role", "tooltip");
page.byId("writeBtn").append(writeTip);
const writeReasonText = need => { const el = document.createElement("div"); el.innerHTML = need.line; return el.textContent; };
/** Whether the help for `need` is the one for a reader at the monitor's machine, who pairs from the
 *  page (`here`). Never over several machines (#s816, the owner on #s815): that is the native app, which
 *  holds each machine's pairing itself and whose relay refuses `/pair`, so a machine it says is
 *  local (This Mac) gets the terminal's words, with no Pair this browser. */
const pairsHere = need => !merged && !!need?.here && !!handleOf(viewMachine)?.local;
/** The hover advice for `need`: what to do first and how. */
const writeTipText = need => (pairsHere(need) ? need.tipHere : need.tip) || writeReasonText(need);
/** The rail ✎'s advice for `need`: the same, offering no click. */
const writeRailText = need => (pairsHere(need) ? need.railHere : need.rail) || need.tip || writeReasonText(need);
/** What writing still needs for the session open now, as `WRITE_NEED` names it, or "" where this
 *  reader's writes reach its server (#s577). Over several machines (#s595) that is the open session's
 *  machine's, and with no session open, a session. A handle that does not say its writes reach the
 *  server (`writes`) is read as needing pairing, as the view reads it (control-store.js). */
function writeNeedNow() {
  if (merged && place(indexState.selected)?.machine !== viewMachine) return "session";
  const handle = merged ? handleOf(viewMachine) : controlState;
  return handle.writes ? "" : handle.writeNeed || "monitor";
}
/** The words for what writing needs now, or null where it is open. */
const writeNeedWords = () => { const word = writeNeedNow(); return word ? WRITE_NEED[word] || WRITE_NEED.monitor : null; };
/** Whether writing is on for the session open now. */
const writeOn = () => controlState.write && (!merged || !writeNeedNow());
function paintWrite() {
  const need = writeNeedWords();
  page.byId("writeSwitch").setAttribute("aria-checked", String(writeOn()));
  page.byId("writeSwitch").setAttribute("aria-disabled", String(!!need));
  page.byId("writeBtn").classList.toggle("on", writeOn());
  page.byId("writeBtn").classList.toggle("disabled", !!need);
  page.byId("sidebarMiniWrite").classList.toggle("on", writeOn());
  page.byId("sidebarMiniWrite").classList.toggle("disabled", !!need);
  page.byId("sidebarMiniWrite").title = need ? `Write mode: ${writeRailText(need)}` : "Write mode";
  page.byId("writeInfo").hidden = !need;
  writeReason.hidden = !need;
  writeReason.innerHTML = need ? need.line : "";
  writeTip.textContent = need ? writeTipText(need) : "";
  if (need) page.byId("writeSwitch").setAttribute("aria-describedby", "writeTip");
  else page.byId("writeSwitch").removeAttribute("aria-describedby");
  if (!page.byId("writeHelp").hidden && pairHelpKey() !== drawnPairHelp) drawPairHelp();
}
/** What decides the help's words: what writing needs, whether the reader pairs from here, and the
 *  server the help is about (its command and its button name it). */
const pairHelpKey = () => `${writeNeedNow()}|${pairsHere(writeNeedWords())}|${handleOf(viewMachine)?.base || ""}`;
let drawnPairHelp = "";
function showPairHelp() {
  drawPairHelp();
  const help = page.byId("writeHelp");
  help.hidden = false; help.classList.add("show");
}
/** The help's words for what writing needs now (`showPairHelp` opens it, `paintWrite` keeps it
 *  current while it is open). */
function drawPairHelp() {
  drawnPairHelp = pairHelpKey();
  const help = page.byId("writeHelp");
  const need = writeNeedWords();
  // The server whose writes the help is about: the open session's machine's over several.
  const handle = handleOf(viewMachine);
  const here = pairsHere(need);
  help.innerHTML = need ? (here ? need.here : need.help)
    : "<b>Monitor is paired</b><p>With write mode on, a writable session shows a compose box. A live terminal still needs its own grant.</p>";
  if (need === WRITE_NEED.browser && !here) {
    const base = handle.base || "";
    const address = /^https?:\/\//.test(base) ? base : location.origin + base;
    help.querySelector("code").textContent = `agent-monitor --pair-phone --url ${address}/`;
  }
  if (here) {
    const go = document.createElement("button");
    go.type = "button";
    go.className = "smallbtn primary";
    go.textContent = "Pair this browser";
    go.onclick = () => location.assign(`${handle.base || ""}/pair`);
    help.querySelector(".write-pair").append(go);
  }
}
page.byId("writeSwitch").onclick = () => {
  if (writeNeedNow()) { showPairHelp(); return; }
  controlState.write = !controlState.write;
  paintWrite();
  viewHandle.writeChanged();
};
page.byId("writeBtn").onclick = event => { if (!event.target.closest("button")) page.byId("writeSwitch").click(); };
page.byId("writeInfo").onclick = event => { event.stopPropagation(); showPairHelp(); };
// The confirm layer answers the view's last ask: the passcode given ("" with no field) on Confirm,
// null on Cancel, and null for an ask a newer one replaced. Its passcode field, once drawn, stays.
let confirming = null;
function confirmWrite({ title, text, passcode }) {
  confirming?.(null);
  const layer = page.byId("confirmLayer"), dialog = layer.querySelector(".dialog");
  layer.querySelector("h3").textContent = title;
  page.byId("confirmText").textContent = text;
  let input = dialog.querySelector(".passcode-input");
  if (passcode && !input) { input = document.createElement("input"); input.className = "passcode-input"; input.type = "password"; input.placeholder = "Monitor passcode"; dialog.insertBefore(input, dialog.querySelector(".dialog-actions")); }
  layer.classList.add("production-open");
  if (passcode) input.focus();
  return new Promise(resolve => {
    confirming = answer => { confirming = null; layer.classList.remove("production-open"); resolve(answer); };
  });
}
page.byId("cancelSend").onclick = () => { if (confirming) confirming(null); else page.byId("confirmLayer").classList.remove("production-open"); };
page.byId("confirmSend").onclick = () => confirming?.(page.$(".passcode-input")?.value || "");
paintWrite();

// The session view (session-view.js): its three parts are columns of this grid, and it draws into
// the page, as it does in every host (design/session-view-component.md, #s438). What it needs from
// the app is passed in here; what the app asks of it is the handle. Every optional control stays on
// unless the native app switched it off (`show`, #s596), and the app keeps the page's keyboard
// (`keyboard: "page"`, the keymap below).
// The list is laid out before the view mounts, so the view's first decision (and the outline's default
// for a reader with none remembered) reads the box it will have beside the list.
arrangeList();
mountView();
/** Whether the view is the phone reader, said again on the page's root (`view-phone`) for the app's own rules
 *  (`APP_ARRANGED` in scripts/session-view-css.mjs), the toast, every field of the page and the buttons of the view
 *  and the app, and for shared-Codex mode's (monitor.css), whose dialogs stand outside both. A `:has()` on the root
 *  would say it too, and make every text change restyle each button of the page (#s1245, #s1250). The view decides
 *  it, so this only copies its class, whenever it changes. */
function sayViewPhone() { page.html().classList.toggle("view-phone", saysPhone(viewRoot.element())); }
new MutationObserver(sayViewPhone).observe(viewRoot.element(), { attributes: true, attributeFilter: ["class"] });
/** Mount the session view in its element, with what the app passes it: on the one server, or over
 *  several machines (#s595) on the machine it is mounted on now, with the list's rows and the ids it
 *  passes back mapped between the list's and the machine's own (`forView`). */
function mountView() {
const rows = merged ? merged.forView(listHandle, viewMachine) : null;
viewHandle = mountSessionView(viewRoot.element(), {
  theme: page.html().dataset.theme === "dark" ? "dark" : "light",
  backend: handleOf(viewMachine),
  assets: options.assets ?? undefined,
  // The native app's (#s596): the controls it switched off, Review at every width, and its frame.
  show: showFor(VIEW_CONTROLS),
  reviewSheet: options.reviewSheet ?? undefined,
  frame: options.frame ?? undefined,
  // #s772: Copy link copies the machine's own page for the record, where the app gave its address.
  linkFor: linkOn(viewMachine),
  // #s1135: the page's own release, which a saved viewport history names beside the machine's.
  version: options.version ?? undefined,
  grid: app,
  keyboard: "page",
  write: { on: writeOn, confirm: confirmWrite },
  // A tab of its own (#s433): the server's own pages, one page at three addresses that say what it
  // shows (`/detached?session=…` for the transcript's ↗; `/markdown?…` and `/image?…` for the pane's,
  // as before it). The native app turns every ↗ off with `show: { detach: false }` (#s596) until it
  // opens windows of its own.
  detachTo: ({ href }) => href,
  selectedId: rows ? rows.selectedId : () => listHandle.selected(),
  sessionRow: rows ? rows.sessionRow : id => listHandle.row(id),
  sessionWorkers: rows ? rows.sessionWorkers : id => listHandle.workers(id),
  selectSession: rows ? (id, push) => selectSession(rows.listId(id), push) : selectSession,
  renderList: () => listHandle.redraw(),
  refreshIndex: () => listHandle.refresh(),
  pauseIndex: () => listHandle.stop(),
  resumeIndex: () => listHandle.start(),
  parentShown: rows ? id => parentShown(rows.listId(id)) : parentShown,
  openList: () => app.classList.remove("mobile-detail"),
  openSidebar: () => toggleSidebar(true),
  // The pane opening or shutting can change the list (the owner's order): the app arranges it at once,
  // before the view decides in the same task, so the view decides at its new width.
  paneLayout: (name, on) => { app.classList.toggle(name, on); if (name === "preview-off") arrangeList({ remeasure: false }); },
  // What the view tells its host (stage 6). The view still draws its own top bar, title, turn and
  // Info included (the app's phone bar takes them at embedding's step 6), and the app has no use yet
  // for a file opened or a link copied: today's page does nothing with any of them. It shows a toast.
  onTitle: () => {},
  onTurn: () => {},
  onInfo: () => {},
  onFile: () => {},
  onLinkCopied: () => {},
  onToast: toast,
  // The reader's choice of the outline (#s431 stage 3), which the app keeps to arrange its list by.
  onOutline: ({ wanted }) => { viewOutlineWanted = wanted; arrangeList({ remeasure: false }); },
  // The room the app could give the view: its list's width less 232 while the list is shown (it
  // narrows for the outline but never folds for it), and none on the rail or in the drawer.
  room: () => (typeof listArranged?.list === "number" ? listArranged.list - LIST_MIN : 0),
});
sayViewPhone();
}
// The rail's write button reaches the write switch itself (#54): the demo clicks the write
// BUTTON, whose handler ignores a click that lands on a button — a programmatic click does.
// Shared Controls already binds this rail action to native session creation.
if (!viewHandle.controls.nativeActive) page.byId("sidebarMiniWrite").onclick = () => page.byId("writeSwitch").click();
// The keymap (parity #11): the classic view's keys, resolved by keymap.js — the view's actions from
// its handle, the list's and the sidebar's here.
const appKeys = {
  // With no session open there is no session search: `/` opens ⌘K's jump-to, and ⌘F or Ctrl+F
  // (#s509) is left to the browser's find. The view's answer (`false` while a phone's reply box holds
  // the dock) is the press's.
  "search": event => {
    if (indexState.selected) return viewHandle.keys.search();
    if (event?.metaKey || event?.ctrlKey) return false;
    openGlobalSearch();
  },
  // The key toggles what is shown (#s431 stage 3): the list folds to its rail, the rail opens where the
  // list fits beside the view, and the drawer opens and shuts; a rail the width holds stays as it is.
  "sidebar-toggle": () => (listArranged?.list === "drawer" ? mobileShell?.toggle() : toggleSidebar(listArranged?.list === "rail")),
};
/** A key's action, looked up as the key comes (#s595: the view a key reaches is the one mounted now,
 *  never the first one's keys copied at the mount): the sidebar's toggle, then the list's keys, then
 *  the app's search, then the view's. */
function keyAction(action) {
  if (action === "sidebar-toggle") return appKeys[action];
  if (Object.hasOwn(listHandle.keys, action)) return listHandle.keys[action];
  return action === "search" ? appKeys.search : viewHandle.keys[action];
}
// A key with no action here (a control a host switched off) is left to the page, as the view's own
// binding leaves it; every action the keymap names has one in the app, so nothing changes for it. Nor is a
// bare key the session's while ⌘K's box stands over it with its field not focused (#s1483).
bindKeymap(document, target => (target?.closest?.(".tree-row") ? "list" : "view"), (action, event) => {
  if (jumpOpen() && !event.metaKey && !event.ctrlKey && !event.altKey) return false;
  const run = keyAction(action); return run ? run(event) : false;
});
addEventListener("keydown", event => { if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") { event.preventDefault(); openGlobalSearch(); } else if (event.key === "Escape" && jumpOpen()) { event.preventDefault(); closeGlobalSearch(); } });

arrangeList();
listHandle.start();
}

/** Install native routing only after an explicit server activation succeeds. Native mode is the
 *  monitor's own: the view installs the controls, and the session index follows them here. */
export async function installNativeController(Controller, status, onDisabled, nativeStyles, menuMount = null) {
  return viewHandle.installNativeControls(Controller, status, nativeStyles, menuMount, {
    enabled: controller => {
      listHandle.setSource({ load: () => controller.loadSessions(), group: (groups, build) => controller.groupSessions(groups, build) });
    },
    disabled: () => {
      listHandle.setSource({ load: null, group: null });
      onDisabled();
    },
  });
}
