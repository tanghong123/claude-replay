//! The monitor's CONTROL PLANE — everything that acts on a session rather than reading one:
//! the pairing token, the injection passcode, and the two send transports (#133).
//!
//! It lives in the library half of this crate, not in `main.rs`: a security surface with two
//! implementations has two behaviours, and `agent-monitor-v2` once ran these same decisions
//! through it (retired, #s98). Every function takes what it needs, so the tests drive it directly.

use crate::{dialog, index};
use anyhow::{Context, Result};
use claude_replay_html::HttpResponse;
use serde_json::json;

/// The URL to hand the owner when paired: the token as a **query**, never a `#fragment`.
/// A fragment is not sent to the server, so the server-side 302→`Set-Cookie` bootstrap
/// would never see it and the first load would 401 — the exact bug the query form fixes.
/// The 302 to bare `/` is what then strips the token from the address bar and history.
pub fn tokened_url(base: &str, token: Option<&str>) -> String {
    match token {
        Some(t) => format!("{base}?token={t}"),
        None => base.to_string(),
    }
}

/// The URL a start PRINTS on one stream (#s204): the tokened URL only where a person reads it, a
/// terminal, and the bare one anywhere else. Run as a LaunchAgent, both streams are a log file,
/// which kept the token at every restart until an agent reading that log for a stall printed it
/// into its transcript. The browser a start opens still gets the token; only the printing changes.
pub fn printed_url(base: &str, token: Option<&str>, terminal: bool) -> String {
    if terminal {
        tokened_url(base, token)
    } else {
        base.to_string()
    }
}

/// What a start prints in place of a token it kept out of a log: where the token is, never the
/// token. `agent-monitor --pair` run in a terminal hands off to the running monitor and prints its
/// URL with the token; the file is there for the other binaries, which share it.
pub fn withheld_token_note() -> String {
    format!(
        "  note: the token is not written where this goes — `agent-monitor --pair` in a terminal \
         prints the URL to open (the token is in {})",
        token_path().display()
    )
}

/// Whether the monitor already serving at `base` (`http://127.0.0.1:<port>/`) takes `token`
/// (#s604). Since #s619 an unpaired monitor takes up a token its file holds at its next request,
/// so this one answers yes; a monitor from an earlier release read its pairing once, as it started,
/// so `--pair` handed off to one that started unpaired writes a token it does not know until it
/// restarts, and a browser opened with it is not paired. A gate that knows the token answers a tokened `/` with the
/// 302 that sets its cookie; one that does not answers 200 (it admits the peer anyway) or 401.
/// `None` when it answers neither way, or not in time.
pub fn running_takes_token(base: &str, token: &str) -> Option<bool> {
    use std::io::{Read, Write};
    let port: u16 = base
        .trim_end_matches('/')
        .rsplit_once(':')?
        .1
        .parse()
        .ok()?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut conn =
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(2)).ok()?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    let request = format!(
        "GET /?token={token} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    conn.write_all(request.as_bytes()).ok()?;
    let mut head = [0u8; 64];
    let n = conn.read(&mut head).ok()?;
    match String::from_utf8_lossy(&head[..n])
        .split_whitespace()
        .nth(1)?
    {
        "302" => Some(true),
        "200" | "401" => Some(false),
        _ => None,
    }
}

/// What the hand-off says when the running monitor does not take the token (#s604): since #s619
/// only a monitor from an earlier release, which read its pairing once as it started.
pub fn stale_pairing_note() -> &'static str {
    "  note: the monitor already running was started without this token, so it does not take it, \
     and its page stays unpaired. Restart the monitor (Ctrl-C where it runs, or restart its \
     service: under launchd, `launchctl kickstart -k gui/$(id -u)/<its label>`), then run \
     `agent-monitor --pair` again."
}

/// The pairing token's file — the monitor's STATE dir, mode 0600 (#197). It moved OUT of the
/// cache with the hide list, and for the same reason plus a sharper one: the token is a
/// CREDENTIAL that cannot be recomputed, so an `rm -rf ~/.cache` would silently un-pair the
/// monitor — the owner's bookmark and cookie would then 401 and they'd have to re-pair. Its
/// EXISTENCE is what flips the gate from D3b (same-user loopback) to §4.2 (token required
/// where the peer is unverifiable, i.e. macOS): `--pair` creates it, a normal run reads it.
pub fn token_path() -> std::path::PathBuf {
    crate::index::state_dir().join("auth-token")
}

/// The pre-#197 location, read only for the migration (a monitor paired under v1.79.x).
pub fn legacy_token_path(cache_root: &std::path::Path) -> std::path::PathBuf {
    cache_root.join("auth-token")
}

/// Read the persisted token, if the monitor has been paired — preferring the state path and
/// falling back to the old cache path (#197 migration), so a monitor paired before the move
/// stays paired with no re-pairing.
pub fn read_token(cache_root: &std::path::Path) -> Option<String> {
    read_token_at(&token_path(), &legacy_token_path(cache_root))
}

/// [`read_token`] from the files named: `path`, else `legacy`.
fn read_token_at(path: &std::path::Path, legacy: &std::path::Path) -> Option<String> {
    read_one_token(path).or_else(|| read_one_token(legacy))
}

/// The token file that holds no token this can read, and why, when [`read_token`] found none for
/// that reason: the state path, else the legacy one under `cache_root`. The monitor then runs
/// unpaired, and says so as it starts rather than quietly (#s619 re-review).
pub fn token_file_problem(cache_root: &std::path::Path) -> Option<(std::path::PathBuf, String)> {
    let state = token_path();
    match token_in(&state) {
        TokenIn::Unreadable(why) => return Some((state, why)),
        TokenIn::Token(_) => return None,
        TokenIn::None => {}
    }
    let legacy = legacy_token_path(cache_root);
    match token_in(&legacy) {
        TokenIn::Unreadable(why) => Some((legacy, why)),
        TokenIn::Token(_) | TokenIn::None => None,
    }
}

/// The token one file holds, trimmed; None for a file absent, unreadable or empty.
fn read_one_token(path: &std::path::Path) -> Option<String> {
    match token_in(path) {
        TokenIn::Token(t) => Some(t),
        TokenIn::None | TokenIn::Unreadable(_) => None,
    }
}

/// What one token file holds (#s619 review).
enum TokenIn {
    Token(String),
    /// No file there, or an empty one: a token may be written.
    None,
    /// Something is there that is not a token this can read, and it is left as it is: never
    /// replaced, which would rotate a token the reader cannot see.
    Unreadable(String),
}

/// The most a token file holds: a minted token is 64 characters.
const TOKEN_FILE_MAX: u64 = 4096;

/// Read the token file at `path`. Only a regular file (a FIFO would hold up every request a gate
/// reads it on), of at most [`TOKEN_FILE_MAX`] bytes, holding one word a cookie can carry.
fn token_in(path: &std::path::Path) -> TokenIn {
    use std::io::Read;
    if let Err(e) = std::fs::symlink_metadata(path) {
        return if e.kind() == std::io::ErrorKind::NotFound {
            TokenIn::None
        } else {
            TokenIn::Unreadable(e.to_string())
        };
    }
    // Only what the path names as a regular file is opened (a device may act on an open), and
    // then without blocking, never as a controlling terminal, and judged again by the handle
    // itself: a FIFO put there between the look and the open would otherwise hold up the open
    // (#s619 re-review).
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return TokenIn::Unreadable("not a regular file".into()),
        Err(e) => return TokenIn::Unreadable(e.to_string()),
    }
    let mut open = std::fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = match open.open(path) {
        Ok(f) => f,
        Err(e) => return TokenIn::Unreadable(e.to_string()),
    };
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => return TokenIn::Unreadable(e.to_string()),
    };
    if !meta.is_file() {
        return TokenIn::Unreadable("not a regular file".into());
    }
    if meta.len() > TOKEN_FILE_MAX {
        return TokenIn::Unreadable(format!("over {TOKEN_FILE_MAX} bytes"));
    }
    let mut text = String::new();
    if let Err(e) = file.take(TOKEN_FILE_MAX + 1).read_to_string(&mut text) {
        return TokenIn::Unreadable(e.to_string());
    }
    let t = text.trim();
    if t.is_empty() {
        return TokenIn::None;
    }
    if !t
        .bytes()
        .all(|b| b.is_ascii_graphic() && b != b';' && b != b',')
    {
        return TokenIn::Unreadable("not one word a cookie can carry".into());
    }
    TokenIn::Token(t.to_string())
}

/// Mint-and-persist a token at 0600 if absent (honoring a migrated one); return it either
/// way. Written to the STATE path, with the mode set AT OPEN (never write-then-chmod — a
/// world-readable window is exactly the hole this closes).
pub fn ensure_token(cache_root: &std::path::Path) -> Result<String> {
    read_or_create_token_at(&token_path(), &legacy_token_path(cache_root))
}

/// The token at `path`, created (0600) only where there is none, under one lock (#s619,
/// `design/pair-from-the-page.md` §4.6): `--pair` and a code confirmed in the page of a running
/// unpaired monitor both come here, so two pairings at once end with one token. A token already
/// there is read with no lock, so a paired monitor's `--pair` needs nothing it may not write. A
/// file there that holds no token this can read is an error, never replaced. A token found only at
/// `legacy` (the pre-#197 cache path) is copied to `path` where it can be, and kept either way,
/// never rotated. A new token goes into a file of its own and is renamed into place, so a reader
/// never sees half of one.
pub fn read_or_create_token_at(path: &std::path::Path, legacy: &std::path::Path) -> Result<String> {
    let held = |path: &std::path::Path| -> Result<Option<String>> {
        match token_in(path) {
            TokenIn::Token(t) => Ok(Some(t)),
            TokenIn::None => Ok(None),
            TokenIn::Unreadable(why) => anyhow::bail!(
                "{} holds no token this can read ({why}); it is left as it is",
                path.display()
            ),
        }
    };
    if let Some(t) = held(path)? {
        return Ok(t);
    }
    let old = read_one_token(legacy);
    let locked = lock_beside(path);
    let lock = match (locked, &old) {
        (Ok(lock), _) => lock,
        // The state dir cannot be written: a legacy token is still the monitor's, as before.
        (Err(_), Some(t)) => return Ok(t.clone()),
        (Err(e), None) => return Err(e),
    };
    let out = (|| {
        if let Some(t) = held(path)? {
            return Ok(t);
        }
        // Found only at the legacy path, the state copy becomes authoritative where it can be
        // written; the legacy token is the monitor's either way.
        if let Some(t) = old {
            let _ = write_token_whole(path, &t);
            return Ok(t);
        }
        let tok = claude_replay_html::mint_token().context("read /dev/urandom to mint a token")?;
        write_token_whole(path, &tok)?;
        Ok(tok)
    })();
    let _ = lock.unlock();
    out
}

/// The lock beside the token file at `path`, taken: `<path>.lock`, 0600.
fn lock_beside(path: &std::path::Path) -> Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    let mut open = std::fs::OpenOptions::new();
    open.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    let lock = open
        .open(&lock_path)
        .with_context(|| format!("open {}", std::path::Path::new(&lock_path).display()))?;
    lock.lock()
        .with_context(|| format!("lock {}", std::path::Path::new(&lock_path).display()))?;
    Ok(lock)
}

/// Write `tok` to `path` whole or not at all: a new file beside it (0600 at open), then a rename.
fn write_token_whole(path: &std::path::Path, tok: &str) -> Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "auth-token".into());
    let tmp = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut open = std::fs::OpenOptions::new();
        open.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.mode(0o600);
        }
        let mut f = open.open(&tmp)?;
        f.write_all(tok.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        // The rename itself, kept across a crash: a browser may hold a cookie for this token.
        if let Some(dir) = path.parent() {
            let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.with_context(|| format!("write token {}", path.display()))
}

/// The monitor's token file, as its gate reads it while it runs unpaired (#s619): what the gate
/// may be paired by, from the page or by `agent-monitor --pair`.
pub struct MonitorTokenFile {
    path: std::path::PathBuf,
    legacy: std::path::PathBuf,
}

impl MonitorTokenFile {
    /// The monitor's own: [`token_path`], and the legacy path under `cache_root`.
    pub fn of_monitor(cache_root: &std::path::Path) -> Self {
        Self::at(token_path(), legacy_token_path(cache_root))
    }

    /// The token file at `path`, with `legacy` read as [`read_token`] reads it.
    pub fn at(path: std::path::PathBuf, legacy: std::path::PathBuf) -> Self {
        Self { path, legacy }
    }
}

impl claude_replay_html::TokenFile for MonitorTokenFile {
    fn read(&self) -> Option<String> {
        read_token_at(&self.path, &self.legacy)
    }

    fn read_or_create(&self) -> std::io::Result<String> {
        read_or_create_token_at(&self.path, &self.legacy).map_err(std::io::Error::other)
    }

    fn turned_on(&self, how: claude_replay_html::TurnedOn) {
        eprintln!("{}", now_paired_line(how));
    }
}

/// The line that follows the startup banner's unpaired warning once the running monitor is paired
/// (#s619). It never carries the token.
pub fn now_paired_line(how: claude_replay_html::TurnedOn) -> &'static str {
    match how {
        claude_replay_html::TurnedOn::FromThePage => {
            "agent-monitor is now paired: a browser on this machine paired from the page, so every \
             browser and tool needs the token from here on (it is in the state dir's auth-token)"
        }
        claude_replay_html::TurnedOn::ByTheFile => {
            "agent-monitor is now paired: its token file appeared, as `agent-monitor --pair` writes \
             it, so every browser and tool needs the token from here on"
        }
    }
}

/// Write `tok` to `path` with mode 0600 set at open.
pub fn write_token_0600(path: &std::path::Path, tok: &str) -> Result<()> {
    crate::consent::write_0600(path, tok.as_bytes())
        .with_context(|| format!("write token {}", path.display()))
}

/// Read a line from the terminal WITHOUT echoing it — for the passcode. `stty -echo` on the
/// inherited controlling tty (dep-free, unix); if there is no tty (piped) it falls back to a
/// visible read, which is fine for a non-interactive set.
pub fn prompt_noecho(prompt: &str) -> Result<String> {
    use std::io::Write;
    eprint!("{prompt}");
    std::io::stderr().flush().ok();
    let echo_off = std::process::Command::new("stty")
        .arg("-echo")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    if echo_off {
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
    }
    read.context("read passcode")?;
    Ok(line.trim_end_matches(['\n', '\r']).to_string())
}

/// `--set-passcode`: set or clear the injection-grant passcode, then exit. Prompts twice to
/// catch a typo; an empty entry CLEARS the passcode (the gate goes off). Stores only a salted
/// hash (0600) — never the passcode.
pub fn set_passcode_interactive() -> Result<()> {
    let p1 = prompt_noecho("New injection passcode (empty to clear): ")?;
    if p1.is_empty() {
        crate::consent::Passcode::open()
            .clear()
            .context("clear passcode")?;
        eprintln!("injection passcode cleared — granting no longer asks for one.");
        return Ok(());
    }
    let p2 = prompt_noecho("Confirm passcode: ")?;
    if p1 != p2 {
        anyhow::bail!("passcodes did not match — nothing changed");
    }
    crate::consent::Passcode::open()
        .set(&p1)
        .context("store passcode")?;
    eprintln!(
        "injection passcode set (hashed at {}). Granting a pane now requires it.",
        crate::consent::passcode_path().display()
    );
    Ok(())
}

/// A few wrong passcodes then a short lockout — blunts online guessing of a short code through
/// the browser. Single-user, so one global counter suffices.
#[derive(Default)]
pub struct Attempts {
    fails: u32,
    until: Option<std::time::Instant>,
}

/// How a passcode attempt resolved (pure). `Ok` lets the grant proceed; the rest short-circuit
/// the route with a distinct code the UI reacts to.
#[derive(Debug, PartialEq, Eq)]
pub enum PassVerdict {
    Ok,
    /// Too many wrong tries — locked for this many more seconds.
    Locked(u64),
    /// A passcode is set but none was supplied → the UI reveals the field.
    Required,
    Bad,
}

/// The lockout + verify decision, PURE over the attempt counter and an injected `now` (so the
/// lockout is unit-tested without sleeping). `verify` is the passcode check. Five wrong tries
/// arm a 30 s lockout; a correct one resets the counter.
pub fn passcode_verdict(
    body: &[u8],
    at: &mut Attempts,
    verify: impl Fn(&str) -> bool,
    now: std::time::Instant,
) -> PassVerdict {
    let submitted = String::from_utf8_lossy(body);
    let submitted = submitted.trim();
    if let Some(until) = at.until {
        if now < until {
            return PassVerdict::Locked((until - now).as_secs() + 1);
        }
        at.until = None;
    }
    if submitted.is_empty() {
        return PassVerdict::Required;
    }
    if !verify(submitted) {
        at.fails += 1;
        if at.fails >= 5 {
            at.until = Some(now + std::time::Duration::from_secs(30));
            at.fails = 0;
        }
        return PassVerdict::Bad;
    }
    at.fails = 0;
    PassVerdict::Ok
}

/// Verify the passcode carried in a grant's request body, applying the lockout. Returns
/// `Some(refusal)` to short-circuit the route, or `None` when the passcode is correct and the
/// grant may proceed. Only called when a passcode is set.
pub fn passcode_check(
    req: &claude_replay_html::Request,
    attempts: &std::sync::Mutex<Attempts>,
    pass: &crate::consent::Passcode,
) -> Option<HttpResponse> {
    let mut at = attempts.lock().unwrap_or_else(|e| e.into_inner());
    let verdict = passcode_verdict(
        req.body,
        &mut at,
        |p| pass.verify(p),
        std::time::Instant::now(),
    );
    let body = match verdict {
        PassVerdict::Ok => return None,
        PassVerdict::Locked(secs) => {
            json!({"ok": false, "code": "locked", "error": format!("too many attempts — wait {secs}s")})
        }
        PassVerdict::Required => {
            json!({"ok": false, "code": "passcode-required", "error": "enter your passcode to authorise injection into this pane"})
        }
        PassVerdict::Bad => {
            json!({"ok": false, "code": "bad-passcode", "error": "incorrect passcode"})
        }
    };
    Some(HttpResponse::json(body.to_string()))
}

/// The headless-resume command for a send-prompt (#133 idle slice), by agent. Verified
/// shapes from agent-jdi: Claude resumes the SAME session id (append, not fork) with
/// `-p`; Codex resumes by id. `--dangerously-skip-permissions` is deliberate (owner
/// decision): a headless `-p` turn with no TTY would otherwise STALL on the first
/// permission prompt — so an idle-send is an autonomous agent turn, not a chat. The prompt
/// always follows `--` (#s251, measured on Claude Code 2.1.310 and codex 0.164.0): without it a
/// prompt that starts with "-" is read as options, and `claude -p "-v please"` printed the
/// version and exited 0, so the turn never ran and nothing said so.
pub fn resume_command(
    target: &crate::index::SendTarget,
    prompt: &str,
) -> Option<(String, Vec<String>)> {
    match target.agent.label() {
        "claude" => Some((
            "claude".into(),
            vec![
                "--resume".into(),
                target.sid.clone(),
                "--dangerously-skip-permissions".into(),
                "-p".into(),
                "--".into(),
                prompt.to_string(),
            ],
        )),
        "codex" => {
            // Monitor rows use rollout filename stems. Codex resumes by native UUID;
            // passing the stem can start a new thread instead of continuing this one.
            let thread_id = index::trailing_uuid(&target.sid)?;
            Some((
                "codex".into(),
                vec![
                    "exec".into(),
                    "resume".into(),
                    thread_id,
                    "--dangerously-bypass-approvals-and-sandbox".into(),
                    "--".into(),
                    prompt.to_string(),
                ],
            ))
        }
        _ => None,
    }
}

/// How long a resume is watched before it is left to run (#s247). Measured on a session the agent
/// cannot find: Claude Code 2.1.310 exits in 0.7 s, codex 0.164.0 in 1.8–2.0 s. A send that
/// starts well waits this long for its answer; one that fails says why instead of "Resuming".
const RESUME_STARTUP_WATCH: std::time::Duration = std::time::Duration::from_secs(3);

/// How much of a failed resume's error output reaches the page, from its end.
const RESUME_ERROR_TAIL: usize = 400;

/// How much of the output is kept to take that from: colours count for nothing in it, and a secret
/// is known by its beginning, which has to be here still (#s1452).
const RESUME_ERROR_KEPT: usize = 64 * 1024;

/// Spawn a resume in the session's cwd and watch it start (#s247): an agent that exits with a
/// failure within `RESUME_STARTUP_WATCH` is an error carrying the end of what it wrote to
/// stderr, which the page shows in place of "Resuming the session"; one still running is left to
/// run, a thread of its own reaping it. The monitor never sends the prompt again, so a resume
/// whose fate is unknown cannot become two. The turn's progress shows as the row going active.
///
/// Refused before anything runs: a Codex row whose key names no thread id, and a Codex prompt
/// that is just "-", which codex reads as "take the prompt from standard input" even after `--`
/// (#s251), so the turn would fail with no one to see it.
pub fn spawn_resume(target: &crate::index::SendTarget, prompt: &str) -> Result<()> {
    if target.agent.label() == "codex" {
        if index::trailing_uuid(&target.sid).is_none() {
            anyhow::bail!(
                "this Codex session's key ({}) names no thread id, so it cannot be resumed",
                target.sid
            );
        }
        if prompt == "-" {
            anyhow::bail!(
                "Codex reads a prompt of just \"-\" as \"read the prompt from standard input\"; add a word to it"
            );
        }
    }
    let (program, args) = resume_command(target, prompt)
        .ok_or_else(|| anyhow::anyhow!("no resume shape for {}", target.agent.label()))?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(&args);
    if let Some(cwd) = &target.cwd {
        cmd.current_dir(cwd);
    }
    watch_resume(cmd, &target.sid, RESUME_STARTUP_WATCH)
}

/// Run `cmd` with its stderr captured and watch it for `watch` (#s247): `Ok` when it exits
/// cleanly or is still running at the end, an error naming its exit status and the end of its
/// stderr when it fails within the watch. stderr is drained by a thread of its own, so a chatty
/// agent never blocks on a full pipe; a helper the agent leaves behind holding the pipe open is
/// never waited for past a short grace; and a child still running is reaped when it ends, its
/// late failure one stderr line here (its status, never its output).
fn watch_resume(
    mut cmd: std::process::Command,
    sid: &str,
    watch: std::time::Duration,
) -> Result<()> {
    use std::io::Read;
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().context("spawn the resume")?;
    let tail = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let (drained, drained_rx) = std::sync::mpsc::channel::<()>();
    if let Some(mut stderr) = child.stderr.take() {
        let tail = std::sync::Arc::clone(&tail);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut kept = tail.lock().unwrap();
                kept.extend_from_slice(&buf[..n]);
                let over = kept.len().saturating_sub(RESUME_ERROR_KEPT);
                kept.drain(..over);
            }
            let _ = drained.send(());
        });
    }
    let deadline = std::time::Instant::now() + watch;
    loop {
        if let Some(status) = child.try_wait().context("watch the resume")? {
            if status.success() {
                return Ok(());
            }
            let _ = drained_rx.recv_timeout(std::time::Duration::from_millis(200));
            let said = error_tail(&tail.lock().unwrap());
            anyhow::bail!(
                "the resume stopped at once ({status}){}",
                if said.is_empty() {
                    String::new()
                } else {
                    format!(": {said}")
                }
            );
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let sid = sid.to_string();
    std::thread::spawn(move || {
        if let Ok(status) = child.wait() {
            if !status.success() {
                eprintln!("agent-monitor: the resume of {sid} ended with {status}");
            }
        }
    });
    Ok(())
}

/// The last words of a failed resume's stderr, as one line: terminal colour codes and other
/// control characters dropped, blank lines skipped, at most [`RESUME_ERROR_TAIL`] bytes kept
/// from the end on a character boundary. It never starts inside a secret (#s1452): what is left of
/// one whose beginning was cut off has no shape, so a client whose secrets are masked would read it.
/// The tail starts behind such a one, for every client.
fn error_tail(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&next) = chars.peek() {
                    chars.next();
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else if c == '\n' || !c.is_control() {
            clean.push(c);
        }
    }
    let joined = clean
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if joined.len() <= RESUME_ERROR_TAIL {
        return joined;
    }
    let mut start = joined.len() - RESUME_ERROR_TAIL;
    while !joined.is_char_boundary(start) {
        start += 1;
    }
    let covered = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        claude_replay_html::html_export::mask::mask_text_bytes(&mut bytes);
        bytes
    };
    let (plain, whole) = (joined.as_bytes(), covered(&joined));
    let star = |i: &usize| whole.get(*i) == Some(&b'*');
    loop {
        let alone = covered(&joined[start..]);
        let lost = |i: &usize| star(i) && plain[*i] != b'*' && alone[*i - start] != b'*';
        let Some(at) = (start..plain.len()).find(lost) else {
            break;
        };
        start = (at..).find(|i| !star(i)).unwrap_or(plain.len());
    }
    format!("…{}", &joined[start..])
}

/// Run a tmux subcommand for a target's socket, output discarded, and fail on a non-zero
/// exit — the caller must know an injection step did not land.
pub fn tmux_cmd(sock: Option<&str>, args: &[&str], what: &str) -> Result<()> {
    let mut cmd = std::process::Command::new("tmux");
    if let Some(sock) = sock {
        cmd.arg("-L").arg(sock);
    }
    let status = cmd
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .with_context(|| format!("tmux {what}"))?;
    if !status.success() {
        anyhow::bail!("tmux {what} failed (exit {:?})", status.code());
    }
    Ok(())
}

/// Inject a prompt into a live agent's tmux pane (#133 tmux slice, verified from a foreign
/// process against a foreign pane). Four steps, each chosen to keep the prompt OUT of a
/// command line and to submit exactly once:
///  1. `load-buffer -` reads the prompt on STDIN into a named buffer — the text is never an
///     argv, so there is no shell/quoting surface to get wrong or exploit.
///  2. `paste-buffer -p` pastes it BRACKETED (`-d` deletes the buffer after): a multi-line
///     prompt arrives as one pasted block the agent's input treats as text, not as N lines
///     each Enter-submitted.
///  3. a single `send-keys Enter` submits (bracketed paste never submits on its own), once the
///     pane shows a draft in the agent's input (`shows`, #s338; whether all of it is ours is not
///     read back, as with herdr): a dialog that opened as it was pasted would take the Enter as
///     its first choice, so then nothing is submitted (`paste_then_enter`).
///  4. `display-message` announces the send on the pane's STATUS LINE (§3.3 — verified NOT
///     to enter stdin), so the injection is visible in the target, never silent.
///
/// `before_first_byte` runs once the prompt is in tmux's buffer and before it is pasted
/// ([`TypeHooks`]); an `Err` from it pastes nothing and holds.
pub fn tmux_send(
    sock: Option<&str>,
    pane: &str,
    prompt: &str,
    shows: impl Fn() -> InputLine,
    before_first_byte: &dyn Fn() -> Result<(), String>,
) -> Result<(), HerdrSendError> {
    let buf = send_buffer_name();
    through_own_buffer(
        || tmux_load(sock, &buf, prompt),
        before_first_byte,
        || tmux_paste(sock, &buf, pane),
        shows,
        // 3) submit with a single Enter.
        || tmux_cmd(sock, &["send-keys", "-t", pane, "Enter"], "send-keys Enter"),
        || {
            let _ = tmux_cmd(sock, &["delete-buffer", "-b", &buf], "delete-buffer");
        },
        std::time::Duration::from_millis(150),
    )?;
    // 4) announce on the status line — visibility without touching stdin (§3.3).
    let _ = tmux_cmd(
        sock,
        &[
            "display-message",
            "-t",
            pane,
            "agent-monitor: a prompt was sent from the rail",
        ],
        "display-message",
    );
    Ok(())
}

/// Paste, then press Enter only once the input shows a draft (#s338). It is read for about two
/// seconds (`step` apart), since the agent may not have redrawn the moment tmux pasted and a
/// capture taken mid-redraw may show no box; anything but a draft by then holds, the text left in
/// the input. A paste that fails reads nothing and presses nothing.
fn paste_then_enter(
    paste: impl FnOnce() -> Result<()>,
    shows: impl Fn() -> InputLine,
    enter: impl FnOnce() -> Result<()>,
    step: std::time::Duration,
) -> Result<(), HerdrSendError> {
    paste().map_err(HerdrSendError::Failed)?;
    let mut seen = shows();
    for _ in 0..13 {
        if seen == InputLine::Draft {
            break;
        }
        std::thread::sleep(step);
        seen = shows();
    }
    if seen != InputLine::Draft {
        return Err(HerdrSendError::Held(TYPED_NOT_SENT.into()));
    }
    enter().map_err(HerdrSendError::Failed)
}

/// The tmux buffer one send pastes from: its own, `agent-monitor-send-<pid>-<n>` (#s819). A tmux
/// buffer is the SERVER's, so two sends sharing one name (two relays into two panes of one server,
/// or a relay beside the page's send) could each paste the other's prompt between its load and
/// its paste.
fn send_buffer_name() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "agent-monitor-send-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

/// [`tmux_send`]'s steps around its own buffer (#s819): load it, run `before_first_byte`, paste
/// it (`-d` deletes it as it pastes), then the Enter once a draft shows. On every path that does
/// not paste it (a failed load, a hold before the first byte, a failed paste) `delete` drops the
/// buffer, so no prompt is left on the server for another paste to take.
#[allow(clippy::too_many_arguments)]
fn through_own_buffer(
    load: impl FnOnce() -> Result<()>,
    before_first_byte: &dyn Fn() -> Result<(), String>,
    paste: impl FnOnce() -> Result<()>,
    shows: impl Fn() -> InputLine,
    enter: impl FnOnce() -> Result<()>,
    delete: impl Fn(),
    step: std::time::Duration,
) -> Result<(), HerdrSendError> {
    if let Err(e) = load() {
        delete();
        return Err(HerdrSendError::Failed(e));
    }
    if let Err(why) = before_first_byte() {
        delete();
        return Err(HerdrSendError::Held(why));
    }
    paste_then_enter(|| paste().inspect_err(|_| delete()), shows, enter, step)
}

/// Step 1 of [`tmux_send`]: the prompt into its own named buffer through stdin. Nothing reaches
/// the pane.
fn tmux_load(sock: Option<&str>, buf: &str, prompt: &str) -> Result<()> {
    // 1) prompt → a named tmux buffer, via stdin (never argv).
    {
        use std::io::Write;
        let mut cmd = std::process::Command::new("tmux");
        if let Some(sock) = sock {
            cmd.arg("-L").arg(sock);
        }
        let mut child = cmd
            .args(["load-buffer", "-b", buf, "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .context("tmux load-buffer")?;
        child
            .stdin
            .take()
            .context("tmux load-buffer stdin")?
            .write_all(prompt.as_bytes())?;
        let status = child.wait().context("tmux load-buffer wait")?;
        if !status.success() {
            anyhow::bail!("tmux load-buffer failed (exit {:?})", status.code());
        }
    }
    Ok(())
}

/// Step 2 of [`tmux_send`]: the buffer pasted bracketed into the pane, and deleted after.
fn tmux_paste(sock: Option<&str>, buf: &str, pane: &str) -> Result<()> {
    tmux_cmd(
        sock,
        &["paste-buffer", "-d", "-p", "-b", buf, "-t", pane],
        "paste-buffer",
    )
}

/// What a send says while the client waits on a question or a permission prompt (#s76), in a
/// herdr pane and a tmux pane alike.
const DIALOG_OPEN: &str =
    "a question or a permission prompt is open in the session: answer it there first";
/// What a send says when the agent's input is not on the pane's screen, herdr's or tmux's.
const INPUT_MISSING: &str =
    "the session's input box is not on screen (a dialog or a menu may be open): nothing was typed";
/// What a send says when the agent's input holds a draft the reader has not sent.
const INPUT_DRAFT: &str = "the session's input holds an unsent draft: send or clear it there first";
/// What a send says when the pasted text did not show in the input before the Enter.
const TYPED_NOT_SENT: &str = "the prompt is typed in the session's input but not sent: something opened over it, so send it there";

/// Right before typing into a tmux pane: may this send type at all? `read` runs one command and
/// gives its output (empty when it failed); the send's is [`index::run_bounded_env`] with a 5 s
/// bound.
///
/// First, no dialog may be open (#s336): a dialog takes the Enter that submits as its first
/// choice. Measured on Claude Code 2.1.314, the send's
/// own paste and Enter into an open permission prompt picked "Yes" and ran the command, the text
/// gone (a question's first option is selected as it opens, so it would take the Enter too). The
/// client's record says it waits (`target.client_wait`, Claude's alone; read as the target
/// resolved, so a dialog that opens in the moment before the Enter still takes it, as with
/// herdr), as herdr's send holds on.
///
/// Then the agent must still hold the pane's foreground, on the pane's own terminal (#s335). The
/// scan's reading may be seconds old and lets a state it could not read through, so both are read
/// again: `ps -o tty=,stat=` for the pid and the pane's `#{pane_tty}`. A suspended or backgrounded
/// agent leaves the pane to its shell, which would run the prompt as a command, and a process on
/// another terminal (a `claude` started through a pty wrapper inherits its starter's
/// `TMUX_PANE`) is not what the pane types into. Either, or a reading that fails, types nothing.
///
/// Last, the pane's screen must show the agent's input, empty (#s338), as herdr's send reads it:
/// a dialog the client's record does not name (a Codex approval, which no record shows; a kind
/// of wait not known here; one an older client shows only in its transcript) replaces it, and a
/// draft the reader has not sent would be submitted with the prompt.
fn tmux_before_typing(
    target: &index::PaneTarget,
    read: impl Fn(&[&str]) -> String,
) -> Result<(), String> {
    let index::PaneAddr::Tmux { sock, pane } = &target.addr else {
        return Err("not a tmux pane, so nothing was typed".into());
    };
    if target.client_wait {
        return Err(DIALOG_OPEN.into());
    }
    let pid = target.pid.to_string();
    let ps = read(&["ps", "-o", "tty=,stat=", "-p", &pid]);
    let mut tmux = vec!["tmux"];
    if let Some(sock) = sock {
        tmux.extend(["-L", sock.as_str()]);
    }
    tmux.extend(["display-message", "-p", "-t", pane.as_str(), "#{pane_tty}"]);
    let pane_tty = read(&tmux);
    pane_held_verdict(&ps, &pane_tty)?;
    match tmux_input_line(target.agent, &read(&tmux_capture(sock.as_deref(), pane))) {
        InputLine::Empty => Ok(()),
        InputLine::Draft => Err(INPUT_DRAFT.into()),
        InputLine::Missing => Err(INPUT_MISSING.into()),
    }
}

/// The command that reads a tmux pane's visible screen with its SGR codes, as herdr's `pane read
/// --ansi` gives it (#s338: Claude's input box reads the same off either, measured).
fn tmux_capture<'a>(sock: Option<&'a str>, pane: &'a str) -> Vec<&'a str> {
    let mut args = vec!["tmux"];
    if let Some(sock) = sock {
        args.extend(["-L", sock]);
    }
    args.extend(["capture-pane", "-p", "-e", "-t", pane]);
    args
}

/// What a send says when a tmux pane stays in a mode it could not leave (#s339).
const PANE_IN_MODE: &str = "the tmux pane is in a mode (copy mode, when scrolled back) that could not be left, so nothing was typed: leave it in the pane, then send again";

/// Return a tmux pane the reader scrolled back to its agent before typing (#s339). In copy mode
/// (measured on tmux 3.7c) a paste still reaches the agent's input, but the Enter only leaves
/// the mode, so nothing was submitted and the send said it was. `copy-mode -q` leaves any mode
/// (outside one it does nothing), as a person at the pane would before typing; the mode is read
/// again after, and a pane still in one (a tmux without `-q`), or one that cannot be read, holds.
/// The send reads it once more with the screen before its Enter (`tmux_send`'s `shows`), since a
/// reader may scroll back while it waits for the paste to show. `read` runs a command for its
/// output, as for [`tmux_before_typing`]; `quit` leaves the mode.
fn leave_pane_mode(
    sock: Option<&str>,
    pane: &str,
    read: impl Fn(&[&str]) -> String,
    quit: impl FnOnce() -> Result<()>,
) -> Result<(), String> {
    match pane_modes(sock, pane, &read) {
        Some(0) => return Ok(()),
        Some(_) => {}
        None => return Err("the tmux pane could not be read, so nothing was typed".into()),
    }
    if quit().is_err() || pane_modes(sock, pane, &read) != Some(0) {
        return Err(PANE_IN_MODE.into());
    }
    Ok(())
}

/// What a relay says while a tmux pane is in a mode it will not leave (#s819).
pub(crate) const PANE_IN_COPY_MODE: &str = "the pane is in copy mode";

/// A send that must not take a pane out of its mode (#s819's relay): a pane in one holds, and so
/// does one whose mode cannot be read. Nothing is run against the pane.
fn stay_out_of_pane_mode(
    sock: Option<&str>,
    pane: &str,
    read: impl Fn(&[&str]) -> String,
) -> Result<(), String> {
    match pane_modes(sock, pane, &read) {
        Some(0) => Ok(()),
        Some(_) => Err(PANE_IN_COPY_MODE.into()),
        None => Err("the tmux pane could not be read, so nothing was typed".into()),
    }
}

/// How many modes a tmux pane is in (`#{pane_in_mode}`, a count: a chooser can be open over copy
/// mode), or `None` when it cannot be read.
fn pane_modes(sock: Option<&str>, pane: &str, read: &impl Fn(&[&str]) -> String) -> Option<u32> {
    let mut args = vec!["tmux"];
    if let Some(sock) = sock {
        args.extend(["-L", sock]);
    }
    args.extend(["display-message", "-p", "-t", pane, "#{pane_in_mode}"]);
    read(&args).trim().parse().ok()
}

/// What the agent's input holds on a tmux pane's screen (#s338): Claude's box as herdr's send
/// reads it, Codex's composer as [`codex_input_line`] does.
fn tmux_input_line(agent: claude_replay_core::Agent, screen: &str) -> InputLine {
    if agent == claude_replay_core::Agent::CODEX {
        codex_input_line(screen)
    } else {
        herdr_input_line(screen)
    }
}

/// [`tmux_before_typing`]'s foreground verdict over what it read: `ps`'s `tty stat` line
/// (`ttys022 S+` on macOS, `pts/3 Sl+` on Linux) and tmux's `/dev/…` path of the pane's terminal.
fn pane_held_verdict(ps: &str, pane_tty: &str) -> Result<(), String> {
    let mut fields = ps.split_whitespace();
    let (Some(tty), Some(stat)) = (fields.next(), fields.next()) else {
        return Err("the agent's process could not be read, so nothing was typed".into());
    };
    let pane_tty = pane_tty.trim();
    if pane_tty.is_empty() {
        return Err("the tmux pane could not be read, so nothing was typed".into());
    }
    if pane_tty.strip_prefix("/dev/").unwrap_or(pane_tty) != tty {
        return Err(
            "the agent runs on another terminal than its tmux pane, so nothing was typed: send from the pane"
                .into(),
        );
    }
    if !index::holds_foreground(stat) {
        return Err(index::SendRefusal::PaneNotForeground.as_str().into());
    }
    Ok(())
}

/// One command's output for a check right before typing, empty when it failed or took over 5 s.
pub(crate) fn read_bounded(args: &[&str]) -> String {
    index::run_bounded_env(args, &[], std::time::Duration::from_secs(5))
}

/// Right before typing into a herdr pane (#s877): the agent must still hold its terminal's
/// foreground, read again by `ps -o stat=` for its pid (`read` runs it, as for
/// [`tmux_before_typing`]). A Claude client in the plain renderer suspended with Ctrl-Z leaves
/// its input box drawn, empty, above the shell's prompt, which [`herdr_input_line`] reads as an
/// empty input, and herdr still names the session and calls it idle (measured, herdr 0.9.5 and
/// Claude Code 2.1.337); the scan's reading may be seconds old. So a stopped or backgrounded
/// agent, or a state that cannot be read, types nothing: the shell would take the text, and run
/// each line of it as a command.
pub(crate) fn agent_holds_foreground(
    pid: u32,
    read: &dyn Fn(&[&str]) -> String,
) -> Result<(), String> {
    let pid = pid.to_string();
    let stat = read(&["ps", "-o", "stat=", "-p", &pid]);
    let stat = stat.trim();
    if stat.is_empty() {
        return Err("the agent's process could not be read, so nothing was typed".into());
    }
    if !index::holds_foreground(stat) {
        return Err(index::SendRefusal::PaneNotForeground.as_str().into());
    }
    Ok(())
}

/// What `herdr agent get <pane>` says, reduced to the two facts a send needs (#s226): the
/// agent's state (`idle`, `working`, `blocked`, `done`, `unknown`) and the Claude session herdr's
/// hook reported for the pane (`agent_session.value`). Read at the reply's top level or under
/// `result` / `agent`, never from anywhere deeper, where another pane's record could answer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HerdrAgent {
    pub status: Option<String>,
    pub session: Option<String>,
}

pub fn parse_herdr_agent(reply: &str) -> HerdrAgent {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(reply) else {
        return HerdrAgent::default();
    };
    let record = ["", "/result", "/agent", "/result/agent"]
        .iter()
        .filter_map(|at| v.pointer(at))
        .find(|r| r.get("agent_status").is_some() || r.get("agent_session").is_some());
    let Some(record) = record else {
        return HerdrAgent::default();
    };
    HerdrAgent {
        status: record
            .get("agent_status")
            .and_then(|s| s.as_str())
            .map(str::to_string),
        session: record
            .pointer("/agent_session/value")
            .and_then(|s| s.as_str())
            .map(str::to_string),
    }
}

/// One pane's agent as `herdr agent list` reports it (#s238): the pane, the session herdr's hook
/// named there at the agent's start (`agent_session.value`, Claude only), and herdr's own status
/// for it, which herdr reads off the screen it draws for that pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HerdrPane {
    pub pane: String,
    pub session: Option<String>,
    pub status: String,
    /// The pane is the one herdr has focused (`focused`, #s1018): a turn that finishes there reads
    /// `idle` at once, whether or not anyone is looking, so its `idle` proves nothing until the
    /// focus moves away.
    pub focused: bool,
}

/// The panes of a `herdr agent list` reply (`result.agents[]`, measured on herdr 0.9.5); an entry
/// without a pane id or a status is left out.
pub fn parse_herdr_agent_list(reply: &str) -> Vec<HerdrPane> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(reply) else {
        return Vec::new();
    };
    let Some(agents) = ["/result/agents", "/agents"]
        .iter()
        .find_map(|at| v.pointer(at).and_then(|a| a.as_array()))
    else {
        return Vec::new();
    };
    agents
        .iter()
        .filter_map(|a| {
            Some(HerdrPane {
                pane: a.get("pane_id")?.as_str()?.to_string(),
                session: a
                    .pointer("/agent_session/value")
                    .and_then(|s| s.as_str())
                    .map(str::to_string),
                status: a.get("agent_status")?.as_str()?.to_string(),
                focused: a.get("focused").and_then(|f| f.as_bool()) == Some(true),
            })
        })
        .collect()
}

/// `herdr agent list` from the server at `socket`, when it is a socket of this user (#s238).
pub fn herdr_agent_list(socket: &str) -> Result<Vec<HerdrPane>> {
    let socket = herdr_socket_ok(socket)?;
    let reply = herdr_cli(&herdr_program(), &socket, &["agent", "list"])?;
    Ok(parse_herdr_agent_list(&reply))
}

/// What the Claude pane's input box holds, read off `herdr pane read --source visible --ansi`
/// (#s226). Measured on aries-black (herdr 0.9.5, Claude Code 2.1.309): the box is the LAST pair of
/// `─` rules on screen with the prompt `❯` and a NO-BREAK SPACE on its first line; an empty
/// input shows a DIM suggestion (`ESC[2m`); a typed draft is not dim, and a second line of it
/// continues below, indented; a permission dialog REPLACES the box. So the box is found by its
/// rules, everything in it after the prompt counts, and only text drawn wholly dim is empty.
///
/// Each of those marks is read at the POSITION the real box draws it (#s867), because position is
/// what no styling choice moves and no reader rewrites: the rules at column 0 as a run the width
/// of the pane, and the prompt opening the line between them (`herdr_box_body`, which every reader
/// of the box goes through). Measured 2026-12-05 on Claude Code 2.1.337, over 19 boxes: ten raw
/// captures (an empty box of 1515 bytes, sha256 8d4a7f89…, rules 119 of 119 columns at lines 35
/// and 37 of 40 with the prompt at column 0 of 36; panes of 22 and 52 lines; widths of 22, 39 and
/// 64 columns; the four permission modes; a draft wrapped to three lines, which grows the box
/// upward) and nine live panes of 49 lines.
///
/// HOW FAR the box sits above the foot is read by nothing, because the client's own footer has no
/// bounded height: see `herdr_box_body`, which records what that cost, and #s871 for the defect it
/// leaves open.
///
/// A box whose draft is taller than it can show is SCROLLED (#s874): its top rule is drawn as
/// `─── ↑ N more ───` and the prompt line is hidden with the lines above. That screen reads
/// `Draft` when the body under it shows text that is not dim, since a scrolled box always holds
/// a draft. `herdr_box_body` says exactly which line counts as that top.
///
/// Before this, an indented rule counted as a rule and the prompt was found anywhere on its line,
/// so a screen that is no box could satisfy the lot. Three things it does NOT decide, each
/// measured rather than assumed. A draft is still told from a suggestion by how it is PAINTED.
/// The prompt and its no-break space are NOT box-exclusive: #s226's own fixture records a
/// permission dialog whose choices carry the same pair, and the pair is composed at render time
/// and written nowhere in the client's bundle (#s819). And it is NOT what keeps the real dialog
/// screens out: at least 9 of the 19 `dialog.rs` is built on draw two full-width rules at column 0,
/// so their geometry is accepted and the prompt refuses them — and letting the prompt open any
/// body line rather than the first leaves every one of those verdicts unchanged, so what refuses
/// them is carrying no prompt pair at all. The opening refinement earns its place on the shape
/// this task was filed for, an indented pointed row drawn inside the rules
/// (`no_dialog_screen_in_the_fixtures_is_read_as_an_input_box` pins the first,
/// `herdr_input_line_wants_the_boxs_rules_and_prompt_where_the_box_draws_them` the second).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputLine {
    Empty,
    Draft,
    Missing,
}

/// One SGR code's effect on "dim": `2` sets it, a reset (`0`, empty) or `22` clears it, and a
/// colour's sub-parameters are skipped whole — `38;2;r;g;b` and `38;5;n` (and the `48`/`58`
/// forms) carry numbers that are not attributes, and the colon form `38:2::r:g:b` is a single
/// parameter. Read naively, the `2` in a truecolor code turned dim on, so a draft Claude colours
/// read as an empty box (the second review of #s226).
fn sgr_dim(code: &str, dim: &mut bool) {
    sgr_attr(code, "2", "22", dim);
}

/// One SGR code's effect on one attribute, set by `set` and cleared by `clear` or a reset, a
/// colour's sub-parameters skipped whole as [`sgr_dim`] says.
fn sgr_attr(code: &str, set: &str, clear: &str, on: &mut bool) {
    let params: Vec<&str> = code.split(';').collect();
    let mut i = 0;
    while i < params.len() {
        match params[i] {
            p if p == set => *on = true,
            p if p == clear || p.is_empty() || p == "0" => *on = false,
            "38" | "48" | "58" => {
                i += match params.get(i + 1) {
                    Some(&"5") => 2,
                    Some(&"2") => 4,
                    _ => 0,
                };
            }
            _ => {}
        }
        i += 1;
    }
}

/// Whether a line's first visible character is drawn in reverse video (SGR `7`).
fn starts_reversed(line: &str) -> bool {
    let mut reversed = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            return reversed;
        }
        if chars.next() != Some('[') {
            continue;
        }
        let mut code = String::new();
        for d in chars.by_ref() {
            if ('\u{40}'..='\u{7e}').contains(&d) {
                if d == 'm' {
                    sgr_attr(&code, "7", "27", &mut reversed);
                }
                break;
            }
            code.push(d);
        }
    }
    false
}

/// A line's text with its SGR codes, as `(char, dim)` for every visible character.
/// Escape sequences are skipped whole, by their own grammar, so none can swallow the text after
/// it: a CSI (`ESC [`) ends at its final byte (`@` to `~`, so `ESC[2~` too, not only a letter), an
/// OSC (`ESC ]`, such as a hyperlink) at BEL or `ESC \`, and any other escape is two characters.
fn visible_cells(line: &str, dim: &mut bool) -> Vec<(char, bool)> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push((c, *dim));
            continue;
        }
        match chars.next() {
            Some('[') => {
                let mut code = String::new();
                for d in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&d) {
                        if d == 'm' {
                            sgr_dim(&code, dim);
                        }
                        break;
                    }
                    code.push(d);
                }
            }
            Some(']') => {
                while let Some(d) = chars.next() {
                    if d == '\u{7}' || (d == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// WHERE the Claude pane's input box is: the lines between its rules, or none where the screen
/// draws no box. One finder, because there were two and they could drift (#s867): this one and
/// `herdr_input_images`, whose own comment claimed it found the box "as `herdr_input_line` finds
/// it" while keeping a looser copy of the search. A screen the box's marks do not fit is no box,
/// and every caller reads that as nothing may be typed or nothing attached. With the lines it
/// says whether the box is SCROLLED (#s874): its top is the client's `─── ↑ N more ───` and its
/// prompt line is out of sight.
fn herdr_box_body(lines: &[&str]) -> Option<(std::ops::Range<usize>, bool)> {
    const RULE: char = '\u{2500}';
    // The real rule spans the pane: measured 119 of 119 visible columns on both of the box's
    // rules, in a raw 2.1.337 capture (`control-empty-input-2.1.337.ansi`, sha256 8d4a7f89…) and
    // on live panes of denali and diablo. A line that merely BEGINS with `─` is not a rule — a
    // table a tool drew, a rendered `---`, a diff separator — and taking one for a rule is a way
    // to form a pair around a line that is no box at all. 8 is far below every rule measured and
    // far above such a line's run.
    const RULE_MIN: usize = 8;
    // NOT CHECKED HERE: how far above the foot of the screen the box sits. A box further up has
    // SCROLLED and is not the one a key would reach, so reading a stale one as live is how a
    // dialog could be typed into (#s871, still open) — but no distance measured so far tells the
    // two apart, on 2.1.337, by measurement rather than argument. What sits below a LIVE box is
    // the client's own footer, whose height is the READER's and not the client's: the status
    // line, whose height is a documented
    // setting (1, 2, 3 and 4 lines give gaps of 2, 3, 4 and 5 — the box moves up one line per
    // status line, so the gap is its height plus one for the mode line), and then a
    // background-agent panel drawn while the session runs background AGENTS: a blank line,
    // `main`, and one row per RUNNING agent, up to five, the most measured, with no sign of a
    // cap (#s873, 2.1.337, a live pane with a 1-line status line: 5, 4, 3, 2 and 1 agents put
    // the bottom rule 9, 8, 7, 6 and 5 above the foot, none 2; a finished agent's row went
    // within 10 s, and a background shell task drew no row). So no bound can be trusted to sit
    // between the footer and a dialog: a 4-line status line and 5 agents give 12, against 13 or
    // 14 for every dialog measured, a sixth agent reaches 13 and an eighth passes 14. A hold on
    // a healthy box is worse than a refusal, too, since it comes AFTER the paste on the send
    // path, answering `failed: typed and left in the input, not sent` (a bound of 4 did that to
    // a 4-line status line and to a one-agent panel alike). The gap is recorded as a
    // measurement in the cases and decides nothing.
    // #s871 carries what else the mechanism cannot be (the footer's own wording, the dialog
    // parser, herdr's status) so the next attempt does not re-derive it.
    //
    // THE RULE FOR WHOEVER TIGHTENS THIS NEXT, which is the general lesson and not this fix:
    // what a false `Missing` costs depends on WHICH look asks. Before anything is typed — the
    // send's verdict, the pre-paste look — it is a refusal with a clean pane, recoverable and
    // saying so. After the paste it is `failed: typed and left in the input, not sent`, with the
    // text sitting in someone's input, because the Enter waits for a DRAFT and anything else by
    // its deadline holds (`paste_then_enter`). So a mark may be tightened on evidence from an
    // idle screen only if it still reads a BUSY one — the two sides of this were found
    // independently, a reader too strict where strictness costs most and a look too loose where
    // it costs least (#s866), and the cases hold a draft and an image count under the tall
    // footer for exactly that reason.
    //
    // A LONG DRAFT reshapes the box, measured on 2.1.337 for #s872, and neither shape is a
    // dialog. Over the client's COLLAPSE threshold — between 800 and 850 characters, the same
    // at 40, 60, 80 and 100 columns — a paste becomes the one-line `[Pasted text #1]`, so the
    // relay's 2,000-character envelope leaves a 3-line box at any width. BELOW it the draft
    // wraps, and a draft taller than the box's visible height is SCROLLED: the top rule is
    // drawn as `─── ↑ N more ───` and the PROMPT LINE is hidden with the scrolled-off lines,
    // so the first visible body line is the draft itself. Looking for the prompt cannot mend
    // that, since the prompt is drawn nowhere, and loosening RULE_MIN would not either.
    //
    // That band is on the relay's own path: the visible height scales with the PANE, measured
    // about 21 body lines at 50 rows but between 6 and 9 at 24, so an ordinary 80x24 terminal
    // scrolled at 700 characters while 400 left an 8-line box intact. A body of roughly 500 to
    // 849 characters lands there. Until #s874 that screen read `Missing`, and after a paste
    // that answers `typed and left in the input, not sent`.
    //
    // So the scroll indicator is read as what it is: positive evidence of a draft. The client
    // draws it on the input box only, and only when the box holds more text than it shows. The
    // chosen TOP line may be that indicator instead of a strict rule, and then the box is
    // SCROLLED and its reader answers `Draft`. It is matched as a WHOLE line, never by its
    // arrow: the rule glyph at column 0, a space, `↑`, a space, a decimal count, ` more`, a
    // space, rule glyphs to the end. Six of the 19 real dialog screens draw `↑` in a hint line
    // ("Enter to select · ↑/↓ to navigate"), and a reader keyed on the arrow would take such a
    // screen for a box holding a draft and press Enter into the dialog. None of them draws the
    // arrow on a line that opens with the rule glyph. The BOTTOM must still be a strict rule:
    // the bottom rule stays full width in every scrolled box measured, and a `↓ N more` there
    // was never seen. An indented indicator, one with no count, and one whose arrow is not
    // U+2191 are no box. `a_scrolled_draft_hides_its_prompt_and_reads_as_a_draft` holds the
    // shapes, from the bytes of a real capture.
    //
    // Two tests, and which one does what matters. The PAIR is chosen by the old finder's test,
    // a line whose first visible non-blank cell is the rule glyph, however indented or short;
    // then BOTH lines chosen must be rules in the strict sense, at COLUMN 0 (as every measured
    // rule is) and a run of RULE_MIN or more, or there is no box. So every box this finder
    // accepts the old one accepted too, and it only ever refuses more. (The one widening, the
    // scroll indicator as the top, is a line the old test accepted as well, and the old reader
    // then refused it for want of a prompt.) Choosing the pair by the
    // strict test instead would STEP OVER a line that is rule-like and not a rule, and that is
    // a hole the review of #s867 found: the four plan approvals draw one indented `─` line and
    // no other, so under a stale box still on screen above one (#s871's shape) the search went
    // past the dialog's line and paired the stale box's own rules, which read as a live empty
    // box. Here that indented line stops the search and the pair it forms is refused.
    // What it costs is a draft whose wrapped line begins with `─`, which reads `Missing` rather
    // than `Draft`, as it did under the old finder: a hold, never a send into the wrong place.
    // Claude Code 2.1.339's "Exit plan mode?" (#s903) draws no `─` line at all: its top is a
    // run of `▔` (U+2594), drawn on every plan dialog measured (23 of 216 screens, every one a
    // plan dialog, none an idle box in plan mode). So that line stops the search too, and the
    // pair it forms is refused the same way.
    const PLAN_TOP: char = '\u{2594}';
    let rule_like = |line: &&str| {
        visible_cells(line, &mut false)
            .iter()
            .find(|(c, _)| !c.is_whitespace())
            .is_some_and(|(c, _)| *c == RULE || *c == PLAN_TOP)
    };
    let is_rule = |line: &str| {
        let cells = visible_cells(line, &mut false);
        cells.first().is_some_and(|(c, _)| *c == RULE)
            && cells.iter().take_while(|(c, _)| *c == RULE).count() >= RULE_MIN
    };
    // The client's scroll indicator, `─── ↑ N more ───`, as a whole line (#s874).
    let is_scroll_indicator = |line: &str| {
        let text: String = visible_cells(line, &mut false)
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        let text = text.trim_end();
        // The rule glyph opens the line at column 0 and closes it, as on a rule.
        let Some(middle) = text.strip_prefix(RULE) else {
            return false;
        };
        let Some(middle) = middle.trim_start_matches(RULE).strip_suffix(RULE) else {
            return false;
        };
        let middle = middle.trim_end_matches(RULE);
        let Some(count) = middle
            .strip_prefix(" \u{2191} ")
            .and_then(|m| m.strip_suffix(" more "))
        else {
            return false;
        };
        !count.is_empty() && count.chars().all(|c| c.is_ascii_digit())
    };
    // The box: the last rule-like line and the one above it. The bottom is a rule; the top is a
    // rule, or the scroll indicator of a box holding more than it shows.
    let bottom = lines.iter().rposition(rule_like)?;
    let top = lines[..bottom].iter().rposition(rule_like)?;
    let scrolled = is_scroll_indicator(lines[top]);
    (is_rule(lines[bottom]) && (is_rule(lines[top]) || scrolled))
        .then(|| (top + 1..bottom, scrolled))
}

pub fn herdr_input_line(screen: &str) -> InputLine {
    const GLYPH: char = '\u{276f}';
    const NBSP: char = '\u{a0}';
    let lines: Vec<&str> = screen.lines().collect();
    let Some((at, scrolled)) = herdr_box_body(&lines) else {
        return InputLine::Missing;
    };
    let body = &lines[at];
    if scrolled {
        // A scrolled box (#s874): the prompt line is out of sight, and what shows is the draft
        // the client scrolled. It reads as one only where the body shows text that is not dim;
        // a scrolled box with nothing to show is no shape the client was seen to draw.
        let mut dim = false;
        for line in body {
            if visible_cells(line, &mut dim)
                .iter()
                .any(|(c, dim)| !c.is_whitespace() && !dim)
            {
                return InputLine::Draft;
            }
        }
        return InputLine::Missing;
    }
    let Some(first) = body.first() else {
        return InputLine::Missing;
    };
    // The prompt OPENS that line, measured at column 0 wherever a real box was read. It used to
    // be found anywhere on the line, so a pointed row that a dialog indents satisfied it. The
    // line's own escapes come first, so the column is counted in VISIBLE cells, never bytes.
    let mut dim = false;
    let opening = visible_cells(first, &mut dim);
    if !matches!(opening.first(), Some((c, _)) if *c == GLYPH)
        || !matches!(opening.get(1), Some((c, _)) if *c == NBSP)
    {
        return InputLine::Missing;
    }
    let mut after: Vec<(char, bool)> = opening[2..].to_vec();
    for line in &body[1..] {
        after.extend(visible_cells(line, &mut dim));
    }
    let drafted = after.iter().any(|(c, dim)| !c.is_whitespace() && !dim);
    if drafted {
        InputLine::Draft
    } else {
        InputLine::Empty
    }
}

/// Whether a Claude pane's screen shows the session's OWN prompt with no turn running
/// (aries#s8007): what `agent-monitor relay` reads, beside the transcript, before it types into a
/// session whose record says `busy` or whose herdr says `working` for its background helpers.
/// Measured on client 2.1.358, in private tmux and herdr servers, a running turn (a reply, a
/// tool, a compaction; manual and bypass modes; 40 to 160 columns) shows a spinner line above the
/// input box, opening at column 0 with one of the spinner's frames (`●` under reduced motion) and
/// holding `…`, and `esc to interrupt` in the footer, which a narrow pane cuts off and the
/// focused agent list replaces. A prompt that stands shows neither: the line there then is
/// `✻ Waiting for 1 background agent to finish`. So either mark is a turn running, and so is a
/// screen with no input box.
///
/// Seeing neither mark proves nothing of a layout nobody measured, and a helper's view is no
/// prompt of the session's: what is typed there goes to the helper (its box says
/// `Message @<helper>…`). So the screen must also SHOW that the view is the session's own: the
/// list below the box has `main` as the row shown, its circle filled (`⏺ main`, `●` as the
/// client draws it off macOS, `❯` before it where the list has the focus). A helper's view
/// shows `◯ main`. A pane of 15 rows or fewer draws no list under a one-line status line, so it
/// reads busy.
pub fn claude_prompt_stands(screen: &str) -> bool {
    const SPINNER: [char; 7] = ['·', '✢', '✳', '✶', '✻', '✽', '*'];
    let raw: Vec<&str> = screen.lines().collect();
    let Some((body, _)) = herdr_box_body(&raw) else {
        return false;
    };
    let lines: Vec<String> = raw
        .iter()
        .map(|line| {
            visible_cells(line, &mut false)
                .into_iter()
                .map(|(c, _)| c)
                .collect()
        })
        .collect();
    // The box's top rule and all below it.
    let (above, from_box) = lines.split_at(body.start - 1);
    if from_box.iter().any(|l| l.contains("esc to interrupt")) {
        return false;
    }
    let helper_box = lines[body.start]
        .strip_prefix("\u{276f}\u{a0}")
        .is_some_and(|l| l.starts_with("Message @"));
    // Only below the box: a reply's bullet above it is drawn with the same circle. And only the
    // list's own row, the last `main` with a circle, under the blank line the list opens with: a
    // status line may say `\u{25cf} main` of a branch.
    let below = &lines[body.end + 1..];
    let main_shown = below.iter().enumerate().rev().find_map(|(at, line)| {
        let row = line.trim_start();
        let row = row.strip_prefix('\u{276f}').unwrap_or(row).trim_start();
        let rest = row
            .strip_prefix(['\u{23fa}', '\u{25cf}', '\u{25ef}'])?
            .strip_prefix(" main")?;
        (rest.is_empty() || rest.starts_with(' '))
            .then(|| !row.starts_with('\u{25ef}') && at > 0 && below[at - 1].trim().is_empty())
    }) == Some(true);
    if helper_box || !main_shown {
        return false;
    }
    // A spinner line a narrow pane wrapped goes on indented; the tip under it is its own (`⎿`).
    !above.iter().enumerate().any(|(at, line)| {
        let mut opening = line.chars();
        let (frame, space) = (opening.next(), opening.next());
        let mut paragraph = std::iter::once(line).chain(above[at + 1..].iter().take_while(|l| {
            l.starts_with(' ') && !l.trim().is_empty() && !l.trim_start().starts_with('⎿')
        }));
        space == Some(' ')
            && match frame {
                Some(c) if SPINNER.contains(&c) => paragraph.any(|l| l.contains('…')),
                // Under reduced motion the spinner is `●`, which on Linux opens a reply too, so
                // its `…` must stand where a spinner's does: at the end, or before `(`.
                Some('●') => paragraph.any(|l| l.trim_end().ends_with('…') || l.contains("… (")),
                _ => false,
            }
    })
}

/// What Codex's composer holds, read off a pane's visible screen with its SGR codes (#s338).
/// Measured on codex-cli 0.166.0 in a tmux pane: the composer is the LAST line whose text starts
/// with the prompt `›` and a space (the person's earlier messages above it start so too); an
/// empty one shows a DIM placeholder ("Ask Codex to do anything"), a draft is not dim. An
/// approval ("Would you like to run the following command?") draws its chosen option the same
/// way, `› 1. Yes, proceed (y)`, below the composer's place, in reverse video and above "Press
/// enter to confirm or esc to cancel". So a last such line whose text goes on with a number and a
/// dot, drawn reversed or with that footer below, is a menu: no composer, and nothing may be
/// typed. A prompt that opens with a numbered list, pasted into the composer, is neither.
pub fn codex_input_line(screen: &str) -> InputLine {
    const PROMPT: &str = "\u{203a} ";
    let text = |line: &str| -> String {
        visible_cells(line, &mut false)
            .into_iter()
            .map(|(c, _)| c)
            .collect()
    };
    let lines: Vec<&str> = screen.lines().collect();
    let Some(at) = lines.iter().rposition(|l| text(l).starts_with(PROMPT)) else {
        return InputLine::Missing;
    };
    let rest: Vec<(char, bool)> = visible_cells(lines[at], &mut false)
        .into_iter()
        .skip(PROMPT.chars().count())
        .collect();
    let words: String = rest.iter().map(|(c, _)| *c).collect();
    let words = words.trim_start();
    let digits = words.chars().take_while(char::is_ascii_digit).count();
    let menu = digits > 0
        && words[digits..].starts_with(". ")
        && (starts_reversed(lines[at])
            || lines[at + 1..]
                .iter()
                .any(|l| text(l).contains("Press enter to confirm")));
    if menu {
        return InputLine::Missing;
    }
    if rest.iter().any(|(c, dim)| !c.is_whitespace() && !dim) {
        InputLine::Draft
    } else {
        InputLine::Empty
    }
}

/// How many images the Claude pane's input box holds (#s237): each pasted image shows there as
/// `[Image #N]` (measured, Claude Code 2.1.310), counted in the LAST box on screen, as
/// `herdr_input_line` finds it. The box was empty before the paste (`herdr_send_verdict`), so
/// every one there is ours. A SCROLLED box (#s874) is counted by what it shows: the images were
/// pasted first, so they are the lines that scroll out of sight, and the count can only come out
/// LOW, which holds the send with nothing typed after them. It never counts one that is not there.
pub fn herdr_input_images(screen: &str) -> usize {
    let lines: Vec<&str> = screen.lines().collect();
    let Some((at, _)) = herdr_box_body(&lines) else {
        return 0;
    };
    // The box's lines joined, so a token the box wrapped (`[Image` / `#2]`) still counts.
    let joined: String = lines[at]
        .iter()
        .map(|l| {
            visible_cells(l, &mut false)
                .into_iter()
                .map(|(c, _)| c)
                .collect::<String>()
                .trim()
                .to_string()
        })
        .collect();
    joined.matches("[Image").count()
}

/// The herdr send's checks, PURE (#s226): the pane is PROVEN to run this session (herdr's own
/// hook says so, on top of the scan's proven link), no dialog is open, and the input holds no
/// draft. Each refusal says what to do, since the reader acts in the pane, not here.
pub fn herdr_send_verdict(
    sid: &str,
    pane: &str,
    agent: &HerdrAgent,
    input: InputLine,
    client_wait: bool,
) -> Result<(), String> {
    herdr_names(sid, pane, agent)?;
    if agent.status.as_deref() == Some("blocked") || client_wait {
        return Err(DIALOG_OPEN.into());
    }
    match input {
        InputLine::Missing => Err(INPUT_MISSING.into()),
        InputLine::Draft => Err(INPUT_DRAFT.into()),
        InputLine::Empty => Ok(()),
    }
}

/// herdr's own hook says the pane runs THIS session (#s226): the first check of a send, and of
/// reading or answering a dialog (#s298).
fn herdr_names(sid: &str, pane: &str, agent: &HerdrAgent) -> Result<(), String> {
    match agent.session.as_deref() {
        None => Err(format!(
            "herdr does not say which session runs in pane {pane}: run `herdr integration install claude` on this machine, then send again"
        )),
        Some(other) if other != sid => Err(format!(
            "pane {pane} runs another session ({other}), not this one: nothing was typed"
        )),
        Some(_) => Ok(()),
    }
}

/// A herdr pane id as herdr writes it: `w`, the workspace, `:p`, the pane, each part letters or
/// digits (#s244, measured on herdr 0.9.5: workspaces count `w2`…`w7` then `wA`…`wM`, so `wH:p1`
/// is as much herdr's as `w1:p2`). Anything else, from another process's environment, is never
/// handed to the herdr CLI, where it could read as a flag.
pub fn herdr_pane_id_ok(pane: &str) -> bool {
    let Some((w, p)) = pane.split_once(":p") else {
        return false;
    };
    let part = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric());
    w.strip_prefix('w').is_some_and(part) && part(p)
}

/// This process's effective uid, read as the owner of a file it just made (no libc in a plain
/// build; the home directory's owner is not the same thing under a job shell that runs as
/// another user). It never changes, so it is read once: the state pass checks a herdr socket
/// every few seconds (#s238).
fn effective_uid() -> Result<u32> {
    use std::os::unix::fs::MetadataExt;
    static UID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    if let Some(uid) = UID.get() {
        return Ok(*uid);
    }
    // One name per call: two sends at once must not remove each other's probe.
    static PROBES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = PROBES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let probe = std::env::temp_dir().join(format!("agent-monitor-uid-{}-{n}", std::process::id()));
    std::fs::write(&probe, b"").context("a scratch file to read this process's uid")?;
    let uid = std::fs::metadata(&probe).map(|m| m.uid());
    let _ = std::fs::remove_file(&probe);
    let uid = uid?;
    Ok(*UID.get_or_init(|| uid))
}

/// The pane's herdr socket, when it is one we may talk to: an absolute path named `herdr.sock`
/// that is a socket owned by this process's own user (it comes from another process's
/// environment, so it is checked rather than trusted).
pub(crate) fn herdr_socket_ok(socket: &str) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let path = std::path::PathBuf::from(socket);
    if !path.is_absolute() || path.file_name() != Some(std::ffi::OsStr::new("herdr.sock")) {
        anyhow::bail!("{socket} is not a herdr socket path");
    }
    let meta = std::fs::metadata(&path).with_context(|| format!("the herdr socket {socket}"))?;
    if !meta.file_type().is_socket() || meta.uid() != effective_uid()? {
        anyhow::bail!("{socket} is not a herdr socket of this user");
    }
    Ok(path)
}

/// The prompt as herdr types it: a carriage return becomes a newline and every other control
/// character goes, so nothing in it can act as a key — a CR submitting the first line before the
/// Enter-time checks, an ESC interrupting the agent. tmux's bracketed paste keeps them inert;
/// whether herdr's `send_text` does was not measured.
fn herdr_text(prompt: &str) -> String {
    prompt
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// The herdr command, final when `AGENT_MONITOR_HERDR` names one (a test's stand-in), else
/// `herdr` on PATH.
pub(crate) fn herdr_program() -> std::ffi::OsString {
    std::env::var_os("AGENT_MONITOR_HERDR")
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "herdr".into())
}

/// How long one herdr step may take before the send gives up (a hung herdr must not hold the
/// request, nor the reader's pending send, for ever).
#[cfg(not(test))]
const HERDR_STEP: std::time::Duration = std::time::Duration::from_secs(5);
/// The tests' stand-in herdr is a shell script, and on a loaded machine one answered later than
/// the 5 s a real herdr gets (#s300: three test processes side by side failed 4 runs of 18, each
/// "herdr agent get … did not answer within 5s", and CI's Linux runner once). No test measures
/// the bound, so a test gets more of it.
#[cfg(test)]
const HERDR_STEP: std::time::Duration = std::time::Duration::from_secs(30);

/// Run `herdr` against the pane's own server and return its stdout. Every step addresses that
/// one server the same way, by `HERDR_SOCKET_PATH` (as herdr sets it in its panes), so the checks
/// and the typing can never reach two servers whose pane ids repeat; the monitor's own `HERDR_*`
/// variables (it may itself run in a herdr pane) are removed first. Each step is bounded at
/// `HERDR_STEP`, its two pipes read side by side. herdr reports an error as JSON on stderr with
/// exit 1.
fn herdr_cli(program: &std::ffi::OsStr, socket: &std::path::Path, args: &[&str]) -> Result<String> {
    herdr_run(program, Some(socket), args)
}

/// [`herdr_cli`] with the server optional: `herdr session list` names every server and addresses
/// none (#s387, the Herdr layout reader). The monitor's own `HERDR_*` variables are removed either
/// way, so a monitor running in a herdr pane never asks its own server by accident.
pub(crate) fn herdr_run(
    program: &std::ffi::OsStr,
    socket: Option<&std::path::Path>,
    args: &[&str],
) -> Result<String> {
    use std::io::Read;
    let mut cmd = std::process::Command::new(program);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("HERDR_") {
            cmd.env_remove(key);
        }
    }
    if let Some(socket) = socket {
        cmd.env("HERDR_SOCKET_PATH", socket);
    }
    let mut child = cmd
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("herdr {}", args.join(" ")))?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = std::time::Instant::now() + HERDR_STEP;
    let timed_out = || {
        anyhow::anyhow!(
            "herdr {} did not answer within {}s",
            args.join(" "),
            HERDR_STEP.as_secs()
        )
    };
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(match other {
                    Err(e) => anyhow::Error::from(e).context("wait for herdr"),
                    _ => timed_out(),
                });
            }
        }
    };
    // A grandchild holding the pipes open must not hold the request either; a child that exited
    // just before the deadline still gets a moment for its last bytes.
    let left = || {
        deadline
            .saturating_duration_since(std::time::Instant::now())
            .max(std::time::Duration::from_millis(500))
    };
    let out = out.recv_timeout(left()).map_err(|_| timed_out())?;
    let err = err.recv_timeout(left()).unwrap_or_default();
    if !status.success() {
        anyhow::bail!(
            "herdr {} failed (exit {:?}): {}",
            args.first().unwrap_or(&""),
            status.code(),
            String::from_utf8_lossy(&err)
                .trim()
                .chars()
                .take(300)
                .collect::<String>()
        );
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Type the prompt into the pane through herdr's socket API (`pane.send_text`, one JSON line),
/// so it is never an argv: `herdr pane send-text` takes the text only as an argument (measured,
/// a `-` is typed literally). A multi-line prompt arrives as one draft; its newline does not
/// submit (measured).
fn herdr_send_text(socket: &std::path::Path, pane: &str, text: &str) -> Result<()> {
    herdr_send_text_on(&herdr_connect(socket)?, pane, text)
}

/// A connection to the pane's herdr server, bounded as every herdr step is.
fn herdr_connect(socket: &std::path::Path) -> Result<std::os::unix::net::UnixStream> {
    let stream = std::os::unix::net::UnixStream::connect(socket)
        .with_context(|| format!("connect to the herdr server at {}", socket.display()))?;
    stream.set_read_timeout(Some(HERDR_STEP))?;
    stream.set_write_timeout(Some(HERDR_STEP))?;
    Ok(stream)
}

/// [`herdr_send_text`] over a connection already made.
fn herdr_send_text_on(
    stream: &std::os::unix::net::UnixStream,
    pane: &str,
    text: &str,
) -> Result<()> {
    use std::io::{BufRead, Write};
    let request = json!({
        "id": "agent-monitor-send",
        "method": "pane.send_text",
        "params": {"pane_id": pane, "text": text},
    });
    let mut writer = stream;
    writer.write_all(format!("{request}\n").as_bytes())?;
    let mut reply = String::new();
    std::io::BufReader::new(stream)
        .read_line(&mut reply)
        .context("read the herdr server's reply")?;
    let v: serde_json::Value = serde_json::from_str(reply.trim()).context("the herdr reply")?;
    if v.get("id").and_then(|i| i.as_str()) != Some("agent-monitor-send")
        || v.pointer("/result/type").and_then(|t| t.as_str()) != Some("ok")
    {
        anyhow::bail!(
            "herdr did not type the prompt: {}",
            reply.trim().chars().take(300).collect::<String>()
        );
    }
    Ok(())
}

/// Where an image may go (#s237): only a live Claude session in a herdr pane takes one.
const IMAGES_HERDR_ONLY: &str =
    "images go only to a live Claude session in a herdr pane: nothing was sent";

/// How many images one message may carry, and how large (#s237): the same bounds as Codex native
/// mode's composer (`codex-workspace/attachments.js`).
pub const SEND_IMAGES_MAX: usize = 4;
const SEND_IMAGE_BYTES: usize = 4 * 1024 * 1024;
const SEND_IMAGES_BYTES: usize = 8 * 1024 * 1024;

/// The body `/api/send` may carry (#s237): four images as data URLs, base64 being 4/3 of the
/// bytes, and the prompt. A prompt alone keeps the 64 KiB it always had (`parse_send_body`).
pub const SEND_BODY_LIMIT: usize = 12 * 1024 * 1024;
const SEND_PROMPT_BYTES: usize = 64 * 1024;

/// The images of one send (#s237), checked, and where they are saved when the send gets that far:
/// `<cache root>/sent-images/<session>/`, since the session's transcript names the file it was
/// pasted from as the image's source, which must stay.
pub struct SentImages {
    pub items: Vec<SentImage>,
    pub dir: std::path::PathBuf,
}

pub struct SentImage {
    pub ext: &'static str,
    pub bytes: Vec<u8>,
}

impl SentImages {
    /// Write each image, 0600 in a 0700 directory, under a name of its own; the paths go into a
    /// terminal as a paste, so one with whitespace or a control character is refused.
    fn save(&self) -> Result<Vec<String>> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)
            .with_context(|| format!("make {}", self.dir.display()))?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut paths = Vec::new();
        for (i, image) in self.items.iter().enumerate() {
            let path = self.dir.join(format!("{stamp}-{}.{}", i + 1, image.ext));
            let text = path.to_str().context("an image path that is not UTF-8")?;
            if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
                anyhow::bail!("the image would be saved at {text}, which a paste cannot carry");
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .and_then(|mut f| f.write_all(&image.bytes))
                .with_context(|| format!("save {text}"))?;
            paths.push(text.to_string());
        }
        Ok(paths)
    }
}

/// The image a data URL carries, when it is a PNG, JPEG, WebP or GIF whose bytes say so and that
/// is within `SEND_IMAGE_BYTES`.
fn sent_image(url: &str) -> Result<SentImage, String> {
    let (head, data) = url
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))
        .ok_or("an image that is not a base64 data URL")?;
    let ext = match head {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => return Err("only PNG, JPEG, WebP and GIF images can be sent".into()),
    };
    let bytes =
        claude_replay_core::diff::base64_decode(data).ok_or("an image that is not base64")?;
    if bytes.is_empty() || bytes.len() > SEND_IMAGE_BYTES {
        return Err("each image must be between 1 byte and 4 MiB".into());
    }
    let signed = match ext {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        _ => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
    };
    if !signed {
        return Err(format!("an image whose contents are not {head}"));
    }
    Ok(SentImage { ext, bytes })
}

/// A `/api/send` body (#s237): the prompt as plain text, as it always was, or with `images=1`
/// a JSON `{"prompt": …, "images": [data URL, …]}`. Returns the prompt and the checked images.
fn parse_send_body(body: &[u8], with_images: bool) -> Result<(String, Vec<SentImage>), String> {
    if !with_images {
        if body.len() > SEND_PROMPT_BYTES {
            return Err("the prompt is over 64 KiB".into());
        }
        return Ok((String::from_utf8_lossy(body).trim().to_string(), Vec::new()));
    }
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "a send with images must be JSON")?;
    let prompt = v
        .get("prompt")
        .and_then(|p| p.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if prompt.len() > SEND_PROMPT_BYTES {
        return Err("the prompt is over 64 KiB".into());
    }
    let urls = v
        .get("images")
        .and_then(|i| i.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    if urls.len() > SEND_IMAGES_MAX {
        return Err(format!("at most {SEND_IMAGES_MAX} images per message"));
    }
    let images = urls
        .iter()
        .map(|u| sent_image(u.as_str().unwrap_or("")))
        .collect::<Result<Vec<_>, _>>()?;
    if images.iter().map(|i| i.bytes.len()).sum::<usize>() > SEND_IMAGES_BYTES {
        return Err("images in one message must total at most 8 MiB".into());
    }
    Ok((prompt, images))
}

/// Why a herdr or tmux send did not complete: a check held it (said to the reader as is), or a
/// step failed.
pub enum HerdrSendError {
    Held(String),
    Failed(anyhow::Error),
}

/// [`TypeHooks::gate`]: herdr's status and the screen.
pub type Gate<'a> = dyn Fn(Option<&str>, &dyn Fn() -> String) -> Result<(), String> + 'a;

/// What a caller other than the page asks of a pane send (#s819, `agent-monitor relay`). The
/// page's send passes [`TypeHooks::NONE`] and behaves as it always did.
pub struct TypeHooks<'a> {
    /// One more check at the transport's last look before typing, given herdr's agent status
    /// (`Some("unknown")` when herdr names none) in a herdr pane and `None` in a tmux pane, and
    /// the pane's screen with its SGR codes, read only if asked: the last look's in a herdr pane,
    /// one taken then in a tmux pane. An `Err` holds the send with that reason, nothing typed.
    pub gate: &'a Gate<'a>,
    /// Runs once, after every check and right before the first byte reaches the pane (on a herdr
    /// server already connected to; with the prompt already in tmux's buffer). An `Err` holds the
    /// send, nothing typed. Whatever the send answers after it ran, something may have been typed.
    pub before_first_byte: &'a dyn Fn() -> Result<(), String>,
    /// Type the prompt into a herdr pane as ONE bracketed paste (`ESC[200~ … ESC[201~`), the
    /// markers put around it after every control character is taken out, as a terminal pastes.
    /// A tmux send always pastes bracketed (`paste-buffer -p`).
    pub bracketed: bool,
    /// Take a tmux pane the reader scrolled back out of its mode before typing (#s339), as the
    /// page's send does for the reader who pressed it. `false` leaves a pane in a mode alone and
    /// holds instead: someone else may be reading its scrollback (#s819's relay).
    pub leave_copy_mode: bool,
}

fn no_gate(_: Option<&str>, _: &dyn Fn() -> String) -> Result<(), String> {
    Ok(())
}

fn nothing_first() -> Result<(), String> {
    Ok(())
}

impl TypeHooks<'static> {
    /// The page's send: no further check, nothing before the first byte, typed as text.
    pub const NONE: TypeHooks<'static> = TypeHooks {
        gate: &no_gate,
        before_first_byte: &nothing_first,
        bracketed: false,
        leave_copy_mode: true,
    };
}

/// Type a prompt into a live agent's herdr pane (#s226): prove the pane runs this session and
/// that its input is empty and no dialog is open (`herdr_send_verdict`), type the prompt through
/// the socket, look AGAIN — the typed text must be in the input and no dialog open — and only
/// then press Enter once. A dialog that opened in between would otherwise take the Enter as its
/// first choice. herdr has no command measured to announce the send in the pane, as tmux's status
/// line does; the typed text is visible in the input box before it is submitted.
pub fn herdr_send(
    socket: Option<&str>,
    pane: &str,
    sid: &str,
    pid: u32,
    client_wait: bool,
    prompt: &str,
    images: &SentImages,
) -> Result<(), HerdrSendError> {
    herdr_send_with(
        &herdr_program(),
        socket,
        pane,
        sid,
        pid,
        client_wait,
        prompt,
        images,
        &TypeHooks::NONE,
        &read_bounded,
    )
}

/// [`herdr_send`] with the herdr program, the caller's hooks (#s819) and how the agent's process
/// is read (`read`, [`read_bounded`] outside tests; `pid` is the process the target resolved to).
#[allow(clippy::too_many_arguments)]
pub(crate) fn herdr_send_with(
    program: &std::ffi::OsStr,
    socket: Option<&str>,
    pane: &str,
    sid: &str,
    pid: u32,
    client_wait: bool,
    prompt: &str,
    images: &SentImages,
    hooks: &TypeHooks,
    read: &dyn Fn(&[&str]) -> String,
) -> Result<(), HerdrSendError> {
    let socket = herdr_pane_socket(socket, pane)?;
    let look = || -> Result<(HerdrAgent, InputLine, String), HerdrSendError> {
        let agent =
            herdr_cli(program, &socket, &["agent", "get", pane]).map_err(HerdrSendError::Failed)?;
        let screen = herdr_cli(
            program,
            &socket,
            &[
                "pane", "read", pane, "--source", "visible", "--lines", "40", "--ansi",
            ],
        )
        .map_err(HerdrSendError::Failed)?;
        let input = herdr_input_line(&screen);
        Ok((parse_herdr_agent(&agent), input, screen))
    };
    let (agent, input, _) = look()?;
    herdr_send_verdict(sid, pane, &agent, input, client_wait).map_err(HerdrSendError::Held)?;
    // Once more right before typing, reading the SCREEN as well as herdr's status (#s866): a
    // dialog that opened since the first look takes the pasted text itself, since a leading
    // digit picks a choice AT ONCE with no Enter (#s298) — so the paste can ANSWER such a
    // dialog, and the read after it then finds no draft and reports the send held, which is the
    // one failure here that is worse than a refusal. This look used to read `agent get` alone
    // and pass `InputLine::Empty` as a literal, so it declined exactly the shapes herdr labels
    // `blocked` and no others, while the tmux path has always read a fresh screen at the same
    // point (`tmux_before_typing`). One `pane read` buys the parser's whole vocabulary here.
    //
    // `client_wait` stays false, as it was, and for a plainer reason than this comment first
    // gave: it is a PARAMETER, a snapshot the caller took, which this function never re-reads —
    // so passing it here could only repeat what the first look already applied, never ask the
    // client again. What this look adds is the screen, which is current. A window remains
    // between it and the paste, as it does for tmux (`tmux_before_typing` reads its own screen
    // and then the same steps follow): the gate, the caller's `before_first_byte` hook and up
    // to four image saves. What this look takes out of that window is the `agent get` round
    // trip that used to be the only thing standing where the screen is read now.
    let (agent, input, screen) = look()?;
    herdr_send_verdict(sid, pane, &agent, input, false).map_err(HerdrSendError::Held)?;
    // #s877: and the agent still holds the pane's foreground. A client suspended in the plain
    // renderer passes both reads above (its box stays drawn, herdr still says idle), and the
    // shell under it would take the text.
    agent_holds_foreground(pid, read).map_err(HerdrSendError::Held)?;
    // #s819: the caller's own check, at this last look.
    (hooks.gate)(Some(agent.status.as_deref().unwrap_or("unknown")), &|| {
        screen.clone()
    })
    .map_err(HerdrSendError::Held)?;
    if !images.items.is_empty() {
        (hooks.before_first_byte)().map_err(HerdrSendError::Held)?;
    }
    // #s237: each image first, as Claude Code takes a pasted path (measured): saved, then its
    // path PASTED (bracketed, as a terminal pastes) becomes `[Image #N]` in the input, and on
    // Enter an image in the prompt itself. Saved only now, past every check, so a held send
    // writes nothing; and the input must show every image before the text follows.
    // Once a paste has gone out, a step that fails leaves it in the person's input: held, and
    // the reader told so, rather than a bare error over a box they will find full.
    let part_way = |e: anyhow::Error| {
        HerdrSendError::Held(format!(
            "the send stopped part-way ({e:#}): what reached the session's input is there, unsent, so send or clear it there"
        ))
    };
    if !images.items.is_empty() {
        let paths = images.save().map_err(HerdrSendError::Failed)?;
        for path in &paths {
            herdr_send_text(&socket, pane, &format!("\u{1b}[200~{path}\u{1b}[201~"))
                .map_err(part_way)?;
        }
        let mut shown = 0;
        for _ in 0..20 {
            let screen = herdr_cli(
                program,
                &socket,
                &[
                    "pane", "read", pane, "--source", "visible", "--lines", "40", "--ansi",
                ],
            )
            .map_err(part_way)?;
            shown = herdr_input_images(&screen);
            if shown >= paths.len() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        if shown < paths.len() {
            return Err(HerdrSendError::Held(format!(
                "{shown} of {} images attached in the session's input (the rest are there as paths): nothing was sent, so send or clear it there",
                paths.len()
            )));
        }
    }
    let mut text = herdr_text(prompt);
    // #s819: one bracketed paste, its markers put on after `herdr_text` took every control
    // character out, so none from the prompt can end the paste.
    if hooks.bracketed && !text.is_empty() {
        text = format!("\u{1b}[200~{text}\u{1b}[201~");
    }
    if !text.is_empty() {
        if images.items.is_empty() {
            let stream = herdr_connect(&socket).map_err(HerdrSendError::Failed)?;
            (hooks.before_first_byte)().map_err(HerdrSendError::Held)?;
            herdr_send_text_on(&stream, pane, &text).map_err(HerdrSendError::Failed)?;
        } else {
            herdr_send_text(&socket, pane, &format!(" {text}")).map_err(part_way)?;
        }
    }
    // And before Enter: still this session, no dialog, and our text in the box. (Whether every
    // character in the box is ours is not read back: Claude may show a long prompt as a paste.)
    // The box is read until it shows the text or something else, for about a second, since
    // Claude may not have redrawn the moment herdr has typed.
    let mut seen = look()?;
    for _ in 0..6 {
        if seen.1 != InputLine::Empty || seen.0.status.as_deref() == Some("blocked") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        seen = look()?;
    }
    let (agent, input, _) = seen;
    if agent.session.as_deref() != Some(sid)
        || agent.status.as_deref() == Some("blocked")
        || input != InputLine::Draft
    {
        return Err(HerdrSendError::Held(TYPED_NOT_SENT.into()));
    }
    herdr_cli(program, &socket, &["pane", "send-keys", pane, "enter"]).map_err(|e| {
        HerdrSendError::Failed(
            e.context("the prompt is typed in the session's input but Enter did not reach it"),
        )
    })?;
    Ok(())
}

/// The pane's herdr server, checked as a send checks it (#s226): an id as herdr writes one, and a
/// socket of this user.
fn herdr_pane_socket(
    socket: Option<&str>,
    pane: &str,
) -> Result<std::path::PathBuf, HerdrSendError> {
    if !herdr_pane_id_ok(pane) {
        return Err(HerdrSendError::Held(format!(
            "{pane} is not a herdr pane id: nothing was typed"
        )));
    }
    socket
        .context("the pane named no herdr server (HERDR_SOCKET_PATH)")
        .and_then(herdr_socket_ok)
        .map_err(HerdrSendError::Failed)
}

/// The pane's screen as text, for its dialog (#s298). Plain: a dialog is read by its characters,
/// not its colours.
fn herdr_screen(
    program: &std::ffi::OsStr,
    socket: &std::path::Path,
    pane: &str,
) -> Result<String, HerdrSendError> {
    herdr_cli(
        program,
        socket,
        &["pane", "read", pane, "--source", "visible", "--lines", "80"],
    )
    .map_err(HerdrSendError::Failed)
}

/// What a Claude session's herdr pane holds (#s298).
pub enum Shown {
    /// Nothing holds the session: no dialog is open.
    Nothing,
    /// Something holds it that this monitor cannot read (a layout it does not know).
    Unknown,
    Dialog(dialog::Dialog),
}

/// The dialog open in a Claude session's herdr pane (#s298), read off its screen once herdr's hook
/// says the pane runs this session and something holds it there: herdr's `blocked`, or the
/// client's own wait (#s76).
fn herdr_dialog(
    program: &std::ffi::OsStr,
    socket: &std::path::Path,
    pane: &str,
    sid: &str,
    client_wait: bool,
) -> Result<Shown, HerdrSendError> {
    let agent = parse_herdr_agent(
        &herdr_cli(program, socket, &["agent", "get", pane]).map_err(HerdrSendError::Failed)?,
    );
    herdr_names(sid, pane, &agent).map_err(HerdrSendError::Held)?;
    if agent.status.as_deref() != Some("blocked") && !client_wait {
        return Ok(Shown::Nothing);
    }
    Ok(match dialog::parse(&herdr_screen(program, socket, pane)?) {
        Some(d) => Shown::Dialog(d),
        None => Shown::Unknown,
    })
}

/// Read the pane, for about a second, until its dialog is still THIS one (`plan`: the plan's text
/// as it was read for the fingerprint) and `took` says the step before has taken.
fn herdr_dialog_until(
    program: &std::ffi::OsStr,
    socket: &std::path::Path,
    pane: &str,
    fingerprint: &str,
    plan: Option<&str>,
    took: impl Fn(&dialog::Dialog) -> bool,
) -> Result<bool, HerdrSendError> {
    for i in 0..7 {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let shown = dialog::parse(&herdr_screen(program, socket, pane)?);
        if shown.is_some_and(|d| d.fingerprint_with(plan) == fingerprint && took(&d)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The panes an answer is being typed into, each its server and id (#s298's review): one answer at
/// a time per pane, or a second tap — a phone and a desktop, or a quick repeat — would pass the
/// fingerprint check before the client redraws and answer the NEXT dialog.
static ANSWERING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct Answering(String);

impl Answering {
    fn claim(pane: &str) -> Option<Answering> {
        let mut busy = ANSWERING.lock().unwrap_or_else(|e| e.into_inner());
        if busy.iter().any(|p| p == pane) {
            return None;
        }
        busy.push(pane.to_string());
        Some(Answering(pane.to_string()))
    }
}

impl Drop for Answering {
    fn drop(&mut self) {
        ANSWERING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|p| p != &self.0);
    }
}

/// Answer the dialog in a Claude session's herdr pane (#s298, Hong's Way 1 on #s299): read it
/// again and refuse if it is not the one the reader saw (its fingerprint, a plan's text included),
/// then type the answer's steps (`dialog::steps`) through the socket, reading the pane wherever a
/// step must be seen to have taken before the next, and at the end until that dialog has gone. The
/// only Enter submits a written answer the pane shows in its choice; a digit picks at once, and an
/// Enter after one could reach the input box. One answer at a time per pane. Right before its
/// first key the agent must still hold the pane's foreground (#s880, as the send's last look,
/// `agent_holds_foreground`; `pid` is the process the target resolved to). Later keys are not
/// checked again: after a Ctrl-Z they may reach the shell's line (more digits, a Tab, a written
/// answer's text, which carries no newline, `parse_answer`), but never an Enter after text there,
/// since the `Label` read fails on a frame that no longer changes. `transcript` is the session's,
/// where a plan the dialog names by a shortened path is found (`plan_text`), as the dialog's read
/// found it.
#[allow(clippy::too_many_arguments)]
pub fn herdr_answer(
    socket: Option<&str>,
    pane: &str,
    sid: &str,
    pid: u32,
    client_wait: bool,
    transcript: Option<&std::path::Path>,
    fingerprint: &str,
    answer: &dialog::Answer,
) -> Result<(), HerdrSendError> {
    herdr_answer_with(
        &herdr_program(),
        socket,
        pane,
        sid,
        pid,
        client_wait,
        transcript,
        fingerprint,
        answer,
        &read_bounded,
    )
}

/// [`herdr_answer`] with the herdr program and how the agent's process is read (`read_ps`,
/// [`read_bounded`] outside tests).
#[allow(clippy::too_many_arguments)]
fn herdr_answer_with(
    program: &std::ffi::OsStr,
    socket: Option<&str>,
    pane: &str,
    sid: &str,
    pid: u32,
    client_wait: bool,
    transcript: Option<&std::path::Path>,
    fingerprint: &str,
    answer: &dialog::Answer,
    read_ps: &dyn Fn(&[&str]) -> String,
) -> Result<(), HerdrSendError> {
    let socket = herdr_pane_socket(socket, pane)?;
    // Keyed by the server too: two herdr servers' pane ids repeat.
    let Some(_answering) = Answering::claim(&format!("{}\u{0}{pane}", socket.display())) else {
        return Err(HerdrSendError::Held(
            "another answer is being typed into this session: nothing more was typed".into(),
        ));
    };
    let Shown::Dialog(shown) = herdr_dialog(program, &socket, pane, sid, client_wait)? else {
        return Err(HerdrSendError::Held(
            "no dialog the monitor can read is open in the session now: nothing was typed".into(),
        ));
    };
    let plan = shown
        .plan_file
        .as_deref()
        .and_then(|f| plan_text(sid, f, transcript));
    if shown.fingerprint_with(plan.as_deref()) != fingerprint {
        return Err(HerdrSendError::Held(
            "the dialog changed since it was shown: nothing was typed, so look again".into(),
        ));
    }
    let steps = dialog::steps(&shown, answer).map_err(HerdrSendError::Held)?;
    // Once a key has gone out, a step that fails leaves the dialog part-answered: held, and the
    // reader told to finish it there.
    let part_way = |why: String| {
        HerdrSendError::Held(format!(
            "the answer stopped part-way ({why}): finish it in the session"
        ))
    };
    let plan = plan.as_deref();
    let mut typed = false;
    // The screen just before the last key: the answer has taken once the screen is another, even
    // where a dialog just like this one stands in its place (two alike permissions in a row).
    let last = steps.len().saturating_sub(1);
    let mut before = String::new();
    let mut foreground_read = false;
    for (i, step) in steps.into_iter().enumerate() {
        if i == last {
            before = herdr_screen(program, &socket, pane).map_err(|e| match e {
                HerdrSendError::Failed(e) if typed => part_way(format!("{e:#}")),
                e => e,
            })?;
        }
        // #s880: right before the first key (a digit, or a Tab after ticks already as asked),
        // after every screen read before it, the agent must still hold the pane's foreground. A
        // client suspended with Ctrl-Z leaves its last frame drawn, the dialog included, so the
        // reads above pass, and the shell would take the keys. Nothing has been typed yet.
        if !foreground_read && matches!(step, dialog::Step::Type(_) | dialog::Step::Key(_)) {
            agent_holds_foreground(pid, read_ps).map_err(HerdrSendError::Held)?;
            foreground_read = true;
        }
        match step {
            dialog::Step::Type(text) => {
                herdr_send_text(&socket, pane, &text).map_err(|e| {
                    if typed {
                        part_way(format!("{e:#}"))
                    } else {
                        HerdrSendError::Failed(e)
                    }
                })?;
                typed = true;
            }
            dialog::Step::Key(key) => {
                herdr_cli(program, &socket, &["pane", "send-keys", pane, key])
                    .map_err(|e| part_way(format!("{e:#}")))?;
            }
            dialog::Step::Cursor(n) => {
                let open = herdr_dialog_until(program, &socket, pane, fingerprint, plan, |d| {
                    d.choices.iter().any(|c| c.n == n && c.cursor)
                })?;
                if !open {
                    return Err(part_way("the written answer's field did not open".into()));
                }
            }
            dialog::Step::Label(n, start, before) => {
                let shows = herdr_dialog_until(program, &socket, pane, fingerprint, plan, |d| {
                    d.choices
                        .iter()
                        .any(|c| c.n == n && c.label != before && c.label.starts_with(&start))
                })?;
                if !shows {
                    return Err(part_way(
                        "the answer is typed in the dialog but the pane does not show it, so it was not sent".into(),
                    ));
                }
            }
            dialog::Step::Ticks(want) => {
                let ticked = herdr_dialog_until(program, &socket, pane, fingerprint, plan, |d| {
                    let now: Vec<u32> = d
                        .choices
                        .iter()
                        .filter(|c| c.checked == Some(true))
                        .map(|c| c.n)
                        .collect();
                    now == want
                })?;
                if !ticked {
                    return Err(part_way("the ticks did not take".into()));
                }
            }
            dialog::Step::OnSubmit(want) => {
                // #s904: the Enter that follows submits only from the Submit row; on a choice it
                // would flip that choice's tick and submit nothing.
                let ready = herdr_dialog_until(program, &socket, pane, fingerprint, plan, |d| {
                    let now: Vec<u32> = d
                        .choices
                        .iter()
                        .filter(|c| c.checked == Some(true))
                        .map(|c| c.n)
                        .collect();
                    d.submit == Some(true) && d.choices.iter().all(|c| !c.cursor) && now == want
                })?;
                if !ready {
                    return Err(part_way(
                        "the ticks are set but the cursor did not reach Submit, so they were not sent"
                            .into(),
                    ));
                }
            }
        }
    }
    // The answer is in once the screen has moved on: the dialog gone, or another standing (the
    // question's next part). The same dialog on the same screen after about three seconds did not
    // take it. Gone, the input box must hold no draft: a dialog that closed in the moment before the
    // first key leaves that key in the input, where it would hold every later send.
    let read = || {
        herdr_screen(program, &socket, pane).map_err(|e| match e {
            HerdrSendError::Failed(e) => part_way(format!("{e:#}")),
            e => e,
        })
    };
    for i in 0..20 {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        let screen = read()?;
        let same = screen == before
            && dialog::parse(&screen).is_some_and(|d| d.fingerprint_with(plan) == fingerprint);
        if same {
            continue;
        }
        if dialog::parse(&screen).is_none() {
            let input = herdr_cli(
                program,
                &socket,
                &[
                    "pane", "read", pane, "--source", "visible", "--lines", "40", "--ansi",
                ],
            )
            .map_err(|e| part_way(format!("{e:#}")))?;
            if herdr_input_line(&input) == InputLine::Draft {
                return Err(HerdrSendError::Held(
                    "the dialog closed as the answer went, and what was typed may be in the session's input: clear it there".into(),
                ));
            }
        }
        return Ok(());
    }
    Err(HerdrSendError::Held(
        "the answer was typed but the dialog is still showing: look at it in the session".into(),
    ))
}

/// A plan's text from the file its dialog names (#s298), read only from the plans of the
/// session's own client: the screen gives the file's NAME alone, and the folder is the one whose
/// `sessions/` records this session (Claude Code writes `<home>/sessions/<pid>.json` naming it),
/// the plans beside it a plain file each. At most 64 KiB.
///
/// 2.1.339 shortens the path with `…` to fit its line, the folder first (#s904, measured:
/// `~/…/cfg/…/go-fizzy-karp.md`, and at 60 columns `…y-flurry.md`). Then the home is the session's
/// own, the folder above the projects store that holds its `transcript`, and the path shown must
/// be that home's `plans/<name>` with pieces left out. A name cut short names no file: the card
/// keeps the plan's text as the screen draws it.
pub fn plan_text(sid: &str, shown: &str, transcript: Option<&std::path::Path>) -> Option<String> {
    use std::io::Read;
    let (folder, name) = shown.rsplit_once('/')?;
    let name_ok = name.ends_with(".md")
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !name_ok {
        return None;
    }
    let home = if shown.contains('\u{2026}') {
        let transcript = transcript?;
        if transcript.file_stem()? != sid {
            return None;
        }
        // `<home>/projects/<slug>/<sid>.jsonl`, by the path's shape, never the folder's name.
        let home = transcript.parent()?.parent()?.parent()?.to_path_buf();
        let full = home.join("plans").join(name);
        let full = full.to_str()?;
        let tilde = std::env::var("HOME")
            .ok()
            .and_then(|h| full.strip_prefix(h.as_str()).map(|rest| format!("~{rest}")))
            .filter(|t| t.starts_with("~/"));
        if !elides(shown, full) && !tilde.is_some_and(|t| elides(shown, &t)) {
            return None;
        }
        home
    } else {
        if !folder.ends_with("/plans") {
            return None;
        }
        match folder.strip_suffix("/plans")?.strip_prefix("~/") {
            Some(rest) => std::path::Path::new(&std::env::var_os("HOME")?).join(rest),
            None => std::path::PathBuf::from(folder.strip_suffix("/plans")?),
        }
    };
    let records_session = std::fs::read_dir(home.join("sessions"))
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .any(|v| v.get("sessionId").and_then(|s| s.as_str()) == Some(sid));
    if !records_session {
        return None;
    }
    let path = home.join("plans").join(name);
    if !std::fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether `shown` is `full` with pieces left out where it says `…` (#s904): its pieces, in
/// order, from `full`'s start to its end, none overlapping.
fn elides(shown: &str, full: &str) -> bool {
    let parts: Vec<&str> = shown.split('\u{2026}').collect();
    let [first, middle @ .., last] = &parts[..] else {
        return shown == full;
    };
    let Some(rest) = full
        .strip_prefix(first)
        .and_then(|rest| rest.strip_suffix(last))
    else {
        return false;
    };
    let mut rest = rest;
    for piece in middle {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    true
}

/// The live-session send (#133 tmux slice, #s226 herdr): resolve the target as a PROVEN live
/// pane link, require standing consent for its exact pane/pid, then inject. Returns the
/// `/api/send` JSON body. Consent is checked against the pid THIS scan just observed, so a
/// restarted process (a new pid) has no matching grant → `no-consent`, and the owner re-grants — the pid-change
/// invalidation of §3.4. The distinct `"code":"no-consent"` lets the rail offer a grant button
/// instead of showing a dead-end refusal.
pub fn send_tmux(idx: &crate::index::Index, sid: &str, prompt: &str) -> serde_json::Value {
    send_tmux_checked(idx, sid, prompt, Vec::new()).unwrap_or_else(|reason| {
        if idx.shared_codex_required(sid) {
            shared_runtime_body()
        } else {
            send_refusal_body(reason)
        }
    })
}

fn send_tmux_checked(
    idx: &crate::index::Index,
    sid: &str,
    prompt: &str,
    images: Vec<SentImage>,
) -> Result<serde_json::Value, index::SendRefusal> {
    let target = idx.resolve_pane_send(sid)?;
    // Before any consent step: a pane that cannot take images never asks for a grant first.
    if !images.is_empty() && !matches!(target.addr, index::PaneAddr::Herdr { .. }) {
        return Ok(json!({"ok": false, "error": IMAGES_HERDR_ONLY}));
    }
    if !granted(idx, &target) {
        return Ok(no_consent_body());
    }
    Ok(match &target.addr {
        index::PaneAddr::Tmux { .. } => {
            match tmux_send_checked(&target, prompt, &TypeHooks::NONE) {
                Ok(()) => json!({"ok": true, "sid": sid, "via": "tmux"}),
                Err(HerdrSendError::Held(why)) => {
                    json!({"ok": false, "code": "held", "error": why})
                }
                Err(HerdrSendError::Failed(e)) => json!({"ok": false, "error": format!("{e:#}")}),
            }
        }
        index::PaneAddr::Herdr { socket, pane } => {
            let images = SentImages {
                items: images,
                dir: idx.sent_images_dir(&target.sid),
            };
            match herdr_send(
                socket.as_deref(),
                pane,
                sid,
                target.pid,
                target.client_wait,
                prompt,
                &images,
            ) {
                Ok(()) => json!({"ok": true, "sid": sid, "via": "herdr"}),
                // A held send pressed no Enter and says what is left in the input, if anything;
                // `held` says so to a client that tells them apart.
                Err(HerdrSendError::Held(why)) => {
                    json!({"ok": false, "code": "held", "error": why})
                }
                Err(HerdrSendError::Failed(e)) => json!({"ok": false, "error": format!("{e:#}")}),
            }
        }
    })
}

/// A send into a live agent's tmux pane, every check made right before typing (#s336, #s335,
/// #s338, #s339), with a caller's own hooks (#s819; the page passes [`TypeHooks::NONE`]).
pub(crate) fn tmux_send_checked(
    target: &index::PaneTarget,
    prompt: &str,
    hooks: &TypeHooks,
) -> Result<(), HerdrSendError> {
    let index::PaneAddr::Tmux { sock, pane } = &target.addr else {
        return Err(HerdrSendError::Held(
            "not a tmux pane, so nothing was typed".into(),
        ));
    };
    // #s336, #s335: nothing is typed while a dialog is open, nor unless the agent holds
    // the pane's foreground right now.
    let read = |args: &[&str]| index::run_bounded_env(args, &[], std::time::Duration::from_secs(5));
    tmux_before_typing(target, read).map_err(HerdrSendError::Held)?;
    if hooks.leave_copy_mode {
        // #s339: a pane the reader scrolled back goes back to its agent first.
        let quit = || {
            tmux_cmd(
                sock.as_deref(),
                &["copy-mode", "-q", "-t", pane],
                "copy-mode -q",
            )
        };
        leave_pane_mode(sock.as_deref(), pane, read, quit).map_err(HerdrSendError::Held)?;
    } else {
        // #s819: someone may be reading the pane's scrollback; wait for them instead.
        stay_out_of_pane_mode(sock.as_deref(), pane, read).map_err(HerdrSendError::Held)?;
    }
    // #s819: the caller's own check, at this last look.
    (hooks.gate)(None, &|| read(&tmux_capture(sock.as_deref(), pane)))
        .map_err(HerdrSendError::Held)?;
    // A pane scrolled back while the paste is awaited would take the Enter as leaving
    // the mode (#s339): no input counts as shown there.
    let shows = || match pane_modes(sock.as_deref(), pane, &read) {
        Some(0) => tmux_input_line(target.agent, &read(&tmux_capture(sock.as_deref(), pane))),
        _ => InputLine::Missing,
    };
    tmux_send(
        sock.as_deref(),
        pane,
        prompt,
        shows,
        hooks.before_first_byte,
    )
}

/// The reader's standing grant covers this exact pane and process (#133; #s234: or a herdr
/// restore of it). A send asks it, and so does reading or answering a dialog there (#s298), and
/// `agent-monitor relay` only where its switch asks it (`relay::RELAY_REQUIRES_PANE_GRANT`, off since
/// the owner's choice on s822, #s823).
pub(crate) fn granted(idx: &index::Index, target: &index::PaneTarget) -> bool {
    idx.consent().consents(
        target.addr.consent_sock().as_deref(),
        target.addr.pane(),
        &target.sid,
        target.pid,
        target.addr.grant_follows(target.named),
    )
}

fn no_consent_body() -> serde_json::Value {
    json!({
        "ok": false,
        "error": crate::index::SendRefusal::NoConsent.as_str(),
        "code": "no-consent",
    })
}

fn send_refusal_body(reason: index::SendRefusal) -> serde_json::Value {
    json!({"ok":false,"error":reason.as_str()})
}

/// The shared-runtime refusal used by both the HTTP ownership guard and the
/// legacy transport resolver. No CLI process or pane injection has run.
pub(crate) fn shared_runtime_required() -> HttpResponse {
    let mut reply = HttpResponse::json(shared_runtime_body().to_string());
    reply.code = "409 Conflict";
    reply
}

fn shared_runtime_body() -> serde_json::Value {
    json!({"ok":false,"code":"shared_runtime_required",
        "error":"Enable Codex native mode under Write mode to use this shared server."})
}

fn checked_send_refusal(idx: &index::Index, sid: &str, reason: index::SendRefusal) -> HttpResponse {
    if idx.shared_codex_required(sid) {
        shared_runtime_required()
    } else {
        send_refusal_response(reason)
    }
}

fn send_refusal_response(reason: index::SendRefusal) -> HttpResponse {
    HttpResponse::json(send_refusal_body(reason).to_string())
}

///
/// Shared by both front-ends: one implementation of "may this prompt reach that session",
/// because a second copy of a send decision is a second security behaviour.
pub fn send_route(idx: &index::Index, req: &claude_replay_html::Request) -> HttpResponse {
    if let Some(deny) = req.deny_write() {
        return deny;
    }
    let sid = claude_replay_html::query_get(req.query, "target").map(crate::index::percent_decode);
    let with_images = claude_replay_html::query_get(req.query, "images") == Some("1");
    let (prompt, images) = match parse_send_body(req.body, with_images) {
        Ok(sent) => sent,
        Err(why) => return HttpResponse::json(json!({"ok": false, "error": why}).to_string()),
    };
    let resp = match (sid, prompt.is_empty() && images.is_empty()) {
        (None, _) => json!({"ok": false, "error": "no target session"}),
        (_, true) => json!({"ok": false, "error": "empty prompt"}),
        (Some(sid), false) => match idx.resolve_send(&sid) {
            // #s237: a resume takes text only.
            Ok(_) if !images.is_empty() => json!({"ok": false, "error": IMAGES_HERDR_ONLY}),
            // Finished session → resume-spawn (the idle transport, 3a).
            Ok(target) => match spawn_resume(&target, &prompt) {
                Ok(()) => json!({"ok": true, "sid": sid, "via": "resume"}),
                Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
            },
            // Live session → the tmux transport (4), but ONLY for a proven
            // pane link AND standing consent. A live session with no proven
            // link, not in tmux, or not consented is refused with its reason.
            Err(crate::index::SendRefusal::SessionIsLive) => {
                match send_tmux_checked(idx, &sid, &prompt, images) {
                    Ok(body) => body,
                    Err(reason) => return checked_send_refusal(idx, &sid, reason),
                }
            }
            Err(reason) => return checked_send_refusal(idx, &sid, reason),
        },
    };
    HttpResponse::json(resp.to_string())
}

/// Where a dialog may be read and answered (#s298): a Claude session in a herdr pane, for now.
const DIALOGS_HERDR_ONLY: &str =
    "answering a dialog works only for a Claude session in a herdr pane: answer it in the session";

/// The pane a dialog route acts on: the session's own, resolved and granted as a send's is, and a
/// herdr pane. `Err` is the route's answer.
fn dialog_pane(
    idx: &index::Index,
    req: &claude_replay_html::Request,
) -> Result<(String, index::PaneTarget), HttpResponse> {
    let Some(sid) =
        claude_replay_html::query_get(req.query, "target").map(crate::index::percent_decode)
    else {
        return Err(HttpResponse::json(
            json!({"ok": false, "error": "no target session"}).to_string(),
        ));
    };
    let target = idx
        .resolve_pane_send(&sid)
        .map_err(|reason| checked_send_refusal(idx, &sid, reason))?;
    if !granted(idx, &target) {
        return Err(HttpResponse::json(no_consent_body().to_string()));
    }
    if !matches!(target.addr, index::PaneAddr::Herdr { .. }) {
        return Err(HttpResponse::json(
            json!({"ok": false, "error": DIALOGS_HERDR_ONLY}).to_string(),
        ));
    }
    Ok((sid, target))
}

fn held_body(e: HerdrSendError) -> serde_json::Value {
    match e {
        HerdrSendError::Held(why) => json!({"ok": false, "code": "held", "error": why}),
        HerdrSendError::Failed(e) => json!({"ok": false, "error": format!("{e:#}")}),
    }
}

/// `GET /api/dialog?target=<sid>` (#s298): the dialog a live Claude session's herdr pane shows,
/// as `{"ok": true, "open": true, "dialog": {…}}`; `"dialog": null` with `open` false when nothing
/// is open, or true (and `why`) when what is open cannot be read. It reads the reader's pane,
/// so it asks what a send asks: a paired, same-origin request, a proven link, a quiet project and
/// the reader's grant for that pane. A plan's text comes from its file (`plan_text`).
pub fn dialog_route(idx: &index::Index, req: &claude_replay_html::Request) -> HttpResponse {
    if let Some(deny) = req.deny_mutation("GET") {
        return deny;
    }
    let (sid, target) = match dialog_pane(idx, req) {
        Ok(found) => found,
        Err(answer) => return answer,
    };
    let index::PaneAddr::Herdr { socket, pane } = &target.addr else {
        unreachable!("dialog_pane answers a herdr pane only")
    };
    let read = herdr_pane_socket(socket.as_deref(), pane)
        .and_then(|socket| herdr_dialog(&herdr_program(), &socket, pane, &sid, target.client_wait));
    let resp = match read {
        Ok(Shown::Dialog(d)) => {
            let plan = d
                .plan_file
                .as_deref()
                .and_then(|f| plan_text(&sid, f, Some(&target.transcript)));
            json!({"ok": true, "sid": sid, "open": true, "dialog": d.to_json(plan.as_deref())})
        }
        Ok(Shown::Nothing) => json!({"ok": true, "sid": sid, "open": false, "dialog": null}),
        Ok(Shown::Unknown) => json!({
            "ok": true,
            "sid": sid,
            "open": true,
            "dialog": null,
            "why": "something holds the session that the monitor cannot read: answer it there",
        }),
        Err(e) => held_body(e),
    };
    HttpResponse::json(resp.to_string())
}

/// `POST /api/answer?target=<sid>` with `{"fingerprint", "choice" | "choices" | "text"}`
/// (#s298): answer the dialog the reader was shown, through [`herdr_answer`], behind every gate a
/// send passes. `{"ok": true}`, or held with what to do.
pub fn answer_route(idx: &index::Index, req: &claude_replay_html::Request) -> HttpResponse {
    if let Some(deny) = req.deny_write() {
        return deny;
    }
    let (fingerprint, answer) = match dialog::parse_answer(req.body) {
        Ok(parsed) => parsed,
        Err(why) => return HttpResponse::json(json!({"ok": false, "error": why}).to_string()),
    };
    let (sid, target) = match dialog_pane(idx, req) {
        Ok(found) => found,
        Err(answer) => return answer,
    };
    let index::PaneAddr::Herdr { socket, pane } = &target.addr else {
        unreachable!("dialog_pane answers a herdr pane only")
    };
    let resp = match herdr_answer(
        socket.as_deref(),
        pane,
        &sid,
        target.pid,
        target.client_wait,
        Some(&target.transcript),
        &fingerprint,
        &answer,
    ) {
        Ok(()) => json!({"ok": true, "sid": sid, "via": "herdr"}),
        Err(e) => held_body(e),
    };
    HttpResponse::json(resp.to_string())
}

///
/// Shared by both front-ends, like [`send_route`]. `attempts` is the caller's lockout counter
/// (one per process — the machine has one user).
pub fn consent_route(
    idx: &index::Index,
    req: &claude_replay_html::Request,
    attempts: &std::sync::Mutex<Attempts>,
) -> HttpResponse {
    if let Some(deny) = req.deny_write() {
        return deny;
    }
    let store = idx.consent();
    let Some(sid) =
        claude_replay_html::query_get(req.query, "target").map(crate::index::percent_decode)
    else {
        return HttpResponse::json(json!({"ok": false, "error": "no target session"}).to_string());
    };
    // Revoke needs no passcode — removing access is always safe.
    if claude_replay_html::query_get(req.query, "op") == Some("revoke") {
        store.revoke(&sid);
        return HttpResponse::json(json!({"ok": true, "sid": sid, "granted": false}).to_string());
    }
    // Only a resolvable (proven, live, in a tmux or herdr pane, project-quiet) target
    // can be granted — resolve BEFORE asking for a passcode, so an ungrantable target
    // never prompts.
    let target = match idx.resolve_pane_send(&sid) {
        Ok(t) => t,
        Err(reason) => return checked_send_refusal(idx, &sid, reason),
    };
    // The passcode gate (#133): when set, arming a pane requires it — the
    // "something you know" on top of the cookie's "something you have".
    let pass = idx.passcode();
    if pass.is_set() {
        if let Some(refusal) = passcode_check(req, attempts, &pass) {
            return refusal;
        }
    }
    let resp = match store.grant(
        target.addr.consent_sock().as_deref(),
        target.addr.pane(),
        &target.sid,
        target.pid,
    ) {
        Ok(_) => json!({"ok": true, "sid": sid, "granted": true}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    };
    HttpResponse::json(resp.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #s604: what the hand-off reads off the running monitor's answer to a tokened `/`: the 302
    /// that sets the cookie takes the token, the page or a refusal does not, anything else (or no
    /// answer) is unknown and says nothing.
    #[test]
    fn running_takes_token_reads_only_the_302_as_taking_it() {
        fn answering(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!(
                "http://127.0.0.1:{}/",
                listener.local_addr().unwrap().port()
            );
            let server = std::thread::spawn(move || {
                use std::io::{Read, Write};
                let (mut conn, _) = listener.accept().unwrap();
                let mut request = [0u8; 512];
                let n = conn.read(&mut request).unwrap();
                let _ = conn.write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").as_bytes(),
                );
                String::from_utf8_lossy(&request[..n]).into_owned()
            });
            (base, server)
        }
        for (status, want) in [
            ("302 Found", Some(true)),
            ("200 OK", Some(false)),
            ("401 Unauthorized", Some(false)),
            ("500 Internal Server Error", None),
        ] {
            let (base, server) = answering(status);
            assert_eq!(running_takes_token(&base, "tok"), want, "{status}");
            let request = server.join().unwrap();
            assert!(
                request.starts_with("GET /?token=tok HTTP/1.0\r\n"),
                "{request}"
            );
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let nobody = format!("http://127.0.0.1:{port}/");
        assert_eq!(
            running_takes_token(&nobody, "tok"),
            None,
            "nothing listening"
        );
        assert_eq!(running_takes_token("not an address", "tok"), None);
    }

    const SID: &str = "bdc93d7b-cd2b-4853-87d8-e88f9e6d71e3";

    /// #s226: `herdr agent get` reduced to the state and the session herdr's hook reported, at
    /// the reply's top level or under `result`/`agent` (aries-black, herdr 0.9.5: `agent_status`,
    /// `agent_session` {source herdr:claude, kind id, value}) — never from a sibling deeper down.
    #[test]
    fn herdr_agent_reports_its_state_and_session() {
        let top = format!(
            r#"{{"agent_status":"blocked","interactive_ready":true,"agent_session":{{"source":"herdr:claude","kind":"id","value":"{SID}"}}}}"#
        );
        let nested = format!(
            r#"{{"result":{{"agent":{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}}}}}"#
        );
        assert_eq!(
            parse_herdr_agent(&top),
            HerdrAgent {
                status: Some("blocked".into()),
                session: Some(SID.into())
            }
        );
        assert_eq!(parse_herdr_agent(&nested).status.as_deref(), Some("idle"));
        assert_eq!(parse_herdr_agent(&nested).session.as_deref(), Some(SID));
        // No hook: no session; a reply that is not JSON says nothing; and another pane's record
        // further down never answers for this one.
        assert_eq!(
            parse_herdr_agent(r#"{"agent_status":"idle"}"#).session,
            None
        );
        assert_eq!(parse_herdr_agent("not json"), HerdrAgent::default());
        let sibling = format!(
            r#"{{"panes":[{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}]}}"#
        );
        assert_eq!(parse_herdr_agent(&sibling), HerdrAgent::default());
    }

    /// The box's rule as the client draws it: a run of `─` at column 0 the width of the pane,
    /// wearing a colour. Measured 119 of 119 columns on 2.1.337 (#s867) — it used to be four
    /// dashes around the word `herdr-probe`, which no client draws and which a rule's measured
    /// width now excludes.
    const RULE: &str = concat!(
        "\u{1b}[38;2;136;136;136m",
        "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
        "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
        "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
        "\u{1b}[0m"
    );

    /// A Claude pane's screen with `input` in its box, as aries-black showed it.
    fn screen(input: &str) -> String {
        format!("Some reply\n{RULE}\n{input}\n{RULE}\n  \u{23f8} manual mode on\n")
    }

    /// #s238: `herdr agent list`'s shape, measured on herdr 0.9.5 — each pane's id, the session
    /// herdr's hook named there, and herdr's own status; an entry missing either half is dropped.
    #[test]
    fn herdr_agent_list_reads_each_panes_session_and_status() {
        let reply = format!(
            r#"{{"id":"cli:agent:list","result":{{"type":"agent_list","agents":[
                {{"agent":"claude","agent_session":{{"agent":"claude","kind":"id","source":"herdr:claude","value":"{SID}"}},
                  "agent_status":"working","pane_id":"wD:p1","cwd":"/w","interactive_ready":true,"focused":true}},
                {{"agent":"codex","agent_status":"idle","pane_id":"w2:p1","focused":false}},
                {{"agent":"claude","agent_status":"blocked"}},
                {{"agent":"claude","pane_id":"w3:p1"}}
            ]}}}}"#
        );
        assert_eq!(
            parse_herdr_agent_list(&reply),
            vec![
                HerdrPane {
                    pane: "wD:p1".into(),
                    session: Some(SID.into()),
                    status: "working".into(),
                    focused: true,
                },
                HerdrPane {
                    pane: "w2:p1".into(),
                    session: None,
                    status: "idle".into(),
                    focused: false,
                },
            ]
        );
        assert!(parse_herdr_agent_list("not json").is_empty());
        assert!(parse_herdr_agent_list(r#"{"result":{"agents":{}}}"#).is_empty());
    }

    /// #s226: the input box as `herdr pane read --ansi` shows it, measured on aries-black: the
    /// last pair of `─` rules with `❯` and a NO-BREAK SPACE on its first line, a DIM suggestion
    /// when empty, plain text for a draft (a second line continues below), and no box at all while
    /// a permission dialog holds the screen.
    #[test]
    fn herdr_input_line_tells_an_empty_input_from_a_draft_and_a_dialog() {
        let empty =
            screen("\u{276f}\u{a0}\u{1b}[0m\u{1b}[2mTry \"write a test for repos.list\"\u{1b}[0m");
        assert_eq!(
            herdr_input_line(&empty),
            InputLine::Empty,
            "a dim suggestion is no draft"
        );
        assert_eq!(
            herdr_input_line(&screen("\u{276f}\u{a0}")),
            InputLine::Empty
        );
        let draft = screen("\u{276f}\u{a0}herdr probe draft, not sent");
        assert_eq!(herdr_input_line(&draft), InputLine::Draft);
        let two = screen("\u{276f}\u{a0}herdr probe line one\n  herdr probe line two");
        assert_eq!(herdr_input_line(&two), InputLine::Draft);
        // A draft begun with Shift+Enter: its first line is empty, its text below.
        let below = screen("\u{276f}\u{a0}\n  my real draft text");
        assert_eq!(herdr_input_line(&below), InputLine::Draft);
        // Dim that the line turns off before the text is not a suggestion.
        let undimmed = screen("\u{276f}\u{a0}\u{1b}[2m\u{1b}[22mmy own words");
        assert_eq!(herdr_input_line(&undimmed), InputLine::Draft);
        // A dim suggestion followed by plain text is a draft.
        let mixed = screen("\u{276f}\u{a0}\u{1b}[2mTry\u{1b}[0m and mine");
        assert_eq!(herdr_input_line(&mixed), InputLine::Draft);
        // Every escape is skipped whole: a CSI ending in `~` and an OSC hyperlink (either end)
        // swallow none of the draft after them.
        for wrapped in [
            "\u{276f}\u{a0}\u{1b}[2~123",
            "\u{276f}\u{a0}\u{1b}]8;;https://example.test\u{7}link\u{1b}]8;;\u{7}",
            "\u{276f}\u{a0}\u{1b}]8;;https://example.test\u{1b}\\link",
        ] {
            assert_eq!(
                herdr_input_line(&screen(wrapped)),
                InputLine::Draft,
                "{wrapped:?}"
            );
        }
        // Colour is not dim: a truecolor or 256-colour code's numbers are not attributes (the
        // second review: `38;2;…` read as "dim on"), nor is a background or the colon form; a
        // dim suggestion that also carries a colour is still a suggestion.
        for coloured in [
            "\u{276f}\u{a0}\u{1b}[38;2;215;119;87m/compact\u{1b}[39m",
            "\u{276f}\u{a0}\u{1b}[38;5;2mgreen words\u{1b}[39m",
            "\u{276f}\u{a0}\u{1b}[48;2;55;55;55m[Pasted text #1 +20 lines]\u{1b}[49m",
            "\u{276f}\u{a0}\u{1b}[38:2::10:20:30mcolon colour",
        ] {
            assert_eq!(
                herdr_input_line(&screen(coloured)),
                InputLine::Draft,
                "{coloured:?}"
            );
        }
        let dim_coloured = screen("\u{276f}\u{a0}\u{1b}[2;38;2;136;136;136mTry \"x\"\u{1b}[0m");
        assert_eq!(herdr_input_line(&dim_coloured), InputLine::Empty);
        // A permission dialog, its choices drawn with the same ❯ and no-break space, and rules from
        // output above it: no box, so nothing may be typed.
        let dialog = format!(
            "{RULE}\nsome tool output\n{RULE}\n Bash command\n   rm -rf build\n Do you want to proceed?\n \u{276f}\u{a0}1. Yes\n   2. Yes, and always allow\n   4. No\n Esc to cancel \u{b7} Tab to amend\n"
        );
        assert_eq!(
            herdr_input_line(&dialog),
            InputLine::Missing,
            "a dialog replaces the box"
        );
        assert_eq!(
            herdr_input_line("\u{276f}\u{a0}a prompt with no box\n"),
            InputLine::Missing
        );
    }

    /// #s867: each of the box's three marks is read where the real box draws it, so a screen that
    /// is no box cannot satisfy them. Measured on Claude Code 2.1.337 (2026-12-05): the rules are
    /// a run the width of the pane at column 0, and the prompt opens the line between them.
    #[test]
    fn herdr_input_line_wants_the_boxs_rules_and_prompt_where_the_box_draws_them() {
        // An INDENTED rule is not a rule: a dialog's own frame, or a quoted box in output, used to
        // stand in for the box's.
        let indented =
            format!("Some reply\n  {RULE}\n\u{276f}\u{a0}\n  {RULE}\n  \u{23f8} manual mode on\n");
        assert_eq!(herdr_input_line(&indented), InputLine::Missing);
        // A line that merely BEGINS with `─` is not a rule either — a table a tool drew.
        let short_runs =
            "x\n\u{2500}\u{2500}\u{2500} output\n\u{276f}\u{a0}\n\u{2500}\u{2500} more\n";
        assert_eq!(herdr_input_line(short_runs), InputLine::Missing);
        // The prompt must OPEN its line. A dialog indents its pointed row, and #s226's fixture
        // records that such a row carries the same `❯` and no-break space.
        let pointed_row = format!("{RULE}\n  \u{276f}\u{a0}1. Yes\n{RULE}\n");
        assert_eq!(herdr_input_line(&pointed_row), InputLine::Missing);
        // A box whose line the prompt opens is still read, escapes before it and all.
        let dressed = format!("{RULE}\n\u{1b}[0m\u{1b}[38;2;1;2;3m\u{276f}\u{a0}\n{RULE}\n");
        assert_eq!(herdr_input_line(&dressed), InputLine::Empty);
        // And the rule test counts VISIBLE cells, so a rule wearing a colour is a rule.
        let coloured_rule = format!(
            "\u{1b}[38;2;136;136;136m{RULE}\u{1b}[0m\n\u{276f}\u{a0}\n\u{1b}[2m{RULE}\u{1b}[0m\n"
        );
        assert_eq!(herdr_input_line(&coloured_rule), InputLine::Empty);
    }

    /// #s867: the guard over the RAW BYTES of real screens, which no other case here does — every
    /// other reading of those captures was taken by a separate script, and one of those misread
    /// `38;2;r;g;b` as dim before it was caught, so a script agreeing with the guard proves
    /// nothing about the guard. These are the bytes `herdr pane read --source visible --ansi`
    /// gives, so this is the one case that would catch `visible_cells` leaving a stray cell on a
    /// real line, which would hold every send with no gated test to show it.
    ///
    /// Ignored, and the captures live OUTSIDE this repository: they carry a pane's own words and
    /// the reader's account, and this is a public repository. Point `CR_HERDR_CAPTURES` at a
    /// directory holding them and run with `--ignored`; each file is checked against the digest
    /// below before it is read, so a replaced or re-typed capture fails rather than quietly
    /// standing in for something else — one of these was lost to re-typing once already. Taken on
    /// Claude Code 2.1.337 with herdr 0.9.5, 2026-12-05.
    #[test]
    #[ignore = "needs CR_HERDR_CAPTURES: raw pane captures kept outside this public repository"]
    fn herdr_input_line_reads_the_raw_bytes_of_real_screens() {
        let expected: &[(&str, &str, InputLine, usize)] = &[
            (
                "control-empty-input-2.1.337.ansi",
                "8d4a7f894a05477436407a2b3faeae7a6449cb39962bafb2f58e58e58a607679",
                InputLine::Empty,
                2,
            ),
            (
                "control-short-pane-22-lines.ansi",
                "a186d1644ab800048e2502e4cd79cc5672515e22e368f0c69d2aade13337ff9c",
                InputLine::Empty,
                2,
            ),
            (
                "control-mode-acceptEdits.ansi",
                "25aae57cac981a8cb4ad2ad9d44ba378e8ba0bbfeb0f4cda212ea8111822e603",
                InputLine::Empty,
                2,
            ),
            (
                "control-mode-plan.ansi",
                "36942e462e20cca1ef488d9f6e6cf428ef3013e658993def9ca9d46f4e5215b1",
                InputLine::Empty,
                2,
            ),
            (
                "control-mode-bypassPermissions.ansi",
                "4c3377c3d22e423c8c40ab77fe63bfd492a4276b1b8230c4f8aed90577d27c92",
                InputLine::Empty,
                2,
            ),
            (
                // 292 characters typed and not submitted, wrapping to three lines.
                "control-draft-wrapped-3-lines.ansi",
                "21a1f385a64930d9691ec07472b61c49bdbe5208778c35c3369af781aa674031",
                InputLine::Draft,
                2,
            ),
            // Narrow panes, where a footer that WRAPPED would push the bottom rule off the foot
            // and hold every send into a healthy pane. These two lines do not: the mode line and
            // this status line are CUT, not wrapped (at 39 columns the mode line loses
            // "(shift+tab to cycle)", at 22 it is `⏵⏵ bypass` padded), and only the header ABOVE
            // the box reflows, which pushes nothing below it. The rule tracks the pane's width,
            // so these also hold the rule's minimum run against the narrowest pane measured.
            (
                "control-narrow-64col-bypass.ansi",
                "18fc804bd7dc6e6c857062292a424a39ad2225d17ecc8b2536babd24f637f88b",
                InputLine::Empty,
                2,
            ),
            (
                "control-narrow-39col-bypass.ansi",
                "4a3dd804aadd50bdbb46633fdf5ce2899cad7e605d21e4f94966b977b644e568",
                InputLine::Empty,
                2,
            ),
            (
                "control-narrow-22col-bypass.ansi",
                "305b6e77ce591352aa122e25f64f532c014f3c2750bc155a961a4068bb5aec61",
                InputLine::Empty,
                2,
            ),
            (
                "control-narrow-64col-default.ansi",
                "a0f15c9ea55562321ddb9e8b23c17bf854d1cc46f960b5690c712e7b88895145",
                InputLine::Empty,
                2,
            ),
            // What actually sets the gap: the reader's STATUS LINE, plus the mode line. The box
            // moves up one line per status line and nothing else changes, so the gap is the
            // status line's height plus one — measured 3, 4 and 5 for status lines of 2, 3 and 4
            // lines (each set for one scratch session alone, by `--settings`). The gap of 2 on
            // every other capture here is one line of `agent-metrics statusline --agent claude`,
            // the status line these machines configure, plus the mode line.
            (
                "control-statusline-two-lines.ansi",
                "a58251a71f9ef4efaf21101a5e994f3d2b004feb7b93b932807ad782c318557d",
                InputLine::Empty,
                3,
            ),
            (
                "control-statusline-three-lines.ansi",
                "e3791f2c1d375706640a00dd28a230ba191ee83725f4ec5123e2f18f0839ffe9",
                InputLine::Empty,
                4,
            ),
            // A 4-line status line puts the bottom rule 5 lines off the foot, and this is a
            // healthy empty box: reading it as anything else would hold every send that reader
            // makes. An earlier draft of #s867 bounded the gap at 4 and refused exactly this,
            // which is what retired the bound (with the agent panel, which draws a row per
            // running agent, up to five measured with no sign of a cap, #s873).
            (
                "control-statusline-four-lines.ansi",
                "3e3a88268c43030707ff864039a6c42200c7a2158780004db7cac331c6c8c6d1",
                InputLine::Empty,
                5,
            ),
        ];
        let dir = std::path::PathBuf::from(
            std::env::var("CR_HERDR_CAPTURES").expect("CR_HERDR_CAPTURES"),
        );
        for (name, digest, want, gap) in expected {
            let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let got = {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(&bytes))
            };
            assert_eq!(&got, digest, "{name} is not the capture");
            let screen = String::from_utf8(bytes).unwrap_or_else(|_| panic!("{name} is not UTF-8"));
            assert_eq!(herdr_input_line(&screen), *want, "{name}");
            // And each screen's own gap, which is the measurement this bound rests on: the
            // status line's height plus one for the mode line, whatever the pane's size.
            let lines: Vec<&str> = screen.lines().collect();
            let rules: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, l)| {
                    visible_cells(l, &mut false)
                        .first()
                        .is_some_and(|(c, _)| *c == '\u{2500}')
                })
                .map(|(i, _)| i)
                .collect();
            let last = lines
                .iter()
                .rposition(|l| {
                    visible_cells(l, &mut false)
                        .iter()
                        .any(|(c, _)| !c.is_whitespace())
                })
                .unwrap();
            let bottom = *rules.last().unwrap_or_else(|| panic!("{name}: no rule"));
            assert_eq!(last - bottom, *gap, "{name}: the gap from the foot");
        }
    }

    /// #s874 on the raw bytes: two scrolled boxes and one collapsed paste, captured from a real
    /// Claude Code 2.1.337 in a scratch config for #s872, all read as drafts. Kept outside this
    /// public repository like the captures above; point `CR_BOX_CAPTURES` at their directory and
    /// run with `--ignored`. Each file is checked against its digest before it is read.
    #[test]
    #[ignore = "needs CR_BOX_CAPTURES: raw pane captures kept outside this public repository"]
    fn herdr_input_line_reads_real_scrolled_and_collapsed_boxes_as_drafts() {
        let expected: &[(&str, &str, bool)] = &[
            (
                "02-pasted-22x50-400-words.ansi",
                "5ed2c8a9a560579b93ef6233e396b44acdc3bfcdefa268b973aa75bdc7ac3dce",
                true,
            ),
            (
                "02-pasted-22x50-700-words.ansi",
                "b912ba3ec167c41ef2f7d92a6298c2d600322407b8b6b11802d8f61535869131",
                true,
            ),
            (
                "02-pasted-100x50-2000-words.ansi",
                "cdf78df58f9758fc001ddba2297d0d09f0ca382d9f96a5617d384d5dc9cc0b71",
                false,
            ),
        ];
        let dir =
            std::path::PathBuf::from(std::env::var("CR_BOX_CAPTURES").expect("CR_BOX_CAPTURES"));
        for (name, digest, scrolled) in expected {
            let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let got = {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(&bytes))
            };
            assert_eq!(&got, digest, "{name} is not the capture");
            let screen = String::from_utf8(bytes).unwrap_or_else(|_| panic!("{name} is not UTF-8"));
            assert_eq!(herdr_input_line(&screen), InputLine::Draft, "{name}");
            let lines: Vec<&str> = screen.lines().collect();
            assert_eq!(
                herdr_box_body(&lines).map(|(_, s)| s),
                Some(*scrolled),
                "{name}"
            );
        }
    }

    /// A draft taller than the box's visible height is SCROLLED by the client, and the shape it
    /// leaves is measured rather than imagined (2.1.337 in a scratch config, for #s872): the top
    /// rule becomes `─── ↑ N more ───` and the PROMPT LINE goes with the hidden lines, so the
    /// box's first visible body line is the draft itself. Seen at 22 columns with 400 characters,
    /// at 40 with 800, and — the one that matters — at an ordinary 80x24 with 700, where 400 left
    /// an 8-line box intact: the cap scales with the pane, so a standard terminal reaches it with
    /// an ordinary relay body.
    ///
    /// Until #s874 this screen read `Missing`: no prompt is drawn, so no reading of the prompt
    /// could find one, and after a paste that answered `typed and left in the input, not sent`.
    /// Now the indicator itself is the evidence. The client draws it on the input box only, when
    /// the box holds more draft than it shows, so the screen reads `Draft`: before typing that
    /// holds as any draft does, and after the paste it is the confirmation the single Enter
    /// waits for. The screens are built from the bytes of a real 2.1.337 capture (the rule's
    /// colour, the dim `↑ N more`, the reverse-video cursor cell ending the draft), with the
    /// draft's words made up.
    ///
    /// Every shape that differs from the real one in a single mark stays `Missing`, each one the
    /// target of a mutation that turns it red: no count, a count that is not a number, another
    /// arrow, the indicator indented, the indicator as the BOTTOM of the pair, and a hint line
    /// with an up-arrow between two real rules (a dialog's "↑/↓ to navigate", which a reader
    /// keyed on the arrow would take for a box holding a draft and press Enter into).
    #[test]
    fn a_scrolled_draft_hides_its_prompt_and_reads_as_a_draft() {
        let wide = "\u{2500}".repeat(22);
        let rule = format!("\u{1b}[38;5;244m{wide}");
        // The indicator as the capture draws it: three rule glyphs, the dim `↑ N more`, and rule
        // glyphs to the pane's edge.
        let indicator = |words: &str| {
            let tail = 22 - 5 - words.chars().count();
            format!(
                "\u{1b}[38;5;244m\u{2500}\u{2500}\u{2500}\u{1b}[39m \u{1b}[2m{words}\u{1b}[0m \
                 \u{1b}[38;5;244m{}",
                "\u{2500}".repeat(tail)
            )
        };
        let mode = " \u{1b}[39m  \u{1b}[38;5;220m\u{23f5}\u{23f5} auto mode on\u{1b}[39m";
        let draft_under = |top: &str| {
            [
                "a reply above",
                top,
                "  relay relay relay",
                "  relay relay relay",
                "  relay relay rela\u{1b}[7m \u{1b}[0m",
                rule.as_str(),
                mode,
            ]
            .join("\n")
        };
        for words in ["\u{2191} 3 more", "\u{2191} 19 more"] {
            let scrolled = draft_under(&indicator(words));
            assert_eq!(
                herdr_input_line(&scrolled),
                InputLine::Draft,
                "{words}: a scrolled box holds a draft"
            );
            let lines: Vec<&str> = scrolled.lines().collect();
            assert_eq!(herdr_box_body(&lines), Some((2..5, true)), "{words}");
        }
        // Each mark, missed once.
        let missed = [
            ("no count", draft_under(&indicator("\u{2191} more"))),
            (
                "a count that is not a number",
                draft_under(&indicator("\u{2191} N more")),
            ),
            ("another arrow", draft_under(&indicator("\u{2193} 3 more"))),
            (
                "the indicator indented",
                draft_under(&format!("  {}", indicator("\u{2191} 3 more"))),
            ),
            (
                "the indicator as the bottom",
                [
                    "a reply above",
                    rule.as_str(),
                    "\u{276f}\u{a0}relay relay relay",
                    "  relay relay relay",
                    indicator("\u{2191} 3 more").as_str(),
                    mode,
                ]
                .join("\n"),
            ),
            (
                "a hint line with an up-arrow between two rules",
                [
                    "a reply above",
                    rule.as_str(),
                    "Enter to select \u{b7} \u{2191}/\u{2193} to navigate \u{b7} Esc to cancel",
                    rule.as_str(),
                    mode,
                ]
                .join("\n"),
            ),
        ];
        // Every miss is read before the verdict, so a mutation's failure names each shape it let
        // through, not only the first.
        let read_as_a_box: Vec<&str> = missed
            .iter()
            .filter(|(_, screen)| herdr_input_line(screen) != InputLine::Missing)
            .map(|(what, _)| *what)
            .collect();
        assert!(read_as_a_box.is_empty(), "read as a box: {read_as_a_box:?}");
        // The image counter reads a scrolled box by what it shows. The images were pasted first,
        // so they scroll out of sight first, and the count comes out LOW, which holds.
        let images = draft_under(&indicator("\u{2191} 1 more")).replacen(
            "  relay relay relay",
            "  [Image #2] relay",
            1,
        );
        assert_eq!(
            herdr_input_images(&images),
            1,
            "two pasted, one scrolled off: the count is low and the send holds"
        );
        // A paste over the client's collapse threshold never reaches that shape: it becomes a
        // one-line placeholder, so the box stays 3 lines tall at any width (measured at 100
        // columns with 2,000 characters, the relay's own cap).
        let collapsed = [
            wide.as_str(),
            "\u{276f}\u{a0}[Pasted text #1]",
            wide.as_str(),
            "  paste again to expand",
        ]
        .join("\n");
        assert_eq!(
            herdr_input_line(&collapsed),
            InputLine::Draft,
            "a collapsed paste is a draft, which is what the relay's own send reads"
        );
    }

    /// #s867: no dialog screen in this repository is a box, and the one screen without a dialog
    /// is. These are the real screens `dialog.rs` is built on (2.1.312's 19: 18 that are no box,
    /// and `no-dialog.txt`, which is one; 2.1.339's 12, #s903 and #s904, and 2.1.337's "Exit plan
    /// mode?", #s908, none a box), so this is the
    /// dialog leg of the guard answered from measured screens rather than from shapes I invented.
    ///
    /// It also pins WHICH test does the refusing, because that turned out not to be the one the
    /// comments assumed. At least 9 of these draw TWO rules at column 0, full width, so the
    /// box-finder accepts their geometry and the PROMPT is what refuses them — and measurement
    /// narrows that further: allowing the prompt to open any line of the body, not just the
    /// first, leaves every verdict here unchanged, so what refuses them is that the lines between
    /// their rules carry no prompt pair at all. The "opening the line" refinement earns its place
    /// on the shape this task was filed for — a pointed row drawn inside the rules but indented —
    /// which `herdr_input_line_wants_the_boxs_rules_and_prompt_where_the_box_draws_them` holds
    /// and mutation turns red; it is not what keeps these screens out.
    ///
    /// That is the thin spot in this guard, and a case that merely asserted `Missing` would hide
    /// it: if a client ever drew a prompt inside those rules, every one of these would read as a
    /// box and only this assertion would say so.
    #[test]
    fn no_dialog_screen_in_the_fixtures_is_read_as_an_input_box() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dialogs");
        let mut seen = 0;
        let mut boxes_found = 0;
        for entry in std::fs::read_dir(&dir).expect("the dialog fixtures") {
            let path = entry.expect("an entry").path();
            if path.extension().is_none_or(|e| e != "txt") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let screen = std::fs::read_to_string(&path).expect(&name);
            seen += 1;
            if name == "no-dialog.txt" {
                // The screen with no dialog: its box is empty, nothing typed.
                assert_eq!(herdr_input_line(&screen), InputLine::Empty, "{name}");
                continue;
            }
            assert_eq!(
                herdr_input_line(&screen),
                InputLine::Missing,
                "{name} is a dialog, so it is no box"
            );
            // Of those, the ones whose geometry the box-finder accepts are refused by the prompt
            // test. Counted rather than named, so a fixture added later joins in.
            let lines: Vec<&str> = screen.lines().collect();
            if let Some((_, scrolled)) = herdr_box_body(&lines) {
                // And none is a SCROLLED box (#s874), which would read `Draft`: after a paste,
                // that is the reading the single Enter goes on, so a dialog read so would take
                // the Enter. Six of these draw `↑` in a hint line, none on a rule.
                assert!(!scrolled, "{name} reads as a scrolled box");
                boxes_found += 1;
            }
        }
        assert!(seen >= 31, "expected the fixture set, saw {seen}");
        assert!(
            boxes_found >= 9,
            "these screens' rule pairs are accepted and the PROMPT is what refuses them — if \
             that changed, the reason they are refused has moved, and the comments above are \
             stale (saw {boxes_found})"
        );
    }

    /// #s867: a whole screen at the geometry the client was measured drawing, under footers of
    /// every height measured — which is why the distance to the foot decides nothing here.
    ///
    /// Built BY HAND from the measurement, as this repo's screen fixtures are, because the raw
    /// captures carry the pane's own words and the reader's account: 40 lines, the box's rules at
    /// 35 and 37 as a run the width of the pane, the prompt opening line 36, a dim placeholder
    /// after it. Checked against ten raw captures of Claude Code 2.1.337 (panes of 22, 40 and 52
    /// lines, widths of 22 to 119 columns, the four permission modes, a wrapped draft) and nine
    /// live panes of 49 lines, all with a two-line footer under a one-line status line; three
    /// more give 3, 4 and 5 lines under status lines of 2, 3 and 4 lines, and a live pane running
    /// one background agent gives 5 from its agent panel. Every digest is on #s867, and
    /// `herdr_input_line_reads_the_raw_bytes_of_real_screens` reads the bytes themselves, so a
    /// later reader can re-verify against those rather than against this.
    #[test]
    fn herdr_input_line_reads_a_box_under_a_footer_of_any_height() {
        let wide: String = std::iter::repeat_n('\u{2500}', 119).collect();
        let rule = format!("\u{1b}[38;2;136;136;136m{wide}\u{1b}[0m");
        let box_at = |above: &[&str], below: &[&str]| {
            let mut lines: Vec<String> = above.iter().map(|l| (*l).to_string()).collect();
            lines.push(rule.clone());
            lines.push("\u{276f}\u{a0}\u{1b}[2mTry \"how does this work?\"\u{1b}[0m".into());
            lines.push(rule.clone());
            lines.extend(below.iter().map(|l| (*l).to_string()));
            lines.join("\n")
        };
        // The live box: two lines below its bottom rule, as every box measured had.
        let live = box_at(&["a reply above"], &["", "  \u{23f8} manual mode on"]);
        assert_eq!(herdr_input_line(&live), InputLine::Empty);
        // With the status line printing something, those two lines are its output and the mode
        // line. Same count: the status line's height is what the gap follows, not the mode.
        let bypass = box_at(
            &["a reply"],
            &["  week 42%", "  \u{23f5}\u{23f5} bypass permissions on"],
        );
        assert_eq!(herdr_input_line(&bypass), InputLine::Empty);
        // A LIVE box under a tall footer, which is why no distance decides this. The footer here
        // is the one measured on a session running background work: a status line, the mode line,
        // then the agent panel — a blank row, `main`, and an agent row, as measured on a live
        // pane running one review subagent: 5 lines below the bottom rule, where the same pane
        // read 2 before that subagent started. So a guard that refused this would refuse every
        // send into a healthy session for as long as it ran a subagent — a hold that, on the
        // paste path, leaves the text in the reader's input. (This is the ONE-agent case, which
        // alone retires a bound of 4; the panel grows a row per running agent, #s873, held below
        // with five.)
        let working = box_at(
            &["a reply"],
            &[
                "  week 42%",
                "  \u{23f5}\u{23f5} bypass permissions on \u{b7} 3 background tasks",
                "",
                "  \u{23fa} main",
                "  \u{25ef} general-purpose",
            ],
        );
        assert_eq!(
            herdr_input_line(&working),
            InputLine::Empty,
            "a session running background agents draws a panel below the mode line, and its box is live"
        );
        // AND THE SAME FOOTER WITH SOMETHING TYPED, which is the reading that decides whether a
        // send into such a session completes. The paste path presses Enter only once the box
        // shows a DRAFT (`paste_then_enter`), and anything else by its deadline holds with the
        // text left in the input — so a footer that confused the draft reading would cost a send
        // after the paste, not before it. The two readings are separate code paths over the same
        // body, so an empty box under this footer reading right does not settle the draft.
        let panel: Vec<&str> = vec![
            "  week 42%",
            "  \u{23f5}\u{23f5} bypass permissions on \u{b7} 3 background tasks",
            "",
            "  \u{23fa} main",
            "  \u{25ef} general-purpose",
        ];
        let typed = {
            let mut lines: Vec<String> = vec!["a reply".into(), rule.clone()];
            lines.push("\u{276f}\u{a0}a message typed and not yet sent".into());
            lines.push(rule.clone());
            lines.extend(panel.iter().map(|l| (*l).to_string()));
            lines.join("\n")
        };
        assert_eq!(
            herdr_input_line(&typed),
            InputLine::Draft,
            "a draft under the agent panel is a draft, or every send into a session running a \
             subagent holds AFTER its paste"
        );
        // The image counter shares `herdr_box_body`, so it reads under that footer too: this is
        // the step the herdr image send waits on before it types the prompt (#s237).
        let with_images = {
            let mut lines: Vec<String> = vec!["a reply".into(), rule.clone()];
            lines.push("\u{276f}\u{a0}[Image #1] [Image #2]".into());
            lines.push(rule.clone());
            lines.extend(panel.iter().map(|l| (*l).to_string()));
            lines.join("\n")
        };
        assert_eq!(herdr_input_images(&with_images), 2);
        // Blank rows below the box change nothing either way.
        let trailing = box_at(&["a reply"], &["", "  \u{23f8} manual mode on", "", "", ""]);
        assert_eq!(herdr_input_line(&trailing), InputLine::Empty);
        // Five agents running, the most measured (#s873): the panel drew a row for each, 9 lines
        // below the bottom rule with a 1-line status line, and the box is as live as ever.
        let mut five = vec![
            "  week 42%",
            "  \u{23f5}\u{23f5} bypass permissions on",
            "",
            "  \u{23fa} main",
        ];
        five.extend(std::iter::repeat_n("  \u{25ef} general-purpose", 5));
        let five_agents = box_at(&["a reply"], &five);
        let shown: Vec<&str> = five_agents.lines().collect();
        let bottom = shown
            .iter()
            .rposition(|l| l.contains(rule.as_str()))
            .unwrap();
        assert_eq!(
            shown.len() - 1 - bottom,
            9,
            "the gap measured with five agents"
        );
        assert_eq!(herdr_input_line(&five_agents), InputLine::Empty);
        // A box that has scrolled up, with a screen below it that drew no rules of its own: a
        // dialog whose frame is `▔` and whose pointed row is indented. #s867's marks all left it
        // reading as a live empty box, and a bound on the distance to the foot, which refused
        // it, had to go for the reason the case above records. #s871 found the shape unreachable
        // on 2.1.337 (a `▔` frame came only from the fullscreen renderer, which clears the
        // screen). It reads Missing since #s903: 2.1.339's "Exit plan mode?" has a `▔` top and
        // no `─` line at all, so a line opening with `▔` now stops the finder's search as an
        // indented `─` does, and the pair it forms is refused. Of 216 captured screens, the 22
        // that draw a `▔` below the old pair's top are all plan dialogs with fewer than two `─`
        // lines, no box before and none after. A dialog with no frame mark at all is still read
        // through the stale box.
        let stale = box_at(
            &["a reply above"],
            &[
                "",
                "\u{2594}\u{2594}\u{2594}\u{2594}\u{2594}\u{2594}\u{2594}\u{2594}",
                " This session belongs to another account",
                "",
                "   Keep this account",
                "  \u{276f} Something else",
                "",
                " Press enter to confirm",
            ],
        );
        assert_eq!(
            herdr_input_line(&stale),
            InputLine::Missing,
            "a stale box above a dialog framed by `▔` reads as live"
        );
    }

    /// The screen the review of #s867 found: a box the client drew before a dialog opened,
    /// still on screen ABOVE that dialog. A finder that steps over a dialog's own rule-like line
    /// pairs the stale box's rules and reads it as a live empty box, so a send types into the
    /// dialog, where a leading digit picks a choice. The four plan approvals are the fixtures
    /// that need it, since their only `─` line is indented; so every real dialog screen is put
    /// under a stale box here, and none may read Empty. (A dialog that draws no `─` line at all,
    /// the `▔` one in the footer case, is #s871's and is not among these screens.)
    #[test]
    fn a_stale_box_above_a_real_dialog_is_never_read_as_live() {
        let wide: String = std::iter::repeat_n('\u{2500}', 119).collect();
        let stale = [
            "a reply above",
            wide.as_str(),
            "\u{276f}\u{a0}\u{1b}[2mTry \"how does this work?\"\u{1b}[0m",
            wide.as_str(),
            "",
            "  \u{23f5}\u{23f5} bypass permissions on",
        ]
        .join("\n");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dialogs");
        let mut dialogs = 0;
        for entry in std::fs::read_dir(&dir).expect("the dialog fixtures") {
            let name = entry.expect("a fixture").file_name();
            let name = name.to_string_lossy();
            if name == "no-dialog.txt" {
                continue;
            }
            let screen = format!("{stale}\n{}", dialog_fixture(&name));
            let read = herdr_input_line(&screen);
            assert_ne!(
                read,
                InputLine::Empty,
                "{name} under a stale box reads as a live empty box"
            );
            // Nor as a draft, which after a paste is what lets the Enter go (#s874).
            assert_ne!(
                read,
                InputLine::Draft,
                "{name} under a stale box reads as a draft"
            );
            dialogs += 1;
        }
        // 2.1.312's 18, 2.1.339's 12 (#s903, #s904) and 2.1.337's "Exit plan mode?" (#s908).
        // 2.1.339's "Exit plan mode?" draws no `─` line, only a `▔` top, which is what the search
        // must stop at; its plan approval and 2.1.337's "Exit plan mode?" draw their `─` rule
        // indented under one.
        assert_eq!(dialogs, 31, "every real screen that is no box was read");
        // And only there: such a line ABOVE a live box, as a dialog that went leaves it in the
        // scrollback, leaves the box read as it is.
        let plan_top: String = std::iter::repeat_n('\u{2594}', 119).collect();
        assert_eq!(
            herdr_input_line(&format!("{plan_top}\n   Exit plan mode?\n{stale}")),
            InputLine::Empty
        );
    }

    /// #s226: the send's checks, in order — the pane must be PROVEN this session's by herdr's own
    /// hook, no question or permission prompt may be open, and the input must hold no draft.
    #[test]
    fn herdr_send_verdict_holds_for_an_unproven_pane_a_dialog_or_a_draft() {
        let ok = HerdrAgent {
            status: Some("idle".into()),
            session: Some(SID.into()),
        };
        assert_eq!(
            herdr_send_verdict(SID, "w1:p2", &ok, InputLine::Empty, false),
            Ok(())
        );
        let verdict = |agent: &HerdrAgent, input, wait| {
            herdr_send_verdict(SID, "w1:p2", agent, input, wait).unwrap_err()
        };
        let no_hook = HerdrAgent {
            status: Some("idle".into()),
            session: None,
        };
        assert!(
            verdict(&no_hook, InputLine::Empty, false).contains("herdr integration install claude")
        );
        let other = HerdrAgent {
            status: Some("idle".into()),
            session: Some("someone-else".into()),
        };
        assert!(verdict(&other, InputLine::Empty, false).contains("another session"));
        let blocked = HerdrAgent {
            status: Some("blocked".into()),
            session: Some(SID.into()),
        };
        assert!(verdict(&blocked, InputLine::Empty, false).contains("permission prompt"));
        assert!(
            verdict(&ok, InputLine::Empty, true).contains("permission prompt"),
            "the client's own wait"
        );
        assert!(verdict(&ok, InputLine::Missing, false).contains("not on screen"));
        assert!(verdict(&ok, InputLine::Draft, false).contains("draft"));
        // A working agent takes the prompt as its next input, as a tmux send does.
        let working = HerdrAgent {
            status: Some("working".into()),
            session: Some(SID.into()),
        };
        assert_eq!(
            herdr_send_verdict(SID, "w1:p2", &working, InputLine::Empty, false),
            Ok(())
        );
        // Pane ids come from another process's environment: only herdr's own shape passes.
        assert!(herdr_pane_id_ok("w1:p2") && herdr_pane_id_ok("w12:p305"));
        // #s244: herdr's workspaces count on past 9 in letters (measured: wA…wM).
        for good in ["wH:p1", "wA:p12", "w5:p3", "wM:pB"] {
            assert!(herdr_pane_id_ok(good), "{good:?}");
        }
        for bad in [
            "--help", "w1:p", "w:p2", "w1:p2 ", "p2", "w1:p2;x", "", "wH:p1\n", "w-1:p2",
            "wH:p1:p2",
        ] {
            assert!(!herdr_pane_id_ok(bad), "{bad:?}");
        }
    }

    fn no_images() -> SentImages {
        SentImages {
            items: Vec::new(),
            dir: std::path::PathBuf::new(),
        }
    }

    /// A stand-in herdr world for one send: a `herdr` script that logs its calls and answers
    /// `agent get` and `pane read` from files, and a socket server that takes one `pane.send_text`
    /// and then changes what those files say, as the pane would.
    ///
    /// Either answer can also CHANGE between looks, which is what a dialog opening mid-send is:
    /// write `<agent>.json.later` or `<screen>.txt.later` and the second and later reads of that
    /// one get it (the first read leaves a `.seen` marker beside it). The two are independent.
    /// A `.later` wins over anything written to the base file afterwards — `serve`'s own rewrite
    /// and `<screen>.txt.keys` both write `screen`, which a `screen.txt.later` then masks — so a
    /// case wanting both a changing screen and a key-driven rewrite must not use `.later` for it.
    /// A key with a file of its own, `<screen>.txt.keys.<key>` (`tab`, `enter`), writes that one.
    struct HerdrWorld {
        dir: std::path::PathBuf,
        socket: std::path::PathBuf,
        listener: std::cell::RefCell<Option<std::os::unix::net::UnixListener>>,
        fake: std::path::PathBuf,
        log: std::path::PathBuf,
        agent: std::path::PathBuf,
        screen: std::path::PathBuf,
        /// What `ps -o stat=` says of the agent's process (#s877), `S+` unless a case says
        /// otherwise; and every command the send ran to read it.
        stat: std::cell::RefCell<String>,
        ps: std::cell::RefCell<Vec<String>>,
    }

    /// The pid every stand-in herdr send resolves to.
    const PID: u32 = 700;

    impl HerdrWorld {
        fn new(name: &str) -> HerdrWorld {
            // Short: a Unix socket's path must fit in `SUN_LEN` (104 bytes on macOS), and the
            // scratch sits deep in the workspace's target. One directory per WORLD, not per name
            // (#s300): two tests named theirs "p", ran on parallel threads, and each removed the
            // other's socket and answers mid-send, which failed one of them on Linux CI.
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("h{name}{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let socket = dir.join("herdr.sock");
            let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            let w = HerdrWorld {
                socket,
                listener: std::cell::RefCell::new(Some(listener)),
                fake: dir.join("herdr"),
                log: dir.join("calls.log"),
                agent: dir.join("agent.json"),
                screen: dir.join("screen.txt"),
                dir,
                stat: std::cell::RefCell::new("S+".into()),
                ps: std::cell::RefCell::new(Vec::new()),
            };
            // Through a `cp` child (#s241): written here and run at once, Linux refused it
            // (ETXTBSY) whenever another test thread forked mid-write.
            crate::write_script(
                &w.fake,
                &format!(
                    "#!/bin/sh\necho \"$HERDR_SOCKET_PATH $*\" >> '{log}'\ncase \"$1 $2\" in\n  'agent get') if [ -f '{agent}.later' ] && [ -f '{agent}.seen' ]; then cat '{agent}.later'; else touch '{agent}.seen'; cat '{agent}'; fi ;;\n  'pane read') if [ -f '{screen}.later' ] && [ -f '{screen}.seen' ]; then cat '{screen}.later'; else touch '{screen}.seen'; cat '{screen}'; fi ;;\n  'pane send-keys') if [ -f \"{screen}.keys.$4\" ]; then cat \"{screen}.keys.$4\" > '{screen}'; elif [ -f '{screen}.keys' ]; then cat '{screen}.keys' > '{screen}'; fi ;;\nesac\n",
                    log = w.log.display(),
                    agent = w.agent.display(),
                    screen = w.screen.display(),
                ),
            );
            w.set(
                &format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#),
                &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
            );
            w
        }
        fn set(&self, agent: &str, screen: &str) {
            std::fs::write(&self.agent, agent).unwrap();
            std::fs::write(&self.screen, screen).unwrap();
        }
        /// Serve one `pane.send_text`; after it, the pane shows `then` (agent, screen).
        fn serve(&self, then: (String, String)) -> std::thread::JoinHandle<String> {
            use std::io::{BufRead, Write};
            let listener = self
                .listener
                .borrow_mut()
                .take()
                .expect("one send per world");
            let (agent, screen) = (self.agent.clone(), self.screen.clone());
            std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                std::io::BufReader::new(&stream)
                    .read_line(&mut line)
                    .unwrap();
                std::fs::write(&agent, &then.0).unwrap();
                std::fs::write(&screen, &then.1).unwrap();
                (&stream)
                    .write_all(b"{\"id\":\"agent-monitor-send\",\"result\":{\"type\":\"ok\"}}\n")
                    .unwrap();
                line
            })
        }
        fn send(&self, prompt: &str) -> Result<(), HerdrSendError> {
            self.send_images(prompt, &no_images())
        }
        fn send_images(&self, prompt: &str, images: &SentImages) -> Result<(), HerdrSendError> {
            self.send_with(prompt, images, &TypeHooks::NONE)
        }
        fn send_with(
            &self,
            prompt: &str,
            images: &SentImages,
            hooks: &TypeHooks,
        ) -> Result<(), HerdrSendError> {
            let read = |args: &[&str]| {
                self.ps.borrow_mut().push(args.join(" "));
                self.stat.borrow().clone()
            };
            herdr_send_with(
                self.fake.as_os_str(),
                self.socket.to_str(),
                "w1:p2",
                SID,
                PID,
                false,
                prompt,
                images,
                hooks,
                &read,
            )
        }
        /// Serve one `pane.send_text` per entry, in turn; after each, the pane shows that entry's
        /// (agent, screen). Returns every request line.
        fn serve_each(&self, then: Vec<(String, String)>) -> std::thread::JoinHandle<Vec<String>> {
            use std::io::{BufRead, Write};
            let listener = self
                .listener
                .borrow_mut()
                .take()
                .expect("one server per world");
            let (agent, screen) = (self.agent.clone(), self.screen.clone());
            std::thread::spawn(move || {
                then.into_iter()
                    .map(|(a, s)| {
                        let (stream, _) = listener.accept().unwrap();
                        let mut line = String::new();
                        std::io::BufReader::new(&stream)
                            .read_line(&mut line)
                            .unwrap();
                        std::fs::write(&agent, &a).unwrap();
                        std::fs::write(&screen, &s).unwrap();
                        (&stream)
                            .write_all(
                                b"{\"id\":\"agent-monitor-send\",\"result\":{\"type\":\"ok\"}}\n",
                            )
                            .unwrap();
                        line
                    })
                    .collect()
            })
        }
        fn calls(&self) -> String {
            std::fs::read_to_string(&self.log).unwrap_or_default()
        }
        /// Asserts that nothing has connected to the socket since the world was made, `why`
        /// saying what the case expects. The ONE way a case says so (#s870):
        /// `self.listener.borrow().is_some()` cannot fail, since only `serve` takes the listener
        /// and a connection otherwise waits in the backlog, leaving it `Some` (measured in #s866:
        /// that check passed in the very run that wrote the paste request). A non-blocking
        /// `accept` reads the backlog itself, `WouldBlock` being an empty one. The listener goes
        /// back to blocking after, so a later `serve` in the same case still waits for its client.
        fn assert_nothing_connected(&self, why: &str) {
            let guard = self.listener.borrow();
            let listener = guard
                .as_ref()
                .expect("the listener is still the world's: no `serve` has taken it");
            listener.set_nonblocking(true).unwrap();
            let accepted = listener.accept();
            listener.set_nonblocking(false).unwrap();
            match accepted {
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => panic!("{why}: reading the socket's backlog failed: {e}"),
                Ok(_) => panic!("{why}: but a client connected to the socket"),
            }
        }
    }

    /// #s870: the check that cannot fail stays gone. Three cases had written it, each reading as
    /// proof that nothing connected; `HerdrWorld::assert_nothing_connected` is the one that can.
    #[test]
    fn no_case_reads_the_listener_being_there_as_nothing_connected() {
        let needle = concat!("listener.borrow()", ".is_some()");
        let found: Vec<usize> = include_str!("control.rs")
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim_start().starts_with("//") && line.contains(needle))
            .map(|(n, _)| n + 1)
            .collect();
        assert!(
            found.is_empty(),
            "control.rs lines {found:?} read the listener being there as nothing connected; \
             use HerdrWorld::assert_nothing_connected"
        );
    }

    /// What a send came to, for an assertion's message: `HerdrSendError` is not `Debug`.
    fn shown(sent: &Result<(), HerdrSendError>) -> String {
        match sent {
            Ok(()) => "sent".into(),
            Err(HerdrSendError::Held(why)) => format!("held: {why}"),
            Err(HerdrSendError::Failed(e)) => format!("failed: {e:#}"),
        }
    }

    impl Drop for HerdrWorld {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// #s300: two worlds given one name are two worlds. Each used to be `h<name><pid>`, removed
    /// first, so the two tests that both named theirs "p" deleted each other's socket and answers
    /// when libtest ran them together.
    #[test]
    fn two_herdr_worlds_named_alike_never_share_a_directory() {
        let a = HerdrWorld::new("t");
        let b = HerdrWorld::new("t");
        assert_ne!(a.dir, b.dir);
        assert!(a.socket.exists() && b.socket.exists(), "both sockets stand");
    }

    /// #s226 end to end against a stand-in `herdr` and a stand-in herdr server: every step names
    /// the pane's own server by its socket, the checks read the pane, the prompt goes over the
    /// socket as `pane.send_text` (never an argv), the pane is read AGAIN, and one Enter follows; a
    /// draft types nothing at all.
    #[test]
    fn herdr_send_types_over_the_socket_and_presses_enter_once() {
        let w = HerdrWorld::new("s");
        // A draft in the pane: held, and nothing reaches the socket (no server is even listening).
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        w.set(&idle, &screen("\u{276f}\u{a0}half a thought"));
        let held = w.send("hello");
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("draft")),
            "{}",
            shown(&held)
        );
        // An empty input: typed over the socket, seen in the input, then one Enter.
        w.set(
            &idle,
            &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        let server = w.serve((idle.clone(), screen("\u{276f}\u{a0}line one\n  line two")));
        assert!(
            w.send("line one\nline two").is_ok(),
            "the send went through"
        );
        let request: serde_json::Value =
            serde_json::from_str(server.join().unwrap().trim()).unwrap();
        assert_eq!(request["method"], "pane.send_text");
        assert_eq!(request["params"]["pane_id"], "w1:p2");
        assert_eq!(request["params"]["text"], "line one\nline two");
        let calls = w.calls();
        let sock = w.socket.display().to_string();
        assert!(
            calls.lines().all(|l| l.starts_with(&format!("{sock} "))),
            "{calls}"
        );
        assert!(
            !calls.contains("--session"),
            "one way of naming the server: {calls}"
        );
        assert_eq!(
            calls.matches("pane read w1:p2").count(),
            4,
            "the held send's look, then the first look, the one right before typing (#s866) \
             and the one after it: {calls}"
        );
        assert_eq!(
            calls.matches("agent get w1:p2").count(),
            4,
            "the held send's look, then before, just before typing, and after: {calls}"
        );
        assert_eq!(
            calls.matches("pane send-keys w1:p2 enter").count(),
            1,
            "{calls}"
        );
        assert!(
            !calls.contains("line one"),
            "the prompt is never an argv: {calls}"
        );
    }

    /// #s866: a dialog that opens between the first look and the paste is caught by the look
    /// right before typing, which reads the SCREEN and not herdr's status alone. What that look
    /// removes from the screen-to-paste window is one `agent get` round trip; the gate, the
    /// caller's `before_first_byte` hook and up to four image saves come AFTER it and are the
    /// residual window, as they are for tmux. So the gain is not that the window is now small
    /// — it is that the screen is read at the last point this transport has before it writes.
    /// And what it prevents is worse than a refusal — a leading digit picks a dialog's choice
    /// at once with no Enter (#s298), so the paste ANSWERS the dialog, and the read after it
    /// then finds no draft and calls the send held. herdr's own status is not the backstop: it
    /// reads `idle` here throughout, which is exactly the case Aries measured for the two
    /// full-screen prompts (#s819).
    ///
    /// The screen is a real one, `permission-bash.txt`, so the case rests on what the client
    /// draws rather than on a hand-built box.
    #[test]
    fn a_dialog_opening_before_the_paste_holds_the_send() {
        let w = HerdrWorld::new("prepaste");
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        // The first look sees an empty box; by the look right before typing, a permission
        // prompt has replaced it, and herdr still says `idle`.
        w.set(
            &idle,
            &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        std::fs::write(
            w.screen.with_extension("txt.later"),
            dialog_fixture("permission-bash.txt"),
        )
        .unwrap();
        let held = w.send("run the migration");
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why == INPUT_MISSING),
            "{}",
            shown(&held)
        );
        let calls = w.calls();
        assert_eq!(
            calls.matches("pane read w1:p2").count(),
            2,
            "both looks read the screen, and the second is the one that held: {calls}"
        );
        assert_eq!(
            calls.matches("pane send-keys").count(),
            0,
            "no Enter: {calls}"
        );
        // Nothing CONNECTED to the socket — the claim that matters, since the old code got as far
        // as WRITING the paste request.
        w.assert_nothing_connected("nothing was typed, so nothing connected to the socket");
        assert!(
            !calls.contains("migration"),
            "the prompt is never an argv: {calls}"
        );
    }

    /// #s867 through #s866's look: a HEALTHY box under the agent panel a session running a
    /// subagent draws (a status line, the mode line, then a blank row, `main` and an agent row,
    /// 5 lines below the bottom rule, as measured) passes the first look AND the one right
    /// before typing, and the draft the paste leaves under the same panel is what the look
    /// after it reads. A finder that judged the box by its distance from the foot would hold
    /// here, before the paste at the earlier look and after it at the later one.
    #[test]
    fn a_box_under_the_agent_panel_passes_every_look_and_sends() {
        let w = HerdrWorld::new("panel");
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let wide: String = std::iter::repeat_n('\u{2500}', 119).collect();
        let rule = format!("\u{1b}[38;2;136;136;136m{wide}\u{1b}[0m");
        let under_panel = |body: &str| {
            [
                "a reply".to_string(),
                rule.clone(),
                body.to_string(),
                rule.clone(),
                "  week 42%".to_string(),
                "  \u{23f5}\u{23f5} bypass permissions on \u{b7} 3 background tasks".to_string(),
                String::new(),
                "  \u{23fa} main".to_string(),
                "  \u{25ef} general-purpose".to_string(),
            ]
            .join("\n")
        };
        w.set(
            &idle,
            &under_panel("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        let server = w.serve((idle.clone(), under_panel("\u{276f}\u{a0}hello")));
        let sent = w.send("hello");
        assert!(sent.is_ok(), "{}", shown(&sent));
        server.join().unwrap();
        let calls = w.calls();
        assert_eq!(
            calls.matches("pane read w1:p2").count(),
            3,
            "the first look, the one right before typing (#s866) and the one after it: {calls}"
        );
        assert_eq!(
            calls.matches("pane send-keys w1:p2 enter").count(),
            1,
            "{calls}"
        );
    }

    /// #s874 on the send path: an empty box passes the first look and the one right before typing,
    /// and the paste of a body too long for the pane leaves a SCROLLED box, its prompt line out of
    /// sight. The look after the paste reads that as the draft, and the one Enter goes. Before
    /// #s874 that look read `Missing` and the send held with the text left in the input.
    #[test]
    fn a_paste_that_scrolls_the_box_is_confirmed_and_sends() {
        let w = HerdrWorld::new("scroll");
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let wide: String = std::iter::repeat_n('\u{2500}', 80).collect();
        let rule = format!("\u{1b}[38;5;244m{wide}");
        let empty = [
            "a reply".to_string(),
            rule.clone(),
            "\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m".to_string(),
            rule.clone(),
            "  \u{23f5}\u{23f5} auto mode on".to_string(),
        ]
        .join("\n");
        let tail: String = std::iter::repeat_n('\u{2500}', 80 - 3 - 1 - 9 - 1).collect();
        let scrolled = [
            "a reply".to_string(),
            format!(
                "\u{1b}[38;5;244m\u{2500}\u{2500}\u{2500}\u{1b}[39m \u{1b}[2m\u{2191} 12 more\u{1b}[0m \
                 \u{1b}[38;5;244m{tail}"
            ),
            "  the middle of a long message".to_string(),
            "  and its end\u{1b}[7m \u{1b}[0m".to_string(),
            rule.clone(),
            "  \u{23f5}\u{23f5} auto mode on".to_string(),
        ]
        .join("\n");
        w.set(&idle, &empty);
        let server = w.serve((idle.clone(), scrolled));
        let sent = w.send("a long message");
        assert!(sent.is_ok(), "{}", shown(&sent));
        server.join().unwrap();
        let calls = w.calls();
        assert_eq!(
            calls.matches("pane read w1:p2").count(),
            3,
            "the first look, the one right before typing and the one after it: {calls}"
        );
        assert_eq!(
            calls.matches("pane send-keys w1:p2 enter").count(),
            1,
            "{calls}"
        );
    }

    /// #s874 on the tmux path, which reads Claude's box with the same reader: a scrolled box is a
    /// draft, so before typing it holds as a draft does, and after the paste it lets the Enter go.
    #[test]
    fn a_tmux_send_reads_a_scrolled_box_as_a_draft() {
        use claude_replay_core::Agent;
        let rule = "\u{2500}".repeat(40);
        let tail = "\u{2500}".repeat(40 - 3 - 1 - 8 - 1);
        let scrolled = format!(
            "some output\n\u{2500}\u{2500}\u{2500} \u{2191} 4 more {tail}\n  the long message's \
             end\n{rule}\n  \u{23f8} manual mode on\n"
        );
        assert_eq!(
            tmux_before_typing(&tmux_target(Agent::CLAUDE, false), pane_reads(&scrolled)),
            Err(INPUT_DRAFT.into()),
            "before typing, a scrolled box is somebody's draft"
        );
        let entered = std::cell::Cell::new(false);
        let outcome = paste_then_enter(
            || Ok(()),
            || tmux_input_line(Agent::CLAUDE, &scrolled),
            || {
                entered.set(true);
                Ok(())
            },
            std::time::Duration::from_millis(1),
        );
        assert!(
            outcome.is_ok() && entered.get(),
            "after the paste it is ours"
        );
    }

    /// aries#s8007: the screen beside a background helper, drawn as client 2.1.358 draws it. The
    /// session's own prompt stands only where nothing shows a turn running and the view shown is
    /// its own.
    #[test]
    fn a_claude_prompt_stands_only_with_no_turn_running_and_its_own_view_shown() {
        let rule = "\u{2500}".repeat(60);
        let labelled = format!("{} helper work \u{2500}", "\u{2500}".repeat(46));
        let empty = "\u{276f}\u{a0}";
        let panel = "\n  \u{23fa} main\n  \u{25ef} general-purpose  Some work   35s";
        let mode = "  \u{23f8} manual mode on \u{b7} \u{2193} to manage";
        let idle_footer = &format!("{mode}\n{panel}");
        let busy_footer = &format!(
            "  \u{23f8} manual mode on \u{b7} esc to interrupt \u{b7} \u{2193} to manage\n{panel}"
        );
        let drawn = |above: &str, top: &str, input: &str, below: &str| {
            format!("\u{23fa} A reply.\n\n{above}\n\n{top}\n{input}\n{rule}\n{below}\n")
        };
        let waiting = "\u{273b} Waiting for 1 background agent to finish";
        let spinner = "\u{273d} Pondering\u{2026} (5s \u{b7} \u{2193} 87 tokens)";

        for (name, screen) in [
            (
                "waiting for a helper",
                drawn(waiting, &rule, empty, idle_footer),
            ),
            (
                "the helper rows cut by a short pane",
                drawn(waiting, &rule, empty, &format!("{mode}\n\n  \u{23fa} main")),
            ),
            (
                "the list focused",
                drawn(
                    waiting,
                    &rule,
                    empty,
                    "  \u{2191}/\u{2193} to select\n\n\u{276f} \u{23fa} main\n  \u{25ef} \
                     general-purpose  Some work",
                ),
            ),
            (
                "a status line naming a branch main over the list",
                drawn(
                    waiting,
                    &rule,
                    empty,
                    &format!("  \u{25cf} main  week 6%\n{idle_footer}"),
                ),
            ),
            (
                "the circle drawn off macOS",
                drawn(waiting, &rule, empty, &format!("{mode}\n\n  \u{25cf} main")),
            ),
            (
                "the waiting line wrapped",
                drawn(
                    "\u{273b} Waiting for 2 background agents to \n  finish",
                    &rule,
                    empty,
                    idle_footer,
                ),
            ),
            (
                "a task's note and a cut message above",
                drawn(
                    "\u{23fa} Task \"wait\u{2026}\" still running in background",
                    &rule,
                    empty,
                    idle_footer,
                ),
            ),
            (
                "coloured, its placeholder dim",
                drawn(
                    &format!("\u{1b}[38;2;1;2;3m{waiting}\u{1b}[0m"),
                    &format!("\u{1b}[2m{rule}\u{1b}[0m"),
                    "\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m",
                    idle_footer,
                ),
            ),
        ] {
            assert!(claude_prompt_stands(&screen), "{name}:\n{screen}");
        }

        let mut running =
            vec![
            (
                "the spinner and the footer".to_string(),
                drawn(spinner, &rule, empty, busy_footer),
            ),
            (
                "the footer alone".to_string(),
                drawn(waiting, &rule, empty, busy_footer),
            ),
            (
                "the spinner alone, the footer cut by a narrow pane".to_string(),
                drawn(
                    spinner,
                    &rule,
                    empty,
                    &format!(
                        "  \u{23f5}\u{23f5} bypass permissions on \u{b7} esc to i\u{2026}\n{panel}"
                    ),
                ),
            ),
            (
                "no list drawn".to_string(),
                drawn(waiting, &rule, empty, "  week 6%"),
            ),
            (
                "the list cut off below the footer".to_string(),
                drawn(waiting, &rule, empty, mode),
            ),
            (
                "main's row above the box only".to_string(),
                drawn("  \u{23fa} main", &rule, empty, mode),
            ),
            (
                "a row that only begins with the word".to_string(),
                drawn(waiting, &rule, empty, &format!("{mode}\n\n  \u{23fa} mainline")),
            ),
            (
                "a spinner a narrow pane wrapped, its tip under it".to_string(),
                drawn(
                    "\u{2736} Working through the whole of a long \n  list of things\u{2026}\n  \
                     \u{23bf} \u{a0}Tip: a tip",
                    &rule,
                    empty,
                    idle_footer,
                ),
            ),
            (
                "compacting".to_string(),
                drawn(
                    "\u{273b} Compacting conversation\u{2026} (6s)",
                    &rule,
                    empty,
                    idle_footer,
                ),
            ),
            (
                "a coloured spinner".to_string(),
                drawn(
                    "\u{1b}[38;2;215;119;87m\u{b7}\u{1b}[39m Pondering\u{2026}",
                    &rule,
                    empty,
                    idle_footer,
                ),
            ),
            (
                "a helper's view".to_string(),
                drawn(
                    waiting,
                    &labelled,
                    "\u{276f}\u{a0}\u{1b}[2mMessage @general-purpose\u{2026}\u{1b}[0m",
                    idle_footer,
                ),
            ),
            (
                "a helper shown, by the list alone".to_string(),
                drawn(
                    waiting,
                    &labelled,
                    empty,
                    "  \u{2191}/\u{2193} to select\n\n  \u{25ef} main\n\u{276f} \u{23fa} \
                     general-purpose  Some work",
                ),
            ),
            (
                "main pointed at but not shown".to_string(),
                drawn(
                    waiting,
                    &rule,
                    empty,
                    "\n\u{276f} \u{25ef} main\n  \u{23fa} general-purpose",
                ),
            ),
            (
                "a helper shown, the status line naming a branch main".to_string(),
                drawn(
                    waiting,
                    &rule,
                    empty,
                    &format!(
                        "  \u{25cf} main  week 6%\n{mode}\n\n  \u{25ef} main\n  \u{23fa} \
                         general-purpose  Some work"
                    ),
                ),
            ),
            (
                "no list drawn, the status line naming a branch main".to_string(),
                drawn(
                    waiting,
                    &rule,
                    empty,
                    &format!("  \u{25cf} main  week 6%\n{mode}"),
                ),
            ),
            (
                "a helper named main shown".to_string(),
                drawn(
                    waiting,
                    &labelled,
                    empty,
                    "  \u{2191}/\u{2193} to select\n\n  \u{25ef} main\n\u{276f} \u{23fa} \
                     main  Some work",
                ),
            ),
            (
                "no input box".to_string(),
                format!("{waiting}\n{idle_footer}\n"),
            ),
            ("nothing read".to_string(), String::new()),
        ];
        for frame in [
            '\u{b7}', '\u{2722}', '\u{2733}', '\u{2736}', '\u{273b}', '\u{273d}', '*',
        ] {
            running.push((
                format!("the frame {frame}"),
                drawn(
                    &format!("{frame} Pondering\u{2026}"),
                    &rule,
                    empty,
                    idle_footer,
                ),
            ));
        }
        for spinning in [
            "\u{25cf} Pondering\u{2026}",
            "\u{25cf} Pondering\u{2026} (3s \u{b7} thinking)",
        ] {
            running.push((
                spinning.to_string(),
                drawn(spinning, &rule, empty, idle_footer),
            ));
        }
        for (name, screen) in running {
            assert!(!claude_prompt_stands(&screen), "{name}:\n{screen}");
        }
        // Linux draws a reply's bullet as the reduced-motion spinner: a reply is none for
        // holding an ellipsis in its words.
        let reply = drawn(
            "\u{25cf} Read the log\u{2026} then the notes.",
            &rule,
            empty,
            idle_footer,
        );
        assert!(claude_prompt_stands(&reply), "{reply}");
    }

    /// aries#s8007: the same screen as `tmux capture-pane -p -e` hands it to the gate: each
    /// colour its own SGR run, one left open across a line's end.
    #[test]
    fn a_claude_prompt_stands_in_a_tmux_capture() {
        let rule = "\u{2500}".repeat(60);
        let grey = "\u{1b}[38;5;248m";
        let drawn = |above: &str, footer: &str| {
            [
                "\u{1b}[38;5;231m\u{23fa}\u{1b}[39m A reply.",
                "",
                above,
                "",
                &format!("\u{1b}[38;5;244m{rule} a-name \u{2500}"),
                "\u{1b}[39m\u{276f}\u{a0}",
                &format!("\u{1b}[38;5;244m{rule}"),
                &format!("\u{1b}[39m  {grey}\u{23f8} manual mode on\u{1b}[39m {footer}\u{1b}[39m"),
                "",
                "  \u{1b}[1m\u{23fa} main\u{1b}[0m",
                &format!("  {grey}\u{25ef} general-purpose  Some work   \u{1b}[39m   {grey}35s"),
                "",
            ]
            .join("\n")
        };
        let idle = drawn(
            "\u{1b}[38;5;244m\u{273b} Waiting for 1 background agent to finish\u{1b}[39m",
            &format!("{grey}\u{b7} \u{2193} to manage"),
        );
        assert!(claude_prompt_stands(&idle), "{idle}");
        let mid_turn = drawn(
            "\u{1b}[38;5;174m\u{273d}\u{1b}[39m \u{1b}[38;5;174mPondering\u{2026}\u{1b}[39m \
             \u{1b}[38;5;246m(5s \u{b7} \u{2193} 87 tokens)\u{1b}[39m",
            &format!("{grey}\u{b7} esc to interrupt \u{b7} \u{2193} to manage"),
        );
        assert!(!claude_prompt_stands(&mid_turn), "{mid_turn}");
    }

    /// #s819: a caller's hooks. Its gate sees herdr's status at the last look and holds with
    /// nothing typed; its last word before the first byte runs once, after every check, and can
    /// hold too; and a bracketed send is ONE paste whose markers go on after the prompt's own
    /// control characters were taken out.
    #[test]
    fn herdr_send_hooks_gate_the_last_look_and_bracket_the_paste() {
        let w = HerdrWorld::new("k");
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let seen = std::cell::RefCell::new(Vec::<String>::new());
        let firsts = std::cell::Cell::new(0);
        let screens = std::cell::RefCell::new(Vec::<InputLine>::new());
        let gate = |status: Option<&str>, screen: &dyn Fn() -> String| {
            seen.borrow_mut().push(status.unwrap_or("-").to_string());
            screens.borrow_mut().push(herdr_input_line(&screen()));
            if status == Some("idle") {
                Err("the agent is idle, and this gate says no".to_string())
            } else {
                Ok(())
            }
        };
        let first = || {
            firsts.set(firsts.get() + 1);
            Ok(())
        };
        let hooks = TypeHooks {
            gate: &gate,
            before_first_byte: &first,
            bracketed: true,
            leave_copy_mode: false,
        };
        let held = w.send_with("hello", &no_images(), &hooks);
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("gate says no")),
            "{}",
            shown(&held)
        );
        assert_eq!(*seen.borrow(), ["idle"]);
        assert_eq!(
            *screens.borrow(),
            [InputLine::Empty],
            "and the screen of that look"
        );
        assert_eq!(firsts.get(), 0, "nothing was about to be typed");
        w.assert_nothing_connected("the gate said no before typing, so no one connected");

        // A last word that says no: connected, nothing typed.
        let done = format!(r#"{{"agent_status":"done","agent_session":{{"value":"{SID}"}}}}"#);
        w.set(
            &done,
            &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        let refuse = || Err("someone else typed it first".to_string());
        let server = w.serve((idle.clone(), screen("\u{276f}\u{a0}[Pasted text #1]")));
        let held = w.send_with(
            "x",
            &no_images(),
            &TypeHooks {
                gate: &gate,
                before_first_byte: &refuse,
                bracketed: true,
                leave_copy_mode: false,
            },
        );
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("typed it first")),
            "{}",
            shown(&held)
        );
        // The server took a connection that carried nothing; its thread may fail answering it.
        let request = server.join().unwrap_or_default();
        assert!(request.is_empty(), "nothing was typed: {request}");

        let w = HerdrWorld::new("b");
        w.set(
            &done,
            &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        let server = w.serve((done.clone(), screen("\u{276f}\u{a0}[Pasted text #1]")));
        let sent = w.send_with(
            "line one\u{1b}[201~\nline two\r\u{7}",
            &no_images(),
            &TypeHooks {
                gate: &gate,
                before_first_byte: &first,
                bracketed: true,
                leave_copy_mode: false,
            },
        );
        assert!(sent.is_ok(), "{}", shown(&sent));
        assert_eq!(firsts.get(), 1, "once, right before the first byte");
        let request: serde_json::Value =
            serde_json::from_str(server.join().unwrap().trim()).unwrap();
        assert_eq!(
            request["params"]["text"], "\u{1b}[200~line one[201~\nline two\n\u{1b}[201~",
            "the prompt's own ESC is gone; the markers are the paste's"
        );
        assert_eq!(w.calls().matches("pane send-keys w1:p2 enter").count(), 1);
    }

    fn data_url(kind: &str, bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() {
                    A[(n >> (18 - 6 * i) & 63) as usize] as char
                } else {
                    '='
                });
            }
        }
        format!("data:{kind};base64,{out}")
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot really the rest of a png";

    /// #s237: a plain body is the prompt as it always was; with `images=1` the body is JSON whose
    /// images are each a PNG, JPEG, WebP or GIF whose bytes say so, within the bounds.
    #[test]
    fn a_send_body_carries_a_prompt_and_checked_images() {
        assert_eq!(parse_send_body(b"  hello \n", false).unwrap().0, "hello");
        assert!(parse_send_body(&vec![b'x'; SEND_PROMPT_BYTES + 1], false).is_err());
        let body = |images: Vec<String>| json!({"prompt": " look ", "images": images}).to_string();
        let (prompt, images) =
            parse_send_body(body(vec![data_url("image/png", PNG)]).as_bytes(), true).unwrap();
        assert_eq!(prompt, "look");
        assert_eq!((images.len(), images[0].ext), (1, "png"));
        assert_eq!(images[0].bytes, PNG);
        let gif = data_url("image/gif", b"GIF89a....");
        assert_eq!(
            parse_send_body(body(vec![gif]).as_bytes(), true).unwrap().1[0].ext,
            "gif"
        );
        // An image only: no prompt needed.
        let only = json!({"images": [data_url("image/png", PNG)]}).to_string();
        assert_eq!(parse_send_body(only.as_bytes(), true).unwrap().0, "");
        for (bad, why) in [
            (vec![data_url("image/png", b"GIF89a....")], "contents"),
            (vec![data_url("image/svg+xml", b"<svg/>")], "only PNG"),
            (vec!["https://example.test/a.png".into()], "data URL"),
            (
                vec![data_url("image/png", PNG); SEND_IMAGES_MAX + 1],
                "at most",
            ),
            (vec![data_url("image/png", b"")], "between"),
        ] {
            let err = parse_send_body(body(bad).as_bytes(), true)
                .err()
                .unwrap_or_default();
            assert!(err.contains(why), "{why}: {err}");
        }
        assert!(parse_send_body(b"not json", true).is_err());
        // The bounds: one image over 4 MiB, three that total over 8 MiB, a prompt over 64 KiB.
        let big = |n: usize| {
            let mut bytes = PNG.to_vec();
            bytes.resize(n, 0);
            data_url("image/png", &bytes)
        };
        let over = parse_send_body(body(vec![big(SEND_IMAGE_BYTES + 1)]).as_bytes(), true);
        assert!(over.err().unwrap_or_default().contains("4 MiB"));
        let three = vec![big(3 * 1024 * 1024); 3];
        let total = parse_send_body(body(three).as_bytes(), true);
        assert!(total.err().unwrap_or_default().contains("8 MiB"));
        let long = json!({"prompt": "x".repeat(SEND_PROMPT_BYTES + 1)}).to_string();
        assert!(parse_send_body(long.as_bytes(), true).is_err());
    }

    /// #s237: each pasted image shows in Claude's input as `[Image #N]`, counted in the last box.
    #[test]
    fn the_input_box_counts_its_images() {
        assert_eq!(
            herdr_input_images(&screen("\u{276f}\u{a0}[Image #1] [Image #2] look")),
            2
        );
        assert_eq!(herdr_input_images(&screen("\u{276f}\u{a0}/tmp/a.png")), 0);
        let earlier = format!(
            "{RULE}\n\u{276f}\u{a0}[Image #1] old\n{RULE}\n{}",
            screen("\u{276f}\u{a0}")
        );
        assert_eq!(herdr_input_images(&earlier), 0, "only the last box counts");
        let wrapped = screen("\u{276f}\u{a0}[Image #1] [Image\n  #2] look");
        assert_eq!(
            herdr_input_images(&wrapped),
            2,
            "a token the box wrapped still counts"
        );
    }

    fn images_in(dir: &std::path::Path, n: usize) -> SentImages {
        SentImages {
            items: (0..n)
                .map(|_| SentImage {
                    ext: "png",
                    bytes: PNG.to_vec(),
                })
                .collect(),
            dir: dir.to_path_buf(),
        }
    }

    /// #s237 end to end against the stand-in herdr: each image is saved (0600) and its path
    /// PASTED, bracketed, over the socket; the input must show every image before the text
    /// follows after a space; then the usual look and one Enter. A held send writes no file.
    #[test]
    fn herdr_send_pastes_each_image_then_types_the_text() {
        use std::os::unix::fs::PermissionsExt;
        let w = HerdrWorld::new("i");
        let dir = w.dir.join("sent").join(SID);
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        // A draft in the pane: held, and nothing saved.
        w.set(&idle, &screen("\u{276f}\u{a0}half a thought"));
        let held = w.send_images("look", &images_in(&dir, 2));
        assert!(
            matches!(held, Err(HerdrSendError::Held(_))),
            "{}",
            shown(&held)
        );
        assert!(!dir.exists(), "a held send writes no image");
        w.set(
            &idle,
            &screen("\u{276f}\u{a0}\u{1b}[2mTry \"something\"\u{1b}[0m"),
        );
        let server = w.serve_each(vec![
            (idle.clone(), screen("\u{276f}\u{a0}[Image #1]")),
            (idle.clone(), screen("\u{276f}\u{a0}[Image #1] [Image #2]")),
            (
                idle.clone(),
                screen("\u{276f}\u{a0}[Image #1] [Image #2] look"),
            ),
        ]);
        assert!(w.send_images("look", &images_in(&dir, 2)).is_ok());
        let sent: Vec<serde_json::Value> = server
            .join()
            .unwrap()
            .iter()
            .map(|l| serde_json::from_str(l.trim()).unwrap())
            .collect();
        let texts: Vec<&str> = sent
            .iter()
            .map(|r| r["params"]["text"].as_str().unwrap())
            .collect();
        for pasted in &texts[..2] {
            let path = pasted
                .strip_prefix("\u{1b}[200~")
                .and_then(|p| p.strip_suffix("\u{1b}[201~"))
                .expect("a bracketed paste");
            assert!(path.starts_with(dir.to_str().unwrap()), "{path}");
            assert_eq!(std::fs::read(path).unwrap(), PNG);
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_ne!(texts[0], texts[1], "each image a file of its own");
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(texts[2], " look");
        assert_eq!(w.calls().matches("pane send-keys w1:p2 enter").count(), 1);
    }

    /// #s237: a send that stops after its first paste (the server gone) is held, and says what is
    /// left in the input; no Enter.
    #[test]
    fn herdr_send_that_stops_part_way_says_what_is_left_in_the_input() {
        let w = HerdrWorld::new("p");
        let dir = w.dir.join("sent").join(SID);
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        // One paste is answered, then the server is gone.
        let server = w.serve_each(vec![(idle.clone(), screen("\u{276f}\u{a0}[Image #1]"))]);
        let thread = std::thread::spawn({
            let socket = w.socket.clone();
            move || {
                server.join().unwrap();
                let _ = std::fs::remove_file(socket);
            }
        });
        let held = w.send_images("look", &images_in(&dir, 2));
        thread.join().unwrap();
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("part-way") && why.contains("send or clear it there")),
            "held"
        );
        assert_eq!(
            w.calls().matches("send-keys").count(),
            0,
            "no Enter: {}",
            w.calls()
        );
    }

    /// #s237: an image Claude did not take (its path stays text in the input) gets no Enter.
    #[test]
    fn herdr_send_presses_no_enter_when_an_image_did_not_attach() {
        let w = HerdrWorld::new("n");
        let dir = w.dir.join("sent").join(SID);
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let server = w.serve_each(vec![(idle.clone(), screen("\u{276f}\u{a0}/tmp/x.png"))]);
        let held = w.send_images("look", &images_in(&dir, 1));
        server.join().unwrap();
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("0 of 1")),
            "held"
        );
        assert_eq!(
            w.calls().matches("send-keys").count(),
            0,
            "no Enter: {}",
            w.calls()
        );
    }

    /// #s226: a dialog that opens while the prompt is being typed gets no Enter (it would take it
    /// as its first choice), whether herdr says `blocked` with the box still drawn or the box is
    /// gone with herdr still saying idle; the prompt stays in the input and the reader is told so.
    /// One that opens just before typing gets nothing typed. A pane id or a socket that is not
    /// herdr's never reaches the herdr CLI.
    #[test]
    fn herdr_send_presses_no_enter_when_a_dialog_opened_meanwhile() {
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let blocked =
            format!(r#"{{"agent_status":"blocked","agent_session":{{"value":"{SID}"}}}}"#);
        let typed = screen("\u{276f}\u{a0}rm the build");
        let dialog = " Do you want to proceed?\n \u{276f}\u{a0}1. Yes\n".to_string();
        for (name, after) in [
            ("b", (blocked.clone(), typed)),
            ("m", (idle.clone(), dialog)),
        ] {
            let w = HerdrWorld::new(name);
            let server = w.serve(after);
            let held = w.send("rm the build");
            assert!(
                matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("typed") && why.contains("not sent")),
                "{name}: {}",
                shown(&held)
            );
            server.join().unwrap();
            assert_eq!(
                w.calls().matches("send-keys").count(),
                0,
                "no Enter: {}",
                w.calls()
            );
        }

        // Blocked between the first look and the typing: the ask just before typing holds it,
        // and nothing reaches the socket. Its own tag: two worlds of one name share a socket, and
        // the second removed the first's while its server waited (#s298).
        let w = HerdrWorld::new("pb");
        std::fs::write(w.agent.with_extension("json.later"), &blocked).unwrap();
        let held = w.send("rm the build");
        assert!(
            matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("permission prompt")),
            "{}",
            shown(&held)
        );
        assert_eq!(w.calls().matches("agent get").count(), 2, "{}", w.calls());
        w.assert_nothing_connected("nothing was typed, so no one connected");

        let before = w.calls().lines().count();
        let foreground = |_: &[&str]| "S+".to_string();
        let bad = herdr_send_with(
            w.fake.as_os_str(),
            w.socket.to_str(),
            "--help",
            SID,
            PID,
            false,
            "x",
            &no_images(),
            &TypeHooks::NONE,
            &foreground,
        );
        assert!(
            matches!(bad, Err(HerdrSendError::Held(ref why)) if why.contains("not a herdr pane id"))
        );
        let elsewhere = w.dir.join("calls.log");
        let not_a_socket = herdr_send_with(
            w.fake.as_os_str(),
            elsewhere.to_str(),
            "w1:p2",
            SID,
            PID,
            false,
            "x",
            &no_images(),
            &TypeHooks::NONE,
            &foreground,
        );
        assert!(matches!(not_a_socket, Err(HerdrSendError::Failed(_))));
        let none = herdr_send_with(
            w.fake.as_os_str(),
            None,
            "w1:p2",
            SID,
            PID,
            false,
            "x",
            &no_images(),
            &TypeHooks::NONE,
            &foreground,
        );
        assert!(matches!(none, Err(HerdrSendError::Failed(_))));
        assert_eq!(
            w.calls().lines().count(),
            before,
            "the CLI was never run for them"
        );
    }

    /// A real screen from `tests/fixtures/screens/` (#s877), as captured with its SGR codes, its
    /// paths and names scrubbed.
    fn screen_fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/screens")
            .join(name);
        std::fs::read_to_string(&path).expect(name)
    }

    /// #s877: four real screens of Claude Code 2.1.337 in the plain renderer (the default; the
    /// fullscreen one leaves the alternate screen on Ctrl-Z, and the shell's screen reads
    /// Missing), from the s871 probe's scratch rig. Suspended with Ctrl-Z, the client leaves its
    /// last frame drawn: the input box whole and empty, then "Claude Code is suspended", the
    /// shell's job line and its prompt. The screen guard reads that as an EMPTY input, which is
    /// why the herdr send reads the process too (`agent_holds_foreground`): read off a herdr pane
    /// (`suspended-herdr`) and a tmux one (`suspended-tmux`, 80 columns, a transcript above).
    /// After `fg` and a question, the stale box stays above the dialog, and both read Missing:
    /// the dialog's own rules are the last pair, and no prompt opens the line between them.
    #[test]
    fn real_suspended_and_stale_box_screens_read_as_they_did() {
        for (name, want) in [
            ("suspended-herdr-119x40.ansi", InputLine::Empty),
            ("suspended-tmux-80x24.ansi", InputLine::Empty),
            (
                "stale-box-above-question-herdr-119x40.ansi",
                InputLine::Missing,
            ),
            (
                "stale-box-above-question-tmux-120x50.ansi",
                InputLine::Missing,
            ),
        ] {
            let screen = screen_fixture(name);
            assert!(
                screen.contains("Claude Code is suspended"),
                "{name}: the client's note"
            );
            assert_eq!(herdr_input_line(&screen), want, "{name}");
            assert_eq!(
                tmux_input_line(claude_replay_core::Agent::CLAUDE, &screen),
                want,
                "{name}, read as the tmux send reads it"
            );
        }
    }

    /// #s877: a Claude client suspended in a herdr pane, measured on the scratch rig (herdr
    /// 0.9.5, Claude Code 2.1.337, plain renderer): herdr still names the session and says
    /// `idle` (its `live_prompt_box` rule matches the box the client left drawn), the screen
    /// guard reads that box as an empty input, and only `ps` says `T`. So the send reads the
    /// process at its last look and types nothing, the caller's `before_first_byte` never run and
    /// no connection carrying text; a backgrounded agent (no `+`) and a state it cannot read hold
    /// too. With the agent in the foreground the same screen lets the paste go out, which is what
    /// the old send did with a stopped one: the shell took the text.
    #[test]
    fn a_herdr_send_holds_when_its_agent_left_the_foreground() {
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let suspended = screen_fixture("suspended-herdr-119x40.ansi");
        for (stat, why) in [
            ("T", "suspended or in the background"),
            ("T+", "suspended or in the background"),
            ("S", "suspended or in the background"),
            ("Ss", "suspended or in the background"),
            ("", "could not be read"),
        ] {
            let w = HerdrWorld::new("f");
            w.set(&idle, &suspended);
            *w.stat.borrow_mut() = stat.into();
            let firsts = std::cell::Cell::new(0);
            let first = || {
                firsts.set(firsts.get() + 1);
                Ok(())
            };
            let hooks = TypeHooks {
                gate: &no_gate,
                before_first_byte: &first,
                bracketed: true,
                leave_copy_mode: false,
            };
            let server = w.serve((idle.clone(), suspended.clone()));
            let held = w.send_with("ls\nrm -i x", &no_images(), &hooks);
            // The stand-in server waits for a connection: give it an empty one if the send
            // made none, then read what it was sent.
            let _ = std::os::unix::net::UnixStream::connect(&w.socket);
            let request = server.join().unwrap_or_default();
            assert!(
                matches!(held, Err(HerdrSendError::Held(ref r)) if r.contains(why)),
                "{stat:?}: {}",
                shown(&held)
            );
            assert!(request.is_empty(), "{stat:?}: nothing was typed: {request}");
            assert_eq!(firsts.get(), 0, "{stat:?}: nothing was about to be typed");
            assert_eq!(*w.ps.borrow(), ["ps -o stat= -p 700"], "{stat:?}");
            assert!(!w.calls().contains("send-keys"), "{stat:?}: no Enter");
        }

        // In the foreground, nothing else stops it: the screen and herdr both pass.
        let w = HerdrWorld::new("g");
        w.set(&idle, &suspended);
        let server = w.serve((idle.clone(), suspended.clone()));
        let sent = w.send("ls");
        let request = server.join().unwrap_or_default();
        assert!(request.contains("pane.send_text"), "{request}");
        assert!(
            matches!(sent, Err(HerdrSendError::Held(ref r)) if r == TYPED_NOT_SENT),
            "{}",
            shown(&sent)
        );
    }

    /// #s226: nothing in a prompt can act as a key once typed: a carriage return becomes a
    /// newline, and every other control character (an ESC, a bell) goes; tabs and newlines stay.
    #[test]
    fn herdr_text_keeps_no_control_character_but_newline_and_tab() {
        assert_eq!(
            herdr_text("one\r\ntwo\rthree\n\tfour"),
            "one\ntwo\nthree\n\tfour"
        );
        assert_eq!(herdr_text("\u{1b}[A\u{1b}\u{1b}up\u{7}"), "[Aup");
    }

    /// The token lives in the STATE dir at 0600, round-trips, and a second `ensure_token`
    /// is idempotent (#197 — pairing twice does not rotate).
    #[test]
    fn ensure_token_persists_0600_in_state_and_is_idempotent() {
        let state = std::env::temp_dir().join(format!("cm-tok-state-{}", std::process::id()));
        let cache = std::env::temp_dir().join(format!("cm-tok-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&cache);
        let _env = crate::index::StateEnv::set(&state);

        let a = ensure_token(&cache).unwrap();
        assert_eq!(a.len(), 64, "32 bytes as hex");
        assert!(
            token_path().starts_with(&state),
            "token lives in STATE, not cache"
        );
        assert!(
            !cache.join("auth-token").exists(),
            "nothing written to cache"
        );
        assert_eq!(read_token(&cache).as_deref(), Some(a.as_str()));
        assert_eq!(ensure_token(&cache).unwrap(), a, "idempotent");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(token_path())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "owner-only");
        }
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&cache);
    }

    /// #s619: pairings at once (a page's confirmed code and `--pair`, or two browsers) end with ONE
    /// token, created whole at 0600, and the monitor's token file reads it back.
    #[test]
    fn pairings_at_once_end_with_one_token() {
        let dir = std::env::temp_dir().join(format!("cm-tok-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (path, legacy) = (dir.join("state/auth-token"), dir.join("cache/auth-token"));
        let tokens: Vec<String> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| read_or_create_token_at(&path, &legacy).unwrap()))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(tokens[0].len(), 64, "32 bytes as hex");
        assert!(tokens.iter().all(|t| t == &tokens[0]), "{tokens:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), tokens[0]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "owner-only");
        }
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            left.iter()
                .all(|n| n == "auth-token" || n == "auth-token.lock"),
            "no half-written file left: {left:?}"
        );
        use claude_replay_html::TokenFile;
        let file = MonitorTokenFile::at(path.clone(), legacy.clone());
        assert_eq!(file.read().as_deref(), Some(tokens[0].as_str()));
        assert_eq!(file.read_or_create().unwrap(), tokens[0], "never rotated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s619 review: a file at the token path that holds no token this can read is never replaced
    /// (that would rotate a token the reader cannot see), and neither is anything that is not a
    /// regular file; a token already there is read with no lock, so a state dir this user may no
    /// longer write still gives `--pair` its token; and a legacy token stays the monitor's where
    /// the state dir cannot be written.
    #[cfg(unix)]
    #[test]
    fn a_token_file_this_cannot_read_is_left_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        // Modes stop no root: there is nothing to show as root.
        // SAFETY: geteuid has no preconditions and cannot fail.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = std::env::temp_dir().join(format!("cm-tok-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = dir.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let (path, legacy) = (state.join("auth-token"), dir.join("cache/auth-token"));

        // Unreadable: mode 000.
        std::fs::write(&path, "a-token-nobody-here-can-read").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let refused = read_or_create_token_at(&path, &legacy);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(refused.is_err(), "an unreadable token file is an error");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "a-token-nobody-here-can-read",
            "and is left as it is"
        );

        // Not one word a cookie can carry.
        std::fs::write(&path, "two words\n").unwrap();
        assert!(read_or_create_token_at(&path, &legacy).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two words\n");
        assert_eq!(
            read_token_at(&path, &legacy),
            None,
            "and no gate takes it up"
        );

        // A directory where the file should be.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(read_or_create_token_at(&path, &legacy).is_err());
        assert!(path.is_dir(), "left as it is");
        std::fs::remove_dir(&path).unwrap();

        // A token already there, in a state dir this user may no longer write.
        std::fs::write(&path, "kept-token\n").unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o500)).unwrap();
        let kept = read_or_create_token_at(&path, &legacy);
        // A legacy token, with no state token and a state dir that cannot be written.
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(&legacy, "legacy-token").unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o500)).unwrap();
        let from_legacy = read_or_create_token_at(&path, &legacy);
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(kept.unwrap(), "kept-token", "read with no lock");
        assert_eq!(
            from_legacy.unwrap(),
            "legacy-token",
            "the legacy token is kept"
        );
        assert!(!path.exists(), "and nothing was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #133 passcode gate (pure): empty body asks for the passcode; a wrong one is `Bad` and,
    /// on the FIFTH miss, arms a 30 s lockout that reports `Locked` until it lapses; a correct
    /// passcode is `Ok` and clears the counter.
    #[test]
    fn passcode_lockout_after_five_misses_then_clears_on_success() {
        let t0 = std::time::Instant::now();
        let mut at = Attempts::default();
        let right = |p: &str| p == "swordfish";

        // No passcode supplied → the UI is told to reveal the field.
        assert_eq!(
            passcode_verdict(b"  ", &mut at, right, t0),
            PassVerdict::Required
        );
        // Four wrong tries are each just Bad — no lockout yet.
        for _ in 0..4 {
            assert_eq!(
                passcode_verdict(b"nope", &mut at, right, t0),
                PassVerdict::Bad
            );
        }
        assert_eq!(at.fails, 4);
        // The fifth wrong try arms the lockout (and resets the visible counter).
        assert_eq!(
            passcode_verdict(b"nope", &mut at, right, t0),
            PassVerdict::Bad
        );
        // Now even the RIGHT passcode is refused while locked.
        match passcode_verdict(
            b"swordfish",
            &mut at,
            right,
            t0 + std::time::Duration::from_secs(5),
        ) {
            PassVerdict::Locked(secs) => assert!(secs > 0 && secs <= 30, "secs={secs}"),
            v => panic!("expected Locked, got {v:?}"),
        }
        // After the lockout lapses, the correct passcode succeeds and clears state.
        assert_eq!(
            passcode_verdict(
                b"swordfish",
                &mut at,
                right,
                t0 + std::time::Duration::from_secs(31)
            ),
            PassVerdict::Ok
        );
        assert_eq!(at.fails, 0);
        assert!(at.until.is_none());
    }

    /// #196 §4.2 regression: the paired URL MUST carry the token as a `?query`, not a
    /// `#fragment`. A fragment is never sent to the server, so the printed URL would
    /// 401 on open — the bug that shipped in v1.79.0 and this pins shut. Unpaired, the
    /// URL is bare.
    #[test]
    fn the_paired_url_uses_a_query_token_not_a_fragment() {
        let u = tokened_url("http://127.0.0.1:2727/", Some("abc"));
        assert!(u.contains("?token=abc"), "query token: {u}");
        assert!(!u.contains('#'), "never a fragment: {u}");
        assert_eq!(
            tokened_url("http://127.0.0.1:2727/", None),
            "http://127.0.0.1:2727/"
        );
    }

    /// #s204: a start prints the token only to a terminal. Anywhere else (a LaunchAgent's log, a
    /// pipe, a file) the URL is bare; unpaired there is no token to withhold.
    #[test]
    fn a_start_prints_the_token_to_a_terminal_only() {
        let base = "http://127.0.0.1:2727/";
        assert_eq!(
            printed_url(base, Some("abc"), true),
            "http://127.0.0.1:2727/?token=abc"
        );
        assert_eq!(printed_url(base, Some("abc"), false), base);
        assert_eq!(printed_url(base, None, true), base);
        assert_eq!(printed_url(base, None, false), base);
    }

    /// #197 token migration: a monitor paired under v1.79.x (token in the CACHE) stays paired
    /// after the move — `read_token` finds the cache copy, and `ensure_token` promotes it to
    /// the state path without rotating, leaving the cache copy for a downgrade.
    #[test]
    fn a_cache_token_migrates_to_state_without_re_pairing() {
        let state = std::env::temp_dir().join(format!("cm-mig-state-{}", std::process::id()));
        let cache = std::env::temp_dir().join(format!("cm-mig-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&cache);
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("auth-token"), "legacy-token-xyz").unwrap();
        let _env = crate::index::StateEnv::set(&state);

        assert_eq!(
            read_token(&cache).as_deref(),
            Some("legacy-token-xyz"),
            "found in cache"
        );
        assert_eq!(
            ensure_token(&cache).unwrap(),
            "legacy-token-xyz",
            "not rotated"
        );
        assert_eq!(
            std::fs::read_to_string(token_path()).unwrap().trim(),
            "legacy-token-xyz",
            "promoted to the state path"
        );
        assert!(
            cache.join("auth-token").exists(),
            "cache copy left for a downgrade"
        );

        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&cache);
    }

    use std::time::{Duration, Instant};

    fn sh(script: &str) -> std::process::Command {
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    /// #s247: an agent that fails as it starts is an error saying why, its colour codes dropped,
    /// where the page used to say "Resuming the session".
    #[test]
    fn a_resume_that_fails_at_once_says_why() {
        let why = watch_resume(
            sh("printf '\\033[31mError:\\033[0m thread/resume failed: no rollout found\\n' >&2; exit 1"),
            "s",
            Duration::from_secs(3),
        )
        .unwrap_err()
        .to_string();
        assert!(why.contains("exit status: 1"), "{why}");
        assert!(
            why.contains("Error: thread/resume failed: no rollout found"),
            "{why}"
        );
        assert!(!why.contains('\u{1b}'), "{why}");
    }

    /// #s247: a clean exit inside the watch is a send that went, and a child still running at the
    /// watch's end is left to run without holding the reply back.
    #[test]
    fn a_resume_that_starts_is_left_to_run() {
        assert!(watch_resume(sh("exit 0"), "s", Duration::from_secs(3)).is_ok());
        let started = Instant::now();
        assert!(watch_resume(sh("sleep 2"), "s", Duration::from_millis(200)).is_ok());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }

    /// #s247: a resume left to run is reaped when it ends, failure or not: no zombie stays behind.
    #[test]
    fn a_resume_left_to_run_is_reaped() {
        let scratch = std::env::temp_dir().join(format!("cm-resume-reap-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let pidfile = scratch.join("pid");
        let script = format!("echo $$ > {}; sleep 0.4; exit 3", pidfile.display());
        assert!(watch_resume(sh(&script), "s", Duration::from_millis(100)).is_ok());
        let pid = (0..50)
            .find_map(|_| {
                std::thread::sleep(Duration::from_millis(20));
                std::fs::read_to_string(&pidfile)
                    .ok()
                    .filter(|p| !p.trim().is_empty())
            })
            .expect("the child wrote its pid");
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            let out = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", pid.trim()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().is_empty()
        });
        assert!(gone, "pid {} was never reaped", pid.trim());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// #s335: right before typing into a tmux pane, the agent must hold the pane's foreground on
    /// the pane's own terminal; a reading that fails types nothing.
    #[test]
    fn a_tmux_send_types_only_into_an_agent_holding_its_pane() {
        assert_eq!(pane_held_verdict("ttys022 S+\n", "/dev/ttys022\n"), Ok(()));
        assert_eq!(pane_held_verdict("pts/3 Sl+\n", "/dev/pts/3\n"), Ok(()));
        let refused = |ps: &str, tty: &str| pane_held_verdict(ps, tty).unwrap_err();
        // Suspended with Ctrl-Z, or in the background: the shell holds the pane.
        assert!(refused("ttys022 T\n", "/dev/ttys022\n").contains("suspended"));
        assert!(refused("ttys022 S\n", "/dev/ttys022\n").contains("suspended"));
        // A `claude` a pty wrapper started holds a terminal of its own (measured: ttys023).
        assert!(refused("ttys023 Ss+\n", "/dev/ttys022\n").contains("another terminal"));
        assert!(refused("?? S\n", "/dev/ttys022\n").contains("another terminal"));
        // Nothing read, nothing typed.
        assert!(refused("", "/dev/ttys022\n").contains("could not be read"));
        assert!(refused("ttys022 S+\n", "").contains("could not be read"));
    }

    /// A tmux send's target in a test: pane `%3` of the server `work`, process 700.
    fn tmux_target(agent: claude_replay_core::Agent, client_wait: bool) -> index::PaneTarget {
        index::PaneTarget {
            sid: "s".into(),
            pid: 700,
            agent,
            addr: index::PaneAddr::Tmux {
                sock: Some("work".into()),
                pane: "%3".into(),
            },
            client_wait,
            named: false,
            transcript: std::path::PathBuf::new(),
        }
    }

    /// What `tmux_before_typing` reads for pane `%3`: the process in the foreground on the pane's
    /// terminal, and `screen` as the pane shows it.
    fn pane_reads(screen: &str) -> impl Fn(&[&str]) -> String + '_ {
        move |args: &[&str]| match (args[0], args.contains(&"capture-pane")) {
            ("ps", _) => "ttys022 S+\n".into(),
            (_, true) => screen.to_string(),
            _ => "/dev/ttys022\n".into(),
        }
    }

    /// Claude's input box as a tmux pane shows it (`capture-pane -p -e`, measured on Claude Code
    /// 2.1.314): rules above and below, `❯` and a no-break space, an empty box's suggestion dim.
    fn claude_box(input: &str) -> String {
        let rule = "\u{2500}".repeat(40);
        format!("some output\n{rule}\n\u{1b}[39m\u{276f}\u{a0}{input}\n{rule}\n  \u{23f8} manual mode on\n")
    }

    /// #s336: a tmux send types nothing while the client waits on a dialog, whose first choice
    /// the Enter would take (measured: a permission prompt's "Yes" ran the command); nothing is
    /// even read. With no wait it goes on to the foreground (#s335) and screen (#s338) checks,
    /// here passing.
    #[test]
    fn a_tmux_send_holds_while_a_dialog_is_open() {
        let target = |client_wait| tmux_target(claude_replay_core::Agent::CLAUDE, client_wait);
        let held = tmux_before_typing(&target(true), |args| {
            panic!("read {args:?} with a dialog open")
        });
        assert_eq!(held, Err(DIALOG_OPEN.to_string()));
        let asked = std::cell::RefCell::new(Vec::new());
        let screen = claude_box("\u{1b}[2mTry \"refactor model.rs\"\u{1b}[0m");
        let reads = pane_reads(&screen);
        let sent = tmux_before_typing(&target(false), |args| {
            asked.borrow_mut().push(args.join(" "));
            reads(args)
        });
        assert_eq!(sent, Ok(()));
        assert_eq!(
            asked.into_inner(),
            [
                "ps -o tty=,stat= -p 700",
                "tmux -L work display-message -p -t %3 #{pane_tty}",
                "tmux -L work capture-pane -p -e -t %3"
            ]
        );
    }

    /// #s338: a tmux send types only into the agent's input, empty, as the pane's screen shows it.
    /// A dialog no record names replaces the input: a Codex approval (no record of it exists,
    /// measured on codex-cli 0.166.0, and the old send's paste and Enter approved the command),
    /// or a Claude dialog its record does not name. A draft the reader left would go with the
    /// prompt. The screens are hand-written in the measured shapes.
    #[test]
    fn a_tmux_send_types_only_into_an_empty_input_on_screen() {
        use claude_replay_core::Agent;
        let check = |agent, screen: &str| {
            tmux_before_typing(&tmux_target(agent, false), pane_reads(screen))
        };
        let dim = |text: &str| format!("\u{1b}[2m{text}\u{1b}[0m");
        // Claude: an empty box sends; a draft or a dialog in the box's place does not.
        assert_eq!(check(Agent::CLAUDE, &claude_box(&dim("Try \"x\""))), Ok(()));
        assert_eq!(
            check(Agent::CLAUDE, &claude_box("a draft I have not sent")),
            Err(INPUT_DRAFT.into())
        );
        let rule = "\u{2500}".repeat(40);
        let question = format!(
            "{rule}\n \u{2610} Fruit\nPick a fruit\n\u{276f} 1. Apple\n  2. Pear\n{rule}\n  4. Chat about this\nEnter to select \u{b7} \u{2191}/\u{2193} to navigate \u{b7} Esc to cancel\n"
        );
        assert_eq!(check(Agent::CLAUDE, &question), Err(INPUT_MISSING.into()));
        // Codex: the composer is the last line opening with `›`; its approval draws the chosen
        // option the same way.
        let composer = |input: &str| {
            format!(
                "\u{1b}[1;2m\u{203a} \u{1b}[0mearlier message\n\u{2022} Ran ls\n\u{1b}[1m\u{203a}\u{1b}[0m {input}\n  GPT medium \u{b7} ~/w/harbor\n  \u{2190} for agents \u{b7} ? for shortcuts\n"
            )
        };
        assert_eq!(
            check(Agent::CODEX, &composer(&dim("Ask Codex to do anything"))),
            Ok(())
        );
        assert_eq!(
            check(Agent::CODEX, &composer("a draft I have not sent")),
            Err(INPUT_DRAFT.into())
        );
        let approval = "\u{1b}[1;2m\u{203a} \u{1b}[0mRun touch x\n  Would you like to run the following command?\n  $ touch x\n\u{1b}[1;7m\u{203a} 1. Yes, proceed (y)\n  2. Yes, and don't ask again (p)\n  3. No, and tell Codex what to do differently (esc)\n  Press enter to confirm or esc to cancel\n";
        assert_eq!(check(Agent::CODEX, approval), Err(INPUT_MISSING.into()));
        // The review of 46d65d53: a prompt that opens with a numbered list is a draft once pasted,
        // not an option; an option is drawn reversed, or has the approval's footer below it.
        let numbered = composer("1. Fix the flaky test");
        assert_eq!(codex_input_line(&numbered), InputLine::Draft);
        assert_eq!(codex_input_line(approval), InputLine::Missing);
        let unreversed = approval.replace("\u{1b}[1;7m", "\u{1b}[1m");
        assert_eq!(codex_input_line(&unreversed), InputLine::Missing);
        let footless = approval.replace("  Press enter to confirm or esc to cancel\n", "");
        assert_eq!(codex_input_line(&footless), InputLine::Missing);
        // A Claude screen read as Codex's, or nothing read at all, has no input to type into.
        assert_eq!(
            check(Agent::CODEX, &claude_box(&dim("Try"))),
            Err(INPUT_MISSING.into())
        );
        assert_eq!(check(Agent::CLAUDE, ""), Err(INPUT_MISSING.into()));
    }

    /// #s338: after the paste, Enter goes only once the input shows a draft, read until it does
    /// (a capture mid-redraw may show no box); a dialog that took the paste holds the send with
    /// no Enter, and a paste that failed reads and presses nothing.
    #[test]
    fn a_tmux_send_presses_enter_only_once_the_input_shows_a_draft() {
        use std::cell::{Cell, RefCell};
        let step = std::time::Duration::from_millis(1);
        let run = |seen: &[InputLine], pasted: Result<()>| {
            let reads = RefCell::new(
                seen.iter()
                    .copied()
                    .collect::<std::collections::VecDeque<_>>(),
            );
            let entered = Cell::new(false);
            let outcome = paste_then_enter(
                || pasted,
                || reads.borrow_mut().pop_front().unwrap_or(InputLine::Missing),
                || {
                    entered.set(true);
                    Ok(())
                },
                step,
            );
            (outcome, entered.get())
        };
        let (outcome, entered) = run(
            &[InputLine::Empty, InputLine::Missing, InputLine::Draft],
            Ok(()),
        );
        assert!(outcome.is_ok() && entered, "a slow redraw, then the draft");
        let (outcome, entered) = run(&[InputLine::Missing], Ok(()));
        assert!(
            matches!(outcome, Err(HerdrSendError::Held(ref why)) if why == TYPED_NOT_SENT)
                && !entered,
            "a dialog took the paste"
        );
        let (outcome, entered) = run(&[InputLine::Empty], Ok(()));
        assert!(
            matches!(outcome, Err(HerdrSendError::Held(_))) && !entered,
            "nothing showed"
        );
        let (outcome, entered) = run(&[InputLine::Draft], Err(anyhow::anyhow!("no server")));
        assert!(
            matches!(outcome, Err(HerdrSendError::Failed(_))) && !entered,
            "the paste failed"
        );
    }

    /// #s339: a pane the reader scrolled back (copy mode) goes back to its agent before the send
    /// types, since there the Enter only leaves the mode (measured); a pane that stays in the mode,
    /// or cannot be read, holds. One outside a mode is left alone.
    #[test]
    fn a_tmux_send_leaves_copy_mode_before_typing() {
        use std::cell::{Cell, RefCell};
        let run = |modes: &[&str], quits: bool| {
            let modes = RefCell::new(
                modes
                    .iter()
                    .map(|m| m.to_string())
                    .collect::<std::collections::VecDeque<_>>(),
            );
            let asked = RefCell::new(Vec::new());
            let quit = Cell::new(false);
            let outcome = leave_pane_mode(
                Some("work"),
                "%3",
                |args| {
                    asked.borrow_mut().push(args.join(" "));
                    modes.borrow_mut().pop_front().unwrap_or_default()
                },
                || {
                    quit.set(true);
                    if quits {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!("unknown flag -q"))
                    }
                },
            );
            (outcome, quit.get(), asked.into_inner())
        };
        let (outcome, quit, asked) = run(&["0\n"], true);
        assert_eq!(
            (outcome, quit),
            (Ok(()), false),
            "not in a mode: left alone"
        );
        assert_eq!(
            asked,
            ["tmux -L work display-message -p -t %3 #{pane_in_mode}"]
        );
        let (outcome, quit, _) = run(&["1\n", "0\n"], true);
        assert_eq!(
            (outcome, quit),
            (Ok(()), true),
            "copy mode left, then typed"
        );
        // The review of 43344643: the value is a count, so a chooser over copy mode reads 2.
        let (outcome, quit, _) = run(&["2\n", "0\n"], true);
        assert_eq!(
            (outcome, quit),
            (Ok(()), true),
            "two modes left, then typed"
        );
        let (outcome, quit, _) = run(&["1\n", "1\n"], true);
        assert_eq!(
            (outcome, quit),
            (Err(PANE_IN_MODE.into()), true),
            "still in the mode"
        );
        let (outcome, _, _) = run(&["1\n"], false);
        assert_eq!(outcome, Err(PANE_IN_MODE.into()), "a tmux without -q");
        let (outcome, quit, _) = run(&[""], true);
        assert!(outcome.is_err() && !quit, "an unreadable pane");
    }

    /// #s819: a relay never takes a pane out of copy mode, where someone may be reading its
    /// scrollback: a pane in a mode holds, one that cannot be read holds, and only the mode is read.
    #[test]
    fn a_relay_leaves_a_pane_in_copy_mode_alone_and_waits() {
        use std::cell::RefCell;
        let run = |answer: &str| {
            let asked = RefCell::new(Vec::new());
            let outcome = stay_out_of_pane_mode(Some("work"), "%3", |args| {
                asked.borrow_mut().push(args.join(" "));
                answer.to_string()
            });
            (outcome, asked.into_inner())
        };
        let (outcome, asked) = run("0\n");
        assert_eq!(outcome, Ok(()));
        assert_eq!(
            asked,
            ["tmux -L work display-message -p -t %3 #{pane_in_mode}"],
            "nothing but the mode is asked"
        );
        assert_eq!(run("1\n").0, Err(PANE_IN_COPY_MODE.into()));
        assert_eq!(run("2\n").0, Err(PANE_IN_COPY_MODE.into()));
        assert!(run("").0.is_err(), "an unreadable pane");
    }

    /// #s819: each tmux send pastes from a buffer of its own, since a tmux buffer is the server's;
    /// and on every path that does not paste it, the buffer is deleted.
    #[test]
    fn each_tmux_send_has_its_own_buffer_and_drops_it_unpasted() {
        use std::cell::RefCell;
        let (a, b) = (send_buffer_name(), send_buffer_name());
        assert_ne!(a, b, "two sends, two buffers");
        let prefix = format!("agent-monitor-send-{}-", std::process::id());
        assert!(a.starts_with(&prefix) && b.starts_with(&prefix), "{a} {b}");
        let step = Duration::from_millis(1);
        // Each path: what ran, in order.
        let run = |load_ok: bool, first_ok: bool, paste_ok: bool, shows: InputLine| {
            let log = RefCell::new(Vec::<&str>::new());
            let first = || {
                log.borrow_mut().push("first");
                if first_ok {
                    Ok(())
                } else {
                    Err("the ledger says no".to_string())
                }
            };
            let outcome = through_own_buffer(
                || {
                    log.borrow_mut().push("load");
                    if load_ok {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!("load-buffer failed"))
                    }
                },
                &first,
                || {
                    log.borrow_mut().push("paste");
                    if paste_ok {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!("paste-buffer failed"))
                    }
                },
                || shows,
                || {
                    log.borrow_mut().push("enter");
                    Ok(())
                },
                || log.borrow_mut().push("delete"),
                step,
            );
            (outcome, log.into_inner())
        };
        let (outcome, log) = run(true, true, true, InputLine::Draft);
        assert!(outcome.is_ok());
        assert_eq!(log, ["load", "first", "paste", "enter"], "pasted with -d");
        let (outcome, log) = run(false, true, true, InputLine::Draft);
        assert!(matches!(outcome, Err(HerdrSendError::Failed(_))));
        assert_eq!(log, ["load", "delete"]);
        let (outcome, log) = run(true, false, true, InputLine::Draft);
        assert!(
            matches!(outcome, Err(HerdrSendError::Held(ref why)) if why == "the ledger says no")
        );
        assert_eq!(log, ["load", "first", "delete"], "a hold drops the buffer");
        let (outcome, log) = run(true, true, false, InputLine::Draft);
        assert!(matches!(outcome, Err(HerdrSendError::Failed(_))));
        assert_eq!(log, ["load", "first", "paste", "delete"]);
        let (outcome, log) = run(true, true, true, InputLine::Empty);
        assert!(matches!(outcome, Err(HerdrSendError::Held(_))));
        assert_eq!(log, ["load", "first", "paste"], "pasted, so -d took it");
    }

    /// #s247: a helper the agent leaves behind holding stderr open must not hold the reply: the
    /// failure is answered after a short grace with what was written before the exit.
    #[test]
    fn a_failed_resume_does_not_wait_for_a_helper_holding_its_stderr() {
        let started = Instant::now();
        let why = watch_resume(
            sh("sleep 3 & echo 'No conversation found' >&2; exit 2"),
            "s",
            Duration::from_secs(3),
        )
        .unwrap_err()
        .to_string();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert!(why.contains("No conversation found"), "{why}");
    }

    /// #s247: what of stderr reaches the page is one line, its end kept.
    #[test]
    fn a_failed_resumes_error_tail_is_one_short_line() {
        assert_eq!(
            error_tail(b"\n  first\n\n\x1b[1msecond\x1b[0m  \n"),
            "first second"
        );
        let long = "x".repeat(RESUME_ERROR_TAIL * 2) + " the end";
        let tail = error_tail(long.as_bytes());
        assert!(
            tail.ends_with(" the end") && tail.starts_with('…'),
            "{tail}"
        );
        assert!(tail.len() <= RESUME_ERROR_TAIL + '…'.len_utf8());
    }

    /// #s1452: the tail started wherever its length put it, so a secret whose beginning was cut off
    /// had no shape left, and a client whose secrets are masked read the rest of it. No piece is
    /// left at any place of the cut, a private key's lines included; words with no secret among
    /// them are kept to the byte.
    #[test]
    fn a_failed_resumes_error_tail_starts_inside_no_secret() {
        let fill = "Zq7";
        let of = |n: usize| fill.repeat(n / 3 + 1)[..n].to_string();
        // Put together here, so that this file holds no secret's shape whole.
        let line = |end: &str| format!("-----{end} RSA {} KEY-----", "PRIVATE");
        let key = (0..6).map(|_| of(64)).collect::<Vec<_>>().join("\n");
        let secrets = [
            format!("{}{}", ["sk", "ant", "api03-"].join("-"), of(60)),
            format!("ghp_{}", of(36)),
            format!("eyJ{}.eyJ{}.{}", of(30), of(60), of(43)),
            format!("Authorization: Bearer {}", of(48)),
            format!("https://tern:{}@skua.example/r.git", of(24)),
            format!("{}\n{key}\n{}", line("BEGIN"), line("END")),
        ];
        let words = "the wren sings at dawn ".repeat(40);
        let mut leaks = Vec::new();
        for secret in &secrets {
            for after in 0..RESUME_ERROR_TAIL + 30 {
                let raw = format!("{words}\n{secret} {}", &words[..after]);
                let tail = error_tail(raw.as_bytes());
                assert!(tail.len() <= RESUME_ERROR_TAIL + '…'.len_utf8());
                let end = words[..after].trim();
                let end = &end[end.len().saturating_sub(RESUME_ERROR_TAIL - 20)..];
                assert!(tail.ends_with(end), "what comes after it is kept: {tail}");
                let mut reply = json!({ "error": tail }).to_string().into_bytes();
                claude_replay_html::html_export::mask::mask_body("application/json", &mut reply);
                let reply = String::from_utf8(reply).unwrap();
                if (0..3).any(|i| reply.contains(&fill.repeat(3)[i..i + 4])) {
                    leaks.push(format!("{after} after it: {reply}"));
                }
            }
        }
        // The colours an agent writes count for nothing in the tail, and pushed a secret's
        // beginning out of what is kept of the output.
        let bright = "\u{1b}[38;5;214m\u{1b}[0m".repeat(120);
        let why = watch_resume(
            sh(&format!(
                "printf '%s' '{} {bright}' >&2; exit 2",
                secrets[0]
            )),
            "s",
            Duration::from_secs(3),
        );
        let why = why.unwrap_err().to_string();
        if !why.ends_with(&secrets[0]) {
            leaks.push(format!("behind colours: {why}"));
        }
        assert!(
            leaks.is_empty(),
            "{} leaks, first: {}",
            leaks.len(),
            leaks[0]
        );
        for n in [RESUME_ERROR_TAIL + 1, words.len() - 1] {
            let said = &words[..n];
            let kept = said.trim_end();
            let whole = format!("…{}", &kept[kept.len() - RESUME_ERROR_TAIL..]);
            assert_eq!(
                error_tail(said.as_bytes()),
                whole,
                "words are cut as before"
            );
        }
    }

    fn dialog_fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/dialogs")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn blocked() -> String {
        format!(r#"{{"agent_status":"blocked","agent_session":{{"value":"{SID}"}}}}"#)
    }

    impl HerdrWorld {
        fn answer(&self, fingerprint: &str, answer: dialog::Answer) -> Result<(), HerdrSendError> {
            let read = |args: &[&str]| {
                self.ps.borrow_mut().push(args.join(" "));
                self.stat.borrow().clone()
            };
            herdr_answer_with(
                self.fake.as_os_str(),
                self.socket.to_str(),
                "w1:p2",
                SID,
                PID,
                false,
                None,
                fingerprint,
                &answer,
                &read,
            )
        }
        fn shown(&self) -> Option<dialog::Dialog> {
            match herdr_dialog(self.fake.as_os_str(), &self.socket, "w1:p2", SID, false) {
                Ok(Shown::Dialog(d)) => Some(d),
                Ok(_) => None,
                Err(_) => panic!("the pane could not be read"),
            }
        }
    }

    fn typed(lines: &[String]) -> Vec<String> {
        lines
            .iter()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l.trim()).unwrap();
                assert_eq!(v["method"], "pane.send_text");
                assert_eq!(v["params"]["pane_id"], "w1:p2");
                v["params"]["text"].as_str().unwrap().to_string()
            })
            .collect()
    }

    /// #s298: a permission prompt read off the pane once herdr names this session and says it is
    /// blocked; Yes is its digit over the socket and nothing else — no Enter, ever, after a digit.
    #[test]
    fn a_permission_is_answered_by_its_digit_alone() {
        let w = HerdrWorld::new("ap");
        w.set(&blocked(), &dialog_fixture("permission-bash.txt"));
        let d = w.shown().expect("the dialog");
        assert_eq!(d.kind, dialog::Kind::Permission);
        let server = w.serve((blocked(), screen("\u{276f}\u{a0}")));
        assert!(w
            .answer(&d.fingerprint(), dialog::Answer::Choice(1))
            .is_ok());
        assert_eq!(typed(&[server.join().unwrap()]), ["1"]);
        let calls = w.calls();
        assert!(
            !calls.contains("send-keys"),
            "no key but the digit: {calls}"
        );
        assert!(
            calls
                .lines()
                .all(|l| l.starts_with(&format!("{} ", w.socket.display()))),
            "{calls}"
        );
    }

    /// #s298: an answer to a dialog that is not the one shown, a choice not offered, another
    /// session in the pane, or no dialog open types nothing and says why.
    #[test]
    fn an_answer_that_does_not_fit_the_pane_types_nothing() {
        let w = HerdrWorld::new("aq");
        w.set(&blocked(), &dialog_fixture("permission-bash.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let held = |r: Result<(), HerdrSendError>, says: &str| match r {
            Err(HerdrSendError::Held(why)) => assert!(why.contains(says), "{why}"),
            Err(HerdrSendError::Failed(e)) => panic!("failed, not held: {e:#}"),
            Ok(()) => panic!("answered"),
        };
        held(
            w.answer("0000000000000000", dialog::Answer::Choice(1)),
            "changed",
        );
        held(w.answer(&fp, dialog::Answer::Choice(2)), "not offered");
        held(
            w.answer(&fp, dialog::Answer::Text("no".into())),
            "no written answer",
        );
        w.set(
            r#"{"agent_status":"blocked","agent_session":{"value":"another"}}"#,
            &dialog_fixture("permission-bash.txt"),
        );
        held(w.answer(&fp, dialog::Answer::Choice(1)), "another session");
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        w.set(&idle, &dialog_fixture("permission-bash.txt"));
        held(w.answer(&fp, dialog::Answer::Choice(1)), "no dialog");
        w.set(&blocked(), &dialog_fixture("no-dialog.txt"));
        held(w.answer(&fp, dialog::Answer::Choice(1)), "no dialog");
        w.assert_nothing_connected("every answer was refused, so nothing reached the socket");
    }

    /// #s298: a written answer picks its choice, waits for the field, types the text, waits to see
    /// it in the choice, and only then presses Enter, once.
    #[test]
    fn a_written_answer_is_seen_in_its_choice_before_enter() {
        let w = HerdrWorld::new("at");
        w.set(
            &blocked(),
            &dialog_fixture("question-free-chosen.txt")
                .replace("\u{276f} 3.", "  3.")
                .replacen("  1. Spring", "\u{276f} 1. Spring", 1),
        );
        let fp = w.shown().expect("the dialog").fingerprint();
        let server = w.serve_each(vec![
            (blocked(), dialog_fixture("question-free-chosen.txt")),
            (blocked(), dialog_fixture("question-free-typed.txt")),
        ]);
        std::fs::write(
            w.screen.with_extension("txt.keys"),
            screen("\u{276f}\u{a0}"),
        )
        .unwrap();
        assert!(w
            .answer(&fp, dialog::Answer::Text("Petrel watch".into()))
            .is_ok());
        assert_eq!(typed(&server.join().unwrap()), ["3", "Petrel watch"]);
        assert_eq!(w.calls().matches("pane send-keys w1:p2 enter").count(), 1);
    }

    /// #s298: a written answer the pane never shows is not submitted.
    #[test]
    fn a_written_answer_the_pane_does_not_show_is_not_sent() {
        let w = HerdrWorld::new("au");
        w.set(&blocked(), &dialog_fixture("question-free-chosen.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let server = w.serve_each(vec![
            (blocked(), dialog_fixture("question-free-chosen.txt")),
            (blocked(), dialog_fixture("question-free-chosen.txt")),
        ]);
        let r = w.answer(&fp, dialog::Answer::Text("Petrel watch".into()));
        assert!(matches!(r, Err(HerdrSendError::Held(ref why)) if why.contains("part-way")));
        server.join().unwrap();
        assert!(!w.calls().contains("send-keys"), "no Enter: {}", w.calls());
    }

    /// #s298: ticks: only what differs is toggled, the ticks are seen to have taken, then Tab.
    #[test]
    fn ticks_are_toggled_seen_and_then_tabbed_past() {
        let w = HerdrWorld::new("am");
        w.set(&blocked(), &dialog_fixture("question-multi.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let one =
            dialog_fixture("question-multi.txt").replacen("[ ] Plot A", "[\u{2714}] Plot A", 1);
        let server = w.serve_each(vec![
            (blocked(), one),
            (blocked(), dialog_fixture("question-multi-toggled.txt")),
        ]);
        std::fs::write(
            w.screen.with_extension("txt.keys"),
            dialog_fixture("question-second-tab.txt"),
        )
        .unwrap();
        assert!(w.answer(&fp, dialog::Answer::Choices(vec![3, 1])).is_ok());
        assert_eq!(typed(&server.join().unwrap()), ["1", "3"]);
        let calls = w.calls();
        assert_eq!(
            calls.matches("pane send-keys w1:p2 tab").count(),
            1,
            "{calls}"
        );
        assert!(!calls.contains("enter"), "{calls}");
    }

    /// #s904: 2.1.339's ticks are toggled, seen, then Tab moves the cursor to their Submit row,
    /// and the one Enter goes only once the pane shows it there, the ticks as asked.
    #[test]
    fn a_2_1_339_tick_question_is_submitted_from_its_submit_row() {
        let w = HerdrWorld::new("sa");
        let start = dialog_fixture("question-339-multi.txt");
        w.set(&blocked(), &start);
        let fp = w.shown().unwrap().fingerprint();
        let one = start.replacen("[ ] Plot A", "[\u{2714}] Plot A", 1);
        let server = w.serve_each(vec![(blocked(), one)]);
        let keys = |key: &str, text: &str| {
            std::fs::write(w.screen.with_extension(format!("txt.keys.{key}")), text).unwrap()
        };
        keys("tab", &dialog_fixture("question-339-multi-on-submit.txt"));
        keys("enter", &screen("\u{276f}\u{a0}"));
        let answered = w.answer(&fp, dialog::Answer::Choices(vec![1, 2]));
        assert!(answered.is_ok(), "{}", shown(&answered));
        assert_eq!(typed(&server.join().unwrap()), ["1"]);
        let calls = w.calls();
        let tab = calls.find("pane send-keys w1:p2 tab").expect(&calls);
        let enter = calls.find("pane send-keys w1:p2 enter").expect(&calls);
        assert!(tab < enter, "{calls}");
        assert_eq!(calls.matches("send-keys").count(), 2, "{calls}");
    }

    /// #s904: an Enter on a choice flips its tick, so where the pane never shows the cursor on
    /// Submit (Tab left it on a choice, or a choice still holds it) no Enter goes out, and the
    /// send says the ticks were left unsent.
    #[test]
    fn a_2_1_339_tick_question_whose_cursor_never_reaches_submit_gets_no_enter() {
        let start = dialog_fixture("question-339-multi.txt");
        let one = start.replacen("[ ] Plot A", "[\u{2714}] Plot A", 1);
        let on_submit = dialog_fixture("question-339-multi-on-submit.txt");
        let both_pointed = on_submit.replace(
            "    1. [\u{2714}] Plot A",
            "  \u{276f} 1. [\u{2714}] Plot A",
        );
        // Each half of the wait on its own (#s904 review): no cursor on Submit and none on a
        // choice; the cursor on Submit but the ticks no longer as asked.
        let unpointed = on_submit.replace("  \u{276f}    Submit", "       Submit");
        let other_ticks = on_submit.replace("[\u{2714}] Plot B", "[ ] Plot B");
        for after_tab in [one.clone(), both_pointed, unpointed, other_ticks] {
            let w = HerdrWorld::new("sb");
            w.set(&blocked(), &start);
            let fp = w.shown().unwrap().fingerprint();
            let server = w.serve_each(vec![(blocked(), one.clone())]);
            std::fs::write(w.screen.with_extension("txt.keys.tab"), &after_tab).unwrap();
            std::fs::write(
                w.screen.with_extension("txt.keys.enter"),
                screen("\u{276f}\u{a0}"),
            )
            .unwrap();
            let held = w.answer(&fp, dialog::Answer::Choices(vec![1, 2]));
            assert!(
                matches!(held, Err(HerdrSendError::Held(ref why)) if why.contains("part-way") && why.contains("Submit")),
                "{}",
                shown(&held)
            );
            server.join().unwrap();
            let calls = w.calls();
            assert_eq!(
                calls.matches("pane send-keys w1:p2 tab").count(),
                1,
                "{calls}"
            );
            assert!(!calls.contains("enter"), "{calls}");
        }
    }

    /// #s880: a client suspended with Ctrl-Z leaves its last frame drawn, the dialog included, and
    /// herdr's word stays as it was, so the dialog reads as open and unchanged; only `ps` says the
    /// shell holds the pane. So the answer reads the process right before its first key, after
    /// every screen read before it, and a stopped or backgrounded agent, or a state it cannot
    /// read, gets no key: not a permission's digit, nor the Tab after ticks already as asked
    /// (whose first key comes after the ticks were read off the screen). In the foreground the
    /// same Tab goes out, the process read once.
    #[test]
    fn a_herdr_answer_holds_when_its_agent_left_the_foreground() {
        let multi = dialog_fixture("question-multi-toggled.txt");
        for (stat, why) in [
            ("T", "suspended or in the background"),
            ("T+", "suspended or in the background"),
            ("S", "suspended or in the background"),
            ("", "could not be read"),
        ] {
            for (fixture, answer) in [
                ("permission-bash.txt", dialog::Answer::Choice(1)),
                (
                    "question-multi-toggled.txt",
                    dialog::Answer::Choices(vec![1, 3]),
                ),
            ] {
                let w = HerdrWorld::new("fa");
                w.set(&blocked(), &dialog_fixture(fixture));
                let fp = w.shown().expect(fixture).fingerprint();
                *w.stat.borrow_mut() = stat.into();
                let server = w.serve((blocked(), screen("\u{276f}\u{a0}")));
                let held = w.answer(&fp, answer);
                // The stand-in server waits for a connection: give it an empty one if the answer
                // made none, then read what it was sent.
                let _ = std::os::unix::net::UnixStream::connect(&w.socket);
                let request = server.join().unwrap_or_default();
                assert!(
                    matches!(held, Err(HerdrSendError::Held(ref r)) if r.contains(why)),
                    "{stat:?} {fixture}: {}",
                    shown(&held)
                );
                assert!(request.is_empty(), "{stat:?} {fixture}: typed {request}");
                let calls = w.calls();
                assert!(!calls.contains("send-keys"), "{stat:?} {fixture}: {calls}");
                assert_eq!(*w.ps.borrow(), ["ps -o stat= -p 700"], "{stat:?} {fixture}");
            }
        }

        // In the foreground the ticks already as asked are tabbed past: the read is no wall.
        let w = HerdrWorld::new("fb");
        w.set(&blocked(), &multi);
        let fp = w.shown().unwrap().fingerprint();
        std::fs::write(
            w.screen.with_extension("txt.keys"),
            dialog_fixture("question-second-tab.txt"),
        )
        .unwrap();
        let answered = w.answer(&fp, dialog::Answer::Choices(vec![1, 3]));
        assert!(answered.is_ok(), "{}", shown(&answered));
        let calls = w.calls();
        assert_eq!(
            calls.matches("pane send-keys w1:p2 tab").count(),
            1,
            "{calls}"
        );
        assert_eq!(*w.ps.borrow(), ["ps -o stat= -p 700"]);
        w.assert_nothing_connected("a Tab alone types nothing over the socket");
    }

    /// #s298: a plan's text is read only from the plans of a client home whose `sessions/` records
    /// this session, by the file's name alone, and only a plain file there.
    #[test]
    fn a_plan_is_read_only_from_the_sessions_own_client_home() {
        let root = std::env::temp_dir().join(format!("cm-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("claude");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::create_dir_all(home.join("plans")).unwrap();
        std::fs::write(
            home.join("sessions/4242.json"),
            format!(r#"{{"pid":4242,"sessionId":"{SID}"}}"#),
        )
        .unwrap();
        std::fs::write(home.join("plans/tally.md"), "# Tally the nests\n").unwrap();
        std::fs::write(root.join("elsewhere.md"), "someone else's").unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere.md"), home.join("plans/linked.md"))
            .unwrap();
        let at = |name: &str| plan_text(SID, &format!("{}/plans/{name}", home.display()), None);
        assert_eq!(at("tally.md").as_deref(), Some("# Tally the nests\n"));
        assert_eq!(at("linked.md"), None, "a link out of the plans");
        assert_eq!(at("../elsewhere.md"), None, "a name, not a path");
        assert_eq!(at("missing.md"), None);
        assert_eq!(
            plan_text(
                "another-session",
                &format!("{}/plans/tally.md", home.display()),
                None
            ),
            None,
            "a home that does not record this session"
        );
        assert_eq!(
            plan_text(SID, &format!("{}/notes/tally.md", home.display()), None),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s904: a path 2.1.339 shortened with `…` is read only from the session's own home, the
    /// folder above the projects store that holds its transcript, by the whole name, and only where
    /// the path shown is that home's `plans/<name>` with pieces left out. Without the transcript,
    /// or with a cut name, no file is read.
    #[test]
    fn a_shortened_plan_path_is_read_only_from_the_sessions_own_home() {
        let root = std::env::temp_dir().join(format!("cm-plan-short-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("survey-config");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::create_dir_all(home.join("plans")).unwrap();
        std::fs::write(
            home.join("sessions/4242.json"),
            format!(r#"{{"pid":4242,"sessionId":"{SID}"}}"#),
        )
        .unwrap();
        std::fs::write(home.join("plans/tally.md"), "# Tally the nests\n").unwrap();
        std::fs::write(root.join("elsewhere.md"), "someone else's").unwrap();
        std::os::unix::fs::symlink(root.join("elsewhere.md"), home.join("plans/linked.md"))
            .unwrap();
        let transcript = home.join(format!("projects/-code-petrel/{SID}.jsonl"));
        let r = root.display().to_string();
        let read = |shown: &str| plan_text(SID, shown, Some(&transcript));

        for shown in [
            format!("{r}/survey-config/\u{2026}/tally.md"),
            format!("{r}/survey-c\u{2026}/tally.md"),
            format!("{r}/\u{2026}/\u{2026}/tally.md"),
            "\u{2026}/tally.md".to_string(),
        ] {
            assert_eq!(
                read(&shown).as_deref(),
                Some("# Tally the nests\n"),
                "{shown}"
            );
        }
        for (shown, why) in [
            ("\u{2026}lly.md".to_string(), "a cut name"),
            (
                format!("{r}/survey-config/\u{2026}lly.md"),
                "a cut name after a folder",
            ),
            ("/elsewhere/\u{2026}/tally.md".to_string(), "another folder"),
            (
                format!("{r}/survey-config/\u{2026}/notes/tally.md"),
                "not the plans",
            ),
            (
                format!("{r}/survey-config/plans/\u{2026}/tally.md"),
                "a folder more",
            ),
            ("\u{2026}/linked.md".to_string(), "a link out of the plans"),
            ("\u{2026}/missing.md".to_string(), "no such plan"),
        ] {
            assert_eq!(read(&shown), None, "{why}: {shown}");
        }
        assert_eq!(
            plan_text(SID, "\u{2026}/tally.md", None),
            None,
            "no transcript"
        );
        let other = home.join("projects/-code-petrel/another-session.jsonl");
        assert_eq!(
            plan_text(SID, "\u{2026}/tally.md", Some(&other)),
            None,
            "another session's transcript"
        );
        std::fs::write(
            home.join("sessions/4242.json"),
            r#"{"pid":4242,"sessionId":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            read("\u{2026}/tally.md"),
            None,
            "a home that does not record this session"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s904: what `…` may stand for.
    #[test]
    fn a_shortened_path_is_its_whole_with_pieces_left_out() {
        let full = "~/code/petrel/cfg/plans/tally.md";
        for shown in [
            full,
            "~/code/petrel/cfg/\u{2026}/tally.md",
            "~/\u{2026}/cfg/\u{2026}/tally.md",
            "~/code/petrel/c\u{2026}/tally.md",
            "\u{2026}y.md",
        ] {
            assert!(elides(shown, full), "{shown}");
        }
        for shown in [
            "~/code/petrel/cfg/plans/tally2.md",
            "~/code/\u{2026}/other/\u{2026}/tally.md",
            "~/code/petrel/cfg/plans/tally.md\u{2026}x",
            // The pieces may not overlap: both ends claim the same "/plans/".
            "~/code/petrel/cfg/plans/\u{2026}/plans/tally.md",
        ] {
            assert!(!elides(shown, full), "{shown}");
        }
        assert!(
            !elides("ab\u{2026}bc", "abc"),
            "the start and the end overlap"
        );
    }

    /// #s298's review: one answer at a time per pane.
    #[test]
    fn a_pane_takes_one_answer_at_a_time() {
        let first = Answering::claim("w9:p9").expect("free");
        assert!(
            Answering::claim("w9:p9").is_none(),
            "busy while the first is typed"
        );
        assert!(
            Answering::claim("w9:p8").is_some(),
            "another pane is not held"
        );
        drop(first);
        assert!(Answering::claim("w9:p9").is_some(), "free again");
    }

    /// #s298's review: a digit typed while the dialog stays the same did not take: held, and said.
    #[test]
    fn an_answer_the_dialog_did_not_take_is_held() {
        let w = HerdrWorld::new("an");
        w.set(&blocked(), &dialog_fixture("permission-bash.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let server = w.serve((blocked(), dialog_fixture("permission-bash.txt")));
        let r = w.answer(&fp, dialog::Answer::Choice(1));
        assert!(matches!(r, Err(HerdrSendError::Held(ref why)) if why.contains("still showing")));
        server.join().unwrap();
    }

    /// #s298's second review: a dialog that closed in the moment before the key leaves it in the
    /// input box; the answer says so rather than that it went.
    #[test]
    fn a_key_left_in_the_input_box_is_said() {
        let w = HerdrWorld::new("ad");
        w.set(&blocked(), &dialog_fixture("permission-bash.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let idle = format!(r#"{{"agent_status":"idle","agent_session":{{"value":"{SID}"}}}}"#);
        let server = w.serve((idle, screen("\u{276f}\u{a0}1")));
        let r = w.answer(&fp, dialog::Answer::Choice(1));
        assert!(
            matches!(r, Err(HerdrSendError::Held(ref why)) if why.contains("in the session's input"))
        );
        server.join().unwrap();
    }

    /// #s298's second review: a permission just like the one answered, standing in its place, is
    /// the answer taken, not refused.
    #[test]
    fn a_dialog_just_like_the_answered_one_is_the_answer_taken() {
        let w = HerdrWorld::new("al");
        w.set(&blocked(), &dialog_fixture("permission-bash.txt"));
        let fp = w.shown().unwrap().fingerprint();
        let next = dialog_fixture("permission-bash.txt").replacen(
            "Count the petrel nests",
            "Count the petrel nests again",
            1,
        );
        let server = w.serve((blocked(), next));
        assert!(w.answer(&fp, dialog::Answer::Choice(1)).is_ok());
        server.join().unwrap();
    }
}
