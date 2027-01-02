// The session view's stylesheet, the session list's and the app's, derived from reference.css and
// production.css (#s429 stage 5b, design/session-view-component.md; the list's, #s430 stage 3,
// design/session-list-component.md). `extract-agent-monitor-demo.mjs` writes all three, and the
// frontend contract derives them again and compares them byte for byte, so none is ever edited by
// hand. The two sources stay as they are: reference.css is the demo's own extraction, and
// production.css is where production rules are written.
//
// What it makes:
// - `session-list.css` (#s430 stage 3): every rule that styles what the list draws, each selector
//   hung under the list's element, `#sessionList`, as the view's are under its own: the prefix
//   `:where(#sessionList) `, a rule led by `#sessionList` kept as written, and the page's root stood
//   in for by the list's element (`.session-list` for `:root`, `:is(*,div)` for `html` or `body`, the
//   theme moved onto it), which takes the tokens and the inherited properties, and the sidebar's own
//   tokens (`--state-*`), which the list's rows read from the element they sit in. Its keyframes are
//   named `sl-<name>`. A rule naming the list's body goes in it alone, unless the page shows what it
//   names outside the list's element too (`LIST_SHOWN_OUTSIDE`: the rail's flyout draws an agent's
//   rows in the page's body), and then the app keeps its copy, as it does for the list's placed parts
//   (`LIST_OUTSIDE`) and for the rules with no name of the list's own (a glyph button, `button`, `*`).
//   A rule that reads an app state, or names the app's chrome, stays the app's alone.
// - `session-view.css`: every rule that styles what the view draws, with each selector hung under
//   the view's element. A plain selector gets the prefix `:where(#sessionView) `, which weighs
//   nothing. A rule that already hangs on `#sessionView` (stage 5a) keeps its own. A rule on the
//   page's root (`:root`, `html`, `body`) becomes a rule on the view's element, carrying only what
//   the view inherits from the page: the tokens and the inherited properties (font, colour…).
//   Nothing in it styles the page around the view. It takes one rewrite (#s911): a window unit's
//   `:first-child` and `:last-child` read the session's first and last unit (no `data-prev-type`, no
//   `data-next-type`), not where the window happens to start or end, weighing what they did.
// - `app-shell.css`: everything else, as it was written: the app's own chrome, the rules that read
//   an app state on `#app`, and the page's own rules. A rule that styles both the app's elements and
//   the view's (a glyph button, a generic state class, a bare `button`) is in both files. It takes one
//   rewrite (#s430 stage 3): the session list's element, `#sessionList.session-list`, stands between
//   the sidebar and the tree, so the demo's two rules that name the tree as the sidebar's child
//   (`.sidebar>.tree`, and under `sidebar-off`) go on through it, `.sidebar>:where(.session-list)>.tree`,
//   weighing what they did. reference.css keeps the demo's words; production.css writes its own so.
//   And its `.app` is `#app` alone (#s1358), `.app:where(#app)`: a guest in the pane has one too.
//
// The app shell loads `app-shell.css` first, `session-list.css` next and `session-view.css` last. A
// rule in two files is then the same rule twice, its later copy in the component's file, so for an
// element of the view (or the list) that file alone decides, in the order and at the weight the
// sources gave every rule. Neither component's file reaches the other's element.
//
// The weight is kept EXACTLY, so no rule's standing against another of ours moves:
// - the prefix is `:where(…)`, which weighs nothing;
// - where a selector named the page's root, its stand-in on the view's element weighs the same:
//   `.session-view` (the view's own class) for `:root`, `:is(*,div)` for `html` or `body` (it
//   matches any element and weighs one type), and the conditions they carried (`[data-theme="dark"]`,
//   native mode's `[data-shared-codex]`) move onto the view's element, which carries both;
// - `:is(#sessionView,#app)` (stage 5a's shared hook) becomes `#sessionView`, an id as before.
// `deriveStylesheets` checks every selector it writes against the one it read.

// ── CSS, read just well enough ────────────────────────────────────────────────────────────────────

/** Skip a string starting at `i` (its quote), returning the index after its closing quote. */
function skipString(text, i) {
  const quote = text[i];
  let k = i + 1;
  while (k < text.length && text[k] !== quote) k += text[k] === "\\" ? 2 : 1;
  return k + 1;
}

/** The CSS without its comments; strings are left as they are. */
export function stripComments(text) {
  let out = "";
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    if (c === '"' || c === "'") {
      const end = skipString(text, i);
      out += text.slice(i, end);
      i = end;
    } else if (c === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      i = end < 0 ? text.length : end + 2;
    } else {
      out += c;
      i += 1;
    }
  }
  return out;
}

/** The index of the `}` closing the block whose `{` is at `open`. */
function blockEnd(text, open) {
  let depth = 0;
  for (let i = open; i < text.length; i += 1) {
    const c = text[i];
    if (c === '"' || c === "'") i = skipString(text, i) - 1;
    else if (c === "{") depth += 1;
    else if (c === "}" && --depth === 0) return i;
  }
  throw new Error(`unclosed block at ${open}`);
}

// At-rules whose block holds rules. Any other at-rule's block is kept whole (`@keyframes`).
const GROUPING = /^@(media|supports|container|layer|document)\b/;

/** Comment-free CSS as nodes: `{kind: "rule", prelude, body}`, `{kind: "group", prelude, children}`
 *  and `{kind: "at", prelude, body}` (a block kept whole; `body: null` for a statement). */
export function parseCss(text) {
  const nodes = [];
  let i = 0;
  while (i < text.length) {
    let k = i;
    while (k < text.length && text[k] !== "{" && text[k] !== ";" && text[k] !== "}") {
      k = text[k] === '"' || text[k] === "'" ? skipString(text, k) : k + 1;
    }
    const prelude = text.slice(i, k).trim();
    if (k >= text.length) {
      if (prelude) throw new Error(`stray text at the end: ${prelude.slice(0, 60)}`);
      break;
    }
    if (text[k] === "}") throw new Error(`stray } at ${k}`);
    if (text[k] === ";") {
      if (prelude) nodes.push({ kind: "at", prelude, body: null });
      i = k + 1;
      continue;
    }
    const end = blockEnd(text, k);
    const body = text.slice(k + 1, end);
    if (GROUPING.test(prelude)) nodes.push({ kind: "group", prelude, children: parseCss(body) });
    else if (prelude.startsWith("@")) nodes.push({ kind: "at", prelude, body: body.trim() });
    else nodes.push({ kind: "rule", prelude, body: body.trim() });
    i = end + 1;
  }
  return nodes;
}

/** Split at the top-level separators (outside parentheses, brackets and strings). */
export function splitTop(text, separator = ",") {
  const parts = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i += 1) {
    const c = text[i];
    if (c === '"' || c === "'") i = skipString(text, i) - 1;
    else if (c === "\\") i += 1;
    else if (c === "(" || c === "[") depth += 1;
    else if (c === ")" || c === "]") depth -= 1;
    else if (c === separator && depth === 0) {
      parts.push(text.slice(start, i));
      start = i + 1;
    }
  }
  parts.push(text.slice(start));
  return parts.map(part => part.trim()).filter(Boolean);
}

/** A complex selector as its compounds, each with the combinator before it: `""` for the first,
 *  `" "` for a descendant, `">"`, `"+"` or `"~"`. */
export function compounds(selector) {
  const out = [];
  let depth = 0;
  let current = "";
  let pending = null;
  const flush = () => {
    if (!current) return;
    out.push({ comb: out.length ? (pending ?? " ") : "", text: current });
    current = "";
    pending = null;
  };
  for (let i = 0; i < selector.length; i += 1) {
    const c = selector[i];
    if (depth === 0 && /\s/.test(c)) {
      flush();
    } else if (depth === 0 && (c === ">" || c === "+" || c === "~")) {
      flush();
      pending = c;
    } else if (c === '"' || c === "'") {
      const end = skipString(selector, i);
      current += selector.slice(i, end);
      i = end - 1;
    } else if (c === "\\") {
      current += selector.slice(i, i + 2);
      i += 1;
    } else {
      if (c === "(" || c === "[") depth += 1;
      if (c === ")" || c === "]") depth -= 1;
      current += c;
    }
  }
  flush();
  return out;
}

/** Compounds back into a selector, written tight as the sources write them. */
export function joinCompounds(parts) {
  return parts.map(({ comb, text }, k) => (k === 0 ? text : comb === " " ? ` ${text}` : `${comb}${text}`)).join("");
}

// Pseudo-classes whose argument is a selector list weighing what its heaviest member weighs, and the
// old one-colon pseudo-elements, which weigh a type.
const BY_ARGUMENT = new Set(["is", "not", "has", "matches", "-webkit-any", "-moz-any"]);
const LEGACY_ELEMENTS = new Set(["before", "after", "first-line", "first-letter"]);

/** A selector's specificity, `[ids, classes, types]` (Selectors 4). */
export function specificity(selector) {
  const sum = [0, 0, 0];
  const add = s => { sum[0] += s[0]; sum[1] += s[1]; sum[2] += s[2]; };
  const most = list => splitTop(list).map(specificity).reduce((m, s) => (compare(s, m) > 0 ? s : m), [0, 0, 0]);
  let i = 0;
  const ident = () => {
    const m = /^-?(?:[A-Za-z_]|\\.)(?:[A-Za-z0-9_-]|\\.)*/.exec(selector.slice(i));
    i += m ? m[0].length : 0;
    return m ? m[0] : "";
  };
  const argument = () => {
    const open = i;
    let depth = 0;
    for (; i < selector.length; i += 1) {
      if (selector[i] === '"' || selector[i] === "'") i = skipString(selector, i) - 1;
      else if (selector[i] === "(") depth += 1;
      else if (selector[i] === ")" && --depth === 0) break;
    }
    i += 1;
    return selector.slice(open + 1, i - 1);
  };
  while (i < selector.length) {
    const c = selector[i];
    if (c === "#") { i += 1; ident(); add([1, 0, 0]); }
    else if (c === ".") { i += 1; ident(); add([0, 1, 0]); }
    else if (c === "[") { const end = selector.indexOf("]", i); i = end + 1; add([0, 1, 0]); }
    else if (c === ":" && selector[i + 1] === ":") {
      i += 2; ident();
      if (selector[i] === "(") argument();
      add([0, 0, 1]);
    } else if (c === ":") {
      i += 1;
      const name = ident().toLowerCase();
      const arg = selector[i] === "(" ? argument() : null;
      if (name === "where") continue;
      if (BY_ARGUMENT.has(name)) add(most(arg));
      else if (/^nth-(last-)?child$/.test(name) && arg && / of /.test(arg)) { add([0, 1, 0]); add(most(arg.slice(arg.indexOf(" of ") + 4))); }
      else if (LEGACY_ELEMENTS.has(name)) add([0, 0, 1]);
      else add([0, 1, 0]);
    } else if (c === "*") { i += 1; }
    else if (/[A-Za-z_-]/.test(c)) { ident(); add([0, 0, 1]); }
    else if (c === '"' || c === "'") { i = skipString(selector, i); }
    else { i += 1; }
  }
  return sum;
}

function compare(a, b) {
  return a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
}

/** A rule's declarations as `[property, text]`, the text as written (`--x:1`, `color:red!important`). */
export function declarations(body) {
  return splitTop(body, ";").map(text => [text.slice(0, text.indexOf(":")).trim().toLowerCase(), text]);
}

// ── whose a rule is ──────────────────────────────────────────────────────────────────────────────
// What `app-shell.html` and `app-mount.js` (with `session-list.js`) name is the app's, and every other
// class or id is the view's: its cards, rows, code lines and tables are drawn by components.js and
// session-view.js, never written in the shell. The lists below are the app's names that a selector
// uses, sorted by what they are; the contract checks they still cover what the app names.

/** The app's own chrome, which the view never draws: the session list and its tree, the rail and its
 *  flyout, the arrangement strip and the section menu, the session filter, the brand, the drawer, its
 *  row over the list (#s705) and a wide phone's column, the session search layer (⌘K), the confirm layer (and the passcode field
 *  the app draws in it since stage 7), the toast, and the wrapper the web app is mounted in (#s551).
 *  `.primary` is the confirm layer's button: the
 *  view's own primary buttons are `.sv-primary`, a name the collaboration app does not style
 *  (#s438), so the view never draws `.primary`. The session list's names are in the two lists
 *  after this one (#s430 stage 3). */
export const APP_CHROME = Object.freeze([
  "#machinesHead", "#sidebarCollapse",
  ".app-mount",
  ".attention-count", ".attention-filter", ".attention-mini",
  ".brand",
  ".confirm-layer", ".dialog-actions", ".passcode-input", ".primary",
  ".drawer-handle", ".drawer-scrim", ".head-actions",
  ".nav", ".nav-tooltip", ".navbtn",
  ".result-clear", ".result-copy", ".result-forget", ".result-group", ".result-kind", ".result-line", ".result-machine-note", ".result-more", ".result-note", ".result-past", ".result-said", ".result-top", ".result-why",
  ".jump-cancel", ".jump-clear", ".search-input", ".search-layer", ".search-result", ".search-result-machine-stale", ".search-result-stale", ".search-results", ".searchbox",
  ".side-head", ".side-list-head", ".sidebar", ".sidebar-collapse", ".sidebar-mini", ".sidebar-mini-badge", ".sidebar-mini-button", ".sidebar-mini-separator", ".sidebar-resizer",
  ".toast",
  ".write-control", ".write-help", ".write-info", ".write-reason",
]);

/** The session list's own body, which hangs on its element `#sessionList` (#s430 stage 3): the tree,
 *  its rows and labels, the arrangement strip and the arranged sections, and the state chips; the
 *  element itself (`.session-list`), with the arrangement it carries (`sessions-flat`,
 *  `sessions-arranged`, on `#app` until stage 1) and its compact rows below 232px of its own width
 *  (`pl-max-w-231`, #s431 stage 2); and the head it draws its controls and the filter
 *  sheet in where its host places them nowhere (`.session-list-head`); and the empty line it draws in
 *  its tree (`.no-results`), which the app's session search (⌘K) draws too. Like the app's chrome, a
 *  rule naming one is not the view's. */
export const LIST_CHROME = Object.freeze([
  "#sessionList", ".session-list", ".session-list-head", ".pl-max-w-231",
  ".agent-label", ".agent-label-name", ".agent-monogram",
  ".arrange-strip", ".arrange-strip-box", ".arrange-strip-close", ".arrange-strip-detail", ".arrange-strip-more", ".arrange-strip-text",
  ".arranged-empty", ".arranged-group", ".arranged-head", ".arranged-label", ".arranged-rest", ".arranged-view",
  ".no-results",
  ".machine-stale",
  ".session-age", ".session-end", ".session-state", ".sessions-arranged", ".sessions-flat",
  ".tree", ".tree-action", ".tree-agent", ".tree-context", ".tree-empty-agents", ".tree-forks", ".tree-machine", ".tree-machine-empty", ".tree-machine-group", ".tree-machine-group-failed", ".tree-machine-group-stale", ".tree-machine-group-waiting", ".tree-machine-head", ".tree-machine-head-failed", ".tree-machine-head-stale", ".tree-machine-name", ".tree-machine-note", ".tree-machine-stale", ".tree-machines", ".tree-main", ".tree-needs", ".tree-needs-head", ".tree-project", ".tree-project-more", ".tree-row", ".tree-side", ".tree-title", ".tree-unlisted",
]);

/** The names of the list's body that the page also shows OUTSIDE `#sessionList`: the rows the rail's
 *  flyout draws in the page's body (an agent's projects and sessions, through the same functions the
 *  tree draws them with), and the empty line, which the flyout and the app's session search draw too.
 *  A rule naming only these (and shared words) is in both files: the app's copy styles them where
 *  they are shown, the list's in its element. The contract reads the
 *  flyout's functions and holds this list to what they draw. */
export const LIST_SHOWN_OUTSIDE = Object.freeze([
  ".agent-monogram", ".machine-stale", ".no-results",
  ".session-age", ".session-end", ".session-state",
  ".tree-action", ".tree-agent", ".tree-context", ".tree-forks", ".tree-machine", ".tree-machine-stale", ".tree-main", ".tree-needs", ".tree-needs-head", ".tree-project", ".tree-project-more", ".tree-row", ".tree-side", ".tree-title",
]);

/** What the list draws that the page shows outside `#sessionList` (#s430 stage 3): its head controls
 *  and the filter sheet, placed in the app's head; the filter's rail button and the agent marks,
 *  placed in the app's rail; and its floating layers, the rail's flyout and the section menu with
 *  its scrim. */
export const LIST_OUTSIDE = Object.freeze([
  "#collapseBtn", "#expandBtn", "#filterBtn",
  ".arrange-app", ".arrange-note", ".arrange-text",
  ".brand-icon", ".filter-mini",
  ".rail-flyout", ".rail-flyout-filter", ".rail-flyout-head", ".rail-flyout-tree",
  ".section-menu-name", ".section-view-menu", ".section-view-scrim",
  ".session-filter", ".session-filter-options", ".session-list-controls",
  ".sidebar-mini-agent", ".sidebar-mini-agents",
]);

/** The app's states, kept on `#app` (stage 5a's groups): its rail, the drawer and its one-row head
 *  (#s705), the nav's rows folded as the list scrolls (#s701), a wide phone's column, and the side a
 *  phone held sideways keeps its island on (#s702; the view reads its own, `pl-island-*`). A rule that reads one is the app placing or styling the
 *  view from outside, and stays the app's (stage 6 lays the view out by its own pane's size). */
export const APP_STATES = Object.freeze([
  ".mobile-detail", ".phone-column-off", ".sidebar-off", ".sidebar-tight", ".app-drawer", ".app-holding", ".drawer-one-row", ".nav-away", ".nav-sliding",
  ".island-left", ".island-right",
]);

/** Names the app's chrome and the view both draw: the glyph button, generic states and labels, and
 *  the popover rows the session filter borrows from the outline's menu. A rule that names only these
 *  (or no name at all: `button`, `*`) styles both, and is in both files. */
export const SHARED = Object.freeze([
  ".active", ".count", ".current", ".disabled", ".dragging", ".icon", ".iconbtn", ".label", ".mode-switch", ".navigator-options", ".on",
  ".project", ".scope-check", ".scope-count", ".scope-menu-action", ".scope-menu-divider", ".scope-menu-head", ".scope-menu-list", ".scope-option",
  ".selected", ".session", ".show", ".smallbtn",
]);

/** Common words the app draws as modifiers (on its rows, layers and hints) that the view does not
 *  draw today but may: like `SHARED`, they decide nothing alone. Beside a chrome name the rule is the
 *  app's (`.navbtn .hint`); beside a name of the view's it is the view's (`.process-row.warn`,
 *  `.transcript .kbd`); alone it is in both files (`.dim`). `.hint` is the app's ⌘K hint, and the
 *  view may never draw it: the collaboration app styles it (#s438), so ui.rs refuses it in
 *  session-view.css and the contract in the view's modules. */
export const COMMON = Object.freeze([
  ".arranged", ".dialog", ".dim", ".flat", ".hint", ".in-group", ".is-absent", ".is-hidden", ".is-member", ".is-side", ".kbd",
  ".production-open", ".sheet", ".warn",
]);

/** The classes the view's own element carries: its class and its state (stages 2 and 5a), and
 *  `sv-mounting` while it is being mounted (#s431 stage 1). The pane's `preview-off`, `preview-full`
 *  and `resizing` are copied onto `#app` as well, for the app's rules that still read them there. A
 *  rule led by one may style the view's element itself. */
export const ROOT_CLASSES = Object.freeze([
  ".session-view", ".composing", ".keyboard-up", ".outline-in-bar", ".pane-open", ".preview-full", ".preview-off", ".resizing", ".sv-mounting", ".wide", ".wrap-code",
]);

/** Custom properties a script writes on the page's root (`viewRoot.styleRoot()` or `page.html()`), or
 *  on the app's grid. The view's element must not declare them, or it would hide what was written
 *  above it. Tokens an `#app` rule declares are added to these by `deriveStylesheets`. */
export const SCRIPT_TOKENS = Object.freeze(["--preview", "--sidebar-user", "--phone-top", "--phone-bottom", "--phone-kb"]);

/** The attributes the page's `body` carries (page-head.html's, and native mode's mark), which no
 *  element of the view does: a selector led by one alone never matches under the view's element. */
export const PAGE_ATTRIBUTES = Object.freeze(["data-paired", "data-version", "data-mdrev", "data-contract", "data-shared-codex", "data-shared-reader-open"]);

/** What the view's element takes from a rule on the page's root: the properties that inherit. */
const INHERITED = new Set([
  "color", "color-scheme", "font", "font-family", "font-size", "font-style", "font-variant", "font-weight", "font-stretch",
  "font-feature-settings", "font-variation-settings", "line-height", "letter-spacing", "word-spacing", "text-size-adjust",
  "-webkit-text-size-adjust", "-webkit-font-smoothing", "-moz-osx-font-smoothing", "text-rendering", "caret-color", "accent-color",
]);
/** What stays the page's: the box of `html` and `body`. */
const PAGE_ONLY = new Set(["height", "min-height", "width", "margin", "padding", "overflow", "overflow-x", "overflow-y", "background", "background-color", "overscroll-behavior", "border", "position"]);

const VIEW_ROOT = ":where(#sessionView)";
const TYPE_WEIGHT = ":is(*,div)";
const CLASS_WEIGHT = ".session-view";
const NAME = /[.#]-?[A-Za-z_][A-Za-z0-9_-]*/g;

/** A compound naming the page around the view: its weight's stand-in on the view's element, and the
 *  conditions it carried. `null` for any other compound. */
function pageCompound(text) {
  let m;
  if ((m = /^:root(?![\w-])/.exec(text))) return { weight: CLASS_WEIGHT, conditions: text.slice(m[0].length) };
  if ((m = /^(html|body)(?![\w-])/.exec(text))) return { weight: TYPE_WEIGHT, conditions: text.slice(m[0].length) };
  if ((m = /^:where\(:root(\[[^\]]*\])\)$/.exec(text))) return { weight: "", conditions: `:where(${m[1]})` };
  if (/^\[data-theme[^\]]*\]$/.test(text)) return { weight: "", conditions: text };
  return null;
}

/** The conditions a page compound carried, as the view's element carries them: its theme and native
 *  mode's mark. Anything else cannot move, and stops the build. */
function movable(conditions, selector) {
  for (const piece of conditions.match(/\[[^\]]*\]|:not\(\[[^\]]*\]\)|:where\(\[[^\]]*\]\)|[^[:]+|:[^:]*/g) || []) {
    if (!/^(?::not\(|:where\()?\[(data-theme|data-shared-codex)(=[^\]]*)?\]\)?$/.test(piece)) {
      throw new Error(`session-view.css: \`${selector}\` reads the page around the view through \`${piece}\`, which the view's element does not carry`);
    }
  }
  return conditions;
}

// The view's decision reads the app's chrome and the list's together: none of it is the view's.
const CHROME_NAMES = new Set([...APP_CHROME, ...LIST_CHROME, ...LIST_OUTSIDE]);
const STATE_NAMES = new Set(APP_STATES);
const SHARED_NAMES = new Set([...SHARED, ...COMMON]);
const ROOT_NAMES = new Set(ROOT_CLASSES);
const namesIn = text => text.match(NAME) || [];
/** A compound without its `:not(…)` parts (two levels of parentheses inside, as the sources write). */
const withoutNot = text => text.replace(/:not\((?:[^()]|\((?:[^()]|\([^()]*\))*\))*\)/g, "");
// A pseudo-class whose argument is a list of alternatives.
const ALTERNATIVES = /:(?:is|where|matches|-webkit-any)\(((?:[^()]|\([^()]*\))*)\)/g;

/** Whether an app rule may still style an element of the view: it reads an app state on `#app` (or
 *  hangs on `#app`) and what it styles is no chrome of the app's. Such a rule stays in app-shell.css
 *  and reaches into the view from outside; `deriveStylesheets` checks it against the view's rules. */
function reachesIn(parts) {
  const subject = namesIn(withoutNot(parts[parts.length - 1].text));
  if (parts.length < 2 || subject.some(n => CHROME_NAMES.has(n) || n === "#app" || n === ".app")) return false;
  return parts.slice(0, -1).every(p => !namesIn(withoutNot(p.text)).some(n => CHROME_NAMES.has(n)));
}

/** Where one selector goes: `{kind, app, view}`, the app's copy as written (or null) and the view's
 *  selectors (none, one, or two where it may also match the view's own element). `root` marks a
 *  selector on the page's root, whose rule the view's element takes only in part. */
export function classify(selector) {
  const parts = compounds(selector);
  let weight = "";
  let conditions = "";
  let k = 0;
  for (; k < parts.length; k += 1) {
    const page = pageCompound(parts[k].text);
    if (!page) break;
    if (k > 0 && parts[k].comb !== " ") throw new Error(`session-view.css: \`${selector}\` is not a descendant of the page's root`);
    weight += page.weight;
    conditions += page.conditions;
  }
  const rest = parts.slice(k);
  if (rest.length && k > 0 && rest[0].comb !== " ") throw new Error(`session-view.css: \`${selector}\` names a child of the page's root`);
  const root = () => `${VIEW_ROOT}${weight}${movable(conditions, selector)}`;
  if (!rest.length) return { kind: "page root", app: selector, view: [root()], root: true };
  const lead = rest[0].text;
  const tail = rest.slice(1);
  // What follows the first compound, with its combinator: `" .x>.y"`.
  const tailText = tail.length ? joinCompounds([{ comb: "", text: "" }, ...tail]) : "";
  // Whether the first compound goes on to its siblings (`+`, `~`) rather than into itself.
  const sibling = tail.length > 0 && (tail[0].comb === "+" || tail[0].comb === "~");
  const notToSiblings = () => {
    if (sibling) throw new Error(`session-view.css: \`${selector}\` goes on from the view's element to its siblings, which are no part of the view`);
  };
  if (/^(#app|\.app)(?![\w-])/.test(lead)) return { kind: reachesIn(parts) ? "an app state on the view" : "the app's", app: selector, view: [] };
  if (lead === ".session-view" && !tail.length && !weight && !conditions) return { kind: "the app placing the view", app: selector, view: [] };
  if (lead === ".session-list" && !tail.length && !weight && !conditions) return { kind: "the app placing the list", app: selector, view: [] };
  if (lead.startsWith(":is(#sessionView,#app)")) {
    notToSiblings();
    return { kind: "both, through the shared hook", app: selector, view: [`#sessionView${weight}${movable(conditions, selector)}${lead.slice(":is(#sessionView,#app)".length)}${tailText}`] };
  }
  if (/^#sessionView(?![\w-])/.test(lead)) {
    notToSiblings();
    return { kind: "the view's, on #sessionView", app: null, view: [`#sessionView${weight}${movable(conditions, selector)}${lead.slice("#sessionView".length)}${tailText}`] };
  }
  // A lead that names no element, before a descendant, is a condition on an ancestor, which under
  // the view's element reads only the view's own elements. That is right for an attribute the view's
  // elements carry (`[data-nav-card="tasks"] .x`); for one the page's body carries, or a bare
  // pseudo-class that the page's root met as well (`:focus-within .x`), the rule would quietly match
  // less, or nothing (`[data-shared-codex] .composer`). Say what it means instead.
  if (tail.length && !/^[A-Za-z*]/.test(lead) && !namesIn(withoutNot(lead)).length) {
    const attributes = [...lead.matchAll(/\[([\w-]+)/g)].map(m => m[1]);
    if (!attributes.length || attributes.some(a => PAGE_ATTRIBUTES.includes(a))) {
      throw new Error(`session-view.css: \`${selector}\` leads with a condition the page around the view meets; hang it on a class or on #sessionView`);
    }
  }
  // The names that decide are those outside `:not()`: a rule for a view element that is not `.dim`
  // styles the view's element (`.turn:not(.dim)`).
  const own = rest.map(p => namesIn(withoutNot(p.text)));
  const names = [...new Set(own.flat())];
  const viewOwn = n => !CHROME_NAMES.has(n) && !STATE_NAMES.has(n) && !SHARED_NAMES.has(n) && !ROOT_NAMES.has(n) && n !== "#sessionView";
  for (const p of rest) {
    for (const [, list] of withoutNot(p.text).matchAll(ALTERNATIVES)) {
      const alt = splitTop(list).map(namesIn);
      if (alt.some(ns => ns.some(n => CHROME_NAMES.has(n))) && alt.some(ns => ns.some(viewOwn))) {
        throw new Error(`session-view.css: \`${selector}\` names the app's chrome and the view's elements as alternatives; write one rule for each`);
      }
    }
  }
  if (names.some(n => STATE_NAMES.has(n))) return { kind: reachesIn(rest) ? "an app state on the view" : "the app's", app: selector, view: [] };
  if (names.some(n => CHROME_NAMES.has(n))) return { kind: "the app's", app: selector, view: [] };
  const view = names.filter(viewOwn);
  // The view's copy: under the view's element, and on it too where the first compound may be it.
  const onRoot = lead.startsWith("*") || namesIn(withoutNot(lead)).some(n => ROOT_NAMES.has(n));
  if (onRoot && /^[A-Za-z]/.test(lead)) throw new Error(`session-view.css: \`${selector}\` leads with a type and a class the view's element carries`);
  if (onRoot && sibling) throw new Error(`session-view.css: \`${selector}\` goes on from what may be the view's element to its siblings, which are no part of the view`);
  const under = `${root()} ${joinCompounds(rest)}`;
  const selectors = onRoot ? [`${root()}${lead.replace(/^\*/, "")}${tailText}`, under] : [under];
  if (!view.length) return { kind: "both: no name of the view's own", app: selector, view: selectors };
  return { kind: "the view's", app: null, view: selectors };
}

// ── the list's decision (#s430 stage 3) ───────────────────────────────────────────────────────────

/** The view's own track widths, which the page's root declares beside the shared tokens (#s431 stage 2,
 *  design/pane-layout.md): nothing the list draws reads them, and the list's copies stood under the
 *  window's width queries, so its element takes none of them. */
export const VIEW_TRACKS = Object.freeze(new Set(["--navigator"]));
const LIST_ROOT = ":where(#sessionList)";
const LIST_CLASS_WEIGHT = ".session-list";
/** The classes the list's element carries: its class and its arrangement. A rule led by one may style
 *  the list's element itself. */
export const LIST_ROOT_CLASSES = Object.freeze([".session-list", ".sessions-flat", ".sessions-arranged", ".pl-max-w-231"]);
const LIST_NAMES = new Set([...LIST_CHROME, ...LIST_OUTSIDE]);
const LIST_PLACED = new Set(LIST_OUTSIDE);
const LIST_INSIDE = new Set(LIST_CHROME.filter(n => !LIST_SHOWN_OUTSIDE.includes(n)));
const LIST_ROOT_NAMES = new Set(LIST_ROOT_CLASSES);
const APP_NAMES = new Set([...APP_CHROME, "#app", ".app", "#sessionView"]);

/** The conditions a page compound carried, as the list's element carries them: its theme. Anything
 *  else cannot move, and stops the build. */
function listMovable(conditions, selector) {
  for (const piece of conditions.match(/\[[^\]]*\]|:not\(\[[^\]]*\]\)|:where\(\[[^\]]*\]\)|[^[:]+|:[^:]*/g) || []) {
    if (!/^(?::not\(|:where\()?\[data-theme(=[^\]]*)?\]\)?$/.test(piece)) {
      throw new Error(`session-list.css: \`${selector}\` reads the page around the list through \`${piece}\`, which the list's element does not carry`);
    }
  }
  return conditions;
}

/** Where one selector goes for the list: `{kind, list, keepApp}`, the list's selectors (none, one,
 *  or two where it may also match the list's own element) and whether the app's file keeps its copy
 *  (where it had one). `root` marks a selector on the page's root, whose rule the list's element takes
 *  only in part; `sidebar` one on the sidebar alone, whose tokens it takes. */
export function classifyList(selector) {
  const parts = compounds(selector);
  let weight = "";
  let conditions = "";
  let k = 0;
  for (; k < parts.length; k += 1) {
    const page = pageCompound(parts[k].text);
    if (!page) break;
    weight += page.weight === CLASS_WEIGHT ? LIST_CLASS_WEIGHT : page.weight;
    conditions += page.conditions;
  }
  const rest = parts.slice(k);
  const root = () => `${LIST_ROOT}${weight}${listMovable(conditions, selector)}`;
  const none = kind => ({ kind, list: [], keepApp: true });
  if (!rest.length) return { kind: "page root", list: [root()], keepApp: true, root: true };
  const lead = rest[0].text;
  const tail = rest.slice(1);
  const tailText = tail.length ? joinCompounds([{ comb: "", text: "" }, ...tail]) : "";
  const sibling = tail.length > 0 && (tail[0].comb === "+" || tail[0].comb === "~");
  // The sidebar's own tokens, which the list's rows read from the element they sit in: on the list's
  // element, the sidebar's class stood in for by the list's.
  if (rest.length === 1 && lead === ".sidebar") return { kind: "the sidebar's tokens", list: [`${LIST_ROOT}${weight}${LIST_CLASS_WEIGHT}${listMovable(conditions, selector)}`], keepApp: true, sidebar: true };
  if (/^(#app|\.app)(?![\w-])/.test(lead) || lead.startsWith(":is(#sessionView,#app)") || /^#sessionView(?![\w-])/.test(lead)) return none("not the list's");
  if (lead === ".session-list" && !tail.length && !weight && !conditions) return none("the app placing the list");
  if (/^#sessionList(?![\w-])/.test(lead)) {
    if (sibling) throw new Error(`session-list.css: \`${selector}\` goes on from the list's element to its siblings, which are no part of the list`);
    return { kind: "the list's, on #sessionList", list: [`#sessionList${weight}${listMovable(conditions, selector)}${lead.slice("#sessionList".length)}${tailText}`], keepApp: false };
  }
  const names = [...new Set(rest.flatMap(p => namesIn(withoutNot(p.text))))];
  if (names.some(n => STATE_NAMES.has(n) || APP_NAMES.has(n))) return none("the app's");
  // Beside a name of the list's, any other word is a modifier of what the list draws (a state chip's
  // tone, `.busy`, `.wait`); without one, a name of the view's own (or of the view's element's state)
  // is no rule of the list's.
  const own = names.filter(n => LIST_NAMES.has(n));
  if (!own.length && names.some(n => !SHARED_NAMES.has(n))) return none("not the list's");
  for (const p of rest) {
    for (const [, list] of withoutNot(p.text).matchAll(ALTERNATIVES)) {
      const alt = splitTop(list).map(namesIn);
      if (alt.some(ns => ns.some(n => LIST_NAMES.has(n))) && alt.some(ns => ns.some(n => APP_NAMES.has(n) || STATE_NAMES.has(n)))) {
        throw new Error(`session-list.css: \`${selector}\` names the list's and the app's chrome as alternatives; write one rule for each`);
      }
    }
  }
  const onRoot = lead.startsWith("*") || namesIn(withoutNot(lead)).some(n => LIST_ROOT_NAMES.has(n));
  if (onRoot && /^[A-Za-z]/.test(lead)) throw new Error(`session-list.css: \`${selector}\` leads with a type and a class the list's element carries`);
  if (onRoot && sibling) throw new Error(`session-list.css: \`${selector}\` goes on from what may be the list's element to its siblings, which are no part of the list`);
  const under = `${root()} ${joinCompounds(rest)}`;
  const list = onRoot ? [`${root()}${lead.replace(/^\*/, "")}${tailText}`, under] : [under];
  if (!own.length) return { kind: "both: no name of the list's own", list, keepApp: true };
  if (own.some(n => LIST_PLACED.has(n))) return { kind: "both: the list's parts the app places", list, keepApp: true };
  if (own.some(n => LIST_INSIDE.has(n))) return { kind: "the list's", list, keepApp: false };
  return { kind: "both: the list's, shown outside it", list, keepApp: true };
}

// ── the three stylesheets ─────────────────────────────────────────────────────────────────────────

/** The reset (stage 5b): what a host's page may leave at the browser's defaults or set otherwise,
 *  pinned under the view's element as the app's page has it. The page's own rules give most of it,
 *  and they come along by the derivation: `*{box-sizing}` (here on the view's element and all within
 *  it), `button,input,textarea{font:inherit;color:inherit}` and `button{border:0}`. This adds a
 *  `select` beside them, and a `code` as the browser draws it, so a host's own rules for those
 *  reach nothing of the view's. First in the file, so every rule of the view's wins over it; each
 *  value is what the app's page already computes, so nothing in it changes. A button's background
 *  is not pinned: five of the view's buttons keep the browser's own (`#tasksBtn`, `#agentsBtn`, a
 *  phone pane's close, the dock's ✎ and its search's ✕; measured). */
const RESET = [
  ":where(#sessionView) select{font:inherit;color:inherit}",
  ":where(#sessionView) code{font-family:monospace;color:inherit;background:transparent;border:0}",
];

/** #s431 stage 2 (design/pane-layout.md, "The rewrite of the styles"). A view rule under a `@media`
 *  with a SIZE feature is gated instead by classes the layout module (pane-layout.js) sets on the
 *  view's element, since the view is laid out by its own box (the owner's ruling, #s461): a width
 *  feature reads the width the bands read, a height feature the view's height, and a pointer feature
 *  in the same query the screen's, mirrored as a class. Each feature becomes one class. */
const MEDIA_FEATURES = [
  [/^\(max-width:(\d+)px\)$/, n => `pl-max-w-${n}`, true],
  [/^\(min-width:(\d+)px\)$/, n => `pl-min-w-${n}`, true],
  [/^\(max-height:(\d+)px\)$/, n => `pl-max-h-${n}`, true],
  [/^\(min-height:(\d+)px\)$/, n => `pl-min-h-${n}`, true],
  [/^\(pointer:coarse\)$/, () => "pl-coarse", false],
  [/^\(pointer:fine\)$/, () => "pl-fine", false],
];

/** A `@media` prelude with a size feature as its alternatives, each the classes that must all be
 *  set (`[["pl-max-w-760"], ["pl-coarse", "pl-max-h-500"]]`); `null` for any other prelude, which
 *  stays a `@media`. A size query with anything the table does not read (a media type, `not`, a
 *  feature of another kind) stops the derivation rather than guess what it meant. */
export function sizeGate(prelude) {
  const m = /^@media\b\s*([\s\S]*)$/.exec(prelude.trim());
  if (!m) return null;
  const queries = splitTop(m[1]).map(query => {
    const features = (query.match(/\([^()]*\)/g) || []).map(f => f.replace(/\s+/g, ""));
    const rest = query.replace(/\([^()]*\)/g, " ").replace(/\band\b/g, " ").trim();
    return { query: query.trim(), features, rest };
  });
  const sized = f => MEDIA_FEATURES.some(([re, , size]) => size && re.test(f));
  if (!queries.some(q => q.features.some(sized))) return null;
  return queries.map(q => {
    if (q.rest) throw new Error(`session-view.css: \`${prelude}\` has a size feature and \`${q.rest}\`, which the view's classes cannot say`);
    if (!q.features.length) throw new Error(`session-view.css: \`${prelude}\` has an empty query`);
    return q.features.map(f => {
      const row = MEDIA_FEATURES.find(([re]) => re.test(f));
      if (!row) throw new Error(`session-view.css: \`${prelude}\` has a size feature and \`${f}\`, which the view's classes cannot say; add it to MEDIA_FEATURES and to pane-layout.js`);
      return row[1](row[0].exec(f)[1]);
    });
  });
}

/** #s431 stage 3 (design/pane-layout.md, "The owner's order"). What two bands decided about the view's
 *  parts, the owner's order decides now (`arrangeView` in pane-layout.js), so the rules for those parts
 *  read the order's classes instead:
 *
 *  - **The pane's mode.** A rule under `(max-width:1180px)` for the right pane, its resizer, the
 *    session card's edge or the view's own grid reads `pl-pane-over` in that band's place. The module
 *    sets it wherever the band held (a view of 880px or less is too narrow for the pane as a column),
 *    and also wherever the pane cannot be a column beside the session at `M` (881–970px).
 *  - **The outline's layout.** A rule under a band of 1180 or 900px for the outline's track, its
 *    overlay, the glyphs' column or the outline's toggle is the phone reader's alone: `pl-phone` joins
 *    each of its alternatives, so the phone keeps every rule it had. On a desktop the outline is open at
 *    its 290px track, or its glyphs are in their 68px column or the top bar, wherever the order puts
 *    them, which the base rules draw.
 *
 *  Any other rule keeps its band. */
const PANE_PARTS = /^(?:\.preview|\.resizer)$/;
const OUTLINE_PARTS = /^(?:\.sv-session-main|\.session-navigator|\.outline-rail|\.navigator-toggle)$/;
export const ARRANGED = Object.freeze({ pane: "pl-pane-over", outline: "pl-phone" });
export function arrangedGate(sel, alternatives, body = "") {
  const parts = compounds(sel);
  const subject = parts[parts.length - 1].text;
  const classes = (subject.match(/\.[\w-]+/g) || []);
  const bare = withoutNot(subject).replace(/^:where\(#sessionView\)/, "");
  const parent = parts.length > 1 ? withoutNot(parts[parts.length - 2].text) : "";
  const pane = classes.some(name => PANE_PARTS.test(name)) || bare === ".workspace" || /^#sessionView(?:\.preview-off)?$/.test(subject);
  // The outline's width, a token on the view's element: its narrower values are the phone reader's, so
  // the desktop's outline is the 290px `arrangeView` reckons with at every width.
  const token = /^:where\(#sessionView\)\.session-view$/.test(sel) && /^\s*--navigator\s*:[^;]*;?\s*$/.test(body);
  const outline = token || classes.some(name => OUTLINE_PARTS.test(name)) || (bare === ".transcript" && parts[parts.length - 1].comb.trim() === ">" && /\.sv-session-main$/.test(parent));
  if (pane && alternatives.some(set => set.includes("pl-max-w-1180"))) {
    return { kind: "pane", alternatives: alternatives.map(set => set.map(name => (name === "pl-max-w-1180" ? ARRANGED.pane : name))) };
  }
  if (outline && alternatives.some(set => set.some(name => /^pl-max-w-(?:1180|900)$/.test(name)))) {
    return { kind: "outline", alternatives: alternatives.map(set => (set.some(name => /^pl-max-w-(?:1180|900)$/.test(name)) ? [...set, ARRANGED.outline] : set)) };
  }
  return null;
}

/** #s431 stage 3 (design/pane-layout.md, "The owner's order"). The app lays out its list by the order
 *  (`arrangeApp`, set on `#app` by app-mount.js), so the app's rules under the phone's window query read
 *  what the order decided instead of the window:
 *
 *  - **The drawer.** A rule for the list's parts, its handle and scrim, or the app's grid stands where
 *    the list is the drawer, `#app.app-drawer`: below 554px with a mouse, a touch window too narrow to
 *    keep the view wider than 760px beside the rail, and a phone held sideways.
 *  - **The phone reader.** A rule for the view's parts the app's file styles (the outline's sheets,
 *    the task card, the toast above the dock, the jump-to's height, the inputs a phone's keyboard would zoom into) stands
 *    where the view is the phone reader (`#sessionView.pl-phone`), which the app says on the page's root
 *    (`view-phone`, app-mount.js): asked by a `:has()`, a rule that ends in a bare `button` or `input` made
 *    any text change restyle every one of them on the page (#s1245).
 *  - The desktop's complement, `(min-width:761px) and …`, stands where the list is not the drawer, and
 *    the demo's rail-off rules at `(max-width:700px)`, which hid the rail, go: the order keeps the
 *    rail wherever it puts it.
 *
 *  Every gate is a `:where()`, so a selector weighs what it did. Any other query of the app's keeps it
 *  (`APP_KEPT_QUERIES`, which the contract holds the file to). */
const squeeze = prelude => prelude.replace(/\s+/g, "");
const APP_QUERIES = new Map([
  ["@media(max-width:760px),(pointer:coarse)and(max-height:500px)", { mode: "phone" }],
  ["@media(max-width:760px)and(hover:hover)", { mode: "phone", residual: "@media(hover:hover)" }],
  ["@media(min-width:761px)and(min-height:501px),(min-width:761px)and(pointer:fine)", { mode: "listed" }],
  ["@media(max-width:700px)", { mode: "dropped" }],
]);
/** The width queries the app's file keeps, each for a reason the order does not decide: the pane's
 *  overlay band, whose list swaps without a glide (`#app{transition:none}`) and whose grid keeps two
 *  tracks; the outline's token on the page's root, which the view's element redeclares; and a wide
 *  phone held sideways, whose column is the phone's own. */
export const APP_KEPT_QUERIES = Object.freeze(["@media(max-width:1180px)", "@media(max-width:900px)", "@media(pointer:coarse)and(max-height:500px)and(min-width:900px)"]);
const DRAWER_PART = /(?:\.sidebar|\.side-head|\.side-list-head|#machinesHead|#machinesBtn|\.tree-row|\.tree|\.drawer-scrim|\.drawer-handle|\.sidebar-mini|\.sidebar-resizer|#sidebarCollapse|\.section-view-scrim|\.section-view-menu|\.session-filter-options)(?![\w-])/;
const APP_GRID = /^(?:\.app|#app)(?:\.preview-off)?$/;
const PHONE_VIEW_PART = /(?:\.navigator-options|\.toast|\.search-layer)(?![\w-])|^(?:input|textarea|select)(?![\w-])|\s(?:button)$/;
export const APP_ARRANGED = Object.freeze({ drawer: "#app.app-drawer", listed: "#app:not(.app-drawer)", phone: ":root.view-phone" });
export function appGate(sel, mode, body = "") {
  if (mode === "dropped") return { kind: "dropped" };
  const parts = compounds(sel);
  const first = parts[0].text;
  const subject = withoutNot(parts[parts.length - 1].text);
  const declares = declarations(body).map(([prop]) => prop);
  let kind;
  if (mode === "listed") kind = "listed";
  else if (DRAWER_PART.test(sel) || APP_GRID.test(subject) || (/^:root$/.test(first) && parts.length === 1 && declares.every(prop => prop === "--sidebar"))) kind = "drawer";
  else if (PHONE_VIEW_PART.test(sel)) kind = "phone";
  else throw new Error(`app-shell.css: \`${sel}\` stands under the phone's window query; say in DRAWER_PART or PHONE_VIEW_PART whether the drawer or the phone reader decides it`);
  const cond = APP_ARRANGED[kind];
  const onApp = kind === "drawer" ? ".app-drawer" : ":not(.app-drawer)";
  let written;
  if (/^(?::root|html)(?![\w-])/.test(first)) written = joinCompounds([{ ...parts[0], text: `${first}:where(${kind === "phone" ? ".view-phone" : `:has(${cond})`})` }, ...parts.slice(1)]);
  else if (kind !== "phone" && /^(?:#app|\.app)(?![\w-])/.test(first)) written = joinCompounds([{ ...parts[0], text: `${first}:where(${onApp})` }, ...parts.slice(1)]);
  else written = `:where(${cond}) ${sel}`;
  if (compare(specificity(sel), specificity(written))) throw new Error(`app-shell.css: \`${written}\` weighs ${specificity(written)} where \`${sel}\` weighed ${specificity(sel)}`);
  return { kind, written };
}

/** A view selector, which starts at the view's element, gated by a size query's alternatives: the
 *  classes go on that element inside `:where()`, so the selector weighs what it did. */
/** A selector led by `.app` with only the pane's states the view's element carries too (`preview-off`,
 *  `preview-full`, `resizing`, each plain or under `:not()`), as the view's: `.session-view` in the
 *  app's place, weighing what it did. Anything else is no such selector (null). */
export function carriedState(sel) {
  const parts = compounds(sel);
  const m = /^\.app((?::not\(\.[\w-]+\)|\.[\w-]+)+)$/.exec(parts[0].text);
  if (!m || parts.length < 2) return null;
  const states = [...m[1].matchAll(/\.([\w-]+)/g)].map(x => `.${x[1]}`);
  if (!states.every(name => [".preview-off", ".preview-full", ".resizing"].includes(name))) return null;
  return `${VIEW_ROOT}.session-view${m[1]}${joinCompounds([{ comb: "", text: "" }, ...parts.slice(1)])}`;
}

export function gateSelector(sel, alternatives) {
  const sets = alternatives.map(classes => classes.map(c => `.${c}`).join(""));
  if (sel.startsWith(VIEW_ROOT)) {
    const condition = sets.length === 1 ? sets[0] : `:is(${sets.join(",")})`;
    return `:where(#sessionView${condition})${sel.slice(VIEW_ROOT.length)}`;
  }
  const at = /^#sessionView(?![\w-])/.exec(sel);
  if (at) return `#sessionView:where(${sets.join(",")})${sel.slice(at[0].length)}`;
  throw new Error(`session-view.css: \`${sel}\` does not start at the view's element, so its size query cannot be read from the view's classes`);
}

const HEADER = {
  view: `/* Generated by scripts/extract-agent-monitor-demo.mjs from reference.css and production.css (#s429
   stage 5b, design/session-view-component.md). Never hand-edit: change a source and run the script.
   The session view's styles: every rule hangs on the view's element, #sessionView. The prefix
   :where(#sessionView) weighs nothing; where a source named the page's root, .session-view stands for
   :root and :is(*,div) for html or body, each weighing what it replaces, so every rule keeps its
   weight exactly. Its keyframes are named sv-<name>, so a host's of the same name cannot meet them.
   A rule a source wrote under a size query reads the classes pane-layout.js sets on the view's
   element instead (pl-max-w-1180 for (max-width:1180px), #s431 stage 2), so the view is laid out by
   its own box, not the window; each class sits inside :where(), weighing nothing.
   A window unit's :first-child is the session's first unit, the one with no data-prev-type, and its
   :last-child the last, with no data-next-type (#s911), each inside :where(), weighing nothing.
   The first two rules are the reset, for what a host's page leaves at the browser's defaults. The
   app shell loads app-shell.css first and this after it. */
`,
  list: `/* Generated by scripts/extract-agent-monitor-demo.mjs from reference.css and production.css (#s430
   stage 3, design/session-list-component.md). Never hand-edit: change a source and run the script.
   The session list's styles: every rule hangs on the list's element, #sessionList. The prefix
   :where(#sessionList) weighs nothing; where a source named the page's root, .session-list stands for
   :root and :is(*,div) for html or body, and for the sidebar, whose tokens the list's rows read, each
   weighing what it replaces, so every rule keeps its weight exactly. Its keyframes are named
   sl-<name>. The rules for what the list shows outside its element (the rail's flyout's rows, its
   placed parts) and those with no name of its own are in app-shell.css too, which loads before this;
   session-view.css loads after it. */
`,
  app: `/* Generated by scripts/extract-agent-monitor-demo.mjs from reference.css and production.css (#s429
   stage 5b, design/session-view-component.md). Never hand-edit: change a source and run the script.
   The app shell's own styles: its chrome, the rules that read an app state on #app, and the page's.
   A rule that styles both the app and the session list is in session-list.css too, and one that
   styles both the app and the view in session-view.css, which load after this, in that order; the
   list's own body is in session-list.css alone (#s430 stage 3). The demo's rules naming the tree as
   the sidebar's child go on through the session list's element, .sidebar>:where(.session-list)>.tree,
   weighing what they did. */
`,
};

/** Derive `{view, list, app}`, the text of `session-view.css`, `session-list.css` and `app-shell.css`,
 *  and what was decided (`report`), from the texts of reference.css and production.css. */
export function deriveStylesheets({ reference, production }) {
  const sources = [parseCss(stripComments(reference)), parseCss(stripComments(production))];
  // `listChild`: the app's selectors that go on through the list's element (below), as written.
  // `list`: the list's decisions, kept apart so the view's report reads as it did.
  const report = {
    kinds: {}, keyframes: { view: [], list: [], app: [] }, reachIn: [], rootDeclarations: [], ties: [], listChild: [], unitEdges: [], arranged: [], appArranged: [],
    list: { kinds: {}, rootDeclarations: [], ties: [], left: [] },
  };
  // The one rewrite the app's file takes (#s430 stage 3): the tree is a child of the list's element,
  // `#sessionList.session-list`, which is the sidebar's child and draws no box in the app. A selector
  // naming the tree as the sidebar's child (the demo's own, which reference.css keeps exactly) goes on
  // through that element, `:where()` so it weighs what it did. production.css writes it so itself.
  const appSelector = sel => {
    const out = sel.replace(/\.sidebar>\.tree(?![\w-])/g, ".sidebar>:where(.session-list)>.tree");
    if (out === sel) return sel;
    if (compare(specificity(sel), specificity(out))) throw new Error(`app-shell.css: \`${out}\` weighs ${specificity(out)} where \`${sel}\` weighed ${specificity(sel)}`);
    report.listChild.push(out);
    return out;
  };
  // And in every one of them `.app` is the app's own element, `#app`, and no other (#s1358). The pane
  // holds a guest whose root is a `.app` too (mdrev's), inside `#app`, and the demo's dark ground for
  // the app outranked the guest's own rules there: every document in the pane lay on the window's
  // gradient. `:where()`, so each weighs what it did.
  const ownApp = sel => {
    const out = sel.replace(/\.app(?![\w-])/g, ".app:where(#app)");
    if (compare(specificity(sel), specificity(out))) throw new Error(`app-shell.css: \`${out}\` weighs ${specificity(out)} where \`${sel}\` weighed ${specificity(sel)}`);
    return out;
  };
  // The one rewrite the view's file takes (#s911). The transcript is the virtual window's units, each
  // a `.turn` or a `.process-surface` at its root, and the window mounts a run of them: a rule keyed
  // on where a unit stands among its MOUNTED siblings measures it at the window's edge otherwise than
  // in place, while the engine's sums take a height to be the unit's own (#201). The demo's
  // `.turn:first-child` (8px of top padding for the transcript's first turn, against `.turn`'s 18)
  // left a peer card that the window started at 10px short of its height in place, so the window
  // around an anchor, walked by those heights, took in the unit above the card and dropped it again
  // on every scroll event: Hong's Mac app flashed there and would not scroll on. So in a compound
  // naming a unit, `:first-child` is the session's first unit, the one `stampNeighbours` gives no
  // `data-prev-type`, and `:last-child` its last, with no `data-next-type`; `:where()`, so each weighs
  // what it did. An element of those classes outside the window carries neither stamp and matches as
  // written.
  const viewSelector = sel => {
    if (!/:(first|last)-child(?![\w-])/.test(sel)) return sel;
    let changed = false;
    const parts = compounds(sel).map(part => {
      if (!/\.(turn|process-surface)(?![\w-])/.test(withoutNot(part.text))) return part;
      const text = part.text
        .replace(/:first-child(?![\w-])/g, ":first-child:where(:not([data-prev-type]))")
        .replace(/:last-child(?![\w-])/g, ":last-child:where(:not([data-next-type]))");
      if (text === part.text) return part;
      changed = true;
      return { ...part, text };
    });
    if (!changed) return sel;
    const out = joinCompounds(parts);
    if (compare(specificity(sel), specificity(out))) throw new Error(`session-view.css: \`${out}\` weighs ${specificity(out)} where \`${sel}\` weighed ${specificity(sel)}`);
    report.unitEdges.push(out);
    return out;
  };
  const count = kind => { report.kinds[kind] = (report.kinds[kind] || 0) + 1; };
  const countList = kind => { report.list.kinds[kind] = (report.list.kinds[kind] || 0) + 1; };
  // Every selector in source order: where it went, its weight, what it styles and with what.
  const ledger = [];

  // Tokens an `#app` rule declares stay the app's (the grid's `--sidebar`, the reading properties).
  // What a rule on the sidebar declares (the list's element is its child): its own tokens, which the
  // list's element takes a copy of, from a rule on the sidebar alone and nowhere else.
  const pageTokens = new Set(SCRIPT_TOKENS);
  const appDeclared = new Set();
  const sidebarDeclared = new Set();
  const sidebarTokens = new Set();
  const visit = (nodes, fn) => { for (const node of nodes) { if (node.kind === "group") visit(node.children, fn); else if (node.kind === "rule") fn(node); } };
  for (const nodes of sources) visit(nodes, rule => {
    for (const sel of splitTop(rule.prelude)) {
      const parts = compounds(sel);
      const subject = parts[parts.length - 1].text;
      if (/^(#app|\.app)(?![\w-])/.test(subject)) for (const [prop] of declarations(rule.body)) { appDeclared.add(prop); if (prop.startsWith("--")) pageTokens.add(prop); }
      if (/^\.sidebar(?![\w-])/.test(subject)) {
        const alone = classifyList(sel).sidebar;
        for (const [prop, text] of declarations(rule.body)) {
          sidebarDeclared.add(prop);
          if (!prop.startsWith("--")) continue;
          if (!alone) throw new Error(`session-list.css: \`${sel}\` declares \`${text}\` on the sidebar; the list's element takes the sidebar's tokens only from a rule on the sidebar alone`);
          sidebarTokens.add(prop);
        }
      }
    }
  });
  const varNames = text => [...text.matchAll(/var\(\s*(--[\w-]+)/g)].map(m => m[1]);

  const rootProps = new Map(); // property → [{spec, element}] on the view's element
  const listRootProps = new Set(); // what the list's element takes from the page's root
  // `gate`: the size query the rules stand under, as sizeGate's alternatives. Their view copies are
  // gated by the view's classes and stand in the group's place, in source order; the list's and the
  // app's keep the query.
  const layoutClasses = new Set();
  const sizeQueries = new Map(); // each size query the view's rules stood under → its alternatives
  const emit = (nodes, depth, gate, appQuery = null) => {
    const out = { view: [], list: [], app: [], appFree: [] };
    for (const node of nodes) {
      if (node.kind === "group") {
        // A query the classes cannot say matters only where the view has rules under it.
        let alternatives = null;
        let refused = null;
        try { alternatives = sizeGate(node.prelude); } catch (error) { refused = error; }
        const ordered = APP_QUERIES.get(squeeze(node.prelude)) || null;
        if (ordered && appQuery) throw new Error(`app-shell.css: \`${node.prelude}\` stands inside another group`);
        const inner = emit(node.children, depth + 1, gate || alternatives, appQuery || ordered);
        if (inner.list.length) out.list.push(`${node.prelude}{`, ...inner.list, "}");
        if (ordered) {
          // The app's rules under a query of the order are written free of it, gated by what the order
          // decided (`appGate`), in their place.
          if (inner.app.length) throw new Error(`app-shell.css: \`${node.prelude}\` kept rules the order should gate`);
          if (inner.appFree.length) out.app.push(...(ordered.residual ? [`${ordered.residual}{`, ...inner.appFree, "}"] : inner.appFree));
        } else {
          if (inner.app.length) out.app.push(`${node.prelude}{`, ...inner.app, "}");
          if (inner.appFree.length) throw new Error(`app-shell.css: \`${node.prelude}\` holds a query of the order`);
        }
        if (!inner.view.length) continue;
        if (refused) throw refused;
        if (gate) throw new Error(`session-view.css: \`${node.prelude}\` stands inside a size query; the view's classes cannot nest`);
        if (alternatives && depth > 0) throw new Error(`session-view.css: the size query \`${node.prelude}\` stands inside another group`);
        if (/^@supports\b/.test(node.prelude)) throw new Error(`session-view.css: \`${node.prelude}\` holds rules of the view's; say how the view reads it`);
        if (alternatives) {
          for (const classes of alternatives) for (const name of classes) layoutClasses.add(name);
          sizeQueries.set(node.prelude, alternatives);
          out.view.push(...inner.view);
        } else out.view.push(`${node.prelude}{`, ...inner.view, "}");
      } else if (node.kind === "at") {
        if (gate) throw new Error(`session-view.css: \`${node.prelude}\` stands inside a size query, which the view's classes cannot gate`);
        out.app.push(node.body === null ? `${node.prelude};` : `${node.prelude}{${node.body}}`);
        out.view.push({ keyframes: node });
        out.list.push({ keyframes: node });
      } else {
        const viewPlain = [];
        const viewRoot = [];
        const listPlain = [];
        const listRoot = [];
        const listSidebar = [];
        const app = [];
        const appGated = new Map(); // what the order gates each by → the selectors, in order
        for (const sel of splitTop(node.prelude)) {
          let decision = classify(sel);
          // An app state on the view under a size query, where the state is one the view's element
          // carries itself (the pane's): it moves into the view, gated by the view's classes, so the
          // window and the view's own size never both decide it (#s431 stage 2). Only the demo's
          // overlaid pane, `.app:not(.preview-off) .preview` at (max-width:1180px), is one.
          if (decision.kind === "an app state on the view" && gate) {
            const moved = carriedState(sel);
            if (moved) decision = { kind: "a pane state the view carries, under a size query", app: null, view: [moved] };
          }
          const listDecision = classifyList(sel);
          count(decision.kind);
          countList(listDecision.kind);
          const parts = compounds(sel);
          const ancestors = parts.slice(0, -1).flatMap(p => namesIn(withoutNot(p.text)));
          ledger.push({
            sel, kind: decision.kind, spec: specificity(sel), subject: namesIn(withoutNot(parts[parts.length - 1].text)), ancestors,
            props: declarations(node.body).map(([prop]) => prop), view: decision.view.length > 0,
            list: listDecision.list.length > 0, appOnly: !!decision.app && !listDecision.list.length,
          });
          if (decision.kind === "an app state on the view") report.reachIn.push(sel);
          if (decision.app && listDecision.keepApp && appQuery) {
            const arranged = appGate(appSelector(decision.app), appQuery.mode, node.body);
            const gated = { kind: arranged.kind, written: arranged.written && ownApp(arranged.written) };
            report.appArranged.push({ kind: gated.kind, sel: gated.written || sel });
            if (gated.written) appGated.set(gated.kind, [...(appGated.get(gated.kind) || []), gated.written]);
          } else if (decision.app && listDecision.keepApp) app.push(ownApp(appSelector(decision.app)));
          else if (decision.app) report.list.left.push(sel);
          for (const placed of decision.view) {
            const moved = viewSelector(placed);
            const arranged = gate ? arrangedGate(moved, gate, node.body) : null;
            const written = gate ? gateSelector(moved, arranged ? arranged.alternatives : gate) : moved;
            if (arranged) report.arranged.push({ kind: arranged.kind, sel: written });
            const before = specificity(sel);
            const now = specificity(written);
            if (compare(before, now)) throw new Error(`session-view.css: \`${written}\` weighs ${now} where \`${sel}\` weighed ${before}`);
            (decision.root ? viewRoot : viewPlain).push(written);
            if (decision.root) {
              const element = /(^|\s)body(?![\w-])/.test(sel) ? "body" : "html";
              for (const [prop] of declarations(node.body)) {
                if (!rootProps.has(prop)) rootProps.set(prop, []);
                rootProps.get(prop).push({ spec: before, element, sel });
              }
            }
          }
          for (const written of listDecision.list) {
            const before = specificity(sel);
            const now = specificity(written);
            if (compare(before, now)) throw new Error(`session-list.css: \`${written}\` weighs ${now} where \`${sel}\` weighed ${before}`);
            (listDecision.root ? listRoot : listDecision.sidebar ? listSidebar : listPlain).push(written);
          }
        }
        if (app.length) out.app.push(`${app.join(",")}{${node.body}}`);
        for (const sels of appGated.values()) out.appFree.push(`${sels.join(",")}{${node.body}}`);
        if (viewPlain.length) out.view.push(`${viewPlain.join(",")}{${node.body}}`);
        if (viewRoot.length) {
          const kept = declarations(node.body).filter(([prop, text]) => {
            if (prop.startsWith("--")) return !pageTokens.has(prop);
            if (INHERITED.has(prop)) return true;
            if (PAGE_ONLY.has(prop)) return false;
            throw new Error(`session-view.css: \`${node.prelude}\` declares \`${text}\` on the page's root; say in INHERITED or PAGE_ONLY whether the view's element takes it`);
          });
          if (kept.length) {
            out.view.push(`${viewRoot.join(",")}{${kept.map(([, text]) => text).join(";")}}`);
            report.rootDeclarations.push(...kept.map(([prop]) => prop));
          }
        }
        if (listPlain.length) out.list.push(`${listPlain.join(",")}{${node.body}}`);
        // The list's element takes from the page's root what the view's does, and from the sidebar
        // its tokens; neither may name a token the page or the sidebar declares above the list's
        // element, which would read another value there (a root token naming the sidebar's
        // `--state-*`, a sidebar token naming the grid's `--sidebar`).
        if (listRoot.length) {
          const kept = declarations(node.body).filter(([prop]) => (prop.startsWith("--") ? !pageTokens.has(prop) && !VIEW_TRACKS.has(prop) : INHERITED.has(prop)));
          for (const [prop, text] of kept) {
            if (sidebarTokens.has(prop)) throw new Error(`session-list.css: \`${prop}\` is declared on the page's root and on the sidebar; the list's element would take both`);
            if (!prop.startsWith("--") && sidebarDeclared.has(prop)) throw new Error(`session-list.css: \`${prop}\` is set on the sidebar and on the page's root; the list's element would hide the sidebar's`);
            const named = varNames(text).find(name => pageTokens.has(name) || sidebarTokens.has(name));
            if (named) throw new Error(`session-list.css: \`${text}\` on the page's root names \`${named}\`, which an element above the list declares; on the list's element it would read that one`);
            listRootProps.add(prop);
          }
          if (kept.length) {
            out.list.push(`${listRoot.join(",")}{${kept.map(([, text]) => text).join(";")}}`);
            report.list.rootDeclarations.push(...kept.map(([prop]) => prop));
          }
        }
        if (listSidebar.length) {
          const kept = declarations(node.body).filter(([prop, text]) => {
            if (prop.startsWith("--")) {
              const named = varNames(text).find(name => pageTokens.has(name));
              if (named) throw new Error(`session-list.css: \`${text}\` on the sidebar names \`${named}\`, which an element above the sidebar declares`);
              return true;
            }
            if (INHERITED.has(prop)) throw new Error(`session-list.css: \`${node.prelude}\` sets \`${text}\` on the sidebar, which the list's rows inherit; say here whether the list's element takes it`);
            return false;
          });
          if (kept.length) {
            out.list.push(`${listSidebar.join(",")}{${kept.map(([, text]) => text).join(";")}}`);
            report.list.rootDeclarations.push(...kept.map(([prop]) => prop));
          }
        }
      }
    }
    return out;
  };
  const halves = sources.map(nodes => emit(nodes, 0, null));
  // The classes the view's rules read, which pane-layout.js must set: a contract case holds the two
  // to one list.
  report.layoutClasses = [...layoutClasses].sort();
  report.sizeQueries = [...sizeQueries].map(([prelude, alternatives]) => ({ prelude, alternatives }));
  let view = halves.flatMap(h => h.view);
  let list = halves.flatMap(h => h.list);
  let app = halves.flatMap(h => h.app);

  // A property on the view's element from two rules that stood on different elements (html, body)
  // would now be decided by weight, not by which element is nearer; and one the app's grid declares
  // too would now hide the grid's. Neither happens today; either stops the build. The list's element
  // takes the same properties from the same rules, so the same check holds it.
  for (const [prop, rules] of rootProps) {
    if (prop.startsWith("--") ? pageTokens.has(prop) : !INHERITED.has(prop)) continue;
    if (new Set(rules.map(r => r.element)).size > 1) throw new Error(`session-view.css: \`${prop}\` is set on both html and body (${rules.map(r => r.sel).join(", ")})`);
    if (appDeclared.has(prop)) throw new Error(`session-view.css: \`${prop}\` is set on the app's grid and on the page's root; the view's element would hide the grid's`);
  }

  // An app rule that styles an element of the view from outside used to stand among the view's rules
  // in source order; now it comes before all of them. Where it weighs the same as a view rule written
  // BEFORE it, on the same element and property, that view rule would now win where it lost. Listed
  // for whoever splits: a pair whose subjects could be one element (they share a name outside
  // `:not()`, or one names none: a type or `*`) and whose properties overlap, a shorthand meeting
  // its longhands (`padding` and `padding-left`).
  ledger.forEach((a, at) => {
    if (a.kind !== "an app state on the view" && a.kind !== "the app placing the view") return;
    for (const v of ledger.slice(0, at)) {
      if (!v.view || compare(v.spec, a.spec)) continue;
      if (v.subject.length && a.subject.length && !v.subject.some(n => a.subject.includes(n))) continue;
      const props = v.props.filter(p => a.props.some(q => overlaps(p, q)));
      if (props.length) report.ties.push({ app: a.sel, view: v.sel, props });
    }
  });
  // The same for the list: an app rule with no copy in the list's file whose subject could be an
  // element inside `#sessionList` (it names nothing but the list's body and shared words, under
  // nothing but the app's grid, its states, the sidebar and the list), checked against every rule
  // with a copy in the list's file written BEFORE it: that copy loads after the app's file now.
  const LIST_BODY = new Set(LIST_CHROME);
  const ABOVE_LIST = new Set(["#app", ".app", ".sidebar", ...APP_STATES, ...LIST_CHROME]);
  const intoList = a => a.appOnly && a.subject.every(n => LIST_BODY.has(n) || SHARED_NAMES.has(n)) && a.ancestors.every(n => ABOVE_LIST.has(n) || SHARED_NAMES.has(n));
  ledger.forEach((a, at) => {
    if (!intoList(a)) return;
    for (const v of ledger.slice(0, at)) {
      if (!v.list || compare(v.spec, a.spec)) continue;
      if (v.subject.length && a.subject.length && !v.subject.some(n => a.subject.includes(n))) continue;
      const props = v.props.filter(p => a.props.some(q => overlaps(p, q)));
      if (props.length) report.list.ties.push({ app: a.sel, list: v.sel, props });
    }
  });

  // Keyframes go where an animation names them. A keyframe's name is global, so in the view's file
  // each is renamed `sv-<name>`, and in the list's `sl-<name>`, and every animation there names it
  // so: a host's keyframes of the same name can neither replace a component's nor be replaced by
  // them. The app's file keeps its names. A keyframe no animation in any file names stops the build,
  // rather than going without a word.
  const animated = text => new Set([...text.matchAll(ANIMATION)].flatMap(m => m[2].split(/[\s,]+/)));
  const viewNames = animated(view.filter(line => typeof line === "string").join("\n"));
  const listNames = animated(list.filter(line => typeof line === "string").join("\n"));
  const appNames = animated(app.join("\n"));
  const prefixed = (lines, names, prefix, file, into) => {
    const renamed = new Set();
    const kept = lines.flatMap(line => {
      if (typeof line === "string") return [line];
      const m = KEYFRAMES.exec(line.keyframes.prelude);
      if (!m || line.keyframes.body === null) throw new Error(`${file}: no rule for \`${line.keyframes.prelude}\``);
      if (!viewNames.has(m[1]) && !listNames.has(m[1]) && !appNames.has(m[1])) throw new Error(`${file}: no animation names the keyframes \`${m[1]}\`; remove them, or say here who runs them`);
      if (!names.has(m[1])) return [];
      renamed.add(m[1]);
      into.push(m[1]);
      return [`${line.keyframes.prelude.replace(m[1], `${prefix}${m[1]}`)}{${line.keyframes.body}}`];
    });
    return kept.map(line => line.replace(ANIMATION, (all, property, value) => property + value.replace(/-?[A-Za-z_][\w-]*/g, word => (renamed.has(word) ? `${prefix}${word}` : word))));
  };
  view = prefixed(view, viewNames, KEYFRAME_PREFIX, "session-view.css", report.keyframes.view).map(viewLengths);
  list = prefixed(list, listNames, LIST_KEYFRAME_PREFIX, "session-list.css", report.keyframes.list);
  onceOnTheElement(view, "#sessionView", "session-view.css");
  onceOnTheElement(list, "#sessionList", "session-list.css");
  app = app.filter(line => {
    const m = KEYFRAMES.exec(line);
    if (!m) return true;
    if (appNames.has(m[1])) { report.keyframes.app.push(m[1]); return true; }
    return false;
  });
  return {
    view: `${HEADER.view}${[...RESET, ...view].join("\n")}\n`,
    list: `${HEADER.list}${list.join("\n")}\n`,
    app: `${HEADER.app}${app.join("\n")}\n`,
    report,
  };
}

/** A derived selector that names the component's element twice, outside `:not()`, matches nothing:
 *  the id is on one element, never inside itself (#s431 stage 2's review found a source led by
 *  `:where(#sessionView)` hung under the prefix again). Lead such a source with the element's class
 *  (`.session-view`) or `#sessionView` instead. */
function onceOnTheElement(lines, id, file) {
  for (const line of lines) {
    for (const m of line.matchAll(/([^{}]+)\{/g)) {
      if (m[1].trimStart().startsWith("@")) continue;
      for (const sel of splitTop(m[1])) {
        const named = sel.replace(/:not\((?:[^()]|\((?:[^()]|\([^()]*\))*\))*\)/g, "").split(id).length - 1;
        if (named > 1) throw new Error(`${file}: \`${sel.trim()}\` names ${id} twice, so it matches nothing; lead its source with the element's class or ${id}`);
      }
    }
  }
}

/** #s431 stage 2 (design/pane-layout.md, "Units and lengths"): a view rule's lengths in the window's
 *  units are the view's. The whole width (`100vw`, and `100vw - var(--sidebar)`, the room beside the
 *  app's sidebar) is the view's own width, `--pl-w`, since such a length keeps something on the
 *  view; any other share of the width is that share of `B`, the width the bands read, `--pl-b`, so a
 *  control sized by it is as wide as it was in the app at the default sidebar; a left edge at the
 *  sidebar (`var(--sidebar)`) is the view's own left edge, `--pane-x`, measured from where its fixed
 *  layers are placed; and a share of the height is that share of the view's, `--pl-vh` and
 *  `--pl-dvh`, which are the window's own units while the view is as tall as the window. A view
 *  that is not the whole window (a phone reader from stage 2, every view from stage 4) places its
 *  fixed layers in its own box (production.css, `pl-boxed`), which sets `--pl-cut-left` and `--pl-cut-right` (and, from stage 4, `--pl-cut-top`
 *  and `--pl-cut-bottom`) to how far its edges are from the window's: the left edge is then `--pane-x`
 *  less that cut, and the screen's insets (the island, a phone held sideways, the home indicator)
 *  only the part of each that falls in the box, `max(0px, inset - cut)`, so beside a wide phone's
 *  column the left inset is the column's. Elsewhere the cuts are unset, 0, and
 *  every length is the window's as before. pane-layout.js writes the lengths. Only a declaration's
 *  value changes, never a selector or a keyframe's name. */
export function viewLengths(line) {
  const at = line.indexOf("{");
  if (at < 0 || /^@(?:-webkit-)?keyframes\b/.test(line)) return line;
  const body = line.slice(at)
    .replace(/\b100vw\s*-\s*var\(--sidebar\)/g, "var(--pl-w)")
    .replace(/var\(--sidebar\)/g, "calc(var(--pane-x) - var(--pl-cut-left,0px))")
    .replace(/(^|[^\w.-])100vw\b/g, "$1var(--pl-w)")
    .replace(/(^|[^\w.-])(\d*\.?\d+)vw\b/g, (all, before, n) => `${before}calc(${n} * var(--pl-b) / 100)`)
    .replace(/(^|[^\w.-])(\d*\.?\d+)dvh\b/g, (all, before, n) => `${before}calc(${n} * var(--pl-dvh))`)
    .replace(/(^|[^\w.-])(\d*\.?\d+)vh\b/g, (all, before, n) => `${before}calc(${n} * var(--pl-vh))`)
    .replace(/env\(safe-area-inset-(left|right|top|bottom)(?:,\s*0px)?\)/g, (all, side) => `max(0px, env(safe-area-inset-${side},0px) - var(--pl-cut-${side},0px))`);
  if (/\d(?:vw|vh|dvh|svh|lvh|vmin|vmax)\b|var\(--sidebar\)/.test(body)) throw new Error(`session-view.css: a length in the window's units is left in \`${line.slice(0, 120)}\`; say in viewLengths what it is of the view`);
  return line.slice(0, at) + body;
}

// The longhands a shorthand sets that its name does not lead (`padding` leads `padding-left`).
const LONGHANDS = {
  gap: ["row-gap", "column-gap"], inset: ["top", "right", "bottom", "left"],
  "place-items": ["align-items", "justify-items"], "place-content": ["align-content", "justify-content"], "place-self": ["align-self", "justify-self"],
  "grid-area": ["grid-row", "grid-column"], "flex-flow": ["flex-direction", "flex-wrap"],
  "border-radius": ["border-top-left-radius", "border-top-right-radius", "border-bottom-left-radius", "border-bottom-right-radius"],
};
/** Whether two declared properties set something in common: the same property, or a shorthand and
 *  one of its longhands (`padding`/`padding-left`, `border`/`border-left-color`, `inset`/`top`). */
function overlaps(p, q) {
  if (p === q) return true;
  if (p.startsWith("--") || q.startsWith("--")) return false;
  const covers = (short, long) => long.startsWith(`${short}-`) || (LONGHANDS[short] || []).some(l => long === l || long.startsWith(`${l}-`));
  return covers(p, q) || covers(q, p);
}

/** The view's own keyframes are named with this before their source name. */
export const KEYFRAME_PREFIX = "sv-";
/** The list's own keyframes are named with this before their source name (#s430 stage 3). */
export const LIST_KEYFRAME_PREFIX = "sl-";
const KEYFRAMES = /^@(?:-webkit-)?keyframes\s+([^{\s]+)/;
// An animation's declaration, its property and its value: what names a keyframe.
const ANIMATION = /((?:-webkit-)?animation(?:-name)?\s*:)([^;}]*)/g;
