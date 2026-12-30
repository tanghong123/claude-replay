//! The app shell's file affordances offer BOTH halves (#272): showing the file in the page — or
//! downloading it, for bytes the page does not show — AND revealing it in the file manager. The
//! owner: "I may still need it when running it locally, so I am thinking of offering both for now"
//! (reveal is interim; a web file browser will replace it). The preview pane is where every "show
//! me the file" click lands, so one control in its head covers each view it draws; a prompt card
//! carries the reveal beside its own action, as the process-surface card already did.
//!
//! No case ever reveals anything: the page's `fetch` is wrapped so a `/__reveal` request is recorded
//! and answered, never sent — `open -R` must not run on the machine the suite runs on.
//!
//! Ports 2811–2814, 2933 for #374's handed-over files on a phone, 3091–3093 for #s115's saved
//! output of a cut Bash command, 3808–3809 for #s808's output file of a background command (its
//! classic leg serves in-process, on no fixed port), 3814–3815 for #s814's saved copy of an
//! Artifact read (its classic leg serves in-process too), 3925 for #s925's output a backgrounded
//! command printed before the move (and its classic leg), 2937 for #s7's mentioned files
//! under the allowlist ceiling, 2970 for #s11's images in a tab of their own, 3203 for #s221's image
//! groups, 3204 for #s573's touch screen in the desktop layout, and 3887–3888 for the pane's glide
//! (#s887) and where its head draws its × (#s888). The classic page
//! (export.js) draws no preview pane and reads no file from disk: a path it offers is revealed or
//! copied.

use std::path::PathBuf;
use std::time::Duration;

mod harness;
use harness::{
    assistant_at, at, base, chrome_tab, compaction_at, enable_css_agent, eval, force_hover,
    hover_chain, hover_reveals, read_tool_at, restored_file_at, serial, tool_result_at,
    touch_screen, until, user_at, Kind, Monitor, Stores,
};

const SID: &str = "5e5510a1-0000-4000-8000-000000000272";

/// A 1×1 PNG: enough for the pane to draw an image.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// A checkout holding a file of each kind the pane draws — an image, a page, text, and bytes that
/// are none of those — each READ by the session (a stamped path in a tool head), and a prompt
/// carrying a draft the reader had open in their editor (a prompt card).
fn fixture(name: &str) -> (PathBuf, Stores, PathBuf) {
    let base = base(name);
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("shot.png"), PNG).unwrap();
    std::fs::write(repo.join("page.html"), "<h1>A page</h1>").unwrap();
    std::fs::write(repo.join("notes.txt"), "plain notes").unwrap();
    std::fs::write(
        repo.join("blob.bin"),
        [0xffu8, 0xfe, 0x00, 0x9f, 0x92, 0x96],
    )
    .unwrap();
    std::fs::write(repo.join("draft.md"), "# Draft\n").unwrap();
    let mut jsonl = user_at("look at these files", &at("00:01"));
    for (i, file) in ["shot.png", "page.html", "notes.txt", "blob.bin"]
        .iter()
        .enumerate()
    {
        let path = repo.join(file).display().to_string();
        let ts = at(&format!("00:1{i}"));
        jsonl += &read_tool_at(&format!("t{i}"), &path, &ts);
        jsonl += &tool_result_at(&format!("t{i}"), &ts);
    }
    jsonl += &user_at("and this draft", &at("00:20"));
    // A file the prompt brought with it (#s296: an `edited_text_file` is the client's notice, not
    // an attachment, and draws no card).
    let draft = repo.join("draft.md").display().to_string();
    jsonl += &restored_file_at(&draft, "draft.md", 1, &at("00:21"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    (base, stores, repo)
}

/// Record every `/__reveal` the page asks for, and answer it without sending it.
const STUB_REVEAL: &str = "window.__reveals = []; var real = window.fetch; window.fetch = function (u, o) { var s = String(u); if (/__reveal\\?/.test(s)) { window.__reveals.push(s); return Promise.resolve(new Response('', {status: 200})); } return real(u, o); }; 'ok'";

/// What the pane holds right now, for a failure message.
const PANE: &str = "(function(){ var b = document.getElementById('previewBody'); return b ? b.className + ' | ' + b.innerHTML.slice(0, 400) : 'no pane'; })()";

/// The pane head's reveal control, as `shown` (visible AND the thing a click at its centre hits —
/// a rect alone is not visibility), `hidden`, or `covered`.
const HEAD_REVEAL: &str = "(function(){ var b = document.querySelector('#previewHead .preview-reveal'); if (!b || b.hidden || !b.offsetWidth) return 'hidden'; var r = b.getBoundingClientRect(); var hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); if (!hit) return 'off-screen at ' + Math.round(r.left) + ',' + Math.round(r.top) + ' in ' + innerWidth + 'x' + innerHeight; return b.contains(hit) ? 'shown' : 'covered by ' + (hit ? hit.tagName.toLowerCase() + (hit.id ? '#' + hit.id : '') + (hit.className && hit.className.baseVal === undefined ? '.' + String(hit.className).trim().split(/\\s+/).join('.') : '') : 'nothing'); })()";

fn open_shell(m: &Monitor, tab: &headless_chrome::Tab, paired: bool) {
    if paired {
        m.pair(tab);
    }
    m.open(tab, &format!("?ui=app&session={SID}"));
    until(
        tab,
        "document.querySelectorAll('[data-reference-path]').length >= 4 && !!document.querySelector('.prompt-attachment')",
        "the four stamped paths and the prompt's card",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    eval(tab, STUB_REVEAL);
}

/// Click the stamped path for `file`, and return its two stamps (file, reveal) as the page was
/// offered them. A DOM click, as the mdrev cases click a path: the span sits in the virtualised
/// transcript, where a CDP mouse click waits on a scroll event that may never come.
fn click_path(tab: &headless_chrome::Tab, repo: &std::path::Path, file: &str) -> (String, String) {
    let path = repo.join(file).display().to_string();
    let selector = format!("[data-reference-path={path:?}]");
    let stamp = |attr: &str| {
        eval(
            tab,
            &format!("document.querySelector({selector:?}).getAttribute('{attr}') || ''"),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    let stamps = (stamp("data-reference-fsig"), stamp("data-reference-sig"));
    eval(
        tab,
        &format!("document.querySelector({selector:?}).click(); 'ok'"),
    );
    stamps
}

/// #s663's review: on a phone held sideways the pane head's More menu closes when the reader presses
/// inside an HTML page the pane shows. That press reaches only the page's sandboxed frame, never this
/// page's `pointerdown`, so it is the frame taking the focus (the window's blur, as the search hears it)
/// that closes the menu. A headless tab is never the focused window, so focus is emulated, and the
/// frame takes the focus by script, as a press into it gives it; the control is a blur that leaves
/// the focus on this page, which keeps the menu open.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_held_sideways_closes_the_pane_s_more_menu_as_a_page_takes_the_focus() {
    use headless_chrome::protocol::cdp::Emulation;
    let _serial = serial();
    let (base, stores, repo) = fixture("files-side-more");
    let m = Monitor::spawn(Kind::V1, 3017, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 874, 402);
    tab.call_method(Emulation::SetFocusEmulationEnabled { enabled: true })
        .expect("focus emulation");
    open_shell(&m, &tab, true);
    click_path(&tab, &repo, "page.html");
    until(
        &tab,
        "!!document.querySelector('#previewBody iframe.artifact-html-frame')",
        "the page in the pane",
        Duration::from_secs(20),
        PANE,
    );
    let menu = "(function(){ var m = document.querySelector('#preview .preview-more-menu'), b = document.querySelector('#preview .preview-more'); return JSON.stringify({ open: !!m && !m.hidden, expanded: b && b.getAttribute('aria-expanded'), active: (document.activeElement || {}).tagName }); })()";
    eval(
        &tab,
        "document.querySelector('#preview .preview-more').click(); 'ok'",
    );
    until(
        &tab,
        "!document.querySelector('#preview .preview-more-menu').hidden && document.querySelector('#preview .preview-more').offsetWidth > 0",
        "the head's More menu open",
        Duration::from_secs(5),
        menu,
    );
    // The control: a blur that leaves the focus on this page is no press into the page.
    eval(
        &tab,
        "document.querySelector('#preview .preview-more').focus(); window.dispatchEvent(new Event('blur')); 'ok'",
    );
    assert_eq!(
        eval(
            &tab,
            "!document.querySelector('#preview .preview-more-menu').hidden"
        )
        .as_bool(),
        Some(true),
        "a blur with the focus on this page keeps the menu: {}",
        eval(&tab, menu)
    );
    eval(
        &tab,
        "document.querySelector('#previewBody iframe.artifact-html-frame').focus(); 'ok'",
    );
    until(
        &tab,
        "document.activeElement.tagName === 'IFRAME' && document.querySelector('#preview .preview-more-menu').hidden && document.querySelector('#preview .preview-more').getAttribute('aria-expanded') === 'false'",
        "the menu closed as the page took the focus",
        Duration::from_secs(5),
        menu,
    );
}

/// The reveals the page asked for — as JSON text, since an array comes back from `eval` by
/// reference, not by value.
fn reveals(tab: &headless_chrome::Tab) -> Vec<String> {
    let text = eval(tab, "JSON.stringify(window.__reveals || [])");
    serde_json::from_str(text.as_str().unwrap_or("[]")).unwrap_or_default()
}

/// Every view the pane draws for a file — an image, a page, text, a download — offers the file
/// manager beside it, from one control in the pane's head, and a click asks with the REVEAL stamp
/// the server offered for that path, never the file stamp. An empty pane offers nothing.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_preview_offers_the_file_manager_for_whatever_it_shows() {
    let _serial = serial();
    let (base, stores, repo) = fixture("files-pane");
    let m = Monitor::spawn(Kind::V1, 2811, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab, true);

    // Nothing open, nothing to reveal.
    tab.find_element("#previewBtn").unwrap().click().unwrap();
    until(
        &tab,
        "!!document.querySelector('#previewBody .preview-empty')",
        "the empty pane",
        Duration::from_secs(10),
        PANE,
    );
    assert_eq!(
        eval(&tab, HEAD_REVEAL).as_str(),
        Some("hidden"),
        "an empty pane offers no file"
    );

    for (file, view) in [
        ("shot.png", "#previewBody img.artifact-image"),
        ("page.html", "#previewBody iframe.artifact-html-frame"),
        // #s13: text is mdrev's source view now, and the head's reveal still sits beside it.
        ("notes.txt", "#previewBody .mdrev-host .source-view"),
        ("blob.bin", "#previewBody [data-preview-download]"),
    ] {
        click_path(&tab, &repo, file);
        until(
            &tab,
            &format!("!!document.querySelector({view:?})"),
            &format!("the pane's view of {file}"),
            Duration::from_secs(20),
            PANE,
        );
        until(
            &tab,
            &format!("{HEAD_REVEAL} === 'shown'"),
            &format!("the file manager offered beside {file}"),
            Duration::from_secs(5),
            HEAD_REVEAL,
        );
    }
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#previewBody pre.artifact-text').length"
        )
        .as_i64(),
        Some(0),
        "bytes the page does not show are offered as a download, never read as text: {}",
        eval(&tab, PANE)
    );
    // And the download is wired: the card fetches the bytes with the FILE stamp and hands them
    // to a download link — whose click is recorded here, never performed, so nothing lands in
    // this machine's Downloads folder.
    eval(
        &tab,
        "window.__downloads = []; var click = HTMLAnchorElement.prototype.click; HTMLAnchorElement.prototype.click = function () { if (this.hasAttribute('download')) { window.__downloads.push(this.download); return; } return click.call(this); }; 'ok'",
    );
    tab.find_element("#previewBody [data-preview-download]")
        .unwrap()
        .click()
        .unwrap();
    until(
        &tab,
        "(window.__downloads || []).indexOf('blob.bin') >= 0",
        "the download the card asked for",
        Duration::from_secs(10),
        "JSON.stringify(window.__downloads)",
    );
    assert_eq!(
        eval(
            &tab,
            "document.querySelectorAll('#previewBody [data-preview-reveal]').length"
        )
        .as_i64(),
        Some(0),
        "one reveal for the pane, in its head — not a second one in the view"
    );

    // Back to the image, and ask: the query carries the reveal stamp, not the file stamp.
    let (fsig, sig) = click_path(&tab, &repo, "shot.png");
    assert!(
        !fsig.is_empty() && !sig.is_empty() && fsig != sig,
        "two stamps: {fsig:?} {sig:?}"
    );
    until(
        &tab,
        "!!document.querySelector('#previewBody img.artifact-image')",
        "the image again",
        Duration::from_secs(20),
        PANE,
    );
    tab.find_element("#previewHead .preview-reveal")
        .unwrap()
        .click()
        .unwrap();
    until(
        &tab,
        "(window.__reveals || []).length > 0",
        "the reveal the head asked for",
        Duration::from_secs(5),
        "JSON.stringify(window.__reveals)",
    );
    let asked = reveals(&tab).pop().unwrap();
    let path = repo.join("shot.png").display().to_string();
    let want: String = url_encode(&path);
    assert!(asked.contains(&format!("path={want}")), "{asked}");
    assert!(
        asked.ends_with(&format!("sig={sig}")),
        "the reveal stamp: {asked}"
    );
    assert!(!asked.contains(&fsig), "never the file stamp: {asked}");
}

/// A file the monitor cannot read — here because it was never paired, so `/file` answers 401 —
/// still offers the file manager: a button beside the explanation (and the head's control), on the
/// reader's click. Never automatically: a reveal is a side effect on the reader's desktop.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_preview_offers_the_file_manager_when_it_cannot_read_the_file() {
    let _serial = serial();
    let (base, stores, repo) = fixture("files-unpaired");
    let m = Monitor::spawn(Kind::V1, 2812, &base, Some(&stores), false);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab, false);
    let (_, sig) = click_path(&tab, &repo, "notes.txt");
    until(
        &tab,
        "!!document.querySelector('#previewBody .preview-error [data-preview-reveal]')",
        "the refusal, with the file manager offered beside it",
        Duration::from_secs(20),
        PANE,
    );
    let said = eval(
        &tab,
        "document.querySelector('#previewBody .preview-error').textContent",
    )
    .as_str()
    .unwrap_or("")
    .to_string();
    assert!(said.contains("requires pairing"), "says why: {said}");
    // A wait, as the other files cases use (#295): the pane may still be opening when the refusal
    // lands, and one hit test then reads whatever the pane has not yet slid clear of. A cover that
    // lasts is still a failure, and the probe names what covers it. The first sample is reported
    // when it is not `shown`, so a transient cover is recorded even on a run that passes.
    let first = eval(&tab, HEAD_REVEAL);
    if first.as_str() != Some("shown") {
        let pane = eval(&tab, "(function(){ var p = document.querySelector('.preview'); var r = p ? p.getBoundingClientRect() : null; return JSON.stringify({ w: innerWidth, pane: r ? [Math.round(r.left), Math.round(r.width)] : null, transform: p ? getComputedStyle(p).transform : null, app: document.getElementById('app').className }); })()");
        eprintln!("#295 first sample: {first} — {pane}");
    }
    until(
        &tab,
        &format!("{HEAD_REVEAL} === 'shown'"),
        "the file manager offered in the pane's head beside the refusal",
        Duration::from_secs(5),
        HEAD_REVEAL,
    );
    assert!(
        reveals(&tab).is_empty(),
        "nothing revealed until the reader asks"
    );
    tab.find_element("#previewBody .preview-error [data-preview-reveal]")
        .unwrap()
        .click()
        .unwrap();
    until(
        &tab,
        "(window.__reveals || []).length > 0",
        "the reveal the reader asked for",
        Duration::from_secs(5),
        "JSON.stringify(window.__reveals)",
    );
    assert!(reveals(&tab)
        .pop()
        .unwrap()
        .ends_with(&format!("sig={sig}")));
}

/// A prompt card keeps its own action and gains the file manager beside it, as the process-surface
/// card already had: two controls, never a second action folded into one.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_prompt_card_offers_the_file_manager_beside_its_action() {
    let _serial = serial();
    let (base, stores, _repo) = fixture("files-card");
    let m = Monitor::spawn(Kind::V1, 2813, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    open_shell(&m, &tab, true);
    let card = ".prompt-attachment-pair .prompt-attachment";
    let reveal = ".prompt-attachment-pair .prompt-attachment-reveal";
    until(
        &tab,
        &format!("!!document.querySelector({reveal:?})"),
        "the draft's card, with the file manager beside it",
        Duration::from_secs(10),
        "document.querySelector('.prompt-attachments') ? document.querySelector('.prompt-attachments').outerHTML.slice(0, 600) : 'no cards'",
    );
    assert_eq!(
        eval(
            &tab,
            &format!("document.querySelector({card:?}).dataset.attachmentAction")
        )
        .as_str(),
        Some("preview"),
        "the card keeps its own action"
    );
    let hit = format!("(function(){{ var b = document.querySelector({reveal:?}); b.scrollIntoView({{block: 'center'}}); var r = b.getBoundingClientRect(); var h = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!h && b.contains(h) && r.width > 0; }})()");
    assert_eq!(
        eval(&tab, &hit).as_bool(),
        Some(true),
        "the reveal is on screen and takes the click"
    );
    let sig = eval(
        &tab,
        &format!("document.querySelector({reveal:?}).dataset.sig"),
    )
    .as_str()
    .unwrap_or("")
    .to_string();
    assert!(!sig.is_empty());
    tab.find_element(reveal).unwrap().click().unwrap();
    until(
        &tab,
        "(window.__reveals || []).length > 0",
        "the reveal the card asked for",
        Duration::from_secs(5),
        "JSON.stringify(window.__reveals)",
    );
    assert!(reveals(&tab)
        .pop()
        .unwrap()
        .ends_with(&format!("sig={sig}")));
    assert_eq!(
        eval(&tab, "document.querySelectorAll('#previewBody .artifact-text, #previewBody .mdrev-host').length").as_i64(),
        Some(0),
        "revealing opened nothing in the page"
    );
}

/// `encodeURIComponent`, as the page encodes a path in the query.
/// A 1×1 24-bit BMP: a raster `/file` serves as `image/bmp`.
const BMP: &[u8] = &[
    0x42, 0x4d, 0x3a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x36, 0x00, 0x00,
    0x00, // file header
    0x28, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x18, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x13, 0x0b, 0x00, 0x00, 0x13, 0x0b, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // info header
    0x00, 0x00, 0xff, 0x00, // one pixel, and the row's padding
];

/// #275 — a PATH is offered as an image exactly when `/file` will serve it as one.
///
/// The page decided "image" from a list of extensions the server did not share: a path `.svg` was
/// offered as "Enlarge", the lightbox asked `/file`, got the SVG's source as text (an SVG served
/// from this origin could run script, so it is never served as an image) and showed its error;
/// a path `.bmp`, which the server does serve as an image, was offered as a download. (An image
/// opens in the right pane since #s223, where the lightbox opened it before.) Codex
/// Desktop's "Files mentioned by the user" is where such a path arrives, one pointer per prompt
/// (two in a row would fold into a run and never reach the rule).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_offers_a_path_as_an_image_exactly_when_the_server_serves_one() {
    let _serial = serial();
    let base = base("files-raster");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(
        repo.join("diagram.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="red"/></svg>"#,
    )
    .unwrap();
    std::fs::write(repo.join("scan.bmp"), BMP).unwrap();
    const CODEX: &str = "5e5510a1-0000-4000-8000-000000000275";
    let line = |v: serde_json::Value| format!("{v}\n");
    let mentioned = |file: &str, ts: &str| {
        line(serde_json::json!({
            "timestamp": ts, "type": "response_item",
            "payload": {"type": "message", "role": "user", "content": [{"type": "input_text",
                "text": format!("# Files mentioned by the user:\n\n## {file}: {}\n\n## My request:\nLook at {file}\n", repo.join(file).display())}]}}))
    };
    let said = |text: &str, ts: &str| {
        line(serde_json::json!({
            "timestamp": ts, "type": "response_item",
            "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]}}))
    };
    let mut jsonl = line(serde_json::json!({
        "timestamp": at("00:00"), "type": "session_meta",
        "payload": {"id": CODEX, "cwd": repo.display().to_string(), "originator": "codex-tui", "cli_version": "0.147.0"}}));
    jsonl += &mentioned("diagram.svg", &at("00:01"));
    jsonl += &said("A red square.", &at("00:02"));
    jsonl += &mentioned("scan.bmp", &at("00:03"));
    jsonl += &said("One pixel.", &at("00:04"));
    stores.codex_session(CODEX, &jsonl);

    let m = Monitor::spawn(Kind::V1, 2814, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    // The monitor names a Codex session by its rollout's file stem.
    m.open(&tab, &format!("?ui=app&session=rollout-{CODEX}"));
    let card = |file: &str| format!("[data-attachment-action][data-path$=\"/{file}\"]");
    until(
        &tab,
        &format!(
            "!!document.querySelector({:?}) && !!document.querySelector({:?})",
            card("diagram.svg"),
            card("scan.bmp")
        ),
        "a card for each mentioned file",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    eval(&tab, STUB_REVEAL);
    let action = |file: &str| {
        eval(
            &tab,
            &format!(
                "document.querySelector({:?}).dataset.attachmentAction",
                card(file)
            ),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    assert_eq!(
        (action("diagram.svg"), action("scan.bmp")),
        ("preview".to_string(), "image".to_string()),
        "a path .svg is text to read (the server sends its source) and a path .bmp is an image \
         (the server serves it as one)"
    );

    // The image the page now offers really draws.
    eval(
        &tab,
        &format!(
            "document.querySelector({:?}).click(); 'ok'",
            card("scan.bmp")
        ),
    );
    // In the right pane since #s223 (Hong: an image opens there on one click, as a file name does).
    until(
        &tab,
        "(function(){ var i = document.querySelector('#previewBody .artifact-stage img'); return !!i && i.naturalWidth === 1 && !document.querySelector('#previewBody .preview-error'); })()",
        "the pane drawing the one-pixel BMP",
        Duration::from_secs(10),
        PANE,
    );

    // …and the SVG is read as its source, in the preview pane: mdrev's source view since #s13.
    eval(
        &tab,
        &format!(
            "document.querySelector({:?}).click(); 'ok'",
            card("diagram.svg")
        ),
    );
    until(
        &tab,
        "(function(){ var v = document.querySelector('#previewBody .mdrev-host .source-view'); return !!v && v.innerText.indexOf('<svg') >= 0; })()",
        "the preview pane showing the SVG's source",
        Duration::from_secs(10),
        PANE,
    );
    assert!(
        reveals(&tab).is_empty(),
        "nothing asked the file manager for anything"
    );
}

fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A real PNG of `w`×`h` grey pixels, uncompressed (stored deflate blocks) — big enough that the
/// pane has to SHRINK it to fit, which a 1×1 image can never show.
fn big_png(w: u32, h: u32) -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in bytes {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity(((w + 1) * h) as usize);
    for y in 0..h {
        raw.push(0); // filter: none
        raw.extend((0..w).map(|x| ((x + y) % 200 + 40) as u8));
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]); // 8-bit greyscale
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// #305 — the owner: an image opened in the preview pane was drawn thumbnail-sized at the top of an
/// empty pane, where Preview.app fit it to the window. The stage had no height of its own (the
/// image is absolutely positioned), so the fit used its PADDING box, about 68px tall. A large image
/// fills the pane on one axis, and re-fits when the pane changes width.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_preview_fits_a_large_image_to_the_pane() {
    let _serial = serial();
    let (base, stores, repo) = fixture("files-fit");
    std::fs::write(repo.join("shot.png"), big_png(1200, 800)).unwrap();
    let m = Monitor::spawn(Kind::V1, 2816, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1440.0, 900.0);
    open_shell(&m, &tab, true);
    click_path(&tab, &repo, "shot.png");
    until(
        &tab,
        "(function(){ var i = document.querySelector('#previewBody img.artifact-image'); return !!i && i.complete && i.naturalWidth === 1200; })()",
        "the large image in the pane",
        Duration::from_secs(20),
        PANE,
    );
    let measure = "(function(){ var s = document.querySelector('#previewBody .artifact-stage'); var i = s.querySelector('img'); var r = i.getBoundingClientRect(); return JSON.stringify({ sw: s.clientWidth, sh: s.clientHeight, iw: Math.round(r.width), ih: Math.round(r.height) }); })()";
    let fits = |label: &str| -> serde_json::Value {
        until(
            &tab,
            &format!("(function(){{ var m = JSON.parse({measure}); return m.sh > 200 && (m.iw >= Math.min(m.sw, 1200) - 4 || m.ih >= Math.min(m.sh, 800) - 4); }})()"),
            label,
            Duration::from_secs(5),
            measure,
        );
        serde_json::from_str(eval(&tab, measure).as_str().unwrap_or("{}")).unwrap()
    };
    let first = fits("the image to fill the pane on one axis");
    // The pane widens: the image follows it. Since #s431 stage 3 the layout writes the pane's width,
    // so a narrower window widens it: at 1000px the pane cannot sit beside the session at `M` and
    // covers the whole view.
    harness::resize(&tab, 1000.0, 900.0);
    until(
        &tab,
        &format!(
            "JSON.parse({measure}).sw > {}",
            first["sw"].as_i64().unwrap_or(0) + 50
        ),
        "the pane to widen",
        Duration::from_secs(5),
        measure,
    );
    let wider = fits("the image to re-fit the wider pane");
    assert!(
        wider["iw"].as_i64() > first["iw"].as_i64(),
        "a wider pane draws the image wider: {first} → {wider}"
    );

    // #s224 left a MOUSE double click as it was: 1:1, then fit again. (A finger's double tap,
    // which the browsers report differently, is `a_phone_double_taps_an_image_back_to_fit`.)
    let zoom = || {
        eval(
            &tab,
            "document.querySelector('#previewBody .artifact-stage').dataset.zoom",
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    let fitted = zoom();
    let centre = eval(&tab, "(function(){ var r = document.querySelector('#previewBody .artifact-stage').getBoundingClientRect(); return JSON.stringify([r.left + r.width / 2, r.top + r.height / 2]); })()");
    let centre: Vec<f64> = serde_json::from_str(centre.as_str().unwrap()).unwrap();
    let double_click = || {
        use headless_chrome::protocol::cdp::Input::{
            DispatchMouseEvent, DispatchMouseEventTypeOption, MouseButton,
        };
        for count in [1, 2] {
            for kind in [
                DispatchMouseEventTypeOption::MousePressed,
                DispatchMouseEventTypeOption::MouseReleased,
            ] {
                tab.call_method(DispatchMouseEvent {
                    Type: kind,
                    x: centre[0],
                    y: centre[1],
                    modifiers: None,
                    timestamp: None,
                    button: Some(MouseButton::Left),
                    buttons: None,
                    click_count: Some(count),
                    force: None,
                    tangential_pressure: None,
                    tilt_x: None,
                    tilt_y: None,
                    twist: None,
                    delta_x: None,
                    delta_y: None,
                    pointer_Type: None,
                })
                .unwrap();
            }
        }
    };
    double_click();
    until(
        &tab,
        "document.querySelector('#previewBody .artifact-stage').dataset.zoom === '100'",
        "a mouse double click to show the image at 1:1",
        Duration::from_secs(5),
        "document.querySelector('#previewBody .artifact-stage').dataset.zoom",
    );
    double_click();
    until(
        &tab,
        &format!(
            "document.querySelector('#previewBody .artifact-stage').dataset.zoom === '{fitted}'"
        ),
        "a second mouse double click to fit it again",
        Duration::from_secs(5),
        "document.querySelector('#previewBody .artifact-stage').dataset.zoom",
    );
}

/// #313, the owner: images "can not pinch zoom … in either the popup float window or in preview pane
/// (on mac both supports pinch zoom)". The preview pane's image is drawn by the same shared viewer
/// as the floating one (`shared/image-view.js`), which read one pointer and the ctrl+wheel a Mac's
/// pinch sends — never a phone's two fingers. On a phone, two fingers spreading on the pane's image
/// zoom it in.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_app_shell_preview_pinch_zooms_an_image_on_a_phone() {
    let _serial = serial();
    let (base, stores, repo) = fixture("files-pinch");
    std::fs::write(repo.join("shot.png"), big_png(1200, 800)).unwrap();
    let m = Monitor::spawn(Kind::V1, 2804, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 390, 844);
    open_shell(&m, &tab, true);
    click_path(&tab, &repo, "shot.png");
    let stage = "#previewBody .artifact-stage";
    until(
        &tab,
        &format!("(function(){{ var s = document.querySelector('{stage}'); var i = s && s.querySelector('img'); return !!i && i.complete && i.naturalWidth === 1200 && Number(s.dataset.zoom || 0) > 0 && s.getBoundingClientRect().width > 200; }})()"),
        "the image in the pane, fitted",
        Duration::from_secs(20),
        PANE,
    );
    std::thread::sleep(Duration::from_millis(300));
    let zoom = || {
        eval(
            &tab,
            &format!("Number(document.querySelector('{stage}').dataset.zoom)"),
        )
        .as_f64()
        .unwrap()
    };
    let fit = zoom();
    // As JSON text: `eval` hands an array back by reference, not by value.
    let centre: Vec<f64> = serde_json::from_str(eval(&tab, &format!("JSON.stringify((function(){{ var r = document.querySelector('{stage}').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }})())")).as_str().unwrap_or("[]")).unwrap_or_default();
    harness::pinch(&tab, centre[0], centre[1], 60.0, 240.0, 10);
    until(
        &tab,
        &format!(
            "Number(document.querySelector('{stage}').dataset.zoom) >= {}",
            fit * 2.5
        ),
        "two fingers spreading on the pane's image to zoom it in",
        Duration::from_secs(5),
        &format!("document.querySelector('{stage}').dataset.zoom + ' from {fit}'"),
    );
    assert!(zoom() > fit, "zoomed in from {fit}");
}

/// #s649, found by the app's layout walk: on a phone the pane's head kept its Download and reveal 40
/// points wide, its tab 36 tall, and the image's zoom bar 40 tall, under the 44 points a phone's
/// targets are (#313). With an image in the pane each is a finger's 44 points, side by side without
/// overlapping, and every point of the 44-point disc around a control's centre hits it (21 points out
/// along each axis, 15 along each diagonal: a round control is a disc). The reader here is at this
/// machine, so the head's More menu offers the reveal (#s735: upright as sideways, the file's actions
/// are its rows); More, each row, Download (offered to a reader elsewhere) and print take the same rule.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_s_pane_controls_take_a_finger_s_44_points() {
    let _serial = serial();
    let (base, stores, repo) = fixture("files-pane-targets");
    std::fs::write(repo.join("shot.png"), big_png(1200, 800)).unwrap();
    let m = Monitor::spawn(Kind::V1, 3206, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 390, 844);
    open_shell(&m, &tab, true);
    click_path(&tab, &repo, "shot.png");
    until(
        &tab,
        "(function(){ var s = document.querySelector('#previewBody .artifact-stage'); var i = s && s.querySelector('img'); var z = document.querySelector('#previewBody [data-zoom-bar]'); return !!i && i.complete && i.naturalWidth === 1200 && !!z && !z.hidden; })()",
        "the image in the pane, with its zoom bar",
        Duration::from_secs(20),
        PANE,
    );
    std::thread::sleep(Duration::from_millis(400));
    // Measured by the same rule wherever a control is: each in `sels` drawn, a finger's 44 points, the
    // disc round its centre hitting it, and no overlap with the control beside it.
    let measure = |sels: &[&str]| -> serde_json::Value {
        let list = serde_json::to_string(sels).unwrap();
        let raw = eval(
            &tab,
            &format!("(function(){{ var out = {{}}, boxes = {{}}; {list}.forEach(function (sel) {{ var e = document.querySelector(sel); if (!e || e.hidden || !e.getClientRects().length) {{ out[sel] = null; return; }} var r = e.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2; var missed = []; [[0, 0], [-21, 0], [21, 0], [0, -21], [0, 21], [-15, -15], [-15, 15], [15, -15], [15, 15]].forEach(function (d) {{ var dx = d[0], dy = d[1]; var h = document.elementFromPoint(cx + dx, cy + dy); if (!h || (h !== e && !e.contains(h))) missed.push([dx, dy, h ? (h.id || String(h.className) || h.tagName) : null]); }}); boxes[sel] = r; out[sel] = {{ w: Math.round(r.width), h: Math.round(r.height), missed: missed, gap: null }}; }}); Object.keys(boxes).forEach(function (a) {{ var r = boxes[a]; Object.keys(boxes).forEach(function (b) {{ var o = boxes[b]; if (a === b || o.left >= r.left || o.bottom <= r.top || o.top >= r.bottom) return; var g = Math.round(r.left - o.right); if (out[a].gap === null || g < out[a].gap) out[a].gap = g; }}); }}); return JSON.stringify(out); }})()"),
        );
        serde_json::from_str(raw.as_str().unwrap_or("null"))
            .unwrap_or_else(|_| panic!("the pane's controls: unreadable: {raw}"))
    };
    let check = |seen: &serde_json::Value, drawn: &[&str]| {
        for sel in drawn {
            assert!(!seen[sel].is_null(), "{sel} is drawn: {seen}");
        }
        for (sel, c) in seen.as_object().unwrap() {
            if c.is_null() {
                continue;
            }
            assert!(
                c["h"].as_i64().unwrap_or(0) >= 44 && c["w"].as_i64().unwrap_or(0) >= 44,
                "{sel} is a finger's 44 points: {seen}"
            );
            assert_eq!(
                c["missed"].as_array().map(Vec::len),
                Some(0),
                "a finger anywhere in the 44 points around {sel}'s centre takes it: {seen}"
            );
            if let Some(gap) = c["gap"].as_i64() {
                assert!(
                    gap >= 0,
                    "{sel} does not overlap the control beside it: {seen}"
                );
            }
        }
    };
    let head = measure(&[
        "#previewTabs .preview-tab.on",
        "#previewHead .preview-more",
        "#previewHead #closePreview",
        "#previewBody [data-zoom=\"out\"]",
        "#previewBody [data-zoom=\"fit\"]",
        "#previewBody [data-zoom=\"in\"]",
        "#previewBody [data-zoom=\"actual\"]",
    ]);
    check(
        &head,
        &[
            "#previewTabs .preview-tab.on",
            "#previewHead .preview-more",
            "#previewBody [data-zoom=\"out\"]",
            "#previewBody [data-zoom=\"in\"]",
        ],
    );
    // Upright the file's actions are rows of the head's More menu (#s735): a reader at this machine is
    // offered the reveal there, one elsewhere the Download, and a row takes the same rule.
    eval(
        &tab,
        "document.querySelector('#previewHead .preview-more').click(); 'ok'",
    );
    let reveal = "#previewHead .preview-more-menu [data-preview-more=\"reveal\"]";
    check(&measure(&[reveal]), &[reveal]);
    eval(
        &tab,
        "document.querySelector('#previewHead .preview-more').click(); 'ok'",
    );
}

/// #374: what a session HANDS to the reader is downloadable wherever it lives, on a phone too. The
/// owner sent two films with `SendUserFile` from `~/Movies` and could only reveal them in Finder or
/// copy the path — useless on a paired phone — because a page reads a file only where the render
/// allowlist reaches AND a hosted session explains the path, and `~/Movies` is neither. A file the
/// agent sent, or the user pasted, is handed over; the allowlist and containment are for paths a
/// transcript merely mentions.
///
/// The world: the owner's allowlist (the session's repo alone); a 9 MB film outside every root, so
/// over the viewer's cap as well, which streams it as a download; a pasted image whose original
/// the client saved under `<home>/uploads/<session>/`, which the allowlist does not reach either;
/// and, outside it too, a file the prompt names after an `@` and one the client read back after a
/// compaction, the same record, of which only the first is handed over (#s836).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_downloads_what_the_session_handed_over_wherever_it_lives() {
    const HANDED: &str = "5e5510a1-0000-4000-8000-000000000374";
    let _serial = serial();
    let base = base("files-handed");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let film = elsewhere.join("tour.mp4");
    let mut bytes = vec![
        0u8, 0, 0, 0x20, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0xff,
    ];
    bytes.resize(9 * 1024 * 1024, 0);
    std::fs::write(&film, &bytes).unwrap();
    let original = stores
        .root
        .join("uploads")
        .join(HANDED)
        .join("0a1b2c3d-image.png");
    std::fs::create_dir_all(original.parent().unwrap()).unwrap();
    std::fs::write(&original, harness::base64_bytes(harness::WIDE_PNG_B64)).unwrap();

    let mut jsonl =
        harness::pasted_image_sized("here is a screenshot", &at("00:01"), harness::TINY_PNG_B64);
    jsonl += &format!(
        "{{\"type\":\"attachment\",\"timestamp\":\"{}\",\"attachment\":{{\"type\":\"inlined_image_paths\",\"paths\":[{:?}]}}}}\n",
        at("00:02"),
        original.display().to_string()
    );
    jsonl += &user_at("send me the film", &at("00:10"));
    jsonl += &format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"s1\",\"name\":\"SendUserFile\",\"input\":{{\"files\":[{:?}],\"caption\":\"the film\",\"status\":\"normal\",\"display\":\"render\"}}}}]}},\"timestamp\":\"{}\"}}\n",
        film.display().to_string(),
        at("00:11")
    );
    jsonl += &tool_result_at("s1", &at("00:12"));
    // #s836: Claude Code writes the same `file` record for a file the prompt names after an `@`
    // and for one it reads back into context after a compaction. Both lie outside the allowlist
    // here: the named one is the person's and handed over, the re-read is the session's own.
    let named = elsewhere.join("named.md");
    let reread = elsewhere.join("reread.md");
    std::fs::write(&named, "named by the person\n").unwrap();
    std::fs::write(&reread, "read back by the client\n").unwrap();
    let file_record = |p: &std::path::Path, ts: &str| {
        let p = p.display().to_string();
        format!(
            "{}\n",
            serde_json::json!({"type": "attachment", "timestamp": ts, "attachment": {"type": "file",
                "filename": p, "displayPath": p, "savedCopyFraming": "x",
                "content": {"type": "text", "file": {"filePath": p, "content": "x\n", "numLines": 1}}}})
        )
    };
    jsonl += &user_at(&format!("read @{}", named.display()), &at("00:20"));
    jsonl += &file_record(&named, &at("00:20"));
    jsonl += &assistant_at("read it", &at("00:21"));
    jsonl += &compaction_at(&at("00:30"));
    jsonl += &format!(
        "{}\n",
        serde_json::json!({"type": "user", "isCompactSummary": true, "timestamp": at("00:30"),
            "message": {"role": "user", "content": "This session is being continued from a previous conversation."}})
    );
    jsonl += &file_record(&reread, &at("00:30"));
    jsonl += &user_at("thanks", &at("00:40"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(HANDED, &jsonl);

    // The owner's allowlist, in this monitor's own state dir: the session's repo and nothing else.
    let state = base.join("state-2933");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            repo.display().to_string()
        ),
    )
    .unwrap();
    let m = Monitor::spawn(Kind::V1, 2933, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={HANDED}"));
    let selector = format!("[data-reference-path={:?}]", film.display().to_string());
    until(
        &tab,
        &format!("!!document.querySelector({selector:?}) && !!document.querySelector('[data-attachment][data-path$=\"-image.png\"]')"),
        "the delivered film and the pasted image",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );

    // The film: offered for reading, and the pane hands it over as a download of its real size.
    let fsig = eval(
        &tab,
        &format!("document.querySelector({selector:?}).getAttribute('data-reference-fsig') || ''"),
    );
    assert!(
        !fsig.as_str().unwrap_or("").is_empty(),
        "a delivered file outside the allowlist and every root is still offered for reading"
    );
    eval(
        &tab,
        &format!("document.querySelector({selector:?}).click(); 'ok'"),
    );
    until(
        &tab,
        "!!document.querySelector('#previewBody [data-preview-download]')",
        "the pane offering the film as a download",
        Duration::from_secs(20),
        PANE,
    );
    let pane = eval(&tab, "document.getElementById('previewBody').innerText");
    assert!(
        pane.as_str().unwrap_or("").contains("9.0 MB"),
        "the film's own size, from the streamed download's head: {pane:?}"
    );
    // #s36: a touch device hands a download to the share sheet where the browser has one (Chrome on
    // macOS does, on a loopback page; Linux's does not). This case holds the SAVE, so the sheet is
    // taken away; `a_phone_download_opens_the_share_sheet_and_a_desktop_saves` holds the sheet.
    eval(
        &tab,
        "delete Navigator.prototype.share; delete Navigator.prototype.canShare; 'ok'",
    );
    let home = harness::HomeDownloads::now();
    eval(
        &tab,
        "document.querySelector('#previewBody [data-preview-download]').click(); 'ok'",
    );
    until(
        &tab,
        "document.getElementById('toast').textContent === 'Download started'",
        "the whole film fetched and saved",
        Duration::from_secs(20),
        "document.getElementById('toast').textContent",
    );
    // #s254: the save is real, so it lands in the test browser's own folder, byte for byte the
    // film, and never in the developer's ~/Downloads, where every run used to leave a copy.
    let saved = harness::until_downloaded(&browser, "tour.mp4", Duration::from_secs(30));
    assert!(
        std::fs::read(&saved).unwrap() == bytes,
        "the saved film is the film itself"
    );
    home.assert_gained_nothing_like("tour");

    // The pasted image: its saved original is served, so the lightbox opens the original rather
    // than the downscaled copy the transcript carries.
    let fetched = eval(
        &tab,
        "(async function(){ var a = document.querySelector('[data-attachment][data-path$=\"-image.png\"]'); var r = await fetch('/file?path=' + encodeURIComponent(a.dataset.path) + '&sig=' + encodeURIComponent(a.dataset.fsig || ''), { cache: 'no-store' }); return r.status + ' ' + (r.headers.get('content-type') || ''); })()",
    );
    assert_eq!(
        fetched.as_str().unwrap_or(""),
        "200 image/png",
        "a pasted image's original under uploads is served whatever the allowlist says"
    );

    // #s836: the file the person named after an `@` is served wherever it lives…
    let named_sel = format!(
        "[data-attachment][data-path={:?}]",
        named.display().to_string()
    );
    until(
        &tab,
        &format!("!!document.querySelector({named_sel:?})"),
        "the file the prompt named, under the person's bubble",
        Duration::from_secs(20),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(-300) : 'no transcript'",
    );
    let named_fetch = eval(
        &tab,
        &format!("(async function(){{ var a = document.querySelector({named_sel:?}); var r = await fetch('/file?path=' + encodeURIComponent(a.dataset.path) + '&sig=' + encodeURIComponent(a.dataset.fsig || ''), {{ cache: 'no-store' }}); return r.status + ' ' + await r.text(); }})()"),
    );
    assert_eq!(
        named_fetch.as_str().unwrap_or(""),
        "200 named by the person\n",
        "a file the prompt named is handed over outside the allowlist"
    );
    // …and the same record read back after a compaction is offered for nothing: no stamp in the
    // records the page receives, and `/file` refuses it. Before #s836 it was stamped as handed and
    // served past the allowlist. Read from the records, not the drawn page, so a folded divider
    // cannot hide it.
    let reread_seen = eval(
        &tab,
        &format!(
            "(async function(){{ var sid = {HANDED:?}, want = {:?}; var p = await (await fetch('/pull?session=' + sid + '&cursor=0.0.0.0', {{ cache: 'no-store' }})).json(); var recs = (p.provisional || []).map(function(r){{ return typeof r === 'string' ? JSON.parse(r) : r; }}); if (p.committed_ext) {{ var t = await (await fetch('/records?session=' + sid + '&from=' + p.committed_ext.offset + '&len=' + p.committed_ext.len + '&epoch=' + p.epoch, {{ cache: 'no-store' }})).text(); t.split('\\n').filter(Boolean).forEach(function(l){{ recs.push(JSON.parse(l)); }}); }} var hits = []; (function walk(v){{ if (v && typeof v === 'object') {{ if (v.att_path === want) hits.push(v); Object.keys(v).forEach(function(k){{ walk(v[k]); }}); }} }})(recs); if (!hits.length) return 'not in ' + recs.length + ' records'; var s = hits[0].att_fsig || ''; var r = await fetch('/file?path=' + encodeURIComponent(want) + '&sig=' + encodeURIComponent(s), {{ cache: 'no-store' }}); return (s ? 'stamped ' : 'unstamped ') + r.status; }})()",
            reread.display().to_string()
        ),
    );
    assert_eq!(
        reread_seen.as_str().unwrap_or(""),
        "unstamped 404",
        "a file read back after a compaction is not the person's to hand over"
    );
}

/// #s7: a file a transcript MENTIONS is readable under the render allowlist, wherever the session
/// ran. The owner, from a phone: a session in `~/code/knack` edited a file in a linked worktree at
/// `~/code/knack-work/wt-b40`; the page offered it (the allowlist names `~/code`) and the pane said
/// "HTTP 404 · The original path may be gone, or the file is outside what this monitor may read",
/// though the file was there — containment knew only the session's own roots. The world here has
/// that shape: an allowlist naming the case's root, a session in `repo/`, its reads in a sibling
/// `wt/`. And a file deleted after the page offered it says it is GONE, naming the path.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_reads_a_mentioned_file_outside_the_session_under_the_allowlist() {
    const SID: &str = "5e5510a1-0000-4000-8000-0000000000s7";
    let _serial = serial();
    let base = base("files-ceiling");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    let wt = base.join("wt");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join("tests.rs"), "fn a_worktree_test() {}\n").unwrap();
    std::fs::write(wt.join("gone.rs"), "fn soon_deleted() {}\n").unwrap();
    let mut jsonl = user_at("look at the worktree", &at("00:01"));
    for (i, file) in ["tests.rs", "gone.rs"].iter().enumerate() {
        let path = wt.join(file).display().to_string();
        let ts = at(&format!("00:1{i}"));
        jsonl += &read_tool_at(&format!("t{i}"), &path, &ts);
        jsonl += &tool_result_at(&format!("t{i}"), &ts);
    }
    // #s24: a file in a Claude worktree of the session's repo, which was removed afterwards —
    // the owner's `~/code/agent-metrics/.claude/worktrees/s39/crates/am-web/src/page.rs`.
    let removed = repo.join(".claude/worktrees/s39/crates");
    jsonl += &read_tool_at(
        "t9",
        &removed.join("page.rs").display().to_string(),
        &at("00:19"),
    );
    jsonl += &tool_result_at("t9", &at("00:19"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let state = base.join("state-2937");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            base.display().to_string()
        ),
    )
    .unwrap();
    let m = Monitor::spawn(Kind::V1, 2937, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    until(
        &tab,
        "document.querySelectorAll('[data-reference-path]').length >= 3",
        "the three read paths",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    // Taken away after the page offered it: what the owner meets when a worktree is removed.
    std::fs::remove_file(wt.join("gone.rs")).unwrap();

    click_path(&tab, &wt, "tests.rs");
    until(
        &tab,
        "(document.getElementById('previewBody').innerText || '').indexOf('fn a_worktree_test') >= 0",
        "the worktree file shown in the pane",
        Duration::from_secs(20),
        PANE,
    );

    click_path(&tab, &wt, "gone.rs");
    until(
        &tab,
        "(document.getElementById('previewBody').innerText || '').indexOf('This file is gone') >= 0",
        "the pane saying the file is gone",
        Duration::from_secs(20),
        PANE,
    );
    let pane = eval(&tab, "document.getElementById('previewBody').innerText");
    let pane = pane.as_str().unwrap_or("");
    assert!(
        pane.contains(&wt.join("gone.rs").display().to_string()),
        "it names the path: {pane}"
    );
    assert!(
        !pane.contains("may be gone, or"),
        "and no longer says it may be either: {pane}"
    );

    // #s24: gone with its worktree, and the pane says which worktree.
    click_path(&tab, &removed, "page.rs");
    until(
        &tab,
        "(document.getElementById('previewBody').innerText || '').indexOf('the worktree s39 was removed after the session') >= 0",
        "the pane naming the removed worktree",
        Duration::from_secs(20),
        PANE,
    );
}

/// #s1138 (Hong's choice on #s1137, "Open files the session created itself"): a file the session
/// created with its own `Write` opens in the pane wherever it lives, as one it sent does, from the
/// `Write` and from every later call naming it. Hong met it as a document an agent wrote under
/// `~/.cache` that the pane would not open. A file the session only edited, and one its `Write`
/// overwrote ("a file someone else made"), are mentions: outside the allowlist they are offered for
/// nothing, and `/file` refuses them.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_reads_a_file_the_session_created_wherever_it_lives() {
    const SID: &str = "5e5510a1-0000-4000-8000-000000001138";
    let _serial = serial();
    let base = base("files-created");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let notes = elsewhere.join("notes.md");
    let conf = elsewhere.join("conf.toml");
    let over = elsewhere.join("over.md");
    std::fs::write(&notes, "# Notes\n\ncreated by the session\n").unwrap();
    std::fs::write(&conf, "edited = \"only\"\n").unwrap();
    std::fs::write(&over, "overwritten by the session\n").unwrap();
    let call = |id: &str, name: &str, input: serde_json::Value, ts: &str| {
        format!(
            "{}\n",
            serde_json::json!({"type": "assistant", "timestamp": ts, "message": {"role": "assistant",
                "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
        )
    };
    let result = |id: &str, text: &str, tur: serde_json::Value, ts: &str| {
        format!(
            "{}\n",
            serde_json::json!({"type": "user", "timestamp": ts, "toolUseResult": tur, "message": {"role": "user",
                "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}})
        )
    };
    let (n, c, o) = (
        notes.display().to_string(),
        conf.display().to_string(),
        over.display().to_string(),
    );
    let mut jsonl = user_at("write the notes", &at("00:01"));
    jsonl += &call(
        "w1",
        "Write",
        serde_json::json!({"file_path": n, "content": "# Notes\n"}),
        &at("00:02"),
    );
    jsonl += &result(
        "w1",
        &format!("File created successfully at: {n}"),
        serde_json::json!({"type": "create", "filePath": n, "content": "# Notes\n", "structuredPatch": []}),
        &at("00:03"),
    );
    jsonl += &call(
        "e1",
        "Edit",
        serde_json::json!({"file_path": n, "old_string": "x", "new_string": "y"}),
        &at("00:04"),
    );
    jsonl += &result(
        "e1",
        &format!("The file {n} has been updated successfully."),
        serde_json::json!({"filePath": n, "oldString": "x", "newString": "y", "structuredPatch": []}),
        &at("00:05"),
    );
    jsonl += &call(
        "e2",
        "Edit",
        serde_json::json!({"file_path": c, "old_string": "x", "new_string": "y"}),
        &at("00:06"),
    );
    jsonl += &result(
        "e2",
        &format!("The file {c} has been updated successfully."),
        serde_json::json!({"filePath": c, "oldString": "x", "newString": "y", "structuredPatch": []}),
        &at("00:07"),
    );
    jsonl += &call(
        "w2",
        "Write",
        serde_json::json!({"file_path": o, "content": "x\n"}),
        &at("00:08"),
    );
    jsonl += &result(
        "w2",
        &format!("The file {o} has been updated successfully."),
        serde_json::json!({"type": "update", "filePath": o, "content": "x\n", "structuredPatch": [], "originalFile": "y\n"}),
        &at("00:09"),
    );
    jsonl += &assistant_at("done", &at("00:10"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let state = base.join("state-4138");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            repo.display().to_string()
        ),
    )
    .unwrap();
    let m = Monitor::spawn(Kind::V1, 4138, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    let offers = |p: &str| format!("[data-reference-path={p:?}]");
    until(
        &tab,
        &format!(
            "document.querySelectorAll({:?}).length >= 2 && !!document.querySelector({:?}) && !!document.querySelector({:?})",
            offers(&n),
            offers(&c),
            offers(&o)
        ),
        "the created file's two heads, the edited one and the overwritten one",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    // Every offer of the created file carries a file stamp, the `Write`'s and the `Edit`'s after
    // it; the other two carry none, being outside the allowlist.
    let stamps = |p: &str| {
        eval(
            &tab,
            &format!(
                "JSON.stringify([].map.call(document.querySelectorAll({:?}), function (e) {{ return !!e.getAttribute('data-reference-fsig'); }}))",
                offers(p)
            ),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    assert_eq!(
        stamps(&n),
        "[true,true]",
        "the created file, from both heads"
    );
    assert_eq!(stamps(&c), "[false]", "the file the session only edited");
    assert_eq!(stamps(&o), "[false]", "the file its Write overwrote");

    click_path(&tab, &elsewhere, "notes.md");
    until(
        &tab,
        "(document.getElementById('previewBody').innerText || '').indexOf('created by the session') >= 0",
        "the created file shown in the pane",
        Duration::from_secs(20),
        PANE,
    );
    // The other two: whatever the page holds for them, `/file` serves neither.
    let refused = |p: &str| {
        eval(
            &tab,
            &format!(
                "(async function(){{ var e = document.querySelector({:?}); var s = e.getAttribute('data-reference-fsig') || e.getAttribute('data-reference-sig') || ''; var r = await fetch('/file?path=' + encodeURIComponent({p:?}) + '&sig=' + encodeURIComponent(s), {{ cache: 'no-store' }}); return String(r.status); }})()",
                offers(p)
            ),
        )
        .as_str()
        .unwrap_or("")
        .to_string()
    };
    for p in [&c, &o] {
        let status = refused(p);
        assert!(status != "200" && !status.is_empty(), "{p}: {status}");
    }
}

/// #s11, the owner: "the images do not get the same treatment of detached view? This probably
/// matters more to the desktop version". On the desktop an image gets the ↗ Markdown has, in the
/// preview pane, opening a tab of its own that draws the image whole, at its real size, with the
/// shared zoom: a file the session read by its stamp, an image the transcript embeds by its bytes,
/// handed over through sessionStorage. Since #s223 an embedded image opens in the pane on one click,
/// as a file does, so both reach the tab from there.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_image_opens_in_a_tab_of_its_own_from_the_pane() {
    const IMG: &str = "5e5510a1-0000-4000-8000-0000000000s11";
    let _serial = serial();
    let base = base("files-image-tab");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("big.png"), big_png(1200, 800)).unwrap();
    let mut jsonl =
        harness::pasted_image_sized("here is a screenshot", &at("00:01"), harness::WIDE_PNG_B64);
    let path = repo.join("big.png").display().to_string();
    jsonl += &read_tool_at("t1", &path, &at("00:02"));
    jsonl += &tool_result_at("t1", &at("00:03"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(IMG, &jsonl);
    let m = Monitor::spawn(Kind::V1, 2970, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={IMG}"));
    until(
        &tab,
        "document.querySelectorAll('[data-reference-path]').length >= 1 && !!document.querySelector('.prompt-image img')",
        "the read image's path and the pasted image",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    let opened = |want: &str| harness::opened_tab(&browser, want, Duration::from_secs(20));
    let whole = "(function(){ var s = document.querySelector('#detachedView > .detached-stage'); var i = s && s.querySelector('img'); return !!i && !document.querySelector('#detachedView > .detached-unavailable') && i.complete && i.naturalWidth === 1200 && i.getBoundingClientRect().width > 100; })()";
    let what = "(function(){ var s = document.querySelector('#detachedView > .detached-stage'); return location.href + ' | ' + (s ? s.className + ' | ' + s.innerText.slice(0, 200) + ' | ' + ((s.querySelector('img') || {}).naturalWidth) : 'no stage: ' + (document.getElementById('detachedView') || {}).innerText); })()";

    // The pane: a file the session read.
    click_path(&tab, &repo, "big.png");
    until(
        &tab,
        "(function(){ var i = document.querySelector('#previewBody .artifact-stage img'); var b = document.querySelector('#previewHead .preview-newtab'); return !!i && i.naturalWidth === 1200 && !!b && !b.hidden && b.offsetWidth > 0; })()",
        "the image in the pane, with the pane's ↗",
        Duration::from_secs(20),
        PANE,
    );
    harness::click_when_settled(
        &tab,
        "#previewHead .preview-newtab",
        "the pane's ↗ to hold still where a reader can press it",
    );
    let own = opened("/image?");
    until(
        &own,
        whole,
        "the read image whole in a tab of its own",
        Duration::from_secs(20),
        what,
    );
    assert!(
        own.get_url().contains("sig="),
        "a file goes by its stamp: {}",
        own.get_url()
    );

    // An image the transcript embeds opens in the pane too since #s223 (it opened the lightbox
    // before), and the pane's ↗ hands its bytes to a tab of its own. The tab just opened came to
    // the front; a click on a page in the background waits for a frame that never comes.
    tab.activate().unwrap();
    eval(
        &tab,
        "document.querySelector('.prompt-image').click(); 'ok'",
    );
    until(
        &tab,
        "(function(){ var i = document.querySelector('#previewBody .artifact-stage img'); var b = document.querySelector('#previewHead .preview-newtab'); return !!i && i.naturalWidth > 1 && (i.getAttribute('src') || '').indexOf('data:') === 0 && !!b && !b.hidden && b.offsetWidth > 0; })()",
        "the pasted image in the pane, with the pane's ↗",
        Duration::from_secs(20),
        PANE,
    );
    harness::click_when_settled(
        &tab,
        "#previewHead .preview-newtab",
        "the pane's ↗ to hold still where a reader can press it, for the pasted image",
    );
    let held = opened("held=");
    until(
        &held,
        whole,
        "the pasted image whole in a tab of its own",
        Duration::from_secs(20),
        what,
    );
    assert!(
        !held.get_url().contains("data:"),
        "the bytes ride sessionStorage, not the address: {}",
        held.get_url()
    );
}

/// #s27, the owner from a phone (a session after a compaction, whose context carried files back
/// as `file` attachments with their text): the attachment card offered "Reveal in file manager",
/// which a phone cannot use (#335), and its "Open preview" did not show the file in mdrev. On a
/// phone the card offers no reveal, and the preview is mdrev's: a Markdown file as a document.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_opens_a_carried_file_in_mdrev_and_is_offered_no_reveal() {
    const SID27: &str = "5e5510a1-0000-4000-8000-0000000000s27";
    let _serial = serial();
    let base = base("files-carried-phone");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(repo.join("memory")).unwrap();
    let path = repo.join("memory/threat-model.md");
    std::fs::write(&path, "# Threat model\n\nline 2\n").unwrap();
    let mut jsonl = user_at("carry on", &at("00:01"));
    jsonl += &harness::assistant_at("Picking up where the summary left off.", &at("00:02"));
    jsonl += &harness::restored_file_at(
        &path.display().to_string(),
        "../../memory/threat-model.md",
        3,
        &at("00:02"),
    );
    let output = base.join("tmp/tasks/bbndtuivb.output");
    std::fs::create_dir_all(output.parent().unwrap()).unwrap();
    std::fs::write(&output, "line 1\nline 2\nline 3\n").unwrap();
    jsonl += &harness::restored_file_at(
        &output.display().to_string(),
        "../../../../tmp/tasks/bbndtuivb.output",
        3,
        &at("00:02"),
    );
    jsonl += &user_at("next", &at("00:03"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID27, &jsonl);
    // A phone over the tailnet (#s29: what is offered beside a file depends on where the reader is).
    let m = Monitor::spawn_remote(Kind::V1, 2938, &base, Some(&stores));
    let (_browser, tab) = harness::remote_phone(440, 956);
    m.open_remote(&tab, &format!("?ui=app&session={SID27}"));
    until(
        &tab,
        "document.querySelectorAll('[data-attachment-action]').length > 0",
        "the carried file's card",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    // Open the card if it starts closed, then read what it offers.
    eval(&tab, "(function(){ var r = [...document.querySelectorAll('.renderer.closed')].find(function (r) { return r.querySelector('[data-attachment-action]'); }); if (r) r.querySelector(':scope > .renderer-head').click(); return 'ok'; })()");
    let offers = eval(
        &tab,
        "JSON.stringify([...document.querySelectorAll('.renderer-note [data-attachment-action]')].map(function (b) { return b.dataset.attachmentAction + ':' + b.textContent.trim(); }))",
    );
    let offers = offers.as_str().unwrap_or("").to_string();
    let dom = eval(&tab, "(function(){ var a = document.querySelector('[data-attachment-action]'); var r = a && a.closest('.renderer, .turn'); return r ? r.outerHTML.slice(0, 1500) : 'none'; })()");
    assert!(
        offers.contains("preview:"),
        "the card offers its preview: {offers} {dom:?}"
    );
    assert!(
        !offers.contains("reveal:"),
        "and no file manager to a reader elsewhere: {offers}"
    );
    assert!(
        offers.contains("download:"),
        "but the file, as a download: {offers}"
    );
    let open = |name: &str| {
        eval(&tab, &format!("(function(){{ var b = [...document.querySelectorAll('.renderer-note [data-attachment-action=\"preview\"]')].find(function (b) {{ return /{name}/.test(b.dataset.path); }}); if (!b) return 'none'; b.click(); return 'ok'; }})()"))
    };
    assert_eq!(open("threat-model").as_str(), Some("ok"));
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host article.doc')",
        "the carried Markdown shown by mdrev as a document",
        Duration::from_secs(30),
        PANE,
    );
    // The FILE, as a Read target opens it (the owner's choice): mdrev mounted over the file's own
    // directory or checkout — not over the monitor's `held` store, which is where the text the
    // transcript carried goes, shown in the bare reader. `repo` is no checkout, so the root is the
    // nearest folder above the file that holds `.git` (the workspace's, where the scratch sits in
    // it, on a Mac and on CI), else `memory/` itself (under /tmp on the build box, #s833).
    let root = eval(&tab, "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); return h ? h.dataset.root : null; })()");
    let root = root.as_str().unwrap_or("").to_string();
    let want = path
        .ancestors()
        .skip(1)
        .find(|d| d.join(".git").exists())
        .unwrap_or_else(|| path.parent().unwrap());
    assert_eq!(
        root,
        want.display().to_string(),
        "the file itself, over its own directory or checkout"
    );
    // The pane is a sheet over the transcript on a phone: shut it before the next card.
    eval(&tab, "(function(){ var c = document.querySelector('[data-close-preview], #previewClose, .preview-close'); if (c) c.click(); return 'ok'; })()");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(open("bbndtuivb").as_str(), Some("ok"));
    until(
        &tab,
        "!!document.querySelector('#previewBody .mdrev-host .source-view .src-line')",
        "the carried task output shown by mdrev as source",
        Duration::from_secs(30),
        PANE,
    );
    // Once the file is gone, the card still shows what the transcript carried, in mdrev's reader.
    // A reader coming back to the session later: a fresh page, the file gone since.
    std::fs::remove_file(&output).unwrap();
    m.open_remote(&tab, &format!("?ui=app&session={SID27}"));
    until(
        &tab,
        "document.querySelectorAll('.renderer-note [data-attachment-action=\"preview\"]').length >= 2 || document.querySelectorAll('.renderer.closed').length > 0",
        "the session again",
        Duration::from_secs(30),
        PANE,
    );
    eval(&tab, "(function(){ document.querySelectorAll('.renderer.closed').forEach(function (r) { if (r.querySelector('[data-attachment-action]')) r.querySelector(':scope > .renderer-head').click(); }); return 'ok'; })()");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(open("bbndtuivb").as_str(), Some("ok"));
    until(
        &tab,
        "(function(){ var h = document.querySelector('#previewBody .mdrev-host'); var v = h && h.querySelector('.source-view'); return !!v && h.dataset.root === 'held' && v.innerText.indexOf('line 3') >= 0; })()",
        "the carried text, held, in mdrev, once the file is gone",
        Duration::from_secs(30),
        PANE,
    );
}

/// #s28, the owner: "some of the diff blocks are associated with bash command, and they carry a
/// file name (e.g. CLAUDE.md), can we provide user the ability to open such files?" Each file a
/// shell command changed leads its note as an offered path, which the app shell opens in the
/// preview pane (mdrev, for Markdown). Its classic-page leg went with the monitor's classic view
/// (#s98).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_file_a_shell_command_changed_opens_from_its_note() {
    const SID28: &str = "5e5510a1-0000-4000-8000-0000000000s28";
    let _serial = serial();
    let base = base("files-bash-edit-note");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let claude_md = repo.join("CLAUDE.md");
    std::fs::write(&claude_md, "# Project rules\n\nPROBE_S28_RULES\n").unwrap();
    let path = claude_md.display().to_string();
    let call = serde_json::json!({"type": "assistant", "timestamp": at("00:03"), "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "python3 - <<'PY'\nedit CLAUDE.md\nPY"}}]}});
    let result = serde_json::json!({"type": "user", "timestamp": at("00:04"), "toolUseResult": {"stdout": "done", "stderr": "",
        "bashEditDiff": {"moreFiles": 0, "changedFiles": [path], "files": [{"filePath": path, "hunks": [{"oldStart": 3, "oldLines": 1,
            "newStart": 3, "newLines": 1, "lines": ["-old rule", "+PROBE_S28_RULES"]}]}]}},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b1", "content": "done"}]}});
    let mut jsonl = user_at("tighten the rules", &at("00:01"));
    jsonl += &harness::assistant_at("Editing the rules file.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("Done.", &at("00:05"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID28, &jsonl);
    let m = Monitor::spawn(Kind::V1, 2939, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);

    // The app shell: open the run, then the command, and the note leads with the file as a link.
    m.open(&tab, &format!("?ui=app&session={SID28}"));
    until(
        &tab,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run holding the command",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&tab, "(function(){ var r = document.querySelector('.renderer.closed'); if (r) r.querySelector(':scope > .renderer-head').click(); return 'ok'; })()");
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &tab,
        &format!(
            "!!document.querySelector('.renderer-note-file[data-reference-path={:?}]')",
            path
        ),
        "the changed file as a link on its note",
        Duration::from_secs(20),
        PANE,
    );
    let link = eval(&tab, "(function(){ var l = document.querySelector('.renderer-note-file'); return JSON.stringify({ text: l.textContent, rest: l.parentElement.textContent, fsig: !!l.dataset.referenceFsig }); })()");
    let link: serde_json::Value =
        serde_json::from_str(link.as_str().unwrap_or("{}")).unwrap_or_default();
    assert_eq!(link["text"], "CLAUDE.md", "the name is the link: {link}");
    assert_eq!(
        link["rest"], "CLAUDE.md · Added 1 line, removed 1 line",
        "and the note reads as before: {link}"
    );
    assert_eq!(link["fsig"], true, "offered for reading: {link}");
    eval(
        &tab,
        "(function(){ document.querySelector('.renderer-note-file').click(); return 'ok'; })()",
    );
    until(
        &tab,
        "(function(){ var d = document.querySelector('#previewBody .mdrev-host article.doc'); return !!d && d.innerText.indexOf('PROBE_S28_RULES') >= 0; })()",
        "the changed file in the preview pane, by mdrev",
        Duration::from_secs(30),
        PANE,
    );
}

/// #s115, the owner: a Bash output too large for the transcript (#s114: the client keeps its first
/// 30,000 bytes and saves the whole) opens with a note offering the saved file — its name the
/// link, above the notice — which opens the WHOLE output in the preview pane: on the desktop
/// and on a remote phone under an allowlist naming the store (the owner's lists
/// `~/.claude/projects`). Its classic-page leg went with the monitor's classic view (#s98).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_cut_bash_output_opens_its_saved_whole_from_its_note() {
    const SID115: &str = "5e5510a1-0000-4000-8000-000000000115";
    let _serial = serial();
    let base = base("files-saved-output");
    let stores = Stores::new(&base);
    let transcript = stores.claude_session(SID115, "");
    let saved_dir = transcript.with_extension("").join("tool-results");
    std::fs::create_dir_all(&saved_dir).unwrap();
    let saved = saved_dir.join("b1.txt");
    std::fs::write(&saved, "line 1\nline 2\nline 3\nPROBE_S115_TAIL\n").unwrap();
    let path = saved.display().to_string();
    let call = serde_json::json!({"type": "assistant", "timestamp": at("00:03"), "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "cargo test --all"}}]}});
    let result = serde_json::json!({"type": "user", "timestamp": at("00:04"), "toolUseResult": {"stdout": "line 1\nline 2",
        "stderr": "", "interrupted": false, "isImage": false, "noOutputExpected": false,
        "persistedOutputPath": path, "persistedOutputSize": 387_096},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b1",
            "content": format!("<persisted-output>\nOutput too large (378 KB). Full output saved to: {path}\n\nPreview (first 2KB):\nline 1\n...\n</persisted-output>")}]}});
    let mut jsonl = user_at("run the whole suite", &at("00:01"));
    jsonl += &harness::assistant_at("Running it.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("Done.", &at("00:05"));
    stores.claude_session(SID115, &jsonl);
    let note =
        format!("document.querySelector('.renderer-note-file[data-reference-path={path:?}]')");
    let open_runs = "(function(){ var r = document.querySelector('.renderer.closed'); if (r) r.querySelector(':scope > .renderer-head').click(); return 'ok'; })()";
    let whole = "(function(){ var b = document.querySelector('#previewBody'); return !!b && b.innerText.indexOf('PROBE_S115_TAIL') >= 0; })()";

    // The app shell on the desktop: the note leads with the file as a link, above the notice, and
    // opens the whole output in the pane.
    let m = Monitor::spawn(Kind::V1, 3091, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID115}"));
    until(
        &tab,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run holding the command",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&tab, open_runs);
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &tab,
        &format!("!!{note}"),
        "the saved output as a link on its note",
        Duration::from_secs(20),
        PANE,
    );
    let link = eval(&tab, &format!("(function(){{ var l = {note}; var n = [...document.querySelectorAll('.transcript *')].find(function (e) {{ return e.children.length === 0 && e.textContent.indexOf('[Output too large: the first 13 of 387,096 bytes are shown below.') === 0; }}) || [...document.querySelectorAll('.transcript pre, .transcript code')].find(function (e) {{ return e.textContent.indexOf('[Output too large') === 0; }}); return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, fsig: !!l.dataset.referenceFsig, above: !!n && l.getBoundingClientRect().bottom <= n.getBoundingClientRect().top + 1 }}); }})()"));
    let link: serde_json::Value =
        serde_json::from_str(link.as_str().unwrap_or("{}")).unwrap_or_default();
    assert_eq!(link["text"], "b1.txt", "the name is the link: {link}");
    assert_eq!(link["rest"], "b1.txt — the whole output", "{link}");
    assert_eq!(link["fsig"], true, "offered for reading: {link}");
    assert_eq!(
        link["above"], true,
        "above the notice that opens the output: {link}"
    );
    eval(
        &tab,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &tab,
        whole,
        "the whole output in the preview pane",
        Duration::from_secs(30),
        PANE,
    );

    // A remote phone, under an allowlist naming the store as the owner's names ~/.claude/projects.
    let state = base.join("state-3092");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            transcript.parent().unwrap().display().to_string()
        ),
    )
    .unwrap();
    let phone_monitor = Monitor::spawn_remote(Kind::V1, 3092, &base, Some(&stores));
    let (_phone_browser, phone) = harness::remote_phone(390, 844);
    phone_monitor.open_remote(&phone, &format!("?ui=app&session={SID115}"));
    until(
        &phone,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run, on the phone",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&phone, open_runs);
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &phone,
        &format!("!!{note} && !!{note}.dataset.referenceFsig"),
        "the saved output offered for reading on the phone",
        Duration::from_secs(20),
        PANE,
    );
    eval(
        &phone,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &phone,
        whole,
        "the whole output on the phone",
        Duration::from_secs(30),
        PANE,
    );
}

/// The classic page (`agent-replay --html`) for one transcript over the case's stores, served by
/// this process's own server (as `unsigned.rs` serves it): what `found` answers once it answers a
/// non-empty string, asked every 250ms for 10s, else the empty string. `found` expands what it
/// needs itself (`btn-exp`). Every variable set for the server is put back, a panic included,
/// since a later case's monitor or in-process server inherits this process's environment.
fn classic_page_reads(
    base: &std::path::Path,
    stores: &Stores,
    transcript: &std::path::Path,
    found: &str,
) -> String {
    struct EnvBack(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for EnvBack {
        fn drop(&mut self) {
            for (k, v) in self.0.drain(..) {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
    let mut set: Vec<(&'static str, PathBuf)> = vec![("CLAUDE_REPLAY_CACHE", base.to_path_buf())];
    set.extend(stores.envs());
    let _back = EnvBack(set.iter().map(|(k, _)| (*k, std::env::var_os(k))).collect());
    for (k, v) in &set {
        std::env::set_var(k, v);
    }
    let args = claude_replay_present::Args {
        no_cache: true,
        ..Default::default()
    };
    let server =
        claude_replay_html::start_server(&args, &[transcript.to_path_buf()]).expect("server");
    let (_classic_browser, page) = chrome_tab();
    page.navigate_to(&server.url_for_root(0).expect("hosted"))
        .unwrap();
    page.wait_until_navigated().unwrap();
    let mut seen = String::new();
    for _ in 0..40 {
        seen = eval(&page, found).as_str().unwrap_or("").to_string();
        if !seen.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    seen
}

/// #s925: a Bash command the Qoder CLI moved to the background at its time limit (client
/// 1.1.86-hotfix.17, measured 2026-12-08 on denali) keeps what it printed before the move in
/// `initialOutput`, which no other record holds. Both pages draw it on the command's card after the
/// client's notice, under its label; before, the card drew the notice alone. A Qoder-store session,
/// read through the Qoder adapter, written by hand from the result's key list.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_backgrounded_qoder_commands_output_before_the_move_is_on_its_card() {
    const SID925: &str = "5e5510a1-0000-4000-8000-000000000925";
    const VERSION: &str = "1.1.86-hotfix.17";
    let _serial = serial();
    let base = base("files-backgrounded-output");
    let stores = Stores::new(&base);
    let notice = "Command moved to the background at its time limit (task b925).";
    let label = "[Output before the command moved to the background:]";
    let printed = "counting nests\nPROBE_S925_SO_FAR east ridge 14\n";
    let call = serde_json::json!({"type": "assistant", "version": VERSION, "sessionId": SID925,
        "timestamp": at("00:03"), "message": {"role": "assistant", "content": [{"type": "tool_use",
        "id": "b925", "name": "Bash", "input": {"command": "count-nests --all"}}]}});
    let result = serde_json::json!({"type": "user", "version": VERSION, "sessionId": SID925,
        "timestamp": at("00:04"), "toolUseResult": {"kind": "backgrounded",
        "telemetryExecutionId": "00000000-0000-4000-8000-000000000925", "pid": 39250,
        "taskId": "b925", "outputFile": "/tmp/skua/b925.output", "stdout": notice,
        "command": "count-nests --all", "initialOutput": printed, "backgroundReason": "timeout",
        "totalLines": 2, "totalBytes": printed.len(), "processStarted": true},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b925",
            "content": "Command moved to the background (task b925). Output: /tmp/skua/b925.output"}]}});
    let mut jsonl = user_at("count the nests", &at("00:01"));
    jsonl += &harness::assistant_at("Counting them.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("It is still counting.", &at("00:05"));
    let transcript = stores.qoder_session(SID925, &jsonl);
    // Where the probe is drawn: whether the notice, then the label, come before it in the same
    // block. Each page opens what is folded until it shows.
    let order = format!(
        "var e = [...document.querySelectorAll('pre, code')].find(function (x) {{ return x.textContent.indexOf('PROBE_S925_SO_FAR') >= 0; }}); \
         if (!e) return ''; var t = e.textContent; \
         return JSON.stringify({{ notice: t.indexOf({notice:?}), label: t.indexOf({label:?}), probe: t.indexOf('PROBE_S925_SO_FAR') }});"
    );

    // The app shell on the desktop.
    let m = Monitor::spawn(Kind::V1, 3925, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID925}"));
    let shell_found = format!("(function(){{ var r = document.querySelector('.renderer.closed'); if (r) {{ var h = r.querySelector(':scope > .renderer-head'); if (h) h.click(); }} {order} }})()");
    let mut shell = String::new();
    for _ in 0..80 {
        shell = eval(&tab, &shell_found).as_str().unwrap_or("").to_string();
        if !shell.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let shell_text = eval(&tab, "(function(){ var t = document.querySelector('.transcript'); return t ? t.innerText.slice(0, 600) : 'no transcript'; })()");

    // The classic page.
    let classic_found = format!(
        "(function(){{ var b = document.getElementById('btn-exp'); if (b) b.click(); {order} }})()"
    );
    let classic = classic_page_reads(&base, &stores, &transcript, &classic_found);

    for (page, seen, context) in [
        ("the app shell", &shell, shell_text.to_string()),
        ("the classic page", &classic, String::new()),
    ] {
        let seen: serde_json::Value = serde_json::from_str(seen).unwrap_or_default();
        let (n, l, p) = (
            seen["notice"].as_i64().unwrap_or(-1),
            seen["label"].as_i64().unwrap_or(-1),
            seen["probe"].as_i64().unwrap_or(-1),
        );
        assert!(
            p >= 0,
            "{page} draws what the command printed before the move: {seen} {context}"
        );
        assert!(n >= 0, "{page}: the client's notice is drawn: {seen}");
        assert!(
            n < l && l < p,
            "{page}: the client's notice, then the label, then the output: {seen}"
        );
    }
}

/// #s808: a Bash command run in the background (Claude Code 2.1.334 records `backgroundOutputPath`)
/// opens with a note offering the file its output is written into — its name the link, above the
/// client's sentence naming it — which opens in the preview pane: on the desktop under the default
/// policy, where the session's scratch explains it (#283), and on a remote phone under an allowlist
/// naming that scratch. The classic page (`agent-replay --html`) draws the same note with the
/// file as its stamped path link.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_background_commands_output_opens_from_its_note() {
    const SID808: &str = "5e5510a1-0000-4000-8000-000000000808";
    let _serial = serial();
    let base = base("files-background-output");
    let stores = Stores::new(&base);
    let tasks = stores.claude_scratch("-r").join(SID808).join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let output_file = tasks.join("b808.output");
    std::fs::write(
        &output_file,
        "compiling\nrunning 12 tests\nPROBE_S808_OUTPUT\n",
    )
    .unwrap();
    let path = output_file.display().to_string();
    let sentence =
        format!("Command running in background with ID: b808. Output is being written to: {path}");
    let call = serde_json::json!({"type": "assistant", "version": "2.1.334", "timestamp": at("00:03"),
        "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "b808", "name": "Bash",
        "input": {"command": "cargo test --all", "run_in_background": true}}]}});
    let result = serde_json::json!({"type": "user", "version": "2.1.334", "timestamp": at("00:04"),
        "toolUseResult": {"stdout": "", "stderr": "", "interrupted": false, "isImage": false,
        "noOutputExpected": false, "backgroundTaskId": "b808", "backgroundOutputPath": path},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b808",
            "content": sentence}]}});
    let mut jsonl = user_at("run the whole suite in the background", &at("00:01"));
    jsonl += &harness::assistant_at("Starting it.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("It is running.", &at("00:05"));
    let transcript = stores.claude_session(SID808, &jsonl);
    let note =
        format!("document.querySelector('.renderer-note-file[data-reference-path={path:?}]')");
    let open_runs = "(function(){ var r = document.querySelector('.renderer.closed'); if (r) r.querySelector(':scope > .renderer-head').click(); return 'ok'; })()";
    let shown = "(function(){ var b = document.querySelector('#previewBody'); return !!b && b.innerText.indexOf('PROBE_S808_OUTPUT') >= 0; })()";

    // The app shell on the desktop, under the default policy: the note leads with the file as a
    // link, above the client's sentence, and opens the output in the pane.
    let m = Monitor::spawn(Kind::V1, 3808, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID808}"));
    until(
        &tab,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run holding the command",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&tab, open_runs);
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &tab,
        &format!("!!{note}"),
        "the output file as a link on its note",
        Duration::from_secs(20),
        PANE,
    );
    let link = eval(&tab, &format!("(function(){{ var l = {note}; var n = [...document.querySelectorAll('.transcript pre, .transcript code')].find(function (e) {{ return e.textContent.indexOf('Command running in background with ID: b808.') === 0; }}); return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, fsig: !!l.dataset.referenceFsig, above: !!n && l.getBoundingClientRect().bottom <= n.getBoundingClientRect().top + 1 }}); }})()"));
    let link: serde_json::Value =
        serde_json::from_str(link.as_str().unwrap_or("{}")).unwrap_or_default();
    assert_eq!(link["text"], "b808.output", "the name is the link: {link}");
    assert_eq!(link["rest"], "b808.output — the command's output", "{link}");
    assert_eq!(
        link["fsig"], true,
        "offered for reading: the session's scratch explains it: {link}"
    );
    assert_eq!(
        link["above"], true,
        "above the client's sentence naming the file: {link}"
    );
    eval(
        &tab,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &tab,
        shown,
        "the command's output in the preview pane",
        Duration::from_secs(30),
        PANE,
    );

    // A remote phone, under an allowlist naming Claude Code's scratch (the owner's lists
    // /private/tmp/claude-502).
    let state = base.join("state-3809");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            stores.root.join("claude-scratch").display().to_string()
        ),
    )
    .unwrap();
    let phone_monitor = Monitor::spawn_remote(Kind::V1, 3809, &base, Some(&stores));
    let (_phone_browser, phone) = harness::remote_phone(390, 844);
    phone_monitor.open_remote(&phone, &format!("?ui=app&session={SID808}"));
    until(
        &phone,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run, on the phone",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&phone, open_runs);
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &phone,
        &format!("!!{note} && !!{note}.dataset.referenceFsig"),
        "the output file offered for reading on the phone",
        Duration::from_secs(20),
        PANE,
    );
    eval(
        &phone,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &phone,
        shown,
        "the command's output on the phone",
        Duration::from_secs(30),
        PANE,
    );

    // The classic page: the note's name is the stamped path link.
    let link = format!(".note .tool-path[data-path={path:?}]");
    let found = format!("(function(){{ var l = document.querySelector({link:?}); if (l) return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, sig: l.hasAttribute('data-sig') }}); var b = document.getElementById('btn-exp'); if (b) b.click(); return ''; }})()");
    let classic = classic_page_reads(&base, &stores, &transcript, &found);
    let classic: serde_json::Value = serde_json::from_str(&classic).unwrap_or_default();
    assert_eq!(
        classic["text"], "b808.output",
        "the classic page draws the name as the link: {classic}"
    );
    assert_eq!(
        classic["rest"], "b808.output — the command's output",
        "{classic}"
    );
    assert_eq!(classic["sig"], true, "with its stamp: {classic}");
}

/// #s928: a Bash command the Qoder CLI moved to the background (client 1.1.86-hotfix.17) names the
/// file it keeps writing into as `outputFile`, in the CLI's temp folder for the project
/// (`<per-user temp dir>/qoder-cli-<uid>/<project slug>/<session id>/tasks/`). Its card opens with
/// #s808's note, the file's name the link, which opens in the preview pane on the desktop under the
/// default policy: the session explains its project's folder in that temp folder (Hong on #s930,
/// "Offer it from the Qoder CLI temp folder"; `QODER_SCRATCH_ROOT` is the case's). The classic page
/// (`agent-replay --html`) draws the same note with the file as its stamped path link. Before, both
/// drew the client's notice alone. A Qoder-store session written by hand from the result's keys.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_backgrounded_qoder_commands_output_opens_from_its_note() {
    const SID928: &str = "5e5510a1-0000-4000-8000-000000000928";
    const VERSION: &str = "1.1.86-hotfix.17";
    let _serial = serial();
    let base = base("files-qoder-background-output");
    let stores = Stores::new(&base);
    let tasks = stores.qoder_scratch("-r").join(SID928).join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let output_file = tasks.join("b928.output");
    std::fs::write(
        &output_file,
        "counting nests\neast ridge 14\nPROBE_S928_OUTPUT\n",
    )
    .unwrap();
    let path = output_file.display().to_string();
    let notice = "Command moved to the background at its time limit (task b928).";
    let call = serde_json::json!({"type": "assistant", "version": VERSION, "sessionId": SID928,
        "timestamp": at("00:03"), "message": {"role": "assistant", "content": [{"type": "tool_use",
        "id": "b928", "name": "Bash", "input": {"command": "count-nests --all"}}]}});
    let result = serde_json::json!({"type": "user", "version": VERSION, "sessionId": SID928,
        "timestamp": at("00:04"), "toolUseResult": {"kind": "backgrounded",
        "telemetryExecutionId": "00000000-0000-4000-8000-000000000928", "pid": 39280,
        "taskId": "b928", "outputFile": path, "stdout": notice,
        "command": "count-nests --all", "initialOutput": "", "backgroundReason": "timeout",
        "totalLines": 0, "totalBytes": 0, "processStarted": true},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b928",
            "content": format!("Command moved to the background (task b928). Output: {path}")}]}});
    let mut jsonl = user_at("count the nests", &at("00:01"));
    jsonl += &harness::assistant_at("Counting them.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("It is still counting.", &at("00:05"));
    let transcript = stores.qoder_session(SID928, &jsonl);
    let note =
        format!("document.querySelector('.renderer-note-file[data-reference-path={path:?}]')");
    let open_runs = "(function(){ var r = document.querySelector('.renderer.closed'); if (r) r.querySelector(':scope > .renderer-head').click(); return 'ok'; })()";
    let shown = "(function(){ var b = document.querySelector('#previewBody'); return !!b && b.innerText.indexOf('PROBE_S928_OUTPUT') >= 0; })()";

    // The app shell on the desktop, under the default policy: the note leads with the file as a
    // link, offered for reading, and opens the output in the pane.
    let m = Monitor::spawn(Kind::V1, 3928, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID928}"));
    until(
        &tab,
        "!!document.querySelector('.renderer[data-renderer-kind=\"activity\"]')",
        "the run holding the command",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    for _ in 0..3 {
        eval(&tab, open_runs);
        std::thread::sleep(Duration::from_millis(300));
    }
    until(
        &tab,
        &format!("!!{note}"),
        "the output file as a link on its note",
        Duration::from_secs(20),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 600) : 'no transcript'",
    );
    let link = eval(&tab, &format!("(function(){{ var l = {note}; return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, fsig: !!l.dataset.referenceFsig }}); }})()"));
    let link: serde_json::Value =
        serde_json::from_str(link.as_str().unwrap_or("{}")).unwrap_or_default();
    assert_eq!(link["text"], "b928.output", "the name is the link: {link}");
    assert_eq!(link["rest"], "b928.output — the command's output", "{link}");
    assert_eq!(
        link["fsig"], true,
        "offered for reading under the default policy (the pane below is what the temp folder earns): {link}"
    );
    eval(
        &tab,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &tab,
        shown,
        "the command's output in the preview pane",
        Duration::from_secs(30),
        PANE,
    );

    // The classic page: the note's name is the stamped path link.
    let link = format!(".note .tool-path[data-path={path:?}]");
    let found = format!("(function(){{ var l = document.querySelector({link:?}); if (l) return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, sig: l.hasAttribute('data-sig') }}); var b = document.getElementById('btn-exp'); if (b) b.click(); return ''; }})()");
    let classic = classic_page_reads(&base, &stores, &transcript, &found);
    let classic: serde_json::Value = serde_json::from_str(&classic).unwrap_or_default();
    assert_eq!(
        classic["text"], "b928.output",
        "the classic page draws the name as the link: {classic}"
    );
    assert_eq!(
        classic["rest"], "b928.output — the command's output",
        "{classic}"
    );
    assert_eq!(classic["sig"], true, "with its stamp: {classic}");
}

/// #s814: an Artifact read of one file (Claude Code 2.1.333 records `file_read`, its `saved_to` the
/// copy the client saved in the session's scratchpad) opens with a note offering that copy — its
/// name the link, above the client's text naming it — which opens in the preview pane: on the
/// desktop under the default policy, where the session's scratch explains it (#283), and on a
/// remote phone under an allowlist naming that scratch. The copy here is an HTML page, so the pane
/// shows it in its frame sandboxed without the monitor's origin, never as the monitor's own page.
/// The classic page (`agent-replay --html`) draws the same note with the copy as its stamped path
/// link.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn an_artifact_reads_saved_copy_opens_from_its_note() {
    const SID814: &str = "5e5510a1-0000-4000-8000-000000000814";
    let _serial = serial();
    let base = base("files-artifact-copy");
    let stores = Stores::new(&base);
    let copies = stores
        .claude_scratch("-r")
        .join(SID814)
        .join("scratchpad")
        .join("artifact-files")
        .join("c814");
    std::fs::create_dir_all(&copies).unwrap();
    let copy = copies.join("tern-survey.html");
    std::fs::write(
        &copy,
        "<!doctype html><title>Tern survey</title><h1>PROBE_S814_COPY</h1>",
    )
    .unwrap();
    let path = copy.display().to_string();
    let text = format!(
        "File saved: {path} (66 bytes, text/html, sha256 0f14)\nArtifact file tern-survey.html, version v2."
    );
    let call = serde_json::json!({"type": "assistant", "version": "2.1.333", "timestamp": at("00:03"),
        "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "a814", "name": "Artifact",
        "input": {"action": "read", "url": "https://example.test/artifact/tern", "path": "tern-survey.html"}}]}});
    let result = serde_json::json!({"type": "user", "version": "2.1.333", "timestamp": at("00:04"),
        "toolUseResult": {"file_read": {"url": "https://example.test/artifact/tern", "title": "Tern survey",
            "path": "tern-survey.html", "saved_to": path, "ver": "v2", "size_bytes": 66,
            "content_type": "text/html", "sha256": "0f14", "source": true}},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a814",
            "content": text}]}});
    let mut jsonl = user_at("read the survey page", &at("00:01"));
    jsonl += &harness::assistant_at("Reading it.", &at("00:02"));
    jsonl += &format!("{call}\n{result}\n");
    jsonl += &harness::assistant_at("It is a survey page.", &at("00:05"));
    let transcript = stores.claude_session(SID814, &jsonl);
    let note =
        format!("document.querySelector('.renderer-note-file[data-reference-path={path:?}]')");
    // Opens every folded card and run, then answers whether the note is drawn.
    let opened = format!("(function(){{ document.querySelectorAll('.renderer.closed > .renderer-head').forEach(function (h) {{ h.click(); }}); return !!{note}; }})()");
    let framed = "(function(){ var f = document.querySelector('#previewBody iframe.artifact-html-frame'); return !!f && f.getAttribute('sandbox') === 'allow-scripts' && (f.srcdoc || '').indexOf('PROBE_S814_COPY') >= 0; })()";

    // The app shell on the desktop, under the default policy: the note leads with the copy as a
    // link, above the client's text, and opens the page in the pane's sandboxed frame.
    let m = Monitor::spawn(Kind::V1, 3814, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID814}"));
    until(
        &tab,
        &opened,
        "the saved copy as a link on its note",
        Duration::from_secs(30),
        PANE,
    );
    let link = eval(&tab, &format!("(function(){{ var l = {note}; var n = [...document.querySelectorAll('.transcript pre, .transcript code')].find(function (e) {{ return e.textContent.indexOf('File saved: ') === 0; }}); return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, fsig: !!l.dataset.referenceFsig, above: !!n && l.getBoundingClientRect().bottom <= n.getBoundingClientRect().top + 1 }}); }})()"));
    let link: serde_json::Value =
        serde_json::from_str(link.as_str().unwrap_or("{}")).unwrap_or_default();
    assert_eq!(
        link["text"], "tern-survey.html",
        "the name is the link: {link}"
    );
    assert_eq!(link["rest"], "tern-survey.html — the saved copy", "{link}");
    assert_eq!(
        link["fsig"], true,
        "offered for reading: the session's scratch explains it: {link}"
    );
    assert_eq!(
        link["above"], true,
        "above the client's text naming the copy: {link}"
    );
    eval(
        &tab,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &tab,
        framed,
        "the saved copy in the pane's sandboxed frame",
        Duration::from_secs(30),
        PANE,
    );

    // A remote phone, under an allowlist naming Claude Code's scratch.
    let state = base.join("state-3815");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        format!(
            "{{\"mode\":\"allowlist\",\"dirs\":[{:?}]}}",
            stores.root.join("claude-scratch").display().to_string()
        ),
    )
    .unwrap();
    let phone_monitor = Monitor::spawn_remote(Kind::V1, 3815, &base, Some(&stores));
    let (_phone_browser, phone) = harness::remote_phone(390, 844);
    phone_monitor.open_remote(&phone, &format!("?ui=app&session={SID814}"));
    until(
        &phone,
        &format!("{opened} && !!{note}.dataset.referenceFsig"),
        "the saved copy offered for reading on the phone",
        Duration::from_secs(30),
        PANE,
    );
    eval(
        &phone,
        &format!("(function(){{ {note}.click(); return 'ok'; }})()"),
    );
    until(
        &phone,
        framed,
        "the saved copy in the pane's sandboxed frame on the phone",
        Duration::from_secs(30),
        PANE,
    );

    // The classic page: the note's name is the stamped path link.
    let link = format!(".note .tool-path[data-path={path:?}]");
    let found = format!("(function(){{ var l = document.querySelector({link:?}); if (l) return JSON.stringify({{ text: l.textContent, rest: l.parentElement.textContent, sig: l.hasAttribute('data-sig') }}); var b = document.getElementById('btn-exp'); if (b) b.click(); return ''; }})()");
    let classic = classic_page_reads(&base, &stores, &transcript, &found);
    let classic: serde_json::Value = serde_json::from_str(&classic).unwrap_or_default();
    assert_eq!(
        classic["text"], "tern-survey.html",
        "the classic page draws the name as the link: {classic}"
    );
    assert_eq!(
        classic["rest"], "tern-survey.html — the saved copy",
        "{classic}"
    );
    assert_eq!(classic["sig"], true, "with its stamp: {classic}");
}

/// What offers the file manager, visibly, anywhere on either page right now: the controls that
/// exist only for it, and any visible control whose words or title say "reveal" (not "revealed").
const REVEAL_CONTROLS: &str = r#"(function () {
  var docs = [document];
  document.querySelectorAll('iframe').forEach(function (f) { try { if (f.contentDocument) docs.push(f.contentDocument); } catch (e) {} });
  var seen = [];
  docs.forEach(function (d) {
    d.querySelectorAll('button, a, span, [role="button"]').forEach(function (e) {
      if (!e.offsetWidth && !e.offsetHeight) return;
      if (e.hidden || e.closest('[hidden]')) return;
      var own = [].map.call(e.childNodes, function (n) { return n.nodeType === 3 ? n.textContent : ''; }).join('').trim();
      var said = (own + ' ' + (e.getAttribute('title') || '') + ' ' + (e.getAttribute('aria-label') || '')).toLowerCase();
      var only = e.matches('[data-attachment-action="reveal"], .prompt-attachment-reveal, [data-preview-reveal], [data-lightbox-reveal], .preview-reveal, .areveal');
      if (only || (/\breveal\b/.test(said) && !/revealed/.test(said))) seen.push((e.className || e.tagName) + ': ' + said.slice(0, 60));
    });
  });
  return JSON.stringify(seen);
})()"#;

/// #s29, the owner: "Can you extend an audit to make sure we have no reveal in file manager in the
/// mobile rendering path?" (#s27 had found the process card still offering one on a phone.) A phone,
/// on the app shell, over a session that offers every kind of path the page draws — a Read target, one
/// outside the session (refused) and one gone, an Edit, a Write, a multi-file delivery, a prompt
/// attachment, a carried file, a pointer run, an image, a shell command's changed file. Everything
/// is expanded and every offered path and attachment is clicked: no control may offer the file
/// manager, and no `/__reveal` request may leave the page (the stub records it instead). Its
/// classic-page leg went with the monitor's classic view (#s98).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_is_never_offered_the_file_manager() {
    const SID29: &str = "5e5510a1-0000-4000-8000-0000000000s29";
    let _serial = serial();
    let base = base("files-phone-fm-audit");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    let elsewhere = base.join("elsewhere");
    for d in [repo.join("src"), repo.join("memory"), elsewhere.clone()] {
        std::fs::create_dir_all(d).unwrap();
    }
    let files = [
        ("src/lib.rs", "fn lib() {}\n"),
        ("prompt-note.md", "# Prompt note\n"),
        ("memory/m.md", "# Memory\n"),
        ("a.txt", "a\n"),
        ("b.txt", "b\n"),
        ("CLAUDE.md", "# Rules\n"),
    ];
    for (f, body) in files {
        std::fs::write(repo.join(f), body).unwrap();
    }
    std::fs::write(repo.join("shot.png"), PNG).unwrap();
    std::fs::write(elsewhere.join("secret.txt"), "outside\n").unwrap();
    let p = |f: &str| repo.join(f).display().to_string();
    let mut j = user_at("audit everything", &at("00:01"));
    j += &harness::restored_file_at(&p("prompt-note.md"), "prompt-note.md", 1, &at("00:01"));
    j += &harness::assistant_at("Reading, editing and delivering.", &at("00:02"));
    j += &read_tool_at("r1", &p("src/lib.rs"), &at("00:03"));
    j += &tool_result_at("r1", &at("00:03"));
    j += &read_tool_at(
        "r2",
        &elsewhere.join("secret.txt").display().to_string(),
        &at("00:04"),
    );
    j += &tool_result_at("r2", &at("00:04"));
    j += &read_tool_at("r3", &p("gone.rs"), &at("00:05"));
    j += &tool_result_at("r3", &at("00:05"));
    j += &read_tool_at("r4", &p("shot.png"), &at("00:06"));
    j += &tool_result_at("r4", &at("00:06"));
    j += &harness::edit_tool_at("e1", &p("src/lib.rs"), &at("00:07"));
    j += &harness::write_tool_at("w1", &p("new.py"), 4, &at("00:08"));
    j += &harness::send_user_file_at("s1", &[&p("a.txt"), &p("b.txt")], &at("00:09"));
    j += &harness::assistant_at("The context carried these back.", &at("00:10"));
    j += &harness::restored_file_at(&p("memory/m.md"), "../../memory/m.md", 1, &at("00:11"));
    for (i, f) in ["src/lib.rs", "a.txt", "b.txt"].iter().enumerate() {
        j += &harness::carried_file_at(&p(f), f, &at(&format!("00:1{}", i + 2)));
    }
    let path = p("CLAUDE.md");
    let call = serde_json::json!({"type": "assistant", "timestamp": at("00:20"), "message": {"role": "assistant",
        "content": [{"type": "tool_use", "id": "b1", "name": "Bash", "input": {"command": "python3 - <<'PY'\nedit\nPY"}}]}});
    let result = serde_json::json!({"type": "user", "timestamp": at("00:21"), "toolUseResult": {"stdout": "done", "stderr": "",
        "bashEditDiff": {"moreFiles": 0, "changedFiles": [path], "files": [{"filePath": path, "hunks": [{"oldStart": 1, "oldLines": 1,
            "newStart": 1, "newLines": 1, "lines": ["-# Old", "+# Rules"]}]}]}},
        "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "b1", "content": "done"}]}});
    j += &format!("{call}\n{result}\n");
    j += &harness::assistant_at("Done.", &at("00:22"));
    let j = j.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID29, &j);
    let m = Monitor::spawn_remote(Kind::V1, 2940, &base, Some(&stores));
    let (_browser, tab) = harness::remote_phone(440, 956);
    let stub = |tab: &headless_chrome::Tab| {
        eval(tab, STUB_REVEAL);
        eval(tab, "(function(){ document.querySelectorAll('iframe').forEach(function (f) { try { var w = f.contentWindow; w.__reveals = window.__reveals; var real = w.fetch; w.fetch = function (u, o) { var s = String(u); if (/__reveal\\?/.test(s)) { window.__reveals.push(s); return Promise.resolve(new Response('', {status: 200})); } return real(u, o); }; } catch (e) {} }); return 'ok'; })()");
    };
    let mut leaks: Vec<String> = Vec::new();
    let scan = |tab: &headless_chrome::Tab, at: &str, leaks: &mut Vec<String>| {
        let seen = eval(tab, REVEAL_CONTROLS);
        let seen = seen.as_str().unwrap_or("[]");
        if seen != "[]" {
            leaks.push(format!("{at}: {seen}"));
        }
    };

    // ── The app shell ──────────────────────────────────────────────────────────────────────
    m.open_remote(&tab, &format!("?ui=app&session={SID29}"));
    until(
        &tab,
        "document.querySelectorAll('[data-reference-path]').length >= 3",
        "the offered paths",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    stub(&tab);
    for _ in 0..12 {
        let more = eval(&tab, "(function(){ var b = document.querySelector('[data-process-more][aria-expanded=\"false\"]') || document.querySelector('.renderer.closed > button.renderer-head') || document.querySelector('.prompt-expand[aria-expanded=\"false\"]'); if (!b) return 'done'; b.click(); return 'more'; })()");
        if more.as_str() == Some("done") {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    scan(&tab, "app shell, everything open", &mut leaks);
    let targets = eval(
        &tab,
        "document.querySelectorAll('[data-reference-path], [data-attachment-action]').length",
    )
    .as_i64()
    .unwrap_or(0);
    assert!(
        targets >= 12,
        "the fixture offers every kind of path: {targets}"
    );
    for i in 0..targets {
        let what = eval(&tab, &format!("(function(){{ var e = document.querySelectorAll('[data-reference-path], [data-attachment-action]')[{i}]; if (!e) return 'none'; var w = (e.dataset.attachmentAction || 'path') + ' ' + (e.dataset.referencePath || e.dataset.path || ''); e.click(); return w; }})()"));
        std::thread::sleep(Duration::from_millis(700));
        scan(
            &tab,
            &format!("app shell after {}", what.as_str().unwrap_or("?")),
            &mut leaks,
        );
        eval(&tab, "(function(){ document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true})); var c = document.getElementById('closePreview'); if (c && c.offsetWidth) c.click(); return 'ok'; })()");
        std::thread::sleep(Duration::from_millis(300));
    }
    let sent = eval(&tab, "JSON.stringify(window.__reveals || [])");
    assert_eq!(
        sent.as_str(),
        Some("[]"),
        "no /__reveal request left a phone over the tailnet: {sent:?}"
    );
    assert!(
        leaks.is_empty(),
        "a phone over the tailnet was offered the file manager:\n{}",
        leaks.join("\n")
    );

    // The other half, so the audit cannot pass by offering nothing anywhere: a reader at THIS
    // machine — even in a window as narrow as a phone — is offered the file manager.
    let (_local, here) = chrome_tab();
    harness::phone(&here, 440, 956);
    m.pair(&here);
    m.open(&here, &format!("?ui=app&session={SID29}"));
    until(
        &here,
        "document.querySelectorAll('[data-reference-path]').length >= 3",
        "the offered paths, locally",
        Duration::from_secs(30),
        PANE,
    );
    eval(
        &here,
        &format!(
            "(function(){{ var e = document.querySelector('[data-reference-path={:?}]'); e.click(); return 'ok'; }})()",
            p("src/lib.rs")
        ),
    );
    // A narrow window lays the pane's head out as a phone's, the reveal a row of its More menu (#s735).
    until(
        &here,
        "(function(){ var b = document.querySelector('.preview-reveal'); if (!b || b.hidden) return false; if (b.offsetWidth) return true; var m = document.querySelector('#preview .preview-more'); if (!m || !m.offsetWidth) return false; m.click(); var row = document.querySelector('#preview .preview-more-menu [data-preview-more=\"reveal\"]'), seen = !!row && !!row.offsetWidth; m.click(); return seen; })()",
        "the pane's reveal, offered to a reader at this machine",
        Duration::from_secs(20),
        PANE,
    );
}

/// #s36, the owner: Download on a phone opened iOS's preview box ("Open in Preview", "More…"); it
/// should offer where the file goes — Photos, Files, or an app — and a desktop should simply save it
/// to Downloads. On a touch device the file goes to the system share sheet (the Web Share API, which
/// a case records rather than shows); a sheet the tap had expired for leaves it ready, and the next
/// tap shares it; a file over the in-memory limit streams to the browser's own download instead; a
/// desktop saves it. The world: a 9 MB film the agent sent (over the viewer cap, so the pane offers it
/// as a download), on a loopback page, which is a secure context.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_download_opens_the_share_sheet_and_a_desktop_saves() {
    const SID: &str = "5e5510a1-0000-4000-8000-000000000036";
    let _serial = serial();
    let base = base("files-share");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let film = repo.join("tour.mp4");
    let mut bytes = vec![
        0u8, 0, 0, 0x20, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0xff,
    ];
    bytes.resize(9 * 1024 * 1024, 0);
    std::fs::write(&film, &bytes).unwrap();
    let mut jsonl = user_at("send me the film", &at("00:10"));
    jsonl += &format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"s1\",\"name\":\"SendUserFile\",\"input\":{{\"files\":[{:?}],\"caption\":\"the film\",\"status\":\"normal\"}}}}]}},\"timestamp\":\"{}\"}}\n",
        film.display().to_string(),
        at("00:11")
    );
    jsonl += &tool_result_at("s1", &at("00:12"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let m = Monitor::spawn(Kind::V1, 2936, &base, Some(&stores), true);
    let selector = format!("[data-reference-path={:?}]", film.display().to_string());
    // The sheet and the save, recorded: `navigator.share` keeps what it was handed (and can be told to
    // refuse an expired tap); an anchor's click records the download it would start.
    let record = "(function(){ window.__shares = []; window.__saves = []; window.__refuse = 0; Navigator.prototype.canShare = function (d) { return !!(d && d.files && d.files.length); }; Navigator.prototype.share = function (d) { if (window.__refuse > 0) { window.__refuse--; var e = new Error('expired'); e.name = 'NotAllowedError'; return Promise.reject(e); } window.__shares.push(d.files.map(function (f) { return [f.name, f.size]; })); return Promise.resolve(); }; HTMLAnchorElement.prototype.click = function () { window.__saves.push([this.download, this.getAttribute('href').slice(0, 6)]); }; return 'ok'; })()";
    let open_film = |tab: &headless_chrome::Tab, query: &str| {
        m.open(tab, &format!("?ui=app&session={SID}{query}"));
        until(
            tab,
            &format!("!!document.querySelector({selector:?})"),
            "the delivered film",
            Duration::from_secs(30),
            "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 200) : 'no transcript'",
        );
        eval(tab, record);
        eval(
            tab,
            &format!("document.querySelector({selector:?}).click(); 'ok'"),
        );
        until(
            tab,
            "!!document.querySelector('#previewBody [data-preview-download]')",
            "the pane offering the film as a download",
            Duration::from_secs(20),
            PANE,
        );
    };
    let download = "document.querySelector('#previewBody [data-preview-download]').click(); 'ok'";
    // #s730: the control says what its tap does.
    let button = "document.querySelector('#previewBody [data-preview-download]').textContent";

    // A phone: the share sheet, with the film itself — and nothing saved.
    let (_browser, tab) = chrome_tab();
    harness::phone(&tab, 440, 956);
    m.pair(&tab);
    open_film(&tab, "");
    assert_eq!(
        eval(&tab, button),
        "Share",
        "a phone's control says Share, as its tap opens the sheet"
    );
    eval(&tab, download);
    until(
        &tab,
        "window.__shares.length === 1",
        "the film handed to the share sheet",
        Duration::from_secs(20),
        "JSON.stringify({ shares: window.__shares, saves: window.__saves, toast: document.getElementById('toast').textContent })",
    );
    assert_eq!(
        eval(&tab, "JSON.stringify([window.__shares, window.__saves])"),
        serde_json::Value::String(format!("[[[[\"tour.mp4\",{}]]],[]]", 9 * 1024 * 1024)),
        "the sheet gets the whole film under its own name, and no preview-box download starts"
    );
    // A tap that had expired by the time the file arrived: ready, and the next tap shares it.
    eval(&tab, "window.__refuse = 1; window.__shares = []; 'ok'");
    eval(&tab, download);
    until(
        &tab,
        "document.getElementById('toast').textContent === 'Ready — tap Share again to share it'",
        "the sheet refused for an expired tap, the film kept ready",
        Duration::from_secs(20),
        "document.getElementById('toast').textContent",
    );
    eval(&tab, download);
    until(
        &tab,
        "window.__shares.length === 1 && window.__saves.length === 0",
        "the next tap sharing the film at once",
        Duration::from_secs(20),
        "JSON.stringify({ shares: window.__shares, saves: window.__saves })",
    );
    // Over the in-memory limit: never read into the phone's memory, streamed to the browser's download.
    open_film(&tab, "&inMemoryMax=1048576");
    assert_eq!(
        eval(&tab, button),
        "Download",
        "a file too large to hold says Download, as it streams to the browser's download"
    );
    eval(&tab, download);
    until(
        &tab,
        "window.__saves.length === 1",
        "a file over the limit streamed rather than shared",
        Duration::from_secs(20),
        "JSON.stringify({ shares: window.__shares, saves: window.__saves })",
    );
    assert_eq!(
        eval(&tab, "JSON.stringify([window.__shares, window.__saves])"),
        serde_json::Value::String("[[],[[\"tour.mp4\",\"/file?\"]]]".into()),
        "the save follows /file itself, which streams it, and no sheet opens"
    );

    // A desktop: saved straight to Downloads, never a sheet.
    let (_desk_browser, desk) = chrome_tab();
    harness::resize(&desk, 1400.0, 900.0);
    m.pair(&desk);
    open_film(&desk, "");
    assert_eq!(
        eval(&desk, button),
        "Download",
        "a desktop's control says Download"
    );
    eval(&desk, download);
    until(
        &desk,
        "window.__saves.length === 1 && document.getElementById('toast').textContent === 'Download started'",
        "the film saved on a desktop",
        Duration::from_secs(20),
        "JSON.stringify({ shares: window.__shares, saves: window.__saves, toast: document.getElementById('toast').textContent })",
    );
    assert_eq!(
        eval(
            &desk,
            "JSON.stringify([window.__shares, window.__saves.map(function (s) { return s[0]; })])"
        ),
        serde_json::Value::String("[[],[\"tour.mp4\"]]".into()),
        "a desktop saves the file under its name and opens no sheet"
    );
}

/// #s730, Hong on a real iPhone: "the download works but the button shows like a down arrow which is
/// not ideal". Where a tap hands the file to the share sheet (a touch screen with the Web Share API),
/// every control that does so says Share and wears the share glyph; a desktop's stays ↓ and
/// Download. Both readers are elsewhere, so the control beside a file is its download: the prompt
/// attachment's, and the pane head's once the file is open. A file the pane cannot show says Share
/// in its body and its head alike, and Download in both when it is too large to hold, which streams
/// it. The share API is stubbed before the page loads, in both, so the pointer alone decides
/// (Chrome on Linux has no `navigator.share`).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_phone_shares_where_a_desktop_downloads() {
    const SID730: &str = "5e5510a1-0000-4000-8000-000000000730";
    use headless_chrome::protocol::cdp::Page;
    let _serial = serial();
    let base = base("files-share-glyph");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("notes.md"), "# Notes\n").unwrap();
    let note = repo.join("notes.md").display().to_string();
    // A file the pane cannot show, which the session hands over: the pane's body offers it, and the head
    // says the same as the body.
    let bin = repo.join("data.bin");
    std::fs::write(
        &bin,
        (0..4096u32)
            .map(|i| (i * 37 + 11) as u8)
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    let bin = bin.display().to_string();
    let mut j = user_at("look at my notes", &at("00:01"));
    j += &restored_file_at(&note, "notes.md", 1, &at("00:01"));
    j += &harness::assistant_at("Read them.", &at("00:02"));
    j += &format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"s1\",\"name\":\"SendUserFile\",\"input\":{{\"files\":[{bin:?}],\"caption\":\"the data\",\"status\":\"normal\"}}}}]}},\"timestamp\":\"{}\"}}\n",
        at("00:03")
    );
    j += &tool_result_at("s1", &at("00:04"));
    let j = j.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID730, &j);
    let m = Monitor::spawn_remote(Kind::V1, 2794, &base, Some(&stores));
    // The pane's download is the head's control where the head draws it (a desktop), and a row of the
    // head's More menu on a phone (#s735): its words and glyph are read where the reader finds them.
    let controls = r#"(function () {
      var b = document.querySelector('.prompt-attachment-download');
      var h = document.querySelector('#previewHead .preview-download');
      var said = function (e) { return [e.getAttribute('title'), e.getAttribute('aria-label'), e.querySelector('svg') ? 'svg' : e.textContent]; };
      var more = function () { var m = document.querySelector('#preview .preview-more'); if (!m || !m.getClientRects().length) return null; m.click(); var r = document.querySelector('#preview .preview-more-menu [data-preview-more="download"]'), out = null; if (r) { var g = r.querySelector('.preview-more-glyph'); out = [r.querySelector('.preview-more-label').textContent, g.querySelector('svg') ? 'svg' : g.textContent]; } m.click(); return out; };
      return JSON.stringify({ beside: b ? said(b) : null, head: h && !h.hidden && h.getClientRects().length ? said(h) : null, more: more() });
    })()"#;
    let walk = |tab: &headless_chrome::Tab| -> serde_json::Value {
        tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
            source: "Navigator.prototype.share = function () { return Promise.resolve(); }; Navigator.prototype.canShare = function () { return true; };".to_string(),
            world_name: None,
            include_command_line_api: None,
            run_immediately: None,
        })
        .expect("the share API stub is installed");
        m.open_remote(tab, &format!("?ui=app&session={SID730}"));
        until(
            tab,
            "!!document.querySelector('.prompt-attachment-download')",
            "the prompt attachment with its download beside it",
            Duration::from_secs(30),
            controls,
        );
        eval(
            tab,
            "document.querySelector('.prompt-attachment').click(); 'ok'",
        );
        until(
            tab,
            "(function () { var h = document.querySelector('#previewHead .preview-download'); return !!h && !h.hidden; })()",
            "the pane's head offering the note",
            Duration::from_secs(20),
            controls,
        );
        serde_json::from_str(eval(tab, controls).as_str().unwrap()).unwrap()
    };

    let (_browser, phone) = harness::remote_phone(440, 956);
    assert_eq!(
        walk(&phone),
        serde_json::json!({
            "beside": ["Share notes.md", "Share notes.md", "svg"],
            "head": null,
            "more": ["Share this file", "svg"],
        }),
        "a phone's controls say Share and wear the share glyph, the pane's as a row of its More menu"
    );
    // The file the pane cannot show: its body and the head both say Share; a file too large to hold
    // (`inMemoryMax` under its size) streams to the browser's download, and both say Download.
    let binary = |tab: &headless_chrome::Tab, query: &str| -> serde_json::Value {
        m.open_remote(tab, &format!("?ui=app&session={SID730}{query}"));
        let link = format!("[data-reference-path={bin:?}]");
        until(
            tab,
            &format!("!!document.querySelector({link:?})"),
            "the delivered data.bin",
            Duration::from_secs(30),
            "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 200) : 'no transcript'",
        );
        eval(
            tab,
            &format!("document.querySelector({link:?}).click(); 'ok'"),
        );
        until(
            tab,
            "!!document.querySelector('#previewBody [data-preview-download]') && (function () { var h = document.querySelector('#previewHead .preview-download'); return !!h && !h.hidden; })()",
            "the pane offering data.bin in its body and its head",
            Duration::from_secs(20),
            controls,
        );
        let read = r#"(function () { var b = document.querySelector('#previewBody [data-preview-download]'); var more = function () { var m = document.querySelector('#preview .preview-more'); if (!m || !m.getClientRects().length) return null; m.click(); var r = document.querySelector('#preview .preview-more-menu [data-preview-more="download"]'), out = null; if (r) { var g = r.querySelector('.preview-more-glyph'); out = [r.querySelector('.preview-more-label').textContent, g.querySelector('svg') ? 'svg' : g.textContent]; } m.click(); return out; }; return JSON.stringify({ body: b.textContent, more: more() }); })()"#;
        serde_json::from_str(eval(tab, read).as_str().unwrap()).unwrap()
    };
    assert_eq!(
        binary(&phone, ""),
        serde_json::json!({ "body": "Share", "more": ["Share this file", "svg"] }),
        "a file the pane cannot show says Share in its body and in the head's More menu"
    );
    assert_eq!(
        binary(&phone, "&inMemoryMax=1024"),
        serde_json::json!({ "body": "Download", "more": ["Download this file", "↓"] }),
        "a file too large to hold says Download in its body and in the head's More menu, as both stream it"
    );

    let rule = format!(
        "--host-resolver-rules=MAP {} 127.0.0.1",
        harness::REMOTE_HOST
    );
    let (_desk_browser, desk) = harness::chrome_with_tab(&[rule.as_str(), "--no-proxy-server"]);
    harness::resize(&desk, 1400.0, 900.0);
    assert_eq!(
        walk(&desk),
        serde_json::json!({
            "beside": ["Download notes.md", "Download notes.md", "↓"],
            "head": ["Download this file", "Download this file", "↓"],
            "more": null,
        }),
        "a desktop's stay ↓ and Download, in the head"
    );
}

/// What the right pane holds: its open state, each tab's id in order, the selected one, and what
/// the selected tab shows (an image's src head and width, or the first text).
const PANE_TABS: &str = "(function(){ var b = document.getElementById('previewBody'); var i = b && b.querySelector('.artifact-stage img'); return JSON.stringify({ open: !document.getElementById('app').classList.contains('preview-off'), tabs: [].slice.call(document.querySelectorAll('#previewTabs .preview-tab[data-preview-tab]')).map(function (t) { return t.dataset.previewTab; }), on: (document.querySelector('#previewTabs .preview-tab.on') || { dataset: {} }).dataset.previewTab || null, img: i ? [(i.getAttribute('src') || '').slice(0, 15), i.naturalWidth] : null, text: b ? b.innerText.slice(0, 80) : '' }); })()";

/// #s221/#s222/#s223 (Hong, 2026-10-23): an agent that reads three screenshots at once leaves three
/// consecutive image blocks, which draw as ONE event: "3 images", a strip of thumbnails each its own
/// record's row, and Open all. A lone image is one thumbnail and its name, with no Show/Hide step.
/// One click on any image opens it in the right pane, as a delivered file's name does; Open all puts
/// a group's images, or a send's files, in the pane as tabs in the block's order, the first
/// selected, a tab already open moved into place. A `#b…` link to an image in a group lands on its
/// thumbnail. On a phone the thumbnails are finger-sized and one tap opens the pane's sheet.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn consecutive_images_are_one_block_and_open_in_the_pane_one_by_one_or_all() {
    const SHOTS: &str = "5e5510a1-0000-4000-8000-0000000000s221";
    let _serial = serial();
    let base = base("files-image-group");
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("first.txt"), "the first delivered file\n").unwrap();
    std::fs::write(repo.join("second.txt"), "the second delivered file\n").unwrap();
    let line = |v: serde_json::Value| format!("{v}\n");
    let image = |id: &str, ts: &str| {
        line(
            serde_json::json!({"type": "user", "timestamp": ts, "message": {"role": "user", "content": [{
            "type": "tool_result", "tool_use_id": id,
            "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": harness::TINY_PNG_B64.trim()}}]}]}}),
        )
    };
    let mut jsonl = user_at("look at the screenshots", &at("00:01"));
    jsonl += &harness::assistant_at("reading the three of them", &at("00:02"));
    // Three Reads in ONE assistant message, as an agent issues them, then their three results.
    jsonl += &line(
        serde_json::json!({"type": "assistant", "timestamp": at("00:03"), "message": {"role": "assistant", "content":
        (0..3).map(|i| serde_json::json!({"type": "tool_use", "id": format!("r{i}"), "name": "Read", "input": {"file_path": format!("/tmp/shot{i}.png")}})).collect::<Vec<_>>()}}),
    );
    for i in 0..3 {
        jsonl += &image(&format!("r{i}"), &at(&format!("00:0{}", 4 + i)));
    }
    jsonl += &harness::assistant_at("and one more on its own", &at("00:10"));
    jsonl += &read_tool_at("r9", "/tmp/alone.png", &at("00:11"));
    jsonl += &image("r9", &at("00:12"));
    let first = repo.join("first.txt").display().to_string();
    let second = repo.join("second.txt").display().to_string();
    jsonl += &harness::send_user_file_at("s1", &[&first, &second], &at("00:13"));
    jsonl += &harness::assistant_at("all done", &at("00:14"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SHOTS, &jsonl);

    let m = Monitor::spawn(Kind::V1, 3203, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1400.0, 900.0);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SHOTS}"));
    until(
        &tab,
        "!!document.querySelector('.image-run') && !!document.querySelector('.renderer-image .image-thumb') && !!document.querySelector('.renderer-open-all')",
        "the image group, the lone image and the delivered files",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 400) : 'no transcript'",
    );
    let group = harness::eval(&tab, "JSON.stringify((function(){ var g = document.querySelector('.image-run'); var thumbs = [].slice.call(g.querySelectorAll('.image-thumb')); return { count: g.dataset.imageRun, lead: g.querySelector('.image-run-lead').textContent, all: !!g.querySelector('[data-open-all]'), thumbs: thumbs.map(function (t) { var r = t.getBoundingClientRect(); return [t.dataset.blockIndex || null, t.dataset.recordId || null, Math.round(r.height), !!t.querySelector('img')]; }), wrapperIndex: g.closest('[data-block-index]') ? 'nested' : 'none', lone: document.querySelectorAll('.renderer-image .image-thumb').length, toggles: document.querySelectorAll('[data-image-toggle]').length }; })())");
    let group: serde_json::Value = serde_json::from_str(group.as_str().unwrap()).unwrap();
    assert_eq!(
        (&group["count"], &group["lead"], &group["all"]),
        (
            &serde_json::json!("3"),
            &serde_json::json!("3 images"),
            &serde_json::json!(true)
        ),
        "three consecutive images are one block with a count and Open all: {group}"
    );
    let thumbs = group["thumbs"].as_array().unwrap();
    assert!(
        thumbs.iter().all(|t| t[0].is_string()
            && t[1].is_string()
            && t[2].as_i64().unwrap_or(0) > 20
            && t[2].as_i64().unwrap_or(999) <= 80
            && t[3] == true),
        "each thumbnail is its record's row, bounded and drawn: {group}"
    );
    assert_eq!(
        group["wrapperIndex"], "none",
        "the group is no row of its own: {group}"
    );
    assert_eq!(
        (&group["lone"], &group["toggles"]),
        (&serde_json::json!(1), &serde_json::json!(0)),
        "the lone image is one thumbnail, and nothing asks to Show it: {group}"
    );
    let ids: Vec<String> = thumbs
        .iter()
        .map(|t| t[1].as_str().unwrap().to_string())
        .collect();
    let pane = || -> serde_json::Value {
        serde_json::from_str(harness::eval(&tab, PANE_TABS).as_str().unwrap()).unwrap()
    };

    // One click on the second thumbnail: the pane, that image.
    harness::eval(
        &tab,
        "document.querySelectorAll('.image-run .image-thumb')[1].click(); 'ok'",
    );
    let second_tab = format!("attachment:{}", ids[1]);
    until(
        &tab,
        &format!("(function(){{ var p = JSON.parse(({PANE_TABS})); return p.open && p.on === '{second_tab}' && !!p.img && p.img[1] >= 1; }})()"),
        "one click to open the image in the pane",
        Duration::from_secs(10),
        PANE_TABS,
    );

    // Open all: the three, in the group's order, the first selected; the second's tab reused.
    harness::eval(
        &tab,
        "document.querySelector('.image-run [data-open-all]').click(); 'ok'",
    );
    let want: Vec<String> = ids.iter().map(|id| format!("attachment:{id}")).collect();
    until(
        &tab,
        &format!("(function(){{ var p = JSON.parse(({PANE_TABS})); return JSON.stringify(p.tabs.slice(-3)) === {:?} && p.on === {:?} && !!p.img; }})()", serde_json::to_string(&want).unwrap(), want[0]),
        "Open all to put the three in the pane, in order, the first selected",
        Duration::from_secs(10),
        PANE_TABS,
    );
    let after = pane();
    assert_eq!(
        after["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t.as_str() == Some(&second_tab))
            .count(),
        1,
        "the second image's tab is reused, not doubled: {after}"
    );
    assert_eq!(
        harness::eval(&tab, "JSON.stringify([].slice.call(document.querySelectorAll('#previewTabs .preview-tab-label')).slice(-3).map(function (l) { return l.textContent; }))"),
        "[\"image.png 1/3\",\"image.png 2/3\",\"image.png 3/3\"]",
        "the group's tabs say which of the group each is, the reused one too"
    );

    // The delivered files: Open all rides the send's head, beside "first.txt +1", so it is there
    // while the card is folded (it starts folded); a real click puts both in the pane, the first
    // selected and shown, and leaves the card as it was.
    let chip = harness::eval(&tab, "(function(){ var c = document.querySelector('.renderer-open-all'); c.scrollIntoView({ block: 'center' }); var r = c.getBoundingClientRect(); var hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return JSON.stringify({ inHead: !!c.closest('.renderer-head'), closed: c.closest('.renderer').classList.contains('closed'), w: Math.round(r.width), hit: !!hit && (hit === c || c.contains(hit)), by: hit ? (hit.className || hit.tagName) : null, x: r.left + r.width / 2, y: r.top + r.height / 2 }); })()");
    let chip: serde_json::Value = serde_json::from_str(chip.as_str().unwrap()).unwrap();
    assert!(
        chip["inHead"] == true
            && chip["closed"] == true
            && chip["w"].as_i64().unwrap_or(0) > 20
            && chip["hit"] == true,
        "the send's Open all is in its folded head, drawn and reachable: {chip}"
    );
    tab.click_point(headless_chrome::browser::tab::point::Point {
        x: chip["x"].as_f64().unwrap(),
        y: chip["y"].as_f64().unwrap(),
    })
    .unwrap();
    let files = [format!("reference:{first}"), format!("reference:{second}")];
    until(
        &tab,
        &format!("(function(){{ var p = JSON.parse(({PANE_TABS})); return JSON.stringify(p.tabs.slice(-2)) === {:?} && p.on === {:?} && p.text.indexOf('the first delivered file') >= 0; }})()", serde_json::to_string(&files).unwrap(), files[0]),
        "Open all on the delivered files to open both, the first selected and shown",
        Duration::from_secs(15),
        PANE_TABS,
    );
    assert_eq!(
        harness::eval(&tab, "document.querySelector('.renderer-open-all').closest('.renderer').classList.contains('closed')"),
        true,
        "a click on Open all does not unfold the card it rides"
    );

    // A #b… link to the third image lands on its thumbnail.
    harness::eval(&tab, &format!("location.hash = '#{}'; 'ok'", ids[2]));
    until(
        &tab,
        &format!("(function(){{ var t = document.querySelector('.image-thumb[data-record-id=\"{}\"]'); return !!t && t.classList.contains('source-flash'); }})()", ids[2]),
        "the link to land on the third image's thumbnail",
        Duration::from_secs(10),
        "[].slice.call(document.querySelectorAll('.source-flash')).map(function (e) { return e.className + ' ' + (e.dataset.recordId || ''); }).join(' | ')",
    );

    // On a phone: finger-sized thumbnails, and one tap opens the pane's sheet.
    harness::phone(&tab, 390, 844);
    m.open(&tab, &format!("?ui=app&session={SHOTS}"));
    until(
        &tab,
        "innerWidth === 390 && !!document.querySelector('.image-run .image-thumb img')",
        "the group on a phone",
        Duration::from_secs(30),
        "innerWidth",
    );
    let sizes = harness::eval(&tab, "JSON.stringify([].slice.call(document.querySelectorAll('.image-thumb')).map(function (t) { var r = t.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height)]; }))");
    let sizes: Vec<Vec<i64>> = serde_json::from_str(sizes.as_str().unwrap()).unwrap();
    assert!(
        !sizes.is_empty() && sizes.iter().all(|s| s[0] >= 44 && s[1] >= 44),
        "every thumbnail is a finger target: {sizes:?}"
    );
    let at_thumb = harness::eval(&tab, "(function(){ var t = document.querySelector('.image-run .image-thumb'); t.scrollIntoView({ block: 'center' }); var r = t.getBoundingClientRect(); return JSON.stringify([r.left + r.width / 2, r.top + r.height / 2]); })()");
    let at_thumb: Vec<f64> = serde_json::from_str(at_thumb.as_str().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    harness::finger_tap(&tab, at_thumb[0], at_thumb[1]);
    until(
        &tab,
        &format!("(function(){{ var p = JSON.parse(({PANE_TABS})); return p.open && p.on === '{}' && !!p.img; }})()", want[0]),
        "one tap on a phone to open the image in the pane",
        Duration::from_secs(10),
        PANE_TABS,
    );
}

/// #s573: on a touch screen hover reveals nothing (#s41), in the desktop layout too. A sideways iPad
/// is that layout on a touch screen (`hover: none`, `pointer: coarse`, 1210px), and there a tap on a
/// lone image's thumbnail opened it in the pane only on a second tap: WebKit spends a tap that shows
/// hidden content on hover as the hover, and the record's # (`.renderer-spot`) was hidden at rest,
/// its touch override coming before the rule that hid it. Chrome does not spend the tap, so this
/// measures the cause: a tap's `:hover` is forced on the thumbnail and every element above it, then on
/// an agent's turn and its chain, and nothing in the session view that was hidden before shows after.
/// The instrument is checked against the old cascade put back, which it must catch.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_touch_screen_beside_the_list_reveals_nothing_on_a_hover_inside_a_record() {
    const ALONE: &str = "5e5510a1-0000-4000-8000-0000000000s573";
    let _serial = serial();
    let base = base("files-touch-hover");
    let stores = Stores::new(&base);
    let line = |v: serde_json::Value| format!("{v}\n");
    let mut jsonl = user_at("look at the screenshot", &at("00:01"));
    jsonl += &harness::assistant_at(
        "reading it now, and saying so at some length so the turn has a body to point at",
        &at("00:02"),
    );
    jsonl += &read_tool_at("r1", "/tmp/alone.png", &at("00:03"));
    jsonl += &line(
        serde_json::json!({"type": "user", "timestamp": at("00:04"), "message": {"role": "user", "content": [{
        "type": "tool_result", "tool_use_id": "r1",
        "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": harness::TINY_PNG_B64.trim()}}]}]}}),
    );
    jsonl += &harness::assistant_at("all done", &at("00:05"));
    stores.claude_session(ALONE, &jsonl);

    let m = Monitor::spawn(Kind::V1, 3204, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1210.0, 834.0);
    // A touch screen in the desktop layout, as an iPad held sideways reports itself: Chrome's touch
    // emulation alone, at the window's own size (no phone viewport), so the page reads
    // `pointer: coarse` and `hover: none`. Emulating the two media features instead held on neither
    // Chrome (macOS read both false, Linux `hover` only). The hover a tap gives is forced below, not
    // made with the mouse: under touch emulation the mouse hovered on Linux's Chrome and on neither of
    // this Mac's (157), where the instrument's own check then saw nothing.
    touch_screen(&tab, true);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={ALONE}"));
    until(
        &tab,
        "!!document.querySelector('.renderer-image .image-thumb img') && document.querySelectorAll('.turn.assistant').length >= 2",
        "the lone image and the agent's turns",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    let layout = eval(&tab, "JSON.stringify({ hoverNone: matchMedia('(hover:none)').matches, coarse: matchMedia('(pointer:coarse)').matches, phone: document.getElementById('sessionView').classList.contains('pl-phone'), width: innerWidth })");
    let layout: serde_json::Value = serde_json::from_str(layout.as_str().unwrap_or("{}")).unwrap();
    assert!(
        layout["hoverNone"] == true && layout["coarse"] == true && layout["phone"] == false,
        "the page reads a touch screen in the desktop layout: {layout}"
    );
    eval(&tab, "document.querySelector('.renderer-image .image-thumb').scrollIntoView({ block: 'center' }); 'ok'");
    std::thread::sleep(Duration::from_millis(400));
    let centre = |selector: &str| -> headless_chrome::browser::tab::point::Point {
        // A selector that misses must fail the case, not hover over nothing and pass.
        let at = eval(&tab, &format!("JSON.stringify((function(){{ var e = document.querySelector({selector:?}); if (!e) return null; var b = e.getBoundingClientRect(); return b.width && b.height ? [b.left + b.width / 2, b.top + b.height / 2] : null; }})())"));
        let at: Vec<f64> = serde_json::from_str(at.as_str().unwrap_or("null"))
            .unwrap_or_else(|_| panic!("{selector} is drawn, with a box, to hover over: {at}"));
        headless_chrome::browser::tab::point::Point { x: at[0], y: at[1] }
    };
    // What a tap's hover reveals: WebKit gives `:hover` to the tapped element and every element above
    // it, so the case forces that state on the same chain (CSS.forcePseudoState, element by element)
    // and compares the session view before and after; the mouse rests over nothing in the view (the
    // list's head) throughout, so it hovers nothing on any Chrome.
    let away = centre("#sessionList");
    tab.move_mouse_to_point(headless_chrome::browser::tab::point::Point { x: away.x, y: 8.0 })
        .unwrap();
    enable_css_agent(&tab);
    let revealed = |target: &str| hover_reveals(&tab, "#sessionView", target);
    let thumb = ".renderer-image .image-thumb";
    let turn = ".turn.assistant .body";
    for target in [thumb, turn] {
        let shown = revealed(target);
        assert!(
            shown.is_empty(),
            "a hover over {target} shows nothing a tap would be spent on: {shown:?}"
        );
    }
    // The instrument against the old cascade: the record's # hidden at rest, its hover showing it,
    // with no transition, so the reading does not wait on the animation clock of a busy renderer.
    eval(&tab, "(function(){ var s = document.createElement('style'); s.textContent = '#sessionView .renderer>.renderer-spot{opacity:0;transition:none} #sessionView .renderer:hover>.renderer-spot{opacity:1}'; document.head.appendChild(s); return 'ok'; })()");
    let shown = revealed(thumb);
    assert!(
        shown.iter().any(|c| c.contains("renderer-spot")),
        "with the # hidden at rest again, the hover over the thumbnail shows it: {shown:?}"
    );
}

/// #s791: on a touch screen a record's # (a turn's and a call's), tapped and its copied mark gone, is
/// back at its resting look, in light and dark. iOS leaves `:hover` on what was tapped last, and the
/// # kept the pointer's tint and its 1px lift (seen on an iPad held sideways in the iOS Simulator).
/// Chrome leaves no hover after a tap, so the case forces it on the # and every element above it, as
/// the #s573 case does; with the touch emulation off, the same hover still gives a mouse its tint
/// (on macOS: Linux's headless Chrome has no pointer that hovers).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn a_touch_screen_s_tapped_record_link_goes_back_to_its_resting_look() {
    const SESSION: &str = "5e5510a1-0000-4000-8000-0000000000s791";
    let _serial = serial();
    let base = base("files-touch-spot");
    let stores = Stores::new(&base);
    let mut jsonl = user_at("check the build log", &at("00:01"));
    jsonl += &harness::assistant_at(
        "reading it now, and saying so at some length so the turn has a body to point at",
        &at("00:02"),
    );
    jsonl += &read_tool_at("r1", "/tmp/build.log", &at("00:03"));
    jsonl += &tool_result_at("r1", &at("00:04"));
    jsonl += &harness::assistant_at("all done", &at("00:05"));
    stores.claude_session(SESSION, &jsonl);

    let m = Monitor::spawn(Kind::V1, 3791, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1210.0, 834.0);
    touch_screen(&tab, true);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SESSION}"));
    let turn = "#sessionView .turn>.spot-link[data-spot-link]";
    let call = "#sessionView .renderer>.renderer-spot[data-spot-link]";
    until(
        &tab,
        &format!("!!document.querySelector({turn:?}) && !!document.querySelector({call:?})"),
        "a turn's # and a call's #",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    let layout = eval(&tab, "JSON.stringify({ hoverNone: matchMedia('(hover:none)').matches, coarse: matchMedia('(pointer:coarse)').matches, phone: document.getElementById('sessionView').classList.contains('pl-phone'), width: innerWidth })");
    let layout: serde_json::Value = serde_json::from_str(layout.as_str().unwrap_or("{}")).unwrap();
    assert!(
        layout["hoverNone"] == true && layout["coarse"] == true && layout["phone"] == false,
        "the page reads a touch screen in the desktop layout, where the # is drawn: {layout}"
    );
    // The mouse rests over nothing in the view (the list's head), so it hovers nothing on any Chrome;
    // and no transition, so a reading never waits on the animation clock of a busy renderer.
    tab.move_mouse_to_point(headless_chrome::browser::tab::point::Point { x: 40.0, y: 8.0 })
        .unwrap();
    eval(&tab, "(function(){ var s = document.createElement('style'); s.textContent = '#sessionView .spot-link{transition:none!important}'; document.head.appendChild(s); return 'ok'; })()");
    harness::stub_clipboard(&tab);
    enable_css_agent(&tab);
    let look = |target: &str| -> serde_json::Value {
        let v = eval(&tab, &format!("(function(){{ var e = document.querySelector({target:?}); if (!e) return null; var s = getComputedStyle(e); return JSON.stringify({{ border: s.borderTopColor, background: s.backgroundColor, color: s.color, transform: s.transform, copied: e.classList.contains('copied') }}); }})()"));
        serde_json::from_str(v.as_str().unwrap_or("null")).unwrap()
    };
    for theme in ["light", "dark"] {
        eval(
            &tab,
            &format!(
                "(() => {{ const r = document.documentElement; if ('{theme}' === 'dark') r.dataset.theme = 'dark'; else delete r.dataset.theme; return 'ok'; }})()"
            ),
        );
        until(
            &tab,
            &format!("document.getElementById('sessionView').dataset.theme === '{theme}'"),
            &format!("the view in the {theme} theme"),
            Duration::from_secs(5),
            "document.getElementById('sessionView').dataset.theme",
        );
        for target in [turn, call] {
            eval(&tab, &format!("document.querySelector({target:?}).scrollIntoView({{ block: 'center' }}); 'ok'"));
            std::thread::sleep(Duration::from_millis(400));
            let rest = look(target);
            // A tap: the click copies, and iOS leaves the hover on the # and its chain. The chain is
            // read before the click and the hover forced once the mark shows: the mark lasts 1.4 s,
            // and forcing the chain's hover can take about that long. The # is marked, so the
            // reading after can tell it is the same element, the one the hover was forced on.
            let ids = hover_chain(&tab, target);
            eval(
                &tab,
                &format!(
                    "window.__copied = null; var e = document.querySelector({target:?}); e.__s791 = '{theme}'; e.click(); 'ok'"
                ),
            );
            // The link it copied, rather than its 1.4 s mark, which a slow first reading can miss.
            until(
                &tab,
                &format!("String(window.__copied).endsWith('#' + document.querySelector({target:?}).dataset.spotLink)"),
                &format!("{theme}: the {target} copies its record's link"),
                Duration::from_secs(5),
                "String(window.__copied)",
            );
            force_hover(&tab, &ids, true);
            until(
                &tab,
                &format!("!document.querySelector({target:?}).classList.contains('copied')"),
                &format!("{theme}: the copied mark on {target} to go"),
                Duration::from_secs(5),
                "document.querySelector('.spot-link.copied') ? 'still copied' : 'gone'",
            );
            let after = look(target);
            // The instrument: the reading was of the # the hover was forced on, and the hover held
            // (an equality alone reads a lost hover as a fix).
            let held = eval(
                &tab,
                &format!("(function(){{ var e = document.querySelector({target:?}); return e.__s791 === '{theme}' && e.matches(':hover'); }})()"),
            );
            // The copied mark keeps its own colour under that hover, put on by hand so the reading
            // does not race its 1.4 s. (Its text colour: a call's # takes its background from
            // `.renderer>.renderer-spot`, a later rule, so its mark has never changed that.)
            let copied = eval(
                &tab,
                &format!("(function(){{ var e = document.querySelector({target:?}); e.classList.add('copied'); var v = getComputedStyle(e).color; e.classList.remove('copied'); return v; }})()"),
            );
            force_hover(&tab, &ids, false);
            eval(&tab, "document.querySelectorAll('[data-hk-hover]').forEach(function (e) { e.removeAttribute('data-hk-hover'); }); 1");
            assert_eq!(
                held,
                serde_json::Value::Bool(true),
                "{theme}: {target} is the element its tap's hover was forced on, and matches :hover"
            );
            assert_eq!(
                after, rest,
                "{theme}: under the hover a tap leaves, {target} is back at its resting look"
            );
            assert_ne!(
                copied, rest["color"],
                "{theme}: under that hover, the copied mark on {target} keeps its own colour"
            );
        }
    }
    // A mouse on a desktop still gets the tint and the lift. Headless Chrome on a Linux runner has
    // no pointer that hovers, with touch emulation off too, and emulating the `hover` media feature
    // does not give it one (the page still read `hover: none`, CI on 73f6a7ec; the #s573 case found
    // the same of both features), so this half is measured where Chrome has one: macOS.
    if cfg!(target_os = "linux") {
        eprintln!("#s791: Linux's headless Chrome has no pointer that hovers; the mouse's half runs on macOS");
        return;
    }
    touch_screen(&tab, false);
    until(
        &tab,
        "matchMedia('(hover:hover)').matches && !matchMedia('(hover:none)').matches",
        "the page to read a pointer that hovers",
        Duration::from_secs(5),
        "JSON.stringify({ hoverNone: matchMedia('(hover:none)').matches, hover: matchMedia('(hover:hover)').matches })",
    );
    std::thread::sleep(Duration::from_millis(400));
    for target in [turn, call] {
        eval(
            &tab,
            &format!(
                "document.querySelector({target:?}).scrollIntoView({{ block: 'center' }}); 'ok'"
            ),
        );
        std::thread::sleep(Duration::from_millis(400));
        let rest = look(target);
        let ids = hover_chain(&tab, target);
        force_hover(&tab, &ids, true);
        let hovered = look(target);
        force_hover(&tab, &ids, false);
        // Its colour and lift, and a turn's # its border and background too (a call's # keeps
        // those: the same later rule).
        let tinted = hovered["color"] != rest["color"]
            && hovered["transform"] != rest["transform"]
            && (target == call
                || (hovered["border"] != rest["border"]
                    && hovered["background"] != rest["background"]));
        assert!(
            tinted,
            "a mouse over {target} tints and lifts it: {hovered} at rest {rest}"
        );
    }
}

/// #s639: the preview's Download, a primary button, reads at 4.5:1 at least on its fill, in either
/// theme, at rest and with the pointer over it. The dark theme's primary is a light blue (#74a0ff),
/// and its white label read at 2.6:1 there (the other primary buttons are
/// `a_primary_button_s_label_reads_in_either_theme` in browser_follow.rs).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_preview_s_download_reads_in_either_theme() {
    let _serial = serial();
    let (base, stores, repo) = fixture("download-themes");
    let m = Monitor::spawn(Kind::V1, 3172, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    harness::resize(&tab, 1280.0, 900.0);
    open_shell(&m, &tab, true);
    click_path(&tab, &repo, "blob.bin");
    let download = "#previewBody [data-preview-download]";
    until(
        &tab,
        &format!("!!document.querySelector({download:?}) && document.querySelector({download:?}).getClientRects().length > 0"),
        "the pane's download for blob.bin",
        Duration::from_secs(20),
        PANE,
    );
    for theme in ["light", "dark"] {
        eval(
            &tab,
            &format!(
                "(() => {{ const r = document.documentElement; if ('{theme}' === 'dark') r.dataset.theme = 'dark'; else delete r.dataset.theme; return 'ok'; }})()"
            ),
        );
        until(
            &tab,
            &format!("document.getElementById('sessionView').dataset.theme === '{theme}'"),
            &format!("the view in the {theme} theme"),
            Duration::from_secs(5),
            "document.getElementById('sessionView').dataset.theme",
        );
        for hover in [false, true] {
            let r = harness::label_contrast(&tab, download, hover);
            eprintln!("#s639 the preview's Download {theme} hover={hover}: {r}");
            assert_eq!(
                r["alpha"].as_f64(),
                Some(1.0),
                "{theme}: the Download's fill is opaque, so its label is read against it alone: {r}"
            );
            assert_eq!(
                r["inkAlpha"].as_f64(),
                Some(1.0),
                "{theme}: the Download's label is opaque: {r}"
            );
            assert_eq!(
                r["hovered"], r["hover"],
                "{theme}: the pointer is where the read says: {r}"
            );
            assert!(
                r["contrast"].as_f64().unwrap_or(0.0) >= 4.5,
                "{theme}: the Download's label reads at 4.5:1 at least on its fill: {r}"
            );
        }
    }
}

/// A session that read one Markdown document of some length, opened in the app shell at a window
/// where the right pane is a column beside the session.
fn open_on_a_document(
    name: &str,
    port: u16,
) -> (
    Monitor,
    harness::Chrome,
    std::sync::Arc<headless_chrome::Tab>,
) {
    let base = base(name);
    let stores = Stores::new(&base);
    let repo = base.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let mut doc = String::from("# A proposal\n\n");
    for i in 1..=12 {
        doc += &format!("## Section {i}\n\nA paragraph long enough to wrap across the pane at its open width, and again at every narrower width the pane passes on its way out.\n\n- a point\n- another point, with `code` in it\n\n");
    }
    std::fs::write(repo.join("proposal.md"), doc).unwrap();
    let path = repo.join("proposal.md").display().to_string();
    let mut jsonl = user_at("read the proposal", &at("00:01"));
    jsonl += &read_tool_at("t0", &path, &at("00:02"));
    jsonl += &tool_result_at("t0", &at("00:02"));
    let jsonl = jsonl.replace("\"cwd\":\"/r\"", &format!("\"cwd\":\"{}\"", repo.display()));
    stores.claude_session(SID, &jsonl);
    let m = Monitor::spawn(Kind::V1, port, &base, Some(&stores), true);
    let (browser, tab) = chrome_tab();
    harness::resize(&tab, 1440.0, 900.0);
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    until(
        &tab,
        "document.querySelectorAll('[data-reference-path]').length >= 1",
        "the document's stamped path",
        Duration::from_secs(30),
        "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 300) : 'no transcript'",
    );
    eval(&tab, STUB_REVEAL);
    eval(
        &tab,
        &format!(
            "document.querySelector({:?}).click(); 'ok'",
            format!("[data-reference-path={path:?}]")
        ),
    );
    until(
        &tab,
        &format!(
            "!!document.querySelector('#previewBody .mdrev-host article.doc') && {PANE_STILL}"
        ),
        "the document open in the pane, and nothing gliding",
        Duration::from_secs(30),
        PANE,
    );
    (m, browser, tab)
}

/// The pane is open and nothing in the view glides.
const PANE_STILL: &str = "!document.getElementById('sessionView').classList.contains('preview-off') && document.getElementById('sessionView').getAnimations({ subtree: true }).length === 0";

/// Presses the pane's toggle, pauses the transitions that started where they start, lets two frames
/// pass (a frame's size observers run before its paint, and mdrev lays its toolbar out from one), then
/// steps them through five points, each paused, so a headless tab's lazy frames cannot skip one, and
/// reads at each the pane's own width, its body's and the height of mdrev's toolbar in it; then lets
/// them finish. A tab that gives no frame answers after [`harness::TWO_FRAME_PATIENCE`]'s five
/// seconds, its observers unrun (and the toolbar then reads as it was laid out while shut).
const PANE_GLIDE_STEPS: &str = "(function(){ var v = document.getElementById('sessionView'), p = document.getElementById('preview'), body = document.getElementById('previewBody'); var read = function(at){ var bar = body.querySelector('.mdrev-host header'); return { at: at, pane: Math.round(p.getBoundingClientRect().width), body: Math.round(body.getBoundingClientRect().width), bar: bar ? Math.round(bar.getBoundingClientRect().height) : null }; }; var glides = []; var hold = function(){ v.getAnimations({ subtree: true }).forEach(function(g){ if (g instanceof CSSTransition && glides.indexOf(g) < 0) { g.pause(); g.currentTime = 0; glides.push(g); } }); }; document.getElementById('previewBtn').click(); hold(); return new Promise(function(done){ var over = false; var go = function(){ if (over) return; over = true; hold(); var steps = [0.1, 0.3, 0.5, 0.7, 0.9].map(function(f){ glides.forEach(function(g){ g.currentTime = g.effect.getComputedTiming().duration * f; }); return read(f); }); glides.forEach(function(g){ g.finish(); }); done(JSON.stringify({ glides: glides.map(function(g){ return g.transitionProperty; }), steps: steps })); }; requestAnimationFrame(function(){ requestAnimationFrame(go); }); setTimeout(go, 5000); }); })()";

/// The pane's body width, mdrev's toolbar height in it, and whether the glide's hold is still on.
const PANE_AT_REST: &str = "(function(){ var body = document.getElementById('previewBody'), bar = body.querySelector('.mdrev-host header'); return { body: Math.round(body.getBoundingClientRect().width), bar: bar ? Math.round(bar.getBoundingClientRect().height) : null, held: document.getElementById('sessionView').classList.contains('pl-sliding') }; })()";

/// #s887, Hong on the Mac app (2026-12-06): "when I use either to collapse the pane, it first narrows
/// the pane to a very small one, and then closed it". The toggle glides the pane's column (#s431's
/// design: a reader's own toggle glides whole), and the pane's content was laid out at every width the
/// glide passed: measured, its body went 541, 508, 439, 348, 134, 37, 3 and 0px wide in 240ms while
/// mdrev's toolbar wrapped from 46px to 100px tall. Now the column still glides, both ways, and the
/// pane's head and body keep the open width through it, clipped by the column: the pane slides out and
/// in, and nothing in it is laid out narrower. The hold lets go once the glide ends.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_pane_slides_out_and_in_and_never_lays_its_document_out_narrower() {
    let _serial = serial();
    let (m, _browser, tab) = open_on_a_document("pane-glide-holds", 3887);
    let open = harness::probe(&tab, PANE_AT_REST);
    let steps = || {
        serde_json::from_str::<serde_json::Value>(
            eval(&tab, PANE_GLIDE_STEPS).as_str().unwrap_or("null"),
        )
        .unwrap_or(serde_json::Value::Null)
    };
    let closing = steps();
    until(
        &tab,
        "document.getElementById('sessionView').classList.contains('preview-off') && !document.getElementById('sessionView').classList.contains('pl-sliding')",
        "the pane shut and the hold let go",
        Duration::from_secs(5),
        "document.getElementById('sessionView').className",
    );
    let opening = steps();
    until(
        &tab,
        &format!("!!document.querySelector('#previewBody .mdrev-host article.doc') && {PANE_STILL} && !document.getElementById('sessionView').classList.contains('pl-sliding')"),
        "the pane open again, still, and the hold let go",
        Duration::from_secs(10),
        "document.getElementById('sessionView').className",
    );
    let reopened = harness::probe(&tab, PANE_AT_REST);
    drop(m);
    let width = open["body"].as_i64().unwrap_or(0);
    let bar = open["bar"].as_i64();
    assert!(width > 400, "the pane opens as a column: {open}");
    assert!(bar.is_some(), "mdrev draws its toolbar in the pane: {open}");
    assert_eq!(
        open["held"], false,
        "nothing holds the pane at rest: {open}"
    );
    assert_eq!(
        reopened, open,
        "the pane opens again as it was, the hold let go: {reopened}"
    );
    for (way, seen) in [("closing", &closing), ("opening", &opening)] {
        assert!(
            seen["glides"]
                .as_array()
                .is_some_and(|g| g.iter().any(|p| p == "grid-template-columns")),
            "{way}, the column still glides: {seen}"
        );
        let steps = seen["steps"].as_array().cloned().unwrap_or_default();
        assert_eq!(steps.len(), 5, "{way}: five steps read: {seen}");
        let mid = steps[2]["pane"].as_i64().unwrap_or(0);
        assert!(
            mid > 0 && mid < width,
            "{way}, the pane is between shut and open halfway through: {seen}"
        );
        for step in &steps {
            assert_eq!(
                step["body"].as_i64(),
                Some(width),
                "{way}, the pane's body keeps the open width at every point of the glide: {seen}"
            );
            if step["bar"].is_i64() {
                assert_eq!(
                    step["bar"].as_i64(),
                    bar,
                    "{way}, mdrev's toolbar never wraps on the way: {seen}"
                );
            }
        }
    }
}

/// #s888, Hong on the Mac app (2026-12-06), of the × at the end of the pane's head: "this is
/// redundant, there is a pane open/close toggle on the top left corner of my screen capture does the
/// same." Where the pane is a column beside the session, the session's top bar keeps the toggle in
/// reach and the head draws no ×; where the pane covers the session (a narrower window here) the
/// toggle is under it, and the × is drawn and closes the pane. A phone upright keeps its × (the phone
/// cases tap it); held sideways it follows the same rule (#s891,
/// `a_phone_held_sideways_opens_the_pane_as_a_second_column`). Both presses are the mouse's, at the
/// control's centre.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_pane_s_close_is_drawn_only_where_its_toggle_is_out_of_reach() {
    let _serial = serial();
    let (m, _browser, tab) = open_on_a_document("pane-close-where", 3888);
    let controls = "(function(){ var v = document.getElementById('sessionView'); var reach = function(id){ var e = document.getElementById(id), r = e.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return 'not drawn'; var hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return e.contains(hit) ? 'in reach' : 'under ' + (hit ? (hit.id ? '#' + hit.id : hit.tagName.toLowerCase() + '.' + String(hit.className).split(' ')[0]) : 'nothing'); }; return { column: v.classList.contains('pl-pane-column'), over: v.classList.contains('pl-pane-over'), close: reach('closePreview'), toggle: reach('previewBtn') }; })()";
    let shut = "document.getElementById('sessionView').classList.contains('preview-off')";
    let beside = harness::probe(&tab, controls);
    tab.find_element("#previewBtn").unwrap().click().unwrap();
    until(
        &tab,
        shut,
        "the toggle to shut the pane",
        Duration::from_secs(5),
        PANE,
    );
    tab.find_element("#previewBtn").unwrap().click().unwrap();
    until(
        &tab,
        &format!(
            "!!document.querySelector('#previewBody .mdrev-host article.doc') && {PANE_STILL}"
        ),
        "the toggle to open the pane again",
        Duration::from_secs(10),
        PANE,
    );
    harness::resize(&tab, 900.0, 900.0);
    until(
        &tab,
        &format!("document.getElementById('sessionView').classList.contains('pl-pane-over') && {PANE_STILL}"),
        "the pane to cover the session at a narrower window",
        Duration::from_secs(10),
        "document.getElementById('sessionView').className",
    );
    let over = harness::probe(&tab, controls);
    tab.find_element("#closePreview").unwrap().click().unwrap();
    until(
        &tab,
        shut,
        "the × to shut the pane",
        Duration::from_secs(5),
        PANE,
    );
    drop(m);
    assert_eq!(
        beside,
        serde_json::json!({ "column": true, "over": false, "close": "not drawn", "toggle": "in reach" }),
        "beside the session, the toggle closes the pane and the head draws no ×"
    );
    assert_eq!(
        over["over"], true,
        "a narrower window's pane covers the session: {over}"
    );
    assert_eq!(
        over["close"], "in reach",
        "over the session, the × is drawn and in reach: {over}"
    );
}

/// What a person attached in the Qoder desktop app opens from the prompt wherever it lives, as in a
/// Claude Code and a Codex session: a file dropped from outside the project and a pasted picture,
/// which the app writes into the prompt's text alone, and one named after an `@`. Here an allowlist
/// holds the project alone, so nothing else outside it opens: not a file a compaction read back, and
/// not a path in the person's words. A file shows as it is on the disk; one that went since shows the
/// text its record kept, and says it is gone where there is none. A picture kept only as a web
/// address is a card that says so: no press opens it, and nothing on the page holds the address.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn what_a_person_attached_in_the_qoder_app_opens_wherever_it_lives() {
    const SID: &str = "5e5510a1-0000-4000-8000-000000003947";
    let _serial = serial();
    let base = base("files-qoder-given");
    let stores = Stores::new(&base);
    let (repo, elsewhere) = (base.join("repo"), base.join("elsewhere"));
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = elsewhere.join(name);
        std::fs::write(&path, bytes).unwrap();
        path.display().to_string()
    };
    let talk = file("talk.md", b"changed since it was sent\n");
    let list = file("list.md", b"two telescopes on the ridge\n");
    let picture = file("shot.png", &harness::base64_bytes(harness::WIDE_PNG_B64));
    let reread = file("reread.md", b"read back by the client\n");
    let said = file("said.md", b"named in passing\n");
    let gone = elsewhere.join("gone.md").display().to_string();
    let draft = elsewhere.join("draft.md").display().to_string();

    let record = |v: serde_json::Value| format!("{v}\n");
    let sent = |content: serde_json::Value, ts: &str| {
        record(
            serde_json::json!({"type": "user", "timestamp": ts, "cwd": repo, "sessionId": SID,
            "isSidechain": false, "entrypoint": "cli", "version": "1.1.107-hotfix.6",
            "origin": {"kind": "human"}, "businessIdentity": {"product": "app", "type": "agent"},
            "message": {"role": "user", "content": content}}),
        )
    };
    let text = |t: String| serde_json::json!([{"type": "text", "text": t}]);
    let mut jsonl = sent(
        text(format!(
            "@{talk} @{draft} read them, and {said} is in passing\n\n附件引用：\n- 文件：{talk}\n- 文件：{draft}"
        )),
        &at("00:01"),
    );
    for (path, name) in [(&talk, "talk.md"), (&draft, "draft.md")] {
        jsonl += &record(
            serde_json::json!({"type": "attachment", "timestamp": at("00:01"), "attachment": {
            "type": "file", "filename": path, "displayPath": name, "mtime": 1,
            "content": format!("{name} as it was sent\n")}}),
        );
    }
    jsonl += &harness::assistant_at("Read.", &at("00:02"));
    jsonl += &sent(
        text(format!(
            "and these\n\n附件引用：\n- 文件：{list}\n- 文件：{gone}"
        )),
        &at("00:03"),
    );
    jsonl += &harness::assistant_at("Read them.", &at("00:04"));
    jsonl += &sent(
        serde_json::json!([
            {"type": "image", "source": {"type": "url", "url": "https://pictures.example.com/p.png?sign=made-up"}},
            {"type": "text", "text": format!("附件引用：\n- 文件：{picture}")}
        ]),
        &at("00:05"),
    );
    jsonl += &harness::assistant_at("Seen.", &at("00:06"));
    jsonl += &sent(
        serde_json::json!([
            {"type": "image", "source": {"type": "url", "url": "https://pictures.example.com/q.png?sign=made-up"}},
            {"type": "text", "text": "and one with no copy here, sent from the phone on the way down from the ridge, with nothing in the message that says what it shows"}
        ]),
        &at("00:06"),
    );
    jsonl += &harness::assistant_at("I see it.", &at("00:06"));
    jsonl += &harness::compaction_at(&at("00:07"));
    jsonl += &record(
        serde_json::json!({"type": "attachment", "timestamp": at("00:07"), "attachment": {
        "type": "post_compact_restored_files", "files": [{"filePath": reread, "displayPath": "reread.md",
            "truncated": true, "readResult": {"type": "text", "file": {"filePath": reread, "content": "x",
                "numLines": 1, "startLine": 1, "totalLines": 9}}}]}}),
    );
    jsonl += &harness::assistant_at("On it.", &at("00:08"));
    stores.qoder_session(SID, &jsonl);

    let state = base.join("state-3947");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("render-policy.json"),
        serde_json::json!({"mode": "allowlist", "dirs": [repo]}).to_string(),
    )
    .unwrap();
    let m = Monitor::spawn(Kind::V1, 3947, &base, Some(&stores), true);
    let (_browser, tab) = chrome_tab();
    m.pair(&tab);
    m.open(&tab, &format!("?ui=app&session={SID}"));
    let card = |path: &str| {
        let selector = format!("[data-attachment][data-path={path:?}]");
        format!("document.querySelector({selector:?})")
    };
    // Everything on the page that names a file, card or not, and whether each may read it.
    let named = |path: &str| {
        format!("[].slice.call(document.querySelectorAll(\x27.transcript [data-path], .transcript [data-reference-path]\x27)).filter(function (e) {{ return (e.dataset.referencePath || e.dataset.path) === {path:?}; }}).map(function (e) {{ return !!(e.dataset.referenceFsig || e.dataset.fsig); }})")
    };
    let page = "document.querySelector('.transcript') ? document.querySelector('.transcript').innerText.slice(0, 900) : 'no transcript'";
    until(
        &tab,
        &format!("!!{} && {}.length > 0", card(&picture), named(&reread)),
        "the cards of the three prompts and the compaction's",
        Duration::from_secs(30),
        page,
    );
    let words = eval(&tab, page);
    let words = words.as_str().unwrap_or("");
    assert!(
        !words.contains("附件引用"),
        "the app's list is cards, not words: {words}"
    );
    let all = eval(&tab, "document.documentElement.outerHTML");
    assert!(
        !all.as_str().unwrap_or("").contains("pictures.example.com"),
        "the picture's web address is nowhere on the page"
    );

    // #s1403: each card shows its file's name whole, wherever there is room for one card. In half of a
    // narrow prompt "talk.md" was cut beside the open pane, and a lone card stood by an empty half.
    let cards = "JSON.stringify([].map.call(document.querySelectorAll('#sessionView .prompt-attachments'), function (g) { \
        var all = [].slice.call(g.querySelectorAll('.prompt-attachment')), tops = {}; \
        all.forEach(function (c) { tops[Math.round(c.getBoundingClientRect().top)] = 1; }); \
        return { names: all.map(function (c) { var n = c.querySelector('.prompt-file-title>strong'); return n.textContent + (n.scrollWidth > n.clientWidth + 1 ? ' (cut)' : ''); }), \
          rows: Object.keys(tops).length, cards: [].map.call(g.children, function (e) { return Math.round(e.getBoundingClientRect().width); }), \
          prompt: Math.round(g.getBoundingClientRect().width) }; }))";
    // What `js` says once it says the same twice, a quarter of a second apart.
    let at_rest = |js: &str| -> String {
        let mut last = String::new();
        for _ in 0..40 {
            let now = eval(&tab, js).as_str().unwrap_or("[]").to_string();
            if now == last {
                break;
            }
            last = now;
            std::thread::sleep(Duration::from_millis(250));
        }
        last
    };
    // Every prompt's cards at rest, each name whole.
    let whole = |place: &str| -> Vec<serde_json::Value> {
        let said = at_rest(cards);
        eprintln!("{place}: {said}");
        let all: Vec<serde_json::Value> = serde_json::from_str(&said).unwrap();
        let names: Vec<&serde_json::Value> = all.iter().map(|g| &g["names"]).collect();
        assert_eq!(
            serde_json::json!(names),
            serde_json::json!([
                ["talk.md", "draft.md"],
                ["list.md", "gone.md"],
                ["shot.png"],
                ["remote-image"]
            ]),
            "every name whole, {place}: {said}"
        );
        all
    };
    let wide = whole("the pane shut");
    assert_eq!(
        wide[0]["rows"], 1,
        "two cards stand side by side in a wide prompt: {wide:?}"
    );
    assert!(
        wide[3]["prompt"].as_u64() > Some(400) && wide[3]["cards"][0].as_u64() <= Some(316),
        "a lone card in a wide prompt stays a card's width: {wide:?}"
    );

    // Each opens in the pane.
    for (path, shown) in [
        (&talk, "changed since it was sent"),
        (&draft, "draft.md as it was sent"),
        (&list, "two telescopes on the ridge"),
        (&gone, "This file is gone"),
    ] {
        eval(&tab, &format!("{}.click(); 'ok'", card(path)));
        until(
            &tab,
            &format!("(document.getElementById('previewBody') || {{innerText: ''}}).innerText.includes({shown:?})"),
            shown,
            Duration::from_secs(20),
            PANE,
        );
    }
    eval(&tab, &format!("{}.click(); 'ok'", card(&picture)));
    until(
        &tab,
        "(function(){ var i = document.querySelector('#previewBody .artifact-stage img'); return !!i && i.naturalWidth > 0; })()",
        "the pasted picture from the copy on this computer",
        Duration::from_secs(20),
        PANE,
    );

    // The picture with no copy here: a card that says so, with no picture in it, and a press leaves
    // the pane on what it showed.
    let remote = "document.querySelector('.prompt-attachment[data-name=\"remote-image\"]')";
    let shown = "document.getElementById('previewBody').innerHTML.length + ' ' + document.querySelectorAll('#previewTabs .preview-tab[data-preview-tab]').length";
    let before = eval(&tab, shown);
    let closed_card = eval(
        &tab,
        &format!("(function(){{ var c = {remote}; c.click(); return JSON.stringify([c.innerText.includes('attachment record only'), !!c.querySelector('img'), c.dataset.path, c.dataset.fsig]); }})()"),
    );
    assert_eq!(closed_card.as_str(), Some("[true,false,\"\",\"\"]"));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(eval(&tab, shown), before, "a press opens nothing");

    // What nobody gave carries no stamp to read it by.
    let closed = eval(&tab, &format!("JSON.stringify({})", named(&reread)));
    let closed: Vec<bool> = serde_json::from_str(closed.as_str().unwrap_or("[]")).unwrap();
    assert!(
        !closed.is_empty() && !closed.contains(&true),
        "a file a compaction read back is named and stays closed: {closed:?}"
    );
    let passing = eval(&tab, &format!("!!{}", card(&said)));
    assert_eq!(
        passing, false,
        "a path in the person's words is no attachment"
    );

    // #s1403, on: beside the open pane, on a desktop and on a phone held sideways.
    whole("the pane open");
    harness::phone(&tab, 874, 402);
    until(
        &tab,
        "(function () { var v = document.getElementById('sessionView'), t = document.querySelector('#sessionView .transcript').getBoundingClientRect(); return v.classList.contains('pl-phone') && !v.classList.contains('preview-off') && t.width > 0 && t.width < 500; })()",
        "the phone held sideways, the pane open beside the session",
        Duration::from_secs(20),
        "document.getElementById('sessionView').className + ' ' + document.querySelector('#sessionView .transcript').getBoundingClientRect().width",
    );
    let side = whole("a phone held sideways, the pane open");
    assert!(
        side.iter()
            .filter(|g| g["rows"].as_u64() == g["cards"].as_array().map(|c| c.len() as u64))
            .all(|g| g["cards"]
                .as_array()
                .is_some_and(|c| c.iter().all(|w| *w == g["prompt"]))),
        "on a phone a card with a row to itself fills it: {side:?}"
    );

    // And the words of the gone file's three buttons stay inside them on a phone held upright, where
    // one row is too narrow for the three: they were drawn over the buttons' lower edge.
    eval(&tab, &format!("{}.click(); 'ok'", card(&gone)));
    until(
        &tab,
        "document.getElementById('previewBody').innerText.includes('This file is gone')",
        "the gone file's page again",
        Duration::from_secs(20),
        PANE,
    );
    harness::phone(&tab, 402, 874);
    until(
        &tab,
        "(function () { var b = document.getElementById('previewBody').getBoundingClientRect(); return innerWidth === 402 && b.width > 0 && b.width <= 402; })()",
        "the pane on a phone held upright",
        Duration::from_secs(20),
        "innerWidth + ' ' + document.getElementById('previewBody').getBoundingClientRect().width",
    );
    let buttons = at_rest(
        "JSON.stringify([].map.call(document.querySelectorAll('.preview-error-actions button'), function (b) { \
           var r = document.createRange(); r.selectNodeContents(b); \
           var w = r.getBoundingClientRect(), o = b.getBoundingClientRect(), pane = document.getElementById('previewBody').getBoundingClientRect(); \
           return b.textContent + (w.top >= o.top && w.bottom <= o.bottom && w.left >= o.left && w.right <= o.right ? '' : ' (spilled)') + (o.right <= pane.right ? '' : ' (past the pane)'); }))",
    );
    assert_eq!(
        buttons, r#"["Reveal in file manager","Copy original path","Close tab"]"#,
        "each button holds its words, inside the pane"
    );
}
