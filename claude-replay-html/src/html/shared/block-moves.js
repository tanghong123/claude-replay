// shared: block-moves: where each block went when the records were rewritten (#s1376).
//
// A block's id is a count (`b26`), so an id moves when a block before it goes or comes: a queued
// prompt's marker goes at its pickup, two runs of calls become one group once nothing stands between
// them, edits drawn as cards become rows of a group when another call joins them. What a page keeps
// by block id (the folds the reader set, the caps they opened) then reached another block, or none.
// `blockMoves` matches the rewritten tail with the one it replaces, and `moveKept` moves what is kept.
// Both pages use it where they cut their records.

/** How many blocks may go and come at one place before the rest counts as rewritten. */
const MOVE_REACH = 200;
/** How many blocks in a row must read the same for the two tails to be in step again. */
const MOVE_RUN = 3;

/** What sort of block it is, whatever arrives for it later: a call is its tool's (a command that turns
 *  out to have edited files is drawn as an edit), and a thought that takes in calls is still that run. */
const blockSort = block => block.tool || (block.kind === "think" || block.kind === "act" ? "run" : block.kind);

/** What a block is, read from what no later record of its own changes: a call by its tool and what it
 *  was asked (its output, its time and its state arrive later), anything else by how its text starts. */
function blockMark(block) {
  const head = block.head || {};
  const asked = [head.name, head.target, head.badge, head.preview, head.att_name].map(part => part || "").join("\n");
  const first = asked.trim() ? null : (block.body || []).find(part => part.p !== "blocks");
  const text = first ? String(first.h ?? first.x ?? "").slice(0, 80) : "";
  return [blockSort(block), asked, block.label || "", text].join("\t");
}

/** The words of a run's thoughts, between single spaces, so that a thought is looked for whole. */
const thoughts = item => item.words ??= ` ${(item.block.body || []).filter(part => part.p === "think").map(part => String(part.h ?? "").replace(/<[^>]*>/g, " ")).join(" ")} `.replace(/\s+/g, " ");

/** Every block of `records` in document order, each with the place of the one it sits in (-1: none). */
function blockList(records) {
  const list = [];
  const walk = (block, up, record) => {
    if (!block || !block.id) return;
    const at = list.push({ id: block.id, mark: blockMark(block), sort: blockSort(block), up, record, block }) - 1;
    for (const part of block.body || []) if (part.p === "blocks") for (const item of part.items || []) walk(item, at, record);
  };
  records.forEach((record, index) => walk(record, -1, index));
  return list;
}

/** Match two lists whose order holds: `pair(i, j)` for each of `old` that is still in `now`. Where the
 *  marks differ, the nearest place at which both are in step again says how many went and came. As many
 *  of each, or no such place, and what is there only changed how it reads. */
function matchBlocks(old, now, pair) {
  const inStep = (a, b) => {
    for (let n = 0; n < MOVE_RUN; n++) {
      if (a + n >= old.length || b + n >= now.length) return n > 0;
      if (old[a + n].mark !== now[b + n].mark) return false;
    }
    return true;
  };
  // A queued prompt never changes its words: another is another prompt.
  const same = (a, b) => old[a].sort === now[b].sort && old[a].sort !== "queue";
  for (let i = 0, j = 0; i < old.length && j < now.length;) {
    if (old[i].mark === now[j].mark) { pair(i++, j++); continue; }
    let gone = -1, came = -1;
    for (let d = 1; d <= MOVE_REACH && gone < 0; d++) {
      for (let a = Math.min(d, old.length - i); a >= 0 && d - a < now.length - j; a--) {
        if (inStep(i + a, j + d - a)) { gone = a; came = d - a; break; }
      }
    }
    if (gone < 0) { while (i < old.length && j < now.length && same(i, j)) pair(i++, j++); return; }
    if (gone === came) for (let n = 0; n < gone; n++) if (same(i + n, j + n)) pair(i + n, j + n);
    i += gone; j += came;
  }
}

/** Where a run that is only a thought went, written to `to`: to the run that has its words now, which may
 *  be one it joined, between the records on either side of it that lead somewhere. */
function thoughtMoves(old, now, to, first) {
  const place = i => { const at = first.has(i) ? first.get(i) : to[i]; return at >= 0 ? now[at].record : -1; };
  const top = [...old.keys()].filter(i => old[i].up < 0 && old[i].sort !== "queue" && old[i].sort !== "attachment");
  const lone = i => old[i].sort === "run" && !first.has(i) && thoughts(old[i]) !== " ";
  let low = 0;
  top.forEach((i, n) => {
    if (lone(i)) {
      const words = thoughts(old[i]), next = top.slice(n + 1).find(k => !lone(k) && place(k) >= low);
      const high = next === undefined ? Infinity : place(next);
      const has = block => block && block.up < 0 && block.sort === "run" && block.record >= low && block.record <= high && thoughts(block).includes(words);
      const at = has(now[to[i]]) ? to[i] : now.findIndex(has);
      if (at >= 0) to[i] = at;
    }
    low = Math.max(low, place(i));
  });
}

/** Where the blocks of `before` are in `after`, the tail that takes its place, or null when none moved.
 *  `to` is a Map from each id that no longer names its block to the one that does, or to null for a
 *  block that is gone. A group goes where its first call went: two groups joined into one both lead
 *  there. `formed` has `[group, block]` for each block that stood by itself before and sits in a group
 *  now, one that was there or one that is new. `records` is a Map from each record's place in the list
 *  to the one it has now, for those that moved (null: gone), counted from `base`, the first one
 *  rewritten: a record that joined a group is where the group is (#s1381).
 *
 *  Calls and texts neither go nor change places: only groups and queued prompts' markers come and go
 *  between them. So each of the three is matched among its own. In one list, a pickup and a call that
 *  came together hid that the cards before them were the same. A picture a call brought is the fourth:
 *  it stands after its run (`coalesce_spans`), so where two runs become one, the calls of the second
 *  go in front of it. A run without a call has none to lead by: it is where its thought is (#s1386). */
function blockMoves(before, after, base = 0) {
  const old = blockList(before), now = blockList(after), to = old.map(() => -1);
  const part = block => block.sort === "run" ? 1 : block.sort === "queue" ? 2 : block.sort === "attachment" ? 3 : 0;
  for (const own of [0, 1, 2, 3]) {
    const was = [...old.keys()].filter(i => part(old[i]) === own), is = [...now.keys()].filter(j => part(now[j]) === own);
    matchBlocks(was.map(i => old[i]), is.map(j => now[j]), (i, j) => { to[was[i]] = is[j]; });
  }
  const first = new Map();
  old.forEach((block, i) => { if (block.up >= 0 && to[i] >= 0 && !first.has(block.up)) first.set(block.up, to[i]); });
  thoughtMoves(old, now, to, first);
  const moved = new Map(), formed = [], records = new Map();
  old.forEach((block, i) => {
    const here = first.has(i) ? first.get(i) : to[i], place = here >= 0 ? now[here].record : null;
    if (block.up < 0 && place !== block.record) records.set(base + block.record, place == null ? null : base + place);
    const at = first.has(i) ? now[here].up : here, up = block.up < 0 && at >= 0 ? now[at].up : -1;
    const id = at >= 0 ? now[at].id : null;
    if (id !== block.id) moved.set(block.id, id);
    if (up >= 0) formed.push([now[up].id, id]);
  });
  return moved.size || records.size ? { to: moved, formed, records } : null;
}

/** Where `moves` (`to` or `records` of `blockMoves`) leads from `key`: itself where it has not moved,
 *  null where it is gone. */
function movedTo(moves, key) {
  return key != null && moves.has(key) ? moves.get(key) : key;
}

/** Two rewrites as one, the older first: for records that waited (a finger down, a glide). */
function joinMoves(older, newer) {
  if (!older || !newer) return older || newer || null;
  const goOn = (one, two) => {
    const both = new Map([...one].map(([key, to]) => [key, movedTo(two, to)]));
    for (const [key, to] of two) if (!one.has(key)) both.set(key, to);
    return both;
  };
  const formed = older.formed.map(pair => pair.map(id => movedTo(newer.to, id))).filter(pair => pair.every(id => id != null));
  return { to: goOn(older.to, newer.to), formed: [...formed, ...newer.formed], records: goOn(older.records, newer.records) };
}

/** Move what `store` (a Map, a Set or a plain object) keeps by block id along `moves` (`to` of
 *  `blockMoves`, or a Map like it), in place. A key may go on after the id (`b26:0`). What a gone block had is dropped, and `join(one, other)` says
 *  what stays where two meet: the first, unless told. */
function moveKept(store, moves, join = one => one) {
  if (!store || !moves) return;
  const plain = !(store instanceof Map || store instanceof Set);
  const moved = [];
  for (const key of plain ? Object.keys(store) : [...store.keys()]) {
    const cut = moves.has(key) ? key.length : String(key).indexOf(":");
    const id = cut < 0 ? key : String(key).slice(0, cut);
    if (!moves.has(id)) continue;
    const to = moves.get(id), value = plain ? store[key] : store instanceof Map ? store.get(key) : true;
    if (plain) delete store[key]; else store.delete(key);
    if (to != null) moved.push([cut < 0 ? to : to + String(key).slice(cut), value]);
  }
  for (const [key, value] of moved) {
    if (store instanceof Set) store.add(key);
    else if (plain) store[key] = key in store ? join(store[key], value) : value;
    else store.set(key, store.has(key) ? join(store.get(key), value) : value);
  }
}

/** A group that takes in a block the reader opened is open too, or what they were reading would go out
 *  of sight. One they set themselves stays as they set it. `open` is how `store`, a Map or a plain object of folds, writes an open one. */
function openFormed(store, moves, open) {
  if (!store || !moves) return;
  const map = store instanceof Map, get = id => map ? store.get(id) : store[id];
  for (const [group, block] of moves.formed) {
    if (get(block) !== open || get(group) !== undefined) continue;
    if (map) store.set(group, open); else store[group] = open;
  }
}

/** Every block id in `record`, its own first, then those nested in it. */
function blockIds(record) {
  return blockList([record]).map(block => block.id);
}

export { blockMoves, joinMoves, movedTo, moveKept, openFormed, blockIds };
