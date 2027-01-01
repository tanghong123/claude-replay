//! ⌘K's past searches (#s1493, agent-monitor-app#s491: "remember the query history, so common queries don't
//! have to be typed twice"): over the names of an empty box, to be made again, and to be forgotten.
//! The app shell alone: the offline page has no such box.
//!
//! Ports 3426 and 3427.

mod harness;

use harness::{
    assistant_at, base, chrome_tab, eval, finger_tap, phone, rfc3339_secs_ago, serial, until,
    user_at, Kind, Monitor, Stores,
};
use headless_chrome::Tab;
use std::time::Duration;

/// Sessions called "Watch 1" and on, the first the newest, each with one line about a lantern.
fn watches(stores: &Stores) {
    for n in 1..=4u32 {
        let (id, ts) = (
            format!("5e5510a1-0000-4000-8000-{:012}", 3_426_000 + n),
            rfc3339_secs_ago(60 * u64::from(n)),
        );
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

/// The box: its words, whether its field has the focus, the past searches it lists, the row that brings the
/// rest, how many other rows there are, the one that is chosen, and where to press the second past search, its
/// ✕ and the group's Clear: the middle of each, its size, and whether a press there reaches it.
const BOX: &str = r#"(function(){
  var field = document.getElementById('searchInput'), list = document.getElementById('searchResults'), all = function (s) { return [].slice.call(list.querySelectorAll(s)); };
  var name = function (r) { return r ? (r.querySelector('b') || r).textContent : null; };
  var spot = function (e) { if (!e) return null; var r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2; return { x: x, y: y, w: r.width, h: r.height, hit: e.contains(document.elementFromPoint(x, y)) }; };
  return JSON.stringify({ open: document.getElementById('searchLayer').classList.contains('production-open'), words: field.value, typing: document.activeElement === field,
    heads: all('.result-group>b').map(name), past: all('.result-past .search-result').map(name), more: name(all('.result-more')[0]),
    rest: all('.search-result').length - all('.result-past .search-result').length - all('.result-more').length, said: all('.result-said').length, chosen: name(list.querySelector('.active')),
    row: spot(all('.result-past .search-result')[1]), forget: spot(all('.result-forget')[1]), clear: spot(list.querySelector('.result-clear')) });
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

/// The box opened as ⌘K does, or the list's Search. Its words, if any, are selected.
fn open(tab: &Tab) -> serde_json::Value {
    eval(tab, "(function(){ document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true })); return true; })()");
    read(tab)
}

/// Real keys, over whatever is selected, and then what they find.
fn types(tab: &Tab, words: &str) {
    tab.type_str(words).expect("the keys");
    until_box(
        tab,
        &format!(
            "b.words === '{words}' && !/Searching|read$|to also search/.test(document.getElementById('searchResults').textContent.slice(0, 160))"
        ),
        "the words and their answer",
    );
}

fn press(tab: &Tab, key: &str) {
    tab.press_key(key).expect("the key");
}

fn at(tab: &Tab, spot: &serde_json::Value, how: fn(&Tab, f64, f64)) {
    how(
        tab,
        spot["x"].as_f64().expect("a place to press"),
        spot["y"].as_f64().unwrap(),
    );
}

fn click(tab: &Tab, x: f64, y: f64) {
    tab.click_point(headless_chrome::browser::tab::point::Point { x, y })
        .expect("the click");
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

fn past(names: &[&str]) -> serde_json::Value {
    serde_json::json!(names)
}

/// At a desk, with a keyboard: what was searched for and found something is listed in an empty box, the newest
/// first. The choice stays on the first name; an arrow up reaches the searches and Enter makes one again.
/// Another tab lists them too. One can be forgotten, and all of them.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_empty_box_offers_the_past_searches() {
    let _serial = serial();
    let dir = base("jump-past-desk");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3426, &dir, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, "?ui=app");
    until_list(&tab);

    let none = open(&tab);
    assert_eq!(
        (&none["past"], &none["clear"], &none["heads"]),
        (&past(&[]), &serde_json::Value::Null, &past(&[])),
        "no search yet, and no word of them: {none}"
    );
    types(&tab, "lantern");
    press(&tab, "Escape");
    // Typed over whole in one opening: the words before were a search too. One that finds nothing is none.
    assert_eq!(open(&tab)["words"], "lantern");
    types(&tab, "dusk");
    press(&tab, "Escape");
    open(&tab);
    types(&tab, "no such words");
    press(&tab, "Escape");
    open(&tab);
    types(&tab, "Watch 3");
    eval(
        &tab,
        "document.getElementById('searchInput').select(); true",
    );
    types(&tab, "report");
    eval(
        &tab,
        "document.getElementById('searchInput').select(); true",
    );
    press(&tab, "Backspace");

    let v = until_box(&tab, "b.past.length > 0", "the past searches");
    assert_eq!(
        v["past"],
        past(&["report", "Watch 3", "dusk", "lantern"]),
        "the newest first, and not the one that found nothing: {v}"
    );
    assert_eq!(
        (&v["chosen"], &v["rest"], &v["typing"]),
        (&none["chosen"], &none["rest"], &true.into()),
        "the names stand under them, and Enter still goes to the first of those: {v}"
    );
    press(&tab, "ArrowUp");
    assert_eq!(read(&tab)["chosen"], "lantern", "the row over it");
    press(&tab, "Enter");
    let v = until_box(&tab, "b.said === 4", "the search made again");
    assert_eq!(
        (&v["words"], &v["open"], &v["typing"], &v["past"]),
        (&"lantern".into(), &true.into(), &true.into(), &past(&[])),
        "its words in the field, and what they find: {v}"
    );
    press(&tab, "Escape");

    // A tab of its own has no words of this one's, and the same searches.
    let other = browser.new_tab().expect("another tab");
    m.open(&other, "?ui=app");
    until_list(&other);
    let v = open(&other);
    assert_eq!(
        (&v["words"], &v["past"]),
        (&"".into(), &past(&["lantern", "report", "Watch 3", "dusk"])),
        "the one made again is the newest: {v}"
    );
    assert_eq!(v["row"]["hit"], true, "{v}");
    at(&other, &v["forget"], click);
    let v = until_box(&other, "b.past.length === 3", "one forgotten");
    assert_eq!(
        (&v["past"], &v["typing"], &v["open"]),
        (
            &past(&["lantern", "Watch 3", "dusk"]),
            &true.into(),
            &true.into()
        ),
        "the ✕ beside it, and the field keeps the focus: {v}"
    );
    at(&other, &v["row"], click);
    let v = until_box(&other, "b.words === 'Watch 3'", "a click on one");
    assert_eq!(v["typing"], true, "{v}");
    eval(
        &other,
        "document.getElementById('searchInput').select(); true",
    );
    press(&other, "Backspace");
    let v = until_box(&other, "b.past.length === 3", "the past searches");
    assert_eq!(v["past"], past(&["Watch 3", "lantern", "dusk"]), "{v}");
    at(&other, &v["clear"], click);
    let v = until_box(&other, "!b.past.length", "all forgotten");
    assert_eq!(
        (&v["rest"], &v["typing"]),
        (&none["rest"], &true.into()),
        "{v}"
    );
    assert!(
        eval(&other, "localStorage.getItem('am-prod-searches')").is_null(),
        "and nothing of them is kept"
    );
}

/// On a phone: a finger makes one again and the keyboard goes down; each target is 44px. A page that goes out
/// of sight keeps its words, as iOS may end it there. Only the first few stand over the names.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_makes_a_past_search_again() {
    let _serial = serial();
    let dir = base("jump-past-phone");
    let stores = Stores::new(&dir);
    watches(&stores);
    let m = Monitor::spawn(Kind::V1, 3427, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    phone(&tab, 402, 714);
    m.pair(&tab);
    m.open(&tab, "?ui=app");
    until_list(&tab);
    eval(&tab, "document.getElementById('searchBtn').click(); true");
    types(&tab, "lantern");
    eval(&tab, "(function(){ Object.defineProperty(document, 'hidden', { configurable: true, get: function () { return true; } }); document.dispatchEvent(new Event('visibilitychange', { bubbles: true })); delete document.hidden; return true; })()");
    assert_eq!(
        eval(&tab, "localStorage.getItem('am-prod-searches')"),
        "[\"lantern\"]",
        "the words of a box that is open as the page goes out of sight"
    );
    eval(&tab, "(function(){ localStorage.setItem('am-prod-searches', JSON.stringify(['dusk', 'lantern', 'a <b>bold</b> search', 'four', 'five', 'six', 'seven', 'eight'])); document.getElementById('searchClear').click(); return true; })()");
    let v = until_box(&tab, "b.past.length > 0", "the past searches");
    assert_eq!(
        (&v["past"], &v["more"]),
        (
            &past(&["lantern", "dusk", "a <b>bold</b> search", "four", "five"]),
            &"3 more searches".into()
        ),
        "the words the ✕ emptied are the newest, and five stand there: {v}"
    );
    for part in ["row", "forget", "clear"] {
        assert!(
            v[part]["hit"] == true
                && v[part]["h"].as_f64().unwrap() >= 44.0
                && v[part]["w"].as_f64().unwrap() >= 44.0,
            "{part} can be tapped: {v}"
        );
    }
    assert_eq!(v["typing"], true, "{v}");
    at(&tab, &v["row"], finger_tap);
    let v = until_box(&tab, "b.said === 4", "what the search finds");
    assert!(
        v["words"] == "dusk" && v["typing"] == false && v["open"] == true,
        "made again, with the keyboard down: {v}"
    );
    eval(&tab, "document.getElementById('searchClear').click(); true");
    until_box(&tab, "b.past.length === 5", "the past searches");
    eval(
        &tab,
        "document.querySelector('#searchResults .result-more').click(); true",
    );
    let v = until_box(&tab, "b.past.length === 8", "the rest of them");
    assert_eq!(
        (&v["past"][0], &v["past"][7], &v["more"]),
        (&"dusk".into(), &"eight".into(), &serde_json::Value::Null),
        "{v}"
    );
}
