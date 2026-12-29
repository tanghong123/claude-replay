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
  const asked = [head.name, head.target, head.badge, head.preview].map(part => part || "").join("\n");
  const first = asked.trim() ? null : (block.body || []).find(part => part.p !== "blocks");
  const text = first ? String(first.h ?? first.x ?? "").slice(0, 80) : "";
  return [blockSort(block), asked, block.label || "", text].join("\t");
}

/** Every block of `records` in document order, each with the place of the one it sits in (-1: none). */
function blockList(records) {
  const list = [];
  const walk = (block, up) => {
    if (!block || !block.id) return;
    const at = list.push({ id: block.id, mark: blockMark(block), sort: blockSort(block), up }) - 1;
    for (const part of block.body || []) if (part.p === "blocks") for (const item of part.items || []) walk(item, at);
  };
  for (const record of records) walk(record, -1);
  return list;
}

/** Where the blocks of `before` are in `after`, the tail that takes its place, or null when none moved.
 *  `to` is a Map from each id that no longer names its block to the one that does, or to null for a
 *  block that is gone. A group goes where its first call went: two groups joined into one both lead
 *  there. `formed` lists the groups that are new, as `[group, block]` for each block one took in that
 *  stood by itself before. */
function blockMoves(before, after) {
  const old = blockList(before), now = blockList(after), to = old.map(() => -1);
  const inStep = (a, b) => {
    for (let n = 0; n < MOVE_RUN; n++) {
      if (a + n >= old.length || b + n >= now.length) return n > 0;
      if (old[a + n].mark !== now[b + n].mark) return false;
    }
    return true;
  };
  for (let i = 0, j = 0; i < old.length;) {
    if (j < now.length && old[i].mark === now[j].mark) { to[i++] = j++; continue; }
    let gone = -1, came = -1;
    for (let d = 1; d <= MOVE_REACH && gone < 0; d++) {
      for (let a = Math.min(d, old.length - i); a >= 0 && d - a < now.length - j; a--) {
        if (inStep(i + a, j + d - a)) { gone = a; came = d - a; break; }
      }
    }
    if (gone < 0) break;
    i += gone; j += came;
  }
  // One that reads as gone, where its id is on a block of the same sort that nothing else became, only
  // changed how it reads: it is still itself.
  const taken = new Set(to), own = new Map(now.map((block, j) => [block.id, j]));
  old.forEach((block, i) => {
    const j = to[i] < 0 && own.has(block.id) ? own.get(block.id) : -1;
    if (j >= 0 && !taken.has(j) && now[j].sort === block.sort) { to[i] = j; taken.add(j); }
  });
  const first = new Map();
  old.forEach((block, i) => { if (block.up >= 0 && to[i] >= 0 && !first.has(block.up)) first.set(block.up, to[i]); });
  const moved = new Map(), led = new Set();
  old.forEach((block, i) => {
    const at = first.has(i) ? now[first.get(i)].up : to[i];
    const id = at >= 0 ? now[at].id : null;
    led.add(at);
    if (id !== block.id) moved.set(block.id, id);
  });
  const formed = [];
  old.forEach((block, i) => {
    const up = block.up < 0 && to[i] >= 0 ? now[to[i]].up : -1;
    if (up >= 0 && !led.has(up)) formed.push([now[up].id, now[to[i]].id]);
  });
  return moved.size ? { to: moved, formed } : null;
}

/** Two rewrites as one, the older first: for records that waited (a finger down, a glide). */
function joinMoves(older, newer) {
  if (!older || !newer) return older || newer || null;
  const on = id => id != null && newer.to.has(id) ? newer.to.get(id) : id;
  const both = new Map([...older.to].map(([id, to]) => [id, on(to)]));
  for (const [id, to] of newer.to) if (!older.to.has(id)) both.set(id, to);
  const formed = older.formed.map(pair => pair.map(on)).filter(pair => pair.every(id => id != null));
  return { to: both, formed: [...formed, ...newer.formed] };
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

/** A group that forms round a block the reader opened starts open, or what they were reading would go
 *  out of sight. `open` is how `store`, a Map or a plain object of folds, writes an open one. */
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

export { blockMoves, joinMoves, moveKept, openFormed, blockIds };
