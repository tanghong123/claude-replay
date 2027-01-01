// ⌘K's second group (#s1437, codex-ui/conversations.js): when the server is asked, what is kept of its
// answers, and the group's words. The clock is node's own mock, so no case waits.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ConversationSearch, findPath, scopeLine, headNote, emptyLine, nothingLine, machinesLine, whoSaid, quoted, agoText } from "../src/codex-ui/conversations.js";
import { plainQuery } from "../src/codex-ui/view-model.js";
import { mergedBackend } from "../src/codex-ui/merged-source.js";
import { splitQuery } from "../../claude-replay-html/src/html/shared/search.js";

const found = (sessions = [], more = {}) => ({ t: "find", days: 14, sessions, more: false, read: 3, of: 3, ...more });
const settle = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };

/** A search over a server whose answers the case gives one by one, oldest ask first. */
function rig(t) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const asks = [];
  let changes = 0;
  const search = new ConversationSearch({
    fetch: (path, { signal }) => new Promise((resolve, reject) => {
      asks.push({
        path, signal,
        json: body => resolve({ status: 200, ok: true, json: async () => body }),
        status: status => resolve({ status, ok: status >= 200 && status < 300, json: async () => { throw new SyntaxError("no JSON"); } }),
        cut: () => resolve({ status: 200, ok: true, json: async () => { throw new TypeError("network"); } }),
        fail: () => reject(new TypeError("network")),
      });
    }),
    changed: () => { changes++; },
  });
  return { search, asks, changes: () => changes, tick: async ms => { t.mock.timers.tick(ms); await settle(); } };
}
/** …with the box open and the server known to search. */
async function opened(t) {
  const it = rig(t);
  it.search.open();
  it.asks.shift().json(found([], { read: 0 }));
  await settle();
  return it;
}

test("the box asks as it opens, without words, and says nothing of conversations until the server has answered", async t => {
  const { search, asks, changes } = rig(t);
  assert.equal(asks.length, 0, "a page asks nothing until the box is opened");
  search.open();
  assert.equal(asks[0].path, "/api/find");
  search.type("tide table");
  assert.equal(search.shown, false, "not known to search yet");
  asks[0].json(found());
  await settle();
  assert.equal(search.shown, true);
  assert.equal(changes(), 1);
  assert.equal(headNote(search, 0), "Searching…");
});

test("opened again with what it was left with, the rows stand at once and the same words are asked again (#s1483)", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide table");
  await tick(250);
  asks.shift().json(found([{ id: "a" }, { id: "b" }]));
  await settle();
  const left = search.leave();
  assert.equal(search.answer, null, "closed, nothing is held");
  search.open(left);
  assert.deepEqual([search.shown, search.waiting, search.answer.sessions.length], [true, false, 2], "the rows, and no word of a search");
  assert.deepEqual(asks.map(ask => ask.path), ["/api/find", "/api/find?q=tide%20table"], "asked at once, with no pause for typing");
  asks.shift();
  // Half an answer takes no row away, and is asked for again; the whole one is taken.
  asks.shift().json(found([{ id: "a" }], { read: 1 }));
  await settle();
  assert.equal(search.answer.sessions.length, 2);
  await tick(1000);
  asks.shift().json(found([{ id: "c" }, { id: "a" }, { id: "b" }]));
  await settle();
  assert.equal(search.answer.sessions.length, 3);
  // Other words typed: their half answer shows, as ever.
  search.type("tide");
  await tick(250);
  asks.shift().json(found([{ id: "a" }], { read: 1 }));
  await settle();
  assert.equal(search.answer.sessions.length, 1);
});

test("left while other words' rows stood, half an answer for the words typed last takes their place (#s1483)", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide table");
  await tick(250);
  asks.shift().json(found([{ id: "a" }, { id: "b" }]));
  await settle();
  search.type("ferry");
  search.open(search.leave());
  assert.equal(search.waiting, true, "the rows held answer the words before");
  asks.at(-1).json(found([{ id: "c" }], { read: 1 }));
  await settle();
  assert.deepEqual([search.waiting, search.answer.sessions.map(row => row.id)], [false, ["c"]]);
});

test("left before its answer came, the words are asked when it opens again, and an older server is asked only whether it searches (#s1483)", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide table");
  search.open(search.leave());
  assert.equal(search.waiting, true, "nothing was found yet");
  assert.equal(asks.at(-1).path, "/api/find?q=tide%20table");
  asks.at(-1).fail();
  await settle();
  assert.equal(search.failed, true);
  const bare = search.leave();
  search.open({ ...bare, path: null, words: "" });
  asks.length = 0;
  await tick(5000);
  assert.equal(asks.length, 0, "with no words there is nothing to ask again");
});

test("an empty box says that it searches conversations too, and how far back, once the server has said that it does (#s1476)", async t => {
  const { search, asks } = rig(t);
  assert.equal(scopeLine(search), "", "closed");
  search.open();
  assert.equal(scopeLine(search), "", "not known to search yet");
  asks.shift().json(found());
  await settle();
  const words = "Type two characters or more to also search the conversations of the last 14 days.";
  assert.equal(scopeLine(search), words);
  assert.equal(scopeLine(search, true), "Type two characters or more to also search the conversations of the last 14 days, on all machines.");
  search.compose();
  assert.equal(scopeLine(search), "Waiting for your words…", "an input method holds words: not too few of them");
  search.type("");
  search.type("t");
  assert.equal(scopeLine(search), words, "one character is not enough yet");
  search.type("ti");
  assert.equal(scopeLine(search), "", "the group's own head says it from here");
  search.type("");
  assert.equal(scopeLine(search), words);
  search.days = null;
  assert.equal(scopeLine(search), "Type two characters or more to also search recent conversations.");
  search.close();
  search.open();
  asks.pop().status(404);
  await settle();
  assert.equal(scopeLine(search), "", "a server without the search");
  search.type("ti");
  assert.equal(scopeLine(search), "Only names are searched here, not conversations.");
});

test("the empty box names every machine only where each has answered, and promises nothing once nobody answers (#s1476)", async t => {
  const { search, asks } = rig(t);
  const one = "Type two characters or more to also search the conversations of the last 14 days.";
  search.open();
  asks.shift().json(found([], { machines: [{ key: "a", state: "searched" }, { key: "b", state: "old" }] }));
  await settle();
  assert.equal(scopeLine(search, true), one, "one machine is too old to search");
  search.close();
  search.open();
  asks.pop().json(found([], { machines: [{ key: "a", state: "searched" }, { key: "b", state: "searched" }] }));
  await settle();
  assert.equal(scopeLine(search, true), one.replace(".", ", on all machines."));
  search.close();
  search.open();
  asks.pop().status(504);
  await settle();
  assert.equal(scopeLine(search, true), "", "it searched at the last opening, and gives no answer now");
});

test("while nobody has answered whether conversations are searched, the box says that, never only that no name matches (agent-monitor-app#s482)", async t => {
  const { search, asks, tick } = rig(t);
  search.open();
  search.type("tide");
  assert.equal(scopeLine(search), "", "over names found already, nothing flickers by");
  assert.equal(nothingLine(search), "No name matches. Searching conversations…");
  asks.shift().status(504);
  await settle();
  await tick(250);
  asks.shift().status(504);
  await settle();
  assert.equal(search.served, null, "no answer is not a no");
  assert.equal(scopeLine(search), "The conversations gave no answer, trying again.");
  assert.equal(nothingLine(search), "No name matches. The conversations gave no answer, trying again.");
  await tick(3000);
  asks.shift().json(found());
  await settle();
  assert.equal(search.shown, true);
  assert.equal(scopeLine(search), "");
});

test("words typed before a server without the route has answered are not asked", async t => {
  const { search, asks, tick } = rig(t);
  search.open();
  search.type("tide table");
  asks.shift().status(404);
  await settle();
  await tick(5000);
  assert.equal(asks.length, 0);
  assert.equal(search.shown, false);
});

test("a server without the route leaves the box as it was, and is asked again when the box next opens", async t => {
  const { search, asks, tick } = rig(t);
  search.open();
  asks.shift().status(404);
  await settle();
  search.type("tide table");
  await tick(5000);
  assert.equal(asks.length, 0, "no word is sent to a server that doesn't search");
  assert.equal(search.shown, false);
  search.close(); search.open();
  assert.equal(asks.length, 1, "it may have been upgraded since");
  // A host that answers every path it doesn't know with a page of its own.
  asks.shift().status(200);
  await settle();
  assert.equal(search.served, false);
});

test("a server upgraded since the last opening is asked for words typed before it has said so", async t => {
  const { search, asks, tick } = rig(t);
  search.open();
  asks.shift().status(404);
  await settle();
  search.close(); search.open();
  search.type("tide");
  asks.shift().json(found());
  await settle();
  await tick(250);
  assert.deepEqual(asks.map(ask => ask.path), ["/api/find?q=tide"]);
});

test("while an input method holds words nothing is asked, and the group says it waits for them", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks.shift().json(found([], { read: 1 }));
  await settle();
  search.compose();
  assert.equal(search.waiting, true);
  assert.equal(headNote(search, 0), "Waiting for your words…");
  assert.equal(emptyLine(search), "");
  assert.equal(nothingLine(search), "No name matches. Waiting for your words…");
  await tick(5000);
  assert.equal(asks.length, 0, "not the next ask of sessions still being read either");
  // Dropped: the same words are asked for again.
  search.type("tide"); await tick(250);
  assert.deepEqual(asks.map(ask => ask.path), ["/api/find?q=tide"]);
  assert.equal(search.waiting, false);
  // An answer that comes while words are composed asks nothing after it.
  search.compose();
  asks.shift().json(found([], { read: 1 }));
  await settle(); await tick(5000);
  assert.equal(asks.length, 0);
  search.type("tides"); await tick(250);
  assert.deepEqual(asks.map(ask => ask.path), ["/api/find?q=tides"]);
  search.close();
  assert.equal(search.composing, false);
});

test("words composed within the pause take back the ask that was waiting", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide");
  search.compose();
  await tick(5000);
  assert.equal(asks.length, 0);
  search.now();
  assert.equal(asks.length, 0);
});

test("sessions the list holds no row for are counted, never passed off as not said", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks.shift().json(found([{ id: "s1" }], { missed: 2 }));
  await settle();
  assert.equal(emptyLine(search, false, 1), "1 session that says this isn't in the list.");
  assert.equal(nothingLine(search, false, 2), "No name matches. 2 sessions that say this aren't in the list.");
  assert.equal(headNote(search, 3, 1), "3 sessions, last 14 days, 1 not in the list, 2 not readable");
  assert.equal(headNote(search, 0, 1), "last 14 days, 2 not readable");
});

test("an answer that breaks off is no older server: the group stays and the words are asked for again", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks.shift().cut();
  await settle();
  assert.equal(search.shown, true);
  assert.equal(headNote(search, 0), "no answer, trying again");
  await tick(3000);
  assert.equal(asks.length, 1);
});

// ── over several machines (merged-source.js) ─────────────────────────────────────────────────

/** A search over the merged source of `names`, each machine's asks held apart and answered by the case. */
function several(t, ...names) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const asks = Object.fromEntries(names.map(name => [name, []]));
  const machine = name => ({ machine: name, label: `${name}.tail1.ts.net`, handle: { fetch: (path, { signal }) => new Promise((resolve, reject) => {
    signal.addEventListener("abort", () => reject(new DOMException("gone", "AbortError")));
    asks[name].push({ path, signal, json: body => resolve({ status: 200, ok: true, json: async () => body }), status: status => resolve({ status, ok: false }), cut: () => resolve({ status: 200, ok: true, json: async () => { throw new TypeError("network"); } }), fail: () => reject(new TypeError("network")) });
  }) } });
  const merged = mergedBackend(names.map(machine));
  const search = new ConversationSearch({ fetch: (path, init) => merged.fetch(path, init), changed: () => {} });
  const tick = async ms => { t.mock.timers.tick(ms); for (let i = 0; i < 8; i++) await settle(); };
  const ids = () => search.answer.sessions.map(line => line.id);
  return { asks, search, tick, ids };
}
const line = (id, ts) => ({ id, ts, who: "user", text: "tide", at: 0, len: 4, hits: 1 });
/** …with the box open and every machine known to search. */
async function severalOpened(t, ...names) {
  const it = several(t, ...names);
  it.search.open();
  await it.tick(0);
  for (const name of names) it.asks[name].shift().json(found([], { read: 0, of: 0 }));
  await it.tick(0);
  assert.equal(it.search.served, true);
  return it;
}

test("several machines: each searches its own, and the lines stand together, the newest first", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "b");
  search.type("tide", ["codex"], ["r"]);
  await tick(250);
  assert.deepEqual([asks.a[0].path, asks.b[0].path], Array(2).fill("/api/find?q=tide&agent=codex&project=r"));
  asks.a.shift().json(found([line("s1", 30), line("s2", 10)], { read: 5, of: 5, missed: 1 }));
  asks.b.shift().json(found([line("s1", 20)], { more: true }));
  await tick(0);
  assert.deepEqual(ids(), ["a/s1", "b/s1", "a/s2"], "ids as the list writes them");
  const { days, more, read, of, missed } = search.answer;
  assert.deepEqual({ days, more, read, of, missed }, { days: 14, more: true, read: 8, of: 8, missed: 1 });
  assert.equal(machinesLine(search), "", "every machine was searched");
  await tick(10000);
  assert.deepEqual([asks.a.length, asks.b.length], [0, 0], "nothing is missing, so nothing is asked again");
});

test("several machines: the most lines are a monitor's own number, and days that differ are not said", async t => {
  const { asks, search, tick } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  const many = from => Array.from({ length: 30 }, (_, n) => line(`s${n}`, from + n));
  asks.a.shift().json(found(many(100)));
  asks.b.shift().json(found(many(200), { days: 30 }));
  await tick(0);
  assert.equal(search.answer.sessions.length, 40);
  assert.equal(search.answer.more, true);
  assert.equal(headNote(search, 40), "first 40 sessions, recent sessions");
});

test("a machine upgraded since the box was closed is asked the words it opens again with (#s1483)", async t => {
  const { asks, search, tick, ids } = several(t, "a");
  search.open();
  await tick(0);
  asks.a.shift().status(404);
  await tick(0);
  search.type("tide");
  assert.equal(search.served, false, "too old to search");
  const left = search.leave();
  search.open(left);
  await tick(0);
  asks.a.shift().json(found([], { read: 0, of: 0 }));
  await tick(0);
  assert.equal(asks.a[0]?.path, "/api/find?q=tide");
  asks.a.shift().json(found([line("s1", 30)]));
  await tick(0);
  assert.deepEqual([search.failed, ids()], [false, ["a/s1"]]);
});

test("several machines: a slow one holds nobody up, and its lines join when they come", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "slow");
  search.type("tide");
  await tick(250);
  asks.a.shift().json(found([line("s1", 30)]));
  await tick(599);
  assert.equal(search.answer, null, "the others are given a moment");
  await tick(1);
  assert.deepEqual(ids(), ["a/s1"]);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Still searching: slow");
  const [slow] = asks.slow;
  await tick(1000);
  assert.deepEqual([asks.a.length, asks.slow.length], [0, 1], "asked again, neither machine is: one has answered, one is at it");
  slow.json(found([line("s9", 40)]));
  await tick(0);
  assert.deepEqual(ids(), ["slow/s9", "a/s1"]);
  assert.equal(machinesLine(search), "");
});

test("several machines: one still reading its sessions is asked again, alone", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  asks.a.shift().json(found([line("s1", 30)]));
  asks.b.shift().json(found([], { read: 1, of: 9 }));
  await tick(0);
  assert.equal(headNote(search, 1), "4 of 12 sessions read");
  await tick(1000);
  assert.deepEqual([asks.a.length, asks.b.length], [0, 1]);
  asks.b.shift().fail();
  await tick(0);
  assert.equal(machinesLine(search), "Not searched: b.tail1.ts.net (no answer)", "gone silent half way");
  await tick(1000);
  asks.b.shift().json(found([line("s2", 40)], { read: 9, of: 9 }));
  await tick(0);
  assert.deepEqual(ids(), ["b/s2", "a/s1"]);
  assert.equal(machinesLine(search), "");
});

test("several machines: every opening of the box has them read what is new", async t => {
  const { asks, search, tick } = await severalOpened(t, "a", "b");
  search.close();
  search.open();
  await tick(0);
  assert.deepEqual([asks.a.length, asks.b.length], [1, 1]);
});

test("several machines, all slow: the first answer is waited for, and shown as it comes", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  await tick(1500);
  assert.equal(headNote(search, 0), "Searching…");
  asks.b.shift().json(found([line("s1", 30)]));
  await tick(0);
  assert.deepEqual(ids(), ["b/s1"]);
});

test("several machines: one too old to search is named, and asked again when the box next opens", async t => {
  const { asks, search, tick, ids } = several(t, "a", "attic");
  search.open();
  await tick(0);
  asks.a.shift().json(found([], { read: 0, of: 0 }));
  asks.attic.shift().status(404);
  await tick(0);
  assert.equal(search.served, true, "one that searches is enough");
  search.type("tide");
  await tick(250);
  assert.equal(asks.attic.length, 0, "not asked for the words");
  asks.a.shift().json(found([line("s1", 30)]));
  await tick(0);
  assert.deepEqual(ids(), ["a/s1"]);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Not searched: attic (its agent-monitor is too old)");
  await tick(10000);
  assert.equal(asks.a.length, 0, "and not waited for");
  search.open();
  await tick(0);
  assert.equal(asks.attic.length, 1);
});

test("several machines, none of which can search: the box finds names alone", async t => {
  const { asks, search, tick } = several(t, "a", "b");
  search.open();
  await tick(0);
  asks.a.shift().status(404);
  asks.b.shift().json({ html: "a host's own page" });
  await tick(0);
  assert.equal(search.served, false);
  search.type("tide");
  await tick(5000);
  assert.deepEqual([asks.a.length, asks.b.length, search.shown], [0, 0, false]);
});

test("several machines: one that gives no answer is named and tried again, alone", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  asks.a.shift().json(found([]));
  asks.b.shift().fail();
  await tick(0);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Not searched: b (no answer)");
  assert.equal(emptyLine(search), "No session active in the last 14 days says this.");
  await tick(2999);
  assert.equal(asks.b.length, 0);
  await tick(1);
  assert.deepEqual([asks.a.length, asks.b.length], [0, 1]);
  asks.b.shift().json(found([line("s2", 40)]));
  await tick(0);
  assert.deepEqual(ids(), ["b/s2"]);
  assert.equal(machinesLine(search), "");
});

test("several machines: an answer that breaks off is no answer, and one that then turns out too old is named so", async t => {
  const { asks, search, tick } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  asks.a.shift().json(found([line("s1", 30)]));
  asks.b.shift().cut();
  await tick(0);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Not searched: b (no answer)");
  await tick(3000);
  asks.b.shift().status(404);
  await tick(0);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Not searched: b (its agent-monitor is too old)");
  await tick(10000);
  assert.equal(asks.b.length, 0, "not asked again");
});

test("several machines, none answering: the group says so and tries again; an answer that comes late is kept", async t => {
  const { asks, search, tick, ids } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  asks.b.shift().status(500);
  await tick(4000);
  assert.equal(headNote(search, 0), "no answer, trying again");
  asks.a.shift().json(found([line("s1", 30)]));
  await tick(3000);
  assert.equal(asks.a.length, 0, "its answer came between the two asks");
  assert.equal(asks.b.length, 1);
  await tick(600);
  assert.deepEqual(ids(), ["a/s1"]);
  assert.equal(machinesLine(search, label => label.split(".")[0]), "Not searched: b (no answer)");
});

test("several machines: typing on, or closing the box, stops what every machine is at", async t => {
  const { asks, search, tick } = await severalOpened(t, "a", "b");
  search.type("tide");
  await tick(250);
  const first = [asks.a.shift(), asks.b.shift()];
  search.type("tide t");
  assert.deepEqual(first.map(ask => ask.signal.aborted), [true, true]);
  await tick(250);
  search.close();
  assert.deepEqual([asks.a[0], asks.b[0]].map(ask => ask.signal.aborted), [true, true]);
  await tick(10000);
  assert.deepEqual([asks.a.length, asks.b.length], [1, 1], "a closed box asks nothing");
});

test("the words beside several machines", () => {
  const search = { days: 14, waiting: false, failed: false, answer: found([], { machines: [{ label: "laptop", state: "searched" }, { label: "studio", state: "searching" }, { label: "attic", state: "old" }, { label: "barn", state: "failed" }] }) };
  assert.equal(machinesLine(search), "Still searching: studio. Not searched: attic (its agent-monitor is too old), barn (no answer)");
  assert.equal(emptyLine(search), "Nothing so far.");
  assert.equal(nothingLine(search), "No name matches, and nothing in the conversations so far.");
  assert.equal(machinesLine({ ...search, waiting: true }), "", "the rows held answer other words");
  assert.equal(machinesLine({ ...search, answer: found() }), "", "one server");
});

test("a pause in typing sends one ask, from two characters on", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("t");
  await tick(1000);
  assert.equal(asks.length, 0, "one character is not searched");
  assert.equal(search.shown, false);
  search.type("ti"); await tick(200); search.type("tid"); await tick(200); search.type("tide");
  assert.equal(asks.length, 0, "still typing");
  await tick(249);
  assert.equal(asks.length, 0);
  await tick(1);
  assert.deepEqual(asks.map(ask => ask.path), ["/api/find?q=tide"]);
  search.type("tide");
  await tick(1000);
  assert.equal(asks.length, 1, "the same words are not asked for twice");
  search.type("潮汐"); await tick(250);
  assert.equal(asks.length, 2, "two Chinese characters are");
  search.type("🌊"); await tick(250);
  assert.equal(asks.length, 2, "one emoji is one character, whatever its length");
});

test("the last answer's rows stay until the next answer, and a late one is dropped", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks[0].json(found([{ id: "a" }]));
  await settle();
  assert.equal(search.waiting, false);
  assert.equal(headNote(search, 1), "1 session, last 14 days");
  search.type("tide table");
  assert.equal(search.waiting, true);
  assert.equal(search.answer.words, "tide", "what the rows held answer");
  await tick(250);
  search.type("tide tables"); await tick(250);
  assert.equal(asks[1].signal.aborted, true, "the ask before it is withdrawn");
  asks[1].json(found([{ id: "late" }]));
  await settle();
  assert.equal(search.answer.words, "tide");
  asks[2].json(found([{ id: "b" }, { id: "c" }]));
  await settle();
  assert.deepEqual([search.answer.words, search.waiting, headNote(search, 2)], ["tide tables", false, "2 sessions, last 14 days"]);
});

test("while the server is still reading, it is asked again a second later, until it is done or the box closes", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks[0].json(found([], { read: 62, of: 238 }));
  await settle();
  assert.equal(headNote(search, 0), "62 of 238 sessions read");
  assert.equal(emptyLine(search), "Nothing so far.");
  await tick(999);
  assert.equal(asks.length, 1);
  await tick(1);
  assert.equal(asks[1].path, asks[0].path);
  assert.equal(search.waiting, false, "the rows held still answer these words");
  asks[1].json(found([], { read: 238, of: 238 }));
  await settle();
  assert.equal(headNote(search, 0), "last 14 days");
  assert.equal(emptyLine(search), "No session active in the last 14 days says this.");
  await tick(5000);
  assert.equal(asks.length, 2, "nothing more to read");
  search.type("sail"); await tick(250);
  asks[2].json(found([], { read: 1, of: 3 }));
  await settle();
  search.close();
  await tick(5000);
  assert.equal(asks.length, 3, "a closed box asks nothing");
  assert.equal(search.answer, null);
});

test("an answer that arrives after the box closed changes nothing", async t => {
  const { search, asks, changes, tick } = await opened(t);
  search.type("tide"); await tick(250);
  const before = changes();
  search.close();
  asks[0].json(found([{ id: "a" }]));
  await settle();
  assert.equal(changes(), before);
  assert.equal(search.answer, null);
});

test("no answer is said, and asked for again", async t => {
  const { search, asks, tick } = await opened(t);
  search.type("tide"); await tick(250);
  asks[0].fail();
  await settle();
  assert.equal(headNote(search, 0), "no answer, trying again");
  assert.equal(emptyLine(search), "", "it doesn't say that nobody said this");
  await tick(3000);
  asks[1].status(500);
  await settle();
  await tick(3000);
  asks[2].json(found([{ id: "a" }]));
  await settle();
  assert.equal(headNote(search, 1), "1 session, last 14 days");
});

test("a first ask that gets no answer leaves the server unknown, and the words are asked for all the same", async t => {
  const { search, asks, tick } = rig(t);
  search.open();
  await tick(0);
  asks.shift().fail();
  await settle();
  search.type("tide"); await tick(250);
  assert.equal(search.shown, false);
  asks[0].json(found([{ id: "a" }]));
  await settle();
  assert.equal(search.shown, true);
});

test("Return before the pause is over asks at once, and once", async t => {
  const { search, asks, tick } = await opened(t);
  search.now();
  assert.equal(asks.length, 0, "nothing to ask for");
  search.type("tide");
  search.now();
  assert.equal(asks.length, 1);
  search.now();
  await tick(1000);
  assert.equal(asks.length, 1);
});

test("the path carries the words as they are, and every agent and project asked for", () => {
  assert.equal(findPath("50% off & on"), "/api/find?q=50%25%20off%20%26%20on");
  assert.equal(findPath("tide", ["claude", "codex"], ["ferry", "a b"]), "/api/find?q=tide&agent=claude&agent=codex&project=ferry&project=a%20b");
});

test("more sessions than are listed: the head says the first ones", () => {
  const search = { failed: false, waiting: false, days: 14, answer: found([], { more: true }) };
  assert.equal(headNote(search, 40), "first 40 sessions, last 14 days");
  assert.equal(headNote({ ...search, days: null, answer: found() }, 2), "2 sessions, recent sessions");
  const missed = { ...search, answer: found([], { missed: 1 }) };
  assert.equal(headNote(missed, 2), "2 sessions, last 14 days, 1 not readable", "sessions the server could not read are said");
  assert.equal(headNote(missed, 0), "last 14 days, 1 not readable");
  assert.equal(emptyLine(missed), "No session active in the last 14 days says this. 1 could not be read.");
});

test("with no name either, one line says how the search stands and what it covered", () => {
  const search = (state, more) => ({ failed: false, waiting: false, days: 14, answer: found([], more), ...state });
  assert.equal(nothingLine(search({ waiting: true })), "No name matches. Searching conversations…");
  assert.equal(nothingLine(search({ waiting: true, failed: true })), "No name matches. The conversations gave no answer, trying again.");
  assert.equal(nothingLine(search({}, { read: 1 })), "No name matches. 1 of 3 sessions read, nothing so far.");
  assert.equal(nothingLine(search({})), "No name matches, and no session active in the last 14 days says this.");
  assert.equal(nothingLine(search({}), true), "No name matches there, and no session active there in the last 14 days says this.", "another agent's or project's session may");
  assert.equal(emptyLine(search({}), true), "No session active there in the last 14 days says this.");
});

test("a quoted line: who said it, its words in the middle, and how long ago", () => {
  assert.deepEqual(["user", "command", "agent", "peer", "somebody new"].map(whoSaid), ["You: ", "You: ", "Agent: ", "Another session: ", ""]);
  assert.deepEqual(quoted({ text: "🌊 the tide table is late", at: 7, len: 10 }), ["🌊 the ", "tide table", " is late"]);
  assert.deepEqual(quoted({}), ["", "", ""]);
  const now = 1_000_000;
  assert.deepEqual([0, 59, 60, 3599, 3600, 86399, 86400, 86400 * 6 + 5].map(ago => agoText(now - ago, now)), ["now", "now", "1 min", "59 min", "1 h", "23 h", "1 d", "6 d"]);
  assert.equal(agoText(now + 30, now), "now", "a clock a little ahead");
});

test("the words a session is then searched for are the words, whatever they look like", () => {
  for (const words of ["tide table", "ua: deploy", "o(B): ls", "w:", ":ua: x", "::x", "agent: x", "t: 5", "潮汐"]) {
    const read = splitQuery(plainQuery(words));
    assert.deepEqual([read.needle, read.set, read.tools], [words, null, []], words);
  }
  assert.equal(plainQuery("tide table"), "tide table", "no mark where none is needed");
});
