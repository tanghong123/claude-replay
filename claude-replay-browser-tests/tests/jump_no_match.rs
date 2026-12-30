//! ⌘K jump-to no-match wording on the app shell (desktop and 390px phone).
//!
//! When the sidebar jump-to dialog finds no matching agent, project, or session name:
//! - non-empty words (e.g. `RETRY-274`) draw "No agent, project or session has this name."
//!   and pressing Enter does nothing (keeps the dialog open and leaves in-session search empty);
//! - qualifiers-only queries (e.g. `agent:nonexistent`, `project:nonexistent`) draw
//!   "No agent, project or session has this name.";
//! - empty input (e.g. a fresh install with zero sessions) still draws "No matches".
//!
//! Ports 3225, 3226 and 3227.

mod harness;

use harness::{
    assistant_at, at, base, chrome_tab, eval, phone, serial, until, user_at, Kind, Monitor, Stores,
};
use std::time::Duration;

const SID: &str = "5e5510a1-0000-4000-8000-000000003225";

/// Whether the drawer is open and done moving.
const DRAWER_OPEN: &str = "(function(){ var s = document.querySelector('#app > .sidebar').getBoundingClientRect(); return !document.getElementById('app').classList.contains('mobile-detail') && Math.abs(s.left) <= 1; })()";
const DRAWER_STATE: &str = "(function(){ var s = document.querySelector('#app > .sidebar').getBoundingClientRect(); return document.getElementById('app').className + ' | sidebar ' + Math.round(s.left) + '..' + Math.round(s.right); })()";

fn phone_tap(tab: &headless_chrome::Tab, sel: &str) {
    let mut last = String::new();
    for _ in 0..10 {
        match tab.find_element(sel).and_then(|e| e.click().map(|_| ())) {
            Ok(()) => return,
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("could not tap {sel}: {last}");
}

fn transcript() -> String {
    [
        user_at(
            "Check the worker backoff trace for RETRY-274 in the sample log.",
            &at("00:01"),
        ),
        assistant_at(
            "The first occurrence of RETRY-274 was triggered by a gateway timeout.",
            &at("00:02"),
        ),
    ]
    .concat()
}

fn open_jump_and_type(tab: &headless_chrome::Tab, query: &str, mobile: bool) {
    if mobile {
        phone_tap(tab, "#drawerHandle");
        until(
            tab,
            DRAWER_OPEN,
            "the drawer",
            Duration::from_secs(5),
            DRAWER_STATE,
        );
        phone_tap(tab, "#searchBtn");
    } else {
        eval(
            tab,
            "(function(){ if (!document.getElementById('searchLayer').classList.contains('production-open')) document.getElementById('searchBtn').click(); return true; })()",
        );
    }
    until(
        tab,
        "document.getElementById('searchLayer').classList.contains('production-open')",
        "⌘K dialog open",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').className",
    );
    let q_json = serde_json::to_string(query).unwrap();
    eval(
        tab,
        &format!(
            "(function(){{ var el = document.getElementById('searchInput'); el.value = {q_json}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); return el.value; }})()"
        ),
    );
    until(
        tab,
        "!!document.querySelector('#searchResults .no-results')",
        "empty state drawn in ⌘K",
        Duration::from_secs(5),
        "document.getElementById('searchResults').innerHTML",
    );
}

fn drawn_no_results(tab: &headless_chrome::Tab) -> String {
    eval(
        tab,
        "document.querySelector('#searchResults .no-results').textContent.trim()",
    )
    .as_str()
    .unwrap_or("")
    .to_string()
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn unmatched_words_draw_name_only_message_and_enter_is_noop() {
    let _serial = serial();
    let dir = base("jump-no-match-words");
    let stores = Stores::new(&dir);
    stores.claude_session(SID, &transcript());
    let m = Monitor::spawn(Kind::V1, 3225, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    until(
        &tab,
        "(document.querySelector('.transcript') || {}).textContent && document.querySelector('.transcript').textContent.indexOf('RETRY-274') >= 0",
        "session transcript rendered",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );

    open_jump_and_type(&tab, "RETRY-274", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No agent, project or session has this name.",
        "desktop: non-empty unmatched query names the scope"
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#searchResults button').length"
        )
        .as_i64(),
        Some(0),
        "no action button is drawn in the empty state"
    );

    // Pressing Enter with 0 matches stays a no-op (dialog remains open, top bar stays empty).
    eval(
        &tab,
        "(function(){ var el = document.getElementById('searchInput'); el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); return true; })()",
    );
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('searchLayer').classList.contains('production-open')"
        )
        .as_bool(),
        Some(true),
        "Enter with no results keeps ⌘K open"
    );
    assert_eq!(
        eval(
            &tab,
            "document.getElementById('transcriptSearchInput').value"
        )
        .as_str()
        .unwrap(),
        "",
        "Enter with no results does not touch in-session search"
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn unmatched_qualifiers_only_draw_name_only_message_on_desktop_and_phone() {
    let _serial = serial();
    let dir = base("jump-no-match-qualifiers");
    let stores = Stores::new(&dir);
    stores.claude_session(SID, &transcript());
    let m = Monitor::spawn(Kind::V1, 3226, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    phone(&tab, 390, 844);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    until(
        &tab,
        "document.getElementById('app').classList.contains('mobile-detail') && (document.querySelector('.transcript') || {}).textContent && document.querySelector('.transcript').textContent.indexOf('RETRY-274') >= 0",
        "phone session transcript rendered",
        Duration::from_secs(30),
        "document.getElementById('app').className + ' | ' + document.body.innerText.slice(0, 200)",
    );

    open_jump_and_type(&tab, "agent:nonexistent", true);
    assert_eq!(
        drawn_no_results(&tab),
        "No agent, project or session has this name.",
        "390px phone: agent qualifier with no match names the scope"
    );

    open_jump_and_type(&tab, "project:nonexistent", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No agent, project or session has this name.",
        "390px phone: project qualifier with no match names the scope"
    );

    open_jump_and_type(&tab, "RETRY-274", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No agent, project or session has this name.",
        "390px phone: words with no match name the scope"
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn empty_input_with_zero_sessions_draws_neutral_no_matches() {
    let _serial = serial();
    let dir = base("jump-no-match-empty");
    let stores = Stores::new(&dir);
    let m = Monitor::spawn(Kind::V1, 3227, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, "?ui=app");
    until(
        &tab,
        "!!document.getElementById('searchBtn')",
        "app shell mounted",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );

    open_jump_and_type(&tab, "", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No matches",
        "empty input on zero sessions keeps neutral No matches"
    );

    open_jump_and_type(&tab, "   ", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No matches",
        "whitespace-only input on zero sessions keeps neutral No matches"
    );

    open_jump_and_type(&tab, "RETRY-274", false);
    assert_eq!(
        drawn_no_results(&tab),
        "No agent, project or session has this name.",
        "typed unmatched query on zero sessions names the scope"
    );
}
