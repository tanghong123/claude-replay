import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";
import { appendDesktopHelp, renderNativeMenu, renderNativeServerStatus, nativeServerPresentation, positionNativeMenu, readNativeStatus, receiptNotice, receiptNoticeNode } from "../src/codex-ui/native-menu.js";

const source = await readFile(new URL("../src/codex-ui/native-mode.js", import.meta.url), "utf8");
// #s429: the modules reach the page through view-root.js, whose import is stripped below; the real
// module runs in the same context, over this context's own document.
const viewRootSource = await readFile(new URL("../src/codex-ui/view-root.js", import.meta.url), "utf8");
const VIEW_ROOT = `const { viewRoot, page } = (() => { ${viewRootSource.replace(/^export /gm, "")}\n  return { viewRoot, page };\n})();\n`;
const available = { ok: true, serverListening: true, runtime: "available" };

function fixture(initial, clipboard) {
  let response = initial, starts = 0, stops = 0;
  const node = (tagName = "div") => ({ tagName, hidden: false, disabled: false, title: "", dataset: {}, children: [],
    attributes: {}, setAttribute(key, value) { this.attributes[key] = value; }, getAttribute(key) { return this.attributes[key]; }, matches() { return false; }, focus() {}, showPopover() {},
    querySelector(selector) { return this.children.find(child => `#${child.id}` === selector); },
    replaceChildren(...children) { this.children = children; }, append(...children) { this.children.push(...children); } });
  const nodes = new Map();
  const document = { createElement: node, getElementById: id => { if (!nodes.has(id)) nodes.set(id, node()); return nodes.get(id); } };
  const calls = [], toasts = [], timers = [];
  const context = { appendDesktopHelp, renderNativeMenu, renderNativeServerStatus, positionNativeMenu, readNativeStatus, receiptNotice, receiptNoticeNode, document, navigator: { clipboard },
    // #s771: native mode's receipt poll; a case runs a timer by hand.
    setTimeout: (fn, ms) => { timers.push({ fn, ms, cleared: false }); return timers.length; },
    clearTimeout: id => { if (timers[id - 1]) timers[id - 1].cleared = true; },
    usesNativeControls: () => false, isCodexSession: () => false, fetch: async (path, options) => { calls.push({ path, options }); return response; },
    // #s416: the page reaches its server through the backend handle; here it is this context's fetch.
    backend: () => ({ fetch: (path, init) => context.fetch(path, init), url: path => path }) };
  const NativeMode = vm.runInNewContext(VIEW_ROOT + source.replace(/^import .*\n/gm, "").replace("export class NativeModeControls", "class NativeModeControls") + "\nNativeModeControls", context);
  const controller = Object.assign(Object.create(NativeMode.prototype), { mode: "off", view: "ordinary", ordinary: { paint() {} },
    actions: { write: { on: () => true, confirm: async () => null }, selectedId: () => null, selectedRow: () => null, toast(message) { toasts.push(message); } },
    choice: node(), button: node(), newButton: node(), menu: Object.assign(node(), { ownerDocument: document }), appendDesktopHelp() {}, positionMenu() {},
    enable() { starts++; }, disable() { stops++; } });
  return { controller, calls, toasts, timers, document, node, get starts() { return starts; }, get stops() { return stops; }, respond(value) { response = value; } };
}

for (const clipboardAllowed of [true, false]) test(`shared App help renders and copies only the setup prompt (clipboard allowed: ${clipboardAllowed})`, async () => {
  const copied = [];
  const f = fixture(null, { async writeText(text) {
    if (!clipboardAllowed) throw new Error("Clipboard unavailable over HTTP");
    copied.push(text);
  } });
  const help = {
    title: "Share this server with Codex App",
    description: "Continue the same live session on desktop and mobile.",
    steps: ["Save your work before reopening the App.", "Reconnect here."],
    prompt: "Connect Codex App to ws://127.0.0.1:4500; discover its path and CODEX_HOME.",
    endpoint: "ws://127.0.0.1:4500",
    codexHome: "/Users/private-user/.codex",
    command: "env CODEX_HOME='/Users/private-user/.codex' '/custom/Private App'",
  };
  f.controller.status = { desktopHelp: help };
  delete f.controller.appendDesktopHelp;
  f.controller.appendDesktopHelp(f.controller.menu);
  const details = f.controller.menu.children[0];
  assert.deepEqual(details.children.map(child => [child.tagName, child.textContent]), [
    ["summary", help.title], ["p", help.description], ["pre", help.prompt],
    ["button", "Copy setup prompt"], ...help.steps.map(step => ["p", step]),
  ]);
  await details.children.find(child => child.tagName === "button").onclick();
  assert.deepEqual(copied, clipboardAllowed ? [help.prompt] : []);
  assert.deepEqual(f.toasts, [clipboardAllowed ? "Setup prompt copied" : "Select and copy the displayed prompt"]);
  assert.equal(f.calls.length, 0, "Reading and copying help do not contact or activate Codex.");
  assert.equal(f.starts, 0);
});

test("server status distinguishes process availability, client connection and proven launch ownership", () => {
  const status = { ...available, transport: "unix", connection: "connected" };
  const existing = nativeServerPresentation({ enabled: true, status });
  assert.equal(existing.label, "Running"); assert.match(existing.detail, /Using an existing server.*Monitor is connected/);
  assert.equal(existing.transport, "Private Unix socket");
  const owned = { ...status, homeProvenance: "monitor-started", ownedServerPid: 123 };
  assert.match(nativeServerPresentation({ enabled: true, status: owned }).detail, /Started by this Monitor/);
  assert.doesNotMatch(nativeServerPresentation({ enabled: true, status: { ...owned, ownedServerPid: null } }).detail, /Started by/);
  assert.doesNotMatch(nativeServerPresentation({ enabled: true, status: { ...owned, ownedServerPid: "123" } }).detail, /Started by/);
  const off = nativeServerPresentation({ enabled: false, status: owned });
  assert.equal(off.label, "Running"); assert.match(off.detail, /Native mode is off/); assert.match(off.note, /stops this server/);
  const lost = nativeServerPresentation({ enabled: true, status: { ...status, serverListening: false } });
  assert.equal(lost.label, "Not running"); assert.match(lost.detail, /lost its server connection/);
  assert.equal(nativeServerPresentation({ enabled: true, status: { ...status, statusError: "HTTP 503" } }).label, "Status unavailable");
  assert.equal(nativeServerPresentation({ enabled: false, status, activationFailed: true }).label, "Connection failed");
});

test("pending activation is visible without claiming that the server is running", async () => {
  for (const listening of [false, true]) {
    const status = { ok: true, runtime: listening ? "available" : "stopped", serverListening: listening };
    const f = fixture({ ok: true, json: async () => status });
    await f.controller.openMenu();
    const section = f.controller.menu.querySelector("#nativeServerStatus"), action = f.controller.menu.children[1];
    assert.equal(section.attributes.role, "status");
    await action.onclick();
    assert.equal(section.dataset.state, "pending");
    assert.equal(section.children[0].children[1].textContent, listening ? "Connecting…" : "Starting…");
    renderNativeServerStatus(f.controller.menu, { enabled: false, status, activationFailed: true });
    assert.equal(section.dataset.state, "error");
    assert.equal(f.controller.menu.children[1], action, "Updating server status retains the focused toggle.");
    assert(f.calls.every(call => call.path === "/api/codex/status" && !call.options.method));
  }
});

for (const failure of [
  { ok: false, status: 503 },
  ...[null, [], {}, { ok: true, serverListening: false }].map(value => ({ ok: true, json: async () => value })),
]) test("unknown native status exposes its cause and retries instead of offering Start", async () => {
  const f = fixture(failure);
  await f.controller.openMenu();
  assert.equal(Object.hasOwn(f.controller.status, "serverListening"), false);
  assert.match(f.controller.button.title, /Cannot check Codex server status/);
  assert.match(f.controller.menu.children[2].textContent, /HTTP 503|invalid response envelope/);
  assert.equal(f.controller.menu.children[1].children[0].textContent, "Retry connection status");
  assert.equal(f.starts, 0); assert.equal(f.calls.length, 1);
  f.respond({ ok: true, json: async () => available });
  await f.controller.menu.children[1].onclick();
  assert.equal(f.controller.menu.children[1].attributes["aria-checked"], "false");
  assert.equal(f.starts, 0, "Status recovery never activates Codex automatically.");
  assert(f.calls.every(call => call.path === "/api/codex/status" && !call.options.method));
});

test("a confirmed stopped native server stays clickable while status failure cannot block turning mode off", async () => {
  const f = fixture({ ok: true, json: async () => ({ ok: true, serverListening: false, runtime: "stopped" }) });
  await f.controller.openMenu();
  assert.match(f.controller.button.title, /Server is not running/);
  assert.equal(f.controller.menu.children[1].attributes["aria-checked"], "false");
  f.controller.menu.children[1].onclick(); assert.equal(f.starts, 1);
  f.controller.mode = "on"; f.respond({ ok: false, status: 503 });
  await f.controller.openMenu();
  assert.equal(f.controller.menu.children[1].attributes["aria-checked"], "true");
  f.controller.menu.children[1].onclick(); assert.equal(f.stops, 1);
});

for (const stage of ["headers", "body"]) test(`native discovery bounds stalled ${stage} and permits an explicit retry`, async () => {
  let expire, signal, began = false; const cancelled = [];
  const held = readNativeStatus(async (_path, options) => {
    signal = options.signal; began = true;
    if (stage === "headers") return new Promise(() => {});
    return { ok: true, json: () => new Promise(() => {}) };
  }, { schedule(operation) { expire = operation; return 7; }, cancel(id) { cancelled.push(id); } });
  while (!began) await Promise.resolve(); expire();
  await assert.rejects(held, error => /timed out/.test(error.message) && /deadline/.test(error.cause.message));
  assert.equal(signal.aborted, true); assert.deepEqual(cancelled, [7]);
  assert.deepEqual(await readNativeStatus(async () => ({ ok: true, json: async () => available })), available);
});


test("closing distinguishes owned shutdown from external connection release", () => {
  const external = { ...available, connection: "connected" };
  const managed = { ...external, homeProvenance: "monitor-started", ownedServerPid: 123 };
  assert.match(nativeServerPresentation({ enabled: true, status: external }).note, /externally managed/);
  assert.match(nativeServerPresentation({ enabled: true, status: managed }).note, /stops this server.*Codex apps will disconnect/);
  assert.equal(nativeServerPresentation({ enabled: true, status: managed, pending: true, closing: true }).label, "Closing…");
  const f = fixture(null);
  f.controller.mode = "disabling";
  assert.equal(f.controller.enabled, true, "Keep native controls in place until cleanup finishes");
  assert.equal(f.controller.pending, true, "Repeated toggle clicks must not issue another stop");
  f.controller.paint();
  assert.equal(f.controller.button.disabled, true);
  assert.equal(f.controller.button.title, "Closing Codex native…");
});

test("server readiness updates the existing switch and description before a slow history scan finishes", async () => {
  const f = fixture({ ok: true, json: async () => available });
  await f.controller.openMenu();
  const action = f.controller.menu.querySelector("#nativeEnable");
  f.controller.menu.matches = () => true;
  f.controller.ensureNative = async () => {};
  let scanning = false;
  f.controller.actions.refreshIndex = () => { scanning = true; return new Promise(() => {}); };
  await f.controller.adopt({ ...available, runtime: "activated", connection: "connected" });
  assert.equal(scanning, true);
  assert.equal(action.attributes["aria-checked"], "true"); assert.equal(action.disabled, false);
  assert.match(f.controller.menu.querySelector("#nativeModeDescription").textContent, /Choose Codex models/);
  f.controller.mode = "disabling"; f.controller.paint();
  assert.equal(action.disabled, true); assert.equal(action.attributes["aria-checked"], "true");
  f.controller.mode = "off"; f.controller.paint();
  assert.equal(action.disabled, false); assert.equal(action.attributes["aria-checked"], "false");
  assert.equal(f.controller.menu.querySelector("#nativeEnable"), action);
});

// #s771: what the server last read of the receipt store, as native mode shows it.
const nearlyFull = { ok: true, observedAtMs: 1, ageSeconds: 3, stale: false, actionIdentities: 91000, queueSteerIdentities: 0, limitPerStore: 100000, warningAt: 90000, shouldWarn: true };
const roomy = { ...nearlyFull, actionIdentities: 120, shouldWarn: false };
const activated = usage => ({ ok: true, json: async () => ({ ...available, runtime: "activated", connection: "connected", receiptUsage: usage }) });
/** Native mode's compose body, holding what is put in it in order. */
function composeBody() {
  const body = { children: [], inserts: 0, get firstChild() { return this.children[0] ?? null; } };
  const adopt = child => {
    child.parentNode = body;
    child.remove = () => { body.children.splice(body.children.indexOf(child), 1); child.parentNode = null; };
    child.replaceWith = next => { body.children[body.children.indexOf(child)] = next; child.parentNode = null; adopt(next); };
  };
  body.insertBefore = (child, ref) => { body.inserts++; adopt(child); const at = ref ? body.children.indexOf(ref) : -1; if (at < 0) body.children.push(child); else body.children.splice(at, 0, child); };
  return body;
}
const notices = body => body.children.filter(child => child.id === "nativeReceiptNotice");

test("an enabled native mode warns of a nearly full receipt store on its control and above its compose field", async () => {
  const f = fixture(activated(nearlyFull)), body = composeBody();
  f.controller.mode = "on";
  f.controller.native = { composeBody: body, error: null, sessionReadFailure: () => null };
  await f.controller.checkStatus();
  assert.equal(f.controller.button.dataset.receiptNotice, "full");
  assert.match(f.controller.button.title, /^Receipt store nearly full\. Codex native enabled$/);
  const [notice] = notices(body);
  assert.ok(notice, "the notice sits in the compose body");
  assert.equal(notice.dataset.kind, "full"); assert.equal(notice.attributes.role, "status");
  assert.equal(notice.children[0].textContent, "Receipt store nearly full");
  assert.match(notice.children[1].textContent, /^91,000 of 100,000 write records\. Writes stop when full; see the Write menu\.$/);
  assert.equal(notice.children.length, 2, "the detail is not drawn above the compose field");
  assert.match(notice.title, /whoever runs this Monitor/, "it is the notice's tooltip");
  f.controller.paint(); f.controller.paint();
  assert.equal(body.inserts, 1, "an unchanged notice is not written again");
  assert.equal(notices(body)[0], notice);
  // The status read itself fails: the warning stays, saying it could not be checked now.
  f.respond({ ok: false, status: 503 });
  await f.controller.checkStatus();
  assert.equal(f.controller.button.dataset.receiptNotice, "full", "a failed read never hides the warning");
  const [kept] = notices(body);
  assert.equal(kept.children[0].textContent, "Receipt store nearly full, not checked now");
  assert.match(f.controller.button.title, /^Receipt store nearly full, not checked now\. /, "the control's tooltip still says nearly full");
  assert.match(kept.children[1].textContent, /^The read failed\. Writes stop when full; see the Write menu\.$/);
  assert.match(kept.title, /Agent Monitor did not answer: Native status HTTP 503/);
  for (const part of [kept.children[1].textContent, kept.title]) assert.doesNotMatch(part, /91,000/, "it shows no count it did not just read");
  assert.equal(notices(body).length, 1);
});

test("a receipt store the server could not read is shown as not checked, claiming no room", async () => {
  const f = fixture(activated({ ok: false, observedAtMs: 1, ageSeconds: 1, stale: false, error: "database is locked", shouldWarn: false, lastReadAtMs: null }));
  const body = composeBody();
  f.controller.mode = "on";
  f.controller.native = { composeBody: body, error: null, sessionReadFailure: () => null };
  await f.controller.checkStatus();
  assert.equal(f.controller.button.dataset.receiptNotice, "unread");
  const [notice] = notices(body);
  assert.equal(notice.dataset.kind, "unread");
  assert.match(notice.children[1].textContent, /The read failed; room left is unknown\. See the Write menu\./);
  assert.match(notice.title, /The read failed: database is locked/);
  assert.match(notice.title, /cannot say how much room is left/);
  // The menu says the same, with the detail drawn, while native mode is on, and nothing while it is off.
  renderNativeMenu(f.controller.menu, { enabled: true, status: available, receiptUsage: f.controller.receiptUsage }, () => {});
  const section = f.controller.menu.querySelector("#nativeServerStatus");
  // Right under the heading (#s897), so a short menu held sideways shows it as it opens.
  const line = section.children[1];
  assert.equal(section.children[0].className, "production-server-heading");
  assert.equal(line.className, "production-receipt-notice");
  assert.equal(line.dataset.kind, "unread");
  // Its title, then the detail: a failed read has no facts to give before it, and nothing there
  // points at the menu the reader is in.
  assert.deepEqual(line.children.map(child => child.className || child.tagName.toLowerCase()), ["strong", "production-receipt-detail"]);
  assert.match(line.children[1].textContent, /database is locked.*whoever runs this Monitor/);
  for (const child of line.children) assert.doesNotMatch(child.textContent, /Write menu/);
  // A nearly full reading gives its count there, the detail after it.
  renderNativeMenu(f.controller.menu, { enabled: true, status: available, receiptUsage: nearlyFull }, () => {});
  const counted = f.controller.menu.querySelector("#nativeServerStatus").children[1];
  assert.equal(counted.children[1].textContent, "91,000 of 100,000 write records.");
  assert.equal(counted.children[2].className, "production-receipt-detail");
  renderNativeMenu(f.controller.menu, { enabled: false, status: available, receiptUsage: f.controller.receiptUsage }, () => {});
  assert.ok(!f.controller.menu.querySelector("#nativeServerStatus").children.some(child => child.className === "production-receipt-notice"));
});

test("activation carries the first reading and native mode asks again every minute until it is off", async () => {
  const f = fixture(activated(roomy)), body = composeBody();
  f.controller.ensureNative = async () => {};
  f.controller.actions.refreshIndex = () => {};
  await f.controller.adopt({ ...available, runtime: "activated", connection: "connected", receiptUsage: nearlyFull });
  f.controller.native = { composeBody: body, error: null, sessionReadFailure: () => null }; f.controller.paint();
  assert.equal(f.controller.button.dataset.receiptNotice, "full", "the activation's own reading");
  const waiting = () => f.timers.filter(timer => !timer.cleared && !timer.ran);
  const fire = async () => { const [timer] = waiting(); timer.ran = true; await timer.fn(); };
  assert.deepEqual(waiting().map(timer => timer.ms), [60000], "one poll, a minute out");
  await fire();
  assert.equal("receiptNotice" in f.controller.button.dataset, false, "a reading with room clears the warning");
  assert.equal(notices(body).length, 0);
  assert.equal(f.calls.filter(call => call.path === "/api/codex/status").length, 1, "the poll read the status route once");
  assert.deepEqual(waiting().map(timer => timer.ms), [60000], "and set the next poll");
  f.respond(activated(nearlyFull));
  await fire();
  assert.equal(f.controller.button.dataset.receiptNotice, "full");
  assert.equal(notices(body).length, 1);
  f.controller.finishDisable();
  assert.equal("receiptNotice" in f.controller.button.dataset, false, "off, nothing is said");
  assert.equal(f.controller.receiptUsage, null);
  assert.equal(notices(body).length, 0);
  assert.deepEqual(waiting(), [], "no poll is left waiting");
});

/** Native mode switched on with `usage`, its compose body counting re-measures and repaints. */
async function enabledWith(usage) {
  const f = fixture(activated(usage)), body = composeBody(), counts = { fit: 0, paint: 0 };
  f.controller.ensureNative = async () => {};
  f.controller.actions.refreshIndex = () => {};
  f.controller.native = { composeBody: body, error: null, sessionReadFailure: () => null,
    fitComposer() { counts.fit++; }, paint() { counts.paint++; } };
  await f.controller.adopt({ ...available, runtime: "activated", connection: "connected", receiptUsage: usage });
  const waiting = () => f.timers.filter(timer => !timer.cleared && !timer.ran && timer.ms === 60000);
  const poll = () => { const [timer] = waiting(); timer.ran = true; return timer.fn(); };
  return { f, body, counts, poll };
}

test("a poll that changes nothing writes nothing to the page", async () => {
  const { f, body, counts, poll } = await enabledWith(nearlyFull);
  assert.equal(notices(body).length, 1);
  // The menu is open, as the native control's menu is drawn for it.
  const menu = f.controller.menu;
  menu.matches = selector => selector === ":popover-open";
  renderNativeMenu(menu, { enabled: true, status: f.controller.status, receiptUsage: f.controller.receiptUsage }, () => {});
  f.controller.paint();
  // Count every write to the control, its dataset, the menu's parts and the compose body from here on.
  const writes = [], watch = (target, name) => new Proxy(target, {
    set(object, key, value) { writes.push(`${name}.${String(key)}`); object[key] = value; return true; },
    deleteProperty(object, key) { writes.push(`delete ${name}.${String(key)}`); delete object[key]; return true; },
  });
  const counted = (node, name) => {
    node.setAttribute = (key, value) => { writes.push(`${name}@${key}`); node.attributes[key] = value; };
    node.replaceChildren = (...children) => { writes.push(`${name} children`); node.children = children; };
    node.dataset = watch(node.dataset, `${name}.dataset`);
    return watch(node, name);
  };
  menu.children = menu.children.map(child => counted(child, child.id || child.tagName));
  f.controller.button.dataset = watch(f.controller.button.dataset, "dataset");
  f.controller.button = watch(f.controller.button, "button");
  const inserts = body.inserts;
  counts.fit = 0; counts.paint = 0;
  f.respond(activated({ ...nearlyFull, observedAtMs: 2, ageSeconds: 1 }));
  await poll();
  assert.equal(f.calls.filter(call => call.path === "/api/codex/status").length, 1, "the poll asked");
  assert.deepEqual(writes, [], "and wrote nothing to the control");
  assert.equal(body.inserts, inserts, "nor to the compose body");
  assert.equal(counts.paint, 0, "nor repainted the composer");
  assert.equal(counts.fit, 0, "nor measured it again");
  f.respond(activated(roomy));
  await poll();
  assert.ok(writes.includes("delete dataset.receiptNotice"), "a reading that changes is written");
});

test("the composer is measured again when the notice comes and goes", async () => {
  const { f, body, counts, poll } = await enabledWith(roomy);
  f.controller.paint();
  assert.equal(notices(body).length, 0); assert.equal(counts.fit, 0);
  f.respond(activated(nearlyFull));
  await poll();
  assert.equal(notices(body).length, 1); assert.equal(counts.fit, 1, "the notice came");
  f.respond(activated(roomy));
  await poll();
  assert.equal(notices(body).length, 0); assert.equal(counts.fit, 2, "and went");
});

test("a poll begun before native mode went off and on again is dropped", async () => {
  const { f, poll } = await enabledWith(roomy);
  let release; f.respond(new Promise(resolve => { release = resolve; }));
  const late = poll();
  f.controller.finishDisable();
  const fresh = { ...nearlyFull, actionIdentities: 95000 };
  await f.controller.adopt({ ...available, runtime: "activated", connection: "connected", receiptUsage: fresh });
  release(activated(roomy));
  await late;
  assert.equal(f.controller.receiptUsage.actionIdentities, 95000, "the activation's reading stands");
  assert.equal(f.controller.button.dataset.receiptNotice, "full");
});
