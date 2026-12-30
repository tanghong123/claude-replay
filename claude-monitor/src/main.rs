//! `agent-monitor` — every agent session on this machine, one page, over loopback HTTP
//! (#98). The page is the Codex-style app shell over the `/pull` + `/records` protocol; the
//! classic rail-and-iframe page it once switched with is retired (#s98).
//!
//! Read-only, loopback only (§11). No fold on the index path (R7), no background sweep
//! (§3): a session's durable entry is written by VISITING it, and the list's counters read
//! that entry's meta stream lock-free.

#[cfg(all(unix, feature = "codex-native"))]
mod shutdown;

use claude_monitor::control::{
    ensure_token, printed_url, read_token, running_takes_token, set_passcode_interactive,
    stale_pairing_note, tokened_url, withheld_token_note, Attempts,
};
use claude_monitor::index;

use anyhow::{Context, Result};
use claude_monitor::root_claim::{self, Claimed, Holder};
use claude_replay_core::Agent;
use claude_replay_html::{RootLock, ServiceConfig};
use claude_replay_present::cache::Presentation;
use std::io::IsTerminal;
use std::sync::Arc;

/// The stable default port (§11): the monitor is a bookmarkable place.
const DEFAULT_PORT: u16 = 2727;

/// Open `url` in the default browser (best-effort; never fails the run). Both the normal start
/// and the hand-off to a running monitor go through here — the user asked for a monitor, and
/// which process ends up serving it is not their problem.
fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let prog = "open";
    #[cfg(target_os = "windows")]
    let prog = "explorer";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let prog = "xdg-open";
    let _ = std::process::Command::new(prog)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Reclaim the scratch locations this crate used before #162, once.
///
/// `$TMPDIR/claude-monitor` (pre-#161) and `<root>/scratch/<pid>` (pre-#162). Nothing reads
/// either any more. `remove_dir` — not `_all` — on the temp parent, so anything unexpected
/// there is left for a person rather than deleted by a tool.
fn reclaim_legacy_scratch() {
    let legacy = std::env::temp_dir().join("claude-monitor");
    if let Ok(entries) = std::fs::read_dir(&legacy) {
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".records") {
                let _ = std::fs::remove_file(e.path());
            } else if name.parse::<u32>().is_ok() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let _ = std::fs::remove_dir(&legacy);
}

/// `--help`. Two columns for the flags, one paragraph per topic, and every line inside 80
/// so it reads in a default terminal instead of wrapping into a wall — the shape
/// `agent-monitor-fleet` already uses. The literal is flush-left on purpose: indenting it to
/// match the code would put that indentation in the output.
fn help_text() -> String {
    format!(
        "\
agent-monitor — every agent session on this machine, one page over loopback HTTP

USAGE:
  agent-monitor [--pair] [--port N] [--agents LIST] [--no-open]
  agent-monitor --set-passcode
  agent-monitor --pair-phone [--port N] [--url ADDRESS] [--yes]
  agent-monitor --pair-code
  agent-monitor --version
  agent-monitor --codex-server-url URL --codex-allowed-root PATH [--no-open]
  agent-monitor relay --to NAME --from-name NAME --from-box BOX --id ID
                --task TASK --note TIME --reply TEXT [--wait SECONDS] < body

  --pair            Require a token to reach the monitor — a 0600 secret, minted
                    once. Run it on a SHARED machine; in a terminal it prints
                    the URL to open (never into a log or a pipe), and a plain
                    `agent-monitor` then keeps requiring that token.
  --port N          Serve on N instead of {DEFAULT_PORT}.
  --agents LIST     Only these agents: claude, codex, qoder, qoderwork,
                    qwenwork, antigravity (agy).
  --no-open         Print the URL instead of opening a browser.
  --codex-server-url URL
                    Default: ws://127.0.0.1:4500 (Bearer authentication).
                    Explicit Unix sharing: unix:// (in Codex home), or
                    unix:///path.sock. Other ports: ws://127.0.0.1:PORT.
                    Configuring an endpoint does not start a server.
                    Enable Write mode, then Codex native in the browser.
  --codex-allowed-root PATH
                    Allow host directories below PATH; repeat for more roots.
  --codex-state-file PATH
                    Store durable action receipts here (default: state dir).
  --pair-phone      Let a phone on your tailnet into a PAIRED monitor. Finds
                    the `tailscale serve` address for this monitor (or says
                    how to serve it), confirms it, then prints a QR code and
                    a short code: single-use, for five minutes. The token
                    itself is never shown. --url ADDRESS names the address;
                    --yes skips the question.
  --pair-code       Print the code that pairs a browser on THIS machine to the
                    monitor (one not yet paired is paired by it): the one its
                    page asked for, or a new one.
                    The page's \"Pair this browser\" shows it in a dialog on a
                    Mac; this is the way where no dialog can show (Linux, an
                    ssh tunnel). Prints only to a terminal; single-use, for
                    five minutes.
  --set-passcode    Set (or clear) the passcode that granting injection into a
                    live session requires — a speed bump for an unlocked,
                    unattended machine. Terminal-only on purpose, so an open
                    browser cannot lift the gate meant to stop it.

RELAY:
  `relay` types one message, the body on stdin (at most 2,000 characters),
  into the live Claude session on THIS Mac whose name (--name, /rename) is
  NAME, as an envelope the agent reads as another session's message. Only
  while the agent is idle, its input empty and no dialog open. It asks no
  pane grant: whoever can run it already acts as this Mac's own user.
  --wait S tries again every 5 s for up to S seconds. A repeat of an --id
  types nothing and says what the first came to. Prints ONE line: delivered
  (exit 0), waiting: (75), failed: (1), unknown: (4, typed but not seen to
  start); a usage error exits 2.
  Over ssh, run it through a login shell (`zsh -lc '…'`) or with
  /opt/homebrew/bin on PATH, where herdr and tmux are.

Serves http://127.0.0.1:{DEFAULT_PORT} — loopback only.
Codex native is optional and starts only after an explicit browser action.

CACHE ROOT:
  $AGENT_MONITOR_CACHE, else $CLAUDE_MONITOR_CACHE (legacy, still honored). With
  neither set, an existing ~/.cache/claude-monitor keeps being used and a fresh
  install creates ~/.cache/agent-monitor. Never the viewer's own root.
  One monitor runs per root: a second start opens the one running, and its
  --port is not used. A separate monitor needs a root of its own.

PROCESS RECOGNITION:
  Built-in basenames: claude, codex, qoderwork, qoder, qwenwork, qwenworkcn,
                      agy, antigravity.
  Extend that set with $AGENT_MONITOR_AGENT_PATTERNS, comma-separated:

    basename:<name>     match the executable's own name
    argv:<substring>    match anywhere in the command line (wrapper launches)
    <name>              bare, the same as basename:<name>

  e.g. AGENT_MONITOR_AGENT_PATTERNS=\"argv:npx codex,basename:my-agent\"
"
    )
}

/// #s938: what a start that hands off to the running monitor says under its address. Which
/// monitor it reused: the one serving this cache root, since one monitor runs per root (#160) and
/// a second start opens it (#166). The `--port` it was asked for, when that is not the running
/// one's port, which it therefore did not use. And how to run a separate monitor: under a root of
/// its own, `$AGENT_MONITOR_CACHE`. The lock stays one writer per root: a port of its own never
/// means a root of its own (agent-metrics#s1827, its ruling R7).
fn handoff_notes(running: &str, root: &std::path::Path, asked_port: Option<u16>) -> Vec<String> {
    let running_port = port_of(running);
    let mut notes = vec![format!(
        "  It serves the cache root {}: one monitor runs per root, so this start opened it.",
        root.display()
    )];
    let unused = asked_port.filter(|p| Some(*p) != running_port);
    if let Some(p) = unused {
        notes.push(format!(
            "  --port {p} was not used: the running monitor keeps its own address."
        ));
    }
    // The example names a port the running monitor does not hold: the one asked for, else the
    // next one up.
    let example = unused
        .or_else(|| running_port.and_then(|r| r.checked_add(1)))
        .unwrap_or(DEFAULT_PORT + 1);
    // The separate root is the root's sibling, named from its folder: a string suffix would put it
    // inside the running monitor's own root when the root was given with a trailing slash.
    let separate = match root.file_name() {
        Some(name) => root.with_file_name(format!("{}-2", name.to_string_lossy())),
        None => root.join("agent-monitor-2"),
    };
    notes.push(format!(
        "  To run a separate monitor, give it a root of its own: \
         AGENT_MONITOR_CACHE={} agent-monitor --port {example}",
        shell_quoted(&separate.display().to_string())
    ));
    notes
}

/// A word a POSIX shell reads back as `s`, so a command printed for pasting survives a path with
/// spaces, `$` or a quote of its own.
fn shell_quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The port in a monitor's address (`http://127.0.0.1:2727/`).
fn port_of(url: &str) -> Option<u16> {
    let authority = url.split("://").nth(1)?.split('/').next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

fn parse_agent_name(name: &str) -> Result<Agent> {
    match name.trim().to_ascii_lowercase().as_str() {
        "claude" => Ok(Agent::CLAUDE),
        "codex" => Ok(Agent::CODEX),
        "qoder" => Ok(Agent::QODER),
        "qoderwork" => Ok(Agent::QODERWORK),
        "qwenwork" | "qwenworkcn" => Ok(Agent::QWENWORK),
        "antigravity" | "agy" => Ok(Agent::ANTIGRAVITY),
        other => anyhow::bail!("unknown agent {other:?}"),
    }
}

fn main() -> Result<()> {
    // #s819: `relay` is a command of its own, run before anything the monitor does at start (the
    // root claim, the scratch wipe, the hide list's migration): it prints one line and exits
    // with its own status.
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("relay") {
        std::process::exit(claude_monitor::relay::main(&argv[1..]));
    }
    let mut port = DEFAULT_PORT;
    // #s938: a hand-off to a running monitor says when the port it was asked for went unused.
    let mut port_given = false;
    let mut only: Vec<Agent> = Vec::new();
    let mut open_browser = true;
    let mut do_pair = false;
    let mut codex_server_url: Option<String> = None;
    let mut codex_allowed_roots: Vec<std::path::PathBuf> = Vec::new();
    let mut codex_state_file: Option<std::path::PathBuf> = None;
    let mut pair_phone: Option<(Option<String>, bool)> = None;
    let mut pair_code = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            // `--pair` (§4.2): mint the 0600 token if absent, then run enforcing it — the
            // shared-Mac gate. A FLAG, to match this CLI's `--port`/`--agents`/`--no-open`
            // shape: pairing modifies the run (it keeps serving), it is not a separate
            // command that acts and exits. `pair` is accepted as a friendly alias.
            "--pair" | "pair" => do_pair = true,
            // Set (or clear) the injection passcode and EXIT — the grant gate for #133. A
            // terminal-only action ON PURPOSE: setting it needs shell access, so an open
            // browser cannot reset the gate it is meant to defend against.
            "--set-passcode" | "set-passcode" => return set_passcode_interactive(),
            // #11: pair a phone through `tailscale serve` by a one-time code, and EXIT. Runs
            // after the loop, since `--port` says which serve entry is this monitor's.
            "--pair-phone" | "pair-phone" => pair_phone = Some(pair_phone.unwrap_or((None, false))),
            // #s618: print the page code a browser on this machine types, and EXIT.
            "--pair-code" | "pair-code" => pair_code = true,
            "--url" => {
                let u = args
                    .next()
                    .context("--url needs the address the phone should open")?;
                pair_phone = Some((Some(u), pair_phone.map(|p| p.1).unwrap_or(false)));
            }
            "--yes" | "-y" => {
                pair_phone = Some((pair_phone.and_then(|p| p.0), true));
            }
            "--port" => {
                port = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .context("--port needs a number")?;
                port_given = true;
            }
            "--agents" => {
                // R1's narrowing axis: e.g. `--agents claude,codex`.
                let v = args.next().context("--agents needs a list")?;
                for name in v.split(',') {
                    only.push(parse_agent_name(name)?);
                }
            }
            "--no-open" => open_browser = false,
            "--codex-server-url" => {
                codex_server_url = Some(args.next().context("--codex-server-url needs a URL")?);
            }
            "--codex-allowed-root" => {
                codex_allowed_roots.push(
                    args.next()
                        .context("--codex-allowed-root needs a path")?
                        .into(),
                );
            }
            "--codex-state-file" => {
                codex_state_file = Some(
                    args.next()
                        .context("--codex-state-file needs a path")?
                        .into(),
                );
            }
            "--help" | "-h" => {
                print!("{}", help_text());
                return Ok(());
            }
            // Same shape as `agent-monitor-fleet`'s. Missing until now, which made the two
            // siblings disagree about something every CLI is expected to answer.
            "--version" | "-V" => {
                println!("agent-monitor {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => anyhow::bail!("unknown flag {other:?} (try --help)"),
        }
    }

    let native_options =
        codex_server_url.is_some() || !codex_allowed_roots.is_empty() || codex_state_file.is_some();
    anyhow::ensure!(!native_options || cfg!(feature = "codex-native"), "This build does not include Codex native support; use the native-enabled Monitor distribution");
    #[cfg(feature = "codex-native")]
    let native_runtime = claude_monitor::codex_workspace::configured_runtime(
        codex_server_url,
        codex_allowed_roots,
        codex_state_file,
    )?;
    let root = index::default_root()?;
    if let Some((url, yes)) = pair_phone {
        return claude_monitor::pair_phone::run(read_token(&root).as_deref(), port, url, yes);
    }
    if pair_code {
        return claude_monitor::pair_dialog::print_code(
            &index::state_dir(),
            std::io::stdout().is_terminal(),
        );
    }
    // `pair` mints the token before anything else, so both a fresh start and a hand-off to
    // an already-running monitor below can print the tokened URL.
    if do_pair {
        ensure_token(&root)?;
    }
    let token = read_token(&root);
    let with_token = |base: &str| tokened_url(base, token.as_deref());
    // Before anything is opened: one monitor per root (#160) — and if another one has it, that
    // is where the user wants to go (#166), so open it and stop rather than fail. The hand-off
    // URL carries the token too: the second invocation is the same user, who can read the file.
    if let Claimed::Served(url) = root_claim::claim(&root, Holder::Monitor)? {
        #[cfg(feature = "codex-native")]
        if native_options {
            let receipt: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join("LOCK"))?)?;
            anyhow::ensure!(receipt["note"]["native"] == native_runtime.identity(),
                "The running Monitor has different or absent native configuration. Use its matching native settings or a separate AGENT_MONITOR_CACHE; no server was started.");
        }
        // The bare URL: `/` is the app shell, the only page the monitor serves since the classic
        // view retired (#s98).
        // The token is printed only to a terminal (#s204); the browser is still opened with it.
        let (out_tty, err_tty) = (
            std::io::stdout().is_terminal(),
            std::io::stderr().is_terminal(),
        );
        // #s604: the running monitor read its pairing when it started, so one started without this
        // token does not take it. It is asked once, on the loopback: at most about 7 s for a monitor
        // that has stalled, which then says nothing. Where it does not take the token, the address is
        // opened and printed bare: such a gate answers a tokened `/` with its page, not the 302 that
        // strips the token, so the token would stay in the browser's address bar and history.
        let stale = token
            .as_deref()
            .is_some_and(|t| running_takes_token(&url, t) == Some(false));
        let handed = if stale { None } else { token.as_deref() };
        let shown = |terminal| printed_url(&url, handed, terminal);
        eprintln!(
            "agent-monitor is already running — opening {}",
            shown(err_tty)
        );
        for line in handoff_notes(&url, &root, port_given.then_some(port)) {
            eprintln!("{line}");
        }
        if handed.is_some() && !err_tty {
            eprintln!("{}", withheld_token_note());
        }
        if stale {
            eprintln!("{}", stale_pairing_note());
        }
        if open_browser {
            open_url(&tokened_url(&url, handed));
        }
        println!("{}", shown(out_tty));
        return Ok(());
    }
    // This process serves: a token file it could not read leaves it unpaired, which it says
    // rather than run so quietly (#s619 re-review).
    if token.is_none() {
        if let Some((path, why)) = claude_monitor::control::token_file_problem(&root) {
            eprintln!(
                "agent-monitor: {} holds no token this can read ({why}), so the monitor runs \
                 unpaired; fix or remove it, then run `agent-monitor --pair`",
                path.display()
            );
        }
    }
    // Scratch lives under the monitor's OWN root (#161), not `$TMPDIR` — everything this tool
    // writes is then in one place a person can find, inspect and delete. It was in
    // `$TMPDIR/claude-monitor`, which on macOS resolves to an opaque `/var/folders/…` path
    // nothing sweeps for days; that is where 14 GB accumulated unnoticed. "Temporary" described
    // its LIFETIME, and the directory delivered neither.
    //
    // ONE directory, no pid (#162). The monitor's cache is a single entity under a single root
    // lock: the root claim above has already established that no other monitor is running, so
    // there is nobody to segregate from, and a wipe here cannot destroy a live peer's log. A
    // crashed run leaves scratch behind and the next start simply wipes it — which is why the
    // pid-keyed layout and its liveness sweep bought nothing but names to reap.
    let scratch = root.join("scratch");
    let _ = std::fs::remove_dir_all(&scratch);
    reclaim_legacy_scratch();
    // The session service at the MONITOR's root (§3/§10): same presentation namespace,
    // different root — a running `claude-replay --html` and this server cannot contend.
    // the root claim above established this process as the root's ONLY writer, so the
    // service takes no per-entry locks at all (#167 §4.3 c) — `SingleWriter` under the
    // monitor's claim, not `PerSession` re-proving exclusivity entry by entry.
    let service = Arc::new(claude_replay_html::SessionService::new(ServiceConfig {
        cache_root: Some(root.clone()),
        presentation: Presentation::Html,
        fold: Default::default(),
        scratch: scratch.clone(),
        root_lock: RootLock::SingleWriter,
    })?);
    // #154: adopt a pre-#197 hide list ONCE, before the index reads the state path. Both
    // candidates matter — this instance's own root, and the machine's env-free default, which
    // is where the entries are when the monitor was started under an $AGENT_MONITOR_CACHE.
    // #s1426: a move that fails here is handed to the index, which tries it again.
    let state = index::state_dir();
    let older = [
        root.join("ignored.json"),
        index::xdg_cache_root()?.join("ignored.json"),
    ];
    let moved = index::migrate_hide_list(&state, &older);
    // #s386: the decoded tail of each compressed Codex rollout this monitor reads is kept under its
    // root (the root's only writer, as above), so a start does not decode them all again to read
    // their ends. Named here, before anything reads one; checked once the page is up, below.
    claude_replay_core::source::keep_tails_in(Some(root.join("decoded-tails")));
    let idx = index::Index::new(root.clone(), state, only).with_hide_list_move(moved, &older);
    let idx = Arc::new(idx);

    // #196 §4.2: paired ⇒ the token gate (same-user OR the token); unpaired ⇒ D3b same-user. The
    // gate is made first: its latch is what the page, the relay clock and the gate itself read, so a
    // monitor started unpaired switches all of them at once when it is paired while it runs
    // (#s619): by a code confirmed in its page, or by `agent-monitor --pair` writing the token.
    let gate = match &token {
        Some(t) => claude_replay_html::AuthGate::with_token(t.as_str()),
        None => claude_replay_html::AuthGate::same_user().with_turning_on(Arc::new(
            claude_monitor::control::MonitorTokenFile::of_monitor(&root),
        )),
    }
    .with_pair_codes(index::state_dir().join(claude_monitor::pair_phone::PAIR_CODES_FILE));
    // #s618: a browser on this machine pairs from the page by a code shown here. A code left from a
    // run before is cleared, since nothing shows it any more; where it cannot be, there is no page
    // pairing this run.
    let gate = match claude_monitor::pair_dialog::page_codes_at_start(&index::state_dir()) {
        Some(page_codes) => gate.with_page_pairing(
            page_codes,
            std::sync::Arc::new(claude_monitor::pair_dialog::PairDialog::from_env()),
            claude_monitor::pair_dialog::PAIR_CODE_COMMAND,
        ),
        None => {
            eprintln!(
                "agent-monitor: no pairing from the page this run: the codes in {} could not be \
                 cleared",
                index::state_dir().display()
            );
            gate
        }
    };
    let pairing = gate.latch();
    // The route table is the library's (claude_monitor::routes, #47).
    let backend = Arc::new(claude_monitor::routes::Backend {
        service: service.clone(),
        idx: idx.clone(),
        scratch: scratch.clone(),
        // The passcode lockout counter, owned by the handler (single-user → one global counter).
        attempts: std::sync::Mutex::new(Attempts::default()),
        rescanned: std::sync::Mutex::new(None),
        layouts: Default::default(),
        // The monitor serves every route; a host that mounts the table declares its own (#s426).
        serves: claude_monitor::routes::Serves::ALL,
    });
    let handler = claude_monitor::routes::handler(
        backend,
        claude_monitor::routes::Frontend {
            version: env!("CARGO_PKG_VERSION"),
            paired: pairing.clone(),
        },
    );

    #[cfg(all(unix, feature = "codex-native"))]
    let shutdown = shutdown::ShutdownSignals::install()?;
    #[cfg(feature = "codex-native")]
    let public_assets = claude_monitor::codex_workspace::PUBLIC_ASSETS;
    #[cfg(not(feature = "codex-native"))]
    let public_assets = claude_monitor::ui::PUBLIC_ASSETS;
    #[cfg(feature = "codex-native")]
    let handler = claude_monitor::codex_workspace::handler(
        handler,
        native_runtime.clone(),
        idx,
        pairing.clone(),
    );
    // #s422: the relay clock of a monitor started unpaired runs until it is paired (#s619).
    // They read what relays to the port served, which `--port 0` leaves to the bind below (#s1409).
    let served = claude_monitor::pair_phone::ServedPort::from(port);
    let (tailnet_hosts, tailnet_relay) = claude_monitor::pair_phone::tailnet_checks(
        served.clone(),
        token.is_none().then_some(&pairing),
    );
    let gate = gate
        // #320: the icons and the manifest, which a phone reads to put the page on its Home Screen.
        .with_public(public_assets)
        // #331: the tailnet name `tailscale serve` relays to this port is the monitor's own too; and
        // while a relay reaches the port, an unpaired monitor admits no peer it cannot verify (#s422).
        .with_trusted_hosts(tailnet_hosts)
        .with_relay_check(tailnet_relay)
        // #s237: a send may carry images.
        .with_body_limit("api/send", claude_monitor::routes::body_limit("api/send"))?;
    #[cfg(feature = "codex-native")]
    let bound = claude_replay_html::spawn_streaming_listener_gated(
        port,
        handler,
        gate.with_body_limit(
            "api/codex/send",
            claude_monitor::codex_workspace::body_limit("api/codex/send"),
        )?,
    )
    .with_context(|| format!("bind 127.0.0.1:{port} (is another monitor running?)"))?;
    #[cfg(not(feature = "codex-native"))]
    let bound = claude_replay_html::spawn_listener_gated(port, handler, gate)
        .with_context(|| format!("bind 127.0.0.1:{port} (is another monitor running?)"))?;
    served.bound(bound);
    service.set_port(bound);
    // Now the root lock can say where we serve, so the next invocation's refusal names a URL
    // instead of just a pid (#160). Only reachable once bound — the same reason the html
    // server publishes its per-session notes late.
    #[cfg(feature = "codex-native")]
    let ownership = serde_json::json!({"port":bound,"native":native_runtime.identity()});
    #[cfg(not(feature = "codex-native"))]
    let ownership = serde_json::json!({"port":bound});
    root_claim::publish(&root, Holder::Monitor, ownership);
    // #s1319: the check of the kept tails opens every one of them, which with thousands of them and
    // a busy disk kept the page away for 11 minutes. Without it this run only keeps more than it
    // needs, so a thread that can't be started is left to the next start.
    let _ = std::thread::Builder::new()
        .name("kept-tails".into())
        .spawn(claude_replay_core::source::check_kept_tails);
    let base = format!("http://127.0.0.1:{bound}/");
    // The token is printed only to a terminal (#s204): run as a LaunchAgent both streams are a
    // log file, which kept it at every restart. The browser is still opened with it.
    let url = with_token(&base);
    let (out_tty, err_tty) = (
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
    );
    let shown = |terminal| printed_url(&base, token.as_deref(), terminal);
    if token.is_some() {
        eprintln!(
            "agent-monitor serving {} (paired — token required · Ctrl-C to stop)",
            shown(err_tty)
        );
        if !err_tty {
            eprintln!("{}", withheld_token_note());
        }
    } else {
        eprintln!("agent-monitor serving {url} (loopback only — Ctrl-C to stop)");
        // The silent-hole warning (§4.2): unpaired + a platform that cannot verify a TCP
        // peer's uid = every local user can reach this monitor (and `/__reveal` pops Finder
        // on the server). Harmless on a personal Mac; a hole on a shared one.
        if cfg!(not(target_os = "linux")) {
            eprintln!(
                "  note: loopback peers can't be verified on this platform — if this machine \
                 is SHARED, run `agent-monitor --pair` to require a token."
            );
        }
    }
    println!("{}", shown(out_tty));
    if open_browser {
        open_url(&url);
    }
    #[cfg(all(unix, feature = "codex-native"))]
    {
        shutdown.wait()?;
        native_runtime
            .shutdown()
            .context("Close native runtime before Monitor exits")?;
        Ok(())
    }
    #[cfg(not(all(unix, feature = "codex-native")))]
    loop {
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use claude_replay_core::Agent;

    /// The app shell is the page; the classic view and its `ui=` switch are retired (#s98).
    #[test]
    fn the_app_shell_is_the_page_and_help_names_no_second_interface() {
        let app = claude_monitor::ui::page("test", false);
        assert!(app.contains(r#"src="monitor-ui/app.js""#));
        assert!(!app.contains("data-ui-default"));
        assert!(claude_monitor::ui::asset("monitor-ui/record-store.js").is_some());
        assert!(claude_monitor::ui::asset("monitor-ui/components.js").is_some());
        let help = super::help_text();
        assert!(!help.contains("ui=classic") && !help.contains("TWO INTERFACES"));
    }

    /// #s1059: `--agents` names every agent the monitor reads, and takes each name it gives, so
    /// the help never lists an agent the monitor does not read nor leaves out one it does.
    #[test]
    fn the_help_names_every_agent_the_monitor_reads() {
        let help = super::help_text();
        let line = help
            .split("--agents LIST")
            .nth(2)
            .expect("the help describes --agents")
            .split("\n  --")
            .next()
            .unwrap();
        // Whole words: "qoder" is inside "qoderwork", so a substring would pass a help that
        // left qoder out.
        let words: Vec<&str> = line.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        for adapter in claude_replay_core::adapters() {
            let label = adapter.agent().label();
            assert!(words.contains(&label), "--agents names {label}: {line}");
            assert_eq!(super::parse_agent_name(label).unwrap(), adapter.agent());
        }
    }

    /// #s938: a hand-off names the root of the monitor it reused, the `--port` it did not use
    /// when that differs from the running monitor's, and a command that runs a separate one under
    /// a root of its own, on the port asked for or else the next one up.
    #[test]
    fn a_hand_off_names_the_monitor_it_reused_and_the_way_to_a_separate_one() {
        let root = std::path::Path::new("/home/me/.cache/agent-monitor");
        let url = "http://127.0.0.1:2727/";
        let asked = super::handoff_notes(url, root, Some(3000)).join("\n");
        assert!(
            asked.contains("cache root /home/me/.cache/agent-monitor:"),
            "{asked}"
        );
        assert!(asked.contains("--port 3000 was not used"), "{asked}");
        assert!(
            asked.contains(
                "AGENT_MONITOR_CACHE='/home/me/.cache/agent-monitor-2' agent-monitor --port 3000"
            ),
            "{asked}"
        );
        for same in [Some(2727), None] {
            let text = super::handoff_notes(url, root, same).join("\n");
            assert!(!text.contains("was not used"), "{same:?}: {text}");
            assert!(
                text.contains("agent-monitor --port 2728"),
                "{same:?}: {text}"
            );
        }
        // A root given with a trailing slash still gets a sibling, never a folder inside itself;
        // a quote in the path survives a paste.
        let slashed =
            super::handoff_notes(url, std::path::Path::new("/data/mon/"), None).join("\n");
        assert!(
            slashed.contains("AGENT_MONITOR_CACHE='/data/mon-2' agent-monitor"),
            "{slashed}"
        );
        let quoted =
            super::handoff_notes(url, std::path::Path::new("/home/o'neil/mon"), None).join("\n");
        assert!(
            quoted.contains(r"AGENT_MONITOR_CACHE='/home/o'\''neil/mon-2' agent-monitor"),
            "{quoted}"
        );
        assert_eq!(super::port_of("http://127.0.0.1:2727/"), Some(2727));
        assert_eq!(super::port_of("http://127.0.0.1:41000"), Some(41000));
        assert_eq!(super::port_of("not an address"), None);
    }

    #[test]
    fn qoder_and_qoderwork_are_distinct_agent_filters() {
        assert_eq!(super::parse_agent_name("qoder").unwrap(), Agent::QODER);
        assert_eq!(
            super::parse_agent_name("qoderwork").unwrap(),
            Agent::QODERWORK
        );
        assert_ne!(Agent::QODER, Agent::QODERWORK);
    }

    /// `--help` has to READ in a default terminal. It used to be one 103-column USAGE line and
    /// four prose paragraphs of flag descriptions, which wrapped into a wall; the shape is now
    /// two columns and one paragraph per topic. Keeping every line inside 80 is the part a
    /// change can silently undo, so it is the part asserted.
    #[test]
    fn the_help_screen_fits_a_terminal() {
        let help = super::help_text();
        for (n, line) in help.lines().enumerate() {
            assert!(
                line.chars().count() <= 80,
                "help line {} is {} columns:\n{line}",
                n + 1,
                line.chars().count()
            );
            assert_eq!(
                line.trim_end(),
                line,
                "help line {} has trailing space",
                n + 1
            );
        }
        // Every flag the argument loop accepts is documented — the drift that makes a help
        // screen wrong rather than merely ugly.
        for flag in [
            "--pair",
            "--port",
            "--agents",
            "--no-open",
            "--set-passcode",
            "--version",
            "relay --to",
            "--from-name",
            "--wait",
        ] {
            assert!(help.contains(flag), "{flag} is undocumented");
        }
        assert!(
            help.contains(&super::DEFAULT_PORT.to_string()),
            "the default port is stated, and comes from the constant"
        );
    }
}
