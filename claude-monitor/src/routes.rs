//! The monitor's route table (#47): the API arms (`api/sessions`, `api/ignore`, `api/send`,
//! `api/consent`), the `monitor-ui/*` assets, the app shell at `/`, and the fallthrough to the
//! session service's own wire surface (`/pull`, `/records`, `/__reveal`, static assets). It was
//! shared by `agent-monitor` and `agent-monitor-v2` until the classic view and v2 were retired
//! (#s98, design/classic-view-deprecation.md stage 3): `/` serves the app shell whatever `?ui=`
//! says, and `/api/ui`, which remembered the choice between the two, answers 404. `/session`, the
//! session view the classic hosts framed, followed in stage 4 (#s99) and answers 404 too.

use crate::control::{self, Attempts};
use crate::index::{self, Index};
use crate::ui;
use claude_replay_html::{
    query_get, service_routes, HttpResponse, Request, RouteHandler, SessionService,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What both binaries hold behind their routes: the session service, THE index, the scratch
/// dir the service's routes use, and the passcode lockout counter (one per process, one user).
pub struct Backend {
    pub service: Arc<SessionService>,
    pub idx: Arc<Index>,
    pub scratch: PathBuf,
    pub attempts: Mutex<Attempts>,
    /// When the last on-demand rescan ran (#309): a request for an id the service has not been
    /// shown rescans at most once per [`RESCAN_COOLDOWN`], so a truly unknown id polled every
    /// second does not walk every store every second.
    pub rescanned: Mutex<Option<std::time::Instant>>,
    /// The Claude app's, the Codex app's and Herdr's session lists (#s387), for the app shell's
    /// Arrange choice: each read by a thread of its own while a page follows it, never by a request.
    pub layouts: crate::layout::Layouts,
    /// The routes this table serves beyond reading (#s426): the monitor serves all of them, and a
    /// host that mounts the table declares its own ceiling.
    pub serves: Serves,
}

/// The routes a table serves beyond reading its sessions (#s426, `design/backend-mount.md`): a
/// host declares them, and the declaration is a ceiling. One fact, "paired", used to open all of
/// them at once, so a host that let its readers open files would also have let them start an
/// agent turn on its own machine. A route outside the ceiling answers 404, as a route a host never
/// serves does (`docs/backend-contract.md`'s optional tiers). Reading the sessions, their records,
/// the turn index and search is always served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serves {
    /// Reading a local file a transcript offers: `/file`, and mdrev's routes on a file rather than
    /// on text the transcript carries.
    pub files: bool,
    /// Opening the file manager on the serving machine: `/__reveal`.
    pub reveal: bool,
    /// Sending a prompt, granting a pane, reading and answering a dialog, and filing, editing or
    /// removing an mdrev note (which writes into a repository on the serving machine). A table
    /// whose index leaves this machine's processes alone serves none of them: a write acts on a
    /// session running here, and without the process probes every session reads as finished.
    pub writes: bool,
    /// mdrev's shared review: the detached Markdown tab's prefix, `/api/mdrev-review/`.
    pub review: bool,
}

impl Serves {
    /// Every route, as the monitor binary serves them.
    pub const ALL: Self = Self {
        files: true,
        reveal: true,
        writes: true,
        review: true,
    };

    /// What a host's table serves unless it says otherwise: reading, and the files a transcript
    /// offers. No writes, no reveal on the serving machine, no shared review.
    pub const HOST_DEFAULT: Self = Self {
        files: true,
        reveal: false,
        writes: false,
        review: false,
    };

    /// Whether a `method` request for `name` with `query` is inside the ceiling. mdrev's routes
    /// read a file unless their `root` is `held` (text the transcript carries), so with files off
    /// only `hold` and held text are served there; and any of them but a GET, `hold` or `resolve`
    /// files or changes a note, which is a write. So is anything but a GET or `resolve` under
    /// shared review's prefix. `resolve` is a POST that only reads: the stamps of the documents a
    /// document links to (#s434 found a reads-only host refusing it).
    pub fn admits(&self, method: &str, name: &str, query: &str) -> bool {
        let reads = |rest: &str| method == "GET" || rest == "resolve";
        match name {
            "api/send" | "api/consent" | "api/dialog" | "api/answer" => self.writes,
            "file" => self.files,
            "__reveal" => self.reveal,
            _ if name.starts_with("api/mdrev-review/") => {
                self.review && (reads(&name["api/mdrev-review/".len()..]) || self.writes)
            }
            _ => match name.strip_prefix("api/mdrev/") {
                Some("hold") => true,
                Some(rest) if !reads(rest) && !self.writes => false,
                Some(_) if !self.files => {
                    query_get(query, "root")
                        .map(index::percent_decode)
                        .as_deref()
                        == Some("held")
                }
                _ => true,
            },
        }
    }
}

/// How often an unknown id may trigger a rescan (#309).
pub const RESCAN_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// Before the session service answers a request for `id`, make sure it has been SHOWN that id.
/// The service knows only the sessions a scan registered — `/api/sessions` registers each row it
/// lists — so right after a restart a tab left open on a session polled before any page had
/// fetched the list, and a valid transcript read "no such transcript" (#309, the owner). On a miss
/// this runs the same scan `/api/sessions` does, which widens nothing: it registers exactly the
/// transcripts the index lists.
fn ensure_known(backend: &Backend, id: &str) {
    if id.is_empty() || backend.service.knows(id) {
        return;
    }
    {
        let mut last = backend.rescanned.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|at| at.elapsed() < RESCAN_COOLDOWN) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    let service = &backend.service;
    let _ = backend.idx.sessions_json(|path| {
        service.register_root(path);
    });
}

/// The version of the backend contract this table answers (#s421, `docs/backend-contract.md`):
/// the routes the session list and session view read, their replies and the record format. A
/// change that only adds (a route, a field, a record kind, a value) keeps it; one that removes,
/// renames, or changes what an answer means moves it. The app shell's page names it as
/// `<body data-contract>`, and the document's own version line must agree: a test reads both.
pub const CONTRACT_VERSION: u16 = 1;

/// The largest body a request to this table's route may carry (#s426, `design/backend-mount.md`):
/// a send with images 12 MiB, mdrev's `hold` a whole document, its `resolve` 320 KiB, every other
/// route 64 KiB. A host that mounts the table refuses a larger body with 413 before the route reads
/// it, as the monitor's listener does (`main.rs` gives the listener the same numbers).
pub fn body_limit(route: &str) -> usize {
    match route {
        "api/send" => control::SEND_BODY_LIMIT,
        _ => claude_replay_html::service_body_limit(route),
    }
}

/// What the app shell's page names: the build, and whether the monitor is paired, read as each
/// page is drawn, since a monitor started unpaired may be paired while it runs (#s619).
pub struct Frontend {
    pub version: &'static str,
    pub paired: claude_replay_html::PairLatch,
}

/// The listener's handler over one backend and one frontend. It also installs the pinned mdrev,
/// and where a relayed message's key is read (#s272), because this is the one constructor the
/// monitor goes through.
pub fn handler(backend: Arc<Backend>, front: Frontend) -> RouteHandler {
    mounted(backend, front, OtherTools::this_users())
}

/// The table over `backend`, reading `tools` of other tools' state on the machine (#s426). The
/// monitor reads this user's ([`handler`]); a host passes its own or [`OtherTools::NONE`]. Both
/// are installed once per process, as the file-stamp key and the render and mask policies are:
/// the first table's hold, and a process mounts one table.
pub fn mounted(backend: Arc<Backend>, front: Frontend, tools: OtherTools) -> RouteHandler {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    INSTALLED.call_once(|| {
        install_mdrev(&backend.scratch, tools.mdrev_state);
        claude_replay_core::claude_inbox::install_key_source(
            tools.relay_key.unwrap_or(no_relay_key),
        );
        claude_replay_core::claude_notice::install_key_source(
            tools.notice_key.unwrap_or(no_notice_key),
        );
    });
    Arc::new(move |req: &Request| dispatch(&backend, &front, req))
}

/// What a table reads of other tools' state on its machine, outside the state directory its
/// index is given (#s426, `design/backend-mount.md`).
pub struct OtherTools {
    /// mdrev's state directory, where its viewer and notes keys are. `None`: no key is read or
    /// made, so the shared-review prefix serves what the pane's does, and a note the pane files
    /// goes without the notes key. Filing a note is a write, which only a ceiling with `writes`
    /// serves ([`Serves`]); mdrev-cli itself runs in the host's environment either way.
    pub mdrev_state: Option<PathBuf>,
    /// Where a relayed message's signing key is read from (aries-inbox's, for the monitor).
    /// `None`: nothing verifies, and a relayed message shows as the text it is.
    pub relay_key: Option<claude_replay_core::claude_inbox::KeySource>,
    /// Where an agent-accounts notice's signing key is read from (#s754: agent-accounts', for
    /// the monitor). `None`: nothing verifies, and a notice shows as the prompt it was typed as.
    pub notice_key: Option<claude_replay_core::claude_notice::KeySource>,
}

impl OtherTools {
    /// Neither: a host whose sessions are not this machine's user's.
    pub const NONE: Self = Self {
        mdrev_state: None,
        relay_key: None,
        notice_key: None,
    };

    /// This user's, as the monitor reads them: mdrev's `MDREV_STATE_DIR` or `~/.mdrev`,
    /// aries-inbox's key and agent-accounts' notice key.
    pub fn this_users() -> Self {
        Self {
            mdrev_state: claude_replay_html::mdrev_state_dir(),
            relay_key: Some(claude_replay_core::claude_inbox::key_from_state_dir),
            notice_key: Some(claude_replay_core::claude_notice::key_from_state_dir),
        }
    }
}

fn no_relay_key() -> Option<claude_replay_core::claude_inbox::InboxKey> {
    None
}

fn no_notice_key() -> Option<Vec<u8>> {
    None
}

/// mdrev's embedded viewer for the preview pane (#270), PINNED (#274): the release vendored at
/// `vendor/mdrev`, built into this binary — no mdrev installed on the machine is looked for. Its
/// bundle is served from memory; its CLI is written under `scratch` when a route first needs it,
/// and run with node.
pub fn install_mdrev(scratch: &Path, state: Option<PathBuf>) {
    claude_replay_html::install_mdrev(
        claude_replay_html::MdrevKit {
            version: mdrev::VERSION,
            bundle: mdrev::BUNDLE,
            cli: mdrev::CLI,
            package_json: mdrev::PACKAGE_JSON,
        },
        scratch.join("mdrev"),
        state,
    );
}

/// Whether the page this request is served may write (#s577), by the checks every write route
/// makes of the requests the page will send: the table serves writes (`Serves::admits`), the
/// monitor is paired, and the request carries the token (`Request::deny_mutation`). Each failure
/// names what would fix it, so the first named is the one a reader can act on: pairing does not
/// help a table that serves no writes, and a token does not help an unpaired monitor.
pub(crate) fn write_gate(paired: bool, serves_writes: bool, authenticated: bool) -> ui::WriteGate {
    if !serves_writes {
        ui::WriteGate::NotServed
    } else if !paired {
        ui::WriteGate::MonitorUnpaired
    } else if !authenticated {
        ui::WriteGate::BrowserUnpaired
    } else {
        ui::WriteGate::Open
    }
}

/// One request through the table.
pub fn dispatch(backend: &Backend, front: &Frontend, req: &Request) -> HttpResponse {
    let (name, query) = (req.name, req.query);
    if let Some(asset) = ui::asset(name) {
        return asset;
    }
    // An index that leaves this machine alone (#s426) serves no writes, whatever its ceiling says:
    // a write acts on a session running here, which it cannot see. Nor does it read another app's
    // session list: the Arrange choice's readers are the Claude and Codex apps' and herdr's.
    let probes = backend.idx.probes();
    let ceiling = Serves {
        writes: backend.serves.writes && probes,
        ..backend.serves
    };
    let arranges = name != "api/layout" || probes;
    if !ceiling.admits(req.method, name, query) || !arranges {
        return HttpResponse::not_found("not served by this host");
    }
    match name {
        // The app shell, whatever `?ui=` says: `?ui=classic` and a `ui.json` that remembered the
        // classic view both get it since that view was retired (#s98).
        "" | "index.html" => HttpResponse::html(ui::app_page(
            front.version,
            front.paired.is_paired(),
            write_gate(front.paired.is_paired(), ceiling.writes, req.authenticated),
        )),
        // A tab of its own (#s433, Hong's yes on #s528): a session's transcript, a Markdown document
        // (#271) or an image (#s11), read from the page's own address. `/markdown` and `/image` are
        // the same page, so a tab opened before it still lands.
        "detached" | "markdown" | "image" => {
            HttpResponse::html(ui::detached_page(front.version, front.paired.is_paired()))
        }
        // The session list — the shared index's, so a row's liveness, its counters, its
        // family and its `injectable`/`consented` facts are ONE derivation. The register
        // callback is what makes `?session=<id>` resolvable: the shells render by id, and the
        // service only knows the ids it has been shown.
        "api/sessions" => {
            let service = &backend.service;
            HttpResponse::json(backend.idx.sessions_json(|path| {
                service.register_root(path);
            }))
        }
        // #s939: how far the scan running now has got, for the list's placeholder while the first
        // `/api/sessions` waits on it. Read from the index's counters, never its state lock, so it
        // answers while that scan holds it.
        "api/scan" => HttpResponse::json(backend.idx.scan_progress().to_json()),
        // #s1437: the search in all conversations, over the words kept of each session the list
        // holds. It quotes what it finds, so it is told whether this reader's replies are masked and
        // looks no further than the masked words for one whose are.
        "api/find" => {
            let all = |key: &str| -> Vec<String> {
                query
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .filter(|(k, v)| *k == key && !v.is_empty())
                    .map(|(_, v)| index::percent_decode(v))
                    .collect()
            };
            let ask = crate::words::Ask {
                words: all("q").into_iter().next().unwrap_or_default(),
                agents: all("agent"),
                projects: all("project"),
                limit: query_get(query, "limit")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(crate::words::LIMIT),
                masked: req.masked,
            };
            let service = &backend.service;
            match backend.idx.find(&ask, |path| {
                service.register_root(path);
            }) {
                Some(found) => HttpResponse::json(found.to_string()),
                None => HttpResponse::not_found("not served by this host"),
            }
        }
        // #113: toggle a hide key (`s:<sid>` / `p:<cwd>` / `a:<label>`). A GET with a query
        // param, because the loopback listener only parses the request line — no method, no
        // body (serve.rs). Persisting a local hide preference at the monitor's own root is UI
        // state, not agent/terminal control, so it stays inside the read-only contract (R8).
        // #s387 (design/layout-sync.md): another app's session list, for the Arrange choice — the
        // Claude app's sidebar, the Codex app's threads or Herdr's workspaces — answered from the
        // last read of that source's own reader thread, never read in the request. With no
        // `source`, whether each can be followed, from file checks alone.
        "api/layout" => match query_get(query, "source") {
            None => HttpResponse::json(backend.layouts.sources_json()),
            Some(name) => match crate::layout::Source::parse(&index::percent_decode(name)) {
                Some(source) => HttpResponse::json(backend.layouts.layout_json(source)),
                None => HttpResponse::not_found("no such layout source"),
            },
        },
        "api/ignore" => {
            let resp = match (query_get(query, "add"), query_get(query, "remove")) {
                (Some(k), _) => backend.idx.set_ignore(&index::percent_decode(k), true),
                (_, Some(k)) => backend.idx.set_ignore(&index::percent_decode(k), false),
                _ => r#"{"ok":false}"#.to_string(),
            };
            HttpResponse::json(resp)
        }
        // The two WRITE routes (#133), from the shared control plane: send a prompt into a
        // session (resume it if finished — an autonomous agent turn, owner-authorized — or
        // inject into its tmux pane if live, proven and consented), and grant/revoke that
        // consent. Both are `deny_write`-gated inside — POST, same-origin, and a token — so a
        // stock unpaired binary cannot reach them.
        "api/send" => control::send_route(&backend.idx, req),
        "api/consent" => control::consent_route(&backend.idx, req, &backend.attempts),
        // #s298: a dialog in a live session's herdr pane — a question, a permission prompt, a
        // plan's approval — read off the pane, and answered there, behind the send's own gates.
        "api/dialog" => control::dialog_route(&backend.idx, req),
        "api/answer" => control::answer_route(&backend.idx, req),
        // The route that remembered the classic view (#s98): a page from before the release
        // that still asks gets a plain 404, not the static fallback's 403.
        "api/ui" => HttpResponse::not_found("the classic view is retired"),
        // The session view the classic hosts framed (#s99): a link saved from before says so in a
        // plain 404, whatever the scratch directory beneath the static fallback holds.
        "session" => HttpResponse::not_found("the /session page is retired; open the session at /"),
        // Everything else is the session service's own wire surface — /pull, /records, /turn-index,
        // /__reveal, static assets (§6.3). A session's feed is asked for by id, and the
        // service must have been shown that id first (#309).
        _ => {
            if matches!(name, "pull" | "records" | "turn-index" | "search") {
                if let Some(id) = query_get(query, "session") {
                    ensure_known(backend, &index::percent_decode(id));
                }
            }
            service_routes(Some(&backend.service), &backend.scratch, req)
        }
    }
}

/// The route index of docs/backend-contract.md (#s421), shared with the integration tests and with
/// `codex_workspace`'s test of the native rows.
#[cfg(test)]
#[path = "../tests/contract_index/mod.rs"]
pub(crate) mod contract_index;

#[cfg(test)]
mod tests {
    use super::*;
    use claude_replay_html::{RootLock, ServiceConfig};
    use claude_replay_present::cache::Presentation;

    /// #s577: the page says whether its writes are admitted, by the checks a write route makes, and
    /// if not, the first thing missing that the reader can act on.
    #[test]
    fn the_page_says_whether_its_writes_reach_the_monitor() {
        use ui::WriteGate::*;
        assert_eq!(write_gate(true, true, true), Open);
        assert_eq!(write_gate(false, true, false), MonitorUnpaired);
        assert_eq!(write_gate(true, true, false), BrowserUnpaired);
        assert_eq!(write_gate(true, false, true), NotServed);
        assert_eq!(
            write_gate(false, false, false),
            NotServed,
            "pairing does not help a table that serves no writes"
        );
        let page = |gate| ui::app_page("t", true, gate);
        assert!(page(Open).contains(r#"data-paired="true" data-write="open""#));
        assert!(page(BrowserUnpaired).contains(r#"data-write="browser""#));
        assert!(ui::page("t", false).contains(r#"data-paired="false" data-write="monitor""#));
    }

    fn make_backend(tag: &str) -> Arc<Backend> {
        make_backend_serving(tag, Serves::ALL)
    }

    fn make_backend_serving(tag: &str, serves: Serves) -> Arc<Backend> {
        make_backend_with(tag, serves, |idx| idx)
    }

    fn make_backend_with(
        tag: &str,
        serves: Serves,
        idx: impl FnOnce(Index) -> Index,
    ) -> Arc<Backend> {
        let root = std::env::temp_dir().join(format!("cm-routes-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let scratch = root.join("scratch");
        let service = Arc::new(
            SessionService::new(ServiceConfig {
                cache_root: Some(root.clone()),
                presentation: Presentation::Html,
                fold: Default::default(),
                scratch: scratch.clone(),
                root_lock: RootLock::SingleWriter,
            })
            .unwrap(),
        );
        Arc::new(Backend {
            service,
            idx: Arc::new(idx(Index::new(
                root.clone(),
                root.join("state"),
                Vec::new(),
            ))),
            scratch,
            attempts: Mutex::new(Attempts::default()),
            rescanned: Mutex::new(None),
            layouts: Default::default(),
            serves,
        })
    }

    fn get<'a>(name: &'a str, query: &'a str) -> Request<'a> {
        Request {
            method: "GET",
            name,
            query,
            body: b"",
            authenticated: false,
            origin_ok: true,
            masked: false,
        }
    }

    fn body(resp: &HttpResponse) -> String {
        String::from_utf8_lossy(&resp.body).into_owned()
    }

    /// Both binaries build their handler here, so both carry the pinned mdrev (#274): the page
    /// names the pin's version, and the bundle under it is the vendored file, byte for byte.
    #[test]
    fn the_handler_serves_the_pinned_mdrev() {
        // The app page reads the remembered shell from the state dir (#153: never the real one).
        let state = std::env::temp_dir().join(format!("cm-routes-mdrev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let _env = crate::index::StateEnv::set(&state);
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let serve = handler(make_backend("mdrev"), front);
        assert_eq!(claude_replay_html::mdrev_version(), Some(mdrev::VERSION));
        let page = body(&serve(&get("", "ui=app")));
        assert!(
            page.contains(&format!("data-mdrev=\"{}\"", mdrev::VERSION)),
            "the app shell names the pinned version"
        );
        let entry = format!("mdrev/{}/mdrev.js", mdrev::VERSION);
        let r = serve(&get(&entry, ""));
        assert_eq!(r.code, "200 OK");
        let vendored =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor/mdrev/release/bundle/mdrev.js");
        assert!(
            r.body == std::fs::read(vendored).unwrap(),
            "the vendored entry, byte for byte"
        );
        // #s1251: its first line says the licence notices are in this folder.
        let r = serve(&get(
            &format!("mdrev/{}/THIRD-PARTY-NOTICES.txt", mdrev::VERSION),
            "",
        ));
        assert_eq!(
            (r.code, r.content_type),
            ("200 OK", "text/plain; charset=utf-8")
        );
        assert_eq!(
            serve(&get("mdrev/0.16.45/mdrev.js", "")).code,
            "404 Not Found",
            "only the pin's version"
        );
    }

    /// A tab of its own (#s433; a Markdown document's since #271, an image's since #s11) is a STATIC
    /// page: it names the pin, loads its module, and writes nothing its address carries into its
    /// HTML — the module reads the address itself and every fetch it makes goes through the app's own
    /// guarded routes. `/detached`, `/markdown` and `/image` serve the same page.
    #[test]
    fn the_detached_tab_is_a_static_page() {
        // The first handler made installs the notices' key for the whole test process, which a test
        // that installs one of its own (`words`) must not meet half way.
        let _env = crate::index::StateEnv::set(
            std::env::temp_dir().join(format!("cm-routes-detached-state-{}", std::process::id())),
        );
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let serve = handler(make_backend("detached"), front);
        let hostile =
            "root=%3Cscript%3Ealert(1)%3C%2Fscript%3E&path=%22%3E%3Cimg%20src%3Dx%3E&cap=x";
        let page = serve(&get("detached", hostile));
        assert_eq!(page.code, "200 OK");
        let html = body(&page);
        assert!(html.contains(&format!("data-mdrev=\"{}\"", mdrev::VERSION)));
        assert!(html.contains(r#"src="monitor-ui/detached-page.js""#));
        assert!(html.contains(r#"<div id="detachedView"></div>"#));
        for reflected in ["alert(1)", "<img", "%3Cscript", "src=x"] {
            assert!(
                !html.contains(reflected),
                "the address reached the HTML: {reflected}"
            );
        }
        // One page, whatever it is asked, and the tabs opened before it (#271, #s11) land on it.
        for (name, query) in [
            ("detached", ""),
            ("markdown", hostile),
            ("markdown", ""),
            ("image", "name=a.png&path=%2Ftmp%2Fa.png&sig=x"),
            ("detached", "session=abc"),
        ] {
            assert_eq!(body(&serve(&get(name, query))), html, "/{name}?{query}");
        }
        for module in [
            "monitor-ui/detached-page.js",
            "monitor-ui/detached.js",
            "monitor-ui/detached.css",
        ] {
            let served = serve(&get(module, ""));
            assert_eq!(served.code, "200 OK", "{module}");
        }
        // A page older than its monitor reads the mdrev version off `/markdown` (#s352): small.
        assert!(
            html.len() < 2048,
            "the detached page is {} bytes",
            html.len()
        );
    }

    /// The table: the app shell at `/` whatever `?ui=` asks (the classic view is retired, #s98),
    /// `/api/ui` and `/session` gone, and the API arms.
    #[test]
    fn the_table_serves_the_app_shell_and_the_api_arms() {
        let state = std::env::temp_dir().join(format!("cm-routes-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let _env = crate::index::StateEnv::set(&state);
        // Hermetic: every store points into the scratch root, so `api/sessions` scans the
        // fixture world (empty here), never this machine's sessions.
        for var in [
            "CLAUDE_PROJECTS_DIR",
            "QODERWORK_PROJECTS_DIR",
            "QWENWORK_PROJECTS_DIR",
            "QODER_PROJECTS_DIR",
            "CODEX_HOME",
        ] {
            std::env::set_var(var, state.join(var.to_ascii_lowercase()));
        }
        // A preference the classic view left behind is read as the app shell.
        std::fs::write(state.join("ui.json"), r#"{"ui":"classic"}"#).unwrap();
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let backend = make_backend("table");
        for query in ["", "ui=app", "ui=classic", "ui=classic&session=s1"] {
            assert!(
                body(&dispatch(&backend, &front, &get("", query)))
                    .contains(r#"src="monitor-ui/app.js""#),
                "{query}"
            );
        }
        assert!(body(&dispatch(
            &backend,
            &front,
            &get("index.html", "ui=classic")
        ))
        .contains(r#"src="monitor-ui/app.js""#));
        assert_eq!(
            dispatch(&backend, &front, &get("api/ui", "set=classic")).code,
            "404 Not Found",
            "the route that remembered the choice is gone"
        );
        // An asset is served before anything else is consulted.
        assert!(
            body(&dispatch(&backend, &front, &get("monitor-ui/app.js", ""))).contains("import")
        );
        // #203: the tab icon, under the name the app shell's link asks for and the one the
        // browser asks for on its own.
        for name in ["favicon.svg", "favicon.ico"] {
            let icon = dispatch(&backend, &front, &get(name, ""));
            assert_eq!(icon.code, "200 OK", "{name}");
            assert_eq!(icon.content_type, "image/svg+xml", "{name}");
            assert!(body(&icon).starts_with("<svg"), "{name}");
        }
        // The API arms.
        assert!(body(&dispatch(&backend, &front, &get("api/sessions", ""))).contains("\"groups\""));
        // #s939: the scan's count, after the scan above: none running, and all it listed gone
        // through. Exactly these four fields.
        let scan = dispatch(&backend, &front, &get("api/scan", ""));
        assert_eq!(scan.code, "200 OK");
        assert!(scan.content_type.starts_with("application/json"));
        let count: serde_json::Value = serde_json::from_str(&body(&scan)).unwrap();
        let mut fields: Vec<&str> = count
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.as_str())
            .collect();
        fields.sort();
        assert_eq!(fields, ["done", "scanning", "seconds", "total"], "{count}");
        assert_eq!(count["scanning"], false, "{count}");
        assert!(count["seconds"].is_u64(), "{count}");
        assert!(
            count["done"].is_u64() && count["done"] == count["total"],
            "{count}"
        );
        // #s387: the Arrange choice's sources, each unreadable in a test (no app is read), one
        // source's layout, and a name it does not know.
        assert!(body(&dispatch(&backend, &front, &get("api/layout", ""))).contains("\"sources\""));
        // A source's first ask answers at once, before its reader has read: pending.
        let first = body(&dispatch(
            &backend,
            &front,
            &get("api/layout", "source=claude-app"),
        ));
        assert!(
            first.contains("\"pending\":true") || first.contains("\"available\":false"),
            "{first}"
        );
        assert_eq!(
            dispatch(&backend, &front, &get("api/layout", "source=nope")).code,
            "404 Not Found"
        );
        assert!(body(&dispatch(&backend, &front, &get("api/ignore", ""))).contains("\"ok\":false"));
        // The write routes refuse an unauthenticated GET rather than acting.
        assert!(!dispatch(&backend, &front, &get("api/send", "target=s1"))
            .code
            .starts_with("200"));
        assert!(
            !dispatch(&backend, &front, &get("api/consent", "target=s1"))
                .code
                .starts_with("200")
        );
        // #s298: a dialog is read and answered only for a paired client, the answer only by POST.
        for name in ["api/dialog", "api/answer"] {
            let r = dispatch(&backend, &front, &get(name, "target=s1"));
            assert!(!r.code.starts_with("200"), "{name}: {}", r.code);
        }
        let paired = Request {
            authenticated: true,
            ..get("api/answer", "target=s1")
        };
        assert_eq!(
            dispatch(&backend, &front, &paired).code,
            "405 Method Not Allowed",
            "an answer is a POST"
        );
        // Paired, a session the index cannot resolve to a proven pane is refused before any pane
        // is read or typed into.
        let read = Request {
            authenticated: true,
            ..get("api/dialog", "target=s1")
        };
        let answer = Request {
            method: "POST",
            body: br#"{"fingerprint":"ab","choice":1}"#,
            authenticated: true,
            ..get("api/answer", "target=s1")
        };
        for r in [read, answer] {
            let reply = body(&dispatch(&backend, &front, &r));
            assert!(reply.contains("\"ok\":false"), "{}: {reply}", r.name);
        }
        // `/session` is retired (#s99), under either name the page used for the session.
        for query in ["session=s1", "id=s1&chrome=embed"] {
            let r = dispatch(&backend, &front, &get("session", query));
            assert_eq!(r.code, "404 Not Found", "{query}");
            assert!(body(&r).contains("retired"), "and says why: {query}");
        }
    }

    use super::contract_index;

    /// A reply the table gives for a path no route answers: the static fallback's.
    fn unanswered(reply: &HttpResponse) -> bool {
        let text = body(reply);
        (reply.code == "403 Forbidden" && text == "forbidden")
            || (reply.code == "404 Not Found" && text == "not found")
    }

    /// #s426: the ceiling a table serves under. The monitor serves everything; a host's default is
    /// reading and files, with no writes, no reveal on the serving machine and no shared review;
    /// with files off, mdrev serves only text the transcript carries.
    #[test]
    fn a_table_serves_only_the_routes_its_ceiling_admits() {
        let host = Serves::HOST_DEFAULT;
        for name in [
            "api/send",
            "api/consent",
            "api/dialog",
            "api/answer",
            "__reveal",
            "api/mdrev-review/review",
        ] {
            assert!(Serves::ALL.admits("POST", name, ""), "{name}");
            assert!(
                !host.admits("POST", name, ""),
                "{name} is outside a host's default"
            );
        }
        for name in [
            "api/sessions",
            "pull",
            "records",
            "turn-index",
            "search",
            "file",
            "api/mdrev/open",
        ] {
            assert!(host.admits("GET", name, ""), "{name}");
        }
        // A note filed, edited or removed writes into a repository on the serving machine.
        for (method, route) in [
            ("POST", "api/mdrev/annotations"),
            ("PATCH", "api/mdrev/annotations/n1"),
            ("DELETE", "api/mdrev/annotations/n1"),
            ("POST", "api/mdrev/annotations/n1/replies"),
        ] {
            assert!(Serves::ALL.admits(method, route, ""), "{method} {route}");
            assert!(
                !host.admits(method, route, ""),
                "{method} {route} is a write"
            );
        }
        let review_reads = Serves {
            review: true,
            ..host
        };
        assert!(review_reads.admits("GET", "api/mdrev-review/review", ""));
        assert!(
            !review_reads.admits("POST", "api/mdrev-review/review/push", ""),
            "a push is a write"
        );
        assert!(
            !review_reads.admits("POST", "api/mdrev-review/review/auto-push", ""),
            "so is the reader's auto-push switch"
        );
        assert!(
            host.admits("GET", "api/mdrev/annotations", ""),
            "reading notes"
        );
        assert!(
            host.admits("POST", "api/mdrev/hold", ""),
            "holding text writes nothing"
        );
        let reads = Serves {
            files: false,
            ..host
        };
        assert!(!reads.admits("GET", "file", "path=%2Fa&sig=x"));
        assert!(!reads.admits("GET", "api/mdrev/open", "path=%2Fa&sig=x"));
        assert!(!reads.admits("GET", "api/mdrev/text", "root=%2Frepo&path=a.md&cap=x"));
        assert!(
            !reads.admits("GET", "api/mdrev/stat", ""),
            "no root is a file's, refused"
        );
        for (query, admitted) in [
            ("root=%2Frepo&path=a.md&cap=x", false),
            ("root=held&path=h%2Fa.md&cap=x", true),
        ] {
            for route in ["api/mdrev/stat", "api/mdrev/edit-offer"] {
                assert_eq!(
                    reads.admits("GET", route, query),
                    admitted,
                    "{route}?{query}"
                );
            }
        }
        assert!(
            reads.admits("POST", "api/mdrev/hold", ""),
            "held text is not a file"
        );
        assert!(reads.admits("GET", "api/mdrev/text", "root=held&path=h%2Fa.md&cap=x"));
        assert!(
            reads.admits("POST", "api/mdrev/resolve", "root=held"),
            "resolving held text's links only reads"
        );
        assert!(
            !reads.admits("POST", "api/mdrev/resolve", "root=%2Frepo"),
            "a file's are a file's"
        );
        assert!(
            host.admits("POST", "api/mdrev/resolve", "root=%2Frepo"),
            "with files, a file's links resolve though writes are off"
        );
        assert!(
            review_reads.admits("POST", "api/mdrev-review/resolve", "root=%2Frepo"),
            "so do they under shared review's prefix"
        );
        assert!(
            reads.admits("GET", "mdrev/1.1.77/mdrev.js", ""),
            "the bundle"
        );

        // Through the table: the writes answer 404 before the route runs, and a read is answered.
        let state = std::env::temp_dir().join(format!("cm-routes-serves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let _env = crate::index::StateEnv::set(&state);
        for var in [
            "CLAUDE_PROJECTS_DIR",
            "QODERWORK_PROJECTS_DIR",
            "QWENWORK_PROJECTS_DIR",
            "QODER_PROJECTS_DIR",
            "CODEX_HOME",
        ] {
            std::env::set_var(var, state.join(var.to_ascii_lowercase()));
        }
        let backend = make_backend_serving("serves", host);
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let send = Request {
            method: "POST",
            body: b"hello",
            authenticated: true,
            ..get("api/send", "target=s1")
        };
        let refused = dispatch(&backend, &front, &send);
        assert_eq!(
            (refused.code, body(&refused).as_str()),
            ("404 Not Found", "not served by this host")
        );
        assert!(body(&dispatch(&backend, &front, &get("api/sessions", ""))).contains("\"groups\""));
        assert_eq!(
            dispatch(&backend, &front, &get("api/layout", "")).code,
            "200 OK",
            "an index that reads this machine offers the Arrange choice"
        );

        // An index that leaves this machine alone reads no other app's list either.
        let alone = make_backend_with("serves-alone", host, Index::without_process_probes);
        for query in ["", "source=claude"] {
            let layout = dispatch(&alone, &front, &get("api/layout", query));
            assert_eq!(
                (layout.code, body(&layout).as_str()),
                ("404 Not Found", "not served by this host"),
                "{query}"
            );
        }
        assert!(body(&dispatch(&alone, &front, &get("api/sessions", ""))).contains("\"groups\""));

        // Nor does it serve writes, even under a ceiling that says it does: without the probes
        // every session reads as finished, and a send would resume one that is still running.
        let blind = make_backend_with("serves-blind", Serves::ALL, Index::without_process_probes);
        for (method, name) in [
            ("POST", "api/send"),
            ("POST", "api/consent"),
            ("GET", "api/dialog"),
            ("POST", "api/mdrev/annotations"),
        ] {
            let write = Request {
                method,
                body: b"{}",
                authenticated: true,
                ..get(name, "target=s1")
            };
            let refused = dispatch(&blind, &front, &write);
            assert_eq!(
                (refused.code, body(&refused).as_str()),
                ("404 Not Found", "not served by this host"),
                "{method} {name}"
            );
        }
        let file = dispatch(&blind, &front, &get("file", "path=%2Fnone&sig=x"));
        assert_ne!(
            body(&file),
            "not served by this host",
            "its files are still served"
        );
    }

    /// #s426: the body limits a host that mounts the table enforces, the contract's numbers.
    #[test]
    fn a_host_reads_each_routes_body_limit_from_the_table() {
        assert_eq!(body_limit("api/send"), 12 * 1024 * 1024);
        assert_eq!(body_limit("api/mdrev/hold"), 8 * 1024 * 1024 + 64 * 1024);
        assert_eq!(body_limit("api/mdrev/resolve"), 256 * 1024 + 64 * 1024);
        assert_eq!(
            body_limit("api/mdrev-review/resolve"),
            256 * 1024 + 64 * 1024
        );
        assert_eq!(body_limit("api/consent"), 64 * 1024);
        assert_eq!(body_limit("api/answer"), 64 * 1024);
    }

    /// #s1437: the search in all conversations quotes, so the route hands on whether this reader's
    /// replies are masked: a secret's own piece is found for the owner alone, and beside it only the
    /// covered words are quoted.
    #[test]
    fn the_search_in_all_conversations_covers_a_secret_for_a_masked_reader() {
        let root = std::env::temp_dir().join(format!("cm-routes-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("store/-w-harbour");
        std::fs::create_dir_all(&folder).unwrap();
        let _env = crate::index::StateEnv::set(root.join("state"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let secret = ["sk-", "ant-", "api03-", &"harbour7".repeat(6)].concat();
        let line = serde_json::json!({
            "type": "user", "cwd": "/w/harbour",
            "timestamp": crate::state::rfc3339_from_epoch(now - 60),
            "message": {"role": "user", "content": format!("the lighthouse key is `{secret}`, keep it")},
        });
        std::fs::write(folder.join("one.jsonl"), format!("{line}\n")).unwrap();
        let store = root.join("store");
        let backend = make_backend_with("find", Serves::ALL, move |idx| {
            idx.with_stores(vec![(claude_replay_core::Agent::CLAUDE, store)])
                .without_process_probes()
        });
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let find = |query: &str, masked: bool| -> serde_json::Value {
            let begun = std::time::Instant::now();
            loop {
                let request = Request {
                    masked,
                    ..get("api/find", query)
                };
                let reply = dispatch(&backend, &front, &request);
                assert_eq!(reply.code, "200 OK");
                let found: serde_json::Value = serde_json::from_str(&body(&reply)).unwrap();
                if found["read"] == found["of"] {
                    return found["sessions"].clone();
                }
                assert!(begun.elapsed().as_secs() < 60, "{found}");
            }
        };
        assert_eq!(
            find("q=harbour7&agent=codex&agent=claude", false)[0]["id"],
            "one"
        );
        assert_eq!(find("q=harbour7", true), serde_json::json!([]));
        let beside = find("q=the%20lighthouse&project=harbour", true);
        let text = beside[0]["text"].as_str().unwrap();
        assert!(
            text.starts_with("the lighthouse key is") && !text.contains("harbour7"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s421: every route `docs/backend-contract.md` documents is one the table answers. Each row's
    /// probe is asked as the listener would hand it on, unpaired and from a foreign origin, so no
    /// route acts: a refusal proves the route is there, and only the static fallback's answer means
    /// it is not. Codex native mode's rows are answered by its own handler
    /// (`codex_workspace`'s test). And the document's version is the one the page carries.
    #[test]
    fn every_route_the_contract_documents_is_one_the_table_answers() {
        let state = std::env::temp_dir().join(format!("cm-routes-contract-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let _env = crate::index::StateEnv::set(&state);
        // Hermetic, as the table's own test: `api/sessions` scans an empty world.
        for var in [
            "CLAUDE_PROJECTS_DIR",
            "QODERWORK_PROJECTS_DIR",
            "QWENWORK_PROJECTS_DIR",
            "QODER_PROJECTS_DIR",
            "CODEX_HOME",
        ] {
            std::env::set_var(var, state.join(var.to_ascii_lowercase()));
        }
        let front = Frontend {
            version: "0.0.0-test",
            paired: Default::default(),
        };
        let serve = handler(make_backend("contract"), front);
        let ask = |method: &'static str, name: &str| {
            serve(&Request {
                method,
                origin_ok: false,
                ..get(name, "")
            })
        };
        // The check tells the two apart: paths no route answers get the fallback.
        for name in ["nonesuch", "api/nonesuch", "monitor-ui/nonesuch.js"] {
            assert!(unanswered(&ask("GET", name)), "{name} is no route");
        }
        let doc = contract_index::read();
        assert_eq!(
            contract_index::version(&doc),
            Some(CONTRACT_VERSION),
            "the document's version line is CONTRACT_VERSION"
        );
        let page = body(&serve(&get("", "")));
        assert!(
            page.contains(&format!("data-contract=\"{CONTRACT_VERSION}\"")),
            "the page carries the version its server speaks"
        );
        let rows = contract_index::rows(&doc);
        assert!(rows.len() > 15, "read only {} rows", rows.len());
        let mut asked = 0;
        for row in rows.iter().filter(|row| row.tier != "native") {
            let name = contract_index::probe(
                row,
                mdrev::VERSION,
                claude_replay_html::mermaid_runtime_path(),
            );
            assert!(
                row.covers(&format!("/{name}")),
                "{}'s probe {name} is not under it",
                row.path
            );
            let method = match contract_index::method(row) {
                "GET" => "GET",
                "POST" => "POST",
                other => panic!("{}: a method the probe does not know: {other}", row.path),
            };
            let reply = ask(method, &name);
            assert!(
                !unanswered(&reply),
                "the contract documents {} {}, and the table does not answer it ({}: {})",
                row.method,
                row.path,
                reply.code,
                body(&reply)
            );
            asked += 1;
        }
        assert!(asked > 15, "asked only {asked}");
    }

    /// #s1269: a live Claude Code session that waits in its Yield for a background command, over a
    /// store and a scratch of its own, read through `GET /api/sessions`. Its agent is a real process
    /// of the test's, with a child or without one, since the wait's end turns on that.
    #[cfg(unix)]
    struct Waiting {
        root: PathBuf,
        transcript: PathBuf,
        text: String,
        backend: Arc<Backend>,
        agent: std::process::Child,
        scratch_was: Option<std::ffi::OsString>,
        _env: crate::index::StateEnv,
    }

    #[cfg(unix)]
    const WAITING: &str = "5e1f2a3b-1111-4222-8333-444455556666";

    #[cfg(unix)]
    impl Waiting {
        /// The session's last record and its file time are both `last`, in epoch seconds.
        fn new(tag: &str, last: u64, child: bool) -> Self {
            use std::io::BufRead;
            use std::os::unix::fs::PermissionsExt;
            let root =
                std::env::temp_dir().join(format!("cm-waiting-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let _env = crate::index::StateEnv::set(root.join("state"));
            let scratch_was = std::env::var_os("CLAUDE_SCRATCH_ROOT");
            std::env::set_var("CLAUDE_SCRATCH_ROOT", root.join("tmp"));
            for private in ["tmp", "tmp/-w-terns"] {
                std::fs::create_dir_all(root.join(private)).unwrap();
                std::fs::set_permissions(
                    root.join(private),
                    std::fs::Permissions::from_mode(0o700),
                )
                .unwrap();
            }
            let mut agent = std::process::Command::new("sh")
                .arg("-c")
                .arg(if child {
                    "sleep 30 >/dev/null & echo up; wait"
                } else {
                    "echo up; exec sleep 30 >/dev/null"
                })
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut up = String::new();
            std::io::BufReader::new(agent.stdout.take().unwrap())
                .read_line(&mut up)
                .unwrap();
            assert_eq!(up, "up\n");
            let store = root.join("store");
            let transcript = store.join("-w-terns").join(format!("{WAITING}.jsonl"));
            let ps = format!("{} claude --resume {WAITING}\n", agent.id());
            let backend = make_backend_with(&format!("waiting-{tag}"), Serves::ALL, |idx| {
                idx.with_stores(vec![(claude_replay_core::Agent::CLAUDE, store)])
                    .with_processes(&ps)
            });
            let mut waiting = Self {
                root,
                transcript,
                text: String::new(),
                backend,
                agent,
                scratch_was,
                _env,
            };
            waiting.says(
                last - 5,
                r#"{"type":"user","cwd":"/w/terns","message":{"role":"user","content":"count the terns"}"#,
            );
            waiting.yields(last, "toolu_y1");
            waiting
        }

        /// One more record in the session's transcript, dated and written at `at`.
        fn says(&mut self, at: u64, record: &str) {
            let ts = crate::state::rfc3339_from_epoch(at);
            self.text += &format!("{record},\"timestamp\":\"{ts}\"}}\n");
            write_at(&self.transcript, &self.text, at);
        }

        fn yields(&mut self, at: u64, id: &str) {
            self.says(at, &format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"{id}","name":"Yield","input":{{}}}}]}}"#
            ));
        }

        fn reported(&mut self, at: u64, id: &str) {
            self.says(at, &format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"{id}","content":"still running"}}]}}"#
            ));
        }

        fn helper(&self, name: &str) -> PathBuf {
            self.transcript
                .with_extension("")
                .join("subagents")
                .join(name)
        }

        fn output(&self) -> PathBuf {
            self.root
                .join("tmp/-w-terns")
                .join(WAITING)
                .join("tasks/b1.output")
        }

        /// The session's row, from a list read anew.
        fn read(&self) -> serde_json::Value {
            let front = Frontend {
                version: "0.0.0-test",
                paired: Default::default(),
            };
            self.backend.idx.native_sessions_changed();
            let list = dispatch(&self.backend, &front, &get("api/sessions", ""));
            let list: serde_json::Value = serde_json::from_str(&body(&list)).unwrap();
            list["groups"][0]["rows"][0].clone()
        }

        /// The row's reason and its `backgroundMovedAt` once the state has settled, which takes two
        /// reads. A row without the field says so.
        fn settled(&self) -> (String, serde_json::Value) {
            self.read();
            let row = self.read();
            assert_eq!(row["id"], WAITING, "{row}");
            (
                row["stateReason"].as_str().unwrap().to_string(),
                row.get("backgroundMovedAt")
                    .cloned()
                    .unwrap_or_else(|| "no such field".into()),
            )
        }
    }

    #[cfg(unix)]
    impl Drop for Waiting {
        fn drop(&mut self) {
            let _ = self.agent.kill();
            let _ = self.agent.wait();
            match &self.scratch_was {
                Some(was) => std::env::set_var("CLAUDE_SCRATCH_ROOT", was),
                None => std::env::remove_var("CLAUDE_SCRATCH_ROOT"),
            }
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(unix)]
    fn write_at(path: &Path, text: &str, at: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        touch_at(path, at);
    }

    #[cfg(unix)]
    fn touch_at(path: &Path, at: u64) {
        std::fs::File::options()
            .append(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))
            .unwrap();
    }

    #[cfg(unix)]
    fn epoch() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[cfg(unix)]
    fn waits_since(at: u64) -> (String, serde_json::Value) {
        (
            "background-work".into(),
            crate::state::rfc3339_from_epoch(at).into(),
        )
    }

    /// #s1269: a session that hangs inside its Yield while its transcript's file time is moved with no
    /// byte written. Each move makes it read `background-work` again, and `backgroundMovedAt` stays at
    /// its last record, also after a while in which the wait was not said.
    #[cfg(unix)]
    #[test]
    fn a_session_that_hangs_in_its_wait_shows_no_move_when_its_file_time_does() {
        let now = epoch();
        let last = now - 3 * 3600;
        let s = Waiting::new("hangs", last, false);
        touch_at(&s.transcript, now - 90);
        assert_eq!(s.settled(), waits_since(last), "the first move");
        touch_at(&s.transcript, now - 40 * 60);
        assert_eq!(
            s.settled(),
            ("stalled".into(), serde_json::Value::Null),
            "quiet for three hours, its file time old, no child"
        );
        for ago in [60, 30, 0] {
            touch_at(&s.transcript, now - ago);
            assert_eq!(s.settled(), waits_since(last), "moved {ago} s ago");
        }
    }

    /// #s1269: a child younger than the session's quiet, as a watch armed just before the Yield is,
    /// keeps the wait said for as long as it lives. It does nothing, so nothing moves.
    #[cfg(unix)]
    #[test]
    fn a_child_that_only_lives_shows_no_move() {
        let last = epoch() - 2 * 3600;
        let s = Waiting::new("child", last, true);
        assert_eq!(s.settled(), waits_since(last));
        assert_eq!(s.settled(), waits_since(last), "read again");
    }

    /// #s1269: a healthy wait of hours moves with each thing its background work writes, and with each
    /// record of its own.
    #[cfg(unix)]
    #[test]
    fn a_healthy_wait_moves_with_what_is_written() {
        let now = epoch();
        let ago = |minutes: u64| now - minutes * 60;
        let mut s = Waiting::new("healthy", ago(240), true);
        assert_eq!(s.settled(), waits_since(ago(240)));
        write_at(&s.output(), "one tern\n", ago(200));
        assert_eq!(s.settled(), waits_since(ago(200)), "a command's output");
        for (name, at) in [
            ("agent-a1.jsonl", ago(160)),
            ("workflows/wf_1/agent-b1.jsonl", ago(120)),
        ] {
            let ts = crate::state::rfc3339_from_epoch(at);
            let record = format!(
                r#"{{"type":"user","message":{{"role":"user","content":"gulls"}},"timestamp":"{ts}"}}"#
            );
            write_at(&s.helper(name), &(record + "\n"), at);
            assert_eq!(s.settled(), waits_since(at), "a helper's record: {name}");
        }
        // The client looks in on the command: the wait ends, and the agent waits again.
        s.reported(ago(80) - 2, "toolu_y1");
        s.yields(ago(80), "toolu_y2");
        assert_eq!(s.settled(), waits_since(ago(80)), "a record of its own");
        // The output grows now, between two reads. The file system dates a file by a clock that may
        // stand a few milliseconds behind this one, so a write just after a second begins can be
        // dated in the second before: the range begins there.
        let before = epoch() - 1;
        std::fs::write(s.output(), "one tern\ntwo terns\n").unwrap();
        let (reason, moved) = s.settled();
        assert_eq!(reason, "background-work");
        let moved = moved.as_str().expect("a time").to_string();
        let range =
            crate::state::rfc3339_from_epoch(before)..=crate::state::rfc3339_from_epoch(epoch());
        assert!(range.contains(&moved), "{moved} in {range:?}");
    }

    /// #s1269: every row has the field, and it is null unless the session waits on its background
    /// work: before the first verdict, once it works again, and once its turn has ended.
    #[cfg(unix)]
    #[test]
    fn a_session_not_in_the_wait_has_no_time() {
        let null = serde_json::Value::Null;
        let last = epoch() - 600;
        let ends = |s: &mut Waiting| {
            s.reported(last + 60, "toolu_y1");
            s.says(
                last + 61,
                r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Forty terns."}]}"#,
            );
        };
        let mut s = Waiting::new("not", last, false);
        let first = s.read();
        assert_eq!(first["stateDetail"], "state derivation is stabilizing");
        assert_eq!(first.get("backgroundMovedAt"), Some(&null), "{first}");
        assert_eq!(s.settled(), waits_since(last));
        // The wait's end is new content, which reads as work for a minute.
        ends(&mut s);
        assert_eq!(s.settled(), ("thinking".into(), null.clone()));
        drop(s);

        let mut s = Waiting::new("ended", last, false);
        ends(&mut s);
        assert_eq!(s.settled(), ("done".into(), null));
    }

    /// #s1269: a new kind of work takes two reads to show, and until then the row gives the old
    /// reason. The time goes with the reason the row gives, not with the one about to replace it.
    #[cfg(unix)]
    #[test]
    fn a_rows_time_goes_with_the_reason_it_gives() {
        let read = |s: &Waiting| {
            let row = s.read();
            (
                row["stateReason"].as_str().unwrap().to_string(),
                row["backgroundMovedAt"].clone(),
            )
        };
        let works = ("thinking".to_string(), serde_json::Value::Null);
        let last = epoch() - 600;
        let mut s = Waiting::new("turns", last, false);
        assert_eq!(s.settled(), waits_since(last));
        s.reported(last + 60, "toolu_y1");
        assert_eq!(read(&s), waits_since(last + 60), "the wait, once more");
        assert_eq!(read(&s), works, "at work");
        s.yields(last + 120, "toolu_y2");
        assert_eq!(read(&s), works, "at work, once more");
        assert_eq!(read(&s), waits_since(last + 120), "the next wait");
    }
}
