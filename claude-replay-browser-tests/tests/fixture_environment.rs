//! What the crate's own machinery must keep doing, asserted here rather than in a case about the
//! pages: the monitor subprocess must not inherit real configuration or store overrides; a case
//! leaves no scratch behind unless it failed; a browser that will not answer is given up on and
//! killed, and one a runner left behind is reaped; every browser sets the idle timeout; no case
//! writes a monitor's port into an address; every case with a macOS half is listed for the Mac;
//! the port holder and the stranded-monitor reaper read what they claim to; a downloads read
//! that never answers is given up; and no wait in the crate resolves only from a frame (#s842,
//! #s846), whose two clocks the harness itself holds apart.
mod harness;
use std::collections::BTreeMap;
use std::process::Command;

#[test]
fn monitor_fixture_overrides_inherited_configuration_and_store_paths() {
    let _serial = harness::serial();
    let root = harness::base("fixture-environment");
    let stores = harness::Stores::new(&root);
    for fixture in [Some(&stores), None] {
        let mut cmd = Command::new("synthetic-monitor");
        for key in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "AGENT_MONITOR_STATE",
            "CLAUDE_MONITOR_STATE",
            "AGENT_MONITOR_CACHE",
            "CLAUDE_MONITOR_CACHE",
            "CODEX_HOME",
            "CODEX_SESSIONS_DIR",
            "ANTIGRAVITY_CLI_HOME",
            "QODERWORK_DB",
            "QODER_TASKS_ROOT",
            "AGENT_ACCOUNTS_STATE",
        ] {
            cmd.env(key, "/synthetic/inherited");
        }
        harness::configure_monitor_environment(&mut cmd, &root, 3195, fixture);
        let values: BTreeMap<_, _> = cmd
            .get_envs()
            .filter_map(|(key, value)| {
                value.map(|v| {
                    (
                        key.to_string_lossy().into_owned(),
                        std::path::PathBuf::from(v),
                    )
                })
            })
            .collect();
        for key in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "AGENT_MONITOR_STATE",
            "CLAUDE_MONITOR_STATE",
            "AGENT_MONITOR_CACHE",
            "CLAUDE_MONITOR_CACHE",
            "CODEX_HOME",
            "CODEX_SESSIONS_DIR",
            "ANTIGRAVITY_CLI_HOME",
            "QODERWORK_DB",
            "QODER_TASKS_ROOT",
            "AGENT_ACCOUNTS_STATE",
        ] {
            assert!(
                values.get(key).is_some_and(|p| p.starts_with(&root)),
                "{key} escaped its fixture: {values:?}"
            );
        }
        assert_eq!(values["AGENT_MONITOR_STATE"], root.join("state-3195"));
        assert_eq!(
            values["AGENT_MONITOR_STATE"],
            values["CLAUDE_MONITOR_STATE"]
        );
        assert_eq!(
            values["AGENT_MONITOR_CACHE"],
            values["CLAUDE_MONITOR_CACHE"]
        );
        assert_eq!(
            values["CODEX_SESSIONS_DIR"],
            stores.root.join("codex/sessions")
        );
    }
}

/// #s142: a case that passes removes the scratch roots it made, and a failed one keeps them for
/// diagnosis. The roots used to stay until the release's sweep: a day's suites left 741 of them.
#[test]
fn a_passing_case_removes_its_scratch_and_a_failing_case_keeps_it() {
    if std::env::var_os("CR_KEEP_SCRATCH").is_some() {
        return;
    }
    let passed = std::thread::spawn(|| {
        let _serial = harness::serial();
        harness::base("scratch-passes")
    })
    .join()
    .unwrap();
    assert!(
        !passed.exists(),
        "a passing case leaves no root: {}",
        passed.display()
    );
    let made = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen = made.clone();
    let outcome = std::thread::spawn(move || {
        let _serial = harness::serial();
        *seen.lock().unwrap() = Some(harness::base("scratch-fails"));
        panic!("the case fails");
    })
    .join();
    assert!(outcome.is_err());
    let failed = made.lock().unwrap().take().unwrap();
    assert!(
        failed.exists(),
        "a failed case keeps its root: {}",
        failed.display()
    );
    let _ = std::fs::remove_dir_all(&failed);
}

/// #s143: a Chrome that starts and never prints its DevTools address no longer stops the run.
/// headless_chrome waits for that line with a blocking read, and a suite stood still on one for
/// an hour; the launch is now given up on time, and that launch's own processes are killed.
#[test]
fn a_mute_chrome_launch_is_given_up_and_killed() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let _serial = harness::serial();
    let root = harness::base("mute-chrome");
    let draft = root.join("mute-chrome.draft");
    std::fs::write(&draft, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
    std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Copied into place by a child, so the script is never open for writing in this process:
    // on Linux a fork while it is would make its exec fail with ETXTBSY.
    let fake = root.join("mute-chrome");
    assert!(Command::new("cp")
        .arg(&draft)
        .arg(&fake)
        .status()
        .unwrap()
        .success());
    let t0 = Instant::now();
    let launched = harness::launch_within(Some(fake.clone()), &[], Duration::from_secs(2));
    let waited = t0.elapsed();
    let err = launched
        .err()
        .expect("a Chrome that says nothing never launches");
    assert!(
        err.contains("no DevTools address") && waited < Duration::from_secs(10),
        "the launch is given up on time: {err} after {waited:?}"
    );
    assert!(
        !err.contains("killed its 0 "),
        "…and its process is killed: {err}"
    );
    let ps = Command::new("ps")
        .args(["-Awwo", "command="])
        .output()
        .unwrap();
    let fake = fake.display().to_string();
    let left: Vec<String> = String::from_utf8_lossy(&ps.stdout)
        .lines()
        .filter(|line| line.contains(&fake))
        .map(str::to_string)
        .collect();
    assert!(left.is_empty(), "nothing of that launch is left: {left:?}");
}

/// #s614: a case's browser ends on its own and takes its singleton folder with it. Chrome links
/// its profile's `SingletonSocket` into a folder of the system temp folder and removes that folder
/// only when it exits on its own; headless_chrome's own drop SIGKILLs it right after
/// `Browser.close`, and every launch left one (75,886 on hong-devserver). The case ends its browser
/// as a case's drop does: the process exits within [`harness::GENTLE_END`], unkilled, and on a Mac
/// the folder is gone. On Linux Chrome keeps the folder even when it exits on its own (measured on
/// CI's Ubuntu runner), in `TMPDIR`, the workspace's scratch; Chrome for Testing 159 keeps it on a
/// Mac as well. Wherever it is kept, the guard removes it once the process has gone (#s710), and a
/// folder left in `TMPDIR` (one holding more than `Singleton*` entries) is the sweep's age rule's,
/// which the case allows.
#[test]
#[ignore]
fn a_dropped_browser_takes_its_singleton_folder_with_it() {
    let _serial = harness::serial();
    let (browser, tab) = harness::chrome_tab();
    let folder = browser
        .singleton()
        .map(std::path::Path::to_path_buf)
        .expect("Chrome links its profile's SingletonSocket into a folder of a temp folder");
    assert!(
        folder.exists(),
        "the folder is there while the browser runs: {}",
        folder.display()
    );
    drop(tab);
    let ended = browser.end();
    assert!(
        ended.exited && ended.took < harness::GENTLE_END,
        "the browser exits on its own after the SIGTERM, unkilled: {ended:?}"
    );
    match &ended.folder_left {
        None => {}
        Some(left) if cfg!(target_os = "macos") => panic!(
            "the browser took its singleton folder with it: {} is still there",
            left.display()
        ),
        Some(left) => assert!(
            left.starts_with(std::env::temp_dir()),
            "a folder Chrome keeps here is in the workspace's scratch: {} is outside {}",
            left.display(),
            std::env::temp_dir().display()
        ),
    }
}

/// #s710: a browser the harness reaps (one still running as its case ends) takes its singleton
/// folder with it. A Chrome SIGTERMed used to remove the folder itself; Chrome for Testing 159
/// keeps it, so the reaper reads the folder from the browser's own profile before the signal and
/// removes it once the process has gone. The browser is a real Chrome, launched here under a
/// profile named for this runner, as a case's is.
///
/// #s724: the reaper reads a process as gone once `ps` shows it a zombie, and on Linux a
/// multithreaded one shows that while its other threads are still going, so its parent cannot
/// collect it yet (a browser still running past [`harness::GENTLE_END`] is SIGKILLed, and that
/// too lands a moment after the reap returns). So the case waits, bounded, for its own child to
/// exit after the reap, instead of one look as the reap returns (CI read the browser as still
/// running once). A reaper that ends nothing still fails it, and the message says how long the
/// reap took.
#[test]
#[ignore]
fn a_reaped_browser_takes_its_singleton_folder_with_it() {
    let _serial = harness::serial();
    let exe = harness::browser_path()
        .or_else(|| headless_chrome::browser::default_executable().ok())
        .expect("a Chrome to launch");
    let profile = harness::browser_profiles_root()
        .join(format!("cr-browser-chrome-{}-reaped", std::process::id()));
    std::fs::create_dir_all(&profile).unwrap();
    let user_data_dir = format!("--user-data-dir={}", profile.display());
    let mut chrome = Command::new(&exe)
        .args(harness::chrome_args(&[
            "--headless",
            "--no-first-run",
            "--remote-debugging-port=0",
            &user_data_dir,
            "about:blank",
        ]))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let link = profile.join("SingletonSocket");
    let folder = (0..200).find_map(|_| {
        let target = std::fs::read_link(&link).ok();
        if target.is_none() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        target.and_then(|t| t.parent().map(std::path::Path::to_path_buf))
    });
    let Some(folder) = folder else {
        let _ = chrome.kill();
        let _ = chrome.wait();
        panic!(
            "the browser linked no SingletonSocket in 10 s: {}",
            link.display()
        );
    };
    assert!(
        folder.exists(),
        "the folder is there while the browser runs"
    );
    let reaping = std::time::Instant::now();
    harness::reap_own_browsers();
    let reaped_in = reaping.elapsed();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let exited = loop {
        if chrome.try_wait().unwrap().is_some() {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let _ = chrome.kill();
    let _ = chrome.wait();
    assert!(
        exited,
        "the reaper ended the browser: it still ran 10 s after a reap that took {reaped_in:?}"
    );
    let _ = std::fs::remove_dir_all(&profile);
    // On Linux a folder Chrome keeps is in the workspace's scratch, which the sweep clears; the
    // reaper takes it there too, so only the Mac's rule is strict.
    let kept_in_scratch = !cfg!(target_os = "macos") && folder.starts_with(std::env::temp_dir());
    assert!(
        !folder.exists() || kept_in_scratch,
        "the reaped browser's singleton folder is gone: {} is still there",
        folder.display()
    );
}

/// #s293: a case that ends takes every process left of the browsers its runner launched with it —
/// a helper whose browser was killed but which never exited — and leaves a sibling run's alone. On
/// a drained, throttled Mac about 200 such helpers piled up under one scenarios binary.
#[test]
fn a_case_that_ends_takes_its_runners_leftover_browser_helpers_with_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::thread::spawn(|| {
        let _serial = harness::serial();
        harness::base("helper-leftovers")
    })
    .join()
    .unwrap();
    let _ = std::fs::create_dir_all(&root);
    let draft = root.join("helper.draft");
    std::fs::write(&draft, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
    std::fs::set_permissions(&draft, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Copied into place by a child, so the script is never open for writing in this process.
    let helper = root.join("helper");
    assert!(Command::new("cp")
        .arg(&draft)
        .arg(&helper)
        .status()
        .unwrap()
        .success());
    let profile = |owner: u32| {
        format!(
            "--user-data-dir={}",
            harness::browser_profiles_root()
                .join(format!("cr-browser-chrome-{owner}-999"))
                .display()
        )
    };
    let mut ours = Command::new(&helper)
        .arg(profile(std::process::id()))
        .spawn()
        .unwrap();
    // Another run's: the parent of this process (cargo, or the shell) is alive.
    let mut theirs = Command::new(&helper)
        .arg(profile(std::os::unix::process::parent_id()))
        .spawn()
        .unwrap();
    std::thread::spawn(|| drop(harness::serial()))
        .join()
        .unwrap();
    let gone = (0..50).any(|_| {
        if ours.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        false
    });
    let survived = theirs.try_wait().unwrap().is_none();
    let _ = ours.kill();
    let _ = theirs.kill();
    let _ = ours.wait();
    let _ = theirs.wait();
    let _ = std::fs::remove_dir_all(&root);
    assert!(gone, "this runner's leftover helper goes when a case ends");
    assert!(survived, "…and another run's is left alone");
}

/// #s842: `harness::IDLE_BROWSER_TIMEOUT` is what bounds a call that never answers, and the
/// crate's default of 30 s is short enough that honest heavy measuring runs past it — so a browser
/// launched without it reads as a dead connection mid-case, somewhere else entirely. The seven
/// cases that build their own `LaunchOptions` had the default for exactly that reason, so the
/// claim "every browser this crate launches sets it" is scanned for rather than remembered. The
/// scan reads every source file for a `Browser::new(` whose builder, up to its `.build()`, does
/// not set the timeout. A `Browser::connect` is refused outright: neither it nor
/// `connect_with_timeout` takes `LaunchOptions`, so a browser reached that way is outside what
/// this guard can check, and the crate uses neither.
///
/// It also counts what it found, because a scan that reads the wrong files passes in silence:
/// `read_dir` is not recursive, so a launch in a subdirectory nobody scans would simply not be
/// seen. The count moves when a case gains or loses a browser of its own, and a reader who moves
/// it is the reader who has checked the new site.
#[test]
fn every_browser_the_crate_launches_sets_the_idle_timeout() {
    // The seven cases with their own `LaunchOptions`, and `harness::launch_within`.
    const LAUNCHES: usize = 8;
    let crate_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<std::path::PathBuf> = ["tests", "tests/harness", "src", "examples"]
        .iter()
        .filter_map(|d| std::fs::read_dir(crate_root.join(d)).ok())
        .flatten()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    assert!(
        files.len() > 10,
        "the scan found the crate's sources: {files:?}"
    );
    let mut launches = 0;
    // This file is one of the sources, and it names both calls in its own prose and as the
    // literals it scans for, so a mention is only a launch where the code itself writes it: not
    // in a comment, and not inside a string.
    let writes = |line: &str, call: &str| {
        !line.trim_start().starts_with("//")
            && line
                .match_indices(call)
                .any(|(at, _)| at == 0 || !line[..at].ends_with('"'))
    };
    let mut amiss = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            if writes(line, "Browser::connect") {
                amiss.push(format!(
                    "{}:{} connects instead of launching, so no timeout can be set",
                    file.display(),
                    n + 1
                ));
            }
            if !writes(line, "Browser::new(") {
                continue;
            }
            launches += 1;
            // To the builder's own `.build()`, never past it: running to the end of the file would
            // find the NEXT launch's timeout and pass a launch that has none, and a `Browser::new`
            // handed options built elsewhere has no builder here to read.
            let Some(ends) = lines[n..]
                .iter()
                .position(|l| l.contains(".build()"))
                .filter(|ends| *ends <= 40)
            else {
                amiss.push(format!(
                    "{}:{} launches a browser whose builder this scan cannot read to its .build()",
                    file.display(),
                    n + 1
                ));
                continue;
            };
            if !lines[n..=n + ends]
                .iter()
                .any(|l| l.contains(".idle_browser_timeout("))
            {
                amiss.push(format!(
                    "{}:{} launches a browser without IDLE_BROWSER_TIMEOUT",
                    file.display(),
                    n + 1
                ));
            }
        }
    }
    assert!(amiss.is_empty(), "{}", amiss.join("\n"));
    assert_eq!(
        launches, LAUNCHES,
        "the scan found every browser the crate launches, so none sits where it does not read"
    );
}

/// #s495: a case's monitor serves on the case's port only while nothing else holds it, so an
/// address a case writes itself must come from the handle (`Monitor::url`, `remote_url`, `port`),
/// never from the number it asked for: one literal left in an address hands that case to whatever
/// holds the port, and it fails as a page that never came. The scan reads every test file for a
/// loopback or `phone.test` address with a port number in it, or a page asked for its literal
/// port. Scratch names (`state-2933`) are the case's own and stay.
#[test]
fn no_case_writes_a_monitor_port_into_an_address() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files: Vec<_> = std::fs::read_dir(&tests)
        .unwrap()
        .chain(std::fs::read_dir(tests.join("harness")).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    let mut found = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            for needle in ["127.0.0.1:", "phone.test:", "location.port === '"] {
                for (at, _) in line.match_indices(needle) {
                    let digits: String = line[at + needle.len()..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    // `:0` asks the kernel; `:9` is the discard port a case names as no service.
                    if digits.len() >= 2 {
                        found.push(format!(
                            "{}:{}: {needle}{digits}",
                            file.file_name().unwrap().to_string_lossy(),
                            n + 1
                        ));
                    }
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "an address names a port the case asked for; read it from the monitor's handle:\n{}",
        found.join("\n")
    );
}

/// The port keys a test file names, each with its line: the number in port position in the call
/// shapes the suite uses to ask for a monitor (`Monitor::spawn*(kind, port, …)`,
/// `open(Surface::…, fx, port)`, `open_page_as(surface, fx, port, …)`, `open_short(fx, port, …)`,
/// `…_world(port, …)` and `…_world_at(port, …)`) and a case's pair of them, `(port, port)`. Read
/// with each run of white space as one space, so a call rustfmt split over lines reads as one.
fn port_keys(text: &str) -> Vec<(u32, usize)> {
    let mut flat = String::new();
    let mut line_of = Vec::new();
    let (mut line, mut gap) = (1, false);
    for c in text.chars() {
        if c.is_whitespace() {
            line += usize::from(c == '\n');
            gap = true;
            continue;
        }
        if gap && !flat.is_empty() {
            flat.push(' ');
            line_of.push(line);
        }
        gap = false;
        flat.push(c);
        line_of.extend(std::iter::repeat_n(line, c.len_utf8()));
    }
    let port = |s: &str| {
        let s = s.trim();
        let n = (4..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        n.then(|| s.parse::<u32>().ok())
            .flatten()
            .filter(|p| (2000..=65000).contains(p))
    };
    let mut keys = Vec::new();
    // A call: the argument at `nth` of the call whose name ends where `needle` does.
    for (needle, nth) in [
        ("Monitor::spawn", 1),
        ("open(Surface::", 2),
        ("open(harness::Surface::", 2),
        ("open_page_as(", 2),
        ("open_short(", 1),
        ("_world(", 0),
        ("_world_at(", 0),
    ] {
        for (at, _) in flat.match_indices(needle) {
            // The call's parenthesis: the needle's own, or past a `Monitor::spawn`'s suffix
            // (`_with`, `_at`), which is all lower case and underscores.
            let open = match needle.find('(') {
                Some(o) => at + o,
                None => {
                    let end = at + needle.len();
                    let Some(o) = flat[end..].find('(') else {
                        continue;
                    };
                    if !flat[end..end + o]
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'_')
                    {
                        continue;
                    }
                    end + o
                }
            };
            let args = &flat[open + 1..];
            let args = &args[..args.find(')').unwrap_or(args.len())];
            if let Some(p) = args.split(',').nth(nth).and_then(port) {
                keys.push((p, line_of[open]));
            }
        }
    }
    // A pair: `(port, port)`.
    for (at, _) in flat.match_indices('(') {
        let rest = &flat[at + 1..];
        let Some(close) = rest.find(')') else {
            continue;
        };
        let mut pair = rest[..close].split(", ");
        if let (Some(a), Some(b), None) = (pair.next(), pair.next(), pair.next()) {
            if let (Some(a), Some(b)) = (port(a), port(b)) {
                keys.push((a, line_of[at]));
                keys.push((b, line_of[at]));
            }
        }
    }
    keys
}

/// #s1074: each case asks for a monitor on a port of its own. The harness serves a case's monitor
/// on another port when its own is held (#s495), so a shared one fails nothing, but the suite's
/// binaries run at once on the build box and each port taken twice moves a case off its own. The
/// scan reads every test file for the port keys `port_keys` reads, and holds them to one site each.
/// A plain test, not `#[ignore]`d: CI's `cargo test --all` runs it.
#[test]
fn no_two_cases_ask_for_the_same_monitor_port() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files: Vec<_> = std::fs::read_dir(&tests)
        .unwrap()
        .chain(std::fs::read_dir(tests.join("harness")).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    let mut sites: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        for (port, line) in port_keys(&text) {
            sites
                .entry(port)
                .or_default()
                .push(format!("{name}:{line}"));
        }
    }
    // What the scan must find, or it has lost what it reads and holds nothing (543 on 2026-12-15).
    assert!(
        sites.len() >= 450,
        "the scan reads the port keys of the suite's cases, {} found: a call shape it reads has \
         changed",
        sites.len()
    );
    let shared: Vec<String> = sites
        .iter()
        .filter(|(_, at)| at.len() > 1)
        .map(|(port, at)| format!("{port}: {}", at.join(", ")))
        .collect();
    assert!(
        shared.is_empty(),
        "two cases ask for the same monitor port; give each a port no other case names:\n{}",
        shared.join("\n")
    );
}

/// The scan's own reading: each call shape gives its port, split over lines as rustfmt writes it,
/// and what is not in port position gives none. The scan reads this file too, so its sample names
/// ports no case does (640xx).
#[test]
fn the_port_scan_reads_each_call_shape() {
    let text = "let m = Monitor::spawn(Kind::V1, 64001, &base, Some(&stores), true);\n\
                let m = Monitor::spawn_with(\n    Kind::V1,\n    64002,\n    &base,\n);\n\
                let page = open(Surface::AppShell, &fx, 64003);\n\
                let page = open(harness::Surface::Classic, &fx, 64004);\n\
                let page = open_page_as(Surface::AppShell, &fx, 64005, \"\", Some((390, 844)), false);\n\
                let first = open_short(&measured, 64006, phone, 900);\n\
                let (m, b, t) = phone_world(64007, \"case\");\n\
                let (m, b, t, p) = phone_world_at(64008, \"case\", 390, 844, \"\");\n\
                scenario(\"name\", false, (64009, 64010));\n\
                m.open(&tab, &format!(\"?ui=app&session={sid}\"));\n\
                harness::resize(&tab, 1280.0, 900.0);\n\
                let first = open_short(&measured, ports.0, phone, if phone { 402 } else { 900 });\n\
                harness::pause(\"x\", Duration::from_millis(2000));\n";
    let ports: Vec<u32> = port_keys(text).into_iter().map(|(p, _)| p).collect();
    let mut sorted = ports.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (64001..=64010).collect::<Vec<_>>(), "{ports:?}");
    assert_eq!(
        port_keys(text)
            .into_iter()
            .find(|(p, _)| *p == 64002)
            .map(|(_, l)| l),
        Some(2),
        "a call split over lines is placed on its own first line"
    );
}

/// #s833: the suite runs on Linux (CI's legs and the owner's build box), so a case that branches on
/// the platform has a macOS half only a Mac checks, and `scripts/browser-mac-only.sh` runs those
/// there, once a day and for a change to macOS-specific code. The scan reads every test file for a
/// case that names a target OS and holds the script's list to them both ways: a new such case is
/// listed (or named here as one that does nothing on macOS), and a listed case still branches.
/// A plain test, not `#[ignore]`d: CI's `cargo test --all` runs it, the `--ignored` runs do not.
/// It reads a case as a `fn` at the start of a line with `#[test]` among the attribute and doc
/// lines right above it, and its body down to the first line that is `}` alone, as rustfmt writes
/// every case today.
#[test]
fn every_case_with_a_macos_half_is_listed_for_the_mac() {
    // A case that returns at once on macOS: Linux runs all of it.
    const NOTHING_ON_MACOS: &[&str] =
        &["browser_follow a_slow_reload_for_the_pairing_cookie_happens_once"];
    let needle = concat!("target", "_os");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut branching = std::collections::BTreeSet::new();
    let mut files: Vec<_> = std::fs::read_dir(root.join("tests"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    for file in &files {
        let bin = file.file_stem().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let Some(name) = line.strip_prefix("fn ").and_then(|l| l.split('(').next()) else {
                continue;
            };
            // The attributes and doc comment above the case, and its body down to the closing brace.
            let head = lines[..at]
                .iter()
                .rev()
                .take_while(|l| l.starts_with("#[") || l.starts_with("///"))
                .copied()
                .collect::<Vec<_>>();
            if !head.iter().any(|l| l.trim() == "#[test]") {
                continue;
            }
            let mut body = lines[at..].iter().take_while(|l| **l != "}");
            if head
                .iter()
                .any(|l| l.starts_with("#[") && l.contains(needle))
                || body.any(|l| l.contains(needle))
            {
                branching.insert(format!("{bin} {name}"));
            }
        }
    }
    let script = std::fs::read_to_string(root.join("../scripts/browser-mac-only.sh")).unwrap();
    let listed: std::collections::BTreeSet<String> = script
        .split("CASES='")
        .nth(1)
        .and_then(|rest| rest.split('\'').next())
        .expect("the script's CASES list")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect();
    let quiet: std::collections::BTreeSet<String> =
        NOTHING_ON_MACOS.iter().map(|s| s.to_string()).collect();
    let unlisted: Vec<_> = branching
        .difference(&listed)
        .filter(|c| !quiet.contains(*c))
        .collect();
    let stale: Vec<_> = listed.difference(&branching).collect();
    assert!(
        unlisted.is_empty() && stale.is_empty(),
        "scripts/browser-mac-only.sh lists the cases with a macOS half: add {unlisted:?}, drop {stale:?}"
    );
    assert!(
        quiet.is_subset(&branching),
        "a case named as doing nothing on macOS no longer names a target OS: {:?}",
        quiet.difference(&branching).collect::<Vec<_>>()
    );
}

/// #s495: where there is no `lsof` (a Linux runner may lack it), a held port's holder is read off
/// `ss -Hltnp`, in the same `command (pid N)` form the spawn's panic names.
#[test]
fn a_held_ports_holder_reads_the_same_from_ss() {
    let line = "LISTEN 0      128        *:2728      *:*    users:((\"ssh\",pid=8913,fd=4),(\"sshd\",pid=77,fd=5))";
    assert_eq!(
        harness::ss_holders(line),
        vec!["ssh (pid 8913)".to_string(), "sshd (pid 77)".to_string()]
    );
    assert!(harness::ss_holders("LISTEN 0 128 *:2728 *:*").is_empty());
}

/// #s495: the reaper of a monitor a killed run stranded reads a WHOLE `--port` argument, so a
/// case's port (3276) never reaches a monitor another case was moved to (32761).
#[test]
fn the_stranded_monitor_reaper_matches_the_whole_port() {
    let bin = "/w/target/release/agent-monitor";
    let on = |args: &str| harness::names_port(&format!("{bin} {args}"), 3276);
    assert!(on("--port 3276 --no-open"));
    assert!(on("--no-open --port 3276"));
    assert!(!on("--port 32761 --no-open"));
    assert!(!on("--port 13276"));
    assert!(!on("--no-open"));
}

/// #s690: the reaper takes only a monitor whose test process is gone. A monitor another run
/// started (the local suite's other leg, whose case asked for the same port) has a live parent and
/// is left alone; killing it lost that leg's page its monitor as it opened.
#[test]
fn the_stranded_monitor_reaper_leaves_a_live_runs_monitor_alone() {
    let bin = "/w/target/release/agent-monitor";
    let ps = [
        "  501     1 {bin} --port 2820 --no-open",
        "  600     1",
        "  640   600 /w/target/debug/deps/browser_follow-0a1b --ignored --skip a_phone",
        "  777   640 {bin} --port 2820 --pair --no-open",
        "  888   999 {bin} --port 2820",
        "  901     1 {bin} --port 2821",
        "  902     1 {bin} --port 28201",
        "  903     1 /opt/homebrew/bin/agent-monitor --port 2820",
        "  904     1 {bin}-fleet --port 2820",
        "  905   600 {bin} --port 2820",
    ]
    .join("\n")
    .replace("{bin}", bin);
    assert_eq!(
        harness::stranded_monitors(&ps, bin, 2820),
        vec![501, 888],
        "re-parented to launchd (501) or a parent gone from the listing (888); never the live \
         run's (777), nor one whose parent's row shows no command (905), another port's (901, \
         902), one built elsewhere (903) or another program beside it (904)"
    );
    assert!(harness::stranded_monitors("", bin, 2820).is_empty());
}

/// #s525: a read of `~/Downloads` that never answers (a macOS privacy prompt nobody was there to
/// answer held one in the kernel for two hours) is given up after its wait, and the guard checks
/// nothing rather than holding the case.
#[test]
fn a_downloads_read_that_never_answers_is_given_up_after_its_wait() {
    let (hold, held) = std::sync::mpsc::channel::<()>();
    let wait = std::time::Duration::from_millis(300);
    let start = std::time::Instant::now();
    let names = harness::list_names_with(
        std::path::Path::new("/nowhere/Downloads"),
        wait,
        move |_| {
            let _ = held.recv();
            Ok(Default::default())
        },
    );
    let took = start.elapsed();
    drop(hold);
    assert!(
        names.is_none(),
        "a read that never answered checks nothing: {names:?}"
    );
    assert!(
        took >= wait && took < wait + std::time::Duration::from_secs(10),
        "given up after its wait, not before it or long after: {took:?}"
    );
}

/// #s525: where the folder answers, the guard is what it was (#s254): a file the developer
/// downloads meanwhile passes, and a file named like the case's fails the case.
#[test]
fn the_downloads_guard_still_fails_a_save_where_the_folder_answers() {
    let dir = std::env::temp_dir().join(format!("cr-home-downloads-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.txt"), b"x").unwrap();
    let guard = harness::HomeDownloads::of(Some(dir.clone()), harness::DOWNLOADS_READ_WAIT);
    std::fs::write(dir.join("unrelated.pdf"), b"x").unwrap();
    guard.assert_gained_nothing_like("tour");
    std::fs::write(dir.join("tour.mp4"), b"x").unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        guard.assert_gained_nothing_like("tour")
    }));
    std::fs::remove_dir_all(&dir).unwrap();
    let panic = caught.expect_err("a save into the folder fails the case");
    let text = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(
        text.contains("tour.mp4"),
        "the failure names the file: {text}"
    );
}

/// #s658: the session filter the harness seeds (#202) still holds for the page a case opens after
/// the app's page saved its choices. Pairing used to write the seed under the app's page it had
/// just loaded, which held the default filter and writes all its choices back whenever it saves
/// one. So a save that landed after the seed (the one as the index arrives and the list picks a
/// session, on a loaded machine) put the default back, and the next page hid the case's idle
/// fixture: "No sessions in this filter". Here the save comes at once, on purpose: Expand all.
#[test]
#[ignore = "needs a local Chrome and a built agent-monitor"]
fn the_filter_seed_holds_after_the_page_pairing_leaves_saves() {
    use std::time::Duration;
    let _serial = harness::serial();
    let base = harness::base("filter-seed-save");
    let stores = harness::Stores::new(&base);
    let sid = "cccccccc-0000-4000-8000-000000000658";
    stores.claude_session(sid, &harness::long_session(2, harness::Shape::default()));
    let monitor = harness::Monitor::spawn(harness::Kind::V1, 3277, &base, Some(&stores), true);
    let (_browser, tab) = harness::chrome_tab();
    monitor.pair(&tab);
    harness::until(
        &tab,
        "!!document.getElementById('expandBtn')",
        "the app's list, with its Expand all",
        Duration::from_secs(30),
        "document.body.innerText.slice(0, 200)",
    );
    harness::eval(&tab, "document.getElementById('expandBtn').click(); 'ok'");
    let saved = harness::eval(
        &tab,
        "String(localStorage.getItem('am-prod-session-filter'))",
    );
    assert!(
        saved.as_str().is_some_and(|saved| saved.contains("idle")),
        "the save writes the seeded filter back: {saved}"
    );
    monitor.open(&tab, &format!("?session={sid}"));
    harness::until(
        &tab,
        "!!document.querySelector('#sessionList .tree-row.session')",
        "the idle fixture listed in the session list",
        Duration::from_secs(30),
        "JSON.stringify({ filter: localStorage.getItem('am-prod-session-filter'), list: (document.getElementById('sessionList') || {}).innerText })",
    );
}

/// #s658: the origin the filter seed is written in is a URL's scheme, host and port alone.
#[test]
fn a_urls_origin_drops_its_path_query_and_fragment() {
    for (url, origin) in [
        (
            "http://host.example:8080/?ui=app",
            "http://host.example:8080",
        ),
        (
            "http://host.example:8080?session=x",
            "http://host.example:8080",
        ),
        (
            "http://other.example:9090#turn-4",
            "http://other.example:9090",
        ),
        ("http://host.example:8080", "http://host.example:8080"),
    ] {
        assert_eq!(harness::origin_of(url), origin, "the origin of {url}");
    }
}

/// #s710: a case's Chrome runs without `--enable-automation`, so its page has its whole window.
/// For that flag Chrome draws an "is being controlled by automated test software" bar in a headless
/// window, which takes 56px of a 1400x900 window's page: measured on branded Google Chrome 158 and
/// Chrome for Testing 159 on a Mac, and on CI's Google Chrome 157 on Linux (813px without the flag,
/// 757px with it), while Chrome for Testing 151 draws none. So the Mac's cases had run at 813px and
/// CI's at 757px, and Chrome 159 on the Mac moved them to 757px. The harness drops the flag
/// ([`harness::IGNORED_DEFAULTS`]), and this case reads the case browser's own command line: the
/// flag is not there, whatever Chrome runs, where a page's height could not tell on a Chrome that
/// draws no bar. It also checks it read the right process: the keychain flags every launch carries.
#[test]
#[ignore = "needs a local Chrome"]
fn a_case_s_chrome_runs_without_the_automation_flag() {
    let _serial = harness::serial();
    let (browser, _tab) = harness::chrome_with_tab(&[]);
    let pid = browser.get_process_id().expect("the case browser's pid");
    let out = Command::new("ps")
        .args(["-ww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let argv = String::from_utf8_lossy(&out.stdout).to_string();
    let flags: Vec<&str> = argv.split_whitespace().collect();
    assert!(
        flags.contains(&"--use-mock-keychain") && flags.contains(&"--password-store=basic"),
        "ps read the case browser (pid {pid}), which carries the keychain flags: {argv}"
    );
    assert!(
        !flags.contains(&"--enable-automation"),
        "a case's Chrome runs without --enable-automation, whose bar takes 56px of the page: {argv}"
    );
}

/// #s842: a browser outlives a call that says nothing for longer than headless_chrome's own
/// `idle_browser_timeout`.
///
/// That timeout defaulted to 30 s (`process.rs:187`) and the suite never set it, and the one
/// value is TWO deadlines. The call itself is waited for under it (`transport/mod.rs:179`), so a
/// call that takes longer fails with `util::Timeout`'s "The event waited for never came" — which
/// is what this case sees without the fix, at 30.006 s. And the connection is held under it as
/// well: the transport loop does one `messages_rx.recv_timeout(idle_browser_timeout)` (`:252`)
/// and on the timeout BREAKS the loop, marks the connection closed and cancels every outstanding
/// call, with nothing to reopen it, so every call after that one answers "Unable to make method
/// calls because underlying connection is closed" — the error the suite's own reds carried. Both
/// with Chrome alive and well the whole time, which is why this case asserts the pid first.
///
/// What counts for either is silence FROM Chrome, so one slow call is enough: it neither answers
/// nor lets the page say anything else. That is how three cases failed on the Linux build box
/// (#s839), each with a symptom of its own — a Null reading, a renderer verdict of `(-1, -1)`
/// that reads as a #204 stall, a wait whose event never came — and the heaviest
/// measuring cases were the ones that went quiet long enough. A slow box makes it likelier, which
/// is why the Mac never showed it.
///
/// The case pins both halves: the long call answers, and the browser still answers afterwards.
#[test]
#[ignore]
fn a_browser_outlives_a_call_that_says_nothing_for_longer_than_the_crates_idle_timeout() {
    let _serial = harness::serial();
    let (browser, tab) = harness::chrome_tab();
    let pid = browser
        .get_process_id()
        .expect("the harness launched this Chrome, so it has a pid");

    // Quiet for comfortably longer than the 30 s default, and nothing else to say meanwhile.
    let started = std::time::Instant::now();
    let answer = harness::eval(
        &tab,
        "new Promise(function(done){ setTimeout(function(){ done(42); }, 35000); })",
    );
    let took = started.elapsed();

    assert!(
        harness::pid_is_alive(pid),
        "Chrome #{pid} is still running: the connection is what breaks, never the browser"
    );
    assert_eq!(
        answer.as_i64(),
        Some(42),
        "the call answers its own value after {took:?}, rather than being cut off by the \
         transport's idle timeout (a Null here is the harness saying the page could not be asked)"
    );
    assert_eq!(
        harness::eval(&tab, "1 + 1").as_i64(),
        Some(2),
        "and the browser answers the next call too: a connection the crate closed stays closed, \
         so every later reading in the case would be Null"
    );
}

/// #s842: [`harness::frame_then`] answers on a page that never paints a frame, where the shape
/// six cases used to write inline waits for ever.
///
/// Headless Chrome's frame production is lazy (#204), and a wait that bets on a frame is quiet
/// while it waits — long enough, and the crate closes the connection
/// ([`harness::IDLE_BROWSER_TIMEOUT`]) and the case fails somewhere else entirely. The page here
/// is that at its limit: `requestAnimationFrame` takes the callback and never calls it.
///
/// Both halves are in one case on purpose. The second shows the old shape still waiting after
/// 2 s on this very page, so the first is not merely asserting that something fast is fast.
#[test]
#[ignore]
fn a_frame_wait_answers_on_a_page_that_never_paints() {
    let _serial = harness::serial();
    let (_browser, tab) = harness::chrome_tab();
    harness::eval(
        &tab,
        "(function () { window.requestAnimationFrame = function () {}; return 1; })()",
    );

    let started = std::time::Instant::now();
    harness::frame_then(&tab, 50);
    let took = started.elapsed();
    // Both ends, because either alone passes for the wrong reason: the upper fails a helper that
    // waits on the frame (which never comes here) or on the crate's timeout, and the lower fails
    // one that waited for neither — a helper that answered at once would pass the upper bound
    // while asserting nothing about the clock. And both read FROM the constant rather than written
    // out (#s847, as its two-frame twin below has since #s846), so a change to the patience cannot
    // leave this case asserting an old number: at 900 ms and 3 s spelled out, it was also an
    // unwritten CEILING on the constant, since a patience over about 2.9 s would have failed here
    // for arithmetic rather than for anything about frames. The 50 ms this call adds after the
    // frame rides inside the margin.
    let patience = std::time::Duration::from_millis(harness::FRAME_PATIENCE);
    assert!(
        took >= patience.mul_f64(0.9) && took < patience * 3,
        "the wait answers on its wall clock ({patience:?}) rather than on the frame or at once: it \
         took {took:?}"
    );
    assert_eq!(
        harness::eval(&tab, "1 + 1").as_i64(),
        Some(2),
        "and it left the connection open, since the page spoke while it still could"
    );

    // The shape that was written inline, raced against 2 s on this same page.
    let old = harness::eval(
        &tab,
        "new Promise(function (done) { \
           new Promise(function (d) { requestAnimationFrame(function () { setTimeout(d, 50); }); }) \
             .then(function () { done('answered'); }); \
           setTimeout(function () { done('still waiting'); }, 2000); })",
    );
    assert_eq!(
        old.as_str(),
        Some("still waiting"),
        "the old shape waits for a frame that never comes — which is what made it quiet long \
         enough to lose the connection"
    );
}

/// #s846: [`harness::TWO_FRAMES`] answers on a page that never paints, as `frame_then` does.
///
/// The twin of the case above, for the wait that about 66 call sites use. Same page at the same limit:
/// `requestAnimationFrame` takes the callback and never calls it.
#[test]
#[ignore]
fn a_two_frame_wait_answers_on_a_page_that_never_paints() {
    let _serial = harness::serial();
    let (_browser, tab) = harness::chrome_tab();
    harness::eval(
        &tab,
        "(function () { window.requestAnimationFrame = function () {}; return 1; })()",
    );

    let started = std::time::Instant::now();
    let answered = harness::eval(&tab, harness::TWO_FRAMES);
    let took = started.elapsed();
    assert_eq!(
        answered.as_bool(),
        Some(true),
        "the wait answers, and answers the same `true` it answers with a frame"
    );
    // Both ends, and both read FROM the constant rather than written out, so a change to the
    // patience cannot leave this case asserting an old number: answering well before the clock
    // means it never waited, and not answering well after it means it is still betting on a
    // frame.
    let patience = std::time::Duration::from_millis(harness::TWO_FRAME_PATIENCE);
    assert!(
        took >= patience.mul_f64(0.9) && took < patience * 3,
        "it answers on its wall clock ({patience:?}) rather than on the frames or at once: it \
         took {took:?}"
    );
    assert_eq!(
        harness::eval(&tab, "1 + 1").as_i64(),
        Some(2),
        "and it left the connection open, since the page spoke while it still could"
    );

    // The shape the seven copies wrote, raced against 2 s on this same page.
    let old = harness::eval(
        &tab,
        "Promise.race([\
           new Promise(function (done) { requestAnimationFrame(function () { \
             requestAnimationFrame(function () { done('answered'); }); }); }), \
           new Promise(function (done) { setTimeout(function () { done('still waiting'); }, 2000); })])",
    );
    assert_eq!(
        old.as_str(),
        Some("still waiting"),
        "the old two-frame shape waits for frames that never come, which is what made the call \
         quiet long enough to lose the connection"
    );
}

/// #s846: bounding the two-frame wait did not turn it into a one-frame wait.
///
/// This is the half the bound could silently break, and the reason #s842 left `TWO_FRAMES` alone
/// rather than pointing it at `frame_then`: some cases need what only the SECOND frame can see, a
/// page that schedules its work from the first frame's observer deliveries (#321).
///
/// Measured without depending on how lazily the tab paints, which is what made #204 hard to see:
/// `requestAnimationFrame` is replaced by a queue this case flushes by hand, one frame at a time.
/// After the first frame the wait must still be pending; the second must settle it.
#[test]
#[ignore]
fn a_two_frame_wait_still_waits_for_the_second_frame() {
    let _serial = harness::serial();
    let (_browser, tab) = harness::chrome_tab();
    harness::eval(
        &tab,
        "(function () { window.__q = []; window.__frame = function () { var q = window.__q; \
           window.__q = []; q.forEach(function (fn) { fn(performance.now()); }); return q.length; }; \
           window.requestAnimationFrame = function (fn) { window.__q.push(fn); return window.__q.length; }; \
           return 1; })()",
    );
    harness::eval(
        &tab,
        &format!("(function () {{ window.__settled = false; window.__t0 = performance.now(); ({}).then(function () {{ window.__settled = true; }}); return 1; }})()", harness::TWO_FRAMES),
    );

    // One frame: it fires the outer callback, which asks for the second. Not settled.
    assert_eq!(
        harness::eval(&tab, "window.__frame()").as_i64(),
        Some(1),
        "the wait asked for its first frame"
    );
    // Only the frames are shimmed, not the clock, so this case is itself racing
    // `TWO_FRAME_PATIENCE` across two round-trips. It answers how long it took, so a box slow
    // enough to let the clock in says SO rather than blaming the wait: -1 is "not settled".
    let answered = harness::eval(
        &tab,
        "new Promise(function (r) { setTimeout(function () { \
           r(window.__settled ? Math.round(performance.now() - window.__t0) : -1); }, 0); })",
    )
    .as_i64()
    .unwrap_or(-2);
    let patience = harness::TWO_FRAME_PATIENCE as i64;
    assert_ne!(
        answered, -2,
        "the page did not answer whether it had settled"
    );
    // Settled, with one frame delivered by hand, has two possible causes a long way apart, and
    // the case must not report one as the other. The regression it exists to catch — a wait that
    // resolves from the FIRST frame — settles within this round-trip, in milliseconds. The clock
    // cannot answer before its own patience. So the elapsed time names the cause, with half the
    // patience as the divide; nothing legitimate lands in between.
    if answered >= 0 {
        assert!(
            answered >= patience / 2,
            "one frame is not enough: this wait settled after only {answered} ms with a single \
             frame delivered, so it resolves from the FIRST frame — a case needing what only the \
             second frame sees (#321) would read its page too early"
        );
        panic!(
            "inconclusive, and not a finding about the wait: it settled after {answered} ms, at \
             or past half the clock's {patience} ms, so the clock answered before a second frame \
             could be delivered by hand. The box was too loaded for this case to say anything."
        );
    }

    // The second frame settles it.
    assert_eq!(
        harness::eval(&tab, "window.__frame()").as_i64(),
        Some(1),
        "the first frame's callback asked for the second"
    );
    assert_eq!(
        harness::eval(
            &tab,
            "new Promise(function (r) { setTimeout(function () { r(window.__settled); }, 0); })"
        )
        .as_bool(),
        Some(true),
        "two frames answer it, so the bound did not cost the second frame"
    );
}

/// #s846: no wait in the crate resolves only from a frame, and every mention of the call is
/// accounted for.
///
/// Two assertions, because neither alone holds the claim.
///
/// The first counts every line of code that names the call, so ADDING one fails until whoever
/// added it has read this list and said which kind it is. As of #s846:
///
/// - waits, each racing a wall clock: `harness::frame_then` and [`harness::TWO_FRAMES`]; the
///   `frames()` helpers in `walk_the_whole_session`, the iOS-ride case and the held-scroll case;
///   the `still` reading; the settle in the code-block-foot case; and `files.rs`'s
///   `PANE_GLIDE_STEPS` (#s887), which lets two frames pass before it steps the paused glide, so
///   mdrev's size observer has run. (The two-frame step in the
///   tree-move helper is a wait too, but it interpolates `TWO_FRAMES` and so names the call
///   nowhere — it is not one of the lines counted below. Nor is `walk_the_whole_session`'s clock
///   the same number: it keeps its own second, both because its wait sits inside a per-step loop
///   of hundreds of steps where a wider one multiplies, and because the `await sleep(160)` right
///   after its `await frames()` absorbs an early resolution — the thin margin that makes one
///   second wrong elsewhere costs nothing there.)
///
/// The value itself is written out six times — [`harness::TWO_FRAMES`] and the five inline
/// waits — because a JS string cannot interpolate a Rust number. Only `TWO_FRAMES` is held to
/// [`harness::TWO_FRAME_PATIENCE`] by a test; the five are not, and a change to the constant
/// has to find them by hand.
/// - not waits, and none of them a call that can hang: `__record` (six frames, polled by
///   [`harness::until`], which has its own deadline), the `__s489` sampler (self-bounded, at
///   `20000`), `renderer_activity`'s `__cr_renderer` probe (Rust sleeps, then reads — and its
///   whole purpose is to see frames MISSING, so a clock in it would defeat it), `track_idle`'s
///   shim and `scenarios`' `__inFrame` shim, and `echo_shim`'s own `scrollTop` hook — the
///   case's, not the page's — whose installing `eval` returns at once and whose result is
///   polled through [`harness::until`];
/// - this file's own: the two pages that take the callback and never call it, the queue the
///   second-frame case flushes by hand, and the old shapes it races.
///
/// The second refuses the shape this task removed — two nested frames — wherever no bound sits
/// beside it. It is deliberately shape-specific, because a token scan cannot judge boundedness in
/// general: `still` in `browser_follow.rs` wrote a `setTimeout` on the same line as its frames and
/// was NOT bounded by it, since that timeout ran 250 ms BEFORE them and the resolution still came
/// only from the second frame. That was found measuring this guard's premise, and fixed with it.
///
/// What it does NOT catch, stated so nobody reads it for more than it is: the shapes are the two
/// `function` forms and the arrow form, so REWRITING an existing wait in a fourth spelling — or
/// putting a statement between the two calls — passes. Widening the needle to "two mentions of
/// the call nearby" was tried and rejected: it matches `__record`, which is not a wait, and a
/// guard with false positives gets edited away. The count is what covers the gap, since any
/// wait ADDED trips it whatever its spelling.
#[test]
fn no_wait_in_the_crate_resolves_only_from_a_frame() {
    // Every line of code naming the call, waits and non-waits alike (the doc above says which).
    const RAF_SITES: usize = 21;
    // Built from pieces: spelt out, these needles would match this very function, and a guard
    // that finds itself is a guard that passes for the wrong reason.
    let raf = concat!("request", "AnimationFrame");
    // Both brace forms: a script written inside `format!` doubles every JS brace, and a needle
    // that knew only one form would skip those sites in silence — `walk_the_whole_session`'s
    // among them.
    //
    // Whitespace-free, and compared against whitespace-free text, because the sites do not agree
    // on spacing: `function () {` in most, `function(){` in `still`. A needle that spelt one of
    // them passed `still` unbounded, which is how this was found — mutation-tested both ways.
    // The arrow form too: `rAF(() => rAF(r))` is the same wait, and the review of this guard got
    // that spelling past an earlier version of it.
    let nested = [
        format!("{raf}(function(){{{raf}("),
        format!("{raf}(function(){{{{{raf}("),
        format!("{raf}(()=>{raf}("),
    ];
    let crate_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<std::path::PathBuf> = ["tests", "tests/harness", "src", "examples"]
        .iter()
        .filter_map(|d| std::fs::read_dir(crate_root.join(d)).ok())
        .flatten()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .collect();
    files.sort();
    assert!(
        files.len() > 10,
        "the scan found the crate's sources: {files:?}"
    );

    let mut sites = 0;
    let mut amiss = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        sites += text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//") && l.contains(raf))
            .count();
        // The shape can straddle two source lines (a long JS string wrapped), so this reads the
        // file as one run of text with every space and continuation backslash taken out — the
        // backslash too, or a shape split across a `\`-continued string literal is not seen.
        let flat: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '\\')
            .collect();
        for shape in &nested {
            for (at, _) in flat.match_indices(shape.as_str()) {
                let from = at.saturating_sub(300);
                let to = (at + shape.len() + 300).min(flat.len());
                let near = &flat[from..to];
                if !near.contains("Promise.race") && !near.contains("setTimeout(go,") {
                    amiss.push(format!(
                        "{}: two nested frames with no clock beside them: …{}…",
                        file.display(),
                        &flat[at..(at + 120).min(flat.len())]
                    ));
                }
            }
        }
    }
    assert!(amiss.is_empty(), "{}", amiss.join("\n"));
    assert_eq!(
        sites, RAF_SITES,
        "the crate names the call where this guard's doc says it does, and nowhere else"
    );
}

/// #s846: the wall clock written into [`harness::TWO_FRAMES`] is [`harness::TWO_FRAME_PATIENCE`],
/// which is deliberately NOT [`harness::FRAME_PATIENCE`].
///
/// A JS string constant cannot interpolate a Rust number, so the value is written out there. This
/// is what stops the two drifting apart silently. That the two-frame clock is the LONGER one is
/// the const assertion above, which no run is needed to fail.
#[test]
fn the_two_frame_wait_is_bounded_by_the_frame_patience() {
    let patience = harness::TWO_FRAME_PATIENCE.to_string();
    assert!(
        harness::TWO_FRAMES.contains(&format!("setTimeout(go, {patience})")),
        "TWO_FRAMES races TWO_FRAME_PATIENCE ({patience} ms), and writes that number out: {}",
        harness::TWO_FRAMES
    );
}
