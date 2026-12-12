//! Synthetic transport/process fixtures only; never invoke an installed Codex.
use super::*;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::Path;

struct RestartScratch(PathBuf);
impl std::ops::Deref for RestartScratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}
impl Drop for RestartScratch {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Remove restart fixture {}: {error}", self.0.display());
            }
        }
    }
}

/// A restart test killed outright never drops its scratch, which can hold a copy of the test binary
/// (#s1012). So the first fixture in a test process removes every `cr-restart-<pid>-…` folder of
/// this user's whose test process is gone. A pid that still runs keeps its folder, whoever runs it:
/// this process, a parallel test binary, or another process that took the number.
fn sweep_dead_restart_scratch(parent: &Path) {
    use std::os::unix::fs::MetadataExt;
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix("cr-restart-"))
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        if pid <= 0 || pid_runs(pid) {
            continue;
        }
        let path = entry.path();
        // Only a real folder of this user's: never a link, never another account's.
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() && metadata.uid() == unsafe { libc::geteuid() } => {}
            _ => continue,
        }
        if let Err(error) = std::fs::remove_dir_all(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "Remove a dead test's restart fixture {}: {error}",
                    path.display()
                );
            }
        }
    }
}

/// Whether a process with this pid runs: `kill(pid, 0)` fails with ESRCH only for one that is gone
/// (EPERM is one that runs as another user).
fn pid_runs(pid: libc::pid_t) -> bool {
    let sent = unsafe { libc::kill(pid, 0) };
    sent == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

// Use a short, private path: workspace scratch paths can exceed sockaddr_un.sun_path.
fn restart_fixture() -> (RestartScratch, Arc<NativeRuntime>) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| sweep_dead_restart_scratch(Path::new("/tmp")));
    let root = PathBuf::from("/tmp").join(format!(
        "cr-restart-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let runtime = NativeRuntime::new(RuntimeConfig {
        gateway: Config {
            endpoint: format!("unix://{}", root.join("rpc.sock").display()),
            allowed_roots: vec![root.clone()],
            state_path: root.join("receipts.sqlite3"),
        },
        binary: root.join("native-fixture"),
        home: root.join("codex-home"),
        log_path: root.join("native.log"),
    })
    .unwrap();
    (RestartScratch(root), runtime)
}

#[test]
fn a_dead_tests_restart_scratch_is_swept_and_a_live_ones_kept() {
    let parent = std::env::temp_dir().join(format!(
        "cr-restart-sweep-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let outside = parent.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("kept"), b"synthetic").unwrap();
    let dead = {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    };
    let folder = |name: String| {
        let path = parent.join(name);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("copied-test-binary"), b"synthetic").unwrap();
        path
    };
    let of_the_dead = folder(format!("cr-restart-{dead}-1-0"));
    let of_this_test = folder(format!("cr-restart-{}-1-0", std::process::id()));
    let not_a_pid = folder("cr-restart-x-1-0".into());
    let link = parent.join(format!("cr-restart-{dead}-2-0"));
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    sweep_dead_restart_scratch(&parent);
    assert!(!of_the_dead.exists(), "a dead test's scratch is removed");
    assert!(of_this_test.exists(), "a running test's scratch is kept");
    assert!(not_a_pid.exists(), "a folder that names no pid is kept");
    assert!(
        std::fs::symlink_metadata(&link).is_ok() && outside.join("kept").exists(),
        "a link is never followed or removed"
    );
    std::fs::remove_dir_all(&parent).unwrap();
}

#[test]
fn restart_scratch_is_removed_when_a_test_unwinds() {
    let (root, runtime) = restart_fixture();
    let path = root.0.clone();
    std::fs::write(root.join("copied-test-binary"), b"synthetic fixture").unwrap();
    let failed = std::panic::catch_unwind(move || {
        let _scratch = root;
        let _runtime = runtime;
        panic!("synthetic restart assertion failure");
    });
    assert!(failed.is_err());
    assert!(
        !path.exists(),
        "failed tests must remove copied executables"
    );
}

#[test]
fn fixture_server() {
    let Ok(endpoint) = std::env::var("NATIVE_RESTART_FIXTURE_ENDPOINT") else {
        return;
    };
    match Endpoint::parse(&endpoint).unwrap() {
        Endpoint::PrivateUnix(path) => {
            let listener = UnixListener::bind(&path).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                stream.set_nonblocking(false).unwrap();
                serve_fixture(crate::transport::NativeStream::Unix(stream), None);
            }
        }
        Endpoint::AuthenticatedWebSocket(endpoint) => {
            let token =
                std::fs::read_to_string(std::env::var("NATIVE_RESTART_FIXTURE_TOKEN").unwrap())
                    .unwrap();
            let listener =
                std::net::TcpListener::bind(endpoint.trim_start_matches("ws://")).unwrap();
            if let Ok(path) = std::env::var("NATIVE_RESTART_FIXTURE_READY") {
                // Publish only after this child holds its kernel-selected port.
                let path = PathBuf::from(path);
                let temporary = path.with_extension("tmp");
                std::fs::write(
                    &temporary,
                    format!("ws://{}", listener.local_addr().unwrap()),
                )
                .unwrap();
                std::fs::rename(temporary, path).unwrap();
            }
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                stream.set_nonblocking(false).unwrap();
                serve_fixture(
                    crate::transport::NativeStream::Tcp(stream),
                    Some(token.clone()),
                );
            }
        }
    }
}

fn serve_fixture(stream: crate::transport::NativeStream, token: Option<String>) {
    std::thread::spawn(move || {
        stream
            .set_read_timeout(Some(crate::transport::PEER_READ_TIMEOUT))
            .unwrap();
        #[allow(clippy::result_large_err)] // tungstenite fixes the callback error type.
        let socket = tungstenite::accept_hdr(
            stream,
            |request: &tungstenite::handshake::server::Request, response| {
                if token.as_ref().is_some_and(|token| {
                    request
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        != Some(format!("Bearer {token}").as_str())
                }) {
                    return Err(tungstenite::http::Response::builder()
                        .status(401)
                        .body(None)
                        .unwrap());
                }
                Ok(response)
            },
        );
        let Ok(mut socket) = socket else {
            return;
        };
        while let Ok(message) = socket.read() {
            let tungstenite::Message::Text(text) = message else {
                continue;
            };
            let request: Value = serde_json::from_str(&text).unwrap();
            if let Some(id) = request.get("id") {
                let result = if request["method"] == "initialize" {
                    json!({"userAgent":"synthetic-fixture"})
                } else {
                    json!({"data":[],"nextCursor":null})
                };
                if socket
                    .send(tungstenite::Message::Text(
                        json!({"id":id,"result":result}).to_string().into(),
                    ))
                    .is_err()
                {
                    break;
                }
            }
        }
    });
}

struct Reap(Option<u32>);
impl Reap {
    fn assert_exited(&mut self) {
        let pid = self.0.unwrap() as i32;
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let mut status = 0;
            let reaped = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            if reaped == pid {
                self.0 = None;
                return;
            }
            assert_eq!(
                reaped,
                0,
                "wait for fixture {pid}: {}",
                std::io::Error::last_os_error()
            );
            assert!(
                Instant::now() < deadline,
                "fixture {pid} survived explicit stop"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Reap {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // This test's unreaped child, never a discovered/shared process.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
                libc::waitpid(pid as i32, std::ptr::null_mut(), 0);
            }
        }
    }
}
fn copy_runtime(runtime: &NativeRuntime) -> Arc<NativeRuntime> {
    NativeRuntime::new(RuntimeConfig {
        gateway: Config {
            endpoint: runtime.config.gateway.endpoint.clone(),
            allowed_roots: runtime.config.gateway.allowed_roots.clone(),
            state_path: runtime.config.gateway.state_path.clone(),
        },
        binary: runtime.config.binary.clone(),
        home: runtime.config.home.clone(),
        log_path: runtime.config.log_path.clone(),
    })
    .unwrap()
}

/// The answer a forced turn-off gives when native work moved while it looked (`disconnect_inner`).
const SETTLE_BUSY: &str = "Native work changed or a request is running; retry after it settles.";

/// A forced turn-off right after an activation, retried as a person told to "retry after it
/// settles" would (#s757). Only `force_deactivate` goes through the gateway's busy fence (a plain
/// `deactivate` closes without it). The activation hands the connection to a worker that publishes
/// Connected on its own clock (measured: in 116 of 150 runs it had not yet when the turn-off
/// began). A publish that lands between the fence's two reads moves the event sequence, and the
/// fence answers Busy, as it should. Any other answer is returned at once.
fn settled(
    turn_off: impl Fn() -> std::result::Result<Value, crate::DisconnectError>,
) -> std::result::Result<Value, crate::DisconnectError> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        match turn_off() {
            Err(crate::DisconnectError::Busy(message))
                if message == SETTLE_BUSY && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            other => return other,
        }
    }
}

#[test]
fn a_turn_off_is_retried_only_while_it_says_to_retry_after_it_settles() {
    assert!(
        include_str!("../lib.rs").contains(&format!("\"{SETTLE_BUSY}\"")),
        "the helper retries the fence's own words"
    );
    let tries = std::cell::Cell::new(0);
    let busy = || crate::DisconnectError::Busy(SETTLE_BUSY.into());
    let answer = settled(|| {
        tries.set(tries.get() + 1);
        if tries.get() < 3 {
            Err(busy())
        } else {
            Ok(json!({"ok": true}))
        }
    });
    assert_eq!(answer.unwrap()["ok"], true);
    assert_eq!(tries.get(), 3);
    tries.set(0);
    let refused = settled(|| {
        tries.set(tries.get() + 1);
        Err(crate::DisconnectError::Busy(
            "A native turn or approval is active; finish or interrupt it before disconnecting."
                .into(),
        ))
    });
    assert!(refused.is_err());
    assert_eq!(
        tries.get(),
        1,
        "a refusal that is not a settle is never retried"
    );
    tries.set(0);
    let failed = settled(|| {
        tries.set(tries.get() + 1);
        Err(crate::DisconnectError::Worker(
            "RPC worker panicked while closing".into(),
        ))
    });
    assert!(failed.is_err());
    assert_eq!(tries.get(), 1, "a worker failure is never retried");
}

/// remote-run's tag, when this test runs under it (#s1006). remote-run stops what a run leaves behind
/// by its process group, then by this tag in a process's environment. A fixture server has a session
/// of its own and a cleared environment, so it escaped both: a test killed mid-run on the build box
/// left its servers running for hours. Every fixture server carries the tag on.
fn remote_run_tag() -> Option<String> {
    std::env::var_os("REMOTE_RUN_TAG").and_then(|tag| tag.into_string().ok())
}

fn install_fixture(runtime: &NativeRuntime) {
    crate::write_script(
        &runtime.config.binary,
        &fixture_launcher(runtime, remote_run_tag().as_deref()),
    );
}

/// The app-server stand-in the activate path runs. The runtime gives its server only the variables
/// it allows, so the launcher exports the tag itself.
fn fixture_launcher(runtime: &NativeRuntime, tag: Option<&str>) -> String {
    let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    let token = runtime
        .token_file
        .as_ref()
        .map(|path| {
            format!(
                "export NATIVE_RESTART_FIXTURE_TOKEN={}\n",
                quote(path.to_str().unwrap())
            )
        })
        .unwrap_or_default();
    let tag = tag
        .map(|tag| format!("export REMOTE_RUN_TAG={}\n", quote(tag)))
        .unwrap_or_default();
    format!("#!/bin/sh\nexport NATIVE_RESTART_FIXTURE_ENDPOINT='{}'\n{token}{tag}exec {} --exact runtime::restart_tests::fixture_server --nocapture\n", runtime.config.gateway.endpoint, quote(std::env::current_exe().unwrap().to_str().unwrap()))
}

/// The websocket fixture server, started straight from this test binary.
fn websocket_fixture_command(tag: Option<&str>) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "runtime::restart_tests::fixture_server",
            "--nocapture",
        ])
        .env_clear();
    if let Some(tag) = tag {
        command.env("REMOTE_RUN_TAG", tag);
    }
    command
}

#[test]
fn a_fixture_server_carries_remote_runs_tag_through_its_cleared_environment() {
    let (_root, runtime) = restart_fixture();
    let tagged = fixture_launcher(&runtime, Some("/locks/it's:run-1"));
    assert!(
        tagged.contains("\nexport REMOTE_RUN_TAG='/locks/it'\\''s:run-1'\n"),
        "{tagged}"
    );
    let untagged = fixture_launcher(&runtime, None);
    assert!(!untagged.contains("REMOTE_RUN_TAG"), "{untagged}");
    let envs = |command: &Command| {
        command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect::<Vec<(String, Option<String>)>>()
    };
    assert_eq!(
        envs(&websocket_fixture_command(Some("/locks:run-1"))),
        vec![(
            "REMOTE_RUN_TAG".to_string(),
            Some("/locks:run-1".to_string())
        )]
    );
    assert!(envs(&websocket_fixture_command(None)).is_empty());
}

fn websocket_restart_fixture() -> (RestartScratch, Arc<NativeRuntime>, Reap) {
    use std::os::unix::process::CommandExt;
    let (root, original) = restart_fixture();
    let state = &original.config.gateway.state_path;
    ServerToken::load_or_create(state).unwrap();
    let ready = root.join("endpoint");
    let log = std::fs::File::create(&original.config.log_path).unwrap();
    let mut command = websocket_fixture_command(remote_run_tag().as_deref());
    command
        .env("NATIVE_RESTART_FIXTURE_ENDPOINT", "ws://127.0.0.1:0")
        .env(
            "NATIVE_RESTART_FIXTURE_TOKEN",
            ServerToken::path(state).unwrap(),
        )
        .env("NATIVE_RESTART_FIXTURE_READY", &ready)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log);
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = StartupChild(Some(command.spawn().unwrap()));
    let deadline = Instant::now() + Duration::from_secs(5);
    let endpoint = loop {
        match std::fs::read_to_string(&ready) {
            Ok(endpoint) if !endpoint.is_empty() => break endpoint,
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("Read fixture endpoint: {error}"),
        }
        assert!(child.0.as_mut().unwrap().try_wait().unwrap().is_none());
        assert!(
            Instant::now() < deadline,
            "fixture did not report its endpoint"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let runtime = NativeRuntime::new(RuntimeConfig {
        gateway: Config {
            endpoint,
            allowed_roots: original.config.gateway.allowed_roots.clone(),
            state_path: state.clone(),
        },
        binary: original.config.binary.clone(),
        home: original.config.home.clone(),
        log_path: original.config.log_path.clone(),
    })
    .unwrap();
    // Model a prior Monitor's private receipt without releasing the child's port.
    // The Unix fixtures separately exercise NativeRuntime's actual spawn path.
    let pid = child.0.as_ref().unwrap().id();
    let mut receipt = ownership::Ownership::claim(state).unwrap();
    receipt.record(pid, runtime.identity()).unwrap();
    drop(receipt);
    child.0.take(); // Reap owns this exact child from here, including assertion failures.
    (root, runtime, Reap(Some(pid)))
}

#[test]
fn authenticated_websocket_restart_recovers_and_stops_its_server() {
    let (root, runtime, mut guard) = websocket_restart_fixture();
    let pid = guard.0.unwrap();
    assert_eq!(runtime.activate(false).unwrap()["ownedServerPid"], pid);
    assert_eq!(runtime.shutdown().unwrap()["serverListening"], true);
    let next = copy_runtime(&runtime);
    drop(runtime);
    let status = next.activate(false).unwrap();
    assert_eq!(status["ownedServerPid"], pid);
    assert_eq!(status["authentication"]["type"], "bearer");
    next.deactivate().unwrap();
    // Observe this exact child immediately; a released TCP port can be reused.
    let reaped = unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) };
    assert_eq!(
        reaped,
        pid as i32,
        "stop must finish before acknowledging success: {}",
        std::io::Error::last_os_error()
    );
    guard.0 = None;
    assert!(!root.join("receipts.owner.json").exists());
}

#[test]
fn host_exit_preserves_server_and_restart_recovers_it_for_explicit_close() {
    let (root, runtime) = restart_fixture();
    install_fixture(&runtime);
    let first = runtime.activate(true).unwrap();
    let pid = first["ownedServerPid"].as_u64().unwrap() as u32;
    let mut guard = Reap(Some(pid));
    let mut next = copy_runtime(&runtime);
    let observer = copy_runtime(&runtime);
    assert!(
        observer.activate(false).unwrap()["ownedServerPid"].is_null(),
        "another Monitor cannot steal the live lease"
    );
    observer.deactivate().unwrap();
    drop(observer);
    assert_eq!(runtime.shutdown().unwrap()["serverListening"], true);
    drop(runtime);
    // On the next host, a live receipt with an unavailable endpoint also names
    // the PID without claiming ownership or spawning a duplicate server.
    let endpoint = std::mem::replace(
        &mut Arc::get_mut(&mut next).unwrap().endpoint,
        Endpoint::PrivateUnix(root.join("unavailable.sock")),
    );
    assert!(next
        .activate(true)
        .unwrap_err()
        .to_string()
        .contains(&pid.to_string()));
    Arc::get_mut(&mut next).unwrap().endpoint = endpoint;
    let status = next.activate(false).unwrap();
    assert_eq!(status["ownedServerPid"], pid);
    assert_eq!(status["homeProvenance"], "monitor-started");
    settled(|| next.force_deactivate()).unwrap();
    // Model a transiently unreachable listener without killing the owned process.
    let endpoint = std::mem::replace(
        &mut Arc::get_mut(&mut next).unwrap().endpoint,
        Endpoint::PrivateUnix(root.join("unavailable.sock")),
    );
    assert!(next
        .activate(true)
        .unwrap_err()
        .to_string()
        .contains(&pid.to_string()));
    assert!(
        ownership::Ownership::claim(&next.config.gateway.state_path).is_err(),
        "a failed reconnect must retain the existing ownership lease"
    );
    Arc::get_mut(&mut next).unwrap().endpoint = endpoint;
    assert_eq!(
        next.activate(false).unwrap()["ownedServerPid"],
        pid,
        "reconnect keeps its lease"
    );
    next.deactivate().unwrap();
    assert!(!next.listening());
    guard.assert_exited();
    assert!(!root.join("receipts.owner.json").exists());
    drop(next);
    drop(guard);
}

#[test]
fn invalid_receipt_or_token_cannot_authorize_stopping_external_process() {
    for invalid_token in [false, true] {
        let (root, runtime, guard) = websocket_restart_fixture();
        let pid = guard.0.unwrap();
        assert_eq!(runtime.activate(false).unwrap()["ownedServerPid"], pid);
        let next = copy_runtime(&runtime);
        runtime.shutdown().unwrap();
        drop(runtime);
        if invalid_token {
            std::fs::write(next.token_file.as_ref().unwrap(), "0".repeat(64)).unwrap();
            assert!(next.activate(false).is_err());
        } else {
            std::fs::set_permissions(
                root.join("receipts.owner.json"),
                std::fs::Permissions::from_mode(0o644),
            )
            .unwrap();
            assert!(next.activate(false).unwrap()["ownedServerPid"].is_null());
            next.deactivate().unwrap();
        }
        assert!(next.listening(), "unverified server must stay alive");
        let address = next.addresses[0];
        drop(next);
        assert!(
            TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok(),
            "dropping an observer must preserve the external subprocess"
        );
        drop(guard);
    }
}

#[test]
fn executable_removal_preserves_status_restart_and_explicit_stop() {
    let (root, runtime) = restart_fixture();
    install_fixture(&runtime);
    // A package upgrade can unlink the executable while its server keeps running.
    let executable = root.join("old-native-fixture");
    // A `cp` child writes the copy, never this process: it is run below (#s241, ETXTBSY).
    assert!(std::process::Command::new("cp")
        .arg(std::env::current_exe().unwrap())
        .arg(&executable)
        .status()
        .unwrap()
        .success());
    let launcher = std::fs::read_to_string(&runtime.config.binary)
        .unwrap()
        .replace(
            std::env::current_exe().unwrap().to_str().unwrap(),
            executable.to_str().unwrap(),
        );
    crate::write_script(&runtime.config.binary, &launcher);
    let pid = runtime.activate(true).unwrap()["ownedServerPid"]
        .as_u64()
        .unwrap() as u32;
    let mut guard = Reap(Some(pid));
    runtime.shutdown().unwrap();
    let next = copy_runtime(&runtime);
    drop(runtime);
    assert_eq!(next.activate(false).unwrap()["ownedServerPid"], pid);
    std::fs::remove_file(executable).unwrap();
    assert_eq!(
        next.status()["ownedServerPid"],
        pid,
        "status must retain the lease after unlink"
    );
    assert!(ownership::Ownership::claim(&next.config.gateway.state_path).is_err());
    next.shutdown().unwrap();
    let recovered = copy_runtime(&next);
    drop(next);
    assert_eq!(
        recovered.activate(false).unwrap()["ownedServerPid"],
        pid,
        "a fresh host must recover an authenticated server with a removed executable"
    );
    recovered.deactivate().unwrap();
    assert!(!recovered.listening());
    guard.assert_exited();
    drop(recovered);
    drop(guard);
}
