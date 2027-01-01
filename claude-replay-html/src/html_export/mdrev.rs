//! mdrev's embedded viewer, as a guest in the app shell's preview pane (#270) — the monitor's half
//! of mdrev's embedding contract. `design/mdrev-in-the-preview-pane.md` is the design; mdrev's own
//! guide and contract are pinned with the release, at `vendor/mdrev/release/docs/`.
//!
//! Three things live here:
//!
//! * **the kit** — ONE mdrev release, PINNED (#274): the monitors build the vendored release
//!   (`vendor/mdrev`, the `mdrev` crate) into their binaries and [`install`] it when they start.
//!   Its `bundle/` is the guest the page mounts and its `mdrev-cli.js` is the note store, run with
//!   node; they come from one release because the guide requires it (§11: "they share the note
//!   record and the anchor format"). Nothing installed on the machine is looked at — the version
//!   in the repository is the dependency, and it moves only by `scripts/vendor-mdrev.sh`. This
//!   crate never names the kit's crate, so `agent-replay`, which serves no preview pane, carries
//!   none of it;
//! * **`mdrev/<version>/…`** — that bundle, from memory, under a prefix that names the version,
//!   since the two entries are not content-hashed and a page must not keep a stale one across a
//!   monitor upgrade that moved the pin;
//! * **`api/mdrev/…`** — the contract, for two collections. `held` is Markdown the transcript
//!   itself carries, which the page hands to us and we keep content-addressed in memory; any other
//!   `root` is a directory on this machine, and every route about a document in it re-applies the
//!   four guards `/file` applies — pairing and a same-origin request, the file's own `Cap::File`
//!   stamp (which is also mdrev's `cap` for it), containment, and the size cap.
//!
//! Why the contract and not mdrev's in-process `client` for the held text: that seam's `doc()`
//! returns the document PRE-RENDERED, which mdrev's own HTTP client does with its renderer, its
//! highlighter's language loader and its diagram and math hooks — none of them exported by the
//! released bundle (`HOST_CLASS`, `engine`, `mountMdrev`, and nothing else). It is a seam for hosts
//! that build mdrev from source. A host consuming the release has the contract, versioned with the
//! guide and checked by `mdrev-cli conform`.

use super::serve::{
    artifact_headers, download_name, percent_decode, query_get, raster_type, HttpResponse, Request,
    SessionService, MAX_ARTIFACT_BYTES,
};
use super::sig::{self, Cap};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------------------------- the kit

/// A pinned mdrev release, as a binary carries it (#274): its version, every file of its `bundle/`
/// by its path inside `bundle/` — sorted by that path, so a lookup is a binary search — and its
/// CLI with the `package.json` the CLI reads its version from.
#[derive(Clone, Copy)]
pub struct Kit {
    pub version: &'static str,
    pub bundle: &'static [(&'static str, &'static [u8])],
    pub cli: &'static [u8],
    pub package_json: &'static [u8],
}

/// The kit this process serves, and how its CLI runs here — found on first use, since that means
/// writing the CLI out and finding a node to run it.
pub(super) struct Release {
    version: &'static str,
    bundle: &'static [(&'static str, &'static [u8])],
    kit: Option<Kit>,
    dir: PathBuf,
    cli: OnceLock<Option<Vec<OsString>>>,
    /// mdrev's state directory, where its viewer and notes keys are (#s426): this user's for the
    /// monitor, a host's own or none. Its files are read on every request; only the place is fixed.
    #[cfg_attr(any(test, feature = "hermetic-tests"), allow(dead_code))]
    state: Option<PathBuf>,
}

static INSTALLED: OnceLock<Release> = OnceLock::new();

/// Serve `kit`, writing its CLI under `dir` when a route first needs it, with mdrev's keys read
/// from `state` ([`this_users_state_dir`] for the monitor; `None` files no notes and serves no
/// shared review). Once per process: a binary carries exactly one kit, so a second call is ignored.
pub fn install(kit: Kit, dir: PathBuf, state: Option<PathBuf>) {
    let _ = INSTALLED.set(Release {
        version: kit.version,
        bundle: kit.bundle,
        kit: Some(kit),
        dir,
        cli: OnceLock::new(),
        state,
    });
}

/// This user's mdrev state directory: `MDREV_STATE_DIR` when absolute, else `~/.mdrev`.
pub fn this_users_state_dir() -> Option<PathBuf> {
    state_dir_from(
        std::env::var_os("MDREV_STATE_DIR"),
        std::env::var_os("HOME"),
    )
}

fn state_dir_from(named: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    named
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(".mdrev")))
}

/// The kit this process serves. `None` in a server that installed none (`agent-replay --html`),
/// where the routes answer 404 and the page keeps rendering Markdown as text.
fn release() -> Option<&'static Release> {
    INSTALLED.get()
}

impl Release {
    /// The command that runs the kit's CLI — `node <dir>/<version>/mdrev-cli.js` — or `None` when
    /// this machine has no node fit to run it. Then notes are not offered (`open` says so) rather
    /// than failing on every call, and history comes from git instead of the CLI.
    fn cli_argv(&self) -> Option<&[OsString]> {
        self.cli
            .get_or_init(|| {
                let kit = self.kit?;
                let explicit = std::env::var_os("MDREV_NODE");
                let Some(node) = find_node(explicit, std::env::var_os("PATH"), NODE_FALLBACKS, &node_fits)
                else {
                    eprintln!(
                        "mdrev: review notes are off — no node >= {NODE_MAJOR} (MDREV_NODE, PATH, {}); \
                         history comes from git, without following renames",
                        NODE_FALLBACKS.join(", ")
                    );
                    return None;
                };
                match write_cli(&kit, &self.dir) {
                    Ok(script) => Some(vec![node.into_os_string(), script.into_os_string()]),
                    Err(e) => {
                        eprintln!(
                            "mdrev: review notes are off — writing mdrev-cli into {}: {e}",
                            self.dir.display()
                        );
                        None
                    }
                }
            })
            .as_deref()
    }
}

/// The oldest node the kit runs on — its README: "Requires node ≥ 20".
const NODE_MAJOR: u64 = 20;

/// Where node is when it is not on the PATH the monitor was started with — a launchd agent, a
/// shell that never sourced brew's environment: Apple silicon, Intel, Linuxbrew.
const NODE_FALLBACKS: &[&str] = &[
    "/opt/homebrew/bin/node",
    "/usr/local/bin/node",
    "/home/linuxbrew/.linuxbrew/bin/node",
];

/// The node to run the CLI with. `MDREV_NODE` is mdrev's own name for "this node" and is FINAL when
/// set, as it is in mdrev's launchers (`${MDREV_NODE:-node}`, so an empty one is unset) — which is
/// also how a case takes node away. Otherwise the first fit `node` on `PATH`, then the fallbacks.
fn find_node(
    explicit: Option<OsString>,
    path: Option<OsString>,
    fallbacks: &[&str],
    fits: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(node) = explicit.filter(|n| !n.is_empty()).map(PathBuf::from) {
        return fits(&node).then_some(node);
    }
    let on_path: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(&p).map(|d| d.join("node")).collect())
        .unwrap_or_default();
    on_path
        .into_iter()
        .chain(fallbacks.iter().map(PathBuf::from))
        .find(|n| n.is_file() && fits(n))
}

/// A node runs, and reports a version the kit runs on.
fn node_fits(node: &Path) -> bool {
    let Ok(out) = Command::new(node)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let major = text
        .trim()
        .strip_prefix('v')
        .and_then(|v| v.split('.').next())
        .and_then(|m| m.parse::<u64>().ok());
    out.status.success() && major.is_some_and(|m| m >= NODE_MAJOR)
}

/// The kit's CLI, written out where node can run it: `<dir>/<version>/mdrev-cli.js`, beside the
/// `package.json` it reads its version from. Rewritten once per process over whatever is there —
/// the binary's copy is the pin, a file left in a scratch directory is not — and each file lands
/// by rename, so a reader never sees half of one.
fn write_cli(kit: &Kit, dir: &Path) -> std::io::Result<PathBuf> {
    let at = dir.join(kit.version);
    std::fs::create_dir_all(&at)?;
    for (name, bytes) in [
        ("package.json", kit.package_json),
        ("mdrev-cli.js", kit.cli),
    ] {
        let tmp = at.join(format!(".{name}.{}", std::process::id()));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, at.join(name))?;
    }
    Ok(at.join("mdrev-cli.js"))
}

// ------------------------------------------------------------------------------------ dispatch

/// Claims `mdrev/<version>/…` (the bundle), `api/mdrev/…` (the contract, as the preview pane mounts
/// it) and `api/mdrev-review/…` (the same contract WITH shared review, as the detached tab mounts it,
/// #s10); `None` for every other name, so `service_routes` goes on as before.
///
/// The split is by PREFIX so that the pane cannot reach a review store even by a crafted request
/// (the owner, 2026-10-05: shared review "maybe not in the main interface, but in the full detached
/// view"). The review prefix offers it only when mdrev's viewer key exists on this machine
/// ([`viewer`]); without one it is the pane's contract, which is mdrev's own fallback.
pub(super) fn route(live: Option<&SessionService>, req: &Request) -> Option<HttpResponse> {
    if let Some(rest) = req.name.strip_prefix("mdrev/") {
        return Some(bundle_file(release(), rest));
    }
    if let Some(rest) = req.name.strip_prefix("api/mdrev-review/") {
        let key = viewer();
        return Some(contract(release(), live, req, rest, held(), key.as_ref()));
    }
    let rest = req.name.strip_prefix("api/mdrev/")?;
    let key = notes_key();
    Some(contract(release(), live, req, rest, held(), key.as_ref()))
}

/// mdrev's viewer key (#s10). `--viewer` tells `mdrev-cli` a person acted in the page — what may
/// open a thread, edit, hide, pair or push — and it believes that only with this key in its
/// environment: the token in mdrev's state directory, the key mdrev's own viewers use, so a pairing
/// made in mdrev's viewer or at a terminal is this host's too.
///
/// The PANE carries mdrev's NOTES key instead (#s231, mdrev 1.1.61, Hong's choice on mdviewer #s235):
/// with it `--viewer` is believed for the person's own notes alone — filed, replied to, edited,
/// closed, reopened and deleted as theirs, on a machine joined to a team's mdrev service too — and
/// mdrev-cli turns away everything shared itself. Without a key a joined machine refused the pane's
/// every new note as an agent's (B10, #s230).
pub(super) struct Viewer {
    state_dir: PathBuf,
    key: String,
    kind: KeyKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyKind {
    /// The review prefix's: shared review — threads, hide, Share, pairing, Push.
    Viewer,
    /// The pane's: the person's own notes, nothing shared.
    // A dependent's test build (`hermetic-tests`) reads no key, so nothing makes this one there.
    #[cfg_attr(feature = "hermetic-tests", allow(dead_code))]
    Notes,
}

/// Whether a call may reach shared review: the review prefix's viewer key, never the notes key.
fn shares(viewer: Option<&Viewer>) -> bool {
    viewer.is_some_and(|v| v.kind == KeyKind::Viewer)
}

/// mdrev's state directory, as installed with the kit: none without a kit, or when the host
/// gave none.
#[cfg(not(any(test, feature = "hermetic-tests")))]
fn state_dir() -> Option<PathBuf> {
    release()?.state.clone()
}

/// The viewer key, read on every request to the review prefix (mdrev mints it on its first run,
/// which may come after the monitor's): file `token` in the state directory installed with the
/// kit. `None` without one. Fixed to `None` in a test build, which hands its own to
/// [`contract`] and never reads this machine's, and in a dependent's test build
/// (`hermetic-tests`, #s421): claude-monitor's tests reach the review prefix through the route
/// table, and the notes key below would otherwise be minted into this machine's `~/.mdrev`.
#[cfg(not(any(test, feature = "hermetic-tests")))]
fn viewer() -> Option<Viewer> {
    viewer_in(state_dir()?)
}

#[cfg(any(test, feature = "hermetic-tests"))]
fn viewer() -> Option<Viewer> {
    None
}

/// The viewer key in `state_dir`, if mdrev has made one there.
#[cfg_attr(all(feature = "hermetic-tests", not(test)), allow(dead_code))]
fn viewer_in(state_dir: PathBuf) -> Option<Viewer> {
    let key = std::fs::read_to_string(state_dir.join("token")).ok()?;
    let key = key.trim().to_string();
    (!key.is_empty()).then_some(Viewer {
        state_dir,
        key,
        kind: KeyKind::Viewer,
    })
}

/// The notes key, read on every request to the pane's prefix: file `notes-token` in mdrev's state
/// directory ([`notes_key_in`]). Fixed to `None` in a test build, like [`viewer`].
#[cfg(not(any(test, feature = "hermetic-tests")))]
fn notes_key() -> Option<Viewer> {
    notes_key_in(state_dir()?)
}

#[cfg(any(test, feature = "hermetic-tests"))]
fn notes_key() -> Option<Viewer> {
    None
}

/// The notes key in `state_dir`. mdrev's own viewer makes it beside the viewer key; where mdrev
/// has a state directory and none is there yet, the host makes it the contract's way — 32 random
/// bytes as 64 lowercase hex characters and a newline, mode 0600, never replacing one
/// (`create_new`, so a race with mdrev leaves whichever came first). No such directory, no key:
/// mdrev has not run here, and the pane stays keyless as before.
#[cfg_attr(all(feature = "hermetic-tests", not(test)), allow(dead_code))]
fn notes_key_in(state_dir: PathBuf) -> Option<Viewer> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let file = state_dir.join("notes-token");
    if !file.exists() && state_dir.is_dir() {
        if let Some(fresh) = super::serve::mint_token() {
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&file)
            {
                let _ = writeln!(f, "{fresh}");
            }
        }
    }
    let key = std::fs::read_to_string(&file).ok()?;
    let key = key.trim().to_string();
    (!key.is_empty()).then_some(Viewer {
        state_dir,
        key,
        kind: KeyKind::Notes,
    })
}

/// The largest body `hold` takes: a document at the artifact cap, plus its JSON framing.
pub(super) const HOLD_BODY_LIMIT: usize = MAX_ARTIFACT_BYTES as usize + 64 * 1024;

/// The largest body `resolve` takes (#s1428): one call of the viewer's names at most 500 targets and
/// at most 256 KiB, a picture's path twice since mdrev 1.1.108 (in `targets` and in `images`). A 413
/// is final to the viewer, so a call over the limit would lose every picture and link it names.
pub(super) const RESOLVE_BODY_LIMIT: usize = 256 * 1024 + 64 * 1024;

/// The collection name for Markdown the transcript carries. Not a path, so it can never be
/// mistaken for a directory.
const HELD_ROOT: &str = "held";

fn contract(
    rel: Option<&Release>,
    live: Option<&SessionService>,
    req: &Request,
    route: &str,
    held: &Mutex<Held>,
    viewer: Option<&Viewer>,
) -> HttpResponse {
    let Some(rel) = rel else {
        return HttpResponse::not_found("this server carries no mdrev");
    };
    if !req.origin_ok {
        return HttpResponse::forbidden("cross-origin request refused");
    }
    match route {
        "hold" => return hold(req, held),
        "open" => return open(rel, live, req),
        // Reveal is interim — it will be replaced by a web file browser (#272) — so mdrev's rail
        // does not get a new Finder path. 501 is the contract's "never": the entry leaves the menu.
        "reveal" | "forget" => {
            return status("501 Not Implemented", error("not offered by this host"));
        }
        // No push: 204 is the contract's "poll me".
        "events" => return status("204 No Content", Vec::new()),
        // The page's own account of what went wrong (1.1.13, optional): this host keeps no event
        // log for it to join, and 501 is the answer after which that page does not send again.
        "log" => {
            return status("501 Not Implemented", error("not offered by this host"));
        }
        // A side pane has no file rail. Absent is the answer that hides each section; an empty
        // list would draw a section that can never fill.
        "documents" | "tree" | "changed" | "recents" | "recent-changes" => {
            return HttpResponse::not_found("not offered by this host");
        }
        // mdrev 1.1.84's agent pairing (`pages/agent/*`): internal routes, which an embedding host
        // need not offer. The guest's own client asks `seen` at the mount, on each focus and on a
        // press every 20 s, and stops only at a 404 (#s532's review: the 400 a missing `root` drew
        // kept it asking). Neither prefix offers them.
        r if r.starts_with("pages/agent/") => {
            return HttpResponse::not_found("agent pairing is not offered by this host");
        }
        // #s6: mdrev 1.1.18's SHARED REVIEW — threads in a review store, pairing, a Push — is not
        // offered from the monitor's PANE: it reads, and takes the person's own notes, and no store
        // is reached from it. The contract's way to say so is 404 on every review route, after
        // which the guest draws no Share control and no Push; and the pane never passes mdrev's
        // viewer key — only the notes key (#s231), under which mdrev-cli does nothing shared even
        // if asked. The detached tab's prefix carries the viewer key (#s10) and goes on to the
        // document's review routes.
        "review" if !shares(viewer) => {
            return HttpResponse::not_found("shared review is not offered by this host");
        }
        r if r.starts_with("review/") && !shares(viewer) => {
            return HttpResponse::not_found("shared review is not offered by this host");
        }
        _ => {}
    }
    let root = param(req, "root").unwrap_or_default();
    if root == HELD_ROOT {
        held_route(req, route, held)
    } else {
        local_route(rel, live, req, route, &root, viewer)
    }
}

// ----------------------------------------------------------------------------- the bundle

fn bundle_file(rel: Option<&Release>, rest: &str) -> HttpResponse {
    let Some(rel) = rel else {
        return HttpResponse::not_found("this server carries no mdrev");
    };
    let Some((version, file)) = rest.split_once('/') else {
        return HttpResponse::not_found("no such file");
    };
    // Another version is a page from before the monitor moved the pin: 404, and it reloads.
    if version != rel.version {
        return HttpResponse::not_found("no such mdrev version");
    }
    let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let Some(ct) = bundle_type(&ext) else {
        return HttpResponse::not_found("no such file");
    };
    // The table IS the bundle: a name not in it — `..`, an absolute path, a directory — names
    // nothing, and there is no filesystem underneath to lead anywhere else.
    let Ok(i) = rel.bundle.binary_search_by(|(path, _)| (*path).cmp(file)) else {
        return HttpResponse::not_found("no such file");
    };
    let mut r = HttpResponse::ok(ct, rel.bundle[i].1.to_vec());
    // The prefix names the version, so nothing under it ever changes.
    r.headers
        .push("Cache-Control: public, max-age=31536000, immutable".to_string());
    r.headers
        .push("X-Content-Type-Options: nosniff".to_string());
    r
}

/// What the bundle is made of (measured on 1.1.12: js, css, woff2, woff, ttf; and since 1.1.101 the
/// licence notices, a txt its first line points at). The favicon's SVG is not among them: nothing
/// inside a mount asks for it, and an SVG is a script host.
fn bundle_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "json" => "application/json",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

// ----------------------------------------------------------------------- held documents

const HELD_MAX_DOCS: usize = 64;
const HELD_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Markdown the transcript carries, handed to us by the page so mdrev can read it through the
/// contract. Content-addressed — the same text under the same name is one entry however often it
/// is opened — and bounded, least recently used first out. Never written to disk.
#[derive(Default)]
pub(super) struct Held {
    order: VecDeque<String>,
    docs: HashMap<String, String>,
    bytes: usize,
}

impl Held {
    fn hold(&mut self, name: &str, text: String) -> String {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(text.as_bytes());
        let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
        let path = format!("{hex}/{}", safe_name(name));
        if self.docs.contains_key(&path) {
            self.touch(&path);
            return path;
        }
        self.bytes += text.len();
        self.docs.insert(path.clone(), text);
        self.order.push_back(path.clone());
        while self.order.len() > HELD_MAX_DOCS || self.bytes > HELD_MAX_BYTES {
            // Never the one just held: a single document is bounded by the body limit, far
            // under the store's.
            if self.order.len() <= 1 {
                break;
            }
            if let Some(old) = self.order.pop_front() {
                if let Some(t) = self.docs.remove(&old) {
                    self.bytes -= t.len();
                }
            }
        }
        path
    }

    fn get(&mut self, path: &str) -> Option<String> {
        let text = self.docs.get(path)?.clone();
        self.touch(path);
        Some(text)
    }

    fn touch(&mut self, path: &str) {
        if let Some(i) = self.order.iter().position(|p| p == path) {
            if let Some(p) = self.order.remove(i) {
                self.order.push_back(p);
            }
        }
    }
}

fn held() -> &'static Mutex<Held> {
    static H: OnceLock<Mutex<Held>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(Held::default()))
}

/// A held document's name, as the last segment of its path: the basename, with anything that is
/// not a plain filename character replaced. It is a label — the hash is the identity.
fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(80)
        .collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    if cleaned.is_empty() {
        "document.md".to_string()
    } else {
        cleaned
    }
}

/// `POST hold {name, text}` → `{root: "held", path, cap, name}`. It neither reads nor writes the
/// disk, so it asks for no pairing — only a same-origin POST, which the page's fetch is.
fn hold(req: &Request, held: &Mutex<Held>) -> HttpResponse {
    if req.method != "POST" {
        return HttpResponse::method_not_allowed("POST required");
    }
    let Ok(body) = serde_json::from_slice::<Value>(req.body) else {
        return status("400 Bad Request", error("the body is not JSON"));
    };
    let (Some(name), Some(text)) = (
        body.get("name").and_then(Value::as_str),
        body.get("text").and_then(Value::as_str),
    ) else {
        return status("400 Bad Request", error("expected {name, text}"));
    };
    if text.len() as u64 > MAX_ARTIFACT_BYTES {
        return status("413 Content Too Large", error("too large"));
    }
    let path = held
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hold(name, text.to_string());
    let Some(cap) = sig::sign(Cap::Held, &path) else {
        return status("503 Service Unavailable", error("no signing key"));
    };
    HttpResponse::json(
        json!({"root": HELD_ROOT, "path": path, "cap": cap, "name": safe_name(name)}).to_string(),
    )
}

fn held_route(req: &Request, route: &str, held: &Mutex<Held>) -> HttpResponse {
    if route == "resolve" {
        // A held document is text from a transcript: it has no folder, so nothing it points at
        // is relative to anything. Every reference is refused — after the referrer is checked.
        let Some((from, targets)) = resolve_body(req) else {
            return status(
                "400 Bad Request",
                error("expected {from: {path, cap}, targets}"),
            );
        };
        if !sig::verify(Cap::Held, &from.0, from.1.as_deref()) {
            return HttpResponse::forbidden("not offered");
        }
        return HttpResponse::json(json!({"caps": vec![Value::Null; targets.len()]}).to_string());
    }
    let path = param(req, "path").unwrap_or_default();
    if !sig::verify(Cap::Held, &path, param(req, "cap").as_deref()) {
        return HttpResponse::forbidden("not offered");
    }
    match (req.method, route) {
        ("GET", "text") => match held.lock().unwrap_or_else(|e| e.into_inner()).get(&path) {
            Some(text) => {
                HttpResponse::ok("text/plain; charset=utf-8", text.into_bytes()).with_etag()
            }
            // Evicted, or the monitor restarted: the page falls back to its own copy.
            None => HttpResponse::not_found("no longer held"),
        },
        ("GET", "revisions") | ("GET", "annotations") => HttpResponse::json("[]".to_string()),
        ("GET", "stat" | "edit-offer") => HttpResponse::json(r#"{"mtimeMs":null}"#.to_string()),
        (_, r) if r.starts_with("annotations") => {
            HttpResponse::forbidden("a document from a transcript takes no notes")
        }
        _ => HttpResponse::not_found("not offered for a held document"),
    }
}

// ------------------------------------------------------------------------------ local files

/// The mount's facts for a file the page already holds a `/file` stamp for:
/// `{root, path, cap, isGit, name, review, annotate}`. The same four guards as `/file`, and the file
/// must be one `/file` would SHOW as text (#s13): mdrev 1.1.21 renders a Markdown path as a document
/// and any other as source code, deciding by the path alone, so what decides here is only whether
/// the bytes are text. Anything else (an image, a binary, a file past the viewer cap) is refused, and
/// the pane falls back to showing it as `/file` serves it.
fn open(rel: &Release, live: Option<&SessionService>, req: &Request) -> HttpResponse {
    if let Some(r) = refuse_unpaired(req) {
        return r;
    }
    let Some(live) = live else {
        return HttpResponse::not_found("no live server");
    };
    let abs = param(req, "path").unwrap_or_default();
    let stamp = param(req, "sig");
    // `/file`'s own rule (a file stamp and containment, or a handed stamp, #374).
    if live.servable(&abs, stamp.as_deref()).is_none() {
        return HttpResponse::not_found("no such path");
    }
    if !is_markdown(&abs) && !shows_as_text(Path::new(&abs)) {
        return status("415 Unsupported Media Type", error("not a text file"));
    }
    let (root, is_git) = root_of(&abs);
    let path = abs[root.len()..].trim_start_matches('/').to_string();
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    // Notes are mdrev's own format, written only through its CLI; without a node to run it this
    // host refuses them — the contract's leave, and a refusal is whole: the viewer never asks the
    // annotation routes. History is the host's store, served from git either way.
    let notes = rel.cli_argv().is_some();
    HttpResponse::json(
        json!({
            "root": root, "path": path, "cap": stamp, "isGit": is_git, "name": name,
            "review": true, "annotate": notes,
        })
        .to_string(),
    )
}

/// The collection a file belongs to: the nearest ancestor holding `.git` (a directory, or the
/// file a worktree has), found on the path AS A STRING — else the file's own directory, with no
/// history. Never a `realpath`: the stamp was minted for the path as the server rendered it, and
/// `root + "/" + path` must rebuild that string byte for byte, which a resolved `/tmp` →
/// `/private/tmp` would not.
fn root_of(abs: &str) -> (String, bool) {
    let file = Path::new(abs);
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return (d.to_string_lossy().into_owned(), true);
        }
        dir = d.parent();
    }
    let parent = file.parent().map(|p| p.to_string_lossy().into_owned());
    (parent.unwrap_or_else(|| "/".to_string()), false)
}

/// What `/file` shows as text (#s13), by its own three tests: a file under the viewer cap, not a
/// raster image, whose whole body is UTF-8. Anything else `/file` serves as an image or a download,
/// and so does the pane.
fn shows_as_text(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_ARTIFACT_BYTES {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    super::serve::raster_type(&ext).is_none()
        && std::fs::read(path).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_ok())
}

/// A Markdown document: the extensions mdrev's own `/documents` lists, and their common spellings.
/// mdrev renders it as a document; any other text path is source code (#s13).
fn is_markdown(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    path.contains('.') && matches!(ext.as_str(), "md" | "markdown" | "mdown" | "mkd")
}

/// `/file`'s first guard: reading the local disk over HTTP is a capability the owner opts into by
/// pairing, and unpaired it is absent. The status is `/file`'s, so the page reads it the same way.
fn refuse_unpaired(req: &Request) -> Option<HttpResponse> {
    (!req.authenticated).then(|| {
        HttpResponse::unauthorized(
            "reading local files requires pairing — run `agent-monitor --pair`",
        )
    })
}

/// A document in a local collection, with its stamp checked and its containment proved.
struct Doc {
    root: String,
    rel: String,
    real: PathBuf,
}

fn doc(live: &SessionService, req: &Request, root: &str) -> Result<Doc, HttpResponse> {
    if !Path::new(root).is_absolute() {
        return Err(status("400 Bad Request", error("root must be absolute")));
    }
    let rel = param(req, "path").unwrap_or_default();
    if !plain_relative(&rel) {
        return Err(HttpResponse::forbidden("not offered"));
    }
    let abs = join(root, &rel);
    let cap = param(req, "cap");
    if !offered(&abs, cap.as_deref()) {
        return Err(HttpResponse::forbidden("not offered"));
    }
    let Some(real) = live.servable(&abs, cap.as_deref()) else {
        return Err(HttpResponse::not_found("no such document"));
    };
    Ok(Doc {
        root: root.to_string(),
        rel,
        real,
    })
}

/// Whether `cap` is this server's stamp for reading `abs`: a file stamp, a handed one (#374), or
/// a created one (#s1138). The stamp alone, for a route that refuses an unoffered path before it
/// looks at the disk.
fn offered(abs: &str, cap: Option<&str>) -> bool {
    sig::verify(Cap::File, abs, cap)
        || sig::verify(Cap::Handed, abs, cap)
        || sig::verify(Cap::Created, abs, cap)
}

/// A path the contract may name inside a collection: relative, and every segment a plain name.
fn plain_relative(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel.contains('\0')
        && rel
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

fn join(root: &str, rel: &str) -> String {
    if root == "/" {
        format!("/{rel}")
    } else {
        format!("{}/{rel}", root.trim_end_matches('/'))
    }
}

fn local_route(
    rel: &Release,
    live: Option<&SessionService>,
    req: &Request,
    route: &str,
    root: &str,
    viewer: Option<&Viewer>,
) -> HttpResponse {
    if let Some(r) = refuse_unpaired(req) {
        return r;
    }
    let Some(live) = live else {
        return HttpResponse::not_found("no live server");
    };
    if route == "resolve" {
        return resolve(live, req, root);
    }
    // The COLLECTION's revisions (no path): only asked to tell "a folder with no history" from "a
    // draft nobody has committed yet". The mount declares `isGit` itself, so the honest short
    // answer costs nothing: this host does not list a collection's history.
    if route == "revisions" && param(req, "path").is_none() {
        return HttpResponse::json("[]".to_string());
    }
    let d = match doc(live, req, root) {
        Ok(d) => d,
        Err(r) => return r,
    };
    match (req.method, route) {
        ("GET", "text") => text(rel, &d, req),
        ("GET", "revisions") => revisions(rel, &d),
        ("GET", "asset") => asset(&d),
        ("GET", "snapshot") => snapshot(rel, &d, req, viewer),
        ("GET", "stat" | "edit-offer") => stat(&d),
        ("GET", "annotations") => notes_list(rel, &d, viewer),
        ("POST", "annotations") => notes_add(rel, &d, req, viewer),
        (_, r) if r.starts_with("annotations/") => {
            note_op(rel, &d, req, &r["annotations/".len()..], viewer)
        }
        (_, r) if r == "review" || r.starts_with("review/") => match viewer {
            Some(v) => review(rel, &d, req, r, v),
            None => HttpResponse::not_found("shared review is not offered by this host"),
        },
        _ => HttpResponse::not_found("no such route"),
    }
}

/// `rev=current` is the file as it stands; any other `rev` must be a commit id from `/revisions`
/// — hex, so it can never reach git as an option.
fn text(rel: &Release, d: &Doc, req: &Request) -> HttpResponse {
    let rev = param(req, "rev").unwrap_or_else(|| "current".to_string());
    if rev == "current" {
        return match read_text(&d.real) {
            Ok(t) => HttpResponse::ok("text/plain; charset=utf-8", t.into_bytes()).with_etag(),
            Err(r) => r,
        };
    }
    if !is_hex(&rev, 4) {
        return status(
            "400 Bad Request",
            error("rev must be a commit id or `current`"),
        );
    }
    // mdrev-v2's rule: a revision is read under the name the revisions list gives it; a document
    // whose every listed name is its own was never renamed and reads under that; the rest is the
    // CLI's, which follows renames exactly as mdrev does.
    let listed = revision_list(rel, d).unwrap_or_default();
    let name = listed
        .iter()
        .find(|r| {
            r.get("rev")
                .and_then(Value::as_str)
                .is_some_and(|id| id == rev || (rev.len() >= 7 && id.starts_with(&rev)))
        })
        .map(|r| {
            r.get("path")
                .and_then(Value::as_str)
                .unwrap_or(&d.rel)
                .to_string()
        })
        .or_else(|| {
            listed
                .iter()
                .all(|r| {
                    r.get("path")
                        .and_then(Value::as_str)
                        .is_none_or(|p| p == d.rel)
                })
                .then(|| d.rel.clone())
        });
    if let Some(name) = name {
        if plain_relative(&name) {
            if let Some(bytes) = git(&d.root, &["show", &format!("{rev}:{name}")]) {
                return text_reply(bytes);
            }
        }
    }
    let out = cli_as(
        rel,
        &d.root,
        &["text", "--path", &d.rel, "--rev", &rev],
        None,
        None,
    );
    match out.code {
        0 => text_reply(out.out),
        _ => HttpResponse::not_found("no such document at that revision"),
    }
}

fn text_reply(bytes: Vec<u8>) -> HttpResponse {
    if bytes.len() as u64 > MAX_ARTIFACT_BYTES {
        return status("413 Content Too Large", error("too large"));
    }
    match String::from_utf8(bytes) {
        Ok(t) => HttpResponse::ok("text/plain; charset=utf-8", t.into_bytes()).with_etag(),
        Err(_) => status("415 Unsupported Media Type", error("not text")),
    }
}

fn read_text(real: &Path) -> Result<String, HttpResponse> {
    let meta = std::fs::metadata(real).map_err(|_| HttpResponse::not_found("no such document"))?;
    if meta.len() > MAX_ARTIFACT_BYTES {
        return Err(status("413 Content Too Large", error("too large")));
    }
    let bytes = std::fs::read(real).map_err(|_| HttpResponse::not_found("no such document"))?;
    String::from_utf8(bytes).map_err(|_| status("415 Unsupported Media Type", error("not text")))
}

fn revisions(rel: &Release, d: &Doc) -> HttpResponse {
    match revision_list(rel, d) {
        Some(list) => HttpResponse::json(Value::Array(list).to_string()),
        None => status(
            "502 Bad Gateway",
            error("mdrev-cli could not list the revisions"),
        ),
    }
}

/// `mdrev-cli revisions --path P`, cached per `HEAD` (mdrev-v2's rule: a process per read was
/// measured at 650 ms there, ~90 ms here — and it is asked for on every text read). A collection
/// with no history has none to list and is not asked. Without a node for the CLI, the NAME's
/// history from git ([`name_history`]).
fn revision_list(rel: &Release, d: &Doc) -> Option<Vec<Value>> {
    if !Path::new(&d.root).join(".git").exists() {
        return Some(Vec::new());
    }
    let head = git(&d.root, &["rev-parse", "HEAD"])
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    type Cache = HashMap<(String, String), (String, Vec<Value>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (d.root.clone(), d.rel.clone());
    if let Some((h, list)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if *h == head {
            return Some(list.clone());
        }
    }
    let list: Vec<Value> = if rel.cli_argv().is_some() {
        let out = cli_as(rel, &d.root, &["revisions", "--path", &d.rel], None, None);
        match out.code {
            0 => serde_json::from_slice(&out.out).ok()?,
            // "No such document" in history: a draft nobody has committed yet.
            2 => Vec::new(),
            _ => return None,
        }
    } else {
        name_history(&d.root, &d.rel)?
    };
    let mut g = cache.lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 256 {
        g.clear();
    }
    g.insert(key, (head, list.clone()));
    Some(list)
}

/// The revisions that touched this NAME, newest first, from git — what the contract calls a host
/// that "lists the history of the name": each entry without `path`, so `/text` reads every one
/// under the document's own name, and nothing from before a rename is listed. Only the kit's CLI
/// follows renames exactly as mdrev does; this is the history a machine without node still has.
fn name_history(root: &str, rel: &str) -> Option<Vec<Value>> {
    const FIELD: char = '\u{1f}';
    const RECORD: char = '\u{1e}';
    let out = git(
        root,
        &[
            "log",
            "--no-color",
            "--format=%H%x1f%aI%x1f%an%x1f%s%x1f%b%x1e",
            "--",
            rel,
        ],
    )?;
    let text = String::from_utf8_lossy(&out);
    let list = text
        .split(RECORD)
        .filter_map(|record| {
            let f: Vec<&str> = record.trim_start_matches('\n').split(FIELD).collect();
            let [rev, date, author, subject, rest @ ..] = f.as_slice() else {
                return None;
            };
            let mut entry = json!({"rev": rev, "date": date, "author": author, "subject": subject});
            if let Some(body) = rest.first().map(|b| b.trim()).filter(|b| !b.is_empty()) {
                entry["body"] = json!(body);
            }
            Some(entry)
        })
        .collect();
    Some(list)
}

/// A file the document points at, with the stamp `/resolve` minted for it (or the document itself
/// — `mdrev-cli conform` asks for that). Served exactly as `/file` serves any file, because this is
/// the same origin holding the same cookie: a raster image by its type, text as `text/plain` (a
/// repository's `.html` or `.svg` is READ, never run), anything else as a download — and all of it
/// with `nosniff` and an empty sandbox.
fn asset(d: &Doc) -> HttpResponse {
    let Ok(meta) = std::fs::metadata(&d.real) else {
        return HttpResponse::not_found("no such asset");
    };
    if meta.len() > MAX_ARTIFACT_BYTES {
        return status("413 Content Too Large", error("too large"));
    }
    let Ok(bytes) = std::fs::read(&d.real) else {
        return HttpResponse::not_found("no such asset");
    };
    let ext = d.rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mut r = match raster_type(&ext) {
        Some(ct) => HttpResponse::ok(ct, bytes),
        None if std::str::from_utf8(&bytes).is_ok() => {
            HttpResponse::ok("text/plain; charset=utf-8", bytes)
        }
        None => {
            let mut r = HttpResponse::ok("application/octet-stream", bytes);
            r.headers.push(format!(
                "Content-Disposition: attachment; filename=\"{}\"",
                download_name(&d.real)
            ));
            r
        }
    };
    r.headers.extend(artifact_headers());
    r
}

/// What a document points at, stamped for this reader: a `Cap::File` stamp for each target inside
/// the collection that containment explains and the render policy admits — the same two tests a
/// rendered link passes before the renderer stamps it — and `null` for everything else. The
/// referrer's own stamp is checked first.
fn resolve(live: &SessionService, req: &Request, root: &str) -> HttpResponse {
    if req.method != "POST" {
        return HttpResponse::method_not_allowed("POST required");
    }
    if !Path::new(root).is_absolute() {
        return status("400 Bad Request", error("root must be absolute"));
    }
    let Some(((from, from_cap), targets)) = resolve_body(req) else {
        return status(
            "400 Bad Request",
            error("expected {from: {path, cap}, targets}"),
        );
    };
    if !plain_relative(&from) || !offered(&join(root, &from), from_cap.as_deref()) {
        return HttpResponse::forbidden("not offered");
    }
    let caps: Vec<Value> = targets
        .iter()
        .map(|t| {
            let t = t.as_str().unwrap_or("");
            if !plain_relative(t) {
                return Value::Null;
            }
            let abs = join(root, t);
            // A link from a document the reader opened is a mention too: stamped where the
            // render policy allows it, and served under the same ceiling `/file` keeps (#s7).
            if !sig::may_render(&abs) {
                return Value::Null;
            }
            let Some(cap) = sig::sign(Cap::File, &abs) else {
                return Value::Null;
            };
            if live.servable(&abs, Some(&cap)).is_none() {
                return Value::Null;
            }
            Value::String(cap)
        })
        .collect();
    HttpResponse::json(json!({ "caps": caps }).to_string())
}

type Referrer = (String, Option<String>);

fn resolve_body(req: &Request) -> Option<(Referrer, Vec<Value>)> {
    let body: Value = serde_json::from_slice(req.body).ok()?;
    let from = body.get("from")?;
    let path = from.get("path")?.as_str()?.to_string();
    let cap = from.get("cap").and_then(Value::as_str).map(str::to_string);
    let targets = body.get("targets")?.as_array()?.clone();
    Some(((path, cap), targets))
}

/// The text a note was taken on, for placing it exactly: only a blob a note on THIS document names,
/// the `blob` its listing carries, compared whole and read as a blob (mdrev's contract since 1.1.84;
/// #s558). Any other id answers what a missing object does, and the viewer then places the note by
/// its quote. It used to `cat-file -p` whatever id of four or more hex digits it was given, so a
/// reader allowed one document could read any object of its repository: other files, deleted ones,
/// trees and commits, and a short prefix walked the store. A note the page files names the
/// document's own text at a revision: mdrev-cli makes the blob, and `notes_add` drops any `blob` a
/// request sends. The pane lists no shared thread, so it never reads a blob only a thread names.
fn snapshot(rel: &Release, d: &Doc, req: &Request, viewer: Option<&Viewer>) -> HttpResponse {
    let blob = param(req, "blob").unwrap_or_default();
    if !is_hex(&blob, 4) {
        return status("400 Bad Request", error("blob must be an object id"));
    }
    if !a_note_names(rel, d, viewer, &blob) {
        return HttpResponse::not_found("no such blob");
    }
    match git(&d.root, &["cat-file", "blob", &blob]) {
        Some(bytes) => text_reply(bytes),
        None => HttpResponse::not_found("no such blob"),
    }
}

/// A document's notes as the blob cache keys them: the collection, the path, and whether it was the
/// detached tab's listing, which carries shared threads the pane's does not (`shares`).
type BlobKey = (String, String, bool);
type NoteBlobs = Mutex<HashMap<BlobKey, HashSet<String>>>;

/// The blobs each document's notes name, as its last listing gave them (#s558), by `BlobKey`. The
/// viewer lists a document's notes before it asks for their snapshots, so the listing it already
/// made answers them, with no `mdrev-cli` run per snapshot.
fn note_blobs() -> &'static NoteBlobs {
    static BLOBS: OnceLock<NoteBlobs> = OnceLock::new();
    BLOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_blobs(d: &Doc, viewer: Option<&Viewer>, records: &[Value]) {
    let named = records
        .iter()
        .filter_map(|r| r.get("blob").and_then(Value::as_str))
        // A whole id: 40 hex digits, or 64 in a SHA-256 repository.
        .filter(|b| is_hex(b, 40))
        .map(str::to_string)
        .collect();
    let mut g = note_blobs().lock().unwrap_or_else(|e| e.into_inner());
    if g.len() > 256 {
        g.clear();
    }
    g.insert(blob_key(d, viewer), named);
}

fn blob_key(d: &Doc, viewer: Option<&Viewer>) -> BlobKey {
    (d.root.clone(), d.rel.clone(), shares(viewer))
}

/// Whether a note on `d` names `blob`: by the last listing, else by a fresh one, since a note filed
/// after it (from the page, or by an agent) names a blob that listing could not.
fn a_note_names(rel: &Release, d: &Doc, viewer: Option<&Viewer>, blob: &str) -> bool {
    let key = blob_key(d, viewer);
    let known = |g: &HashMap<_, HashSet<String>>| g.get(&key).is_some_and(|s| s.contains(blob));
    if known(&note_blobs().lock().unwrap_or_else(|e| e.into_inner())) {
        return true;
    }
    let Ok((records, _)) = list_records(rel, d, viewer) else {
        return false;
    };
    remember_blobs(d, viewer, &records);
    known(&note_blobs().lock().unwrap_or_else(|e| e.into_inner()))
}

/// The document's notes, closed ones included, as mdrev's records and the bytes they came in; or
/// the reply that says why not.
fn list_records(
    rel: &Release,
    d: &Doc,
    viewer: Option<&Viewer>,
) -> Result<(Vec<Value>, Vec<u8>), HttpResponse> {
    let mut args = vec!["notes", "list", "--path", &d.rel, "--all", "--records"];
    // #s10: with the viewer key, the listing carries the shared threads too (`shr-` ids); with the
    // pane's notes key (#s231) it comes without them.
    if viewer.is_some() {
        args.push("--viewer");
    }
    let out = cli_as(rel, &d.root, &args, None, viewer);
    if out.code != 0 {
        return Err(cli_error(&out));
    }
    match serde_json::from_slice::<Vec<Value>>(&out.out) {
        Ok(records) => Ok((records, out.out)),
        Err(_) => Err(status(
            "502 Bad Gateway",
            error("mdrev-cli answered something other than a list"),
        )),
    }
}

/// `GET stat`, and `GET edit-offer`, which is the same answer under a name a content blocker lets
/// through (#s1251). The viewer asks that one first since 1.1.101, and where it was not served each
/// document opened logged a 404. Neither offers editing: the pane reads.
fn stat(d: &Doc) -> HttpResponse {
    let ms = std::fs::metadata(&d.real)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    HttpResponse::json(json!({ "mtimeMs": ms }).to_string())
}

// ------------------------------------------------------------------------------------ notes

/// `GET annotations`: the document's notes, closed ones included, as mdrev's records — asked
/// for as RECORDS (1.1.13's contract) and returned as they come. Without `--records` the CLI
/// first judges every note against the file as it stands now (what `--notes` shows an agent),
/// which the viewer never reads and which costs a word diff per snapshot: seconds on a document
/// with a few dozen notes, after every note, every reply and every poll.
fn notes_list(rel: &Release, d: &Doc, viewer: Option<&Viewer>) -> HttpResponse {
    match list_records(rel, d, viewer) {
        Ok((records, raw)) => {
            remember_blobs(d, viewer, &records);
            // The CLI's own bytes, as before: parsed only to read the blobs.
            HttpResponse::json(String::from_utf8_lossy(&raw).into_owned())
        }
        Err(r) => r,
    }
}

/// `POST annotations`: file a note — the viewer's record on stdin, the stored note back, 201.
fn notes_add(rel: &Release, d: &Doc, req: &Request, viewer: Option<&Viewer>) -> HttpResponse {
    if let Some(r) = req.deny_mutation("POST") {
        return r;
    }
    // The record must be a JSON object read whole here (#s558): what this side cannot read, it
    // cannot check, so it goes no further than this.
    let Ok(Value::Object(record)) = serde_json::from_slice::<Value>(req.body) else {
        return status("400 Bad Request", error("a note is a JSON object"));
    };
    // A note filed `shared: true` opens a thread in the review store (#s10) — the detached tab's to
    // do, never the pane's, whatever a request says (mdrev-cli refuses it under the notes key too).
    if !shares(viewer) && record.get("shared").and_then(Value::as_bool) == Some(true) {
        return HttpResponse::forbidden("shared review is not offered here");
    }
    // Only the fields the viewer builds go on (mdrev 1.1.85's contract, #s611): mdrev-cli spreads
    // what it is given over the author and status it writes, so a record passed whole could file a
    // note under another name, already closed, or carrying fields of its own, and the detached tab
    // pushes notes to a team's store. A `blob` is among what is dropped (#s558): mdrev-cli makes it
    // from the document's text, and `snapshot` reads the blob a note names.
    let body = only_note_fields(req.body, record);
    let _one_at_a_time = document_lock(d);
    let mut args = vec!["notes", "add", "--path", &d.rel];
    if viewer.is_some() {
        args.push("--viewer");
    }
    let out = cli_as(rel, &d.root, &args, Some(&body), viewer);
    if out.code != 0 {
        return cli_error(&out);
    }
    status("201 Created", out.out)
}

/// What mdrev's viewer puts in a new note's record (its contract, `POST annotations`): the note's
/// words, type and anchor, the revision on screen, `fromRev` for a note on struck text, `shared`,
/// the Save's name, `target` and `about` where the viewer sets them, and, on a note on the whole
/// document (mdrev 1.1.90, its #s1319), `whole` and the conversation's `session`, which mdrev-cli
/// checks itself.
const NOTE_FIELDS: &[&str] = &[
    "body", "type", "anchor", "rev", "fromRev", "shared", "saveId", "target", "about", "whole",
    "session",
];

/// A note's record (`body`, read as `record`) with every field the viewer does not build taken out:
/// written again only when it carried one, else the bytes as they came.
fn only_note_fields(body: &[u8], mut record: serde_json::Map<String, Value>) -> Vec<u8> {
    let before = record.len();
    record.retain(|key, _| NOTE_FIELDS.contains(&key.as_str()));
    if record.len() == before {
        body.to_vec()
    } else {
        Value::Object(record).to_string().into_bytes()
    }
}

/// `PATCH annotations/{id}` (close / reopen), `POST …/{id}/replies`, `DELETE …/{id}`,
/// `DELETE …/{id}/replies/{at}` — each one `mdrev-cli notes` verb.
fn note_op(
    rel: &Release,
    d: &Doc,
    req: &Request,
    rest: &str,
    viewer: Option<&Viewer>,
) -> HttpResponse {
    let (id, tail) = rest.split_once('/').unwrap_or((rest, ""));
    // A note's id goes to mdrev-cli as an argument, so it is never an option (`--all`).
    let id_ok = !id.is_empty()
        && !id.starts_with('-')
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return status("400 Bad Request", error("no such note id"));
    }
    // A thread (`shr-`) is shared review's, the detached tab's (#s10): the pane turns it away itself,
    // a second wall beside mdrev-cli's own refusal under the notes key (#s231).
    if !shares(viewer) && id.starts_with("shr-") {
        return HttpResponse::not_found("shared review is not offered by this host");
    }
    let body: Value = serde_json::from_slice(req.body).unwrap_or(Value::Null);
    let args: Vec<String>;
    let mut input: Option<&[u8]> = None;
    let (method, ok): (&'static str, &'static str) = match (req.method, tail) {
        // #s10: a PATCH carrying `{body}` alone is an edit — a person's, in a viewer: their own
        // unpushed shared record, or an open local note (the pane's, with its notes key, #s231).
        ("PATCH", "") if viewer.is_some() && body.get("status").is_none() => {
            let Some(text) = body.get("body").and_then(Value::as_str) else {
                return status("400 Bad Request", error("expected {status} or {body}"));
            };
            args = ["notes", "edit", id, "--body", text]
                .map(String::from)
                .to_vec();
            ("PATCH", "200 OK")
        }
        ("PATCH", "") => {
            let verb = match body.get("status").and_then(Value::as_str) {
                Some("resolved") => "resolve",
                Some("wontfix") => "wontfix",
                Some("open") => "reopen",
                _ => {
                    return status(
                        "400 Bad Request",
                        error("status must be resolved, wontfix or open"),
                    )
                }
            };
            let mut a = vec!["notes".to_string(), verb.to_string(), id.to_string()];
            // mdrev 1.1.57 (#s185): mdrev-cli run with no terminal is taken for an AGENT, and an
            // agent's close of a note its person has replied to, reopened or edited since it last
            // listed it is refused. This close is the reader's own, made in the page with the note
            // in view, so it passes `--force`, as the embedding guide's notes table does.
            if verb != "reopen" {
                a.push("--force".to_string());
            }
            if let Some(note) = body
                .get("resolvedBy")
                .and_then(|r| r.get("note"))
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
            {
                a.extend(["--note".to_string(), note.to_string()]);
            }
            args = a;
            ("PATCH", "200 OK")
        }
        ("POST", "replies") => {
            let Some(text) = body.get("body").and_then(Value::as_str) else {
                return status("400 Bad Request", error("expected {body}"));
            };
            let mut a: Vec<String> = ["notes", "reply", id, "--body", text]
                .map(String::from)
                .to_vec();
            // mdrev 1.1.60 (#s211): the page names each Send, and a Send repeated after its answer
            // was lost carries the same name, which the CLI answers with the reply its first try
            // wrote. A new note's name rides in the body `notes add` reads whole; a reply's is a
            // flag. The CLI judges the name's shape and refuses a bad one in its own words.
            if let Some(key) = body
                .get("saveId")
                .and_then(Value::as_str)
                .filter(|k| !k.is_empty())
            {
                a.extend(["--save-id".to_string(), key.to_string()]);
            }
            args = a;
            ("POST", "200 OK")
        }
        ("DELETE", "") => {
            args = ["notes", "delete", id].map(String::from).to_vec();
            ("DELETE", "204 No Content")
        }
        ("DELETE", t) if t.starts_with("replies/") => {
            let at = percent_decode(&t["replies/".len()..]);
            args = vec![
                "notes".into(),
                "delete-reply".into(),
                id.into(),
                "--at".into(),
                at,
            ];
            ("DELETE", "200 OK")
        }
        // Hiding is a shared thread's operation: the detached tab's (#s10), never the pane's (#s6).
        ("POST", "hide") if shares(viewer) => {
            let Some(hidden) = body.get("hidden").and_then(Value::as_bool) else {
                return status("400 Bad Request", error("expected {hidden}"));
            };
            let verb = if hidden { "hide" } else { "unhide" };
            args = ["notes", verb, id].map(String::from).to_vec();
            ("POST", "200 OK")
        }
        ("POST", "hide") => {
            return HttpResponse::not_found("shared review is not offered by this host")
        }
        // #s232: Share — the reader's press under the drafts an agent wrote on their note, which
        // become the reader's shared records (mdrev's contract, "Share"; `{edits}` read whole from
        // stdin). A shared operation, so the detached tab's; the pane answers 404, as a host
        // without the route does, and the viewer then shows the drafts with no Share.
        ("POST", "share") if shares(viewer) => {
            args = ["notes", "share", id].map(String::from).to_vec();
            input = Some(req.body);
            ("POST", "200 OK")
        }
        ("POST", "share") => {
            return HttpResponse::not_found("shared review is not offered by this host")
        }
        _ => return HttpResponse::method_not_allowed("no such note operation"),
    };
    if let Some(r) = req.deny_mutation(method) {
        return r;
    }
    let _one_at_a_time = document_lock(d);
    let mut argv: Vec<&str> = args.iter().map(String::as_str).collect();
    if viewer.is_some() {
        argv.push("--viewer");
    }
    let out = cli_as(rel, &d.root, &argv, input, viewer);
    if out.code != 0 {
        return cli_error(&out);
    }
    if ok == "204 No Content" {
        return status(ok, Vec::new());
    }
    status(ok, out.out)
}

/// The shared-review routes (#s10), on the detached tab's prefix only: `GET review` is the store's
/// state; `POST review/fetch` brings the machine's copy up to date and answers the state after it,
/// and with `{rightStore}` takes the reader's yes to another store at the store's address;
/// `POST review/push {ids}` sends those unpushed records (a person's press, so `--viewer`), or with
/// `auto: true` those the reader's standing instruction sends without a press;
/// `POST review/auto-push {on}` is that instruction, off until the reader turns it on, and
/// `{unticked, page}` what an open push list took out of it;
/// `POST review/pair {email, name, override?}` confirms the pairing an agent asked for, or answers
/// 400 with the store's words when the email is not the server account's and nothing was ticked.
/// Each runs `mdrev-cli review …` for the document's checkout, with the viewer key.
fn review(rel: &Release, d: &Doc, req: &Request, route: &str, viewer: &Viewer) -> HttpResponse {
    let run = |args: &[&str]| cli_as(rel, &d.root, args, None, Some(viewer));
    let state = || {
        let out = run(&["review", "status"]);
        if out.code != 0 {
            return cli_error(&out);
        }
        HttpResponse::json(String::from_utf8_lossy(&out.out).into_owned())
    };
    let body: Value = serde_json::from_slice(req.body).unwrap_or(Value::Null);
    match (req.method, route) {
        ("GET", "review") => state(),
        ("POST", "review/fetch") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            // mdrev 1.1.109: where the store at the notes' address was swapped for another, the
            // viewer asks the reader, and their yes is `{rightStore}` — the tip they were shown, or
            // null where they were shown that none is. Without it this is the plain fetch.
            let right = match body.get("rightStore") {
                None => None,
                Some(Value::Null) => Some("none"),
                Some(Value::String(tip)) if commit_id(tip) => Some(tip.as_str()),
                Some(_) => {
                    return status(
                        "400 Bad Request",
                        error("rightStore is a full commit id or null"),
                    )
                }
            };
            let mut args = vec!["review", "fetch"];
            if let Some(tip) = right {
                args.extend(["--right-store", tip]);
            }
            // Draft 8 (#s54): `--viewer` is what sends the read marks and subscriptions due to go, and
            // writes the reader's starting read mark at the first fetch. A host from before draft 8
            // must leave it off; this one answers `review/subscribers`, so it offers draft 8.
            args.push("--viewer");
            let out = run(&args);
            if out.code != 0 {
                return gateway(&out);
            }
            state()
        }
        ("POST", "review/push") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            // mdrev's auto-push (#s1460) marks a push no press asked for with `auto: true`. Any other
            // word for it is refused: passed on without its mark, it would go as the reader's press.
            let auto = match body.get("auto") {
                None | Some(Value::Bool(false)) => false,
                Some(Value::Bool(true)) => true,
                Some(_) => return status("400 Bad Request", error("auto is true or false")),
            };
            let with_code = body.get("withCode").and_then(Value::as_bool) == Some(true);
            let ids: Vec<&str> = body
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if ids.iter().any(|id| !record_id(id)) {
                return status("400 Bad Request", error("no such record id"));
            }
            if auto {
                // It names what goes, and code never goes without a press.
                if ids.is_empty() || with_code {
                    return status(
                        "400 Bad Request",
                        error("an automatic push names its records and takes no code"),
                    );
                }
                // `review push --auto` splits off what waits for a press, and doesn't ask whether
                // the reader turned auto-push on: the page does, from an answer that may be old.
                let now = run(&["review", "status"]);
                if now.code != 0 {
                    return gateway(&now);
                }
                let now: Value = serde_json::from_slice(&now.out).unwrap_or(Value::Null);
                if now.pointer("/autoPush/on").and_then(Value::as_bool) != Some(true) {
                    return status("409 Conflict", error("auto-push is off: nothing was sent"));
                }
            }
            let joined = ids.join(",");
            let mut args = vec!["review", "push"];
            if !ids.is_empty() {
                args.extend(["--ids", &joined]);
            }
            // The reader ticked "push the branch too": the notes sit on commits no remote has, and
            // the viewer offers to push that branch first (mdrev 1.1.28, as its own host does).
            if with_code {
                args.push("--with-code");
            }
            if auto {
                args.push("--auto");
            }
            args.push("--viewer");
            let out = run(&args);
            if out.code != 0 {
                return gateway(&out);
            }
            HttpResponse::json(String::from_utf8_lossy(&out.out).into_owned())
        }
        // mdrev 1.1.109's auto-push (#s1460, the contract's "Auto-push, the reader's own standing
        // instruction"): the reader's switch, and what an open push list took out of it, held on this
        // machine so that no page's timer sends it. Both are kept by mdrev-cli for the person this
        // machine is paired as, and it refuses an agent; the answer is the state after them.
        ("POST", "review/auto-push") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            let bad = |why: &str| status("400 Bad Request", error(why));
            let on = match body.get("on") {
                None => None,
                Some(Value::Bool(on)) => Some(*on),
                Some(_) => return bad("on is true or false"),
            };
            // The list's whole set: an id this side can't read is refused, never left out, since a
            // record left out of the set is one the next automatic push sends.
            let unticked = match body.get("unticked") {
                None => None,
                Some(Value::Array(ids)) => {
                    let ids: Option<Vec<&str>> = ids
                        .iter()
                        .map(|id| id.as_str().filter(|id| record_id(id)))
                        .collect();
                    match ids {
                        Some(ids) => Some(ids.join(",")),
                        None => return bad("no such record id"),
                    }
                }
                Some(_) => return bad("unticked is a list of record ids"),
            };
            if on.is_none() && unticked.is_none() {
                return bad("expected {on} or {unticked, page}");
            }
            let mut args = vec!["review", "auto-push"];
            if let Some(on) = on {
                args.push(if on { "--on" } else { "--off" });
            }
            if let Some(ids) = &unticked {
                // An empty set is passed on: it lets go of what this page's list held.
                args.extend(["--unticked", ids]);
                // Whose list it is, so one page's list never lets go of another's. A name that is not
                // one is left out, and the hold is then kept under a terminal's name (the contract).
                if let Some(page) = body
                    .get("page")
                    .and_then(Value::as_str)
                    .filter(|p| page_name(p))
                {
                    args.extend(["--page", page]);
                }
            }
            args.push("--viewer");
            let out = run(&args);
            if out.code != 0 {
                return cli_error(&out);
            }
            state()
        }
        ("POST", "review/pair") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            let text = |k: &str| {
                body.get(k)
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
            };
            let mut args = vec!["review", "pair", "--confirm", "--viewer"];
            if let Some(email) = text("email") {
                args.extend(["--email", email]);
            }
            if let Some(name) = text("name") {
                args.extend(["--name", name]);
            }
            if body.get("override").and_then(Value::as_bool) == Some(true) {
                args.push("--override");
            }
            // The reader ticked keeping the name for every project (mdrev 1.1.33, #s71): the
            // pairing's name becomes the machine's display name where it has none.
            if body.get("keepName").and_then(Value::as_bool) == Some(true) {
                args.push("--keep-name");
            }
            let out = run(&args);
            if out.code != 0 {
                return cli_error(&out);
            }
            state()
        }
        // Draft 8 (#s54, mdrev 1.1.26+, the contract's "Subscriptions"): read marks and
        // subscriptions. Answering `review/subscribers` is how the viewer learns this host offers
        // them; each runs mdrev-cli with the viewer key, and a refusal is 400 with its words.
        ("GET", "review/subscribers") => {
            json_or_error(run(&["review", "subscribers", "--path", &d.rel]))
        }
        ("GET", "review/lookup") => {
            let Some(email) = param(req, "email").filter(|e| email_like(e)) else {
                return status(
                    "400 Bad Request",
                    error("expected ?email= an email address"),
                );
            };
            json_or_error(run(&["review", "lookup", "--email", &email]))
        }
        ("POST", "review/subscribe" | "review/unsubscribe") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            let verb = route.trim_start_matches("review/");
            let mut args = vec!["review", verb];
            // `doc`: the document; else the project.
            if body.get("doc").and_then(Value::as_bool) == Some(true) {
                args.extend(["--path", &d.rel]);
            }
            let email = body
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if verb == "subscribe" && !email.is_empty() {
                if !email_like(email) {
                    return status("400 Bad Request", error("not an email address"));
                }
                args.extend(["--email", email]);
            }
            args.push("--viewer");
            json_or_error(run(&args))
        }
        ("POST", "review/confirm") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            let code = body
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if code.is_empty()
                || code.len() > 32
                || !code.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                return status("400 Bad Request", error("expected {code}"));
            }
            json_or_error(run(&["review", "confirm", "--code", code, "--viewer"]))
        }
        ("POST", "review/read") => {
            if let Some(r) = req.deny_mutation("POST") {
                return r;
            }
            let ids: Vec<&str> = body
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if ids.iter().any(|id| !record_id(id)) {
                return status("400 Bad Request", error("no such record id"));
            }
            let now = body.get("now").and_then(Value::as_bool) == Some(true);
            if ids.is_empty() && !now {
                return status("400 Bad Request", error("expected {ids} or {now: true}"));
            }
            let joined = ids.join(",");
            let mut args = vec!["review", "read"];
            if !ids.is_empty() {
                args.extend(["--ids", &joined]);
            }
            // The page hiding or closing (sent with keepalive): send what waits.
            if now {
                args.push("--now");
            }
            args.push("--viewer");
            json_or_error(run(&args))
        }
        _ => HttpResponse::not_found("no such route"),
    }
}

/// The CLI's JSON as the answer, or its refusal as the contract's status (400 for a refusal).
fn json_or_error(out: Out) -> HttpResponse {
    if out.code != 0 {
        return cli_error(&out);
    }
    HttpResponse::json(String::from_utf8_lossy(&out.out).into_owned())
}

/// An email address as a route takes one: one `@` with something on each side, no space, never an
/// option, and of a sane length — mdrev-cli judges the rest.
fn email_like(e: &str) -> bool {
    let Some((local, domain)) = e.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.contains('@')
        && e.len() <= 254
        && !e.starts_with('-')
        && !e.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A whole commit id as git writes it, SHA-1 or SHA-256, in lower case.
fn commit_id(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A shared record's id, as the store writes it: plain characters only, so it can never reach the
/// CLI as an option.
fn record_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A push list's page as mdrev's own hosts take its name: a letter or digit, then letters, digits,
/// `-` and `_`, 64 at most, so it can never reach the CLI as an option.
fn page_name(p: &str) -> bool {
    p.len() <= 64
        && p.starts_with(|c: char| c.is_ascii_alphanumeric())
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A fetch or a push that failed is the store's own words, as a 502 (the contract's code for them).
fn gateway(out: &Out) -> HttpResponse {
    let message = out.err.trim().trim_start_matches("mdrev-cli: ");
    status(
        "502 Bad Gateway",
        error(if message.is_empty() {
            "the review store did not answer"
        } else {
            message
        }),
    )
}

/// One document's note writes, one at a time: the CLI rewrites the sidecar on every change but
/// create, so two closes at the same instant could lose one another (guide §6).
fn document_lock(d: &Doc) -> std::sync::MutexGuard<'static, ()> {
    type Locks = Mutex<HashMap<String, &'static Mutex<()>>>;
    static LOCKS: OnceLock<Locks> = OnceLock::new();
    // One lock per DOCUMENT ever written, made once and kept for the life of the process — a
    // handful in practice — so the guard can outlive the map's own lock.
    let mut locks = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let lock = *locks
        .entry(format!("{}\0{}", d.root, d.rel))
        .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))));
    drop(locks);
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------------------ processes

struct Out {
    code: i32,
    out: Vec<u8>,
    err: String,
}

/// How long one `mdrev-cli` call may take before the request gives up on it.
const CLI_TIMEOUT: Duration = Duration::from_secs(30);

/// Run the kit's `mdrev-cli` in `root`, with `--root root` as mdrev-v2 does. Output is read on
/// threads while the child runs — a note list larger than a pipe buffer would otherwise hold the
/// child and this request against each other until the timeout.
///
/// `viewer` (#s10) puts mdrev's viewer key and its state directory in the child's environment,
/// which is what makes `--viewer` believed. Without one the key is REMOVED from the environment,
/// so the pane's calls can never inherit it.
fn cli_as(
    rel: &Release,
    root: &str,
    args: &[&str],
    stdin: Option<&[u8]>,
    viewer: Option<&Viewer>,
) -> Out {
    let Some((program, lead)) = rel.cli_argv().and_then(|a| a.split_first()) else {
        return Out {
            code: -1,
            out: Vec::new(),
            err: format!("mdrev-cli needs node >= {NODE_MAJOR}, and this machine has none"),
        };
    };
    let mut command = Command::new(program);
    // One key or none, never both: the pane's notes key can never be read as the viewer key, nor the
    // monitor's own environment lend either.
    command
        .env_remove("MDREV_VIEWER_KEY")
        .env_remove("MDREV_NOTES_KEY");
    if let Some(v) = viewer {
        let var = match v.kind {
            KeyKind::Viewer => "MDREV_VIEWER_KEY",
            KeyKind::Notes => "MDREV_NOTES_KEY",
        };
        command
            .env(var, &v.key)
            .env("MDREV_STATE_DIR", &v.state_dir);
    }
    let spawned = command
        .args(lead)
        .args(args)
        .args(["--root", root])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            return Out {
                code: -1,
                out: Vec::new(),
                err: format!("could not run mdrev-cli: {e}"),
            }
        }
    };
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(stdin.unwrap_or_default());
    }
    let drain = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_t = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err_t = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + CLI_TIMEOUT;
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break -2;
            }
        }
    };
    let out = out_t.join().unwrap_or_default();
    let err = String::from_utf8_lossy(&err_t.join().unwrap_or_default()).into_owned();
    Out { code, out, err }
}

/// The CLI's exit code, as the contract's status: 1 a bad request, 2 no such note or document.
fn cli_error(out: &Out) -> HttpResponse {
    let message = out.err.trim().trim_start_matches("mdrev-cli: ").to_string();
    let message = if message.is_empty() {
        "mdrev-cli failed".to_string()
    } else {
        message
    };
    let code = match out.code {
        1 => "400 Bad Request",
        2 => "404 Not Found",
        -2 => "504 Gateway Timeout",
        _ => "502 Bad Gateway",
    };
    status(code, json!({ "error": message }).to_string().into_bytes())
}

fn git(root: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        // A document named `:(glob)*.md` is a name, never pathspec magic.
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

// ---------------------------------------------------------------------------------- helpers

fn param(req: &Request, key: &str) -> Option<String> {
    query_get(req.query, key).map(percent_decode)
}

fn is_hex(s: &str, min: usize) -> bool {
    (min..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn error(message: &str) -> Vec<u8> {
    json!({ "error": message }).to_string().into_bytes()
}

fn status(code: &'static str, body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        code,
        content_type: "application/json",
        body,
        headers: Vec::new(),
        stream: None,
    }
}

/// The version the app shell names in its page, so it knows whether — and where — to load mdrev.
pub fn version() -> Option<&'static str> {
    release().map(|r| r.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Presentation;
    use crate::fold::FoldPolicy;
    use crate::html_export::serve::{RootLock, ServiceConfig};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cr-mdrev-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A bundle as a binary carries one: both entries, a lazy chunk, and an SVG the route must
    /// refuse — sorted by path, as the kit's build writes it.
    static TEST_BUNDLE: &[(&str, &[u8])] = &[
        ("THIRD-PARTY-NOTICES.txt", b"MIT"),
        ("chunks/c-1a2b.js", b"export {};"),
        ("favicon.svg", b"<svg/>"),
        ("mdrev.css", b".mdrev-host{}"),
        ("mdrev.js", b"export const mountMdrev = 1;"),
    ];

    impl Release {
        /// A release whose CLI is already resolved: `argv` runs it, `None` is a machine without node.
        fn fixed(argv: Option<Vec<OsString>>) -> Release {
            Release {
                version: "9.9.9",
                bundle: TEST_BUNDLE,
                kit: None,
                dir: PathBuf::new(),
                cli: OnceLock::from(argv),
                state: None,
            }
        }
    }

    /// #s426: the keys come from the state directory given at install, and from nowhere else. A
    /// directory mdrev has run in gives its viewer key and a notes key, made there once; one it
    /// has not (no such directory) gives neither and makes nothing.
    #[test]
    fn the_keys_come_from_the_given_state_directory() {
        let dir = scratch("keys");
        let state = dir.join("state");
        assert!(viewer_in(state.clone()).is_none());
        assert!(notes_key_in(state.clone()).is_none());
        assert!(!state.exists(), "no directory is made");

        std::fs::create_dir_all(&state).unwrap();
        assert!(viewer_in(state.clone()).is_none(), "no token yet");
        std::fs::write(state.join("token"), "viewer-key\n").unwrap();
        let viewer = viewer_in(state.clone()).expect("the viewer key");
        assert_eq!(
            (viewer.key.as_str(), viewer.kind),
            ("viewer-key", KeyKind::Viewer)
        );
        assert_eq!(viewer.state_dir, state);

        let notes = notes_key_in(state.clone()).expect("a notes key, made");
        assert_eq!(notes.kind, KeyKind::Notes);
        assert_eq!(notes.key.len(), 64, "{}", notes.key);
        let again = notes_key_in(state.clone()).expect("the same one");
        assert_eq!(again.key, notes.key, "never replaced");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s426: this user's mdrev state directory is `MDREV_STATE_DIR` when it is absolute, else
    /// `~/.mdrev`; with neither, none. The monitor installs it; a host passes its own or none.
    #[test]
    fn this_users_mdrev_state_is_the_named_directory_or_home_s() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(
            state_dir_from(os("/srv/mdrev"), os("/Users/tern")),
            Some(PathBuf::from("/srv/mdrev"))
        );
        assert_eq!(
            state_dir_from(os("relative/mdrev"), os("/Users/tern")),
            Some(PathBuf::from("/Users/tern/.mdrev")),
            "a relative name is not taken"
        );
        assert_eq!(
            state_dir_from(None, os("/Users/tern")),
            Some(PathBuf::from("/Users/tern/.mdrev"))
        );
        assert_eq!(state_dir_from(None, None), None);
    }

    /// An executable script at `at` — the stand-in CLI, or a stand-in node.
    /// An executable script at `at`. The FINAL file is written by a `cp` child, never by this
    /// process: on Linux, exec'ing a file that any process holds open for writing fails with
    /// ETXTBSY, and a test thread that forks while another thread is writing hands its child a
    /// copy of that write descriptor until the child execs. CI caught it —
    /// `a_node_fits_when_it_runs_and_is_20_or_later` saw a freshly written `echo v20.0.0` fail
    /// to run — and macOS, which does not refuse, never will. Only the temporary is ours to
    /// write, and nothing execs the temporary.
    fn script(at: &Path, body: &str) -> PathBuf {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let draft = at.with_extension("draft");
        std::fs::write(&draft, body).unwrap();
        let copied = Command::new("cp").arg(&draft).arg(at).status().unwrap();
        assert!(copied.success(), "cp {} {}", draft.display(), at.display());
        std::fs::remove_file(&draft).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        at.to_path_buf()
    }

    /// A stand-in `mdrev-cli`: records every call (argv, and stdin for `add`), answers
    /// `revisions` with the fixture repository's REAL commits in the contract's shape, and
    /// fails the way the real one does — exit 2 for a missing note, 1 for anything unknown.
    const FAKE_CLI: &str = r#"#!/bin/sh
here="$(cd "$(dirname "$0")" && pwd)"
printf '%s notes=%s key=%s\n' "$*" "${MDREV_NOTES_KEY:+set}" "${MDREV_VIEWER_KEY:+set}" >> "$here/calls.log"
case "$1" in
  review)
    case "$2" in
      status) if [ -f "$here/auto" ]; then echo '{"configured":true,"paired":{"email":"me@example.com"},"pending":[],"autoPush":{"on":'"$(cat "$here/auto")"',"ids":[],"held":[]}}'; else echo '{"configured":true,"paired":false,"pending":[]}'; fi ;;
      auto-push) if [ ! -f "$here/auto" ]; then echo "mdrev-cli: this machine is not paired with a review store" >&2; exit 1; fi
        case "$*" in *--on*) printf true > "$here/auto" ;; *--off*) printf false > "$here/auto" ;; esac; echo '{}' ;;
      fetch) case "$*" in *"--right-store dead"*) echo "mdrev-cli: another store is there now" >&2; exit 1 ;; esac; echo '{"fetched":true}' ;;
      push) echo '{"sent":["shr-1"]}' ;;
      pair) case "$*" in *nobody@*) echo "mdrev-cli: that email is not the account's" >&2; exit 1 ;; esac; echo '{"paired":true}' ;;
      subscribers) echo '{"project":[],"document":[{"email":"me@example.com","name":"Me"}]}' ;;
      lookup) echo '{"email":"me@example.com","names":{"email":"me@example.com"}}' ;;
      subscribe) case "$*" in *other@*) echo '{"confirm":{"email":"other@example.com","via":"email"}}' ;; *) echo '{"subscribed":true}' ;; esac ;;
      confirm) case "$*" in *000000*) echo "mdrev-cli: that code does not match" >&2; exit 1 ;; esac; echo '{"subscribed":true}' ;;
      unsubscribe) echo '{"unsubscribed":true}' ;;
      read) echo '{"marked":2}' ;;
    esac ;;
  revisions)
    git log --format='{"rev":"%H","date":"%aI","author":"%an","subject":"%s","path":"'"$3"'"}' -- "$3" | paste -sd, - | sed 's/^/[/; s/$/]/' ;;
  text) printf 'from the cli' ;;
  notes)
    case "$2" in
      list) case "$*" in
          *--records*) if [ -f "$here/blob" ]; then echo '[{"id":"ann-1","body":"hi","blob":"'"$(cat "$here/blob")"'"}]'; else echo '[{"id":"ann-1","body":"hi"}]'; fi ;;
          *) echo '[{"path":"docs/doc.md","annotation":{"id":"ann-1","body":"hi"},"state":"exact"}]' ;;
        esac ;;
      add) cat > "$here/stdin.json"; echo '{"id":"ann-2","body":"filed"}' ;;
      share) cat > "$here/share.json"; echo '{"id":"'"$3"'","sharedAs":["shr-9"]}' ;;
      delete) if [ "$3" = "ann-missing" ]; then echo "mdrev-cli: no such note" >&2; exit 2; fi; echo '{"deleted":true}' ;;
      *) echo '{"id":"'"$3"'","status":"'"$2"'"}' ;;
    esac ;;
  *) echo "mdrev-cli: unknown command" >&2; exit 1 ;;
esac
"#;

    fn git_in(repo: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    }

    struct Fx {
        _dir: PathBuf,
        repo: PathBuf,
        live: SessionService,
        rel: Release,
        kit: PathBuf,
        first: String,
    }

    /// A checkout with `docs/doc.md` committed twice ("# One", then "# Two"), an image and a text
    /// file beside it, a session whose cwd is the checkout (so containment explains it), and a
    /// release whose CLI is the stand-in.
    fn fx(name: &str) -> Fx {
        let dir = scratch(name);
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        git_in(&repo, &["init", "-q"]);
        std::fs::write(repo.join("docs/doc.md"), "# One\n").unwrap();
        git_in(&repo, &["add", "."]);
        git_in(&repo, &["commit", "-qm", "one"]);
        let first = String::from_utf8(
            Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();
        std::fs::write(repo.join("docs/doc.md"), "# Two\n").unwrap();
        git_in(&repo, &["commit", "-qam", "two"]);
        std::fs::write(repo.join("docs/img.png"), [0x89, b'P', b'N', b'G']).unwrap();
        std::fs::write(repo.join("docs/notes.txt"), "plain").unwrap();
        std::fs::write(repo.join("docs/other.md"), "# Other").unwrap();
        let store = dir.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let sess = store.join("s.jsonl");
        std::fs::write(
            &sess,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\"timestamp\":\"2026-09-24T10:00:00Z\"}}\n",
                repo.display()
            ),
        )
        .unwrap();
        let live = SessionService::new(ServiceConfig {
            cache_root: None,
            presentation: Presentation::Html,
            fold: FoldPolicy::default(),
            scratch: dir.join("scratch"),
            root_lock: RootLock::PerSession,
        })
        .unwrap();
        live.register_root(&sess);
        let kit = dir.join("kit");
        let cli = script(&kit.join("mdrev-cli"), FAKE_CLI);
        let rel = Release::fixed(Some(vec![cli.into_os_string()]));
        Fx {
            _dir: dir,
            repo,
            live,
            rel,
            kit,
            first,
        }
    }

    fn stamp(abs: &str) -> String {
        sig::sign(Cap::File, abs).unwrap()
    }

    fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    /// The query every document route carries: the collection, the path in it, its stamp.
    fn doc_query(f: &Fx, rel: &str) -> String {
        let root = f.repo.display().to_string();
        let abs = format!("{root}/{rel}");
        format!("root={}&path={}&cap={}", enc(&root), enc(rel), stamp(&abs))
    }

    fn call(f: &Fx, held: &Mutex<Held>, route: &str, req: &Request) -> HttpResponse {
        contract(Some(&f.rel), Some(&f.live), req, route, held, None)
    }

    fn req<'a>(method: &'a str, query: &'a str, body: &'a [u8], paired: bool) -> Request<'a> {
        Request {
            method,
            name: "api/mdrev/x",
            query,
            body,
            authenticated: paired,
            origin_ok: true,
            masked: false,
        }
    }

    fn calls(f: &Fx) -> String {
        std::fs::read_to_string(f.kit.join("calls.log")).unwrap_or_default()
    }

    // ---------------------------------------------------------------------- the kit

    #[test]
    fn the_bundle_is_served_from_the_binary_under_its_version_and_nothing_else_is() {
        let rel = Release::fixed(None);
        let r = bundle_file(Some(&rel), "9.9.9/mdrev.js");
        assert_eq!(
            (r.code, r.content_type, r.body.as_slice()),
            (
                "200 OK",
                "text/javascript; charset=utf-8",
                b"export const mountMdrev = 1;".as_slice()
            )
        );
        assert!(
            r.headers.iter().any(|h| h.contains("immutable")),
            "the prefix is versioned"
        );
        assert_eq!(
            bundle_file(Some(&rel), "9.9.9/chunks/c-1a2b.js").code,
            "200 OK"
        );
        assert_eq!(
            bundle_file(Some(&rel), "9.9.9/mdrev.css").content_type,
            "text/css; charset=utf-8"
        );
        let notices = bundle_file(Some(&rel), "9.9.9/THIRD-PARTY-NOTICES.txt");
        assert_eq!(
            (notices.code, notices.content_type),
            ("200 OK", "text/plain; charset=utf-8")
        );
        for refused in [
            "9.9.8/mdrev.js",    // another version: a page from before the pin moved
            "9.9.9/../mdrev.js", // the table names files, never a way out of it
            "9.9.9/./mdrev.js",
            "9.9.9//mdrev.js",
            "9.9.9/chunks",      // a directory is not a file
            "9.9.9/favicon.svg", // in the bundle, but an SVG is a script host on this origin
            "9.9.9/missing.js",
            "9.9.9",
        ] {
            assert_eq!(
                bundle_file(Some(&rel), refused).code,
                "404 Not Found",
                "{refused}"
            );
        }
        assert_eq!(bundle_file(None, "9.9.9/mdrev.js").code, "404 Not Found");
    }

    #[test]
    fn node_is_mdrev_s_own_choice_else_the_path_s_else_a_brew_prefix() {
        let d = scratch("node");
        let at = |p: &str| script(&d.join(p), "");
        let (old, new, brew) = (at("old/node"), at("new/node"), at("brew/bin/node"));
        // "Fits" stands for `node --version` >= 20 (held below): here, anything but the old one.
        let fits = |n: &Path| !n.starts_with(d.join("old"));
        let path = std::env::join_paths([d.join("missing"), d.join("old"), d.join("new")]).unwrap();
        let fallbacks = [brew.to_str().unwrap()];
        assert_eq!(
            find_node(None, Some(path.clone()), &fallbacks, &fits),
            Some(new.clone()),
            "the first node on PATH that fits"
        );
        assert_eq!(
            find_node(None, None, &fallbacks, &fits),
            Some(brew.clone()),
            "a brew prefix, for a monitor started without brew on its PATH"
        );
        assert_eq!(
            find_node(Some(new.clone().into()), None, &fallbacks, &fits),
            Some(new),
            "MDREV_NODE"
        );
        assert_eq!(
            find_node(Some(old.into()), Some(path), &fallbacks, &fits),
            None,
            "MDREV_NODE is final, as in mdrev's own launchers — how a case takes node away"
        );
        assert_eq!(
            find_node(Some(OsString::new()), None, &fallbacks, &fits),
            Some(brew),
            "an empty MDREV_NODE is unset, as `${{MDREV_NODE:-node}}` reads it"
        );
        assert_eq!(find_node(None, None, &[], &fits), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_node_fits_when_it_runs_and_is_20_or_later() {
        let d = scratch("fits");
        for (i, (body, fits)) in [
            ("echo v24.15.0", true),
            ("echo v20.0.0", true),
            ("echo v18.19.1", false),
            ("echo nonsense", false),
            ("echo v22.1.0; exit 1", false),
        ]
        .into_iter()
        .enumerate()
        {
            let node = script(&d.join(format!("n{i}")), &format!("#!/bin/sh\n{body}\n"));
            assert_eq!(node_fits(&node), fits, "{body}");
        }
        assert!(!node_fits(&d.join("absent")));
    }

    /// #s54: mdrev's draft 8 on the detached tab's prefix. Each route runs mdrev-cli with the viewer
    /// key and the contract's flags; a fetch now passes `--viewer` (it sends the read marks and
    /// subscriptions due to go); a refusal is 400 with the CLI's words; an id, an email or a code
    /// that is not one never reaches the CLI; and every write is a paired client's.
    #[test]
    fn the_detached_tab_answers_draft_8() {
        let f = fx("draft8");
        let held = Mutex::new(Held::default());
        let key = Viewer {
            state_dir: f.kit.join("state"),
            key: "k3y".into(),
            kind: KeyKind::Viewer,
        };
        let q = doc_query(&f, "docs/doc.md");
        let tab = |method: &str, route: &str, query: &str, body: &[u8], paired: bool| {
            contract(
                Some(&f.rel),
                Some(&f.live),
                &req(method, &format!("{q}{query}"), body, paired),
                route,
                &held,
                Some(&key),
            )
        };
        let ok = |r: HttpResponse| {
            assert_eq!(r.code, "200 OK", "{}", String::from_utf8_lossy(&r.body));
            String::from_utf8_lossy(&r.body).into_owned()
        };
        let log = || calls(&f);

        let subs = ok(tab("GET", "review/subscribers", "", b"", true));
        assert!(subs.contains("me@example.com"), "{subs}");
        assert!(log().contains("review subscribers --path docs/doc.md --root"));
        ok(tab(
            "GET",
            "review/lookup",
            "&email=me%40example.com",
            b"",
            true,
        ));
        assert!(log().contains("review lookup --email me@example.com --root"));
        ok(tab(
            "POST",
            "review/subscribe",
            "",
            br#"{"doc":true}"#,
            true,
        ));
        assert!(log().contains("review subscribe --path docs/doc.md --viewer --root"));
        ok(tab(
            "POST",
            "review/subscribe",
            "",
            br#"{"doc":false}"#,
            true,
        ));
        assert!(
            log().contains("review subscribe --viewer --root"),
            "the project: no --path"
        );
        let code = ok(tab(
            "POST",
            "review/subscribe",
            "",
            br#"{"doc":true,"email":"other@example.com"}"#,
            true,
        ));
        assert!(
            code.contains("\"confirm\""),
            "a code went to another email: {code}"
        );
        ok(tab(
            "POST",
            "review/confirm",
            "",
            br#"{"code":"123456"}"#,
            true,
        ));
        assert!(log().contains("review confirm --code 123456 --viewer --root"));
        let wrong = tab("POST", "review/confirm", "", br#"{"code":"000000"}"#, true);
        assert_eq!(wrong.code, "400 Bad Request");
        assert!(
            String::from_utf8_lossy(&wrong.body).contains("does not match"),
            "the CLI's words"
        );
        ok(tab(
            "POST",
            "review/unsubscribe",
            "",
            br#"{"doc":true}"#,
            true,
        ));
        assert!(log().contains("review unsubscribe --path docs/doc.md --viewer --root"));
        ok(tab(
            "POST",
            "review/read",
            "",
            br#"{"ids":["shr-1","shr-2"]}"#,
            true,
        ));
        assert!(log().contains("review read --ids shr-1,shr-2 --viewer --root"));
        ok(tab(
            "POST",
            "review/read",
            "",
            br#"{"ids":[],"now":true}"#,
            true,
        ));
        assert!(log().contains("review read --now --viewer --root"));
        ok(tab("POST", "review/fetch", "", b"{}", true));
        assert!(
            log().contains("review fetch --viewer --root"),
            "a fetch sends what is due"
        );
        // mdrev 1.1.109: `{rightStore}` is the reader's yes to `otherStore` — the tip they were
        // shown (a SHA-1 or a SHA-256 commit id), or null where they were shown that none is.
        let (sha1, sha256) = ("0a9f".repeat(10), "0a9f".repeat(16));
        let yes = |tip: Value| json!({ "rightStore": tip }).to_string().into_bytes();
        for (tip, arg) in [
            (json!(sha1), sha1.as_str()),
            (json!(sha256), sha256.as_str()),
            (Value::Null, "none"),
        ] {
            ok(tab("POST", "review/fetch", "", &yes(tip), true));
            let want = format!("review fetch --right-store {arg} --viewer --root");
            assert!(log().contains(&want), "{want}\n{}", log());
        }
        // A yes that mdrev-cli refuses, since the store there is another by now, is the contract's
        // 502 with its words: never a 200, after which the reader would think it was taken.
        let r = tab(
            "POST",
            "review/fetch",
            "",
            &yes(json!("dead".repeat(10))),
            true,
        );
        assert_eq!(r.code, "502 Bad Gateway");
        assert!(
            String::from_utf8_lossy(&r.body).contains("another store is there now"),
            "the CLI's words"
        );
        // Anything else is 400 and runs nothing: no abbreviation, no capitals, never an option.
        let before = log();
        for bad in [
            json!("none"),
            json!(""),
            json!(sha1[1..]),
            json!(format!("{sha1}0")),
            json!(sha256[1..]),
            json!(sha1.to_uppercase()),
            json!("g".repeat(40)),
            json!(format!("--{}", "a".repeat(38))),
            json!(7),
            json!(true),
            json!([sha1]),
            json!({ "tip": sha1 }),
        ] {
            let r = tab("POST", "review/fetch", "", &yes(bad.clone()), true);
            assert_eq!(r.code, "400 Bad Request", "{bad}");
        }
        // The yes passes the guards every fetch passes: a paired page of this origin, the viewer
        // key, the document's own stamp.
        let good = yes(json!(sha1));
        assert_eq!(
            tab("POST", "review/fetch", "", &good, false).code,
            "401 Unauthorized"
        );
        let elsewhere = Request {
            origin_ok: false,
            ..req("POST", &q, &good, true)
        };
        assert_eq!(
            contract(
                Some(&f.rel),
                Some(&f.live),
                &elsewhere,
                "review/fetch",
                &held,
                Some(&key)
            )
            .code,
            "403 Forbidden"
        );
        assert_eq!(
            call(&f, &held, "review/fetch", &req("POST", &q, &good, true)).code,
            "404 Not Found",
            "the pane"
        );
        let unstamped = q.replace("cap=", "cap=0");
        assert_eq!(
            contract(
                Some(&f.rel),
                Some(&f.live),
                &req("POST", &unstamped, &good, true),
                "review/fetch",
                &held,
                Some(&key)
            )
            .code,
            "403 Forbidden",
            "another stamp"
        );
        assert_eq!(log(), before, "nothing ran");
        ok(tab(
            "POST",
            "review/push",
            "",
            br#"{"ids":["shr-1"],"withCode":true}"#,
            true,
        ));
        assert!(log().contains("review push --ids shr-1 --with-code --viewer --root"));
        // Nothing that is not an id, an email or a code reaches the CLI.
        for (route, body) in [
            ("review/read", &br#"{"ids":["--all"]}"#[..]),
            ("review/read", br#"{"ids":[]}"#),
            ("review/subscribe", br#"{"doc":true,"email":"--help"}"#),
            ("review/confirm", br#"{"code":"--x"}"#),
        ] {
            assert_eq!(
                tab("POST", route, "", body, true).code,
                "400 Bad Request",
                "{route} {body:?}"
            );
        }
        assert_eq!(
            tab("GET", "review/lookup", "&email=nobody", b"", true).code,
            "400 Bad Request"
        );
        // Every write is a paired client's.
        for route in [
            "review/subscribe",
            "review/unsubscribe",
            "review/confirm",
            "review/read",
        ] {
            assert_eq!(
                tab(
                    "POST",
                    route,
                    "",
                    br#"{"doc":true,"code":"1","ids":["shr-1"]}"#,
                    false
                )
                .code,
                "401 Unauthorized",
                "{route}"
            );
        }
        assert!(
            log().lines().all(|l| l.contains("key=set")),
            "every call carries the viewer key"
        );
    }

    #[test]
    fn the_cli_is_written_beside_its_package_json_and_over_anything_already_there() {
        let d = scratch("write");
        let kit = Kit {
            version: "9.9.9",
            bundle: TEST_BUNDLE,
            cli: b"// the pinned cli",
            package_json: br#"{"version":"9.9.9"}"#,
        };
        let cli = write_cli(&kit, &d).unwrap();
        assert_eq!(cli, d.join("9.9.9/mdrev-cli.js"));
        assert_eq!(std::fs::read(&cli).unwrap(), kit.cli);
        assert_eq!(
            std::fs::read(d.join("9.9.9/package.json")).unwrap(),
            kit.package_json,
            "`mdrev-cli --version` reads it beside itself"
        );
        std::fs::write(&cli, "tampered").unwrap();
        write_cli(&kit, &d).unwrap();
        assert_eq!(
            std::fs::read(&cli).unwrap(),
            kit.cli,
            "the binary's copy is the pin, not what a scratch directory held"
        );
    }

    // ------------------------------------------------------------- held documents

    #[test]
    fn held_text_is_content_addressed_stamped_and_bounded() {
        let f = fx("held");
        let held = Mutex::new(Held::default());
        let body = br##"{"name":"../odd name?.md","text":"# Hi\n"}"##;
        let r = call(&f, &held, "hold", &req("POST", "", body, false));
        assert_eq!(r.code, "200 OK", "{}", String::from_utf8_lossy(&r.body));
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v["root"], "held");
        let path = v["path"].as_str().unwrap().to_string();
        assert!(
            path.ends_with("/odd-name-.md"),
            "the name is a label, cleaned: {path}"
        );
        let again: Value =
            serde_json::from_slice(&call(&f, &held, "hold", &req("POST", "", body, false)).body)
                .unwrap();
        assert_eq!(again["path"], json!(path), "the same text is one entry");

        let cap = v["cap"].as_str().unwrap();
        let q = format!("root=held&path={}&cap={cap}", enc(&path));
        let text = call(&f, &held, "text", &req("GET", &q, b"", false));
        assert_eq!(
            (text.code, text.body.as_slice()),
            ("200 OK", b"# Hi\n".as_slice()),
            "held text needs no pairing: it never touches the disk"
        );
        assert_eq!(
            text.headers
                .iter()
                .filter(|h| h.starts_with("ETag: \""))
                .count(),
            1,
            "held text carries its tag too (#s832): {:?}",
            text.headers
        );
        for (route, want) in [
            ("revisions", "[]"),
            ("annotations", "[]"),
            ("stat", r#"{"mtimeMs":null}"#),
            ("edit-offer", r#"{"mtimeMs":null}"#),
        ] {
            assert_eq!(
                call(&f, &held, route, &req("GET", &q, b"", false)).body,
                want.as_bytes()
            );
        }
        assert_eq!(
            call(&f, &held, "annotations", &req("POST", &q, b"{}", true)).code,
            "403 Forbidden",
            "a document from a transcript takes no notes"
        );
        let wrong = format!("root=held&path={}&cap={}", enc(&path), "0".repeat(64));
        assert_eq!(
            call(&f, &held, "text", &req("GET", &wrong, b"", false)).code,
            "403 Forbidden"
        );
        // A stamp names one CAPABILITY: a file stamp for the same string opens nothing held.
        let as_file = format!("root=held&path={}&cap={}", enc(&path), stamp(&path));
        assert_eq!(
            call(&f, &held, "text", &req("GET", &as_file, b"", false)).code,
            "403 Forbidden"
        );

        let resolve =
            format!(r#"{{"from":{{"path":"{path}","cap":"{cap}"}},"targets":["a.png","b.md"]}}"#);
        let r = call(
            &f,
            &held,
            "resolve",
            &req("POST", "root=held", resolve.as_bytes(), false),
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&r.body).unwrap(),
            json!({"caps": [null, null]}),
            "text from a transcript has no folder for a reference to be relative to"
        );
        assert_eq!(
            call(&f, &held, "hold", &req("GET", "", b"", false)).code,
            "405 Method Not Allowed"
        );

        let mut store = Held::default();
        for i in 0..(HELD_MAX_DOCS + 6) {
            store.hold("d.md", format!("doc {i}"));
        }
        assert_eq!(store.docs.len(), HELD_MAX_DOCS, "bounded, oldest out");
        assert!(store.docs.values().all(|t| t != "doc 0"));
    }

    #[test]
    fn the_contract_is_absent_without_a_release_and_refuses_a_foreign_origin() {
        let f = fx("absent");
        let held = Mutex::new(Held::default());
        let r = contract(
            None,
            Some(&f.live),
            &req("GET", "", b"", true),
            "text",
            &held,
            None,
        );
        assert_eq!(r.code, "404 Not Found");
        let q = doc_query(&f, "docs/doc.md");
        let mut foreign = req("GET", &q, b"", true);
        foreign.origin_ok = false;
        assert_eq!(call(&f, &held, "text", &foreign).code, "403 Forbidden");
        assert_eq!(
            call(&f, &held, "events", &req("GET", "", b"", true)).code,
            "204 No Content"
        );
        assert_eq!(
            call(&f, &held, "reveal", &req("POST", "", b"{}", true)).code,
            "501 Not Implemented"
        );
        // 1.1.13's optional page log: a batch of `page.*` lines, answered with the one refusal
        // after which the page stops sending — with or without a document named beside it.
        let lines = br#"{"lines":[{"kind":"page.gone","was":"2026-09-26T03:45:31.000Z","road":"listing"}]}"#;
        assert_eq!(
            call(&f, &held, "log", &req("POST", "", lines, true)).code,
            "501 Not Implemented"
        );
        assert_eq!(
            call(&f, &held, "log", &req("POST", &q, lines, true)).code,
            "501 Not Implemented"
        );
        assert_eq!(
            call(&f, &held, "tree", &req("GET", "", b"", true)).code,
            "404 Not Found"
        );
        // mdrev 1.1.84's agent pairing is not offered: `seen` (a JSON body, no query) is the 404
        // after which the guest stops asking, with or without a document, paired or not.
        let seen = br#"{"root":"/r","path":"docs/doc.md"}"#;
        for (query, paired) in [("", true), (q.as_str(), true), ("", false)] {
            assert_eq!(
                call(
                    &f,
                    &held,
                    "pages/agent/seen",
                    &req("POST", query, seen, paired)
                )
                .code,
                "404 Not Found",
                "seen, query {query:?}, paired {paired}"
            );
        }
        assert_eq!(
            call(&f, &held, "pages/agent/pair", &req("GET", "", b"", true)).code,
            "404 Not Found"
        );
        // #s6: shared review (1.1.18+) is not offered from the pane — every review route is the
        // contract's 404, with a document named or not, so the guest draws no Share and no Push
        // and nothing reaches a review store from here.
        for (method, route, body) in [
            ("GET", "review", &b""[..]),
            ("POST", "review/fetch", b"{}"),
            ("POST", "review/push", br#"{"ids":["shr-1"]}"#),
            ("POST", "review/pair", br#"{"email":"a@b.c","name":"n"}"#),
            // Draft 8 (#s54): the viewer takes a 404 here for a host from before it.
            ("GET", "review/subscribers", b""),
            ("GET", "review/lookup", b""),
            ("POST", "review/subscribe", br#"{"doc":true}"#),
            ("POST", "review/confirm", br#"{"code":"123456"}"#),
            ("POST", "review/unsubscribe", br#"{"doc":true}"#),
            ("POST", "review/read", br#"{"ids":["shr-1"]}"#),
        ] {
            assert_eq!(
                call(&f, &held, route, &req(method, "", body, true)).code,
                "404 Not Found",
                "{method} {route}"
            );
            assert_eq!(
                call(&f, &held, route, &req(method, &q, body, true)).code,
                "404 Not Found",
                "{method} {route} for a document"
            );
        }
        assert_eq!(
            call(
                &f,
                &held,
                "annotations/shr-1/hide",
                &req("POST", &q, br#"{"hidden":true}"#, true)
            )
            .code,
            "404 Not Found",
            "nor is hiding a thread"
        );
        // …and nothing the PANE runs carries mdrev's viewer key or `--viewer`, without which
        // mdrev-cli does nothing shared whatever it is asked (#s10 gives them to the detached tab's
        // prefix alone). Its note listing and a note write are the calls that would carry them.
        let _ = call(&f, &held, "annotations", &req("GET", &q, b"", true));
        let _ = call(
            &f,
            &held,
            "annotations",
            &req("POST", &q, br#"{"body":"x"}"#, true),
        );
        let log = calls(&f);
        assert!(log.contains("notes list"), "{log}");
        assert!(
            !log.contains("--viewer") && !log.contains("key=set"),
            "the pane passes no viewer key: {log}"
        );
        // …and a note asking to open a thread is refused there, whatever the request says.
        let shared = br#"{"body":"x","shared":true}"#;
        assert_eq!(
            call(&f, &held, "annotations", &req("POST", &q, shared, true)).code,
            "403 Forbidden"
        );
    }

    /// #s10, the owner: shared review "maybe not in the main interface, but in the full detached
    /// view". The detached tab's prefix carries mdrev's viewer key: its review routes answer, from
    /// `mdrev-cli review …` for the document's checkout, and every note listing and write it makes
    /// passes `--viewer` with the key in the CLI's environment — while the same request to the pane's
    /// prefix is the 404 it always was.
    /// #s231 (mdrev 1.1.61, Hong's choice on mdviewer #s235): the PANE carries mdrev's notes key, so
    /// on a machine joined to a team's mdrev service its reader still files, edits and deletes their
    /// own notes (a keyless pane was refused every new note there as an agent's, #s230). Every pane
    /// call passes the notes key and `--viewer`, the listing included, and never the viewer key; and
    /// the pane still turns away everything shared itself: the review routes, hide, Share, a thread
    /// (`shr-`) and a note filed `shared: true`.
    #[test]
    fn the_pane_writes_the_persons_own_notes_with_the_notes_key_and_nothing_shared() {
        let f = fx("notes-key");
        let held = Mutex::new(Held::default());
        let notes = Viewer {
            state_dir: f.kit.join("state"),
            key: "n0tes".into(),
            kind: KeyKind::Notes,
        };
        let q = doc_query(&f, "docs/doc.md");
        let pane = |method: &str, route: &str, body: &[u8]| {
            contract(
                Some(&f.rel),
                Some(&f.live),
                &req(method, &q, body, true),
                route,
                &held,
                Some(&notes),
            )
        };

        assert_eq!(pane("GET", "annotations", b"").code, "200 OK");
        assert_eq!(
            pane("POST", "annotations", br#"{"body":"mine"}"#).code,
            "201 Created"
        );
        assert_eq!(
            pane("PATCH", "annotations/ann-1", br#"{"body":"better"}"#).code,
            "200 OK",
            "the reader edits their own note"
        );
        assert_eq!(
            pane("PATCH", "annotations/ann-1", br#"{"status":"resolved"}"#).code,
            "200 OK"
        );
        assert_eq!(
            pane("DELETE", "annotations/ann-1", b"").code,
            "204 No Content"
        );
        let log = calls(&f);
        for want in [
            "notes list --path docs/doc.md --all --records --viewer --root",
            "notes add --path docs/doc.md --viewer --root",
            "notes edit ann-1 --body better --viewer --root",
            "notes resolve ann-1 --force --viewer --root",
            "notes delete ann-1 --viewer --root",
        ] {
            assert!(log.contains(want), "{want}\n{log}");
        }
        assert!(
            log.lines().all(|l| l.ends_with("notes=set key=")),
            "every pane call carries the notes key and never the viewer key:\n{log}"
        );

        let before = calls(&f);
        for (method, route, body) in [
            ("GET", "review", &b""[..]),
            ("POST", "review/push", br#"{"ids":["shr-1"]}"#),
            ("POST", "annotations/ann-1/share", br#"{"edits":{}}"#),
            ("POST", "annotations/shr-1/hide", br#"{"hidden":true}"#),
            ("PATCH", "annotations/shr-1", br#"{"body":"x"}"#),
            ("DELETE", "annotations/shr-1", b""),
            ("POST", "annotations/shr-1/replies", br#"{"body":"x"}"#),
        ] {
            assert_eq!(
                pane(method, route, body).code,
                "404 Not Found",
                "{method} {route}"
            );
        }
        assert_eq!(
            pane("POST", "annotations", br#"{"body":"x","shared":true}"#).code,
            "403 Forbidden",
            "a note filed shared is a thread"
        );
        assert_eq!(calls(&f), before, "nothing shared reached mdrev-cli");
    }

    /// #s1460: mdrev's auto-push on the detached tab's prefix. The reader's switch and what an open
    /// push list took out of it go to mdrev-cli with the viewer key; a push that says it goes by
    /// itself is sent only while the switch is on, naming its records and never the code; and none
    /// of it is the pane's, an unpaired page's or another site's.
    #[test]
    fn the_detached_tab_keeps_the_reader_s_auto_push_switch() {
        let f = fx("auto-push");
        let held = Mutex::new(Held::default());
        let key = Viewer {
            state_dir: f.kit.join("state"),
            key: "k3y".into(),
            kind: KeyKind::Viewer,
        };
        let q = doc_query(&f, "docs/doc.md");
        let ask = |request: Request, route: &str| {
            contract(
                Some(&f.rel),
                Some(&f.live),
                &request,
                route,
                &held,
                Some(&key),
            )
        };
        let tab = |route: &str, body: &Value| {
            let body = body.to_string().into_bytes();
            let r = ask(req("POST", &q, &body, true), route);
            (r.code, String::from_utf8_lossy(&r.body).into_owned())
        };
        let log = || calls(&f);
        // What the call after `before` ran, one line each, without the checkout and the keys.
        let ran = |before: &str| -> Vec<String> {
            log()[before.len()..]
                .lines()
                .map(|l| l.split(" --root ").next().unwrap().to_string())
                .collect()
        };
        let push = |auto: Value| json!({ "ids": ["shr-1", "shr-2"], "auto": auto });

        // Unpaired there is nobody to keep the switch for: 400 with mdrev-cli's words.
        let (code, said) = tab("review/auto-push", &json!({ "on": true }));
        assert_eq!(code, "400 Bad Request");
        assert!(said.contains("not paired"), "{said}");
        // And a push that says it goes by itself has no standing instruction behind it.
        let before = log();
        let (code, said) = tab("review/push", &push(json!(true)));
        assert_eq!(code, "409 Conflict");
        assert!(said.contains("auto-push is off"), "{said}");
        assert_eq!(ran(&before), ["review status"], "asked, and nothing sent");

        // Paired, and never turned on: the same.
        std::fs::write(f.kit.join("auto"), "false").unwrap();
        let before = log();
        assert_eq!(tab("review/push", &push(json!(true))).0, "409 Conflict");
        assert_eq!(ran(&before), ["review status"], "asked, and nothing sent");

        // The switch, and the state after it as the answer.
        let before = log();
        let (code, said) = tab("review/auto-push", &json!({ "on": true }));
        assert_eq!(code, "200 OK", "{said}");
        let state: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(state["autoPush"]["on"], true, "{said}");
        assert_eq!(
            ran(&before),
            ["review auto-push --on --viewer", "review status"]
        );
        // On, a push goes by itself with its mark, for mdrev-cli to split off what still waits.
        let before = log();
        assert_eq!(tab("review/push", &push(json!(true))).0, "200 OK");
        assert_eq!(
            ran(&before),
            [
                "review status",
                "review push --ids shr-1,shr-2 --auto --viewer"
            ]
        );
        // A press stays a press: it asks nothing of the switch and carries no mark.
        for press in [
            json!({ "ids": ["shr-1"] }),
            json!({ "ids": ["shr-1"], "auto": false }),
        ] {
            let before = log();
            assert_eq!(tab("review/push", &press).0, "200 OK");
            assert_eq!(ran(&before), ["review push --ids shr-1 --viewer"]);
        }

        // What an open list took out: its whole set under its page's name, and the empty set, which
        // lets go. A name that is not one is left out (the contract), never a reason to drop the hold.
        for (body, want) in [
            (
                json!({ "unticked": ["shr-1", "shr-2"], "page": "tab-7_a" }),
                "review auto-push --unticked shr-1,shr-2 --page tab-7_a --viewer",
            ),
            (
                json!({ "unticked": [], "page": "tab-7_a" }),
                "review auto-push --unticked  --page tab-7_a --viewer",
            ),
            (
                json!({ "unticked": ["shr-1"] }),
                "review auto-push --unticked shr-1 --viewer",
            ),
            (
                json!({ "unticked": ["shr-1"], "page": "--on" }),
                "review auto-push --unticked shr-1 --viewer",
            ),
            (
                json!({ "unticked": ["shr-1"], "page": "a".repeat(65) }),
                "review auto-push --unticked shr-1 --viewer",
            ),
            (
                json!({ "unticked": ["shr-1"], "page": 7 }),
                "review auto-push --unticked shr-1 --viewer",
            ),
            (
                json!({ "on": false, "unticked": ["shr-1"], "page": "p" }),
                "review auto-push --off --unticked shr-1 --page p --viewer",
            ),
        ] {
            let before = log();
            let (code, said) = tab("review/auto-push", &body);
            assert_eq!(code, "200 OK", "{body}: {said}");
            assert_eq!(ran(&before), [want, "review status"], "{body}");
        }
        // The last of them turned it off, and nothing goes by itself from then on.
        let before = log();
        assert_eq!(tab("review/push", &push(json!(true))).0, "409 Conflict");
        assert_eq!(ran(&before), ["review status"]);

        // What this side can't read is 400 and runs nothing: never a set with a record missing from
        // it, a mark dropped from a push, or a push of everything, or of the code, by itself.
        std::fs::write(f.kit.join("auto"), "true").unwrap();
        let before = log();
        for body in [
            json!({}),
            json!({ "page": "p" }),
            json!({ "on": "true" }),
            json!({ "on": 1 }),
            json!({ "on": null }),
            json!({ "on": true, "unticked": "shr-1" }),
            json!({ "on": true, "unticked": null }),
            json!({ "unticked": ["shr-1", "--on"] }),
            json!({ "unticked": ["shr-1,shr-2"] }),
            json!({ "unticked": ["shr-1", 7] }),
            json!({ "unticked": [""] }),
        ] {
            let (code, _) = tab("review/auto-push", &body);
            assert_eq!(code, "400 Bad Request", "{body}");
        }
        for body in [
            push(json!("true")),
            push(json!(1)),
            push(Value::Null),
            json!({ "auto": true }),
            json!({ "ids": [], "auto": true }),
            json!({ "ids": ["shr-1"], "auto": true, "withCode": true }),
        ] {
            let (code, _) = tab("review/push", &body);
            assert_eq!(code, "400 Bad Request", "{body}");
        }
        // Nor does any of it from a page that may not write, another site, the pane, or for a
        // document whose stamp it doesn't hold.
        let unstamped = q.replace("cap=", "cap=0");
        for (route, body) in [
            ("review/auto-push", json!({ "on": true })),
            (
                "review/auto-push",
                json!({ "unticked": ["shr-1"], "page": "p" }),
            ),
            ("review/push", push(json!(true))),
        ] {
            let body = body.to_string().into_bytes();
            let elsewhere = Request {
                origin_ok: false,
                ..req("POST", &q, &body, true)
            };
            for (who, code, want) in [
                (
                    "unpaired",
                    ask(req("POST", &q, &body, false), route).code,
                    "401 Unauthorized",
                ),
                ("another site", ask(elsewhere, route).code, "403 Forbidden"),
                (
                    "another stamp",
                    ask(req("POST", &unstamped, &body, true), route).code,
                    "403 Forbidden",
                ),
                (
                    "the pane",
                    call(&f, &held, route, &req("POST", &q, &body, true)).code,
                    "404 Not Found",
                ),
                (
                    "a read",
                    ask(req("GET", &q, &body, true), route).code,
                    "404 Not Found",
                ),
            ] {
                assert_eq!(code, want, "{who}, {route}");
            }
        }
        assert_eq!(log(), before, "nothing ran");
    }

    #[test]
    fn the_detached_tab_offers_shared_review_and_the_pane_does_not() {
        let f = fx("review");
        let held = Mutex::new(Held::default());
        let key = Viewer {
            state_dir: f.kit.join("state"),
            key: "k3y".into(),
            kind: KeyKind::Viewer,
        };
        let q = doc_query(&f, "docs/doc.md");
        let tab = |method: &str, route: &str, body: &[u8], paired: bool| {
            contract(
                Some(&f.rel),
                Some(&f.live),
                &req(method, &q, body, paired),
                route,
                &held,
                Some(&key),
            )
        };
        let pane = |method: &str, route: &str, body: &[u8]| {
            call(&f, &held, route, &req(method, &q, body, true)).code
        };

        let status = tab("GET", "review", b"", true);
        assert_eq!(status.code, "200 OK");
        assert!(String::from_utf8_lossy(&status.body).contains("\"configured\":true"));
        assert_eq!(pane("GET", "review", b""), "404 Not Found");

        let pushed = tab("POST", "review/push", br#"{"ids":["shr-1"]}"#, true);
        assert_eq!(pushed.code, "200 OK");
        assert!(calls(&f).contains("review push --ids shr-1 --viewer --root"));
        assert_eq!(
            pane("POST", "review/push", br#"{"ids":["shr-1"]}"#),
            "404 Not Found"
        );
        assert_eq!(
            tab("POST", "review/push", br#"{"ids":["--all"]}"#, true).code,
            "400 Bad Request",
            "an id is never an option"
        );
        assert_eq!(
            tab("POST", "review/push", br#"{"ids":["shr-1"]}"#, false).code,
            "401 Unauthorized",
            "a push is a write: paired clients only"
        );

        assert_eq!(tab("POST", "review/fetch", b"{}", true).code, "200 OK");
        let paired = tab(
            "POST",
            "review/pair",
            br#"{"email":"me@example.com","name":"Me"}"#,
            true,
        );
        assert_eq!(paired.code, "200 OK");
        assert!(
            calls(&f).contains("review pair --confirm --viewer --email me@example.com --name Me")
        );
        let kept = tab(
            "POST",
            "review/pair",
            br#"{"email":"me@example.com","name":"Me","keepName":true}"#,
            true,
        );
        assert_eq!(kept.code, "200 OK");
        assert!(
            calls(&f).contains(
                "review pair --confirm --viewer --email me@example.com --name Me --keep-name"
            ),
            "the reader's keep-the-name tick reaches mdrev-cli"
        );
        let refused = tab(
            "POST",
            "review/pair",
            br#"{"email":"nobody@example.com"}"#,
            true,
        );
        assert_eq!(
            refused.code, "400 Bad Request",
            "the store's words, as a 400"
        );
        assert!(String::from_utf8_lossy(&refused.body).contains("not the account"));
        // mdrev 1.1.32 (#s71) offers a "Set up shared review" form behind two OPTIONAL routes; this
        // host does not offer them, and their 404 is what keeps the viewer on the terminal
        // instructions (since 1.1.34 at once: the notice asks GET review/pair as it opens).
        // Neither reaches mdrev-cli: `review pair --prepare` would read the checkout's git
        // identity, and a request is the person's to make.
        let before = calls(&f);
        for (method, route, body) in [
            ("GET", "review/pair", &b""[..]),
            (
                "POST",
                "review/pair/request",
                br#"{"email":"me@example.com","name":"Me"}"#,
            ),
        ] {
            assert_eq!(
                tab(method, route, body, true).code,
                "404 Not Found",
                "{method} {route}"
            );
            assert_eq!(
                pane(method, route, body),
                "404 Not Found",
                "{method} {route}, pane"
            );
        }
        assert_eq!(calls(&f), before, "no pairing form route ran mdrev-cli");

        assert_eq!(
            tab(
                "POST",
                "annotations/shr-1/hide",
                br#"{"hidden":true}"#,
                true
            )
            .code,
            "200 OK"
        );
        assert!(calls(&f).contains("notes hide shr-1 --viewer --root"));
        assert_eq!(
            pane("POST", "annotations/shr-1/hide", br#"{"hidden":true}"#),
            "404 Not Found"
        );

        // #s232: Share turns an agent's drafts on the reader's note into their shared records, the
        // body read whole from stdin. The pane answers 404, so the viewer offers no Share there.
        let edits = br#"{"edits":{"ann-1/1":"my words"}}"#;
        let shared = tab("POST", "annotations/ann-1/share", edits, true);
        assert_eq!(shared.code, "200 OK");
        assert!(String::from_utf8_lossy(&shared.body).contains("\"sharedAs\":[\"shr-9\"]"));
        assert!(calls(&f).contains("notes share ann-1 --viewer --root"));
        assert_eq!(std::fs::read(f.kit.join("share.json")).unwrap(), edits);
        assert_eq!(
            pane("POST", "annotations/ann-1/share", edits),
            "404 Not Found"
        );
        assert_ne!(
            tab("POST", "annotations/ann-1/share", edits, false).code,
            "200 OK",
            "an unpaired client shares nothing"
        );
        assert_eq!(
            tab("POST", "annotations/--all/share", edits, true).code,
            "400 Bad Request",
            "a note's id is never an option"
        );
        assert_eq!(
            tab(
                "PATCH",
                "annotations/shr-1",
                br#"{"body":"better words"}"#,
                true
            )
            .code,
            "200 OK"
        );
        assert!(calls(&f).contains("notes edit shr-1 --body better words --viewer --root"));

        let _ = tab("GET", "annotations", b"", true);
        let _ = tab(
            "POST",
            "annotations",
            br#"{"body":"x","shared":true}"#,
            true,
        );
        let log = calls(&f);
        assert!(
            log.contains("notes list --path docs/doc.md --all --records --viewer --root"),
            "{log}"
        );
        assert!(
            log.contains("notes add --path docs/doc.md --viewer --root"),
            "{log}"
        );
        assert!(
            log.lines()
                .filter(|l| l.contains("--viewer"))
                .all(|l| l.ends_with("key=set")),
            "every --viewer call carries the key: {log}"
        );
    }

    // --------------------------------------------------------------- local files

    #[test]
    fn open_answers_the_mount_facts_for_a_stamped_markdown_file() {
        let f = fx("open");
        let held = Mutex::new(Held::default());
        let abs = format!("{}/docs/doc.md", f.repo.display());
        let q = format!("path={}&sig={}", enc(&abs), stamp(&abs));
        let r = call(&f, &held, "open", &req("GET", &q, b"", true));
        assert_eq!(r.code, "200 OK", "{}", String::from_utf8_lossy(&r.body));
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(
            v["root"],
            json!(f.repo.display().to_string()),
            "the nearest .git"
        );
        assert_eq!(v["path"], "docs/doc.md");
        assert_eq!(v["isGit"], true);
        assert_eq!(
            (&v["review"], &v["annotate"]),
            (&json!(true), &json!(true)),
            "history and notes are offered: the CLI runs"
        );
        assert_eq!(
            v["cap"],
            json!(stamp(&abs)),
            "mdrev's cap IS the file's own stamp"
        );
        assert_eq!(
            format!(
                "{}/{}",
                v["root"].as_str().unwrap(),
                v["path"].as_str().unwrap()
            ),
            abs,
            "root + path rebuilds the stamped string byte for byte"
        );

        assert_eq!(
            call(&f, &held, "open", &req("GET", &q, b"", false)).code,
            "401 Unauthorized"
        );
        let unstamped = format!("path={}&sig={}", enc(&abs), "0".repeat(64));
        assert_eq!(
            call(&f, &held, "open", &req("GET", &unstamped, b"", true)).code,
            "404 Not Found"
        );
        // A sent file's stamp (#374) and a created one's (#s1138) open it as a file stamp does.
        for cap in [Cap::Handed, Cap::Created] {
            let q = format!("path={}&sig={}", enc(&abs), sig::sign(cap, &abs).unwrap());
            assert_eq!(
                call(&f, &held, "open", &req("GET", &q, b"", true)).code,
                "200 OK"
            );
        }
        // #s13: any text file opens, as mdrev's source code; an image or a binary does not.
        let txt = format!("{}/docs/notes.txt", f.repo.display());
        let q = format!("path={}&sig={}", enc(&txt), stamp(&txt));
        let r = call(&f, &held, "open", &req("GET", &q, b"", true));
        assert_eq!(r.code, "200 OK", "{}", String::from_utf8_lossy(&r.body));
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(
            (&v["path"], &v["name"]),
            (&json!("docs/notes.txt"), &json!("notes.txt"))
        );
        std::fs::write(f.repo.join("docs/blob.bin"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
        for refused in ["docs/img.png", "docs/blob.bin"] {
            let abs = format!("{}/{refused}", f.repo.display());
            let q = format!("path={}&sig={}", enc(&abs), stamp(&abs));
            assert_eq!(
                call(&f, &held, "open", &req("GET", &q, b"", true)).code,
                "415 Unsupported Media Type",
                "{refused}"
            );
        }
    }

    /// No node, no CLI: the host refuses notes — mdrev's own format, written only through its CLI —
    /// and serves history from git instead: the name's revisions, each read under that name.
    #[test]
    fn without_node_a_local_file_keeps_its_history_from_git_and_takes_no_notes() {
        let f = fx("nonode");
        let held = Mutex::new(Held::default());
        let bare = Release::fixed(None);
        let ask = |route: &str, q: &str| {
            contract(
                Some(&bare),
                Some(&f.live),
                &req("GET", q, b"", true),
                route,
                &held,
                None,
            )
        };
        let abs = format!("{}/docs/doc.md", f.repo.display());
        let open = ask("open", &format!("path={}&sig={}", enc(&abs), stamp(&abs)));
        let v: Value = serde_json::from_slice(&open.body).unwrap();
        assert_eq!(
            (&v["review"], &v["annotate"]),
            (&json!(true), &json!(false)),
            "history offered, notes refused — a refusal the viewer honours by never asking"
        );

        let q = doc_query(&f, "docs/doc.md");
        let revs = ask("revisions", &q);
        assert_eq!(
            revs.code,
            "200 OK",
            "{}",
            String::from_utf8_lossy(&revs.body)
        );
        let list: Vec<Value> = serde_json::from_slice(&revs.body).unwrap();
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!(list[1]["rev"], json!(f.first), "newest first");
        assert_eq!(list[1]["subject"], "one");
        assert!(
            list.iter().all(|r| r.get("path").is_none()),
            "the NAME's history: no `path`, as the contract has such a host answer"
        );
        assert_eq!(
            ask("text", &format!("{q}&rev={}", f.first)).body,
            b"# One\n",
            "a listed revision reads under the document's own name"
        );

        let notes = ask("annotations", &q);
        assert_eq!(notes.code, "502 Bad Gateway");
        assert!(
            String::from_utf8_lossy(&notes.body).contains("needs node"),
            "a route the viewer no longer asks for says why: {}",
            String::from_utf8_lossy(&notes.body)
        );
    }

    #[test]
    fn a_local_document_is_read_now_and_at_a_revision_behind_the_file_guards() {
        let f = fx("text");
        let held = Mutex::new(Held::default());
        let q = doc_query(&f, "docs/doc.md");
        let now = call(&f, &held, "text", &req("GET", &q, b"", true));
        assert_eq!(
            (now.code, now.body.as_slice()),
            ("200 OK", b"# Two\n".as_slice())
        );
        // A sent file's stamp (#374) and a created one's (#s1138) read it as a file stamp does.
        let root = f.repo.display().to_string();
        let abs = format!("{root}/docs/doc.md");
        for (cap, given) in [(Cap::Handed, "sent"), (Cap::Created, "created")] {
            let s = sig::sign(cap, &abs).unwrap();
            let q = format!("root={}&path={}&cap={s}", enc(&root), enc("docs/doc.md"));
            assert_eq!(
                call(&f, &held, "text", &req("GET", &q, b"", true)).code,
                "200 OK",
                "a {given} file's stamp"
            );
        }
        let then = format!("{q}&rev={}", f.first);
        let old = call(&f, &held, "text", &req("GET", &then, b"", true));
        assert_eq!(
            (old.code, old.body.as_slice()),
            ("200 OK", b"# One\n".as_slice()),
            "git show at the listed revision"
        );
        // #s832: the viewer polls `rev=current` with `If-None-Match`, and the listener answers a
        // poll that names the tag 304: each text carries the tag of its own bytes.
        let tag = |r: &HttpResponse| {
            r.headers
                .iter()
                .filter_map(|h| h.strip_prefix("ETag: "))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(tag(&now).len(), 1, "{:?}", now.headers);
        assert_eq!(tag(&old).len(), 1, "{:?}", old.headers);
        assert_ne!(tag(&now), tag(&old), "two texts, two tags");
        let again = call(&f, &held, "text", &req("GET", &q, b"", true));
        assert_eq!(tag(&again), tag(&now), "the same text, the same tag");

        let revs = call(&f, &held, "revisions", &req("GET", &q, b"", true));
        let list: Vec<Value> = serde_json::from_slice(&revs.body).unwrap();
        assert_eq!(list.len(), 2, "{}", String::from_utf8_lossy(&revs.body));
        assert_eq!(list[1]["rev"], json!(f.first), "newest first");
        let asked = calls(&f).matches("revisions --path docs/doc.md").count();
        call(&f, &held, "revisions", &req("GET", &q, b"", true));
        assert_eq!(
            calls(&f).matches("revisions --path docs/doc.md").count(),
            asked,
            "cached per HEAD — the text read above already asked once"
        );
        assert!(
            calls(&f).contains(&format!("--root {}", f.repo.display())),
            "every call names the collection, as mdrev-v2 does"
        );

        // #s1251: the time, under both of its names, behind the same guards.
        let badly_stamped = format!("{}&cap={}", &q[..q.find("&cap=").unwrap()], "0".repeat(64));
        for route in ["stat", "edit-offer"] {
            let r = call(&f, &held, route, &req("GET", &q, b"", true));
            let v: Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(r.code, "200 OK", "{route}");
            assert!(v["mtimeMs"].is_u64(), "{route}: {v}");
            assert_eq!(v.as_object().unwrap().len(), 1, "{route} offers no editing");
            let codes = [
                call(&f, &held, route, &req("GET", &q, b"", false)).code,
                call(&f, &held, route, &req("GET", &badly_stamped, b"", true)).code,
                call(&f, &held, route, &req("POST", &q, b"{}", true)).code,
            ];
            assert_eq!(
                codes,
                ["401 Unauthorized", "403 Forbidden", "404 Not Found"],
                "{route}"
            );
        }

        // The guards, each on its own.
        assert_eq!(
            call(&f, &held, "text", &req("GET", &q, b"", false)).code,
            "401 Unauthorized"
        );
        let other = doc_query(&f, "docs/other.md");
        let swapped = format!(
            "{}&cap={}",
            &q[..q.find("&cap=").unwrap()],
            &other[other.find("&cap=").unwrap() + 5..]
        );
        assert_eq!(
            call(&f, &held, "text", &req("GET", &swapped, b"", true)).code,
            "403 Forbidden",
            "a stamp names one path"
        );
        let root = f.repo.display().to_string();
        let up = format!(
            "root={}&path=..%2Fstore%2Fs.jsonl&cap={}",
            enc(&root),
            stamp(&format!("{root}/../store/s.jsonl"))
        );
        assert_eq!(
            call(&f, &held, "text", &req("GET", &up, b"", true)).code,
            "403 Forbidden",
            "no `..`"
        );
        for bad in ["--output=/tmp/x", "HEAD", "abc"] {
            let r = call(
                &f,
                &held,
                "text",
                &req("GET", &format!("{q}&rev={}", enc(bad)), b"", true),
            );
            assert_eq!(r.code, "400 Bad Request", "rev {bad:?} never reaches git");
        }
    }

    /// #s558: `snapshot` reads a blob only when a note on the asked document names it, compared
    /// whole and read as a blob (mdrev's contract since 1.1.84). It used to `cat-file -p` any id of
    /// four or more hex digits in the checkout, so one document's stamp read the whole repository.
    /// The viewer lists the notes before it asks for their snapshots, and that listing answers them;
    /// a blob it did not carry is listed for once more, which is how a note filed since is found.
    #[test]
    fn snapshot_reads_only_a_blob_a_note_on_the_document_names() {
        let f = fx("snapshot");
        let held = Mutex::new(Held::default());
        let q = doc_query(&f, "docs/doc.md");
        let rev_parse = |what: &str| -> String {
            let out = Command::new("git")
                .arg("-C")
                .arg(&f.repo)
                .args(["rev-parse", what])
                .output()
                .unwrap();
            assert!(out.status.success(), "git rev-parse {what}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        // A note was taken on the first revision ("# One"); a file committed beside the document is
        // in the same object store, and no note names it.
        let noted = rev_parse(&format!("{}:docs/doc.md", f.first));
        std::fs::write(f.repo.join("docs/secret.txt"), "not offered\n").unwrap();
        git_in(&f.repo, &["add", "docs/secret.txt"]);
        git_in(&f.repo, &["commit", "-qm", "beside"]);
        let unnamed = rev_parse("HEAD:docs/secret.txt");
        let later = rev_parse("HEAD:docs/doc.md");
        std::fs::write(f.kit.join("blob"), &noted).unwrap();
        let snap = |blob: &str| {
            call(
                &f,
                &held,
                "snapshot",
                &req("GET", &format!("{q}&blob={blob}"), b"", true),
            )
        };
        let listings = || calls(&f).matches("notes list").count();

        let listed = call(&f, &held, "annotations", &req("GET", &q, b"", true));
        assert_eq!(listed.code, "200 OK");
        assert_eq!(
            String::from_utf8_lossy(&listed.body),
            format!("[{{\"id\":\"ann-1\",\"body\":\"hi\",\"blob\":\"{noted}\"}}]\n"),
            "the listing is the CLI's own bytes"
        );
        let after_list = listings();
        let named = snap(&noted);
        assert_eq!(
            (named.code, named.body.as_slice()),
            ("200 OK", b"# One\n".as_slice()),
            "the blob a note on the document names"
        );
        assert_eq!(
            listings(),
            after_list,
            "answered from the listing the viewer made, with no mdrev-cli run"
        );

        for (what, id) in [
            ("another file's blob", unnamed.clone()),
            ("a commit", rev_parse("HEAD")),
            ("a tree", rev_parse("HEAD^{tree}")),
            ("a prefix of the named blob", noted[..8].to_string()),
            ("the document's text no note names", later.clone()),
        ] {
            let r = snap(&id);
            assert_eq!(
                r.code,
                "404 Not Found",
                "{what} is not offered: {}",
                String::from_utf8_lossy(&r.body)
            );
        }
        assert!(
            listings() > after_list,
            "a blob the last listing did not carry is listed for again"
        );

        // A note filed since the listing names a blob the route finds by listing again.
        std::fs::write(f.kit.join("blob"), &later).unwrap();
        let found = snap(&later);
        assert_eq!(
            (found.code, found.body.as_slice()),
            ("200 OK", b"# Two\n".as_slice()),
            "a note filed after the listing"
        );
        assert_eq!(
            snap(&noted).code,
            "404 Not Found",
            "the listing now names only the later blob"
        );
        assert_eq!(
            snap("not-hex").code,
            "400 Bad Request",
            "an id that is not hex never reaches git"
        );

        // A note can only name a blob: a listing naming a tree still reads nothing.
        let tree = rev_parse("HEAD^{tree}");
        std::fs::write(f.kit.join("blob"), &tree).unwrap();
        assert_eq!(
            snap(&tree).code,
            "404 Not Found",
            "read as a blob, a tree is no blob"
        );

        // A `blob` a request sends with a note never reaches mdrev-cli: snapshot reads the blob a
        // note names, which is the document's own text only when mdrev-cli made it.
        let planted =
            format!("{{\"body\":\"x\",\"anchor\":{{\"exact\":\"One\"}},\"blob\":\"{unnamed}\"}}");
        let added = call(
            &f,
            &held,
            "annotations",
            &req("POST", &q, planted.as_bytes(), true),
        );
        assert_eq!(added.code, "201 Created");
        let sent: Value =
            serde_json::from_slice(&std::fs::read(f.kit.join("stdin.json")).unwrap()).unwrap();
        assert_eq!(
            sent,
            json!({"body":"x","anchor":{"exact":"One"}}),
            "the record on stdin, without the blob"
        );
        // A body this side cannot read whole is refused, never passed on with what it holds: a
        // number out of range, a byte that is not UTF-8, a list, no JSON at all.
        let out_of_range =
            format!("{{\"body\":\"x\",\"anchor\":{{\"exact\":\"One\"}},\"blob\":\"{unnamed}\",\"n\":1e400}}");
        let mut not_utf8 = format!("{{\"body\":\"x\",\"blob\":\"{unnamed}\"}}").into_bytes();
        not_utf8[9] = 0xff; // the `x` of the body
        for (what, bad) in [
            ("a number out of range", out_of_range.into_bytes()),
            ("a byte that is not UTF-8", not_utf8),
            ("a list", br#"[{"body":"x"}]"#.to_vec()),
            ("no JSON", b"body=x".to_vec()),
        ] {
            let r = call(&f, &held, "annotations", &req("POST", &q, &bad, true));
            assert_eq!(r.code, "400 Bad Request", "{what}");
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(f.kit.join("stdin.json")).unwrap())
                .unwrap(),
            sent,
            "none of them reached mdrev-cli"
        );
    }

    /// #s558: the blobs the detached tab's listing names (its shared threads among them) never
    /// answer the pane's snapshot, whose listing carries no shared thread: the two keep apart, and
    /// the pane's notes key reads as no key at all.
    #[test]
    fn the_pane_and_the_detached_tab_keep_their_note_blobs_apart() {
        let d = Doc {
            root: "/repo".to_string(),
            rel: "docs/doc.md".to_string(),
            real: PathBuf::from("/repo/docs/doc.md"),
        };
        let key = |kind| Viewer {
            state_dir: PathBuf::new(),
            key: "k".to_string(),
            kind,
        };
        let (notes, viewer) = (key(KeyKind::Notes), key(KeyKind::Viewer));
        assert_ne!(blob_key(&d, Some(&notes)), blob_key(&d, Some(&viewer)));
        assert_eq!(blob_key(&d, Some(&notes)), blob_key(&d, None));
    }

    #[test]
    fn resolve_stamps_only_what_the_collection_explains_and_assets_are_images() {
        let f = fx("resolve");
        let held = Mutex::new(Held::default());
        let root = f.repo.display().to_string();
        let from = format!("{root}/docs/doc.md");
        let body = format!(
            r#"{{"from":{{"path":"docs/doc.md","cap":"{}"}},"targets":["docs/img.png","docs/missing.png","../store/s.jsonl","docs/other.md"]}}"#,
            stamp(&from)
        );
        let q = format!("root={}", enc(&root));
        let r = call(
            &f,
            &held,
            "resolve",
            &req("POST", &q, body.as_bytes(), true),
        );
        let caps = serde_json::from_slice::<Value>(&r.body).unwrap()["caps"].clone();
        assert_eq!(caps[0], json!(stamp(&format!("{root}/docs/img.png"))));
        assert_eq!(caps[1], Value::Null, "nothing there");
        assert_eq!(caps[2], Value::Null, "not inside the collection");
        assert_eq!(
            caps[3],
            json!(stamp(&format!("{root}/docs/other.md"))),
            "a link to follow"
        );
        let forged = body.replace(&stamp(&from), &"0".repeat(64));
        assert_eq!(
            call(
                &f,
                &held,
                "resolve",
                &req("POST", &q, forged.as_bytes(), true)
            )
            .code,
            "403 Forbidden",
            "the referrer is checked first"
        );

        let img = call(
            &f,
            &held,
            "asset",
            &req("GET", &doc_query(&f, "docs/img.png"), b"", true),
        );
        assert_eq!((img.code, img.content_type), ("200 OK", "image/png"));
        assert!(img
            .headers
            .iter()
            .any(|h| h == "X-Content-Type-Options: nosniff"));
        // Everything else exactly as `/file` serves it: text is READ as text/plain, never run.
        let txt = call(
            &f,
            &held,
            "asset",
            &req("GET", &doc_query(&f, "docs/notes.txt"), b"", true),
        );
        assert_eq!(
            (txt.code, txt.content_type),
            ("200 OK", "text/plain; charset=utf-8")
        );
        let md = call(
            &f,
            &held,
            "asset",
            &req("GET", &doc_query(&f, "docs/doc.md"), b"", true),
        );
        assert_eq!(
            md.code, "200 OK",
            "conform asks /asset for the document itself"
        );
        assert!(md
            .headers
            .iter()
            .any(|h| h == "Content-Security-Policy: sandbox"));
    }

    /// #s611 (mdrev 1.1.85's contract, its #s1502): a new note reaches mdrev-cli with the fields the
    /// viewer builds and nothing else, since the CLI spreads what it is given over the author and
    /// status it writes. A record of the viewer's own fields alone goes on as it came.
    #[test]
    fn a_new_note_reaches_mdrev_cli_with_the_viewers_fields_alone() {
        let f = fx("note-fields");
        let held = Mutex::new(Held::default());
        let q = doc_query(&f, "docs/doc.md");
        let forged = br#"{"body":"x","type":"comment","anchor":{"exact":"One"},"rev":"r1","fromRev":"r0","saveId":"sv-1","target":"t","about":"a","whole":true,"session":"c-1","author":"someone@else","status":"resolved","resolvedBy":{"note":"done"},"id":"ann-9","replies":[{"body":"y"}],"createdAt":"2020-01-01"}"#;
        let added = call(&f, &held, "annotations", &req("POST", &q, forged, true));
        assert_eq!(added.code, "201 Created");
        let sent: Value =
            serde_json::from_slice(&std::fs::read(f.kit.join("stdin.json")).unwrap()).unwrap();
        assert_eq!(
            sent,
            json!({"body":"x","type":"comment","anchor":{"exact":"One"},"rev":"r1","fromRev":"r0","saveId":"sv-1","target":"t","about":"a","whole":true,"session":"c-1"}),
            "the author, the status, the id and the replies a request sends never reach mdrev-cli; a whole-document note's `whole` and `session` do (mdrev 1.1.90)"
        );
        let own = br#"{"body":"tighten","anchor":{"exact":"Two"},"saveId":"sv-2"}"#;
        assert_eq!(
            call(&f, &held, "annotations", &req("POST", &q, own, true)).code,
            "201 Created"
        );
        assert_eq!(
            std::fs::read(f.kit.join("stdin.json")).unwrap(),
            own.to_vec(),
            "the viewer's own record goes on byte for byte"
        );
    }

    #[test]
    fn notes_go_through_mdrev_cli_and_writes_clear_the_write_bar() {
        let f = fx("notes");
        let held = Mutex::new(Held::default());
        let q = doc_query(&f, "docs/doc.md");
        let list = call(&f, &held, "annotations", &req("GET", &q, b"", true));
        assert_eq!(
            serde_json::from_slice::<Value>(&list.body).unwrap(),
            json!([{"id":"ann-1","body":"hi"}]),
            "the records, asked for as records (the CLI's judged wrapper is what a host that \
             forgot `--records` gets back, slowly)"
        );

        let note = br#"{"body":"tighten","anchor":{"exact":"Two"}}"#;
        assert_eq!(
            call(&f, &held, "annotations", &req("POST", &q, note, false)).code,
            "401 Unauthorized",
            "unpaired, the local collection is absent altogether"
        );
        let added = call(&f, &held, "annotations", &req("POST", &q, note, true));
        assert_eq!(added.code, "201 Created");
        assert_eq!(
            std::fs::read(f.kit.join("stdin.json")).unwrap(),
            note.to_vec(),
            "the record on stdin"
        );

        let patch = br#"{"status":"resolved","resolvedBy":{"note":"done"}}"#;
        let r = call(
            &f,
            &held,
            "annotations/ann-1",
            &req("PATCH", &q, patch, true),
        );
        assert_eq!(r.code, "200 OK", "{}", String::from_utf8_lossy(&r.body));
        // #s185 (mdrev 1.1.57): the reader's close passes --force, since mdrev-cli with no
        // terminal is taken for an agent, whose close of a note with a newer reply is refused.
        assert!(
            calls(&f).contains("notes resolve ann-1 --force --note done --root"),
            "{}",
            calls(&f)
        );
        let wontfix = call(
            &f,
            &held,
            "annotations/ann-1",
            &req("PATCH", &q, br#"{"status":"wontfix"}"#, true),
        );
        assert_eq!(wontfix.code, "200 OK");
        assert!(
            calls(&f).contains("notes wontfix ann-1 --force --root"),
            "{}",
            calls(&f)
        );
        let reopen = call(
            &f,
            &held,
            "annotations/ann-1",
            &req("PATCH", &q, br#"{"status":"open"}"#, true),
        );
        assert_eq!(reopen.code, "200 OK");
        assert!(
            calls(&f).contains("notes reopen ann-1 --root"),
            "a reopen closes nothing and passes no --force: {}",
            calls(&f)
        );
        let reply = call(
            &f,
            &held,
            "annotations/ann-1/replies",
            &req("POST", &q, br#"{"body":"ok"}"#, true),
        );
        assert_eq!(reply.code, "200 OK");
        assert!(calls(&f).contains("notes reply ann-1 --body ok --root"));
        // mdrev 1.1.60 (#s211): a Send's name reaches the CLI as --save-id; a new note's rides in
        // the body, passed through whole.
        let named = call(
            &f,
            &held,
            "annotations/ann-1/replies",
            &req("POST", &q, br#"{"body":"again","saveId":"send-k1"}"#, true),
        );
        assert_eq!(named.code, "200 OK");
        assert!(
            calls(&f).contains("notes reply ann-1 --body again --save-id send-k1 --root"),
            "{}",
            calls(&f)
        );
        let gone = call(
            &f,
            &held,
            "annotations/ann-1",
            &req("DELETE", &q, b"", true),
        );
        assert_eq!(gone.code, "204 No Content");
        let at = call(
            &f,
            &held,
            "annotations/ann-1/replies/2026-09-24T10%3A00%3A00Z",
            &req("DELETE", &q, b"", true),
        );
        assert_eq!(at.code, "200 OK");
        assert!(calls(&f).contains("notes delete-reply ann-1 --at 2026-09-24T10:00:00Z"));

        let missing = call(
            &f,
            &held,
            "annotations/ann-missing",
            &req("DELETE", &q, b"", true),
        );
        assert_eq!(missing.code, "404 Not Found", "exit 2 is no such note");
        assert!(String::from_utf8_lossy(&missing.body).contains("no such note"));
        assert_eq!(
            call(
                &f,
                &held,
                "annotations/ann-1",
                &req("PATCH", &q, br#"{"status":"gone"}"#, true)
            )
            .code,
            "400 Bad Request"
        );
        assert_eq!(
            call(
                &f,
                &held,
                "annotations/..%2Fx",
                &req("DELETE", &q, b"", true)
            )
            .code,
            "400 Bad Request",
            "an id is a plain token"
        );
        assert_eq!(
            call(&f, &held, "annotations/ann-1", &req("GET", &q, b"", true)).code,
            "405 Method Not Allowed"
        );
    }
}
