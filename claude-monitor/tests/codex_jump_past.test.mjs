import assert from "node:assert/strict";
import { test } from "node:test";
import { PAST_SHOWN, dropPast, keepPast, readPast } from "../src/codex-ui/jump-query.js";

test("a search made again is the newest, once, in the case it was last typed in", () => {
  let list = [];
  for (const words of ["lantern", "harbour", " Lantern "]) list = keepPast(list, words);
  assert.deepEqual(list, ["Lantern", "harbour"]);
  assert.deepEqual(keepPast(list, "agent:codex harbour"), ["agent:codex harbour", "Lantern", "harbour"]);
});

test("a letter, an empty field and a pasted page are no past searches", () => {
  const list = ["lantern"];
  for (const words of ["", "  ", "a", " b ", "\u{1F3EE}", "x".repeat(201), null, undefined]) assert.equal(keepPast(list, words), list);
  assert.deepEqual(keepPast(list, "灯笼"), ["灯笼", "lantern"]);
});

test("the oldest go, and there are more than stand at first", () => {
  let list = [];
  for (let n = 1; n <= 40; n += 1) list = keepPast(list, `watch ${n}`);
  assert.equal(list.length, 30);
  assert.deepEqual([list[0], list.at(-1)], ["watch 40", "watch 11"]);
  assert.ok(PAST_SHOWN < list.length);
});

test("one is forgotten in whatever case", () => {
  assert.deepEqual(dropPast(["Lantern", "harbour"], "lantern"), ["harbour"]);
});

test("what the store holds is read for what it is", () => {
  assert.deepEqual(readPast('["lantern","harbour"]'), ["lantern", "harbour"]);
  for (const stored of [null, "", "{", "null", "7", '{"0":"lantern"}', '"lantern"']) assert.deepEqual(readPast(stored), []);
  assert.deepEqual(readPast('["lantern",7,null,"",["x"]]'), ["lantern"]);
  assert.equal(readPast(JSON.stringify(Array.from({ length: 99 }, (_, n) => `watch ${n}`))).length, 30);
});
