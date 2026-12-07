import { appendDesktopHelp, mountNativeMenu, renderNativeMenu, renderNativeServerStatus, positionNativeMenu, readNativeStatus, ownsNativeServer, confirmNativeShutdown, receiptNotice, receiptNoticeNode } from "./native-menu.js";
import { backend } from "./backend.js";
import { page, viewRoot } from "./view-root.js";

const byId = viewRoot.byId;
import { isCodexSession, usesNativeControls } from "./native-policy.js";

/** How often an enabled native mode asks its server how full the receipt store is (#s771): the
 *  server reads the store on the same clock, and after every native write. */
const RECEIPT_POLL_MS = 60_000;

/** Native mode's mark, on the page's body, which the app, the compose box and native mode's own
 *  stylesheet read, and on the session view's element, which the view's stylesheet reads (#s429
 *  stage 5b: its rules name nothing outside the view). */
function markShared(on) {
  for (const element of [page.body(), viewRoot.element()]) {
    if (!element) continue;
    if (on) element.dataset.sharedCodex = "true";
    else delete element.dataset.sharedCodex;
  }
}

/** Own only the presentation changes made by the optional native controller. */
class NativePresentation {
  /** `compose` is the ordinary compose box's own state (control-store.js), whose row the native view clears. */
  constructor(compose) {
    this.compose = compose;
    this.input = byId("composeInput");
    this.parent = this.input.parentNode; this.next = this.input.nextSibling;
    this.nodes = new Set(page.$$("*"));
    this.saved = ["writeBtn", "writeNotice", "composeFab", "closeComposer", "sidebarMiniWrite", "sendBtn", "composeInput", "composer"].map(id => {
      const node = byId(id);
      return { node, attributes: [...node.attributes].map(attribute => [attribute.name, attribute.value]),
        events: Object.fromEntries(["onclick", "oninput", "onkeydown", "onpaste"].map(key => [key, node[key]])) };
    });
    this.viewport = page.$("meta[name=viewport]"); this.viewportContent = this.viewport.content;
  }
  capture() {
    this.native = this.saved.map(({ node }) => ({ node, attributes: [...node.attributes].map(attribute => [attribute.name, attribute.value]),
      events: Object.fromEntries(["onclick", "oninput", "onkeydown", "onpaste"].map(key => [key, node[key]])) }));
    this.nativeParent = this.input.parentNode;
    this.owned = [...page.$$("*")].filter(node => !this.nodes.has(node) && this.nodes.has(node.parentNode))
      .map(node => ({ node, hidden: node.hidden }));
    for (const { node } of this.owned) node.classList.add("codex-native-only");
  }
  apply(snapshot) {
    for (const { node, attributes, events } of snapshot) {
      for (const attribute of [...node.attributes]) node.removeAttribute(attribute.name);
      for (const [name, value] of attributes) node.setAttribute(name, value);
      Object.assign(node, events);
    }
  }
  show() {
    this.apply(this.native);
    this.nativeParent.append(this.input);
    for (const { node, hidden } of this.owned) node.hidden = hidden;
    markShared(true);
  }
  hide() {
    for (const { node } of this.owned) {
      if (node.matches(":popover-open")) node.hidePopover();
      if (node.open && typeof node.close === "function") node.close();
      node.hidden = true;
    }
    this.parent.insertBefore(this.input, this.next);
    this.apply(this.saved);
    markShared(false); delete page.body().dataset.sharedReaderOpen;
    this.viewport.content = this.viewportContent;
    const composer = byId("composer"); composer.removeAttribute("data-shared-constrained");
    composer.classList.remove("production-show"); this.compose.row = null;
    page.body().style.removeProperty("--shared-composer-height");
    byId("transcript").style.paddingBottom = "";
  }
}

/** Compose ordinary controls with an explicitly enabled Codex controller. */
export class NativeModeControls {
  constructor(ordinary, actions, menuMount = null) {
    this.ordinary = ordinary; this.actions = actions; this.mode = "off"; this.view = "ordinary";
    this.intent = "none"; this.status = null; this.drafts = new Map(); this.draftRevisions = new Map(); this.composerGeneration = 0;
    ordinary.actions = { ...ordinary.actions, captureComposer: () => this.captureOrdinarySend(), repaintComposer: () => this.paint() };
    this.lastOrdinarySession = this.actions.selectedId();
    ({ button: this.button, menu: this.menu } = menuMount || mountNativeMenu(() => this.openMenu()));
    if (menuMount) this.button.onclick = () => this.menu.matches(":popover-open") ? this.menu.hidePopover() : this.openMenu();
    new ResizeObserver(() => this.positionMenu()).observe(this.menu);
    visualViewport?.addEventListener("resize", () => this.positionMenu());
    visualViewport?.addEventListener("scroll", () => this.positionMenu());
    const originalSwitch = page.byId("writeSwitch").onclick;
    page.byId("writeSwitch").onclick = async event => {
      if (this.pending) return;
      if (this.writing && this.enabled && !await this.disable()) return;
      originalSwitch(event); this.paint();
    };
    const originalMiniWrite = page.byId("sidebarMiniWrite").onclick;
    page.byId("sidebarMiniWrite").onclick = event => this.enabled && this.writing && (!this.actions.selectedRow() || isCodexSession(this.actions.selectedRow()))
      ? this.newSession() : originalMiniWrite(event);
    byId("composeInput").addEventListener("input", () => {
      const session = this.ordinary.compose.row?.id || this.actions.selectedId();
      if (!this.nativeActive && session) {
        this.drafts.set(session, byId("composeInput").value);
        this.draftRevisions.set(session, (this.draftRevisions.get(session) || 0) + 1);
      }
    });
    this.paint();
  }
  get enabled() { return ["on", "confirming", "disabling"].includes(this.mode); }
  /** Whether the reader has writing on: the host's write mode (the view's `write` option), the app's switch. */
  get writing() { return !!this.actions.write?.on(); }
  /** A late ordinary response may retire its own revision, never another controller's editor. */
  captureOrdinarySend() {
    const session = this.ordinary.compose.row?.id || this.actions.selectedId(), generation = this.composerGeneration, revision = this.draftRevisions.get(session) || 0;
    const isCurrent = () => !this.nativeActive && this.composerGeneration === generation
      && (this.ordinary.compose.row?.id === session || !this.ordinary.compose.row)
      && (this.draftRevisions.get(session) || 0) === revision;
    return {
      isCurrent,
      accepted: () => {
        if ((this.draftRevisions.get(session) || 0) !== revision) return;
        this.drafts.delete(session);
        if (isCurrent()) byId("composeInput").value = "";
      }
    };
  }
  get pending() { return ["enabling", "confirming", "disabling"].includes(this.mode); }
  get nativeActive() { return this.view === "native"; }
  get runtimePanel() { return this.native?.runtimePanel; }
  fitComposer() { if (this.nativeActive) this.native.fitComposer(); }
  open() { return this.nativeActive ? this.native.open() : this.ordinary.open(); }
  close() { return this.nativeActive ? this.native.close?.() : this.ordinary.close(); }
  paintSoon() { queueMicrotask(() => this.paint()); }
  paint() {
    const row = this.actions.selectedRow(), unavailable = this.native?.sessionReadFailure(this.actions.selectedId());
    const reader = row || (unavailable ? { nativeThreadId: unavailable.id } : this.actions.selectedId() ? { agent: "unknown" } : null);
    const wanted = usesNativeControls(this.enabled ? "on" : this.mode, this.writing, reader, this.intent);
    if (wanted && !this.native && !this.installing) this.ensureNative().catch(error => {
      this.mode = "off"; this.actions.toast(error.message); this.paint();
    });
    if (this.native && wanted !== this.nativeActive) {
      this.composerGeneration++;
      if (wanted) {
        if (this.lastOrdinarySession) this.drafts.set(this.lastOrdinarySession, byId("composeInput").value);
        this.presentation.show(); this.view = "native"; this.native.active = true;
        byId("composeInput").value = ""; this.native.resumeEvents();
      } else {
        this.native.deactivate(); this.view = "ordinary"; this.presentation.hide();
        byId("composeInput").value = this.drafts.get(this.actions.selectedId()) || "";
      }
      dispatchEvent(new Event("resize"));
    }
    if (this.nativeActive) this.native.paint();
    else {
      this.lastOrdinarySession = this.actions.selectedId(); this.ordinary.paint();
      if (this.pending && isCodexSession(row)) byId("sendBtn").disabled = true;
    }
    this.button.hidden = !this.writing;
    this.button.dataset.nativeEnabled = String(this.enabled);
    if (!this.writing && this.menu.matches(":popover-open")) this.menu.hidePopover();
    this.button.disabled = this.pending;
    this.paintReceipts();
    const projectUiKey = String(this.projectActions);
    if (this.projectUiKey !== projectUiKey) { this.projectUiKey = projectUiKey; this.actions.renderTree?.(); }
    this.paintMenuStatus();
  }
  buttonTitle() {
    return this.mode === "confirming" ? "Checking Codex shutdown…" : this.mode === "disabling" ? "Closing Codex native…" : this.pending ? "Connecting to Codex…" : this.status?.statusError ? this.status.statusError
      : this.enabled ? "Codex native enabled" : this.status?.serverListening ? "Connect to the running Codex server"
        : this.status?.serverListening === false ? "Server is not running; click to start and enable" : "Check Codex server status";
  }
  /** The open menu's server status; `renderNativeServerStatus` writes only what changed. */
  paintMenuStatus() {
    if (this.menu.matches(":popover-open")) renderNativeServerStatus(this.menu,
      { enabled: this.enabled, status: this.nativeActive ? { ...this.status, connection: this.native.state.connection } : this.status, pending: this.pending, closing: this.mode === "disabling", confirming: this.mode === "confirming", activationFailed: this.activationFailed, receiptUsage: this.receiptUsage });
  }
  /** The receipt store's notice (#s771), while native mode is on: a mark on the Write row's native
   *  control, whose title says it, and the notice itself above native mode's compose field, where
   *  native writes are made. Each is written only when what it says changes (#s753), and the
   *  composer is measured again when the notice comes or goes, as it changes the composer's height.
   *  Held sideways a folded composer keeps it as one line, its title alone, wherever it folds (a
   *  wide phone's too); below the wide phone's column that line is all that warns, since the list
   *  (and with it the mark and the menu) is a drawer shut while the reader writes. In input-only
   *  mode and while the keyboard squeezes the composer it hides, the folded composer having shown
   *  it a moment before. */
  paintReceipts() {
    const notice = this.enabled ? receiptNotice(this.receiptUsage) : null;
    const key = notice ? JSON.stringify(notice) : "";
    const buttonTitle = this.buttonTitle(), title = notice ? `${notice.title}. ${buttonTitle}` : buttonTitle;
    if (this.button.title !== title) this.button.title = title;
    if (notice) { if (this.button.dataset.receiptNotice !== notice.kind) this.button.dataset.receiptNotice = notice.kind; }
    else if ("receiptNotice" in this.button.dataset) delete this.button.dataset.receiptNotice;
    const body = this.native?.composeBody;
    if (!body) return;
    const node = this.receiptNode;
    if (node?.dataset.notice === key && node.parentNode === body) return;
    if (!notice && !node) return;
    if (!notice) { node.remove(); this.receiptNode = null; }
    else {
      const next = receiptNoticeNode(document, notice);
      next.id = "nativeReceiptNotice"; next.dataset.notice = key; next.setAttribute("role", "status");
      if (node?.parentNode) node.replaceWith(next);
      else body.insertBefore(next, this.native.error?.parentNode === body ? this.native.error.nextSibling : body.firstChild);
      this.receiptNode = next;
    }
    this.native.fitComposer?.();
  }
  /** Keep what the server last said of the receipt store. A status read that fails says nothing of
   *  the store, so it is shown as a reading that could not be made, keeping a warning already shown. */
  noteReceipts(status, error = null) {
    if (error) this.receiptUsage = { ok: false, error: `Agent Monitor did not answer: ${error.message}`, shouldWarn: this.receiptUsage?.shouldWarn === true };
    else if (status && typeof status === "object" && "receiptUsage" in status) this.receiptUsage = status.receiptUsage;
  }
  /** Ask the server again every minute while native mode is on. A poll repaints the receipt notice
   *  and the open menu alone, each writing only what changed, and its answer is dropped if native
   *  mode was turned off, or off and on, while it was out: the activation's reading is newer. */
  watchReceipts() {
    if (this.receiptTimer) { clearTimeout(this.receiptTimer); this.receiptTimer = null; }
    if (!this.enabled) return;
    this.receiptTimer = setTimeout(async () => {
      this.receiptTimer = null;
      const activation = this.activation;
      if (!this.enabled) return;
      if (!this.pending) {
        let status = null, failure = null;
        try { status = await readNativeStatus(backend().fetch); } catch (error) { failure = error; }
        if (activation !== this.activation) return;
        if (!this.pending && this.enabled) { this.noteReceipts(status, failure); this.paintReceipts(); this.paintMenuStatus(); }
      }
      this.watchReceipts();
    }, RECEIPT_POLL_MS);
  }
  async checkStatus() {
    this.checking = true;
    try {
      const status = await readNativeStatus(backend().fetch);
      this.status = status; this.activationFailed = false; this.noteReceipts(status);
    } catch (error) {
      this.status = { statusError: `Cannot check Codex server status: ${error.message}`, cause: error };
      if (this.enabled) this.noteReceipts(null, error);
    }
    finally { this.checking = false; this.paint(); }
  }
  async openMenu() {
    if (!this.writing || this.pending) return;
    await this.checkStatus();
    this.showMenu();
  }
  showMenu() {
    const action = renderNativeMenu(this.menu, { enabled: this.enabled, status: this.status, pending: this.pending, receiptUsage: this.receiptUsage },
      () => this.enabled ? this.disable() : this.status?.statusError ? this.openMenu() : this.enable());
    this.appendConnectionHelp();
    this.menu.showPopover();
    this.positionMenu();
    action.focus();
  }
  appendConnectionHelp() {
    if (this.nativeActive && this.native && !this.menu.querySelector("#nativeConnectionHelp")) {
      const help = document.createElement("button"); help.type = "button"; help.id = "nativeConnectionHelp";
      help.textContent = "Session connection help";
      help.onclick = () => { this.menu.hidePopover(); this.native.showConnectionHelp(); };
      this.menu.append(help);
    }
  }
  positionMenu() { positionNativeMenu(this.menu, this.button); }
  appendDesktopHelp(parent) { appendDesktopHelp(parent, this.status?.desktopHelp, message => this.actions.toast(message), { document, navigator }); }
  async enable() {
    if (!this.writing || this.pending) return;
    this.mode = "enabling"; this.activationFailed = false; this.paint();
    try {
      const { GatewayApi } = await import(backend().url("/codex-workspace/api.js"));
      const result = await new GatewayApi(backend().fetch).action("start", { writeMode: true, startIfMissing: true });
      await this.actions.nativeStyles?.();
      await this.adopt(result);
      if (this.menu.matches(":popover-open")) this.appendConnectionHelp();
    } catch (error) { this.activationFailed = true; this.actions.toast(error.message); }
    finally { if (this.mode === "enabling") this.mode = "off"; this.paint(); }
  }
  async adopt(status) {
    this.status = status; this.mode = "on";
    // The activation's reply carries the store's first reading, made as native mode came on.
    this.activation = (this.activation ?? 0) + 1; this.noteReceipts(status); this.watchReceipts();
    this.actions.nativeEnabled?.();
    await this.ensureNative();
    // Activation is ready before the full history inventory finishes scanning.
    this.paint(); this.actions.refreshIndex();
  }
  async disable() {
    if (this.pending || !this.enabled) return false;
    const returnFocus = page.active()?.id === "writeSwitch" ? page.byId("writeSwitch") : this.button;
    let paused = false;
    this.mode = "confirming";
    this.paint();
    try {
      // Refresh ownership: a previously external endpoint may now be Monitor-owned.
      this.status = await readNativeStatus(backend().fetch);
      const owned = ownsNativeServer(this.status);
      if (owned || this.status.activeWork || this.status.activeTurns?.length) {
        if (this.menu.matches(":popover-open")) this.menu.hidePopover();
        if (!await confirmNativeShutdown(document, returnFocus, { owned, activeTurns: this.status.activeTurns || [] })) return false;
      }
      this.mode = "disabling"; this.actions.pauseIndex?.(); paused = true;
      if (this.native) { this.native.closing = true; this.native.suspendEvents(); }
      this.paint();
      const { GatewayApi } = await import(backend().url("/codex-workspace/api.js"));
      this.status = await new GatewayApi(backend().fetch).request("stop", {});
      this.finishDisable();
      if (this.status.shutdownWarnings?.length) this.actions.toast(this.status.shutdownWarnings[0]);
      return true;
    } catch (error) { this.actions.toast(error.message); return false; }
    finally {
      if (this.mode === "disabling" || this.mode === "confirming") this.mode = "on";
      if (paused && this.native) { this.native.closing = false; if (this.enabled) this.native.resumeEvents(); }
      this.paint(); if (paused) this.actions.resumeIndex?.();
      if (returnFocus?.isConnected && !returnFocus.hidden) returnFocus.focus();
    }
  }
  finishDisable() {
    this.mode = "off"; this.intent = "none";
    this.activation = (this.activation ?? 0) + 1; this.receiptUsage = null; this.watchReceipts();
    if (this.menu.matches(":popover-open")) this.menu.hidePopover();
    this.paint(); this.actions.nativeDisabled?.(); this.actions.refreshIndex();
  }
  async ensureNative() {
    if (this.native) return this.native;
    if (this.installing) return this.installing;
    this.installing = (async () => {
      const { MonitorControls } = await import(backend().url("/codex-workspace/monitor-controls.js"));
      const presentation = new NativePresentation(this.ordinary.compose);
      if (this.actions.selectedId()) this.drafts.set(this.actions.selectedId(), byId("composeInput").value);
      this.presentation = presentation;
      markShared(true);
      this.native = new MonitorControls({ ...this.actions, backend: backend(), nativeManaged: true,
        nativeDisabled: () => { if (this.mode !== "disabling") this.finishDisable(); },
        nativeNewClosed: () => { this.intent = "none"; this.paint(); } });
      presentation.capture(); presentation.show(); this.view = "native"; this.composerGeneration++;
      this.paint();
      return this.native;
    })().finally(() => { this.installing = null; });
    return this.installing;
  }
  async newSession(project = null) {
    if (!this.enabled || !this.writing || this.pending || this.intent === "create") return;
    this.intent = "create";
    try {
      const native = await this.ensureNative(); this.paint();
      const deadline = Date.now() + 30_000;
      while (!native.models.length || native.state.connection !== "connected" || native.catalogEpoch !== native.observedEpoch) {
        if (!this.enabled || !this.writing) { this.intent = "none"; this.paint(); return; }
        if (Date.now() >= deadline) throw new Error("The Codex model catalog did not become ready. Reconnect native mode.");
        // Recovery also resumes the old session; opening this dialog only needs its catalog.
        native.recovery.recover();
        await new Promise(resolve => setTimeout(resolve, 150));
      }
      if (project === "add") native.newProject();
      else native.newSession(project);
    }
    catch (error) { this.intent = "none"; this.paint(); this.actions.toast(error.message); }
  }
  async loadSessions() {
    if (this.enabled && this.writing && this.native) return this.native.loadSessions();
    const response = await backend().fetch("/api/sessions", { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return response.json();
  }
  groupSessions(groups, build) { return this.enabled && this.writing && this.native ? this.native.groupSessions(groups, build) : build(groups); }
  get projectActions() { return this.enabled && this.writing && !this.pending; }
  projectTree(visible, all) { return this.projectActions && this.native ? this.native.projectTree(visible, all) : visible; }
  observeRecords(session, records) { this.native?.observeRecords(session, records); }
  sessionIdForThread(id) { return this.native?.sessionIdForThread(id); }
  isEmptySession(session) { return this.nativeActive && this.native.isEmptySession(session); }
  sessionReadFailure(session) { return this.nativeActive ? this.native.sessionReadFailure(session) : null; }
}
