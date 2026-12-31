// ⌘K's second group (#s1437, codex-ui/conversations.js): when the server is asked, what is kept of its
// answers, and the group's words. The clock is node's own mock, so no case waits.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ConversationSearch, findPath, headNote, emptyLine, nothingLine, whoSaid, quoted, agoText } from "../src/codex-ui/conversations.js";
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
        status: status => resolve({ status, ok: status >= 200 && status < 300, json: async () => { throw new Error("no JSON"); } }),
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

test("over several machines, whose list doesn't pass the search on yet, the box finds names alone", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const asked = [];
  const handle = { fetch: path => { asked.push(path); return Promise.resolve(new Response("{}")); } };
  const merged = mergedBackend([{ machine: "a", label: "a", handle }, { machine: "b", label: "b", handle }]);
  const search = new ConversationSearch({ fetch: (path, init) => merged.fetch(path, init), changed: () => {} });
  search.open();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(search.served, false);
  search.type("tide table");
  t.mock.timers.tick(5000);
  await settle();
  assert.equal(search.shown, false);
  assert.deepEqual(asked, [], "neither machine is asked");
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
