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

/// The line above the box of a session standing at its prompt while a background helper runs, as
/// client 2.1.358 draws it (aries#s8007).
const WAITING: &str = "\u{273b} Waiting for 1 background agent to finish";

/// That session's screen, with `above` over the box and `input` in it.
fn beside(above: &str, input: &str) -> String {
    format!(
        "Some reply\n\n{above}\n\n{RULE}\n{input}\n{RULE}\n  \u{23f8} manual mode on \u{b7} \
         \u{2193} to manage\n\n  \u{23fa} main\n  \u{25ef} general-purpose  Some work   35s\n"
    )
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
        // A relay is killed where a file says so (#s1215): `die.enter` as its Enter arrives,
        // `die.proof` once the Enter landed and the transcript has `append.jsonl`. `race.jsonl`
        // is another relay's record, and its message, put there as this one takes its look.
        // `@NOW@` in a line to append is the time it is appended. `agent.after.json` is what
        // herdr says of the agent once the pane has taken a paste.
        let stub = dir.join("stub");
        std::fs::create_dir_all(&stub).unwrap();
        write_script(
            &stub.join("herdr"),
            &format!(
                r#"#!/bin/sh
stamp() {{ sed "s/@NOW@/$(date -u +%Y-%m-%dT%H:%M:%SZ)/" "$1"; }}
die() {{ kill -9 $(cat '{d}/relay.pid'); exit 0; }}
echo "$*" >> '{d}/calls.log'
case "$1 $2" in
  'agent get')
    if [ -f '{d}/race.jsonl' ]; then
      stamp '{d}/race.jsonl' >> '{d}/state/relayed.jsonl'
      stamp '{d}/append.jsonl' >> '{t}'
      rm -f '{d}/race.jsonl'
    fi
    if [ -f '{d}/sent.jsonl' ] && [ -f '{d}/agent.after.json' ]; then cat '{d}/agent.after.json'
    else cat '{d}/agent.json'; fi ;;
  'pane read')
    if [ -f '{d}/stop.pid' ]; then
      p=$(cat '{d}/stop.pid'); rm -f '{d}/stop.pid'; kill -STOP "$p"; i=0
      until ps -o stat= -p "$p" | grep -q T || [ $i -ge 80 ]; do sleep 0.05; i=$((i+1)); done
    fi
    cat '{d}/screen.txt' ;;
  'pane send-keys')
    if [ -f '{d}/die.enter' ]; then die; fi
    if [ -f '{d}/append.jsonl' ]; then stamp '{d}/append.jsonl' >> '{t}'; fi
    if [ -f '{d}/die.proof' ]; then die; fi ;;
esac
"#,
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
        let (die, relay) = (dir.join("die.text"), dir.join("relay.pid"));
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
                // #s1215: the relay dies as its first byte arrives, and the pane takes none.
                if die.exists() {
                    let pid = std::fs::read_to_string(&relay).unwrap();
                    let _ = Command::new("kill").args(["-KILL", &pid]).status();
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

    /// The session as it stands at its prompt while a background helper runs (aries#s8007): its
    /// turn's end counting the helper, its record `busy`, herdr `working`, the prompt empty.
    fn stands_beside_a_helper(&self) {
        self.appends(
            &self.line(json!({"type": "system", "subtype": "turn_duration",
            "uuid": "t1", "pendingBackgroundAgentCount": 1})),
        );
        self.appends(&self.line(json!({"type": "last-prompt", "lastPrompt": "hello"})));
        self.record("busy");
        self.herdr_says("working");
        self.shows(&beside(
            WAITING,
            "\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m",
        ));
    }

    fn herdr_says(&self, status: &str) {
        std::fs::write(self.dir.join("agent.json"), agent(&self.sid, status)).unwrap();
    }

    fn shows(&self, screen: &str) {
        std::fs::write(self.dir.join("screen.txt"), screen).unwrap();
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
        Self::answer(self.start(to, id, body, herdr))
    }

    /// The relay, started, its pid in `relay.pid` before it can read its body and go on.
    fn start(&self, to: &str, id: &str, body: &str, herdr: bool) -> Child {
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
        std::fs::write(self.dir.join("relay.pid"), child.id().to_string()).unwrap();
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(body.as_bytes()).unwrap();
        }
        child
    }

    /// What a relay said: its one line, its stderr, its exit status.
    fn answer(child: Child) -> (String, String, i32) {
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

    /// A relay killed at `point` (`text`, `enter` or `proof`, #s1215): it says nothing, and its
    /// record stays at `typing`. Asked again, it is not killed.
    fn killed(&self, id: &str, point: &str) {
        use std::os::unix::process::ExitStatusExt;
        let die = self.dir.join(format!("die.{point}"));
        std::fs::write(&die, "").unwrap();
        let out = self
            .start(&self.name, id, "hello", true)
            .wait_with_output()
            .unwrap();
        std::fs::remove_file(&die).unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.signal(), Some(9), "killed at {point}: {stderr}");
        assert!(out.stdout.is_empty(), "it said nothing");
        assert_eq!(self.statuses(), ["typing"], "killed at {point}");
    }

    /// The envelope of message `id` from `from_name` on `from_box`, as the relay types it.
    fn envelope(&self, id: &str, from_name: &str, from_box: &str) -> String {
        format!(
            "<relayed-session-message from-name=\"{from_name}\" from-box=\"{from_box}\" to=\"{}\" via=\"herdr\" id=\"{id}\" task=\"s819\" note=\"2026-12-03T10:00:00Z\" reply=\"aries-tell Aries\">\nhello\n</relayed-session-message>",
            self.name
        )
    }

    /// A record of this session, its time the one it is appended at.
    fn line(&self, mut record: Value) -> String {
        record["sessionId"] = json!(self.sid);
        if record["timestamp"].is_null() {
            record["timestamp"] = json!("@NOW@");
        }
        format!("{record}\n")
    }

    /// `content` as the person's typed prompt.
    fn typed(&self, content: &str) -> String {
        self.line(
            json!({"type": "user", "uuid": "u2", "origin": {"kind": "human"},
            "message": {"role": "user", "content": content}}),
        )
    }

    /// `lines` written to the transcript now, as the client writes them.
    fn appends(&self, lines: &str) {
        let now = Command::new("date")
            .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
            .output()
            .unwrap();
        let now = String::from_utf8(now.stdout).unwrap();
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&self.transcript)
            .unwrap()
            .write_all(lines.replace("@NOW@", now.trim()).as_bytes())
            .unwrap();
    }

    /// The time the first record of the ledger gives its typing.
    fn typed_at(&self) -> String {
        self.ledger()[0]["at"].as_str().unwrap().to_string()
    }

    /// `id` asked again: `unknown`, in the words agent mail's design quotes, and on stderr one line
    /// saying where the text may be; nothing typed, herdr not asked anything and nothing recorded.
    fn stays_unknown(&self, id: &str, why: &str) {
        let before = (self.sent().len(), self.calls(), self.ledger());
        let (line, stderr, code) = self.relay(id, "hello", true);
        assert_eq!(
            (line, code),
            (
                format!(
                    "unknown: typed before at {}, not seen to start",
                    self.typed_at()
                ),
                4
            ),
            "{why}: {stderr}"
        );
        let hints: Vec<&str> = stderr.lines().filter(|l| l.contains("unsent")).collect();
        assert_eq!(
            hints,
            ["agent-monitor relay: the text may still stand unsent in the session's input"],
            "{why}"
        );
        assert_eq!(
            (self.sent().len(), self.calls(), self.ledger()),
            before,
            "{why}: a repeat types nothing"
        );
    }

    /// `id` asked again: `delivered`, as a repeat of a delivered id says it, nothing typed.
    fn is_delivered(&self, id: &str, why: &str) {
        let before = (self.sent().len(), self.calls());
        let (line, stderr, code) = self.relay(id, "hello", true);
        assert_eq!(
            (line, code),
            (format!("delivered: already, at {}", self.typed_at()), 0),
            "{why}: {stderr}"
        );
        assert!(!stderr.contains("unsent"), "{why}: {stderr}");
        assert_eq!(
            (self.sent().len(), self.calls()),
            before,
            "{why}: a repeat types nothing"
        );
    }

    fn statuses(&self) -> Vec<String> {
        self.ledger()
            .iter()
            .map(|r| r["status"].as_str().unwrap().to_string())
            .collect()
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

/// aries#s8007: at its prompt beside a running helper the session reads `busy` and herdr `working`
/// or `done`, and it is typed to.
#[test]
fn a_relay_is_typed_at_the_prompt_beside_a_background_helper() {
    for herdr in ["working", "done"] {
        let w = World::new("h");
        w.stands_beside_a_helper();
        w.herdr_says(herdr);
        w.starts_on_enter("h1");
        let (line, stderr, code) = w.relay("h1", "hello", true);
        assert_eq!((line.as_str(), code), ("delivered", 0), "{herdr}: {stderr}");
        assert_eq!(w.sent().len(), 1, "one paste");
        assert_eq!(w.statuses(), ["typing", "delivered"]);
    }
}

/// aries#s8007: the screen must show the session's own view, `main` filled in the list below the
/// box. A pane too short to draw the list waits; one that cuts only the helpers' rows, or whose
/// list has the focus, is typed to.
#[test]
fn a_relay_beside_a_background_helper_needs_the_list_s_main_row() {
    let list = "\n\n  \u{23fa} main\n  \u{25ef} general-purpose  Some work   35s\n";
    let under = format!("  \u{23f8} manual mode on \u{b7} \u{2193} to manage{list}");
    for (row, cut) in [
        ("the list cut off", list),
        ("nothing below the box", under.as_str()),
    ] {
        let w = World::new("l");
        w.stands_beside_a_helper();
        let screen = beside(WAITING, "\u{276f}\u{a0}");
        assert!(screen.contains(cut), "{row}: {screen}");
        w.shows(&screen.replace(cut, ""));
        let (line, stderr, code) = w.relay("l1", "hello", true);
        assert_eq!(
            (line.as_str(), code),
            ("waiting: the agent is busy", 75),
            "{row}: {stderr}"
        );
        assert!(w.sent().is_empty(), "{row}: nothing typed");
    }
    let whole = beside(WAITING, "\u{276f}\u{a0}");
    for (row, screen) in [
        (
            "main alone",
            whole.replace("  \u{25ef} general-purpose  Some work   35s\n", ""),
        ),
        (
            "the list focused",
            whole.replace("  \u{23fa} main", "\u{276f} \u{23fa} main"),
        ),
    ] {
        assert_ne!(screen, whole, "{row}");
        let w = World::new("f");
        w.stands_beside_a_helper();
        w.shows(&screen);
        w.starts_on_enter("f1");
        let (line, stderr, code) = w.relay("f1", "hello", true);
        assert_eq!((line.as_str(), code), ("delivered", 0), "{row}: {stderr}");
    }
}

/// aries#s8007: a helper that finishes between the last look and the Enter starts a turn, so the
/// message is queued instead of starting one. The queue's own line in the transcript holds it, so
/// it is `delivered`.
#[test]
fn a_relay_queued_as_its_helper_finishes_is_delivered() {
    let w = World::new("q");
    w.stands_beside_a_helper();
    let queued = w.line(json!({"type": "queue-operation", "operation": "enqueue",
        "content": w.envelope("q1", "Aries", "some-box")}));
    std::fs::write(w.dir.join("append.jsonl"), queued).unwrap();
    let (line, stderr, code) = w.relay("q1", "hello", true);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
    assert_eq!(w.statuses(), ["typing", "delivered"]);
}

/// aries#s8007: a delivery that only the at-prompt witness let through says so on every line the
/// ledger holds of it, from the one written before the first byte, so that one which ends
/// `unknown` or `failed`, or whose relay dies, is counted too. No other delivery carries the mark.
#[test]
fn a_relay_typed_beside_a_background_helper_is_marked_in_the_ledger() {
    let marks = |w: &World| -> Vec<Option<Value>> {
        w.ledger()
            .iter()
            .map(|r| r.get("besideHelper").cloned())
            .collect()
    };
    let yes = Some(json!(true));
    let helper = || {
        let w = World::new("mk");
        w.stands_beside_a_helper();
        w
    };

    // Each of the two readings the witness lets through, together and alone.
    for (record, herdr) in [("busy", "working"), ("busy", "done"), ("idle", "working")] {
        let w = helper();
        w.record(record);
        w.herdr_says(herdr);
        w.starts_on_enter("mk1");
        let (line, stderr, code) = w.relay("mk1", "hello", true);
        assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
        assert_eq!(
            marks(&w),
            [yes.clone(), yes.clone()],
            "record {record}, herdr {herdr}"
        );
    }

    // Not seen to start, then found by a repeat: the settled line keeps it.
    let w = helper();
    let (line, stderr, code) = w.relay("mk2", "hello", true);
    assert_eq!(code, 4, "{line} {stderr}");
    assert_eq!(marks(&w), [yes.clone(), yes.clone()], "unknown");
    w.appends(&w.typed(&w.envelope("mk2", "Aries", "hong-devserver")));
    w.is_delivered("mk2", "seen late");
    assert_eq!(
        marks(&w),
        [yes.clone(), yes.clone(), yes.clone()],
        "settled"
    );

    // Left in the input, not sent: a dialog opened once the text was there.
    let w = helper();
    std::fs::write(w.dir.join("agent.after.json"), agent(&w.sid, "blocked")).unwrap();
    let (line, stderr, code) = w.relay("mk3", "hello", true);
    assert_eq!(code, 1, "{line} {stderr}");
    assert_eq!(w.statuses(), ["typing", "failed"]);
    assert_eq!(marks(&w), [yes.clone(), yes.clone()], "failed");

    // Killed as its first byte arrives: the one line there is has it.
    let w = helper();
    w.killed("mk4", "text");
    assert_eq!(marks(&w), [yes], "killed");

    // No mark on a delivery that needed no witness, whatever the transcript and screen say.
    for (record, herdr) in [("idle", "done"), ("shell", "idle")] {
        let w = helper();
        w.record(record);
        w.herdr_says(herdr);
        w.starts_on_enter("mk5");
        let (line, stderr, code) = w.relay("mk5", "hello", true);
        assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
        assert_eq!(marks(&w), [None, None], "record {record}, herdr {herdr}");
    }
}

/// aries#s8007: `busy` and `working` still wait unless both the transcript and the screen say the
/// session's own prompt stands.
#[test]
fn a_relay_waits_for_a_turn_running_beside_a_background_helper() {
    let w = World::new("m");
    w.stands_beside_a_helper();
    let held = |why: &str, what: &str| {
        let (line, stderr, code) = w.relay("m1", "hello", true);
        assert_eq!((line.as_str(), code), (why, 75), "{what}: {stderr}");
    };
    let empty = "\u{276f}\u{a0}";
    // Mid-turn, by the screen alone: a compaction writes nothing until it ends.
    w.shows(&beside(
        "\u{273d} Compacting conversation\u{2026} (6s)",
        empty,
    ));
    held("waiting: the agent is busy", "a spinner");
    w.shows(
        &beside(WAITING, empty).replace("manual mode on", "manual mode on \u{b7} esc to interrupt"),
    );
    held("waiting: the agent is busy", "esc to interrupt");
    // A helper's view: what is typed there goes to the helper.
    w.shows(&beside(
        WAITING,
        "\u{276f}\u{a0}\u{1b}[2mMessage @general-purpose\u{2026}\u{1b}[0m",
    ));
    held("waiting: the agent is busy", "a helper's view");
    // A record that reads idle leaves herdr's `working` to the same two witnesses.
    w.record("idle");
    held(
        "waiting: the agent is working (herdr)",
        "herdr alone, a helper's view",
    );
    w.record("busy");
    // By the transcript alone: a turn has started, and the screen has not drawn it yet.
    w.shows(&beside(WAITING, empty));
    w.appends(&w.typed("and another thing"));
    held(
        "waiting: the agent is busy",
        "a prompt after the turn's end",
    );
    assert!(w.sent().is_empty(), "nothing typed");
    assert!(w.ledger().is_empty(), "nothing kept");
    w.cache_untouched();
}

/// A turn that ended with background shells running and no helper reads `shell`, and is typed to
/// as it was, whatever the transcript's tail says of helpers.
#[test]
fn a_relay_to_a_session_with_a_background_shell_alone_is_delivered() {
    let w = World::new("s");
    w.record("shell");
    w.herdr_says("done");
    w.starts_on_enter("s1");
    let (line, stderr, code) = w.relay("s1", "hello", true);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
}

/// aries#s8007: every other guard holds at the prompt beside a helper as it does anywhere.
#[test]
fn a_relay_beside_a_background_helper_keeps_every_other_guard() {
    let w = World::new("g");
    w.stands_beside_a_helper();
    let held = |why: &str| {
        let (line, stderr, code) = w.relay("g1", "hello", true);
        assert_eq!((line, code), (format!("waiting: {why}"), 75), "{stderr}");
    };
    let dialog = "a question or a permission prompt is open in the session: answer it there first";
    w.shows(&beside(WAITING, "\u{276f}\u{a0}half a thought"));
    held("the session's input holds an unsent draft: send or clear it there first");
    // A dialog stands where the box was.
    w.shows("Some reply\n\n Do you want to proceed?\n \u{276f} 1. Yes\n   2. No\n");
    held(
        "the session's input box is not on screen (a dialog or a menu may be open): nothing was \
         typed",
    );
    w.shows(&beside(WAITING, "\u{276f}\u{a0}"));
    w.herdr_says("blocked");
    held(dialog);
    w.herdr_says("unknown");
    held("the agent is unknown (herdr)");
    w.herdr_says("working");
    // A record that says it waits.
    w.record("waiting");
    held("the agent is waiting");
    w.record("busy");
    let stop = |sig: &str| {
        let pid = w.pid.to_string();
        assert!(Command::new("kill")
            .args([sig, &pid])
            .status()
            .unwrap()
            .success());
    };
    std::fs::write(w.dir.join("stop.pid"), w.pid.to_string()).unwrap();
    let (line, stderr, code) = w.relay("g1", "hello", true);
    assert_eq!(code, 75, "{line} {stderr}");
    assert!(
        line.starts_with("waiting: the agent is suspended or in the background"),
        "{line}"
    );
    stop("-CONT");
    assert!(w.sent().is_empty(), "nothing typed");
    assert!(w.ledger().is_empty(), "nothing kept");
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
    assert!(!stderr.contains("unsent"), "a first run's words: {stderr}");
    w.stays_unknown("u1", "asked again");
    assert_eq!(w.sent().len(), 1, "typed once");

    // #s1215: the turn started after the proof's window had passed.
    w.appends(&w.typed(&w.envelope("u1", "Aries", "hong-devserver")));
    w.is_delivered("u1", "seen late");
    assert_eq!(w.statuses(), ["typing", "unknown", "delivered"]);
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

/// A paste as Claude Code records one of four lines or more.
fn pasted(text: &str) -> String {
    format!("\n\n<pasted_content id=\"608f\">\n{text}\n</pasted_content id=\"608f\">\n")
}

/// #s1215: killed after its Enter landed and before its second record, a relay asked again finds the
/// message in the transcript: delivered, nothing typed, and kept, so the next repeat answers from
/// the record with no transcript there to read.
#[test]
fn a_relay_killed_after_its_enter_is_delivered_when_asked_again() {
    let w = World::new("k");
    let turn = w.typed(&pasted(&w.envelope("k1", "Aries", "hong-devserver")));
    std::fs::write(w.dir.join("append.jsonl"), turn).unwrap();
    w.killed("k1", "proof");
    assert_eq!(w.sent().len(), 1, "the pane took the text");
    w.is_delivered("k1", "found in the transcript");
    assert_eq!(w.statuses(), ["typing", "delivered"]);
    let ledger = w.ledger();
    let mut kept = ledger[1].clone();
    kept["status"] = json!("typing");
    kept["updated"] = ledger[0]["updated"].clone();
    assert_eq!(kept, ledger[0], "the same record, settled");

    std::fs::remove_file(&w.transcript).unwrap();
    w.is_delivered("k1", "from the record");
    assert_eq!(w.statuses(), ["typing", "delivered"], "settled once");
    w.cache_untouched();
}

/// #s1215: killed before the pane took the text, or with the text in the input and no Enter, a
/// relay asked again types nothing, says the text may stand in the input, and leaves it there.
#[test]
fn a_relay_killed_before_its_enter_stays_unknown_and_types_nothing() {
    let w = World::new("t");
    w.killed("t1", "text");
    assert!(w.sent().is_empty(), "the pane took nothing");
    w.stays_unknown("t1", "killed before the text");

    let w = World::new("e");
    w.killed("e1", "enter");
    assert_eq!(w.sent().len(), 1, "the pane took the text");
    let draft = std::fs::read_to_string(w.dir.join("screen.txt")).unwrap();
    assert!(draft.contains("[Pasted text"), "it stands in the input");
    w.stays_unknown("e1", "killed before the Enter");
    assert_eq!(
        std::fs::read_to_string(w.dir.join("screen.txt")).unwrap(),
        draft,
        "nothing clears it"
    );
}

/// #s1215: only the envelope itself, as a prompt of the session's, from this sender, since the
/// typing, is the message. Each line here is one thing short of it, and the last is it.
#[test]
fn a_message_only_mentioned_or_another_senders_is_not_delivered() {
    let w = World::new("m");
    w.killed("m1", "enter");
    let ours = w.envelope("m1", "Aries", "hong-devserver");
    let mut early: Value = serde_json::from_str(&w.typed(&ours)).unwrap();
    early["timestamp"] = json!("2026-12-03T10:01:00.000Z");
    let mut undated = early.clone();
    undated.as_object_mut().unwrap().remove("timestamp");
    let mut helper: Value = serde_json::from_str(&w.typed(&ours)).unwrap();
    helper["isSidechain"] = json!(true);
    for (why, line) in [
        (
            "an agent's text",
            w.line(
                json!({"type": "assistant", "uuid": "a2", "message": {"role": "assistant",
                "content": [{"type": "text", "text": ours}]}}),
            ),
        ),
        (
            "a tool result",
            w.line(
                json!({"type": "user", "uuid": "u3", "message": {"role": "user",
                "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": ours}]}}),
            ),
        ),
        ("a prompt that quotes it", w.typed(&format!("see {ours}"))),
        ("the id alone", w.typed("what became of id=\"m1\" ?")),
        (
            "the same id from another box",
            w.typed(&w.envelope("m1", "Aries", "denali")),
        ),
        (
            "the same id from another name",
            w.typed(&w.envelope("m1", "hd-steward", "hong-devserver")),
        ),
        (
            "another id that starts the same",
            w.typed(&w.envelope("m12", "Aries", "hong-devserver")),
        ),
        (
            "this sender's next message, which names it",
            w.typed(
                &w.envelope("m2", "Aries", "hong-devserver")
                    .replace("hello", "did you get id=\"m1\" ?"),
            ),
        ),
        ("a sub-agent's prompt", format!("{helper}\n")),
        ("the id typed long before", format!("{early}\n")),
        ("a turn with no time", format!("{undated}\n")),
        ("a line cut short", {
            let whole = w.typed(&ours);
            whole[..whole.len() - 4].to_string()
        }),
    ] {
        w.appends(&line);
        w.stays_unknown("m1", why);
    }
    w.appends(&format!("\n{}", w.typed(&ours)));
    w.is_delivered("m1", "the message itself");
}

/// #s1215: the message in another session's transcript is not this session's turn, however exact.
#[test]
fn a_message_in_another_sessions_transcript_is_not_delivered() {
    let w = World::new("o");
    w.killed("o1", "enter");
    let own = std::fs::read_to_string(&w.transcript).unwrap();
    w.appends(&w.typed(&w.envelope("o1", "Aries", "hong-devserver")));
    let with_it = std::fs::read_to_string(&w.transcript).unwrap();
    let sid = format!("5e1a7940{}", &w.sid[8..]);
    let theirs = w.transcript.with_file_name(format!("{sid}.jsonl"));
    std::fs::write(&theirs, with_it.replace(&w.sid, &sid)).unwrap();
    std::fs::write(&w.transcript, own).unwrap();
    w.stays_unknown("o1", "in another session's transcript");
    std::fs::write(&w.transcript, with_it).unwrap();
    w.is_delivered("o1", "in its own");
}

/// #s1215: a message in the client's queue has not arrived, as the person may take it back or the
/// session end first: unknown, and nothing kept. Once the agent picks it up it has.
#[test]
fn a_message_still_queued_is_unknown_until_it_is_picked_up() {
    let w = World::new("q");
    w.killed("q1", "enter");
    let ours = pasted(&w.envelope("q1", "Aries", "hong-devserver"));
    let queue =
        |op: &str| w.line(json!({"type": "queue-operation", "operation": op, "content": ours}));
    w.appends(&queue("enqueue"));
    w.stays_unknown("q1", "queued");
    w.appends(&queue("remove"));
    w.stays_unknown("q1", "out of the queue, and no pickup");
    w.appends(
        &w.line(json!({"type": "attachment", "uuid": "p1", "attachment":
        {"type": "queued_command", "commandMode": "prompt", "origin": {"kind": "human"},
        "prompt": ours}})),
    );
    w.is_delivered("q1", "picked up");
    assert_eq!(w.statuses(), ["typing", "delivered"]);
}

/// #s1215: a transcript that is gone, or can't be read, proves nothing: unknown, as before.
#[test]
fn a_transcript_that_cannot_be_read_leaves_the_relay_unknown() {
    use std::os::unix::fs::PermissionsExt;
    let w = World::new("r");
    let turn = w.typed(&w.envelope("r1", "Aries", "hong-devserver"));
    std::fs::write(w.dir.join("append.jsonl"), turn).unwrap();
    w.killed("r1", "proof");
    let mode = |m| std::fs::Permissions::from_mode(m);
    std::fs::set_permissions(&w.transcript, mode(0o000)).unwrap();
    // Root reads it all the same: that half is then the missing file's alone.
    if std::fs::File::open(&w.transcript).is_err() {
        w.stays_unknown("r1", "unreadable");
    }
    std::fs::set_permissions(&w.transcript, mode(0o600)).unwrap();
    let away = w.dir.join("away.jsonl");
    std::fs::rename(&w.transcript, &away).unwrap();
    w.stays_unknown("r1", "gone");
    std::fs::rename(&away, &w.transcript).unwrap();
    w.is_delivered("r1", "back again");
}

/// #s1215: a relay held with its text in the input is `failed` for good, whatever the transcript
/// shows: someone may have pressed the Enter since, but no relay did.
#[test]
fn a_failed_relay_stays_failed_whatever_the_transcript_shows() {
    let w = World::new("h");
    w.killed("h1", "enter");
    let mut held = w.ledger()[0].clone();
    held["status"] = json!("failed");
    std::fs::write(w.dir.join("state/relayed.jsonl"), format!("{held}\n")).unwrap();
    w.appends(&w.typed(&w.envelope("h1", "Aries", "hong-devserver")));
    let (line, _, code) = w.relay("h1", "hello", true);
    assert_eq!(
        (line, code),
        (
            format!(
                "failed: typed before at {} and left in the input, not sent",
                w.typed_at()
            ),
            1
        )
    );
    assert_eq!(w.statuses(), ["failed"]);
}

/// #s1215: repeats at once each answer delivered, and one of them keeps it.
#[test]
fn two_repeats_at_once_settle_a_killed_relay_once() {
    let w = World::new("b");
    let turn = w.typed(&w.envelope("b1", "Aries", "hong-devserver"));
    std::fs::write(w.dir.join("append.jsonl"), turn).unwrap();
    w.killed("b1", "proof");
    let repeats: Vec<Child> = (0..4)
        .map(|_| w.start(&w.name, "b1", "hello", true))
        .collect();
    for repeat in repeats {
        let (line, stderr, code) = World::answer(repeat);
        assert_eq!(
            (line, code),
            (format!("delivered: already, at {}", w.typed_at()), 0),
            "{stderr}"
        );
    }
    assert_eq!(w.statuses(), ["typing", "delivered"]);
    assert_eq!(w.sent().len(), 1);
}

/// #s1215: a repeat that finds the message while the first relay still reads for its proof keeps
/// `delivered`, and the first, which never sees it (the transcript was written again, shorter),
/// lets that stand and says delivered too.
#[test]
fn a_relay_that_ends_after_its_repeat_lets_the_delivered_stand() {
    let w = World::new("w");
    w.appends(&w.line(json!({"type": "assistant", "uuid": "a2", "message":
        {"role": "assistant", "content": [{"type": "text", "text": "x".repeat(4096)}]}})));
    let first = w.start(&w.name, "w1", "hello", true);
    let deadline = Instant::now() + Duration::from_secs(60);
    while !w.calls().contains("pane send-keys") {
        assert!(Instant::now() < deadline, "the first never pressed Enter");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::write(&w.transcript, "").unwrap();
    w.appends(&w.typed(&w.envelope("w1", "Aries", "hong-devserver")));
    let (line, stderr, code) = w.relay("w1", "hello", true);
    let already = format!("delivered: already, at {}", w.typed_at());
    assert_eq!((line, code), (already, 0), "{stderr}");
    assert_eq!(w.statuses(), ["typing", "delivered"], "the first goes on");
    let (line, stderr, code) = World::answer(first);
    assert_eq!((line.as_str(), code), ("delivered", 0), "{stderr}");
    assert_eq!(w.statuses(), ["typing", "delivered"], "it stands");
    assert_eq!(w.sent().len(), 1);
}

/// #s1215: a relay past its first look at the ledger that finds the id's record only as it is about
/// to type (another relay of the id typed and was killed meanwhile) is a repeat too: it types
/// nothing and looks in the transcript.
#[test]
fn a_relay_that_meets_a_killed_ones_record_as_it_types_is_a_repeat() {
    let w = World::new("c");
    let turn = w.typed(&w.envelope("c1", "Aries", "hong-devserver"));
    std::fs::write(w.dir.join("append.jsonl"), turn).unwrap();
    let theirs = json!({"fromBox": "hong-devserver", "fromName": "Aries", "id": "c1",
        "sid": w.sid, "at": "@NOW@", "status": "typing", "updated": "@NOW@"});
    std::fs::write(w.dir.join("race.jsonl"), format!("{theirs}\n")).unwrap();
    let (line, stderr, code) = w.relay("c1", "hello", true);
    assert_eq!(
        (line, code),
        (format!("delivered: already, at {}", w.typed_at()), 0),
        "{stderr}"
    );
    assert!(w.sent().is_empty(), "nothing typed");
    assert_eq!(w.statuses(), ["typing", "delivered"]);
}
