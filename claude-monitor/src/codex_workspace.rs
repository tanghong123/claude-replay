//! The browser shell and shared-runtime integration, leaving both existing
//! Monitor readers available. Execution policy belongs to `codex_gateway`.

use crate::codex_gateway::runtime::{NativeRuntime, RuntimeConfig};
use crate::codex_gateway::{Config, Gateway, ReceiptUsage};
use crate::index::Index;
use claude_replay_core::Agent;
use claude_replay_html::{HttpReply, HttpResponse, Request, RouteHandler, StreamingRouteHandler};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

/// How often the receipt store's usage is read while native mode is activated (#s771). Activation
/// and every native write read it too, so this clock is there for what this Monitor does not do
/// itself: another Monitor writing the same store, and a store that stops answering. A store
/// grows by one identity per native action, and the warning comes 10,000 identities before the
/// cap, so a minute is far finer than the store can move; and each read is one SQLite count,
/// which costs nothing at that rate.
pub(crate) const RECEIPT_WATCH_INTERVAL: Duration = Duration::from_secs(60);

/// A reading older than this is served as stale, and the page treats it as one it could not make:
/// three missed clock reads mean the reads themselves are stuck (one waits on the store's lock).
const RECEIPT_STALE_AFTER: Duration = Duration::from_secs(3 * 60);

/// What can say how full the receipt store is: the gateway, or a test's stand-in.
pub(crate) trait ReceiptSource: Send + Sync {
    fn receipt_usage(&self) -> anyhow::Result<ReceiptUsage>;
}

/// The receipt store native mode has now: the activated gateway, `None` while native mode is off
/// (or the runtime is gone). A test hands in its own.
pub(crate) type ReceiptGate = Arc<dyn Fn() -> Option<Arc<dyn ReceiptSource>> + Send + Sync>;

/// Which source a reading came from, so one made of a gateway since closed is never served as the
/// current gateway's.
fn source_key(source: &Arc<dyn ReceiptSource>) -> usize {
    Arc::as_ptr(source) as *const () as usize
}

impl ReceiptSource for Gateway {
    fn receipt_usage(&self) -> anyhow::Result<ReceiptUsage> {
        Gateway::receipt_usage(self)
    }
}

/// The latest reading of the receipt store's usage, kept for the status route (#s771).
///
/// The design (`design/codex-native-permissions.md`, "Durable receipts and compatibility") has the
/// host read [`Gateway::receipt_usage`] after activation, after completed actions and on a clock
/// while activated, and keeps `status()` free of database I/O. So the reads happen at those
/// points, never on the status route, which serves what the last one found ([`ReceiptWatch::json`]).
/// A read is made outside the lock and stored under it, so the status route never waits on the
/// store. A failed read replaces the last success and carries no counts: what is served is never
/// room nobody read. Every reading is kept with the source it was made of, and served only while
/// that source is still native mode's current one.
#[derive(Default)]
pub(crate) struct ReceiptWatch {
    state: Mutex<WatchState>,
    tickets: AtomicU64,
}

#[derive(Default)]
struct WatchState {
    latest: Option<Reading>,
    /// The last successful read: its ticket, its source, when it was made and whether it warned.
    /// A failed read keeps the warning: nothing frees room in the store by itself, so a store that
    /// was nearly full is still nearly full when a read fails.
    last_success: Option<Success>,
    /// The ticket of the reading stored, and the first ticket a reading may have to be stored at
    /// all: a read that started before a stop is never stored after it, and an older read that
    /// ends late never replaces a newer one.
    stored: u64,
    floor: u64,
}

struct Reading {
    source: usize,
    at: SystemTime,
    clock: Instant,
    result: Result<ReceiptUsage, String>,
}

#[derive(Clone, Copy)]
struct Success {
    ticket: u64,
    source: usize,
    at: SystemTime,
    warn: bool,
}

fn epoch_ms(at: SystemTime) -> u64 {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .map(|age| age.as_millis() as u64)
        .unwrap_or(0)
}

impl ReceiptWatch {
    /// A read's place in line. Taken BEFORE the read resolves which source it reads, so a stop
    /// that closes that source in between ([`ReceiptWatch::clear`]) always sees it as earlier.
    pub(crate) fn ticket(&self) -> u64 {
        self.tickets.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Keep what a read with `ticket` of `source` said, success or failure. A read that started
    /// before the last stop is dropped. One older than the reading kept does not replace it, but a
    /// success still renews the last success if it is newer than that one, so a slow success
    /// ending after a newer failure still says how full the store was found.
    pub(crate) fn store(
        &self,
        ticket: u64,
        source: &Arc<dyn ReceiptSource>,
        result: anyhow::Result<ReceiptUsage>,
    ) {
        let reading = Reading {
            source: source_key(source),
            at: SystemTime::now(),
            clock: Instant::now(),
            result: result.map_err(|error| format!("{error:#}")),
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if ticket < state.floor {
            return;
        }
        if let Ok(usage) = &reading.result {
            if state.last_success.is_none_or(|kept| ticket > kept.ticket) {
                state.last_success = Some(Success {
                    ticket,
                    source: reading.source,
                    at: reading.at,
                    warn: usage.should_warn(),
                });
            }
        }
        if ticket <= state.stored {
            return;
        }
        state.stored = ticket;
        state.latest = Some(reading);
    }

    /// Read the current source's usage, if native mode has one, and keep what it says. The
    /// ticket comes first, then the source.
    pub(crate) fn read(&self, gate: &dyn Fn() -> Option<Arc<dyn ReceiptSource>>) {
        let ticket = self.ticket();
        if let Some(source) = gate() {
            self.store(ticket, &source, source.receipt_usage());
        }
    }

    /// Forget every reading: native mode was switched off, and what it read says nothing about
    /// the store the next activation opens.
    pub(crate) fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.floor = self.tickets.load(Ordering::SeqCst) + 1;
        state.latest = None;
        state.last_success = None;
    }

    /// What the status route serves as `receiptUsage` while `current` is native mode's source:
    /// `null` while there is none, before a first reading of it, and for a reading of any other;
    /// else the reading, `ok` saying whether it succeeded, when it was made (`observedAtMs`, and
    /// its age on the server's own clock, `ageSeconds`, with `stale` past three missed clock
    /// reads), and `shouldWarn`. A success carries the counts; a failure carries `error` and no
    /// counts, its `shouldWarn` being the last success's (`lastReadAtMs`), since a failed read
    /// cannot say the store has room again.
    pub(crate) fn json(&self, current: Option<&Arc<dyn ReceiptSource>>) -> Value {
        let Some(current) = current.map(source_key) else {
            return Value::Null;
        };
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(reading) = state.latest.as_ref().filter(|r| r.source == current) else {
            return Value::Null;
        };
        let success = state.last_success.filter(|s| s.source == current);
        let age = reading.clock.elapsed();
        let mut value = json!({
            "observedAtMs": epoch_ms(reading.at),
            "ageSeconds": age.as_secs(),
            "stale": age > RECEIPT_STALE_AFTER,
        });
        match &reading.result {
            Ok(usage) => {
                value["ok"] = json!(true);
                value["actionIdentities"] = json!(usage.action_identities);
                value["queueSteerIdentities"] = json!(usage.queue_steer_identities);
                value["limitPerStore"] = json!(usage.limit_per_store);
                value["warningAt"] = json!(usage.warning_at);
                value["shouldWarn"] = json!(usage.should_warn());
            }
            Err(error) => {
                value["ok"] = json!(false);
                value["error"] = json!(error);
                value["shouldWarn"] = json!(success.is_some_and(|s| s.warn));
                value["lastReadAtMs"] = json!(success.map(|s| epoch_ms(s.at)));
            }
        }
        value
    }
}

/// Read the store on a clock while native mode is activated (#s771): nothing while `gate` has no
/// source. The thread ends once nothing but it holds `watch`, that is once the handler is gone.
pub(crate) fn spawn_receipt_ticker(
    watch: Arc<ReceiptWatch>,
    interval: Duration,
    gate: ReceiptGate,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("codex-receipt-watch".to_owned())
        .spawn(move || loop {
            std::thread::sleep(interval);
            if Arc::strong_count(&watch) == 1 {
                return;
            }
            watch.read(&*gate);
        })
}

/// The runtime's gateway as native mode's receipt source, `None` while it is off or the runtime
/// is gone.
fn runtime_gate(runtime: Weak<NativeRuntime>) -> ReceiptGate {
    Arc::new(move || {
        runtime
            .upgrade()?
            .gateway()
            .map(|gateway| gateway as Arc<dyn ReceiptSource>)
    })
}

/// `status` with the latest receipt reading merged in, as every native lifecycle reply carries it.
fn with_receipts(mut status: Value, watch: &ReceiptWatch, gate: &ReceiptGate) -> Value {
    if status.is_object() {
        status["receiptUsage"] = watch.json(gate().as_ref());
    }
    status
}

/// Only static Home Screen icons and manifests bypass authentication.
/// The ordinary gate's 401 page links to its built-in pairing page.
pub const PUBLIC_ASSETS: &[&str] = &[
    "favicon.svg",
    "favicon.ico",
    "apple-touch-icon.png",
    "apple-touch-icon-precomposed.png",
    "icon-192.png",
    "icon-512.png",
    "manifest.webmanifest",
    "codex-workspace/manifest.webmanifest",
    "codex-workspace/icon.svg",
    "codex-workspace/icon-192.png",
    "codex-workspace/icon-512.png",
    "codex-workspace/apple-touch-icon.png",
    "codex-workspace/icon-180.png",
];

/// The largest body a request to a native build's route may carry (#s426): native mode's send 12
/// MiB, and the rest as the route table says (`routes::body_limit`).
pub fn body_limit(route: &str) -> usize {
    match route {
        "api/codex/send" => SEND_BODY_LIMIT,
        _ => crate::routes::body_limit(route),
    }
}

/// Compose inert native support with the unchanged reader routes.
/// No runtime is activated by construction, assets, status or session reading. `paired` says
/// whether the monitor requires pairing, which its page says (#s577), read as each page is drawn
/// (#s619: a monitor started unpaired may be paired while it runs).
pub fn handler(
    legacy: RouteHandler,
    runtime: Arc<NativeRuntime>,
    index: Arc<Index>,
    paired: claude_replay_html::PairLatch,
) -> StreamingRouteHandler {
    let gate = runtime_gate(Arc::downgrade(&runtime));
    handler_ticking(legacy, runtime, index, paired, RECEIPT_WATCH_INTERVAL, gate)
}

/// [`handler`], its receipt clock reading `gate` every `interval` (a test's is short, and its
/// source its own).
fn handler_ticking(
    legacy: RouteHandler,
    runtime: Arc<NativeRuntime>,
    index: Arc<Index>,
    paired: claude_replay_html::PairLatch,
    interval: Duration,
    gate: ReceiptGate,
) -> StreamingRouteHandler {
    let watch = Arc::new(ReceiptWatch::default());
    if let Err(error) = spawn_receipt_ticker(watch.clone(), interval, gate.clone()) {
        // Activation and every native write still read the store; only the clock is lost.
        eprintln!("agent-monitor: cannot start the native receipt usage clock: {error}");
    }
    handler_with(legacy, runtime, index, paired, watch, gate)
}

/// [`handler`] with the receipt reading it serves and its source given, and no clock started.
fn handler_with(
    legacy: RouteHandler,
    runtime: Arc<NativeRuntime>,
    index: Arc<Index>,
    paired: claude_replay_html::PairLatch,
    watch: Arc<ReceiptWatch>,
    gate: ReceiptGate,
) -> StreamingRouteHandler {
    struct Ownership(std::sync::Weak<NativeRuntime>);
    impl crate::index::NativeSessions for Ownership {
        fn is_active(&self) -> bool {
            self.0
                .upgrade()
                .is_some_and(|runtime| runtime.gateway().is_some())
        }
        fn owns_session(&self, id: &str) -> bool {
            self.0
                .upgrade()
                .and_then(|runtime| runtime.gateway())
                .is_some_and(|gateway| gateway.owns_thread(id))
        }
    }
    index.require_shared_codex_runtime(Arc::new(Ownership(Arc::downgrade(&runtime))));
    Arc::new(move |request| {
        if let Some(reply) =
            workspace_page(request, paired.is_paired()).or_else(|| asset(request.name))
        {
            return reply.into();
        }
        if matches!(
            request.name,
            "api/codex/status" | "api/codex/start" | "api/codex/stop"
        ) {
            if request.name == "api/codex/status" {
                if request.method != "GET" {
                    return HttpResponse::method_not_allowed("native status requires GET").into();
                }
                if !request.authenticated {
                    return HttpResponse::unauthorized("Native Codex requires pairing").into();
                }
                if !request.origin_ok {
                    return HttpResponse::forbidden("cross-origin native status refused").into();
                }
                // The last reading only: this route never reads the receipt store (#s771).
                return HttpResponse::json(
                    with_receipts(runtime.status(), &watch, &gate).to_string(),
                )
                .into();
            }
            if let Some(deny) = request.deny_write() {
                return deny.into();
            }
            if request.name == "api/codex/stop" {
                let result = runtime.deactivate();
                // A stop can close the gateway and still fail (stopping an owned server): what
                // was read of it is forgotten whenever native mode has no gateway after it.
                if gate().is_none() {
                    watch.clear();
                }
                return match result {
                    Ok(status) => {
                        index.native_sessions_changed();
                        HttpResponse::json(with_receipts(status, &watch, &gate).to_string()).into()
                    }
                    Err(error) => {
                        let busy = matches!(error, claude_monitor_codex::DisconnectError::Busy(_));
                        let mut response = HttpResponse::json(json!({"ok":false,"error":{"code":if busy {"native_busy"} else {"native_disconnect_failed"},"message":error.to_string()}}).to_string());
                        response.code = if busy {
                            "409 Conflict"
                        } else {
                            "503 Service Unavailable"
                        };
                        response.into()
                    }
                };
            }
            let body: Value = match serde_json::from_slice(request.body) {
                Ok(body) => body,
                Err(error) => {
                    return invalid(&format!("Invalid native activation request: {error}")).into()
                }
            };
            if body["writeMode"].as_bool() != Some(true)
                || body["startIfMissing"].as_bool().is_none()
            {
                return invalid(
                    "Native activation requires Write mode and an explicit startIfMissing choice",
                )
                .into();
            }
            return match runtime.activate(body["startIfMissing"].as_bool().expect("validated")) {
                Ok(status) => {
                    index.native_sessions_changed();
                    watch.read(&*gate);
                    HttpResponse::json(with_receipts(status, &watch, &gate).to_string()).into()
                }
                Err(error) => {
                    let mut reply = HttpResponse::json(json!({"ok":false,"error":{"code":"native_start_failed","message":format!("{error:#}")}}).to_string());
                    reply.code = "503 Service Unavailable";
                    reply.into()
                }
            };
        }
        if request.name == "api/codex/render" {
            return render_route(request).into();
        }
        // A write's read of the store takes its place in line before it resolves the gateway, so a
        // stop that closes that gateway meanwhile drops what the write reads of it (#s771).
        let write_ticket = (request.method == "POST").then(|| watch.ticket());
        if let Some(gateway) = runtime.gateway() {
            if request.name == "api/codex/events" {
                if request.method != "GET" {
                    return HttpResponse::method_not_allowed("event stream requires GET").into();
                }
                if !request.origin_ok {
                    return HttpResponse::forbidden("cross-origin event stream refused").into();
                }
                if !request.authenticated {
                    return HttpResponse::unauthorized("event stream requires pairing").into();
                }
                let (initial, receiver) = gateway.subscribe();
                return HttpReply::events(initial, receiver);
            }
            if let Some(reply) = gateway.route(request) {
                // Every native write the gateway answered may have claimed an identity, or been
                // refused at the cap: read the store again once it has (#s771).
                if let Some(ticket) = write_ticket {
                    let source: Arc<dyn ReceiptSource> = gateway.clone();
                    watch.store(ticket, &source, source.receipt_usage());
                }
                return reply.into();
            }
            if let Some(reply) = deny_legacy_codex_write(request, |id| {
                gateway.owns_thread(id) && index.agent_for_session(id) == Some(Agent::CODEX)
            }) {
                return reply.into();
            }
        } else if request.name.starts_with("api/codex/") {
            if !request.authenticated {
                return HttpResponse::unauthorized("Native Codex requires pairing").into();
            }
            let mut reply = HttpResponse::json(json!({"ok":false,"error":{"code":"native_not_enabled","message":"Open Write mode, then enable Codex native mode."}}).to_string());
            reply.code = "409 Conflict";
            return reply.into();
        }
        let mut reply = legacy(request);
        if reply.content_type.starts_with("text/html") && reply.stream.is_none() {
            if let Ok(html) = String::from_utf8(reply.body.clone()) {
                if html.contains("src=\"monitor-ui/app.js\"") {
                    reply.body = native_reader_page(html).into_bytes();
                }
            }
        }
        reply.into()
    })
}

/// Maximum image-enabled native send body; the generic listener receives this policy from its caller.
pub use claude_monitor_codex::SEND_BODY_LIMIT;

/// Resolve trusted host configuration without starting a server or creating its state.
pub fn configured_runtime(
    endpoint: Option<String>,
    roots: Vec<std::path::PathBuf>,
    state: Option<std::path::PathBuf>,
) -> anyhow::Result<Arc<NativeRuntime>> {
    let endpoint = match endpoint {
        Some(endpoint) => endpoint,
        None => match std::env::var("CODEX_NATIVE_SERVER_URL") {
            Ok(endpoint) => endpoint,
            Err(std::env::VarError::NotPresent) => "ws://127.0.0.1:4500".to_owned(),
            Err(error) => {
                return Err(anyhow::Error::new(error).context("Read CODEX_NATIVE_SERVER_URL"))
            }
        },
    };
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("Native mode needs an absolute HOME"))?;
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"));
    let binary = std::env::var_os("CODEX_NATIVE_BINARY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("codex"));
    NativeRuntime::new(RuntimeConfig {
        gateway: Config {
            endpoint,
            allowed_roots: if roots.is_empty() { vec![home] } else { roots },
            state_path: state
                .unwrap_or_else(|| crate::index::state_dir().join("codex-gateway.sqlite3")),
        },
        binary,
        home: codex_home,
        log_path: crate::index::state_dir().join("codex-native.log"),
    })
}

/// This guard executes at the HTTP table, including old app shells.
/// A missing tmux pane or process attribution never authorizes a second writer.
fn deny_legacy_codex_write(
    request: &Request<'_>,
    is_codex: impl Fn(&str) -> bool,
) -> Option<HttpResponse> {
    if !matches!(request.name, "api/send" | "api/consent") {
        return None;
    }
    let target = claude_replay_html::query_get(request.query, "target")?;
    if !is_codex(&crate::index::percent_decode(target)) {
        return None;
    }
    if let Some(deny) = request.deny_write() {
        return Some(deny);
    }
    Some(crate::control::shared_runtime_required())
}

fn render_route(request: &Request<'_>) -> HttpResponse {
    if let Some(deny) = request.deny_write() {
        return deny;
    }
    let input: Value = match serde_json::from_slice(request.body) {
        Ok(input) => input,
        Err(error) => return invalid(&format!("Invalid Markdown request: {error}")),
    };
    let Some(texts) = input["texts"].as_array() else {
        return invalid("texts must be an array");
    };
    if texts.len() > 128 {
        return invalid("at most 128 Markdown texts per batch");
    }
    let mut html = Vec::with_capacity(texts.len());
    for text in texts {
        let Some(text) = text.as_str() else {
            return invalid("every Markdown text must be a string");
        };
        if text.len() > 256 * 1024 {
            return invalid("Markdown text exceeds 256 KiB");
        }
        html.push(claude_replay_html::render_markdown(text));
    }
    HttpResponse::json(json!({"ok":true,"html":html}).to_string())
}

/// The extension advertises capability; the browser still starts in ordinary reader mode.
fn native_reader_page(page: String) -> String {
    page.replace("</head>", "<link rel=\"stylesheet\" href=\"monitor-ui/native-entry.css\"><script type=\"module\" src=\"monitor-ui/native-entry.js\"></script></head>")
}

/// The workspace's page, naming what this request's writes still need (#s577) as the monitor's own
/// page does: native mode needs pairing too, so a page drawn unpaired, or for a browser without the
/// token, says so beside its Write mode switch.
fn monitor_page(request: &Request, paired: bool) -> String {
    let write = crate::routes::write_gate(paired, true, request.authenticated);
    native_reader_page(crate::ui::app_page(
        env!("CARGO_PKG_VERSION"),
        paired,
        write,
    ))
    .replace(
        "href=\"/manifest.webmanifest\"",
        "href=\"/codex-workspace/manifest.webmanifest\"",
    )
    .replace(
        "</head>",
        "<meta name=\"apple-mobile-web-app-capable\" content=\"yes\"></head>",
    )
}

fn invalid(message: &str) -> HttpResponse {
    let mut reply = HttpResponse::json(
        json!({"ok":false,"error":{"code":"invalid_input","message":message}}).to_string(),
    );
    reply.code = "400 Bad Request";
    reply
}

/// The workspace's page itself, drawn for `request` to a monitor `paired` or not ([`monitor_page`]).
pub fn workspace_page(request: &Request, paired: bool) -> Option<HttpResponse> {
    matches!(
        request.name,
        "codex-workspace" | "codex-workspace/" | "codex-workspace/index.html"
    )
    .then(|| HttpResponse::html(monitor_page(request, paired)))
}

/// Embed the workspace at build time, preserving Monitor's standalone binary. The page itself is
/// [`workspace_page`]'s, since it depends on the request.
pub fn asset(name: &str) -> Option<HttpResponse> {
    if name == "codex-workspace/pair" {
        // Keep navigation inside the standalone app's scope so Safari cannot
        // redeem the code into a different cookie context. The return path is
        // fixed, rather than accepting an arbitrary redirect from the query.
        return Some(HttpResponse::html(
            claude_replay_html::pairing::pair_page(
                claude_replay_html::pairing::DEFAULT_PAIR_COMMAND,
            )
            .replace(
                "location.replace(\"/\")",
                "location.replace(\"/codex-workspace\")",
            ),
        ));
    }
    let (kind, bytes): (&'static str, &[u8]) = match name {
        "monitor-ui/native-entry.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-ui/native-entry.js"),
        ),
        "monitor-ui/native-entry.css" => (
            "text/css; charset=utf-8",
            include_bytes!("codex-ui/native-entry.css"),
        ),

        "codex-workspace/monitor-controls.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/monitor-controls.js"),
        ),
        "codex-workspace/native-page-store.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/native-page-store.js"),
        ),
        "codex-workspace/delivery-journal.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/delivery-journal.js"),
        ),
        "codex-workspace/outgoing.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/outgoing.js"),
        ),
        "codex-workspace/project-picker.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/project-picker.js"),
        ),
        "codex-workspace/session-conflict.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/session-conflict.js"),
        ),
        "codex-workspace/attachments.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/attachments.js"),
        ),
        "codex-workspace/monitor-model.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/monitor-model.js"),
        ),
        "codex-workspace/monitor.css" => (
            "text/css; charset=utf-8",
            include_bytes!("codex-workspace/monitor.css"),
        ),
        "codex-workspace/api.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/api.js"),
        ),
        "codex-workspace/model.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/model.js"),
        ),
        "codex-workspace/requests.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/requests.js"),
        ),
        "codex-workspace/manifest.webmanifest" => (
            "application/manifest+json",
            include_bytes!("codex-workspace/manifest.webmanifest"),
        ),
        "codex-workspace/icon.svg" => ("image/svg+xml", include_bytes!("codex-workspace/icon.svg")),
        "codex-workspace/icon-192.png" => {
            ("image/png", include_bytes!("codex-workspace/icon-192.png"))
        }
        "codex-workspace/icon-512.png" => {
            ("image/png", include_bytes!("codex-workspace/icon-512.png"))
        }
        "codex-workspace/apple-touch-icon.png" | "codex-workspace/icon-180.png" => {
            ("image/png", include_bytes!("codex-workspace/icon-180.png"))
        }
        "codex-workspace/sw.js" => (
            "application/javascript; charset=utf-8",
            include_bytes!("codex-workspace/sw.js"),
        ),
        _ => return None,
    };
    let mut reply = HttpResponse::ok(kind, bytes.to_vec());
    reply
        .headers
        .push("X-Content-Type-Options: nosniff".to_owned());
    if name == "codex-workspace/sw.js" {
        reply
            .headers
            .push("Service-Worker-Allowed: /codex-workspace".to_owned());
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::contract_index;

    #[cfg(unix)]
    #[test]
    fn environment_endpoint_probe() {
        let Some(case) = std::env::var_os("NATIVE_ENDPOINT_PROBE_CASE") else {
            return;
        };
        let case = case.to_str().unwrap();
        let configured = (case == "override").then(|| "ws://127.0.0.1:2".to_owned());
        let result = configured_runtime(configured, vec![], None);
        if case == "invalid" {
            let error = result
                .err()
                .expect("Invalid UTF-8 must never select the default endpoint");
            assert!(format!("{error:#}").contains("Read CODEX_NATIVE_SERVER_URL"));
            assert!(matches!(
                error.downcast_ref::<std::env::VarError>(),
                Some(std::env::VarError::NotUnicode(_))
            ));
        } else {
            let runtime = result.unwrap_or_else(|error| panic!("{case}: {error:#}"));
            let status = runtime.status();
            let home = std::path::PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
            let (endpoint, transport) = match case {
                "absent" => ("ws://127.0.0.1:4500".to_owned(), "websocket"),
                "unix" => (
                    format!("unix://{}", home.join("custom.sock").display()),
                    "unix",
                ),
                "valid" => ("ws://127.0.0.1:1".to_owned(), "websocket"),
                "override" => ("ws://127.0.0.1:2".to_owned(), "websocket"),
                _ => panic!("Unknown endpoint probe {case}"),
            };
            assert_eq!(status["endpoint"], endpoint);
            assert_eq!(status["transport"], transport);
            assert_eq!(status["ownedServerPid"], Value::Null);
        }
        assert!(!std::path::Path::new(&std::env::var_os("HOME").unwrap()).exists());
        println!("NATIVE_ENDPOINT_PROBE_OK {case}");
    }

    #[cfg(unix)]
    #[test]
    fn endpoint_environment_distinguishes_absence_invalid_utf8_and_explicit_override() {
        use std::os::unix::ffi::OsStringExt;
        let root = std::env::temp_dir().join(format!("native-env-probe-{}", std::process::id()));
        assert!(!root.exists());
        for case in ["invalid", "absent", "valid", "unix", "override"] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "codex_workspace::tests::environment_endpoint_probe",
                    "--nocapture",
                ])
                .env("NATIVE_ENDPOINT_PROBE_CASE", case)
                .env("HOME", &root)
                .env("CODEX_HOME", root.join("codex"))
                .env("AGENT_MONITOR_STATE", root.join("state"));
            if case == "absent" {
                command.env_remove("CODEX_NATIVE_SERVER_URL");
            } else if case == "valid" {
                command.env("CODEX_NATIVE_SERVER_URL", "ws://127.0.0.1:1");
            } else if case == "unix" {
                command.env(
                    "CODEX_NATIVE_SERVER_URL",
                    format!("unix://{}", root.join("codex/custom.sock").display()),
                );
            } else {
                command.env(
                    "CODEX_NATIVE_SERVER_URL",
                    std::ffi::OsString::from_vec(vec![0xff]),
                );
            }
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{case}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout)
                    .contains(&format!("NATIVE_ENDPOINT_PROBE_OK {case}")),
                "Child probe must execute the intended test"
            );
        }
        assert!(!root.exists());
    }

    /// #s577 review: the workspace's page names what this request's writes need, as the monitor's
    /// own page does, rather than saying writing is open whatever the pairing.
    #[test]
    fn the_workspace_page_says_what_writing_needs_for_this_request() {
        let draw = |paired, authenticated| {
            String::from_utf8(
                workspace_page(
                    &claude_replay_html::get_request("codex-workspace", "", authenticated),
                    paired,
                )
                .unwrap()
                .body,
            )
            .unwrap()
        };
        assert!(draw(true, true).contains(r#"data-write="open""#));
        assert!(
            draw(false, false).contains(r#"data-write="monitor""#),
            "an unpaired monitor: the page names pairing"
        );
        assert!(
            draw(true, false).contains(r#"data-write="browser""#),
            "a paired monitor, a browser without the token"
        );
    }

    #[test]
    fn workspace_entry_keeps_original_reader_and_loads_only_the_enabling_control() {
        let page = String::from_utf8(
            workspace_page(
                &claude_replay_html::get_request("codex-workspace", "", true),
                true,
            )
            .unwrap()
            .body,
        )
        .unwrap();
        assert!(
            !page.contains("maximum-scale=1"),
            "A reader starts with ordinary viewport behavior"
        );
        assert!(!crate::ui::page(env!("CARGO_PKG_VERSION"), true).contains("maximum-scale=1"));
        // The page carries the app's wrapper and its host script, which mounts the web app into it
        // (#s551 stage 2); the shell it draws holds the places the view and the list draw in (#s429
        // stage 4, #s430 stage 3), and the page test in `ui.rs` holds that.
        for marker in [
            "<div id=\"appMount\"></div>",
            "src=\"monitor-ui/app.js\"",
            "src=\"monitor-ui/native-entry.js\"",
            "href=\"monitor-ui/native-entry.css\"",
        ] {
            assert!(
                page.contains(marker),
                "Missing original reader marker {marker}"
            );
        }
        assert!(!page.contains("data-codex-native"));
        assert!(!page.contains("/codex-workspace/monitor.css"));
        assert!(!page.contains("src=\"/codex-workspace/app.js\""));
        assert!(!PUBLIC_ASSETS.contains(&"codex-workspace/monitor-controls.js"));
        assert!(!PUBLIC_ASSETS.contains(&"monitor-ui/app.js"));
    }

    #[test]
    fn only_install_icons_and_manifest_are_public() {
        for name in crate::ui::PUBLIC_ASSETS {
            assert!(PUBLIC_ASSETS.contains(name), "Native must preserve {name}");
        }
        for name in PUBLIC_ASSETS {
            assert!(
                asset(name).or_else(|| crate::ui::asset(name)).is_some(),
                "Public asset {name} must be served"
            );
        }
        let manifest: Value =
            serde_json::from_slice(&asset("codex-workspace/manifest.webmanifest").unwrap().body)
                .unwrap();
        assert_eq!(manifest["scope"], "/");
        for icon in manifest["icons"].as_array().unwrap() {
            let name = icon["src"].as_str().unwrap().trim_start_matches('/');
            assert!(PUBLIC_ASSETS.contains(&name));
            let response = asset(name).unwrap();
            if icon["type"] == "image/png" {
                assert_eq!(&response.body[..8], b"\x89PNG\r\n\x1a\n");
            }
        }
        let pairing = String::from_utf8(asset("codex-workspace/pair").unwrap().body).unwrap();
        assert!(pairing.contains("location.replace(\"/codex-workspace\")"));
        assert!(!pairing.contains("location.replace(\"/\")"));
        for name in [
            "codex-workspace/monitor.css",
            "codex-workspace/pair",
            "codex-workspace/api.js",
            "codex-workspace/sw.js",
        ] {
            assert!(asset(name).is_some());
            assert!(!PUBLIC_ASSETS.contains(&name));
        }
        for name in [
            "codex-workspace",
            "codex-workspace/",
            "codex-workspace/index.html",
        ] {
            assert!(
                workspace_page(&claude_replay_html::get_request(name, "", true), true).is_some()
            );
            assert!(!PUBLIC_ASSETS.contains(&name));
        }
        for name in [
            "monitor-ui/app-shell.css",
            "monitor-ui/session-list.css",
            "monitor-ui/session-view.css",
        ] {
            assert!(!PUBLIC_ASSETS.contains(&name));
        }
        assert!(asset("codex-workspace/sw.js")
            .unwrap()
            .headers
            .contains(&"Service-Worker-Allowed: /codex-workspace".to_owned()));
    }

    #[test]
    fn legacy_codex_writes_are_refused_before_the_legacy_transport() {
        for name in ["api/send", "api/consent"] {
            let request = Request {
                method: "POST",
                name,
                query: "target=shared%2Dthread",
                body: b"prompt",
                authenticated: true,
                origin_ok: true,
                masked: false,
            };
            assert_eq!(
                deny_legacy_codex_write(&request, |id| id == "shared-thread")
                    .unwrap()
                    .code,
                "409 Conflict"
            );
            assert!(deny_legacy_codex_write(&request, |_| false).is_none());
        }
    }

    #[test]
    fn markdown_batch_uses_monitor_rendering_and_gates_active_content() {
        let body = br#"{"texts":["**strong**","<script>alert(1)</script>","[unsafe](javascript:alert%281%29)","[safe](https://example.com)","![unsafe](javascript:alert%281%29)","[unsafe](data:text/html,test)"]}"#;
        let mut request = Request {
            method: "POST",
            name: "api/codex/render",
            query: "",
            body,
            authenticated: false,
            origin_ok: true,
            masked: false,
        };
        assert_eq!(render_route(&request).code, "401 Unauthorized");
        request.authenticated = true;
        let reply: Value = serde_json::from_slice(&render_route(&request).body).unwrap();
        assert!(reply["html"][0]
            .as_str()
            .unwrap()
            .contains("<strong>strong</strong>"));
        assert!(!reply["html"][1].as_str().unwrap().contains("<script>"));
        assert!(!reply["html"][2].as_str().unwrap().contains("href="));
        assert!(reply["html"][3]
            .as_str()
            .unwrap()
            .contains("href=\"https://example.com\""));
        assert!(!reply["html"][4].as_str().unwrap().contains("href="));
        assert!(!reply["html"][5].as_str().unwrap().contains("href="));
        request.body = br#"{"texts":[42]}"#;
        assert_eq!(render_route(&request).code, "400 Bad Request");
        request.origin_ok = false;
        assert_eq!(render_route(&request).code, "403 Forbidden");
    }

    fn inert_runtime(root: &std::path::Path) -> Arc<NativeRuntime> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        NativeRuntime::new(RuntimeConfig {
            gateway: Config {
                endpoint: format!("ws://127.0.0.1:{port}"),
                allowed_roots: vec![root.to_owned()],
                state_path: root.join("receipts.sqlite3"),
            },
            binary: root.join("missing-codex"),
            home: root.join("codex-home"),
            log_path: root.join("native.log"),
        })
        .unwrap()
    }

    fn ask(serve: &StreamingRouteHandler, method: &'static str, name: &'static str) -> Value {
        match serve(&Request {
            method,
            name,
            query: "",
            body: b"",
            authenticated: true,
            origin_ok: true,
            masked: false,
        }) {
            HttpReply::Buffered(reply) => {
                assert!(
                    reply.code.starts_with("200"),
                    "{name}: {} {}",
                    reply.code,
                    String::from_utf8_lossy(&reply.body)
                );
                serde_json::from_slice(&reply.body).unwrap()
            }
            HttpReply::Events(_) => panic!("{name} answered with an event stream"),
        }
    }

    fn usage(action_identities: u64, queue_steer_identities: u64) -> ReceiptUsage {
        ReceiptUsage {
            action_identities,
            queue_steer_identities,
            limit_per_store: 100_000,
            warning_at: 90_000,
        }
    }

    /// #s771: the status and stop replies say what the receipt store was last read to hold, as
    /// `receiptUsage`, `null` while native mode is off and nothing has been read.
    #[test]
    fn native_status_and_stop_replies_carry_the_receipt_reading() {
        let root = std::env::temp_dir().join(format!("cm-native-receipts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("static")).unwrap();
        let index = Arc::new(Index::new(root.clone(), root.join("state"), Vec::new()));
        let fallback = root.join("static");
        let legacy: RouteHandler = Arc::new(move |request: &Request| {
            claude_replay_html::service_routes(None, &fallback, request)
        });
        let serve = handler(
            legacy,
            inert_runtime(&root),
            index,
            claude_replay_html::PairLatch::with_token("t"),
        );
        let status = ask(&serve, "GET", "api/codex/status");
        assert_eq!(
            status.get("receiptUsage"),
            Some(&Value::Null),
            "a status with nothing read says so: {status}"
        );
        let stopped = ask(&serve, "POST", "api/codex/stop");
        assert_eq!(stopped.get("receiptUsage"), Some(&Value::Null), "{stopped}");
        assert!(
            !root.join("receipts.sqlite3").exists(),
            "neither reply opened the receipt store"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A receipt store a test can count reads of and answer as it is told.
    struct Fake {
        reads: AtomicU64,
        answer: Mutex<Result<ReceiptUsage, String>>,
    }
    impl Fake {
        fn new(answer: Result<ReceiptUsage, String>) -> Arc<Fake> {
            Arc::new(Fake {
                reads: AtomicU64::new(0),
                answer: Mutex::new(answer),
            })
        }
        fn reads(&self) -> u64 {
            self.reads.load(Ordering::SeqCst)
        }
        fn answer(&self, answer: Result<ReceiptUsage, String>) {
            *self.answer.lock().unwrap() = answer;
        }
    }
    impl ReceiptSource for Fake {
        fn receipt_usage(&self) -> anyhow::Result<ReceiptUsage> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.answer
                .lock()
                .unwrap()
                .clone()
                .map_err(|error| anyhow::anyhow!(error))
        }
    }
    /// Native mode's source, `fake` while `on` holds.
    fn gate_to(fake: &Arc<Fake>, on: &Arc<std::sync::atomic::AtomicBool>) -> ReceiptGate {
        let (source, on) = (fake.clone() as Arc<dyn ReceiptSource>, on.clone());
        Arc::new(move || on.load(Ordering::SeqCst).then(|| source.clone()))
    }
    fn serving_root(name: &str) -> (std::path::PathBuf, RouteHandler, Arc<Index>) {
        let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("static")).unwrap();
        let index = Arc::new(Index::new(root.clone(), root.join("state"), Vec::new()));
        let fallback = root.join("static");
        let legacy: RouteHandler = Arc::new(move |request: &Request| {
            claude_replay_html::service_routes(None, &fallback, request)
        });
        (root, legacy, index)
    }

    /// #s771: the status route serves the last reading as it was kept and never reads the store
    /// itself, with a gateway present too; a failed read is served as a failure with no counts,
    /// keeping the last warning; nothing is served while native mode has no gateway; and a stop
    /// that leaves no gateway forgets the reading.
    #[test]
    fn the_status_route_serves_the_kept_reading_and_stop_forgets_it() {
        let (root, legacy, index) = serving_root("cm-native-receipt-kept");
        let fake = Fake::new(Ok(usage(90_000, 12)));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let gate = gate_to(&fake, &on);
        let watch = Arc::new(ReceiptWatch::default());
        let serve = handler_with(
            legacy,
            inert_runtime(&root),
            index,
            claude_replay_html::PairLatch::with_token("t"),
            watch.clone(),
            gate.clone(),
        );
        assert_eq!(
            ask(&serve, "GET", "api/codex/status")["receiptUsage"],
            Value::Null,
            "nothing read yet"
        );
        watch.read(&*gate);
        assert_eq!(fake.reads(), 1);
        let reading = ask(&serve, "GET", "api/codex/status")["receiptUsage"].clone();
        assert_eq!(reading["ok"], true);
        assert_eq!(reading["actionIdentities"], 90_000);
        assert_eq!(reading["queueSteerIdentities"], 12);
        assert_eq!(reading["limitPerStore"], 100_000);
        assert_eq!(reading["warningAt"], 90_000);
        assert_eq!(reading["shouldWarn"], true);
        assert_eq!(reading["stale"], false);
        assert!(reading["observedAtMs"].as_u64().unwrap() > 0);
        assert_eq!(
            ask(&serve, "GET", "api/codex/status")["receiptUsage"],
            reading,
            "a second status read the same reading"
        );
        assert_eq!(fake.reads(), 1, "and neither status read the store");
        fake.answer(Err("database is locked".into()));
        watch.read(&*gate);
        let failed = ask(&serve, "GET", "api/codex/status")["receiptUsage"].clone();
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["error"], "database is locked");
        assert_eq!(
            failed["shouldWarn"], true,
            "a failed read keeps the warning"
        );
        assert_eq!(failed["lastReadAtMs"], reading["observedAtMs"]);
        for count in [
            "actionIdentities",
            "queueSteerIdentities",
            "limitPerStore",
            "warningAt",
        ] {
            assert!(
                failed.get(count).is_none(),
                "a failed read shows no {count}"
            );
        }
        // Native mode without a gateway serves nothing it read, whatever path lost the gateway.
        on.store(false, Ordering::SeqCst);
        assert_eq!(
            ask(&serve, "GET", "api/codex/status")["receiptUsage"],
            Value::Null
        );
        assert_eq!(
            ask(&serve, "POST", "api/codex/stop")["receiptUsage"],
            Value::Null
        );
        // The stop left no gateway, so it forgot the reading: a gateway that comes back is unread.
        on.store(true, Ordering::SeqCst);
        assert_eq!(
            ask(&serve, "GET", "api/codex/status")["receiptUsage"],
            Value::Null,
            "the stop forgot what it read"
        );
        assert_eq!(fake.reads(), 2, "no status or stop read the store");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s771: the handler starts the clock, which reads native mode's store while it has one.
    #[test]
    fn the_handler_reads_the_store_on_its_clock_while_native_mode_is_on() {
        let (root, legacy, index) = serving_root("cm-native-receipt-clock");
        let fake = Fake::new(Ok(usage(91_000, 0)));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let serve = handler_ticking(
            legacy,
            inert_runtime(&root),
            index,
            claude_replay_html::PairLatch::with_token("t"),
            Duration::from_millis(2),
            gate_to(&fake, &on),
        );
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(fake.reads(), 0, "nothing is read while native mode is off");
        on.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while fake.reads() < 2 {
            assert!(Instant::now() < deadline, "the clock never read the store");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            ask(&serve, "GET", "api/codex/status")["receiptUsage"]["actionIdentities"],
            91_000
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s771: the clock's thread ends once the handler that holds its reading is gone.
    #[test]
    fn the_clock_ends_with_its_handler() {
        let fake = Fake::new(Ok(usage(1, 0)));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let watch = Arc::new(ReceiptWatch::default());
        let ticker =
            spawn_receipt_ticker(watch.clone(), Duration::from_millis(1), gate_to(&fake, &on))
                .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while fake.reads() < 1 {
            assert!(Instant::now() < deadline, "the clock never read the store");
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(watch);
        ticker.join().unwrap();
    }

    /// #s771: a failure before any success warns of nothing it read; a later success replaces it.
    #[test]
    fn a_failed_first_read_claims_no_warning_and_a_success_replaces_it() {
        let fake = Fake::new(Err("unable to open database file".into()));
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let gate = gate_to(&fake, &on);
        let current = gate();
        let watch = ReceiptWatch::default();
        assert_eq!(watch.json(current.as_ref()), Value::Null);
        watch.read(&*gate);
        let failed = watch.json(current.as_ref());
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["shouldWarn"], false);
        assert_eq!(failed["lastReadAtMs"], Value::Null);
        fake.answer(Ok(usage(10, 0)));
        watch.read(&*gate);
        let read = watch.json(current.as_ref());
        assert_eq!(
            (read["ok"].clone(), read["shouldWarn"].clone()),
            (json!(true), json!(false))
        );
        assert!(read.get("error").is_none());
        fake.answer(Ok(usage(0, 90_000)));
        watch.read(&*gate);
        assert_eq!(
            watch.json(current.as_ref())["shouldWarn"],
            true,
            "either store warns"
        );
    }

    /// #s771: a read that ends after a newer one, or after native mode was switched off, is
    /// dropped rather than replacing what is newer.
    #[test]
    fn a_late_read_never_replaces_a_newer_one_or_outlives_a_stop() {
        let source = Fake::new(Ok(usage(0, 0))) as Arc<dyn ReceiptSource>;
        let watch = ReceiptWatch::default();
        let (older, newer) = (watch.ticket(), watch.ticket());
        watch.store(newer, &source, Ok(usage(20, 0)));
        watch.store(older, &source, Ok(usage(10, 0)));
        assert_eq!(watch.json(Some(&source))["actionIdentities"], 20);
        let before_stop = watch.ticket();
        watch.clear();
        watch.store(before_stop, &source, Ok(usage(30, 0)));
        assert_eq!(
            watch.json(Some(&source)),
            Value::Null,
            "a read started before the stop"
        );
        watch.store(watch.ticket(), &source, Ok(usage(40, 0)));
        assert_eq!(
            watch.json(Some(&source))["actionIdentities"],
            40,
            "one started after it"
        );
    }

    /// #s771: a slow success that ends after a newer failure does not replace the failure, but it
    /// still says how full the store was found, unless a newer success already said so.
    #[test]
    fn a_late_success_still_renews_the_last_success() {
        let source = Fake::new(Ok(usage(0, 0))) as Arc<dyn ReceiptSource>;
        let watch = ReceiptWatch::default();
        let (slow, quick) = (watch.ticket(), watch.ticket());
        watch.store(quick, &source, Err(anyhow::anyhow!("database is locked")));
        watch.store(slow, &source, Ok(usage(95_000, 0)));
        let reading = watch.json(Some(&source));
        assert_eq!(
            reading["ok"], false,
            "the newer failure is still the reading"
        );
        assert_eq!(
            reading["shouldWarn"], true,
            "and the slow success's warning stands"
        );
        assert!(reading["lastReadAtMs"].as_u64().is_some());
        let (older, newest) = (watch.ticket(), watch.ticket());
        watch.store(newest, &source, Ok(usage(10, 0)));
        watch.store(older, &source, Ok(usage(96_000, 0)));
        watch.store(
            watch.ticket(),
            &source,
            Err(anyhow::anyhow!("disk I/O error")),
        );
        assert_eq!(
            watch.json(Some(&source))["shouldWarn"],
            false,
            "an older success never overrides a newer one"
        );
    }

    /// #s771: a stop that closes the source between a read's ticket and its resolving the source
    /// drops what the read finds there.
    #[test]
    fn a_stop_while_a_read_finds_its_source_drops_the_read() {
        let source = Fake::new(Ok(usage(92_000, 0))) as Arc<dyn ReceiptSource>;
        let watch = ReceiptWatch::default();
        watch.read(&|| {
            watch.clear();
            Some(source.clone())
        });
        assert_eq!(watch.json(Some(&source)), Value::Null);
    }

    /// #s771: a reading is served only while its own source is native mode's current one.
    #[test]
    fn a_reading_of_another_source_is_never_served() {
        let (old, new) = (
            Fake::new(Ok(usage(0, 0))) as Arc<dyn ReceiptSource>,
            Fake::new(Ok(usage(0, 0))) as Arc<dyn ReceiptSource>,
        );
        let watch = ReceiptWatch::default();
        watch.store(watch.ticket(), &old, Ok(usage(93_000, 0)));
        assert_eq!(watch.json(Some(&old))["actionIdentities"], 93_000);
        assert_eq!(watch.json(Some(&new)), Value::Null);
        assert_eq!(watch.json(None), Value::Null);
    }

    /// #s771: a reading the clock has not renewed in three intervals is served as stale.
    #[test]
    fn an_old_reading_is_served_as_stale() {
        let source = Fake::new(Ok(usage(1, 0))) as Arc<dyn ReceiptSource>;
        let watch = ReceiptWatch::default();
        watch.read(&|| Some(source.clone()));
        assert_eq!(watch.json(Some(&source))["stale"], false);
        let old = Instant::now()
            .checked_sub(RECEIPT_STALE_AFTER + Duration::from_secs(1))
            .unwrap();
        watch.state.lock().unwrap().latest.as_mut().unwrap().clock = old;
        let reading = watch.json(Some(&source));
        assert_eq!(reading["stale"], true);
        assert!(reading["ageSeconds"].as_u64().unwrap() > RECEIPT_STALE_AFTER.as_secs());
    }

    /// #s426: a native build's body limits: its send, and the table's for the rest.
    #[test]
    fn a_native_build_reads_its_body_limits_from_the_table() {
        assert_eq!(body_limit("api/codex/send"), 12 * 1024 * 1024);
        assert_eq!(
            body_limit("api/send"),
            crate::routes::body_limit("api/send")
        );
        assert_eq!(body_limit("api/codex/start"), 64 * 1024);
    }

    /// #s421: Codex native mode's rows of docs/backend-contract.md are answered by the handler a
    /// native build serves, with its runtime inert (nothing is started). Beneath it is the
    /// session service's own static fallback, so a row native mode does not answer reads as that
    /// fallback's answer, as `routes`' test reads the rest of the index.
    #[test]
    fn the_contract_s_native_rows_are_answered_by_a_native_build() {
        let root = std::env::temp_dir().join(format!("cm-native-contract-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("static")).unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let runtime = NativeRuntime::new(RuntimeConfig {
            gateway: Config {
                endpoint: format!("ws://127.0.0.1:{port}"),
                allowed_roots: vec![root.clone()],
                state_path: root.join("receipts.sqlite3"),
            },
            binary: root.join("missing-codex"),
            home: root.join("codex-home"),
            log_path: root.join("native.log"),
        })
        .unwrap();
        let index = Arc::new(Index::new(root.clone(), root.join("state"), Vec::new()));
        let fallback = root.join("static");
        let legacy: RouteHandler = Arc::new(move |request: &Request| {
            claude_replay_html::service_routes(None, &fallback, request)
        });
        let serve = handler(
            legacy,
            runtime,
            index,
            claude_replay_html::PairLatch::with_token("t"),
        );
        let ask = |name: &str| -> Option<HttpResponse> {
            match serve(&Request {
                method: "GET",
                name,
                query: "",
                body: b"",
                authenticated: false,
                origin_ok: false,
                masked: false,
            }) {
                HttpReply::Buffered(reply) => Some(reply),
                HttpReply::Events(_) => None,
            }
        };
        let unanswered = |reply: &Option<HttpResponse>| {
            reply.as_ref().is_some_and(|r| {
                let text = String::from_utf8_lossy(&r.body);
                (r.code == "403 Forbidden" && text == "forbidden")
                    || (r.code == "404 Not Found" && text == "not found")
            })
        };
        assert!(
            unanswered(&ask("api/nonesuch")),
            "the check sees the fallback"
        );
        let rows = contract_index::rows(&contract_index::read());
        let native: Vec<_> = rows.iter().filter(|row| row.tier == "native").collect();
        assert!(native.len() >= 2, "the index lists native mode's prefixes");
        for row in native {
            let name = contract_index::probe(row, "", "");
            assert!(
                row.covers(&format!("/{name}")),
                "{}'s probe {name}",
                row.path
            );
            let reply = ask(&name);
            assert!(
                !unanswered(&reply),
                "the contract documents {}, and a native build does not answer it",
                row.path
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
