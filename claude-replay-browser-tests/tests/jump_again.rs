//! ⌘K's box as its reader left it, and under a finger (#s1483, agent-monitor-app#s487): the keyboard can be
//! put away, the last words, results and place are there when it opens again, and one row at most is lit.
//! The app shell alone: the offline page has no such box. Headless Chrome has no soft keyboard, so the
//! cases give the page one as `jump_keyboard.rs` does.
//!
//! Ports 3421 to 3425.

mod harness;

use harness::{
    assistant_at, base, chrome_tab, eval, finger_tap, phone, rfc3339_secs_ago, serial, until,
    user_at, Kind, Monitor, Stores,
};
use headless_chrome::Tab;
use std::time::Duration;

/// How many sessions say the word: more than the box ever holds.
const SESSIONS: u32 = 24;

fn sid(n: u32) -> String {
    format!("5e5510a1-0000-4000-8000-{:012}", 3_421_000 + n)
}

/// Sessions called "Watch 1" and on, the first the newest, each with one line about a lantern.
fn watches(stores: &Stores) {
    for n in 1..=SESSIONS {
        let (id, ts) = (sid(n), rfc3339_secs_ago(60 * u64::from(n)));
        stores.claude_session(
            &id,
            &format!(
                "{{\"type\":\"ai-title\",\"aiTitle\":\"Watch {n}\",\"sessionId\":\"{id}\"}}\n{}{}",
                user_at("Anything to report?", &ts),
                assistant_at("The lantern is lit at dusk.", &ts)
            ),
        );
    }
}

/// The box as a reader sees it: its words, which are selected, what has the focus, the rows, the first in
/// sight and how far under the list's top it begins, the rows that are lit and the one that is chosen.
const BOX: &str = r#"(function(){
  var layer = document.getElementById('searchLayer'), field = document.getElementById('searchInput'), list = document.getElementById('searchResults');
  var rows = [].slice.call(list.querySelectorAll('.search-result')), name = function (r) { return r ? (r.querySelector('b') || r).textContent : null; };
  var top = list.getBoundingClientRect().top, seen = rows.find(function (r) { return r.getBoundingClientRect().bottom > top; });
  var hit = function (id) { var e = typeof id === 'string' ? document.querySelector(id) : id; if (!e || !e.getClientRects().length) return null; var r = e.getBoundingClientRect(), at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height, hit: !!at && (at === e || e.contains(at)) }; };
  return JSON.stringify({ open: layer.classList.contains('production-open'), keyboard: layer.dataset.keyboard || '', words: field.value, selected: field.value.slice(field.selectionStart, field.selectionEnd), typing: document.activeElement === field,
    rows: rows.map(name), at: list.scrollTop, first: name(seen), gap: seen ? Math.round(seen.getBoundingClientRect().top - top) : null,
    lit: rows.filter(function (r) { return getComputedStyle(r).backgroundColor !== 'rgba(0, 0, 0, 0)'; }).map(name), chosen: name(list.querySelector('.active')),
    ends: document.querySelector('.searchbox').getBoundingClientRect().bottom, esc: hit('.search-input>.kbd'), clear: hit('#searchClear'), cancel: hit('#searchCancel'), third: hit(rows[2]), href: location.href });
})()"#;

fn read(tab: &Tab) -> serde_json::Value {
    serde_json::from_str(eval(tab, BOX).as_str().unwrap_or("{}")).unwrap_or_default()
}

fn until_box(tab: &Tab, test: &str, what: &str) -> serde_json::Value {
    until(
        tab,
        &format!("(function(){{ var b = JSON.parse({BOX}); return {test}; }})()"),
        what,
        Duration::from_secs(15),
        BOX,
    );
    read(tab)
}

fn key(tab: &Tab, name: &str) {
    eval(tab, &format!("(function(){{ document.getElementById('searchInput').dispatchEvent(new KeyboardEvent('keydown', {{ key: '{name}', bubbles: true, cancelable: true }})); return true; }})()"));
}

/// What a tap on the list's Search does, and what ⌘K does.
const TAP: &str = "document.getElementById('searchBtn').click();";
const COMMAND_K: &str = "document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true }));";

/// Open the box and say how it stands at once, before anything could be answered.
fn opened(tab: &Tab, how: &str) -> serde_json::Value {
    let text = eval(tab, &format!("(function(){{ {how} return {BOX}; }})()"));
    serde_json::from_str(text.as_str().unwrap_or("{}")).unwrap_or_default()
}

fn typed(tab: &Tab, words: &str) {
    eval(tab, &format!("(function(){{ var f = document.getElementById('searchInput'); f.value = '{words}'; f.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()"));
}

fn scrolled(tab: &Tab, to: u32) {
    eval(tab, &format!("(function(){{ var l = document.getElementById('searchResults'); l.dispatchEvent(new WheelEvent('wheel', {{ bubbles: true }})); l.scrollTop = {to}; return true; }})()"));
}

fn mounted(m: &Monitor, tab: &Tab) {
    m.pair(tab);
    m.open(tab, "?ui=app");
    until_list(tab);
}

fn until_list(tab: &Tab) {
    until(
        tab,
        "document.querySelectorAll('.tree-row').length > 2 && !!document.getElementById('searchBtn').onclick",
        "the list",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
}

const ALL: &str = "b.rows.length === 24 && !/Searching|read$/.test(document.getElementById('searchResults').textContent.slice(0, 60))";

fn finger(tab: &Tab, kind: &str, x: f64, y: f64) {
    use headless_chrome::protocol::cdp::Input::{
        DispatchTouchEvent, DispatchTouchEventTypeOption as Touch, TouchPoint,
    };
    let (kind, down) = match kind {
        "down" => (Touch::TouchStart, true),
        "move" => (Touch::TouchMove, true),
        _ => (Touch::TouchEnd, false),
    };
    let point = TouchPoint {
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
    };
    tab.call_method(DispatchTouchEvent {
        Type: kind,
        touch_points: if down { vec![point] } else { Vec::new() },
        modifiers: None,
        timestamp: None,
    })
    .expect("the finger's touch");
}

/// A keyboard over all but `room` px of the page, or none.
fn keyboard(tab: &Tab, room: Option<u32>) {
    let set = match room {
        Some(room) => format!("Object.defineProperty(visualViewport, 'height', {{ configurable: true, get: function () {{ return {room}; }} }});"),
        None => "delete visualViewport.height;".to_string(),
    };
    eval(tab, &format!("(function(){{ {set} visualViewport.dispatchEvent(new Event('resize')); return true; }})()"));
}

fn focus(tab: &Tab) {
    eval(
        tab,
        "(function(){ document.getElementById('searchInput').focus(); return true; })()",
    );
}

/// On a phone: a drag on the results puts the keyboard down, and so does the keyboard's own key, which reads
/// Search and opens nothing. The results then have the screen. Once an arrow is pressed the keys are a
/// keyboard's of its own, and Return goes to the row it is on.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_drag_of_the_results_or_the_search_key_puts_the_keyboard_down() {
    let _serial = serial();
    let dir = base("jump-again-keyboard");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3421, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    phone(&tab, 402, 714);
    mounted(&m, &tab);
    let v = opened(&tab, TAP);
    assert_eq!(v["typing"], true, "an empty box opens to be typed in: {v}");
    assert_eq!(
        eval(&tab, "document.getElementById('searchInput').enterKeyHint"),
        "search",
        "the key says what it does"
    );
    typed(&tab, "lantern");
    until_box(&tab, ALL, "every session that says it");
    keyboard(&tab, Some(415));
    let up = until_box(&tab, "b.keyboard === 'tall'", "the box over the keyboard");
    assert_eq!(
        up["lit"],
        serde_json::json!([]),
        "no row is lit under a finger: {up}"
    );

    let (x, y) = (
        up["third"]["x"].as_f64().unwrap(),
        up["third"]["y"].as_f64().unwrap(),
    );
    // A finger that hardly moves is a tap's. Chrome holds such a move back itself, so the page is told of it here.
    eval(&tab, &format!("(function(){{ var row = document.querySelectorAll('#searchResults .search-result')[2], at = function (y) {{ return [new Touch({{ identifier: 9, target: row, clientX: {x}, clientY: y }})]; }}; row.dispatchEvent(new TouchEvent('touchstart', {{ bubbles: true, touches: at({y}) }})); row.dispatchEvent(new TouchEvent('touchmove', {{ bubbles: true, touches: at({y} - 6) }})); return true; }})()"));
    assert_eq!(read(&tab)["typing"], true, "a tap leaves the keyboard up");
    // One that drags it 10px ends the typing. iOS then stops its own scroll, so the page moves the list with the
    // finger, until the browser is seen to; and what iOS takes for a tap as the finger lifts presses nothing.
    let told = eval(&tab, &format!("(function(){{ var list = document.getElementById('searchResults'), row = list.querySelectorAll('.search-result')[2], at = function (y) {{ return [new Touch({{ identifier: 9, target: row, clientX: {x}, clientY: y }})]; }}, send = function (type, touches) {{ row.dispatchEvent(new TouchEvent(type, {{ bubbles: true, cancelable: true, touches: touches }})); }}, said = [], look = function () {{ said.push([document.activeElement.id === 'searchInput', Math.round(list.scrollTop)]); }}; list.scrollTop = 0; send('touchstart', at({y})); send('touchmove', at({y} - 8)); look(); send('touchmove', at({y} - 16)); look(); send('touchmove', at({y} - 40)); look(); send('touchmove', at({y} - 20)); look(); send('touchend', []); row.click(); document.getElementById('searchInput').focus(); list.scrollTop = 0; send('touchstart', at({y})); send('touchmove', at({y} - 12)); look(); list.scrollTop = 90; send('touchmove', at({y} - 30)); look(); send('touchend', []); row.click(); list.scrollTop = 0; return JSON.stringify(said); }})()"));
    assert_eq!(
        told, "[[true,0],[false,16],[false,40],[false,20],[false,12],[false,90]]",
        "8px, 16px, 40px and back to 20px; then 12px, and a list the browser moves"
    );
    let v = read(&tab);
    assert!(
        v["open"] == true && v["href"] == up["href"],
        "what follows a drag's release opens no row: {v}"
    );
    // Held sideways the box changes its shape under the finger, and that press lands on the field, its ✕ or
    // Cancel: it does nothing there either. A touch of their own presses them, however soon.
    focus(&tab);
    let pressed = eval(&tab, &format!("(function(){{ var row = document.querySelectorAll('#searchResults .search-result')[2], field = document.getElementById('searchInput'), at = function (e, y) {{ return [new Touch({{ identifier: 9, target: e, clientX: {x}, clientY: y }})]; }}, send = function (e, type, touches) {{ e.dispatchEvent(new TouchEvent(type, {{ bubbles: true, cancelable: true, touches: touches }})); }}, down = function () {{ var m = new MouseEvent('mousedown', {{ bubbles: true, cancelable: true }}); field.dispatchEvent(m); return m.defaultPrevented; }}, said = []; send(row, 'touchstart', at(row, {y})); send(row, 'touchmove', at(row, {y} - 16)); send(row, 'touchend', []); said.push(down()); document.getElementById('searchClear').click(); document.getElementById('searchCancel').click(); said.push(field.value, document.getElementById('searchLayer').classList.contains('production-open')); send(field, 'touchstart', at(field, 80)); said.push(down()); return JSON.stringify(said); }})()"));
    assert_eq!(
        pressed, "[true,\"lantern\",true,false]",
        "the press after a drag, then a touch of the field's own"
    );
    eval(
        &tab,
        "document.getElementById('searchResults').scrollTop = 0; true",
    );
    focus(&tab);
    finger(&tab, "down", x, y);
    for step in 1..=6 {
        finger(&tab, "move", x, y - 12.0 * f64::from(step));
    }
    until_box(&tab, "!b.typing", "the drag to end the typing");
    finger(&tab, "up", x, y);
    keyboard(&tab, None);
    let down = until_box(&tab, "b.keyboard === ''", "the keyboard gone");
    assert!(
        down["open"] == true && down["href"] == up["href"] && down["words"] == "lantern",
        "the drag opens nothing and the words stay: {down}"
    );
    let ends = down["ends"].as_f64().unwrap();
    assert!(
        (680.0..=714.0).contains(&ends),
        "the results go down to the screen's end: {down}"
    );

    // A tap in the field brings it back; Search puts it down again.
    focus(&tab);
    keyboard(&tab, Some(415));
    until_box(&tab, "b.keyboard === 'tall'", "the keyboard again");
    key(&tab, "Enter");
    let v = read(&tab);
    assert!(
        v["open"] == true && v["typing"] == false && v["href"] == up["href"],
        "Search ends the typing and opens no row: {v}"
    );
    focus(&tab);
    for row in ["Watch 1", "Watch 2"] {
        key(&tab, "ArrowDown");
        let v = read(&tab);
        assert_eq!(v["lit"], serde_json::json!([row]), "an arrow lights a row");
    }
    key(&tab, "Enter");
    until(
        &tab,
        &format!("location.href.indexOf('{}') >= 0", sid(2)),
        "Return to open the row the arrow lit",
        Duration::from_secs(5),
        "location.href",
    );
}

/// At a desk: the box opens again with the words, selected, what they found, the place in the results and
/// the row gone to, all at once. Typing begins again. A page loaded again still has the words and the place.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_box_opens_again_as_it_was_left() {
    let _serial = serial();
    let dir = base("jump-again-desk");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3422, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    mounted(&m, &tab);
    opened(&tab, COMMAND_K);
    typed(&tab, "lantern");
    until_box(&tab, ALL, "every session that says it");
    scrolled(&tab, 430);
    let left = read(&tab);
    assert!(left["at"].as_f64().unwrap() > 400.0, "scrolled: {left}");
    eval(&tab, "(function(){ var r = [].find.call(document.querySelectorAll('#searchResults .search-result'), function (r) { return r.querySelector('b').textContent === 'Watch 10'; }); r.click(); return true; })()");
    until(
        &tab,
        &format!("location.href.indexOf('{}') >= 0", sid(10)),
        "the row clicked",
        Duration::from_secs(5),
        "location.href",
    );
    assert_eq!(read(&tab)["open"], false);

    let again = opened(&tab, COMMAND_K);
    for part in ["words", "rows", "first", "gap"] {
        assert_eq!(
            again[part], left[part],
            "{part}, at once: {again}\nleft: {left}"
        );
    }
    assert_eq!(
        (&again["selected"], &again["typing"], &again["chosen"]),
        (&"lantern".into(), &true.into(), &"Watch 10".into()),
        "the next key begins new words, and the row gone to is chosen: {again}"
    );
    // The same words are asked again behind the rows: nothing moves.
    std::thread::sleep(Duration::from_millis(1500));
    let later = read(&tab);
    for part in ["rows", "first", "gap", "chosen"] {
        assert_eq!(later[part], again[part], "{part}, asked again: {later}");
    }

    typed(&tab, "Watch 3");
    let v = until_box(&tab, "b.rows[0] === 'Watch 3'", "other words");
    assert_eq!(
        (&v["at"], &v["chosen"]),
        (&0.into(), &"Watch 3".into()),
        "typing begins at the top: {v}"
    );
    key(&tab, "Escape");
    assert_eq!(read(&tab)["open"], false, "one Escape closes it");
    assert_eq!(
        opened(&tab, COMMAND_K)["words"],
        "Watch 3",
        "however it was closed"
    );
    // The field left, as after a press beside the rows: a key is not the session's behind the box.
    let bare = "(function(){ document.activeElement.blur(); var e = new KeyboardEvent('keydown', { key: 'j', code: 'KeyJ', bubbles: true, cancelable: true }); document.body.dispatchEvent(e); return e.defaultPrevented; })()";
    assert_eq!(eval(&tab, bare), false, "j under the open box");
    key(&tab, "Escape");
    assert_eq!(eval(&tab, bare), true, "j with the box closed");
    opened(&tab, COMMAND_K);

    // The page loaded again, as iOS does with one it let go of: the words and the place, asked for afresh.
    typed(&tab, "lantern");
    until_box(&tab, ALL, "every session that says it");
    scrolled(&tab, 430);
    let left = read(&tab);
    key(&tab, "Escape");
    assert_eq!(
        eval(
            &tab,
            "JSON.stringify(Object.assign({}, localStorage, sessionStorage)).indexOf('at dusk')"
        ),
        -1,
        "the words are kept, never what they found"
    );
    tab.reload(false, None).expect("the page again");
    until_list(&tab);
    let v = opened(&tab, COMMAND_K);
    assert_eq!(
        (&v["words"], &v["selected"]),
        (&"lantern".into(), &"lantern".into()),
        "the words, after a reload: {v}"
    );
    let v = until_box(
        &tab,
        &format!("{ALL} && b.at > 0"),
        "what they find, asked for again",
    );
    assert_eq!(
        (&v["first"], &v["gap"]),
        (&left["first"], &left["gap"]),
        "the place, after a reload: {v}"
    );

    // Let go of while the box is open, as iOS does in the background: nothing was closed first.
    scrolled(&tab, 250);
    let left = read(&tab);
    eval(&tab, "(function(){ Object.defineProperty(document, 'hidden', { configurable: true, get: function () { return true; } }); document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); return true; })()");
    tab.reload(false, None).expect("the page once more");
    until_list(&tab);
    opened(&tab, COMMAND_K);
    let v = until_box(&tab, &format!("{ALL} && b.at > 0"), "what the words find");
    assert_eq!(
        (&v["words"], &v["first"], &v["gap"]),
        (&"lantern".into(), &left["first"], &left["gap"]),
        "the place of an open box, after a reload: {v}"
    );

    // Emptied, it is forgotten.
    typed(&tab, "");
    key(&tab, "Escape");
    assert_eq!(opened(&tab, COMMAND_K)["words"], "");
    assert!(eval(&tab, "sessionStorage.getItem('am-jump')").is_null());
}

/// On a phone it opens again with the keyboard down. Its field has an ✕ that empties it to type again, and
/// Cancel, in ESC's place, closes the box.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_s_box_opens_again_with_the_keyboard_down_and_has_a_cancel() {
    let _serial = serial();
    let dir = base("jump-again-phone");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3423, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    phone(&tab, 402, 714);
    mounted(&m, &tab);
    let v = opened(&tab, TAP);
    assert!(
        v["esc"].is_null() && v["clear"].is_null() && v["cancel"]["hit"] == true,
        "empty: Cancel alone: {v}"
    );
    typed(&tab, "lantern");
    until_box(&tab, ALL, "every session that says it");
    scrolled(&tab, 430);
    let left = read(&tab);
    assert!(
        left["clear"]["hit"] == true
            && left["clear"]["w"].as_f64().unwrap() >= 40.0
            && left["clear"]["h"].as_f64().unwrap() >= 44.0
            && left["cancel"]["hit"] == true
            && left["cancel"]["h"].as_f64().unwrap() >= 44.0,
        "both can be tapped: {left}"
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelector('#searchClear svg').innerHTML.includes('M18 6 6 18')"
        ),
        true,
        "the one is drawn as an ✕"
    );
    // A narrow phone, or a large one that shows things larger: the field gives way, not Cancel.
    phone(&tab, 320, 568);
    let narrow = until_box(&tab, "innerWidth === 320", "the narrow phone");
    assert!(
        narrow["clear"]["hit"] == true && narrow["cancel"]["hit"] == true,
        "both can be tapped at 320px: {narrow}"
    );
    phone(&tab, 402, 714);
    until_box(&tab, "innerWidth === 402", "the phone again");
    scrolled(&tab, 430);
    let left = read(&tab);
    let tap = |v: &serde_json::Value, part: &str| {
        finger_tap(
            &tab,
            v[part]["x"].as_f64().unwrap(),
            v[part]["y"].as_f64().unwrap(),
        );
    };
    tap(&left, "cancel");
    until_box(&tab, "!b.open", "Cancel to close it");

    let again = opened(&tab, TAP);
    for part in ["words", "rows", "first", "gap"] {
        assert_eq!(again[part], left[part], "{part}: {again}\nleft: {left}");
    }
    assert!(
        again["typing"] == false && again["lit"] == serde_json::json!([]),
        "the keyboard stays down and no row is lit: {again}"
    );
    assert_eq!(
        eval(&tab, "document.activeElement.getAttribute('role')"),
        "dialog",
        "the box has the focus, so a screen reader says that it opened"
    );
    tap(&again, "clear");
    let v = until_box(&tab, "b.words === ''", "the ✕ to empty the field");
    assert!(
        v["open"] == true && v["typing"] == true && v["at"] == 0,
        "one tap, and new words can be typed: {v}"
    );
}

/// What is asked again behind the rows (#s1483): an answer that is half there takes no row away, and one
/// that brings a row above the reader's place leaves them at the row they were at.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn rows_asked_for_again_take_none_away_and_move_nobody() {
    use headless_chrome::protocol::cdp::Page;
    let _serial = serial();
    let dir = base("jump-again-answers");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3424, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
        source: "(function(){ var real = window.fetch; window.__asked = 0; window.fetch = function (input, init) { var url = String(input && input.url || input); if (!/\\/api\\/find/.test(url) || !window.__answer) return real.call(this, input, init); var words = /[?&]q=/.test(url); if (words) window.__asked++; return Promise.resolve(new Response(JSON.stringify(Object.assign({ t: 'find', days: 14, more: false }, window.__answer, words ? {} : { sessions: [] })), { status: 200, headers: { 'content-type': 'application/json' } })); }; })();".into(),
        world_name: None,
        include_command_line_api: None,
        run_immediately: None,
    })
    .expect("the finds are answered");
    mounted(&m, &tab);
    // Sessions `from` to 20, the first the newest, of which `read` are read.
    let answer = |from: u32, to: u32, read: u32| {
        eval(&tab, &format!("(function(){{ var all = []; for (var n = {from}; n <= {to}; n++) all.push({{ id: '5e5510a1-0000-4000-8000-' + String(3421000 + n).padStart(12, '0'), ts: Math.floor(Date.now() / 1000) - 60 * n, who: 'agent', text: 'The lantern is lit.', at: 4, len: 7 }}); window.__answer = {{ read: {read}, of: 24, sessions: all }}; window.__asked = 0; return true; }})()"));
    };
    answer(3, 20, 24);
    opened(&tab, COMMAND_K);
    typed(&tab, "lantern");
    until_box(&tab, "b.rows.length === 18", "what the first answer found");
    scrolled(&tab, 300);
    let left = read(&tab);
    key(&tab, "Escape");

    answer(3, 4, 2);
    opened(&tab, COMMAND_K);
    until(
        &tab,
        "window.__asked >= 2",
        "the words asked again, and again while sessions are read",
        Duration::from_secs(10),
        "window.__asked",
    );
    let v = read(&tab);
    for part in ["rows", "first", "gap"] {
        assert_eq!(v[part], left[part], "{part}, half an answer: {v}");
    }

    answer(1, 20, 24);
    let v = until_box(&tab, "b.rows.length === 20", "the whole answer");
    assert_eq!(
        (&v["first"], &v["gap"]),
        (&left["first"], &left["gap"]),
        "two rows above, and the reader is where they were: {v}"
    );
    assert!(
        v["at"].as_f64().unwrap() > left["at"].as_f64().unwrap() + 50.0,
        "the rows did come above: {v}"
    );

    // Opened again, and moved with neither a press nor a wheel, as Tab to a row moves it: the next write
    // leaves the reader where they went.
    key(&tab, "Escape");
    answer(1, 20, 23);
    opened(&tab, COMMAND_K);
    until(
        &tab,
        "window.__asked >= 1",
        "the words asked again",
        Duration::from_secs(10),
        "window.__asked",
    );
    eval(&tab, "(function(){ document.querySelector('#searchResults .search-result').focus(); return true; })()");
    let went = read(&tab);
    assert!(
        went["at"].as_f64().unwrap() < v["at"].as_f64().unwrap() - 100.0,
        "the focus moved the results: {went}"
    );
    answer(1, 19, 24);
    let v = until_box(&tab, "b.rows.length === 19", "the whole answer again");
    assert_eq!(
        (&v["first"], &v["gap"]),
        (&went["first"], &went["gap"]),
        "not thrown back: {v}"
    );
}

/// At a desk the chosen row is lit and no other, wherever the mouse rests.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn one_row_is_lit_wherever_the_mouse_rests() {
    use headless_chrome::browser::tab::point::Point;
    let _serial = serial();
    let dir = base("jump-again-lit");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3425, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    mounted(&m, &tab);
    opened(&tab, COMMAND_K);
    typed(&tab, "lantern");
    let v = until_box(&tab, ALL, "every session that says it");
    tab.move_mouse_to_point(Point {
        x: v["third"]["x"].as_f64().unwrap(),
        y: v["third"]["y"].as_f64().unwrap(),
    })
    .expect("the mouse over the third row");
    until(
        &tab,
        "document.querySelectorAll('#searchResults .search-result')[2].matches(':hover')",
        "the mouse on the third row",
        Duration::from_secs(5),
        BOX,
    );
    let v = read(&tab);
    assert_eq!(v["lit"], serde_json::json!(["Watch 1"]), "{v}");
    assert!(
        v["esc"]["hit"] == true && v["cancel"].is_null() && v["clear"].is_null(),
        "a desk keeps its ESC: {v}"
    );
}
