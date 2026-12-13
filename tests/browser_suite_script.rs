//! #s1046: `scripts/browser-suite.sh` fails a run whose filters match no case in any binary, and
//! otherwise passes and fails as before. The script runs as written from a scratch copy, with a
//! stand-in `cargo` first on PATH that builds nothing and prints, for each test binary, the result
//! line this test asks for: no browser, no build.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A scratch checkout holding only the script, and a `bin/` with the stand-in `cargo`.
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
    // Written aside, then copied into place by a child: an exec racing this process's own write
    // handle fails with ETXTBSY on Linux.
    let tmp = dir.join("cargo.tmp");
    std::fs::write(&tmp, stub).unwrap();
    let st = Command::new("cp")
        .arg(&tmp)
        .arg(dir.join("bin/cargo"))
        .status()
        .unwrap();
    assert!(st.success());
    let st = Command::new("chmod")
        .arg("+x")
        .arg(dir.join("bin/cargo"))
        .status()
        .unwrap();
    assert!(st.success());
    dir
}

fn run(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let path = format!(
        "{}:{}",
        dir.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut cmd = Command::new("bash");
    cmd.arg(dir.join("repo/scripts/browser-suite.sh"))
        .args(args)
        .env("PATH", path)
        .env_remove("MDREV_CHROME");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("bash scripts/browser-suite.sh")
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
