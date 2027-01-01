//! The jump-to dialog (⌘K, the drawer's Search) over a phone's keyboard (#s1427).
//!
//! iOS lays its keyboard over the page and never shortens it, so the dialog is laid out in what the
//! visual viewport reports. Headless Chrome has no soft keyboard: the cases give the page one as iOS
//! does, `visualViewport` shadowed on the instance and its `resize` fired, with the heights measured
//! on an iPhone 17 Pro in Safari (`docs/notes/phone.md`). The app shell alone: the classic page has no
//! such dialog.
//!
//! Ports 3238, 3239, 3240 and 3258.

mod harness;

use harness::{
    assistant_at, base, chrome_tab, eval, phone, rfc3339_secs_ago, serial, until, user_at, Kind,
    Monitor, Stores, TWO_FRAMES,
};
use std::time::Duration;

/// How many sessions the list has: more than any of the bands holds.
const SESSIONS: u32 = 24;

fn sid(n: u32) -> String {
    format!("5e5510a1-0000-4000-8000-{:012}", 3_238_000 + n)
}

/// Sessions with a name each, all just written.
fn many_sessions(stores: &Stores) {
    for n in 0..SESSIONS {
        let (id, ts) = (sid(n), rfc3339_secs_ago(60 + u64::from(n)));
        stores.claude_session(
            &id,
            &format!(
                "{{\"type\":\"ai-title\",\"aiTitle\":\"nest count {n}\",\"sessionId\":\"{id}\"}}\n{}{}",
                user_at(&format!("count nest {n}"), &ts),
                assistant_at("Counted.", &ts)
            ),
        );
    }
}

/// What the page reads of the dialog: where each part is, whether a point in its middle meets it, and
/// what the keyboard's fit has written.
const READ: &str = r#"(function(){
  var layer = document.getElementById('searchLayer'), field = document.getElementById('searchInput'), list = document.getElementById('searchResults');
  function at(e) { if (!e || !e.getClientRects().length) return null; var r = e.getBoundingClientRect(), h = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { l: r.left, t: r.top, r: r.right, b: r.bottom, hit: !!h && (h === e || e.contains(h)) }; }
  var rows = list.querySelectorAll('.search-result');
  return { open: layer.classList.contains('production-open'), size: layer.dataset.keyboard || '', room: layer.style.getPropertyValue('--jump-room'), top: layer.style.getPropertyValue('--jump-top'),
    typing: document.activeElement === field, none: at(list.querySelector('.no-results')), second: at(rows[1]), box: at(document.querySelector('.searchbox')), input: at(document.querySelector('.search-input')), field: at(field), first: at(rows[0]), last: at(rows[rows.length - 1]), rows: rows.length };
})()"#;

fn read(tab: &headless_chrome::Tab) -> serde_json::Value {
    let text = eval(tab, &format!("JSON.stringify({READ})"));
    serde_json::from_str(text.as_str().unwrap_or("{}")).unwrap_or_default()
}

fn n(v: &serde_json::Value, part: &str, side: &str) -> f64 {
    v[part][side].as_f64().unwrap_or(f64::NAN)
}

/// Whether `part` is whole between `top` and `top + room`, and a point in its middle meets it.
fn whole_in(v: &serde_json::Value, part: &str, top: f64, room: f64) -> bool {
    n(v, part, "t") >= top - 0.5
        && n(v, part, "b") <= top + room + 0.5
        && n(v, part, "b") - n(v, part, "t") > 15.0
        && v[part]["hit"] == true
}

/// Until the dialog is laid out for `room`: two rooms can share a size.
fn until_room(tab: &headless_chrome::Tab, room: u32) {
    until(
        tab,
        &format!("document.getElementById('searchLayer').style.getPropertyValue('--jump-room') === '{room}px'"),
        "the dialog follows the keyboard's room",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').style.cssText",
    );
}

/// A keyboard that leaves `room` px of the page, iOS having moved the visual viewport `off` px down it,
/// the page itself scrolled by `page`: the same for the app's page, which has nothing to scroll.
fn keyboard(tab: &headless_chrome::Tab, room: u32, off: u32, page: u32) {
    eval(
        tab,
        &format!(
            "(function(){{ [['height', {room}], ['offsetTop', {off}], ['pageTop', {page}]].forEach(function (p) {{ Object.defineProperty(visualViewport, p[0], {{ configurable: true, get: function () {{ return p[1]; }} }}); }}); visualViewport.dispatchEvent(new Event('resize')); return true; }})()"
        ),
    );
}

fn no_keyboard(tab: &headless_chrome::Tab) {
    eval(
        tab,
        "(function(){ ['height', 'offsetTop', 'pageTop', 'scale'].forEach(function (p) { delete visualViewport[p]; }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
}

/// The dialog open with every session listed and its field focused. Asked again on every look, though the
/// dialog follows the list by itself when it arrives after it was opened (#s1424). The conversations have
/// answered too: their heads come with the answer, and push the rows down.
fn open_jump(tab: &headless_chrome::Tab) {
    until(
        tab,
        &format!(
            "(function(){{ if (!document.getElementById('searchLayer').classList.contains('production-open')) document.getElementById('searchBtn').click(); var f = document.getElementById('searchInput'); f.focus(); f.value = 'nest count'; f.dispatchEvent(new Event('input', {{ bubbles: true }})); var list = document.getElementById('searchResults'); return list.querySelectorAll('.search-result').length >= {SESSIONS} && document.activeElement === f && !!list.querySelector('.result-group') && !/Searching/.test(list.textContent); }})()"
        ),
        "the jump-to to list every session",
        Duration::from_secs(30),
        "document.getElementById('searchLayer').className + ' ' + document.querySelectorAll('#searchResults .search-result').length",
    );
}

fn typed(tab: &headless_chrome::Tab, words: &str) {
    eval(
        tab,
        &format!(
            "(function(){{ var f = document.getElementById('searchInput'); f.value = '{words}'; f.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()"
        ),
    );
}

fn until_size(tab: &headless_chrome::Tab, size: &str) {
    until(
        tab,
        &format!("(document.getElementById('searchLayer').dataset.keyboard || '') === '{size}'"),
        &format!("the dialog fitted as {size:?}"),
        Duration::from_secs(5),
        &format!("JSON.stringify({READ})"),
    );
}

fn world(
    port: u16,
    name: &str,
    size: Option<(u32, u32)>,
) -> (
    Monitor,
    harness::Chrome,
    std::sync::Arc<headless_chrome::Tab>,
) {
    let dir = base(name);
    let stores = Stores::new(&dir);
    many_sessions(&stores);
    let m = Monitor::spawn(Kind::V1, port, &dir, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    if let Some((w, h)) = size {
        phone(&tab, w, h);
    }
    m.pair(&tab);
    m.open(&tab, "?ui=app");
    until(
        &tab,
        "!!document.getElementById('searchBtn')",
        "app shell mounted",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
    (m, browser, tab)
}

/// Held sideways, in each of the heights Safari's keyboard leaves of a 292px page: the field is whole
/// and a row can be read, beside it where they do not fit under each other; in the 16px that hold
/// neither, Return puts the keyboard down in place of opening a row nobody saw. A pinch, a field without
/// the focus and the keyboard gone leave the dialog as its rules draw it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_held_sideways_keeps_the_jump_to_s_field_and_a_row_above_the_keyboard() {
    let _serial = serial();
    let (_m, _b, tab) = world(3238, "jump-keyboard-side", Some((874, 292)));
    open_jump(&tab);
    let rest = read(&tab);
    assert_eq!(
        (&rest["size"], &rest["room"], &rest["top"]),
        (&"".into(), &"".into(), &"".into()),
        "no keyboard, nothing written: {rest}"
    );

    // Safari with its tab bar: 48px, the visual viewport 41px down the page. The rows go beside.
    keyboard(&tab, 48, 41, 41);
    until_size(&tab, "beside");
    let v = read(&tab);
    assert!(
        whole_in(&v, "input", 41.0, 48.0) && whole_in(&v, "field", 41.0, 48.0),
        "48px: the field is whole above the keyboard: {v}"
    );
    assert!(
        whole_in(&v, "first", 41.0, 48.0) && n(&v, "first", "l") >= n(&v, "input", "r") - 0.5,
        "48px: a row can be read beside it: {v}"
    );

    // …and 44px, which it leaves at times: a name's row beside the field is whole there too (#s1437).
    keyboard(&tab, 44, 41, 41);
    until_room(&tab, 44);
    let v = read(&tab);
    assert!(
        whole_in(&v, "input", 41.0, 44.0) && whole_in(&v, "first", 41.0, 44.0),
        "44px: the field and a name's row are whole: {v}"
    );

    // Safari's floating bar not shown: 68px, 31px down.
    keyboard(&tab, 68, 31, 31);
    until(
        &tab,
        "document.getElementById('searchLayer').style.getPropertyValue('--jump-room') === '68px'",
        "the dialog fitted to 68px",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').getAttribute('style')",
    );
    let v = read(&tab);
    assert!(
        whole_in(&v, "input", 31.0, 68.0) && whole_in(&v, "first", 31.0, 68.0),
        "68px: the field and a row are whole: {v}"
    );

    // iOS moves its viewport with a scroll alone, and no resize: the dialog follows. The same keyboard told
    // again writes nothing.
    eval(&tab, "(function(){ ['offsetTop', 'pageTop'].forEach(function (p) { Object.defineProperty(visualViewport, p, { configurable: true, get: function () { return 10; } }); }); visualViewport.dispatchEvent(new Event('scroll')); return true; })()");
    until(
        &tab,
        "document.getElementById('searchLayer').style.getPropertyValue('--jump-top') === '10px'",
        "the dialog to follow a scroll of the viewport",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').getAttribute('style')",
    );
    let writes = eval(&tab, "(function(){ var layer = document.getElementById('searchLayer'), seen = new MutationObserver(function () {}); seen.observe(layer, { attributes: true }); ['resize', 'scroll', 'resize'].forEach(function (t) { visualViewport.dispatchEvent(new Event(t)); }); var n = seen.takeRecords().length; seen.disconnect(); return n; })()");
    assert_eq!(writes, 0, "the same keyboard told again writes nothing");

    // Safari's bars gone (measured on a page that was scrolled, 282px), or the Home Screen app: 158px and
    // 126px. A row stands under the field.
    for (room, page) in [(158u32, 282u32), (126, 0)] {
        keyboard(&tab, room, 0, page);
        until_size(&tab, "small");
        let v = read(&tab);
        assert!(
            whole_in(&v, "input", 0.0, f64::from(room))
                && whole_in(&v, "first", 0.0, f64::from(room))
                && n(&v, "first", "t") >= n(&v, "input", "b") - 0.5
                && n(&v, "box", "b") <= f64::from(room) + 0.5,
            "{room}px: the field, a row under it, and the box ends above the keyboard: {v}"
        );
    }

    // A conversation's row (#s1437) is whole too, its line on one line; beside the field the group's head
    // goes, or it would take the room of the one row.
    typed(&tab, "count nest");
    until(
        &tab,
        "!!document.querySelector('#searchResults .result-said')",
        "what was said, which is no session's name",
        Duration::from_secs(10),
        "document.getElementById('searchResults').textContent",
    );
    // Safari leaves 44px at times, where a row of 44.4px lost the tails of its quoted line's letters.
    for (room, size) in [(126u32, "small"), (48, "beside"), (44, "beside")] {
        keyboard(&tab, room, 0, 0);
        until_size(&tab, size);
        until_room(&tab, room);
        let v = read(&tab);
        assert!(
            whole_in(&v, "input", 0.0, f64::from(room))
                && whole_in(&v, "first", 0.0, f64::from(room)),
            "{room}px: the field and a quoted line are whole: {v}"
        );
        let line = eval(&tab, "(function(){ var r = document.querySelector('.result-said'), l = r.querySelector('.result-line').getBoundingClientRect(), b = r.getBoundingClientRect(), s = document.getElementById('searchResults').getBoundingClientRect(); return JSON.stringify({ ok: l.height < 20 && l.top >= b.top && l.bottom <= b.bottom + 0.1 && l.bottom <= s.bottom + 0.1, line: [l.top, l.bottom], row: [b.top, b.bottom], list: [s.top, s.bottom] }); })()");
        let line = line.as_str().unwrap_or_default().to_owned();
        assert!(
            line.starts_with("{\"ok\":true"),
            "{room}px: one line, inside its row and what the list shows: {line}"
        );
    }

    // The words for no match are whole too, under the field and beside it.
    typed(&tab, "qqqq");
    until(
        &tab,
        "/says this/.test((document.querySelector('#searchResults .no-results') || {}).textContent)",
        "the words for no match",
        Duration::from_secs(10),
        "document.getElementById('searchResults').textContent",
    );
    for (room, size) in [(126u32, "small"), (48, "beside"), (44, "beside")] {
        keyboard(&tab, room, 0, 0);
        until_size(&tab, size);
        until_room(&tab, room);
        let v = read(&tab);
        assert!(
            whole_in(&v, "none", 0.0, f64::from(room)),
            "{room}px: the words for no match are whole: {v}"
        );
    }
    typed(&tab, "nest count");
    keyboard(&tab, 126, 0, 0);
    until_size(&tab, "small");

    // A pinch is the reader's: the dialog is as its rules draw it.
    eval(&tab, "(function(){ Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 2; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()");
    until_size(&tab, "");
    eval(&tab, "(function(){ delete visualViewport.scale; visualViewport.dispatchEvent(new Event('resize')); return true; })()");
    until_size(&tab, "small");

    // The focus gone under a viewport that stays short is no keyboard's (#s451).
    eval(
        &tab,
        "(function(){ document.getElementById('searchInput').blur(); return true; })()",
    );
    until_size(&tab, "");
    eval(
        &tab,
        "(function(){ document.getElementById('searchInput').focus(); return true; })()",
    );
    until_size(&tab, "small");

    // 16px: a row there is nobody's to choose unseen. Return puts the keyboard down, the dialog stays.
    keyboard(&tab, 16, 0, 0);
    until_size(&tab, "beside");
    let was = eval(&tab, "location.href");
    // While an input method composes, Return is its own: Chrome says so, WebKit by keyCode 229.
    for how in ["isComposing: true", "keyCode: 229"] {
        eval(&tab, &format!("(function(){{ document.getElementById('searchInput').dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', {how}, bubbles: true, cancelable: true }})); return true; }})()"));
        let v = read(&tab);
        assert!(
            v["open"] == true && v["typing"] == true,
            "{how}: a Return that commits words leaves the keyboard up: {v}"
        );
        let lit =
            "document.querySelector('#searchResults .search-result.active').dataset.globalIndex";
        let was = eval(&tab, lit);
        eval(&tab, &format!("(function(){{ document.getElementById('searchInput').dispatchEvent(new KeyboardEvent('keydown', {{ key: 'ArrowDown', {how}, bubbles: true, cancelable: true }})); return true; }})()"));
        assert_eq!(
            eval(&tab, lit),
            was,
            "{how}: an arrow among the candidates leaves the highlight"
        );
    }
    let enter = "(function(){ document.getElementById('searchInput').dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); return true; })()";
    keyboard(&tab, 43, 0, 0);
    eval(&tab, enter);
    let v = read(&tab);
    assert!(
        v["open"] == true && v["typing"] == false && eval(&tab, "location.href") == was,
        "under a row's 44px Return puts the keyboard down and opens nothing: {v}"
    );
    no_keyboard(&tab);
    until_size(&tab, "");
    let back = read(&tab);
    assert_eq!(
        (&back["box"], &back["input"], &back["room"], &back["top"]),
        (&rest["box"], &rest["input"], &"".into(), &"".into()),
        "the keyboard gone, the dialog is where it was"
    );

    // With a row in sight Return ends the typing all the same (#s1483), and opens the row an arrow is on.
    eval(
        &tab,
        "(function(){ document.getElementById('searchInput').focus(); return true; })()",
    );
    keyboard(&tab, 48, 41, 41);
    until_size(&tab, "beside");
    eval(&tab, enter);
    let v = read(&tab);
    assert!(
        v["open"] == true && v["typing"] == false && eval(&tab, "location.href") == was,
        "a phone's Return opens nothing: {v}"
    );
    eval(
        &tab,
        "(function(){ var f = document.getElementById('searchInput'); f.focus(); f.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); return true; })()",
    );
    until_size(&tab, "beside");
    eval(&tab, enter);
    until(
        &tab,
        "!document.getElementById('searchLayer').classList.contains('production-open') && location.href.indexOf('session=') >= 0",
        "Return to open the row an arrow is on",
        Duration::from_secs(5),
        "location.href",
    );
}

/// A row pressed over the keyboard is the row that opens. The press must not take the focus from the
/// field: the keyboard's room would go with it, and the rows would move before the release.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_row_pressed_over_the_keyboard_stays_under_the_press_and_opens() {
    use headless_chrome::protocol::cdp::Input;
    let _serial = serial();
    let (_m, _b, tab) = world(3240, "jump-keyboard-press", Some((874, 402)));
    open_jump(&tab);
    keyboard(&tab, 158, 0, 0);
    until_size(&tab, "small");
    let before = read(&tab);
    let (x, y) = (
        (n(&before, "second", "l") + n(&before, "second", "r")) / 2.0,
        (n(&before, "second", "t") + n(&before, "second", "b")) / 2.0,
    );
    let name = eval(
        &tab,
        "document.querySelectorAll('#searchResults .search-result b')[1].textContent",
    );
    let nth: u32 = name
        .as_str()
        .and_then(|t| t.rsplit(' ').next())
        .and_then(|t| t.parse().ok())
        .expect("the second row names its session");
    let mouse = |kind| {
        tab.call_method(Input::DispatchMouseEvent {
            Type: kind,
            x,
            y,
            modifiers: None,
            timestamp: None,
            button: Some(Input::MouseButton::Left),
            buttons: None,
            click_count: Some(1),
            force: None,
            tangential_pressure: None,
            tilt_x: None,
            tilt_y: None,
            twist: None,
            delta_x: None,
            delta_y: None,
            pointer_Type: None,
        })
        .expect("a mouse event");
    };
    mouse(Input::DispatchMouseEventTypeOption::MousePressed);
    // A layout the press asked for would have been drawn by then.
    eval(&tab, TWO_FRAMES);
    let held = read(&tab);
    assert_eq!(
        (&held["typing"], &held["second"]),
        (&true.into(), &before["second"]),
        "the press leaves the focus in the field and the row under it"
    );
    mouse(Input::DispatchMouseEventTypeOption::MouseReleased);
    until(
        &tab,
        &format!("!document.getElementById('searchLayer').classList.contains('production-open') && location.href.indexOf('{}') >= 0", sid(nth)),
        "the row pressed to open",
        Duration::from_secs(5),
        "location.href",
    );
}

/// A drag of the results puts the keyboard down, and for 400ms the press iOS makes of its release opens
/// nothing (#s1483). A tap in that time is the reader's own, which a touch begins: it opens the row it is on.
/// The drag, that press and the tap are one script, so a slow machine cannot put the tap after the 400ms.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_tap_right_after_a_drag_of_the_results_opens_the_row_it_is_on() {
    let _serial = serial();
    let (_m, _b, tab) = world(3258, "jump-keyboard-drag-tap", Some((402, 714)));
    open_jump(&tab);
    keyboard(&tab, 415, 0, 0);
    until_size(&tab, "tall");
    let before = read(&tab);
    let (x, y) = (
        (n(&before, "second", "l") + n(&before, "second", "r")) / 2.0,
        (n(&before, "second", "t") + n(&before, "second", "b")) / 2.0,
    );
    let was = eval(&tab, "location.href");
    // The finger lifts 40px up, and the press and the tap are both there, on the row in sight at that point.
    let said = eval(
        &tab,
        &format!(
            r#"(function(){{
  var x = {x}, from = {y}, y = from - 40, layer = document.getElementById('searchLayer');
  function row() {{ return document.elementFromPoint(x, y).closest('.search-result'); }}
  function touch(on, type, at) {{ on.dispatchEvent(new TouchEvent(type, {{ bubbles: true, cancelable: true, touches: at === null ? [] : [new Touch({{ identifier: 9, target: on, clientX: x, clientY: at }})] }})); }}
  function press(on) {{ ['mousedown', 'mouseup', 'click'].forEach(function (type) {{ on.dispatchEvent(new MouseEvent(type, {{ bubbles: true, cancelable: true, clientX: x, clientY: y }})); }}); }}
  function open() {{ return layer.classList.contains('production-open'); }}
  var held = document.elementFromPoint(x, from).closest('.search-result');
  touch(held, 'touchstart', from); touch(held, 'touchmove', from - 20); touch(held, 'touchmove', y); touch(held, 'touchend', null);
  var said = {{ typing: document.activeElement.id === 'searchInput', moved: document.getElementById('searchResults').scrollTop }};
  press(row()); said.pressed = open() && location.href;
  if (!open()) return JSON.stringify(said);
  var on = row(); said.name = on.querySelector('b').textContent;
  touch(on, 'touchstart', y); touch(on, 'touchend', null); press(on); said.tapped = !open();
  return JSON.stringify(said);
}})()"#
        ),
    );
    let said: serde_json::Value =
        serde_json::from_str(said.as_str().unwrap_or("{}")).unwrap_or_default();
    assert!(
        said["typing"] == false && said["moved"] == 40,
        "the drag ended the typing and moved the list with the finger: {said}"
    );
    assert_eq!(
        said["pressed"], was,
        "the press that follows the release opens nothing: {said}"
    );
    assert_eq!(said["tapped"], true, "a tap of its own opens a row: {said}");
    let nth: u32 = said["name"]
        .as_str()
        .and_then(|t| t.rsplit(' ').next())
        .and_then(|t| t.parse().ok())
        .expect("the row tapped names its session");
    until(
        &tab,
        &format!("location.href.indexOf('{}') >= 0", sid(nth)),
        "the row tapped to open",
        Duration::from_secs(5),
        "location.href",
    );
}

/// Upright the dialog stands where it stood, and its list ends above the keyboard, so its last row can
/// be scrolled into sight. On a desktop nothing is written.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_upright_phone_s_jump_to_ends_above_the_keyboard_and_a_desktop_s_is_left_alone() {
    let _serial = serial();
    let (_m, _b, tab) = world(3239, "jump-keyboard-up", Some((402, 714)));
    open_jump(&tab);
    let rest = read(&tab);
    keyboard(&tab, 415, 0, 0);
    until_size(&tab, "tall");
    let v = read(&tab);
    assert_eq!(
        (&v["input"], &v["first"], &v["box"]["t"]),
        (&rest["input"], &rest["first"], &rest["box"]["t"]),
        "upright the field and the first row stand where they stood"
    );
    assert!(
        n(&v, "box", "b") <= 415.0,
        "the box ends above the keyboard: {v}"
    );
    eval(&tab, "(function(){ var l = document.getElementById('searchResults'); l.scrollTop = l.scrollHeight; return true; })()");
    let v = read(&tab);
    assert!(
        whole_in(&v, "last", 0.0, 415.0),
        "the last row can be brought above the keyboard: {v}"
    );

    let (_browser, desk) = chrome_tab();
    _m.pair(&desk);
    _m.open(&desk, "?ui=app");
    until(
        &desk,
        "!!document.getElementById('searchBtn')",
        "app shell mounted on a desktop",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
    open_jump(&desk);
    eval(
        &desk,
        "(function(){ visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    let v = read(&desk);
    assert_eq!(
        (&v["size"], &v["room"], &v["top"]),
        (&"".into(), &"".into(), &"".into()),
        "a desktop's dialog is left alone: {v}"
    );
}
