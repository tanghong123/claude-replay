import { parseJumpQuery } from "../../claude-monitor/src/codex-ui/jump-query.js";
import { toastTime } from "../../claude-monitor/src/codex-ui/toast-time.js";
import assert from "node:assert/strict";
import "./quoted_replies.mjs";
import { readFileSync, readdirSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { RecordStore } from "../../claude-monitor/src/codex-ui/record-store.js";
import { cellKind, PROMPT_CLAMP_LINES, PROMPT_MIN_HIDDEN, promptExpanderHtml, promptHiddenLines, rawTurnHtml, renderUnit, rendererStartsClosed, changeBadgeHtml, statePillHtml, groupImageRuns, imageRunHtml, imageThumbHtml, isChangedNotice, promptNoticesHtml } from "../../claude-monitor/src/codex-ui/components.js";
import { attachmentCapability, canReveal, referenceAction, revealQuery, stampQuery } from "../../claude-replay-html/src/html/shared/capabilities.js";
import { costDisplay, reportedCostDisplay } from "../../claude-replay-html/src/html/shared/cost-display.js";
import { fleetGroups } from "../../claude-replay-html/src/html/shared/fleet.js";
import { RUNTIME_ALWAYS, runtimeRows, runtimeText } from "../../claude-replay-html/src/html/shared/runtime.js";
import { snipId } from "../../claude-replay-html/src/html/shared/ids.js";
import { relayHead, relayOf } from "../../claude-replay-html/src/html/shared/inbox.js";
import { recordTextSize, LIVE_SEARCH_LIMIT, recordText, recordTextParts, parsePrefix, scopeLetters, activeLetters, scopeMask, stripTags, countOcc, wholeAt, hitsUnder, directMask, CLASS_BIT } from "../../claude-monitor/src/codex-ui/shared/search.js";
import { fmtTime, fmtDur } from "../../claude-monitor/src/codex-ui/shared/time.js";
import { RESULT_MARK, resultBodyHtml } from "../../claude-replay-html/src/html/shared/parts.js";
import { isInteraction, interactionCard, interactionHtml } from "../../claude-replay-html/src/html/shared/interaction.js";
import { splitQuery, querySpans, zeroCounts, countRecord, countLabel, writePrefix, prefixOf, CLASS_ORDER, MIN_NEEDLE, toolMatches, recordHasTool, toolLetters, resolveTools, RESERVED_TOOLS } from "../../claude-replay-html/src/html/shared/search.js";
import { chainWalk, toolTree } from "../../claude-replay-html/src/html/shared/filter.js";
import { prefixSums, indexAt, rangeForScroll, rangeAround, clampRange, padHeights, heightChanged, HeightGuess, correction, firstVisible, classifyScroll, traceWanted, inputMovesView, pinchAfter, VirtualWindow, elementFrame, documentFrame, wheelKeepsWrites } from "../../claude-replay-html/src/html/shared/virtual-window.js";
import { taskGlyph, taskStatus as cardStatus, taskStamp, taskDates, taskChips, taskRowMeta, taskSections, taskCardHtml, TASK_NO_TITLE, TASK_NO_DETAILS } from "../../claude-replay-html/src/html/shared/task-card.js";
import { displayName, toolHead, stateLabel, nextHeadStep, headStepState, headStepOf } from "../../claude-monitor/src/codex-ui/shared/tool-head.js";
import { DEFAULT_READING, READING_KEY, SIZE_MIN, clampSize, loadReading, parseReading, readingVars } from "../../claude-replay-html/src/html/shared/reading.js";
import { COMMAND_KEY, KEYMAP, bindKeymap, hintFor, inGuest, isEditable, resolveKey } from "../../claude-replay-html/src/html/shared/keymap.js";
import { isMarkdownName, standaloneFacts, standaloneHref } from "../../claude-monitor/src/codex-ui/mdrev-pane.js";
import { DETACHED_OPTIONS, detachedKind, mountDetached } from "../../claude-monitor/src/codex-ui/detached.js";
import { unitMoves, agentRecordTargets, currentTurnIndex, failedCalls, failureTally, peerHue, peerLabelRest, resizedKeys, Projection, recordLink, taskRecordTargets, taskStatus, viewRecord, taskOrder, taskGroups, taskGroupKey, taskCenterTarget, taskDetails, artifactRoster, humanTokens, compactionTick, noticeTick } from "../../claude-monitor/src/codex-ui/view-model.js";
import { Viewport, revealNavigationContext } from "../../claude-monitor/src/codex-ui/viewport.js";
import { PREVIEW_CSP, sandboxDocument } from "../../claude-monitor/src/codex-ui/sandbox.js";
import { families, familyKey, groupSessions, groupVisible, hideAction, ignoreQuery, rowVisible, visibleTree } from "../../claude-replay-html/src/html/shared/session-visibility.js";
import { SCANNING_TEXT, emptyAgentsLine, hiddenTotal, unlistedHides, noteLanguage, scanCountText, watchScan, needsYou, waitBegan, waitSeen, waitsOnPerson, arrangedRows, ARRANGE_SOURCES, CALM_SECS, DATE_GROUPS, arrangeSessions, dateGroup, familyHolds, flatFamilies, isDefaultView, nestSideSessions, paneLookup, rowLookup, sectionView, viewSection } from "../src/codex-ui/session-list.js";
import { BLOCKED_SUMMARY, BUCKETS, FILTER_BUCKETS, FILTER_LABELS, RECENT_SECS, REASONS, REASON_BUCKETS, denoteState, displayState, needsPerson, sessionBucket, sessionFilterBuckets } from "../../claude-replay-html/src/html/shared/state-labels.js";
import { composeBlock, composeCapability, consentQuery, grantOutcome, runRevoke, runSend, sendOutcome, sendQuery } from "../../claude-replay-html/src/html/shared/control-protocol.js";
import { blockMoves, joinMoves, movedTo, moveKept, openFormed } from "../../claude-replay-html/src/html/shared/block-moves.js";
import { createRecordState, moveChoices } from "../../claude-monitor/src/codex-ui/view-state.js";
import { cursorText, freshCursor, parseRecords, pullQuery, recordsQuery, reducePull } from "../../claude-replay-html/src/html/shared/record-stream.js";
import { applyViewChoices, parseViewMemory, serializeViewMemory, viewChoices, viewMemoryKey } from "../../claude-monitor/src/codex-ui/view-memory.js";

const demo = readFileSync(new URL("../../design/agent-monitor-codex-demo.html", import.meta.url), "utf8");
const referenceCss = readFileSync(new URL("../../claude-monitor/src/codex-ui/reference.css", import.meta.url), "utf8");
const referenceShell = readFileSync(new URL("../../claude-monitor/src/codex-ui/reference-shell.html", import.meta.url), "utf8");
const productionCss = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
const viewportSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
// #s551 (design/app-mount.md, stage 2): the app's code is app-mount.js, `mountApp`, and the monitor's
// page mounts it from app.js; a pattern about the app reads both, as it read the one file they were.
const mountSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/app-mount.js", import.meta.url), "utf8");
const hostSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/app.js", import.meta.url), "utf8");
const appSource = `${mountSource}\n${hostSource}`;
// #s429 (design/session-view-component.md, stage 3): the session view's code is session-view.js and
// the app's (the list, the drawer, the chrome) is app.js. A pattern reads the module that holds its
// code; a ban reads both, as it read the one file both were.
const viewSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
// #s430 (design/session-list-component.md, stage 2): the session list's code is session-list-view.js,
// mounted by the app as a host would; its patterns read that module, and the bans read it too.
const listSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-list-view.js", import.meta.url), "utf8");
const shellSource = `${appSource}\n${listSource}\n${viewSource}`;
const previewSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
const componentsText = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
const classicExportSource = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
const extractedCss = `${demo.slice(demo.indexOf("<style>\n") + 8, demo.indexOf("\n</style>", demo.indexOf("<style>\n")))}\n`;
const extractedShell = demo.slice(demo.indexOf("<body>\n") + 7, demo.indexOf('<script src="sample-transcript-data.js"></script>'));
assert.equal(referenceCss, extractedCss, "reference CSS must remain an exact demo extraction");
assert.equal(referenceShell, extractedShell, "reference shell must remain an exact demo extraction");
// #s429 stage 4: the session view builds itself from its own markup, one block of the shell (the
// workspace, the pane's resizer and the artifact pane), and the page the monitor serves is the shell
// with an empty #sessionView in its place. Both are cut from the shell by the extraction script; the
// cut is made again here and must agree byte for byte, and the two together are the whole shell.
const appShell = readFileSync(new URL("../../claude-monitor/src/codex-ui/app-shell.html", import.meta.url), "utf8");
const { SESSION_VIEW_MARKUP } = await import("../src/codex-ui/session-view-markup.js");
const { SESSION_LIST_MARKUP } = await import("../src/codex-ui/session-list-markup.js");
// #s551 stage 2: the page carries an empty wrapper, and `mountApp` draws the app's shell into it from
// its module, which is the shell file exactly.
const { APP_SHELL_MARKUP } = await import("../src/codex-ui/app-shell-markup.js");
assert.equal(APP_SHELL_MARKUP, appShell, "the shell's module is app-shell.html, byte for byte (run scripts/extract-agent-monitor-demo.mjs)");
// #s430 stage 3: the demo's two attention controls (the Needs attention button and the rail's bell),
// which the list removed as it mounted, are cut from the app's shell and kept nowhere. Their markup,
// as the demo has it: the reference rules that style them stay the app's (`APP_CHROME`), so the
// classifier's check below counts the names they draw as the app's.
let droppedAttention = "";
{
  const viewStart = referenceShell.indexOf('  <main class="workspace">');
  const previewStart = referenceShell.indexOf('  <aside class="preview" id="preview"', viewStart);
  const viewEnd = referenceShell.indexOf("\n  </aside>\n", previewStart) + "\n  </aside>\n".length;
  assert.ok(viewStart > 0 && previewStart > viewStart && viewEnd > previewStart, "the shell holds the view's block");
  const placeholder = '  <div class="session-view preview-off" id="sessionView"></div>\n';
  assert.equal(SESSION_VIEW_MARKUP, referenceShell.slice(viewStart, viewEnd), "the view's markup is the shell's block, exactly");
  const withoutView = `${referenceShell.slice(0, viewStart)}${placeholder}${referenceShell.slice(viewEnd)}`;
  // The session list's pieces (#s430 stage 3), cut again here and compared: Collapse all from the
  // head's row, the agent marks' holder from the rail, the tree (its line now an empty #sessionList),
  // and the two attention controls, dropped. Each is in the shell once; the kept three, in that order,
  // are the list's markup, and putting all five back gives the shell.
  const element = (text, from) => {
    const at = text.indexOf(from);
    assert.ok(at > 0 && text.indexOf(from, at + 1) < 0, `the shell holds ${from} once`);
    const tag = /^\s*<([a-z]+)/.exec(from)[1];
    let depth = 0, i = at;
    for (const m of text.slice(at).matchAll(new RegExp(`<(/?)${tag}\\b[^>]*>`, "g"))) { depth += m[1] ? -1 : 1; if (!depth) { i = at + m.index + m[0].length; break; } }
    return { at, end: i };
  };
  const pieces = [
    ['<button class="iconbtn" id="collapseBtn"', "", true],
    ['<div class="sidebar-mini-agents" id="sidebarMiniAgents"', "", true],
    ['    <div class="tree" id="tree"', '    <div class="session-list" id="sessionList"></div>', true],
    ['<button class="sidebar-mini-button attention-mini" id="sidebarMiniAttention"', "", false],
    ['      <button class="navbtn attention-filter" id="attentionBtn"', "", false],
  ];
  let rest = withoutView;
  const kept = [];
  const putBack = [];
  for (const [from, stands, keep] of pieces) {
    const { at, end } = element(rest, from);
    // A whole line goes with its newline.
    const cutEnd = from.startsWith(" ") ? end + 1 : end;
    const piece = rest.slice(at, cutEnd);
    if (keep) kept.push(piece.trim()); else droppedAttention += piece;
    putBack.unshift([stands ? `${stands}\n` : "", at, piece]);
    rest = `${rest.slice(0, at)}${stands ? `${stands}\n` : ""}${rest.slice(cutEnd)}`;
  }
  assert.equal(SESSION_LIST_MARKUP, kept.join("\n"), "the list's markup is Collapse all, the marks' holder and the tree, as the shell has them");
  assert.equal(appShell, rest, "the app shell is the shell with an empty #sessionView and an empty #sessionList, and without the list's pieces or the attention controls");
  let whole = appShell;
  for (const [stands, at, piece] of putBack) whole = `${whole.slice(0, at)}${piece}${whole.slice(at + stands.length)}`;
  assert.equal(whole, withoutView, "the app shell and the list's pieces together are the shell, the view's place aside");
  assert.equal(whole.replace(placeholder, SESSION_VIEW_MARKUP), referenceShell, "and with the view's markup, the whole shell");
  assert.match(SESSION_LIST_MARKUP, /^<button class="iconbtn" id="collapseBtn" title="Collapse all"><\/button>\n<div class="sidebar-mini-agents" id="sidebarMiniAgents"><\/div>\n<div class="tree" id="tree" role="tree"><\/div>$/, "the list's markup, read plainly");
  assert.doesNotMatch(appShell, /attention/, "nothing of the attention controls is served");
  console.log("#s429 view markup cases passed");
  console.log("#s430 list markup cases passed");
}
// #s429 stage 5b, #s430 stage 3: the page loads three stylesheets, all derived from reference.css and
// production.css by the extraction script (scripts/session-view-css.mjs): the app's chrome and the
// page's, then the session list's, every rule of which hangs on #sessionList, then the session view's,
// every rule of which hangs on #sessionView. They are derived again here and must agree byte for byte. The classifier's lists name what the app draws; every class or id the app's
// shell, app.js and session-list.js draw that a selector uses is in one of them, and every name the
// app's lists hold is one the app draws, so a list cannot drift from the app it describes.
{
  const styles = await import("../../scripts/session-view-css.mjs");
  const derived = styles.deriveStylesheets({ reference: referenceCss, production: productionCss });
  const read = name => readFileSync(new URL(`../../claude-monitor/src/codex-ui/${name}`, import.meta.url), "utf8");
  assert.equal(read("session-view.css"), derived.view, "session-view.css is derived from reference.css and production.css (run scripts/extract-agent-monitor-demo.mjs)");
  assert.equal(read("app-shell.css"), derived.app, "app-shell.css is derived from reference.css and production.css (run scripts/extract-agent-monitor-demo.mjs)");
  assert.equal(read("session-list.css"), derived.list, "session-list.css is derived from reference.css and production.css (run scripts/extract-agent-monitor-demo.mjs)");
  // #s431 stage 2: the view's rules under a size query read classes pane-layout.js sets instead, from
  // the view's own box (the owner's ruling, #s461). The module sets exactly the classes the rules
  // read. With `B` (the width the bands read) standing for the window's width and the view's height
  // for the window's height, every rewritten query matches exactly where its classes hold, at each
  // threshold and either side of it, with a coarse and a fine pointer; the query is read here on its
  // own, as a browser would read it, not through the derivation's table. And the view's family is
  // stage 3's `phoneView` (a view under 490px, or a touch view 760px wide or less or 500px tall or
  // less), which is also the old phone query read at `B`.
  {
    const layout = await import("../../claude-monitor/src/codex-ui/pane-layout.js");
    assert.deepEqual([...layout.LAYOUT_CLASSES].sort(), derived.report.layoutClasses, "pane-layout.js sets exactly the classes the view's rules read");
    assert.ok(!/@media[^{]*(?:width|height)/.test(derived.view), "no view rule is left under a size query");
    const matchesQuery = (prelude, s) => prelude.replace(/^@media\s*/, "").split(",").some(query => {
      const features = query.match(/\([^()]*\)/g) || [];
      assert.equal(query.replace(/\([^()]*\)/g, "").replace(/\band\b/g, "").trim(), "", `a plain query: ${query}`);
      return features.every(f => {
        const m = /^\((min|max)-(width|height):(\d+)px\)$/.exec(f.replace(/\s+/g, ""));
        if (m) { const v = m[2] === "width" ? s.width : s.height; return m[1] === "min" ? v >= +m[3] : v <= +m[3]; }
        if (/^\(pointer:coarse\)$/.test(f.replace(/\s+/g, ""))) return s.coarse;
        if (/^\(pointer:fine\)$/.test(f.replace(/\s+/g, ""))) return s.fine;
        throw new Error(`a feature this check does not read: ${f}`);
      });
    });
    const around = axis => [...new Set(derived.report.layoutClasses.filter(n => new RegExp(`-${axis}-\\d+$`).test(n)).flatMap(n => { const v = +/(\d+)$/.exec(n)[1]; return [v - 1, v, v + 1]; }))];
    const widths = around("w").concat([320, 1600]), heights = around("h").concat([900]);
    const samples = widths.flatMap(width => heights.flatMap(height => [true, false].map(coarse => ({ width, height, coarse, fine: !coarse }))));
    assert.ok(derived.report.sizeQueries.length >= 15, `the size queries the view's rules stood under: ${derived.report.sizeQueries.length}`);
    for (const { prelude, alternatives } of derived.report.sizeQueries) for (const s of samples) {
      const byClasses = alternatives.some(classes => classes.every(name => layout.holds(name, s)));
      assert.equal(byClasses, matchesQuery(prelude, s), `${prelude} at ${JSON.stringify(s)}: the classes ${JSON.stringify(alternatives)}`);
    }
    const phoneQuery = "@media(max-width:760px),(pointer:coarse) and (max-height:500px)";
    const capabilities = await import("../../claude-replay-html/src/html/shared/capabilities.js");
    assert.equal(`@media${capabilities.PHONE_QUERY}`.replace(/\s+/g, ""), phoneQuery.replace(/\s+/g, ""), "the old phone query is the shared PHONE_QUERY");
    // Views: either side of the family's edge, of each band less 300, and of each band itself.
    const viewWidths = [...new Set(widths.flatMap(w => [w, w - 300]).concat([459, 460, 461, 489, 490, 491, 759, 760, 761]).filter(w => w > 0))];
    for (const width of viewWidths) for (const height of heights) for (const coarse of [true, false]) {
      const view = { width, height, coarse, fine: !coarse };
      const B = layout.bandWidth(view);
      const phone = layout.phoneView(view);
      assert.equal(phone, width < 490 || (coarse && (width <= 760 || height <= 500)), `the family at ${JSON.stringify(view)}`);
      assert.equal(B, phone ? width : width + 300, `B at ${JSON.stringify(view)}`);
      assert.equal(phone, matchesQuery(phoneQuery, { ...view, width: B }), `the old phone query at B reads the family at ${JSON.stringify(view)}`);
      const on = layout.classesFor(view);
      assert.equal(on.has("pl-phone"), phone, `pl-phone at ${JSON.stringify(view)}`);
      for (const name of layout.LAYOUT_CLASSES) assert.equal(on.has(name), layout.holds(name, { ...view, width: B }), `${name} at ${JSON.stringify(view)}`);
      assert.equal(layout.isWidePhone(view), matchesQuery("@media(pointer:coarse) and (max-height:500px) and (min-width:900px)", { ...view, width: B }), `the wide phone at ${JSON.stringify(view)}`);
    }
    // #s431 stage 3 (design/pane-layout.md, "The owner's order"; #s462). The numbers the order is built
    // from, pinned here as measured on the page (2026-11-13) or ruled by the owner, so a change to one is
    // a change to this line too: M (#s472), the outline's 290px track and its glyphs' 68px column, the
    // 10px margin and the 1px resizer, the rail and the list's least, the touch screen's 760 (#s474,
    // #s475), and the narrowest window, 554px.
    assert.deepEqual(
      { M: layout.M, OUTLINE: layout.OUTLINE, GLYPHS: layout.GLYPHS, EDGE: layout.EDGE, RESIZER: layout.RESIZER, RAIL: layout.RAIL, LIST_MIN: layout.LIST_MIN, TOUCH_PHONE: layout.TOUCH_PHONE, narrowest: layout.narrowest() },
      { M: 480, OUTLINE: 290, GLYPHS: 68, EDGE: 10, RESIZER: 1, RAIL: 64, LIST_MIN: 232, TOUCH_PHONE: 760, narrowest: 554 },
      "the order's numbers",
    );
    // Every window from 320 to 2400px, for every reader's inputs, against the owner's rule restated
    // here on its own. In his order (the session at m, the pane as a column, the glyphs' column, the
    // list, the outline), a part shows where it fits beside the parts above it at their least, and a
    // pane that cannot be a column covers the view, leaving nothing below it room; what is left goes to
    // the list up to the reader's width, then to the session and the pane by the pane's share. On a
    // touch screen the view is the phone reader wherever it is 760px wide or less (#s475), and the list
    // narrows, down to its least, before it makes the view that narrow (#s478).
    const { RAIL, LIST_MIN, viewNeeds } = layout;
    const expected = ({ width, m, paneOpen, outlineWanted, list, collapsed, coarse, short }) => {
      const need = parts => viewNeeds({ m, ...parts });
      if ((coarse && (width <= 760 || short)) || width < RAIL + need({})) return { drawer: true };
      // The list, were it open, beside the view with the pane as given: it opens only where everything
      // above it fits beside it at its least, keeps the reader's width while the view has all it
      // wants, and on a touch screen narrows before it makes the view 760px or less.
      const listed = pane => {
        if (!(width >= LIST_MIN + need({ pane, outline: "glyphs" }))) return { fits: false, width: null, keep: false };
        const outline = outlineWanted && width >= LIST_MIN + need({ pane, outline: "open" });
        const full = Math.min(list, width - need({ pane, outline: outline ? "open" : "glyphs" }));
        const keep = coarse && width - full <= 760 && width - LIST_MIN > 760;
        return { fits: true, width: keep ? width - 761 : full, keep };
      };
      // A pane opened over a touch screen's phone reader covers the reader alone: the list stays.
      const shut = listed(false);
      const overReader = coarse && paneOpen && width - (shut.fits ? shut.width : RAIL) <= 760;
      const l = paneOpen && !overReader ? listed(true) : shut;
      const listShown = l.fits && !collapsed;
      const column = !paneOpen || width >= RAIL + need({ pane: true });
      const glyphs = column && width >= RAIL + need({ pane: paneOpen, outline: "glyphs" });
      const outline = glyphs && outlineWanted && width >= (listShown ? LIST_MIN : RAIL) + need({ pane: paneOpen, outline: "open" });
      return { drawer: false, pane: !paneOpen ? "shut" : column ? "column" : "over", glyphs, listFits: l.fits, listShown, outline, listWidth: l.width, keep: listShown && l.keep };
    };
    // The view at its own width with the pane shut, restated: what a covering pane leaves under it.
    const shutView = (vw, m, outlineWanted) => (vw >= viewNeeds({ m, outline: "open" }) && outlineWanted ? "open" : vw >= viewNeeds({ m, outline: "glyphs" }) ? "glyphs" : "bar");
    const stateOf = (app, view, list) =>
      app.list === "drawer" ? (view.phone ? "drawer phone" : "drawer desktop")
        : `${app.list === "rail" ? "rail" : app.list < list ? "list narrowing" : "list"} ${view.phone ? "phone" : view.pane === "over" ? "over" : `${view.pane} ${view.outline}`}`;
    const touches = [{ coarse: false, short: false }, { coarse: false, short: true }, { coarse: true, short: false }, { coarse: true, short: true }];
    const sequences = new Map();
    for (const m of [layout.M, 560]) for (const paneOpen of [false, true]) for (const outlineWanted of [true, false]) for (const list of [LIST_MIN, 300, 520]) for (const collapsed of [false, true]) for (const touch of touches) {
      const inputs = { m, paneOpen, outlineWanted, list, collapsed, ...touch };
      const seen = [];
      let before = null;
      for (let width = 320; width <= 2400; width++) {
        const at = `${width}px ${JSON.stringify(inputs)}`;
        const want = expected({ width, ...inputs });
        const app = layout.arrangeApp({ width, list, collapsed, ...touch, view: { m, paneOpen, outlineWanted } });
        const height = touch.short ? 400 : 900;
        const phoneAt = vw => vw < m + 10 || (touch.coarse && (vw <= 760 || touch.short));
        const phoneFields = vw => ({ phone: true, pane: paneOpen ? "over" : "shut", outline: "dock", outlineCanOpen: false, session: vw, paneWidth: null });
        let view;
        if (want.drawer) {
          assert.deepEqual(app, { list: "drawer", canOpen: true }, `the phone's list at ${at}`);
          view = layout.arrangeView({ width, height, coarse: touch.coarse, m, paneOpen, outlineWanted });
          assert.equal(view.phone, phoneAt(width), `the view across the window is the phone reader exactly where it cannot hold the session, or on a touch screen 760px wide or less or short, at ${at}`);
          if (view.phone) assert.deepEqual(view, phoneFields(width), `the phone reader's layout at ${at}`);
          before = null;
        } else {
          assert.equal(app.canOpen, want.listFits, `the rail's open control is enabled exactly where the list fits, at ${at}: ${JSON.stringify(app)}`);
          assert.equal(app.list, want.listShown ? want.listWidth : "rail", `the list at ${at}`);
          if (want.listShown) assert.ok(app.list >= LIST_MIN, `the list never under its least, at ${at}`);
          const given = want.listShown ? app.list : RAIL, vw = width - given;
          for (const room of want.listShown ? [0, app.list - LIST_MIN] : [0]) for (const share of [0.5, 0, 0.3, 1]) {
            view = layout.arrangeView({ width: vw, height, coarse: touch.coarse, m, paneOpen, outlineWanted, share, room });
            const here = `${at} room ${room} share ${share}: ${JSON.stringify(view)}`;
            if (phoneAt(vw)) { assert.ok(touch.coarse, `beside the rail or the list the view is the phone reader only on a touch screen, at ${here}`); assert.deepEqual(view, phoneFields(vw), `the phone reader beside the list, at ${here}`); continue; }
            assert.equal(view.phone, false, `the view is the desktop's beside the list, at ${here}`);
            assert.equal(view.pane, want.pane, `the pane at ${here}`);
            if (view.pane === "over") {
              assert.equal(view.outlineCanOpen, false, `no outline control under a covering pane, at ${here}`);
              assert.equal(view.outline, shutView(vw, m, outlineWanted), `under a covering pane the session keeps its layout with the pane shut, at ${here}`);
              assert.equal(view.paneWidth, null, `a covering pane gets no width of its own, at ${here}`);
              continue;
            }
            assert.equal(view.outline, want.outline ? "open" : want.glyphs ? "glyphs" : "bar", `the outline at ${here}`);
            const column = view.pane === "column", used = viewNeeds({ m, pane: column, outline: view.outline });
            assert.equal(view.outlineCanOpen, vw + room >= viewNeeds({ m, pane: column, outline: "open" }), `the outline's control is enabled exactly where it fits, with the room the host gave, at ${here}`);
            const slack = vw - used;
            assert.ok(slack >= 0, `the view holds its parts at their least, at ${here}`);
            if (want.listShown && app.list < list && !want.keep) assert.equal(slack, 0, `the list narrows only once the session and the pane are at m, at ${here}`);
            if (want.keep) assert.equal(vw, 761, `on a touch screen the list narrows just enough to keep the view the desktop's, at ${here}`);
            assert.equal(view.paneWidth, column ? m + Math.round(slack * share) : null, `the pane takes its share of the slack, at ${here}`);
            assert.equal(view.session, m + slack - (column ? Math.round(slack * share) : 0), `the session takes the rest, at ${here}`);
            if (column && share === 0.5) assert.ok(Math.abs(view.session - view.paneWidth) <= 1, `equal until the reader drags, at ${here}`);
          }
          view = layout.arrangeView({ width: vw, height, coarse: touch.coarse, m, paneOpen, outlineWanted });
          // A wider window shows the same as the narrower one or more, in his order, whatever the reader
          // chose (the phone reader beside a touch screen's list aside, which has no columns to rank).
          if (!view.phone) {
            const shown = [view.pane === "column" ? 1 : 0, view.pane !== "over" && view.outline !== "bar" ? 1 : 0, app.list === "rail" ? 0 : 1, view.pane !== "over" && view.outline === "open" ? 1 : 0];
            if (before) {
              const step = shown.findIndex((v, i) => v !== before[i]);
              assert.ok(step < 0 || shown[step] > before[step], `a wider window shows no less of what ranks higher, at ${at}: ${JSON.stringify(before)} then ${JSON.stringify(shown)}`);
            }
            before = shown;
          } else before = null;
        }
        const state = stateOf(app, view, list);
        if (seen.at(-1)?.[1] !== state) seen.push([width, state]);
      }
      sequences.set(JSON.stringify(inputs), seen);
    }
    // His two sequences (#s462, 13:05) at their windows, at the defaults with a mouse, and what a touch
    // screen shows (#s475): the edges are the design's tables, written out.
    const steps = inputs => sequences.get(JSON.stringify({ m: layout.M, paneOpen: false, outlineWanted: true, list: 300, collapsed: false, coarse: false, short: false, ...inputs }));
    assert.deepEqual(steps({}), [[320, "drawer phone"], [490, "drawer desktop"], [554, "rail shut bar"], [622, "rail shut glyphs"], [790, "list narrowing shut glyphs"], [858, "list shut glyphs"], [1012, "list narrowing shut open"], [1080, "list shut open"]], "his sequence with no right pane, a) to d), at its windows");
    assert.deepEqual(steps({ paneOpen: true }), [[320, "drawer phone"], [490, "drawer desktop"], [554, "rail over"], [1035, "rail column bar"], [1103, "rail column glyphs"], [1271, "list narrowing column glyphs"], [1339, "list column glyphs"], [1493, "list narrowing column open"], [1561, "list column open"]], "his sequence with the right pane, a) to e), at its windows");
    assert.deepEqual(steps({ coarse: true }), [[320, "drawer phone"], [761, "rail phone"], [790, "list narrowing phone"], [858, "list phone"], [993, "list narrowing shut glyphs"], [1012, "list narrowing shut open"], [1080, "list shut open"]], "a touch screen: the phone reader up to 760px, beside its list too");
    assert.deepEqual(steps({ coarse: true, outlineWanted: false, list: 520 }), [[320, "drawer phone"], [761, "rail phone"], [790, "list narrowing phone"], [993, "list narrowing shut glyphs"], [1281, "list shut glyphs"]], "a touch reader who folded the outline keeps the desktop's layout wherever the list at 232 allows it (#s478)");
    assert.deepEqual(steps({ coarse: true, paneOpen: true }), [[320, "drawer phone"], [761, "rail phone"], [790, "list narrowing phone"], [858, "list phone"], [993, "rail over"], [1035, "rail column bar"], [1103, "rail column glyphs"], [1271, "list narrowing column glyphs"], [1339, "list column glyphs"], [1493, "list narrowing column open"], [1561, "list column open"]], "a touch screen with the pane open: over the phone reader the pane covers the reader alone and the list stays, and from 993px his sequence");
    // Every reader action at every state: the control that undoes it is there and enabled afterwards,
    // and the view changes between the phone reader and the desktop's layout only where #s475 says it
    // must, the list folded or opened on a touch screen.
    {
      const at = s => {
        const app = layout.arrangeApp({ width: s.width, coarse: s.coarse, short: s.short, list: s.list, collapsed: s.collapsed, view: { outlineWanted: s.wanted, paneOpen: s.pane } });
        const vw = app.list === "drawer" ? s.width : s.width - (app.list === "rail" ? RAIL : app.list);
        const view = layout.arrangeView({ width: vw, height: s.short ? 400 : 900, coarse: s.coarse, outlineWanted: s.wanted, paneOpen: s.pane, room: typeof app.list === "number" ? app.list - LIST_MIN : 0 });
        return { app, view };
      };
      const switched = new Set();
      for (const [coarse, short] of [[false, false], [true, false], [true, true]]) for (const list of [LIST_MIN, 300, 520]) for (const collapsed of [false, true]) for (const wanted of [true, false]) for (const pane of [false, true]) for (let width = 320; width <= 2400; width++) {
        const s = { width, coarse, short, list, collapsed, wanted, pane }, here = JSON.stringify(s);
        const a = at(s), toggle = !a.view.phone && a.view.pane !== "over";
        const acts = [[pane ? "close the pane" : "open the pane", { ...s, pane: !pane }, () => true]];
        if (toggle && a.view.outline === "open") acts.push(["fold the outline", { ...s, wanted: false }, b => !b.view.phone && b.view.pane !== "over" && b.view.outlineCanOpen]);
        if (toggle && a.view.outline !== "open" && a.view.outlineCanOpen) acts.push(["open the outline", { ...s, wanted: true }, b => b.view.outline === "open"]);
        if (typeof a.app.list === "number") acts.push(["fold the list", { ...s, collapsed: true }, b => b.app.list === "rail" && b.app.canOpen]);
        if (a.app.list === "rail" && a.app.canOpen) acts.push(["open the list", { ...s, collapsed: false }, b => typeof b.app.list === "number"]);
        for (const [act, then, undone] of acts) {
          const b = at(then);
          assert.ok(undone(b), `after "${act}" at ${here} the reader can undo it: ${JSON.stringify(b)}`);
          if (a.view.phone !== b.view.phone) {
            assert.ok(coarse && /the list/.test(act), `"${act}" changes the view between the phone reader and the desktop only as the list folds or opens on a touch screen, at ${here}`);
            switched.add(width);
          }
        }
      }
      assert.deepEqual([Math.min(...switched), Math.max(...switched), switched.size], [825, 992, 168], "the list's fold changes a touch view's family in 825-992px windows only: the rail and 761px or more against the list and 760 or less");
    }
    // The edges the sweep's two heights do not reach, and the inputs it never passes out of range.
    for (const coarse of [false, true]) for (const [height, short] of [[499, true], [500, true], [501, false]]) {
      assert.equal(layout.phoneView({ width: 900, height, coarse }), coarse && short, `a 900px view ${height}px tall is the phone reader only on a short touch screen, coarse ${coarse}`);
    }
    for (const room of [NaN, Infinity, -Infinity, -50, "300", null, undefined]) {
      assert.equal(layout.arrangeView({ width: 700, height: 900, room }).outlineCanOpen, false, `a room of ${String(room)} reads as none: a 700px view's outline needs 80 more`);
    }
    assert.equal(layout.arrangeView({ width: 700, height: 900, room: 80 }).outlineCanOpen, true, "a finite room counts");
    assert.equal(layout.arrangeView({ width: 700, height: 900, room: 79 }).outlineCanOpen, false, "a room one short does not");
    for (const [share, toPane] of [[-0.2, 0], [1.5, 49]]) {
      const v = layout.arrangeView({ width: 1020, height: 900, paneOpen: true, outlineWanted: false, share });
      assert.equal(v.paneWidth, 480 + toPane, `a share of ${share} is held to [0, 1]`);
    }
    assert.deepEqual(layout.arrangeApp({ width: 1100 }), { list: 300, canOpen: true }, "the list's default width is 300 and the outline is wanted unless the view says not");
    assert.deepEqual(layout.arrangeView({ width: 800, height: 900 }), layout.arrangeView({ width: 800, height: 900, outlineWanted: true, share: 0.5, room: 0 }), "the view's defaults: the outline wanted, an equal share, no room");
    // The rules the order decides now (the derivation's `arrangedGate`): the pane's mode reads
    // `pl-pane-over` where the 1180px band stood, and the outline's track, overlay and narrower glyphs
    // are the phone reader's alone. So the module sets `pl-pane-over` wherever that band held (and in
    // the phone family, which every band up to 1180 holds), `pl-pane-column` exactly where the pane can
    // be a column beside the session at M, never both, and each arrangement draws one outline class.
    const arrangedKinds = derived.report.arranged.reduce((n, { kind }) => ({ ...n, [kind]: (n[kind] || 0) + 1 }), {});
    assert.ok(arrangedKinds.pane >= 10 && arrangedKinds.outline >= 20, `the rules the order decides: ${JSON.stringify(arrangedKinds)}`);
    for (const { kind, sel } of derived.report.arranged) {
      assert.ok(kind === "pane" ? /pl-pane-over/.test(sel) && !/pl-max-w-1180/.test(sel) : /pl-phone/.test(sel), `${kind}: ${sel}`);
    }
    assert.ok(!/pl-max-w-1180\)? \.(?:preview|resizer)\b/.test(derived.view), "no rule for the pane reads the 1180px band");
    // The outline's width token keeps its desktop value (268px cards, the 290px track the order
    // reckons with) at every width; its narrower values are the phone reader's.
    const tokens = [...derived.view.matchAll(/([^{}]*)\{--navigator:[^}]*\}/g)].map(m => m[1].trim());
    assert.ok(tokens.length >= 3 && tokens.every(sel => !/pl-max-w-/.test(sel) || /pl-phone/.test(sel)), `--navigator narrows on the phone reader alone: ${tokens.join(" | ")}`);
    assert.ok(tokens.includes(":where(#sessionView).session-view"), "and is 268px elsewhere");
    // The pane's drag sets the share of the slack, remembered; the width remembered before is unread.
    assert.match(previewSource, /resizer\.onpointermove = move => this\.actions\.dragPane\?\.\(move\.clientX\);/, "the drag sets the share");
    assert.doesNotMatch(previewSource, /getItem\("am-demo-preview"\)/, "and am-demo-preview stays in storage unread");
    assert.match(viewSource, /share: uiState\.paneShare, room: askRoom\(\)/, "the layout reads the share");
    const readByRules = new Set((derived.view.match(/\bpl-(?:pane|outline)-[\w-]+/g) || []));
    for (const name of readByRules) assert.ok(layout.ARRANGE_CLASSES.includes(name), `the view's rules read ${name}, which the module sets`);
    for (const width of [320, 459, 489, 490, 557, 558, 760, 761, 779, 780, 880, 881, 970, 971, 1100, 1600]) for (const height of [900, 430]) for (const coarse of [false, true]) for (const paneOpen of [false, true]) for (const outlineWanted of [false, true]) {
      const view = { width, height, coarse, fine: !coarse };
      const arrangement = layout.arrangeView({ width, height, coarse, paneOpen, outlineWanted });
      const on = layout.arrangeClasses(view, arrangement);
      const B = layout.bandWidth(view);
      const where = JSON.stringify({ width, height, coarse, paneOpen, outlineWanted });
      assert.equal(on.has("pl-pane-over") !== on.has("pl-pane-column"), true, `one pane mode at ${where}`);
      if (B <= 1180 || arrangement.phone) assert.ok(on.has("pl-pane-over"), `the pane covers the view wherever the 1180px band held, at ${where}`);
      assert.equal(on.has("pl-pane-column"), !arrangement.phone && width >= layout.viewNeeds({ pane: true }), `the pane is a column exactly where the session and the pane keep M, at ${where}`);
      if (paneOpen) assert.equal(arrangement.pane === "column", on.has("pl-pane-column"), `the mode is the open pane's, at ${where}`);
      assert.deepEqual([...on].filter(name => name.startsWith("pl-outline-")), [`pl-outline-${arrangement.outline}`], `one outline class at ${where}`);
    }
  }
  // #s431 stage 3: the app's list by the order (`arrangeApp`, app.js `arrangeList`). The app's rules
  // under the phone's window query read what the order decided: the drawer for the list's parts and
  // the app's grid, the phone reader for the view's parts the app's file styles; the desktop's
  // complement stands where the list is not the drawer, and the demo's rail-off rules at 700px go.
  // The phone reader's rules in the app's file are fewer since #s704, which made the outline's lists
  // the view's alone.
  {
    const kinds = derived.report.appArranged.reduce((n, { kind }) => ({ ...n, [kind]: (n[kind] || 0) + 1 }), {});
    assert.ok(kinds.drawer >= 20 && kinds.phone >= 6 && kinds.listed >= 3 && kinds.dropped >= 4, `the app's rules the order decides: ${JSON.stringify(kinds)}`);
    for (const { kind, sel } of derived.report.appArranged) {
      if (kind === "dropped") continue;
      assert.ok(sel.includes(kind === "drawer" ? ".app-drawer" : kind === "listed" ? ":not(.app-drawer)" : ":root.view-phone"), `${kind}: ${sel}`);
      if (/\.(?:drawer-handle|drawer-scrim|sidebar-mini|side-head|tree-row)(?![\w-])/.test(sel)) assert.equal(kind, "drawer", `the list's parts are the drawer's: ${sel}`);
      if (/\.toast(?![\w-])|#taskPopover/.test(sel)) assert.equal(kind, "phone", `the view's parts are the phone reader's: ${sel}`);
    }
    const widthQueries = [...new Set((derived.app.match(/@media[^{]*/g) || []).filter(q => /width/.test(q)).map(q => q.replace(/\s+/g, "")))];
    assert.deepEqual(widthQueries.filter(q => !styles.APP_KEPT_QUERIES.includes(q)), [], "the app's file keeps a window's width only where the order does not decide (APP_KEPT_QUERIES)");
    assert.doesNotMatch(derived.app, /sidebar-reopen\{display:grid!important|\.sidebar-off \.sidebar-mini\{display:none/, "no window hides the rail");
    assert.throws(() => styles.appGate(".mystery-part", "phone"), /DRAWER_PART or PHONE_VIEW_PART/, "a rule under the phone's query that neither table names stops the build");
    assert.equal(styles.appGate(".drawer-handle", "phone").written, ":where(#app.app-drawer) .drawer-handle", "the drawer's gate weighs nothing");
    assert.equal(styles.appGate("#app>.sidebar", "phone").written, "#app:where(.app-drawer)>.sidebar", "…on the app's element too");
    assert.equal(styles.appGate(".toast", "phone").written, ":where(:root.view-phone) .toast", "and the phone reader's");
    assert.match(appSource, /classList\.toggle\("view-phone", saysPhone\(viewRoot\.element\(\)\)\)/, "which the app copies from the view's own class (#s1245)");
    assert.match(appSource, /^addEventListener\("resize", \(\) => arrangeList\(\)\);$/m, "the app arranges its list as the window changes");
    assert.match(appSource, /^  new ResizeObserver\(\(\) => \{\n    const width = page\.html\(\)\.clientWidth;\n    if \(width === rootWidth\) return;\n    rootWidth = width;\n    arrangeList\(\);\n  \}\)\.observe\(page\.html\(\)\);$/m, "…and as the root's width changes with no resize to say so, as Safari's page zoom does (#s593)");
    assert.match(appSource, /paneLayout: \(name, on\) => \{ app\.classList\.toggle\(name, on\); if \(name === "preview-off"\) arrangeList\(\{ remeasure: false \}\); \},/, "as the pane opens or shuts, before the view decides");
    assert.match(appSource, /onOutline: \(\{ wanted \}\) => \{ viewOutlineWanted = wanted; arrangeList\(\{ remeasure: false \}\); \},/, "and as the reader's outline choice changes");
    assert.match(appSource, /room: \(\) => \(typeof listArranged\?\.list === "number" \? listArranged\.list - LIST_MIN : 0\),/, "the room the app could give is the list's give over 232");
    assert.match(appSource, /if \(open && listArranged && !listArranged\.canOpen\) return;/, "the rail's expand opens nothing where the list cannot fit");
    assert.match(appSource, /const hold = performance\.now\(\) >= listGlideUntil;\n  if \(hold\) app\.classList\.add\("app-holding"\);/, "a decision of the order's never glides, a reader's toggle does");
    assert.match(productionCss, /#app\.app-holding,#app\.app-holding>\.sidebar\{transition:none!important\}/, "…and holds the app's grid and the drawer alone, never the view's own glide");
    assert.doesNotMatch(appSource, /(?<!WIDE_)PHONE_QUERY/, "the app reads no phone query: the order decides the drawer (a wide phone's column keeps its own)");
  }
  // #s430 stage 3: the app's file takes one rewrite, the demo's two rules naming the tree as the
  // sidebar's child, which go on through the list's element at the same weight.
  assert.deepEqual(derived.report.listChild, [".app.sidebar-off .sidebar>:where(.session-list)>.tree", ".sidebar>:where(.session-list)>.tree"], "the demo's two sidebar>tree rules go on through #sessionList, and only they");
  assert.doesNotMatch(productionCss, /\.sidebar>\.(?:tree|arrange-strip)(?![\w-])/, "production.css names no part of the list as the sidebar's child");
  // #s1358: and `.app` there is the app's own element. mdrev's root in the pane is a `.app` too, inside
  // `#app`, and the demo's dark ground for the window outranked mdrev's own on it.
  assert.ok((derived.app.match(/\.app:where\(#app\)/g) || []).length > 20 && !/\.app(?![\w-])(?!:where\(#app\))/.test(derived.app), "the app's file names `.app` as #app alone");
  assert.ok(styles.deriveStylesheets({ reference: '.app{color:red}:root[data-theme="dark"] .app>.sidebar{color:red}', production: "@media(max-width:760px),(pointer:coarse) and (max-height:500px){.app{color:blue}}" }).app.split("\n").filter(l => /\.app/.test(l)).every(l => /\.app:where\(#app\)/.test(l)), "…as it is written, under a page state and where the order decides");
  // #s911: the view's file takes one rewrite, a window unit's first or last child read as the
  // session's first or last unit; the demo's `.turn:first-child` is the one rule it meets today.
  assert.deepEqual(derived.report.unitEdges, [":where(#sessionView) .turn:first-child:where(:not([data-prev-type]))"], "the demo's .turn:first-child reads the session's first unit, and it is the only edge rule on a unit");
  const head = read("page-head.html");
  const links = [...head.matchAll(/<link rel="stylesheet" href="([^"]+)">/g)].map(m => m[1]);
  assert.deepEqual(links, ["monitor-ui/app-shell.css", "monitor-ui/session-list.css", "monitor-ui/session-view.css"], "the page loads the app's stylesheet, then the list's, then the view's, and nothing else of ours");
  // What the app draws: the class and id names in its shell and its scripts (the quoted words of a
  // template's pieces too), and the names its own lookups use. The list's markup is the app's too
  // (#s430 stage 3), and so are the demo's attention controls the served shell no longer carries: their
  // reference rules stay the app's, never the view's.
  const appText = [appShell, SESSION_LIST_MARKUP, droppedAttention, appSource, read("session-list-view.js"), read("session-list.js")].join("\n");
  const drawn = new Set();
  const words = s => `${s.replace(/\$\{[^}]*\}/g, " ")} ${(s.match(/\$\{[^}]*\}/g) || []).flatMap(d => d.match(/"[^"]*"|'[^']*'/g) || []).join(" ")}`.split(/[\s"'`\\]+/).filter(w => /^-?[A-Za-z_][A-Za-z0-9_-]*$/.test(w));
  for (const m of appText.matchAll(/class=\\?["']((?:[^"'\\$]|\$\{[^}]*\}|\\.)*)\\?["']/g)) for (const w of words(m[1])) drawn.add(`.${w}`);
  for (const m of appText.matchAll(/className\s*=\s*(["'`])((?:(?!\1).)*)\1/g)) for (const w of words(m[2])) drawn.add(`.${w}`);
  for (const m of appText.matchAll(/classList\.(?:add|remove|toggle|contains|replace)\(([^)]*)\)/g)) for (const q of m[1].matchAll(/["']([A-Za-z0-9_-]+)["']/g)) drawn.add(`.${q[1]}`);
  for (const m of appText.matchAll(/(?:\bid=\\?["']|\.id\s*=\s*["'])([A-Za-z0-9_-]+)/g)) drawn.add(`#${m[1]}`);
  for (const m of appText.matchAll(/(?:querySelector(?:All)?|closest|matches|\$\$?)\(\s*["'`]([^"'`]+)["'`]/g)) for (const n of m[1].match(/[.#]-?[A-Za-z_][A-Za-z0-9_-]*/g) || []) drawn.add(n);
  const used = new Set();
  const visit = nodes => { for (const node of nodes) { if (node.kind === "group") visit(node.children); else if (node.kind === "rule") for (const n of node.prelude.match(/[.#]-?[A-Za-z_][A-Za-z0-9_-]*/g) || []) used.add(n); } };
  for (const css of [referenceCss, productionCss]) visit(styles.parseCss(styles.stripComments(css)));
  const listed = new Set([...styles.APP_CHROME, ...styles.LIST_CHROME, ...styles.LIST_OUTSIDE, ...styles.APP_STATES, ...styles.SHARED, ...styles.COMMON, ...styles.ROOT_CLASSES, "#app", ".app", "#sessionView"]);
  const unlisted = [...drawn].filter(n => used.has(n) && !listed.has(n)).sort();
  assert.deepEqual(unlisted, [], "every name the app draws that a selector uses is in one of the classifier's lists (scripts/session-view-css.mjs)");
  const stale = [...styles.APP_CHROME, ...styles.LIST_CHROME, ...styles.LIST_OUTSIDE, ...styles.APP_STATES].filter(n => !drawn.has(n) && !new RegExp(`["'\\s.#]${n.slice(1)}(?![\\w-])`).test(appText)).sort();
  assert.deepEqual(stale, [], "every name the app's lists hold is one the app draws");
  // Every selector the view's file writes weighs what its source did (the derivation checks it as it
  // goes); and the shell's own copy of a rule the view shares is in the app's file, which loads first.
  assert.ok(derived.report.kinds["the view's"] > 1500 && derived.report.kinds["the app's"] > 300, `the split read the stylesheets: ${JSON.stringify(derived.report.kinds)}`);
  assert.deepEqual(derived.report.ties, [], "no app rule that reaches into the view weighs the same as a view rule it used to follow on the same element");
  // The reverse: the view's own modules (what session-view.js reaches by its imports, and its markup)
  // draw no name of the app's chrome or its states, which the lists say only the app draws.
  const viewDrawn = new Map();
  const viewRead = new Map();
  /** A call's arguments as written, from just after its `(`: split at its top-level commas, to the
   *  `)` that closes it, past strings, templates (and what their `${…}` hold) and nested brackets. */
  const callArguments = (text, from) => {
    const args = [];
    let depth = 0, start = from, i = from;
    const literal = at => {
      const quote = text[at];
      let k = at + 1;
      while (k < text.length && text[k] !== quote) {
        if (text[k] === "\\") k += 2;
        else if (quote === "`" && text[k] === "$" && text[k + 1] === "{") {
          let inner = 1;
          k += 2;
          while (k < text.length && inner) { if (text[k] === '"' || text[k] === "'" || text[k] === "`") k = literal(k); else { inner += text[k] === "{" ? 1 : text[k] === "}" ? -1 : 0; k += 1; } }
        } else k += 1;
      }
      return k + 1;
    };
    while (i < text.length) {
      const c = text[i];
      if (c === '"' || c === "'" || c === "`") { i = literal(i); continue; }
      if (c === "(" || c === "[" || c === "{") depth += 1;
      else if ((c === ")" || c === "]" || c === "}") && depth-- === 0) break;
      else if (c === "," && depth === 0) { args.push(text.slice(start, i).trim()); start = i + 1; }
      i += 1;
    }
    args.push(text.slice(start, i).trim());
    return args;
  };
  const reach = (file, seen = new Set()) => {
    if (seen.has(file.href)) return seen;
    seen.add(file.href);
    for (const m of readFileSync(file, "utf8").matchAll(/^import [^;]*? from "(\.[^"]+)";/gm)) reach(new URL(m[1], file), seen);
    return seen;
  };
  const appModules = ["app.js", "app-mount.js", "app-shell-markup.js", "state.js", "view-root.js", "backend.js", "icons.js"];
  for (const href of reach(new URL("../src/codex-ui/session-view.js", import.meta.url))) {
    const name = href.slice(href.indexOf("/codex-ui/") + "/codex-ui/".length);
    if (appModules.includes(name)) continue;
    const text = name === "session-view-markup.js" ? SESSION_VIEW_MARKUP : readFileSync(new URL(href), "utf8");
    const names = new Set();
    const classAttr = name === "session-view-markup.js" ? /class="([^"]*)"/g : /class=\\?["']((?:[^"'\\$]|\$\{[^}]*\})*)\\?["']/g;
    for (const m of text.matchAll(classAttr)) for (const w of words(m[1])) names.add(`.${w}`);
    for (const m of text.matchAll(/className\s*=\s*(["'`])((?:(?!\1).)*)\1/g)) for (const w of words(m[2])) names.add(`.${w}`);
    for (const m of text.matchAll(/classList\.(?:add|toggle|replace)\(([^)]*)\)/g)) for (const q of m[1].matchAll(/["']([A-Za-z0-9_-]+)["']/g)) names.add(`.${q[1]}`);
    for (const m of text.matchAll(/(?:\bid=\\?["']|\.id\s*=\s*["'])([A-Za-z0-9_-]+)/g)) names.add(`#${m[1]}`);
    // dialog-card.js builds its elements through `el(tag, classes, text)`, its classes a literal, a
    // ternary or a template: the whole second argument is read. The task card takes its class names
    // from session-view.js's APP_TASK.
    for (const m of text.matchAll(/\bel\(/g)) { const second = callArguments(text, m.index + m[0].length)[1]; if (second) for (const w of words(second)) names.add(`.${w}`); }
    for (const m of text.matchAll(/const APP_TASK = \{([^}]*)\}/g)) for (const q of m[1].matchAll(/"([A-Za-z0-9_-]+)"/g)) names.add(`.${q[1]}`);
    viewDrawn.set(name, names);
    // What the module looks up by class: the app's lookups above, and `classList.contains`.
    const reads = new Set();
    for (const m of text.matchAll(/(?:querySelector(?:All)?|closest|matches|\$\$?)\(\s*["'`]([^"'`]+)["'`]/g)) for (const n of m[1].match(/[.#]-?[A-Za-z_][A-Za-z0-9_-]*/g) || []) reads.add(n);
    for (const m of text.matchAll(/classList\.contains\(\s*["']([A-Za-z0-9_-]+)["']/g)) reads.add(`.${m[1]}`);
    viewRead.set(name, reads);
  }
  assert.ok(viewDrawn.has("components.js") && viewDrawn.get("session-view-markup.js")?.has(".workspace"), "the scan read the view's modules and its markup");
  assert.ok(viewDrawn.get("dialog-card.js")?.has(".dialog-choice") && viewDrawn.get("dialog-card.js")?.has(".dialog-tab") && viewDrawn.get("dialog-card.js")?.has(".dialog-detail") && viewDrawn.get("session-view.js")?.has(".sv-task-card-head"), "the scan read the dialog card's elements (a ternary's and a template's too) and the task card's names");
  assert.ok(viewRead.get("session-view.js")?.has(".sv-session-main"), "the scan read the view's lookups");
  const appOnly = new Set([...styles.APP_CHROME, ...styles.LIST_CHROME, ...styles.LIST_OUTSIDE, ...styles.APP_STATES]);
  const crossing = [...viewDrawn].flatMap(([name, names]) => [...names].filter(n => appOnly.has(n)).map(n => `${name}: ${n}`));
  assert.deepEqual(crossing, [], "the view's modules draw no name of the app's chrome or states (a common word goes in COMMON)");
  // The collaboration app styles these classes in its own page, where the view sits in a pane
  // (#s438), and its rule would reach an element of the view's by class: the view's own are
  // `sv-<name>` (the task card's whole family). ui.rs refuses them in session-view.css.
  const colliding = [".session-main", ".task-card", ".hint", ".crumbs", ".pinned", ".primary"];
  const collides = n => colliding.includes(n) || n.startsWith(".task-card-");
  const collisions = [...viewDrawn].flatMap(([name, names]) => [...names].filter(collides).map(n => `${name}: ${n}`));
  assert.deepEqual(collisions, [], "the view's modules draw no class the collaboration app styles (#s438): name it sv-<name>");
  const collidingReads = [...viewRead].flatMap(([name, names]) => [...names].filter(collides).map(n => `${name}: ${n}`));
  assert.deepEqual(collidingReads, [], "the view's modules look up no class the collaboration app styles (#s438): its own are sv-<name>");
  // The classifier's edges, none of which the sources hold today (the review of stage 5b). A name
  // decides only outside `:not()`, and a common word beside a name of the view's is the view's.
  const only = sel => { const d = styles.classify(sel); return d.app ? (d.view.length ? "both" : "app") : "view"; };
  assert.equal(only(".turn:not(.dim)"), "view", "an app's word inside :not() decides nothing");
  assert.equal(only(".process-row.warn"), "view", "a common word as a second class of a view element is the view's");
  assert.equal(only(".transcript .kbd"), "view", "a common word inside a view element is the view's");
  assert.equal(only(".navbtn .hint"), "app", "a common word inside the app's chrome is the app's");
  assert.equal(only(".dim"), "both", "a common word alone is in both files");
  assert.equal(only('[data-nav-card="tasks"] .outline-card-head'), "view", "an attribute the view's elements carry may lead");
  for (const sel of [".pane-open+.x", ".composing~.dock", "*+.x", "#sessionView+.x", ":is(#sessionView,#app)~.x", "[data-shared-codex] .composer", '[data-paired="true"] .compose-fab', ":not(.sidebar-off) .topbar", ":focus-within .x", ":is(.sidebar,.transcript) .label"]) {
    assert.throws(() => styles.classify(sel), /session-view\.css/, `the build refuses \`${sel}\`, which cannot hang under the view's element as written`);
  }
  // The tie check meets a shorthand with its longhand; a keyframe no animation names stops the build;
  // the view's keyframes take the prefix, in their rule and in every animation naming them.
  const tie = styles.deriveStylesheets({ reference: ".a.b .preview{padding-left:1px}", production: ".app.sidebar-off .preview{padding:0}" });
  assert.deepEqual(tie.report.ties.map(t => t.props), [["padding-left"]], "an app rule reaching in is checked against an earlier view rule, shorthand against longhand");
  assert.throws(() => styles.deriveStylesheets({ reference: ".turn{color:red}@keyframes lost{to{opacity:0}}", production: "" }), /no animation names the keyframes `lost`/);
  // #s911: an edge rule on a unit, at either end and under any ancestor, reads the model's first or
  // last unit at the weight it had; one on what sits inside a unit, one on a unit's `:not(…)`-ed
  // class, and one on an element of no unit's class are left as written.
  const edges = styles.deriveStylesheets({ reference: ".turn:first-child{padding-top:8px}.dark .process-surface:last-child>.x{margin:0}.turn .body>p:first-child{margin:0}.x:not(.turn):first-child{margin:0}.renderer-turn:last-child{margin:0}", production: "" });
  assert.deepEqual(edges.report.unitEdges, [":where(#sessionView) .turn:first-child:where(:not([data-prev-type]))", ":where(#sessionView) .dark .process-surface:last-child:where(:not([data-next-type]))>.x"]);
  assert.match(edges.view, /:where\(#sessionView\) \.turn \.body>p:first-child\{margin:0\}/, "what sits inside a unit keeps its own first child");
  assert.match(edges.view, /:where\(#sessionView\) \.x:not\(\.turn\):first-child\{margin:0\}/, "a compound that only rules a unit's class out is no unit");
  assert.match(edges.view, /:where\(#sessionView\) \.renderer-turn:last-child\{margin:0\}/, "a class that merely ends in turn is no unit");
  const spun = styles.deriveStylesheets({ reference: ".turn{animation:spin 1s linear}.tree-row{animation:spin 2s}@keyframes spin{to{opacity:0}}", production: "" });
  assert.match(spun.view, /:where\(#sessionView\) \.turn\{animation:sv-spin 1s linear\}/);
  assert.match(spun.view, /@keyframes sv-spin\{to\{opacity:0\}\}/);
  assert.match(spun.app, /\.tree-row\{animation:spin 2s\}\n@keyframes spin\{/, "the app's file keeps its own names");
  assert.match(spun.list, /:where\(#sessionList\) \.tree-row\{animation:sl-spin 2s\}/, "the list's file names its keyframes sl-<name>");
  assert.match(spun.list, /@keyframes sl-spin\{to\{opacity:0\}\}/);
  assert.doesNotMatch(spun.list, /\.turn/, "and holds nothing of the view's");
  console.log("#s429 stylesheet cases passed");
  // #s430 stage 3: the list's file. Its body leaves the app's file, unless the page shows it outside
  // the list's element too (the rail's flyout's rows, the empty line); its placed parts and the rules
  // with no name of its own are in both; an app state or the app's chrome stays the app's alone.
  assert.deepEqual(derived.report.list.ties, [], "no app rule that may style an element inside #sessionList weighs the same as a rule of the list's file it used to follow");
  assert.ok(derived.report.list.left.length > 30 && derived.report.list.left.every(sel => /^#sessionList(?![\w-])/.test(sel) || styles.classifyList(sel).kind === "the list's"), `what left the app's file is the list's body alone: ${derived.report.list.left.join(", ")}`);
  assert.deepEqual([...derived.report.keyframes.list].sort(), ["pop", "status-breathe"], "the list's file renames the keyframes its rules run");
  for (const name of styles.LIST_SHOWN_OUTSIDE) assert.ok(styles.LIST_CHROME.includes(name), `${name}, which the page shows outside the list, is a name of the list's body`);
  const listOf = sel => { const d = styles.classifyList(sel); return d.list.length ? (d.keepApp ? "both" : "list") : "app"; };
  assert.equal(listOf(".agent-label:hover"), "list", "the list's body is the list's alone");
  assert.equal(listOf("#sessionList .tree-row.session"), "list", "a rule on #sessionList is the list's alone");
  assert.equal(listOf(".tree-row.session.selected .tree-title"), "both", "a row the flyout draws too is in both files");
  assert.equal(listOf(".session-state.busy"), "both", "a word beside the list's name modifies it");
  assert.equal(listOf(".rail-flyout"), "both", "a part the app places is in both files");
  assert.equal(listOf(".iconbtn"), "both", "a shared name alone is in both files");
  assert.equal(listOf(".turn"), "app", "the view's names are no rule of the list's");
  assert.equal(listOf(".app.sidebar-off .sidebar>:where(.session-list)>.tree"), "app", "an app state stays the app's");
  assert.equal(listOf(".session-list"), "app", "the app placing the list stays the app's");
  assert.deepEqual(styles.classifyList(':root[data-theme="dark"] .sidebar').list, [':where(#sessionList).session-list.session-list[data-theme="dark"]'], "the sidebar's tokens go on the list's element at their weight");
  assert.deepEqual(styles.classifyList(':root[data-theme="dark"] .tree-row').list, [':where(#sessionList).session-list[data-theme="dark"] .tree-row'], "the page's theme moves onto the list's element");
  for (const sel of ["#sessionList+.x", ".session-list~.x", "body[data-shared-codex] .tree-row"]) {
    assert.throws(() => styles.classifyList(sel), /session-list\.css/, `the build refuses \`${sel}\`, which cannot hang under the list's element as written`);
  }
  // What the rail's flyout draws (an agent's rows, through the functions the tree draws them with, in
  // the page's body), held to LIST_SHOWN_OUTSIDE both ways.
  {
    const listView = read("session-list-view.js");
    const fn = name => { const at = listView.indexOf(`function ${name}(`); assert.ok(at >= 0, `the list draws with ${name}`); return listView.slice(at, listView.indexOf("\n}\n", at)); };
    assert.match(fn("railFlyoutBody"), /flatSessionsHtml\(\[agent\][^)]*\) : agentProjectsHtml\(agent\)/, "the flyout draws an agent's rows as the tree draws them");
    const flyoutText = ["railFlyoutBody", "agentProjectsHtml", "flatSessionsHtml", "familyRowsHtml", "sessionTreeRow", "treeAction", "needsCountHtml", "agentGlyph", "machineTag"].map(fn).join("\n");
    const flyoutNames = new Set();
    for (const m of flyoutText.matchAll(/class=\\?["']((?:[^"'\\$]|\$\{[^}]*\})*)\\?["']/g)) for (const w of words(m[1])) flyoutNames.add(`.${w}`);
    const shown = [...flyoutNames].filter(n => styles.LIST_CHROME.includes(n)).sort();
    assert.deepEqual(shown, [...styles.LIST_SHOWN_OUTSIDE].sort(), "LIST_SHOWN_OUTSIDE is exactly the names of the list's body the rail's flyout draws");
  }
  console.log("#s430 stylesheet cases passed");
}
assert.match(productionCss, /\.monitor-empty\[hidden\]\{display:none!important\}/, "a loaded session must not retain the loading placeholder in layout");
assert.match(viewportSource, /USER_INTENT_MS/, "follow state must distinguish user scroll intent");
assert.match(viewportSource, /captureDomAnchor/, "window changes must preserve a real DOM anchor");
assert.match(viewportSource, /recordsChanged\(/, "a records change is the engine's one transaction (#196 stage 5)");
assert.doesNotMatch(viewportSource, /behavior:\s*smooth/, "tail following must converge without cancellable smooth scrolling");
assert.match(productionCss, /markdown-table-scroll>table\{display:table!important;width:100%!important/, "production markdown tables must fill their scroll viewport");
assert.match(productionCss, /\.prompt-attachments\{/, "production-only prompt attachments must have a dedicated layout");
// #171: the prompt attachment card names the reason before the affordance. The verb comes from
// `att_kind` — the field the classic page and the shell's own renderer-note fallback have always
// read — and it is fixed-width beside a name that ellipsizes, so a long filename cannot squeeze
// the reason off the card.
assert.match(componentsText, /class="prompt-file-kind">\$\{escapeText\(kind\)\}/, "the attachment card must render att_kind, not only the capability hint");
assert.match(componentsText, /kind === "image" \? "" :/, "…and suppress it only for images, whose card already IS the medium");
assert.match(productionCss, /\.prompt-file-kind\{flex:none/, "the reason must hold its width while the filename ellipsizes");
assert.match(productionCss, /\.input-request\{/, "native input history must not render as raw JSON");
assert.match(productionCss, /\.turn\.proposed-plan\{/, "semantic proposed plans must have a dedicated surface");
assert.match(productionCss, /\.fence-h\{/, "safe markdown fences must keep their toolbar inside the code surface");
assert.doesNotMatch(productionCss, /image-lightbox/, "the app shell enlarges images in the pane, not a lightbox (#s225)");
assert.match(productionCss, /\.tree-project-more\{/, "projects with many sessions need an inline disclosure control");
assert.match(productionCss, /\.prompt-copy-shell\.collapsed/, "long prompts need a bounded collapsed surface");
assert.match(productionCss, /\.spot-link\{/, "message permalinks need a subtle production treatment");
assert.match(viewSource, /const link = recordLink\(location\.href, id, chosen\);/, "message permalinks must copy a session URL with a stable record hash");
// #s772: the link a record's Copy link copies. The page's own address with the record's hash where
// the host gives none; the host's own where it does; and only an http(s) address is a link, so the
// native app's scheme, a host's null and an answer that is no address copy nothing.
for (const [page, record, chosen, link, why] of [
  ["http://127.0.0.1:2727/?session=abc", "b12", undefined, "http://127.0.0.1:2727/?session=abc#b12", "the page's address with the record's hash"],
  ["https://mini.example.ts.net:2727/?session=abc#b3", "b12", undefined, "https://mini.example.ts.net:2727/?session=abc#b12", "a hash the page had is replaced"],
  ["app://monitor/index.html?session=m%2Fabc", "b12", undefined, null, "the native app's scheme is no link"],
  ["app://monitor/index.html", "b12", "https://book.example.ts.net:2727/?session=abc#b12", "https://book.example.ts.net:2727/?session=abc#b12", "the host's link, as it gave it"],
  ["http://127.0.0.1:2727/", "b12", null, null, "a host's null is none, whatever the page"],
  ["http://127.0.0.1:2727/", "b12", "app://monitor/x", null, "a host's answer on another scheme is none"],
  ["http://127.0.0.1:2727/", "b12", "not an address", null, "and one that is no address"],
]) assert.equal(recordLink(page, record, chosen), link, `recordLink: ${why}`);
assert.match(viewSource, /^recordState\.noLinks = options\.linkFor === undefined && recordLink\(location\.href, ""\) === null;$/m, "#s772: with no host link, a page whose own address is none offers no Copy link");
assert.match(componentsText, /\$\{head\}\$\{view\.id && !state\?\.noLinks \? `<button class="spot-link renderer-spot"/, "#s772: a call's Copy link is drawn only where there is a link");
assert.match(componentsText, /const spot = unit\.view\?\.id && !state\?\.noLinks\n/, "#s772: and a turn's");
assert.match(viewSource, /function landOnHash\(\)/, "record hashes must land through the virtual viewport");
assert.match(viewportSource, /jumpToRecord\(recordIndex, reveal = "record", pin = undefined\)/, "deep links must materialize virtualized records before scrolling");
assert.match(viewportSource, /reveal = "record"/, "navigation must carry an explicit reveal depth");
assert.match(viewportSource, /processExpanded\.add\(process\.key\)/, "turn navigation must reveal the following process list");
assert.match(viewportSource, /folds\.set\(target\.id, false\)/, "task, agent and search navigation must open the target execution block");
assert.match(listSource, /SIDEBAR_SESSION_LIMIT = 5/, "the sidebar must initially bound each project to five sessions");
assert.match(previewSource, /setSession\(sessionId\)/, "preview tabs must be scoped by session");
assert.match(previewSource, /SESSION_CACHE_LIMIT = 6/, "restored preview state must remain session-bounded");
assert.match(previewSource, /SESSION_CACHE_BYTES = 12 \* 1024 \* 1024/, "restored preview payloads must have a memory budget");
// #s139: a prompt collapses by its MEASURED lines, and only when that hides PROMPT_MIN_HIDDEN or more.
assert.equal(promptHiddenLines(3), 0, "a short prompt never collapses");
assert.equal(promptHiddenLines(PROMPT_CLAMP_LINES + 1), 0, "a prompt one line over the clamp is shown whole");
assert.equal(promptHiddenLines(PROMPT_CLAMP_LINES + PROMPT_MIN_HIDDEN - 0.6), 0, "…and so is one that would hide fewer than the minimum");
assert.equal(promptHiddenLines(PROMPT_CLAMP_LINES + PROMPT_MIN_HIDDEN), PROMPT_MIN_HIDDEN);
assert.equal(promptHiddenLines(30), 30 - PROMPT_CLAMP_LINES);
assert.ok(PROMPT_MIN_HIDDEN >= 3, "a collapse buys several lines, not one");
assert.match(promptExpanderHtml("user:1", false, 9), /aria-expanded="false"><span>Show 9 more lines<\/span><svg class="icon"/, "the collapsed expander names what a click shows");
assert.match(promptExpanderHtml("user:1", true, 9), /aria-expanded="true"><span>Show fewer<\/span>/);
assert.doesNotMatch(productionCss, /\.prompt-expand\{[^}]*var\(--mono\)/, "#s140: the expander is set in the bubble's face, not monospace");
assert.equal(rendererStartsClosed({ renderer: "bash", running: false, interaction: null }), true);
assert.equal(rendererStartsClosed({ renderer: "read", running: true, interaction: null }), false);
assert.equal(rendererStartsClosed({ renderer: "tool", running: false, interaction: { kind: "request_user_input" } }), false);
assert.equal(rendererStartsClosed({ renderer: "queue", running: false, interaction: null }), false);
const embeddedImage = attachmentCapability({ att_kind: "image", att_name: "shot.png", att_datauri: "data:image/png;base64," });
assert.equal(embeddedImage.action, "image");
assert.match(embeddedImage.hint, /saved with the session/);
assert.match(attachmentCapability({ att_kind: "image", att_name: "shot.png", att_path: "/tmp/shot.png", att_fsig: "file-signed" }).hint, /temporary file/);
assert.equal(attachmentCapability({ att_name: "notes.md", att_path: "/tmp/notes.md", att_fsig: "file-signed" }).action, "preview");
assert.equal(attachmentCapability({ att_name: "sample.tgz", att_path: "/tmp/sample.tgz", att_fsig: "file-signed" }).action, "download");
{
  // #275: whether a PATH is an image is what `/file` serves (serve.rs raster_type — a Rust test
  // holds the two lists together); embedded bytes are drawn as they are.
  const served = name => attachmentCapability({ att_name: name, att_path: `/tmp/${name}`, att_fsig: "file-signed" }).action;
  assert.equal(served("diagram.svg"), "preview", "a path .svg is its source, as text — never an image from this origin");
  assert.equal(served("scan.bmp"), "image", "a path .bmp is served as an image");
  assert.equal(served("photo.avif"), "image", "…and so is .avif");
  assert.equal(attachmentCapability({ att_kind: "image", att_name: "diagram.svg", att_path: "/tmp/diagram.svg", att_fsig: "file-signed" }).action, "preview", "the kind does not make a path an image the server will not serve as one");
  assert.equal(attachmentCapability({ att_name: "diagram.svg", att_datauri: "data:image/svg+xml;base64," }).action, "image", "EMBEDDED svg bytes are drawn — a data URI in an <img> runs no script");
  console.log("#275 path image cases passed");
}
{
  // Reveal (parity #2): a reveal stamp alone yields the file-manager action — never anything
  // that would call /file — and no stamp at all still degrades to copying the path.
  const revealOnly = attachmentCapability({ att_name: "notes.md", att_path: "/tmp/notes.md", att_sig: "reveal-only" });
  assert.equal(revealOnly.action, "reveal", "a reveal signature must never authorize /file");
  assert.equal(attachmentCapability({ att_kind: "image", att_name: "shot.png", att_path: "/tmp/shot.png", att_sig: "reveal-only" }).action, "reveal", "…for images too");
  assert.ok(!["preview", "download", "image"].includes(revealOnly.action));
  assert.equal(attachmentCapability({ att_name: "notes.md", att_path: "/tmp/notes.md", att_fsig: "file-signed", att_sig: "reveal-signed" }).action, "preview", "with both stamps the readable action stays primary");
  assert.equal(referenceAction({ fileSig: "f", revealSig: "r" }), "preview");
  assert.equal(referenceAction({ fileSig: "", revealSig: "r" }), "reveal");
  assert.equal(referenceAction({}), "copy");
  // #272: every file view offers the file manager where the server offered its stamp — the REVEAL
  // stamp, never the file stamp standing in for it (a different capability, which `/__reveal`
  // refuses), and never without a path.
  assert.equal(canReveal({ path: "/w/a.png", sig: "r" }), true);
  assert.equal(canReveal({ path: "/w/a.png", sig: "r", fsig: "f" }), true);
  assert.equal(canReveal({ path: "/w/a.png", fsig: "f" }), false, "a file stamp is not a reveal stamp");
  assert.equal(canReveal({ sig: "r" }), false, "nothing to reveal without a path");
  assert.equal(canReveal({}), false);
  assert.equal(canReveal(), false);
  assert.equal(revealQuery({ path: "/w/my repo/a.rs", sig: "s+1" }), "/__reveal?path=%2Fw%2Fmy%20repo%2Fa.rs&sig=s%2B1", "the path and stamp travel verbatim, encoded once");
}
assert.equal(attachmentCapability({ att_name: "sample.tgz", att_path: "/tmp/sample.tgz" }).action, "copy");

// Cost is four states, not a nullable number: no usage, complete estimate, mixed lower bound,
// and wholly unpriced. Both monitor shells consume this one formatter.
assert.deepEqual(costDisplay({}), { kind: "none", known: null, label: null });
assert.deepEqual(costDisplay({ cost: 12 }), { kind: "priced", known: 12, label: "~$12.00" });
assert.deepEqual(costDisplay({ cost: 12, costPartial: true }), { kind: "partial", known: 12, label: "≥$12.00" });
assert.deepEqual(costDisplay({ costPartial: true }), { kind: "unpriced", known: null, label: "unpriced" });
assert.equal(costDisplay({ cost: 1234, costPartial: true }, true).label, "≥$1.2k");
assert.match(viewSource, /row && row\.costOwn != null \? Number\(row\.costOwn\) : null/, "the app footer must read the authoritative root cost instead of deriving one by subtraction");
assert.doesNotMatch(shellSource, /const own = display\.known - subs/, "the app footer must not manufacture an own zero from total minus children");
assert.match(viewSource, /const usageCostLabel = usage => usage && \(usage\.cost \|\| \(usage\.cost_partial \? "unpriced" : null\)\)/, "direct transcript usage must distinguish wholly unpriced from no usage");
assert.match(viewSource, /\["est\. cost", usageCostLabel\(usage\) \|\| "—"\]/, "the Usage panel must show this transcript's cost, not its family roll-up");
assert.match(viewSource, /setText\(footerCost, display\.label \|\| ownCost \|\| "—"\)/, "a direct sub-agent footer must fall back to its own four-state usage cost");
assert.match(classicExportSource, /var usageCost = u\.cost \|\| \(u\.cost_partial \? "unpriced" : null\)/, "the classic transcript Usage panel must distinguish wholly unpriced from no usage");
assert.match(classicExportSource, /if \(usageCost\) row\("est\. cost", usageCost, "total"\)/, "the classic transcript Usage row must render the four-state cost label");

for (const moduleName of ["app-mount.js", "session-list-view.js", "session-view.js", "control-store.js", "preview.js"]) {
  const module = readFileSync(new URL(`../../claude-monitor/src/codex-ui/${moduleName}`, import.meta.url), "utf8");
  for (const [, id] of module.matchAll(/byId\("([^"]+)"\)/g)) {
    // The page as it is drawn: the app's shell, the view's markup inside #sessionView (stage 4), and
    // the list's inside #sessionList and where the app places its parts (#s430 stage 3).
    assert.match(`${appShell}${SESSION_VIEW_MARKUP}${SESSION_LIST_MARKUP}`, new RegExp(`id=["']${id}["']`), `${moduleName} requires missing shell #${id}`);
  }
}
// What the list builds from its template is in the template.
for (const [, id] of listSource.matchAll(/\bbuilt\("([^"]+)"\)/g)) assert.match(SESSION_LIST_MARKUP, new RegExp(`id="${id}"`), `session-list-view.js builds #${id}, which its markup must hold`);

const updates = [];
const store = new RecordStore({ update: update => updates.push(update) });
store.apply({ epoch: 1, committed_from: 0, committed: [
  { t: "block", kind: "user", id: "u1", turn: 1, label: "First", body: [{ p: "md", h: "<p>First</p>" }] },
  { t: "block", kind: "assistant", id: "c1", phase: "commentary", body: [{ p: "md", h: "<p>Working</p>" }] }
], provisional_gen: 1, provisional_from: 0, provisional: [], meta: { tasks: [], children: [] } });
assert.deepEqual(store.records.map(record => record.id), ["u1", "c1"]);

store.apply({ epoch: 1, committed_from: 2, committed: [], provisional_gen: 2, provisional_from: 0, provisional: [
  { t: "block", kind: "bash", id: "b1", head: { name: "Bash" }, body: [{ p: "pre", x: "ok" }] },
  { t: "block", kind: "assistant", id: "f1", phase: "final", body: [{ p: "md", h: "<p>Done</p>" }] }
], meta: null });
assert.deepEqual(store.records.map(record => record.id), ["u1", "c1", "b1", "f1"]);

store.apply({ epoch: 1, committed_from: 2, committed: [], provisional_gen: 3, provisional_from: 0, provisional: [
  { t: "block", kind: "think", id: "t2", body: [{ p: "think", h: "<p>Retry</p>" }] }
], meta: null });
assert.deepEqual(store.records.map(record => record.id), ["u1", "c1", "t2"], "generation rewrite truncates the stale provisional tail");

store.apply({ epoch: 2, committed_from: 0, committed: [
  { t: "block", kind: "user", id: "u2", turn: 1, body: [{ p: "md", h: "<p>New epoch</p>" }] }
], provisional_gen: 0, provisional_from: 0, provisional: [], meta: null });
assert.deepEqual(store.records.map(record => record.id), ["u2"], "epoch reset drops the previous stream");
store.recover();
assert.deepEqual(store.records, [], "409 recovery drops records tied to the stale epoch");
assert.deepEqual(store.cursor, { epoch: 0, committed: 0, gen: 0, index: 0 });

// #s562: a pull in flight when the store starts over (`recover`, after a head read or the turn index
// met a 409) answers the cursor it was sent with. Applied to the fresh cursor it was a resync whose
// open turn went on from `provisional_from` 1, so the truncate LENGTHENED the emptied array and left
// a hole, which threw at `record.head` in the view (Hong, in the app). It is dropped, the next pull
// asks again, and a truncate that would lengthen the store past a tail-first head starts it over.
{
  const realFetch = globalThis.fetch;
  const goesOn = () => ({ epoch: 4, committed_from: 1, committed_ext: null, committed: [], provisional_gen: 1, provisional_from: 1, provisional: [{ kind: "bash", id: "r3", head: { name: "Bash" }, body: [] }], meta: null });
  let racingResets = 0;
  const racing = new RecordStore({ update: () => {}, reset: () => racingResets++ });
  racing.session = "s";
  racing.apply({ epoch: 4, committed_from: 0, committed: [{ kind: "user", id: "r1", turn: 1, body: [] }], provisional_gen: 1, provisional_from: 0, provisional: [{ kind: "assistant", id: "r2", phase: "commentary", body: [] }], meta: null });
  let release;
  const gate = new Promise(resolve => { release = resolve; });
  try {
    globalThis.fetch = async () => { await gate; return new Response(JSON.stringify(goesOn()), { status: 200 }); };
    const pulling = racing.poll(racing.generation);
    racing.recover();
    release();
    await pulling;
    racing.stop();
    assert.equal(racing.records.length, 0, "a reply to the cursor the store held before it started over is dropped, holes and all");
    assert.deepEqual(racing.cursor, { epoch: 0, committed: 0, gen: 0, index: 0 }, "…and the next pull asks from the fresh cursor");
    assert.equal(racingResets, 1, "…dropped before it is applied: only the start over itself reset the view (applied, the guard below would start over again)");
  } finally { globalThis.fetch = realFetch; }
  let resets = 0;
  const holed = new RecordStore({ update: () => {}, reset: () => resets++ });
  assert.equal(holed.apply(goesOn()), false, "apply says it started over");
  assert.equal(resets, 1, "a truncate that would lengthen the store (no head to fill it) starts the session over");
  assert.equal(holed.records.length, 0, "…and leaves no empty slot");
}

// #314 (design/tail-first-open.md): a tail-first open. The shared plan leaves the head the pull
// skipped as empty slots; the store fills them with the one PENDING placeholder before anyone
// hears of the records, the projection folds them into ONE pending unit (taking the tail's leading
// records up to its first user turn), and the head, read behind the tail, replaces them IN PLACE
// and is reported as a prepend. A head that does not fit starts the session over.
{
  const { PENDING } = await import("../../claude-monitor/src/codex-ui/record-store.js");
  const tail = () => ({ epoch: 3, committed_from: 3, committed: [
    { kind: "bash", id: "b3", head: { name: "Bash" }, body: [] },
    { kind: "user", id: "u4", turn: 5, label: "Fifth", body: [] },
    { kind: "assistant", id: "a5", phase: "final", body: [] }
  ], provisional_gen: 0, provisional_from: 0, provisional: [], meta: { tasks: [], children: [] } });
  const seen = [];
  const tailStore = new RecordStore({ update: update => seen.push(update) }, { tailBudget: 1024 });
  tailStore.apply(tail(), 3);
  assert.equal(tailStore.records.length, 6, "the head's slots count");
  assert.ok(tailStore.records.slice(0, 3).every(record => record === PENDING), "…and hold the placeholder, never holes");
  assert.deepEqual(tailStore.records.slice(3).map(record => record.id), ["b3", "u4", "a5"]);
  assert.equal(seen.at(-1).changedFrom, 0);

  const pendingProjection = new Projection();
  pendingProjection.rebuild(tailStore.records, 0);
  assert.equal(pendingProjection.units[0].type, "pending", "one unit stands for the head");
  assert.deepEqual([pendingProjection.units[0].from, pendingProjection.units[0].to], [0, 3], "…taking the tail's leading records up to its first user turn");
  assert.equal(pendingProjection.units[1].type, "user");
  assert.equal(pendingProjection.units[1].turn, 5, "the first real unit is a turn, with its own number");
  const noTurn = new Projection();
  noTurn.rebuild([PENDING, PENDING, { kind: "bash", id: "x", head: { name: "Bash" }, body: [] }], 0);
  assert.deepEqual([noTurn.units[0].from, noTurn.units[0].to], [0, 1], "a tail with no user turn keeps its records to read");
  assert.equal(noTurn.units[1].type, "process");

  const realFetch = globalThis.fetch;
  // The server answers a `/records` range with exactly those bytes of the log.
  const logOf = records => new TextEncoder().encode(records.map(record => JSON.stringify(record)).join("\n") + "\n");
  const ranged = log => async url => { const q = new URL(url, "http://x").searchParams; const from = Number(q.get("from")); return new Response(log.slice(from, from + Number(q.get("len"))), { status: 200 }); };
  const head = [{ kind: "user", id: "u1", turn: 1, body: [] }, { kind: "assistant", id: "a1", phase: "final", body: [] }, { kind: "user", id: "u2", turn: 2, body: [] }];
  try {
    globalThis.fetch = ranged(logOf(head));
    tailStore.session = "s";
    const pending = { count: 3, len: logOf(head).length, epoch: 3 };
    tailStore.head = pending;
    await tailStore.loadHead(tailStore.generation, pending);
    assert.deepEqual(tailStore.records.map(record => record.id), ["u1", "a1", "u2", "b3", "u4", "a5"], "the head replaces its placeholders in place");
    assert.equal(seen.at(-1).prepended, 3, "…and is reported as a prepend");
    assert.equal(tailStore.head, null);

    let resets = 0;
    const misfit = new RecordStore({ update: () => {}, reset: () => resets++ }, { tailBudget: 1024 });
    misfit.apply(tail(), 3);
    misfit.session = "s";
    const owed = { count: 3, len: logOf(head.slice(0, 1)).length, epoch: 3 };
    misfit.head = owed;
    globalThis.fetch = ranged(logOf(head.slice(0, 1)));
    await misfit.loadHead(misfit.generation, owed);
    assert.equal(resets, 1, "a head whose count is not the one the pull named starts the session over");
    assert.deepEqual(misfit.records, [], "…and is never spliced in");

    // #s280: a pull that rewrites what the head still owes under the SAME epoch (a client ahead of a
    // log that was cut is sent it from 0, pull.rs) drops the head in flight, which then never writes
    // over the records the pull brought; the placeholders it replaced are the head landing.
    const cutSeen = [];
    const cutStore = new RecordStore({ update: update => cutSeen.push(update) }, { tailBudget: 1024 });
    cutStore.apply(tail(), 3);
    cutStore.session = "s";
    const inFlight = { count: 3, len: logOf(head).length, epoch: 3 };
    cutStore.head = inFlight;
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    globalThis.fetch = async url => { await gate; return ranged(logOf(head))(url); };
    const reading = cutStore.loadHead(cutStore.generation, inFlight);
    const fresh = [{ kind: "user", id: "n1", turn: 1, body: [] }, { kind: "assistant", id: "n2", phase: "final", body: [] }, { kind: "user", id: "n3", turn: 2, body: [] }, ...tail().committed];
    cutStore.apply({ epoch: 3, committed_from: 0, committed: fresh, provisional_gen: 0, provisional_from: 0, provisional: [], meta: null });
    assert.equal(cutStore.head, null, "a same-epoch rewrite below the head boundary drops the head in flight");
    assert.equal(cutStore.index, null, "…and its turn index");
    assert.equal(cutSeen.at(-1).prepended, 3, "…and the placeholders it replaced are reported as the head landing");
    release();
    await reading;
    assert.deepEqual(cutStore.records.map(record => record.id), fresh.map(record => record.id), "the late head never writes over the records the pull brought");
    assert.equal(cutSeen.at(-1).prepended, 3, "…nor reports a landing of its own");

    let cutResets = 0;
    const partial = new RecordStore({ update: () => {}, reset: () => cutResets++ }, { tailBudget: 1024 });
    partial.apply(tail(), 3);
    partial.head = { count: 3, len: logOf(head).length, epoch: 3 };
    partial.apply({ epoch: 3, committed_from: 1, committed: fresh.slice(1), provisional_gen: 0, provisional_from: 0, provisional: [], meta: null });
    assert.equal(cutResets, 1, "a cut that leaves a placeholder with no head to fill it starts the session over");
    assert.deepEqual(partial.records, [], "…rather than waiting on it for ever");
  } finally {
    globalThis.fetch = realFetch;
  }
  console.log("#314 tail-first open cases passed");
}

// #s274: the head comes in ranges of at most HEAD_PIECE_BYTES, which the server answers in WHOLE
// records (an end inside one carried on to its end, a start inside one refused: secret masking reads
// whole records). A read that drops keeps the records it finished, and the next range starts at the
// first record it did not, so the progress only climbs. A 409, or a head that will not parse, starts
// the session over.
{
  const { HEAD_PIECE_BYTES } = await import("../../claude-monitor/src/codex-ui/record-store.js");
  const realFetch = globalThis.fetch;
  // ~2.4 MB of records in a three-byte character, so a cut anywhere may fall inside one.
  const big = Array.from({ length: 24 }, (_, i) => ({ kind: i % 2 ? "assistant" : "user", id: `h${i}`, turn: i, body: [{ p: "md", h: "中".repeat(33_000) }] }));
  const bytes = new TextEncoder().encode(big.map(record => JSON.stringify(record)).join("\n") + "\n");
  assert.ok(bytes.length > 2 * HEAD_PIECE_BYTES, "the fixture spans three ranges");
  const tailReply = () => ({ epoch: 7, committed_from: 24, committed: [{ kind: "user", id: "t24", turn: 25, body: [] }], provisional_gen: 0, provisional_from: 0, provisional: [], meta: { tasks: [], children: [] } });
  // The server's range read: whole records, or 400 for a start inside one.
  const served = [];
  const serve = (url, cutAfter = Infinity) => {
    const q = new URL(url, "http://x").searchParams, from = Number(q.get("from"));
    let end = Math.min(bytes.length, from + Number(q.get("len")));
    served.push(from);
    if (from > 0 && bytes[from - 1] !== 10) return new Response("from is not where a record starts", { status: 400 });
    while (end < bytes.length && bytes[end - 1] !== 10) end++;
    const body = bytes.slice(from, end);
    let at = 0;
    // Pull-based, so the bytes before a drop really arrive before the error (#s274's review).
    return new Response(new ReadableStream({ pull(c) {
      if (at >= Math.min(body.length, cutAfter)) { if (cutAfter < body.length) c.error(new TypeError("network connection was lost")); else c.close(); return; }
      const next = Math.min(body.length, cutAfter, at + 65_536); c.enqueue(body.slice(at, next)); at = next;
    } }), { status: 200 });
  };
  const landed = store => new Promise(resolve => { const update = store.handlers.update; store.handlers.update = u => { update?.(u); if (u.prepended) resolve(u); }; });
  try {
    const progress = [], failures = [];
    let dropped = false;
    const store = new RecordStore({ update: () => {}, headProgress: got => progress.push(got), headFailed: (e, n) => failures.push(n) }, { tailBudget: 1024 });
    store.session = "s";
    store.apply(tailReply(), 24);
    const head = { count: 24, len: bytes.length, epoch: 7 };
    store.head = head;
    // The second range drops 300 KB in, inside a record.
    globalThis.fetch = async url => {
      const from = Number(new URL(url, "http://x").searchParams.get("from"));
      if (!dropped && from > 0) { dropped = true; return serve(url, 300_000); }
      return serve(url);
    };
    const done = landed(store);
    await store.loadHead(store.generation, head);
    await done;
    assert.deepEqual(store.records.slice(0, 24).map(record => record.id), big.map(record => record.id), "the head lands whole, in place");
    assert.equal(store.records[5].body[0].h, "中".repeat(33_000), "…its characters intact");
    assert.deepEqual(failures, [1], "one read dropped, once");
    assert.ok(served.every(from => from === 0 || bytes[from - 1] === 10), `every range started where a record starts: ${served}`);
    const second = served[1], resumed = served[2];
    assert.ok(resumed > second && resumed <= second + 300_000, `after the drop the read went on from the first record it had not finished (${second} -> ${resumed}), never from the start`);
    assert.equal(served.filter(from => from === 0).length, 1, "the head's start was asked for once");
    const backwards = progress.findIndex((got, i) => i && got < progress[i - 1]);
    assert.equal(backwards, -1, `the progress never steps back (${progress[backwards - 1]} -> ${progress[backwards]})`);
    assert.equal(progress.at(-1), bytes.length, "…and ends at the whole head");

    // A 409 starts the session over: the log left that epoch (and the epoch number of a rebuilt
    // log can be the same as before, so a 409 is never taken as "carry on").
    let resets = 0;
    const stale = new RecordStore({ update: () => {}, reset: () => resets++ }, { tailBudget: 1024 });
    stale.session = "s"; stale.apply(tailReply(), 24);
    const gone = { count: 24, len: bytes.length, epoch: 7 };
    stale.head = gone;
    globalThis.fetch = async () => new Response("stale epoch", { status: 409 });
    await stale.loadHead(stale.generation, gone);
    assert.equal(resets, 1, "a 409 starts the session over");
    assert.deepEqual(stale.records, []);

    // A head that will not parse is not this head: it starts over, never retries the same bytes.
    const broken = new RecordStore({ update: () => {}, reset: () => resets++, headFailed: () => { throw new Error("a broken head must not be retried"); } }, { tailBudget: 1024 });
    broken.session = "s"; broken.apply(tailReply(), 24);
    const junk = new TextEncoder().encode("{not json\n");
    const owed = { count: 24, len: junk.length, epoch: 7 };
    broken.head = owed;
    globalThis.fetch = async () => new Response(junk, { status: 200 });
    await broken.loadHead(broken.generation, owed);
    assert.equal(resets, 2, "a head that does not parse starts the session over");

    // A phone out of signal: thirty network failures in a row are retried, never given up on, and
    // the head lands when the link comes back. A server that keeps REFUSING is given up on. (Timers
    // run at once here, so the back-off costs the test nothing.)
    const realTimeout = globalThis.setTimeout;
    globalThis.setTimeout = fn => { queueMicrotask(fn); return 0; };
    try {
      const outage = new RecordStore({ update: () => {}, reset: () => resets++ }, { tailBudget: 1024 });
      outage.session = "s"; outage.apply(tailReply(), 24);
      const away = { count: 24, len: bytes.length, epoch: 7 };
      outage.head = away;
      let tries = 0;
      globalThis.fetch = async url => { if (++tries <= 30) throw new TypeError("Load failed"); return serve(url); };
      const back = landed(outage);
      await outage.loadHead(outage.generation, away);
      await back;
      assert.equal(resets, 2, "a long outage never starts the session over");
      assert.equal(outage.records[23].id, "h23", "…and the head lands when the link is back");

      const refusing = new RecordStore({ update: () => {}, reset: () => resets++ }, { tailBudget: 1024 });
      refusing.session = "s"; refusing.apply(tailReply(), 24);
      const no = { count: 24, len: bytes.length, epoch: 7 };
      refusing.head = no;
      globalThis.fetch = async () => new Response("busy", { status: 503 });
      const gaveUp = new Promise(resolve => { refusing.handlers.reset = () => { resets++; resolve(); }; });
      await refusing.loadHead(refusing.generation, no);
      await gaveUp;
      assert.equal(resets, 3, "a server that keeps refusing is given up on: the session starts over");
    } finally {
      globalThis.setTimeout = realTimeout;
    }
  } finally {
    globalThis.fetch = realFetch;
  }
  console.log("#s274 head in pieces cases passed");
}

// #s276: the turn index. Asked for beside the head, under its epoch and for exactly the records the
// page still waits for; kept only while that head is out; a reply for another boundary or epoch is
// not this head's; a 409 is the head's to handle; a failed read is tried a few times, then the page
// does without it. The roster folds the index's artifacts in ahead of the records here.
{
  const realFetch = globalThis.fetch, realTimeout = globalThis.setTimeout;
  const tailReply = () => ({ epoch: 4, committed_from: 5, committed: [{ kind: "user", id: "t9", turn: 9, body: [] }], provisional_gen: 0, provisional_from: 0, provisional: [], meta: { tasks: [], children: [] } });
  const index = { t: "turn-index", epoch: 4, upto: 5, records: 6, turns: [{ r: 0, kind: "user", id: "t1", turn: 1, label: "first" }], compactions: [], tools: { Bash: 2 }, artifacts: [], files: [] };
  const asked = [];
  globalThis.setTimeout = fn => { queueMicrotask(fn); return 0; };
  try {
    const heard = [];
    const store = new RecordStore({ update: () => {}, indexed: ix => heard.push(ix) }, { tailBudget: 1024 });
    store.session = "s 1"; store.apply(tailReply(), 5);
    const head = { count: 5, len: 100, epoch: 4 };
    store.head = head;
    globalThis.fetch = async url => { asked.push(url); return new Response(JSON.stringify(index), { status: 200 }); };
    await store.loadIndex(store.generation, head);
    assert.deepEqual(asked, ["/turn-index?session=s%201&epoch=4&upto=5"], "asked once, for the head's records under its epoch");
    assert.equal(store.index.turns[0].label, "first", "kept while the head is out");
    assert.equal(heard.length, 1, "…and the page hears of it");

    // The head lands: the index no longer answers for anything.
    const log = new TextEncoder().encode(Array.from({ length: 5 }, (_, i) => JSON.stringify({ kind: "assistant", id: `a${i}`, body: [] })).join("\n") + "\n");
    head.len = log.length;
    globalThis.fetch = async url => { const q = new URL(url, "http://x").searchParams; const from = Number(q.get("from")); return new Response(log.slice(from, from + Number(q.get("len"))), { status: 200 }); };
    await store.loadHead(store.generation, head);
    assert.equal(store.head, null);
    assert.equal(store.index, null, "dropped once the head lands");

    // Not this head's: another boundary, another epoch, a 409 (the head's to handle), a stale open.
    for (const [reply, why] of [[{ ...index, upto: 4 }, "another boundary"], [{ ...index, epoch: 5 }, "another epoch"]]) {
      const other = new RecordStore({ update: () => {}, indexed: () => { throw new Error(`taken: ${why}`); } }, { tailBudget: 1024 });
      other.session = "s"; other.apply(tailReply(), 5);
      const owed = { count: 5, len: 100, epoch: 4 };
      other.head = owed;
      globalThis.fetch = async () => new Response(JSON.stringify(reply), { status: 200 });
      await other.loadIndex(other.generation, owed);
      assert.equal(other.index, null, `a reply for ${why} is not this head's`);
    }
    let tries = 0;
    const stale = new RecordStore({ update: () => {} }, { tailBudget: 1024 });
    stale.session = "s"; stale.apply(tailReply(), 5);
    const gone = { count: 5, len: 100, epoch: 4 };
    stale.head = gone;
    globalThis.fetch = async () => { tries++; return new Response("stale epoch", { status: 409 }); };
    await stale.loadIndex(stale.generation, gone);
    assert.equal(tries, 1, "a 409 is not retried: the head starts the session over");

    // A failed read is tried a few times, then the page does without it.
    tries = 0;
    const flaky = new RecordStore({ update: () => {} }, { tailBudget: 1024 });
    flaky.session = "s"; flaky.apply(tailReply(), 5);
    const away = { count: 5, len: 100, epoch: 4 };
    flaky.head = away;
    globalThis.fetch = async () => { tries++; throw new TypeError("Load failed"); };
    await flaky.loadIndex(flaky.generation, away);
    for (let i = 0; i < 20; i++) await Promise.resolve();
    assert.equal(tries, 5, "tried five times, then left alone");
    assert.equal(flaky.index, null);
  } finally {
    globalThis.fetch = realFetch;
    globalThis.setTimeout = realTimeout;
  }

  const { artifactRoster } = await import("../../claude-monitor/src/codex-ui/view-model.js");
  const roster = artifactRoster(
    [{ kind: "tool", head: { artifact: { url: "u1", name: "Deck v2" } }, body: [] }, { kind: "tool", head: { artifact: { url: "u3", name: "New" } }, body: [] }],
    [{ url: "u1", name: "Deck", icon: "chart", at: 0 }, { url: "u2", name: "Notes", at: 2 }]
  );
  assert.deepEqual(roster.map(e => [e.url, e.count, e.name, e.icon, e.at]), [["u1", 2, "Deck v2", "chart", 0], ["u2", 1, "Notes", "", 2], ["u3", 1, "New", "", 1]], "the index's artifacts come first, then the records here, one row per URL");
  console.log("#s276 turn index cases passed");
}

// #s277 (design/slow-links.md §6): records by turn. The placeholders are the units the records will
// make — the same keys, types, ranges and turn numbers, built from the index's facts — and a fill
// rebuilds only the units over the records it brought; a unit owes until its last record is here.
// The store reads the head turn by turn: a jump's turn first, then what the window shows (the latest
// asked first), then the rest from the tail backwards; the page takes each piece when it may, and
// once the last is taken the head and its index go.
{
  const { PENDING } = await import("../../claude-monitor/src/codex-ui/record-store.js");
  const R = [
    { kind: "user", id: "t1", turn: 1, label: "one", body: [] },
    { kind: "attachment", id: "b1", head: { att_path: "/a.png" }, body: [] },
    { kind: "assistant", id: "b2", phase: "commentary", body: [] },
    { kind: "act", id: "b3", body: [] },
    { kind: "tool", id: "b6", tool: "Agent", body: [] },
    { kind: "assistant", id: "b7", phase: "final", body: [] },
    { kind: "peer", id: "t2", turn: 2, label: "tern: hi", head: { from: "tern", mode: "bypass" }, body: [] },
    { kind: "compaction", id: "b8", head: {}, body: [] },
    { kind: "command", id: "t3", turn: 3, label: "/clear", body: [] },
    { kind: "assistant", id: "b9", phase: "final", body: [] },
    { kind: "user", id: "t4", turn: 4, label: "tail", body: [] },
    { kind: "assistant", id: "b10", phase: "final", body: [] },
  ];
  const upto = 10;
  const facts = R.slice(0, upto).map(r => (r.kind === "assistant" && r.phase === "commentary" ? [r.kind, r.id, 1] : [r.kind, r.id]));
  const turns = R.slice(0, upto).map((r, i) => [r, i]).filter(([r]) => ["user", "peer", "command"].includes(r.kind)).map(([r, i]) => ({ r: i, kind: r.kind, id: r.id, turn: r.turn, label: r.label, head: r.kind === "peer" ? r.head : undefined }));
  const rows = new Map(turns.map(t => [t.r, t]));
  const stub = i => { const f = facts[i]; if (!f) return null; const row = rows.get(i); return { kind: f[0], id: f[1], ...(f[2] ? { phase: "commentary" } : {}), ...(row ? { turn: row.turn, label: row.label, head: row.head } : {}) }; };
  const shape = units => units.map(u => [u.type, u.key, u.from, u.to, u.turn]);

  const whole = new Projection();
  whole.rebuild(R, 0);
  const records = R.map((r, i) => (i < upto ? PENDING : r));
  const laid = new Projection();
  laid.stub = stub;
  laid.rebuild(records, 0);
  assert.deepEqual(shape(laid.units), shape(whole.units), "the placeholders are the units the records will make: keys, types, ranges, turn numbers");
  assert.ok(laid.units.filter(u => u.from < upto).every(u => u.owed > 0), "every unit over the head owes until its records are here");
  assert.equal(laid.units.find(u => u.key === "user:t2").label, "tern: hi", "a turn's placeholder carries its label from the index");

  // Fills in any order, in pieces: each rebuilds only its units, and the end is the whole build.
  for (const [from, to] of [[6, 8], [3, 5], [0, 2], [2, 3], [5, 6], [8, 10]]) {
    for (let i = from; i < to; i++) records[i] = R[i];
    const before = laid.units.slice();
    const run = laid.fill(records, from, to);
    assert.ok(run, `a fill of [${from}, ${to}) keeps its units' keys`);
    before.forEach((u, k) => { if (k < run.from || k >= run.to) assert.equal(laid.units[k], u, "a unit outside the fill is not rebuilt"); });
  }
  assert.deepEqual(shape(laid.units), shape(whole.units), "filled whole, the units are the whole build's");
  assert.ok(laid.units.every(u => !u.owed), "…and owe nothing");
  const half = new Projection();
  half.stub = stub;
  const partly = R.map((r, i) => (i < upto ? PENDING : r));
  half.rebuild(partly, 0);
  partly[3] = R[3];
  half.fill(partly, 3, 4);
  assert.equal(half.units.find(u => u.key === "process:b2").owed, 2, "a group of steps owes until its last record is here");
  partly[0] = { ...R[0], id: "t9" };
  assert.equal(half.fill(partly, 0, 1), null, "a record whose unit does not come out as its placeholder was is never renamed");

  // A tail that starts in the middle of a long turn (no prompt in it): its first group of steps joins
  // the head's, keyed by the head's record. That group is the LIVE turn's: drawn with what has arrived,
  // never as a placeholder, while its earlier steps are on their way.
  const { placeholderUnit } = await import("../../claude-monitor/src/codex-ui/view-model.js");
  const longTurn = [{ kind: "user", id: "t1", turn: 1, label: "go", body: [] }, ...Array.from({ length: 6 }, (_, k) => ({ kind: "edit", id: `b${k + 1}`, body: [] }))];
  const cutAt = 4;
  const liveFacts = longTurn.slice(0, cutAt).map(r => [r.kind, r.id]);
  const liveRows = new Map([[0, { r: 0, kind: "user", id: "t1", turn: 1, label: "go" }]]);
  const live = new Projection();
  live.stub = i => { const f = liveFacts[i]; if (!f) return null; const row = liveRows.get(i); return { kind: f[0], id: f[1], ...(row ? { turn: row.turn, label: row.label } : {}) }; };
  live.upto = cutAt;
  live.rebuild(longTurn.map((r, i) => (i < cutAt ? PENDING : r)), 0);
  const group = live.units.find(u => u.type === "process");
  assert.equal(group.key, "process:b1", "the group is keyed by its first record, in the head");
  assert.ok(group.owed > 0 && group.live, "it owes the head's steps and reaches the tail");
  assert.equal(placeholderUnit(group), false, "…so it is drawn with what has arrived, not as a placeholder");
  assert.deepEqual(group.views.map(v => v.index), [4, 5, 6], "…the tail's steps");
  assert.equal(placeholderUnit(live.units[0]), true, "the prompt still on its way is a placeholder");

  // The read queue: turns from the index's map, a jump's turn first, then the window's (the latest
  // asked first), then the rest from the tail backwards; each piece waits for the page.
  const realFetch = globalThis.fetch;
  const log = R.slice(0, upto).map(r => JSON.stringify(r) + "\n");
  const offsets = []; let at = 0; for (const line of log) { offsets.push(at); at += new TextEncoder().encode(line).length; }
  const bytes = new TextEncoder().encode(log.join(""));
  const reads = [];
  try {
    globalThis.fetch = async url => { const q = new URL(url, "http://x").searchParams; const from = Number(q.get("from")); reads.push(from); return new Response(bytes.slice(from, from + Number(q.get("len"))), { status: 200 }); };
    const done = [];
    const store = new RecordStore({ update: () => {}, filled: () => {}, headRead: () => done.push(true) }, { tailBudget: 1024, windowed: true });
    store.session = "s";
    store.records = R.map((r, i) => (i < upto ? PENDING : r));
    const head = { count: upto, len: bytes.length, epoch: 1 };
    store.head = head;
    const rowsWithBytes = turns.map((t, k) => ({ ...t, last: (turns[k + 1]?.r ?? upto) - 1, o: offsets[t.r], end: turns[k + 1] ? offsets[turns[k + 1].r] : bytes.length }));
    head.reading = true; // hold the queue while the wants are placed
    store.startReads(store.generation, head, { turns: rowsWithBytes });
    assert.equal(head.reads.length, 3, "one read per turn of the index");
    store.want(8, 9, 0);
    store.want(0, 1, 1);
    head.reading = false;
    store.readNext(store.generation, head);
    for (let i = 0; i < 40 && head.reads.some(r => !r.done); i++) await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(reads, [offsets[8], offsets[0], offsets[6]], "the jump's turn, then the window's, then the rest from the tail backwards");
    assert.deepEqual(store.fills.map(f => f.from), [8, 0, 6], "each piece waits for the page, in read order");
    assert.equal(store.records[8], PENDING, "…and fills nothing until it is taken");
    assert.deepEqual(store.peekFill(), { from: 8, to: 10 });
    while (store.peekFill()) store.takeFill();
    assert.deepEqual(store.records.map(r => r.id), R.map(r => r.id), "taken, the records stand where they belong");
    assert.equal(store.head, null, "the last piece taken, the head goes");
    assert.equal(done.length, 1, "…and the page hears it");

    // A turn whose records do not come out at its count starts the session over.
    let resets = 0;
    const short = new RecordStore({ update: () => {}, reset: () => resets++ }, { tailBudget: 1024, windowed: true });
    short.session = "s"; short.records = R.map((r, i) => (i < upto ? PENDING : r));
    const owed = { count: upto, len: bytes.length, epoch: 1 };
    short.head = owed;
    short.startReads(short.generation, owed, { turns: [{ ...rowsWithBytes[0], last: 6 }] });
    for (let i = 0; i < 20 && resets === 0; i++) await new Promise(resolve => setImmediate(resolve));
    assert.equal(resets, 1, "a turn that brings more records than the index said starts over");

    // A record that is not the one the index described there (the log rewritten under one epoch).
    let renamed = 0;
    const other = new RecordStore({ update: () => {}, reset: () => renamed++ }, { tailBudget: 1024, windowed: true });
    other.session = "s"; other.records = R.map((r, i) => (i < upto ? PENDING : r));
    const changed = { count: upto, len: bytes.length, epoch: 1 };
    other.head = changed;
    other.index = { facts: facts.map((f, i) => (i === 1 ? [f[0], "b99"] : f)) };
    other.startReads(other.generation, changed, { turns: [rowsWithBytes[0]] });
    for (let i = 0; i < 20 && renamed === 0; i++) await new Promise(resolve => setImmediate(resolve));
    assert.equal(renamed, 1, "a record that is not the one the index described starts over, and fills nothing");
    assert.ok(!other.fills.length, "…not a piece of it");

    // #s785, #s789: in the background order a read takes the untouched turns before its own with it,
    // as one range, and a page that takes each piece as it arrives (inside `filled`) sees the head end
    // as the last one goes in. A drop part way through a span keeps what it finished: the turn it cut
    // goes on from its own place, read alone, and the untouched turn behind it is read on its own.
    const spanRun = async (respond, options = {}) => {
      const asked = [], ended = [];
      let resets = 0;
      globalThis.fetch = async url => { const q = new URL(url, "http://x").searchParams; const from = Number(q.get("from")), len = Number(q.get("len")); asked.push(from); return respond(bytes.slice(from, from + len), asked.length); };
      const spanning = new RecordStore({ update: () => {}, reset: () => resets++, headFailed: () => {}, filled: () => { while (spanning.peekFill()) spanning.takeFill(); }, headRead: () => ended.push(true) }, { tailBudget: 1024, windowed: true, ...options });
      spanning.session = "s"; spanning.records = R.map((r, i) => (i < upto ? PENDING : r));
      const whole = { count: upto, len: bytes.length, epoch: 1 };
      spanning.head = whole;
      spanning.index = { facts };
      spanning.startReads(spanning.generation, whole, { turns: options.turns || rowsWithBytes });
      for (let i = 0; i < 400 && spanning.head && !resets; i++) await new Promise(resolve => setTimeout(resolve, 5));
      return { asked, ended: ended.length, resets, store: spanning };
    };
    const plain = await spanRun(slice => new Response(slice, { status: 200 }));
    assert.deepEqual(plain.asked, [0], "three small turns in one range, from the first");
    assert.deepEqual(plain.store.records.map(r => r.id), R.map(r => r.id), "every record where it belongs");
    assert.equal(plain.store.head, null, "taken as each piece arrives, the head ends as the last goes in");
    assert.equal(plain.ended, 1, "…and the page hears it once");
    const oneByOne = await spanRun(slice => new Response(slice, { status: 200 }), { spanBytes: 1 });
    assert.deepEqual(oneByOne.asked, [offsets[8], offsets[6], 0], "spanBytes 1 reads a turn at a time, from the tail backwards");
    assert.equal(oneByOne.ended, 1, "…and ends the head too");
    // The first range is cut after record 6, the first of the middle turn.
    const cutRange = (slice, n) => n > 1 ? new Response(slice, { status: 200 }) : new Response(new ReadableStream({ start(c) { c.enqueue(slice.slice(0, offsets[7])); }, pull(c) { c.error(new TypeError("dropped")); } }), { status: 200 });
    const dropped = await spanRun(cutRange);
    assert.deepEqual(dropped.asked, [0, offsets[8], offsets[7]], "after the drop: the untouched turn alone, then the cut one from where it stopped");
    assert.deepEqual(dropped.store.records.map(r => r.id), R.map(r => r.id), "every record where it belongs");
    assert.equal(dropped.resets, 0, "a drop starts nothing over");
    assert.equal(dropped.ended, 1, "…and the head ends once");
    // A turn whose count ends where a piece ends, while its bytes hold more: the index counted it
    // short, and the session starts over rather than skip the rest.
    const miscounted = await spanRun(slice => new Response(slice, { status: 200 }), { turns: [{ ...rowsWithBytes[2], last: 8 }], headPieceBytes: offsets[9] - offsets[8] });
    assert.equal(miscounted.resets, 1, "a turn whose bytes hold records past its count starts over");
  } finally {
    globalThis.fetch = realFetch;
  }
  console.log("#s277 records by turn cases passed");
}

const fixtures = [
  "user", "assistant", "think", "act", "bash", "read", "write", "edit", "skill", "tool",
  "agent", "task", "queue", "command", "compaction", "attachment", "unknown-kind"
].map((kind, index) => ({ t: "block", kind, id: `r${index}`, phase: kind === "assistant" ? "final" : undefined, head: { name: kind }, body: [{ p: "md", h: `<p>${kind}</p>` }] }));
const projection = new Projection();
projection.rebuild(fixtures, 0);
assert.ok(projection.units.length > 0);
assert.equal(viewRecord(fixtures.at(-1)).renderer, "fallback");
const claudeNested = viewRecord({ kind: "act", id: "thinking-run", head: { summary: "Thought, read 1 file" }, body: [{ p: "blocks", items: [{ kind: "read", id: "nested-read", head: { name: "Read", target: "src/main.rs" }, body: [{ p: "pre", x: "fn main() {}" }] }, { kind: "bash", id: "nested-bash", head: { name: "Bash", target: "cargo check" }, body: [{ p: "pre", x: "Finished" }] }] }] });
assert.deepEqual(claudeNested.children.map(child => child.renderer), ["read", "bash"], "Claude thinking/activity keeps nested tool order and component types");
const richProjection = new Projection();
richProjection.rebuild([
  { kind: "user", id: "prompt", turn: 1, label: "Inspect this", body: [{ p: "md", h: "<p>Inspect this</p>" }] },
  { kind: "attachment", id: "image", head: { att_kind: "image", att_name: "shot.png", att_path: "/tmp/shot.png", att_fsig: "file-signed", att_sig: "reveal-signed" }, body: [] },
  { kind: "assistant", id: "plan", phase: "final", head: { presentation: "proposed_plan" }, body: [{ p: "md", h: "<p>Plan</p>" }] },
  { kind: "tool", id: "input", head: { name: "request_user_input", interaction: { kind: "request_user_input", resolved: true, answers: [{ id: "choice", label: "Use v2" }] } }, body: [{ p: "pre", x: "raw" }] }
], 0);
assert.equal(richProjection.units[0].attachments.length, 1, "adjacent attachments belong to their prompt instead of a fake process");
assert.equal(richProjection.units[0].to, 1, "the prompt unit owns its attachment record for stable virtualization");
assert.equal(richProjection.units[1].view.presentation, "proposed_plan");
assert.equal(richProjection.units[2].views[0].view.interaction.answers[0].label, "Use v2");
// #s296: Claude Code's notice to the model that a file changed on disk (`att_kind: "edited"`) lands
// right after a prompt and joins its attachments, but it is never drawn as the person's card: a
// line of its own naming the file, which still opens it. Hong saw "edited CLAUDE.md" under a
// message he attached nothing to.
{
  const notice = { id: "changed", attachment: { att_kind: "edited", att_name: "CLAUDE.md", att_path: "/h/CLAUDE.md", att_sig: "reveal-signed" } };
  const real = { id: "real", attachment: { att_kind: "file", att_name: "notes.md", att_path: "/w/notes.md", att_fsig: "file-signed", att_sig: "reveal-signed" } };
  assert.equal(isChangedNotice(notice), true);
  assert.equal(isChangedNotice(real), false, "a file the person attached is not a notice");
  const line = promptNoticesHtml([real, notice]);
  assert.match(line, /^<div class="turn-notice" role="note"><button class="turn-notice-file" [^>]*data-attachment="changed"[^>]*>CLAUDE\.md<\/button> changed on disk; the agent was shown what changed<\/div>$/, "one line for the notice, naming the file, and nothing for the real attachment");
  assert.equal(promptNoticesHtml([real]), "", "no notice, no line");
  const prompt = new Projection();
  prompt.rebuild([
    { kind: "user", id: "p", turn: 1, label: "test", body: [{ p: "md", h: "<p>test</p>" }] },
    { kind: "attachment", id: "changed", head: { att_kind: "edited", att_name: "CLAUDE.md", att_path: "/h/CLAUDE.md" }, body: [] },
    { kind: "assistant", id: "a", phase: "final", head: {}, body: [{ p: "md", h: "<p>Ignored.</p>" }] }
  ], 0);
  assert.equal(prompt.units[0].attachments.length, 1, "the projection still keeps it with its prompt, as the turn index lays the units out");
  assert.equal(viewRecord({ kind: "attachment", id: "c", head: { att_kind: "edited", att_name: "x.rs" }, body: [] }).name, "changed on disk", "…and inside a group of steps its row says what it is");
  const componentsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(componentsSrc, /function renderPromptAttachments\(attachments = \[\]\) \{\n  attachments = attachments\.filter\(view => !isChangedNotice\(view\)\);/, "the prompt's cards leave the notice out");
  assert.equal((componentsSrc.match(/\$\{promptNoticesHtml\(unit\.attachments\)\}<\/div>`;/g) || []).length, 5, "…and every kind of prompt turn draws its notices last (#s617: a message of pictures alone is one)");
}
// #s617, held by what is drawn: a prompt of pictures alone is the person's turn as its pictures, with no
// empty bubble and no "as typed" toggle; a typed prompt with a picture keeps its bubble. The typed text is
// the record's `src` (`view.source` is the record): read as the view's own, the branch never ran, and the
// browser case on CI found it.
{
  const draw = (src, label) => {
    const projection = new Projection();
    projection.rebuild([
      { kind: "user", id: "pics", turn: 1, src, label, head: {}, body: src.trim() ? [{ p: "md", h: `<p>${src}</p>` }] : [] },
      { kind: "attachment", id: "pic", head: { att_kind: "image", att_name: "a.png", att_datauri: "data:image/png;base64,AA==" }, body: [] },
    ], 0);
    // renderUnit parses its HTML in a <template>; the contract has no DOM, so a stand-in hands the
    // markup back as the root's `html`.
    const saved = globalThis.document;
    globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(html) { root.html = html; }, content: { firstElementChild: root } }; } };
    try { return renderUnit(projection.units[0], { rawTurns: new Map(), rawUser: false, promptExpanded: new Set() }).html; }
    finally { globalThis.document = saved; }
  };
  const alone = draw("", "[image]"), typed = draw("look at this", null);
  assert.match(alone, /<div class="turn user user-images-alone"/, "a prompt of pictures alone is drawn as its pictures (#s617)");
  assert.doesNotMatch(alone, /class="body markdown"/, "…with no empty bubble");
  assert.doesNotMatch(alone, /data-raw-toggle/, "…and no as-typed toggle");
  assert.doesNotMatch(typed, /user-images-alone/, "a typed prompt with a picture is an ordinary prompt");
  assert.match(typed, /class="body markdown"><p>look at this<\/p>/, "…its words in its bubble");
}
const incrementalPrompt = new Projection();
const promptRecords = [{ kind: "user", id: "late-prompt", turn: 1, body: [{ p: "md", h: "<p>Prompt</p>" }] }];
incrementalPrompt.rebuild(promptRecords, 0);
promptRecords.push({ kind: "attachment", id: "late-image", head: { att_kind: "image", att_name: "late.png" }, body: [] });
incrementalPrompt.rebuild(promptRecords, 1);
assert.equal(incrementalPrompt.units.length, 1, "a later pull must rebuild only the owning prompt unit");
assert.equal(incrementalPrompt.units[0].attachments[0].id, "late-image");
assert.equal(taskStatus("Completed"), "completed");
assert.equal(taskStatus("InProgress"), "in_progress");
const taskTargets = taskRecordTargets(
  [{ id: "0", subject: "Extract immutable demo CSS" }, { id: "1", subject: "Wire real sessions" }],
  [{ kind: "tool", head: { name: "TodoWrite" }, body: [{ p: "pre", x: "Completed: Extract immutable demo CSS\nCompleted: Wire real sessions" }] }]
);
assert.deepEqual([...taskTargets.entries()], [["0", 0], ["1", 0]], "task rows navigate to their latest source record");
const agentTargets = agentRecordTargets(
  [{ id: "child-1" }, { id: "nested-child" }],
  [
    { kind: "agent", id: "spawn", head: { child_id: "child-1" }, body: [] },
    { kind: "act", id: "run", body: [{ p: "blocks", items: [{ kind: "agent", id: "nested", head: { child: "?session=nested-child" }, body: [] }] }] }
  ]
);
assert.deepEqual([...agentTargets.entries()], [["child-1", 0], ["nested-child", 1]], "agent outline rows resolve to their parent execution record");
const navigationUnits = [
  { type: "user", key: "user:1", turn: 1, from: 0, to: 0 },
  { type: "process", key: "process:1", turn: 1, from: 1, to: 3, views: [
    { index: 1, view: { id: "todo", t: "tool" } },
    { index: 2, view: { id: "already-open", t: "tool" } }
  ] }
];
const navigationState = { folds: new Map([["already-open", false]]), processFolds: new Map([["process:1", true]]), processExpanded: new Set(), promptExpanded: new Set() };
revealNavigationContext(navigationUnits, 0, navigationState, 0, "turn");
assert.equal(navigationState.processFolds.get("process:1"), false, "turn navigation opens its following process");
assert.equal(navigationState.processExpanded.has("process:1"), true, "turn navigation reveals progressive events");
assert.equal(navigationState.folds.get("already-open"), false, "navigation preserves a manual expand-all state");
revealNavigationContext(navigationUnits, 1, navigationState, 1, "task");
assert.equal(navigationState.folds.get("todo"), false, "task navigation opens the exact execution block");
revealNavigationContext(navigationUnits, 0, navigationState, 0, "search");
assert.equal(navigationState.promptExpanded.has("user:1"), true, "search reveals a long prompt before highlighting it");
assert.ok(updates.length >= 4);

console.log("ui contract fixtures passed");

// The HTML preview's policy is placed by rule, never by searching the artifact. The case that
// found the bug: a `<head>` inside a leading comment made the old regex drop the policy INTO
// the comment, and the frame ran with none.
const META = `<meta http-equiv="Content-Security-Policy" content="${PREVIEW_CSP}">`;
const policyIndex = html => sandboxDocument(html).indexOf(META);
assert.equal(policyIndex("<html><head><title>x</title></head><body>hi</body></html>"), 0, "no doctype: policy first");
assert.equal(policyIndex("<!-- <head> --><html><head></head><body>x</body></html>"), 0, "a <head> in a comment never becomes the insertion point");
{
  // A COMPLETE comment may precede the doctype (the tokenizer ends it exactly where the rule
  // does), so the policy lands after the doctype — outside the comment, standards mode kept.
  const src = "<!--\n<head>\n--><!DOCTYPE html><html><head></head></html>";
  const at = policyIndex(src);
  assert.equal(at, "<!--\n<head>\n--><!DOCTYPE html>".length, "a complete comment then a doctype: policy right after the doctype");
  assert.ok(at > src.indexOf("-->"), "…and never inside the comment");
  assert.equal(sandboxDocument(src).indexOf("<!--"), 0, "the artifact's own bytes are untouched");
}
assert.equal(policyIndex("<!-- x --!><!doctype html><html></html>"), 0, "an unusual comment terminator falls back to first, never inside");
{
  const doc = sandboxDocument("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"></head><body>y</body></html>");
  assert.equal(doc.indexOf(META), "<!DOCTYPE html>".length, "a leading doctype is kept ahead of the policy so the artifact stays in standards mode");
  assert.equal(doc.indexOf("<!DOCTYPE html>"), 0);
}
assert.equal(policyIndex("\uFEFF  <!doctype HTML SYSTEM 'about:legacy-compat'><html></html>"), "\uFEFF  <!doctype HTML SYSTEM 'about:legacy-compat'>".length, "BOM, whitespace and a legacy doctype are all still 'the doctype first'");
assert.equal(policyIndex(""), 0, "an empty artifact is just the policy");
assert.match(PREVIEW_CSP, /connect-src 'none'/);
assert.match(PREVIEW_CSP, /default-src 'none'/);
console.log("sandbox document cases passed");

// Hide / restore (parity #1): hidden is the server's state and a VIEW filter here — a hidden
// row is never dropped from the model, only from the tree, and the keys are the server's.
{
  const groups = [
    { kind: "project", label: "repo", secondary: "/w/repo", ignoreKey: "p:/w/repo", hidden: false, rows: [
      { id: "s1", agent: "claude", name: "one", ignoreKey: "s:s1", hidden: false, state: "growing" },
      { id: "s2", agent: "claude", name: "two", ignoreKey: "s:s2", hidden: true, state: "finished" }
    ] },
    { kind: "project", label: "old", secondary: "/w/old", ignoreKey: "p:/w/old", hidden: true, rows: [
      { id: "s3", agent: "claude", name: "three", ignoreKey: "s:s3", hidden: true, state: "finished" }
    ] },
    { kind: "agent", label: "QoderWork", ignoreKey: "a:QoderWork", hidden: false, rows: [
      { id: "q1", agent: "qoderwork", name: "desk", ignoreKey: "s:q1", hidden: false, state: "finished" }
    ] }
  ];
  const agents = groupSessions(groups);
  const claude = agents.find(a => a.id === "claude");
  assert.deepEqual(claude.projects.map(p => [p.id, p.ignoreKey, p.hidden]), [["p:/w/repo", "p:/w/repo", false], ["p:/w/old", "p:/w/old", true]], "projects carry the server's key and hidden flag verbatim");
  const desk = agents.find(a => a.id === "qoderwork").projects[0];
  assert.equal(desk.name, "Desktop sessions"); assert.equal(desk.kind, "agent"); assert.equal(desk.ignoreKey, "a:QoderWork", "an agent-kind group keeps its a: key so it can be hidden and restored");
  assert.equal(claude.projects[1].sessions.length, 1, "a hidden row stays in the model");

  const shown = visibleTree(agents);
  assert.deepEqual(shown.find(a => a.id === "claude").projects.map(p => [p.id, p.rows.map(r => r.id)]), [["p:/w/repo", ["s1"]]], "by default a hidden row and a hidden project vanish");
  const revealed = visibleTree(agents, { showHidden: true });
  assert.deepEqual(revealed.find(a => a.id === "claude").projects.map(p => [p.id, p.rows.map(r => r.id)]), [["p:/w/repo", ["s1", "s2"]], ["p:/w/old", ["s3"]]], "Hidden (n) reveals both");
  const needy = visibleTree(agents, { showHidden: true, attention: true, needs: r => r.id === "s2" });
  assert.deepEqual(needy.map(a => a.id), ["claude"]); assert.deepEqual(needy[0].projects.map(p => p.rows.map(r => r.id)), [["s2"]], "attention composes with reveal");
  assert.deepEqual(visibleTree(agents, { attention: true, needs: r => r.id === "s2" }), [], "…but never resurrects a hidden row on its own");

  assert.deepEqual(hideAction({ ignoreKey: "s:s1", hidden: false }), { op: "add", key: "s:s1", title: "Hide this session", icon: "x" });
  assert.deepEqual(hideAction({ ignoreKey: "p:/w/old", hidden: true }, "project"), { op: "remove", key: "p:/w/old", title: "Restore this project", icon: "back" });
  assert.equal(hideAction({ ignoreKey: "a:QoderWork", hidden: false }, "agent").title, "Hide this agent");
  assert.equal(ignoreQuery({ op: "add", key: "p:/w/my repo" }), "/api/ignore?add=p%3A%2Fw%2Fmy%20repo", "the key travels verbatim, encoded once");
  console.log("session visibility cases passed");
}
assert.match(listSource, /ignoreQuery\(\{ op, key \}\)/, "the shell hides and restores through /api/ignore with the server's key");
assert.match(listSource, /visibleTree\(agents, \{ showHidden: includeHidden\(\)/, "the tree is filtered through the tested predicate, not ad hoc");
assert.match(listSource, /^const includeHidden = \(\) => shows\("hiding"\) && indexState\.showHidden;$/m, "…which lists the hidden only as the reader asked, and never while hiding is off (#s430 stage 4)");
assert.match(productionCss, /\.tree-action\{/, "row actions have a production treatment");
assert.match(productionCss, /\.tree-row\.is-hidden\{/, "a revealed hidden row is visibly different");
assert.match(viewSource, /referenceAction\(\{ fileSig, revealSig(, reveal: (revealHere\(\)|backend\(\)\.local))? \}\)/, "reference clicks dispatch on the tested precedence (#335: told whether the file manager is the reader's)");
assert.match(readFileSync(new URL("../../claude-monitor/src/codex-ui/attachment-viewer.js", import.meta.url), "utf8"), /revealQuery\(\{ path: item\.path, sig: item\.sig \}\)/, "reveal calls /__reveal with the REVEAL stamp, never the file stamp");
assert.match(productionCss, /\.renderer-target-link\{/, "stamped tool-header paths read as references");
console.log("reveal cases passed");

// Fork families (parity #4): one representative per shared root, the root itself when it is
// among the rows, else the newest member; growing and activity are the family's, not the rep's.
{
  const rows = [
    { id: "root", family: "root", activityTs: 100, state: "finished" },
    { id: "fork1", family: "root", isFork: true, activityTs: 300, state: "growing" },
    { id: "fork2", family: "root", isFork: true, activityTs: 200, state: "finished" },
    { id: "lone", family: "lone", activityTs: 50, state: "finished" },
    { id: "orphanFork", family: "gone-root", isFork: true, activityTs: 10, state: "finished" },
    { id: "orphanFork2", family: "gone-root", isFork: true, activityTs: 20, state: "finished" }
  ];
  const fams = families(rows);
  assert.deepEqual(fams.map(f => [f.key, f.rep.id, f.forks.map(r => r.id), f.growing, f.latest]), [
    ["root", "root", ["fork1", "fork2"], true, 300],
    ["lone", "lone", [], false, 50],
    ["gone-root", "orphanFork2", ["orphanFork"], false, 20]
  ], "root represents; a family without its root is represented by its newest member; order is first appearance");
  assert.equal(families([]).length, 0);
  assert.equal(families([{ id: "x" }])[0].key, "x", "a row without a family field is a family of one, keyed by its id");
  console.log("family cases passed");
}
assert.match(listSource, /\b(?:families|machineFamilies)\(rows\)/, "the tree clusters fork families through the tested function (machine by machine since #s738, the #s738 cases)");

// #s206: the flat list — every family the tree shows, across agents and projects, in the server's
// calm order: active families (the last ten minutes) tied and named in turn, then the rest newest
// first, a stable key under every tie; families form within their project, as in the tree.
{
  const now = 1_000_000;
  const tree = [
    { id: "claude", projects: [
      { id: "p:/r", name: "r", rows: [
        { id: "zeta", name: "zeta", activityTs: now - 60 },
        { id: "nu", name: "nu", activityTs: now - 7200 },
        { id: "nuFork", name: "nu", family: "nu", isFork: true, activityTs: now - 5000 }
      ] },
      { id: "p:/p2", name: "p2", rows: [{ id: "mu", name: "mu", activityTs: now - 2400 }] }
    ] },
    { id: "codex", projects: [
      { id: "p:/cx", name: "cx", rows: [
        { id: "kappa", name: "Kappa", activityTs: now - 180 },
        { id: "xi", name: "xi", activityTs: now - 93600 },
        { id: "twin", name: "mu", activityTs: now - 2400 }
      ] }
    ] }
  ];
  const flat = flatFamilies(tree, now);
  assert.deepEqual(flat.map(f => [f.rep.id, f.agent.id, f.project.name]), [
    ["kappa", "codex", "cx"],
    ["zeta", "claude", "r"],
    ["mu", "claude", "p2"],
    ["twin", "codex", "cx"],
    ["nu", "claude", "r"],
    ["xi", "codex", "cx"]
  ], "active families tied by name (case aside), the rest newest first, a stable key between equals");
  assert.deepEqual(flat.find(f => f.rep.id === "nu").forks.map(r => r.id), ["nuFork"], "a family keeps its forks, and is placed by its newest member");
  assert.equal(flat.find(f => f.rep.id === "nu").latest, now - 5000);
  assert.deepEqual(flatFamilies(tree, now).map(f => f.key), flat.map(f => f.key), "the same data gives the same list");
  assert.equal(CALM_SECS, 600, "the calm window is the server's ACTIVE_WINDOW");
  assert.deepEqual(flatFamilies([], now), []);
  console.log("flat list cases passed");
}
assert.match(listSource, /flatFamilies\(agents, Date\.now\(\) \/ 1000\)/, "the flat list orders through the tested function");
// #s387 (design/layout-sync.md): another app's list over the monitor's rows shows the SAME sessions
// the app shows — every entry, a hidden or filtered row included, an id the monitor has no row for
// kept with the app's title — each once (the first entry wins and a repeat goes with its children),
// in the app's order, with empty sections and groups dropped.
// #s939: while the first session list waits on the server's scan, the placeholder says how far the
// scan has got, asked of `api/scan` on the list's own clock; it writes only when its words change,
// stops for good when the rows arrive (`stop`), and on a 404 or a failed request shows the plain
// words, as a host that does not serve the route always did. The view's half (the first rows stop
// it, the unmount stops it, only the placeholder's text is written) is in session-list-view.js.
{
  assert.equal(SCANNING_TEXT, "Scanning sessions…");
  assert.equal(scanCountText({ scanning: true, done: 120, total: 468, seconds: 12 }), "Scanning sessions… 120 of 468");
  assert.equal(scanCountText({ scanning: true, done: 0, total: 0, seconds: 1 }), SCANNING_TEXT, "still listing the stores: no count, never 0 of 0");
  assert.equal(scanCountText({ scanning: false, done: 468, total: 468, seconds: 31 }), SCANNING_TEXT, "a scan that has ended says nothing of itself");
  assert.equal(scanCountText({ scanning: true, done: 500, total: 468 }), "Scanning sessions… 468 of 468");
  for (const odd of [null, undefined, {}, { scanning: "yes", done: 1, total: 2 }, { scanning: true, done: "x", total: 2 }]) assert.equal(scanCountText(odd), SCANNING_TEXT, JSON.stringify(odd));
  const settle = () => new Promise(done => setImmediate(done));
  const ok = body => ({ ok: true, status: 200, json: async () => body });
  const rig = answer => {
    const r = { timers: [], cancelled: [], asked: 0, shown: [], made: 0 };
    r.watch = watchScan({
      ask: () => { r.asked++; return answer(r.asked); },
      show: text => r.shown.push(text),
      every: 1000,
      wait: (run, ms) => { r.timers.push({ run, ms }); return ++r.made; },
      cancel: id => r.cancelled.push(id),
    });
    r.tick = async () => { const next = r.timers.shift(); assert.ok(next, "a next ask is queued"); next.run(); await settle(); };
    return r;
  };
  // A first list still out: the count follows the scan, once a second, each change written once.
  const counts = [{ scanning: true, done: 0, total: 0 }, { scanning: true, done: 120, total: 468 }, { scanning: true, done: 120, total: 468 }, { scanning: true, done: 300, total: 468 }];
  const pending = rig(n => Promise.resolve(ok(counts[n - 1])));
  await settle();
  assert.equal(pending.asked, 1, "asked at once");
  assert.deepEqual(pending.shown, [], "nothing listed yet: the plain words stay, unwritten");
  assert.deepEqual(pending.timers.map(t => t.ms), [1000], "and again in a second");
  await pending.tick();
  assert.deepEqual(pending.shown, ["Scanning sessions… 120 of 468"]);
  await pending.tick();
  assert.deepEqual(pending.shown, ["Scanning sessions… 120 of 468"], "an unchanged count writes nothing");
  await pending.tick();
  assert.deepEqual(pending.shown, ["Scanning sessions… 120 of 468", "Scanning sessions… 300 of 468"]);
  // The rows arrive: it stops for good, its queued ask cancelled, and a late tick asks nothing.
  pending.watch.stop();
  assert.deepEqual(pending.cancelled, [4]);
  await pending.tick();
  assert.equal(pending.asked, 4, "no ask after the rows arrived");
  assert.deepEqual(pending.timers, []);
  // A reply still out when the rows arrive shows nothing when it comes back.
  let release;
  const late = rig(() => new Promise(resolve => { release = resolve; }));
  late.watch.stop();
  release(ok({ scanning: true, done: 5, total: 9 }));
  await settle();
  assert.deepEqual([late.shown, late.timers], [[], []], "a late reply writes nothing");
  // A host that does not serve the route (404), or a failed request: the plain words, unwritten, and
  // no further ask.
  for (const answer of [() => Promise.resolve({ ok: false, status: 404, json: async () => ({}) }), () => Promise.reject(new Error("offline")), () => Promise.resolve(ok("not json at all")).then(r => ({ ...r, json: async () => { throw new SyntaxError("bad"); } }))]) {
    const plain = rig(answer);
    await settle();
    assert.deepEqual([plain.asked, plain.shown, plain.timers], [1, [], []], "stays plain and asks no more");
  }
  // A route that stops answering after a count was shown puts the plain words back.
  const gone = rig(n => Promise.resolve(n === 1 ? ok({ scanning: true, done: 2, total: 9 }) : { ok: false, status: 404 }));
  await settle();
  await gone.tick();
  assert.deepEqual(gone.shown, ["Scanning sessions… 2 of 9", SCANNING_TEXT]);
  assert.deepEqual(gone.timers, []);
  console.log("#s939 scan count cases passed");
}
// #s940: each head of the list says how many of the sessions under it need a person, by `needsPerson`
// (the Blocked filter's own test) over the rows the head groups as the list shows them, and nothing at
// 0; its count, a button where the filter governs the rows, shows the Blocked sessions alone through
// the filter's own path. The rows and their dots are as they were.
{
  const row = (id, agentState, stateReason, more = {}) => ({ id, name: id, agentState, stateReason, activityTs: 0, ...more });
  const mix = [
    row("perm", "wait", "permission"), row("ask", "wait", "question"), row("failed", "idle", "failed"),
    row("owed", "idle", "ended-question"), row("short", "idle", "exited-mid-work"),
    row("tool", "busy", "tool"), row("done", "idle", "done"), row("gone", "idle", "exited"),
    { id: "legacy", state: "finished" }, { id: "growing", state: "growing" },
  ];
  assert.equal(mix.filter(needsPerson).length, 5, "the fixture holds five that need a person, two of them idle with no wait dot");
  // #s1018 (Hong, on #s1016): only a wait on the person lights a head; a failure, a stall or an exit
  // mid-work stays red on its own row, and the Blocked filter still lists it.
  assert.deepEqual(mix.filter(waitsOnPerson).map(r => r.id), ["perm", "ask", "owed"], "a permission, a question and a turn ending in a question wait on the person; a failure and an exit mid-work do not");
  assert.ok(waitsOnPerson(row("plan", "wait", "plan-approval")) && waitsOnPerson(row("stall", "idle", "stalled")) === false && waitsOnPerson(row("err", "idle", "error")) === false);
  assert.deepEqual(needsYou(mix), { count: 3, text: "3 needs you", label: "3 sessions need you" }, "counted by waitsOnPerson");
  assert.deepEqual(needsYou([row("one", "wait", "plan-approval")]), { count: 1, text: "1 needs you", label: "1 session needs you" });
  // #s1018: a wait the person has seen lights no head: opened since it began, or seen in herdr.
  const began = Date.parse("2026-12-12T10:00:00Z") / 1000;
  const waiting = row("w", "idle", "ended-question", { stateSince: "2026-12-12T10:00:00Z", activityTs: began - 10 });
  assert.equal(waitBegan(waiting), began, "a wait began when its verdict was published");
  assert.equal(waitBegan(row("x", "wait", "question", { activityTs: 5 })), 5, "else at its last activity");
  assert.equal(waitSeen(waiting, 0), false, "never opened");
  assert.equal(waitSeen(waiting, began - 10), false, "opened before the wait began: its last activity is not enough");
  assert.equal(waitSeen(waiting, began), true, "opened once it began");
  assert.equal(waitSeen({ ...waiting, herdrSeen: true }, 0), true, "seen in herdr, never opened here");
  assert.equal(waitSeen({ ...waiting, herdrSeen: false }, began - 10), false, "herdr says not yet");
  assert.equal(waitSeen({ ...waiting, stateSince: null, activityTs: 0 }, 0), false, "no times and no read mark is not seen");
  const later = { ...waiting, stateSince: "2026-12-12T11:00:00Z" };
  assert.equal(waitSeen(later, began), false, "a new wait lights it again");
  // The #s1018 review: the next turn ends on another question with no new verdict published (the
  // tracker never saw it busy), so only its last write is new; that is when its wait began.
  const again = { ...waiting, activityTs: began + 30 };
  assert.equal(waitBegan(again), began + 30, "the later of the verdict and the last write");
  assert.equal(waitSeen(again, began), false, "a wait the tracker never saw begin still lights it again");
  assert.equal(waitSeen(row("dialog", "wait", "permission", { herdrSeen: true }), 0), false, "herdr's seen bit never clears a dialog");
  assert.equal(needsYou([waiting, row("p", "wait", "permission")], r => waitSeen(r, r.id === "w" ? began : 0)).count, 1, "a seen wait leaves the count, an unseen one stays");
  assert.equal(needsYou([waiting], () => true), null, "every wait seen: nothing");
  for (const none of [[], undefined, [row("tool", "busy", "tool"), row("done", "idle", "done")], [null]]) assert.equal(needsYou(none), null, `nothing at 0: ${JSON.stringify(none)}`);
  // Under the filter, each head counts the rows it shows: a project's, summed for its agent and its
  // machine; a row the filter or a hide leaves out is not under any head, and is not counted.
  const now = 10_000_000;
  const agents = [{ id: "claude", projects: [
    { id: "terns", sessions: [row("t1", "wait", "permission"), row("t2", "idle", "failed"), row("t3", "idle", "done", { activityTs: now - 60 }), row("t4", "busy", "tool"), row("t5", "wait", "question", { hidden: true })] },
    { id: "skuas", sessions: [row("s1", "idle", "done", { activityTs: now - 60 }), row("s2", "idle", "done")] },
  ] }];
  const bucketsOf = r => sessionFilterBuckets(r, now);
  const shown = buckets => visibleTree(agents, { showHidden: false, buckets, bucketsOf });
  const counts = tree => tree.flatMap(agent => agent.projects.map(project => [project.id, needsYou(project.rows)?.count || 0, project.rows.filter(needsPerson).length]));
  const byDefault = shown(new Set(["recent", "blocked"]));
  assert.deepEqual(counts(byDefault), [["terns", 1, 2], ["skuas", 0, 0]], "the default filter shows every blocked row but the hidden one, and the count is the waits among them, not the failure (#s1018)");
  assert.equal(needsYou(byDefault[0].projects.flatMap(project => project.rows)).count, 1, "an agent's count is its projects' summed");
  assert.deepEqual(counts(visibleTree(agents, { showHidden: true, buckets: null, bucketsOf })), [["terns", 2, 3], ["skuas", 0, 0]], "Include hidden lists the hidden row, and its head counts it");
  assert.deepEqual(counts(shown(new Set(["idle"]))), [["skuas", 0, 0]], "a filter that leaves the blocked rows out leaves nothing to count");
  const blockedOnly = shown(new Set(["blocked"]));
  assert.deepEqual(blockedOnly.flatMap(agent => agent.projects.flatMap(project => project.rows.map(r => r.id))), ["t1", "t2"], "the Blocked filter alone lists the wait the count counted and the failure it does not (#s1018)");
  // An arranged section's rows, nested ones included; an entry the monitor has no row for has none.
  const nodes = [{ id: "a", row: row("a", "wait", "permission"), children: [{ id: "b", row: row("b", "idle", "failed"), children: [] }, { id: "x", row: null, children: [{ id: "c", row: row("c", "idle", "done"), children: [] }] }] }, { id: "d", row: null, children: [] }];
  assert.deepEqual(arrangedRows(nodes).map(r => r.id), ["a", "b", "c"]);
  assert.equal(needsYou(arrangedRows(nodes)).count, 1, "the permission, not the failure (#s1018)");
  assert.deepEqual(arrangedRows([]), []);
  // The view: every head that groups sessions under the filter carries the count from the rows it
  // draws, written inside its markup (so the tree's one compare, `treeWritten`, keeps a refresh whose
  // count did not change from writing anything), and an arranged section's as an image of the dot.
  const fnOf = name => { const at = listSource.indexOf(`function ${name}(`); assert.ok(at >= 0, `the list draws with ${name}`); return listSource.slice(at, listSource.indexOf("\n}\n", at)); };
  assert.match(fnOf("needsCountHtml"), /const needs = needsYou\(rows, headSeen\);\n  if \(!needs\) return "";/, "the count is needsYou's over the waits not seen, and nothing at 0");
  // #s1018: seen is the session open now, or opened since its wait began, or seen in herdr; the read
  // mark a choice writes reaches the wait's start, and follows a wait that begins while it is open.
  assert.match(listSource, /function headSeen\(row\) \{ return row\.id === indexState\.selected \|\| waitSeen\(row, indexState\.read\[row\.id\]\); \}/, "the open session, or one the reader has seen");
  assert.match(fnOf("take"), /indexState\.read\[id\] = waitBegan\(row\) \|\| Date\.now\(\) \/ 1000;/, "a choice reads up to the wait's start");
  assert.match(fnOf("renderTree"), /if \(open && waitsOnPerson\(open\) && waitBegan\(open\) > Number\(indexState\.read\[open\.id\] \|\| 0\)\) \{ indexState\.read\[open\.id\] = waitBegan\(open\); persist\(\); \}/, "a wait that begins while its session is open is read there, written only when it moves");
  assert.match(fnOf("needsCountHtml"), /<button class="tree-needs" type="button" data-needs-person aria-label="\$\{escapeText\(`\$\{needs\.text\} — show the Blocked sessions`\)\}"/, "a real button, named first by the count's words, then by what it does");
  // #s1015: a red dot, no pill of words (Hong: "just showing a red-dot on the parent folders"): the
  // button and the arranged section's image draw nothing inside, and the words are their names.
  assert.match(fnOf("needsCountHtml"), /show only the Blocked sessions`\)\}"><\/button>`;/, "the button draws a dot, no words (#s1015)");
  assert.match(fnOf("needsCountHtml"), /<span class="tree-needs" role="img" aria-label="\$\{escapeText\(needs\.text\)\}" title="\$\{escapeText\(needs\.label\)\}"><\/span>/, "the image is named by the words it no longer shows (#s1015)");
  assert.doesNotMatch(fnOf("needsCountHtml"), />\$\{escapeText\(needs\.text\)\}</, "no head writes the count's words as text (#s1015)");
  assert.match(listSource, /^const agentRows = agent => agent\.projects\.flatMap\(project => project\.rows\);$/m, "an agent's, a machine's and the rest's rows are the ones in view (`rows`), never every session (`sessions`)");
  assert.match(fnOf("needsCountHtml"), /function needsCountHtml\(rows, actionable = shows\("filter"\)\)/, "a button only while the filter is shown");
  assert.match(fnOf("agentHeadHtml"), /needsCountHtml\(agentRows\(agent\)\)/, "an agent's head counts its projects' rows in view");
  assert.match(fnOf("agentProjectsHtml"), /const needs = needsCountHtml\(rows\);/, "a project's head counts its rows in view");
  assert.match(fnOf("machineGroupsHtml"), /needsCountHtml\(own\.flatMap\(agentRows\)\)/, "a machine's head counts its agents' rows in view");
  const arrangedFn = fnOf("arrangedSessionsHtml");
  assert.match(arrangedFn, /needsCountHtml\(arrangedRows\(\[\.\.\.section\.nodes, \.\.\.section\.groups\.flatMap\(group => group\.nodes\)\]\), false\)/, "an arranged section's count is no button: the filter does not narrow it");
  assert.match(arrangedFn, /const groupNeeds = view\.group === "state" \? "" : needsCountHtml\(arrangedRows\(group\.nodes\), false\);/, "grouped by state, a sub-head's count would repeat its name");
  assert.match(arrangedFn, /needsCountHtml\(restTree\.flatMap\(agentRows\)\)/, "the rest, under the filter, carries the button");
  assert.equal((listSource.match(/needsCountHtml\(/g) || []).length, 7, "one definition and six heads draw the count");
  assert.equal((listSource.match(/const needs = needsCountHtml\(/g) || []).length, 5, "five heads name their count `needs`…");
  assert.equal((listSource.match(/\$\{needs\}/g) || []).length, 5, "…and each puts it in its markup");
  assert.equal((listSource.match(/\$\{groupNeeds\}/g) || []).length, 1, "and so does an arranged sub-head");
  assert.match(fnOf("agentHeadHtml"), /\$\{needs\}<\/div>`;/, "an agent's count ends its head");
  assert.doesNotMatch(listSource, /querySelector(?:All)?\([^)]*tree-needs/, "no writer reaches the count outside the head's markup");
  // The click: before the head's own toggle, the filter set as the sheet sets it, and no fold.
  const onclick = listSource.slice(listSource.indexOf("tree.onclick = event => {"), listSource.indexOf("\n};\n", listSource.indexOf("tree.onclick = event => {")));
  const needsAt = onclick.indexOf('event.target.closest("[data-needs-person]")'), toggleAt = onclick.indexOf('event.target.closest("[data-toggle]")');
  assert.ok(needsAt > 0 && needsAt < toggleAt, "the count's click is answered before the head's toggle");
  assert.match(onclick.slice(needsAt, toggleAt), /event\.stopPropagation\(\);[\s\S]*setBuckets\(\["blocked"\]\);[\s\S]*return;\n  \}/, "through setBuckets, the sheet's own path, and returning before the toggle");
  console.log("#s940 needs-you count cases passed");
}
{
  const rows = new Map([["a", { id: "a", name: "A", hidden: true }], ["b", { id: "b", name: "B" }], ["c", { id: "c", name: "C" }], ["d", { id: "d", name: "D" }]]);
  const layout = { source: "claude-app", sections: [
    { id: "pinned", label: "Pinned", collapsed: false, entries: [{ id: "b", title: "Bee", children: [] }], groups: [] },
    { id: "g", label: "Planning", collapsed: true, entries: [{ id: "a", title: null, children: [{ id: "b", children: [] }, { id: "gone", title: "Gone away", children: [{ id: "c", children: [] }] }] }], groups: [] },
    { id: "empty", label: "Empty", entries: [{ id: "b", children: [] }], groups: [] },
    { id: "sessions", label: "Sessions", entries: [], groups: [{ id: "/w/x", label: "x", entries: [{ id: "d", children: [] }] }, { id: "/w/y", label: "y", entries: [] }] },
    { id: "projects", label: "Projects", entries: [], groups: [{ id: "p1", label: "github", collapsed: true, keep: true, entries: [] }] },
  ] };
  const { sections, placed } = arrangeSessions(layout, rows);
  assert.deepEqual(sections.map(s => s.id), ["pinned", "g", "sessions", "projects"], "a section the first entries emptied is not drawn");
  assert.deepEqual(sections[3].groups.map(g => [g.label, g.collapsed, g.nodes.length]), [["github", true, 0]], "a folder the app draws empty is kept, closed as the app has it");
  assert.equal(sections[0].nodes[0].title, "Bee", "the app's title rides on the node");
  assert.equal(sections[1].nodes[0].row, rows.get("a"), "a hidden row the app lists is still listed");
  assert.deepEqual(sections[1].nodes[0].children.map(n => n.id), ["gone"], "a repeat is dropped; an id with no row is kept");
  assert.equal(sections[1].nodes[0].children[0].row, null);
  assert.deepEqual(sections[1].nodes[0].children[0].children.map(n => n.id), ["c"], "nesting below an absent entry is kept");
  assert.ok(sections[1].collapsed, "collapsed as the app has it");
  assert.deepEqual(sections[2].groups.map(g => g.label), ["x"], "an empty group is not drawn");
  assert.deepEqual([...placed].sort(), ["a", "b", "c", "d", "gone"]);
  // The review of #s387: a headless worker is never listed (#s53), and a Herdr pane's row is the one
  // the monitor links to that pane, not the stale id its hook reported.
  const worker = { id: "w", name: "W", startedBy: "a" };
  const live = { id: "live", name: "Live", term: "herdr", target: "w1:p2", herdrSession: "work" };
  const withWorker = new Map([...rows, ["w", worker], ["live", live]]);
  const herdr = arrangeSessions({ sections: [{ id: "ws", entries: [{ id: "w", children: [] }, { id: "stale", pane: "work|w1:p2", children: [] }, { id: "d", pane: "work|w1:p9", children: [] }] }] }, withWorker, paneLookup(withWorker));
  assert.deepEqual(herdr.sections[0].nodes.map(n => n.id), ["live", "d"], "a worker is dropped; the pane's linked row replaces a stale id");
  assert.ok(!herdr.placed.has("w"));
  assert.equal(paneLookup(new Map([["x", { id: "x", term: "herdr", target: "w1:p1" }]])).get("default|w1:p1").id, "x", "the default server is named default");
  assert.deepEqual(arrangeSessions(null, rows).sections, []);
  assert.deepEqual(arrangeSessions({ sections: [{ id: "s", entries: [{ id: "" }, {}] }] }, rows).sections, [], "an entry with no id is skipped");
  assert.deepEqual(ARRANGE_SOURCES, ["claude-app", "codex-app", "herdr"], "the sources are the server's (layout.rs Source::ALL)");
  // A Codex row is named by its rollout; an app that names the bare session id still finds it, the
  // row is placed once whichever name an entry uses, and the node carries the row's own id.
  const uuid = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
  const codexRows = new Map([[`rollout-2026-11-06T01-02-03-${uuid}`, { id: `rollout-2026-11-06T01-02-03-${uuid}`, name: "cx" }]]);
  const lookup = rowLookup(codexRows);
  const aliased = arrangeSessions({ sections: [{ id: "s", entries: [{ id: uuid, children: [] }, { id: `rollout-2026-11-06T01-02-03-${uuid}`, children: [] }] }] }, lookup);
  assert.deepEqual(aliased.sections[0].nodes.map(n => n.id), [`rollout-2026-11-06T01-02-03-${uuid}`], "found by its session id, once");
  assert.ok(aliased.placed.has(`rollout-2026-11-06T01-02-03-${uuid}`), "placed under the row's own id, so it is not listed again under Not in");
  console.log("arranged list cases passed");
}
// #s387, the owner's hybrid: the app decides which sessions a section holds; the reader's own menu
// sorts them (as the app gave them, last updated, date created, name; either way) and groups them
// (the app's sub-heads, none, project, date, state), nested sessions staying under their parent.
{
  const node = (id, updated, created, name, project, state, children = []) => ({ id, row: { id }, title: name, children, f: { updated, created, project, state } });
  const facts = { updated: n => n.f.updated, created: n => n.f.created, name: n => n.title, project: n => n.f.project, state: n => n.f.state, now: new Date(2026, 10, 6, 12).getTime() / 1000 };
  const day = 86400, now = facts.now;
  const a = node("a", now - 60, 30, "beta", "web", "idle", [node("a1", now, 1, "kid", "web", "active")]);
  const b = node("b", now - 2 * day, 10, "Alpha", "api", "blocked");
  const c = node("c", now - 40 * day, 20, "gamma", "api", "active");
  const section = { id: "s", label: "S", collapsed: false, nodes: [a], groups: [{ id: "g", label: "G", collapsed: true, keep: true, nodes: [b, c] }] };
  const ids = s => [s.nodes.map(n => n.id), s.groups.map(g => [g.label, g.nodes.map(n => n.id)])];
  assert.deepEqual(ids(viewSection(section, undefined, facts)), [["a"], [["G", ["b", "c"]]]], "the default leaves the app's arrangement");
  assert.ok(viewSection(section, undefined, facts).groups[0].collapsed, "and its sub-heads as the app has them");
  assert.deepEqual(ids(viewSection(section, { sort: "name", descending: false }, facts)), [["a"], [["G", ["b", "c"]]]], "sorted inside the app's sub-heads");
  assert.deepEqual(ids(viewSection(section, { sort: "created", descending: true }, facts)), [["a"], [["G", ["c", "b"]]]]);
  assert.deepEqual(ids(viewSection(section, { group: "none", sort: "updated" }, facts)), [["a", "b", "c"], []], "one list, newest first");
  assert.deepEqual(ids(viewSection(section, { group: "none", sort: "updated", descending: false }, facts)), [["c", "b", "a"], []]);
  assert.deepEqual(viewSection(section, { group: "none", sort: "updated" }, facts).nodes[0].children.map(n => n.id), ["a1"], "a nested session stays under its parent");
  assert.deepEqual(ids(viewSection(section, { group: "project", sort: "name", descending: false }, facts)), [[], [["api", ["b", "c"]], ["web", ["a"]]]]);
  assert.deepEqual(ids(viewSection(section, { group: "date" }, facts)), [[], [["Today", ["a"]], ["Previous 7 days", ["b"]], ["Older", ["c"]]]], "date heads newest first");
  assert.deepEqual(ids(viewSection(section, { group: "state" }, facts)), [[], [["Active", ["c"]], ["Blocked", ["b"]], ["Idle", ["a"]]]]);
  assert.equal(dateGroup(now - day + 60, now), "Yesterday");
  assert.equal(dateGroup(0, now), "No date");
  assert.equal(DATE_GROUPS[0], "Today");
  assert.deepEqual(sectionView({ group: "nope", sort: "name", descending: false }), { group: "app", sort: "name", descending: false }, "an unknown choice falls back");
  assert.ok(isDefaultView({}) && !isDefaultView({ sort: "name" }));
  console.log("section view cases passed");
}
assert.match(listSource, /arrangeSessions\(layout, rowLookup\(indexState\.rows\), paneLookup\(indexState\.rows\)\)/, "the arranged list places rows through the tested functions");
// #s340: a Claude desktop side session nests under the family of the session that started it, in
// the tree and the flat list; one whose starter is left out stays a family of its own, a loop nests
// nothing, and a side session of a side session nests under that one.
{
  const fam = (id, extra = {}) => ({ key: id, rep: { id, ...extra }, members: [{ id, ...extra }], forks: [] });
  const fams = [
    fam("side", { sideOf: "starterFork" }),
    { key: "starter", rep: { id: "starter" }, members: [{ id: "starter" }, { id: "starterFork", family: "starter", isFork: true }], forks: [{ id: "starterFork" }] },
    fam("other"),
    fam("sideOfSide", { sideOf: "side" }),
    fam("orphan", { sideOf: "filteredAway" }),
    fam("loopA", { sideOf: "loopB" }),
    fam("loopB", { sideOf: "loopA" })
  ];
  const nested = nestSideSessions(fams);
  assert.deepEqual(nested.map(f => f.key), ["starter", "other", "orphan", "loopA", "loopB"], "a side session leaves the top level, nothing else moves");
  const starter = nested.find(f => f.key === "starter");
  assert.deepEqual(starter.sides.map(f => f.key), ["side"], "nested under the family holding its starter, a fork of it included");
  assert.deepEqual(starter.sides[0].sides.map(f => f.key), ["sideOfSide"], "a side session of a side session nests under that one");
  assert.ok(familyHolds(starter, "sideOfSide") && familyHolds(starter, "starterFork") && !familyHolds(starter, "other"));
  assert.deepEqual(nestSideSessions(fams.filter(f => f.key !== "starter")).map(f => f.key), ["side", "other", "orphan", "loopA", "loopB"], "a starter left out keeps its side session in the list");
  assert.deepEqual(nestSideSessions([]), []);
  // The review of #s340: the group takes its earliest member's place, so a side session above its
  // starter (active, or waiting on the person) lifts the starter with it; a starter in another
  // project nests nothing; only the representative's own `sideOf` counts.
  const order = nestSideSessions([fam("busySide", { sideOf: "old" }), fam("mid"), fam("old")]);
  assert.deepEqual(order.map(f => f.key), ["old", "mid"], "the group sits where its active side session was");
  assert.deepEqual(order[0].sides.map(f => f.key), ["busySide"]);
  const inProject = (f, id) => ({ ...f, project: { id } });
  const apart = nestSideSessions([inProject(fam("s1", { sideOf: "p1" }), "p:/a"), inProject(fam("p1"), "p:/b")]);
  assert.deepEqual(apart.map(f => [f.key, f.sides.length]), [["s1", 0], ["p1", 0]], "a starter in another project nests nothing");
  const forked = { key: "fam", rep: { id: "fam" }, members: [{ id: "fam" }, { id: "famFork", sideOf: "other", isFork: true }], forks: [{ id: "famFork" }] };
  assert.deepEqual(nestSideSessions([forked, fam("other")]).map(f => f.key), ["fam", "other"], "a fork naming a starter does not move its family");
  assert.equal(fams[1].sides, undefined, "the families given are not changed");
  console.log("side session cases passed");
}
assert.match(viewSource, /if \(target && turnsFollow\) revealInPane\(target\);/, "#s207: the Turns pane follows the current turn only while it is locked to the session");
// #s209 (the owner): the agents' marks are the vendors' own registry marks, drawn in one colour.
{
  const { agentLogo } = await import("../src/codex-ui/icons.js");
  for (const id of ["claude", "qoder", "qoderwork", "qwenwork"]) {
    const mark = agentLogo(id);
    assert.match(mark, /<path fill="currentColor" stroke="none" d="/, `${id}: a filled vendor path in the text's colour`);
    assert.doesNotMatch(mark, /#[0-9A-Fa-f]{3,6}\b/, `${id}: one colour, no brand colour of its own`);
  }
  assert.equal(agentLogo("qoderwork"), agentLogo("qoder"), "QoderWork wears its vendor's mark");
  assert.notEqual(agentLogo("qwenwork"), agentLogo("someone-new"), "Qwenwork has a mark of its own, not the fallback");
  assert.notEqual(agentLogo("qwenwork"), agentLogo("qoder"), "and not Qoder's");
  console.log("#s209 agent mark cases passed");
}
assert.match(productionCss, /\n:is\(#collapseBtn,#expandBtn\)\[data-flat\]\{display:none\}/, "flat, the group controls go: the list marks the two it places, since the head is outside its element (#s430 stage 3)");
assert.match(listSource, /const noGroups = \(flat && !grouped\) \|\| arranged;\n  for \(const control of \[collapseBtn, expandBtn\]\) control\.toggleAttribute\("data-flat", noGroups\);/, "…with the same verdict as its own sessions-flat, except that grouped by machine (#s561) the machines' heads still fold");
assert.equal((listSource.match(/\sdata-flat[\s>]/g) || []).length, 1, "data-flat is drawn on the One list by activity option alone, and only the two head glyphs outside the sheet are marked with it (#s664's landing: the fold rows wore it, and the cases' #sessionFilter [data-flat] found them first)");
assert.equal((listSource.match(/toggleAttribute\("data-flat"/g) || []).length, 1, "…and the script sets data-flat in one place, on the two head glyphs: the #s664 landing's red came from a second element marked with it as the list went flat");
// #s703 (Hong: "I'd put them to the right bottom, similar to the portrait mode"): held sideways on a wide phone
// the outline's panes open from the dock's pill, as upright; the column holds the sessions alone, its head the
// sidebar's own glyphs, Collapse all and Expand all among them.
assert.doesNotMatch(appSource, /columnSwitch|data-column-tab|columnPane/, "#s703: the wide phone's column has no switcher and borrows no pane");
assert.doesNotMatch(productionCss, /\.dock-pill \.phone-pane\{display:none\}/, "#s703: nothing takes the panes out of the dock's pill");
assert.doesNotMatch(productionCss, /#collapseBtn,#expandBtn\)\{display:none\}/, "#s703: nothing takes Collapse all and Expand all out of the column's head");
assert.match(appSource, /indexState\.selectedWasRow && !selectedRow\(\)\) sessionGone\(\)/, "a sub-agent child, never a list row, is not declared gone by the index poll");
assert.match(viewSource, /meta\?\.ancestors\?\.at\(-1\)/, "the parent control reads the last ancestor from the session's own meta");
assert.match(productionCss, /\.session-parent\.is-live\{display:inline-flex;/, "the reference parent control is shown by a production state, not by editing the shell");
console.log("sub-agent navigation cases passed");
assert.match(appSource, /const first = requested \|\| \[\.\.\.indexState\.rows\.values\(\)\]/, "a ?session= deep link to a non-row id (a sub-agent child) opens that id, not the first row");

// Scroll position across reloads (parity #6): following is the position; an anchor is a unit
// key plus its offset; anything else is not a memory at all.
{
  assert.equal(viewMemoryKey("s1"), "am-view:s1");
  // #s597: another server's session of the same id is remembered apart; the page's own keeps its key.
  assert.equal(viewMemoryKey("s1", ""), "am-view:s1");
  assert.equal(viewMemoryKey("s1", "/machine-b"), "am-view:/machine-b|s1");
  assert.notEqual(viewMemoryKey("s1", "app://d/tern"), viewMemoryKey("s1", "app://d/skua"));
  {
    const viewportText = readFileSync(new URL("../src/codex-ui/viewport.js", import.meta.url), "utf8");
    assert.equal((viewportText.match(/viewMemoryKey\(this\.session, backend\(\)\.base\)/g) || []).length, 2, "the viewport reads and writes the memory under the handle's base");
    assert.equal((viewportText.match(/viewMemoryKey\(/g) || []).length, 2, "and keys it nowhere else");
  }
  assert.deepEqual(parseViewMemory(serializeViewMemory({ following: true })), { following: true });
  assert.deepEqual(parseViewMemory(serializeViewMemory({ following: false, key: "user:b12", top: 17.6 })), { following: false, key: "user:b12", top: 18 }, "an anchor round-trips, rounded to the pixel");
  assert.equal(parseViewMemory(""), null); assert.equal(parseViewMemory("nope"), null); assert.equal(parseViewMemory('{"key":"","top":1}'), null); assert.equal(parseViewMemory('{"key":"x","top":"1"}'), null, "a non-numeric offset is rejected");
  assert.equal(parseViewMemory('{"following":false}'), null, "not following without an anchor is nothing to restore");
  assert.match(viewportSource, /beginSession\(session\)/, "the viewport reads the memory when a session opens");
  assert.match(viewportSource, /beginSession\(session\) \{\n(?:\s*\/\/[^\n]*\n)*\s*this\.remember\(\);\n\s*this\.session = session \|\| "";/, "#s667: the session being left keeps where the reader left it, saved before the switch (a glide past the intent window saved nothing)");
  assert.match(viewportSource, /if \(!this\.session \|\| this\.pending \|\| this\.pendingView\) return;/, "#s667's review: a session whose place or view choices are not applied yet is not written, so a switch away before its records land keeps its folds");
  assert.match(viewportSource, /addEventListener\("pagehide", \(\) => this\.remember\(\), \{ signal: this\.life\.signal \}\)/, "the last position is written on the way out");
  assert.match(viewportSource, /this\.state\.following = !this\.pending/, "a remembered anchor holds following off until it is applied, so the tail never flashes past");
  assert.match(viewSource, /viewport\.beginSession\(id\); recordStore\.open\(id\)/, "the memory is read before the stream starts");
  console.log("view memory cases passed");
}

// Reading controls (parity #7) and the raw toggle (parity #8).
{
  assert.deepEqual(parseReading(""), DEFAULT_READING); assert.deepEqual(parseReading("garbage"), DEFAULT_READING);
  assert.deepEqual(parseReading('{"size":"14.3","wrap":true,"wide":"yes"}'), { size: 14.5, wrap: true, wide: false, rawUser: false }, "size snaps to half steps; flags must be real booleans");
  assert.equal(clampSize(3), 8, "#45: the range is the classic page's, 8–16"); assert.equal(clampSize(99), 16); assert.equal(clampSize(undefined), 12);
  assert.deepEqual(readingVars({ size: 11, wide: true }), { "--code-size": "11px", "--measure": "1240px" });
  assert.deepEqual(readingVars(DEFAULT_READING), { "--code-size": "12px", "--measure": "820px" });
  const raw = rawTurnHtml({ kind: "user", body: [{ p: "md", h: "<p>x</p>" }] });
  assert.match(raw, /^<pre class="turn-raw">/); assert.ok(raw.includes("&lt;p&gt;x&lt;\/p&gt;") || raw.includes("&lt;p&gt;x&lt;/p&gt;"), "the raw record is escaped, never re-entered as markup");
  // #s429 stage 6: on the session view's own element, so a host gets them without the app's grid.
  assert.match(productionCss, /#sessionView\{--code-size:12px;--measure:820px\}/, "reading preferences are custom properties on the view's element");
  assert.doesNotMatch(productionCss, /#app\{[^}]*--(code-size|measure)/, "…and no longer on the app's grid");
  assert.match(viewSource, /for \(const \[name, value\] of Object\.entries\(readingVars\(prefs\)\)\) sessionView\.style\.setProperty\(name, value\);/, "applyReading writes them on the view's element");
  // #173: wrap is still a class on the app root, but its DOMAIN is now derived rather than
  // enumerated — every `pre` in the transcript, plus whatever carries the code marker. The old
  // pin named `.markdown pre`, one entry of the list this change deleted.
  assert.match(productionCss, /#sessionView\.wrap-code \.transcript pre,#sessionView\.wrap-code \[data-code\]/, "wrap reaches the transcript's pre elements and the code marker");
  // The contract's explicit DROP: `.transcript code` swept inline backtick code into a code
  // control, forcing pre-wrap on prose. Inline code has no line identity and is not a wrap surface.
  assert.doesNotMatch(productionCss, /wrap-code[^{]*\.transcript code/, "inline code is not a wrap surface");
  assert.match(readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8"), /if \(uiState\.readingChosen\) localStorage\.setItem\(READING_KEY, JSON\.stringify\(uiState\.reading\)\)/, "reading preferences persist with the other production preferences — once chosen (#45)");
  assert.match(viewSource, /recordState\.rawTurns\.clear\(\)/, "raw turns reset when a session opens");
  console.log("reading + raw cases passed");
}

// Keyboard (parity #11): one table, the classic keys, never while typing.
{
  const seen = new Set();
  for (const b of KEYMAP) { const id = `${b.key}|${!!b.shift}|${b.when}`; assert.ok(!seen.has(id), `bound twice: ${id}`); seen.add(id); }
  for (const key of ["/", "[", "]", "j", "k", "n", "N", "w", "-", "+", "=", " ", "ArrowDown", "ArrowUp"]) assert.ok(KEYMAP.some(b => b.key === key), `classic key ${JSON.stringify(key)} is bound`);
  const ev = (key, extra = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(resolveKey(ev("]"), "view").action, "turn-next");
  assert.equal(resolveKey(ev("]"), "list"), null, "view keys do not fire while the list has focus");
  // #s576: a Chinese keyboard's full-width brackets are the bracket keys, under the same rules.
  assert.equal(resolveKey(ev("\u3011"), "view").action, "turn-next", "】 steps to the next turn");
  assert.equal(resolveKey(ev("\u3010"), "view").action, "turn-prev", "【 steps to the previous turn");
  assert.equal(resolveKey(ev("\u3010"), "view", { tagName: "INPUT" }), null, "…never while typing");
  assert.equal(resolveKey(ev("\u3011"), "list"), null, "…and not while the list has focus");
  assert.equal(resolveKey(ev("\u3011"), "view", { tagName: "DIV", closest: sel => (sel === "[data-guest-keys]" ? {} : null) }), null, "…nor inside a guest");
  for (const mod of ["metaKey", "ctrlKey", "altKey"]) assert.equal(resolveKey(ev("\u3011", { [mod]: true }), "view"), null, `…nor with ${mod} held`);
  for (const b of KEYMAP) assert.ok(!["\u3010", "\u3011"].includes(b.key), "no binding names a full-width bracket itself");
  assert.equal(hintFor("turn-next"), "]", "the hint still names the bracket key");
  assert.equal(resolveKey(ev("ArrowDown"), "list").action, "list-next");
  assert.equal(resolveKey(ev("ArrowDown"), "view"), null, "arrow keys are the list's alone");
  assert.equal(resolveKey(ev("/"), "list").action, "search", "search works from anywhere");
  assert.equal(resolveKey(ev(" "), "view").action, "page-down"); assert.equal(resolveKey(ev(" ", { shiftKey: true }), "view").action, "page-up");
  assert.equal(resolveKey(ev(" "), "view", { tagName: "BUTTON" }), null, "Space on a button is the button's");
  assert.equal(resolveKey(ev("j"), "view", { tagName: "INPUT" }), null, "never while typing");
  assert.equal(resolveKey(ev("j"), "view", { tagName: "DIV", isContentEditable: true }), null);
  assert.equal(resolveKey(ev("k", { metaKey: true }), "view"), null, "platform shortcuts pass through");
  assert.ok(isEditable({ tagName: "TEXTAREA" }) && !isEditable({ tagName: "DIV" }));
  // #270: inside a guest the page mounted (mdrev's viewer, marked `data-guest-keys`), every key is
  // the guest's — `n` must not step the transcript's search while it steps mdrev's changes, and the
  // "any" bindings (`/`, `\\`, `o`) are no exception, which is why this is not a context value.
  const inside = { tagName: "DIV", closest: sel => (sel === "[data-guest-keys]" ? {} : null) };
  const outside = { tagName: "DIV", closest: () => null };
  assert.ok(inGuest(inside) && !inGuest(outside) && !inGuest(null) && !inGuest({ tagName: "DIV" }));
  for (const k of ["n", "[", "]", "j"]) assert.equal(resolveKey(ev(k), "view", inside), null, `${k} inside a guest is the guest's`);
  assert.equal(resolveKey(ev("/"), "view", inside), null, "…including an \"any\" binding");
  assert.equal(resolveKey(ev("n"), "view", outside).action, "hit-next", "outside it the shell keeps its keys");
  // #s509 (Hong on #s508): ⌘F, Ctrl+F off Apple platforms, opens the session's search — the command
  // key alone, and from a text field only inside `[data-command-keys]` (the compose box), so the
  // search field's own press, and every other field's, is the browser's find.
  const cmd = (key, extra = {}) => ev(key, { [COMMAND_KEY]: true, ...extra });
  const otherMod = COMMAND_KEY === "metaKey" ? "ctrlKey" : "metaKey";
  assert.equal(resolveKey(cmd("f"), "view").action, "search", "the command key and F open the session search");
  assert.equal(resolveKey(cmd("F"), "list").action, "search", "…with Caps Lock on, and from the list");
  assert.equal(resolveKey(ev("f"), "view"), null, "F alone is no key");
  for (const extra of [{ shiftKey: true }, { altKey: true }, { [otherMod]: true }]) assert.equal(resolveKey(cmd("f", extra), "view"), null, `with ${Object.keys(extra)[0]} held too it is the browser's`);
  assert.equal(resolveKey(ev("f", { [otherMod]: true }), "view"), null, "the other modifier is not the command key (Ctrl+F in a Mac's field moves the caret)");
  assert.equal(resolveKey(cmd("k"), "view"), null, "⌘K stays the shell's own");
  const searchField = { tagName: "INPUT", closest: () => null };
  assert.equal(resolveKey(cmd("f"), "view", searchField), null, "in the search field the second press is the browser's");
  const composeField = { tagName: "TEXTAREA", closest: sel => (sel === "[data-command-keys]" ? {} : null) };
  assert.equal(resolveKey(cmd("f"), "view", composeField).action, "search", "from the compose box it opens the session search");
  for (const k of ["/", "j", "n"]) assert.equal(resolveKey(ev(k), "view", composeField), null, `${k} in the compose box is typing`);
  assert.equal(resolveKey(cmd("f"), "view", inside), null, "inside a guest it is the guest's");
  assert.match(hintFor("search"), /^\/ or (⌘F|Ctrl\+F)$/, "the hint names both keys");
  assert.equal(hintFor("search", { command: false }), "/", "without the command binding's, the hint is / alone");
  assert.equal(hintFor("turn-next", { command: false }), "]", "an action with no command binding keeps its hint");
  assert.match(viewSource, /const searchHint = \(\) => \{ const input = byId\("transcriptSearchInput"\); input\.dataset\.hint = input\.placeholder = `Search this session  \( \$\{hintFor\("search", \{ command: !phoneSearch\.matches \}\)\} \)`; fitSearchField\(\); \};\nsearchHint\(\);\nphoneSearch\.addEventListener\("change", searchHint, \{ signal \}\);/, "a phone's search box names / alone, again as the view crosses the breakpoint");
  // #s516: a phone's open box, empty, fills its room and shows its placeholder from the start: the
  // whole hint where it fits, else the first shorter text that does; refitted whenever the strip's
  // room changes (the magnifier gives way, the keyboard, a pane), through the view's own observer.
  assert.match(viewSource, /const SEARCH_PLACEHOLDERS = \["Search this session", "Search"\];/, "the shorter texts, longest first");
  assert.match(viewSource, /setAttr\(input, "placeholder", \[hint, \.\.\.SEARCH_PLACEHOLDERS\]\.find\(fits\) \|\| SEARCH_PLACEHOLDERS\[SEARCH_PLACEHOLDERS\.length - 1\]\);\n    input\.style\.width = `\$\{room\}px`;\n    searchField\.scrollLeft = chips \? searchField\.scrollWidth : 0;/, "an empty field fills its room, from its start");
  // At once in a phone's open box, which follows the keyboard; elsewhere at the next frame, since that
  // fit writes the cluster's floor and the heading's classes, above the field in the page, and a write
  // there inside the delivery raised a "ResizeObserver loop" error event a host's page receives (#s624).
  assert.match(viewSource, /\nlet searchFitFrame = 0;\nconst searchFit = new ResizeObserver\(\(\) => \{\n  if \(viewRoot\.\$\("\.header-searchbox"\)\?\.classList\.contains\("phone-open"\)\) \{ fitSearchField\(\); return; \}\n  if \(!searchFitFrame\) searchFitFrame = requestAnimationFrame\(\(\) => \{ searchFitFrame = 0; fitSearchField\(\); \}\);\n\}\);\nsearchFit\.observe\(searchField\);\n/, "the field is fitted again as the strip's room changes: at once in a phone's open box, at the next frame elsewhere");
  // And as the bar's room changes with no window resize (the pane opening, its drag): a floor fitted
  // to the old room held the box past the session's column (#s520, train2's review).
  assert.match(viewSource, /\nconst searchBar = viewRoot\.\$\("\.workspace>\.topbar"\);\nif \(searchBar\) searchFit\.observe\(searchBar\);\n/, "the field is fitted again as the bar's room changes");
  assert.match(viewSource, /byId\("composer"\)\.dataset\.commandKeys = "";/, "the view marks its compose box");
  // ENGAGEMENT: a click on a guest's prose leaves the focus on <body>, so the keydown's target is
  // <body> — and the key is still the guest's until the reader clicks elsewhere. bindKeymap tracks
  // the last mousedown/focusin exactly as mdrev's own key scope does.
  {
    const handlers = {};
    const root = { addEventListener: (type, fn) => { handlers[type] = fn; } };
    const fired = [];
    bindKeymap(root, () => "view", action => { fired.push(action); });
    const body = { tagName: "BODY", closest: () => null };
    const key = k => { const e = { ...ev(k), target: body, preventDefault() {} }; handlers.keydown(e); };
    key("\\"); assert.deepEqual(fired, ["sidebar-toggle"], "nothing engaged: the shell's key");
    handlers.mousedown({ target: { tagName: "P", closest: sel => (sel === "[data-guest-keys]" ? { isConnected: true } : null) } });
    key("\\"); key("n"); assert.deepEqual(fired, ["sidebar-toggle"], "engaged with the guest: its keys, even on <body>");
    handlers.mousedown({ target: body });
    key("n"); assert.deepEqual(fired, ["sidebar-toggle", "hit-next"], "a click elsewhere ends it");
  }
  // What the preview pane hands to mdrev: Markdown, by name.
  for (const name of ["README.md", "notes.MARKDOWN", "a.mdown", "b.mkd"]) assert.ok(isMarkdownName(name), name);
  for (const name of ["page.html", "md", "README", "x.mdx", "", null]) assert.ok(!isMarkdownName(name), String(name));
  // #271: a tab of its own is addressed by exactly the facts the pane mounted with, plus the range
  // the reader chose — and reads them back unchanged, whatever a path or a revision spells.
  const trip = place => { const href = standaloneHref(place); assert.ok(href.startsWith("/markdown?"), href); return standaloneFacts(href.slice(href.indexOf("?"))); };
  const local = { root: "/Users/x/a b/repo", path: "docs/Notes & plans #1.md", cap: "c".repeat(64) };
  assert.deepEqual(trip({ ...local, range: null }), { ...local, range: null }, "a plain read carries no range");
  assert.deepEqual(trip({ ...local, range: { from: "abc123", to: "WORKTREE", since: null } }), { ...local, range: { from: "abc123" } }, "as it stands is the default, never spelled");
  assert.deepEqual(trip({ ...local, range: { from: "EMPTY", to: "def456" } }), { ...local, range: { from: "EMPTY", to: "def456" } }, "before the first revision, to a revision");
  assert.deepEqual(trip({ ...local, range: { from: "abc123", to: "WORKTREE", since: "1w" } }), { ...local, range: { from: "abc123", since: "1w" } }, "a time window keeps its window");
  assert.deepEqual(trip({ ...local, range: { from: null, to: "def456" } }), { ...local, range: { from: null, to: "def456" } }, "a plain read AT a revision — what mdrev reports for a pick in clean mode — is still a range");
  assert.deepEqual(trip({ root: "held", path: "0123456789abcdef/NOTES.md", cap: "d".repeat(64), range: null }), { root: "held", path: "0123456789abcdef/NOTES.md", cap: "d".repeat(64), range: null }, "held text, by the path the store gave it");
  // #s433: a tab of its own reads what to show from its address, the transcript first, then a
  // document, then an image, so every address the monitor's `/markdown` and `/image` tabs were opened
  // with still lands on the one page that serves them now.
  assert.equal(detachedKind("?session=s1&root=held&path=a.md"), "session", "a session's address names its transcript");
  assert.equal(detachedKind(standaloneHref({ root: "held", path: "0123/NOTES.md", cap: "d".repeat(64) }).split("?")[1]), "markdown", "a document's, as the pane writes it");
  assert.equal(detachedKind("name=a.png&path=%2Fx%2Fa.png&sig=s"), "image", "an offered image file's");
  assert.equal(detachedKind("?name=a.png&held=am-image%3Ak"), "image", "an embedded image's copy");
  assert.equal(detachedKind("?root=&path=shot.png"), "markdown", "an empty root is still a document's address, whose tab says it names none");
  assert.equal(detachedKind(""), "none", "an address that names nothing");
  assert.deepEqual([...DETACHED_OPTIONS], ["backend", "theme", "address", "assets", "frame"]);
  {
    const element = { nodeType: 1, id: "", childNodes: [], dataset: {} };
    assert.throws(() => mountDetached(element, { detachTo: "/x" }), /takes no option named detachTo/, "an option it does not take is refused");
    // #s817: the native app's two, refused unless they are what the view takes.
    assert.throws(() => mountDetached(element, { assets: { mdrev: "/app" } }), /mountDetached takes its assets/, "assets that are not the three members are refused");
    assert.throws(() => mountDetached(element, { frame: "/frame" }), /mountDetached takes its frame as a function/, "a frame that is not a function is refused");
    assert.throws(() => mountDetached({ ...element, id: "pane" }, {}), /no id or the id detachedView/, "an element with another id is refused");
    assert.throws(() => mountDetached(element, { theme: "blue" }), /theme/, "a theme it does not know is refused");
  }
  // The app opens the transcript's tab at `/detached` and a document's or an image's where it opened
  // before (`/markdown`, `/image`), all one page: the server's own, the `href` the view hands it.
  assert.match(appSource, /detachTo:\s*\(\s*\{\s*href\s*\}\s*\)\s*=>\s*href\s*,/, "the app opens each tab at the server's own page");
  assert.match(viewSource, /return\s+backend\(\)\.url\(\s*`\/detached\?\$\{query\}`\s*\)/, "the server's own transcript tab is /detached");
  assert.deepEqual(standaloneFacts(""), { root: "", path: "", cap: "", range: null }, "an empty address names nothing");
  assert.equal(hintFor("hit-prev"), "N"); assert.equal(hintFor("page-up"), "⇧Space"); assert.equal(hintFor("nope"), "");
  assert.match(appSource, /bindKeymap\(document, /, "the shell binds the keymap once, at the document");
  assert.match(viewSource, /viewport\.pageBy\(direction, \{ intent: true \}\)/, "key-driven scrolling counts as the reader's own, so following releases instead of snapping back — through the engine, stamped where the old code stamped (#196 stage 4)");
  console.log("keymap cases passed");
}

// Seam (a) (#43): the shared predicates — clustering, the hidden filter, the hide/restore
// action and its query. The classic rail and the v2 splice that also read them went with the
// classic view (#s98).
{
  assert.equal(familyKey({ id: "q1", agent: "qoderwork", name: "Plan the thing (Fork)" }), "t:Plan the thing", "QoderWork clusters by title, the rail's #153 rule");
  assert.equal(familyKey({ id: "q2", agent: "QoderWork", name: "  ", family: "root" }), "root", "an empty title falls back to the family root");
  assert.equal(familyKey({ id: "c1", agent: "claude", name: "Anything (Fork)", family: "c0" }), "c0", "other agents use the server's family");
  assert.equal(familyKey({ id: "c2", agent: "claude" }), "c2", "a row without a family is its own");
  const titled = families([
    { id: "q1", agent: "qoderwork", name: "Plan (Fork)", isFork: true, activityTs: 5 },
    { id: "q0", agent: "qoderwork", name: "Plan", activityTs: 3 }
  ]);
  assert.equal(titled.length, 1, "one family under the title");
  assert.equal(titled[0].rep.id, "q0", "the root represents it");
  assert.equal(titled[0].latest, 5, "the family's age is its newest member's");
  assert.equal(rowVisible({ hidden: true }), false);
  assert.equal(rowVisible({ hidden: true }, { showHidden: true }), true);
  assert.equal(rowVisible({ id: "a" }, { attention: true, needs: r => r.id === "b" }), false);
  assert.equal(groupVisible({ hidden: true }), false);
  assert.equal(groupVisible({ hidden: true }, { showHidden: true }), true);
  assert.equal(groupVisible({}), true);
  console.log("seam (a) cases passed");
}

// Seam (f) (#44): one state-label table. Every reason claude-replay-engine's StateReason
// emits is worded once; the app shell's chip/status and the rail's tooltip read that word.
{
  // `failed` joined in #249: a turn the API killed, as against `error`, a turn that ran a tool
  // that failed and then ended anyway.
  const engineReasons = ["exited", "exited-mid-work", "question", "plan-approval", "queued-prompt", "tool", "background-work", "thinking", "permission", "ended-question", "error", "failed", "done", "starting", "stalled", "fleet", "quiet"];
  assert.deepEqual([...REASONS].sort(), [...engineReasons].sort(), "the table lists exactly the engine's reasons (StateReason::as_str)");
  for (const reason of engineReasons) {
    const { label } = displayState({ agentState: "idle", stateReason: reason });
    assert.ok(label && label !== reason, `${reason} has wording`);
  }
  assert.deepEqual(displayState({ state: "growing" }), { state: "busy", reason: "growing", label: "Running" }, "legacy growing reads as busy");
  assert.deepEqual(displayState({ state: "finished" }), { state: "idle", reason: "exited", label: "Done" }, "legacy finished reads as exited");
  assert.equal(displayState({ agentState: "wait", stateReason: "permission" }).label, "Awaiting permission");
  assert.equal(needsPerson({ agentState: "wait", stateReason: "permission" }), true);
  assert.equal(needsPerson({ agentState: "idle", stateReason: "stalled" }), true);
  assert.equal(needsPerson({ agentState: "busy", stateReason: "tool" }), false);
  // #249 — a turn the API killed DIED; it did not finish, so it needs a person. Before the
  // signal existed it fell through to `done` and sat in the idle bucket saying it had finished.
  assert.equal(needsPerson({ agentState: "idle", stateReason: "failed" }), true);
  // #252 — a session whose workflow fleet is still running is ACTIVE, not idle and certainly
  // not blocked: nothing is waiting on a person, the work is happening in the members' own
  // transcripts. Before the signal existed this read `done`, or `stalled` once it aged — and
  // `stalled` is the blocked bucket, so a healthy fleet would have cried wolf there.
  assert.equal(sessionBucket({ agentState: "busy", stateReason: "fleet" }), "active");
  assert.equal(needsPerson({ agentState: "busy", stateReason: "fleet" }), false);
  // #s1226 (Hong's choice on #s1225): a session that waits for its own background commands or
  // helpers says so, and nobody has to act. Its dot keeps the word every busy row's has.
  const backgroundWork = { agentState: "busy", stateReason: "background-work", stateDetail: "" };
  assert.equal(displayState(backgroundWork).label, "Waiting on background work");
  assert.equal(sessionBucket(backgroundWork), "active");
  assert.equal(needsPerson(backgroundWork), false);
  assert.deepEqual(denoteState(backgroundWork), { label: "Running", tone: "busy" });
  // #s1286 (Hong's choice on #s1283): a session that may be working, stopped or stuck, and nobody can
  // tell, says when it last wrote. It is idle, needs nobody and lights no head, and its unfinished turn
  // is never marked as a new result, read or not.
  {
    const at = Date.parse("2026-12-26T12:00:00Z") / 1000;
    const quiet = { agentState: "idle", stateReason: "quiet", stateDetail: "", lastRecordAt: "2026-12-26T12:00:00Z", activityTs: at };
    const says = (minutes, row = quiet) => displayState(row, at + minutes * 60).label;
    assert.deepEqual([12, 12.99, 59.99, 60, 119, 120, 1439, 1440, 2879, 2880].map(m => says(m)), [
      "Last updated 12 min ago", "Last updated 12 min ago", "Last updated 59 min ago", "Last updated 1 hour ago", "Last updated 1 hour ago",
      "Last updated 2 hours ago", "Last updated 23 hours ago", "Last updated 1 day ago", "Last updated 1 day ago", "Last updated 2 days ago"
    ]);
    for (const [why, minutes, row] of [
      ["no time", 12, { ...quiet, lastRecordAt: null }],
      ["a field that is absent", 12, { agentState: "idle", stateReason: "quiet" }],
      ["a time that can't be read", 12, { ...quiet, lastRecordAt: "yesterday" }],
      ["another machine's clock, ahead", -3, quiet]
    ]) assert.equal(says(minutes, row), "Last updated a while ago", why);
    assert.match(displayState({ ...quiet, lastRecordAt: new Date(Date.now() - 12.5 * 60000).toISOString() }).label, /^Last updated 12 min ago$/, "counted from the clock when no time is given");
    assert.deepEqual([sessionBucket(quiet), needsPerson(quiet), needsYou([quiet])], ["idle", false, null]);
    assert.deepEqual([denoteState(quiet, 0), denoteState(quiet, at + 1)], [null, null]);
  }
  // #s1227: a row's hover joins only what is there. The list's own function, run over stubs of the
  // machine it asks about: a state with no detail ends in its words, and one with a detail, or on a
  // machine that does not answer, reads as it always did.
  {
    const at = listSource.indexOf("function rowHover(row) {");
    assert.ok(at >= 0, "the list names a row's hover");
    assert.match(listSource, /data-session="\$\{escapeText\(row\.id\)\}" title="\$\{escapeText\(rowHover\(row\)\)\}">/, "and a row draws it, escaped");
    const hover = new Function("displayState", "machineStale", "machineState", "machineWords", `${listSource.slice(at, listSource.indexOf("\n}\n", at) + 2)}\nreturn rowHover;`)(
      displayState, key => key === "mini", key => ({ machine: key }), entry => `${entry.machine} · last seen 5 min ago`);
    assert.equal(hover({ ...backgroundWork, machine: "studio" }), "Waiting on background work");
    assert.equal(hover({ agentState: "busy", stateReason: "thinking" }), "Thinking", "a detail that is absent, as one that is empty");
    assert.equal(hover({ agentState: "busy", stateReason: "tool", stateDetail: "Bash", machine: "studio" }), "Running a tool · Bash");
    assert.equal(hover({ agentState: "busy", stateReason: "tool", stateDetail: "Bash", machine: "mini" }), "mini · last seen 5 min ago · Running a tool · Bash");
    assert.equal(hover({ ...backgroundWork, machine: "mini" }), "mini · last seen 5 min ago · Waiting on background work");
  }
  assert.equal(sessionBucket({ agentState: "idle", stateReason: "failed" }), "blocked");
  assert.equal(sessionBucket({ agentState: "idle", stateReason: "done" }), "idle", "…and a turn that really finished is still idle");
  // Two different failures, two different words: `error` is a turn that ran a tool that failed
  // and ended anyway; `failed` is a turn that stopped because it died.
  assert.notEqual(
    displayState({ agentState: "idle", stateReason: "failed" }).label,
    displayState({ agentState: "idle", stateReason: "error" }).label,
    "a failed TURN and a failed TOOL must not read the same"
  );
  assert.deepEqual(denoteState({ agentState: "busy", stateReason: "tool" }), { label: "Running", tone: "busy" });
  assert.deepEqual(denoteState({ agentState: "wait", stateReason: "question", stateConfidence: "inferred" }), { label: "Awaiting an answer", tone: "wait inferred" });
  assert.deepEqual(denoteState({ agentState: "idle", stateReason: "ended-question" }), { label: "Awaiting reply", tone: "attention" });
  assert.deepEqual(denoteState({ agentState: "idle", stateReason: "exited-mid-work" }), { label: "Exited abnormally", tone: "danger" });
  assert.deepEqual(denoteState({ agentState: "idle", stateReason: "failed", activityTs: 10 }, 5), { label: "Turn failed", tone: "danger" }, "#s1024: a turn the API killed is a failure, never the green New result");
  // #s1024: no reason in the blocked bucket is ever drawn as a New result, whatever the read mark.
  for (const reason of REASONS.filter(r => REASON_BUCKETS[r] === "blocked")) {
    const tone = denoteState({ agentState: "idle", stateReason: reason, activityTs: 10 }, 5)?.tone;
    assert.ok(tone && tone !== "unread", `a blocked row (${reason}) is marked, and not as a New result: ${tone}`);
  }
  assert.deepEqual(denoteState({ agentState: "idle", stateReason: "exited", activityTs: 10 }, 5), { label: "New result", tone: "unread" });
  assert.equal(denoteState({ agentState: "idle", stateReason: "exited", activityTs: 10 }, 10), null, "read rows carry no marker");
  for (const source of [appSource, listSource]) assert.match(source, /from "\.\/shared\/state-labels\.js"/, "the shell imports the shared table");
  assert.doesNotMatch(shellSource, /const labels = \{ busy:/, "the shell keeps no label table of its own");
  console.log("seam (f) cases passed");
}

// #202: the three STATE buckets — active / blocked / idle — are a PARTITION of the tracker's
// vocabulary and "needs attention" is the blocked bucket by one definition; the session
// filter's three checkboxes — Active recently / Blocked / Idle — COVER the rows (recent and
// blocked overlap by design), the tree filters by them, and the control's words are the
// predicate's.
{
  for (const reason of REASONS) {
    const bucket = REASON_BUCKETS[reason];
    assert.ok(BUCKETS.includes(bucket), `${reason} is in exactly one bucket (${bucket})`);
    assert.equal(sessionBucket({ agentState: "idle", stateReason: reason }), bucket, `${reason} sorts by its reason`);
    assert.equal(needsPerson({ agentState: "idle", stateReason: reason }), bucket === "blocked", `${reason}: needs attention iff blocked`);
  }
  assert.deepEqual(REASONS.filter(r => REASON_BUCKETS[r] === "blocked").sort(), ["ended-question", "error", "exited-mid-work", "failed", "permission", "plan-approval", "question", "stalled"], "blocked = the wait reasons and the idle reasons that cut the agent's work short");
  assert.deepEqual(REASONS.filter(r => REASON_BUCKETS[r] === "idle").sort(), ["done", "exited", "quiet"], "idle = finished with nothing owed — a turn that ended with an answer is idle, not blocked — or gone quiet, which asks for nobody");
  assert.deepEqual(REASONS.filter(r => REASON_BUCKETS[r] === "active").sort(), ["background-work", "fleet", "queued-prompt", "starting", "thinking", "tool"], "active = busy");
  assert.equal(sessionBucket({ agentState: "wait", stateReason: "never-heard-of" }), "blocked", "an unknown wait reason still blocks");
  assert.equal(sessionBucket({ agentState: "busy", stateReason: "never-heard-of" }), "active");
  assert.equal(sessionBucket({ state: "growing" }), "active", "legacy growing is active");
  assert.equal(sessionBucket({ state: "finished" }), "idle", "legacy finished is idle");
  assert.equal(sessionBucket({ state: "idle" }), "idle");
  // The filter's buckets: recent is six hours of activity or busy now, blocked is needsPerson,
  // idle is neither; a row may be in two.
  assert.equal(RECENT_SECS, 6 * 3600, "six hours, the owner's word (#s253)");
  assert.deepEqual(FILTER_BUCKETS, ["recent", "blocked", "idle"]);
  assert.deepEqual(FILTER_LABELS, { recent: "Active in the last 6 hours", blocked: "Blocked", idle: "Idle" });
  const now = 1_000_000, fresh = now - 60, stale = now - RECENT_SECS - 3600;
  assert.deepEqual(sessionFilterBuckets({ agentState: "busy", stateReason: "tool", activityTs: stale }, now), ["recent"], "busy is recent whatever its clock says");
  assert.deepEqual(sessionFilterBuckets({ agentState: "idle", stateReason: "done", activityTs: fresh }, now), ["recent"], "recent activity is recent");
  assert.deepEqual(sessionFilterBuckets({ agentState: "wait", stateReason: "question", activityTs: fresh }, now), ["recent", "blocked"], "a fresh wait is both");
  assert.deepEqual(sessionFilterBuckets({ agentState: "idle", stateReason: "stalled", activityTs: stale }, now), ["blocked"], "an old stall is blocked only");
  assert.deepEqual(sessionFilterBuckets({ agentState: "idle", stateReason: "done", activityTs: stale }, now), ["idle"], "an old answer is idle");
  assert.deepEqual(sessionFilterBuckets({ agentState: "idle", stateReason: "exited" }, now), ["idle"], "no clock at all is idle");
  assert.deepEqual(sessionFilterBuckets({ agentState: "idle", stateReason: "done", activityTs: now - RECENT_SECS - 1 }, now), ["idle"], "six hours is a boundary");
  const rows = [{ id: "b", agentState: "wait", stateReason: "question", activityTs: fresh }, { id: "a", agentState: "busy", stateReason: "tool", activityTs: fresh }, { id: "i", agentState: "idle", stateReason: "done", activityTs: stale }, { id: "s", agentState: "idle", stateReason: "stalled", activityTs: stale }];
  const agents = groupSessions([{ label: "p", rows }]);
  const ids = tree => tree.flatMap(a => a.projects.flatMap(p => p.rows.map(r => r.id)));
  const bucketsOf = r => sessionFilterBuckets(r, now);
  assert.deepEqual(ids(visibleTree(agents, { buckets: new Set(["blocked"]), bucketsOf })), ["b", "s"], "the blocked bucket alone — fresh and old");
  assert.deepEqual(ids(visibleTree(agents, { buckets: new Set(["recent"]), bucketsOf })), ["b", "a"], "recent — the blocked one among them");
  assert.deepEqual(ids(visibleTree(agents, { buckets: new Set(["recent", "idle"]), bucketsOf })), ["b", "a", "i"], "two buckets");
  assert.deepEqual(ids(visibleTree(agents, { buckets: null, bucketsOf })), ["b", "a", "i", "s"], "no bucket set means every row");
  assert.deepEqual(ids(visibleTree(agents, { buckets: new Set(), bucketsOf })), [], "an empty set shows nothing — a control never offers it");
  assert.deepEqual(ids(visibleTree(agents, { attention: true, needs: needsPerson })), ["b", "s"], "the attention filter (the classic API) is the blocked bucket");
  // The control, the owner's shape: the glyph in the head-actions row before the sidebar
  // collapse (Expand every group is inserted after Collapse every group, so the order reads
  // theme · collapse · expand · filter · sidebar), the sheet under the sidebar's head, three
  // checkboxes and Include hidden, no All (Everything in the head is the way back, and it
  // leaves Include hidden alone), the demo's two controls removed, the set never empty and
  // remembered with every bucket by default.
  // Since #s430 stage 3 the list builds them and the app places them (`place`): the controls as one
  // fragment before the sidebar collapse, the sheet appended to the head.
  assert.match(listSource, /^controls\.append\(collapseBtn, expandBtn\);\nif \(hasSheet\) controls\.append\(filterBtn\);$/m, "the glyph follows Expand every group, which follows Collapse every group (one strip since stage 4)…");
  assert.match(listSource, /^  options\.place\("controls", controls\);$/m, "…placed by the host as one");
  assert.match(appSource, /^  if \(part === "controls"\) page\.byId\("sidebarCollapse"\)\.before\(listControls = node\);$/m, "…before the sidebar collapse");
  assert.match(listSource, /filterBtn\.className = "iconbtn session-filter"/, "…as an iconbtn like its neighbours");
  assert.match(listSource, /^  if \(hasSheet\) options\.place\("sheet", filterSheet\);$/m, "the sheet is placed by the host…");
  assert.match(appSource, /^  else if \(part === "sheet"\) page\.\$\("#app>\.sidebar>\.side-head"\)\.append\(listSheet = node\);$/m, "…under the sidebar's head");
  // #s705: in the drawer the head is one row, and the strip and the sheet move to the row over the
  // list; anywhere else they go back where the list placed them.
  assert.match(appSource, /^  const oneRow = app\.classList\.contains\("app-drawer"\) && !wideScreen\.matches;$/m, "#s705: the drawer's head is one row, but on a wide phone's column");
  assert.match(appSource, /^    if \(listControls && listControls\.parentNode === page\.byId\("sidebarCollapse"\)\.parentNode\) sideListHead\.append\(listControls\);$/m, "#s705: …the strip in the row over the list, from its home");
  assert.match(appSource, /^    if \(listSheet && listSheet\.parentNode === page\.\$\("#app>\.sidebar>\.side-head"\)\) sideListHead\.append\(listSheet\);$/m, "#s705: …and the sheet, from its home: a sheet the rail's flyout holds is the flyout's");
  assert.match(appSource, /^  listHandle\.compact\(app\.classList\.contains\("sidebar-off"\)\);\n(?:  \/\/.*\n)*  placeDrawerHead\(\);$/m, "#s705: the head is laid out once the rail's flyout has closed");
  assert.match(appSource, /^  if \(listControls\?\.parentNode === sideListHead\) page\.byId\("sidebarCollapse"\)\.before\(listControls\);$/m, "#s705: …and back before the sidebar collapse elsewhere");
  assert.match(appSource, /^page\.byId\("sessionList"\)\.before\(sideListHead\);$/m, "#s705: the row sits right above the session list");
  // #s701: the nav's rows fold as the list scrolls down and come back on the way up, only in the drawer
  // and a wide phone's column, never writing the list's offset.
  assert.match(appSource, /^  if \(!app\.classList\.contains\("app-drawer"\)\) navAway\(false\);$/m, "#s701: the rows come back outside the drawer and the column");
  assert.match(appSource, /^  if \(navRun >= NAV_AWAY_AFTER && room > sideNav\.offsetHeight \+ NAV_AWAY_AFTER\) navAway\(true\);$/m, "#s701: a fold waits for the scroll to go on, where the list has more to show than the rows' room");
  assert.match(appSource, /^  if \(!seen \|\| seen\.height !== height \|\| performance\.now\(\) < navQuietUntil\) return;$/m, "#s701: a scroll that comes with a new height of the list's box, or inside the fold's glide, is not the reader's");
  assert.match(appSource, /^  const top = Math\.min\(Math\.max\(scroller\.scrollTop, 0\), Math\.max\(room, 0\)\), seen = navSeen\.get\(scroller\);$/m, "#s701: iOS's bounce past either end reads as the end");
  assert.match(appSource, /^    if \(open\) navAway\(false\);$/m, "#s701: the rows come back as the drawer opens");
  assert.equal((appSource.match(/^    if \(open\) navAway\(false\);$/gm) || []).length, 2, "#s701: …and as a wide phone's column is shown again");
  const navBlock = appSource.slice(appSource.indexOf("// #s701 (the owner"), appSource.indexOf("}).observe(listSheet, { attributes: true, attributeFilter: [\"hidden\"] });", appSource.indexOf("// #s701 (the owner")));
  assert.ok(navBlock.includes("function navAway(away, instant = false)") && navBlock.includes("const SHEET_ROOM = 240;"), "#s701: the quick return's block is found, the filter's sheet's part with it");
  assert.match(appSource, /^  if \(listSheet && !listSheet\.hidden\) return;\n  if \(scroller\.scrollTop <= 0\) return navAway\(false\);$/m, "#s705: while the filter's sheet is open the rows stay as they are, at the list's top too");
  assert.match(appSource, /^  navAway\(true, true\);$/m, "#s705: where the room below its row is short, the rows step aside at once as the sheet opens");
  assert.match(appSource, /^  if \(navForSheet \|\| atTop\) navAway\(false\);$/m, "#s705: …and come back as it closes");
  assert.doesNotMatch(navBlock, /scrollTop\s*=[^=]|scrollTo\(|scrollBy\(/, "#s701: the fold never writes the list's offset");
  assert.doesNotMatch(appShell, /id="attentionBtn"|id="sidebarMiniAttention"/, "the demo's Needs attention button and the rail's bell are gone (cut from the served shell)");
  assert.doesNotMatch(shellSource, /hiddenBtn|"Show Hidden"/, "…and the Show Hidden control with them");
  assert.match(listSource, /visibleTree\(agents, \{ showHidden: includeHidden\(\), buckets: filtered \? indexState\.buckets : null, bucketsOf \}\)/, "the tree is filtered by the shared cover — every bucket chosen is no filter");
  assert.match(listSource, /indexState\.buckets = set\.size \? set : new Set\(FILTER_BUCKETS\);/, "the bucket set is never empty");
  const stateJsSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/state.js", import.meta.url), "utf8");
  assert.match(stateJsSource, /buckets: new Set\(json\("am-prod-session-filter", \["recent", "blocked"\]\)\)/, "the set is remembered under a new key, Active recently and Blocked by default (the owner's)");
  assert.match(stateJsSource, /localStorage\.setItem\("am-prod-session-filter", JSON\.stringify\(\[\.\.\.indexState\.buckets\]\)\)/, "persist writes it");
  assert.doesNotMatch(stateJsSource, /attention:/, "no attention flag remains");
  for (const bucket of FILTER_BUCKETS) assert.match(listSource, new RegExp(`data-bucket="${bucket}"`), `the sheet offers ${bucket}`);
  assert.doesNotMatch(shellSource, /data-bucket="all"/, "no All checkbox — Everything in the head is the way back");
  assert.match(listSource, /if \(event\.target\.closest\("\[data-filter-reset\]"\)\) \{ setBuckets\(FILTER_BUCKETS\); return; \}/, "Everything checks the three and touches nothing else — Include hidden stays");
  assert.match(listSource, /data-include-hidden/, "and Include hidden");
  assert.match(listSource, /title="\$\{BLOCKED_SUMMARY\}"/, "the Blocked checkbox explains itself with the predicate's sentence");
  assert.match(listSource, /\$\{FILTER_LABELS\.recent\}/, "the checkbox is labelled from the shared table (Active recently)");
  assert.match(listSource, /^  if \(hasSheet\) options\.place\("rail-filter", filterMini\);$/m, "the rail's filter glyph is placed by the host…");
  assert.match(appSource, /^  else if \(part === "rail-filter"\) page\.byId\("sidebarMiniSearch"\)\.after\(railFilter = node\);$/m, "…after search, kept for the Machines glyph to follow (#s596)");
  // #300 (the owner): collapsed, the glyph opens the sidebar's own sheet in a flyout beside the rail
  // rather than expanding the sidebar — pointed at, or clicked to pin it.
  assert.match(listSource, /filterMini\.onclick = \(\) => \{ [^\n]*openRailFlyout\("filter", filterMini, true\)/, "…and a click opens the sheet in the rail's flyout");
  assert.match(listSource, /filterMini\.addEventListener\("pointerenter", \(\) => \{ railAt = "filter"; railFlyoutHover\("filter", filterMini\); \}\)/, "…as pointing at it does, which also says where the pointer is (#s1321)");
  assert.match(listSource, /railFlyout\.appendChild\(filterSheet\)/, "…hosting THE sheet, not a copy");
  console.log("#202 bucket cases passed");
}

// Seam (d) (#45): keymap.js and reading.js are shared; the classic page and the app shell
// resolve keys through the one table and keep reading preferences under the one key.
{
  assert.equal(SIZE_MIN, 8, "the range is the classic page's (8–16 in half steps)");
  assert.equal(clampSize(7), 8); assert.equal(clampSize(12.3), 12.5); assert.equal(clampSize(99), 16);
  assert.deepEqual(parseReading(null, { size: 12.5, wrap: true, wide: false }), { size: 12.5, wrap: true, wide: false, rawUser: false }, "a page's own defaults apply");
  assert.deepEqual(parseReading('{"size":14}', { size: 12.5, wrap: true, wide: false }), { size: 14, wrap: true, wide: false, rawUser: false }, "missing fields fall back to the defaults, not to false");
  assert.deepEqual(parseReading('{"size":14,"wrap":false}'), { size: 14, wrap: false, wide: false, rawUser: false });
  const store = new Map([["claude-replay-export-ms", "14"], ["claude-replay-export-wrap", "0"]]);
  const get = k => (store.has(k) ? store.get(k) : null), set = (k, v) => store.set(k, v), del = k => store.delete(k);
  const legacy = { size: "claude-replay-export-ms", wrap: "claude-replay-export-wrap", wide: "claude-replay-export-wide" };
  const migrated = loadReading(get, set, { size: 12.5, wrap: true, wide: false }, legacy, del);
  assert.deepEqual(migrated, { size: 14, wrap: false, wide: false, rawUser: false }, "the pre-#45 keys are folded in once");
  assert.equal(store.get(READING_KEY), JSON.stringify({ size: 14, wrap: false, wide: false, rawUser: false }), "…and written under the one key");
  assert.equal(store.has("claude-replay-export-ms"), false, "…and the legacy keys are removed");
  assert.deepEqual(loadReading(get, set, { size: 12.5, wrap: true, wide: false }, legacy, del), migrated, "the one key wins from then on");
  const empty = new Map();
  assert.deepEqual(loadReading(k => empty.get(k) ?? null, (k, v) => empty.set(k, v), { size: 12.5, wrap: true, wide: false }, legacy), { size: 12.5, wrap: true, wide: false, rawUser: false }, "nothing stored → the page's defaults");
  assert.equal(empty.size, 0, "…and nothing is written until the reader chooses");
  const exportSource = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportSource, /shared\.resolveKey\(e, "view", e\.target\)/, "the classic page resolves keys through the shared table");
  assert.doesNotMatch(exportSource, /e\.key === "\]"|e\.key === "w"|e\.key === "j"/, "the classic page keeps no key chain of its own");
  assert.match(exportSource, /shared\.loadReading\(/, "the classic page loads prefs through the shared loader");
  assert.doesNotMatch(exportSource, /var MS_KEY|var WRAP_KEY|var WIDE_KEY/, "the classic page keeps no pref keys of its own");
  assert.match(appSource, /from "\.\/shared\/keymap\.js"/); assert.match(viewSource, /from "\.\/shared\/reading\.js"/);
  // The shared key is written only by a CHOICE, in either shell — never by a load or by an
  // unrelated persist() carrying one shell's defaults into the other.
  const stateSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8");
  assert.match(stateSrc, /if \(uiState\.readingChosen\) localStorage\.setItem\(READING_KEY/, "the app shell persists reading prefs only once chosen");
  assert.match(viewSource, /uiState\.readingChosen = true; persist\(\)/, "…and setReading is the choice");
  assert.match(exportSource, /\n  applyMono\(ms\);\n  applyWide\(wide\);/, "the classic page applies stored prefs at load without persisting them");
  assert.doesNotMatch(exportSource, /\n  setMono\(ms\);|\n  setWide\(wide\);/, "…never through the persisting setters");
  console.log("seam (d) cases passed");
}

// Seam (b) (#46): the two-stamp file rule is shared, and the classic page's two click sites
// call it — the first export.js consumer of seam 0.
{
  assert.equal(stampQuery({ path: "/w/my repo/a.txt", sig: "s1" }), "path=%2Fw%2Fmy%20repo%2Fa.txt&sig=s1");
  assert.equal(stampQuery({ path: "/w/a.txt" }), "path=%2Fw%2Fa.txt", "no stamp, no sig parameter");
  assert.equal(revealQuery({ path: "/w/a.txt", sig: "s1" }), "/__reveal?" + stampQuery({ path: "/w/a.txt", sig: "s1" }), "the app shell's query is the same form behind the route");
  assert.equal(referenceAction({ fileSig: null, revealSig: "r" }), "reveal", "a reveal stamp never authorizes /file");
  const exportSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.equal((exportSrc.match(/shared\.referenceAction\(\{ revealSig: /g) || []).length, 3, "the attachment card, the path link's title and the path click all ask the rule, with the reveal stamp alone (#s99)");
  assert.doesNotMatch(exportSrc, /referenceAction\(\{ fileSig/, "the classic page never offers a file stamp to the rule");
  assert.match(exportSrc, /shared\.stampQuery\(/, "the classic page builds its stamped queries through the shared helper");
  const componentsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.doesNotMatch(componentsSrc, /function attachmentCapability|function referenceAction|const revealQuery =/, "components.js keeps no copy of the rule");
  assert.match(componentsSrc, /from "\.\/shared\/capabilities\.js"/);
  console.log("seam (b) cases passed");
}

// Seam (c) (#48): one control protocol. The rule for who may be composed to, the words, the
// queries and the meaning of every server answer are shared; each shell keeps its markup.
{
  assert.deepEqual(composeCapability({ injectable: true }, false), { inject: false, resume: false, mode: null }, "unpaired: nothing");
  assert.deepEqual(composeCapability({ injectable: true, state: "growing", agent: "claude" }, true), { inject: true, resume: false, mode: "tmux" });
  assert.deepEqual(composeCapability({ state: "finished", agent: "codex" }, true), { inject: false, resume: true, mode: "resume" });
  assert.equal(composeCapability({ state: "finished", agent: "codex", projActive: true }, true).mode, null, "constraint 2: another live session in the project → neither");
  assert.equal(composeCapability({ state: "finished", agent: "qoderwork" }, true).mode, null, "resume is claude/codex only");
  // #s577: a conversation that went on elsewhere is refused its resume, so it is offered none; and
  // a row offered nothing says why, the server's pane decision for a live row, the row's own facts
  // in the order the server refuses a resume for a finished one.
  assert.equal(composeCapability({ state: "finished", agent: "claude", continuedIn: "s2" }, true).mode, null, "continuedIn: no resume");
  assert.equal(composeBlock({ state: "finished", agent: "claude" }, true), null, "a resumable row has no reason");
  assert.equal(composeBlock({ injectable: true, pid: 4, state: "growing", agent: "claude" }, true), null, "a pane the page types into has no reason");
  assert.equal(composeBlock(null, true), null, "no row, no reason");
  assert.equal(composeBlock({ state: "finished", agent: "claude" }, false), "unpaired");
  assert.equal(composeBlock({ pid: 4, state: "growing", agent: "claude", sendBlock: "no-pane" }, true), "no-pane", "a live row says the server's word");
  assert.equal(composeBlock({ pid: 4, state: "idle", agent: "codex" }, true), "live", "a live row the server named nothing for");
  assert.equal(composeBlock({ state: "finished", agent: "qoderwork" }, true), "unsupported-agent");
  assert.equal(composeBlock({ state: "finished", agent: "claude", continuedIn: "s2", projActive: true }, true), "continued", "the move is named before the busy project, as the server refuses");
  assert.equal(composeBlock({ state: "finished", agent: "codex", projActive: true }, true), "project-busy");
  assert.equal(composeBlock({ state: "growing", agent: "claude" }, true), "unlinked", "active with no process found");
  assert.equal(sendQuery("a b"), "/api/send?target=a%20b"); assert.equal(consentQuery("s1"), "/api/consent?target=s1"); assert.equal(consentQuery("s1", "revoke"), "/api/consent?op=revoke&target=s1");
  assert.equal(grantOutcome({ code: "passcode-required" }).kind, "passcode-required"); assert.equal(grantOutcome({ code: "bad-passcode" }).tone, "err");
  assert.equal(grantOutcome({ code: "locked", error: "wait" }).message, "wait"); assert.equal(grantOutcome({ ok: true }).kind, "granted"); assert.equal(grantOutcome(null).kind, "error");
  assert.deepEqual(sendOutcome({ ok: true }, "resume"), { kind: "sent", tone: "ok", message: "sent — the session is resuming" });
  assert.equal(sendOutcome({ code: "no-consent" }, "tmux").kind, "no-consent"); assert.equal(sendOutcome({ error: "x" }, "tmux").message, "x");
  // The flow: an unconsented pane grants first — the passcode dance — then sends.
  const calls = [];
  const fakePost = answers => async (url, body) => { calls.push([url, body]); return answers.shift(); };
  let r = await runSend({ target: "s1", mode: "tmux", consented: false, prompt: "hi", post: fakePost([{ code: "passcode-required" }]) });
  assert.deepEqual([r.step, r.outcome.kind, r.consented], ["grant", "passcode-required", false]);
  assert.deepEqual(calls, [["/api/consent?target=s1", ""]], "the grant went first, with an empty passcode body");
  calls.length = 0;
  r = await runSend({ target: "s1", mode: "tmux", consented: false, prompt: "hi", passcode: "pw", post: fakePost([{ ok: true }, { ok: true }]) });
  assert.deepEqual([r.step, r.outcome.kind, r.consented], ["send", "sent", true]);
  assert.deepEqual(calls, [["/api/consent?target=s1", "pw"], ["/api/send?target=s1", "hi"]], "granted with the passcode in the BODY, then sent");
  calls.length = 0;
  r = await runSend({ target: "s1", mode: "resume", consented: false, prompt: "go", post: fakePost([{ ok: true }]) });
  assert.deepEqual(calls, [["/api/send?target=s1", "go"]], "resume never grants");
  r = await runSend({ target: "s1", mode: "tmux", consented: true, prompt: "hi", post: fakePost([{ code: "no-consent" }]) });
  assert.deepEqual([r.outcome.kind, r.consented], ["no-consent", false], "a lapsed grant re-offers itself");
  r = await runSend({ target: "s1", mode: "tmux", consented: true, prompt: "hi", post: async () => { throw new Error("down"); } });
  assert.equal(r.outcome.kind, "unreachable");
  assert.equal((await runRevoke({ target: "s1", post: async () => ({ ok: true }) })).kind, "revoked");
  // Code lines only: the shells' comments still describe the protocol in prose.
  const codeOf = src => src.split("\n").filter(l => !/^\s*(\/\/|\*|\/\*)/.test(l)).join("\n");
  for (const [name, path] of [["control-store.js", "../../claude-monitor/src/codex-ui/control-store.js"]]) {
    const src = codeOf(readFileSync(new URL(path, import.meta.url), "utf8"));
    assert.match(src, /runSend\(\{/, `${name} sends through the shared flow`);
    assert.match(src, /runRevoke\(\{/, `${name} revokes through the shared flow`);
    assert.doesNotMatch(src, /\.code\s*===?\s*"(passcode-required|bad-passcode|locked|no-consent)"/, `${name} reads no raw server code of its own — the outcomes are the protocol's`);
    assert.doesNotMatch(src, /\/api\/(send|consent)\?/, `${name} builds no /api query of its own`);
  }
  const stateSrc2 = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  assert.match(stateSrc2, /composeCapability\(row, backend\(\)\.writes\)/, "the app shell's canInject/canResume are the shared rule, for a reader whose writes reach the server (#s577)");
  console.log("seam (c) cases passed");
}

// Every module the shells load must PARSE as an ES module. `node --check` reads a `.js` file as
// CommonJS and passed control-store.js with a stray brace (#48); Chrome then refused the whole
// module graph and the app shell rendered blank. Checking each file as `.mjs` is the honest parse.
{
  const dirs = [new URL("../../claude-monitor/src/codex-ui/", import.meta.url), new URL("../../claude-replay-html/src/html/shared/", import.meta.url)];
  const tmp = mkdtempSync(join(tmpdir(), "ui-contract-parse-"));
  let checked = 0;
  try {
    for (const dir of dirs) {
      for (const name of readdirSync(dir).filter(n => n.endsWith(".js"))) {
        const copy = join(tmp, name.replace(/\.js$/, ".mjs"));
        writeFileSync(copy, readFileSync(new URL(name, dir), "utf8"));
        const result = spawnSync(process.execPath, ["--check", copy], { encoding: "utf8" });
        assert.equal(result.status, 0, `${name} does not parse as an ES module:\n${result.stderr}`);
        checked++;
      }
    }
  } finally { rmSync(tmp, { recursive: true, force: true }); }
  assert.ok(checked >= 15, `parsed ${checked} modules`);
  console.log(`module parse cases passed (${checked} modules)`);
}

// Seam (e) (#49): one two-zone reducer. Both clients apply the plan it returns; neither keeps
// cursor arithmetic of its own.
{
  assert.equal(cursorText(freshCursor()), "0.0.0.0", "a fresh cursor's epoch 0 resyncs on the first pull");
  assert.equal(pullQuery("s 1", { epoch: 2, committed: 5, gen: 1, index: 3 }), "session=s%201&cursor=2.5.1.3");
  assert.equal(recordsQuery("s1", { offset: 10, len: 20 }, 2), "session=s1&from=10&len=20&epoch=2");
  assert.deepEqual(parseRecords('{"a":1}\n\n{"b":2}\n'), [{ a: 1 }, { b: 2 }]);
  const idle = reducePull({ epoch: 2, committed: 5, gen: 1, index: 0 }, 5, { epoch: 2, committed: [], committed_from: 5, provisional_gen: 1, provisional_from: 0, provisional: [] });
  assert.equal(idle.idle, true); assert.deepEqual(idle.steps, []); assert.equal(idle.changedFrom, Infinity); assert.equal(idle.length, 5);
  const resync = reducePull(freshCursor(), 0, { epoch: 1, committed: [{ id: "a" }, { id: "b" }], committed_from: 0, provisional_gen: 0, provisional_from: 0, provisional: [{ id: "p" }] });
  assert.equal(resync.resync, true); assert.equal(resync.changedFrom, 0);
  assert.deepEqual(resync.steps.map(s => s.op), ["truncate", "truncate", "append", "truncate", "append"], "resync, then commit, then provisional");
  assert.deepEqual(resync.cursor, { epoch: 1, committed: 2, gen: 0, index: 1 }); assert.equal(resync.length, 3);
  const extend = reducePull(resync.cursor, resync.length, { epoch: 1, committed: [], committed_from: 2, provisional_gen: 0, provisional_from: 1, provisional: [{ id: "q" }] });
  assert.equal(extend.idle, false); assert.deepEqual(extend.steps, [{ op: "truncate", to: 3 }, { op: "append", records: [{ id: "q" }] }], "a same-gen append keeps the provisional prefix");
  assert.equal(extend.changedFrom, 3); assert.deepEqual(extend.cursor, { epoch: 1, committed: 2, gen: 0, index: 2 }); assert.equal(extend.length, 4);
  const replace = reducePull(extend.cursor, extend.length, { epoch: 1, committed: [], committed_from: 2, provisional_gen: 1, provisional_from: 0, provisional: [{ id: "r" }] });
  assert.deepEqual(replace.steps, [{ op: "truncate", to: 2 }, { op: "append", records: [{ id: "r" }] }], "a gen bump replaces the provisional zone");
  assert.equal(replace.changedFrom, 2); assert.deepEqual(replace.cursor, { epoch: 1, committed: 2, gen: 1, index: 1 });
  const commit = reducePull(replace.cursor, replace.length, { epoch: 1, committed: [{ id: "c" }], committed_from: 2, provisional_gen: 2, provisional_from: 0, provisional: [] });
  assert.deepEqual(commit.steps, [{ op: "truncate", to: 2 }, { op: "append", records: [{ id: "c" }] }], "a commit lands at committed_from and empties the provisional zone (already at the prefix)");
  assert.equal(commit.changedFrom, 2); assert.deepEqual(commit.cursor, { epoch: 1, committed: 3, gen: 2, index: 0 }); assert.equal(commit.length, 3);
  const shrink = reducePull({ epoch: 1, committed: 3, gen: 2, index: 2 }, 5, { epoch: 1, committed: [], committed_from: 3, provisional_gen: 2, provisional_from: 1, provisional: [] });
  assert.deepEqual(shrink.steps, [{ op: "truncate", to: 4 }], "a shorter provisional zone truncates even with nothing to append");
  // `idle` is the classic page's early-return rule (both zones empty); `changedFrom` is what a
  // store must repaint. Deliberately different questions: this reply is idle AND changes the
  // store — the app shell's update gate reads changedFrom, never idle.
  assert.equal(shrink.idle, true); assert.equal(shrink.changedFrom, 4);
  const storeSrc0 = readFileSync(new URL("../../claude-monitor/src/codex-ui/record-store.js", import.meta.url), "utf8");
  assert.match(storeSrc0, /if \(plan\.changedFrom !== Infinity \|\| reply\.meta\) this\.handlers\.update/, "the store repaints on changedFrom, not on the idle rule");
  const bump = reducePull({ epoch: 1, committed: 3, gen: 2, index: 0 }, 3, { epoch: 2, committed: [{ id: "x" }], committed_from: 0, provisional_gen: 0, provisional_from: 0, provisional: [] });
  assert.equal(bump.resync, true); assert.equal(bump.changedFrom, 0); assert.deepEqual(bump.cursor, { epoch: 2, committed: 1, gen: 0, index: 0 });
  const exportSrc2 = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportSrc2, /shared\.reducePull\(pc, records\.length, r\)/, "the classic page applies the shared plan");
  assert.doesNotMatch(exportSrc2, /pc\.committed \+ r\.provisional_from|pc\.committed\+\+/, "…and keeps no cursor arithmetic of its own");
  assert.match(exportSrc2, /shared\.pullQuery\(|shared\.recordsQuery\(|shared\.parseRecords\(/, "…nor its own queries");
  const storeSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/record-store.js", import.meta.url), "utf8");
  assert.match(storeSrc, /reducePull\(this\.cursor, this\.records\.length, reply\)/, "the app shell's store applies the shared plan");
  assert.doesNotMatch(storeSrc, /c\.committed \+ reply\.provisional_from|c\.committed\+\+/, "…and keeps no cursor arithmetic of its own");
  console.log("seam (e) cases passed");
}

// #s1376: ids are a count, so a rewritten tail hands a block's id to another. What a page keeps by id
// goes with the block, on both pages.
{
  const call = (id, target, more = {}) => ({ id, kind: "read", tool: "Read", head: { name: "Read", target }, body: [{ p: "num", rows: [] }], ...more });
  const group = (id, ...items) => ({ id, kind: "act", head: { summary: `Read ${items.length} files` }, body: [{ p: "blocks", items }] });
  const says = (id, text) => ({ id, kind: "assistant", body: [{ p: "md", h: `<p>${text}</p>` }] });
  const waits = (id, text) => ({ id, kind: "queue", body: [{ p: "md", h: `<p>${text}</p>` }] });
  const prompt = (id, label) => ({ id, kind: "user", label, body: [{ p: "md", h: label }] });
  const where = (before, after) => Object.fromEntries(blockMoves(before, after)?.to || []);

  const open = [says("b1", "before"), group("b2", call("b3", "a"), call("b4", "b"))];
  assert.equal(blockMoves(open, [...open, says("b5", "more")]), null, "a tail that only grew moves nothing");
  assert.equal(blockMoves(open, [says("b1", "before"), group("b2", call("b3", "a", { kind: "edit", head: { name: "Read", target: "a", chips: [{ x: "ok" }] } }), call("b4", "b"), call("b5", "c"))]), null, "nor does a call whose result came, or a group that took one more");
  assert.equal(blockMoves([says("b1", "half")], [says("b1", "all of it")]), null, "nor a block whose own text changed where it is");
  assert.equal(blockMoves([{ id: "b1", kind: "think", body: [{ p: "think", h: "hm" }] }], [{ id: "b1", kind: "act", body: [{ p: "think", h: "hm" }, { p: "blocks", items: [call("b2", "a")] }] }]), null, "nor a thought that took in a call");

  assert.deepEqual(where([waits("b1", "next"), group("b2", call("b3", "a")), says("b4", "x"), group("b5", call("b6", "a"))], [group("b1", call("b2", "a")), says("b3", "x"), group("b4", call("b5", "a")), prompt("t2", "next")]),
    { b1: null, b2: "b1", b3: "b2", b4: "b3", b5: "b4", b6: "b5" }, "a queued prompt picked up: its marker is gone and each block after it is one lower, the same call asked twice too");
  assert.deepEqual(where([group("b1", call("b2", "z")), waits("b3", "next"), group("b4", call("b5", "a"), call("b6", "b"))], [group("b1", call("b2", "z"), call("b3", "a"), call("b4", "b")), prompt("t2", "next")]),
    { b3: null, b4: "b1", b5: "b3", b6: "b4" }, "the two runs around the marker become one group, and both groups lead to it");
  const picture = (id, name = "image.png") => ({ id, kind: "attachment", head: { att_kind: "image", att_name: name } });
  const pictured = blockMoves([group("b1", call("b2", "z")), picture("b3"), waits("b4", "next"), group("b5", call("b6", "a"))], [group("b1", call("b2", "z"), call("b3", "a")), picture("b4"), prompt("t2", "next")]);
  assert.deepEqual([Object.fromEntries(pictured.to), [...pictured.records]], [{ b3: "b4", b4: null, b5: "b1", b6: "b3" }, [[2, null], [3, 0]]],
    "a picture stands after its run, so the second run's calls go in front of it: it is where it was in the list, and they are still found");
  // #s1386: a run that is only a thought has no call to lead by, so it goes with its words.
  const thought = (id, ...texts) => ({ id, kind: "think", head: { summary: "Thought" }, body: [{ p: "think", h: texts.map(text => `<p>${text}</p>`).join("") }] });
  const mused = (id, texts, ...items) => ({ ...group(id, ...items), body: [{ p: "blocks", items }, ...thought(id, ...texts).body] });
  const withThought = (before, after) => { const moves = blockMoves(before, after); return [Object.fromEntries(moves.to), [...moves.records]]; };
  assert.deepEqual(withThought([mused("b1", ["so"], call("b2", "a")), waits("b3", "next"), thought("b4", "hm"), says("b5", "x")], [mused("b1", ["so", "hm"], call("b2", "a")), says("b3", "x"), prompt("t2", "next")]),
    [{ b3: null, b4: "b1", b5: "b3" }, [[1, null], [2, 0], [3, 1]]], "a lone thought that joins the run before it is where that run is");
  assert.deepEqual(withThought([thought("b1", "one"), waits("b2", "next"), thought("b3", "two"), says("b4", "x")], [thought("b1", "one", "two"), says("b2", "x"), prompt("t2", "next"), thought("b3", "three")]),
    [{ b2: null, b3: "b1", b4: "b2" }, [[1, null], [2, 0], [3, 1]]], "two thoughts are one, and a new thought at the end is neither");
  assert.deepEqual(where([call("b1", "a"), call("b2", "b")], [group("b1", call("b2", "a"), call("b3", "b"), call("b4", "c"))]),
    { b1: "b2", b2: "b3" }, "cards that become rows of a group: the group is new, and has nothing of theirs");
  assert.deepEqual(where([waits("b1", "one"), waits("b2", "two")], [waits("b1", "two"), prompt("t2", "one")]), { b1: null, b2: "b1" });
  assert.deepEqual(where([waits("b1", "one")], [prompt("t2", "one")]), { b1: null }, "a marker that was the last thing there");
  assert.deepEqual(where([waits("b1", "one")], [prompt("t2", "one"), waits("b1", "three")]), { b1: null }, "and another that came as it went has nothing of its");
  const edit = (id, target) => call(id, target, { kind: "edit", tool: "Edit", head: { name: "Edit", target } });
  assert.deepEqual(where([edit("b1", "a"), edit("b2", "b"), waits("b3", "next")], [group("b1", edit("b2", "a"), edit("b3", "b"), call("b4", "c")), prompt("t2", "next"), says("b5", "on it")]),
    { b1: "b2", b2: "b3", b3: null }, "a call and the pickup in one update: nothing after the cards reads the same, and each still leads to itself");

  assert.deepEqual(where([waits("b1", "next"), call("b2", "a run"), says("b3", "x")], [call("b1", "a run, named by its result"), says("b2", "x"), prompt("t2", "next")]),
    { b1: null, b2: "b1", b3: "b2" }, "a call that reads otherwise in the update that moves it is still that call");

  // Turns made up at random, their few names asked again and again: each call and each text is found
  // where it went, over one update or over two that waited. The groups are made as `coalesce_spans`
  // makes them: a run of calls and thoughts is one, a run of edits alone stays cards, and a picture that
  // came in a run stands after it. So is each record's place in the list, and a thought, which has no id of
  // its own, is where the run it is in went (#s1386). No two
  // thoughts say the same here: of two that do, one may be led to the other's run, where the words are the same.
  {
    let seed = 1376;
    const draw = n => { seed = ((Math.imul(seed, 1103515245) + 12345) >>> 0) % 2147483648; return Math.floor(seed / 65536) % n; };
    const shaped = raw => {
      const out = []; let run = [], held = [], count = 0;
      const id = () => `b${++count}`, flush = () => {
        if (run.length && run.every(item => item.sort === "edit")) for (const item of run) out.push({ ...edit(id(), item.name), of: item });
        else if (run.length) {
          const thought = run.filter(item => item.sort === "thought").map(item => item.name).join(" "), whole = id();
          const items = run.filter(item => item.sort !== "thought").map(item => ({ ...(item.sort === "edit" ? edit : call)(id(), item.name), of: item }));
          out.push({ id: whole, musings: run.filter(item => item.sort === "thought"), kind: items.length ? "act" : "think", body: [...(thought ? [{ p: "think", h: thought }] : []), ...(items.length ? [{ p: "blocks", items }] : [])] });
        }
        for (const item of held) out.push({ ...picture(id()), of: item });
        run = []; held = [];
      };
      for (const item of raw) {
        if (item.sort === "picture") { if (run.length) held.push(item); else out.push({ ...picture(id()), of: item }); continue; }
        if (item.sort === "read" || item.sort === "edit" || item.sort === "thought") { run.push(item); continue; }
        flush();
        out.push(item.sort === "prompt" ? prompt(`t${item.name}`, `asked ${item.name}`) : { ...(item.sort === "waits" ? waits : says)(id(), item.name), of: item });
      }
      flush();
      return out;
    };
    const places = records => { const at = new Map(), walk = block => { for (const item of [block.of, ...(block.musings || [])]) if (item) at.set(item, block.id); for (const part of block.body || []) for (const item of part.items || []) walk(item); }; records.forEach(walk); return at; };
    // Where each call, text, picture and marker is in the list; `heads`, the ones that say which record it is.
    const rows = (records, heads) => { const at = new Map(); records.forEach((record, row) => { const items = record.of ? [record] : [...(record.body || []).flatMap(part => part.items || []), ...(record.musings || []).map(of => ({ of }))]; for (const block of heads ? items.slice(0, 1) : items) at.set(block.of, row); }); return at; };
    let asked = 0, followed = 0, listed = 0; const lost = [];
    const more = (raw, n) => { for (; n > 0; n--) { const sort = ["read", "read", "edit", "edit", "edit", "thought", "text", "waits", "picture"][draw(9)]; raw.push({ sort, name: sort === "waits" ? `w${++asked}` : sort === "thought" ? `t${++asked}` : "abc"[draw(3)] }); } };
    for (let round = 0; round < 3000; round++) {
      let raw = [], moves = null; more(raw, 2 + draw(9));
      const start = places(shaped(raw)), stood = rows(shaped(raw), true);
      for (let pull = draw(2); pull >= 0; pull--) {
        const before = shaped(raw), next = raw.slice(); more(next, draw(3));
        const first = next.findIndex(item => item.sort === "waits");
        if (first >= 0 && draw(3)) { const [gone] = next.splice(first, 1); next.push({ sort: "prompt", name: gone.name }); more(next, draw(3)); }
        moves = joinMoves(moves, blockMoves(before, shaped(next))); raw = next;
      }
      const end = places(shaped(raw));
      for (const [item, id] of start) {
        const now = moves?.to.has(id) ? moves.to.get(id) : id; followed++;
        if (now !== (end.get(item) || null)) lost.push(`round ${round}: ${item.sort} ${item.name} was ${id}, is ${end.get(item) || "gone"}, read as ${now}`);
      }
      const stands = rows(shaped(raw));
      for (const [item, row] of stood) {
        const now = moves ? movedTo(moves.records, row) : row; listed++;
        if (now !== (stands.get(item) ?? null)) lost.push(`round ${round}: the record of ${item.sort} ${item.name} was at ${row}, is at ${stands.get(item) ?? "none"}, read as ${now}`);
      }
    }
    assert.ok(followed > 15000 && listed > 9000, `${followed} blocks and ${listed} records followed`);
    assert.equal(lost.length, 0, `${lost.length} of ${followed} blocks are not where they went, so a setting is lost or lands on another: ${lost.slice(0, 4).join("; ")}`);
  }

  const folds = new Map([["b3", true], ["b5", false], ["b9", true]]);
  moveKept(folds, new Map([["b3", null], ["b5", "b3"]]));
  assert.deepEqual([...folds], [["b9", true], ["b3", false]], "what a gone block had is dropped, and its id is free for the one that has it now");
  const caps = new Set(["b5:0", "b5:*", "b7:1"]);
  moveKept(caps, new Map([["b5", "b4"]]));
  assert.deepEqual([...caps].sort(), ["b4:*", "b4:0", "b7:1"], "a key that goes on after the id keeps the rest");
  const plain = { b1: 0, b4: 1 };
  moveKept(plain, new Map([["b4", "b1"]]), (one, other) => Math.max(one, other));
  assert.deepEqual(plain, { b1: 1 }, "where two meet the page says what stays");
  const older = { to: new Map([["b2", "b1"], ["b3", null]]), formed: [["b5", "b1"], ["b5", "b8"]], records: new Map([[6, 5], [7, null], [8, 6]]) }, newer = { to: new Map([["b1", "b0"], ["b7", "b6"], ["b8", null]]), formed: [["b9", "b6"]], records: new Map([[5, 4], [6, 4], [3, 2]]) };
  const both = joinMoves(older, newer);
  assert.deepEqual([...both.to], [["b2", "b0"], ["b3", null], ["b1", "b0"], ["b7", "b6"], ["b8", null]], "two rewrites that waited are one: a block the first left where it was goes with the second");
  assert.deepEqual(both.formed, [["b5", "b0"], ["b9", "b6"]], "and so do the groups that formed");
  assert.deepEqual([...both.records], [[6, 4], [7, null], [8, 4], [5, 4], [3, 2]], "and the places in the list");
  assert.equal(joinMoves(null, null), null); assert.equal(joinMoves(older, null), older); assert.equal(joinMoves(null, newer), newer);

  // A group that forms round a card the reader opened starts open. One that formed round cards they
  // left alone keeps its own default.
  const cards = blockMoves([call("b1", "a"), call("b2", "b")], [group("b1", call("b2", "a"), call("b3", "b"), call("b4", "c"))]);
  assert.deepEqual(cards.formed, [["b1", "b2"], ["b1", "b3"]]);
  assert.deepEqual(blockMoves([waits("b1", "next"), group("b2", call("b3", "a"))], [group("b1", call("b2", "a")), prompt("t2", "next")]).formed, [], "a group that only moved isn't new");
  const opened = new Map([["b2", false]]), left = { b1: 0 };
  moveKept(opened, cards.to); openFormed(opened, cards, false);
  assert.deepEqual([...opened], [["b3", false], ["b1", false]], "the second card was open: it still is, and so is the group round it");
  moveKept(left, cards.to); openFormed(left, cards, 1);
  assert.deepEqual(left, { b2: 0 }, "a card the reader shut opens nothing");
  // So does one that was there and shut, when the card joins it; the reader's own shut stays.
  const joined = blockMoves([group("b1", call("b2", "z")), waits("b3", "next"), edit("b4", "a"), edit("b5", "b")], [group("b1", call("b2", "z"), edit("b3", "a"), edit("b4", "b")), prompt("t2", "next")]);
  for (const [was, is] of [[{ b5: 1 }, { b4: 1, b1: 1 }], [{ b5: 1, b1: 0 }, { b1: 0, b4: 1 }]]) { moveKept(was, joined.to); openFormed(was, joined, 1); assert.deepEqual(was, is); }

  // #s1381: the places too. The marker is gone, the runs on either side of it are one record, and the
  // text after them is two places up; the prompt at the end is new.
  const runs = [says("b1", "x"), group("b2", call("b3", "a")), waits("b4", "next"), group("b5", call("b6", "b")), says("b7", "y"), says("b8", "z")];
  const joinedRuns = blockMoves(runs, [says("b1", "x"), group("b2", call("b3", "a"), call("b4", "b")), says("b5", "y"), says("b6", "z"), prompt("t2", "next")], 10);
  assert.deepEqual([...joinedRuns.records], [[12, null], [13, 11], [14, 12], [15, 13]]);
  const search = (more) => ({ ...createRecordState(), ...more });
  const searched = search({ search: "needle", matches: [11, 13, 14, 15], match: 2, landed: 14, filterMatches: [13] });
  moveChoices(searched, joinedRuns, new Map());
  assert.deepEqual([searched.matches, searched.match, searched.landed, searched.filterMatches], [[11, 12, 13], 1, 12, [11]], "the current match stays current, two in one record are one");
  const marker = search({ search: "needle", matches: [12, 14, 15], match: 0 });
  moveChoices(marker, joinedRuns, new Map());
  assert.deepEqual([marker.matches, marker.match, marker.landed ?? null], [[12, 13], 0, null], "the marker was the match: the next one has its place");
  const filtered = search({ filterMatches: [11, 13], match: 1, failCursor: { session: "s", ids: ["b3", "b6"], last: "b3" } });
  moveChoices(filtered, joinedRuns, new Map());
  assert.deepEqual([filtered.filterMatches, filtered.match, filtered.failCursor], [[11], 0, { session: "s", ids: ["b3", "b4"], last: "b3" }], "a filter's match and the failed calls go along");

  // Every map and set of the app's record state is moved, or is one of these: made again from the
  // records at each apply, or the engine's own (it drops the heights whose key went).
  const state = createRecordState(), remade = new Set(["heights", "taskTargets", "agentTargets"]);
  // What a filter keeps is made as it is set, so its fields are read where the view writes them.
  const viewSrc3 = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8"), nested = [];
  for (const [, holder, fields] of viewSrc3.matchAll(/recordState\.(filterSnapshot|filterSeen) = \{([^}]*)\}/g)) {
    state[holder] = {};
    for (const field of fields.split(",").map(part => part.trim().split(":")[0].trim())) {
      if (field === "tools") continue; // the filter's own name
      state[holder][field] = field.toLowerCase().endsWith("folds") ? new Map() : new Set();
      nested.push([`${holder}.${field}`, state[holder][field]]);
    }
  }
  assert.deepEqual(nested.map(([name]) => name).sort(), ["filterSeen.blocks", "filterSeen.ids", "filterSnapshot.folds", "filterSnapshot.processExpanded", "filterSnapshot.processFolds"]);
  const stores = [...Object.entries(state), ...nested].filter(([, v]) => v instanceof Map || v instanceof Set);
  for (const [, store] of stores) for (const key of ["b4", "process:b4"]) store instanceof Map ? store.set(key, true) : store.add(key);
  moveChoices(state, { to: new Map([["b4", "b3"]]), formed: [], records: new Map() }, new Map([["process:b4", "process:b3"]]));
  for (const [name, store] of stores) assert.equal(store.has("b3") || store.has("process:b3"), !remade.has(name), `recordState.${name} follows its block`);

  const exportSrc3 = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const kept = /function keptByBlock\(\) \{\s*return \[([^\]]*)\]/.exec(exportSrc3)?.[1] || "";
  // Every store the offline page writes by a block's id, `idIndex` apart, which it makes again with the
  // records, and the three it writes by a copy or by a key made from the id.
  const byId = new Set([...exportSrc3.matchAll(/\b(\w+)\[(?:\w+\.)?id\]\s*=(?!=)/g)].map(match => match[1]));
  assert.ok(byId.delete("idIndex") && byId.size >= 5, [...byId].join());
  assert.match(exportSrc3, /var now = shared\.movedTo\(recMoves, cur\);\n\s*filterCurId = now == null \? null : tail\[now - plan\.changedFrom\]\.id;/, "and so does the filter's current hit, by the record it is in");
  for (const store of [...byId, "savedUserFolds", "codeOne", "capOpen"]) assert.match(kept, new RegExp(`\\b${store}\\b`), `the offline page's ${store} follows its block`);

  // A group that began with the marker keeps its key and stays the reader's; one whose records joined
  // another's leads there.
  const units = records => { const p = new Projection(); p.rebuild(records); return p.units; };
  const before = [prompt("t1", "go"), waits("b1", "next"), group("b2", call("b3", "a")), says("b4", "x"), group("b5", call("b6", "b"))];
  before[3].phase = "final_answer";
  const after = [prompt("t1", "go"), group("b1", call("b2", "a")), { ...before[3], id: "b3" }, group("b4", call("b5", "b")), prompt("t2", "next")];
  assert.deepEqual([...unitMoves(units(before), units(after), after, blockMoves(before, after).to)], [["assistant:b4", "assistant:b3"], ["process:b5", "process:b4"]]);
  console.log("block move cases passed (#s1376)");
}

// #52: the pane follows the transcript. The rule for "the current turn" is one DOM-free
// function shared by the outline's focus and the `]`/`[` stepping.
{
  const units = [
    { key: "u0", type: "user" }, { key: "p0", type: "process" }, { key: "a0", type: "assistant" },
    { key: "u1", type: "user" }, { key: "a1", type: "assistant" },
    { key: "u2", type: "user" }, { key: "a2", type: "assistant" }
  ];
  assert.equal(currentTurnIndex(units, "u0"), 0, "at the first turn");
  assert.equal(currentTurnIndex(units, "a0"), 0, "inside the first turn's reply: still the first turn");
  assert.equal(currentTurnIndex(units, "u1"), 1);
  assert.equal(currentTurnIndex(units, "a2"), 2, "at the tail: the last turn");
  assert.equal(currentTurnIndex(units, null), -1, "nothing at the top yet");
  assert.equal(currentTurnIndex(units, "nope"), -1, "an unknown unit names no turn");
  assert.equal(currentTurnIndex([{ key: "p", type: "process" }], "p"), -1, "no user turn at or before");
  assert.match(viewSource, /afterScroll: \(\) => \{\s*\n\s*updateStickyHeaders\(\); updateOutlineFocus\(\);/, "the spy runs on every scroll");
  assert.match(viewSource, /row\.classList\.toggle\("current", on\)/, "the current row carries the reference CSS's `current` class");
  assert.match(viewSource, /row\.setAttribute\("aria-current", "true"\)/, "…and aria-current");
  assert.match(viewSource, /const next = Math\.max\(0, Math\.min\(turns\.length - 1, currentUserUnitIndex\(\) \+ delta\)\);/, "the keys step from the same rule");
  // #199: one rule for the bar, the pane and the keys — with the classic page's two spy rules.
  assert.match(viewSource, /function updateTurnBar\(atKey\) \{\s*\n\s*const index = currentUserUnitIndex\(atKey\);/, "the turn bar reads the shared rule (#209 gave it the engine's key for the transaction boundary)");
  assert.match(viewSource, /const index = currentUserUnitIndex\(\);\s*\n\s*const unit = index >= 0 \? userUnits\(\)\[index\] : null;\s*\n\s*const key = unit \? String\(unit\.from\) : null;/, "…and so does the navigator pane");
  assert.match(viewSource, /if \(units\.length && \(viewport\.following \|\| viewport\.gapToBottom\(\) <= viewport\.slacks\.hold\)\) \{\s*\n\s*let last = -1;\s*\n\s*for \(const unit of units\) if \(unit\.type === "user"\) last\+\+;/, "at the bottom the last turn is current (#89 on the classic page, #199 here)");
  assert.match(viewSource, /return currentTurnIndex\(units, atKey === undefined \? unitAtTop\(\) : keyAtSpyLine\(atKey\)\);/, "…and everywhere else the turn of the unit at the top, unless the engine named one (#209), read at the same line (#s450)");
  // #s450: the engine's position names the unit crossing the viewport's top, behind the turn bar;
  // the walk from it reaches the spy's line, `landing + 8`, the one `unitAtTop` reads.
  // #s454: a command holds its target until the reader moves; one placed at the landing (a turn
  // step) names its target, one placed lower (a head step's 160px) is read at the line, as the
  // scroll path reads it, so a transaction while the reader rests names the same turn.
  assert.match(viewSource, /function keyAtSpyLine\(key\) \{\s*\n\s*const p = viewport\.position;\s*\n\s*if \(!p \|\| p\.key !== key \|\| p\.index == null\) return key;\s*\n\s*if \(p\.commanded\) return Math\.abs\(p\.top - viewport\.landing\) <= 1 \? key : unitAtTop\(\) \?\? key;\s*\n\s*if \(p\.source !== "anchor"\) return key;\s*\n\s*const line = viewport\.landing \+ 8;/, "…which walks from the position's unit to that line; a position a command set at the landing is taken as it is, and one it set lower is read at the line");
  assert.match(viewSource, /if \(child\.getBoundingClientRect\(\)\.top <= line\) key = child\.dataset\.unitKey;\s*\n\s*else break;/, "the unit at the top is the LAST one whose top is above the line — a unit spanning the viewport names itself");
  assert.match(viewSource, /const line = viewport\.scroller\.getBoundingClientRect\(\)\.top \+ viewport\.landing \+ 8;/, "…and the line sits just below where a jump lands its target, so a clicked turn is the turn named");
  assert.match(viewSource, /return key \?\? viewport\.window\.firstElementChild\?\.dataset\.unitKey \?\? null;/, "…and the first child stands in when nothing has scrolled past the line");
  assert.match(viewSource, /pane\.contains\(transcript\)\) return;/, "the reveal never scrolls the transcript");
  console.log("#52 outline focus cases passed");
}

// #72: a feed error is a spell, not a verdict — the classic page keeps polling and clears
// the notice on the first feed reply after it.
{
  const src = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(src, /if \(reply\.t === "error"\) \{ showFatal\(reply\.message\); return null; \}/, "an error reply shows the notice and returns");
  assert.doesNotMatch(src, /reply\.t === "error"\) \{ clearInterval/, "…without stopping the feed");
  assert.match(src, /var clearFatal = function \(\) \{/, "the notice can be cleared");
  assert.match(src, /return null; \} \/\/ transient: keep polling\n\s*clearFatal\(\);/, "…and is, on the next feed reply");
  assert.match(src, /if \(reply\.t === "redirect"\) \{ clearInterval\(pullTimer\);/, "a hand-off still stops this feed: it is a navigation");
  console.log("#72 transient feed error cases passed");
}

// #71: the classic page's hit count follows the records — counted on arrival, dropped on a
// tail rewrite, painted by one painter that keeps a stepping reader's "k/N" form.
{
  const src = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(src, /countNewRecord\(records\.length - 1\);\n  \}/, "pushRecord counts an arriving record");
  assert.match(src, /dropHitsFrom\(from\);\n(?:\s*\/\/[^\n]*\n)*\s*vw\.forgetFrom\(from\);\n\s*records\.length = from;/, "resetFrom drops the hits a rewrite takes, and takes back what the dropped records taught while their ids can still be read (#196 stage 3)");
  assert.match(src, /function paintQCount\(\) \{/, "one painter for the count");
  assert.doesNotMatch(src, /\$\("qcount"\)\.textContent =\n\s*\(hr\.start/, "stepHit paints through it too");
  console.log("#71 hit-count cases passed");
}

// #64: the app shell's jump control carries the classic page's "N new messages" count as text.
{
  assert.match(viewSource, /setText\(count, n \? `\$\{n\} new message\$\{n === 1 \? "" : "s"\}` : ""\);/, "the pill says how many");
  assert.match(viewSource, /button\.classList\.toggle\("has-new", n > 0\)/, "…and widens only when there is something to say");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.jump-to-bottom\.has-new\{/, "the pill's shape is production chrome, not the generated reference");
  console.log("#64 new-messages pill cases passed");
}

// #65: the app shell's queue renderer prints the queued prompt's text, not only a label.
{
  const src = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(src, /const text = view\.html \? `<div class="renderer-queue-text">\$\{view\.html\}<\/div>` : `<small>no text recorded<\/small>`;/, "the queued text is rendered from the record's body");
  assert.doesNotMatch(src, /<strong>\$\{escapeText\(view\.summary \|\| "Queued input"\)\}<\/strong><small>queued input<\/small>/, "the bare label is gone");
  console.log("#65 queued text cases passed");
}

// #66: the classic page reveals only with the stamped request; it never builds an unstamped
// __reveal of its own.
{
  const src = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.doesNotMatch(src, /"__reveal\?path=" \+ encodeURIComponent\(path\)/, "no unstamped request");
  const reveals = (src.match(/"__reveal\?/g) || []).length;
  assert.ok(reveals >= 2, "the path click and the attachment card both reveal");
  assert.equal((src.match(/fetch\("__reveal\?" \+ shared\.stampQuery\(\{ path: /g) || []).length, reveals, "every reveal the page sends is the stamped request");
  console.log("#66 stamped reveal cases passed");
}

// #s99 (design/classic-view-deprecation.md stage 4): what only the monitor's classic hosts asked
// for is gone with /session. export.js has no artifacts mode (a file shown over the page from
// /file), the stylesheet no host slot or embedded title, and the shared modules no export only the
// classic rail read.
{
  const root = "../../claude-replay-html/src/html/";
  const read = name => readFileSync(new URL(root + name, import.meta.url), "utf8");
  const src = read("export.js"), css = read("export.css");
  for (const gone of ["function fileview", "function openArtifact", "dataset.artifacts", "dataset.original", "ARTIFACTS"]) {
    assert.ok(!src.includes(gone), `export.js keeps no ${gone}`);
  }
  for (const gone of ["data-shell", "--host-inset", "#embed-title", ".lb-text", ".lb-act"]) {
    assert.ok(!css.includes(gone), `export.css keeps no ${gone}`);
  }
  assert.match(css, /\.lb-cap \{/, "the image lightbox keeps its caption");
  assert.match(src, /function saveBlob\(path, blob\)/, "the viewport history's download stays");
  const exported = (name, file) => new RegExp(`^export \\{[^}]*\\b${name}\\b`, "m").test(read(file));
  assert.ok(!exported("stateTip", "shared/state-labels.js"), "stateTip had no reader but the classic rail");
  assert.ok(!exported("composeCopy", "shared/control-protocol.js"), "composeCopy had no reader but the classic rail");
  assert.ok(exported("denoteState", "shared/state-labels.js") && exported("composeCapability", "shared/control-protocol.js"), "the probe reads the export lines");
  console.log("#s99 classic-host leftovers cases passed");
}

// #62: the runtime snapshot's rows are phrased once — "unknown" is a recorded fact not yet
// seen, "not recorded by <agent>" a fact the format has no room for — and both panes use it.
{
  const claude = runtimeRows({ effort: "xhigh", permission: null, client: "2.1.234", recorded: ["effort", "permission", "client"] });
  const by = Object.fromEntries(claude.map(r => [r.key, r]));
  assert.equal(by.effort.state, "value"); assert.equal(by.effort.value, "xhigh");
  assert.equal(by.permission.state, "unknown", "recorded by Claude Code, not seen yet");
  assert.equal(by.sandbox.state, "absent", "Claude Code has no sandbox");
  assert.equal(by.context.state, "absent");
  assert.equal(runtimeText(by.permission, "Claude Code"), "unknown");
  assert.equal(runtimeText(by.sandbox, "Claude Code"), "not recorded by Claude Code");
  assert.equal(runtimeText(by.sandbox), "not recorded by this agent");
  const codex = Object.fromEntries(runtimeRows({ context_left: 75, sandbox: "workspace-write", recorded: ["context", "effort", "sandbox"] }).map(r => [r.key, r]));
  assert.equal(codex.context.value, "75% left"); assert.equal(codex.effort.state, "unknown"); assert.equal(codex.client.state, "absent");
  assert.deepEqual(runtimeRows(null).map(r => r.state), runtimeRows(null).map(() => "absent"), "no snapshot: nothing declared");
  assert.deepEqual(RUNTIME_ALWAYS, ["context", "effort", "sandbox", "permission"]);
  assert.match(viewSource, /runtimeRows\(usage\.runtime\)\.filter\(r => r\.state !== "absent" \|\| RUNTIME_ALWAYS\.includes\(r\.key\)\)\.map\(r => \[r\.label, runtimeText\(r, agentName\(row\.agent\)\)\]\)/, "the app shell's Runtime group is the shared rows");
  assert.doesNotMatch(shellSource, /not provided by this protocol/, "the old wording is gone");
  const exportSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportSrc, /shared\.runtimeRows\(rt\)\.forEach\(function \(r\) \{ if \(r\.state === "unknown"\) rrow\(r\.label, "unknown"\); \}\);/, "the classic panel says unknown through the same helper");
  console.log("#62 runtime wording cases passed");
}

// #50 / #83: the session id's short form is one shared function (the classic page's #sid reads
// it); the app shell shows no chip — its title menu carries the full id and the transcript path.
{
  assert.equal(snipId("530339ac-689c-4399-bef8-fd9f64101558"), "530339ac");
  assert.equal(snipId("rollout-2026-08-09T12-00-00-019b2c4e-1111-4222-8333-444455556666"), "019b2c4e");
  assert.equal(snipId("short-id"), "short-id");
  assert.equal(snipId("a-long-opaque-identifier"), "a-long-o");
  assert.equal(snipId(null), "");
  assert.doesNotMatch(shellSource, /sessionIdChip|showSessionId/, "no chip in the header (#83)");
  assert.match(viewSource, /data-session-copy-value="id"/, "the title menu carries the id");
  assert.match(viewSource, /data-copy-session="path"/, "…and copies the transcript path");
  const exportSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportSrc, /var snipId = shared\.snipId;/, "the classic page reads the shared shortener");
  console.log("#50/#83 session id cases passed");
}

// #54: the sidebar collapses into its icon rail by key from anywhere, and the rail's buttons
// all lead somewhere.
{
  const ev = (key, extra = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(resolveKey(ev("\\"), "view").action, "sidebar-toggle");
  assert.equal(resolveKey(ev("\\"), "list").action, "sidebar-toggle", "from the list too");
  assert.equal(resolveKey(ev("\\"), "view", { tagName: "INPUT" }), null, "never while typing");
  // It toggles what is shown (#s431 stage 3): the drawer through its handle, else the list and its rail,
  // so a rail the width holds is not saved as the reader's collapse.
  assert.match(appSource, /"sidebar-toggle": \(\) => \(listArranged\?\.list === "drawer" \? mobileShell\?\.toggle\(\) : toggleSidebar\(listArranged\?\.list === "rail"\)\)/, "the shell acts on it");
  assert.match(appSource, /page\.byId\("sidebarMiniWrite"\)\.onclick = \(\) => page\.byId\("writeSwitch"\)\.click\(\);/, "the rail's write button reaches the switch");
  assert.match(appSource, /page\.byId\("sidebarMiniSearch"\)\.onclick = openGlobalSearch;/, "…its search button the global search");
  assert.match(listSource, /filterMini\.onclick = \(\) => \{ [^\n]*openRailFlyout\("filter", filterMini, true\)/, "…its filter glyph the session filter, in the rail's flyout (#202 replaced the attention button; #300 the flyout)");
  const prodCss = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  // #91 → #202: the one control that changes what the list shows is lit when it does — the
  // session filter's glyph takes the primary tint, where the shell's own `.iconbtn:hover` is
  // the hover every button shares; the rail's glyph too.
  assert.match(prodCss, /\.iconbtn\.session-filter\.on\{background:var\(--primary-soft\);color:var\(--primary\);box-shadow:inset 0 0 0 1px color-mix\(in srgb,var\(--primary\) 55%,transparent\)\}/, "the filter glyph paints its lit state");
  assert.match(prodCss, /\.sidebar-mini-button\.filter-mini\.on\{color:var\(--primary\)\}/, "…the mini rail's glyph too");
  assert.doesNotMatch(prodCss, /attention-filter|hidden-filter|attention-mini|hidden-mini/, "no rule for the removed controls remains");
  // #210: the head's controls fit at every width the sidebar can be dragged to. #202's filter made
  // the row wider than the narrowest sidebar, and the last of them — the sidebar collapse — sat
  // outside it. The spacing is tighter everywhere, and below `SIDEBAR_TIGHT` the glyphs give up
  // four pixels each; nothing is hidden at any width.
  assert.match(appSource, /const SIDEBAR_TIGHT = 272;/, "the width where the full-size row stops fitting is named");
  assert.match(appSource, /app\.classList\.toggle\("sidebar-tight", width < SIDEBAR_TIGHT\);/, "…and the shell wears it as a class, from the one place that sets the width");
  assert.match(prodCss, /\.side-head\{padding-left:14px;padding-right:14px\}/, "the head's own padding is tighter");
  assert.match(prodCss, /\.head-actions\{gap:1px\}/, "…and so is the gap between the glyphs");
  assert.match(prodCss, /#app\.sidebar-tight \.side-head \.iconbtn\{width:30px;height:30px/, "…and in the tight state the glyphs themselves give up four pixels");
  assert.doesNotMatch(prodCss, /\.sidebar-tight[^{]*\{[^}]*display:none/, "nothing is hidden at any width — the controls shrink, they do not disappear");
  assert.match(appSource, /hintFor\("sidebar-toggle"\)/, "the key is discoverable on the control");
  console.log("#54 sidebar rail cases passed");
}

// #55/#148: the outline pane has TWO states — open and collapsed to its icon rail. #55 shipped a
// third (HIDDEN outright, the transcript taking the whole width) and the owner asked for it back
// out: three states need three affordances, and the X that reached the third read as "close"
// rather than "hide". These pins now assert the RETIREMENT as firmly as they once asserted the
// feature, so nothing reintroduces it by accident.
{
  const ev = (key, extra = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(resolveKey(ev("o"), "view").action, "navigator-toggle");
  assert.equal(resolveKey(ev("o"), "list").action, "navigator-toggle", "from the list too");
  assert.equal(resolveKey(ev("o"), "view", { tagName: "TEXTAREA" }), null, "never while typing");
  assert.match(viewSource, /"navigator-toggle": \(\) => toggleNavigator\(!uiState\.navigatorOpen\)/, "the key walks the two states it can reach");
  // #s431 stage 3: the reader's choice is what is remembered; the order then arranges the view again
  // (gliding, as a reader's own toggle does), and the outline is drawn as arranged.
  assert.match(viewSource, /^function toggleNavigator\(open\) \{\n(?:  \/\/.*\n)*  if \(open && !uiState\.navigatorOpen && !layout\.phone\(\) && !layout\.arrangement\(\)\?\.outlineCanOpen\) return;\n  const changed = uiState\.navigatorOpen !== open;\n  uiState\.navigatorOpen = open; persist\(\);\n(?:  \/\/.*\n)*  if \(changed\) say\(options\.onOutline, \{ wanted: open \}\);\n  layout\.glide\(\); layout\.decide\(\); renderNavigator\(\); paneLayoutChanged\(\{ decided: true \}\);\n\}$/m, "one path, remembered, said to the host before the view decides (so the room it makes is there), arranged, re-measured once its glide is done; opening refused only where the outline cannot open");
  assert.match(viewSource, /byId\("navigatorRailExpand"\)\.onclick = \(\) => toggleNavigator\(!uiState\.navigatorOpen\);/, "the glyphs' expand folds the outline for good while it is pressed, and opens it otherwise");
  assert.doesNotMatch(shellSource, /setNavigatorHidden/, "#148: the third state has no setter left");
  // #88: the column is an accordion — the transform that moved a head alone (and left its body
  // in flow above it) is gone; each card sticks at its own slot with a rising z-index.
  assert.doesNotMatch(shellSource, /head\.style\.transform/, "no head is moved by a transform any more");
  assert.match(viewSource, /card\.style\.setProperty\("--slot", `\$\{Math\.round\(slot\)\}px`\);\s*\n\s*card\.style\.zIndex = String\(\+\+depth\);/, "each card carries its slot and its depth");
  assert.doesNotMatch(shellSource, /--stack/, "…and no floor box: #139 removed it, since a drawer column never lifts a card above its slot");
  // #139 replaced #88's LANDING — a card that opens no longer has to be scrolled to its slot,
  // because a drawer opens where it already is and the slide holds the stack still.
  assert.doesNotMatch(shellSource, /landOutlineCard/, "no card is scrolled to its slot any more — the drawer opens in place");
  // #157: ONE number per pane, and the GESTURE is what moves it. A push spends on the drawers
  // first and only the remainder scrolls the column; a pull gives the scroll back before it
  // reopens, so the column retraces exactly. Driving it from `scrollTop` instead is what forced
  // the old spacer — closing removes content, so the offset ate the room it needed to keep going.
  assert.match(viewSource, /function routeDrawerDelta\(delta\) \{/, "one walk spends a delta on the panes, in the order their STATES imply");
  assert.match(viewSource, /const order = delta > 0 \? cards : \[\.\.\.cards\]\.reverse\(\);/, "…closing from the top, opening from the bottom, so a push and an equal pull cancel");
  assert.match(viewSource, /addEventListener\("wheel", event => \{/, "the reader's push is the input");
  assert.match(viewSource, /event\.preventDefault\(\);\n\}, \{ passive: false \}\);/, "…and the default never also lands, or a delta would be counted twice");
  assert.doesNotMatch(shellSource, /drawerSlide|outline-slide/, "the spacer is gone: nothing has to cancel a doubled movement any more");
  assert.doesNotMatch(shellSource, /drawerPrefix|slideDrawersTo/, "…and so is the budget-from-offset it existed to protect");
  assert.doesNotMatch(shellSource, /addEventListener\("scroll", applyDrawers/, "the column's own scroll no longer drives the panes");
  assert.match(viewSource, /const closing = dir === "closing" \? true : dir === "opening" \? false : open >= 0\.5;/, "part-way, the toggle follows the direction; with none, it makes the bigger visual change");
  assert.match(viewSource, /if \(open <= 0\) return setDrawerOpen\(key, 1\);\n  if \(open >= 1\) return setDrawerOpen\(key, 0\);/, "…and at either end it simply flips");
  const navCss = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(navCss, /\.session-navigator>\.outline-card\{position:sticky;top:var\(--slot,0px\);margin:0 0 8px;background:var\(--outline-surface,var\(--bg\)\)\}/, "the cards are sticky, opaque, and carry no top margin to push them off their slot");
  assert.doesNotMatch(navCss, /\.session-navigator:after\{content:""/, "the floor box is gone (#139) — it was dead scroll past the point where every drawer is shut");
  assert.doesNotMatch(navCss, /\.outline-slide\{/, "#157: no spacer rule survives either");
  // #167: the anchor is revealed on the block the pointer is over, not drawn on every one. A
  // hover RULE is the one thing a browser case cannot drive without synthesising a real pointer,
  // so it is pinned here — the case next door holds the half that is observable, that nothing is
  // drawn at rest.
  assert.match(navCss, /\.turn:hover>\.spot-link,\.turn:focus-within>\.spot-link,\.spot-link:focus-visible\{opacity:1\}/, "a turn reveals its own spot controls");
  assert.match(navCss, /\.renderer:hover>\.renderer-spot,\.renderer:focus-within>\.renderer-spot/, "…and so does a fold head");
  assert.match(navCss, /@media\(hover:none\)\{\.spot-link\{opacity:1\}\}/, "…while a device that cannot hover keeps both reachable: a turn's,");
  // #s573: …and a record's, whose override must come AFTER the rule that hides it at rest (the same
  // specificity, so the later one wins): before it, a sideways iPad spent a tap revealing it.
  const spotHidden = navCss.indexOf(".renderer>.renderer-spot{position:absolute;"), spotTouch = navCss.indexOf("@media(hover:none){.renderer>.renderer-spot{opacity:1}}");
  assert.ok(spotHidden >= 0 && spotTouch > spotHidden, "a record's # is drawn at rest on a touch screen, its override after the rule that hides it");
  // #s791: iOS leaves `:hover` on what was tapped last, so there a tapped # goes back to its resting
  // look once its copied mark goes (the browser case forces the hover a tap leaves, in both themes).
  assert.match(navCss, /@media\(hover:none\)\{\.spot-link:hover:not\(:focus-visible\)\{transform:none\}\.spot-link:hover:not\(:focus-visible\):not\(\.copied\):not\(\.on\)\{border-color:var\(--line\);background:var\(--bg\);color:var\(--faint\)\}\}/, "…and on a touch screen a hover leaves a # at its resting look");
  assert.doesNotMatch(shellSource, /uiState\.navigatorHidden/, "#148: no hidden flag is read anywhere");
  // The two affordances that remain have to BE there, since nothing else can reach the states.
  assert.match(viewSource, /byId\("navigatorClose"\)\.onclick = \(\) => toggleNavigator\(false\)/, "the caption collapses to the rail");
  assert.match(viewSource, /byId\("navigatorRailExpand"\)\.onclick = \(\) => toggleNavigator\(!uiState\.navigatorOpen\)/, "…and the rail expands back (#s431 stage 3: or, pressed while the width holds the outline, folds it for good)");
  assert.match(viewSource, /byId\("navigatorToggle"\)\?\.remove\(\)/, "#148: the top-bar toggle is removed at runtime — the demo shell it lives in is generated and never hand-edited");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.doesNotMatch(css, /navigator-hidden/, "#148: no CSS describes a state that cannot be reached");
  const stateSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8");
  assert.doesNotMatch(stateSrc, /am-prod-navigator-hidden/, "#148: nothing is remembered for a retired state");
  assert.match(stateSrc, /navigatorOpen/, "…while the two-state preference still is");
  console.log("#55/#148 outline pane cases passed");
}

// #56: the tasks pane's order — by group, then by id — as a pure function.
{
  const tasks = [
    { id: "10", status: "pending" }, { id: "2", status: "completed" }, { id: "u4", status: "pending" },
    { id: "7", status: "in_progress" }, { id: "1", status: "completed" }, { id: "3", status: "pending" },
    { id: "zeta", status: "pending" }, { id: "9", status: "parked" }, { id: "u1", status: "completed" },
  ];
  assert.deepEqual(taskOrder(tasks).map(r => r.task.id), ["1", "2", "u1", "7", "3", "10", "u4", "zeta", "9"], "completed, running, pending, other; numbers as numbers; plain before u; text after");
  assert.deepEqual(taskGroups(tasks).map(g => [g.key, g.rows.length]), [["completed", 3], ["in_progress", 1], ["pending", 4], ["other", 1]]);
  assert.deepEqual(taskOrder(tasks).map(r => r.index).slice(0, 2), [4, 1], "each row keeps the stream's index for its record target");
  assert.equal(taskGroupKey("Done"), "completed"); assert.equal(taskGroupKey("in-progress"), "in_progress"); assert.equal(taskGroupKey(undefined), "pending"); assert.equal(taskGroupKey("weird"), "other");
  const same = [{ id: "x", status: "pending" }, { id: "x", status: "pending" }];
  assert.deepEqual(taskOrder(same).map(r => r.index), [0, 1], "ties keep the stream's order");
  assert.deepEqual(taskGroups([]), [], "no tasks, no groups");
  assert.match(viewSource, /const afterFilter = taskGroups\(tasks\)\.filter\(group => group\.key === "other" \|\| shownGroups\.has\(group\.key\)\);/, "#186, as #218 leaves it: the pane filters the GROUPS, never the list — each row carries its index into `meta.tasks` and `data-task-open` hands that index straight back to `openTaskPopover`, so a filtered array would open the wrong task's details");
  assert.match(viewSource, /taskShown\.map\(group => `<div class="work-group" data-task-group="\$\{group\.key\}">/, "the pane renders the groups with a boundary");
  const stateSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8");
  assert.match(stateSource, /liveOnly: new Set\(json\("am-prod-live-only", \["tasks", "agents"\]\)\),/, "…live-only is ON for both panes by default (#186), and remembered per viewer like the other outline choices");
  // #215, the owner: the control moved out of the card head and into the outline's drop-down. It
  // was unfindable there (a faint dot beside the decorative dots the counts wear) and, once found,
  // unclickable — the head outranked it, so the pointer toggled the drawer instead.
  assert.doesNotMatch(shellSource, /button\.id = `\$\{key\}LiveOnly`;/, "the dot on the card head is gone (#215)");
  assert.match(viewSource, /const LIVE_ONLY_PANES = \{ agents: "running and waiting sub-agents" \};/, "…the panes that carry a single live box are named once (#s929: a waiting agent is live)");
  assert.match(viewSource, /if \(!on\) return row;/, "…a sub-row only while its pane is shown");
  // #218, the owner: "for tasks, I think we will need checkboxes for running and pending (not
  // active)". Live work is running work AND pending work, and a reader watching a queue separates
  // them. Three rows rather than two, because with only the live pair the completed tasks are an
  // implicit the control never mentions; the keys are the pane's own group keys so the menu and
  // the grouping cannot drift.
  assert.match(viewSource, /const TASK_GROUP_ROWS = \[\n\s*\{ key: "in_progress", label: "Running" \},\n\s*\{ key: "pending", label: "Pending" \},\n\s*\{ key: "completed", label: "Completed" \},\n\s*\];/, "the Tasks pane's filter is one row per state (#218)");
  assert.match(viewSource, /const afterFilter = taskGroups\(tasks\)\.filter\(group => group\.key === "other" \|\| shownGroups\.has\(group\.key\)\);/, "…and the pane shows the states the reader checked, with `other` always shown since no box would ever bring it back");
  assert.match(viewSource, /if \(!uiState\.taskGroupsShown\.size\) for \(const g of TASK_GROUP_ROWS\) uiState\.taskGroupsShown\.add\(g\.key\);/, "…never all three off, the same rule the session filter has (#202)");
  assert.match(stateSource, /taskGroupsShown: new Set\(json\("am-prod-task-groups", \["in_progress", "pending"\]\)\),/, "…running and pending by default, which is what the one box used to mean, and remembered");
  assert.match(stateSource, /localStorage\.setItem\("am-prod-task-groups", JSON\.stringify\(\[\.\.\.uiState\.taskGroupsShown\]\)\);/, "…and written, or it is a choice the reader makes again every reload");
  assert.match(viewSource, /recordState\.taskGroupCounts = Object\.fromEntries\(taskGroups\(tasks\)\.map\(g => \[g\.key, g\.rows\.length\]\)\);/, "…each row saying what its box is worth");
  // #217, the owner: "hide tasks on the tasks pane that says no title recorded in this session. It
  // is pointless to show those tasks." Out of the LIST, which is for scanning; the detail card
  // still says the absence honestly (#187/#188), because a card is opened deliberately.
  assert.match(viewSource, /const titled = row => !!\(row\.task\.subject \|\| row\.task\.title\);/, "a task with no recorded title stays out of the pane (#217)");
  assert.match(viewSource, /\.map\(group => \(\{ \.\.\.group, rows: group\.rows\.filter\(titled\) \}\)\)/, "…filtered per ROW, never out of `tasks`, because a row's index is what opens its details");
  assert.match(viewSource, /const untitledTasks = liveRows - count\(titledRows\);/, "…and counted apart from the filters' own hiding, since only theirs is the reader's to undo");
  // #s606, Hong: "there is no filter for top level tasks". Top-level only hides a task that follows
  // another up and keeps one no mark places; off by default, remembered, counted on its own.
  assert.match(viewSource, /const asked = row => !topLevelOnly \|\| !row\.task\.follows_up;/, "Top-level only hides the follow-ups and nothing else (#s606)");
  assert.match(viewSource, /const followUps = count\(titledRows\) - count\(taskShown\);/, "…counted apart from the states' and the untitled rule's hiding");
  assert.match(viewSource, /\$\{followUps \? "Nothing live and top-level" : "Nothing live"\} — /, "…and a pane both filters emptied says both, since a hidden follow-up may be live (#s606 review)");
  assert.match(stateSource, /taskTopLevel: json\("am-prod-task-top-level", false\) === true,/, "…off by default, and remembered");
  assert.match(stateSource, /localStorage\.setItem\("am-prod-task-top-level", JSON\.stringify\(uiState\.taskTopLevel\)\);/, "…and written");
  assert.match(viewSource, /data-live-only="\$\{escapeText\(key\)\}"/, "…as a checkbox row in the menu");
  assert.match(viewSource, /const live = event\.target\.closest\("\[data-live-only\]"\);/, "…handled before the pane toggle, since it sits inside that row's menu");
  assert.match(viewSource, /recordState\.hiddenByFilter = \{ tasks: liveTasksOnly \? hiddenTasks : 0, agents: liveAgentsOnly \? hiddenAgents : 0, followups: followUps \};/, "…and the row says how much the filter is holding back, which the head's counts cannot");
  const navCss215 = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(navCss215, /\.session-navigator>\.outline-card>\.outline-card-action\{z-index:3\}/, "a head's action outranks the head it sits on, or it answers no click at all (#215)");
  // #225, the owner: "the center on running tasks icon look weird and does not work." Two faults.
  // It aimed `taskCenterTarget` at the whole board and indexed that into a DOM holding only the
  // rows the filters left, so on any real session it landed on the wrong row or past the end. And
  // it still carried `data-slot="2"`, the outer position reserved for the live-only dot that left
  // in #215, which parked it in the middle of the counts.
  // #221: a first open with no cache waits on the server folding and highlighting the whole
  // transcript — 86 s for 400 MB, measured, against 0.4 s warm. The page was never blank ("Loading
  // session…" goes up on reset), but that message held for a minute and a half reads as a hang.
  // After a second and a bit with nothing arrived it becomes one that says the wait is a one-off.
  // Pinned here rather than in a browser case: making a fold take that long needs a fixture big
  // enough to make the case slow and the threshold flaky.
  const storeSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/record-store.js", import.meta.url), "utf8");
  assert.match(storeSource, /const WAITING_AFTER_MS = 1200;/, "the page waits a beat before explaining itself (#221)");
  assert.match(storeSource, /if \(!this\.records\.length\) \{\n\s*waited = setTimeout\(/, "…only on a FIRST pull, so a warm open never flashes a message");
  assert.match(storeSource, /if \(generation === this\.generation && !this\.records\.length\) this\.handlers\.waiting\?\.\(\);/, "…and only if nothing has arrived by then");
  assert.match(storeSource, /\} finally \{\n\s*clearTimeout\(waited\);/, "…cancelled however the pull ends, including by throwing");
  assert.match(viewSource, /waiting: \(\) => viewport\.showEmpty\(\n\s*"Reading this session for the first time",/, "…and the page says which wait this is");
  assert.match(viewSource, /every open after this is immediate/, "…and that it is a one-off, which is what stops it reading as broken");
  assert.match(viewSource, /recordState\.shownTaskRows = taskShown\.flatMap\(group => group\.rows\);/, "the pane records the rows it rendered (#225)");
  assert.match(viewSource, /const shown = recordState\.shownTaskRows \|\| \[\];\n\s*const target = taskCenterTarget\(shown\);/, "…and the centring control aims at those, not at the board behind them");
  assert.doesNotMatch(shellSource, /tasksCenter\.dataset\.slot/, "…from the only action slot there is, now that the dot is gone");
  // #226, the owner, after a click left the Tasks card sitting ON the Turns list: "The control
  // should not change drawer positions, only the items in the pane." It used to turn the pane on,
  // force its drawer fully open (#139) and open the whole column; one drawer opened without taking
  // room from the others overruns the column and the sticky cards ride over one another.
  assert.doesNotMatch(shellSource, /function centerTasks\(\)[\s\S]{0,900}?setDrawerOpen/, "the centring control does not move the drawers (#226)");
  assert.doesNotMatch(shellSource, /function centerTasks\(\)[\s\S]{0,900}?toggleNavigator/, "…nor opens the column the reader closed");
  assert.doesNotMatch(shellSource, /function centerTasks\(\)[\s\S]{0,900}?navCards\.add/, "…nor turns a pane back on");
  assert.doesNotMatch(navCss215, /outline-card-action\[data-slot="2"\]/, "…so the second slot's rule goes with it");
  assert.match(navCss215, /\.outline-card:has\(>\.outline-card-action\)>\.outline-card-head\{grid-template-columns:18px minmax\(0,1fr\) auto 24px 13px\}/, "…and a head carrying an action reserves a COLUMN for it, so the counts end before the glyph begins");
  assert.match(stateSource, /localStorage\.setItem\("am-prod-live-only", JSON\.stringify\(\[\.\.\.uiState\.liveOnly\]\)\);/, "…and `persist` actually writes it — a filter a reader must set again every reload is one they stop using");
  console.log("#56 task order cases passed");
}

// #58 / #59 / #74: plain outline panes — each list scrolls itself under a max-height, the
// column scrolls as a whole with the caption and the heads sticking in a stack, a head click
// toggles its own pane only, and nothing is shared between panes.
{
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  // #260: the column is NOT user-scrollable. A push is a budget spent closing drawers, and the
  // column's own offset moves only with what is left once they are shut — so a scrollbar drag or
  // a native wheel would be an offset the chain never sold, and the sticky heads slide out of
  // order over the body above. The chain still writes `scrollTop` programmatically; `hidden`
  // keeps that and takes away every other writer a user has.
  assert.match(css, /\.session-navigator\{display:flex;flex-direction:column;min-height:0;overflow-y:hidden\}/, "the column is moved by the chain, never by the reader scrolling it");
  assert.match(css, /\.session-navigator\.heads-tight\{padding-bottom:0\}/, "…and at a window too short for the shut chain the breathing room goes, because the heads fitting is the model's one requirement");
  // #261: nothing in a head may be wider than the head. A file a compaction put back into
  // context took the PATH as its title, and a path is one unbroken token — measured 92px past
  // the record's own right edge, the text running out over the page's ground.
  assert.match(css, /\.renderer-title\{color:var\(--faint\);font-weight:400;min-width:0;overflow-wrap:anywhere\}/, "a head's title wraps at any character, so a path cannot outgrow it");
  assert.match(css, /\.renderer-head\{max-width:100%;min-width:0\}/, "…and the head itself refuses to grow past the record it belongs to");
  const viewModelSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(viewModelSrc, /const view = rendererRecord\(record, "attachment", head\.att_kind === "edited" \? "changed on disk" : head\.att_kind \|\| "file"\);/, "…and every attachment takes the KIND as its title, not only a pointer (#254 did half of it, #261 the rest), an `edited` one saying what it is (#s296)");
  assert.match(viewSource, /function chainOffsetLimit\(nav\) \{/, "…with the ceiling enforced against the writers the chain cannot see — `scrollIntoView`, a focus ring, a drag");
  // #262: a hit inside a head's one-line target is unreachable — the span is `nowrap` with
  // `overflow-x:hidden`, measured 572px over a 44,782px command, and nothing writes its
  // scrollLeft. The reveal is UNCONDITIONAL on purpose: measuring "is it clipped" at that
  // moment reads the target before its collapsed style is applied and answers no.
  assert.match(viewSource, /function revealTargetHolding\(mark\) \{/, "a search hit inside a head's target opens that target out");
  assert.doesNotMatch(shellSource, /const target = mark\.closest\("\.renderer-target"\);\n  if \(!target \|\| target\.scrollWidth/, "…without asking whether it measures clipped, which it does not yet at that moment");
  assert.match(viewSource, /byId\("sessionNavigator"\)\.addEventListener\("scroll", holdColumnToTheChain\);/, "…on every scroll, not only after a wheel");
  assert.match(viewSource, /nav\.classList\.toggle\("heads-tight", top \+ shut \+ tail > nav\.clientHeight\);/, "…and the short window is decided against the padding the stylesheet wants at THIS width, read with the class off");
  assert.match(css, /\.session-navigator>\*\{flex:0 0 auto\}/, "every pane sits at its own height — nothing is shared");
  assert.match(css, /\.session-navigator>\.outline-caption\{position:sticky;top:0;/, "the caption sticks at the top");
  assert.match(css, /\.session-navigator>\.outline-card>\.outline-card-head\{position:relative;z-index:2;/, "a head sits above its own body…");
  assert.doesNotMatch(css, /outline-card-head\{position:sticky/, "…and is never sticky itself — the CARD is (#88), so a head can never leave the body it belongs to");
  assert.match(css, /\.navigator-list\{max-height:min\(48vh,560px\);overflow-y:auto;/, "a long list scrolls itself under a max-height");
  assert.doesNotMatch(css, /outline-card\.open\{flex:|\.focus\{flex:/, "no shared height, no focus share");
  assert.match(viewSource, /function stackOutlineHeads\(\) \{/, "the stack offsets are measured");
  assert.match(viewSource, /slot \+= shut \+ \(parseFloat\(getComputedStyle\(card\)\.marginBottom\) \|\| 0\);/, "…each slot the caption plus the COMPACTED CARDS and the gaps above it (#139, corrected in #214: the head's own height is 6px short of a compacted card, and three of them then came to rest 2px apart where the gap is 8), so a compacted card rests exactly on its slot");
  assert.match(viewSource, /byId\("sessionNavigator"\)\.addEventListener\("wheel", event => \{/, "…and the reader's PUSH spends on the panes (#157), never the offset, which closing would eat as it went");
  assert.match(viewSource, /toggleDrawer\(card\.dataset\.navCardToggle\);/, "a head opens and shuts ITS drawer, and nothing else changes")
  assert.doesNotMatch(shellSource, /navFocus|classList\.toggle\("focus"/, "no focus state");
  const stateSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8");
  assert.doesNotMatch(stateSrc, /navFocus/, "…nor remembered");
  assert.match(viewSource, /revealInPane\(row\)/, "the focused turn is revealed through the pane's own scroller");
  // #139/#157: a drawer's body has a HEIGHT, and the reader's PUSH is spent on those heights,
  // top-first. The gap never enters it, so it is the same at every openness. The scroll offset is
  // NOT the input — closing removes content, so spending the offset ate the room it needed to keep
  // going, and an invisible spacer had to re-add it, which froze the scroll extent and made three
  // shut panes unreachable (584px owed, 386px of range). A push has no such limit.
  assert.match(viewSource, /const move = Math\.min\(left, room\);\s*\n\s*left -= move;/, "a delta is spent pane by pane until it runs out");
  assert.match(viewSource, /const room = \(delta > 0 \? open : 1 - open\) \* natural;/, "…each pane offering only what it actually has left to give");
  assert.match(viewSource, /body\.style\.height = `\$\{Math\.round\(\(drawers\.natural\.get\(key\) \|\| 0\) \* drawerOpenOf\(key\)\)\}px`;/, "openness is a height, so a drawer can sit anywhere between open and shut");
  assert.match(viewSource, /function paintDrawerClasses\(\) \{/, "…and the state classes go on before anything measures, since the list's max-height is addressed to `.open`");
  assert.doesNotMatch(shellSource, /function paintDrawers\(\) \{[^}]*offsetHeight/, "the paint path reads no layout: a pane must not appear to move because its B was re-measured under it");
  assert.match(viewSource, /drawers\.dir\.set\(key, delta > 0 \? "closing" : "opening"\);/, "each pane remembers the direction of its last movement, for the toggle to complete");
  assert.match(viewSource, /if \(dy > 0\) \{\n    dy = routeDrawerDelta\(dy\);[\s\S]{0,200}?if \(dy > 0\) nav\.scrollTop \+= Math\.min\(dy, Math\.max\(0, cardTailOffset\(\)\)\);/, "a push closes first, and the REMAINDER scrolls the column only as far as there is a card to reveal (#214)");
  assert.match(viewSource, /const used = Math\.min\(nav\.scrollTop, -dy\);/, "…and a pull gives the scroll back before it reopens, so the column retraces exactly");
  // #157 → #206, the owner's flow model with the owner's amendment: a run of wheel events with no
  // real pause is ONE gesture and it owns WHERE IT BEGAN for its whole run — a gesture that began
  // inside a pane's body scrolls that pane and nothing else (no handover to the drawers when the
  // list ends, which is what the old friction guarded), and one that began anywhere else keeps
  // the chain even if the pointer lands in a pane while it continues. Stopping ends a gesture,
  // which is how a PART-WAY pane's clipped list is scrollable at all.
  assert.match(viewSource, /let wheelOwner = null;/, "a gesture owns a target for its whole run");
  assert.match(viewSource, /let wheelPane = null;/, "…and remembers the pane it began in");
  assert.match(viewSource, /wheelIdle = setTimeout\(\(\) => \{ wheelOwner = null; wheelPane = null; \}, WHEEL_IDLE_MS\);/, "…and a pause is what ends it");
  assert.match(viewSource, /wheelPane = paneBodyAt\(event\.target\);\n    wheelOwner = wheelPane \? "pane" : "chain";/, "where the gesture began decides what it drives (#206)");
  assert.match(viewSource, /if \(wheelOwner === "pane"\) \{\n    const list = listWithRoom\(wheelPane, dy\);\n(    \/\/ .*\n)*    if \(list\) \{ if \(list\.contains\(byId\("navigatorTurns"\)\)\) setTurnsFollow\(false\); return; \}/, "…a pane gesture scrolls the pane's own list, by the browser itself (and the Turns list, so scrolled, stops following, #s207)");
  assert.match(viewSource, /if \(list\) \{ if \(list\.contains\(byId\("navigatorTurns"\)\)\) setTurnsFollow\(false\); return; \}\n    event\.preventDefault\(\);/, "…and at the list's end the gesture is spent: the drawers never take over");
  assert.doesNotMatch(shellSource, /WHEEL_RESIST_PX|wheelResist/, "the friction went with the handover it guarded");
  assert.match(viewSource, /function drawersUnderNoPressure\(cards\) \{/, "a closing push leaves a wholly visible tail alone (#206)");
  assert.match(viewSource, /const exempt = delta > 0 \? drawersUnderNoPressure\(cards\) : new Set\(\);/, "…only when closing — a pull gives back in the order it took");
  assert.match(viewSource, /if \(exempt\.has\(card\)\) continue;/, "…and the walk skips them");
  // #214, the owner's report: the last pane kept "pushing" after it was wholly revealed, and it
  // came to rest ON the pane above it with the gap gone. Three things, all of them about the same
  // question the drawers already ask — is anything below asking for room?
  assert.match(viewSource, /function cardTailOffset\(\) \{/, "the remainder has somewhere real to go, or nowhere (#214)");
  assert.match(viewSource, /return cards\[cards\.length - 1\]\.getBoundingClientRect\(\)\.bottom - view\.bottom;/, "…measured against the LAST CARD's bottom, never the padding under it");
  assert.match(viewSource, /function reclaimColumnScroll\(\) \{/, "…and closing a drawer gives the offset back, since the padding keeps the browser's own clamp too high");
  assert.match(viewSource, /paintDrawers\(\);\n  reclaimColumnScroll\(\);/, "…on every gesture, not only at its end");
  assert.match(viewSource, /const shut = card\.getBoundingClientRect\(\)\.height - \(body \? body\.getBoundingClientRect\(\)\.height : 0\);/, "a slot steps by the card's SHUT height, measured as the card minus the body it shows");
  // #209: a spy that reads the DOM repaints when the TRANSACTION is done, not when the render is.
  // A transaction mounts, measures, then places — and `afterRender` fires before the placement, so
  // a spy that ran there can hold a reading from a window the place then moved.
  const engineSource209 = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(engineSource209, /afterTransaction\(\) \{\}/, "the engine offers the hook");
  assert.match(engineSource209, /if \(!this\.queued\.length && !this\.inFlight\(\)\) this\.afterTransaction\(\);/, "…called once the transaction is complete, not between queued ones, and never while a smooth write travels");
  assert.match(engineSource209, /this\.trace\("arrived"[\s\S]{0,400}?this\.afterTransaction\(\);/, "…and the arrival of that write calls it instead");
  assert.match(viewportSource, /afterTransaction\(\) \{ this\.actions\.afterTransaction\?\.\(\); \}/, "the shell's viewport forwards it");
  assert.match(viewSource, /afterTransaction: \(\) => \{[\s\S]{0,250}?const p = viewport\.position; if \(p && p\.key\) queueTurn\(updateTurnBar\(p\.key\)\); wantWindow\(\);\s*\}/, "…and the shell repaints the bar from the ENGINE's belief, the turn its host hears too (#s429 stage 6; and, #s277, asks the store for what the window shows)");
  assert.match(viewSource, /return currentTurnIndex\(units, atKey === undefined \? unitAtTop\(\) : keyAtSpyLine\(atKey\)\);/, "…which is what the key argument is for: no layout read at the boundary");
  // #s450 reads the key at the spy's line from the engine's own heights: no rect, no offset.
  const spyLine450 = viewSource.match(/function keyAtSpyLine\(key\) \{[\s\S]*?\n\}/)?.[0] || "";
  assert.ok(spyLine450, "the walk to the spy's line exists");
  assert.doesNotMatch(spyLine450, /getBoundingClientRect|scrollTop|offsetTop|offsetHeight|clientHeight/, "…and reads no layout: the position, the engine's heights and the landing's declared padding");
  assert.doesNotMatch(classicExportSource, /afterTransaction\(\) \{/, "the classic page does NOT spy at the boundary — its spy measures rects, and forcing that flush there moved the reader");
  assert.match(css, /\.session-navigator\{overflow-anchor:none\}/, "scroll anchoring would fight a body that is changing height");
  assert.doesNotMatch(css, /\.navigator-list\{[^}]*overscroll-behavior:contain/, "the list never contains its overscroll — the wheel reaches the chain once the list is at its end");
  console.log("#58/#59/#74 outline pane cases passed");
}

// #57: where the tasks pane centers — the running run's middle, else the done/pending boundary.
{
  const rows = statuses => taskOrder(statuses.map((status, i) => ({ id: String(i + 1), status })));
  assert.deepEqual(taskCenterTarget(rows(["completed", "completed", "in_progress", "in_progress", "in_progress", "pending"])), { index: 3, edge: "middle", why: "running" });
  assert.deepEqual(taskCenterTarget(rows(["completed", "in_progress", "pending", "pending"])), { index: 1, edge: "middle", why: "running" }, "one running row is its own middle");
  assert.deepEqual(taskCenterTarget(rows(["completed", "completed", "pending", "pending", "pending"])), { index: 2, edge: "top", why: "boundary" }, "none running: the first pending row's top is the boundary");
  assert.deepEqual(taskCenterTarget(rows(["completed", "completed"])), { index: 1, edge: "bottom", why: "all-done" });
  assert.deepEqual(taskCenterTarget(rows(["pending", "pending"])), { index: 0, edge: "top", why: "all-pending" });
  assert.equal(taskCenterTarget([]), null);
  const ev = (key, extra = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(resolveKey(ev("c"), "view").action, "tasks-center");
  assert.equal(resolveKey(ev("c"), "list"), null, "a view key");
  assert.match(viewSource, /"tasks-center": \(\) => centerTasks\(\)/, "the shell acts on it");
  assert.match(viewSource, /pane\.scrollTop \+= edge - \(p\.top \+ p\.height \/ 2\);/, "the pane's own scroller moves");
  assert.match(viewSource, /!node\.contains\(transcript\)/, "…never the transcript's");
  assert.match(viewSource, /hintFor\("tasks-center"\)/, "the key is discoverable on the control");
  console.log("#57 tasks center cases passed");
}

// #60: a task's details, as the popover shows them — DOM-free.
{
  const d = taskDetails({ id: "52", subject: "Fix the parser", description: "First paragraph\nwraps here.\n\nSecond paragraph.", active_form: "Fixing the parser", status: "in_progress", blocked_by: ["54"], blocks: ["57", "58"] }, 41);
  assert.equal(d.subject, "Fix the parser"); assert.equal(d.label, "Running"); assert.equal(d.status, "in_progress");
  assert.deepEqual(d.paragraphs, ["First paragraph wraps here.", "Second paragraph."], "blank lines split paragraphs, single newlines join");
  assert.equal(d.activeForm, "Fixing the parser"); assert.deepEqual(d.blockedBy, ["54"]); assert.deepEqual(d.blocks, ["57", "58"]); assert.equal(d.target, 41);
  const bare = taskDetails({ id: "7", status: "completed" }, null);
  assert.equal(bare.subject, "Task 7"); assert.equal(bare.label, "Completed"); assert.deepEqual(bare.paragraphs, []); assert.equal(bare.target, null);
  assert.equal(taskDetails({ id: "1", status: "parked" }).label, "parked", "an unknown status shows as itself");
  assert.match(viewSource, /data-task-open="\$\{index\}" title="Task details" aria-haspopup="dialog"/, "a row opens the details");
  assert.doesNotMatch(shellSource, /class="work-task-head" \$\{nav\}/, "…and no longer jumps by itself");
  assert.match(viewSource, /class="task-popover-jump" data-task-record="\$\{d\.target\}"/, "the jump is an action inside the popover");
  assert.match(viewSource, /if \(viewEscape\(event\) && !taskPopover\.hidden\)/, "Escape dismisses it, while the reader works in the view (#s535)");
  assert.match(viewSource, /data-task-key="\$\{escapeText\(String\(task\.id \?\? index\)\)\}" data-task-open="\$\{index\}"/, "a row carries its task's key (#s756)");
  assert.match(viewSource, /tasks\.findIndex\(\(t, i\) => String\(t\.id \?\? i\) === key\)/, "a row the tap's click took out of the page opens the task its key names now (#s756)");
  assert.match(viewSource, /if \(restoreFocus\) taskOpenerNow\(\)\?\.focus\(\);/, "focus returns to the row");
  assert.match(viewSource, /if \(taskPopoverOpener\?\.isConnected && taskPopoverOpener\.matches\("\[data-task-key\]"\)\) return taskPopoverOpener;[\s\S]{0,200}row\.dataset\.taskKey === taskPopoverKey/, "…the one it was opened from while that row is in the page, before the row drawn for its task since");
  assert.match(viewSource, /data-task-find="\$\{escapeText\(key\)\}"/, "the card's Go to the turn names its task by key, not its place in the list (#s756)");
  assert.match(viewSource, /reset: \(\) => \{ lastRecordCount = -1; closeTaskPopover\(false\);/, "a reset closes an open task card, so focus never goes back to a row of another session (#s756)");
  assert.match(viewSource, /\[\.\.\.rows\]\.find\(row => row\.dataset\.taskKey === taskPopoverKey\)/, "…or to the row drawn for its task since it was opened (#s756)");
  console.log("#60 task details cases passed");
}

// #61: the agents pane's row switches the view to the sub-agent; the spawn jump is secondary.
{
  assert.match(viewSource, /<button class="outline-agent" type="button" data-child-outline="\$\{escapeText\(agent\.id\)\}" title="Open the sub-agent's transcript">/, "the row itself opens the child's transcript");
  assert.match(viewSource, /<button class="outline-agent-spawn" type="button" data-agent-record="\$\{target\}"/, "…and the spawn point is a control of its own");
  assert.match(viewSource, /const spawn = target == null \? "" : /, "shown only when the record stream kept the spawn point");
  console.log("#61 agents pane cases passed");
}

// #67 / #68 / #69: the info pane shows only what the shell does not, with the cached-read and
// compaction facts; the turns pane shows compactions as epoch ticks.
{
  // #170 went further than "only what the shell does not": the whole SESSION group is gone, and
  // that is what the audit for moving Info out of the drawer stack found — status is already the
  // topbar chip and the tree row chip, turns is on the Turns head, children is on the Agents
  // head. The rule this pinned still holds, more strongly: the pane repeats nothing.
  assert.doesNotMatch(shellSource, /group\("Session",/, "the Session group is gone — every row of it was already ambient within 40px");
  assert.match(viewSource, /paintOutlineFooter\(row, usage\);/, "cost and context left are painted into the footer strip, where they stay visible");
  assert.match(viewSource, /costDisplay\(row, true\)/, "…and the shared formatter abbreviates complete or partial cost for the 40px rail");
  assert.match(viewSource, /display\.kind === "priced"/, "only a complete total is split into own and sub-agent components");
  assert.match(viewSource, /\["cache read", usage\.cache_read\], \.\.\.\(usage\.compacted \? \[\["compacted", usage\.compacted\]\] : \[\]\)/, "cached-read tokens and the compaction summary, when there is one");
  assert.match(viewSource, /if \(record\.kind === "compaction"\) epochs\.push\(\{ at: i, tick: compactionTick\(record\.head \|\| \{\}\) \}\)/, "a compaction becomes an epoch tick from the record's facts");
  assert.match(viewSource, /<button class="outline-epoch\$\{r\.pending \? " outline-turn-pending" : ""\}" type="button" data-turn-record="\$\{r\.at\}"/, "…that jumps to the compaction record (#s276: marked while its record is still coming)");
  console.log("#67/#68/#69 info and turns pane cases passed");
}

// #75 / #76: the sidebar head's three controls carry a glyph and a name.
{
  assert.match(appSource, /\["themeBtn", "moon", "Toggle light and dark"\], \["sidebarCollapse", "sidebar", "Collapse the session list into its icon rail"\]/, "theme and the sidebar collapse are drawn and named by the app");
  assert.match(appSource, /if \(!button\.querySelector\("svg"\)\) button\.innerHTML = svg\(icon\);/, "…a glyph where the shell left none");
  // Collapse all is the list's (#s430 stage 3), which draws it from its own markup.
  assert.match(listSource, /collapseBtn\.innerHTML = svg\("collapseStack"\);\ncollapseBtn\.setAttribute\("aria-label", "Collapse every group"\);\ncollapseBtn\.title = "Collapse every group";/, "collapse-all is drawn and named by the list");
  const iconsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/icons.js", import.meta.url), "utf8");
  for (const name of ["moon", "collapseStack", "sidebar"]) assert.ok(iconsSrc.includes(name + ":'"), `the ${name} glyph exists — svg() would otherwise draw the info glyph`);
  console.log("#75/#76 sidebar head controls cases passed");
}

// #84: the records a session opens with are never "new"; only later growth counts.
{
  assert.match(viewSource, /const opening = lastRecordCount < 0;/, "the first apply after a reset is the open");
  assert.match(viewSource, /if \(!wasFollowing && delta && !opening\) recordState\.newRecords \+= delta;/, "…and is not counted");
  assert.match(viewSource, /reset: \(\) => \{ lastRecordCount = -1;/, "a reset re-arms the open");
  console.log("#84 first-open cases passed");
}

// #82: the way back from a sub-agent is visible and named, known even when the child was opened
// first, and `u` goes up.
{
  const ev = (key, extra = {}) => ({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...extra });
  assert.equal(resolveKey(ev("u"), "view").action, "parent");
  assert.match(viewSource, /parentBtn\.classList\.remove\("compat-hidden"\);/, "the control is un-hidden — the reference's !important rule hid it");
  assert.match(viewSource, /<span class="session-parent-label">Parent session<\/span>/, "…and says what it does");
  // #143: EVERY descent records the way back, through one door. The hint used to be set at the
  // Agents pane alone, so a reader who went down from a workflow's fleet roster arrived with no
  // way back; and selecting from the sidebar must NOT record one, since that is not a descent.
  assert.match(viewSource, /function descendTo\(childId\) \{ if \(!childId\) return; parentHints\.set\(childId, selectedId\(\)\); selectSession\(childId, true\); \}/, "one descent helper records the way back");
  assert.match(viewSource, /openChild: id => descendTo\(id\),/, "a fleet row and an 'open child' button descend through it");
  // …and the plain click has to stay IN-PAGE, or the anchor's navigation reloads the shell and
  // takes the in-memory hint with it. A modified click still belongs to the browser.
  const componentsSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(componentsSource, /if \(event\.metaKey \|\| event\.ctrlKey \|\| event\.shiftKey \|\| event\.altKey \|\| event\.button !== 0\) return;\s*\n\s*event\.preventDefault\(\);\s*\n\s*actions\.openChild/, "a plain fleet-row click is handled in-page; a modified one is left to the browser");
  assert.match(viewSource, /closest\("\[data-child-outline\]"\); if \(child\) \{ descendTo\(child\.dataset\.childOutline\); return; \}/, "…and so does the agents pane");
  assert.match(viewSource, /const parent = known \|\| \(hint \? \{ id: hint, title: sessionRow\(hint\)\?\.name \|\| hint \} : null\);/, "…and used when the meta has no ancestry");
  assert.match(viewSource, /"parent": \(\) => \{ if \(parentBtn\.dataset\.parent\) selectSession\(parentBtn\.dataset\.parent, true\); \}/, "the key goes up");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.session-parent\.is-live\{display:inline-flex;/, "shown as a labelled control");
  console.log("#82 parent control cases passed");
}

// #79: a stamped reveal opens any existing offered path; the refusal blames nothing but a gone path.
{
  const viewer = readFileSync(new URL("../../claude-monitor/src/codex-ui/attachment-viewer.js", import.meta.url), "utf8");
  assert.match(viewer, /"Nothing to reveal — the path is gone"/, "the message names the one remaining reason");
  assert.doesNotMatch(viewer, /outside what this monitor may reveal/, "…and no longer a containment that is gone");
  const serve = readFileSync(new URL("../../claude-replay-html/src/html_export/serve.rs", import.meta.url), "utf8");
  assert.match(serve, /fn revealable\(&self, want: &Path\) -> Option<PathBuf>/, "the stamped reveal's own rule");
  assert.match(serve, /if let Some\(real\) = live\.revealable\(path\)/, "…is what the route asks");
  console.log("#79 reveal cases passed");
}

// #s221/#s222/#s223: an image is a thumbnail one click from the right pane; consecutive images are
// one event with a count, a strip and Open all; and nothing is fetched to draw a thumbnail (#80).
{
  const img = (id, extra = {}) => ({ view: { id, attachment: { att_kind: "image", att_name: `${id}.png`, att_datauri: "data:image/png;base64,AAAA", ...extra } } });
  const plain = id => ({ view: { id, t: "tool", renderer: "bash" } });
  const groups = [img("b1"), img("b2"), img("b3"), plain("b4"), img("b5"), plain("b6"), img("b7"), img("b8")].map((item, i) => ({ run: false, item: { index: i + 10, ...item } }));
  const grouped = groupImageRuns(groups);
  assert.deepEqual(grouped.map(g => g.images ? `run:${g.images.map(x => x.view.id).join(",")}` : g.item.view.id), ["run:b1,b2,b3", "b4", "b5", "b6", "run:b7,b8"], "consecutive images become one event; a lone image stays a row of its own");
  const run = imageRunHtml(grouped[0].images);
  assert.match(run, /data-image-run="3"/, "the run says how many");
  assert.match(run, /<span class="image-run-lead">3 images<\/span>/, "…in words");
  assert.match(run, /data-open-all="b1 b2 b3"/, "Open all names every image, in order (#s222)");
  assert.equal((run.match(/class="image-thumb" data-block-index="\d+" data-record-id="b\d"/g) || []).length, 3, "each thumbnail IS its record's row, so a #b… link and a search mark find it");
  assert.doesNotMatch(run.replace(/<button type="button" class="image-thumb"[^>]*>/g, ""), /data-block-index/, "…and the wrapper carries no block index, which would make the thumbnails nested rows");
  const lone = imageThumbHtml(img("b5").view);
  assert.doesNotMatch(lone, /data-block-index/, "a lone image's thumbnail sits inside its own row and is not a second one");
  assert.match(lone, /data-attachment-action="image"/, "a click opens the image (in the pane, app.js)");
  assert.doesNotMatch(lone, /data-image-toggle/, "no Show/Hide step (#s223)");
  // #80's ruling: unfolding many images must not download them. A thumbnail is drawn only from
  // bytes the page already holds; an image known only by a path shows its name and fetches nothing.
  const pathOnly = imageThumbHtml({ id: "b9", attachment: { att_kind: "image", att_name: "shot.png", att_path: "/tmp/shot.png", att_fsig: "sig" } });
  assert.doesNotMatch(pathOnly, /<img|\/file\?/, "a path-only image draws no <img> and asks /file for nothing");
  assert.match(pathOnly, /class="image-thumb-name">shot\.png</, "…it shows its name");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /if \(action === "image"\) preview\.open\(paneImageItem\(item, shown\)\);/, "an image click opens the right pane, not the lightbox (#s223)");
  assert.match(viewSrc, /if \(fileUrl && pane\.data\) \{ pane\.fallback = pane\.data; pane\.data = undefined; \}/, "…from the saved original first, the transcript copy kept as its fallback (#324)");
  const preview = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(preview, /if \(item\.fallback\) \{ this\.show\(item, null, item\.fallback, `\$\{error\.gone \? "The original is gone" : "The original could not be read"\}: this is the copy saved with the session\.`\); return; \}/, "…which the pane shows when the original cannot be read, saying why");
  assert.match(preview, /\{ gone: true \}\);/, "…a 410 marks the refusal gone, so the note says gone only then");
  assert.match(preview, /<div class="image-zoom" data-zoom-bar hidden>/, "the pane carries the lightbox's zoom bar, since every image opens there (#228 through #s223)");
  assert.match(preview, /if \(how === "in"\) view\.zoomBy\(1\.25\);/, "…and its buttons drive the shared engine");
  assert.match(preview, /this\.uiState\.previewTabs = this\.uiState\.previewTabs\.filter\(tab => !opened\.has\(tab\.id\)\)\.concat\(items\.map\(item => \(open\.has\(item\.id\) \? Object\.assign\(open\.get\(item\.id\), \{ name: item\.name \}\) : item\)\)\);/, "Open all puts its tabs in the block's order, reusing a tab already open (#s222)");
  assert.match(viewSrc, /name: `\$\{item\.name\} \$\{at \+ 1\}\/\$\{items\.length\}`/, "a group's tabs say which of the group each is, since its images share one name (#s222)");
  const compSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(compSrc, /<span class="renderer-open-all" role="button" data-open-files=/, "a send's Open all rides its head, so a folded card still offers it (#s222)");
  assert.doesNotMatch(compSrc, /renderer-delivered-open-all/, "…and only there, never hidden in the folded body");
  assert.match(preview, /const cap = Math\.max\(SESSION_TAB_LIMIT, items\.length\);/, "Open all keeps every tab it opens, past the usual cap (#s222)");
  console.log("#s221 image group cases passed");
}

// #77: expand-all beside collapse-all.
{
  assert.match(listSource, /expandBtn\.onclick = \(\) => \{ indexState\.collapsed\.clear\(\); persist\(\); renderTree\(\); \};/, "expand-all clears every fold and remembers it");
  assert.match(listSource, /^controls\.append\(collapseBtn, expandBtn\);$/m, "…beside collapse-all");
  assert.match(listSource, /expandBtn\.innerHTML = svg\("expandStack"\);/, "…with a glyph the sprite has");
  const iconsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/icons.js", import.meta.url), "utf8");
  assert.ok(iconsSrc.includes("expandStack:'"), "the expandStack glyph exists");
  console.log("#77 expand-all cases passed");
}

// #78: the published-artifact roster — grouped by URL, republishes counted, first-seen order,
// nested blocks walked — and the always-present header control.
{
  const pub = (url, name, extra = {}) => ({ kind: "tool", head: { artifact: { url, name, ...extra } } });
  const records = [
    { kind: "user" },
    pub("https://a/1", "deck", { icon: "📊", desc: "first" }),
    { kind: "act", body: [{ p: "blocks", items: [pub("https://a/2", "notes")] }] },
    pub("https://a/1", "deck v2", { desc: "again" }),
    { kind: "assistant" },
  ];
  const rows = artifactRoster(records);
  assert.deepEqual(rows.map(r => [r.url, r.count, r.name, r.icon, r.desc, r.at]), [["https://a/1", 2, "deck v2", "📊", "again", 3], ["https://a/2", 1, "notes", "", "", 2]], "one row per URL, first-seen order, republishes counted, latest name kept, nested blocks walked, last publishing record kept");
  assert.deepEqual(artifactRoster([]), []);
  // #95: the roster is the right pane's pinned first tab, not a header menu.
  assert.ok(!/artifactsBtn|artifactsMenu/.test(shellSource) && !/artifacts-btn|artifacts-menu/.test(productionCss), "the header control is gone");
  assert.match(viewSource, /preview\.setRoster\(recordState\.session === selectedId\(\) \? artifactRoster\(recordState\.records, owedIndex\(\)\?\.artifacts, scanFrom\(\)\) : \[\]\)/, "the header render hands the roster to the pane (scanning above the index's boundary while it answers for the head, #s277)");
  assert.match(previewSource, /class="preview-tab sv-pinned \$\{roster \? "on" : ""\}" data-preview-tab="\$\{ROSTER_ID\}"/, "…which pins it as a tab");
  assert.match(previewSource, /<span class="preview-tab-label">Artifacts \(\$\{this\.roster\.length\}\)<\/span>/, "…labelled with the count");
  assert.match(previewSource, /const roster = !item && this\.roster\.length > 0;/, "…and shown when no file tab is selected, so an opened pane lands on it");
  // #336, the owner: the badge counting published artifacts read "1" over a pane holding five
  // files. It counts the DOCUMENTS open in the pane; the roster counts itself on its own tab.
  assert.match(previewSource, /className: "preview-badge" \}\)\)\)\.textContent = String\(open\)/, "the pane's button counts the documents open in it");
  assert.match(previewSource, /const open = this\.uiState\.previewTabs\.length/, "…its tabs, not the published artifacts");
  assert.match(previewSource, /if \(key === this\.rosterKey\) return;/, "an unchanged roster re-renders nothing — an open file tab is not re-fetched underneath the reader");
  assert.match(previewSource, /<a href="\$\{escapeText\(r\.url\)\}" target="_blank" rel="noopener"/, "a row is a link in a new tab");
  assert.match(previewSource, /this\.actions\.jumpToRecord\?\.\(Number\(jump\.dataset\.artifactRecord\)\)/, "…with a jump to the publishing record");
  assert.match(viewSource, /jumpToRecord: at => jumpOrFetch\(at, "artifact"\)/, "…which the app wires to the viewport (reading its turn first while it is on its way, #s277)");
  console.log("#78 / #95 artifact roster cases passed");
}

// #86 / #87: the tick is a glyph and "from → to" in the rows' type — no prose — from structured
// head fields; the Outline caption takes the page background.
{
  assert.equal(humanTokens(0), "0"); assert.equal(humanTokens(999), "999"); assert.equal(humanTokens(8617), "8.6K"); assert.equal(humanTokens(594718), "594.7K"); assert.equal(humanTokens(1_200_000), "1.20M");
  const auto = compactionTick({ compact_trigger: "auto", compact_pre: 594718, compact_post: 8617 });
  assert.deepEqual(auto, { trigger: "auto", glyph: "⟳", title: "Compacted automatically — the context filled", sizes: "594.7K → 8.6K" });
  const manual = compactionTick({ compact_trigger: "manual" });
  assert.equal(manual.glyph, "✂"); assert.equal(manual.sizes, "", "no sizes when the record has none");
  assert.equal(compactionTick({}).trigger, "auto", "an unknown trigger reads as automatic");
  // #s828: the cause a compaction's notice named replaces "the context filled", and only for auto.
  assert.deepEqual(compactionTick({ compact_trigger: "auto", compact_cause: "away", compact_pre: 594718, compact_post: 8617 }), { trigger: "auto", glyph: "⟳", title: "Compacted automatically while the person was away", sizes: "594.7K → 8.6K" });
  assert.equal(compactionTick({ compact_trigger: "auto", compact_cause: "cache" }).title, "Compacted automatically after the prompt cache expired");
  assert.equal(compactionTick({ compact_trigger: "auto", compact_cause: "toString" }).title, "Compacted automatically — the context filled", "a cause not known here says what it always did");
  assert.equal(compactionTick({ compact_trigger: "manual", compact_cause: "away" }).title, "Compacted by hand (/compact)", "a compaction asked for by hand stays one");
  // #s754: a notice from agent-accounts is a tick of the same shape, the tool's glyph and its kind.
  assert.deepEqual(noticeTick({ kind: "called-off", headline: "The move is called off." }), { glyph: "⚇", title: "The move is called off.", sizes: "called off", what: "notice" });
  assert.equal(noticeTick({}).title, "A notice from agent-accounts", "an index entry with no headline still names the tool");
  assert.match(viewSource, /else if \(record\.kind === "notice"\) epochs\.push\(\{ at: i, tick: noticeTick\(record\.notice \|\| \{\}\) \}\)/, "a notice becomes a tick from the record's facts");
  assert.match(viewSource, /for \(const n of owedIndex\(\)\?\.notices \|\| \[\]\)/, "…and from the turn index while its record is still coming");
  const notice = viewRecord({ t: "block", kind: "notice", id: "b9", head: { summary: "Moved to B." }, notice: { kind: "moved" }, body: [{ p: "md", h: "<p>Carry on.</p>" }] });
  assert.equal(notice.renderer, "notice", "a step of its own renderer, never the person's turn");
  assert.equal(notice.t, "tool");
  assert.equal(notice.name, "agent-accounts");
  assert.equal(notice.summary, "Moved to B.", "headed by what it says");
  assert.match(viewSource, /<span class="outline-epoch-glyph" aria-hidden="true">\$\{r\.tick\.glyph\}<\/span>/, "the glyph");
  assert.match(viewSource, /<span class="outline-epoch-sizes">\$\{escapeText\(r\.tick\.sizes\)\}<\/span>/, "…and the sizes");
  assert.doesNotMatch(shellSource, /context compacted/, "…and no prose");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.outline-epoch\{[^}]*font-size:11\.5px;line-height:1\.4;/, "the rows' own type (the reference's final .outline-label size)");
  assert.match(css, /\.session-navigator>\.outline-caption\{position:sticky;top:0;z-index:20;background:var\(--bg\)\}/, "the Outline caption takes the page background (#87)");
  const modRs = readFileSync(new URL("../../claude-replay-html/src/html_export/mod.rs", import.meta.url), "utf8");
  assert.match(modRs, /head\.insert\("compact_trigger"\.into\(\), json!\(trigger\.as_str\(\)\)\);/, "the wire carries the trigger");
  assert.match(modRs, /head\.insert\("compact_cause"\.into\(\), json!\(cause\.as_str\(\)\)\);/, "…and the cause (#s828)");
  console.log("#86/#87 compaction tick cases passed");
}

// #98: the reader's anchor is the first visible ROW, kept fresh for changes nobody asked for,
// and the scrollbar thumb owns the position while it is held.
{
  // The rules moved into the shared engine with #107 step 4; the app shell's viewport is its
  // consumer, so each pin now reads whichever file OWNS the rule.
  const src = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const vpSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  // The rule is the shared module's since #107; this page measures the rects and reads it.
  assert.match(src, /const rowIn = element => firstVisible\(\[\.\.\.element\.querySelectorAll\("\[data-block-index\]"\)\]\.map\(rects\), seenFrom, Infinity, 1, true\);/, "the anchor descends to the first visible row of the unit (visible: below any bar over the view's top, #s986)");
  assert.match(src, /const seenFrom = viewportTop \+ this\.band\(\);/, "…which is where the capture judges what is in sight (#s986)");
  assert.match(src, /for \(let scope = child; scope\.top < seenFrom; scope = row\) \{\n\s+const inner = rowIn\(scope\.element\);\n\s+if \(!inner\) break;\n\s+row = inner;\n\s+\}/, "ONE predicate from the ITEM down: refine only while the thing being held STRADDLES the edge. Descending reaches the nested record the reader is inside rather than its wrapper (#177); STOPPING keeps a record whose own top is visible as the anchor, instead of handing it to a child below the head being read (#178, measured at 420px on the classic page)");
  assert.equal(firstVisible([{ index: 0, top: 900, bottom: 1000, height: 100 }], 0, 500, 1, false), null, "a unit below the viewport is no anchor — the scroll offset places the window");
  assert.match(src, /const row = item\.querySelector\(`\[data-block-index="\$\{position\.block\}"\]`\);/, "…and the placement puts that row back");
  assert.match(src, /measureNow\(\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) \{ this\.wasHidden = true; return; \}\n    this\.inReport\(\(\) => this\.transact\("measure", \{ spontaneous: true, measure: true \}\)\);/, "an observer-driven measure is a transaction on a change that already moved the DOM…");
  // #s464: a scroller its host hid has no box; every item reads as its margins and the offset as 0.
  // The engine measures nothing there, reads no position and writes none, and the first transaction
  // with the box back places `P` as it stood, reading no drift in the offset the browser gave it.
  assert.match(src, /measureMounted\(\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) return false;/, "a hidden scroller teaches no height");
  assert.match(src, /if \(!this\.laidOut\(\) \|\| this\.wasHidden\) return this\.position;/, "nor reads a position");
  assert.match(src, /syncPosition\(placed = null\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) return;/, "nor re-reads one");
  assert.match(src, /let placed = !shown \? "hidden" : quiet && p0 && \(p0\.source === "tail" \|\| holdTail\) && !returning \? "quiet" : this\.placeAfter\(/, "nor places; shown again, it places even the tail");
  assert.match(src, /const moved = p0 && p0\.at != null && !p0\.commanded && !this\.inFlight\(\) && !returning \? startTop - p0\.at : 0;/, "and reads no drift of the reader's in the offset the box came back with");
  assert.match(src, /remeasure\(options = \{\}\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) return;/, "a remeasure without a width keeps every height");
  assert.match(src, /if \(returning && !options\.range\) options = \{ \.\.\.options, range: p => this\.rangeFor\(p\) \};/, "shown again, the window is mounted for the viewport the box came back with");
  assert.match(src, /onScroll\(event\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) return;/, "and an offset the hidden box lost is no scroll of the reader's");
  // The review of b65a0e52: what a hidden transaction still did, each now held.
  assert.match(src, /if \(!shown && p0 && p0\.source !== "tail"\) this\.position = p0;/, "a prepend while hidden translates the kept P");
  assert.match(src, /: p\.top != null \? p\.top - marginTop\(\[\.\.\.this\.mount\.children\]\.find\(child => Number\(child\.dataset\.unitIndex\) === p\.index\)\)\n\s*: p\.offset != null \? -p\.offset : null;\n(?:\s*\/\/.*\n)*\s*const at = this\.readTop\(\);\n\s*const top = this\.laidOut\(\) \|\| slot == null\n\s*\? next\.getBoundingClientRect\(\)\.top - this\.frame\.viewportTop\(\) \+ this\.frame\.scrollTop\(\) - at\n\s*: slot \+ \(this\.prefix\[from \+ 1\] \|\| 0\) - \(this\.prefix\[p\.index\] \|\| 0\) \+ marginTop\(next\);/, "…and a reader on the pending card is placed from the sums and the two items' top margins (an anchor's top, or a model position's offset), not a rect with no size");
  assert.match(src, /if \(returning\) \{ this\.forgetWrites\(\); this\.unheard = null; \}/, "a smooth write the hide stopped is over, and so is the wait for a late event (#s481)");
  assert.match(src, /if \(returning\) this\.cameBack\(\);/, "back from hidden, the page's pass and the placeholders' fit run before the mount");
  assert.match(src, /fitPlaceholders\(only = null\) \{\n[\s\S]*?\n    if \(!this\.laidOut\(\)\) return;\n    const margins = /, "hidden, a placeholder keeps the sums' height, its margins unread");
  assert.match(src, /if \(!this\.laidOut\(\)\) \{\n          if \(wasFollowing\) this\.followChanged\(\);\n          this\.scheduleRemember\(\);\n          return;\n        \}/, "a jump while hidden reads no gap: the pin it dropped stays dropped");
  assert.match(src, /scrollBy\(dy, options = \{\}\) \{\n(?:\s*\/\/.*\n)*\s*if \(!this\.laidOut\(\)\) return false;/, "hidden, a move from the raw offset (a page key) moves nothing");
  assert.match(src, /laidOut: \(\) => scroller\.clientWidth > 0 \|\| scroller\.clientHeight > 0,/, "the element frame says when it has no box");
  assert.match(src, /if \(options\.spontaneous\) return this\.position;/, "…which places the KEPT position, never one captured after the move (#98; #196 stage 2)");
  assert.doesNotMatch(src, /restore:deferred|this\.owed|scheduleSettle|settleTimer|bottomTimer|estimatesTimer/, "#196 stage 2: no correction is owed, deferred or dropped any more — a placement lands at once, whatever the reader is doing (framework I7); the tail and the estimates wait for rest on the one timer");
  assert.match(src, /defer\(what\) \{\n    if \(what === "tail"\) this\.pendingTail = true;\n    else this\.estimatesPending = true;\n    this\.armRest\(\);/, "…and that timer is the only thing that waits (framework §4.2)");
  assert.match(src, /this\.updatePads\(\);\n    \/\/ A fresh placeholder[^\n]*\n    this\.fitPlaceholders\(fresh\);\n(?:    \/\/.*\n)*    if \(this\.laidOut\(\)\) this\.afterMount\(again\);\n    else this\.mountedHidden = \[\.\.\.this\.mountedHidden\.filter\(element => element\.isConnected && !again\.includes\(element\)\), \.\.\.again\];\n    this\.measureMounted\(\);\n    this\.updatePads\(\);/, "PAD, then measure (#179): `fitPlaceholders` (#s277: it reads the margins of a placeholder it sizes), `afterMount` (the classic page's clamp pass) and `measureMounted` all force layout, and until the pads are written the page is short by whatever the new window dropped off its top — a browser clamps `scrollTop` to it and a reader on the tail is pulled up by the whole difference (262px on the shell, 228 on the classic page)");
  assert.match(src, /const held = this\.position && this\.position\.commanded && this\.position\.at != null\n\s*&& Math\.abs\(this\.position\.at - this\.readTop\(\)\) <= 1 && this\.anchorResolves\(this\.position\);\n\s*if \(!this\.position \|\| \(!held && this\.position\.at !== this\.readTop\(\) && !this\.inFlight\(\)\)\) \{\n(?:\s*\/\/.*\n)*\s*if \(this\.position && this\.relaidSince\(this\.position, options\)\) return this\.position;\n\s*this\.position = this\.captureDomAnchor\(\) \|\| this\.modelAnchor\(\);/, "a transaction the engine is about to make re-reads `P` when the offset moved since it was read (#196 stage 2: the reader's scroll moves `P`, it does not erase it) — unless a smooth write of the engine's own is what is moving it (stage 4), a command's hold stands, which only the reader's signal releases (#s767), or the page was laid out anew since, where the record at the old offset is another (#s886)");
  // #s886, held by what the engine does: when the page counts as laid out anew since `P` was read, and
  // whose a move across that is. A remeasure says so for any stored position, a command's hold too;
  // a column of another width says so for a position that recorded one. A move is the reader's only
  // after an input of theirs that can move the view: a press on a control that relays the page is not.
  assert.match(src, /this\.transact\("remeasure", \{\n(?:.*\n){0,8}?\s*relaid: true,/, "a remeasure tells the transaction the page was laid out anew (#s886)");
  assert.match(src, /this\.markIntent\(event\.timeStamp, inputMovesView\(event\), stepGoesOn\);/, "…and every input marks intent, counted as a move of the view only where it can make one (#s886)");
  {
    const control = { closest: selector => (/button/.test(selector) ? {} : null) }, text = { closest: () => null };
    const link = { closest: selector => (selector.split(",").includes("a") ? {} : null) };
    for (const [event, moves, what] of [
      [{ type: "wheel" }, true, "a wheel"],
      [{ type: "touchmove" }, true, "a finger's move"],
      [{ type: "keydown", key: "PageDown", target: text }, true, "a key that scrolls"],
      [{ type: "keydown", key: " ", target: text }, true, "Space on the page"],
      [{ type: "keydown", key: "ArrowDown", target: text }, true, "an arrow"],
      [{ type: "keydown", key: "j", target: text }, false, "a key a page moves by (its commanded move stamps the move, #s905)"],
      [{ type: "keydown", key: "o", target: text }, false, "a key that relays the page without scrolling it (#s905)"],
      [{ type: "keydown", key: "\\", target: text }, false, "the list's fold key (#s905)"],
      [{ type: "pointerdown" }, false, "a press"],
      [{ type: "pointermove", buttons: 1 }, false, "a pointer's drag over the text"],
      [{ type: "touchstart", touches: [{}] }, false, "a tap's first finger (#s25: a glide begins at its touchmove)"],
      [{ type: "keydown", key: "Enter", target: text }, false, "Enter"],
      [{ type: "keydown", key: "Tab", target: text }, false, "Tab"],
      [{ type: "keydown", key: " ", target: control }, false, "Space on a button"],
      [{ type: "keydown", key: " ", target: link }, true, "Space on a link (a link takes Enter; Space scrolls the page)"],
    ]) assert.equal(inputMovesView(event), moves, `${what} ${moves ? "can" : "cannot"} move the view (#s886)`);
  }
  {
    const now = performance.now();
    const engineAt = (width, fields = {}) => Object.assign(Object.create(VirtualWindow.prototype), {
      mount: { getBoundingClientRect: () => ({ width }) }, dragging: false, userIntentMs: 300,
      lastUserInput: -1e9, lastInputStamp: -1e9, lastMoveInput: -1e9, ...fields,
      keepBelief() {}, forgetWrites() {}, releaseHold() {},
    });
    const read = { source: "anchor", width: 600, seen: now - 1000 };
    assert.equal(engineAt(600).relaidSince(read), false, "a column at the width `P` was read at is the page it was read from (#s886)");
    assert.equal(engineAt(390).relaidSince(read), true, "…one of another width is laid out anew (#s886)");
    assert.equal(engineAt(600).relaidSince(read, { relaid: true }), true, "…and so is any page a remeasure meets (#s886)");
    assert.equal(engineAt(600).relaidSince({ ...read, commanded: true }, { relaid: true }), true, "…a command's hold included (#s886)");
    assert.equal(engineAt(390).relaidSince({ source: "tail" }, { relaid: true }), false, "the tail is no record to read again (#s886)");
    assert.equal(engineAt(390).relaidSince({ source: "anchor" }), false, "a position that recorded no width is read as before outside a remeasure (#s886)");
    assert.equal(engineAt(390).movedByReader(read), false, "with no input since `P` was read, the browser moved the offset (#s886)");
    const pressed = engineAt(390);
    pressed.markIntent(now, false);
    assert.equal(pressed.movedByReader(read), false, "…and a press on a control is no move of the reader's (#s886)");
    const wheeled = engineAt(390);
    wheeled.markIntent(now);
    assert.equal(wheeled.movedByReader(read), true, "a wheel, a key or a finger since `P` was read moved it (#s886)");
    assert.equal(engineAt(390, { dragging: true }).movedByReader(read), true, "…and so does a thumb still held (#s886)");
    assert.equal(engineAt(390).movedByReader({ source: "anchor" }), true, "a position that recorded no time counts any move, as before (#s886)");
  }
  // #213, the owner's rule: a transaction confirms `following` against the OFFSET before it acts on
  // it. Follow is released in the scroll handler, and the browser can deliver that event most of a
  // second after the wheel (measured at the wheel's own clock: 6, 4, 1018, 1019, 939, 7 ms); inside
  // that window the engine places at the tail, correctly by its own lights, and the reader's scroll
  // is then never seen at all because the gap it measures is 0.
  assert.match(src, /confirmFollow\(top\) \{/, "a transaction checks the flag against the offset (#213)");
  assert.match(src, /const belief = this\.topBelief\(\);\n\s*if \(belief == null \|\| Math\.abs\(top - belief\) <= 1\) return;/, "…against the engine's BELIEF, not the gap — a gap alone would unfollow on every growth, which adds content below without moving the offset");
  assert.match(src, /const gap = this\.gapToBottom\(\);\n\s*if \(!this\.readerOwnsPosition\(\)\) \{\n\s*if \(!this\.unheard\) this\.unheard = \{ at: performance\.now\(\) \};\n[^\n]*\n\s*return;\n\s*\}\n(?:\s*\/\/.*\n)*\s*const spring = this\.springsBack\(top\);\n\s*const verdict = spring \? "none" : classifyScroll\(true, true, gap, this\.slacks\.acquire, this\.slacks\.hold, this\.slacks\.heal, top < belief && !this\.echoesAfterInput\(top\) && !this\.pinching\);/, "…classified as the late event would classify it while the reader is moving the view, a spring-back keeping it whatever the gap (#s631) and a pinch's move judged within the hold (#s1028); otherwise the late event decides, its stamp being the move's (#s481)");
  assert.match(src, /tailWaits\(options\) \{\n\s*return !options\.commanded && \(this\.readerOwnsPosition\(\) \|\| !!this\.unheard\);/, "…and until it does, the tail waits");
  assert.match(src, /if \(this\.tailWaits\(options\)\) \{ this\.defer\("tail"\);/, "…which `placeAfter` asks");
  assert.match(src, /&& !!this\.unheard && !options\.commanded && !this\.dragging && !this\.inFlight\(\);\n(?:\s*\/\/.*\n)*\s*if \(holdTail\) p0 = this\.captureDomAnchor\(\) \|\| this\.modelAnchor\(\);/, "…while the follower is held by what is on screen until the event comes: a prepend under an unheard move left the reader on turn 7 of 60 (#s431); never under a held thumb (I14) or a smooth write in flight (§4.10), and a measure that heard nothing new stays quiet for it too (#127)");
  assert.match(src, /if \(holdTail && placed !== "quiet"\) \{\n\s*this\.defer\("tail"\);/, "…queuing the tail only where it held");
  assert.match(src, /if \(this\.unheard && this\.following\) \{\n\s*const wait = UNHEARD_MS - \(performance\.now\(\) - this\.unheard\.at\);\n\s*if \(wait > 0\) \{ clearTimeout\(this\.restTimer\); this\.restTimer = setTimeout\(\(\) => this\.rest\(\), wait \+ 1\); return; \}/, "…on the rest timer, bounded by the wait's own age, never spinning");
  assert.match(src, /if \(!this\.following \|\| this\.dragging \|\| this\.inFlight\(\)\) return;/, "…and never while a smooth write travels, where the offset is the engine's own");
  // …and it runs BEFORE `following0`, which is I13's reading of what the engine believed when the
  // transaction began. I13 is "follow is dropped only by the reader", and this drop IS theirs — the
  // engine is only hearing about it late — but the check is mechanical ("the transaction did not
  // change it"), and with the call inside the window it fired on the runaway replay: one I13,
  // `{from: true, to: false}`, on a `records` transaction, in two runs of three.
  assert.match(src, /if \(shown && !returning\) this\.confirmFollow\(startTop\);\n(?:\s*\/\/.*\n)*\s*if \(returning && !options\.range\) options = [^\n]*\n\s*const following0 = this\.following;/, "…as the deferred half of the scroll handler, outside what I13 measures (#213)");
  assert.match(src, /syncPosition\(placed = null\) \{\n(?:    \/\/.*\n)*    if \(!this\.laidOut\(\)\) return;\n    if \(this\.following \|\| this\.dragging \|\| !this\.count\) \{ this\.position = null; return; \}\n(?:.*\n){0,6}?    const read = this\.captureDomAnchor\(\) \|\| this\.modelAnchor\(\);/, "…and every transaction re-reads it where it left the reader (a landing the reader asked for excepted, #196 stage 4)");
  // #s291: the remainder a whole-pixel placement leaves is the engine's, not the reader's — read back
  // as the new `P`, a run of fills walked a reader 1.3px.
  assert.match(src, /const left = exact == null \? 0 : this\.readTop\(\) - exact;\n\s*if \(left && Math\.abs\(left\) <= 1\) \{/, "…less the remainder of the anchor it placed, never a clamp's (#s291)");
  assert.match(src, /this\.syncPosition\(placed === "placed" && !drift && !smooth \? p0 : null\);/, "…and only for a placement with no drift of the reader's in it");
  assert.match(src, /const PLACE_EPSILON = 0\.5;/, "a placement writes any correction a whole-pixel offset can make (#s291)");
  assert.match(src, /if \(child\.top < seenFrom - 1 && this\.placeholderAt\(Number\(child\.element\.dataset\.unitIndex\)\)\) \{/, "a placeholder straddling the top (of what is in sight, #s986) is no anchor while the unit after it begins on screen (#s291)");
  assert.match(src, /const startTop = this\.readTop\(\);\n(?:\s*\/\/.*\n)*\s*const shown = this\.laidOut\(\), returning = shown && this\.wasHidden;\n\s*if \(!shown\) this\.wasHidden = true;\n(?:\s*\/\/.*\n)*\s*if \(shown && !\(this\.furthestRead >= startTop\)\) this\.furthestRead = startTop;\n(?:\s*\/\/.*\n)*\s*if \(returning\) \{ this\.forgetWrites\(\); this\.unheard = null; \}\n\s*if \(shown && !returning\) this\.confirmFollow\(startTop\);\n(?:\s*\/\/.*\n)*\s*if \(returning && !options\.range\) options = [^\n]*\n\s*const following0 = this\.following;\n\s*try \{\n\s*(?:const|let) p0 = this\.positionFor\(options\);\n(?:\s*\/\/.*\n)*\s*const moved = p0 && p0\.at != null && !p0\.commanded && !this\.inFlight\(\) && !returning \? startTop - p0\.at : 0;\n\s*const across = shown && !!moved && p0 === this\.position && this\.relaidSince\(p0, options\);/, "the placement adds what the reader scrolled since `P` was read, computed once at the transaction's start (and not while a smooth write travels, #196 stage 4); what of it is the browser's is held by the rows of `madeUpPage` (#s1408)");
  assert.match(src, /place\(position, drift = 0, smooth = false\) \{\n(?:.*\n){0,6}?    const want = base \+ drift;/, "…so a clamp inside the transaction or the engine's own write is never counted as theirs (measured: 1,882px of clamp placed twice)");
  assert.match(src, /transact\("update", \{ range: p0 => this\.keepLeadingEdge\(this\.rangeFor\(p0\)\), tail: false/, "the deferred window update is one transaction, ranged around `P` (framework I11), and leaves the tail alone on the reader's own scroll batch");
  // #s961: during a touch glide it keeps the edge the reader heads toward, which a measure at that
  // edge would otherwise trim and the glide mount again a moment later; the edge behind still trims.
  assert.match(src, /keepLeadingEdge\(range\) \{\n\s*if \(!this\.absorbCorrections\(\)\) \{ this\.glideEdge = null; return range; \}/, "…only while a touch glide lasts");
  assert.match(src, /const lo = edge\.heading > 0 \? range\.lo : Math\.min\(range\.lo, this\.lo\);\n\s*const hi = edge\.heading < 0 \? range\.hi : Math\.min\(this\.count, Math\.max\(range\.hi, this\.hi\)\);/, "…keeping the first unit on the way up and the last on the way down, never both once it has a heading, and both before");
  // #s1361: the rows near the session's top are measured while the view is still, before a glide can
  // reach them with no pad above to take their growth from.
  {
    const engine = (fields = {}, known = []) => {
      const heights = fields.heights || Array(12).fill(500), sums = [0];
      for (const h of heights) sums.push(sums[sums.length - 1] + h);
      return Object.assign(Object.create(VirtualWindow.prototype), {
        losesWrites: true, overscan: 1500, prefix: sums, count: heights.length, lo: 8, hi: 12, measuredNow: new Set(known.map(i => `r${i}`)),
        laidOut: () => true, renderAll: () => false, skipAt: () => false, identityAt: i => `r${i}`,
      }, fields);
    };
    assert.equal(engine().topRowsFrom(), 5, "an overscan of rows at a time, from the window's first row up (#s1361)");
    assert.equal(engine({ lo: 5 }).topRowsFrom(), 2, "…then the next");
    assert.equal(engine({ lo: 2 }).topRowsFrom(), 0, "…to the session's first row");
    assert.equal(engine({ lo: 0 }).topRowsFrom(), -1, "…where nothing is left");
    assert.equal(engine({ lo: 10 }).topRowsFrom(), -1, "a window more than three overscans from the top measures nothing ahead");
    assert.equal(engine({ lo: 9 }).topRowsFrom(), 6, "…and one at three does");
    assert.equal(engine({}, [0, 1, 2, 3, 4, 5, 6, 7]).topRowsFrom(), -1, "rows measured at this width are not measured again");
    assert.equal(engine({}, [0, 1, 2, 3, 4, 5, 7]).topRowsFrom(), 6, "…nor mounted beyond the topmost that is still to be");
    assert.equal(engine({ heights: [500, 500, 500, 2400, 90, 90, 90, 90, 90] }).topRowsFrom(), 4, "a row taller than an overscan is not taken along");
    assert.equal(engine({ lo: 4, heights: [500, 500, 500, 2400, 90, 90] }).topRowsFrom(), 3, "…but it is taken when it is next");
    assert.equal(engine({ placeholderAt: i => i === 6 }).topRowsFrom(), 7, "a placeholder ends it");
    assert.equal(engine({ placeholderAt: i => i === 7 }).topRowsFrom(), -1, "…at once where it is the next row");
    assert.equal(engine({ skipAt: i => i !== 6 }).topRowsFrom(), 6, "a row the page hides is not waited for");
    assert.equal(engine({ losesWrites: false }).topRowsFrom(), -1, "a mouse in Chrome loses no write, and nothing is mounted for it");
    assert.equal(engine({ laidOut: () => false }).topRowsFrom(), -1, "hidden, nothing is measured");
    assert.equal(engine({ renderAll: () => true }).topRowsFrom(), -1, "a page drawn whole has every height");
    let waits = 0, ran = 0;
    const still = engine({ topWaits: false, whenStill(fn) { waits++; this.waiter = fn; }, transact() { ran++; }, gliding: () => false, inFlight: () => false });
    still.awaitTopRows(); still.awaitTopRows();
    assert.equal(waits, 1, "one wait for a still view, however many transactions ask");
    still.waiter();
    assert.deepEqual([ran, still.topWaits], [1, false], "…and once still, one transaction");
    const inGlide = engine({ topWaits: false, whenStill() { waits++; }, transact() { ran++; }, gliding: () => true, inFlight: () => false });
    inGlide.measureTopRows();
    assert.deepEqual([waits, ran], [2, 1], "a glide not settled yet has it wait again");
    const travelling = engine({ topWaits: false, whenStill() { waits++; }, transact() { ran++; }, gliding: () => false, inFlight: () => true });
    travelling.measureTopRows();
    assert.deepEqual([waits, ran], [2, 1], "a smooth write that never arrives keeps no timer going");
    assert.match(src, /this\.afterTransaction\(\);\n      this\.awaitTopRows\(\);\n    \}\n    return true;/, "…and one that arrives asks again");
    travelling.laidOut = () => assert.fail("the box is read under a smooth write");
    travelling.awaitTopRows(); travelling.awaitTopRows();
    assert.deepEqual([waits, travelling.topWaits], [3, true], "a transaction under a smooth write makes the wait, since the reader can cancel the move, and reads no box");
    engine({ losesWrites: false, topWaits: false, inFlight: () => true, whenStill: () => assert.fail("a wait") }).awaitTopRows();
    const units = [{ key: "user:b0", from: 0, to: 0 }, { key: "process:b1", from: 1, to: 3 }, { key: "assistant:b4", from: 4, to: 4 }, { key: "process:b5", from: 5, to: 7 }];
    assert.deepEqual(resizedKeys(units, 0, 0, [5, 9, 9, 9, 7, 3, 3, 3], [5, 9, 9, 9, 7, 3, 3, 3]), [], "an open turn sent anew as it was leaves its rows measured");
    assert.deepEqual(resizedKeys(units, 0, 0, [5, 9, 9, 9, 7, 3, 3, 3], [5, 9, 80, 9, 7, 3, 3, 3]), ["process:b1"], "…a result that came late makes its own row a guess again");
    assert.deepEqual(resizedKeys(units, 1, 3, [9, 7, 3, 3], [5, 9, 9, 9, 7, 3, 3, 3]), ["process:b5"], "…and so does a record more in it");
    assert.match(viewSource, /viewport\.setUnits\(recordState\.units, changedUnit, shift, renamed, resizedKeys\(recordState\.units, changedUnit, kept, oldSizes, sizes\), went\);/, "…as the app asks");
    assert.equal(engine({ lo: 10, laidOut: () => assert.fail("the box is read") }).topRowsFrom(), -1, "far from the top the box isn't read");
    const redrawn = Object.assign(Object.create(VirtualWindow.prototype), { count: 3, lo: 0, hi: 3, measuredNow: new Set(["a"]), transact() {} });
    redrawn.rerender(); assert.equal(redrawn.measuredNow.size, 1, "one fold opened, or records come in under a filter, leaves the other rows as they were");
    redrawn.rerender({ every: true }); assert.equal(redrawn.measuredNow.size, 0, "all folds at once, or the raw view, changes rows out of sight too");
    assert.match(viewSource, /recordState\.processFolds\.set\(unit\.key, close\); viewport\.rerender\(\{ every: true \}\)/, "…as the app's fold-all says");
    const learned = Object.assign(Object.create(VirtualWindow.prototype), { measuredNow: new Set(["a", "b"]), shares: new Map(), shareCounts: new Map(), guesses: new Map() });
    learned.forget("a"); assert.deepEqual([...learned.measuredNow], ["b"], "a record that is gone is not known");
    learned.scaleGuesses(0.5); assert.equal(learned.measuredNow.size, 0, "a height scaled to another width is a guess again");
    for (const [what, by] of [["code wrapped anew", v => v.reflowed({})], ["a step of the text's size", v => v.sizeStepped()]]) for (const seen of [true, false]) {
      const view = Object.assign(Object.create(VirtualWindow.prototype), { measuredNow: new Set(["a"]), laidOut: () => seen, transact() {} });
      by(view);
      assert.equal(view.measuredNow.size, 0, `${what} leaves no height known, the view ${seen ? "shown" : "hidden"}`);
    }
    assert.match(src, /this\.losesWrites = this\.glides && \(this\.wheelGlides \|\| \(globalThis\.navigator && globalThis\.navigator\.maxTouchPoints > 0\)\);/, "only a touch screen, or a wheel in WebKit, loses a write");
  }
  // #s978: the heading is the glide's own, taken once it has gone a turn's length from where it
  // began, then from the furthest it went, and a step back smaller than a turn does not turn it.
  assert.match(src, /else if \(Math\.abs\(top - edge\.far\) >= GLIDE_TURN_PX\) \{ edge\.heading = Math\.sign\(top - edge\.far\); edge\.far = top; \}/, "…taken and turned only a turn's length from where it began or the furthest it reached");
  assert.match(src, /if \(!this\.glideEdge && before != null && this\.absorbCorrections\(\)\) this\.glideEdge = \{ far: before, heading: 0 \};/, "…and the glide's first move notes where it began");
  assert.match(src, /settleDebt\(\) \{\n\s*this\.glideEdge = null;/, "…and the heading is forgotten when the glide ends");
  assert.match(src, /if \(position\.source === "model"\) return this\.documentTopOf\(position\.index\) \+ position\.offset;/, "#191: the model form is the record the offset named plus how far into it — the sums' own position, not a replay");
  assert.match(src, /const fallback = this\.modelAnchor\(\);\n\s*const anchor = \{ source: "anchor", [^\n]*, fallback \};/, "…captured alongside every anchor, before any rewrite moves the sums (framework I12)");
  assert.match(src, /const moved = position\.index != null && this\.indexOfIdentity\(position\.key\) !== position\.index;\n      return moved && position\.fallback \? this\.offsetOf\(position\.fallback\) : null;/, "…and placed when the anchor's identity is gone or names another record (#165); merely unmounted stays put");
  assert.match(vpSrc, /export class Viewport extends VirtualWindow \{/, "the app shell's viewport IS the shared engine (#107)");
  assert.match(vpSrc, /frame: elementFrame\(scroller\),/, "…driving it through the element frame");
  assert.match(src, /frame\.on\("pointerdown", event => \{ if \(frame\.isScrollbarTarget\(event\)\) this\.beginDrag\(\); \}/, "a pointer that lands on the scroller itself is on its scrollbar — no coordinate test, overlay scrollbars sit inside the client box");
  assert.match(src, /for \(const type of \["pointerup", "pointercancel", "mouseup"\]\) addEventListener\(type, \(\) => this\.endDrag\(\)/, "…released anywhere");
  assert.match(src, /if \(this\.following\) return options\.tail === false \? null : TAIL;\n    if \(!this\.count \|\| this\.dragging\) return null;/, "while dragging the window is placed by the scroll offset and nothing corrects it (framework I14) — the model form is disowned by a drag too");
  assert.match(src, /this\.observer\.observe\(child, \{ box: "border-box" \}\);/, "a unit's height is its border box — padding and border changes count");
  console.log("#98 reader anchor cases passed");
}

// #108: row caps are the shared module's, on both pages.
{
  const parts = readFileSync(new URL("../../claude-replay-html/src/html/shared/parts.js", import.meta.url), "utf8");
  assert.match(parts, /^export \{ contextReportHtml, MAX_BUFFER_LINES, RESULT_MARK, resultBodyHtml, capLabel, capSplit, preLines, toLineOf, numRowsHtml, diffRowsHtml, capKey, rememberCap, capOpenHas, hiddenLines \};\s*$/m, "the module's export line, now carrying the /context report renderer (#235)");
  const vm = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(vm, /import \{ capSplit, capLabel, preLines, toLineOf, numRowsHtml, diffRowsHtml, capOpenHas, contextReportHtml \} from "\.\/shared\/parts\.js";/, "the app shell imports the shared rules");
  assert.match(vm, /export function partsHtml\(parts = \[\], recordId = "", state = null\) \{/, "parts render with the record id and the reader state");
  assert.match(vm, /class="cap-more-btn" data-cap-more=/, "the expander control");
  assert.match(vm, /parts: \(record\.body \|\| \[\]\)\.filter\(p => p\.p !== "blocks"\),/, "a tool view keeps its raw parts for render-time caps");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /const capMore = event\.target\.closest\("\[data-cap-more\]"\);/, "the click reveals in place…");
  assert.match(comp, /rememberCap\(state\.capOpen, capMore\.dataset\.capRecord, capMore\.dataset\.capOrd, Number\(capMore\.dataset\.capLines\) \|\| 0\);/, "…and remembers a small expansion");
  assert.match(comp, /const html = view\.parts \? partsHtml\(view\.parts, view\.id, state\) : view\.html;/, "the body renders from parts with the state");
  const vp = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(vp, /if \(target\?\.id && state\.capOpen\) state\.capOpen\.add\(`\$\{target\.id\}:\*`\);/, "a navigated-to record opens every cap");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.cap-more\{display:none\}\.cap-more\.shown\{display:block\}/, "hidden rows wait");
  assert.match(css, /\.renderer \.codebox \.lines\{max-height:none\}/, "the 360px scroll box is gone");
  console.log("#108 row cap cases passed");
}

// #109: the raw TEXT of a user turn, per turn and globally, one preference with the classic page.
{
  assert.deepEqual(parseReading('{"rawUser":true}'), { size: 12, wrap: false, wide: false, rawUser: true }, "the preference parses");
  const store = new Map([["claude-replay-export-rawuser", "1"]]);
  const migrated = loadReading(k => store.get(k) ?? null, (k, v) => store.set(k, v), { size: 12.5, wrap: true, wide: false, rawUser: false }, { size: "a", wrap: "b", wide: "c", rawUser: "claude-replay-export-rawuser" }, k => store.delete(k));
  assert.equal(migrated.rawUser, true, "the classic page's old key folds in once");
  assert.ok(!store.has("claude-replay-export-rawuser") && store.has(READING_KEY), "…and is removed");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /export const rawTextHtml = record => typeof record\?\.src === "string"/, "a user turn's raw view is its src");
  assert.match(comp, /return unit\.type === "user" && !!state\.rawUser;/, "…globally for user turns");
  assert.match(comp, /state\.rawTurns\.set\(key, rawToggle\.getAttribute\("aria-pressed"\) !== "true"\);/, "a per-turn override flips away from what the turn shows");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /data-reading-toggle="rawUser"/, "the global switch sits with the reading controls");
  assert.match(viewSrc, /if \(rawChanged && recordState\.records\.length\) viewport\.rerender\(\{ every: true \}\);/, "…and re-renders the mounted turns");
  console.log("#109 raw text cases passed");
}

// #110: the tool filter hides non-matching records, keeps turns as landmarks, opens the hits.
{
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /function filterChain\(record, wanted, hits, direct\) \{/, "a hit chain: the record or a nested one carries a selected tool");
  // Only what is NEWLY on the chain opens (#126): a live session must not re-open a fold the
  // reader closed a moment ago, and a record that arrives under a filter must still be added.
  // What this filter has already opened is remembered beyond the records here (#s285): a turn let go
  // and read again brings its ids back, and they are not new.
  assert.match(viewSrc, /const seen = before && recordState\.filterSeen\?\.tools === tools \? recordState\.filterSeen\.ids : new Set\(before \|\| \[\]\);/, "a fresh filter starts what it has opened afresh, and other tools from the hits before them");
  assert.match(viewSrc, /for \(const id of hits\) if \(!seen\.has\(id\)\) \{ seen\.add\(id\); recordState\.folds\.set\(id, false\); opened = true; \}/, "every record newly on a chain opens");
  assert.match(viewSrc, /if \(unit\.type !== "process" \|\| shown\.has\(unit\.key\)\) continue;/, "…and a process block is shown whole once, so one the reader made short stays short (#s1368)");
  assert.match(viewSrc, /if \(recordState\.filterOpened\) viewport\.rerender\(\);/, "…and a fold opened for an ARRIVING record reaches the DOM, which only a render does");
  assert.match(viewSrc, /function refreshFilterHits\(\) \{/, "…and records arriving under a filter join it");
  assert.match(viewSrc, /renderNavigator\(\); refreshFilterHits\(\); updateSearch\(false\);/, "…on the arrival path");
  assert.match(viewSrc, /recordState\.filterSnapshot = \{ folds: new Map\(recordState\.folds\)/, "the fold state is snapshotted for the clear");
  assert.match(viewSrc, /recordState\.landed = target != null && jumpToRecord\(target, "filter"\) \? target : null;/, "…and the view lands on the nearest hit");
  // #133: on THIS shell a tool filter is a search by kind — it finds, marks and steps, and
  // hides nothing, so every hit is read in its own surroundings. (The classic page still cuts;
  // the two surfaces differ here on purpose.)
  assert.doesNotMatch(shellSource, /classList\.add\("filter-hidden"\)|classList\.toggle\("filter-hidden"/, "nothing is hidden by a filter");
  assert.match(viewSrc, /recordState\.filterMatches = indices;/, "the filter's hits are a match list…");
  // #292 amended this: the facets come from the BOX, and a query no longer replaces them — it is
  // already narrowed to them (`countRecord` counts inside the chosen calls), so the step list is
  // the query's hits when there is text and the facets' own when there is not.
  assert.match(viewSrc, /function activeMatches\(\) \{[\s\S]{0,400}?return queryTools\(\)\.length \? recordState\.filterMatches \|\| \[\] : \[\];/, "…which is what the step control walks when there is no query");
  assert.match(viewSrc, /const inScope = countRecord\(text, parts, query, whole, wanted, classCounts, tools\);/, "a text query is counted INSIDE the tools the box names (#292)");
  // #303: ticking a tool sets the box's tools CHIP — part of the box, parsed with its text.
  assert.match(viewSrc, /uiState\.chips\.tools = names\.slice\(\);\n\s*setScopeChip\(\[\.\.\.uiState\.chips\.scope\]\);\n\s*updateSearch\(true\);/, "…and ticking a tool sets the box's chip, which is part of the query (#101, #292, #303); `o(…)` is the tools chip, so the scope chip drops a bare `o` (#367)");
  assert.match(viewSrc, /const raw = boxQuery\(\);/, "…because the query is the chips and the text together (#303)");
  assert.match(viewSrc, /recordState\.landed = matches\[recordState\.match\];\s*\n(?:\s*\/\/.*\n)*\s*if \(jumpToRecord\(recordState\.landed, textual \? "search" : "filter"\)\) recordState\.landedAt = performance\.now\(\);\n\s*else \{\n[\s\S]*?\n\s*recordState\.landed = null;\n\s*\}/, "…landing each one in its surroundings, stamped after the jump's own intent, and nothing landed where the jump could not go (#s259; #s278: a hit still on its way is held for its turn)");
  assert.match(viewSrc, /const held = recordState\.landed == null \|\| !landedInView\(view\) \? -1 : matches\.indexOf\(recordState\.landed\);/, "pressing next where a jump already landed moves on from that hit while its unit is still in view — while the first step after a fresh query still lands on the first hit (#s259)");
  assert.match(viewSrc, /\} else if \(held >= 0\) \{\n\s*recordState\.match = \(held \+ delta \+ matches\.length\) % matches\.length;/, "…from the landed hit itself, never the first hit of the unit at the top (#s259)");
  assert.match(viewSrc, /recordState\.landed = target != null && jumpToRecord\(target, "filter"\) \? target : null;\n\s*recordState\.landedAt = performance\.now\(\);/, "…and the tool filter's landing is stamped the same way (#s259)");
  // #s259: the jump stamps intent itself, so its own scroll must not count as the reader moving off.
  assert.match(viewSrc, /if \(viewport\.lastUserInput > recordState\.landedAt && performance\.now\(\) - viewport\.lastUserInput < viewport\.userIntentMs\) recordState\.landed = null;/, "…and only input later than the landing clears it");
  assert.match(viewSrc, /const count = hits \? `\$\{hits\} \$\{hits === 1 \? "match" : "matches"\}` : "";\n\s*setText\(byId\("transcriptSearchCount"\), text \|\| \(waiting \? "Searching…" : failed \? `\$\{count \|\| "0 matches"\} · earlier turns not searched` : count\)\);/, "the box counts what the filter found, the way it counts a search — and says it is searching while the server's part is out (#s278), never the tail's part alone, and when it gave up");
  console.log("#110 / #133 tool filter cases passed");
}

// #111: the haystack is the record's text, shared; every hit in the window is marked.
{
  const record = { kind: "assistant", id: "b1", head: { name: "Bash", target: "echo hi" }, body: [{ p: "md", h: "<p>the <strong>needle</strong> &amp; more</p>" }, { p: "blocks", items: [{ kind: "bash", head: {}, body: [{ p: "pre", x: "needle in output" }] }] }] };
  assert.equal(recordText(record, stripTags).replace(/[ \t]+/g, " ").replace(/\s*\n\s*/g, "\n").trim(), "Bash\necho hi\nthe needle & more\nneedle in output", "heads, stripped markdown and nested parts; never JSON field names");
  assert.equal(countOcc(recordText(record, stripTags).toLowerCase(), "needle", false), 2);
  assert.equal(recordText({ kind: "user", body: [{ p: "md", h: "so:" }, { p: "raw", x: "│ up │" }] }, stripTags), "so:\n│ up │", "terminal art pasted into a prompt is searched too (#s1437)");
  assert.equal(countOcc("needles needle", "needle", true), 1, "whole words");
  assert.equal(countOcc("diagram source", "", false), 0, "clearing search must terminate with zero matches");
  assert.equal(countOcc("", "", true), 0, "an empty whole-word query also terminates");
  assert.equal(countRecord("diagram source", [], "", false, 0, null), 0, "a cleared record query has no hits");
  assert.ok(wholeAt("a needle b", 2, 6) && !wholeAt("needles", 0, 6));
  assert.equal(directMask("bash"), CLASS_BIT.o, "every tool call is the one tools class (#367)");
  assert.deepEqual(Object.keys(CLASS_BIT), ["u", "a", "t", "o"], "b, r and e are gone (#367)");
  const vm = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(vm, /export const plainText = record => recordText\(recordForSearch\(record\), stripTags\)/, "the app shell searches the record's text");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /if \(root\.parentElement\?\.closest\("\[data-block-index\]"\)\) continue;\n\s+const index = Number\(root\.dataset\.blockIndex\);\n\s+if \(!Number\.isInteger\(index\) \|\| !matched\.has\(index\)\) \{\n\s+if \(searchMarked\.has\(root\) \|\| root\.querySelector\(SEARCH_MARKS\)\) unmarkRoot\(root\);/, "every matched top-level record in the window is marked, and one that left the hits is unmarked");
  assert.match(viewSrc, /if \(was && was\.key === key && was\.marks === root\.querySelectorAll\(SEARCH_MARKS\)\.length && was\.text === root\.textContent\) continue;/, "#s760: a record whose marks would come out the same is left as it is");
  assert.ok(viewSrc.includes("tools = queryTools().map(t => `${t.prefix ? \"^\" : \"=\"}${t.name}`).join(\"\\u0001\");") && viewSrc.includes("const key = `${index}\\u0000${needle}\\u0000${whole}\\u0000${wanted}\\u0000${tools}\\u0000${index === current}`;"), "#s760: the o(…) tools are in a record's key, since they decide which of its texts a scope marks");
  assert.ok(viewSrc.includes("afterRender: () => { applyFilters(); paintCodeBars(); markSearch();") && viewSrc.includes("drawn: root => { paintCodeBars(root); markRoots(root); },"), "#s760: the code bars are painted before the marks, in the window and in a unit just drawn alike");
  assert.ok(viewSrc.includes('mark.className = (piece ? "search-mark-more" : "search-mark") + (index === current && !hit ? " current" : "");'), "…the current record's first hit stronger, every piece of it");
  assert.ok(viewSrc.includes("const lowered = (place ? place.left : was.left) > end + 1 && left >= end - 1;\n  seen.reader = lowered ? !!place && readerScrolled(block, false) : readerScrolled(block);\n  if (!seen.reader) {\n    if (!place) was.left = left;\n    return;\n  }"), "#s1083: a sideways scroll that follows no input of the reader's (a turn's settle, a widening, the page's own write) records no place of the reader's, and leaves a place they set as they set it; one of theirs on the block that lands at the line's end where their place lay past it is a place at the end (#s1083 review)");
  assert.ok(viewSrc.includes("function readerMoves(event) {\n  const target = event.target, type = event.type;\n  noteReaderInput(event);") && /\|\| \(!!input && readerWindowOpen\(input\.at, now\) && \(\(keys && input\.key\) \|\| block\.contains\(input\.target\)\)\);/.test(viewSrc), "#s1083: the reader's input counts for a block's scroll only on that block (a key names none), and only shortly before it");
  assert.match(viewSrc, /function revealSideways\(mark\) \{[^]*?const want = Math\.max\(0, block\.scrollLeft \+ m\.left - b\.left - Math\.min\(48, b\.width \/ 4\)\);\n\s+block\.scrollLeft = want;\n(?:\s*\/\/.*\n)*\s+stepPlace\(block, want\);\n\s+return;/, "#s1083: a step's sideways move is a place of the reader's, written as one rather than let in as their input, so a block drawn anew is put back where the step moved it and a held step's landing opens no input window");
  assert.ok(viewSrc.includes("  endReaderInput(block);\n  readerPlaces.set(holdsOf(block), { left, end: false, searched: was.left, from: was.from });"), "#s1083 review: a step's place is where the step wanted the block, never a place at the line's end that stopped it, and the step's scroll ends the reader's input on the block, so it is not taken for theirs");
  assert.ok(!/function revealSideways\(mark\) \{[^}]*readerInput/.test(viewSrc), "#s1083: a step opens no window of the reader's input");
  assert.ok(viewSrc.includes("const width = block.clientWidth, end = block.scrollWidth - width;\n  const read = block.scrollLeft, prior = sidewaysRead.get(block), seen = { left: read, reader: false };\n  sidewaysRead.set(block, seen);\n  if (width !== was.width) { endReaderInput(block); sidewaysBand.delete(block); return; }"), "#s1083: a sideways scroll while the block's width is not the one it was placed at (a turn's lowering, before or after the window's resize) sets and moves no place");
  assert.ok(viewSrc.includes("if (place) { moves.push({ block, to: place.end ? endPlaceLeft(block, end, width, place.left) : Math.min(place.left, end), reader: true }); continue; }"), "#s1083: after a change of width a place the reader set goes back to its offset, or to the new line's end where they set it at the end");
  assert.ok(viewSrc.includes("to: place.end ? endPlaceLeft(block, block.scrollWidth - width, width, place.left) : place.left,"), "#s1083: a block drawn anew where the reader set a place at the line's end goes to the new line's end by the same rule");
  assert.ok(viewSrc.includes("  const whole = h => h.from >= end - 0.5 && h.to <= end + width + 0.5;\n  const current = hits.find(h => h.mark.classList.contains(\"current\"));\n  if (!current && hits.some(whole)) return end;\n  const hit = current || hits.reduce((a, b) => (b.from > a.from ? b : a));\n  if (whole(hit) || hit.from < placed - 0.5) return end;\n  return Math.max(0, Math.min(end, Math.floor(hit.from)));"), "#s1083 walk of r6, review of r7: a place at the line's end goes to the new line's end unless the block's current hit, whole at the reader's place, is not whole there; then as near that end as keeps that hit whole (any hit whole at the end keeps it only where the block holds none current)");
  assert.ok(viewSrc.includes("const mark = marks.length && !inSight ? marks.find(m => m.classList.contains(\"current\")) || marks[0] : null;"), "#s1083: after a change of width the search's block is brought to a hit unless one is in sight");
  assert.match(viewSrc, /const sidewaysWatch = new ResizeObserver\(entries => \{[^]*?placeAfterWidth\(blocks\);\n\}\);/, "#s1083: each block the search looked at is watched for its own width, so a kept block is placed again too");
  assert.match(viewSrc, /for \(const \{ block, from, by, to, searched, width \} of moves\) \{\n\s+watchSideways\(block\);/, "#s1083: a block is watched from its first look");
  assert.ok(viewSrc.includes('for (const kind of ["touchstart", "touchend", "touchcancel"]) addEventListener(kind, noteReaderInput, { capture: true, passive: true, signal });'), "#s1083 walk: a finger's landing and its lift open the reader's window on the block, so WebKit's glide after a still finger lifts, and a stroke whose touchmoves never reach the page, are the reader's own");
  assert.ok(viewSrc.includes("  const edge = read > end + 0.5 ? end : read < -0.5 ? 0 : null;\n  if (edge !== null) {\n    const reached = !sidewaysBand.has(block) && !!prior?.reader && prior.left >= -0.5 && prior.left <= end + 0.5 && Math.abs(prior.left - edge) > 1;") && viewSrc.includes("    const landing = Math.abs(read - sidewaysBand.get(block)) <= 1;\n    sidewaysBand.delete(block);\n    if (landing) { seen.reader = readerScrolled(block); return; }"), "#s1083 walk (e): an offset past a line's edge (WebKit's rubber band) and the band's return to that edge set no place; only the first offset past it, after a scroll of the reader's own inside the line short of it, is the reader reaching the edge (#s1083 review of r5: after a step's or a first look's scroll it is the band)");
  assert.ok(viewSrc.includes("    watchSideways(block);\n    // What its scrolls read before, and a band they went into, belong to no stroke of this query's.\n    sidewaysRead.delete(block);\n    sidewaysBand.delete(block);\n    if (to != null || by != null) endReaderInput(block);"), "#s1083 walk: the page's write to a block at its first look ends the reader's input on it, so a tap's window does not take the write for theirs; and the first look forgets what the block's scrolls read and the band they went into before, so neither makes or refuses a reach to the line's edge under this query (#s1083 review of r5)");
  console.log("#111 search haystack cases passed");
}

// #112: times, one rule for both pages.
{
  const now = new Date(2026, 8, 4, 15, 0, 0);
  const today = new Date(2026, 8, 4, 9, 41, 0).getTime() / 1000;
  const thisYear = new Date(2026, 2, 9, 10, 20, 0).getTime() / 1000;
  const otherYear = new Date(2025, 2, 9, 10, 20, 0).getTime() / 1000;
  // #147: the format is the module's OWN promise — "Mon D h:mm" — not the operating system's
  // idea of a date. `toLocaleDateString([], …)` followed the machine, so a zh-Hans desktop
  // rendered "Sep 3" as "9月3日" in a page with no other localized string. The month has to read
  // as the English abbreviation on ANY machine, which is what makes this assertion meaningful on
  // a US-English runner and a Chinese one alike.
  assert.match(fmtTime(thisYear, now), /\b(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\b/, "an older turn names its month in English, whatever the machine's locale");
  assert.match(fmtTime(today, now), /^\d{1,2}:\d{2}/, "today: a bare clock time");
  assert.ok(!/2026/.test(fmtTime(today, now)), "…without a date");
  assert.ok(/Mar/.test(fmtTime(thisYear, now)) && !/2026/.test(fmtTime(thisYear, now)), "this year: month and day, no year");
  assert.ok(/2025/.test(fmtTime(otherYear, now)), "another year: the year too");
  assert.equal(fmtDur(3725), "1h 2m"); assert.equal(fmtDur(90), "2m"); assert.equal(fmtDur(0), "");
  // #257: under a minute it reads in SECONDS. 16% of turns are shorter than that, and the old
  // rule rounded a 19-second turn to "0m" — a number that says nothing while claiming to.
  assert.equal(fmtDur(19), "19s"); assert.equal(fmtDur(59), "59s"); assert.equal(fmtDur(60), "1m");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /import \{ fmtTime, turnReading \} from "\.\/shared\/time\.js";/, "the app shell imports the rule");
  assert.match(comp, /\$\{turnTime\(unit\)\}\$\{spot\}\$\{rawToggle\}/, "…and shows it beside the user bubble");
  // …and the turn's own duration rides the same chip, from the same shared formatter, so the
  // two pages cannot word it differently (#257).
  assert.match(comp, /source\?\.dur/, "the app shell reads the turn's duration off the record");
  assert.match(comp, /turnReading\(unit\.view\?\.source\?\.dur, unit\.view\?\.source\?\.ans\)/, "the duration and answer speed share one reading");
  console.log("#112 time cases passed");
}

// #113: a slash command is a turn card and a turns-pane row.
{
  const vm = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(vm, /if \(record\.kind === "user" \|\| record\.kind === "command" \|\| record\.kind === "peer"\) \{/, "a command starts a turn unit (and another session's message, #s79)");
  assert.match(vm, /if \(record\.kind === "command"\) return \{ t: "user", id: record\.id/, "…as a user view with the command's badge and preview");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /class="turn user command" data-kind="user"/, "the card is the user's turn for filters and the spy");
  assert.match(comp, /class="command-head" type="button" data-prompt-toggle=/, "…folded until opened, through the prompt toggle");
  assert.match(comp, /<span class="command-badge">\/\$\{escapeText\(cmd\.name\)\}<\/span><span class="command-preview">/, "badge and preview");
  console.log("#113 command turn cases passed");
}

// #s79: another session's message is a turn the person did not type — the Turns pane and the
// sticky strip count it, its card is its own (never the right-hand bubble), and the `u:` class
// (the person's own turns) does not claim it, while a plain search finds its sender.
{
  const records = [
    { kind: "user", id: "t1", turn: 1, label: "go", body: [{ p: "md", h: "<p>go</p>" }] },
    { kind: "assistant", id: "b1", body: [{ p: "md", h: "<p>done</p>" }] },
    { kind: "peer", id: "t2", turn: 2, label: "skua-HD: the release is out", head: { from: "skua-HD", mode: "bypass" }, body: [{ p: "md", h: "<p>the release is out</p>" }] },
    { kind: "assistant", id: "b2", body: [{ p: "md", h: "<p>pinned</p>" }] },
  ];
  const p = new Projection();
  p.rebuild(records, 0);
  const turns = p.units.filter(unit => unit.type === "user");
  assert.deepEqual(turns.map(unit => unit.turn), [1, 2], "the peer message opens turn 2");
  assert.deepEqual(turns[1].view.peer, { from: "skua-HD", mode: "bypass" }, "…and carries its sender to the card");
  assert.equal(turns[1].label, "skua-HD: the release is out", "the Turns pane names the sender");
  assert.equal(turns[0].view.peer, undefined, "the person's own prompt is not a peer's");
  assert.equal(directMask("peer"), 0, "u: — the person's own turns — never claims another session's message");
  assert.equal(directMask("user") & CLASS_BIT.u, CLASS_BIT.u);
  assert.match(recordText(records[2], stripTags), /skua-HD/, "a plain search finds the sender");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /class="turn peer" style="--peer-hue:\$\{peerHue\(peer\.from\)\}" data-kind="peer" data-record-kind="peer"/, "its card is its own kind, in its sender's hue (#s138)");
  const classic = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(classic, /function isTurnKind\(b\) \{ return b\.kind === "user" \|\| b\.kind === "command" \|\| b\.kind === "peer"; \}/, "the classic page counts it as a turn too");
  console.log("#s79 peer message cases passed");
}

// #s890: a message agent-monitor relay typed is a peer record whose head carries `relay`; the view
// carries it to the card, whose head says it was relayed, from where and how, with the task whose
// note holds it, and a reply only where it is not a note on that task.
{
  const relay = { box: "hong-devserver", to: "di-agentdev", via: "herdr", id: "T6698", task: "agentdev#s1649", note: "2026-12-07T02:15:49Z", reply: "note on agentdev#s1649" };
  const records = [
    { kind: "peer", id: "t1", turn: 1, label: "Aries: the queue has ready work", head: { from: "Aries", relay }, body: [{ p: "md", h: "<p>the queue has ready work</p>" }] },
  ];
  const p = new Projection();
  p.rebuild(records, 0);
  const [turn] = p.units.filter(unit => unit.type === "user");
  assert.deepEqual(turn.view.peer, { from: "Aries", mode: "", relay }, "the view carries the relay to the card");
  assert.deepEqual(relayHead(relay), {
    what: "relayed from hong-devserver via herdr",
    whatTitle: "Typed into this session by agent-monitor relay, for di-agentdev (T6698)",
    chips: [{ text: "agentdev#s1649", title: "Its sender's note on agentdev#s1649 holds the same text, signed (2026-12-07T02:15:49Z)", cls: "task" }],
  }, "a reply that is a note on the task is not said twice");
  assert.deepEqual(relayHead({ ...relay, reply: "aries-tell Aries" }).chips.map(c => c.text), ["agentdev#s1649", "reply: aries-tell Aries"], "another reply is said");
  assert.equal(relayOf({ from: "skua-HD" }), null, "a peer message no relay typed has none");
  console.log("#s890 relayed message cases passed");
}

// #s138, Hong: in the Turns pane a turn another session opened is told from the person's own, and
// one sender from another. The hue is a hash of the sender's NAME, so it is stable everywhere.
{
  assert.equal(peerHue("skua-HD"), peerHue("skua-HD"), "a sender keeps its hue");
  assert.notEqual(peerHue("skua-HD"), peerHue("tern-AB"), "two senders get two hues");
  for (const name of ["skua-HD", "tern-AB", "", "another session", "petrel 号"]) {
    const h = peerHue(name);
    assert.ok(Number.isInteger(h) && h >= 0 && h < 360, `a hue is a whole degree: ${name} → ${h}`);
  }
  assert.equal(peerLabelRest("skua-HD: the release is out", "skua-HD"), "the release is out", "the chip carries the name, the label the rest");
  assert.equal(peerLabelRest("skua-HD here: the release is out", "skua-HD"), "here: the release is out", "a body that opens with its own name keeps the rest");
  assert.equal(peerLabelRest("the release is out", "skua-HD"), "the release is out", "a label without the name is left alone");
  assert.equal(peerLabelRest("skua-HD", "skua-HD"), "skua-HD", "a label that is only the name stays, rather than go empty");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const nav = viewSrc.slice(viewSrc.indexOf("function renderNavigator("), viewSrc.indexOf("const tasks = recordState.meta?.tasks"));
  assert.match(nav, /r\.unit\?\.view\?\.peer \? peerRow\(r\.unit\)/, "a peer turn's row is drawn by peerRow");
  assert.match(nav, /class="outline-turn-row outline-peer\$\{unit\.pending \? " outline-turn-pending" : ""\}" style="--peer-hue:\$\{peerHue\(from\)\}"/, "…in its sender's hue");
  assert.match(nav, /class="outline-peer-from"/, "…with the sender as a chip");
  console.log("#s138 peer row cases passed");
}

// #114: the reader's choices ride with the position and come back.
{
  const state = { folds: new Map([["b3", false]]), processFolds: new Map(), processExpanded: new Set(["process:b2"]), promptExpanded: new Set(), rawTurns: new Map([["user:t1", true]]), capOpen: new Set(["b5:0"]) };
  const choices = viewChoices(state);
  assert.deepEqual(choices, { folds: { b3: false }, processExpanded: ["process:b2"], rawTurns: { "user:t1": true }, capOpen: ["b5:0"] }, "Maps as objects, Sets as arrays, empties omitted");
  const round = parseViewMemory(serializeViewMemory({ following: false, key: "user:t1", top: 12.4, view: choices }));
  assert.deepEqual(round, { following: false, key: "user:t1", top: 12, view: choices }, "the choices survive the round trip");
  assert.deepEqual(parseViewMemory('{"following":true}'), { following: true }, "an old memory without choices still parses, without a view field");
  const fresh = { folds: new Map(), processFolds: new Map(), processExpanded: new Set(), promptExpanded: new Set(), rawTurns: new Map(), capOpen: new Set() };
  applyViewChoices(fresh, round.view);
  assert.equal(fresh.folds.get("b3"), false); assert.ok(fresh.capOpen.has("b5:0") && fresh.rawTurns.get("user:t1") === true);
  // #s223 dropped `openImages`: a memory saved before it still carries the key, which is ignored.
  const stale = { folds: new Map(), processFolds: new Map(), processExpanded: new Set(), promptExpanded: new Set(), rawTurns: new Map(), capOpen: new Set() };
  applyViewChoices(stale, { openImages: ["b9"], capOpen: ["b1:0"] });
  assert.ok(stale.capOpen.has("b1:0") && !("openImages" in stale), "a saved memory from before #s223 still restores, its openImages ignored");
  const vp = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(vp, /if \(this\.pendingView\) \{ applyViewChoices\(this\.state, this\.pendingView\); this\.pendingView = null; \}/, "restored with the first batch, after the store's reset");
  assert.match(vp, /const view = viewChoices\(this\.state\);/, "…and saved with the position");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /rerender: \(\) => \{ viewport\.readerReshaped\(\); viewport\.rerender\(\); viewport\.scheduleRemember\(\); paintJump\(\); \}/, "every choice schedules a save — and drops the tail pin first (#185), because everything reaching `rerender` is the reader reshaping the page themselves; then paints the jump on the grown page (#s700)");
  assert.match(viewSrc, /reshaped: \(\) => \{ viewport\.readerReshaped\(\); paintJump\(\); \},/, "…and the branches that grow the page IN PLACE, without a re-render, have their own way to say so — the cap expander reveals rows and never reaches `rerender`, which is the path #185 was actually reported from");
  assert.match(viewSrc, /addEventListener\("pagehide", \(\) => viewport\.remember\(\), \{ signal \}\);/, "…and leaving saves at once");
  console.log("#114 view state cases passed");
}

// #115: gutters never enter a selection; each code pane has its bar; copy skips gutters and marks.
{
  const vm = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(vm, /<div class="codefoot">\$\{cut\.button\}\$\{bar\}<\/div><\/div>`/, "the bar and the expander share the pane's foot");
  assert.match(vm, /data-code-size="-1"[^>]*aria-label="Smaller code in this block">A<\/button><span class="code-size-val" data-code-size-val><\/span><button[^>]*data-code-size="1"[^>]*aria-label="Larger code in this block">A<\/button>/, "a small A, the step, a large A (#s8: glyphs, their words in aria-label)");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /\[\.\.\.box\.querySelectorAll\("\.codecell"\)\]\.map\(cell => cell\.textContent\)\.join\("\\n"\)/, "copy joins the code cells only");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.codebox \.ln,\.codebox \.mark\{user-select:none\}/, "gutters and marks are unselectable");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  // #173: the bar drove the PAGE-WIDE preference while sitting on a block — global masquerading
  // as per-block. It now sets an override for the block it belongs to, keyed by record.
  assert.match(viewSrc, /codeSize: \(key, delta\) => setCodeOverride\(key, \{ size: clampSize\(effectiveCode\(key\)\.size \+ delta \* SIZE_STEP\) \}\)/, "the bar drives THIS BLOCK's size");
  assert.match(viewSrc, /codeWrap: key => setCodeOverride\(key, \{ wrap: !effectiveCode\(key\)\.wrap \}\)/, "the bar drives THIS BLOCK's wrapping");
  // #s1011: re-rendered inside a transaction, a block's A− near the end let the browser's pull onto
  // the end reach the engine as the reader's move, and following came on.
  assert.match(viewSrc, /if \(after\.wrap === before\.wrap\) \{[\s\S]*?lines\.style\.setProperty\("--code-size", `\$\{size\}px`\);[\s\S]*?paintCodeBars\(\);\n    viewport\.sizeStepped\(\{ reflow \}\);\n    return;\n  \}/, "…a size step alone is written on the mounted block and heard as a size step, as the classic page's is (#s1011)");
  // #s985 meets #s1011: over wrapped lines that size step reflows the block, so it notes the first
  // line in sight before the page moves, and the step keeps that line.
  assert.match(viewSrc, /if \(after\.wrap === before\.wrap\) \{\n    const reflow = after\.wrap \? viewport\.noteReflow\(\) : null;/, "…a block's own size step over wrapped lines notes the first line in sight (#s985)");
  console.log("#115 code pane cases passed");
}

// #116: a tool row has a spot link and a hash lands on any record, its chain opened.
{
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /class="spot-link renderer-spot" type="button" data-spot-link="\$\{escapeText\(view\.id\)\}"/, "a tool row's spot link");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /const index = recordState\.records\.findIndex\(record => recordChain\(record, id, chain\)\);/, "a hash resolves through nested records");
  assert.match(viewSrc, /for \(const rid of chain\) recordState\.folds\.set\(rid, false\);/, "…opening the chain to it");
  assert.match(viewSrc, /if \(!jumpToRecord\(index, "hash"\)\) \{\n[\s\S]*?return false;\n  \}\n  hashWait = null;/, "…and lands there (#s277: or, its unit still on its way, waits for it unless the reader moves)");
  console.log("#116 deep link cases passed");
}

// #100: stepping re-enters from the viewport once the current hit is off screen; the term lands in view.
{
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /const onScreen = !!box && box\.bottom >= view\.top && \(box\.top < searchFloor\(view\) \|\| box\.top <= view\.bottom && viewport\.gapToBottom\(\) <= 1\);/, "the current hit's mark decides whether the sequence continues — in sight above whatever covers the transcript's foot, or at the view's end where nothing can lift it (#s257); a hit behind the turn bar at the top is behind the reader and counts as seen (#s263)");
  assert.match(viewSrc, /const k = matches\.findIndex\(index => index >= top\);/, "…else the first hit at or below the viewport top");
  assert.match(viewSrc, /recordState\.match = delta > 0 \? \(k >= 0 \? k : 0\) : \(k > 0 \? k - 1 : matches\.length - 1\);/, "forward from there, backward from the one above, wrapping");
  assert.match(viewSrc, /function landOnCurrentMark\(\) \{/, "the landing brings the term into view");
  assert.match(viewSrc, /if \(box\.top >= ceiling && box\.bottom <= floor\) return;\n(?:[^\n]*\n){4}\s*const space = Math\.max\(0, floor - ceiling\);\n(?:\s*\/\/[^\n]*\n)*\s*revealElement\(mark, \{ top: Math\.min\(120, ceiling - view\.top \+ Math\.min\(space \/ 3, Math\.max\(0, space - box\.height\)\)\), pin: "drop" \}\);/, "…between the turn bar and the cover, a third of the way down the space between them (#s263), never crossing the cover (#s267)");
  assert.match(viewSrc, /function searchCeiling\(view, mark\) \{\n\s*let ceiling = view\.top;\n\s*if \(getComputedStyle\(turnStickyBar\)\.display !== "none"\) \{/, "…the bar counted wherever it is drawn, on or off; on a phone it is not");
  assert.match(viewSrc, /const head = mark\?\.closest\("\[data-process-surface\]"\)\?\.querySelector\("\.process-surface-headbar"\);\n\s*if \(head && !head\.contains\(mark\)\) ceiling = Math\.max\(ceiling, view\.top \+ stuckTop\(head\) \+ head\.getBoundingClientRect\(\)\.height\);/, "…and the head of the process group holding the mark, which sticks there once the match is revealed (#s267), below the turn bar where one is drawn (#s1054)");
  assert.match(viewSrc, /const floor = searchFloor\(view\), ceiling = searchCeiling\(view, mark\);/, "…asked for the mark being landed");
  const vp = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(vp, /if \(reveal === "search" \|\| reveal === "hash"\) \{\n\s*const openAll = view =>/, "a search or deep-link reveal opens the nested chain and its caps");
  console.log("#100 hit stepping cases passed");
}

// #101: the scope grammar and per-part ownership are shared; the app shell counts per class.
{
  // #367: the prefix is u a t o w, `o(…)` naming tools.
  assert.deepEqual(parsePrefix("uo:x"), { set: { u: true, a: false, t: false, o: true, w: false }, tools: "", len: 3 }, "an order-free letter run then a colon");
  assert.deepEqual(parsePrefix("OU:x").set, parsePrefix("uo:x").set, "case-insensitive, order-free");
  assert.equal(parsePrefix(":u:x"), null, "a leading colon is no prefix (querySpans escapes it)");
  assert.equal(parsePrefix("uu:x"), null, "a repeated letter is a word");
  assert.equal(parsePrefix("needle"), null);
  assert.equal(parsePrefix("ub:x"), null, "b is gone (#367: old forms stop working)");
  assert.deepEqual(parsePrefix("uo(BR):x"), { set: { u: true, a: false, t: false, o: true, w: false }, tools: "BR", len: 7 }, "o(…) carries the tools it narrows to");
  assert.equal(parsePrefix("o()::x").tools, "", "an empty o() is every tool");
  assert.equal(parsePrefix("o(B:x"), null, "an unclosed o( is no prefix");
  assert.equal(parsePrefix("o(B R):x"), null, "no spaces inside o(…)");
  assert.deepEqual(scopeLetters(parsePrefix("wuo:x").set), ["u", "o"]); assert.deepEqual(activeLetters(parsePrefix("wuo:x").set), ["u", "o", "w"]);
  assert.equal(scopeMask(parsePrefix("uo:x").set), CLASS_BIT.u | CLASS_BIT.o);
  const record = { kind: "act", id: "b1", head: {}, body: [{ p: "md", h: "<p>Thinking</p>" }, { p: "blocks", items: [{ kind: "bash", id: "b2", head: { name: "Bash" }, body: [{ p: "pre", x: "NEEDLE out" }] }] }] };
  const tp = recordTextParts(record, stripTags, s => s.toLowerCase());
  assert.equal(tp.text.includes("needle out"), true, "lowercased per own text");
  assert.equal(tp.parts.length, 2); assert.equal(tp.parts[0].mask, CLASS_BIT.t); assert.equal(tp.parts[1].mask, CLASS_BIT.o, "a nested tool owns its text");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  // The gate itself now lives in the shared module, and BOTH pages run it (#118).
  const searchModule = readFileSync(new URL("../../claude-replay-html/src/html/shared/search.js", import.meta.url), "utf8");
  assert.match(searchModule, /if \(partWanted\(part, wanted, tools\)\) inScope \+= n;/, "stepping is gated by the scope, `o(…)` narrowing the tools class (#367)");
  assert.match(viewSrc, /const inScope = countRecord\(text, parts, query, whole, wanted, classCounts, tools\);/, "the app shell counts through the module");
  assert.match(viewSrc, /data-scope-count="\$\{key\}"/, "the scope rows carry counts");
  assert.match(viewSrc, /function applyScopeFromMenu\(\) \{/, "the buttons rewrite the box's prefix");
  const search = readFileSync(new URL("../../claude-replay-html/src/html/shared/search.js", import.meta.url), "utf8");
  assert.match(search, /^export \{ CLASS_BIT, CLASS_ORDER, MIN_NEEDLE, directMask, ownTextParts, recordText, recordTextParts, recordTextSize, LIVE_SEARCH_LIMIT, parsePrefix, scopeLetters, activeLetters, scopeMask, RESERVED_TOOLS, toolLetters, resolveTools, splitQuery, querySpans, toolMatches, recordHasTool, zeroCounts, countRecord, countLabel, prefixOf, writePrefix, stripTags, wholeAt, countOcc, hitsUnder, markHits \};\s*$/m);
  console.log("#101 scope cases passed");
}

// #s1438: a phrase is found across bold, code, a link and highlighted tokens, in the text both pages
// search and in the page they mark, and never across two paragraphs, items or cells.
{
  assert.equal(stripTags('<p>The <strong>north <em>mast</em></strong> stands by <code>quay 4</code>, <a href="/x" target="_blank">past</a> <del>the</del> light.</p>'), "\nThe north mast stands by quay 4, past the light.\n");
  assert.equal(stripTags("one<br>two</p><p>three<td>four<hr>five"), "one two\n\nthree\nfour\nfive", "a line break is a gap, any other tag ends the line");
  assert.equal(stripTags("a<abbr>b</abbr><b>c</b>"), "a\nb\n\nc\n", "by the whole name of a tag the renderer writes");
  assert.equal(stripTags("<code>&amp;lt;b&amp;gt; &amp;amp;</code> &lt;b&gt; &quot;&#39;"), "&lt;b&gt; &amp; <b> \"'", "an entity written out in code is read as the page shows it");
  // A stand-in for the page's nodes: a string is a text node, [tag, class, ...children] an element.
  const node = (made, parent = null) => {
    if (typeof made === "string") return { nodeType: 3, nodeValue: made, length: made.length, parentElement: parent };
    const [tag, className, ...children] = made, e = { nodeType: 1, tagName: tag.toUpperCase(), className, classList: { contains: c => className.split(" ").includes(c) }, parentElement: parent };
    const kids = children.map(c => node(c, e));
    kids.forEach((k, i) => { k.nextSibling = kids[i + 1] || null; });
    e.firstChild = kids[0] || null;
    return e;
  };
  const found = (made, words, whole = false, admits = () => true) => hitsUnder(node(["div", "", ...made]), words, whole, admits).map(pieces => pieces.map(p => p.node.nodeValue.slice(p.from, p.to)));
  const line = [["p", "", "The ", ["strong", "", "north ", ["em", "", "mast"]], " stands by ", ["code", "", "quay 4"], ", north."]];
  assert.deepEqual(found(line, "north mast stands"), [["north ", "mast", " stands"]], "one hit, a piece in each text it crosses");
  assert.deepEqual(found(line, "north"), [["north "].map(t => t.trim()), ["north"]], "a hit inside one text is one piece");
  assert.deepEqual(found(line, "quay 4, n"), [["quay 4", ", n"]]);
  assert.deepEqual(found([["p", "", "MAST", ["strong", "", "mast"], "mast"]], "mast"), [["MAST"], ["mast"], ["mast"]], "hits that touch are told apart");
  assert.deepEqual(found([["p", "", "a", ["em", "", "ba"], "bab"]], "abab"), [["a", "ba", "b"]], "and none overlaps the one before it");
  assert.deepEqual(found([["p", "", "one", ["br", ""], "two"]], "one two"), [["one", "two"]], "a line break reads as a gap and is no piece");
  assert.deepEqual(found([["p", "", "tern"], ["p", "", "heron"]], "ternheron"), [], "no hit across two paragraphs");
  assert.deepEqual(found([["p", "", "tern"], " ", ["p", "", "heron"]], "tern heron"), []);
  assert.deepEqual(found([["span", "gut", "12"], ["span", "codecell", ["span", "kw", "let"], " x"]], "12let"), [], "a gutter's number and the code beside it are not one word");
  assert.deepEqual(found([["span", "gut", "12"], ["span", "codecell", ["span", "kw", "let"], " x"]], "let x"), [["let", " x"]], "the highlighter's tokens are one line");
  assert.deepEqual(found([["div", "mermaid-diagram", "tern"], ["style", "", "tern"], ["script", "", "tern"], "tern"], "tern"), [["tern"]], "a diagram's labels and a style's text are no words of the transcript");
  assert.deepEqual(found([["p", "", "re", ["strong", "", "moor"], " moor"]], "moor", true), [["moor"]], "whole words are judged across a mark: 'remoor' holds none");
  assert.deepEqual(found([["p", "", "tern ", ["em", "", "tern"]], ["p", "", "tern"]], "tern", false, n => n.nodeValue === "tern "), [["tern"], ["tern"]], "a run is asked about once, by its first text");
  assert.deepEqual(found([["p", "", ["strong", "", "\u0130\u0130"], " north ", ["em", "", "mast"], " \u0130x"]], "north mast"), [["north ", "mast"]], "a letter that lowercases to two units moves no mark after it");
  assert.deepEqual(found([["p", "", "a\u0130b"]], "\u0130".toLowerCase()), [["\u0130"]], "and is marked whole itself");
  assert.deepEqual(found(line, ""), [], "an empty query marks nothing");
  // #s1441: a note's words begin with the changed file's name, a link with a class of each page's own.
  for (const [tag, className] of [["span", "renderer-note-file"], ["a", "tool-path note-file"]]) {
    assert.deepEqual(found([["p", "", [tag, className, "a.rs"], " changed"]], "a.rs changed"), [["a.rs", " changed"]], `${className} reads on into the note's words`);
    assert.deepEqual(found([["p", "", [tag, className, "a.rs"]], ["p", "", "changed"]], "a.rschanged"), [], `${className} takes no run across two lines`);
  }
  assert.deepEqual(found([["div", "", ["a", "tool-path", "src/a.rs"], " changed"]], "a.rs changed"), [], "a head's path is no part of the words beside it");
  assert.ok(wholeAt("\u{1F600}mast", 2, 4) && !wholeAt("\u{20000}mast", 2, 4) && !wholeAt("mast\u{20000}", 0, 4), "a character of two units on either side is read whole");
  console.log("#s1438 phrases across marks passed");
}

// #104: above the shared haystack limit both pages search on Enter.
{
  assert.equal(LIVE_SEARCH_LIMIT, 10 * 1024 * 1024, "the owner's threshold");
  const record = { kind: "act", head: { name: "Bash" }, body: [{ p: "md", h: "<p>hi</p>" }, { p: "blocks", items: [{ kind: "bash", head: {}, body: [{ p: "pre", x: "x".repeat(100) }] }] }] };
  assert.equal(recordTextSize(record), 4 + 9 + 100, "head strings, part strings, nested records — without building the text");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /const liveSearchLimit = Number\(new URLSearchParams\(location\.search\)\.get\("liveSearchLimit"\)\) \|\| LIVE_SEARCH_LIMIT;/, "the shared limit, which a case may lower for one page (#308)");
  assert.match(viewSrc, /function searchIsLive\(\) \{\n(?:\s*\/\/.*\n)*\s*if \(recordStore\.windowed && owedIndex\(\)\) return false;\n\s*let n = 0; for \(const s of recordState\.recSizes\) n \+= s; return n <= liveSearchLimit;\n\}/, "live while small (#s278: and on Enter while a records-by-turn head is out, where the server answers)");
  // #308: the Enter that runs a pending search also steps — to the nearest hit from the reader.
  assert.match(viewSrc, /if \(recordState\.pendingSearch\) \{ recordState\.pendingSearch = false; updateSearch\(true\); \}\n\s*stepSearch\(event\.shiftKey \? -1 : 1\);/, "Enter runs a pending search AND steps (#308)");
  console.log("#104 large-session search cases passed");
}

// #103: the process header's turn ordinal comes from the unit, not from a CSS counter.
{
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /data-turn="\$\{escapeText\(unit\.turn\)\}" data-turn-label="\$\{escapeText\(String\(unit\.turn\)\.padStart\(2, "0"\)\)\}"/, "the surface carries its turn");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(comp, /<span class="process-surface-label" data-turn-label="\$\{escapeText\(String\(unit\.turn\)\.padStart\(2, "0"\)\)\}"/, "the label element carries it (attr() reads the pseudo-element's own element)");
  assert.match(css, /\.process-surface-label\[data-turn-label\]:after\{content:"Turn " attr\(data-turn-label\)\}/, "…and the label reads it, not the counter");
  console.log("#103 turn ordinal cases passed");
}

// #99: a turn's chrome never enters a selection.
{
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.turn \.spot-link,\.turn \.raw-toggle,\.turn \.turn-time,\.turn \.prompt-expand,[^{]*\{user-select:none\}/, "spot links, raw toggles, the time and the expander are unselectable");
  console.log("#99 selection cases passed");
}

// #117: a tool head's state, exit and duration are the shared module's reading of its chips.
{
  assert.equal(displayName("Edit"), "Update");
  assert.equal(displayName("MultiEdit"), "Update");
  assert.equal(displayName("Bash"), "Bash");
  const failed = toolHead({ name: "Bash", target: "cargo test", chips: [{ c: "fail", x: "exit 1 · 2.50s" }] });
  assert.deepEqual([failed.state, failed.exit, failed.duration, failed.failed], ["failed", 1, "2.50s", true]);
  // RE-PINNED by #234, deliberately. The pill was rebuilt from two fields and DISCARDED the rest
  // of the chips, so a duration the classic page showed never reached the shell. It is now
  // chip-faithful: say what the chips say, and add the failure word only when they do not
  // already say it. `failed` is not in these chips, so it leads; the duration now survives.
  assert.equal(stateLabel(failed), "failed · exit 1 · 2.50s", "a failure names its word and everything its chips carry");
  const declined = toolHead({ chips: [{ c: "fail", x: "declined · 42ms" }] });
  // Here the word IS in the chips, so the pill is the chip text unchanged — never said twice.
  assert.deepEqual([declined.state, declined.status, declined.duration, stateLabel(declined)], ["failed", "declined", "42ms", "declined · 42ms"]);
  // #s600: a call a hook or a permission rule stopped before it ran keeps its own word, and reads
  // as a failure even where its chip carries no class.
  const blocked = toolHead({ chips: [{ x: "blocked" }] });
  assert.deepEqual([blocked.state, blocked.status, stateLabel(blocked)], ["failed", "blocked", "blocked"]);
  const long = toolHead({ chips: [{ x: "exit 0 · 1m 5s" }] });
  assert.deepEqual([long.state, long.exit, long.duration, stateLabel(long)], ["completed", 0, "1m 5s", "exit 0 · 1m 5s"]);
  // #s126: the exit code is a fact and the chip's class the verdict. A non-zero exit the client
  // called no failure (Qwenwork's grep exit 1, "No matches found") reaches the page unclassed and
  // must not be drawn failed; the same exit classed "fail" still is.
  const interpreted = toolHead({ name: "Bash", chips: [{ x: "exit 1" }] });
  assert.deepEqual([interpreted.state, interpreted.exit, interpreted.failed, stateLabel(interpreted)], ["completed", 1, false, "exit 1"], "an unclassed non-zero exit is not a failure");
  const interpretedView = viewRecord({ kind: "bash", id: "b2", head: { name: "Bash", target: "rg x", chips: [{ x: "exit 1" }] }, body: [{ p: "pre", x: "[exit 1: No matches found]" }] });
  assert.deepEqual([interpretedView.state, interpretedView.error, interpretedView.exit, interpretedView.pill], ["completed", false, 1, "exit 1"]);
  assert.deepEqual([toolHead({ chips: [{ c: "fail", x: "exit 1" }] }).state], ["failed"], "the server's class still makes it a failure");
  const read = toolHead({ name: "Read", chips: [{ x: "12 lines" }] });
  assert.deepEqual([read.state, read.lines, stateLabel(read)], ["completed", 12, "12 lines"]);
  // "launched" is the LAUNCH EVENT of an async spawn, not liveness: present.rs spawn_chip writes
  // it whatever the spawn's status, and the terminal verb arrives on a separate AgentDone record.
  const launched = toolHead({ chips: [{ x: "3 tools · launched" }] });
  assert.deepEqual([launched.state, launched.status, stateLabel(launched)], ["completed", "launched", "3 tools · launched"], "a launch event is not a running head");
  assert.equal(toolHead({ chips: [{ x: "launched" }] }).running, undefined, "a head carries no liveness at all");
  const killed = toolHead({ chips: [{ c: "fail", x: "killed" }] });
  assert.deepEqual([killed.state, stateLabel(killed)], ["failed", "killed"], "a failure keeps the server's own word");
  assert.equal(toolHead({ chips: [{ x: "done" }] }).state, "completed");
  assert.equal(displayName("constructor"), "constructor", "the name map has no prototype");
  assert.equal(toolHead({ name: "Thinking" }).state, null, "a chipless head keeps its renderer's own word");
  assert.equal(stateLabel(toolHead({ chips: [{ c: "fail", x: "failed" }] })), "failed", "Claude's format has no exit code");
  // The view model consumes it — no regex over chip text remains — and the pill shows its label.
  const view = viewRecord({ kind: "bash", id: "b1", head: { name: "Bash", target: "cargo test", chips: [{ c: "fail", x: "exit 1 · 2.50s" }] }, body: [{ p: "pre", x: "error" }] });
  assert.deepEqual([view.state, view.error, view.exit, view.duration, view.pill], ["failed", true, 1, "2.50s", "failed · exit 1 · 2.50s"]);
  const edit = viewRecord({ kind: "edit", id: "e1", head: { name: "Edit", target: "README.md", chips: [{ c: "add", x: "+1" }, { c: "del", x: "−1" }] }, body: [] });
  // #s23: an edit's counts are its BADGE, not its pill (a phone hides the pill).
  assert.deepEqual([edit.name, edit.state, edit.pill, edit.change.map(c => c.text)], ["Update", null, "", ["+1", "−1"]]);
  assert.equal(viewRecord({ kind: "think", id: "t1", head: {}, body: [{ p: "md", x: "hm" }] }).state, null);
  const spawn = viewRecord({ kind: "agent", id: "a1", head: { name: "Agent", chips: [{ x: "launched" }] }, body: [] });
  assert.deepEqual([spawn.state, spawn.running, spawn.pill], ["completed", false, "launched"], "a finished session's spawns are not left running");
  const cmd = viewRecord({ kind: "command", id: "c1", head: { badge: "/compact", preview: "", chips: [{ x: "12 lines" }] }, body: [] });
  assert.deepEqual([cmd.command.name, cmd.command.lines], ["compact", "12 lines"], "a command card's lines chip is the module's count");
  assert.equal(viewRecord({ kind: "command", id: "c2", head: { badge: "/compact", chips: [] }, body: [] }).command.lines, "", "…and absent when the wire carries none");
  const vm = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.doesNotMatch(vm, /fail\|error|running\|active|lines\$\/|\.find\(x => \//, "the state is not a regex over chip text");
  assert.match(vm, /from "\.\/shared\/tool-head\.js"/);
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /\$\{view\.state \? statePillHtml\(view\.pill, view\.word\) : escapeText\(status === "completed" \? "" : status\)\}/, "the pill shows the module's label (its word apart, #s628)");
  // #129, #s698: the head's click cycle. From folded: the output, then the whole command, then
  // back to the one line. A target that already fits keeps the plain toggle.
  let step = 0;
  const walk = [];
  for (let i = 0; i < 5; i++) {
    const at = headStepState(step);
    walk.push(`${at.open ? "open" : "closed"}/${at.full ? "full" : "clipped"}`);
    step = nextHeadStep(step, true);
  }
  assert.deepEqual(walk, ["closed/clipped", "open/clipped", "open/full", "closed/clipped", "open/clipped"], "three clicks round: the output, the command, then folded at once (#s698)");
  let short = 0;
  const plain = [];
  for (let i = 0; i < 3; i++) { plain.push(headStepState(short).open); short = nextHeadStep(short, false); }
  assert.deepEqual(plain, [false, true, false], "nothing clipped, nothing to stop at: the plain toggle");
  assert.deepEqual([headStepOf(false, false), headStepOf(true, false), headStepOf(true, true)], [0, 1, 2], "a restored head knows which step it is at");
  const comp129 = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp129, /const at = state\.headSteps\?\.has\(id\) \? state\.headSteps\.get\(id\) : headStepOf\(!renderer\.classList\.contains\("closed"\), full\);/, "the app shell head cycles from the step it REMEMBERS…");
  assert.match(comp129, /state\.headSteps\?\.set\(id, step\);/, "…and records where the click left it");
  assert.match(comp129, /const clipped = full \|\| \(!!target && target\.scrollWidth - target\.clientWidth > 1\);/, "…and asks whether there is anything to reveal");
  const js129 = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(js129, /var at = f\.dataset\.step === undefined \? shared\.headStepOf\(f\.dataset\.open === "1", f\.dataset\.full === "1"\) : Number\(f\.dataset\.step\);/, "the classic page cycles through the same rule, from its own remembered step");
  assert.match(js129, /f\.dataset\.step = String\(step\);/);
  assert.match(js129, /return t\.scrollWidth - t\.clientWidth > 1;/);
  console.log("#117 tool head cases passed");
}

// #122: a bare tool result reads as the classic page draws it — a Result row whose body wears
// the ⎿ gutter, from the shared module.
{
  assert.equal(RESULT_MARK, "⎿");
  assert.equal(
    resultBodyHtml("<pre>out</pre>", { result: "r", lead: "l", box: "b" }),
    '<div class="r"><span class="l">⎿</span><div class="b"><pre>out</pre></div></div>',
    "the mark and the box around the output"
  );
  // The server names a bare result and writes no `tool` field — only a call carries one.
  const bare = viewRecord({ kind: "tool", id: "r1", head: { name: "Result", target: "checked 42 files…" }, body: [{ p: "pre", x: "line one\nline two" }] });
  assert.deepEqual([bare.name, bare.summary, bare.bare], ["Result", "checked 42 files…", true]);
  const call = viewRecord({ kind: "bash", id: "b9", tool: "Bash", head: { name: "Bash", target: "echo hi" }, body: [{ p: "pre", x: "hi" }] });
  assert.equal(call.bare, false, "a tool call keeps this shell's own rail");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /return view\.bare \? resultBodyHtml\(html, APP_RESULT\) : html;/, "the app shell draws it through the module");
  assert.match(comp, /const APP_RESULT = \{ result: "renderer-result", lead: "renderer-result-lead", box: "renderer-result-box" \};/);
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.renderer-result\{display:flex;gap:8px\}/, "…and styles it beside the output");
  console.log("#122 bare result cases passed");
}

// #121: an agent's own question to the reader is one card, drawn by both pages.
{
  assert.equal(isInteraction({ kind: "request_user_input" }), true);
  assert.equal(isInteraction({ kind: "something_else" }), false);
  assert.equal(isInteraction(null), false);
  const waiting = interactionCard({ kind: "request_user_input", resolved: false, answers: [] }, "Which shell should stay?");
  assert.deepEqual([waiting.state, waiting.icon, waiting.title, waiting.text], ["waiting", "?", "Waiting for user input", "Which shell should stay?"]);
  assert.match(waiting.meta, /Monitor cannot submit this native prompt/, "the question is the body; where to answer is the note");
  const bare = interactionCard({ kind: "request_user_input", resolved: false, answers: [] }, "");
  assert.equal(bare.meta, "", "…and the note is not said twice when there is no question");
  const done = interactionCard({ kind: "request_user_input", resolved: true, answers: [{ id: "shell", label: "Keep classic" }] }, "Which shell should stay?");
  assert.deepEqual([done.state, done.icon, done.title, done.answers.length], ["resolved", "✓", "User input received", 1]);
  const html = interactionHtml({ kind: "request_user_input", resolved: true, answers: [{ id: "shell", label: "Keep <classic>" }] }, "", { card: "c", icon: "i", copy: "p", meta: "m", answers: "as", answer: "a" });
  assert.match(html, /^<div class="c resolved"><span class="i" aria-hidden="true">✓<\/span>/);
  assert.match(html, /<span class="a"><span>Keep &lt;classic&gt;<\/span><small>shell<\/small><\/span>/, "an answer's label is escaped");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /return interactionHtml\(view\.interaction, view\.summary, APP_INTERACTION\);/, "the app shell draws the shared card");
  assert.doesNotMatch(comp, /Waiting for user input|Monitor cannot submit/, "…and holds none of the words itself");
  console.log("#121 request-for-input cases passed");
}

// #280: every question on the card is drawn alike, and every answer the reader gave is on it.
{
  const asked = [
    { header: "Exit code", question: "What should init exit with?", multi: false, options: [{ label: "exit 2", description: "One convention.", chosen: true }, { label: "exit 0", description: "", chosen: false }], notes: "check the installer" },
    { header: "Switch", question: "Where should the switch live?", multi: false, options: [{ label: "Both", description: "The verb owns it.", chosen: false }], typed: "Both - ask for the \"manage\" privilege, <later>" },
  ];
  const interaction = { kind: "request_user_input", resolved: true, answers: [], asked };
  // The summary is the call's target: the FIRST question, " +1".
  const summary = "What should init exit with? +1";
  const card = interactionCard(interaction, summary);
  assert.equal(card.text, "Answered in the agent client", "a card that lists its questions does not promote the first into its headline");
  assert.equal(card.meta, "", "…and says where the answer went once");
  const classes = { card: "c", icon: "i", copy: "p", meta: "m", answers: "as", answer: "a", question: "q", reply: "r" };
  const html = interactionHtml(interaction, summary, classes);
  assert.equal(html.split("What should init exit with?").length - 1, 1, "each question is printed once");
  const blocks = html.match(/<div class="q">.*?<\/p>/g) || [];
  assert.deepEqual(
    blocks.map(b => b.replace(/>[^<]*</g, "><")),
    ['<div class="q"><small class="m"></small><p></p>', '<div class="q"><small class="m"></small><p></p>'],
    "every question is the same markup: its header in the note type, the question at reading size",
  );
  assert.match(html, /<span class="a"><span>✓ exit 2<\/span><small>One convention\.<\/small><\/span>/, "a pick is a ticked chip");
  assert.match(html, /<span class="a"><span>Both<\/span>/, "the option a typed answer happens to start with is NOT ticked");
  assert.match(
    html,
    /<div class="r"><small>Typed answer<\/small><span>✓ Both - ask for the &quot;manage&quot; privilege, &lt;later&gt;<\/span><\/div>/,
    "the reader's own words are on the card, whole and escaped, ticked and captioned — a reply, not an option",
  );
  assert.match(html, /<div class="r"><small>Notes<\/small><span>check the installer<\/span><\/div>/, "the notes they attached are there too");
  const multi = interactionHtml({ kind: "request_user_input", resolved: false, answers: [], asked: [{ header: "Crates", question: "Which?", multi: true, options: [] }] }, "", classes);
  assert.match(multi, /<small class="m">Crates · any number<\/small><p>Which\?<\/p>/, "a multi-select says so in its lead, not in its question");
  console.log("#280 question-and-reply cases passed");
}

// #281: a call that came back without an answer is settled, and says why — never "waiting".
{
  const asked = [{ header: "Q", question: "Cut it now?", multi: false, options: [{ label: "Yes", description: "", chosen: false }] }];
  const card = unanswered => interactionCard({ kind: "request_user_input", resolved: true, answers: [], asked, unanswered }, "Cut it now?");
  const timeout = card({ why: "timeout", seconds: 60 });
  assert.deepEqual([timeout.state, timeout.icon, timeout.title], ["unanswered", "–", "No answer"], "a timed-out question is not waiting and not answered");
  assert.equal(timeout.text, "The agent client stopped waiting after 60s; the agent went on without an answer.");
  assert.match(card({ why: "declined" }).text, /^Declined in the agent client/);
  assert.match(card({ why: "failed" }).text, /failed before it was answered/);
  assert.match(card({ why: "none" }).text, /came back without an answer/);
  const pending = interactionCard({ kind: "request_user_input", resolved: false, answers: [], asked, unanswered: { why: "timeout" } }, "");
  assert.equal(pending.state, "waiting", "`unanswered` means nothing on a call still waiting");
  const classes = { card: "c", icon: "i", copy: "p", meta: "m", answers: "as", answer: "a", question: "q", reply: "r" };
  const html = interactionHtml({ kind: "request_user_input", resolved: true, answers: [], asked, unanswered: { why: "declined" } }, "", classes);
  assert.match(html, /^<div class="c unanswered"><span class="i" aria-hidden="true">–<\/span><div class="p"><strong>No answer<\/strong>/, "the page styles the state by its class");
  assert.match(html, /<span class="a"><span>Yes<\/span><\/span>/, "the options are still listed, nothing ticked");
  assert.doesNotMatch(html, /Their words/, "a bare decline carries no words of the reader's");
  console.log("#281 unanswered cases passed");
}

// #s684: a question the reader chose to discuss says so, with what they answered on its questions;
// a decline with the reader's own words shows them, captioned as theirs.
{
  const classes = { card: "c", icon: "i", copy: "p", meta: "m", answers: "as", answer: "a", question: "q", reply: "r" };
  const asked = [
    { header: "Q", question: "Cut it now?", multi: false, options: [{ label: "Yes", description: "", chosen: true }, { label: "No", description: "", chosen: false }] },
    { header: "Crate", question: "Which crate first?", multi: false, options: [{ label: "engine", description: "", chosen: false }], notes: "after <lunch>" },
  ];
  const discussed = { kind: "request_user_input", resolved: true, answers: [], asked, unanswered: { why: "discuss" } };
  const card = interactionCard(discussed, "Cut it now? +1");
  assert.deepEqual([card.state, card.icon, card.title], ["unanswered", "↩", "Chose to discuss"], "settled, and not titled as a question with no answer");
  assert.equal(card.text, "Discussed in the agent client instead of answered; the agent was told to ask what they want to clarify.");
  assert.doesNotMatch(card.text, /Declined/, "a question the reader chose to discuss is not declined");
  const html = interactionHtml(discussed, "", classes);
  assert.match(html, /<span class="a"><span>✓ Yes<\/span><\/span>/, "what they answered before choosing to discuss is ticked");
  assert.match(html, /<div class="r"><small>Notes<\/small><span>after &lt;lunch&gt;<\/span><\/div>/, "…and their notes are on their question");
  const declined = interactionHtml({ kind: "request_user_input", resolved: true, answers: [], asked: [asked[0]], unanswered: { why: "declined", said: "Hold it until <Thursday>." } }, "", classes);
  assert.match(declined, /<strong>No answer<\/strong><p>Declined in the agent client; the agent was told not to proceed\.<\/p>/, "a decline with words is still a decline");
  assert.match(declined, /<div class="r"><small>Their words<\/small><span>Hold it until &lt;Thursday&gt;\.<\/span><\/div><\/div><\/div>$/, "…with the reader's words after the questions, escaped and captioned as theirs");
  const stray = interactionCard({ kind: "request_user_input", resolved: true, answers: [], asked, unanswered: { why: "timeout", said: "x" } }, "");
  assert.equal(stray.said, "", "words ride only on a decline");
  console.log("#s684 discuss and declined-with-words cases passed");
}

// #282: an option's preview — the asker's drawing — is on the card, on demand but for the chosen one's.
{
  const asked = [{ header: "Layout", question: "Which layout?", multi: false, options: [
    { label: "Board", description: "cards", chosen: true, preview: "┌─ <board> ─┐\n│ [a]  [b]  │" },
    { label: "List", description: "", chosen: false, preview: "- a\n- b" },
    { label: "Grid", description: "", chosen: false },
  ] }];
  const classes = { card: "c", icon: "i", copy: "p", meta: "m", answers: "as", answer: "a", question: "q", reply: "r", preview: "v" };
  const html = interactionHtml({ kind: "request_user_input", resolved: true, answers: [], asked }, "", classes);
  const previews = html.match(/<details class="v"( open)?><summary>[^<]*<\/summary><pre>[^<]*<\/pre><\/details>/g) || [];
  assert.equal(previews.length, 2, "one preview per option that has one — none for the option without");
  assert.match(previews[0], /^<details class="v" open><summary>Preview · Board<\/summary><pre>┌─ &lt;board&gt; ─┐\n│ \[a\]  \[b\]  │<\/pre>/, "the chosen option's opens with the card, verbatim and escaped");
  assert.match(previews[1], /^<details class="v"><summary>Preview · List<\/summary>/, "the others wait to be opened");
  console.log("#282 option preview cases passed");
}

// #118: the search and the filter are one set of rules, and both pages run them.
{
  assert.deepEqual(CLASS_ORDER, ["u", "a", "t", "o"]);
  assert.equal(MIN_NEEDLE, 2);
  const scoped = splitQuery("uo:needle");
  assert.deepEqual([scoped.needle, scoped.lc, scopeLetters(scoped.set), scoped.tooShort], ["needle", "needle", ["u", "o"], false]);
  assert.deepEqual([splitQuery("auto:").needle, scopeLetters(splitQuery("auto:").set)], ["", ["u", "a", "t", "o"]],
    "#367: a prefix is a prefix even alone — chips compose the box as prefix then text, so `o(B):` alone must stay the tools it names");
  assert.deepEqual([splitQuery(":uo:x").needle, splitQuery(":uo:x").set], ["uo:x", null], "a leading colon escapes");
  assert.equal(splitQuery("a").tooShort, true, "one character searches nothing");
  assert.equal(splitQuery("ab").tooShort, false);
  // The counts row is filled whatever the scope; only the RETURN is scoped. A record's own
  // text is the unscoped truth, so the bytes no part claims are counted too.
  const parts = [{ start: 0, end: 6, mask: CLASS_BIT.u }, { start: 6, end: 12, mask: CLASS_BIT.o, tool: "Bash" }, { start: 12, end: 18, mask: CLASS_BIT.o, tool: "Read" }];
  const text = "aa aa aa aa aa aa ";
  const counts = zeroCounts();
  assert.equal(countRecord(text, parts, "aa", false, CLASS_BIT.u, counts), 2, "scoped: the parts in scope");
  assert.deepEqual([counts.u, counts.o, counts.t], [2, 4, 0], "…and every class row still fills");
  const open = zeroCounts();
  assert.equal(countRecord(text, parts, "aa", false, 0, open), 6, "unscoped: the record's own text");
  assert.equal(countRecord(text, parts, "aa", false, CLASS_BIT.o, null, []), 4, "`o:` is every tool");
  // #367: `o(…)` narrows the TOOLS class and nothing else — `uo(B): x` is x in your turns OR in Bash
  // calls, so no letter and no tool can contradict each other (#356's clashes cannot be typed).
  const bash = [{ name: "Bash", prefix: false }];
  assert.equal(countRecord(text, parts, "aa", false, CLASS_BIT.o, null, bash), 2, "`o(B):` — Bash calls only");
  assert.equal(countRecord(text, parts, "aa", false, CLASS_BIT.u | CLASS_BIT.o, null, bash), 4, "`uo(B):` — your turns AND Bash calls, never Read");
  assert.equal(countRecord("one two one", [{ start: 0, end: 11, mask: CLASS_BIT.u }], "one", true, CLASS_BIT.u, null), 2, "whole words");
  assert.equal(countLabel(1, null, false), "1 hit");
  assert.equal(countLabel(12, parsePrefix("uo:x").set, false), "12 hits in uo");
  assert.equal(countLabel(4, parsePrefix("uo(B):x").set, false, "B"), "4 hits in uo(B)", "the label names the tools as the box does");
  assert.equal(countLabel(3, parsePrefix("w:x").set, true), "3 hits · whole words", "whole words alone scopes nothing");
  // §8: the menu writes the ONE prefix, at the start; the reader's words are kept as typed.
  assert.equal(writePrefix("uo:needle", ["a"]), "a: needle");
  assert.equal(writePrefix("uo:needle", []), "needle", "no letters, no prefix");
  assert.equal(writePrefix("  needle", ["u", "o"]), "uo: needle");
  assert.equal(writePrefix("needle", ["u"], "BR"), "uo(BR): needle", "tools imply o");
  assert.equal(writePrefix(":uo: needle", ["t"]), "t: :uo: needle", "an escaped prefix is the reader's text, kept as typed");
  assert.equal(prefixOf(["w", "o", "u"], ""), "uow:", "canonical order");
  // Old forms stop working (owner, 2026-10-02): every one of them is text now.
  for (const old of ["scope:ub x", "tool:Bash x", "tools:Read x", "ub: x", "b: x", "re: x", "u+a: x"]) {
    const r = splitQuery(old);
    assert.deepEqual([r.needle, r.set, r.tools], [old, null, []], `${old} is text`);
  }
  // The tool letters (#367): reserved ones never move, whatever the session holds.
  assert.deepEqual(RESERVED_TOOLS.map(([l, n]) => l + n).join(" "), "BBash RRead WWrite EUpdate AAgent SSkill QAskUserQuestion FWebFetch");
  const letters = toolLetters({ Grep: 9, Buildx: 3, advisor: 2, Bash: 1 });
  assert.deepEqual(letters.map(e => e.key + "=" + e.letter), ["Grep=G", "Buildx=b", "advisor=a", "Bash=B"],
    "a reserved letter is never handed to another tool — Buildx takes `b`, not Bash's `B`");
  assert.deepEqual(toolLetters({ Buildx: 1 }).map(e => e.letter), ["b"], "…even in a session with no Bash at all");
  assert.deepEqual(resolveTools("B", toolLetters({ Grep: 1 })), bash, "a reserved letter resolves where its tool never ran");
  assert.deepEqual(resolveTools("Gb", letters).map(t => t.name), ["Grep", "Buildx"], "the session's letters, case-sensitive");
  assert.deepEqual(resolveTools("Bash,Read", []).map(t => t.name), ["Bash", "Read"], "names, comma-separated");
  assert.deepEqual(resolveTools("Edit", []).map(t => t.name), ["Update"], "an Edit is shown, and carried, as Update");
  assert.deepEqual(resolveTools("mcp__github__*", []), [{ name: "mcp__github__", prefix: true }], "a family");
  const q = splitQuery("uo(BR): rm -rf");
  assert.deepEqual([q.needle, scopeLetters(q.set), q.tools.map(t => t.name), q.toolSpec], ["rm -rf", ["u", "o"], ["Bash", "Read"], "BR"]);
  // The filter chain: a parent whose child matches is on the chain, and the walk says which.
  const seen = [];
  const tree = { id: "p", kind: "act", body: [{ p: "blocks", items: [{ id: "c1", kind: "bash", body: [] }, { id: "c2", kind: "read", body: [] }] }] };
  assert.equal(chainWalk(tree, rec => rec.kind === "bash", (rec, direct) => seen.push([rec.id, direct])), true);
  assert.deepEqual(seen, [["c1", true], ["p", false]], "the match, then the ancestor that contains it");
  assert.equal(chainWalk(tree, rec => rec.kind === "write", null), false, "nothing under it, no chain");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /const q = splitQuery\(raw, undefined, spec => resolveToolSpec\(spec, toolLetters\(\)\)\);/, "the app shell splits the query through the module, its letters the shared table's");
  // The count is the shared label (#367: no clash to name instead — none can be built).
  assert.match(viewSrc, /paintMatchCount\(query \? \(remote\.ready \? countLabel\(total, set, whole, q\.toolSpec\) \+ \(remote\.found\?\.failed \? " · earlier turns not searched" : ""\) : "Searching…"\) : ""\);/);
  assert.doesNotMatch(shellSource, /facetClash|toolConflict|scopeConflict/, "#356's greying is gone with the clashes it greyed");
  // #303: the scope rows set the box's scope CHIP; the typed text keeps no prefix of its own.
  assert.match(viewSrc, /input\.value = writePrefix\(input\.value, \[\]\);\n\s*setScopeChip\(letters\);/);
  assert.match(viewSrc, /return chainWalk\(/, "…and walks the filter chain through the module");
  assert.doesNotMatch(shellSource, /function elementMask|function wholeAtText/, "its own copies are gone");
  // The mark gate is the record's KIND through the shared class table — the classic page's rule.
  // The old gate read the row's DISPLAY name, so an Edit (shown as "Update") was counted under
  // `e:` and marked nowhere.
  assert.match(viewSrc, /const mask = directMask\(row\?\.dataset\.recordKind \|\| ""\);\n\s*if \(!\(mask & wanted\)\) return false;/);
  assert.match(viewSrc, /return !\(mask & CLASS_BIT\.o\) \|\| toolMatches\(row\?\.dataset\.searchTool \|\| "", queryTools\(\)\);/, "…and a tool row's marks honour `o(…)` (#367)");
  assert.match(viewSrc, /kindInScope\(node\.parentElement\.closest\("\[data-record-kind\]"\), wanted\)/);
  const comp118 = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp118, /data-record-kind="\$\{escapeText\(view\.raw\?\.kind \|\| view\.renderer\)\}"/, "every renderer row carries its record kind");
  assert.match(comp118, /class="turn user" data-kind="user" data-record-kind="user"/);
  assert.match(comp118, /class="turn user command" data-kind="user" data-record-kind="command"/);
  assert.match(viewSrc, /const key = unitAtTop\(\);\n  const unit = recordState\.units\.find\(u => u\.key === key\);\n  if \(!unit\) return 0;/, "a unit key is resolved to a record index");
  assert.match(viewSrc, /let at = unit\.from;\n  for \(const element of unitRow\(key\)\?\.querySelectorAll\("\[data-block-index\]"\) \|\| \[\]\) \{\n[^\n]*\n\s*if \(Number\.isInteger\(index\) && index > at && index <= unit\.to && r\.height > 0 && r\.top <= line\) at = index;/, "…the last record row of that unit drawn at or above the line, its `.from` where none is (#s264)");
  assert.match(viewSrc, /const r = \(own \|\| row\)\?\.getBoundingClientRect\(\);/, "…and a landed hit is in view by its own row, its unit's where its row is not drawn (#s264)");
  assert.doesNotMatch(shellSource, /unitAtTop\(\)\?\.from/, "…never read as one");
  const js = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(js, /var q = shared\.splitQuery\(v, undefined, resolveSearchTools\);/, "the classic page runs the same split, with the same letters");
  assert.match(js, /qc\.textContent = hr[\s\S]{0,120}shared\.countLabel\(totalHits, searchScope, whole, searchToolSpec\);/);
  assert.match(js, /q\.value = shared\.writePrefix\(q\.value, letters, tools\);/);
  assert.match(js, /return shared\.chainWalk\(b, function \(rec\) \{ return filterMatchesDirect\(rec, want\); \}, null\);/);
  console.log("#118 shared search and filter cases passed");
}

// #107: the virtual window's arithmetic is one module, and it is the app shell's own numbers.
// These run DIFFERENTIALLY against transcriptions of the bodies viewport.js had before the
// extraction — the two implementations exist side by side only at this moment.
{
  const h = [40, 132, 8, 300, 132];
  const heightAt = i => h[i];
  const oldPrefix = (count, at) => { const p = [0]; for (let i = 0; i < count; i++) p.push(p.at(-1) + at(i)); return p; };
  const sums = prefixSums(5, heightAt);
  assert.deepEqual(sums, oldPrefix(5, heightAt));
  assert.deepEqual(sums, [0, 40, 172, 180, 480, 612]);
  const oldIndexAt = (p, count, y) => { if (!count) return 0; let lo = 0, hi = count; while (lo < hi) { const mid = (lo + hi) >> 1; if (p[mid + 1] > y) hi = mid; else lo = mid + 1; } return Math.min(lo, count - 1); };
  for (const y of [-50, 0, 39, 40, 171, 172, 179, 180, 479, 480, 611, 612, 9000]) {
    assert.equal(indexAt(sums, 5, y, true), oldIndexAt(sums, 5, y), `clamped index at ${y}`);
  }
  assert.equal(indexAt(sums, 5, 9000, false), 5, "unclamped, an offset past the end is past the end — the classic page's reading");
  assert.equal(indexAt([0], 0, 10, true), 0, "no items, no index");
  const oldRangeForScroll = (p, count, top, height, over) => ({ lo: oldIndexAt(p, count, Math.max(0, top - over)), hi: Math.min(count, oldIndexAt(p, count, top + height + over) + 1) });
  for (const top of [0, 100, 400, 612]) {
    assert.deepEqual(rangeForScroll(sums, 5, top, 200, 150), oldRangeForScroll(sums, 5, top, 200, 150), `range at ${top}`);
  }
  const oldRangeAround = (index, count, at, height, over) => { let lo = index, hi = index + 1, above = over, below = height + over; while (lo > 0 && above > 0) { lo--; above -= at(lo); } while (hi < count && below > 0) { below -= at(hi); hi++; } return { lo, hi }; };
  for (const index of [0, 2, 4]) {
    assert.deepEqual(rangeAround(index, 5, heightAt, 200, 150), oldRangeAround(index, 5, heightAt, 200, 150), `around ${index}`);
  }
  assert.deepEqual(clampRange(-5, 99, 5), { lo: 0, hi: 5 });
  assert.deepEqual(clampRange(4, 2, 5), { lo: 4, hi: 4 }, "a backwards range is empty, not inverted");
  assert.deepEqual(padHeights(sums, 1, 3, 5), { top: 40, bottom: 432 });
  assert.deepEqual(padHeights(sums, 0, 5, 5), { top: 0, bottom: 0 }, "everything mounted, no pads");
  // The measure threshold: more than a pixel tall, more than half a pixel different.
  assert.equal(heightChanged(132, 140, 1, 0.5), true);
  assert.equal(heightChanged(132, 132.4, 1, 0.5), false, "sub-pixel noise is not a height");
  assert.equal(heightChanged(132, 0.5, 1, 0.5), false, "an element that is not laid out yet is not a height");
  assert.equal(heightChanged(30, 40, 0, 0.5), true, "the classic page's floor is zero");
  assert.equal(correction(210, 200, 1), 10, "put the anchored row back where it was");
  assert.equal(correction(200.5, 200, 1), 0, "…but not by a pixel of noise");
  const items = [
    { index: 0, top: -80, bottom: -10, height: 70 },
    { index: 1, top: -10, bottom: 120, height: 130 },
    { index: 2, top: 120, bottom: 400, height: 280 },
  ];
  assert.equal(firstVisible(items, 0, 500, 1, false).index, 1, "the first row the reader can see");
  assert.equal(firstVisible(items, 0, 500, 1, true).index, 1);
  assert.equal(firstVisible([{ index: 9, top: 600, bottom: 700, height: 100 }], 0, 500, 1, false), null, "past the last of them there is no anchor at all");
  assert.equal(firstVisible([{ index: 3, top: -5, bottom: -5, height: 0 }, items[2]], 0, 500, 1, true).index, 2, "a row laid out to nothing is no anchor");
  // Rule 7, with each page's slacks.
  assert.equal(classifyScroll(false, true, 1, 2, 2, 80), "follow");
  assert.equal(classifyScroll(false, true, 40, 2, 2, 80), "none");
  assert.equal(classifyScroll(true, true, 40, 2, 2, 80), "unfollow", "held at the true end, a nudge drops the tail — what #127 fixed");
  assert.equal(classifyScroll(true, true, 40, 2, 80, 80), "none", "the classic page holds through a nudge");
  assert.equal(classifyScroll(true, false, 120, 2, 2, 80), "heal", "displacement while pinned is healed");
  // #s524, the owner's #s542: "A scroll up I make keeps following only at the end".
  assert.equal(classifyScroll(true, true, 40, 2, 80, 80, true), "unfollow", "a move up the reader makes inside the hold slack drops the pin");
  assert.equal(classifyScroll(true, true, 1, 2, 80, 80, true), "none", "…except at the true end");
  assert.equal(classifyScroll(true, true, 40, 2, 80, 80, false), "none", "any other move of theirs keeps it within the hold slack");
  assert.equal(classifyScroll(true, false, 40, 2, 80, 80, true), "none", "and a move up with no input behind it is displacement, healed past `heal` alone");
  assert.equal(classifyScroll(false, false, 900, 2, 2, 80), "none", "…and means nothing when unpinned");
  const vp = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(vp, /from "\.\/shared\/virtual-window\.js";/, "the app shell drives the module");
  // Step 4: the engine itself is shared, and this shell is its consumer — the sums, the window,
  // the anchor, the observers, the follow state, the thumb and the converge run from one place.
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(engine, /this\.prefix = prefixSums\(this\.count, index => this\.heightOf\(index\)\);/);
  // …held by what the engine does (the reviews of 00f405f6 and 044a4cdb, #s524): a reader's scroll read
  // against where the engine last put the offset, kept across the input that made it forget its writes.
  {
    const following = (top, gap, fields) => Object.assign(Object.create(VirtualWindow.prototype), {
      laidOut: () => true, frame: { scrollTop: () => top.at }, gapToBottom: () => gap.at,
      slacks: { acquire: 2, hold: 80, heal: 80 }, following: true, position: null, dragging: false,
      unheard: null, latestHeard: false, userIntentMs: 600, lastInputStamp: 0, pendingScroll: true,
      trace: () => {}, followChanged: () => {}, scheduleRemember: () => {}, afterScroll: () => {}, convergeBottom: () => {},
      // The window covers the reader: these cases are the follow decision, and the scroll event's own
      // mount of a window the reader scrolled past (#s626) is held by its own cases.
      viewportMounted: () => true,
    }, fields);
    const now = performance.now();
    // A tail write no scroll event reported (1400; the last event read 1000), then one Arrow Up 40px.
    {
      const top = { at: 1400 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1400, recentWrites: [{ top: 1400, at: now - 500 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      assert.equal(vw.topBelief(), 1400, "the input keeps the unreported write as the engine's belief (#s524)");
      top.at = 1360; gap.at = 40;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, false, "…so one Arrow Up from that end reads as a move up and lets go (#s524)");
    }
    // Two tail writes within ECHO_MS, neither reported, then a touch: the browser's echo of the earlier
    // one is not a move up; the later write's own event keeps following; a move up from it lets go.
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1400, at: now - 10 }, { top: 1430, at: now - 5 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      vw.markIntent(performance.now());
      assert.equal(vw.topBelief(), 1430, "the belief is the latest write (#s524)");
      top.at = 1400; gap.at = 30;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, true, "…and the echo of the earlier one, which input made the engine forget, keeps following (#s568), through a second input");
      top.at = 1430; gap.at = 0;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, true, "…and so does the later write's own event");
      top.at = 1400; gap.at = 30;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, false, "…and a move up from it lets go, even onto the earlier write: once an event that is no echo came, none is coming (the review of bf2a7642)");
    }
    // An echo moves no belief: the later write's event, merged with the reader's wheel up and reporting
    // 15px under it, is read against the later write and lets go (the review of 69b59992).
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1400, at: now - 10 }, { top: 1430, at: now - 5 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      top.at = 1400; gap.at = 30;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.topBelief(), 1430, "an echo after the input leaves the belief at the latest write (#s524)");
      top.at = 1415; gap.at = 15;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, false, "…so a move up merged into the later write's event lets go");
    }
    // And an echo is classified as nothing: one beyond the hold does not let go of the end.
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1300, at: now - 10 }, { top: 1430, at: now - 5 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      top.at = 1300; gap.at = 130;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, true, "an echo 130px from the end, past the hold, keeps following (#s524)");
      top.at = 1430; gap.at = 0;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, true, "…and the later write's event after it too");
    }
    // Only an earlier write's offset is an echo: one Arrow Up from the latest write, landing between
    // the two, is the reader's (the review of b6ab925b).
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1370, at: now - 10 }, { top: 1430, at: now - 5 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      top.at = 1390; gap.at = 40;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, false, "a move up that lands on no earlier write lets go, an echo still possible (#s524)");
    }
    // And only within ECHO_MS of the latest write: older writes echo nothing, so a move up to one of
    // them is the reader's.
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1400, at: now - 210 }, { top: 1430, at: now - 200 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      top.at = 1400; gap.at = 30;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, false, "past ECHO_MS a move up to an earlier write's offset lets go (#s524)");
    }
    // …and an event stamped after the echo's time is no echo either, though the input came in time.
    {
      const top = { at: 1430 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1430, recentWrites: [{ top: 1400, at: now - 10 }, { top: 1430, at: now - 5 }], topSeen: 1000 });
      vw.markIntent(performance.now());
      top.at = 1400; gap.at = 30;
      vw.onScroll({ timeStamp: performance.now() + 200 });
      assert.equal(vw.following, false, "an event stamped past ECHO_MS of the latest write is the reader's (#s524)");
    }
    // #s1081: a command the page stamps (`intent`) that writes nothing keeps the write no event has
    // reported, so that event is the engine's own. An app shell opened following at a link placed the
    // tail (3890) and landed the link in the same task, already there; the tail's event, read as the
    // reader's at the true end, took back the pin the link had dropped. Each order on the engine itself,
    // for both pages.
    {
      const pos = { source: "anchor", key: "u9", index: 9, top: 83, commanded: true };
      const command = (top, gap, fields) => following(top, gap, Object.assign({
        count: 12, pendingTail: false, record: () => {}, endTop: () => 3890,
        transact(cause, options) { options.after({}); return true; },
      }, fields));
      const tail = () => ({ wrote: 3890, recentWrites: [{ top: 3890, at: performance.now() - 5 }], topSeen: 0 });
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, tail());
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.equal(vw.following, false, "setup: the link's jump drops the pin (#s1075)");
        assert.equal(vw.wrote, 3890, "a stamped command that wrote nothing keeps the tail write no event reported (#s1081)");
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.following, false, "…so that write's event at the true end is the engine's own and takes no pin (#s1081)");
      }
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, tail());
        vw.command("jump", pos, { intent: true, pin: "drop" });
        vw.markIntent(performance.now());
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.following, true, "the reader's input after it makes the next event theirs, at the true end taking the pin (#s1081)");
      }
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, Object.assign(tail(), { latestHeard: true }));
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.equal(vw.wrote, null, "a write whose event was heard is forgotten as before: no event is coming (#s1081)");
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.following, true, "…and a scroll event inside the stamp's window is the reader's, as before (#s1081)");
      }
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, Object.assign(tail(), {
          transact(cause, options) { top.at = 3700; gap.at = 190; this.wrote = 3700; this.recentWrites = [{ top: 3700, at: performance.now() }]; this.latestHeard = false; options.after({}); return true; },
        }));
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.deepEqual([vw.wrote, vw.recentWrites.map(write => write.top)], [3700, [3700]], "a command that wrote keeps only its own write: the stamp forgot the tail's (#s1081)");
      }
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, Object.assign(tail(), {
          transact(cause, options) { top.at = 3850; gap.at = 40; options.after({}); return true; },
        }));
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.equal(vw.wrote, null, "an offset no longer at the tail write keeps nothing (#s1081)");
      }
      {
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, tail());
        vw.command("jump", pos, { pin: "drop" });
        assert.equal(vw.wrote, 3890, "a command with no stamp forgets nothing, as before (#s1081)");
      }
      {
        // A smooth reveal arrives at the end after an instant write no event reported: the arrival's
        // event reported the offset, so a stamped command there keeps nothing.
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, { wrote: { from: 3700, to: 3890, last: 3800 }, recentWrites: [], latestHeard: false, topSeen: 3800, following: false });
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.wrote, 3890, "setup: the smooth write arrived (#s1081)");
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.equal(vw.wrote, null, "a smooth write whose arrival was heard is forgotten: no event is coming (#s1081)");
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.following, true, "…and a scroll event inside the stamp's window is the reader's (#s1081)");
      }
      {
        // The box came back from hidden and the command's transaction is the first since: it forgets
        // the writes (`transact`, the hide's move is over) and clears the flag before `after` runs.
        const top = { at: 3890 }, gap = { at: 0 };
        const vw = command(top, gap, Object.assign(tail(), {
          wasHidden: true,
          transact(cause, options) { this.forgetWrites(); this.unheard = null; this.wasHidden = false; options.after({}); return true; },
        }));
        vw.command("jump", pos, { intent: true, pin: "drop" });
        assert.equal(vw.wrote, null, "a stamped command whose transaction is the box's return keeps no write from before the hide (#s1081)");
        vw.onScroll({ timeStamp: performance.now() });
        assert.equal(vw.following, true, "…and a scroll event inside the stamp's window is the reader's (#s1081)");
      }
    }
    // A column that widens near the end makes the page shorter, and the browser pulls the offset onto the
    // new end. Heard in the frame of the reader's own wheel, that is no scroll of theirs to the end
    // (#s1387); on a page as wide as where they were read, it is.
    for (const [width, follows] of [[600, true], [900, false]]) {
      const top = { at: 960 }, gap = { at: 40 };
      const vw = following(top, gap, { following: false, wrote: null, recentWrites: [], topSeen: 960, position: { source: "anchor", at: 960, width: 600, seen: now }, mount: { getBoundingClientRect: () => ({ width }) }, releaseHold: () => {} });
      vw.markIntent(performance.now());
      top.at = follows ? 1000 : 700; gap.at = 0;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, follows, follows ? "a reader's own scroll to the end follows, as before" : "…and the end a wider column pulled them onto is not their asking for it (#s1387)");
      assert.equal(!!vw.leftOnEnd, !follows, "…and what they were refused there is kept for their next push (#s1387)");
      if (follows) continue;
      vw.position = { source: "anchor", at: 700, width, seen: now };
      vw.markIntent(performance.now());
      top.at = 300; gap.at = 400;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.leftOnEnd, false, "…until a move of their own: a push at an end they come to later is what it was (#s1387)");
    }
    // Pulled anywhere else, they were refused nothing: no push down is to take them to an end they aren't on.
    {
      const top = { at: 960 }, gap = { at: 1040 };
      const vw = following(top, gap, { following: false, wrote: null, recentWrites: [], topSeen: 960, position: { source: "anchor", at: 960, width: 600, seen: now }, mount: { getBoundingClientRect: () => ({ width: 900 }) }, releaseHold: () => {} });
      vw.markIntent(performance.now());
      top.at = 700; gap.at = 900;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(!!vw.leftOnEnd, false, "a wider column that leaves them short of the end keeps nothing for a push (#s1387)");
    }
    // Nor is it while the page settles after that pull, on a page as wide as they were read on by then and still
    // within the window of the input before it: only a move of theirs that comes after the pull asks for the end.
    for (const [say, pulled, held, follows, moves] of [
      ["the window of an input from before the pull", 1, false, false, true], ["an input that came after it", -1, false, true, true], ["a finger on the page", 1, true, true, true],
      ["the window of a Tab from before the pull", 1, false, false, false], ["a Tab that came after it", -1, false, true, false],
    ]) {
      const top = { at: 960 }, gap = { at: 40 };
      const vw = following(top, gap, { following: false, wrote: null, recentWrites: [], topSeen: 960, position: { source: "anchor", at: 960, width: 600, seen: now }, mount: { getBoundingClientRect: () => ({ width: 600 }) }, releaseHold: () => {} });
      vw.lastMoveInput = vw.lastMovedInput = -1e9;
      vw.markIntent(performance.now(), moves);
      vw.pulledAt = vw.lastUserInput + pulled; vw.dragging = held;
      top.at = 1000; gap.at = 0;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, follows, `the end reached in ${say} ${follows ? "is their asking for it" : "is not their asking for it"} (#s1387)`);
    }
    // The pull may leave a pixel below them. What moves the page down that alone doesn't ask for the end: their
    // push does (`takeEnd`, below), a scroll to it from further up, or the scrollbar's thumb.
    for (const [say, from, to, fields, follows] of [
      ["the last pixel", 999, 1000, {}, false], ["a pixel up from it", 1000, 999, {}, false], ["the way there from 40px above", 960, 1000, {}, true],
      ["the last pixel under a held thumb", 999, 1000, { dragging: true }, true], ["the last pixel with no pull before it", 999, 1000, { leftOnEnd: false }, true],
    ]) {
      const top = { at: from }, gap = { at: 1000 - from };
      const vw = following(top, gap, { following: false, leftOnEnd: true, wrote: null, recentWrites: [], topSeen: from, position: { source: "anchor", at: from, width: 600, seen: now }, mount: { getBoundingClientRect: () => ({ width: 600 }) }, releaseHold: () => {}, ...fields });
      vw.markIntent(performance.now());
      top.at = to; gap.at = 1000 - to;
      vw.onScroll({ timeStamp: performance.now() });
      assert.equal(vw.following, follows, `left on the end, ${say} ${follows ? "is their asking for it" : "is not their asking for it"} (#s1387)`);
      if (!follows) assert.equal(vw.leftOnEnd, true, `…and after ${say} a push down there still is`);
    }
    // Left on the end by such a pull, a push down moves nothing, so no scroll event says it: the input does.
    {
      const wheel = (deltaY, more = {}) => ({ type: "wheel", deltaY, ...more }), key = (name, more = {}) => ({ type: "keydown", key: name, ...more });
      const finger = (y, n = 1, x = 200, more = {}) => ({ type: "touchmove", touches: Array.from({ length: n }, () => ({ clientX: x, clientY: y })), ...more });
      const standing = (fields = {}, short = 0) => {
        const vw = following({ at: 1000 - short }, { at: short }, { following: false, leftOnEnd: true, push: { from: { x: 200, y: 400 }, over: false }, dragging: false, pinching: false, glides: true, glidesFrom: () => true, mount: {}, ...fields });
        vw.told = 0; vw.furthestTop = () => 1000; vw.laidOut = () => true; vw.followChanged = () => vw.told++; vw.scheduleRemember = () => {};
        return vw;
      };
      const pushed = (events, fields, short) => {
        const vw = standing(fields, short);
        for (const event of [].concat(events)) vw.takeEnd(event);
        assert.equal(vw.told, vw.following && !(fields && fields.following) ? 1 : 0, "the page is told once, and only of a change");
        return vw.following;
      };
      const after = (ms, events) => events.map((event, i) => ({ ...event, timeStamp: ms + i * 16 }));
      for (const [say, events] of [["a wheel down", wheel(60)], ["a wheel down that leans", wheel(60, { deltaX: -40 })], ["a slow notch of a wheel", wheel(4)], ["a wheel of a pixel at a time", after(0, Array(4).fill(wheel(1)))],
        ["a wheel that leans at first", after(0, [wheel(3, { deltaX: 4 }), wheel(40)])], ["a finger that leans at first", [finger(394, 1, 209), finger(340, 1, 209)]],
        ["a finger pushing up the glass", finger(380)], ["one that leans", finger(340, 1, 240)], ["Arrow Down", key("ArrowDown")], ["Page Down", key("PageDown")], ["End", key("End")], ["Space", key(" ")]])
        assert.equal(pushed(events), true, `${say} on the end the pull left them on asks for it (#s1387)`);
      for (const [say, events] of [["a wheel up", wheel(-60)], ["a wheel that zooms", wheel(60, { ctrlKey: true })], ["a wheel sideways with a pixel down in each event", after(0, Array(8).fill(wheel(1, { deltaX: 40 })))], ["one the other way", wheel(12, { deltaX: -90 })],
        ["one that begins with a pixel down", after(0, [wheel(1), wheel(1, { deltaX: 8 }), wheel(2, { deltaX: 40 })])], ["one that ends with some down", after(0, [wheel(1, { deltaX: 40 }), wheel(60)])], ["a wheel's tremble", wheel(1)],
        ["a finger sideways that goes a little up the glass", finger(386, 1, 88)], ["one that goes up the glass later", [finger(390, 1, 140), finger(200, 1, 140)]],
        ["Arrow Up", key("ArrowUp")], ["Shift and Space", key(" ", { shiftKey: true })], ["another key", key("j")],
        ["Space on a button", key(" ", { target: { closest: () => ({}) } })], ["a finger's tremble", finger(395)], ["a finger pulling down", finger(450)], ["two fingers", finger(300, 2)], ["a press", { type: "pointerdown" }]])
        assert.equal(pushed(events), false, `…and ${say} does not`);
      assert.equal(pushed(wheel(60), { leftOnEnd: false }), false, "with no widening before it a push at the end is what it was: nothing");
      assert.equal(pushed(wheel(60), {}, 40), false, "…nor does one from 40px above the end take it: its own scroll event says where it went");
      assert.equal(pushed(wheel(60), { glidesFrom: () => false }), false, "…nor one over what the page says it doesn't scroll");
      assert.equal(pushed(wheel(60), { dragging: true }), false, "…nor one under a held thumb");
      assert.equal(pushed([...after(0, [wheel(1, { deltaX: 40 })]), ...after(700, [wheel(60)])]), true, "…and a wheel after a pause is a gesture of its own");
      // A box inside the rows that scrolls takes its own push, though the page's test of the target says yes to
      // everything in its transcript, and keeps the gesture it took past its own end, as the browser has it.
      const savedStyle = globalThis.getComputedStyle;
      try {
        globalThis.getComputedStyle = box => ({ overflowY: box.overflowY });
        const box = (room, more = {}) => ({ contains: () => false, parentElement: null, scrollHeight: 900, clientHeight: 400, scrollTop: 500 - room, overflowY: "auto", ...more });
        const over = target => ({ target });
        const raw = box(200), text = box(0, { scrollHeight: 20, clientHeight: 20, scrollTop: 0, overflowY: "visible", parentElement: raw });
        assert.equal(pushed(wheel(60, over(raw))), false, "a wheel down in a turn's raw text scrolls that (#s1387)");
        assert.equal(pushed(wheel(60, over(text))), false, "…also over a line of it");
        assert.equal(pushed(finger(340, 1, 200, over(raw))), false, "…and a finger in it");
        assert.equal(pushed(key("ArrowDown", over(raw))), false, "…and a key with the focus in it");
        for (const [say, target] of [["at its end", box(0)], ["that only scrolls sideways", box(0, { scrollHeight: 400, scrollTop: 0 })], ["that hides what is below", box(200, { overflowY: "hidden" })], ["that holds the rows", box(200, { contains: () => true })]])
          assert.equal(pushed(wheel(60, over(target))), true, `…and one over a box ${say} is the page's`);
        const vw = standing(), low = box(200);
        for (const event of after(0, [wheel(120, over(low))])) vw.takeEnd(event);
        low.scrollTop = 500;
        for (const event of after(100, Array(6).fill(wheel(120, over(low))))) vw.takeEnd(event);
        assert.equal(vw.following, false, "…a flick through a box to its end stays the box's");
        for (const event of after(900, [wheel(120, over(low))])) vw.takeEnd(event);
        assert.equal(vw.following, true, "…and the next one there is the page's");
        const touched = standing(), deep = box(200);
        touched.takeEnd(finger(380, 1, 200, over(deep))); deep.scrollTop = 500; touched.takeEnd(finger(100, 1, 200, over(deep)));
        assert.equal(touched.following, false, "…a finger's the same, until it lifts");
        // A push may lean for its first pixels, which say nothing yet, and bring the box to its end meanwhile: it is
        // the box's all the same (#s1433). At its end from the first event on, the box gives the push to the page.
        const leaning = (room, events, moves) => {
          const vw = standing(), turn = box(room);
          events.forEach((event, i) => { vw.takeEnd({ ...event, target: turn }); turn.scrollTop = Math.max(0, Math.min(500, turn.scrollTop + moves[i])); });
          return vw.following;
        };
        const said = [];
        for (const [say, room, events, moves, follows] of [
          ["a wheel that leans for 9px with 6 left in the box", 6, after(0, [wheel(5, { deltaX: 6 }), wheel(3, { deltaX: 3 }), wheel(40), wheel(40)]), [5, 3, 40, 40], false],
          ["a wheel 10px up in a box at its end, then down", 0, after(0, [wheel(-10), wheel(10), wheel(40), wheel(40)]), [-10, 10, 40, 40], false],
          ["a finger that leans for 25px with 20 left in the box", 20, [finger(376, 1, 225), finger(340, 1, 225), finger(200, 1, 225)], [24, 36, 140], false],
          ["a wheel that leans in a box at its end", 0, after(0, [wheel(5, { deltaX: 6 }), wheel(3, { deltaX: 3 }), wheel(40)]), [5, 3, 40], true],
          ["a finger that leans in a box at its end", 0, [finger(376, 1, 225), finger(340, 1, 225)], [24, 36], true],
          ["a wheel straight down in a box at its end", 0, after(0, [wheel(60)]), [60], true],
          ["a wheel after a pause, the lean of the one before having ended the box", 6, [...after(0, [wheel(5, { deltaX: 6 }), wheel(3, { deltaX: 3 })]), ...after(700, [wheel(40)])], [5, 3, 40], true],
        ]) if (leaning(room, events, moves) !== follows) said.push(`${say} ${follows ? "does not start following" : "starts following"}`);
        assert.deepEqual(said, [], "whose a push is, is asked from its first event on (#s1433)");
        // A key is asked press by press: the next one at the box's end is the page's, held down or not.
        const pressed = standing(), foot = box(6);
        pressed.takeEnd(key("ArrowDown", { target: foot })); foot.scrollTop = 500;
        assert.equal(pressed.following, false, "a key in a box with 6px left scrolls that");
        pressed.takeEnd(key("ArrowDown", { target: foot, repeat: true }));
        assert.equal(pressed.following, true, "…and the next one there is the page's (#s1387)");
      } finally { globalThis.getComputedStyle = savedStyle; }
      // A finger already up the glass when the column widens starts anew from there.
      {
        const vw = standing({ leftOnEnd: false, push: { from: { x: 200, y: 400 }, over: false }, finger: { x: 200, y: 360 } });
        vw.leaveOnEnd(); vw.takeEnd(finger(359));
        assert.equal(vw.following, false, "how a finger got to the end before the widening is no push at it (#s1387)");
        vw.leaveOnEnd(); vw.takeEnd(finger(345));
        assert.equal(vw.following, true, "…and further up the glass is");
      }
      const heard = engine.slice(engine.indexOf("const noteIntent = event => {"), engine.indexOf("frame.on(type, noteIntent"));
      assert.match(heard, /this\.markIntent\(event\.timeStamp, inputMovesView\(event\), stepGoesOn\);[\s\S]*\n      if \(!stepGoesOn\) this\.takeEnd\(event\);\n/, "the engine asks this of every input it hears but a wheel a smooth step goes on through (#s1387, #s1411)");
    }
    // A touch pulls the view past the live end, a turn of 40px lands under the finger (its placement
    // waits for the touch), and the rubber band springs back to the old end, now 40px above the new
    // one: moves up, but not the reader's, so the view keeps following as main's hold did (the
    // #s524 walk on an iPhone; 98dd9583 let go here).
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1045, -45);
      at(1035, 5); at(1020, 20); at(1000, 40);
      assert.equal(vw.following, true, "a spring-back to the old end after a turn landed under the finger keeps following (#s524)");
      at(990, 50);
      assert.equal(vw.following, false, "…and a move on up, above the old end, is the reader's and lets go");
    }
    // Without a turn the spring-back ends at the end itself, and a later nudge up from there lets go:
    // the old end is behind it once the view goes above it.
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1030, -30); at(1010, -10); at(1000, 0);
      assert.equal(vw.following, true, "a bounce at the end keeps following");
      at(955, 45);
      assert.equal(vw.following, false, "…and a nudge up from it afterwards lets go (#s524)");
    }
    // The old end lasts for its gesture and no longer (the reviews of b5328437 and e34ab1ab): once the
    // reader has come to rest (`rest`, which the app shell runs when a touch glide is still), a move up
    // is theirs again. A turn of 200 lands under the finger, the band springs back past the hold (and
    // keeps following, #s631), the view comes to rest, the reader scrolls down to the new end (follows),
    // then nudges up 30.
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      const still = () => { vw.lastUserInput = -Infinity; vw.rest(); };
      at(1020, -20); at(1045, -45);
      at(1030, 170); at(1010, 190); at(1000, 200);
      assert.equal(vw.following, true, "a spring-back to the old end past the hold keeps following (#s631)");
      still();
      assert.equal(vw.springEnd, null, "at rest, the stretch past the end is over");
      at(1100, 100); at(1180, 20); at(1200, 0);
      assert.equal(vw.following, true, "back down at the raised end, the view follows again");
      at(1170, 30);
      assert.equal(vw.following, false, "…and a nudge up from it lets go: the old end ended with its gesture (#s524)");
    }
    // …and after a small turn, a spring-back that kept following, the view at rest, then a drag down to
    // the new end and up 25: the reader's, as at any end.
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1045, -45);
      at(1030, 10); at(1010, 30); at(1000, 40);
      assert.equal(vw.following, true, "the spring-back to the old end keeps following");
      vw.lastUserInput = -Infinity; vw.rest();
      at(1020, 20); at(1040, 0); at(1015, 25);
      assert.equal(vw.following, false, "…and once the gesture is over, a move up 25 lets go (#s524)");
    }
    // A finger that pulls on after the turn landed is the same stretch: the view is inside the raised
    // content now, but the band still springs back to the end it knew, and keeps following.
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1045, -45);
      at(1050, 10);
      at(1035, 25); at(1020, 40); at(1005, 55); at(1000, 60);
      assert.equal(vw.following, true, "a pull that goes on after a turn landed under the finger still springs back as the band (#s524)");
    }
    // #s631, the #s524 iPhone walk: a turn far beyond the hold (1,775px) lands while the band holds the
    // view past the end, its placement waiting for the touch. The band then moves back toward the end it
    // knew and settles a few pixels short of it, the new end far below: no move of the reader's, so the view
    // keeps following, and the tail lands once the touch is over. Both builds let go here (gaps 1,212
    // to 2,043 on the walk).
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1069, -69); at(1053, -53); at(1023, -23);
      at(1023, 1752); at(1019, 1756); at(1020, 1755); at(1026, 1749);
      assert.equal(vw.following, true, "a spring-back after a turn far beyond the hold landed under the finger keeps following (#s631)");
      // The finger pulls on after the turn landed, the view now inside the raised content: still the band.
      at(1040, 1735); at(1060, 1715);
      assert.equal(vw.following, true, "…and so does a pull that goes on toward the new end");
      at(995, 1780);
      assert.equal(vw.following, false, "…and a move above the end the band knew is the reader leaving");
    }
    // The same, met unheard by a transaction (the turn under the finger renders before the band's event).
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1045, -45); at(1035, -35);
      top.at = 1030; gap.at = 2040;
      vw.confirmFollow(1030);
      assert.equal(vw.following, true, "a transaction that meets the spring-back unheard keeps following whatever the gap (#s631)");
    }
    // A finger past the end when a turn far beyond the hold lands, which then reads down into the turn,
    // past the furthest the band reached by more than the hold: reading, as a reader who never pulled
    // past the end would be. It lets go, and the drag back up to reread stays the reader's (the review
    // of 80ce7dcc: without the bound, both read as the band and the tail took the reader to the end).
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1069, -69);
      at(1100, 1675);
      assert.equal(vw.following, true, "a pull that goes on within the hold beyond the band's reach is still the band (#s631)");
      at(1400, 1375);
      assert.equal(vw.following, false, "…and reading on down into the turn that landed lets go (#s631)");
      assert.equal(vw.springEnd, null, "…which ends the stretch past the end");
      at(1300, 1475);
      assert.equal(vw.following, false, "…and the drag back up to reread stays the reader's");
    }
    assert.match(engine, /if \(\(event\.type === "touchstart" && event\.touches && event\.touches\.length === 1\) \|\| event\.type === "keydown" \|\| \(event\.type === "wheel" && event\.deltaY < 0\)\) this\.springEnd = this\.springPeak = null;\n\s*this\.pinching = pinchAfter\(this\.pinching, event\);\n\s*this\.markIntent\(event\.timeStamp, inputMovesView\(event\), stepGoesOn\);/, "a first finger down, a key or a wheel up starts a new gesture, ending a stretch past the end (#s524), and every input says whether the gesture is a pinch (#s989)");
    // A transaction that meets the spring-back before its event (the turn under the finger rendering
    // as the band settles) reads it as the scroll handler does: no move of the reader's.
    {
      const top = { at: 1000 }, gap = { at: 0 };
      const vw = following(top, gap, { wrote: 1000, recentWrites: [{ top: 1000, at: now - 3000 }], topSeen: 1000 });
      const at = (t, g) => { top.at = t; gap.at = g; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
      at(1020, -20); at(1045, -45); at(1035, 5);
      top.at = 1020; gap.at = 20;
      vw.confirmFollow(1020);
      assert.equal(vw.following, true, "a transaction that meets the spring-back unheard keeps following (#s524)");
      top.at = 990; gap.at = 50;
      vw.confirmFollow(990);
      assert.equal(vw.following, false, "…and one that meets a move above the old end lets go");
    }
  }
  assert.match(engine, /this\.wrote = \{ from, to, last: from, over: left \};\n\s*this\.recentWrites = \[\];\n\s*this\.echoAfterInput = null;/, "a smooth write ends the echo kept after the reader's input (#s524)");
  assert.match(engine, /this\.latestHeard = false;\n(?:\s*\/\/.*\n)*\s*this\.echoAfterInput = null;/, "…and so does an instant one: it starts the writes `echoOf` knows again");
  assert.match(engine, /if \(this\.echoesAfterInput\(top, event && event\.timeStamp \? event\.timeStamp : performance\.now\(\)\)\) \{\n\s*this\.trace\("scroll:echo", \{ top: Math\.round\(top\), afterInput: true \}\);\n\s*return;\n\s*\}\n(?:\s*\/\/.*\n)*\s*if \(this\.clampEcho\(top, event && event\.timeStamp \? event\.timeStamp : performance\.now\(\)\)\) \{\n\s*this\.trace\("scroll:echo", \{ top: Math\.round\(top\), clamp: true \}\);\n\s*return;\n\s*\}\n\s*this\.echoAfterInput = null;\n\s*this\.topSeen = top;/, "an echo after the reader's input is skipped as `echoOf`'s is, and so is the offset from before a clamp the engine took as its own (#s1013); any other event ends it (#s524)");
  assert.match(engine, /const up = before != null && top < before - 0\.5 && !spring && !this\.pinching;\n(?:\s*\/\/.*\n)*\s*const reach = this\.following \|\| !this\.frame\.maxTop \? gap : this\.frame\.maxTop\(\) - top;\n(?:\s*\/\/.*\n)*\s*const ceiling = furthest != null && before != null \? Math\.max\(furthest, before\) : before;\n\s*const glided = !user && !this\.following && !this\.pinching && this\.gliding\(\) && before != null && seen != null && top > seen \+ 0\.5 && top >= ceiling - 0\.5;\n(?:\s*\/\/.*\n)*\s*const stays = this\.leftOnEnd && !this\.dragging && before != null && Math\.max\(reach, reach \+ top - before\) <= this\.slacks\.acquire;\n\s*const relaid = !this\.following && \(stays \|\| \(!!this\.position && this\.relaidSince\(this\.position\)\) \|\| \(!this\.dragging && Math\.max\(this\.lastMoveInput, this\.lastMovedInput\) <= this\.pulledAt\)\);\n\s*const verdict = this\.following && spring \? "none" : !this\.following && \(this\.pinching \|\| relaid\) \? "none" : classifyScroll\(this\.following, user \|\| glided, reach, this\.slacks\.acquire, this\.slacks\.hold, this\.slacks\.heal, up\);/, "a move up the reader makes is told apart from the rest, the rubber band's spring-back included (#s524), a follower keeps following through a spring-back whatever the gap (#s631), a reader not following acquires only the furthest end, never by a pinch (#s989) nor on a page laid out again since `P` was read, nor after its pull onto the end before an input of theirs, nor by the last pixel there (#s1387), and by their own glide's move down there (#s1089)");
  assert.equal((engine.match(/this\.echoAfterInput = null;\n\s*this\.springEnd = this\.springPeak = null;/g) || []).length, 2, "a write of the engine's, smooth or instant, ends a spring-back's old end (#s524)");

  assert.match(vp, /slacks: \{ acquire: ACQUIRE_SLACK, hold: HOLD_SLACK, heal: HOLD_SLACK \},/, "both pages now acquire at the true end and hold through a nudge (#127)");
  assert.doesNotMatch(vp, /new ResizeObserver|addEventListener\("scroll"/, "the observers and the scroll listener are the engine's now");
  const module = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  // The RULES half of the module is numbers in, numbers out: no layout read can hide among
  // them, which is what lets these tests run in node at all. (`scrollTop` names a parameter.)
  // The engine below the marker drives the DOM by definition; that this import worked at all is
  // the guard that it touches nothing at module TOP level, where node has no document.
  const rules = module.slice(0, module.indexOf("/* ── the engine"));
  assert.ok(rules.length > 2000 && module.includes("/* ── the engine"), "the file keeps its two halves");
  assert.doesNotMatch(rules, /document\.|ResizeObserver|\.getBoundingClientRect\(|\.scrollTop|\.style\.|performance\.now\(|setTimeout\(|addEventListener/, "the rules are numbers in, numbers out");

  // #140 step 2: ONE measure. Turning an element into a height happens in exactly one function,
  // below the marker with the rest of the engine's DOM work, and BOTH pages call it — the app
  // shell's engine from `measureMounted`, the classic page from `measureWindow`. The classic
  // page's old basis was the offsetTop delta to the next sibling, which charges the gap between
  // two records to the upper one; #128 made `#stream` a flex column with `#stream > *
  // { margin-top: 0 }`, so the two bases agree there and one function keeps them agreeing.
  assert.match(module, /^function itemHeight\(element\) \{$/m, "the shared measure is a module-level function, not a method");
  assert.doesNotMatch(rules, /function itemHeight/, "itemHeight reads layout, so it sits below the engine marker");
  assert.match(module, /const height = itemHeight\(child\);/, "the engine measures through it");
  const classic = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(module, /const height = itemHeight\(child\);/, "the engine measures, for both pages");
  assert.doesNotMatch(classic, /shared\.itemHeight\(/, "…and the classic page no longer measures at all (#140 step 4)");
  // #156. A scroll event carries the time it was CREATED; the handler can run much later, because
  // a long task holds the queue. Measuring intent at handler time turned the reader's own scroll
  // into displacement and healed them back to the tail — 908ms of lag reading as 560ms since
  // input, where the event's clock says -348ms. Since #140 step 4 there is ONE classifier and it
  // reads the event, so neither page can drift off that clock.
  assert.match(module, /const at = event && event\.timeStamp \? event\.timeStamp : performance\.now\(\);/, "…and so does the engine");
  assert.match(module, /const user = this\.dragging \|\| at - this\.lastInputStamp < this\.userIntentMs;/, "…with a held thumb still answering for itself, since a drag fires no input event of its own");
  assert.doesNotMatch(classic, /\.offsetTop - /, "no page measures top-to-next-top any more (#140 step 2)");
  // Step 3: the estimate is a floor per unit type — and since #184 the floor is the SEED of a
  // running mean rather than the answer, because a constant floor is the guess furthest from the
  // truth and that distance is what displaces a reader when a run above them is measured (#180).
  assert.match(vp, /const ESTIMATES = \{ user: 44, assistant: 40, process: 34, pending: 84 \};/);
  // Both facts, not their adjacency: #232 put the `renderAll` test knob between them, and a
  // contract that pins where a line SITS breaks on an unrelated insertion while saying nothing
  // about what it was protecting.
  assert.match(vp, /floors: ESTIMATES,/, "the floors seed one running mean per unit type — kept by the engine since #196 stage 3");
  assert.match(vp, /defaultKind: "process",/, "…and a unit of an unknown type learns as a process");
  // The knob itself: off unless asked for, and read through the shared engine so both pages
  // answer the same rule.
  assert.match(vp, /renderAll: \(\) => mountEverythingRequested\(\),/, "the app shell can be asked to mount every record, so a parity audit is not limited to the window (#232)");
  assert.match(vp, /kindOf\(index\) \{ return this\.units\[index\]\?\.type; \}/, "the shell says what kind a unit is; the engine answers the estimate — the APPLIED one (#194)");
  // #132 step 4, reaching the classic page with #140 step 4: a width change RE-GUESSES the
  // remembered heights instead of keeping them (which is what left that page believing in a
  // bottom 693px from the real one after the monitor's rail opened) and instead of clearing them
  // (which drops every unseen record to the floor and shrinks the page under the reader). Both
  // pages scale, both floor at their own estimate, and this page seeds the width the ratio is
  // taken against — the engine's is zero until the first remeasure, and on this page the FIRST
  // width change is the one that matters.
  assert.match(classic, /window\.addEventListener\("resize", function \(\) \{ vw\.remeasure\(\{ widthOnly: true \}\); \}, \{ passive: true \}\);/, "the classic page re-measures on a resize, which changes nothing but the width and the height (#s513)");
  assert.match(classic, /if \(!recHeights\[i\]\) continue;\s*\n\s*recHeights\[i\] = Math\.max\(EST_H, recHeights\[i\] \* ratio\);\s*\n\s*\}\s*\n\s*this\.rebuildPrefix\(\);/, "…scaling what was MEASURED, floored; the learned mean is the engine's to re-guess (#196 stage 3)");
  assert.match(module, /if \(did === "scale"\) \{ this\.scaleHeights\(ratio\); this\.scaleGuesses\(ratio\); \} else if \(did === "clear"\) \{ this\.clearHeights\(\); this\.resetGuesses\(\); \}/, "…which the engine does by the same ratio, or forgets with the heights when there is no ratio");
  assert.match(classic, /vw\.lastWidth = vwin\.getBoundingClientRect\(\)\.width \|\| 0;/, "…against a width seeded from the mount");
  // Step 4: the classic page — the REFERENCE — is the engine's second consumer, not a second
  // copy of it. The ten pins that stood here until #140 step 4 named this page's own sums, its
  // own pads, its own anchor, its own owed correction and its own scroll classifier. None of
  // those rules was weakened; every one of them moved, and the pins above now hold each of them
  // ONCE, for both pages. What only this page can still say is pinned instead: that it extends
  // the engine, that it keeps none of the machinery, and the three parameters that carry its
  // genuine differences from the shell.
  const cls = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(cls, /var vw = new \(class extends shared\.VirtualWindow \{/, "the classic page IS the shared engine (#140 step 4)");
  assert.match(cls, /frame: shared\.documentFrame\(\),/, "…over the DOCUMENT scroller, where the shell has an element one");
  assert.match(cls, /mount: \{ top: topPad, window: vwin, bottom: botPad, content: document\.body \},/, "…watching the whole document for a displacement from around the run");
  assert.match(cls, /slacks: \{ acquire: PIN_SLACK, hold: BOTTOM_SLACK, heal: BOTTOM_SLACK \},/, "#103's hysteresis, with this page's own numbers");
  assert.match(cls, /clampIndex: false,/, "an offset past the last visible record reads as PAST THE END — what places its bottom pad under a filter");
  assert.match(cls, /skipAt: isHiddenRec,/, "a filter-hidden record is skipped, never given a zero height (`heightOf` would answer with the estimate)");
  assert.match(cls, /renderAll: function \(\) \{ return shared\.mountEverythingRequested\(\) \|\| \(!!filter && filterFull\); \},/, "a small filtered set is still rendered whole (#94), and `?mountall=1` forces the whole stream for the parity audit (#232)");
  assert.match(cls, /this\._prefix = shared\.prefixSums\(this\.count, this\.heightOf\.bind\(this\)\);/, "the sums stay LAZY here: a live apply pushes one record at a time");
  assert.match(cls, /function P\(\) \{ return vw\.prefix; \}/, "…and every reader of them goes through the engine");
  assert.doesNotMatch(cls, /addEventListener\("scroll"/, "the scroll listener is the engine's now — the same pin the app shell carries");
  assert.doesNotMatch(cls, /\.observe\(document\.body\)/, "…and so are both height observers");
  assert.doesNotMatch(cls, /shared\.classifyScroll\(|shared\.correction\(|shared\.firstVisible\(|shared\.padHeights\(/, "…and the rules they ask are asked from one place");
  console.log("#107 virtual window cases passed");
}

// #125: a task reads as the queue's own board shows it — a glyph, chips, the stamps on one
// line, and labelled sections — and both pages render the same anatomy.
{
  const done = {
    id: "125", subject: "Render tasks the way the board does", status: "Completed",
    owner: "claude-code/hong@aries-black", created: "2026-09-04T18:23:00Z",
    claimed: "2026-09-04T22:14:00Z", completed: "2026-09-04T22:53:00Z",
    description: "the prose", accept: ["one", "two"], outcome: "shipped", checks: 1,
    blockedBy: ["7"], log: [{ ts: "2026-09-04T22:49:00Z", by: "claude", msg: "found the seam" }],
  };
  assert.deepEqual([cardStatus("InProgress"), cardStatus("Completed"), cardStatus("pending"), cardStatus("")], ["in_progress", "completed", "pending", "pending"]);
  assert.deepEqual([taskGlyph("Pending"), taskGlyph("InProgress"), taskGlyph("Completed"), taskGlyph("cancelled"), taskGlyph("Completed", true)], ["○", "◐", "✓", "✗", "◌"]);
  assert.equal(taskStamp("2026-09-04T18:23:00Z"), "09-04 18:23", "the month-day and the clock, nothing else");
  assert.equal(taskStamp(""), "");
  assert.equal(taskDates(done), "created 09-04 18:23 · claimed 09-04 22:14 · completed 09-04 22:53");
  assert.equal(taskDates({ created: "2026-09-04T18:23:00Z", updated: "2026-09-05T09:00:00Z", status: "InProgress" }), "created 09-04 18:23 · updated 09-05 09:00", "still open: when it last moved");
  assert.deepEqual(taskChips(done).map(c => c.kind), ["status", "owner", "checks", "blocked"]);
  assert.equal(taskChips(done)[0].text, "completed");
  assert.equal(taskChips({ status: "Pending", deferred: true })[0].text, "deferred");
  // #s606: taskq's mark, one chip; another queue's task keeps the `#` taskq's own wording keeps.
  const lineage = task => taskChips({ status: "Pending", ...task }).filter(c => c.kind === "lineage").map(c => c.text);
  assert.deepEqual([lineage({ top_level: true }), lineage({ follows_up: "s10" }), lineage({ follows_up: "agentdev#s316" }), lineage({ top_level: true, follows_up: "q4" }), lineage({})], [["top level"], ["follows up #s10"], ["follows up agentdev#s316"], ["follows up #q4"], []]);
  assert.equal(taskRowMeta(done), "claude-code/hong@aries-black · blocked by #7 · 1 check");
  assert.equal(taskRowMeta({ id: "1", subject: "bare" }), "", "nothing to say leaves the row one line");
  assert.deepEqual(taskSections(done).map(s => s.label), ["description", "acceptance", "outcome", "worklog"]);
  assert.deepEqual(taskSections(done).at(-1).log, [{ ts: "09-04 22:49", by: "claude", msg: "found the seam" }]);
  const classes = { card: "c", head: "h", glyph: "g", id: "i", title: "t", chips: "cs", chip: "ch", dates: "d", gap: "gp", section: "s", label: "l", body: "b", item: "it", outcome: "o", log: "lg", logTime: "lt", logMsg: "lm", logBy: "lb" };
  const html = taskCardHtml(done, classes);
  assert.match(html, /<span class="g" data-state="completed">✓<\/span><span class="i">#125<\/span>/);
  assert.match(html, /<div class="d">created 09-04 18:23 · claimed 09-04 22:14 · completed 09-04 22:53<\/div>/);
  assert.match(html, /<div class="s o"><span class="l">outcome<\/span>/, "the outcome is a callout");
  assert.match(html, /<span class="lt">09-04 22:49<\/span><div class="lm">found the seam<span class="lb"> — claude<\/span>/);
  assert.match(taskCardHtml({ id: "1", subject: "<b>x</b>" }, classes), /&lt;b&gt;x&lt;\/b&gt;/, "a subject is escaped");
  const view125 = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(view125, /\$\{taskCardHtml\(\{ \.\.\.task, id: key, blockedBy: d\.blockedBy, blocks: d\.blocks \}, APP_TASK\)\}/, "the app shell's popover shows the card");
  assert.match(view125, /const meta = taskRowMeta\(\{ \.\.\.task, blockedBy: task\.blocked_by \|\| task\.blockedBy \|\| \[\] \}\);/, "…and its pane rows carry the board's second line");
  const js125 = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(js125, /det\.insertAdjacentHTML\("beforeend", shared\.taskCardHtml\(card\(t\), CLASSIC_TASK\)\);/, "…and so does the classic page's panel");
  assert.match(js125, /row\.appendChild\(el\("span", "task-glyph", shared\.taskGlyph\(t\.status, t\.deferred\)\)\);/);
  assert.match(js125, /var meta = shared\.taskRowMeta\(card\(t\)\);/);
  console.log("#125 task card cases passed");
}

// #188: a task with no recorded title says WHY it has no details, on BOTH pages, in one wording.
// The stub is the engine's own decision (`engine/tasks.rs`, TaskOp::Update): an update for a task
// this transcript never saw created materializes id + status and NOTHING else, because per-queue
// integer ids collide and a title fetched by id would be confidently wrong. Rendering that gap is
// not the same as saying it — the card showed an id, a status chip and nothing else, which is how
// it was reported.
{
  const classes = { card: "c", head: "h", glyph: "g", id: "i", title: "t", chips: "cs", chip: "ch", dates: "d", gap: "gp", section: "s", label: "l", body: "b", item: "it", outcome: "o", log: "lg", logTime: "lt", logMsg: "lm", logBy: "lb" };
  const stub = taskCardHtml({ id: "q119", status: "Completed" }, classes);
  assert.match(stub, /<div class="gp">Created outside this transcript/, "a titleless card explains itself");
  assert.equal(stub.includes(TASK_NO_DETAILS), true, "…in the shared wording, once");
  assert.equal(stub.match(/class="l"/g), null, "…and INVENTS NO SECTION: the labels name the queue's own fields");
  assert.match(stub, /<span class="i">#q119<\/span>/, "the id it does have is still the queue's, prefix and all");
  // The other direction, which is the half that rots silently: a task that HAS a title must not
  // acquire the note just because it carries no description.
  assert.equal(taskCardHtml({ id: "1", subject: "bare", status: "pending" }, classes).includes('class="gp"'), false, "a titled task with no description is terse, not unrecorded");
  assert.equal(taskCardHtml({ id: "1", subject: "   ", status: "pending" }, classes).includes('class="gp"'), true, "whitespace is not a title");
  // Both class maps must NAME the part — a missing key renders `class="undefined"` in silence.
  const view188 = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const js188 = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(view188, /dates: "sv-task-card-dates", gap: "sv-task-card-gap",/, "the app shell names the gap");
  assert.match(js188, /dates: "tcard-dates", gap: "tcard-gap",/, "…and so does the classic page");
  assert.match(productionCss, /\.sv-task-card-gap\{/, "…and each page styles it");
  const exportCss = readFileSync(new URL("../../claude-replay-html/src/html/export.css", import.meta.url), "utf8");
  assert.match(exportCss, /\.tcard-gap \{/);
  // The ROW's fallback title is the same wording on both pages. The app shell's read
  // `Task ${index + 1}` — the row's POSITION — beside a tail carrying the real id.
  assert.match(view188, /escapeText\(task\.subject \|\| task\.title \|\| TASK_NO_TITLE\)/, "the app shell row takes the shared phrase");
  assert.match(js188, /var subj = t\.subject \|\| shared\.TASK_NO_TITLE;/, "…and the classic row, which had the words first");
  assert.equal(TASK_NO_TITLE, "(no title recorded in this session)", "the wording is the classic page's, which shipped it");
  console.log("#188 unrecorded-task cases passed");
}

// #174: EVERY MOUNTED RECORD CARRIES ITS ID. The classic page has done this since `matBlock`
// (`e.id = b.id`), for prose turns as much as for tool folds; the app shell stamped
// `data-record-id` only on a `.renderer`, so a user turn, an assistant turn and a slash-command
// card were addressable by block index and by nothing else. That asymmetry is not cosmetic: a
// record the DOM cannot NAME is a record no audit can quantify over, and it is exactly how the
// rendering audit came to be measuring the app shell's tool renderings and none of its prose.
{
  const components174 = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  const stamped = [...components174.matchAll(/<div class="turn [^"]*"[^>]*?data-record-id="\$\{escapeText\(unit\.view\?\.id \|\| ""\)\}"/g)];
  assert.equal(stamped.length, 6, "the six prose turn wrappers — slash command, another session's message (#s79), a relayed message from the person (#s272), a message of pictures alone (#s617), user, assistant — each stamp the record id the classic page has always carried");
  assert.match(components174, /data-record-id="\$\{escapeText\(key\)\}"/, "…and a tool rendering still stamps its own, on the `.renderer` inside the turn");
  // The painter that means "a tool head" must stay scoped to one, or widening the attribute
  // silently widens what it paints.
  const view174 = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(view174, /querySelectorAll\("\.renderer\[data-record-id\]"\)/, "the filter-hit painter selects a RENDERER, not every record root");
  console.log("#174 record-id stamping cases passed");
}

// #89: the info pane's three subsections fold on their label, and the choice is the READER's —
// one key, kept across sessions and reloads.
{
  const view89 = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const state89 = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-state.js", import.meta.url), "utf8");
  const css89 = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(state89, /infoFolds: new Set\(json\("am-prod-info-folds", \[\]\)\),/, "one key, per viewer");
  assert.match(state89, /localStorage\.setItem\("am-prod-info-folds", JSON\.stringify\(\[\.\.\.uiState\.infoFolds\]\)\);/, "…persisted with the rest");
  assert.match(view89, /const folded = uiState\.infoFolds\.has\(key\);/, "a group knows whether it is folded");
  assert.match(view89, /data-info-fold="\$\{escapeText\(key\)\}" aria-expanded="\$\{!folded\}"/, "…its label is the control, and says so");
  assert.match(view89, /const body = folded \? "" : rows\.map/, "…and a folded group renders no rows at all");
  assert.match(view89, /uiState\.infoFolds\.has\(key\) \? uiState\.infoFolds\.delete\(key\) : uiState\.infoFolds\.add\(key\);/, "the click toggles it");
  assert.match(css89, /\.session-info-label\{display:flex;[^}]*cursor:pointer/, "the label reads as a control");
  console.log("#89 info fold cases passed");
}

// #96: the sidebar head wraps rather than clipping its controls, and the session list resizes
// from a handle on its own edge, with the width remembered and clamped.
{
  assert.match(productionCss, /\.side-head\{height:auto;min-height:72px;flex-wrap:wrap/, "the head wraps instead of clipping what does not fit");
  // #223, the owner: "the title classic clips with theme glyph … explicitly make the top area of
  // the left bar to be two lines." The brand takes the whole first line, so the controls are never
  // beside it. The controls take the whole second line and wrap within it, because at the 232px
  // minimum even they do not fit on one. (The shell switch that met the theme button there went
  // with the classic view, #s98.)
  assert.match(productionCss, /\.side-head>\.brand\{flex:0 0 100%/, "the brand takes the first line, so the head is two lines by construction (#223)");
  assert.match(productionCss, /\.side-head>\.head-actions\{flex:0 1 100%;flex-wrap:wrap;justify-content:flex-end\}/, "…the controls take the second and wrap within it");
  assert.match(productionCss, /@media\(min-width:761px\) and \(min-height:501px\),\(min-width:761px\) and \(pointer:fine\)\{\s*\.app\{--sidebar:var\(--sidebar-user,300px\)\}/, "the viewer's width reaches the grid only off a phone — above 760px and not a phone held sideways (#s33)");
  assert.match(productionCss, /\.app\.sidebar-off \.sidebar-resizer\{display:none\}/, "…and the rail has nothing to drag");
  assert.match(appSource, /const SIDEBAR_MIN = 232, SIDEBAR_MAX = 520, SIDEBAR_DEFAULT = 300;/, "the width is clamped at both ends");
  assert.match(appSource, /Math\.max\(SIDEBAR_MIN, Math\.min\(SIDEBAR_MAX, Math\.round\(Number\.isFinite\(asked\) \? asked : SIDEBAR_DEFAULT\)\)\)/, "…on every path that sets it, and a drag to x=0 clamps to the minimum rather than falling back to the default");
  assert.match(appSource, /localStorage\.setItem\(SIDEBAR_WIDTH_KEY, String\(readerWidth\)\)/, "…and remembered for the viewer");
  assert.match(appSource, /readerWidth = clampWidth\(localStorage\.getItem\(SIDEBAR_WIDTH_KEY\) \|\| SIDEBAR_DEFAULT\);/, "…and restored on load");
  assert.match(appSource, /try \{ sidebarResizer\.setPointerCapture\(event\.pointerId\); \} catch \(_\) \{\}/, "a refused pointer capture does not end the drag");
  console.log("#96 sidebar head and resize cases passed");
}

// #123: the turn bar names the turn the reader is inside and returns to it, the classic page's
// `#stickybar` rule in the app shell's chrome.
{
  assert.match(viewSource, /const on = !!unit && viewport\.scroller\.scrollTop > 8;/, "off only at the very top, where the turn names itself");
  assert.match(viewSource, /setText\(turnStickyText, `Turn \$\{unit\.turn\} — \$\{unit\.label \|\| ""\}`\.trimEnd\(\)\);/, "…and reads 'Turn N — label', the classic page's own words");
  assert.match(viewSource, /const index = currentUserUnitIndex\(atKey\);\s*\n\s*const unit = index >= 0 \? userUnits\(\)\[index\] : null;\s*\n\s*\/\/ Off at the very top/, "fed by the same current-turn rule the outline pane and the keys use (#199), with the engine's key when the transaction boundary gives one (#209)");
  assert.match(viewSource, /turnStickyBar\.onclick = \(\) => \{ if \(turnStickyAt != null\) \{ setTurnsFollow\(true\); jumpToRecord\(turnStickyAt, "turn"\); \} \};/, "a click returns to that turn's record, the Turns pane locked to the session again (#s207)");
  assert.match(viewSource, /updateStickyHeaders\(\); updateOutlineFocus\(\); updateTurnBar\(\);/, "…and it is refreshed on every scroll");
  assert.match(productionCss, /\.transcript\{scroll-padding-top:52px\}/, "the scroller declares the bar's height");
  assert.match(viewportSource, /get landing\(\) \{\s*\n\s*return parseFloat\(getComputedStyle\(this\.scroller\)\.scrollPaddingTop\) \|\| 18;/, "…so a jump lands below the bar, not behind it (the landing the spy line follows, #199)");
  assert.match(productionCss, /\.turn-stickybar\.on\{opacity:1;pointer-events:auto\}/, "the bar keeps its space when off, as the classic page's does");
  console.log("#123 turn bar cases passed");
}

// #119: a workflow call carries its fleet in flow — the classic page's roster (`.fleet` /
// `.fleet-row` / `.fleet-dot.on` / `a.fleet-name`) rendered WITH the record from the live meta,
// and rewritten in place when a meta arrives for a block already mounted.
{
  const componentsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  const viewModelSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  assert.match(viewModelSrc, /run: record\.run \? String\(record\.run\) : "",/, "the view carries the run a call launched — a RECORD field, as the classic page reads it (b.run), not a head field");
  assert.match(componentsSrc, /export function fleetHtml\(run, state\)/, "the roster is one function of the run and the live meta");
  assert.match(componentsSrc, /\(state\?\.meta\?\.runs \|\| \[\]\)\.find\(entry => String\(entry\.run\) === String\(run\)\)\?\.members \|\| \[\]/, "…whose members ride the meta, not the record");
  assert.match(componentsSrc, /<span class="fleet-dot\$\{member\.running \? " on" : ""\}" aria-hidden="true">\$\{member\.running \? "◍" : "◉"\}<\/span>/, "a running member pulses, a finished one sits");
  assert.match(componentsSrc, /<a class="fleet-name" href="\?session=\$\{encodeURIComponent\(member\.id\)\}" data-child-session="\$\{escapeText\(member\.id\)\}"/, "a member's name opens its session through the child action, and is a link on its own");
  assert.match(componentsSrc, /\$\{view\.run \? fleetHtml\(view\.run, state\) : ""\}<\/div><\/div>`;/, "the roster sits inside the renderer after the body, so a folded call still shows who it launched");
  assert.match(componentsSrc, /\$\{view\.run \? ` data-run="\$\{escapeText\(view\.run\)\}"` : ""\}/, "…and the record carries data-run for the refresh to find");
  assert.match(viewSource, /if \(metaArrived\) \{ renderHeader\(\); refreshFleets\(\); \}/, "a meta that arrives for a mounted block rewrites its roster");
  assert.match(viewSource, /const html = fleetHtml\(host\.dataset\.run, recordState\);/, "…from the same function");
  assert.match(productionCss, /\.fleet-dot\.on\{[^}]*animation:fleet-pulse/, "the running dot pulses");
  assert.match(productionCss, /@media\(prefers-reduced-motion:reduce\)\{\.fleet-dot\.on\{animation:none\}\}/, "…unless motion is reduced");
  console.log("#119 fleet roster cases passed");
}

// #132: the anchor IS the position. A spontaneous height change is measured inside the observer
// delivery, before the frame paints; the write-back is absolute, from the sums; a unit's height
// is the distance to the next unit's top, so the sums are exact.
{
  const src = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(src, /this\.observer = new ResizeObserver\(\(\) => this\.measureNow\(\)\);/, "the observer measures NOW, inside its delivery — no task in between");
  assert.doesNotMatch(src, /scheduleMeasure|pendingMeasure/, "…and the deferral is gone");
  assert.match(src, /this\.contentObserver\.observe\(mount\.window\);/, "the content observer watches the mounted window, not the pads it would loop on");
  // #372: less the top pad's debt — corrections absorbed during a touch glide shorten the pad, and the
  // model's origin moves up with them so every conversion stays exact.
  assert.match(src, /contentTop\(\) \{\s*\n\s*return this\.topPad\.getBoundingClientRect\(\)\.top - this\.frame\.viewportTop\(\) \+ this\.frame\.scrollTop\(\) - this\.padDebt;/, "where the content the sums describe BEGINS, in the scroller's coordinate");
  assert.match(src, /const top = pads\.top - this\.padDebt, bottom = pads\.bottom \+ this\.padHeld;[\s\S]{0,700}if \(!was \|\| was\.top !== top\) this\.topPad\.style\.height = `\$\{top\}px`;/, "#372: …and the top pad is shorter by the same debt (written where it changes, #s755)");
  assert.match(src, /this\.padDebt \+= shift;\n\s*if \(this\.reporting\) this\.holdHeight\(shift\);\n\s*this\.updatePads\(\);/, "#s1351: …and inside a size report, there alone, the bottom pad takes what the top one gives, so the content is as high as the browser just read it");
  {
    // #s1367: what the bottom pad lacks it doesn't hold. A row shrinks by 50 over a pad of 30, and one
    // grows by 20 in the same task: owed the whole 50, the pad stayed shut, and the page came out 20 short.
    const vw = Object.assign(Object.create(VirtualWindow.prototype), { prefix: [0, 100, 200, 230], lo: 1, hi: 2, count: 3, padDebt: 0, padHeld: -50, padsSet: null, topPad: { style: {} }, bottomPad: { style: {} } });
    vw.updatePads();
    assert.deepEqual([vw.padHeld, vw.bottomPad.style.height], [-30, "0px"], "the pad gives what it has, and no more is held against it");
    vw.padHeld += 20;
    vw.updatePads();
    assert.equal(vw.bottomPad.style.height, "20px", "…so the growth after it is whole");
  }
  assert.match(src, /applyAfterReport\(\) \{\n\s*this\.afterReport = 0;\n\s*this\.giveBackHeight\(\);/, "…until the next task, which gives it back first, a hand on the page or not");
  assert.match(src, /giveBackHeight\(\) \{\n\s*if \(!this\.padHeld\) return;\n\s*this\.padHeld = 0;\n\s*this\.updatePads\(\);/, "…written at once");
  assert.match(src, /const shift = this\.reporting \? Math\.round\(-delta \* 4\) \/ 4 : -delta;/, "#s1367: …by a shift both browsers' smallest units divide, so the two pads, each cut to that unit, come out as high together as they were");
  assert.match(src, /onScroll\(event\) \{\n(?:\s*\/\/.*\n)*\s*if \(!this\.laidOut\(\)\) return;\n(?:\s*\/\/.*\n)*\s*this\.giveBackHeight\(\);/, "#s1367: …or the next scroll event, before it reads the offset, so a glide at the end never runs into the held room");
  assert.match(src, /inReport\(heard\) \{\n\s*this\.reporting = true;\n\s*try \{ heard\(\); \} finally \{ this\.reporting = false; \}/, "a size report is marked as one while its delivery lasts");
  assert.match(src, /this\.contentObserver = new ResizeObserver\(\(\) => \{\n\s*if \([^\n]*\) this\.inReport\(\(\) => this\.transact\("grown", \{ spontaneous: true \}\)\);/, "#s1367: …the content's own observer's too");
  assert.match(src, /this\.outerObserver = new ResizeObserver\(\(\) => this\.inReport\(\(\) => this\.displaced\(\)\)\);/, "…and the one around the window");
  assert.match(src, /this\.padsWritten = \[Math\.round\(pads\.top\), Math\.round\(\(hold \? was\.bottom : bottom\) - this\.padHeld\)\];/, "#s1367: the history's pads add up to its sums…");
  // #s1388: a rewrite that moves records takes the reader's place along with theirs. The boxes nest as both
  // pages nest theirs. In the app a unit holds rows with a block index, each round the element with the
  // record's id and its output (`call`), a run's thoughts over its calls (`run`), and a progress text has
  // both on one box (`text`). On the offline page an item is a record, its calls over its thoughts.
  {
    const node = (attrs, above, kids = [], foot = 0, tag = null) => {
      const camel = name => name.slice(5).replace(/-(.)/g, (_, c) => c.toUpperCase());
      const el = { attrs, kids, tag, above, height: above + kids.reduce((sum, kid) => sum + kid.height, 0) + foot, top: 0, parentElement: null,
        dataset: Object.fromEntries(Object.entries(attrs).filter(([name]) => name.startsWith("data-")).map(([name, value]) => [camel(name), String(value)])) };
      for (const kid of kids) kid.parentElement = el;
      const all = () => kids.flatMap(kid => [kid, ...kid.all()]);
      const matches = ask => { const [, cls, name, value] = /^(?:\.([\w-]+))?(?:\[([\w-]+)(?:="([^"]*)")?\])?$/.exec(ask); return (!cls || attrs.class === cls) && (!name || name in attrs && (value === undefined || String(attrs[name]) === value)); };
      return Object.assign(el, { all, matches, getAttribute: name => String(attrs[name]), querySelectorAll: ask => all().filter(one => one.matches(ask)), querySelector: ask => all().find(one => one.matches(ask)) || null,
        closest: ask => { for (let one = el; one; one = one.parentElement) if (one.matches(ask)) return one; return null; }, contains: other => other === el || all().includes(other),
        getBoundingClientRect: () => (el.hidden ? { top: 0, bottom: 0, height: 0 } : { top: el.top, bottom: el.top + el.height, height: el.height }),
        compareDocumentPosition: other => { let root = el; while (root.parentElement) root = root.parentElement; const list = [root, ...root.all()]; return other === el ? 0 : all().includes(other) ? 20 : list.includes(other) && list.indexOf(other) > list.indexOf(el) ? 4 : 2; } });
    };
    const text = (index, id, tall, tag) => node({ "data-block-index": index, "data-record-id": id }, tall, [], 0, tag);
    const said = (tall, tag) => tall ? [node({ class: "renderer-output" }, tall, [], 0, tag)] : [];
    const call = (index, id, tall, tag) => node({ "data-block-index": index }, 5, [node({ "data-record-id": id }, Math.min(tall, 30), said(tall - 30, tag), 0, tall > 30 ? null : tag)], 5);
    const run = (index, id, calls, thoughts = []) => node({ "data-block-index": index }, 5, [node({ "data-record-id": id }, 30, [...(thoughts.length ? [node({ class: "renderer-output" }, 0, thoughts.map(([tall, tag]) => node({}, tall, [], 0, tag)))] : []), ...calls.map(([own, tall, tag], n) => call(`${index}.${n}`, own, tall, tag))])], 5);
    const unit = (key, ...kids) => node({ "data-unit-key": key }, 40, kids, 10);
    const answer = (index, tall, tag) => node({ "data-unit-key": `assistant:b${index + 1}`, "data-block-index": index, "data-record-id": `b${index + 1}` }, tall, [], 0, tag);
    const item = (id, tall, tag, calls = [], thoughts = []) => node({ "data-unit-key": id, id, class: "blk" }, tall, [...calls.map(([own, high, its], n) => node({ id: own, class: "blk", "data-block-index": n }, high, [], 0, its)), ...(thoughts.length ? [node({ class: "think-body" }, 0, thoughts.map(([high, its]) => node({}, high, [], 0, its)))] : [])], calls.length ? 10 : 0, tag);
    const BAND = 31;
    const page = (list, at, engine = {}) => {
      const lay = (el, top) => { el.top = top; let y = top + el.above; for (const kid of el.kids) { lay(kid, y); y += kid.height; } };
      let top = 0 - at;
      list.forEach((el, index) => { el.dataset.unitIndex = String(index); lay(el, top); top += el.height; });
      return Object.assign(Object.create(VirtualWindow.prototype), { count: list.length, identityAt: i => list[i]?.dataset.unitKey, laidOut: () => true, band: () => BAND, readTop: () => at, skipAt: () => false, placeholderAt: () => false, headLine: () => 52,
        relaidSince: () => false, modelAnchor: () => ({ source: "model", index: 0, offset: at, width: 700, seen: 5 }), frame: { scrollTop: () => at, viewportTop: () => 0, clientHeight: () => 800 }, mount: { children: list } }, engine);
    };
    const APP = { names: "[data-record-id]", attr: "data-record-id", words: ".renderer-output" }, OFFLINE = { names: ".blk[id]", attr: "id", words: ".think-body" };
    const tagged = list => list.flatMap(el => [el, ...el.all()]).find(el => el.tag === "read");
    /** How far the line the reader is on (`read`) goes as `was`, seen from `at`, becomes `now`; and what holds it. */
    const goes = (was, at, now, went, { landing = null, p = null, from = 0, engine = {}, shown = {} } = {}) => {
      const old = page(was, at, engine), place = p || (landing ? landing(was) : old.captureDomAnchor());
      const next = page(now, at, shown), before = tagged(was).top;
      const moved = Object.assign(old, { count: next.count, identityAt: next.identityAt }).goAlong(place, from, went);
      const there = moved.carry ? next.onItsRow(moved) : moved;
      return { by: tagged(now).top - (next.offsetOf(there) - at) - before, there };
    };
    const stays = (was, at, now, went, why, more) => { const { by, there } = goes(was, at, now, went, more); assert.equal(by, 0, `${why} (went ${by}px, held by ${there.key}/${there.block})`);
      const row = there.block == null ? null : now[there.index].querySelector(`[data-block-index="${there.block}"]`);
      if (there.carry === undefined) assert.deepEqual([there.fallback && there.fallback.offset, row && there.blockHeight], [there.fallback && -(there.itemTop ?? there.top), row && row.height], `${why}: its model form and its row's height are the new ones`);
      return there; };
    const M = (...pairs) => new Map(pairs), up = (...more) => ({ ...APP, keys: M(["assistant:b4", "assistant:b3"], ["assistant:b5", "assistant:b4"]), rows: M(["b2", null], ["b3", "b2"], ["b4", "b3"], ["b5", "b4"], ...more) });

    // Three answers, a marker in front of them: every one is one place up.
    const marker = () => unit("process:b2", call(1, "b2", 40)), answers = tag => [answer(0, 100), marker(), answer(2, 900, tag === 0 ? "read" : null), answer(3, 900, tag === 1 ? "read" : null), answer(4, 900)];
    const picked = tag => [answer(0, 100), answer(1, 900, tag === 0 ? "read" : null), answer(2, 900, tag === 1 ? "read" : null), answer(3, 900)];
    const all = { ...APP, keys: M(["process:b2", null], ["assistant:b3", "assistant:b2"], ["assistant:b4", "assistant:b3"], ["assistant:b5", "assistant:b4"]), rows: M(["b2", null], ["b3", "b2"], ["b4", "b3"], ["b5", "b4"]) };
    const inAnswer = stays(answers(0), 600, picked(0), all, "a reader inside an answer stays with it, not with its number", { from: 1 });
    assert.deepEqual([inAnswer.key, inAnswer.index, inAnswer.itemTop, inAnswer.fallback], ["assistant:b2", 1, null, { source: "model", index: 1, offset: 400, at: 600 }], "…its key, its index and its model form are the new ones");
    const grown = goes(answers(0), 600, [answer(0, 100), answer(1, 1200, "read"), answer(2, 900), answer(3, 900)], all, { from: 1 }).there;
    assert.equal(grown.height, 1200, "…and the height it is read at, for a change of width (`rescaled`)");
    stays(answers(1), 600, picked(1), all, "…and so does the answer under it", { from: 1 });
    stays(answers(0), 120, picked(0), all, "on the marker itself, which is gone, the next record keeps its line", { from: 1 });
    stays(answers(0), 1110, picked(0), all, "at an answer's last lines too", { from: 1 });
    const far = { source: "anchor", key: "process:b2", index: 1, top: -20, block: null, blockTop: 0, fallback: null };
    assert.equal(page(answers(0).slice(0, 2), 120, { count: 4, identityAt: i => ["assistant:b1", "assistant:b2", "assistant:b3", "assistant:b4"][i] }).goAlong(far, 1, all), far, "…and by the number where none is mounted (I12)");
    const above = page(answers(0), 0), first = above.captureDomAnchor();
    assert.equal(above.goAlong(first, 1, all), first, "a reader above the rewrite stays as they are, `P` the very same");
    const tail = Object.freeze({ source: "tail" }), away = { ...far, key: "assistant:b9", index: 9 };
    assert.equal(above.goAlong(tail, 0, all), tail, "a follower's place is the end");
    const toKey = key => above.goAlong(away, 1, { ...all, keys: M(["assistant:b9", key]) });
    assert.equal(toKey("assistant:b77"), away, "a place out of the window whose record is gone stays by its number");
    assert.deepEqual([toKey("assistant:b5").key, toKey("assistant:b5").index, toKey("assistant:b5").top], ["assistant:b5", 4, -20], "…and one whose record is here goes by its key");

    // The marker inside the unit, as in a turn that goes on. In front of it nothing moves.
    const before = (kind, at, grown = 0) => [() => [unit("process:b1", kind(0, "b1", 600, "read"), call(1, "b2", 50), ...(at ? [call(2, "b3", 40)] : [])), answer(3, 900)], () => [unit("process:b1", kind(0, "b1", 600 + grown, "read"), ...(at ? [call(1, "b3", 40)] : [])), answer(2, 900)]];
    for (const kind of [text, call]) {
      for (const [more, words] of [[true, "with a call after the marker"], [false, "with the next answer in view"]]) {
        const [was, now] = before(kind, more);
        stays(was(), 200, now(), up(), `${kind === text ? "a progress text" : "an opened call"} across the bar in front of the marker stays, ${words}`);
      }
      const [was, now] = before(kind, true, 200);
      stays(was(), 200, now(), up(), "…and as its result comes in the same pull");
      const behind = tall => [[unit("process:b1", call(0, "b1", 40), call(1, "b2", 50), kind(2, "b3", tall, "read")), answer(3, 900)], [unit("process:b1", call(0, "b1", 40), kind(1, "b2", tall, "read")), answer(2, 900)]];
      stays(behind(1500)[0], 400, behind(1500)[1], up(), "behind the marker, the unit's last row filling the view");
      stays(behind(300)[0], 250, behind(300)[1], up(), "…or with the answer after it in view");
    }
    stays([unit("process:b1", call(0, "b1", 40), call(1, "b2", 50)), answer(2, 900, "read")], 110, [unit("process:b1", call(0, "b1", 40)), answer(1, 900, "read")], { ...APP, keys: M(["assistant:b3", "assistant:b2"]), rows: M(["b2", null], ["b3", "b2"]) }, "a marker that is the unit's last row, across the bar: the answer after it stays");

    // Only what can be read is held: text whose end is under the bar is not, nor is a unit of which nothing but
    // the padding under its last row is in view, nor a record that is gone too.
    const two = { ...APP, keys: M(["assistant:b4", "assistant:b3"]), rows: M(["b2", null], ["b3", "b2"], ["b4", "b3"]) };
    const three = tag => [[unit("process:b1", text(0, "b1", 200), call(1, "b2", 40), call(2, "b3", 300, tag ? null : "read")), answer(3, 900, tag)], [unit("process:b1", text(0, "b1", 200), call(1, "b2", 300, tag ? null : "read")), answer(2, 900, tag)]];
    stays(three()[0], 220, three()[1], two, "a text that ends under the bar, the marker in view: the call after it stays");
    const foot = three("read")[0]; page(foot, 0);
    stays(foot, foot[0].height - BAND - 5, three("read")[1], two, "a unit's last padding: the answer after it stays");
    stays([unit("process:b1", call(0, "b1", 200), call(1, "b2", 40), call(2, "b3", 900, "read"))], 220, [unit("process:b1", call(0, "b1", 200), call(1, "b2", 900, "read"))], { ...APP, keys: M(), rows: M(["b2", null], ["b3", "b2"]) }, "the marker across the bar, nothing after its unit: the call after it stays");
    stays([unit("process:b1", call(0, "b1", 200), call(1, "b2", 40), call(2, "b3", 40), call(3, "b4", 900, "read"))], 220, [unit("process:b1", call(0, "b1", 200), call(1, "b2", 900, "read"))], { ...APP, keys: M(), rows: M(["b2", null], ["b3", null], ["b4", "b2"]) }, "…and what follows two of them");
    stays([unit("process:b1", node({ "data-block-index": 0 }, 600, [], 0, "read"), call(1, "b2", 50)), answer(3, 900)], 200, [unit("process:b1", node({ "data-block-index": 0 }, 600, [], 0, "read")), answer(2, 900)], two, "a row that names no record is held by its unit");
    stays([item("b1", 100), item("b2", 40), item("b3", 40), item("b4", 900, "read")], 90, [item("b1", 100), item("b2", 900, "read")], { ...OFFLINE, keys: M(["b2", null], ["b3", null], ["b4", "b2"]), rows: M(["b2", null], ["b3", null], ["b4", "b2"]) }, "two markers gone at once: what follows both stays");
    // A row that is hidden now has no place: its unit keeps its own.
    const hides = three(); hides[1][0].kids[1].hidden = true; for (const kid of hides[1][0].kids[1].all()) kid.hidden = true;
    page(hides[0], 260);
    const unseen = goes(hides[0], 260, hides[1], two).there;
    assert.deepEqual([unseen.key, unseen.block, unseen.top], ["process:b1", null, -260], "a row that is hidden now is held by its unit's own top");

    // Two runs become one group: the thoughts of both, then the calls of both. What the second one's head
    // was is the first one's now, so its calls lead, or its thoughts, which end the ones there are.
    const runs = (...t) => [unit("process:b1", run(0, "b1", [["b2", 60, t[0]], ["b3", 60, t[1]]], t[4] || t[5] ? [[300, t[4]]] : []), call(1, "b4", 40), run(2, "b5", [["b6", 60, t[2]], ["b7", 300, t[3]]], t[4] || t[5] ? [[200, t[5]]] : [])), answer(3, 900)];
    const joined = (...t) => [unit("process:b1", run(0, "b1", [["b2", 60, t[0]], ["b3", 60, t[1]], ["b4", 60, t[2]], ["b5", 300, t[3]]], t[4] || t[5] ? [[300, t[4]], [200, t[5]]] : [])), answer(1, 900)];
    const join = { ...APP, keys: M(["assistant:b4", "assistant:b2"]), rows: M(["b4", null], ["b5", "b1"], ["b6", "b4"], ["b7", "b5"]) };
    /** The view's top with `from` px of the row tagged `read` above the bar. */
    const inside = (list, from) => { page(list, 0); return tagged(list).top + from - BAND; };
    const both = (tags, from, why) => stays(runs(...tags), inside(runs(...tags), from), joined(...tags), join, why);
    both([0, 0, "read"], -60, "the second run's head in view: its first call stays");
    both([0, 0, "read"], -20, "…its head across the bar");
    both([0, 0, "read"], 10, "…that call across the bar");
    assert.equal(both([0, 0, 0, "read"], 100, "…and its second call, far down").block, "0.3", "held by the row it is in now, as a capture has it");
    both([0, 0, "read"], -90, "the marker between them across the bar: what follows it stays");
    both(["read"], 20, "a call of the first run is where it was");
    const more = joined(0, 0, "read"); more[0].kids[0].kids[0].kids.at(-1).kids[0].kids[0].height += 200;
    for (const el of [more[0].kids[0].kids[0].kids.at(-1).kids[0], more[0].kids[0].kids[0].kids.at(-1), more[0].kids[0].kids[0], more[0].kids[0], more[0]]) el.height += 200;
    stays(runs(0, 0, "read"), inside(runs(0, 0, "read"), -90), more, join, "…and as the last call's result comes with the pickup");
    both([0, 0, 0, 0, "read"], 100, "…its thoughts across the bar stay, though more come under them");
    both([0, 0, 0, 0, 0, "read"], 100, "…and the second run's, which more come over");

    // The offline page: an item is a record, so the marker is one, and a run that joined is no item any more.
    const inOne = { ...OFFLINE, keys: M(["b4", null], ["b5", "b1"], ["b8", "b6"]), rows: M(["b4", null], ["b5", "b1"], ["b6", "b4"], ["b7", "b5"], ["b8", "b6"]) };
    const groups = (...t) => [item("b1", 30, null, [["b2", 60], ["b3", 60]], [[300, t[4]]]), item("b4", 40), item("b5", 30, t[0], [["b6", 60, t[1]], ["b7", 60, t[2]]], [[200, t[5]]]), item("b8", 900, t[3])];
    const group = (...t) => [item("b1", 30, t[0], [["b2", 60], ["b3", 60], ["b4", 60, t[1]], ["b5", 60, t[2]]], [[300, t[4]], [200, t[5]]]), item("b6", 900, t[3])];
    const offline = (tags, from, why) => stays(groups(...tags), inside(groups(...tags), from), group(...tags), inOne, why);
    offline([0, "read"], -20, "offline: the second group's head in view: its first call stays");
    offline([0, 0, "read"], 20, "…its second call across the bar");
    offline([0, 0, 0, 0, "read"], 100, "…the first group's thoughts, which the second one's calls come over now");
    offline([0, 0, 0, 0, 0, "read"], 100, "…the second one's");
    offline([0, 0, 0, "read"], -5, "…the padding under them: the next record stays");
    const bare = (...t) => [item("b1", 30, null, [["b2", 60], ["b3", 60]]), item("b4", 40), item("b5", 30, null, [["b6", 60, t[0]], ["b7", 60]]), item("b8", 900)];
    stays(bare("read"), inside(bare("read"), -75), [item("b1", 30, null, [["b2", 60], ["b3", 60], ["b4", 60, "read"], ["b5", 60]]), item("b6", 900)], inOne, "…the first group's last padding, the second one next, which is no item any more: its first call stays");
    offline([0, 0, 0, "read"], 100, "…and it stays wherever it is read");
    // A little room stands between a group's last call and its thoughts. With only that across the bar, they are read.
    const apart = (calls, ...thoughts) => node({ "data-unit-key": "b1", id: "b1", class: "blk" }, 30, [...calls.map((id, n) => node({ id, class: "blk", "data-block-index": n }, 60)), node({}, 2), node({ class: "think-body" }, 0, thoughts.map(([high, its]) => node({}, high, [], 0, its)))], 10);
    stays([apart(["b2"], [300, "read"]), item("b3", 40), item("b4", 30, null, [["b5", 60]], [[200]]), item("b6", 900)], 59, [apart(["b2", "b3"], [300, "read"], [200]), item("b4", 900)], { ...OFFLINE, keys: M(["b3", null], ["b4", "b1"], ["b6", "b4"]), rows: M(["b3", null], ["b4", "b1"], ["b5", "b3"], ["b6", "b4"]) }, "…the room between a group's calls and its thoughts across the bar: the thoughts stay");
    // Folded, a record is its head: what is inside is there, and has no box.
    const closed = list => { for (const el of list) { for (const kid of el.all()) kid.hidden = true; el.height = el.above; } return list; };
    stays(closed(groups("read")), 50, closed(group("read")), inOne, "both folded, the group's head stands where the second one's did");
    const [first1, first2] = [closed(groups()), closed(group())]; first1[0].tag = first2[0].tag = "read";
    stays(first1, -5, first2, inOne, "…and the first one's head, across the bar, stays where it is");
    // The rest of a long output, once opened, has an id too, and is no record.
    const long = id => { const one = item(id, 100, "read"); const more = node({ id: `${id}-more` }, 500); more.parentElement = one; one.kids.push(more); one.height += 500; return one; };
    stays([item("b1", 100), item("b4", 40), long("b5")], 300, [item("b1", 100), long("b4")], { ...OFFLINE, keys: M(["b4", null], ["b5", "b4"]), rows: M(["b4", null], ["b5", "b4"]) }, "an opened output is held by its record");

    // A landing in force (a search's hit, a turn) holds its own row, whatever grows in front of it, and with the view hidden.
    const hit = (was, row) => list => { const el = list[0].kids[row]; return { source: "anchor", key: "process:b1", index: 0, commanded: true, top: el.top, itemTop: list[0].top, height: list[0].height, block: String(row), blockTop: el.top, blockHeight: el.height, at: 0, fallback: null }; };
    const landed = tall => [unit("process:b1", call(0, "b1", tall), call(1, "b2", 100, "read"), ...(tall > 40 ? [] : [call(2, "b3", 50)])), answer(tall > 40 ? 2 : 3, 900)];
    const last = { ...APP, keys: M(["assistant:b4", "assistant:b3"]), rows: M(["b3", null], ["b4", "b3"]) };
    const force = stays(landed(40), 0, landed(140), last, "a hit above the marker, a row in front of it growing with the pickup", { landing: hit(landed, 1) });
    assert.deepEqual([force.block, force.commanded, force.top === force.blockTop, force.itemTop], ["1", true, true, -100], "…still by its row, its item's own top beside it");
    const under = [unit("process:b1", call(0, "b1", 40), call(1, "b2", 50), call(2, "b3", 100, "read")), answer(3, 900)], over = () => [unit("process:b1", call(0, "b1", 40), call(1, "b2", 100, "read")), answer(2, 900)];
    assert.equal(stays(under, 0, over(), up(), "…and one under it", { landing: hit(null, 2) }).block, "1");
    const beside = [[unit("process:b1", call(0, "b1", 300), call(1, "b2", 50), call(2, "b3", 100, "read")), answer(3, 900)], [unit("process:b1", call(0, "b1", 300), call(1, "b2", 100, "read")), answer(2, 900)]];
    stays(beside[0], 200, beside[1], up(), "…whatever other call's output is across the bar", { landing: hit(null, 2) });
    const target = tag => [item("b1", 30, null, [["b2", 60], ["b3", 25, tag]]), item("b4", 40), item("b5", 900)], without = tag => [item("b1", 30, null, [["b2", 60], ["b3", 25, tag]]), item("b4", 900)];
    const linked = list => { const el = list[0].kids[1]; return { ...hit(null, 0)(list), key: "b1", block: "1", top: el.top, blockTop: el.top, blockHeight: el.height }; };
    stays(target("read"), 90, without("read"), { ...OFFLINE, keys: M(["b4", null], ["b5", "b4"]), rows: M(["b4", null], ["b5", "b4"]) }, "…itself under the bar, where a browser puts a link's target", { landing: linked });
    const whole = (tall, [group, one, two, next]) => [item("b1", 100), item(group, 30, "read", [[one, tall], [two, 60]]), item(next, 900)];
    const at1 = list => ({ source: "anchor", key: list[1].dataset.unitKey, index: 1, commanded: true, top: list[1].top, height: list[1].height, block: null, blockTop: 0, at: 0, fallback: null });
    stays(whole(60, ["b3", "b4", "b5", "b6"]), 40, whole(160, ["b2", "b3", "b4", "b5"]), { ...OFFLINE, keys: M(["b3", "b2"], ["b6", "b5"]), rows: M(["b2", null], ["b3", "b2"], ["b4", "b3"], ["b5", "b4"], ["b6", "b5"]) }, "…a whole group, one of its calls growing", { landing: at1 });
    // One held by its item (the offline page, a hit in a group's thoughts or a page opened again there) is by the text it is in.
    const by = (row, key = "b1") => list => { const el = list[0]; return { source: "anchor", key, index: 0, commanded: true, top: el.top, itemTop: null, height: el.height, block: row, blockTop: row == null ? 0 : el.top, blockHeight: 0, at: 0, fallback: { source: "model", index: 0, offset: -el.top } }; };
    const thoughts = groups(0, 0, 0, 0, "read"), all4 = group(0, 0, 0, 0, "read");
    stays(thoughts, inside(thoughts, 100), all4, inOne, "…a group's thoughts, its call out of sight, the next group's calls coming over them", { landing: by(null) });
    // …and by the row they are at, where the unit's head is out of sight: a page opened again in the app.
    const again = [[unit("process:b1", call(0, "b1", 40), node({}, 6), call(1, "b2", 50), text(2, "b3", 1500, "read")), answer(3, 900)], [unit("process:b1", call(0, "b1", 40), node({}, 6), text(1, "b2", 1500, "read")), answer(2, 900)]];
    stays(again[0], 400, again[1], up(), "a page opened again in a text under the marker", { landing: by(null, "process:b1") });
    stays(again[0], 120, again[1], up(), "…with the marker across the bar", { landing: by(null, "process:b1") });
    stays(again[0], 62, again[1], up(), "…with the room above it there", { landing: by(null, "process:b1") });
    const calls = (grown, tall = 300) => [unit("process:b1", run(0, "b1", [["b2", 60 + grown], ["b3", tall, "read"]]), ...(grown ? [] : [call(1, "b4", 40)])), answer(grown ? 4 : 5, 900)];
    for (const tall of [300, 30]) stays(calls(0, tall), inside(calls(0, tall), 10), calls(100, tall), { ...APP, keys: M(["assistant:b6", "assistant:b5"]), rows: M(["b4", null], ["b5", "b4"], ["b6", "b5"]) }, `…in a run's second call, ${tall > 30 ? "opened" : "folded"}, the first one's result coming`, { landing: by(null, "process:b1") });
    const heads = marked => { const list = [unit("process:b1", ...(marked ? [call(0, "b1", 50)] : []), text(marked ? 1 : 0, marked ? "b2" : "b1", 300)), answer(marked ? 2 : 1, 900)]; list[0].tag = "read"; return list; };
    stays(heads(true), -52, heads(false), { ...APP, keys: M(["assistant:b3", "assistant:b2"]), rows: M(["b1", null], ["b2", "b1"], ["b3", "b2"]) }, "…and by the unit where its head is in view", { landing: by(null, "process:b1") });
    // In the app a hit in thoughts is held by the run's row, whose head is another's once the run has joined it.
    const [ours, theirs] = [runs(0, 0, 0, 0, 0, "read"), joined(0, 0, 0, 0, 0, "read")], onRun = list => { const row = list[0].kids[2]; return { ...hit(null, 2)(list), block: "2", top: row.top, blockTop: row.top }; };
    stays(ours, inside(ours, 100), theirs, join, "…the second run's thoughts, by the text and not by the first one's head", { landing: onRun });
    const own = runs(0, 0, "read"), ahead = (page(own, 0), own[0].querySelector('[data-record-id="b3"]').top + 45 - BAND);
    stays(own, ahead, joined(0, 0, "read"), join, "…on its head, an output of the first one's across the bar: its first call stays", { landing: onRun });
    // A landing whose row was folded away since is its item's.
    const shut = last => { const list = [unit("process:b1", run(0, "b1", [["b2", 60], ["b3", 60]]), call(1, "b4", 60, "read"), ...(last ? [call(2, "b7", 40)] : [])), answer(last ? 7 : 6, 900)], one = list[0].kids[0].kids[0]; for (const el of one.all()) el.hidden = true; one.height -= 120; list[0].kids[0].height -= 120; list[0].height -= 120; return list; };
    stays(shut(true), -52, shut(false), { ...APP, keys: M(["assistant:b8", "assistant:b7"]), rows: M(["b7", null], ["b8", "b7"]) }, "…on a row that is folded away since: its unit keeps its line", { landing: by("0.1", "process:b1") });
    const dark = { laidOut: () => false }, hide = list => { for (const el of list.flatMap(one => [one, ...one.all()])) el.hidden = true; return list; };
    const seen = hit(null, 2)((page(under, 0), under)), shownLater = page(hide(over()), 0, dark);
    const kept = shownLater.onItsRow(Object.assign(page(hide(under), 0, dark), { count: 2, identityAt: shownLater.identityAt }).goAlong(seen, 0, up()));
    assert.deepEqual([kept.key, kept.block, kept.top, kept.blockTop, kept.itemTop], ["process:b1", "1", seen.blockTop, seen.blockTop, 0], "hidden, the row is renamed and its line kept: there is no layout to read it from");
    const unmarked = shownLater.onItsRow(Object.assign(page(hide(under), 0, dark), { count: 2, identityAt: shownLater.identityAt }).goAlong({ ...hit(null, 1)(under), commanded: false }, 0, up()));
    assert.deepEqual([unmarked.key, unmarked.block], ["process:b1", "1"], "…and where the row is gone the next one is held");
    const whole1 = shownLater.onItsRow(Object.assign(page(hide(under), 0, dark), { count: 2, identityAt: shownLater.identityAt }).goAlong({ ...hit(null, 1)(under), block: null }, 0, up()));
    assert.deepEqual([whole1.key, whole1.block], ["process:b1", null], "…and an item held whole stays the one");
    // While the browser echoes a write, `P` has its item's top from before the last growth above its row.
    const [wasOpen, nowOpen] = before(call, false);
    const stale = page(wasOpen(), 200).captureDomAnchor();
    stays(wasOpen(), 200, nowOpen(), up(), "an older top of the item is not read where a row is held", { p: { ...stale, top: stale.top + 50 } });
  }
  assert.match(componentsText, /assistant process-commentary"[^`]*data-record-id="\$\{escapeText\(view\.id \|\| ""\)\}"/, "a progress text names its record, as every row of the app does");
  assert.match(src, /if \(p0 && p0\.carry\) this\.position = p0 = this\.onItsRow\(p0\);/, "…found once the new records are drawn, and it is `P` from there");
  // #s1369: a size report that finds the reader scrolled down past the record `P` names holds the one
  // they are on, where it stood before the growth: where the records stand is noted with `P` itself.
  {
    // Five records, each with a margin of 10 under its box, in a view of 300. `P` is read with the reader
    // at 100, at the second record's top; then they have moved `drift` down.
    const spans = [100, 50, 60, 200, 80];
    const page = (heights, at, engine = {}) => {
      const tops = heights.reduce((all, height) => [...all, all[all.length - 1] + height], [0]);
      const vw = Object.assign(Object.create(VirtualWindow.prototype), {
        count: 5, readTop: () => at, frame: { scrollTop: () => at, viewportTop: () => 0, clientHeight: () => 300 }, band: () => 0, skipAt: () => false, placeholderAt: () => false,
        relaidSince: () => false, modelAnchor: () => ({ source: "model", width: 700, seen: 5 }),
        mount: { children: heights.map((height, index) => ({ dataset: { unitIndex: String(index), unitKey: `k${index}` }, querySelectorAll: () => [],
          getBoundingClientRect: () => ({ top: tops[index] - at, bottom: tops[index + 1] - 10 - at, height: height - 10 }) })) },
      }, engine);
      return vw;
    };
    const passed = (drift, { heights = spans, position = {}, engine = {} } = {}) => {
      const vw = page(heights, 100, engine), read = vw.captureDomAnchor();
      assert.equal(read.key, "k1");
      const anchor = vw.passedAnchor(Object.assign(read, position), drift);
      return anchor && [anchor.key, anchor.index, anchor.top, anchor.height, anchor.at, anchor.block];
    };
    assert.deepEqual(passed(55), ["k2", 2, -5, 50, 155, null], "the record whose foot was below the edge, where it stood when `P` was read, less what the reader moved");
    assert.deepEqual(passed(45), ["k2", 2, 5, 50, 145, null], "in the gap under a record the reader has passed it, though the sums have them on it still");
    assert.deepEqual(passed(39), ["k2", 2, 11, 50, 139, null], "one that ended within a pixel of the edge is passed, as the anchor's own pick has it");
    assert.equal(passed(20), null, "still on the record `P` names, which holds them, by its row");
    assert.equal(passed(0), null, "nor is anything passed by a reader who has not moved, or whose move the browser made");
    assert.equal(passed(-80), null, "moved up: `P`'s record holds them");
    // The review of 13143b16: the second record had grown by 30, an update that measures nothing had put
    // the view right and read `P` again, and then the report told of it. Worked out from the sums, the 30
    // was taken off once more, the second record counted as passed, and the third pulled up by it.
    assert.equal(passed(55, { heights: [100, 80, 60, 200, 80] }), null, "what had grown when `P` was read is in the page the reader saw: they are on that record still");
    assert.deepEqual(passed(75, { heights: [100, 80, 60, 200, 80] }), ["k2", 2, 5, 50, 175, null], "…and past it, the next one stands where that page had it");
    assert.equal(passed(55, { engine: { relaidSince: () => true } }), null, "nor across a new width, where the boxes moved for another reason");
    assert.equal(passed(55, { position: { itemTop: 20 } }), null);
    assert.deepEqual(passed(65, { position: { itemTop: 20 } }), ["k2", 2, 5, 50, 165, null], "a landing held by a row and let go of tells its record's own top");
    assert.equal(passed(55, { engine: { anchorResolves: () => false } }), null, "a record that has gone from the page since holds nobody");
    assert.equal(passed(55, { engine: { placeholderAt: i => i === 2 } }), null, "a stand-in for content that has not come holds nobody");
    assert.deepEqual(passed(55, { engine: { skipAt: i => i === 2 } }), ["k3", 3, 55, 190, 155, null], "nor a record that takes no room");
    {
      const vw = page(spans, 100), read = vw.captureDomAnchor();
      vw.band = () => 60;
      assert.equal(vw.passedAnchor(read, 55).key, "k3", "the edge is the band's: what lies under the page's bars is passed");
      assert.equal(vw.passedAnchor({ ...read }, 55), null, "a copy of `P` (translated, or placed at another height) doesn't say where the records stood");
      assert.equal(JSON.stringify(read).includes("after"), false, "…nor does what is saved of it");
      assert.equal(vw.passedAnchor({ source: "model", index: 1, offset: 0, at: 100 }, 55), null);
    }
    {
      // The review's four steps, as `passedAnchor` meets them: rows of 100, the reader 50 into k40. k39
      // grew by 60 unheard, an appended record put k40 back at -50 (offset 4830) and `P` was read there.
      // The reader moves 10 more, and the report tells of k39: they are on k40 still, at -60.
      const heights = [...Array(39).fill(100), 160, ...Array(6).fill(100)];
      const vw = page(heights, 4110), read = vw.captureDomAnchor();
      assert.deepEqual([read.key, read.top], ["k40", -50]);
      assert.equal(vw.passedAnchor(read, 10), null, "a growth already put right isn't put right a second time when the report comes");
    }
    {
      // Every record mounted (find in page): the note goes one view below the view and no further.
      const vw = page(Array(400).fill(50), 100), read = vw.captureDomAnchor();
      assert.deepEqual([read.after[0].key, read.after.length], [read.key, 13]);
      assert.equal(vw.passedAnchor(read, 5000), null, "a reader who went further is held as before");
    }
  }
  assert.match(src, /const now = quiet \? null : this\.passedAnchor\(p0, drift\);/, "asked with the reader's own move, where a measure heard something");
  assert.match(src, /p0 = now; drift = 0; passed = true; \}/, "…and that move is in where the record stood, so it isn't added again");
  assert.match(src, /const moved = p0 && p0\.at != null && !p0\.commanded && !this\.inFlight\(\) && !returning \? startTop - p0\.at : 0;/, "a held landing, a smooth write on its way and a view shown again have no move of the reader's, so they pass nothing");
  assert.match(src, /if \(shown && across && !drift && !passed && this\.wrote == null/, "…and the event of that move is still theirs to be heard: a code-size step just after they came to the end left them there, not following");
  assert.match(src, /this\.position\.at = this\.wrote; if \(this\.position\.after\) this\.position\.after = null; return; \}/, "where `P` is kept while the browser echoes a write, nothing says where the records stand");
  assert.match(src, /held: this\.padHeld \? Math\.round\(this\.padHeld\) : undefined,/, "…with what the bottom pad held beside them, as the top one's debt is");
  assert.match(src, /return this\.contentTop\(\) \+ \(this\.prefix\[index\] \|\| 0\);/, "an item's document top is that edge plus the sums before it");
  // #140 step 4: and an offset handed to the sums is measured from the SAME edge. It never was —
  // `scrollTop` went in raw, which is right only when the pads are the first thing in the
  // scroller. The shell's transcript has its own top padding and the classic page's stream sits
  // under a topbar and a session header, so the fallback range — the one taken when no mounted
  // element is visible, which is exactly where a jump from far away leaves the reader — named an
  // item that far late.
  assert.match(src, /rangeForScroll\(this\.prefix, this\.count, this\.readTop\(\) - this\.contentTop\(\), this\.frame\.clientHeight\(\), this\.overscan\)/, "…and so is the range a scroll offset asks for (read at the latest write while an echo shows, #s568)");
  assert.match(src, /return itemTop \+ within - sat;\s*\n\s*\}\s*\n/, "the offset `P` names is derived from the anchor's own rect (offsetOf)…");
  assert.match(src, /place\(position, drift = 0, smooth = false\) \{\n    if \(!position\) return false;\n(?:    if \(this\.dragging\) this\.violation\("I14".*\n)?    const base = this\.offsetOf\(position\);\n(?:.*\n){0,100}?      this\.frame\.scrollTo\(to\);\n/, "…and the write-back is absolute — `scrollTo(where it goes)`, never `scrollBy(how far it drifted)`");
  assert.equal((src.match(/this\.frame\.scrollTo\(/g) || []).length, 2, "#196 (framework I2): the engine writes the offset in exactly ONE place, place() — its instant form and its smooth form (#196 stage 4)");
  assert.match(src, /if \(base == null\) \{ this\.trace\("place:unmounted", \{ anchor: position\.key \}\); return false; \}/, "…and an anchor the window has left behind stays put — the sums there are estimates");
  assert.match(src, /`null` for an anchor whose record is not\n\s*\*\s*mounted: nothing to hold it by\./, "…which offsetOf says in its own words");
  assert.doesNotMatch(src, /this\.frame\.scrollBy\(/, "…and nothing in the engine nudges the offset by an increment any more");
  console.log("#132 anchor-is-the-position cases passed");
}

// #s989: a spread at the end does not take the reader who is not following to the end. Measured on an
// iPhone 17 Pro (iOS 27, the classic page, #s987's walk): a search step held on the session's last hit,
// the offset at the box's end (`scrollHeight - clientHeight`, 58327 of 59041, the box 714), not
// following. A spread to 1.79 moved the offset to 58446, 119 past the box's end, while the document
// still scrolled by `innerHeight` (396) to 58645, and the visual viewport sat 80px above the
// document's end. Read against the box's end that was a pull past the end with the finger on the
// glass, the page acquired the end, and three turns later the hit was at the top edge (three runs of
// five; a spread to 3.69, `innerHeight` 192, the offset at 58523, the same). A non-follower's acquire is
// judged against the end the offset can reach. Zoomed in, so is a follower's (#s995): the tail writes it.
{
  const sh = 59041, box = 714;
  const zoomed = (inner, fields = {}) => {
    const top = { at: sh - box };
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      laidOut: () => true,
      frame: { scrollTop: () => top.at, scrollHeight: () => sh, clientHeight: () => box, maxTop: () => sh - inner, zoomedIn: () => inner < box },
      slacks: { acquire: 2, hold: 80, heal: 80 }, following: false, position: null, dragging: false,
      unheard: null, latestHeard: false, userIntentMs: 600, lastInputStamp: 0, pendingScroll: true,
      wrote: null, recentWrites: [], topSeen: sh - box,
      trace: () => {}, followChanged: () => {}, scheduleRemember: () => {}, afterScroll: () => {}, convergeBottom: () => {},
      viewportMounted: () => true,
    }, fields);
    const finger = at => { top.at = at; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
    return { vw, finger };
  };
  for (const [inner, at, what] of [[396, 58446, "a spread to 1.79"], [192, 58523, "a spread to 3.69"]]) {
    const { vw, finger } = zoomed(inner);
    finger(at);
    assert.equal(vw.following, false, `${what} at the end, past the box's end and short of the document's, does not follow (#s989)`);
    finger(sh - inner);
    assert.equal(vw.following, true, `…and the finger taking the zoomed view on to the document's end does (${what})`);
  }
  {
    const { vw, finger } = zoomed(box);
    finger(sh - box + 40);
    assert.equal(vw.following, true, "unzoomed, a finger's pull past the end acquires it, as before (#s989)");
  }
  {
    const { vw, finger } = zoomed(box);
    finger(sh - box);
    assert.equal(vw.following, true, "…and so does a finger's scroll to the end");
  }
  {
    const { vw } = zoomed(396, { lastInputStamp: performance.now() - 5000 });
    vw.frame.scrollTop = () => sh - 396;
    vw.onScroll({ timeStamp: performance.now() });
    assert.equal(vw.following, false, "…and a scroll with no input behind it acquires nothing, zoomed or not");
  }
  {
    // Zoomed in, a follower's end is the furthest (#s995): a finger moving down to 40px short of it
    // keeps following, within the hold.
    const { vw, finger } = zoomed(396, { following: true, wrote: sh - 396 - 60, recentWrites: [{ top: sh - 396 - 60, at: performance.now() - 3000 }] });
    finger(sh - 396 - 40);
    assert.equal(vw.following, true, "a follower's move down within the hold of the furthest end keeps following, zoomed in (#s995)");
  }
  {
    // …and one at the furthest end whose finger moves up 200px (#s995). Read against the box's end
    // that offset was still 118 PAST it, the rubber band (`springsBack`), and the
    // follower kept following through a move up into the transcript; the next turn moved the view.
    const { vw, finger } = zoomed(396, { following: true, wrote: sh - 396, recentWrites: [{ top: sh - 396, at: performance.now() - 3000 }] });
    finger(sh - 396);
    finger(sh - 396 - 200);
    assert.equal(vw.following, false, "a zoomed follower's move up from the furthest end lets go, as at scale 1 (#s995)");
  }
  {
    // …and so does a move up of 30px, inside the hold, with no pinch: only a pinch's move is judged
    // within the hold (the zoom out below), a finger's move up still against the acquire slack.
    const { vw, finger } = zoomed(396, { following: true, pinching: false, wrote: sh - 396, recentWrites: [{ top: sh - 396, at: performance.now() - 3000 }] });
    finger(sh - 396);
    finger(sh - 396 - 30);
    assert.equal(vw.following, false, "a zoomed follower's finger moving up 30px lets go: the hold is a pinch's alone (#s995)");
  }
  {
    // …and a follower who zooms in away from the end (a spread high on the screen: the view's bottom
    // leaves the document's end, 300px short) lets go too, so the next turn leaves the view where the
    // reader zoomed. Read against the box's end, 18px past it, the follower kept following, and the
    // next turn moved the view to the box's end.
    const { vw, finger } = zoomed(396, { following: true, pinching: true, wrote: sh - box, recentWrites: [{ top: sh - box, at: performance.now() - 3000 }] });
    finger(sh - 396 - 300);
    assert.equal(vw.following, false, "a follower's spread away from the end, zoomed in, lets go (#s995)");
  }
  {
    // …and a follower who zooms back out at the end keeps following (the #s995 review). Each scroll of
    // the zoom out moves the offset up, the view's bottom held on the document's end, and a follower's
    // move up is held to the acquire slack (2px): an `innerHeight` a frame behind the visual viewport
    // would let go. Read against the box's end the gap was below zero and the rubber band kept it. A
    // pinch's own move is judged by where it leaves the view, within the hold, never by its direction.
    let inner = 203;
    const top = { at: sh - 203 };
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      laidOut: () => true,
      frame: { scrollTop: () => top.at, scrollHeight: () => sh, clientHeight: () => box, maxTop: () => sh - inner, zoomedIn: () => inner < box },
      slacks: { acquire: 2, hold: 80, heal: 80 }, following: true, position: null, dragging: false, pinching: true,
      unheard: null, latestHeard: false, userIntentMs: 600, lastInputStamp: 0, pendingScroll: true,
      wrote: sh - 203, recentWrites: [{ top: sh - 203, at: performance.now() - 3000 }], topSeen: sh - 203,
      trace: () => {}, followChanged: () => {}, scheduleRemember: () => {}, afterScroll: () => {}, convergeBottom: () => {},
      viewportMounted: () => true,
    });
    const step = (seen, reported) => { top.at = sh - seen; inner = reported; vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
    step(300, 300);
    assert.equal(vw.following, true, "a follower's zoom out at the end keeps following (#s995)");
    step(450, 400);
    assert.equal(vw.following, true, "…with `innerHeight` a step behind the visual viewport, 50px short of it");
    step(714, 714);
    assert.equal(vw.following, true, "…and back at scale 1, at the box's end");
  }
  {
    // …and so does one whose fast zoom out a transaction meets before its scroll event (#s1028). The
    // walk's 0.25s pinch from about 3.7 back to 1: a `follow:unheard` row read the offset 130px above
    // the belief, 43px short of the end at scale 1, and let go there, so the next turn left the view
    // about 200px from the end. The transaction's check judges a pinch's move as the scroll handler
    // does, within the hold; a finger's move up as far still lets go.
    const fast = pinching => {
      const at = sh - box - 43;
      const vw = Object.assign(Object.create(VirtualWindow.prototype), {
        laidOut: () => true,
        frame: { scrollTop: () => at, scrollHeight: () => sh, clientHeight: () => box, maxTop: () => sh - box, zoomedIn: () => false },
        slacks: { acquire: 2, hold: 80, heal: 80 }, following: true, position: null, dragging: false, pinching,
        unheard: null, latestHeard: false, userIntentMs: 600, lastInputStamp: 0, lastUserInput: -1e9,
        wrote: at + 130, recentWrites: [{ top: at + 130, at: performance.now() - 3000 }], topSeen: at + 130,
        trace: () => {}, followChanged: () => {},
      });
      vw.markIntent(performance.now());
      vw.confirmFollow(at);
      return vw.following;
    };
    assert.equal(fast(true), true, "a follower's fast zoom out at the end, met by a transaction before its event, keeps following (#s1028)");
    assert.equal(fast(false), false, "…while a finger's move up as far, met the same way, lets go");
  }
  {
    // …while a spread with the fingers at the foot keeps the view on the document's end, and following.
    const { vw, finger } = zoomed(396, { following: true, pinching: true, wrote: sh - box, recentWrites: [{ top: sh - box, at: performance.now() - 3000 }] });
    finger(sh - 396);
    assert.equal(vw.following, true, "a follower's spread at the foot keeps following, zoomed in (#s995)");
  }
  {
    // The Simulator walk of the furthest-end rule (run fz3-p5): fingers spread at the foot of the
    // screen. On the pinch's first scroll event the visual viewport's bottom stayed on the document's
    // end: scale 1.0573, `innerHeight` 675 (714 / 1.0573), the offset at 56687 with the box 714 and
    // `scrollHeight` 57363 (gap -38), so the offset could go 1px further, within the 2px acquire. Where
    // the fingers are decides that reach (15 to 44 high on the screen, 5 mid, 1 at the foot), so only
    // the fingers tell a pinch from a scroll to the end.
    const shp = 57363, inner = 675;
    const at = { top: 56687 };
    const make = fields => Object.assign(Object.create(VirtualWindow.prototype), {
      laidOut: () => true,
      frame: { scrollTop: () => at.top, scrollHeight: () => shp, clientHeight: () => box, maxTop: () => shp - inner },
      slacks: { acquire: 2, hold: 80, heal: 80 }, following: false, position: null, dragging: false,
      unheard: null, latestHeard: false, userIntentMs: 600, lastInputStamp: 0, pendingScroll: true,
      wrote: null, recentWrites: [], topSeen: 56600,
      trace: () => {}, followChanged: () => {}, scheduleRemember: () => {}, afterScroll: () => {}, convergeBottom: () => {},
      viewportMounted: () => true,
    }, fields);
    const scroll = vw => { vw.markIntent(performance.now()); vw.onScroll({ timeStamp: performance.now() }); };
    const pinch = make({ pinching: true });
    scroll(pinch);
    assert.equal(pinch.following, false, "a pinch at the foot of the screen, its first scroll 1px short of the furthest end, acquires nothing (#s989, fz3-p5)");
    const finger = make({ pinching: false });
    scroll(finger);
    assert.equal(finger.following, true, "…where one finger's scroll to the same offset does: the reach cannot tell them apart");
    const follower = make({ pinching: true, following: true, wrote: 56640, recentWrites: [{ top: 56640, at: performance.now() - 3000 }] });
    scroll(follower);
    assert.equal(follower.following, true, "…and a follower's pinch within the hold keeps following: the pinch takes away only the acquire");
  }
  {
    // What makes the gesture a pinch, and what ends it (`pinchAfter`).
    const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
    const touch =(type, n) => ({ type, touches: { length: n } });
    for (const [what, before, event, after] of [
      ["a second finger landing", false, touch("touchstart", 2), true],
      ["two fingers moving", false, touch("touchmove", 2), true],
      ["iOS's gesturestart", false, { type: "gesturestart" }, true],
      ["one finger moving on after the other lifted", true, touch("touchmove", 1), true],
      ["a pointer's own events", true, { type: "pointermove" }, true],
      ["a first finger down", true, touch("touchstart", 1), false],
      ["a key", true, { type: "keydown", key: "End" }, false],
      ["a wheel", true, { type: "wheel", deltaY: 100 }, false],
      ["one finger moving", false, touch("touchmove", 1), false],
    ]) assert.equal(pinchAfter(before, event), after, `${what}: ${before ? "a pinch" : "no pinch"} before, ${after ? "a pinch" : "no pinch"} after (#s989)`);
    assert.match(engine, /frame\.on\("gesturestart", event => \{ this\.pinching = pinchAfter\(this\.pinching, event\); \}, \{ passive: true, capture: true \}\);/, "…and iOS's gesturestart is heard on the frame, marking no intent (#s989)");
    assert.match(engine, /this\.trace\("scroll", \{ user, up, spring, pinch: this\.pinching, relaid, verdict, gap: Math\.round\(gap\), reach: Math\.round\(reach\),/, "…and each scroll's trace row says whether it was a pinch, whether the page was laid out again (#s1387) and the reach it was judged by, for the next walk (#s989)");
  }
  console.log("#s989 a spread at the end acquires nothing cases passed");
}

// #s1089: the momentum of the reader's own fling is their move. An iPhone walk: a reader not following
// flicks down, the finger lifts 314px short of the end, and the glide carries the view onto it with no
// input behind it, long past the 300ms intent window; the page stayed not following and the next turn
// left it 3,493px above the end. Each order on the engine itself: a scroll event 1000ms after the last
// input, the touch glide on or off, the offset before it (`topSeen`) and after.
{
  const end = 3890;
  const make = (before, top, fields) => {
    const at = { top };
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      laidOut: () => true,
      frame: { scrollTop: () => at.top, maxTop: () => end },
      gapToBottom: () => end - at.top,
      slacks: { acquire: 2, hold: 80, heal: 80 }, following: false, position: null, dragging: false, pinching: false,
      unheard: null, latestHeard: false, userIntentMs: 300, pendingScroll: true,
      lastInputStamp: performance.now() - 1000, lastUserInput: performance.now() - 1000,
      wrote: null, recentWrites: [], topSeen: before, glides: true, touchGlide: true,
      trace: () => {}, followChanged: () => {}, afterScroll: () => {},
      viewportMounted: () => true,
    }, fields);
    vw.healed = 0;
    vw.saved = 0;
    vw.convergeBottom = () => { vw.healed++; };
    vw.scheduleRemember = () => { vw.saved++; };
    vw.onScroll({ timeStamp: performance.now() });
    return vw;
  };
  assert.equal(make(3576, end).following, true, "a glide that carries a reader not following onto the true end takes the pin, its input long past (#s1089)");
  assert.equal(make(3576, end).saved, 1, "…and the place is saved, as a finger's move is (#s1089)");
  assert.equal(make(3576, end, { touchGlide: false }).saved, 0, "…where a move with no glide and no input saves nothing, as before");
  assert.equal(make(3800, end + 40).following, true, "…and so does one that overshoots past the end, as iOS's momentum does");
  assert.equal(make(3576, end - 1).following, true, "…within the acquire slack of it");
  assert.equal(make(3576, end - 40).following, false, "a glide that stops 40px short of the end, within the hold, takes nothing (#s1089)");
  assert.equal(make(3000, end - 400).following, false, "…nor one that stops 400px short");
  assert.equal(make(3576, end, { touchGlide: false }).following, false, "a move onto the end with no glide and no input is the browser's, and takes nothing, as before");
  assert.equal(make(3576, end, { glides: false }).following, false, "…nor on a page that asked for no glide");
  assert.equal(make(3950, end).following, false, "a clamp pulling the offset up onto the end while a glide lasts takes nothing: a glide's move to the end is a move down (#s1004)");
  assert.equal(make(3576, end, { pinching: true }).following, false, "a pinch while a glide lasts takes nothing, as before (#s989)");
  {
    const follower = make(end, end - 190, { following: true });
    assert.deepEqual([follower.following, follower.healed], [true, 1], "a follower's glide is judged as before: a move up with no input behind it, past the heal slack, is healed");
  }
  {
    // iOS's order (the walk of ac3d5a12): the window update that runs about 1ms after a glide's scroll
    // event reads the offset already moved to what the next event reports, and re-reads `P` there.
    // The next event then sits at `P`'s offset. Read against `P`, it was no move, and the arrival
    // took the pin only after a skipped frame (19 of 30). It is read against the offset the event
    // before it reported (`topSeen`).
    const led = make(3576, end, { position: { at: end, source: "anchor", index: 0 } });
    assert.equal(led.following, true, "a glide's arrival whose offset the window update had already read takes the pin, read against the event before it (#s1089)");
    assert.equal(led.saved, 1, "…and the place is saved");
    assert.equal(make(3576, end - 40, { position: { at: end - 40, source: "anchor", index: 0 } }).following, false, "…where one 40px short, in the same order, takes nothing");
    // A clamp after such an update: the event before at 3880, the update read 3895, and the page,
    // laid out shorter, clamps the offset up onto its end at 3890. Down from the event before, up
    // from the update: the clamp of #s1004, which takes nothing.
    assert.equal(make(3880, end, { position: { at: end + 5, source: "anchor", index: 0 } }).following, false, "a clamp up onto the end below the offset the update read takes nothing, though it is down from the event before (#s1004, #s1089)");
    // As the page leaves it (the review of 5f40d687): the update read 3895, the page got shorter
    // inside it, and the transaction re-read `P` at the clamp, 3890. The clamp's event is level with
    // `P`, down from the event before; only the offset a transaction read since that event
    // (`furthestRead`) tells it is a move up.
    assert.equal(make(3880, end, { position: { at: end, source: "anchor", index: 0 }, furthestRead: end + 5 }).following, false, "a clamp onto the end inside a transaction that read the offset further down, `P` re-read at the clamp, takes nothing (#s1004, #s1089)");
    assert.equal(make(3576, end, { position: { at: end, source: "anchor", index: 0 }, furthestRead: end }).following, true, "…where a glide's arrival the update read already, as iOS's order has it, takes the pin");
    assert.equal(make(3576, end, { furthestRead: end - 200 }).following, true, "…and one past an offset a transaction read further up");
    assert.equal(make(3576, end, { furthestRead: end + 5 }).furthestRead, null, "…and each event heard starts the reads afresh");
    const engineSrc = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
    assert.match(engineSrc, /const startTop = this\.readTop\(\);\n(?:\s*\/\/.*\n)*\s*const shown = this\.laidOut\(\), returning = shown && this\.wasHidden;\n\s*if \(!shown\) this\.wasHidden = true;\n(?:\s*\/\/.*\n)*\s*if \(shown && !\(this\.furthestRead >= startTop\)\) this\.furthestRead = startTop;/, "…where every transaction shown keeps the furthest it read the offset at its start (#s1089)");
  }
  {
    // The reader's new touch catches the glide: its input makes the next event theirs, by the clock.
    const caught = make(3576, end, { lastInputStamp: performance.now() - 10, lastUserInput: performance.now() - 10 });
    assert.equal(caught.following, true, "an event inside a new touch's intent window is the reader's at the end, as before");
  }
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(engine, /lag: Math\.round\(at - this\.lastInputStamp\), glide: glided \}\);/, "…and each scroll's trace row says whether a glide's move was judged the reader's, for the next walk (#s1089)");
  console.log("#s1089 a glide onto the end takes the pin cases passed");
}

// #s767: no write goes past the end, instant or smooth. A search step onto a live session's last hit
// asks for a landing line below the end; iOS took the instant write past the end as a rubber band,
// whose scroll events were read as the reader's and let go of the step's hold. A frame that records
// each write, as asked, and keeps what a browser keeps.
{
  const writes = [];
  let top = 1000, height = 2000, base = 2413;
  const H = 400;
  const frame = {
    scrollTop: () => top, scrollHeight: () => height, clientHeight: () => H, viewportTop: () => 0,
    scrollTo: (y, smooth) => { writes.push({ y, smooth: !!smooth }); top = Math.max(0, Math.min(y, height - H)); },
  };
  const vw = Object.assign(Object.create(VirtualWindow.prototype), {
    frame, recentWrites: [], wrote: null, lastWrite: null, padDebt: 0, offsetOf: () => base,
  });
  const hold = { source: "anchor", key: "b298", index: 595, top: 130, commanded: true };
  assert.equal(vw.place(hold), true);
  assert.deepEqual(writes, [{ y: 1600, smooth: false }], "a landing line past the end is written as the end, never past it (#s767)");
  assert.ok(Math.abs(vw.lastWrite.got - vw.lastWrite.want) > 1, "…and the record says the page kept less than asked, so I7 does not read the held anchor as displaced");
  for (let i = 0; i < 2; i++) assert.equal(vw.place(hold), true);
  assert.equal(writes.length, 1, "a hold the end keeps short of its line writes nothing in the transactions after (#s767)");
  vw.lastWrite = { want: 1600, got: 1600 };
  vw.place(hold);
  assert.equal(writes.length, 1);
  assert.ok(Math.abs(vw.lastWrite.got - vw.lastWrite.want) > 1, "…and a place that writes nothing there still says so, over an earlier write that was kept whole");
  // The page grows below: the hold reaches its line.
  height = 3000;
  vw.place(hold);
  assert.deepEqual(writes.at(-1), { y: 2413, smooth: false }, "once the page holds the line, the hold is written to it");
  assert.equal(vw.lastWrite.got, vw.lastWrite.want, "…a write kept whole, which I7 checks");
  // Smooth: the same bound, and the range collapses there.
  vw.wrote = null; base = 5000;
  vw.place(hold, 0, true);
  assert.deepEqual(writes.at(-1), { y: 2600, smooth: true }, "a smooth write goes only as far as the end too");
  assert.equal(vw.wrote.to, 2600);
  // And never above the top.
  vw.wrote = null; base = -50; top = 300;
  vw.place(hold);
  assert.deepEqual(writes.at(-1), { y: 0, smooth: false }, "…nor above the top");
  assert.ok(writes.every(w => w.y >= 0 && w.y <= Math.max(0, 3000 - H)), `no write past either end: ${JSON.stringify(writes)}`);
  // A glide's correction goes into the top pad, not the offset. On the end the browser has just pulled
  // the reader onto, the pad gives only what the end allows: more made the page shorter than their
  // offset, the browser pulled it again, and the placement passed for one kept whole (#s1387).
  const inGlide = (pulledNow, base, high) => {
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { ...frame, scrollTop: () => 1600, scrollHeight: () => high }, recentWrites: [], wrote: null, lastWrite: { want: 900, got: 900 },
      padDebt: 0, debtAhead: 0, prefix: [0, 500], lo: 1, pulledNow, offsetOf: () => base, contentTop: () => 0, updatePads: () => {}, absorbCorrections: () => true,
    });
    const before = writes.length;
    assert.equal(vw.place({ source: "anchor", key: "b298", index: 595, top: 130 }), true);
    assert.equal(writes.length, before, "no write in a glide");
    return [vw.padDebt, Math.abs(vw.lastWrite.got - vw.lastWrite.want) <= 1];
  };
  assert.deepEqual(inGlide(true, 1630, 2000), [0, false], "a glide pulled onto the end gives nothing there, and I7 doesn't read the row as displaced (#s1387)");
  assert.deepEqual(inGlide(true, 1630, 2020), [20, false], "…it gives as much as the page has below the view");
  assert.deepEqual(inGlide(true, 1630, 2030), [30, true], "…the whole shift where the page holds it, which I7 checks");
  assert.deepEqual(inGlide(true, 1570, 2000), [-30, true], "…and takes a shift the other way whole");
  assert.deepEqual(inGlide(false, 1630, 2000), [30, true], "a view a finger stretched past the end keeps its rows: the whole shift, as before (#s767)");
  // An end the browser settles a pixel short of the write (iOS kept 178288 of 178289, #s767) is its
  // own rounding: the hold standing there writes nothing more, where every transaction wrote it again.
  {
    const asked = [];
    let at = 0;
    const settles = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => at, scrollHeight: () => 2000, clientHeight: () => 400, viewportTop: () => 0,
        scrollTo: y => { asked.push(y); at = Math.min(y, 1599); } },
      recentWrites: [], wrote: null, lastWrite: null, padDebt: 0, offsetOf: () => 2413,
    });
    for (let i = 0; i < 3; i++) settles.place(hold);
    assert.deepEqual(asked, [1600], "a clamped end the browser kept a pixel short of is written once (#s767)");
    assert.ok(Math.abs(settles.lastWrite.got - settles.lastWrite.want) > 1, "…and the record still says less than asked was kept");
    settles.offsetOf = () => 1200;
    settles.place(hold);
    assert.deepEqual(asked, [1600, 1200], "…while a hold within reach is written to its line as ever");
    at = 1201;
    settles.place(hold);
    assert.deepEqual(asked, [1600, 1200, 1200], "…to the pixel");
    // The top, 0, is exact: a hold above it is written there from a pixel down.
    settles.offsetOf = () => -50; at = 1;
    settles.place(hold);
    assert.deepEqual(asked, [1600, 1200, 1200, 0], "…and so is the top end, which no browser rounds");
    // Held a fraction past the end, a record kept whole before the browser settled is replaced, or
    // I7 would measure the anchor against an offset the browser no longer holds.
    settles.offsetOf = () => 1600.6; at = 1599; settles.wrote = 1599; settles.recentWrites = [];
    settles.lastWrite = { want: 1600.6, got: 1600 };
    settles.place(hold);
    assert.equal(asked.length, 4, "a fraction past the end settled a pixel short writes nothing");
    assert.deepEqual(settles.lastWrite, { want: 1600.6, got: 1599 }, "…and says where the browser let the offset stay");
  }
  // A hold outlives an offset the reader did not move (#s767): measured on iOS 27, the step's write at
  // the end came back a pixel up in an event the engine took as its own, and the next transaction
  // read `P` again from the offset, onto the item above the hit, whose rewrite then carried the hit
  // off the screen. Only the reader's signal releases it (`releaseHold`).
  {
    let at = 178288, read = 0;
    const kept = { source: "anchor", key: "b298", index: 595, top: 130, at: 178289, commanded: true };
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      following: false, count: 600, dragging: false, wasHidden: false, wrote: 178289, position: kept,
      laidOut: () => true, readTop: () => at, contentTop: () => 40, anchorResolves: p => p.key === "b298",
      captureDomAnchor: () => { read++; return { source: "anchor", key: "t298", index: 594, top: -40, at }; },
    });
    assert.equal(vw.positionFor({}), kept, "a held position stands where the offset moved without the reader (#s767)");
    assert.equal(read, 0, "…and is not read again from what is on screen");
    vw.anchorResolves = () => false;
    assert.notEqual(vw.positionFor({}), kept, "a held anchor that no longer resolves is read again, as before");
    vw.position = kept; vw.anchorResolves = p => p.key === "b298"; at = 178249;
    assert.equal(vw.positionFor({}).key, "t298", "…and so is one whose offset moved further than the engine's own echo, a move no event told of yet");
    vw.position = kept; at = 178288; vw.releaseHold();
    assert.equal(vw.positionFor({}).key, "t298", "…and one the reader's move released");
    assert.equal(read, 3);
  }
  // The engine bounds its writes by the frame's own answer where it gives one.
  {
    const asked = [];
    let at = 0;
    const own = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => at, scrollHeight: () => 2000, clientHeight: () => 400, viewportTop: () => 0, maxTop: () => 1591,
        scrollTo: y => { asked.push(y); at = y; } },
      recentWrites: [], wrote: null, lastWrite: null, padDebt: 0, offsetOf: () => 1800,
    });
    own.place(hold);
    assert.deepEqual(asked, [1591], "the frame's furthest offset bounds the write, not `scrollHeight - clientHeight` (#s767)");
  }
  // iOS scrolls the document by `innerHeight`, measured on iOS 27 at each hold: zoomed out below 1
  // (a page wider than the phone pinched back) 723 where the box is 714; zoomed in 237 where it is
  // 292; the keyboard up sideways 223 (its visual viewport 3); and with Safari's bars collapsed, 754
  // where the box is 714 upright, 402 where it is 292 sideways (iPhone 17 Pro, #s987). A desktop's
  // `innerHeight` holds a horizontal scrollbar the box does not, and Chrome's visual viewport does not
  // (on the build box: box 742, visual viewport 742, `innerHeight` 757, the end the box's), so a
  // visual viewport taller than the box is the window's own height. Where a scrollbar takes room (the
  // window wider than the box, `bars` below) the box decides at scale 1 whatever the visual viewport
  // says: a browser whose visual viewport held the scrollbar (a review's worry, #s767, unmeasured)
  // would otherwise end the document a scrollbar short. The box's height stays the frame's
  // `clientHeight`; the end the verdicts read is the nearer of the two (`endTop`, below).
  const savedDocument = globalThis.document, savedWindow = globalThis.window;
  try {
    const page = { clientHeight: 714, clientWidth: 402, scrollHeight: 179024, scrollTop: 178301 };
    globalThis.document = { scrollingElement: page, documentElement: page };
    for (const [box, seen, scale, inner, by, what, bars = false] of [
      [714, 722.67, 0.988, 723, 723, "iOS zoomed out below 1"],
      [714, 722.67, 0.988, 723, 723, "iOS zoomed out below 1, its window wider than the box", true],
      [292, 237, 1.231, 237, 237, "iOS zoomed in"],
      [292, 3, 1.231, 223, 223, "iOS with the keyboard up, sideways"],
      [714, 754, 1, 754, 754, "iOS with Safari's bars collapsed, upright (#s987)"],
      [292, 402, 1, 402, 402, "iOS with Safari's bars collapsed, sideways (#s987)"],
      [714, 714, 1, 714, 714, "iOS with Safari's bars shown"],
      [714, 714, 1, 714, 714, "a desktop", true],
      [714, 714, 1, 729, 714, "a desktop with a horizontal scrollbar", true],
      [742, 742, 1, 757, 742, "Chrome with a horizontal scrollbar, measured (#s987)", true],
      [714, 729, 1, 729, 714, "a visual viewport that holds the scrollbar where scrollbars take room", true],
      [714, 714.6, 0.999, 715, 714, "a fraction over the box"],
      [714, null, 1, 714, 714, "no visual viewport"],
      [714, 714, 1, 0, 714, "no innerHeight"],
      // Safari's fast pinch out (#s1028, the #s1032 walk): it overshoots below 1 for a quarter second
      // with `scale` held at 1, the visual viewport and `innerHeight` 986 where the box is 714, and the
      // window wider in proportion (402 x 986 / 714). Wider than any scrollbar, it is zoomed out.
      [714, 986, 1, 986, 986, "iOS's fast pinch out overshooting below 1, its scale held at 1 (#s1028)", 555],
      // …while one barely overshooting (749, the window 422) reads as a scrollbar's room, as before
      // the change: the box's end, about 43px from the visual viewport's at most, if the offset kept
      // the view's bottom on the document's end (the walk's let-go did not: 804 above it, not 986).
      [714, 749, 1, 749, 714, "iOS's pinch out overshooting by under a scrollbar's width", 422],
      // …and the threshold pinned from above: a window 28px wider than its box is zoomed out.
      [714, 760, 1, 760, 760, "iOS's pinch out overshooting by just over a scrollbar's width", 430],
    ]) {
      page.clientHeight = box;
      const width = typeof bars === "number" ? bars : bars ? 417 : 402;
      globalThis.window = Object.assign({ innerHeight: inner, innerWidth: width }, seen == null ? {} : { visualViewport: { height: seen, scale } });
      assert.equal(documentFrame().maxTop(), 179024 - by, `the document's furthest offset, ${what} (#s767)`);
      assert.equal(documentFrame().clientHeight(), box, `…and its height is its box's, ${what}`);
      assert.equal(documentFrame().zoomedIn(), seen != null && scale > 1.001, `…and it is zoomed in only where the visual viewport's scale is over 1, ${what} (#s995)`);
    }
  } finally {
    globalThis.document = savedDocument;
    globalThis.window = savedWindow;
  }
  console.log("#s767 a write never goes past the end cases passed");
  // The end the verdicts read (#s987), on the iPhone's numbers: the bars collapsed upright, the
  // document 71141 tall, the box 714, the window 754. The jump wrote the box's end, 70427; iOS stopped
  // at 70387, its own, and the engine read a gap of 40 there, so the page stopped following and
  // offered the jump again. Sideways, 45815 tall, 292 against 402: a gap of 110.
  for (const [sh, box, inner, what] of [[71141, 714, 754, "upright"], [45815, 292, 402, "sideways"]]) {
    let at = sh - inner;
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => at, scrollHeight: () => sh, clientHeight: () => box, viewportTop: () => 0, maxTop: () => sh - inner },
    });
    assert.equal(vw.gapToBottom(), 0, `at the true end the gap is none, ${what} (#s987)`);
    assert.equal(vw.offsetOf({ source: "tail" }), sh - inner, `…and the tail is placed there, not at the box's end, ${what}`);
    assert.equal(vw.endTop(), sh - inner, `…which is the end the verdicts read, ${what}`);
    at = sh - inner - 30;
    assert.equal(vw.gapToBottom(), 30, `above it the gap is the distance to it, ${what}`);
  }
  // With the keyboard up the frame's end lies past the box's (#s767: sideways, 223 against 292), and
  // the box's end still decides, as it did: there `innerHeight` follows the finger (714, 640, 464,
  // 279 in one drag of the #s989 walk), and the walk found following there whole. Zoomed in, the
  // furthest end decides (#s995, below).
  {
    const at = 179024 - 292;
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => at, scrollHeight: () => 179024, clientHeight: () => 292, viewportTop: () => 0, maxTop: () => 179024 - 223, zoomedIn: () => false },
    });
    assert.equal(vw.gapToBottom(), 0, "at the box's end the gap is none, as before, iOS with the keyboard up");
    assert.equal(vw.offsetOf({ source: "tail" }), 179024 - 292, "…and the tail is the box's end, as before, iOS with the keyboard up");
  }
  // #s995: zoomed in, the end is the furthest the offset can go, where the reader who dragged there
  // sees the document's end. Measured on an iPhone 17 Pro (the #s989 walk's case b, run fz3-p1):
  // scale 3.714, the visual viewport 203 tall against the box's 714, the document 59520 tall. A finger
  // took the reader to 59317, 511 past the box's end, and acquired the end there; two turns added 442,
  // the tail wrote the box's end, 59248, and the view sat 511 short of the document's end, the records
  // that arrived below it. Read against the furthest end the reader at it reads no gap, and the tail
  // carries them on by what arrived.
  {
    let sh = 59520, at = 59317;
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => at, scrollHeight: () => sh, clientHeight: () => 714, viewportTop: () => 0, maxTop: () => sh - 203, zoomedIn: () => true },
    });
    assert.equal(vw.endTop(), 59317, "zoomed in, the end is the furthest the offset can go, not the box's (#s995)");
    assert.equal(vw.gapToBottom(), 0, "…so the reader who dragged to it reads no gap there");
    sh += 442;
    assert.equal(vw.offsetOf({ source: "tail" }), 59759, "…and two turns later the tail is the document's end, a move of what arrived (442), not the box's end 511 short of it");
    at = 59759 - 200;
    assert.equal(vw.gapToBottom(), 200, "…and above it the gap is the distance to it");
  }
  // An element frame's end is its box's, as it was; a page shorter than its box reads below zero, as it did.
  {
    let sh = 2000;
    const vw = Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => 0, scrollHeight: () => sh, clientHeight: () => 400, viewportTop: () => 0, maxTop: () => Math.max(0, sh - 400) },
    });
    assert.equal(vw.gapToBottom(), 1600, "an element's gap is its box's, as before");
    sh = 300;
    assert.equal(vw.gapToBottom(), -100, "…and a page shorter than its box reads below zero, as before");
    assert.equal(vw.offsetOf({ source: "tail" }), 0, "…its tail at the top");
  }
  console.log("#s987 the end the verdicts read cases passed");
}

// #132 steps 3-4: the reader owns the position while they are moving it, and a width change
// re-guesses the remembered heights rather than discarding them.
{
  const src = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const vpSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(src, /inputOwnsPosition\(\) \{\s*\n\s*return this\.dragging \|\| performance\.now\(\) - this\.lastUserInput < this\.userIntentMs;/, "a held thumb and a travelling fling own the position");
  // #s947: so does a touch glide, on a page that asked the engine for one, as both pages do since
  // #s984; the glide's still test asks the input half alone, or it would wait on itself.
  assert.match(src, /readerOwnsPosition\(\) \{\n(?:    \/\/.*\n)*    return this\.inputOwnsPosition\(\) \|\| this\.gliding\(\);/, "…and a glide where the page asked for it");
  // #s1131: a glide is a finger's, or a wheel's where its writes are lost, on a page that asked.
  {
    const glide = fields => VirtualWindow.prototype.gliding.call(Object.assign({ glides: true, touchGlide: false, wheelGlide: false }, fields));
    assert.equal(glide({ touchGlide: true }), true, "a finger's glide is a glide");
    assert.equal(glide({ wheelGlide: true }), true, "…and so is a wheel's in WebKit (#s1131)");
    assert.equal(glide({}), false, "…and neither is none");
    assert.equal(glide({ glides: false, touchGlide: true, wheelGlide: true }), false, "…on a page that asked for no glide, none is");
    for (const call of ["return this.gliding();", "if (this.gliding()) return true;", "if (this.gliding()) return;", "&& this.gliding() &&"]) {
      assert.ok(src.includes(call), `every reader of the glide asks gliding(): ${call}`);
    }
    assert.doesNotMatch(src, /this\.glides && this\.touchGlide/, "…and none asks about the finger's alone");
    // WebKit loses a write under a wheel; Chrome (and what is taken as it) keeps it.
    const ua = {
      chrome: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36",
      edge: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36 Edg/152.0.0.0",
      android: "Mozilla/5.0 (Linux; Android 15) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Mobile Safari/537.36",
      firefox: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15.7; rv:150.0) Gecko/20100101 Firefox/150.0",
      safari: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
      webView: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
      ipad: "Mozilla/5.0 (iPad; CPU OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
      chromeOnIos: "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/152.0.0.0 Mobile/15E148 Safari/604.1",
      firefoxOnIos: "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/150.0 Mobile/15E148 Safari/605.1.15",
      edgeOnIos: "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 EdgiOS/152.0.0.0 Mobile/15E148 Safari/605.1.15",
      // The browser suite's own: every Chrome case leans on this one keeping its writes.
      headless: "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/152.0.0.0 Safari/537.36",
    };
    for (const name of ["chrome", "edge", "android", "firefox", "headless"]) assert.equal(wheelKeepsWrites(ua[name]), true, `${name} keeps a write under a wheel`);
    for (const name of ["safari", "webView", "ipad", "chromeOnIos", "firefoxOnIos", "edgeOnIos"]) assert.equal(wheelKeepsWrites(ua[name]), false, `${name} is WebKit's and loses it (#s1131)`);
    assert.equal(wheelKeepsWrites(undefined), true, "…and with no user agent to read, the engine writes as it always has");
    // A wheel on what the frame scrolls starts the glide only where its writes are lost, and its
    // end settles the debt and runs what waited for rest, as a finger's does.
    assert.match(src, /this\.wheelGlides = this\.glides && !wheelKeepsWrites\(/, "the wheel glides only on a page that asked for glides, in WebKit");
    assert.match(src, /this\.frame\.on\("wheel", event => \{\n      this\.touchGlide = false;\n      if \(!this\.wheelGlides \|\| this\.wheelGlide \|\| !this\.glidesFrom\(event\.target\)\) return;\n      this\.wheelGlide = true;\n      this\.whenStill\(\(\) => \{ this\.wheelGlide = false; this\.settleDebt\(\); this\.rest\(\); \}\);/, "…where it begins on what the frame scrolls, and ends as a finger's glide does");
  }
  assert.match(src, /readerMoving\(\) \{\n    return this\.touching > 0 \|\| this\.inputOwnsPosition\(\) \|\|/, "…while the glide's own still test asks only the input");
  // #s984: the app shell asks the engine for its glide, a finger counting only where it landed in
  // the transcript: its own copy counted every finger on the glass, so a thumb resting on the
  // session list held a glide the transcript's finger had begun. It keeps no copy of its own.
  assert.match(vpSrc, /\n        touchGlide: target => target instanceof Node && scroller\.contains\(target\),\n/, "the app shell asks the engine for its glide, a finger counting where it landed in the transcript");
  assert.doesNotMatch(vpSrc, /touches\.length|addEventListener\("touch|readerMoving\(\) \{|whenStill\(fn\) \{|checkStill\(\) \{|absorbCorrections\(\) \{/, "…and keeps no copy of the glide of its own");
  {
    // A session gone mid-glide takes its heading with it (`glideEdge`, #s961), which only the
    // glide's own end forgets (`settleDebt`): kept, the next session's first glide measured its first
    // heading from the old session's offset (#s984, from the review of #s978).
    const gone = { stillTimer: 0, stillWaiters: [() => {}], touchGlide: true, wheelGlide: true, padDebt: 12, glideEdge: { far: 900, heading: 1 }, topWaits: true, measuredNow: new Set(["process:b10"]) };
    Viewport.prototype.cancelStill.call(gone);
    assert.deepEqual([gone.stillWaiters.length, gone.touchGlide, gone.wheelGlide, gone.padDebt, gone.glideEdge], [0, false, false, 0, null], "a session gone mid-glide, a finger's or a wheel's (#s1131), leaves no waiter, no glide, no debt and no heading behind");
    assert.deepEqual([gone.topWaits, gone.measuredNow.size], [false, 0], "…nor a wait to measure its first rows, which would be the last the page began, nor what it knew of them (#s1361)");
  }
  // #s955: on the classic page the frame is the window, which hears a finger on the turn list, the
  // task panel's list, a menu or the image view too, each of which takes the pan for itself: only a
  // finger that pans the document starts a glide.
  assert.match(src, /this\.frame\.on\("touchmove", event => \{\n      if \(this\.touchGlide \|\| !this\.glidesFrom\(event\.target\)\) return;/, "a move starts a glide only where the page's test of its target says so");
  const exportSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportSrc, /\n    touchGlide: pansDocument,\n/, "…and the classic page's test is whether the pan moves the document (pansDocument)");
  // The review of 214be0be: as columns of the page the side list and the task panel are no scroll
  // boxes, so only their lists, the menus while they overflow and the image view's stage are left out
  // (a drag on the side list's usage lines pans the document, and hopped 8 of 60 times without it).
  // Under #s957 a phone's side list is a fixed layer that scrolls as a whole, its turn list inside
  // not at all, so the test walks out to the first box that really scrolls, the layer included.
  assert.match(exportSrc, /var PAN_BOXES = "#turnlist, #sidebar, #taskpanel \.tasks, #toolmenu, #agentmenu, #taskmenu, #artifactmenu";\n\s*function pansDocument\(t\) \{\n\s*if \(!\(t instanceof Element\)\) return true;\n\s*if \(t\.closest\("\.lb-stage"\)\) return false;\n\s*for \(var box = t\.closest\(PAN_BOXES\); box; box = box\.parentElement && box\.parentElement\.closest\(PAN_BOXES\)\) \{\n\s*var o = getComputedStyle\(box\)\.overflowY;\n\s*if \(\(o === "auto" \|\| o === "scroll"\) && box\.scrollHeight > box\.clientHeight\) return false;\n\s*\}\n\s*return true;\n\s*\}/, "…left out only for the boxes that scroll, while they have more to show, and the image view");
  // #s955: one pair of still timings for both pages' glides, the engine's, since #s984 read by the
  // engine's glide alone.
  assert.doesNotMatch(vpSrc, /STILL_MS|STILL_READ_MS/, "the app shell keeps no still timings of its own");
  assert.match(src, /if \(this\.tailWaits\(options\)\) \{ this\.defer\("tail"\); this\.trace\("tail:deferred", \{\}\); return "deferred"; \}/, "…so a placement on the TAIL waits for them to rest (#165), and for the event of a move a transaction met unheard (#s481) — an anchor or a model position is written at once, since #196 stage 2: the correction it carries is the engine's own displacement, computed where the reader is now, and withholding it IS the displacement (#180)");
  assert.match(src, /rest\(\) \{\n    if \(this\.dragging\) return;[^\n]*\n    if \(this\.readerOwnsPosition\(\)\) \{ this\.armRest\(\); return; \}/, "…and the one timer re-arms while they are still moving");
  assert.match(src, /this\.dragging = false;\n(?:\s*\/\/.*\n)*\s*this\.updateWindow\(\);/, "a drag ends in the model's own reset — the offset names a record, not the position from before the drag");
  assert.match(src, /const ratio = this\.lastWidth && width \? this\.lastWidth \/ width : 0;/, "a width change has a ratio…");
  assert.match(src, /if \(did === "scale"\) \{ this\.scaleHeights\(ratio\); this\.scaleGuesses\(ratio\); \} else if \(did === "clear"\) \{ this\.clearHeights\(\); this\.resetGuesses\(\); \}/, "…and scales the remembered heights and the learned means; anything else still relearns them — as the mutation step of the remeasure transaction (#196 stage 2)");
  // #s513: under the step a ratio is no evidence of a width change (a font at an unchanged width reads
  // 1, and so does a window edge dragged a few pixels), so the caller says what changed. Only the
  // width (a resize, a column's own observer, the pane's layout): scaled by any ratio, kept at 1. A
  // change of content or type (a filter, a text size): relearned under the step, as before.
  assert.match(src, /const WIDTH_STEP = 0\.01;/, "the step is the engine's one constant");
  {
    // The decision itself, run over a table rather than read as text.
    const line = src.match(/\n    const did = (.+);\n/);
    assert.ok(line, "remeasure decides what to do in one line");
    const decide = new Function("ratio", "options", "WIDTH_STEP", `return ${line[1]};`);
    for (const [ratio, widthOnly, want, why] of [
      [0, false, "clear", "no width to compare"],
      [0, true, "clear", "no width to compare, even for a resize"],
      [1, false, "clear", "a text size at an unchanged width"],
      [1.004, false, "clear", "a filter that opened folds as the column moved a little"],
      [1, true, "width", "a resize of the height alone keeps every height"],
      [1.004, true, "scale", "a resize under the step scales"],
      [0.997, true, "scale", "a slow drag's step scales"],
      [1.02, false, "scale", "past the step any remeasure scales"],
      [0.98, true, "scale", "past the step a resize scales"],
    ]) assert.equal(decide(ratio, { widthOnly }, 0.01), want, `${why} (ratio ${ratio}, widthOnly ${widthOnly})`);
  }
  assert.match(src, /fields: \{ ratio: Math\.round\(ratio \* 1e6\) \/ 1e6, did \},/, "the history says what was done, its ratio exact enough for a drag's product");
  {
    const classicSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
    const viewSrc = readFileSync(new URL("../src/codex-ui/session-view.js", import.meta.url), "utf8");
    assert.match(classicSrc, /return !!w && !!vw\.lastWidth && Math\.abs\(w - vw\.lastWidth\) >= 1;\n/, "the classic page's column observer has no step of its own");
    assert.match(classicSrc, /widthTask = setTimeout\(function \(\) \{\n        widthTask = 0;\n        if \(widthMoved\(\)\) vw\.remeasure\(\{ widthOnly: true \}\);\n      \}, 0\);/, "and it is width-only, a task after the observer's report (#s1364)");
    assert.doesNotMatch(classicSrc, /> 0\.01/, "the classic page keeps no copy of the engine's step");
    assert.match(viewSrc, /paneLaidOutWidth = width;\n(?:  \/\/.*\n)*  viewport\.remeasure\(\{ widthOnly: true \}\);\n\};/, "the pane's layout is width-only");
    assert.match(viewSrc, /if \(layoutChanged\) \{ viewport\.remeasure\(\{ reflow \}\); paneLaidOutWidth = laidOutWidth\(\); \}/, "a reading change is not: its text size relearns the heights (and a wrap or size step holds what was in sight, #s985)");
    assert.equal((viewSrc.match(/remeasure\(\{ widthOnly: true \}\)/g) || []).length, 1, "nothing else in the view remeasures width-only, the tool filter included");
  }
  assert.match(vpSrc, /this\.state\.heights\.set\(key, Math\.max\(ESTIMATE, height \* ratio\)\)/, "…never under the floor an estimate must be (rule 5)");
  console.log("#132 steps 3-4 cases passed");
}

// #174 P1 — THE TWO TOTALITY CHECKS, one per surface. Both quantify over a kind vocabulary
// DERIVED from the engine's `BlockKind` (read out of its Rust source right here), never typed
// into this file: an audit whose coverage depends on someone remembering to add a rendering
// inherits the very omission it is auditing for. `BlockKind` has 16 variants and `html()` maps
// `ToolResult` and `Tool` both to "tool", so the record stream carries exactly 15 kind strings.
//
// The two checks differ because the two pages FAIL differently, which is what makes them worth
// having: the app shell dispatches on the kind, so a kind it does not know lands in the
// "fallback" renderer and draws raw JSON; the classic page's dispatch is total by construction
// ("Everything else is a fold"), but its enumeration did not disappear — it MOVED INTO CSS,
// where a missing entry renders and looks wrong. A check that reads one layer finds one bug.
{
  const modelRs = readFileSync(new URL("../../claude-replay-engine/src/model.rs", import.meta.url), "utf8");
  const enumAt = modelRs.indexOf("pub enum BlockKind {");
  assert.ok(enumAt > 0, "the engine must still declare BlockKind — the whole derivation hangs on it");
  const enumBody = modelRs.slice(enumAt, modelRs.indexOf("\n}", enumAt));
  const variants = enumBody.split("\n").slice(1).map(line => line.trim()).filter(line => /^[A-Z][A-Za-z]*,$/.test(line)).map(line => line.slice(0, -1));
  assert.ok(variants.length >= 16, `the BlockKind parse found ${variants.length} variants — the derivation went vacuous`);

  const htmlAt = modelRs.indexOf("pub fn html(self)");
  const htmlBody = modelRs.slice(htmlAt, modelRs.indexOf("\n    }", htmlAt));
  const arms = [...htmlBody.matchAll(/([A-Z][A-Za-z]*) => "([a-z]+)"/g)];
  assert.deepEqual(arms.map(arm => arm[1]), variants, "BlockKind::html must answer for every variant, in order");
  const kinds = [...new Set(arms.map(arm => arm[2]))];
  assert.equal(kinds.length, 17, `the wire vocabulary is seventeen kinds: ${kinds.join(" ")}`);

  // ── the app shell: no emitted kind may reach the "fallback" renderer ────────────────────
  // Its dispatch is ten explicit branches and a hand-written Set, and a Set lookup cannot fail
  // loudly — so nothing but this check stands between a new BlockKind and a record drawn as
  // raw JSON.
  const NO_SUCH_KIND = "__audit_no_such_kind";
  for (const kind of kinds) {
    const view = viewRecord({ t: "block", kind, id: `audit-${kind}`, head: {}, body: [] });
    assert.notEqual(view.renderer, "fallback", `the app shell has no renderer for a "${kind}" record — viewRecord drops it in fallback, which draws its JSON`);
    // …and the kinds that legitimately carry no `renderer` are the prose views, not an
    // accident: without this, `renderer !== "fallback"` passes vacuously for them.
    assert.ok(view.renderer || view.t === "user" || view.t === "assistant", `a "${kind}" record with no renderer must be one of the two prose views, not an unnamed shape`);
  }
  // The negative control — without it the loop above says nothing about the check itself.
  assert.equal(viewRecord({ t: "block", kind: NO_SUCH_KIND, id: "audit-none", head: {}, body: [] }).renderer, "fallback", "an unknown kind must still fall back — that is what makes the check falsifiable");

  // The shell's own hand-written kind set may not name a kind the emitter cannot produce: the
  // same drift pointing the other way, a dead entry nobody can reach. (`processKinds`, a Set of
  // eighteen strings that was unreachable in both directions, was deleted for #174.)
  const viewModel = readFileSync(new URL("../../claude-monitor/src/codex-ui/view-model.js", import.meta.url), "utf8");
  const toolKinds = [...(viewModel.match(/const toolKinds = new Set\(\[([^\]]*)\]\)/) || [, ""])[1].matchAll(/"([a-z_]+)"/g)].map(match => match[1]);
  assert.ok(toolKinds.length >= 1, "the toolKinds parse matched nothing — the derivation went vacuous");
  for (const kind of toolKinds) assert.ok(kinds.includes(kind), `view-model.js routes "${kind}" as a tool, but BlockKind::html never emits it`);

  // ── the classic page: every kind is a special case or a data-kind the CSS selects on ─────
  const exportJs = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const exportCss = readFileSync(new URL("../../claude-replay-html/src/html/export.css", import.meta.url), "utf8");
  const foldGuard = exportJs.match(/function isFoldRec\(b\) \{\s*return !\(([^)]*)\);/);
  assert.ok(foldGuard, "isFoldRec is the classic page's statement of which kinds are NOT folds");
  const special = [...foldGuard[1].matchAll(/b\.kind === "([a-z]+)"/g)].map(match => match[1]);
  assert.equal(special.length, 5, `the five always-open cards: ${special.join(" ")}`);
  // renderBlock's own guards are a second copy of that list; they may not drift apart.
  const guards = [...exportJs.slice(exportJs.indexOf("function renderBlock(b) {")).matchAll(/if \(b\.kind === "([a-z]+)"\)/g)].map(match => match[1]);
  assert.deepEqual([...guards].sort(), [...special].sort(), "renderBlock's special cases and isFoldRec's exclusions are the same set");
  // Attribute-PRESENCE selectors (`.fold[data-kind]`) style every fold and say nothing about a
  // kind, so only a selector carrying the VALUE counts as the page having an opinion.
  const styled = new Set([...exportCss.matchAll(/\[data-kind="([a-z]+)"\]/g)].map(match => match[1]));
  // A floor against a regex that silently matches nothing (which would make the loop below
  // vacuously true) — deliberately not a count of the enumeration, which is what the loop is for.
  assert.ok(styled.size >= 1, "the export.css data-kind parse matched nothing — the derivation went vacuous");
  for (const kind of kinds) {
    assert.ok(special.includes(kind) || styled.has(kind), `the classic page draws a "${kind}" record as a generic fold that export.css never selects on — it renders, and it looks wrong`);
  }
  assert.ok(!special.includes(NO_SUCH_KIND) && !styled.has(NO_SUCH_KIND), "the negative control must be neither special-cased nor styled");
  for (const kind of styled) assert.ok(kinds.includes(kind), `export.css styles [data-kind="${kind}"], which BlockKind::html never emits — a dead rule`);

  // ── the PART axis, the same property one level down ──────────────────────────────────────
  // The record stream's other closed set: what a record's body carries. There is ONE part
  // vocabulary — the emitter writes it, and both pages read it — so the honest check is a
  // three-way equality, each side scanned anchored on its own dispatch key. (Anchoring is the
  // point: an unanchored grep once "found" `cap`/`items`/`rows`, which are FIELDS of a part,
  // and `search`/`truncate`/`wrap`, which are CSS classes, and invented a discrepancy.)
  // Asymmetry worth knowing when this ever fails: `partsHtml` ends in a loud `renderer-fallback`
  // "unknown part" box, while `renderPart` has no terminal arm at all — a part only one side
  // knows is drawn wrong on the shell and SILENTLY DROPPED on the classic page.
  const emitterRs = readFileSync(new URL("../../claude-replay-html/src/html_export/mod.rs", import.meta.url), "utf8");
  const emitted = [...new Set([...emitterRs.matchAll(/"p"\s*:\s*"([a-z]+)"/g)].map(match => match[1]))].sort();
  assert.ok(emitted.length >= 1, "the emitter's part-key scan matched nothing — the derivation went vacuous");
  const renderPart = exportJs.slice(exportJs.indexOf("function renderPart(p, into) {"));
  const classicParts = [...new Set([...renderPart.slice(0, renderPart.indexOf("\n  }")).matchAll(/p\.p === "([a-z]+)"/g)].map(match => match[1]))].sort();
  const partsHtml = viewModel.slice(viewModel.indexOf("export function partsHtml("));
  const shellParts = [...new Set([...partsHtml.slice(0, partsHtml.indexOf("\n}")).matchAll(/part\.p === "([a-z]+)"/g)].map(match => match[1]))].sort();
  assert.deepEqual(classicParts, emitted, "the classic page must render every body part the emitter writes, and no phantom");
  assert.deepEqual(shellParts, emitted, "…and so must the app shell — one part vocabulary, not two");

  console.log(`#174 P1 totality: ${kinds.length} emitted kinds x ${emitted.length} body parts, one vocabulary, both surfaces total`);
}

// ── #184: the estimate is learned, not a constant floor ─────────────────────────────────────
// The arithmetic is pure, so it is checked here rather than in a browser. What a browser case
// cannot show and this can: the two guards, which are the whole difference between a mean that
// helps and one that is worse than the floor it replaced.
{
  const floor = 30;

  // Nothing learned: the floor. And still the floor at one sample short of the threshold — one
  // record must never be allowed to set the page's idea of a height.
  const cold = new HeightGuess(floor, 8);
  assert.equal(cold.value(), floor, "with no samples the guess IS the floor");
  for (let i = 0; i < 7; i++) cold.learn(200);
  assert.equal(cold.value(), floor, "seven samples is not enough — the floor stands until minSamples");
  cold.learn(200);
  assert.equal(cold.value(), 200, "…and at minSamples the mean takes over");

  // A height at or under the floor is not a sample: it is the floor itself, or an element the
  // layout has not reached. Counting those would drag every page back toward 30.
  const unlaid = new HeightGuess(floor, 2);
  unlaid.learn(0);
  unlaid.learn(floor);
  assert.equal(unlaid.count, 0, "a zero or floor-sized measurement teaches nothing");

  // The outlier guard: one enormous record is CLAMPED, not dropped. Dropping it biases the mean
  // low, which is the very rule this replaces.
  const spike = new HeightGuess(floor, 4, 4);
  for (let i = 0; i < 4; i++) spike.learn(100);
  spike.learn(100000);
  assert.equal(spike.count, 5, "the outlier still counts as a sample — dropping it biases the mean low");
  assert.equal(spike.value(), (400 + 400) / 5, "…but contributes at most `outlier` x the running mean");

  // The mean is right about a RUN even where it is wrong about each record, which is the property
  // that matters: what a mounted window costs the sums is a sum.
  const mixed = new HeightGuess(floor, 4);
  for (let i = 0; i < 4; i++) { mixed.learn(78); mixed.learn(184); }
  assert.equal(Math.round(mixed.value() * 2), 78 + 184, "a prompt guessed high and its answer low leave the pair exact");

  // A width change re-guesses what was learned, as #132 step 4 does for measured heights.
  const narrowed = new HeightGuess(floor, 2);
  narrowed.learn(100);
  narrowed.learn(300);
  narrowed.scale(2);
  assert.equal(narrowed.value(), 400, "a width change scales the learned mean");
  narrowed.reset();
  assert.equal(narrowed.value(), floor, "…and a reset drops back to the floor");

  // The floor is a real lower bound: a page whose records are all tiny must not guess UNDER it.
  const tiny = new HeightGuess(floor, 2);
  tiny.learn(31);
  tiny.learn(32);
  assert.ok(tiny.value() >= floor, "the mean never goes under the floor");

  // Both pages have to actually use it, or the arithmetic above is decoration.
  const engineSrc = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const exportSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const viewportSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(engineSrc, /return this\.heightFor\(index\) \|\| this\.estimateAt\(index\);/, "an unmeasured item still falls through to the estimate");
  assert.match(engineSrc, /estimateAt\(index\) \{ return this\.guessFor\(index\)\.estimate\(\); \}/, "the estimate is the engine's, the APPLIED one (#194) — one implementation for both pages (#196 stage 3)");
  assert.match(exportSrc, /recHeights\.push\(0\);/, "…which needs a FALSY seed in recHeights, or heightOf never reaches the estimate");
  assert.match(engineSrc, /this\.learn\(index, height\);\n\s*this\.setHeight\(index, height\);/, "…and every measured height teaches it before the page stores it, replacing what that record taught before (#194)");
  assert.match(exportSrc, /setHeight\(index, height\) \{ recHeights\[index\] = height; this\.rebuildPrefix\(\); \}/, "the classic page's setHeight is persistence only");
  assert.match(viewportSrc, /setHeight\(index, height\) \{ this\.state\.heights\.set\(this\.units\[index\]\.key, height\); \}/, "so is the app shell's");
  assert.doesNotMatch(viewportSrc + exportSrc, /HeightGuess\(|this\.guesses|this\.shares|forgetShare|recShares|estimator\./, "neither page keeps an estimator or share bookkeeping of its own (#196 stage 3)");

  console.log("#184 learned-height cases passed");
}

// ── #194: a record teaches the mean ONCE, and the sums take a new estimate only at rest ──────
// Measured on a copy of the owner's live session with the #192 trace: the open turn's tail was
// re-rendered on every delta and each measure taught the mean again — 337→362 in ten deltas with
// the record count flat — so every never-measured record above the reader re-estimated by the
// difference, the pad above shifted by thousands of pixels, and under the wheel the correction
// was deferred and then dropped. Two rules, both pure enough to check here.
{
  const floor = 30;

  // A record measured AGAIN replaces its own share: the mean is a mean over DISTINCT records.
  const again = new HeightGuess(floor, 2);
  again.learn(100);
  let share = again.learn(1000);
  const { count, sum } = again;
  for (let i = 0; i < 10; i++) share = again.learn(1000, share);
  assert.equal(again.count, count, "re-learning the same record ten times adds no sample");
  assert.equal(again.sum, sum, "…and moves the sum by nothing");
  share = again.learn(1600, share);
  assert.equal(again.count, count, "a record that grew still counts once");
  assert.equal(again.value(), (100 + 1600) / 2, "…and the mean is the mean of the records as they are NOW");
  share = again.learn(10, share);
  assert.equal(share, 0, "collapsed to the floor there is no share");
  assert.equal(again.count, count - 1, "…and the record no longer counts");

  // A record that is gone (a rewrite dropped it) leaves the mean to the others.
  const gone = new HeightGuess(floor, 1);
  const first = gone.learn(100);
  gone.learn(300);
  gone.forget(first);
  assert.equal(gone.count, 1, "a forgotten record is no longer a sample");
  assert.equal(gone.value(), 300, "…and the mean is the others'");

  // The sums read the APPLIED estimate: the live mean learns as records are measured, but what
  // the pads are built from moves only when `apply` is called — which the engine does at rest.
  const held = new HeightGuess(floor, 2);
  assert.equal(held.estimate(), floor, "before anything is learned the estimate is the floor");
  held.learn(200);
  held.learn(400);
  assert.equal(held.value(), 300, "the live mean has learned");
  assert.equal(held.estimate(), floor, "…and the sums still read the floor until the reader is at rest");
  assert.equal(held.apply(), true, "applying reports that something moved");
  assert.equal(held.estimate(), 300, "…and the sums read the mean from then on");
  assert.equal(held.apply(), false, "…with nothing to report while it holds");
  held.scale(2);
  assert.equal(held.estimate(), 600, "a width change re-guesses the applied estimate with the mean");
  held.reset();
  assert.equal(held.estimate(), floor, "…and a reset drops it back to the floor");

  // The engine gates the shift, and both pages wire the hooks — or the arithmetic above is decoration.
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const classicSrc = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const shellSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(engine, /if \(!changed\) return false;\n\s*\/\/[^\n]*\n\s*this\.settleEstimates\(\);\n\s*this\.rebuildPrefix\(\);/, "a measure that moved the mean settles the estimates BEFORE the sums are rebuilt");
  assert.match(engine, /settleEstimates\(\) \{\n\s*if \(this\.readerOwnsPosition\(\)\) \{/, "…and a reader who owns the position holds the shift off");
  assert.match(engine, /this\.trace\("estimates:pending", \{\}\)/, "…recorded (#192)");
  assert.match(engine, /this\.trace\("estimates:applied", \{ estimate: [^}]*late: true/, "…and the late apply is recorded as late");
  assert.match(engine, /this\.transact\("estimates", \{ mutate: \(\) => \{ this\.measureMounted\(\); this\.applyLate\(\); \}, range: p0 => this\.rangeFor\(p0\) \}\);/, "the late apply is a transaction of its own at rest: `P` read before the shift, the window settled around it, the placement after (#196 stage 2) — the mounted heights read first, since a timer can run before the observer has delivered a size change (#s269)");
  assert.match(engine, /if \(options\.mutate\) this\.updatePads\(\{ holdGrowth: !!options\.holdGrowth && !!options\.range && !returning \}\);\n      let mounted = null;/, "…and the pads follow the sums before any mount decides it has nothing to do (measured: a window 400 records above the reader when they did not)");
  assert.match(engine, /if \(options\.mutate\) this\.updatePads\(\);\n      \} else if \(options\.measure\) \{/, "…a bottom pad held for the mount is written after it, where the mount kept its range (#s755)");
  assert.match(engine, /const hold = holdGrowth && !!was && bottom > was\.bottom && top >= was\.top;/, "…and held only while the top pad does not shrink, so the pads leave the page no shorter meanwhile and no offset is clamped (I6, #s755)");
  assert.match(engine, /range: p0 => \{\n\s*if \(!this\.count\) return \{ lo: 0, hi: 0 \};\n\s*const range = this\.rangeFor\(p0\);\n\s*return [^\n]*\n\s*\},\n(?:\s*\/\/[^\n]*\n)*\s*holdGrowth: true,/, "…and only in the records transaction: an estimates transaction or a return from hidden can shrink what is mounted before the mount (#s755)");
  assert.match(engine, /if \(this\.keepsEqualUnits && cursor\.isEqualNode\(item\)\) \{\n\s*again\.push\(cursor\);\n\s*cursor = next;\n\s*continue;\n\s*\}/, "a unit drawn again into the markup it has is kept where the page allows it, and still goes through the page's pass with the fresh ones: a prompt that fit at the old width may need its clamp at the new one (#s755)");
  assert.match(engine, /learn\(index, height\) \{\n\s*const key = this\.identityAt\(index\);\n\s*const kind = this\.kindFor\(index\);\n\s*const prior = this\.shares\.get\(key\);\n\s*let previous = 0;\n\s*if \(prior && prior\.kind !== kind\) \{ this\.guesses\.get\(prior\.kind\)\.forget\(prior\.share\); this\.countShare\(prior\.kind, prior\.share, 0\); \}\n\s*else if \(prior\) previous = prior\.share;/, "the engine learns one share per identity, replacing the record's own and moving it between kinds (I5, #196 stage 3)");
  assert.doesNotMatch(engine, /lo = Math\.min\(this\.lo, hi\)/, "#194's lo-hold is gone (#196 stage 2): a mount above a moving reader is placed back at once, in the same task, so there is nothing to hold off (framework I7 — the fling case measures it)");
  assert.match(engine, /changes\.push\(\[index, Math\.round\(this\.heightOf\(index\)\), Math\.round\(height\), this\.heightFor\(index\) \? "measured" : "estimate"\]\)/, "…and the trace names which record moved the sums, from what, to what");
  assert.match(engine, /applyEstimates\(\) \{\n\s*let moved = false;\n\s*for \(const guess of this\.guesses\.values\(\)\) if \(guess\.apply\(\)\) moved = true;/, "the engine applies every kind's mean at once");
  assert.match(classicSrc, /vw\.forgetFrom\(from\);\n\s*records\.length = from;/, "…and a rewritten tail takes back what it taught, before its ids are gone");
  assert.match(engine, /forgetFrom\(index\) \{\n\s*for \(let i = index; i < this\.count; i\+\+\) this\.forget\(this\.identityAt\(i\)\);/, "…through the engine, by identity");
  assert.match(engine, /if \(!floors \|\| !Object\.keys\(floors\)\.length\) throw new Error\(/, "a page must say what a record costs at least — the floors are required");
  assert.match(classicSrc, /floors: \{ record: EST_H \},/, "the classic page has one kind");
  assert.doesNotMatch(shellSrc, /for \(let i = changedUnit; i < units\.length; i\+\+\) \{? ?this\.state\.heights\.delete/, "a rewritten unit KEEPS its last height until the measure in the same task replaces it — dropping it made the sums short and the browser clamped scrollTop (#179, #194)");
  assert.match(shellSrc, /if \(!nextKeys\.has\(key\)\) \{ this\.state\.heights\.delete\(key\); this\.forget\(key\); \}/, "…while a unit that is gone takes back what it taught");
  assert.match(engine, /this\.shares = new Map\(\);/, "the shares live on the engine instance, never in persisted state");

  console.log("#194 estimator cases passed");
}

// ── #192: the viewport trace ────────────────────────────────────────────────────────────────
{
  // The switch is pure: the URL for one load, storage to keep it across reloads, nothing else.
  assert.equal(traceWanted("", null), false, "off by default");
  assert.equal(traceWanted("?session=x", "0"), false, "a stored 0 is off");
  assert.equal(traceWanted("?trace=viewport", null), true, "on by the URL");
  assert.equal(traceWanted("?ui=app&session=x&trace=viewport", null), true, "…anywhere in the query");
  assert.equal(traceWanted("?trace=viewports", null), false, "…and only that word");
  assert.equal(traceWanted("", "1"), true, "on by storage, across reloads");
  const src = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(src, /this\.tracing = options\.trace != null \? !!options\.trace : traceWanted\(/, "the engine decides once, at construction; `options.trace` overrides for a harness");
  assert.match(src, /trace\(event, fields\) \{\n    if \(!this\.tracing\) return;/, "off, trace() returns on one boolean before an entry is built");
  assert.match(src, /window\.__viewportTrace\.push\(entry\);\n      if \(window\.__viewportTrace\.length > 500\) window\.__viewportTrace\.shift\(\);/, "a ring of 500 entries on window, for `copy(window.__viewportTrace)`");
  assert.match(src, /console\.debug\("\[viewport\]", JSON\.stringify\(entry\)\)/, "…and one console line per entry under a fixed prefix, for a filter");
  assert.match(src, /this\.trace\("place", \{ source: position\.source, anchor: position\.key \|\| null, index: [^}]*want: Math\.round\(want\), to: Math\.round\(to\), delta: Math\.round\(delta\), drift: Math\.round\(drift\), smooth \}\)/, "the one write reports the `P` it wrote from, the offset asked and the one written (#s767: the end's bound), the correction the reader's drift, and whether it was smooth (#196)");
  for (const seam of ["reconciled", "place", "place:unmounted", "tail:deferred", "rest", "reshaped", "scroll", "scroll:own", "arrived", "measured", "estimates:pending", "estimates:applied"]) {
    assert.match(src, new RegExp("this\\.trace\\(\"" + seam.replace(/[:]/g, "\\$&") + "\""), "the `" + seam + "` decision is traced");
  }
  for (const cause of ["update", "converge", "measure", "displaced", "grown", "estimates", "remeasure", "render", "records", "jump", "move", "reveal", "hold"]) {
    assert.match(src, new RegExp("this\\.(transact|command)\\(\"" + cause + "\""), "the `" + cause + "` transaction is traced under its cause (framework §4.6; a commanded move reaches `transact` through `command`, stage 4)");
  }
  for (const field of ["seq", "following", "dragging", "lo", "hi", "count", "top", "height", "pads", "sinceInput", "position", "pending"]) {
    assert.match(src, new RegExp("\\n      " + field + ": "), "every entry carries `" + field + "`");
  }
  console.log("#192 viewport-trace cases passed");
}

// ── #196 stage 4: the pages' own scroll writes are engine calls ────────────────────────────
// A jump, a page, a reveal, a restore, a drag tick, the pill: each a transaction the engine runs
// (`P` set to the destination, the window around it, the one write, the memory and the follow
// decision after), with intent stamped only where the page says so, a landing held until the
// reader moves, and smooth motion the engine owns (framework §4.10).
{
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const classic = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const shell = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  // No page writes the transcript scroller. The pane, sidebar and task-box scrolls stay the page's
  // (#173: a control moves its own pane): `nav.scrollTop`, `pane.scrollTop`, `box.scrollTop`, and
  // the sidebar's `scrollIntoView` on the classic page.
  assert.doesNotMatch(classic, /window\.scroll(To|By)\(|window\.scroll\(|scrollingElement\.scrollTop\s*[+-]?=/, "the classic page never writes the document's offset itself");
  assert.doesNotMatch(classic, /function holdLanding|holdLanding\(/, "…and the 2s landing timer is gone: the engine holds a landing until the reader moves");
  assert.doesNotMatch(shell, /this\.scroller\.scrollTop\s*[+-]?=|this\.scroller\.scroll(To|By)\(|this\.place\(/, "the shell's viewport never writes its scroller itself, and its memory restore is a jump");
  assert.doesNotMatch(shellSource, /viewport\.scroller\.scroll(Top\s*[+-]?=|To\(|By\()|scrollIntoView\(/, "app.js never writes the transcript scroller, and nothing inside the transcript is scrolled into view by the browser");
  assert.match(viewSrc, /pane\.scrollTop [+-]= /, "…while the pane's own scroll stays the page's (#173)");
  assert.equal((engine.match(/this\.frame\.scrollTo\(/g) || []).length, 2, "the engine writes through frame.scrollTo in `place` only — the instant and the smooth form");
  assert.doesNotMatch(engine, /scrollBy: dy =>/, "the frames have one write");
  assert.match(engine, /scrollTo: \(y, smooth\) => \{ if \(smooth\) scroller\.scrollTo\(\{ top: y, behavior: "smooth" \}\); else scroller\.scrollTop = y; \}/, "…instant or the browser's animation, on the element frame");
  assert.match(engine, /scrollTo: \(y, smooth\) => \{ if \(smooth\) window\.scrollTo\(\{ top: y, behavior: "smooth" \}\); else el\(\)\.scrollTop = y; \}/, "…and on the document frame");
  // The range form of `wrote`, and its arrival.
  assert.match(engine, /this\.wrote = \{ from, to, last: from, over: left \};/, "a smooth write is a range until it arrives");
  assert.match(engine, /if \(Math\.abs\(top - wrote\.to\) <= 1\) \{\n\s*this\.wrote = wrote\.to;\n\s*this\.trace\("arrived"/, "…collapsing to the offset on arrival");
  assert.match(engine, /if \(!onPath\) \{ this\.forgetWrites\(\); return false; \}/, "…and an event off the animation's path is the reader's");
  // #s568: an EARLIER own write the browser reports after a later one (iOS WebKit's scrolling thread)
  // is an echo, not the reader: onScroll ignores it, and every "did the reader move" read takes the
  // latest write in its place, until that write's own event comes or ECHO_MS has passed.
  assert.match(engine, /const ECHO_MS = 120;/, "the echo window is sized from the iPad's measure (#s568)");
  assert.match(engine, /this\.recentWrites = this\.recentWrites\.filter\(write => now - write\.at < ECHO_MS\);\n\s*this\.recentWrites\.push\(\{ top: this\.wrote, at: now \}\);\n\s*this\.latestHeard = false;/, "each instant write is kept for the echo window, and the newest is not yet heard (#s568)");
  assert.match(engine, /if \(Math\.abs\(top - wrote\) > 1\) return false;\n\s*this\.latestHeard = true;/, "the newest write's own event closes the echo window (#s568)");
  assert.match(engine, /forgetWrites\(\) \{\n\s*this\.wrote = null;\n\s*this\.recentWrites = \[\];\n\s*this\.clampedFrom = null;\n\s*\}/, "forgetting the write forgets the writes it could echo (#s568), and the offset from before a clamp it took as its own (#s1013)");
  // #s1013: after a clamp the engine took as its own, iOS reported the offset from before it once more,
  // 16ms on and past the new end. That offset, and only it, is an echo while ECHO_MS lasts, never in a
  // drag, and not once the writes are forgotten (any input, or an event that is no echo).
  {
    const engineAt = () => Object.assign(Object.create(VirtualWindow.prototype), { dragging: false, recentWrites: [], latestHeard: false, wrote: null, clampedFrom: null });
    const vw = engineAt();
    vw.ownOffset(8485, 8501);
    const t0 = vw.clampedFrom.at;
    assert.equal(vw.wrote, 8485, "the clamp is the engine's own offset (#s1004)");
    assert.ok(vw.clampEcho(8501, t0 + 16) && vw.clampEcho(8500.5, t0 + 16), "an event at the offset before the clamp, 16ms on, is an echo (#s1013)");
    assert.ok(!vw.clampEcho(8493, t0 + 16) && !vw.clampEcho(8485, t0 + 16), "…an event anywhere else is not (#s1013)");
    assert.ok(!vw.clampEcho(8501, t0 + 121), "…nor one stamped after ECHO_MS (#s1013)");
    vw.dragging = true;
    assert.ok(!vw.clampEcho(8501, t0 + 16), "…nor one in a drag (#s1013)");
    vw.dragging = false;
    vw.forgetWrites();
    assert.ok(!vw.clampEcho(8501, t0 + 16), "…nor one after the writes are forgotten (#s1013)");
    const still = engineAt();
    still.ownOffset(8485, 8485.5);
    assert.equal(still.clampedFrom, null, "an offset that did not move under a pixel leaves nothing to echo (#s1013)");
    // #s1020: a write the engine starts itself inside the echo window, with no input to forget the
    // offset from before the clamp first, while the browser still reports that offset. `readTop` took
    // the engine's write in its place, and a smooth write is a range, so it returned an object.
    {
      let top = 8501, stops = 0;
      const H = 400, height = 8485 + H;
      const frame = {
        scrollTop: () => top, scrollHeight: () => height, clientHeight: () => H, viewportTop: () => 0,
        scrollTo: (y, smooth) => { if (!smooth) top = Math.max(0, Math.min(y, height - H)); }, stopScroll: () => { stops++; return top; },
      };
      const at = (fields = {}) => Object.assign(engineAt(), { frame, lastWrite: null, padDebt: 0, offsetOf: () => 5000 }, fields);
      const glide = at();
      glide.ownOffset(8485, 8501);
      assert.equal(glide.readTop(), 8485, "setup: the browser still reports the offset from before the clamp, read as the clamp (#s1013)");
      glide.place({ source: "anchor", key: "b1", index: 1, top: 0 }, 0, true);
      assert.ok(glide.inFlight(), "setup: the engine's own smooth write is under way inside the echo window");
      assert.equal(typeof glide.readTop(), "number", "the offset is a number while the engine's smooth write travels, never the write's range (#s1020)");
      assert.equal(glide.clampEcho(8501), false, "…and a smooth write forgets the offset from before the clamp, as it forgets the instant writes before it (#s1020)");
      // #s1411: Chrome runs a smooth scroll on over a real wheel, so the engine ends it for the reader's wheel.
      const heard = engine.slice(engine.indexOf("const noteIntent = event => {"), engine.indexOf("frame.on(type, noteIntent"));
      assert.match(heard, /\n      const stepGoesOn = this\.stopFlight\(event\);\n[\s\S]*\n      this\.markIntent\(event\.timeStamp, inputMovesView\(event\), stepGoesOn\);\n/, "every input the engine hears may end its smooth write, before the write is forgotten, and a wheel that leaves the step alone lets go of nothing (#s1411)");
      for (const goesOn of [true, false]) {
        const step = at({ wrote: { from: 8501, to: 5000, last: 8501 }, position: { at: 5000 }, held: 0, releaseHold() { this.held++; }, lastUserInput: -1e9, lastInputStamp: -1e9, lastMoveInput: -1e9 });
        step.markIntent(performance.now(), true, goesOn);
        assert.deepEqual([step.inFlight(), step.held], goesOn ? [true, 0] : [false, 1], `a wheel that ${goesOn ? "leaves the step alone keeps its write and its landing" : "is the reader's own lets go of both"} (#s1411)`);
        // Long after the step was asked for, its time is what tells a move off the write's path as the reader's.
        assert.ok(performance.now() - Math.min(step.lastUserInput, step.lastInputStamp, step.lastMoveInput) < 300 && !step.ownScroll(8600), "…and a move the browser makes for it, off the step's path, is the reader's (#s1411)");
      }
      const text = { tagName: "DIV" }, met = (event, fields = {}) => {
        const step = at({ wrote: { from: 8501, to: 5000, last: 8501 }, ...fields });
        [top, stops] = [8100, 0];
        const passed = step.stopFlight(event);
        return [stops, step.wrote && step.wrote.last, passed];
      };
      const wheel = (deltaY, more = {}) => ({ type: "wheel", deltaY, target: text, ...more });
      assert.deepEqual(met(wheel(-120)), [1, 8100, false], "the reader's wheel ends the engine's smooth write where it is, once, and is heard as theirs (#s1411)");
      for (const event of [{ type: "keydown", key: "PageUp", target: text }, { type: "keydown", key: "j", target: text }, { type: "pointerdown", target: text }, { type: "touchstart", touches: [{}], target: text }, { type: "touchmove", touches: [{}], target: text }]) {
        assert.deepEqual(met(event), [0, 8501, false], `…a ${event.type} leaves it as it was: for a key that scrolls the browser ends it itself (#s1411)`);
      }
      assert.deepEqual(met(wheel(-120), { wheelGlides: true }), [0, 8501, false], "…and so does a wheel where the browser loses a write under it, WebKit's (#s1411)");
      assert.deepEqual(met(wheel(-120, { ctrlKey: true })), [0, 8501, false], "…and one that zooms: it asks the page for no move (#s1411)");
      assert.deepEqual(met(wheel(-120), { wrote: 8485 }), [0, undefined, false], "…and an instant write has nothing to end (#s1411)");
      for (const [say, event, fields] of [["goes sideways", wheel(0, { deltaX: 120 })], ["goes sideways with a little up in it", wheel(-20, { deltaX: 90 })], ["goes as far sideways as up", wheel(-30, { deltaX: 30 })], ["is over a box the page doesn't scroll", wheel(-120), { glides: true, glidesFrom: () => false }]]) {
        assert.deepEqual(met(event, fields), [0, 8501, true], `…while a wheel that ${say} leaves the step alone: it asks the page for no move (#s1411)`);
      }
      assert.deepEqual(met(wheel(120, { deltaX: 30 }), { glides: true, glidesFrom: target => target === text }), [1, 8100, false], "…and one down, over what the page scrolls, ends it (#s1411)");
      // A step to the end took following as it was asked for. Ended short of it, it has none to keep.
      for (const [say, stood, told] of [["short of the end", 8100, 1], ["on the end", 8484, 0]]) {
        const step = at({ wrote: { from: 8000, to: 8485, last: 8000 }, following: true, slacks: { acquire: 2, hold: 80, heal: 80 }, endTop: () => 8485, told: 0, followChanged() { this.told++; }, scheduleRemember() {} });
        top = stood;
        step.stopFlight(wheel(-120));
        assert.deepEqual([step.following, step.told], [!told, told], `a step to the end that a wheel ends ${say} ${told ? "leaves the reader there, not following" : "keeps following"} (#s1411)`);
      }
      // A trackpad's momentum goes on after a flick, only ever slower: its wheels belong to what came before the step.
      // Each wheel is [its stamp, its size]; the step was asked for at 1000.
      const flick = [[900, -40], [916, -90], [932, -84], [948, -78], [964, -70], [980, -66], [996, -60]];
      for (const [say, wheels, ends] of [
        ["the wheels a flick leaves", [...flick, [1012, -55], [1028, -50], [1044, -46], [1060, -40]], 0],
        ["the same, several of them heard as one on a busy page", [...flick, [1060, -190], [1124, -160]], 0],
        ["the same, one of them late and the next early", [...flick, [1012, -55], [1040, -50], [1044, -48], [1072, -44], [1076, -43]], 0],
        ["the last pixels of it", [...flick, [1012, -30], [1028, -8], [1044, -2], [1060, -1], [1076, -2], [1092, 1], [1108, -1]], 0],
        ["one of the reader's own after a pause", [...flick, [1012, -55], [1213, -20]], 1],
        ["one of theirs just short of a pause", [...flick, [1012, -20], [1211, -20]], 0],
        ["one the other way", [...flick, [1012, -55], [1028, 20]], 1],
        ["one much faster than the flick has got", [...flick, [1012, -8], [1028, -4], [1044, -30]], 1],
        ["a notch of a wheel in the flick's last pixels", [...flick, [1012, -4], [1028, -2], [1100, -120]], 1],
        ["a swipe of theirs that gathers in the flick's last pixels", [...flick, [1012, -2], [1028, -1], [1044, -2], [1060, -4], [1076, -7]], 1],
        ["one run begun after the step", [[1010, -4], [1026, -6]], 1],
        ["a swipe that begins sideways", [[1010, 0, -2], [1026, -9, -3]], 1],
      ]) {
        const step = at({ stepAt: -Infinity });
        [top, stops] = [8100, 0];
        for (const [timeStamp, deltaY, deltaX = 0] of wheels) {
          if (timeStamp < 1000) { step.stopFlight(wheel(deltaY, { timeStamp, deltaX })); continue; }
          if (step.stepAt < 0) Object.assign(step, { stepAt: 1000, wrote: { from: 8501, to: 5000, last: 8501 } });
          // As the page does: a wheel heard as an input lets go of the write.
          if (!step.stopFlight(wheel(deltaY, { timeStamp, deltaX }))) step.wrote = null;
        }
        assert.equal(stops, ends, `${say} ${ends ? "ends the step" : "leaves the step alone"} (#s1411)`);
      }
      assert.match(engine, /if \(options\.smooth\) this\.stepAt = performance\.now\(\);/, "…and the step's time is when it was asked for, not when a growth placed it again (#s1411)");
      // The two frames' own word for it: a write of the offset they stand at, and that offset.
      {
        const savedDocument = globalThis.document, writes = [];
        const scroller = { get scrollTop() { return 1234.5; }, set scrollTop(y) { writes.push(y); }, addEventListener() {} };
        try {
          globalThis.document = { scrollingElement: scroller };
          for (const [say, frame] of [["an element's", elementFrame(scroller)], ["the document's", documentFrame()]]) {
            writes.length = 0;
            assert.equal(frame.stopScroll(), 1234.5, `${say} frame says where it stopped (#s1411)`);
            assert.deepEqual(writes, [1234.5], "…and it stopped by a write of that offset, which is what ends the browser's animation");
          }
        } finally { globalThis.document = savedDocument; }
      }
      glide.wrote = { from: 8501, to: 5000, last: 8501 };
      glide.clampedFrom = { top: 8501, at: performance.now() };
      assert.equal(glide.clampEcho(8501), false, "an echo of the clamp is matched only against an instant write (#s1020)");
      // An instant write keeps it, as it keeps the writes before it: the browser may still report the
      // old offset, and it reads as the engine's latest write, a number.
      top = 8501;
      const jump = at();
      jump.ownOffset(8485, 8501);
      jump.place({ source: "anchor", key: "b1", index: 1, top: 0 });
      assert.equal(jump.wrote, 5000, "setup: the engine's instant write landed");
      top = 8501;
      assert.equal(jump.readTop(), 5000, "an instant write inside the window keeps the offset from before the clamp an echo, read as the latest write (#s1020)");
    }
    // #s1244: a search's marks at the session's end left the page a line shorter for one layout, and the
    // browser clamped the offset onto that end (an iPhone, 6495 to 6477 of a page 7158 tall before and
    // after). The offset is put back by `place`, so no further than the end it can reach, and the write
    // is the engine's own: neither its event nor one that reports the clamp again is the reader's.
    {
      let top = 0, height = 7158;
      const H = 663, writes = [];
      const frame = {
        scrollTop: () => top, scrollHeight: () => height, clientHeight: () => H, viewportTop: () => 0,
        scrollTo: y => { writes.push(y); top = y; }, // as iOS took a write past the end: kept as asked
      };
      const at = (now, fields = {}) => {
        top = now; writes.length = 0;
        return Object.assign(engineAt(), { frame, lastWrite: null, padDebt: 0, count: 2, prefix: [0, 4000, 7138], contentTop: () => 20 }, fields);
      };
      const vw = at(6477);
      vw.keepOffset(6495);
      assert.deepEqual(writes, [6495], "an offset the marks moved up is written back where it was (#s1244)");
      assert.ok(vw.ownScroll(6495) && vw.clampEcho(6477) && !vw.clampEcho(6480), "…and its event is the engine's own, as is one more report of the clamp (#s1244)");
      top = 6477;
      vw.keepOffset(6495);
      assert.deepEqual(writes, [6495, 6495], "…and again for a letter typed inside the echo window, where the clamp is no echo (#s1244)");
      const quiet = (what, now, fields) => { const e = at(now, fields); e.keepOffset(6495); assert.deepEqual(writes, [], `nothing is written ${what} (#s1244)`); };
      quiet("where nothing moved", 6495);
      quiet("where the offset went down", 6600);
      quiet("under a finger", 6477, { dragging: true });
      quiet("in a glide", 6477, { glides: true, touchGlide: true });
      quiet("while a smooth write travels", 6477, { wrote: { from: 6000, to: 6495, last: 6477 } });
      quiet("inside a transaction", 6477, { transacting: true });
      quiet("in a hidden box", 6477, { frame: { ...frame, laidOut: () => false } });
      quiet("on an empty page", 6477, { count: 0 });
      height = 7140;
      quiet("where the page is really shorter and the offset is at its end", 6477);
      height = 7150;
      at(6477).keepOffset(6495);
      assert.deepEqual(writes, [6487], "a page a little shorter is written to its end, never past it (#s767, #s1244)");
    }
    assert.match(engine, /this\.ownOffset\(startTop, startTop - moved\);/, "the transaction gives the offset from before the clamp, where P was read (#s1013)");
    assert.match(engine, /return this\.echoOf\(top\) \|\| this\.clampEcho\(top\) \? this\.wrote : top;/, "…and a transaction that reads during the echo takes the clamp (#s1013)");
  }
  assert.doesNotMatch(engine.replace(/forgetWrites\(\) \{\n\s*this\.wrote = null;/, "").replace(/^\s*this\.wrote = null;\n\s*\/\/ The instant writes made within/m, ""), /this\.wrote = null;/, "every reset of the write goes through forgetWrites (#s568)");
  assert.match(engine, /if \(this\.echoOf\(top, event && event\.timeStamp \? event\.timeStamp : performance\.now\(\)\)\) \{\n\s*this\.trace\("scroll:echo"/, "onScroll ignores an echo, stamped by the event's own time (#s568)");
  for (const read of ["const startTop = this.readTop();", "this.position.at !== this.readTop() && !this.inFlight()", "held.at = this.inFlight() ? this.wrote.to : this.readTop();", "p.at !== this.readTop()) v(\"I1\"", "const current = this.inFlight() ? this.wrote.to : this.readTop();"])
    assert.ok(engine.includes(read), `"did the reader move" reads past an echo: ${read} (#s568)`);
  // …and what is read on screen during an echo describes the view at the latest write (the review of
  // #s568): a capture there named the echo's offset, which the next placement wrote for real, and
  // every transaction during an echo reported its distance as an I7 displacement.
  for (const read of [
    "const at = this.readTop(), lag = this.frame.scrollTop() - at;\n    const viewportTop = this.frame.viewportTop() - lag;",
    "top: child.top - viewportTop, height: child.height, block: null, blockTop: 0, blockHeight: 0, at, width: fallback ? fallback.width : null, seen: fallback ? fallback.seen : null, fallback };",
    "anchor.blockTop = row.top - viewportTop; anchor.blockHeight = row.height; }",
    "return rangeForScroll(this.prefix, this.count, this.readTop() - this.contentTop(), this.frame.clientHeight(), this.overscan);",
    "const at = this.readTop(), y = at - this.contentTop();",
    "next.getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop() - at",
    "const y = this.readTop() - this.contentTop();\n    const first = this.indexAt(Math.max(0, y));",
    "(row || item).getBoundingClientRect().top - this.frame.viewportTop() + this.frame.scrollTop() - this.readTop();",
    "if (this.position && Math.abs(this.position.at - this.wrote) <= 1 && this.echoOf(this.frame.scrollTop()))",
    "performance.now() - latest.at > ECHO_MS",
  ])
    assert.ok(engine.includes(read), `a read on screen during an echo is moved to the latest write: ${read} (#s568)`);
  // …held by what the engine does, not only by its text (the second review of #s568: the browser
  // cases' echo comes while a jump's hold answers first, so no capture runs in it). A frame that reads
  // the earlier write, W1, while the engine's latest is W2: 200px items from the content's top.
  {
    const VT = 40, H = 400, item = (i, w1) => ({
      dataset: { unitKey: `u${i}`, unitIndex: String(i) },
      getBoundingClientRect: () => ({ top: VT + 200 * i - w1, bottom: VT + 200 * (i + 1) - w1, height: 200 }),
      querySelectorAll: () => [], querySelector: () => null,
    });
    const echoing = (w1, w2) => Object.assign(Object.create(VirtualWindow.prototype), {
      frame: { scrollTop: () => w1, viewportTop: () => VT, clientHeight: () => H, scrollHeight: () => 4000 },
      mount: { children: Array.from({ length: 20 }, (_, i) => item(i, w1)) },
      prefix: prefixSums(20, () => 200), count: 20, overscan: 0,
      readTop: () => w2, contentTop: () => 0, modelAnchor: () => null, placeholderAt: () => false,
    });
    for (const [w1, w2, key] of [[1000, 1650, "u8"], [1650, 1000, "u5"]]) {
      const vw = echoing(w1, w2), anchor = vw.captureDomAnchor();
      assert.equal(anchor.key, key, `the anchor is the item the reader sees at the latest write ${w2}, not at the echo's ${w1} (#s568)`);
      assert.equal(vw.offsetOf(anchor), w2, `…and it names the latest write as the offset (#s568)`);
      const range = vw.rangeForScroll();
      assert.ok(range.lo <= Math.floor(w2 / 200) && range.hi >= Math.ceil((w2 + H) / 200), `the window chosen from the offset covers the reader at ${w2}, not the echo's ${w1}: ${JSON.stringify(range)} (#s568)`);
    }
    // Not echoing, the same reads describe the layout as it stands.
    const still = echoing(1000, 1000), anchor = still.captureDomAnchor();
    assert.equal(anchor.key, "u5");
    assert.equal(still.offsetOf(anchor), 1000);
    // With a row in each item (50px down it) the anchor refines into the row straddling the top at the
    // latest write, and a placeholder straddling there gives way to the item after it, both judged at
    // the write: the same anchor a capture makes at W2 with no echo.
    const rowed = (w1, w2, placeholder) => {
      const vw = echoing(w1, w2);
      for (const it of vw.mount.children) {
        const i = Number(it.dataset.unitIndex), row = {
          dataset: { blockIndex: `${i}.1` },
          getBoundingClientRect: () => ({ top: VT + 200 * i + 50 - w1, bottom: VT + 200 * (i + 1) - w1, height: 150 }),
          querySelectorAll: () => [], querySelector: () => null,
        };
        it.querySelectorAll = () => [row];
        it.querySelector = sel => (sel === `[data-block-index="${i}.1"]` ? row : null);
      }
      vw.placeholderAt = i => i === placeholder;
      return vw;
    };
    for (const placeholder of [null, 8]) {
      const echoed = rowed(1000, 1675, placeholder).captureDomAnchor(), plain = rowed(1675, 1675, placeholder).captureDomAnchor();
      const pick = a => [a.key, a.top, a.block, a.blockTop];
      assert.deepEqual(pick(echoed), pick(plain), `an echo's capture is the one made at the latest write (placeholder ${placeholder}) (#s568)`);
      assert.deepEqual(pick(echoed), placeholder == null ? ["u8", -75, "8.1", -25] : ["u9", 125, null, 0], `…which is the row straddling the top, or the item after a straddling placeholder (#s568)`);
      assert.equal(rowed(1000, 1675, placeholder).offsetOf(echoed), 1675, `…and names the latest write (#s568)`);
    }
    // #s986: what a bar over the view's top covers is out of the reader's sight. Under a 130px band
    // the item they saw first ends under the bar (u8 at -75..125), so the anchor is the item after
    // it, refined into its first row below the band since its own top is under the bar; every top
    // is still measured from the view's top, so placing it writes the offset the reader is at.
    // Under a 60px band u8 still reaches below the bar: the capture is the one with no band. A band
    // past half the view counts as half of it, so a short window still has an anchor.
    {
      const barred = band => Object.assign(rowed(1675, 1675, null), { coveredBand: () => band });
      const pick = a => (a ? [a.key, a.top, a.block, a.blockTop] : null);
      const under = barred(130), anchor = under.captureDomAnchor();
      assert.deepEqual(pick(anchor), ["u9", 125, "9.1", 175], "an item ending under the bar is no anchor: the next one is, by its first row below the bar (#s986)");
      assert.equal(under.offsetOf(anchor), 1675, "…measured from the view's own top, so its placement is where the reader is (#s986)");
      assert.deepEqual(pick(barred(60).captureDomAnchor()), ["u8", -75, "8.1", -25], "an item reaching below the bar is still the anchor (#s986)");
      assert.deepEqual(pick(barred(1000).captureDomAnchor()), ["u9", 125, "9.1", 175], "a band past half the view counts as half of it (#s986)");
    }
  }
  // #s977: what an anchor holds, and where, read once by the placement, the rescale and the check.
  // A row the page hid (the classic page keeps a closed fold's nested records in its DOM) has a rect
  // of zeros: the item holds the reader then, and an item that would end above the view at the top
  // it had (collapse-all folded the record the reader was inside) has its head put at the top.
  {
    const box = (top, height) => () => ({ top, bottom: top + height, height });
    const shown = { getBoundingClientRect: box(-60, 300) }, hidden = { getBoundingClientRect: box(0, 0) };
    const item = (height, row, top = -426) => ({ dataset: { unitKey: "u5", unitIndex: "5" }, getBoundingClientRect: box(top, height), querySelector: sel => (sel === '[data-block-index="1"]' ? row : null) });
    const vw = Object.create(VirtualWindow.prototype);
    // Read where the reader sat 426px into a 1000px record, inside its row "1" at -60.
    const inRow = { source: "anchor", key: "u5", index: 5, block: "1", blockTop: -60, top: -426, height: 1000 };
    const onItem = { ...inRow, block: null, blockTop: 0 };
    const pick = (it, position, w = vw) => { const h = w.held(it, position); return [h.element === it ? "item" : h.element === shown ? "row" : "other", h.sat]; };
    assert.deepEqual(pick(item(1000, shown), inRow), ["row", -60], "a row laid out holds the reader at its blockTop (#s977)");
    assert.deepEqual(pick(item(1000, hidden), inRow), ["item", -426], "a hidden row is not held: the item is, at its own top (#s977)");
    assert.deepEqual(pick(item(1000, null), inRow), ["item", -426], "…nor a row that is gone (#s977)");
    assert.deepEqual(pick(item(30, hidden), inRow), ["item", 0], "an item folded around the row, which would end above the view at its old top, shows its head at the page's line (#s977)");
    assert.deepEqual(pick(item(426, hidden), inRow), ["item", 0], "…ending exactly at the view's top counts as above it (#s977)");
    assert.deepEqual(pick(item(30, null), onItem), ["item", 0], "…and so does an item held by itself that folded under the reader (#s977)");
    // The review of #s977: a record showing a 20px sliver loses 100px to a smaller code size. It ends
    // above the view at its old top, but it lost less than lay above the view; the reader was reading
    // the record after it, and its head must not be pulled 1,980px down onto them.
    assert.deepEqual(pick(item(1900, null, -1980), { ...onItem, top: -1980, height: 2000 }), ["item", -1980], "a sliver that lost less than lay above the view keeps its top (#s977)");
    assert.deepEqual(pick(item(30, null), { ...onItem, top: 12, height: undefined }), ["item", 12], "a landing on screen is kept whatever the item's height (#s977)");
    assert.deepEqual(pick(item(30, null), { ...onItem, top: -50, height: undefined }), ["item", -50], "…and a landing not yet placed, which has no height, is not judged folded; once placed it has one (`readLanding`, below, #s979)");
    const lined = Object.create(VirtualWindow.prototype);
    lined.headLine = () => 120;
    assert.deepEqual(pick(item(30, hidden), inRow, lined), ["item", 120], "a page with a bar over its top lands the folded head on its own line (#s977)");
    assert.equal(vw.heldRow(item(1000, hidden), inRow), null, "heldRow answers no row for a hidden one (#s977)");
    // The placement, driven: a document scrolled to 1000 with the record at -426 on screen.
    const placing = (it, w = vw) => Object.assign(w, { frame: { scrollTop: () => 1000, viewportTop: () => 0 }, mount: { children: [it] } }).offsetOf(inRow);
    assert.equal(placing(item(1000, shown)), 1000, "offsetOf over an unchanged row is the offset the reader is at (#s977)");
    assert.equal(placing(item(1000, hidden)), 1000, "…over a hidden row in an item that did not fold, the item's own top holds the reader (#s977)");
    assert.equal(placing(item(30, hidden)), 574, "…and over a folded item it puts the item's head at the view's top, not 426px above it (#s977)");
    assert.equal(placing(item(30, hidden), lined), 454, "…or at the page's line (#s977)");
    // #s979: a held landing is read at the layout its placement left (`readLanding`), as any anchor
    // is: its item's height, and when a row holds it, the item's own top above that row. A session
    // reopened 426px into a 1000px record, then collapse-all, left the record's head wholly above
    // the view, as #s977 did for an anchor the reader scrolled to.
    const landing = over => ({ source: "anchor", key: "u5", index: 5, block: null, blockTop: 0, top: -426, at: null, commanded: true, ...over });
    const read = (it, position, w = Object.create(VirtualWindow.prototype)) => { w.mount = { children: [it] }; w.frame = { viewportTop: () => 0, clientHeight: () => 800, ...w.frame }; w.readLanding(position); return position; };
    const restored = read(item(1000, null), landing());
    assert.deepEqual([restored.top, restored.height], [-426, 1000], "a landing held by its item keeps its top and takes the item's height once placed (#s979)");
    assert.deepEqual(pick(item(30, null), restored), ["item", 0], "…so collapse-all folding its record under the reader lands the head on the page's line (#s979)");
    // A hit revealed at -60 in row "1", the row 366px into the record.
    const revealed = read(item(1000, shown), landing({ block: "1", blockTop: -60, top: -60 }));
    assert.deepEqual([revealed.top, revealed.itemTop, revealed.blockTop, revealed.height], [-60, -426, -60, 1000], "a landing held by its row keeps the row's line, and takes its item's own top above the row and the item's height (#s979)");
    assert.equal(revealed.blockHeight, 300, "…and the row's height, so a code-size step can scale the row's share above the view (#s1002)");
    assert.deepEqual(pick(item(30, hidden), revealed), ["item", 0], "…so a fold that hides the row and folds the item lands its head on the line, not a sliver of it at the row's (#s979)");
    // The review of #s979: a row jumped to ON the line, `within` px into a 500px record. Collapse-all
    // hides the row and folds the record to 30px, which still reaches into the view: its head lands
    // on the row's line, as before #s979, not `within` above it (under the classic bar at 120, or
    // past the view's top at the shell's 18).
    for (const [line, within] of [[120, 40], [120, 100], [18, 28]]) {
      const row = { getBoundingClientRect: box(line, 60) };
      const jumped = read(item(500, row, line - within), landing({ block: "1", blockTop: line, top: line }));
      assert.deepEqual([jumped.top, jumped.itemTop], [line, line - within], `a row landed on the line keeps it, its item's own top read apart (${line}, ${within}, #s979)`);
      assert.deepEqual(pick(item(30, hidden, line - within), jumped), ["item", line], `…so a fold that hides the row and still reaches into the view puts the head on the row's line (${line}, ${within}, #s979)`);
      const after = read(item(30, hidden, line), jumped);
      assert.deepEqual([after.top, after.itemTop, after.height], [line, null, 30], `…held there by the item from then, its own top now that line (${line}, ${within}, #s979)`);
      assert.deepEqual(pick(item(30, hidden, line), after), ["item", line], `…and judged there again (${line}, ${within}, #s979)`);
    }
    // The placement folded it: the check after it and every later placement must keep the head there.
    const folded = read(item(30, null, 0), landing({ height: 1000 }));
    assert.deepEqual([folded.top, folded.block, folded.height], [0, null, 30], "a landing the placement folded is held from there by its head on the line (#s979)");
    assert.deepEqual(pick(item(30, null, 0), folded), ["item", 0], "…and is judged there again, not put back at -426 with its new height (#s979)");
    const foldedRow = read(item(30, hidden, 120), landing({ block: "1", blockTop: -60, top: -60, itemTop: -426, height: 1000, fallback: { source: "model", index: 5, offset: 60, at: null } }), lined);
    assert.deepEqual([foldedRow.top, foldedRow.itemTop, foldedRow.block, foldedRow.blockTop, foldedRow.fallback.offset], [120, null, null, 0, -120], "…on the page's own line: the hidden row it held is dropped, and the model form it falls back on names that line (#s979)");
    const sliver = read(item(1900, null, -1980), landing({ top: -1980, height: 2000 }));
    assert.deepEqual([sliver.top, sliver.height], [-1980, 1900], "a landing that lost less than lay above the view keeps its top and takes its new height (#s979)");
    // The width rescale (#s913) and the code-size step (#s982) read those heights: a placed landing's
    // share above the view is scaled, its row's where a row holds it.
    const narrowed = (it, position) => Object.assign(Object.create(VirtualWindow.prototype), { mount: { children: [it] } }).rescaled(position);
    assert.equal(narrowed(item(500, null), landing({ height: 1000 })).top, -213, "a placed landing's share above the view is scaled at a width change, as any anchor's is (#s979)");
    assert.equal(narrowed(item(500, shown), revealed).blockTop, -60, "…one held by its row whose height did not change keeps the row's line (#s1002)");
    const taller = { getBoundingClientRect: box(-60, 600) };
    assert.equal(narrowed(item(1300, taller), revealed).blockTop, -120, "…and one whose row took twice its height keeps the row's share above the view, as a reader's anchor does (#s1002)");
    assert.equal(narrowed(item(500, shown), landing({ block: "1", blockTop: -60, top: -60, itemTop: -426, height: 1000 })).blockTop, -60, "…while one with no row height read keeps the row's line (#s979)");
    assert.equal(narrowed(item(500, null), landing({ block: "1", blockTop: -60, top: -60, itemTop: -426, height: 1000 })).top, -60, "…as does its item once the row is gone: that `top` is the row's line, not a share of the item (#s979)");
    assert.equal(narrowed(item(500, null), landing()).top, -426, "…and one not yet placed is returned as it is (#s979)");
    // #s986: the band a bar over the view's top covers counts as above the view. The classic page's
    // shape: a bar to 78, the line at 120, a record read 9px down with its head under the bar.
    const barred = Object.assign(Object.create(VirtualWindow.prototype), { headLine: () => 120, coveredBand: () => 78, frame: { clientHeight: () => 800 } });
    const atNine = { ...onItem, top: 9, height: 900 };
    assert.deepEqual(pick(item(30, null, 9), atNine, barred), ["item", 120], "a record folded to end under the bar has folded under the reader: its head lands on the line, in sight (#s986)");
    assert.deepEqual(pick(item(30, null, 9), atNine), ["item", 9], "…where judged against the view's own top it was kept, hidden under the bar (#s986)");
    assert.deepEqual(pick(item(30, null, 60), { ...atNine, top: 60 }, barred), ["item", 60], "a record folded to reach below the bar keeps its top (#s986)");
    assert.deepEqual(pick(item(30, null, 9), { ...atNine, height: 90 }, barred), ["item", 9], "…and so does one that lost less than lay above the band's edge (#s986)");
    assert.deepEqual(pick(item(30, null, 120), { ...atNine, top: 120 }, barred), ["item", 120], "…and one landed on the line below the bar is never judged folded (#s986)");
    // #s1003: the share a code-size step or a width change keeps is the one above the band's edge,
    // where the anchor was picked, so the line just below the bar keeps its place. A record read
    // 426px into, 1000px tall then 500px: scaled about the view's own top it went to -213, and the
    // line under a bar to 78 moved 39px.
    const scaled = (it, position) => Object.assign(Object.create(VirtualWindow.prototype), { coveredBand: () => 78, frame: { clientHeight: () => 800 }, mount: { children: [it] } }).rescaled(position);
    assert.equal(scaled(item(500, null), onItem).top, -174, "a record's share above the band's edge is kept at its new height (#s1003)");
    assert.equal(scaled(item(500, null, 40), { ...onItem, top: 40 }).top, 59, "…one that begins under the bar is scaled too: its top is out of sight (#s1003)");
    assert.equal(scaled(item(500, null, 100), { ...onItem, top: 100 }).top, 100, "…and one that begins in sight keeps its line (#s1003)");
    assert.equal(scaled(item(1000, { getBoundingClientRect: box(-60, 150) }), { ...inRow, blockHeight: 300 }).blockTop, 9, "…as a row's share does (#s1003)");
  }
  {
    // #s985: a step that reflows code holds the first thing that begins in sight below the band. A
    // pane (row "2") straddles the view's top under a 78px bar; of its lines, the fourth is the first
    // to begin below the bar, at 80.
    const rect = (top, height) => () => ({ top, bottom: top + height, height });
    let tops = [-100, -80, -60, 80, 100];
    const pane = { dataset: { blockIndex: "2" }, matches: sel => sel === "[data-block-index]", getBoundingClientRect: () => rect(-2000, tops[4] + 2020)(), querySelectorAll: () => lines };
    const lines = tops.map((_, i) => ({ matches: () => false, closest: () => pane, getBoundingClientRect: () => rect(tops[i], 20)() }));
    const unit = { dataset: { unitKey: "k", unitIndex: "4" }, getBoundingClientRect: () => rect(-2100, tops[4] + 2400)(), querySelectorAll: () => [pane, ...lines], querySelector: () => pane, contains: el => el === pane };
    const vw = Object.assign(Object.create(VirtualWindow.prototype), { mount: { children: [unit] }, frame: { viewportTop: () => 0, clientHeight: () => 800, scrollTop: () => 4000 }, coveredBand: () => 78, lineSelector: () => ".line" });
    const note = vw.noteReflow();
    assert.deepEqual(note, { key: "k", index: 4, block: "2", line: 3, sat: 80 }, "a reflow step notes the first code line that begins below the bar, by its record, row and number (#s985)");
    // Wrapping: every line above it took three rows, so it sits 3000px lower in its pane, which has
    // not moved. Held, the pane goes up by as much and the line keeps its 80.
    tops = [-100, -80, -60, 3080, 3140];
    const p0 = { source: "anchor", key: "k", index: 4, top: -2100, height: 2400, block: "2", blockTop: -2000, blockHeight: 2100, itemTop: -2100, at: 4000, fallback: null };
    const held = vw.relined(p0, note);
    assert.deepEqual([held.block, held.blockTop, held.blockHeight, held.top, "itemTop" in held], ["2", -5000, 5160, -5100, false], "…and holds that line on its line once the pane has moved: its row is placed by it (#s985)");
    assert.equal(vw.relined({ ...p0, commanded: true }, note).blockTop, -2000, "…but a landing in force keeps its own line (#s985)");
    assert.equal(vw.relined(p0, { ...note, line: 9 }).blockTop, -2000, "…and a line that is gone leaves the anchor as it was (#s985)");
    // Nothing begins in sight: the pane fills the view below the bar.
    tops = [-100, -80, -60, 900, 920];
    assert.equal(vw.noteReflow(), null, "where nothing begins in sight there is no note, and the step holds as any change does (#s985)");
  }
  assert.match(engine, /const relined = shown && !returning && p0 && p0\.source === "anchor" && options\.reflow \? this\.relined\(p0, options\.reflow\) : null;\n\s*if \(relined\) \{ if \(relined !== p0\) drift = 0; p0 = relined; \}/, "a position held by a reflow note is where the reader is now: the scroll they made since `P` was read is not added again as drift (#s985)");
  assert.match(engine, /const row = this\.heldRow\(item, position\);\n\s*if \(row\) \{\n\s*const blockTop = scale\(/, "the width rescale scales the row `heldRow` answers (#s977)");
  assert.match(engine, /const \{ element, sat \} = this\.held\(item, p0\);\n\s*const row = element === item \? null : element;/, "…and I7 measures what the placement held, never a hidden row's zero rect (#s977)");
  assert.match(engine, /const want = sat - drift;/, "…against where the placement held it (#s977)");
  assert.match(engine, /const moved = p0 && p0\.at != null && !p0\.commanded && !this\.inFlight\(\) && !returning \? startTop - p0\.at : 0;/, "no drift while a smooth write travels");
  assert.match(engine, /let smooth = !!options\.smooth \|\| this\.inFlight\(\);/, "…and a placement then is issued smooth again, toward the recomputed destination");
  // The commanded hold: kept while the anchor resolves at its index, released on the reader's signal.
  assert.match(engine, /if \(held && this\.anchorResolves\(held\)\) \{ this\.readLanding\(held\); held\.at = this\.inFlight\(\) \? this\.wrote\.to : this\.readTop\(\); held\.width = this\.mount\.getBoundingClientRect\(\)\.width; held\.seen = performance\.now\(\); return; \}/, "a landing the reader asked for is held through every later transaction, read at its width and time as any `P` is (#s886), and at its item's height (#s979)");
  assert.match(engine, /anchorResolves\(position\) \{\n\s*if \(position\.source !== "anchor"\) return false;/, "…never through the fallback (a held model form across measures is #191 again)");
  assert.match(engine, /this\.forgetWrites\(\);\n\s*\/\/[^\n]*\n\s*this\.releaseHold\(\);\n\s*const at = event/, "…released by the reader's own scroll");
  assert.match(engine, /this\.forgetWrites\(\);\n\s*this\.releaseHold\(\);\n\s*\}/, "…and by any input");
  // Intent is the page's, never invented; the follow decision once, at the destination.
  assert.match(engine, /command\(cause, position, options = \{\}\) \{\n\s*if \(!this\.count \|\| !position\) return false;\n(?:\s*\/\/.*\n)*\s*const unheard = options\.intent \? this\.unheardWrite\(\) : null;\n\s*if \(options\.intent\) this\.markIntent\(\);/, "a commanded move stamps intent only when the page says so (v1.254.0), keeping a write no event reported for a command that writes nothing (#s1081)");
  assert.match(engine, /const following = options\.pin === "drop" \? false : wasFollowing && options\.pin !== "acquire" \? gap <= this\.slacks\.hold : gap <= this\.slacks\.acquire;\n\s*if \(following !== this\.following\) this\.following = following;\n\s*if \(following !== wasFollowing\) this\.followChanged\(\);/, "…keeps the pin within the hold slack, acquires it at the true end, drops it wherever a search step lands (#s762), and announces a change once");
  assert.match(engine, /holdThrough\(mutate\) \{\n\s*return this\.transact\("hold", \{ mutate, measure: true \}\);/, "a fold hold is a transaction on the reader's own position — not on the head (a head above the viewport holds nothing, #176) and not a landing");
  assert.match(engine, /scrollTo\(y, options = \{\}\) \{\n\s*if \(!this\.count\) return false;\n\s*return this\.command\("move", this\.modelAt\(Math\.max\(0, y\)\), options\);/, "an offset move is a model position — never held");
  assert.match(engine, /if \(block != null\) \{ position\.block = String\(block\); position\.blockTop = top; \}/, "a landing given with a row goes in blockTop, which is what offsetOf reads for a row");
  assert.match(engine, /const shift = element\.getBoundingClientRect\(\)\.top - holder\.getBoundingClientRect\(\)\.top;/, "…and a revealed element's own offset inside its row is translated, since offsetOf places the row");
  // The pages call, exactly where the old code stamped.
  assert.match(shell, /const top = this\.groupLanding\(index, recordIndex, reveal\);\n\s*const refine = top == null && !this\.transacting;\n\s*this\.jumpTo\(\{ index, block: recordIndex, top: top \?\? this\.landing \}, \{ dirtyFrom: index, intent: true, pin, decide: refine \? false : undefined \}\);\n\s*if \(refine\) this\.jumpTo\(\{ index, block: recordIndex, top: this\.groupLanding\(index, recordIndex, reveal\) \?\? this\.landing \}, \{ intent: true, pin \}\);/, "the shell's jump lands the record row at the landing, stamped as before, and inside a process group below the group's head (#s759), a landing measured only once the jump has mounted the group leaving the pin to the second");
  assert.match(shell, /if \(reveal === "search" \|\| this\.units\[index\]\?\.type !== "process"\) return landing;/, "…a search hit keeping the plain landing, its mark landed below the head afterwards (#s267)");
  assert.match(shell, /return height > 0 \? Math\.max\(landing, Math\.ceil\(stuckTop\(head\) \+ height\) \+ GROUP_HEAD_GAP\) : null;/, "…below the head where it sticks, under the desktop's turn bar since #s1054, and never above the plain landing");
  assert.match(viewSrc, /viewport\.jumpToRecord\(turns\[next\]\.from, "turn", "acquire"\)/, "…and a turn step keeps following only where it lands at the end (#s502)");
  assert.match(classic, /goToId\(id, "acquire"\);/, "…on the classic page too");
  // A search's or a filter's step keeps the pin nowhere (#s762): kept at the end of a live session,
  // the next turn carried the hit the reader asked for off the top.
  assert.match(viewSrc, /const landed = viewport\.jumpToRecord\(recordIndex, reveal, \["search", "filter", "top", "failure", "hash", "task", "agent", "artifact"\]\.includes\(reveal\) \? "drop" : reveal === "turn" \? "acquire" : undefined\);/, "a search's or a filter's step drops the follow pin wherever it lands (#s762), and so do the control to the top (#s967), a press on a count of failed calls (#s1054), a link, a task's jump and an agent's jump (#s1070), and the preview pane's jump to an artifact (#s1075); a click on a turn keeps it only at the true end, as a turn step does (#s1075, #s502)");
  // The control to the top (#s967, the owner's decision s969) is a commanded jump to the first record
  // at the very top, the follow pin dropped, never a scroll the follow rule would heal.
  assert.match(viewSrc, /function goToTop\(\) \{\n\s*if \(recordState\.units\.length\) jumpOrFetch\(recordState\.units\[0\]\.from, "top"\);\n\}/, "the session menu's row to the top goes through jumpOrFetch, held behind a head still loading (#s967)");
  assert.match(shell, /if \(reveal === "top"\) return this\.jumpTo\(\{ index, top: this\.contentTop\(\) \}, \{ intent: true, pin \}\);/, "…which lands the first record at the content's top (#s967)");
  assert.match(classic, /vw\.jumpTo\(\{ index: 0, top: vw\.contentTop\(\) \}, \{ intent: true, pin: "drop" \}\)/, "…and the classic page's ⤒ does the same (#s967)");
  assert.match(viewSrc, /revealElement\(mark, \{ top: [^\n]*, pin: "drop" \}\);/, "…and so does the landing on its mark, which would acquire it at the true end");
  assert.match(classic, /goTo\(m, true, !!had, "drop", band\);\n\s*\} else if \(el\) \{\n\s*goTo\(el, true, !!had, "drop", band\);/, "…on the classic page too");
  assert.match(classic, /if \(m\) keyboardDownIfHidden\(m, band\);[^\n]*\n(?:\s*\/\/[^\n]*\n)*\s*if \(unheard\) vw\.keepUnheardWrite\(unheard\);\n(?:\s*\/\/[^\n]*\n)*\s*setFollowing\(false\);\n(?:\s*\/\/[^\n]*\n)*\s*if \(m \|\| el\) holdLandedTurn\(records\[hr\.rec\]\.id\);\n\s*spy\(\);\n\s*\}\n\s*\/\/ #102: visible prev\/next steppers/, "…whose step keeps the tail write no event has reported where it wrote nothing (#s1087), settles the pin to off, not to where it landed, then holds its hit's turn on the bar where the landing is final, after the keyboard (#s1039)");
  assert.match(classic, /function stepHit\(dir\) \{\n(?:[^\n]*\n)*?\s*var unheard = vw\.unheardWrite\(\);\n\s*vw\.markIntent\(\);/, "…and which reads that write before its own stamp forgets it, as command() does for a stamp it is given (#s1087, #s1081)");
  assert.match(classic, /goToId\(id, "drop", band\);\n\s*setFilterCur\(id\);/, "…and whose filter's step drops it as the shell's does");
  // A search ended at the true end follows the end again: its steps took the pin.
  assert.match(viewSrc, /recordState\.search = query;\n\s*if \(wasSearching && !query && !tools\.length\) followAtTrueEnd\(\);/, "a search ended at the session's true end gives the pin back (#s762)");
  assert.match(viewSrc, /function followAtTrueEnd\(\) \{\n\s*if \(viewport\.following \|\| !recordState\.units\.length \|\| viewport\.gapToBottom\(\) > viewport\.slacks\.acquire\) return;\n\s*viewport\.following = true;\n\s*viewport\.followChanged\(\);\n\s*\}/, "…only there, the true end a jump to the end acquires it at");
  assert.match(classic, /function followAtTrueEnd\(\) \{\n\s*if \(vw\.following \|\| !records\.length \|\| vw\.gapToBottom\(\) > vw\.slacks\.acquire\) return;\n\s*setFollowing\(true\);\n\s*vw\.followChanged\(\);\n\s*\}/, "…on the classic page too, announced as a scroll's change is");
  assert.match(classic, /var wasSearching = !!searchNeedle \|\| !!searchScope \|\| !!searchTools \|\| hitRecs\.length > 0;\n\s*showQNav\(false\);\n\s*clearHl\(\);/, "…for a search that was running, read before clearHl empties the needle and the scope, a last query with no hits included");
  assert.match(classic, /if \(wasSearching\) followAtTrueEnd\(\);\n\s*return;\n\s*\}\n\s*if \(wasSearching && !q\.lc && !q\.set && !\(q\.tools && q\.tools\.length\)\) followAtTrueEnd\(\);/, "…when its box empties or holds too little to search");
  // Every other commanded move ends a step's hold on the current turn (#s487 review): one that moves
  // nothing left the bar naming a turn the reader had moved away from. A move to a turn's own record
  // (a click on a turn in the list or on the bar) sets it to that turn instead (second review).
  assert.match(viewSrc, /function jumpToRecord\(recordIndex, reveal\) \{\n  stepLanded = null;\n  const landed = viewport\.jumpToRecord\(recordIndex, reveal, [^\n]*\);\n  if \(landed && reveal === "turn"\) holdTurn\(recordState\.units\.find\(unit => unit\.type === "user" && unit\.from === recordIndex\)\);\n  return landed;\n\}\nfunction revealElement\(element, options\) \{\n  stepLanded = null;\n  return viewport\.reveal\(element, options\);\n\}/, "…the shell's through two wrappers that end it, the jump to a turn's own record setting it to that turn");
  assert.match(viewSrc, /if \(!viewport\.jumpToRecord\(turns\[next\]\.from, "turn", "acquire"\)\) return;\n  holdTurn\(turns\[next\]\);/, "…as the turn step's own landing does");
  assert.match(viewSrc, /if \(textual\) \{ markSearch\(\); landOnCurrentMark\(\); \}\n  if \(textual && keyboardHidesLandedHit\(\)\) byId\("transcriptSearchInput"\)\.blur\(\);\n/, "a phone's search step that leaves its hit under the find pill and the keyboard at the transcript's end puts the keyboard down, as the classic page's does (#s1042, #s996)");
  assert.match(viewSrc, /function keyboardHidesLandedHit\(\) \{\n(?:  \/\/[^\n]*\n)*  if \(!sessionView\.classList\.contains\("keyboard-up"\)\) return false;\n  if \(!phoneSearch/, "…first only where the ride counted something covering the page's foot, read without a layout: the phone query matches a narrow desktop window too, where nothing may cover it (#s1042 review)");
  assert.match(viewSrc, /if \(reveal === "search"\) \{ markSearch\(\); landOnCurrentMark\(\); \}\n  if \(reveal === "search" && keyboardHidesLandedHit\(\)\) byId\("transcriptSearchInput"\)\.blur\(\); \/\/ [^;\n]*\n  if \(reveal === "search" \|\| reveal === "filter"\) holdLandedTurn\(record\);\n/, "…and a held search jump's landing asks it too, before the hold (#s1042 review)");
  assert.match(viewSrc, /function keyboardHidesLandedHit\(\) \{\n(?:  \/\/[^\n]*\n)*  if \(!sessionView\.classList\.contains\("keyboard-up"\)\) return false;\n  if \(!phoneSearch\.matches \|\| viewRoot\.active\(\) !== byId\("transcriptSearchInput"\) \|\| viewport\.gapToBottom\(\) > 1\) return false;\n  const mark = viewport\.window\.querySelector\("mark\.search-mark\.current"\);\n  return !!mark && mark\.getBoundingClientRect\(\)\.bottom > searchFloor\(viewport\.scroller\.getBoundingClientRect\(\)\);\n\}/, "…only on a phone, with the field focused, at the end, and with the hit's mark below what covers the transcript's foot (#s1042)");
  assert.match(viewSrc, /if \(textual\) \{ markSearch\(\); landOnCurrentMark\(\); \}\n(?:  if \(textual && [^\n]*\n)?(?:  \/\/[^\n]*\n)*  if \(recordState\.landed != null\) holdLandedTurn\(recordState\.landed\);\n\}/, "…and a search's or a filter's step, after its last move, sets it to the turn that holds its hit: at the session's end the end rule named the last turn (#s1041)");
  assert.match(viewSrc, /recordState\.landed = target != null && jumpToRecord\(target, "filter"\) \? target : null;\n {4}recordState\.landedAt = performance\.now\(\);\n(?: {4}\/\/[^\n]*\n)* {4}if \(recordState\.landed != null\) holdLandedTurn\(recordState\.landed\);\n  \} else if \(recordState\.filterHits\) \{\n {4}stepLanded = null;/, "…so does a filter's own landing as it is set, and clearing the filter drops it (#s1041)");
  assert.match(viewSrc, /if \(reveal === "search"\) \{ markSearch\(\); landOnCurrentMark\(\); \}\n(?:  if \(reveal === "search" && keyboardHidesLandedHit\(\)\) byId\("transcriptSearchInput"\)\.blur\(\); \/\/ [^;\n]*\n)?  if \(reveal === "search" \|\| reveal === "filter"\) holdLandedTurn\(record\);\n/, "…and a held search or filter jump once it lands (#s1041)");
  assert.match(viewSrc, /function holdLandedTurn\(recordIndex\) \{\n  const units = recordState\.units, at = unitAt\(recordIndex\);\n  let k = at;\n  while \(k >= 0 && units\[k\]\.type !== "user"\) k--;\n  if \(k >= 0\) holdTurn\(units\[at\], units\[k\]\);\n\}/, "…kept by the hit's own unit and naming the nearest user turn at or above it");
  assert.match(viewSrc, /stepLanded = \{ session: recordState\.session, key: unit\.key, top: [^\n]*, turn: turn\.key \};/, "…a hold keyed by one unit's row and naming a turn");
  assert.match(viewSrc, /if \(unit\.key === at\.turn\) return index;/, "…which the bar reads (#s1041)");
  assert.match(viewSrc, /SCROLL_KEYS\.has\(event\.key\) && !editable\(target\)\)\) \{ letGoOfTheTurn\(\); setTurnsFollow\(true\); \}/, "…and the reader's input on the transcript ends, repainting the bar where it moved nothing (#s1041)");
  assert.equal((viewSrc.match(/viewport\.jumpToRecord\(/g) || []).length, 2, "…which every jump to a record but the turn step's own goes through");
  assert.equal((viewSrc.match(/viewport\.reveal\(/g) || []).length, 2, "…and every reveal but a head step's, which moves within the turns");
  assert.match(classic, /function goTo\(target, instant, keepIfVisible, pin, band\) \{\n\s*if \(!target\) return;\n(?:\s*\/\/[^\n]*\n)*\s*if \(pin !== "acquire"\) stepLanded = null;/, "…the classic page's in goTo");
  assert.match(classic, /function goToId\(id, pin, band\) \{\n\s*var ti = idIndex\[id\];\n\s*if \(ti == null\) return;\n\s*if \(pin !== "acquire"\) stepLanded = null;/, "…in goToId");
  assert.match(classic, /function landOn\(id, dy\) \{\n\s*var ti = idIndex\[id\];\n\s*if \(ti == null\) return false;\n\s*stepLanded = null;/, "…and in landOn");
  assert.match(classic, /function goToTurn\(id\) \{\n\s*stepLanded = null;\n\s*goToId\(id, "acquire"\);\n\s*holdTurn\(id\);\n\s*\}/, "…but a click on a turn sets it to that turn (a compaction's click only ends it), keeping the follow pin only at the true end, as a step does (#s1075, #s502)");
  assert.match(classic, /if \(e\.target\.closest\("#stickybar"\) && curTurn\) \{ goToTurn\(curTurn\.id\); return; \}\n\s*var si = e\.target\.closest\("\.side-item, \.side-epoch"\);\n\s*if \(si\) goToTurn\(si\.dataset\.t\);/, "…on the bar or in the sidebar");
  assert.match(classic, /goToId\(id, "acquire"\);\n\s*holdTurn\(id\);/, "…as the turn step's own landing does");
  assert.match(classic, /function holdTurn\(id\) \{\n\s*var rec = records\[idIndex\[id\]\];\n\s*var e = document\.getElementById\(id\);\n\s*if \(!rec \|\| rec\.turn == null \|\| !e\) return;\n\s*stepLanded = \{ id: id, top: e\.getBoundingClientRect\(\)\.top, turn: id \};\n\s*spy\(\);/, "…and only for a turn's own record, which is its own kept turn, the bar repainted at once");
  assert.match(classic, /goToId\(id, "drop", band\);\n\s*setFilterCur\(id\);\n(?:\s*\/\/[^\n]*\n)*\s*holdLandedTurn\(id\);/, "…and a filter's landing, set or stepped, sets it to the turn that holds its hit: at the filtered page's end the end rule named the last turn (#s1038)");
  assert.match(classic, /function holdLandedTurn\(id\) \{\n\s*var ti = idIndex\[id\];\n\s*if \(ti == null\) return;\n\s*var e = document\.getElementById\(records\[ti\]\.id\), tk = ti;\n\s*while \(tk >= 0 && records\[tk\]\.turn == null\) tk--;\n\s*if \(!e \|\| tk < 0\) return;\n\s*stepLanded = \{ id: records\[ti\]\.id, top: e\.getBoundingClientRect\(\)\.top, turn: records\[tk\]\.id \};\n\s*spy\(\);/, "…kept by the hit's own record, which is mounted where its turn's header may not be, beside the turn it names (#s1038, #s1040)");
  assert.match(classic, /if \(!sel\) \{\n\s*stepLanded = null; \/\/[^\n]*\n\s*setFilterCur\(null\);/, "…and clearing the filter drops it, rather than leaving it to the position keep (#s1038)");
  assert.match(classic, /var ti = idIndex\[at\.id\];\n\s*if \(ti == null\) return null;\n\s*while \(ti >= 0 && records\[ti\]\.turn == null\) ti--;\n\s*return ti >= 0 && records\[ti\]\.id === at\.turn \? records\[ti\] : null;/, "…which the bar reads only while the held record's own turn is still the kept one: a pickup passes a held block id to the next record, across a turn record where it keeps the place, and the hold lapses (#s1038, #s1040)");
  assert.doesNotMatch(classic, /idIndex\[at\.turn|return at\.turn|getElementById\(at\.turn/, "…the kept turn only compared, never returned or looked up: a pickup can leave it away from the held place (#s1040)");
  assert.match(classic, /window\.addEventListener\(ev, function \(e\) \{\n\s*if \(!onTranscript\(e\.target\)\) return;/, "…and the reader's input ends it only on the transcript, as the shell's does");
  assert.match(classic, /function onTranscript\(t\) \{\n\s*return !\(t instanceof Element && t\.closest\("#sidebar, #taskpanel, #toolmenu, #agentmenu, #taskmenu, #artifactmenu, \.lb-stage"\)\);\n\s*\}/, "…the window's, short of the panels and the top bar's menus, which scroll themselves, and the full-size image, which zooms and pans (#s526)");
  assert.match(classic, /function pansImage\(e\) \{\n\s*return !e\.metaKey && !e\.ctrlKey && !e\.altKey && \(e\.key === "ArrowUp" \|\| e\.key === "ArrowDown"\) &&\n\s*!!document\.querySelector\('\.lightbox \.lb-stage\[data-pannable="yes"\]'\);\n\s*\}/, "…whose image an unmodified ArrowUp or ArrowDown pans once it is zoomed past its box, as the image view takes them");
  assert.match(classic, /\(SCROLL_KEYS\[e\.key\] && !shared\.isEditable\(e\.target\) && !pansImage\(e\)\)\) \{\n\s*if \(stepLanded\) \{ stepLanded = null; spy\(\); \}\n\s*\}/, "…so such a key keeps the hold; letting go repaints the bar once per hold, since at the end the input moves nothing and no scroll runs the spy (#s1039)");
  assert.match(classic, /var at = curTurn \? turns\.indexOf\(idIndex\[curTurn\.id\]\) : -1;/, "…whose turn step counts from the turn its bar names, as the shell's does (#s503)");
  assert.match(classic, /var cur = landedTurn\(\);\n\s*if \(!cur && records\.length\) \{/, "…and whose bar keeps the turn a step landed while the view stays where the step left it");
  assert.match(shell, /this\.jumpTo\(\{ key: memory\.key, index, top: memory\.top \}, \{ dirtyFrom: changedUnit \}\);/, "…its memory restore is a landing with no stamp");
  assert.doesNotMatch(shell, /toBottom\(/, "…and the pill is the engine's follow, with no wrapper left on the shell");
  assert.match(viewSrc, /byId\("jumpToBottom"\)\.onclick = \(\) => \{ stepLanded = null; setTurnsFollow\(true\); viewport\.follow\(\{ intent: true \}\); \};/, "…called from the pill itself (which locks the Turns pane to the session again, #s207, and ends a turn step's hold on the current turn, #s487)");
  assert.match(viewSrc, /viewport\.pageBy\(direction, \{ intent: true \}\);/, "paging is the engine's, stamped as before");
  assert.match(viewSrc, /viewport\.reveal\(heads\[next\], \{ top: 160, smooth: true, intent: true \}\);/, "a stepped head is revealed smoothly — the classic page's rule, stamped as before");
  assert.match(viewSrc, /revealElement\(nested, \{ top: viewport\.groupLanding\(unitAt\(index\), index, "hash"\) \?\? viewport\.landing, pin: "drop" \}\);/, "a nested hash landing is a reveal, where a jump lands a record: below the turn bar and a process's own head (#s988), the follow pin kept dropped, the true end included (#s1075)");
  assert.match(classic, /function landOnLink\(\) \{\n[^}]*?\n\s*goToId\(id, "drop"\);\n\s*paintBadge\(\);\n\s*\}/, "the classic page\x27s deep link never takes the follow pin, the true end included (#s1075)");
  assert.match(classic, /setTimeout\(function \(\) \{ pendingLink = \{ id: hid, at: performance\.now\(\) \}; landOnLink\(\); \}, 150\);/, "…it is looked for once the page has run…");
  assert.match(classic, /spy\(\);\n\s*landOnLink\(\);\n\s*\}\n\s*var newCount = 0;/, "…and again at each apply, so a record that comes later is landed on (#s1305)…");
  assert.match(classic, /consume\(t\); spy\(\); landOnLink\(\);/, "…an exported bundle\x27s own read of its records included");
  assert.match(classic, /withChain\(records\[ti\], id, function \(n\) \{ if \(isFoldRec\(n\)\) \{ n\.open = 1; keepFold\(n\.id, true\); \} \}\);/, "the chain goToId opens is kept as the reader's own, so a live update's re-emission of the turn does not shut it over the landing (#s1075, as the app shell's revealNavigationContext keeps it in its folds)");
  assert.match(classic, /function keepFold\(id, open\) \{\n\s*if \(!id\) return;\n\s*userFolds\[id\] = open \? 1 : 0;\n\s*if \(filter\) filterFolds\[id\] = 1;\n\s*\}/, "a fold set while a filter is on is remembered as the reader's under it (#s1368)");
  assert.match(classic, /if \(isFoldRec\(rec\) && !filterFolds\[rec\.id\]\) rec\.open = 1;/, "…so an arrival, which opens the hits' folds again, leaves it");
  assert.match(classic, /eachFoldRec\(function \(b\) \{ if \(b\.id\) savedFolds\[b\.id\] = b\.open \? "1" : "0"; \}\);\n\s*savedUserFolds = Object\.assign\(\{\}, userFolds\);/, "…so setting the filter snapshots those overrides with the folds, since its own landing writes there (#s1075 review)");
  assert.match(classic, /if \(savedUserFolds\) \{ userFolds = savedUserFolds; savedUserFolds = null; \}/, "…clearing it puts them back, so a fold the filter opened stays shut after a reload, as the app shell's clear puts back its whole folds map (#s1075 review)");
  assert.match(classic, /folds: savedUserFolds \|\| userFolds,/, "…and a reload while it is set saves the overrides it found, since a reload ends the filter (#s1075 review)");
  assert.match(viewSrc, /revealElement\(mark, \{ top: Math\.min\(120, ceiling - view\.top \+ Math\.min\(space \/ 3, Math\.max\(0, space - box\.height\)\)\), pin: "drop" \}\);/, "…and so is a search mark below the fold (#s248: a third into the space above the floor, #s263: below the turn bar)");
  assert.match(classic, /vw\.jumpTo\(\{ index: ti, top: GOTO_Y \}, \{ dirtyFrom: ti, intent: true, pin: pin \}\);/, "goToId is one landing, stamped");
  assert.match(classic, /band = band \|\| visibleBand\(\);\n\s*withChain\(records\[ti\], id, [^\n]*\n(?:\s*\/\/[^\n]*\n)*\s*vw\.jumpTo\(\{ index: ti, top: GOTO_Y \}[^\n]*\n\s*var target = document\.getElementById\(id\);\n\s*if \(target\) goTo\(target, true, false, pin, band\);/, "goToId lands by the band it read before its jump: read after it, iOS has the top bar where the page had it (#s1034)");
  assert.match(classic, /var band = visibleBand\(\);\n\s*computeFilterHits\(\);\n\s*vw\.rebuildPrefix\(\);\n\s*refreshWindow\(\);\n\s*updateView\(\);\n(?:\s*\/\/[^\n]*\n)*\s*filterCurId = null;\n\s*filterNav\(0, band\);/, "…and setting a filter lands its first hit by the band it read before it shrank the page: read after, iOS has the top bar where the page had it (#s1036)");
  assert.match(classic, /function filterNav\(dir, band\) \{/, "…which filterNav hands to goToId (#s1036)");
  assert.match(classic, /if \(target\) goTo\(target, true, false, pin, band\);\n(?:\s*\/\/[^\n]*\n)*\s*if \(target\) keyboardDownIfHidden\(target, band, true\);/, "goToId puts the search field's keyboard down where its target's first line would not show, by the band it read before its jump, as a search step does (#s1037)");
  assert.match(classic, /vw\.jumpTo\(\{ index: ti, top: dy \}, \{ intent: true \}\);/, "landOn is one landing, stamped as it always was");
  assert.match(classic, /vw\.jumpTo\(\{ index: idIndex\[anchorId\], top: anchorTop \}\);/, "a filter change re-lands the anchored record with no stamp");
  assert.match(classic, /vw\.scrollTo\(st\.y, \{ intent: true \}\);/, "a raw-offset restore is a move");
  assert.match(classic, /vw\.scrollBy\(-speed, \{ intent: true \}\);/, "the drag-select tick is a move, stamped per tick as before");
  assert.match(classic, /vw\.holdThrough\(apply\);/, "a fold toggle holds the reader through the engine, with no stamp");
  assert.match(classic, /if \(r\.top < 96 && r\.bottom > 96\) vw\.reveal\(h, \{ top: 104 \}\);/, "…and the sliver nudge is a reveal with no stamp (the audit reaches it by synthetic click)");
  assert.match(classic, /if \(moved\) vw\.reveal\(target, \{ top: landingLine\(target, band\), smooth: !instant, pin: pin \}\);/, "goTo is a reveal on the landing line inside the visible band (#s1001), smooth unless instant");
  assert.match(classic, /var moved = !\(keepIfVisible && inComfortableView\(target, band\)\);/, "goTo judges 'already in view' by the band the move read before its writes (#s1027)");
  assert.match(classic, /goTo\(m, true, !!had, "drop", band\);\n\s*\} else if \(el\) \{\n\s*goTo\(el, true, !!had, "drop", band\);[^\n]*\n\s*\}\n\s*if \(m\) keyboardDownIfHidden\(m, band\);/, "a search step lands and judges the keyboard by the band it read before matRecord could jump: read after a jump, iOS has the top bar where the page had it (#s1027)");
  assert.match(classic, /function keyboardDownIfHidden\(m, band, firstLine\) \{(?:\n[^\n]*){3}\n\s*var b = band \|\| visibleBand\(\), r = m\.getBoundingClientRect\(\);/, "…and keyboardDownIfHidden takes that band (#s1027)");
  assert.match(classic, /function visibleBand\(\) \{\n\s*var bar = \$\("topbar"\), turn = \$\("stickybar"\)[^\n]*\n(?:[^\n]*\n){3}\s*var cover = b \? b\.bottom : top, t = b && turn \? turn\.getBoundingClientRect\(\) : null;\n\s*if \(t && t\.height > 0\) cover = Math\.max\(cover, b\.top \+ \(parseFloat\(getComputedStyle\(turn\)\.top\) \|\| 0\) \+ t\.height\);\n\s*var clear = Math\.max\(top, cover\), ctop = clear \+ 8,/, "the visible band starts below the top bar and the turn bar stuck under it, lit or not, measured from the bar's top (#s1017)");
  assert.match(classic, /var bottom = firstLine \? Math\.min\(r\.bottom, r\.top \+ LINE_H\) : r\.bottom;\n(?:\s*\/\/[^\n]*\n)*\s*if \(r\.top >= b\.clear && bottom <= b\.foot\) return;/, "a hit under the bars is not shown, so the step that cannot move it out puts the keyboard down (#s1017); goToId's record is judged by its first line, a search mark whole (#s1037)");
  assert.match(classic, /if \(!b\.holds\) return Math\.max\(b\.origin \+ GOTO_Y, b\.cover \+ 8\);\n[^\n]*\n\s*var line = Math\.max\(b\.top \+ GOTO_Y, b\.ctop\);\n\s*if \(line \+ h <= b\.cfoot\) return line;/, "a landing is never above the comfortable band's top: the bars reach 111px of GOTO_Y's 120, and a taller turn bar must not send every jump to the third-of-band fallback (#s1017)");
  assert.match(classic, /vw\.reveal\(h, \{ top: 160, smooth: true, intent: true \}\);/, "stepHead is a smooth reveal, stamped: its key is no move of the view's by itself (#s905)");
  assert.equal((classic.match(/vw\.follow\(/g) || []).length, 3, "the badge, the restore's tail and a live open take the pin through the engine");
  assert.equal((classic.match(/vw\.follow\(\{ intent: true \}\);/g) || []).length, 1, "…and the badge alone is the reader's (#s1336)");
  console.log("#196 stage 4 cases passed");
}

// ── #196 stage 5: one records-change transaction, and no page names a window ────────────────
// A records change is `recordsChanged(mutate)`: the page's own model change runs INSIDE the
// transaction (P0 read before the sums move), the window is the one P0 asks for, the tail is
// placed by the same transaction while following, and a count of zero empties the window. A
// re-render is `rerender()`. No page source names a range, mounts, or clears (framework §4.11).
{
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const classic = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const shell = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  const app = shellSource; // both modules of the app shell (#s429)
  const pages = classic + shell + app;
  assert.doesNotMatch(pages, /\b(reconcile|rangeAround|rangeForScroll|mountRange|clearWindow|applyWindow|replaceMounted|setWindow)\(/, "no page names a window: the range is the engine's, from P0 (framework I11)");
  assert.match(engine, /recordsChanged\(mutate, after\) \{\n(?:\s*\/\/.*\n)*\s*let went = null;\n\s*let moved = null;\n\s*let bounded = null;\n\s*let rewrote = Infinity;\n\s*return this\.transact\("records", \{\n\s*mutate: \(\) => \{\n(?:\s*\/\/.*\n)*\s*const count0 = this\.count;\n\s*const tail0 = this\.tailSnapshot\(\);\n\s*const result = mutate \? mutate\(\) : undefined;\n(?:.*\n){0,3}?\s*const first = from == null \? Infinity : from;\n\s*rewrote = first;\n(?:.*\n){0,3}?\s*this\.pendingDelta = \{ count0, count1: this\.count, from: Math\.min\(first, count0\), tail0 \};\n(?:.*\n){0,2}?\s*return first;\n\s*\},\n\s*translate: p0 => \(moved \? this\.shiftPosition\(p0, moved\.from, moved\.shift, moved\.renamed\) : went \? this\.goAlong\(p0, rewrote, went\) : p0\),\n\s*dirtyFrom: from => bounded \|\| from,\n(?:\s*\/\/.*\n)*\s*range: p0 => \{\n\s*if \(!this\.count\) return \{ lo: 0, hi: 0 \};\n\s*const range = this\.rangeFor\(p0\);\n\s*return moved \|\| \(!bounded && rewrote < this\.hi\) \? range : this\.leadingEdge\(range\);\n\s*\},/, "the records transaction: the page's mutation, its return as dirtyFrom, the window from P0, an empty count empties the window — and the delta's shape taken around the mutation (#197), a prepend's shift in it (#314), and a bounded rewrite redraws only its run (#s277); during a touch glide an append or a run rewritten in place keeps the glide's leading edge (#s978)");
  // #s277 (design/slow-links.md §6.2–6.3): a placeholder is SIZED — never measured, never learned —
  // and follows the applied estimate wherever it moves; a bounded rewrite redraws its run alone.
  assert.match(engine, /measureMounted\(\) \{[\s\S]*?if \(this\.placeholderAt\(index\)\) continue;[\s\S]*?this\.learn\(index, height\);/, "a placeholder is skipped by the measure, so it never teaches the estimator (#s277)");
  assert.match(engine, /applyEstimates\(\) \{[\s\S]*?if \(moved\) this\.fitPlaceholders\(\);\n    return moved;/, "…and is redrawn wherever the applied estimate moves, inside that transaction (#s277)");
  assert.match(engine, /\(index < dirty\.from \|\| index >= dirty\.to\)/, "a mounted item is reused unless it lies in the rewritten run (#s277)");
  assert.match(engine, /if \(!this\.placeholderAt\(index\)\) continue;\n\s*const drawn = itemHeight\(child\), sums = this\.heightOf\(index\);/, "the check mode holds a placeholder to its height in the sums (#s277)");
  assert.match(engine, /const changed = options\.mutate \? options\.mutate\(\) : undefined;\n(?:.*\n){0,6}?\s*const dirtyFrom = typeof options\.dirtyFrom === "function" \? options\.dirtyFrom\(changed\) : options\.dirtyFrom;/, "…and `dirtyFrom` may be a function of what the mutation returned");
  // #314: a prepend moves the index space, not the reader — P0 is translated after the mutation and
  // before the window is chosen from it or the placement is derived from it.
  assert.match(engine, /const changed = options\.mutate \? options\.mutate\(\) : undefined;\n(?:\s*\/\/.*\n)*\s*if \(options\.translate\) p0 = options\.translate\(p0\);\n(?:.*\n)*?\s*const range = typeof options\.range === "function" \? options\.range\(p0\) : options\.range;/, "a prepend translates P0 before the range and the placement (#314)");
  assert.match(engine, /const rename = key => \(renamed && key && renamed\[key\]\) \|\| key;[\s\S]*?return after \? \{ \.\.\.after, key: rename\(after\.key\) \} : p;[\s\S]*?const translated = \{ \.\.\.p, index: index \+ shift, key: rename\(p\.key\) \};/, "a prepend renames the anchor's key when the page says the landing renamed its unit (#s277: the head's steps joined the tail's first group)");
  assert.match(engine, /shiftPosition\(p, from, shift, renamed = null\) \{\n\s*if \(!p \|\| p\.source === "tail" \|\| p\.source === "offset"\) return p;/, "…the tail stays the tail (#314)");
  assert.match(engine, /if \(options\.place === false \|\| options\.position === null\) return null;\n(?:.*\n){0,3}?\s*if \(this\.following\) return options\.tail === false \? null : TAIL;\n\s*if \(!this\.count \|\| this\.dragging\) return null;/, "the tail is P0 before the count is asked: a records change that fills an empty page while following starts from the tail");
  assert.doesNotMatch(engine, /options\.refresh|refresh: |, refresh[,)]|forceIndex|reconcile\(lo, hi|\bclearWindow\(/, "the `refresh` option, `forceIndex`, the page-facing reconcile and clearWindow are gone");
  assert.match(engine, /mountRange\(lo, hi, dirtyFrom = Infinity, p0 = null\) \{/, "mountRange takes the dirty index and P0 only");
  assert.match(engine, /rerender\(options = \{\}\) \{\n\s*if \(!this\.count\) return;\n\s*if \(options\.every\) this\.measuredNow\.clear\(\);\n\s*const reflow = options\.reflow \? this\.noteReflow\(\) : null;\n\s*this\.transact\("render", \{ range: p0 => p0 && p0\.source === "tail" \? this\.rangeAtEnd\(\) : \{ lo: this\.lo, hi: this\.hi \}, dirtyFrom: 0, reflow \}\);/, "rerender keeps the window and rebuilds everything mounted (a reflow noted first, #s985)");
  assert.match(engine, /if \(options\.decide === false\) \{ if \(this\.following !== wasFollowing\) this\.following = wasFollowing; this\.scheduleRemember\(\); return; \}/, "a landing another command refines does not decide the pin");
  // The tail's window is the END's screenful plus overscan above it (I11 for the tail), never a
  // landing's shape around the last record: no engine path mounts the tail through rangeAround.
  assert.match(engine, /rangeAtEnd\(\) \{\n\s*const height = this\.frame\.clientHeight\(\);\n\s*const total = this\.prefix\[this\.count\] \|\| 0;\n\s*return rangeForScroll\(this\.prefix, this\.count, Math\.max\(0, total - height\), height, this\.overscan\);/, "rangeAtEnd is the offset window at the largest offset");
  assert.match(engine, /if \(p0\.source === "tail"\) return this\.rangeAtEnd\(\);/, "rangeFor gives the tail the end's window");
  assert.match(engine, /this\.transact\("converge", \{ range: \(\) => this\.rangeAtEnd\(\), commanded: !!commanded,/, "the converge mounts the end's window");
  assert.doesNotMatch(engine, /rangeAround\(this\.count - 1\)/, "no engine path mounts the tail as a landing around the last record");
  // #201: what the cascade reads of a unit's neighbours comes from the model — the shell stamps
  // prev/next types on every unit root and re-stamps kept elements on a units swap — and every
  // sibling-keyed rule has its attribute twin in production.css, so a unit at the window's edge
  // measures what it measures with its neighbour mounted. The twins sit at equal or higher
  // specificity than the sibling rules, so where the DOM's neighbour and the model's disagree the
  // MODEL wins — right only because every path that changes the model re-stamps the kept
  // elements (the swap here, `postRender` on the classic page, and `rerender` rebuilds all). A
  // new mutation path must re-stamp too; these pins are where that shows.
  assert.match(shell, /renderItem\(index\) \{\n\s*const root = this\.stampNeighbours\(renderUnit\(this\.units\[index\], this\.state\), index\);\n\s*this\.actions\.drawn\?\.\(root\);\n\s*return root;\n\s*\}/, "a rendered unit is stamped with its neighbours' types, and painted as the window is before the engine compares it (#s755)");
  assert.match(shell, /stampNeighbours\(root, index\) \{\n\s*const prev = this\.units\[index - 1\], next = this\.units\[index \+ 1\];\n(?:\s*\/\/[^\n]*\n)*\s*if \(!prev\) delete root\.dataset\.prevType; else if \(root\.dataset\.prevType !== prev\.type\) root\.dataset\.prevType = prev\.type;\n\s*if \(!next\) delete root\.dataset\.nextType; else if \(root\.dataset\.nextType !== next\.type\) root\.dataset\.nextType = next\.type;/, "the stamps are the neighbours' unit types, cleared at the ends, and written only where they change (#s753)");
  assert.match(shell, /this\.units = units;\n(\s*\/\/.*\n)*\s*for \(const key of resized\) this\.measuredNow\.delete\(key\);\n(\s*\/\/.*\n)*\s*for \(const child of this\.window\.children\) this\.stampNeighbours\(child, Number\(child\.dataset\.unitIndex\)\);/, "a units swap re-stamps every kept element");
  assert.match(productionCss, /\.virtual-window>\*:has\(\+ \.process-surface\),\.virtual-window>\[data-next-type="process"\]\{margin-bottom:8px\}/, "the bottom margin before a process surface is keyed on the model too");
  assert.match(productionCss, /\.virtual-window>\.turn\.assistant\[data-prev-type="process"\]\{padding-top:4px\}/, "the tuck under a process surface is keyed on the model too");
  // Every rule in either stylesheet that keys a unit ROOT's box on a sibling has a twin here: the
  // reference sheet's sibling rules on `.turn` roots are the border (already zero) and the tuck.
  const referenceCss = readFileSync(new URL("../../claude-monitor/src/codex-ui/reference.css", import.meta.url), "utf8");
  const siblingRules = (referenceCss.match(/[^{}]*[+~][^{}]*\.turn[^{}]*\{[^}]*\}/g) || []).filter(rule => /padding|margin|height|border-(top|bottom)[^:]*:\s*[1-9]/.test(rule) && !/\.turn-dock|\.transcript-inner/.test(rule));
  assert.deepEqual(siblingRules, [".process-surface + .turn.assistant{padding-top:4px}"], `every sibling-keyed box rule on a turn root has a model-keyed twin: ${JSON.stringify(siblingRules)}`);
  // #201 on the classic page: the successor's root classes are stamped from the model, re-stamped
  // after every apply, and each `:has(+ …)` rule in export.css has its `[data-next~=…]` twin.
  assert.match(classic, /function rootWords\(b\) \{\n\s*if \(b\.kind === "user"\) return "uturn";\n\s*if \(b\.kind === "peer"\) return "pturn";\n\s*if \(b\.kind === "attachment"\) return "amark";\n\s*if \(b\.kind === "queue"\) return "qmarker";\n\s*if \(b\.kind === "assistant"\) return "ablock";\n\s*return b\.kind === "command" \? "fold uturn" : "fold";/, "the stamp is the successor's root classes as renderBlock gives them");
  assert.match(classic, /function stampNext\(e, i\) \{\n\s*var j = i \+ 1;\n\s*while \(j < records\.length && isHiddenRec\(j\)\) j\+\+;/, "the stamp names the next VISIBLE record, as :has(+ …) sees it");
  assert.match(classic, /e\.dataset\.kind = b\.kind;\n\s*stampNext\(e, i\);/, "every materialized record is stamped");
  assert.match(classic, /if \(filter\) computeFilterHits\(\);\n(\s*\/\/.*\n)*\s*matEls\(\)\.forEach\(function \(e\) \{ stampNext\(e, \+e\.dataset\.idx\); \}\);/, "every apply re-stamps the kept elements");
  const exportCssStamps = readFileSync(new URL("../../claude-replay-html/src/html/export.css", import.meta.url), "utf8");
  for (const [has, twin] of [
    ["#vwin > .blk:has(+ .uturn:not(.fold)), #vwin > .blk:has(+ .pturn) { margin-bottom: 16px; }", '#vwin > .blk[data-next~="uturn"]:not([data-next~="fold"]), #vwin > .blk[data-next~="pturn"] { margin-bottom: 16px; }'],
    ["#vwin > .blk:has(+ .amark), #vwin > .blk:has(+ .qmarker) { margin-bottom: 10px; }", '#vwin > .blk[data-next~="amark"], #vwin > .blk[data-next~="qmarker"] { margin-bottom: 10px; }'],
    ["#vwin > .ablock:has(+ .fold) { margin-bottom: 2px; }", '#vwin > .ablock[data-next~="fold"] { margin-bottom: 2px; }'],
  ]) {
    assert.ok(exportCssStamps.includes(has) && exportCssStamps.includes(twin), `the sibling rule and its model-keyed twin are both present: ${has}`);
  }
  const classicSiblingRules = (exportCssStamps.match(/^[^{}\n/*]*:has\(\+[^{}\n]*\{[^}\n]*\}/gm) || []).map(rule => rule.trim());
  assert.deepEqual(classicSiblingRules, [
    "#vwin > .blk:has(+ .uturn:not(.fold)), #vwin > .blk:has(+ .pturn) { margin-bottom: 16px; }",
    "#vwin > .blk:has(+ .amark), #vwin > .blk:has(+ .qmarker) { margin-bottom: 10px; }",
    "#vwin > .ablock:has(+ .fold) { margin-bottom: 2px; }",
  ], `every successor-keyed rule in export.css has a twin above: ${JSON.stringify(classicSiblingRules)}`);
  // The classic search walk: a record it had to bring in lands its match on the landing line
  // (the reveal is forced); one the reader could already see keeps a visible match where it is.
  assert.match(classic, /had = mountedRecord\(hr\.rec\);\n\s*el = had \|\| matRecord\(hr\.rec\);/, "the walk remembers whether the hit record was mounted before the step");
  assert.match(classic, /goTo\(m, true, !!had, "drop", band\);\n\s*\} else if \(el\) \{\n\s*goTo\(el, true, !!had, "drop", band\);/, "a materialized hit's match is revealed to the landing line; a mounted one keeps a visible match where it is");
  // The classic page: both transports run their batch inside the transaction and return the
  // first rewritten index; the epilogue no longer converges a second time.
  assert.match(classic, /vw\.recordsChanged\(function \(\) \{\n\s*while \(consumed < recs\.length\) \{/, "the whole-text consume is the transaction's mutation");
  assert.match(classic, /vw\.recordsChanged\(function \(\) \{\n\s*for \(var i = 0; i < plan\.steps\.length; i\+\+\) \{/, "…and so is the pull client's apply");
  assert.match(classic, /recMoves = recWent = null;\n\s*if \(plan\.resync \|\| plan\.changedFrom >= records\.length\) return;/, "#s1388: each pull has its own, and one that moves nothing none");
  assert.match(classic, /recWent = \{ keys: new Map\(\), rows: moves\.to, names: "\.blk\[id\]", attr: "id", words: "\.think-body" \};/, "…the offline page's records are named by their blocks' ids, and a group's thoughts have a box of their own");
  assert.match(classic, /p\.p === "think" \? "think-body" : ""/, "…which is drawn so");
  assert.match(classic, /recWent\.keys\.set\(String\(records\[i\]\.id\), place == null \? null : String\(tail\[place - plan\.changedFrom\]\.id\)\);/, "…each record leading to the one that stands where it went");
  assert.match(engine, /if \(shaped && result\.went && !result\.shift\) went = result\.went;/, "…and a head that lands says by itself how far everything moved");
  assert.match(classic, /return recWent \? \{ from: from, went: recWent \} : from;/, "#s1388: the offline page tells where its records went…");
  assert.match(app, /const went = moves \? \{ keys: unitsMoved \|\| new Map\(\), rows: moves\.to, names: "\[data-record-id\]", attr: "data-record-id", words: "\.renderer-output" \} : null;/, "…and so does the app");
  assert.equal((classic.match(/return postRender\(\);/g) || []).length, 2, "each returns postRender's dirty index");
  assert.match(classic, /var from = dirtyFrom;\n\s*dirtyFrom = Infinity;\n(?:\s*\/\/.*\n)*\s*return recWent \? \{ from: from, went: recWent \} : from;/, "postRender hands the rewritten index to the engine");
  assert.doesNotMatch(classic, /function toBottom|toBottom\(\)|vw\.convergeBottom\(/, "the post-apply converge is the records transaction's own tail placement");
  assert.match(classic, /vw\.jumpTo\(\{ index: ti, top: GOTO_Y \}, \{ decide: false \}\);/, "the search walk materializes a record as an undecided landing");
  assert.match(classic, /function refreshWindow\(\) \{ vw\.rerender\(\{ every: true \}\); \}/, "the classic re-render is the engine's");
  // The shell: the swap is the mutation; the restore stays a command with the swap before it.
  assert.match(shell, /const swap = \(\) => \{\n(?:.*\n){0,12}?\s*this\.units = units;\n(?:\s*\/\/.*\n)*\s*for \(const key of resized\) this\.measuredNow\.delete\(key\);\n(?:\s*\/\/.*\n)*\s*for \(const child of this\.window\.children\) this\.stampNeighbours\(child, Number\(child\.dataset\.unitIndex\)\);\n(?:\s*\/\/.*\n)*\s*if \(shift\) return \{ from: changedUnit, shift, renamed \};\n(?:\s*\/\/.*\n)*\s*return went \? \{ from: changedUnit, went \} : changedUnit;\n\s*\};/, "the units swap re-stamps the kept elements' neighbours (#201) and returns the first rebuilt unit — with the shift when a tail-first head landed (#314)");
  assert.match(shell, /swap\(\);\n\s*this\.rebuildPrefix\(\);\n(?:.*\n){0,3}?\s*this\.jumpTo\(\{ key: memory\.key, index, top: memory\.top \}, \{ dirtyFrom: changedUnit \}\);/, "a restore swaps first and jumps, with no mount before it");
  assert.equal((shell.match(/this\.recordsChanged\(swap\);/g) || []).length, 2, "an empty list and a plain delta are the one transaction");
  assert.doesNotMatch(shell + app, /\.render\(\)/, "the shell re-renders through rerender()");
  console.log("#196 stage 5 cases passed");
}


// ── #196 stage 6: the invariant check mode ─────────────────────────────────────────────────────
// What the code can state but not prevent is CHECKED at the end of every transaction — the reader
// is where P says, the record under P is mounted, a landing shows content, the sums are the
// heights, one share per record, follow changes only by the reader, nothing is written under a
// drag — always on, reported as `violation` entries and `window.__viewportViolations`, never
// thrown and never corrected (framework §4.12).
{
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  assert.match(engine, /this\.syncPosition\([^\n]*\);\n\s*if \(shown\) this\.check\(cause, p0, placed, mounted, drift, following0\);/, "the checks run at the end of every transaction with a box (#s464), after P is re-read");
  assert.match(engine, /const following0 = this\.following;/, "…against the follow state the transaction started with (I13)");
  for (const rule of ["I1", "I3", "I4", "I5", "I7", "I10", "I11", "I13", "I14", "shape"]) assert.match(engine, new RegExp(`v\\("${rule}"|this\\.violation\\("${rule}"`), `rule ${rule} is checked`);
  assert.match(engine, /if \(this\.dragging\) this\.violation\("I14"/, "a write under a drag is reported where it would happen");
  assert.match(engine, /this\.lastWrite = \{ want, got: this\.wrote \};/, "a clamped write is told apart from a hold the browser refused");
  assert.match(engine, /Math\.abs\(this\.lastWrite\.got - this\.lastWrite\.want\) <= 1\)/, "…and I7 is checked only when the browser kept the write");
  assert.match(engine, /window\.__viewportViolations = this\.violations;/, "the ring is readable from the page");
  assert.match(engine, /if \(this\.violations\.length > 50\) this\.violations\.shift\(\);/, "…and bounded");
  assert.match(engine, /this\.trace\("violation", entry\);/, "each violation is a trace entry");
  assert.match(engine, /countShare\(kind, before, after\)/, "I5 is an O(1) comparison against a per-kind count kept beside the shares");
  console.log("#196 stage 6 cases passed");
}


// ── #197: the viewport history ────────────────────────────────────────────────────────────────
// Always on, the last hour of three streams — the reader's actions, the engine after every
// transaction, the shape of every records change — built from what the engine already knows and
// bounded by time; exportable without content; what only a page knows reaches it through
// `noteAction` and `describeAt` (design/viewport-history.md).
{
  const engine = readFileSync(new URL("../../claude-replay-html/src/html/shared/virtual-window.js", import.meta.url), "utf8");
  const classic = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  const classicShell = readFileSync(new URL("../../claude-replay-html/src/html_export/mod.rs", import.meta.url), "utf8");
  const shell = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const components = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  // The bound is time, an hour by default, a case's value by URL; the caps are the backstop.
  assert.match(engine, /const HISTORY_MS = 3600000;/, "the history's bound is an hour");
  assert.match(engine, /this\.historyMs = boundWanted != null \? boundWanted : historyMs != null \? historyMs : HISTORY_MS;/, "…a constructor parameter, and `?historyMs=<n>` for a case");
  assert.match(engine, /while \(ring\.length && \(ring\[0\]\.until != null \? ring\[0\]\.until : ring\[0\]\.t\) < horizon\) ring\.shift\(\);/, "an entry older than the bound is dropped when a new one is pushed");
  assert.match(engine, /while \(ring\.length > HISTORY_CAPS\[stream\]\) ring\.shift\(\);/, "…and the count cap is the backstop");
  assert.match(engine, /window\.__viewportHistory = \{ actions: this\.history\.actions, states: this\.history\.states, deltas: this\.history\.deltas, export: \(\) => this\.exportHistory\(\) \};/, "the streams and the export are readable from the page");
  // The cost rule made checkable: nothing on the push path reads layout.
  const pushPath = engine.slice(engine.indexOf("\n  record(stream, entry) {"), engine.indexOf("\n  exportHistory() {"));
  assert.ok(pushPath.length > 500, "the push path was found");
  for (const name of ["noteInput(", "noteAction(", "topBelief(", "stateEntry(", "tailSnapshot(", "closeDelta("]) assert.ok(pushPath.includes(name), `${name} is on the push path`);
  assert.doesNotMatch(pushPath, /scrollTop\(\)|scrollHeight\(\)|clientHeight\(\)|getBoundingClientRect|getComputedStyle|offsetHeight|offsetTop/, "the history's push path makes no layout read (the #192 lesson)");
  assert.match(engine, /this\.trace\(cause, summary\);\n(?:\s*\/\/.*\n)*\s*this\.record\("states", this\.stateEntry\(cause, summary\)\);\n\s*if \(this\.pendingDelta\) this\.closeDelta\(\);/, "the state after every transaction is one entry, and a records change closes its delta there");
  assert.match(engine, /this\.markIntent\(event\.timeStamp, inputMovesView\(event\), stepGoesOn\);\n\s*this\.noteInput\(event\);/, "every input the frame hears is an action");
  assert.match(engine, /if \(last && last\.until != null && last\.kind === kind && \(last\.key == null \? null : last\.key\) === key && t - last\.until <= HISTORY_COALESCE_MS\) \{/, "…coalesced per gesture");
  assert.match(engine, /const key = kind === "key" \? \(event\.key === " " \? "Space" : String\(event\.key\)\.length > 1 \? String\(event\.key\) : "char"\) : null;/, "a key is named only when it is not a character — the history carries no content");
  assert.match(engine, /if \(event\.type === "keydown" && event\.target && \(\/\^\(INPUT\|TEXTAREA\)\$\/\.test\(event\.target\.tagName\) \|\| event\.target\.isContentEditable\)\) return;/, "…and a key in a field or an editable element is not the reader's input at all");
  assert.match(engine, /const top = this\.frame\.scrollTop\(\);\n(?:\s*\/\/.*\n)*\s*if \(this\.echoOf\(top, [^\n]*\n[^\n]*\n\s*return;\n\s*\}\n(?:\s*\/\/.*\n)*\s*if \(this\.echoesAfterInput\([^\n]*\n[^\n]*\n\s*return;\n\s*\}\n(?:\s*\/\/.*\n)*\s*if \(this\.clampEcho\([^\n]*\n[^\n]*\n\s*return;\n\s*\}\n\s*this\.echoAfterInput = null;\n\s*this\.topSeen = top;\n\s*this\.furthestRead = null;\n(?:\s*\/\/.*\n)*\s*const waited = this\.unheard;\n\s*if \(this\.unheard\) \{ this\.unheard = null; if \(this\.pendingTail \|\| this\.estimatesPending\) this\.armRest\(\); \}\n(?:\s*\/\/.*\n)*\s*if \(!\(waited && waited\.held\) && this\.ownScroll\(top\)\) \{/, "the scroll handler's one read is kept as the engine's belief of the offset, and every event it hears ends a wait for a late one before the own-write test (#s481), which the event a held follower waited for skips: it is the move's, at the offset the hold wrote (#s431)");
  assert.match(engine, /if \(p && p\.at != null\) return Math\.round\(p\.at\);\n\s*if \(typeof this\.wrote === "number"\) return Math\.round\(this\.wrote\);/, "…after P's own offset and what the engine last wrote");
  assert.match(engine, /if \(options\.intent\) this\.markIntent\(\);\n(?:\s*\/\/.*\n)*\s*this\.record\("actions", \{ kind: cause, index:/, "a commanded move is an action with its target");
  assert.match(engine, /this\.record\("actions", \{ kind: "follow", intent: !!options\.intent \}\);/, "…and so is the end");
  assert.match(engine, /this\.record\("actions", \{ kind: "drag", t: this\.dragStarted, until: released, ms: released - this\.dragStarted \}\);/, "a drag is one entry, dated from where it began");
  assert.match(engine, /describeAt\(index\) \{ return \{ kind: this\.kindOf\(index\), turn: null, from: index, to: index \}; \}/, "the page's vocabulary for a record has a default");
  assert.match(engine, /format: "viewport-history\/1",/, "the export names its format");
  for (const key of ["page:", "version:", "exported:", "elapsed:", "frame:", "session:", "actions:", "states:", "deltas:", "violations:"]) assert.ok(engine.slice(engine.indexOf("  exportHistory() {")).includes(`      ${key}`), `the export carries ${key}`);
  // Both pages: their vocabulary, their folds, their control.
  assert.match(classic, /describeAt\(index\) \{ var b = records\[index\]; return \{ kind: b \? \(b\.kind === "assistant" && b\.phase === "commentary" \? "commentary" : b\.kind\) : null, turn: recTurn\[index\] == null \? null : recTurn\[index\], from: index, to: index \}; \}/, "the classic page describes a record by its block kind — an assistant's commentary phase folded in — and turn");
  assert.match(shell, /kinds\.push\(records\[i\] \? \(records\[i\]\.kind === "assistant" && records\[i\]\.phase === "commentary" \? "commentary" : records\[i\]\.kind\) : null\);/, "…and so does the shell for the records a unit spans");
  assert.match(classic, /recTurn\.push\(b\.turn != null \? b\.turn : recTurn\.length \? recTurn\[recTurn\.length - 1\] : null\);/, "…the turn kept per record as records arrive");
  assert.match(classic, /recHit\.length = from;\n\s*recTurn\.length = from;/, "…and truncated with them");
  assert.match(classic, /vw\.readerReshaped\(\);\n\s*vw\.noteAction\("fold", \{ key: f\.id \|\| null, open: !!open \}\);/, "a classic fold toggle names itself to the history");
  assert.match(classic, /page: "classic",/, "the classic page names itself in the export");
  assert.match(classic, /if \(m\.version && vw\) vw\.version = m\.version;/, "…with the version the meta carries");
  assert.match(classic, /var out = vw\.exportHistory\(\);/, "the classic control exports");
  assert.match(classic, /\$\("btn-hist"\)/, "…from the top bar's history button");
  assert.match(classicShell, /<button id="btn-hist" class="tbtn ticon"/, "…which the shell draws");
  assert.match(classic, /if \(b && b\.id\) vw\.noteAction\("control", b\.id\);/, "every top-bar control pressed is an action, by id");
  assert.match(shell, /describeAt\(index\) \{\n\s*const unit = this\.units\[index\];/, "the shell describes a unit by its type, turn and record range");
  assert.match(shell, /return \{ kind: unit\.type, turn: unit\.turn == null \? null : unit\.turn, from: unit\.from, to: unit\.to, kinds \};/, "…with the kinds of the records it spans");
  assert.match(shell, /page: "app",\n\s*version: backend\(\)\.version,/, "the shell names itself and its version in the export");
  assert.match(shell, /^  exportHistory\(\) \{\n    const \{ format, page, version, \.\.\.rest \} = super\.exportHistory\(\);\n    return \{ format, page, version, pageVersion: this\.pageVersion, \.\.\.rest \};\n  \}$/m, "…and the page's own release beside the server's (#s1135)");
  assert.match(shell, /^    this\.pageVersion = actions\.pageVersion \|\| null;$/m, "…as the view gave it");
  assert.match(viewSrc, /^  pageVersion: options\.version \|\| null,$/m, "…from its host's version");
  assert.match(viewSrc, /note: \(kind, target\) => viewport\.noteAction\(kind, target\),/, "what a component knows reaches the history through `note`");
  assert.match(components, /state\.processFolds\.set\(key, !process\.classList\.contains\("closed"\)\);\n\s*actions\.note\?\.\("fold", \{ key, open: process\.classList\.contains\("closed"\) \}\);/, "a process fold names itself");
  assert.match(components, /state\.folds\.set\(id, !next\.open\);\n\s*actions\.note\?\.\("fold", \{ key: id, open: next\.open \}\);/, "…and so does a renderer head");
  assert.match(viewSrc, /if \(event\.target\.closest\("\[data-history-save\]"\)\) \{ saveHistory\(\); return; \}/, "the shell's control is in the Reading popover");
  assert.match(viewSrc, /const out = viewport\.exportHistory\(\);/, "…and exports");
  assert.match(readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8"), /^\.transcript\{overflow-x:hidden\}$/m, "#s1186: no finger moves the transcript sideways");
  // #s1186: how the scroller stood sideways goes with the export, on both frames, and a move sideways
  // of the shell's transcript is put back and noted; one that stands at 0 writes and notes nothing.
  assert.equal((engine.match(/^    sideways: \(\) => sidewaysOf\((?:el\(\)|scroller)\),$/gm) || []).length, 2, "both frames say how they stand sideways");
  assert.match(engine, /frame: \{ clientHeight: Math\.round\(this\.frame\.clientHeight\(\)\), \.\.\.this\.frame\.sideways\?\.\(\),/, "…and the export carries it");
  {
    const body = shell.match(/^  keepUpright\(\) \{\n([\s\S]*?)\n  \}$/m);
    assert.ok(body, "the shell puts a sideways move back");
    assert.match(shell, /^  onScroll\(event\) \{ this\.keepUpright\(\); super\.onScroll\(event\); \}$/m, "…on every scroll the engine hears");
    const writes = [], notes = [];
    const at = left => ({ scroller: { get scrollLeft() { return left; }, set scrollLeft(v) { writes.push(v); }, scrollWidth: 700, clientWidth: 440 }, noteAction: (kind, target) => notes.push([kind, target]) });
    const keepUpright = new Function(body[1]);
    keepUpright.call(at(0));
    assert.deepEqual([writes, notes], [[], []], "upright, nothing is written or noted");
    keepUpright.call(at(144.6));
    assert.deepEqual([writes, notes], [[0], [["sideways", { scrollLeft: 145, scrollWidth: 700, clientWidth: 440 }]]], "moved, it goes back and the history says from where");
  }
  assert.match(viewSrc, /if \(button && !button\.closest\("#transcript"\)\) viewport\.noteAction\("control", button\.id\);/, "every control pressed outside the transcript is an action, by id");
  console.log("#197 history cases passed");
}


// ── #203: the app shell's tab icon ──────────────────────────────────────────────────────────
{
  const app = shellSource; // both modules of the app shell (#s429)
  const ui = readFileSync(new URL("../../claude-monitor/src/ui.rs", import.meta.url), "utf8");
  assert.doesNotMatch(referenceShell, /rel="icon"/, "the extracted shell declares no icon (the demo stays byte-identical)");
  // #320 moved the link from a runtime injection into the production page head, which is where
  // iOS looks for a Home Screen icon; the property — the production layer, not the extracted
  // shell, points at the served icon — is the same.
  const head = readFileSync(new URL("../../claude-monitor/src/codex-ui/page-head.html", import.meta.url), "utf8");
  assert.match(head, /<link rel="icon" type="image\/svg\+xml" href="favicon\.svg">/, "…so the production page head links the served icon, relative to the page (#s426)");
  assert.doesNotMatch(app, /icon\.href = "\/favicon\.svg"/, "…and nothing injects a second one");
  for (const [page, text] of [["page-head.html", head]]) {
    assert.match(text, /<link rel="apple-touch-icon" href="apple-touch-icon\.png">/, `#320: ${page} names the Home Screen icon`);
    assert.match(text, /<link rel="manifest" href="manifest\.webmanifest">/, `#320: ${page} names the manifest`);
    // #s426: every link the page writes is relative to it, so a page a host serves under a prefix
    // of its own loads its modules, styles and icons from under that prefix.
    assert.doesNotMatch(text, /(?:href|src)="\//, `#s426: ${page} writes no root path`);
    assert.match(text, /<meta name="apple-mobile-web-app-title" content="Agent Monitor">/, `#320: ${page} gives the Home Screen label`);
    assert.doesNotMatch(text, /web-app-capable/, `#320: ${page} asks for no standalone mode (it would open unpaired on iOS)`);
  }
  assert.match(ui, /"favicon\.svg" \| "favicon\.ico" => \("image\/svg\+xml", FAVICON_SVG\.as_bytes\(\)\),/, "the route table serves it under both names");
  const served = /pub const FAVICON_SVG: &str = "([^"]+)";/.exec(ui)?.[1];
  assert.ok(served, "the served icon was found");
  console.log("#203 favicon cases passed");
}

// ── #s27/#s29: beside a file, the file manager for a reader HERE, a download for one elsewhere ───
{
  const caps = await import("../../claude-replay-html/src/html/shared/capabilities.js");
  const at = host => { globalThis.location = { hostname: host }; };
  const file = { path: "/w/a.md", sig: "r", fsig: "f" };
  at("127.0.0.1");
  assert.equal(caps.revealHere(), true, "a page loaded from the loopback is at this machine");
  assert.equal(caps.besideAction(file), "reveal");
  assert.equal(caps.besideAction({ path: "/w/a.md", fsig: "f" }), null, "no reveal stamp, no reveal");
  at("localhost"); assert.equal(caps.revealHere(), true);
  at("[::1]"); assert.equal(caps.revealHere(), true);
  at("hong-mac.tail1234.ts.net");
  assert.equal(caps.revealHere(), false, "a page loaded over the tailnet is elsewhere — whatever its width");
  assert.equal(caps.besideAction(file), "download", "…and is offered the file as a download");
  assert.equal(caps.besideAction({ path: "/w/a.md", sig: "r" }), null, "a reveal stamp alone downloads nothing");
  assert.equal(caps.besideAction({ text: "carried" }), "download", "carried text is its own bytes");
  assert.equal(caps.referenceAction({ revealSig: "r", reveal: caps.revealHere() }), "copy", "a reveal-only path is copied elsewhere");
  delete globalThis.location;
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.equal((comp.match(/besideOf\(h\)/g) || []).length, 2, "both attachment cards ask the one rule");
  const pane = readFileSync(new URL("../../claude-monitor/src/codex-ui/mdrev-pane.js", import.meta.url), "utf8");
  assert.match(pane, /if \(item\.path && item\.fsig\) \{\n    try \{ return \{ \.\.\.\(await opened\(item\.path, item\.fsig, handle\)\), held: false \}; \}\n    catch \(error\) \{ if \(item\.text == null\) throw error; \}/, "a stamped file opens as itself, the carried text only when it cannot");
  console.log("#s27/#s29 beside-a-file cases passed");
}

// ── #s30: the pane prints a Markdown document where mdrev's toolbar offers no print ────────────
{
  const preview = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(preview, /this\.printBtn\.onclick = \(\) => this\.markdown\?\.print\?\.\(\);/, "mdrev's own print, never the page's");
  assert.match(preview, /this\.printBtn\.hidden = !isMarkdownName\(item\.name\) \|\| !handle\.held;/, "Markdown only, where mdrev offers none: a held reader (#s31)");
  const pane = readFileSync(new URL("../../claude-monitor/src/codex-ui/mdrev-pane.js", import.meta.url), "utf8");
  assert.match(pane, /print\(\) \{ mounted\?\.print\?\.\(\); \}/, "the handle carries mdrev's print");
  assert.doesNotMatch(pane, /onPrint/, "mdrev carries every print itself since 1.1.29 (#s58)");
  console.log("#s30 pane print cases passed");
}

// ── #s23: a change is compact, and says what it did ────────────────────────────────────────
{
  // The owner, amending #s21: edits nest in their run, and the run line (or a lone edit's own
  // head) carries the change as green/red +N −N — "compact everywhere". The counts are a badge of
  // their own, never in the state pill, which a phone hides.
  const record = (id, kind, chips) => ({ t: "block", id, kind, fold: true, open: 0, head: { name: kind === "act" ? undefined : "Edit", summary: kind === "act" ? "✻ Thought for 14s, ran 5 shell commands, created 1 file" : undefined, target: "src/x.rs", chips }, body: [] });
  const add = x => ({ c: "add", x }), del = x => ({ c: "del", x });
  const run = viewRecord(record("b5", "act", [add("+158"), del("−0")]));
  assert.deepEqual(run.change, [{ kind: "add", text: "+158" }, { kind: "del", text: "−0" }], "the run's counts are its change");
  assert.equal(rendererStartsClosed(run), true, "a finished run starts closed");
  const edit = viewRecord(record("b9", "edit", [add("+3"), del("−1"), { c: "fail", x: "failed" }]));
  assert.deepEqual(edit.change.map(c => c.text), ["+3", "−1"]);
  assert.doesNotMatch(edit.pill || "", /\+3|−1/, "…and never part of the state pill");
  assert.equal(edit.error, true, "the other chips still say what they said");
  assert.equal(rendererStartsClosed(edit), true, "a lone edit is a one-line card: its diff a tap away");
  const badge = changeBadgeHtml(run.change);
  assert.match(badge, /^<span class="renderer-change"><span class="add">\+158<\/span><span class="del">−0<\/span><\/span>$/);
  assert.equal(changeBadgeHtml([]), "", "no change, no badge");
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.equal((comp.match(/\$\{targetHtml\}\$\{openAll\}\$\{badges\}/g) || []).length, 2, "both heads carry the badge, after the target (and a send's Open all, #s222)");
  assert.match(comp, /const hidden = Math\.max\(0, groups\.length - visibleLimit\);/, "the cap counts every event again");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.renderer>\.renderer-head:has\(>\.renderer-change\)\{grid-template-columns:11px var\(--title-col,max-content\) minmax\(0,max-content\) max-content minmax\(max-content,1fr\)\}/, "the badge has a column of its own, and the state keeps its width beside it (#s381)");
  // #s1186: a long title may wrap, in whichever columns its head has; a short one never gives way.
  assert.doesNotMatch(css.replace(/\/\*[^]*?\*\//g, ""), /grid-template-columns:11px max-content/, "every head's title column can be told to give way");
  assert.match(css, /\.renderer\[data-title="long"\]>\.renderer-head\{--title-col:minmax\(110px,max-content\)\}/, "a long title's does");
  // #s1191: and its target in full has a row of its own, not what the title leaves.
  assert.match(css, /\.renderer\[data-title="long"\]\[data-target="full"\]>\.renderer-head>\.renderer-target\{grid-row:2;grid-column:2\/-1\}/, "a long title's full target has its own row");
  // #s1228: so has a background command's description, whose row's name the engine gives (`TaskDelivery::NAME`).
  const named = readFileSync(new URL("../../claude-replay-engine/src/model.rs", import.meta.url), "utf8").match(/impl TaskDelivery \{[^}]*?NAME: &'static str = "([^"]+)"/)?.[1];
  assert.ok(named && css.includes(`[data-tool-name="${named}"]>.renderer[data-target="full"]>.renderer-head>.renderer-target,`), "a background command's full description has its own row, by the name the engine gives it");
  console.log("#s23 change badge cases passed");
}

// ── #s1239: a send's head has Open all or a wait note, never both; and which rules restyle a page ──
{
  const send = files => viewRecord({ t: "block", id: "s1", kind: "tool", tool: "SendUserFile", fold: true, open: 0, head: { name: "SendUserFile", target: "a.html +1", files, chips: [{ x: "2 files" }, { c: "wait", x: "waited 12s" }] }, body: [{ p: "text", text: "sent" }] });
  const file = path => ({ path, sig: "s", fsig: "f" });
  const draw = view => {
    const saved = globalThis.document;
    globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(html) { root.html = html; }, content: { firstElementChild: root } }; } };
    const state = { processFolds: new Map([["process:s1", false]]), processExpanded: new Set(), processBulk: new Map(), processChosen: new Set(), folds: new Map(), capOpen: new Set(), rawTurns: new Map(), promptExpanded: new Set(), headSteps: new Map(), fullTargets: new Set(), noLinks: true };
    try { return renderUnit({ type: "process", key: "process:s1", turn: 1, from: 1, to: 1, owed: 0, views: [{ index: 1, view }] }, state).html; }
    finally { globalThis.document = saved; }
  };
  const both = draw(send([file("/r/a.html"), file("/r/b.html")])), one = draw(send([file("/r/a.html")]));
  assert.match(both, /class="renderer-open-all"/, "two files have Open all");
  assert.doesNotMatch(both, /class="(?:wait|renderer-change)"/, "and no note beside it, which has no column there");
  assert.match(both, /<span class="renderer-state" title="[^"]* · waited 12s">/, "the state's hover says it");
  assert.match(one, /<span class="renderer-change"><span class="wait"><span>waited 12s<\/span><\/span><\/span>/, "one file keeps its note");
  assert.match(one, /<span class="renderer-state" title="[^"·]*">/, "and its state's hover is as it was");
  // #s1398: that a hook allowed the call is a note of the same class. The two share one box, each in words of its own so
  // that each drops by itself, and neither touches the state, the exit code, the time or the pill.
  const call = notes => viewRecord({ t: "block", id: "h1", kind: "bash", tool: "Bash", fold: true, open: 0, head: { name: "Bash", target: "count-terns", chips: [{ x: "exit 0 · 3.25s" }, ...notes.map(x => ({ c: "wait", x })), { x: "2 lines" }] }, body: [{ p: "text", text: "42" }] });
  const bare = call([]), noted = call(["allowed by a hook", "waited 1.60s"]);
  for (const k of ["state", "error", "word", "exit", "duration", "pill"]) assert.deepEqual(noted[k], bare[k], `the notes leave the call's ${k} as it was`);
  assert.equal(changeBadgeHtml(noted.change), '<span class="renderer-change"><span class="wait"><span>allowed by a hook</span><span>waited 1.60s</span></span></span>', "two notes, one box");
  assert.equal(changeBadgeHtml(call(["allowed by a hook"]).change), '<span class="renderer-change"><span class="wait"><span>allowed by a hook</span></span></span>', "the hook's alone");
  // The same words as chips of a head read whole, as the classic page and the terminal's readers take them.
  const facts = chips => { const { state, status, exit, duration, lines, failed } = toolHead({ name: "Bash", chips }); return { state, status, exit, duration, lines, failed }; };
  assert.deepEqual(facts([{ x: "exit 0 · 3.25s" }, { c: "wait", x: "allowed by a hook" }, { c: "wait", x: "waited 1.60s" }]), facts([{ x: "exit 0 · 3.25s" }]), "neither note reads as a fact of the call");
  // A `:has()` before a last part that names no class, id or attribute: any text that changes then restyles every
  // element of that tag, whatever the page holds (the search box's placeholder, #s731, then a badge's span, #s1239).
  // `a_text_change_beside_a_large_page_restyles_only_what_it_touched` measures it, in a real Chrome.
  const cut = (text, at) => { const out = [""]; let depth = 0; for (const ch of text) { if ("([".includes(ch)) depth++; if (")]".includes(ch)) depth--; if (!depth && at.includes(ch)) out.push(""); else out[out.length - 1] += ch; } return out.filter(part => part.trim()); };
  // A part's own text, and each `:name(…)` in it with what its brackets hold.
  const read = part => { const calls = []; let text = "", depth = 0, from = 0; for (let i = 0; i < part.length; i++) { if (part[i] === "(") { if (!depth++) from = i + 1; } else if (part[i] === ")") { if (!--depth) { const name = text.match(/:([\w-]*)$/)?.[1]; if (name) { text = text.slice(0, -name.length - 1); calls.push([name, part.slice(from, i)]); } } } else if (!depth) text += part[i]; } return { text, calls }; };
  const early = parts => parts.slice(0, -1).some(part => part.includes(":has("));
  // A name of the part's own, outside any brackets, is enough to be fast (#s1243). With none, a tag of its own is slow
  // whatever its `:is()` or `:where()` names, and each of those is slow where one alternative is, on its own; a `:has()`
  // may stand before the last part of an alternative. What `:not()` and `:has()` hold names nothing.
  const restyles = (last, after) => {
    const { text, calls } = read(last), either = calls.filter(([name]) => name === "is" || name === "where");
    if (/[.#[]/.test(text)) return false;
    const tag = text.replace(/::?[\w-]+/g, "").trim() !== "";
    if (after && (tag || !either.length)) return true;
    return either.some(([, inside]) => cut(inside, ",").some(one => { const parts = cut(one.trim(), " >+~"); return restyles(parts.at(-1), after || early(parts)); }));
  };
  const slow = css => css.replace(/\/\*[\s\S]*?\*\//g, "").split(/[{}]/).filter(text => text.includes(":has(") && !text.trim().startsWith("@")).flatMap(text => cut(text, ",")).filter(selector => {
    const parts = cut(selector.trim(), " >+~");
    return restyles(parts.at(-1), early(parts));
  });
  assert.deepEqual(slow(".a:has(.b) input::placeholder{x:y}.a:has(>.b)>.c>span:not(.d,.e){x:y}.a:has(.b)>.c{x:y}.a>span:has(.b){x:y}"), [".a:has(.b) input::placeholder", ".a:has(>.b)>.c>span:not(.d,.e)"], "the check sees both shapes that were slow, and no other");
  // #s1243: more spellings of the second, each measured as slow in the page by the case above, and four that were fast.
  const spelt = [".a:has(.b)>.c>span:not(:is(.d,.e))", ".a:has(.b)>.c>:is(.d,span)", ".a:has(.b)>.c>:where(span,.d)", ":is(.a:has(.b)>.c>span,.d)", ".a:has(.b)>.c>span:is(.d,.e)", ".a:has(.b)>.c>:is(span,b):is(.d,.e)"];
  assert.deepEqual(slow(spelt.map(selector => selector + "{x:y}").join("")), spelt, "in each of the brackets it was measured in");
  assert.deepEqual(slow([".a:has(.b)>.c>:is(.d,.e)", ".a:has(.b)>.c>:is(span,b).d", ":is(.a:has(.b)>.c>.d,span)", ".a>:is(span:has(.b),b)", "@supports selector(:has(a))"].map(selector => selector + "{x:y}").join("")), [], "and not the ones that were fast, nor an at-rule");
  assert.deepEqual(slow(productionCss), [], "production.css, as it is written, has none of this shape");
  // The generator writes conditions of its own: a `:has()` before a phone's rule for every button of the page was one
  // (#s1245), and shared-Codex mode's sheet had 28 of the shape while nothing read it (#s1250). So every sheet of ours is
  // read as it is served, a new one too. mdrev's is a release of its own, and is not.
  const sheets = ["codex-ui", "codex-workspace"].flatMap(folder => readdirSync(new URL(`../src/${folder}/`, import.meta.url)).filter(name => name.endsWith(".css")).map(name => `${folder}/${name}`));
  for (const name of ["codex-ui/app-shell.css", "codex-ui/session-view.css", "codex-ui/session-list.css", "codex-ui/detached.css", "codex-ui/native-entry.css", "codex-workspace/monitor.css"]) assert.ok(sheets.includes(name), `${name} is read`);
  for (const name of sheets) assert.deepEqual(slow(readFileSync(new URL(`../src/${name}`, import.meta.url), "utf8")), [], `${name} has none`);
  console.log("#s1239 send head and slow rule cases passed");
}

// ── #s381: a Bash call that ran outside the sandbox wears its mark in the badge column ──────────
{
  // Hong on #s372: "Mark a Bash card whose command ran outside the sandbox." The server sends a
  // chip classed `sandbox`; it rides the badge column beside the change counts, never the state
  // pill, which a phone hides and a desktop cuts at 108px.
  const bash = viewRecord({ t: "block", id: "b3", kind: "bash", tool: "Bash", fold: true, open: 0, head: { name: "Bash", target: "curl https://tern.example/nests", chips: [{ x: "exit 0" }, { c: "sandbox", x: "outside the sandbox" }] }, body: [] });
  assert.deepEqual(bash.change, [{ kind: "sandbox", text: "outside the sandbox" }], "the mark is a badge");
  assert.doesNotMatch(bash.pill || "", /outside the sandbox/, "…and never part of the state pill");
  assert.equal(bash.pill, "exit 0", "the other chips still say what they said");
  assert.equal(changeBadgeHtml(bash.change), '<span class="renderer-change"><span class="sandbox">outside the sandbox</span></span>');
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.renderer-change>\.sandbox\{color:var\(--amber\);background:var\(--amber-bg\)/, "in the amber the shell keeps for what wants noticing");
  console.log("#s381 sandbox mark cases passed");
}

// ── #s827: a Bash call whose output reported a failure its exit code hid wears it as a badge ────
{
  // Claude Code 2.1.334's `hiddenRunFailure`: the server sends a chip classed `hiddenfail`, which
  // rides the badge column beside the sandbox mark, never the state pill, and leaves the call's
  // state as it was: the call is not a failed one.
  const bash = viewRecord({ t: "block", id: "b4", kind: "bash", tool: "Bash", fold: true, open: 0, head: { name: "Bash", target: "cargo test 2>&1 | tail -5", chips: [{ x: "1 lines" }, { c: "hiddenfail", x: "reported failed tests" }, { c: "sandbox", x: "outside the sandbox" }] }, body: [] });
  assert.deepEqual(bash.change, [{ kind: "hiddenfail", text: "reported failed tests" }, { kind: "sandbox", text: "outside the sandbox" }], "the mark is a badge, before the sandbox's");
  assert.doesNotMatch(bash.pill || "", /reported/, "…and never part of the state pill");
  assert.equal(bash.pill, "1 lines", "the other chips still say what they said");
  assert.equal(bash.error, false, "the call is not drawn as a failed call");
  assert.equal(changeBadgeHtml(bash.change), '<span class="renderer-change"><span class="hiddenfail">reported failed tests</span><span class="sandbox">outside the sandbox</span></span>');
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.renderer-change>\.hiddenfail\{color:var\(--red\);background:var\(--red-bg\)/, "in the failure colour");
  console.log("#s827 hidden failure mark cases passed");
}

// ── #s628: on a narrow row a call stopped before it ran keeps its word ─────────────────────────
{
  // Settled on #s622 under Hong's #s599 ruling ("New word: blocked, reason kept"): a view 620px wide
  // or less hides every call's state word, as the demo does, so blocked and declined keep theirs
  // there, alone; failed and done stay wordless.
  const tool = (id, chips) => viewRecord({ t: "block", id, kind: "bash", tool: "Bash", fold: true, open: 0, head: { name: "Bash", target: "echo " + id, chips }, body: [] });
  const blocked = tool("b1", [{ x: "1 lines" }, { c: "fail", x: "blocked" }]);
  const declined = tool("b2", [{ c: "fail", x: "declined · 42ms" }]);
  const failed = tool("b3", [{ c: "fail", x: "exit 1 · 2.50s" }]);
  const done = tool("b4", [{ x: "exit 0" }]);
  assert.deepEqual([blocked.word, declined.word, failed.word, done.word], ["blocked", "declined", "failed", ""], "a failure carries its own word, a call that ran well none");
  assert.equal(blocked.pill, "1 lines · blocked", "the pill says what it always said");
  assert.equal(statePillHtml(blocked.pill, blocked.word), '<span class="renderer-state-fit"><span class="renderer-state-more">1 lines · </span><span class="renderer-state-word">blocked</span></span>', "the word stands apart from the chips before it, which give way to it (#s1235)");
  assert.equal(statePillHtml(declined.pill, declined.word), '<span class="renderer-state-fit"><span class="renderer-state-word">declined <span class="renderer-state-more">· 42ms</span></span></span>', "…and after it");
  assert.equal(statePillHtml("3 lines · failed · exit 1 · 2s", "failed"), '<span class="renderer-state-fit"><span class="renderer-state-more">3 lines · </span><span class="renderer-state-word">failed <span class="renderer-state-more">· exit 1</span> <span class="renderer-state-more">· 2s</span></span></span>', "…each of those apart, so it is dropped whole");
  assert.equal(statePillHtml("blocked", "blocked"), "blocked", "a word alone needs nothing apart");
  assert.equal(statePillHtml(done.pill, done.word), "exit 0", "a pill with no word is its text");
  assert.equal(statePillHtml("a<b", ""), "a&lt;b", "escaped as ever");
  for (const pill of [blocked.pill, declined.pill, failed.pill, "3 lines · failed · exit 1 · 2s"]) {
    const word = pill === blocked.pill ? "blocked" : pill === declined.pill ? "declined" : "failed";
    assert.equal(statePillHtml(pill, word).replace(/<[^>]+>/g, ""), pill, `the pill's text is unchanged: ${pill}`);
  }
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /data-state="\$\{escapeText\(status\)\}"\$\{view\.word \? ` data-state-word="\$\{escapeText\(view\.word\)\}"` : ""\}/, "the row names its word for the narrow rule");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /@media\(max-width:620px\)\{\.renderer:is\(\[data-state-word="blocked"\],\[data-state-word="declined"\]\)>\.renderer-head>\.renderer-state\{display:block\}\.renderer-state-more\{display:none\}\}/, "a narrow row keeps blocked and declined, alone, and nothing else");
  console.log("#s628 narrow state word cases passed");
}

// ── #228: an image is one click away, and the enlarged view zooms ───────────────────────────
{
  // The owner: "currently it takes two clicks to see the image, which is one click too many."
  // An attachment record starts OPEN, because its body is a single affordance and a fold over
  // one button hides no content — only the way to ask for it.
  assert.equal(rendererStartsClosed({ renderer: "read", running: false, interaction: null, attachment: { att_kind: "image" } }), false, "an image attachment record starts open");
  assert.equal(rendererStartsClosed({ renderer: "read", running: false, interaction: null, attachment: { att_kind: "file", att_path: "/tmp/x.bin" } }), false, "…and so does a non-image one: same shape, same single button");
  // The rest of the fold rule is untouched: this is a new exemption, not a new default.
  assert.equal(rendererStartsClosed({ renderer: "bash", running: false, interaction: null }), true, "an ordinary record still starts closed");

  const components = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  // The half that must NOT change. The owner chose "record open, image still behind a click"
  // over "unfolding shows the image" for a stated reason — "when user clicks expand all, that
  // would lead to all images being downloaded" — so the src stays gated on the reader's own
  // per-image choice. If this ever renders an <img> for a closed image, expand-all becomes a
  // hundred downloads.
  assert.match(components, /const picture = h\.att_datauri\s*\? `<img src=/, "the thumbnail's <img> is drawn only from bytes the page already holds (#s223), never fetched");

  // The enlarged view's zoom/pan is ONE implementation, shared by every viewer that shows an
  // image over the page (seam 0), not a copy per shell.
  const imageView = readFileSync(new URL("../../claude-replay-html/src/html/shared/image-view.js", import.meta.url), "utf8");
  assert.match(imageView, /export \{ createImageView \};$/m, "the shared module publishes one entry point");
  assert.doesNotMatch(imageView, /^import /m, "…and imports nothing, as the inliner requires");
  const viewer = readFileSync(new URL("../../claude-monitor/src/codex-ui/attachment-viewer.js", import.meta.url), "utf8");
  assert.doesNotMatch(viewer, /createImageView|image-lightbox|openImage/, "the app shell keeps no lightbox of its own (#s225)");
  const exportJs = readFileSync(new URL("../../claude-replay-html/src/html/export.js", import.meta.url), "utf8");
  assert.match(exportJs, /shared\.createImageView\(stage, img,/, "the classic page uses the same engine through window.__shared");
  // The classic lightbox goes through the one stage builder (the file view that shared it went
  // with the classic hosts' artifacts mode, #s99).
  assert.equal((exportJs.match(/^\s+(?:var shown = |shown = )imageStage\(box,/gm) || []).length, 1, "the classic lightbox goes through the one stage builder");
  assert.equal((exportJs.match(/^\s+function imageStage\(/gm) || []).length, 1, "…of which there is exactly one");

  // #268: the shared viewer binds zoom keys on the document, so it must yield twice — while the
  // focus is in a text field (typing is typing) and while it is not on screen — or it eats
  // `0`/`1`/`-`/`=` from every input on a page that has built a lightbox. Source-checked here;
  // the behaviour is proven end to end by the browser scenarios *_text_fields_keep_the_zoom_keys.
  assert.match(imageView, /INPUT\|TEXTAREA\|SELECT/, "the viewer yields to a focused text control");
  assert.match(imageView, /isContentEditable/, "…including contenteditable");
  assert.match(imageView, /if \(!isActive\(\)\) return;/, "…and yields while it is not on screen");
  const preview = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(preview, /const keyHost = this\.actions\.keysFirst \? \{ addEventListener: \(type, fn\) => document\.addEventListener\(type, fn, true\), removeEventListener: \(type, fn\) => document\.removeEventListener\(type, fn, true\) \} : undefined;/, "in a host the viewer's keys are heard in the capture phase, ahead of the host's own; the app keeps the document's bubble phase (#s429 stage 6)");
  assert.match(preview, /createImageView\(stage, img, \{ keyHost, isActive: \(\) => this\.uiState\.preview && this\.actions\.engaged\?\.\(\) !== false, onChange: /, "the preview's viewer is active only while the pane is open, and in a host's page only while the reader works in the view (#s429 stage 6)");

  console.log("#228 image cases passed");
}

// ── #233: an incremental rebuild must agree with a full one ─────────────────────────────────
{
  // The owner: "when I click 'show xxx more', future messages would then form a separate agent
  // process block (of the same turn), instead of joining the same agent process block. And if I
  // refresh the page, then it becomes one agent process block."
  //
  // The refresh is the tell. A reload rebuilds from zero and coalesces correctly; the live path
  // rebuilds incrementally, and on a PURE APPEND every existing unit was kept and the new records
  // were built from `last.to + 1` — so a record that belonged in the trailing Agent Process
  // started a second one instead. The click only made it visible.
  //
  // So the property, stated once: for any split point, rebuilding incrementally is the same as
  // rebuilding whole. Anything else means what the reader sees depends on when the bytes arrived.
  const turn = [
    { kind: "user", id: "u1", turn: 1, label: "go", body: [{ p: "md", h: "<p>go</p>" }] },
    { kind: "assistant", id: "a1", body: [{ p: "md", h: "<p>working</p>" }] },
    { kind: "bash", id: "b1", head: { name: "Bash", target: "echo 1" }, body: [{ p: "pre", x: "1" }] },
    { kind: "read", id: "r1", head: { name: "Read", target: "/x.rs" }, body: [{ p: "pre", x: "fn" }] },
    { kind: "bash", id: "b2", head: { name: "Bash", target: "echo 2" }, body: [{ p: "pre", x: "2" }] },
    { kind: "bash", id: "b3", head: { name: "Bash", target: "echo 3" }, body: [{ p: "pre", x: "3" }] },
  ];
  const shape = units => units.map(u => `${u.type}:${u.turn}:${u.from}-${u.to}`);

  const whole = new Projection();
  whole.rebuild(turn, 0);
  const expected = shape(whole.units);
  // One Agent Process for the turn, not several.
  assert.equal(
    expected.filter(s => s.startsWith("process:")).length, 1,
    `a turn's activity is one Agent Process when built whole: ${expected}`
  );

  for (let split = 2; split < turn.length; split++) {
    const live = new Projection();
    live.rebuild(turn.slice(0, split), 0);
    live.rebuild(turn, split); // the append, exactly as a live pull delivers it
    assert.deepEqual(
      shape(live.units), expected,
      `appending from ${split} must land the same units as a full rebuild — a record that belongs ` +
      `to the open turn's Agent Process joins it rather than starting a second one`
    );
  }
  console.log("#233 projection cases passed");
}

// #240 — the client's OWN recorded cost. Claude Code writes `cost-state` per CLI PROCESS, so
// its figure is a WINDOW, not a session total: on session 530339ac twelve records climb to
// $729.06 under one `startTime` and two more RESTART at $24.08 under the next. The formatter's
// whole job is that a partial figure can never be shown bare, so that is what is pinned here.
{
  assert.equal(reportedCostDisplay(null), null, "no tally renders nothing");
  assert.equal(reportedCostDisplay({}), null, "a tally with no figure renders nothing");

  const partial = reportedCostDisplay({
    cost: "$753.14", complete: false, epochs: 2,
    from: 1787803955439, through: 1788421030087,
  });
  assert.equal(partial.label, "$753.14", "the client's figure is shown verbatim");
  assert.match(
    partial.note, /counted .+ – .+/,
    "a partial figure ALWAYS carries the window it covers — a bare number would read as the " +
    "session total, which is the 31x understatement this whole mechanism exists to prevent"
  );
  assert.match(partial.title, /part of the session/, "the hover says it is partial");
  assert.match(partial.title, /over 2 runs/, "and how many CLI runs it spans");

  const whole = reportedCostDisplay({
    cost: "$5.00", complete: true, epochs: 1, from: 1787803955439, through: 1787804955439,
  });
  assert.equal(whole.note, null, "a tally covering the whole session needs no qualifier");

  // Timestamps are the only thing that can say WHICH part is covered, so a tally without them
  // must still refuse to look whole rather than falling back to a bare figure.
  const undated = reportedCostDisplay({ cost: "$1.00", complete: false, epochs: 1, from: null, through: null });
  assert.equal(undated.note, "partial", "no window still means a qualifier");

  // `hasUnknownModelCost` means the client could not price a model it used, so even inside its
  // own window the figure is a floor. Marked `≥`, the same convention our own partial estimate
  // uses, so the reader learns one meaning for the symbol rather than two.
  const floored = reportedCostDisplay({
    cost: "$12.00", complete: true, epochs: 1, unknown_model: true,
    from: 1787803955439, through: 1787804955439,
  });
  assert.equal(floored.label, "≥$12.00", "an unpriceable model makes the client's figure a floor");
  assert.match(floored.title, /could not price/, "and the hover says why");
  const exact = reportedCostDisplay({
    cost: "$12.00", complete: true, epochs: 1, unknown_model: false,
    from: 1787803955439, through: 1787804955439,
  });
  assert.equal(exact.label, "$12.00", "a fully-priced tally carries no qualifier");

  console.log("#240 client-cost cases passed");
}

// #241 — a workflow run's roster, grouped by the phase() its script declared. Measured across
// the 68 runs on this machine, 9 record a phase and 59 do not, so the FLAT case is the common
// one and must stay byte-for-byte what it was.
{
  assert.deepEqual(fleetGroups([]), [], "no members, no groups");
  const flat = [{ id: "a1" }, { id: "a2" }];
  assert.deepEqual(
    fleetGroups(flat), [{ phase: null, members: flat }],
    "a run that declared no phase is ONE unnamed group — the flat list the pages always drew. " +
    "Inventing a heading here would add information the journal never had."
  );

  const mixed = [
    { id: "a1", phase: "Find" },
    { id: "a2", phase: "Verify" },
    { id: "a3", phase: "Find" },
    { id: "a4" },
  ];
  const groups = fleetGroups(mixed);
  assert.deepEqual(groups.map(g => g.phase), ["Find", "Verify", null],
    "phases in LAUNCH order, not alphabetical — a workflow's phases are a sequence, and sorting " +
    "them scrambles the story; the unphased remainder sits last");
  assert.deepEqual(groups[0].members.map(m => m.id), ["a1", "a3"], "a phase collects its own");
  assert.deepEqual(groups[2].members.map(m => m.id), ["a4"],
    "an agent outside any phase() block is shown under the run, never filed under a phase it " +
    "did not run in (742 of the measured agents have none)");

  assert.deepEqual(fleetGroups(null), [], "a missing roster is not an error");
  console.log("#241 fleet-grouping cases passed");
}

// #292, #367 — the tools are part of the one query grammar (design/in-session-search.md §3, §8): the
// reader TYPES them as `o(…)` in the prefix, so a menu click and a typed letter are one thing, and
// text narrows WITHIN the tools rather than replacing them.
{
  const q = raw => {
    const r = splitQuery(raw);
    return { needle: r.needle, scope: r.set ? Object.keys(r.set).filter(k => r.set[k]).join("") : null, tools: r.tools.map(t => (t.prefix ? "^" : "=") + t.name), tooShort: r.tooShort };
  };
  assert.deepEqual(q("timeout"), { needle: "timeout", scope: null, tools: [], tooShort: false },
    "a query with no prefix is what it always was");
  assert.deepEqual(q("o(Bash):"), { needle: "", scope: "o", tools: ["=Bash"], tooShort: false },
    "tools alone are a whole query — the tool filter, typed");
  assert.deepEqual(q("o(Bash): timeout"), { needle: "timeout", scope: "o", tools: ["=Bash"], tooShort: false },
    "…and beside text they NARROW it: Bash calls whose text matches");
  assert.deepEqual(q("uo(Bash): timeout"), { needle: "timeout", scope: "uo", tools: ["=Bash"], tooShort: false },
    "letters and tools at once — your turns, or Bash calls");
  assert.deepEqual(q("o(Bash,Read): hunk"), { needle: "hunk", scope: "o", tools: ["=Bash", "=Read"], tooShort: false },
    "two tools are two values of the one o(…) (they OR)");
  assert.deepEqual(q("o(Bash,bash): x2"), { needle: "x2", scope: "o", tools: ["=Bash"], tooShort: false },
    "the same tool twice is one value");
  assert.deepEqual(q("o(mcp__github__*): issue"), { needle: "issue", scope: "o", tools: ["^mcp__github__"], tooShort: false },
    "a `*` value is the FAMILY form — the prefix match the classic menu's server rows already do");
  assert.deepEqual(q(":o(Bash): x"), { needle: "o(Bash): x", scope: null, tools: [], tooShort: false },
    "the leading-colon escape means the literal text");
  assert.equal(q("o(Bash): a").tooShort, true,
    "one character of text is too short whatever rides beside it — dropping the text silently " +
    "would answer a question nobody asked");
  assert.equal(q("o(Bash):").tooShort, false, "no text at all is not too short; the tools are the query");
  assert.deepEqual(splitQuery("o(B): a  b").needle, "a  b", "the reader's own spacing is kept");
  assert.deepEqual(q("x uo: y"), { needle: "x uo: y", scope: null, tools: [], tooShort: false },
    "the prefix counts only at the very start (owner, 2026-10-02) — elsewhere `uo:` is text");
  assert.deepEqual(q("about:blank"), { needle: "about:blank", scope: null, tools: [], tooShort: false },
    "`b` is no letter, so `about:blank` is text");
  assert.deepEqual(querySpans("uo:x").map(sp => sp.kind), ["scope", "text"],
    "the prefix's remainder in the same token is the text");

  assert.equal(toolMatches("Bash", [{ name: "Bash", prefix: false }]), true, "exact name");
  assert.equal(toolMatches("bash", [{ name: "Bash", prefix: false }]), true, "typed by hand, so case-insensitive");
  assert.equal(toolMatches("BashOutput", [{ name: "Bash", prefix: false }]), false, "exact means exact");
  assert.equal(toolMatches("mcp__github__get_issue", [{ name: "mcp__github__", prefix: true }]), true, "a family");
  assert.equal(toolMatches("mcp__slack__post", [{ name: "mcp__github__", prefix: true }]), false, "…and only its own");
  assert.equal(toolMatches("Bash", []), true, "no tools asks nothing");
  assert.equal(toolMatches("", [{ name: "Bash", prefix: false }]), false, "a record with no tool answers no tool");

  // Part-precise counting: the words must sit in the TOOL's own text, not merely in a record
  // that contains one. `act` is the coalescing span the engine builds around tool calls.
  const span = {
    kind: "act",
    body: [{ p: "think", h: "<p>a timeout, maybe</p>" }, { p: "blocks", items: [
      { kind: "bash", tool: "Bash", body: [{ p: "pre", x: "curl: timeout after 30s" }] },
      { kind: "read", tool: "Read", body: [{ p: "pre", x: "no such word here" }] },
    ] }],
  };
  const { text, parts } = recordTextParts(span, stripTags, s => s.toLowerCase());
  const count = tools => countRecord(text, parts, "timeout", false, CLASS_BIT.o, null, tools);
  assert.equal(countRecord(text, parts, "timeout", false, 0, null, null), 2, "unscoped, both occurrences count");
  assert.equal(count(null), 1, "`o:` — every tool's own words, never the thinking's");
  assert.equal(count([{ name: "Bash", prefix: false }]), 1,
    "with `o(Bash)`, only the Bash call's own words — the thinking's 'timeout' beside it is " +
    "the thinking's, exactly as a scope already reads it");
  assert.equal(count([{ name: "Read", prefix: false }]), 0, "and a tool whose text lacks the word counts none");
  assert.equal(count([{ name: "mcp__x__", prefix: true }]), 0, "nor a family this span never called");

  assert.equal(recordHasTool(span, [{ name: "Bash", prefix: false }]), true,
    "tools with no text ask whether the record HOLDS such a call — nested counts");
  assert.equal(recordHasTool(span, [{ name: "Grep", prefix: false }]), false, "…and say no when it does not");
  assert.equal(recordHasTool(span, []), false, "no tools, no claim");

  console.log("#292 tool-facet grammar cases passed");
}

// #293 (absorbing #120) — the tool menu's SHAPE, for both pages: MCP calls collapse into one
// expandable family instead of one row per `mcp__server__tool`, which is what the classic page has
// always done and the app shell never did. The rule lives in shared/filter.js so the two menus
// cannot disagree about what a session's tools ARE; each page still draws its own rows.
{
  const counts = { Bash: 5, Read: 2, mcp__github__get_issue: 1, mcp__github__search: 3, mcp__slack__post: 1 };
  const flat = (groups) => groups.flatMap(g => g.rows).map(r => `${r.depth}:${r.label}:${r.count}:${r.select?.tool || "^" + (r.select?.toolPre || "")}${r.twisty ? ":" + r.twisty : ""}`);

  assert.deepEqual(
    flat(toolTree(counts, new Set())),
    ["0:Bash:5:Bash", "0:MCP:5:^mcp__:mcp", "0:Read:2:Read"],
    "closed, label order (the classic page's): five MCP calls are ONE row, counted together, and " +
    "the family sorts among the plain tools by its own label"
  );
  assert.deepEqual(
    flat(toolTree(counts, new Set(), "count")),
    ["0:Bash:5:Bash", "0:Read:2:Read", "0:MCP:5:^mcp__:mcp"],
    "count order (the app shell's): most-used first, and the family LAST however big — a reader " +
    "scanning for their own busiest tool should not have to read past it"
  );
  assert.deepEqual(
    flat(toolTree(counts, new Set(["mcp"]), "count")).slice(2),
    ["0:MCP:5:^mcp__:mcp", "1:github:4:^mcp__github__:mcp/github", "1:slack/post:1:mcp__slack__post"],
    "open, the family lists its servers: github expands (two tools, its own count), and slack — " +
    "ONE tool — is compressed into a `server/tool` row that filters that tool exactly, because a " +
    "twisty onto a single child is a click that tells the reader nothing"
  );
  assert.deepEqual(
    flat(toolTree(counts, new Set(["mcp", "mcp/github"]), "count")).slice(3),
    ["1:github:4:^mcp__github__:mcp/github", "2:get_issue:1:mcp__github__get_issue", "2:search:3:mcp__github__search", "1:slack/post:1:mcp__slack__post"],
    "…and a server lists its own tools, each with its count, alphabetical"
  );
  const server = toolTree(counts, new Set(["mcp"]), "count").at(-1).rows[1];
  assert.deepEqual(server.select, { toolPre: "mcp__github__" },
    "a server row filters by PREFIX — every call of that server, which is what choosing it means");
  assert.equal(server.tint, "srv", "…and carries the bullet class the classic page gives it");

  assert.deepEqual(toolTree({}, new Set()), [], "no tools, no rows");
  assert.deepEqual(flat(toolTree({ Bash: 1 }, new Set(["mcp"]))), ["0:Bash:1:Bash"],
    "an open key for a family this session has none of adds nothing");
  assert.deepEqual(
    flat(toolTree({ mcp__x__a: 1, mcp__x__b: 1 }, new Set(["mcp"]))),
    ["0:MCP:2:^mcp__:mcp", "1:x:2:^mcp__x__:mcp/x"],
    "a session of nothing but MCP calls is still one family"
  );
  console.log("#293 tool-tree shape cases passed");
}

// #294, decoupled 2026-09-28 (owner: "we should decouple mac-K from the shared grammar entirely"):
// ⌘K reads its own query (codex-ui/jump-query.js) — `agent:` and `project:`, and names for the rest.
// Nothing in it comes from the in-session grammar, so the session box's filters are plain text here.
{
  // `words` is what conversations are searched for (#s1437): the text, as it was typed.
  const q = raw => { const { words, ...rest } = parseJumpQuery(raw); assert.equal(words.toLowerCase(), rest.text); return rest; };
  assert.equal(parseJumpQuery(" agent:codex Tide  Table ").words, "Tide  Table");
  assert.deepEqual(q("knack"), { agents: [], projects: [], text: "knack" }, "plain words are plain words");
  assert.deepEqual(q("project:knack"), { agents: [], projects: ["knack"], text: "" }, "a qualifier alone");
  assert.deepEqual(q("agent:codex project:knack notes"), { agents: ["codex"], projects: ["knack"], text: "notes" },
    "both qualifiers, anywhere; what is left is the text");
  assert.deepEqual(q("PROJECT:Knack"), { agents: [], projects: ["knack"], text: "" }, "case-insensitive on both halves");
  assert.deepEqual(q("project:a project:a project:b"), { agents: [], projects: ["a", "b"], text: "" }, "repeats collapse, order kept");
  assert.deepEqual(q("project:"), { agents: [], projects: [], text: "project:" }, "an empty value is text: a reader mid-type");
  assert.equal(q("a project:x b").text, "a b", "the token's own space goes with it");
  assert.deepEqual(q("ub: tool:Bash scope:u foo"), { agents: [], projects: [], text: "ub: tool:bash scope:u foo" },
    "the session box's filters mean nothing here: they are text like any other");
  const appSrc = mountSource;
  const globalRowsSrc = appSrc.slice(appSrc.indexOf("function globalRows("), appSrc.indexOf("function renderGlobalSearch("));
  assert.doesNotMatch(globalRowsSrc, /splitQuery|querySpans|parseScope|takeTokens|takeTools/, "⌘K calls nothing of the session grammar");
  console.log("#294 qualifier grammar cases passed");
}

// #s226: a session in a herdr pane is named as one: the app shell's confirm names the herdr pane.
// (The classic rail's herdr attach badge went with the classic view, #s98.)
{
  const store = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  assert.match(store, /this\.compose\.row\.term === "herdr" \? `herdr pane \$\{this\.compose\.row\.target\}`/, "the confirm names a herdr pane");
  console.log("#s226 herdr naming cases passed");
}

// #s236 (Hong): the compose box says where a message goes in ONE line — a live pane by its host's
// own name, never "tmux" for herdr — and stays open after a send, its field emptied.
{
  const store = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  const src = store.slice(store.indexOf("function composeTargetLine("), store.indexOf("export class ControlStore"));
  const line = new Function(`${src}; return composeTargetLine;`)();
  assert.equal(line({ term: "herdr", target: "w1:p2" }, "tmux"), "Types into herdr", "herdr by name alone, no pane id (#s297, Hong: \"just show herdr is enough\")");
  assert.equal(line({ term: "herdr" }, "tmux"), "Types into herdr", "…with or without one");
  assert.equal(line({ term: "tmux", target: "%3" }, "tmux"), "Types into tmux pane %3", "a tmux pane by name");
  assert.equal(line({ term: "tmux" }, "tmux"), "Types into its tmux pane", "a tmux pane with no id");
  assert.equal(line({ term: "herdr", target: "w1:p2" }, "resume"), "Resumes this session", "an idle session resumes");
  assert.match(store, /composeTarget"\)\.textContent = composeTargetLine\(row, this\.compose\.mode\)/, "the foot is that line");
  const success = store.slice(store.indexOf("if (retireVisibleDraft) {"), store.indexOf("this.actions.toast(mode === \"tmux\""));
  assert.ok(success.includes('input.value = ""'), "a sent message empties the field");
  const closes = success.split("this.close()").length - 1;
  assert.ok(closes === 1 && success.includes("if (this.compose.row && this.actions.selectedRow()?.id !== this.compose.row.id) this.close();"), "the box closes after a send only for a reader who moved to another session");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /const note = byId\("composeTarget"\)\.textContent;\s*if \(composeNote\.textContent !== note\) composeNote\.textContent = note;/, "the phone's note is the same line, written only when it differs (#s731)");
  assert.doesNotMatch(shellSource, /writes to the live session/, "no second warning on the phone");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.ok(css.includes("#sessionView .composer>.composer-head>span,#sessionView .composer .risk,#sessionView .composer .compose-foot:before{display:none}"), "the reference's prefix, static tmux warning and inert ＋ are hidden");
  console.log("#s236 compose box cases passed");
}

// #s237 (Hong): images go with the prompt as ONE JSON body under `images=1`, only to a row that
// says `sendsImages`; a prompt alone stays the plain body it always was.
{
  const calls = [];
  const post = async (url, body) => { calls.push([url, body]); return { ok: true }; };
  await runSend({ target: "s1", mode: "tmux", consented: true, prompt: "look", images: ["data:image/png;base64,AA=="], post });
  await runSend({ target: "s1", mode: "tmux", consented: true, prompt: "text only", images: [], post });
  assert.deepEqual(calls, [
    ["/api/send?target=s1&images=1", JSON.stringify({ prompt: "look", images: ["data:image/png;base64,AA=="] })],
    ["/api/send?target=s1", "text only"],
  ]);
  const store = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  assert.match(store, /imagesAllowed\(row = this\.compose\.row\) \{ return this\.compose\.mode === "tmux" && !!row\?\.sendsImages && !page\.body\(\)\.dataset\.sharedCodex; \}/, "images only for a live pane whose row takes them, never in native mode's composer");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.ok(css.includes("body[data-shared-codex] #sessionView :is(.compose-attach,.compose-images){display:none!important}"), "native mode never shows them");
  assert.match(store, /images: images\.map\(item => item\.url\)/, "the send carries the strip's images");
  console.log("#s237 image send cases passed");
}

// #s416 (design/embedding.md step 1): the backend handle. The page's own handle is what the page
// always did; a host's prefix, an absolute origin and a native host's own scheme each join a server
// path the same way; locality and mdrev's base are the handle's, not the page's.
{
  const { backendHandle, backend, useBackend, pageBase } = await import("../../claude-monitor/src/codex-ui/backend.js");
  // #s426: the page's own handle is based where the page was served: the root for the monitor's,
  // a host's prefix for a page it serves under one, its detached tabs included.
  assert.equal(pageBase(), "", "node has no location: the root");
  assert.equal(pageBase("http://127.0.0.1:2727/?session=s1"), "");
  assert.equal(pageBase("http://127.0.0.1:2727/markdown?root=held&path=a.md"), "");
  assert.equal(pageBase("https://host.example/agents/monitor/?session=s1#b4"), "/agents/monitor");
  assert.equal(pageBase("https://host.example/agents/monitor/image?path=a.png"), "/agents/monitor");
  assert.equal(backend().base, "", "the page's handle in node is the root's");
  const page = backendHandle();
  assert.equal(page.base, "");
  assert.equal(page.url("/api/sessions"), "/api/sessions", "the page's own handle changes nothing");
  assert.equal(page.mdrevUrl("/markdown"), "/markdown");
  assert.equal(page.local, true, "node has no location: the loopback answer, as revealHere gives");
  const prefixed = backendHandle({ base: "/agents/monitor/" });
  assert.equal(prefixed.url("/file?path=x&sig=y"), "/agents/monitor/file?path=x&sig=y", "a host's prefix, trailing slash dropped");
  assert.equal(prefixed.mdrevUrl("/mdrev/1.1.77/mdrev.js"), "/agents/monitor/mdrev/1.1.77/mdrev.js");
  const remote = backendHandle({ base: "https://mac.example.ts.net" });
  assert.equal(remote.url("/pull?session=s"), "https://mac.example.ts.net/pull?session=s");
  assert.equal(remote.local, false, "a monitor at another origin is not the reader's machine");
  assert.equal(backendHandle({ base: "http://127.0.0.1:2727" }).local, true, "a loopback origin is");
  const device = backendHandle({ base: "app://d/mac-mini", mdrev: "app://d/mac-mini/pinned" });
  assert.equal(device.url("/records?session=s&offset=0"), "app://d/mac-mini/records?session=s&offset=0", "a native host's own scheme");
  assert.equal(device.local, false);
  assert.equal(device.mdrevUrl("/markdown"), "app://d/mac-mini/pinned/markdown", "mdrev's base is the handle's");
  assert.equal(backendHandle({ base: "app://d/mac-mini", local: true }).local, true, "a host may say the reader is local");
  assert.throws(() => page.url("api/sessions"), /not a server path/);
  assert.throws(() => page.url("https://elsewhere/api"), /not a server path/);
  const calls = [];
  const realFetch = globalThis.fetch;
  globalThis.fetch = (url, init) => { calls.push([url, init]); return Promise.resolve({ ok: true }); };
  try {
    await backendHandle({ base: "https://h", credentials: "include" }).fetch("/api/send?target=t", { method: "POST", body: "x" });
    await device.mdrevFetch("/api/mdrev/hold", { method: "POST" });
    assert.deepEqual(calls, [
      ["https://h/api/send?target=t", { credentials: "include", method: "POST", body: "x" }],
      ["app://d/mac-mini/pinned/api/mdrev/hold", { credentials: "same-origin", method: "POST" }],
    ], "a fetch carries the handle's credentials and the caller's init");
  } finally {
    globalThis.fetch = realFetch;
  }
  const before = backend();
  useBackend(device);
  assert.equal(backend(), device, "a host points the components at its server before mounting them");
  useBackend(before);
  console.log("#s416 backend handle cases passed");
}

// #s423: the Mermaid runtime the page head names loads through the backend handle too. The shared
// module cannot import the handle (it is inlined into the offline page as well), so it loads the
// head's path through a resolver, which the app shell sets to the handle's join and the offline
// page leaves as the path itself.
{
  const mermaid = readFileSync(new URL("../../claude-replay-html/src/html/shared/mermaid.js", import.meta.url), "utf8");
  assert.equal((mermaid.match(/script\.src\s*=/g) || []).length, 1, "the runtime is loaded in one place");
  assert.match(mermaid, /script\.src = runtimeUrl\(path\);/, "that place goes through the resolver");
  assert.match(mermaid, /let runtimeUrl = path => path;/, "the offline page loads the head's path as written");
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(viewSrc, /^useMermaidRuntime\(path => assets\(\)\?\.mermaid \|\| backend\(\)\.url\(path\)\);$/m, "the app shell's resolver is its handle, unless its host carries the runtime (#s595)");
  console.log("#s423 Mermaid runtime cases passed");
}

// #s429 stage 3: the app and the session view call each other by NAME, the view's options and the
// handle it returns. Most options are optional callbacks (`options.parentShown?.(…)`), so a rename on
// one side would fail silently: a deep-linked child's Back, or the list laid out for the pane. So every
// option the view reads is one the app passes or one the doc comment names as optional, every option
// passed is read, every option read is documented, every handler of what the view tells its host
// (`on…`) is called, and every member of the handle the app calls is one the view returns.
// Stage 6 added the optional ones a host may leave out (`controls`, the app's are all on) and the
// events, and took `isolate` away.
{
  const call = /viewHandle = mountSessionView\(viewRoot\.element\(\), \{\n([\s\S]*?)\n\}\);/.exec(appSource);
  assert.ok(call, "the app mounts the view in one call with an options literal");
  const passed = new Set([...call[1].matchAll(/^  ([A-Za-z]+)(?=[:,])/gm)].map(m => m[1]));
  const destructured = /^const \{ ([A-Za-z, ]+) \} = options;$/m.exec(viewSource);
  assert.ok(destructured, "the view takes its plain options by destructuring");
  // Only literal reads count, so the view names every option it reads as `options.<name>`.
  assert.doesNotMatch(viewSource, /\boptions\[/, "no option is read by a computed name, which the scan below cannot see");
  const read = new Set([...viewSource.matchAll(/\boptions\.([A-Za-z]+)/g)].map(m => m[1]));
  for (const name of destructured[1].split(/,\s*/)) read.add(name);
  // The doc comment over `mountSessionView` says which options are required and documents each.
  const doc = /\/\*\* Draw the session view in `element`[\s\S]*?\*\/\nexport function mountSessionView\(element, options\) \{/.exec(viewSource);
  assert.ok(doc, "mountSessionView carries its doc comment");
  const required = /Required: ([^.]+)\./.exec(doc[0].replace(/\n \*\s*/g, " "));
  assert.ok(required, "the doc comment lists the required options");
  const requiredNames = new Set([...required[1].matchAll(/`([A-Za-z]+)`/g)].map(m => m[1]));
  // Documented means an option bullet's HEAD names it: a line ` *  - ` whose backticked names come
  // before its first colon outside them (`selectedId()`, `sessionRow(id)`: …). A name mentioned in
  // passing (`session`, `element`, a sub-bullet's control) documents no option.
  const heads = [...doc[0].matchAll(/^ \*  - ((?:`[^`]*`(?:, | and )?)+):/gm)].map(m => m[1]);
  const documented = new Set(heads.flatMap(head => [...head.matchAll(/`([A-Za-z]+)(?:\([^`]*\))?`/g)].map(m => m[1])));
  assert.ok(documented.has("onTitle") && documented.has("selectedId") && documented.has("resumeIndex") && !documented.has("reading") && !documented.has("session"), `the heads read are the option bullets': ${[...documented].join(", ")}`);
  for (const name of read) assert.ok(documented.has(name), `the view reads options.${name}, which an option bullet of its doc comment names`);
  // Every option is one name in ONE list, which the view refuses any other name by.
  const mountOptions = /export const MOUNT_OPTIONS = Object\.freeze\(\[([\s\S]*?)\]\);/.exec(viewSource);
  assert.ok(mountOptions, "the view lists its options in MOUNT_OPTIONS");
  const listed = [...mountOptions[1].matchAll(/"([A-Za-z]+)"/g)].map(m => m[1]);
  assert.deepEqual([...listed].sort(), [...read].sort(), "MOUNT_OPTIONS is exactly the options the view reads");
  assert.deepEqual([...listed].sort(), [...documented].sort(), "and exactly the ones its doc comment documents");
  assert.match(viewSource, /^for \(const name of Object\.keys\(options\)\) if \(!MOUNT_OPTIONS\.includes\(name\)\) throw new Error\(/m, "any other option name is refused");
  for (const name of requiredNames) assert.ok(read.has(name) && passed.has(name), `the required option ${name} is read and the app passes it`);
  const optional = [...read].filter(name => !passed.has(name)).sort();
  for (const name of optional) assert.ok(!requiredNames.has(name), `options.${name}, which the app leaves out, is documented as optional`);
  assert.deepEqual(optional, [], "the app passes every option the view reads: the native app's (show, reviewSheet, frame) from its own (#s596), each left at the view's default for the monitor's page");
  for (const name of passed) assert.ok(read.has(name), `the app passes ${name}, which the view reads`);
  assert.ok(!read.has("isolate") && !passed.has("isolate"), "isolate is gone (#s438): the view always draws into the page");
  assert.doesNotMatch(viewSource, /\bisolate\b/, "and the view says nothing of it");
  // What the view tells its host: each handler a host may pass is called, by its literal name.
  const EVENTS = ["onTitle", "onTurn", "onInfo", "onFile", "onLinkCopied", "onToast", "onOutline"];
  const handlers = [...read].filter(name => /^on[A-Z]/.test(name)).sort();
  assert.deepEqual(handlers, [...EVENTS].sort(), "the view's events are the seven the design names (onOutline: #s479)");
  // #s431 stage 3: the reader's choice of the outline is said once as the mount returns (the emitter
  // holds it), and on each tap that changes it (the toggle's own case, above), never for a fold the
  // width forces: `drawOutline`, which the layout calls, says nothing.
  assert.match(viewSource, /^const toast = message => say\(options\.onToast, String\(message\)\);\n(?:\/\/.*\n)*if \(uiState\.navigatorOpen !== null\) say\(options\.onOutline, \{ wanted: uiState\.navigatorOpen \}\);$/m, "onOutline is said during the mount, so it reaches the host as the mount returns");
  assert.equal((viewSource.match(/say\(options\.onOutline, /g) || []).length, 3, "and only there, on a tap, and as a view mounted hidden settles its default");
  // A view mounted hidden decides at 0×0, which says nothing of its family (#s464): its outline's
  // default is not known until a decision sees its box, and is neither said nor remembered before.
  assert.match(viewSource, /^const uiState = createViewState\(\{ phone: layout\.sized\(\) \? layout\.phone\(\) : null \}\);$/m, "the default waits for a box");
  assert.match(viewSource, /^function settleOutline\(\) \{\n  if \(uiState\.navigatorOpen !== null \|\| !layout\.sized\(\)\) return false;\n  uiState\.navigatorOpen = !layout\.phone\(\);\n  say\(options\.onOutline, \{ wanted: uiState\.navigatorOpen \}\);\n/m, "the first decision with a box gives it, and the host hears it");
  assert.match(viewSource, /^layoutHeard = \(\) => \{ if \(!settleOutline\(\)\) paneLayoutChanged\(\{ decided: true \}\); \};$/m, "as that decision is heard");
  assert.doesNotMatch(/^function settleOutline\(\) \{[\s\S]*?\n\}/m.exec(viewSource)[0], /persist\(/, "a default is no choice to remember");
  assert.doesNotMatch(/^function drawOutline\(arrangement\) \{[\s\S]*?\n\}/m.exec(viewSource)[0], /onOutline|persist\(/, "a fold the width forces is neither said nor remembered");
  // `room`: refused at mount unless a function; its answer asked at each decision, a throw reported
  // and none; and whatever it answers read by arrangeView, which takes only a finite number above 0.
  {
    const guard = /^if \(options\.room !== undefined && typeof options\.room !== "function"\) throw new Error\("[^"]*"\);$/m.exec(viewSource);
    assert.ok(guard, "a room that is not a function is refused at mount");
    const check = new Function("options", guard[0]);
    for (const room of [0, "300", {}, null, true]) assert.throws(() => check({ room }), /room/, `a room of ${JSON.stringify(room)} is refused`);
    for (const room of [undefined, () => 0]) assert.doesNotThrow(() => check({ room }), "none, or a function");
    const asker = /^const askRoom = \(\) => \{\n[\s\S]*?\n\};$/m.exec(viewSource);
    assert.ok(asker, "the view asks its room in one place");
    const reported = [];
    const ask = options => new Function("options", "globalThis", `${asker[0]}\nreturn askRoom();`)(options, { reportError: error => reported.push(error.message) });
    assert.equal(ask({}), 0, "no room without one");
    assert.equal(ask({ room: () => 120 }), 120, "the host's answer, as it gave it");
    assert.equal(ask({ room: () => { throw new Error("the host's room"); } }), 0, "a throw is none");
    assert.deepEqual(reported, ["the host's room"], "and reported, not raised");
    assert.match(viewSource, /arrangeInputs = \(\) => \(\{ paneOpen: [^\n]*, room: askRoom\(\) \}\);/, "asked at each layout decision");
  }
  for (const name of handlers) {
    assert.match(viewSource, new RegExp(`\\bsay\\(options\\.${name}, `), `the view raises options.${name} through its one emitter, where it does that thing`);
    assert.ok(passed.has(name), `the app passes ${name}, so its tests see each event reach it`);
  }
  assert.doesNotMatch(viewSource, /\boptions\.on[A-Z][A-Za-z]*\?\.\(/, "no handler is called around the emitter");
  // The emitter, run: a handler that throws is reported and the view goes on; what is said while the
  // view mounts waits for the mount to return, in order.
  {
    const emitter = /^let mountingEvents = \[\];\nfunction say\(handler, data\) \{\n[\s\S]*?\n\}\n/m.exec(viewSource);
    assert.ok(emitter, "the view has one emitter, `say`");
    const reported = [];
    const run = new Function("globalThis", `let unmounted = false; ${emitter[0]}; return { unmount: () => { unmounted = true; }, say, done: () => { const held = mountingEvents; mountingEvents = null; for (const [h, d] of held) say(h, d); } };`);
    const { say, done, unmount } = run({ reportError: error => reported.push(String(error.message)) });
    const heard = [];
    say(data => heard.push(["title", data]), "first");
    say(() => { throw new Error("the host's bug"); }, "boom");
    say(data => heard.push(["toast", data]), "second");
    assert.deepEqual(heard, [], "nothing reaches the host while the view mounts");
    done();
    assert.deepEqual(heard, [["title", "first"], ["toast", "second"]], "then all of it, in order, past a handler that threw");
    assert.deepEqual(reported, ["the host's bug"], "and the throw is reported, not raised into the view");
    say(undefined, "nobody");
    say(data => heard.push(["later", data]), "x");
    assert.deepEqual(heard.at(-1), ["later", "x"], "after the mount, at once");
    unmount();
    say(data => heard.push(["gone", data]), "y");
    assert.deepEqual(heard.at(-1), ["later", "x"], "and nothing once the view is unmounted (stage 7)");
  }
  assert.match(viewSource, /^queueMicrotask\(\(\) => \{\n  const held = mountingEvents;\n  mountingEvents = null;\n  for \(const \[handler, data\] of held\) say\(handler, data\);\n\}\);\n\nreturn fenced\(\{$/m, "the held events go out a microtask after mountSessionView returns");
  // The turn is said from where the engine placed the reader, once per task, and as none until the
  // session's own units arrive.
  assert.match(viewSource, /afterTransaction: \(\) => \{[\s\S]{0,250}?const p = viewport\.position; if \(p && p\.key\) queueTurn\(updateTurnBar\(p\.key\)\); wantWindow\(\);\s*\}/, "after a transaction");
  assert.match(viewSource, /updateStickyHeaders\(\); updateOutlineFocus\(\); queueTurn\(updateTurnBar\(\)\);/, "after a scroll");
  assert.match(viewSource, /stepLanded = \{ session: recordState\.session, key: unit\.key, top: [^\n]*\n(?:  \/\/[^\n]*\n)*  queueTurn\(updateTurnBar\(\)\);/, "after a turn step or a click on a turn has landed, which a landing the bottom clamped never scrolls to say (#s487)");
  assert.match(viewSource, /function letGoOfTheTurn\(\) \{\n  if \(!stepLanded\) return;\n  stepLanded = null;\n  queueTurn\(updateTurnBar\(\)\);\n  updateOutlineFocus\(\);\n\}/, "after the reader's input ends a hold, which a wheel at the session's end never scrolls to say (#s1041)");
  assert.equal((viewSource.match(/queueTurn\(/g) || []).length, 7, "and nowhere else but open and close, which say none (with the definition)");
  assert.doesNotMatch(/^function updateTurnBar\(atKey\) \{[\s\S]*?\n\}/m.exec(viewSource)[0], /sayTurn|queueTurn/, "never from the bar itself, which afterRender paints before the placement");
  assert.match(viewSource, /recordState\.units = projection\.units;\n  unitsSession = recordState\.session \|\| "";/, "the units are the session's once its records apply");
  assert.match(viewSource, /const session = recordState\.session \|\| "", known = !!unit && unitsSession === session;/, "until then its turn is none");
  assert.match(viewSource, /fileName: item\.name, name: `\$\{item\.name\} \$\{at \+ 1\}\/\$\{items\.length\}`/, "Open all keeps the file's own name beside its tab's label");
  assert.match(viewSource, /name: String\(item\.fileName \|\| item\.name \|\| ""\)/, "and onFile says it");
  // The app keeps the page's keyboard; a host left at the default gets the view's engaged keys.
  assert.match(call[1], /^  keyboard: "page",$/m, "the app passes keyboard: \"page\"");
  const { KEYBOARD_MODES, OPTIONAL_CONTROLS } = { KEYBOARD_MODES: JSON.parse(/export const KEYBOARD_MODES = Object\.freeze\((\[[^\]]*\])\);/.exec(viewSource)[1]), OPTIONAL_CONTROLS: JSON.parse(/export const OPTIONAL_CONTROLS = Object\.freeze\((\[[^\]]*\])\);/.exec(viewSource)[1]) };
  assert.deepEqual(KEYBOARD_MODES, ["engaged", "page"]);
  assert.match(viewSource, /^const keyboardMode = options\.keyboard \?\? "engaged";$/m, "engaged is the default");
  assert.match(viewSource, /if \(typeof shown !== "boolean"\) throw new Error\(/, "show takes booleans only");
  for (const name of OPTIONAL_CONTROLS) {
    assert.match(doc[0], new RegExp(`^ \\*    - \`${name}\`: `, "m"), `the optional control ${name} is documented under show`);
    assert.match(viewSource, new RegExp(`shows\\("${name}"\\)`), `the view reads whether ${name} is shown`);
  }
  assert.ok(call[1].split("\n").includes("  show: showFor(VIEW_CONTROLS),") && call[1].split("\n").filter(line => /^  show:/.test(line)).length === 1, "the app switches off only what the native app names (#s596): none on the monitor's page");
  // Stage 7: a host's page carries nothing of the view's. The compose box binds none of the app's
  // write controls or its confirm layer: write mode and the confirm come in as the `write` option,
  // which the app passes with its own switch and layer, and the app paints and binds them itself.
  const storeSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  const nativeSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/native-mode.js", import.meta.url), "utf8");
  for (const id of ["writeSwitch", "writeBtn", "writeInfo", "writeHelp", "sidebarMiniWrite", "confirmLayer", "confirmText", "cancelSend", "confirmSend"]) {
    assert.ok(!storeSource.includes(`"${id}"`), `control-store.js binds no #${id}, the app's`);
    assert.ok(!viewSource.includes(`"${id}"`), `nor does session-view.js #${id}`);
    assert.ok(appSource.includes(`page.byId("${id}")`), `the app binds or paints its own #${id}`);
    assert.ok(!doc[0].includes(`\`${id}\``), `the doc comment no longer names #${id} as what a host's page must carry`);
  }
  assert.match(call[1], /^  write: \{ on: writeOn, confirm: confirmWrite \},$/m, "the app passes its write mode and its confirm layer");
  assert.match(appSource, /^const writeOn = \(\) => controlState\.write && \(!merged \|\| !writeNeedNow\(\)\);$/m, "its write mode, over several machines while writing needs nothing more for the open session (#s595, #s577)");
  assert.match(appSource, /^  if \(merged && place\(indexState\.selected\)\?\.machine !== viewMachine\) return "session";$/m, "which is the machine the view reads, holding the selection: with none, writing needs a session");
  assert.match(appSource, /^  const handle = merged \? handleOf\(viewMachine\) : controlState;$/m, "…and on it, that machine's handle says whether this reader's writes reach it");
  assert.match(appSource, /^  return handle\.writes \? "" : handle\.writeNeed \|\| "monitor";$/m, "…by its writes, and else the reason it gives");
  assert.match(viewSource, /const controlActions = \{ write: options\.write, selectedId, selectedRow, /, "the compose box gets the host's write and the app's selection through the view");
  assert.match(storeSource, /writeOn\(\) \{ return !!this\.actions\.write\?\.on\(\); \}/, "with no write option, writing is never on");
  assert.match(storeSource, /answer = this\.actions\.write\?\.confirm\(\{ title: GRANT_TITLE, text, passcode \}\);/, "and the grant is the host's confirm");
  assert.match(nativeSource, /get writing\(\) \{ return !!this\.actions\.write\?\.on\(\); \}/, "native mode reads write mode through the view too");
  assert.match(appSource, /  write: \{ on/, "the app passes write");
  assert.match(appSource, /controlState\.write = !controlState\.write;\n  paintWrite\(\);\n  viewHandle\.writeChanged\(\);/, "the app's switch moves write mode, paints its own controls and tells the view");
  // The view imports no store of the app's: state.js is the app's alone (stage 7).
  // The view's modules are what session-view.js reaches by its static imports, and native mode, which
  // the view installs (the app imports it by name, at run time); none of them imports state.js.
  const closure = new Set();
  const walk = file => {
    if (closure.has(file.href)) return;
    closure.add(file.href);
    for (const m of readFileSync(file, "utf8").matchAll(/^(?:import|export) [^;]*? from "(\.[^"]+)";/gm)) walk(new URL(m[1], file));
  };
  walk(new URL("../src/codex-ui/session-view.js", import.meta.url));
  walk(new URL("../src/codex-ui/native-mode.js", import.meta.url));
  const viewModules = [...closure].map(href => href.slice(href.indexOf("/codex-ui/") + "/codex-ui/".length));
  for (const name of ["control-store.js", "preview.js", "record-store.js", "viewport.js", "components.js", "dialog-card.js", "view-state.js", "view-root.js", "shared/virtual-window.js"]) assert.ok(viewModules.includes(name), `the view's import closure holds ${name}`);
  assert.ok(!viewModules.includes("app.js") && !viewModules.includes("app-mount.js"), "and not the app");
  for (const href of closure) assert.doesNotMatch(readFileSync(new URL(href), "utf8"), /from "\.\.?\/state\.js"/, `${href.slice(href.indexOf("/codex-ui/") + 10)} imports nothing from state.js`);
  assert.ok(!viewModules.includes("state.js"), "the view's modules reach state.js by no path");
  // The confirm, run: the last ask goes on with the passcode given, an earlier or cancelled one does
  // not, and with no write option nothing is asked.
  {
    const confirmFn = /^  confirm\(text, then, passcode = false\) \{\n[\s\S]*?\n  \}\n/m.exec(storeSource);
    assert.ok(confirmFn, "the compose box asks through one method");
    const Klass = new Function("GRANT_TITLE", `return class { ${confirmFn[0]} };`)("Allow typing into this pane?");
    const asks = [], resolvers = [], went = [];
    const store = Object.assign(new Klass(), { actions: { write: { on: () => true, confirm: ask => { asks.push(ask); return new Promise(resolve => resolvers.push(resolve)); } } } });
    store.confirm("first", given => went.push(["first", given]));
    store.confirm("second", given => went.push(["second", given]), true);
    resolvers[0]("late");
    resolvers[1]("1234");
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual(asks, [{ title: "Allow typing into this pane?", text: "first", passcode: false }, { title: "Allow typing into this pane?", text: "second", passcode: true }], "the host is asked with the title, the words and whether a passcode is wanted");
    assert.deepEqual(went, [["second", "1234"]], "only the last ask goes on, with the passcode given");
    store.confirm("third", given => went.push(["third", given]));
    resolvers[2](null);
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual(went, [["second", "1234"]], "a cancelled ask does not");
    const none = Object.assign(new Klass(), { actions: {} });
    none.confirm("nobody", () => went.push(["nobody"]));
    await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual(went, [["second", "1234"]], "and with no write option nothing goes on");
  }
  const at = viewSource.lastIndexOf("\nreturn fenced({\n");
  assert.ok(at > 0, "the view returns its handle as an object literal at the end of mountSessionView");
  const handle = viewSource.slice(at);
  const members = new Set([...handle.matchAll(/^  (?:get |async )?([A-Za-z]+)(?=[(:])/gm)].map(m => m[1]));
  const called = new Set([...appSource.matchAll(/\bviewHandle\??\.([A-Za-z]+)/g)].map(m => m[1]));
  for (const name of called) assert.ok(members.has(name), `the app calls viewHandle.${name}, which the view's handle has`);
  console.log("#s429 mount interface cases passed");
}

// #s430 stage 2 (design/session-list-component.md): the session list is one component the app mounts
// as a host would, and the two call each other by NAME, as the app and the view do: every option the
// list reads is documented and passed, every member of the handle the app calls is one the list
// returns, and the list finds its elements inside its own element.
{
  const call = /^listHandle = mountSessionList\(page\.byId\("sessionList"\), \{\n([\s\S]*?)\n\}\);/m.exec(appSource);
  assert.ok(call, "the app mounts the list in one call with an options literal, on the shell's empty #sessionList (stage 3)");
  const passed = new Set([...call[1].matchAll(/^  ([A-Za-z]+)(?=[:,])/gm)].map(m => m[1]));
  const destructured = /^const \{ (.+) \} = options;$/m.exec(listSource);
  assert.ok(destructured, "the list takes its plain options by destructuring");
  assert.doesNotMatch(listSource, /\boptions\[/, "no option is read by a computed name");
  const read = new Set([...listSource.matchAll(/\boptions\.([A-Za-z]+)/g)].map(m => m[1]));
  for (const m of destructured[1].matchAll(/(?:^|\}, |, )([A-Za-z]+) = /g)) read.add(m[1]);
  const doc = /\/\*\* Draw the session list in `element`[\s\S]*?\*\/\nexport function mountSessionList\(element, options = \{\}\) \{/.exec(listSource);
  assert.ok(doc, "mountSessionList carries its doc comment");
  const heads = [...doc[0].matchAll(/^ \*  - ((?:`[^`]*`(?:, | and )?)+):/gm)].map(m => m[1]);
  const documented = new Set(heads.flatMap(head => [...head.matchAll(/`([A-Za-z]+)(?:\([^`]*\))?`/g)].map(m => m[1])));
  const OPTIONS = ["theme", "show", "keyboard", "backend", "persist", "onOpen", "onIndex", "onToast", "projectTree", "projectActions", "newSession", "layer", "place"];
  assert.deepEqual([...read].sort(), [...OPTIONS].sort(), "the list reads exactly the options the design gives it");
  assert.deepEqual([...documented].sort(), [...OPTIONS].sort(), "and its doc comment documents each");
  // Stage 4: the app passes `show` as the native app names it (#s596, mountApp's stage 4), none on the
  // monitor's page; and with one server it reads that server for both parts, the page's (#s540), so it
  // passes no `backend`; over several machines (#s595) it gives the list the merged source, alone.
  assert.deepEqual([...passed].sort(), OPTIONS.filter(name => name !== "backend").sort(), "and the app passes every one but backend");
  assert.match(call[1], /^  \.\.\.\(merged \? \{ backend: merged \} : \{\}\),$/m, "and over several machines, the merged source as the list's backend");
  // The handle, and what the app calls of it.
  const at = listSource.lastIndexOf("\nreturn fenced({\n");
  assert.ok(at > 0, "the list returns its handle as an object literal at the end of mountSessionList, fenced (stage 4)");
  const members = new Set([...listSource.slice(at).matchAll(/^  ([A-Za-z]+)(?=: |\(\) \{)/gm)].map(m => m[1]));
  const HANDLE = ["redraw", "refresh", "start", "stop", "grouped", "rows", "row", "workers", "selected", "select", "keys", "compact", "setSource", "setBuckets", "filtered", "setTheme", "unmount"];
  assert.deepEqual([...members].sort(), [...HANDLE].sort(), "the handle holds the members the design names");
  const handleDoc = /The handle: ([\s\S]*?)\n \*\n/.exec(doc[0]);
  assert.ok(handleDoc, "the doc comment describes the handle");
  for (const name of HANDLE) assert.match(handleDoc[1], new RegExp(`\`${name}[(\`]`), `the doc comment names the handle's ${name}`);
  const called = new Set([...appSource.matchAll(/\blistHandle\??\.([A-Za-z]+)/g)].map(m => m[1]));
  for (const name of called) assert.ok(members.has(name), `the app calls listHandle.${name}, which the list's handle has`);
  // Choosing a session: the list says it and moves nothing; the host takes it as the selection
  // (`select`, the list's half, said to nobody) when it opens it, and the app's own half follows.
  assert.match(listSource, /function chooseSession\(id, push\) \{\n  if \(!id\) return;\n  options\.onOpen\?\.\(\{ id, push \}\);\n\}/, "a choice in the list is said, and the list's selection is the host's to move");
  assert.match(listSource, /^  select: id => \{ if \(id\) take\(id\); \},$/m, "the host's selection is taken and not said");
  assert.match(listSource, /if \(session\) \{\n(?:    \/\/[^\n]*\n)*    if \(event\.detail > 0[^\n]*\n    chooseSession\(session\.dataset\.session, true\); return;\n  \}/, "a row is a choice");
  assert.match(listSource, /const id = rows\[next\]\.dataset\.session;\n  rows\[next\]\.focus\(\); focusPressed = false; chooseSession\(id, true\);/, "and so is a list key");
  assert.match(appSource, /^  onOpen: \(\{ id, push \}\) => selectSession\(id, push\),$/m, "the app answers a choice as it opens any session");
  assert.match(appSource, /listHandle\.select\(id\);\n  showSession\(id, push\);/, "and a selection it starts is the list's half, then its own");
  // The list's elements are its element's: no lookup through the page, whose focus alone it reads. A
  // layer floats in the list's own element when the host names none, where the list's stylesheet
  // reaches it (stage 3); the page's body is out of that stylesheet's reach.
  assert.doesNotMatch(listSource, /\bpage\.(?:byId|\$\$?)\(/, "the list looks nothing up in the page");
  assert.deepEqual([...new Set([...listSource.matchAll(/\bpage\.([A-Za-z$]+)/g)].map(m => m[1]))].sort(), ["active"], "it reads the page's focus, nothing else");
  assert.match(listSource, /const layer = kind => options\.layer\?\.\(kind\) \|\| sessionList;/, "a host that names no layer gets the list's floating layers in the list's own element");
  // Since stage 3 it builds its markup from its own template and keeps what it built: the tree goes in
  // its element, and every part its host shows elsewhere goes through `place`, which the app answers
  // where the list used to put each itself.
  assert.match(listSource, /^import \{ SESSION_LIST_MARKUP \} from "\.\/session-list-markup\.js";$/m, "the list's markup is its own module's");
  assert.match(listSource, /^const tree = built\("tree"\);$/m, "the tree is built from the template…");
  assert.match(listSource, /^element\.append\(tree\);$/m, "…into the list's element");
  assert.doesNotMatch(listSource, /\b(?:inList|element)\.(?:querySelector|\$|byId)\(/, "and it looks up nothing, in its element or the page: it keeps what it built");
  for (const part of ["controls", "sheet", "rail-filter", "marks"]) {
    assert.match(listSource, new RegExp(`^  (?:if \\(hasSheet\\) )?options\\.place\\("${part}", [A-Za-z]+\\);$`, "m"), `the list hands its host the ${part}`);
    assert.match(appSource, new RegExp(`^  (?:else )?if \\(part === "${part}"\\) page\\.`, "m"), `and the app places the ${part}`);
  }
  assert.match(appSource, /^  else if \(part === "marks"\) page\.byId\("sidebarMini"\)\.append\(node\);$/m, "the marks at the rail's end");
  assert.match(appSource, /^  place: placeListPart,$/m, "the app answers `place`");
  assert.match(listSource, /\} else \{\n  const head = document\.createElement\("div"\);\n  head\.className = "session-list-head";\n  head\.append\(controls\);\n  if \(hasSheet\) head\.append\(filterSheet\);\n  element\.prepend\(head\);\n\}/, "a host that places nothing gets the controls and the sheet in a head at the top of the list");
  assert.match(productionCss, /\n#sessionList>\.session-list-head\{position:relative;/, "…the sheet's containing block");
  // The rail's flyout hosts the sheet and gives it back where it was placed, never to a head it finds.
  assert.match(listSource, /sheetHome = \{ parent: filterSheet\.parentNode, next: filterSheet\.nextSibling \}; railFlyout\.appendChild\(filterSheet\);/, "the flyout remembers where the sheet stood");
  assert.match(listSource, /filterSheet\.hidden = true; returnFilterSheet\(\);/, "and puts it back there");
  assert.match(listSource, /^layer\("flyout"\)\.appendChild\(railFlyout\);$/m, "the rail's flyout floats where the host says");
  assert.match(appSource, /^  layer: kind => \(kind === "flyout" \? page\.body\(\) : app\),$/m, "which is the body, and the app for a section's menu, as before");
  // The app holds none of the list's code any more.
  for (const name of ["renderTree", "groupedSessions", "sessionTreeRow", "openRailFlyout", "openSectionMenu", "setBuckets", "refreshLayout", "applyIgnore", "stepList"]) assert.doesNotMatch(appSource, new RegExp(`function ${name}\\(`), `app.js no longer holds ${name}`);
  assert.doesNotMatch(appSource, /new SessionIndexStore|tree\.onclick/, "nor the index or the tree's handlers");
  console.log("#s430 list mount interface cases passed");
}

// #s430 stage 4 (design/session-list-component.md): the options and the events as the app uses them,
// as the view's (its stages 6 and 7). The names are the list's own exports and any other is refused; a
// control switched off is not drawn and what it would choose is not applied, while the reader's choice
// is kept; engaged, the list's keys answer only on its own rows; the app tells the list when it is drawn
// small; and the unmount stops all the list started and leaves the element as the host gave it.
{
  const literal = name => {
    const m = new RegExp(`^export const ${name} = Object\\.freeze\\(\\[([\\s\\S]*?)\\]\\);$`, "m").exec(listSource);
    assert.ok(m, `the list exports ${name}`);
    return [...m[1].matchAll(/"([^"]+)"/g)].map(x => x[1]);
  };
  const MOUNT = literal("MOUNT_OPTIONS"), CONTROLS = literal("OPTIONAL_CONTROLS"), MODES = literal("KEYBOARD_MODES");
  assert.deepEqual(MOUNT.slice().sort(), ["backend", "keyboard", "layer", "newSession", "onIndex", "onOpen", "onToast", "persist", "place", "projectActions", "projectTree", "show", "theme"], "MOUNT_OPTIONS names every option the list reads, and no other");
  assert.deepEqual(CONTROLS, ["filter", "hiding", "arrangements"], "the controls a host may switch off");
  assert.deepEqual(MODES, ["engaged", "page"], "and the two keyboards");
  // The guards, run over fakes: the prologue from the first name check to the empty element's.
  const guards = /^(for \(const name of Object\.keys\(options\)\)[\s\S]*?this one holds the host's nodes"\);)$/m.exec(listSource);
  assert.ok(guards, "the list checks its options and its element before it touches anything");
  const guard = new Function("element", "options", "MOUNT_OPTIONS", "OPTIONAL_CONTROLS", "KEYBOARD_MODES", `${guards[1]}\nreturn keyboardMode;`);
  const empty = () => ({ id: "", childNodes: [{ nodeType: 3, data: "\n  " }] });
  const mount = (options, element = empty()) => { try { return guard(element, options, MOUNT, CONTROLS, MODES); } catch (error) { return `refused: ${error.message}`; } };
  assert.equal(mount({}), "engaged", "engaged by default");
  assert.equal(mount({ keyboard: "page", show: { filter: false, hiding: true, arrangements: false }, onToast: () => {} }), "page", "the page's keyboard, and controls switched on and off by name");
  for (const [options, why] of [[{ toast: () => {} }, "toast"], [{ compact: () => true }, "compact"], [{ show: { reading: false } }, "reading"], [{ show: { filter: "no" } }, "\"no\""], [{ keyboard: "capture" }, "capture"], [{ show: false }, "show as an object.*false"], [{ show: "filter" }, "show as an object.*\"filter\""], [{ show: ["filter"] }, "show as an object"], [{ show: () => {} }, "show as an object.*not a function"], [{ show: 1n }, "show as an object.*not a bigint"], [{ show: { filter: 1n } }, "true or false, not a bigint"], [{ keyboard: 1n }, "\"page\", not a bigint"]]) {
    assert.match(String(mount(options)), new RegExp(`^refused: .*${why}`), `a retired option, an unknown control, a value that is not a boolean, a show that is not an object, an unknown keyboard is refused: ${why}`);
  }
  assert.equal(mount({ show: null }), "engaged", "a show left empty is no show");
  // #s540: a server of the list's own, a handle; anything else is refused before the list draws.
  assert.equal(mount({ backend: { base: "/b", paired: true, fetch: () => {} } }), "engaged", "a backend handle of its own is taken");
  assert.equal(mount({ backend: null }), "engaged", "and a backend left empty is the page's");
  assert.match(String(mount({ backend: "/b" })), /^refused: .*backend handle/, "a backend that is not a handle is refused");
  assert.match(listSource, /^const listBackend = \(\) => options\.backend \|\| backend\(\);$/m, "the list reads its own server, else the page's");
  assert.equal((listSource.match(/\bbackend\(\)\.fetch/g) || []).length, 0, "and never the page's handle directly");
  assert.match(listSource, /^\}, \{ backend: listBackend \}\);$/m, "its index reads the same server");
  assert.match(String(mount({}, { id: "tree", childNodes: [] })), /^refused: .*#tree/, "an element with another id is refused");
  assert.match(String(mount({}, { id: "", childNodes: [{ nodeType: 1 }] })), /^refused: .*host's nodes/, "and one holding the host's nodes");
  assert.match(listSource, /^const shows = name => options\.show\?\.\[name\] !== false;$/m, "each control is shown unless switched off");
  // A control off: not drawn, and what it chose not applied, the choice itself untouched.
  assert.match(listSource, /^const bucketFilterActive = \(\) => shows\("filter"\) && FILTER_BUCKETS\.some/m, "the filter off narrows nothing");
  assert.match(listSource, /^function treeAction\(target, kind\) \{\n  if \(!shows\("hiding"\)\) return "";/m, "hiding off draws no hide or restore");
  assert.match(listSource, /^function arrangement\(\) \{ return shows\("arrangements"\) \? indexState\.arrange : "tree"; \}$/m, "the arrangements off draw the tree");
  assert.match(listSource, /^function arrangeSource\(\) \{ return ARRANGE_SOURCES\.includes\(arrangement\(\)\) \? indexState\.arrange : null; \}$/m, "and read no other app's list");
  assert.match(listSource, /if \(open && shows\("arrangements"\)\) refreshSources\(\);/, "nor which apps could be followed");
  assert.match(listSource, /const flat = arrangement\(\) === "flat" \|\|/, "the tree reads the arrangement it draws");
  assert.doesNotMatch(listSource.slice(listSource.indexOf("function renderTree(")), /indexState\.flat\b/, "never the reader's own choice past it");
  for (const part of ["filter", "hiding", "arrangements"]) assert.match(listSource, new RegExp(`^if \\(shows\\("${part}"\\)\\) sheetParts\\.push\\(`, "m"), `the filter's sheet draws the ${part} part only while it is shown`);
  assert.match(listSource, /^filterSheet\.innerHTML = sheetParts\.join\(`\\n<div class="scope-menu-divider"><\/div>\\n`\);$/m, "joined as the sheet always was (#s703 took #s664's fold rows away)");
  assert.match(listSource, /^const hasSheet = sheetParts\.length > 0;$/m, "and with nothing to offer it is neither drawn nor handed over");
  // Keys: engaged, the list's element hears them and answers only on a row; the page's, the app's
  // keymap calls the handle's.
  const keymapBlock = /^const keyActions = \{ "list-next": \(\) => stepList\(1\), "list-prev": \(\) => stepList\(-1\) \};\nif \(keyboardMode === "engaged"\) element\.addEventListener\("keydown", event => \{\n[\s\S]*?\n\}, \{ signal \}\);$/m.exec(listSource);
  assert.ok(keymapBlock, "the list's keys are two actions, bound on its own element only when engaged");
  {
    const steps = [], handlers = [];
    const element = { addEventListener: (type, fn, options) => handlers.push({ type, fn, signal: options?.signal }) };
    const signal = { lifetime: "the list's" };
    const run = new Function("element", "resolveKey", "stepList", "keyboardMode", "signal", `${keymapBlock[0]}\nreturn keyActions;`);
    const row = { tagName: "BUTTON", closest: sel => (sel === ".tree-row" ? row : null) }, other = { tagName: "DIV", closest: () => null };
    const press = (key, target) => { const event = { key, target, prevented: false, preventDefault() { this.prevented = true; } }; handlers[0].fn(event); return event.prevented; };
    const actions = run(element, resolveKey, delta => steps.push(delta), "engaged", signal);
    assert.equal(handlers.length, 1, "engaged, one listener on the list's element");
    assert.equal(handlers[0].signal, signal, "carrying the list's signal");
    assert.deepEqual([press("ArrowDown", row), press("ArrowUp", row), press("ArrowDown", other), press("]", row), press("j", row)], [true, true, false, false, false], "↓ and ↑ on a row are the list's; on anything else, and any other key, they are the page's");
    assert.deepEqual(steps, [1, -1], "a step each");
    actions["list-next"](); actions["list-prev"]();
    assert.deepEqual(steps, [1, -1, 1, -1], "and the handle's keys step the same");
    handlers.length = 0;
    run(element, resolveKey, () => {}, "page", signal);
    assert.equal(handlers.length, 0, "the page's keyboard binds nothing");
    run(element, resolveKey, () => false, "engaged", signal);
    assert.equal(press("ArrowDown", row), false, "a step that moves nothing (a project's row, the last session) leaves the key to the page");
  }
  assert.match(listSource, /^  const at = rows\.indexOf\(page\.active\(\)\); if \(at < 0\) return false;$/m, "a step with no session row focused moves nothing");
  assert.match(listSource, /^  if \(next === at\) return false;$/m, "nor one past the last row, which chooses the same session no more");
  assert.match(listSource, /^  keys: keyActions,$/m, "the handle's keys are the list's actions");
  assert.match(listSource, /^  const carry = !focusPressed && tree\.contains\(active\) && active\.matches\?\.\("\.tree-row\.session"\) \? active\.dataset\.session : null;$/m, "a rewrite carries the focus of the session row that has it, unless a press gave it");
  assert.match(listSource, /^    tree\.innerHTML = treeHtml; treeWritten = treeHtml;\n    if \(carry\) \{ tree\.querySelector\(`\.tree-row\.session\[data-session="\$\{CSS\.escape\(carry\)\}"\]`\)\?\.focus\(\{ preventScroll: true \}\); focusPressed = false; \}$/m, "to the row's new self, as it writes it, still the keyboard's");
  assert.match(listSource, /^tree\.onpointerdown = \(\) => \{ lastInput = "press"; keptFocus = null; if \(tree\.contains\(page\.active\(\)\)\) focusPressed = true; \};\ntree\.addEventListener\("focusout", event => \{ keptFocus = page\.active\(\) === event\.target \? event\.target : null; \}\);\ntree\.addEventListener\("focusin", event => \{ if \(event\.target !== keptFocus\) focusPressed = lastInput === "press"; keptFocus = null; \}\);\ndocument\.addEventListener\("keydown", event => \{ if \(!\["Meta", "Control", "Alt", "Shift"\]\.includes\(event\.key\)\) \{ lastInput = "key"; keptFocus = null; \} \}, \{ capture: true, signal \}\);$/m, "a focus is the press's when a press in the tree came after the last key, a modifier alone not counting, and a press on the focused row makes its focus the press's; the window giving the focus back (a focusin on the row a focusout left focused, #s460) keeps whose it was, until a press or a key forgets that row");
  assert.match(listSource, /^    if \(event\.detail > 0 && session\.contains\(page\.active\(\)\)\) page\.active\(\)\.blur\(\);\n    chooseSession\(session\.dataset\.session, true\); return;$/m, "while a row clicked with the mouse gives the page back its keys");
  assert.match(listSource, /const forks = event\.target\.closest\("\[data-family-toggle\]"\); if \(forks\) \{ event\.stopPropagation\(\); if \(event\.detail > 0 && tree\.contains\(page\.active\(\)\)\) page\.active\(\)\.blur\(\);/, "and so does a fork chip clicked with the mouse, which may redraw nothing (#s460)");
  assert.match(appSource, /^  keyboard: "page",$/m, "the app keeps the page's keyboard");
  assert.match(appSource, /^  if \(Object\.hasOwn\(listHandle\.keys, action\)\) return listHandle\.keys\[action\];$/m, "and its keymap calls the list's keys");
  // Drawn small: the app's call, the flyouts' gate.
  assert.match(listSource, /^  compact: on => \{ compactOn = !!on; if \(!compactOn && !railFlyout\.hidden\) closeRailFlyout\(false\); \},$/m, "the host says when the list is drawn small, and a flyout open closes when it is no longer");
  assert.match(listSource, /clearTimeout\(railOpenTimer\); clearTimeout\(railCloseTimer\);\n  if \(!compactOn\) return;/, "the rail's flyouts open only then");
  assert.match(appSource, /^  app\.classList\.toggle\("sidebar-off", [^\n]*\);\n  listHandle\.compact\(app\.classList\.contains\("sidebar-off"\)\);$/m, "the app tells the list as it collapses or opens the sidebar");
  assert.equal((appSource.match(/classList\.(?:toggle|add|remove)\("sidebar-off"/g) || []).length, 1, "which is the one place it does");
  assert.doesNotMatch(appSource, /flyoutOpen|closeFlyout/, "the app no longer reaches into the flyout");
  // The controls are one strip a host can hold, drawn as no box.
  assert.match(listSource, /^const controls = document\.createElement\("div"\);\ncontrols\.className = "session-list-controls";$/m, "the controls are one element");
  assert.match(productionCss, /\n\.session-list-controls\{display:contents\}\n/, "that draws no box");
  // The unmount. Every listener the list binds on the page carries its signal (read to its closing
  // parenthesis, past strings and nested brackets).
  const body = listSource.slice(listSource.indexOf("export function mountSessionList(element, options = {}) {"));
  const calls = [];
  for (const m of body.matchAll(/(?:\b(?:document|window)\.|(?<![.\w]))addEventListener\(/g)) {
    let depth = 0, i = m.index + m[0].length, quote = null;
    for (; i < body.length; i++) {
      const c = body[i];
      if (quote) { if (c === "\\") i++; else if (c === quote) quote = null; continue; }
      if (c === '"' || c === "'" || c === "`") { quote = c; continue; }
      if (c === "(" || c === "[" || c === "{") depth++;
      else if (c === ")" || c === "]" || c === "}") { if (depth === 0) break; depth--; }
    }
    calls.push(body.slice(m.index, i + 1));
  }
  assert.equal(calls.length, 15, `the scan read the list's listeners on the page: the finger's hold's four (#s1105), the section menu's, the filter's and the flyout's three each, the last key's and the engagement's (${calls.length})`);
  assert.deepEqual(calls.filter(call => !/\bsignal \}\)$/.test(call)), [], "every one carries the list's signal");
  assert.match(body, /^const life = new AbortController\(\), signal = life\.signal;$/m, "the list's lifetime is one signal");
  for (const name of ["setTimeout", "clearTimeout"]) assert.match(body, new RegExp(`^const ${name} = `, "m"), `the list keeps every timer it starts (${name})`);
  assert.doesNotMatch(body, /\b(?:setInterval|requestAnimationFrame|MutationObserver)\(/, "and starts nothing else it would not keep");
  assert.deepEqual(body.match(/\bResizeObserver\(/g), ["ResizeObserver("], "but the one observer of its own width (#s431 stage 2)");
  assert.match(body, /^const widthWatch = new ResizeObserver\(fitWidth\);$/m, "which it keeps");
  const unmount = /^  unmount\(\) \{\n[\s\S]*?\n  \},\n/m.exec(body);
  assert.ok(unmount, "the handle has an unmount");
  for (const step of ["if (unmounted) return;", "unmounted = true;", "sessionIndex.stop();", "life.abort();", "widthWatch.disconnect();", "globalThis.clearTimeout(id)", "for (const node of [controls, filterSheet, filterMini, railMarks, railFlyout, sectionMenu, sectionScrim, insetProbe, ...cornerProbes.values()]) node?.remove();", "element.replaceChildren();", "element.removeAttribute(name)", "for (const [name, value] of elementBefore) element.setAttribute(name, value);"]) {
    assert.ok(unmount[0].includes(step), `the unmount does ${step}`);
  }
  assert.match(body, /^const elementBefore = \[\.\.\.element\.attributes\]\.map\(attribute => \[attribute\.name, attribute\.value\]\);\n(?:\/\/[^\n]*\n)*element\.id = "sessionList";$/m, "the element's attributes are read before the list writes any");
  // A host that unmounts the list from inside its own callback comes back into the list's code: the
  // redraw and another app's list ask for nothing then.
  assert.match(listSource, /^function renderTree\(\) \{\n(?:  \/\/[^\n]*\n)*  if \(unmounted\) return;$/m, "an unmounted list draws nothing, whoever asks");
  assert.match(listSource, /^function refreshLayout\(\) \{\n  if \(unmounted\) return Promise\.resolve\(\);$/m, "and asks for no other app's list");
  // Hiding off: an arranged list's session the reader hid is drawn as any other, with no restore.
  assert.match(listSource, /\$\{row\.hidden && shows\("hiding"\) \? "is-hidden" : ""\}/, "hiding off, no row is dimmed as hidden");
  // The filter's glyph says what its sheet offers, and with every control shown what it always said.
  {
    const named = /^const glyphName = [^\n]*;$/m.exec(listSource), statement = /^const glyphTitle = [\s\S]*?;$/m.exec(listSource);
    assert.ok(named && statement, "the glyph's name and title are worked out from what is shown");
    const glyph = off => new Function("shows", `${named[0]}\n${statement[0]}\nreturn [glyphName, glyphTitle];`)(name => !off.includes(name));
    const title = off => glyph(off)[1];
    assert.deepEqual([[], ["hiding"], ["filter"], ["filter", "arrangements"], ["filter", "hiding"]].map(off => glyph(off)[0]), ["Filter the sessions", "Filter the sessions", "Include hidden sessions", "Include hidden sessions", "Arrange the sessions"], "its name, on the glyph and the rail's, says the same");
    for (const label of ['filterBtn.setAttribute("aria-label", glyphName);', 'filterMini.title = glyphName;', 'filterMini.setAttribute("aria-label", glyphName);']) assert.ok(listSource.includes(label), `the name is the glyph's label: ${label}`);
    assert.equal(title([]), "Filter the sessions — active in the last 6 hours, blocked, idle — and include hidden ones", "every control shown, the title it always had");
    assert.equal(title(["hiding"]), "Filter the sessions — active in the last 6 hours, blocked, idle", "hiding off, no hidden ones offered");
    assert.equal(title(["filter"]), "Include hidden sessions, and arrange the list", "the filter off, what is left");
    assert.equal(title(["filter", "arrangements"]), "Include hidden sessions");
    assert.equal(title(["filter", "hiding"]), "Arrange the sessions");
  }
  // Work still out does nothing when it comes back: the index's read (its store's generation), another
  // app's list, the apps that could be followed, a hide or a restore.
  assert.match(listSource, /if \(unmounted \|\| arrangeSource\(\) !== source\) return;\n      const data = JSON\.parse\(text\);/, "another app's list");
  assert.match(listSource, /if \(unmounted \|\| arrangeSource\(\) !== source\) return;\n      const changed = layoutState\.error !== error\.message;/, "and its failure");
  assert.match(listSource, /if \(!data \|\| unmounted\) return;\n      sourceState = /, "the apps that could be followed");
  assert.match(listSource, /if \(unmounted\) return;\n {4,6}if \(!response\.ok\) throw new Error/, "a hide or a restore (each key's, #s738)");
  assert.match(listSource, /\} catch \(error\) \{ if \(!unmounted\) onToast\(/, "and its failure");
  const indexStore = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-index-store.js", import.meta.url), "utf8");
  assert.match(indexStore, /stop\(\) \{ this\.stopped = true; this\.generation\+\+;/, "the index's stop moves its generation");
  assert.match(indexStore, /if \(generation !== this\.generation \|\| this\.stopped\) return;/, "so a read from before it is dropped");
  // After the unmount the handle does nothing: run the list's fence over a handle like its own.
  {
    const fencedFn = /^function fenced\(handle\) \{\n[\s\S]*?\n\}\n/m.exec(body);
    assert.ok(fencedFn, "the handle is fenced in one place");
    let unmountedFlag = false;
    const calls = [];
    const make = new Function("isUnmounted", `const fenced = (() => { ${fencedFn[0].replace("unmounted ?", "isUnmounted() ?")} return fenced; })(); return fenced;`);
    const handle = make(() => unmountedFlag)({ rows: () => ["r"], select: id => calls.push(["select", id]), keys: { "list-next": () => calls.push(["next"]), label: "x" }, unmount() { unmountedFlag = true; calls.push(["unmount"]); } });
    assert.deepEqual(handle.rows(), ["r"]); handle.select("a"); handle.keys["list-next"]();
    handle.unmount(); handle.unmount();
    assert.deepEqual([handle.rows(), handle.select("b"), handle.keys["list-next"](), handle.keys.label], [undefined, undefined, undefined, "x"], "once unmounted every member does nothing and answers nothing");
    assert.deepEqual(calls, [["select", "a"], ["next"], ["unmount"], ["unmount"]], "the unmount itself stays callable (and is idempotent inside)");
  }
  console.log("#s430 list options and unmount cases passed");
}

// #s551 (design/app-mount.md, stage 2): the web app as one mount. Its options are one list, which it
// refuses any other name by, which is exactly what it reads, and which its doc comment documents; it
// checks its backend, its version and its element before it touches anything, so a refused call draws
// nothing and may be made again; a second call throws; it reads its own server and version, never the
// page's; and the monitor's page mounts it once, with the page's server and version, on its wrapper.
{
  const listed = /^export const MOUNT_OPTIONS = Object\.freeze\(\[([^\]]*)\]\);$/m.exec(mountSource);
  assert.ok(listed, "the mount lists its options in MOUNT_OPTIONS");
  const MOUNT = [...listed[1].matchAll(/"([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(MOUNT, ["backend", "machines", "assets", "version", "theme", "show", "onMachines", "reviewSheet", "frame"], "stage 2 takes one server and the brand's version; stage 3 (#s595) several machines and the assets the app carries; stage 4 (#s596) the native app's own");
  const body = mountSource.slice(mountSource.indexOf("export function mountApp("), mountSource.indexOf("export async function installNativeController("));
  const read = new Set([...body.matchAll(/\boptions\??\.([A-Za-z]+)/g)].map(m => m[1]));
  assert.deepEqual([...read].sort(), [...MOUNT].sort(), "MOUNT_OPTIONS is exactly the options the mount reads");
  const doc = mountSource.slice(mountSource.indexOf("/** Draw the web app into"), mountSource.indexOf("export function mountApp("));
  for (const name of MOUNT) assert.match(doc, new RegExp(`^ \\*  - \`${name}\``, "m"), `the mount's doc comment documents ${name}`);
  // The guards, run over fakes: from the once check to the element's.
  const guards = /^(if \(appMounted\)[\s\S]*?this one holds the host's nodes"\);\nconst merged = options\.machines \? mergedBackend\(options\.machines\) : null;)$/m.exec(mountSource);
  assert.ok(guards, "the mount checks it is not drawn yet, its options, its element and its machines before it touches anything");
  const { checkAssets } = await import("../../claude-monitor/src/codex-ui/backend.js");
  const { mergedBackend } = await import("../../claude-monitor/src/codex-ui/merged-source.js");
  const controlsOf = source => JSON.parse(`[${/^export const OPTIONAL_CONTROLS = Object\.freeze\(\[([^\]]*)\]\);$/m.exec(source)[1]}]`);
  const [VIEW_CONTROLS, LIST_CONTROLS] = [controlsOf(viewSource), controlsOf(listSource)];
  assert.deepEqual([VIEW_CONTROLS, LIST_CONTROLS], [["reading", "history", "detach"], ["filter", "hiding", "arrangements"]], "the controls a part may switch off, as each declares them");
  const guard = new Function("element", "options", "MOUNT_OPTIONS", "appMounted", "page", "checkAssets", "mergedBackend", "VIEW_CONTROLS", "LIST_CONTROLS", `${guards[1]}\nreturn "drawn";`);
  const empty = () => ({ isConnected: true, childNodes: [{ nodeType: 3, data: "\n  " }] });
  const handle = { base: "/m", paired: true, fetch: () => {} };
  const bare = { byId: () => null };
  const mount = (options, element = empty(), mounted = false, onPage = bare) => { try { return guard(element, options, MOUNT, mounted, onPage, checkAssets, mergedBackend, VIEW_CONTROLS, LIST_CONTROLS); } catch (error) { return `refused: ${error.message}`; } };
  assert.equal(mount({ backend: handle }), "drawn", "a backend handle is all it needs");
  // #s595: several machines, each its handle, with the assets the app carries; or one server with them.
  const assets = { mdrev: "app://monitor/vendor", mdrevVersion: "1.1.74", mermaid: "app://monitor/vendor/mermaid.min.js" };
  const machines = [{ machine: "mini", label: "tern-mini", handle }, { machine: "book", label: "skua-book", handle: { ...handle, base: "/b" } }];
  assert.equal(mount({ machines, assets }), "drawn", "machines and the assets the app carries");
  assert.equal(mount({ machines: machines.slice(0, 1), assets, version: "1.2.3" }), "drawn", "one machine is a list too");
  assert.equal(mount({ backend: handle, assets }), "drawn", "one server may take the assets as well");
  assert.equal(mount({ backend: handle, assets: { ...assets, mdrev: "" } }), "drawn", "mdrev's bundle at the page's root");
  assert.equal(mount({ backend: handle, version: "1.2.3" }), "drawn", "and a version for its brand");
  assert.equal(mount({ backend: handle, version: null }), "drawn", "a version left empty is none");
  // #s596: the native app's own, each optional.
  assert.equal(mount({ machines, assets, theme: "dark", show: { detach: false, arrangements: false }, onMachines: () => {}, reviewSheet: true, frame: () => "app-frame://page/1" }), "drawn", "the native app's: a start theme, controls off, its Machines row, Review at every width and its frame");
  assert.equal(mount({ backend: handle, theme: "light", show: {}, reviewSheet: false }), "drawn", "a light start, no control off, no sheet");
  assert.equal(mount({ backend: handle, theme: null, show: null, onMachines: null, reviewSheet: null, frame: null }), "drawn", "each left empty is none");
  // #s772: a machine's own address, for the link a record's Copy link copies; http(s) only, or none.
  assert.equal(mount({ machines: [{ ...machines[0], address: "https://tern-mini.example.ts.net:2727" }, { ...machines[1], address: null }], assets }), "drawn", "a machine's address, and one with none");
  assert.equal(mount({ machines: [{ ...machines[0], address: "http://192.0.2.7:2727/" }], assets }), "drawn", "plain http too");
  for (const [options, why] of [
    [{}, "needs its backend"],
    [{ backend: "/m" }, "backend handle.*\"/m\""],
    [{ backend: { base: "/m" } }, "backend handle"],
    [{ backend: handle, version: 3 }, "version as a string.*3"],
    [{ backend: handle, machines }, "one server .* or several machines .*, not both"],
    [{ machines: [], assets }, "machines as a list .*never empty, not \\[\\]"],
    [{ machines: "mini", assets }, "machines as a list .*not \"mini\""],
    [{ machines }, "machines with its assets"],
    [{ machines, assets: null }, "machines with its assets"],
    [{ machines: [{ machine: "mini/1", handle }], assets }, "no \"/\" in it"],
    [{ machines: [machines[0], machines[0]], assets }, "two machines named mini"],
    [{ machines: [{ machine: "mini" }], assets }, "through a backend handle"],
    [{ machines: [{ ...machines[0], address: "app://monitor/" }], assets }, "address as its own http\\(s\\) address.*\"app://monitor/\""],
    [{ machines: [{ ...machines[0], address: "tern-mini" }], assets }, "address as its own http\\(s\\) address.*\"tern-mini\""],
    [{ machines: [{ ...machines[0], address: 2727 }], assets }, "address as its own http\\(s\\) address.*2727"],
    // Assembled at run time: CI's secret scan reads every line, and a password in an address is its shape.
    [{ machines: [{ ...machines[0], address: ["https://reader", "not-a-secret@tern-mini.example.ts.net:2727/"].join(":") }], assets }, "address as its own http\\(s\\) address.*no user or password"],
    [{ machines: [{ ...machines[0], address: "https://reader@tern-mini.example.ts.net:2727/" }], assets }, "address as its own http\\(s\\) address.*no user or password"],
    [{ backend: handle, assets: "app://monitor" }, "assets as \\{ mdrev, mdrevVersion, mermaid \\}"],
    [{ backend: handle, assets: { ...assets, styles: "x" } }, "no asset named styles"],
    [{ backend: handle, assets: { ...assets, mdrevVersion: "" } }, "mdrevVersion as a string that is not empty"],
    [{ backend: handle, assets: { mdrev: "/v", mdrevVersion: "1" } }, "mermaid as a string that is not empty"],
    [{ backend: handle, assets: { ...assets, mdrev: null } }, "mdrev as a base"],
    [{ backend: handle, keyboard: "page" }, "no option named keyboard"],
    [{ backend: handle, detachTo: "/d" }, "no option named detachTo"],
    [{ backend: handle, theme: "sepia" }, "theme as \"light\" or \"dark\".*\"sepia\""],
    [{ backend: handle, show: [] }, "show as an object"],
    [{ backend: handle, show: "detach" }, "show as an object.*\"detach\""],
    [{ backend: handle, show: { compose: false } }, "no optional control named compose; .*reading, history, detach, filter, hiding, arrangements"],
    [{ backend: handle, show: { detach: 0 } }, "shows detach or not by true or false, not 0"],
    [{ backend: handle, onMachines: "/machines" }, "onMachines as the function its Machines row calls"],
    [{ backend: handle, reviewSheet: "yes" }, "review sheet at every width or not by true or false, not \"yes\""],
    [{ backend: handle, frame: "app-frame://x" }, "frame as a function"],
  ]) assert.match(String(mount(options)), new RegExp(`^refused: .*${why}`), `refused: ${why}`);
  // #s772: the refusal names the address without its user and password, which a host may log.
  const withCredentials = String(mount({ machines: [{ ...machines[0], address: ["https://reader", "not-a-secret@tern-mini.example.ts.net:2727/x"].join(":") }], assets }));
  assert.match(withCredentials, /not "https:\/\/…@tern-mini\.example\.ts\.net:2727\/x"$/, "the address is named with its credentials left out");
  assert.doesNotMatch(withCredentials, /reader|not-a-secret/, "neither the user nor the password is in the refusal");
  for (const [options, why] of [[null, "as an object, not null"], ["/m", "as an object, not \"/m\""], [[handle], "as an object"]]) {
    assert.match(String(mount(options)), new RegExp(`^refused: .*${why}`), `options that are no object are refused: ${why}`);
  }
  assert.match(String(mount({ backend: handle }, null)), /^refused: .*none was given/, "no element is refused");
  assert.match(String(mount({ backend: handle }, { isConnected: false, childNodes: [] })), /^refused: .*not on it/, "nor one off the page, whose ids the app could not find");
  assert.match(String(mount({ backend: handle }, empty(), false, { byId: id => (id === "app" ? {} : null) })), /^refused: .*holds one already/, "nor on a page holding an #app of its own, which the app would take for its own");
  assert.match(String(mount({ backend: handle }, { isConnected: true, childNodes: [{ nodeType: 1 }] })), /^refused: .*host's nodes/, "and one holding the host's nodes");
  assert.match(String(mount({ backend: handle }, { isConnected: true, childNodes: [{ nodeType: 8, data: "" }] })), /^refused: .*host's nodes/, "a comment too");
  assert.match(String(mount({ backend: handle }, empty(), true)), /^refused: .*once per page/, "a second call throws, whatever it passes");
  assert.match(mountSource, /this one holds the host's nodes"\);\nconst merged = options\.machines \? mergedBackend\(options\.machines\) : null;\nappMounted = true;\nuseBackend\(options\.backend \|\| options\.machines\[0\]\.handle\);\nelement\.classList\.add\("app-mount"\);\nelement\.innerHTML = APP_SHELL_MARKUP;\n/, "the page counts as holding the app only once every guard has passed, and nothing is drawn before; over several machines the page's components start on the first machine's handle, never the merged source, whose URLs are refused");
  // Its own server and version, never the page's.
  assert.doesNotMatch(mountSource, /\bbackend\(\)|dataset\.version|import \{[^}]*\bbackend\b[^}]*\} from "\.\/backend\.js"/, "the mount reads no page-wide server and no body's version");
  assert.match(mountSource, /^  backend: handleOf\(viewMachine\),$/m, "the view is mounted on the mount's server, or on the machine it is mounted on now");
  assert.match(mountSource, /^const handles = new Map\(\(options\.machines \|\| \[\]\)\.map\(entry => \[entry\.machine, entry\.handle\]\)\);\nconst handleOf = machine => \(merged \? handles\.get\(machine\) : options\.backend\);$/m, "which is the one server's, or that machine's own handle, as the app mounted with it");
  assert.match(mountSource, /\.textContent = `v\$\{options\.version \|\| "dev"\}`;/, "the brand names the mount's version");
  // #s596: the native app's own reach the parts that take them, and nothing else does.
  assert.match(mountSource, /^const showFor = controls => Object\.fromEntries\(Object\.entries\(options\.show \|\| \{\}\)\.filter\(\(\[name\]\) => controls\.includes\(name\)\)\);$/m, "show is split by the controls each part declares");
  assert.match(mountSource, /^listHandle = mountSessionList\([\s\S]*?^  show: showFor\(LIST_CONTROLS\),$/m, "the list gets its own");
  const viewCall = /^viewHandle = mountSessionView\(viewRoot\.element\(\), \{\n([\s\S]*?)\n\}\);/m.exec(mountSource)[1];
  for (const line of ["  show: showFor(VIEW_CONTROLS),", "  reviewSheet: options.reviewSheet ?? undefined,", "  frame: options.frame ?? undefined,", "  linkFor: linkOn(viewMachine),", "  version: options.version ?? undefined,"]) assert.ok(viewCall.split("\n").includes(line), `the view gets ${line.trim()}`);
  // #s772: the link on a machine with an address is that machine's page for the session, by its own id.
  const linkOnSource = /^const addresses = [^\n]*\n[\s\S]*?^const linkOn = (machine => \{[\s\S]*?^\};)$/m.exec(mountSource);
  assert.ok(linkOnSource, "the mount builds each machine's link");
  const linkOn = new Function("addresses", `return ${linkOnSource[1].slice(0, -1)};`)(new Map([["book", new URL("https://skua-book.example.ts.net:2727/?x=1#y")]]));
  assert.equal(linkOn("mini"), undefined, "a machine with no address gives the view no link, so the page's own decides");
  assert.equal(linkOn("book")({ session: "cccc-1", record: "b7" }), "https://skua-book.example.ts.net:2727/?session=cccc-1#b7", "one with an address: its page for the session by its own id, the record's hash, nothing else of the address's query or hash");
  assert.match(mountSource, /^if \(options\.onMachines\) drawMachines\(options\.onMachines\);$/m, "the Machines row and glyph are drawn only for onMachines");
  assert.match(mountSource, /^  row\.onclick = head\.onclick = rail\.onclick = \(\) => onMachines\(\);\n  page\.byId\("searchBtn"\)\.after\(row\);\n  page\.byId\("themeBtn"\)\.before\(head\);\n  \(railFilter \|\| page\.byId\("sidebarMiniSearch"\)\)\.after\(rail\);$/m, "the row after Search, the drawer head's glyph before the theme (#s705), the rail's after its filter (or Search, with no filter), each calling it");
  const themeToStart = new Function(`return ${/^export const themeToStart = (.*);$/m.exec(mountSource)[1]}`)();
  for (const [stored, start, opens] of [
    [null, undefined, null], [null, "dark", "dark"], [null, "light", "light"],
    ["dark", "light", "dark"], ["light", "dark", null], ["dark", undefined, "dark"], ["sepia", "dark", null],
  ]) assert.equal(themeToStart(stored, start), opens, `stored ${stored}, start ${start}: opens ${opens}`);
  assert.match(mountSource, /^const openTheme = themeToStart\(localStorage\.getItem\("am-demo-theme"\), options\.theme\);\nif \(openTheme === "dark"\) page\.html\(\)\.dataset\.theme = "dark";\nelse if \(openTheme === "light"\) delete page\.html\(\)\.dataset\.theme;$/m, "the reader's stored theme first, then the app's start");
  // The monitor's page: one call, on its wrapper, with its own server and the version its body carries.
  assert.equal((hostSource.match(/\bmountApp\(/g) || []).length, 1, "app.js mounts the web app once");
  assert.match(hostSource, /^mountApp\(page\.byId\("appMount"\), \{ backend: backend\(\), version: page\.body\(\)\.dataset\.version \|\| undefined \}\);$/m, "on the page's wrapper, with the page's server and version");
  assert.match(hostSource, /^export \{ installNativeController \} from "\.\/app-mount\.js";$/m, "and native mode's entry still finds its hook there");
  console.log("#s551 app mount cases passed");
}
// #s595 (design/app-mount.md, "Kept for the native app"): `assets`, the view's, withheld from hosts. The
// app carries mdrev's bundle and the Mermaid runtime itself, so the view loads both from there and
// every document is read with that release; every route, mdrev's included, still goes through the
// handle of the machine the view is mounted on, and no server is asked which release it serves.
{
  const { assets, backend, backendHandle, useAssets, useBackend } = await import("../../claude-monitor/src/codex-ui/backend.js");
  const before = backend();
  const { mdrevVersion } = await import("../../claude-monitor/src/codex-ui/mdrev-pane.js");
  const mdrevSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/mdrev-pane.js", import.meta.url), "utf8");
  const viewText = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const machine = backendHandle({ base: "app://d/mini", mdrevVersion: "1.1.70" });
  useBackend(machine);
  useAssets(undefined);
  assert.equal(mdrevVersion(), "1.1.70", "without assets the view reads the release its server pins");
  useAssets({ mdrev: "app://monitor/vendor/", mdrevVersion: "1.1.74", mermaid: "app://monitor/vendor/mermaid.min.js" });
  assert.equal(mdrevVersion(), "1.1.74", "with them, the release the app carries, whatever the machine pins");
  assert.equal(assets().mdrevUrl("/mdrev/1.1.74/mdrev.js"), "app://monitor/vendor/mdrev/1.1.74/mdrev.js", "the bundle from the app's own copy");
  assert.equal(assets().mermaid, "app://monitor/vendor/mermaid.min.js");
  assert.throws(() => assets().mdrevUrl("mdrev.js"), /not a bundle path/, "a bundle path is a path");
  assert.equal(machine.mdrevUrl("/api/mdrev/open?path=x"), "app://d/mini/api/mdrev/open?path=x", "mdrev's routes stay the machine's");
  useAssets(undefined);
  assert.equal(assets(), null, "a view mounted without assets reads its server's again");
  useBackend(before);
  // Both halves of the bundle load through the one join, the fallback asks no server under assets,
  // and every route of mdrev's (the contract's two prefixes, `/markdown` for a tab) is the handle's.
  assert.match(mdrevSource, /^const bundleUrl = \(path, handle\) => \(assets\(\) \? assets\(\)\.mdrevUrl\(path\) : handle\.mdrevUrl\(path\)\);$/m, "the bundle loads from the app's copy, or the mount's server's");
  assert.equal((mdrevSource.match(/bundleUrl\(`\/mdrev\/\$\{version\}\/mdrev\.(css|js)`, handle\)/g) || []).length, 2, "the stylesheet and the module both");
  assert.match(mdrevSource, /loading = importBundle\(version, handle\)\.catch\(async error => \{\n      if \(assets\(\)\) throw error;\n      const now = await servedVersion\(handle\);/, "#s352's fallback asks no server under assets");
  for (const line of mdrevSource.split("\n").filter(line => /CONTRACT|"\/markdown|`\/markdown/.test(line) && /\b(fetch|Url)\(/.test(line))) {
    assert.doesNotMatch(line, /assets\(\)|bundleUrl/, `a route of mdrev's goes through the handle: ${line.trim()}`);
  }
  assert.match(viewText, /^if \(options\.backend\) useBackend\(options\.backend\);\nuseAssets\(options\.assets\);$/m, "the view says its assets as it mounts, none where its host gave none");
  assert.match(viewText, /^checkAssets\(options\.assets, "mountSessionView"\);$/m, "and refuses any but { mdrev, mdrevVersion, mermaid } before it draws");
  assert.match(viewText, /^useMermaidRuntime\(path => assets\(\)\?\.mermaid \|\| backend\(\)\.url\(path\)\);$/m, "the Mermaid runtime from the app's copy, or the server");
  console.log("#s595 assets cases passed");
}
// #s429 stage 6: the optional controls and the keys a host may change. A control switched off is
// not drawn and takes no key; engaged, the view's keys answer only while the reader works in it.
{
  // Reading off: the cluster is never placed, at any width, and its keys are not the view's.
  for (const placed of [/^if \(shows\("reading"\)\) byId\("sessionFoldAll"\)\.after\(readingCluster\);$/m, /if \(shows\("reading"\)\) dockPill\.append\(readingCluster\);/, /if \(shows\("reading"\)\) byId\("sessionFoldAll"\)\.after\(readingCluster\);\n    \}/]) assert.match(viewSource, placed, "the Reading menu is placed only while it is on");
  assert.equal((viewSource.match(/\.(?:after|append)\(readingCluster\)/g) || []).length, 3, "and nowhere else");
  assert.match(viewSource, /if \(!shows\("reading"\)\) for \(const action of \["wrap", "size-down", "size-up"\]\) delete keyActions\[action\];/, "its keys go with it");
  const readingKeys = KEYMAP.filter(b => ["wrap", "size-down", "size-up"].includes(b.action)).map(b => b.key).sort();
  assert.deepEqual(readingKeys, ["+", "-", "=", "_", "w"], "the keys that go are the Reading menu's");
  assert.match(viewSource, /if \(!shows\("history"\)\) readingSection\.querySelector\("\[data-history-save\]"\)\.closest\("\.reading-row"\)\.remove\(\);/, "the viewport history's Save goes with history off");
  const previewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(previewSrc, /\.\.\.\(this\.actions\.detach === false \? \[\] : \[this\.newTab\]\)/, "the ↗ is kept out of the pane's head with detach off");
  assert.match(viewSource, /detach: shows\("detach"\)/, "the view tells the pane");
  // The app's keymap leaves a key it has no action for to the page, as the view's own does.
  assert.match(appSource, /\(action, event\) => \{ const run = keyAction\(action\); return run \? run\(event\) : false; \}\);/, "the app takes no key it has no action for (#s509: the action sees the event, so ⌘F with no session selected is left to the browser)");
  // #s595: a key reaches the view mounted when it comes, never the first view's keys copied at the
  // mount (a view mounted again on another machine has keys of its own), in the order the app's one
  // table gave: the sidebar's toggle, the list's keys, the app's search, the view's.
  {
    const lookup = /^function keyAction\(action\) \{\n[\s\S]*?\n\}$/m.exec(appSource);
    assert.ok(lookup, "the app looks a key's action up as the key comes");
    const said = [];
    const state = { listHandle: { keys: { "list-next": () => said.push("list"), search: undefined } }, viewHandle: { keys: { search: () => said.push("view search"), wrap: () => said.push("first view") } } };
    const resolve = new Function("appKeys", "state", `with (state) { ${lookup[0]}\nreturn action => keyAction(action); }`)({ search: () => said.push("app search"), "sidebar-toggle": () => said.push("app toggle") }, state);
    for (const action of ["sidebar-toggle", "list-next", "wrap"]) resolve(action)?.();
    state.viewHandle = { keys: { wrap: () => said.push("second view") } };
    resolve("wrap")?.();
    assert.equal(resolve("search"), undefined, "a list key the list holds as nothing is the list's, as the table's spread made it");
    assert.equal(resolve("nothing"), undefined, "no action for a key nobody answers");
    assert.deepEqual(said, ["app toggle", "list", "first view", "second view"], "each key goes where the table sent it, and the view's to the view mounted now");
  }
  // Engaged: the shared keymap resolves and the view decides by engagement (mdrev's rule). The
  // keymap is one table for both pages: the offline pages inline it, so a change to it moves the
  // byte gate's pages too (#s509 changed it).
  assert.match(viewSource, /if \(keyboardMode === "engaged"\) \{/, "the view binds its own keys only when engaged");
  assert.match(viewSource, /const engage = event => \{ engaged = inView\(event\.target\); \};/, "engagement is the last press or focus inside the view and outside its guest");
  assert.match(viewSource, /const inView = target => !!target && typeof target\.closest === "function" && element\.contains\(target\) && !inGuest\(target\);/, "inside the view is inside its element and outside its guest (#s560: an Escape the browser hands to the view is the view's too)");
  // #s431 stage 4: the task card and its dim are drawn in the view's element, so they are inside it.
  assert.match(viewSource, /\nelement\.append\(taskScrim, taskPopover\);\n/, "the task card and its dim are the view's");
  assert.doesNotMatch(viewSource, /viewRoot\.layer\(\)\.append\(taskScrim/, "and float over the page no longer");
  assert.match(viewSource, /const binding = resolveKey\(event, "view", event\.target\);\n    const act = binding && keyActions\[binding\.action\];\n    if \(act && act\(\) !== false\) event\.preventDefault\(\);\n  \}, \{ capture: true, signal \}\);/, "a key the view has no action for, or one that answers false, is left to the page; the view listens in the capture phase");
  assert.match(viewSource, /engaged: \(\) => engaged, keysFirst: keyboardMode === "engaged", toast,/, "the pane's image viewer reads the engagement too, and hears its keys first in a host");
  // Mounted alone, the pane shutting itself as it is built changed the width, and the remeasure
  // reached the record store before it existed: the pane's layout waits for the mount's end.
  assert.match(viewSource, /const paneLayoutChanged = \(\{ decided = false \} = \{\}\) => \{\n  if \(!viewMounted \|\| unmounted\) return;\n  if \(!decided\) layout\.decide\(\);/, "the pane remeasures nothing while the view mounts, nor once it is gone");
  // #s431 stage 3: the transcript remeasures once its width settles, a glide of a track in or around
  // the view waited out, and the host's `resized()` goes the same way.
  assert.match(viewSource, /if \(glides\.length\) \{\n    settling \?\?= Promise\.allSettled\(glides\.map\(glide => glide\.finished\)\)/, "a glide is waited out before the remeasure");
  assert.match(viewSource, /resized: \(\) => paneLayoutChanged\(\),/, "the host's resize remeasures as the pane's layout does");
  // The width compared is the engine's own (its mount's, capped by the reading measure), and every
  // decision that moves the view's box or the pane's width is heard; the pane shut as it is built glides nothing.
  assert.match(viewSource, /const laidOutWidth = \(\) => viewport\.mount\.getBoundingClientRect\(\)\.width;/, "the width laid out is the engine's mount's");
  assert.match(readFileSync(new URL("../src/codex-ui/pane-layout.js", import.meta.url), "utf8"), /const key = JSON\.stringify\(\[\[\.\.\.on\]\.sort\(\), Math\.round\(box\.width\), arrangement\.paneWidth\]\);\n    if \(key === said\) return;/, "a decision that moves the view's width or the pane's is heard");
  assert.match(viewSource, /paneToggled: change => \(viewMounted \? layout\.toggled\(change\) : \(change\(\), layout\.decide\(\)\)\),/, "the pane shut as the view is built opens no glide's time, and the view is arranged for it");
  // #s467: a move of the view's box with no resize is heard by a watch on its place, never a clock:
  // the layout module starts no timer, and its watch goes with the view's signal.
  {
    const layoutSource = readFileSync(new URL("../src/codex-ui/pane-layout.js", import.meta.url), "utf8");
    assert.doesNotMatch(layoutSource, /\b(?:setTimeout|setInterval|requestAnimationFrame)\(/, "the layout module starts no timer (#s467)");
    assert.match(layoutSource, /new IntersectionObserver\(heard, \{ \.\.\.options, root: viewRoot\.root\(\) \}\)/, "a move is heard by an IntersectionObserver rooted at the view's page");
    assert.match(layoutSource, /if \(writing === wrote && place === placed\) return;\n    placed = place;\n(?:    \/\/[^\n]*\n)+    if \(!ridden && \(box\.width \|\| box\.height\)\) \{ gaps = \{ top, bottom \}; gapsKnown = true; \}\n    watchMoves\(box, \{ width: viewport, height: viewportHeight \}\);/, "every decision that writes watches the box where it measured it");
    // A decision reads nothing of the page before it writes, the watch included: the window's size is
    // the measure's (#s431 stage 4: a read of the root's size there started the pane's glide in the
    // arrangement the decision was leaving, and the decision cancelled it).
    const decision = /const decideAt = \(\{[\s\S]*?\n    if \(writing === wrote\) \{ writePlace\(\); return; \}/.exec(layoutSource);
    const watch = /const watchMoves = \(box, frame, threshold = 1\) => \{[\s\S]*?\n    const heard = /.exec(layoutSource);
    assert.ok(decision && watch, "the decision and the watch are where the contract reads them");
    for (const part of [decision[0], watch[0]]) assert.doesNotMatch(part, /getBoundingClientRect|client(?:Width|Height)|offset(?:Width|Height|Top|Left)|getComputedStyle|viewportWidth\(/, "a decision reads nothing of the page before it writes");
    // A move alone writes the gaps and returns, before the hold, the arrangement and the read.
    assert.match(layoutSource, /if \(writing === wrote\) \{ writePlace\(\); return; \}\n    wrote = writing;/, "a move alone writes only where the view is");
    assert.match(layoutSource, /signal\?\.addEventListener\("abort", \(\) => \{ observer\.disconnect\(\); moves\?\.disconnect\(\); moves = null; \}, \{ once: true \}\);/, "and the watch stops with the view");
  }
  // …and so does the window's resize (the outline's toggle is held above): the view remeasures for its width one way.
  assert.match(viewSource, /addEventListener\("resize", \(\) => \{ paneLayoutChanged\(\); updateStickyHeaders\(\); \}/, "the window's resize remeasures only a width that changed");
  assert.match(viewSource, /^renderHeader\(\); renderNavigator\(\); paintJump\(\);\n(?:\/\/[^\n]*\n)+paneLaidOutWidth = laidOutWidth\(\);\nviewMounted = true;$/m, "and does from the first render on, measured from the width the mount left");
  // The engaged binding, run: the engagement and the keymap as the view writes them, over a fake
  // document, the view's element, a host's node and a guest. The task card is a node in the view's
  // element like any other since stage 4 (`element.append(taskScrim, taskPopover)`, held above), so
  // the view's node stands for it here.
  const engagement = /^let engaged = keyboardMode === "page";\nconst inView = [^\n]*\nif \(keyboardMode === "engaged"\) \{\n[\s\S]*?\n\}\n/m.exec(viewSource);
  const keymap = /^if \(keyboardMode === "engaged"\) \{\n  document\.addEventListener\("keydown"[\s\S]*?\n\}\n/m.exec(viewSource);
  assert.ok(engagement && keymap, "the view's engagement and its engaged keymap are where the contract reads them");
  const node = (inside, guest = false) => ({ tagName: "DIV", closest: sel => (sel === "[data-guest-keys]" && guest ? {} : null), inside });
  const viewNode = node(true), guestNode = node(true, true), hostNode = node(false);
  const mount = (keyboardMode, actions) => {
    const handlers = {}, capture = {};
    const signal = { lifetime: "the view's" }, bound = [];
    const doc = { addEventListener: (type, fn, phase) => { (handlers[type] ||= []).push(fn); capture[type] = phase?.capture === true; bound.push(phase?.signal === signal); } };
    const run = new Function("document", "element", "inGuest", "resolveKey", "keyActions", "keyboardMode", "signal", `${engagement[0]}${keymap[0]}; return { engaged: () => engaged };`);
    const view = run(doc, { contains: t => t.inside === true, isConnected: true }, inGuest, resolveKey, actions, keyboardMode, signal);
    assert.ok(bound.every(Boolean), "every one of them carries the view's signal, which its unmount aborts (stage 7)");
    const press = (key, target = { tagName: "BODY", closest: () => null }) => { let prevented = false; for (const fn of handlers.keydown || []) fn({ key, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, target, preventDefault() { prevented = true; } }); return prevented; };
    const on = (type, target) => { for (const fn of handlers[type] || []) fn({ target }); };
    return { ...view, handlers, capture, press, on };
  };
  const fired = [];
  const view = mount("engaged", { "turn-next": () => { fired.push("turn-next"); }, "tasks-center": () => { fired.push("tasks-center"); return false; } });
  assert.deepEqual(view.capture, { pointerdown: true, mousedown: true, focusin: true, keydown: true }, "every listener is in the capture phase, ahead of the host's own on the page");
  assert.equal(view.press("]"), false, "nothing pressed yet: not the view's key");
  assert.deepEqual(fired, []);
  view.on("mousedown", viewNode);
  assert.equal(view.press("]"), true, "a press in the view engages it, even with the focus on <body>");
  assert.equal(view.press("\\"), false, "a binding the view has no action for stays the page's");
  assert.equal(view.press("c"), false, "an action that answers false leaves the key to the page");
  assert.deepEqual(fired, ["turn-next", "tasks-center"]);
  view.on("mousedown", guestNode);
  assert.equal(view.press("]"), false, "inside a guest of the view's, the key is the guest's");
  view.on("mousedown", hostNode);
  assert.equal(view.press("]"), false, "a press in the host ends it");
  view.on("focusin", viewNode);
  assert.equal(view.press("]"), true, "focus coming into the view engages it too");
  view.on("pointerdown", hostNode);
  assert.equal(view.engaged(), false, "a pointer going down in the host ends it, even where the host prevents the mousedown after it");
  const page = mount("page", { "turn-next": () => { fired.push("page"); } });
  assert.deepEqual(Object.keys(page.handlers), [], "with the page's keyboard the view listens to nothing");
  assert.equal(page.engaged(), true, "and is always engaged, so the image viewer answers as it did");
  console.log("#s429 optional controls and keys cases passed");
}

// #s429 stage 7: the native app's own frame for an agent's page (#s436). Without `frame` the pane's
// frame is the srcdoc it always was; with it the frame loads the address the native app answers,
// keeping the sandbox and the policy; a refusal or an answer that is not an address is the pane's
// own error. It is the native app's arrangement, and the doc comment says it is offered to no other
// host.
{
  const previewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  const showPage = /^  showPage\(item, text\) \{\n[\s\S]*?\n  \}\n/m.exec(previewSrc);
  assert.ok(showPage, "the pane draws an agent's page in one place");
  assert.match(previewSrc, /if \(html && backend\(\)\.paired\) \{ this\.showPage\(item, text\); return; \}/, "an HTML page goes there, for a paired monitor as before");
  assert.equal((previewSrc.match(/<iframe /g) || []).length, 1, "the pane writes one frame");
  assert.match(showPage[0], /'<iframe class="artifact-html-frame" sandbox="allow-scripts" referrerpolicy="no-referrer"><\/iframe>'/, "sandboxed without its origin and sending no referrer, either way");
  assert.doesNotMatch(previewSrc, /allow-same-origin/, "never with its origin");
  assert.match(showPage[0], /if \(!this\.actions\.frame\) \{ frame\.srcdoc = source; return; \}/, "without the native app's frame, the srcdoc of the page with its policy in front, as before");
  // Run it: the frame's address, a late answer, a refusal, a throw and an empty answer.
  const run = async (frameOption, { late = false } = {}) => {
    const frame = { isConnected: true, src: "", srcdoc: "" };
    const body = { innerHTML: "", querySelector: () => frame };
    const errors = [];
    const Klass = new Function("byId", "sandboxDocument", "refusal", `return class { ${showPage[0]} };`)(() => body, html => `<meta policy>${html}`, (title, message) => Object.assign(new Error(message), { title }));
    const pane = Object.assign(new Klass(), { renderGeneration: 1, actions: { frame: frameOption }, showError: (item, error) => errors.push([error.title, error.message]) });
    pane.showPage({ name: "page.html" }, "<p>hi</p>");
    if (late) pane.renderGeneration++;
    await new Promise(resolve => setTimeout(resolve, 0));
    return { src: frame.src, srcdoc: frame.srcdoc, errors };
  };
  const handed = [];
  assert.deepEqual(await run(undefined), { src: "", srcdoc: "<meta policy><p>hi</p>", errors: [] }, "no frame option: the srcdoc");
  assert.deepEqual(await run(html => { handed.push(html); return "app-frame://page/1"; }), { src: "app-frame://page/1", srcdoc: "", errors: [] }, "the frame loads the address the native app answers");
  assert.deepEqual(handed, ["<meta policy><p>hi</p>"], "and the native app is handed the page with its policy in front");
  assert.deepEqual(await run(async () => "app-frame://page/2"), { src: "app-frame://page/2", srcdoc: "", errors: [] }, "a promise of the address too");
  assert.deepEqual(await run(async () => "app-frame://late", { late: true }), { src: "", srcdoc: "", errors: [] }, "an answer for a page the pane has since left changes nothing");
  assert.deepEqual((await run(() => Promise.reject(new Error("no frame here")))).errors, [["Cannot show this page", "no frame here"]], "a refusal is the pane's own error");
  assert.deepEqual((await run(() => { throw new Error("thrown"); })).errors, [["Cannot show this page", "thrown"]], "and so is a throw");
  for (const empty of ["", null, 42]) assert.deepEqual((await run(() => empty)).errors.map(e => e[0]), ["Cannot show this page"], `and an answer that is not an address (${JSON.stringify(empty)})`);
  {
    // One address per tab while its text is the same; a changed text, or a refusal, asks again.
    const frame = { isConnected: true, src: "", srcdoc: "" }, body = { innerHTML: "", querySelector: () => frame };
    const Klass = new Function("byId", "sandboxDocument", "refusal", `return class { ${showPage[0]} };`)(() => body, html => `<meta policy>${html}`, (title, message) => Object.assign(new Error(message), { title }));
    let asked = 0, refuse = false;
    const pane = Object.assign(new Klass(), { renderGeneration: 1, actions: { frame: () => { asked++; return refuse ? Promise.reject(new Error("no")) : `app-frame://page/${asked}`; } }, showError: () => {} });
    const tab = { name: "page.html" };
    pane.showPage(tab, "<p>one</p>"); await new Promise(resolve => setTimeout(resolve, 0));
    pane.showPage(tab, "<p>one</p>"); await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual([asked, frame.src], [1, "app-frame://page/1"], "the tab drawn again keeps its address");
    pane.showPage(tab, "<p>two</p>"); await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual([asked, frame.src], [2, "app-frame://page/2"], "its text changed: a new one");
    const other = { name: "page.html" };
    refuse = true; pane.showPage(other, "<p>one</p>"); await new Promise(resolve => setTimeout(resolve, 0));
    refuse = false; pane.showPage(other, "<p>one</p>"); await new Promise(resolve => setTimeout(resolve, 0));
    assert.deepEqual([asked, frame.src], [4, "app-frame://page/4"], "another tab asks for its own, and a refusal is asked again");
  }
  const doc = /\/\*\* Draw the session view in `element`[\s\S]*?\*\/\nexport function mountSessionView/.exec(viewSource)[0];
  assert.match(doc, /keeps every address it gave for the life of the page/, "the doc comment says the native app keeps every address, none released");
  assert.match(doc, /^ \*  - `frame\(html\)`: the native app's own arrangement \(#s436\), not offered to other hosts, and the\n \*    kit's guide does not list it\./m, "the doc comment says it is the native app's alone");
  assert.match(viewSource, /if \(options\.frame !== undefined && typeof options\.frame !== "function"\) throw new Error\(/, "a frame that is not a function is refused");
  assert.match(viewSource, /detach: shows\("detach"\), frame: options\.frame, /, "the view hands it to the pane");
  console.log("#s429 native frame cases passed");
}

// #s596 (Hong on #s555: "The phone's Review sheet on an iPad too (native app only)"): `reviewSheet`, the
// native app's, offers the pane's Review and its sheet at every width; a boolean or nothing, handed to
// the pane, whose Review is a phone's alone without it. The browser case presses it at a desktop's width.
{
  const guard = /^if \(options\.reviewSheet !== undefined && typeof options\.reviewSheet !== "boolean"\) throw new Error\(`[^`]*`\);$/m.exec(viewSource);
  assert.ok(guard, "a reviewSheet that is not a boolean is refused at mount");
  const check = new Function("options", guard[0]);
  for (const reviewSheet of ["true", 1, null, {}]) assert.throws(() => check({ reviewSheet }), /review sheet/, `a reviewSheet of ${JSON.stringify(reviewSheet)} is refused`);
  for (const reviewSheet of [undefined, true, false]) assert.doesNotThrow(() => check({ reviewSheet }), "none, or a boolean");
  assert.match(viewSource, /detach: shows\("detach"\), frame: options\.frame, reviewSheet: options\.reviewSheet === true, /, "the view hands it to the pane");
  const previewSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(previewSource, /^      if \(\(this\.actions\.phone\(\) \|\| this\.actions\.reviewSheet\) && !handle\.held && isMarkdownName\(item\.name\)\) \{$/m, "the pane offers Review on a phone, or at every width with it, for a file's Markdown alone");
  // #s733: and only once the server says shared review is set up there.
  assert.match(previewSource, /^        handle\.reviewOffered\(\)\.then\(offered => \{ if \(offered && this\.markdown === handle\) this\.reviewBtn\.hidden = false; \}\);$/m, "the pane draws Review only once the server offers shared review");
  assert.equal((previewSource.match(/this\.actions\.reviewSheet/g) || []).length, 1, "and reads it nowhere else");
  console.log("#s596 review sheet cases passed");
}
// #s730: every control whose tap hands the reader a file says what the tap does, asked of `handOver`:
// an attachment card's own button (whose tap is the download, and which no control beside it
// repeats for a remote reader), the pane head's, and its body's, the head given the size the body
// knows, so a file too large to hold reads Download in both.
{
  const componentsSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  const previewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(componentsSrc, /\$\{escapeText\(capability\.action === "download" \? handOver\(\)\.verb : capability\.label\)\} →<\/button>/, "an attachment card's download button says Share where its tap shares");
  assert.match(previewSrc, /if \(beside === "download"\) this\.labelDownload\(this\.downloadSize\?\.item === item \? this\.downloadSize\.size : undefined\);/, "the head's control keeps the size its body was drawn with, for that tab alone (an id can name another session's record)");
  assert.match(previewSrc, /this\.downloadSize = \{ item, size \};\n    if \(!this\.downloadBtn\.hidden\) this\.labelDownload\(size\);/, "and the body's drawing labels the head with it");
  console.log("#s730 hand-over words cases passed");
}

// #s429 stage 7: the unmount. Every listener the view binds on the page carries its signal, the
// timers, frames and observers its code starts are made through the names it keeps, the modules
// under it stop what they start, and the handle takes it all away and leaves the element as it was.
{
  const body = viewSource.slice(viewSource.indexOf("export function mountSessionView(element, options) {"));
  // Each call that binds on the page, read to its closing parenthesis (past strings and nested
  // brackets), names the view's signal in its options.
  const calls = [];
  for (const m of body.matchAll(/(?:\b(?:document|window|window\.visualViewport\?|viewport2|PHONE|WIDE|phoneSearch)\.|(?<![.\w]))addEventListener\(/g)) {
    let depth = 0, i = m.index + m[0].length, quote = null;
    for (; i < body.length; i++) {
      const c = body[i];
      if (quote) { if (c === "\\") i++; else if (c === quote) quote = null; continue; }
      if (c === '"' || c === "'" || c === "`") { quote = c; continue; }
      if (c === "(" || c === "[" || c === "{") depth++;
      else if (c === ")" || c === "]" || c === "}") { if (depth === 0) break; depth--; }
    }
    calls.push(body.slice(m.index, i + 1));
  }
  assert.ok(calls.length >= 30, `the scan read the view's listeners on the page (${calls.length})`);
  const unsigned = calls.filter(call => !/\bsignal \}\)$/.test(call));
  assert.deepEqual(unsigned, [], "every listener the view binds on the page carries its signal");
  assert.match(body, /^const life = new AbortController\(\), signal = life\.signal;$/m, "the view's lifetime is one signal");
  for (const name of ["setTimeout", "requestAnimationFrame"]) assert.match(body, new RegExp(`^const ${name} = `, "m"), `the view keeps every ${name} it starts`);
  assert.match(body, /^const ResizeObserver = kept\(globalThis\.ResizeObserver\), MutationObserver = kept\(globalThis\.MutationObserver\);$/m, "and every observer");
  assert.doesNotMatch(body, /\bsetInterval\(/, "and starts no interval it would not keep");
  const unmount = /^  unmount\(\) \{\n[\s\S]*?\n  \},\n/m.exec(body);
  assert.ok(unmount, "the handle has an unmount");
  for (const step of ["viewport.remember();", "recordStore.stop();", "viewport.destroy();", "preview.destroy();", "life.abort();", "clearTimeout(id)", "cancelAnimationFrame(id)", "observer.disconnect()", "taskScrim.remove(); taskPopover.remove();", "element.replaceChildren();", "for (const [name, value] of elementBefore) element.setAttribute(name, value);"]) {
    assert.ok(unmount[0].includes(step), `the unmount does ${step}`);
  }
  assert.ok(unmount[0].indexOf("viewport.remember();") < unmount[0].indexOf("unmounted = true;"), "the reader's place is remembered before anything stops");
  assert.match(body, /if \(typeof handler !== "function" \|\| unmounted\) return;/, "and the view tells its host nothing after it");
  const vp = readFileSync(new URL("../../claude-monitor/src/codex-ui/viewport.js", import.meta.url), "utf8");
  assert.match(vp, /  destroy\(\) \{\n    this\.life\.abort\(\);\n    for \(const \[type, listener, options\] of this\.windowListeners\) removeEventListener\(type, listener, options\);/, "the viewport takes away its own listeners and the engine's on the window");
  assert.match(vp, /\} finally \{ if \(own\) globalThis\.addEventListener = add; else delete globalThis\.addEventListener; \}/, "which it watched the engine bind as it was built, and no longer");
  const pv = readFileSync(new URL("../../claude-monitor/src/codex-ui/preview.js", import.meta.url), "utf8");
  assert.match(pv, /  destroy\(\) \{\n    this\.reviewSheet\?\.close\?\.\(\);\n    this\.teardownMarkdown\(\);\n    this\.imageView\?\.destroy\(\);/, "the pane closes its review sheet, mdrev's viewer and its image viewer");
  // #s663: the More menu's press-outside listener is on the page, so the pane stops it as the view unmounts.
  assert.match(pv, /\}, \{ capture: true, signal: this\.listening\.signal \}\);/, "#s663: the More menu's listener on the page takes the pane's own signal");
  assert.match(pv, /this\.imageView\?\.destroy\(\); this\.imageView = null;\n    this\.listening\.abort\(\);/, "#s663: and the pane's destroy stops it");
  // After the unmount the handle does nothing: run the fence over a handle like the view's.
  {
    const fencedFn = /^function fenced\(handle\) \{\n[\s\S]*?\n\}\n/m.exec(body);
    assert.ok(fencedFn, "the handle is fenced in one place");
    assert.match(body, /^return fenced\(\{$/m, "and the view returns it fenced");
    let unmountedFlag = false;
    const calls = [];
    const make = new Function("isUnmounted", `const fenced = (() => { let unmounted; ${fencedFn[0].replace("unmounted ?", "isUnmounted() ?")} return fenced; })(); return fenced;`);
    const fence = make(() => unmountedFlag);
    const handle = fence({ open: id => { calls.push(["open", id]); return "opened"; }, session: () => "s1", keys: { wrap: () => calls.push(["wrap"]), label: "x" }, get controls() { return "the controls"; }, unmount() { unmountedFlag = true; calls.push(["unmount"]); } });
    assert.equal(handle.open("a"), "opened"); assert.equal(handle.controls, "the controls"); handle.keys.wrap();
    handle.unmount(); handle.unmount();
    assert.deepEqual([handle.open("b"), handle.session(), handle.controls, handle.keys.wrap(), handle.keys.label], [undefined, undefined, undefined, undefined, "x"], "once unmounted every member does nothing and answers nothing");
    assert.deepEqual(calls, [["open", "a"], ["wrap"], ["unmount"], ["unmount"]], "the unmount itself stays callable (and is idempotent inside)");
  }
  // Work started before the unmount does nothing after it: the compose box, its dialog card, a
  // download, the server's searches.
  const store = readFileSync(new URL("../../claude-monitor/src/codex-ui/control-store.js", import.meta.url), "utf8");
  for (const fenceAt of [/const result = await runSend\([^\n]*\n      if \(this\.ended\) return;/, /if \(!this\.ended && this\.asked === ask && typeof given === "string"\) then\(given\);/, /consentQuery\(this\.compose\.row\.id\), passcode \|\| ""\)\); \} catch \(_\) \{[^\n]*\n    if \(this\.ended\) return;/, /      if \(!this\.ended\) \{\n        if \(ownsComposer\(\)\) byId\("sendBtn"\)\.disabled = false;/, /  paint\(\) \{\n    if \(this\.ended\) return;/]) {
    assert.match(store, fenceAt, `the compose box is fenced: ${fenceAt}`);
  }
  assert.match(unmount[0], /ordinaryControls\.destroy\(\);\n    attachmentViewer\.destroy\(\);/, "the unmount ends the compose box and the downloads");
  const card = readFileSync(new URL("../../claude-monitor/src/codex-ui/dialog-card.js", import.meta.url), "utf8");
  assert.match(card, /if \(this\.ended \|\| load !== this\.loads \|\| this\.row\?\.id !== row\.id\) return;/, "the dialog card's read is fenced");
  {
    // By the row's id (#s1234): a list of several machines makes a new object for the same row with
    // every answer, and a read out across one still counts; one for a session left behind does not.
    const { DialogCard } = await import("../src/codex-ui/dialog-card.js");
    const realFetch = globalThis.fetch, realDocument = globalThis.document;
    const drawn = async next => {
      let go;
      const gate = new Promise(done => { go = done; }), shown = [];
      globalThis.fetch = async url => { await gate; return new Response(JSON.stringify({ ok: true, open: true, dialog: { fingerprint: String(url).split("target=")[1], choices: [] } })); };
      const card = Object.assign(Object.create(DialogCard.prototype), { key: "", news: "", says: null, row: null, dialog: null, loads: 0, out: 0, unread: 0, show() {}, render(d) { shown.push(d.fingerprint); } });
      const row = { id: "s1", dialog: "question", stateSince: "1", activityTs: 1 };
      card.sync(row); card.sync({ ...row, ...next });
      go();
      await new Promise(done => setTimeout(done, 20));
      return shown;
    };
    try {
      globalThis.document = { createElement: () => ({}) };
      assert.deepEqual(await drawn({}), ["s1"], "a new object for the same row keeps the read that is out");
      assert.deepEqual(await drawn({ id: "s2" }), ["s2"], "another session's row takes its own read alone");

      // The whole card over a stand-in for the page: `poll(reply, row)` is one poll whose read, if
      // it makes one, answers `reply`; `held` keeps its answer until `go()`.
      class Node0 {
        constructor() { this.children = []; this.dataset = {}; this.own = ""; this.classList = { add() {}, remove() {} }; }
        set textContent(t) { this.own = t; }
        get textContent() { return [this.own, ...this.children.map(c => c.textContent)].filter(Boolean).join(" "); }
        get firstChild() { return this.children[0]; }
        setAttribute() {}
        append(...c) { this.children.push(...c); }
        replaceChildren(...c) { this.children = c; }
        dispatchEvent() {}
        querySelectorAll() { return []; }
      }
      globalThis.document = { createElement: () => new Node0() };
      const settle = () => new Promise(done => setTimeout(done, 5));
      const world = () => {
        const w = { reads: 0, go: null, card: new DialogCard({ toast() {}, refreshIndex() {}, askGrant() {}, writeHere() {} }) };
        const row = { id: "s1", dialog: "question", stateSince: "1", stateDetail: "", activityTs: 1 };
        w.poll = async (reply, change = {}, held = false) => {
          globalThis.fetch = async () => { w.reads++; if (held) await new Promise(done => { w.go = done; }); return new Response(JSON.stringify(reply)); };
          w.card.sync(Object.assign(row, change));
          await settle();
          return w.card.box.hidden ? "hidden" : w.card.box.textContent;
        };
        return w;
      };
      const asks = n => ({ ok: true, open: true, dialog: { kind: "question", fingerprint: `q${n}`, text: `Question ${n}?`, choices: [] } });
      const unread = { ok: true, open: true, dialog: null }, failed = { ok: false, code: "held", error: "the pane could not be read" };
      const CANNOT = "Claude is waiting on something the monitor cannot read here: answer it in the session.", READING = "Reading the session's dialog…";
      {
        const w = world();
        await w.poll(asks(1));
        const drawnOnce = w.card.box.firstChild;
        assert.equal(await w.poll(unread, { activityTs: 2 }), "Claude asks Question 1?", "a read that could not make the pane out leaves the question");
        assert.equal(await w.poll(asks(1)), "Claude asks Question 1?", "and the next poll reads once more, nothing written since");
        assert.ok(w.reads === 3 && w.card.box.firstChild === drawnOnce, "to find it as it was: the same card, a person's ticks in it");
        assert.equal(await w.poll(asks(1)), "Claude asks Question 1?");
        assert.equal(w.reads, 3, "a read that got it is the last until there is news");
        await w.poll(unread, { activityTs: 3 });
        assert.equal(await w.poll(unread), CANNOT, "the second in a row says so");
        assert.equal(await w.poll(unread), CANNOT);
        assert.equal(await w.poll(asks(2)), "Claude asks Question 2?", "and the question is shown once it can be read, nothing written since");
        assert.equal(await w.poll(unread, { activityTs: 4 }), "Claude asks Question 2?", "two in a row are counted afresh after it");
      }
      {
        const w = world();
        assert.equal(await w.poll(failed), "the pane could not be read", "a first read that failed says why");
        assert.equal(await w.poll(asks(1)), "Claude asks Question 1?", "and is made again at the next poll");
      }
      {
        // A session that writes before every poll, its reads slower than the polls.
        const w = world();
        assert.equal(await w.poll(asks(1), {}, true), READING);
        for (let at = 2; at < 6; at++) await w.poll(asks(2), { activityTs: at });
        assert.equal(w.reads, 1, "one read at a time");
        w.go(); await settle();
        assert.equal(w.card.box.textContent, "Claude asks Question 1?", "which lands, however often the session wrote meanwhile");
        assert.equal(await w.poll(asks(2)), "Claude asks Question 2?", "and the news that came with it out is read for next");
        // A read that never comes back is given up.
        const realNow = Date.now;
        try {
          await w.poll(asks(3), { activityTs: 7 }, true);
          Date.now = () => realNow() + 60000;
          assert.equal(await w.poll(asks(4), { activityTs: 8 }), "Claude asks Question 4?", "a read that hangs is not waited for");
        } finally { Date.now = realNow; }
        // Nor in a session that writes nothing meanwhile, as most that wait on a question.
        const quiet = world();
        try {
          assert.equal(await quiet.poll(asks(1), {}, true), READING);
          assert.equal(await quiet.poll(asks(1)), READING);
          assert.equal(quiet.reads, 1, "waited for while it may still come");
          Date.now = () => realNow() + 60000;
          assert.equal(await quiet.poll(asks(1)), "Claude asks Question 1?", "then given up with no news");
        } finally { Date.now = realNow; }
      }
      {
        // A read that is out as the box closes opens nothing.
        const w = world();
        await w.poll(asks(1), {}, true);
        w.card.sync(null); w.go(); await settle();
        assert.ok(w.card.box.hidden && !w.card.box.firstChild, "a read back after the box has closed draws nothing");
      }
      {
        // A new wait whose first read hangs and whose next fails says so, whatever the wait before it showed.
        const w = world(), realNow = Date.now;
        await w.poll(asks(1));
        try {
          assert.equal(await w.poll(asks(1), { stateSince: "2" }, true), READING);
          Date.now = () => realNow() + 60000;
          assert.equal(await w.poll(failed, { activityTs: 2 }), "the pane could not be read", "never the wait being read for ever");
        } finally { Date.now = realNow; }
      }
      {
        // An answer refused for want of the grant: once it is there, the same dialog is shown again.
        const w = world();
        await w.poll(asks(1));
        await (globalThis.fetch = async () => new Response(JSON.stringify({ ok: false, code: "no-consent" })), w.card.answer({ choice: 1 }));
        assert.match(w.card.box.textContent, /allow this monitor to type/);
        assert.equal(await w.poll(asks(1), { activityTs: 2 }), "Claude asks Question 1?", "the grant given elsewhere, the dialog is back");
      }
    } finally {
      globalThis.fetch = realFetch;
      if (realDocument === undefined) delete globalThis.document; else globalThis.document = realDocument;
    }
  }
  assert.match(card, /setTimeout\(\(\) => \{ if \(this\.ended\) return;/, "and its read again after an answer");
  assert.match(body, /const current = \(\) => !unmounted && \(q\.lc \? remoteSearch : remoteFilter\) === mine;/, "a server search's answer settles in no unmounted view");
  assert.match(body, /if \(unmounted \|\| taskFind !== mine \|\| recordState\.session !== session\) return;/, "nor does a task's");
  // The host's element and styles: an element holding anything but white space is refused, and the
  // host's value is put back only where the view's own is still there.
  const holds = /^if \(\[\.\.\.element\.childNodes\]\.some\((node => [^\n]*?)\)\) throw new Error\(/m.exec(body);
  assert.ok(holds, "a host's element is checked node by node");
  const refused = new Function(`return ${holds[1]};`)();
  const text = data => ({ nodeType: 3, data }), elementNode = { nodeType: 1 }, comment = { nodeType: 8, data: "x" };
  assert.deepEqual([[], [text("\n  ")], [text("Loading…")], [elementNode], [text(" "), comment]].map(nodes => nodes.some(refused)), [false, false, true, true, true], "white space alone is empty; text, an element or a comment is the host's, refused");
  {
    const write = /^function writeStyle\(node, name, value\) \{\n[\s\S]*?\n\}\n/m.exec(body);
    const under = /^function hostValue\(node, name\) \{\n[\s\S]*?\n\}\n/m.exec(body);
    const unwrite = /^function unwriteStyle\(node, name\) \{\n[\s\S]*?\n\}\n/m.exec(body);
    const restore = /^      for \(const \[name, atMount, priorityAtMount\] of values\) \{\n[\s\S]*?\n      \}\n/m.exec(unmount[0]);
    assert.ok(write && under && unwrite && restore, "the view writes the host's styles through one function, takes its own back through another, and the unmount reads what it wrote");
    const style = () => { const props = new Map(); return { setProperty: (n, v) => props.set(n, v), removeProperty: n => props.delete(n), getPropertyValue: n => props.get(n) ?? "", getPropertyPriority: () => "", props }; };
    const run = new Function("hostStyles", `const viewWrote = new Map(), hostUnder = new Map(); ${write[0]}; ${under[0]}; ${unwrite[0]}; return { writeStyle, hostValue, unwriteStyle, unmount: () => { for (const { node, values } of hostStyles) {\n${restore[0]}} } };`);
    const root = { style: style() }, box = { style: style() };
    root.style.setProperty("--preview", "510px"); box.style.setProperty("transform", "translateX(1px)");
    const hosts = [{ node: root, values: [["--preview", "510px", ""], ["--phone-top", "", ""], ["--phone-kb", "", ""]] }, { node: box, values: [["transform", "translateX(1px)", ""]] }];
    const view = run(hosts);
    view.writeStyle(root, "--preview", "420px"); view.writeStyle(root, "--phone-top", "48px"); view.writeStyle(root, "--phone-kb", "10px");
    root.style.setProperty("--phone-kb", "99px");  // the host wrote it since
    box.style.setProperty("transform", "translateX(2px)");  // the host moved its own box; the view never wrote it
    view.unmount();
    assert.deepEqual(Object.fromEntries(root.style.props), { "--preview": "510px", "--phone-kb": "99px" }, "the host's value back where the view's is still there, the view's own removed, a value the host wrote since left alone");
    assert.deepEqual(Object.fromEntries(box.style.props), { transform: "translateX(2px)" }, "and a property the view never wrote is the host's, untouched");
    // #s511: the ride writes over the host's transform and takes only its own away, giving the host's back.
    const pane = { style: style() };
    pane.style.setProperty("transform", "translateX(5px)");
    const ride = run([{ node: pane, values: [["transform", "translateX(5px)", ""]] }]);
    ride.unwriteStyle(pane, "transform");
    assert.equal(pane.style.getPropertyValue("transform"), "translateX(5px)", "taking back a value the view never wrote leaves the host's");
    const over = shift => ride.writeStyle(pane, "transform", `translateY(${shift}px) ${ride.hostValue(pane, "transform").value}`);
    over(10); over(12);
    assert.equal(pane.style.getPropertyValue("transform"), "translateY(12px) translateX(5px)", "the ride writes over the host's value and keeps it under its own");
    ride.unwriteStyle(pane, "transform");
    assert.equal(pane.style.getPropertyValue("transform"), "translateX(5px)", "and gives it back as it ends");
    over(10); pane.style.setProperty("transform", "translateX(6px)"); over(10);
    assert.equal(pane.style.getPropertyValue("transform"), "translateY(10px) translateX(6px)", "a value the host writes during the ride is kept under it");
    ride.unmount();
    assert.equal(pane.style.getPropertyValue("transform"), "translateX(6px)", "and an unmount in the ride gives back the host's value as it last wrote it, not the mount's");
    over(10); pane.style.setProperty("transform", "translateX(7px)"); ride.unwriteStyle(pane, "transform");
    assert.equal(pane.style.getPropertyValue("transform"), "translateX(7px)", "a value the host wrote over the ride's is the host's, never taken away");
  }
  assert.match(/^  destroy\(\) \{\n[\s\S]*?\n  \}\n/m.exec(vp)[0], /if \(window\.__viewportViolations === this\.violations\) delete window\.__viewportViolations;/, "the engine's globals go as the viewport is destroyed (and only then), if still this engine's");
  assert.doesNotMatch(vp.slice(0, vp.indexOf("  destroy() {")), /delete window\.__viewport/, "the engine's globals are never taken away while the viewport is built");
  // The app remembers the view's choices whenever it remembers its own, as its one persist did.
  assert.match(appSource, /^function persist\(\) \{ persistIndex\(\); viewHandle\?\.persist\(\); \}$/m, "the app's persist asks the view to remember its own");
  console.log("#s429 unmount cases passed");
}

// #s541 (design/monitor-hub.md D6, Hong's choice on #s539): the merged source, one server answered in
// the page over several machines' session lists, each through its own handle. Run over fake handles:
// the rows of each machine named and keyed by it, the same path on two machines two projects and its
// desktop agent two groups, a hide sent to its own machine with the machine taken off, a machine that
// does not answer in time answered with its last rows, stale from when it last answered, and no other
// app's arrangement over several machines.
{
  const { mergedBackend, splitMachineId } = await import("../../claude-monitor/src/codex-ui/merged-source.js");
  const { ARRANGE_SOURCES, groupAcrossMachines } = await import("../../claude-monitor/src/codex-ui/session-list.js");
  const { groupSessions } = await import("../../claude-replay-html/src/html/shared/session-visibility.js");
  const reply = body => new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });
  const index = sid => ({
    groups: [
      { kind: "project", label: "x", secondary: "~/code/x", ignoreKey: "p:~/code/x", hidden: false, rows: [
        { id: sid, agent: "claude", name: `${sid} title`, family: sid, ignoreKey: `s:${sid}` },
        { id: `${sid}-w`, agent: "claude", name: "worker", family: `${sid}-w`, startedBy: sid, ignoreKey: `s:${sid}-w` },
        { id: `${sid}-side`, agent: "claude", name: "side", family: `${sid}-side`, sideOf: sid, ignoreKey: `s:${sid}-side` },
      ] },
      { kind: "agent", label: "Claude", secondary: "desktop agent · no workspace", ignoreKey: "a:Claude", hidden: false, rows: [
        { id: `${sid}-desk`, agent: "claude", name: "desktop", family: `${sid}-desk`, ignoreKey: `s:${sid}-desk` },
      ] },
    ],
    ignoredCount: 1,
  });
  const machine = (name, answer) => {
    const asked = [];
    return { asked, handle: { base: `/m/${name}`, paired: true, fetch: async (path, init) => { asked.push(path); return answer(path, init); } } };
  };
  let clock = 1_000_000;
  const now = () => clock;
  let bHangs = false, release = null;
  const a = machine("a", path => path === "/api/sessions" ? reply(index("sa")) : reply({ ok: true, ignored: 2 }));
  const b = machine("b", path => {
    if (path !== "/api/sessions") return reply({ ok: true, ignored: 3 });
    if (bHangs) return new Promise(resolve => { release = () => resolve(reply(index("sb"))); });
    return reply(index("sb"));
  });
  const merged = mergedBackend([{ machine: "a", label: "Mac mini", handle: a.handle }, { machine: "b", handle: b.handle }], { timeout: 400, now });
  const read = async () => (await merged.fetch("/api/sessions", { cache: "no-store" })).json();

  const first = await read();
  assert.deepEqual(first.machines, [
    { machine: "a", label: "Mac mini", state: "live", since: new Date(clock).toISOString(), error: null },
    { machine: "b", label: "b", state: "live", since: new Date(clock).toISOString(), error: null },
  ], "each machine answered, named by its label (the key where it has none)");
  assert.equal(first.ignoredCount, 2, "the machines' hidden counts summed");
  const rows = first.groups.flatMap(group => group.rows);
  const sa = rows.find(row => row.id === "a/sa");
  assert.deepEqual([sa.machine, sa.family, sa.ignoreKey], ["a", "a/sa", "a/s:sa"], "a row names its machine, and its id, family and key are its machine's");
  assert.equal(rows.find(row => row.id === "a/sa-w").startedBy, "a/sa", "a worker's starter is on its own machine");
  assert.equal(rows.find(row => row.id === "b/sb-side").sideOf, "b/sb", "and a side session's");
  assert.deepEqual(first.groups.map(group => [group.machine, group.ignoreKey]), [["a", "a/p:~/code/x"], ["a", "a/a:Claude"], ["b", "b/p:~/code/x"], ["b", "b/a:Claude"]], "every group names its machine and its key is its machine's");
  assert.equal(rows.length, 8, "nothing dropped");

  // #s1414: what was hidden on a machine and has no row there comes with its machine and key, so its
  // Restore goes back there; none, and the reply has no such field.
  assert.ok(!("hiddenUnlisted" in first), "no machine named any");
  const gone = { ignoreKey: "p:/w/old", kind: "project", label: "old", secondary: "/w/old" };
  const withGone = machine("b", path => path === "/api/sessions" ? reply({ ...index("sb"), hiddenUnlisted: [gone, null, { kind: "project" }] }) : reply({ ok: true, ignored: 0 }));
  const both = mergedBackend([{ machine: "a", handle: a.handle }, { machine: "b", handle: withGone.handle }], { timeout: 400, now });
  assert.deepEqual((await (await both.fetch("/api/sessions")).json()).hiddenUnlisted, [{ ...gone, machine: "b", ignoreKey: "b/p:/w/old" }]);
  await both.fetch(`/api/ignore?remove=${encodeURIComponent("b/p:/w/old")}`);
  assert.equal(withGone.asked.at(-1), "/api/ignore?remove=p%3A%2Fw%2Fold", "sent to b, as b keys it");

  // One monitor's groups are grouped as they always were; a merged source's, by machine.
  assert.deepEqual(groupAcrossMachines(index("sa").groups), groupSessions(index("sa").groups), "no machine: the one grouping");
  const tree = groupAcrossMachines(first.groups);
  assert.deepEqual(tree.map(agent => agent.id), ["claude"], "one agent across the machines");
  assert.deepEqual(tree[0].projects.map(project => [project.id, project.machine, project.sessions.length]), [["a/p:~/code/x", "a", 3], ["a/claude:desktop", "a", 1], ["b/p:~/code/x", "b", 3], ["b/claude:desktop", "b", 1]], "the same path on two machines is two projects, and so is each machine's desktop agent");

  // A hide goes to the row's machine, with the machine taken off its key.
  const hid = await (await merged.fetch(`/api/ignore?add=${encodeURIComponent("b/s:sb")}`, { cache: "no-store" })).json();
  assert.deepEqual(hid, { ok: true, ignored: 3 }, "the machine's own answer");
  assert.equal(b.asked.at(-1), "/api/ignore?add=s%3Asb", "sent to b, as b keys it");
  assert.ok(!a.asked.some(path => path.startsWith("/api/ignore")), "and never to a");
  for (const [query, why] of [[`remove=${encodeURIComponent("c/s:x")}`, "a machine it does not know"], ["add=s%3Asb", "a key that names none"]]) {
    const refused = await merged.fetch(`/api/ignore?${query}`);
    assert.deepEqual([refused.status, (await refused.json()).ok], [404, false], `${why}: refused, so the list says the hide failed`);
  }

  // No other app's arrangement over several machines (D7: they come with the arrangement by machine).
  const layouts = await (await merged.fetch("/api/layout")).json();
  assert.deepEqual(layouts.sources.map(entry => [entry.source, entry.available]), ARRANGE_SOURCES.map(source => [source, false]), "every app the list can follow, each one that cannot be read, so it is offered disabled with the reason");
  assert.match(layouts.sources[0].reason, /several machines/);
  assert.equal((await merged.fetch("/api/layout?source=herdr")).status, 404, "a source is one it does not know");
  assert.equal((await merged.fetch("/records?session=a%2Fsa")).status, 404, "and it answers the list's routes alone");
  assert.throws(() => merged.url("/file?path=x"), /routes alone/, "it builds no URL");

  // b stops answering: its last rows stay, stale since it last answered; a goes on.
  const answeredAt = clock;
  clock += 60_000; bHangs = true;
  const started = Date.now();
  const late = await read();
  assert.ok(Date.now() - started < 2000, "an ask waits for a slow machine no longer than the timeout");
  assert.deepEqual(late.machines.map(entry => [entry.machine, entry.state, entry.since]), [["a", "live", new Date(clock).toISOString()], ["b", "stale", new Date(answeredAt).toISOString()]], "b stale since it last answered");
  assert.match(late.machines[1].error, /no answer in/, "saying why");
  assert.ok(late.groups.flatMap(group => group.rows).some(row => row.id === "b/sb"), "b's last rows kept");
  const asks = b.asked.filter(path => path === "/api/sessions").length;
  const again = Date.now();
  await read();
  assert.equal(b.asked.filter(path => path === "/api/sessions").length, asks, "a machine still answering is not asked again");
  assert.ok(Date.now() - again < 300, `nor waited for again: the machines on time answer at once, well inside the 400 ms timeout (${Date.now() - again} ms)`);
  release(); bHangs = false;
  await new Promise(resolve => setTimeout(resolve, 0));
  assert.deepEqual((await read()).machines.map(entry => entry.state), ["live", "live"], "its late answer is kept, and it is live again");

  // An ask still out after eight times the timeout is given up, and the machine asked afresh.
  let hangs = 0;
  const quiet = mergedBackend([{ machine: "q", handle: { fetch: (_path, init) => { hangs += 1; return new Promise((_resolve, reject) => init.signal.addEventListener("abort", () => reject(Object.assign(new Error("The operation was aborted."), { name: "AbortError" })))); } } }], { timeout: 20, now });
  const quietRead = async () => (await quiet.fetch("/api/sessions")).json();
  assert.deepEqual((await quietRead()).machines.map(entry => [entry.state, entry.error]), [["failed", "no answer in 20 ms"]], "overdue");
  await new Promise(resolve => setTimeout(resolve, 260));
  assert.deepEqual([quiet.machines()[0].error, hangs], ["no answer in 160 ms", 1], "given up after 160 ms, saying so");
  assert.deepEqual([(await quietRead()).machines[0].error, hangs], ["no answer in 20 ms", 2], "then asked afresh, its state the new ask's");
  assert.equal(mergedBackend([{ machine: "a", handle: a.handle }], { timeout: 1500 }).machines()[0].error, null);

  // A machine that never answered: a head saying why, and no rows.
  const never = mergedBackend([{ machine: "c", handle: { fetch: async () => { throw new Error("connection refused"); } } }], { timeout: 40, now });
  const lone = await (await never.fetch("/api/sessions")).json();
  assert.deepEqual([lone.groups, lone.machines[0].state, lone.machines[0].error, lone.machines[0].since], [[], "failed", "connection refused", null]);

  // Where a merged row is, and the view's options for a view on its machine, in that machine's ids.
  const where = merged.locate("b/sb");
  assert.deepEqual([where.machine, where.label, where.id, where.row.id, where.row.machine, where.handle === b.handle], ["b", "b", "sb", "sb", undefined, true], "its machine's own id, row and handle");
  assert.equal(merged.locate("sb"), null, "an id with no machine is none of them");
  const listed = new Map(late.groups.flatMap(group => group.rows).map(row => [row.id, row]));
  const list = { selected: () => "b/sb", workers: id => [...listed.values()].filter(row => row.startedBy === id) };
  const onB = merged.forView(list, "b");
  assert.deepEqual([onB.selectedId(), onB.sessionRow("sb")?.id, onB.sessionWorkers("sb").map(row => row.id), onB.listId("sb")], ["sb", "sb", ["sb-w"], "b/sb"]);
  assert.deepEqual([onB.sessionRow("sb")._group.label, onB.sessionRow("sb")._group.secondary, onB.sessionRow("sb") === onB.sessionRow("sb")], ["x", "~/code/x", true], "a row the view reads carries its group (its head names the project, Info the directory), the same object until the machine answers again");
  assert.equal(merged.forView(list, "a").selectedId(), "", "a session of another machine is not this view's");
  assert.throws(() => merged.forView(list, "z"), /no machine named z/);

  assert.deepEqual(splitMachineId("mac-mini/p:~/code/x"), { machine: "mac-mini", id: "p:~/code/x" }, "split at the first /");
  assert.equal(splitMachineId("s:abc"), null);
  assert.equal(splitMachineId("/abc"), null);
  for (const [machines, why] of [[[], /machines it merges/], [[{ machine: "a/b", handle: a.handle }], /no "\/"/], [[{ machine: "a", handle: a.handle }, { machine: "a", handle: b.handle }], /two machines named a/], [[{ machine: "a" }], /backend handle/]]) {
    assert.throws(() => mergedBackend(machines), why);
  }
  // The list keeps each machine's state, and draws it: the label, the greyed rows, the heads.
  const storeSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-index-store.js", import.meta.url), "utf8");
  assert.match(storeSource, /indexState\.machines = Array\.isArray\(data\.machines\) \? data\.machines : \[\];/, "the index keeps how each machine answered");
  assert.match(storeSource, /grouped\(\) \{ return this\.group \? this\.group\(indexState\.groups, groupAcrossMachines\) : groupAcrossMachines\(indexState\.groups\); \}/, "and groups by machine");
  const listViewSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-list-view.js", import.meta.url), "utf8");
  assert.match(listViewSource, /const treeHtml = machineHeadsHtml\(grouped\) \+ \(html \|\|/, "the heads lead the list");
  const mergedSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/merged-source.js", import.meta.url), "utf8");
  const sources = mergedSource.match(/const SOURCES = Object\.freeze\((\[[^\]]*\])\);/);
  assert.deepEqual(sources && JSON.parse(sources[1]), ARRANGE_SOURCES, "the merged source answers every app the list can follow");
  // A machine's state is drawn under a prefixed name: a host may style .stale or .failed for itself.
  assert.match(listViewSource, /const HEAD_STATE = Object\.freeze\(\{ stale: " tree-machine-head-stale", failed: " tree-machine-head-failed" \}\);/, "the heads' states, prefixed");
  assert.match(listViewSource, /machineStale\(key\) \? " tree-machine-stale" : ""/, "and the label's");
  const listRules = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.doesNotMatch(listRules, /\.tree-machine(?:-head)?\.(?:stale|failed|live|waiting)(?![\w-])/, "and no rule styles a bare state name on them");
  console.log("#s541 merged source cases passed");

  // #s561 (Hong, on the iOS app: "a check box to group agents by machine"; "show the host the agent
  // is running on (limit to the first dot component maybe)"): the list machine first, and a
  // machine's short name.
  const { machineSections, machineShortLabel } = await import("../../claude-monitor/src/codex-ui/session-list.js");
  for (const [label, shown] of [["aries-black.tail1234.ts.net", "aries-black"], ["Studio Mac", "Studio Mac"], ["mac-mini", "mac-mini"], ["100.64.0.7", "100.64.0.7"], ["fd7a:115c::1", "fd7a:115c::1"], [".hidden", ".hidden"], [undefined, ""], ["Hong's Mac v1.2", "Hong's Mac v1.2"], ["Mac (studio.local)", "Mac (studio.local)"], ["studio.local.", "studio"], ["10.0.0.1.", "10.0.0.1."]]) {
    assert.equal(machineShortLabel(label), shown, `${label} shows as ${shown}`);
  }
  // Two machines that would read the same once cut keep their whole labels; one apart keeps its cut.
  for (const [label, labels, shown] of [
    ["mac.tail1.ts.net", ["mac.tail1.ts.net", "mac.tail2.ts.net"], "mac.tail1.ts.net"],
    ["studio.home", ["studio.home", "laptop.home"], "studio"],
    ["mac.ts.net", ["mac", "mac.ts.net"], "mac.ts.net"],
    ["mac.ts.net", ["mac.ts.net", "mac.ts.net"], "mac"],
    ["Mac.tail1.ts.net", ["Mac.tail1.ts.net", "mac.tail2.ts.net"], "Mac.tail1.ts.net"],
  ]) assert.equal(machineShortLabel(label, labels), shown, `${label} beside ${labels.join(", ")} shows as ${shown}`);
  const sections = machineSections(tree, [...late.machines].reverse());
  assert.deepEqual(sections.map(section => [section.machine.machine, section.machine.state]), [["b", "stale"], ["a", "live"]], "a section per machine, in the order the machines are listed, each saying how it answers");
  assert.deepEqual(sections.map(section => section.agents.map(agent => [agent.id, agent.projects.map(project => project.id)])), [
    [["claude", ["b/p:~/code/x", "b/claude:desktop"]]],
    [["claude", ["a/p:~/code/x", "a/claude:desktop"]]],
  ], "each holding its own machine's agents and projects alone");
  assert.deepEqual(machineSections(tree, [{ machine: "c", label: "c", state: "failed", since: null, error: "connection refused" }, ...late.machines]).map(section => [section.machine.machine, section.agents.length]), [["c", 0], ["a", 1], ["b", 1]], "a machine with no rows keeps its section");
  assert.deepEqual(machineSections(tree, [late.machines[0]]).map(section => section.machine.machine), ["a", "b"], "a machine the rows name and the list does not comes after it");
  assert.equal(tree[0].projects.length, 4, "the tree it was handed is left as it was");
  // The view: the box between the states and Include hidden, shown for more than one machine, the
  // choice remembered; under a machine's head no project or row repeats its machine.
  assert.match(listViewSource, /if \(shows\("filter"\)\) sheetParts\[0\] \+= `\n<div data-machine-part>/, "the box comes right after the states, before Include hidden, hidden by the code alone");
  assert.match(listViewSource, /if \(machinePart\.hidden !== machineCount\(\) < 2\) machinePart\.hidden = machineCount\(\) < 2;/, "and is offered only over more than one machine");
  assert.match(listViewSource, /filterSheet\.innerHTML = [^\n]*sheetParts\.join\([^\n]*\);\n(?:\/\/[^\n]*\n)*paintMachinePart\(\);/, "hidden from the mount on, before the first answer draws the list");
  assert.match(listViewSource, /function toggleFilterSheet\(open\) \{\n(?:  [^\n]*\n){0,3}  if \(open\) paintMachinePart\(\);/, "and painted again as the sheet opens");
  assert.match(listViewSource, /collapseBtn\.onclick = \(\) => \{\n  if \(includeHidden\(\) && indexState\.hiddenUnlisted\.length\) indexState\.collapsed\.add\(UNLISTED\);\n  if \(drawnGroupedFlat\) \{ for \(const entry of indexState\.machines\) indexState\.collapsed\.add\(`m:\$\{entry\.machine\}`\); persist\(\); renderTree\(\); return; \}/, "in the list by activity grouped by machine, Collapse all folds the machines' heads and, where one is drawn, that of the hides with no row (#s1414), alone");
  assert.match(listViewSource, /const groupedByMachine = \(\) => shows\("filter"\) && indexState\.byMachine && machineCount\(\) > 1;/);
  assert.match(listViewSource, /const entry = drawingMachine \? null : machineState\(key\);/, "under its head, a machine is not named again");
  assert.match(listViewSource, /const was = drawingMachine;[\s\S]*?finally \{ drawingMachine = was; \}/, "and a draw inside a draw gives the mark back as it found it");
  assert.match(listViewSource, /const grouped = !arranged && groupedByMachine\(\);[\s\S]*?machineHeadsHtml\(grouped\)/, "the heads over the list give way only when the grouped list is drawn");
  const stateSource = readFileSync(new URL("../../claude-monitor/src/codex-ui/state.js", import.meta.url), "utf8");
  assert.match(stateSource, /byMachine: localStorage\.getItem\("am-prod-by-machine"\) === "1",/, "remembered");
  assert.match(stateSource, /localStorage\.setItem\("am-prod-by-machine", indexState\.byMachine \? "1" : "0"\);/);
  assert.match(listViewSource, /const GROUP_STATE = Object\.freeze\(\{ stale: " tree-machine-group-stale", failed: " tree-machine-group-failed", waiting: " tree-machine-group-waiting" \}\);/, "a machine's head says its state under a prefixed name too");
  assert.doesNotMatch(listRules, /\.tree-machine-group\.(?:stale|failed|live|waiting)(?![\w-])/, "and no rule styles a bare state name on it");
  console.log("#s561 group by machine cases passed");

  // #s738 (Hong on the iOS app: "selected group by agents and projects, but we did not combine agents
  // working on the same project"): not grouped by machine, one head per folder across machines, its
  // rows each machine's, in the server's row order; desktop sessions and other folders stay apart.
  {
    const { oneHeadPerProject } = await import("../../claude-monitor/src/codex-ui/session-list.js");
    const { families, visibleTree } = await import("../../claude-replay-html/src/html/shared/session-visibility.js");
    const at = clock / 1000;
    const one = oneHeadPerProject(tree, at);
    assert.deepEqual(one[0].projects.map(project => [project.id, project.machine, project.machines || null, project.sessions.length, project.hidden]), [
      ["*/project:~/code/x", "", ["a", "b"], 6, false],
      ["a/claude:desktop", "a", null, 1, false],
      ["b/claude:desktop", "b", null, 1, false],
    ], "~/code/x on two machines is one project where the first part sat; each desktop agent stays its machine's");
    const folded = one[0].projects[0];
    assert.deepEqual(folded.sessions.map(row => row.id), ["a/sa", "b/sb", "a/sa-w", "a/sa-side", "b/sb-w", "b/sb-side"], "its rows merged in the server's order (none active: by name, then id), each machine's own order kept");
    assert.deepEqual(folded.parts.map(part => part.ignoreKey), ["a/p:~/code/x", "b/p:~/code/x"], "it keeps each part, whose key a hide is sent under");
    assert.equal(folded.ignoreKey, "", "and has no one key of its own");
    assert.equal(families(folded.sessions).length, 6, "no family spans machines");
    assert.equal(tree[0].projects.length, 4, "the tree it was handed is left as it was");
    const shownTree = visibleTree(tree);
    assert.deepEqual(oneHeadPerProject(shownTree, at)[0].projects[0].rows.map(row => row.id), ["a/sa", "b/sb", "a/sa-w", "a/sa-side", "b/sb-w", "b/sb-side"], "the drawn tree's rows fold the same way");
    const withHidden = hide => tree.map(agent => ({ ...agent, projects: agent.projects.map(project => (project.kind === "project" && hide.includes(project.machine) ? { ...project, hidden: true } : project)) }));
    assert.equal(oneHeadPerProject(withHidden(["b"]), at)[0].projects[0].hidden, false, "hidden only where every part is");
    assert.equal(oneHeadPerProject(withHidden(["a", "b"]), at)[0].projects[0].hidden, true);
    const apart = tree.map(agent => ({ ...agent, projects: agent.projects.map(project => (project.machine === "b" && project.kind === "project" ? { ...project, path: "~/code/y" } : project)) }));
    assert.deepEqual(oneHeadPerProject(apart, at)[0].projects.map(project => [project.id, project.machine, project.ignoreKey, !!project.parts]), [
      ["*/project:~/code/x", "a", "a/p:~/code/x", false],
      ["a/claude:desktop", "a", "a/a:Claude", false],
      ["*/project:~/code/y", "b", "b/p:~/code/x", false],
      ["b/claude:desktop", "b", "b/a:Claude", false],
    ], "another folder stays apart, each folder on one machine under the folder's id, its machine and key its own");
    const { machineFamilies } = await import("../../claude-monitor/src/codex-ui/session-list.js");
    const drafts = folded.sessions.map(row => ({ ...row, agent: "qoderwork", name: "Draft" }));
    assert.equal(families(drafts).length, 1, "the shared rule groups a QoderWork title across machines");
    assert.deepEqual(machineFamilies(drafts).map(fam => [fam.key, fam.members.map(row => row.id)]), [
      ["t:a/Draft", ["a/sa", "a/sa-w", "a/sa-side"]],
      ["t:b/Draft", ["b/sb", "b/sb-w", "b/sb-side"]],
    ], "under a folder's head, one machine's chats alone, keyed by their machine");
    assert.deepEqual(machineFamilies(folded.sessions).map(fam => fam.key), families(folded.sessions).map(fam => fam.key), "other families as they are, in the order of their first rows");
    const lone = [{ id: "q1", agent: "qoderwork", name: "Draft" }, { id: "q2", agent: "qoderwork", name: "Draft (Fork)" }];
    assert.deepEqual(machineFamilies(lone), families(lone), "and one monitor's, by title, as before");
    assert.deepEqual(machineFamilies(drafts.filter(row => row.machine === "a")).map(fam => fam.key), ["t:a/Draft"], "one machine's title family is keyed by its machine too, so an open one stays open as the other's rows come and go");
    const { flatFamilies } = await import("../../claude-monitor/src/codex-ui/session-list.js");
    const draftTree = [{ ...one[0], projects: [{ ...folded, rows: drafts }] }];
    assert.deepEqual(flatFamilies(draftTree, at).map(fam => fam.key).sort(), ["t:a/Draft", "t:b/Draft"], "the list by activity, and the rail's flyout drawing it, groups machine by machine too");
    assert.match(listViewSource, /const fams = nestSideSessions\(machineFamilies\(rows\)\);/, "the tree's projects group by machine");
    const single = groupSessions(index("sa").groups);
    assert.equal(oneHeadPerProject(single, at)[0], single[0], "one monitor's tree is the same tree");
    // Busy rows first, by name; then the newest: a machine's busy row before the other's idle one.
    const timed = tree.map(agent => ({ ...agent, projects: agent.projects.map(project => ({ ...project, sessions: project.sessions.map((row, i) => ({ ...row, activityTs: project.machine === "b" && i === 0 ? at - 60 : at - 3600 * (i + 1) })) })) }));
    assert.deepEqual(oneHeadPerProject(timed, at)[0].projects[0].sessions.map(row => row.id).slice(0, 3), ["b/sb", "a/sa", "a/sa-w"], "a row active in the last ten minutes first, then the newest");
    // The view: the tree not grouped by machine and the rail's flyout draw it; each row under such a head
    // wears its machine; its hide goes to every part it changes; Collapse all folds its head.
    assert.match(listViewSource, /const oneTree = groupedByMachine\(\) \? shownAgents : oneHeadPerProject\(shownAgents, now\);\n  lastShownAgents = oneTree;/, "the flyout and the tree not grouped by machine fold");
    assert.match(listViewSource, /else if \(flat\) html = flatSessionsHtml\(shownAgents\);\n  else for \(const agent of oneTree\) \{/, "the list by activity keeps each row's own project");
    assert.match(listViewSource, /<span class="tree-title">\$\{escapeText\(name \|\| row\.name \|\| row\.id\)\}<\/span>\$\{taggingRows \? machineTag\(row\.machine\) : ""\}`;/, "a row under a head over several machines wears its machine");
    assert.match(listViewSource, /const keys = target\.parts\.filter\(part => !!part\.hidden === !!target\.hidden\)\.map\(part => part\.ignoreKey\)\.filter\(Boolean\);/, "a hide sends each part's key it changes");
    assert.match(listViewSource, /applyIgnore\(action\.dataset\.ignoreOp, action\.dataset\.ignoreKeys \? JSON\.parse\(action\.dataset\.ignoreKeys\) : action\.dataset\.ignoreKey\)/);
    assert.match(listViewSource, /\} catch \(error\) \{ if \(unmounted\) return; failure = failure \|\| error; \}\n  \}\n/, "a machine that refuses stops none of the others");
    assert.match(listViewSource, /  if \(!went\) return;\n  try \{ await sessionIndex\.refresh\(\); \}/, "and the list is read again once any went");
    assert.match(listViewSource, /for \(const agent of oneHeadPerProject\(groupedSessions\(\)\)\) for \(const project of agent\.projects\) indexState\.collapsed\.add\(`p:\$\{project\.id\}`\);/, "Collapse all folds each folder's head");
    console.log("#s738 one head per project cases passed");
  }

  // #s603 (ab-replay's review of #s595): over several machines, ⌘K draws the rows of a machine that is
  // not answering as the list draws them: greyed, saying how it answers, in the list's own words.
  const { machineNote } = await import("../../claude-monitor/src/codex-ui/session-list.js");
  assert.equal(machineNote({ state: "live" }), "", "a machine that answers says nothing");
  assert.equal(machineNote({ state: "stale", since: null, error: "no answer in 3 s" }), "not answering (no answer in 3 s)", "one that stopped says so, and why");
  assert.match(machineNote({ state: "stale", since: "2026-11-20T02:40:00Z", error: null }), /^not answering since \d{1,2}:\d{2}/, "and since when");
  assert.equal(machineNote({ state: "failed", error: "connection refused" }), "no answer (connection refused)");
  assert.equal(machineNote({ state: "waiting" }), "waiting for its first answer");
  assert.equal(machineNote(undefined), "", "no machine, nothing said");
  assert.match(listViewSource, /import \{[^}]*\bmachineNote\b[^}]*\} from "\.\/session-list\.js";/, "the list's words are the shared ones");
  assert.doesNotMatch(listViewSource, /function machineNote\(/, "and the list keeps no copy of them");
  assert.match(mountSource, /import \{ machineNote, machineShortLabel \} from "\.\/session-list\.js";/, "⌘K reads the same words");
  assert.match(mountSource, /trouble: trouble\(top\) \}\);/, "a project's row takes its newest session's machine");
  assert.match(mountSource, /trouble: trouble\(session\) \}\);/, "a session's row its own");
  assert.match(mountSource, /\$\{row\.trouble \? " search-result-machine-stale" : ""\}/, "greyed under a prefixed name");
  assert.match(mountSource, /if \(entry\?\.state !== "stale"\) return null;/, "for a machine that stopped, the one state the list greys its rows for");
  assert.match(mountSource, /<span class="result-machine-note">\$\{escapeText\(row\.trouble\.note\)\}<\/span>/, "its note a span of its own, so the sidebar's words beside it stay faint");
  assert.doesNotMatch(mountSource.slice(mountSource.indexOf("function chooseGlobal"), mountSource.indexOf("function chooseGlobal") + 900), /trouble/, "choosing such a row moves no filter");
  assert.match(listRules, /\.search-result-machine-stale \.result-copy b,\.search-result-machine-stale \.result-copy small\{opacity:\.55\}/, "dimmed as the list's greyed rows are");
  assert.match(listRules, /\.result-machine-note\{color:var\(--amber\)\}/, "the note in the list's amber");
  console.log("#s603 ⌘K over a machine not answering cases passed");
}

// #s615 (Hong: "the sessions are not sorted by the last active time"): over several machines each
// agent's projects come in the server's calm order across the machines, not every project of the
// first machine and then the second's. Active in the last ten minutes first, by name; the rest newest
// first. Each machine's list is its server's order and keeps it, so Group by machine is unchanged.
{
  const { groupAcrossMachines, machineSections } = await import("../../claude-monitor/src/codex-ui/session-list.js");
  const now = 2_000_000;
  const row = (id, agent, ago) => ({ id, agent, name: id, family: id, ignoreKey: `s:${id}`, activityTs: now - ago });
  const group = (machine, label, rows) => ({ kind: "project", label, secondary: `~/code/${label}`, ignoreKey: `p:~/code/${label}`, machine, rows });
  // Each machine's groups as its server orders them: active by name, then newest first.
  const groups = [
    group("a", "zeta", [row("a-zeta", "claude", 60)]),
    group("a", "old", [row("a-old", "claude", 7 * 86400)]),
    group("b", "alpha", [row("b-alpha", "claude", 120)]),
    group("b", "codex-only", [row("b-codex", "codex", 30)]),
    group("b", "recent", [row("b-recent", "claude", 20 * 60), row("b-recent-2", "claude", 40 * 60)]),
    group("b", "older", [row("b-older", "claude", 3 * 86400)]),
  ];
  const tree = groupAcrossMachines(groups, undefined, now);
  assert.deepEqual(tree.map(agent => [agent.id, agent.projects.map(project => project.id)]), [
    ["claude", ["b/p:~/code/alpha", "a/p:~/code/zeta", "b/p:~/code/recent", "b/p:~/code/older", "a/p:~/code/old"]],
    ["codex", ["b/p:~/code/codex-only"]],
  ], "the projects active in the last ten minutes first by name, then newest first, across both machines; the agents follow their first projects");
  const sections = machineSections(tree, [{ machine: "a", label: "a" }, { machine: "b", label: "b" }], now);
  assert.deepEqual(sections.map(section => [section.machine.machine, section.agents.map(agent => [agent.id, agent.projects.map(project => project.id)])]), [
    ["a", [["claude", ["a/p:~/code/zeta", "a/p:~/code/old"]]]],
    ["b", [["claude", ["b/p:~/code/alpha", "b/p:~/code/recent", "b/p:~/code/older"]], ["codex", ["b/p:~/code/codex-only"]]]],
  ], "grouped by machine, each machine's projects in its own server's order");
  // A machine's own order is kept even where the clock would put it otherwise (its server's clock
  // drew the ten minutes a moment earlier): the merge never reorders one machine's projects.
  const skewed = groupAcrossMachines([group("a", "late", [row("a-late", "claude", 11 * 60)]), group("a", "early", [row("a-early", "claude", 5 * 60)])], undefined, now);
  assert.deepEqual(skewed[0].projects.map(project => project.id), ["a/p:~/code/late", "a/p:~/code/early"], "one machine's projects in its server's order, whatever the page's clock says");
  // A folder where Claude and Codex both work is ONE group on its server, dated by its newest row of
  // either agent, and its machine's list is in that order; each agent's project is dated by the whole
  // group, or a project Claude left three days ago in a folder Codex is busy in would sink below one
  // Claude used an hour ago and strand the machine's later projects (the #s615 review).
  const mixed = groupAcrossMachines([
    group("a", "shared", [row("a-cx", "codex", 30), row("a-cl", "claude", 3 * 86400)]),
    group("a", "solo", [row("a-solo", "claude", 3600)]),
    group("b", "other", [row("b-other", "claude", 2 * 86400)]),
  ], undefined, now);
  assert.deepEqual(mixed.map(agent => [agent.id, agent.projects.map(project => project.id)]), [
    ["codex", ["a/p:~/code/shared"]],
    ["claude", ["a/p:~/code/shared", "a/p:~/code/solo", "b/p:~/code/other"]],
  ], "each agent's project is dated by its whole group, as the server dates it");
  console.log("#s615 merged order cases passed");
}

// #s771: native mode's notice about its receipt store, read from the status's `receiptUsage`. A
// reading that found the store nearly full warns, naming how full and that recovery is an operator
// task; a reading that failed or went stale says the store was not checked, claims no room, and
// keeps the warning the last good reading gave.
{
  const { receiptNotice, ageWords } = await import("../../claude-monitor/src/codex-ui/native-menu.js");
  const read = (actions, queued, extra = {}) => ({ ok: true, observedAtMs: 1, ageSeconds: 5, stale: false, actionIdentities: actions, queueSteerIdentities: queued,
    limitPerStore: 100000, warningAt: 90000, shouldWarn: actions >= 90000 || queued >= 90000, ...extra });
  assert.equal(receiptNotice(null), null, "nothing read, nothing said");
  assert.equal(receiptNotice(undefined), null, "a server from before #s771 says nothing either");
  assert.equal(receiptNotice(read(89999, 0)), null, "below the warning, no notice");
  const full = receiptNotice(read(90512, 3));
  assert.equal(full.kind, "full");
  assert.equal(full.unread, false);
  assert.match(full.title, /nearly full/);
  assert.match(full.text, /90,512 of 100,000 write records\./, "it says how full, in plain numbers");
  assert.match(full.text, /Writes stop when full/, "what happens at the cap");
  assert.match(full.text, /see the Write menu/, "and which menu holds the rest, since a finger cannot reach a tooltip");
  assert.match(full.detail, /Native writes stop when it is full/);
  assert.match(full.detail, /whoever runs this Monitor/, "who recovers it, in the detail");
  assert.match(full.detail, /Do not delete or replace the receipt database/, "and what never to do");
  for (const part of [full.title, full.text, full.detail]) assert.doesNotMatch(part, /https?:|href/, "linking nothing that does not exist");
  assert.match(receiptNotice(read(10, 95000)).text, /95,000 of 100,000 queued-message records\./, "either store warns, named as itself");
  const failed = receiptNotice({ ok: false, observedAtMs: 2, ageSeconds: 1, stale: false, error: "database is locked", shouldWarn: false, lastReadAtMs: null });
  assert.equal(failed.kind, "unread");
  assert.equal(failed.unread, true);
  assert.equal(failed.title, "Receipt store not checked");
  assert.match(failed.text, /read failed/);
  assert.match(failed.text, /room left is unknown\. See the Write menu/);
  assert.match(failed.detail, /database is locked/, "the detail says why");
  assert.match(failed.detail, /cannot say how much room is left/);
  for (const part of [failed.text, failed.detail]) assert.doesNotMatch(part, /\d{1,3},\d{3}/, "and shows no count it did not read");
  const failedFull = receiptNotice({ ok: false, error: "disk I/O error", shouldWarn: true, lastReadAtMs: 1 });
  assert.equal(failedFull.kind, "full", "a failed read keeps the last warning");
  assert.equal(failedFull.unread, true);
  // Its title says both, since a folded composer and the control's tooltip show the title alone.
  assert.equal(failedFull.title, "Receipt store nearly full, not checked now");
  assert.match(failedFull.text, /The read failed\. Writes stop when full; see the Write menu/);
  const stale = receiptNotice(read(100, 0, { stale: true, ageSeconds: 600 }));
  assert.equal(stale.kind, "unread", "a stale reading is one that could not be made");
  assert.match(stale.text, /Last read 10 minutes ago/);
  assert.match(receiptNotice(read(100, 0, { stale: true, ageSeconds: 70 })).text, /\b1 minute ago/, "one minute, singular");
  // An old reading's age reads in minutes up to 90 of them, hours up to 48, then days.
  for (const [seconds, words] of [[0, "1 minute"], [70, "1 minute"], [90 * 60, "90 minutes"], [91 * 60, "2 hours"],
    [24 * 3600, "24 hours"], [48 * 3600, "48 hours"], [49 * 3600, "2 days"], [36 * 86400, "36 days"], [1000 * 86400, "1,000 days"]])
    assert.equal(ageWords(seconds), words, `${seconds} s`);
  assert.match(receiptNotice(read(95000, 0, { stale: true, ageSeconds: 86400 })).text, /Last read 24 hours ago/);
  // The notice above the compose field is its title and text: short enough for a phone, where the
  // composer has a few lines. Every kind, a long-stale reading's included.
  for (const notice of [full, receiptNotice(read(10, 95000)), failed, failedFull, stale,
    receiptNotice(read(95000, 0, { stale: true, ageSeconds: 86400 })),
    receiptNotice(read(95000, 0, { stale: true, ageSeconds: 1000 * 86400 })),
    receiptNotice(read(100, 0, { stale: true, ageSeconds: 90 * 60 })),
    receiptNotice({ ok: false, error: "x".repeat(300), shouldWarn: true, lastReadAtMs: 1 })])
    assert.ok(notice.title.length + notice.text.length <= 110, `${notice.title} ${notice.text}`);
  assert.doesNotMatch(stale.text, /\b100\b/, "its counts are not shown as current");
  assert.equal(receiptNotice(read(95000, 0, { stale: true, ageSeconds: 600 })).kind, "full", "a stale warning still warns");
  assert.equal(receiptNotice({ ok: true, stale: false, shouldWarn: false }), null);
  // #s897: in the Write menu the notice says its facts and never points at the menu it is in; a
  // failed read says none there, since the detail drawn after it names the failure.
  assert.equal(full.menu, "90,512 of 100,000 write records.");
  assert.equal(receiptNotice(read(10, 95000)).menu, "95,000 of 100,000 queued-message records.");
  assert.equal(stale.menu, "Last read 10 minutes ago.");
  assert.equal(failed.menu, "");
  assert.equal(failedFull.menu, "");
  assert.equal(receiptNotice({ ok: false, shouldWarn: false }).menu, "The read failed.", "a failure that names no cause still says the read failed");
  assert.equal(receiptNotice(read(95000, 0, { stale: true, ageSeconds: 86400 })).menu, "Last read 24 hours ago.");
  for (const notice of [full, stale, failed, failedFull]) assert.doesNotMatch(notice.menu + notice.detail, /Write menu/, `${notice.title}: the menu points at no menu`);
  console.log("#s771 receipt notice cases passed");
}

// ── #s1054: the failed calls a fold hides are counted where the fold shows ─────────────────────
{
  // #s1054: a session reads Done while calls inside it failed, and a failed call was red on
  // its own row only, which a folded run or Agent process hides. A run's head now counts the failed
  // calls nested in it, by the word each one's own pill shows, and the section's head counts every
  // one in the section; each count names the calls it lands, in document order.
  const bash = (id, chips) => ({ t: "block", id, kind: "bash", tool: "Bash", fold: true, open: 0, head: { name: "Bash", target: `cmd ${id}`, chips }, body: [] });
  const run = viewRecord({ t: "block", id: "b10", kind: "act", fold: true, open: 0, head: { summary: "✻ Ran 4 shell commands", chips: [{ c: "add", x: "+2" }, { c: "del", x: "−0" }] }, body: [{ p: "blocks", items: [
    bash("b11", [{ x: "exit 0" }]),
    bash("b12", [{ c: "fail", x: "exit 1" }]),
    bash("b13", [{ x: "declined" }]),
    bash("b14", [{ c: "fail", x: "exit 2" }]),
  ] }] });
  assert.equal(run.error, false, "the run itself is no failed call");
  assert.deepEqual(failedCalls([run]), [{ id: "b12", word: "failed" }, { id: "b13", word: "declined" }, { id: "b14", word: "failed" }], "every failed call nested in it, with its own word, in order");
  assert.equal(failureTally(failedCalls([run])), "2 failed · 1 declined", "counted by word, never calling a declined call failed");
  assert.equal(failureTally([]), "", "none, no words");
  assert.deepEqual(run.change[0], { kind: "failcount", text: "2 failed · 1 declined", ids: ["b12", "b13", "b14"] }, "the count leads the run's badges");
  assert.deepEqual(run.change.slice(1).map(c => c.text), ["+2", "−0"], "…and the change counts follow it");
  const badge = changeBadgeHtml(run.change);
  assert.match(badge, /^<span class="renderer-change" style="--del:2"><span class="failcount" role="button" tabindex="0" data-fail-jump="b12 b13 b14" title="2 failed · 1 declined in this run: go to each in turn" aria-label="2 failed · 1 declined in this run, go to each in turn">2 failed · 1 declined<\/span><span class="add">\+2<\/span>/, "a badge that names the calls it lands");
  const clean = viewRecord({ t: "block", id: "b20", kind: "act", fold: true, open: 0, head: { summary: "✻ Ran 1 shell command" }, body: [{ p: "blocks", items: [bash("b21", [{ x: "exit 0" }])] }] });
  assert.deepEqual(clean.change, [], "a run with no failed call has no count");
  // The section's head: a button with the section's tally, the run's nested calls and a top-level one.
  const lone = viewRecord(bash("b30", [{ c: "fail", x: "exit 1" }]));
  const unit = { type: "process", key: "process:b10", turn: 4, from: 5, to: 6, owed: 0, views: [{ index: 5, view: run }, { index: 6, view: lone }] };
  const saved = globalThis.document;
  globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(html) { root.html = html; }, content: { firstElementChild: root } }; } };
  const state = { processFolds: new Map([["process:b10", true]]), processExpanded: new Set(), processBulk: new Map(), processChosen: new Set(), folds: new Map(), capOpen: new Set(), rawTurns: new Map(), promptExpanded: new Set(), headSteps: new Map(), fullTargets: new Set(), noLinks: true };
  let html;
  try { html = renderUnit(unit, state).html; }
  finally { globalThis.document = saved; }
  assert.match(html, /<section class="process-surface process-failed closed"/, "a folded section");
  assert.match(html, /<span class="process-surface-preview"><span class="process-surface-words">[^<]*<\/span><\/span><button class="process-fail" type="button" data-fail-jump="b12 b13 b14 b30" title="3 failed · 1 declined in this section: go to each in turn"[^>]*><span class="fail-words">3 failed · 1 declined<\/span><span class="fail-sum" aria-hidden="true">✕4<\/span><\/button><span class="process-surface-count"><span class="process-surface-words">[^<]*<\/span><\/span>/, "its head counts every failed call in it, as a control beside the count, in words and as a ✕ and the number");
  const counted = html;
  // #s1365: one event and one update are written as one.
  const said = { t: "assistant", html: "<p>Counting.</p>" };
  const headCount = views => {
    globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(html) { root.html = html; }, content: { firstElementChild: root } }; } };
    try { return renderUnit({ ...unit, views }, state).html.match(/<span class="process-surface-count"><span class="process-surface-words">([^<]*)</)[1]; }
    finally { globalThis.document = saved; }
  };
  assert.equal(headCount([{ index: 5, view: clean }]), "1 event");
  assert.equal(headCount([{ index: 5, view: clean }, { index: 6, view: lone }]), "2 events");
  assert.equal(headCount([{ index: 5, view: said }]), "1 event · 1 update");
  assert.equal(headCount([{ index: 5, view: said }, { index: 6, view: said }, { index: 7, view: lone }]), "3 events · 2 updates");
  const quiet = { ...unit, views: [{ index: 5, view: clean }] };
  globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(h) { root.html = h; }, content: { firstElementChild: root } }; } };
  try { html = renderUnit(quiet, state).html; }
  finally { globalThis.document = saved; }
  assert.doesNotMatch(html, /process-fail/, "a section with no failed call has no count");
  // #s1346: a run's head says how many letters its title and its widest badge have, where its badges may go under the
  // target; `−N`'s own length goes with the badges beside any other badge.
  const headOf = change => {
    globalThis.document = { createElement: () => { const root = { querySelectorAll: () => [], dataset: {} }; return { set innerHTML(h) { root.html = h; }, content: { firstElementChild: root } }; } };
    try { return renderUnit({ ...unit, views: [{ index: 5, view: { ...run, change } }] }, { ...state, processFolds: new Map([["process:b10", false]]) }).html.match(/<button class="renderer-head".*?<\/button>/s)[0]; }
    finally { globalThis.document = saved; }
  };
  assert.match(headOf(run.change), new RegExp(`^<button class="renderer-head" type="button" style="--title:${run.name.length};--badge:21" aria-expanded=`), "the title's letters and the widest badge's");
  const pair = [{ kind: "add", text: "+12" }, { kind: "del", text: "−3" }], hid = { kind: "hiddenfail", text: "reported failed tests" }, out = { kind: "sandbox", text: "outside the sandbox" };
  assert.match(headOf([...pair, hid, out, { kind: "wait", text: "waited 12s before it could run at all" }]), /;--badge:21" aria-expanded=.*<span class="renderer-change" style="--del:2">/, "a note of a wait is no badge to go by");
  assert.match(headOf([...pair, out]), new RegExp(`style="--title:${run.name.length};--badge:19" aria-expanded=.*style="--del:2">`), "a change's counts and one badge more say it too");
  assert.doesNotMatch(headOf(pair), /style=/, "counts alone need neither");
  for (const one of [out, hid]) assert.doesNotMatch(headOf([one, { kind: "wait", text: "waited 12s" }]), /style=/, "nor does one badge");
  // The page wires the counts to the landing, the Turns pane draws its mark, and the styles keep both.
  const comp = readFileSync(new URL("../../claude-monitor/src/codex-ui/components.js", import.meta.url), "utf8");
  assert.match(comp, /const failJump = event\.target\.closest\("\[data-fail-jump\]"\);\n\s*if \(failJump && !pressedBeside\(actions\.fingerOn\?\.\(event\), failJump\)\) \{ event\.preventDefault\(\); actions\.landOnFailure\?\.\(/, "a press on a count lands, and never folds the head it sits in, unless the finger was on another part of that head (#s1344)");
  const view = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  assert.match(view, /landOnFailure: ids => landOnFailure\(ids\),/, "the transcript's counts reach the landing");
  assert.match(view, /fingerOn: event => event\.detail && lastTouch && /, "the transcript says what the finger was on, for a finger's own click alone");
  assert.match(view, /<span class="outline-label">\$\{escapeText\(r\.unit\.label\)\}<\/span>.*\$\{failMark\(r\.unit\)\}<\/button>/, "a turn's row carries its mark");
  assert.match(view, /const failJump = event\.target\.closest\("\[data-fail-jump\]"\);\n\s*if \(failJump\) \{\n\s*setTurnsFollow\(true, false\);/, "the Turns pane's mark lands before the row's own jump");
  const css = readFileSync(new URL("../../claude-monitor/src/codex-ui/production.css", import.meta.url), "utf8");
  assert.match(css, /\.renderer-change>\.failcount\{color:var\(--red\);background:var\(--red-bg\)/, "in the failure colour");
  assert.ok(css.includes(".renderer-head:has(>.renderer-change>:is(.failcount,:not(.wait,.del)~:not(.wait,.del)))>.renderer-change{display:contents}"), "a count, or two badges, stand in the head's own row; +N with −N is one badge, and a note of a wait is none (#s1346)");
  assert.match(css, /\.process-surface-summary:has\(>\.process-fail\)\{grid-template-columns:13px max-content minmax\(0,1fr\) max-content minmax\(0,max-content\) 25px\}/, "the section's count of failed calls has a column of its own, whole; the count of events gives way (#s1267)");
  assert.match(css, /\.process-fail>\.fail-sum\{display:none\}\n@media\(max-width:620px\)\{\.process-fail>\.fail-words\{display:none\}\.process-fail>\.fail-sum\{display:inline\}\}/, "a narrow head shows the ✕ and the number, where the section's own count is hidden");

  // #s1267: beside the open pane on a phone held sideways the head is narrow in a window that is not, so the head's own
  // width chooses the form too, by how many kinds the words name; the narrowest head hides its count of events with them.
  assert.match(counted, /<button class="process-fail"[^>]* data-kinds="2"><span class="fail-words">3 failed · 1 declined<\/span>/, "the count says how many kinds it names");
  assert.doesNotMatch(badge, /data-kinds/, "a run's count has one form, so it says none");
  assert.match(css, /\.process-surface-headbar:has\(>\.process-surface-summary>\.process-fail\)\{container:process-head\/inline-size\}/, "the head is what is asked for its width");
  const asked = [...css.matchAll(/@container process-head \(max-width:(\d+)px\)\{\.process-fail\[data-kinds="(\d)"\]>\.fail-words\{display:none\}\.process-fail\[data-kinds="\2"\]>\.fail-sum\{display:inline\}\}/g)].map(m => [Number(m[2]), Number(m[1])]);
  assert.deepEqual(asked.map(([kinds]) => kinds), [5, 4, 3, 2], "one width for each number of kinds past the first");
  assert.ok(asked.every(([, px], i) => !i || px < asked[i - 1][1]), "more kinds, more room");
  const words = readFileSync(new URL("../../claude-replay-html/src/html/shared/tool-head.js", import.meta.url), "utf8").match(/^const (?:FAILED|REFUSED)_WORDS = new Set\(\[[^\]]*\]\)/gm).flatMap(line => line.match(/"\w+"/g));
  assert.equal(words.length, asked[0][0], `as many kinds as there are words for a failure: a new word needs a width of its own (${words})`);
  assert.match(css, /@container process-head \(max-width:337px\)\{\n  \.process-fail>\.fail-words\{display:none\}\n  \.process-fail>\.fail-sum\{display:inline\}\n  \.process-surface-summary:has\(>\.process-fail\)>\.process-surface-count\{display:none\}\n/, "one kind too, and with it the count of events goes");

  // Review of 207046b9. (1) A group's head sticks BELOW the turn bar where one is drawn: both stuck
  // at the top, the bar covered the head, and a reader who landed inside the group could not press
  // its count again. The band is the bar's own height, 0 on a phone (which draws no bar).
  assert.match(css, /\.transcript\{--turn-band:31px\}\n\.turn-stickybar\{height:var\(--turn-band\)\}\n#sessionView \.process-surface-headbar\{top:var\(--turn-band\)\}/, "the bar is the band, and a group's head sticks below it");
  assert.match(css, /  #sessionView \.turn-stickybar\{display:none\}\n  #sessionView \.transcript\{scroll-padding-top:12px;--turn-band:0px\}/, "a phone hides the bar and its band with it");
  // …and a landing inside a group is below the head where it sticks, measured off the head's `top`.
  const savedStyle = globalThis.getComputedStyle;
  const groupLandingAt = (pad, band) => {
    const scroller = {}, head = { getBoundingClientRect: () => ({ height: 40 }) };
    globalThis.getComputedStyle = el => el === scroller ? { scrollPaddingTop: pad } : { top: band };
    try {
      const vp = Object.assign(Object.create(Viewport.prototype), { scroller, units: [{ type: "process" }], window: { querySelector: sel => sel === ".process-surface-headbar" ? head : null } });
      return vp.groupLanding(0, 3, "failure");
    } finally { globalThis.getComputedStyle = savedStyle; }
  };
  assert.equal(groupLandingAt("52px", "31px"), 83, "at a desk: the 31px band, the 40px head stuck below it and the gap");
  assert.equal(groupLandingAt("12px", "0px"), 52, "on a phone the head sticks at the top, as before");
  assert.match(view, /if \(head && !head\.contains\(mark\)\) ceiling = Math\.max\(ceiling, view\.top \+ stuckTop\(head\) \+ head\.getBoundingClientRect\(\)\.height\);/, "a search's landing keeps a match below the head where it sticks");
  assert.match(view, /function updateStickyHeaders\(\) \{ const top = transcript\.getBoundingClientRect\(\)\.top \+ stuckTop\(/, "a group is stuck once it crosses the head's own line");
  // (2) The count's 44px on a phone is its `::after`, which the control itself must not clip.
  const failRule = css.match(/\n\.process-fail\{[^}]*\}/)?.[0] || "";
  assert.ok(failRule && !/overflow:hidden|text-overflow/.test(failRule), `the section's count clips nothing: ${failRule}`);
  assert.doesNotMatch(css, /\.fail-words\{[^}]*(overflow|ellipsis)/, "nor are its words cut: a head too narrow for them shows the ✕ and the number (#s1267)");
  // (3) A press that cannot land spends no step: the cursor moves after the landing, and the Turns
  // pane counts no turn still on its way, where `jumpToRecord` refuses to land.
  const landing = view.slice(view.indexOf("function landOnFailure(ids) {"), view.indexOf("/** The ids from `record` down to the record"));
  assert.ok(landing.indexOf("failCursor = {") > landing.indexOf('if (!jumpToRecord(index, "failure")) return false;'), "the cursor moves only once the call has landed");
  assert.match(landing, /const goesOn = failCursor\?\.session === recordState\.session && failCursor\.ids\.every\(id => ids\.includes\(id\)\);/, "a count grown by a new failure goes on from the call it landed last");
  assert.match(view, /if \(unit\.type !== "process" \|\| !unit\.views\?\.length \|\| placeholderUnit\(unit\)\) continue;/, "a turn still on its way carries no mark");
  // (4) A landed call shows its whole output: its own caps are pressed, never a nested call's.
  assert.match(landing, /row\?\.querySelectorAll\("\[data-cap-more\]"\)\.forEach\(more => \{ if \(more\.closest\("\[data-record-id\]"\) === row\) more\.click\(\); \}\);/, "the rows behind its own \"N more lines\" show");
  // (6) A landed call is where the page stays: the press drops the follow pin, and so does the
  // reveal below the section's head, which would take it back at the true end. Kept within 80px of
  // the end, the next measure took the view back to the end, the call under its section's head.
  assert.match(landing, /revealElement\(row, \{ top: viewport\.groupLanding\(unitAt\(index\), index, "failure"\) \?\? viewport\.landing, pin: "drop" \}\);/, "the reveal below the section's head drops the follow pin too");
  // (5) A count drawn as a span inside a button is in the Tab order and takes Enter and Space, and
  // no other listener on the document hears the key (#s1067: the Turns pane's `readerMoves` took
  // Space for a scroll and stopped following).
  assert.match(badge, /<span class="failcount" role="button" tabindex="0" data-fail-jump=/, "the run's count takes focus");
  assert.match(view, /<span class="outline-fail" role="button" tabindex="0" data-fail-jump=/, "the turn's mark takes focus");
  assert.match(view, /const count = event\.target\?\.closest\?\.\('\[data-fail-jump\]\[role="button"\]'\);\n\s*if \(!count \|\| \(event\.key !== "Enter" && event\.key !== " "\) \|\| event\.isComposing\) return;\n\s*event\.preventDefault\(\);\n\s*event\.stopImmediatePropagation\(\);\n\s*count\.click\(\);\n\}, \{ capture: true, signal \}\);/, "Enter or Space presses it, before the page's keys and the document's other listeners");
  console.log("#s1054 failed call count cases passed");
}

// #s1414: the entries of the hide list that nothing in the list stands for, each to be restored from
// the list's foot. One that a group or a row carries has its switch there: a list may hold rows the
// server's answer did not.
{
  const entry = ignoreKey => ({ ignoreKey, kind: "project", label: ignoreKey, secondary: "" });
  const groups = [{ ignoreKey: "p:/w/a", hidden: true, rows: [{ id: "x", ignoreKey: "s:x", hidden: true }] }, { ignoreKey: "p:/w/b", hidden: true }];
  assert.deepEqual(unlistedHides([entry("p:/w/old"), entry("p:/w/a"), entry("s:x"), entry("s:gone"), entry("p:/w/b")], groups).map(e => e.ignoreKey), ["p:/w/old", "s:gone", "p:/w/b"], "a group with no row in the list has no head there");
  const worker = { id: "w", ignoreKey: "s:w", hidden: true, startedBy: "x" };
  assert.deepEqual(unlistedHides([entry("p:/w/c"), entry("s:w")], [{ ignoreKey: "p:/w/c", hidden: true, rows: [worker] }]).map(e => e.ignoreKey), ["p:/w/c", "s:w"], "a headless worker is no row of the list, nor is a project of workers alone");
  assert.deepEqual(unlistedHides([entry("p:/w/c"), entry("s:w")], [{ ignoreKey: "p:/w/c", hidden: true, rows: [worker, { id: "y", ignoreKey: "s:y", hidden: true }] }]).map(e => e.ignoreKey), ["s:w"], "a session beside it gives the project its head");
  assert.deepEqual(unlistedHides([entry("p:/w/a"), entry("s:x")], [{ ignoreKey: "p:/w/a", hidden: false, rows: [{ id: "x", ignoreKey: "s:x" }] }]).length, 2, "a row that offers Hide gives no way back");
  assert.deepEqual(unlistedHides([entry("p:/w/old")]).length, 1, "a list with no group at all");
  assert.deepEqual(unlistedHides([null, {}, { ignoreKey: "" }, { ignoreKey: 7 }], groups), [], "an entry with no key could not be restored");
  for (const none of [undefined, null, 3, "p:/w/old", []]) assert.deepEqual(unlistedHides(none, groups), [], "a server that names none");
  const counted = [{ hidden: true }, { hidden: false }, {}, { hidden: true, startedBy: "s" }];
  assert.equal(hiddenTotal(counted, []), 1, "the hidden rows, a headless worker being no row of the list");
  assert.equal(hiddenTotal(new Map(counted.map((row, i) => [i, row])).values(), [entry("p:/gone"), entry("s:w")]), 3, "and the hides no row stands for");
  assert.equal(hiddenTotal([], []), 0, "nothing hidden");
  assert.deepEqual(hideAction({ ignoreKey: "odd", hidden: true }, "other"), { op: "remove", key: "odd", title: "Restore this entry", icon: "back" }, "an entry of no known kind is no session");
  console.log("#s1414 hides with no row cases passed");
}

// #s1059: the line at the session list's foot naming the agents the monitor read and found no
// session for. An agent with no session has no head in the tree, which read as "not supported" to a
// tester whose help listed it, so the list names each such agent, in Chinese for a browser whose
// first language is Chinese and in English otherwise. It names no folder.
{
  assert.equal(noteLanguage(["zh-CN", "en"]), "zh");
  assert.equal(noteLanguage(["zh"]), "zh");
  assert.equal(noteLanguage(["zh-Hant-TW"]), "zh");
  assert.equal(noteLanguage(["en-US", "zh-CN"]), "en", "only the first language decides");
  assert.equal(noteLanguage([]), "en");
  assert.equal(noteLanguage(["zhx"]), "en");
  const names = { antigravity: "Antigravity", codex: "Codex", qoder: "Qoder" };
  const nameOf = id => names[id];
  const ids = ["antigravity", "codex", "qoder"];
  assert.equal(emptyAgentsLine(undefined), "", "no line while every agent read has a session");
  assert.equal(emptyAgentsLine([]), "");
  assert.equal(emptyAgentsLine(ids, "en", nameOf), "No sessions found for Antigravity, Codex and Qoder");
  assert.equal(emptyAgentsLine(ids.slice(0, 1), "en", nameOf), "No sessions found for Antigravity");
  assert.equal(emptyAgentsLine(ids.slice(0, 2), "en", nameOf), "No sessions found for Antigravity and Codex");
  assert.equal(emptyAgentsLine(ids, "zh", nameOf), "未找到 Antigravity、Codex、Qoder 的会话");
  assert.equal(emptyAgentsLine(ids.slice(0, 1), "zh", nameOf), "未找到 Antigravity 的会话");
  // An unknown language speaks English, an id with no name stands for itself, and anything that is
  // not an id is passed over.
  assert.equal(emptyAgentsLine(["qoder"], "fr"), "No sessions found for qoder");
  assert.equal(emptyAgentsLine([{ agent: "codex" }, "", null, "qoder"], "en", nameOf), "No sessions found for Qoder");
  console.log("#s1059 empty agents line cases passed");
}

/* #s1205: which floor of its own a table cell needs. The rules it feeds are held in a browser (scenarios.rs). */
{
  for (const plain of ["", "station 12", "2026-12-22T17:00:00Z", "a".repeat(24), "观测站"]) assert.equal(cellKind(plain), "", plain);
  // A path beside Chinese, or right against it, still has to break: marked `cjk` it widened its table by its whole length.
  for (const long of ["a".repeat(25), "see /w/petrel/skua_rollout_notes.md twice", "观测站点 /w/petrel/skua_rollout_notes_and_more.md", "观测站点见/w/petrel/skua_rollout_notes.md。"]) assert.equal(cellKind(long), "long", long);
  for (const cjk of ["观测站点0", "ペトレル", "바다제비들", "风暴之后，各观测站点的数量与上一季保持一致，没有发现新的差异。", "观测站点 station_12（已核对）"]) assert.equal(cellKind(cjk), "cjk", cjk);
  console.log("#s1205 table cell cases passed");
}

// #s1423: a hide or a restore the monitor did not make is said as a failure, in its words, though it
// answers 200. An answer with no body, or none that is JSON, is done, as before, over one machine and
// over several; over several, a refusal names the machine (#s1426).
{
  const source = /^async function applyIgnore\(op, keys\) \{\n[\s\S]*?\n\}\n/m.exec(listSource);
  assert.ok(source, "the list hides and restores in one function");
  const make = new Function("listBackend", "ignoreQuery", "onToast", "sessionIndex", `let unmounted = false;\n${source[0]}return applyIgnore;`);
  const press = async (backend, op, keys) => {
    const toasts = [];
    let refreshed = 0;
    await make(() => backend, ignoreQuery, text => toasts.push(text), { refresh: async () => { refreshed++; } })(op, keys);
    return { toasts, refreshed };
  };
  const answers = (...bodies) => ({ fetch: async () => new Response(bodies.shift()) });
  const why = "the list of hidden sessions can't be read, so nothing was changed";
  const no = JSON.stringify({ ok: false, error: why });
  assert.deepEqual(await press(answers(no), "add", "s:a"), { toasts: [`Could not hide: ${why}`], refreshed: 0 }, "nothing hidden, and why");
  assert.deepEqual(await press(answers(no), "remove", "s:a"), { toasts: [`Could not restore: ${why}`], refreshed: 0 }, "nothing restored, and why");
  assert.deepEqual(await press(answers('{"ok":false}'), "add", "s:a"), { toasts: ["Could not hide: the monitor changed nothing"], refreshed: 0 }, "a refusal with no reason");
  const done = { toasts: ["Hidden — find it under Hidden"], refreshed: 1 };
  for (const body of ['{"ok":true,"ignored":1}', null, "", "<p>done</p>", "null"]) assert.deepEqual(await press(answers(body), "add", "s:a"), done, `done: ${JSON.stringify(body)}`);
  assert.deepEqual(await press({ fetch: async () => ({ ok: true }) }, "add", "s:a"), done, "a host's answer that has no body to read");
  assert.deepEqual(await press(answers('{"ok":true}', no), "add", ["p:/a", "p:/b"]), { toasts: [`Could not hide it on every machine: ${why}`], refreshed: 1 }, "one machine of two");
  const { mergedBackend } = await import("../../claude-monitor/src/codex-ui/merged-source.js");
  const merged = mergedBackend([{ machine: "a", handle: answers(no) }]);
  assert.deepEqual(await press(merged, "add", "a/s:a"), { toasts: [`Could not hide: on a, ${why}`], refreshed: 0 }, "a machine's own words, through the merged list, after its key where it has no label");
  // #s1426: over two machines, one of which refuses, the words say which, by the name the list shows.
  const over = (tern, skua = answers('{"ok":true}')) => mergedBackend([{ machine: "a", label: "tern.tail1.ts.net", handle: tern }, { machine: "b", label: "Skua Mac", handle: skua }]);
  const both = ["a/p:/w", "b/p:/w"];
  assert.deepEqual(await press(over(answers(no)), "add", both), { toasts: [`Could not hide it on every machine: on tern, ${why}`], refreshed: 1 }, "the first of two refuses, a host name shown by its first part");
  assert.deepEqual(await press(over(answers('{"ok":true}'), answers('{"ok":false}')), "remove", both), { toasts: ["Could not restore it on every machine: on Skua Mac, the monitor changed nothing"], refreshed: 1 }, "the second, with no reason");
  assert.deepEqual(await press(over({ fetch: async () => new Response("bad gateway", { status: 502 }) }), "add", "a/s:a"), { toasts: ["Could not hide: on tern, HTTP 502"], refreshed: 0 }, "a status that is not 200");
  assert.deepEqual(await press(over({ fetch: async () => { throw new TypeError("Failed to fetch"); } }), "add", both), { toasts: ["Could not hide it on every machine: on tern, Failed to fetch"], refreshed: 1 }, "a machine that can't be reached, and the other one still hides it");
  const alike = mergedBackend([{ machine: "a", label: "tern.x.net", handle: answers(no) }, { machine: "b", label: "tern.y.net", handle: answers(no) }]);
  assert.deepEqual(await press(alike, "add", "b/s:a"), { toasts: [`Could not hide: on tern.y.net, ${why}`], refreshed: 0 }, "two machines with one short name are named whole");
  for (const body of [null, "", "<p>done</p>", "null"]) assert.deepEqual(await press(over(answers(body)), "add", "a/s:a"), done, `done through the merged list: ${JSON.stringify(body)}`);
  assert.deepEqual(await press(over({ fetch: async () => ({ ok: true }) }), "add", "a/s:a"), done, "and a host's answer that has no body to read");
  console.log("#s1423 hide refused cases passed");
}

// #s1423: a toast stays as long as its words take to read.
{
  for (const [length, ms] of [[0, 1900], [27, 1900], [40, 1900], [41, 1960], [140, 7900], [208, 11980], [209, 12000], [2000, 12000]]) assert.equal(toastTime("x".repeat(length)), ms, `${length} characters`);
  assert.match(mountSource, /toastTimer = setTimeout\(\(\) => element\.classList\.remove\("show"\), toastTime\(message\)\);/, "and the app's toast stays that long");
  // Its size is the app's toast's alone: a rule for a bare `.toast` reaches mdrev's in the preview pane.
  assert.match(productionCss, /\n\.app-mount>\.toast\{width:max-content;max-width:min\(560px,calc\(100% - 32px\)\);overflow-wrap:anywhere;border-radius:18px\}\n/, "the app's toast is as wide as its words");
  console.log("#s1423 toast time cases passed");
}

/** A page made up for the engine: rows of text (`chars` letters each) that wrap at the column's width, a clock and
 *  frames of its own, and a browser as far as the engine asks one: scroll events, observers, a smooth scroll of 400ms
 *  that an instant write ends (`runsOver`: with the animation's next frame added to it, as in Chrome, #s1455; so has a smooth
 *  one, which starts from there, or not at all where the view is at its place already, #s1465), and an
 *  offset cut to the page's end whenever the layout is read. `heads(i)` says how far down row `i` its heads are, one below
 *  zero not shown, and `unloaded(i)` whether its turn isn't loaded (#s1456). The engine is the real
 *  one, its constructor and `transact` included (#s1432, #s1408). `close()` gives the globals back. */
function madeUpPage({ chars, width = 900, view = 600, options = {}, runsOver = false, heads = () => [], has = i => heads(i).some(down => down >= 0), unloaded = () => false }) {
  let over = 0, clock = 100000, ids = 0, tasks = [], at = 0, wide = width, known = width, flight = null, heardAt = 0;
  const watchers = [], listeners = {}, rows = [], heights = [];
  const kept = ["performance", "setTimeout", "clearTimeout", "ResizeObserver", "getComputedStyle", "addEventListener"].map(name => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  const put = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  put("performance", { now: () => clock });
  put("setTimeout", (run, ms = 0) => { tasks.push({ id: ++ids, due: clock + ms, run }); return ids; });
  put("clearTimeout", id => { tasks = tasks.filter(task => task.id !== id); });
  put("ResizeObserver", class { constructor(run) { this.run = run; this.seen = new Map(); watchers.push(this); } observe(el) { this.seen.set(el, null); } disconnect() { this.seen.clear(); } });
  put("getComputedStyle", () => ({ marginTop: "0px", marginBottom: "0px", overflowY: "visible" }));
  put("addEventListener", () => {});
  const HEAD = 24, tall = i => Math.ceil(chars[i] * 8 / wide) * 20;
  const pad = () => ({ style: { height: "0px" }, get px() { return parseFloat(this.style.height) || 0; }, getBoundingClientRect() { layOut(); return { top: HEAD - at }; } });
  const top = pad(), bottom = pad();
  const high = () => rows.reduce((sum, row) => sum + tall(row.i), 0), end = () => Math.max(0, HEAD + top.px + high() + bottom.px - view);
  const glide = (now, of = flight) => { const t = Math.min(1, (now - of.since) / 400); return of.from + (of.to - of.from) * t * t * (3 - 2 * t); };
  const layOut = () => { at = Math.max(0, Math.min(at, end())); };
  const hear = (type, event = {}) => (listeners[type] || []).forEach(fn => fn({ type, timeStamp: clock, target: {}, ...event }));
  class Row {
    constructor(i, key) { this.i = i; this.dataset = { unitKey: key }; this.style = {}; }
    get nextElementSibling() { return rows[rows.indexOf(this) + 1] || null; }
    get isConnected() { return rows.includes(this); }
    remove() { rows.splice(rows.indexOf(this), 1); }
    replaceWith(row) { rows.splice(rows.indexOf(this), 1, row); }
    contains(el) { return el === this; }
    querySelector() { return null; }
    closest(what) { return what === "[data-unit-key]" ? this : null; }
    querySelectorAll(what) { return what === "head" ? heads(this.i).map((down, n) => ({ of: [this.i, n], offsetParent: down < 0 ? null : mount, closest: sel => sel === "[data-unit-key]" ? this : null, getBoundingClientRect: () => ({ top: this.getBoundingClientRect().top + down }) })) : []; }
    getBoundingClientRect() { layOut(); const y = HEAD + top.px - at + rows.slice(0, rows.indexOf(this)).reduce((sum, row) => sum + tall(row.i), 0), height = tall(this.i); return { top: y, bottom: y + height, height, width: wide }; }
  }
  const mount = {
    get children() { return rows; }, get firstElementChild() { return rows[0] || null; }, contains: el => rows.includes(el),
    insertBefore: (row, next) => rows.splice(next ? rows.indexOf(next) : rows.length, 0, row),
    getBoundingClientRect: () => { layOut(); return { top: HEAD + top.px - at, height: high(), width: wide }; },
  };
  const frame = {
    scrollTop: () => { layOut(); return at; }, scrollHeight: () => end() + view, clientHeight: () => view, viewportTop: () => 0, maxTop: end, isScrollbarTarget: event => !!event.thumb,
    scrollTo: (y, smooth) => { layOut(); const to = Math.max(0, Math.min(y, end())); if (smooth && !(runsOver && flight && Math.abs(to - at) < 1)) flight = { from: at, to, since: clock, before: runsOver && flight && (flight.before || flight) }; else { if (runsOver && flight) over = glide(clock + 16, flight.before || flight) - at; flight = null; at = to; } },
    stopScroll: () => { flight = null; return at; }, on: (type, fn) => (listeners[type] ||= []).push(fn),
  };
  class Page extends VirtualWindow {
    get count() { return chars.length; }
    identityAt(i) { return `k${i}`; }
    heightFor(i) { return heights[i]; }
    setHeight(i, px) { heights[i] = px; }
    clearHeights() { heights.length = 0; }
    scaleHeights(by) { heights.forEach((px, i) => { heights[i] = px * by; }); }
    renderItem(i) { return new Row(i, this.identityAt(i)); }
    hasHead(i) { return has(i); }
    placeholderAt(i) { return unloaded(i); }
    remember() {} followChanged() {} afterRender() {} afterScroll() {}
  }
  const vw = new Page({ frame, mount: { top, window: mount, bottom }, overscan: 1500, slacks: { acquire: 2, hold: 80, heal: 80 }, userIntentMs: 300, rememberMs: 250, floors: { row: 60 }, ...options });
  Object.assign(vw, { following: false, lastWidth: width });
  const page = {
    vw, hear, layOut, chars,
    get at() { return frame.scrollTop(); }, get end() { return end(); }, get flying() { return !!flight; },
    place: i => { const row = rows.find(one => one.i === i); return row ? Math.round(row.getBoundingClientRect().top) : null; },
    widen(px) { wide = px; },
    move(by) { layOut(); at += by; layOut(); },
    /** The page's own part once its column has another width: its observer's timer (`remeasure`). */
    relaid() { known = wide; vw.remeasure({ widthOnly: true }); },
    /** One frame: the smooth scroll goes on, the scroll event, the observers, the timers. Answers how much of the
     *  view had no row in it as the frame was drawn. */
    frame() {
      clock += 16;
      if (flight && flight.before) { at = glide(clock, flight.before); flight = { from: at, to: flight.to, since: clock }; }
      else if (flight) { at = glide(clock); if (clock - flight.since >= 400) flight = null; }
      at += over; over = 0;
      layOut();
      if (at !== heardAt) { heardAt = at; hear("scroll"); }
      for (let turn = 0; turn < 4; turn++) for (const watcher of watchers) {
        const news = [...watcher.seen].filter(([el, was]) => el.getBoundingClientRect().height !== was);
        for (const [el] of news) watcher.seen.set(el, el.getBoundingClientRect().height);
        if (news.length) watcher.run();
      }
      layOut();
      const from = Math.max(HEAD - at, 0, HEAD + top.px - at), to = Math.min(view, HEAD + top.px + high() - at);
      if (known !== wide) { known = wide; setTimeout(() => page.relaid(), 0); }
      for (const task of tasks.filter(task => task.due <= clock)) if (tasks.includes(task)) { tasks = tasks.filter(one => one !== task); task.run(); }
      return Math.round(view - Math.max(0, to - from) - Math.max(0, HEAD - at));
    },
    frames(ms) { const bare = []; for (const till = clock + ms; clock < till;) bare.push(page.frame()); return bare; },
    /** At rest `up` px above the session's end, not following. */
    rest(up) { vw.follow(); page.frames(1200); hear("wheel", { deltaY: -up }); page.move(-up); page.frames(1200); },
    close() { for (const [name, was] of kept) if (was) Object.defineProperty(globalThis, name, was); else delete globalThis[name]; },
  };
  return page;
}
const unevenRows = () => Array.from({ length: 120 }, (_, i) => 900 + (i * 377) % 2300);

// #s1432: a column that narrows while a smooth step is on its way. The step's place moves far down and the rows
// around it are mounted; the step went on over nothing at all, or to a row it met on the way.
{
  const said = [];
  for (const [where, index, line] of [["the end", 119, 160], ["a row", 115, 20]]) for (const wait of [0, 80, 200]) {
    const page = madeUpPage({ chars: unevenRows() });
    try {
      page.rest(900);
      page.vw.jumpTo({ index, top: line }, { smooth: true, intent: true });
      const bare = page.frames(wait);
      if (!page.flying) said.push(`the step to ${where} was over before ${wait}ms`);
      page.widen(500);
      bare.push(...page.frames(1500));
      const what = `the column narrows ${wait}ms into a step to ${where}`, none = bare.filter(px => px > 0);
      if (none.length) said.push(`${what}: ${none.length} frames with up to ${Math.max(...none)}px of the view bare`);
      const there = where === "the end" ? page.vw.following && page.at === page.end : page.place(index) === line;
      if (!there) said.push(`${what}: it rests ${Math.round(page.end - page.at)}px above the end, its row at ${page.place(index)}`);
    } finally { page.close(); }
  }
  assert.deepEqual(said, [], "a step the column narrows under ends at its place, with rows in view at every frame (#s1432)");
  // A row in view that grows under a step up leaves the step's place where it was, and none of its rows in view.
  const grown = madeUpPage({ chars: unevenRows() });
  try {
    grown.rest(100);
    grown.vw.jumpTo({ index: 112, top: 160 }, { smooth: true, intent: true });
    grown.frames(80);
    grown.chars[115] += 9000;
    const bare = grown.frames(1500).filter(px => px > 0);
    assert.deepEqual([bare, grown.place(112)], [[], 160], "a step whose place stays put as its rows leave the view ends there at once too (#s1432)");
  } finally { grown.close(); }
  // Where the rows are still there the step goes on, smooth, to where its place is now.
  const page = madeUpPage({ chars: unevenRows() });
  try {
    page.rest(900);
    page.vw.jumpTo({ index: 115, top: 20 }, { smooth: true, intent: true });
    page.frames(80);
    page.widen(1300);
    page.frames(48);
    assert.ok(page.flying, "a step whose rows stay mounted as the column widens goes on (#s1432)");
    page.frames(1500);
    assert.equal(page.place(115), 20, "…to its row's line");
  } finally { page.close(); }
  console.log("#s1432 step under a narrowing cases passed");
}

// #s1408, #s1387: a column that widens near the session's end makes the page shorter, and the browser pulls the offset
// onto the new end. What it pulled is none of the reader's move; what they moved from there is.
{
  /** A reader `up` px above the end, the column widens, and they move up by `by` px in the same task: "after" the pull,
   *  as where the page's height is read in between, or "before" it. */
  const play = (up, by, order, { finger = false, input = true, to = 1300, atOnce = false, then = () => {} } = {}) => {
    const page = madeUpPage({ chars: unevenRows(), options: finger ? { touchGlide: true } : {} });
    try {
      page.rest(up);
      const touch = y => { const one = { identifier: 1, clientX: 0, clientY: y, target: {} }; return { touches: [one], changedTouches: [one] }; };
      const move = () => {
        if (input && finger) { page.hear("touchstart", touch(300)); page.hear("touchmove", touch(300 + by)); }
        else if (input) page.hear("wheel", { deltaY: -by });
        page.move(-by);
      };
      const row = [...Array(120).keys()].find(i => page.place(i) >= 100), high = page.end;
      if (order === "before") move();
      page.widen(to);
      if (order === "after") { page.layOut(); move(); }
      if (atOnce) page.relaid();
      const lost = Math.round(high - page.end);
      page.frames(48);
      const settled = then(page, row);
      page.frames(1200);
      return { lost, settled, row: page.place(row), up: Math.round(page.end - page.at), follows: page.vw.following, broken: page.vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally { page.close(); }
  };
  const said = [];
  // How far above the end they were, their move, and how much further down their row is than one who made none has it.
  // Held at their row 40 or 200px above the end, they are past the new one by 149 and 30px, which the end takes back.
  for (const [up, by, order, further, how] of [
    [700, 6, "after", 6], [700, 30, "after", 30], [700, 120, "after", 120], [700, 400, "after", 400],
    [200, 6, "after", 0], [200, 120, "after", 90], [40, 6, "after", 0], [40, 120, "after", 0], [40, 400, "after", 251],
    [700, 120, "after", 120, { finger: true }], [200, 120, "after", 90, { finger: true }],
    [700, 120, "before", 0], [200, 120, "before", 0], [40, 6, "before", 0],
    [200, 6, "before", 0, { finger: true }], [40, 6, "before", 0, { finger: true }], [40, 6, "after", 0, { finger: true }],
    // A pixel is the browser's rounding, and a move with no input of theirs is the browser's too, off the end or on it.
    [700, 1, "after", 0], [700, 6, "after", 0, { input: false }], [700, 3, "after", 0, { input: false, to: 860 }], [700, 3, "after", 3, { to: 860 }],
    // The cost: they were never pulled, and are held short of their own move by the 260px the page's end moved past them.
    [700, 400, "before", 140],
  ]) {
    const rest = play(up, 0, "after", { input: false, to: how?.to }), seen = play(up, by, order, how);
    const what = `${how?.finger ? "a finger" : how?.input === false ? "no input, but a move" : "a wheel"} ${by}px up ${order} the ${how?.to ? "narrowing" : "pull"}, from ${up}px above the end`;
    if (!how?.to && rest.lost <= up) said.push(`${what}: the page lost ${rest.lost}px only, and nothing was pulled`);
    if (seen.row === null || Math.abs(seen.row - rest.row - further) > (how?.finger ? 1 : 0)) said.push(`${what}: their row is ${seen.row === null ? "gone" : `${seen.row - rest.row}px further down`}, not ${further}`);
    if (seen.follows) said.push(`${what}: it follows`);
    if (seen.broken.length) said.push(`${what}: broke ${seen.broken}`);
  }
  assert.deepEqual(said, [], "a move up in the task of a widening's pull keeps the reader their row (#s1408)");
  // Whose the end is afterwards. Held at their row, one who moved 6px stands on it, by none of their doing.
  const shrink = (page, row) => { page.chars[row + 1] = 100; page.frames(64); };
  const after = (up, by, then) => { const out = play(up, by, "after", { then }); return [out.up, out.follows, out.settled]; };
  assert.deepEqual(after(200, 6, page => { const on = page.at === page.end; page.hear("wheel", { deltaY: 40 }); return on; }), [0, true, true], "one held on the end by a pull follows once they push down there, though they had moved up after it (#s1408)");
  assert.deepEqual(after(200, 6, shrink).slice(0, 2), [0, false], "…and not by a row that gets shorter as the page settles, in the time of that move (#s1387)");
  assert.deepEqual(play(200, 0, "after", { input: false, atOnce: true, then: page => page.hear("wheel", { deltaY: 40 }) }).follows, true, "…so does one at rest, whose page takes its new layout before the pull's own event comes (#s1387)");
  // A wheel down under way as the column widens, whose scroll goes on after the pull: they asked for no end that near.
  assert.deepEqual(play(700, 0, "after", { then: page => page.move(900) }).follows, false, "a scroll that was under way before the pull starts no following at the end it finds (#s1387)");
  assert.deepEqual(after(700, 120, page => { page.hear("wheel", { deltaY: 900 }); page.move(900); }).slice(0, 2), [0, true], "one off the end after it follows once they scroll down to it (#s1408)");
  // At one width the page still shows where they are: a row below that gets shorter takes nothing of their move.
  const page = madeUpPage({ chars: unevenRows() });
  try {
    page.rest(300);
    page.chars[119] = 100;
    page.layOut();
    const row = page.place(117), lost = page.end === page.at;
    page.hear("wheel", { deltaY: -120 });
    page.move(-120);
    page.frames(1200);
    assert.deepEqual([lost, page.place(117) - row], [true, 120], "a move after a pull on a page not laid out anew counts whole (#s1408)");
  } finally { page.close(); }
  console.log("#s1408 move after a pull cases passed");
}

// #s1415: a finger that drags while a smooth step is on its way ends the step where it is, as a wheel does (#s1411), but
// not where the browser loses a write under a finger, WebKit's. Played on the page's own inputs, in Chrome's order.
{
  const agents = {
    android: "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Mobile Safari/537.36",
    "Safari on an iPhone": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
    "Chrome on an iPhone": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/153.0.0.0 Mobile/15E148 Safari/604.1",
    "Safari on an iPad": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Safari/605.1.15",
    "the app's web view": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)",
  };
  /** A reader `up` px above the end, a step to a row or to the end, and a finger that lands `wait` ms into it and goes
   *  through `moves` ([x, y] from where it landed, a frame apart). While the browser's animation runs, what the finger
   *  moves is lost, as in Chrome. Answers what the engine wrote from the landing on, and where that left the reader. */
  const play = ({ agent = "android", up = 900, to = { index: 115, top: 20 }, wait = 80, moves = [[0, 40], [0, 60], [0, 80], [0, 100], [0, 120]], options = { touchGlide: true }, box = null, press = {}, second = null, before = () => {}, during = () => {} } = {}) => {
    const was = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    Object.defineProperty(globalThis, "navigator", { value: { userAgent: agents[agent], maxTouchPoints: 5 }, configurable: true });
    const page = madeUpPage({ chars: unevenRows(), options });
    try {
      const { vw } = page, { frame } = vw, writes = [], { stopScroll, scrollTo } = frame;
      page.rest(up);
      if (box) { globalThis.getComputedStyle = el => ({ marginTop: "0px", marginBottom: "0px", overflowY: el === box ? "auto" : "visible" }); box.contains = el => el === box; }
      const lifted = [], target = Object.assign(box || {}, { addEventListener: (type, fn) => { if (type === "touchend") lifted.push(fn); } });
      const step = () => vw.jumpTo(to, { smooth: true, intent: true });
      if (to && wait !== null) { step(); page.frames(wait); }
      before(page, step);
      frame.stopScroll = () => { const at = stopScroll(); writes.push({ stop: at, glide: vw.touchGlide }); return at; };
      frame.scrollTo = (y, smooth) => { writes.push({ to: y, smooth }); scrollTo(y, smooth); };
      const touch = (x, y, identifier = 1) => ({ identifier, target, clientX: 100 + x, clientY: 300 + y });
      const fingers = (x, y, n) => Array.from({ length: n }, (_, i) => touch(x, i ? -y - 80 : y, i + 1));
      const hear = (type, touches) => page.hear(type, { target, touches, changedTouches: touches.slice(-1) });
      const start = page.at;
      page.hear("pointerdown", { target, pointerType: "touch", ...press });
      hear("touchstart", fingers(0, 0, 1));
      const seen = [];
      let last = 0, n = 1;
      moves.forEach(([x, y], i) => {
        during(page, step, i);
        if (second && i === second[0]) { n = 2; page.hear("pointerdown", { target, pointerType: "touch" }); hear("touchstart", fingers(x, last, 2)); }
        if (second && i === second[1]) n = 1;
        page.hear("pointermove", { target, pointerType: "touch", buttons: 1 });
        hear("touchmove", fingers(x, y, n));
        // Chrome moves the page once the page has heard the finger, unless the animation runs.
        if (!page.flying && n === 1) page.move(last - y);
        last = y;
        page.frame();
        seen.push(page.at);
      });
      lifted.forEach(fn => fn({ touches: [] }));
      const follows = vw.following, met = page.at;
      page.frames(1500);
      return { start, met, writes, follows, then: vw.following, at: page.at, end: page.end, row: to && page.place(to.index), top: to && to.top, losesWrites: vw.losesWrites, seen, broken: vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally {
      page.close();
      if (was) Object.defineProperty(globalThis, "navigator", was); else delete globalThis.navigator;
    }
  };
  const said = [], stops = out => out.writes.filter(one => "stop" in one), other = [[0, -40], [0, -60], [0, -80], [0, -100], [0, -120]];
  const end = { index: 119, top: 160 };
  for (const [where, how] of [["a row", {}], ["the end", { to: end }]]) for (const wait of [16, 80, 200]) for (const [way, moves] of [["down", undefined], ["up", other]]) {
    const out = play({ ...how, wait, moves }), what = `a finger ${way} the glass ${wait}ms into a step to ${where}`;
    if (!out.losesWrites) said.push(`${what}: setup: a touch screen's Chrome`);
    if (stops(out).length !== 1) said.push(`${what}: ${stops(out).length} stops`);
    else if (stops(out)[0].glide) said.push(`${what}: it stopped after the glide had begun`);
    else {
      // The same finger with no step under it moves the view by its own 120px: so it does from where the step stopped.
      const from = stops(out)[0].stop, own = way === "down" ? -120 : 120;
      if (Math.abs(out.met - from - own) > 1) said.push(`${what}: stopped at ${Math.round(from)}, and the finger's ${own}px left it ${Math.round(out.met - from)}px from there`);
      if (Math.abs(out.at - out.met) > 1) said.push(`${what}: once the finger had lifted it went on by ${Math.round(out.at - out.met)}px`);
    }
    if (out.follows || out.then) said.push(`${what}: it follows`);
    if (out.broken.length) said.push(`${what}: broke ${out.broken}`);
  }
  assert.deepEqual(said, [], "a finger that drags under a step ends it where it is, once, and the view goes with the finger (#s1415)");
  // WebKit loses a write under a finger: there nothing is written, and the step runs on to its place as it did.
  for (const agent of Object.keys(agents).filter(name => name !== "android")) for (const wait of [16, 80, 200]) for (const moves of [undefined, other]) {
    const out = play({ agent, wait, moves });
    assert.deepEqual([out.losesWrites, out.writes], [true, []], `in ${agent} a finger that drags ${wait}ms into a step makes the engine write nothing (#s1415)`);
  }
  // What leaves the step alone. Each finger's writes, and whether the step reached its row's line.
  const flat = n => Array.from({ length: n }, () => [0, 0]), many = n => Array.from({ length: n }, (_, i) => [0, (i + 1) * 10]);
  const boxed = (above, below) => ({ scrollTop: above, clientHeight: 100, scrollHeight: 100 + above + below });
  for (const [say, how] of [
    ["is laid down and lifted", { moves: [] }],
    ["rests till the step is over", { moves: flat(40) }],
    ["trembles", { moves: [[0, 5], [3, 8], [0, -8], [-8, 2]] }],
    ["goes sideways", { moves: [[20, 5], [40, 10], [60, 12]] }],
    ["goes as far sideways as down", { moves: [[20, 20], [40, 40], [60, 60]] }],
    ["goes sideways first, then down", { moves: [[40, 5], [40, 60], [40, 120]] }],
    ["is over what the page doesn't scroll", { options: { touchGlide: () => false } }],
    ["goes up over a box with more below", { box: boxed(0, 300), moves: other }],
    ["goes down over a box with more above", { box: boxed(300, 0) }],
    ["is one of two", { second: [0, 99] }],
    ["is one of two once it has trembled", { moves: [[0, 5], [0, 40], [0, 80]], second: [1, 99] }],
    ["drags on when the second has lifted", { second: [0, 2] }],
    ["is on a page that asks for no glide, so that knows no WebKit", { options: {} }],
    ["drags once the step has come to its place", { moves: [...flat(40), ...many(4)] }],
    ["drags with no step under it", { wait: null }],
    ["holds the scrollbar's thumb", { press: { thumb: true } }],
    ["drags once a key has met the step", { moves: [...flat(2), ...many(4)], during: (page, step, i) => { if (i === 1) page.hear("keydown", { key: "PageUp" }); } }],
    ["drags once a wheel has ended the step", { moves: [...flat(2), ...many(4)], during: (page, step, i) => { if (i === 1) page.vw.frame.scrollTo(page.at), page.hear("wheel", { deltaY: -40 }); } }],
    ["drags once a jump has put the view elsewhere under it", { moves: [...flat(2), ...many(4)], during: (page, step, i) => { if (i === 1) page.vw.jumpTo({ index: 80, top: 20 }); } }],
  ]) assert.deepEqual(stops(play(how)), [], `a finger that ${say} ends no step, and writes nothing (#s1415)`);
  // …and those that make the page no move of its own leave the reader at the step's place.
  for (const how of [{ moves: [] }, { moves: flat(40) }, { moves: [[0, 5], [0, 0]] }]) { const out = play(how); assert.equal(out.row, out.top, "a step with a finger laid on it comes to its place (#s1415)"); }
  // A box at its end hands the finger on to the page, so that finger's drag is the page's.
  assert.equal(stops(play({ box: boxed(300, 0), moves: other })).length, 1, "a finger over a box that has no more that way ends the step (#s1415)");
  // …and one whose first pixels bring the box to its end stays the box's, as a push does (#s1433).
  { const box = boxed(5, 300); assert.deepEqual(stops(play({ box, moves: [[0, 6], [0, 40], [0, 80]], during: (page, step, i) => { if (i === 1) box.scrollTop = 0; } })), [], "a finger that begins in a box is the box's, past its end too (#s1415)"); }
  // A tap in a step is over with it: the next finger finds no step, wherever the view has gone by then.
  assert.deepEqual(stops(play({ before: page => {
    const one = { identifier: 1, target: {}, clientX: 0, clientY: 0 };
    page.hear("pointerdown", { pointerType: "touch" });
    page.hear("touchstart", { touches: [one], changedTouches: [one] });
    page.frames(1500);
    page.move(-300);
    page.frames(600);
  } })), [], "a finger after one that tapped in a step has none to end (#s1415)");
  // One write in a gesture, however long it is and whatever comes in it.
  assert.equal(stops(play({ moves: many(30) })).length, 1, "a long drag stops the step once (#s1415)");
  assert.equal(stops(play({ moves: many(30), during: (page, step, i) => { if (i === 10) step(); } })).length, 1, "…and leaves a step asked for in it alone");
  assert.equal(stops(play({ wait: null, moves: [...flat(6), ...many(4)], during: (page, step, i) => { if (i === 3) step(); } })).length, 1, "a finger that rested as the step was asked for ends it once it drags (#s1415)");
  assert.equal(stops(play({ moves: [[0, 6], ...many(4)] })).length, 1, "a finger that trembles first ends it at the move that asks (#s1415)");
  // The stop is the engine's own: where it left the offset is what the reader's next move is read against, and the event
  // that reports it moves no one. A step to the end took following; stopped short of it there is none to keep.
  {
    const page = madeUpPage({ chars: unevenRows(), options: { touchGlide: true } });
    try {
      const { vw } = page, finger = y => { const one = { identifier: 1, target: {}, clientX: 0, clientY: y }; return { touches: [one], changedTouches: [one] }; };
      page.rest(900);
      vw.jumpTo(end, { smooth: true, intent: true });
      const asked = vw.following;
      page.frames(80);
      page.hear("touchstart", finger(300));
      // The animation goes on in the compositor: the offset moves before its scroll event comes.
      page.move(70);
      const at = page.at;
      vw.position = null;
      vw.following = true;
      page.hear("touchmove", finger(260));
      assert.deepEqual([asked, page.flying, vw.inFlight(), vw.topSeen, vw.following], [true, false, false, at, false], "the stop's offset is the engine's belief, the write is let go of, and following with it (#s1415)");
      vw.position = null;
      const moved = vw.lastMovedInput;
      page.hear("scroll");
      assert.deepEqual([vw.lastMovedInput, vw.following], [moved, false], "…so the scroll event that reports it is no move of the reader's (#s1415)");
    } finally { page.close(); }
  }
  console.log("#s1415 finger under a step cases passed");
}

// #s1455: in Chrome the write that ends a smooth step has the step's next frame added to it, and that frame's event is
// no move of the reader's. WebKit's flick sends such events of its own, and there nothing is written for one.
{
  const agents = {
    Chrome: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36",
    "Safari on an iPhone": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
    "Safari on a Mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Safari/605.1.15",
  };
  /** A step to row 115 from `up` px above the session's end, ended at its place by a column that narrows 80ms into it:
   *  how many times the place was written again (`back`), and where the row was soon after and at rest.
   *  `then` runs once the step has ended, before the frame that tells of it. */
  const play = ({ agent = "Chrome", up = 900, runsOver = true, options = { touchGlide: true }, then = () => {} } = {}) => {
    const was = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    Object.defineProperty(globalThis, "navigator", { value: { userAgent: agents[agent] }, configurable: true });
    const page = madeUpPage({ chars: unevenRows(), runsOver, options });
    try {
      page.rest(up);
      page.vw.jumpTo({ index: 115, top: 20 }, { smooth: true, intent: true });
      page.frames(80);
      page.widen(500);
      for (let n = 0; page.flying && n < 5; n++) page.frame();
      const writes = [], { frame } = page.vw, { scrollTo } = frame, at = page.at;
      frame.scrollTo = (y, smooth) => { writes.push(y); scrollTo(y, smooth); };
      then(page);
      page.frame();
      const back = writes.filter(y => Math.abs(y - at) <= 1).length;
      page.frames(16);
      const soon = page.place(115);
      page.frames(1500);
      return { back, soon, row: page.place(115), held: !!(page.vw.position && page.vw.position.commanded), broken: page.vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally {
      page.close();
      if (was) Object.defineProperty(globalThis, "navigator", was); else delete globalThis.navigator;
    }
  };
  for (const up of [700, 900, 1300, 1900]) {
    const out = play({ up });
    assert.deepEqual([out.back, out.row, out.held, out.broken], [1, 20, true, []], `a step ended ${up}px above the end is put back on its line, once (#s1455)`);
  }
  assert.deepEqual([play({ runsOver: false }).back, play({ runsOver: false }).row], [0, 20], "a step the browser ends where it was told to is written once (#s1455)");
  // The reader's own move, the other way or further than the step had to go, or after an input of theirs, is theirs.
  for (const [what, by] of [["the other way", 40], ["further than the step went", -1500]]) {
    const out = play({ runsOver: false, then: page => page.move(by) });
    assert.deepEqual([out.held, out.soon], [false, 20 - by], `a move ${what} is the reader's (#s1455)`);
  }
  const wheeled = play({ runsOver: false, then: page => { page.hear("wheel", { deltaY: 40 }); page.move(40); } });
  assert.deepEqual([wheeled.held, wheeled.soon], [false, -20], "a wheel the way the step went is the reader's (#s1455)");
  // A second change in the same frame places it again before any event has told of the first write: the frame is still to come.
  for (const up of [700, 900, 1300]) {
    const out = play({ up, then: page => { page.widen(700); page.relaid(); } });
    assert.deepEqual([out.row, out.held, out.broken], [20, true, []], `a step ended ${up}px above the end and placed twice in one frame rests on its line (#s1455)`);
  }
  // Once: the event after the one that was put back is the reader's too.
  const twice = play({ then: page => { page.frame(); page.move(30); } });
  assert.deepEqual([twice.held, twice.soon], [false, -10], "what comes after it is the reader's (#s1455)");
  const heard = play({ runsOver: false, then: page => { page.frame(); page.move(30); } });
  assert.deepEqual([heard.held, heard.soon], [false, -10], "…and so is one after the write's own event (#s1455)");
  for (const agent of ["Safari on an iPhone", "Safari on a Mac"]) for (const options of [{ touchGlide: true }, {}]) {
    const out = play({ agent, options });
    assert.deepEqual([out.back, out.held], [0, false], `${agent}${options.touchGlide ? "" : ", on a page with no glide of its own"}: the place isn't written again on an event a flick may have sent (#s1455)`);
  }
  // A row above that grows as the step nears the end leaves its place where no row is, in a measure, which chooses no window.
  const page = madeUpPage({ chars: unevenRows() });
  try {
    page.rest(2268);
    page.vw.jumpTo({ index: 119, top: 160 }, { smooth: true, intent: true });
    page.frames(320);
    page.chars[112] += 300;
    const bare = page.frames(1500);
    assert.deepEqual([bare[bare.length - 1], page.vw.following], [0, true], "a step that ends where no row is has them mounted there (#s1455)");
  } finally { page.close(); }
  console.log("#s1455 step that runs over cases passed");

  // #s1465: a step sent on to a new place while it glides. The browser draws one more frame of the first way, then goes the
  // new one from there; where the view is at the new place already it goes nowhere, and that frame is what stays.
  /** A step to row 115, `ms` on its way, sent on to a place `by` px further than where the view is (below zero: back). */
  const sentOn = ({ agent = "Chrome", ms = 160, by = 0, runsOver = true, then = () => {} } = {}) => {
    const was = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    Object.defineProperty(globalThis, "navigator", { value: { userAgent: agents[agent] }, configurable: true });
    const page = madeUpPage({ chars: unevenRows(), runsOver, options: { touchGlide: true } });
    try {
      page.rest(1300);
      page.vw.jumpTo({ index: 115, top: 20 }, { smooth: true, intent: true });
      page.frames(ms);
      assert.ok(page.flying, "the premise: the step is on its way");
      const line = page.place(115) - by, asked = [], { frame } = page.vw, { scrollTo } = frame;
      frame.scrollTo = (y, smooth) => { asked.push(!!smooth); scrollTo(y, smooth); };
      page.vw.jumpTo({ index: 115, top: line }, { smooth: true, intent: true });
      then(page, line);
      page.frames(32);
      const soon = page.place(115) - line, held = !!(page.vw.position && page.vw.position.commanded);
      page.frames(1500);
      return { off: page.place(115) - line, soon, held, asked, broken: page.vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally {
      page.close();
      if (was) Object.defineProperty(globalThis, "navigator", was); else delete globalThis.navigator;
    }
  };
  for (const ms of [80, 160, 240, 320, 368]) {
    const out = sentOn({ ms });
    assert.deepEqual([out.off, out.held, out.asked, out.broken], [0, true, [false, false], []], `a step sent on ${ms}ms on its way to where the view is rests there (#s1465)`);
    for (const by of [-200, -40, -5, 5, 40]) {
      const sent = sentOn({ ms, by });
      assert.deepEqual([sent.off, sent.held, sent.asked, sent.broken], [0, true, [true], []], `a step sent on ${ms}ms on its way to ${by}px from where the view is keeps its landing, and is written once (#s1465)`);
      // Its place moves once more on the new way: the landing is the engine's still, so it follows.
      const moved = sentOn({ ms, by, then: page => { page.frames(48); page.chars[113] += 300; } });
      assert.deepEqual([Math.abs(moved.off) <= 1, moved.held, moved.broken], [true, true, []], `…and rests on its line when a row above grows after that (#s1465): ${moved.off}`);
    }
    // Sent on twice before any event: the frame to come is still the first way's.
    for (const [first, last] of [[-40, 0], [5, 0], [-40, -45]]) {
      const twice = sentOn({ ms, by: first, then: (page, line) => page.vw.jumpTo({ index: 115, top: line + first - last }, { smooth: true, intent: true }) });
      assert.deepEqual([twice.off, twice.held, twice.broken], [first - last, true, []], `a step sent on twice in one frame rests on the last line (#s1465): ${first}, ${last}`);
    }
  }
  // What the first way can't have drawn is the reader's: a move the other way, one further than it had to go, and one after it.
  for (const [what, by, then] of [
    ["the other way", 5, page => { page.vw.frame.stopScroll(); page.move(-60); }],
    ["further than the step went", -40, page => { page.vw.frame.stopScroll(); page.move(1500); }],
    ["after that frame", -200, page => { page.frame(); page.vw.frame.stopScroll(); page.move(60); }],
  ]) assert.equal(sentOn({ by, runsOver: false, then }).held, false, `a move ${what} is the reader's (#s1465)`);
  const turned = sentOn({ then: page => { page.hear("wheel", { deltaY: 40 }); page.move(40); } });
  assert.equal(turned.held, false, "a wheel right after it is the reader's (#s1465)");
  // `j`, and `k` before the view has moved: the head asked for stands on its line, and the glide to the other is ended.
  for (const ms of [0, 16, 64]) {
    const page = madeUpPage({ chars: unevenRows(), runsOver: true, options: { touchGlide: true } });
    try {
      page.rest(1300);
      page.vw.jumpTo({ index: 112, top: 160 }, { intent: true });
      page.frames(600);
      page.vw.jumpTo({ index: 115, top: 160 }, { smooth: true, intent: true });
      page.frames(ms);
      page.hear("keydown", { key: "k" });
      page.vw.jumpTo({ index: 112, top: 160 }, { smooth: true, intent: true });
      page.frames(1500);
      assert.deepEqual([page.place(112), page.vw.violations.length], [160, 0], `a step turned round ${ms}ms on its way is back on its line (#s1465)`);
    } finally { page.close(); }
  }
  for (const agent of ["Safari on an iPhone", "Safari on a Mac"]) for (const by of [0, -40]) {
    const out = sentOn({ agent, by });
    assert.deepEqual([out.asked, out.held], [by ? [true] : [], false], `${agent}: nothing is written but the step that is sent on, and not that where the view is at its place (#s1465)`);
  }
  console.log("#s1465 step sent on cases passed");
}

// #s1456: a smooth step to a row the window round the view doesn't reach. The window was mounted round the row, the view
// had none, and the one mounted for the view took the row out again: the page moved by nothing.
{
  const agents = {
    Chrome: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36",
    "Safari on an iPhone": "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Mobile/15E148 Safari/604.1",
    "Safari on a Mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Safari/605.1.15",
  };
  /** A step from `up` px above the session's end to row `index`: whether it glides, the frames with some of the view bare,
   *  where its row rests, and what was written as it was asked for and `later`. `first`: another step before it, and how
   *  long that one had when the key for this one came. */
  const step = (index, { agent = "Chrome", up = 6000, finger = false, runsOver = false, first = null } = {}) => {
    const was = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    Object.defineProperty(globalThis, "navigator", { value: { userAgent: agents[agent] }, configurable: true });
    const page = madeUpPage({ chars: unevenRows(), runsOver, options: { touchGlide: true } });
    try {
      const { vw } = page, { frame } = vw, { scrollTo } = frame, writes = [];
      page.rest(up);
      if (finger) {
        const touch = y => { const one = { identifier: 1, clientX: 0, clientY: y, target: {} }; return { touches: [one], changedTouches: [one] }; };
        page.hear("touchstart", touch(300)); page.hear("touchmove", touch(280)); page.move(20); page.frame();
      }
      if (first) {
        vw.jumpTo({ index: first.index, top: 160 }, { smooth: true, intent: true });
        page.frames(first.ms);
        assert.ok(page.flying, "the premise: the first step is on its way");
        page.hear("keydown", { key: "k" });
      }
      frame.scrollTo = (y, smooth) => { writes.push(smooth ? "glides" : "at once"); scrollTo(y, smooth); };
      vw.jumpTo({ index, top: 160 }, { smooth: true, intent: true });
      const asked = writes.length, glides = page.flying, bare = page.frames(1500).filter(px => px > 0).length;
      return { glides, bare, row: page.place(index), asked, later: writes.length - asked, held: !!(vw.position && vw.position.commanded), over: !vw.sent, broken: vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally {
      page.close();
      if (was) Object.defineProperty(globalThis, "navigator", was); else delete globalThis.navigator;
    }
  };
  // Nobody's hand is on the view here, and rows measured for the first time may have their row put back on its line.
  const rest = index => { const { later, ...out } = step(index); return out; };
  for (const index of [60, 85, 94, 108, 112, 116]) assert.deepEqual(rest(index), { glides: false, bare: 0, row: 160, asked: 1, held: true, over: true, broken: [] }, `a step to row ${index}, out of the window's reach, is there at once (#s1456)`);
  // Within its reach a step glides as it did.
  for (const index of [96, 98, 104, 106]) assert.deepEqual(rest(index), { glides: true, bare: 0, row: 160, asked: 1, held: true, over: true, broken: [] }, `a step to row ${index}, within the window's reach, glides (#s1456)`);
  const edge = step(98, { up: 9000 });
  assert.deepEqual([edge.glides, edge.row], [true, 160], "…so does one to a row at the edge of it, though the window round that row leaves the view bare (#s1456)");
  // Under a finger or after one, in WebKit too, such a step is one write, as it was when it glided, and none follows it.
  for (const agent of ["Safari on an iPhone", "Safari on a Mac", "Chrome"]) for (const index of [60, 98, 112]) {
    const out = step(index, { agent, finger: true });
    assert.deepEqual([out.asked, out.later, out.row], [1, 0, 160], `${agent}, a finger on the view: the step to row ${index} is written once (#s1456)`);
  }
  // A key makes the engine forget the step on its way, and the browser goes on with it: its next frame is added to the
  // write that ends it, and is no move of the reader's (#s1455).
  for (const ms of [32, 80, 160, 240]) {
    const out = step(70, { runsOver: true, first: { index: 98, ms } });
    assert.deepEqual([out.row, out.held], [160, true], `a step that is there at once, ${ms}ms into another, rests on its line (#s1456)`);
  }
  console.log("#s1456 step out of reach cases passed");

  // Past the last head mounted: the next row that has one is brought in, and the head stands on the line at once.
  const beyond = (by, { up = 14000, heads = () => [30], has, skipAt = () => false, unloaded = () => false, then = () => {}, first = null } = {}) => {
    let far = false; // No row that is mounted is one of a turn that isn't loaded.
    const page = madeUpPage({ chars: unevenRows(), heads, has, unloaded: i => far && unloaded(i), runsOver: !!first, options: { touchGlide: true, skipAt } });
    try {
      const { vw } = page, { frame } = vw, { scrollTo } = frame;
      if (up) page.rest(up); else { vw.follow(); page.frames(1200); }
      if (first) { vw.jumpTo({ index: first(vw), top: 160 }, { smooth: true, intent: true }); page.frames(80); assert.ok(page.flying && vw.travels(), "the premise: a step is on its way"); page.hear("keydown", { key: "j" }); assert.ok(vw.travels(), "a key leaves the browser drawing the step, and the engine says so (#s1456)"); }
      const { lo, hi } = vw, from = page.at;
      far = true;
      let writes = 0; frame.scrollTo = (y, smooth) => { writes++; scrollTo(y, smooth); };
      const head = vw.stepBeyond(by, "head", 160), at = head && Math.round(head.getBoundingClientRect().top), moved = page.at !== from;
      assert.equal(vw.travels(), false, "a step past the heads mounted is there at once (#s1456)");
      then(page); page.frames(1500);
      return { lo, hi, head: head && head.of, at, rests: head && page.place(head.of[0]) + heads(head.of[0])[head.of[1]], moved, writes, landed: page.place(by > 0 ? hi : lo - 1), follows: vw.following, broken: vw.violations.map(one => `${one.rule}:${one.cause}`) };
    } finally { page.close(); }
  };
  const lands = (out, head, what) => assert.deepEqual([out.head, out.at, out.rests, out.follows, out.broken], [head, 160, 160, false, []], `${what} (#s1456)`);
  for (const up of [6000, 9000, 14000]) for (const by of [1, -1]) {
    const next = beyond(by, { up });
    if (by > 0 && next.hi === 120) { assert.deepEqual([next.head, next.moved, next.writes], [null, false, 0], "with the last row mounted there is none past it (#s1456)"); continue; }
    lands(next, [by > 0 ? next.hi : next.lo - 1, 0], `${by > 0 ? "j" : "k"} past the heads mounted, ${up}px above the end`);
    const two = beyond(by, { up, heads: () => [30, 200, 400] });
    lands(two, [by > 0 ? two.hi : two.lo - 1, by > 0 ? 0 : 2], "a row with several heads is entered by the one nearest");
    const shut = beyond(by, { up, heads: () => [-1, 200, 400, -1] });
    lands(shut, [by > 0 ? shut.hi : shut.lo - 1, by > 0 ? 1 : 2], "a head that doesn't show is passed over");
    const far = beyond(by, { up, heads: i => i % 20 === 5 ? [30] : [] });
    if (by < 0 || far.hi <= 105) lands(far, [by > 0 ? Math.ceil((far.hi - 5) / 20) * 20 + 5 : Math.floor((far.lo - 6) / 20) * 20 + 5, 0], "the next row with a head may be a long way off");
    const hides = beyond(by, { up, skipAt: i => i % 2 === 1 });
    lands(hides, [by > 0 ? Math.ceil(hides.hi / 2) * 2 : Math.floor((hides.lo - 1) / 2) * 2, 0], "a row the page hides is passed over");
    const during = beyond(by, { up, first: vw => vw.lo + 3 });
    lands(during, [by > 0 ? during.hi : during.lo - 1, 0], "one asked for while a step is on its way");
  }
  // No head that way before the session's end, or before a turn that isn't loaded: nothing moves and nothing is written.
  for (const by of [1, -1]) for (const [what, how] of [
    ["with none left", { heads: () => [] }],
    ["with none left but in rows the page hides", { skipAt: i => i < 60 || i > 100 , up: 9000, heads: i => i < 60 || i > 100 ? [30] : [] }],
    ["at a turn that isn't loaded", { up: 9000, heads: i => i < 40 || i > 112 ? [30] : [], unloaded: i => i === 50 || i === 110 }],
  ]) { const out = beyond(by, how); assert.deepEqual([out.head, out.moved, out.writes, out.broken], [null, false, 0, []], `${by > 0 ? "j" : "k"} ${what} moves nothing (#s1456)`); }
  // A page that says a row has a head, and draws none: the view is at that row, with nothing to focus, and one who followed the end no longer does.
  const none = beyond(-1, { up: 0, has: () => true, heads: () => [-1] });
  assert.deepEqual([none.head, none.moved, none.landed, none.follows, none.broken], [null, true, 160, false, []], "a row that shows no head after all is landed on (#s1456)");
  // The reader's own wheel right after it is theirs: nothing takes the view back.
  const left = beyond(1, { then: page => { page.frame(); page.hear("wheel", { deltaY: -300 }); page.move(-300); } });
  assert.deepEqual([left.at, left.rests, left.broken], [160, 460, []], "a wheel right after such a step is kept (#s1456)");
  console.log("#s1456 step past the heads mounted cases passed");
}

// #s1466: a line quoted from another conversation, where the session's own search gave up (#s1450). Its
// server searched none of the turns before the boundary, so a line written in one of them goes to its
// turn. A turn at or after the boundary was searched whole on the page: with no match of its own the
// line goes to the nearest of its kind, as with a search that answered.
{
  const viewSrc = readFileSync(new URL("../../claude-monitor/src/codex-ui/session-view.js", import.meta.url), "utf8");
  const at = viewSrc.indexOf("function landSaid("), source = viewSrc.slice(at, viewSrc.indexOf("\n}\n", at) + 2);
  assert.ok(at >= 0 && source.length > 2, "landSaid is found in the view");
  const make = new Function("turn", "failed", `
    const went = [], records = Array.from({ length: 12 }, (_, i) => ({ kind: i % 2 ? "assistant" : "user" }));
    let saidAsk = { session: "s", ts: 100, who: "agent", at: 0 }, heldTurnJump = null, lastRecordCount = 12, unitsSession = "s";
    const recordState = { session: "s", units: [{}], records, matches: [11], match: -1, landed: null };
    const viewport = { readerLeft: () => false }, recordStore = { head: null }, remoteSearch = { found: { failed } };
    const owedIndex = () => ({ upto: 4, facts: [] }), turnAt = () => turn;
    const jumpOrFetch = index => went.push("turn " + index);
    const landMatch = () => { went.push("match " + recordState.matches[recordState.match]); recordState.landed = 1; };
    ${source}
    landSaid();
    return went;
  `);
  const owed = { from: 2, to: 4 }, held = { from: 4, to: 6 };
  assert.deepEqual([make(owed, true), make(held, true), make(owed, false), make(held, false)],
    [["turn 2"], ["match 11"], ["match 11"], ["match 11"]],
    "only a turn the failed search never reached is gone to by itself (#s1450)");
  console.log("#s1466 landing where the search gave up cases passed");
}
