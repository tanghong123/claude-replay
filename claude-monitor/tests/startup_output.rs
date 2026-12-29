//! #s204: a paired monitor started where no person reads its output — as its LaunchAgent runs it,
//! both streams appended to one log file — writes no token there, on a fresh start or on the
//! hand-off to a monitor already running. The pure rule is `control::printed_url`'s test; this is
//! the binary, so a print site that bypasses the rule fails here. What else a start owes stands here
//! too, such as a page that answers at once (#s1319).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cm-startup-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The monitor with every store, state and cache root inside `base`, its output in `log` (one
/// file for both streams, as launchd's StandardOutPath and StandardErrorPath name one file),
/// started with `--pair` when `pair`.
fn monitor(base: &Path, log: &Path, port: u16, pair: bool) -> Command {
    let out = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap();
    let err = out.try_clone().unwrap();
    let stores = base.join("stores");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_agent-monitor"));
    if pair {
        cmd.arg("--pair");
    }
    cmd.args(["--no-open", "--port", &port.to_string()])
        .env("HOME", base.join("home"))
        .env("XDG_CONFIG_HOME", base.join("config"))
        .env("XDG_STATE_HOME", base.join("xdg-state"))
        .env("XDG_CACHE_HOME", base.join("xdg-cache"))
        .env("AGENT_MONITOR_STATE", base.join("state"))
        .env("CLAUDE_MONITOR_STATE", base.join("state"))
        .env("AGENT_MONITOR_CACHE", base.join("cache"))
        .env("CLAUDE_MONITOR_CACHE", base.join("cache"))
        .env("CLAUDE_PROJECTS_DIR", stores.join("claude"))
        .env("CLAUDE_SCRATCH_ROOT", stores.join("claude-scratch"))
        .env("CODEX_HOME", stores.join("codex"))
        .env("CODEX_SESSIONS_DIR", stores.join("codex/sessions"))
        .env("QODER_PROJECTS_DIR", stores.join("qoder"))
        .env("QODER_SCRATCH_ROOT", stores.join("qoder-scratch"))
        .env("QODERWORK_PROJECTS_DIR", stores.join("qoderwork"))
        .env("QODERWORK_DB", stores.join("qoderwork.db"))
        .env("QWENWORK_PROJECTS_DIR", stores.join("qwenwork"))
        .env("ANTIGRAVITY_CLI_HOME", stores.join("antigravity"))
        .env("QWENWORK_DB", stores.join("qwenwork.db"))
        .env_remove("CODEX_NATIVE_SERVER_URL")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    cmd
}

/// The port a case starts its monitor on: 0, so the system picks one as the monitor binds it, and
/// [`serving_port`] reads which. A port picked before the start can be another program's by the time
/// the monitor asks for it (#s1404).
const ANY_PORT: u16 = 0;

/// The port of the monitor that writes `log`, once it says where it serves.
fn serving_port(log: &Path) -> u16 {
    let said = "agent-monitor serving http://127.0.0.1:";
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        // The line can be read half written: a number counts once the slash after it is there.
        let port = text
            .split_once(said)
            .and_then(|(_, rest)| rest.split_once('/'))
            .map(|(port, _)| port.parse().expect("a port in the serving line"));
        if let Some(port) = port {
            return port;
        }
        assert!(
            Instant::now() < deadline,
            "the monitor never said it was serving; its log: {text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Kills the serving monitor however the test ends, so a failed assertion strands nothing.
struct Reap(std::process::Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_paired_monitor_writes_no_token_to_a_log() {
    let base = scratch("paired");
    let log = base.join("agent-monitor.log");
    let serving = Reap(monitor(&base, &log, ANY_PORT, true).spawn().unwrap());
    let port = serving_port(&log);

    let deadline = Instant::now() + Duration::from_secs(60);
    let started = loop {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains("agent-monitor serving") && text.lines().count() >= 3 {
            break text;
        }
        assert!(
            Instant::now() < deadline,
            "the monitor never said it was serving; its log: {text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };

    // The hand-off: a second start finds the first and prints where it is, then exits.
    let handoff_log = base.join("handoff.log");
    let status = monitor(&base, &handoff_log, port, true).status().unwrap();
    assert!(status.success(), "the hand-off exited with {status}");
    let handoff = std::fs::read_to_string(&handoff_log).unwrap();
    drop(serving);
    // #s604: the running monitor was paired with this token, so the hand-off says nothing more.
    assert!(
        !handoff.contains("was started without this token"),
        "the hand-off to a monitor paired with the token said it was not: {handoff}"
    );

    let token = std::fs::read_to_string(base.join("state/auth-token")).unwrap();
    let token = token.trim();
    assert!(!token.is_empty(), "--pair minted no token");
    let url = format!("http://127.0.0.1:{port}/");
    for (what, text) in [("start", &started), ("hand-off", &handoff)] {
        // Neither the token nor any part of a tokened URL, so the check holds without echoing it.
        assert!(
            !text.contains(token),
            "the {what} wrote the token to its log"
        );
        assert!(
            !text.contains("?token="),
            "the {what} wrote a tokened URL to its log"
        );
        assert!(
            text.lines().any(|l| l.trim() == url),
            "the {what} printed no bare URL on a line of its own: {text}"
        );
        assert!(
            text.contains("agent-monitor --pair` in a terminal"),
            "the {what} did not say where the token is: {text}"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// #s938: a second start asked for another port opens the monitor already serving the root, and
/// says so: the running monitor's address, its cache root, that the port asked for was not used
/// (nothing serves it afterwards), and the command for a separate monitor under a root of its own.
#[test]
fn a_second_start_on_another_port_says_which_monitor_it_opened() {
    let base = scratch("handoff-port");
    let log = base.join("agent-monitor.log");
    let serving = Reap(monitor(&base, &log, ANY_PORT, true).spawn().unwrap());
    let port = serving_port(&log);
    // Free as it is picked, so it is never the running monitor's.
    let asked = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    // stderr and stdout apart: the notes are stderr's, and stdout stays the one address line a
    // caller reads.
    let handoff_log = base.join("handoff.log");
    let handoff_out = base.join("handoff.out");
    let mut second = monitor(&base, &handoff_log, asked, true);
    second.stdout(std::fs::File::create(&handoff_out).unwrap());
    let status = second.status().unwrap();
    let handoff = std::fs::read_to_string(&handoff_log).unwrap();
    let out = std::fs::read_to_string(&handoff_out).unwrap();
    // Nothing answers at the port asked for: the hand-off served nothing. Another program's own
    // connection may hold the number by now, which a bind would take for a server (#s1404).
    let served = std::net::TcpStream::connect(("127.0.0.1", asked)).is_ok();
    drop(serving);
    eprintln!("{handoff}");
    assert!(
        status.success(),
        "the hand-off exited with {status}: {handoff}"
    );
    let root = base.join("cache");
    for said in [
        format!("agent-monitor is already running — opening http://127.0.0.1:{port}/"),
        format!("It serves the cache root {}:", root.display()),
        format!("--port {asked} was not used"),
        format!(
            "AGENT_MONITOR_CACHE='{}-2' agent-monitor --port {asked}",
            root.display()
        ),
    ] {
        assert!(
            handoff.contains(&said),
            "the hand-off did not say {said:?}: {handoff}"
        );
    }
    assert!(
        !served,
        "something serves the port the hand-off was asked for, {asked}"
    );
    assert_eq!(
        out,
        format!("http://127.0.0.1:{port}/\n"),
        "the hand-off's stdout is not the one address line"
    );
    let token = std::fs::read_to_string(base.join("state/auth-token")).unwrap();
    assert!(
        !handoff.contains(token.trim()) && !out.contains(token.trim()),
        "the hand-off wrote the token to its log"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// #s1319: the page answers while the kept tails are still being checked. One record is a fifo, so
/// the check stands there until the case lets it go: a monitor that checks before it opens its port
/// never serves. Let go, the check goes on, and a record whose transcript is gone goes.
#[cfg(unix)]
#[test]
fn the_page_answers_before_the_kept_tails_are_checked() {
    let base = scratch("kept-tails");
    let tails = base.join("cache/decoded-tails");
    std::fs::create_dir_all(&tails).unwrap();
    let there = base.join("there.jsonl.zst");
    std::fs::write(&there, "-").unwrap();
    let record = |name: &str, transcript: &Path| {
        let head = serde_json::json!({
            "v": 1, "path": transcript, "compressed_len": 1, "mtime_ns": "1",
            "len": 0, "head_len": 0, "start": 0,
        });
        let record = tails.join(name);
        std::fs::write(&record, format!("{head}\n")).unwrap();
        record
    };
    let kept = record("kept.tail", &there);
    let gone = record("gone.tail", &base.join("gone.jsonl.zst"));
    let held = tails.join("held.tail");
    assert!(Command::new("mkfifo")
        .arg(&held)
        .status()
        .unwrap()
        .success());

    let log = base.join("agent-monitor.log");
    let serving = Reap(monitor(&base, &log, ANY_PORT, false).spawn().unwrap());
    let port = serving_port(&log);
    let page = http(
        port,
        &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
        "",
    );
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");

    let deadline = Instant::now() + Duration::from_secs(60);
    while gone.exists() {
        assert!(Instant::now() < deadline, "the check never went on");
        // Opened for both, a fifo keeps nobody waiting; closed again, its reader is at the end.
        let both = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&held);
        drop(both);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(kept.exists(), "its transcript is there");
    drop(serving);
    let _ = std::fs::remove_dir_all(&base);
}

/// One request to the monitor at `port`, its whole reply as text.
fn http(port: u16, head: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let length = format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(format!("{head}{length}{body}").as_bytes())
        .unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    raw
}

/// Wait for the log at `log` to hold `said`; its text.
fn wait_for(log: &Path, said: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if text.contains(said) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "the monitor never said {said:?}; its log: {text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// An unpaired monitor the cases below pair while it runs (#s619): the token alone admits once it
/// is paired, on Linux as on macOS (`AGENT_MONITOR_TOKEN_ONLY`), no dialog is raised, and nothing
/// relays to its port, which comes with it.
fn unpaired_monitor(base: &Path, log: &Path) -> (Reap, u16) {
    let mut cmd = monitor(base, log, ANY_PORT, false);
    cmd.env("AGENT_MONITOR_TOKEN_ONLY", "1")
        .env("AGENT_MONITOR_PAIR_DIALOG", "0")
        .env_remove("AGENT_MONITOR_TRUSTED_HOSTS");
    let serving = Reap(cmd.spawn().unwrap());
    let port = serving_port(log);
    // Admitted while unpaired, once its first read of the tailnet has said no relay reaches it.
    let deadline = Instant::now() + Duration::from_secs(30);
    let bare = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    loop {
        let page = http(port, &bare, "");
        if page.starts_with("HTTP/1.1 200") {
            assert!(page.contains(r#"data-paired="false""#), "{page}");
            break;
        }
        assert!(Instant::now() < deadline, "never admitted unpaired: {page}");
        std::thread::sleep(Duration::from_millis(200));
    }
    (serving, port)
}

/// The cookie the token in a request is swapped for (a 302 to the same page), which then admits.
fn cookie_for(port: u16, token: &str) -> String {
    let swap = http(
        port,
        &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n"),
        "",
    );
    swap.lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .and_then(|c| c.split(';').next())
        .filter(|c| c.starts_with("cmauth-") && c.ends_with(&format!("={token}")))
        .unwrap_or_else(|| {
            panic!(
                "the token was not swapped for the cookie: {}",
                swap.lines().next().unwrap_or("")
            )
        })
        .to_string()
}

/// What the paired monitor answers: no token refused, the token admitted to a page that says it is
/// paired, and `/pair` answered as a paired monitor answers it.
fn assert_paired_now(port: u16, token: &str) {
    let bare = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    let refused = http(port, &bare, "");
    assert!(
        refused.starts_with("HTTP/1.1 401"),
        "the paired monitor admitted a request with no token: {}",
        refused.lines().next().unwrap_or("")
    );
    let cookie = cookie_for(port, token);
    let page = http(
        port,
        &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {cookie}\r\n"),
        "",
    );
    assert!(
        page.starts_with("HTTP/1.1 200") && page.contains(r#"data-paired="true""#),
        "the page does not say the monitor is paired: {}",
        page.lines().next().unwrap_or("")
    );
    let pair = http(
        port,
        &format!("GET /pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
        "",
    );
    assert!(
        pair.contains("Pairing lets this browser read the monitor")
            && !pair.contains("pairs the monitor too"),
        "/pair does not answer as a paired monitor's: {pair}"
    );
}

/// #s619 (it was #s604's restart note): `--pair` handed off to a monitor that started unpaired
/// pairs the running monitor at once. The hand-off opens it with the token, as for any paired
/// monitor, and says nothing about a restart; the serving monitor says it is now paired; neither
/// writes the token to its log.
#[test]
fn a_pair_handed_to_an_unpaired_monitor_pairs_it_at_once() {
    let base = scratch("unpaired");
    let log = base.join("agent-monitor.log");
    let (serving, port) = unpaired_monitor(&base, &log);
    assert!(
        !base.join("state/auth-token").exists(),
        "the unpaired monitor minted a token"
    );

    let handoff_log = base.join("handoff.log");
    let status = monitor(&base, &handoff_log, port, true).status().unwrap();
    assert!(status.success(), "the hand-off exited with {status}");
    let handoff = std::fs::read_to_string(&handoff_log).unwrap();
    let token = std::fs::read_to_string(base.join("state/auth-token")).unwrap();
    let token = token.trim().to_string();
    assert!(!token.is_empty(), "--pair minted no token");
    assert_paired_now(port, &token);
    let served = wait_for(&log, "agent-monitor is now paired");
    drop(serving);
    assert!(served.contains("its token file appeared"), "{served}");
    assert!(
        !handoff.contains("was started without this token") && !handoff.contains("Restart"),
        "the hand-off said the running monitor needs a restart: {handoff}"
    );
    // The token is handed on, and kept out of this log: the note says where it is.
    assert!(
        handoff.contains("agent-monitor --pair` in a terminal"),
        "the hand-off did not hand on the token: {handoff}"
    );
    for (what, text) in [("hand-off", &handoff), ("serving monitor", &served)] {
        assert!(
            !text.contains(&token),
            "the {what} wrote the token to its log"
        );
        assert!(
            !text.contains("?token="),
            "the {what} wrote a tokened URL to its log"
        );
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// #s619: on a monitor that started unpaired, a browser on this machine pairs from the page, and
/// that pairs the running monitor: `/pair` says so before it asks, the code (here from the state
/// dir, as `--pair-code` would print it; no dialog is raised) creates the token file at 0600 and
/// sets the cookie that carries it, and from then on the monitor requires the token, its page says
/// it is paired, `/pair` answers as a paired monitor's, and its log says it is now paired.
#[test]
fn an_unpaired_monitor_is_paired_from_its_page_at_once() {
    let base = scratch("from-the-page");
    let log = base.join("agent-monitor.log");
    let (serving, port) = unpaired_monitor(&base, &log);
    let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
    let page = http(
        port,
        &format!("GET /pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
        "",
    );
    assert!(
        page.starts_with("HTTP/1.1 200")
            && page.contains("Pairing this browser pairs the monitor too")
            && page.contains("requires pairing for every browser and tool that reaches it"),
        "{page}"
    );
    let ask = http(port, &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"), "");
    assert!(ask.contains(r#""shown":"terminal""#), "{ask}");
    let codes = std::fs::read_to_string(base.join("state/page-codes")).unwrap();
    let code = codes
        .lines()
        .find_map(|l| l.strip_prefix("code "))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("a page code waits")
        .to_string();
    assert!(!ask.contains(&code), "never in the reply");
    let paired = http(port, &format!("POST /api/pair HTTP/1.1\r\n{here}"), &code);
    assert!(paired.starts_with("HTTP/1.1 200"), "{paired}");
    let token_path = base.join("state/auth-token");
    let token = std::fs::read_to_string(&token_path).unwrap();
    let token = token.trim().to_string();
    assert_eq!(token.len(), 64, "a token was minted");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&token_path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "owner-only");
    }
    assert!(
        paired
            .lines()
            .any(|l| l.starts_with("Set-Cookie: cmauth-") && l.contains(&format!("={token};"))),
        "the cookie carries the token the file holds"
    );
    assert_paired_now(port, &token);
    let served = wait_for(&log, "agent-monitor is now paired");
    drop(serving);
    assert!(
        served.contains("a browser on this machine paired from the page"),
        "{served}"
    );
    assert!(
        !served.contains(&token),
        "the monitor wrote the token to its log"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// #s1409: a monitor that let the system pick its port reads what relays to that port. A stand-in
/// `tailscale`, first on its PATH, relays the tailnet's name to the port the monitor's log names, or
/// to another, and only a name relayed to the monitor is one of its own: a write under it is answered
/// as one on the loopback is.
#[cfg(unix)]
#[test]
fn a_monitor_on_a_picked_port_knows_the_tailnet_name_relayed_to_it() {
    for (name, target, own) in [
        ("relay-elsewhere", "9", false),
        ("relay-here", "$served", true),
    ] {
        let base = scratch(name);
        let log = base.join("agent-monitor.log");
        let (bin, answered) = (base.join("bin"), base.join("answered"));
        std::fs::create_dir_all(&bin).unwrap();
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = status ]; then
  echo '{{"Self":{{"DNSName":"box.tail0.ts.net."}}}}'
  exit 0
fi
served=
while [ -z "$served" ]; do
  sleep 0.05
  served=$(sed -n 's|.*serving http://127.0.0.1:\([0-9]*\)/.*|\1|p' '{log}')
done
echo '{{"TCP":{{"443":{{"HTTPS":true}}}},"Web":{{"box.tail0.ts.net:443":{{"Handlers":{{"/":{{"Proxy":"http://127.0.0.1:'"{target}"'"}}}}}}}}}}'
: > '{answered}'
"#,
            log = log.display(),
            answered = answered.display(),
        );
        // Copied into place by a child: written by this process and run at once, Linux can find it
        // still open for writing in another test's child ("Text file busy").
        std::fs::write(base.join("tailscale.sh"), script).unwrap();
        for (tool, args) in [
            ("cp", ["../tailscale.sh", "tailscale"]),
            ("chmod", ["755", "tailscale"]),
        ] {
            let done = Command::new(tool).args(args).current_dir(&bin).status();
            assert!(done.unwrap().success(), "{tool}");
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::iter::once(bin.clone()).chain(std::env::split_paths(&path));
        let mut cmd = monitor(&base, &log, ANY_PORT, true);
        cmd.env("PATH", std::env::join_paths(path).unwrap())
            .env_remove("AGENT_MONITOR_TRUSTED_HOSTS");
        let serving = Reap(cmd.spawn().unwrap());
        let port = serving_port(&log);
        let token = std::fs::read_to_string(base.join("state/auth-token")).unwrap();
        let cookie = cookie_for(port, token.trim());
        // A send that names no session: refused for that, once the Host is the monitor's own.
        let write = |host: &str| {
            let head = format!("POST /api/send HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n");
            let answer = http(port, &head, "{}");
            let (head, body) = answer.split_once("\r\n\r\n").expect("a reply");
            format!("{} {body}", head.lines().next().unwrap_or(""))
        };
        let here = write(&format!("127.0.0.1:{port}"));
        let deadline = Instant::now() + Duration::from_secs(60);
        while !answered.exists() {
            assert!(Instant::now() < deadline, "tailscale was never asked");
            std::thread::sleep(Duration::from_millis(50));
        }
        if own {
            loop {
                let relayed = write("box.tail0.ts.net");
                if relayed == here {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "the name relayed to it is not its own: {relayed}, and on the loopback {here}"
                );
                std::thread::sleep(Duration::from_millis(200));
            }
        } else {
            // The answer is taken in within these.
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(100));
                let relayed = write("box.tail0.ts.net");
                assert!(
                    relayed.starts_with("HTTP/1.1 403") && relayed != here,
                    "a name relayed to another port is taken for its own: {relayed}"
                );
            }
        }
        drop(serving);
        let _ = std::fs::remove_dir_all(&base);
    }
}
