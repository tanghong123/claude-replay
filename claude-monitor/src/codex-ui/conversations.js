// The second group of ⌘K's box, "In conversations" (#s1437, design/search-in-conversations.md): what was
// said in the recent sessions. This asks the server's optional `/api/find` and holds the group's words;
// app-mount.js draws the rows beside the names. It imports nothing, so a test runs it as it is.

/** How long typing pauses before the search is asked (ms), how soon it is asked again while the server is
 *  still reading sessions, and how soon after no answer. */
const PAUSE = 250, AGAIN = 1000, RETRY = 3000;
/** The fewest characters that are searched: two Chinese characters are often a whole word. */
const FEWEST = 2;

/** The path that asks for `words`, in the sessions of `agents` (ids) and `projects` (pieces of their
 *  names) when any are given. */
function findPath(words, agents = [], projects = []) {
  return `/api/find?${[["q", words], ...agents.map(id => ["agent", id]), ...projects.map(text => ["project", text])].map(([key, value]) => `${key}=${encodeURIComponent(value)}`).join("&")}`;
}

/** Over several machines (merged-source.js), whether one of them stands at `state` with its search. */
const some = (reply, state) => (reply.machines || []).some(entry => entry.state === state);
/** Whether everything that was to be searched has been. */
const whole = reply => !(reply.read < reply.of || some(reply, "searching"));

/** The search behind the group. `fetch` asks the server the list is read from; `changed()` is called when
 *  what the group shows may have changed. */
class ConversationSearch {
  constructor({ fetch, changed = () => {} }) {
    Object.assign(this, { fetch, changed, served: null, days: null, everywhere: false });
    this.close();
  }
  /** The box opened: the server is asked without words, which has it read what was said since, and tells
   *  whether it searches conversations at all (an older monitor answers 404). `left` is what `leave` gave
   *  when it closed (#s1483): its rows stand at once, and the same words are asked again behind them. */
  open(left = null) {
    this.close();
    this.isOpen = true;
    // One that didn't search may have been upgraded: not known again, or words typed before it has
    // answered would be asked by nobody.
    this.served ||= null;
    this.warm = new AbortController();
    this.ask("/api/find", this.warm);
    if (!left?.path) return;
    Object.assign(this, { path: left.path, words: left.words, answer: left.answer, again: left.answer?.path === left.path && whole(left.answer) });
    this.send();
  }
  /** Close, and give what the next `open` takes to show the same again. */
  leave() {
    const { path, words, answer } = this;
    this.close();
    return { path, words, answer };
  }
  /** The box closed: nothing is asked any more, and an answer still out is dropped. */
  close() {
    this.warm?.abort();
    this.stop();
    Object.assign(this, { isOpen: false, warm: null, path: null, words: "", answer: null, again: false, failed: false, composing: false });
  }
  /** What the reader has typed: `words` as they are, and the agents and projects they narrowed to. The
   *  last answer's rows stay until the new one comes. */
  type(words, agents = [], projects = []) {
    const path = [...words].length < FEWEST ? null : findPath(words, agents, projects);
    // What an input method held is committed, or dropped: the same words are asked again, as `compose`
    // put off whatever was to be asked.
    const composed = this.composing;
    this.composing = false;
    if (!this.isOpen || (path === this.path && !composed)) return;
    this.stop();
    Object.assign(this, { path, words, again: false, failed: false });
    if (path === null) this.answer = null;
    else if (this.served !== false) this.later(PAUSE);
  }
  /** An input method holds words that are not committed yet (#s1449): nothing is asked until it lets them
   *  go, and the rows held answer the words before. */
  compose() {
    this.composing = true;
    clearTimeout(this.timer); this.timer = 0;
  }
  /** Return came before the pause was over: ask at once. */
  now() { if (this.timer && !this.failed && this.waiting) this.send(); }
  /** Whether the rows held, if any, answer other words than the ones typed. */
  get waiting() { return this.path !== null && (this.composing || this.answer?.path !== this.path); }
  /** Whether the group is drawn: something to look for was typed, and the server looks. */
  get shown() { return this.isOpen && this.served === true && this.path !== null; }

  stop() {
    clearTimeout(this.timer);
    this.out?.abort();
    this.timer = 0; this.out = null;
  }
  // An answer may come while words are being composed: what it would ask next waits for them too.
  later(ms) { if (!this.composing) this.timer = setTimeout(() => this.send(), ms); }
  send() {
    this.stop();
    this.out = new AbortController();
    this.ask(this.path, this.out, this.words);
  }
  async ask(path, stop, words = null) {
    let status = 0, reply = null;
    try {
      const response = await this.fetch(path, { cache: "no-store", signal: stop.signal });
      status = response.status;
      if (response.ok) reply = await response.json();
    } catch (error) {
      // An answer that breaks off is none; one that is no JSON is a page of the host's own.
      if (error?.name !== "SyntaxError") status = 0;
    }
    // Typed on since, or closed.
    if (stop.signal.aborted) return;
    const found = reply?.t === "find" && Array.isArray(reply.sessions);
    // A host may answer a path it doesn't know with a page of its own.
    const upgraded = found && words === null && this.served === false && this.path !== null;
    if (found) this.served = true;
    else if (status === 404 || (status >= 200 && status < 300)) this.served = false;
    // One that searched at the last opening and gives no answer now: nothing is promised for it.
    else if (words === null && this.path === null) this.served = null;
    // Words typed before that was known are asked by nobody.
    if (this.served === false) this.stop();
    if (found) { this.days = Number(reply.days) || null; this.everywhere = (reply.machines || []).every(entry => entry.state === "searched"); }
    if (words !== null) {
      this.failed = !found;
      // Asked again behind rows that said it all (#s1483): half an answer would take some of them away.
      if (found && !(this.again && !whole(reply))) Object.assign(this, { answer: { ...reply, path, words }, again: false });
      if (found && !whole(reply)) this.later(AGAIN);
      else if (found ? some(reply, "failed") : this.served !== false) this.later(RETRY);
    }
    // The words, asked as the box opened, were told that nothing searches, and then something does.
    if (upgraded) this.send();
    this.changed();
  }
}

/** The days the server looked at, in the group's words. */
const window_ = days => (days ? `last ${days} days` : "recent sessions");
/** What the box says over its names while the group isn't drawn (#s1476): with too little typed to search for, that
 *  it searches conversations too, and how far back; with words typed, that it doesn't, or that nobody answers
 *  (agent-monitor-app#s482: names alone, with not a word of the rest). `several`: over several machines; all of
 *  them are named only where each has just answered, as one may be too old to search, or silent. */
function scopeLine(search, several = false) {
  if (!search.isOpen || search.shown) return "";
  if (search.path !== null) return search.served === false ? "Only names are searched here, not conversations." : search.failed ? "The conversations gave no answer, trying again." : "";
  if (search.served && search.composing) return "Waiting for your words…";
  return search.served ? `Type two characters or more to also search ${search.days ? `the conversations of the ${window_(search.days)}` : "recent conversations"}${several && search.everywhere ? ", on all machines" : ""}.` : "";
}
/** What stands at the right of the group's head: how far the search is, or what it covered. `rows` is how
 *  many of its rows are drawn. */
function headNote(search, rows, unlisted = 0) {
  if (search.composing) return "Waiting for your words…";
  if (search.failed) return "no answer, trying again";
  if (search.waiting) return "Searching…";
  const { read, of, more, missed } = search.answer;
  if (read < of) return `${read} of ${of} sessions read`;
  // Said beside rows too: the line looked for may be in one of those.
  const past = (unlisted && rows ? `, ${unlisted} not in the list` : "") + (missed ? `, ${missed} not readable` : "");
  if (!rows) return window_(search.days) + past;
  return `${more ? "first " : ""}${rows} ${rows === 1 ? "session" : "sessions"}, ${window_(search.days)}${past}`;
}
/** Sessions that say the words and have no row in the list (#s1450): one just begun, or one of a machine
 *  whose list did not come. */
const unlistedLine = count => (count === 1 ? "1 session that says this isn't in the list" : `${count} sessions that say this aren't in the list`);
/** The line under the head when no row is drawn, or "" while the head says it all. It names the days, so
 *  nobody reads it as "never said"; `there` when an agent or a project narrowed what was searched.
 *  `unlisted` is how many of the sessions found the list doesn't hold. */
function emptyLine(search, there = false, unlisted = 0) {
  if (search.waiting) return "";
  if (unlisted) return `${unlistedLine(unlisted)}.`;
  if (search.answer.read < search.answer.of || some(search.answer, "searching")) return "Nothing so far.";
  const { missed } = search.answer;
  return `No session active ${there ? "there " : ""}in the ${search.days ? window_(search.days) : "days searched"} says this.${missed ? ` ${missed} could not be read.` : ""}`;
}
/** The one line of a box that has found neither a name nor a conversation. */
function nothingLine(search, there = false, unlisted = 0) {
  const names = `No name matches${there ? " there" : ""}`;
  if (search.composing) return `${names}. Waiting for your words…`;
  if (search.failed) return `${names}. The conversations gave no answer, trying again.`;
  if (search.waiting) return `${names}. Searching conversations…`;
  if (unlisted) return `${names}. ${emptyLine(search, there, unlisted)}`;
  const { read, of } = search.answer;
  if (read < of) return `${names}. ${read} of ${of} sessions read, nothing so far.`;
  if (some(search.answer, "searching")) return `${names}, and nothing in the conversations so far.`;
  return `${names}, and ${emptyLine(search, there).replace(/^No/, "no")}`;
}

/** Over several machines, the ones the rows don't speak for: those still to answer, and those that were
 *  not searched, with why. "" when there is none, or while the rows answer other words. `short` gives a
 *  machine the name the list shows for it. */
function machinesLine(search, short = label => label) {
  const all = search.waiting || search.failed ? [] : search.answer?.machines || [], at = state => all.filter(entry => entry.state === state).map(entry => short(entry.label));
  const not = [...at("old").map(name => `${name} (its agent-monitor is too old)`), ...at("failed").map(name => `${name} (no answer)`)];
  return [at("searching").length ? `Still searching: ${at("searching").join(", ")}` : "", not.length ? `Not searched: ${not.join(", ")}` : ""].filter(Boolean).join(". ");
}

/** Who said a line, as it stands before it. */
function whoSaid(who) {
  return { user: "You: ", command: "You: ", agent: "Agent: ", peer: "Another session: " }[who] || "";
}
/** The quoted line in three: before the words, the words, and after them (`at` and `len` count UTF-16
 *  units, as `slice` does). */
function quoted({ text = "", at = 0, len = 0 }) {
  return [text.slice(0, at), text.slice(at, at + len), text.slice(at + len)];
}
/** How long ago `ts` was, both in epoch seconds. */
function agoText(ts, now) {
  const minutes = Math.floor(Math.max(0, now - ts) / 60);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes} min`;
  return minutes < 1440 ? `${Math.floor(minutes / 60)} h` : `${Math.floor(minutes / 1440)} d`;
}

export { ConversationSearch, findPath, scopeLine, headNote, emptyLine, nothingLine, machinesLine, whoSaid, quoted, agoText };
