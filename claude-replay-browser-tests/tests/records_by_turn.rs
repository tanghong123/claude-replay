//! **Records by turn (#s277, `design/slow-links.md` §6, stage 2 of the slow-link work).** A reader
//! over a network reads a long session's earlier turns turn by turn, in the order the view needs
//! them. When the turn index lands, the short "Loading earlier turns" card gives way to the units
//! every earlier turn will make, each a placeholder drawn at its height in the sums; the head is then
//! read in pieces and each piece is filled in where it stands. These cases hold that to the virtual
//! window's invariants (`design/virtual-window-framework.md` §2) with the check mode on: a fill moves
//! no reader, one at or above the reader waits for a still view, a turn tapped while on its way is
//! landed on at once and read first, a link lands on its row once it is here, the panes count the
//! whole session at every point, and a placeholder teaches the estimator nothing.
//!
//! Every page takes stage 2 (a reader across a network since #s277, the desktop since #s769); a case
//! still names it, `?windowed=1`, and queues every read of the head (`queue_the_head`) so it
//! decides when each piece arrives. Searching the earlier turns on the server while the head is out
//! (#s278, stage 3) is here too, and so is what a reader keeps of a long session (#s285). Ports
//! 2770–2779, 2782–2784 for what a reader keeps, 2785–2789 for stage 3, 2790 and 2791, and 2792 for
//! a pull in flight across a start over (#s562; the sandbox holds 2780–2781); 2766 for the Turns
//! pane written by rows, 9441 for a finger's hold (2767 until #s1074, which a scenario has too)
//! and 2795 for writes that change nothing (#s753);
//! 2769 and 2697 for the transcript held under a finger, and 2765 for a pane render the index asks
//! for under one (#s758); 2698 for a fill held under a mouse's wheel and thumb, and 2694 for the
//! pieces that waited going in in one pass (#s769); 2693 for a background read taking small turns
//! together (#s785), and 2692 for a head read by turn that ends (#s789); 2708 for a still phone
//! reader on placeholders as they fill (#s794); 3970 for the session menu's row to the top (#s967).

mod harness;

use harness::{serial, Surface};
use std::time::Duration;

const SID: &str = "5a5a5a5a-0000-4000-8000-000000002770";

/// A phone (or a desktop window) on a session written as `jsonl`, opened tail-first on the stage-2
/// path with the head's reads queued; returns once the tail is drawn.
fn open(
    port: u16,
    case: &str,
    jsonl: &str,
    phone: bool,
    hold_index: bool,
    extra: &str,
) -> (
    harness::Monitor,
    harness::Chrome,
    std::sync::Arc<headless_chrome::Tab>,
    std::path::PathBuf,
) {
    open_with_tasks(port, case, jsonl, phone, hold_index, extra, &[])
}

/// `open`, with the session's task list (`id`, `subject`, `status`).
fn open_with_tasks(
    port: u16,
    case: &str,
    jsonl: &str,
    phone: bool,
    hold_index: bool,
    extra: &str,
    tasks: &[(&str, &str, &str)],
) -> (
    harness::Monitor,
    harness::Chrome,
    std::sync::Arc<headless_chrome::Tab>,
    std::path::PathBuf,
) {
    let base = harness::base(case);
    let stores = harness::Stores::new(&base);
    let path = stores.claude_session(SID, jsonl);
    if !tasks.is_empty() {
        stores.claude_tasks(SID, tasks);
    }
    let m = harness::Monitor::spawn(harness::Kind::V1, port, &base, Some(&stores), true);
    let (browser, tab) = harness::chrome_tab();
    if phone {
        harness::phone(&tab, 390, 844);
    }
    m.pair(&tab);
    harness::queue_the_head(&tab, hold_index);
    // A case's own `tailBudget` or `headPiece` stands (the page reads the first of a name).
    let budget = if extra.contains("tailBudget=") {
        ""
    } else {
        "&tailBudget=8192"
    };
    let piece = if extra.contains("headPiece=") {
        ""
    } else {
        "&headPiece=4096"
    };
    m.open(
        &tab,
        &format!("?ui=app&session={SID}&windowed=1{budget}{piece}{extra}"),
    );
    harness::until(
        &tab,
        "window.__tailFrom != null && !!document.querySelector('.transcript .turn.user')",
        "the tail drawn",
        Duration::from_secs(20),
        STATE,
    );
    (m, browser, tab, path)
}

/// What a case reads of the page: placeholders, the short card, the Turns pane's rows and those
/// still coming, the turn count, the reads held and made, the offset, and the invariants broken.
const STATE: &str = r#"JSON.stringify({
  placeholders: document.querySelectorAll('.transcript .unit-placeholder').length,
  card: !!document.querySelector('.turn.pending-head'),
  rows: document.querySelectorAll('#navigatorTurns .outline-turn-row').length,
  pending: document.querySelectorAll('#navigatorTurns .outline-turn-pending').length,
  count: (document.getElementById('navigatorTurnCount') || {}).textContent,
  held: (window.__heldReads || []).length, reads: (window.__readLog || []).length,
  top: Math.round(document.querySelector('.transcript').scrollTop),
  violations: window.__viewportViolations || []
})"#;

const VIOLATIONS: &str = "JSON.stringify(window.__viewportViolations || [])";

/// Laid out: the index has landed and the placeholders stand where the short card was — the card is
/// gone while the Turns pane still lists turns on their way (a reader at the tail mounts none of the
/// placeholders, which are all above them).
const LAID_OUT: &str = "!document.querySelector('.turn.pending-head') && !!document.querySelector('#navigatorTurns .outline-turn-pending')";

/// Everything is here: no placeholder mounted, no Turns row still coming, no read waiting.
const WHOLE: &str = "!document.querySelector('.transcript .unit-placeholder') && !document.querySelector('#navigatorTurns .outline-turn-pending') && !document.querySelector('.turn.pending-head') && (window.__heldReads || []).length === 0";

fn state(tab: &headless_chrome::Tab) -> serde_json::Value {
    serde_json::from_str(harness::eval(tab, STATE).as_str().unwrap_or("{}")).unwrap_or_default()
}

/// The unit the reader sees whole nearest the top of the transcript: its key and its offset there.
/// What they see begins below the turn bar where one is drawn (#s986: it keeps its space lit or
/// not), so a unit whose top is under the bar is not seen whole. The engine holds no such top: a
/// placeholder straddling the bar's bottom is no anchor (#s291), so its fill moves its top, under
/// the bar, and leaves the unit after it where it was. Read from the transcript's top, that
/// placeholder was taken for the reader's unit and read as moved by its own fill.
const ANCHOR: &str = r#"(function(){
  var s = document.querySelector('.transcript'), top = s.getBoundingClientRect().top;
  var bar = s.querySelector(':scope > .turn-stickybar'), seen = bar && bar.getBoundingClientRect().height > 0 ? Math.max(top, bar.getBoundingClientRect().bottom) : top;
  var els = [].slice.call(document.querySelectorAll('.virtual-window > [data-unit-key]'));
  var e = els.filter(function (e) { var r = e.getBoundingClientRect(); return r.top >= seen - 1 && r.top < top + s.clientHeight / 2; })[0];
  return e ? JSON.stringify({ key: e.dataset.unitKey, top: e.getBoundingClientRect().top - top }) : null;
})()"#;

fn anchor(tab: &headless_chrome::Tab) -> (String, f64) {
    let v: serde_json::Value =
        serde_json::from_str(harness::eval(tab, ANCHOR).as_str().expect("a unit in view")).unwrap();
    (
        v["key"].as_str().unwrap().to_string(),
        v["top"].as_f64().unwrap(),
    )
}

/// Where unit `key` stands now, against the transcript's top, or None when it is not mounted.
fn top_of(tab: &headless_chrome::Tab, key: &str) -> Option<f64> {
    harness::eval(
        tab,
        &format!(
            "(function(){{ var s = document.querySelector('.transcript'); var e = document.querySelector('.virtual-window > [data-unit-key=\"{key}\"]'); return e ? e.getBoundingClientRect().top - s.getBoundingClientRect().top : null; }})()"
        ),
    )
    .as_f64()
}

/// The first placeholder whose top is at or below the transcript's top, and the turn bar's bottom
/// (0 where no bar is drawn), all against the transcript's top.
const FIRST_PLACEHOLDER: &str = r#"(function(){
  var s = document.querySelector('.transcript'), top = s.getBoundingClientRect().top;
  var bar = s.querySelector(':scope > .turn-stickybar'), b = bar ? bar.getBoundingClientRect() : null;
  var e = [].slice.call(document.querySelectorAll('.virtual-window > .unit-placeholder[data-unit-key]')).filter(function (e) { return e.getBoundingClientRect().top >= top - 1; })[0];
  if (!e) return null;
  var r = e.getBoundingClientRect();
  return JSON.stringify({ key: e.dataset.unitKey, top: r.top - top, bottom: r.bottom - top, band: b && b.height > 0 ? b.bottom - top : 0 });
})()"#;

/// #s291's picture, whatever the fonts: the reader moves on until the first placeholder at or below
/// the view's top straddles the turn bar's bottom edge, its top halfway under the bar and the rest
/// in sight. Where the landing and the 400px scroll left one was up to the fonts: on CI's (Chrome
/// 158) and Chrome for Testing 153 a placeholder's top stood 13px down, under the bar, at the head
/// whose group heads stick below the bar (#s1054), and on Chromium 141 8px down on main, so each
/// machine tested a different picture.
fn straddle_the_bar(tab: &headless_chrome::Tab) {
    let read = || -> serde_json::Value {
        serde_json::from_str(
            harness::eval(tab, FIRST_PLACEHOLDER)
                .as_str()
                .expect("a placeholder at or below the view's top"),
        )
        .unwrap()
    };
    let before = read();
    let band = before["band"].as_f64().unwrap();
    assert!(band > 0.0, "the turn bar is drawn: {before}");
    let dy = (before["top"].as_f64().unwrap() - band / 2.0).round() as i64;
    if dy != 0 {
        harness::scroll_by(tab, Surface::AppShell, dy);
        std::thread::sleep(Duration::from_millis(500));
    }
    let now = read();
    assert!(
        now["key"] == before["key"]
            && now["top"].as_f64().unwrap() < band - 1.0
            && now["bottom"].as_f64().unwrap() > band + 1.0,
        "a placeholder straddles the turn bar's bottom: {before} -> {now}"
    );
}

/// Release the head's reads one at a time, letting each settle, until `done` holds.
fn release_until(tab: &headless_chrome::Tab, done: &str, what: &str) {
    let started = std::time::Instant::now();
    loop {
        if harness::eval(tab, done).as_bool() == Some(true) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{what}: {}",
            harness::eval(tab, STATE)
        );
        harness::eval(tab, "window.__release(1)");
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Where turn `n` starts in the log, from the turn index the monitor serves.
fn turn_offset(tab: &headless_chrome::Tab, n: i64) -> i64 {
    harness::eval(
        tab,
        &format!("(async function(){{ var r = await fetch('/turn-index?session={SID}&epoch=1&upto=1000000'); var j = await r.json(); var t = (j.turns || []).filter(function (t) {{ return Number(t.turn) === {n}; }})[0]; return t ? t.o : null; }})()"),
    )
    .as_i64()
    .expect("the turn in the index")
}

fn session(turns: u32) -> String {
    harness::long_session(turns, harness::Shape::default())
}

/// The index lands while the reader is scrolled up inside the tail: the short card gives way to the
/// whole session — every turn in the Turns pane, the count whole — and the turn they were reading
/// stays where it was, within a pixel. A piece of a far turn is filled in without redrawing a single
/// mounted element; then the rest of the head arrives, piece by piece, and the reader is still on
/// their turn, with no invariant broken.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_index_lays_the_session_out_and_no_fill_moves_the_reader() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2770, "by-turn-laid-out", &session(60), false, true, "");
    harness::until(
        &tab,
        "document.querySelector('.turn.pending-head') && window.__heldIndex.length === 1",
        "the short card while the index is held",
        Duration::from_secs(10),
        STATE,
    );
    harness::scroll_by(&tab, Surface::AppShell, -260);
    std::thread::sleep(Duration::from_millis(500));
    let (key, top) = anchor(&tab);
    harness::eval(&tab, "window.__releaseIndex(); 1");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let laid = state(&tab);
    assert_eq!(laid["rows"], 60, "every turn is in the Turns pane: {laid}");
    assert_eq!(laid["count"], "60", "…and counted: {laid}");
    assert!(
        laid["pending"].as_i64().unwrap() > 40,
        "most still coming: {laid}"
    );
    let after = top_of(&tab, &key).expect("the reader's turn is still mounted");
    assert!(
        (after - top).abs() <= 1.0,
        "the reader's turn {key} stays where it was when the placeholders are laid out: {top} → {after}"
    );

    // Release reads until the next one is the session's first turn (read last: the rest goes from the
    // tail backwards), far above the window; then fill it, and nothing mounted is redrawn.
    release_until(
        &tab,
        "window.__heldReads.length === 1 && window.__heldReads[0].from === 0",
        "the first turn's read to be the one waiting",
    );
    std::thread::sleep(Duration::from_millis(400));
    let (key, top) = anchor(&tab);
    harness::eval(&tab, "window.__marked = [].slice.call(document.querySelectorAll('.virtual-window > [data-unit-key]')); window.__marked.forEach(function (e) { e.__mark = 1; }); 1");
    harness::eval(&tab, "window.__release(1)");
    harness::until(
        &tab,
        "!document.querySelector('#navigatorTurns .outline-turn-pending[data-turn-number=\"1\"]')",
        "the first turn filled",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(300));
    let kept = harness::eval(&tab, "window.__marked.filter(function (e) { return e.isConnected; }).length === window.__marked.length");
    assert_eq!(
        kept.as_bool(),
        Some(true),
        "a fill outside the window redraws no mounted element"
    );
    let after = top_of(&tab, &key).expect("still mounted");
    assert!(
        (after - top).abs() <= 0.5,
        "…and moves nothing: {top} → {after}"
    );

    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(400));
    let whole = state(&tab);
    assert_eq!(whole["rows"], 60, "{whole}");
    assert_eq!(whole["pending"], 0, "{whole}");
    assert_eq!(whole["count"], "60", "{whole}");
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// The case above, with the reader's scroll event late, as a lazy tab delivers it (#s431): the
/// reader leaves the end by the wheel, the event is held past the intent window, and the index lands
/// before it arrives. The engine, still following, waits for the event (#s481), and the turn the
/// reader is on stays where it was through the landing: the earlier turns go above it rather than
/// under the offset. When the event comes it says the move was the reader's, and they stay there,
/// no longer following. Before the fix the landing left the offset in pixels, under the
/// placeholders, and the event left the reader on turn 7 of 60.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_reader_whose_scroll_event_is_late_keeps_their_turn_when_the_index_lands() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(
        2791,
        "by-turn-late-event",
        &session(60),
        false,
        true,
        "&trace=viewport",
    );
    harness::until(
        &tab,
        "document.querySelector('.turn.pending-head') && window.__heldIndex.length === 1",
        "the short card while the index is held",
        Duration::from_secs(10),
        STATE,
    );
    let read = "(function(){ var h = window.__viewportHistory.states; var t = (window.__viewportTrace || []).filter(function (e) { return e.t >= (window.__t0 || 0); }); return { following: h.length ? h[h.length - 1].following : null, held: (window.__heldEvents || []).length, scrolls: t.filter(function (e) { return e.event === 'scroll' || e.event === 'scroll:own'; }).length, waits: t.filter(function (e) { return e.event === 'follow:unheard' || e.event === 'unheard:lapsed'; }).map(function (e) { return e.event + (e.verdict ? ':' + e.verdict : ''); }), violations: window.__viewportViolations || [] }; })()";
    // From here the transcript's scroll events are held, to be dispatched again as themselves later.
    harness::eval(
        &tab,
        "(function(){ var s = document.querySelector('.transcript'); window.__t0 = performance.now(); window.__heldEvents = []; window.__hold = function (e) { if (e.target === s) { e.stopImmediatePropagation(); window.__heldEvents.push(e); } }; window.addEventListener('scroll', window.__hold, true); return 'ok'; })()",
    );
    harness::scroll_by(&tab, Surface::AppShell, -260);
    // Past the intent window: the move is no longer the reader's by its input alone.
    std::thread::sleep(Duration::from_millis(500));
    let (key, top) = anchor(&tab);
    let unheard = harness::probe(&tab, read);
    harness::eval(&tab, "window.__releaseIndex(); 1");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // Well inside the wait, which lapses 2 s after the landing and would put the reader back at the
    // end, as if the move had not been theirs.
    std::thread::sleep(Duration::from_millis(250));
    let laid = harness::probe(&tab, read);
    let laid_top = top_of(&tab, &key);
    harness::eval(
        &tab,
        "(function(){ var s = document.querySelector('.transcript'); window.removeEventListener('scroll', window.__hold, true); window.__heldEvents.forEach(function (e) { s.dispatchEvent(e); }); return 'ok'; })()",
    );
    harness::eval(&tab, harness::TWO_FRAMES);
    std::thread::sleep(Duration::from_millis(600));
    let heard = harness::probe(&tab, read);
    let heard_top = top_of(&tab, &key);
    // Whether the browser has sent the scroll event yet varies (a lazy tab may not have); held or
    // not sent, the engine has heard none.
    assert!(
        unheard["scrolls"] == serde_json::json!(0),
        "the engine has not heard the reader leave the end: {unheard}"
    );
    assert!(
        laid["waits"]
            .as_array()
            .is_some_and(|w| w.iter().any(|e| e == "follow:unheard:wait")),
        "the landing met the move unheard and waited for its event: {laid}"
    );
    assert!(
        laid_top.is_some_and(|t| (t - top).abs() <= 1.0),
        "the reader's turn {key} stays where it was as the index lands: {top} → {laid_top:?}, {laid}"
    );
    assert!(
        heard_top.is_some_and(|t| (t - top).abs() <= 1.0)
            && heard["following"] == serde_json::json!(false),
        "once the event comes the reader stays on their turn {key}, no longer following: {top} → {heard_top:?}, {heard}"
    );
    assert_eq!(heard["violations"], serde_json::json!([]), "{heard}");
}

/// A reader at the tail stays at the tail, still following, while the whole head is filled in above
/// them piece by piece (framework I13).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_reader_at_the_tail_stays_there_and_following_through_every_fill() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2771, "by-turn-tail", &session(60), true, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "the open lands at the tail"
    );
    let started = std::time::Instant::now();
    while harness::eval(&tab, WHOLE).as_bool() != Some(true) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the head to arrive: {}",
            harness::eval(&tab, STATE)
        );
        harness::eval(&tab, "window.__release(1)");
        std::thread::sleep(Duration::from_millis(150));
        assert!(
            harness::at_tail(&tab, Surface::AppShell),
            "the reader is at the tail after every fill: {}",
            harness::eval(&tab, STATE)
        );
    }
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// D5 (Hong, #s279): a fill that would redraw a mounted unit at or above the reader waits for a
/// still view. Here the reader sits on the tail's first turn, with the head's last placeholders
/// mounted above it; a piece of them arrives during an iOS glide, and again while a finger rests on
/// the glass. Neither is filled in until the view is still: nothing is written into the glide, and
/// once it lands the reader's turn is where the glide left it. One turn a read (#s785's
/// `spanBytes=1`): the case's next read must be the next turn mounted above the reader, and a read
/// spanning turns takes every one mounted there at once (the next is then off the window, and goes
/// in under the engine's rule; a real finger's press holds it too, #s758, which this synthetic touch
/// does not make).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_fill_at_or_above_the_reader_waits_for_a_still_view() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(
        2772,
        "by-turn-still",
        &session(60),
        true,
        false,
        "&spanBytes=1",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // A fill is a records change naming the run it rewrote: the history keeps each, with its time.
    const FILLS: &str =
        "(window.__viewportHistory.deltas || []).filter(function (d) { return d.to != null; })";
    // Up to the head's edge: the last placeholders mounted above the reader.
    for _ in 0..40 {
        let up = harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'), top = s.getBoundingClientRect().top; return [].slice.call(document.querySelectorAll('.virtual-window > .unit-placeholder')).some(function (e) { return e.getBoundingClientRect().bottom > top - 600; }); })()");
        if up.as_bool() == Some(true) {
            break;
        }
        harness::touch_glide(&tab, -900);
        std::thread::sleep(Duration::from_millis(500));
    }
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a read of the turns above to be waiting",
        Duration::from_secs(10),
        STATE,
    );
    let before = harness::eval(&tab, &format!("{FILLS}.length"))
        .as_i64()
        .unwrap();
    harness::eval(
        &tab,
        "setTimeout(function () { window.__release(1); }, 40); 1",
    );
    let (_, writes) = harness::touch_glide(&tab, -240);
    assert_eq!(writes, 0, "nothing is written into the glide");
    let during = harness::eval(&tab, &format!("{FILLS}.filter(function (d) {{ return d.t >= window.__glideT0 && d.t <= window.__glideT1; }}).length")).as_i64().unwrap();
    assert_eq!(
        during,
        0,
        "no fill above the reader lands during the glide: {}",
        harness::eval(&tab, STATE)
    );
    let (key, top) = anchor(&tab);
    harness::until(
        &tab,
        &format!("{FILLS}.length > {before}"),
        "the fill once the view is still",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(300));
    let after = top_of(&tab, &key).expect("the reader's turn is mounted");
    assert!(
        (after - top).abs() <= 1.0,
        "the reader's turn holds through the fill: {top} → {after}"
    );

    // A finger at rest on the glass holds the next one too, until it lifts.
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "another read waiting",
        Duration::from_secs(10),
        STATE,
    );
    let before = harness::eval(
        &tab,
        &format!("window.__beforeT = performance.now(); {FILLS}.length"),
    )
    .as_i64()
    .unwrap();
    harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'); var t = new Touch({ identifier: 2, target: s, clientX: 200, clientY: 400 }); window.__fingerT0 = performance.now(); s.dispatchEvent(new TouchEvent('touchstart', { touches: [t], targetTouches: [t], changedTouches: [t], bubbles: true })); window.__finger = t; window.__release(1); return 1; })()");
    std::thread::sleep(Duration::from_millis(1500));
    let held = harness::eval(&tab, &format!("{FILLS}.length"))
        .as_i64()
        .unwrap();
    // What a failure needs: each fill since `before` (its time, its run), when `before` was read and
    // when the finger went down.
    let fills_since = harness::eval(&tab, &format!("JSON.stringify({{ before: Math.round(window.__beforeT), finger: Math.round(window.__fingerT0), fills: {FILLS}.slice(Math.max(0, {before} - 1)).map(function (d) {{ return [Math.round(d.t), d.from, d.to]; }}) }})"));
    harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'), t = window.__finger; s.dispatchEvent(new TouchEvent('touchend', { touches: [], targetTouches: [], changedTouches: [t], bubbles: true })); return 1; })()");
    harness::until(
        &tab,
        &format!("{FILLS}.length > {before}"),
        "the fill once the finger lifts",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        held, before,
        "nothing above the reader is filled while a finger is down: {fills_since}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s769, D3's second half: the desktop reads by turn too, and a mouse moves the view two ways a
/// finger does not. A fill that would redraw a unit mounted at or above the reader waits through a
/// WHEEL run (each event the reader's input, each step a scroll) and while the scrollbar THUMB is
/// held (the engine's `dragging`: it writes nothing under a drag, I14), and lands once the view is
/// still, the reader's turn where the wheel or the drag left it. A desktop window, not a phone: no
/// glide, no finger.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_fill_at_or_above_a_mouse_reader_waits_for_the_wheel_and_the_thumb() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2698, "by-turn-mouse", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    const FILLS: &str =
        "(window.__viewportHistory.deltas || []).filter(function (d) { return d.to != null; })";
    // When the read let in last (`__relFrom`) had its reply whole, from the page's resource timing:
    // each half holds only if its piece arrived while the wheel turned or the thumb was held.
    const ARRIVED: &str = "(function(){ var t = -1; performance.getEntriesByType('resource').forEach(function (e) { if (/\\/records\\?/.test(e.name) && new URL(e.name).searchParams.get('from') === String(window.__relFrom)) t = Math.max(t, e.responseEnd); }); return t; })()";
    harness::eval(&tab, "performance.setResourceTimingBufferSize(100000); 1");
    // Up to the head's edge with the wheel: the last placeholders mounted above the reader.
    for _ in 0..40 {
        let up = harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'), top = s.getBoundingClientRect().top; return [].slice.call(document.querySelectorAll('.virtual-window > .unit-placeholder')).some(function (e) { return e.getBoundingClientRect().bottom > top - 600; }); })()");
        if up.as_bool() == Some(true) {
            break;
        }
        harness::scroll_by(&tab, Surface::AppShell, -900);
        std::thread::sleep(Duration::from_millis(500));
    }
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a read of the turns above to be waiting",
        Duration::from_secs(10),
        STATE,
    );

    // A wheel run: 24 steps of 30px up, 50ms apart, the first at once, and the read let in 40ms
    // after it starts, so the run is under way when the piece arrives.
    let before = harness::eval(&tab, &format!("{FILLS}.length"))
        .as_i64()
        .unwrap();
    harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'), n = 0, id = null; window.__relFrom = window.__heldReads[0].from; window.__wheelT1 = null; window.__wheelT0 = performance.now(); function step() { s.dispatchEvent(new WheelEvent('wheel', { deltaY: -30, bubbles: true })); s.scrollTo({ top: Math.max(0, s.scrollTop - 30), behavior: 'instant' }); if (++n >= 24) { clearInterval(id); window.__wheelT1 = performance.now(); } } step(); id = setInterval(step, 50); setTimeout(function () { window.__release(1); }, 40); return 1; })()");
    harness::until(
        &tab,
        "window.__wheelT1 != null",
        "the wheel run over",
        Duration::from_secs(10),
        STATE,
    );
    let arrived = harness::eval(&tab, ARRIVED).as_f64().unwrap_or(-1.0);
    let start = harness::eval(&tab, "window.__wheelT0").as_f64().unwrap();
    let end = harness::eval(&tab, "window.__wheelT1").as_f64().unwrap();
    assert!(
        arrived >= start && arrived < end,
        "the piece arrived while the wheel turned (the case's premise): at {arrived}, the run from {start} to {end}"
    );
    let during = harness::eval(&tab, &format!("{FILLS}.filter(function (d) {{ return d.t >= window.__wheelT0 && d.t <= window.__wheelT1; }}).length")).as_i64().unwrap();
    assert_eq!(
        during,
        0,
        "no fill above the reader lands while the wheel turns: {} (fills at ms into the run: {})",
        harness::eval(&tab, STATE),
        harness::eval(&tab, &format!("JSON.stringify({FILLS}.map(function (d) {{ return Math.round(d.t - window.__wheelT0); }}))"))
    );
    let (key, top) = anchor(&tab);
    harness::until(
        &tab,
        &format!("{FILLS}.length > {before}"),
        "the fill once the wheel stops",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(300));
    let after = top_of(&tab, &key).expect("the reader's turn is mounted");
    assert!(
        (after - top).abs() <= 1.0,
        "the reader's turn holds through the fill after the wheel: {top} → {after}"
    );

    // The thumb held: a press on the transcript's scrollbar, the read let in, nothing filled until
    // the button comes up.
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "another read waiting",
        Duration::from_secs(10),
        STATE,
    );
    let before = harness::eval(&tab, &format!("{FILLS}.length"))
        .as_i64()
        .unwrap();
    harness::eval(&tab, "(function(){ var s = document.querySelector('.transcript'), r = s.getBoundingClientRect(); var x = Math.round(r.left + s.clientWidth - 6), y = Math.round(r.top + 200); s.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, clientX: x, clientY: y, pointerId: 1, buttons: 1, isPrimary: true, pointerType: 'mouse' })); window.__thumbT0 = performance.now(); window.__relFrom = window.__heldReads[0].from; window.__release(1); return 1; })()");
    std::thread::sleep(Duration::from_millis(1500));
    let held = harness::eval(&tab, &format!("{FILLS}.length"))
        .as_i64()
        .unwrap();
    let (key, top) = anchor(&tab);
    let arrived = harness::eval(&tab, ARRIVED).as_f64().unwrap_or(-1.0);
    let pressed = harness::eval(&tab, "window.__thumbT0").as_f64().unwrap();
    assert!(
        arrived >= pressed,
        "the piece arrived while the thumb was held (the case's premise): at {arrived}, pressed at {pressed}: {}",
        harness::eval(&tab, STATE)
    );
    harness::eval(&tab, "window.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, pointerId: 1, isPrimary: true, pointerType: 'mouse' })); 1");
    harness::until(
        &tab,
        &format!("{FILLS}.length > {before}"),
        "the fill once the thumb is let go",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        held, before,
        "nothing above the reader is filled while the thumb is held"
    );
    std::thread::sleep(Duration::from_millis(300));
    let after = top_of(&tab, &key).expect("the reader's turn is mounted");
    assert!(
        (after - top).abs() <= 1.0,
        "the reader's turn holds through the fill after the drag: {top} → {after}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s769: pieces that waited go in together, and what they change beyond their own units (the task
/// and agent targets, the panes, the filter and search) is worked out once for them all. On the
/// desktop the whole head is read behind the reader, and the pieces that waited out the open's own
/// settling (about 260 of a 147 MB session's) each worked out the task targets over every record
/// held: 3.5 s of one task, before the tail drew. Here a finger holds the pieces (#s758) while one,
/// then six, arrive, and the lift lets them in. The task targets are counted by what they scan: a
/// task no turn names is looked for in every task-shaped record held, one regular expression each,
/// so six pieces in one pass cost about what one does, where a pass per piece costs six times it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn pieces_that_waited_go_in_together_and_the_targets_are_worked_out_once() {
    let _serial = serial();
    // Every turn updates another task four times (TaskUpdate, a task record each): records the
    // task targets scan, and never the session's own task.
    let mut jsonl = String::new();
    for i in 0..80u32 {
        let ts = harness::at(&format!("{:02}:00", i % 60));
        jsonl += &harness::user_at(
            &format!(
                "question {i}: {}",
                "lorem ipsum dolor sit amet, consectetur. ".repeat(4)
            ),
            &ts,
        );
        for k in 0..4 {
            let id = format!("u{i}x{k}");
            jsonl += &format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"TaskUpdate\",\"input\":{{\"taskId\":\"7\",\"status\":\"in_progress\"}}}}]}},\"timestamp\":\"{ts}\"}}\n{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":\"Updated task #7 status\"}}]}},\"timestamp\":\"{ts}\"}}\n");
            jsonl += &harness::assistant_at(&format!("step {i}.{k}"), &ts);
        }
    }
    // One turn a read (#s785's `spanBytes=1`): the case counts pieces, each a read it lets in.
    let (_m, _b, tab, _) = open_with_tasks(
        2694,
        "by-turn-one-pass",
        &jsonl,
        true,
        false,
        "&spanBytes=1",
        &[("zz769", "a task no turn names", "pending")],
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    // Count each regular expression built to look for a task by its id (`taskRecordTargets`, the
    // session's one task): one per task-shaped record held, per working out of the targets. A
    // touch's end is kept from making a click, so the pieces go in 400ms after the lift (#s758).
    harness::eval(&tab, "(function(){ window.__scans = 0; window.__regexes = 0; var R = window.RegExp; window.RegExp = new Proxy(R, { construct: function (t, a, n) { window.__regexes++; if (String(a[0]).indexOf('(?:^|[^a-z0-9])#') === 0) window.__scans++; return Reflect.construct(t, a, n); } }); return 1; })()");
    // What a failure needs: how many regular expressions were built in all, the task's or not.
    let why = |tab: &headless_chrome::Tab| harness::eval(tab, "window.__regexes");
    const FILLS: &str =
        "(window.__viewportHistory.deltas || []).filter(function (d) { return d.to != null; })";
    let at = harness::probe(
        &tab,
        "(function(){ var r = document.querySelector('.transcript').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()",
    );
    let point = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    // Let `n` pieces arrive, each read once the one before is in, then say so in `__piecesIn`.
    let let_in = |n: u32| {
        harness::eval(&tab, &format!("(function(){{ var left = {n}; window.__piecesIn = false; var id = setInterval(function () {{ if (!window.__heldReads.length) return; if (left === 0) {{ clearInterval(id); window.__piecesIn = true; return; }} window.__heldReads.shift().go(); left--; }}, 2); return 1; }})()"));
        harness::until(
            &tab,
            "window.__piecesIn === true",
            "the pieces in",
            Duration::from_secs(20),
            STATE,
        );
    };
    // Half the session read first, with no finger down, so what six more pieces add to the records
    // held is small beside what is there.
    let_in(40);
    // Under a finger, let `n` pieces arrive, lift it, and return the scans the pieces' pass made and
    // when each piece went in.
    let pass = |n: u32| -> (i64, Vec<i64>) {
        harness::until(
            &tab,
            "window.__heldReads.length >= 1",
            "a read waiting",
            Duration::from_secs(10),
            STATE,
        );
        std::thread::sleep(Duration::from_millis(600));
        let before = harness::eval(&tab, &format!("{FILLS}.length"))
            .as_i64()
            .unwrap();
        harness::eval(&tab, "window.__scans = 0; addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 1");
        finger(&tab, Some(point));
        let_in(n);
        let held = harness::eval(&tab, &format!("{FILLS}.length"))
            .as_i64()
            .unwrap();
        assert_eq!(
            held,
            before,
            "the pieces wait while the finger is down (the case's premise): {}",
            harness::eval(&tab, STATE)
        );
        finger(&tab, None);
        harness::until(
            &tab,
            &format!("{FILLS}.length > {before}"),
            "the pieces in once the finger lifted",
            Duration::from_secs(10),
            STATE,
        );
        std::thread::sleep(Duration::from_millis(500));
        let times: Vec<i64> = harness::eval(
            &tab,
            &format!("JSON.stringify({FILLS}.slice({before}).map(function (d) {{ return d.t; }}))"),
        )
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
        (
            harness::eval(&tab, "window.__scans").as_i64().unwrap(),
            times,
        )
    };
    let (one, one_times) = pass(1);
    assert!(
        one > 0,
        "a piece going in works out the task targets, scanning the records held: {one} {one_times:?} {}",
        why(&tab)
    );
    let (six, six_times) = pass(6);
    let spread = six_times.iter().max().unwrap_or(&0) - six_times.iter().min().unwrap_or(&0);
    assert!(
        six_times.len() >= 6 && spread < 100,
        "the six pieces went in in one pass (the case's premise): {six_times:?}"
    );
    assert!(
        six < 2 * one,
        "six pieces in one pass work out the task targets once, about what one piece costs: {six} scans against {one} for one piece"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A turn tapped in the Turns pane while it is on its way is landed on at once — its placeholder
/// shows the prompt's label — and read before anything else; it keeps its top where it landed while
/// it fills, and the subtitle and the Turns pane name it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_turn_tapped_on_its_way_lands_at_once_and_is_read_first() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2773, "by-turn-tap", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let o5 = turn_offset(&tab, 5);
    let held = harness::eval(&tab, "window.__heldReads.length")
        .as_i64()
        .unwrap();
    tab.find_element("#navigatorTurns .outline-turn-pending[data-turn-number=\"5\"]")
        .expect("turn 5 is listed while still coming")
        .click()
        .expect("click it");
    std::thread::sleep(Duration::from_millis(400));
    let (key, top) = (
        "user:t5".to_string(),
        top_of(&tab, "user:t5").expect("turn 5's placeholder is mounted where the jump landed"),
    );
    assert!(top < 120.0, "turn 5 is at the top of the view: {top}");
    let label = harness::eval(&tab, "(document.querySelector('.virtual-window > [data-unit-key=\"user:t5\"]') || {}).textContent || ''");
    assert!(
        label.as_str().unwrap_or("").contains("Turn 5"),
        "its placeholder names the turn: {label}"
    );
    // The read asked for before the tap goes; the next is turn 5's.
    if held > 0 {
        harness::eval(&tab, "window.__release(1)");
    }
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a read waiting",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        harness::eval(&tab, "window.__heldReads[0].from").as_i64(),
        Some(o5),
        "turn 5 is read before anything else: {}",
        harness::eval(&tab, "JSON.stringify(window.__readLog)")
    );
    release_until(
        &tab,
        "!document.querySelector('.virtual-window > .unit-placeholder[data-unit-key=\"user:t5\"]')",
        "turn 5's prompt filled",
    );
    std::thread::sleep(Duration::from_millis(400));
    let now = top_of(&tab, &key).expect("turn 5 mounted");
    assert!(
        (now - top).abs() <= 1.0,
        "turn 5 keeps its top while it fills: {top} → {now}"
    );
    let named = harness::eval(&tab, "JSON.stringify([document.getElementById('turnSubtitle').textContent.slice(0, 7), ((document.querySelector('#navigatorTurns .outline-turn-row.current') || {}).dataset || {}).turnNumber])");
    assert_eq!(
        named.as_str(),
        Some("[\"Turn 5 \",\"5\"]"),
        "the subtitle and the Turns pane name it"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s967 (the owner's decision s969): the session menu's row to the top, pressed at the end of a
/// session whose head is out. The session's first unit is still a placeholder, and the press lands
/// on it at once, at the transcript's very top, and lets go of the end; its turn is read first
/// (`jumpOrFetch`). The head then goes in piece by piece around and below the reader, and they are
/// still on the session's first record at the top, the placeholders filled, no invariant broken; a
/// turn appended at the end leaves them there.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_control_to_the_top_lands_on_the_first_record_while_the_head_is_out() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(3970, "by-turn-control-top", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "the open lands at the tail"
    );
    let read = "(function(){ var s = document.querySelector('.transcript'), t = s.getBoundingClientRect().top; var u = document.querySelector('.virtual-window > [data-unit-index=\"0\"]'); return JSON.stringify({ scrollTop: Math.round(s.scrollTop), from: u ? Number(u.dataset.unitFrom) : null, placeholder: u ? u.classList.contains('unit-placeholder') : null, firstTop: u ? Math.round(u.getBoundingClientRect().top - t) : null, following: document.getElementById('jumpToBottom').getAttribute('aria-hidden') === 'true' }); })()";
    let parse = |v: serde_json::Value| -> serde_json::Value {
        serde_json::from_str(v.as_str().unwrap_or("{}")).unwrap_or_default()
    };
    tab.find_element("#sessionTitle")
        .expect("the session's title")
        .click()
        .expect("press it");
    harness::until(
        &tab,
        "document.getElementById('sessionCopyMenu').classList.contains('open')",
        "the session's menu to open",
        Duration::from_secs(5),
        "document.getElementById('sessionCopyMenu').className",
    );
    tab.find_element("#sessionCopyMenu [data-session-top]")
        .expect("the session menu's row to the top")
        .click()
        .expect("press it");
    std::thread::sleep(Duration::from_millis(600));
    let landed = parse(harness::eval(&tab, read));
    assert!(
        landed["scrollTop"].as_i64().is_some_and(|t| t <= 2)
            && landed["from"] == 0
            && landed["firstTop"].as_i64().is_some_and(|t| (0..200).contains(&t))
            && landed["following"] == false,
        "the press lands at once on the session's first unit at the very top, no longer following: \
         {landed}, {}",
        harness::eval(&tab, STATE)
    );
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(600));
    let whole = parse(harness::eval(&tab, read));
    assert!(
        whole["scrollTop"].as_i64().is_some_and(|t| t <= 2)
            && whole["from"] == 0
            && whole["placeholder"] == false
            && whole["firstTop"] == landed["firstTop"]
            && whole["following"] == false,
        "the first record stays at the top while the head fills in: {landed} -> {whole}"
    );
    harness::append(
        &path,
        &harness::user_at("a turn after the move to the top", &harness::now_minus(5)),
    );
    std::thread::sleep(Duration::from_millis(2500));
    let after = parse(harness::eval(&tab, read));
    assert!(
        after["scrollTop"] == whole["scrollTop"]
            && after["firstTop"] == whole["firstTop"]
            && after["following"] == false,
        "a turn appended at the end leaves the reader where they are: {whole} -> {after}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A link to a record nested in a turn still on its way lands on its row, its folds open, once that
/// turn is here — and a link the reader has moved away from before it arrives does not pull them
/// back.
/// The reader moves until a placeholder straddles the turn bar's bottom (`straddle_the_bar`), so
/// what they see is held through #s291's rule on every machine.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_link_into_a_turn_on_its_way_lands_on_its_row_unless_the_reader_moves() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2774, "by-turn-link", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // The record a link names: the first call nested in turn 7's first group of steps.
    let facts = harness::eval(&tab, "(async function(){ var r = await fetch('/turn-index?session=SID&epoch=1&upto=1000000'); var j = await r.json(); return JSON.stringify(j.facts || []); })()".replace("SID", SID).as_str());
    let facts: Vec<serde_json::Value> =
        serde_json::from_str(facts.as_str().unwrap_or("[]")).unwrap_or_default();
    let t7 = facts
        .iter()
        .position(|f| f[1] == "t7")
        .expect("turn 7 in the facts");
    let act = facts[t7..]
        .iter()
        .find(|f| f[0] == "act")
        .expect("a group of steps in turn 7");
    let id: u64 = act[1].as_str().unwrap()[1..].parse().unwrap();
    let nested = format!("b{}", id + 1);
    harness::eval(&tab, &format!("location.hash = '{nested}'; 1"));
    harness::until(&tab, "document.getElementById('toast').textContent.indexOf('Still loading') >= 0 || window.__heldReads.length >= 1", "the link's turn asked for", Duration::from_secs(10), STATE);
    release_until(
        &tab,
        &format!("!!document.querySelector('[data-record-id=\"{nested}\"]')"),
        "the link's turn filled",
    );
    harness::until(
        &tab,
        &format!("(function(){{ var e = document.querySelector('[data-record-id=\"{nested}\"]'); if (!e) return false; var s = document.querySelector('.transcript').getBoundingClientRect(), r = e.getBoundingClientRect(); return r.top >= s.top && r.top < s.bottom && r.height > 0; }})()"),
        "the linked row in view, its folds open",
        Duration::from_secs(10),
        STATE,
    );

    // Another link, and the reader moves before its turn arrives: it stays where they moved.
    let t3 = facts.iter().position(|f| f[1] == "t3").expect("turn 3");
    let act3 = facts[t3..].iter().find(|f| f[0] == "act").unwrap()[1]
        .as_str()
        .unwrap()
        .to_string();
    harness::eval(&tab, &format!("location.hash = '{act3}'; 1"));
    std::thread::sleep(Duration::from_millis(300));
    harness::scroll_by(&tab, Surface::AppShell, 400);
    std::thread::sleep(Duration::from_millis(500));
    straddle_the_bar(&tab);
    let (key, top) = anchor(&tab);
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(500));
    let now = top_of(&tab, &key).expect("the reader's turn is still mounted");
    assert!(
        (now - top).abs() <= 2.0,
        "a link the reader moved away from does not pull them back: {top} → {now}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s291: a reader who scrolled away from a landed link and then waits while the head fills in its
/// background order is not moved by the fills. The first piece fills the prompt placeholder that
/// straddles the top of the view and the answer under it, the unit the reader sees first; the later
/// ones fill what is below and move the estimates above. That unit keeps its top within half a pixel
/// at every release: it used to rise 3.5px with the straddling prompt as the anchor, which the fill
/// shrank, and then walk by the sub-pixel remainders each placement left.
/// The straddled top is the turn bar's bottom, where the reader's sight begins (#s986), and the
/// reader is put there on every machine (`straddle_the_bar`).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_fills_around_a_scrolled_reader_leave_what_they_see_where_it_is() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2790, "by-turn-below", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    let facts = harness::eval(&tab, "(async function(){ var r = await fetch('/turn-index?session=SID&epoch=1&upto=1000000'); var j = await r.json(); return JSON.stringify(j.facts || []); })()".replace("SID", SID).as_str());
    let facts: Vec<serde_json::Value> =
        serde_json::from_str(facts.as_str().unwrap_or("[]")).unwrap_or_default();
    let t7 = facts
        .iter()
        .position(|f| f[1] == "t7")
        .expect("turn 7 in the facts");
    let act = facts[t7..]
        .iter()
        .find(|f| f[0] == "act")
        .expect("a group of steps in turn 7");
    let id: u64 = act[1].as_str().unwrap()[1..].parse().unwrap();
    let nested = format!("b{}", id + 1);
    harness::eval(&tab, &format!("location.hash = '{nested}'; 1"));
    harness::until(&tab, "document.getElementById('toast').textContent.indexOf('Still loading') >= 0 || window.__heldReads.length >= 1", "the link's turn asked for", Duration::from_secs(10), STATE);
    release_until(
        &tab,
        &format!("!!document.querySelector('[data-record-id=\"{nested}\"]')"),
        "the link's turn filled",
    );
    harness::until(
        &tab,
        &format!("(function(){{ var e = document.querySelector('[data-record-id=\"{nested}\"]'); if (!e) return false; var s = document.querySelector('.transcript').getBoundingClientRect(), r = e.getBoundingClientRect(); return r.top >= s.top && r.top < s.bottom && r.height > 0; }})()"),
        "the linked row in view",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(300));
    harness::scroll_by(&tab, Surface::AppShell, 400);
    std::thread::sleep(Duration::from_millis(500));
    straddle_the_bar(&tab);
    let (key, top) = anchor(&tab);
    let mut tops = vec![top];
    let started = std::time::Instant::now();
    while harness::eval(&tab, WHOLE).as_bool() != Some(true) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the whole head to arrive: {}",
            harness::eval(&tab, STATE)
        );
        harness::eval(&tab, "window.__release(1)");
        std::thread::sleep(Duration::from_millis(250));
        if let Some(now) = top_of(&tab, &key) {
            tops.push(now);
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    tops.push(top_of(&tab, &key).expect("the reader's unit is still mounted"));
    let worst = tops.iter().map(|t| (t - top).abs()).fold(0.0, f64::max);
    assert!(
        worst <= 0.5,
        "the fills leave {key} where the reader saw it: {top} → {tops:?}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A session whose turns differ in length, prompt and answer alike, so each fill teaches the
/// estimator something new and moves the heights the placeholders still waiting are drawn at.
fn varied_session(turns: u32) -> String {
    let mut out = String::new();
    for i in 0..turns {
        let h = |k: u32| {
            (i.wrapping_mul(2654435761)
                .wrapping_add(k.wrapping_mul(40503)))
                % 1000
        };
        out += &harness::user(
            &format!(
                "question {i}: {}",
                harness::history::prose(30 + h(1) as usize / 2, i as u64)
            ),
            i,
        );
        if i % 4 == 0 {
            out += &harness::thinking(
                &format!(
                    "deliberation {i}: {}",
                    harness::history::prose(60 + h(2) as usize, i as u64 + 7)
                ),
                i,
            );
        }
        if i % 3 == 0 {
            out += &harness::tool_open(&format!("t{i}"), i);
            out += &harness::tool_result(&format!("t{i}"), i);
        }
        out += &harness::assistant(
            &format!(
                "answer {i}: {}",
                harness::history::prose(80 + h(3) as usize * 2, i as u64 + 13)
            ),
            i,
        );
    }
    out
}

/// #s794: a reader at rest on turns still on their way, nothing but placeholders in view, keeps
/// what they see where it is while those turns fill, a phone's view held as #s291 holds a desktop's.
/// The iPhone walk for #s783 (check A) read a move here: the placeholder cut by the top edge filled
/// and its top went from -16 to -73px. That top is out of sight. The engine anchors on the first
/// unit whose top the reader sees (a placeholder straddling the top is no anchor), so the filled
/// content grows upward past the edge and what is on screen stays. This case builds that picture:
/// the straddling placeholder fills (its top moves from -17 to -74px here), and the unit below it
/// holds within 2px. With the #s291 rule switched off, the straddler is held instead and the unit
/// the reader sees drops 57px, which fails it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_still_reader_on_placeholders_keeps_their_place_as_they_fill() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(
        2708,
        "by-turn-still-placeholders",
        &varied_session(160),
        true,
        false,
        "&trace=viewport",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // Up into the head, far enough that every unit in view is a placeholder, then still.
    for _ in 0..8 {
        harness::scroll_by(&tab, Surface::AppShell, -1200);
        std::thread::sleep(Duration::from_millis(150));
    }
    std::thread::sleep(Duration::from_millis(900));
    let in_view = "(function(){ var s = document.querySelector('.transcript').getBoundingClientRect(); var els = [].slice.call(document.querySelectorAll('.virtual-window > [data-unit-key]')).filter(function (e) { var r = e.getBoundingClientRect(); return r.bottom > s.top && r.top < s.bottom; }); return JSON.stringify({ units: els.length, placeholders: els.filter(function (e) { return e.classList.contains('unit-placeholder'); }).length }); })()";
    let seen: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, in_view).as_str().unwrap()).unwrap();
    assert!(
        seen["units"].as_i64().unwrap() > 0 && seen["units"] == seen["placeholders"],
        "the reader rests on placeholders only: {seen} {}",
        harness::eval(&tab, STATE)
    );
    // The walk's picture: a placeholder cut by the top edge, the reader seeing only its foot, and
    // the first unit whose top they see below it. Nudged a few pixels at a time until one is.
    let straddler = "(function(){ var s = document.querySelector('.transcript').getBoundingClientRect(); var e = [].slice.call(document.querySelectorAll('.virtual-window > [data-unit-key]')).filter(function (e) { var r = e.getBoundingClientRect(); return r.top < s.top - 4 && r.bottom > s.top + 4; })[0]; return e && e.classList.contains('unit-placeholder') ? JSON.stringify({ key: e.dataset.unitKey, top: e.getBoundingClientRect().top - s.top, height: e.getBoundingClientRect().height }) : null; })()";
    let mut cut = harness::eval(&tab, straddler);
    for _ in 0..12 {
        if cut.is_string() {
            break;
        }
        harness::scroll_by(&tab, Surface::AppShell, -17);
        std::thread::sleep(Duration::from_millis(400));
        cut = harness::eval(&tab, straddler);
    }
    let cut: serde_json::Value =
        serde_json::from_str(cut.as_str().expect("a placeholder cut by the top edge")).unwrap();
    let cut_key = cut["key"].as_str().unwrap().to_string();
    std::thread::sleep(Duration::from_millis(600));
    // Read again once still: the engine may have settled the view during the wait.
    let cut: serde_json::Value = serde_json::from_str(
        harness::eval(&tab, straddler)
            .as_str()
            .expect("still a placeholder cut by the top edge after the wait"),
    )
    .unwrap();
    assert_eq!(
        cut["key"].as_str(),
        Some(cut_key.as_str()),
        "the same placeholder cut by the top after the wait"
    );
    let cut_top = cut["top"].as_f64().unwrap();
    let cut_height = cut["height"].as_f64().unwrap();
    let seen: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, in_view).as_str().unwrap()).unwrap();
    assert!(
        seen["units"] == seen["placeholders"],
        "still on placeholders only once nudged: {seen}"
    );
    let (key, top) = anchor(&tab);
    let mut tops = vec![top];
    let mut cut_tops = vec![cut_top];
    let mut lost = 0;
    let started = std::time::Instant::now();
    for _ in 0..40 {
        if harness::eval(&tab, WHOLE).as_bool() == Some(true) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "40 releases within a minute: {}",
            harness::eval(&tab, STATE)
        );
        harness::eval(&tab, "window.__release(1)");
        std::thread::sleep(Duration::from_millis(300));
        match top_of(&tab, &key) {
            Some(now) => tops.push(now),
            None => lost += 1,
        }
        if let Some(now) = top_of(&tab, &cut_key) {
            cut_tops.push(now);
        }
    }
    // Once more after the last fill has settled: a correction that comes late moves it too.
    std::thread::sleep(Duration::from_millis(500));
    match top_of(&tab, &key) {
        Some(now) => tops.push(now),
        None => lost += 1,
    }
    let filled = harness::eval(
        &tab,
        &format!("(function(){{ var e = document.querySelector('.virtual-window > [data-unit-key=\"{cut_key}\"]'); return e && !e.classList.contains('unit-placeholder') ? e.getBoundingClientRect().height : null; }})()"),
    );
    let worst = tops.iter().map(|t| (t - top).abs()).fold(0.0, f64::max);
    eprintln!("cut by the top: {cut_key} {cut_tops:?}");
    eprintln!("first top in view: {key} {tops:?}");
    if worst > 2.0 || lost > 0 {
        let states = harness::eval(&tab, "JSON.stringify(window.__viewportHistory.states.slice(-30).map(function (s) { return [s.t, s.cause, s.anchor, s.position, s.top, s.lo, s.hi, s.pads, s.fresh, s.turn]; }))");
        eprintln!("states: {states}");
    }
    let filled_height = filled.as_f64().unwrap_or_else(|| {
        panic!("the placeholder cut by the top filled while the reader rested: {cut_key}")
    });
    eprintln!("its height: {cut_height} as a placeholder, {filled_height} filled");
    // The case holds something only where the fill changed the straddler's OWN height: one that came
    // out at its estimate would leave the unit below it in place with the s291 rule or without it.
    assert!(
        (filled_height - cut_height).abs() > 10.0,
        "the fill changed the height of {cut_key}, cut by the top, or the case holds nothing: {cut_height} → {filled_height}"
    );
    assert_eq!(lost, 0, "{key} stays mounted through the fills: {tops:?}");
    assert!(
        worst <= 2.0,
        "the fills leave {key}, the first unit whose top the reader sees, where it was: {top} → {tops:?}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// The tail grows and a queued prompt is picked up (#165) while the head is filled in: both apply,
/// the reader at the tail stays there and following, and the Turns pane counts the new turn.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_tail_grows_while_the_head_fills() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(2775, "by-turn-growth", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    for i in 0..6 {
        harness::eval(&tab, "window.__release(1)");
        let now = harness::now_minus(0);
        if i == 2 {
            harness::append(&path, &harness::queued_at("a queued one", &now));
        }
        if i == 4 {
            harness::append(&path, &harness::user_at("a queued one", &now));
            harness::append(&path, &harness::assistant_at("picked up", &now));
        }
        std::thread::sleep(Duration::from_millis(700));
        assert!(
            harness::at_tail(&tab, Surface::AppShell),
            "at the tail after step {i}: {}",
            harness::eval(&tab, STATE)
        );
    }
    release_until(&tab, WHOLE, "the whole head to arrive");
    harness::until(
        &tab,
        "document.querySelectorAll('#navigatorTurns .outline-turn-row').length === 61",
        "the new turn in the Turns pane",
        Duration::from_secs(10),
        STATE,
    );
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "still at the tail"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// The head's read is refused with a stale epoch part way through: the session starts over, and
/// is then read whole.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_stale_epoch_while_the_head_fills_starts_over() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2776, "by-turn-409", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "window.__release(2)");
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a read waiting",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "window.__answer409 = 1; window.__release(1); 1");
    harness::until(
        &tab,
        "window.__tailPulls >= 2",
        "the session to start over: opened tail-first again",
        Duration::from_secs(15),
        STATE,
    );
    release_until(
        &tab,
        WHOLE,
        "the head to be read whole after the start over",
    );
    let whole = state(&tab);
    assert_eq!(whole["rows"], 60, "{whole}");
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s562 (Hong, in the app: "undefined is not an object (evaluating 'record.head')；retrying"): a
/// pull in flight when the session starts over (a head read met a stale epoch) answers the cursor it
/// was sent with. Applied to the emptied store it was a resync whose open turn went on from the
/// index the old cursor held, so the store's truncate lengthened the empty array to it and the view
/// read an empty slot. The reply is dropped now: the session is opened tail-first again, no error is
/// shown, and it is read whole, the open turn's prompt included.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_pull_in_flight_when_the_session_starts_over_leaves_no_empty_slot() {
    let _serial = serial();
    let base = harness::base("by-turn-stale-pull");
    let stores = harness::Stores::new(&base);
    let path = stores.claude_session(SID, &session(60));
    let m = harness::Monitor::spawn(harness::Kind::V1, 2792, &base, Some(&stores), true);
    let (_browser, tab) = harness::chrome_tab();
    m.pair(&tab);
    harness::queue_the_head(&tab, false);
    harness::hold_pulls(&tab);
    m.open(
        &tab,
        &format!("?ui=app&session={SID}&windowed=1&tailBudget=8192&headPiece=4096"),
    );
    harness::until(
        &tab,
        "window.__tailFrom != null && !!document.querySelector('.transcript .turn.user')",
        "the tail drawn",
        Duration::from_secs(20),
        STATE,
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // An open turn, so the cursor holds a provisional index above 0.
    let now = harness::now_minus(0);
    harness::append(&path, &harness::user_at("one more prompt", &now));
    harness::append(&path, &harness::assistant_at("working on it", &now));
    let drawn = "[].some.call(document.querySelectorAll('.transcript .turn.user'), function (e) { return e.textContent.indexOf('one more prompt') >= 0; })";
    harness::until(
        &tab,
        drawn,
        "the open turn drawn",
        Duration::from_secs(10),
        STATE,
    );
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a head read waiting",
        Duration::from_secs(10),
        STATE,
    );
    // The next pull waits, sent with the cursor the store holds now; meanwhile a head read is
    // refused with a stale epoch, and the store starts over under it.
    harness::eval(&tab, "window.__holdPull = true; 1");
    harness::until(
        &tab,
        "window.__heldPulls.length >= 1",
        "a pull held",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "window.__answer409 = 1; window.__release(1); 1");
    harness::until(
        &tab,
        "!document.querySelector('.transcript .turn.user')",
        "the session started over (the transcript emptied)",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "window.__holdPull = false; window.__releasePulls()");
    harness::until(
        &tab,
        "window.__tailPulls >= 2 || window.__toastLog.length > 0",
        "the session opened again, or an error shown",
        Duration::from_secs(15),
        "JSON.stringify({ tailPulls: window.__tailPulls, toasts: window.__toastLog })",
    );
    std::thread::sleep(Duration::from_millis(1500));
    let toasts = harness::eval(&tab, "JSON.stringify(window.__toastLog)");
    assert_eq!(
        toasts.as_str(),
        Some("[]"),
        "no error after the late reply (the old store applied it to the emptied one and left empty slots)"
    );
    release_until(
        &tab,
        WHOLE,
        "the head to be read whole after the start over",
    );
    harness::until(
        &tab,
        drawn,
        "the open turn drawn again",
        Duration::from_secs(10),
        STATE,
    );
    let whole = state(&tab);
    assert_eq!(whole["rows"], 61, "{whole}");
    assert_eq!(
        harness::eval(&tab, "JSON.stringify(window.__toastLog)").as_str(),
        Some("[]"),
        "no error while it was read again"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A turn of many records shows its prompt from its first piece: the prompt is whole, and the
/// group of steps behind it stays a placeholder that says how much of it has arrived.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_large_turn_shows_its_prompt_from_its_first_piece() {
    let _serial = serial();
    let mut jsonl = harness::user_at("the big one", &harness::at("00:01"));
    // Forty edits, each a record of its own (Bash and Read would fold into one), so the group of
    // steps behind the prompt spans many pieces.
    for k in 0..40 {
        jsonl += &harness::edit_tool_at(
            &format!("x{k}"),
            &format!("/r/petrel-{k}.rs"),
            &harness::at("00:02"),
        );
        jsonl += &harness::tool_result_at(&format!("x{k}"), &harness::at("00:02"));
    }
    jsonl += &harness::assistant_at("done with the big one", &harness::at("00:03"));
    jsonl += &session(40);
    let (_m, _b, tab, _) = open(2777, "by-turn-large", &jsonl, false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    tab.find_element("#navigatorTurns .outline-turn-row[data-turn-number=\"1\"]")
        .expect("turn 1 listed")
        .click()
        .expect("click it");
    release_until(
        &tab,
        "!!document.querySelector('.virtual-window > [data-unit-key=\"user:t1\"]:not(.unit-placeholder)')",
        "turn 1's prompt filled",
    );
    let process = harness::eval(&tab, "(function(){ var e = document.querySelector('.virtual-window > .unit-placeholder.placeholder-process'); return e ? e.textContent : null; })()");
    assert!(
        process.as_str().is_some_and(|t| t.contains(" of ")),
        "the group of steps behind it is still coming, and says how much of it has arrived: {process}"
    );
    release_until(&tab, WHOLE, "the whole head to arrive");
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A placeholder teaches the estimator nothing: the means the engine applied before the index
/// landed are the means it holds once dozens of placeholders have been mounted (read from the
/// viewport history's states, design/viewport-history.md).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn placeholders_teach_the_estimator_nothing() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2778, "by-turn-estimates", &session(60), false, true, "");
    harness::until(
        &tab,
        "document.querySelector('.turn.pending-head') && window.__heldIndex.length === 1",
        "the short card while the index is held",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(600));
    // The history keeps the default kind's means (a group of steps, the kind most placeholders are):
    // the applied estimate and the live mean behind it.
    const MEANS: &str = "JSON.stringify((function(){ var s = window.__viewportHistory.states; var last = s[s.length - 1] || {}; return last.live == null ? null : [last.estimate, last.live]; })())";
    let before = harness::eval(&tab, MEANS);
    harness::eval(&tab, "window.__releaseIndex(); 1");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // Walk up through the placeholders, mounting dozens of them, and note each one mounted.
    const SEEN: &str = "(function(){ window.__seen = window.__seen || {}; [].forEach.call(document.querySelectorAll('.virtual-window > .unit-placeholder'), function (e) { window.__seen[e.dataset.unitIndex] = 1; }); return Object.keys(window.__seen).length; })()";
    for _ in 0..6 {
        harness::scroll_by(&tab, Surface::AppShell, -1500);
        std::thread::sleep(Duration::from_millis(300));
        harness::eval(&tab, SEEN);
    }
    std::thread::sleep(Duration::from_millis(800));
    let seen = harness::eval(&tab, SEEN).as_i64().unwrap_or(0);
    assert!(seen > 20, "the walk mounted dozens of placeholders: {seen}");
    // None of them was ever measured: the export keeps a measured height per item, null for none.
    let measured = harness::eval(&tab, "(function(){ var items = window.__viewportHistory.export().session.items; return Object.keys(window.__seen).filter(function (i) { return items[i] && items[i][1] != null; }).length; })()");
    assert_eq!(
        measured.as_i64(),
        Some(0),
        "a placeholder is never measured"
    );
    let after = harness::eval(&tab, MEANS);
    assert_ne!(
        before.as_str(),
        Some("null"),
        "the history records the estimates"
    );
    assert_eq!(before, after, "mounting placeholders moved no mean");
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// The committed tail can start in the middle of a long turn: its first steps then join the head's
/// group of steps, keyed by that group's first record, in the head. The group reaches into the tail,
/// so it is drawn with what has arrived — its count saying how many earlier steps are still loading —
/// never as a placeholder (stage 1 folded those steps into the short card); a reader at the tail stays
/// there, following, and once the head is here the group is whole. (A Claude session's open turn is
/// the provisional zone, which starts at its prompt, so a tail with no prompt at all cannot be written
/// as a Claude transcript; the engine's rename of the group's key across the landing is pinned in the
/// node contract.)
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_group_of_steps_reaching_into_the_tail_stays_drawn_while_it_fills() {
    let _serial = serial();
    let mut jsonl = session(20);
    jsonl += &harness::user_at("the long one", &harness::at("50:00"));
    for k in 0..320 {
        jsonl += &harness::edit_tool_at(
            &format!("e{k}"),
            &format!("/r/skua/src/module_{k:03}.rs"),
            &harness::at("50:01"),
        );
        jsonl += &harness::tool_result_at(&format!("e{k}"), &harness::at("50:01"));
    }
    jsonl += &harness::assistant_at("done with the long one", &harness::at("50:02"));
    jsonl += &harness::user_at("and the last one", &harness::at("51:00"));
    jsonl += &harness::assistant_at("noted", &harness::at("51:01"));
    let (_m, _b, tab, _) = open(
        2779,
        "by-turn-live",
        &jsonl,
        false,
        false,
        "&tailBudget=16384",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "the reader is at the tail"
    );
    const GROUP: &str = r#"(function(){
      var gs = document.querySelectorAll('.virtual-window [data-process-surface]'), g = gs[gs.length - 1];
      var u = g && g.closest('[data-unit-key]');
      return JSON.stringify({ found: !!g, placeholder: !!(u && u.classList.contains('unit-placeholder')), note: (g ? g.textContent.match(/[0-9]+ earlier still loading/) || [''] : [''])[0] });
    })()"#;
    let group: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, GROUP).as_str().unwrap()).unwrap();
    assert_eq!(
        group["found"], true,
        "the long turn's group of steps is drawn above the last turn: {group}"
    );
    assert_eq!(
        group["placeholder"], false,
        "…not as a placeholder: {group}"
    );
    assert!(
        group["note"]
            .as_str()
            .unwrap_or("")
            .ends_with("earlier still loading"),
        "…and says its earlier steps are on their way: {group}"
    );
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(400));
    let group: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, GROUP).as_str().unwrap()).unwrap();
    assert_eq!(
        group["note"], "",
        "whole, the group says nothing is loading: {group}"
    );
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "still at the tail"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// Release the head's reads one at a time until the page stops asking: no read waits, twice, 800 ms
/// apart.
fn release_until_quiet(tab: &headless_chrome::Tab, what: &str) {
    let started = std::time::Instant::now();
    let mut quiet = 0;
    while quiet < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{what}: {}",
            harness::eval(tab, STATE)
        );
        if harness::eval(tab, "window.__heldReads.length").as_i64() == Some(0) {
            quiet += 1;
            std::thread::sleep(Duration::from_millis(800));
        } else {
            quiet = 0;
            harness::eval(tab, "window.__release(1)");
            std::thread::sleep(Duration::from_millis(120));
        }
    }
}

/// The head's turns from the index the monitor serves, each with whether the Turns pane lists it as
/// here (`held`) and its bytes in the head: `{turns: [[number, bytes, held]…], last}`, `last` the head's
/// last turn.
const HEAD_TURNS: &str = r#"(async function(){
  var r = await fetch('/turn-index?session=SID&epoch=1&upto=1000000'), j = await r.json(), tail = window.__tailFrom;
  var turns = (j.turns || []).filter(function (t) { return t.o < tail; }).map(function (t) {
    var row = document.querySelector('#navigatorTurns .outline-turn-row[data-turn-number="' + t.turn + '"]');
    return [Number(t.turn), Math.min(t.end, tail) - t.o, !!row && !row.classList.contains('outline-turn-pending')];
  });
  return JSON.stringify({ turns: turns, last: turns.length ? turns[turns.length - 1][0] : null });
})()"#;

/// The bytes of the head the page holds, by the Turns pane, and the head's last turn.
fn head_held(tab: &headless_chrome::Tab) -> (i64, i64, serde_json::Value) {
    let v: serde_json::Value = serde_json::from_str(
        harness::eval(tab, &HEAD_TURNS.replace("SID", SID))
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let held = v["turns"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t[2].as_bool() == Some(true))
        .map(|t| t[1].as_i64().unwrap())
        .sum();
    (held, v["last"].as_i64().unwrap(), v)
}

/// #s285 (design/slow-links.md §6.6; Hong on #s290: "Read up to about 16 MB, then only what I
/// visit"). With what the page keeps set small (`?keepBytes=`), a reader at the tail has the head read
/// behind them only until the turns read hold that much: there the background read stops, the earliest
/// turns still on their way. A tap on turn 1 reads it and the turns around it, and the turns read first,
/// now the farthest from the reader, are let go: back to placeholders, listed as coming again, so what
/// the page holds stays near its budget. The reader's turn does not move, nothing reads the turns let go
/// back while the reader stays, and a tap on one of them reads it again, as a fill.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_reader_across_a_network_keeps_about_its_budget_of_a_long_session() {
    const KEEP: i64 = 24 * 1024;
    // What a held count may run past the budget by once the reader visits: the turns the window holds
    // that the page could not let go of.
    const SLACK: i64 = 4096 + 4096;
    let _serial = serial();
    let (_m, _b, tab, _) = open(
        2782,
        "by-turn-keep",
        &session(120),
        false,
        false,
        &format!("&keepBytes={KEEP}"),
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    release_until_quiet(&tab, "the background read to stop");
    let (held, last, turns) = head_held(&tab);
    let head: i64 = turns["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t[1].as_i64().unwrap())
        .sum();
    assert!(
        head > 4 * KEEP,
        "the head is several budgets long: {head} bytes"
    );
    assert!(
        (KEEP - 2048..=KEEP).contains(&held),
        "the background read stops before the turn that would pass the budget: {held} of {KEEP}, {turns}"
    );
    let gaps = turns["turns"]
        .as_array()
        .unwrap()
        .windows(2)
        .filter(|w| w[0][2].as_bool() == Some(true) && w[1][2].as_bool() == Some(false))
        .count();
    assert_eq!(
        gaps, 0,
        "…and what it read is one run behind the tail, with no turn let go: {turns}"
    );
    assert!(
        state(&tab)["pending"].as_i64().unwrap() > 0,
        "the earliest turns are still on their way"
    );
    assert!(
        harness::at_tail(&tab, Surface::AppShell),
        "the reader is still at the tail"
    );

    // A visit to the session's first turn reads it, and the turns read first are let go.
    tab.find_element("#navigatorTurns .outline-turn-pending[data-turn-number=\"1\"]")
        .expect("turn 1 is listed while still coming")
        .click()
        .expect("click it");
    release_until_quiet(&tab, "turn 1 and its neighbours to be read");
    harness::until(
        &tab,
        "!!document.querySelector('.virtual-window > [data-unit-key=\"user:t1\"]:not(.unit-placeholder)')",
        "turn 1 filled",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let (held, _, turns) = head_held(&tab);
    assert!(
        held <= KEEP + SLACK,
        "what the page holds stays near its budget: {held} of {KEEP}, {turns}"
    );
    let dropped = last - 1;
    let gone = format!(
        "!!document.querySelector('#navigatorTurns .outline-turn-pending[data-turn-number=\"{dropped}\"]')"
    );
    assert_eq!(
        harness::eval(&tab, &gone).as_bool(),
        Some(true),
        "turn {dropped}, read first and now the farthest, is let go: {turns}"
    );
    // Nothing reads them back while the reader stays.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        harness::eval(&tab, "window.__heldReads.length").as_i64(),
        Some(0),
        "no read asked for while the reader stays: {}",
        harness::eval(&tab, "JSON.stringify(window.__readLog)")
    );

    // A reader who passes through turn 80 and goes on to turn 35 before its neighbours arrive has
    // them read for nobody: what the window asked for there lapses. Only turn 80, already in flight
    // when they moved on, is read. (A window of placeholders reaches about 20 turns either way, so
    // turn 35's own asks stop short of 62.)
    let tap = |n: i64| {
        tab.find_element(&format!(
            "#navigatorTurns .outline-turn-pending[data-turn-number=\"{n}\"]"
        ))
        .unwrap_or_else(|_| panic!("turn {n} is listed while still coming"))
        .click()
        .expect("click it");
    };
    tap(80);
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "turn 80's read asked for",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(300));
    tap(35);
    std::thread::sleep(Duration::from_millis(300));
    release_until(
        &tab,
        "!!document.querySelector('.virtual-window > [data-unit-key=\"user:t35\"]:not(.unit-placeholder)')",
        "turn 35's prompt filled",
    );
    std::thread::sleep(Duration::from_millis(400));
    // The turns read around turn 35 take the page past its budget, and the turns let go for them
    // include turns ABOVE the reader: their units keep their heights, so the reader does not move.
    let top = top_of(&tab, "user:t35").expect("turn 35 mounted");
    let (_, _, before) = head_held(&tab);
    release_until_quiet(&tab, "turn 35 and its neighbours to be read");
    let (_, _, turns) = head_held(&tab);
    let was_held = |v: &serde_json::Value, n: i64| {
        v["turns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[0].as_i64() == Some(n) && t[2].as_bool() == Some(true))
    };
    let above: Vec<i64> = (1..35)
        .filter(|&n| was_held(&before, n) && !was_held(&turns, n))
        .collect();
    assert!(
        !above.is_empty(),
        "turns above the reader are let go: {before} → {turns}"
    );
    let now = top_of(&tab, "user:t35").expect("turn 35 still mounted");
    assert!(
        (now - top).abs() <= 1.0,
        "letting turns {above:?} go above the reader moves nothing: {top} → {now}"
    );
    let near80: Vec<i64> = turns["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t[0].as_i64().unwrap(), t[2].as_bool() == Some(true)))
        .filter(|&(n, held)| (62..=98).contains(&n) && n != 80 && held)
        .map(|(n, _)| n)
        .collect();
    assert!(
        near80.is_empty(),
        "no turn near 80 is read for a reader who moved on, but {near80:?}: {turns}"
    );
    harness::until(
        &tab,
        "!!document.querySelector('.virtual-window > [data-unit-key=\"user:t35\"]:not(.unit-placeholder)')",
        "turn 35 filled",
        Duration::from_secs(10),
        STATE,
    );

    // A visit to a turn let go reads it again.
    let offset = turn_offset(&tab, dropped);
    tab.find_element(&format!(
        "#navigatorTurns .outline-turn-pending[data-turn-number=\"{dropped}\"]"
    ))
    .expect("the turn let go is listed as coming")
    .click()
    .expect("click it");
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a read asked for",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        harness::eval(&tab, "window.__heldReads[0].from").as_i64(),
        Some(offset),
        "the turn let go is read first: {}",
        harness::eval(&tab, "JSON.stringify(window.__readLog)")
    );
    release_until_quiet(&tab, "the turn let go to be read again");
    harness::until(
        &tab,
        &format!("!!document.querySelector('.virtual-window > [data-unit-key=\"user:t{dropped}\"]:not(.unit-placeholder)')"),
        "the turn let go filled again",
        Duration::from_secs(10),
        STATE,
    );
    let (held, _, turns) = head_held(&tab);
    assert!(
        held <= KEEP + SLACK,
        "and the page still holds about its budget: {held} of {KEEP}, {turns}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s285: the head's last turn is the live one when the tail starts in the middle of it (a long run of
/// steps, as an unattended run writes), and it is never let go, however far the reader goes from it:
/// letting go of it would put back "earlier still loading" on the turn being written.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_turn_the_tail_goes_on_with_is_never_let_go() {
    let _serial = serial();
    let mut jsonl = session(60);
    jsonl += &harness::user_at("the long one", &harness::at("50:00"));
    for k in 0..320 {
        jsonl += &harness::edit_tool_at(
            &format!("e{k}"),
            &format!("/r/skua/src/module_{k:03}.rs"),
            &harness::at("50:01"),
        );
        jsonl += &harness::tool_result_at(&format!("e{k}"), &harness::at("50:01"));
    }
    // A turn after it, so the long one is in the committed log the tail is cut from.
    jsonl += &harness::assistant_at("done with the long one", &harness::at("50:02"));
    jsonl += &harness::user_at("and the last one", &harness::at("51:00"));
    jsonl += &harness::assistant_at("noted", &harness::at("51:01"));
    let (_m, _b, tab, _) = open(
        2784,
        "by-turn-live-kept",
        &jsonl,
        false,
        false,
        "&tailBudget=16384&keepBytes=8192",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    release_until_quiet(&tab, "the live turn's earlier steps to be read");
    let (_, last, turns) = head_held(&tab);
    assert_eq!(last, 61, "the tail starts inside the long turn: {turns}");
    const LIVE_HELD: &str = "(function(){ var row = document.querySelector('#navigatorTurns .outline-turn-row[data-turn-number=\"61\"]'); return !!row && !row.classList.contains('outline-turn-pending'); })()";
    assert_eq!(
        harness::eval(&tab, LIVE_HELD).as_bool(),
        Some(true),
        "the live turn's part in the head is read: {turns}"
    );
    tab.find_element("#navigatorTurns .outline-turn-pending[data-turn-number=\"1\"]")
        .expect("turn 1 is listed while still coming")
        .click()
        .expect("click it");
    release_until_quiet(&tab, "turn 1 and its neighbours to be read");
    harness::until(
        &tab,
        "!!document.querySelector('.virtual-window > [data-unit-key=\"user:t1\"]:not(.unit-placeholder)')",
        "turn 1 filled",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let (_, _, turns) = head_held(&tab);
    assert_eq!(
        harness::eval(&tab, LIVE_HELD).as_bool(),
        Some(true),
        "the live turn is kept while the reader is far from it, over the budget: {turns}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s285: a task whose status was recorded in turns the page never read (the background read stops at
/// what the page keeps, far below them) is still found: the task's "Go to the turn" asks the server
/// where it was last recorded, reads that turn and lands there. Claude Code names the task's subject
/// only where it is created (turn 3); a later TaskUpdate carries `{taskId, status}`, drawn as `#1`
/// (turn 10), and that latest one is where the jump lands. Before, it said "still loading" for as long
/// as the head was out, which over the budget is for good.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_task_recorded_in_a_turn_never_read_is_found_on_the_server() {
    const SUBJECT: &str = "settle the drawer offsets";
    let _serial = serial();
    let mut lines: Vec<String> = session(120).lines().map(|l| format!("{l}\n")).collect();
    // After turn `n`'s prompt, a call named `name` with `input` and its result, whose record
    // carries `tur` as its `toolUseResult` when there is one.
    let mut call_after = |n: u32, id: &str, name: &str, input: &str, result: &str, tur: &str| {
        let tur = if tur.is_empty() {
            String::new()
        } else {
            format!("\"toolUseResult\":{tur},")
        };
        let at = lines
            .iter()
            .position(|l| l.contains(&format!("question {}:", n - 1)))
            .expect("the turn's prompt");
        let ts = lines[at]
            .split("\"timestamp\":\"")
            .nth(1)
            .and_then(|t| t.split('"').next())
            .expect("its timestamp")
            .to_string();
        lines.insert(at + 1, format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{name}\",\"input\":{input}}}]}},\"timestamp\":\"{ts}\"}}\n{{\"type\":\"user\",{tur}\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":\"{result}\"}}]}},\"timestamp\":\"{ts}\"}}\n"));
    };
    // The create's record as the client writes it (#s971).
    call_after(
        3,
        "tc1",
        "TaskCreate",
        &format!(
            "{{\"subject\":\"{SUBJECT}\",\"description\":\"so a drawer opens where it was\"}}"
        ),
        &format!("Task #1 created successfully: {SUBJECT}"),
        &format!("{{\"task\":{{\"id\":\"1\",\"subject\":\"{SUBJECT}\"}}}}"),
    );
    call_after(
        10,
        "tu1",
        "TaskUpdate",
        "{\"taskId\":\"1\",\"status\":\"in_progress\"}",
        "Updated task #1 status",
        "",
    );
    let (_m, _b, tab, _) = open_with_tasks(
        2783,
        "by-turn-task",
        &lines.concat(),
        false,
        false,
        "&keepBytes=24576",
        &[("1", SUBJECT, "in_progress")],
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    release_until_quiet(&tab, "the background read to stop");
    assert_eq!(
        harness::eval(&tab, "!!document.querySelector('#navigatorTurns .outline-turn-pending[data-turn-number=\"3\"]') && !!document.querySelector('#navigatorTurns .outline-turn-pending[data-turn-number=\"10\"]')").as_bool(),
        Some(true),
        "turns 3 and 10 are never read: {}",
        harness::eval(&tab, STATE)
    );
    harness::eval(&tab, "var c = document.querySelector('[data-nav-card=\"tasks\"]'); if (c && !c.classList.contains('open')) document.querySelector('[data-nav-card-toggle=\"tasks\"]').click(); 'ok'");
    harness::show_every_pane_row(&tab);
    harness::until(
        &tab,
        "[].some.call(document.querySelectorAll('#navigatorWork .work-task'), function (r) { return /#1(?!\\d)/.test(r.textContent); })",
        "the task listed",
        Duration::from_secs(20),
        "document.getElementById('navigatorWork').innerText.slice(0, 200)",
    );
    harness::eval(
        &tab,
        "[].filter.call(document.querySelectorAll('#navigatorWork .work-task'), function (r) { return /#1(?!\\d)/.test(r.textContent); })[0].querySelector('.work-task-head').click(); 'ok'",
    );
    harness::until(
        &tab,
        "!document.getElementById('taskPopover').hidden",
        "the task's details",
        Duration::from_secs(5),
        "document.getElementById('taskPopover').innerHTML.slice(0, 300)",
    );
    assert_eq!(
        harness::eval(&tab, "(function(){ var b = document.querySelector('#taskPopover .task-popover-jump'); return !!b && !b.disabled && b.hasAttribute('data-task-find'); })()").as_bool(),
        Some(true),
        "the jump is offered, to be found on the server: {}",
        harness::eval(&tab, "document.getElementById('taskPopover').innerText")
    );
    let o10 = turn_offset(&tab, 10);
    harness::eval(
        &tab,
        "window.__holdSearch = true; document.querySelector('#taskPopover [data-task-find]').click(); 'ok'",
    );
    // The reader presses on the text while the server is asked, which moves nothing (#s1336).
    harness::until(
        &tab,
        "window.__heldSearch.length > 0",
        "the server asked where the task was recorded",
        Duration::from_secs(10),
        STATE,
    );
    let at = harness::probe(
        &tab,
        "(function(){ var r = document.querySelector('.transcript').getBoundingClientRect(); return { x: r.left + 6, y: r.top + r.height / 2 }; })()",
    );
    harness::mouse_click(&tab, at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    harness::eval(
        &tab,
        "window.__holdSearch = false; window.__releaseSearch()",
    );
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a turn's read asked for",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        harness::eval(&tab, "window.__heldReads[0].from").as_i64(),
        Some(o10),
        "the turn that last recorded the task's status is read, not the one that created it: {}",
        harness::eval(&tab, "JSON.stringify(window.__readLog)")
    );
    release_until_quiet(&tab, "turn 10 to be read");
    harness::until(
        &tab,
        "((document.querySelector('#navigatorTurns .outline-turn-row.current') || {}).dataset || {}).turnNumber === '10'",
        "the reader on turn 10",
        Duration::from_secs(10),
        STATE,
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// Type a query into the box and press Enter, as a reader does where search runs on Enter (#s278:
/// while a records-by-turn head is out), then wait until the count is an answer, not "Searching…".
fn search_on_enter(tab: &headless_chrome::Tab, query: &str) -> String {
    type_and_enter(tab, query);
    harness::until(
        tab,
        "/^\\d+ (hit|match)/.test(document.getElementById('transcriptSearchCount').textContent)",
        "the count to be an answer",
        Duration::from_secs(20),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    harness::eval(
        tab,
        "document.getElementById('transcriptSearchCount').textContent",
    )
    .as_str()
    .unwrap_or("")
    .to_string()
}

fn type_and_enter(tab: &headless_chrome::Tab, query: &str) {
    harness::eval(
        tab,
        &format!("(function(){{ var i = document.getElementById('transcriptSearchInput'); i.focus(); i.value = {query:?}; i.dispatchEvent(new Event('input', {{ bubbles: true }})); i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }})); return 1; }})()"),
    );
}

fn count_text(tab: &headless_chrome::Tab) -> String {
    harness::eval(
        tab,
        "document.getElementById('transcriptSearchCount').textContent",
    )
    .as_str()
    .unwrap_or("")
    .to_string()
}

/// #s278 (`design/slow-links.md` §7.3): with the head of a records-by-turn open still out, a search
/// runs on Enter and counts the WHOLE session — the server answers for the records the page has not
/// fetched — and the count is the one the page gives once every record is here.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_search_while_the_head_is_out_counts_the_whole_session() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2785, "by-turn-search", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "(function(){ var i = document.getElementById('transcriptSearchInput'); i.focus(); i.value = 'lorem'; i.dispatchEvent(new Event('input', { bubbles: true })); return 1; })()");
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        count_text(&tab).contains('⏎'),
        "while the head is out a search waits for Enter: {}",
        count_text(&tab)
    );
    let held = search_on_enter(&tab, "lorem");
    assert!(
        harness::eval(
            &tab,
            "document.querySelectorAll('#navigatorTurns .outline-turn-pending').length"
        )
        .as_i64()
        .unwrap_or(0)
            > 40,
        "most turns were still on their way when it counted"
    );
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(600));
    let whole = count_text(&tab);
    let n = |t: &str| t.split_whitespace().next().unwrap_or("").to_string();
    assert_eq!(
        n(&held),
        n(&whole),
        "the count with the head out is the whole session's: {held} vs {whole}"
    );
    assert!(
        n(&held).parse::<u32>().unwrap_or(0) >= 60,
        "every turn's prompt: {held}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// How many turns start in the head, before the byte the tail was read from, by the turn index.
fn head_turns(tab: &headless_chrome::Tab) -> i64 {
    harness::eval(
        tab,
        &format!("(async function(){{ var r = await fetch('/turn-index?session={SID}&epoch=1&upto=1000000'); var j = await r.json(); return (j.turns || []).filter(function (t) {{ return t.o < window.__tailFrom; }}).length; }})()"),
    )
    .as_i64()
    .expect("the head's turns in the index")
}

/// #s785 (`design/slow-links.md` §6.11): a read in the background order takes the small turns
/// before its own with it, as one range, so the head of a session of many small turns comes in a
/// handful of requests rather than one a turn; every turn still arrives whole and nothing is broken.
/// One request a turn made a session of 10,000 small turns 4,873 requests and over four minutes on a
/// desktop.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_background_read_takes_small_turns_together() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(
        2693,
        "by-turn-span",
        &session(60),
        false,
        false,
        "&headPiece=262144",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    let turns = head_turns(&tab);
    assert!(turns >= 40, "the premise: a head of many turns ({turns})");
    harness::eval(&tab, "performance.setResourceTimingBufferSize(100000); 1");
    release_until(&tab, WHOLE, "the whole head to arrive");
    let reads = harness::eval(&tab, "(window.__readLog || []).length")
        .as_i64()
        .unwrap_or(-1);
    // Each read is asked for as the one before it ends: a read that came back whole and was still
    // counted a failure waits a second or more before the next (#s274's backoff).
    let gap = harness::eval(&tab, "(function(){ var log = window.__readLog, at = window.__readT, ends = {}, worst = 0; performance.getEntriesByType('resource').forEach(function (e) { if (!/\\/records\\?/.test(e.name)) return; var f = new URL(e.name).searchParams.get('from'); (ends[f] = ends[f] || []).push(e.responseEnd); }); for (var i = 1; i < log.length; i++) { var prev = (ends[String(log[i - 1])] || []).filter(function (t) { return t <= at[i]; }); if (prev.length) worst = Math.max(worst, at[i] - Math.max.apply(null, prev)); } return Math.round(worst); })()").as_i64().unwrap_or(-1);
    assert!(
        (0..600).contains(&gap),
        "each read is asked for as the one before it ends, with no retry's wait between: the longest gap was {gap} ms"
    );
    assert!(
        reads >= 1 && reads * 2 <= turns,
        "{turns} turns of the head came in {reads} reads, where a read in the background order takes the turns before its own: {}",
        harness::eval(&tab, STATE)
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s789: once every turn of a records-by-turn head is read and taken as it arrives, the head ends
/// and the page searches as the reader types, as a session read whole does. A turn was marked read
/// only after its range's stream ended, while the page took the last piece as it came: the head
/// never ended, and search waited for Enter for the life of the page.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_head_read_by_turn_ends_and_search_answers_as_you_type() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2692, "by-turn-head-ends", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    let typed = "(function(q){ var i = document.getElementById('transcriptSearchInput'); i.focus(); i.value = q; i.dispatchEvent(new Event('input', { bubbles: true })); return 1; })";
    harness::eval(&tab, &format!("{typed}('lorem')"));
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        count_text(&tab).contains('⏎'),
        "the premise: while the head is out a search waits for Enter: {}",
        count_text(&tab)
    );
    harness::eval(&tab, &format!("{typed}('')"));
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(600));
    harness::eval(&tab, &format!("{typed}('lorem')"));
    harness::until(
        &tab,
        "/^\\d+ (hit|match)/.test(document.getElementById('transcriptSearchCount').textContent)",
        "with the whole head in, a search answers as the reader types, with no Enter",
        Duration::from_secs(5),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s278: a step onto a hit whose turn is still on its way reads that turn and lands on the hit's
/// own mark once it is here.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_step_to_a_hit_still_on_its_way_lands_on_its_mark() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2786, "by-turn-step", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    let count = search_on_enter(&tab, "question 5:");
    assert!(count.starts_with("1 hit"), "one turn's prompt: {count}");
    release_until(
        &tab,
        "(function(){ var m = document.querySelector('mark.search-mark.current'); if (!m) return false; var s = document.querySelector('.transcript').getBoundingClientRect(), r = m.getBoundingClientRect(); return r.top >= s.top && r.bottom <= s.bottom; })()",
        "the step to land on the hit's mark once its turn is here",
    );
    let mark = harness::eval(
        &tab,
        "(document.querySelector('mark.search-mark.current') || {}).textContent || ''",
    );
    assert_eq!(
        mark.as_str().map(str::to_lowercase).as_deref(),
        Some("question 5:")
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s1336: a step asked for while the server still looks for the matches is made once they are here,
/// though the reader pressed on the text meanwhile, which moves nothing. The turn it goes to is then
/// read, with another press while it is on its way.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_step_waiting_for_its_answer_outlives_a_press_on_the_text() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(9540, "by-turn-step-press", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    let press = |when: &str| {
        let at = harness::probe(
            &tab,
            "(function(){ var r = document.querySelector('.transcript').getBoundingClientRect(); return { x: r.left + 6, y: r.top + r.height / 2 }; })()",
        );
        let y = "Math.round(document.querySelector('.transcript').scrollTop)";
        let before = harness::eval(&tab, y);
        harness::mouse_click(&tab, at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
        assert_eq!(
            harness::eval(&tab, y),
            before,
            "the premise: a press moves nothing, {when}"
        );
    };
    harness::eval(&tab, "window.__holdSearch = true");
    type_and_enter(&tab, "question 5:");
    harness::until(
        &tab,
        "window.__heldSearch.length > 0",
        "the search to ask the server",
        Duration::from_secs(10),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    press("the answer still out");
    harness::eval(&tab, "window.__releaseSearch()");
    harness::until(
        &tab,
        "document.getElementById('toast').textContent.indexOf('Still loading') >= 0",
        "the step to be made once the answer is here, its turn still on its way",
        Duration::from_secs(10),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    press("the turn on its way");
    release_until(
        &tab,
        "(function(){ var m = document.querySelector('mark.search-mark.current'); if (!m) return false; var s = document.querySelector('.transcript').getBoundingClientRect(), r = m.getBoundingClientRect(); return r.top >= s.top && r.bottom <= s.bottom; })()",
        "the step to land on the hit's mark once its turn is here",
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s278: the filter's matches (`o(B):`, Bash calls) count the records still on their way, as the
/// server finds them, and equal the count once every record is here.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_filter_counts_records_still_on_their_way() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2787, "by-turn-filter", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    // While the server's answer is on its way the count says so, never the tail's part of it.
    harness::eval(&tab, "window.__holdSearch = true");
    type_and_enter(&tab, "o(B):");
    harness::until(
        &tab,
        "window.__heldSearch.length > 0",
        "the filter to ask the server",
        Duration::from_secs(10),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        count_text(&tab),
        "Searching…",
        "no partial count while the answer is out"
    );
    assert_eq!(
        harness::eval(&tab, "window.__heldSearch.length").as_i64(),
        Some(1),
        "one ask for one filter"
    );
    harness::eval(&tab, "window.__releaseSearch()");
    harness::until(
        &tab,
        "/^\\d+ (hit|match)/.test(document.getElementById('transcriptSearchCount').textContent)",
        "the count to be an answer",
        Duration::from_secs(20),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    let held = count_text(&tab);
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(600));
    let whole = count_text(&tab);
    let n = |t: &str| t.split_whitespace().next().unwrap_or("").to_string();
    assert_eq!(
        n(&held),
        n(&whole),
        "the filter's count with the head out is the whole session's: {held} vs {whole}"
    );
    assert!(n(&held).parse::<u32>().unwrap_or(0) > 0, "{held}");
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// A search a control starts submits the box as it stands (#s278): text typed but not entered, then
/// whole words pressed, is searched — and its count lands with the server's answer, never left at
/// "Searching…" by the typed text it submitted.
#[test]
#[ignore]
fn a_search_a_control_starts_counts_once_its_answer_lands() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2788, "by-turn-control", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "(function(){ var i = document.getElementById('transcriptSearchInput'); i.focus(); i.value = 'lorem'; i.dispatchEvent(new Event('input', { bubbles: true })); return 1; })()");
    std::thread::sleep(Duration::from_millis(400));
    assert!(count_text(&tab).contains('⏎'), "{}", count_text(&tab));
    harness::eval(&tab, "window.__holdSearch = true");
    harness::eval(
        &tab,
        "document.getElementById('transcriptWholeWords').click()",
    );
    harness::until(
        &tab,
        "window.__heldSearch.length > 0",
        "whole words to ask the server",
        Duration::from_secs(10),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    assert_eq!(count_text(&tab), "Searching…");
    harness::eval(&tab, "window.__releaseSearch()");
    harness::until(
        &tab,
        "/^\\d+ (hit|match)/.test(document.getElementById('transcriptSearchCount').textContent)",
        "the count to land with the answer",
        Duration::from_secs(20),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    let held = count_text(&tab);
    release_until(&tab, WHOLE, "the whole head to arrive");
    std::thread::sleep(Duration::from_millis(600));
    let n = |t: &str| t.split_whitespace().next().unwrap_or("").to_string();
    assert_eq!(
        n(&held),
        n(&count_text(&tab)),
        "the count the control's search landed is the whole session's"
    );
    assert!(n(&held).parse::<u32>().unwrap_or(0) >= 60, "{held}");
}

/// The step arrows enter text typed and not yet entered, as Enter does (#s278): ↓ over typed text
/// counts the whole session and lands on a hit, rather than stepping the last query's hits.
#[test]
#[ignore]
fn an_arrow_over_typed_text_enters_it_first() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2789, "by-turn-arrow", &session(60), false, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the placeholders laid out",
        Duration::from_secs(10),
        STATE,
    );
    harness::eval(&tab, "(function(){ var i = document.getElementById('transcriptSearchInput'); i.focus(); i.value = 'lorem'; i.dispatchEvent(new Event('input', { bubbles: true })); return 1; })()");
    std::thread::sleep(Duration::from_millis(400));
    assert!(count_text(&tab).contains('⏎'), "{}", count_text(&tab));
    harness::eval(&tab, "document.getElementById('findNext').click()");
    harness::until(
        &tab,
        "/^\\d+ (hit|match)/.test(document.getElementById('transcriptSearchCount').textContent) && !!document.querySelector('mark.search-mark.current')",
        "the arrow to enter the text, count it and land on a hit",
        Duration::from_secs(20),
        "document.getElementById('transcriptSearchCount').textContent",
    );
    let n = count_text(&tab)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .parse::<u32>()
        .unwrap_or(0);
    assert!(n >= 60, "the whole session's hits: {}", count_text(&tab));
}

/// #s753 (Hong, on the iOS app: an open Turns sheet on a session of about 10,000 turns, read by turn
/// and growing, took no tap). The Turns pane wrote ALL its rows at every records change, and each
/// piece of the head is one, so shown in a phone's sheet every fill restyled and laid out the whole
/// list: about 250ms in Chrome on a desktop, 1.3-1.7s in Safari on the iOS Simulator. A fill now
/// replaces only the rows it changed: a row far from it is the same element afterwards, the rows
/// it filled are no longer marked as coming, and a render that changes nothing writes nothing.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_fill_rewrites_only_the_turns_pane_rows_it_changed() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(2766, "by-turn-rows", &session(120), true, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    tab.find_element("#phonePane-turns")
        .unwrap()
        .click()
        .unwrap();
    harness::until(
        &tab,
        "!document.getElementById('phonePaneMenu').hidden && document.getElementById('phonePaneMenu').contains(document.getElementById('navigatorTurns'))",
        "the Turns sheet open with the list in it",
        Duration::from_secs(10),
        STATE,
    );
    // Mark the first row, which no fill from the tail backwards reaches first, and count what is
    // written into the list from here on.
    let marked = harness::eval(
        &tab,
        "(function(){ var list = document.getElementById('navigatorTurns'); window.__firstRow = list.querySelector('.outline-turn-row'); window.__rowWrites = { added: 0, removed: 0 }; new MutationObserver(function (records) { records.forEach(function (r) { window.__rowWrites.added += r.addedNodes.length; window.__rowWrites.removed += r.removedNodes.length; }); }).observe(list, { childList: true }); return window.__firstRow.classList.contains('outline-turn-pending') && window.__firstRow.dataset.turnNumber; })()",
    );
    assert_eq!(
        marked,
        "1",
        "the first row is turn 1, still coming: {}",
        state(&tab)
    );
    let before = state(&tab);
    harness::eval(&tab, "window.__release(1)");
    harness::until(
        &tab,
        &format!(
            "document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {}",
            before["pending"]
        ),
        "a piece of the head filled in",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let after = harness::probe(
        &tab,
        "{ kept: window.__firstRow.isConnected, still: window.__firstRow.classList.contains('outline-turn-pending'), writes: window.__rowWrites, rows: document.querySelectorAll('#navigatorTurns .outline-turn-row').length, pending: document.querySelectorAll('#navigatorTurns .outline-turn-pending').length }",
    );
    let filled = before["pending"].as_i64().unwrap() - after["pending"].as_i64().unwrap();
    assert!(
        after["kept"] == true
            && after["still"] == true
            && after["rows"] == before["rows"]
            && after["writes"]["added"].as_i64() == Some(filled)
            && after["writes"]["removed"].as_i64() == Some(filled),
        "a fill replaces the rows it filled in ({filled}) and keeps every other row: {after}"
    );
    // A new turn adds its row and writes no other.
    harness::eval(&tab, "window.__rowWrites = { added: 0, removed: 0 }; 'ok'");
    harness::append(
        &path,
        &harness::user_at("one more question", &harness::rfc3339_secs_ago(0)),
    );
    harness::until(
        &tab,
        &format!(
            "document.querySelectorAll('#navigatorTurns .outline-turn-row').length === {}",
            before["rows"].as_i64().unwrap() + 1
        ),
        "the new turn's row",
        Duration::from_secs(10),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(400));
    let grown = harness::probe(
        &tab,
        "{ kept: window.__firstRow.isConnected, writes: window.__rowWrites }",
    );
    assert!(
        grown["kept"] == true && grown["writes"]["added"] == 1 && grown["writes"]["removed"] == 0,
        "a new turn adds its own row and writes no other: {grown}"
    );
}

/// Stamps on the page's clock each `/pull` reply that carries `mark`, in `window.__marked` (#s758):
/// how a case knows a tailed turn reached the page while the page holds it back from the transcript.
/// And when `mark` is first drawn in the transcript, in `window.__drawnAt`. One wrapper and one
/// observer, however often it is called: a later call only names the new mark and starts over.
fn watch_pulls_for(tab: &headless_chrome::Tab, mark: &str) {
    harness::eval(
        tab,
        &format!(
            "(function(){{ window.__mark = {mark:?}; window.__marked = []; window.__drawnAt = null; if (window.__watching) return 'ok'; window.__watching = true; var real = window.fetch; window.fetch = function (input, init) {{ var url = String(input && input.url || input); return real.apply(this, arguments).then(function (r) {{ if (url.indexOf('/pull?') >= 0) {{ var m = window.__mark; r.clone().text().then(function (b) {{ if (m === window.__mark && b.indexOf(m) >= 0) window.__marked.push(performance.now()); }}); }} return r; }}); }}; var t = document.querySelector('.transcript'); new MutationObserver(function () {{ if (window.__drawnAt == null && t.textContent.indexOf(window.__mark) >= 0) window.__drawnAt = performance.now(); }}).observe(t, {{ subtree: true, childList: true, characterData: true }}); return 'ok'; }})()"
        ),
    );
}

/// #s758: nor is the transcript remounted under a finger. On iOS 27.0 every lost tap of 100 on the
/// dock (hd-replay, a live session filling by turn, a task moved every 0.5 s to 1 s) had the window
/// remounted between its touchstart and touchend. So a records change that comes while a finger is
/// down waits, as the outline panes do (#s753): lifted with no click it goes in 400ms after the lift;
/// a tap's lands once its click has been handled, after it and well before those 400ms. Chrome has no
/// such observer, so the case holds the rule: no write to the transcript between the press and the
/// click, and the turn drawn after it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_on_the_page_holds_the_transcript_until_its_click() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(
        2769,
        "by-turn-finger-transcript",
        &session(120),
        true,
        false,
        "",
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    // Every write to the transcript, the presses, lifts and clicks, each stamped on the page's
    // clock; and where the finger goes: the dock's Turns glyph.
    let at = harness::probe(
        &tab,
        "(function(){ var t = document.querySelector('.transcript'); window.__writes = []; window.__downs = []; window.__lifts = []; window.__clicks = []; new MutationObserver(function (rs) { window.__writes.push(performance.now()); }).observe(t, { subtree: true, childList: true, attributes: true, characterData: true }); addEventListener('pointerdown', function (e) { if (e.pointerType === 'touch') window.__downs.push(performance.now()); }, true); addEventListener('pointerup', function (e) { if (e.pointerType === 'touch') window.__lifts.push(performance.now()); }, true); addEventListener('click', function () { window.__clicks.push(performance.now()); }, true); var r = document.getElementById('phonePane-turns').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()",
    );
    let point = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    let stamps = "JSON.stringify({ writes: window.__writes, downs: window.__downs, lifts: window.__lifts, clicks: window.__clicks, marked: window.__marked, drawnAt: window.__drawnAt, drawn: [document.querySelector('.transcript').textContent.includes('a turn tailed under a press'), document.querySelector('.transcript').textContent.includes('a turn tailed under a tap')] })";
    let read = |tab: &headless_chrome::Tab| -> serde_json::Value {
        serde_json::from_str(harness::eval(tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default()
    };
    // Each part starts from a quiet transcript: nothing written for 600ms.
    let quiet = |tab: &headless_chrome::Tab| {
        harness::until(
            tab,
            "window.__writes.length === 0 || performance.now() - window.__writes[window.__writes.length - 1] > 600",
            "a quiet transcript",
            Duration::from_secs(10),
            stamps,
        );
        harness::eval(
            tab,
            "window.__writes = []; window.__downs = []; window.__lifts = []; window.__clicks = []; 'ok'",
        );
    };
    // The writes from the first press on.
    let since_down = |v: &serde_json::Value| -> Vec<f64> {
        let down = v["downs"][0].as_f64().unwrap_or(f64::INFINITY);
        v["writes"]
            .as_array()
            .map(|w| {
                w.iter()
                    .filter_map(|t| t.as_f64())
                    .filter(|t| *t >= down)
                    .collect()
            })
            .unwrap_or_default()
    };

    // A press with no click (its touchend's default prevented, as a scroll's is), and a turn the
    // session tails while the finger is down: it reaches the page and is not drawn.
    quiet(&tab);
    watch_pulls_for(&tab, "a turn tailed under a press");
    harness::eval(&tab, "addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 'ok'");
    finger(&tab, Some(point));
    harness::append(
        &path,
        &harness::user_at("a turn tailed under a press", &harness::rfc3339_secs_ago(0)),
    );
    harness::until(
        &tab,
        "window.__marked.length > 0",
        "the turn tailed under the press, at the page while the finger is down",
        Duration::from_secs(4),
        stamps,
    );
    std::thread::sleep(Duration::from_millis(450));
    let held = read(&tab);
    assert!(
        since_down(&held).is_empty() && held["drawn"][0] == false,
        "a turn tailed under a finger writes nothing to the transcript while it is down: {held}"
    );
    finger(&tab, None);
    harness::until(
        &tab,
        "document.querySelector('.transcript').textContent.includes('a turn tailed under a press')",
        "the turn that waited, drawn once the finger lifted",
        Duration::from_secs(5),
        stamps,
    );
    let lifted = read(&tab);
    let drawn = lifted["drawnAt"].as_f64().unwrap_or(f64::NAN);
    let lift = lifted["lifts"][0].as_f64().unwrap_or(f64::NAN);
    assert!(
        lifted["clicks"].as_array().is_some_and(|c| c.is_empty())
            && drawn - lift >= 350.0
            && drawn - lift < 1500.0,
        "with no click, the turn that waited is drawn 400ms after the lift: {lifted}"
    );

    // A tap: a turn tailed while the finger is down, then the lift and its click 30ms on (sent from
    // the page, as the panes' case does). The turn is drawn after the click, well before the 400ms.
    quiet(&tab);
    watch_pulls_for(&tab, "a turn tailed under a tap");
    harness::eval(&tab, "addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); addEventListener('pointerup', function (e) { if (e.pointerType === 'touch') setTimeout(function () { document.getElementById('phonePane-turns').click(); }, 30); }, { capture: true, once: true }); 'ok'");
    finger(&tab, Some(point));
    harness::append(
        &path,
        &harness::user_at("a turn tailed under a tap", &harness::rfc3339_secs_ago(0)),
    );
    harness::until(
        &tab,
        "window.__marked.length > 0",
        "the turn tailed under the tap, at the page while the finger is down",
        Duration::from_secs(4),
        stamps,
    );
    std::thread::sleep(Duration::from_millis(450));
    let down = read(&tab);
    assert!(
        since_down(&down).is_empty() && down["drawn"][1] == false,
        "the tap's turn too wrote nothing to the transcript while the finger was down: {down}"
    );
    finger(&tab, None);
    harness::until(
        &tab,
        "window.__clicks.length > 0 && document.querySelector('.transcript').textContent.includes('a turn tailed under a tap')",
        "the tap's turn, drawn once its click came",
        Duration::from_secs(5),
        stamps,
    );
    let tapped = read(&tab);
    let (lift, click) = (
        tapped["lifts"][0].as_f64().unwrap_or(f64::NAN),
        tapped["clicks"][0].as_f64().unwrap_or(f64::NAN),
    );
    let first = since_down(&tapped).first().copied().unwrap_or(f64::NAN);
    let drawn = tapped["drawnAt"].as_f64().unwrap_or(f64::NAN);
    assert!(
        first >= click && drawn >= click && drawn - lift < 350.0 && click - lift < 300.0,
        "nothing is written to the transcript before the tap's click, and the turn goes in right after it: {tapped}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
}

/// #s758: a press holds the session's changes back no longer than 2 s (`TOUCH_HOLD_MAX`), on a timer
/// of its own: a finger that rests on the dock while a turn is tailed sees the turn drawn about 2 s
/// after it reached the page, the finger still down, not when the press itself gives up (5 s) or
/// another change comes; and the next press, once that one is let go, holds again.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_resting_on_the_page_holds_the_transcript_no_longer_than_its_cap() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(2697, "by-turn-finger-cap", &session(120), true, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    let at = harness::probe(
        &tab,
        "(function(){ var t = document.querySelector('.transcript'); window.__writes = []; window.__downs = []; window.__lifts = []; new MutationObserver(function () { window.__writes.push(performance.now()); }).observe(t, { subtree: true, childList: true, attributes: true, characterData: true }); addEventListener('pointerdown', function (e) { if (e.pointerType === 'touch') window.__downs.push(performance.now()); }, true); addEventListener('pointerup', function (e) { if (e.pointerType === 'touch') window.__lifts.push(performance.now()); }, true); var r = document.getElementById('phonePane-turns').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()",
    );
    let point = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    let stamps = "JSON.stringify({ marked: window.__marked, drawnAt: window.__drawnAt, downs: window.__downs, lifts: window.__lifts })";
    harness::until(
        &tab,
        "window.__writes.length === 0 || performance.now() - window.__writes[window.__writes.length - 1] > 600",
        "a quiet transcript",
        Duration::from_secs(10),
        stamps,
    );
    watch_pulls_for(&tab, "a turn held past the cap");
    harness::eval(&tab, "addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 'ok'");
    finger(&tab, Some(point));
    harness::append(
        &path,
        &harness::user_at("a turn held past the cap", &harness::rfc3339_secs_ago(0)),
    );
    harness::until(
        &tab,
        "window.__marked.length > 0",
        "the turn at the page while the finger is down",
        Duration::from_secs(4),
        stamps,
    );
    // The press gives up on its own 5 s after it began; a turn that reached the page much later than
    // the press could be drawn by that rather than by the cap, and the two could not be told apart.
    let early: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default();
    let came = early["marked"][0].as_f64().unwrap_or(f64::NAN)
        - early["downs"][0].as_f64().unwrap_or(f64::NAN);
    // 4.5 s from the press (below) less 2.6 s from the page (below): later, and the bounds overlap.
    assert!(
        came < 1900.0,
        "the turn reached the page {came:.0}ms after the press (a slow box): too late to tell the cap from the press giving up: {early}"
    );
    // Drawn by the cap, while the finger is still down: well before the press would give up.
    harness::until(
        &tab,
        "window.__drawnAt != null",
        "the turn drawn by the cap, the finger still down",
        Duration::from_millis(3500),
        stamps,
    );
    let capped: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default();
    finger(&tab, None);
    let (marked, drawn, down) = (
        capped["marked"][0].as_f64().unwrap_or(f64::NAN),
        capped["drawnAt"].as_f64().unwrap_or(f64::NAN),
        capped["downs"][0].as_f64().unwrap_or(f64::NAN),
    );
    assert!(
        capped["lifts"].as_array().is_some_and(|l| l.is_empty())
            && drawn - marked >= 1700.0
            && drawn - marked < 2600.0
            && drawn - down < 4500.0,
        "a held turn is drawn about 2 s after it reached the page, the finger still down, before the press gives up: {capped}"
    );
    assert_eq!(
        harness::eval(&tab, VIOLATIONS).as_str(),
        Some("[]"),
        "no invariant broken"
    );
    // A press after one that reached its cap holds again: the cap ended that press, not the rule.
    // Once the capped press is let go (400ms after a lift with no click), on the page's own clock: a
    // press before its release would go on with the capped run, which holds nothing.
    harness::until(
        &tab,
        "window.__lifts.length > 0 && performance.now() - window.__lifts[0] > 1200",
        "the capped press let go",
        Duration::from_secs(5),
        stamps,
    );
    watch_pulls_for(&tab, "a turn held by the next press");
    harness::eval(&tab, "window.__downs = []; window.__lifts = []; addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 'ok'");
    finger(&tab, Some(point));
    harness::append(
        &path,
        &harness::user_at(
            "a turn held by the next press",
            &harness::rfc3339_secs_ago(0),
        ),
    );
    harness::until(
        &tab,
        "window.__marked.length > 0",
        "the next turn at the page while the next finger is down",
        Duration::from_secs(4),
        stamps,
    );
    std::thread::sleep(Duration::from_millis(450));
    let held: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default();
    assert!(
        held["drawnAt"].is_null(),
        "the press after a capped one holds the next turn while it is down: {held}"
    );
    finger(&tab, None);
    harness::until(
        &tab,
        "window.__drawnAt != null",
        "the next turn drawn after the lift",
        Duration::from_secs(3),
        stamps,
    );
    let after: serde_json::Value =
        serde_json::from_str(harness::eval(&tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default();
    let since_lift = after["drawnAt"].as_f64().unwrap_or(f64::NAN)
        - after["lifts"][0].as_f64().unwrap_or(f64::NAN);
    assert!(
        (350.0..1500.0).contains(&since_lift),
        "lifted with no click, the next press lets the turn in about 400ms after the lift: {after}"
    );
}

/// #s753 under #s758: with the transcript's changes held under a finger too, the panes' own hold is
/// still what the click's dispatch writes. The turn index landing under a finger renders the panes
/// itself (`indexed`), apart from any records change: nothing of the list is written while the finger
/// is down, and the tap's click writes it in its own dispatch, before its handlers, not on the timer
/// that brings the transcript's change after them.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_holds_a_pane_render_the_index_asks_for_and_its_click_writes_it() {
    let _serial = serial();
    let (_m, _b, tab, _) = open(2765, "by-turn-finger-index", &session(120), true, true, "");
    harness::until(
        &tab,
        "document.querySelector('.turn.pending-head') && window.__heldIndex.length === 1",
        "the short card while the index is held",
        Duration::from_secs(10),
        STATE,
    );
    tab.find_element("#phonePane-turns")
        .unwrap()
        .click()
        .unwrap();
    harness::until(
        &tab,
        "!document.getElementById('phonePaneMenu').hidden && document.getElementById('phonePaneMenu').contains(document.getElementById('navigatorTurns'))",
        "the Turns sheet open with the list in it",
        Duration::from_secs(10),
        STATE,
    );
    let at = harness::probe(
        &tab,
        "(function(){ var r = document.querySelector('#phonePaneMenu .phone-pane-head strong').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()",
    );
    let point = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    // The tap's click, 30ms after its lift and sent from the page; whether its own dispatch rewrote
    // the list, read as soon as it returns.
    harness::eval(
        &tab,
        "(function(){ window.__inClick = null; addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); addEventListener('pointerup', function (e) { if (e.pointerType !== 'touch') return; setTimeout(function () { var list = document.getElementById('navigatorTurns'); var before = list.innerHTML; document.querySelector('#phonePaneMenu .phone-pane-head strong').click(); window.__inClick = list.innerHTML !== before; }, 30); }, { capture: true, once: true }); return 'ok'; })()",
    );
    let pending = "document.querySelectorAll('#navigatorTurns .outline-turn-pending').length";
    assert_eq!(
        harness::eval(&tab, pending).as_i64(),
        Some(0),
        "no turn listed as on its way before the index lands"
    );
    finger(&tab, Some(point));
    harness::eval(&tab, "window.__releaseIndex()");
    harness::until(
        &tab,
        "window.__heldIndex.length === 0",
        "the index released under the finger",
        Duration::from_secs(5),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(450));
    assert_eq!(
        harness::eval(&tab, pending).as_i64(),
        Some(0),
        "the index landing under a finger writes nothing to the list while it is down: {}",
        harness::eval(&tab, STATE)
    );
    finger(&tab, None);
    harness::until(
        &tab,
        "window.__inClick !== null",
        "the tap's click",
        Duration::from_secs(5),
        STATE,
    );
    assert_eq!(
        harness::eval(&tab, "window.__inClick").as_bool(),
        Some(true),
        "the click's own dispatch writes the list the index asked for: {}",
        harness::eval(&tab, STATE)
    );
    assert!(
        harness::eval(&tab, pending).as_i64().unwrap_or(0) > 0,
        "the turns still on their way listed once the click came: {}",
        harness::eval(&tab, STATE)
    );
}

/// A finger's touch at `(x, y)`: down (`Some`) or lifted (`None`), and nothing else.
fn finger(tab: &headless_chrome::Tab, at: Option<(f64, f64)>) {
    use headless_chrome::protocol::cdp::Input::{
        DispatchTouchEvent, DispatchTouchEventTypeOption as Touch, TouchPoint,
    };
    let (kind, points) = match at {
        Some((x, y)) => (
            Touch::TouchStart,
            vec![TouchPoint {
                x,
                y,
                radius_x: None,
                radius_y: None,
                rotation_angle: None,
                force: None,
                tangential_pressure: None,
                tilt_x: None,
                tilt_y: None,
                twist: None,
                id: Some(0.0),
            }],
        ),
        None => (Touch::TouchEnd, Vec::new()),
    };
    tab.call_method(DispatchTouchEvent {
        Type: kind,
        touch_points: points,
        modifiers: None,
        timestamp: None,
    })
    .expect("the finger's touch");
}

/// #s753, the click (hd-replay on the AM walk iPhone, iOS 27.0, a touch synthesized at the screen
/// point): iOS WebKit withholds a tap's click when what is shown changes just after the tap's
/// synthetic mousemove, and with the Turns sheet open over a session read by turn the head replaced
/// a shown row about every 39ms, so the glyph's second tap got its touchend and no click, every time.
/// The outline panes now write nothing from a finger's press until its click, or 400ms after it lifts
/// without one. Chrome has no such observer, so the case holds that rule: a piece of the head released
/// under a finger changes nothing in the shown list; lifted with no click, it lands 400ms after the
/// lift; a second piece under a finger that then taps lands as the tap's click is dispatched, not
/// before and not 400ms on.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_on_the_page_holds_the_outline_panes_until_its_click() {
    let _serial = serial();
    let (_m, _b, tab, path) = open(9441, "by-turn-finger", &session(120), true, false, "");
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    tab.find_element("#phonePane-turns")
        .unwrap()
        .click()
        .unwrap();
    harness::until(
        &tab,
        "!document.getElementById('phonePaneMenu').hidden && document.getElementById('phonePaneMenu').contains(document.getElementById('navigatorTurns'))",
        "the Turns sheet open with the list in it",
        Duration::from_secs(10),
        STATE,
    );
    // Every write to the list, the finger's lifts and the clicks, each stamped on the page's clock.
    let at = harness::probe(
        &tab,
        "(function(){ var list = document.getElementById('navigatorTurns'); window.__listWrites = []; window.__lifts = []; window.__clicks = []; new MutationObserver(function (rs) { window.__listWrites.push(performance.now()); }).observe(list, { childList: true, subtree: true, attributes: true, characterData: true }); addEventListener('pointerup', function (e) { if (e.pointerType === 'touch') window.__lifts.push(performance.now()); }, true); addEventListener('click', function () { window.__clicks.push(performance.now()); }, true); var r = document.querySelector('#phonePaneMenu .phone-pane-head strong').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()",
    );
    let point = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    let stamps = "JSON.stringify({ writes: window.__listWrites, lifts: window.__lifts, clicks: window.__clicks, pending: document.querySelectorAll('#navigatorTurns .outline-turn-pending').length, sheet: !document.getElementById('phonePaneMenu').hidden })";
    let read = |tab: &headless_chrome::Tab| -> serde_json::Value {
        serde_json::from_str(harness::eval(tab, stamps).as_str().unwrap_or("{}"))
            .unwrap_or_default()
    };

    // A finger down on the sheet's title, a piece of the head released under it, and a turn the
    // session tails: both reach the page and wait (#s758), and nothing of the list moves, not even
    // the current row's mark (`updateOutlineFocus` waits with the render).
    let pending = state(&tab)["pending"].as_i64().unwrap();
    watch_pulls_for(&tab, "a turn under the finger");
    finger(&tab, Some(point));
    harness::eval(&tab, "window.__release(1)");
    harness::append(
        &path,
        &harness::user_at("a turn under the finger", &harness::rfc3339_secs_ago(0)),
    );
    // The transcript holds it too while the finger is down (#s758), so its reaching the page is
    // read off the pull that carried it.
    harness::until(
        &tab,
        "window.__marked.length > 0",
        "the turn the session tailed, at the page while the finger is down (within the hold's 5s cap)",
        Duration::from_secs(4),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(450));
    let held = read(&tab);
    assert!(
        held["writes"].as_array().is_some_and(|w| w.is_empty())
            && held["pending"] == pending
            && held["sheet"] == true,
        "a piece of the head that came under a finger wrote nothing to the shown list: {held}"
    );
    // Lifted with no click (its touchend's default prevented, as a scroll's is): it lands 400ms on.
    harness::eval(&tab, "addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 'ok'");
    finger(&tab, None);
    harness::until(
        &tab,
        &format!("window.__listWrites.length > 0 && document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {pending}"),
        "the piece that waited, written once the finger lifted",
        Duration::from_secs(5),
        stamps,
    );
    harness::until(
        &tab,
        "(function(){ var last = [...document.querySelectorAll('#navigatorTurns .outline-turn-row')].pop(); return !!last && last.classList.contains('current'); })()",
        "the turn tailed under the finger marked current once it lifted (the mark waited, it was not lost)",
        Duration::from_secs(5),
        stamps,
    );
    let lifted = read(&tab);
    let (lift, first) = (
        lifted["lifts"][0].as_f64().unwrap(),
        lifted["writes"][0].as_f64().unwrap(),
    );
    assert!(
        lifted["clicks"].as_array().is_some_and(|c| c.is_empty())
            && first - lift >= 350.0
            && first - lift < 1500.0,
        "with no click, what waited is written 400ms after the lift: {lifted}"
    );

    // A tap: a piece released under the finger and come in while it is down (as the first part's
    // did, which the old code wrote within this wait), then the lift and its click at once. It lands
    // as the click is dispatched, well before the 400ms after the lift would have let it.
    harness::eval(
        &tab,
        "window.__listWrites = []; window.__lifts = []; window.__clicks = []; addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); 'ok'",
    );
    let pending = state(&tab)["pending"].as_i64().unwrap();
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "another piece of the head held by the shim",
        Duration::from_secs(10),
        STATE,
    );
    let reads = harness::eval(&tab, "window.__readLog.length")
        .as_i64()
        .unwrap();
    finger(&tab, Some(point));
    harness::eval(&tab, "window.__release(1)");
    harness::until(
        &tab,
        &format!("window.__readLog.length > {reads}"),
        "the piece handed over under the finger, and the next read asked for",
        Duration::from_secs(5),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(450));
    let down = read(&tab);
    assert!(
        down["writes"].as_array().is_some_and(|w| w.is_empty()),
        "the second piece too wrote nothing to the list while the finger was down: {down}"
    );
    // The tap's click, 30ms after its lift as the page hears it: sent from the page, since a CDP
    // round trip on a loaded runner took 316ms, which let the 400ms after the lift come first.
    harness::eval(&tab, "addEventListener('pointerup', function (e) { if (e.pointerType === 'touch') setTimeout(function () { document.querySelector('#phonePaneMenu .phone-pane-head strong').click(); }, 30); }, { capture: true, once: true }); 'ok'");
    finger(&tab, None);
    harness::until(
        &tab,
        &format!("window.__clicks.length > 0 && document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {pending}"),
        "the piece that waited, written once the tap's click came",
        Duration::from_secs(5),
        stamps,
    );
    let tapped = read(&tab);
    let (lift, click, first) = (
        tapped["lifts"][0].as_f64().unwrap(),
        tapped["clicks"][0].as_f64().unwrap(),
        tapped["writes"][0].as_f64().unwrap(),
    );
    assert!(
        // What waited is written in the click's own dispatch, by a listener ahead of the one that
        // stamps it, so the write may read a hair before the click.
        tapped["sheet"] == true
            && first - click > -50.0
            && first - click < 100.0
            && click - lift < 300.0,
        "nothing is written before the tap's click, and what waited is written as it is dispatched: {tapped}"
    );

    // Two fingers down, the first lifted: the second's press is still held (pointer events made in
    // the page, since a CDP touch cannot lift one finger of two).
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a third piece of the head held by the shim",
        Duration::from_secs(10),
        STATE,
    );
    let pending = state(&tab)["pending"].as_i64().unwrap();
    let reads = harness::eval(&tab, "window.__readLog.length")
        .as_i64()
        .unwrap();
    let press = |kind: &str, id: u32, primary: bool| {
        harness::eval(&tab, &format!("(function(){{ document.querySelector('#phonePaneMenu .phone-pane-head strong').dispatchEvent(new PointerEvent('{kind}', {{ pointerType: 'touch', pointerId: {id}, isPrimary: {primary}, bubbles: true, cancelable: true }})); return 'ok'; }})()"));
    };
    harness::eval(
        &tab,
        "window.__listWrites = []; window.__lifts = []; window.__clicks = []; 'ok'",
    );
    press("pointerdown", 11, true);
    press("pointerdown", 12, false);
    press("pointerup", 11, true);
    harness::eval(&tab, "window.__release(1)");
    harness::until(
        &tab,
        &format!("window.__readLog.length > {reads}"),
        "the third piece handed over",
        Duration::from_secs(5),
        STATE,
    );
    std::thread::sleep(Duration::from_millis(600));
    let one = read(&tab);
    assert!(
        one["writes"].as_array().is_some_and(|w| w.is_empty()),
        "one finger of two lifted leaves the list held for the other: {one}"
    );
    press("pointerup", 12, false);
    harness::until(
        &tab,
        &format!("window.__listWrites.length > 0 && document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {pending}"),
        "the piece that waited, written once the second finger lifted",
        Duration::from_secs(5),
        stamps,
    );
    let both = read(&tab);
    let (lift, first) = (
        both["lifts"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_f64()
            .unwrap(),
        both["writes"][0].as_f64().unwrap(),
    );
    assert!(
        first - lift >= 350.0 && first - lift < 1500.0,
        "with both fingers lifted, what waited is written 400ms on: {both}"
    );

    // A finger whose lift went unheard, then a new tap: a primary touch has no other down with it,
    // so its lift lets go 400ms on, not at the 5s cap.
    harness::until(
        &tab,
        "window.__heldReads.length >= 1",
        "a fourth piece of the head held by the shim",
        Duration::from_secs(10),
        STATE,
    );
    let pending = state(&tab)["pending"].as_i64().unwrap();
    let reads = harness::eval(&tab, "window.__readLog.length")
        .as_i64()
        .unwrap();
    harness::eval(
        &tab,
        "window.__listWrites = []; window.__lifts = []; window.__clicks = []; 'ok'",
    );
    press("pointerdown", 21, true);
    press("pointerdown", 22, true);
    press("pointerup", 22, true);
    harness::eval(&tab, "window.__release(1)");
    harness::until(
        &tab,
        &format!("window.__readLog.length > {reads}"),
        "the fourth piece handed over",
        Duration::from_secs(5),
        STATE,
    );
    harness::until(
        &tab,
        &format!("window.__listWrites.length > 0 && document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {pending}"),
        "the piece written once the new tap lifted",
        Duration::from_secs(5),
        stamps,
    );
    let after = read(&tab);
    let (lift, first) = (
        after["lifts"][0].as_f64().unwrap(),
        after["writes"][0].as_f64().unwrap(),
    );
    assert!(
        first - lift < 2000.0,
        "a finger whose lift went unheard does not hold the next tap's panes to the 5s cap: {after}"
    );
}

/// Every write the page makes from now on that changes nothing: an attribute set to the value it
/// had, a text or a node's markup replaced by its own copy, the virtual window's units and pads
/// included (#s755: a unit drawn again into the markup it had, a pad sized and sized back). Each is
/// named by its target (a node moved within its parent, a remove and an add, is not judged here).
/// A search's marks taken out and put back in a record the window kept are one too (#s760), though
/// each of their records replaces a mark with its text, or a text with marks, and never a markup with
/// its own copy: the record root a batch took a mark out of, still in the page at its end, holds the
/// markup it held at the end of the last batch that touched it. Marks taken out in one batch and put
/// back in a later one are not caught: the batch between leaves the root holding no mark, which drops
/// its snapshot. Today's `markRoots` takes them out and puts them back in one task.
const NOOP_WRITES: &str = r#"(function(){
  window.__noops = [];
  window.__markedAt = new WeakMap();
  var rootOf = function (n) {
    var top = null;
    for (var e = n && (n.nodeType === 1 ? n : n.parentElement); e; e = e.parentElement) if (e.hasAttribute('data-block-index')) top = e;
    return top && top.isConnected ? top : null;
  };
  var isMark = function (n) { return n.nodeType === 1 && n.tagName === 'MARK' && n.classList.contains('search-mark'); };
  var named = function (n) {
    if (!n || n.nodeType !== 1) return n ? n.nodeName : '?';
    var parts = [];
    for (var e = n; e && e.nodeType === 1 && parts.length < 3; e = e.parentElement) {
      var c = typeof e.className === 'string' && e.className.trim() ? '.' + e.className.trim().split(/\s+/).slice(0, 2).join('.') : '';
      parts.unshift(e.id ? '#' + e.id : e.tagName.toLowerCase() + c);
      if (e.id) break;
    }
    return parts.join(' > ');
  };
  var copy = function (nodes) { return Array.prototype.map.call(nodes, function (n) { return n.nodeType === 1 ? n.outerHTML : n.textContent; }).join(''); };
  new MutationObserver(function (records) {
    // An attribute a batch changed and put back (a class taken off to measure and put on again) is
    // a write that changed nothing too, though each of its records changed something: its first old
    // value in the batch is the value it ends the batch with.
    var first = new Map();
    records.forEach(function (r) {
      if (r.type !== 'attributes') return;
      var mine = first.get(r.target) || new Map(); first.set(r.target, mine);
      var seen = mine.get(r.attributeName);
      if (seen) seen.count += 1; else mine.set(r.attributeName, { old: r.oldValue, count: 1 });
    });
    first.forEach(function (names, t) {
      names.forEach(function (seen, name) {
        if (seen.count > 1 && seen.old === t.getAttribute(name)) window.__noops.push(named(t) + ' [' + name + '] (put back)');
      });
    });
    // The value after a record is the next record's old value for that target and name, else the
    // value now: so the batch is read from its end.
    var after = new Map(), textAfter = new Map();
    for (var i = records.length - 1; i >= 0; i--) {
      var r = records[i], t = r.target;
      if (r.type === 'attributes') {
        var mine = after.get(t) || new Map(); after.set(t, mine);
        var now = mine.has(r.attributeName) ? mine.get(r.attributeName) : t.getAttribute(r.attributeName);
        if (r.oldValue === now) window.__noops.push(named(t) + ' [' + r.attributeName + ']');
        mine.set(r.attributeName, r.oldValue);
      } else if (r.type === 'characterData') {
        var data = textAfter.has(t) ? textAfter.get(t) : t.data;
        if (r.oldValue === data) window.__noops.push(named(t.parentElement) + ' (text)');
        textAfter.set(t, r.oldValue);
      } else if (r.addedNodes.length && r.removedNodes.length && copy(r.addedNodes) === copy(r.removedNodes)) {
        // A unit of the window is named by its kind too, the window holding every unit alike.
        var unit = t.classList && t.classList.contains('virtual-window') && r.removedNodes[0].nodeType === 1 ? r.removedNodes[0] : null;
        window.__noops.push(named(t) + ' (children' + (unit ? ': ' + (unit.dataset.kind || unit.className.split(/\s+/).slice(0, 2).join('.')) + ')' : ')'));
      }
    }
    var touched = new Set(), stripped = new Set();
    records.forEach(function (r) {
      // A unit is put in already marked (its marks made as it was drawn, before it was in the page):
      // its record roots are what it holds from then on.
      Array.prototype.forEach.call(r.addedNodes, function (n) {
        if (n.nodeType !== 1) return;
        if (n.hasAttribute('data-block-index')) { var own = rootOf(n); if (own) touched.add(own); }
        n.querySelectorAll('[data-block-index]').forEach(function (e) { var top = rootOf(e); if (top) touched.add(top); });
      });
      var root = rootOf(r.target);
      if (!root) return;
      touched.add(root);
      if (r.type === 'childList' && Array.prototype.some.call(r.removedNodes, isMark)) stripped.add(root);
    });
    stripped.forEach(function (root) {
      if (window.__markedAt.get(root) === root.innerHTML) window.__noops.push(named(root) + ' (marks taken out and put back)');
    });
    touched.forEach(function (root) {
      if (root.querySelector('mark.search-mark')) window.__markedAt.set(root, root.innerHTML); else window.__markedAt.delete(root);
    });
  }).observe(document.documentElement, { subtree: true, childList: true, attributes: true, attributeOldValue: true, characterData: true, characterDataOldValue: true });
  return 'ok';
})()"#;

/// #s753: on a phone the head's pieces and the turns a live session tails change the page about every
/// 45ms, and iOS WebKit withholds a tap's click when what is shown changes just after its synthetic
/// mousemove. Measured on iOS 27.0, a write that changed nothing cost the click as a change does: the
/// search filter's scope and tool rows rebuilt, the empty state's `hidden` and the heading's class set
/// again, the turn strip, the subtitle and the jump written with what they held. So no fill, no turn
/// the session tails and no search over them writes what changes nothing, anywhere in the page.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_fill_and_a_tailed_turn_write_nothing_that_changes_nothing() {
    let _serial = serial();
    let (_m, _b, tab, path) = open_with_tasks(
        2795,
        "by-turn-noops",
        &session(120),
        true,
        false,
        "",
        &[
            ("1", "Write the guards", "in_progress"),
            ("2", "Probe the taps", "pending"),
        ],
    );
    harness::until(
        &tab,
        LAID_OUT,
        "the turns laid out",
        Duration::from_secs(20),
        STATE,
    );
    harness::eval(&tab, NOOP_WRITES);
    let noops = |tab: &headless_chrome::Tab| -> Vec<String> {
        serde_json::from_str(
            harness::eval(tab, "JSON.stringify(window.__noops)")
                .as_str()
                .unwrap_or("[]"),
        )
        .unwrap_or_default()
    };
    let fill = |tab: &headless_chrome::Tab, what: &str| {
        harness::until(
            tab,
            "window.__heldReads.length >= 1",
            &format!("a piece of the head held by the shim ({what})"),
            Duration::from_secs(10),
            STATE,
        );
        let pending = state(tab)["pending"].as_i64().unwrap();
        harness::eval(tab, "window.__release(1)");
        harness::until(
            tab,
            &format!(
                "document.querySelectorAll('#navigatorTurns .outline-turn-pending').length < {pending}"
            ),
            &format!("the piece filled in ({what})"),
            Duration::from_secs(10),
            STATE,
        );
    };
    let tail = |tab: &headless_chrome::Tab, text: &str| {
        harness::append(
            &path,
            &harness::user_at(text, &harness::rfc3339_secs_ago(0)),
        );
        harness::until(
            tab,
            &format!("document.querySelector('.transcript').textContent.includes({text:?})"),
            &format!("the turn the session tailed: {text}"),
            Duration::from_secs(10),
            STATE,
        );
    };
    for n in 0..3 {
        fill(&tab, &format!("fill {n}"));
    }
    tail(&tab, "a turn the session tails");
    std::thread::sleep(Duration::from_millis(600));
    let quiet = noops(&tab);
    // Then with the Tasks sheet open, where the probe on iOS lost its taps, and a code box drawn,
    // whose bar every reconcile paints.
    tab.find_element("#phonePane-tasks")
        .unwrap()
        .click()
        .unwrap();
    harness::until(
        &tab,
        "!document.getElementById('phonePaneMenu').hidden && document.getElementById('phonePaneMenu').contains(document.getElementById('navigatorWork')) && !!document.querySelector('#navigatorWork .work-task')",
        "the Tasks sheet open with its tasks in it",
        Duration::from_secs(10),
        STATE,
    );
    fill(&tab, "fill with the Tasks sheet open");
    harness::append(
        &path,
        &[
            harness::user_at("a turn that writes a file", &harness::rfc3339_secs_ago(0)),
            harness::write_tool_at("w1", "/w/guards.py", 8, &harness::rfc3339_secs_ago(0)),
        ]
        .concat(),
    );
    harness::until(
        &tab,
        "!!document.querySelector('.transcript [data-codebox]')",
        "the tailed turn's code box drawn",
        Duration::from_secs(10),
        STATE,
    );
    tail(&tab, "a turn after the file");
    std::thread::sleep(Duration::from_millis(600));
    let sheet = noops(&tab);
    tab.find_element("#phonePane-tasks")
        .unwrap()
        .click()
        .unwrap();
    harness::until(
        &tab,
        "document.getElementById('phonePaneMenu').hidden",
        "the Tasks sheet closed by its glyph",
        Duration::from_secs(10),
        STATE,
    );
    // Then with a query in the box, whose counts each records change writes again.
    let count = search_on_enter(&tab, "turn");
    fill(&tab, "fill with a query");
    tail(&tab, "a second turn the session tails");
    std::thread::sleep(Duration::from_millis(600));
    let all = noops(&tab);
    let mut seen: Vec<(String, usize)> = Vec::new();
    for n in &all {
        match seen.iter_mut().find(|(k, _)| k == n) {
            Some((_, c)) => *c += 1,
            None => seen.push((n.clone(), 1)),
        }
    }
    assert!(
        all.is_empty(),
        "every write a fill, a tailed turn or a search over them made changed something ({} before the Tasks sheet, {} before the query, {} in all; the query counted {count:?}): {seen:?}",
        quiet.len(),
        sheet.len(),
        all.len()
    );
    // #s760: what is left alone is still marked right. One hit is the current one; a step moves it
    // to another record, and no record it rewrites ends as it was; and a text written in place
    // inside a marked record is marked at the next reconcile.
    // The rest of the head let in first, so a step's hit is never behind a read the shim holds; each
    // piece's fill is watched as the ones before were.
    release_until(&tab, WHOLE, "the whole head in under the query");
    const CURRENT: &str = "(function(){ var c = document.querySelectorAll('.transcript mark.search-mark.current'); if (c.length !== 1) return 'current marks: ' + c.length; var e = c[0], top = null; for (; e; e = e.parentElement) if (e.hasAttribute && e.hasAttribute('data-block-index')) top = e; return top ? top.dataset.blockIndex : 'no record'; })()";
    harness::until(
        &tab,
        &format!("/^\\d+$/.test({CURRENT})"),
        "one current hit, in a record, under the query",
        Duration::from_secs(10),
        CURRENT,
    );
    let filled = noops(&tab);
    assert!(
        filled.len() == all.len(),
        "the rest of the head's fills under the query wrote nothing that changes nothing: {:?}",
        &filled[all.len()..]
    );
    let before = harness::eval(&tab, CURRENT);
    harness::eval(
        &tab,
        "(function(){ document.getElementById('transcriptSearchInput').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); return 1; })()",
    );
    harness::until(
        &tab,
        &format!(
            "(function(){{ var now = {CURRENT}; return /^\\d+$/.test(now) && now !== {:?}; }})()",
            before.as_str().unwrap()
        ),
        "the step's current hit in another record",
        Duration::from_secs(10),
        CURRENT,
    );
    std::thread::sleep(Duration::from_millis(600));
    let stepped = noops(&tab);
    assert!(
        stepped.len() == filled.len(),
        "a step leaves no record's marks taken out and put back as they were: {:?}",
        &stepped[filled.len()..]
    );
    let written = harness::eval(
        &tab,
        "(function(){ var m = document.querySelector('.transcript mark.search-mark:not(.current)'); if (!m) return 'no mark'; var p = m.parentElement; p.id = 'writtenInPlace'; p.textContent = p.textContent + ' written in place, another turn'; return p.querySelectorAll('mark').length + ' marks left'; })()",
    );
    assert_eq!(
        written.as_str(),
        Some("0 marks left"),
        "a text written in place over a marked element"
    );
    tail(&tab, "a third turn the session tails");
    harness::until(
        &tab,
        "(function(){ var p = document.getElementById('writtenInPlace'); if (!p) return false; var n = p.textContent.toLowerCase().split('turn').length - 1; return n > 0 && p.querySelectorAll('mark.search-mark').length === n; })()",
        "every hit of the text written in place marked at the next reconcile",
        Duration::from_secs(10),
        "(function(){ var p = document.getElementById('writtenInPlace'); return p ? p.innerHTML : 'gone'; })()",
    );
    // Each of what a record root's skip reads back holds on its own. A mark's element written with
    // its own text takes its marks out and leaves the record's text as it was: only the count of
    // marks says so. A hit added beside the marks changes the text and no count: only the text
    // says so. Each in a record of its own, so neither write's redraw covers the other.
    const UNTOUCHED: &str = "[].filter.call(document.querySelectorAll('.transcript [data-block-index]'), function (r) { return !r.parentElement.closest('[data-block-index]') && !!r.querySelector('mark.search-mark:not(.current)') && !r.querySelector('#writtenInPlace, #marksTakenOut, #hitAdded'); })";
    let taken = harness::eval(
        &tab,
        &format!("(function(){{ var r = {UNTOUCHED}[0]; if (!r) return 'no record'; var p = r.querySelector('mark.search-mark:not(.current)').parentElement; p.id = 'marksTakenOut'; var text = r.textContent; p.textContent = p.textContent; return r.textContent === text ? p.querySelectorAll('mark').length + ' marks left, the text as it was' : 'the text moved'; }})()"),
    );
    assert_eq!(
        taken.as_str(),
        Some("0 marks left, the text as it was"),
        "a mark's element written with its own text"
    );
    tail(&tab, "a fourth turn the session tails");
    harness::until(
        &tab,
        "(function(){ var p = document.getElementById('marksTakenOut'); if (!p) return false; var n = p.textContent.toLowerCase().split('turn').length - 1; return n > 0 && p.querySelectorAll('mark.search-mark').length === n; })()",
        "the marks of an element written with its own text put back at the next reconcile",
        Duration::from_secs(10),
        "(function(){ var p = document.getElementById('marksTakenOut'); return p ? p.innerHTML : 'gone'; })()",
    );
    let added = harness::eval(
        &tab,
        &format!("(function(){{ var r = {UNTOUCHED}[0]; if (!r) return 'no record'; var marks = r.querySelectorAll('mark.search-mark').length; r.querySelector('mark.search-mark:not(.current)').parentElement.insertAdjacentHTML('beforeend', '<span id=\"hitAdded\"> another turn</span>'); return r.querySelectorAll('mark.search-mark').length === marks ? 'marks as they were' : 'marks moved'; }})()"),
    );
    assert_eq!(
        added.as_str(),
        Some("marks as they were"),
        "a hit added beside a record's marks"
    );
    tail(&tab, "a fifth turn the session tails");
    harness::until(
        &tab,
        "(function(){ var s = document.getElementById('hitAdded'); return !!s && s.querySelectorAll('mark.search-mark').length === 1; })()",
        "a hit added beside a record's marks marked at the next reconcile",
        Duration::from_secs(10),
        "(function(){ var s = document.getElementById('hitAdded'); return s ? s.outerHTML : 'gone'; })()",
    );
    let violations = harness::eval(&tab, VIOLATIONS);
    assert_eq!(violations.as_str(), Some("[]"), "no invariant broken");
}
