//! mdrev's embedded viewer in the app shell's preview pane (#270), in a real Chrome against the
//! REAL released guest — `design/mdrev-in-the-preview-pane.md`. A stand-in bundle would prove
//! nothing about the thing the owner asked for. The guest is the release the monitors PIN (#274,
//! `vendor/mdrev`), built into the binary under test, so these cases need nothing installed and
//! run wherever the suite does, CI included. History, notes and `conform` run the pinned CLI under
//! node (20 or later), which `harness::mdrev_cli` demands by name.
//!
//! Ports 2821–2829. The classic page has no preview pane, so there is no second surface here: the
//! owner named the right-most pane, which only the app shell has. 2826–2829 are #271: the pane's
//! document in a tab of its own (`/markdown`). 3070–3071 are #s13:
//! every text file through mdrev, as source code when it is not Markdown. 3096 is #s352: a page
//! older than its monitor. 3832 is #s832: the viewer's poll of an unchanged document is a 304;
//! 3876 is #s876, the same with the history check answering after the first poll. 4159 is #s1393: a
//! picture the pane can't show. 4601 is #s1458: a store swapped for another. 4602 and 4603 are
//! #s1460: auto-push, turned on in the document's own tab, and never the pane's. 4604 is #s1492: the
//! same in the phone's review sheet, while it is open.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

mod harness;
use harness::{
    at, base, chrome_tab, eval, mdrev_cli, mdrev_pin, read_tool_at, serial, tool_result_at, until,
    user_at, Kind, Monitor, Stores,
};

const SID: &str = "5e5510a1-0000-4000-8000-000000000270";
const NOTES: &str = "# Field notes\n\nA paragraph with **bold** text.\n\n- one\n- two\n";

/// A checkout with `docs/guide.md` committed twice — the second time linking `docs/other.md` — and
/// a session — its cwd that checkout, so containment explains the file — which READ the guide (a
/// stamped path in a tool head) and carries `NOTES.md` as an attachment WITH its text: the
/// transcript's own Markdown.
fn fixture(name: &str) -> (PathBuf, Stores, PathBuf) {
    let base = base(name);
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join("docs")).unwrap();
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(repo.join("docs/guide.md"), "# Old guide\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    std::fs::write(
        repo.join("docs/guide.md"),
        "# The guide\n\nSome **bold** prose, and [the other guide](other.md).\n",
    )
    .unwrap();
    std::fs::write(repo.join("docs/other.md"), "# The other guide\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "second"]);

    let guide = repo.join("docs/guide.md").display().to_string();
    let notes_path = repo.join("NOTES.md").display().to_string();
    let notes_json = NOTES.replace('\n', "\\n");
    let attachment = format!(
        "{{\"type\":\"attachment\",\"timestamp\":\"{ts}\",\"attachment\":{{\"type\":\"file\",\"filename\":\"{notes_path}\",\"displayPath\":\"NOTES.md\",\"content\":{{\"type\":\"text\",\"file\":{{\"filePath\":\"{notes_path}\",\"content\":\"{notes_json}\",\"numLines\":6,\"startLine\":1,\"totalLines\":6}}}}}}}}\n",
        ts = at("00:04")
    );
    let jsonl = [
        user_at("read the guide and the notes", &at("00:01")),
        read_tool_at("t1", &guide, &at("00:02")),
        tool_result_at("t1", &at("00:03")),
        attachment,
    ]
    .concat()
    .replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    (base, stores, repo)
}

fn open_shell(m: &Monitor, tab: &headless_chrome::Tab) {
    m.pair(tab);
    m.open(tab, &format!("?ui=app&session={SID}"));
    until(
        tab,
        "!!document.querySelector('[data-attachment-action=\"preview\"]') && !!document.querySelector('[data-reference-path]')",
        "the session's attachment card and its stamped path",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    // An English reader, on every machine: mdrev takes its language from `navigator.languages`
    // when its module first loads — which is the first Markdown mount, still ahead — and this
    // harness's Chrome otherwise inherits the machine's (Chinese here, English on CI).
    eval(
        tab,
        "Object.defineProperty(Navigator.prototype, 'languages', { configurable: true, get: () => ['en-US'] }); 'ok'",
    );
}

/// What the preview pane holds right now, for a failure message.
const PANE: &str = "(function(){ var b = document.getElementById('previewBody'); return b ? b.className + ' | ' + b.innerHTML.slice(0, 400) : 'no pane'; })()";

fn open_notes(tab: &headless_chrome::Tab) {
    eval(
        tab,
        "document.querySelector('[data-attachment-action=\"preview\"]').click(); 'ok'",
    );
}

/// #s627: the guide made long enough that a line sits low on any screen, committed.
fn lengthen_guide(repo: &Path) {
    let berths: String = (1..=40)
        .map(|n| {
            format!(
                "Berth {n} takes the {}:00 ferry to the outer islands.\n\n",
                n % 12 + 6
            )
        })
        .collect();
    std::fs::write(
        repo.join("docs/guide.md"),
        format!("# The guide\n\nSome **bold** prose, and [the other guide](other.md).\n\n{berths}"),
    )
    .unwrap();
    for args in [
        &["add", "docs/guide.md"][..],
        &["commit", "-qm", "the berths"][..],
    ] {
        let ok = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }
}

/// The note's place, field and Save, the sheet's, and what a tap there hits, as JSON (`kb`: the
/// keyboard a case emulates over the window's foot, 0 for none).
const NOTE_GEOMETRY: &str = "(function(){ var H = innerHeight, kb = window.__kb || 0, s = document.querySelector('.review-sheet').getBoundingClientRect(), f = document.querySelector('.review-sheet .ann-draft textarea').getBoundingClientRect(), b = document.querySelector('.review-sheet .ann-draft .ann-composer-row button.primary'), br = b.getBoundingClientRect(), hit = document.elementFromPoint(br.left + br.width / 2, br.top + br.height / 2), sc = document.querySelector('.review-sheet .ann-draft textarea').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; var top = sc ? sc.getBoundingClientRect().top : s.top, fh = document.elementFromPoint(f.left + 8, f.top + 4); return JSON.stringify({ inner: H, kb: kb, sheet: [s.top, document.querySelector('.review-sheet-body').getBoundingClientRect().bottom].map(Math.round), under: !kb || !!(document.elementFromPoint(s.left + s.width / 2, H - kb + 20) || document.body).closest('.review-sheet'), scrollerTop: Math.round(Math.max(top, s.top)), field: [f.top, f.bottom].map(Math.round), fieldHit: !!fh && fh.matches('.review-sheet .ann-draft textarea'), save: [br.top, br.bottom].map(Math.round), saveHit: !!hit && b.contains(hit), focused: !!document.activeElement && document.activeElement.matches('.review-sheet .ann-draft textarea') }); })()";

/// #s627: a line in the lower part of the open review sheet selected, and a note started on it, its
/// field taking the focus.
fn start_a_note_low(tab: &headless_chrome::Tab) {
    start_a_note(
        tab,
        "ps.find(function(p){ var r = p.getBoundingClientRect(); return r.top > H * 0.62 && r.bottom < H * 0.9 && /^Berth/.test(p.textContent); })",
    );
}

/// A note started on the line `pick` chooses: a script over `ps`, the sheet's paragraphs, and `H`, the
/// window's height.
fn start_a_note(tab: &headless_chrome::Tab, pick: &str) {
    start_a_note_in(tab, ".review-sheet", pick);
}

/// The same in the layer `root` names: the review sheet, or the preview pane (`#previewBody`).
fn start_a_note_in(tab: &headless_chrome::Tab, root: &str, pick: &str) {
    let eval = |tab, js: &str| eval(tab, &js.replace(".review-sheet", root));
    let until = |tab, js: &str, what, patience, seen: &str| {
        until(
            tab,
            &js.replace(".review-sheet", root),
            what,
            patience,
            &seen.replace(".review-sheet", root),
        )
    };
    let line = eval(
        tab,
        &format!("(function(){{ var H = innerHeight, ps = [...document.querySelectorAll('.review-sheet .doc p')]; var p = {pick}; if (!p) return 'none: ' + ps.map(function(p){{ return Math.round(p.getBoundingClientRect().top); }}).join(','); var w = document.createTreeWalker(p, NodeFilter.SHOW_TEXT); var n = w.nextNode(); var r = document.createRange(); r.setStart(n, 0); r.setEnd(n, Math.min(n.data.length, 12)); var s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event('selectionchange')); return p.textContent.slice(0, 12); }})()"),
    );
    let line = line.as_str().unwrap_or("").to_string();
    assert!(line.starts_with("Berth"), "a line to note: {line}");
    until(
        tab,
        "!!document.querySelector('.review-sheet .ann-invite')",
        "the invitation to note the selection",
        Duration::from_secs(20),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    eval(
        tab,
        "(function(){ document.querySelector('.review-sheet .ann-invite').click(); return 1; })()",
    );
    until(
        tab,
        "!!(document.activeElement && document.activeElement.matches('.review-sheet .ann-draft textarea'))",
        "the note's field, with the focus",
        Duration::from_secs(20),
        "(document.activeElement || {}).className || (document.activeElement || {}).tagName",
    );
}

/// `visible`, and the note at rest there (#s1395). mdrev answers a word of the visual viewport at once and
/// again in its next frame, and either step may bring the note into view, so a scroll of the case's
/// between the two is undone by the second. With that frame 330ms late on a loaded box, a case that had
/// scrolled to the document's end stood at the note instead, before its pinch and after it alike. Where the
/// page itself is made shorter (the iPad app), mdrev brings the note into view once 100ms have passed since
/// the window's last resize, and two frames more. A case that scrolls once the note is in view waits here
/// first: until 200ms and two frames change neither the reader's place, nor the document's end, nor the
/// scroller's foot.
fn until_the_note_rests(tab: &headless_chrome::Tab, visible: &str, what: &str, geometry: &str) {
    until(tab, visible, what, Duration::from_secs(5), geometry);
    let stands = || {
        eval(tab, "(function(){ var sc = document.querySelector('.ann-draft textarea').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; return sc ? JSON.stringify([Math.round(sc.scrollTop), sc.scrollHeight - sc.clientHeight, Math.round(sc.getBoundingClientRect().bottom)]) : 'no scroller'; })()")
            .to_string()
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut was = stands();
    loop {
        harness::pause(
            "mdrev to answer the window's last resize, which it calls over after 100ms",
            Duration::from_millis(200),
        );
        eval(tab, harness::TWO_FRAMES);
        let now = stands();
        if now == was {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{what}: still moving, from {was} to {now} (the place, the document's end, the scroller's foot)"
        );
        was = now;
    }
    until(tab, visible, what, Duration::from_secs(5), geometry);
}

/// #s627: a note started on a line low in the open review sheet, then an on-screen keyboard over the
/// window's foot (the visual viewport shortened, as iOS's keyboard does and as the phone keyboard
/// cases shadow it): the sheet ends at the keyboard's top (neither under it nor short of it, which a
/// foot measured from the wrong box gives), and the note's field and its Save are in view
/// and are what a tap there hits; where the part left above the keyboard is shorter than the note's
/// card (a phone held sideways), the field alone, as the fit brings in what fits (`save_in_view`
/// false). The keyboard put away, the sheet is where it was again (the window,
/// in the app; a host's pane). Red on
/// 54b26c5f, where the field stayed under the keyboard (the iPad Simulator walk saw it at 1279pt
/// under a keyboard from 1028pt, its Save past the window's foot).
fn a_note_stays_above_the_keyboard(
    tab: &headless_chrome::Tab,
    save_in_view: bool,
    while_typing: Option<(&str, i64, i64)>,
) {
    start_a_note_low(tab);
    let geometry = NOTE_GEOMETRY;
    let read = |tab: &headless_chrome::Tab| -> serde_json::Value {
        serde_json::from_str(eval(tab, NOTE_GEOMETRY).as_str().unwrap_or("{}")).unwrap()
    };
    // The keyboard about to rise: the field and its Save lie under where it will be, or the steps
    // below would pass without the fix. It rises as iOS 26 reports it, with `visualViewport.offsetTop`
    // as large as the page's own offset (the iPhone 17 Pro Simulator read 338 with the sheet drawn at
    // the screen's top), which the fit must not read as the visible part's top.
    let kb = eval(
        tab,
        "window.__kb = Math.round(innerHeight * 0.45); window.__kb",
    )
    .as_i64()
    .unwrap();
    let before = read(tab);
    let inner = before["inner"].as_i64().unwrap();
    let (rest_top, rest_bottom) = (
        before["sheet"][0].as_i64().unwrap(),
        before["sheet"][1].as_i64().unwrap(),
    );
    assert!(
        before["save"][1].as_i64().unwrap_or(0) > inner - kb,
        "the note's Save lies where the keyboard will be: {before}"
    );
    eval(
        tab,
        "(function(){ Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return innerHeight - window.__kb; } }); Object.defineProperty(visualViewport, 'offsetTop', { configurable: true, get: function () { return window.__kb; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    let visible = format!(
        "(function(){{ var g = {geometry}; g = JSON.parse(g); var top = g.scrollerTop, bottom = g.inner - g.kb; return g.focused && g.under && Math.abs(g.sheet[1] - bottom) <= 1 && g.field[0] >= top && g.field[1] <= bottom && g.fieldHit && (!{save_in_view} || (g.save[0] >= top && g.save[1] <= bottom && g.saveHit)); }})()"
    );
    until(
        tab,
        &visible,
        if save_in_view {
            "the sheet ending above the keyboard, the note's field and its Save in view"
        } else {
            "the sheet ending above the keyboard, the note's field in view"
        },
        Duration::from_secs(5),
        geometry,
    );
    // Something moving under the sheet while the reader types (`while_typing`: its script, and how far
    // it moves the sheet's top and its bottom): a host moving its pane, which no viewport event tells,
    // the page scrolling, or a pinch and back. The keyboard's next event (here its height told again)
    // fits the sheet where it is now.
    let mut rest_top = rest_top;
    let mut rest_bottom = rest_bottom;
    if let Some((script, moves, bottom_moves)) = while_typing {
        eval(tab, script);
        until(
            tab,
            &format!("Math.round(document.querySelector('.review-sheet').getBoundingClientRect().top) === {}", rest_top + moves),
            "the sheet moved as the script moved it while the reader types",
            Duration::from_secs(5),
            geometry,
        );
        eval(
            tab,
            "(function(){ visualViewport.dispatchEvent(new Event('resize')); return true; })()",
        );
        until(
            tab,
            &visible,
            "the sheet still ending above the keyboard once something moved under it",
            Duration::from_secs(5),
            geometry,
        );
        rest_top += moves;
        rest_bottom += bottom_moves;
    }
    // The keyboard put away: the field leaves the focus and the visual viewport is the window again.
    eval(
        tab,
        "(function(){ delete visualViewport.height; delete visualViewport.offsetTop; window.__kb = 0; document.activeElement.blur(); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    until(
        tab,
        &format!("(function(){{ var s = document.querySelector('.review-sheet').getBoundingClientRect(), b = document.querySelector('.review-sheet-body').getBoundingClientRect(); return Math.round(s.top) === {rest_top} && Math.round(b.bottom) === {rest_bottom}; }})()"),
        "the sheet where it was again once the keyboard is down",
        Duration::from_secs(5),
        geometry,
    );
}

fn open_guide(tab: &headless_chrome::Tab, repo: &Path) {
    let guide = repo.join("docs/guide.md").display().to_string();
    eval(
        tab,
        &format!("document.querySelector('[data-reference-path={guide:?}]').click(); 'ok'"),
    );
}

fn h1(tab: &headless_chrome::Tab) -> String {
    eval(
        tab,
        "(document.querySelector('#previewBody .mdrev-host h1') || {}).textContent || ''",
    )
    .as_str()
    .unwrap_or("")
    .trim()
    .to_string()
}

/// mdrev's notes control on its toolbar, as `hidden|shown`, or `absent`. The guide: `annotate: false`
/// "hides the notes control and the selection invite" — in the pinned bundle, `hidden: !notesAllowed`
/// on a button whose `aria-label` is `Q("notes")`, the English source string itself for the English
/// reader `open_shell` pins. Its label is all it carries, so a relabelled control reads `absent`,
/// which fails rather than passes.
const NOTES_CONTROL: &str = "(function(){ var b = [...document.querySelectorAll('#previewBody .mdrev-host .topbar button')].find(b => b.getAttribute('aria-label') === 'notes'); return b ? (b.hidden || b.offsetWidth === 0 ? 'hidden' : 'shown') : 'absent'; })()";

/// mdrev's invitation to select text and file a note — only drawn where notes are allowed.
const NOTE_INVITE: &str =
    "document.querySelectorAll('#previewBody .mdrev-host .note-hint-x').length";

/// The owner: "For embedded contents, only show a cleanly rendered viewer (as a reader)". The
/// attachment's text is rendered by mdrev — a real heading, not `# Field notes` in a `<pre>` — held
/// by the monitor for the contract, and with no toolbar at all.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn mdrev_renders_transcript_markdown_as_a_clean_reader() {
    let _serial = serial();
    let (base, stores, _repo) = fixture("mdrev-reader");
    let m = Monitor::spawn(Kind::V1, 2821, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    assert_eq!(
        eval(&tab, "document.body.dataset.mdrev").as_str(),
        Some(mdrev_pin().as_str()),
        "the page names the pinned release, and nothing on this machine chose it"
    );
    open_notes(&tab);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the held notes",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(h1(&tab), "Field notes");
    assert_eq!(
        eval(
            &tab,
            "document.querySelector('#previewBody .mdrev-host strong').textContent"
        )
        .as_str(),
        Some("bold"),
        "Markdown rendered, not shown as source"
    );
    assert_eq!(
        eval(&tab, "document.querySelector('.mdrev-pane').dataset.root").as_str(),
        Some("held")
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#previewBody .mdrev-host .topbar').length"
        )
        .as_i64(),
        Some(0),
        "a reader: no toolbar at all (mdrev's toolbar: 'none')"
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#previewBody pre.artifact-text').length"
        )
        .as_i64(),
        Some(0),
        "and not the old text view"
    );
}

/// The owner: "otherwise, show toolbar to gain the revision and annotation capabilities of mdrev".
/// A file on disk — a stamped path from a tool head — mounts the whole viewer over the file's own
/// checkout, with mdrev's toolbar.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn mdrev_renders_a_local_markdown_file_with_its_toolbar() {
    let _serial = serial();
    drop(mdrev_cli()); // the monitor's history and notes run the pinned CLI under node
    let (base, stores, repo) = fixture("mdrev-local");
    let m = Monitor::spawn(Kind::V1, 2822, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(h1(&tab), "The guide", "the file as it stands");
    until(
        &tab,
        "document.querySelectorAll('#previewBody .mdrev-host .topbar').length > 0",
        "mdrev's toolbar — review and notes are effective, so it is always present",
        Duration::from_secs(20),
        PANE,
    );
    assert_eq!(
        eval(&tab, "document.querySelector('.mdrev-pane').dataset.root").as_str(),
        Some(repo.display().to_string().as_str()),
        "the collection is the file's checkout"
    );
    assert_eq!(
        eval(&tab, NOTES_CONTROL).as_str(),
        Some("shown"),
        "notes are allowed: the monitor runs the pinned CLI under node"
    );
    // #272: the file manager beside mdrev's view too — the pane head's one control for any file.
    assert_eq!(
        eval(
            &tab,
            "(function(){ var b = document.querySelector('#previewHead .preview-reveal'); return !!b && !b.hidden && b.offsetWidth > 0; })()"
        )
        .as_bool(),
        Some(true),
        "the file manager offered beside the Markdown file"
    );
    assert_eq!(
        eval(&tab, NOTE_INVITE).as_i64(),
        Some(1),
        "and mdrev invites one"
    );
}

/// #s1251: what is asked of the host's mdrev routes as the pane opens a document, and refused. The
/// viewer falls back from a route the host lacks, so a pin that asks for a new one shows it as an
/// error in the console and nowhere else: 1.1.101 did, with `edit-offer`. Each fetch is taken as it
/// is made, since the page's own record of its requests leaves out one whose answer is never
/// read; and any error counts, since a route we lack is a 404 only when the request names a
/// document (it is a 400 with no `root`, a 403 with no `path`). `REFUSED` lists what is refused on
/// purpose (`contract` says why, route by route). A route that joins it here is to be served, or
/// refused on purpose and listed. A route asked later, only in
/// a tab of its own, or by an `EventSource` isn't seen.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_viewer_asks_for_no_route_the_host_lacks() {
    const REFUSED: [&str; 5] = [
        "log 501",
        "open 404", // the app's own, of held text: whether its path is a file here
        "pages/agent/seen 404",
        "recents 404",
        "review 404", // shared review, which the pane doesn't offer
    ];
    const WATCH: &str = r#"(function () {
      const f = window.fetch; window.__asked = [];
      window.fetch = function (u, init) {
        const route = new URL(u && u.url || u, location.href).pathname.split(/\/api\/mdrev[^/]*\//)[1];
        const r = f.apply(this, arguments);
        if (route) {
          const a = { route: route, status: 'unanswered' };
          window.__asked.push(a);
          r.then(x => { a.status = x.status; }, () => { a.status = 'failed'; });
        }
        return r;
      };
      return 'ok';
    })()"#;
    // Each route with its answer, once each.
    const ASKED: &str =
        "[...new Set(window.__asked.map(a => a.route + ' ' + a.status))].sort().join(', ')";
    let _serial = serial();
    drop(mdrev_cli());
    let (base, stores, repo) = fixture("mdrev-routes");
    let m = Monitor::spawn(Kind::V1, 9529, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    eval(&tab, WATCH);
    for (what, title) in [("held text", "Field notes"), ("a file", "The guide")] {
        eval(
            &tab,
            "window.__asked.length = 0; window.__seen = ''; window.__seenAt = performance.now(); 'ok'",
        );
        if what == "a file" {
            open_guide(&tab, &repo);
        } else {
            open_notes(&tab);
        }
        // Open, every request answered, and two seconds without a route not asked for before.
        let settled = format!(
            "(function () {{ const now = {ASKED}, h = document.querySelector('#previewBody .mdrev-host h1'); \
               if (now !== window.__seen) {{ window.__seen = now; window.__seenAt = performance.now(); }} \
               return !!h && h.textContent.trim() === {title:?} && /(^|, )text 200/.test(now) \
                 && !/unanswered/.test(now) && performance.now() - window.__seenAt > 2000; }})()"
        );
        until(
            &tab,
            &settled,
            "the viewer to open the document and ask for what it wants",
            Duration::from_secs(45),
            ASKED,
        );
        // The list the wait ended on: a poll asked since would stand in a new one unanswered.
        let asked = eval(&tab, "window.__seen");
        let asked = asked.as_str().unwrap();
        eprintln!("#s1251: {what}: {asked}");
        let lacked: Vec<&str> = asked
            .split(", ")
            .filter(|r| {
                let status = r.rsplit(' ').next().unwrap();
                status.parse::<u16>().map_or(true, |n| n >= 400) && !REFUSED.contains(r)
            })
            .collect();
        assert!(lacked.is_empty(), "{what}: {lacked:?} of {asked}");
    }
}

/// #s876: every read of the viewer's text, in the order it was ASKED: the document and revision it
/// names, the `If-None-Match` it sent, and its answer (status, `ETag`, body length), with the times
/// asked and answered, the mount it came from, and the three frames below the read in mdrev's
/// bundle. A mount is the viewer's own root node inside `.mdrev-host`: a remount into the same host
/// (a theme change, `mountAt`) keeps the host and draws a new root, so each root is numbered as it
/// appears, and `window.__hosts` lists them, with when each went.
const READS: &str = r#"(function () {
  window.__reads = []; window.__hosts = [];
  const t0 = performance.now(), now = () => Math.round(performance.now() - t0);
  let hosts = 0;
  const roots = () => [...document.querySelectorAll('#previewBody .mdrev-host > *')];
  const stamp = () => {
    const live = roots();
    for (const h of live) {
      if (!h.__n) { h.__n = ++hosts; window.__hosts.push({ n: h.__n, at: now() }); }
    }
    for (const h of window.__hosts) {
      if (h.gone === undefined && !live.some(e => e.__n === h.n)) h.gone = now();
    }
  };
  new MutationObserver(stamp).observe(document.body, { childList: true, subtree: true });
  const host = () => { stamp(); const h = roots()[0]; return h ? h.__n : 0; };
  const sentTag = (u, init) => {
    const h = init && init.headers;
    if (h && typeof h.get === 'function') return h.get('if-none-match');
    if (h) for (const k of Object.keys(h)) if (k.toLowerCase() === 'if-none-match') return h[k];
    return u && u.headers && typeof u.headers.get === 'function' ? u.headers.get('if-none-match') : null;
  };
  const f = window.fetch;
  window.fetch = function (u, init) {
    const url = String(u && u.url || u);
    if (url.indexOf('/api/mdrev/text?') < 0) return f.apply(this, arguments);
    const q = new URLSearchParams(url.slice(url.indexOf('?') + 1));
    const from = String(new Error().stack || '').split('\n').filter(l => l.indexOf('mdrev.js') >= 0).slice(0, 3).map(l => l.replace(/^.*mdrev\.js:/, '').replace(/\)$/, ''));
    const rec = { asked: now(), path: q.get('path'), rev: q.get('rev'), sent: sentTag(u, init) || null, host: host(), from };
    window.__reads.push(rec);
    const p = f.apply(this, arguments);
    p.then(r => { rec.status = r.status; rec.etag = r.headers.get('etag'); return r.clone().text().then(t => { rec.len = t.length; rec.done = now(); }); }, e => { rec.status = 'error'; rec.error = String(e); rec.done = now(); });
    return p;
  };
  return 'ok';
})()"#;

/// #s876: the viewer as a loaded machine runs it. The history check's `revisions` read (the pinned
/// CLI under node, then git) answers `history_ms` late, and the `/events` refusal that starts the
/// poll loop reaches the viewer `events_ms` late. Neither changes what is asked or answered, only
/// when, so the reads come in another order: the history check's two reads after the first tagged
/// poll, as on CI.
fn slow_viewer(history_ms: u64, events_ms: u64) -> String {
    format!(
        r#"(function () {{
  const f = window.fetch;
  window.fetch = function (u) {{
    const url = String(u && u.url || u), self = this, args = arguments;
    if (url.indexOf('/api/mdrev/revisions?') < 0 || url.indexOf('path=') < 0) return f.apply(this, arguments);
    return new Promise(r => setTimeout(r, {history_ms})).then(() => f.apply(self, args));
  }};
  const ES = window.EventSource;
  window.EventSource = class extends ES {{
    set onerror(h) {{ super.onerror = h ? (e => setTimeout(() => h.call(this, e), {events_ms})) : null; }}
    get onerror() {{ return super.onerror; }}
  }};
  return 'ok';
}})()"#
    )
}

/// #s832: with no push from the monitor, mdrev's viewer reads the document's text every 6 s with
/// `If-None-Match`. A poll of a document that has not changed is a 304 with no body, so an open
/// preview costs a phone nothing while nobody edits; an edit is still on screen within one poll.
/// Before it every poll was a 200 with the whole file (mdviewer#s3669 measured it on 1.604.0).
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_preview_polls_an_unchanged_document_for_nothing_and_still_shows_an_edit() {
    polls_for_nothing("mdrev-poll", 3832, None);
}

/// #s876: the same on a loaded machine, where the history check answers after the first tagged
/// poll (CI's order: `[200, 200, 200, 304, 200, 200, 304]`, every 200 untagged and from the one
/// mount). Those two reads carry no tag, so a 200 is their right answer; the case holds every read
/// that DOES carry the tag to a 304.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_preview_whose_history_answers_after_the_first_poll_still_polls_for_nothing() {
    polls_for_nothing("mdrev-poll-slow", 3876, Some((8000, 1000)));
}

/// How many reads of the text one mount of the viewer makes with no tag (1.1.95's client, measured
/// by the frames each read came from and read off its bundle; unchanged at the 1.1.96 pin, #s907,
/// the 1.1.97 pin, #s933, and the 1.1.99 pin, #s959, whose poll cases pass on them): the client's `doc`
/// twice, the history check twice (the head commit's text, once per page, and the file's), the
/// watch's first look, and the poll loop's first look when it goes out before that one has
/// answered. Every other read is a poll with the tag. A viewer that re-read the whole body in a
/// loop goes past it within one poll. No slack: a re-pin that adds a read without a tag moves it,
/// as a stated change.
const UNTAGGED_PER_MOUNT: usize = 6;

/// #s832 and #s876: open the guide, wait until the viewer is polling in a steady state (every read
/// answered, the history check among them, and two tagged polls asked after the last untagged read
/// was answered), then hold each read to what it asked: a read that sent the document's tag is a
/// 304 with no body, the untagged ones are the one mount's own, within `UNTAGGED_PER_MOUNT`. Then
/// an edit comes in a 200 to a tagged poll, and is on screen.
fn polls_for_nothing(name: &str, port: u16, slow: Option<(u64, u64)>) {
    let _serial = serial();
    drop(mdrev_cli());
    let (base, stores, repo) = fixture(name);
    let m = Monitor::spawn(Kind::V1, port, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    eval(&tab, READS);
    if let Some((history_ms, events_ms)) = slow {
        eval(&tab, &slow_viewer(history_ms, events_ms));
    }
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(h1(&tab), "The guide");
    const SEEN: &str = "JSON.stringify({ reads: window.__reads, hosts: window.__hosts })";
    // Steady, or already wrong: the wait ends as soon as a verdict can be given, so a tagged read
    // answered 200, or untagged reads past the bound, fail at the assertions below, by name.
    let steady = format!(
        "(function () {{ const r = window.__reads; \
           if (!r.length || r.some(x => x.done === undefined)) return false; \
           const free = r.filter(x => !x.sent), tagged = r.filter(x => x.sent); \
           if (tagged.some(x => x.status !== 304) || free.length > {UNTAGGED_PER_MOUNT}) return true; \
           if (!r.some(x => x.rev !== 'current')) return false; \
           const last = Math.max(...free.map(x => x.done)); \
           return tagged.filter(x => x.asked > last).length >= 2; }})()"
    );
    until(
        &tab,
        &steady,
        "the viewer polling the unchanged guide in a steady state",
        Duration::from_secs(45),
        SEEN,
    );
    let seen: serde_json::Value = serde_json::from_str(eval(&tab, SEEN).as_str().unwrap()).unwrap();
    let reads = seen["reads"].as_array().unwrap();
    let hosts = seen["hosts"].as_array().unwrap();
    eprintln!("#s876: the reads before the edit: {seen}");
    assert!(
        hosts.len() == 1 && hosts[0].get("gone").is_none(),
        "one mount of the viewer throughout, never replaced: {seen}"
    );
    assert!(
        reads.iter().all(|r| r["path"] == "docs/guide.md"),
        "every read names the guide: {seen}"
    );
    let tag = reads[0]["etag"].clone();
    assert!(
        tag.is_string() && reads[0]["status"] == 200,
        "the first read is the text, with its tag: {seen}"
    );
    let (tagged, free): (Vec<_>, Vec<_>) = reads.iter().partition(|r| r["sent"].is_string());
    assert!(
        tagged
            .iter()
            .all(|r| r["sent"] == tag && r["status"] == 304 && r["len"] == 0),
        "every read that sent the document's tag is a 304 with no body: {seen}"
    );
    assert!(
        free.iter()
            .all(|r| r["status"] == 200 && r["etag"] == tag && r["host"] == 1),
        "every read without a tag is the mount's own, of the unchanged text: {seen}"
    );
    assert!(
        free.len() <= UNTAGGED_PER_MOUNT,
        "at most {UNTAGGED_PER_MOUNT} reads without a tag, the mount's: {} of them: {seen}",
        free.len()
    );
    let last = free
        .iter()
        .filter_map(|r| r["done"].as_i64())
        .max()
        .unwrap();
    assert!(
        tagged
            .iter()
            .filter(|r| r["asked"].as_i64() > Some(last))
            .count()
            >= 2,
        "two tagged polls after the last untagged read: {seen}"
    );
    if slow.is_some() {
        // The trigger took: the history check's reads went out after a tagged poll was answered.
        let first_304 = tagged
            .iter()
            .filter_map(|r| r["done"].as_i64())
            .min()
            .unwrap();
        assert!(
            free.iter().any(|r| r["asked"].as_i64() > Some(first_304)),
            "an untagged read asked after the first 304, as on a loaded machine: {seen}"
        );
    }

    // Whole, by a rename: a write that truncates first could be read empty by a poll.
    let edited = "# The guide, edited\n\nSome **bold** prose.\n";
    std::fs::write(repo.join("docs/guide.md.new"), edited).unwrap();
    std::fs::rename(repo.join("docs/guide.md.new"), repo.join("docs/guide.md")).unwrap();
    // The poll that carried the old tag is answered 200 with the new text and a new tag.
    let changed = format!(
        "window.__reads.some(x => x.sent === {tag} && x.status === 200 && x.etag !== {tag} && x.len === {len})",
        len = edited.len()
    );
    until(
        &tab,
        &format!(
            "{changed} && {:?} === ((document.querySelector('#previewBody .mdrev-host h1') || {{}}).textContent || '').trim()",
            "The guide, edited"
        ),
        "the edit, in a 200 to a tagged poll, on screen within one poll",
        Duration::from_secs(15),
        SEEN,
    );
}

/// mdrev acts on its own keys while the reader is engaged with it; the shell's document-wide keymap
/// must not answer the same press. `\` is the hardest case — a `when: "any"` binding (the sidebar),
/// which no context value can switch off. Red without `inGuest` in shared/keymap.js.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn mdrev_owns_a_key_pressed_while_the_reader_is_engaged_with_it() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-keys");
    let m = Monitor::spawn(Kind::V1, 2823, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide",
        Duration::from_secs(30),
        PANE,
    );
    let sidebar_off = || {
        eval(
            &tab,
            "document.getElementById('app').classList.contains('sidebar-off')",
        )
        .as_bool()
        .unwrap_or(false)
    };
    let before = sidebar_off();
    harness::quiet_keys(&tab);
    // Every keydown the page sees, with where it landed — so a press that never arrived cannot
    // pass the first half by doing nothing (the control below would say so, and this says why).
    eval(&tab, "window.__keys = []; document.addEventListener('keydown', e => window.__keys.push(e.key + '@' + (e.target.className || e.target.tagName)), true); 'ok'");
    let seen = || eval(&tab, "JSON.stringify(window.__keys)");

    // Engage mdrev the way a reader does — a real click on its prose, which leaves the focus on
    // <body>: ENGAGEMENT, not the keydown's target, is what says whose key this is.
    tab.find_element("#previewBody .mdrev-host h1")
        .unwrap()
        .click()
        .unwrap();
    tab.press_key("\\").unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        seen().as_str().unwrap_or("").contains("\\\\@BODY"),
        "the press reached the page, on <body>: {:?}",
        seen()
    );
    assert_eq!(
        sidebar_off(),
        before,
        "a key pressed inside mdrev moved the shell (keys: {:?})",
        seen()
    );

    // The control: outside the guest the same key is the shell's — the case is not vacuous.
    tab.find_element(".transcript").unwrap().click().unwrap();
    tab.press_key("\\").unwrap();
    until(
        &tab,
        &format!("document.getElementById('app').classList.contains('sidebar-off') !== {before}"),
        "the same key outside mdrev to toggle the sidebar",
        Duration::from_secs(5),
        "JSON.stringify(window.__keys) + ' active=' + (document.activeElement && document.activeElement.tagName)",
    );
}

/// #s509: ⌘F (Ctrl+F off a Mac), the session search's key since Hong's ruling on #s508, is mdrev's
/// while the reader is engaged with it, as every other key is: the shell neither opens its search
/// nor cancels the press for the browser. Outside the guest the same press is the shell's. The
/// press is dispatched on the focused element, whose event says whether anything cancelled it;
/// what mdrev itself does with it is mdrev's and is only reported.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn command_f_is_mdrevs_while_the_reader_is_engaged_with_it() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-command-f");
    let m = Monitor::spawn(Kind::V1, 3135, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide",
        Duration::from_secs(30),
        PANE,
    );
    const PRESS: &str = "(function(){ var command = /Mac|iPhone|iPad|iPod/.test(navigator.platform) ? 'metaKey' : 'ctrlKey'; var init = {key: 'f', bubbles: true, cancelable: true}; init[command] = true; var e = new KeyboardEvent('keydown', init); (document.activeElement || document.body).dispatchEvent(e); return JSON.stringify({prevented: e.defaultPrevented, search: document.activeElement === document.getElementById('transcriptSearchInput')}); })()";
    let press = || -> serde_json::Value {
        let seen = eval(&tab, PRESS);
        std::thread::sleep(Duration::from_millis(300));
        serde_json::from_str(seen.as_str().unwrap()).unwrap()
    };
    // Engaged the way a reader is: a real click on mdrev's prose, which leaves the focus on <body>.
    tab.find_element("#previewBody .mdrev-host h1")
        .unwrap()
        .click()
        .unwrap();
    let engaged = press();
    eprintln!("s509: engaged with mdrev, ⌘F: {engaged}");
    assert_eq!(
        engaged["search"].as_bool(),
        Some(false),
        "engaged with mdrev, ⌘F does not open the session's search: {engaged}"
    );
    // The control: outside the guest the same press is the shell's.
    tab.find_element(".transcript").unwrap().click().unwrap();
    let outside = press();
    assert_eq!(
        outside,
        serde_json::json!({"prevented": true, "search": true}),
        "outside mdrev ⌘F opens the session's search and the browser's find does not open"
    );
}

/// No node (#274): the pinned guest needs none, and neither does history — the contract makes the
/// host's store the source of revisions, and the monitor reads them from git — but notes are
/// mdrev's own format, written only through its CLI. So the local file keeps its toolbar and its
/// two revisions, and the monitor refuses notes, which mdrev renders by hiding their control.
/// `MDREV_NODE` is final when set (mdrev's own rule): that is how the case takes node away on a
/// machine that has one.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn without_node_a_local_markdown_file_keeps_its_history_and_takes_no_notes() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-nonode");
    let m = Monitor::spawn_with(
        Kind::V1,
        2824,
        &base,
        Some(&stores),
        true,
        &[("MDREV_NODE", "/nonexistent-node")],
    );
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "document.querySelectorAll('#previewBody .mdrev-host .topbar').length > 0",
        "the guide with mdrev's toolbar — history is in play without node",
        Duration::from_secs(30),
        PANE,
    );
    // mdrev 1.1.70 can draw its toolbar before the document (CI's Linux runner caught the
    // heading still empty), so wait for the heading as the other cases do before reading it.
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(h1(&tab), "The guide");
    eval(
        &tab,
        "(function(){ var d = document.querySelector('.mdrev-pane').dataset; \
         fetch('/api/mdrev/revisions?root=' + encodeURIComponent(d.root) + '&path=' + \
         encodeURIComponent(d.path) + '&cap=' + d.cap).then(r => r.json()) \
         .then(l => { window.__revisions = l.map(r => r.subject).join(','); }); return 'ok'; })()",
    );
    until(
        &tab,
        "window.__revisions === 'second,first'",
        "the guide's two commits, newest first, from git",
        Duration::from_secs(10),
        "String(window.__revisions)",
    );
    assert_eq!(
        eval(&tab, NOTES_CONTROL).as_str(),
        Some("hidden"),
        "no node, no notes: the monitor refuses them and mdrev hides its control"
    );
    assert_eq!(
        eval(&tab, NOTE_INVITE).as_i64(),
        Some(0),
        "nor does it invite one"
    );
}

/// mdrev's own definition of a host: `mdrev-cli conform` against the live monitor — every route
/// and shape, the refusals, and the round trip: a note filed through our routes, found in the
/// sidecar with the code `mdrev --notes` uses, closed and deleted. The guide: when your host passes
/// it, you are done. The capability is read off the page, where a reader gets one too.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn mdrev_contract_passes_mdrev_cli_conform() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-conform");
    let m = Monitor::spawn(Kind::V1, 2825, &base, Some(&stores), true);
    let port = m.port;
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!(document.querySelector('.mdrev-pane') || {dataset: {}}).dataset.cap",
        "the mount's capability",
        Duration::from_secs(30),
        PANE,
    );
    let fact = |k: &str| {
        eval(
            &tab,
            &format!("document.querySelector('.mdrev-pane').dataset.{k}"),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    let (root, path, cap) = (fact("root"), fact("path"), fact("cap"));
    assert_eq!(path, "docs/guide.md");
    let token = m.token().expect("a paired monitor has a token");
    let out = mdrev_cli()
        .args([
            "conform",
            "--url",
            &format!("http://127.0.0.1:{port}/api/mdrev"),
        ])
        .args(["--path", &path, "--root", &root, "--cap", &cap])
        .args(["--header", &format!("Cookie: cmauth={token}")])
        .args(["--review", "--annotate"])
        .output()
        .expect("mdrev-cli runs");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "conform:\n{report}");
    assert!(report.contains("conforms"), "{report}");
}

// ------------------------------------------------------------------ a tab of its own (#271)

/// What a tab of its own holds right now, for a failure message.
const OWN: &str = "(function(){ var d = document.querySelector('#detachedView > .detached-doc'); return location.href + ' | ' + (d ? d.className + ' | ' + d.innerHTML.slice(0, 300) : 'no .detached-doc: ' + (document.getElementById('detachedView') || {}).innerText); })()";

/// The app shell for an UNPAIRED monitor: held text needs no pairing, and a case that proves so
/// must not pair first.
fn open_shell_unpaired(m: &Monitor, tab: &headless_chrome::Tab) {
    m.open(tab, &format!("?ui=app&session={SID}"));
    until(
        tab,
        "!!document.querySelector('[data-attachment-action=\"preview\"]')",
        "the session's attachment card",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
}

/// The pane's control for a tab of its own, pressed the way a reader presses it — a trusted click,
/// which is what lets `window.open` past the popup blocker.
fn open_in_a_tab(tab: &headless_chrome::Tab) {
    until(
        tab,
        "!!document.querySelector('#previewHead .preview-newtab:not([hidden])')",
        "the pane's open-in-a-tab control",
        Duration::from_secs(10),
        PANE,
    );
    harness::click_when_settled(
        tab,
        "#previewHead .preview-newtab",
        "the pane's open-in-a-tab control to hold still where a reader can press it",
    );
}

/// The tab the pane opened, once it has its address.
fn opened_tab(browser: &headless_chrome::Browser) -> std::sync::Arc<headless_chrome::Tab> {
    harness::opened_tab(browser, "/markdown?", Duration::from_secs(20))
}

fn own_h1(tab: &headless_chrome::Tab) -> String {
    eval(
        tab,
        "(document.querySelector('#detachedView > .detached-doc.mdrev-host h1') || {}).textContent || ''",
    )
    .as_str()
    .unwrap_or("")
    .trim()
    .to_string()
}

/// The owner: "open the markdown file shown in the right pane in a standalone tab". Text the
/// transcript carries opens there as it reads in the pane — the clean reader, no toolbar — from a
/// monitor that was never paired: held text touches no disk, so it asks for no pairing.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn mdrev_opens_held_text_in_a_tab_of_its_own() {
    let _serial = serial();
    let (base, stores, _repo) = fixture("mdrev-tab-held");
    let m = Monitor::spawn(Kind::V1, 2826, &base, Some(&stores), false);
    let (browser, tab) = chrome_tab();
    open_shell_unpaired(&m, &tab);
    open_notes(&tab);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the held notes in the pane",
        Duration::from_secs(30),
        PANE,
    );
    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the held notes in a tab of their own",
        Duration::from_secs(30),
        OWN,
    );
    assert_eq!(own_h1(&own), "Field notes");
    assert_eq!(
        eval(
            &own,
            "document.querySelector('#detachedView > .detached-doc').dataset.root"
        )
        .as_str(),
        Some("held")
    );
    assert_eq!(
        eval(
            &own,
            "document.querySelectorAll('#detachedView > .detached-doc.mdrev-host .topbar').length"
        )
        .as_i64(),
        Some(0),
        "a reader there too: no toolbar"
    );
    assert_eq!(eval(&own, "document.title").as_str(), Some("NOTES.md"));
}

/// A file on disk opens in its tab as the whole viewer, at the range the reader chose in the pane —
/// and the tab is a frame around the same guarded routes, not a new way to read: a forged
/// capability in its address shows a refusal, never the text.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn mdrev_opens_a_file_in_a_tab_where_the_reader_was() {
    let _serial = serial();
    drop(mdrev_cli()); // the file's history and notes run the pinned CLI under node
    let (base, stores, repo) = fixture("mdrev-tab-local");
    let m = Monitor::spawn(Kind::V1, 2827, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "document.querySelectorAll('#previewBody .mdrev-host .topbar button.pick').length > 0",
        "the guide on mdrev's toolbar, with its range picks",
        Duration::from_secs(30),
        PANE,
    );
    // The reader picks the file's last change on mdrev's own toolbar (the pick reads "1" in every
    // language), and the pane hears it.
    eval(
        &tab,
        "[...document.querySelectorAll('#previewBody .mdrev-host .topbar button.pick')].find(b => b.textContent.trim() === '1').click(); 'ok'",
    );
    until(
        &tab,
        "(function(){ var d = document.querySelector('.mdrev-pane').dataset; return !!(d.from || d.to); })()",
        "the pane to hear the range the reader chose",
        Duration::from_secs(10),
        PANE,
    );
    let range = |t: &headless_chrome::Tab, el: &str| {
        eval(
            t,
            &format!("(function(){{ var d = document.querySelector('{el}').dataset; return (d.from || '') + '..' + (d.to || ''); }})()"),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    let chosen = range(&tab, ".mdrev-pane");
    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the guide in a tab of its own",
        Duration::from_secs(30),
        OWN,
    );
    // The tab shows what the pane shows, and the range is what decides it: a tab that dropped the
    // range would read the file as it stands ("The guide"), while the pick took the reader to a
    // revision from before the last change.
    let shown = own_h1(&own);
    assert_eq!(
        shown, "Old guide",
        "the tab reads the guide at the reader's range"
    );
    until(
        &tab,
        &format!("(document.querySelector('#previewBody .mdrev-host h1') || {{}}).textContent === {shown:?}"),
        "the pane and its tab to show the same revision",
        Duration::from_secs(10),
        PANE,
    );
    assert_eq!(
        range(&own, "#detachedView > .detached-doc"),
        chosen,
        "the tab opened at the reader's range: {}",
        own.get_url()
    );
    let (from, to) = chosen.split_once("..").unwrap();
    for (key, value) in [("from", from), ("to", to)] {
        assert!(
            value.is_empty() || own.get_url().contains(&format!("{key}={value}")),
            "the address carries it: {}",
            own.get_url()
        );
    }
    until(
        &own,
        "document.querySelectorAll('#detachedView > .detached-doc.mdrev-host .topbar').length > 0",
        "the whole viewer — history and notes are in play for a file",
        Duration::from_secs(20),
        OWN,
    );
    assert_eq!(
        eval(&own, "document.title").as_str(),
        Some("guide.md"),
        "the tab names its document"
    );

    let cap = eval(
        &own,
        "document.querySelector('#detachedView > .detached-doc').dataset.cap",
    )
    .as_str()
    .unwrap_or("")
    .to_string();
    assert_eq!(cap.len(), 64, "a stamp: {cap:?}");
    let forged = browser.new_tab().unwrap();
    forged
        .navigate_to(&own.get_url().replace(&cap, &"0".repeat(64)))
        .unwrap();
    forged.wait_until_navigated().unwrap();
    until(
        &forged,
        "!!document.querySelector('#detachedView > .detached-unavailable')",
        "the forged address refused",
        Duration::from_secs(20),
        OWN,
    );
    assert_eq!(
        eval(&forged, "document.querySelectorAll('.mdrev-host').length").as_i64(),
        Some(0),
        "no viewer, no text: {}",
        eval(&forged, OWN)
    );
}

/// Held text lives in the monitor's memory, which a restart empties — so the pane leaves the tab its
/// own copy, and a tab kept open across a restart shows its document again on reload. The control:
/// without that copy, the same address after another restart says the text is gone rather than
/// showing nothing.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_tab_of_held_text_survives_a_monitor_restart() {
    let _serial = serial();
    let (base, stores, _repo) = fixture("mdrev-tab-restart");
    let m = Monitor::spawn(Kind::V1, 2828, &base, Some(&stores), false);
    let (browser, tab) = chrome_tab();
    open_shell_unpaired(&m, &tab);
    open_notes(&tab);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the held notes in the pane",
        Duration::from_secs(30),
        PANE,
    );
    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the held notes in a tab of their own",
        Duration::from_secs(30),
        OWN,
    );

    // The monitor goes, and the text it held with it; the new one serves where the tab is (#s495).
    let m = Monitor::respawn(m, &base, Some(&stores), false);
    own.reload(false, None).unwrap();
    own.wait_until_navigated().unwrap();
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the notes again, held from the tab's own copy",
        Duration::from_secs(30),
        OWN,
    );
    assert_eq!(own_h1(&own), "Field notes");

    eval(&own, "sessionStorage.clear(); 'ok'");
    let _m = Monitor::respawn(m, &base, Some(&stores), false);
    own.reload(false, None).unwrap();
    own.wait_until_navigated().unwrap();
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-unavailable')",
        "without its copy, the tab to say the text is gone",
        Duration::from_secs(20),
        OWN,
    );
    let said = eval(&own, "document.getElementById('detachedView').textContent")
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(said.contains("no longer held"), "{said}");
}

/// The reader follows a link to another document of the collection, inside mdrev: the pane learns
/// the capability for it (`resolve`, asked in the name of the document it was given) and a tab of
/// its own opens THAT document — not the one the pane started with, and not with the capability
/// that opened it, which names another path.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn mdrev_follows_the_reader_to_another_document_into_its_tab() {
    let _serial = serial();
    drop(mdrev_cli()); // the file's history and notes run the pinned CLI under node
    let (base, stores, repo) = fixture("mdrev-tab-follow");
    let m = Monitor::spawn(Kind::V1, 2829, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host a[href$=\"other.md\"]')",
        "the guide, with its link to the other guide",
        Duration::from_secs(30),
        PANE,
    );
    let pane_cap = |t: &headless_chrome::Tab| {
        eval(t, "document.querySelector('.mdrev-pane').dataset.cap")
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    let guide_cap = pane_cap(&tab);
    // mdrev draws a link before it has finished preparing it, and a click that lands first follows
    // nothing (measured: the same click a moment later moves the pane) — so the reader clicks
    // again until the pane moves, as a reader would.
    let link = "#previewBody .mdrev-host a[href$=\"other.md\"]";
    let moved = "(function(){ var d = document.querySelector('.mdrev-pane').dataset; return d.path === 'docs/other.md' && d.cap.length === 64; })()";
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while eval(&tab, moved).as_bool() != Some(true) {
        assert!(
            std::time::Instant::now() < deadline,
            "the pane never followed the reader to the other guide, with its own capability: {}",
            eval(&tab, PANE)
        );
        if let Ok(element) = tab.find_element(link) {
            let _ = element.click();
        }
        std::thread::sleep(Duration::from_millis(1500));
    }
    assert_ne!(
        pane_cap(&tab),
        guide_cap,
        "a capability names one path: the guide's cannot open the other guide"
    );
    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the other guide in a tab of its own",
        Duration::from_secs(30),
        OWN,
    );
    assert_eq!(own_h1(&own), "The other guide", "{}", own.get_url());
    assert!(
        own.get_url().contains("path=docs%2Fother.md"),
        "{}",
        own.get_url()
    );
}

/// #s10's world: the fixture's checkout with a review store of its own (a local bare repository,
/// named by a committed `.mdrev.json`), a mdrev state directory of the case's own with its viewer key
/// (never this machine's `~/.mdrev`), and the machine paired with the store the way the owner pairs
/// — an agent asks, the viewer key confirms. Returns the state directory beside the fixture.
fn shared_review_world(case: &str) -> (PathBuf, Stores, PathBuf, PathBuf) {
    let (base, stores, repo) = fixture(case);
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let store = base.join("store.git");
    git(&["init", "-q", "--bare", &store.display().to_string()]);
    let r = repo.display().to_string();
    git(&["-C", &r, "config", "user.email", "t@example.invalid"]);
    git(&["-C", &r, "config", "user.name", "T"]);
    git(&["-C", &r, "config", "commit.gpgsign", "false"]);
    std::fs::write(
        repo.join(".mdrev.json"),
        format!(
            "{{\"review\": {{\"remote\": \"file://{}\", \"branch\": \"refs/notes/mdrev-review\"}}}}\n",
            store.display()
        ),
    )
    .unwrap();
    git(&["-C", &r, "add", ".mdrev.json"]);
    git(&["-C", &r, "commit", "-qm", "the review store"]);
    let state = base.join("mdrev-state");
    std::fs::create_dir_all(&state).unwrap();
    let key = "5e5510a1c0ffee00000000000000000000000000000000000000000000000010";
    std::fs::write(state.join("token"), key).unwrap();
    let cli = |args: &[&str], viewer: bool| {
        let mut c = mdrev_cli();
        c.args(args)
            .args(["--root", &r])
            .env("MDREV_STATE_DIR", &state);
        if viewer {
            c.env("MDREV_VIEWER_KEY", key);
        } else {
            c.env_remove("MDREV_VIEWER_KEY").env("CLAUDECODE", "1");
        }
        let out = c.output().expect("mdrev-cli runs");
        assert!(
            out.status.success(),
            "mdrev-cli {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    cli(
        &[
            "review",
            "pair",
            "--email",
            "t@example.invalid",
            "--name",
            "T",
        ],
        false,
    );
    cli(&["review", "pair", "--confirm", "--viewer"], true);

    (base, stores, repo, state)
}

/// #s10, the owner: shared review "maybe not in the main interface, but in the full detached
/// view". A checkout whose `.mdrev.json` names a review store (here a local bare repository), and a
/// machine paired with it the way the owner pairs — an agent asks, the viewer key confirms — in a
/// mdrev state directory of the case's own (never this machine's `~/.mdrev`). The pane's guest asks
/// `review` and is told 404, so it offers no Share and no Push; the detached tab's guest, on the
/// review prefix, is answered with the store's state, paired. And mdrev's own definition of a host
/// holds on that prefix too: `mdrev-cli conform`, every route and the note round trip.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_detached_tab_offers_shared_review_and_the_pane_does_not() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-shared");

    let m = Monitor::spawn_with(
        Kind::V1,
        2945,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let port = m.port;
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // The pane's prefix, asked with the pane's own document stamp: no shared review there, so its
    // guest (which does not even ask) could never be offered Share or Push.
    let pane = eval(
        &tab,
        "(async function(){ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var r = await fetch(d.contract + '/review?' + q); return d.contract + ' ' + r.status; })()",
    );
    assert_eq!(
        pane.as_str().unwrap_or(""),
        "/api/mdrev 404",
        "the pane offers no shared review"
    );
    assert_eq!(
        eval(&tab, "(function(){ var b = document.querySelector('.preview-review'); return !b || b.hidden; })()"),
        true,
        "the desktop has its detached tab, and no review sheet (#s12)"
    );

    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the guide in a tab of its own",
        Duration::from_secs(30),
        OWN,
    );
    // The detached tab's guest is mounted on the REVIEW prefix (#s10), and the next check asks that
    // prefix for the store with the tab's own document facts. Not "the guest asked": when mdrev
    // asks is its own business, and reading it off the browser's resource timing was red on CI's
    // Linux runner, where the guest had not asked by the deadline.
    until(
        &own,
        "(document.querySelector('#detachedView > .detached-doc') || {dataset: {}}).dataset.contract === '/api/mdrev-review'",
        "the detached tab mounted on the review prefix",
        Duration::from_secs(20),
        "JSON.stringify((document.querySelector('#detachedView > .detached-doc') || {dataset: {}}).dataset)",
    );
    let paired_as = eval(
        &own,
        "(async function(){ var d = document.querySelector('#detachedView > .detached-doc').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var r = await fetch(d.contract + '/review?' + q); var j = await r.json(); return r.status + ' ' + (j.paired && j.paired.email) + (j.error ? ' — ' + j.error : ''); })()",
    );
    assert_eq!(
        paired_as.as_str().unwrap_or(""),
        "200 t@example.invalid",
        "…and is answered with the store's state, paired as the case paired"
    );

    // mdrev's definition of a host, on the review prefix.
    let fact = |k: &str| {
        eval(
            &own,
            &format!("document.querySelector('#detachedView > .detached-doc').dataset.{k}"),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    let (root, path, cap) = (fact("root"), fact("path"), fact("cap"));
    let token = m.token().expect("a paired monitor has a token");
    let out = mdrev_cli()
        .args([
            "conform",
            "--url",
            &format!("http://127.0.0.1:{port}/api/mdrev-review"),
        ])
        .args(["--path", &path, "--root", &root, "--cap", &cap])
        .args(["--header", &format!("Cookie: cmauth={token}")])
        .args(["--review", "--annotate"])
        .env("MDREV_STATE_DIR", &state)
        .output()
        .expect("mdrev-cli runs");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success() && report.contains("conforms"),
        "conform on the review prefix:\n{report}"
    );
}

/// Git with no credential helper, in `dir`, and what it printed.
fn git_out(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "credential.helper="])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// mdrev-cli against the checkout `root` with the mdrev state directory `state`: as its reader's
/// viewer, with the key kept there, or without it as their agent. Returns what it printed.
fn review_cli(root: &Path, state: &Path, viewer: bool, args: &[&str], input: &str) -> String {
    use std::io::Write;
    let mut c = mdrev_cli();
    c.args(args)
        .arg("--root")
        .arg(root)
        .env("MDREV_STATE_DIR", state)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if viewer {
        let key = std::fs::read_to_string(state.join("token")).unwrap();
        c.env("MDREV_VIEWER_KEY", key.trim()).arg("--viewer");
    } else {
        c.env_remove("MDREV_VIEWER_KEY").env("CLAUDECODE", "1");
    }
    let mut child = c.spawn().expect("mdrev-cli runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "mdrev-cli {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The reader of `state` files a shared note on the guide and leaves it unpushed; its id.
fn file_shared_note(repo: &Path, state: &Path, body: &str) -> String {
    let note = serde_json::json!({"body": body, "anchor": {"exact": "prose"}, "shared": true});
    let filed: serde_json::Value = serde_json::from_str(&review_cli(
        repo,
        state,
        true,
        &["notes", "add", "--path", "docs/guide.md"],
        &note.to_string(),
    ))
    .unwrap();
    filed["id"].as_str().expect("the note's id").to_string()
}

/// From its next load on, `tab` runs `first` ahead of the page's own code and keeps every request it
/// makes in `window.__sent`: method, address, body and, once answered, status.
fn keep_requests(tab: &headless_chrome::Tab, first: &str) {
    use headless_chrome::protocol::cdp::Page;
    let source = format!(
        "{first}\nwindow.__sent = []; (function () {{ var f = window.fetch; window.fetch = function (u, o) {{ var e = {{ method: (o && o.method) || 'GET', url: String((u && u.url) || u), body: String((o && o.body) || ''), status: 0 }}; window.__sent.push(e); return f.apply(this, arguments).then(function (r) {{ e.status = r.status; return r; }}); }}; }})();"
    );
    tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
        source,
        world_name: None,
        include_command_line_api: None,
        run_immediately: None,
    })
    .expect("the recorder is installed");
}

/// The guide in a tab of its own, then that tab loaded again with [`keep_requests`].
fn open_review_tab_recording(
    browser: &headless_chrome::Browser,
    tab: &headless_chrome::Tab,
    repo: &Path,
    first: &str,
) -> std::sync::Arc<headless_chrome::Tab> {
    open_guide(tab, repo);
    until(
        tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    open_in_a_tab(tab);
    let own = opened_tab(browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the guide in a tab of its own",
        Duration::from_secs(30),
        OWN,
    );
    keep_requests(&own, first);
    own.reload(false, None).unwrap();
    until(
        &own,
        "!!window.__sent && !!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the tab again, its requests kept",
        Duration::from_secs(30),
        OWN,
    );
    own
}

/// The POSTs a recording tab made to `route` of the review prefix, as `<status> <body>` each.
fn posts(own: &headless_chrome::Tab, route: &str) -> Vec<String> {
    let js = format!(
        "JSON.stringify((window.__sent || []).filter(function (e) {{ return e.method === 'POST' && e.url.indexOf('api/mdrev-review/{route}?') >= 0; }}).map(function (e) {{ return e.status + ' ' + e.body; }}))"
    );
    serde_json::from_str(eval(own, &js).as_str().unwrap_or("[]")).unwrap()
}

/// What the tab's own prefix answers for `route` of its document.
fn ask_from_the_tab(own: &headless_chrome::Tab, route: &str) -> serde_json::Value {
    let js = format!(
        "(async function(){{ var d = document.querySelector('#detachedView > .detached-doc').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); return (await fetch(d.contract + '/{route}?' + q)).text(); }})()"
    );
    serde_json::from_str(eval(own, &js).as_str().unwrap_or("null")).unwrap()
}

/// mdrev 1.1.109 (#s1458): the store at the notes' address swapped for another. Here its ref is
/// removed and a second machine pushes a note of its own, a history that does not hold what this
/// machine saw. The tab says nothing is sent and asks the reader; their press is `review/fetch`
/// with the tip they were shown, the monitor hands it to mdrev-cli, and the other store's note
/// comes.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_detached_tab_takes_the_reader_s_yes_to_a_swapped_store() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-swapped-store");
    let store = base.join("store.git");
    let tip = || git_out(&store, &["rev-parse", "refs/notes/mdrev-review"]);

    file_shared_note(&repo, &state, "Kept in the first store.");
    review_cli(&repo, &state, true, &["review", "push"], "");
    let seen = tip();

    git_out(&store, &["update-ref", "-d", "refs/notes/mdrev-review"]);
    let other = base.join("other-checkout");
    git_out(
        &base,
        &[
            "clone",
            "-q",
            &repo.display().to_string(),
            &other.display().to_string(),
        ],
    );
    git_out(&other, &["config", "user.email", "bob@example.com"]);
    git_out(&other, &["config", "user.name", "Bob"]);
    let other_state = base.join("other-state");
    std::fs::create_dir_all(&other_state).unwrap();
    std::fs::write(other_state.join("token"), "b0".repeat(32)).unwrap();
    let ask = [
        "review",
        "pair",
        "--email",
        "bob@example.com",
        "--name",
        "Bob",
    ];
    review_cli(&other, &other_state, false, &ask, "");
    review_cli(
        &other,
        &other_state,
        true,
        &["review", "pair", "--confirm"],
        "",
    );
    let theirs = file_shared_note(&other, &other_state, "From the other store.");
    review_cli(&other, &other_state, true, &["review", "push"], "");
    let there = tip();
    assert_ne!(seen, there, "another history at the same address");

    let m = Monitor::spawn_with(
        Kind::V1,
        4601,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    let own = open_review_tab_recording(&browser, &tab, &repo, "");
    until(
        &own,
        "!!document.querySelector('.ann-other-store')",
        "the bar saying this is not the store last seen",
        Duration::from_secs(30),
        OWN,
    );
    let marker = format!(".ann-marker[data-id=\"{theirs}\"], .ann-marker[data-ids~=\"{theirs}\"]");
    let marked = format!("!!document.querySelector('{marker}')");
    assert_eq!(eval(&own, &marked), false, "nothing taken from it yet");
    harness::click_when_settled(&own, ".ann-other-store", "the bar's word to hold still");
    harness::click_when_settled(
        &own,
        ".ann-ask-store .ann-composer-row button:not(.primary)",
        "the question, with its yes",
    );
    until(
        &own,
        &format!("{marked} && !document.querySelector('.ann-other-store') && !document.querySelector('.ann-ask-store')"),
        "the other store's note, and nothing left to ask",
        Duration::from_secs(30),
        "JSON.stringify([window.__sent.filter(function (e) { return e.method === 'POST'; }), (document.querySelector('.ann-review') || {}).innerText])",
    );
    let yes = serde_json::json!({ "rightStore": there }).to_string();
    assert!(
        posts(&own, "review/fetch").contains(&format!("200 {yes}")),
        "the press sent the tip shown: {:?}",
        posts(&own, "review/fetch")
    );
    let listed = ask_from_the_tab(&own, "annotations").to_string();
    assert!(listed.contains("From the other store."), "{listed}");
}

/// A world for auto-push (#s1460): the shared-review one, with the checkout's code on a remote (a
/// note on a commit no remote has waits for a press). Everything the store was ever sent is
/// `stored`'s text.
fn auto_push_world(case: &str) -> (PathBuf, Stores, PathBuf, PathBuf) {
    let (base, stores, repo, state) = shared_review_world(case);
    let code = base.join("code.git").display().to_string();
    git_out(&base, &["init", "-q", "--bare", &code]);
    git_out(&repo, &["remote", "add", "origin", &code]);
    git_out(&repo, &["push", "-q", "origin", "HEAD"]);
    (base, stores, repo, state)
}

fn stored(base: &Path) -> String {
    git_out(&base.join("store.git"), &["log", "--all", "-p"])
}

/// mdrev gathers saves for a minute before it sends them: cut to 300 ms by the key mdrev reads. A
/// case that says nothing goes waits [`TWENTY_WINDOWS`].
const SHORT_WINDOW: &str = "localStorage.setItem('mdv-auto-push-gather-ms', '300');";
const TWENTY_WINDOWS: Duration = Duration::from_secs(6);

/// Until the store holds `words`, or a panic with the page's own pushes.
fn until_stored(base: &Path, own: &headless_chrome::Tab, words: &str) {
    let t0 = std::time::Instant::now();
    while !stored(base).contains(words) {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "{words:?} never went to the store; the page's pushes: {:?}, its switch: {:?}",
            posts(own, "review/push"),
            posts(own, "review/auto-push")
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Until the bar offers Push for `n` records: the count, whatever the viewer says after it (what
/// waits, in a later release).
fn push_offered(tab: &headless_chrome::Tab, n: u8) {
    until(
        tab,
        &format!("/ {n}( |$)/.test((document.querySelector('.ann-review-pill button.primary') || {{}}).textContent || '')"),
        "Push offered for what waits",
        Duration::from_secs(30),
        "(document.querySelector('.ann-review') || {}).innerText",
    );
}

/// Until the open push list's switch reads as its reader set it.
fn auto_push_ticked(tab: &headless_chrome::Tab, on: bool) {
    until(
        tab,
        &format!("(document.querySelector('.ann-push-auto input') || {{}}).checked === {on} && !document.querySelector('.ann-push-auto input').disabled"),
        "the switch in the push list, as its reader set it",
        Duration::from_secs(20),
        "(document.querySelector('.ann-review') || {}).innerText",
    );
}

fn close_the_push_list(tab: &headless_chrome::Tab) {
    harness::click_when_settled(
        tab,
        ".ann-push-panel .ann-composer-row button:not(.primary)",
        "the push list's cancel",
    );
}

/// #s1460: mdrev's auto-push in the document's own tab. Nothing goes by itself until its reader
/// turns it on in the push list; then their note goes without a press, and one they took out of the
/// list stays. Turned off again, the next note waits for Push.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_detached_tab_sends_by_itself_only_while_its_reader_has_auto_push_on() {
    let _serial = serial();
    let (base, stores, repo, state) = auto_push_world("mdrev-auto-push");
    let goes = file_shared_note(&repo, &state, "Goes by itself.");
    let stays = file_shared_note(&repo, &state, "Taken out of the list.");

    let m = Monitor::spawn_with(
        Kind::V1,
        4602,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    let own = open_review_tab_recording(&browser, &tab, &repo, SHORT_WINDOW);

    // Off, as everyone starts: many windows pass and nothing goes.
    push_offered(&own, 2);
    let status = ask_from_the_tab(&own, "review");
    assert_eq!(status["autoPush"]["on"], false, "{status}");
    std::thread::sleep(TWENTY_WINDOWS);
    assert_eq!(posts(&own, "review/push"), Vec::<String>::new());
    assert!(!stored(&base).contains("Goes by itself."));

    // The reader takes one note out of the list, then turns the switch on.
    harness::click_when_settled(&own, ".ann-review-pill button.primary", "Push");
    auto_push_ticked(&own, false);
    harness::click_when_settled(
        &own,
        ".ann-push-tick input[aria-label=\"Taken out of the list.\"]",
        "the second note's tick",
    );
    until(
        &own,
        &format!("window.__sent.some(function (e) {{ return e.status === 200 && e.url.indexOf('/review/auto-push?') >= 0 && e.body.indexOf('\"unticked\":[\"{stays}\"]') >= 0; }})"),
        "what the list took out, held",
        Duration::from_secs(20),
        "JSON.stringify(window.__sent.filter(function (e) { return e.method === 'POST'; }))",
    );
    harness::click_when_settled(&own, ".ann-push-auto input", "the switch");
    auto_push_ticked(&own, true);
    assert!(
        posts(&own, "review/auto-push").contains(&r#"200 {"on":true}"#.to_string()),
        "{:?}",
        posts(&own, "review/auto-push")
    );
    let status = ask_from_the_tab(&own, "review");
    assert_eq!(
        status["autoPush"],
        serde_json::json!({ "on": true, "ids": [goes], "held": [{ "id": stays, "why": "unticked" }] }),
        "{status}"
    );
    close_the_push_list(&own);

    // The first note goes with no press, the second stays, and the bar says that it is on.
    until_stored(&base, &own, "Goes by itself.");
    push_offered(&own, 1);
    until(
        &own,
        "!!document.querySelector('.ann-review-auto')",
        "the bar's word that auto-push is on",
        Duration::from_secs(20),
        "(document.querySelector('.ann-review') || {}).innerText",
    );
    let sent = serde_json::json!({ "ids": [goes], "auto": true });
    let pushes: Vec<serde_json::Value> = posts(&own, "review/push")
        .iter()
        .map(|p| serde_json::from_str(p.strip_prefix("200 ").unwrap_or(p)).unwrap())
        .collect();
    assert_eq!(pushes, [sent]);
    std::thread::sleep(TWENTY_WINDOWS);
    assert!(!stored(&base).contains("Taken out of the list."));

    // Off again, from the bar, and the next note waits for Push.
    harness::click_when_settled(&own, ".ann-review-auto", "the bar's way to the switch");
    auto_push_ticked(&own, true);
    harness::click_when_settled(&own, ".ann-push-auto input", "the switch");
    auto_push_ticked(&own, false);
    close_the_push_list(&own);
    file_shared_note(&repo, &state, "After it was turned off.");
    own.reload(false, None).unwrap();
    push_offered(&own, 2);
    std::thread::sleep(TWENTY_WINDOWS);
    assert_eq!(posts(&own, "review/push"), Vec::<String>::new());
    assert!(!stored(&base).contains("After it was turned off."));
    assert_eq!(
        eval(&own, "!!document.querySelector('.ann-review-auto')"),
        false,
        "and the bar has no word of it"
    );
}

/// #s1460: the pane sends nothing by itself, though its reader turned auto-push on (here in a
/// terminal) and their note waits to go. The same note then goes from the document's own tab, whose
/// switch reads as on.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_pane_sends_nothing_by_itself_though_auto_push_is_on() {
    let _serial = serial();
    let (base, stores, repo, state) = auto_push_world("mdrev-auto-push-pane");
    review_cli(&repo, &state, true, &["review", "auto-push", "--on"], "");
    file_shared_note(&repo, &state, "Waits for the tab.");

    let m = Monitor::spawn_with(
        Kind::V1,
        4603,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    eval(&tab, &format!("{SHORT_WINDOW} 'ok'"));
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    std::thread::sleep(TWENTY_WINDOWS);
    let sent = stored(&base);
    assert!(!sent.contains("Waits for the tab."), "{sent}");
    assert_eq!(
        eval(
            &tab,
            "!!document.querySelector('#previewBody .ann-review-pill, #previewBody .ann-push-auto')"
        ),
        false,
        "the pane has no Push and no switch"
    );

    let own = open_review_tab_recording(&browser, &tab, &repo, SHORT_WINDOW);
    until_stored(&base, &own, "Waits for the tab.");
    until(
        &own,
        "!!document.querySelector('.ann-review-auto')",
        "the bar's word that auto-push is on",
        Duration::from_secs(20),
        "(document.querySelector('.ann-review') || {}).innerText",
    );
}

/// #s1492: auto-push in the phone's review sheet, which mounts the document on the tab's prefix. The
/// switch is off at first; turned on, the reader's note goes without a press. The timer is the open
/// sheet's: a note filed after it closed stays, also when the sheet is opened and closed again before
/// the note was due, and goes once the sheet is left open. The second opening is what tells: mdrev
/// left running in a closed sheet reads no new notes, but sends the one it was about to.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_sends_by_itself_only_while_it_is_open() {
    let _serial = serial();
    let (base, stores, repo, state) = auto_push_world("mdrev-auto-push-sheet");
    let first = file_shared_note(&repo, &state, "Goes from the open sheet.");

    let m = Monitor::spawn_with(
        Kind::V1,
        4604,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 390, 844);
    keep_requests(&tab, SHORT_WINDOW);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    let open_the_sheet = || {
        assert_eq!(eval(&tab, PRESS_REVIEW).as_str(), Some("more"));
        until(
            &tab,
            "!!document.querySelector('.review-sheet .mdrev-host h1')",
            "the review sheet, its document drawn",
            Duration::from_secs(30),
            "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
        );
    };
    // Until the sheet has sent each of `notes` by itself, one at a time, and nothing else.
    let sent_by_itself = |notes: &[&str]| {
        let want: Vec<_> = notes.iter().map(|id| (200, [id], true)).collect();
        let want = serde_json::to_string(&want).unwrap();
        until(
            &tab,
            &format!("JSON.stringify(window.__sent.filter(function (e) {{ return e.method === 'POST' && e.url.indexOf('api/mdrev-review/review/push?') >= 0; }}).map(function (e) {{ var b = JSON.parse(e.body); return [e.status, b.ids, b.auto]; }})) === {want:?}"),
            "the sheet's own pushes, answered",
            Duration::from_secs(10),
            "JSON.stringify(window.__sent.filter(function (e) { return e.method === 'POST'; }))",
        );
    };

    open_the_sheet();
    push_offered(&tab, 1);
    harness::click_when_settled(&tab, ".ann-review-pill button.primary", "Push");
    auto_push_ticked(&tab, false);
    assert!(!stored(&base).contains("Goes from the open sheet."));
    harness::click_when_settled(&tab, ".ann-push-auto input", "the switch");
    auto_push_ticked(&tab, true);
    close_the_push_list(&tab);
    until_stored(&base, &tab, "Goes from the open sheet.");
    sent_by_itself(&[&first]);

    harness::click_when_settled(
        &tab,
        ".review-sheet [data-review-close]",
        "the sheet's close",
    );
    until(
        &tab,
        "!document.querySelector('.review-sheet') && !!document.querySelector('#previewBody .mdrev-host h1')",
        "the sheet gone and the document in the pane",
        Duration::from_secs(10),
        PANE,
    );

    // The note is due `gather` after the sheet has read it, so the sheet is closed by the same script
    // that sees Push count it.
    let second = file_shared_note(&repo, &state, "Waits for the sheet.");
    let gather = Duration::from_secs(3);
    eval(
        &tab,
        &format!(
            "localStorage.setItem('mdv-auto-push-gather-ms', '{}'); 1",
            gather.as_millis()
        ),
    );
    open_the_sheet();
    until(
        &tab,
        "(function(){ if (!/ 1( |$)/.test((document.querySelector('.ann-review-pill button.primary') || {}).textContent || '')) return false; document.querySelector('.review-sheet [data-review-close]').click(); return !document.querySelector('.review-sheet'); })()",
        "Push offered for the second note, and the sheet closed",
        Duration::from_secs(30),
        "(document.querySelector('.ann-review') || {}).innerText",
    );
    // Left running in a closed sheet, mdrev has the note in the store 5 s after the close.
    std::thread::sleep(3 * gather);
    let pushes = posts(&tab, "review/push");
    assert_eq!(
        pushes.len(),
        1,
        "nothing goes from a closed sheet: {pushes:?}"
    );
    assert!(!stored(&base).contains("Waits for the sheet."));

    // The sheet left open, the same note goes.
    open_the_sheet();
    until_stored(&base, &tab, "Waits for the sheet.");
    sent_by_itself(&[&first, &second]);
}

/// #s185 (mdrev 1.1.57): mdrev-cli run with no terminal is taken for an AGENT, and an agent's close
/// of a note its person has replied to since it last listed it is refused (exit 1), so it acts on
/// those words first. The monitor runs mdrev-cli with no terminal for the READER, who closes a note
/// they see whole in the pane, so the host passes `--force` (the embedding guide's notes table).
/// Here the pane files a note and lists it, the person replies (a viewer's reply: the key in the
/// case's own mdrev state directory), and the pane's resolve still closes it.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_reader_closes_a_note_the_person_has_answered() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-reader-close");
    let state = base.join("mdrev-state");
    std::fs::create_dir_all(&state).unwrap();
    let key = "5e5510a1c0ffee00000000000000000000000000000000000000000000000185";
    std::fs::write(state.join("token"), key).unwrap();
    let m = Monitor::spawn_with(
        Kind::V1,
        3099,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // The pane's own routes, with its own document stamp: what its guest calls.
    let route = |method: &str, tail: &str, body: &str| {
        let js = format!(
            "(async function(){{ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var o = {{method: {method:?}, headers: {{'Content-Type': 'application/json'}}}}; if ({body:?}) o.body = {body:?}; var r = await fetch(d.contract + '/annotations' + {tail:?} + '?' + q, o); return JSON.stringify([r.status, await r.text()]); }})()"
        );
        let v: serde_json::Value =
            serde_json::from_str(eval(&tab, &js).as_str().unwrap_or("[0,\"\"]")).unwrap();
        (
            v[0].as_u64().unwrap_or(0),
            v[1].as_str().unwrap_or("").to_string(),
        )
    };
    let (code, filed) = route(
        "POST",
        "",
        r#"{"body":"tighten this","anchor":{"exact":"bold"}}"#,
    );
    assert_eq!(code, 201, "the pane files a note: {filed}");
    let id = serde_json::from_str::<serde_json::Value>(&filed).unwrap()["id"]
        .as_str()
        .expect("the note's id")
        .to_string();
    let (code, listed) = route("GET", "", "");
    assert!(
        code == 200 && listed.contains(&id),
        "the pane lists it: {code} {listed}"
    );
    // The person's reply: a viewer's, with the key.
    let out = mdrev_cli()
        .args(["notes", "reply", &id, "--body", "keep the link", "--viewer"])
        .args(["--root", &repo.display().to_string()])
        .env("MDREV_STATE_DIR", &state)
        .env("MDREV_VIEWER_KEY", key)
        .output()
        .expect("mdrev-cli runs");
    assert!(
        out.status.success(),
        "the person replies: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let (code, closed) = route(
        "PATCH",
        &format!("/{id}"),
        r#"{"status":"resolved","resolvedBy":{"note":"done"}}"#,
    );
    assert_eq!(
        code, 200,
        "the reader's close is theirs, so it is not refused as an agent's: {closed}"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&closed).unwrap()["status"],
        "resolved",
        "{closed}"
    );
}

/// #s558: `snapshot` answers the text a note was taken on, and nothing else of the repository. The
/// pane files a note through the pinned mdrev-cli, which makes the note's blob from the document's
/// text; the listing names that blob and `snapshot` reads it, and still does once the document has
/// moved on (the source the viewer places an older note from). The document's other revision,
/// another file's blob and a commit, none named by a note, answer 404. The route used to read any
/// object of the checkout by any id of four or more hex digits.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_pane_reads_the_snapshot_a_note_names_and_nothing_else() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-snapshot");
    let m = Monitor::spawn_with(Kind::V1, 3139, &base, Some(&stores), true, &[]);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // The pane's own routes, with its own document stamp: what its guest calls.
    let route = |method: &str, tail: &str, extra: &str, body: &str| {
        let js = format!(
            "(async function(){{ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap) + {extra:?}; var o = {{method: {method:?}, headers: {{'Content-Type': 'application/json'}}}}; if ({body:?}) o.body = {body:?}; var r = await fetch(d.contract + {tail:?} + '?' + q, o); return JSON.stringify([r.status, await r.text()]); }})()"
        );
        let v: serde_json::Value =
            serde_json::from_str(eval(&tab, &js).as_str().unwrap_or("[0,\"\"]")).unwrap();
        (
            v[0].as_u64().unwrap_or(0),
            v[1].as_str().unwrap_or("").to_string(),
        )
    };
    let git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let (code, filed) = route(
        "POST",
        "/annotations",
        "",
        r#"{"body":"tighten this","anchor":{"exact":"bold"}}"#,
    );
    assert_eq!(code, 201, "the pane files a note: {filed}");
    let id = serde_json::from_str::<serde_json::Value>(&filed).unwrap()["id"]
        .as_str()
        .expect("the note's id")
        .to_string();
    let (code, listed) = route("GET", "/annotations", "", "");
    assert_eq!(code, 200, "the pane lists its notes: {listed}");
    let records: Vec<serde_json::Value> = serde_json::from_str(&listed).unwrap();
    let blob = records
        .iter()
        .find(|r| r["id"] == id.as_str())
        .and_then(|r| r["blob"].as_str())
        .unwrap_or_else(|| panic!("the note names a blob: {listed}"))
        .to_string();
    assert_eq!(
        blob,
        git(&["rev-parse", "HEAD:docs/guide.md"]),
        "the blob is the guide's own text"
    );
    let unnamed = [
        (
            "the guide's other revision",
            git(&["rev-parse", "HEAD~1:docs/guide.md"]),
        ),
        (
            "another file's blob",
            git(&["rev-parse", "HEAD:docs/other.md"]),
        ),
        ("a commit", git(&["rev-parse", "HEAD"])),
    ];
    let snapshot = |id: &str| route("GET", "/snapshot", &format!("&blob={id}"), "");

    let (code, text) = snapshot(&blob);
    assert!(
        code == 200 && text.contains("Some **bold** prose"),
        "the text the note was taken on: {code} {text}"
    );
    // The document moves on; the note's text is still there to place it from, and a listing taken
    // after the move still names it.
    std::fs::write(repo.join("docs/guide.md"), "# The guide, rewritten\n").unwrap();
    git(&["commit", "-qam", "third"]);
    let (code, listed) = route("GET", "/annotations", "", "");
    assert!(
        code == 200 && listed.contains(&blob),
        "the note still names its blob: {code} {listed}"
    );
    let (code, text) = snapshot(&blob);
    assert!(
        code == 200 && text.contains("Some **bold** prose"),
        "after the document moved on: {code} {text}"
    );
    for (what, id) in &unnamed {
        let (code, text) = snapshot(id);
        assert!(
            code == 404 && text.contains("no such blob"),
            "{what} is not offered: {code} {text}"
        );
    }
}

/// #s231 (mdrev 1.1.61, Hong's choice on mdviewer #s235): on a machine joined to a team's mdrev
/// service, in a repository registered there, the pane's reader files, edits and deletes their own
/// note, because the pane carries mdrev's NOTES key, which the monitor makes in mdrev's state
/// directory (0600) when none is there. A keyless pane was refused every new note there as an
/// agent's (B10, #s230). Nothing shared answers in the pane: Share and the review routes 404, a
/// thread id is turned away, and the listing carries no thread. The join is the monitor's own HOME
/// (the harness gives each monitor one) holding `.config/mdrev/service` with a URL nothing listens
/// on, and a fresh repository list in the case's state directory, so mdrev-cli never needs to ask.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn on_a_machine_joined_to_an_mdrev_service_the_pane_writes_its_readers_own_notes() {
    use std::os::unix::fs::PermissionsExt as _;
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-notes-key");
    let ok = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args([
            "remote",
            "add",
            "origin",
            "https://example.test/team/guide.git",
        ])
        .status()
        .unwrap()
        .success();
    assert!(ok, "git remote add");
    let url = "http://127.0.0.1:9/no-service";
    let joined = base.join("home/.config/mdrev");
    std::fs::create_dir_all(&joined).unwrap();
    std::fs::write(
        joined.join("service"),
        format!(r#"{{"url":"{url}","token":"t-stub","device":"d-stub","person":"p-stub"}}"#),
    )
    .unwrap();
    let state = base.join("mdrev-state");
    std::fs::create_dir_all(state.join("service")).unwrap();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    std::fs::write(
        state.join("service/repos.json"),
        format!(
            r#"{{"at":{now_ms},"url":"{url}","repos":[{{"id":7,"path":"team/guide","hosts":["example.test"]}}]}}"#
        ),
    )
    .unwrap();
    let m = Monitor::spawn_with(
        Kind::V1,
        3207,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // The pane's own routes, with its own document stamp: what its guest calls.
    let route = |method: &str, tail: &str, body: &str| {
        let js = format!(
            "(async function(){{ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var o = {{method: {method:?}, headers: {{'Content-Type': 'application/json'}}}}; if ({body:?}) o.body = {body:?}; var r = await fetch(d.contract + {tail:?} + '?' + q, o); return JSON.stringify([r.status, await r.text()]); }})()"
        );
        let v: serde_json::Value =
            serde_json::from_str(eval(&tab, &js).as_str().unwrap_or("[0,\"\"]")).unwrap();
        (
            v[0].as_u64().unwrap_or(0),
            v[1].as_str().unwrap_or("").to_string(),
        )
    };

    let (code, filed) = route(
        "POST",
        "/annotations",
        r#"{"body":"tighten this","anchor":{"exact":"bold"}}"#,
    );
    assert_eq!(
        code, 201,
        "the pane files the reader's note in service mode: {filed}"
    );
    let id = serde_json::from_str::<serde_json::Value>(&filed).unwrap()["id"]
        .as_str()
        .expect("the note's id")
        .to_string();
    let made = state.join("notes-token");
    let key = std::fs::read_to_string(&made).expect("the monitor made the notes key");
    assert!(
        key.len() == 65
            && key.ends_with('\n')
            && key[..64]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "64 lowercase hex characters and a newline"
    );
    assert_eq!(
        std::fs::metadata(&made).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let (code, listed) = route("GET", "/annotations", "");
    assert!(
        code == 200 && listed.contains(&id) && !listed.contains("shr-"),
        "the pane lists the note and no thread: {code} {listed}"
    );
    let (code, edited) = route(
        "PATCH",
        &format!("/annotations/{id}"),
        r#"{"body":"tighter"}"#,
    );
    assert_eq!(code, 200, "the reader edits their own note: {edited}");
    let (code, gone) = route("DELETE", &format!("/annotations/{id}"), "");
    assert_eq!(code, 204, "the reader deletes their own note: {gone}");

    for (method, tail, body) in [
        ("GET", "/review", ""),
        (
            "POST",
            &format!("/annotations/{id}/share") as &str,
            r#"{"edits":{}}"#,
        ),
        ("PATCH", "/annotations/shr-1", r#"{"body":"x"}"#),
        ("POST", "/annotations/shr-1/hide", r#"{"hidden":true}"#),
    ] {
        let (code, said) = route(method, tail, body);
        assert_eq!(code, 404, "{method} {tail} is shared review's: {said}");
    }
}

/// #s49, the owner on 1.360.0: "the layout of mdrev is messed up … I mean the tool bar area", upright
/// and sideways, and sometimes it "could magically fix itself". mdrev's toolbar is a `header.topbar`, and
/// the app shell's phone rules for its OWN top bar were written `#app .topbar` — an id that outranked
/// mdrev's own rules inside the pane (no wrapping, the row spread, the shell's padding). They are
/// scoped to `.workspace>.topbar` now, so the pane's toolbar keeps mdrev's own layout.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_pane_leaves_mdrevs_toolbar_its_own_layout() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-toolbar");
    let m = Monitor::spawn(Kind::V1, 2943, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && !!document.querySelector('#preview .mdrev-host .topbar')",
        "the guide in the pane with mdrev's toolbar",
        Duration::from_secs(30),
        PANE,
    );
    let bar = "(function(){ var t = document.querySelector('#preview .mdrev-host .topbar'), c = getComputedStyle(t); return JSON.stringify({ wrap: c.flexWrap, justify: c.justifyContent }); })()";
    for (w, h) in [(440u32, 956u32), (956, 440)] {
        harness::phone(&tab, w, h);
        until(
            &tab,
            &format!("innerWidth === {w}"),
            "the new size",
            Duration::from_secs(5),
            "innerWidth",
        );
        let seen: serde_json::Value =
            serde_json::from_str(eval(&tab, bar).as_str().unwrap_or("{}")).unwrap();
        assert!(
            seen["wrap"] != "nowrap" && seen["justify"] != "space-between",
            "{w}x{h}: mdrev's toolbar keeps its own layout, none of the shell's top bar rules: {seen}"
        );
    }
}

/// Every rule of the page's own stylesheets that changes something of the document in the pane: each
/// matching rule is emptied, the values it declares are read again, and what differs is its doing. A
/// grid's property on an element that is no grid does nothing, and is left out.
const REACHES_THE_GUEST: &str = r#"(function () {
  var host = document.querySelector('#previewBody .mdrev-host'), out = [], read = 0;
  var pseudo = /::?(before|after|placeholder|selection|marker|backdrop|-webkit-[\w-]+|-moz-[\w-]+)/g;
  var walk = function (rules, file) {
    [].forEach.call(rules, function (r) {
      if (r.cssRules && !r.selectorText) { if (!r.media || matchMedia(r.media.mediaText).matches) walk(r.cssRules, file); return; }
      if (!r.selectorText || !r.style.length) return;
      read += 1;
      var hit; try { hit = [].slice.call(host.querySelectorAll(r.selectorText.replace(pseudo, '')), 0, 60); } catch (e) { return; }
      if (!hit.length) return;
      var props = [].slice.call(r.style), text = r.style.cssText;
      var values = function () { return hit.map(function (e) { var c = getComputedStyle(e); return props.map(function (p) { return /^grid-/.test(p) && !/grid/.test(c.display) ? '' : c.getPropertyValue(p); }); }); };
      var on = values(); r.style.cssText = ''; var off = values(); r.style.cssText = text;
      var changed = props.filter(function (p, k) { return on.some(function (v, i) { return v[k] !== off[i][k]; }); });
      if (changed.length) out.push(file + ' | ' + r.selectorText + ' | ' + changed.join(' '));
    });
  };
  [].forEach.call(document.styleSheets, function (s) {
    var file = s.href ? s.href.split('/').pop().split('?')[0] : (s.ownerNode.id || '');
    if (/^(app-shell|session-list|session-view)\.css$|^planted$/.test(file)) walk(s.cssRules, file);
  });
  return JSON.stringify({ read: read, out: out, inside: host.querySelectorAll('*').length, ground: getComputedStyle(host.querySelector('.app')).backgroundImage });
})()"#;

/// #s1358, the owner's iPad in the dark: the document in the pane lay on a grey-green gradient. mdrev's
/// root is a `.app`, inside the shell's own `#app.app`, and the shell's dark ground for its window,
/// `:root[data-theme="dark"] .app`, outranked mdrev's there, at every width and in every browser. The
/// shell's `.app` is `#app` alone now, and no rule of the page's stylesheets changes anything of the
/// document's.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn no_rule_of_the_page_reaches_the_document_in_the_pane() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-reach");
    let m = Monitor::spawn(Kind::V1, 4144, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1400.0, 900.0);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host .app h1') && !!document.querySelector('#preview .mdrev-host .topbar')",
        "the guide in the pane with mdrev's toolbar",
        Duration::from_secs(30),
        PANE,
    );
    let reaches = || -> serde_json::Value {
        let said = eval(&tab, REACHES_THE_GUEST);
        serde_json::from_str(said.as_str().unwrap_or("{}")).expect("the sweep's answer")
    };
    // The sweep sees a rule that does reach in: one of the shell's own kind, planted and taken out.
    eval(&tab, "(function () { var s = document.createElement('style'); s.id = 'planted'; s.textContent = ':root .app{outline-offset:7px}'; document.head.append(s); return 'ok'; })()");
    assert_eq!(
        reaches()["out"],
        serde_json::json!(["planted | :root .app | outline-offset"]),
        "a planted rule that reaches the guest is the one the sweep names"
    );
    eval(&tab, "document.getElementById('planted').remove(); 'ok'");
    for theme in ["light", "dark"] {
        eval(
            &tab,
            &format!("(function () {{ if ((document.documentElement.dataset.theme === 'dark') !== ('{theme}' === 'dark')) document.getElementById('themeBtn').click(); return 'ok'; }})()"),
        );
        until(
            &tab,
            &format!(
                "(document.documentElement.dataset.theme === 'dark') === ('{theme}' === 'dark')"
            ),
            "the theme (the page names the dark one alone)",
            Duration::from_secs(5),
            "document.documentElement.dataset.theme",
        );
        for (w, h) in [(1400u32, 900u32), (834, 1112), (440, 956)] {
            if w == 440 {
                harness::phone(&tab, w, h);
            } else {
                harness::clear_metrics(&tab);
                harness::resize(&tab, f64::from(w), f64::from(h));
            }
            until(
                &tab,
                &format!("Math.abs(innerWidth - {w}) < 40 && !!document.querySelector('#previewBody .mdrev-host .app h1')"),
                "the document at the new size",
                Duration::from_secs(10),
                "innerWidth",
            );
            let seen = reaches();
            assert!(
                seen["read"].as_u64() > Some(1500) && seen["inside"].as_u64() > Some(40),
                "{theme} {w}x{h}: the sweep reads the page's rules and a whole document: {seen}"
            );
            assert_eq!(
                seen["out"],
                serde_json::json!([]),
                "{theme} {w}x{h}: no rule of the page's changes anything of the document's: {seen}"
            );
            assert_eq!(
                seen["ground"], "none",
                "{theme} {w}x{h}: the document lies on its own ground, no gradient of the window's: {seen}"
            );
        }
    }
}

/// Whether the pane offers its Review control: drawn in the head, or, on a phone held sideways, folded into the
/// head's More menu (#s663), whose button is drawn.
const REVIEW_OFFERED: &str = "(function(){ var b = document.querySelector('.preview-review'); if (!b || b.hidden) return false; if (b.offsetWidth > 0) return true; var m = document.querySelector('#preview .preview-more'); return !!m && m.offsetWidth > 0; })()";

/// Presses the pane's Review control where the reader would find it: in the head (`"head"`), or through the
/// head's More menu and its Review row (`"more"`, #s663).
const PRESS_REVIEW: &str = "(function(){ var b = document.querySelector('.preview-review'); if (b.offsetWidth > 0) { b.click(); return 'head'; } document.querySelector('#preview .preview-more').click(); var r = document.querySelector('#preview .preview-more-menu [data-preview-more=\"review\"]'); if (!r) return 'no review row'; r.click(); return 'more'; })()";

/// #s533: held sideways, the island and the rounded corners leave 62px of each side unsafe. mdrev's
/// toolbar has a grey of its own, and inside the pane's safe-area padding it stopped 62px short of the
/// screen's edge, a strip of the pane's white beside it, where iOS runs a bar's background to the edge
/// and keeps only its controls inside. The pane hands mdrev its edges now (mdrev 1.1.86's
/// `--mdrev-edge-*`): in each place the pane can be held sideways (beside a wide phone's column, as
/// the second column, at the whole screen, and the Review sheet over everything) the bar runs from
/// the pane's edge to its edge, painted, every control in it and the document's heading are inside
/// the safe area, and mdrev reaches the pane's foot. Red on 3e5e27c5, where the bar ended at 870. The
/// monitor holds mdrev's viewer key, since the pane offers Review only where shared review is set up
/// (#s733).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_sideways_phone_runs_mdrevs_toolbar_to_the_screen_s_edge() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-toolbar-edge");
    let m = Monitor::spawn_with(
        Kind::V1,
        3381,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 932, 430);
    harness::safe_area(&tab, harness::SIDEWAYS_INSETS);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && !!document.querySelector('#preview .mdrev-host .topbar')",
        "the guide in the pane with mdrev's toolbar",
        Duration::from_secs(30),
        PANE,
    );
    let (_, right, _, left) = harness::SIDEWAYS_INSETS;
    let measure = |sheet: &str| -> serde_json::Value {
        let js = format!(
            "(function(){{ var box = document.querySelector({sheet:?}); var bar = box && box.querySelector('.mdrev-host .topbar'); if (!bar) return JSON.stringify({{missing: true}}); var p = box.getBoundingClientRect(), r = bar.getBoundingClientRect(); var safeL = Math.max(p.left, {left}), safeR = Math.min(p.right, innerWidth - {right}); var shown = [...bar.querySelectorAll('button, a[href], input, select, summary, [role=button]')].filter(function (e) {{ var q = e.getBoundingClientRect(); return q.width > 0 && q.height > 0 && getComputedStyle(e).visibility !== 'hidden'; }}); var outside = shown.map(function (e) {{ var q = e.getBoundingClientRect(); return {{ label: e.getAttribute('aria-label') || e.textContent.trim().slice(0, 20), left: Math.round(q.left), right: Math.round(q.right) }}; }}).filter(function (c) {{ return c.left < safeL - 0.5 || c.right > safeR + 0.5; }}); var h = box.querySelector('.mdrev-host h1').getBoundingClientRect(); var host = box.querySelector('.mdrev-host').getBoundingClientRect(); return JSON.stringify({{ pane: [Math.round(p.left), Math.round(p.right), Math.round(p.bottom)], bar: [Math.round(r.left), Math.round(r.right)], paint: getComputedStyle(bar).backgroundColor, controls: shown.length, outside: outside, heading: [Math.round(h.left), Math.round(h.right)], safe: [Math.round(safeL), Math.round(safeR)], foot: Math.round(host.bottom) }}); }})()"
        );
        serde_json::from_str(eval(&tab, &js).as_str().unwrap_or("{}")).unwrap()
    };
    // The measure is read again until it holds or 5 s pass: mdrev lays itself out from a resize
    // observer, so a frame after the pane's box has moved it may still be laid out for the old one.
    let check = |place: &str, sheet: &str| {
        let n = |v: &serde_json::Value| v.as_i64().unwrap_or(i64::MIN);
        let holds = |seen: &serde_json::Value| {
            let (pane, bar, safe) = (&seen["pane"], &seen["bar"], &seen["safe"]);
            n(&bar[0]) <= n(&pane[0]) + 1
                && n(&bar[1]) >= n(&pane[1]) - 1
                && seen["paint"].is_string()
                && seen["paint"] != "rgba(0, 0, 0, 0)"
                && n(&seen["controls"]) > 0
                && seen["outside"].as_array().is_some_and(|o| o.is_empty())
                && n(&seen["heading"][0]) >= n(&safe[0])
                && n(&seen["heading"][1]) <= n(&safe[1])
                && n(&seen["foot"]) >= n(&pane[2]) - 1
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut seen = measure(sheet);
        while !holds(&seen) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
            seen = measure(sheet);
        }
        let seen = &seen;
        let (pane, bar, safe) = (&seen["pane"], &seen["bar"], &seen["safe"]);
        assert!(
            n(&bar[0]) <= n(&pane[0]) + 1 && n(&bar[1]) >= n(&pane[1]) - 1,
            "{place}: mdrev's toolbar runs from the pane's edge to its edge: {seen}"
        );
        assert!(
            seen["paint"] != "rgba(0, 0, 0, 0)" && seen["paint"].is_string(),
            "{place}: and paints its own background there: {seen}"
        );
        assert!(
            n(&seen["controls"]) > 0 && seen["outside"].as_array().is_some_and(|o| o.is_empty()),
            "{place}: every control in it is inside the safe area: {seen}"
        );
        assert!(
            n(&seen["heading"][0]) >= n(&safe[0]) && n(&seen["heading"][1]) <= n(&safe[1]),
            "{place}: so is the document's text: {seen}"
        );
        assert!(
            n(&seen["foot"]) >= n(&pane[2]) - 1,
            "{place}: mdrev reaches the pane's foot, keeping its own text clear of it: {seen}"
        );
    };
    let pane_at = |what: &str, cond: &str| {
        until(
            &tab,
            &format!("(function(){{ var p = document.getElementById('preview').getBoundingClientRect(); return {cond}; }})()"),
            what,
            Duration::from_secs(10),
            "JSON.stringify(document.getElementById('preview').getBoundingClientRect())",
        );
    };
    pane_at(
        "the pane beside the wide phone's column, at the screen's right",
        "Math.round(p.right) === innerWidth && p.left > innerWidth / 4",
    );
    check("beside the column", "#preview");
    eval(
        &tab,
        "document.getElementById('drawerHandle').click(); 'ok'",
    );
    pane_at(
        "the pane as the second column, the list hidden",
        "document.getElementById('app').classList.contains('phone-column-off') && Math.abs(p.left - innerWidth / 2) <= 2",
    );
    check("the second column", "#preview");
    eval(
        &tab,
        "document.querySelector('#preview .preview-expand').click(); 'ok'",
    );
    pane_at(
        "the pane at the whole screen",
        "Math.round(p.left) === 0 && Math.round(p.right) === innerWidth",
    );
    check("the whole screen", "#preview");
    until(
        &tab,
        REVIEW_OFFERED,
        "the pane's Review control",
        Duration::from_secs(10),
        PANE,
    );
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "held sideways, Review is in the head's More menu (#s663)"
    );
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .mdrev-host .topbar')",
        "the Review sheet with mdrev's toolbar",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    check("the Review sheet", ".review-sheet");
    // #s663's review: closed by Escape with the focus inside it, the sheet gives the focus back to
    // More, where the head folds Review held sideways (upright it goes back to Review, as the iPad
    // case below holds), never to a control the head does not draw.
    eval(&tab, "(function(){ var h = document.querySelector('.review-sheet .mdrev-host h1'); h.tabIndex = -1; h.focus(); return 'ok'; })()");
    until(
        &tab,
        "!!(document.activeElement && document.activeElement.closest('.review-sheet .mdrev-host'))",
        "the focus inside the review sheet",
        Duration::from_secs(5),
        "(document.activeElement || {}).className || (document.activeElement || {}).tagName",
    );
    tab.press_key("Escape").unwrap();
    until(
        &tab,
        "!document.querySelector('.review-sheet') && (document.activeElement || {}).classList?.contains('preview-more')",
        "the sheet gone by Escape and the focus back on More",
        Duration::from_secs(10),
        "(document.activeElement || {}).className || (document.activeElement || {}).tagName",
    );
}

/// #s627: on a phone held upright, the review sheet keeps a note started low on the screen above
/// the keyboard, as the native app's sheet does at a desktop's width (that case's later steps).
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_keeps_a_note_above_the_keyboard() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-sheet-keyboard");
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        3346,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "on a phone, Review is a row of the head's More menu (#s735)"
    );
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p')",
        "the review sheet, its document drawn",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    a_note_stays_above_the_keyboard(&tab, true, None);
}

/// #s627: in a host's pane under the host's bar (the kit's session view in a page of its own), the
/// review sheet's foot meets the keyboard's top too: the sheet is drawn inside the pane, whose top is
/// the bar's height below the window's, so the foot is measured from there. Red on ec596bb1, which
/// measured from the window's top and left the foot the bar's height under the keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_in_a_host_s_pane_keeps_a_note_above_the_keyboard() {
    host_review_sheet_keeps_a_note_above_the_keyboard(HostSheet {
        name: "mdrev-sheet-keyboard-host",
        port: 3347,
        size: (402, 874),
        page: "",
        expand: false,
        sheet_top: 40,
        after_open: None,
        while_typing: None,
    });
}

/// #s627's review of 799df8f4: a host page that scrolls the pane with it, scrolled past the pane's
/// top (here 60px above the window's). The sheet is drawn in the view's box, from there, so its foot
/// is measured from the view's own top, above the window's. Red on 799df8f4, which read that top from
/// `--pane-y`, a gap clamped at 0, and left the foot 60px above the keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_in_a_host_page_scrolled_past_the_pane_keeps_a_note_above_the_keyboard() {
    host_review_sheet_keeps_a_note_above_the_keyboard(HostSheet {
        name: "mdrev-sheet-keyboard-host-scrolled",
        port: 3348,
        size: (402, 874),
        page: "(function(){ document.body.style.height = '2000px'; var p = document.getElementById('hostPane'); p.style.position = 'absolute'; p.style.top = '40px'; p.style.bottom = 'auto'; p.style.height = innerHeight + 'px'; scrollTo(0, 100); return true; })()",
        expand: false,
        sheet_top: -60,
        after_open: None,
        while_typing: None,
    });
}

/// #s627's review of 2d15a5b6: a host whose bar grows while the sheet is open, so the pane, the view
/// and the sheet move 30px down with no scroll and no viewport event. The view's top is read again
/// as the reader starts typing. Red on 2d15a5b6, which kept the top it read as the sheet opened and
/// left the foot 30px under the keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_in_a_host_that_moves_its_pane_keeps_a_note_above_the_keyboard() {
    host_review_sheet_keeps_a_note_above_the_keyboard(HostSheet {
        name: "mdrev-sheet-keyboard-host-moved",
        port: 3350,
        size: (402, 874),
        page: "",
        expand: false,
        sheet_top: 40,
        after_open: Some((
            "(function(){ document.querySelector('.host-bar').style.height = '70px'; document.getElementById('hostPane').style.top = '70px'; return true; })()",
            70,
        )),
        while_typing: None,
    });
}

/// #s627's review of 24854d37: a host whose bar grows while the reader types, so the view moves 30px
/// down with no scroll and no viewport event, and the next viewport event refits the sheet. The view's
/// place in the page's layout is read again at each fit, so the host's move counts and iOS's lift does
/// not. Red on 24854d37, which held the view's top as it rested and left the foot 30px under the
/// keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_in_a_host_that_moves_its_pane_while_the_reader_types_keeps_the_note_above_the_keyboard(
) {
    host_review_sheet_keeps_a_note_above_the_keyboard(HostSheet {
        name: "mdrev-sheet-keyboard-host-moved-typing",
        port: 3351,
        size: (402, 874),
        page: "",
        expand: false,
        sheet_top: 40,
        after_open: None,
        while_typing: Some((
            "(function(){ document.querySelector('.host-bar').style.height = '70px'; document.getElementById('hostPane').style.top = '70px'; return true; })()",
            30,
        )),
    });
}

/// #s627's review of 799df8f4: a phone held sideways in a host's pane, the pane expanded (⤢). There
/// the view contains only its inline size, so the sheet is placed in the window, over the host's bar,
/// whatever class the view wears. Red on 799df8f4, which took the view's `pl-boxed` for its box and
/// put the foot the bar's height above the keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_held_sideways_reviews_in_a_host_s_expanded_pane_with_a_note_above_the_keyboard() {
    host_review_sheet_keeps_a_note_above_the_keyboard(HostSheet {
        name: "mdrev-sheet-keyboard-host-sideways",
        port: 3349,
        size: (874, 402),
        page: "",
        expand: true,
        sheet_top: 0,
        after_open: None,
        while_typing: None,
    });
}

/// One host page case of #s627: a phone of `size` in the session-view host page (the host's 40px bar
/// over its pane).
struct HostSheet<'a> {
    name: &'a str,
    port: u16,
    size: (u32, u32),
    /// Run on the host's page once the view is in its pane ("" for nothing).
    page: &'a str,
    /// The pane expanded (⤢) before the Review sheet opens.
    expand: bool,
    /// Where the Review sheet is drawn from once it opens.
    sheet_top: i64,
    /// A script run on the host's page with the sheet open, and the top the sheet is then drawn from.
    after_open: Option<(&'a str, i64)>,
    /// A script run on the host's page with the keyboard up and the note in view, and how far it
    /// moves the sheet's top.
    while_typing: Option<(&'a str, i64)>,
}

/// The host page's half of the #s627 cases (`HostSheet`): the guide opened in the pane, its Review
/// sheet, then a note low in it with the keyboard up. Held sideways the part left above the keyboard
/// is shorter than the note's card, so only the field is asked to show there.
fn host_review_sheet_keeps_a_note_above_the_keyboard(case: HostSheet) {
    let HostSheet {
        name,
        port,
        size: (width, height),
        page,
        expand,
        sheet_top,
        after_open,
        ..
    } = case;
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world(name);
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        port,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, width, height);
    m.pair(&tab);
    harness::open_host_page(
        &tab,
        &m,
        &format!("session={SID}&mdrev={}", harness::mdrev_pin()),
    );
    until(
        &tab,
        "!!document.querySelector('[data-reference-path]') && !!document.querySelector('.host-pane #sessionView.pl-boxed')",
        "the session in the host's pane, boxed under the host's bar",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    eval(
        &tab,
        "Object.defineProperty(Navigator.prototype, 'languages', { configurable: true, get: () => ['en-US'] }); 'ok'",
    );
    if !page.is_empty() {
        eval(&tab, page);
    }
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    if expand {
        eval(
            &tab,
            "document.querySelector('#preview .preview-expand').click(); 'ok'",
        );
        until(
            &tab,
            "document.getElementById('sessionView').classList.contains('preview-full') && !/\\blayout\\b/.test(getComputedStyle(document.getElementById('sessionView')).contain)",
            "the pane expanded, the view containing its inline size alone",
            Duration::from_secs(10),
            "document.getElementById('sessionView').className + ' | ' + getComputedStyle(document.getElementById('sessionView')).contain",
        );
    }
    let pressed = eval(&tab, PRESS_REVIEW);
    assert!(
        matches!(pressed.as_str(), Some("head" | "more")),
        "the pane's Review control pressed, in the head or through More (#s663): {pressed}"
    );
    until(
        &tab,
        &format!("!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p') && Math.round(document.querySelector('.review-sheet').getBoundingClientRect().top) === {sheet_top}"),
        "the review sheet drawn where the host's page places it, its document drawn",
        Duration::from_secs(30),
        "JSON.stringify({ sheet: (function(){ var s = document.querySelector('.review-sheet'); return s ? [s.getBoundingClientRect().top, s.getBoundingClientRect().bottom].map(Math.round) : null; })(), text: (document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 120) })",
    );
    if let Some((script, top)) = after_open {
        eval(&tab, script);
        until(
            &tab,
            &format!("Math.round(document.querySelector('.review-sheet').getBoundingClientRect().top) === {top}"),
            "the review sheet moved with the host's pane",
            Duration::from_secs(10),
            "Math.round(document.querySelector('.review-sheet').getBoundingClientRect().top)",
        );
    }
    a_note_stays_above_the_keyboard(
        &tab,
        height > width,
        case.while_typing.map(|(script, moves)| (script, moves, 0)),
    );
}

/// An upright phone's pane head with three Markdown files of ordinary names open and Review with
/// others offered, read once settled for each file in turn (the last opened, then the others chosen by
/// their tabs): the strip, the current tab and its title, which of the head's file controls are drawn,
/// and its More menu opened (#s735: a phone folds the file's controls into it, upright as held
/// sideways), its rows and their words. The strip is fitted again when Review is offered after the
/// mount (it waits for the server's answer), so a reading counts once two taken 300ms apart agree.
fn upright_head_readings(case: &str, port: u16) -> Vec<serde_json::Value> {
    const SID733: &str = "5e5510a1-0000-4000-8000-000000000733";
    let (base, stores, repo, state) = shared_review_world(case);
    let names = [
        "answer-speed.md",
        "phone-landscape.md",
        "release-checklist.md",
    ];
    let mut jsonl = user_at("read the three docs", &at("00:01"));
    let mut paths = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let path = repo.join("docs").join(name);
        std::fs::write(&path, format!("# {name}\n\nA paragraph.\n")).unwrap();
        let path = path.display().to_string();
        jsonl += &read_tool_at(&format!("t{i}"), &path, &at("00:02"));
        jsonl += &tool_result_at(&format!("t{i}"), &at("00:03"));
        paths.push(path);
    }
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID733, &jsonl);
    let m = Monitor::spawn_with(
        Kind::V1,
        port,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 390, 844);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID733}"));
    // Offered: the server answered that shared review is set up (#s733). On a phone the head draws no
    // Review of its own; More lists it.
    let review_offered = "(function(){ var b = document.querySelector('.preview-review'); return !!b && !b.hidden; })()";
    for path in &paths {
        let link = format!("[data-reference-path={path:?}]");
        until(
            &tab,
            &format!("!!document.querySelector({link:?})"),
            "the session's link to the doc",
            Duration::from_secs(30),
            "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
        );
        eval(
            &tab,
            &format!("document.querySelector({link:?}).click(); 'ok'"),
        );
        until(
            &tab,
            &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {review_offered}"),
            "the doc in the pane, with Review with others offered",
            Duration::from_secs(30),
            PANE,
        );
        if path != paths.last().unwrap() {
            eval(
                &tab,
                "document.getElementById('closePreview').click(); 'ok'",
            );
            until(
                &tab,
                "document.getElementById('sessionView').classList.contains('preview-off')",
                "the pane put away",
                Duration::from_secs(10),
                "document.getElementById('sessionView').className",
            );
        }
    }
    let strip = "(function(){ var s = document.getElementById('previewTabs'), box = s.getBoundingClientRect(), tabs = [].slice.call(s.querySelectorAll('.preview-tab:not(.sv-pinned)')), on = s.querySelector('.preview-tab.on'), label = on && on.querySelector('.preview-tab-label'), r = on ? on.getBoundingClientRect() : {}, b = document.querySelector('.preview-review'), hit = function (el) { if (!el) return false; var q = el.getBoundingClientRect(); if (!q.width) return false; var at = document.elementFromPoint((q.left + q.right) / 2, (q.top + q.bottom) / 2); return !!at && (at === el || el.contains(at)); }, drawn = ['.preview-reveal', '.preview-download', '.preview-print', '.preview-review', '.preview-expand'].filter(function (c) { var e = document.querySelector('#preview .preview-head ' + c); return !!e && e.getClientRects().length > 0; }); return JSON.stringify({ n: tabs.length, on: label ? label.textContent : '', whole: !!label && label.scrollWidth <= label.clientWidth + 1, nat: label ? label.scrollWidth : 0, room: label ? label.clientWidth : 0, inView: r.left >= box.left - 1 && r.right <= box.right + 1, onW: Math.round(r.width || 0), stripW: Math.round(box.width), at: [Math.round((r.left || 0) - box.left), Math.round((r.right || 0) - box.left), Math.round(s.scrollLeft), s.scrollWidth, s.clientWidth], steps: !document.querySelector('.preview-tab-step').hidden, drawn: drawn, more: hit(document.querySelector('#preview .preview-more')), close: hit(document.getElementById('closePreview')), words: [b.textContent, b.title, b.getAttribute('aria-label')], w: innerWidth }); })()";
    // More opened by a press of its button, its rows read, and closed again by a second press.
    let menu = "(function(){ var btn = document.querySelector('#preview .preview-more'); btn.click(); var m = document.querySelector('#preview .preview-more-menu'), mr = m.getBoundingClientRect(), rows = [].slice.call(m.querySelectorAll('[data-preview-more]')).map(function (row) { var q = row.getBoundingClientRect(), l = row.querySelector('.preview-more-label'), at = document.elementFromPoint((q.left + q.right) / 2, (q.top + q.bottom) / 2); return { name: row.dataset.previewMore, label: l ? l.textContent : '', whole: !!l && l.scrollWidth <= l.clientWidth + 1, h: Math.round(q.height), hit: !!at && (at === row || row.contains(at)) }; }); var open = !m.hidden, onScreen = mr.left >= 0 && mr.right <= innerWidth && mr.bottom <= innerHeight; btn.click(); return JSON.stringify({ open: open, onScreen: onScreen, rows: rows, closed: m.hidden }); })()";
    // Two equal readings 300ms apart with the current tab in view, or the last two equal ones once 20
    // are spent: the strip's observers run in a frame, and a loaded headless tab may give none in
    // 300ms, so a reading from before the refit can repeat. A strip never fitted again still fails.
    let settled = || -> serde_json::Value {
        let mut last = String::new();
        let mut stable = None;
        for _ in 0..20 {
            let now = eval(&tab, strip).as_str().unwrap_or("{}").to_string();
            if now == last {
                let reading: serde_json::Value = serde_json::from_str(&now).unwrap();
                if reading["inView"] == true {
                    stable = Some(reading);
                    break;
                }
                stable = Some(reading);
            }
            last = now;
            std::thread::sleep(Duration::from_millis(300));
        }
        let mut reading = stable.unwrap_or_else(|| {
            panic!("the pane head never settled over 20 readings 300ms apart: the last {last}")
        });
        let more: serde_json::Value =
            serde_json::from_str(eval(&tab, menu).as_str().unwrap_or("{}")).unwrap();
        reading["menu"] = more;
        reading
    };
    let mut readings = vec![settled()];
    // A tab left of the current one widens after the fit, as one under its cap does when a web font
    // arrives late (the strip's own box keeps its size): the strip is fitted again, so the current tab
    // stays in view (#s733: once in five runs it sat 18px past the strip's end).
    eval(
        &tab,
        "var st = document.createElement('style'); st.id = 'wideFirstTab'; st.textContent = '#previewTabs .preview-tab:first-child{min-width:140px}'; document.head.appendChild(st); 'ok'",
    );
    readings.push(settled());
    eval(
        &tab,
        "document.getElementById('wideFirstTab').remove(); 'ok'",
    );
    for want in [names[1], names[0]] {
        eval(&tab, &format!("[].slice.call(document.querySelectorAll('#previewTabs .preview-tab')).find(function (t) {{ var l = t.querySelector('.preview-tab-label'); return l && l.textContent === {want:?}; }}).click(); 'ok'"));
        until(
            &tab,
            &format!("(document.querySelector('#previewTabs .preview-tab.on .preview-tab-label') || {{}}).textContent === {want:?} && (document.querySelector('#previewBody .mdrev-host h1') || {{}}).textContent === {want:?} && {review_offered}"),
            "the doc chosen from its tab, with Review with others offered",
            Duration::from_secs(20),
            strip,
        );
        readings.push(settled());
    }
    for s in &readings {
        eprintln!("upright head: {s}");
    }
    assert_eq!(readings[0]["n"], 3, "a tab per open doc: {}", readings[0]);
    assert_eq!(
        readings[0]["on"], names[2],
        "the last opened is current: {}",
        readings[0]
    );
    readings
}

/// #s735, Hong's choice on #s736 ("Fold them into More upright too, as sideways"): upright, the pane
/// head's More menu offers Review with others, whole and in its words, with the file's other controls,
/// each a row a finger's 44 points on the screen; full screen is a sideways row only, since upright the
/// pane is the whole screen already. The head itself draws none of them, More and close take a finger,
/// and the current tab stays in view.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_upright_offers_review_with_others_from_the_pane_s_more_menu() {
    let _serial = serial();
    for s in upright_head_readings("mdrev-review-head", 2798) {
        assert_eq!(
            s["words"],
            serde_json::json!([
                "Review with others",
                "Review with others",
                "Review with others"
            ]),
            "the control's words, title and name: {s}"
        );
        assert_eq!(
            s["drawn"],
            serde_json::json!([]),
            "the head draws none of the file's controls: {s}"
        );
        assert_eq!(
            (&s["more"], &s["close"]),
            (&serde_json::json!(true), &serde_json::json!(true)),
            "More and close take a finger: {s}"
        );
        let menu = &s["menu"];
        assert_eq!(
            (&menu["open"], &menu["onScreen"], &menu["closed"]),
            (
                &serde_json::json!(true),
                &serde_json::json!(true),
                &serde_json::json!(true)
            ),
            "More opens on the screen and closes: {s}"
        );
        let rows = menu["rows"].as_array().cloned().unwrap_or_default();
        assert!(
            rows.iter().any(|r| r["name"] == "review"
                && r["label"] == "Review with others"
                && r["whole"] == true),
            "More offers Review with others, whole: {s}"
        );
        assert!(
            rows.iter().all(|r| r["name"] != "expand"),
            "and no full screen upright: {s}"
        );
        assert!(
            rows.iter()
                .all(|r| r["h"].as_i64().unwrap_or(0) >= 44 && r["hit"] == true),
            "each row a finger's 44 points: {s}"
        );
        assert_eq!(s["inView"], true, "the current tab is in view: {s}");
    }
}

/// #s735 (Hong's #337 rule, upright): with the file's controls in More, three Markdown files of
/// ordinary names each keep the current title whole at 390px (measured before it: 67px of room on main
/// against 98-116px of title, beside the file's control, Review and close).
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_upright_keeps_each_markdown_title_whole_in_its_pane_head() {
    let _serial = serial();
    for s in upright_head_readings("mdrev-review-head-whole", 2799) {
        assert_eq!(s["whole"], true, "the current title is whole: {s}");
        assert_eq!(s["inView"], true, "and in view: {s}");
    }
}

/// #s733, Hong on #s732: "Keep it, labelled Review with others, hidden where shared review is not set
/// up". A phone's pane offers Review with others over a monitor whose mdrev has its viewer key, and no
/// Review over one without: there the review prefix is the pane's own (#s6), so the sheet would only
/// repeat the pane.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_offers_review_with_others_only_where_shared_review_is_set_up() {
    let _serial = serial();
    {
        let (base, stores, repo, state) = shared_review_world("mdrev-review-words");
        let m = Monitor::spawn_with(
            Kind::V1,
            2796,
            &base,
            Some(&stores),
            true,
            &[("MDREV_STATE_DIR", &state.display().to_string())],
        );
        let (_browser, tab) = chrome_tab();
        harness::phone(&tab, 440, 956);
        open_shell(&m, &tab);
        open_guide(&tab, &repo);
        until(
            &tab,
            &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
            "the guide in the pane, with its Review control",
            Duration::from_secs(30),
            PANE,
        );
        assert_eq!(
            eval(
                &tab,
                "(function(){ var b = document.querySelector('.preview-review'); return JSON.stringify([b.textContent, b.title, b.getAttribute('aria-label')]); })()"
            ),
            r#"["Review with others","Review with others","Review with others"]"#,
            "the control says what it is for, in its words, its title and its name"
        );
        assert_eq!(
            eval(
                &tab,
                "(function(){ var m = document.querySelector('#preview .preview-more'); m.click(); var row = document.querySelector('#preview .preview-more-menu [data-preview-more=\"review\"]'), words = row ? row.querySelector('.preview-more-label').textContent : 'no row'; m.click(); return words; })()"
            ),
            "Review with others",
            "and so does its row in the head's More menu, where a phone finds it (#s735)"
        );
    }
    {
        // No viewer key: the monitor's mdrev state is the case's own, empty.
        let (base, stores, repo) = fixture("mdrev-review-off");
        let m = Monitor::spawn(Kind::V1, 2797, &base, Some(&stores), true);
        let (_browser, tab) = chrome_tab();
        harness::phone(&tab, 440, 956);
        open_shell(&m, &tab);
        open_guide(&tab, &repo);
        until(
            &tab,
            "!!document.querySelector('#previewBody .mdrev-host h1')",
            "the guide in the pane",
            Duration::from_secs(30),
            PANE,
        );
        // The prefix, asked as the page asks it, refuses; well after that answer the control is still
        // not drawn.
        assert_eq!(
            eval(
                &tab,
                "(async function(){ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var r = await fetch('/api/mdrev-review/review?' + q, { cache: 'no-store' }); await new Promise(function (done) { setTimeout(done, 500); }); var b = document.querySelector('.preview-review'); return r.status + ' ' + (!b || b.hidden); })()"
            ),
            "404 true",
            "no Review where shared review is not set up"
        );
    }
}

/// #s12, the owner chose it: on a phone, where a tab of its own has no way back (#335), shared review
/// is a FULL-SCREEN SHEET over the app. The pane's Markdown shows a Review control there; the sheet
/// mounts the document on the review prefix (#s10), its guest asking for and fetching the store, and
/// its close control returns the reader to the pane and the transcript exactly as they were — no
/// navigation, no reload, the transcript's offset unchanged. The sheet is the open session's document,
/// so a Back to another session closes it with the session (#s431 stage 2; red on f17bb8c4, where it
/// stayed over the next session).
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_reviews_in_a_full_screen_sheet_and_closes_back_to_where_it_was() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-sheet");
    let m = Monitor::spawn_with(
        Kind::V1,
        2972,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    let offset = || {
        eval(
            &tab,
            "Math.round(document.querySelector('.transcript').scrollTop)",
        )
        .as_i64()
        .unwrap_or(-1)
    };
    let before = offset();
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "on a phone, Review is a row of the head's More menu (#s735)"
    );
    // The sheet's guest is mounted on the REVIEW prefix (#s10), and that prefix, asked for the store
    // with the sheet's own document facts, answers paired. Not "the guest asked": when mdrev asks is
    // its own business — it differs with the layout it picks for the device — and reading it off the
    // browser's resource timing was intermittently red on CI's Linux runner.
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && (document.querySelector('.review-sheet .mdrev-pane') || {dataset: {}}).dataset.contract === '/api/mdrev-review'",
        "the review sheet, mounted on the review prefix",
        Duration::from_secs(30),
        "(function(){ var s = document.querySelector('.review-sheet'); return s ? s.innerText.slice(0, 200) + ' | ' + JSON.stringify((s.querySelector('.mdrev-pane') || {dataset: {}}).dataset) : 'no sheet'; })()",
    );
    let paired_as = eval(
        &tab,
        "(async function(){ var d = document.querySelector('.review-sheet .mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var r = await fetch(d.contract + '/review?' + q); var j = await r.json(); return r.status + ' ' + (j.paired && j.paired.email) + (j.error ? ' — ' + j.error : ''); })()",
    );
    assert_eq!(
        paired_as.as_str().unwrap_or(""),
        "200 t@example.invalid",
        "the sheet's prefix answers with the store's state, paired as the case paired (#s34: a red run names mdrev-cli's error)"
    );
    // The document is READ there: its heading across the sheet's width and the thing a tap on it
    // hits — not mdrev squeezed into a shrink-to-fit column (a rect alone would not say so).
    let readable = eval(
        &tab,
        "(function(){ var h = document.querySelector('.review-sheet .mdrev-host h1'); var r = h.getBoundingClientRect(); var hit = document.elementFromPoint(r.left + Math.min(20, r.width / 2), r.top + r.height / 2); return JSON.stringify({ width: Math.round(r.width), hit: !!hit && h.contains(hit), host: Math.round(document.querySelector('.review-sheet .mdrev-host').getBoundingClientRect().width), inner: innerWidth }); })()",
    );
    let readable: serde_json::Value =
        serde_json::from_str(readable.as_str().unwrap_or("{}")).unwrap();
    assert!(
        readable["hit"] == true
            && readable["host"].as_i64().unwrap_or(0) * 10
                >= readable["inner"].as_i64().unwrap_or(1) * 9
            && readable["width"].as_i64().unwrap_or(0) > 120,
        "the document fills the sheet and is the thing a tap hits: {readable}"
    );
    let covers = eval(
        &tab,
        "(function(){ var s = document.querySelector('.review-sheet'); var r = s.getBoundingClientRect(); var c = s.querySelector('[data-review-close]'); var cr = c.getBoundingClientRect(); var hit = document.elementFromPoint(cr.left + cr.width / 2, cr.top + cr.height / 2); return r.top === 0 && r.left === 0 && Math.round(r.width) === innerWidth && Math.round(r.height) === innerHeight && cr.width >= 44 && cr.height >= 44 && c.contains(hit); })()",
    );
    assert_eq!(
        covers, true,
        "the sheet covers the app, and its close control is a 44px target on top"
    );
    eval(
        &tab,
        "document.querySelector('.review-sheet [data-review-close]').click(); 'ok'",
    );
    until(
        &tab,
        "!document.querySelector('.review-sheet') && !!document.querySelector('#previewBody .mdrev-host h1')",
        "the sheet gone and the pane as it was",
        Duration::from_secs(10),
        PANE,
    );
    assert_eq!(
        offset(),
        before,
        "the transcript is where the reader left it"
    );
    // Open again, then the browser's Back to another session (the app reads the address on popstate).
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "on a phone, Review is a row of the head's More menu (#s735)"
    );
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1')",
        "the review sheet open again",
        Duration::from_secs(30),
        PANE,
    );
    eval(
        &tab,
        "history.pushState({}, '', '?session=dddddddd-0000-4000-8000-000000000431'); dispatchEvent(new PopStateEvent('popstate')); 'ok'",
    );
    until(
        &tab,
        "!document.querySelector('.review-sheet')",
        "a Back to another session to close the review sheet with its session",
        Duration::from_secs(10),
        "(function(){ var s = document.querySelector('.review-sheet'); return s ? 'the sheet is still open: ' + s.innerText.slice(0, 80) : 'no sheet'; })()",
    );
}

/// The native app's page for #s596's review case: under the app's content security policy
/// (agent-monitor-app `KitPage.policy`, its `app://monitor/kit/` this origin's `/kit/`), so every
/// script is the kit's or the host's file under `/kit/`, mdrev's bundle and the Mermaid runtime the
/// app's own copies there (here relayed from the monitor's, as the app carries them in its bundle).
const NATIVE_REVIEW_HOST: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src {{KIT}}; style-src {{KIT}} 'unsafe-inline'; font-src {{KIT}} data:; img-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self' data: blob:; object-src 'none'; form-action 'none'; base-uri 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>The native app's review sheet</title>
<link rel="stylesheet" href="/kit/bundle/app-shell.css">
<link rel="stylesheet" href="/kit/bundle/session-list.css">
<link rel="stylesheet" href="/kit/bundle/session-view.css">
<script type="module" src="/kit/native-review.js"></script>
</head>
<body>
<div id="appRoot"></div>
</body>
</html>
"#;

const NATIVE_REVIEW_SCRIPT: &str = r#"const host = window.__host = { mounted: false, error: null, errors: [], loops: [], violations: [] };
window.__step = "the mount";
addEventListener("securitypolicyviolation", event => host.violations.push(`${event.effectiveDirective} ${event.blockedURI}`));
// A ResizeObserver loop notice is the browser putting a size report off to the next frame, not a throw: it is kept apart, with the step the case names, fails nothing, and the harness reports it as the case ends (#s596, #s624).
addEventListener("error", event => !event.error && /^ResizeObserver loop/.test(String(event.message)) ? host.loops.push({ step: window.__step || null, t: Math.round(performance.now()) }) : host.errors.push(String(event.message)));
addEventListener("unhandledrejection", event => host.errors.push(String(event.reason && event.reason.message || event.reason)));
try {
  const native = await import("/kit/bundle/native-app.js");
  const { backendHandle } = await import("/kit/bundle/index.js");
  native.mountApp(document.getElementById("appRoot"), {
    backend: backendHandle({ paired: true }),
    assets: { mdrev: "/kit/vendor/", mdrevVersion: "{{MDREV}}", mermaid: "/kit/vendor{{MERMAID}}" },
    version: "9.9.9-kit",
    show: { detach: false },
    reviewSheet: true,
  });
  host.mounted = true;
} catch (error) {
  host.error = String(error && error.stack || error);
}
"#;

/// #s596 (Hong on #s555: "The phone's Review sheet on an iPad too (native app only)") — the web app
/// from the kit with `reviewSheet: true`, under the app's own policy, at a desktop's width. The
/// pane's Markdown offers Review there (the web app on a desktop offers its detached tab instead and
/// no Review: `the_detached_tab_offers_shared_review_and_the_pane_does_not`); pressing it opens the
/// sheet over the whole window, its guest mounted on the review prefix and answered paired, and its
/// close returns to the pane as it was. Nothing the page loads breaks the policy. Red with the
/// view's `reviewSheet` gate taken out of preview.js.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_native_app_reviews_at_a_desktops_width_in_the_sheet() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-native-sheet");
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        3343,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    let mut answers = harness::kit_bundle();
    answers.push(harness::Answer {
        pattern: "*/kit-native-review*".into(),
        path: "/kit-native-review".into(),
        content_type: "text/html; charset=utf-8".into(),
        body: NATIVE_REVIEW_HOST.replace("{{KIT}}", &m.url("kit/")),
    });
    answers.push(harness::Answer {
        pattern: "*/kit/native-review.js*".into(),
        path: "/kit/native-review.js".into(),
        content_type: "text/javascript; charset=utf-8".into(),
        body: NATIVE_REVIEW_SCRIPT
            .replace("{{MDREV}}", claude_monitor::kit::MDREV)
            .replace("{{MERMAID}}", claude_replay_html::mermaid_runtime_path()),
    });
    harness::answer_and_relay_in_browser(
        &tab,
        answers,
        vec![harness::Relay {
            prefix: "/kit/vendor".into(),
            port: m.port,
            token: m.token(),
        }],
    );
    m.open(&tab, &format!("kit-native-review?session={SID}"));
    until(
        &tab,
        "!!(window.__host && (window.__host.mounted || window.__host.error)) && !!document.querySelector('[data-reference-path]')",
        "the app from the kit, the session's stamped path drawn",
        Duration::from_secs(30),
        "JSON.stringify({ host: window.__host || null, transcript: (document.querySelector('#sessionView .transcript') || {}).innerText })",
    );
    // An English reader, as `open_shell` makes one, before mdrev's module first loads.
    eval(
        &tab,
        "Object.defineProperty(Navigator.prototype, 'languages', { configurable: true, get: () => ['en-US'] }); 'ok'",
    );
    assert_eq!(
        eval(
            &tab,
            "innerWidth >= 1180 && !matchMedia('(pointer: coarse)').matches"
        ),
        true,
        "a desktop's width, with a mouse"
    );
    eval(&tab, "window.__step = 'the guide in the pane'; 'ok'");
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && (function(){ var b = document.querySelector('.preview-review'); return !!b && !b.hidden && b.offsetWidth > 0; })()",
        "the guide in the pane, with its Review control at a desktop's width",
        Duration::from_secs(30),
        "(function(){ var b = document.querySelector('.preview-review'); return (b ? 'review ' + (b.hidden ? 'hidden' : 'shown ' + b.offsetWidth) : 'no review control') + ' | ' + JSON.stringify(window.__host) + ' | ' + ((document.getElementById('previewBody') || {}).className || 'no pane'); })()",
    );
    eval(&tab, "window.__step = 'the sheet opening'; 'ok'");
    harness::click_when_settled(&tab, ".preview-review", "the pane's Review control");
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && (document.querySelector('.review-sheet .mdrev-pane') || {dataset: {}}).dataset.contract === '/api/mdrev-review'",
        "the review sheet, mounted on the review prefix",
        Duration::from_secs(30),
        "(function(){ var s = document.querySelector('.review-sheet'); return s ? s.innerText.slice(0, 200) + ' | ' + JSON.stringify((s.querySelector('.mdrev-pane') || {dataset: {}}).dataset) : 'no sheet'; })()",
    );
    let paired_as = eval(
        &tab,
        "(async function(){ var d = document.querySelector('.review-sheet .mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var r = await fetch(d.contract + '/review?' + q); var j = await r.json(); return r.status + ' ' + (j.paired && j.paired.email) + (j.error ? ' — ' + j.error : ''); })()",
    );
    assert_eq!(
        paired_as.as_str().unwrap_or(""),
        "200 t@example.invalid",
        "the sheet's prefix answers with the store's state, paired as the case paired"
    );
    let covers = eval(
        &tab,
        "(function(){ var s = document.querySelector('.review-sheet'); var r = s.getBoundingClientRect(); var c = s.querySelector('[data-review-close]'); var cr = c.getBoundingClientRect(); var hit = document.elementFromPoint(cr.left + cr.width / 2, cr.top + cr.height / 2); var h = s.querySelector('.mdrev-host h1').getBoundingClientRect(); var on = document.elementFromPoint(h.left + Math.min(20, h.width / 2), h.top + h.height / 2); return JSON.stringify({ box: [r.left, r.top, r.width, r.height].map(Math.round), inner: [innerWidth, innerHeight], close: [cr.width, cr.height].map(Math.round), closeOnTop: c.contains(hit), headingHit: !!on && s.querySelector('.mdrev-host h1').contains(on) }); })()",
    );
    let covers: serde_json::Value = serde_json::from_str(covers.as_str().unwrap_or("{}")).unwrap();
    assert!(
        covers["box"] == serde_json::json!([0, 0, covers["inner"][0], covers["inner"][1]])
            && covers["close"][0].as_i64().unwrap_or(0) >= 44
            && covers["close"][1].as_i64().unwrap_or(0) >= 44
            && covers["closeOnTop"] == true
            && covers["headingHit"] == true,
        "the sheet covers the window, its document is what a click hits, and its close is a 44px target on top: {covers}"
    );
    // The keys are the sheet's while it is open (the #s596 review): `/` would open the session's
    // find under it and take the focus, `\` fold the list, and ⌘K (Ctrl+K off a Mac) open the
    // jump-to, where the reader cannot see any of them. Pressed as the reader would, right after
    // Review, with nothing clicked inside the sheet. Every keydown is recorded on the window, after
    // the sheet's own listener, so a press that never arrived cannot pass by doing nothing.
    eval(&tab, "window.__step = 'keys under the sheet'; 'ok'");
    harness::quiet_keys(&tab);
    eval(&tab, "window.__keys = []; addEventListener('keydown', e => window.__keys.push(e.key), true); 'ok'");
    let page_state = || {
        let state = eval(
            &tab,
            "JSON.stringify({ find: (document.activeElement || {}).id === 'transcriptSearchInput', jump: document.getElementById('searchLayer').classList.contains('production-open'), list: document.getElementById('app').className, keys: window.__keys, sheet: !!document.querySelector('.review-sheet'), active: (document.activeElement || {}).className || (document.activeElement || {}).tagName })",
        );
        serde_json::from_str::<serde_json::Value>(state.as_str().unwrap_or("{}")).unwrap()
    };
    let ctrl_k = "document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'k', ctrlKey: true, bubbles: true, cancelable: true})); 'ok'";
    let before = page_state();
    tab.press_key("/").unwrap();
    tab.press_key("\\").unwrap();
    eval(&tab, ctrl_k);
    std::thread::sleep(Duration::from_millis(400));
    let after = page_state();
    assert!(
        after["keys"] == serde_json::json!(["/", "\\", "k"])
            && after["find"] == false
            && after["jump"] == false
            && after["list"] == before["list"]
            && after["sheet"] == true,
        "the keys reached the page and moved nothing under the sheet: {before} then {after}"
    );
    // The focus stays inside: one moved to a control under the sheet (Tab past its first control,
    // or a script) is put back, and the same keys still move nothing.
    eval(&tab, "window.__step = 'the focus put back'; 'ok'");
    eval(
        &tab,
        "window.__keys = []; document.querySelector('.preview-review').focus(); 'ok'",
    );
    until(
        &tab,
        "!!(document.activeElement && document.activeElement.closest('.review-sheet'))",
        "the focus put back inside the sheet",
        Duration::from_secs(5),
        "(document.activeElement || {}).className || (document.activeElement || {}).tagName",
    );
    tab.press_key("/").unwrap();
    eval(&tab, ctrl_k);
    std::thread::sleep(Duration::from_millis(400));
    let after = page_state();
    assert!(
        after["keys"] == serde_json::json!(["/", "k"])
            && after["find"] == false
            && after["jump"] == false
            && after["list"] == before["list"]
            && after["sheet"] == true,
        "with the focus put back, the keys moved nothing under the sheet: {after}"
    );
    // #s627: a note low on the screen keeps above an on-screen keyboard (the iPad's case).
    eval(&tab, "window.__step = 'a note above the keyboard'; 'ok'");
    a_note_stays_above_the_keyboard(&tab, true, None);
    // Closed by Escape with the focus inside mdrev's document (its heading made focusable, so the
    // unmount takes the focused element with it, as it takes a note field or one of mdrev's own
    // buttons), the focus still goes back to Review.
    eval(&tab, "window.__step = 'the focus into the document'; 'ok'");
    eval(&tab, "(function(){ var h = document.querySelector('.review-sheet .mdrev-host h1'); h.tabIndex = -1; h.focus(); return 'ok'; })()");
    until(
        &tab,
        "!!(document.activeElement && document.activeElement.closest('.review-sheet .mdrev-host'))",
        "the focus inside mdrev's document",
        Duration::from_secs(5),
        "(document.activeElement || {}).className || (document.activeElement || {}).tagName",
    );
    eval(&tab, "window.__step = 'Escape from inside mdrev'; 'ok'");
    tab.press_key("Escape").unwrap();
    until(
        &tab,
        "!document.querySelector('.review-sheet') && !!document.querySelector('#previewBody .mdrev-host h1') && (document.activeElement || {}).classList?.contains('preview-review')",
        "the sheet gone by Escape, the pane as it was, and the focus back on Review",
        Duration::from_secs(10),
        "(document.activeElement || {}).className + ' | ' + document.getElementById('previewBody').className",
    );
    eval(&tab, "window.__step = 'the app keys after the close'; 'ok'");
    // The control: with the sheet gone the same keys are the app's again, pressed with nothing
    // clicked (the focus where the close left it), so the steps above are not vacuous.
    tab.press_key("/").unwrap();
    until(
        &tab,
        "(document.activeElement || {}).id === 'transcriptSearchInput'",
        "the same key with the sheet gone to open the session's find",
        Duration::from_secs(5),
        "JSON.stringify(window.__keys) + ' active=' + ((document.activeElement || {}).id || (document.activeElement || {}).tagName)",
    );
    eval(&tab, ctrl_k);
    until(
        &tab,
        "document.getElementById('searchLayer').classList.contains('production-open')",
        "Ctrl+K with the sheet gone to open the jump-to",
        Duration::from_secs(5),
        "JSON.stringify(window.__keys)",
    );
    let host = eval(&tab, "JSON.stringify(window.__host)");
    let host: serde_json::Value = serde_json::from_str(host.as_str().unwrap_or("{}")).unwrap();
    assert!(
        host["mounted"] == true
            && host["errors"] == serde_json::json!([])
            && host["violations"] == serde_json::json!([]),
        "mounted, with no error and nothing the policy refused: {host}"
    );
}

/// The review of ceaf2b7a (#s627): on a touch screen whose view is no phone reader (an iPad at full width, where
/// only the native app offers the sheet), nothing holds the view still while the reader types, so the
/// sheet's box is read where it is at every fit. The page scrolls 60px as the reader types (as iOS's
/// lift may move it), the view and the sheet with it, and the keyboard's next event fits the sheet's
/// foot to the keyboard's top. Red on ceaf2b7a, which held the view's resting top on every touch
/// screen and so placed the sheet's box where it rested, 60px below where it is.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn an_ipad_app_review_sheet_follows_the_page_moving_under_it_while_the_reader_types() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-native-sheet-ipad");
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        3352,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 1180, 820);
    m.pair(&tab);
    let mut answers = harness::kit_bundle();
    answers.push(harness::Answer {
        pattern: "*/kit-native-review*".into(),
        path: "/kit-native-review".into(),
        content_type: "text/html; charset=utf-8".into(),
        body: NATIVE_REVIEW_HOST.replace("{{KIT}}", &m.url("kit/")),
    });
    answers.push(harness::Answer {
        pattern: "*/kit/native-review.js*".into(),
        path: "/kit/native-review.js".into(),
        content_type: "text/javascript; charset=utf-8".into(),
        body: NATIVE_REVIEW_SCRIPT
            .replace("{{MDREV}}", claude_monitor::kit::MDREV)
            .replace("{{MERMAID}}", claude_replay_html::mermaid_runtime_path()),
    });
    harness::answer_and_relay_in_browser(
        &tab,
        answers,
        vec![harness::Relay {
            prefix: "/kit/vendor".into(),
            port: m.port,
            token: m.token(),
        }],
    );
    m.open(&tab, &format!("kit-native-review?session={SID}"));
    until(
        &tab,
        "!!(window.__host && (window.__host.mounted || window.__host.error)) && !!document.querySelector('[data-reference-path]')",
        "the app from the kit, the session's stamped path drawn",
        Duration::from_secs(30),
        "JSON.stringify({ host: window.__host || null, transcript: (document.querySelector('#sessionView .transcript') || {}).innerText })",
    );
    eval(
        &tab,
        "Object.defineProperty(Navigator.prototype, 'languages', { configurable: true, get: () => ['en-US'] }); 'ok'",
    );
    assert_eq!(
        eval(
            &tab,
            "matchMedia('(pointer: coarse)').matches && !document.getElementById('sessionView').classList.contains('pl-phone')"
        ),
        true,
        "a touch screen whose view is no phone reader"
    );
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && (function(){ var b = document.querySelector('.preview-review'); return !!b && !b.hidden && b.offsetWidth > 0; })()",
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    harness::click_when_settled(&tab, ".preview-review", "the pane's Review control");
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1')",
        "the review sheet",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    let moved = "(function(){ document.documentElement.style.height = '3000px'; document.body.style.height = '3000px'; scrollTo(0, 60); return scrollY; })()";
    a_note_stays_above_the_keyboard(&tab, true, Some((moved, -60, -60)));
}

/// #s627, the iOS app: its web view is made shorter for the keyboard, so the page itself shrinks and the
/// visual viewport with it, and no keyboard covers the page to fit the sheet above. Measured on the iPad
/// Simulator (iPadOS 26.5, the app at 4e8f0164): the page 1344px tall, then 941 with the keyboard up,
/// the visual viewport the same; the note's field, focused before the page shrank, at 1247px under the
/// sheet's new foot, which nothing scrolled the sheet to. Here an iPad held upright, its page shortened
/// by a keyboard's height while the note's field has the focus: the field and its Save come into view
/// in the sheet and are what a tap there hits. Red on 4e8f0164. No resize event reaches the sheet here:
/// the app's web view reports its new height before its fixed layers are laid out at it (the walk on
/// 4ab42eb9 read the page at 941 while mdrev's scroll pane still ended at 1278), so the sheet follows
/// its own box. Red on 4ab42eb9, which keyed and fitted on the events. Then the reader scrolls the sheet
/// away while typing: the page's next event at the same height and a pinch leave it there (the review
/// of b1496fab: its key read the visual viewport's height, which a pinch changes), and back at a scale
/// of 1 the note is brought into view once. Red on mdrev 1.1.104 (#s1288), which hid the note's card while the page
/// changed size, so the browser took the focus from its field and nothing brought the note back.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn an_ipad_app_whose_page_shrinks_for_the_keyboard_brings_the_note_into_view() {
    the_ipad_app_s_page_shrinks("mdrev-native-sheet-shrinks", 3354, 1);
}

/// #s1288: the same page shortened in six steps with its resize events let through, as the app's web view
/// follows the keyboard up. Red at its end, back from the pinch, with our own scrolling (`revealInSheet`)
/// taken out.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn an_ipad_app_whose_page_shrinks_in_steps_for_the_keyboard_brings_the_note_into_view() {
    the_ipad_app_s_page_shrinks("mdrev-native-sheet-steps", 3356, 6);
}

/// The two cases above: a note's field focused low in the review sheet, then the app's page shortened by a
/// keyboard's height in `steps` steps. In one step the resize events are held back from the sheet; in
/// several they pass.
fn the_ipad_app_s_page_shrinks(world: &str, port: u16, steps: u32) {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world(world);
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        port,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    let (width, height) = (1032, 1344);
    harness::phone(&tab, width, height);
    m.pair(&tab);
    let mut answers = harness::kit_bundle();
    answers.push(harness::Answer {
        pattern: "*/kit-native-review*".into(),
        path: "/kit-native-review".into(),
        content_type: "text/html; charset=utf-8".into(),
        body: NATIVE_REVIEW_HOST.replace("{{KIT}}", &m.url("kit/")),
    });
    answers.push(harness::Answer {
        pattern: "*/kit/native-review.js*".into(),
        path: "/kit/native-review.js".into(),
        content_type: "text/javascript; charset=utf-8".into(),
        body: NATIVE_REVIEW_SCRIPT
            .replace("{{MDREV}}", claude_monitor::kit::MDREV)
            .replace("{{MERMAID}}", claude_replay_html::mermaid_runtime_path()),
    });
    harness::answer_and_relay_in_browser(
        &tab,
        answers,
        vec![harness::Relay {
            prefix: "/kit/vendor".into(),
            port: m.port,
            token: m.token(),
        }],
    );
    m.open(&tab, &format!("kit-native-review?session={SID}"));
    until(
        &tab,
        "!!(window.__host && (window.__host.mounted || window.__host.error)) && !!document.querySelector('[data-reference-path]')",
        "the app from the kit, the session's stamped path drawn",
        Duration::from_secs(30),
        "JSON.stringify({ host: window.__host || null, transcript: (document.querySelector('#sessionView .transcript') || {}).innerText })",
    );
    eval(
        &tab,
        "Object.defineProperty(Navigator.prototype, 'languages', { configurable: true, get: () => ['en-US'] }); 'ok'",
    );
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && (function(){ var b = document.querySelector('.preview-review'); return !!b && !b.hidden && b.offsetWidth > 0; })()",
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    // The resize events Chrome sends as the page shrinks are held back from the sheet, the window's in
    // its capture (which runs before any listener on the window) and the visual viewport's from a
    // listener that goes in before the sheet opens: what the page says about its height comes too
    // early in the app to be measured against, so the sheet must follow its own box. The case's own
    // events (not trusted) still pass.
    if steps == 1 {
        eval(
            &tab,
            "(function(){ var hold = function (e) { if (e.isTrusted) e.stopImmediatePropagation(); }; addEventListener('resize', hold, true); visualViewport.addEventListener('resize', hold); return true; })()",
        );
    }
    harness::click_when_settled(&tab, ".preview-review", "the pane's Review control");
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p')",
        "the review sheet, its document drawn",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    // A line further down than the other cases take. mdrev puts a note's card above its line where
    // the page has no room below it, so the card of a line above the page's new foot comes into view on
    // its own; one of a line below that foot needs the sheet to scroll. As the page shrinks mdrev 1.1.105 does
    // that itself; back from the pinch, at the end, only our own scrolling does.
    start_a_note(
        &tab,
        "ps.find(function(p){ var r = p.getBoundingClientRect(); return r.top > H * 0.8 && r.bottom < H * 0.92 && /^Berth/.test(p.textContent); })",
    );
    // The keyboard's height as the walk measured it (1344 to 941): the field and its Save lie below
    // where the page will end, or the step below would pass without the fix.
    let shrunk = height - 403;
    let before: serde_json::Value =
        serde_json::from_str(eval(&tab, NOTE_GEOMETRY).as_str().unwrap_or("{}")).unwrap();
    assert!(
        before["field"][1].as_i64().unwrap_or(0) > i64::from(shrunk)
            && before["save"][1].as_i64().unwrap_or(0) > i64::from(shrunk),
        "the note's field and its Save lie below where the page will end: {before}"
    );
    for step in 1..=steps {
        harness::phone(&tab, width, height - 403 * step / steps);
        if steps > 1 {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
    until(
        &tab,
        &format!("innerHeight === {shrunk} && visualViewport.height === {shrunk}"),
        "the page and its visual viewport shortened, as the app's web view is",
        Duration::from_secs(5),
        NOTE_GEOMETRY,
    );
    let visible = format!(
        "(function(){{ var g = JSON.parse({NOTE_GEOMETRY}); var top = g.scrollerTop, bottom = g.inner; return g.focused && g.field[0] >= top && g.field[1] <= bottom && g.fieldHit && g.save[0] >= top && g.save[1] <= bottom && g.saveHit; }})()"
    );
    until_the_note_rests(
        &tab,
        &visible,
        "the note's field and its Save in view in the shortened page",
        NOTE_GEOMETRY,
    );
    // The reader scrolls the sheet up while typing, to read the line again: the page's next event at
    // the same height, then a pinch, leave the sheet where they put it.
    let scroller = "(function(){ var sc = document.querySelector('.review-sheet .ann-draft textarea').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; return sc; })()";
    let shown = eval(&tab, &format!("Math.round({scroller}.scrollTop)"))
        .as_i64()
        .unwrap();
    let away = eval(
        &tab,
        &format!("(function(){{ var sc = {scroller}; sc.scrollTop = Math.max(0, sc.scrollTop - 300); return Math.round(sc.scrollTop); }})()"),
    )
    .as_i64()
    .unwrap();
    assert!(
        away < shown && eval(&tab, &visible) == false,
        "scrolled away, the note's card is out of view ({shown} to {away}): {}",
        eval(&tab, NOTE_GEOMETRY)
    );
    let left_alone = |step: &str, script: &str| {
        assert_eq!(eval(&tab, script), true, "{step}: its script ran");
        // The fit answers the event as it is dispatched; two frames let anything it queued land.
        eval(&tab, harness::TWO_FRAMES);
        let at = eval(&tab, &format!("Math.round({scroller}.scrollTop)"))
            .as_i64()
            .unwrap();
        assert_eq!(
            at, away,
            "the sheet left where the reader scrolled it after {step}"
        );
    };
    left_alone(
        "the page's event at the same height",
        "(function(){ visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    left_alone(
        "a pinch in",
        "(function(){ var h = visualViewport.height; Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 2; } }); Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return h / 2; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    left_alone(
        "the pinch going on",
        "(function(){ var h = visualViewport.height; Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 2.5; } }); Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return h * 2 / 2.5; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    assert_eq!(
        eval(
            &tab,
            "(function(){ delete visualViewport.scale; delete visualViewport.height; visualViewport.dispatchEvent(new Event('resize')); return visualViewport.scale === 1; })()"
        ),
        true,
        "the pinch back out, to a scale of 1"
    );
    until_the_note_rests(
        &tab,
        &visible,
        "the note's field and its Save in view again, once, back at a scale of 1",
        NOTE_GEOMETRY,
    );
    // Once: the key is set again at the return, so the page's next event at the same height leaves a
    // reader who scrolls away again where they are.
    let revealed = eval(&tab, &format!("Math.round({scroller}.scrollTop)"))
        .as_i64()
        .unwrap();
    let again = eval(
        &tab,
        &format!("(function(){{ var sc = {scroller}; sc.scrollTop = Math.max(0, sc.scrollTop - 300); return Math.round(sc.scrollTop); }})()"),
    )
    .as_i64()
    .unwrap();
    assert!(
        again < revealed && eval(&tab, &visible) == false,
        "scrolled away again ({revealed} to {again}), the note's card is out of view: {}",
        eval(&tab, NOTE_GEOMETRY)
    );
    assert_eq!(
        eval(
            &tab,
            "(function(){ visualViewport.dispatchEvent(new Event('resize')); return true; })()"
        ),
        true,
        "the page's event at the same height, after the pinch"
    );
    eval(&tab, harness::TWO_FRAMES);
    assert_eq!(
        eval(&tab, &format!("Math.round({scroller}.scrollTop)"))
            .as_i64()
            .unwrap(),
        again,
        "the sheet left where the reader scrolled it again after the pinch"
    );
}

/// The review of 4ab42eb9 (#s627): a pinch with the keyboard up, on a phone in Safari. While zoomed the
/// sheet is as its rules draw it, taller than its fit by about the keyboard's height, so a reader whose
/// note is at the document's end has their place clamped to the taller sheet; back at a scale of 1 the
/// fit is what it was, and 4ab42eb9 kept the reveal's key through the pinch, so nothing brought the
/// note back above the keyboard. Here the note is on one of the guide's last lines. The reader first
/// scrolls the sheet away and pinches: nothing moves while the page is zoomed, and back at 1 the note
/// is brought into view once. Then, at the document's end, a pinch clamps the reader's place, and back
/// at 1 the note is above the keyboard again. Red on 4ab42eb9 with the mdrev of its day. mdrev has come to
/// bring the note back itself here: under 1.1.105 and 1.1.106 the case is green with that key kept too, so
/// it holds what the reader sees, and the two iPad cases above hold our own part in it.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_brings_a_note_at_the_documents_end_back_above_the_keyboard_after_a_pinch() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-sheet-pinch-end");
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        3355,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "on a phone, Review is a row of the head's More menu (#s735)"
    );
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p')",
        "the review sheet, its document drawn",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    // The sheet scrolled to the guide's end, and the note started on its last line.
    let two_frames = harness::TWO_FRAMES;
    assert_eq!(
        eval(
            &tab,
            "(function(){ var sc = document.querySelector('.review-sheet .doc p').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; if (!sc) return false; sc.scrollTop = sc.scrollHeight; return sc.scrollTop > 0; })()"
        ),
        true,
        "the sheet scrolled to the guide's end"
    );
    eval(&tab, two_frames);
    start_a_note(
        &tab,
        "ps.filter(function(p){ return /^Berth 40 /.test(p.textContent); })[0]",
    );
    // The keyboard rises, as `a_note_stays_above_the_keyboard` raises it.
    eval(
        &tab,
        "(function(){ window.__kb = Math.round(innerHeight * 0.45); Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return innerHeight - window.__kb; } }); Object.defineProperty(visualViewport, 'offsetTop', { configurable: true, get: function () { return window.__kb; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    let visible = format!(
        "(function(){{ var g = JSON.parse({NOTE_GEOMETRY}); var top = g.scrollerTop, bottom = g.inner - g.kb; return g.focused && g.under && Math.abs(g.sheet[1] - bottom) <= 1 && g.field[0] >= top && g.field[1] <= bottom && g.fieldHit && g.save[0] >= top && g.save[1] <= bottom && g.saveHit; }})()"
    );
    until_the_note_rests(
        &tab,
        &visible,
        "the sheet ending above the keyboard, the note's field and its Save in view",
        NOTE_GEOMETRY,
    );
    let scroller = "(function(){ var sc = document.querySelector('.review-sheet .ann-draft textarea').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; return sc; })()";
    let place = || -> (i64, i64) {
        let v = eval(
            &tab,
            &format!("(function(){{ var sc = {scroller}; return JSON.stringify([Math.round(sc.scrollTop), sc.scrollHeight - sc.clientHeight]); }})()"),
        );
        let v: Vec<i64> = serde_json::from_str(v.as_str().unwrap_or("[]")).unwrap();
        (v[0], v[1])
    };
    let kb = eval(&tab, "window.__kb").as_i64().unwrap();
    let pinch_in = "(function(){ Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 1.6; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()";
    let pinch_out = "(function(){ delete visualViewport.scale; visualViewport.dispatchEvent(new Event('resize')); return visualViewport.scale === 1; })()";
    // Away from the note, far enough that the taller sheet clamps nothing: the pinch moves nothing.
    let (shown, end) = place();
    let away = eval(
        &tab,
        &format!("(function(){{ var sc = {scroller}; sc.scrollTop = Math.max(0, sc.scrollTop - {kb} - 120); return Math.round(sc.scrollTop); }})()"),
    )
    .as_i64()
    .unwrap();
    assert!(
        away < shown && away + kb + 40 <= end && eval(&tab, &visible) == false,
        "scrolled away ({shown} to {away}, its end at {end}), clear of the clamp, the note out of view: {}",
        eval(&tab, NOTE_GEOMETRY)
    );
    assert_eq!(eval(&tab, pinch_in), true, "a pinch in");
    eval(&tab, two_frames);
    assert_eq!(
        place().0,
        away,
        "the sheet left where the reader scrolled it while the page is zoomed"
    );
    assert_eq!(eval(&tab, pinch_out), true, "the pinch back out");
    until_the_note_rests(
        &tab,
        &visible,
        "the note brought into view once, back at a scale of 1",
        NOTE_GEOMETRY,
    );
    // The reader at the document's end, the note in view: the taller sheet clamps their place; back
    // at 1 the note is above the keyboard again. Since 1.1.106 mdrev keeps up to a page's height of room
    // under a note being written, so at the very end the top of the note's field is under mdrev's own bar
    // (by 10px here): the reader is then as far down as the whole note still shows.
    let (at_end, end) = {
        eval(
            &tab,
            &format!("(function(){{ var sc = {scroller}; sc.scrollTop = sc.scrollHeight; for (var k = 0; k < 16 && !{visible}; k++) sc.scrollTop -= 4; return true; }})()"),
        );
        eval(&tab, two_frames);
        place()
    };
    assert!(
        end - at_end <= 64,
        "the sheet scrolled to the document's end, or as near it as the whole note shows ({at_end} of {end})"
    );
    until(
        &tab,
        &visible,
        "the note in view at the document's end, before the pinch",
        Duration::from_secs(2),
        NOTE_GEOMETRY,
    );
    assert_eq!(
        eval(&tab, pinch_in),
        true,
        "a pinch in at the document's end"
    );
    eval(&tab, two_frames);
    let clamped = place().0;
    assert!(
        clamped + 20 < at_end,
        "the taller sheet clamped the reader's place ({at_end} to {clamped})"
    );
    assert_eq!(eval(&tab, pinch_out), true, "the pinch back out");
    until(
        &tab,
        &visible,
        "the note above the keyboard again after a pinch at the document's end",
        Duration::from_secs(5),
        NOTE_GEOMETRY,
    );
}

/// #s1253: a note on the document's last line, the keyboard up, and one tap on its Save. The press takes
/// the focus from the field, and the sheet used to grow back to the window's foot at once, before the
/// tap's mouseup: scrolled to its end, the taller sheet moved the note's card down, and Save got no
/// click (on the rig iPhone, both notes of twelve that were on the last paragraph). The one tap files
/// the note, and the sheet then fills the window again.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_saves_a_note_at_the_documents_end_on_one_tap() {
    one_tap_saves_a_note_at_the_documents_end(
        "mdrev-sheet-save-end",
        3300,
        "document.activeElement.blur()",
    );
}

/// The same tap where the press gives the focus to Save itself, as Chrome on Android does and iOS does
/// not: the sheet hears a focus come as well as one go.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_saves_a_note_at_the_documents_end_on_one_tap_that_focuses_save() {
    one_tap_saves_a_note_at_the_documents_end(
        "mdrev-sheet-save-focus",
        3301,
        "b.focus({ preventScroll: true })",
    );
}

/// `press` is what the tap's mousedown does with the focus: a script over `b`, the Save under it.
fn one_tap_saves_a_note_at_the_documents_end(world: &str, port: u16, press: &str) {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world(world);
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        port,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(eval(&tab, PRESS_REVIEW).as_str(), Some("more"));
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p')",
        "the review sheet, its document drawn",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    let two_frames = harness::TWO_FRAMES;
    assert_eq!(
        eval(
            &tab,
            "(function(){ var sc = document.querySelector('.review-sheet .doc p').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; if (!sc) return false; window.__sc = sc; sc.scrollTop = sc.scrollHeight; return sc.scrollTop > 0; })()"
        ),
        true,
        "the sheet scrolled to the guide's end"
    );
    eval(&tab, two_frames);
    start_a_note(
        &tab,
        "ps.filter(function(p){ return /^Berth 40 /.test(p.textContent); })[0]",
    );
    // The keyboard rises, as `a_note_stays_above_the_keyboard` raises it; the reader types, and is at
    // the document's end.
    eval(
        &tab,
        "(function(){ window.__kb = Math.round(innerHeight * 0.45); Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return innerHeight - window.__kb; } }); Object.defineProperty(visualViewport, 'offsetTop', { configurable: true, get: function () { return window.__kb; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    let visible = format!(
        "(function(){{ var g = JSON.parse({NOTE_GEOMETRY}); var top = g.scrollerTop, bottom = g.inner - g.kb; return g.focused && g.under && Math.abs(g.sheet[1] - bottom) <= 1 && g.save[0] >= top && g.save[1] <= bottom && g.saveHit; }})()"
    );
    until_the_note_rests(
        &tab,
        &visible,
        "the sheet ending above the keyboard, the note's Save in view",
        NOTE_GEOMETRY,
    );
    tab.type_str("ferry moved").unwrap();
    eval(
        &tab,
        "(function(){ window.__sc.scrollTop = window.__sc.scrollHeight; return true; })()",
    );
    eval(&tab, two_frames);
    until(
        &tab,
        &visible,
        "Save in view at the document's end",
        Duration::from_secs(5),
        NOTE_GEOMETRY,
    );
    // What the page hears of the tap, and where Save is as the sheet has changed under it: the case
    // proves nothing where the taller sheet moves no card.
    let at = eval(
        &tab,
        "(function(){ window.__heard = []; ['mousedown', 'focusout', 'mouseup', 'click'].forEach(function(k){ addEventListener(k, function(e){ var s = document.querySelector('.review-sheet-body').getBoundingClientRect(); window.__heard.push(k + ' ' + (e.target.className || e.target.localName) + ' sheet ' + Math.round(s.height)); }, true); }); var r = document.querySelector('.review-sheet .ann-draft .ann-composer-row button.primary').getBoundingClientRect(); return JSON.stringify([r.left + r.width / 2, r.top + r.height / 2, window.__sc.scrollHeight - window.__sc.clientHeight - window.__kb, Math.round(window.__sc.scrollTop)]); })()",
    );
    let at: Vec<f64> = serde_json::from_str(at.as_str().unwrap_or("[]")).unwrap();
    assert!(
        at[3] > at[2] + 40.0,
        "at the document's end the taller sheet would move the note's card: {at:?}"
    );
    // The rest of a phone's tap in one run, as iOS sends it (2 ms from mousedown to click on the rig
    // iPhone): the press takes the focus from the field, the listeners' microtasks run, and mouseup and
    // click go to what is under the finger by then. `finger_tap` sends the press and the lift by two
    // commands on Linux, with room for a frame between them, which a tap never has.
    eval(
        &tab,
        &format!("(async function(){{ var x = {}, y = {}, at = function(){{ return document.elementFromPoint(x, y); }}, send = function(el, k){{ el.dispatchEvent(new MouseEvent(k, {{ bubbles: true, composed: true, cancelable: true, clientX: x, clientY: y, button: 0 }})); }}; var b = at(); send(b, 'mousedown'); {press}; for (var i = 0; i < 5; i++) await Promise.resolve(); var up = at(); send(up, 'mouseup'); if (up === b) b.click(); else send(b.closest('.ann-draft'), 'click'); return up === b; }})()", at[0], at[1]),
    );
    until(
        &tab,
        "!document.querySelector('.review-sheet .ann-draft textarea')",
        "the note filed by the one tap on Save, its draft gone",
        Duration::from_secs(10),
        "JSON.stringify(window.__heard)",
    );
    // The keyboard goes down after the tap, as iOS's does, and the sheet fills the window.
    until(
        &tab,
        "(function(){ var s = document.querySelector('.review-sheet').getBoundingClientRect(), b = document.querySelector('.review-sheet-body').getBoundingClientRect(); return Math.abs(b.bottom - innerHeight) <= 1 && s.top <= 1; })()",
        "the sheet at the window's foot again, no field having the focus",
        Duration::from_secs(5),
        "JSON.stringify(document.querySelector('.review-sheet').getBoundingClientRect())",
    );
    let (mut notes, mut dirs) = (String::new(), vec![repo.join(".mdrev")]);
    while let Some(dir) = dirs.pop() {
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if f.path().is_dir() {
                dirs.push(f.path());
            } else {
                notes += &std::fs::read_to_string(f.path()).unwrap_or_default();
            }
        }
    }
    assert_eq!(
        notes.matches("ferry moved").count(),
        1,
        "the note filed once: {notes}"
    );
}

/// #s1255: a note started low in the preview pane itself, the keyboard up. The pane had no fit of its own,
/// so mdrev's box stood where the line was, under the keyboard: on the rig iPhone Save was covered in 8
/// notes of 12, and in 5 the whole field. The pane's document ends above the keyboard and the note is
/// brought into view, as in the review sheet; the pane itself stays, so what is under Safari's bar over
/// the keyboard is the pane and not the session behind it. The reader's own scroll is left alone while
/// they type, and with the keyboard down the document fills the pane again.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_pane_keeps_a_note_above_the_keyboard() {
    a_pane_keeps_a_note_above_the_keyboard("mdrev-pane-keyboard", 3302, (440, 956), "fixed", 0);
}

/// The same on an iPad held upright, where the pane lies over the session, 10px in from the window's edge.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn an_ipad_pane_over_the_session_keeps_a_note_above_the_keyboard() {
    a_pane_keeps_a_note_above_the_keyboard(
        "mdrev-pane-keyboard-ipad",
        3305,
        (1032, 1376),
        "fixed",
        10,
    );
}

/// And on a wide iPad held sideways, where the pane is a column beside the session, with a margin.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn an_ipad_pane_beside_the_session_keeps_a_note_above_the_keyboard() {
    a_pane_keeps_a_note_above_the_keyboard(
        "mdrev-pane-keyboard-wide",
        3306,
        (1376, 1032),
        "static",
        10,
    );
}

/// `placed` is how the pane's rules place it at `size`, and `edge` how far its foot stands from the
/// window's: the case is about that layout or says so.
fn a_pane_keeps_a_note_above_the_keyboard(
    world: &str,
    port: u16,
    size: (u32, u32),
    placed: &str,
    edge: i64,
) {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world(world);
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        port,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, size.0, size.1);
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1') && document.querySelectorAll('#previewBody .doc p').length > 30",
        "the guide in the pane, drawn",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(
            &tab,
            "getComputedStyle(document.querySelector('#preview')).position"
        )
        .as_str(),
        Some(placed),
        "how the pane is placed at {size:?}"
    );
    start_a_note_in(
        &tab,
        "#previewBody",
        "ps.find(function(p){ var r = p.getBoundingClientRect(); return r.top > H * 0.62 && r.bottom < H * 0.9 && /^Berth/.test(p.textContent); })",
    );
    let geometry = NOTE_GEOMETRY
        .replace(".review-sheet-body", "#previewBody")
        .replace("closest('.review-sheet')", "closest('#preview')")
        .replace(".review-sheet", "#previewBody");
    let before = eval(&tab, &geometry);
    let before: serde_json::Value = serde_json::from_str(before.as_str().unwrap_or("{}")).unwrap();
    let (inner, foot) = (
        before["inner"].as_i64().unwrap(),
        before["sheet"][1].as_i64().unwrap(),
    );
    assert!(
        before["save"][1].as_i64().unwrap_or(0) > inner - inner * 45 / 100 && inner - foot == edge,
        "the note's Save lies where the keyboard will be, the pane's document down to {edge}px from the window's foot: {before}"
    );
    // The keyboard rises, as `a_note_stays_above_the_keyboard` raises it.
    let raise = "(function(){ window.__kb = Math.round(innerHeight * 0.45); Object.defineProperty(visualViewport, 'height', { configurable: true, get: function () { return innerHeight - window.__kb; } }); Object.defineProperty(visualViewport, 'offsetTop', { configurable: true, get: function () { return window.__kb; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()";
    eval(&tab, raise);
    let visible = format!(
        "(function(){{ var g = JSON.parse({geometry}); var top = g.scrollerTop, bottom = g.inner - g.kb; return g.focused && g.under && Math.abs(g.sheet[1] - bottom) <= 1 && g.field[0] >= top && g.field[1] <= bottom && g.fieldHit && g.save[0] >= top && g.save[1] <= bottom && g.saveHit; }})()"
    );
    until_the_note_rests(
        &tab,
        &visible,
        "the pane's document ending above the keyboard, the note's field and its Save in view, the pane behind the keyboard",
        &geometry,
    );
    // Away by the reader's own scroll: the keyboard's next event at the same height leaves them there.
    let scroller = "(function(){ var sc = document.querySelector('#previewBody .ann-draft textarea').parentElement; while (sc && !(/(auto|scroll)/.test(getComputedStyle(sc).overflowY) && sc.scrollHeight > sc.clientHeight)) sc = sc.parentElement; return sc; })()";
    let away = eval(
        &tab,
        &format!("(function(){{ var sc = {scroller}; window.__was = sc.scrollTop; sc.scrollTop += 300; return Math.round(sc.scrollTop - window.__was); }})()"),
    )
    .as_i64()
    .unwrap();
    assert!(
        away > 150,
        "the pane's document scrolled by the reader: {away}"
    );
    eval(
        &tab,
        "(function(){ visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    eval(&tab, harness::TWO_FRAMES);
    assert_eq!(
        eval(
            &tab,
            &format!("Math.round({scroller}.scrollTop - window.__was)")
        )
        .as_i64()
        .unwrap(),
        away,
        "the pane left where the reader scrolled it while typing"
    );
    // A pinch, the note scrolled out of view: nothing moves while the page is zoomed, and back at a scale
    // of 1 the note is brought into view once, as in the review sheet. The reader is by the document's
    // start, clear of its end, where the pane at its whole height clamps their place (the step after).
    let place = || -> (i64, i64) {
        let v = eval(
            &tab,
            &format!("(function(){{ var sc = {scroller}; return JSON.stringify([Math.round(sc.scrollTop), Math.round(sc.scrollHeight - sc.clientHeight)]); }})()"),
        );
        let v: Vec<i64> = serde_json::from_str(v.as_str().unwrap_or("[]")).unwrap();
        (v[0], v[1])
    };
    let pinch_in = "(function(){ Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 1.6; } }); visualViewport.dispatchEvent(new Event('resize')); return true; })()";
    let pinch_out = "(function(){ delete visualViewport.scale; visualViewport.dispatchEvent(new Event('resize')); return visualViewport.scale === 1; })()";
    let kb = eval(&tab, "window.__kb").as_i64().unwrap();
    eval(
        &tab,
        &format!("(function(){{ {scroller}.scrollTop = 20; return true; }})()"),
    );
    let (away, end) = place();
    assert!(
        away == 20 && away + kb + 40 <= end && eval(&tab, &visible) == false,
        "scrolled to {away} of {end}, clear of the clamp, the note out of view: {}",
        eval(&tab, &geometry)
    );
    assert_eq!(eval(&tab, pinch_in), true, "a pinch in");
    eval(&tab, harness::TWO_FRAMES);
    assert_eq!(
        place().0,
        away,
        "the pane left where the reader scrolled it while the page is zoomed"
    );
    assert_eq!(eval(&tab, pinch_out), true, "the pinch back out");
    until_the_note_rests(
        &tab,
        &visible,
        "the note brought into view once, back at a scale of 1",
        &geometry,
    );
    // The reader at the document's end: the raise comes off while the page is zoomed, so the end moves up by
    // it and takes them along, by that and no more, and back at a scale of 1 the note is above the keyboard
    // again. Each place is read once the pane stands as that reading needs it (#s1395).
    let filled = format!("Math.round(document.querySelector('#previewBody').getBoundingClientRect().bottom) === {foot} && document.querySelector('#preview').style.paddingBottom === ''");
    let stands = || {
        eval(&tab, &format!("(function(){{ var sc = {scroller}, b = document.querySelector('#previewBody').getBoundingClientRect(); return JSON.stringify({{ place: Math.round(sc.scrollTop), end: sc.scrollHeight - sc.clientHeight, foot: Math.round(b.bottom), height: Math.round(b.height), raise: document.querySelector('#preview').style.paddingBottom, scale: visualViewport.scale }}); }})()"))
            .to_string()
    };
    eval(
        &tab,
        &format!(
            "(function(){{ var sc = {scroller}; sc.scrollTop = sc.scrollHeight; return true; }})()"
        ),
    );
    eval(&tab, harness::TWO_FRAMES);
    until(
        &tab,
        &format!("(function(){{ var sc = {scroller}, foot = document.querySelector('#previewBody').getBoundingClientRect().bottom; return Math.abs(sc.scrollHeight - sc.clientHeight - sc.scrollTop) <= 1 && Math.abs(foot - (innerHeight - window.__kb)) <= 1; }})()"),
        "the reader at the document's end, the pane's document above the keyboard",
        Duration::from_secs(5),
        &geometry,
    );
    let (at_end, raised) = (place().0, stands());
    assert_eq!(
        eval(&tab, pinch_in),
        true,
        "a pinch in at the document's end"
    );
    // Read after two frames and no later: a raise that comes off late is a fault.
    eval(&tab, harness::TWO_FRAMES);
    let (clamped, zoomed) = (place().0, stands());
    assert_eq!(
        eval(&tab, &filled),
        true,
        "the raise off while the page is zoomed\nraised {raised}\nzoomed {zoomed}"
    );
    assert!(
        (at_end - clamped - (kb - edge)).abs() <= 1,
        "the reader moved by the raise alone, {}px: {at_end} to {clamped}\nraised {raised}\nzoomed {zoomed}",
        kb - edge
    );
    assert_eq!(eval(&tab, pinch_out), true, "the pinch back out");
    until(
        &tab,
        &visible,
        "the note above the keyboard again after a pinch at the document's end",
        Duration::from_secs(5),
        &geometry,
    );
    // The keyboard put away: the document fills the pane again, and nothing of the fit is left on it.
    eval(
        &tab,
        "(function(){ delete visualViewport.height; delete visualViewport.offsetTop; window.__kb = 0; document.activeElement.blur(); visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    until(
        &tab,
        &filled,
        "the pane's document at the window's foot again once the keyboard is down",
        Duration::from_secs(5),
        &geometry,
    );
    // The focus leaves the field and no click follows (a press that ends elsewhere, #s1253's review): the
    // pane fills again by itself, whatever the keyboard says.
    let refocus = "(function(){ document.querySelector('#previewBody .ann-draft textarea').focus({ preventScroll: true }); return true; })()";
    let again = |why: &str| {
        eval(&tab, refocus);
        eval(&tab, raise);
        until(&tab, &visible, why, Duration::from_secs(5), &geometry);
    };
    again("the note above the keyboard a second time");
    eval(
        &tab,
        "(function(){ document.activeElement.blur(); return true; })()",
    );
    until(
        &tab,
        &filled,
        "the pane's document at the window's foot once the focus has left the field, with no click",
        Duration::from_secs(5),
        &geometry,
    );
    // A trackpad comes with the keyboard up, and the pointer is fine: the pane isn't kept any more, and the
    // raise goes with the keyboard's next word (#s1256: it stayed until the document went).
    again("the note above the keyboard a third time");
    harness::touch_screen(&tab, false);
    until(
        &tab,
        "!matchMedia('(pointer: coarse)').matches",
        "the pointer turned fine",
        Duration::from_secs(5),
        &geometry,
    );
    eval(
        &tab,
        "(function(){ delete visualViewport.height; delete visualViewport.offsetTop; window.__kb = 0; visualViewport.dispatchEvent(new Event('resize')); return true; })()",
    );
    until(
        &tab,
        &filled,
        "the pane's document at the window's foot once the pointer is fine",
        Duration::from_secs(5),
        &geometry,
    );
}

/// The review of 491330b6 (#s627): a pinch while the reader types on a phone reader. iOS lifts the
/// page by scrolling it (here 120px, the document made taller so it can) and the ride moves the view
/// back over the scroll; a pinch makes the ride let go, so the view sits 120px up until the scale is 1
/// again and the ride holds it once more. The view's rest is read as typing starts and not during the
/// pinch, so back at a scale of 1 the sheet's foot meets the keyboard's top. Red on 491330b6, which read
/// the rest again during the pinch and left the foot 120px under the keyboard.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_phone_review_sheet_keeps_a_note_above_the_keyboard_through_a_pinch_while_the_reader_types() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-sheet-pinch");
    lengthen_guide(&repo);
    let m = Monitor::spawn_with(
        Kind::V1,
        3353,
        &base,
        Some(&stores),
        true,
        &[("MDREV_STATE_DIR", &state.display().to_string())],
    );
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    open_shell(&m, &tab);
    assert_eq!(
        eval(
            &tab,
            "matchMedia('(pointer: coarse)').matches && document.getElementById('sessionView').classList.contains('pl-phone')"
        ),
        true,
        "a phone reader on a touch screen, where the ride holds the view"
    );
    open_guide(&tab, &repo);
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host h1') && {REVIEW_OFFERED}"),
        "the guide in the pane, with its Review control",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&tab, PRESS_REVIEW).as_str(),
        Some("more"),
        "on a phone, Review is a row of the head's More menu (#s735)"
    );
    until(
        &tab,
        "!!document.querySelector('.review-sheet .mdrev-host h1') && !!document.querySelector('.review-sheet .doc p')",
        "the review sheet, its document drawn",
        Duration::from_secs(30),
        "(document.querySelector('.review-sheet') || {innerText: 'no sheet'}).innerText.slice(0, 200)",
    );
    // iOS's lift as a scroll of the page, heard by the ride at once; then a pinch and back. What the
    // view's top read at each step is kept, so the case shows the scenario happened.
    let pinched = "(function(){ var top = function () { return Math.round(document.getElementById('sessionView').getBoundingClientRect().top); }; var seen = { rest: top() }; document.documentElement.style.height = '3000px'; document.body.style.height = '3000px'; scrollTo(0, 120); dispatchEvent(new Event('scroll')); visualViewport.dispatchEvent(new Event('resize')); seen.lifted = top(); seen.scrolled = scrollY; Object.defineProperty(visualViewport, 'scale', { configurable: true, get: function () { return 1.6; } }); visualViewport.dispatchEvent(new Event('resize')); seen.pinched = top(); delete visualViewport.scale; visualViewport.dispatchEvent(new Event('resize')); seen.back = top(); window.__pinch = seen; return true; })()";
    a_note_stays_above_the_keyboard(&tab, true, Some((pinched, 0, 0)));
    let seen = eval(&tab, "JSON.stringify(window.__pinch)");
    let seen: serde_json::Value = serde_json::from_str(seen.as_str().unwrap_or("{}")).unwrap();
    let rest = seen["rest"].as_i64().unwrap_or(i64::MIN);
    assert!(
        seen["scrolled"] == 120
            && seen["lifted"].as_i64() == Some(rest)
            && seen["pinched"].as_i64() == Some(rest - 120)
            && seen["back"].as_i64() == Some(rest),
        "the page lifted 120px, the ride holding the view at its rest, letting go during the pinch and holding it again after: {seen}"
    );
}

// ── #s13: every text file through mdrev, as source code when it is not Markdown ──────────────

/// A 1×1 transparent PNG.
const PNG_1X1: [u8; 67] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// Held code: a Python file the session attached WITH its text, so the pane holds it for mdrev.
const HELPER: &str = "# a helper\ndef add(x, y):\n    \"\"\"Sum.\"\"\"\n    return x + y\n";

/// The `fixture` checkout plus `src/app.ts` committed twice (a history), and beside it a binary, an
/// image and an HTML page; the session READ each of those four (stamped paths in tool heads) and
/// carries `helper.py` as an attachment with its text.
fn code_fixture(name: &str) -> (PathBuf, Stores, PathBuf) {
    let (base, stores, repo) = fixture(name);
    let git = |args: &[&str]| {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/app.ts"), "export const a = 1;\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "app one"]);
    std::fs::write(
        repo.join("src/app.ts"),
        "// the app\nexport const a = 2;\nexport function add(x: number, y: number): number {\n  return x + y;\n}\n",
    )
    .unwrap();
    git(&["commit", "-qam", "app two"]);
    std::fs::write(repo.join("docs/blob.bin"), [0xff, 0xfe, 0x00, 0x01, 0x02]).unwrap();
    std::fs::write(repo.join("docs/pic.png"), PNG_1X1).unwrap();
    std::fs::write(
        repo.join("docs/page.html"),
        "<!doctype html><title>Page</title><h1>A page</h1>\n",
    )
    .unwrap();
    let path = |rel: &str| repo.join(rel).display().to_string();
    let helper = path("scratch/helper.py");
    let attachment = format!(
        "{{\"type\":\"attachment\",\"timestamp\":\"{ts}\",\"attachment\":{{\"type\":\"file\",\"filename\":\"{helper}\",\"displayPath\":\"helper.py\",\"content\":{{\"type\":\"text\",\"file\":{{\"filePath\":\"{helper}\",\"content\":{text},\"numLines\":4,\"startLine\":1,\"totalLines\":4}}}}}}}}\n",
        ts = at("00:14"),
        text = serde_json::to_string(HELPER).unwrap(),
    );
    let mut jsonl = user_at("read the code and the files beside it", &at("00:10"));
    for (i, rel) in [
        "src/app.ts",
        "docs/blob.bin",
        "docs/pic.png",
        "docs/page.html",
    ]
    .iter()
    .enumerate()
    {
        let id = format!("c{i}");
        jsonl += &read_tool_at(&id, &path(rel), &at(&format!("00:1{i}")));
        jsonl += &tool_result_at(&id, &at(&format!("00:1{i}")));
    }
    jsonl += &attachment;
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    (base, stores, repo)
}

fn open_path(tab: &headless_chrome::Tab, abs: &str) {
    let found = eval(
        tab,
        &format!("(function(){{ var e = document.querySelector('[data-reference-path={abs:?}]'); if (!e) return false; e.click(); return true; }})()"),
    );
    assert_eq!(found.as_bool(), Some(true), "a stamped reference to {abs}");
}

/// What mdrev drew in the pane: its source view (rows, numbers, highlighted spans) or a document.
const SOURCE: &str = "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); if (!h) return null; var v = h.querySelector('.source-view'); return JSON.stringify({ source: !!v, doc: !!h.querySelector('article.doc'), rows: v ? v.querySelectorAll('.src-line').length : 0, first: v && v.querySelector('.src-num') ? v.querySelector('.src-num').getAttribute('data-n') : null, copied: v && v.querySelector('.src-num') ? v.querySelector('.src-num').textContent : null, coloured: v ? v.querySelectorAll('span[style*=\"--shiki\"], span[style*=\"color\"]').length : 0, text: v ? v.innerText : '', root: (document.querySelector('.mdrev-pane') || {dataset: {}}).dataset.root || null }); })()";

fn source(tab: &headless_chrome::Tab) -> serde_json::Value {
    eval(tab, SOURCE)
        .as_str()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// What each picture of the pane's document shows: the words in its place, whether they are drawn,
/// whether the wait still runs, and whether the picture itself is there.
const PICTURES: &str = "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); if (!h) return '[]'; return JSON.stringify([...h.querySelectorAll('.mdv-canvas-image')].map(function(c){ var s = c.querySelector('.mdv-canvas-stage'), w = getComputedStyle(s, '::before'); return { says: s.getAttribute('data-mdv-missing') || '', shown: w.display === 'block' && w.content !== 'none' && w.content !== 'normal' && w.visibility === 'visible' && w.opacity !== '0' && s.getBoundingClientRect().height > 10, waits: getComputedStyle(s, '::after').animationName !== 'none', there: [...s.querySelectorAll('img')].some(function(i){ return i.naturalWidth > 0; }) }; })); })()";

/// The pane's pictures once each is there or has its words drawn, and none waits any more.
fn settled_pictures(tab: &headless_chrome::Tab, count: usize) -> Vec<serde_json::Value> {
    until(
        tab,
        &format!("(function(p){{ return p.length === {count} && p.every(function(e){{ return !e.waits && (e.there || e.shown); }}); }})(JSON.parse({PICTURES}))"),
        "every picture to be there or to say that it can't be shown, with no wait left running",
        Duration::from_secs(30),
        PICTURES,
    );
    serde_json::from_str(eval(tab, PICTURES).as_str().unwrap()).unwrap()
}

/// #s1393: a picture that can't be shown says so and names its file. Until mdrev 1.1.107 a wait ran
/// in its place without end. In Markdown a transcript carries, no picture has a folder to be read
/// from. In a file, one that is gone is refused, since the monitor offers none that isn't there, and
/// so is one outside the checkout, there or not: mdrev never asks for a path that climbs out. The one
/// that is there is drawn.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_picture_the_pane_cannot_show_says_so_and_names_its_file() {
    let _serial = serial();
    drop(mdrev_cli());
    let (base, stores, repo) = fixture("mdrev-pictures");
    std::fs::write(repo.join("docs/here.png"), PNG_1X1).unwrap();
    std::fs::write(repo.parent().unwrap().join("outside.png"), PNG_1X1).unwrap();
    std::fs::write(
        repo.join("docs/pictures.md"),
        "# Pictures\n\n![here](here.png)\n\n![gone](gone.png)\n\n![outside](../../outside.png)\n",
    )
    .unwrap();
    let pictures = repo.join("docs/pictures.md").display().to_string();
    let notes = repo.join("NOTES.md").display().to_string();
    let attachment = format!(
        "{{\"type\":\"attachment\",\"timestamp\":\"{ts}\",\"attachment\":{{\"type\":\"file\",\"filename\":\"{notes}\",\"displayPath\":\"NOTES.md\",\"content\":{{\"type\":\"text\",\"file\":{{\"filePath\":\"{notes}\",\"content\":{text},\"numLines\":3,\"startLine\":1,\"totalLines\":3}}}}}}}}\n",
        ts = at("00:04"),
        text = serde_json::to_string("# Field notes\n\n![a plate](plates/held.png)\n").unwrap(),
    );
    let jsonl = [
        user_at("read the pictures and the notes", &at("00:01")),
        read_tool_at("t1", &pictures, &at("00:02")),
        tool_result_at("t1", &at("00:03")),
        attachment,
    ]
    .concat()
    .replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let m = Monitor::spawn(Kind::V1, 4159, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);

    // The file it names, where it says so and that is drawn.
    let refused = |picture: &serde_json::Value| -> String {
        assert_eq!(picture["shown"].as_bool(), Some(true), "drawn: {picture}");
        assert_eq!(picture["there"].as_bool(), Some(false), "{picture}");
        let says = picture["says"].as_str().unwrap_or("");
        says.strip_prefix("This picture cannot be shown here: ")
            .unwrap_or_else(|| panic!("it says that it can't be shown: {picture}"))
            .to_string()
    };
    open_notes(&tab);
    let held = refused(&settled_pictures(&tab, 1)[0]);
    // The monitor's own name for the document's folder stands before the path as it was written.
    assert!(held.ends_with("/plates/held.png"), "{held}");

    open_path(&tab, &pictures);
    let file = settled_pictures(&tab, 3);
    assert_eq!(
        (file[0]["there"].as_bool(), file[0]["says"].as_str()),
        (Some(true), Some("")),
        "the picture that is there is drawn, with no words in its place: {}",
        file[0]
    );
    assert_eq!(refused(&file[1]), "docs/gone.png");
    assert_eq!(refused(&file[2]), "../../outside.png");
}

/// #s1428: a document that names many pictures by long paths is asked about in one call of the
/// viewer's, up to 500 targets and 256 KiB, each picture's path twice since mdrev 1.1.108. The monitor
/// takes such a call whole. Over its limit it answers 413, which the viewer takes as its answer: every
/// picture and link of the document read as refused. In the pane and in a tab of its own, which asks
/// under the other prefix.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_document_with_hundreds_of_pictures_keeps_them_and_its_links() {
    let _serial = serial();
    drop(mdrev_cli());
    let (base, stores, repo) = fixture("mdrev-many-pictures");
    let folder = "a-folder-whose-name-is-long-enough-that-the-paths-of-its-pictures-add-up";
    const COUNT: usize = 360;
    std::fs::create_dir_all(repo.join("docs").join(folder)).unwrap();
    std::fs::write(repo.join("docs/next.md"), "# Next\n").unwrap();
    let mut text = "# Many pictures\n\n[the next one](next.md)\n".to_string();
    let mut named = 0;
    for i in 0..COUNT {
        let picture = format!("{folder}/a-picture-of-the-series-number-{i:03}.png");
        std::fs::write(repo.join("docs").join(&picture), PNG_1X1).unwrap();
        named += "docs/".len() + picture.len();
        text += &format!("\n![{i}]({picture})\n");
    }
    assert!(
        named < 64 * 1024 && 2 * named > 64 * 1024,
        "over 64 KiB only as each path is sent twice: {named}"
    );
    std::fs::write(repo.join("docs/many.md"), text).unwrap();
    let many = repo.join("docs/many.md").display().to_string();
    let jsonl = [
        user_at("read the pictures", &at("00:01")),
        read_tool_at("t1", &many, &at("00:02")),
        tool_result_at("t1", &at("00:03")),
    ]
    .concat()
    .replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let m = Monitor::spawn(Kind::V1, 4160, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    until(
        &tab,
        "!!document.querySelector('[data-reference-path]')",
        "the document's stamped path",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    open_path(&tab, &many);
    // Refused is what the viewer marks once it has its answer, a link and a picture alike.
    let whole = |tab: &headless_chrome::Tab, host: &str| {
        let seen = format!("(function(){{ var h = document.querySelector({host:?}); if (!h) return '{{}}'; var i = [...h.querySelectorAll('.doc img')]; return JSON.stringify({{ pictures: i.length, first: !!i[0] && i[0].naturalWidth > 0, refused: h.querySelectorAll('.doc [data-mdv-refused]').length, said: h.querySelectorAll('.doc [data-mdv-missing]').length }}); }})()");
        until(
            tab,
            &format!("(function(s){{ return s.pictures === {COUNT} && (s.first || s.refused > 0); }})(JSON.parse({seen}))"),
            "the pictures' document to have its answer",
            Duration::from_secs(60),
            &seen,
        );
        let seen: serde_json::Value =
            serde_json::from_str(eval(tab, &seen).as_str().unwrap()).unwrap();
        assert_eq!(
            (
                seen["first"].as_bool(),
                seen["refused"].as_u64(),
                seen["said"].as_u64()
            ),
            (Some(true), Some(0), Some(0)),
            "{host}: no picture and no link is refused: {seen}"
        );
    };
    whole(&tab, "#previewBody .mdrev-host");
    open_in_a_tab(&tab);
    whole(
        &opened_tab(&browser),
        "#detachedView > .detached-doc.mdrev-host",
    );
}

/// #s352: a page outlives the monitor that served it. After an upgrade that moved the mdrev pin, a
/// page loaded before it names a bundle the monitor no longer serves (a 404), and the pane showed a
/// Markdown file as raw text (Hong's screenshot, 2026-11-03). The page here names a release this
/// monitor does not carry, as such a page does: the pane still mounts mdrev, the release the monitor
/// serves now (read off `/markdown`); it says once that the monitor was updated; and the next
/// document does not say it again.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn a_page_older_than_its_monitor_still_shows_markdown_in_mdrev() {
    let _serial = serial();
    drop(mdrev_cli()); // the guide's history runs the pinned CLI under node
    let (base, stores, repo) = fixture("mdrev-stale-page");
    let m = Monitor::spawn(Kind::V1, 3096, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    // What a page loaded from an earlier release names: a bundle this monitor answers 404.
    eval(&tab, "document.body.dataset.mdrev = '0.0.1'; 'ok'");
    eval(
        &tab,
        "window.__toasts = []; new MutationObserver(function () { window.__toasts.push(document.getElementById('toast').textContent); }).observe(document.getElementById('toast'), { childList: true, characterData: true, subtree: true }); 'ok'",
    );
    let updated = "window.__toasts.filter(function (t) { return /Agent Monitor was updated/.test(t); }).length";
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "mdrev to render the guide from the release the monitor serves",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(h1(&tab), "The guide");
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#previewBody pre.artifact-text').length"
        )
        .as_i64(),
        Some(0),
        "mdrev's document, not the pane's plain text"
    );
    assert_eq!(
        eval(&tab, "document.body.dataset.mdrev").as_str(),
        Some(mdrev_pin().as_str()),
        "the page now names the release the monitor serves"
    );
    until(
        &tab,
        &format!("{updated} > 0"),
        "the pane to say the monitor was updated",
        Duration::from_secs(10),
        "JSON.stringify(window.__toasts)",
    );
    open_notes(&tab);
    until(
        &tab,
        "(document.querySelector('#previewBody .mdrev-host h1') || {}).textContent === 'Field notes'",
        "mdrev to render the held notes",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&tab, updated).as_i64(),
        Some(1),
        "said once, not on every document: {}",
        eval(&tab, "JSON.stringify(window.__toasts)")
    );
}

/// #s13: a source file on disk opens in mdrev 1.1.21's source view — highlighted, its lines
/// numbered, never rendered as a document — over the file's own checkout, and with nothing of notes
/// or shared review, which mdrev does not do on code.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn mdrev_shows_a_local_code_file_as_highlighted_numbered_source() {
    let _serial = serial();
    drop(mdrev_cli()); // the file's history runs the pinned CLI under node
    let (base, stores, repo) = code_fixture("mdrev-code-local");
    let m = Monitor::spawn(Kind::V1, 3070, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_path(&tab, &repo.join("src/app.ts").display().to_string());
    until(
        &tab,
        "document.querySelectorAll('#previewBody .mdrev-host .source-view .src-line').length > 0",
        "mdrev to show src/app.ts as source",
        Duration::from_secs(30),
        PANE,
    );
    // The colours come after the rows: mdrev fetches the language's grammar on demand, and on a
    // slower machine (CI's Linux runner) the first rows are drawn plain until it lands.
    until(
        &tab,
        "document.querySelectorAll('#previewBody .mdrev-host .source-view span[style*=\"--shiki\"], #previewBody .mdrev-host .source-view span[style*=\"color\"]').length > 0",
        "mdrev to highlight src/app.ts",
        Duration::from_secs(30),
        PANE,
    );
    let seen = source(&tab);
    assert_eq!(seen["source"], true, "the source view: {seen}");
    assert_eq!(seen["doc"], false, "never rendered as a document: {seen}");
    assert_eq!(seen["first"], "1", "its lines are numbered: {seen}");
    assert_eq!(
        seen["copied"], "",
        "and the number is drawn, never part of the copied text: {seen}"
    );
    assert!(
        seen["coloured"].as_i64().unwrap_or(0) > 0,
        "highlighted by its language: {seen}"
    );
    assert!(
        seen["text"]
            .as_str()
            .unwrap_or("")
            .contains("export function add"),
        "the file as it stands: {seen}"
    );
    assert_eq!(
        seen["root"].as_str(),
        Some(repo.display().to_string().as_str()),
        "the whole viewer, over the file's checkout: {seen}"
    );
    assert_ne!(
        eval(&tab, NOTES_CONTROL).as_str(),
        Some("shown"),
        "no notes on code"
    );
    assert_eq!(
        eval(&tab, NOTE_INVITE).as_i64(),
        Some(0),
        "and no invitation to file one"
    );
    assert_eq!(
        eval(&tab, "(function(){ var b = document.querySelector('.preview-review'); return !b || b.hidden; })()")
            .as_bool(),
        Some(true),
        "no shared review on code: it is threads on a document's notes"
    );
    // #s26 (mdrev 1.1.23): the display menu reaches the source view — its text-size step makes the
    // code larger in OUR pane, where no host rule stands in its way. Through mdrev's own control,
    // as a reader would: its Aa, then "larger".
    let size = "(function(){ var v = document.querySelector('#previewBody .mdrev-host .source-view'); return v ? getComputedStyle(v).fontSize : 'none'; })()";
    let before = eval(&tab, size).as_str().unwrap_or("").to_string();
    let pressed = eval(
        &tab,
        "(function(){ var aa = [...document.querySelectorAll('#previewBody .mdrev-host button')].find(function (b) { return b.textContent === 'Aa'; }); if (!aa) return 'no Aa'; aa.click(); return 'opened'; })()",
    );
    assert_eq!(
        pressed.as_str(),
        Some("opened"),
        "mdrev's display control is on the pane's toolbar"
    );
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host .display-menu .size-large')",
        "mdrev's display menu",
        Duration::from_secs(10),
        PANE,
    );
    eval(
        &tab,
        "(function(){ document.querySelector('#previewBody .mdrev-host .display-menu .size-large').closest('button').click(); return 'ok'; })()",
    );
    until(
        &tab,
        &format!("{size} !== {before:?}"),
        "the source view's text to grow",
        Duration::from_secs(10),
        PANE,
    );
    let after = eval(&tab, size).as_str().unwrap_or("").to_string();
    let px = |s: &str| s.trim_end_matches("px").parse::<f64>().unwrap_or(0.0);
    assert!(
        px(&after) > px(&before),
        "the larger step makes the code larger in the pane: {before} -> {after}"
    );
}

/// #s13: what the pane does NOT hand mdrev stays exactly as it was — and held code goes to mdrev as
/// source. Text the transcript carries (`helper.py`) opens in mdrev's source view as a reader; a
/// binary still offers its download, an image is still drawn, and an HTML page still renders as a
/// page (the owner, 2026-10-06: "html pages render as pages, no need to send to mdrev").
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_pane_hands_mdrev_held_code_and_keeps_its_own_view_of_the_rest() {
    let _serial = serial();
    let (base, stores, repo) = code_fixture("mdrev-code-rest");
    let m = Monitor::spawn(Kind::V1, 3071, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_notes(&tab);
    // The source itself, not any row: mdrev draws one row saying "loading…" before the text
    // arrives, and a wait for a row ended on it twice on CI's Linux runner (#s786).
    until(
        &tab,
        "(function(){ var v = document.querySelector('#previewBody .mdrev-host .source-view'); return !!v && v.innerText.indexOf('def add') >= 0; })()",
        "mdrev to show the held helper.py as source",
        Duration::from_secs(30),
        PANE,
    );
    let seen = source(&tab);
    assert_eq!(
        (&seen["doc"], &seen["root"]),
        (&serde_json::json!(false), &serde_json::json!("held")),
        "held text, by its real name, is code: {seen}"
    );
    assert!(
        seen["text"].as_str().unwrap_or("").contains("def add"),
        "{seen}"
    );

    let open = |rel: &str, ready: &str, what: &str| {
        open_path(&tab, &repo.join(rel).display().to_string());
        until(&tab, ready, what, Duration::from_secs(20), PANE);
        assert_eq!(
            eval(
                &tab,
                "document.querySelectorAll('#previewBody .mdrev-host').length"
            )
            .as_i64(),
            Some(0),
            "{rel} is not handed to mdrev"
        );
    };
    open(
        "docs/blob.bin",
        "!!document.querySelector('#previewBody .preview-download')",
        "the binary's download, as before",
    );
    open(
        "docs/pic.png",
        "!!document.querySelector('#previewBody img.artifact-image')",
        "the image, drawn by the pane",
    );
    open(
        "docs/page.html",
        "!!document.querySelector('#previewBody iframe.artifact-html-frame')",
        "the HTML page, rendered as a page",
    );
}

/// On a phone (#s735, upright as sideways): whether the pane head's More menu lists print, and where a
/// tap at the row's centre lands; `hidden` when More or the row is not drawn. The menu is closed again.
const PRINT_ROW: &str = "(function(){ var m = document.querySelector('#preview .preview-more'); if (!m || !m.offsetWidth) return 'hidden'; m.click(); var row = document.querySelector('#preview .preview-more-menu [data-preview-more=\"print\"]'), seen = 'hidden'; if (row && row.offsetWidth) { var r = row.getBoundingClientRect(), hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); seen = r.right > innerWidth || r.left < 0 || r.bottom > innerHeight ? 'off-screen' : hit && row.contains(hit) ? 'shown' : 'covered by ' + (hit ? hit.className : 'nothing'); } m.click(); return seen; })()";

/// Whether the pane head's print control is offered, and where a tap at its centre lands — the
/// control itself, or what covers it. `hidden` when it is not drawn.
const PRINT_CONTROL: &str = "(function(){ var b = document.querySelector('#previewHead .preview-print, .preview-head .preview-print'); if (!b || b.hidden || !b.offsetWidth) return 'hidden'; var r = b.getBoundingClientRect(); if (r.right > innerWidth || r.left < 0) return 'off-screen'; var hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return hit && b.contains(hit) ? 'shown' : 'covered by ' + (hit ? hit.className : 'nothing'); })()";

/// #s30, the owner: "for markdown, in mdrev, I actually think print still makes sense, though we
/// have to make sure we can fit the icon on the toolbar". mdrev's own toolbar prints — on a phone
/// from its Aa menu since 1.1.24 (#s31) — and a held reader has no toolbar at all. There the pane
/// head offers mdrev's own print (`mounted.print()`) for a Markdown document — on screen and
/// hit-tested at a phone's width, beside the head's other controls — and nothing for a code file.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_pane_prints_a_markdown_document_where_mdrev_offers_no_print() {
    let _serial = serial();
    drop(mdrev_cli());
    // The guide (a file) and the carried notes (held), plus a code file read after them.
    let (base, stores, repo) = fixture("mdrev-print");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join("src/app.ts"), "export const a = 1;\n").unwrap();
    let session = stores.root.join("claude/-r").join(format!("{SID}.jsonl"));
    let mut jsonl = std::fs::read_to_string(&session).unwrap();
    let code = repo.join("src/app.ts").display().to_string();
    jsonl += &read_tool_at("c1", &code, &at("00:05"));
    jsonl += &tool_result_at("c1", &at("00:05"));
    stores.claude_session(SID, &jsonl);
    let m = Monitor::spawn(Kind::V1, 3077, &base, Some(&stores), true);
    let stub_print =
        "window.__printed = 0; window.print = function () { window.__printed++; }; 'ok'";

    // A phone: the guide (a file, mdrev's whole viewer in its phone layout).
    let (_phone_browser, phone) = chrome_tab();
    harness::phone(&phone, 390, 844);
    open_shell(&m, &phone);
    eval(&phone, stub_print);
    open_path(&phone, &repo.join("docs/guide.md").display().to_string());
    until(
        &phone,
        "!!document.querySelector('#previewBody .mdrev-host article.doc')",
        "the guide in mdrev on a phone",
        Duration::from_secs(30),
        PANE,
    );
    // #s31 (mdrev 1.1.24): a file prints from mdrev's own Aa menu on a phone, so the pane adds no
    // second print control there.
    let opened = eval(
        &phone,
        "(function(){ var aa = [...document.querySelectorAll('#previewBody .mdrev-host button')].find(function (b) { return b.textContent === 'Aa'; }); if (!aa) return 'no Aa'; aa.click(); return 'opened'; })()",
    );
    assert_eq!(
        opened.as_str(),
        Some("opened"),
        "mdrev's display menu on a phone"
    );
    until(
        &phone,
        "(function(){ var b = document.querySelector('#previewBody .mdrev-host .display-print-btn'); return !!b && !!b.offsetWidth; })()",
        "mdrev's own print in its Aa menu on a phone",
        Duration::from_secs(10),
        PANE,
    );
    eval(
        &phone,
        "document.querySelector('#previewBody .mdrev-host .display-print-btn').click(); 'ok'",
    );
    until(
        &phone,
        "window.__printed === 1",
        "mdrev's print to run from its menu",
        Duration::from_secs(10),
        "String(window.__printed)",
    );
    assert_eq!(
        eval(&phone, &format!("{PRINT_CONTROL} + ' ' + {PRINT_ROW}")).as_str(),
        Some("hidden hidden"),
        "no second print control in the pane head, nor in its More menu"
    );
    // A held reader on a phone has no mdrev toolbar: the pane's own print, a row of the head's More
    // menu (#s735), on screen and on top at 390px.
    eval(
        &phone,
        "window.__printed = 0; document.querySelector('[data-attachment-action=\"preview\"]').click(); 'ok'",
    );
    until(
        &phone,
        "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); return !!h && h.dataset.root === 'held'; })()",
        "the carried notes, held, on a phone",
        Duration::from_secs(30),
        PANE,
    );
    until(
        &phone,
        &format!("{PRINT_ROW} === 'shown'"),
        "the pane's print, a row of its More menu, on screen and on top, at 390px",
        Duration::from_secs(10),
        &format!("{PRINT_ROW} + ' | ' + {PANE}"),
    );
    eval(
        &phone,
        "document.querySelector('#preview .preview-more').click(); document.querySelector('#preview .preview-more-menu [data-preview-more=\"print\"]').click(); 'ok'",
    );
    until(
        &phone,
        "window.__printed === 1",
        "mdrev's print to run from the pane",
        Duration::from_secs(10),
        "String(window.__printed)",
    );
    // A code file offers no print.
    open_path(&phone, &repo.join("src/app.ts").display().to_string());
    until(
        &phone,
        "!!document.querySelector('#previewBody .mdrev-host .source-view')",
        "the code file as source",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&phone, &format!("{PRINT_CONTROL} + ' ' + {PRINT_ROW}")).as_str(),
        Some("hidden hidden"),
        "no print for code"
    );

    // A desktop: the guide has mdrev's own print on its toolbar, so the pane adds none; the notes
    // the transcript carried (gone from disk, so held) are a reader with no toolbar, and get it.
    let (_desk_browser, desk) = chrome_tab();
    open_shell(&m, &desk);
    eval(&desk, stub_print);
    open_path(&desk, &repo.join("docs/guide.md").display().to_string());
    until(
        &desk,
        "!!document.querySelector('#previewBody .mdrev-host article.doc')",
        "the guide in mdrev on a desktop",
        Duration::from_secs(30),
        PANE,
    );
    assert_eq!(
        eval(&desk, PRINT_CONTROL).as_str(),
        Some("hidden"),
        "mdrev's own toolbar prints a file on a desktop"
    );
    eval(
        &desk,
        "document.querySelector('[data-attachment-action=\"preview\"]').click(); 'ok'",
    );
    until(
        &desk,
        "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); return !!h && h.dataset.root === 'held' && !!h.querySelector('article.doc'); })()",
        "the carried notes, held, in mdrev",
        Duration::from_secs(30),
        PANE,
    );
    until(
        &desk,
        &format!("{PRINT_CONTROL} === 'shown'"),
        "the pane's print control for a held reader",
        Duration::from_secs(10),
        PRINT_CONTROL,
    );
    eval(
        &desk,
        "document.querySelector('.preview-print').click(); 'ok'",
    );
    until(
        &desk,
        "window.__printed === 1",
        "mdrev's print to run for the held reader",
        Duration::from_secs(10),
        "String(window.__printed)",
    );
}

/// #s54: mdrev's draft 8 in the detached tab, end to end with the pinned mdrev — the shape of
/// mdrev's own `scripts/check-shared-review.mjs`. The project tells people through one channel, a
/// fake `mdrev-notify-fake` on the MONITOR's PATH that keeps what it is asked to send (agent-monitor
/// runs its vendored mdrev-cli with its own environment, so the plugin's commands are found on PATH).
/// A second reviewer, Bob, works from his own checkout: he opens a thread, pushes it and subscribes
/// to the project. The case's reader ("Alice", paired as `t@example.invalid`) then, in the tab:
/// - her first fetch writes her starting read mark to the store;
/// - Bob's reply arrives new, is read once its card is seen, and the page leaving sends that mark;
/// - she subscribes to the document, typing back the code the channel was asked to send her;
/// - she opens a thread mentioning Carol and pushes it, and the push tells Bob (subscribed) and
///   Carol (mentioned), as her.
///
/// The pane's prefix still answers 404 to every draft 8 route.
#[test]
#[ignore = "needs a local Chrome, a built agent-monitor and node"]
fn the_detached_tab_reads_subscribes_and_notifies_through_draft_8() {
    let _serial = serial();
    let (base, stores, repo, state) = shared_review_world("mdrev-draft8");
    let r = repo.display().to_string();
    let git = |dir: &Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // The project's channel: a fake that keeps what it is asked, and knows three people.
    let fake = base.join("fake-bin");
    std::fs::create_dir_all(&fake).unwrap();
    let calls = fake.join("calls.jsonl");
    std::fs::write(
        fake.join("people.json"),
        r#"{"t@example.invalid":"Alice A","bob@example.com":"Bob B","carol@example.com":"Carol C"}"#,
    )
    .unwrap();
    // The channel runs under the monitor's scratch HOME, where a version-manager shim found
    // through `env node` can hang (#s203): name the real node the harness resolved.
    let shebang = harness::real_node()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/usr/bin/env node".to_string());
    let script = format!(
        "#!{shebang}\nconst fs = require('fs');\nlet input = '';\nprocess.stdin.on('data', d => (input += d)).on('end', () => {{\n  const req = JSON.parse(input);\n  fs.appendFileSync({calls:?}, JSON.stringify(req) + '\\n');\n  const known = JSON.parse(fs.readFileSync({people:?}, 'utf8'));\n  if (req.lookup) process.stdout.write(JSON.stringify({{people: req.lookup.filter(e => known[e]).map(e => ({{email: e, name: known[e]}})), unknown: req.lookup.filter(e => !known[e])}}));\n}});\n",
        calls = calls.display().to_string(),
        people = fake.join("people.json").display().to_string(),
    );
    let notifier = fake.join("mdrev-notify-fake");
    harness::write_script(&notifier, &script);
    let path = format!(
        "{}:{}",
        fake.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // The project names its channel (committed, so Bob's clone carries it).
    let config = std::fs::read_to_string(repo.join(".mdrev.json")).unwrap();
    let config: serde_json::Value = serde_json::from_str(&config).unwrap();
    let mut config = config.as_object().unwrap().clone();
    config.insert("notify".into(), serde_json::json!({"channels": ["fake"]}));
    std::fs::write(
        repo.join(".mdrev.json"),
        serde_json::to_string(&config).unwrap(),
    )
    .unwrap();
    git(&repo, &["add", ".mdrev.json"]);
    git(&repo, &["commit", "-qm", "the project's channel"]);
    let sha = git(&repo, &["rev-parse", "HEAD"]);
    // What the channel was asked to send, as (to, why, from, text).
    let told = || -> Vec<(String, String, String, String)> {
        std::fs::read_to_string(&calls)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .flat_map(|c| {
                let from = c["from"]["email"].as_str().unwrap_or("").to_string();
                c["messages"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(move |m| {
                        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
                        (s("to"), s("why"), from.clone(), s("text"))
                    })
            })
            .collect()
    };
    let code_for = |email: &str| -> String {
        let text = told()
            .into_iter()
            .rev()
            .find(|(to, why, _, _)| to == email && why == "confirm")
            .map(|t| t.3)
            .unwrap_or_default();
        text.split(|c: char| !c.is_ascii_digit())
            .find(|w| w.len() == 6)
            .unwrap_or_else(|| panic!("no code sent to {email}: {text}"))
            .to_string()
    };

    // Bob, on his own machine: a clone, his own viewer key, paired; a thread pushed; the project followed.
    let bob = base.join("bob");
    let bob_state = base.join("bob-state");
    std::fs::create_dir_all(&bob_state).unwrap();
    let bob_key = "b0b0000000000000000000000000000000000000000000000000000000000001";
    std::fs::write(bob_state.join("token"), bob_key).unwrap();
    git(&base, &["clone", "-q", &r, &bob.display().to_string()]);
    git(&bob, &["config", "user.email", "bob@example.com"]);
    git(&bob, &["config", "user.name", "Bob"]);
    let bob_cli = |args: &[&str], input: &str, viewer: bool| -> String {
        let mut c = mdrev_cli();
        c.args(args)
            .args(["--root", &bob.display().to_string()])
            .env("MDREV_STATE_DIR", &bob_state)
            .env("PATH", &path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if viewer {
            c.env("MDREV_VIEWER_KEY", bob_key);
        } else {
            c.env_remove("MDREV_VIEWER_KEY").env("CLAUDECODE", "1");
        }
        let mut child = c.spawn().expect("mdrev-cli runs");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "mdrev-cli {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    bob_cli(
        &[
            "review",
            "pair",
            "--email",
            "bob@example.com",
            "--name",
            "Bob-on-desktop",
        ],
        "",
        false,
    );
    bob_cli(&["review", "pair", "--confirm", "--viewer"], "", true);
    let doc = std::fs::read_to_string(repo.join("docs/guide.md")).unwrap();
    let quote = "prose";
    let start = doc.find(quote).unwrap();
    let thread: serde_json::Value = serde_json::from_str(&bob_cli(
        &["notes", "add", "--path", "docs/guide.md", "--viewer"],
        &serde_json::json!({"body": "Why bold here?", "anchor": {"exact": quote, "start": start, "end": start + quote.len(), "space": "source", "side": "to", "trail": ["The guide"]}, "shared": true, "rev": sha}).to_string(),
        true,
    ))
    .unwrap();
    let thread = thread["id"].as_str().expect("the thread's id").to_string();
    bob_cli(&["review", "push", "--viewer"], "", true);
    let asked: serde_json::Value =
        serde_json::from_str(&bob_cli(&["review", "subscribe", "--viewer"], "", true)).unwrap();
    if asked.get("confirm").is_some() {
        bob_cli(
            &[
                "review",
                "confirm",
                "--code",
                &code_for("bob@example.com"),
                "--viewer",
            ],
            "",
            true,
        );
    }

    // Alice's monitor, its mdrev-cli finding the channel on the monitor's PATH.
    let store = base.join("store.git");
    let alice_read = |id: Option<&str>| -> bool {
        let log = Command::new("git")
            .args([
                "--git-dir",
                &store.display().to_string(),
                "log",
                "--author=t@example.invalid",
                "--format=%H",
                "--all",
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&log.stdout).lines().any(|h| {
            let shown = Command::new("git")
                .args(["--git-dir", &store.display().to_string(), "show", h])
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&shown.stdout);
            shown.contains("\"kind\": \"read\"")
                && id.is_none_or(|id| shown.contains(&format!("\"{id}\"")))
        })
    };
    let m = Monitor::spawn_with(
        Kind::V1,
        2756,
        &base,
        Some(&stores),
        true,
        &[
            ("MDREV_STATE_DIR", &state.display().to_string()),
            ("PATH", &path),
        ],
    );
    let (browser, tab) = chrome_tab();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host h1')",
        "the guide in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // The pane offers none of it.
    let pane = eval(
        &tab,
        "(async function(){ var d = document.querySelector('.mdrev-pane').dataset; var q = 'root=' + encodeURIComponent(d.root) + '&path=' + encodeURIComponent(d.path) + '&cap=' + encodeURIComponent(d.cap); var out = []; for (const r of ['review/subscribers', 'review/lookup']) out.push((await fetch(d.contract + '/' + r + '?' + q)).status); for (const r of ['review/subscribe', 'review/read', 'review/confirm', 'review/unsubscribe']) out.push((await fetch(d.contract + '/' + r + '?' + q, {method: 'POST', headers: {'content-type': 'application/json'}, body: '{\"doc\":true,\"ids\":[\"shr-1\"],\"code\":\"123456\"}'})).status); return out.join(','); })()",
    );
    assert_eq!(
        pane.as_str().unwrap_or(""),
        "404,404,404,404,404,404",
        "the pane offers no draft 8"
    );

    open_in_a_tab(&tab);
    let own = opened_tab(&browser);
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1')",
        "the guide in a tab of its own",
        Duration::from_secs(30),
        OWN,
    );
    // mdrev speaks the reader's language (navigator.languages): English, so the words below hold on
    // a machine whose Chrome is in another.
    let agent = eval(&own, "navigator.userAgent")
        .as_str()
        .unwrap_or("")
        .to_string();
    own.set_user_agent(&agent, Some("en-US,en"), None).unwrap();
    own.reload(false, None).unwrap();
    until(
        &own,
        "!!document.querySelector('#detachedView > .detached-doc.mdrev-host h1') && navigator.language === 'en-US'",
        "the tab again, in English",
        Duration::from_secs(30),
        OWN,
    );
    let chip = format!(".ann-marker[data-id=\"{thread}\"], .ann-marker[data-ids~=\"{thread}\"]");
    until(
        &own,
        &format!("!!document.querySelector('{chip}')"),
        "Bob's thread on the page",
        Duration::from_secs(30),
        OWN,
    );
    // The first fetch writes her starting read mark: what was there is not new to her.
    let mut seen = false;
    for _ in 0..100 {
        if alice_read(None) {
            seen = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(
        seen,
        "her first fetch put a starting read mark in the store"
    );

    // Bob answers; opened again, the reply is new; seen to its card's end, it is read.
    let replied: serde_json::Value = serde_json::from_str(&bob_cli(
        &[
            "notes",
            "reply",
            &thread,
            "--body",
            "Still bold?",
            "--viewer",
        ],
        "",
        true,
    ))
    .unwrap();
    let reply = replied["replies"]
        .as_array()
        .and_then(|a| a.last())
        .and_then(|r| r["id"].as_str())
        .expect("the reply's id")
        .to_string();
    bob_cli(&["review", "push", "--viewer"], "", true);
    own.reload(false, None).unwrap();
    until(&own, &format!("(document.querySelector('{chip}') || {{}}).querySelector && document.querySelector('{chip}').querySelector('.ann-new-count') && document.querySelector('{chip}').querySelector('.ann-new-count').textContent === '1'"), "Bob's reply, new to her", Duration::from_secs(30), OWN);
    eval(&own, &format!("(function(){{ var c = document.querySelector('{chip}'); c.scrollIntoView({{block: 'center'}}); c.click(); return 1; }})()"));
    let card = format!(".ann-card[data-id=\"{thread}\"]");
    until(&own, &format!("!!document.querySelector('{card}') && !document.querySelector('{card} .ann-badge-new') && !document.querySelector('{chip}').querySelector('.ann-new-count')"), "the reply read once its card is seen", Duration::from_secs(30), OWN);

    // She subscribes to this document from the bar; her email takes a code, which she types back.
    eval(
        &own,
        "(function(){ document.querySelector('.ann-review-follow').click(); return 1; })()",
    );
    until(
        &own,
        "!!document.querySelector('.ann-follow')",
        "the subscribe panel",
        Duration::from_secs(20),
        OWN,
    );
    let panel = eval(&own, "document.querySelector('.ann-follow').innerText")
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(
        panel.contains("bob@example.com"),
        "the panel says who is subscribed: {panel}"
    );
    eval(&own, "(function(){ document.querySelector('.ann-follow .ann-follow-row button.primary').click(); return 1; })()");
    until(
        &own,
        "!!document.querySelector('.ann-follow-code input')",
        "the code step",
        Duration::from_secs(20),
        "document.querySelector('.ann-follow').innerText",
    );
    let code = code_for("t@example.invalid");
    eval(
        &own,
        "(function(){ document.querySelector('.ann-follow-code input').focus(); return 1; })()",
    );
    own.call_method(headless_chrome::protocol::cdp::Input::InsertText { text: code })
        .unwrap();
    eval(&own, "(function(){ document.querySelector('.ann-follow-code button.primary').click(); return 1; })()");
    until(&own, "(document.querySelector('.ann-follow') || {}).innerText && document.querySelector('.ann-follow').innerText.includes('subscribed as t@example.invalid')", "subscribed to the document", Duration::from_secs(30), "document.querySelector('.ann-follow').innerText");
    eval(&own, "(function(){ [...document.querySelectorAll('.ann-follow button')].find(b => b.textContent === 'close').click(); return 1; })()");
    // …and the subscription is in the store: Bob, fetching, sees her subscribed.
    bob_cli(&["review", "fetch", "--viewer"], "", true);
    let subs = bob_cli(
        &["review", "subscribers", "--path", "docs/guide.md"],
        "",
        true,
    );
    assert!(
        subs.contains("t@example.invalid"),
        "her subscription reached the store: {subs}"
    );

    // A thread of her own mentioning Carol, then the push: it tells Bob and Carol, as her.
    eval(&own, "(function(){ var doc = document.querySelector('.doc'); var w = document.createTreeWalker(doc, NodeFilter.SHOW_TEXT); var n; while ((n = w.nextNode()) && !n.data.includes('the other guide')); var at = n.data.indexOf('the other guide'); var r = document.createRange(); r.setStart(n, at); r.setEnd(n, at + 'the other guide'.length); var s = getSelection(); s.removeAllRanges(); s.addRange(r); document.dispatchEvent(new Event('selectionchange')); return 1; })()");
    until(
        &own,
        "!!document.querySelector('.ann-invite')",
        "the invitation to note the selection",
        Duration::from_secs(20),
        OWN,
    );
    eval(
        &own,
        "(function(){ document.querySelector('.ann-invite').click(); return 1; })()",
    );
    until(
        &own,
        "!!document.querySelector('.ann-draft .ann-share input')",
        "the composer",
        Duration::from_secs(20),
        OWN,
    );
    eval(&own, "(function(){ document.querySelector('.ann-draft .ann-share input').click(); return 1; })()");
    eval(
        &own,
        "(function(){ document.querySelector('.ann-draft textarea').focus(); return 1; })()",
    );
    own.call_method(headless_chrome::protocol::cdp::Input::InsertText {
        text: "Which guide is this? @carol@example.com, can you check?".into(),
    })
    .unwrap();
    eval(
        &own,
        "(function(){ document.querySelector('.ann-draft button.primary').click(); return 1; })()",
    );
    until(
        &own,
        "!!document.querySelector('.ann-marker.ann-shared.ann-unpushed')",
        "her own thread, unpushed",
        Duration::from_secs(20),
        OWN,
    );
    let before = told().len();
    until(&own, "[...document.querySelectorAll('.ann-review-pill button')].some(function (b) { return /^push \\d/.test(b.textContent); })", "the push control", Duration::from_secs(20), "document.querySelector('.ann-review-pill') && document.querySelector('.ann-review-pill').innerText");
    eval(&own, "(function(){ document.querySelector('.ann-review-pill button.primary').click(); return 1; })()");
    until(
        &own,
        "!!document.querySelector('.ann-review-panel')",
        "the push list",
        Duration::from_secs(20),
        OWN,
    );
    eval(&own, "(function(){ document.querySelector('.ann-review-panel button.primary').click(); return 1; })()");
    until(&own, "(document.querySelector('.ann-review-panel') || {}).innerText && /pushed \\d/.test(document.querySelector('.ann-review-panel').innerText)", "the push to land", Duration::from_secs(30), "document.querySelector('.ann-review-panel').innerText");
    let sent: Vec<_> = told().into_iter().skip(before).collect();
    assert!(
        sent.iter().any(|(to, why, from, _)| to == "bob@example.com"
            && why == "subscribed"
            && from == "t@example.invalid"),
        "the push told Bob, who follows the project, as her: {sent:?}"
    );
    assert!(
        sent.iter()
            .any(|(to, why, _, text)| to == "carol@example.com"
                && why == "mentioned"
                && text.contains("can you check?")),
        "and Carol, whom her thread mentions: {sent:?}"
    );
    assert!(
        !sent.iter().any(|(to, ..)| to == "t@example.invalid"),
        "never herself: {sent:?}"
    );
    let panel = eval(
        &own,
        "document.querySelector('.ann-review-panel').innerText",
    )
    .as_str()
    .unwrap_or("")
    .to_string();
    assert!(
        panel.contains("told"),
        "the page says who the push told: {panel}"
    );
    assert!(
        alice_read(Some(&reply)),
        "the push took her read mark of Bob's reply with it"
    );
}

/// #s57, the owner on 1.362.0 from an iPhone: "The aA menu was clipped sometimes, the print menu
/// print the page not the document" — in the pane and the review sheet alike.
///
/// The menu: mdrev anchors it to the Aa button's right edge except at its narrowest toolbar tiers,
/// so a wider tier with the controls row at the left (a long document name) ran it off the left
/// edge. The case puts the toolbar in such a tier and opens the menu: it must lie wholly on screen.
///
/// The print: mdrev isolated the document with a print stylesheet around `window.print()` and took
/// it away in a `finally` — right after, on iOS, whose print() returns before the page is captured.
/// The case makes print() return at once, as iOS does, and prints from the menu: the isolation must
/// still hold (the pane's own head gone from the paper, the document shown, the page white) until
/// `afterprint`. Both are mdrev's own since 1.1.29 (#s58); the host carried them for #s57.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_prints_the_document_alone_and_keeps_mdrevs_menu_on_screen() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-phone-print");
    // A long document name with no history, as the owner's (a memory file outside any checkout):
    // mdrev gives it its reader toolbar, whose controls row sits at the LEFT at its middle tiers.
    std::fs::write(
        repo.join("docs/guide.md"),
        "# The guide\n\nSee [decisions](decisions-become-person-tasks.md).\n",
    )
    .unwrap();
    for args in [
        &["add", "."][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "long",
        ][..],
    ] {
        assert!(Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    std::fs::write(
        repo.join("docs/decisions-become-person-tasks.md"),
        "# Decisions\n\nWhen a deliverable ends with awaiting your decision, file it.\n",
    )
    .unwrap();
    let m = Monitor::spawn(Kind::V1, 2731, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    // A phone, as mdrev tests for one (its toolbar's phone layout keys on these).
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: None,
            features: Some(vec![
                headless_chrome::protocol::cdp::Emulation::MediaFeature {
                    name: "hover".into(),
                    value: "none".into(),
                },
                headless_chrome::protocol::cdp::Emulation::MediaFeature {
                    name: "pointer".into(),
                    value: "coarse".into(),
                },
            ]),
        },
    )
    .unwrap();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#preview .mdrev-host .topbar .display-wrap')",
        "mdrev's toolbar in the pane",
        Duration::from_secs(30),
        PANE,
    );
    // mdrev draws a link before it has finished preparing it, and a click that lands first follows
    // nothing; since 1.1.79 (#s428) the guide takes longer to prepare its links, so the reader
    // clicks again until the pane moves, as `mdrev_follows_the_reader_to_another_document…` does.
    let moved = "/Decisions/.test((document.querySelector('#preview .mdrev-host h1') || {}).textContent || '')";
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while eval(&tab, moved).as_bool() != Some(true) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the long-named document: {}",
            eval(&tab, PANE)
        );
        eval(&tab, "(function(){ var a = [...document.querySelectorAll('#preview .mdrev-host a')].find(function (a) { return /decisions/.test(a.getAttribute('href') || ''); }); if (a) a.click(); return 1; })()");
        std::thread::sleep(Duration::from_millis(1500));
    }

    // The owner's document was a memory file outside any checkout: mdrev gave it its READER toolbar,
    // four controls in a row at the LEFT, and hung the menu from the Aa button, so it ran off the
    // left edge. A window here gets the full toolbar with Aa at the right; the case moves Aa to the
    // start of its row, where the owner's was, and asks where the menu hangs from.
    // mdrev re-tiers its toolbar as the pane settles (a busy run measured it after the move), so
    // the move is re-applied until it holds.
    until(
        &tab,
        "(function(){ var bar = document.querySelector('#preview .mdrev-host .topbar'); if (!/\\bset-read\\b/.test(bar.className) || !/\\btier-2\\b/.test(bar.className)) bar.className = bar.className.replace(/\\bset-\\w+\\b/, 'set-read').replace(/\\btier-\\d\\b/, 'tier-2'); var w = bar.querySelector('.display-wrap'); if (w.parentNode.firstElementChild !== w) w.parentNode.prepend(w); return w.querySelector('button').getBoundingClientRect().right < 260; })()",
        "the Aa control at the left, as on the owner's iPhone",
        Duration::from_secs(5),
        "(function(){ var bar = document.querySelector('#preview .mdrev-host .topbar'); return bar.className + ' Aa right ' + Math.round(bar.querySelector('.display-wrap button').getBoundingClientRect().right); })()",
    );
    eval(&tab, "(function(){ document.querySelector('#preview .mdrev-host .display-wrap button').click(); return 1; })()");
    until(
        &tab,
        "!!document.querySelector('#preview .mdrev-host .display-menu')",
        "the Aa menu",
        Duration::from_secs(10),
        PANE,
    );
    let menu = eval(&tab, "(function(){ var r = document.querySelector('#preview .mdrev-host .display-menu').getBoundingClientRect(); return JSON.stringify([Math.round(r.left), Math.round(r.right), innerWidth]); })()");
    let menu: Vec<i64> = serde_json::from_str(menu.as_str().unwrap()).unwrap();
    assert!(
        menu[0] >= 0 && menu[1] <= menu[2],
        "the Aa menu lies wholly on screen: {menu:?}"
    );

    // print() returns at once, as on iOS.
    eval(&tab, "(function(){ window.__printed = 0; window.print = function () { window.__printed++; }; return 1; })()");
    until(
        &tab,
        "!!document.querySelector('#preview .mdrev-host .display-print-btn')",
        "the menu's print",
        Duration::from_secs(10),
        PANE,
    );
    eval(&tab, "(function(){ document.querySelector('#preview .mdrev-host .display-print-btn').click(); return 1; })()");
    until(
        &tab,
        "window.__printed === 1",
        "the print asked for",
        Duration::from_secs(10),
        "String(window.__printed)",
    );
    let held = eval(&tab, "(function(){ var host = document.querySelector('.mdrev-print-target'); return JSON.stringify({ sheet: !!document.getElementById('mdrev-print-isolation'), target: !!host && host.classList.contains('mdrev-pane'), title: document.title }); })()");
    let held: serde_json::Value = serde_json::from_str(held.as_str().unwrap()).unwrap();
    assert_eq!(
        held["sheet"], true,
        "the isolation outlives print() returning: {held}"
    );
    assert_eq!(
        held["target"], true,
        "the document is what it isolates: {held}"
    );
    assert_eq!(
        held["title"], "decisions-become-person-tasks",
        "under the document's own name: {held}"
    );
    // On the paper: the document, and none of the monitor around it.
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: Some("print".into()),
            features: None,
        },
    )
    .unwrap();
    let paper = eval(&tab, "(function(){ var v = function (s) { var e = document.querySelector(s); return e ? getComputedStyle(e).visibility : 'none'; }; return JSON.stringify({ head: v('#preview .preview-head'), title: v('#sessionTitle'), doc: v('.mdrev-print-target h1'), chrome: getComputedStyle(document.querySelector('#preview .preview-head')).display, body: getComputedStyle(document.body).backgroundColor }); })()");
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: Some(String::new()),
            features: None,
        },
    )
    .unwrap();
    let paper: serde_json::Value = serde_json::from_str(paper.as_str().unwrap()).unwrap();
    assert_eq!(
        paper["doc"], "visible",
        "the document is on the paper: {paper}"
    );
    assert_eq!(
        paper["head"], "hidden",
        "the pane's own head is not: {paper}"
    );
    assert_eq!(
        paper["title"], "hidden",
        "nor the monitor's top bar: {paper}"
    );
    assert_eq!(
        paper["chrome"], "none",
        "the monitor's chrome takes no room on the paper, so no second page: {paper}"
    );
    assert_eq!(
        paper["body"], "rgb(255, 255, 255)",
        "and the paper is white, not the monitor's grey (iOS prints backgrounds): {paper}"
    );
    // …and the print over, the page is the monitor again.
    eval(
        &tab,
        "(function(){ dispatchEvent(new Event('afterprint')); return 1; })()",
    );
    let after = eval(&tab, "(function(){ var host = document.querySelector('#preview .mdrev-host'); return JSON.stringify([!!document.getElementById('mdrev-print-isolation'), !host || host.classList.contains('mdrev-print-target'), document.title]); })()");
    let after: serde_json::Value = serde_json::from_str(after.as_str().unwrap()).unwrap();
    assert_eq!(
        after[0], false,
        "the isolation goes after the print: {after}"
    );
    assert_eq!(
        after[1], false,
        "the document back in the pane, unmarked: {after}"
    );
    assert_ne!(
        after[2], "decisions-become-person-tasks",
        "the page's own title back: {after}"
    );
}

/// #s57 probe: the PDF the pane's print makes, written to the scratch for a look.
///
/// Its own scratch, never a fixed path in the system's temp folder (#s839): it wrote
/// `/tmp/pane-print.pdf`, which on a box several agents share is another user's file, and the
/// whole-suite run on linux-build read its `PermissionDenied` as a red case.
///
/// A passing case's scratch is removed as it ends, so to KEEP the PDF run it with
/// `CR_KEEP_SCRATCH=1`, or name a path of your own in `PROBE_OUT`.
#[test]
#[ignore = "probe"]
fn probe_pane_print_pdf() {
    let _serial = serial();
    let (base, stores, repo) = fixture("mdrev-print-pdf");
    let m = Monitor::spawn(Kind::V1, 2739, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: None,
            features: Some(vec![
                headless_chrome::protocol::cdp::Emulation::MediaFeature {
                    name: "hover".into(),
                    value: "none".into(),
                },
                headless_chrome::protocol::cdp::Emulation::MediaFeature {
                    name: "pointer".into(),
                    value: "coarse".into(),
                },
            ]),
        },
    )
    .unwrap();
    open_shell(&m, &tab);
    open_guide(&tab, &repo);
    until(
        &tab,
        "!!document.querySelector('#preview .mdrev-host h1')",
        "the guide",
        Duration::from_secs(30),
        PANE,
    );
    eval(
        &tab,
        "(function(){ window.print = function () {}; return 1; })()",
    );
    eval(&tab, "(function(){ document.querySelector('#preview .mdrev-host .display-wrap button').click(); return 1; })()");
    until(
        &tab,
        "!!document.querySelector('#preview .mdrev-host .display-print-btn')",
        "print",
        Duration::from_secs(10),
        PANE,
    );
    eval(&tab, "(function(){ document.querySelector('#preview .mdrev-host .display-print-btn').click(); return 1; })()");
    std::thread::sleep(Duration::from_millis(500));
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: Some("print".into()),
            features: None,
        },
    )
    .unwrap();
    println!("BG: {}", eval(&tab, "(function(){ var out = []; [document.documentElement, document.body, document.getElementById('app'), document.querySelector('#sessionView>.workspace'), document.getElementById('preview'), document.querySelector('#preview .preview-body'), document.querySelector('#preview .mdrev-host')].forEach(function (e) { if (!e) return; var c = getComputedStyle(e); out.push((e.id || e.className || e.tagName).toString().slice(0, 30) + ' bg=' + c.backgroundColor + ' vis=' + c.visibility + ' pos=' + c.position + ' h=' + Math.round(e.getBoundingClientRect().height)); }); return out.join(' | '); })()"));
    tab.call_method(
        headless_chrome::protocol::cdp::Emulation::SetEmulatedMedia {
            media: Some(String::new()),
            features: None,
        },
    )
    .unwrap();
    let pdf = tab
        .print_to_pdf(Some(headless_chrome::types::PrintToPdfOptions {
            print_background: Some(true),
            ..Default::default()
        }))
        .unwrap();
    let out = std::env::var("PROBE_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| base.join("pane-print.pdf"));
    std::fs::write(&out, pdf).unwrap();
    println!("PDF: {}", out.display());
}
