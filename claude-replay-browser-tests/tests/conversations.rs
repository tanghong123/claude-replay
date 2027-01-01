//! The search in all conversations (#s1437, `docs/notes/search-in-conversations.md`): the second group of
//! ⌘K's box, and where a row of it lands. The app shell alone: the offline page holds one session.
//!
//! Ports 3401 to 3409, and 3412 to 3420.

mod harness;

use harness::{
    assistant_at, base, chrome_tab, command_at, eval, hold_pulls, phone, queue_the_head,
    rfc3339_secs_ago, serial, until, user_at, Kind, Monitor, Stores,
};
use headless_chrome::Tab;
use std::time::Duration;

const MIN: u64 = 60;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

fn sid(n: u32) -> String {
    format!("5e5510a1-0000-4000-8000-{:012}", 14_370_000 + n)
}

/// A session called `title`, its lines as given.
fn session(stores: &Stores, id: &str, title: &str, lines: &[String]) -> std::path::PathBuf {
    let title =
        format!("{{\"type\":\"ai-title\",\"aiTitle\":\"{title}\",\"sessionId\":\"{id}\"}}\n");
    stores.claude_session(id, &(title + &lines.concat()))
}

/// `turns` turns that say nothing anybody looks for, long enough to scroll, one a minute, the last one
/// `until` seconds ago.
fn filler(turns: u64, until: u64) -> Vec<String> {
    (0..turns)
        .flat_map(|n| {
            let ago = until + (turns - 1 - n) * MIN;
            [
                user_at(&format!("Ask {n} of the log."), &rfc3339_secs_ago(ago + 20)),
                assistant_at(
                    &format!("Answer {n}. {}", "The wind held all day. ".repeat(20)),
                    &rfc3339_secs_ago(ago + 10),
                ),
            ]
        })
        .collect()
}

/// Open the box and type `query` into it.
fn type_in(tab: &Tab, query: &str) {
    let query = serde_json::to_string(query).unwrap();
    eval(
        tab,
        &format!(
            "(function(){{ if (!document.getElementById('searchLayer').classList.contains('production-open')) document.getElementById('searchBtn').click(); var el = document.getElementById('searchInput'); el.value = {query}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()"
        ),
    );
}

fn press(tab: &Tab, key: &str) {
    eval(
        tab,
        &format!("(function(){{ document.getElementById('searchInput').dispatchEvent(new KeyboardEvent('keydown', {{ key: '{key}', bubbles: true, cancelable: true }})); return true; }})()"),
    );
}

/// What the box shows: its two heads, each with the note at its right, and its rows.
const BOX: &str = r#"(function(){
  var text = function (e) { return e ? e.textContent : ''; }, list = document.getElementById('searchResults');
  return JSON.stringify({ open: document.getElementById('searchLayer').classList.contains('production-open'), hint: document.getElementById('searchInput').placeholder,
    heads: [].map.call(list.querySelectorAll('.result-group'), function (g) { return [text(g.querySelector('b')), text(g.querySelector('small'))]; }),
    notes: [].map.call(list.querySelectorAll('.result-note'), text), none: text(list.querySelector('.no-results')),
    rows: [].map.call(list.querySelectorAll('.search-result'), function (r) {
      var said = r.classList.contains('result-said'), top = said ? r.querySelector('.result-top') : r.querySelector('.result-copy');
      return { kind: said ? 'said' : r.classList.contains('result-more') ? 'more' : text(r.querySelector('.result-kind')), name: text(top ? top.querySelector('b') : r), meta: text(top && top.querySelector('small')),
        line: text(r.querySelector('.result-line')), mark: text(r.querySelector('.result-line mark')), tags: r.querySelectorAll('.result-line *').length, why: text(r.querySelector('.result-why')), active: r.classList.contains('active'), dim: r.classList.contains('search-result-stale') };
    }) });
})()"#;

fn read(tab: &Tab, js: &str) -> serde_json::Value {
    serde_json::from_str(eval(tab, js).as_str().unwrap_or("{}")).unwrap_or_default()
}

/// The box once it lists `count` conversations that answer what is typed.
fn listed(tab: &Tab, count: usize) -> serde_json::Value {
    until(
        tab,
        &format!("(function(){{ var b = JSON.parse({BOX}); return b.rows.filter(function (r) {{ return r.kind === 'said'; }}).length === {count} && b.heads.length > 0 && !/Searching|read$/.test(b.heads[b.heads.length - 1][1]); }})()"),
        &format!("{count} conversations listed"),
        Duration::from_secs(15),
        BOX,
    );
    read(tab, BOX)
}

fn names(shown: &serde_json::Value, kind: &str) -> Vec<String> {
    let rows = shown["rows"].as_array().unwrap();
    let of = rows.iter().filter(|r| kind.is_empty() || r["kind"] == kind);
    of.map(|r| r["name"].as_str().unwrap().to_string())
        .collect()
}

/// Where a search inside the open session stands: its words, its count, the match it is on (which may lie
/// in several marks), whether that is in sight, and whose record holds it.
const LANDED: &str = r#"(function(){
  var marks = [].slice.call(document.querySelectorAll('.virtual-window mark.search-mark.current, .virtual-window mark.search-mark-more.current')), view = document.querySelector('.transcript').getBoundingClientRect();
  var box = marks.length ? marks[0].getBoundingClientRect() : null, row = marks.length ? marks[0].closest('[data-record-kind]') : null;
  var top = null; [].forEach.call(document.querySelectorAll('.virtual-window .turn'), function (t) { var r = t.getBoundingClientRect(); if (top === null && r.bottom > view.top + 60) top = t.textContent.trim().slice(0, 40); });
  return JSON.stringify({ session: new URLSearchParams(location.search).get('session'), open: document.getElementById('searchLayer').classList.contains('production-open'),
    field: document.getElementById('transcriptSearchInput').value, count: document.getElementById('transcriptSearchCount').textContent, mark: marks.map(function (m) { return m.textContent; }).join(''),
    seen: !!box && box.top >= view.top && box.bottom <= view.bottom, kind: row && row.dataset.recordKind, text: row && row.textContent.trim().slice(0, 60), top: top,
    typing: document.activeElement && document.activeElement.id, toast: (document.getElementById('toast') || {}).textContent });
})()"#;

/// The landing once the open session is `id` and the current match is in sight.
fn landed(tab: &Tab, id: &str, what: &str) -> serde_json::Value {
    until(
        tab,
        &format!("(function(){{ var l = JSON.parse({LANDED}); return l.session === '{id}' && !l.open && !!l.mark && l.seen; }})()"),
        what,
        Duration::from_secs(20),
        LANDED,
    );
    read(tab, LANDED)
}

fn click_row(tab: &Tab, name: &str) {
    let clicked = eval(
        tab,
        &format!("(function(){{ var row = [].find.call(document.querySelectorAll('.result-said'), function (r) {{ return r.querySelector('b').textContent === '{name}'; }}); if (!row) return false; row.click(); return true; }})()"),
    );
    assert_eq!(clicked.as_bool(), Some(true), "a row called {name}");
}

fn opened(m: &Monitor, tab: &Tab, id: &str) {
    m.open(tab, &format!("?ui=app&session={id}"));
    until(
        tab,
        "!!document.querySelector('.virtual-window .turn') && !!document.querySelector('.tree-row')",
        "the session and the list are drawn",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
}

/// The three made-up sessions most cases use: a reply of a long one 40 minutes ago whose words run across
/// bold, a prompt three days ago that is written as markup, and another project's from 6 days ago.
fn three(stores: &Stores) {
    let mut long = filler(12, 60 * MIN);
    long.push(user_at(
        "What does the import do?",
        &rfc3339_secs_ago(41 * MIN),
    ));
    long.push(assistant_at(
        "It reads the **tide** table once a night, and an old one is marked stale.",
        &rfc3339_secs_ago(40 * MIN),
    ));
    long.extend(filler(14, 2 * MIN));
    session(stores, &sid(1), "Harbour import", &long);
    let idle = session(
        stores,
        &sid(2),
        "Winter schedule",
        &[
            user_at(
                "Put the <img src=x onerror=document.title='broken'> tide table under the last sailing.",
                &rfc3339_secs_ago(3 * DAY + HOUR),
            ),
            assistant_at("Done.", &rfc3339_secs_ago(3 * DAY)),
        ],
    );
    let ago = std::time::SystemTime::now() - Duration::from_secs(3 * DAY);
    let file = std::fs::File::options().write(true).open(idle).unwrap();
    file.set_modified(ago).unwrap();
    let ts = rfc3339_secs_ago(6 * DAY);
    let other = [
        user_at("Can the depth lines follow the tide table?", &ts),
        assistant_at("They can.", &ts),
    ];
    session(
        stores,
        &sid(3),
        "Depth lines",
        &other.map(|line| line.replace("\"cwd\":\"/r\"", "\"cwd\":\"/elsewhere\"")),
    );
}

/// Names first, then what was said, the newest line first; a click opens the session on that line.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_quoted_line_is_listed_and_a_click_lands_on_it() {
    let _serial = serial();
    let dir = base("conversations-land");
    let stores = Stores::new(&dir);
    three(&stores);
    session(&stores, &sid(4), "Tide table layout", &filler(2, 3 * MIN));
    let m = Monitor::spawn(Kind::V1, 3401, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    opened(&m, &tab, &sid(4));

    // Empty, the box says that it searches conversations too, and how far back (#s1476), over the names.
    for (typed, some) in [("", true), ("q", false)] {
        type_in(&tab, typed);
        until(
            &tab,
            &format!("JSON.parse({BOX}).notes.length === 1"),
            "the line that says what else is searched",
            Duration::from_secs(15),
            BOX,
        );
        let shown = read(&tab, BOX);
        assert_eq!(
            shown["notes"],
            serde_json::json!([
                "Type two characters or more to also search the conversations of the last 14 days."
            ])
        );
        assert_eq!(!names(&shown, "").is_empty(), some, "{typed:?}: {shown}");
    }
    assert_eq!(
        read(&tab, BOX)["none"],
        "No agent, project or session name matches.",
        "one character that no name holds is still said to match none"
    );

    type_in(&tab, "Tide Table");
    let shown = listed(&tab, 3);
    assert_eq!(shown["notes"], serde_json::json!([]));
    assert_eq!(shown["hint"], "Search names and conversations…");
    assert_eq!(
        shown["heads"],
        serde_json::json!([
            ["Names", ""],
            ["In conversations", "3 sessions, last 14 days"]
        ])
    );
    assert_eq!(names(&shown, "session"), ["Tide table layout"]);
    assert_eq!(
        names(&shown, "said"),
        ["Harbour import", "Winter schedule", "Depth lines"],
        "the line said last first"
    );
    let rows = shown["rows"].as_array().unwrap();
    assert_eq!(
        rows[0]["active"], true,
        "Return still goes to the first name"
    );
    assert_eq!(rows[1]["meta"], "Claude Code · r");
    assert_eq!(rows[1]["why"], "40 min");
    assert_eq!(rows[1]["mark"], "tide table");
    assert_eq!(
        rows[1]["line"],
        "Agent: It reads the tide table once a night, and an old one is marked stale."
    );
    // A transcript's own text is text: the markup in the prompt is drawn as it was typed.
    assert_eq!(rows[2]["tags"], 1, "the mark alone: {}", rows[2]);
    assert!(
        rows[2]["line"]
            .as_str()
            .unwrap()
            .starts_with("You: Put the <img src=x onerror="),
        "{}",
        rows[2]
    );
    assert_eq!(rows[2]["why"], "3 d");
    assert_eq!(rows[3]["why"], "6 d");

    click_row(&tab, "Harbour import");
    let at = landed(&tab, &sid(1), "the line quoted is in sight");
    assert_eq!(at["field"], "Tide Table", "the same words, as typed");
    assert_eq!(at["count"], "1 hit");
    assert_eq!(at["mark"], "tide table", "across the bold");
    assert_eq!(at["kind"], "assistant");
    assert_ne!(
        at["typing"], "transcriptSearchInput",
        "the field takes no focus"
    );
    let title = eval(&tab, "document.title");
    assert!(!title.as_str().unwrap().contains("broken"), "{title}");

    // The row of a session the sidebar's filter hides is dimmed and says why; opening it brings it back to
    // the list, and lands too. The filter is seeded from a page that runs none of the app (#s660).
    const FILTER: [(&str, &str); 1] = [("am-prod-session-filter", r#"["recent","blocked"]"#)];
    harness::seed_storage(&tab, harness::origin_of(&m.url("")), &FILTER);
    tab.navigate_to(&m.url(&format!("?ui=app&session={}", sid(1))))
        .unwrap();
    tab.wait_until_navigated().unwrap();
    until(
        &tab,
        "!!document.querySelector('.virtual-window .turn') && !!document.querySelector('.tree-row')",
        "the session and the list are drawn",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
    type_in(&tab, "tide table");
    let shown = listed(&tab, 3);
    let rows = shown["rows"].as_array().unwrap();
    assert_eq!(rows[1]["dim"], false, "{}", rows[1]);
    assert_eq!(rows[2]["dim"], true, "{}", rows[2]);
    assert_eq!(rows[2]["why"], "idle · 3 d");
    click_row(&tab, "Winter schedule");
    let at = landed(&tab, &sid(2), "the prompt quoted is in sight");
    assert_eq!(at["kind"], "user");
    assert_eq!(
        eval(&tab, &format!("!!document.querySelector('.tree-row[data-session-id=\"{}\"], .tree-row[data-id=\"{}\"]') || !!document.querySelector('.tree-row.selected, .tree-row[aria-current]')", sid(2), sid(2))).as_bool(),
        Some(true),
        "the list shows the session opened"
    );
}

/// The words are quoted from the newest message that holds them, and that is where the row lands: the
/// reply of its turn, not an earlier one, a prompt or a tool's; also in the session already open.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_row_lands_on_the_newest_message_of_its_kind_in_the_session_open_already() {
    let _serial = serial();
    let dir = base("conversations-newest");
    let stores = Stores::new(&dir);
    let mut lines = filler(6, 50 * MIN);
    lines.push(user_at("Where is the beacon?", &rfc3339_secs_ago(41 * MIN)));
    lines.push(assistant_at(
        "The beacon is at the pier.",
        &rfc3339_secs_ago(40 * MIN),
    ));
    lines.extend(filler(6, 20 * MIN));
    lines.push(user_at("Move the beacon.", &rfc3339_secs_ago(12 * MIN)));
    lines.push(assistant_at(
        "First, the beacon's lamp.",
        &rfc3339_secs_ago(11 * MIN),
    ));
    lines.push(assistant_at(
        "Moved: the beacon is on the rock.",
        &rfc3339_secs_ago(10 * MIN),
    ));
    lines.extend(filler(6, MIN));
    session(&stores, &sid(10), "Lights", &lines);
    let m = Monitor::spawn(Kind::V1, 3402, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    opened(&m, &tab, &sid(10));

    // No name holds the word, so Return goes to the first conversation, once it is there.
    type_in(&tab, "beacon");
    press(&tab, "Enter");
    let shown = listed(&tab, 1);
    assert_eq!(
        shown["open"], true,
        "Return opened nothing the reader had not seen"
    );
    assert_eq!(
        shown["heads"],
        serde_json::json!([["In conversations", "1 session, last 14 days"]])
    );
    assert_eq!(
        shown["rows"][0]["line"],
        "Agent: Moved: the beacon is on the rock."
    );
    press(&tab, "Enter");
    let at = landed(&tab, &sid(10), "the newest reply is in sight");
    assert_eq!(at["count"], "5 hits");
    assert!(
        at["text"].as_str().unwrap().contains("Moved: the beacon"),
        "{at}"
    );

    // Words that the session's own box would read as a filter are looked for as they are.
    type_in(&tab, "ua: the wind");
    until(
        &tab,
        &format!("/says this/.test(JSON.parse({BOX}).none)"),
        "nobody said that",
        Duration::from_secs(10),
        BOX,
    );
    assert_eq!(
        read(&tab, BOX)["none"],
        "No name matches, and no session active in the last 14 days says this."
    );
    // Typed on: the old rows stay until the new answer, and Return doesn't open one of them.
    type_in(&tab, "beacon");
    listed(&tab, 1);
    type_in(&tab, "beacon is at");
    press(&tab, "Enter");
    until(
        &tab,
        &format!(
            "JSON.parse({BOX}).rows.some(function (r) {{ return r.mark === 'beacon is at'; }})"
        ),
        "the answer to the longer words",
        Duration::from_secs(10),
        BOX,
    );
    assert_eq!(read(&tab, BOX)["open"], true);
}

/// A common word: six names, the rest behind a row of their own, which a key or a click opens.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn names_are_cut_at_six_while_conversations_stand_under_them() {
    let _serial = serial();
    let dir = base("conversations-names");
    let stores = Stores::new(&dir);
    for n in 0..11 {
        let ago = (n + 1) * MIN;
        let said = if n < 2 {
            "The nest is full."
        } else {
            "Counted."
        };
        session(
            &stores,
            &sid(20 + n as u32),
            &format!("nest {n}"),
            &[
                user_at("Count.", &rfc3339_secs_ago(ago)),
                assistant_at(said, &rfc3339_secs_ago(ago)),
            ],
        );
    }
    let m = Monitor::spawn(Kind::V1, 3403, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    opened(&m, &tab, &sid(20));

    type_in(&tab, "nest");
    let shown = listed(&tab, 2);
    assert_eq!(
        names(&shown, ""),
        [
            "nest 0",
            "nest 1",
            "nest 2",
            "nest 3",
            "nest 4",
            "nest 5",
            "5 more names",
            "nest 0",
            "nest 1"
        ]
    );
    for _ in 0..6 {
        press(&tab, "ArrowDown");
    }
    assert_eq!(read(&tab, BOX)["rows"][6]["active"], true);
    press(&tab, "Enter");
    let shown = read(&tab, BOX);
    assert_eq!(shown["open"], true);
    assert_eq!(names(&shown, "session").len(), 11);
    assert_eq!(names(&shown, "said").len(), 2);
    assert_eq!(shown["rows"][6]["name"], "nest 6");
    assert_eq!(
        shown["rows"][6]["active"], true,
        "the choice is on the first of them"
    );
    // Up past the first row and down again: the head of the names is in sight with their first row.
    for _ in 0..6 {
        press(&tab, "ArrowUp");
    }
    assert_eq!(
        eval(&tab, "document.getElementById('searchResults').scrollTop").as_f64(),
        Some(0.0)
    );
    // With nothing said under them, the names are not cut.
    type_in(&tab, "nest ");
    listed(&tab, 2);
    type_in(&tab, "claude");
    until(
        &tab,
        &format!("(function(){{ var b = JSON.parse({BOX}); return b.heads.length === 2 && b.heads[1][1] === 'last 14 days'; }})()"),
        "nobody said claude",
        Duration::from_secs(10),
        BOX,
    );
    let shown = read(&tab, BOX);
    assert!(names(&shown, "").len() > 11, "{shown}");
    assert_eq!(
        shown["notes"],
        serde_json::json!(["No session active in the last 14 days says this."])
    );
}

/// `agent:` and `project:` narrow both groups, and one alone looks for no words.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_agent_and_a_project_narrow_the_conversations_too() {
    let _serial = serial();
    let dir = base("conversations-narrow");
    let stores = Stores::new(&dir);
    three(&stores);
    let ts = rfc3339_secs_ago(5 * MIN);
    let codex = "5e5510a1-0000-4000-8000-000014370040";
    stores.codex_session(
        codex,
        &format!(
            "{{\"timestamp\":\"{ts}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{codex}\",\"cwd\":\"/cx\",\"originator\":\"codex-tui\",\"cli_version\":\"0.147.0\"}}}}\n\
             {{\"timestamp\":\"{ts}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"payments\"}}]}}}}\n\
             {{\"timestamp\":\"{ts}\",\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"phase\":\"final_answer\",\"content\":[{{\"type\":\"output_text\",\"text\":\"The tide table is paid.\"}}]}}}}\n"
        ),
    );
    let m = Monitor::spawn(Kind::V1, 3404, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    opened(&m, &tab, &sid(1));

    type_in(&tab, "tide table");
    listed(&tab, 4);
    for (query, want) in [
        ("agent:codex tide table", vec!["payments"]),
        ("project:elsewhere tide table", vec!["Depth lines"]),
        (
            "agent:claude project:elsewhere tide table",
            vec!["Depth lines"],
        ),
    ] {
        type_in(&tab, query);
        assert_eq!(names(&listed(&tab, want.len()), "said"), want, "{query}");
    }
    type_in(&tab, "agent:nobody tide table");
    until(
        &tab,
        &format!("/says this/.test(JSON.parse({BOX}).none)"),
        "no agent of that name",
        Duration::from_secs(10),
        BOX,
    );
    type_in(&tab, "project:elsewhere");
    let shown = read(&tab, BOX);
    assert_eq!(
        shown["heads"],
        serde_json::json!([]),
        "a narrowing alone is about names"
    );
    let mut found = names(&shown, "");
    found.sort();
    assert_eq!(found, ["Depth lines", "elsewhere"]);
}

/// Answer `/api/find` in the page as `answer` says, given its URL, before the page's own scripts run.
fn answer_find(tab: &Tab, answer: &str) {
    use headless_chrome::protocol::cdp::Page;
    tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
        source: format!("(function(){{ var real = window.fetch; window.__finds = []; window.fetch = function(input, init){{ var url = String(input && input.url || input); if (/\\/api\\/find/.test(url)) {{ window.__finds.push(url); var made = ({answer})(url, window.__finds.length); if (made) return Promise.resolve(made); }} return real.call(this, input, init); }}; }})();"),
        world_name: None,
        include_command_line_api: None,
        run_immediately: None,
    })
    .expect("the finds are answered");
}

/// An older monitor has no such route: the box is the one it was, and says what it searches.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn over_an_older_monitor_the_box_finds_names_alone() {
    let _serial = serial();
    let dir = base("conversations-older");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3405, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    answer_find(
        &tab,
        "function () { return new Response('not found', { status: 404 }); }",
    );
    m.pair(&tab);
    opened(&m, &tab, &sid(1));

    type_in(&tab, "harbour");
    std::thread::sleep(Duration::from_millis(600));
    let shown = read(&tab, BOX);
    assert_eq!(shown["heads"], serde_json::json!([]));
    assert_eq!(names(&shown, ""), ["Harbour import"]);
    let alone = serde_json::json!(["Only names are searched here, not conversations."]);
    assert_eq!(shown["notes"], alone);
    type_in(&tab, "tide table");
    let none = read(&tab, BOX);
    assert_eq!(
        (&none["notes"], &none["none"]),
        (
            &alone,
            &serde_json::json!("No agent, project or session name matches.")
        )
    );
    type_in(&tab, "");
    assert_eq!(
        read(&tab, BOX)["notes"],
        serde_json::json!([]),
        "empty, it promises nothing it can't do (#s1476)"
    );
    assert_eq!(shown["hint"], "Go to an agent, project or session…");
    type_in(&tab, "tide table");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        read(&tab, BOX)["none"],
        "No agent, project or session name matches."
    );
    assert_eq!(
        eval(&tab, "window.__finds.length").as_i64(),
        Some(1),
        "asked once, as the box opened, and never with the words"
    );
}

/// agent-monitor-app#s482: nobody has answered yet whether conversations are searched. The box says so beside the names
/// it found and where it found none, and lists what was said as soon as an answer comes.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn while_nobody_answers_the_box_does_not_pass_for_a_finder_of_names() {
    let _serial = serial();
    let dir = base("conversations-unanswered");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3429, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    answer_find(
        &tab,
        "function () { return window.__up ? null : new Response('{}', { status: 504 }); }",
    );
    opened(&m, &tab, &sid(1));

    for (typed, note, none) in [
        (
            "harbour",
            "The conversations gave no answer, trying again.",
            "",
        ),
        (
            "tide table",
            "",
            "No name matches. The conversations gave no answer, trying again.",
        ),
    ] {
        type_in(&tab, typed);
        until(
            &tab,
            &format!("(function () {{ var b = JSON.parse({BOX}); return (b.notes[0] || '') === {note:?} && b.none === {none:?}; }})()"),
            typed,
            Duration::from_secs(15),
            BOX,
        );
    }
    eval(&tab, "window.__up = true");
    let shown = listed(&tab, 3);
    assert_eq!(
        (&shown["notes"], &shown["none"]),
        (&serde_json::json!([]), &serde_json::json!(""))
    );
}

/// The first pass over the sessions: the group says how far it has got, shows what it has, and fills in.
/// A press under way is not disturbed by the rows that come.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn while_the_sessions_are_being_read_the_group_says_how_far() {
    let _serial = serial();
    let dir = base("conversations-reading");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3406, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    // The third ask and those after it reach the monitor; the two before are the first pass's.
    answer_find(
        &tab,
        "function (url, n) { if (!/q=/.test(url) || window.__whole) return null; return new Response(JSON.stringify({ t: 'find', days: 14, sessions: [], more: false, read: 1, of: 3 }), { status: 200 }); }",
    );
    m.pair(&tab);
    opened(&m, &tab, &sid(1));
    type_in(&tab, "tide table");
    until(
        &tab,
        &format!("/1 of 3 sessions read/.test(JSON.parse({BOX}).none)"),
        "how far it has got",
        Duration::from_secs(10),
        BOX,
    );
    assert_eq!(
        read(&tab, BOX)["none"],
        "No name matches. 1 of 3 sessions read, nothing so far."
    );
    eval(&tab, "window.__whole = true");
    let shown = listed(&tab, 3);
    assert_eq!(shown["heads"][0][1], "3 sessions, last 14 days");

    // Closed, the box asks nothing more.
    let asks = "window.__finds.length";
    press(&tab, "Escape");
    eval(
        &tab,
        "document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))",
    );
    let before = eval(&tab, asks).as_i64();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(eval(&tab, asks).as_i64(), before);
}

/// A long session opens with its end, its earlier turns still on their way: the row waits for the turn
/// index and for the server's search, reads the turn it needs, and lands on it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_line_among_turns_still_on_their_way_is_landed_on_when_they_come() {
    let _serial = serial();
    let dir = base("conversations-head");
    let stores = Stores::new(&dir);
    let mut lines = filler(30, 100 * MIN);
    lines.push(user_at("What of the lantern?", &rfc3339_secs_ago(95 * MIN)));
    lines.push(assistant_at(
        "The lantern is lit at dusk.",
        &rfc3339_secs_ago(94 * MIN),
    ));
    lines.extend(filler(80, 2 * MIN));
    session(&stores, &sid(50), "Night watch", &lines);
    session(&stores, &sid(51), "Day watch", &filler(3, MIN));
    let m = Monitor::spawn(Kind::V1, 3407, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    queue_the_head(&tab, true);
    m.pair(&tab);
    m.open(
        &tab,
        &format!("?ui=app&session={}&tailBudget=9000", sid(51)),
    );
    until(
        &tab,
        "!!document.querySelector('.virtual-window .turn') && !!document.querySelector('.tree-row')",
        "the short session",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
    eval(&tab, "window.__tailFrom = null; window.__holdSearch = true");
    type_in(&tab, "lantern");
    listed(&tab, 1);
    click_row(&tab, "Night watch");
    until(
        &tab,
        "window.__heldIndex.length > 0 && !!document.querySelector('.virtual-window .turn')",
        "the session's end, its index asked for",
        Duration::from_secs(20),
        LANDED,
    );
    let mark = "!!document.querySelector('.virtual-window mark.search-mark.current')";
    assert_eq!(eval(&tab, mark).as_bool(), Some(false));
    eval(&tab, "window.__releaseIndex()");
    until(
        &tab,
        "window.__heldSearch.length > 0",
        "the server is asked for the earlier turns",
        Duration::from_secs(20),
        LANDED,
    );
    assert_eq!(
        eval(&tab, mark).as_bool(),
        Some(false),
        "its answer is awaited"
    );
    eval(&tab, "window.__releaseSearch()");
    // The turn's own records are read next, before the others the page still owes.
    until(
        &tab,
        "/Still loading/.test(document.getElementById('toast').textContent)",
        "the page says it goes there",
        Duration::from_secs(20),
        LANDED,
    );
    eval(
        &tab,
        "setInterval(function () { window.__release(1); }, 30)",
    );
    let at = landed(&tab, &sid(50), "the line, once its turn is here");
    assert_eq!(at["kind"], "assistant");
    assert!(
        at["text"].as_str().unwrap().contains("The lantern is lit"),
        "{at}"
    );
}

/// A reader who scrolls while the page waits for the line is left where they went.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_reader_who_moves_first_is_not_taken_to_the_line() {
    let _serial = serial();
    let dir = base("conversations-moved");
    let stores = Stores::new(&dir);
    let mut lines = filler(30, 100 * MIN);
    lines.push(user_at("What of the lantern?", &rfc3339_secs_ago(95 * MIN)));
    lines.push(assistant_at(
        "The lantern is lit at dusk.",
        &rfc3339_secs_ago(94 * MIN),
    ));
    lines.extend(filler(80, 2 * MIN));
    session(&stores, &sid(60), "Night watch", &lines);
    session(&stores, &sid(61), "Day watch", &filler(3, MIN));
    let m = Monitor::spawn(Kind::V1, 3408, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    queue_the_head(&tab, true);
    m.pair(&tab);
    m.open(
        &tab,
        &format!("?ui=app&session={}&tailBudget=9000", sid(61)),
    );
    until(
        &tab,
        "!!document.querySelector('.virtual-window .turn') && !!document.querySelector('.tree-row')",
        "the short session",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
    eval(&tab, "window.__tailFrom = null");
    type_in(&tab, "lantern");
    listed(&tab, 1);
    click_row(&tab, "Night watch");
    until(
        &tab,
        "window.__heldIndex.length > 0 && !!document.querySelector('.virtual-window .turn')",
        "the session's end",
        Duration::from_secs(20),
        LANDED,
    );
    harness::scroll_by(&tab, harness::Surface::AppShell, -300);
    std::thread::sleep(Duration::from_millis(300));
    let top = "Math.round(document.querySelector('.transcript').scrollHeight - document.querySelector('.transcript').scrollTop)";
    eval(
        &tab,
        "window.__releaseIndex(); setInterval(function () { window.__release(1); }, 30)",
    );
    until(
        &tab,
        "/^2 hits/.test(document.getElementById('transcriptSearchCount').textContent)",
        "the search has its answer",
        Duration::from_secs(20),
        LANDED,
    );
    std::thread::sleep(Duration::from_millis(1500));
    let at = read(&tab, LANDED);
    assert_eq!(at["mark"], "", "the line was not gone to: {at}");
    let from_end = eval(&tab, top).as_f64().unwrap();
    assert!(
        from_end < 3000.0,
        "the reader stays near the end, {from_end}px from it"
    );
}

/// On a phone: two lines of a quoted line at most, nothing wider than the box, and a tap that lands on the
/// line without the keyboard.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn on_a_phone_a_tap_lands_on_the_line_without_the_keyboard() {
    let _serial = serial();
    let dir = base("conversations-phone");
    let stores = Stores::new(&dir);
    three(&stores);
    session(
        &stores,
        &sid(70),
        "A session with a name much too long for the width of a telephone held upright",
        &[
            command_at("note", "the tide table and the long list of every ferry that waits for it at the outer pier before the bridge opens, morning and evening", "", &rfc3339_secs_ago(5 * MIN)),
            assistant_at("Noted.", &rfc3339_secs_ago(4 * MIN)),
        ],
    );
    let m = Monitor::spawn(Kind::V1, 3409, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    phone(&tab, 390, 844);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={}", sid(2)));
    until(
        &tab,
        "document.getElementById('app').classList.contains('mobile-detail') && !!document.querySelector('.virtual-window .turn')",
        "the session on a phone",
        Duration::from_secs(30),
        "document.getElementById('app').className",
    );
    type_in(&tab, "tide table");
    let shown = listed(&tab, 4);
    assert!(
        shown["rows"][0]["line"]
            .as_str()
            .unwrap()
            .starts_with("You: /note the tide table"),
        "a command as it was typed: {shown}"
    );
    let sizes = read(
        &tab,
        "(function(){ var list = document.getElementById('searchResults'), box = list.getBoundingClientRect(); return JSON.stringify({ wide: list.scrollWidth - list.clientWidth, rows: [].map.call(list.querySelectorAll('.result-said'), function (r) { var line = r.querySelector('.result-line').getBoundingClientRect(), why = r.querySelector('.result-why').getBoundingClientRect(), name = r.querySelector('.result-top').getBoundingClientRect(); return { h: r.getBoundingClientRect().height, line: line.height, right: why.right - box.right, clash: name.right > why.left }; }) }); })()",
    );
    assert_eq!(sizes["wide"], 0, "nothing scrolls sideways: {sizes}");
    for row in sizes["rows"].as_array().unwrap() {
        assert!(
            row["h"].as_f64().unwrap() >= 44.0,
            "a finger's height: {row}"
        );
        assert!(
            row["line"].as_f64().unwrap() <= 36.0,
            "two lines at most: {row}"
        );
        assert!(
            row["right"].as_f64().unwrap() <= 0.0 && row["clash"] == false,
            "{row}"
        );
    }
    eval(
        &tab,
        "[].find.call(document.querySelectorAll('.result-said'), function (r) { return /Harbour/.test(r.textContent); }).scrollIntoView({ block: 'center' })",
    );
    let spot = read(&tab, "(function(){ var r = [].find.call(document.querySelectorAll('.result-said'), function (r) { return /Harbour/.test(r.textContent); }).getBoundingClientRect(); return JSON.stringify([r.left + r.width / 3, r.top + r.height / 2]); })()");
    harness::finger_tap(&tab, spot[0].as_f64().unwrap(), spot[1].as_f64().unwrap());
    let at = landed(&tab, &sid(1), "the line on a phone");
    assert_eq!(at["mark"], "tide table");
    assert_eq!(at["kind"], "assistant");
    assert_ne!(at["typing"], "transcriptSearchInput");
    assert_ne!(at["typing"], "searchInput");
}

/// Beside the field, where one row is all there is, that row is a quoted line, whatever stands over it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn beside_a_keyboard_the_one_row_in_sight_is_a_row() {
    let _serial = serial();
    let dir = base("conversations-beside");
    let stores = Stores::new(&dir);
    session(&stores, &sid(98), "Night watch", &filler(3, MIN));
    let m = Monitor::spawn(Kind::V1, 3416, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    // As the merged source answers over two machines, one of them older.
    let answer = format!(
        "function () {{ return new Response(JSON.stringify({{ t: 'find', days: 14, more: false, read: 1, of: 1, sessions: window.__none ? [] : [{{ id: '{}', ts: 1, who: 'user', text: 'the lantern', at: 4, len: 7, hits: 1 }}], machines: [{{ label: 'studio', state: 'searched' }}].concat((window.__none ? ['attic', 'barn', 'boathouse', 'cellar'] : ['attic']).map(function (label) {{ return {{ label: label, state: 'old' }}; }})) }}), {{ status: 200 }}); }}",
        sid(98)
    );
    answer_find(&tab, &answer);
    phone(&tab, 844, 390);
    m.pair(&tab);
    opened(&m, &tab, &sid(98));
    type_in(&tab, "lantern");
    listed(&tab, 1);
    eval(&tab, "(function(){ document.getElementById('searchInput').focus(); [['height', 48], ['offsetTop', 0], ['pageTop', 0]].forEach(function (p) { Object.defineProperty(visualViewport, p[0], { configurable: true, get: function () { return p[1]; } }); }); visualViewport.dispatchEvent(new Event('resize')); return true; })()");
    let at = read(&tab, "(function(){ var r = document.querySelector('.result-said').getBoundingClientRect(); return JSON.stringify({ size: document.getElementById('searchLayer').dataset.keyboard, top: r.top, bottom: r.bottom }); })()");
    assert_eq!(at["size"], "beside");
    assert!(
        at["top"].as_f64().unwrap() >= 0.0 && at["bottom"].as_f64().unwrap() <= 48.5,
        "the quoted line is whole over the keyboard: {at}"
    );
    // Nothing found, over machines four of which were not searched: more lines than the room in any font,
    // from the first.
    eval(&tab, "window.__none = true");
    type_in(&tab, "quagmire");
    until(
        &tab,
        "/Not searched: attic/.test((document.querySelector('#searchResults .no-results') || {}).textContent)",
        "the words for no match name the machine",
        Duration::from_secs(10),
        BOX,
    );
    let at = read(&tab, "(function(){ var none = document.querySelector('.no-results'), text = document.createRange(); text.selectNodeContents(none); var r = text.getBoundingClientRect(), list = document.getElementById('searchResults').getBoundingClientRect(); return JSON.stringify({ size: document.getElementById('searchLayer').dataset.keyboard, top: r.top, tall: r.height, list: [list.top, list.bottom] }); })()");
    assert_eq!(at["size"], "beside");
    assert!(
        at["tall"].as_f64().unwrap() > 48.0
            && at["top"].as_f64().unwrap() >= at["list"][0].as_f64().unwrap() - 0.5,
        "its first line is in sight: {at}"
    );
}

/// A long session with an anchor in one early turn and a lantern in another.
fn night(stores: &Stores, n: u32) {
    let mut lines = filler(20, 120 * MIN);
    lines.push(user_at(
        "Where is the anchor?",
        &rfc3339_secs_ago(115 * MIN),
    ));
    lines.push(assistant_at(
        "The anchor is stowed.",
        &rfc3339_secs_ago(114 * MIN),
    ));
    lines.extend(filler(10, 100 * MIN));
    lines.push(user_at("What of the lantern?", &rfc3339_secs_ago(95 * MIN)));
    lines.push(assistant_at(
        "The lantern is lit at dusk.",
        &rfc3339_secs_ago(94 * MIN),
    ));
    lines.extend(filler(80, 2 * MIN));
    session(stores, &sid(n), "Night watch", &lines);
    session(stores, &sid(n + 1), "Day watch", &filler(3, MIN));
}

fn drawn(tab: &Tab) {
    until(
        tab,
        "!!document.querySelector('.virtual-window .turn') && !!document.querySelector('.tree-row')",
        "the session and the list are drawn",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
}

/// From the short session, choose the long one's row for `words`, up to its end drawn and its index asked for.
fn choose_night(m: &Monitor, tab: &Tab, n: u32, words: &str) {
    m.pair(tab);
    m.open(
        tab,
        &format!("?ui=app&session={}&tailBudget=9000", sid(n + 1)),
    );
    drawn(tab);
    eval(tab, "window.__tailFrom = null");
    type_in(tab, words);
    listed(tab, 1);
    click_row(tab, "Night watch");
    until(
        tab,
        "window.__heldIndex.length > 0 && !!document.querySelector('.virtual-window .turn')",
        "the session's end, its index asked for",
        Duration::from_secs(20),
        LANDED,
    );
}

/// A row of another session, and at once a row of the one that is still drawn.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn two_rows_chosen_quickly_the_second_of_the_session_still_drawn() {
    let _serial = serial();
    let dir = base("conversations-twice");
    let stores = Stores::new(&dir);
    let mut lines = filler(8, 60 * MIN);
    lines.push(user_at("What of the lantern?", &rfc3339_secs_ago(50 * MIN)));
    lines.push(assistant_at(
        "The lantern is lit at dusk.",
        &rfc3339_secs_ago(49 * MIN),
    ));
    lines.extend(filler(14, 2 * MIN));
    session(&stores, &sid(80), "Night watch", &lines);
    let mut other = filler(8, 60 * MIN);
    other.push(user_at("Buy a lantern.", &rfc3339_secs_ago(50 * MIN)));
    other.extend(filler(14, 3 * MIN));
    session(&stores, &sid(81), "Day watch", &other);
    let m = Monitor::spawn(Kind::V1, 3412, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    hold_pulls(&tab);
    m.pair(&tab);
    opened(&m, &tab, &sid(80));
    eval(&tab, "window.__holdPull = true");
    type_in(&tab, "lantern");
    listed(&tab, 2);
    click_row(&tab, "Day watch");
    type_in(&tab, "lantern");
    listed(&tab, 2);
    click_row(&tab, "Night watch");
    std::thread::sleep(Duration::from_millis(300));
    eval(&tab, "window.__holdPull = false; window.__releasePulls()");
    let at = landed(&tab, &sid(80), "the line of the row chosen last");
    assert!(
        at["text"].as_str().unwrap().contains("The lantern is lit"),
        "{at}"
    );
}

/// The reader types something else in the session's own search while the page waits for the line.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn typing_in_the_sessions_search_ends_the_wait() {
    let _serial = serial();
    let dir = base("conversations-typing");
    let stores = Stores::new(&dir);
    night(&stores, 82);
    let m = Monitor::spawn(Kind::V1, 3413, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    queue_the_head(&tab, true);
    choose_night(&m, &tab, 82, "lantern");
    eval(&tab, "window.__holdSearch = true; window.__releaseIndex()");
    until(
        &tab,
        "window.__heldSearch.length > 0",
        "the server is asked",
        Duration::from_secs(20),
        LANDED,
    );
    eval(&tab, "(function(){ var e = document.getElementById('transcriptSearchInput'); e.focus(); e.value = 'ferry'; e.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    std::thread::sleep(Duration::from_millis(200));
    let from_end = "Math.round(document.querySelector('.transcript').scrollHeight - document.querySelector('.transcript').scrollTop - document.querySelector('.transcript').clientHeight)";
    let before = eval(&tab, from_end).as_f64().unwrap();
    eval(
        &tab,
        "window.__releaseSearch(); setInterval(function () { window.__release(1); }, 30)",
    );
    std::thread::sleep(Duration::from_millis(5000));
    let at = read(&tab, LANDED);
    let after = eval(&tab, from_end).as_f64().unwrap();
    assert!(
        (after - before).abs() < 200.0,
        "a reader typing other words was moved: {before} to {after} from the end, {at}"
    );
}

/// A second line of the same session chosen while the first one's turn is still on its way.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_second_line_of_the_same_session_is_the_one_landed_on() {
    let _serial = serial();
    let dir = base("conversations-second");
    let stores = Stores::new(&dir);
    night(&stores, 84);
    let m = Monitor::spawn(Kind::V1, 3414, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    queue_the_head(&tab, true);
    choose_night(&m, &tab, 84, "lantern");
    eval(&tab, "window.__releaseIndex()");
    until(
        &tab,
        "/Still loading/.test(document.getElementById('toast').textContent)",
        "the page says it goes there",
        Duration::from_secs(20),
        LANDED,
    );
    type_in(&tab, "anchor");
    listed(&tab, 1);
    click_row(&tab, "Night watch");
    std::thread::sleep(Duration::from_millis(500));
    eval(
        &tab,
        "setInterval(function () { window.__release(1); }, 30)",
    );
    std::thread::sleep(Duration::from_millis(6000));
    let at = read(&tab, LANDED);
    assert!(
        at["seen"] == true
            && at["text"]
                .as_str()
                .unwrap_or("")
                .contains("The anchor is stowed"),
        "the line chosen last: {at}"
    );
}

/// An older monitor with many sessions: the arrows change what is listed no more than they did.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn over_an_older_monitor_the_arrows_add_no_rows() {
    let _serial = serial();
    let dir = base("conversations-arrows");
    let stores = Stores::new(&dir);
    for n in 0..100 {
        session(
            &stores,
            &sid(200 + n),
            &format!("nest {n}"),
            &filler(1, u64::from(n + 1) * MIN),
        );
    }
    let m = Monitor::spawn(Kind::V1, 3415, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    answer_find(
        &tab,
        "function () { return new Response('not found', { status: 404 }); }",
    );
    m.pair(&tab);
    opened(&m, &tab, &sid(200));
    type_in(&tab, "nest");
    std::thread::sleep(Duration::from_millis(500));
    let rows = "document.querySelectorAll('#searchResults .search-result').length";
    let before = eval(&tab, rows).as_i64();
    for _ in 0..7 {
        press(&tab, "ArrowDown");
    }
    let after = eval(&tab, rows).as_i64();
    assert_eq!(before, after, "rows before and after seven arrows");
}

/// While an input method composes, nothing is asked, and the group says it waits: the rows it keeps are of
/// the words before (#s1449). The composition is Chrome's own, committed once and dropped once.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn while_words_are_composed_the_group_waits_for_them() {
    use headless_chrome::protocol::cdp::Input;
    let _serial = serial();
    let dir = base("conversations-composing");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3417, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    answer_find(&tab, "function () { return null; }");
    m.pair(&tab);
    opened(&m, &tab, &sid(1));
    type_in(&tab, "tide table");
    listed(&tab, 3);
    let compose = |text: &str| {
        let caret = text.encode_utf16().count() as u32;
        tab.call_method(Input::ImeSetComposition {
            text: text.into(),
            selection_start: caret,
            selection_end: caret,
            replacement_start: None,
            replacement_end: None,
        })
        .expect("words composed");
    };
    let head = |note: &str| {
        until(
            &tab,
            &format!("(function(){{ var b = JSON.parse({BOX}); return b.heads.length > 0 && b.heads[b.heads.length - 1][1] === '{note}'; }})()"),
            note,
            Duration::from_secs(10),
            BOX,
        );
    };
    let asks = "window.__finds.length";
    let before = eval(&tab, asks).as_i64();
    compose(" once");
    head("Waiting for your words…");
    // A Return nobody chose a row for opens none of those kept.
    press(&tab, "Enter");
    // Longer than the pause after a key: nothing was asked, and nothing was going to be.
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(eval(&tab, asks).as_i64(), before, "no ask while composing");
    let shown = read(&tab, BOX);
    assert_eq!(shown["open"], true, "{shown}");
    assert_eq!(names(&shown, "said").len(), 3, "the rows are kept: {shown}");
    // Committed: the words are asked for.
    tab.call_method(Input::InsertText {
        text: " once".into(),
    })
    .expect("words committed");
    head("1 session, last 14 days");
    // Composed and dropped: the words are those asked before, and the group no longer waits.
    compose(" x");
    head("Waiting for your words…");
    compose("");
    head("1 session, last 14 days");
    assert_eq!(
        eval(&tab, "document.getElementById('searchInput').value").as_str(),
        Some("tide table once")
    );
}

/// A session that says the words and has no row in the list is not passed off as never said (#s1450).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_session_the_list_does_not_hold_is_not_passed_off_as_never_said() {
    let _serial = serial();
    let dir = base("conversations-unlisted");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3418, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    let line = |id: &str| {
        format!(
            "{{ id: '{id}', ts: 1, who: 'user', text: 'the quagmire', at: 4, len: 8, hits: 1 }}"
        )
    };
    answer_find(
        &tab,
        &format!(
            "function (url) {{ if (!/q=/.test(url)) return null; return new Response(JSON.stringify({{ t: 'find', days: 14, more: false, read: 3, of: 3, sessions: window.__one ? [{}, {}] : [{}] }}), {{ status: 200 }}); }}",
            line(&sid(1)),
            line(&sid(999)),
            line(&sid(999))
        ),
    );
    m.pair(&tab);
    opened(&m, &tab, &sid(1));
    type_in(&tab, "quagmire");
    until(
        &tab,
        &format!("/not in the list|isn't in the list|says this/.test(JSON.parse({BOX}).none)"),
        "the line for what was found",
        Duration::from_secs(10),
        BOX,
    );
    assert_eq!(
        read(&tab, BOX)["none"],
        "No name matches. 1 session that says this isn't in the list."
    );
    // Beside a row of one the list does hold, the head counts the other.
    eval(&tab, "window.__one = true");
    type_in(&tab, "quagmire ");
    type_in(&tab, "the quagmire");
    let shown = listed(&tab, 1);
    assert_eq!(
        shown["heads"][0][1],
        "1 session, last 14 days, 1 not in the list"
    );
}

/// `agent:` typed before the list has come names no id yet, and is asked again when the list does (#s1450).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_agent_typed_before_the_list_has_come_is_asked_again_by_its_id() {
    use headless_chrome::protocol::cdp::Page;
    let _serial = serial();
    let dir = base("conversations-early-agent");
    let stores = Stores::new(&dir);
    three(&stores);
    let m = Monitor::spawn(Kind::V1, 3419, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    answer_find(&tab, "function () { return null; }");
    tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
        source: "(function(){ var real = window.fetch, held = [], holding = true; window.__releaseList = function () { holding = false; while (held.length) held.shift()(); }; window.__listHeld = function () { return held.length; }; window.fetch = function (input, init) { var self = this; if (holding && /\\/api\\/sessions/.test(String(input && input.url || input))) return new Promise(function (res) { held.push(function () { res(real.call(self, input, init)); }); }); return real.call(self, input, init); }; })();".into(),
        world_name: None,
        include_command_line_api: None,
        run_immediately: None,
    })
    .expect("the list is held");
    m.pair(&tab);
    m.open(&tab, "?ui=app");
    until(
        &tab,
        "window.__listHeld && window.__listHeld() > 0 && !!document.getElementById('searchBtn').onclick",
        "the app, its list on the way",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 300)",
    );
    // "code" is in the agent's name, and is no agent's id.
    type_in(&tab, "agent:code tide table");
    until(
        &tab,
        "window.__finds.some(function (u) { return /agent=code/.test(u); })",
        "asked as typed",
        Duration::from_secs(10),
        "JSON.stringify(window.__finds)",
    );
    eval(&tab, "window.__releaseList()");
    let shown = listed(&tab, 3);
    assert_eq!(names(&shown, "said").len(), 3, "{shown}");
}

/// The session's own search gives up, so its earlier turns are not searched: the row still goes to the
/// turn its line was written in, not to a later match among the turns that are here (#s1450).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_line_is_landed_on_by_its_turn_when_the_sessions_search_gives_up() {
    use headless_chrome::protocol::cdp::Page;
    let _serial = serial();
    let dir = base("conversations-gave-up");
    let stores = Stores::new(&dir);
    let mut lines = filler(30, 100 * MIN);
    lines.push(user_at("What of the lantern?", &rfc3339_secs_ago(95 * MIN)));
    lines.push(assistant_at(
        "The lantern is lit at dusk.",
        &rfc3339_secs_ago(94 * MIN),
    ));
    lines.extend(filler(80, 2 * MIN));
    // Among the last turns, a command that names the word: a match of the session's search, and nothing
    // anybody said.
    let ts = rfc3339_secs_ago(MIN);
    lines.push(user_at("Tidy up.", &ts));
    lines.push(format!(
        "{}\n{}\n",
        serde_json::json!({"type": "assistant", "timestamp": ts, "message": {"role": "assistant",
            "content": [{"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "ls lantern"}}]}}),
        serde_json::json!({"type": "user", "timestamp": ts, "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": "b1", "content": "none"}]}}),
    ));
    lines.push(assistant_at("Done.", &ts));
    session(&stores, &sid(90), "Night watch", &lines);
    session(&stores, &sid(91), "Day watch", &filler(3, MIN));
    let m = Monitor::spawn(Kind::V1, 3420, &dir, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    queue_the_head(&tab, false);
    tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
        source: "(function(){ var real = window.fetch; window.__gaveUp = 0; window.fetch = function (input, init) { if (/\\/search\\?/.test(String(input && input.url || input))) { window.__gaveUp++; return Promise.resolve(new Response('no', { status: 500 })); } return real.call(this, input, init); }; })();".into(),
        world_name: None,
        include_command_line_api: None,
        run_immediately: None,
    })
    .expect("the session's search fails");
    m.pair(&tab);
    m.open(
        &tab,
        &format!("?ui=app&session={}&tailBudget=9000", sid(91)),
    );
    drawn(&tab);
    eval(&tab, "window.__tailFrom = null");
    type_in(&tab, "lantern");
    listed(&tab, 1);
    click_row(&tab, "Night watch");
    // The page asks five times, three seconds apart. The earlier turns are read only after that, so the
    // turn is not in hand when the page chooses where to go.
    until(
        &tab,
        "window.__gaveUp >= 5",
        "the session's search gives up",
        Duration::from_secs(40),
        LANDED,
    );
    eval(
        &tab,
        "setInterval(function () { window.__release(1); }, 30)",
    );
    let there = r#"(function(){
      var view = document.querySelector('.transcript').getBoundingClientRect();
      return [].some.call(document.querySelectorAll('.virtual-window [data-record-kind="user"]'), function (e) {
        var r = e.getBoundingClientRect(); return /What of the lantern/.test(e.textContent) && r.height > 0 && r.top >= view.top - 1 && r.bottom <= view.bottom; });
    })()"#;
    until(
        &tab,
        there,
        "the turn the line was written in",
        Duration::from_secs(20),
        LANDED,
    );
}
