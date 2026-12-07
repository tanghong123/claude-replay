//! **Bounded probes of this computer's processes** (#s266, moved from the monitor for #s889): one
//! subprocess's output, given up on past a time limit, and the parsers that read the process
//! facts both the monitor's scan and `session_processes` (unix only) go by — so the two read a
//! process the same way and share one rule for a probe that hangs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// How long one scan subprocess (`ps`, `lsof`) may take before its answer is given up on.
pub const SCAN_PROBE_LIMIT: Duration = Duration::from_secs(15);

/// The count [`probes_given_up`] reads.
static PROBES_GIVEN_UP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many scan probes this process has given up on, or not started because one of their
/// program was still abandoned (#s819): a lookup that saw this move knows its scan went on
/// without a source, so what it did not find may be there.
pub fn probes_given_up() -> u64 {
    PROBES_GIVEN_UP.load(std::sync::atomic::Ordering::SeqCst)
}

/// The programs whose last probe was given up on and is still running (#s266).
fn abandoned_probes() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static ABANDONED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    ABANDONED.get_or_init(Default::default)
}

/// One scan subprocess's stdout, with variables set in its environment, or `None` when it gave
/// no answer: it could not be started, it had not finished within `limit`, or it was not
/// started because this program's last probe was given up on and still runs. A probe that
/// finished answers what it printed, whatever its exit status (`ps -p` exits 1 when one of the
/// pids it was given has gone, and still prints the rest).
///
/// A probe can hang where no flag helps — `lsof -p` blocked in the kernel on Chromium's
/// network-service process, 210 s at a time (`-b` too) — and an unbounded wait froze every
/// refresh with it: the monitor's page sat at "Scanning sessions…" (#s266, collab #s298). Past
/// the limit the child is killed and left to a thread to reap, and the caller goes on without
/// that one source. A child stuck in the kernel dies only when it leaves it, so while one
/// program's abandoned probe is still running (its process not reaped or its output still
/// open) no other probe of that program is started: each refresh would otherwise leave one more
/// behind. The rule is this process's, so the monitor's probes and a liveness look share it.
///
/// `None` is never an empty answer: read as one, a `ps` that gave nothing says no process runs,
/// and every session would read as ended (#s889).
pub fn run_bounded_env(args: &[&str], env: &[(&str, &str)], limit: Duration) -> Option<String> {
    use std::process::{Command, Stdio};
    let program = args[0].to_string();
    if abandoned_probes().lock().unwrap().contains(&program) {
        PROBES_GIVEN_UP.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        return None;
    }
    let mut child = Command::new(args[0])
        .args(&args[1..])
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
        }
        let _ = tx.send(out);
    });
    if let Ok(out) = rx.recv_timeout(limit) {
        let _ = child.wait();
        return Some(String::from_utf8_lossy(&out).into_owned());
    }
    PROBES_GIVEN_UP.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    abandoned_probes().lock().unwrap().insert(program.clone());
    let _ = child.kill();
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = rx.recv();
        abandoned_probes().lock().unwrap().remove(&program);
    });
    None
}

/// The executable's path at the head of a `ps` command line (#s266). `ps` joins argv with
/// spaces, so a path that HOLDS one splits mid-path: ChatGPT's helpers live under
/// `…/Frameworks/Codex Framework.framework/…/Codex (Service)`, whose first word ends `…/Codex` —
/// an agent's basename. Every helper (the network service, renderers, crashpad) then passed as
/// Codex and went to the per-agent `lsof`, where the network service hung it. When the first word
/// is an absolute path naming no file, the words are joined back one at a time until they name
/// one; when none does (a binary replaced under a running process), the first word stands.
pub fn exe_path<'a>(argv: &'a str, is_file: &dyn Fn(&str) -> bool) -> &'a str {
    let first = argv.split_whitespace().next().unwrap_or("");
    if !first.starts_with('/') || is_file(first) {
        return first;
    }
    let head = argv.trim_start();
    let skip = argv.len() - head.len();
    head.match_indices(' ')
        .map(|(i, _)| i)
        .chain(std::iter::once(head.len()))
        .filter(|&end| end > first.len())
        .take(16)
        .map(|end| &argv[skip..skip + end])
        .find(|path| is_file(path))
        .unwrap_or(first)
}

/// Where a Claude process keeps its own files, from its environment (#s301).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeHome {
    /// No `CLAUDE_CONFIG_DIR`: the default home.
    Default,
    /// `CLAUDE_CONFIG_DIR`, an absolute path.
    At(PathBuf),
    /// `CLAUDE_CONFIG_DIR` relative to a working directory not known here: no answer at all.
    Unknown,
}

/// The Claude home `ps eww -o pid=,command=` gives one process, from the text after its pid
/// (`rest`) and its command line as the process table gave it (`argv`). Read from the
/// ENVIRONMENT alone: `ps eww` prints the command first, and a prompt may hold
/// "CLAUDE_CONFIG_DIR=…". The last of several settings stands, as a shell's would.
pub fn claude_home_from_env(rest: &str, argv: &str) -> ClaudeHome {
    let env = rest.trim_start().strip_prefix(argv).unwrap_or(rest);
    let mut home = ClaudeHome::Default;
    for tok in env.split_whitespace() {
        if let Some(v) = tok.strip_prefix("CLAUDE_CONFIG_DIR=") {
            home = if v.starts_with('/') {
                ClaudeHome::At(PathBuf::from(v))
            } else {
                ClaudeHome::Unknown
            };
        }
    }
    home
}

/// The probe's `lsof`. `-n -P` keep it from turning every network socket's address and port
/// into names, which the probe never reads (only `cwd` and `.jsonl` paths): one QwenWork app
/// with 23 connections took 30 s per scan on a slow DNS, and the session list sat on
/// "Scanning…" behind it (#s205); with the flags, 0.08 s for every agent process at once.
pub fn lsof_argv(pids: &str) -> [&str; 6] {
    ["lsof", "-n", "-P", "-p", pids, "-Fpfn"]
}

/// What `lsof -Fpfn` says one process holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenFiles {
    /// The working directory (the `cwd` fd).
    pub cwd: Option<String>,
    /// Every `.jsonl` file open on a numbered fd, in `lsof`'s order: Codex holds its rollout
    /// open, the probe's exact link from a process to its session.
    pub jsonl: Vec<String>,
}

/// `lsof -Fpfn` records → each pid's [`OpenFiles`]. Field format: `p<pid>`, then repeating
/// `f<fd>` + `n<name>` pairs.
pub fn parse_lsof(out: &str) -> HashMap<u32, OpenFiles> {
    let mut files: HashMap<u32, OpenFiles> = HashMap::new();
    let mut cur: Option<u32> = None;
    let mut fd = String::new();
    for line in out.lines() {
        if let Some(pid) = line.strip_prefix('p') {
            cur = pid.parse().ok();
        } else if let Some(f) = line.strip_prefix('f') {
            fd = f.to_string();
        } else if let Some(name) = line.strip_prefix('n') {
            let Some(pid) = cur else { continue };
            if fd == "cwd" {
                files.entry(pid).or_default().cwd = Some(name.to_string());
            } else if name.ends_with(".jsonl") && fd.chars().all(|c| c.is_ascii_digit()) {
                files.entry(pid).or_default().jsonl.push(name.to_string());
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn run_bounded(args: &[&str], limit: Duration) -> Option<String> {
        run_bounded_env(args, &[], limit)
    }

    /// #s266: a scan subprocess that does not finish is given up on within the limit, and the scan
    /// gets no answer from it rather than waiting; one that finishes is read as before. #s889: no
    /// answer is never an empty one.
    #[test]
    fn a_hung_scan_probe_is_given_up_on() {
        let start = Instant::now();
        let out = run_bounded(&["sleep", "30"], Duration::from_millis(300));
        assert_eq!(out, None);
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "waited {:?}",
            start.elapsed()
        );
        assert_eq!(
            run_bounded(&["echo", "p42"], Duration::from_secs(10)).as_deref(),
            Some("p42\n")
        );
        assert_eq!(
            run_bounded(&["true"], Duration::from_secs(10)).as_deref(),
            Some(""),
            "a probe that finished printing nothing answered nothing"
        );
        // `bash`, not `sh`: the abandoned-probe case below holds `sh` off while it runs.
        assert_eq!(
            run_bounded(
                &["bash", "-c", "echo kept; exit 1"],
                Duration::from_secs(10)
            )
            .as_deref(),
            Some("kept\n"),
            "a failed exit still answers what it printed"
        );
        assert_eq!(
            run_bounded(&["/no/such/probe"], Duration::from_secs(1)),
            None
        );
    }

    /// #s266: while a program's abandoned probe is still running, no second probe of it starts —
    /// a child stuck in the kernel dies only when it leaves it, and each refresh would otherwise
    /// leave one more. Here the abandoned `sh` leaves a `sleep` holding its output open for a
    /// second; until that closes, `sh` is not run again, and then it is.
    #[test]
    fn an_abandoned_scan_probe_is_not_started_again_while_it_runs() {
        let started = Instant::now();
        let given_up = probes_given_up();
        assert_eq!(
            run_bounded(
                &["sh", "-c", "sleep 1 & exec sleep 30"],
                Duration::from_millis(200)
            ),
            None
        );
        // #s819: a lookup can tell its scan went on without this probe.
        let after_cut = probes_given_up();
        assert!(after_cut > given_up, "a probe given up on is counted");
        let marker = std::env::temp_dir().join(format!("cr-probe-guard-{}", std::process::id()));
        let touch = format!("echo ran > {}", marker.display());
        assert_eq!(
            run_bounded(&["sh", "-c", &touch], Duration::from_secs(5)),
            None
        );
        assert!(
            probes_given_up() > after_cut,
            "a probe not started while its program is abandoned is counted too"
        );
        assert!(
            !marker.exists(),
            "a second sh probe ran while the first was abandoned"
        );
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "{:?}",
            started.elapsed()
        );
        let ran = (0..60).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            run_bounded(&["sh", "-c", "echo again"], Duration::from_secs(5)).as_deref()
                == Some("again\n")
        });
        assert!(ran, "sh is probed again once its abandoned probe has ended");
        let _ = std::fs::remove_file(&marker);
    }

    /// #s301: the home comes from the environment after the command, never from a prompt that
    /// names the variable; a relative one is no answer.
    #[test]
    fn a_claude_home_is_read_from_the_environment_alone() {
        let argv = "claude -p use CLAUDE_CONFIG_DIR=/in/the/prompt";
        let rest = format!("{argv} HOME=/Users/x CLAUDE_CONFIG_DIR=/Users/x/.alt TERM=xterm");
        assert_eq!(
            claude_home_from_env(&rest, argv),
            ClaudeHome::At(PathBuf::from("/Users/x/.alt"))
        );
        let rest = format!("{argv} HOME=/Users/x");
        assert_eq!(claude_home_from_env(&rest, argv), ClaudeHome::Default);
        let rest = format!("{argv} CLAUDE_CONFIG_DIR=rel/home");
        assert_eq!(claude_home_from_env(&rest, argv), ClaudeHome::Unknown);
        let rest = format!("  {argv} CLAUDE_CONFIG_DIR=rel CLAUDE_CONFIG_DIR=/abs");
        assert_eq!(
            claude_home_from_env(&rest, argv),
            ClaudeHome::At(PathBuf::from("/abs")),
            "the last setting stands"
        );
    }

    #[test]
    fn lsof_records_give_each_process_its_cwd_and_open_transcripts() {
        let out = "p21496\nfcwd\nn/Users/x/code/crux-web\nf3\nn/Users/x/.codex/sessions/rollout-a.jsonl\nftxt\nn/bin/x.jsonl\nf9\nn/tmp/other.txt\np42\nfcwd\nn/\n";
        let files = parse_lsof(out);
        assert_eq!(
            files[&21496],
            OpenFiles {
                cwd: Some("/Users/x/code/crux-web".into()),
                jsonl: vec!["/Users/x/.codex/sessions/rollout-a.jsonl".into()],
            }
        );
        assert_eq!(files[&42].cwd.as_deref(), Some("/"));
        assert!(files[&42].jsonl.is_empty());
    }
}
