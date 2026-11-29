import assert from "node:assert/strict";
import { test } from "node:test";
import { answerRate, turnReading } from "../src/codex-ui/shared/time.js";
import { freshCursor, pullQuery } from "../src/codex-ui/shared/record-stream.js";
import { RecordStore } from "../src/codex-ui/record-store.js";
import { VirtualWindow } from "../src/codex-ui/shared/virtual-window.js";
import { readFileSync } from "node:fs";

// Exercise the actual refresh functions with a tiny DOM that counts writes to mounted nodes.
class ReadingNode {
  constructor(tag = "span", cls = "", text = "", title = "") {
    this.tagName = tag.toUpperCase(); this.className = cls; this._text = text; this._title = title;
    this.dataset = {}; this.children = []; this.parentElement = null; this.mounted = false; this.writes = 0;
  }
  get connected() { return this.mounted || !!this.parentElement?.connected; }
  write() { if (this.connected) this.writes++; }
  get textContent() { return this._text; }
  set textContent(value) { this.write(); this._text = value; }
  get title() { return this._title; }
  set title(value) { this.write(); this._title = value; }
  get nextElementSibling() { const siblings = this.parentElement?.children || []; return siblings[siblings.indexOf(this) + 1] || null; }
  appendChild(node) { this.write(); node.parentElement = this; this.children.push(node); }
  insertBefore(node, before) {
    this.write(); node.parentElement = this; this.children.splice(this.children.indexOf(before), 0, node);
  }
  after(node) {
    const parent = this.parentElement; parent.write();
    if (node.parentElement) node.parentElement.children.splice(node.parentElement.children.indexOf(node), 1);
    node.parentElement = parent; parent.children.splice(parent.children.indexOf(this) + 1, 0, node);
  }
  replaceWith(node) {
    const parent = this.parentElement; parent.write(); parent.children[parent.children.indexOf(this)] = node;
    node.parentElement = parent; this.parentElement = null;
  }
  remove() { const parent = this.parentElement; parent.write(); parent.children.splice(parent.children.indexOf(this), 1); this.parentElement = null; }
  querySelector(selector) {
    if (selector === ":scope > [data-turn-reading]") return this.children.find(n => "turnReading" in n.dataset) || null;
    if (selector === ":scope > .ts:not([data-turn-reading])") return this.children.find(n => n.className === "ts" && !("turnReading" in n.dataset)) || null;
    if (selector === ":scope > .rawbtn, :scope > .alink") return this.children.find(n => n.className.split(" ").some(c => c === "rawbtn" || c === "alink")) || null;
    if (selector === ".fold-h") return this.children.find(n => n.className === "fold-h") || null;
    if (selector === ".pturn-meta") return this.children.find(n => n.className === "pturn-h")?.children.find(n => n.className === "pturn-meta") || null;
    throw new Error(`unexpected selector ${selector}`);
  }
}

function readingNode(text = "worked 12s · 32 tok/s", title = "details", cls = "ts") {
  const node = new ReadingNode("span", cls, text, title); node.dataset.turnReading = ""; return node;
}

function sourceFunction(url, start, end, bindings) {
  const source = readFileSync(new URL(url, import.meta.url), "utf8");
  const a = source.indexOf(start), b = source.indexOf(end, a);
  assert.ok(a >= 0 && b > a, `could not find ${start}`);
  return new Function(...Object.keys(bindings), `${source.slice(a, b)}; return ${start.split("(")[0].split(" ").at(-1)};`)(...Object.values(bindings));
}

test("app open-turn refresh does no mounted DOM writes for an unchanged or absent reading", () => {
  const card = new ReadingNode("div"); card.mounted = true;
  card.dataset = {blockIndex: "0", turn: "1", recordKind: "user", recordId: "u"};
  const label = readingNode("worked 12s · 32 tok/s", "details", "turn-time"); card.appendChild(label); card.writes = 0;
  const record = {kind: "user", id: "u", turn: 1, dur: 12, ans: {}};
  let reading = {text: label.textContent, title: label.title};
  const refresh = sourceFunction("../src/codex-ui/session-view.js", "function refreshOpenTurnReadings(", "/** #s277", {
    viewport: {window: {querySelectorAll: () => [card]}}, recordStore: {cursor: {committed: 0}},
    turnReading: () => reading, viewRoot: {root: () => ({createElement: () => new ReadingNode()})},
  });
  refresh([record]);
  assert.equal(label.writes + card.writes, 0);
  assert.equal(card.children[0], label);
  reading = {text: label.textContent, title: "updated tooltip"}; refresh([record]);
  assert.equal(label.writes, 1, "changing only the tooltip leaves the text untouched");
  label.className = "wrong"; refresh([record]);
  assert.equal(label.className, "turn-time", "a malformed reading regains its expected class");
  reading = null; refresh([record]);
  assert.equal(card.children.length, 0);
  card.writes = 0; refresh([record]);
  assert.equal(card.writes, 0, "absent to absent does not touch the card");
});

test("classic open-turn refresh preserves readings and matches initial control order", () => {
  for (const [kind, controls] of [["user", ["rawbtn on", "alink"]], ["user", ["alink"]], ["command", ["alink"]], ["peer", []]]) {
    const card = new ReadingNode("div"); card.mounted = true;
    card.dataset = {idx: "0", kind, turn: "1"}; card.id = "u";
    const host = kind === "user" ? card : new ReadingNode("div", kind === "peer" ? "pturn-meta" : "fold-h");
    if (kind === "peer") {
      const header = new ReadingNode("div", "pturn-h"); card.appendChild(header); header.appendChild(host);
      card.appendChild(new ReadingNode("a", "alink"));
    } else if (host !== card) card.appendChild(host);
    const ts = new ReadingNode("span", "ts", "Oct 30");
    const actions = controls.map(cls => new ReadingNode(cls === "alink" ? "a" : "button", cls));
    host.appendChild(ts); actions.forEach(action => host.appendChild(action)); host.writes = 0;
    const record = {kind, id: "u", turn: 1, dur: 12, ans: {}};
    let present = true, title = "details";
    const refresh = sourceFunction("../../claude-replay-html/src/html/export.js", "function refreshOpenAnswers(", "  // ── type / tool filter", {
      matEls: () => [card], records: [record], isTurnKind: () => true,
      turnDur: () => present ? readingNode("worked 12s · 32 tok/s", title) : null,
    });
    refresh(0);
    const label = host.children[1];
    assert.deepEqual(host.children, [ts, label, ...actions], `${kind} insertion order`);
    host.writes = 0; refresh(0);
    assert.equal(host.writes + label.writes, 0, `${kind} equal reading is untouched`);
    assert.equal(host.children[1], label);
    title = "changed"; refresh(0);
    assert.equal(host.children[1].title, "changed");
    present = false; refresh(0); host.writes = 0; refresh(0);
    assert.equal(host.writes, 0, `${kind} absent to absent is untouched`);
    ts.remove(); present = true; refresh(0);
    const reading = host.children[0];
    assert.equal(reading.title, "changed");
    assert.deepEqual(host.children, [reading, ...actions], `${kind} without timestamp precedes the controls`);
    host.writes = 0; refresh(0);
    assert.equal(host.writes + reading.writes, 0, `${kind} reading-only state is untouched`);
    present = false; refresh(0);
    assert.deepEqual(host.children, actions, `${kind} reading-only state can be removed`);
  }
});

test("turn readings cover duration, speed, tooltip, and missing values", () => {
  const answer = { tok: 1472, ms: 46000, n: 2, model: "gpt-example" };
  assert.equal(answerRate(answer), "32 tok/s");
  const both = turnReading(46, answer);
  assert.equal(both.text, "worked 46s · 32 tok/s");
  assert.match(both.title, /1,472 output tokens in 46\.0 s of generation \(2 answers, gpt-example; includes first-token wait, excludes tool time between answers\)/);
  assert.equal(turnReading(null, answer).text, "32 tok/s");
  assert.equal(turnReading(46, null).text, "worked 46s");
  assert.equal(turnReading(null, {tok: 0, ms: 1}), null);
  assert.equal(turnReading(null, {tok: 1, ms: 0}), null);
  assert.equal(answerRate({tok: 1, ms: 10000}), "<1 tok/s");
  assert.match(turnReading(null, {...answer, n: 1}).title, /1 answer,/);
});

test("positive short intervals never appear as zero seconds", () => {
  for (const [ms, duration] of [[1, "<0.1"], [49, "<0.1"], [50, "0.1"], [100, "0.1"]]) {
    assert.ok(turnReading(null, {tok: 1, ms, n: 1, model: "m"}).title.includes(`in ${duration} s of generation`));
  }
});

test("the independent metadata generation round trips and refreshes only provisional openers", () => {
  assert.equal(pullQuery("s", freshCursor()), "session=s&cursor=0.0.0.0");
  assert.equal(pullQuery("s", freshCursor(), 3), "session=s&cursor=0.0.0.0&meta=3");
  const maxRevision = JSON.parse('{"meta_gen":9007199254740991}').meta_gen;
  assert.equal(maxRevision, Number.MAX_SAFE_INTEGER);
  assert.equal(pullQuery("s", freshCursor(), maxRevision), "session=s&cursor=0.0.0.0&meta=9007199254740991");
  assert.equal(pullQuery("s", freshCursor(), maxRevision + 1), "session=s&cursor=0.0.0.0");
  const updates = [];
  const store = new RecordStore({update: update => updates.push(update)});
  store.apply({epoch:1, committed_from:0, committed:[{kind:"user",turn:1,ans:{tok:1}}],
    provisional_gen:1, provisional_from:0, provisional:[{kind:"user",turn:2,ans:{tok:2}}, {kind:"peer",turn:3}],
    meta_gen:maxRevision, meta:{open_turn_ans:[{turn:1,tok:40,ms:1000,n:1,model:"m"}]}});
  assert.equal(store.metaGen, maxRevision);
  assert.equal(store.records[0].ans.tok, 1);
  assert.equal(store.records[1].ans.tok, 40);
  assert.equal(store.records[2].ans, undefined);
  store.apply({epoch:1, committed_from:1, committed:[], provisional_gen:1, provisional_from:2, provisional:[],
    meta_gen:4, meta:{open_turn_ans:[{turn:2,tok:90,ms:3000,n:1,model:"m"}]}});
  assert.equal(store.records[1].ans, undefined, "a missing open reading clears a stale initial reading");
  assert.equal(store.records[2].ans.tok, 90);
  assert.equal(store.records[0].ans.tok, 1, "committed readings stay frozen");
  assert.equal(updates.length, 2);
  store.recover(); assert.equal(store.metaGen, null);
});

test("queue dequeue replaces the provisional queue with the command and retains the override on remount", async () => {
  const { Projection } = await import("../src/codex-ui/view-model.js");
  const store = new RecordStore({});
  const user = { kind: "user", id: "u", turn: 1, body: [], dur: 46 };
  const queue = { kind: "queue", id: "q", body: [] };
  const command = { kind: "command", id: "c", turn: 2, head: { name: "review" }, body: [], dur: 30 };
  const reading = { turn: 1, tok: 64, ms: 2000, n: 1, model: "m" };
  store.apply({ epoch: 1, committed_from: 0, committed: [], provisional_gen: 1,
    provisional_from: 0, provisional: [user, queue, command], meta_gen: 1, meta: {open_turn_ans: [reading]} });
  const projection = new Projection();
  projection.rebuild(store.records);
  store.apply({ epoch: 1, committed_from: 0, committed: [user], provisional_gen: 2,
    provisional_from: 0, provisional: [{...command}], meta_gen: 2, meta: {open_turn_ans: [reading]} });
  assert.deepEqual(store.records.map(record => record.kind), ["user", "command"]);
  projection.rebuild(store.records, 0);
  const commandUnit = projection.units.find(unit => unit.view?.source?.kind === "command");
  assert.equal(commandUnit.view.source.ans.tok, 64);
  store.apply({ epoch: 1, committed_from: 1, committed: [], provisional_gen: 2,
    provisional_from: 1, provisional: [], meta_gen: 3, meta: {open_turn_ans: [{...reading, tok: 80}]} });
  assert.equal(commandUnit.view.source.ans.tok, 80, "a kept projection uses the updated source on remount");
  assert.equal(turnReading(commandUnit.view.source.dur, commandUnit.view.source.ans).text, "worked 30s · 40 tok/s");
});

test("queued records transactions pass their completion callback after replacement", () => {
  const viewport = Object.create(VirtualWindow.prototype);
  Object.defineProperty(viewport, "count", { get: () => records.length });
  viewport.tailSnapshot = () => null;
  let transaction;
  viewport.transact = (_cause, options) => { transaction = options; return false; };
  let records = ["user", "queue", "command"], mounted = [...records], refreshed = false;
  viewport.recordsChanged(() => { records = ["user", "command"]; return 1; }, () => {
    assert.deepEqual(mounted, records);
    refreshed = true;
  });
  assert.equal(refreshed, false, "a queued transaction must not refresh the stale queue card");
  transaction.mutate();
  assert.equal(refreshed, false);
  mounted = [...records];
  transaction.after();
  assert.equal(refreshed, true);
});
