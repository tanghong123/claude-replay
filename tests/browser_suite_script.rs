//! #s1046: `scripts/browser-suite.sh` fails a run whose filters match no case in any binary, and
//! otherwise passes and fails as before. #s1320: a run in shares runs every share once, names each
//! failing case and fails when the shares were not handed the whole suite between them. #s1329 and
//! #s1333: a stopped run leaves nothing running, though a share's binary ends, or a cargo starts its
//! binary, as it is stopped. The script
//! runs as written from a scratch copy, with a stand-in `cargo` first on PATH that builds nothing
//! and prints, for each test binary, the result line this test asks for, and a stand-in
//! `scripts/browser-leg.sh` (the stopped run has the real one): no browser, no build.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The stand-in leg. Every call's arguments go to `$LEGS`. It says it was handed `$FAKE_HANDED`
/// (default 2) of `$FAKE_TOTAL` cases (default twice the count) and passes; the leg whose index is
/// `$FAKE_FAILS` fails a case, `c<index>` of `alpha`, leaving its root in the scratch folder as a
/// failed case does; the one in `$FAKE_SILENT` says nothing and exits 0.
const LEG: &str = r#"#!/bin/bash
echo "$*" >> "$LEGS"
scratch=""
if [ "$1" = --scratch ]; then scratch=$2; shift 2; fi
i=$1; n=$2
[ "${FAKE_SILENT:-}" = "$i" ] && exit 0
handed=${FAKE_HANDED:-2}
echo "browser-leg: leg $i of $n (from 0) runs $handed of ${FAKE_TOTAL:-$((2 * n))} cases"
echo "browser-leg: alpha is handed $handed"
if [ "${FAKE_FAILS:-}" = "$i" ]; then
  [ -z "$scratch" ] || mkdir "$scratch/cr-browser-follow-1-c$i"
  printf 'failures:\n\n---- c%s stdout ----\nit broke\n\nfailures:\n    c%s\n\n' "$i" "$i"
  echo "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
  echo "browser-leg: failed: alpha c$i" >&2
  echo "browser-leg: leg $i of $n failed in: alpha" >&2
  exit 1
fi
echo "test result: ok. $handed passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
echo "browser-leg: leg $i of $n passed"
"#;

/// A scratch checkout holding only the script and the stand-in leg, and a `bin/` with the
/// stand-in `cargo`.
fn rig(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("browser-suite-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo/scripts")).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/browser-suite.sh"),
        dir.join("repo/scripts/browser-suite.sh"),
    )
    .unwrap();
    // The stand-in: `build` and `--no-run` succeed; a binary's run prints the result line in
    // $FAKE_<binary> (default: a run that matched nothing) and exits with $FAKE_<binary>_EXIT.
    let stub = r#"#!/bin/bash
for a in "$@"; do case "$a" in build|--no-run) exit 0 ;; esac; done
b=""; prev=""
for a in "$@"; do [ "$prev" = "--test" ] && b="$a"; prev="$a"; done
line_var="FAKE_$b"; exit_var="FAKE_${b}_EXIT"
echo "running"
echo "${!line_var:-test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s}"
exit "${!exit_var:-0}"
"#;
    stand_in(&dir, "cargo", stub);
    // The suite runs the leg with `bash`, so it needs no mode, and no copy by a child.
    std::fs::write(dir.join("repo/scripts/browser-leg.sh"), LEG).unwrap();
    dir
}

/// `bin/<name>`, running `script`. Written aside, then copied into place by a child: an exec racing
/// this process's own write handle fails with ETXTBSY on Linux.
fn stand_in(dir: &Path, name: &str, script: &str) {
    let tmp = dir.join(format!("{name}.tmp"));
    std::fs::write(&tmp, script).unwrap();
    let file = dir.join("bin").join(name);
    for (cmd, args) in [
        ("cp", [tmp.as_path(), &file]),
        ("chmod", [Path::new("+x"), &file]),
    ] {
        assert!(Command::new(cmd).args(args).status().unwrap().success());
    }
}

/// The suite's script in `dir`, not started yet.
fn suite(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Command {
    let path = format!(
        "{}:{}",
        dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = Command::new("bash");
    cmd.arg(dir.join("repo/scripts/browser-suite.sh"))
        .args(args)
        .env("PATH", path)
        .env("LEGS", dir.join("legs"))
        .env_remove("MDREV_CHROME");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd
}

fn run(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    suite(dir, args, env)
        .output()
        .expect("bash scripts/browser-suite.sh")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

const RAN_TWO: &str =
    "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 300 filtered out; finished in 9.0s";
const FAILED_ONE: &str =
    "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 300 filtered out; finished in 9.0s";

#[test]
fn filters_that_match_no_case_in_any_binary_fail_the_run() {
    let dir = rig("none");
    let o = run(&dir, &["alpha", "beta", "--", "no_such_case"], &[]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(
        t.contains("no case matched the filters (no_such_case) in alpha beta"),
        "{t}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filters_that_match_in_one_binary_pass_though_another_matches_none() {
    let dir = rig("one");
    let o = run(
        &dir,
        &["alpha", "beta", "--", "some_case"],
        &[("FAKE_alpha", RAN_TWO)],
    );
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(!t.contains("no case matched"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_run_without_filters_is_not_held_to_running_a_case() {
    let dir = rig("nofilter");
    let o = run(&dir, &["alpha"], &[]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(!t.contains("no case matched"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failing_case_still_fails_the_run_and_is_not_called_unmatched() {
    let dir = rig("failed");
    let o = run(
        &dir,
        &["alpha", "--", "some_case"],
        &[("FAKE_alpha", FAILED_ONE), ("FAKE_alpha_EXIT", "101")],
    );
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(!t.contains("no case matched"), "{t}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The legs the stand-in was started as, one `[--scratch <dir>] <index> <count>` a line, sorted.
fn legs(dir: &Path) -> Vec<String> {
    let legs = std::fs::read_to_string(dir.join("legs")).unwrap_or_default();
    let mut legs: Vec<String> = legs.lines().map(str::to_owned).collect();
    legs.sort();
    legs
}

/// What a leg's arguments end with: its index and the count, after the scratch folder on Linux.
fn index_and_count(leg: &str) -> &str {
    match leg.strip_prefix("--scratch ") {
        Some(rest) => {
            let (scratch, rest) = rest
                .split_once(' ')
                .expect("--scratch <dir> <index> <count>");
            assert!(scratch.starts_with("/tmp/crbs-"), "{leg}");
            rest
        }
        None => leg,
    }
}

#[test]
fn a_run_in_shares_starts_every_share_once_and_passes_when_they_all_pass() {
    let dir = rig("shares");
    let o = run(&dir, &["--shares", "3"], &[]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    let all = legs(&dir);
    let mut started: Vec<&str> = all.iter().map(|l| index_and_count(l)).collect();
    started.sort();
    assert_eq!(started, ["0 3", "1 3", "2 3"], "{t}");
    for i in 0..3 {
        assert!(
            t.contains(&format!("share {i:>3} of 3  exit 0 in ")),
            "share {i}: {t}"
        );
    }
    assert_eq!(t.matches("  2 of 6 cases\n").count(), 3, "{t}");
    assert!(!t.contains("failed"), "{t}");
    if cfg!(target_os = "linux") {
        let scratch = legs(&dir)[0].split(' ').nth(1).unwrap().to_owned();
        assert!(
            !Path::new(&scratch).exists(),
            "the run's scratch {scratch} is left"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failing_case_in_a_share_is_named_and_fails_the_run() {
    let dir = rig("share-failed");
    let o = run(&dir, &["--shares", "3"], &[("FAKE_FAILS", "1")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("share   1 of 3  exit 1 in "), "{t}");
    assert!(t.contains("  failed:\n    alpha c1\n"), "{t}");
    assert!(
        t.contains("  browser-leg said:\n    browser-leg: leg 1 of 3 failed in: alpha\n"),
        "{t}"
    );
    assert!(
        t.contains("    it broke\n"),
        "the failed case's output: {t}"
    );
    assert_eq!(
        t.matches("    alpha c").count(),
        1,
        "only share 1 failed: {t}"
    );
    // On Linux the failed case's root is kept, as a binary's is.
    if cfg!(target_os = "linux") {
        let kept = dir.join("repo/target/browser-suite/kept/cr-browser-follow-1-c1");
        assert!(kept.is_dir(), "{t}");
        assert!(t.contains("the failed cases' scratch is in"), "{t}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shares_that_were_not_handed_every_case_between_them_fail_the_run() {
    let dir = rig("share-short");
    // Every share passes, but three shares of 2 are not a suite of 7.
    let o = run(&dir, &["--shares", "3"], &[("FAKE_TOTAL", "7")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(
        t.contains("the shares were handed 6 cases between them, and the suite has 7"),
        "{t}"
    );

    // A share that never said what it was handed fails the run though it exited 0.
    let o = run(&dir, &["--shares", "3"], &[("FAKE_SILENT", "2")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("share   2 of 3  exit 0 in "), "{t}");
    assert!(t.contains("no count of its cases"), "{t}");
    assert!(
        t.contains("the shares were handed 4 cases between them, and the suite has 6"),
        "{t}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shares_take_a_count_from_one_and_no_binary_filter_or_jobs() {
    let dir = rig("share-args");
    for args in [
        &["--shares", "3", "alpha"][..],
        &["--shares", "3", "--", "some_case"],
        &["--jobs", "2", "--shares", "3"],
        &["--shares", "3", "--jobs", "2"],
        &["--shares", "0"],
        &["--shares", "03"],
        &["--shares", "x"],
        &["--shares", "12345"],
        &["--shares"],
    ] {
        let o = run(&dir, args, &[]);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", text(&o));
        assert!(text(&o).contains("--shares"), "{args:?}: {}", text(&o));
    }
    assert!(legs(&dir).is_empty(), "a refused run started a leg");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What a stop is played on: the real leg, and a `cargo` that starts each binary as a child, as the
/// real one does. A cargo waits for `$RIG/may-start` before it starts its binary, and a binary stays
/// for half a minute unless `$RIG/may-end` lets `alpha`'s end. Each writes its pid. With `$DEAF` a cargo
/// misses the first SIGTERM, as a child its shell has only just forked does, and with `$DEAF` `starts` it
/// starts its binary then. Such a cargo ignores SIGPIPE: bash says on stderr that its `sleep` was ended,
/// and where the leg's `tee` was ended first, that would end the cargo before its trap ran. `ps` and
/// `pgrep`, what the script lists its processes with now and before, answer their call number
/// `$SLOW_CALL` late: they look, open `$SLOW_OPENS`, give what that lets go on a moment, and then say
/// what they saw. `$RIG/taken` names a `Stranger` and the run: `ps` says the stranger is the run's child,
/// of another start, at its first call or until the stranger was told to end (`$TAKEN`), as a process of
/// the run's would be whose number the stranger was given then.
fn stop_rig(name: &str) -> PathBuf {
    let dir = rig(name);
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/browser-leg.sh"),
        dir.join("repo/scripts/browser-leg.sh"),
    )
    .unwrap();
    let tests = dir.join("repo/claude-replay-browser-tests/tests");
    std::fs::create_dir_all(&tests).unwrap();
    for bin in ["alpha", "beta"] {
        std::fs::write(tests.join(format!("{bin}.rs")), "").unwrap();
    }
    std::fs::create_dir_all(dir.join("pids")).unwrap();
    // Two cases a binary, so that each of two legs has one of both.
    stand_in(
        &dir,
        "cargo",
        r#"#!/bin/bash
bin=--lib; prev=""; list=false; last=""
for a in "$@"; do
  case "$a" in build | --no-run) exit 0 ;; --list) list=true ;; esac
  [ "$prev" = --test ] && bin="$a"
  prev="$a"; last="$a"
done
if "$list"; then
  if [ "$bin" = --lib ]; then echo "0 tests, 0 benchmarks"; else printf 'a_case: test\nb_case: test\n\n2 tests, 0 benchmarks\n'; fi
  exit 0
fi
[ -z "${DEAF:-}" ] || trap '' PIPE
[ -z "${DEAF:-}" ] || trap 'trap - TERM; [ "$DEAF" != starts ] || : > "$RIG/may-start"' TERM
echo "$$" > "$RIG/pids/cargo-$bin-$last"
for ((i = 0; i < 300; i++)); do [ -e "$RIG/may-start" ] && break; sleep 0.1; done
binary "$bin" "$last"
echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
"#,
    );
    stand_in(
        &dir,
        "binary",
        r#"#!/bin/bash
echo "$$" > "$RIG/pids/$1-$2"
for ((i = 0; i < 300; i++)); do
  if [ "$1" = alpha ] && [ -e "$RIG/may-end" ]; then break; fi
  sleep 0.1
done
"#,
    );
    for tool in ["ps", "pgrep"] {
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|d| d.join(tool))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("no {tool} on PATH"));
        let slow = r#"#!/bin/bash
saw=$(REAL "$@")
status=$?
echo call >> "$RIG/calls"
calls=$(wc -l < "$RIG/calls")
if [ -e "$RIG/taken" ]; then
  not_yet=false
  case $TAKEN in first) [ "$calls" -gt 1 ] || not_yet=true ;; told) [ -e "$RIG/outer" ] || not_yet=true ;; esac
  read -r stranger run < "$RIG/taken"
  # Held no more, it has been told: it may take its time to write that down.
  if [ "$TAKEN ${0##*/}" = "told ps" ] && [ "$calls" -gt 1 ]; then
    for ((i = 0; i < 200; i++)); do
      case $(REAL -o stat= -p "$stranger") in T*) break ;; esac
      [ ! -e "$RIG/outer" ] || break
      sleep 0.1
    done
  fi
  if "$not_yet"; then
    saw=$(echo "$saw" | awk -v s="$stranger" -v r="$run" '$1 == s { $2 = r; if (NF > 2) $NF = 1999 } { print }')
  fi
fi
if [ "$calls" -eq "$SLOW_CALL" ]; then
  : > "$RIG/$SLOW_OPENS"
  sleep 1.5
fi
[ -z "$saw" ] || echo "$saw"
exit "$status"
"#;
        stand_in(&dir, tool, &slow.replace("REAL", real.to_str().unwrap()));
    }
    // It writes down who told it to end and who let it go on. Its child begins with it, or once it was told.
    stand_in(
        &dir,
        "stranger",
        r#"#!/bin/bash
child() { [ "$1" != "outer $TAKEN" ] || "$0" inner & }
trap 'echo TERM >> "$RIG/$1"; child "$1 told"' TERM
trap 'echo CONT >> "$RIG/$1"' CONT
child "$1 first"
echo "$$" > "$RIG/$1-pid"
for ((i = 0; i < 300; i++)); do sleep 0.1; done
"#,
    );
    dir
}

/// A process that is none of the run's, in a group of its own, with a child: `outer` and `inner`.
struct Stranger(std::process::Child);

impl Stranger {
    fn beside(dir: &Path, run: i32, taken: &str) -> Self {
        let it = Command::new(dir.join("bin/stranger"))
            .arg("outer")
            .env("RIG", dir)
            .env("TAKEN", taken)
            .process_group(0)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(Self)
            .unwrap();
        let started = std::time::Instant::now();
        for of in ["outer", "inner"] {
            while (of == "outer" || taken == "first") && Self::pid(dir, of).is_none() {
                assert!(started.elapsed().as_secs() < 30, "{of} never began");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        std::fs::write(dir.join("taken.new"), format!("{} {run}\n", it.0.id())).unwrap();
        std::fs::rename(dir.join("taken.new"), dir.join("taken")).unwrap();
        it
    }

    fn pid(dir: &Path, of: &str) -> Option<i32> {
        let pid = std::fs::read_to_string(dir.join(format!("{of}-pid"))).ok()?;
        pid.trim().parse().ok()
    }

    /// What reached `of`, and whether it runs: not ended, not held.
    fn reached(dir: &Path, of: &str) -> (String, bool) {
        let said = std::fs::read_to_string(dir.join(of)).unwrap_or_default();
        let pid = Self::pid(dir, of).unwrap_or_else(|| panic!("{of} never began"));
        let ps = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&ps.stdout).trim().to_owned();
        let runs = !state.is_empty() && !state.starts_with(['T', 'Z']);
        (said.split_whitespace().collect::<Vec<_>>().join(" "), runs)
    }
}

impl Drop for Stranger {
    fn drop(&mut self) {
        Stopped::signal(libc::SIGKILL, -i32::try_from(self.0.id()).unwrap());
        let _ = self.0.wait();
    }
}

/// A run of `stop_rig`'s in a process group of its own, `-<its pid>`, which ends whole however the test
/// ends: its legs, which write no pid, and one left held.
struct Stopped {
    dir: PathBuf,
    run: std::process::Child,
}

impl Stopped {
    /// Never by the `kill` command: procps before 4.0.5, which Ubuntu has, reads a group's `-12345` as
    /// `-1`, which is every process of the user's.
    fn signal(signal: i32, pid: i32) -> bool {
        assert!(!(-1..=1).contains(&pid), "{pid} is no process of a run's");
        // SAFETY: it takes two numbers and touches no memory of ours.
        unsafe { libc::kill(pid, signal) == 0 }
    }

    fn pid(&self) -> i32 {
        self.run.id().try_into().unwrap()
    }

    /// Who is there still: by name who wrote a pid, and whether anybody of the group is.
    fn alive(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.dir.join("pids"))
            .into_iter()
            .flatten();
        let named = files.flatten().filter_map(|f| {
            let pid = std::fs::read_to_string(f.path()).ok()?;
            let there = pid.trim().parse().is_ok_and(|pid| Self::signal(0, pid));
            there.then(|| f.file_name().to_string_lossy().into_owned())
        });
        let group = Self::signal(0, -self.pid()).then(|| "one of its group".to_owned());
        named.chain(group).collect()
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        Self::signal(libc::SIGKILL, -self.pid());
        let _ = self.run.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What one stop did: who is left running a moment after the script has ended, and whether the list
/// made the call that was to be late, which let something go on meanwhile.
struct Stop {
    left: Vec<String>,
    late: bool,
    /// Of a `Stranger` and its child, what reached them and whether they run.
    strangers: Vec<(String, bool)>,
}

/// Stops a run of `args` once each file of `begun` is there, the list's call number `slow_call` made
/// late (0: none).
fn a_stop(args: &[&str], begun: &[&str], opens: &str, slow_call: usize, deaf: &str) -> Stop {
    a_stop_beside(args, begun, opens, slow_call, deaf, "")
}

/// `a_stop` with a `Stranger` who is given the number of one of the run's processes (`taken`: after the
/// `first` look, or once it was `told` to end; empty: no stranger).
fn a_stop_beside(
    args: &[&str],
    begun: &[&str],
    opens: &str,
    slow_call: usize,
    deaf: &str,
    taken: &str,
) -> Stop {
    let name = format!("stop-{opens}-{deaf}{taken}-{}-{slow_call}", args.len());
    let dir = stop_rig(&name);
    if opens != "may-start" {
        std::fs::write(dir.join("may-start"), "").unwrap();
    }
    // To a file: a pipe is read to its end, which one left behind would keep from coming.
    let said = std::fs::File::create(dir.join("said")).unwrap();
    let run = suite(
        &dir,
        args,
        &[
            ("RIG", dir.to_str().unwrap()),
            ("SLOW_CALL", &slow_call.to_string()),
            ("SLOW_OPENS", opens),
            ("DEAF", deaf),
            ("TAKEN", taken),
        ],
    )
    .process_group(0)
    .stdout(said.try_clone().unwrap())
    .stderr(said)
    .spawn()
    .unwrap();
    let mut it = Stopped { dir, run };
    let started = std::time::Instant::now();
    let there = |it: &Stopped| {
        let is = |f: &&str| std::fs::read(it.dir.join("pids").join(f)).is_ok_and(|p| !p.is_empty());
        begun.iter().all(is)
    };
    while !there(&it) {
        let ended = it.run.try_wait().unwrap();
        assert!(
            ended.is_none() && started.elapsed().as_secs() < 60,
            "{name}: {begun:?} never began: {ended:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let stranger = (!taken.is_empty()).then(|| Stranger::beside(&it.dir, it.pid(), taken));
    assert!(Stopped::signal(libc::SIGTERM, it.pid()));
    let told = std::time::Instant::now();
    let status = loop {
        if let Some(status) = it.run.try_wait().unwrap() {
            break status;
        }
        let late = told.elapsed().as_secs() >= 60;
        assert!(!late, "{name}: it goes on a minute after it was told");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let t = std::fs::read_to_string(it.dir.join("said")).unwrap();
    assert_eq!(status.code(), Some(143), "{name}: {t}");
    assert!(t.contains("browser-suite: stopped"), "{name}: {t}");
    // Sent their signal, not yet gone: a second for that, where one left behind stays for thirty.
    let ended = std::time::Instant::now();
    while !it.alive().is_empty() && ended.elapsed().as_secs() < 3 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let strangers = stranger.iter().flat_map(|_| {
        // Either way it goes on last. Its trap runs once its `sleep 0.1` has ended, on a busy box later;
        // and what should not have reached them has half a second to.
        let ended = std::time::Instant::now();
        while !Stranger::reached(&it.dir, "outer").0.contains("CONT")
            && ended.elapsed().as_secs() < 20
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        ["outer", "inner"].map(|of| Stranger::reached(&it.dir, of))
    });
    Stop {
        strangers: strangers.collect(),
        left: it.alive(),
        late: it.dir.join(opens).exists(),
    }
}

/// `a_stop` with each of the list's first nine calls late in turn, side by side: more than the list makes
/// now, and as many as show what the one before it left. None may leave anything, and the list's first
/// look must have been one of the late ones: with no call late nothing goes on during the stop, and a
/// script that leaves a binary passes.
fn leaves_nothing(args: &[&str], begun: &[&str], opens: &str) {
    let stops: Vec<(usize, Stop)> = std::thread::scope(|s| {
        let runs: Vec<_> = (1..=9)
            .map(|n| (n, s.spawn(move || a_stop(args, begun, opens, n, ""))))
            .collect();
        runs.into_iter()
            .map(|(n, run)| (n, run.join().unwrap()))
            .collect()
    });
    let late: Vec<usize> = stops
        .iter()
        .filter(|(_, s)| s.late)
        .map(|(n, _)| *n)
        .collect();
    assert!(
        late.starts_with(&[1, 2]),
        "the list was never late: {late:?}"
    );
    let left: Vec<(usize, &Vec<String>)> = stops
        .iter()
        .filter(|(_, s)| !s.left.is_empty())
        .map(|(n, s)| (*n, &s.left))
        .collect();
    assert!(
        left.is_empty(),
        "left by the late call: {left:?}, of the late calls {late:?}"
    );
}

/// #s1329: the list a stop makes takes seconds on a busy box, and a leg whose binary ended meanwhile
/// started the next one, which was not on the list and ran on after the suite had stopped.
#[test]
fn a_stopped_run_leaves_no_binary_that_began_while_it_was_being_stopped() {
    let begun = ["alpha-a_case", "alpha-b_case"];
    leaves_nothing(&["--shares", "2"], &begun, "may-end");
}

/// #s1333: a cargo that was on the list before it had started its binary was ended, and the binary it
/// started meanwhile was on no list and ran on.
#[test]
fn a_stopped_run_leaves_no_binary_whose_cargo_was_slow_to_start_it() {
    let begun = ["cargo-alpha-a_case", "cargo-alpha-b_case"];
    leaves_nothing(&["--shares", "2"], &begun, "may-start");
}

/// The same of a run that goes binary by binary, which has no leg between.
#[test]
fn a_stopped_run_binary_by_binary_leaves_none_whose_cargo_was_slow_to_start_it() {
    let begun = ["cargo-alpha-known_red", "cargo-beta-known_red"];
    leaves_nothing(&["--jobs", "2", "alpha", "beta"], &begun, "may-start");
}

/// Who misses the first signal is sent another: a leg's child missed it when it came as the leg had only
/// just forked it, and went on to run its cargo (seen in a loop of its own, on macOS's bash 3.2). The
/// binary such a cargo starts then is found by looking again.
#[test]
fn a_stopped_run_ends_who_missed_the_first_signal() {
    for (args, begun) in [
        (
            &["--shares", "2"][..],
            ["cargo-alpha-a_case", "cargo-alpha-b_case"],
        ),
        (
            &["--jobs", "2", "alpha", "beta"],
            ["cargo-alpha-known_red", "cargo-beta-known_red"],
        ),
    ] {
        for deaf in ["stays", "starts"] {
            let stop = a_stop(args, &begun, "may-start", 0, deaf);
            assert!(
                stop.left.is_empty(),
                "{args:?}, {deaf}: left {:?}",
                stop.left
            );
            assert_eq!(stop.late, deaf == "starts", "{args:?}, {deaf}");
        }
    }
}

/// #s1333: a Mac hands out some 2,500 process numbers a second and begins again at 100,000, so one that
/// ended during a stop is another program's soon after, and its children are not the run's. Taken before
/// it was held, the stranger is held for a look and goes on; taken once told, nothing more reaches it.
#[test]
fn a_stopped_run_lets_go_whoever_was_given_the_number_of_one_that_ended() {
    let begun = ["cargo-alpha-a_case", "cargo-alpha-b_case"];
    // A cargo that stays keeps the stop looking until it has told everyone again.
    for (taken, outer) in [("first", "CONT"), ("told", "TERM CONT")] {
        let stop = a_stop_beside(&["--shares", "2"], &begun, "may-start", 0, "stays", taken);
        let want = [(outer.to_owned(), true), (String::new(), true)];
        assert_eq!(stop.strangers, want, "{taken}: a stranger and its child");
        assert!(stop.left.is_empty(), "{taken}: left {:?}", stop.left);
    }
}

/// On Linux, where the landing runs it, the whole suite runs in 16 shares unless the run names a
/// binary, a filter or `--jobs`; those run binary by binary, as before.
#[cfg(target_os = "linux")]
#[test]
fn on_linux_a_run_that_names_nothing_runs_in_sixteen_shares() {
    let dir = rig("share-default");
    let o = run(&dir, &[], &[]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    let mut started: Vec<String> = legs(&dir)
        .iter()
        .map(|l| index_and_count(l).to_owned())
        .collect();
    started.sort_by_key(|l| l.split(' ').next().unwrap().parse::<u32>().unwrap());
    let want: Vec<String> = (0..16).map(|i| format!("{i} 16")).collect();
    assert_eq!(started, want, "{t}");

    std::fs::remove_file(dir.join("legs")).unwrap();
    // A run that names no binary runs every file's.
    let tests = dir.join("repo/claude-replay-browser-tests/tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(tests.join("alpha.rs"), "").unwrap();
    for args in [&["alpha"][..], &["--", "some_case"], &["--jobs", "2"]] {
        let o = run(&dir, args, &[("FAKE_alpha", RAN_TWO)]);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o));
        assert!(legs(&dir).is_empty(), "{args:?} started a leg");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
