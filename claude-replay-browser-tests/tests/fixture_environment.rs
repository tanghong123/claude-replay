//! What the crate's own machinery must keep doing, asserted here rather than in a case about the
//! pages: the monitor subprocess must not inherit real configuration or store overrides; a case
//! leaves no scratch behind unless it failed; a browser that will not answer is given up on and
//! killed, and one a runner left behind is reaped; every browser sets the idle timeout; no case
//! writes a monitor's port into an address, and no two cases ask for one port; every case with a
//! macOS half is listed for the Mac;
//! the port holder and the stranded-monitor reaper read what they claim to; a downloads read
//! that never answers is given up; and no wait in the crate resolves only from a frame (#s842,
//! #s846), whose two clocks the harness itself holds apart.
mod harness;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// What the port scan finds (#s1074): every port a case asks for a monitor on, and every port
/// argument it could not follow.
struct PortScan {
    /// Each port, with each case that asks for it and where that case's number is written.
    keys: BTreeMap<u32, BTreeSet<(String, String)>>,
    /// A port the scan cannot follow to a number, or to a port chosen at run time.
    unread: Vec<String>,
    /// The functions that take a port.
    takes_a_port: BTreeSet<String>,
}

/// The functions that take a port but start no monitor on it: the harness's probes of a port, and
/// a fetch from a monitor already running.
const NO_MONITOR: [&str; 8] = [
    "port_is_free",
    "port_holder",
    "reap_stranded_monitor",
    "stranded_monitors",
    "names_port",
    "configure_monitor_environment",
    "loopback_get",
    "await_serving",
];

/// A function of the suite: its file, its name, for each parameter its port (the parameter's name,
/// and whether it is a pair) or `None`, its body's braces, and whether it is a case.
struct Fun {
    file: usize,
    name: String,
    ports: Vec<Option<(String, bool)>>,
    body: (usize, usize),
    test: bool,
}

/// What an expression gives as a port, in the function around it.
enum Res {
    /// A number, with the line it is written on.
    Number(u32, usize),
    /// A port the function was itself given (each parameter and its part), plus an offset.
    Forward(Vec<(usize, usize)>, u32),
    /// A port chosen at run time, or a struct's field, which is read where the struct is written.
    NoKey,
    /// What the scan cannot follow, and its line.
    Unread(String, usize),
}

/// How a function bound a name before a point in it.
enum Binder {
    /// `let name = …`: where its value starts.
    Let(usize),
    /// `for (…, name, …) in [table]`: the table's `[`, and which cell is the name.
    Table(usize, usize),
    /// `let Struct { …, name, … } = …`: a field, read where the struct is written.
    Destructured,
}

/// A file's code with its comments taken out and every string's and char's text emptied, so that
/// neither a doc comment's number nor a page script's brace reads as code; each byte keeps its line.
fn code_of(text: &str) -> (String, Vec<usize>) {
    let b = text.as_bytes();
    let (mut out, mut lines) = (Vec::with_capacity(b.len()), Vec::with_capacity(b.len()));
    let (mut i, mut line) = (0, 1);
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    while i < b.len() {
        let rest = &b[i..];
        if rest.starts_with(b"//") {
            i += rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len());
            continue;
        }
        if rest.starts_with(b"/*") {
            let mut depth = 0;
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    (depth, i) = (depth + 1, i + 2);
                } else if b[i..].starts_with(b"*/") {
                    (depth, i) = (depth - 1, i + 2);
                    if depth == 0 {
                        break;
                    }
                } else {
                    line += usize::from(b[i] == b'\n');
                    i += 1;
                }
            }
            continue;
        }
        // A raw string (`r"…"`, `r#"…"#`, `br"…"`), a string, or a char: its length here.
        let raw = (i == 0 || !word(b[i - 1]))
            .then(|| {
                let r = usize::from(rest.starts_with(b"br"));
                let hashes = rest[(r + 1).min(rest.len())..]
                    .iter()
                    .take_while(|&&c| c == b'#')
                    .count();
                (rest.get(r) == Some(&b'r') && rest.get(r + 1 + hashes) == Some(&b'"'))
                    .then_some((r + 2 + hashes, hashes))
            })
            .flatten();
        let literal = if let Some((start, hashes)) = raw {
            let close: Vec<u8> = std::iter::once(b'"')
                .chain(std::iter::repeat_n(b'#', hashes))
                .collect();
            let end = rest[start..]
                .windows(close.len())
                .position(|w| w == close.as_slice())
                .expect("a raw string closes");
            Some((b'"', start + end + close.len()))
        } else if rest[0] == b'"' {
            let mut j = 1;
            while rest[j] != b'"' {
                j += 1 + usize::from(rest[j] == b'\\');
            }
            Some((b'"', j + 1))
        } else if rest[0] == b'\'' && rest.get(1) == Some(&b'\\') {
            let end = rest[3..].iter().position(|&c| c == b'\'');
            Some((b'\'', 3 + end.expect("a char closes") + 1))
        } else if rest[0] == b'\'' {
            // One char, closed right after it; otherwise a lifetime.
            let len = text[i + 1..].chars().next().map_or(1, char::len_utf8);
            (rest.get(1 + len) == Some(&b'\'')).then_some((b'\'', 2 + len))
        } else {
            None
        };
        if let Some((quote, len)) = literal {
            out.extend([quote, quote]);
            lines.extend([line, line]);
            line += rest[..len].iter().filter(|&&c| c == b'\n').count();
            i += len;
            continue;
        }
        out.push(b[i]);
        lines.push(line);
        line += usize::from(b[i] == b'\n');
        i += 1;
    }
    (String::from_utf8(out).expect("code is text"), lines)
}

/// The bracket that closes the one at `at`.
fn close_of(code: &[u8], at: usize) -> usize {
    let mut depth = 0;
    for (i, &c) in code.iter().enumerate().skip(at) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    code.len()
}

/// `code[lo..hi]` trimmed, as a range.
fn trimmed(code: &str, lo: usize, hi: usize) -> (usize, usize) {
    let part = &code[lo..hi];
    let s = lo + part.len() - part.trim_start().len();
    (s, s + part.trim().len())
}

/// The comma-separated parts of `code[lo..hi]`, trimmed, as ranges; `angles` nests `<…>` too, as
/// a parameter's type does.
fn split_top(code: &str, lo: usize, hi: usize, angles: bool) -> Vec<(usize, usize)> {
    let b = code.as_bytes();
    let (mut parts, mut depth, mut start) = (Vec::new(), 0, lo);
    for i in lo..=hi {
        match if i < hi { b[i] } else { b',' } {
            b'(' | b'[' | b'{' => depth += 1,
            b'<' if angles => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'>' if angles && b[i - 1] != b'-' => depth -= 1,
            b',' if depth == 0 => {
                let (s, e) = trimmed(code, start, i);
                if s < e {
                    parts.push((s, e));
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    parts
}

/// The end of the expression starting at `at`: the first of `stops` outside its brackets, or the
/// bracket that closes the one it sits in. An `=` or a `|` stops it only alone: one in `==`, `!=`,
/// `<=`, `>=`, `=>` or `||` is part of the expression.
fn expression_end(code: &[u8], at: usize, stops: &[u8]) -> usize {
    let alone = |i: usize| {
        let (before, after) = (i.checked_sub(1).map(|p| code[p]), code.get(i + 1));
        match code[i] {
            b'=' => {
                !matches!(after, Some(b'=' | b'>'))
                    && !matches!(before, Some(b'=' | b'!' | b'<' | b'>'))
            }
            b'|' => after != Some(&b'|') && before != Some(b'|'),
            _ => true,
        }
    };
    let mut depth = 0;
    let mut i = at;
    while i < code.len() && !(depth == 0 && stops.contains(&code[i]) && alone(i)) {
        match code[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' if depth == 0 => break,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    i
}

struct Patterns {
    signature: Regex,
    call: Regex,
    field: Regex,
    a_type: Regex,
    plain: Regex,
    branch: Regex,
    pair: Regex,
    slot: Regex,
    runtime: Regex,
    word: Regex,
    table: Regex,
    implemented: Regex,
}

struct Suite<'a> {
    names: &'a [(String, String)],
    code: Vec<(String, Vec<usize>)>,
    funs: Vec<Fun>,
    by_file: Vec<Vec<usize>>,
    /// Each file's own functions, by name.
    local: HashMap<(usize, String), usize>,
    /// The harness's functions that take a port, by name.
    harness: HashMap<String, usize>,
    /// What a call's path may name to reach the harness: its modules and its types.
    harness_paths: BTreeSet<String>,
    /// Every call, by file and name.
    callers: HashMap<(usize, String), Vec<usize>>,
    re: Patterns,
}

impl Suite<'_> {
    /// The innermost function whose body holds `at`.
    fn enclosing(&self, file: usize, at: usize) -> Option<usize> {
        self.by_file[file]
            .iter()
            .rev()
            .copied()
            .find(|&k| self.funs[k].body.0 < at && at < self.funs[k].body.1)
    }

    /// The function a call reaches: by a path to the harness, or by a bare name (the file's own,
    /// else the harness's); a path to anything else (`std::thread::spawn`) reaches none of them.
    fn callee(&self, file: usize, path: &str, name: &str) -> Option<usize> {
        let last = path
            .trim_end_matches("::")
            .rsplit("::")
            .next()
            .unwrap_or("");
        let local = self.local.get(&(file, name.to_string())).copied();
        let harness = self.harness.get(name).copied();
        match last {
            "" | "Self" | "super" | "crate" => local.or(harness),
            _ if self.harness_paths.contains(last) => harness,
            _ => None,
        }
        .filter(|&k| self.funs[k].ports.iter().any(Option::is_some))
    }

    /// The cases that reach a function: itself if it is a case, else every case that calls it, in
    /// its own file or, for the harness's, in any file whose own functions do not take the name.
    fn cases(&self, k: Option<usize>, file: usize, path: &[usize]) -> BTreeSet<String> {
        let Some(k) = k else {
            return BTreeSet::from([self.names[file].0.clone()]);
        };
        let f = &self.funs[k];
        if f.test {
            return BTreeSet::from([f.name.clone()]);
        }
        let path = [path, &[k]].concat();
        let in_harness = self.names[f.file].0.starts_with("harness/");
        let mut out = BTreeSet::new();
        for from in 0..self.names.len() {
            let own = self.local.contains_key(&(from, f.name.clone()));
            if from != f.file && !(in_harness && !own) {
                continue;
            }
            for &at in self
                .callers
                .get(&(from, f.name.clone()))
                .into_iter()
                .flatten()
            {
                if let Some(c) = self.enclosing(from, at).filter(|c| !path.contains(c)) {
                    out.extend(self.cases(Some(c), from, &path));
                }
            }
        }
        if out.is_empty() {
            out.insert(f.name.clone());
        }
        out
    }

    /// A port the function `k` was itself given, maybe one half of a pair, maybe `+ k`.
    fn slot(&self, k: Option<usize>, expr: &str) -> Option<(Vec<(usize, usize)>, u32)> {
        let c = self.re.slot.captures(expr)?;
        let offset = c.get(3).map_or(0, |m| m.as_str().parse().unwrap());
        let (p, pair) = self.funs[k?]
            .ports
            .iter()
            .enumerate()
            .find_map(|(p, port)| {
                port.as_ref()
                    .filter(|(n, _)| *n == c[1])
                    .map(|(_, pair)| (p, *pair))
            })?;
        match (pair, c.get(2)) {
            (true, Some(part)) => Some((vec![(p, part.as_str().parse().unwrap())], offset)),
            (true, None) => Some((vec![(p, 0), (p, 1)], offset)),
            (false, None) => Some((vec![(p, 0)], offset)),
            (false, Some(_)) => None,
        }
    }

    /// What the expression `code[s..e]` gives as a port, in the function `k`.
    fn resolve(
        &self,
        file: usize,
        k: Option<usize>,
        (s, e): (usize, usize),
        depth: usize,
    ) -> Vec<Res> {
        let (text, lines) = &self.code[file];
        let expr = &text[s..e];
        let unread = || vec![Res::Unread(expr.to_string(), lines[s])];
        if depth > 4 {
            return unread();
        }
        if let Some(c) = self.re.plain.captures(expr) {
            return c[1]
                .parse()
                .map_or_else(|_| unread(), |n| vec![Res::Number(n, lines[s])]);
        }
        if self.re.branch.is_match(expr) {
            let arms = self.arms(file, s, e);
            if arms.is_empty() {
                return unread();
            }
            return arms
                .into_iter()
                .flat_map(|arm| self.resolve(file, k, arm, depth + 1))
                .collect();
        }
        // A name bound again before here is that binding, not the port the function was given.
        if let Some(c) = self.re.slot.captures(expr) {
            if let Some(k) = k.filter(|&k| self.binder(file, k, &c[1], s).is_some()) {
                if c.get(2).is_some() {
                    return unread();
                }
                let offset: u32 = c.get(3).map_or(0, |m| m.as_str().parse().unwrap());
                return self
                    .binding(file, Some(k), &c[1], s, depth)
                    .into_iter()
                    .map(|r| match r {
                        // A 0 is no port, plus anything.
                        Res::Number(n, line) if n != 0 => Res::Number(n + offset, line),
                        Res::Forward(from, o) => Res::Forward(from, o + offset),
                        // A field read where its struct is written, or a run-time port, has no
                        // number to add `+ k` to: the port it gives is no other's to count.
                        Res::NoKey if offset != 0 => Res::Unread(expr.to_string(), lines[s]),
                        other => other,
                    })
                    .collect();
            }
        }
        if let Some((from, offset)) = self.slot(k, expr) {
            return vec![Res::Forward(from, offset)];
        }
        if self.re.runtime.is_match(expr) {
            return vec![Res::NoKey];
        }
        if self.re.word.is_match(expr) {
            return self.binding(file, k, expr, s, depth);
        }
        unread()
    }

    /// The value of each arm of the `if` or `match` at `code[s..e]`, or none when the expression
    /// does not end with its last arm's `}`: one cut short (`if a { 1 } else if let Some(p)`) or
    /// one that goes on (`if a { 1 } else { 2 } + 3200`).
    fn arms(&self, file: usize, s: usize, e: usize) -> Vec<(usize, usize)> {
        let text = &self.code[file].0;
        let b = text.as_bytes();
        let matching = text[s..e].starts_with("match");
        let mut out = Vec::new();
        let mut last = None;
        let mut i = s;
        while i < e {
            if b[i] == b'{' {
                last = Some(close_of(b, i));
            }
            match b[i] {
                b'(' | b'[' => i = close_of(b, i),
                b'{' if matching => {
                    let close = close_of(b, i);
                    for (a, z) in split_top(text, i + 1, close, false) {
                        let (vs, ve) = text[a..z]
                            .find("=>")
                            .map_or((a, z), |k| trimmed(text, a + k + 2, z));
                        let block = text[vs..ve].starts_with('{') && text[vs..ve].ends_with('}');
                        out.push(if block {
                            trimmed(text, vs + 1, ve - 1)
                        } else {
                            (vs, ve)
                        });
                    }
                    i = close;
                }
                b'{' => {
                    let close = close_of(b, i);
                    out.push(trimmed(text, i + 1, close));
                    i = close;
                }
                _ => {}
            }
            i += 1;
        }
        if last.map(|close| close + 1) != Some(e) {
            return Vec::new();
        }
        out
    }

    /// Where `name` is bound before `at` in the function `k`, by the nearest of: a `let` whose
    /// value has ended by then (so `let port = port + 1;` reads the `port` it was given), a `for`
    /// over a table whose table has, and a struct destructured. Nearest by the text, not by scope:
    /// a `let` in a block that has closed would stand in for the binding outside it, a shape no
    /// case writes.
    fn binder(&self, file: usize, k: usize, name: &str, at: usize) -> Option<Binder> {
        let text = &self.code[file].0;
        let b = text.as_bytes();
        let (lo, _) = self.funs[k].body;
        let body = &text[lo..at];
        let escaped = regex::escape(name);
        let assign = Regex::new(&format!(r"\blet (?:mut )?{escaped}(?:: u16)? = ")).unwrap();
        let by_let = assign
            .find_iter(body)
            .filter(|m| expression_end(b, lo + m.end(), b";") < at)
            .last()
            .map(|m| (lo + m.start(), Binder::Let(lo + m.end())));
        let by_table = self
            .re
            .table
            .captures_iter(body)
            .filter_map(|c| {
                let i = c[1].split(',').map(str::trim).position(|n| n == name)?;
                let whole = c.get(0).unwrap();
                let open = lo + whole.end() - 1;
                (close_of(b, open) < at).then_some((lo + whole.start(), Binder::Table(open, i)))
            })
            .last();
        let destructured =
            Regex::new(&format!(r"\blet \w+ \{{[^}}]*\b{escaped}\b[^}}]*\}} = ")).unwrap();
        let by_struct = destructured
            .find_iter(body)
            .last()
            .map(|m| (lo + m.start(), Binder::Destructured));
        [by_let, by_table, by_struct]
            .into_iter()
            .flatten()
            .max_by_key(|(start, _)| *start)
            .map(|(_, binder)| binder)
    }

    /// What `name` is bound to before `at` in the function `k` (see `binder`).
    fn binding(
        &self,
        file: usize,
        k: Option<usize>,
        name: &str,
        at: usize,
        depth: usize,
    ) -> Vec<Res> {
        let (text, lines) = &self.code[file];
        let unread = || vec![Res::Unread(name.to_string(), lines[at])];
        let Some(k) = k else {
            return unread();
        };
        match self.binder(file, k, name, at) {
            Some(Binder::Let(value)) => {
                let end = expression_end(text.as_bytes(), value, b";");
                self.resolve(file, Some(k), trimmed(text, value, end), depth + 1)
            }
            Some(Binder::Table(open, i)) => {
                let mut out = Vec::new();
                for (s, e) in split_top(text, open + 1, close_of(text.as_bytes(), open), false) {
                    let cells = (text[s..e].starts_with('(') && text[s..e].ends_with(')'))
                        .then(|| split_top(text, s + 1, e - 1, false));
                    match cells.as_deref().and_then(|cells| cells.get(i)) {
                        Some(&cell) => out.extend(self.resolve(file, Some(k), cell, depth + 1)),
                        None => out.push(Res::Unread(text[s..e].to_string(), lines[s])),
                    }
                }
                out
            }
            Some(Binder::Destructured) => vec![Res::NoKey],
            None => unread(),
        }
    }
}

type Edges = HashMap<(usize, usize, usize), Vec<(u32, usize, usize, usize)>>;

/// The offsets a port given to a function's parameter reaches, through the calls it is passed on to.
fn reach(
    edges: &Edges,
    at: (usize, usize, usize),
    path: &[(usize, usize, usize)],
) -> BTreeSet<u32> {
    let mut out = BTreeSet::from([0]);
    if path.contains(&at) {
        return out;
    }
    let path = [path, &[at]].concat();
    for &(offset, callee, p, part) in edges.get(&at).into_iter().flatten() {
        out.extend(
            reach(edges, (callee, p, part), &path)
                .into_iter()
                .map(|r| r + offset),
        );
    }
    out
}

/// The port scan (#s1074): every port the cases ask for a monitor on, read from their code. A
/// function takes a port when a parameter is a `u16` or a `(u16, u16)`, so a new helper needs no
/// entry here. Each port argument of a call to one is followed to what it is: a number (or every
/// arm of an `if` or a `match` that ends with its last arm, each followed in turn); a name the
/// function around the call bound before it, by the nearest `let` or `for` over a table, else a
/// port that function was itself given (passed on, with any `+ k`); a field of a struct it
/// destructured, which is read where the struct is written (`port: 3347`, followed the same way);
/// or a port chosen at run time, as the whole argument (`….port`, `kernel_port(…)`). Anything
/// else, a missing argument and a `+ k` on a field or a run-time port too, is reported unread.
/// One form is not followed: a struct's port field written in shorthand (`Sheet { port }`). A number counts against
/// the cases that reach where it is written: the case it sits in, or every case that calls the
/// helper it sits in. `files` are a test file's name, under `tests/`, and its text; the harness's
/// are under `harness/`.
fn port_scan(files: &[(String, String)]) -> PortScan {
    let re = Patterns {
        signature: Regex::new(r"\bfn (\w+)\s*(?:<[^(]*>)?\s*\(").unwrap(),
        call: Regex::new(r"((?:\w+::)*)(\w+)\s*\(").unwrap(),
        field: Regex::new(r"\b((?:\w+_)?ports?): ").unwrap(),
        a_type: Regex::new(r"^(?:u16|\(\s*u16\s*,\s*u16\s*\)|[A-Z]\w*<.*>)$").unwrap(),
        plain: Regex::new(r"^(\d+)(?:_?u16)?$").unwrap(),
        branch: Regex::new(r"^(?:if|match)\b").unwrap(),
        pair: Regex::new(r"^\(\s*(\d+)\s*,\s*(\d+)\s*\)$").unwrap(),
        slot: Regex::new(r"^(\w+)(?:\.([01]))?(?:\s*\+\s*(\d+))?$").unwrap(),
        runtime: Regex::new(r#"^[\w.()"]*\.port(?:\(\))?$|^kernel_port\([^;]*\)$"#).unwrap(),
        word: Regex::new(r"^\w+$").unwrap(),
        table: Regex::new(r"\bfor \(([\w, ]+)\) in \[").unwrap(),
        implemented: Regex::new(r"\bimpl(?:<[^>]*>)?\s+(?:[\w:]+(?:<[^>]*>)?\s+for\s+)?(\w+)")
            .unwrap(),
    };
    let code: Vec<(String, Vec<usize>)> = files.iter().map(|(_, text)| code_of(text)).collect();
    let in_harness = |file: usize| files[file].0.starts_with("harness/");
    let mut funs = Vec::new();
    let mut harness_paths = BTreeSet::from(["harness".to_string()]);
    for (file, (text, _)) in code.iter().enumerate() {
        let b = text.as_bytes();
        if in_harness(file) {
            let stem = files[file]
                .0
                .trim_start_matches("harness/")
                .trim_end_matches(".rs");
            harness_paths.insert(stem.to_string());
            harness_paths.extend(re.implemented.captures_iter(text).map(|c| c[1].to_string()));
        }
        for c in re.signature.captures_iter(text) {
            let whole = c.get(0).unwrap();
            let open = whole.end() - 1;
            let close = close_of(b, open);
            let ports = split_top(text, open + 1, close, true)
                .into_iter()
                .map(|(s, e)| {
                    let (name, ty) = text[s..e].split_once(':')?;
                    let pair = match ty.split_whitespace().collect::<String>().as_str() {
                        "u16" => false,
                        "(u16,u16)" => true,
                        _ => return None,
                    };
                    Some((name.trim().trim_start_matches("mut ").to_string(), pair))
                })
                .collect();
            // The body: the first `{` past the signature outside brackets, unless a `;` ends it.
            let (mut i, mut depth) = (close + 1, 0);
            while i < b.len() && !(depth == 0 && matches!(b[i], b'{' | b';')) {
                match b[i] {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            if i == b.len() || b[i] == b';' {
                continue;
            }
            let prior = text[..whole.start()].rfind(['}', ';']).unwrap_or(0);
            funs.push(Fun {
                file,
                name: c[1].to_string(),
                ports,
                body: (i, close_of(b, i)),
                test: text[prior..whole.start()].contains("#[test]"),
            });
        }
    }
    let mut local = HashMap::new();
    let mut harness = HashMap::new();
    let mut by_file = vec![Vec::new(); files.len()];
    for (k, f) in funs.iter().enumerate() {
        local.entry((f.file, f.name.clone())).or_insert(k);
        if in_harness(f.file) && f.ports.iter().any(Option::is_some) {
            harness.entry(f.name.clone()).or_insert(k);
        }
        by_file[f.file].push(k);
    }
    let takes_a_port = funs
        .iter()
        .filter(|f| f.ports.iter().any(Option::is_some))
        .map(|f| f.name.clone())
        .collect();
    let mut suite = Suite {
        names: files,
        code,
        funs,
        by_file,
        local,
        harness,
        harness_paths,
        callers: HashMap::new(),
        re,
    };
    // Every call, by file and name, and each call of a function that takes a port.
    let mut port_calls = Vec::new();
    for (file, (text, _)) in suite.code.iter().enumerate() {
        let b = text.as_bytes();
        for c in suite.re.call.captures_iter(text) {
            let at = c.get(0).unwrap().start();
            let before = at.checked_sub(1).map(|p| b[p]);
            if before.is_some_and(|p| p.is_ascii_alphanumeric() || p == b'_' || p == b'.')
                || text[..at].ends_with("fn ")
            {
                continue;
            }
            let name = c[2].to_string();
            suite
                .callers
                .entry((file, name.clone()))
                .or_default()
                .push(at);
            if let Some(k) = suite.callee(file, &c[1], &name) {
                if !NO_MONITOR.contains(&name.as_str()) {
                    port_calls.push((file, at, c.get(0).unwrap().end() - 1, k));
                }
            }
        }
    }
    let (mut seeds, mut edges, mut unread) = (Vec::new(), Edges::new(), Vec::new());
    for &(file, at, open, callee) in &port_calls {
        let (text, lines) = &suite.code[file];
        let outer = suite.enclosing(file, at);
        let cases = suite.cases(outer, file, &[]);
        let args = split_top(text, open + 1, close_of(text.as_bytes(), open), false);
        let site = |line: usize| format!("{}:{line}", files[file].0);
        for (p, port) in suite.funs[callee].ports.iter().enumerate() {
            let Some((_, pair)) = port else {
                continue;
            };
            let name = &suite.funs[callee].name;
            let Some(&(s, e)) = args.get(p) else {
                unread.push(format!(
                    "{}: {name}(…) has no argument {p}",
                    site(lines[at])
                ));
                continue;
            };
            let arg = &text[s..e];
            let found = if *pair {
                if let Some(c) = suite.re.pair.captures(arg) {
                    vec![
                        (Res::Number(c[1].parse().unwrap(), lines[s]), 0),
                        (Res::Number(c[2].parse().unwrap(), lines[s]), 1),
                    ]
                } else {
                    let rebound = suite.re.slot.captures(arg).is_some_and(|c| {
                        outer.is_some_and(|o| suite.binder(file, o, &c[1], s).is_some())
                    });
                    match suite.slot(outer, arg).filter(|_| !rebound) {
                        Some((from, offset)) if from.len() == 2 => {
                            vec![(Res::Forward(from, offset), 0)]
                        }
                        _ => vec![(Res::Unread(arg.to_string(), lines[s]), 0)],
                    }
                }
            } else {
                suite
                    .resolve(file, outer, (s, e), 0)
                    .into_iter()
                    .map(|r| (r, 0))
                    .collect()
            };
            for (res, part) in found {
                match (res, outer) {
                    (Res::Number(n, line), _) => {
                        seeds.push((n, site(line), (callee, p, part), cases.clone()));
                    }
                    (Res::Forward(from, offset), Some(o)) => {
                        let to: &[usize] = if *pair { &[0, 1] } else { &[0] };
                        if from.len() != to.len() {
                            unread.push(format!("{}: {name}(… {arg} …)", site(lines[s])));
                        }
                        for ((fp, fpart), &part) in from.into_iter().zip(to) {
                            edges
                                .entry((o, fp, fpart))
                                .or_default()
                                .push((offset, callee, p, part));
                        }
                    }
                    (Res::NoKey, _) => {}
                    (Res::Unread(what, line), _) => {
                        unread.push(format!("{}: {name}(… {what} …)", site(line)));
                    }
                    (Res::Forward(..), None) => unreachable!("a forward needs a function"),
                }
            }
        }
    }
    // A struct's port field, written with its value: `port: 3347`. A type (`port: u16`) is none.
    for (file, (text, lines)) in suite.code.iter().enumerate() {
        let b = text.as_bytes();
        for c in suite.re.field.captures_iter(text) {
            let m = c.get(0).unwrap();
            if m.start() > 0 && b[m.start() - 1] == b'.' {
                continue;
            }
            let end = expression_end(b, m.end(), b",;=|");
            let value = trimmed(text, m.end(), end);
            if suite.re.a_type.is_match(&text[value.0..value.1]) {
                continue;
            }
            let k = suite.enclosing(file, m.start());
            let cases = suite.cases(k, file, &[]);
            for res in suite.resolve(file, k, value, 0) {
                match res {
                    Res::Number(n, line) => seeds.push((
                        n,
                        format!("{}:{line}", files[file].0),
                        (usize::MAX, 0, 0),
                        cases.clone(),
                    )),
                    Res::NoKey | Res::Forward(_, 0) => {}
                    Res::Forward(..) | Res::Unread(..) => unread.push(format!(
                        "{}:{}: {} … {}",
                        files[file].0,
                        lines[m.start()],
                        &c[1],
                        &text[value.0..value.1]
                    )),
                }
            }
        }
    }
    let mut keys: BTreeMap<u32, BTreeSet<(String, String)>> = BTreeMap::new();
    for (n, site, at, cases) in seeds.into_iter().filter(|s| s.0 != 0) {
        for offset in reach(&edges, at, &[]) {
            for case in &cases {
                keys.entry(n + offset)
                    .or_default()
                    .insert((case.clone(), site.clone()));
            }
        }
    }
    PortScan {
        keys,
        unread,
        takes_a_port,
    }
}

/// The suite's test files, by their name under `tests/`, with their text.
fn suite_files() -> Vec<(String, String)> {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files: Vec<(String, String)> = std::fs::read_dir(&tests)
        .unwrap()
        .chain(std::fs::read_dir(tests.join("harness")).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .map(|p| {
            let name = p
                .strip_prefix(&tests)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    files.sort();
    files
}

/// #s1074: each case asks for a monitor on a port of its own. The harness serves a case's monitor
/// on another port when its own is held (#s495), so a shared one fails nothing, but the suite's
/// binaries run at once on the build box, and each port asked for twice moves a case off its own.
/// So a port is written in the case that asks for it, or in a helper only one case reaches: a
/// helper that chooses among several (`if mobile { … } else { … }`) is read as giving each of them
/// to every case that calls it, because the scan cannot tell which case takes which branch. A plain
/// test, not `#[ignore]`d: CI's `cargo test --all` runs it.
#[test]
fn no_two_cases_ask_for_the_same_monitor_port() {
    let scan = port_scan(&suite_files());
    for name in NO_MONITOR {
        assert!(
            scan.takes_a_port.contains(name),
            "{name} is listed as taking a port it starts no monitor on, and no function of that \
             name takes one: take it off the list"
        );
    }
    assert!(
        scan.unread.is_empty(),
        "the port scan cannot follow these ports to a number: write the number in the call, or \
         pass on a port the function was given:\n{}",
        scan.unread.join("\n")
    );
    let shared: Vec<String> = scan
        .keys
        .iter()
        .filter(|(_, at)| {
            at.iter()
                .map(|(case, _)| case)
                .collect::<BTreeSet<_>>()
                .len()
                > 1
        })
        .map(|(port, at)| {
            let at: Vec<String> = at
                .iter()
                .map(|(case, site)| format!("{case} at {site}"))
                .collect();
            format!("{port}: {}", at.join(", "))
        })
        .collect();
    assert!(
        shared.is_empty(),
        "two cases ask for the same monitor port; give each a port no case names:\n{}",
        shared.join("\n")
    );
    // What the scan must find, or it reads nothing and holds nothing: 717 ports on 2026-12-15, and
    // 649 on the tree before, where 65 were shared.
    assert!(
        scan.keys.len() >= 500,
        "the port scan found {} ports: it has stopped reading the cases' calls",
        scan.keys.len()
    );
}

/// The scan's own reading, over a small suite of its own: each way a case gives a port, each way a
/// helper passes one on, what is not a port, and what it cannot follow.
#[test]
fn the_port_scan_reads_each_way_a_case_gives_a_port() {
    let harness = r#"
impl Monitor {
    pub fn spawn(kind: Kind, port: u16, base: &Path) -> Monitor {
        Self::spawn_at(kind, port, port)
    }
    fn spawn_at(kind: Kind, key: u16, port: u16) -> Monitor {
        todo!()
    }
}
pub fn port_is_free(port: u16) -> bool {
    true
}
pub fn harness_world() -> Monitor {
    Monitor::spawn(Kind::V1, 64030, &base())
}
"#;
    let cases = r#"
/// 64090, in a doc comment, is no port.
struct Sheet {
    name: &'static str,
    port: u16,
}
fn open(surface: Surface, fx: &Fixture, port: u16) -> Opened {
    open_with(surface, fx, port, "")
}
fn open_with(surface: Surface, fx: &Fixture, port: u16, extra: &str) -> Opened {
    let m = Monitor::spawn(Kind::V1, port, &fx.base);
    todo!()
}
fn both(fx: &Fixture, port: u16) {
    open(Surface::Classic, fx, port);
    open(Surface::AppShell, fx, port + 1);
}
fn pair(name: &str, ports: (u16, u16)) {
    open(Surface::AppShell, &fx(name), ports.0);
    open(Surface::AppShell, &fx(name), ports.1);
}
fn shared_helper() {
    let m = harness::Monitor::spawn(Kind::V1, 64020, &base());
}
fn sheet(case: Sheet) {
    let Sheet { name, port } = case;
    open(Surface::AppShell, &fx(name), port);
}
fn hook(app_port: u16) {
    let port = if classic() { 0 } else { app_port };
    open(Surface::AppShell, &fx("hook"), port);
}
fn shifted(port: u16) {
    let port = port + 1;
    open(Surface::AppShell, &fx("shifted"), port);
}
fn widened(port: u16) {
    let port = if wide() { port } else { port + 2 };
    open(Surface::AppShell, &fx("widened"), port);
}
fn fixed(port: u16) {
    let port = 64054;
    open(Surface::AppShell, &fx("fixed"), port);
}
fn sheet_next(case: Sheet) {
    let Sheet { name, port } = case;
    open(Surface::AppShell, &fx(name), port + 1);
}
#[test]
fn case_a() {
    let page = open(Surface::AppShell, &fx("a"), 64001);
    let script = "open(Surface::AppShell, &fx, 64091) { '{'";
    let size = Some((1280, 900));
    let brace = '{';
    std::thread::spawn(move || page);
}
#[test]
#[ignore = "a case"]
fn case_b() {
    both(&fx("b"), 64002);
}
#[test]
fn case_c() {
    pair(
        "c",
        (64004, 64005),
    );
}
#[test]
fn case_d() {
    for (surface, port) in [(Surface::Classic, 0), (Surface::AppShell, 64006)] {
        open(surface, &fx("d"), port);
    }
    let port = m.port;
}
#[test]
fn case_e() {
    let port = if phone() { 64007 } else { 64008 };
    open_with(Surface::AppShell, &fx("e"), port, "");
}
#[test]
fn case_f() {
    let held = bind();
    let port = held.local_addr().unwrap().port();
    open(Surface::AppShell, &fx("f"), port);
    open(Surface::AppShell, &fx("f"), m.port);
    port_is_free(64092);
}
#[test]
fn case_g() {
    shared_helper();
    sheet(Sheet { name: "g", port: 64009 });
    sheet(Sheet { name: "g", port: 64010_u16 });
}
#[test]
fn case_h() {
    shared_helper();
    open(Surface::AppShell, &fx("h"), choose());
    let port = if wide() { 64011 } else { pick() };
    open(Surface::AppShell, &fx("h"), port);
    open(Surface::AppShell, &fx("h"));
    sheet(Sheet { name: "h", port: pick() });
}
#[test]
fn case_i() {
    hook(64012);
    let port: u16 = 64013;
    open(Surface::AppShell, &fx("i"), port);
    harness_world();
}
#[test]
fn case_k() {
    shifted(64043);
    widened(64040);
    let port = match size() {
        Size::Wide => 64045,
        Size::Narrow if tall() => 64046,
        _ => {
            64047
        }
    };
    open(Surface::AppShell, &fx("k"), port);
    let port = if a() == b() { 64048 } else if c() != d() { 64049 } else { 64050 };
    open(Surface::AppShell, &fx("k"), port);
    open(Surface::AppShell, &fx("k"), pick(m.port) + 64051);
    fixed(64055);
    let port = if classic() { 0 } else { 64056 };
    open(Surface::AppShell, &fx("k"), port + 1);
    let port = if wide() { 64058 } else { 64059 } + 1;
    open(Surface::AppShell, &fx("k"), port);
    sheet(Sheet { name: "k", port: if phone() == true { 64014 } else { 64015 } });
    sheet(Sheet { name: "k", port: if a | b { 64052 } else { 64053 } });
    sheet(Sheet { name: "k", port: if a() { 64060 } else if let Some(p) = q { p } else { 64061 } });
}
"#;
    let other = r#"
#[test]
fn case_j() {
    harness_world();
}
"#;
    let scan = port_scan(&[
        ("cases.rs".to_string(), cases.to_string()),
        ("harness/mod.rs".to_string(), harness.to_string()),
        ("other.rs".to_string(), other.to_string()),
    ]);
    let line =
        |text: &str, needle: &str| text.lines().position(|l| l.contains(needle)).unwrap() + 1;
    let at = |case: &str, needle: &str| {
        (
            case.to_string(),
            format!("cases.rs:{}", line(cases, needle)),
        )
    };
    let in_harness = |case: &str| {
        (
            case.to_string(),
            format!("harness/mod.rs:{}", line(harness, "64030")),
        )
    };
    let expected: BTreeMap<u32, BTreeSet<(String, String)>> = [
        (64001, vec![at("case_a", "64001")]),
        (64002, vec![at("case_b", "64002")]),
        (64003, vec![at("case_b", "64002")]),
        (64004, vec![at("case_c", "(64004, 64005)")]),
        (64005, vec![at("case_c", "(64004, 64005)")]),
        (64006, vec![at("case_d", "64006")]),
        (64007, vec![at("case_e", "64007")]),
        (64008, vec![at("case_e", "64007")]),
        (64009, vec![at("case_g", "port: 64009")]),
        (64010, vec![at("case_g", "port: 64010")]),
        (64011, vec![at("case_h", "64011")]),
        (64012, vec![at("case_i", "64012")]),
        (64013, vec![at("case_i", "64013")]),
        (64014, vec![at("case_k", "64014")]),
        (64015, vec![at("case_k", "64014")]),
        (64020, vec![at("case_g", "64020"), at("case_h", "64020")]),
        (64030, vec![in_harness("case_i"), in_harness("case_j")]),
        // A port the helper was given, bound again before it is passed on: `port + 1`, and each
        // arm of an `if` that holds it.
        (64040, vec![at("case_k", "64040")]),
        (64042, vec![at("case_k", "64040")]),
        (64043, vec![at("case_k", "64043")]),
        (64044, vec![at("case_k", "64043")]),
        (64045, vec![at("case_k", "64045")]),
        (64046, vec![at("case_k", "64046")]),
        (64047, vec![at("case_k", "64047")]),
        (64048, vec![at("case_k", "64048")]),
        (64049, vec![at("case_k", "64048")]),
        (64050, vec![at("case_k", "64048")]),
        // A parameter set to a number of the helper's own; and a 0 arm plus `+ 1` is still none.
        (64054, vec![at("case_k", "let port = 64054")]),
        (64055, vec![at("case_k", "64055")]),
        (64057, vec![at("case_k", "64056")]),
    ]
    .into_iter()
    .map(|(port, at)| (port, at.into_iter().collect()))
    .collect();
    assert_eq!(scan.keys, expected);
    let unread = |needle: &str, what: &str| format!("cases.rs:{}: {what}", line(cases, needle));
    assert_eq!(
        scan.unread,
        vec![
            unread("&fx(name), port + 1", "open(… port + 1 …)"),
            unread("choose()", "open(… choose() …)"),
            unread("pick() }", "open(… pick() …)"),
            unread("&fx(\"h\"));", "open(…) has no argument 2"),
            unread("pick(m.port)", "open(… pick(m.port) + 64051 …)"),
            unread("64058", "open(… if wide() { 64058 } else { 64059 } + 1 …)",),
            unread("port: pick()", "port … pick()"),
            unread("if a | b", "port … if a"),
            unread("64060", "port … if a() { 64060 } else if let Some(p)"),
        ]
    );
    assert!(scan.takes_a_port.contains("port_is_free"));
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

/// A wait that gives up says what its diagnostic held, an object as well as a string (#s1305): an
/// object came back as null, so a case that failed once in a whole suite left "seen: null" and
/// nothing to go on.
#[test]
#[ignore = "needs a local Chrome"]
fn a_wait_that_gives_up_says_what_an_object_diagnostic_held() {
    let _serial = harness::serial();
    let (_browser, tab) = harness::chrome_tab();
    let said = |diag: &str| {
        let gave_up = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let bound = std::time::Duration::from_millis(300);
            harness::until(&tab, "false", "what never comes", bound, diag)
        }))
        .expect_err("a wait on `false` gives up");
        *gave_up
            .downcast::<String>()
            .expect("until panics with a formatted message")
    };
    for (diag, wants) in [
        (
            "({ row: 7, err: 'gone' })",
            r#"seen: {"err":"gone","row":7}"#,
        ),
        ("'row 7'", r#"seen: "row 7""#),
        ("document.querySelector('#nowhere')", "seen: null"),
    ] {
        let message = said(diag);
        assert!(
            message.contains(wants),
            "a wait given {diag} says {wants}: {message}"
        );
    }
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
///   [`harness::until`], which has its own deadline) and `scenarios`' `__grow` (#s1345: where a row
///   stands at each of six frames, polled the same way) and `__s1361` (a flick's glide, read at
///   every frame it draws, polled the same way: a frame not drawn is a pause the case refuses), the
///   `__s489` sampler (self-bounded, at `20000`), `renderer_activity`'s `__cr_renderer` probe (Rust
///   sleeps, then reads — and its whole purpose is to see frames MISSING, so a clock in it would
///   defeat it), `track_idle`'s
///   shim and `scenarios`' `__inFrame` shim, `echo_shim`'s own `scrollTop` hook — the
///   case's, not the page's — whose installing `eval` returns at once and whose result is
///   polled through [`harness::until`], and `webkit_wheel_up`'s driver (#s1131), which steps a
///   wheel one frame at a time in the page, leaves its rows in `__s1131` and is polled the same
///   way: its frames are the measurement, so a clock in them would step on a frame not drawn, and
///   `__s1351`'s glide, which steps a finger and reads one row a frame, `__put_right`'s (#s1369), which
///   does the same as a row out of view grows between two reports, `__s1364`'s frames after a
///   column's change, for the same reason and polled the same way, `__s1379`'s glide, which steps a
///   finger while the column changes, polled the same way, `__touched`'s two
///   touches a frame apart (#s1359), polled the same way: a touch not made is a case refused; and
///   `__third`'s scroll two frames after a touch (#s1394), polled the same way, its frames counted to
///   say in which one the page heard it; and `__s1432`'s frames of a step under a narrowing column (and `__s1440`'s, of a follower's),
///   read once each is drawn and polled the same way, as what each one left bare is the measurement;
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
    const RAF_SITES: usize = 36;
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
