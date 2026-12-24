// #s298 (the owner chose Way 1 on #s299): the dialog a live Claude session holds in its herdr pane — a
// question, a permission prompt, a plan's approval — read off the pane (/api/dialog) and shown in
// the compose box above its field, the box being the session's foot on a desktop and on a phone.
// A tap answers it (/api/answer): the server reads the pane again, refuses a dialog that is not
// the one shown (its fingerprint) and types the answer. A written answer goes from the box's own
// field. A permission prompt offers Yes and No only; the server enforces the same.

import { backend } from "./backend.js";

const json = response => response.json().catch(() => ({ ok: false, error: `HTTP ${response.status}` }));
const target = row => encodeURIComponent(row?.id || "");

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

const KIND = { question: "Claude asks", review: "Claude asks", permission: "Claude wants to run", plan: "Claude has a plan" };

const HUNG_MS = 20000; // a read out this long is no longer waited for: the next poll makes another

export class DialogCard {
  // `toast(text)`, `refreshIndex()`, `askGrant(then)` (the compose box's grant, which runs `then`
  // once granted), `writeHere()` (the field, for "tell Claude what to do instead").
  constructor(actions) {
    this.actions = actions;
    this.box = el("div", "compose-dialog");
    this.box.id = "composeDialog";
    this.box.hidden = true;
    this.box.setAttribute("role", "group");
    this.key = "";
    this.news = "";
    this.says = null; // the last read's answer as the card has it; null until a wait's first
    this.row = null;
    this.dialog = null;
    this.busy = false;
    this.loads = 0;
    this.out = 0; // when the read that is out went; 0 with none
    this.unread = 0; // reads in a row that found something open and could not make it out
  }
  mount(before) { before.before(this.box); }
  // The open box's row (null when the box is shut or resumes an idle session): load its dialog when
  // the row says it holds one, and again when that wait is a new one. A question asked right after
  // another is the same wait to the row (#s1234), and the client may keep both out of the
  // transcript; the answer between them is written there. So the pane is read again, the card as it
  // is meanwhile, whenever the session has written something or the row's words have changed. One
  // read at a time: news that comes while one is out is read for at the first poll after it, or a
  // session that writes faster than its pane is read would never be shown.
  sync(row) {
    if (this.ended) return;
    if (!row?.dialog) { this.clear(); return; }
    this.row = row;
    const key = `${row.id}|${row.dialog}|${row.stateSince || ""}`, news = `${row.activityTs || ""}|${row.stateDetail || ""}`;
    const again = key === this.key;
    if (again && (this.out ? Date.now() - this.out < HUNG_MS : news === this.news)) return;
    this.key = key; this.news = news;
    this.load(again);
  }
  clear() {
    this.key = ""; this.news = ""; this.says = null; this.row = null; this.dialog = null;
    // Every poll of a session with no dialog comes here: it writes only what changes (#s753).
    if (!this.box.hidden) this.box.hidden = true;
    if (this.box.firstChild) this.box.replaceChildren();
    this.box.dispatchEvent(new Event("compose-dialog", { bubbles: true }));
  }
  // The view is unmounted (#s429 stage 7): a read or an answer still out does nothing when it comes
  // back, nor does the read again after an answer.
  destroy() { this.ended = true; this.clear(); }
  get active() { return !this.box.hidden && !!this.dialog; }
  get freeText() { return this.dialog?.choices.find(c => c.freeText) || null; }
  async load(again) {
    const row = this.row, load = ++this.loads;
    if (!row) return;
    this.out = Date.now();
    if (!again) {
      this.says = null; this.unread = 0;
      this.show([el("p", "dialog-wait", "Reading the session's dialog…")]);
    }
    let d;
    try { d = await backend().fetch(`/api/dialog?target=${target(row)}`, { cache: "no-store" }).then(json); } catch (_) { d = { ok: false, error: "could not reach the monitor" }; }
    if (load === this.loads) this.out = 0;
    // By id: a list of several machines makes a new object for the same row with every answer
    // (merged-source.js), where one monitor's keeps it.
    if (this.ended || load !== this.loads || this.row?.id !== row.id) return;
    // A read that failed, or found something open it could not make out (a screen half drawn), is
    // not the last word: the next poll reads once more, though the session writes nothing.
    const lost = !d.dialog && (d.ok ? !!d.open : d.code !== "no-consent");
    if (lost) this.news = "";
    if (d.ok) this.unread = lost ? this.unread + 1 : 0;
    // Read again, what the card says already is left alone, a person's ticks with it. A failed read
    // takes no dialog away, nor does one that could not make it out: the second in a row does.
    const says = d.dialog?.fingerprint || (d.ok ? (d.open ? "open" : "") : `${d.code || ""}|${d.error || ""}`);
    if (again && says === this.says) return;
    if (again && this.says !== null && this.dialog && lost && (!d.ok || this.unread < 2)) return;
    this.says = says;
    this.dialog = null;
    if (d.code === "no-consent") { this.showGrant(); return; }
    if (!d.ok) { this.show([el("p", "dialog-wait", d.error || "The dialog could not be read: answer it in the session.")]); return; }
    // Nothing open (answered, here or in the session): no card. Open but not a dialog this
    // monitor reads: say so, rather than offer anything to tap.
    if (!d.dialog && !d.open) { this.clear(); return; }
    if (!d.dialog) { this.show([el("p", "dialog-wait", "Claude is waiting on something the monitor cannot read here: answer it in the session.")]); return; }
    this.dialog = d.dialog;
    this.render(d.dialog);
  }
  show(children, kind = "") {
    // The kind lays the card out: held sideways a question's choices go in a row under it, a
    // permission's, a plan's or a review's beside what it shows (production.css).
    if (kind) this.box.dataset.kind = kind; else delete this.box.dataset.kind;
    this.box.replaceChildren(...children);
    this.box.hidden = false;
    this.box.dispatchEvent(new Event("compose-dialog", { bubbles: true }));
  }
  showGrant() {
    const allow = el("button", "dialog-choice sv-primary", "Allow");
    allow.type = "button";
    allow.onclick = () => this.actions.askGrant(() => { this.key = ""; this.sync(this.row); });
    const where = this.row?.target ? `herdr pane ${this.row.target}` : "its herdr pane";
    const choices = el("div", "dialog-choices");
    choices.append(allow);
    this.show([el("p", "dialog-text", "Claude is waiting on you."), el("p", "dialog-note", `To see and answer it here, allow this monitor to type into ${where}.`), choices]);
  }
  render(d) {
    // What is asked, then the choices, then the written answer's hint: three children, so a phone
    // held sideways can set the choices beside what is asked (production.css).
    const parts = [];
    const head = el("div", "dialog-head");
    head.append(el("span", "dialog-kind", KIND[d.kind] || "Claude asks"));
    if (d.title) head.append(el("span", "dialog-title", d.title));
    parts.push(head);
    if (d.tabs?.length) {
      const tabs = el("div", "dialog-tabs");
      for (const t of d.tabs) tabs.append(el("span", t.done ? "dialog-tab done" : "dialog-tab", `${t.done ? "✓ " : ""}${t.label}`));
      parts.push(tabs);
    }
    if (d.note) parts.push(el("p", "dialog-note", d.note));
    parts.push(el("p", "dialog-text", d.text));
    const detail = d.kind === "plan" ? (d.plan || d.detail) : d.detail;
    if (detail) parts.push(el("pre", `dialog-detail dialog-${d.kind}`, detail));
    const body = el("div", "dialog-body");
    body.append(...parts);
    const choices = el("div", "dialog-choices");
    if (d.multi) {
      for (const c of d.choices.filter(c => !c.freeText)) {
        const label = el("label", "dialog-choice dialog-tick");
        const box = el("input");
        box.type = "checkbox"; box.checked = !!c.checked; box.dataset.choice = String(c.n);
        const words = el("span", "dialog-words");
        words.append(el("b", "", c.label));
        if (c.description) words.append(el("span", "dialog-desc", c.description));
        label.append(box, words);
        choices.append(label);
      }
      const next = el("button", "dialog-choice sv-primary dialog-next", "Next");
      next.type = "button";
      next.onclick = () => this.answer({ choices: [...choices.querySelectorAll("input[data-choice]:checked")].map(i => Number(i.dataset.choice)) });
      choices.append(next);
    } else {
      for (const c of d.choices.filter(c => !c.freeText)) {
        const b = el("button", "dialog-choice");
        b.type = "button"; b.dataset.choice = String(c.n);
        b.append(el("b", "", c.label));
        if (c.description) b.append(el("span", "dialog-desc", c.description));
        b.onclick = () => this.answer({ choice: c.n });
        choices.append(b);
      }
      // A permission's No, then the field: "tell Claude what to do instead" is the next message.
      const no = d.kind === "permission" && d.choices.find(c => c.label === "No" || c.label.startsWith("No,"));
      if (no) {
        const b = el("button", "dialog-choice dialog-instead");
        b.type = "button";
        b.append(el("b", "", "No, and tell Claude what to do instead"));
        b.onclick = async () => { if (await this.answer({ choice: no.n })) this.actions.writeHere(); };
        choices.append(b);
      }
    }
    const shown = [body, choices];
    if (this.freeText) shown.push(el("p", "dialog-hint", d.kind === "plan" ? "Or tell Claude what to change, below." : "Or write your own answer, below."));
    this.show(shown, d.kind);
  }
  // Answer the dialog shown; true when the server typed it. A held answer says why and reads the
  // pane again, since what it shows has changed.
  async answer(body) {
    if (!this.dialog || !this.row || this.busy) return false;
    this.busy = true;
    this.box.classList.add("answering");
    const row = this.row;
    let d;
    try {
      d = await backend().fetch(`/api/answer?target=${target(row)}`, { method: "POST", body: JSON.stringify({ fingerprint: this.dialog.fingerprint, ...body }), cache: "no-store" }).then(json);
    } catch (_) { d = { ok: false, error: "could not reach the monitor" }; }
    this.busy = false;
    if (this.ended) return false;
    this.box.classList.remove("answering");
    if (d.code === "no-consent") { this.says = null; this.showGrant(); return false; } // the card no longer shows the dialog
    this.actions.toast(d.ok ? "Answered" : (d.error || "The answer did not go through"));
    // The next part of a question, or the dialog gone: read the pane again once it has redrawn.
    this.key = "";
    setTimeout(() => { if (this.ended) return; if (this.row === row) this.sync(row); this.actions.refreshIndex(); }, 600);
    return !!d.ok;
  }
  answerText(text) { return this.answer({ text }); }
}
