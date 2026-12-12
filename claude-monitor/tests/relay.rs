//! #s819: `agent-monitor relay`, the real binary, in a bare environment as ssh gives it, against a
//! scratch world: a Claude home whose `sessions/<pid>.json` names a live process, a transcript, and
//! a stand-in herdr on PATH that answers `agent get` and `pane read` from files and takes
//! `pane.send_text` over its socket. No real pane, herdr or tmux server is touched.
//!
//! The "live Claude process" is a copy of `/bin/bash` named `claude`, waiting in its `read`
//! builtin on a FIFO, under another copy named `herdr`, because the scan knows an agent by its
//! executable's name and a herdr pane by herdr being the nearest multiplexer up the process's
//! parents (`ucomm`). Not a copy of `sleep`: where coreutils is one multi-call binary (the Linux
//! CI runner's) a copy named `claude` answers "unknown program 'claude'". On macOS a copied system
//! binary is killed at exec until it is signed again, so each copy is signed ad hoc
//! (`codesign -s -`), which touches nothing but the copy.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The box's rule as the client draws it: a run of `─` at column 0 the width of the pane, wearing
/// a colour. Measured 119 of 119 columns on Claude Code 2.1.337 (#s867), which is why a rule is
/// read as a RUN — four dashes around a label, as this said before, is a line no client draws and
/// one the guard no longer takes for the box's rule.
const RULE: &str = concat!(
    "\u{1b}[38;2;136;136;136m",
    "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
    "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
    "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
    "\u{1b}[0m"
);

/// A Claude pane's screen with `input` in its box.
fn screen(input: &str) -> String {
    format!("Some reply\n{RULE}\n{input}\n{RULE}\n  \u{23f8} manual mode on\n")
}

fn empty_input() -> String {
    screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m")
}

fn agent(sid: &str, status: &str) -> String {
    format!(r#"{{"agent_status":"{status}","agent_session":{{"value":"{sid}"}}}}"#)
}

/// An executable written whole before anything runs it: a draft, then a `cp` child (#s241: on
/// Linux a file another thread's fork holds open for writing refuses to exec).
fn write_script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let draft = path.with_extension("draft");
    std::fs::write(&draft, body).unwrap();
    assert!(Command::new("cp")
        .arg(&draft)
        .arg(path)
        .status()
        .unwrap()
        .success());
    std::fs::remove_file(&draft).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// remote-run's tag, when this test runs under it (#s1006). remote-run stops what a run leaves behind
/// by its process group, then by this tag in a process's environment. A stand-in started with a
/// cleared environment keeps the tag, so a test killed before its guards run leaves nothing on the
/// build box: `script` gives the pane's agent a session of its own, outside the run's group.
fn remote_run_tag() -> Option<(&'static str, std::ffi::OsString)> {
    std::env::var_os("REMOTE_RUN_TAG").map(|tag| ("REMOTE_RUN_TAG", tag))
}

/// A system binary copied under another name, signed again on macOS so it runs.
fn copy_binary(from: &str, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    // A `cp` child writes the copy, never this process (#s241): on Linux a test thread that forks
    // while this one holds the file open for writing hands its child that descriptor, and the
    // copy's exec then fails with ETXTBSY. CI met it here, as "the stand-in claude never started".
    let copied = Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(copied.success(), "cp {from} {}", to.display());
    if cfg!(target_os = "macos") {
        // codesign now and then refuses one of several run at once; a second try signs it.
        let mut said = String::new();
        let signed = (0..4).any(|_| {
            let out = Command::new("/usr/bin/codesign")
                .args(["-s", "-", "-f"])
                .arg(to)
                .output()
                .unwrap();
            said = String::from_utf8_lossy(&out.stderr).into_owned();
            out.status.success() || {
                std::thread::sleep(Duration::from_millis(200));
                false
            }
        });
        assert!(signed, "codesign {}: {said}", to.display());
    }
}

struct World {
    dir: PathBuf,
    name: String,
    sid: String,
    home: PathBuf,
    transcript: PathBuf,
    mux: Child,
    pid: u32,
    spares: Vec<Child>,
}

impl World {
    /// A world whose session is named `name`-<n>, idle, its input empty, and no page grant for its
    /// pane: the relay asks none (#s823, the owner's choice on s822).
    fn new(tag: &str) -> World {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Short: the socket's path must fit a Unix socket's 104 bytes.
        let dir = std::env::temp_dir().join(format!("rl{}{tag}{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Each world's own session id: one index sees every world's processes.
        let sid = format!(
            "5e1a7000-2222-4333-8444-{:06}{n:06}",
            std::process::id() % 1_000_000
        );
        let home = dir.join("claude");
        let proj = dir.join("proj");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::create_dir_all(&proj).unwrap();
        let slug: String = proj
            .display()
            .to_string()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let store = home.join("projects").join(slug);
        std::fs::create_dir_all(&store).unwrap();
        let transcript = store.join(format!("{sid}.jsonl"));
        let ts = "2026-12-03T10:00:00.000Z";
        std::fs::write(
            &transcript,
            format!(
                "{}\n{}\n",
                json!({"type": "user", "sessionId": sid, "cwd": proj, "timestamp": ts,
                    "uuid": "u1", "message": {"role": "user", "content": "hello"}}),
                json!({"type": "assistant", "sessionId": sid, "cwd": proj, "timestamp": ts,
                    "uuid": "a1", "parentUuid": "u1",
                    "message": {"role": "assistant", "content": [{"type": "text", "text": "hi"}]}}),
            ),
        )
        .unwrap();

        // The stand-in herdr, on PATH as `herdr`. A pid in `stop.pid` is stopped at the first
        // `pane read` (#s880: after the relay's scan, before its last look), once `ps` says so,
        // waiting at most 4 s: the binary gives each herdr step 5 s (`HERDR_STEP`), so a longer
        // wait under load would read as a herdr that never answered.
        let stub = dir.join("stub");
        std::fs::create_dir_all(&stub).unwrap();
        write_script(
            &stub.join("herdr"),
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{d}/calls.log'\ncase \"$1 $2\" in\n  'agent get') cat '{d}/agent.json' ;;\n  'pane read') if [ -f '{d}/stop.pid' ]; then p=$(cat '{d}/stop.pid'); rm -f '{d}/stop.pid'; kill -STOP \"$p\"; i=0; until ps -o stat= -p \"$p\" | grep -q T || [ $i -ge 80 ]; do sleep 0.05; i=$((i+1)); done; fi; cat '{d}/screen.txt' ;;\n  'pane send-keys') if [ -f '{d}/append.jsonl' ]; then cat '{d}/append.jsonl' >> '{t}'; fi ;;\nesac\n",
                d = dir.display(),
                t = transcript.display(),
            ),
        );
        std::fs::write(dir.join("agent.json"), agent(&sid, "idle")).unwrap();
        std::fs::write(dir.join("screen.txt"), empty_input()).unwrap();

        // The stand-in herdr server: each `pane.send_text` is logged, and the pane then shows a
        // draft, as Claude shows a paste.
        let socket = dir.join("herdr.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let (sent, shown) = (dir.join("sent.jsonl"), dir.join("screen.txt"));
        std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut line = String::new();
                if std::io::BufReader::new(&stream)
                    .read_line(&mut line)
                    .is_err()
                    || line.is_empty()
                {
                    continue;
                }
                let mut log = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&sent)
                    .unwrap();
                log.write_all(line.as_bytes()).unwrap();
                std::fs::write(&shown, screen("\u{276f}\u{a0}[Pasted text #1 +3 lines]")).unwrap();
                let _ = (&stream)
                    .write_all(b"{\"id\":\"agent-monitor-send\",\"result\":{\"type\":\"ok\"}}\n");
            }
        });

        // The live "Claude": `claude` under `herdr`, in the project, its pane in its environment.
        let mux_exe = dir.join("mux/herdr");
        let claude_exe = dir.join("bin/claude");
        copy_binary("/bin/bash", &mux_exe);
        copy_binary("/bin/bash", &claude_exe);
        // It waits in a builtin, so it starts no child of its own: opened for reading and writing,
        // the FIFO never gives an end of file, and `read` waits out its time.
        let fifo = dir.join("wait.fifo");
        assert!(Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        // On a terminal of its own, in its foreground, as a pane's agent is (#s877: the relay
        // types only into an agent that holds its terminal's foreground): `script` runs the
        // stand-in herdr on a pty, its stdin a pipe the `Child` holds open.
        let inner = format!(
            "'{}' -c 'read -t 600 _ <> \"$0\"' '{}'; :",
            claude_exe.display(),
            fifo.display()
        );
        let mut mux = Command::new("script");
        if cfg!(target_os = "macos") {
            mux.arg("-q")
                .arg("/dev/null")
                .arg(&mux_exe)
                .arg("-c")
                .arg(&inner);
        } else {
            let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
            mux.arg("-q")
                .arg("-c")
                .arg(format!(
                    "{} -c {}",
                    quote(&mux_exe.display().to_string()),
                    quote(&inner)
                ))
                .arg("/dev/null");
        }
        let mux = mux
            .env_clear()
            .envs(remote_run_tag())
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("home"))
            .env("HERDR_PANE_ID", "w1:p2")
            .env("HERDR_SOCKET_PATH", &socket)
            .env("CLAUDE_CONFIG_DIR", &home)
            .current_dir(&proj)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            // Kept, so a `script` that cannot start says why in the assertion below (what the
            // stand-ins say goes to the pty, whose output is dropped).
            .stderr(std::fs::File::create(dir.join("mux.stderr")).unwrap())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        // Found by its own command, which names this world's copy: `script` and a Linux shell
        // stand between the test and the stand-in herdr.
        let pid = loop {
            let out = Command::new("ps")
                .args(["-axwwo", "pid=,command="])
                .output()
                .unwrap();
            let own = format!("{} -c ", claude_exe.display());
            let found = String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
                let (pid, command) = l.trim_start().split_once(' ')?;
                command
                    .starts_with(&own)
                    .then(|| pid.parse().ok())
                    .flatten()
            });
            if let Some(pid) = found {
                break pid;
            }
            assert!(
                Instant::now() < deadline,
                "the stand-in claude never started; its shell said: {:?}",
                std::fs::read_to_string(dir.join("mux.stderr")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        let name = format!("relay-e2e-{}-{tag}{n}", std::process::id());
        let w = World {
            dir,
            name,
            sid,
            home,
            transcript,
            mux,
            pid,
            spares: Vec::new(),
        };
        w.record("idle");
        w
    }

    /// The process's own record, as Claude Code 2.1.335 writes it, with this status.
    fn record(&self, status: &str) {
        self.record_of(self.pid, &self.sid, status);
    }

    /// The record of process `pid`, giving this world's name to session `sid`.
    fn record_of(&self, pid: u32, sid: &str, status: &str) {
        let out = Command::new("ps")
            .args(["-o", "lstart=", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .output()
            .unwrap();
        let start = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(!start.is_empty(), "the stand-in claude's start");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let record = json!({
            "pid": pid, "sessionId": sid, "startedAt": now - 1000, "procStart": start,
            "version": "2.1.335", "kind": "interactive", "entrypoint": "cli",
            "name": self.name, "nameSource": "user", "updatedAt": now,
            "status": status, "statusUpdatedAt": now,
        });
        std::fs::write(
            self.home.join(format!("sessions/{pid}.json")),
            record.to_string(),
        )
        .unwrap();
    }

    /// Claude Code's pre-warmed `claude bg-spare --bg-spare <socket>` (#s937), as diablo showed
    /// one beside a restarted pane's session: started in the pane's environment and project, with
    /// a record of its own that gives the pane's name under a session of its own. The stand-in
    /// `claude` runs the script `bg-spare` in the project, so its command reads as the real one.
    fn spare(&mut self) {
        let proj = self.dir.join("proj");
        let fifo = self.dir.join("spare.fifo");
        assert!(Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        std::fs::write(
            proj.join("bg-spare"),
            format!("read -t 600 _ <> '{}'\n", fifo.display()),
        )
        .unwrap();
        let child = Command::new(self.dir.join("bin/claude"))
            .arg("bg-spare")
            .arg("--bg-spare")
            .arg(self.dir.join("spare.claim.sock"))
            .env_clear()
            .envs(remote_run_tag())
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.join("home"))
            .env("HERDR_PANE_ID", "w1:p2")
            .env("HERDR_SOCKET_PATH", self.dir.join("herdr.sock"))
            .env("CLAUDE_CONFIG_DIR", &self.home)
            .current_dir(&proj)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        self.spares.push(child);
        // A session id of its own, unique to this world as the pane's is.
        let sid = format!("5e1a7937{}", &self.sid[8..]);
        self.record_of(pid, &sid, "idle");
    }

    /// The agent's transcript shows `id` once the Enter lands, as a turn that started would.
    fn starts_on_enter(&self, id: &str) {
        let line = json!({"type": "user", "sessionId": self.sid, "timestamp": "2026-12-03T10:01:00.000Z",
            "uuid": "u2", "message": {"role": "user",
            "content": format!("<relayed-session-message from-name=\"Aries\" id=\"{id}\">\nhi\n</relayed-session-message>")}});
        std::fs::write(self.dir.join("append.jsonl"), format!("{line}\n")).unwrap();
    }

    /// `agent-monitor relay` with `args` after the session's name, the body on stdin, in a bare
    /// environment: PATH as ssh gives it (with the stand-in herdr first unless `herdr` is false),
    /// HOME and every store in the world, no HERDR_* or TMUX* and no terminal.
    fn relay(&self, id: &str, body: &str, herdr: bool) -> (String, String, i32) {
        self.relay_to(&self.name, id, body, herdr)
    }

    fn relay_to(&self, to: &str, id: &str, body: &str, herdr: bool) -> (String, String, i32) {
        let path = if herdr {
            format!(
                "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                self.dir.join("stub").display()
            )
        } else {
            "/usr/bin:/bin:/usr/sbin:/sbin".to_string()
        };
        let stores = self.dir.join("stores");
        let mut child = Command::new(env!("CARGO_BIN_EXE_agent-monitor"))
            .args([
                "relay",
                "--to",
                to,
                "--from-name",
                "Aries",
                "--from-box",
                "hong-devserver",
                "--id",
                id,
                "--task",
                "s819",
                "--note",
                "2026-12-03T10:00:00Z",
                "--reply",
                "aries-tell Aries",
            ])
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.dir.join("home"))
            .env("TMPDIR", &self.dir)
            .env("AGENT_MONITOR_STATE", self.dir.join("state"))
            .env("AGENT_MONITOR_CACHE", self.dir.join("cache"))
            .env("CLAUDE_PROJECTS_DIR", self.home.join("projects"))
            .env("CLAUDE_SCRATCH_ROOT", stores.join("claude-scratch"))
            .env("CLAUDE_DESKTOP_SESSIONS_DIR", stores.join("claude-desktop"))
            .env("CODEX_HOME", stores.join("codex"))
            .env("QODER_PROJECTS_DIR", stores.join("qoder"))
            .env("QODER_SCRATCH_ROOT", stores.join("qoder-scratch"))
            .env("QODERWORK_PROJECTS_DIR", stores.join("qoderwork"))
            .env("QWENWORK_PROJECTS_DIR", stores.join("qwenwork"))
            .env("ARIES_STATE_DIR", stores.join("aries"))
            .env("AGENT_ACCOUNTS_STATE", stores.join("agent-accounts"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(body.as_bytes()).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(
            stdout.matches('\n').count(),
            1,
            "stdout is one line: {stdout:?}\nstderr: {stderr}"
        );
        (
            stdout.trim_end().to_string(),
            stderr,
            out.status.code().unwrap_or(-1),
        )
    }

    /// What reached the herdr server: each `pane.send_text`'s text.
    fn sent(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.join("sent.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["params"]["text"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.dir.join("calls.log")).unwrap_or_default()
    }

    fn ledger(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("state/relayed.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// Nothing was written under the cache root: the relay is a second scanner beside a monitor.
    fn cache_untouched(&self) {
        let cache = self.dir.join("cache");
        let left: Vec<_> = std::fs::read_dir(&cache)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        assert!(
            left.is_empty(),
            "the relay wrote under the cache root: {left:?}"
        );
    }
}

impl Drop for World {
    fn drop(&mut self) {
        // A case may stop the stand-in (#s877, #s880) and panic before it goes on: go on, then
        // end it, rather than leave it to the pty's hangup.
        let pid = self.pid.to_string();
        let _ = Command::new("kill").args(["-CONT", &pid]).status();
        let _ = Command::new("kill").args(["-KILL", &pid]).status();
        let _ = self.mux.kill();
        let _ = self.mux.wait();
        for spare in &mut self.spares {
            let _ = spare.kill();
            let _ = spare.wait();
        }
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Typed as one bracketed paste of the whole envelope, submitted once, seen in the transcript:
/// delivered, kept in the ledger, and a repeat of the id types nothing. No page grant covers the
/// pane (#s823).
#[test]
fn a_relay_to_an_idle_session_is_delivered_once() {
    let w = World::new("d");
    w.starts_on_enter("A1835.n3");
    let (line, stderr, code) = w.relay("A1835.n3", "Please look at s819.\n", true);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
    let sent = w.sent();
    assert_eq!(sent.len(), 1, "one paste");
    let expected = format!(
        "\u{1b}[200~<relayed-session-message from-name=\"Aries\" from-box=\"hong-devserver\" to=\"{}\" via=\"herdr\" id=\"A1835.n3\" task=\"s819\" note=\"2026-12-03T10:00:00Z\" reply=\"aries-tell Aries\">\nPlease look at s819.\n</relayed-session-message>\u{1b}[201~",
        w.name
    );
    assert_eq!(sent[0], expected);
    assert_eq!(w.calls().matches("pane send-keys w1:p2 enter").count(), 1);
    let ledger = w.ledger();
    assert_eq!(
        ledger
            .iter()
            .map(|r| r["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["typing", "delivered"],
        "written before the first byte, then settled"
    );
    assert!(
        !ledger.iter().any(|r| r.to_string().contains("Please look")),
        "no body kept"
    );
    assert!(
        std::fs::read_to_string(&w.transcript)
            .unwrap()
            .contains("id=\\\"A1835.n3\\\""),
        "the proof the relay read"
    );
    w.cache_untouched();

    let calls = w.calls();
    let (again, _, code) = w.relay("A1835.n3", "Please look at s819.\n", true);
    assert!(again.starts_with("delivered: already, at "), "{again}");
    assert_eq!(code, 0);
    assert_eq!(w.sent().len(), 1, "a repeat types nothing");
    assert_eq!(w.calls(), calls, "nor asks herdr anything");
}

/// A busy agent, a draft in the input: each waits, nothing typed and nothing kept, so the same id
/// can be tried again.
#[test]
fn a_relay_waits_for_a_busy_agent_and_a_draft() {
    let w = World::new("w");
    w.record("busy");
    let (line, stderr, code) = w.relay("w1", "hello", true);
    assert_eq!(
        (line.as_str(), code),
        ("waiting: the agent is busy", 75),
        "{stderr}"
    );

    w.record("idle");
    std::fs::write(w.dir.join("agent.json"), agent(&w.sid, "working")).unwrap();
    let (line, _, code) = w.relay("w1", "hello", true);
    assert_eq!(
        (line.as_str(), code),
        ("waiting: the agent is working (herdr)", 75)
    );

    std::fs::write(w.dir.join("agent.json"), agent(&w.sid, "idle")).unwrap();
    std::fs::write(
        w.dir.join("screen.txt"),
        screen("\u{276f}\u{a0}half a thought"),
    )
    .unwrap();
    let (line, _, code) = w.relay("w1", "hello", true);
    assert_eq!(code, 75, "{line}");
    assert!(
        line.starts_with("waiting: ") && line.contains("draft"),
        "{line}"
    );

    assert!(w.sent().is_empty(), "nothing typed");
    assert!(w.ledger().is_empty(), "nothing kept");
    w.cache_untouched();
}

/// #s877: an agent stopped as Ctrl-Z stops it (`T`) leaves its pane to the shell, whose screen
/// still shows the box empty and whose herdr still says idle (the stand-in herdr says both here,
/// as the real one did, measured): the relay waits, nothing typed and nothing kept. Back in the
/// foreground, the same id is delivered.
#[test]
fn a_relay_waits_while_its_agent_is_stopped() {
    let w = World::new("z");
    let stop = |sig: &str| {
        assert!(Command::new("kill")
            .args([sig, &w.pid.to_string()])
            .status()
            .unwrap()
            .success());
        // Until `ps` reads the new state.
        let want_stopped = sig == "-STOP";
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let out = Command::new("ps")
                .args(["-o", "stat=", "-p", &w.pid.to_string()])
                .output()
                .unwrap();
            if String::from_utf8_lossy(&out.stdout).contains('T') == want_stopped {
                break;
            }
            assert!(Instant::now() < deadline, "{sig} never took");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    stop("-STOP");
    let (line, stderr, code) = w.relay("z1", "ls\nhello", true);
    assert_eq!(code, 75, "{line} {stderr}");
    assert!(
        line.starts_with("waiting: the agent is suspended or in the background"),
        "{line}"
    );
    assert!(w.sent().is_empty(), "nothing typed");
    assert!(w.ledger().is_empty(), "nothing kept");

    stop("-CONT");
    w.starts_on_enter("z1");
    let (line, stderr, code) = w.relay("z1", "ls\nhello", true);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
    assert_eq!(w.sent().len(), 1, "one paste");
}

/// #s880: stopped AFTER the scan found it in the foreground, in the moment before the paste (the
/// stand-in herdr stops it at its first `pane read`, the send's own look): the send's last look
/// reads the process again and holds, so the relay waits, nothing typed and nothing kept. The
/// scan's own refusal would say the same words, so what proves it is the last look is that herdr
/// was asked for the pane at all, which the scan never does.
#[test]
fn a_relay_waits_for_an_agent_stopped_after_its_scan() {
    let w = World::new("y");
    std::fs::write(w.dir.join("stop.pid"), w.pid.to_string()).unwrap();
    let (line, stderr, code) = w.relay("y1", "ls\nhello", true);
    assert!(
        !w.dir.join("stop.pid").exists(),
        "the stand-in herdr stopped it: {}",
        w.calls()
    );
    assert!(w.calls().contains("pane read w1:p2"), "{}", w.calls());
    assert_eq!(code, 75, "{line} {stderr}");
    assert!(
        line.starts_with("waiting: the agent is suspended or in the background"),
        "{line}"
    );
    assert!(w.sent().is_empty(), "nothing typed");
    assert!(w.ledger().is_empty(), "nothing kept");
}

/// #s937: a `claude bg-spare` beside the pane's session, in the pane's environment and giving the
/// pane's name under a session of its own, is no second session: the relay finds the pane's one
/// and delivers. On diablo such a spare held Hong's answer to a pane as "2 live sessions are
/// named …".
#[test]
fn a_relay_is_delivered_beside_a_bg_spare_that_gives_the_pane_s_name() {
    let mut w = World::new("s");
    w.spare();
    w.starts_on_enter("A1979.n1");
    let (line, stderr, code) = w.relay("A1979.n1", "Hong answers.\n", true);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
    assert_eq!(w.sent().len(), 1, "one paste");
    assert_eq!(w.calls().matches("pane send-keys w1:p2 enter").count(), 1);
}

/// No session by that name, and no herdr on PATH: failed, nothing typed.
#[test]
fn a_relay_fails_for_no_such_name_and_for_a_missing_herdr() {
    let w = World::new("f");
    let other = format!("{}-nobody", w.name);
    let (line, _, code) = w.relay_to(&other, "f1", "hello", true);
    assert_eq!(
        (line, code),
        (
            format!("failed: no live session named {other} on this Mac"),
            1
        )
    );

    let (line, _, code) = w.relay("f2", "hello", false);
    assert_eq!(code, 1, "{line}");
    assert!(
        line.starts_with("failed: herdr not found on PATH"),
        "{line}"
    );
    assert!(w.sent().is_empty());
}

/// Typed and submitted, but the transcript never shows it: unknown, and a repeat says so without
/// typing again.
#[test]
fn a_relay_not_seen_in_the_transcript_is_unknown() {
    let w = World::new("u");
    let (line, stderr, code) = w.relay("u1", "hello", true);
    assert_eq!(
        (line.as_str(), code),
        (
            "unknown: typed and submitted, not seen in the transcript",
            4
        ),
        "{stderr}"
    );
    let (again, _, code) = w.relay("u1", "hello", true);
    assert!(
        again.starts_with("unknown: typed before at ") && again.ends_with(", not seen to start"),
        "{again}"
    );
    assert_eq!(code, 4);
    assert_eq!(w.sent().len(), 1, "typed once");
}

/// A body past 2,000 characters is refused before anything is looked at.
#[test]
fn a_relay_refuses_a_long_body() {
    let w = World::new("l");
    let (line, _, code) = w.relay("l1", &"x".repeat(2001), true);
    assert_eq!(
        (line.as_str(), code),
        (
            "failed: the body is over 2,000 characters; send a summary and point at the note",
            1
        )
    );
    assert!(w.calls().is_empty());
}
