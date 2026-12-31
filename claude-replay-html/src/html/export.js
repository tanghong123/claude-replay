// agent-replay HTML export — renderer + behavior. No dependencies, no network
// beyond an optional same-directory companion file.
//
// The page is a fixed shell; all content arrives as an append-only JSONL stream
// (one `meta` line, then one line per block). A one-off export inlines the whole
// stream in #session-data. A live export additionally sets `data-src` on <body>,
// and we poll that companion for lines appended since the last read — so growing
// a session is literally "append a line".
//
// Rust pre-renders markdown / syntax highlighting / diffs into safe fragments;
// every other value is inserted with textContent, so raw text can never inject.
(function () {
  "use strict";

  var THEME_KEY = "claude-replay-export-theme";
  // §8.3/§8.8 code-density + width prefs — global and persisted.
  var RAW_KEY = "claude-replay-export-rawuser";
  // Storage is the page store's (#s124, page-store.js, emitted ahead of this script): the
  // browser's, or memory for an export built with --no-storage. Every access is guarded there.
  function lsGet(k) { return crPageStore.get(k); }
  function lsSet(k, v) { crPageStore.set(k, v); }
  function lsDel(k) { crPageStore.del(k); }
  // #45: the shared modules (html/shared/*.js), inlined ahead of this script — the key table
  // and the reading preferences are theirs. Prefs live under ONE key with the app shell
  // (`am-prod-reading`); this page keeps its own defaults (12.5 px, wrapped) and folds its
  // pre-#45 keys in once.
  var shared = window.__shared;
  var CLASSIC_READING = { size: 12.5, wrap: true, wide: false, rawUser: false };
  var reading = shared.loadReading(lsGet, lsSet, CLASSIC_READING,
    { size: "claude-replay-export-ms", wrap: "claude-replay-export-wrap", wide: "claude-replay-export-wide", rawUser: RAW_KEY }, lsDel);
  var ms = reading.size;
  var wrap = reading.wrap;
  var wide = reading.wide;
  // #173: STAMPED HERE, not at the applyWrap() call far below — `consume()` materializes,
  // MEASURES and clamps the first window synchronously long before that line runs, so a page
  // whose stored (or default) preference is "wrap" would lay its opening screen out unwrapped
  // and measure those heights. The class is what the CSS keys on, so it has to precede the
  // first render, not merely the first keystroke.
  document.body.classList.toggle("wrap-code", wrap);
  // The size control reads as a RELATIVE step, never as a pixel count (#160): an absolute number
  // pins the reader to one base size and forecloses variable sizes later, and the adjustment has
  // always been relative. The baseline is THIS page's own default — the two pages set type at
  // different sizes, so "one step up from where this page starts" is the honest reading of a
  // shared preference on either of them.
  function sizeStepLabel(size) {
    var steps = Math.round((Number(size) - CLASSIC_READING.size) / 0.5);
    return steps > 0 ? "+" + steps : steps < 0 ? "\u2212" + (-steps) : "0";
  }
  function saveReading() { lsSet(shared.READING_KEY, JSON.stringify({ size: ms, wrap: wrap, wide: wide, rawUser: rawUser })); }
  // "Show user turns as raw": markdown rendering is lossy (padding collapses, indentation
  // is stripped), and the Rust-side detector only lifts pasted art it is SURE about. This
  // is the reader's escape hatch for the rest — global as a durable preference, and
  // per-turn as an override keyed by block id (never by position, which a tail reshape
  // would invalidate).
  var rawUser = reading.rawUser; // #109: one preference with the app shell (the old key folded in once)
  var rawOne = {};
  // #173 the OTHER per-block override map, beside `rawOne` and keyed the same way (block id,
  // never a position): a pane's own code size / wrap. Declared here rather than beside the
  // functions that use it because `applyMono` runs at load and reaches it through
  // `refreshCode` — a `var` read before its initializer is `undefined`, not a hoisted `{}`.
  var codeOne = {}; // block id -> { size: px, wrap: bool }, ephemeral (see setWrap's note)
  var root = document.documentElement;
  var stream = document.getElementById("stream");
  var turnlist = document.getElementById("turnlist");
  var curTurn = null;
  var raf = null;
  var moreSeq = 0;
  var consumed = 0; // JSONL lines already rendered
  var filter = null; // active tool-use filter (tool display name), or null
  var savedFolds = null; // fold open/closed snapshot to restore when filtering ends
  // …and the reader's fold overrides (`userFolds`) as they were, put back with it (#s1075): the
  // filter's landing (`goToId`) keeps the chain it opens there, which a reload or a live update
  // would otherwise open again after the filter is gone. null while no filter is set.
  var savedUserFolds = null;

  function $(id) { return document.getElementById(id); }
  function all(sel) { return Array.prototype.slice.call(document.querySelectorAll(sel)); }
  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
  }
  // A path the page OFFERS (#46): a native file:// link, which a standalone page follows, and on a
  // served page the delegated `.tool-path` click, where the shared two-stamp rule decides what it
  // does — reveal, or (with no stamp at all) copy the path, #275. This page asks the rule with the
  // reveal stamp alone: showing a file's bytes is the app shell's preview pane. `offer` is a
  // head's `{path, sig}`, or one of a send's `files`.
  function toolPathLink(offer, text) {
    var a = el("a", "tool-path", text);
    a.href = "file://" + offer.path.split("/").map(encodeURIComponent).join("/");
    a.target = "_blank";
    a.rel = "noopener";
    a.dataset.path = offer.path;
    if (offer.sig) a.dataset.sig = offer.sig;
    a.title = ({ reveal: "Reveal ", copy: "Copy " })[shared.referenceAction({ revealSig: offer.sig, reveal: shared.revealHere() })] + offer.path;
    return a;
  }
  // hh:mm alone for TODAY's turns; older turns carry their date (and year when it differs).
  // The rule is the shared module's (html/shared/time.js, #112) — one with the app shell.
  var fmtTime = shared.fmtTime;
  var fmtDur = shared.fmtDur;

  // ── theme ────────────────────────────────────────────────────────────
  // #s963: the theme button's word is a span of its own, so on a phone the stylesheet can leave the
  // glyph alone (`.tw`); its text, "◐ Dark" or "◑ Light", is unchanged.
  function applyTheme(name) {
    root.setAttribute("data-theme", name);
    var b = $("btn-theme");
    if (!b) return;
    var word = name === "light" ? "Dark" : "Light";
    b.textContent = name === "light" ? "◐" : "◑";
    b.appendChild(el("span", "tw", " " + word));
    b.setAttribute("aria-label", word);
  }
  // #s963: a top-bar menu's label is its words and a trailing " ▾", and Tasks' count says " open".
  // On a phone the stylesheet drops those two parts (`.tf-chev`, `.tf-more`), so the second row fits
  // a 402px screen; the label's text is unchanged everywhere. A label that already reads so, in
  // its parts, is left alone: the live tail calls this on every update.
  function menuLabel(label, head, more, tail) {
    if (!label) return;
    if (label.textContent === head + (more || "") + (tail || "") + " ▾" && label.querySelector(".tf-chev") &&
        (!more || label.querySelector(".tf-more")) && (head.indexOf("(") < 0 || label.querySelector(".tf-paren"))) return;
    label.textContent = "";
    menuText(label, head);
    if (more) label.appendChild(el("span", "tf-more", more));
    if (tail) menuText(label, tail);
    label.appendChild(el("span", "tf-chev", " ▾"));
  }
  // A count's parentheses are spans of their own, so a phone can drop them and leave "Agents 1"
  // while the label's text reads as before (#s976).
  function menuText(label, s) {
    s.split(/([()])/).forEach(function (part) {
      if (part === "(" || part === ")") label.appendChild(el("span", "tf-paren", part));
      else if (part) label.appendChild(document.createTextNode(part));
    });
  }
  var stored = lsGet(THEME_KEY);
  applyTheme(stored === "dark" || stored === "light" ? stored : "light");

  // ── rendering ────────────────────────────────────────────────────────

  // This page's names for the shared row markup (html/shared/parts.js, #108): the rows, the
  // split, the label and the expansion memory are the shared module's, and both pages run it.
  var CLASSIC_ROWS = { row: "nrow", gut: "gut", mark: "mark", code: "code", add: "add", del: "del" };
  var CLASSIC_MARKS = { add: "+", del: "−", ctx: " " };
  var CLASSIC_RESULT = { result: "result", lead: "lead", box: "resultbox" };
  var CLASSIC_CTX = { root: "ctx-report", head: "ctx-head", table: "ctx-table", num: "ctx-num", track: "ctx-track" };
  var CLASSIC_INTERACTION = { card: "irq", icon: "irq-icon", copy: "irq-copy", meta: "irq-meta", answers: "irq-answers", answer: "irq-answer", question: "irq-question", reply: "irq-reply", preview: "irq-preview" };
  var CLASSIC_TASK = { card: "tcard", head: "tcard-head", glyph: "tcard-glyph", id: "tcard-id", title: "tcard-title", chips: "tcard-chips", chip: "tchip", dates: "tcard-dates", gap: "tcard-gap", section: "tcard-sec", label: "tcard-label", body: "tcard-body", item: "tcard-item", outcome: "tcard-out", log: "tcard-log", logTime: "tcard-lt", logMsg: "tcard-lm", logBy: "tcard-lb" };

  // A capped list: the first `cap` rows stay visible, the rest go into a hidden div revealed
  // by a "⋯ N more lines" button. All content is always present.
  function capped(container, rows, build, cap, after, toLine) {
    var split = shared.capSplit(rows, cap);
    container.insertAdjacentHTML("beforeend", build(split.shown));
    if (!split.hidden.length) return;
    var id = "more" + ++moreSeq;
    var hidden = el("div", "more");
    hidden.id = id;
    hidden.insertAdjacentHTML("beforeend", build(split.hidden));
    container.appendChild(hidden);
    // §8.8 name the range, not just a count: "⋯ 126 more lines · to line 132".
    var btn = el("button", "morebtn", shared.capLabel(split.hidden.length, toLine));
    btn.dataset.more = id;
    btn.dataset.capLines = split.hidden.length;
    after.appendChild(btn);
  }

  function numberedRows(rows) {
    return shared.numRowsHtml(rows, CLASSIC_ROWS); // Rust-escaped + syntect spans
  }

  function diffRows(rows) {
    return shared.diffRowsHtml(rows, CLASSIC_ROWS, CLASSIC_MARKS);
  }

  function renderPart(p, into) {
    if (p.p === "md" || p.p === "think") {
      var d = el("div", p.p === "think" ? "think-body" : "");
      d.innerHTML = p.h; // pre-rendered + escaped by Rust
      into.appendChild(d);
      return;
    }
    // Pasted terminal art lifted out of a user turn's markdown (Rust decides which runs;
    // see `user_body_parts`). Verbatim and monospace — and NOT `pre`, whose `⎿` gutter
    // means "tool result" in this page's vocabulary; a human's paste is not that.
    if (p.p === "raw") {
      into.appendChild(el("pre", "raw", p.x));   // textContent — never innerHTML
      return;
    }
    if (p.p === "note") {
      var note = el("div", "note");
      note.appendChild(el("span", null, shared.RESULT_MARK));
      // #s28: a file a shell command changed leads its note as an offered path, as a head's is.
      var x = p.x || "";
      if (p.file && p.file.path && p.file.name && x.indexOf(p.file.name) === 0) {
        var line = el("span", null), name = toolPathLink(p.file, p.file.name);
        name.classList.add("note-file"); // its words read on into the note's (`hitsUnder`, #s1441)
        line.appendChild(name);
        line.appendChild(document.createTextNode(x.slice(p.file.name.length)));
        note.appendChild(line);
      } else {
        note.appendChild(el("span", null, x));
      }
      into.appendChild(note);
      return;
    }
    // `/context` renders as a report, from the shape the server parsed (#235) — the same shared
    // renderer the app shell uses, so the two pages cannot drift.
    if (p.p === "ctx") {
      var ctx = el("div", null);
      ctx.innerHTML = shared.contextReportHtml(p, CLASSIC_CTX);
      // `into`, like every other branch here. It read `host` until #245: `var host` is declared
      // by the `pre` branch BELOW, and `var` hoists to the top of the function, so the name
      // existed and was `undefined` — no ReferenceError, just a TypeError deep in the render
      // that took eleven records off the page with it.
      into.appendChild(ctx.firstElementChild);
      return;
    }
    if (p.p === "pre") {
      // The result body's shape — the ⎿ gutter and the output beside it — is the shared
      // module's (#122); this page fills the box with its own capped nodes.
      var host = el("div", null);
      host.insertAdjacentHTML("beforeend", shared.resultBodyHtml("", CLASSIC_RESULT));
      var wrap = host.firstElementChild;
      var box = wrap.lastElementChild;
      var lines = shared.preLines(p.x);
      var split = shared.capSplit(lines, p.cap);
      box.appendChild(el("pre", null, split.shown.join("\n")));
      if (split.hidden.length) {
        var id = "more" + ++moreSeq;
        var hidden = el("div", "more");
        hidden.id = id;
        hidden.appendChild(el("pre", null, split.hidden.join("\n")));
        box.appendChild(hidden);
        var btn = el("button", "morebtn", shared.capLabel(split.hidden.length, null));
        btn.dataset.more = id;
        btn.dataset.capLines = split.hidden.length;
        box.appendChild(btn);
      }
      into.appendChild(wrap);
      return;
    }
    if (p.p === "num" || p.p === "diff") {
      var box2 = el("div", p.p === "num" ? "numbered" : "diff");
      // #173 THE code marker. "Code" is bytes that came from a FILE ON DISK, rendered
      // structurally — provenance, not appearance — and measured, that is exactly this
      // branch: `num` is a Write body or Read output, `diff` is an Edit. Nothing else in
      // the document carries it, so the size control's domain is one attribute selector.
      box2.dataset.code = "";
      var holder = el("div");
      // The final rendered row's line number, for the "· to line M" expander label.
      capped(box2, p.rows, p.p === "num" ? numberedRows : diffRows, p.cap, holder, shared.toLineOf(p));
      into.appendChild(box2);
      while (holder.firstChild) into.appendChild(holder.firstChild);
      return;
    }
    if (p.p === "blocks") {
      p.items.forEach(function (b) { into.appendChild(renderBlock(b)); });
    }
  }

  // #257: how long the turn took, beside when it was sent. Same chip class as the time, so it
  // needs no stylesheet of its own. #s706: its words say what it is ("worked 45s"), not only its
  // title, which a phone never shows.
  function turnDur(secs, answer) {
    var reading = shared.turnReading(secs, answer);
    if (!reading) return null;
    var s = el("span", "ts", reading.text);
    s.dataset.turnReading = "";
    s.title = reading.title;
    return s;
  }

  // Global preference unless this turn carries its own override.
  function rawFor(b) {
    var one = rawOne[b.id];
    return one === undefined ? rawUser : one;
  }

  // Per-turn override: flip THIS turn, leaving the global preference alone.
  function rawToggle(b) {
    var on = rawFor(b);
    var t = el("button", "rawbtn" + (on ? " on" : ""), "{}");
    t.title = on ? "Show this turn rendered" : "Show this turn as raw text";
    t.dataset.raw = b.id;
    return t;
  }

  function anchor(id) {
    var a = el("a", "alink", "#");
    a.href = "#" + id;
    a.title = "Copy a link to this spot";
    return a;
  }

  // ── #50 virtual DOM window ────────────────────────────────────────────
  // The DOM used to hold EVERY block (O(session) nodes — ~673k for the dev session,
  // hundreds of MB of renderer memory and multi-second layout stalls). Now the parsed
  // RECORDS are the source of truth and only the blocks within viewport ± MARGIN_PX
  // are materialized as DOM, between two spacer divs whose heights stand in for the
  // rest — the browser twin of the TUI's C-5 heights+prefix windowing. Heights are
  // estimated (EST_H) until a block is first laid out, then measured as the delta to
  // its next sibling (which absorbs margin collapse exactly); the prefix-sum array
  // over effective heights (0 when filter-hidden) drives scroll↔index mapping.
  // Fold/filter/search state lives on the records so it survives dematerialization.
  var records = [];      // block records, stream order — the source of truth
  var recHeights = [];   // measured px height per record (0 = never measured; the guess stands in)
  var recText = [];      // lazy lowercase text per record, for search (null = unbuilt)
  var recSearchParts = []; // lazy {start,end,mask} ownership spans into recText
  var recHit = [];       // with a filter active: does this record (or a nested one) match?
  var recTurn = [];      // the turn each record belongs to — the last turn start at or before it — for the history (#197)
  var idIndex = {};      // block id (incl. nested items) -> top-level record index
  var EST_H = 30;
  // #184: EST_H is the SEED, not the answer. A constant floor is the guess that is furthest from
  // the truth for a page of real records (prose, diffs, whole tool groups run 5-20x it), and that
  // distance is what displaces a reader when a run above them is mounted and measured — #180
  // measured 3263px of drift on this page for a 900px request. The engine's running mean
  // (`HeightGuess`, one per kind it is given; #196 stage 3 moved the learning into the engine)
  // stays at the floor until it has seen enough to do better. One kind for the whole page rather
  // than one per record type: what a mounted run costs is a SUM, and a mean that guesses a prompt
  // high and its answer low leaves that sum exact.
  var MARGIN_PX = 1500;
  // The first index whose CONTENT was rewritten by the apply in flight (#140 step 4). The
  // engine reuses a mounted element whose index and identity both still match, so a
  // provisional turn that grew under its own id would never re-render without this.
  var dirtyFrom = Infinity;
  // #140 step 4: the materialized run lives in its OWN box between the pads, because the
  // shared engine owns that box — it calls `replaceChildren` on it and walks
  // `firstElementChild`, so it cannot be a `#stream` that also holds the pads. The spacing
  // rules move with the records (`#vwin > *`), since they are addressed to whatever is the
  // records' parent. Built eagerly: the engine is handed the three of them at construction.
  var topPad = el("div", "vpad");
  var vwin = el("div", "vwin");
  var botPad = el("div", "vpad");
  vwin.id = "vwin";
  stream.appendChild(topPad);
  stream.appendChild(vwin);
  stream.appendChild(botPad);
  var searchNeedle = ""; // active search term (lowercase), re-marked on materialize
  var searchScope = null; // `uatow:` prefix parse; w modifies matching, null = unscoped
  var searchTools = null; // the box's `o(…)` tools (#292, #367), null = none typed
  var searchToolSpec = ""; // …as the reader wrote them, for the count label
  var pageToolCounts = {}; // tool name -> calls, refreshed by buildToolMenu: `o(…)`'s letters

  // Another session's message (#s79) opens a turn too, though the person did not type it.
  function isTurnKind(b) { return b.kind === "user" || b.kind === "command" || b.kind === "peer"; }
  function isHiddenRec(i) { return !!filter && !isTurnKind(records[i]) && !recHit[i]; }
  // The sums, the search and the pads are the shared engine's (#107, html/shared/virtual-window.js)
  // — the same arithmetic the app shell runs, and since #140 step 4 the same STATE MACHINE too.
  // Both stay LAZY here (`vw.rebuildPrefix()` marks, the getter pays): a live apply pushes
  // records one at a time, and a rebuild per push is a rebuild per record. The search stays
  // UNCLAMPED (`clampIndex: false`): with a filter on, an offset past the last visible record
  // must read as past the end, which is what places the bottom pad.
  function P() { return vw.prefix; }
  function streamTop() {
    return stream.getBoundingClientRect().top + window.scrollY;
  }
  function matEls() {
    return Array.prototype.slice.call(vwin.children);
  }
  // #201: what the cascade reads of a record's NEIGHBOUR comes from the model. `export.css` hands
  // a record the air belonging to what FOLLOWS it (`#vwin > .blk:has(+ .uturn:not(.fold))` and
  // two more); at the window's bottom edge what follows is not mounted, and the same record
  // measured 16px less there than with its successor mounted — a trait the engine's sums (one
  // height per record, margins included) cannot know. The successor's root classes, as
  // `renderBlock` gives them, are stamped for the `[data-next~=…]` twins of those rules — the
  // next VISIBLE record under a filter, which is what `:has(+ …)` sees too.
  function rootWords(b) {
    if (b.kind === "user") return "uturn";
    if (b.kind === "peer") return "pturn";
    if (b.kind === "attachment") return "amark";
    if (b.kind === "queue") return "qmarker";
    if (b.kind === "assistant") return "ablock";
    return b.kind === "command" ? "fold uturn" : "fold";
  }
  function stampNext(e, i) {
    var j = i + 1;
    while (j < records.length && isHiddenRec(j)) j++;
    if (j < records.length) e.dataset.next = rootWords(records[j]);
    else delete e.dataset.next;
  }
  function matBlock(i) {
    var b = records[i];
    var e = renderBlock(b);
    e.dataset.idx = i;
    e.dataset.kind = b.kind;
    stampNext(e, i);
    // #176: index the NESTED records inside this one. The engine's anchor has two levels — the
    // mounted item, then the first `[data-block-index]` INSIDE it (shared/virtual-window.js
    // `captureDomAnchor`) — and it holds the reader by that inner element's screen position. A
    // mounted item here IS one record, so the outer level already addresses records; what it
    // could not address is a record nested inside another (a `blocks` part: a Thinking's absorbed
    // tool calls, an agent's children). Without this, a nested child growing above the reader
    // moves them, because the enclosing fold's own top never moves.
    // Every element `renderBlock` returns carries `.blk`, and `querySelectorAll` matches
    // DESCENDANTS only — so this is exactly the nested set, in document order.
    // The value is the position WITHIN THIS ITEM, deliberately not the record index: the lookup
    // is scoped to the item (`item.querySelector`), so uniqueness is only needed locally, and a
    // positional record index would be REWRITTEN under the anchor when a queued prompt is picked
    // up (#165) — an anchor held across that rewrite would then resolve to a different child.
    var nested = e.querySelectorAll(".blk");
    for (var n = 0; n < nested.length; n++) nested[n].dataset.blockIndex = n;
    if (filter) {
      if (isTurnKind(b)) e.classList.add("filter-dim");
      else if (recHit[i]) {
        markFilterHit(e);
        if (b.id === filterCurId) {
          var fh = e.querySelector(":scope > .fold-h");
          if (fh) fh.classList.add("filter-cur");
        }
      }
    }
    return e;
  }
  // Post-materialization passes. Split into a WRITE phase (per element: strips,
  // wrap styles, search marks — no layout reads) and a single BATCHED clamp pass
  // (all layout reads together, then all writes), so materializing N blocks costs
  // O(1) forced layouts, not O(N) — the difference between a 15ms and a 650ms
  // window rebuild on this page.
  function postMat(e) {
    buildStripsIn(e);
    applyCodeIn(e); // #173 re-apply this block's ephemeral size/wrap override, and its bar's state
    if (e.dataset.run) fillFleet(e, e.dataset.run);
    reapplySmallMore(e);
    if (searchNeedle && searchInScope(+e.dataset.idx)) {
      markHits(e, searchNeedle, !!(searchScope && searchScope.w));
      // The current hit survives rematerialization (#66) — same id-keyed idea as
      // the filter's `.filter-cur`.
      if (curHit && +e.dataset.idx === curHit.rec) {
        var ms = e.querySelectorAll("mark.hl"); // one per hit: its later pieces are `hl-more`
        if (ms[curHit.mark]) {
          setCurrent(ms[curHit.mark]);
          // …and whatever was HIDING it has to be opened again with it (#262). This is the
          // path a fresh query takes and the path a re-materialized record takes, and both
          // rebuild the block — which throws away the inline `pre-wrap` that made a hit
          // inside a clipped head target reachable. Stepping onto the hit called
          // `revealMark`; landing on it never did, so the first hit of a search could be
          // the one the reader could not see.
          revealMark(ms[curHit.mark]);
        }
      }
    }
  }
  var CLAMP_LINES = 12; // long user turns clamp to this many lines + expander
  function clampBatch(els) {
    var jobs = [];
    els.forEach(function (e) {
      Array.prototype.forEach.call(e.querySelectorAll(".uturn-md"), function (md) {
        if (md.dataset.clampChecked) return;
        md.dataset.clampChecked = "1";
        jobs.push(md);
      });
    });
    if (!jobs.length) return;
    // Phase A: all reads (one layout pass)…
    var reads = jobs.map(function (md) {
      return { md: md, lh: parseFloat(getComputedStyle(md).lineHeight) || 25, sh: md.scrollHeight };
    });
    // …phase B: all writes.
    reads.forEach(function (r) {
      var cap = r.lh * CLAMP_LINES;
      if (r.sh <= cap + r.lh) return; // fits within N (+1 slack) lines
      var hidden = Math.round((r.sh - cap) / r.lh);
      r.md.style.maxHeight = cap + "px";
      r.md.classList.add("clamped");
      var btn = el("button", "morebtn clampbtn", "⋯ " + hidden + " more lines");
      btn.dataset.cap = cap;
      btn.dataset.more = "⋯ " + hidden + " more lines";
      r.md.after(btn);
    });
  }
  // Rule 8, #140 step 2: a block's height is its border box plus its margins — the same
  // function the app shell measures with, so the two cannot drift apart again. The page used to
  // take the offsetTop delta to the next sibling, which charges the gap between two blocks to
  // the upper one; #128 gave the records a flex column with `margin-top: 0` (now `#vwin`), so
  // the two agree and one function means they stay agreed. Since #140 step 4 the page does not
  // call it at all: the engine measures what it has just mounted, and every path that used to
  // ask for a measure by hand goes through a reconcile that already did one.
  // Recompute the window for the current position. INDEX-anchored when a mounted element is
  // visible (#66) — immune to prefix-estimate drift, which otherwise makes a post-jump update
  // compute a window that EXCLUDES the very block just navigated to.
  //
  // The page's height is only true once a window has been measured, and `atBottom()` is a
  // question about the height — so the pill has to be reconsidered wherever the height can
  // move, not only on scroll (#170/#171). Guarded to a no-op unless it changed.
  function updateView() { vw.updateWindow(); paintBadge(); }
  // Re-render the materialized window in place (fold/filter state changed).
  // Every caller is the reader's: all folds, the raw view, a filter that opens folds or puts them back.
  function refreshWindow() { vw.rerender({ every: true }); }
  // Register a record's ids (its own + nested items') for deep links and search nav.
  function indexIds(b, top) {
    if (b.id) idIndex[b.id] = top;
    (b.body || []).forEach(function (p) {
      if (p.p === "blocks") p.items.forEach(function (c) { indexIds(c, top); });
    });
  }
  // Fold overrides from explicit user gestures (#61): a live update re-emits the
  // open turn's records with the server's AUTHORED open state, which used to snap a
  // block the user expanded back shut (visible exactly when following the tail).
  // Every record entering the stream re-applies the user's overrides, keyed by
  // block id. An id is a count, so a rewritten tail can hand it to another block: `carryKept` moves
  // what is kept to where each block went (#s1376).
  var userFolds = {};
  // …and which of them were set since the filter was (#s1368): an arrival opens the folds of the
  // filter's hits again, but never one the reader has shut meanwhile. Empty while no filter is set.
  var filterFolds = {};
  function keepFold(id, open) {
    if (!id) return;
    userFolds[id] = open ? 1 : 0;
    if (filter) filterFolds[id] = 1;
  }
  // …and the HEAD STEP the reader left the fold at (#189). The head's click cycle (#129) has two
  // open states — the output, and the output with the whole command — and only the open/closed
  // half of it used to survive a rebuild. `renderBlock` emits the expanded target for any block
  // whose record says `b.open`, and `toggleFold` calls `setRecordOpen`, so a fold the READER
  // opened became indistinguishable from an authored-open one: scroll past it and back and its
  // tidy one-line target had become the whole wrapped command. Same shape as `userFolds`, same
  // key, and for the same reason — the DOM window is disposable, the reader's intent is not.
  var userFulls = {};
  // Small "⋯ N more lines" expansions survive rematerialization (#67): a block just
  // over the display cap keeps its expansion (recorded by record-id + the button's
  // ordinal within the block — stable, since re-renders are deterministic from the
  // records); LARGE expansions stay ephemeral by design (a reset is welcome there).
  var MAX_BUFFER_LINES = shared.MAX_BUFFER_LINES;
  var capOpen = new Set(); // "recId:ordinal" — the shared module's memory keys (#108)
  function hiddenLineCount(hidden, btn) {
    return shared.hiddenLines(btn, hidden, "nrow");
  }
  function expandMore(btn) {
    var hidden = $(btn.dataset.more);
    if (hidden) hidden.classList.add("shown");
    btn.remove();
  }
  // Stamp stable ordinals on a fresh element's expand buttons (indices computed at
  // click time would shift as earlier buttons get removed), then re-apply recorded
  // small expansions.
  function reapplySmallMore(e) {
    // Every block in the materialized element, each with its OWN buttons: a tool fold sits
    // inside an activity fold, and stamping the outer block's ordinals over the inner one's
    // recorded an expansion inside any tool call under one key and looked it up under another
    // (#108 found it) — it was never kept. Ordinals are per block, keyed by that block's id.
    var blocks = [e].concat(Array.prototype.slice.call(e.querySelectorAll(".blk")));
    blocks.forEach(function (blk) {
      var recId = blk.id;
      if (!recId) return;
      var btns = Array.prototype.slice.call(blk.querySelectorAll(".morebtn:not(.clampbtn)")).filter(function (b) { return b.closest(".blk") === blk; });
      for (var k = btns.length - 1; k >= 0; k--) {
        btns[k].dataset.ord = k;
        if (shared.capOpenHas(capOpen, recId, k)) expandMore(btns[k]);
      }
    });
  }
  function applyUserFolds(b) {
    if (b.id && userFolds[b.id] !== undefined && isFoldRec(b)) b.open = userFolds[b.id];
    (b.body || []).forEach(function (p) {
      if (p.p === "blocks") p.items.forEach(applyUserFolds);
    });
  }
  // The haystack's size, kept per record (#104): above the shared limit the box searches on
  // Enter, not on every keystroke — a 200 MB session cannot be searched live.
  var recSize = [];
  function haystackChars() { var n = 0; for (var i = 0; i < records.length; i++) n += recSize[i] || 0; return n; }
  // `?liveSearchLimit=<chars>` lowers the limit for one page — a case's way onto the
  // large-session path (#308) without a ten-megabyte fixture, in the manner of `?historyMs`.
  var liveSearchLimit = Number(new URLSearchParams(location.search).get("liveSearchLimit")) || shared.LIVE_SEARCH_LIMIT;
  function searchIsLive() { return haystackChars() <= liveSearchLimit; }
  var pendingSearch = false;
  function pushRecord(b) {
    applyUserFolds(b);
    records.push(b);
    recSize.push(shared.recordTextSize(b));
    // 0, not the floor: `heightOf` is `heightFor(i) || estimateAt(i)`, so a falsy entry is what
    // sends an unmeasured record to the guess. Seeding the floor here would freeze it (#184).
    recHeights.push(0);
    // O(1): the sums are LAZY, so this only marks them. Per record rather than once per batch
    // out of caution — the batch runs inside the records transaction now (framework §4.11), so
    // nothing can read the sums between two pushes; the mark is what keeps a prefix shorter than
    // the record list from ever reading `undefined` for the total and writing a pad of NaN.
    vw.rebuildPrefix();
    recText.push(null);
    recSearchParts.push(null);
    // Whether it answers the filter, known before the search counts it (#s1378): a record taken for
    // hidden is not counted, and the hit the reader stood on lost its marker. Its folds open later
    // (`computeFilterHits`).
    recHit.push(!!filter && !isTurnKind(b) && recMatch(b, parseFilterSel(filter)));
    recTurn.push(b.turn != null ? b.turn : recTurn.length ? recTurn[recTurn.length - 1] : null);
    indexIds(b, records.length - 1);
    if (b.turn != null) addTurn(b);
    else if (b.epoch || b.kind === "notice") addEpoch(b);
    countNewRecord(records.length - 1);
  }
  // Walk a top-level record's tree to the node with `id`, applying `fn` to every
  // container on the path (for open-chains) and to the node itself.
  function withChain(b, id, fn) {
    if (b.id === id) { fn(b); return true; }
    var parts = b.body || [];
    for (var i = 0; i < parts.length; i++) {
      if (parts[i].p !== "blocks") continue;
      var items = parts[i].items;
      for (var j = 0; j < items.length; j++) {
        if (withChain(items[j], id, fn)) { fn(b); return true; }
      }
    }
    return false;
  }
  function isFoldRec(b) {
    return !(b.kind === "user" || b.kind === "peer" || b.kind === "attachment" || b.kind === "queue" || b.kind === "assistant");
  }
  function setRecordOpen(id, open) {
    var ti = idIndex[id];
    if (ti == null) return;
    withChain(records[ti], id, function (n) { if (isFoldRec(n)) n.open = open ? 1 : 0; });
  }
  function eachFoldRec(fn) {
    function walk(b) {
      if (isFoldRec(b)) fn(b);
      (b.body || []).forEach(function (p) {
        if (p.p === "blocks") p.items.forEach(walk);
      });
    }
    records.forEach(walk);
  }

  // The head is read through the shared module (#117, shared/tool-head.js): the display name
  // and the chips are one vocabulary with the app shell's state pill.
  // #s1107: a wait note last, where it takes only the room the row has left (export.css). Two notes (#s1398, that a
  // hook allowed the call) share that box, and each shows whole or not at all, the first before the second.
  function chips(head, into) {
    var waits = [];
    shared.toolHead(head).chips.forEach(function (c) {
      if (c.c === "wait") waits.push(c);
      else into.appendChild(el("span", "chip" + (c.c ? " " + c.c : ""), c.x));
    });
    if (!waits.length) return;
    var box = el("span", "chip wait", waits.length > 1 ? "" : waits[0].x);
    if (waits.length > 1) waits.forEach(function (c) { box.appendChild(el("span", "", c.x)); });
    into.appendChild(box);
  }

  function renderBlock(b) {
    var head = b.head || {};
    var body = b.body || [];

    // Plain user turn — an always-open card. Long messages are clamped to a few
    // lines with a "more" expander (measured after layout in clampBatch).
    if (b.kind === "user") {
      // A relayed message from the person, verified (#s272): their card, headed by what the relay
      // says of it, the words it replies to above theirs, the relay's instructions folded below.
      var inbox = shared.inboxOf(b);
      var card = el("div", "uturn blk" + (inbox ? " inbox" : ""));
      card.id = b.id;
      card.dataset.turn = b.turn;
      card.dataset.label = b.label;
      card.appendChild(el("span", "caret", "❯"));
      var ub = el("div", "uturn-body");
      if (inbox) ub.appendChild(inboxHead(inbox));
      if (inbox && inbox.reply_to) ub.appendChild(inboxQuote(inbox.reply_to));
      var md = el("div", "uturn-md");
      // A prompt of pictures alone (#s617): nothing was typed, so the card names what was sent, as
      // the TUI's caret line does; the pictures follow it as their own blocks, as a prompt's do.
      // Keyed on the label the server names the pictures by, never on empty words alone.
      var imagesAlone = !inbox && typeof b.src === "string" && !b.src.trim() && !!b.label;
      if (imagesAlone) {
        md.appendChild(el("span", "uturn-images", b.label));
      } else if (rawFor(b) && typeof b.src === "string") {
        md.appendChild(el("pre", "raw", b.src));   // textContent — exactly what was typed
      } else {
        body.forEach(function (p) { renderPart(p, md); });
      }
      ub.appendChild(md);
      if (inbox && typeof inbox.do === "string" && inbox.do) ub.appendChild(inboxDo(inbox.do));
      card.appendChild(ub);
      if (b.ts) card.appendChild(el("span", "ts", fmtTime(b.ts)));
      var turnTime = turnDur(b.dur, b.ans);
      if (turnTime) card.appendChild(turnTime);
      if (typeof b.src === "string" && !imagesAlone) card.appendChild(rawToggle(b));
      card.appendChild(anchor(b.id));
      return card;
    }

    function inboxHead(inbox) {
      var h = el("div", "inbox-h");
      h.appendChild(el("span", "inbox-from", inbox.from));
      shared.inboxChips(inbox, fmtTime).forEach(function (c) {
        var chip = el("span", "inbox-chip", c.text);
        chip.dataset.chip = c.cls;
        chip.title = c.title;
        h.appendChild(chip);
      });
      return h;
    }
    function inboxQuote(q) {
      var bq = el("blockquote", "inbox-quote");
      if (q.from) bq.appendChild(el("span", "inbox-quote-from", q.from));
      bq.appendChild(el("span", "inbox-quote-text", String(q.text || "")));
      return bq;
    }
    // Folded until asked: the relay's words to the agent, not the reader's. The page learns of
    // the height change through the engine's hold, as a fold's does (`toggleFold`).
    function inboxDo(text) {
      var box = el("div", "inbox-do");
      var btn = el("button", "inbox-do-h", shared.INBOX_DO_LABEL);
      btn.type = "button";
      btn.setAttribute("aria-expanded", "false");
      var tx = el("div", "inbox-do-b", text);
      tx.hidden = true;
      btn.onclick = function () {
        vw.readerReshaped();
        vw.holdThrough(function () {
          var open = tx.hidden;
          tx.hidden = !open;
          btn.setAttribute("aria-expanded", String(open));
          box.classList.toggle("open", open);
        });
      };
      box.appendChild(btn);
      box.appendChild(tx);
      return box;
    }

    // Another session's message (#s79) — the card from the left: `⇄`, its sender, then the
    // message as Markdown. Never the person's ❯ card, which is what it used to be drawn as.
    if (b.kind === "peer") {
      var pc = el("div", "pturn blk");
      pc.id = b.id;
      pc.dataset.turn = b.turn;
      pc.dataset.label = b.label;
      var ph = el("div", "pturn-h");
      ph.appendChild(el("span", "pturn-glyph", "⇄"));
      ph.appendChild(el("span", "pturn-from", head.from || "another session"));
      // #s890: a message agent-monitor relay typed is the same card, saying it was relayed, from
      // where, and the task whose note (signed by its sender) holds it.
      var relay = shared.relayOf(head);
      if (relay) {
        var rh = shared.relayHead(relay);
        var rw = el("span", "pturn-what", rh.what);
        rw.title = rh.whatTitle;
        rw.dataset.relay = "";
        ph.appendChild(rw);
        rh.chips.forEach(function (c) {
          var chip = el("span", "pturn-mode", c.text);
          chip.title = c.title;
          chip.dataset.relayChip = c.cls;
          ph.appendChild(chip);
        });
      } else {
        ph.appendChild(el("span", "pturn-what", "another session"));
      }
      if (head.mode) ph.appendChild(el("span", "pturn-mode", head.mode));
      var peerMeta = el("div", "pturn-meta");
      if (b.ts) peerMeta.appendChild(el("span", "ts", fmtTime(b.ts)));
      var peerTime = turnDur(b.dur, b.ans);
      if (peerTime) peerMeta.appendChild(peerTime);
      ph.appendChild(peerMeta);
      pc.appendChild(ph);
      var pb = el("div", "pturn-body prose");
      body.forEach(function (p) { renderPart(p, pb); });
      pc.appendChild(pb);
      pc.appendChild(anchor(b.id));
      return pc;
    }

    // A surfaced attachment — an always-open card with a clickable name that either
    // downloads the embedded content (Blob for text, data: URI for image) or reveals
    // the path in the file manager (served pages only). Exported pages show name only.
    if (b.kind === "attachment") {
        var h = b.head || {};
        var ac = el("div", "amark blk");
        ac.id = b.id;
        ac.appendChild(el("span", "acaret", "▤"));
        // #s296: `edited` is Claude Code telling the model a file changed on disk, not an edit.
        ac.appendChild(el("span", "akind", (h.att_kind === "edited" ? "changed on disk" : h.att_kind || "file") + " "));
        var an = el("span", "aname", h.att_name || "attachment");
        var text = h.att_text, datauri = h.att_datauri, path = h.att_path, href = h.att_href;
        var sig = h.att_sig;
        if (href != null) {
            // Offline bundle: the bytes live at assets/<file>; link straight to them.
            an = el("a", "aname adl", h.att_name || "attachment");
            an.href = href;
            an.download = h.att_name || "attachment";
            an.title = "download";
        } else if (text != null || datauri != null) {
            an.classList.add("adl");
            an.title = "download";
            an.onclick = function () {
                var url = datauri != null ? datauri
                    : URL.createObjectURL(new Blob([text], { type: "text/plain" }));
                var link = el("a");
                link.href = url; link.download = h.att_name || "attachment";
                document.body.appendChild(link); link.click(); link.remove();
                if (datauri == null) setTimeout(function () { URL.revokeObjectURL(url); }, 1000);
            };
        } else if (path != null) {
            an.classList.add("adl");
            var pathAction = shared.referenceAction({ revealSig: sig, reveal: shared.revealHere() });
            an.title = ({ reveal: "reveal in file manager", copy: "copy path" })[pathAction];
            an.onclick = function () {
                // The shared rule decides (html/shared/capabilities.js, #46), the one the
                // app shell applies too. This page asks it with the reveal stamp alone: the
                // file stamp reads the bytes, which is the app shell's preview pane (#s99).
                if (pathAction === "reveal") fetch("__reveal?" + shared.stampQuery({ path: path, sig: sig }));
                // #275: no stamp, nothing the server will act on — copy the path (see the
                // tool-path click, which had the same unsigned reveal).
                else copyText(path).then(function (ok) {
                    var was = an.textContent;
                    an.textContent = ok ? "copied ✓" : "copy blocked";
                    setTimeout(function () { an.textContent = was; }, 1000);
                });
            };
        }
        ac.appendChild(an);
        // #272/#324: a file the page SHOWS from the session's copy (a pasted image, once the client
        // named where it saved the original) is still a file on disk: the file manager beside it,
        // wherever the server offered the reveal stamp.
        // #335/#s29: only for a reader at this machine — a Finder window opens on the monitor's Mac.
        if ((text != null || datauri != null) && path != null && sig && shared.revealHere()) {
            var rv = el("span", "adl areveal", "reveal");
            rv.title = "reveal in file manager";
            rv.onclick = function (ev) {
                ev.stopPropagation();
                fetch("__reveal?" + shared.stampQuery({ path: path, sig: sig })).then(function (r) {
                    rv.textContent = r.ok ? "revealed \u2713" : "not found";
                    setTimeout(function () { rv.textContent = "reveal"; }, 1000);
                }).catch(function () { /* server gone */ });
            };
            ac.appendChild(rv);
        }
        // #261: the size the transcript recorded, beside the name. It rides the same `chips`
        // the tool heads use, so the two pages read it from one place — and both show it, which
        // is what the rendering audit compares them on. A file a compaction put back into
        // context used to be a word and a path, with nothing to tell a nine-line job output
        // from a thousand-line source file.
        var achips = (h.chips || []).map(function (c) { return typeof c === "string" ? c : (c && c.x) || ""; }).filter(Boolean);
        if (achips.length) ac.appendChild(el("span", "asize", "  " + achips.join(" · ")));
        // #16: a PLAN's body renders inline, expandable — served pages embed the text
        // (att_text); an offline bundle fetches its materialized assets/ file on first
        // toggle. A portable single-file export stays name-only by design.
        if (h.att_kind === "plan" && (text != null || href != null)) {
            var pv = el("button", "morebtn planview", "\u25b8 view plan");
            var pb = el("pre", "plan-body");
            if (text != null) pb.textContent = text;
            var fetched = text != null;
            pv.onclick = function (ev) {
                ev.stopPropagation();
                if (!fetched) {
                    fetched = true;
                    fetch(href).then(function (r) { return r.text(); })
                        .then(function (t) { pb.textContent = t; })
                        .catch(function () { pb.textContent = "(could not load " + href + ")"; });
                }
                var openNow = pb.classList.toggle("shown");
                pv.textContent = openNow ? "\u25be hide plan" : "\u25b8 view plan";
            };
            ac.appendChild(pv);
            ac.appendChild(pb);
        }
        // Show images inline. A served/exported page carries the bytes as a data: URI; an
        // offline bundle materializes them to assets/<file> and links via `att_href` — both
        // are valid <img> sources, so the bundle shows the image too (not just a download).
        var imgsrc = datauri != null ? datauri
            : (h.att_kind === "image" && href != null ? href : null);
        if (imgsrc != null) {
            var img = el("img", "aimg");
            img.src = imgsrc; img.alt = h.att_name || "image";
            // #139: inline images are capped at 520px, which for a screenshot means
            // unreadable. Click opens it at full size — the bytes are already here, so
            // this replaces "download it, then open Preview".
            img.title = "Click to view full size";
            ac.appendChild(img);
        }
        return ac;
    }

    // A queued (in-flight) mid-turn prompt not yet picked up by the agent — a dim,
    // always-open "⧗ queued:" marker. Not a turn (no sidebar entry, no clamp).
    if (b.kind === "queue") {
      var qc = el("div", "qmarker blk");
      qc.id = b.id;
      qc.appendChild(el("span", "qcaret", "⧗ queued:"));
      var qmd = el("div", "qmd");
      body.forEach(function (p) { renderPart(p, qmd); });
      qc.appendChild(qmd);
      return qc;
    }

    // Assistant prose — always open, no fold chrome.
    if (b.kind === "assistant") {
      // Only a phase the TRANSCRIPT STATED may restyle the prose. Claude's is inferred from
      // `stop_reason` (`phaseInferred`), and Claude Code itself marks narration and final
      // answer the same, so an inferred phase stays available as data and changes nothing here.
      var stated = b.phase && !b.phaseInferred;
      var phase = stated ? " phase-" + b.phase : "";
      var ab = el("div", "ablock blk" + phase);
      ab.id = b.id;
      if (stated) ab.title = "assistant " + b.phase;
      ab.appendChild(el("span", "adot"));
      var prose = el("div", "prose");
      body.forEach(function (p) { renderPart(p, prose); });
      ab.appendChild(prose);
      return ab;
    }

    // Everything else is a fold.
    var isCmd = b.kind === "command";
    var f = el("div", "fold blk" + (isCmd ? " uturn" : ""));
    f.id = b.id;
    f.dataset.kind = b.kind;
    if (b.tool) f.dataset.tool = b.tool; // drives the tool-use filter
    // A workflow call: the run id is a static fact of the block, and the fleet it launched
    // arrives with the META (it keeps growing long after this block settled), so the members
    // are attached here by `renderFleets` on every poll rather than baked into the record.
    if (b.run) f.dataset.run = b.run;
    f.dataset.open = b.open ? "1" : "0";
    if (b.turn != null) {
      f.dataset.turn = b.turn;
      f.dataset.label = b.label;
    }

    var h = el("div", "fold-h");
    h.tabIndex = 0;
    h.setAttribute("role", "button");
    h.setAttribute("aria-expanded", b.open ? "true" : "false");
    h.appendChild(el("span", "chev", "▸"));

    if (isCmd) {
      h.appendChild(el("span", "caret", "❯"));
      h.appendChild(el("span", "cmd-badge", head.badge));
      h.appendChild(el("span", "cmd-preview", head.preview || ""));
      chips(head, h);
      if (b.ts) h.appendChild(el("span", "ts", fmtTime(b.ts)));
      var commandTime = turnDur(b.dur, b.ans);
      if (commandTime) h.appendChild(commandTime);
    } else if (head.summary) {
      h.appendChild(el("span", "summary", head.summary));
      chips(head, h);
    } else if (head.badge) {
      // A sub-agent spawn/completion: an agent-hued dot + the "Agent" badge + a
      // "type: description" preview + the status chip (launched / completed / …).
      h.appendChild(el("span", "tool-dot"));
      h.appendChild(el("span", "tool-name", head.badge));
      if (head.preview) h.appendChild(el("span", "tool-target", head.preview));
      chips(head, h);
      // Cross-agent navigation (multi-file bundles): the id is a link to the agent's
      // own stream. A full page load carries the new `?session=`.
      if (head.child) {
        var alink = el("a", "agent-open", "↵ " + (head.child_id || "open"));
        alink.href = head.child;
        alink.title = "Open this agent's transcript (this tab)";
        h.appendChild(alink);
        var ant = el("span", "agent-newtab", "⧉");
        ant.title = "Open in a new tab";
        ant.dataset.href = head.child;
        h.appendChild(ant);
      }
    } else {
      if (head.dot) h.appendChild(el("span", "tool-dot"));
      var toolName = shared.toolHead(head).name;
      if (toolName) h.appendChild(el("span", "tool-name", toolName));
      if (head.target) {
        if (head.artifact && head.artifact.url) {
          // An artifact publish is labelled by the artifact; make the label the LINK. This
          // is the one tool header that points somewhere a reader can go, and the URL is
          // the only durable handle the call leaves behind.
          var art = el("a", "artifact-link", head.target);
          art.href = head.artifact.url;
          art.target = "_blank";
          art.rel = "noopener";
          art.title = head.artifact.desc || head.artifact.url;
          h.appendChild(art);
        } else if (head.path) {
          // A file-acting tool: clicking the path reveals the file. On a served
          // (live) page the click hits the local /__reveal endpoint (browsers
          // block http→file:// navigation); a standalone file:// page follows the
          // native file:// link. Clicking elsewhere on the header still folds.
          h.appendChild(toolPathLink(head, head.target));
        } else {
          h.appendChild(el("span", "tool-target", head.target));
        }
      }
      chips(head, h);
    }
    h.appendChild(anchor(b.id));
    f.appendChild(h);

    var fb = el("div", "fold-b");
    // An agent's own question to the reader (#121): the card — its words, its two states and
    // its markup — is the shared module's, the same one the app shell draws.
    if (shared.isInteraction(head.interaction)) {
      fb.insertAdjacentHTML("beforeend", shared.interactionHtml(head.interaction, head.target, CLASSIC_INTERACTION));
    }
    // #275: every file a send delivered, each offered like the header's path — which can name
    // only the first and count the rest.
    if (head.files && head.files.length > 1) {
      var delivered = el("div", "delivered");
      delivered.appendChild(el("span", "delivered-lead", "Delivered"));
      head.files.forEach(function (offer) {
        delivered.appendChild(toolPathLink(offer, offer.path.split("/").pop() || offer.path));
      });
      fb.appendChild(delivered);
    }
    body.forEach(function (p) { renderPart(p, fb); });
    f.appendChild(fb);
    // §8.2 / #189 the header target's form, through the ONE function that owns it — which also
    // stamps `dataset.full`, so a rebuilt element and the next click agree about which step of
    // the cycle it is on. The reader's own choice wins when they have made one; otherwise an
    // authored-open fold shows its whole command, as it always has.
    setTargetFull(f, b.id && userFulls[b.id] !== undefined ? userFulls[b.id] === 1 : !!b.open);
    return f;
  }

  // ── #53 synthesized Back for ⧉ new-tab children ──────────────────────
  // A child opened in a NEW tab starts with empty history: Back is dead, and the
  // way home is scrolling to the breadcrumb. When this page is a fresh-history tab
  // in a multi-agent bundle AND knows its parent (the meta's ancestors), rewrite
  // the lone history entry to the parent's URL and push the child back on — so
  // Back IS the breadcrumb. Real same-tab history is left untouched (no doubled
  // Back stop); a deep-linked child with no ancestry keeps its dead Back.
  var renderedSession = null; // the ?session this document rendered (multi only)
  var historySynth = false;
  function synthesizeBack(ancestors) {
    if (historySynth || !multi || history.length > 1) return;
    if (!ancestors || !ancestors.length) return;
    var parent = ancestors[ancestors.length - 1];
    try {
      var childUrl = location.href;
      history.replaceState(null, "", "?session=" + encodeURIComponent(parent.id));
      history.pushState(null, "", childUrl);
      historySynth = true;
    } catch (e) { /* sandboxed / file:// — leave Back as-is */ }
  }
  window.addEventListener("popstate", function () {
    // Back/Forward across the synthesized entries: agent switches are full page
    // loads in this viewer, so reload whenever the URL's session differs from the
    // one this document rendered.
    var cur = new URLSearchParams(location.search).get("session") || document.body.dataset.root;
    if (renderedSession != null && cur !== renderedSession) location.reload();
  });

  // A session id is a uuid; its first group identifies it among a machine's sessions
  // without eating the bar. Codex wraps that uuid in `rollout-<datetime>-<uuid>`, so
  // find a trailing uuid before shortening instead of rendering every Codex id as
  // the identical `rollout-`. The full value stays in the title and on the clipboard.
  // The short form of a session id is shared with the app shell (html/shared/ids.js, #50),
  // so a rail row, this header and that header agree on what a reader sees.
  var snipId = shared.snipId;

  // #139: show an image at full size over the page. Built on demand and torn down on
  // close, so a session with hundreds of screenshots carries no standing DOM for them.
  // #228 — the enlarged image zooms and pans, fitted to the screen on open. The behaviour is
  // the shared module's (html/shared/image-view.js), so this page and the app shell's preview
  // pane answer the same gestures. The stage is a box INSIDE the backdrop:
  // clicks on the backdrop still close, and the stage clips a magnified image instead of
  // letting it cover the caption and the close affordance.
  function imageStage(box, src, alt) {
    var stage = el("div", "lb-stage");
    var img = el("img");
    img.src = src;
    img.alt = alt || "";
    stage.appendChild(img);
    var bar = el("div", "lb-zoom");
    function button(cls, label, title, fn) {
      var b = el("button", cls, label);
      b.type = "button";
      b.title = title;
      b.onclick = function (ev) { ev.stopPropagation(); fn(); };
      bar.appendChild(b);
      return b;
    }
    // The bar is built BEFORE the view, because `createImageView` fits the image — and so calls
    // `onChange` — synchronously while constructing. Building it after left `level` undefined at
    // that first call and threw, which took the click handler down with it and opened nothing.
    var view = null;
    button("lb-zoom-btn", "\u2212", "Zoom out (\u2212)", function () { view.zoomBy(1 / 1.25); });
    var level = button("lb-zoom-level", "100%", "Fit to screen (0)", function () { view.fit(); });
    button("lb-zoom-btn", "+", "Zoom in (+)", function () { view.zoomBy(1.25); });
    button("lb-zoom-btn lb-zoom-actual", "1:1", "Actual size (1)", function () { view.actual(); });
    view = shared.createImageView(stage, img, {
      onChange: function (st) { level.textContent = st.percent + "%"; },
    });
    stage.appendChild(bar);
    box.appendChild(stage);
    return { stage: stage, img: img, view: view };
  }

  function lightbox(src, alt) {
    var box = el("div", "lightbox");
    var shown = imageStage(box, src, alt);
    var cap = el("div", "lb-cap", alt || "");
    box.appendChild(cap);
    function close() {
      shown.view.destroy();
      box.remove();
      document.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", onResize);
    }
    function onKey(ev) {
      if (ev.key === "Escape") { ev.stopPropagation(); close(); }
    }
    function onResize() { shown.view.sync(); }
    // Anywhere outside the stage closes; the stage is where the reader works.
    box.addEventListener("click", function (ev) { if (!ev.target.closest(".lb-stage")) close(); });
    document.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", onResize);
    document.body.appendChild(box);
  }

  // Save bytes the page made as an ordinary download — the viewport history's export (⧗).
  function saveBlob(path, blob) {
    var url = URL.createObjectURL(blob);
    var a = el("a");
    a.href = url;
    a.download = path.split("/").pop() || "download";
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(function () { URL.revokeObjectURL(url); }, 1000);
  }

  // Total messages — what a reader means by the word: the top-level user and assistant
  // records. Tool calls, thinking and activity are already counted separately ("calls" in
  // the session bits). Counted CLIENT-side from the records the page already holds, so the
  // number is live, identical across dump/live/monitor, and costs no wire or stream change
  // (a SessionMeta counter would have to survive a durable resume, which means a fold-version
  // bump and a machine-wide cache rebuild — not worth it for a display row).
  function messageCount() {
    var n = 0;
    for (var i = 0; i < records.length; i++) {
      var k = records[i].kind;
      if (k === "user" || k === "peer" || k === "assistant") n++;
    }
    return n;
  }
  // The value must track CONTENT, not meta refreshes: in the pull path renderMeta runs
  // before this reply's blocks are applied, so the row it draws is one tick stale — and an
  // idle tick carries no meta at all while a static page renders meta exactly once. This
  // runs after every apply (from postRender), updating the row in place — or CREATING it,
  // because on a no-usage session the first renderMeta saw zero records, drew an empty box,
  // and no later meta refresh ever comes on a quiet session.
  function refreshMessageRow() {
    var n = messageCount();
    var v = $("umsg-v");
    if (v) {
      if (v.textContent !== String(n)) v.textContent = String(n);
      return;
    }
    if (!n) return;
    var box = $("usage");
    if (!box) return;
    if (!box.children.length) box.appendChild(el("div", "side-head", "Usage"));
    var r = el("div", "urow");
    r.appendChild(el("span", null, "messages"));
    var val = el("span", null, String(n));
    val.id = "umsg-v";
    r.appendChild(val);
    box.insertBefore(r, box.children[1] || null); // first row, right under the head
  }

  function renderMeta(m) {
    if (m.version && vw) vw.version = m.version;
    // #s966: the server sends a meta record whenever the usage moves, so the title, the session's
    // bits and the duration line are written only where they differ, and the id keeps its node: on
    // a phone it is a tap target in the masthead, and a touch that began on a node taken out ends
    // on none (on iOS even a write that changes nothing costs a tap its click).
    if (m.title) {
      if (document.title !== m.title) document.title = m.title;
      var titleEl = $("title");
      if (titleEl.textContent !== m.title) titleEl.textContent = m.title;
    }
    // #127: which session, where, and how big now live in the fixed top bar, so they stay
    // readable at any scroll depth. The masthead below keeps the title and the duration —
    // showing the same four facts twice, both visible at once, is worse than either. On a phone
    // the bits themselves move into the masthead (`placeBits`, #s963), still shown once.
    var bar = $("sessionbits");
    var sid = $("sid");
    if (!sid) {
      sid = el("span");
      sid.id = "sid";
      bar.insertBefore(sid, bar.firstChild);
    }
    var sidLabel = snipId(m.sid || ""), sidTip = (m.sid || "") + " — click to copy transcript path";
    if (sid.dataset.label !== sidLabel) sid.dataset.label = sidLabel;
    if (!sid._copied && sid.textContent !== sidLabel) sid.textContent = sidLabel;
    if (sid.title !== sidTip) sid.title = sidTip;
    if (sid.dataset.path !== (m.path || "")) sid.dataset.path = m.path || "";
    var cwd = bar.querySelector(".sb-cwd");
    if (m.cwd) {
      if (!cwd) {
        cwd = el("span", "sb-cwd");
        sid.after(cwd);
      }
      if (cwd.textContent !== m.cwd) cwd.textContent = m.cwd;
      if (cwd.title !== m.cwd) cwd.title = m.cwd;
    } else if (cwd) cwd.remove();
    var bits = [];
    if (m.turns != null) bits.push(m.turns + " turn" + (m.turns === 1 ? "" : "s"));
    if (m.tools != null) bits.push(m.tools + " call" + (m.tools === 1 ? "" : "s"));
    var counts = bar.querySelector(".sb-counts"), countsText = bits.join(" · ");
    if (countsText) {
      if (!counts) {
        counts = el("span", "sb-counts");
        bar.appendChild(counts);
      }
      if (counts.textContent !== countsText) counts.textContent = countsText;
    } else if (counts) counts.remove();

    // #s972: the offline bundle puts the session's duration at the record's top level, the served
    // page's stream and pull inside `usage` (`usage_json(m, true)`); either is the session's span.
    var meta = $("meta");
    var secs = m.duration_secs != null ? m.duration_secs : (m.usage || {}).duration_secs;
    var d = fmtDur(secs), dur = meta.firstElementChild;
    if (d && dur && meta.childNodes.length === 1) {
      if (dur.textContent !== d) dur.textContent = d;
    } else if (d || meta.firstChild) {
      meta.textContent = "";
      if (d) meta.appendChild(el("span", null, d));
    }

    var u = m.usage || {};
    var usageBox = $("usage");
    var box = el("div");
    // Some agents (QoderWork) emit a usage object that is ALL ZEROS with no model — no real
    // token accounting. Showing "0 tok / 0 tok" and no cost is noise, so omit the whole Usage
    // block when there is nothing to report. (`compacted` is a real signal even at 0 tokens —
    // it keeps the block, but not the token rows; see #152 below.) A null cost with
    // `cost_partial` is different: token usage exists, but no observed model has a known price.
    var usageCost = u.cost || (u.cost_partial ? "unpriced" : null);
    var hasTokens = (u.input && u.input !== "0") || (u.output && u.output !== "0") ||
                    (u.cache_read && u.cache_read !== "0") || usageCost;
    // #152's guard, SCOPED to the usage box it is about. It used to `return` out of the whole
    // meta renderer, which silently dropped everything rendered below it — the task panel, the
    // ancestor crumbs, the Back synthesis, and the Agents menu — for exactly the sessions the
    // guard targets: a QoderWork session that never compacted lost its 12 live todos and its
    // 7-child agent menu to a check about token rows.
    //
    // The message count keeps the box alive on its own: it is real information for every
    // session, including the no-usage agents the token guard exists for.
    var msgs = messageCount();
    if (hasTokens || u.compacted || msgs > 0) {
      box.appendChild(el("div", "side-head", "Usage"));
      var row = function (k, v, cls, vid) {
        var r = el("div", "urow" + (cls ? " " + cls : ""));
        r.appendChild(el("span", null, k));
        var val = el("span", null, v);
        if (vid) val.id = vid;
        r.appendChild(val);
        box.appendChild(r);
      };
      // Above the token rows: it exists for every agent where the tokens may not, and the
      // value cell is addressable so `refreshMessageRow` can track live growth in place.
      row("messages", String(msgs), null, "umsg-v");
      // #152: the token rows are drawn only when there ARE tokens. `compacted` keeps the
      // block alive (it is real information — "24× compacted, 4.0M dropped"), but it must not
      // drag three "0 tok" rows in with it: QoderWork never reports usage, so for its
      // compacted sessions — 17 of them here — the panel was three zeros and one fact.
      if (hasTokens) {
        row("input", (u.input || "0") + " tok");
        row("output", (u.output || "0") + " tok");
        row("cache read", (u.cache_read || "0") + " tok");
      }
      // #108: only sessions that actually compacted get a row, so the panel keeps its shape.
      // Without it the token totals look inexplicable beside a short-looking replay.
      if (u.compacted) row("compacted", u.compacted);
      if (usageCost) row("est. cost", usageCost, "total");
      // #240: what Claude Code itself recorded, beside our estimate rather than instead of it.
      // Its own figure covers only the window its process was running, so the row carries that
      // window — see `reportedCostDisplay`, which is shared with the app shell so the two pages
      // phrase it identically.
      var reported = shared.reportedCostDisplay(u.reported);
      if (reported) {
        var rr = el("div", "urow total reported");
        rr.appendChild(el("span", null, "client cost"));
        var rv = el("span", null, reported.label);
        if (reported.note) rv.appendChild(el("small", "urow-note", reported.note));
        rr.appendChild(rv);
        rr.title = reported.title;
        box.appendChild(rr);
      }
      // Credits-billed agents (Qoder): zero tokens, no USD — credits are the cost figure.
      if (u.credits) row("credits", u.credits, "total");
    }

    var speeds = (u.ans_speed || []).filter(function (a) { return shared.answerRate(a); });
    var lastSpeed = shared.answerRate(u.ans_last);
    if (speeds.length || lastSpeed) {
      box.appendChild(el("div", "side-head", "Answer speed"));
      speeds.forEach(function (a) {
        var r = el("div", "urow");
        r.appendChild(el("span", null, a.model));
        r.appendChild(el("span", null, shared.answerRate(a)));
        box.appendChild(r);
      });
      if (lastSpeed) {
        var last = el("div", "urow");
        last.appendChild(el("span", null, "last answer"));
        last.appendChild(el("span", null, lastSpeed));
        box.appendChild(last);
      }
    }
    // A block-only pull can carry the same answer readings: retain the mounted rows (#s731).
    if (usageBox.innerHTML !== box.innerHTML) usageBox.innerHTML = box.innerHTML;

    // Latest persisted runtime snapshot. These facts come from transcript records (not the
    // viewer's current process), so a historical export can retain the context/settings/limits
    // that Codex showed while the session was running.
    // #s973: drawn aside and written only where a row differs (`syncKids`), as the usage box is.
    var rt = u.runtime || null;
    var rbox = $("runtime"), rrows = [];
    if (rt) {
      rrows.push(el("div", "side-head", "Runtime"));
      var rrow = function (k, v) {
        if (v == null || v === "") return;
        var r = el("div", "urow");
        r.appendChild(el("span", null, k));
        r.appendChild(el("span", null, String(v)));
        rrows.push(r);
      };
      if (rt.context_left != null) {
        rrow("context", rt.context_left + "% left");
      } else if (rt.context_used_tokens && rt.context_window_tokens) {
        rrow("context", rt.context_used_tokens + " / " + rt.context_window_tokens);
      }
      rrow("effort", rt.effort);
      rrow("mode", rt.mode);
      rrow("sandbox", rt.sandbox);
      rrow("approvals", rt.approvals);
      rrow("permission", rt.permission);
      rrow("service tier", rt.tier);
      rrow("plan", rt.plan);
      rrow("client", rt.client);
      // #62: a fact this agent's format records but the transcript has not said yet is
      // "unknown" — said out loud, so it is not read as "this agent has no such thing".
      // A fact the format never records is simply not a row here.
      shared.runtimeRows(rt).forEach(function (r) { if (r.state === "unknown") rrow(r.label, "unknown"); });
      var limitLabel = function (w) {
        if (!w) return null;
        var mins = w.window_minutes || 0;
        var span = mins % 10080 === 0 ? (mins / 10080) + "w" :
                   mins % 1440 === 0 ? (mins / 1440) + "d" :
                   mins % 60 === 0 ? (mins / 60) + "h" : mins + "m";
        var value = Math.round(w.used_percent) + "% used";
        if (w.resets_at) value += " · resets " + new Date(w.resets_at * 1000).toLocaleString();
        return [span + " limit", value];
      };
      [rt.primary, rt.secondary].forEach(function (w) {
        var label = limitLabel(w);
        if (label) rrow(label[0], label[1]);
      });
      if (rt.reached) rrow("limit reached", rt.reached);
    }
    syncKids(rbox, rrows, rowKey);

    renderTasks(m.tasks);
    renderCrumbs(m.ancestors);
    synthesizeBack(m.ancestors);
    // In a multi-agent tree (this session has children, or is itself a sub-agent) the box
    // is always shown — grayed on a childless leaf. A standalone session hides it entirely.
    var inTree = (m.children && m.children.length) || (m.ancestors && m.ancestors.length);
    renderAgentMenu(m.children, inTree);
    renderFleets(m.runs);
  }

  // A workflow call launches N agents whose roster lives outside the transcript and keeps
  // changing after the call itself is settled — so it can never be part of the block record.
  // The server ships it in the meta on every poll; this hangs each run's members under the
  // block that launched it, replacing whatever was there before (the list only grows, but
  // titles and running flags change as agents return).
  var fleetRuns = {};   // run id -> its members, as of the last meta
  function renderFleets(runs) {
    if (runs) {
      runs.forEach(function (r) { fleetRuns[r.run] = r.members || []; });
    }
    Array.prototype.forEach.call(
      document.querySelectorAll("#stream [data-run]"),
      function (host) { fillFleet(host, host.dataset.run); }
    );
  }

  // Fill ONE launch block's fleet. Called both when a meta arrives (the roster changed) and
  // when the virtualizer materializes the block (it may not have existed when the meta did) —
  // so it is idempotent and rebuilds the list rather than appending to it.
  function fillFleet(host, run) {
    var members = fleetRuns[run];
    if (!members || !members.length) return;
    var box = host.querySelector(":scope > .fleet");
    if (!box) {
      box = el("div", "fleet");
      host.appendChild(box);
    }
    box.textContent = "";
    // #241: a run that declared phases reads as its phases. `fleetGroups` is shared with the app
    // shell so the two pages cannot group it differently; a run that named none comes back as a
    // single unnamed group and draws exactly the flat list it always did.
    shared.fleetGroups(members).forEach(function (g) {
      if (g.phase) box.appendChild(el("div", "fleet-phase", g.phase));
      g.members.forEach(function (m) {
        var row = el("div", "fleet-row");
        row.appendChild(el("span", "fleet-dot" + (m.running ? " on" : ""), m.running ? "◍" : "◉"));
        var a = el("a", "fleet-name", m.title || m.id);
        a.href = "?session=" + encodeURIComponent(m.id);
        row.appendChild(a);
        row.appendChild(el("span", "fleet-id", m.id));
        box.appendChild(row);
      });
    });
  }


  // The session's task/todo panel (#15, a topbar dropdown since #70 — the sidebar
  // slot was too small to read): fed by the meta record (op-log state merged with
  // the live task files server-side). Each row: status glyph + #id + subject
  // (activeForm for the in-progress one); click toggles the description +
  // dependency details inline. The whole control hides when the session has no
  // tasks; the panel's open state and expanded rows survive live meta refreshes.
  // #s973: the server sends a meta record whenever the usage moves, so the list is drawn aside
  // and only the cards and section heads that differ are written (`syncKids`); a card a finger
  // is on keeps its node, and a refresh that changes nothing writes nothing.
  // #83 the floating task panel: finished → running → pending, IDs ascending in each
  // section. While auto-focus is engaged (default; ⌖ re-engages after a manual
  // scroll), every refresh that changes the list re-centers the viewport on the MIDDLE of
  // the running section — so as the agent finishes tasks and picks up new ones, done items
  // visibly scroll up through the panel.
  var taskAutoFocus = true;
  function renderTasks(tasks) {
    var wrap = $("tasknav"), box = $("taskbox"), btn = $("btn-tasks");
    if (!wrap || !box || !btn) return;
    if (!tasks || !tasks.length) {
      setDisplay(wrap, "none");
      taskPanel(false);
      if (box.firstChild) box.textContent = "";
      return;
    }
    // Preserve which details are expanded across live meta refreshes.
    var openIds = {};
    all("#taskbox .task-item.open").forEach(function (t) { openIds[t.dataset.tid] = 1; });
    setDisplay(wrap, "");
    var open = tasks.filter(function (t) { return t.status !== "Completed"; }).length;
    var label = btn.querySelector(".tf-label");
    menuLabel(label, "Tasks (" + open, " open", ")");
    var title = $("tp-title"), titleText = "Session tasks — " + open + " open";
    if (title && title.textContent !== titleText) title.textContent = titleText;
    var byId = function (a, b) {
      var na = parseInt(a.id, 10), nb = parseInt(b.id, 10);
      if (!isNaN(na) && !isNaN(nb)) return na - nb;
      return String(a.id).localeCompare(String(b.id));
    };
    var done = tasks.filter(function (t) { return t.status === "Completed"; }).sort(byId);
    var run = tasks.filter(function (t) { return t.status === "InProgress"; }).sort(byId);
    var pend = tasks.filter(function (t) {
      return t.status !== "Completed" && t.status !== "InProgress";
    }).sort(byId);
    // The wire names a task's edges `blocked_by`/`blocks`; the card reads the board's names.
    function card(t) {
      return {
        id: t.id, subject: t.subject, status: t.status, description: t.description,
        owner: t.owner, created: t.created, claimed: t.claimed, completed: t.completed,
        updated: t.updated, outcome: t.outcome, accept: t.accept, checks: t.checks,
        deferred: t.deferred, deferred_reason: t.deferred_reason, log: t.log,
        blockedBy: t.blocked_by || [], blocks: t.blocks || [],
        top_level: t.top_level, follows_up: t.follows_up,
      };
    }
    function item(t) {
      var it = el("div", "task-item" + (openIds[t.id] ? " open" : ""));
      it.dataset.tid = t.id;
      // The glyph and the row's meta line are the shared module's (#125) — the queue's own
      // board vocabulary, on both pages.
      var row = el("div", "task-row" + (t.status === "Completed" ? " done" : t.status === "InProgress" ? " active" : ""));
      row.appendChild(el("span", "task-glyph", shared.taskGlyph(t.status, t.deferred)));
      row.appendChild(el("span", "task-id", "#" + t.id));
      // #125: a transcript that only ever UPDATED a task never saw its subject, and the
      // title is not recoverable — the tool result says "Updated task #5 status" and
      // nothing more. "(untitled)" read as a broken task; this says what is actually
      // true, beside the #id that already identifies the row.
      var subj = t.subject || shared.TASK_NO_TITLE;
      if (t.status === "InProgress" && t.active_form) subj += " · " + t.active_form;
      row.appendChild(el("span", "task-subj", subj));
      it.appendChild(row);
      // A second line when there is something to say — who holds it, what blocks it, what
      // gates it, whether it is parked (#125). Nothing to say leaves the row one line.
      var meta = shared.taskRowMeta(card(t));
      if (meta) it.appendChild(el("div", "task-meta", meta));
      var det = el("div", "task-det");
      det.insertAdjacentHTML("beforeend", shared.taskCardHtml(card(t), CLASSIC_TASK));
      it.appendChild(det);
      return it;
    }
    var want = [];
    function section(name, list) {
      if (!list.length) return;
      want.push(el("div", "task-sec", name));
      list.forEach(function (t) { want.push(item(t)); });
    }
    section("Finished", done);
    section("Running", run);
    section("Pending", pend);
    if (syncKids(box, want, taskKey) && taskAutoFocus) centerTasks();
  }
  // A task card is named by its task, a section head by its words (#s973).
  function taskKey(n) {
    if (n.nodeType !== 1) return null;
    if (n.dataset.tid != null) return "t:" + n.dataset.tid;
    return n.className === "task-sec" ? "s:" + n.textContent : null;
  }
  // A row of the runtime box or a crumb is named by its class and its first words (#s973).
  function rowKey(n) {
    return n.nodeType === 1 ? n.className + "|" + (n.firstChild ? n.firstChild.textContent : "") : null;
  }
  // A display written only where it differs: in Chrome a same-value write queues no mutation, but
  // the compare is what says so (#s973).
  function setDisplay(e, v) {
    if (e.style.display !== v) e.style.display = v;
  }
  // #s973: make `box`'s children the nodes `want` lists, in order, keeping each child that reads
  // exactly as the one wanted under the same key (`isEqualNode`: its attributes, words and
  // children) and writing only the others. The server sends a meta record whenever the usage
  // moves, and a card, a row or a crumb drawn again under a finger is a tap target gone; on iOS
  // even a write that changes nothing costs a tap its click (page-performance.md). `keyOf(node)`
  // names a node, null for one never kept. What is not kept is taken out first, so a kept node is
  // not moved to close the gap it leaves. Says whether it wrote anything.
  function syncKids(box, want, keyOf) {
    var have = Object.create(null), kept = new Set(), wrote = false;
    Array.prototype.forEach.call(box.childNodes, function (c) {
      var k = keyOf(c);
      if (k != null && !(k in have)) have[k] = c;
    });
    var nodes = want.map(function (w) {
      var k = keyOf(w), h = k != null && k in have ? have[k] : null;
      if (h) delete have[k];
      if (!h || !h.isEqualNode(w)) return w;
      kept.add(h);
      return h;
    });
    Array.prototype.slice.call(box.childNodes).forEach(function (c) {
      if (kept.has(c)) return;
      box.removeChild(c);
      wrote = true;
    });
    var at = box.firstChild;
    nodes.forEach(function (n) {
      if (n === at) {
        at = at.nextSibling;
        return;
      }
      box.insertBefore(n, at);
      wrote = true;
    });
    return wrote;
  }
  // Scroll the panel so the middle of the running section sits mid-viewport; with no
  // running tasks, center the FINISHED/PENDING BOUNDARY — where work will resume
  // (#100). The "Pending" section header sits exactly there, since sections render
  // finished → running → pending; with nothing pending, the end of the list is the
  // boundary. Rect-based positions, not offsetTop: the items' offsetParent is the
  // FIXED PANEL (the nearest positioned ancestor), so offsetTop carries the head
  // bar's height as a constant error in #taskbox scroll coordinates — invisible when
  // the panel was tall, off-center at the #100 compact height.
  function centerTasks() {
    var box = $("taskbox"), panel = $("taskpanel");
    if (!box || !panel || !panel.classList.contains("on")) return; // hidden ⇒ rects are 0; reopening recenters
    var boxTop = box.getBoundingClientRect().top;
    // Layout position within the scrolled content — scroll-invariant.
    function at(elm) { return elm.getBoundingClientRect().top - boxTop + box.scrollTop; }
    var rows = all("#taskbox .task-row.active").map(function (r) { return r.parentElement; });
    var mid;
    if (rows.length) {
      var last = rows[rows.length - 1];
      mid = (at(rows[0]) + at(last) + last.getBoundingClientRect().height) / 2;
    } else {
      var secs = all("#taskbox .task-sec");
      var pendSec = secs.filter(function (s2) { return s2.textContent === "Pending"; })[0];
      mid = pendSec ? at(pendSec) + pendSec.getBoundingClientRect().height / 2 : box.scrollHeight;
    }
    box.scrollTop = Math.max(0, mid - box.clientHeight / 2);
  }

  // The breadcrumb bar: `↑ <parent> › <current>`. Navigation steps up ONE level — to the
  // session that spawned this one — so the affordance is an up-arrow to the immediate
  // parent, not a home icon (which would imply a jump straight to the main session that the
  // server can't always make: a directly-opened deep link only knows its immediate parent).
  // To climb several levels, step up one at a time. If this view was opened in a *new tab*
  // (via ⧉), clicking ↑ closes this tab and returns to the parent's already-open tab
  // (handled in the click router); otherwise the link just navigates this tab.
  function renderCrumbs(ancestors) {
    var nav = $("crumbs");
    if (!nav) return;
    // #140: the crumb lives in the masthead, which scrolls away — and inside the monitor
    // the view is an iframe, so the browser's Back button is not a way up either. The
    // toolbar carries a persistent twin of the same step-up.
    // #s973: every meta record comes here, so the crumbs and the ↑ are written only where they
    // differ, and a crumb keeps its node.
    var btn = $("btn-up");
    if (!ancestors || !ancestors.length) {
      if (nav.firstChild) nav.textContent = "";
      setDisplay(nav, "none");
      if (btn) setDisplay(btn, "none");
      return;
    }
    var parent = ancestors[ancestors.length - 1]; // the immediate (spawning) parent
    var tip = "Back to the parent session — " + (parent.title || parent.id);
    if (btn) {
      setDisplay(btn, "");
      if (btn.dataset.parent !== String(parent.id)) btn.dataset.parent = parent.id;
      if (btn.title !== tip) btn.title = tip;
    }
    var up = el("a", "crumb crumb-up", "↑ " + (parent.title || parent.id));
    up.href = "?session=" + encodeURIComponent(parent.id);
    up.dataset.parent = parent.id;
    up.title = tip;
    syncKids(nav, [up, el("span", "crumb-sep", "›"), el("span", "crumb crumb-cur", document.title || "current")], rowKey);
    setDisplay(nav, "");
  }

  // The "Agents ▾" menu: this session's sub-agents, **active first, then waiting (#s929), then
  // done**, each in launch order (the server ships `children` in spawn order with a `running`
  // flag, and `waiting` on one waiting on its own background work). The
  // box is **always present** — a leaf sub-agent (no children of its own) shows it grayed
  // and non-interactive, so the control never appears/disappears between views. In a LIVE
  // session it shows even before any agent exists (#70): a spawn can arrive at any moment,
  // and a control materializing out of nowhere is more surprising than a grayed one.
  // Each item navigates to that agent's stream (click = this tab; the ⧉ icon = a new tab).
  // The "Artifacts ▾" menu: what this session PUBLISHED, one row per artifact.
  //
  // Derived client-side from the records the page already holds, deliberately — the same
  // trade-off `messageCount()` documents. A `SessionMeta` roster would have to survive a
  // durable resume, which means a fold-version bump and a machine-wide cache rebuild; this
  // needs neither, and the facts are all in the blocks already.
  //
  // Grouped by URL and never by file path: the URL is the artifact's stable identity, so a
  // deck republished twelve times is ONE row (the session that motivated this made twenty
  // calls that address two decks). The latest publish wins for the description — that is the
  // one the artifact currently has.
  function collectArtifacts() {
    var by = {}, order = [];
    function scan(b) {
      var a = b.head && b.head.artifact;
      if (a && a.url) {
        if (!by[a.url]) { by[a.url] = { url: a.url, n: 0 }; order.push(a.url); }
        var e = by[a.url];
        e.n++;
        e.name = a.name || e.name;
        e.icon = a.icon || e.icon;
        e.desc = a.desc || e.desc;
      }
      (b.body || []).forEach(function (p) {
        if (p.p === "blocks") p.items.forEach(scan);
      });
    }
    records.forEach(scan);
    return order.map(function (u) { return by[u]; });
  }

  function renderArtifactMenu() {
    var wrap = $("artifactnav"), items = $("artifactitems"), btn = $("btn-artifacts");
    if (!wrap || !items || !btn) return;
    var list = collectArtifacts();
    // ALWAYS present, grayed when the session published nothing — the same rule the Agents
    // box follows, and for the same reason: a control that appears and disappears between
    // views cannot be found, and its absence is indistinguishable from a bug. (It was hidden
    // when empty at first, on the theory that a control for an unused capability is noise.
    // The first person to look for it on a session without artifacts could not tell whether
    // the feature was missing or merely inapplicable, which settled the trade-off.)
    wrap.style.display = "";
    var label = btn.querySelector(".tf-label");
    btn.classList.toggle("disabled", list.length === 0);
    if (!list.length) {
      menuLabel(label, "Artifacts");
      artifactMenu(false);
      items.textContent = "";
      return;
    }
    menuLabel(label, "Artifacts (" + list.length + ")");
    items.textContent = "";
    list.forEach(function (a) {
      var row = el("a", "artifact-item");
      row.href = a.url;
      row.target = "_blank";
      row.rel = "noopener";
      row.title = a.desc || a.url;
      if (a.icon) row.appendChild(el("span", "artifact-icon", a.icon));
      row.appendChild(el("span", "artifact-name", a.name || a.url));
      if (a.desc) row.appendChild(el("span", "artifact-desc", a.desc));
      if (a.n > 1) row.appendChild(el("span", "artifact-count", "\u00d7" + a.n));
      items.appendChild(row);
    });
  }

  function renderAgentMenu(children, inTree) {
    var wrap = $("agentnav"), items = $("agentitems"), btn = $("btn-agents");
    if (!wrap || !items || !btn) return;
    var show = inTree || !!document.body.dataset.poll;
    wrap.style.display = show ? "" : "none";
    if (!show) return;
    var n = (children && children.length) || 0;
    btn.classList.toggle("disabled", n === 0);
    var label = btn.querySelector(".tf-label");
    menuLabel(label, n ? "Agents (" + n + ")" : "Agents");
    if (!n) { agentMenu(false); items.textContent = ""; return; }
    items.textContent = "";
    // #s929: an agent waiting on its own background work (`waiting`, never with `running`) is
    // neither active nor done: it has its group between them until its next report.
    var active = children.filter(function (c) { return c.running; });
    var waiting = children.filter(function (c) { return !c.running && c.waiting; });
    var done = children.filter(function (c) { return !c.running && !c.waiting; });
    function section(label, list) {
      if (!list.length) return;
      items.appendChild(el("div", "agent-sec", label + " (" + list.length + ")"));
      list.forEach(function (c) {
        var href = "?session=" + encodeURIComponent(c.id);
        var a = el("a", "agent-item" + (c.running ? " running" : c.waiting ? " waiting" : ""));
        if (c.waiting) a.title = "Waiting on its own background work until its next report";
        a.href = href;
        a.appendChild(el("span", "agent-dot"));
        a.appendChild(el("span", "agent-name", c.title || c.id));
        if (c.type) a.appendChild(el("span", "agent-type", c.type));
        var nt = el("span", "agent-newtab", "⧉");
        nt.title = "Open in a new tab";
        nt.dataset.href = href;
        a.appendChild(nt);
        items.appendChild(a);
      });
    }
    section("Active", active);
    section("Waiting", waiting);
    section("Completed", done);
  }

  // Append one turn to the sidebar (live sessions grow it). Keyed by the turn's
  // stable id: a record re-emitted through any feed (a provisional resend, a
  // resync) UPDATES its entry in place, so the sidebar can never show a turn
  // twice (#88).
  function addTurn(b) {
    var label = b.turn + " \u00b7 " + b.label;
    var exist = turnlist.querySelector('[data-t="' + b.id + '"]');
    if (exist) { exist.textContent = label; return; }
    var item = el("div", "side-item", label);
    item.dataset.t = b.id;
    item.tabIndex = 0;
    turnlist.appendChild(item);
  }

  // Append a compaction EPOCH tick to the sidebar (#108). Not a turn — it carries no
  // number and is styled as a seam — but it lets a session that compacted fifteen times
  // read as fifteen chapters instead of one flat list. Keyed by the block id like a turn,
  // so a re-emitted record updates in place rather than duplicating.
  function addEpoch(b) {
    var notice = b.kind === "notice";
    var label = (b.head && b.head.summary) || (notice ? "agent-accounts" : "context compacted");
    var exist = turnlist.querySelector('[data-t="' + b.id + '"]');
    if (exist) { exist.textContent = label; return; }
    // #s754: a notice from agent-accounts is a seam of the same kind, wearing the tool's glyph.
    var item = el("div", notice ? "side-epoch side-notice" : "side-epoch", label);
    item.dataset.t = b.id;
    item.tabIndex = 0;
    turnlist.appendChild(item);
  }

  // Render every JSONL record we haven't yet. `consumed` counts *records*
  // (non-empty lines), not array indices — the inline snapshot and the polled
  // companion frame their newlines differently, so an index would misalign and
  // new lines would be silently skipped. Stop at the first line that won't parse
  // (a partial tail caught mid-append); the next poll retries it.
  // One record → DOM. Shared by the whole-text and delta consumers.
  //   meta  → repaint metadata;
  //   reset → drop rendered blocks from index `from` (a rewritten tail: a thinking block
  //           closing, a tool result landing, an activity coalescing — the following
  //           records re-render them);
  //   block → render + append.
  function applyRecord(obj) {
    if (obj.t === "meta") { renderMeta(obj); return; }
    if (obj.t === "reset") { resetFrom(obj.from); return; }
    if (obj.t !== "block") return;
    pushRecord(obj);
  }

  // After a batch of records, INSIDE the records transaction (framework §4.11): rebuild the
  // filter menu (from the records) and the filter's hit map — `skipAt` reads it, so it has to
  // precede the mount — and hand the engine the first REWRITTEN index. Everything from it on
  // was rewritten rather than appended — a queued prompt picked up, a provisional turn extended
  // — and the engine reuses a mounted element whose index AND identity both still match;
  // without the mark, a record that grew under its own id would keep the DOM it had when it
  // was shorter.
  function postRender() {
    refreshMessageRow();
    renderArtifactMenu();
    buildToolMenu();
    if (filter) computeFilterHits();
    // A kept element's successor may have changed under it (the record that was last has one
    // now): the stamps follow the model (#201).
    matEls().forEach(function (e) { stampNext(e, +e.dataset.idx); });
    var from = dirtyFrom;
    dirtyFrom = Infinity;
    // The reader's place goes with its record (#s1388): the engine is told where each one went.
    return recWent ? { from: from, went: recWent } : from;
  }

  // Whole-text, record-counter based: the inline snapshot and the single-file `-f`
  // companion (which re-fetches the whole file each poll) both replay the full text and
  // dedup by the `consumed` counter.
  function consume(text) {
    var recs = text.split("\n").filter(function (l) { return l.trim(); });
    // The batch is the transaction's own mutation (framework §4.11): the engine reads the
    // reader's position before a record moves the sums, and mounts once after the last one.
    vw.recordsChanged(function () {
      while (consumed < recs.length) {
        var obj;
        try { obj = JSON.parse(recs[consumed]); } catch (e) { break; }
        consumed++;
        applyRecord(obj);
      }
      return postRender();
    });
  }

  // Drop records from stream index `from` onward (a rewritten tail), plus their
  // sidebar turn entries, so the re-emitted records rebuild them cleanly.
  function resetFrom(from) {
    if (records.length <= from) return;
    dropHitsFrom(from);
    // What the dropped records taught the estimator comes back first, while their ids can still
    // be read (#194; the engine keeps the shares by identity since #196 stage 3).
    vw.forgetFrom(from);
    records.length = from;
    recSize.length = records.length;
    recHeights.length = from;
    recText.length = from;
    recSearchParts.length = from;
    recHit.length = from;
    recTurn.length = from;
    // Ids of dropped records (incl. nested) leave the index; a full rebuild is
    // cheap and only runs on tail rewrites.
    idIndex = {};
    records.forEach(function (b, i) { indexIds(b, i); });
    turnlist.textContent = "";
    records.forEach(function (b) { if (b.turn != null) addTurn(b); else if (b.epoch || b.kind === "notice") addEpoch(b); });
    vw.rebuildPrefix();
    // The elements are NOT removed here (#140 step 4): the engine drops what falls outside the
    // range and re-renders what `dirtyFrom` marks, and removing them behind its back would
    // leave its own [lo, hi) describing a window that no longer exists.
    dirtyFrom = Math.min(dirtyFrom, from);
  }

  // ── pull-client transport (`/pull?session=&cursor=`) ───────────────────
  // The pull version of the live feed (vs the `/stream` byte-diff). The server returns a
  // self-describing PullReply with TWO zones — `committed` (permanent, append-only) and
  // `provisional` (the open turn: truncate-from + append) — keyed by a 4-number cursor
  // {epoch, committed_id, provisional_gen, provisional_index}. We are a CONTENT-BLIND client:
  // we apply committed appends and the provisional truncate/extend by position, never inspecting
  // a block. `pc` is our cursor; epoch 0 ⇒ the first pull resyncs. See `cache::stream` / serve.rs.
  // #49: the cursor, the queries and the two-zone REDUCER are the shared module's
  // (html/shared/record-stream.js); this page applies the plan to its own store below.
  var pc = shared.freshCursor();
  var pullMetaGen = null;
  function cursorStr() {
    return shared.cursorText(pc);
  }
  function putBlock(b) {
    pushRecord(b);
  }
  // Everything this page keeps by block id. A pull that rewrites the tail can move ids (#s1376), and
  // what is not named here stays with the id, on whichever block has it next.
  function keptByBlock() {
    return [userFolds, filterFolds, savedUserFolds, savedFolds, userFulls, rawOne, codeOne, capOpen];
  }
  // Where the records of the pull going in went (`blockMoves`), for the search's current hit, which is
  // kept by its record's place (#s1381, `dropHitsFrom`).
  var recMoves = null;
  // The same by id, for the engine (`goAlong`, #s1388): the records', which are the window's items, and
  // every block's, a record's `id` being its element's.
  var recWent = null;
  // Before a pull's plan goes in: what the reader set follows its block into the new tail. Where two
  // groups became one, a fold that was open stays open.
  function carryKept(plan) {
    recMoves = recWent = null;
    if (plan.resync || plan.changedFrom >= records.length) return;
    var tail = records.slice(plan.changedFrom);
    plan.steps.forEach(function (step) {
      if (step.op === "truncate") tail.length = Math.min(tail.length, step.to - plan.changedFrom);
      else tail = tail.concat(step.records);
    });
    var moves = shared.blockMoves(records.slice(plan.changedFrom), tail, plan.changedFrom);
    if (!moves) return;
    recMoves = moves.records;
    recWent = { keys: new Map(), rows: moves.to, names: ".blk[id]", attr: "id", words: ".think-body" };
    for (var i = plan.changedFrom; i < records.length; i++) {
      var place = shared.movedTo(recMoves, i);
      recWent.keys.set(String(records[i].id), place == null ? null : String(tail[place - plan.changedFrom].id));
    }
    keptByBlock().forEach(function (store) {
      shared.moveKept(store, moves.to, function (one, other) { return one > other ? one : other; });
    });
    shared.openFormed(userFolds, moves, 1);
    shared.openFormed(savedUserFolds, moves, 1);
    // The filter's current hit is a record: where its card became a row of a group, that group, since
    // the mark is drawn on a record's own head (#s1381).
    var cur = filterCurId != null ? idIndex[filterCurId] : null;
    if (cur != null && cur >= plan.changedFrom) {
      var now = shared.movedTo(recMoves, cur);
      filterCurId = now == null ? null : tail[now - plan.changedFrom].id;
    }
  }
  function consumePull(r) {
    var plan = shared.reducePull(pc, records.length, r);
    if (Number.isSafeInteger(r.meta_gen) && r.meta_gen >= 0) pullMetaGen = r.meta_gen;
    // Idle tick (same epoch, both zones empty): nothing to do — an idle reply's meta is null.
    if (plan.idle && !r.meta) return false;
    if (r.meta) renderMeta(r.meta);
    // The plan, in order: a resync truncates to 0; a commit truncates at committed_from and
    // appends the permanent blocks; the provisional zone truncates to the committed prefix +
    // provisional_from and appends the suffix. `resetFrom` is a no-op past the end.
    carryKept(plan);
    vw.recordsChanged(function () {
      for (var i = 0; i < plan.steps.length; i++) {
        var step = plan.steps[i];
        if (step.op === "truncate") { resetFrom(step.to); continue; }
        for (var j = 0; j < step.records.length; j++) putBlock(step.records[j]);
      }
      if (r.meta && Number.isSafeInteger(r.meta_gen)) {
        applyOpenAnswers(r.meta, plan.cursor.committed);
      }
      return postRender();
    }, function () {
      if (r.meta && Number.isSafeInteger(r.meta_gen)) refreshOpenAnswers(plan.cursor.committed);
    });
    recMoves = recWent = null; // this pull's own: a resync reads none of it
    pc = plan.cursor;
    return true;
  }

  function applyOpenAnswers(meta, committed) {
    var answers = new Map((meta.open_turn_ans || []).map(function (a) { return [a.turn, a]; }));
    for (var i = committed; i < records.length; i++) {
      var record = records[i];
      if (isTurnKind(record) && Number.isInteger(record.turn)) record.ans = answers.get(record.turn - 1);
    }
  }

  // Called only after the virtual window has replaced any cards from the old record shape.
  function refreshOpenAnswers(committed) {
    matEls().forEach(function (card) {
      var index = +card.dataset.idx, record = records[index];
      if (index < committed || !record || !isTurnKind(record) || card.dataset.kind !== record.kind ||
          (record.id && card.id !== record.id) || card.dataset.turn !== String(record.turn)) return;
      var host = record.kind === "command" ? card.querySelector(".fold-h") :
        record.kind === "peer" ? card.querySelector(".pturn-meta") : card;
      if (!host) return;
      var old = host.querySelector(":scope > [data-turn-reading]");
      var next = turnDur(record.dur, record.ans);
      var ts = host.querySelector(":scope > .ts:not([data-turn-reading])");
      if (old && next) {
        if (old.tagName !== next.tagName || old.className !== next.className ||
            old.textContent !== next.textContent || old.title !== next.title) old.replaceWith(next);
        else if (ts && ts.nextElementSibling !== old) ts.after(old);
      }
      else if (old) old.remove();
      else if (next && ts) ts.after(next);
      else if (next) {
        var action = host.querySelector(":scope > .rawbtn, :scope > .alink");
        if (action) host.insertBefore(next, action);
        else host.appendChild(next);
      }
    });
  }

  // ── type / tool filter ────────────────────────────────────────────────
  // Populate the dropdown with the distinct message types present: each tool by its
  // NAME (Read, Bash, Update, …) AND each non-tool fold kind (Agent, Thinking, Activity,
  // Command). `filter` is the CSS selector the chosen entry maps to. Rebuilt whenever
  // content changes (live sessions grow types).
  var KIND_LABEL = { agent: "Agent", think: "Thinking", act: "Activity", command: "Command", compaction: "Compaction", notice: "Account notice" };
  // Expanded tree nodes in the dropdown (#94) — survives menu rebuilds on live growth.
  var mcpOpen = {};
  function buildToolMenu() {
    // Counted from the RECORDS (nested items included), not the DOM — the DOM only
    // holds the materialized window (#50).
    var entries = {}; // selector -> {label, count}
    var toolCounts = {}; // tool name -> count, for the shared tree (#293)
    pageToolCounts = toolCounts; // …and the letters `o(…)` reads (#367)
    eachFoldRec(function (b) {
      if (b.tool) {
        toolCounts[b.tool] = (toolCounts[b.tool] || 0) + 1;
      } else if (b.kind) {
        var ks = '.fold[data-kind="' + b.kind + '"]';
        (entries[ks] = entries[ks] || { label: KIND_LABEL[b.kind] || b.kind, count: 0 }).count++;
      }
    });
    var sels = Object.keys(entries).sort(function (a, b) {
      return entries[a].label.localeCompare(entries[b].label);
    });
    var box = $("toolitems");
    box.textContent = "";
    function row(sel, label, count, depth, twKey, tint) {
      var item = el("div", "tool-item" + (sel === filter ? " active" : "") + (depth ? " tool-sub" + depth : ""));
      item.dataset.sel = sel;
      item.dataset.label = label;
      item.tabIndex = 0;
      if (twKey) {
        var tw = el("span", "tool-tw", mcpOpen[twKey] ? "▾" : "▸");
        tw.dataset.tw = twKey;
        item.appendChild(tw);
      } else {
        item.appendChild(el("span", "dot" + (tint ? " dot-" + tint : "")));
      }
      item.appendChild(el("span", "tname", label));
      item.appendChild(el("span", "tool-count", String(count)));
      box.appendChild(item);
    }
    // The MENU's shape — which tools are rows, how MCP calls group into one expandable family,
    // what each row filters by — is the shared rule (#293, shared/filter.js toolTree), so this
    // page and the app shell cannot disagree about what a session's tools are. What a row LOOKS
    // like stays here, byte for byte as it was: the selector shapes, the tints, the twisty.
    var sel = function (pick) {
      return pick.toolPre
        ? '.fold[data-tool^="' + pick.toolPre + '"]'
        : '.fold[data-tool="' + pick.tool + '"]';
    };
    var groups = shared.toolTree(toolCounts, mcpOpen, "label");
    var flatRows = sels.map(function (s) {
      return { label: entries[s].label, render: function () { row(s, entries[s].label, entries[s].count, 0, null); } };
    });
    groups.forEach(function (g) {
      flatRows.push({
        label: g.label,
        render: function () {
          g.rows.forEach(function (r) { row(sel(r.select), r.label, r.count, r.depth, r.twisty, r.tint); });
        },
      });
    });
    flatRows.sort(function (a, b) { return a.label.localeCompare(b.label); });
    flatRows.forEach(function (r) { r.render(); });
    $("btn-tools").disabled = sels.length === 0 && groups.length === 0;
  }


  function toolMenu(open) { $("toolmenu").classList.toggle("on", open); }
  function agentMenu(open) { $("agentmenu").classList.toggle("on", open); }
  function artifactMenu(open) { $("artifactmenu").classList.toggle("on", open); }
  function taskPanel(open) {
    var m = $("taskpanel");
    if (!m) return;
    m.classList.toggle("on", open);
    if (open) {
      // Sit just below the top bar, whatever its current height.
      var bar = $("topbar");
      if (bar) m.style.top = Math.round(bar.getBoundingClientRect().bottom + 8) + "px";
      if (taskAutoFocus) centerTasks();
    }
  }

  // Does record `b` (or a nested item) match the filter selector's meaning? The two
  // selector shapes the menu emits are '.fold[data-tool="X"]' / '.fold[data-kind="k"]'.
  function parseFilterSel(sel) {
    var mp = /\[data-tool\^="([^"]+)"\]/.exec(sel);
    if (mp) return { toolPre: mp[1] }; // MCP tree nodes filter by name prefix (#94)
    var mt = /\[data-tool="([^"]+)"\]/.exec(sel);
    if (mt) return { tool: mt[1] };
    var mk = /\[data-kind="([^"]+)"\]/.exec(sel);
    if (mk) return { kind: mk[1] };
    return {};
  }
  // Does this record, or anything under it, answer the filter? The same walk that opens the
  // chain, without the opening (#118, shared/filter.js chainWalk).
  function recMatch(b, want) {
    return shared.chainWalk(b, function (rec) { return filterMatchesDirect(rec, want); }, null);
  }
  // Rebuild the per-record hit map for the active filter, and open every hit's fold
  // chain (record-level, so it holds for blocks materialized later too). A fold the reader has
  // set under this filter stays as they left it (#s1368): this runs at every arrival.
  function computeFilterHits() {
    var want = parseFilterSel(filter);
    for (var i = 0; i < records.length; i++) {
      var b = records[i];
      recHit[i] = !isTurnKind(b) && recMatch(b, want);
      if (recHit[i]) openFilterChain(b, want);
      if (isTurnKind(b) && isFoldRec(b) && !filterFolds[b.id]) b.open = 0; // collapse command turns
    }
    // A SPARSE-hit filter renders its visible set FULLY (#94): with every height
    // real, P() is exact and a precision jump (the one-hit case that used to land in
    // blank pads) cannot drift when estimates correct. Dense filters keep normal
    // windowing — hundreds of force-opened folds would freeze the renderer, and with
    // hits everywhere the estimate drift is not observable. updateView honors the
    // flag so scroll-driven windowing can't trim the full render back away.
    var visible = 0, nhits = 0;
    for (var fi = 0; fi < records.length; fi++) {
        if (!isHiddenRec(fi)) visible++;
        if (recHit[fi]) nhits++;
    }
    filterFull = nhits <= 50 && visible <= 400;
    updateFilterNav();
  }
  var filterFull = false;
  // ‹ › grey out when there is nothing to step between (#94).
  function updateFilterNav() {
    var n = filterHitIdxs().length;
    all(".tf-prev, .tf-next").forEach(function (e) {
      e.classList.toggle("disabled", n <= 1);
    });
  }
  /** What the selection asks of ONE record: a tool by name, a tool by prefix (an MCP family) or
   *  a kind that is not a tool call. */
  function filterMatchesDirect(b, want) {
    return !!((want.tool && b.tool === want.tool) ||
      (want.toolPre && b.tool && b.tool.indexOf(want.toolPre) === 0) ||
      (want.kind && b.kind === want.kind && !b.tool && isFoldRec(b)));
  }

  // The chain — a record matches, or something under it does, and every fold on the way opens —
  // is the shared walk (#118, shared/filter.js chainWalk). What MATCHES is this page's own.
  function openFilterChain(b, want) {
    return shared.chainWalk(b, function (rec) { return filterMatchesDirect(rec, want); }, function (rec) {
      if (isFoldRec(rec) && !filterFolds[rec.id]) rec.open = 1;
    });
  }
  // Accent the hit headers of a materialized element: its own header if the record
  // matches directly, plus any nested matching folds.
  function markFilterHit(e) {
    var want = parseFilterSel(filter);
    var sel = want.toolPre
      ? '.fold[data-tool^="' + want.toolPre + '"]'
      : want.tool
        ? '.fold[data-tool="' + want.tool + '"]'
        : '.fold[data-kind="' + want.kind + '"]:not([data-tool])';
    var targets = [];
    if (e.matches(sel)) targets.push(e);
    Array.prototype.forEach.call(e.querySelectorAll(sel), function (m) { targets.push(m); });
    targets.forEach(function (m) {
      var h = m.querySelector(":scope > .fold-h");
      if (h) h.classList.add("filter-hit");
    });
  }

  // #49 prev/next through the filtered hits. `filterCurId` is the current hit's
  // record id — id-keyed so the emphasis survives rematerialization (matBlock
  // re-applies it); navigation wraps like search's.
  var filterCurId = null;
  function filterHitIdxs() {
    var out = [];
    for (var i = 0; i < records.length; i++) if (recHit[i]) out.push(i);
    return out;
  }
  function setFilterCur(id) {
    filterCurId = id;
    all(".fold-h.filter-cur").forEach(function (h) { h.classList.remove("filter-cur"); });
    if (!id) return;
    var e = document.getElementById(id);
    if (e) {
      var h = e.querySelector(":scope > .fold-h");
      if (h) h.classList.add("filter-cur");
    }
  }
  // The hit nearest the current viewport top (record math — hits may be
  // unmaterialized), used for the jump-on-apply and as the nav starting point.
  function nearestHitIdx() {
    var hits = filterHitIdxs();
    if (!hits.length) return -1;
    var p = P(), y = window.scrollY - streamTop();
    var best = 0, bestD = Infinity;
    for (var k = 0; k < hits.length; k++) {
      var d = Math.abs(p[hits[k]] - y);
      if (d < bestD) { bestD = d; best = k; }
    }
    return best;
  }
  // `band`: the visible band setting the filter read before its own writes (#s1036), which
  // `goToId` lands by; a step reads its own.
  function filterNav(dir, band) {
    var hits = filterHitIdxs();
    if (!hits.length) return;
    if (dir !== 0 && hits.length < 2) return; // nothing to step between (#94)
    var pos;
    if (filterCurId != null && idIndex[filterCurId] != null) {
      var cur = idIndex[filterCurId];
      pos = 0;
      for (var k = 0; k < hits.length; k++) if (hits[k] === cur) { pos = k; break; }
      pos = (pos + dir + hits.length) % hits.length; // wraps
    } else {
      pos = nearestHitIdx();
    }
    var id = records[hits[pos]].id;
    // A filter's step keeps the pin nowhere, as a search's does (#s762).
    goToId(id, "drop", band);
    setFilterCur(id);
    // The hit's turn is the bar's while the view stays where the landing left it (#s1038): the
    // filtered page often ends just below its last hits, and at the end the bar's end rule (#89)
    // names the last turn, whatever the landing put in sight.
    holdLandedTurn(id);
  }

  // Enter/leave/toggle the filter. `sel` is a selector; re-selecting the active one clears.
  function setFilter(sel, label) {
    if (sel === filter) sel = null;
    if (sel && !filter) {
      // Snapshot every fold's open state (records, nested included) so Clear restores it.
      savedFolds = {};
      eachFoldRec(function (b) { if (b.id) savedFolds[b.id] = b.open ? "1" : "0"; });
      savedUserFolds = Object.assign({}, userFolds);
    }
    filter = sel;
    filterFolds = {}; // another filter opens its hits anew
    if (!sel) {
      stepLanded = null; // the filter's hold on its hit's turn goes with it (#s1038, `holdLandedTurn`)
      setFilterCur(null);
      // Re-anchor to CONTENT, not the absolute offset: while filtered most records are
      // hidden, so the document is much shorter and scrollY means something different.
      var anchorId = null, anchorTop = 0;
      matEls().some(function (e) {
        var r = e.getBoundingClientRect();
        if (r.bottom > 0) { anchorId = e.id; anchorTop = r.top; return true; }
        return false;
      });
      for (var i = 0; i < recHit.length; i++) recHit[i] = false;
      if (savedFolds) {
        eachFoldRec(function (b) {
          if (b.id && savedFolds[b.id] !== undefined) b.open = savedFolds[b.id] === "1" ? 1 : 0;
        });
      }
      // The overrides go back with the folds, as the app shell's clear puts back its whole folds
      // map (#s1075): a fold the filter's landing opened stays shut after a reload.
      if (savedUserFolds) { userFolds = savedUserFolds; savedUserFolds = null; }
      vw.rebuildPrefix();
      refreshWindow();
      if (anchorId != null && idIndex[anchorId] != null) {
        // The record the reader was on, back where it was: a landing the engine holds through the
        // heights the filter's mounts replace (framework §4.10). A filter change is not a scroll,
        // so no stamp.
        vw.jumpTo({ index: idIndex[anchorId], top: anchorTop });
        updateView();
      }
    } else {
      // The band before the filter's first write, which its landing goes by (#s1036, as #s1034's
      // `goToId` does): the filter hides most records, so the page shrinks and its scroll moves
      // before `goToId` runs, and a band read there can have iOS's fixed top bar where the page
      // had it. In walk28 on an iPhone 17 Pro held sideways as a Home Screen app with the keyboard
      // up, the Bash filter set from the session's end took the page from 14277 to 4004px, and its
      // first hit asked for −6599, clamped to the top, which left it at 3719.
      var band = visibleBand();
      computeFilterHits();
      vw.rebuildPrefix();
      refreshWindow();
      updateView();
      // #49: land on the nearest hit so the filter visibly did something (the
      // viewport could otherwise sit amid dimmed/hidden content with no hit).
      filterCurId = null;
      filterNav(0, band);
    }
    // The filter decides which records are on the page, and since #292 a search counts only
    // those — so a query already in the box is re-run here, or the count would promise hits the
    // filter has just taken away (or hide ones it has just brought back).
    if (searchNeedle) search(q.value);
    all(".tool-item").forEach(function (ti2) {
      ti2.classList.toggle("active", ti2.dataset.sel === filter);
    });
    // The button becomes "<label> ✕": the label opens the menu, the ✕ clears.
    $("btn-tools").classList.toggle("active", !!filter);
    // On a phone a chosen filter's button keeps room for a few letters of its name (#s976).
    $("filternav").classList.toggle("filtering", !!filter);
    var toolsLabel = document.querySelector("#btn-tools .tf-label");
    if (filter) toolsLabel.textContent = label;
    else menuLabel(toolsLabel, "Filter");
    spy();
  }

  // ── the reader's position: the shared engine (#107 step 4, #140) ──────────────────────
  // The window and its pads, the sums, the anchor and the debt it can owe, the two height
  // observers, the follow state, the thumb-drag mode, the tail converge and the settle
  // debounce are ALL the shared engine's now (html/shared/virtual-window.js). Both pages had
  // every one of them, twice, each in its own words — and the distance between those words is
  // what #98, #132, #156 and #165 each turned out to be. One implementation cannot drift.
  //
  // What stays here is what a RECORD is — how one renders, what it estimates at, which ones a
  // filter hides — and the chrome that hangs off the reader's position: the pill, the
  // scrollspy, the position memory. The genuine differences between the two pages are engine
  // PARAMETERS, named at the call site rather than forked:
  //
  //   clampIndex:false  an offset past the last visible record must read as PAST THE END,
  //                     which is what places the bottom pad while a filter is on.
  //   skipAt            a filter-hidden record is never mounted and takes no space. It cannot
  //                     be said as a zero height: `heightOf` falls through to the estimate
  //                     whenever a height is falsy, so a skip would come back AS an estimate.
  //   renderAll         a small filtered set is rendered WHOLE (#94), so its sums are exact
  //                     and a one-hit jump cannot land in a pad. Hundreds of force-opened
  //                     folds is why that is conditional and not always.
  //
  // The slacks are this page's own: #103's hysteresis, where ACQUIRING the pin needs the true
  // end — reading the last message naturally sits within the slack, and a scroll ending there
  // used to acquire the pin silently, after which any provisional reshape yanked the page to
  // the bottom with the badge suppressed — and KEEPING it only the old 80px, which the
  // virtualizer's pad shifts need (#88/#89).
  var BOTTOM_SLACK = 80;
  var PIN_SLACK = 2;
  var USER_MS = 300;
  // Whether the view is PINNED to the live tail. An explicit mode, not inferred from pixel
  // proximity each tick (#88): under the virtualizer, materializing the tail corrects estimated
  // heights and silently moves the true bottom away from the viewport, so proximity-based
  // following unlatches on its own. The flag lives here because the page reads it everywhere;
  // the engine owns who may FLIP it, which since #89 is only ever the reader.
  var following = false;

  var vw = new (class extends shared.VirtualWindow {
    // The sums stay LAZY on this page (they were before the port, and for the same reason): a
    // live apply pushes records one at a time, and an eager rebuild per push is O(n) per
    // record. `rebuildPrefix` marks; the getter pays, once, at the next read.
    get prefix() {
      if (this._dirty || !this._prefix) {
        this._dirty = false;
        this._prefix = shared.prefixSums(this.count, this.heightOf.bind(this));
      }
      return this._prefix;
    }
    set prefix(value) { this._prefix = value; this._dirty = false; }
    rebuildPrefix() { this._dirty = true; }

    get count() { return records.length; }
    // A string stable across a rewrite that re-emits the same positions. The fallback is
    // defensive rather than reached: every one of the 14,242 records of a real 282 MB session
    // carries an id, but keying them all `"undefined"` would make each reusable as any other,
    // and one character of prefix costs nothing to rule that out by shape.
    identityAt(index) { var b = records[index]; return b && b.id ? b.id : "@" + index; }
    // A record in this page's vocabulary, for the history (#197, design/viewport-history.md §3):
    // its block kind — with an assistant's phase folded in, since commentary and a final answer
    // shape a turn differently and the sandbox rebuilds from kinds alone — and its turn; one
    // engine item is one record here.
    describeAt(index) { var b = records[index]; return { kind: b ? (b.kind === "assistant" && b.phase === "commentary" ? "commentary" : b.kind) : null, turn: recTurn[index] == null ? null : recTurn[index], from: index, to: index }; }
    // Where the measured heights live — persistence only, since #196 stage 3: the engine owns the
    // estimator (one kind on this page, `record`, floored at EST_H — the old second half of rule
    // 5's comment, "learning a real height only ever grows the page BELOW the reader, which nobody
    // feels", was false for a reader who opened at the tail: every record above them is
    // unmeasured, so a learned height re-estimates all of them at once, which is why the sums read
    // the APPLIED estimate, taken only at rest, #194) and learns from every measure before it hands
    // the height over. A falsy entry is what sends a record to the estimate.
    heightFor(index) { return recHeights[index]; }
    setHeight(index, height) { recHeights[index] = height; this.rebuildPrefix(); }
    clearHeights() { recHeights.length = 0; this.rebuildPrefix(); }
    /** #132 step 4, and #140 step 4 brings it to this page: a block of text is about as tall as
     *  its measure is narrow, so a width change RE-GUESSES the remembered heights rather than
     *  throwing them away. Throwing them away drops every record the reader cannot see back to
     *  the 30px floor, which shrinks the page under them by thousands of pixels; keeping them
     *  unchanged is what left this page believing in a bottom that was 693px from the real one
     *  after the monitor's rail opened. Rule 5 still holds — an estimate is a FLOOR, so a widen
     *  that scales a height down may not take it under it. */
    scaleHeights(ratio) {
      for (var i = 0; i < recHeights.length; i++) {
        // A record that has never been measured has no height to scale — it carries the guess,
        // and the engine re-scales the guess once (`scaleGuesses`, #184). Before that this page
        // seeded the floor into the array, and the test here was `=== EST_H`.
        if (!recHeights[i]) continue;
        recHeights[i] = Math.max(EST_H, recHeights[i] * ratio);
      }
      this.rebuildPrefix();
    }
    renderItem(index) {
      var e = matBlock(index);
      e.dataset.unitKey = this.identityAt(index);
      return e;
    }
    // Attached, and before anything has measured them (#140 step 4). The clamp on a long user
    // turn HAS to be written here: after the measure it would remember the unclamped height and
    // then shrink it, which is the shrink above the reader that rule 5 forbids.
    afterMount(fresh) {
      fresh.forEach(postMat);   // writes only — no layout reads
      clampBatch(fresh);        // one batched read pass, then all the writes
      fresh.forEach(root => shared.renderMermaid(root, () => this.readerReshaped()));
    }
    get following() { return following; }
    set following(value) {
      following = value;
      // #103: the pin state is VISIBLE — `body.following` drives the #livechip — so a page that
      // moves by itself is never a mystery.
      document.body.classList.toggle("following", value);
    }
    followChanged() {
      if (following) clearNew();
      paintBadge();
    }
    afterRender() { paintBadge(); }
    // The transaction is complete and the window is where it will stay (#209): run the scrollspy
    // again. `afterScroll` schedules it on a frame, and a placement that lands after that frame —
    // an estimate applied, the pads corrected — leaves the sticky bar and the side list naming a
    // turn the reader is no longer on. Measured on the app shell, whose bar sat three turns
    // behind the engine's own belief until a one-pixel nudge repainted it.
    // #209 deliberately does NOT spy at the boundary. The app shell repaints its bar there from the
    // ENGINE's belief, which costs no layout read; this page's spy has only rects to measure, and
    // forcing that flush at the boundary moved the reader — the classic turn-bar case went red on
    // it. The spy stays on the scroll frame, where the reader's own motion is what it answers.
    afterScroll() {
      if (newCount && atBottom()) newCount = 0; // caught up by scrolling down
      // NOT inside the frame below: a background tab pauses `requestAnimationFrame`, and the
      // pill has to be right the moment the tab is looked at. It is guarded to a no-op unless
      // the state actually changed, so running it per scroll event costs a comparison.
      paintBadge();
      if (raf) return;
      raf = requestAnimationFrame(function () { raf = null; spy(); });
    }
    // This page keeps no debounced position memory: it writes the WHOLE view — offset, folds,
    // how much had been read — on `pagehide` and `visibilitychange` instead (#170). So the
    // engine's own debounce has nothing to pay.
    remember() {}
    // #s977: a record folded under the reader (collapse-all) lands where a jump lands one, below
    // the fixed top bar: at 0 its head sat under the bar. `GOTO_Y` is assigned further down this
    // file, so a call before then reads the view's top.
    headLine() { return GOTO_Y || 0; }
    // #s1456: a fold shows its own head, open or shut. One a filter hides is never asked for (`skipAt`).
    hasHead(i) { return isFoldRec(records[i]); }
    // #s985: one row of a code pane (`CLASSIC_ROWS`), the line a wrap step holds.
    lineSelector() { return ".nrow"; }
    // #s986: the fixed top bar covers the view down to its bottom edge, and the turn bar stuck under
    // it (`#stickybar`, sticky at the top bar's height) down to its own: what lies under them is out
    // of the reader's sight, so no anchor is there, and a record folded to end there lands at
    // `headLine`. Read from their boxes, never from whether the turn bar is lit: it lights from the
    // turn the reader is in, and a band that followed it would move the anchor that lights it. The
    // turn bar counts to the bottom it has where it sticks, wherever it is: in its place above the
    // stream it lies above every record and hides none, and a band that counted it only while stuck
    // changed with the scroll, so a fold judged before a head landing and after it could get two
    // answers (the review of 4f087f90). Measured from 0; the search step's `visibleBand` counts the
    // same bars from the top bar's top, which differs with iOS's keyboard up (#s1023).
    coveredBand() {
      var bar = $("topbar"), turn = $("stickybar");
      var edge = bar ? Math.max(0, bar.getBoundingClientRect().bottom) : 0;
      var r = turn ? turn.getBoundingClientRect() : null;
      return r && r.height > 0 ? Math.max(edge, (parseFloat(getComputedStyle(turn).top) || 0) + r.height) : edge;
    }
  })({
    frame: shared.documentFrame(),
    // The viewport trace's stored switch (#192), read here so the shared engine touches no store.
    traceStored: lsGet("viewportTrace"),
    // `content` is the whole document, not `#stream`: what displaces a reader on THIS page
    // grows outside the run — the session header's meta chips wrapping to a second line, the
    // sticky turn bar appearing, the task panel opening. `#stream` holds only the pads and the
    // window, and would never hear any of it. The engine's guard (only a change in where the
    // content BEGINS counts, and its own pad writes never move that) is what makes an element
    // containing the pads safe to watch.
    mount: { top: topPad, window: vwin, bottom: botPad, content: document.body },
    overscan: MARGIN_PX,
    slacks: { acquire: PIN_SLACK, hold: BOTTOM_SLACK, heal: BOTTOM_SLACK },
    userIntentMs: USER_MS,
    rememberMs: 250,
    clampIndex: false,
    // One kind of record on this page, floored at EST_H (#184); the engine keeps the mean.
    floors: { record: EST_H },
    skipAt: isHiddenRec,
    // `?mountall=1` (#232) forces the whole stream, for the parity audit; otherwise a small
    // filtered set is still rendered whole, as it always was.
    renderAll: function () { return shared.mountEverythingRequested() || (!!filter && filterFull); },
    // #s947: the engine's touch glide (#372, #s943 on the app shell). A correction written under a
    // moving finger, or into a fling, is lost on iOS, and the page moved by a whole measure; the
    // engine absorbs it into the top pad instead and settles it once the view is still. The view
    // this page saves keeps a DOM anchor, which the debt does not move. Only a finger that pans the
    // document glides (#s955, `pansDocument`): one the turn list, the task panel's list, a menu or
    // the image view takes for itself leaves the document standing.
    touchGlide: pansDocument,
    page: "classic",
  });

  // #132 step 4's ratio needs a width to compare against, and the engine's is zero until the
  // first `remeasure`. On THIS page the first width change is the one that matters — the
  // monitor's rail opening or closing beside it — and with no ratio to apply, `remeasure` falls
  // through to clearing every remembered height: every record the reader cannot see drops to the
  // 30px floor and the page shrinks under them by thousands of pixels. The mount is attached and
  // empty at this moment, so its width is already the one its records will be laid out at. Set
  // here rather than in the engine: the app shell's first remeasure is a pane opening, where
  // clearing is what its own cases were written against.
  vw.lastWidth = vwin.getBoundingClientRect().width || 0;

  // Are we scrolled to (near) the end of the page, and are we at the TRUE end? The two
  // questions #103 separated: the generous slack governs holding and healing, the strict one
  // acquisition.
  function atBottom() { return vw.gapToBottom() <= BOTTOM_SLACK; }
  function atEnd() { return vw.gapToBottom() <= PIN_SLACK; }
  function setFollowing(v) { vw.following = v; }
  // Shared apply epilogue: refresh the spy at the FINAL position — a rewrite that nets zero new
  // records still rebuilt the sidebar, and without this the active-turn highlight silently
  // vanished. The window was mounted by the records transaction, with the rewritten range
  // marked, the reader's position held across it and — while following — the tail placed
  // (framework §4.11); the converge this used to add here was that placement a second time.
  function settleAfterApply(added) {
    if (pendingRestore) { // the first apply: land where we left off, not where we are
      applyPendingRestore();
      spy();
      return;
    }
    if (following) {
      clearNew();
    } else if (added > 0) {
      showNew(added);
    }
    spy();
    landOnLink();
  }
  var newCount = 0;
  var badge = $("newbadge");
  // The pill answers ONE question — "how do I get back down" — and it has that answer whenever
  // the view is scrolled up, not only when something arrived (#171). At the bottom there is
  // nothing to offer, so it hides; scrolled up with arrivals, the count is the more useful
  // wording and already implies the jump.
  var badgeWant = null; // what the pill currently says, or null while hidden
  function paintBadge() {
    if (!badge) return; // called from `updateView`, which can run before this is wired
    var want = atBottom() ? null
      : newCount ? "↓ " + newCount + " new message" + (newCount === 1 ? "" : "s")
      : "↓ Jump to bottom";
    if (want === badgeWant) return; // scroll fires constantly — only touch the DOM on a change
    badgeWant = want;
    if (want === null) {
      badge.classList.remove("on");
      return;
    }
    // One line, its count and words in spans of their own, so its text reads as before and a
    // desktop draws it as before; on a phone the words give way and the count sits on the
    // control's corner (#s976), and its name keeps the words.
    var line = el("span", "nb-t", "↓ ");
    if (newCount) line.appendChild(el("span", "nb-n", String(newCount)));
    line.appendChild(el("span", "nb-w", newCount ? " new message" + (newCount === 1 ? "" : "s") : "Jump to bottom"));
    badge.textContent = "";
    badge.appendChild(line);
    badge.setAttribute("aria-label", want.slice(2));
    badge.classList.add("on");
  }
  function showNew(n) {
    newCount += n;
    paintBadge();
  }
  function clearNew() {
    newCount = 0;
    paintBadge();
  }
  badge.addEventListener("click", function () {
    stepLanded = null; // the latest ends a turn step's hold on the current turn (#s487)
    vw.follow({ intent: true });
    clearNew();
  });

  // ── the same view you left, across a reload (#170) ──────────────────────────────
  // Moving between sessions reloads this page (a sub-agent's link is a full page load to
  // `?session=<id>`), so "where I was" cannot live in memory. It parks in the tab's session
  // store under the session id: per tab, gone when the tab closes, and never shared between two
  // sessions (in memory alone, with --no-storage).
  //
  // Three facts, because a view that LOOKS the same needs all three: where the viewport
  // was, what was folded, and how much had been read (so the badge counts what arrived
  // while you were away, not everything below you).
  var VS_KEY = "cr:view:" +
    (new URLSearchParams(location.search).get("session") || document.body.dataset.root || "");
  var pendingRestore = null;
  function saveView() {
    try {
      // null while following — then the tail IS the position. `@n` is the engine's
      // positional fallback for a record with no id of its own, and a position is exactly
      // what does not survive a reload, so it is not worth storing.
      var a = following ? null : vw.captureDomAnchor();
      var key = a && a.key && a.key.charAt(0) !== "@" ? a.key : null;
      crPageStore.tabSet(VS_KEY, JSON.stringify({
        v: 1, following: following, anchor: key, dy: a ? Math.round(a.top) : 0,
        y: Math.round(window.scrollY), // coarse fallback, for when the anchor is gone
        // #173 `codeOne` is deliberately NOT here: a pane's size/wrap override is ephemeral,
        // so a reload starts from the persisted baseline again, on both pages alike.
        // A reload ends a filter, so while one is set the overrides saved are those it found.
        folds: savedUserFolds || userFolds, raws: rawOne, caps: Array.from(capOpen), seen: records.length
      }));
    } catch (e) { /* private mode or quota: the view just starts fresh */ }
  }
  function loadView() {
    try {
      var st = JSON.parse(crPageStore.tabGet(VS_KEY));
      return st && st.v === 1 ? st : null;
    } catch (e) { return null; }
  }
  // `pagehide` covers a move to another session, a reload, and a close;
  // `visibilitychange` covers a tab switch that never unloads the document.
  window.addEventListener("pagehide", saveView);
  document.addEventListener("visibilitychange", function () { if (document.hidden) saveView(); });

  // Seed the fold overrides BEFORE anything is applied: `pushRecord` runs `applyUserFolds`
  // over every record it builds (#61), so restoring the map here IS the fold restore —
  // and it happens without opening anything, which `goToId` would.
  if (!location.hash) { // a deep link is an explicit destination; it wins
    var vs0 = loadView();
    if (vs0) {
      if (vs0.folds) userFolds = vs0.folds;
      if (vs0.raws) rawOne = vs0.raws;
      if (Array.isArray(vs0.caps)) capOpen = new Set(vs0.caps); // #114: small cap expansions too
      pendingRestore = vs0;
    }
  }

  // `goToId`'s landing WITHOUT its chain-open, and to a remembered offset rather than
  // GOTO_Y. Opening a fold to reveal the target is right for navigation and wrong for a
  // restore: it changes what the page looks like, which is the one thing a restore must
  // not do. One transaction (framework §4.10): the record at `dy`, the window around it, the
  // landing held through the measure that replaces the estimates above it — the three-pass
  // loop this replaced saw only the heights that existed when it ran. Stamped as it always
  // was: this is the reader's own position, not displacement.
  function landOn(id, dy) {
    var ti = idIndex[id];
    if (ti == null) return false;
    stepLanded = null; // as in goTo (#s487)
    vw.jumpTo({ index: ti, top: dy }, { intent: true });
    updateView();
    return true;
  }

  // The link the page was opened at, until it is landed on: its block id, and when the page first
  // looked for it. A link was followed once, 150ms after the page ran, and lost when its record came
  // later: a long session over a slow link, or a busy machine, left the reader at the top (#s1305).
  // Now each apply looks again, as the app shell's `landOnHash` does, until the record is here or
  // the reader has moved.
  var pendingLink = null;
  function landOnLink() {
    if (!pendingLink) return;
    var id = pendingLink.id, moved = vw.readerLeft(pendingLink.at);
    if (!moved && idIndex[id] == null) return;
    pendingLink = null;
    if (moved) return;
    goToId(id, "drop");
    paintBadge();
  }

  // Consumed by the first apply, which is the earliest moment there is anything to land on.
  function applyPendingRestore() {
    var st = pendingRestore;
    pendingRestore = null;
    if (!st.following) {
      // A block id first: heights are estimates the virtualizer corrects on
      // materialization, so the same y maps to a different block on the next load — an id
      // does not drift. The raw offset is the fallback for a block that is no longer there
      // (or was never captured), and it beats the alternative of dumping the reader at the
      // tail, which is the one place they had already chosen not to be.
      var landed = st.anchor ? landOn(st.anchor, st.dy) : false;
      if (!landed && st.y != null) {
        vw.scrollTo(st.y, { intent: true });
        updateView();
        landed = true;
      }
      if (landed) {
        setFollowing(false);
        // Everything that arrived while we were away is new — and nothing else is. This is
        // the fix for a fresh page counting the WHOLE session as unread.
        newCount = Math.max(0, records.length - (st.seen || 0));
        paintBadge();
        // …and once more when the layout has settled. The first apply lands before the
        // measure pass has replaced estimated heights, so `atBottom()` can still read TRUE
        // here and the pill would cache itself hidden until the next scroll.
        setTimeout(paintBadge, 0);
        return;
      }
    }
    vw.follow(); // following when we left, or nothing left to land on — the tail
  }

  // Initial render from the inlined snapshot, then drop the inline copy: the
  // rendered DOM is the source of truth now, so keeping ~1× the payload as script
  // text is pure waste (live mode re-reads from the companion, not this element).
  var inline = $("session-data");
  turnlist.textContent = "";
  var pollMs = parseInt(document.body.dataset.poll || "0", 10);
  var multi = document.body.dataset.multi;
  var kickFeed = null; // the active feed's poll-now hook (visibility kick, #89)

  // Render freshly consumed content, following/flagging the new tail. Shared by every
  // feed. Any change settles through the epilogue — pin or anchor, then spy (#89).
  function ingest(text) {
    var before = records.length;
    var beforeConsumed = consumed;
    consume(text);
    if (consumed > beforeConsumed) settleAfterApply(records.length - before);
  }

  if (multi) {
    // Multi-file bundle: this page shows ONE agent, `?session=<id>` (default `data-root`).
    // Navigation between agents is a full page load carrying a new `?session=`.
    if (inline) inline.remove();
    var sess = new URLSearchParams(location.search).get("session") || document.body.dataset.root;
    renderedSession = sess;
    // Transport: ONE pattern for every server-backed page (#85) — the pull protocol. A
    // static page is a pull client that pulls once (pollMs 0); a live page keeps polling.
    // Only the offline bundle (no server) fetches its flat `<id>.jsonl` instead.
    var usePull = document.body.dataset.pull === "1";
    if (usePull) {
      // Pull-client feed: poll `/pull?session=&cursor=` and apply the two-zone reply. The client
      // drives the tail (the server folds on our request), so an idle page costs the server nothing.
      // Committed arrives as a POINTER (`committed_ext: {offset, len}`) into the server's on-disk
      // record log; we range-read it via `/records` (phase two), then apply both zones atomically.
      // The inflight guard spans both fetches and the cursor advances only after both succeed; a
      // failed or 409 (stale-epoch after a reset) range read drops the whole reply — the next tick
      // re-pulls with the old cursor and the protocol resyncs us.
      var inflightP = false;
      var pullTimer = 0;
      // A reply the page cannot act on, said out loud. The pull loop's own `.catch` retries
      // quietly forever, which is right for a mid-write or a stale range and exactly wrong for
      // "this session is not servable" — that used to render as a blank page with no clue.
      // A reply the page cannot act on is said out loud ONCE and the poll goes on (#72): a
      // server that restarted under this page knows a session again only once it is registered
      // (a root as the server starts, a sub-agent when its parent is pulled), so "not served" is
      // usually a spell, not a verdict. Stopping the feed on it left a pinned reader parked
      // above a box that never went away; the first feed reply after the spell removes the
      // box, and the apply's own settle lands a following view back at the tail.
      var unservedBox = null;
      var showFatal = function (msg) {
        if (unservedBox) { unservedBox.querySelector(".pre").textContent = String(msg || "no reason given"); return; }
        var box = el("div", "ablock blk");
        box.appendChild(el("div", "blk-h", "This session is not being served here"));
        box.appendChild(el("div", "pre", String(msg || "no reason given")));
        stream.appendChild(box);
        unservedBox = box;
      };
      var clearFatal = function () {
        if (!unservedBox) return;
        unservedBox.remove();
        unservedBox = null;
      };
      var pullTick = function () {
        if (inflightP) return;
        inflightP = true;
        fetch("pull?" + shared.pullQuery(sess, pc, pullMetaGen), { cache: "no-store" })
          .then(function (r) { return r.json(); })
          .then(function (reply) {
            // Not a feed: this session lives on another server, or cannot be served at all.
            // A full navigation, never a transparent redirect — our cursor was minted against
            // THIS server's record stream and means nothing to another one.
            if (reply.t === "redirect") { clearInterval(pullTimer); location.replace(reply.url); return null; }
            if (reply.t === "error") { showFatal(reply.message); return null; } // transient: keep polling
            clearFatal();
            var ext = reply.committed_ext;
            if (!ext || !ext.len) { reply.committed = []; return reply; }
            return fetch("records?" + shared.recordsQuery(sess, ext, reply.epoch), { cache: "no-store" })
              .then(function (rr) {
                if (!rr.ok) throw new Error("stale records"); // 409 ⇒ drop the reply, re-pull
                return rr.text();
              })
              .then(function (text) {
                reply.committed = shared.parseRecords(text);
                return reply;
              });
          })
          .then(function (reply) {
            if (!reply) return; // routed away, or nothing left to serve
            var before = records.length;
            var changed = false;
            try {
              changed = consumePull(reply);
            } catch (err) {
              // Self-heal (#54): a torn apply must never leave the page desynced — drop all
              // local state and cursor; the next tick resyncs from the server's canonical
              // state, exactly what a manual reload does.
              console.error("pull apply failed; resyncing", err);
              resetFrom(0);
              pc = shared.freshCursor();
              pullMetaGen = null;
              return;
            }
            if (changed) settleAfterApply(records.length - before);
          })
          .catch(function () { /* server gone / mid-write / stale range — retry next tick */ })
          .finally(function () { inflightP = false; });
      };
      pullTick();
      if (pollMs > 0) pullTimer = setInterval(pullTick, pollMs);
      kickFeed = pullTick;
    } else {
      // Static bundle (served by any file server): fetch the whole stream file once.
      fetch(sess + ".jsonl", { cache: "no-store" })
        .then(function (r) { if (!r.ok) throw 0; return r.text(); })
        .then(function (t) { consume(t); spy(); landOnLink(); })
        .catch(function () {
          stream.appendChild(el("div", "ablock blk", "No stream for “" + sess + "”."));
        });
    }
  } else if (inline) {
    consume(inline.textContent);
    inline.remove();
  }
  ["wheel", "touchmove", "pointerdown"].forEach(function (ev) {
    $("taskbox") && $("taskbox").addEventListener(ev, function () {
      if (!taskAutoFocus) return;
      taskAutoFocus = false;
      var tc = document.querySelector(".tp-center");
      if (tc) tc.classList.remove("autofocus");
    }, { passive: true });
  });

  // #101: upward drag-selection. The page scrolls on the WINDOW, and native selection
  // auto-scroll engages only at the viewport edge — but the fixed topbar occupies the
  // top of the viewport, so an upward drag reaches the bar (still inside the viewport)
  // and stalls there instead of scrolling. Downward needs nothing: the bottom edge is
  // bare, so the native behavior works and is not driven here. While a drag that
  // started in the content is live: body.selecting makes the chrome unselectable
  // (css), and a pointer inside the topbar band scrolls the window up at a rate
  // proportional to the intrusion (the editor-style ramp), re-extending the selection
  // to the point just below the band as content slides under the pointer.
  (function () {
    var live = false, lastX = 0, speed = 0, raf = 0;
    function bandBottom() {
      var bar = $("topbar");
      return (bar ? bar.getBoundingClientRect().bottom : 48) + 8;
    }
    // Extend the live selection to the caret nearest (x, y) — scrolling alone moves
    // content under a stationary pointer without growing the selection.
    function extendTo(x, y) {
      var sel = window.getSelection();
      if (!sel || !sel.rangeCount || !sel.extend) return;
      var node = null, off = 0;
      if (document.caretPositionFromPoint) {
        var p = document.caretPositionFromPoint(x, y);
        if (p) { node = p.offsetNode; off = p.offset; }
      } else if (document.caretRangeFromPoint) {
        var r = document.caretRangeFromPoint(x, y);
        if (r) { node = r.startContainer; off = r.startOffset; }
      }
      if (node) try { sel.extend(node, off); } catch (e) { /* non-Text hit — skip this frame */ }
    }
    // A 16 ms timer, not requestAnimationFrame: rAF freezes in hidden/occluded tabs,
    // which makes the loop untestable headless (this repo's tests drive the page in a
    // background tab) — and at ~1 frame's cadence the two are visually identical.
    function tick() {
      raf = setTimeout(function () {
        raf = 0;
        if (!live || !speed) return;
        // #103: this scroll IS the user moving — stamped, or the follow classifier reads it
        // as browser displacement and (while pinned) heals it straight back to the bottom,
        // fighting the drag. The engine stamps `pointermove` with a button down, which covers
        // the moving pointer — but not a pointer RESTING in the band, where this timer is the
        // only thing still scrolling. The move itself is the engine's (framework §4.10).
        vw.scrollBy(-speed, { intent: true });
        extendTo(lastX, bandBottom() + 2);
        tick(); // keep scrolling while the pointer rests in the band
      }, 16);
    }
    document.addEventListener("mousedown", function (e) {
      if (e.button !== 0) return;
      // Only drags that START in the content engage: a drag inside the task panel,
      // sidebar or a menu keeps its own scroll behavior (the v1.25.1 containment).
      if (e.target.closest("#topbar,#taskpanel,#sidebar,#toolmenu,#agentmenu")) return;
      live = true;
      document.body.classList.add("selecting"); // no preventDefault — clicks unaffected
    });
    document.addEventListener("mousemove", function (e) {
      if (!live) return;
      lastX = e.clientX;
      var into = bandBottom() - e.clientY;
      speed = into > 0 ? Math.min(4 + into * 0.6, 44) : 0;
      if (speed && !raf) tick();
    });
    function stop() {
      live = false; speed = 0;
      document.body.classList.remove("selecting");
    }
    document.addEventListener("mouseup", stop);
    window.addEventListener("blur", stop);
  })();

  // #100: the task panel's user resize. Native `resize: vertical` sets an INLINE height
  // when (and only when) the user drags the handle — content growth never does — so an
  // inline height is the "user sized it" signal: lift the ~5-row default (.user-sized)
  // and persist. Restore runs before the observer attaches, so applying the stored
  // height here doesn't loop.
  (function () {
    var panel = $("taskpanel");
    if (!panel) return;
    var TP_KEY = "cr-taskpanel-h";
    var stored = parseInt(lsGet(TP_KEY) || "", 10);
    if (stored > 0) {
      panel.style.height = stored + "px";
      panel.classList.add("user-sized");
    }
    if (typeof ResizeObserver === "undefined") return;
    var t = 0;
    new ResizeObserver(function () {
      if (!panel.style.height) return; // content reflow, not a user drag
      panel.classList.add("user-sized");
      clearTimeout(t);
      t = setTimeout(function () {
        var h = parseInt(panel.style.height, 10);
        if (h > 0) lsSet(TP_KEY, String(h));
        if (taskAutoFocus) centerTasks(); // keep ⌖ semantics at the new height
      }, 150);
    }).observe(panel);
  })();

  // §8.8/§8.6 apply persisted width mode and size the fixed bar to the window.
  // #45: the stored code size is applied at load, as wide always was — before, a saved size
  // took effect only after the next −/+ keystroke. Applied, not persisted (see applyMono).
  applyMono(ms);
  applyWide(wide);
  applyWrap(wrap); // #173 wrap is a body class now, so the stored preference has to be stamped
  fitBar();

  // ── single-file live companion (`--dump-html -f`) ─────────────────────
  // No `/stream` endpoint here (the page is served flat, or `file://`), so re-fetch the
  // whole companion each cycle; `consume` skips already-rendered records.
  var src = document.body.dataset.src;
  if (!multi && src && pollMs > 0) {
    var failedC = false;
    var pollOnce = function () {
      if (failedC) return;
      fetch(src, { cache: "no-store" })
        .then(function (r) { return r.text(); })
        .then(ingest)
        .catch(function () { failedC = true; });
    };
    setInterval(pollOnce, pollMs);
    kickFeed = pollOnce;
  }
  // Background tabs throttle timers; on return, poll NOW instead of waiting out
  // the stretched interval (#89).
  document.addEventListener("visibilitychange", function () {
    if (!document.hidden && kickFeed) kickFeed();
  });

  // ── folds ────────────────────────────────────────────────────────────
  function setFold(f, open, full) {
    if (!f) return;
    f.dataset.open = open ? "1" : "0";
    // Persist to the record (#50): the DOM window is disposable, the record isn't.
    if (f.id) setRecordOpen(f.id, open);
    var h = f.querySelector(":scope > .fold-h");
    if (!h) return;
    h.setAttribute("aria-expanded", open ? "true" : "false");
    // §8.2 collapsed header target = one ellipsized line; expanded = pre-wrap. Set
    // inline so it's correct on every state change (init syncs all folds; renderBlock
    // also emits the expanded form for authored-open blocks).
    setTargetFull(f, full === undefined ? f.dataset.full === "1" : full);
  }

  // §8.2 / #129: the target's own state. Collapsed it is one ellipsized line; expanded it is
  // pre-wrap, the whole command. Set inline so it is right on every state change (init syncs
  // every fold; renderBlock emits the expanded form for an authored-open block).
  function setTargetFull(f, full) {
    if (!f) return;
    f.dataset.full = full ? "1" : "0";
    var h = f.querySelector(":scope > .fold-h");
    var t = h && h.querySelector(":scope > .tool-target, :scope > .tool-path");
    if (!t) return;
    t.style.whiteSpace = full ? "pre-wrap" : "nowrap";
    t.style.overflow = full ? "visible" : "hidden";
    t.style.textOverflow = full ? "clip" : "ellipsis";
    t.style.overflowWrap = full ? "anywhere" : "normal";
  }

  /** Is this head's target actually clipped — is there anything to reveal (#129)? */
  function targetClipped(f) {
    var h = f && f.querySelector(":scope > .fold-h");
    var t = h && h.querySelector(":scope > .tool-target, :scope > .tool-path");
    if (!t) return false;
    if (f.dataset.full === "1") return true; // already showing it in full
    return t.scrollWidth - t.clientWidth > 1;
  }

  // The head's click cycle (#129, #s698, shared/tool-head.js): folded → output → output and the
  // whole command → folded. A head whose target already fits keeps the plain toggle.
  function cycleFold(f) {
    if (!f) return;
    var clipped = targetClipped(f);
    // The step is REMEMBERED where the click left it, and derived from what the head shows only
    // where no click did (a remembered fold, a search that showed the command).
    var at = f.dataset.step === undefined ? shared.headStepOf(f.dataset.open === "1", f.dataset.full === "1") : Number(f.dataset.step);
    var step = shared.nextHeadStep(at, clipped);
    f.dataset.step = String(step);
    var next = shared.headStepState(step);
    toggleFold(f, next.open, next.full);
  }
  // §8.8 Toggle with scroll anchoring + the foldin animation. Measures the header's
  // viewport top before/after and scrollBy the delta so the clicked row doesn't move;
  // if it would sit behind the sticky bars (<96px) ease it to 104. Bulk/programmatic
  // paths call setFold directly and skip anchoring.
  function toggleFold(f, open, full) {
    if (!f) return;
    keepFold(f.id, open); // an explicit user gesture (#61)
    // …and an explicit gesture that RESHAPES the page drops the tail pin (#185): the growth is
    // the reader's own, not the tail moving away from them, and converging on it would scroll
    // away the block they just opened. This page grows the fold in place rather than through a
    // reconcile, so without this the ResizeObserver's own measure reaches `convergeBottom`.
    vw.readerReshaped();
    vw.noteAction("fold", { key: f.id || null, open: !!open });
    var h = f.querySelector(":scope > .fold-h");
    var apply = function () {
      setFold(f, open, full);
      // …and the step the head landed on (#189), read back from the element `setFold` just
      // stamped rather than recomputed here, so there is one answer and not two.
      if (f.id) userFulls[f.id] = f.dataset.full === "1" ? 1 : 0;
      var b = f.querySelector(":scope > .fold-b");
      if (open && b) { b.classList.remove("anim"); void b.offsetWidth; b.classList.add("anim"); }
    };
    // The reader sees nothing move through the fold's height change: the engine's `hold`
    // transaction (framework §4.10) — `P` where they are, the change, the measure, the placement —
    // where this page used to write `scrollBy(y1 - y0)` on the head itself (a no-op for a head
    // above the viewport, whose top does not move when its body grows; the engine's measure held
    // the reader then, as it does now). No stamp: the rendering audit reaches this by synthetic
    // click (v1.254.0).
    vw.holdThrough(apply);
    if (!h) return;
    var r = h.getBoundingClientRect();
    // A head the reader clicked on its sliver below the sticky bars — top under 96, bottom past
    // it — is brought to 104px with an INSTANT nudge of at most a head's height. Two things are
    // deliberate. It is instant: a smooth scroll and the anchor correction the growth needs run in
    // the same frames and cancel each other (with the click's intent released, #190, the
    // correction cut the ease short; stamping the ease as intent instead deferred the corrections
    // the rendering audit measures against, six classic cases red on CI). And it is only for a
    // head that was on screen: a head above the viewport or wholly under the bars was toggled by
    // something other than a click on it — the keyboard stepper scrolls its target into view
    // first, the audit's opener clicks by query — and moving the page to it is not what that
    // asked for. The old smooth ease fired for those too and was only ever cancelled by luck.
    if (r.top < 96 && r.bottom > 96) vw.reveal(h, { top: 104 });
  }
  function allFolds(open) {
    // Record-level (#50): applies to every fold in the session, materialized or not,
    // and pins each as a user override so live re-emission can't undo it (#61).
    eachFoldRec(function (b) {
      b.open = open ? 1 : 0;
      keepFold(b.id, open);
    });
    vw.readerReshaped(); // #185 — reached only from the expand/collapse-all buttons
    refreshWindow();
  }

  // ── §8.3 per-pane code controls / §8.8 wide mode ─────────────────────────
  // Wrap each code/diff pane in `.codewrap` + a `.codefoot` row shared with the
  // "⋯ N more lines" expander: expander left, controls (A− size A+ wrap copy) right.
  // Static button styling lives in the stylesheet; only state goes on classes.
  function buildStripsIn(root_) {
    Array.prototype.slice.call(root_.querySelectorAll("[data-code]")).forEach(function (c) {
      if (c.parentElement.classList.contains("codewrap")) return;
      var wrapEl = el("div", "codewrap");
      c.parentElement.insertBefore(wrapEl, c);
      wrapEl.appendChild(c);
      function b(cls, label, title) { var x = el("button", cls, label); x.title = title; return x; }
      var bar = el("div", "codebar");
      // #173 A pane's own bar moves THIS block, and its words say so. The page-wide
      // baseline is the keyboard's (− + w); a bar that called the global setter was a
      // per-pane control masquerading as a page-wide one.
      bar.appendChild(b("ms-dn", "A−", "Smaller code in this block"));
      bar.appendChild(el("span", "ms-val", sizeStepLabel(ms)));
      bar.appendChild(b("ms-up", "A+", "Larger code in this block"));
      bar.appendChild(b("ms-wrap", wrap ? "⤶" : "↔", "Long lines in this block: wrap / scroll"));
      bar.appendChild(b("cpy-code", "copy", "Copy this block"));
      var foot = el("div", "codefoot");
      var next = wrapEl.nextElementSibling; // the "⋯ N more lines" expander, if any
      if (next && next.classList.contains("morebtn")) foot.appendChild(next);
      foot.appendChild(bar);
      wrapEl.appendChild(foot);
    });
  }
  // Apply and persist are separate on purpose: a load APPLIES the stored (or default) prefs
  // without writing them, so a reader who never chose anything leaves the shared key alone
  // and the app shell keeps its own defaults; a keystroke or click persists.
  function applyMono(v) {
    ms = shared.clampSize(v);
    root.style.setProperty("--code-size", ms + "px");
    refreshCode();
  }
  // The reader's step, not a load's: what they were reading keeps its place as the code's lines
  // take more or less height (#s982, `sizeStepped`).
  function setMono(v) { applyMono(v); saveReading(); vw.sizeStepped(); }
  // #173 Wrap is a RULE now, not a selector list styled imperatively: one class on the body
  // (the `following` idiom) and the stylesheet decides what it reaches — every `pre` in the
  // stream (pasted art in a user turn included, the deliberate behaviour the `.raw` note
  // records) plus every `[data-code]` container. A rendering added later obeys the control
  // without being added to a list, which is exactly how #161 hid.
  function applyWrap(on) {
    wrap = on;
    document.body.classList.toggle("wrap-code", on);
    refreshCode();
  }
  // #s985: wrapping reflows every pane out of proportion to its size, so the engine is told what the
  // reader could see before the lines move (`noteReflow`), and that keeps its line.
  function setWrap(on) { var note = vw.noteReflow(); applyWrap(on); saveReading(); vw.reflowed(note); }

  // ── #173 the per-block reading override ──────────────────────────────────────────
  // A pane's own A−/A+/wrap moves THAT BLOCK and nothing else, EPHEMERALLY: in memory,
  // keyed by block id, never written to storage (`saveView` deliberately does not carry it),
  // so a reload is back at the baseline. The baseline itself is the persisted preference
  // (`am-prod-reading`) and only the keyboard (− + w) moves it. There is no reset button
  // because none is needed: a step that lands back ON the baseline RELEASES the block
  // rather than pinning it at today's value, so a later keystroke moves it again.
  // (`codeOne` itself is declared at the top, beside `rawOne`: `applyMono` reaches it at load.)
  function codeBlk(node) { return node.closest(".blk"); }
  function codeKey(node) {
    // The nearest `.blk`, not the top-level record: a fold holds nested blocks with their own
    // ids and their own panes, and one Edit's bar must not resize its siblings.
    var b = codeBlk(node), id = b && b.id;
    return id && id !== "undefined" ? id : null; // `el.id = undefined` stringifies
  }
  function codeOneOf(node) { var k = codeKey(node); return k ? codeOne[k] : null; }
  function sizeOf(o) { return o && o.size !== undefined ? o.size : ms; }
  function wrapOf(o) { return o && o.wrap !== undefined ? o.wrap : wrap; }
  // Every mounted pane and bar under `root_` reads its OWN block's state — which makes this
  // both the global refresh (over `vwin`) and the re-apply a freshly materialized block needs
  // (#50 unmounts blocks as the reader scrolls), the same way `applyUserFolds` re-applies folds.
  function applyCodeIn(root_) {
    Array.prototype.slice.call(root_.querySelectorAll("[data-code]")).forEach(function (c) {
      var o = codeOneOf(c);
      // The size rule reads `--code-size` off the container, so an override is that one
      // property on that one element — no rule of its own.
      if (o && o.size !== undefined) c.style.setProperty("--code-size", o.size + "px");
      else c.style.removeProperty("--code-size");
      if (o && o.wrap !== undefined) c.setAttribute("data-wrap", o.wrap ? "1" : "0");
      else c.removeAttribute("data-wrap");
    });
    Array.prototype.slice.call(root_.querySelectorAll(".codebar")).forEach(function (bar) {
      var o = codeOneOf(bar);
      var v = bar.querySelector(".ms-val");
      if (v) v.textContent = sizeStepLabel(sizeOf(o));
      var w = bar.querySelector(".ms-wrap");
      if (!w) return;
      var on = wrapOf(o);
      w.textContent = on ? "⤶" : "↔";
      w.title = on
        ? "Long lines in this block: wrapping — click to scroll instead"
        : "Long lines in this block: scrolling — click to wrap instead";
      w.classList.toggle("on", !on);
    });
  }
  function refreshCode() { applyCodeIn(vwin); }
  function codeOverride(node) {
    var k = codeKey(node);
    return k ? (codeOne[k] || (codeOne[k] = {})) : null;
  }
  function codeSettled(node) {
    var k = codeKey(node), o = k && codeOne[k];
    if (o && o.size === undefined && o.wrap === undefined) delete codeOne[k];
    applyCodeIn(codeBlk(node) || vwin);
  }
  function stepBlockSize(node, d) {
    var o = codeOverride(node);
    if (!o) return;
    var next = shared.clampSize(sizeOf(o) + d);
    if (next === ms) delete o.size; else o.size = next;
    codeSettled(node);
    vw.sizeStepped();
  }
  function toggleBlockWrap(node) {
    var o = codeOverride(node);
    if (!o) return;
    var next = !wrapOf(o);
    if (next === wrap) delete o.wrap; else o.wrap = next;
    var note = vw.noteReflow();
    codeSettled(node);
    vw.reflowed(note);
  }
  function applyWide(on) {
    wide = on;
    var lay = $("layout"), mn = $("main");
    if (lay) lay.style.maxWidth = on ? "none" : "1160px";
    if (mn) mn.style.maxWidth = on ? "none" : "820px";
    var b = $("btn-wide");
    if (b) {
      // #127: icon-only. The tinted state, not a word, says which mode is on.
      b.style.color = on ? "var(--tool)" : "";
      b.style.borderColor = on ? "var(--tool)" : "";
      b.title = on ? "Back to reading width" : "Wide mode — drop the reading-width cap for diff-heavy sessions";
    }
  }
  function setWide(on) { applyWide(on); saveReading(); }
  // §8.6 kept the bar from clipping its trailing control by shedding button labels as the
  // window narrowed. #127 removed the cause: two rows, and those buttons are icons at every
  // width. Only the version chip still earns its keep by stepping aside.
  function fitBar() {
    var bs = document.querySelector("#topbar .brand-sub");
    if (bs) bs.style.display = window.innerWidth < 820 ? "none" : "";
  }

  // Where goTo lands a target's top (px from the viewport top).
  var GOTO_Y = 120;
  // `instant` skips the smooth animation — a long-distance jump in the virtual list
  // would otherwise re-window on every animation frame (and lose the landing
  // element's transient state to churn); short local moves stay smooth.
  // A line's height, at most: what a landing must fit inside the visible band (a mark, or the
  // first line of a taller target), and what a band must hold to show a hit at all.
  var LINE_H = 24;
  // The part of the window the reader sees, in `getBoundingClientRect` coordinates (#s1001), which
  // every search step judges and lands by. With a phone's keyboard up, iOS keeps `innerHeight` at
  // the whole window, the part above the keyboard is the visual viewport, and rects are measured
  // from that part's top: measured on an iPhone 17 Pro upright, `innerHeight` 714, the visual
  // viewport 376 tall at offsetTop 186, and the fixed top bar at −186. Chrome zoomed in by a pinch
  // measures rects from the layout viewport's top instead, the visible part `offsetTop` below it.
  // The bar is fixed at the layout viewport's top, so one rule covers both: the visible part starts
  // at the bar's top plus `offsetTop` and runs for the visual viewport's height. Judged against
  // `innerHeight` and the bar alone, a hit under the keyboard (#s1000) or above the visible part
  // counted as in view, and a landing at `GOTO_Y` from the layout top went above a zoomed-in view.
  // `ctop`..`cfoot` is where a target reads comfortably: 8px inside the band, and below what covers
  // the view's top where it shows. That is the bar, and the turn bar stuck under it (#s1017): mid-page
  // it is lit, 33px tall (78 to 111), and a hit landed under it is hidden. It counts to the depth
  // `coveredBand` gives it (#s986): to the bottom it has where it sticks, read from its box whether it
  // is lit or not, so a band judged before a landing and after it gives one answer. Its sticky `top`
  // is from the layout viewport's top, where the bar is fixed, so here it is measured from the bar's
  // top, where `coveredBand` measures from 0. The two agree while the bar's top is 0, and differ with
  // iOS's keyboard up upright (the bar at −186), where this one is right: the bars lie above the
  // visible part.
  // `cover` is the bars' bottom, and `clear` where the view's top is clear of them, which a hit must
  // lie below to be seen at all.
  // `holds`: a line fits there. Held sideways in Safari the keyboard leaves about 16px, under the
  // bar, which holds none (#s287); as a Home Screen app it leaves 126px, 15 of them below the turn
  // bar, which holds none either.
  // While the bar rides the keyboard (`rideBar`) its bottom is where it is drawn, and its top is
  // still read where the layout viewport has it (`barBox`), which the band is measured from.
  function visibleBand() {
    var bar = $("topbar"), turn = $("stickybar"), vv = window.visualViewport;
    var b = bar ? barBox(bar) : null;
    var top = (b ? b.top : 0) + (vv ? vv.offsetTop : 0);
    var foot = top + (vv && vv.height < window.innerHeight ? vv.height : window.innerHeight);
    var cover = b ? b.bottom : top, t = b && turn ? turn.getBoundingClientRect() : null;
    if (t && t.height > 0) cover = Math.max(cover, b.top + (parseFloat(getComputedStyle(turn).top) || 0) + t.height);
    var clear = Math.max(top, cover), ctop = clear + 8, cfoot = foot - 8;
    return { origin: b ? b.top : 0, top: top, cover: cover, clear: clear, foot: foot, ctop: ctop, cfoot: cfoot, holds: cfoot - ctop >= LINE_H };
  }
  // #s1446: on an upright iPhone the keyboard lies over the page, and Safari pans it to lift the
  // focused search field: the bar, fixed to the layout viewport's top, went off the glass with its
  // field and arrows. While the field has the keyboard the bar is drawn down by that pan. A pinch is
  // the reader's own pan (`scale`), and with the field unfocused there is no keyboard of ours (#s451).
  // A button of the bar takes the field's focus as it is pressed, before its click: a bar put back at
  // once left that click to the page under the finger, so it waits for the click (`barPressed`).
  var barShift = 0, barPressed = false;
  function rideBar() {
    var vv = window.visualViewport, bar = $("topbar");
    if (!vv || !bar || barPressed) return;
    var typing = document.activeElement === $("q") && Math.abs(vv.scale - 1) < 0.01;
    var shift = typing ? Math.max(0, Math.round(vv.offsetTop)) : 0;
    if (shift === barShift) return;
    barShift = shift;
    bar.style.transform = shift ? "translateY(" + shift + "px)" : "";
  }
  function barBox(bar) {
    var r = bar.getBoundingClientRect();
    return { top: r.top - barShift, bottom: r.bottom };
  }
  // Is this element already comfortably readable where it sits — clear of the fixed
  // chrome at the top and inside what the reader can see (`visibleBand`)? Used by navigation that
  // should move the SELECTION rather than the page when the reader can already see the target.
  // `band`: the visible band read before the move's own writes (see `goTo`), else read now.
  function inComfortableView(el, band) {
    var r = el.getBoundingClientRect(), b = band || visibleBand();
    return r.top >= b.ctop && r.bottom <= b.cfoot;
  }
  // Where a landing puts `el`'s top, in rect coordinates, which is what the engine's `top` means
  // (#s1001): `GOTO_Y` below the visible band's top, wherever its line fits the comfortable band
  // there (every window without a keyboard or a zoom, and a phone upright with its keyboard up).
  // Never above the comfortable band's top: the top bar and the turn bar stuck under it reach 111px
  // of `GOTO_Y`'s 120 (#s1017), and a turn bar a few pixels taller would otherwise have sent every
  // landing to the fallback. Where the line does not fit (a band that holds a line, but not one at
  // `GOTO_Y` below its top), a third of the comfortable band, never so low that the line crosses
  // its foot, as the app shell's `landOnCurrentMark` places a match. A band whose top is the layout
  // viewport's that holds a line below the bars holds it at `GOTO_Y` too, to within a pixel: the
  // fallback serves a short band whose top lies lower, as a view zoomed in far has (#s1023). A band
  // that holds no line gets `GOTO_Y` from the layout viewport's top, below the bars, where the hit
  // shows once the step has put the keyboard down (`keyboardDownIfHidden`). `band` as in
  // `inComfortableView`.
  function landingLine(el, band) {
    var b = band || visibleBand();
    if (!b.holds) return Math.max(b.origin + GOTO_Y, b.cover + 8);
    var h = Math.min(el.getBoundingClientRect().height, LINE_H), space = b.cfoot - b.ctop;
    var line = Math.max(b.top + GOTO_Y, b.ctop);
    if (line + h <= b.cfoot) return line;
    return b.ctop + Math.min(space / 3, space - h);
  }
  /// `keepIfVisible`: leave the viewport alone when the target is already on screen.
  /// `pin`: "acquire" for a turn step, which keeps following only at the true end (#s487); "drop"
  /// for a search step, which keeps it nowhere (#s762).
  /// `band`: the visible band the move read before any write of its own (#s1027). The band is the
  /// window's, which the page's own scroll does not change, but a band read after a jump in the same
  /// task can be measured from where iOS still had the fixed top bar. A search step from the
  /// session's end jumps to an unmounted hit's record first: on an iPhone 17 Pro held sideways as a
  /// Home Screen app with the keyboard up (walk24) the landing line read after a 9808px jump came to
  /// 9922, which fits the bar's box read about 9802px down, and the placement, −8387, was clamped
  /// to the page's top. Without one, the band is read here.
  function goTo(target, instant, keepIfVisible, pin, band) {
    if (!target) return;
    // Any move but a turn step's own ends the step's hold on the current turn (#s487, at stepTurn).
    if (pin !== "acquire") stepLanded = null;
    for (var p = target; p; p = p.parentElement) {
      if (!p.classList || !p.classList.contains("fold")) continue;
      // What a step opens is kept as the reader's own, as `goToId` keeps its chain (#s1075, #s1368):
      // on the record alone it lasted until the turn was emitted again, and a hit the reader had
      // shut before was shut over the match. One that stands open already is kept too (#s1378): a
      // filter that has been changed since may have opened it, on the record alone.
      keepFold(p.id, true);
      setFold(p, true);
    }
    // Folds opened above may have moved it, so the visibility test comes after them.
    var moved = !(keepIfVisible && inComfortableView(target, band));
    // The engine's `reveal` (framework §4.10): the target on the landing line (GOTO_Y inside what
    // the reader sees, `landingLine`), held there through what settles under it until the reader
    // moves. Smooth is the engine's own animation, which the reader's wheel interrupts.
    if (moved) vw.reveal(target, { top: landingLine(target, band), smooth: !instant, pin: pin });
    target.classList.add("flash");
    setTimeout(function () { target.classList.remove("flash"); }, 1000);
    return moved;
  }
  // Navigate to a block id through the virtual layer (#50): open its record's fold
  // chain, materialize its region, then land on the element (nested ids included).
  // `band`: the visible band a caller read before writes of its own that move the page (setting a
  // filter, #s1036); without one it is read here.
  function goToId(id, pin, band) {
    var ti = idIndex[id];
    if (ti == null) return;
    if (pin !== "acquire") stepLanded = null; // as in goTo (#s487)
    // The band before the jump, which `goTo` lands by (#s1034, as #s1027's search step does): read
    // after it, iOS can still have the fixed top bar where the page had it. In walk27 on an iPhone
    // 17 Pro held sideways as a Home Screen app with the keyboard up, the bar's box read 9751.7
    // after a 9800px script scroll, in the same task and the next frame, and 0 only after 100ms; a
    // turn chosen in the side list from the session's end asked for −1877, clamped to the top.
    band = band || visibleBand();
    withChain(records[ti], id, function (n) { if (isFoldRec(n)) { n.open = 1; keepFold(n.id, true); } });
    // The chain it opens is kept as the reader's own (`userFolds`, #61), as the app shell keeps what
    // a jump opens in its view's folds (`revealNavigationContext`) (#s1075). On the record alone it
    // lasted only until a live update re-emitted the turn with its authored state: a link to a Read
    // inside an activity at the end of a live session landed open, and the next turn shut the
    // activity over it, the row gone from under the landing.
    // One transaction (framework §4.10): the record at GOTO_Y with its opened chain re-rendered
    // (`dirtyFrom`), the window around it, the landing held through the measure that replaces
    // the estimates above it and through whatever settles after — until the reader moves. The
    // three-pass re-land loop and the 2s `holdLanding` timer this replaced saw only the heights
    // that existed while they ran. Stamped: every goToId is the reader's own navigation
    // (sidebar, search, filter), and the pin is decided at the destination (#94, #103) — landing
    // NEAR the tail must not pin.
    vw.jumpTo({ index: ti, top: GOTO_Y }, { dirtyFrom: ti, intent: true, pin: pin });
    var target = document.getElementById(id);
    if (target) goTo(target, true, false, pin, band);
    // With the search field's keyboard up, the keyboard goes down where the target's first line
    // would not show, by the rule a search step follows and with the same band (#s1037, the
    // maintainer's option (a)). In walk28 on an iPhone 17 Pro held sideways as a Home Screen app,
    // the keyboard left 126px and a turn chosen in the side list landed at 120: 6px of it inside
    // the band. Every caller goes through here: a turn in the side list, the lit turn bar, the turn
    // step, the filter (set and stepped) and a deep link. Nothing changes unless an on-screen
    // keyboard (a visual viewport shorter than the window, at no pinch zoom: iOS, iPadOS, Android)
    // is up with the search field focused. A record can run on below the keyboard, so only its
    // first line is judged (`firstLine`).
    if (target) keyboardDownIfHidden(target, band, true);
    // A landing at (nearly) the same y fires no scroll event — refresh the scrollspy explicitly.
    updateView();
    spy();
  }

  // §8.5 One clipboard helper for all call sites. Exports normally open from
  // file://, where navigator.clipboard is refused — so fall back to a hidden-textarea
  // execCommand and resolve success only when one path actually works. Never a false ✓.
  function copyText(text) {
    // Nothing to copy is a FAILURE, not a success: `writeText("")` resolves ok, which
    // turned a missing meta path into a false "copied transcript path" flash (#81).
    if (!text) return Promise.resolve(false);
    function legacy() {
      try {
        var ta = document.createElement("textarea");
        ta.value = text;
        ta.style.cssText = "position:fixed;top:-1000px;opacity:0";
        document.body.appendChild(ta);
        ta.select();
        var ok = document.execCommand("copy");
        ta.remove();
        return ok;
      } catch (e) { return false; }
    }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      return navigator.clipboard.writeText(text).then(function () { return true; }).catch(legacy);
    }
    return Promise.resolve(legacy());
  }
  // Button feedback: "copied" / "blocked" (never a false success). A codebar button
  // (stylesheet-styled) uses the `.bad` class so :hover still wins; others go inline.
  function copyBtn(btn, text) {
    var was = btn.dataset.label || (btn.dataset.label = btn.textContent);
    var inBar = !!btn.closest(".codebar");
    copyText(text).then(function (ok) {
      clearTimeout(btn._t);
      btn.textContent = ok ? "copied" : "blocked";
      if (inBar) btn.classList.toggle("bad", !ok);
      else btn.style.color = ok ? "" : "var(--delfg)";
      btn._t = setTimeout(function () {
        btn.textContent = was;
        if (inBar) btn.classList.remove("bad");
        else btn.style.color = "";
      }, 1300);
    });
  }

  document.addEventListener("click", function (e) {
    // ── per-turn "show as raw" override ──
    var rb = e.target.closest(".rawbtn");
    if (rb) {
      var id = rb.dataset.raw;
      // Flip away from whatever this turn shows NOW, so the button always does what it says
      // even when the global preference is on.
      rawOne[id] = !(rawOne[id] === undefined ? rawUser : rawOne[id]);
      refreshWindow();
      return;
    }
    // ── type/tool filter controls ──
    var tw = e.target.closest(".tool-tw");
    if (tw) {
      mcpOpen[tw.dataset.tw] = !mcpOpen[tw.dataset.tw];
      buildToolMenu();
      toolMenu(true);
      return;
    }
    var ti = e.target.closest(".tool-item");
    if (ti) { setFilter(ti.dataset.sel, ti.dataset.label); toolMenu(false); return; }
    if (e.target.closest(".tf-prev")) { filterNav(-1); return; } // ‹ previous hit (#49)
    if (e.target.closest(".tf-next")) { filterNav(1); return; }  // › next hit (#49)
    if (e.target.closest(".tf-x")) { setFilter(null); toolMenu(false); return; } // ✕ clears
    if (e.target.closest("#btn-tools")) { toolMenu(!$("toolmenu").classList.contains("on")); return; } // label opens menu
    // ── breadcrumb "↑ parent" ── if this view was opened in a new tab (so it has an
    // opener still showing the parent), return to parent = close this tab and refocus the
    // opener, rather than navigating a duplicate. Same-tab views (no opener) just follow the
    // link to the parent session.
    // The toolbar's persistent ↑ (#140) is the same step, so it shares this router.
    var upEl = e.target.closest(".crumb-up, #btn-up");
    if (upEl) {
      if (window.opener && !window.opener.closed) {
        e.preventDefault();
        try { window.opener.focus(); } catch (_) {}
        window.close();
        return;
      }
      // The crumb is an <a> and navigates itself; the toolbar button has no href.
      if (upEl.id === "btn-up" && upEl.dataset.parent) {
        location.href = "?session=" + encodeURIComponent(upEl.dataset.parent);
      }
      return;
    }
    // ── agents menu ── an item is an <a href> → let it navigate (this tab); the ⧉ icon
    // opens the same target in a new tab; the button toggles (unless disabled = no children).
    // Open WITHOUT `noopener` so the child keeps `window.opener` — that is what lets its
    // "↑ parent" close-and-return to this tab instead of opening yet another.
    var ant = e.target.closest(".agent-newtab");
    if (ant) { e.preventDefault(); e.stopPropagation(); window.open(ant.dataset.href, "_blank"); return; }
    if (e.target.closest(".agent-item")) return;
    if (e.target.closest("#btn-artifacts")) {
      if (!$("btn-artifacts").classList.contains("disabled")) {
        artifactMenu(!$("artifactmenu").classList.contains("on"));
      }
      toolMenu(false); agentMenu(false);
      return;
    }
    if (e.target.closest("#btn-agents")) {
      if (!$("btn-agents").classList.contains("disabled")) agentMenu(!$("agentmenu").classList.contains("on"));
      return;
    }
    // ── tasks menu (#70) ── the button toggles; clicks inside the panel fall through
    // to the task-row expander below without closing it.
    if (e.target.closest("#btn-tasks")) {
      taskPanel(!$("taskpanel").classList.contains("on"));
      return;
    }
    // The floating task panel (#83): ⌖ re-engages auto-centering, ✕ closes; it does
    // NOT close on outside clicks — it is a persistent panel, not a dropdown.
    if (e.target.closest(".tp-center")) {
      taskAutoFocus = true;
      var tc = document.querySelector(".tp-center");
      if (tc) tc.classList.add("autofocus");
      centerTasks();
      return;
    }
    if (e.target.closest(".tp-x")) {
      taskPanel(false);
      return;
    }
    // Any other click closes an open dropdown.
    if (!e.target.closest("#toolmenu")) toolMenu(false);
    if (!e.target.closest("#agentmenu")) agentMenu(false);
    if (!e.target.closest("#artifactmenu") && !e.target.closest("#btn-artifacts")) artifactMenu(false);
    if (!e.target.closest(".qscopewrap")) scopeMenu(false);

    // #139: an inline image opens full size.
    var aimg = e.target.closest(".aimg");
    if (aimg) { lightbox(aimg.src, aimg.alt); return; }


    var sid = e.target.closest("#sid");
    if (sid) {
      // The id keeps its node across meta records (#s966), which leave its words alone while it
      // says it copied, and the label it goes back to is the one `renderMeta` keeps.
      copyText(sid.dataset.path).then(function (ok) {
        clearTimeout(sid._t);
        sid._copied = true;
        sid.textContent = ok ? "copied transcript path" : "copy blocked — ⌘C the path";
        sid._t = setTimeout(function () { sid._copied = false; sid.textContent = sid.dataset.label || ""; }, 1400);
      });
      return;
    }
    var cpy = e.target.closest(".cpy");
    if (cpy) {
      var pre = cpy.closest(".fence").querySelector("pre");
      copyBtn(cpy, pre.textContent);
      return;
    }
    // §8.3 per-pane code controls (event-delegated). #173: these are the PANE's controls, so
    // they move THAT block only, and only for this reading — the keyboard (− + w) is what
    // moves the page-wide baseline, and it is the only thing that persists.
    var dn = e.target.closest(".ms-dn"), up = e.target.closest(".ms-up");
    if (dn || up) { stepBlockSize(up || dn, up ? 0.5 : -0.5); return; }
    var wb = e.target.closest(".ms-wrap");
    if (wb) { toggleBlockWrap(wb); return; }
    var cc = e.target.closest(".cpy-code");
    if (cc) {
      var blk = cc.closest(".codewrap").querySelector("[data-code]");
      var codeText = Array.prototype.map
        .call(blk.querySelectorAll(".code"), function (n) { return n.textContent; })
        .join("\n");
      copyBtn(cc, codeText);
      return;
    }
    // Clamp toggle on a long user turn: expand to full height, or re-collapse.
    var clamp = e.target.closest(".clampbtn");
    if (clamp) {
      vw.readerReshaped(); // #185 — the reader asked for this growth; it is not the tail moving
      var body = clamp.previousElementSibling;
      if (body.classList.contains("clamped")) {
        body.classList.remove("clamped");
        body.style.maxHeight = "";
        clamp.textContent = "▲ show less";
      } else {
        body.classList.add("clamped");
        body.style.maxHeight = clamp.dataset.cap + "px";
        clamp.textContent = clamp.dataset.more;
      }
      return;
    }
    var more = e.target.closest(".morebtn");
    if (more) {
      // #185: "⋯ N more lines" IS the control the owner was clicking. It reveals in place — no
      // reconcile — so the growth reaches the engine through the observer, and parked at the tail
      // the follow rule converges on it and scrolls away the lines just revealed.
      vw.readerReshaped();
      // #67: a SMALL expansion (content within MAX_BUFFER_LINES) is recorded by
      // record-id + ordinal so it survives rematerialization; large ones reset.
      var blk67 = more.closest(".blk");
      var hidden67 = $(more.dataset.more);
      if (blk67 && blk67.id && hidden67 && more.dataset.ord != null) {
        shared.rememberCap(capOpen, blk67.id, more.dataset.ord, hiddenLineCount(hidden67, more));
      }
      expandMore(more);
      return;
    }
    // §8.4 the `#` anchor COPIES a deep link — no scroll, no hash write, no fold
    // toggle. (Loading a URL that already has a hash still scrolls + expands.)
    var al = e.target.closest(".alink");
    if (al) {
      e.preventDefault();
      e.stopPropagation();
      var href = al.getAttribute("href");
      copyText(location.href.split("#")[0] + href).then(function (ok) {
        clearTimeout(al._t);
        al.textContent = ok ? "✓" : "⚠";
        al.style.opacity = "1";
        al.style.color = ok ? "var(--tool)" : "var(--delfg)";
        al.title = ok ? "Copy a link to this spot" : "Copy blocked — select the address bar and press ⌘C";
        al._t = setTimeout(function () {
          al.textContent = "#";
          al.style.opacity = "";
          al.style.color = "";
          al.title = "Copy a link to this spot";
        }, 1400);
      });
      return;
    }
    // A file path in a tool header reveals the file in the file manager (or copies the path), and
    // never folds the block.
    var tp = e.target.closest(".tool-path");
    if (tp) {
      if (location.protocol === "file:") return; // native file:// link works standalone
      e.preventDefault(); // served page: http→file:// is blocked, so ask the server
      var orig = tp.textContent;
      var reveal = function () {
        return fetch("__reveal?" + shared.stampQuery({ path: tp.dataset.path, sig: tp.dataset.sig }))
          .then(function (r) {
            tp.textContent = r.ok ? "revealed ✓" : "not found";
            setTimeout(function () { tp.textContent = orig; }, 1000);
            return r;
          })
          .catch(function () { /* server gone */ });
      };
      // #46: the shared two-stamp rule decides, as it does for the attachment card above.
      var action = shared.referenceAction({ revealSig: tp.dataset.sig, reveal: shared.revealHere() });
      if (action === "reveal") reveal();
      // #275: with NO stamp the server offered nothing to act on, and an unsigned `/__reveal` is
      // refused every time — this used to send one anyway and flash "not found". The rule's third
      // answer is to copy the path, which is what the app shell has always done with it.
      else copyText(tp.dataset.path).then(function (ok) {
        tp.textContent = ok ? "copied ✓" : "copy blocked";
        setTimeout(function () { tp.textContent = orig; }, 1000);
      });
      return;
    }
    // The agent-transcript link navigates (full page load to `?session=<id>`); let the
    // <a> do its thing instead of toggling the fold it sits in. An artifact link is the
    // same case — it opens claude.ai in a new tab and must not also fold the block.
    if (e.target.closest(".agent-open") || e.target.closest(".artifact-link")) return;
    var h = e.target.closest(".fold-h");
    if (h) { cycleFold(h.closest(".fold")); return; }
    var trow = e.target.closest(".task-row");
    if (trow) { trow.parentElement.classList.toggle("open"); return; }
    if (e.target.closest("#stickybar") && curTurn) { goToTurn(curTurn.id); return; }
    var si = e.target.closest(".side-item, .side-epoch");
    if (si) goToTurn(si.dataset.t);
  });

  // #s957: on a phone (`PHONE_QUERY`) the side list is a layer the top bar's ☰ opens over the
  // transcript (export.css), never a column beside it. A turn chosen there shuts it on the way to
  // the turn; a tap beside it shuts it and is spent on that, as a scrim's would be. Open or shut is
  // this page view's alone: nothing is stored. Off a phone the class is never set, so the column
  // and its clicks are as they were.
  var turnsBtn = $("btn-turns"), sidebarEl = $("sidebar");
  var sideOpen = function () { return document.body.classList.contains("side-open"); };
  function setSideOpen(on) {
    if (sideOpen() === on) return;
    document.body.classList.toggle("side-open", on);
    if (turnsBtn) turnsBtn.setAttribute("aria-expanded", on ? "true" : "false");
    if (!on || !sidebarEl) return;
    // The scrollspy's own scrollIntoView did nothing while the list was not drawn: bring the
    // current turn into the layer's view, moving the layer alone.
    var act = turnlist.querySelector(".side-item.active");
    if (!act) return;
    var r = act.getBoundingClientRect(), s = sidebarEl.getBoundingClientRect();
    if (r.top < s.top || r.bottom > s.bottom) sidebarEl.scrollTop += r.top - s.top - (s.height - r.height) / 2;
  }
  if (turnsBtn) turnsBtn.addEventListener("click", function () { setSideOpen(!sideOpen()); });
  // #s967 (the owner's decision s969): the top bar's ⤒ takes the reader to the session's first
  // record with the page at its very top, the masthead above it, where iOS's status-bar tap takes a
  // page that is not following. While the page follows, that tap does nothing: it is a scroll with
  // no input behind it, which the follow rule heals (framework §1.6). This press is the reader's
  // own, a commanded jump through the engine (as a turn chosen in the list is) that drops the
  // follow pin wherever it lands, so what arrives after it does not pull them back.
  var topBtn = $("btn-top");
  if (topBtn) topBtn.addEventListener("click", function () {
    stepLanded = null;
    if (vw.jumpTo({ index: 0, top: vw.contentTop() }, { intent: true, pin: "drop" })) updateView();
  });
  document.addEventListener("click", function (e) {
    if (!sideOpen()) return;
    var t = e.target;
    if (!(t instanceof Element) || t.closest("#btn-turns")) return;
    if (t.closest("#sidebar")) {
      if (t.closest(".side-item, .side-epoch")) setSideOpen(false);
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    setSideOpen(false);
  }, true);
  // #s963: on a phone the search box moves to the bar's first row, before the view buttons, where
  // the brand gives way (export.css); the second row keeps ☰ and the menus. Upright on a 402px
  // phone the second row with the box in it squeezed the field to nothing and pushed Tasks past the
  // screen. Off a phone the box goes back before Tasks, where the markup has it.
  var searchBox = document.querySelector("#topbar .searchbox");
  var barRows = document.querySelectorAll("#topbar .tbrow");
  function placeSearch(phone) {
    if (!searchBox || barRows.length < 2) return;
    var row = phone ? barRows[0] : barRows[1], before = phone ? $("btn-exp") : $("tasknav");
    if (searchBox.parentNode === row && searchBox.nextElementSibling === before) return;
    row.insertBefore(searchBox, before);
  }
  // #s963: the session's id, directory and counts (#127's bits) leave the bar on a phone, which has
  // no room for them, for the masthead after the title and its duration line, where they wrap.
  // Once: #127 keeps them out of the masthead because the bar shows them. The id there still copies
  // the transcript's path, the only control that does. Off a phone they go back after the brand.
  var sessionBits = $("sessionbits"), sessionHead = document.querySelector("#main > .session-header");
  function placeBits(phone) {
    if (!sessionBits || !sessionHead || !barRows.length) return;
    var home = phone ? sessionHead : barRows[0], before = phone ? null : $("btn-exp");
    if (sessionBits.parentNode === home && sessionBits.nextElementSibling === before) return;
    home.insertBefore(sessionBits, before);
  }
  if (typeof matchMedia === "function") {
    var phoneMq = matchMedia(shared.PHONE_QUERY);
    var phoneChanged = function () {
      if (!phoneMq.matches) setSideOpen(false);
      placeSearch(phoneMq.matches);
      placeBits(phoneMq.matches);
    };
    placeSearch(phoneMq.matches);
    placeBits(phoneMq.matches);
    if (phoneMq.addEventListener) phoneMq.addEventListener("change", phoneChanged);
  }

  var themeBtn = $("btn-theme");
  if (themeBtn) themeBtn.addEventListener("click", function () {
    var next = root.getAttribute("data-theme") === "light" ? "dark" : "light";
    lsSet(THEME_KEY, next);
    applyTheme(next);
  });
  // Global "show user turns as raw". Turning it on clears per-turn overrides, so the
  // control is never fighting a stale exception the reader has forgotten about.
  function setRawUser(on) {
    rawUser = on;
    rawOne = {};
    saveReading();
    var b = $("btn-raw");
    if (b) {
      b.style.color = on ? "var(--tool)" : "";
      b.style.borderColor = on ? "var(--tool)" : "";
      b.title = on ? "Show user turns rendered" : "Show user turns as raw text — exactly as typed, whitespace intact";
    }
    refreshWindow();
  }
  var rawBtn = $("btn-raw");
  if (rawBtn) {
    rawBtn.addEventListener("click", function () { setRawUser(!rawUser); });
    if (rawUser) setRawUser(true);   // reflect the stored preference in the button
  }
  $("btn-exp").addEventListener("click", function () { allFolds(true); });
  $("btn-col").addEventListener("click", function () { allFolds(false); });
  // The viewport history (#197, design/viewport-history.md): the engine's last hour — the
  // reader's actions, its state after every transaction, the shape of every delta — as JSON for
  // a bug report: kinds, heights, indices, turns and timings, never content.
  // `copy(__viewportHistory.export())` in the console is the same object.
  function saveHistory() {
    var out = vw.exportHistory();
    var stamp = new Date().toISOString().replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z");
    saveBlob("viewport-history-classic-" + stamp + ".json", new Blob([JSON.stringify(out)], { type: "application/json" }));
  }
  var histBtn = $("btn-hist");
  if (histBtn) histBtn.addEventListener("click", saveHistory);
  // …and every top-bar control the reader presses is an action in it, by id.
  $("topbar").addEventListener("click", function (e) {
    var b = e.target.closest ? e.target.closest(".tbtn") : null;
    if (b && b.id) vw.noteAction("control", b.id);
  }, true);
  var wideBtn = $("btn-wide");
  if (wideBtn) wideBtn.addEventListener("click", function () { setWide(!wide); });
  window.addEventListener("resize", function () { fitBar(); }, { passive: true });

  // ── search ───────────────────────────────────────────────────────────
  // Hits live on the RECORDS (`hitRecs`/`totalHits`, #50); the window's occurrences are
  // wrapped in <mark class="hl"> as their blocks materialize; one that crosses bold, code or a
  // link has a <mark class="hl-more"> for each piece after its first (#s1438), so a hit is one
  // `mark.hl` whatever it crosses. Enter cycles the global
  // hit index, materializing + marking `.cur` on the way (Shift+Enter goes back).
  var q = $("q");
  q.addEventListener("focus", rideBar);
  q.addEventListener("blur", rideBar);
  var barTimer = 0, barLetGo = function () { clearTimeout(barTimer); if (barPressed) { barPressed = false; rideBar(); } };
  $("topbar").addEventListener("mousedown", function () {
    if (barShift) { clearTimeout(barTimer); barPressed = true; barTimer = setTimeout(barLetGo, 400); } // a press that ends in no click
  });
  window.addEventListener("click", barLetGo, true); // ahead of the button's own, which may measure the bar
  if (window.visualViewport) {
    ["resize", "scroll"].forEach(function (type) { window.visualViewport.addEventListener(type, rideBar); });
  }
  // The keys that open it, from the shared table: "/" and the platform's ⌘F or Ctrl+F (#s509).
  q.placeholder = "Search transcript  ( " + shared.hintFor("search") + " )";
  var hitRecs = [];   // {rec, count, start} per record with hits, in stream order (#50)
  var totalHits = 0;
  function clearHl() {
    searchNeedle = "";
    searchScope = null;
    var touched = [];
    all("#stream mark.hl, #stream mark.hl-more").forEach(function (m) {
      var p = m.parentNode;
      p.replaceChild(document.createTextNode(m.textContent), m);
      if (touched.indexOf(p) === -1) touched.push(p);
    });
    touched.forEach(function (p) { p.normalize(); }); // merge the split text nodes back
  }
  // Search scans the RECORDS' text (#50 — the DOM only holds the window). Text per
  // record is extracted once, lazily, in tree order. The same walk also builds one
  // projection per search class: an `act` owns only its thinking prose under `t`, while
  // each absorbed child tool owns its command/output under `o`/`b`/`r`/`e`.
  // The haystack and the scope classes are the shared module's (html/shared/search.js, #111):
  // one definition of "a record's text" with the app shell, its strip included (#s1438: this page
  // read a scratch element's text, which joins a paragraph's last word to the next one's first).
  function ownTextParts(b) { return shared.ownTextParts(b, shared.stripTags); }
  var CLASS_BIT = shared.CLASS_BIT;
  var directMask = shared.directMask;
  var scopeMask = shared.scopeMask;
  function ensureRecText(i) {
    if (recText[i] != null && recSearchParts[i] != null) return;
    // The text and its ownership spans are the shared module's (#101), lowercased per own text.
    var r = shared.recordTextParts(records[i], shared.stripTags, function (s) { return s.toLowerCase(); });
    recText[i] = r.text;
    recSearchParts[i] = r.parts;
  }
  function textOfRec(i) {
    ensureRecText(i);
    return recText[i];
  }
  // One record's hits, and — when `counts` is given — every part's hits added into the per-class
  // rows: the shared rule (#118, shared/search.js countRecord), which both pages now run.
  // The active filter as the shared grammar's tool facets (#292): a tool selector asks for that
  // tool, a tree node for its family, a KIND selector for neither — a kind is a class, not a tool.
  function filterTools() {
    if (!filter) return null;
    var want = parseFilterSel(filter);
    if (want.tool) return [{ name: want.tool, prefix: false }];
    if (want.toolPre) return [{ name: want.toolPre, prefix: true }];
    return null;
  }
  function countRec(i, set, lc, whole, counts) {
    ensureRecText(i);
    // With a filter on, a text hit counts inside the CALL the filter kept (design
    // in-session-search.md §4): the words of the thinking that absorbed it are the thinking's.
    return shared.countRecord(recText[i], recSearchParts[i], lc, whole, scopeMask(set), counts || null, searchTools || filterTools());
  }
  var wholeAt = shared.wholeAt;
  var countOcc = shared.countOcc;
  // The marks record `i` has once it is drawn, by `markHits`' rule (where the box or the filter names
  // tools, only a match inside one of their calls is marked), in the order they stand in: a run's own
  // line, its calls, its thoughts. Runs that join keep that order, and what stood by itself, a card or a
  // task's notice, joins among the calls (#s1386).
  function marksOf(i) {
    ensureRecText(i);
    var b = records[i], run = b.kind === "think" || b.kind === "act", n = { line: 0, calls: 0, thoughts: 0 };
    var whole = !!(searchScope && searchScope.w), tools = searchTools || filterTools(), wanted = scopeMask(searchScope);
    recSearchParts[i].forEach(function (part, k) {
      if ((wanted && !(part.mask & wanted)) || (tools && !shared.toolMatches(part.tool, tools))) return;
      var own = countOcc(recText[i].slice(part.start, part.end), searchNeedle, whole);
      if (run && !k) {
        (b.body || []).forEach(function (p) { if (p.p === "think") n.thoughts += countOcc(shared.stripTags(p.h).toLowerCase(), searchNeedle, whole); });
        n.line += own - n.thoughts;
      } else n.calls += own;
    });
    return n;
  }
  // Where the marks of `part` begin in a record with the marks `n`.
  function marksBefore(n, part) { return part === "line" ? 0 : part === "calls" ? n.line : n.line + n.calls; }
  function kindInScope(k, set) {
    var wanted = scopeMask(set);
    return !wanted || !!(directMask(k) & wanted);
  }
  var restOf = new WeakMap(); // a hit's first mark → the marks of its later pieces
  function setCurrent(mark) {
    [mark].concat(restOf.get(mark) || []).forEach(function (m) { m.classList.add("cur"); });
  }
  function markHits(blk, lc, whole) {
    // A tool facet marks only inside the call it names (#292) — the same part-precision the
    // count has, so what is highlighted and what is counted cannot disagree.
    var tools = searchTools || filterTools(), head = null;
    shared.markHits(blk, lc, whole, function (node) {
      var at = node.parentElement, owner = searchScope && at.closest(".blk"), holder = tools && at.closest("[data-tool]");
      return (!searchScope || (owner && kindInScope(owner.dataset.kind, searchScope)))
        && (!tools || (holder && shared.toolMatches(holder.dataset.tool, tools)));
    }, function (hit, piece) {
      var mark = el("mark", piece ? "hl-more" : "hl");
      if (piece) restOf.get(head).push(mark);
      else restOf.set(head = mark, []);
      return mark;
    });
  }
  // The `uatow:` prefix (#367, case-insensitive): at the start of the box, a run of DISTINCT
  // letters — u (your turns: user+command), a (agent replies), t (thinking, both think and act),
  // o (tools), w (whole-word modifier) — then `:`, ORDER-FREE, so `aut:` ≡ `uat:` and `tw:` means
  // whole words in thinking prose. `o(…)` narrows the tools: `o(B):` Bash, `o(Bash,Read):` by name.
  // A LEADING colon escapes: `:ua: x` searches the literal `ua: x`.
  // The `uatow:` grammar is the shared module's (#101, #367) — one parser with the app shell.
  // The letters inside `o(…)` are the shared table's, from this page's own tool counts.
  function resolveSearchTools(spec) {
    return shared.resolveTools(spec, shared.toolLetters(pageToolCounts));
  }
  function searchInScope(i) {
    return !searchScope || countRec(i, searchScope, searchNeedle, !!searchScope.w) > 0;
  }
  var scopeLetters = shared.scopeLetters;
  var activeLetters = shared.activeLetters;
  // A search ended at the session's true end follows the end again (#s762, as the shell's
  // `followAtTrueEnd`): its steps dropped the pin, and a reader who ends it there is where a jump to
  // the end takes them.
  function followAtTrueEnd() {
    if (vw.following || !records.length || vw.gapToBottom() > vw.slacks.acquire) return;
    setFollowing(true);
    vw.followChanged();
  }
  function search(v) {
    var qc = $("qcount");
    // A search was running: a needle or scope letters (`clearHl` below empties both), or tools
    // the box named, as the shell counts its own. A last query with no hits still counts.
    var wasSearching = !!searchNeedle || !!searchScope || !!searchTools || hitRecs.length > 0;
    showQNav(false);
    clearHl();
    navPos = -1;
    navMark = -1;
    curHit = null;
    heldHit = null;
    hitRecs = [];
    totalHits = 0;
    // The query split — the escape, the pure-scope run, the two-character floor — is the
    // shared rule (#118, shared/search.js splitQuery).
    var q = shared.splitQuery(v, undefined, resolveSearchTools);
    if (q.tooShort) {
      qc.textContent = "";
      classCounts = null;
      updateScopeCounts();
      if (wasSearching) followAtTrueEnd();
      return;
    }
    if (wasSearching && !q.lc && !q.set && !(q.tools && q.tools.length)) followAtTrueEnd();
    searchScope = q.set;
    // The box's own `o(…)` (#292, #367): one grammar with the app shell, so typed tools narrow
    // the search here too. The MENU's filter is this page's cut and still narrows beside it
    // (`filterTools`); typed tools take precedence when both are present, because the box is
    // what the reader just said.
    searchTools = q.tools && q.tools.length ? q.tools : null;
    searchToolSpec = q.toolSpec || "";
    var lc = q.lc;
    searchNeedle = lc;
    classCounts = shared.zeroCounts();
    var whole = !!(searchScope && searchScope.w);
    for (var i = 0; i < records.length; i++) {
      // A record the filter hides is not on the page, so its hits are neither counted nor
      // steppable (#292, design §4: one count, one step list — the combined query's). This page
      // used to count them, so the box could promise hits the reader could not reach.
      if (isHiddenRec(i)) continue;
      var n = countRec(i, searchScope, lc, whole, classCounts);
      if (n) { hitRecs.push({ rec: i, count: n, start: totalHits }); totalHits += n; }
    }
    updateScopeCounts();
    matEls().forEach(function (e) {
      if (searchInScope(+e.dataset.idx)) markHits(e, lc, whole);
    });
    paintQCount();
  }
  // The count the box shows: "N hits" (with the scope letters and the whole-word note), or
  // the current hit's position "k/N" while the reader is stepping. One painter, so a count
  // that changes under a stepping reader keeps the form they were looking at (#71).
  function paintQCount() {
    var qc = $("qcount");
    if (!searchNeedle) { qc.textContent = ""; showQNav(false); return; }
    var whole = !!(searchScope && searchScope.w);
    var hr = curHit && navPos >= 0 ? hitRecs[navPos] : null;
    qc.textContent = hr
      ? (hr.start + Math.min(navMark, hr.count - 1) + 1) + "/" + totalHits
      : shared.countLabel(totalHits, searchScope, whole, searchToolSpec);
    showQNav(totalHits > 0);
  }
  // Hits follow the RECORDS as they arrive and retreat (#71): a record appended while a
  // needle is set is counted on the spot, and a tail rewrite drops the hits it took with it —
  // the count the box shows is always the count over the records the page holds, without
  // re-running the search over all of them on every apply.
  function countNewRecord(i) {
    if (!searchNeedle) return;
    var held = heldHit && heldHit.rec === i ? heldHit : null;
    if (held) heldHit = null;
    if (isHiddenRec(i)) return; // as in `search`: hidden is not on the page (#292)
    var whole = !!(searchScope && searchScope.w);
    var n = countRec(i, searchScope, searchNeedle, whole, classCounts);
    if (!n) return;
    hitRecs.push({ rec: i, count: n, start: totalHits });
    totalHits += n;
    // The record the reader was stepping in came back with hits: its hit is current again, and
    // the record's next render marks it (`postMat`).
    if (held) {
      navPos = hitRecs.length - 1;
      navMark = Math.min(marksBefore(marksOf(i), held.part) + held.n, n - 1);
      curHit = held.marked ? { rec: i, mark: navMark } : null;
    }
    updateScopeCounts();
    paintQCount();
  }
  function dropHitsFrom(from) {
    if (!searchNeedle || !hitRecs.length || hitRecs[hitRecs.length - 1].rec < from) return;
    var at = navPos >= 0 ? hitRecs[navPos] : null;
    var held = null;
    if (at && at.rec >= from) {
      // The record may come back in another place, or in one group with records before it, whose hits
      // then come first (#s1381). Counted by the marks they will have, as `navMark` counts: a record the
      // filter hides is in no hit list, and its calls are on the page once they join a group that shows.
      // A group's calls all stand before its thoughts, so a mark keeps its place among those of its part.
      var to = recMoves ? shared.movedTo(recMoves, at.rec) : at.rec, own = marksOf(at.rec);
      var part = navMark < own.line ? "line" : navMark < own.line + own.calls ? "calls" : "thoughts", n = navMark - marksBefore(own, part);
      if (recMoves && to != null && part !== "line") for (var r = from; r < at.rec; r++) if (shared.movedTo(recMoves, r) === to) n += marksOf(r)[part];
      if (to != null) held = { rec: to, part: part, n: n, marked: !!curHit };
      recMoves = null; // once: what comes back is counted by its new place
    }
    while (hitRecs.length && hitRecs[hitRecs.length - 1].rec >= from) hitRecs.pop();
    var last = hitRecs[hitRecs.length - 1];
    totalHits = last ? last.start + last.count : 0;
    if (navPos >= hitRecs.length) { navPos = -1; navMark = -1; curHit = null; heldHit = held; }
    if (classCounts) {
      var whole = !!(searchScope && searchScope.w);
      classCounts = shared.zeroCounts();
      // The rebuild walks the records that still HOLD hits — a record whose per-class hits all
      // sit outside the active scope is not in that list, so a scoped row can read low until
      // the next full run. Kept as it was: it is the classic page's number, and moving it is a
      // change to what a reader sees, not a refactor.
      hitRecs.forEach(function (h) { countRec(h.rec, searchScope, searchNeedle, whole, classCounts); });
      updateScopeCounts();
    }
    paintQCount();
  }
  // Materialize record `ti` and return its element (shared by hit nav). Mounted already — a
  // match the reader can see, or one a step away — it is returned where it is, and the reader is
  // not moved (the step decides that from the mark's own rect). Not mounted, the record is the
  // landing (framework §4.11): mounted around and placed at GOTO_Y with no follow decision — the
  // reveal of the mark inside it, which the step then FORCES (`had` below), decides once, as the
  // mount-without-placing this replaced never decided. Both writes land in this task; nothing
  // paints between them, and the mark ends on the landing line as it did before.
  function matRecord(ti) {
    var target = mountedRecord(ti);
    if (target) return target;
    vw.jumpTo({ index: ti, top: GOTO_Y }, { decide: false });
    return mountedRecord(ti);
  }
  function mountedRecord(ti) {
    var target = null;
    matEls().some(function (e) {
      if (+e.dataset.idx === ti) { target = e; return true; }
      return false;
    });
    return target;
  }
  // #102: a hit can sit inside a "⋯ N more lines" cap (a display:none `.more` div)
  // or a clamped user turn (`.clamped`, max-height + overflow:hidden) — goTo opens
  // FOLDS but neither of these, so the jump either derived its target from a zero
  // rect (hidden ⇒ scrolled to ~page top) or landed on a clipped, invisible mark.
  // Expand the whole enclosing chain first, recording small cap expansions exactly
  // like a click would (#67) so they survive rematerialization.
  function revealMark(m) {
    shared.revealMermaidSource(m);
    for (var p = m.parentElement; p; p = p.parentElement) {
      if (p.classList.contains("more") && !p.classList.contains("shown")) {
        var btn = document.querySelector('.morebtn[data-more="' + p.id + '"]');
        if (btn) {
          var blk = btn.closest(".blk");
          if (blk && blk.id && btn.dataset.ord != null) {
            shared.rememberCap(capOpen, blk.id, btn.dataset.ord, hiddenLineCount(p, btn));
          }
          expandMore(btn);
        } else {
          p.classList.add("shown");
        }
      }
      if (p.classList.contains("clamped")) {
        var cb = p.nextElementSibling;
        if (cb && cb.classList.contains("clampbtn")) {
          p.classList.remove("clamped");
          p.style.maxHeight = "";
          cb.textContent = "▲ show less";
        }
      }
      // #262: a hit inside the head's one-line TARGET. The span is `nowrap` + `overflow:hidden`
      // — measured 571px wide over a 44,784px command — so the mark sits thousands of pixels
      // outside it and NOTHING the reader can scroll brings it in: the box has no scrollbar and
      // nobody writes its scrollLeft. The count said 4 and three were reachable. Showing the
      // target in full is the state the head's own third click step gives it (#129), so this
      // reveals it the way the reader would, rather than inventing a fourth state.
      if (p.classList.contains("tool-target") || p.classList.contains("tool-path")) {
        // Unconditionally, NOT `if it measures clipped`: at this moment the block has just been
        // rendered and the collapsed target style has not been applied yet, so the span still
        // WRAPS and reports scrollWidth === clientWidth. Measured — `revealMark` ran on the
        // right node with the right parent and the clip test said "nothing to reveal", then
        // `setFoldOpen` made it `nowrap` and the hit went 22,895px off screen. A target that
        // did not need opening out is unchanged by `pre-wrap` anyway, so the test bought
        // nothing and cost the first hit of every search.
        setTargetFull(p.closest(".fold"), true);
      }
    }
  }
  // Record-FIRST stepping: `hitRecs` — the record-TEXT counts, the same source of
  // truth the total comes from — is the authoritative walk, and the DOM's marks are
  // presentation. The old walk (#66) stepped the rendered marks and skipped any hit
  // record whose occurrences the DOM could not mark (then every needle spanning styled
  // text; since #s1438 that is marked, and what is left is little: raw view shows the
  // stars of a phrase the text holds without them). Skipping was wrong twice over: those hits were
  // unreachable — with mark-poor content the walk visibly cycled among the few
  // markable blocks — and every skip forced a full window rebuild via matRecord,
  // freezing the page for the length of the scan.
  //
  // The rule now: EVERY press MOVES. Per hit record the walk visits each rendered
  // mark once — or the record itself, once, when the DOM could mark nothing — and
  // then crosses to the NEXT hit record. Occurrences beyond what the DOM can mark
  // are not separate stops (they would land on the same pixel repeatedly, a stall
  // that reads as "the button does nothing"); the flat counter says where in the
  // TOTAL the landing sits, so crossing a mark-poor record advances it by that
  // record's whole count. Cost per press is bounded: at most two window
  // materializations (the boundary cross), never a scan.
  var navPos = -1, navMark = -1; // hit-record position + mark index (Infinity = enter at the END)
  var curHit = null; // {rec, mark} — re-applied on rematerialization (postMat)
  // The hit the reader was stepping in when a tail rewrite took its record (#s763, #165), or the
  // resync after a failed apply (`resetFrom(0)`): the rewrite emits that record again, and
  // `countNewRecord` makes its hit current again when it still holds one, as the app shell keeps
  // its current hit by record index (`recordState.landed`). The rule is by index, as the shell's
  // is, the one the record has now (#s1381): a truncate that never emits that index again leaves it
  // held, and a later record there that holds a hit is current. A step or a new search supersedes it.
  var heldHit = null; // {rec, part, n, marked}
  // A phone's keyboard can hide a hit no landing can show (#s996, #s1001). Mid-page the landing
  // brings the hit into the visible band above the keyboard (#s1000), but in two places it cannot.
  // In the session's last lines the page is already at its end, and iOS keeps `innerHeight` at the
  // whole window until the reader drags, so the page cannot scroll any further: measured on an
  // iPhone 17 Pro upright, the last hit sat 197px under the keyboard. And held sideways in Safari
  // the keyboard leaves about 16px, under the top bar, where no line fits anywhere on the page
  // (`visibleBand().holds`), and as a Home Screen app 126px, which the top bar and the turn bar
  // stuck under it leave no line of (#s1017). There the step puts the keyboard down, by blurring
  // the search field, and the hit shows (the owner's choice on #s999). Only then: with a keyboard
  // up (a visual viewport shorter than `innerHeight`, at no pinch zoom, which shortens it too), with
  // the field focused, and with the mark outside the visible band. The landing's instant write is
  // made inside `goTo`, so the rect read after it is where the hit rests. The band is the one the
  // step read before its writes (`goTo`'s `band`, #s1027): read after a jump, iOS can still have the
  // bar where the page had it. The app shell's Return does the same where no line shows above its
  // find pill (`noLineAboveFindPill`). `goToId` follows the same rule for its target (#s1037), a
  // record that can be far taller than the band: `firstLine` judges only its first line, as
  // `landingLine` places one. At the page's end, where the scroll-further return below does not
  // apply, a whole-rect test put the keyboard down over a tall turn whose first line showed. A
  // search mark is judged whole, as before: a mark that wraps spans two lines.
  function keyboardDownIfHidden(m, band, firstLine) {
    var vv = window.visualViewport;
    if (!vv || Math.abs(vv.scale - 1) >= 0.01 || vv.height >= window.innerHeight) return;
    if (document.activeElement !== q) return;
    var b = band || visibleBand(), r = m.getBoundingClientRect();
    var bottom = firstLine ? Math.min(r.bottom, r.top + LINE_H) : r.bottom;
    // Shown: below what covers the view's top, the bars (`clear`, #s1017), and above the keyboard.
    if (r.top >= b.clear && bottom <= b.foot) return;
    if (b.holds && vw.furthestTop() - vw.frame.scrollTop() > 1) return;
    q.blur();
  }
  function stepHit(dir) {
    if (!hitRecs.length) return;
    heldHit = null;
    // Every step is user-initiated navigation, whatever triggered it — ⏎ in the box
    // (whose keydown the intent listener deliberately ignores: TYPING is not scroll
    // intent), the ▲▼ steppers, anything later. Mark the intent like goToId does, so
    // the follow classifier reads the jump's scroll as the user moving. Without this,
    // a step from a PINNED live view is displacement, healed by an instant snap back
    // to the tail — a search that "finds 14 hits you can never see".
    // The stamp forgets the engine's writes, as the reader's input does, and a step can then write
    // nothing: a hit already in comfortable view runs no command, and one revealed where the page's
    // end holds the view still (under a phone's keyboard, #s767) writes nothing either. The engine's
    // latest write that no scroll event has reported yet is read first and kept after the landing,
    // as `command()` keeps it for a stamp it is given (#s1081): its late event, at the true end and
    // made before this stamp, was read as the reader's and took back the pin the step drops (#s1087).
    var unheard = vw.unheardWrite();
    vw.markIntent();
    // Continuing the SEQUENCE only makes sense while the reader is still at the current
    // hit. If they moved — scrolled away, clicked a turn, jumped through the sidebar — the
    // stored position is where the search was, not where they are, and "next" means next
    // FROM HERE. So: current anchor off-screen (or unmaterialized, which is the same fact
    // seen by the virtualizer) ⇒ drop the sequence and re-enter through the viewport
    // anchor below. The anchor is the cur mark when one rendered, else the hit record's
    // own element (a mark-less landing is still a position the reader is AT).
    // Both read the visible band (#s1001): a current hit under a phone's keyboard is not where the
    // reader is, though it sits inside `innerHeight`, which iOS keeps at the whole window, and
    // "from here" starts at the band's top. A band that holds no line (a phone held sideways) shows
    // no hit at all, so there the window judges as before: the step puts the keyboard down, and a
    // reader who brings it back and steps again goes on from the hit they were shown.
    var band = visibleBand();
    var seen = band.holds ? band : { top: 0, foot: window.innerHeight };
    if (navPos >= 0) {
      var anchor = document.querySelector("#stream mark.hl.cur");
      if (!anchor && hitRecs[navPos]) {
        anchor = document.querySelector(
          '#stream [data-idx="' + hitRecs[navPos].rec + '"]'
        );
      }
      var off = true;
      if (anchor) {
        var cr = anchor.getBoundingClientRect();
        off = cr.bottom < seen.top || cr.top > seen.foot;
      }
      if (off) {
        navPos = -1;
        navMark = -1;
      }
    }
    if (navPos < 0) {
      // Entering navigation: start from the viewport, not the top of the document. `k` is
      // the first hit record that BEGINS at or below the viewport top (stream coords) —
      // the nearest hit that is on screen or reached by scrolling down. Forward starts
      // there (wrapping to the first hit when every hit is behind); backward starts on the
      // hit just above (wrapping to the last). Enter/n keep cycling through the wrap below.
      var vt = window.scrollY - streamTop() + seen.top;
      var k = -1;
      for (var f = 0; f < hitRecs.length; f++) {
        if (P()[hitRecs[f].rec] >= vt) { k = f; break; }
      }
      if (dir > 0) {
        navPos = k >= 0 ? k : 0;
        navMark = 0;
      } else {
        navPos = k > 0 ? k - 1 : hitRecs.length - 1;
        navMark = Infinity; // the record's LAST visit, known after materialization
      }
    } else {
      navMark += dir;
      if (navMark < 0) {
        navPos = (navPos - 1 + hitRecs.length) % hitRecs.length; // wraps
        navMark = Infinity;
      }
    }
    // Resolve the landing. A record's visit count needs its DOM (marks are counted
    // after materialization), so a forward boundary-cross resolves here — at most one
    // extra iteration, because every hit record yields at least one landing.
    var hr, el, marks, visits, had;
    for (;;) {
      hr = hitRecs[navPos];
      // Only a record mounted BEFORE this step can hold a match the reader already sees; one the
      // walk brings in sits with its top on the landing line, and its match is placed there too.
      had = mountedRecord(hr.rec);
      el = had || matRecord(hr.rec);
      marks = el ? el.querySelectorAll("mark.hl") : [];
      // Visits: each rendered mark once (capped at the counted occurrences when the
      // DOM over-renders — a fold's collapsed and expanded faces can both match), or
      // ONE landing on the record when nothing could be marked.
      visits = marks.length ? Math.min(marks.length, Math.max(hr.count, 1)) : 1;
      if (navMark === Infinity) navMark = visits - 1; // entered stepping backward
      if (navMark < visits) break;
      navPos = (navPos + 1) % hitRecs.length; // forward cross — wraps
      navMark = 0;
    }
    all("#stream mark.cur").forEach(function (m) { m.classList.remove("cur"); });
    var m = marks.length ? marks[navMark] : null;
    curHit = m ? { rec: hr.rec, mark: navMark } : null;
    // The flat position of THIS landing within the total: mark-poor records advance
    // it by their whole count on the boundary cross — honest about occurrences the
    // DOM cannot address individually.
    paintQCount();
    if (m) {
      setCurrent(m);
      revealMark(m); // #102 — expand caps/clamps BEFORE goTo reads the rect
      // Stepping moves the SELECTION; it only moves the PAGE when it must. Scrolling down
      // a little from a hit at the top of the screen brings earlier matches into view, and
      // stepping back through those used to yank each one up to the same fixed offset —
      // discarding the position the reader chose to read from. A match already on screen
      // is simply highlighted where it is; one off screen is brought in as before — and a
      // record `matRecord` had to jump in (`had` unset) is never "on screen" in that sense: its
      // match lands on the landing line, where the materialize-then-reveal flow this replaced
      // put it (§4.11).
      // …and HOLD it while the page settles (#140 step 4). `revealMark` above expanded a cap to
      // get here, and the engine measures that growth under its own observer a frame later; the
      // anchor it holds the reader by is the RECORD, because this page has no per-row markers
      // for #98's row-level anchor, so a record that grows INSIDE keeps its top exactly where it
      // was and pushes everything below it — the mark included — down. Measured: a step into a
      // capped tool output landed correctly and was 956px past the viewport a moment later, which
      // is precisely the report #94's `holdLanding` was written for. Since #196 stage 4 the
      // engine holds any revealed target where it landed until the reader moves (framework
      // §4.10), so this path is held exactly as `goToId` is.
      // Landed and judged by `band`, read before `matRecord` could jump (#s1027).
      goTo(m, true, !!had, "drop", band);
    } else if (el) {
      goTo(el, true, !!had, "drop", band); // mark-less hit record: land on it, never skip it
    }
    if (m) keyboardDownIfHidden(m, band); // #s996, #s1001: the landing has been written
    // Kept only where the step wrote nothing and the offset is still at that write (#s1087, above).
    if (unheard) vw.keepUnheardWrite(unheard);
    // Settle the pin SYNCHRONOUSLY, position deciding — the async classifiers race:
    // the jump's own materialization changes heights, and the engine's height observers
    // consult only `following`, not intent. If one wins the race against the scroll event,
    // a still-pinned page converges back to the tail over the landing. By deciding here,
    // the observers find the pin already correct and heal nothing. The pin is dropped wherever
    // the step lands (#s762, the engine's `pin: "drop"`): the reader asked for that hit, and a pin
    // kept at the end of a live session let the next turn carry it off the top.
    setFollowing(false);
    // The hit's turn is the bar's while the view stays where the step left it (#s1039), as a filter's
    // landing holds its own (#s1038): taken here, after the landing and the keyboard, where it is
    // final. `goTo` ended any hold, and at the page's end the end rule (#89) named the last turn: in
    // walk30 on an iPhone 17 Pro held sideways as a Home Screen app, a step from the end left turn
    // 39's last sentence at 158..177, 0px from the end, under Turn 40.
    if (m || el) holdLandedTurn(records[hr.rec].id);
    spy();
  }
  // #102: visible prev/next steppers — Shift+Enter always went backward, but
  // nothing said so; the arrows make both directions discoverable and mousable.
  // mousedown is swallowed so the input keeps focus and ⏎ keeps working after a click.
  ["qprev", "qnext"].forEach(function (id) {
    var b = $(id);
    if (!b) return;
    b.addEventListener("mousedown", function (e) { e.preventDefault(); });
    b.addEventListener("click", function () { stepHit(id === "qprev" ? -1 : 1); });
  });
  function showQNav(on) {
    ["qprev", "qnext"].forEach(function (id) {
      var b = $(id);
      if (b) b.classList.toggle("on", !!on);
    });
  }
  // The scope dropdown is the visible face of the `uatow:` prefix, and the BOX is the
  // single source of truth: checking a box rewrites the prefix in the input, typing a
  // prefix by hand checks the boxes — neither can drift from the other. The rebuilt
  // prefix is canonical (`uato` order); a hand-typed permutation is honored as typed.
  var qscope = $("qscope");
  // The per-class hit counts of the CURRENT query, shown beside each dropdown choice
  // (null = no query). Computed in search()'s one pass over the records.
  var classCounts = null;
  function updateScopeCounts() {
    ["u", "a", "t", "o"].forEach(function (k) {
      var el = $("qsn-" + k);
      if (el) el.textContent = classCounts ? String(classCounts[k]) : "";
    });
  }
  function scopeMenu(open) {
    var m = $("qscopemenu");
    if (m) m.classList.toggle("on", !!open);
  }
  function syncQScope() {
    // The box's prefix ticks its boxes (§8, #367).
    var set = shared.splitQuery(q.value, undefined, resolveSearchTools).set
      || { u: false, a: false, t: false, o: false, w: false };
    ["u", "a", "t", "o", "w"].forEach(function (k) {
      var cb = $("qs-" + k);
      if (cb) cb.checked = !!set[k];
    });
    // The trigger is a plain funnel icon: gray = no scope (everything searched),
    // colored = some scope active. The letters live in the box, not the icon.
    if (qscope) qscope.classList.toggle("on", activeLetters(set).length > 0);
  }
  function applyScopeFromMenu() {
    var letters = ["u", "a", "t", "o", "w"].filter(function (k) {
      var cb = $("qs-" + k);
      return cb && cb.checked;
    });
    // Typed tools stay while Tools is ticked; unticking it takes them away (#367).
    var tools = letters.indexOf("o") >= 0 ? shared.splitQuery(q.value).toolSpec : "";
    q.value = shared.writePrefix(q.value, letters, tools);
    search(q.value);
    syncQScope();
  }
  if (qscope) {
    qscope.addEventListener("click", function () {
      scopeMenu(!$("qscopemenu").classList.contains("on"));
    });
    ["u", "a", "t", "o", "w"].forEach(function (k) {
      var cb = $("qs-" + k);
      if (cb) cb.addEventListener("change", applyScopeFromMenu);
    });
  }
  q.addEventListener("input", function () {
    if (!searchIsLive()) { // #104: a large session searches on Enter
      pendingSearch = true;
      $("qcount").textContent = q.value.trim().length ? "⏎ to search" : "";
      showQNav(false);
      return;
    }
    search(q.value); syncQScope();
  });
  q.addEventListener("keydown", function (e) {
    if (e.key === "Enter" && pendingSearch) {
      // A large session searches on Enter (#104): that Enter also MOVES — to the nearest hit
      // below the reader (above, with Shift), wrapping — rather than only counting (#308).
      pendingSearch = false;
      search(q.value); syncQScope();
      if (totalHits) stepHit(e.shiftKey ? -1 : 1);
      e.stopPropagation();
      return;
    }
    if (e.key === "Enter" && totalHits) {
      stepHit(e.shiftKey ? -1 : 1);
    }
    if (e.key === "Escape") q.blur();
    e.stopPropagation();
  });

  // ── keyboard ─────────────────────────────────────────────────────────
  // #45: the KEY TABLE is the shared module's (html/shared/keymap.js — the same bindings and
  // hints as the app shell); the ACTIONS stay this page's own. Escape and the fold-header keys
  // are this page's alone and resolve first; Space is left to the page's native scrolling.
  function stepHead(dir) {
    // Only VISIBLE fold headers — a header inside a collapsed group (or hidden by
    // the tool filter) has `offsetParent === null`, so it's skipped. Move relative
    // to whatever's focused now, so every stroke lands on the next visible one.
    var hs = all(".fold-h").filter(function (x) { return x.offsetParent !== null; });
    var cur = hs.indexOf(document.activeElement);
    var next = cur < 0 ? (dir > 0 ? 0 : hs.length - 1) : cur + dir;
    // #s1456: only what is near the view is mounted. Past the last head of it the engine brings in the next.
    var far = hs[next] ? null : vw.stepBeyond(dir, ".fold-h", 160);
    if (far) { far.focus({ preventScroll: true }); return; }
    if (!hs.length) return;
    var h = hs[Math.max(0, Math.min(hs.length - 1, next))];
    h.focus({ preventScroll: true });
    var r = h.getBoundingClientRect();
    // A head in view stays where it is, but not while a step before this one still moves the view (#s1456).
    if (r.top < 100 || r.bottom > window.innerHeight - 60 || vw.travels()) {
      // Stamped (#s905): `j` and `k` are no keys the browser scrolls with, so the keydown alone is
      // no move of the reader's (`inputMovesView`); the step that moves the view says it is one.
      vw.reveal(h, { top: 160, smooth: true, intent: true });
    }
  }
  // A turn step counts from the turn the turn bar names, as the app shell's does (#s487, the
  // owner's #s503): `[` goes to the turn before it and `]` to the turn after, so from the end `[`
  // goes to N-1 and then N-2, and from inside a turn `[` goes to the turn before rather than back
  // to that turn's own header. It used to go by position (the last turn whose header is above the
  // landing line), and at the end N-1's header can be on screen below that line, so the first `[`
  // went to N-2. The turn a step landed stays the bar's while the view is where the step left it:
  // within the end rule's slack the bar named the LAST turn, and a step that moved nothing (N-1
  // already in view at the end) would have counted from N again. `stepLanded` is that turn's id
  // and its header's top as it landed; the reader's input on the transcript, the jump to the
  // latest, the next step, clearing the filter and every other commanded move (`goTo`, `goToId`,
  // `landOn`: a deep link, the restore) end it, and so does any move of the view, read by the
  // header's place. A commanded move that moves nothing leaves the header where it was, so only
  // ending it there keeps the bar from naming a turn the reader moved away from. A click on a turn
  // itself, in the sidebar or on the bar (`goToTurn`), SETS it to that turn instead: where the end
  // of the session holds the view the click moves nothing, and the end rule would name the last
  // turn again, so the next `[` landed where the reader already was. A filter's landing, set or
  // stepped (`filterNav`), SETS it too, to the turn that holds its hit (#s1038, `holdLandedTurn`):
  // the filtered page often ends just below its last hits, and at the end the end rule named the
  // last turn over a hit in the turn before it. In walk29 on an iPhone 17 Pro held sideways as a
  // Home Screen app, the Bash filter set from the session's end landed turn 39's call at 120..239,
  // 3px from the page's end, and the bar read Turn 40. A search step (`stepHit`) SETS it the same
  // way, to the turn of the record its hit is in (#s1039): walk30 left turn 39's last sentence at
  // the page's end under Turn 40. Such a hold is kept by the hit's own record,
  // which is mounted where the turn's header may not be (a hit deep in a tall turn).
  // Every hold also keeps the id of the turn it named (`turn`), and lapses once the held record's
  // own turn, found by walking back from its index to the nearest turn record, is another
  // (#s1040): the place check stands in for "the landed record has not moved", and record ids are
  // positional (#165). A queued prompt's pickup passes a held block id to the next record, and that
  // record keeps the landed place where it is exactly as tall as the marker taken out, turn records
  // between included: "third" 19 lines over "fourth" and turn 12's 13-line card put turn 12's reply
  // where "fourth" was. The hit, "fourth", is still turn 11's and on screen, so naming 12 serves
  // neither the landing nor the position rule; the hold lapses and `spy`'s own rule decides. The
  // kept turn is only compared, never named: a turn id a pickup never moves, a block id it can.
  var stepLanded = null;
  function landedTurn() {
    var at = stepLanded;
    if (!at) return null;
    var e = document.getElementById(at.id);
    if (!e || e.dataset.idx == null || Math.abs(e.getBoundingClientRect().top - at.top) > 1) return null;
    var ti = idIndex[at.id];
    if (ti == null) return null;
    while (ti >= 0 && records[ti].turn == null) ti--;
    return ti >= 0 && records[ti].id === at.turn ? records[ti] : null;
  }
  // Input on the transcript only, as the app shell's (`readerMoves`): here the WINDOW is the
  // transcript's scroller, so input anywhere it scrolls counts (the stream, its margins, the bar
  // over it), but a wheel over the sidebar, the task panel or an open menu of the top bar scrolls
  // that panel or menu, and a wheel or a touch on the full-size image zooms or pans the image, as
  // ArrowUp and ArrowDown pan it once it is zoomed past its box (#s526): each leaves the reader
  // where the step put them. The full-size view's backdrop and caption are not the image: input
  // there scrolls the transcript under it.
  var SCROLL_KEYS = { ArrowUp: 1, ArrowDown: 1, PageUp: 1, PageDown: 1, Home: 1, End: 1, " ": 1 };
  function onTranscript(t) {
    return !(t instanceof Element && t.closest("#sidebar, #taskpanel, #toolmenu, #agentmenu, #taskmenu, #artifactmenu, .lb-stage"));
  }
  // Does a finger dragging from `t` pan the document, and so need the engine's touch glide (#s955)?
  // Not `onTranscript`: where the side list and the task panel are columns of the page they are no
  // scroll boxes, so a drag on the side list's head, its usage lines or its legend pans the
  // document as one on the transcript does (the review of 214be0be: 8 of 60 slow drags from the
  // usage line hopped without the glide). Only their lists scroll, as do the top bar's menus, each
  // with `overscroll-behavior: contain`, so each takes the pan while it has more to show than its
  // height; one that fits hands it to the document. On a phone the side list is no column but a
  // fixed layer (#s957, export.css) that scrolls as a whole, its turn list inside scrolling not at
  // all: so the test walks out from the finger to the first of these boxes that really scrolls
  // (`overflow-y` auto or scroll, with more to show), which counts the open layer and never the
  // column. The image view's stage takes every touch (`touch-action: none`). Unsure, it glides: a
  // glide the document did not need only makes the tail and the estimates wait for the lift, where
  // a pan without one lets a correction move the page under the finger (#s947).
  var PAN_BOXES = "#turnlist, #sidebar, #taskpanel .tasks, #toolmenu, #agentmenu, #taskmenu, #artifactmenu";
  function pansDocument(t) {
    if (!(t instanceof Element)) return true;
    if (t.closest(".lb-stage")) return false;
    for (var box = t.closest(PAN_BOXES); box; box = box.parentElement && box.parentElement.closest(PAN_BOXES)) {
      var o = getComputedStyle(box).overflowY;
      if ((o === "auto" || o === "scroll") && box.scrollHeight > box.clientHeight) return false;
    }
    return true;
  }
  // As the image view takes them: no ⌘, Ctrl or ⌥ (a modified arrow scrolls the page under it).
  function pansImage(e) {
    return !e.metaKey && !e.ctrlKey && !e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown") &&
      !!document.querySelector('.lightbox .lb-stage[data-pannable="yes"]');
  }
  ["wheel", "touchmove", "keydown"].forEach(function (ev) {
    window.addEventListener(ev, function (e) {
      if (!onTranscript(e.target)) return;
      // Letting go repaints the bar and the side list (#s1039, as the app shell's `letGoOfTheTurn`,
      // #s1041): at the page's end the input moves nothing, so no scroll comes to run `spy`, and
      // the held turn stayed named, so the next `[` counted from it again (#s487's symptom). Once
      // per hold, so later events are a null check; `spy`'s one layout read then is no cost to a
      // gesture, and this page has no finger hold of its own to respect.
      if (ev !== "keydown" || (SCROLL_KEYS[e.key] && !shared.isEditable(e.target) && !pansImage(e))) {
        if (stepLanded) { stepLanded = null; spy(); }
      }
    }, { capture: true, passive: true });
  });
  function stepTurn(dir) {
    var turns = [];
    for (var i = 0; i < records.length; i++) if (records[i].turn != null) turns.push(i);
    if (!turns.length) return;
    spy(); // the bar as the view stands now
    var at = curTurn ? turns.indexOf(idIndex[curTurn.id]) : -1;
    var id = records[turns[Math.max(0, Math.min(turns.length - 1, at + dir))]].id;
    stepLanded = null;
    // Following decided as a jump to the end decides it (#s502): kept only where the step lands at
    // the end, never within the hold slack short of it.
    goToId(id, "acquire");
    holdTurn(id);
  }
  // A click on a turn in the sidebar or on the bar: the jump any click makes, and then the turn is
  // the one the bar names and a step counts from, as a step's own landing is (#s487). A compaction
  // in the sidebar is no turn, so its click only ends the memory (here: `goToId` keeps it for an
  // "acquire" move, which a step's own landing sets again). Following is decided as a step decides
  // it (#s1075, #s502): kept only where the click lands at the end. Within the hold slack short of
  // it the pin let the next turn of a live session take the reader back to the end; a click that
  // lands the last turn at the end is the reader going to the latest turn, and goes on following.
  function goToTurn(id) {
    stepLanded = null;
    goToId(id, "acquire");
    holdTurn(id);
  }
  // The turn `id` opens, now where the move put its header, becomes the bar's (`landedTurn`). A
  // landing the bottom clamped moves nothing, so no scroll event repaints the bar.
  function holdTurn(id) {
    var rec = records[idIndex[id]];
    var e = document.getElementById(id);
    if (!rec || rec.turn == null || !e) return;
    stepLanded = { id: id, top: e.getBoundingClientRect().top, turn: id };
    spy();
  }
  // The turn that holds the record `id` landed, now where the move put that record, becomes the
  // bar's (`landedTurn`, #s1038): the nearest turn record at or above it, kept to be compared with
  // the held record's turn as the bar reads it (#s1040).
  function holdLandedTurn(id) {
    var ti = idIndex[id];
    if (ti == null) return;
    var e = document.getElementById(records[ti].id), tk = ti;
    while (tk >= 0 && records[tk].turn == null) tk--;
    if (!e || tk < 0) return;
    stepLanded = { id: records[ti].id, top: e.getBoundingClientRect().top, turn: records[tk].id };
    spy();
  }
  document.addEventListener("keydown", function (e) {
    if (shared.isEditable(e.target)) return;
    if (e.key === "Escape") {
      toolMenu(false);
      agentMenu(false);
      artifactMenu(false);
      scopeMenu(false);
      taskPanel(false);
      // #s957: the phone's open side list is the top layer; this Escape is spent shutting it.
      if (sideOpen()) { e.preventDefault(); setSideOpen(false); return; }
      if (filter) { setFilter(null); return; }
      if (document.activeElement) document.activeElement.blur();
      return;
    }
    var active = document.activeElement;
    if ((e.key === " " || e.key === "Enter") && active && active.classList.contains("fold-h")) {
      e.preventDefault();
      var f = active.closest(".fold");
      cycleFold(f);
      return;
    }
    var binding = shared.resolveKey(e, "view", e.target);
    if (!binding) return;
    switch (binding.action) {
      // `/`, and ⌘F or Ctrl+F (#s509): the field focused with its query selected, as a browser's
      // find opens. In the field (a text field, above) the same press is the browser's.
      case "search": e.preventDefault(); q.focus(); q.select(); return;
      case "hit-next":
      case "hit-prev":
        if (filter) { e.preventDefault(); filterNav(binding.action === "hit-next" ? 1 : -1); } // #49 next/prev filtered hit
        return;
      case "head-next":
      case "head-prev":
        e.preventDefault(); stepHead(binding.action === "head-next" ? 1 : -1); return;
      case "size-down": setMono(ms - 0.5); return; // §8.3 code-density keys (global)
      case "size-up": setMono(ms + 0.5); return;
      case "wrap": setWrap(!wrap); return;
      case "turn-next":
      case "turn-prev":
        e.preventDefault(); stepTurn(binding.action === "turn-next" ? 1 : -1); return;
      default: return; // page-down / page-up: this page scrolls natively on Space
    }
  });

  // ── scroll spy ───────────────────────────────────────────────────────
  // `cur` is the last turn whose header has scrolled above the sticky line —
  // i.e. the turn you're currently reading. The bar shows it continuously and
  // hands off to the next turn the moment that turn's header crosses the line.
  // (The old `bottom < 90` test only revealed the bar once a card had scrolled
  // fully past, so a turn closely followed by the next never got a sticky head.)
  // Must sit just BELOW where goTo lands a target (GOTO_Y = 120): otherwise a turn you
  // click/navigate to lands below this line and spy keeps the PREVIOUS turn selected
  // (and a second click is a no-op because the scroll doesn't move → spy never re-runs).
  var STICKY_Y = 130;
  // A turn record's viewport top: the REAL rect when materialized (estimates can
  // drift by hundreds of px on unmeasured blocks), record math otherwise (#50).
  function turnTop(i) {
    var e = document.getElementById(records[i].id);
    if (e && e.dataset.idx != null) return e.getBoundingClientRect().top;
    return streamTop() + P()[i] - window.scrollY;
  }
  function spy() {
    // The turn a step landed, while the view is still where it left it (#s487, at stepTurn).
    var cur = landedTurn();
    if (!cur && records.length) {
      for (var i = 0; i < records.length; i++) {
        if (records[i].turn == null) continue;
        if (turnTop(i) <= STICKY_Y) cur = records[i];
        else break;
      }
      // End rule (#89): at the document bottom no further header can ever cross
      // the sticky line, so the LAST turn could otherwise never become active —
      // exactly where a pinned live tail sits. At the bottom, the last turn wins.
      if (atBottom()) {
        for (var j = records.length - 1; j >= 0; j--) {
          if (records[j].turn != null) { cur = records[j]; break; }
        }
      }
    }
    curTurn = cur;
    var bar = $("stickybar");
    bar.classList.toggle("on", !!cur);
    if (cur) $("stickytext").textContent = "Turn " + cur.turn + " — " + cur.label;
    var changed = cur && cur.id !== lastActiveId;
    lastActiveId = cur ? cur.id : null;
    all(".side-item").forEach(function (si) {
      var active = !!cur && si.dataset.t === cur.id;
      si.classList.toggle("active", active);
      // Keep the active turn visible when the list scrolls independently.
      if (active && changed) si.scrollIntoView({ block: "nearest" });
    });
  }
  var lastActiveId = null;
  // The scroll handler is the ENGINE's (#140 step 4). What a scroll MEANS — the reader's input
  // decides following, acquiring the pin needs the true end, keeping it only the old slack, and
  // a scroll with no input behind it is displacement to heal while pinned — was already the
  // shared rule (#107); since the port, so is the handler that asks it, the debt it voids
  // (#138) and the deferred window update it schedules. This page hears the result through
  // `afterScroll` above: the pill, the caught-up count and the scrollspy frame.
  //
  // Measured on the EVENT'S clock, never on the handler's (#156) — a scroll event carries the
  // time it was CREATED, and a long task on the main thread can hold the queue long enough for
  // handler time to call the reader's own scroll displacement and heal away 1400px they had
  // just scrolled. That rule now exists once, in the engine, for both pages.
  // A resize changes the viewport AND every wrapped height under it, so it is the engine's
  // `remeasure` and not a plain window update (#132 step 4, brought to this page by #140 step 4):
  // the remembered heights are re-guessed for the new measure, the window is rebuilt around
  // whatever the reader was on, and a pinned view converges on the tail — which iterates to the
  // fixed point as the re-measured heights keep moving it. That is the monitor's rail opening or
  // closing beside this page, and leaving the heights alone is what made a jump to the end land
  // 693px short of it afterwards. A resize changes nothing but the width and the height, so it is a
  // width-only remeasure (#s513): under the engine's step it scales by the ratio too, and a resize
  // of the height alone keeps every height. Both used to clear them all.
  window.addEventListener("resize", function () { vw.remeasure({ widthOnly: true }); }, { passive: true });
  // #s492: the column's width also changes with no `resize`. Where a scrollbar takes room (Linux,
  // Windows, a Mac set to always show them), the page's own scrollbar appears once the records
  // outgrow the window, or goes when a filter leaves them inside it, and moves the column by its
  // width; wide mode lifts the column's caps (`applyWide`), at load too. Unheard, the engine kept
  // the width it read as the mount was attached, and the next resize scaled every remembered height
  // by a ratio from that column (1.193 where the column's own widths give 1.168, measured). So a
  // change of the mount's own width is heard here, as a width-only remeasure, which scales by the
  // ratio even under the engine's step (a scrollbar beside a column over about 1500px wide), where
  // a plain remeasure would clear every height (#s513). A resize remeasures first (the resize
  // steps run before the observers in a frame), so this finds the width it left, unless that
  // remeasure itself brought the scrollbar in or out, which is a change of its own.
  // #s1364: scaled in the next task, not inside the observer's report. It changes the pads, and so
  // the height of the content, which the browser had just read: the window heard the "ResizeObserver
  // loop" error, which a host page takes for a fault of its own. What the reader sees doesn't wait:
  // the engine's own observer has measured the mounted records in that report, and kept their place.
  if (typeof ResizeObserver !== "undefined") {
    var widthTask = 0;
    var widthMoved = function () {
      var w = vwin.getBoundingClientRect().width;
      return !!w && !!vw.lastWidth && Math.abs(w - vw.lastWidth) >= 1;
    };
    new ResizeObserver(function () {
      if (widthTask || !widthMoved()) return;
      widthTask = setTimeout(function () {
        widthTask = 0;
        if (widthMoved()) vw.remeasure({ widthOnly: true });
      }, 0);
    }).observe(vwin);
  }
  spy();

  // On load, deep-link wins; otherwise jump to the end so the newest messages
  // show first (and live updates then follow the bottom).
  if (location.hash) {
    var hid = location.hash.slice(1);
    // A deep link lands mid-history and stays there, so the offer has to be painted for it —
    // no scroll follows to trigger the handler above. It never takes the follow pin, the true end
    // included (#s1075, as the app shell's `landOnHash`): a link to a record the session ends right
    // after acquired it there, and the next turn of a live session carried the record off the top.
    // A record that isn't here yet is landed on when it comes (`landOnLink`).
    setTimeout(function () { pendingLink = { id: hid, at: performance.now() }; landOnLink(); }, 150);
  } else {
    // A live page OWNS its landing position (the tail) — stop the browser's async
    // scroll restoration from yanking the view to a stale offset seconds later (#89).
    if (pollMs > 0 && "scrollRestoration" in history) history.scrollRestoration = "manual";
    // With a restore pending, stay put: the first apply lands us (#170). Jumping to the
    // tail here first would flash the bottom on every session switch.
    if (!pendingRestore) vw.follow();
  }
})();
