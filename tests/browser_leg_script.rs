//! #s1171: `scripts/browser-leg.sh` splits the browser suite over CI's legs. Together the legs run
//! every case once and no `known_red` one, and a leg that cannot show it ran its share fails. The
//! script runs as written from a scratch copy, with a stand-in `cargo` first on PATH that lists
//! and "runs" the cases this test gives it, choosing them as libtest does: no browser, no build.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The stand-in. A binary's cases are the lines of `$RIG/cases/<binary>`, sorted; one marked
/// ` plain` is not `#[ignore]`d. What a run runs is appended to `$RIG/ran`, and every call's
/// arguments to `$RIG/args`. `$NO_BUILD` fails the build; `$LIST_FAILS`, `$LIST_CUT`, `$RUNS_SHORT`
/// and `$CASE_FAILS` name the binary that does so. Under `$CASE_FAILS` the binary's first case
/// fails, listed as libtest lists it; `$NO_LIST` leaves the list out.
const CARGO: &str = r#"#!/bin/bash
echo "$*" >> "$RIG/args"
bin=""; prev=""; no_run=false
while [ "$#" -gt 0 ] && [ "$1" != -- ]; do
  case "$1" in --lib) bin=--lib ;; --no-run) no_run=true ;; esac
  [ "$prev" = --test ] && bin="$1"
  prev="$1"; shift
done
if "$no_run"; then echo build >> "$RIG/calls"; exit "${NO_BUILD:-0}"; fi
shift
ignored=false; exact=false; list=false; skips=(); filters=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --ignored) ignored=true ;; --exact) exact=true ;; --list) list=true ;;
    --skip) shift; skips+=("$1") ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) filters+=("$1") ;;
  esac
  shift
done
matches() {
  if "$exact"; then [ "$1" = "$2" ]; else case "$1" in *"$2"*) true ;; *) false ;; esac; fi
}
chosen=()
while read -r name kind; do
  if "$ignored" && [ "$kind" = plain ]; then continue; fi
  take=true
  if [ "${#filters[@]}" -gt 0 ]; then
    take=false
    for f in "${filters[@]}"; do if matches "$name" "$f"; then take=true; fi; done
  fi
  if [ "${#skips[@]}" -gt 0 ]; then
    for s in "${skips[@]}"; do if matches "$name" "$s"; then take=false; fi; done
  fi
  if "$take"; then chosen+=("$name"); fi
done < "$RIG/cases/$bin"
n=${#chosen[@]}
if "$list"; then
  for ((i = 0; i < n; i++)); do echo "${chosen[i]}: test"; done
  [ "${LIST_CUT:-}" = "$bin" ] && exit 0
  [ "$n" -eq 0 ] || echo
  echo "$n tests, 0 benchmarks"
  # A listing that looks whole: only its exit status tells that it failed.
  if [ "${LIST_FAILS:-}" = "$bin" ]; then echo "error: why it failed" >&2; exit 101; fi
  exit 0
fi
[ "${RUNS_SHORT:-}" = "$bin" ] && n=$((n - 1))
for ((i = 0; i < n; i++)); do echo "$bin ${chosen[i]}" >> "$RIG/ran"; done
if [ "${CASE_FAILS:-}" = "$bin" ]; then
  if [ -z "${NO_LIST:-}" ]; then
    printf 'failures:\n\n---- %s stdout ----\n' "${chosen[0]}"
  fi
  echo "a failed case's output holds a line like this one:"
  echo "test result: ok. 99 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
  if [ -z "${NO_LIST:-}" ]; then
    printf '\nfailures:\n    %s\n\n' "${chosen[0]}"
  fi
  echo "test result: FAILED. $((n - 1)) passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
  exit 101
fi
echo "test result: ok. $n passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
"#;

/// Five binaries: one with many cases, and four with one or two, so slices taken binary by binary
/// would be uneven. `twin` names a case in two of them.
const SUITE: &[(&str, &[&str])] = &[
    ("--lib", &[]),
    (
        "alpha",
        &[
            "a01",
            "a02",
            "a03",
            "a04",
            "a05",
            "a06",
            "a07",
            "a08",
            "a09",
            "a10",
            "a11",
            "a12",
            "a13",
            "a14",
            "a15",
            "a16",
            "a17",
            "known_red_7_and_more",
            "pure plain",
            "the_known_red_9",
            "twin",
        ],
    ),
    ("beta", &["b1"]),
    ("delta", &["only plain"]),
    ("gamma", &["mine::g1", "twin"]),
    ("omega", &["z1"]),
];

/// The gate's cases of [`SUITE`], as `<binary> <case>`, sorted.
fn suite() -> Vec<String> {
    let mut all: Vec<String> = SUITE
        .iter()
        .flat_map(|(bin, cases)| cases.iter().map(move |c| (bin, c)))
        .filter(|(_, c)| !c.contains("known_red") && !c.ends_with(" plain"))
        .map(|(bin, c)| format!("{bin} {c}"))
        .collect();
    all.sort();
    assert_eq!(all.len(), 22);
    all
}

struct Rig(PathBuf);

impl Rig {
    fn new(name: &str) -> Rig {
        Rig::with(name, SUITE)
    }

    fn with(name: &str, suite: &[(&str, &[&str])]) -> Rig {
        let dir = std::env::temp_dir().join(format!("browser-leg-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let tests = dir.join("repo/claude-replay-browser-tests/tests");
        for d in [
            &tests,
            &dir.join("repo/scripts"),
            &dir.join("bin"),
            &dir.join("cases"),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/browser-leg.sh"),
            dir.join("repo/scripts/browser-leg.sh"),
        )
        .unwrap();
        for (bin, cases) in suite {
            if *bin != "--lib" {
                std::fs::write(tests.join(format!("{bin}.rs")), "").unwrap();
            }
            let lines: String = cases.iter().map(|c| format!("{c}\n")).collect();
            std::fs::write(dir.join("cases").join(bin), lines).unwrap();
        }
        // Written aside, then copied into place by a child: an exec racing this process's own
        // write handle fails with ETXTBSY on Linux.
        let tmp = dir.join("cargo.tmp");
        std::fs::write(&tmp, CARGO).unwrap();
        for (cmd, args) in [
            ("cp", vec![tmp.as_path(), &dir.join("bin/cargo")]),
            ("chmod", vec![Path::new("+x"), &dir.join("bin/cargo")]),
        ] {
            assert!(Command::new(cmd).args(args).status().unwrap().success());
        }
        Rig(dir)
    }

    fn leg(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = format!(
            "{}:{}",
            self.0.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Command::new("bash")
            .arg(self.0.join("repo/scripts/browser-leg.sh"))
            .args(args)
            .env("PATH", path)
            .env("RIG", &self.0)
            .envs(env.iter().copied())
            .output()
            .expect("bash scripts/browser-leg.sh")
    }

    /// What `--list` gives leg `index` of `count`.
    fn share(&self, index: usize, count: usize) -> Vec<String> {
        let o = self.leg(&["--list", &index.to_string(), &count.to_string()], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        let out = String::from_utf8(o.stdout).unwrap();
        out.lines().map(str::to_owned).collect()
    }

    /// Every case the stand-in ran so far, in the order it ran them.
    fn ran(&self) -> Vec<String> {
        let ran = std::fs::read_to_string(self.0.join("ran")).unwrap_or_default();
        ran.lines().map(str::to_owned).collect()
    }

    /// The arguments of every call to the stand-in so far, one call a line.
    fn calls(&self) -> Vec<String> {
        let args = std::fs::read_to_string(self.0.join("args")).unwrap_or_default();
        args.lines().map(str::to_owned).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn the_shares_are_the_whole_suite_once_and_even() {
    let rig = Rig::new("shares");
    // 40: more legs than cases, so some have none.
    for count in [1, 3, 8, 40] {
        let shares: Vec<Vec<String>> = (0..count).map(|i| rig.share(i, count)).collect();
        let sizes: Vec<usize> = shares.iter().map(Vec::len).collect();
        assert!(
            sizes.iter().max().unwrap() - sizes.iter().min().unwrap() <= 1,
            "{count} legs of {sizes:?} cases"
        );
        let mut all = shares.concat();
        all.sort();
        assert_eq!(all, suite(), "{count} legs");
    }
    assert!(rig.ran().is_empty(), "--list ran a case");
}

#[test]
fn the_legs_together_run_every_case_once() {
    let rig = Rig::new("runs");
    for index in ["0", "1", "2", "3", "4", "5", "6", "7"] {
        let before = rig.ran().len();
        let o = rig.leg(&[index, "8"], &[]);
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        let mut ran = rig.ran().split_off(before);
        ran.sort();
        assert_eq!(ran, rig.share(index.parse().unwrap(), 8), "leg {index}");
    }
    let mut ran = rig.ran();
    ran.sort();
    assert_eq!(ran, suite());
}

#[test]
fn a_binary_that_runs_fewer_cases_than_it_was_handed_fails_the_leg() {
    let rig = Rig::new("short");
    let o = rig.leg(&["0", "1"], &[("RUNS_SHORT", "alpha")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("alpha was handed 18 cases and ran 17"), "{t}");
    assert_eq!(rig.ran().len(), 21, "the other binaries still run: {t}");
}

#[test]
fn a_failed_binary_fails_the_leg_and_the_ones_after_it_still_run() {
    let rig = Rig::new("failed");
    let o = rig.leg(&["0", "1"], &[("CASE_FAILS", "alpha")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("leg 0 of 1 failed in: alpha\n"), "{t}");
    assert!(!t.contains("was handed"), "{t}");
    let mut ran = rig.ran();
    ran.sort();
    assert_eq!(ran, suite());
}

/// #s1320: a run of the suite in shares reads which cases failed from each leg's last lines.
#[test]
fn a_failed_leg_names_each_failing_case_with_its_binary() {
    let rig = Rig::new("named");
    let o = rig.leg(&["0", "1"], &[("CASE_FAILS", "gamma")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("browser-leg: failed: gamma mine::g1\n"), "{t}");
    assert_eq!(t.matches("browser-leg: failed: ").count(), 1, "{t}");
    assert!(!t.contains("named no failing case"), "{t}");

    // A binary that failed without libtest's list of failures is named as that.
    let o = rig.leg(&["0", "1"], &[("CASE_FAILS", "gamma"), ("NO_LIST", "1")]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(
        t.contains("gamma exited 101 and named no failing case"),
        "{t}"
    );
    assert!(!t.contains("browser-leg: failed: "), "{t}");

    // A leg that passed names none.
    let o = rig.leg(&["0", "1"], &[]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(0), "{t}");
    assert!(
        !t.contains("browser-leg: failed") && !t.contains("named no"),
        "{t}"
    );
}

/// #s1320: `--scratch` gives every cargo call the cases' TMPDIR, the build's included, so the
/// build is the one the runs use; a leg without it leaves TMPDIR to .cargo/config.toml.
#[test]
fn scratch_is_every_cargo_call_s_tmpdir() {
    let rig = Rig::new("scratch");
    let scratch = rig.0.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let dir = scratch.to_str().unwrap();
    let config = format!(
        "--config env.TMPDIR.value=\"{dir}\" --config env.TMPDIR.force=true \
         --config env.TMPDIR.relative=false"
    );
    for args in [
        &["--scratch", dir, "0", "2"][..],
        &["--list", "--scratch", dir, "1", "2"],
        &["--scratch", dir, "--list", "1", "2"],
    ] {
        let before = rig.calls().len();
        let o = rig.leg(args, &[]);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o));
        let calls = rig.calls().split_off(before);
        // The build, a listing per binary, and for a run a run per binary.
        assert!(calls.len() > SUITE.len(), "{args:?}: {calls:?}");
        for call in &calls {
            assert!(
                call.starts_with(&format!("test {config} -p ")),
                "{args:?}: {call}"
            );
        }
    }
    let mut ran = rig.ran();
    ran.sort();
    assert_eq!(ran, rig.share(0, 2), "a leg with --scratch runs its share");

    let before = rig.calls().len();
    let o = rig.leg(&["0", "2"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let calls = rig.calls().split_off(before);
    assert!(calls.iter().all(|c| !c.contains("TMPDIR")), "{calls:?}");
}

#[test]
fn a_scratch_folder_that_is_not_an_absolute_existing_one_is_refused_before_a_build() {
    let rig = Rig::new("scratch-refused");
    let missing = rig.0.join("no-such-folder");
    let quoted = rig.0.join("a\"quote");
    std::fs::create_dir_all(&quoted).unwrap();
    for dir in [
        "",
        "relative",
        missing.to_str().unwrap(),
        quoted.to_str().unwrap(),
    ] {
        let o = rig.leg(&["--scratch", dir, "0", "8"], &[]);
        assert_eq!(o.status.code(), Some(2), "{dir:?}: {}", text(&o));
        assert!(text(&o).contains("usage:"), "{dir:?}: {}", text(&o));
    }
    let o = rig.leg(&["0", "8", "--scratch"], &[]);
    assert_eq!(o.status.code(), Some(2), "{}", text(&o));
    assert!(rig.calls().is_empty(), "a refused leg called cargo");
}

#[test]
fn a_listing_that_fails_or_is_cut_short_fails_the_leg_and_runs_nothing() {
    let rig = Rig::new("listing");
    // `--lib` has no case, so only the listing's own count tells its cut one from an empty one.
    for env in [
        ("LIST_FAILS", "gamma"),
        ("LIST_CUT", "gamma"),
        ("LIST_CUT", "--lib"),
    ] {
        for args in [&["0", "8"][..], &["--list", "0", "8"][..]] {
            let o = rig.leg(args, &[env]);
            let t = text(&o);
            assert_eq!(o.status.code(), Some(1), "{env:?} {args:?}: {t}");
            assert!(o.stdout.is_empty(), "{env:?} {args:?}: {t}");
            assert!(t.contains(env.1), "{env:?} {args:?}: {t}");
            if env.0 == "LIST_FAILS" {
                assert!(t.contains("why it failed"), "cargo's own words: {t}");
            }
        }
    }
    assert!(rig.ran().is_empty());
}

#[test]
fn a_suite_with_no_case_or_no_build_fails_the_leg() {
    let rig = Rig::with(
        "empty",
        &[("--lib", &[]), ("alpha", &["known_red_1", "pure plain"])],
    );
    let o = rig.leg(&["0", "8"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("no case is listed"), "{}", text(&o));

    let rig = Rig::new("nobuild");
    let o = rig.leg(&["0", "8"], &[("NO_BUILD", "101")]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(rig.ran().is_empty());
}

#[test]
fn an_index_or_a_count_that_is_no_leg_is_refused_before_a_build() {
    let rig = Rig::new("args");
    for args in [
        &[][..],
        &["0"],
        &["0", "8", "1"],
        &["8", "8"],
        &["0", "0"],
        &["-1", "8"],
        &["", "8"],
        &["0", ""],
        &["one", "8"],
        &["0", "8x"],
        &["01", "8"],
        &["--list"],
        &["--all", "0", "8"],
    ] {
        let o = rig.leg(args, &[]);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", text(&o));
        assert!(text(&o).contains("usage:"), "{args:?}: {}", text(&o));
    }
    assert!(!rig.0.join("calls").exists(), "a refused leg built");
}

/// ci.yml gives the script the matrix's own index and total, so a leg added to or taken from the
/// matrix changes every share with it: a number written there could leave a share to no leg.
#[test]
fn ci_passes_the_matrix_s_own_index_and_total() {
    let ci = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join(".github/workflows/ci.yml"),
    )
    .expect("ci.yml");
    let lines: Vec<&str> = ci
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .collect();
    let naming =
        |what: &str| -> Vec<&str> { lines.iter().copied().filter(|l| l.contains(what)).collect() };
    assert_eq!(
        naming("browser-leg.sh"),
        [r#"run: bash scripts/browser-leg.sh "$LEG_INDEX" "$LEG_COUNT""#]
    );
    assert_eq!(
        naming("LEG_INDEX:"),
        ["LEG_INDEX: ${{ strategy.job-index }}"]
    );
    assert_eq!(
        naming("LEG_COUNT:"),
        ["LEG_COUNT: ${{ strategy.job-total }}"]
    );
}
