//! ⌘K jump-to no-match wording on the app shell (desktop and 390px phone).
//!
//! When the sidebar jump-to dialog finds no matching agent, project, or session name:
//! - words nobody said either (e.g. `RETRY-999`) draw that no name matches and no recent session says
//!   them (#s1437; `conversations.rs` has the words somebody did say), and pressing Enter does nothing
//!   (keeps the dialog open and leaves in-session search empty);
//! - qualifiers-only queries (e.g. `agent:nonexistent`, `project:nonexistent`) draw
//!   "No agent, project or session name matches.";
//! - a name that exists, but outside the `agent:` or `project:` asked for, draws the same words,
//!   which stay true there;
//! - empty input (e.g. a fresh install with zero sessions) still draws "No matches".
//!
//! And the open dialog follows the list (#s1424): before the first list it says it is reading, or
//! that the reading failed; each new list is drawn with the chosen row, the focused row and the
//! scroll kept, an unchanged one writes nothing, and none is drawn under a finger or a held button.
//! `CR_SHOTS=<folder>` keeps pictures of the reading state.
//!
//! Ports 3225 to 3232, 3256 and 3257.

mod harness;

use harness::{
    assistant_at, at, base, chrome_tab, eval, phone, serial, until, user_at, Kind, Monitor, Stores,
};
use std::time::Duration;

const SID: &str = "5e5510a1-0000-4000-8000-000000003225";

/// Whether the drawer is open and done moving.
const DRAWER_OPEN: &str = "(function(){ var s = document.querySelector('#app > .sidebar').getBoundingClientRect(); return !document.getElementById('app').classList.contains('mobile-detail') && Math.abs(s.left) <= 1; })()";
const DRAWER_STATE: &str = "(function(){ var s = document.querySelector('#app > .sidebar').getBoundingClientRect(); return document.getElementById('app').className + ' | sidebar ' + Math.round(s.left) + '..' + Math.round(s.right); })()";

/// Taps `sel` once it has stopped moving and a tap at its middle would meet it: the drawer counts as open
/// once it has slid in, while its rows may still be folding open (#s1445).
fn phone_tap(tab: &headless_chrome::Tab, sel: &str) {
    until(
        tab,
        &format!("(function(){{ var b = document.querySelector('{sel}'); if (!b) return false; var r = b.getBoundingClientRect(), hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!hit && b.contains(hit) && !document.getAnimations().some(function (a) {{ var t = a.effect && a.effect.target; return a.playState === 'running' && !!t && t.contains(b); }}); }})()"),
        "a place to tap, holding still",
        Duration::from_secs(10),
        DRAWER_STATE,
    );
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
        format!(
            "{{\"type\":\"ai-title\",\"aiTitle\":\"backoff trace\",\"sessionId\":\"{SID}\"}}\n"
        ),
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
    // The list's first answer is waited for too: until it, the line says it is being read (#s1424).
    until(
        tab,
        "(document.querySelector('#searchResults .no-results') || { textContent: 'Reading' }).textContent.indexOf('Reading') < 0",
        "empty state drawn in ⌘K, the list read",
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

/// The one line for words that are in no name and in no recent conversation. While the search for them is
/// out, the conversations' head says so in its place.
fn until_nobody_said(tab: &headless_chrome::Tab) {
    until(
        tab,
        "(document.querySelector('#searchResults .no-results') || {}).textContent === 'No name matches, and no session active in the last 14 days says this.'",
        "words nobody said, with what was searched",
        Duration::from_secs(10),
        "document.getElementById('searchResults').innerHTML",
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn unmatched_words_draw_what_was_searched_and_enter_is_noop() {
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

    open_jump_and_type(&tab, "RETRY-999", false);
    until_nobody_said(&tab);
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
    desktop(&tab);
    m.pair(&tab);
    for mobile in [false, true] {
        let at = if mobile {
            "390px phone"
        } else {
            "1200px desktop"
        };
        if mobile {
            phone(&tab, 390, 844);
        }
        m.open(&tab, &format!("?ui=app&session={SID}"));
        until(
            &tab,
            &format!("innerWidth === {} && (!{mobile} || document.getElementById('app').classList.contains('mobile-detail')) && (document.querySelector('.transcript') || {{}}).textContent && document.querySelector('.transcript').textContent.indexOf('RETRY-274') >= 0", if mobile { 390 } else { 1200 }),
            "session transcript rendered",
            Duration::from_secs(30),
            "innerWidth + ' ' + document.getElementById('app').className + ' | ' + document.body.innerText.slice(0, 200)",
        );
        if mobile {
            open_dialog_on_a_phone(&tab);
        } else {
            open_dialog(&tab);
        }
        until_listed(&tab, "", "backoff trace");

        open_jump_and_type(&tab, "RETRY-999", false);
        until_nobody_said(&tab);
        for (query, what) in [
            ("agent:nonexistent", "agent qualifier"),
            ("project:nonexistent", "project qualifier"),
        ] {
            open_jump_and_type(&tab, query, false);
            assert_eq!(
                drawn_no_results(&tab),
                "No agent, project or session name matches.",
                "{at}: {what} with no match names the scope"
            );
        }
    }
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

    open_jump_and_type(&tab, "RETRY-999", false);
    until_nobody_said(&tab);
}

/// Two agents with one session each: "invoices" under Claude Code in /r, "payments" under Codex in
/// /cx. Each has just been written, so neither is hidden as idle.
fn two_agents(stores: &Stores) {
    let ts = harness::rfc3339_secs_ago(60);
    stores.claude_session(
        SID,
        &format!(
            "{{\"type\":\"ai-title\",\"aiTitle\":\"invoices\",\"sessionId\":\"{SID}\"}}\n{}{}",
            user_at("invoices", &ts),
            assistant_at("Done.", &ts)
        ),
    );
    let id = "5e5510a1-0000-4000-8000-000000003228";
    stores.codex_session(
        id,
        &format!(
            "{{\"timestamp\":\"{ts}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/cx\",\"originator\":\"codex-tui\",\"cli_version\":\"0.147.0\"}}}}\n\
             {{\"timestamp\":\"{ts}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"payments\"}}]}}}}\n\
             {{\"timestamp\":\"{ts}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"phase\":\"final_answer\",\"content\":[{{\"type\":\"output_text\",\"text\":\"Done.\"}}]}}}}\n"
        ),
    );
}

/// Type `query` once into the open ⌘K and wait until it lists a session called `name`: the dialog
/// draws a list that arrives after it was typed in (#s1424).
fn until_listed(tab: &headless_chrome::Tab, query: &str, name: &str) {
    let (query, name) = (
        serde_json::to_string(query).unwrap(),
        serde_json::to_string(name).unwrap(),
    );
    eval(
        tab,
        &format!(
            "(function(){{ var el = document.getElementById('searchInput'); el.value = {query}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); return 1; }})()"
        ),
    );
    until(
        tab,
        &format!(
            "[...document.querySelectorAll('#searchResults .search-result')].some(function (r) {{ return (r.querySelector('.result-kind') || {{}}).textContent === 'session' && r.querySelector('b').textContent === {name}; }})"
        ),
        &format!("{query} to list the session {name}"),
        Duration::from_secs(30),
        "document.getElementById('searchResults').innerHTML",
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_name_outside_the_qualifier_is_not_said_to_be_missing() {
    let _serial = serial();
    let dir = base("jump-no-match-other-agent");
    let stores = Stores::new(&dir);
    two_agents(&stores);
    let m = Monitor::spawn(Kind::V1, 3228, &dir, Some(&stores), true);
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
    eval(
        &tab,
        "(function(){ document.getElementById('searchBtn').click(); return true; })()",
    );

    // Both sessions are there, each found under its own agent.
    until_listed(&tab, "agent:claude invoices", "invoices");
    until_listed(&tab, "agent:codex payments", "payments");

    for query in ["agent:claude payments", "project:r payments"] {
        open_jump_and_type(&tab, query, false);
        until(
            &tab,
            "(document.querySelector('#searchResults .no-results') || {}).textContent === 'No name matches there, and no session active there in the last 14 days says this.'",
            &format!("{query}: a session called payments exists outside it"),
            Duration::from_secs(10),
            "document.getElementById('searchResults').innerHTML",
        );
    }
}

// ── the open dialog follows the list (#s1424) ───────────────────────────────────────────────

fn sid_of(n: u32) -> String {
    format!("5e5510a1-0000-4000-8000-{n:012}")
}

/// A Claude session titled `title`, last written `ago` seconds ago (the list orders by that).
fn titled(stores: &Stores, n: u32, title: &str, ago: u64) -> std::path::PathBuf {
    let sid = sid_of(n);
    let ts = harness::rfc3339_secs_ago(ago);
    let path = stores.claude_session(
        &sid,
        &format!(
            "{{\"type\":\"ai-title\",\"aiTitle\":\"{title}\",\"sessionId\":\"{sid}\"}}\n{}{}",
            // Nobody says the name, so the box lists it as a name alone (#s1437).
            user_at("Count.", &ts),
            assistant_at("Done.", &ts)
        ),
    );
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(ago))
        .unwrap();
    path
}

/// A desktop window 1200 wide, whatever size the browser opened at.
fn desktop(tab: &headless_chrome::Tab) {
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetDeviceMetricsOverride {
            width: 1200,
            height: 800,
            device_scale_factor: 1.0,
            mobile: false,
            scale: None,
            screen_width: None,
            screen_height: None,
            position_x: None,
            position_y: None,
            dont_set_visible_size: None,
            screen_orientation: None,
            viewport: None,
            display_feature: None,
            device_posture: None,
        },
    )
    .expect("desktop metrics");
}

const DIALOG_OPEN: &str =
    "document.getElementById('searchLayer').classList.contains('production-open')";

fn open_dialog(tab: &headless_chrome::Tab) {
    until(
        tab,
        "!!document.getElementById('searchBtn')",
        "app shell mounted",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
    eval(tab, "document.getElementById('searchBtn').click(); true");
    until(
        tab,
        DIALOG_OPEN,
        "⌘K dialog open",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').className",
    );
}

/// The drawer's rows folded away, with their glide open held off for 3s: what a tap meets while the rows
/// are still folding open. `FOLD_LEFT` puts the drawer's own styles back.
const FOLD_HELD: &str = "(function(){ var app = document.getElementById('app'), nav = document.querySelector('#app > .sidebar > .nav'); nav.style.setProperty('--nav-h', (nav.scrollHeight + 16) + 'px'); nav.style.transition = 'none'; app.classList.add('nav-sliding', 'nav-away'); nav.getBoundingClientRect(); nav.style.transition = ''; nav.style.transitionDelay = '3s'; nav.getBoundingClientRect(); app.classList.remove('nav-away'); return true; })()";
const FOLD_LEFT: &str = "(function(){ var nav = document.querySelector('#app > .sidebar > .nav'); nav.style.transitionDelay = ''; document.getElementById('app').classList.remove('nav-sliding'); return true; })()";

/// Search in the phone's drawer, which is opened first where it is not.
fn open_dialog_on_a_phone(tab: &headless_chrome::Tab) {
    until(
        tab,
        "!!document.getElementById('searchBtn') && !!document.getElementById('drawerHandle')",
        "app shell mounted",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
    if eval(tab, DRAWER_OPEN).as_bool() != Some(true) {
        phone_tap(tab, "#drawerHandle");
        until(
            tab,
            DRAWER_OPEN,
            "the drawer",
            Duration::from_secs(5),
            DRAWER_STATE,
        );
    }
    phone_tap(tab, "#searchBtn");
    until(
        tab,
        DIALOG_OPEN,
        "⌘K dialog open",
        Duration::from_secs(5),
        "document.getElementById('searchLayer').className",
    );
}

fn type_in(tab: &headless_chrome::Tab, query: &str) {
    let query = serde_json::to_string(query).unwrap();
    eval(
        tab,
        &format!("(function(){{ var el = document.getElementById('searchInput'); el.value = {query}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); return 1; }})()"),
    );
}

/// What the dialog draws: whether it is open, its empty line, the names' rows and kinds (past searches are not
/// names, `jump_past.rs`), the chosen row's number, the results' scroll and how far they can scroll.
const DIALOG: &str = "(function(){ var l = document.getElementById('searchResults'), rows = [...l.querySelectorAll('.search-result:not(.result-said, .result-more, .result-past *)')], empty = l.querySelector('.no-results'); return JSON.stringify({ open: document.getElementById('searchLayer').classList.contains('production-open'), empty: empty ? empty.textContent.trim() : null, rows: rows.map(function (r) { return r.querySelector('b').textContent; }), kinds: rows.map(function (r) { return r.querySelector('.result-kind').textContent; }), at: rows.findIndex(function (r) { return r.classList.contains('active'); }), top: l.scrollTop, room: l.scrollHeight - l.clientHeight }); })()";

fn dialog(tab: &headless_chrome::Tab) -> serde_json::Value {
    serde_json::from_str(eval(tab, DIALOG).as_str().unwrap_or("{}")).unwrap_or_default()
}

fn rows(d: &serde_json::Value) -> Vec<String> {
    d["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The chosen row as `(number, name, kind)`.
fn chosen(d: &serde_json::Value) -> (i64, String, String) {
    let at = d["at"].as_i64().unwrap_or(-1);
    let of = |key: &str| {
        d[key]
            .get(at.max(0) as usize)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    (at, of("rows"), of("kinds"))
}

fn until_dialog(
    tab: &headless_chrome::Tab,
    done: impl Fn(&serde_json::Value) -> bool,
    what: &str,
) -> serde_json::Value {
    let start = std::time::Instant::now();
    loop {
        let d = dialog(tab);
        if done(&d) {
            return d;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}: {d}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn until_opened(tab: &headless_chrome::Tab, sid: &str, what: &str) {
    until(
        tab,
        &format!("!({DIALOG_OPEN}) && new URL(location.href).searchParams.get('session') === '{sid}'"),
        what,
        Duration::from_secs(10),
        "location.search + ' | ' + document.getElementById('searchLayer').className + ' | ' + document.getElementById('searchResults').innerHTML.slice(0, 600)",
    );
}

fn shot(tab: &headless_chrome::Tab, name: &str) {
    if let Some(dir) = std::env::var_os("CR_SHOTS") {
        use headless_chrome::protocol::cdp::Page::CaptureScreenshotFormatOption::Png;
        std::fs::create_dir_all(&dir).unwrap();
        let png = tab.capture_screenshot(Png, None, None, true).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), png).unwrap();
    }
}

/// Every ask for the list, held by the page from its first until the case lets it go or fails it.
const HOLD_EVERY_LIST: &str = r#"(function () {
  window.__waiting = []; window.__open = false;
  var real = window.fetch;
  window.fetch = function (input) {
    var self = this, args = arguments;
    if (window.__open || !/\/api\/sessions(\?|$)/.test(String(input && input.url || input))) return real.apply(self, args);
    return new Promise(function (resolve) {
      window.__waiting.push({ go: function () { resolve(real.apply(self, args)); }, fail: function () { resolve(new Response('', { status: 500 })); } });
    });
  };
})()"#;

fn until_an_ask_waits(tab: &headless_chrome::Tab) {
    until(
        tab,
        "!!window.__waiting && window.__waiting.length > 0",
        "the page's ask for the list, held",
        Duration::from_secs(20),
        "typeof window.__waiting",
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_dialog_follows_a_first_list_that_comes_late() {
    let _serial = serial();
    let dir = base("jump-follow-late");
    let stores = Stores::new(&dir);
    // "invoices" is the newer, so it is the session the app opens by itself.
    titled(&stores, 1, "invoices", 60);
    titled(&stores, 2, "payments", 600);
    let m = Monitor::spawn(Kind::V1, 3229, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    tab.call_method(
        headless_chrome::protocol::cdp::Page::AddScriptToEvaluateOnNewDocument {
            source: HOLD_EVERY_LIST.to_string(),
            world_name: None,
            include_command_line_api: None,
            run_immediately: None,
        },
    )
    .expect("the list is held");

    for mobile in [false, true] {
        if mobile {
            phone(&tab, 390, 844);
        } else {
            desktop(&tab);
        }
        m.open(&tab, "?ui=app");
        until_an_ask_waits(&tab);
        if mobile {
            open_dialog_on_a_phone(&tab);
        } else {
            open_dialog(&tab);
        }
        let reading = "Reading the session list…";
        assert_eq!(dialog(&tab)["empty"], reading, "nothing typed");
        type_in(&tab, "payments");
        assert_eq!(dialog(&tab)["empty"], reading, "a name typed");
        shot(
            &tab,
            if mobile {
                "reading-390"
            } else {
                "reading-1200"
            },
        );

        if !mobile {
            // The first reading fails: the dialog says what the list's toast says, and goes on
            // saying it while the next ask is out.
            eval(&tab, "window.__waiting.shift().fail(); true");
            let failed = "Session scan failed — retrying";
            until_dialog(&tab, |d| d["empty"] == failed, "the failed reading said");
            until_an_ask_waits(&tab);
            assert_eq!(dialog(&tab)["empty"], failed, "the retry is out");
        }

        eval(
            &tab,
            "window.__open = true; window.__waiting.shift().go(); true",
        );
        until_dialog(
            &tab,
            |d| rows(d) == ["payments"],
            "the row, with no further key",
        );
        if mobile {
            phone_tap(&tab, "#searchResults .search-result");
        } else {
            tab.press_key("Enter").unwrap();
        }
        until_opened(&tab, &sid_of(2), "the row's session opens");
    }
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_chosen_row_and_the_scroll_stay_as_the_list_changes() {
    let _serial = serial();
    let dir = base("jump-follow-chosen");
    let stores = Stores::new(&dir);
    let job: Vec<_> = (1..=20)
        .map(|n| titled(&stores, n, &format!("job-{n:02}"), 100 + 10 * u64::from(n)))
        .collect();
    let m = Monitor::spawn(Kind::V1, 3230, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    desktop(&tab);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={}", sid_of(1)));
    open_dialog(&tab);
    type_in(&tab, "job");
    let d = until_dialog(&tab, |d| rows(d).len() == 20, "the twenty jobs");
    assert!(d["room"].as_i64().unwrap_or(0) > 200, "they scroll: {d}");

    // Nothing but typing: the choice is the first row, whichever row that now is.
    titled(&stores, 31, "job-new", 40);
    let d = until_dialog(
        &tab,
        |d| rows(d).first().is_some_and(|r| r == "job-new"),
        "a newer job at the top",
    );
    assert_eq!(
        chosen(&d).0,
        0,
        "typed and not moved: the first row is chosen: {d}"
    );

    // Arrows choose a row, and it stays chosen where it goes.
    tab.press_key("ArrowDown").unwrap();
    tab.press_key("ArrowDown").unwrap();
    assert_eq!(chosen(&dialog(&tab)).1, "job-02", "the third row");
    eval(
        &tab,
        "document.getElementById('searchResults').scrollTop = 150; true",
    );
    titled(&stores, 32, "job-newer", 30);
    let d = until_dialog(
        &tab,
        |d| rows(d).first().is_some_and(|r| r == "job-newer"),
        "another newer job at the top",
    );
    assert_eq!(
        (chosen(&d).0, chosen(&d).1.as_str()),
        (3, "job-02"),
        "the same row: {d}"
    );
    // The row came above the ones in sight: they stay where they were, and so does the reader (#s1483).
    let row = eval(
        &tab,
        "(function(){ var r = document.querySelectorAll('#searchResults .search-result'); return r[1].getBoundingClientRect().top - r[0].getBoundingClientRect().top; })()",
    )
    .as_f64()
    .unwrap();
    assert!(
        (d["top"].as_f64().unwrap() - 150.0 - row).abs() <= 1.0,
        "the rows in sight stay, one of {row}px more above them: {d}"
    );

    // The chosen row gone: the choice falls to the same number.
    std::fs::remove_file(&job[1]).unwrap();
    let d = until_dialog(
        &tab,
        |d| !rows(d).iter().any(|r| r == "job-02"),
        "the chosen job gone",
    );
    assert_eq!(
        (chosen(&d).0, chosen(&d).1.as_str()),
        (3, "job-03"),
        "the nearest number: {d}"
    );
    tab.press_key("Enter").unwrap();
    until_opened(&tab, &sid_of(3), "Enter opens the chosen row");

    // Opened again it is on the row gone to, and where it was (#s1483); emptied, on its first row, at its top.
    open_dialog(&tab);
    let again = dialog(&tab);
    assert_eq!(
        (chosen(&again).1.as_str(), &again["top"]),
        ("job-03", &d["top"]),
        "opened again, it is as it was left: {again}"
    );
    type_in(&tab, "");
    let d = dialog(&tab);
    assert_eq!(
        (chosen(&d).0, d["top"].as_i64()),
        (0, Some(0)),
        "emptied, it is on its first row, at its top: {d}"
    );

    // A project's row is chosen as the project, not as the session it now leads to.
    tab.press_key("ArrowDown").unwrap();
    tab.press_key("ArrowDown").unwrap();
    let d = dialog(&tab);
    assert_eq!(chosen(&d).2, "project", "the third row: {d}");
    titled(&stores, 33, "job-newest", 10);
    let d = until_dialog(
        &tab,
        |d| rows(d).iter().any(|r| r == "job-newest"),
        "the project's newest job",
    );
    assert_eq!(chosen(&d).2, "project", "still the project's row: {d}");
    tab.press_key("Enter").unwrap();
    until_opened(&tab, &sid_of(33), "the project's newest session");

    // Typing again: the choice is the first row, whatever arrows had chosen, and it is in sight.
    open_dialog(&tab);
    type_in(&tab, "job");
    for _ in 0..10 {
        tab.press_key("ArrowDown").unwrap();
    }
    let d = dialog(&tab);
    assert!(
        chosen(&d).0 == 10 && d["top"].as_i64() > Some(0),
        "ten rows down, the results scrolled after it: {d}"
    );
    type_in(&tab, "job-");
    let d = dialog(&tab);
    assert_eq!(
        (chosen(&d).0, d["top"].as_i64()),
        (0, Some(0)),
        "typed again: the first row is chosen, at the top: {d}"
    );

    // The names stand latest active first. The first row in sight says something and goes to the top: the
    // reader doesn't go with it, and the rows they look at stay.
    let sight = "(function(){ var l = document.getElementById('searchResults'), t = l.getBoundingClientRect().top; return JSON.stringify([].filter.call(l.querySelectorAll('.search-result'), function (r) { return r.getBoundingClientRect().bottom > t; }).slice(0, 2).map(function (r) { return [r.querySelector('b').textContent, Math.round(r.getBoundingClientRect().top - t)]; })); })()";
    eval(
        &tab,
        "document.getElementById('searchResults').scrollTop = 300; true",
    );
    let seen: Vec<(String, i64)> =
        serde_json::from_str(eval(&tab, sight).as_str().unwrap()).unwrap();
    let n: u32 = seen[0]
        .0
        .trim_start_matches("job-")
        .parse()
        .expect("a numbered job");
    titled(&stores, n, &seen[0].0, 0);
    until_dialog(
        &tab,
        |d| rows(d).first() == Some(&seen[0].0),
        "the first job in sight at the top",
    );
    let now: Vec<(String, i64)> =
        serde_json::from_str(eval(&tab, sight).as_str().unwrap()).unwrap();
    assert_eq!(now[1], seen[1], "the rows in sight stay: {seen:?} {now:?}");
}

/// What holds the focus: a result row's name, else an element's id or tag.
const FOCUSED: &str = "(function(){ var a = document.activeElement; return a.matches('#searchResults .search-result') ? a.querySelector('b').textContent : a.id || a.tagName; })()";

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_focused_row_keeps_the_focus_as_the_list_changes() {
    let _serial = serial();
    let dir = base("jump-follow-focus");
    let stores = Stores::new(&dir);
    let job: Vec<_> = (1..=5)
        .map(|n| titled(&stores, n, &format!("job-{n:02}"), 100 + 10 * u64::from(n)))
        .collect();
    let m = Monitor::spawn(Kind::V1, 3257, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    desktop(&tab);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={}", sid_of(1)));
    open_dialog(&tab);
    type_in(&tab, "job");
    until_dialog(&tab, |d| rows(d).len() == 5, "the five jobs");
    let tab_to_the_second_row = |name: &str| {
        tab.press_key("Tab").unwrap();
        tab.press_key("Tab").unwrap();
        assert_eq!(
            eval(&tab, FOCUSED).as_str(),
            Some(name),
            "Tab, twice from the box, reaches the second row"
        );
    };

    // The focused row gone: the focus goes to the box.
    tab_to_the_second_row("job-02");
    std::fs::remove_file(&job[1]).unwrap();
    until_dialog(
        &tab,
        |d| !rows(d).iter().any(|r| r == "job-02"),
        "the focused job gone",
    );
    assert_eq!(eval(&tab, FOCUSED).as_str(), Some("searchInput"));

    // The focused row moved: it keeps the focus, and Enter opens it.
    tab_to_the_second_row("job-03");
    titled(&stores, 31, "job-new", 40);
    until_dialog(
        &tab,
        |d| rows(d).first().is_some_and(|r| r == "job-new"),
        "a newer job at the top",
    );
    assert_eq!(eval(&tab, FOCUSED).as_str(), Some("job-03"));
    tab.press_key("Enter").unwrap();
    until_opened(&tab, &sid_of(3), "Enter opens the focused row");
}

/// Count the answers to the list's asks the page has read, and every write to the dialog's results.
const COUNT_WRITES: &str = "(function(){ window.__polls = 0; window.__writes = 0; var real = window.fetch; window.fetch = function (input) { var answer = real.apply(this, arguments); if (/\\/api\\/sessions(\\?|$)/.test(String(input && input.url || input))) answer.then(function () { window.__polls++; }); return answer; }; new MutationObserver(function (records) { window.__writes += records.length; }).observe(document.getElementById('searchResults'), { subtree: true, childList: true, attributes: true, characterData: true }); return 1; })()";

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_reading_that_changes_nothing_writes_nothing_in_the_dialog() {
    let _serial = serial();
    let dir = base("jump-follow-unchanged");
    let stores = Stores::new(&dir);
    for n in 1..=3 {
        titled(&stores, n, &format!("job-{n:02}"), 100 + 10 * u64::from(n));
    }
    let m = Monitor::spawn(Kind::V1, 3231, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    desktop(&tab);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={}", sid_of(1)));
    open_dialog(&tab);
    type_in(&tab, "job");
    until_dialog(&tab, |d| rows(d).len() == 3, "the three jobs");
    until(
        &tab,
        "/No session active/.test(document.getElementById('searchResults').textContent)",
        "the conversations' answer, which is drawn once",
        Duration::from_secs(10),
        "document.getElementById('searchResults').textContent",
    );
    eval(&tab, COUNT_WRITES);
    until(
        &tab,
        "window.__polls >= 3",
        "three readings of the list",
        Duration::from_secs(30),
        "window.__polls",
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        eval(&tab, "window.__writes").as_i64(),
        Some(0),
        "three unchanged readings write nothing"
    );
    // The watch does see a write: a new job is drawn.
    titled(&stores, 4, "job-04", 10);
    until_dialog(&tab, |d| rows(d).len() == 4, "the fourth job");
    assert!(eval(&tab, "window.__writes").as_i64() > Some(0));
}

/// The list's world as a case that presses on the dialog watches it: every write to the results,
/// stamped; a press's own node, kept; and the first answer that names `window.__marker` held until
/// `window.__handOver()`, with `window.__read` set once the list has read it. `window.__stop` leaves
/// every later ask unanswered, so only what waited can be drawn.
const PRESS_PROBE: &str = r#"(function () {
  window.__writes = []; window.__held = []; window.__marker = null; window.__stop = false;
  window.__read = null; window.__pressed = null; window.__cancels = 0; window.__pressedAt = null;
  new MutationObserver(function () { window.__writes.push(performance.now()); }).observe(document.getElementById('searchResults'), { subtree: true, childList: true, attributes: true, characterData: true });
  addEventListener('pointerdown', function (e) { window.__pressed = e.target.closest('.search-result'); window.__pressedAt = performance.now(); }, true);
  addEventListener('pointercancel', function () { window.__cancels++; }, true);
  var real = window.fetch;
  window.fetch = function (input) {
    if (!/\/api\/sessions(\?|$)/.test(String(input && input.url || input))) return real.apply(this, arguments);
    if (window.__stop) return new Promise(function () {});
    var answer = real.apply(this, arguments), marker = window.__marker;
    if (!marker) return answer;
    return answer.then(function (r) {
      return r.clone().text().then(function (text) {
        if (text.indexOf(marker) < 0 || window.__marker !== marker) return r;
        window.__marker = null;
        var json = r.json.bind(r);
        r.json = function () { return json().then(function (v) { window.__read = performance.now(); return v; }); };
        return new Promise(function (go) { window.__held.push(function () { go(r); }); });
      });
    });
  };
  window.__handOver = function () { var held = window.__held; window.__held = []; held.forEach(function (go) { go(); }); return held.length; };
  return 1;
})()"#;

/// The middle of the dialog's row called `name`.
fn row_point(tab: &headless_chrome::Tab, name: &str) -> (f64, f64) {
    let at = harness::probe(
        tab,
        &format!("(function(){{ var r = [...document.querySelectorAll('#searchResults .search-result')].find(function (r) {{ return r.querySelector('b').textContent === '{name}'; }}).getBoundingClientRect(); return {{ x: r.left + r.width / 2, y: r.top + r.height / 2 }}; }})()"),
    );
    (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap())
}

/// A newer session `n` called `title`, which goes in at the top and moves every row down one, and
/// the answer that lists it held at the page.
fn hold_a_newer_job(tab: &headless_chrome::Tab, stores: &Stores, n: u32, title: &str, ago: u64) {
    eval(tab, &format!("window.__marker = '{}'; true", sid_of(n)));
    titled(stores, n, title, ago);
    until(
        tab,
        "window.__held.length > 0",
        "the answer listing the new job, held at the page",
        Duration::from_secs(20),
        "window.__marker",
    );
    eval(tab, "window.__writes = []; window.__read = null; true");
}

/// Hand the held answer to the list, its press still down, and check nothing was written for it.
fn hand_over_under_the_press(tab: &headless_chrome::Tab, wait: Duration, how: &str) {
    assert_eq!(eval(tab, "window.__handOver()").as_i64(), Some(1));
    until(
        tab,
        "window.__read !== null",
        "the list reads the answer",
        Duration::from_secs(5),
        "window.__held.length",
    );
    std::thread::sleep(wait);
    // By the page's own clock: 5 s after a press the page draws whatever it holds, so a check made
    // that late says nothing of the hold either way.
    let seen = harness::probe(
        tab,
        "({ since: performance.now() - window.__pressedAt, early: window.__writes.filter(function (w) { return w - window.__pressedAt < 4900; }).length })",
    );
    assert_eq!(
        seen["early"], 0,
        "a list that arrives under {how} writes nothing in the dialog"
    );
    assert!(
        seen["since"].as_f64() < Some(4900.0),
        "a fault of the run, not of the page: too slow to check the hold ({seen})"
    );
}

/// Wait for what a press held to be drawn, and how long after the press that was, by the page's clock.
fn drawn_after_the_press(tab: &headless_chrome::Tab) -> f64 {
    until(
        tab,
        "window.__writes.length > 0",
        "what the press held, drawn",
        Duration::from_secs(15),
        "window.__writes.length",
    );
    eval(tab, "window.__writes[0] - window.__pressedAt")
        .as_f64()
        .unwrap()
}

fn finger(tab: &headless_chrome::Tab, kind: &str, at: (f64, f64)) {
    use headless_chrome::protocol::cdp::Input::{
        DispatchTouchEvent, DispatchTouchEventTypeOption as Touch, TouchPoint,
    };
    let (kind, points) = match kind {
        "down" => (Touch::TouchStart, true),
        "move" => (Touch::TouchMove, true),
        _ => (Touch::TouchEnd, false),
    };
    let point = TouchPoint {
        x: at.0,
        y: at.1,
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
        touch_points: if points { vec![point] } else { Vec::new() },
        modifiers: None,
        timestamp: None,
    })
    .expect("the finger's touch");
}

/// Two fingers down, each on a row of its own, and `window.__lift(n)` to end one as a browser words
/// it: `touches` are those still down, and none of them is left on the row that ends.
const TWO_FINGERS: &str = r#"(function () {
  var all = document.querySelectorAll('#searchResults .search-result'), on = [all[2], all[4]];
  var down = on.map(function (row, id) { return new Touch({ identifier: id, target: row }); });
  on.forEach(function (row) { row.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'touch' })); });
  window.__lift = function (id) {
    var gone = down[id];
    down[id] = null;
    on[id].dispatchEvent(new TouchEvent('touchend', { bubbles: true, touches: down.filter(Boolean), targetTouches: [], changedTouches: [gone] }));
  };
  return 1;
})()"#;

fn jobs_world(
    port: u16,
    case: &str,
    mobile: bool,
) -> (
    Monitor,
    harness::Chrome,
    std::sync::Arc<headless_chrome::Tab>,
    Stores,
) {
    let dir = base(case);
    let stores = Stores::new(&dir);
    for n in 1..=14 {
        titled(&stores, n, &format!("job-{n:02}"), 100 + 10 * u64::from(n));
    }
    let m = Monitor::spawn(Kind::V1, port, &dir, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    if mobile {
        phone(&tab, 390, 844);
    } else {
        desktop(&tab);
    }
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={}", sid_of(1)));
    if mobile {
        open_dialog_on_a_phone(&tab);
    } else {
        open_dialog(&tab);
    }
    type_in(&tab, "job");
    until_dialog(&tab, |d| rows(d).len() == 14, "the fourteen jobs");
    eval(&tab, PRESS_PROBE);
    (m, browser, tab, stores)
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_finger_on_the_results_keeps_its_row_until_its_click() {
    let _serial = serial();
    let (_m, _b, tab, stores) = jobs_world(3232, "jump-follow-finger", true);

    // A tap. The page sends the click itself, 30ms after the lift as a phone's comes late (Chrome's
    // own is turned off), and only to the node the finger came down on: a row replaced gets none.
    hold_a_newer_job(&tab, &stores, 41, "job-new", 40);
    eval(&tab, "addEventListener('touchend', function (e) { e.preventDefault(); }, { capture: true, passive: false, once: true }); addEventListener('pointerup', function () { setTimeout(function () { if (window.__pressed && window.__pressed.isConnected) window.__pressed.click(); }, 30); }, { capture: true, once: true }); true");
    let at = row_point(&tab, "job-02");
    finger(&tab, "down", at);
    hand_over_under_the_press(&tab, Duration::from_millis(100), "a finger");
    finger(&tab, "up", at);
    until_opened(&tab, &sid_of(2), "the pressed row's session opens");

    // A second finger that comes and goes: the first is still down, so the rows still stay. Both
    // fingers are made in the page, since CDP lifts no one finger of two. The drawer is open with its
    // rows yet to fold open as it is asked for Search (#s1445).
    phone_tap(&tab, "#drawerHandle");
    until(
        &tab,
        DRAWER_OPEN,
        "the drawer",
        Duration::from_secs(5),
        DRAWER_STATE,
    );
    assert_eq!(eval(&tab, FOLD_HELD).as_bool(), Some(true));
    open_dialog_on_a_phone(&tab);
    assert_eq!(eval(&tab, FOLD_LEFT).as_bool(), Some(true));
    type_in(&tab, "job");
    until_dialog(&tab, |d| rows(d).len() == 15, "the list with the new job");
    hold_a_newer_job(&tab, &stores, 42, "job-second", 35);
    eval(&tab, TWO_FINGERS);
    eval(&tab, "window.__lift(1); true");
    hand_over_under_the_press(
        &tab,
        Duration::from_millis(900),
        "a finger left on the results",
    );
    eval(&tab, "window.__lift(0); true");
    let after = drawn_after_the_press(&tab);
    assert!(
        after < 4900.0,
        "drawn as the last finger lifted, not by the 5 s cap: {after} ms after the press"
    );

    // A finger that pans: no click, and the pointer is cancelled while it is still down.
    until_dialog(&tab, |d| rows(d).len() == 16, "the list with both new jobs");
    hold_a_newer_job(&tab, &stores, 43, "job-newer", 30);
    eval(&tab, "window.__cancels = 0; true");
    let at = row_point(&tab, "job-06");
    finger(&tab, "down", at);
    for step in 1..=5 {
        finger(&tab, "move", (at.0, at.1 - 20.0 * f64::from(step)));
    }
    until(
        &tab,
        "window.__cancels > 0",
        "the browser takes the pan and cancels the pointer",
        Duration::from_secs(5),
        "window.__cancels",
    );
    eval(&tab, "window.__stop = true; true");
    hand_over_under_the_press(&tab, Duration::from_millis(900), "a panning finger");
    finger(&tab, "up", (at.0, at.1 - 100.0));
    until_dialog(
        &tab,
        |d| rows(d).first().is_some_and(|r| r == "job-newer"),
        "what waited, drawn once the finger lifted",
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_held_mouse_button_keeps_its_row_until_its_click() {
    use headless_chrome::protocol::cdp::Input::{
        DispatchMouseEvent, DispatchMouseEventTypeOption as Mouse, MouseButton,
    };
    let _serial = serial();
    let (_m, _b, tab, stores) = jobs_world(3256, "jump-follow-button", false);
    hold_a_newer_job(&tab, &stores, 41, "job-new", 40);
    let (x, y) = row_point(&tab, "job-02");
    let mouse = |kind| {
        tab.call_method(DispatchMouseEvent {
            Type: kind,
            x,
            y,
            modifiers: None,
            timestamp: None,
            button: Some(MouseButton::Left),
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
        .expect("the mouse's button");
    };
    mouse(Mouse::MousePressed);
    hand_over_under_the_press(&tab, Duration::from_millis(200), "a held button");
    mouse(Mouse::MouseReleased);
    until_opened(&tab, &sid_of(2), "the pressed row's session opens");

    // A press the page never hears end (a window switched away under the button): what waited is
    // drawn 5 s after it, no sooner. No later reading comes to draw it instead.
    open_dialog(&tab);
    type_in(&tab, "job");
    until_dialog(&tab, |d| rows(d).len() == 15, "the list with the new job");
    hold_a_newer_job(&tab, &stores, 42, "job-newer", 30);
    eval(&tab, "window.__stop = true; true");
    eval(&tab, "document.querySelector('#searchResults .search-result').dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, pointerType: 'mouse' })); true");
    hand_over_under_the_press(&tab, Duration::from_millis(200), "a press with no end");
    let after = drawn_after_the_press(&tab);
    assert!(
        after >= 4990.0,
        "held for the 5 s cap: drawn {after} ms after the press"
    );
}
