//! The sandbox cases (#197 stage B, design/viewport-history.md §5): an exported viewport history —
//! kinds, heights, indices, turns and timings from a real session, no content — rebuilt as a
//! synthetic transcript with the same shape and replayed with the recorded actions on the surface
//! it was recorded on, the engine's states diffed by turn. A report is a reproduction, and a short
//! one. The fixtures under `tests/fixtures/history/` are the #194 probes' own exports.
//!
//! Every case is `#[ignore]`d (a local Chrome, `cargo build --release -p claude-monitor`).

mod harness;

use claude_replay_html::start_server;
use claude_replay_present::Args;
use harness::history::{
    calibration_session, fit, glides, growth, steps, surface_of, synthetic, Calib, Diff, Export,
    Step,
};
use harness::{base, serial, Kind, Monitor, Stores, Surface};
use std::path::PathBuf;
use std::time::Duration;

const SID: &str = "dddddddd-0000-4000-8000-000000000001";

struct Fixture {
    base: PathBuf,
    path: PathBuf,
}

fn fixture(name: &str, jsonl: &str) -> Fixture {
    let base = base(name);
    let stores = Stores::new(&base);
    let path = stores.claude_session(SID, jsonl);
    Fixture { base, path }
}

struct Opened {
    tab: std::sync::Arc<headless_chrome::Tab>,
    _browser: harness::Chrome,
    _server: Option<claude_replay_html::LiveServer>,
    _monitor: Option<Monitor>,
}

fn open(surface: Surface, fx: &Fixture, port: u16) -> Opened {
    open_on(surface, fx, port, None)
}

/// `open`, on a phone of `phone` (width, height) when given — emulated before the first load, as
/// the page stores layout defaults then (`harness::phone`).
fn open_on(surface: Surface, fx: &Fixture, port: u16, phone: Option<(u32, u32)>) -> Opened {
    let (browser, tab) = harness::chrome_tab();
    if let Some((w, h)) = phone {
        harness::phone(&tab, w, h);
    }
    match surface {
        Surface::Classic => {
            std::env::set_var("CLAUDE_REPLAY_CACHE", &fx.base);
            for (key, value) in (Stores {
                root: fx.base.join("stores"),
            })
            .envs()
            {
                std::env::set_var(key, value);
            }
            // #s754: the in-process server reads a notice's key as `agent-replay` does, from the
            // case's stores (`AGENT_ACCOUNTS_STATE`, the format's test key).
            claude_replay_core::claude_notice::install_key_source(
                claude_replay_core::claude_notice::key_from_state_dir,
            );
            let args = Args {
                no_cache: true,
                ..Default::default()
            };
            let server =
                start_server(&args, std::slice::from_ref(&fx.path)).expect("server starts");
            let url = server.url_for_root(0).expect("hosted");
            tab.navigate_to(&url).unwrap();
            tab.wait_until_navigated().unwrap();
            harness::until(
                &tab,
                "!!window.__viewportHistory && document.querySelectorAll('#stream .blk').length >= 1",
                "the classic page to render the synthetic session",
                Duration::from_secs(60),
                "document.querySelectorAll('#stream .blk').length",
            );
            Opened {
                tab,
                _browser: browser,
                _server: Some(server),
                _monitor: None,
            }
        }
        Surface::AppShell => {
            let stores = Stores {
                root: fx.base.join("stores"),
            };
            let monitor = Monitor::spawn(Kind::V1, port, &fx.base, Some(&stores), true);
            monitor.pair(&tab);
            monitor.open(&tab, &format!("?ui=app&session={SID}"));
            harness::until(
                &tab,
                "!!window.__viewportHistory && !!document.querySelector('.virtual-window') && document.querySelector('.virtual-window').children.length >= 1",
                "the app shell to mount the synthetic session",
                Duration::from_secs(60),
                "document.querySelector('.virtual-window') ? document.querySelector('.virtual-window').children.length : 'no window'",
            );
            Opened {
                tab,
                _browser: browser,
                _server: None,
                _monitor: Some(monitor),
            }
        }
    }
}

/// #s277: the synthetic session opened records by turn (`?windowed=1`), its tail beginning at the
/// record a recording's did (`Export::tail_start`), the head's reads queued (`harness::queue_the_head`)
/// for the replay to let in on the recorded timeline. The monitor folds the session first (read
/// whole), so its own turn index says where that record starts in the log it serves, which is what
/// the tail budget is counted in.
fn open_windowed(fx: &Fixture, port: u16, tail_start: usize, phone: Option<(u32, u32)>) -> Opened {
    let (browser, tab) = harness::chrome_tab();
    if let Some((w, h)) = phone {
        harness::phone(&tab, w, h);
    }
    let stores = Stores {
        root: fx.base.join("stores"),
    };
    let monitor = Monitor::spawn(Kind::V1, port, &fx.base, Some(&stores), true);
    monitor.pair(&tab);
    monitor.open(&tab, &format!("?ui=app&session={SID}&windowed=0"));
    harness::until(
        &tab,
        "!!document.querySelector('.virtual-window') && document.querySelector('.virtual-window').children.length >= 1",
        "the synthetic session folded and drawn whole",
        Duration::from_secs(60),
        "document.querySelector('.virtual-window') ? document.querySelector('.virtual-window').children.length : 'no window'",
    );
    let budget = harness::eval(
        &tab,
        &format!("(async function(){{ var r = await fetch('/turn-index?session={SID}&epoch=1&upto=1000000000'); var j = await r.json(); var rows = (j.turns || []).filter(function (t) {{ return t.r <= {tail_start}; }}); var row = rows[rows.length - 1]; return row ? j.bytes - row.o : null; }})()"),
    )
    .as_i64()
    .expect("the tail's first turn in the monitor's index");
    harness::queue_the_head(&tab, false);
    monitor.open(
        &tab,
        &format!("?ui=app&session={SID}&windowed=1&tailBudget={budget}&headPiece=4096"),
    );
    harness::until(
        &tab,
        "!!window.__viewportHistory && !document.querySelector('.turn.pending-head') && !!document.querySelector('#navigatorTurns .outline-turn-pending')",
        "the synthetic session opened records by turn, the head laid out",
        Duration::from_secs(60),
        "JSON.stringify({ card: !!document.querySelector('.turn.pending-head'), pending: document.querySelectorAll('#navigatorTurns .outline-turn-pending').length, tailFrom: window.__tailFrom })",
    );
    Opened {
        tab,
        _browser: browser,
        _server: None,
        _monitor: Some(monitor),
    }
}

fn settle() {
    std::thread::sleep(Duration::from_millis(700));
}

/// The export of the page as it stands, parsed.
fn export_now(tab: &headless_chrome::Tab) -> Export {
    Export::from_value(harness::probe(tab, "window.__viewportHistory.export()"))
}

/// Measure the surface's prose model (§5's calibration): a short session of known lengths,
/// every record mounted, heights read back through the export.
fn calibrate(surface: Surface, port: u16, label: &str) -> Calib {
    calibrate_on(surface, port, label, None)
}

/// `calibrate` at a phone's width: a record's height depends on the width it wraps at.
fn calibrate_on(surface: Surface, port: u16, label: &str, phone: Option<(u32, u32)>) -> Calib {
    let fx = fixture(&format!("sandbox-calib-{label}"), &calibration_session());
    let page = open_on(surface, &fx, port, phone);
    // Everything mounted: the session is five turns, well inside the overscan.
    harness::until(
        &page.tab,
        "window.__viewportHistory.export().session.items.every(function (i) { return i[1] != null; })",
        "every calibration record to be measured",
        Duration::from_secs(30),
        "JSON.stringify(window.__viewportHistory.export().session.items)",
    );
    settle();
    let export = export_now(&page.tab);
    let calib = fit(&export.items, &export.page);
    eprintln!("calibration on {surface:?}: {calib:?}");
    assert!(
        calib.user.1 > 0.0 && calib.assistant.1 > 0.0,
        "{surface:?}: prose grows with its length: {calib:?}"
    );
    calib
}

fn fixture_export(name: &str) -> Export {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/history")
        .join(name);
    Export::load(&path)
}

/// Replay `export` on its own surface: the synthetic session opened, the growth timeline run
/// beside the recorded actions, the engine's state read after each; the diff summarized.
fn replay(export: &Export, surface: Surface, port: u16, label: &str, tolerance: i64) -> Vec<Diff> {
    let calib = calibrate(surface, port, label);
    let profile = export.profile();
    let opened = export.opened_records();
    eprintln!(
        "{label}: {} records in the profile, {} at the open, {} actions, {} deltas",
        profile.len(),
        opened,
        export.actions.len(),
        export.deltas.len()
    );
    let fx = fixture(
        &format!("sandbox-replay-{label}"),
        &synthetic(&profile, opened, &calib),
    );
    let script = growth(export, &profile, &calib);
    // #s277: a records-by-turn recording opens records by turn, its fills let in on its timeline.
    let windowed = export.windowed() && surface == Surface::AppShell;
    let page = match export.tail_start().filter(|_| windowed) {
        Some(tail_start) => open_windowed(&fx, port, tail_start, None),
        None => open(surface, &fx, port),
    };
    settle();
    // The profile the page built, against the recorded one: total height, and the residual on
    // the mounted records.
    let built = export_now(&page.tab);
    let recorded_sums = export
        .states
        .last()
        .and_then(|s| s["sums"].as_f64())
        .unwrap_or(0.0);
    let built_sums = built
        .states
        .last()
        .and_then(|s| s["sums"].as_f64())
        .unwrap_or(0.0);
    eprintln!(
        "{label}: sums recorded {recorded_sums:.0} built {built_sums:.0} ({:+.1}%)",
        if recorded_sums > 0.0 {
            (built_sums - recorded_sums) / recorded_sums * 100.0
        } else {
            0.0
        }
    );
    // Growth beside the replay, on the recorded timeline.
    let path = fx.path.clone();
    let grower = std::thread::spawn(move || {
        for (gap, records) in script {
            std::thread::sleep(gap);
            for record in records {
                harness::append(&path, &record);
            }
        }
    });
    // One queued piece of the head let in per recorded fill, at its recorded time.
    let filler = windowed.then(|| {
        let tab = page.tab.clone();
        let fills = export.fills();
        eprintln!("{label}: {} fills recorded", fills.len());
        std::thread::spawn(move || {
            for gap in fills {
                std::thread::sleep(gap);
                harness::eval(&tab, "window.__release(1)");
            }
        })
    });
    let mut diffs = Vec::new();
    for (gap, step, t) in steps(export, Duration::from_millis(2000)) {
        std::thread::sleep(gap);
        match &step {
            Step::Wheel(dy) => harness::scroll_by(&page.tab, surface, *dy),
            Step::Key(name) => harness::key(
                &page.tab,
                if name == "Space" { " " } else { name.as_str() },
                false,
            ),
            Step::JumpTo(turn) => {
                let _ = harness::jump_to_turn(&page.tab, surface, (*turn).max(1) as u32);
            }
            Step::End => harness::jump_to_end(&page.tab, surface),
            Step::Fold => {
                let _ = harness::open_last_fold(&page.tab, surface);
            }
            Step::Glide(distance) => {
                let _ = harness::touch_glide(&page.tab, *distance);
            }
            Step::Skip(_) => {}
        }
        std::thread::sleep(Duration::from_millis(250));
        let replayed = harness::history::replayed_state(&page.tab);
        diffs.push(Diff {
            step,
            recorded: harness::history::state_after(&export.states, t),
            replayed,
        });
    }
    let _ = grower.join();
    if let Some(filler) = filler {
        let _ = filler.join();
        harness::eval(&page.tab, "window.__release()");
        settle();
    }
    // How close the rebuilt page came: the item count (a merged record shifts every index after
    // it), and the per-kind residual over the items measured in both.
    let after = export_now(&page.tab);
    eprintln!(
        "{label}: items recorded {} built {}",
        export.items.len(),
        after.items.len()
    );
    // Where the rebuilt page's items first stop matching the recording's, with the record
    // kinds around it (the shell groups records into units; a run split differently is one
    // unit more or fewer from there on).
    if after.items.len() != export.items.len() {
        let first = export
            .items
            .iter()
            .zip(after.items.iter())
            .position(|(a, b)| a.0 != b.0 || a.3 != b.3 || a.4 != b.4);
        if let Some(i) = first {
            let lo = i.saturating_sub(3);
            eprintln!("{label}: items diverge at {i}:");
            for j in lo..(i + 4).min(export.items.len()) {
                let rec = &export.items[j];
                let built = after.items.get(j);
                let kinds: Vec<&str> = export
                    .records
                    .as_ref()
                    .map(|r| {
                        r[rec.3 as usize..=(rec.4 as usize).min(r.len() - 1)]
                            .iter()
                            .map(|k| k.as_deref().unwrap_or("?"))
                            .collect()
                    })
                    .unwrap_or_default();
                eprintln!(
                    "    {j}: recorded {:?} [{}..{}] {:?}  built {:?}",
                    rec.0,
                    rec.3,
                    rec.4,
                    kinds,
                    built.map(|b| (b.0.clone(), b.3, b.4))
                );
            }
        }
    }
    let mut residual: std::collections::HashMap<String, (f64, f64, f64)> = Default::default();
    for (i, item) in export.items.iter().enumerate() {
        if let (Some(kind), Some(h)) = (item.0.as_ref(), item.1) {
            if let Some(b) = after.items.get(i).and_then(|row| row.1) {
                let e = residual.entry(kind.clone()).or_insert((0.0, 0.0, 0.0));
                e.0 += b - h;
                e.1 += (b - h).abs();
                e.2 += 1.0;
            }
        }
    }
    let mut kinds: Vec<_> = residual.into_iter().collect();
    kinds.sort_by(|a, b| b.1 .2.partial_cmp(&a.1 .2).unwrap());
    for (kind, (sum, abs, n)) in kinds {
        eprintln!(
            "  residual {kind:11} n={n:3.0} mean {:+7.1}px  abs {:6.1}px",
            sum / n,
            abs / n
        );
    }
    let violations = harness::probe(&page.tab, "(window.__viewportViolations || []).slice()");
    eprintln!(
        "{label} on {surface:?} (recorded on {:?}): {}",
        surface_of(export),
        harness::history::summarize(&diffs, tolerance)
    );
    for (i, d) in diffs.iter().enumerate() {
        eprintln!(
            "  {i:3} {:?} recorded {:?} replayed {:?}",
            d.step, d.recorded, d.replayed
        );
    }
    assert!(
        violations.as_array().is_some_and(Vec::is_empty),
        "{label}: the replay reported violations: {violations}"
    );
    diffs
}

/// The prose model exists and grows on both surfaces, and a record's height is predicted from
/// its length within a line.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_calibration_measures_prose_on_both_surfaces() {
    let _serial = serial();
    let classic = calibrate(Surface::Classic, 0, "classic");
    let app = calibrate(Surface::AppShell, 2985, "app");
    for (surface, calib) in [("classic", &classic), ("app", &app)] {
        assert!(
            calib.user.1 > 0.05 && calib.assistant.1 > 0.05,
            "{surface}: a character costs height: {calib:?}"
        );
        assert!(
            calib.think > 0.0 && calib.act > 0.0,
            "{surface}: folded kinds measure: {calib:?}"
        );
    }
}

/// The walk export from the owner's session (#194's probe), replayed on the surface it was
/// recorded on: the engine's turn under P after each recorded action, against the recording.
#[test]
#[ignore = "needs a local Chrome"]
fn sandbox_walk_classic_replays() {
    let _serial = serial();
    let export = fixture_export("walk-classic.json");
    let diffs = replay(&export, surface_of(&export), 0, "walk-classic", 3);
    let worst = worst_delta(&diffs);
    assert!(
        worst <= 3,
        "walk-classic: the replay's turn stays within 3 of the recording (worst {worst})"
    );
}

/// How far apart the two pages put the reader after the same wheels, in turns, measured on the
/// classic walk replayed on the shell (§9): the bound is the measured range's top, not a guess.
const CROSS_SURFACE_DRIFT: i64 = 6;

fn worst_delta(diffs: &[Diff]) -> i64 {
    diffs
        .iter()
        .filter_map(Diff::turn_delta)
        .map(i64::abs)
        .max()
        .unwrap_or(0)
}

/// The parity instrument: the classic walk export replayed on the SHELL — the same synthetic
/// session, the same gestures, the turn under P on the other surface against the classic
/// recording. A commanded move names a turn, so after the jump the shell shows the classic page's
/// turn within the within-surface tolerance. A wheel is pixels, and the two pages lay out
/// different heights by design (the shell's process rows are shorter), so the same pixels cover
/// more turns on the shell: that drift is reported at every step and bounded at what was measured
/// (design/viewport-history.md §9), two-sided, so a change to either page's wheel handling that
/// moves the two apart — or a shell that stops moving — shows up here.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_walk_classic_export_replays_on_the_shell() {
    let _serial = serial();
    let export = fixture_export("walk-classic.json");
    let diffs = replay(
        &export,
        Surface::AppShell,
        2987,
        "walk-classic-on-shell",
        CROSS_SURFACE_DRIFT,
    );
    // Every step compared: a shell that shows no turn at all would pass both bounds vacuously.
    let compared = diffs.iter().filter(|d| d.turn_delta().is_some()).count();
    assert_eq!(
        compared,
        diffs.len(),
        "the shell reports a turn after every one of the walk's steps"
    );
    let commanded: Vec<i64> = diffs
        .iter()
        .filter(|d| !matches!(d.step, Step::Wheel(_) | Step::Skip(_)))
        .filter_map(Diff::turn_delta)
        .map(i64::abs)
        .collect();
    assert!(!commanded.is_empty(), "the walk has a commanded move");
    let worst_commanded = commanded.iter().copied().max().unwrap_or(0);
    assert!(
        worst_commanded <= 3,
        "after a commanded move the shell shows the classic page's turn within 3 (worst {worst_commanded})"
    );
    // The wheels: the shell is the compact page, so after the same pixels it is AHEAD of the
    // classic page — never behind it by more than the within-surface tolerance (a shell that moved
    // less than the classic page is broken), and ahead by no more than the measured drift.
    let (mut behind, mut ahead) = (0i64, 0i64);
    for d in diffs.iter().filter(|d| matches!(d.step, Step::Wheel(_))) {
        if let Some(x) = d.turn_delta() {
            behind = behind.min(x);
            ahead = ahead.max(x);
        }
    }
    assert!(
        behind >= -3,
        "after a wheel the shell is never behind the classic page by more than 3 turns (behind by {})",
        -behind
    );
    assert!(
        ahead <= CROSS_SURFACE_DRIFT,
        "over the walk's wheels the shell runs ahead of the classic page by at most {CROSS_SURFACE_DRIFT} turns (ahead by {ahead})"
    );
}

/// The runaway export (the #194 probe's live case: the tail grows while the reader wheels),
/// replayed with its growth timeline — the deltas as timed appends — on the surface it was
/// recorded on.
#[test]
#[ignore = "needs a local Chrome"]
fn sandbox_runaway_classic_live_replays() {
    let _serial = serial();
    let export = fixture_export("runaway-classic-live.json");
    let diffs = replay(&export, Surface::Classic, 0, "runaway-classic-live", 3);
    let worst = worst_delta(&diffs);
    assert!(
        worst <= 3,
        "runaway-classic-live: the replay's turn stays within 3 of the recording after every action (worst {worst})"
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_runaway_app_live_replays() {
    let _serial = serial();
    let export = fixture_export("runaway-app-live.json");
    let diffs = replay(&export, Surface::AppShell, 2988, "runaway-app-live", 3);
    let worst = worst_delta(&diffs);
    assert!(
        worst <= 3,
        "runaway-app-live: the replay's turn stays within 3 of the recording after every action (worst {worst})"
    );
}

#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_walk_app_replays() {
    let _serial = serial();
    let export = fixture_export("walk-app.json");
    let diffs = replay(&export, surface_of(&export), 2986, "walk-app", 3);
    let worst = worst_delta(&diffs);
    assert!(
        worst <= 3,
        "walk-app: the replay's turn stays within 3 of the recording (worst {worst})"
    );
}

/// The fixtures are the probes' own exports of the owner's sessions: kinds, heights, indices,
/// turns and timings, and nothing that names the session — no uuid, no path, no transcript
/// file, no string long enough to be prose. Runs without Chrome.
#[test]
fn history_fixtures_carry_no_content() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/history");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).expect("the fixtures directory") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        seen += 1;
        let raw = std::fs::read_to_string(&path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["format"], "viewport-history/1", "{path:?}");
        let mut strings = Vec::new();
        fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::String(s) => out.push(s.clone()),
                serde_json::Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                serde_json::Value::Object(o) => o.values().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        walk(&value, &mut strings);
        let uuid = |s: &str| {
            s.len() >= 36
                && s.as_bytes().windows(36).any(|w| {
                    w.iter().enumerate().all(|(i, b)| match i {
                        8 | 13 | 18 | 23 => *b == b'-',
                        _ => b.is_ascii_hexdigit(),
                    })
                })
        };
        for s in &strings {
            assert!(
                !uuid(s) && !s.contains("/Users/") && !s.contains(".jsonl") && s.len() <= 80,
                "{path:?} carries content: {s:?}"
            );
        }
    }
    assert!(seen >= 2, "the walk's two exports are the first fixtures");
}

/// #314: a tail-first open's head LANDING is part of the open, never growth. The export's session
/// is the final one (every unit), the first delta brought in the tail (with the pending card), and
/// the one that carries a `shift` is the head landing in front of it; what came after is growth.
/// A replay that took the first delta as the open would replay the head as thousands of records
/// appended later.
#[test]
fn a_tail_first_open_ends_where_its_head_lands() {
    let items: Vec<serde_json::Value> = (0..31)
        .map(|i| serde_json::json!(["user", 40.0, i + 1, i, i]))
        .collect();
    let export = harness::history::Export::from_value(serde_json::json!({
        "format": "viewport-history/1",
        "page": "app",
        "session": { "items": items },
        "actions": [],
        "states": [],
        "deltas": [
            { "t": 10.0, "count0": 0, "count1": 4, "from": 0 },
            { "t": 900.0, "count0": 4, "count1": 30, "from": 0, "shift": 26 },
            { "t": 2000.0, "count0": 30, "count1": 31, "from": 30 }
        ]
    }));
    assert_eq!(
        export.opened_records(),
        30,
        "the open ends where the head landed, not at the first batch"
    );
}

/// #372, the owner's export (an iPhone, 1.344.0): opening an agent-metrics session and flinging
/// through it "feeling jittery" — 25 violations (I10, I11) in one 46-second stretch of touch
/// scrolling, the turn under the reader swinging between 444 and 405. Replayed at a phone's size
/// over that stretch: the synthetic session (every record the export saw, as the open has them),
/// a jump to where the reader was, then each recorded gesture as the glide iOS runs (a write into it
/// does not stick). No violation, the engine writes nothing into a glide, and no turn moves against
/// the glide that carried it.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_phone_jitter_app_replays() {
    let _serial = serial();
    let export = fixture_export("phone-jitter-app.json");
    let phone = Some((440, 956));
    let calib = calibrate_on(Surface::AppShell, 2997, "phone-jitter", phone);
    let profile = export.profile();
    let fx = fixture(
        "sandbox-replay-phone-jitter",
        &synthetic(&profile, profile.len(), &calib),
    );
    let page = open_on(Surface::AppShell, &fx, 2999, phone);
    settle();
    // The stretch around the violations (the export's clock), gestures split at a 250ms pause.
    let script = glides(
        &export,
        2_990_000.0,
        3_050_000.0,
        250.0,
        Duration::from_millis(1500),
    );
    let (mut writes, mut against, mut glided) = (0, Vec::new(), 0);
    for (gap, step, _) in &script {
        std::thread::sleep(*gap);
        match step {
            Step::JumpTo(turn) => {
                let _ = harness::jump_to_turn(&page.tab, Surface::AppShell, (*turn).max(1) as u32);
                settle();
            }
            Step::Glide(distance) => {
                let (turns, w) = harness::touch_glide(&page.tab, *distance);
                glided += 1;
                writes += w;
                let wrong = turns
                    .windows(2)
                    .filter(|t| {
                        if *distance < 0 {
                            t[1] > t[0]
                        } else {
                            t[1] < t[0]
                        }
                    })
                    .count();
                if wrong > 0 {
                    against.push((*distance, turns));
                }
            }
            Step::Fold => {
                let _ = harness::open_last_fold(&page.tab, Surface::AppShell);
            }
            _ => {}
        }
    }
    settle();
    let violations = harness::probe(&page.tab, "(window.__viewportViolations || []).slice()");
    eprintln!(
        "phone-jitter: {} steps, {glided} glides, {writes} engine writes into a glide, {} glides with a turn against them",
        script.len(),
        against.len()
    );
    assert!(glided >= 10, "the stretch replays its gestures: {glided}");
    assert!(
        violations.as_array().is_some_and(Vec::is_empty),
        "phone-jitter: the replay reported violations: {violations}"
    );
    assert_eq!(writes, 0, "the engine writes nothing into a touch glide");
    assert!(
        against.is_empty(),
        "no glide moves the reader against its own direction: {against:?}"
    );
}

/// #s277: a records-by-turn open's export names where its tail began — the first record of the
/// first unit after the short card, `shift` units on once the index laid the head out — and its
/// fills, the records deltas that name the run they rewrote, as gaps from the landing.
#[test]
fn a_records_by_turn_open_names_its_tail_and_its_fills() {
    let items: Vec<serde_json::Value> = (0..31)
        .map(|i| serde_json::json!(["user", 40.0, i + 1, i, i]))
        .collect();
    let export = harness::history::Export::from_value(serde_json::json!({
        "format": "viewport-history/1",
        "page": "app",
        "session": { "items": items },
        "actions": [],
        "states": [],
        "deltas": [
            { "t": 10.0, "count0": 0, "count1": 5, "from": 0 },
            { "t": 900.0, "count0": 5, "count1": 30, "from": 0, "shift": 25 },
            { "t": 1200.0, "count0": 30, "count1": 30, "from": 3, "to": 6 },
            { "t": 2000.0, "count0": 30, "count1": 31, "from": 30 },
            { "t": 2100.0, "count0": 31, "count1": 31, "from": 8, "to": 9 }
        ]
    }));
    assert!(export.windowed(), "a delta naming its run is a fill");
    assert_eq!(
        export.tail_start(),
        Some(26),
        "the tail began at the unit after the card"
    );
    assert_eq!(
        export.fills(),
        [Duration::from_millis(300), Duration::from_millis(900)],
        "each fill, as the gap since the one before (the first since the landing); growth is not a fill"
    );
    let plain = harness::history::Export::from_value(serde_json::json!({
        "format": "viewport-history/1", "page": "app", "session": { "items": [] },
        "actions": [], "states": [], "deltas": [{ "t": 10.0, "count0": 0, "count1": 5, "from": 0 }]
    }));
    assert!(!plain.windowed() && plain.fills().is_empty() && plain.tail_start().is_none());
}

/// #s277: record a walk with many fills for the sandbox (`CR_RECORD_FILL_WALK=<file>`; nothing
/// otherwise). A 120-turn session opened records by turn on a desktop window, the head's reads let
/// in one at a time while the reader wheels up through the placeholders, then a jump to an early
/// turn and back down; the page's own export is written to the file (kinds, heights, indices, turns
/// and timings: `history_fixtures_carry_no_content` reads it).
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor; records a fixture"]
fn sandbox_record_a_fill_walk() {
    let Ok(out) = std::env::var("CR_RECORD_FILL_WALK") else {
        return;
    };
    let _serial = serial();
    let fx = fixture(
        "sandbox-record-fill-walk",
        &harness::long_session(120, harness::Shape::default()),
    );
    let (_browser, tab) = harness::chrome_tab();
    let stores = Stores {
        root: fx.base.join("stores"),
    };
    let monitor = Monitor::spawn(Kind::V1, 2780, &fx.base, Some(&stores), true);
    monitor.pair(&tab);
    harness::queue_the_head(&tab, false);
    monitor.open(
        &tab,
        &format!("?ui=app&session={SID}&windowed=1&tailBudget=16384&headPiece=4096"),
    );
    harness::until(
        &tab,
        "!!window.__viewportHistory && !document.querySelector('.turn.pending-head') && !!document.querySelector('#navigatorTurns .outline-turn-pending')",
        "the session opened records by turn",
        Duration::from_secs(60),
        "window.__tailFrom",
    );
    settle();
    for _ in 0..24 {
        harness::eval(&tab, "window.__release(1)");
        harness::scroll_by(&tab, Surface::AppShell, -450);
        std::thread::sleep(Duration::from_millis(400));
    }
    let _ = harness::jump_to_turn(&tab, Surface::AppShell, 12);
    for _ in 0..8 {
        harness::eval(&tab, "window.__release(1)");
        harness::scroll_by(&tab, Surface::AppShell, 400);
        std::thread::sleep(Duration::from_millis(400));
    }
    harness::eval(&tab, "window.__release()");
    settle();
    let violations = harness::probe(&tab, "(window.__viewportViolations || []).slice()");
    assert!(
        violations.as_array().is_some_and(Vec::is_empty),
        "the recorded walk broke no invariant: {violations}"
    );
    let export = harness::eval(
        &tab,
        "JSON.stringify(window.__viewportHistory.export(), null, 1)",
    );
    std::fs::write(&out, export.as_str().expect("the export")).expect("the fixture written");
    eprintln!("recorded {out}");
}

/// #s277: a walk with many fills, recorded on a records-by-turn open (`fill-walk-app.json`, from
/// `sandbox_record_a_fill_walk`), replays: the synthetic session opened records by turn with its
/// tail where the recording's began, one piece of the head let in per recorded fill on the recorded
/// timeline beside the recorded wheels and jump. No violation, and the turn under the reader stays
/// within 3 of the recording's at every step.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn sandbox_fill_walk_app_replays() {
    let _serial = serial();
    let export = fixture_export("fill-walk-app.json");
    assert!(
        export.windowed(),
        "the fixture is a records-by-turn open's export"
    );
    let diffs = replay(&export, Surface::AppShell, 2781, "fill-walk-app", 3);
    let worst = worst_delta(&diffs);
    assert!(
        worst <= 3,
        "fill-walk-app: the replay's turn stays within 3 of the recording (worst {worst})"
    );
}
