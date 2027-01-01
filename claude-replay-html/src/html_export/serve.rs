//! The `--html` live server: a loopback HTTP server + the per-agent live tailer.
//! Renders via `super`'s block/stream helpers; the session domain (the id→source registry, the
//! resident incremental followers, and the materialized `Session`s) is owned by core's
//! [`SessionCache`] — the server keeps only *presentation* state (the
//! rendered-line diff baseline + titles). Split out so the HTTP/tailer machinery doesn't share
//! a namespace with the markdown/JSON renderer.

use super::record_store::{HtmlNote, RecordStore};
use super::{assemble_meta, build_shell, display_title, render_blocks_from, session_id, AgentInfo};
use crate::cache::{self, PerSession, Presentation};
use crate::cache::{lock, pull_indices, Admission, Cursor, Denial, SharedSession, Unavailable};
use crate::engine::meta_stream::Versions;
use crate::fold::FoldPolicy;
use crate::{discover, Agent, Args, SessionCache, Transcript};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How long an agent keeps being tailed after its last request before it goes idle and is
/// dropped (its stream file stays on disk; a later request revives it).
const TAIL_TTL_MS: u128 = 30_000;

/// The live server's shared state. Only *requested* agents become resident and get folded
/// each cycle — the rest cost nothing (tier (c) in the cache), which is the CPU fix vs
/// re-parsing the whole tree. The session domain (the id→source registry + the resident
/// incremental followers + the materialized `Session`s + idle reaping) is owned by
/// [`SessionCache`]; `Live` keeps only the *presentation* state — the
/// per-agent titles, parent pointers, and cached open-turn renders — layered over it.
pub struct SessionService {
    fold: FoldPolicy,
    /// Every ROOT this server hosts. Usually one (`--html <session>`); the `-f --html`
    /// picker registers every discovered session so they are all live at once, each
    /// reachable at `?session=<id>` on this one server. Roots may span agents AND
    /// working directories, so agent/cwd are per-session, never server-wide.
    roots: std::sync::Mutex<Vec<Root>>,
    /// The session domain: id→source registry + resident followers + TTL reaping.
    cache: SessionCache<RecordStore, ServeAux, HtmlEntries>,
    /// This server's port, set once the listener binds.
    ///
    /// It exists so the lock's note can name where we serve. The note cannot be written at
    /// startup: sessions are admitted lazily, on their first `/pull`, so at bind time this
    /// process owns nothing and a publish would silently do nothing — which is exactly what
    /// used to happen, leaving every lock's note `null` and a peer with nowhere to redirect.
    port: std::sync::Arc<std::sync::OnceLock<u16>>,
}

/// Where an ALREADY-RUNNING server serves `sid`, if one does (#96's rendezvous).
///
/// The lock is a rendezvous record, not just a mutex: its holder writes the port it serves on,
/// so a second invocation can send the user to the existing server instead of standing up a
/// duplicate. Read-only — this never takes the lock.
///
/// Both checks matter. A pid alone is not enough, because pids are recycled; a port alone is
/// not enough, because some *other* program may now hold that port. A holder that has not
/// published a note yet has bound nothing to redirect to, so it does not count.
pub fn existing_server(root: Option<&std::path::Path>, sid: &str) -> Option<u16> {
    let dir = cache::admit::entry_dir(root?, Presentation::Html, sid);
    let h = lock::read::<HtmlNote>(&dir)?;
    if h.pid == std::process::id() {
        return None; // our own lock from earlier in this process
    }
    let port = h.note?.port;
    (lock::pid_alive(h.pid) && port_open(Some(port))).then_some(port)
}

/// The browser URL a hand-off points at.
pub fn handoff_url(port: u16, sid: &str) -> String {
    format!("http://127.0.0.1:{port}/index.html?session={sid}")
}

/// Why this server is not serving a session, when it is not (#163). One entry has one writer, so
/// a process that is not it never serves a second copy — it either routes the client to the
/// owner or says what went wrong.
enum Unserved {
    /// A live peer owns the entry and published where it serves. The client must NAVIGATE there.
    ///
    /// Deliberately not an HTTP 302: `fetch` follows a redirect transparently, so the pull loop
    /// would carry on polling the peer with a cursor (`epoch.committed.gen.index`) minted against
    /// THIS server's record stream — and #159 is the standing evidence that two folds of one
    /// transcript need not agree. A reply the client acts on is a reply it can act on correctly.
    Elsewhere(String),
    /// Nothing here, and nowhere to send anyone. The text says which, because the alternative is
    /// the failure mode this whole task exists to remove: a page that shows nothing and explains
    /// nothing.
    Nowhere(String),
}

/// A pull reply that routes the client elsewhere instead of feeding it.
fn redirect_reply(url: &str) -> String {
    json!({"t": "redirect", "url": url}).to_string()
}

/// Plain English for a denial that is nobody's fault but the machine's.
fn reason(why: Unavailable) -> &'static str {
    match why {
        Unavailable::UnwritableRoot => {
            "its cache directory cannot be written — set $CLAUDE_REPLAY_CACHE somewhere writable"
        }
        Unavailable::UnknownSession => "no transcript is registered under that id",
    }
}

/// The render fingerprint a durable stream is validated against: change what a wire record
/// contains, or how folding shapes it, and a resumed page would splice two schemas together.
///
/// It covers the fold policy and the record schema, and deliberately not the session's cwd —
/// which paths are rendered relative to. The cwd is a pure function of the transcript (a root's
/// is read from its own head; a child's is inherited from its single parent, whose own is), and
/// the transcript's identity is already pinned by the stream's anchor.
fn render_flavor(fold: &FoldPolicy) -> u64 {
    use std::hash::{Hash, Hasher};
    /// Bump when ANY of the rendered output changes — not only the record's field shape
    /// but which parts a block emits, or what goes in them. A durable entry replays its
    /// stored records verbatim, so an un-bumped renderer change serves the OLD page from
    /// cache forever (v1.102.1 widened the pasted-art detector without bumping this, and
    /// every already-visited session kept rendering the previous build's markup).
    ///
    /// **The change does not have to be in this crate.** v1.106.1 fixed a reader two crates
    /// away so a spawn kept its structured result, and the SubAgent arm emits `result` — so
    /// the markup changed, the schema did not, and the session that motivated the fix went on
    /// serving the version without it. If a change alters what any block CARRIES, it lands
    /// here too.
    // v13: assistant records carry `phase` (+ `phaseInferred` when it was derived rather than
    // stated by the transcript, which is every Claude record — see `Block::AssistantMessage`);
    // Codex Desktop prompt envelopes project as clean user text + a named attachment; proposed
    // plans and request_user_input records carry semantic presentation metadata.
    // v14: #280 — an AskUserQuestion card's questions carry the reader's `typed` words and
    // `notes`, and a reply the prose could not be parsed for is `resolved`.
    // v15: #281 — an interaction whose call came back without an answer is `resolved` and says
    // why (`unanswered: {why, seconds?}`) instead of staying `resolved: false`, i.e. waiting.
    // v16: #275 — a multi-file send's head carries `files: [{path, sig, fsig?}]`, one per file.
    // v17: #282 — an asked option carries its `preview`, the asker's drawing, when it has one.
    // v18: #374 — a file the transcript handed to the reader (a `SendUserFile` delivery, a file
    // the user attached) carries a `Cap::Handed` stamp in `fsig`/`att_fsig`.
    // v19: #s21 — a Write over an existing file (its diff) and a fresh-file Write (its capped
    // preview) are `open`.
    // v20: #s23 — a run's head carries its `+N`/`−N` chips, a fresh Write says `+N` where it said
    // `N lines`, and a fresh Write is no longer opened on the pages (v19's rule withdrawn).
    // v21: #s24 — under an allowlist, a path that is gone when the page is drawn is stamped by its
    // nearest existing ancestor, where it got no file stamp at all.
    // v22: #s28 — the note naming a file a shell command changed carries that file's offer
    // (`file: {path, sig, fsig?, name}`).
    // v23: #s83 — a SendMessage card's body is the message it sent (an `md` part) above its
    // delivery receipt (a `note`), and its head names the summary.
    // v24: #s108 — a Markdown link or image whose target is not http, https, mailto or
    // schemeless is a `<span title>` holding its words, never a live `<a href>`.
    // v25: #s115 — a Bash output the client cut opens its body with a note offering the file that
    // holds the whole of it (`file: {path, sig, fsig?, name}`).
    // v26: Mermaid fences carry an inline diagram host and their escaped source, so
    // previously visited sessions must regenerate their cached Markdown fragments.
    // v27: saved-output offers with additive quotation metadata and canonical labels.
    // v28: integrate Mermaid with quotation records. The earlier quotation build already
    // wrote v27 caches without diagram hosts; these must rebuild along with v25-v26 caches.
    // v29: #s355 — a SendMessage card's head names who it went to ahead of its summary
    // (`→ skua-HD · …`).
    // v30: #s456 — a SendMessage that brought a resumed sub-agent's report back draws the report
    // as an `md` part under the receipt's first sentence.
    // v31: #s620 — a folded run's head summary counts a call stopped before it ran apart ("1 call
    // blocked", "1 call declined") instead of as a call that ran.
    // v32: #s808 — a Bash command run in the background opens its body with a note offering the
    // file its output is written into (`file: {path, sig, fsig?, name}`).
    // v33: #s814 — an Artifact read of one file opens its body with a note offering the copy the
    // client saved of it, the same way.
    // v34: #s836 — a Claude file read back into context after a compaction is no longer stamped
    // as handed (only a file the prompt named after an `@` is), and handed stamps are signed in
    // a new domain, so every record carrying one is rendered again.
    // v35: #s838 — only a prompt the person typed gives a file, and handed stamps are signed in a
    // new domain again, so every record carrying one is rendered again.
    // v36: #s890 — a message agent-monitor relay typed is a `peer` record whose head carries
    // `relay` (where it came from, its task and note), where it was the person's prompt.
    // v37: #s895 — a turn's label reads as its card renders its Markdown (`**ready**` is
    // `ready`), so every turn opener's record is rendered again.
    // v38: #s954 — an edit or a write the person stopped while it ran (Cancelled) says "Stopped
    // while it ran; may be partly applied" above its diff or preview, where it drew "Error: not
    // applied" alone, so every record holding one is rendered again.
    // v39: #s956 — a run's line counts an edit stopped while it ran apart (`1 edit stopped`),
    // where it said `1 edit not applied`, and an Antigravity edit CANCELED says "Stopped; may be
    // partly applied", so every record holding one is rendered again.
    // v40: #s1097 — a Qoder CLI compaction's restored files draw as file chips after it, where
    // nothing was drawn, so every record of such a session is rendered again.
    // v41: #s1107 — a call that waited a second or more before it ran wears a `wait` chip
    // ("waited 1.60s") after its time, so every record holding one is rendered again.
    // v42: #s1132 — under a render allowlist, a path in a git worktree of a listed repository
    // gets its file stamp wherever the worktree sits, where it got only a reveal stamp, so every
    // record naming one is rendered again.
    // v43: #s1138 — a call naming a file the session created itself offers it with a `Created`
    // stamp, where it carried the render policy's, so every record naming one is rendered again.
    // v44: #s1139 — a call naming a file a Codex patch added offers it with a `Created` stamp too,
    // so every record naming one is rendered again.
    // v45: #s1221, #s1222 — a background command's end is a row with its output, exit code and
    // run time, and a notice that ended a Yield's wait is a row too, where a main session's page
    // drew nothing mid-turn and one line between turns, so every record log holding one is
    // rendered again.
    // v46: a file the person attached to a Qoder prompt draws as a card with a `Handed` stamp,
    // where its path was words in the prompt, so every record of such a session is rendered again.
    // v47: #s1398 — a call a hook allowed at its permission prompt carries a `wait` chip of its own
    // before the one that says how long it waited, so every record holding one is rendered again.
    // v48: #s1397 — a call the person refused at a permission prompt that showed a warning draws
    // that warning in its body, where it drew only their words or nothing, so every record holding
    // one is rendered again.
    // v49: #s1412 — an `Agent` call whose result is an error says "failed" on its head, where it
    // said "launched", so every record holding one is rendered again.
    const RECORD_SCHEMA: u16 = 49;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    RECORD_SCHEMA.hash(&mut h);
    fold.folded_kinds().hash(&mut h);
    // The path signatures are minted with a persisted key and CACHED alongside the
    // records that carry them. Replacing the key must therefore re-render, or every
    // link on a cached page would verify against nothing and silently do nothing.
    super::sig::key_fingerprint().hash(&mut h);
    // …and so does the render POLICY, for the same reason: a tightened policy must not
    // leave already-cached pages carrying the stamps it minted while it was loose.
    super::sig::policy_fingerprint().hash(&mut h);
    h.finish()
}

/// Whether a lock's published port still answers. A pid alone is not enough: pids are recycled,
/// and a stale lock naming a recycled pid would look live forever. `None` (a holder that took
/// the lock but has not bound yet) counts as live — it is a real window, not a dead process.
fn port_open(port: Option<u16>) -> bool {
    let Some(port) = port else { return true };
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        std::time::Duration::from_millis(150),
    )
    .is_ok()
}

/// One root session this server hosts (its own agent, transcript, and cwd).
struct Root {
    id: String,
    agent: Agent,
    path: std::path::PathBuf,
    cwd: String,
}

/// The live server's per-session presentation sidecar, held in the cache's aux slot (#76 —
/// "the cache IS the data layer"). `title`: the non-source half of the descriptor (a child's
/// derives once, on its first resolve). `parent`: child → parent session id, recorded when
/// the parent's pull registers the child's source ([`derive_title`](SessionService::derive_title)
/// follows it).
#[derive(Default)]
struct ServeAux {
    title: Option<TitleInfo>,
    parent: Option<String>,
    /// This session's working directory — recorded once at registration (roots) or
    /// inherited from the parent (children, which run in the parent's cwd), so a pull
    /// never re-reads a transcript head just to render paths relative to it.
    cwd: Option<String>,
    /// Whether this session's "cannot serve it" reason has already been logged. A client that
    /// cannot be served keeps polling, and one line per poll would bury the first (#163).
    unserved: bool,
    /// Rendered open-turn records, keyed by `(epoch, gen, len)` (#85): within a gen the
    /// finalized provisional is append-only and the committed prefix frozen, so an equal
    /// key ⇒ identical records — concurrent clients (or fast re-pulls) reuse the render
    /// instead of re-running markdown + highlighting over the whole open turn. It outlives the
    /// session it was drawn from (a reap drops only the resident), so a generation has to name the
    /// same open turn in the next one too (#s1442, `cache::shared::open_turn_gen`).
    prov_render: Option<((u64, u64, usize), Vec<String>)>,
}

/// The presentation half of an agent's descriptor — everything `render_agent_stream` needs for
/// the stream meta except the source (which the cache owns) and the id (the map key).
#[derive(Clone, Default)]
struct TitleInfo {
    title: String,
    agent_type: String,
    /// The ancestry from the root down to this agent's parent — `(id, title)` each — for the
    /// breadcrumb. Empty for the root.
    ancestors: Vec<(String, String)>,
}

/// What a HOST decides for a [`SessionService`] (#98 §6.2) — everything `start_server`
/// used to hardcode. `--html` passes claude-replay's own values; the monitor passes its
/// root and scratch. One implementation either way, so the byte gate keeps covering it.
pub struct ServiceConfig {
    /// Durable cache root. `None` ⇒ transient in this run's `scratch` (exactly
    /// `--no-cache`, #167 §4.3 a): admissions work and serving artifacts land in scratch,
    /// but nothing is durable, no locks exist, and no peer is consulted.
    pub cache_root: Option<std::path::PathBuf>,
    /// Namespace within that root. Both known hosts pass [`Presentation::Html`] — they
    /// differ by ROOT, not by namespace (§10).
    pub presentation: Presentation,
    /// Render parameters — also the flavor the durable stream is validated against.
    pub fold: FoldPolicy,
    /// Where the host keeps this run's static shell. Created here so a host does not have to;
    /// the service itself writes nothing to it — it once held the cache-less fallback's private
    /// record logs, and that is gone (#163).
    pub scratch: std::path::PathBuf,
    /// How the cache root is guarded (#167 §4.3). [`RootLock::PerSession`] (the default) —
    /// an entry `LOCK` per `<session, frontend>`, for hosts whose root is shared between
    /// processes (the standalone `--html` server). [`RootLock::SingleWriter`] — the host
    /// already claimed the WHOLE root (the monitor's own root `LOCK` + redirect ceremony),
    /// so entries take no locks at all: the monitor's uncontendable per-entry locks, and
    /// the stale-self guard they necessitated, are deleted.
    pub root_lock: RootLock,
}

/// See [`ServiceConfig::root_lock`].
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum RootLock {
    #[default]
    PerSession,
    SingleWriter,
}

/// The HTML host's provider: either discipline, one `Entries` impl (#167 §4.3) — static
/// dispatch without making the whole service generic over its provider.
pub enum HtmlEntries {
    Per(PerSession<HtmlNote>),
    Single(cache::SingleWriter<HtmlNote>),
    Transient(cache::Transient<HtmlNote>),
}

impl cache::Entries<RecordStore> for HtmlEntries {
    type Note = HtmlNote;

    fn open(
        &self,
        id: &str,
        src: &Transcript,
        ours: Option<cache::Witness>,
        make_store: &mut dyn FnMut(&std::path::Path) -> std::io::Result<RecordStore>,
    ) -> cache::Opened<RecordStore, HtmlNote> {
        match self {
            HtmlEntries::Per(e) => e.open(id, src, ours, make_store),
            HtmlEntries::Single(e) => e.open(id, src, ours, make_store),
            HtmlEntries::Transient(e) => e.open(id, src, ours, make_store),
        }
    }

    fn publish(&self, id: &str, note: HtmlNote) -> bool {
        match self {
            HtmlEntries::Per(e) => cache::Entries::<RecordStore>::publish(e, id, note),
            // The monitor's note lives in its ROOT lock, which the monitor itself owns —
            // nothing per-entry to publish into; a transient run has no locks at all.
            HtmlEntries::Single(_) | HtmlEntries::Transient(_) => false,
        }
    }
}

impl HtmlEntries {
    fn gc(&self) {
        match self {
            HtmlEntries::Per(e) => e.gc(),
            HtmlEntries::Single(e) => e.gc(),
            // Scratch is wiped by run reclaim, not entry gc.
            HtmlEntries::Transient(_) => {}
        }
    }
}

/// The HTML server's entry provider (#167 §4.3 b): liveness is pid probe AND port probe —
/// a recycled pid would otherwise make a stale lock look live forever — with the SELF-GUARD:
/// a note naming OUR OWN port is us (a recycled pid plus our own listener), not a peer.
/// `ours` is read lazily; the port exists only after the bind.
fn html_entries(
    root: std::path::PathBuf,
    presentation: Presentation,
    versions: Versions,
    ours: std::sync::Arc<std::sync::OnceLock<u16>>,
) -> PerSession<HtmlNote> {
    PerSession::<HtmlNote>::new(root, presentation, versions).liveness(move |h| {
        let held = h.note.as_ref().map(|n| n.port);
        held != ours.get().copied()
            && claude_replay_present::cache::lock::pid_alive(h.pid)
            && port_open(held)
    })
}

impl SessionService {
    /// Stand the session service up from a host's config. Creates the scratch dir; binds
    /// nothing (the host owns the listener; see [`spawn_listener`]).
    pub fn new(cfg: ServiceConfig) -> Result<Self> {
        std::fs::create_dir_all(&cfg.scratch)
            .with_context(|| format!("create {}", cfg.scratch.display()))?;
        // #167 step 3: the client builds its provider (`html_entries`). Liveness is
        // configured ONCE, reading OUR port lazily because it exists only after the bind.
        let port = std::sync::Arc::new(std::sync::OnceLock::new());
        let cache = match cfg.cache_root {
            Some(root) => {
                let versions = Versions::current(Some(render_flavor(&cfg.fold)));
                let entries = match cfg.root_lock {
                    RootLock::PerSession => HtmlEntries::Per(html_entries(
                        root,
                        cfg.presentation,
                        versions,
                        port.clone(),
                    )),
                    // The host already claimed the whole root (#167 §4.3 c): no entry locks.
                    RootLock::SingleWriter => HtmlEntries::Single(
                        cache::SingleWriter::over_claimed_root(root, cfg.presentation, versions),
                    ),
                };
                entries.gc(); // explicit, where the root is known (§4.3)
                SessionCache::new(entries)
            }
            None => SessionCache::new(HtmlEntries::Transient(cache::Transient::in_dir(
                cfg.scratch.clone(),
            ))),
        };
        Ok(Self {
            fold: cfg.fold,
            roots: std::sync::Mutex::new(Vec::new()),
            cache,
            port,
        })
    }

    /// Whether this service can resolve `id` without discovery: a registered root, or a session
    /// its cache already holds (a child a parent's pull registered). A host whose ids come from its
    /// own scan asks this before a request for an id it may not have shown the service yet (#309).
    pub fn knows(&self, id: &str) -> bool {
        if self.cache.resolve(id).is_some() {
            return true;
        }
        let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        roots.iter().any(|r| r.id == id)
    }

    /// Register a ROOT session this service hosts (children register themselves as their
    /// parents' pulls discover them). Safe to call any time — the monitor registers new
    /// sessions as its scans find them. Returns the session id.
    pub fn register_root(&self, path: &Path) -> String {
        let id = session_id(path);
        {
            // Idempotent and CHEAP for a known id: a monitor re-registers every session on
            // every scan, and the sniffing below reads transcript heads.
            let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
            if roots.iter().any(|r| r.id == id) {
                return id;
            }
        }
        let agent = discover::detect_agent(path);
        let cwd = crate::adapter(agent)
            .project_dir(path)
            .or_else(|| discover::first_cwd(path))
            .map(|c| c.display().to_string())
            .unwrap_or_default();
        {
            let mut roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
            if !roots.iter().any(|r| r.id == id) {
                roots.push(Root {
                    id: id.clone(),
                    agent,
                    path: path.to_path_buf(),
                    cwd: cwd.clone(),
                });
            }
        }
        self.cache
            .register_new(&id, Transcript::open(agent, path.to_path_buf()));
        let title = display_title(agent, path);
        // EVERY root needs its own title: `derive_title` follows a parent pointer, and a
        // root has none, so an untitled root would show as its bare session id.
        self.cache.aux_with(&id, |a| {
            if a.title.is_none() {
                a.title = Some(TitleInfo {
                    title,
                    ..Default::default()
                });
            }
            if a.cwd.is_none() {
                a.cwd = Some(cwd);
            }
        });
        id
    }

    /// The port this service is reachable on — published into each admitted session's lock
    /// as the #96 rendezvous note. Set once, after the host's listener binds.
    pub fn set_port(&self, port: u16) {
        let _ = self.port.set(port);
    }

    /// Reconstruct the `AgentInfo` that `render_agent_stream` / `child_info` expect from the
    /// split state: the source (owned by the cache) + the title (owned by `titles`) + the id.
    fn agent_info(&self, id: &str, source: std::path::PathBuf, t: &TitleInfo) -> AgentInfo {
        AgentInfo {
            id: id.to_string(),
            source,
            title: t.title.clone(),
            agent_type: t.agent_type.clone(),
            ancestors: t.ancestors.clone(),
        }
    }

    /// This session's working directory — paths render relative to it. Reads the aux note
    /// (written at registration for a root, inherited from the parent for a child) and only
    /// falls back to sniffing the transcript head for a cold deep link that had neither,
    /// memoizing the result so the sniff happens at most once per session.
    fn cwd_of(&self, id: &str, src: &Transcript) -> String {
        if let Some(cwd) = self.cache.aux_with(id, |a| a.cwd.clone()) {
            return cwd;
        }
        // A hosted root's cwd was resolved when the server started; anything else (a cold
        // deep link into a child) sniffs the transcript head, once.
        let cwd = self
            .roots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.cwd.clone())
            .unwrap_or_else(|| {
                crate::adapter(src.agent())
                    .project_dir(src.path())
                    .or_else(|| discover::first_cwd(src.path()))
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            });
        self.cache.aux_with(id, |a| a.cwd = Some(cwd.clone()));
        cwd
    }

    /// Re-root a reveal path whose recorded root has moved. The baked reveal path
    /// (`resolve_abs(first_cwd, target)` at emit time, or an attachment's recorded absolute
    /// path) is anchored at a session's `first_cwd`. When that repo was moved, `first_cwd` is
    /// dead and the file lives under `project_path` instead — swap the prefix and return the
    /// live path IF it exists. `None` when no hosted root explains the path (so the caller
    /// answers "no such path" rather than revealing something bogus).
    ///
    /// A per-click cost only, paid on the miss branch of `/__reveal`: filter roots by a cheap
    /// prefix test first, then compute the disk-grounded `project_path` for matches alone. A
    /// child's baked paths sit under its parent root's `first_cwd`, so the flat `roots` list
    /// covers sub-agents without any per-child bookkeeping.
    fn remap_reveal(&self, dead: &Path) -> Option<PathBuf> {
        let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
        for r in roots.iter() {
            // Skip an unknown cwd: an empty `old_root` is a prefix of every path, which would
            // re-root unrelated absolutes.
            if r.cwd.is_empty() {
                continue;
            }
            let old = Path::new(&r.cwd);
            if dead.strip_prefix(old).is_err() {
                continue;
            }
            // The prefix matches: resolve where this session's repo lives NOW. Only a genuine
            // move (project_path != the dead first_cwd) is worth trying.
            if let Some(proj) = discover::project_path_for(r.agent, &r.path) {
                if proj != old {
                    let candidate = crate::sys::relocate(dead, old, &proj);
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    }

    /// Positive containment: resolve `want` to a real file a session this server hosts explains,
    /// or `None`. Since #s7 it is the byte-reading routes' CEILING only where the render policy
    /// names none (`offered`), and the relocation fallback; under an allowlist the allowlist is
    /// the ceiling ([`serve_decision`](Self::serve_decision)). The argument below is why it was
    /// the rule, and still is for the default.
    ///
    /// `/__reveal` is not a precedent to copy. Revealing asks the OS file manager to open a
    /// window; it moves no bytes across the wire, so its hit branch is `exists()` alone.
    /// `/file` returns CONTENT, so the question changes from "does this path exist" to "does
    /// a session this server hosts explain it" — and the answer must be an allowlist, not the
    /// absence of a traversal pattern. Three prefixes per hosted root explain a path:
    ///
    /// * the session's recorded `cwd` — where its edits and reads happened;
    /// * its `project_path` — the same tree after a move (`first_cwd` is dead, this is live);
    /// * the transcript's own directory — where `subagents/`, workflow journals and the
    ///   agent's other sidecars for this project live.
    ///
    /// Everything is canonicalized BEFORE the prefix test, on both sides. A textual prefix
    /// test is defeated by a symlink inside a contained tree pointing anywhere on the disk;
    /// `canonicalize` resolves symlinks and `..` for real, and its failure on a nonexistent
    /// path is the 404. A path whose recorded root has MOVED is re-rooted through
    /// [`remap_reveal`](Self::remap_reveal) first, then held to the same test — relocation
    /// finds the file, containment still decides.
    ///
    /// What this DOES admit, deliberately: a session started in a wide directory makes that
    /// whole tree servable — one recorded in `$HOME` opens the home tree. That is the session's
    /// own cwd, the tree its edits and reads already name in the transcript this server hands
    /// out, and the listener's gate (same-user, or the pairing token) already limits every route
    /// to someone who can read those files anyway. Containment is the SECOND layer, not the
    /// first; narrowing it further (to the repo root, say) would break the ordinary case of a
    /// session that reads a sibling checkout.
    pub(crate) fn contained(&self, want: &Path) -> Option<PathBuf> {
        self.contained_kind(want, false)
    }

    /// The file a byte-reading route may serve for `path` and the page's `stamp`, or `None` —
    /// [`serve_decision`](Self::serve_decision) without the reason.
    pub(crate) fn servable(&self, path: &str, stamp: Option<&str>) -> Option<PathBuf> {
        self.serve_decision(path, stamp).ok()
    }

    /// The one rule `/file` and mdrev's routes share, with the reason when it refuses: OFFERED,
    /// then there, then under the ceiling (#s7, the owner: "we should allow access to anything
    /// explicitly mentioned in a transcript (and within a ceiling)").
    ///
    /// * A `Cap::File` stamp says this server rendered a link to exactly this path — the
    ///   transcript mentioned it, and the render policy let it be shown when it was rendered. That
    ///   is the authorization, as a reveal stamp is (#79); what is re-asked here is the CEILING,
    ///   since a stamp carries no policy and outlives a narrowing in an open tab: the allowlist
    ///   ([`sig::ceiling`](super::sig::ceiling)). Under `offered` — no allowlist, no ceiling —
    ///   containment stays the ceiling, so the default does not widen.
    /// * A `Cap::Handed` stamp (#374) is minted only for a file the transcript HANDED to the reader
    ///   — sent with `SendUserFile`, or attached to a prompt — and no allowlist withholds it; only
    ///   `never` does.
    /// * A `Cap::Created` stamp (#s1138, #s1139) is minted for a file the session created whole
    ///   (Claude's `Write`, a file a Codex patch added), and served as a handed one is, unless the
    ///   path is now a link.
    ///
    /// Containment used to be required of every `File` path, and refused the owner a file a
    /// session had just edited: it ran in `~/code/knack` and worked in a linked worktree at
    /// `~/code/knack-work/wt-b40`, which no root of the session's contained (#s7). It stays as
    /// the relocation fallback ([`remap_reveal`](Self::remap_reveal)) and the `offered` ceiling.
    pub(crate) fn serve_decision(
        &self,
        path: &str,
        stamp: Option<&str>,
    ) -> Result<PathBuf, Unservable> {
        self.serve_under(path, stamp, super::sig::policy())
    }

    fn serve_under(
        &self,
        path: &str,
        stamp: Option<&str>,
        policy: &super::sig::Policy,
    ) -> Result<PathBuf, Unservable> {
        use super::sig::{ceiling, verify, Cap, Ceiling, Policy};
        let want = Path::new(path);
        if !want.is_absolute() {
            return Err(Unservable::NotOffered);
        }
        let (handed, created) = if verify(Cap::File, path, stamp) {
            (false, false)
        } else if verify(Cap::Handed, path, stamp) {
            (true, false)
        } else if verify(Cap::Created, path, stamp) {
            (true, true)
        } else {
            return Err(Unservable::NotOffered);
        };
        // There: the path as recorded, or a moved repository's live copy of it.
        let (at, real) = match want.canonicalize() {
            Ok(real) => (want.to_path_buf(), real),
            Err(_) => self
                .remap_reveal(want)
                .and_then(|moved| {
                    let real = moved.canonicalize().ok()?;
                    Some((moved, real))
                })
                .ok_or_else(|| {
                    removed_worktree(want).map_or(Unservable::Gone, Unservable::WorktreeRemoved)
                })?,
        };
        if !real.is_file() {
            return Err(Unservable::NotAFile);
        }
        // #s1138: no ceiling stands behind a created file's stamp, so one whose path, or the
        // moved copy served for it, is now a link is served as a mention is, under the ceiling,
        // which asks where the link leads: a link put where the session's file was would
        // otherwise serve whatever it reaches. A link into a listed folder still serves. Only the
        // last component is asked: a folder above it that became a link, or a hard link put at
        // the path, still serves as handed. A sent or attached file keeps the rule it had.
        let handed = handed
            && !(created
                && at
                    .symlink_metadata()
                    .is_ok_and(|m| m.file_type().is_symlink()));
        if handed {
            return match policy {
                Policy::Never => Err(Unservable::Refused(Refusal::Never)),
                _ => Ok(real),
            };
        }
        match ceiling(policy, &real) {
            Ceiling::Inside => Ok(real),
            Ceiling::None => self
                .contained(&real)
                .ok_or(Unservable::Refused(Refusal::NoSession)),
            Ceiling::Outside => Err(Unservable::Refused(match policy {
                Policy::Never => Refusal::Never,
                _ => Refusal::Allowlist,
            })),
        }
    }

    /// Containment for `/__reveal`, which may also open a DIRECTORY.
    ///
    /// `/file` stays files-only: a directory has no bytes, so serving one is meaningless.
    /// Revealing one is not — "show me that folder" is a real thing to want, and it is the
    /// primary affordance on the pages that do not render files inline (the v1 monitor and
    /// `agent-replay --html`), where a click has nowhere else to go. Owner, 2026-08-31.
    ///
    /// The containment rule itself is identical. Only the file-type test differs, which is
    /// the whole reason this shares `contained_kind` rather than growing a second copy of the
    /// root walk.
    fn contained_revealable(&self, want: &Path) -> Option<PathBuf> {
        self.contained_kind(want, true)
    }

    /// What a STAMPED reveal may open (#79): the path as recorded, when it still exists as a
    /// file or a directory — wherever it is on the machine. The reveal stamp is the
    /// authorization: only this server's renderer mints one, for a path a hosted transcript
    /// offered, and revealing hands over no bytes. The owner's scratchpad, a `/tmp` file the
    /// agent wrote, a path outside every root: all real files the transcript touched, and all
    /// refused before this by the containment rule that `/file` needs and reveal does not.
    /// Containment remains the FALLBACK — it re-roots a moved repository to its live location
    /// when the recorded path is gone.
    fn revealable(&self, want: &Path) -> Option<PathBuf> {
        if !want.is_absolute() {
            return None;
        }
        if let Some(real) = want
            .canonicalize()
            .ok()
            .filter(|real| real.is_file() || real.is_dir())
        {
            return Some(real);
        }
        self.contained_revealable(want)
    }

    fn contained_kind(&self, want: &Path, dirs_ok: bool) -> Option<PathBuf> {
        if !want.is_absolute() {
            return None;
        }
        let real = want
            .canonicalize()
            .ok()
            .or_else(|| self.remap_reveal(want)?.canonicalize().ok())?;
        // A path that is neither is neither: a socket, a fifo, a device node has no business
        // on either route. `/file` additionally refuses a directory (nothing to render);
        // `/__reveal` accepts one, because opening a folder is exactly what that click means.
        if !(real.is_file() || (dirs_ok && real.is_dir())) {
            return None;
        }
        // Copy out (cwd, transcript) and drop the lock: `project_path` and `canonicalize`
        // both touch the disk, and the roots list is on the pull path.
        let roots: Vec<(String, PathBuf, Agent)> = {
            let g = self.roots.lock().unwrap_or_else(|e| e.into_inner());
            g.iter()
                .map(|r| (r.cwd.clone(), r.path.clone(), r.agent))
                .collect()
        };
        for (cwd, transcript, agent) in &roots {
            let mut allow: Vec<PathBuf> = Vec::new();
            if !cwd.is_empty() {
                allow.push(PathBuf::from(cwd));
            }
            if let Some(proj) = discover::project_path_for(*agent, transcript) {
                allow.push(proj);
            }
            if let Some(dir) = transcript.parent() {
                allow.push(dir.to_path_buf());
            }
            // #283: the agent's own scratch for this session's project — the drafts, background
            // output and pasted images its transcript names. Which directory that is belongs to
            // the adapter; `too_broad` still refuses anything that would admit $HOME.
            allow.extend(crate::adapter(*agent).scratch_dirs(transcript));
            for a in allow {
                if a.canonicalize()
                    .is_ok_and(|a| !too_broad(&a) && real.strip_prefix(&a).is_ok())
                {
                    return Some(real);
                }
            }
        }
        None
    }

    /// Resolve `id` to its source + title. Tier-(c) lookup first (the cache registry, populated
    /// from spawn events); else resolve the source directly — every agent shares the flat
    /// `subagents/` dir, so a valid id resolves even if its parent was never navigated (deep links)
    /// — with a plain title until its parent's spawn supplies the description, registering the
    /// fallback into the cache/titles so later lookups find it. `None` for an unknown id. Used by
    /// [`pull_response`](Self::pull_response) (the `/pull` path).
    fn resolve_id(&self, id: &str) -> Option<(Transcript, TitleInfo)> {
        if let Some(src) = self.cache.resolve(id) {
            // A registered id with no title yet was registered source-only by its parent's pull
            // (`register_child_sources`): derive its title/breadcrumb ONCE from the parent's
            // maintained meta, now that this session is actually being retrieved.
            let cached = self.cache.aux_with(id, |a| a.title.clone());
            let t = cached.unwrap_or_else(|| self.derive_title(id));
            return Some((src, t));
        }
        // A deep link to a child whose parent was never pulled: no parent pointer exists
        // yet, so ask each root whether the id is in ITS subtree. Only reached on a cold
        // deep link (the common path is `register_child_sources`, one batch per parent),
        // and it stops at the first hit — but it is O(roots) resolves, so keep it off the
        // hot path.
        let (agent, source, root_id) = {
            let roots = self.roots.lock().unwrap_or_else(|e| e.into_inner());
            roots.iter().find_map(|r| {
                discover::subagent_source(r.agent, &r.path, id)
                    .map(|path| (r.agent, path, r.id.clone()))
            })?
        };
        if !source.exists() {
            return None;
        }
        let src = Transcript::open(agent, source);
        // The root the deep link was found under IS a way back (#82): name it as the ancestry,
        // titled as the cache knows it, so a child opened first still has its parent control.
        // (A grandchild gets the root, not its immediate parent — the parent's own pull refines
        // it through `register_child_sources`.)
        let root_title = self
            .cache
            .aux_with(&root_id, |a| a.title.clone().map(|t| t.title))
            .unwrap_or_else(|| root_id.clone());
        let t = TitleInfo {
            title: id.to_string(),
            ancestors: vec![(root_id.clone(), root_title)],
            ..Default::default() // unknown type for an un-navigated deep link
        };
        self.cache.register(id, src.clone());
        self.cache.aux_with(id, |a| {
            a.title = Some(t.clone());
            a.parent = Some(root_id);
        });
        Some((src, t))
    }

    /// Derive (and cache) a child session's title/breadcrumb ONCE, on its first resolve, from
    /// its **parent's maintained meta** — the child-side half of the pull path's nav inversion.
    /// Follows the parent pointer recorded at registration; reads the child's description off the
    /// parent's [`SessionMeta`](crate::engine::SessionMeta) and chains the parent's own ancestry.
    /// Falls back to the bare id when the parent isn't resident (a deep link before the parent
    /// was ever pulled, or the parent's live state was TTL-reaped) — matching the pre-existing
    /// deep-link fallback; whichever value is derived is cached one-time, as before.
    fn derive_title(&self, id: &str) -> TitleInfo {
        let parent_id = self.cache.aux_with(id, |a| a.parent.clone());
        let derived = parent_id.and_then(|pid| {
            let pmeta = self.cache.shared_peek(&pid)?.session_meta();
            let c = pmeta.children.iter().find(|c| c.id == id)?;
            let pt = self
                .cache
                .aux_with(&pid, |a| a.title.clone())
                .unwrap_or_default();
            let mut ancestors = pt.ancestors;
            ancestors.push((pid, pt.title));
            Some(TitleInfo {
                title: if c.description.is_empty() {
                    c.agent_type.clone()
                } else {
                    c.description.clone()
                },
                agent_type: c.agent_type.clone(),
                ancestors,
            })
        });
        let t = derived.unwrap_or_else(|| TitleInfo {
            title: id.to_string(),
            ..Default::default()
        });
        self.cache
            .aux_with(id, |a| a.title.get_or_insert(t).clone())
    }

    /// Record `parent_id`'s children in the id→source registry — a pure path derivation, one
    /// time per child (already-registered ids are skipped) — plus the parent pointer
    /// [`derive_title`](Self::derive_title) follows later. **No title writes**: the pull path's
    /// per-poll cross-session `register_children` is inverted into this one-time source note +
    /// the child's own lazy, one-time title derivation on its first pull.
    fn register_child_sources(&self, parent_id: &str, children: &[crate::engine::ChildMeta]) {
        let unregistered: Vec<&str> = children
            .iter()
            .filter(|c| !self.cache.is_registered(&c.id))
            .map(|c| c.id.as_str())
            .collect();
        if unregistered.is_empty() {
            return;
        }
        // One operation-scoped batch: an adapter backed by a relationship store (Codex)
        // scans it once for the whole child list, not once per child.
        // Resolve against the PARENT's own agent + transcript (not a server-wide root):
        // with several roots hosted at once they may be different agents entirely.
        let Some(parent) = self.cache.resolve(parent_id) else {
            return;
        };
        let parent_cwd = self.cache.aux_with(parent_id, |a| a.cwd.clone());
        let sources = discover::subagent_sources(parent.agent(), parent.path(), &unregistered);
        for (id, source) in unregistered.into_iter().zip(sources) {
            if let Some(source) = source {
                self.cache
                    .register_new(id, Transcript::open(parent.agent(), source));
                self.cache.aux_with(id, |a| {
                    a.parent = Some(parent_id.to_string());
                    // A child runs in its parent's directory — inherit rather than
                    // re-read the child transcript's head on its first pull.
                    a.cwd = parent_cwd.clone();
                });
            }
        }
    }

    /// This session's resident, admitting it into the durable cache on first use (#96).
    ///
    /// A denial ends here — it never becomes a second copy of the session (#163). There used to
    /// be a fallback that opened a private record log and re-folded from scratch, and it was the
    /// worst of both: it re-appended a whole render on every TTL cycle (#158) and disagreed with
    /// the owner about the tail (#159), with nothing on the page to say so. One entry has one
    /// writer, so a process that is not it has exactly two honest answers: send the client where
    /// the owner serves, or say why it cannot.
    fn session_for(
        &self,
        id: &str,
        src: &Transcript,
        cwd: &str,
    ) -> Result<Arc<SharedSession<RecordStore>>, Unserved> {
        if let Some(ss) = self.cache.touch(id) {
            return Ok(ss);
        }
        let agent = src.agent();
        let path = src.path().to_path_buf();
        // #74: the Session's own BlockStore renders each committed block to its wire record as
        // it commits (Bv = RecordLocator) — one storage, one serialization; there is no separate
        // block backing. A followed session's resident footprint is O(open turn) + the locators.
        let open = |at: &Path| {
            RecordStore::open_append(
                at,
                self.fold.clone(),
                cwd.to_string(),
                Transcript::open(agent, path.clone()),
            )
        };
        // A lock's note names where its holder serves — but a note naming OUR OWN port is not
        // evidence of a peer. A recycled pid plus our own listener answering would otherwise
        // satisfy both halves of this predicate forever, and we would deny ourselves an entry we
        // could take and then "redirect" the client to the server it is already talking to.
        match self.cache.admit(id, |dir| open(&dir.join("records.jsonl"))) {
            Admission::Owned { session, .. } => {
                // Now that the entry is ours, say where we serve it. This is the first moment
                // both facts are true: the lock is held AND the port is known.
                if let Some(&port) = self.port.get() {
                    let _ = self.cache.publish(id, HtmlNote { port });
                }
                Ok(session)
            }
            // A live peer owns it. If it has published a port, that is where this session is —
            // send the client there.
            Admission::Denied(Denial::Held(h)) => Err(match h.note {
                Some(n) => Unserved::Elsewhere(handoff_url(n.port, id)),
                // It took the lock but has not bound yet, so there is no URL to name. Say so
                // rather than inventing a target or quietly serving a second copy.
                None => Unserved::Nowhere(format!(
                    "session {id} is held by pid {} — it has not published where it serves yet",
                    h.pid
                )),
            }),
            // No peer, no entry: the cache root is unusable or the id is unknown. Nothing here is
            // recoverable by serving the session another way.
            Admission::Denied(Denial::Unavailable(why)) => {
                Err(Unserved::Nowhere(format!("session {id}: {}", reason(why))))
            }
        }
    }

    /// The `/pull` handler: serve the pull-client wire reply for `id` at `cursor`. The session
    /// domain lives in the [`SessionCache`]: it materializes the id's [`SharedSession`] on first
    /// pull and TTL-reaps idle residents (no background thread — folding rides this request's
    /// thread, so a session nobody is pulling costs nothing).
    ///
    /// `Err` for a session this server will not serve: [`Unserved::Elsewhere`] carries the owner's
    /// URL for the client to navigate to, [`Unserved::Nowhere`] the reason there is nothing to go
    /// to. Both reach the client — a blank page that says nothing is the bug (#163).
    fn pull_response_for(
        &self,
        id: &str,
        cursor: Cursor,
        tail: Option<u64>,
        client_meta: Option<u64>,
    ) -> Result<String, Unserved> {
        let unknown = || Unserved::Nowhere(format!("session {id}: no such transcript"));
        let (src, title) = self.resolve_id(id).ok_or_else(unknown)?;
        if !src.path().exists() {
            return Err(Unserved::Nowhere(format!(
                "session {id}: {} is gone",
                src.path().display()
            )));
        }
        // Per-SESSION context: this server can host several unrelated roots at once, so the
        // agent comes from the session's own `Transcript` and the cwd from its aux note
        // (recorded at registration, inherited by children) — never a server-wide field.
        let agent = src.agent();
        let cwd = self.cwd_of(id, &src);
        // Lazy reap (this path owns no background thread), then fetch-or-admit the resident —
        // both owned by the cache (one resident set, one policy).
        self.cache.reap(TAIL_TTL_MS);
        let mut shared = self.session_for(id, &src, &cwd)?;
        if shared.poisoned() {
            // A panic poisoned it mid-update (#56 — its state may be torn). Drop it and refold
            // fresh; a client keeps its settled part where that is the same (#s1444). Never serve
            // torn state, never brick.
            //
            // Order matters (#168): `release` FIRST, while the session is still resident, because
            // it finds it through the map and quiesces it — that is what stops the old writer
            // before the re-admission below opens another store on the same log. Then let go of
            // it, so the store is closed rather than merely silent.
            self.cache.release(id);
            self.cache.remove_pull(id);
            drop(shared);
            shared = self.session_for(id, &src, &cwd)?;
        }
        // Borrow-to-tail: fold newly-appended source lines on this request's own thread.
        let _ = shared.advance();
        // Idle fast-path: decide from the counters alone (no block clone/render) whether this
        // cursor has anything to receive. The baseline `/stream` tailer skips all work on an idle
        // session; without this, an attached client polling a large quiet session would pay an
        // O(N) clone + render every tick — the opposite of the pull version's whole point.
        let (epoch, gen, nc, np, meta_gen) = shared.counters_with_meta();
        let (cf, pf) = pull_indices(epoch, nc, np, gen, cursor);
        if cursor.epoch == epoch
            && cf == nc
            && pf == np
            && client_meta.is_none_or(|m| m == meta_gen)
        {
            // Nothing to send: empty zones, no `meta` (the client ignores an idle reply's meta).
            return Ok(json!({
                "t": "pull", "epoch": epoch,
                "committed_from": cf, "committed_ext": Value::Null,
                "provisional_gen": gen,
                "meta_gen": meta_gen,
                "provisional_from": pf, "provisional": [],
                "meta": Value::Null,
            })
            .to_string());
        }
        let info = self.agent_info(id, src.path().to_path_buf(), &title);
        // Attachments load from THIS agent's own transcript.
        let transcript = crate::Transcript::open(agent, info.source.clone());

        // #74: committed records were already rendered-once by the store's `put` as each
        // block crossed the durability frontier — the Session's committed table IS the wire
        // projection. One consistent read (a single lock) hands back the open-turn delta plus
        // the two store-derived facts this reply needs: the committed byte range for this
        // cursor and the render continuation the open turn resumes from.
        let (d, (committed_ext, mut open_emit, tail_from)) =
            shared.open_delta_with(|store, committed, d| {
                let (mut cfx, _) = pull_indices(
                    d.epoch,
                    committed.len(),
                    d.provisional.len(),
                    d.provisional_gen,
                    cursor,
                );
                // #314: a pull that would send EVERYTHING (a fresh open, or a resync) may ask for
                // the tail only — the last `tail` bytes of the committed log, from the first
                // record starting inside them. The reply is an ordinary one whose committed zone
                // starts at `k`; the client reads the head `[0, offset(k))` itself, behind what it
                // has already drawn. A log under twice the budget is sent whole, so a small session
                // never waits on a second read.
                let log_len = store.log_len();
                let tail_from = tail
                    .filter(|&budget| cfx == 0 && budget > 0 && log_len > budget.saturating_mul(2))
                    .map(|budget| committed.partition_point(|l| l.offset < log_len - budget))
                    .filter(|&k| k > 0 && k < committed.len());
                if let Some(k) = tail_from {
                    cfx = k;
                }
                let start = committed.get(cfx).map(|l| l.offset).unwrap_or(log_len);
                let ext = (log_len > start).then_some((start, log_len - start));
                (ext, store.emit_snapshot(), tail_from)
            });
        let prov_key = (d.epoch, d.provisional_gen, d.provisional.len());
        let cached = self.cache.aux_with(id, |a| {
            a.prov_render
                .as_ref()
                .filter(|(k, _)| *k == prov_key)
                .map(|(_, l)| l.clone())
        });
        let provisional_lines = cached.unwrap_or_else(|| {
            let lines = render_blocks_from(
                &d.provisional,
                &d.user_times,
                &d.turn_durations,
                &d.answer_readings.turns,
                d.answer_readings.committed_turns,
                &self.fold,
                &cwd,
                true,
                true,
                None,
                Some(&transcript),
                &mut open_emit,
            );
            self.cache
                .aux_with(id, |a| a.prov_render = Some((prov_key, lines.clone())));
            lines
        });
        // Slice each zone at the cursor (via the tested pull_indices). The committed zone is a
        // POINTER `{offset, len}` into the on-disk `<id>.records` log — the client range-reads
        // it via `/records`: the reply never carries the committed bytes, so the server renders
        // and buffers none of them.
        let (mut cf, pf) = pull_indices(
            d.epoch,
            d.n_committed,
            provisional_lines.len(),
            d.provisional_gen,
            cursor,
        );
        if let Some(k) = tail_from {
            cf = k;
        }
        // The meta wire record from the maintained header (no block scan) + this agent's
        // presentation info. Children get a one-time source+parent-pointer note so their
        // `?session=` links resolve; their titles derive lazily on THEIR first pull
        // (`derive_title`) — this pull touches no other session's presentation state.
        // Meta tasks (#15): the fold's op-log overlaid by a fresh read of the live task
        // files (small dir; the pull is already a per-second file poll).
        let tasks = crate::discover::session_task_view(agent, src.path(), &d.tasks);
        // A fleet's roster is runtime state, not transcript content (#38): its members keep
        // starting long after the lines that launched them are settled, so it is read fresh here
        // — the same shape as the task overlay above — instead of being folded into the block
        // stream, where a committed block could never gain one.
        let runs = crate::discover::session_runs(agent, src.path());
        let mut header = d.meta.clone();
        header.children = crate::engine::session::merged_children(&d.meta, &runs);
        let mut meta = assemble_meta(agent, &cwd, &info, &header, &d.metrics, &tasks);
        super::add_answer_usage_fields(
            &mut meta,
            d.answer_readings.speeds(),
            d.answer_readings.last.as_ref(),
        );
        let open_turn_ans: Vec<Value> = d
            .answer_readings
            .turns
            .iter()
            .enumerate()
            .filter_map(|(offset, answer)| {
                let turn = d.answer_readings.committed_turns + offset;
                answer.as_ref().map(|a| {
                    json!({
                        "turn": turn, "tok": a.tok, "ms": a.ms, "n": a.n, "model": a.model,
                    })
                })
            })
            .collect();
        if !open_turn_ans.is_empty() {
            meta["open_turn_ans"] = json!(open_turn_ans);
        }
        // …and the same roster GROUPED by run, so the page can hang each fleet under the call
        // that launched it. `children` is the flat menu; this is the inline attachment.
        if !runs.is_empty() {
            meta["runs"] = serde_json::json!(runs
                .iter()
                .map(|r| serde_json::json!({
                    "run": r.run,
                    "members": r.members.iter().map(|m| serde_json::json!({
                        "id": m.agent_id,
                        "title": if m.description.is_empty() { &m.agent_type } else { &m.description },
                        "running": !m.status.is_terminal(),
                        // The phase() group the script declared, when the run recorded one
                        // (#241). Absent for an ordinary spawn and for the older runs whose
                        // journal names none, so the page groups only where the run said so.
                        "phase": m.phase,
                    })).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>());
        }
        self.register_child_sources(id, &header.children);
        let provisional_records: Vec<&str> = provisional_lines[pf.min(provisional_lines.len())..]
            .iter()
            .map(String::as_str)
            .collect();
        Ok(pull_reply_json(
            d.epoch,
            d.provisional_gen,
            d.meta_gen,
            cf,
            committed_ext,
            pf,
            &provisional_records,
            &meta,
        ))
    }

    /// The `/pull` body for `id`, whichever kind it is: a feed, a hand-off to the owner, or the
    /// reason there is neither. Every one of the three reaches the client — that is the whole
    /// point of #163, since the alternative was a page that showed nothing and said nothing.
    /// The STATUS still means what it always meant, because `/pull` is a public wire surface and
    /// not only the browser reads it: a feed and a hand-off are 200 (both are answers), a session
    /// that cannot be served at all is 404. The body is JSON either way, so a client that
    /// switches on `t` never has to look.
    pub fn pull_response(&self, id: &str, cursor: Cursor) -> HttpResponse {
        self.pull_response_tail(id, cursor, None)
    }

    /// [`pull_response`](Self::pull_response), for a client that asks for the TAIL of a fresh
    /// open first (#314): `tail` bytes of the committed log, when the log is over twice that.
    pub fn pull_response_tail(&self, id: &str, cursor: Cursor, tail: Option<u64>) -> HttpResponse {
        self.pull_response_meta(id, cursor, tail, None)
    }

    /// Pull with an optional, independently tracked answer metadata generation.
    pub fn pull_response_meta(
        &self,
        id: &str,
        cursor: Cursor,
        tail: Option<u64>,
        meta: Option<u64>,
    ) -> HttpResponse {
        match self.pull_response_for(id, cursor, tail, meta) {
            Ok(body) => {
                // A session that recovers may fail again later, and THAT one deserves a line too.
                self.cache.aux_with(id, |a| a.unserved = false);
                HttpResponse::json(body)
            }
            Err(Unserved::Elsewhere(url)) => HttpResponse::json(redirect_reply(&url)),
            Err(Unserved::Nowhere(why)) => {
                // Once per spell of failure, not once per poll: a client that cannot be served
                // keeps asking, and a line a second would bury the one that matters.
                if self
                    .cache
                    .aux_with(id, |a| !std::mem::replace(&mut a.unserved, true))
                {
                    eprintln!("claude-replay: {why}");
                }
                HttpResponse {
                    code: "404 Not Found",
                    content_type: "application/json; charset=utf-8",
                    body: json!({"t": "error", "message": why})
                        .to_string()
                        .into_bytes(),
                    headers: Vec::new(),
                    stream: None,
                }
            }
        }
    }

    /// Serve `[from, from+len)` off `<id>.records` — the client's committed range read (the
    /// second phase of a pull whose reply carried a `committed_ext` pointer, or a piece of a
    /// tail-first open's head, #s274) — in whole records: an end inside a record is carried on to
    /// its end, and a `from` that is not where a record starts is refused (`NotARecordStart` →
    /// **400**), so secret masking always reads whole records. `Stale` → **409**
    /// when `epoch` doesn't match the log's current epoch: a reset recreated the log since the
    /// pointer was issued, so the bytes would be wrong — the client drops the whole reply and
    /// re-pulls with its old cursor (the epoch bump then resyncs it). Read under the session
    /// lock so a concurrent reset can't swap the log mid-read (#74: through the store).
    pub fn records_bytes(
        &self,
        id: &str,
        from: u64,
        len: u64,
        epoch: u64,
    ) -> Result<Vec<u8>, RecordsRefusal> {
        // Through the resident store, under the session lock — the epoch check can't tear
        // against a concurrent reset. A reaped resident yields 409; the client's next pull
        // rematerializes it and reissues the pointer.
        let ss = self
            .cache
            .shared_peek(id)
            .ok_or(RecordsRefusal::Stale(StaleEpoch))?;
        ss.store_read(|cur_epoch, store| {
            if cur_epoch != epoch {
                return Err(RecordsRefusal::Stale(StaleEpoch));
            }
            store
                .read_records(from, from.saturating_add(len))
                .ok_or(RecordsRefusal::NotARecordStart)
        })
    }

    /// The turn index for a page still waiting for records `[0, upto)` (#s276): their turns,
    /// compactions, tool counts, artifacts and offered files, read under the session lock and
    /// refused (**409**) when `epoch` is not the log's, as `/records` is. `masked`: the client is
    /// sent masked records (#365), so each turn's row is taken from its record, masked (#s1448),
    /// read outside the session lock and the epoch asked again, as a search is.
    pub fn turn_index_json(
        &self,
        id: &str,
        epoch: u64,
        upto: usize,
        masked: bool,
    ) -> Result<Vec<u8>, StaleEpoch> {
        let ss = self.cache.shared_peek(id).ok_or(StaleEpoch)?;
        let (mut reply, path, len) = ss.store_read(|cur_epoch, store| {
            if cur_epoch != epoch {
                return Err(StaleEpoch);
            }
            Ok((
                store.turn_index(epoch, upto),
                store.log_path().to_path_buf(),
                store.log_len(),
            ))
        })?;
        if masked {
            super::turn_index::mask_rows(&mut reply, &path);
            ss.store_read(|cur_epoch, store| {
                if cur_epoch != epoch || store.log_len() < len {
                    return Err(StaleEpoch);
                }
                Ok(())
            })?;
        }
        Ok(reply.to_string().into_bytes())
    }

    /// Search and the filter for a page still waiting for records `[0, upto)` (#s278,
    /// `design/slow-links.md` §7): the records with hits and the counts, quoting no text. The log is
    /// read OUTSIDE the session lock — a search of a long log must not hold the page's polls — and
    /// the epoch is asked again after the read: a log that left it is refused (**409**) as
    /// `/records` is, and one that could not be read is a **503** (the page asks again).
    pub(crate) fn search_json(
        &self,
        id: &str,
        epoch: u64,
        upto: usize,
        q: &super::search_match::Query,
        masked: bool,
    ) -> Result<Vec<u8>, SearchRefusal> {
        let ss = self
            .cache
            .shared_peek(id)
            .ok_or(SearchRefusal::Stale(StaleEpoch))?;
        let (path, len) = ss.store_read(|cur_epoch, store| {
            if cur_epoch != epoch {
                return Err(SearchRefusal::Stale(StaleEpoch));
            }
            Ok((store.log_path().to_path_buf(), store.log_len()))
        })?;
        let found = super::search_match::search_log(&path, len, upto, q, masked)
            .map_err(|_| SearchRefusal::Unreadable)?;
        ss.store_read(|cur_epoch, store| {
            if cur_epoch != epoch || store.log_len() < len {
                return Err(SearchRefusal::Stale(StaleEpoch));
            }
            Ok(found.reply(epoch, upto).to_string().into_bytes())
        })
    }
}

/// Build the `/pull` wire reply string. The **provisional** records are spliced inline (already
/// JSON objects, so `[rec1,rec2,…]` is a valid array — no per-record parse); the **committed**
/// zone is a pointer `committed_ext: {offset, len}` into `<id>.records` that the client
/// range-reads via `/records` (`null` when there is nothing new). The content-blind client
/// materializes the committed records from the range read, then applies "truncate to `from`,
/// then extend" per zone (see `export.js`).
#[allow(clippy::too_many_arguments)]
fn pull_reply_json(
    epoch: u64,
    provisional_gen: u64,
    meta_gen: u64,
    committed_from: usize,
    committed_ext: Option<(u64, u64)>,
    provisional_from: usize,
    provisional_records: &[&str],
    meta: &Value,
) -> String {
    let provisional = format!("[{}]", provisional_records.join(","));
    let ext = match committed_ext {
        Some((offset, len)) if len > 0 => format!("{{\"offset\":{offset},\"len\":{len}}}"),
        _ => "null".into(),
    };
    format!(
        "{{\"t\":\"pull\",\"epoch\":{epoch},\"committed_from\":{committed_from},\"committed_ext\":{ext},\"provisional_gen\":{provisional_gen},\"meta_gen\":{meta_gen},\"provisional_from\":{provisional_from},\"provisional\":{provisional},\"meta\":{meta}}}"
    )
}

/// `--html`: render to HTML and open it in the browser instead of the TUI, as a
/// **multi-file bundle** — one shared shell + one `<id>.jsonl` per agent — so sub-agent
/// drill-down works (clicking an agent navigates to its own stream). Serves over a tiny
/// **loopback HTTP server** (not `file://`) so a path click can reveal the file in Finder
/// (`/__reveal`) and the page can `fetch` its streams. It live-tails the whole tree, keeping
/// every agent's stream current as new spawns appear and children grow.
///
/// If another instance is **already serving this session**, this hands off to it — opens that
/// server's URL and returns, rather than standing up a second server, a second fold and a second
/// copy of the same session. Reuse beats duplication when the running server already serves what
/// was asked for (#96).
pub fn serve(args: &Args, path: &Path) -> Result<()> {
    let sid = session_id(path);
    let root = (!args.no_cache).then(cache::admit::default_root).flatten();
    if let Some(port) = existing_server(root.as_deref(), &sid) {
        let url = handoff_url(port, &sid);
        eprintln!("already served by another claude-replay at {url}");
        open_in_browser(&url);
        println!("{url}");
        return Ok(());
    }
    let server = start_server(args, std::slice::from_ref(&path.to_path_buf()))?;
    let url = server.url_for_root(0).expect("one root");
    eprintln!(
        "serving {} at {url} (live — Ctrl-C to stop)",
        server.dir.display()
    );
    eprintln!("  open in a browser, or copy the URL above");
    open_in_browser(&url);
    println!("{url}");

    // Client-driven (no background thread, zero cost when idle): keep serving so
    // navigation + reveal keep working; sessions materialize on their first `/pull`.
    loop {
        std::thread::park();
    }
}

/// A running live server, and the roots it hosts. Returned by [`start_server`] so a caller
/// can keep its own UI in the foreground (the `-f --html` session picker stays up and opens
/// a browser tab per pick) instead of the blocking [`serve`] loop.
pub struct LiveServer {
    /// The bundle directory (shell + per-session artifacts).
    pub dir: std::path::PathBuf,
    /// Loopback port the bundle is served on.
    pub port: u16,
    /// Session ids of the hosted roots, in the order they were passed in.
    pub root_ids: Vec<String>,
    /// The SHARED cache root, when this run uses one — what [`open`](Self::open) consults to see
    /// whether a session is already served elsewhere. `None` for `--no-cache`, whose whole
    /// purpose is a view that does not defer to the holder.
    shared_root: Option<std::path::PathBuf>,
    /// Dropped, lets the listener end (#s529): the server state goes once the listener and any
    /// connection still being served have let go of it, which is a moment after the drop, not
    /// at it. So a process does not drop a server and start another on the same SHARED cache
    /// root (the CLI holds one for its whole run; the browser cases run `--no-cache`): the
    /// late release of the first one's entry locks, which checks only the pid, would remove
    /// the second's.
    _listener: ListenerStop,
    /// Keeps the server state alive while this is held.
    _live: std::sync::Arc<SessionService>,
}

impl LiveServer {
    /// The browser URL for hosted root `i` (its own `?session=` on the shared shell).
    pub fn url_for_root(&self, i: usize) -> Option<String> {
        self.root_ids.get(i).map(|sid| self.url_for(sid))
    }

    /// The browser URL for any hosted session id.
    pub fn url_for(&self, sid: &str) -> String {
        format!("http://127.0.0.1:{}/index.html?session={}", self.port, sid)
    }

    /// Open a hosted session in the default browser (best-effort).
    ///
    /// The PICKER stays up (#163) — it is not a session and defers to nobody — but a session it
    /// opens that another viewer already holds belongs to that viewer: send the browser straight
    /// there. Without this the tab would still arrive, one hop later, when its first `/pull`
    /// answered with a redirect; checking here spares the user a page that appears and leaves.
    pub fn open(&self, sid: &str) {
        match existing_server(self.shared_root.as_deref(), sid) {
            Some(port) => open_in_browser(&handoff_url(port, sid)),
            None => open_in_browser(&self.url_for(sid)),
        }
    }
}

/// Start the live server over one or MORE root sessions and return without blocking.
///
/// Every root is registered up front — a registry entry only, since streams and folds are
/// produced on a session's first `/pull` — so all of them are live simultaneously and each
/// is reachable at `?session=<id>` on the one shared shell. Roots may span agents and
/// working directories; the server's per-session agent/cwd plumbing is what makes that
/// safe. [`serve`] is the single-root special case of this.
pub fn start_server(args: &Args, paths: &[std::path::PathBuf]) -> Result<LiveServer> {
    use std::sync::Arc;
    anyhow::ensure!(!paths.is_empty(), "no sessions to serve");

    // Take back what dead runs left behind before adding this run's own directory (#165).
    crate::sys::reclaim();

    // This run's bundle (shell + per-agent artifacts), under the cache home rather than
    // `$TMPDIR` — everything the tool writes then lives in one place a person can find, and
    // `reclaim` above can take it back when the run is gone. Per-RUN, not per-session: a pid
    // is what makes concurrent runs unable to wipe each other's bundle, and it made the
    // one-root/several-roots split unnecessary. Fresh per run — wipe anything a previous run
    // with this pid left, so lazy materialization starts clean.
    let dir = crate::sys::run_dir();
    let _ = std::fs::remove_dir_all(&dir);

    // The service, from claude-replay's OWN config (#98 §6.2): the durable cache at
    // claude-replay's root, the CLI's fold policy, the bundle dir as scratch. The monitor is
    // the other caller, with its own values — one implementation either way, which is what
    // keeps the byte gate covering this path.
    //
    // `--no-cache` opts out of the shared root AND of deferring to whoever holds it — a
    // redirect would send you back to the process you were trying to bypass. It used to
    // select a private DURABLE root for that (#165); since #167 step 4 it is the
    // `Transient` provider in this run's scratch: still a real cache that serves every
    // admission — the #165 regression class, a "cache" that could only deny, stays
    // unrepresentable — just with nothing durable and no locks at all. Same when the cache
    // home cannot be resolved: there is then nowhere durable to coordinate over, which is
    // a fact about the machine, not a degraded mode.
    let shared_root = (!args.no_cache).then(cache::admit::default_root).flatten();
    let live = Arc::new(SessionService::new(ServiceConfig {
        cache_root: shared_root.clone(),
        presentation: Presentation::Html,
        fold: args.page_fold_policy(),
        scratch: dir.clone(),
        root_lock: RootLock::PerSession,
    })?);
    let root_ids: Vec<String> = paths.iter().map(|p| live.register_root(p)).collect();

    // ONE transport (#85): every server-backed page — static or live — is a pull client
    // (a static page pulls once; a live page keeps polling). One protocol exercised by all
    // traffic, protected by one test suite, folded on the requester's own thread.
    let first = paths[0].clone();
    let title = display_title(discover::detect_agent(&first), &first);
    write_shell(&dir, &title, &root_ids[0])?;

    let (port, listener) = spawn_http_server(dir.clone(), Some(live.clone()))?;
    // Hand the port to the session path, which publishes it as each session is admitted. Not a
    // publish loop here: nothing is admitted yet.
    live.set_port(port);
    Ok(LiveServer {
        dir,
        port,
        root_ids,
        shared_root,
        _listener: listener,
        _live: live,
    })
}

/// The shell as a client that is sent masked records reads it (#s1448): the page names its session
/// in its HTML, and `text/html` is not masked on the way out.
const MASKED_SHELL: &str = "index.masked.html";

/// Write the served bundle's shell, and beside it the one with its title masked.
fn write_shell(dir: &Path, title: &str, root_id: &str) -> Result<()> {
    let mut masked = title.to_string();
    super::mask::Masker::default().short(&mut masked);
    for (file, title) in [("index.html", title), (MASKED_SHELL, masked.as_str())] {
        // Always live: a served page tails its session, full stop.
        std::fs::write(dir.join(file), build_shell(title, root_id, true, true))
            .with_context(|| format!("write {file}"))?;
    }
    Ok(())
}

/// Open `url` in the default browser (best-effort; never fails the run).
fn open_in_browser(url: &str) {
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

/// A minimal read-only HTTP server bound to loopback on an ephemeral port,
/// serving files by basename out of `root`. Returns the chosen port and the listener's stop;
/// the accept loop runs on a thread of its own until the stop is dropped. Loopback +
/// basename-only paths keep it from exposing anything beyond the two export files.
fn spawn_http_server(
    root: std::path::PathBuf,
    live: Option<std::sync::Arc<SessionService>>,
) -> Result<(u16, ListenerStop)> {
    let routes: RouteHandler =
        std::sync::Arc::new(move |req: &Request| service_routes(live.as_deref(), &root, req));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let port = spawn_listener_until(
        0,
        std::sync::Arc::new(move |request| routes(request).into()),
        AuthGate::same_user(),
        Some(stop.clone()),
    )?;
    Ok((port, ListenerStop { port, stop }))
}

/// The end of a listener (#s529): dropped, its accept loop stops, so its port closes and its
/// handler goes, with the session state it holds and the files that state keeps open. A
/// connection already being served finishes on its own thread. A `LiveServer` holds one: the
/// CLI keeps its server for the whole run, and a test process that starts one per case (the
/// browser suite's classic page) no longer keeps every case's port and records open to its end.
struct ListenerStop {
    port: u16,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for ListenerStop {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        // The accept loop hears the flag only when an accept returns: make a connection.
        let to = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
        let woke = wake_listener(
            || {
                std::net::TcpStream::connect_timeout(&to, std::time::Duration::from_secs(1))
                    .map(drop)
            },
            std::thread::sleep,
        );
        if woke == Wake::CouldNot {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "loopback listener on port {}: could not wake it to stop; it ends at its next connection",
                self.port
            );
        }
    }
}

/// What a stop's wake-up connection found (#s529, #s632).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wake {
    /// It went through: the loop's accept returns, and the loop sees its stop.
    Woke,
    /// The port refused it. Nothing listens there, so the loop had already ended on its own (an
    /// accept returned a connection or an error after the flag was set, and the loop closed the
    /// port only once it returned). Where a kernel refuses rather than drops a connection to a
    /// full backlog (macOS's listen(2) allows it; both kernels normally drop the SYN), connections
    /// are waiting, so the loop's next accept returns at once and it sees its stop. Either way
    /// there is nothing to wake.
    AlreadyStopped,
    /// Every try failed some other way: at the open-file ceiling the connect itself fails, the
    /// very state the stop is there to prevent; a dropped SYN times out after its second. The
    /// loop ends at its next connection.
    CouldNot,
}

/// Wakes a stopping accept loop with `connect`, trying four times with a growing pause (`sleep`)
/// while the connect fails but is not refused.
fn wake_listener(
    mut connect: impl FnMut() -> std::io::Result<()>,
    mut sleep: impl FnMut(std::time::Duration),
) -> Wake {
    for attempt in 0..4 {
        if attempt > 0 {
            sleep(std::time::Duration::from_millis(50 << attempt));
        }
        match connect() {
            Ok(()) => return Wake::Woke,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                return Wake::AlreadyStopped;
            }
            Err(_) => {}
        }
    }
    Wake::CouldNot
}

/// A `/records` range read against an epoch the store has since left — the client drops
/// the reply whole and re-pulls (the 409 path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaleEpoch;

/// Why `/search` answered no records (#s278).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchRefusal {
    /// The log has left that epoch, or its resident was let go (409).
    Stale(StaleEpoch),
    /// The log could not be read (503).
    Unreadable,
}

/// Why a `/records` range read was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordsRefusal {
    /// The log has left that epoch (409).
    Stale(StaleEpoch),
    /// `from` is inside a record (400): a reply must hold whole records, for secret masking.
    NotARecordStart,
}

/// Every plain-text reply's type (#317): WITH its charset. The refusal and error texts carry an em
/// dash, and a browser in a zh locale decodes charset-less text as GBK, showing mojibake.
pub const TEXT_PLAIN: &str = "text/plain; charset=utf-8";

/// An additive streaming reply. Existing handlers continue returning HttpResponse.
pub enum HttpReply {
    Buffered(HttpResponse),
    Events(EventStream),
}

/// An event receiver; the listener applies authentication and masking before writing.
/// Queue capacity is the producer's responsibility, not a property of `Receiver`.
pub struct EventStream {
    initial: serde_json::Value,
    receiver: std::sync::Mutex<std::sync::mpsc::Receiver<serde_json::Value>>,
    mask: bool,
}

impl HttpReply {
    /// Create a connection-delimited SSE reply, renewed after two minutes.
    ///
    /// Producers must use a bounded `sync_channel` and define how they handle a full queue
    /// (backpressure or disconnecting a slow subscriber). The connection deadline limits
    /// lifetime, not queued memory. Reconnecting clients need the caller's snapshot or replay
    /// protocol to recover missed events; this transport does not retain an event history.
    pub fn events(
        initial: serde_json::Value,
        receiver: std::sync::mpsc::Receiver<serde_json::Value>,
    ) -> Self {
        Self::Events(EventStream {
            initial,
            receiver: std::sync::Mutex::new(receiver),
            mask: false,
        })
    }
}

impl From<HttpResponse> for HttpReply {
    fn from(response: HttpResponse) -> Self {
        Self::Buffered(response)
    }
}

/// One HTTP reply — what a [`spawn_listener`] handler returns. Plain data so a host's own
/// routes and [`service_routes`] compose without either knowing the socket.
pub struct HttpResponse {
    /// e.g. `"200 OK"`.
    pub code: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Extra response header lines (`"Name: value"`, no CRLF) written after the standard
    /// ones. Empty for every reply that needs none — the artifact route (`/file`) is what
    /// wanted them: local bytes served on the monitor's own origin must carry `nosniff` and
    /// a sandbox policy, which a fixed head cannot express.
    pub headers: Vec<String>,
    /// A file streamed from disk after the head, with its length (#374) — `body` is then empty.
    /// Only `/file` sets it, for a download over its 8 MB viewer cap: a viewer reads what it
    /// shows into memory, but a download is not viewing, and a phone has no other way to fetch a
    /// 19 MB video an agent sent it. Never gzipped, and masked only by refusal (`mask_when`).
    pub stream: Option<(PathBuf, u64)>,
}

impl HttpResponse {
    pub fn ok(content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            code: "200 OK",
            content_type,
            body,
            headers: Vec::new(),
            stream: None,
        }
    }
    pub fn html(body: String) -> Self {
        Self::ok("text/html; charset=utf-8", body.into_bytes())
    }
    /// The reply with an `ETag` over its body (#s832), for a route a client polls with
    /// `If-None-Match`: mdrev's viewer reads a document's text every 6 s where the host has no
    /// push, and the monitor's listener answers a poll that names this tag 304, with no body
    /// ([`not_modified_when`]). Masking a body gives it the tag of what is sent, and gzip makes it
    /// weak, so a tag always names the bytes its client was given.
    pub(crate) fn with_etag(mut self) -> Self {
        self.headers.push(format!("ETag: {}", etag_of(&self.body)));
        self
    }
    pub fn json(body: String) -> Self {
        Self::ok("application/json; charset=utf-8", body.into_bytes())
    }
    pub fn not_found(msg: &'static str) -> Self {
        Self {
            code: "404 Not Found",
            content_type: TEXT_PLAIN,
            body: msg.as_bytes().to_vec(),
            headers: Vec::new(),
            stream: None,
        }
    }
    pub fn unauthorized(msg: &'static str) -> Self {
        Self {
            code: "401 Unauthorized",
            content_type: TEXT_PLAIN,
            body: msg.as_bytes().to_vec(),
            headers: Vec::new(),
            stream: None,
        }
    }
    /// #341: the refusal a browser LOADING A PAGE gets, where [`unauthorized`](Self::unauthorized)
    /// answers everything else. The pairing cookie is `SameSite=Strict`, so a browser withholds it
    /// from any navigation that did not start on this site — a link in another page or app, and
    /// whatever Safari counts as one on a phone (the owner met the one-line refusal after saving a
    /// file, and reopening the page let them straight in). The page therefore first retries ONCE
    /// from itself: a navigation this page starts is same-site, so a paired browser's cookie comes
    /// along and the retry lands on the app. A timestamp in sessionStorage bounds it — a browser that
    /// really is unpaired, or that has no storage, retries at most once in ten seconds and is then
    /// shown `msg` — the HOST's way in (#317: the gate is shared), which is why the page adds no
    /// words of its own about how to pair. Nothing here is a secret; it is what the plain refusal
    /// always said, as a page.
    ///
    /// #s110: the owner's Home Screen app still met this page now and then, and closing and
    /// reopening it got in — every refusal in that monitor's log was "no cookie, cross-site", a
    /// withheld cookie and never a lost pairing. So the page also offers Try again, a plain link to
    /// itself: a tap on a same-origin link is same-site in every engine, so it carries the cookie
    /// whatever the automatic retry met. It is 44px tall, a finger's target.
    pub fn refusal_page(msg: &str) -> Self {
        Self::refusal_page_with_pairing(msg, false)
    }

    fn refusal_page_with_pairing(msg: &str, offer_pairing: bool) -> Self {
        let pairing_action = if offer_pairing {
            "<a class=\"pair\" href=\"/pair\">Pair this device</a>"
        } else {
            ""
        };
        let msg = msg
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let body = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
             <title>Not paired</title>\
             <script>(function(){{try{{var k='cmauth-retry',t=+sessionStorage.getItem(k)||0;\
             if(Date.now()-t>10000){{sessionStorage.setItem(k,String(Date.now()));\
             document.documentElement.hidden=true;location.reload();}}}}catch(e){{}}}})();</script>\
             <style>body{{margin:0;font:16px/1.5 -apple-system,system-ui,sans-serif;color:#1f2430;\
             background:#f7f8fa}}main{{max-width:34rem;margin:18vh auto 0;padding:0 20px}}\
             h1{{font-size:20px;margin:0 0 8px}}p{{margin:0 0 10px;color:#4a5263}}\
             code{{font:14px ui-monospace,Menlo,monospace}}\
             .actions{{display:flex;flex-wrap:wrap;gap:12px;margin-top:18px}}\
             .actions a{{display:inline-flex;align-items:center;min-height:44px;\
             padding:0 20px;border-radius:10px;background:#1f7a4d;color:#fff;font-weight:600;\
             text-decoration:none}}a.pair{{background:#e4eaf4;color:#193858}}\
             a:focus-visible{{outline:3px solid #3274c7;outline-offset:3px}}\
             @media(max-height:500px){{main{{margin-top:16px}}}}\
             @media(prefers-color-scheme:dark){{body{{background:#15171c;color:#e6e8ee}}\
             p{{color:#a9b0bf}}a.pair{{background:#293c53;color:#e7f0ff}}}}</style></head><body><main>\
             <h1>This browser is not paired</h1><p>{msg}.</p>\
             <p>Already paired? Opening this page from another app or site can hide the pairing \
             for one load.</p><div class=\"actions\"><a class=\"again\" href=\"\">Try again</a>\
             {pairing_action}</div></main></body></html>"
        );
        Self {
            code: "401 Unauthorized",
            content_type: "text/html; charset=utf-8",
            body: body.into_bytes(),
            headers: Vec::new(),
            stream: None,
        }
    }
    pub fn forbidden(msg: &'static str) -> Self {
        Self {
            code: "403 Forbidden",
            content_type: TEXT_PLAIN,
            body: msg.as_bytes().to_vec(),
            headers: Vec::new(),
            stream: None,
        }
    }
    pub fn method_not_allowed(msg: &'static str) -> Self {
        Self {
            code: "405 Method Not Allowed",
            content_type: TEXT_PLAIN,
            body: msg.as_bytes().to_vec(),
            headers: Vec::new(),
            stream: None,
        }
    }
}

/// A plain GET [`Request`] for `name`/`query` — the shape most routes see. `authenticated`
/// says whether the caller presented a valid token (the paired case), which is what `/file`
/// turns on; everything else ignores it.
pub fn get_request<'a>(name: &'a str, query: &'a str, authenticated: bool) -> Request<'a> {
    Request {
        method: "GET",
        name,
        query,
        body: &[],
        authenticated,
        origin_ok: true,
        masked: false,
    }
}

/// A parsed request handed to a route handler. Reads consume `name`/`query` exactly as
/// before; a WRITE route (#133) additionally gates on POST + [`authenticated`](Self::authenticated)
/// + [`origin_ok`](Self::origin_ok) via [`deny_write`](Self::deny_write).
pub struct Request<'a> {
    pub method: &'a str,
    pub name: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
    /// A valid TOKEN was presented — not merely a same-user loopback peer. This is the
    /// "authenticated" bar a write must clear (#133/#196): it is FALSE on an unpaired
    /// monitor, so a stock binary cannot inject until `claude-monitor --pair` — pairing is
    /// the master switch for the write capability.
    pub authenticated: bool,
    /// The `Host`/`Origin` headers are the monitor's own loopback origin (or absent) —
    /// §3.2 defense-in-depth over #196's auth. A cross-site request carries a foreign
    /// `Origin`; a DNS-rebound one carries a foreign `Host`; both are refused here even if
    /// they somehow held a token.
    pub origin_ok: bool,
    /// What this client is sent is masked (the mask policy, and whether the `Host` is the
    /// loopback; `finish_reply` masks by it). A route that answers from text it does not send — search on the
    /// server (#s278) — asks it of what it reads, or its counts would see a secret the page cannot.
    pub masked: bool,
}

impl Request<'_> {
    /// Gate a write route (#133 §3.2): `None` to proceed, else the exact 4xx to return. A
    /// write requires `POST`, a same-origin request, and an authenticated (token-bearing)
    /// client — in that order, so the reply names the first thing that is wrong.
    pub fn deny_write(&self) -> Option<HttpResponse> {
        self.deny_mutation("POST")
    }

    /// `deny_write` for a route whose write is not a POST — mdrev's note routes close a note with
    /// `PATCH` and remove one with `DELETE` (#270). The same bar in the same order: the method
    /// the route names, a same-origin request, a paired client.
    pub fn deny_mutation(&self, method: &str) -> Option<HttpResponse> {
        if self.method != method {
            ROUTE_REFUSAL.set(Some(RefusedBy::Method));
            return Some(HttpResponse::method_not_allowed(
                "wrong method for this route",
            ));
        }
        if !self.origin_ok {
            ROUTE_REFUSAL.set(Some(RefusedBy::Origin));
            return Some(HttpResponse::forbidden("cross-origin request refused"));
        }
        if !self.authenticated {
            ROUTE_REFUSAL.set(Some(RefusedBy::Token));
            return Some(HttpResponse::unauthorized(
                "this action requires pairing — run `claude-monitor --pair`",
            ));
        }
        None
    }
}

/// The check [`Request::deny_mutation`] refused a request on (#s399), in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefusedBy {
    Method,
    Origin,
    Token,
}

thread_local! {
    /// #s399: which check `deny_mutation` refused this thread's request on, for the gate's stderr
    /// line. A route runs on its connection's own thread, synchronously, so the gate clears this
    /// before the route and reads it after; the route itself sees only its 405, 403 or 401.
    static ROUTE_REFUSAL: std::cell::Cell<Option<RefusedBy>> = const { std::cell::Cell::new(None) };
}

/// A header's value by case-insensitive name (`headers` is the raw block, one per line).
/// #341: whether a request is a browser loading a PAGE — a top-level navigation — rather than the
/// page's own fetch, a probe or a script. `Sec-Fetch-Dest` says so where the browser sends it (every
/// current one, Safari since 16.4); without it, a GET that accepts HTML.
fn is_page_load(method: &str, headers: &str) -> bool {
    if method != "GET" {
        return false;
    }
    match header_value(headers, "sec-fetch-dest") {
        Some(dest) => dest.eq_ignore_ascii_case("document"),
        None => header_value(headers, "accept").is_some_and(|a| a.contains("text/html")),
    }
}

/// #341's stderr line for a refused page load: whether a cookie came and what the browser said the
/// navigation's site was. #s110 adds when, and where the navigation came from — the rest of the
/// fetch metadata, the client's own name for itself and the referrer's ORIGIN — because the owner's
/// log read "no cookie, cross-site" again and again, and nothing in it said which of their visits
/// that was. Never the token: `name` is the path without its query, and a referrer keeps only its
/// origin, since a same-origin one can be the pairing URL with `?token=` in it.
fn refusal_line(now: u64, name: &str, cookie: &str, headers: &str) -> String {
    let h = |name| header_value(headers, name).unwrap_or("-");
    let referrer = header_value(headers, "referer").map_or("-", referrer_origin);
    format!(
        "gate: {} refused a page load of /{name} — {cookie}, sec-fetch-site {}, mode {}, user {}, \
         referrer {referrer}, user-agent {}",
        utc_stamp(now),
        h("sec-fetch-site"),
        h("sec-fetch-mode"),
        h("sec-fetch-user"),
        h("user-agent"),
    )
}

/// #s399's stderr line for a refused WRITE: a request other than a GET the gate refused, or any
/// request a route's [`Request::deny_mutation`] refused. Its form is [`refusal_line`]'s: when, the
/// method and path, the status, which check failed, then the `Host` and `Origin` as sent, the
/// fetch site, the referrer's origin and the user agent. agent-metrics' Manage route (#s648) could
/// not say why a phone's change never reached it, and a 403's two causes, a foreign `Host` and a
/// foreign `Origin`, could not be told apart afterwards. Never the token or a cookie's value: `name`
/// is the path without its query, `why` names the check (and for the token check only whether a
/// cookie came), and a referrer keeps only its origin.
fn refused_write_line(
    now: u64,
    method: &str,
    name: &str,
    code: &str,
    why: &str,
    headers: &str,
) -> String {
    let h = |name| header_value(headers, name).unwrap_or("-");
    let referrer = header_value(headers, "referer").map_or("-", referrer_origin);
    format!(
        "gate: {} refused a {method} to /{name} — {code}, {why}, host {}, origin {}, \
         sec-fetch-site {}, referrer {referrer}, user-agent {}",
        utc_stamp(now),
        h("host"),
        h("origin"),
        h("sec-fetch-site"),
        h("user-agent"),
    )
}

/// What a request's token said, for a refusal line (#341, #350): whether a cookie came and whose.
/// Never its value.
fn token_said(from: Option<TokenFrom>) -> &'static str {
    match from {
        None => "no cookie",
        Some(TokenFrom::Cookie) => "a cookie that did not match",
        // #350: the slot every gated server on this host shared — another server's token.
        Some(TokenFrom::LegacyCookie) => "a legacy cmauth cookie that did not match",
        Some(TokenFrom::Presented) => "a token that did not match",
    }
}

/// Write a refusal line to stderr (#341, #s399). A test build also keeps it, so a case can read
/// the line a real request produced on the listener's own thread.
fn say_refusal(line: String) {
    eprintln!("{line}");
    #[cfg(test)]
    if let Ok(mut said) = SAID_REFUSALS.lock() {
        said.push(line);
    }
}

#[cfg(test)]
static SAID_REFUSALS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A referrer cut to its origin: `scheme://host[:port]`, without path, query or fragment.
fn referrer_origin(referrer: &str) -> &str {
    let host = referrer.find("://").map_or(0, |i| i + 3);
    let end = referrer[host..]
        .find(['/', '?', '#'])
        .map_or(referrer.len(), |i| host + i);
    &referrer[..end]
}

/// Seconds since the Unix epoch as ISO-8601 UTC (`2026-10-14T14:51:35Z`), Howard Hinnant's
/// civil_from_days — the inverse of the engine's `time::epoch_secs`.
fn utc_stamp(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn header_value<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// Hosts other than the loopback that a server trusts as its OWN (#331) — asked with a `Host`
/// value, or an `Origin` without its scheme: `name:port`, or `name` alone on a default port. A
/// monitor served to its tailnet by `tailscale serve` is reached under the machine's tailnet name,
/// and that name is as much its own as `127.0.0.1` is.
pub type HostCheck = std::sync::Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Whether a relay on this machine reaches the server's port now (#s422): `tailscale serve`, which
/// connects from the loopback, so a peer the gate cannot verify may be anyone on the tailnet.
pub type RelayCheck = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// Whether the request's `Host`/`Origin` are the server's own origin at `port`: the write verdict
/// [`foreign_header`] gives, as a yes or no, for the cases that pin it.
#[cfg(test)]
fn origin_ok(headers: &str, port: u16, trusted: Option<&HostCheck>) -> bool {
    foreign_header(headers, port, trusted).is_none()
}

/// Which of `Host` and `Origin` is not the server's own origin at `port`, `Host` first; `None`
/// when both are ours or absent (§3.2). Ours is the loopback, or a host `trusted` says is its own
/// (#331). A foreign `Host` is DNS rebinding (or a name the trusted-hosts list lacks); a foreign
/// `Origin` is a cross-site fetch; either refuses the request's writes. The request records the
/// answer once (#s405), and #s399's refusal line names the header from that same answer.
fn foreign_header(headers: &str, port: u16, trusted: Option<&HostCheck>) -> Option<&'static str> {
    let ours = |raw: &str| {
        let v = raw
            .trim()
            .trim_start_matches("http://")
            .trim_start_matches("https://");
        v == format!("127.0.0.1:{port}")
            || v == format!("localhost:{port}")
            || trusted.is_some_and(|t| t(&v.to_ascii_lowercase()))
    };
    if !header_value(headers, "host").is_none_or(ours) {
        Some("Host")
    } else if !header_value(headers, "origin").is_none_or(ours) {
        Some("Origin")
    } else {
        None
    }
}

/// The listener's access rule (#196 D3b + §4.2). Loopback is a MACHINE boundary, not a
/// USER one: on a shared dev server every local user can reach `127.0.0.1:<port>`, so an
/// unguarded loopback monitor is readable — and, once #195 lands writes, drivable — by
/// anyone with a login. (It is not even purely read-only from the OS's view: `/__reveal`
/// opens Finder on the server.) The gate admits a connection two ways:
///
/// 1. **Same-user loopback**, where the peer's uid is VERIFIABLE. On Linux — the
///    shared-server platform — the peer uid is read from `/proc/net/tcp`; `ssh -L`'s
///    remote end connects as the authenticated user's own sshd child, so a tunnel owner
///    passes with zero ceremony. Where no kernel mechanism exposes a TCP peer's uid
///    (macOS: no `SO_PEERCRED` for TCP, `pcblist` sysctl is fragile fail-open FFI) it
///    cannot verify — see the token.
/// 2. **A valid bearer token** (§4.2). A 256-bit secret in a 0600 file (`pair`), whose
///    same-user guarantee is the FILE PERMISSIONS — identical on every OS. This is what
///    makes a shared **Mac** safe: macOS cannot verify the peer, so a paired monitor
///    REQUIRES the token there and a stranger's request is refused. Comparison is
///    constant-time; the token rides `?token=`, `Authorization: Bearer`, or the
///    `cmauth` cookie.
///
/// Unpaired (no token), the gate is D3b exactly: Linux enforces same-user, macOS admits
/// same-machine (the single-user-Mac assumption). Pairing is what closes the multi-user
/// case. See `design/fleet-pairing.md` §4.2. An unpaired gate that trusts tailnet names refuses
/// a request a relay on this machine brought, whatever the peer (#s417).
#[derive(Clone)]
pub struct AuthGate {
    /// Our effective uid; a loopback peer with this uid is same-user (Linux). `None` when
    /// it could not be read.
    euid: Option<u32>,
    /// The bearer token once paired; empty = unpaired (D3b behavior). Set at most once, from the
    /// start or while the gate runs (#s619).
    token: PairLatch,
    /// Where the host keeps its token, for an unpaired gate that may be paired while it runs
    /// (#s619): a page code redeemed here creates it, and one the host's own pairing command
    /// writes is taken up at the next request. None unless
    /// [`with_turning_on`](Self::with_turning_on) gives it.
    turning_on: Option<std::sync::Arc<dyn TokenFile>>,
    /// Where one-time pairing codes live (#11), when the host offers phone pairing: a PAIRED
    /// gate with this set answers `/pair` and `/api/pair` before deciding anything else.
    pair_codes: Option<std::sync::Arc<std::path::Path>>,
    /// What a refused request is told (#317) — the HOST's words, since the gate is shared: a host
    /// other than the monitor (agent-metrics serves its dashboard through this listener) names
    /// its own way in. [`DEFAULT_REFUSAL`] unless [`with_refusal`](Self::with_refusal) says.
    refusal: &'static str,
    /// The command the pairing page names (#376): the HOST's, as [`refusal`](Self::refusal) is.
    /// [`pairing::DEFAULT_PAIR_COMMAND`](super::pairing::DEFAULT_PAIR_COMMAND) unless
    /// [`with_pair_command`](Self::with_pair_command) says.
    pair_command: &'static str,
    /// Paths a GET may read without passing the gate (#320): bytes that say nothing about the
    /// host, which a device fetches before — or without — being paired. A phone saving the page
    /// to its Home Screen fetches the icon on its own, and may do so without the pairing cookie.
    /// Empty unless [`with_public`](Self::with_public) names them.
    public: &'static [&'static str],
    /// Hosts besides the loopback that this server answers to as its own (#331): `origin_ok`
    /// admits a `Host`/`Origin` this says yes to. None unless
    /// [`with_trusted_hosts`](Self::with_trusted_hosts) gives one.
    trusted_hosts: Option<HostCheck>,
    /// Whether a relay reaches this port (#s422). While one does, an UNPAIRED gate admits no
    /// loopback peer it cannot verify (macOS: every one), since a raw TCP relay brings a
    /// tailnet device's connection in from the loopback with nothing to tell it by. None unless
    /// [`with_relay_check`](Self::with_relay_check) gives one: no relay.
    relay: Option<RelayCheck>,
    /// A PAIRED gate that admits the token alone (#366): the same-user loopback leg is off, so
    /// the owner's own browser needs the cookie too — on Linux as on macOS, where the peer
    /// cannot be verified anyway. Set by `AGENT_MONITOR_TOKEN_ONLY` (any value but `0`) when the
    /// gate is made; it only ever refuses more, and an unpaired gate ignores it until it is
    /// paired (#s619). The browser suite sets it, so a case's unpaired browser is refused on
    /// every platform.
    token_only: bool,
    /// Optional body budgets belong to installed host routes, not default reader paths.
    body_limits: Vec<(&'static str, usize)>,
    /// Pairing a browser from the page (#s618): where page codes live and what shows one on this
    /// machine. None unless [`with_page_pairing`](Self::with_page_pairing) gives them; a PAIRED
    /// gate with it answers `/api/pair/ask` and redeems page codes at `/api/pair`.
    page_pairing: Option<PagePairing>,
}

/// Shows a page code on this machine and nowhere else (#s618): a dialog on its screen. The gate
/// never puts the code in a reply, a log or a notification; what shows it must not either, nor in
/// any process's arguments, which every user of the machine can list.
pub trait CodeDisplay: Send + Sync {
    /// Show `code` (as the person types it, `ABCD-EFGH`) for `secs` seconds, naming the page's
    /// `port` so the person can tell which page asked. True once it is showing; false when it
    /// cannot be shown here, and then the code waits for the host's terminal command instead.
    /// `ignored` is called if the person says they did not ask, which burns the code; never when
    /// the display is withdrawn.
    fn show(&self, code: &str, secs: u64, port: u16, ignored: Box<dyn FnOnce() + Send>) -> bool;
    /// Take down whatever is showing: its code was used, burned or replaced.
    fn withdraw(&self);
}

/// The gate's token, set at most once (#s619, `design/pair-from-the-page.md` §4.6): from the start
/// for a paired gate, or once a running unpaired gate is paired. Every clone of the gate, and every
/// clone the host holds, shares the one latch, so the page, the relay clock and the gate all see
/// the switch at once. A request reads it once and is ruled by that answer throughout.
#[derive(Clone, Default)]
pub struct PairLatch(std::sync::Arc<LatchInner>);

#[derive(Default)]
struct LatchInner {
    token: std::sync::OnceLock<std::sync::Arc<str>>,
    /// Held while the token file is written or read to set the latch, so the page's pairing and a
    /// take-up of the file never race to say which paired the gate (#s619 review).
    turning: std::sync::Mutex<()>,
}

impl PairLatch {
    /// A latch already holding `token`: a gate paired from the start.
    pub fn with_token(token: impl Into<std::sync::Arc<str>>) -> Self {
        let latch = Self::default();
        let _ = latch.0.token.set(token.into());
        latch
    }

    /// Whether the gate is paired now.
    pub fn is_paired(&self) -> bool {
        self.0.token.get().is_some()
    }

    fn token(&self) -> Option<&str> {
        self.0.token.get().map(|t| &**t)
    }

    /// Hold `token` unless a token is held already; true when this call set it. The gate sets it
    /// as it is paired; a host has no use for it but in its tests.
    pub fn set(&self, token: &str) -> bool {
        self.0.token.set(std::sync::Arc::from(token)).is_ok()
    }

    /// The one turn at setting the latch from the token file.
    fn turning(&self) -> std::sync::MutexGuard<'_, ()> {
        self.0.turning.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Where a host keeps its pairing token, for a gate that may be paired while it runs (#s619). The
/// file is the root of trust (its mode makes it this user's): the gate holds what the file holds,
/// never a token of its own making.
pub trait TokenFile: Send + Sync {
    /// The token the file holds now, if it holds one. Read afresh each time: the host's own
    /// pairing command may have written it since.
    fn read(&self) -> Option<String>;
    /// The file's token, created (mode 0600) only where none is there, and whole or not at all:
    /// two pairings at once end with one token.
    fn read_or_create(&self) -> std::io::Result<String>;
    /// Said once, as the gate turns paired.
    fn turned_on(&self, how: TurnedOn);
}

/// What paired a running gate (#s619).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnedOn {
    /// A code shown on this machine, typed into its page.
    FromThePage,
    /// The token file appeared: the host's own pairing command wrote it.
    ByTheFile,
}

/// The page codes' file, their display, and the host's terminal command, together.
#[derive(Clone)]
struct PagePairing {
    codes: std::sync::Arc<std::path::Path>,
    display: std::sync::Arc<dyn CodeDisplay>,
    code_command: &'static str,
}

/// One pairing request's view of page pairing: whether it came as this machine's own
/// ([`local_asker`]), the port it reached, and whether its code came from a link (`?from=link`),
/// which is a phone's code and never judged against a page code.
#[derive(Clone, Copy)]
struct PageCall<'a> {
    pairing: &'a PagePairing,
    local: bool,
    port: u16,
    from_link: bool,
}

/// #s618: whether a pairing request came to the loopback as this machine's own, the only kind that
/// may ask for a page code or redeem one: a loopback peer; a `Host` that is this server's own
/// loopback name and port (present: a browser always sends one); an `Origin` that is its own, or
/// none; no relay's headers; and the header section whole, with no line past the cap left unread
/// (a header there, an `Origin` say, is not checked). A phone over the tailnet keeps its own codes.
fn local_asker(
    peer: Option<std::net::SocketAddr>,
    headers: &str,
    port: u16,
    headers_whole: bool,
    any_past_cap: bool,
) -> bool {
    peer.is_some_and(|p| p.ip().is_loopback())
        && headers_whole
        && !any_past_cap
        && !came_through_a_relay(headers)
        && header_value(headers, "host").is_some()
        && foreign_header(headers, port, None).is_none()
}

/// The refusal a gate gives when its host sets none — the monitor's own.
pub const DEFAULT_REFUSAL: &str =
    "not paired — run `agent-monitor --pair` and open the printed URL";

/// The gate's ruling on one request.
pub(crate) enum Access {
    /// Admitted; no cookie to set (same-user, or the token already arrived as a cookie).
    Ok,
    /// Admitted via a `?token=`/header token — set the `cmauth` cookie so the browser's
    /// subsequent same-origin requests carry it without the secret in the URL.
    OkSetCookie,
    /// Refused.
    Denied,
}

impl AuthGate {
    /// The same-user gate for a loopback server, unpaired (D3b): read our euid at bind.
    pub fn same_user() -> Self {
        Self {
            euid: current_euid(),
            token: PairLatch::default(),
            turning_on: None,
            pair_codes: None,
            refusal: DEFAULT_REFUSAL,
            pair_command: super::pairing::DEFAULT_PAIR_COMMAND,
            public: &[],
            trusted_hosts: None,
            relay: None,
            token_only: token_only_from_env(),
            body_limits: Vec::new(),
            page_pairing: None,
        }
    }

    /// The paired gate: same-user OR the given bearer token (§4.2) — the token alone when
    /// `AGENT_MONITOR_TOKEN_ONLY` is set (#366).
    pub fn with_token(token: impl Into<std::sync::Arc<str>>) -> Self {
        Self {
            euid: current_euid(),
            token: PairLatch::with_token(token),
            turning_on: None,
            pair_codes: None,
            refusal: DEFAULT_REFUSAL,
            pair_command: super::pairing::DEFAULT_PAIR_COMMAND,
            public: &[],
            trusted_hosts: None,
            relay: None,
            token_only: token_only_from_env(),
            body_limits: Vec::new(),
            page_pairing: None,
        }
    }

    /// Give one installed route a bounded request body budget (at most 16 MiB).
    /// This does not change any other host or path, and does not weaken authentication.
    pub fn with_body_limit(mut self, route: &'static str, bytes: usize) -> Result<Self> {
        anyhow::ensure!(
            !route.is_empty() && !route.contains(['?', '#', '\0']) && !route.starts_with('/'),
            "Body limit requires an exact relative route name"
        );
        anyhow::ensure!(
            bytes > 0 && bytes <= 16 * 1024 * 1024,
            "Route body limit must be between 1 byte and 16 MiB"
        );
        self.body_limits.retain(|(existing, _)| *existing != route);
        self.body_limits.push((route, bytes));
        Ok(self)
    }

    /// Tell a refused request `text` instead of the monitor's own words (#317): the gate is shared,
    /// and a host names its own way in.
    pub fn with_refusal(mut self, text: &'static str) -> Self {
        self.refusal = text;
        self
    }

    /// Let a GET of any of `paths` through without a token or a same-user peer (#320). For
    /// static bytes that carry nothing of the host — an icon, a manifest — and nothing else: a
    /// path named here is answered to anyone who can reach the listener.
    pub fn with_public(mut self, paths: &'static [&'static str]) -> Self {
        self.public = paths;
        self
    }

    /// Trust `check`'s hosts as this server's own (#331), beside the loopback: a monitor that
    /// `tailscale serve` relays to its tailnet is reached under the machine's tailnet name, and
    /// every route that asks `origin_ok` (reading a file, every write) refused it as foreign.
    pub fn with_trusted_hosts(mut self, check: HostCheck) -> Self {
        self.trusted_hosts = Some(check);
        self
    }

    /// Ask `check` whether a relay reaches this port (#s422, the owner's choice on #s419): while
    /// one does, an unpaired gate refuses every loopback peer it cannot verify, so the monitor must
    /// be paired to be read at all, the machine's own browser included.
    pub fn with_relay_check(mut self, check: RelayCheck) -> Self {
        self.relay = Some(check);
        self
    }

    /// The unverifiable loopback leg of an unpaired gate: admitted only while no relay reaches
    /// the port (#s422). A paired gate never admits it.
    fn unverified_admits(&self, held: Option<&str>) -> bool {
        if held.is_some() {
            return false;
        }
        let relayed = self.relay.as_ref().is_some_and(|relayed| relayed());
        if relayed {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!(
                    "a relay reaches this unpaired server's port, so a connection it cannot \
                     verify is refused until it is paired (#s422)"
                );
            }
        }
        !relayed
    }

    /// The command the pairing page tells a person to run (#376), for a host other than the
    /// monitor. Plain words only (letters, digits, space and `. _ / -`), so the page needs no
    /// escaping; anything else is a programming error.
    pub fn with_pair_command(mut self, command: &'static str) -> Self {
        assert!(
            super::pairing::plain_command(command),
            "a pairing command is plain words: {command:?}"
        );
        self.pair_command = command;
        self
    }

    /// Offer one-time phone pairing (#11) from the codes file at `path` — a no-op on an unpaired
    /// gate, which has no token to hand out and no need of one.
    pub fn with_pair_codes(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.pair_codes = Some(std::sync::Arc::from(path.into().into_boxed_path()));
        self
    }

    /// Offer pairing a browser from the page (#s618, `design/pair-from-the-page.md`): a browser on
    /// this machine asks (`POST /api/pair/ask`), `display` shows a code on this machine only, and
    /// the person types it into the page, which `/api/pair` swaps for the cookie. Where it cannot
    /// show one, the code waits for `code_command` (the host's, plain words as
    /// [`with_pair_command`](Self::with_pair_command)'s) in a terminal on the machine. Page codes
    /// live at `path`, apart from phone codes. Only a request that came to the loopback as the
    /// machine's own may ask or redeem one. A no-op on an unpaired gate, and without
    /// [`with_pair_codes`](Self::with_pair_codes), whose routes it shares.
    pub fn with_page_pairing(
        mut self,
        path: impl Into<std::path::PathBuf>,
        display: std::sync::Arc<dyn CodeDisplay>,
        code_command: &'static str,
    ) -> Self {
        assert!(
            super::pairing::plain_command(code_command),
            "a pairing command is plain words: {code_command:?}"
        );
        self.page_pairing = Some(PagePairing {
            codes: std::sync::Arc::from(path.into().into_boxed_path()),
            display,
            code_command,
        });
        self
    }

    /// Test constructor: a FOREIGN euid, so the same-user leg is deterministically false
    /// on every platform (a real connection from the test process would otherwise pass
    /// same-user on Linux and make a deny assertion platform-dependent).
    #[cfg(test)]
    fn for_test(token: Option<&str>) -> Self {
        Self {
            euid: Some(u32::MAX), // never a real uid → same-user never matches
            token: token.map(PairLatch::with_token).unwrap_or_default(),
            turning_on: None,
            pair_codes: None,
            refusal: DEFAULT_REFUSAL,
            pair_command: super::pairing::DEFAULT_PAIR_COMMAND,
            public: &[],
            trusted_hosts: None,
            relay: None,
            token_only: false,
            body_limits: Vec::new(),
            page_pairing: None,
        }
    }

    /// Whether a token is configured (the binary uses this to decide the pre-pair
    /// warning and whether to print a tokened URL).
    pub fn is_paired(&self) -> bool {
        self.token.is_paired()
    }

    /// The gate's latch (#s619): the host reads it to know when a running gate has been paired
    /// (the page it serves, its relay clock).
    pub fn latch(&self) -> PairLatch {
        self.token.clone()
    }

    /// Let this gate be paired while it runs (#s619, `design/pair-from-the-page.md` §4.6), with the
    /// host's token `file`. Unpaired, it then answers `/pair`, `/api/pair/ask` and `/api/pair` to
    /// this machine's own requests, for page codes only (which need
    /// [`with_page_pairing`](Self::with_page_pairing)): the confirmed code creates the token file
    /// and the gate requires the token from that moment, with no restart. A token file the host's
    /// own pairing command writes is taken up at the next request. A no-op on a gate paired from
    /// the start.
    pub fn with_turning_on(mut self, file: std::sync::Arc<dyn TokenFile>) -> Self {
        self.turning_on = Some(file);
        self
    }

    /// Whether a refused page load is offered pairing: a paired gate with phone codes offers it to
    /// anyone; an unpaired gate that may be paired while it runs (#s619) only to this machine's own
    /// request, the only one its pairing routes answer.
    fn offers_pairing(&self, held: Option<&str>, local: bool) -> bool {
        if held.is_some() {
            self.pair_codes.is_some()
        } else {
            local && self.turning_on.is_some() && self.page_pairing.is_some()
        }
    }

    /// While unpaired, take up a token the host's file holds now (#s619): its own pairing command
    /// (`agent-monitor --pair`) wrote it, and opens the page with it at once, so the request that
    /// brings it must find the gate paired.
    fn take_up_the_file(&self) {
        if self.token.is_paired() {
            return;
        }
        let Some(file) = self.turning_on.as_ref() else {
            return;
        };
        // After a pairing from the page that is writing the file and setting the latch, never
        // between the two.
        let _turn = self.token.turning();
        if self.token.is_paired() {
            return;
        }
        if let Some(token) = file.read().filter(|t| !t.is_empty()) {
            if self.token.set(&token) {
                file.turned_on(TurnedOn::ByTheFile);
            }
        }
    }

    /// Rule on a request. `peer`/`local` are the accepted stream's ends; `presented` is the
    /// token extracted from the request (query/header/cookie), and `from_cookie` says it
    /// arrived as a cookie already (so no Set-Cookie is needed).
    #[cfg(test)]
    fn decide(
        &self,
        peer: std::net::SocketAddr,
        local: std::net::SocketAddr,
        presented: Option<&str>,
        from_cookie: bool,
    ) -> Access {
        self.decide_held(self.token.token(), peer, local, presented, from_cookie)
    }

    /// `decide` (the tests' entry) against `held`, the token the gate held when the request's
    /// ruling began (#s619): the latch can be set while a request is ruled on, and every step of
    /// one ruling must see the same answer, or a request could pass the unpaired leg and then skip
    /// the unpaired gate's relay check.
    fn decide_held(
        &self,
        held: Option<&str>,
        peer: std::net::SocketAddr,
        local: std::net::SocketAddr,
        presented: Option<&str>,
        from_cookie: bool,
    ) -> Access {
        // A valid token admits regardless of peer identity (the phone/remote path, and
        // the shared-Mac path). Constant-time compare: loopback is where timing leaks.
        if let (Some(tok), Some(p)) = (held, presented) {
            if ct_eq(tok.as_bytes(), p.as_bytes()) {
                return if from_cookie {
                    Access::Ok
                } else {
                    Access::OkSetCookie
                };
            }
        }
        // Else the same-user loopback leg (D3b). Non-loopback never bypasses.
        if !peer.ip().is_loopback() {
            return Access::Denied;
        }
        // A paired gate told to admit the token alone has no same-user leg (#366).
        if self.token_only && held.is_some() {
            return Access::Denied;
        }
        let same_user = match (peer, local) {
            (std::net::SocketAddr::V4(p), std::net::SocketAddr::V4(l)) => {
                match peer_uid_v4(*p.ip(), p.port(), *l.ip(), l.port()) {
                    Some(uid) => self.euid == Some(uid),
                    // Unverifiable: same-machine ONLY when unpaired, and only while no relay
                    // brings other machines' connections in from the loopback (#s422). A paired
                    // monitor on macOS refuses an unverifiable peer that lacks the token — the
                    // whole point of pairing a shared Mac.
                    None => self.unverified_admits(held),
                }
            }
            // v6 loopback: unverified; same-machine only when unpaired and unrelayed (#s422).
            _ => self.unverified_admits(held),
        };
        if same_user {
            Access::Ok
        } else {
            Access::Denied
        }
    }
}

/// Whether `presented` is `held`, the gate's token, compared in constant time: the
/// "authenticated" test a WRITE needs (#133), STRICTER than [`AuthGate::decide_held`]: same-user
/// loopback admits a READ but never a write. Always false on an unpaired gate (no token).
fn token_matches(held: Option<&str>, presented: Option<&str>) -> bool {
    matches!((held, presented), (Some(t), Some(p)) if ct_eq(t.as_bytes(), p.as_bytes()))
}

/// Constant-time byte compare — no early exit, so a near-miss token cannot be timed out
/// character by character over loopback.
pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// A fresh 256-bit token as lowercase hex, from `/dev/urandom` (never time/pid-derived).
/// `None` if the OS RNG is unreadable — the caller then stays unpaired rather than mint a
/// weak secret.
pub fn mint_token() -> Option<String> {
    use std::io::Read;
    let mut buf = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut buf)
        .ok()?;
    Some(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// `AGENT_MONITOR_TOKEN_ONLY` (any value but `0`): a paired gate admits the token alone (#366).
fn token_only_from_env() -> bool {
    std::env::var_os("AGENT_MONITOR_TOKEN_ONLY").is_some_and(|v| v != "0")
}

/// Our effective uid, dependency-free. Linux: the effective field of `/proc/self/status`'s
/// `Uid:` line (`real eff saved fs`). Elsewhere unused (the gate admits loopback there).
fn current_euid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|l| {
        let rest = l.strip_prefix("Uid:")?;
        rest.split_whitespace().nth(1)?.parse().ok()
    })
}

/// The uid owning the loopback TCP socket whose local end is `peer` and remote end is
/// `local` (i.e. the CLIENT socket of a connection into our listener), from
/// `/proc/net/tcp`. `None` when the file is absent (non-Linux) or the row is not found.
fn peer_uid_v4(
    peer_ip: std::net::Ipv4Addr,
    peer_port: u16,
    local_ip: std::net::Ipv4Addr,
    local_port: u16,
) -> Option<u32> {
    let contents = std::fs::read_to_string("/proc/net/tcp").ok()?;
    find_peer_uid(&contents, peer_ip, peer_port, local_ip, local_port)
}

/// Pure `/proc/net/tcp` matcher — the client socket's row has `local_address` == the
/// connection's peer end and `rem_address` == our listener end; its `uid` column is the
/// connecting user. Split out so the byte-order parsing is unit-testable on synthetic
/// text (the address hex is the in-memory u32, little-endian per octet; the port is
/// big-endian hex).
fn find_peer_uid(
    contents: &str,
    peer_ip: std::net::Ipv4Addr,
    peer_port: u16,
    local_ip: std::net::Ipv4Addr,
    local_port: u16,
) -> Option<u32> {
    for line in contents.lines().skip(1) {
        let mut f = line.split_whitespace();
        let (Some(local_hex), Some(rem_hex)) = (f.nth(1), f.next()) else {
            continue;
        };
        // Fields after rem_address: st, tx:rx, tr:tm, retrnsmt, uid → uid is 4 past it.
        let uid = f.nth(4).and_then(|u| u.parse::<u32>().ok());
        if parse_proc_addr(local_hex) == Some((peer_ip, peer_port))
            && parse_proc_addr(rem_hex) == Some((local_ip, local_port))
        {
            return uid;
        }
    }
    None
}

/// `RRRRRRRR:PPPP` from `/proc/net/tcp` → (v4 addr, port). The address is a u32 whose
/// bytes are the octets in memory order (little-endian on the platforms Linux runs
/// here), so octet `i` is hex pair `3 - i`; the port is plain big-endian hex.
fn parse_proc_addr(field: &str) -> Option<(std::net::Ipv4Addr, u16)> {
    let (addr_hex, port_hex) = field.split_once(':')?;
    if addr_hex.len() != 8 {
        return None;
    }
    let mut octets = [0u8; 4];
    for i in 0..4 {
        let pair = &addr_hex[(3 - i) * 2..(3 - i) * 2 + 2];
        octets[i] = u8::from_str_radix(pair, 16).ok()?;
    }
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    Some((std::net::Ipv4Addr::from(octets), port))
}

/// A minimal read-only loopback HTTP listener whose ROUTING is the caller's (#98 §6.6:
/// "the listener takes a handler"). `port` 0 picks an ephemeral port; a host wanting a
/// stable address passes its own. Returns the bound port; the accept loop runs on a
/// detached thread (dies with the process). One listener implementation for `--html` and
/// every host, so a header fix lands everywhere at once.
/// A route handler: `(path, query) -> reply`. Shared by the listener and any host chaining
/// its own routes in front of [`service_routes`].
pub type RouteHandler = std::sync::Arc<dyn Fn(&Request) -> HttpResponse + Send + Sync>;

pub fn spawn_listener(port: u16, handler: RouteHandler) -> Result<u16> {
    spawn_listener_gated(port, handler, AuthGate::same_user())
}

/// [`spawn_listener`] with an explicit access gate (#196 D3b). `spawn_listener` is this
/// with the same-user gate — the safe default every server wants on a shared machine.
pub fn spawn_listener_gated(port: u16, handler: RouteHandler, gate: AuthGate) -> Result<u16> {
    spawn_streaming_listener_gated(
        port,
        std::sync::Arc::new(move |request| handler(request).into()),
        gate,
    )
}

/// A streaming handler is separate from the original RouteHandler source contract.
pub type StreamingRouteHandler = std::sync::Arc<dyn Fn(&Request) -> HttpReply + Send + Sync>;

/// Bind the same authenticated loopback listener with additive SSE support.
pub fn spawn_streaming_listener_gated(
    port: u16,
    handler: StreamingRouteHandler,
    gate: AuthGate,
) -> Result<u16> {
    spawn_listener_until(port, handler, gate, None)
}

/// The listener itself. With a `stop` (#s529, [`ListenerStop`]) its loop ends at the first
/// accept once the stop is set, closes its port and then drops its handler, so whoever sees the
/// handler gone finds the port closed too; without one it runs for the process's life. It closes
/// its own descriptor only: a copy of the socket held elsewhere keeps the port listening until
/// that copy goes too (#s656), as a child process does that inherited it (on macOS std marks a
/// new socket close-on-exec only after creating it, so a process spawned by another thread in
/// between keeps it for its life).
fn spawn_listener_until(
    port: u16,
    handler: StreamingRouteHandler,
    gate: AuthGate,
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<u16> {
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", port)).context("bind loopback HTTP server")?;
    spawn_listener_on(listener, handler, gate, stop)
}

/// [`spawn_listener_until`] on a listener already bound, so a test can keep a copy of its socket.
fn spawn_listener_on(
    listener: std::net::TcpListener,
    handler: StreamingRouteHandler,
    gate: AuthGate,
    stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<u16> {
    let port = listener.local_addr()?.port();
    let gate = std::sync::Arc::new(gate);
    std::thread::Builder::new()
        .spawn(move || {
            let mut handle = move |stream| {
                let handler = handler.clone();
                let gate = gate.clone();
                // Builder, not thread::spawn: at the thread ceiling spawn returns Err
                // instead of panicking — a panic here would unwind the accept loop and
                // drop the listener, closing the port while the process lives on. On
                // Err the closure (and its stream) is dropped without running.
                std::thread::Builder::new()
                    .spawn(move || {
                        let _ = serve_connection(stream, &*handler, &gate);
                    })
                    .map(|_| ())
            };
            accept_loop(
                || listener.accept().map(|(stream, _)| stream),
                || {
                    stop.as_ref()
                        .is_some_and(|stop| stop.load(std::sync::atomic::Ordering::SeqCst))
                },
                &mut handle,
                |error| {
                    use std::io::Write;
                    // writeln, not eprintln: a closed stderr pipe (EPIPE) must not panic
                    // this thread and take the listener down with it.
                    let _ = writeln!(std::io::stderr(), "loopback listener: {error}");
                },
            );
            // Stopped: the port closes before the handler goes.
            drop(listener);
            drop(handle);
        })
        .context("spawn loopback listener thread")?;
    Ok(port)
}

/// The accept loop behind injectable accept, handle and error log, so a test can drive its
/// error paths and count the lines they say. Neither an accept error nor a refused thread
/// may spin or kill the loop: at the fd/thread ceiling both fail instantly, and a tight
/// retry burns a core forever without recovering. Back off (50 ms doubling to 1 s) until a
/// connection is served. Say one line per error streak: the quiet second is measured from
/// the END of the backoff sleep, so a sustained ceiling stays at one line, while a new
/// streak after a quiet second says its own — a listener that hits the ceiling again after
/// hours idle is seen. It returns once `stopped` answers true after an accept (#s529), whatever
/// that accept brought: the stop's own wake-up connection is dropped unserved.
fn accept_loop(
    accept: impl FnMut() -> std::io::Result<std::net::TcpStream>,
    stopped: impl Fn() -> bool,
    handle: impl FnMut(std::net::TcpStream) -> std::io::Result<()>,
    say: impl FnMut(&std::io::Error),
) {
    accept_loop_timed(
        accept,
        stopped,
        handle,
        say,
        std::time::Duration::from_millis(50),
        std::time::Duration::from_secs(1),
        std::time::Duration::from_secs(1),
    )
}

/// The loop with its three bounds injectable: the first backoff sleep, its cap, and the
/// quiet window that starts a new log line. A test drives the same logic in milliseconds.
fn accept_loop_timed(
    mut accept: impl FnMut() -> std::io::Result<std::net::TcpStream>,
    stopped: impl Fn() -> bool,
    mut handle: impl FnMut(std::net::TcpStream) -> std::io::Result<()>,
    mut say: impl FnMut(&std::io::Error),
    first_backoff: std::time::Duration,
    max_backoff: std::time::Duration,
    quiet_window: std::time::Duration,
) {
    let mut backoff = first_backoff;
    let mut said = false;
    let mut last_error = std::time::Instant::now();
    loop {
        let accepted = accept();
        if stopped() {
            return;
        }
        match accepted.and_then(&mut handle) {
            Ok(()) => {
                backoff = first_backoff;
            }
            Err(error) => {
                // One line per streak, measured from the end of the backoff sleep: at the
                // cap the sleep itself spans the quiet window, so measuring from before it
                // would say a line every second for as long as the ceiling holds. Success
                // never re-arms `said`: a streak that ends in a success under a second
                // after its last error must not swallow the next streak's line.
                let quiet = last_error.elapsed() >= quiet_window;
                if !said || quiet {
                    say(&error);
                    said = true;
                }
                std::thread::sleep(backoff);
                last_error = std::time::Instant::now();
                backoff = (backoff * 2).min(max_backoff);
            }
        }
    }
}

/// Parse a `k=v&…` query string value for `key` (already past the `?`).
pub fn query_get<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then_some(v)
    })
}

/// Decode a `%XX`-percent-encoded string (the reveal path arrives via
/// `encodeURIComponent`). Unknown/short escapes are passed through literally.
pub(super) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `cmauth` cookie's max age — the browser cap (400 days). A SESSION cookie would die
/// with the browser and the owner's plain bookmark would 401 the next morning, which reads
/// as "the monitor broke".
const COOKIE_MAX_AGE_SECS: u64 = 400 * 24 * 3600;

/// The name every gate used for its cookie until #350, still READ so a browser or phone paired
/// before it is not logged out by the upgrade (it admits only when it carries this gate's token).
const LEGACY_COOKIE: &str = "cmauth";

/// The pairing cookie's NAME for a gate holding `token` (#350): `cmauth-` and the first eight hex
/// digits of the token's SHA-256. A cookie is scoped to a HOST, not a port, so every gated server
/// on 127.0.0.1 used to share one `cmauth` slot and pairing one replaced another's — the owner was
/// told the monitor was not paired because agent-metrics' `serve --phone` (this gate since #317,
/// with a token of its own) had set it last. Named for the token, servers that share one (the two
/// monitors, deliberately) share the cookie, and no other server can overwrite it. Thirty-two
/// bits of a digest name the slot and say nothing usable about the token.
fn cookie_name(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    let hex: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{LEGACY_COOKIE}-{hex}")
}

/// The `Set-Cookie` line that pairs a browser with the gate holding `token`.
fn set_cookie_line(token: &str) -> String {
    format!(
        "Set-Cookie: {}={token}; Path=/; Max-Age={COOKIE_MAX_AGE_SECS}; HttpOnly; SameSite=Strict\r\n",
        cookie_name(token)
    )
}

/// The largest POST body the server will read (#133): a prompt, not a payload.
const MAX_BODY_BYTES: usize = 64 * 1024;

/// The largest body a request to one of the session service's routes may carry (#s426): mdrev's
/// `hold` takes a whole document, its `resolve` as much as the viewer puts in one call (#s1428),
/// every other route 64 KiB. A body over it is refused with 413, never cut. A host that mounts the
/// route table enforces it before the route reads the body, as the monitor's listener does; the
/// monitor's own routes add theirs (`routes::body_limit`).
pub fn service_body_limit(route: &str) -> usize {
    match route {
        "api/mdrev/hold" => super::mdrev::HOLD_BODY_LIMIT,
        // The pane's address, and the one a tab of its own and a phone's review sheet mount on.
        "api/mdrev/resolve" | "api/mdrev-review/resolve" => super::mdrev::RESOLVE_BODY_LIMIT,
        _ => MAX_BODY_BYTES,
    }
}

/// How long a connection may stay silent while its request line, headers or body are read.
/// A browser preconnect or a phone suspended behind a relay holds its socket open without
/// sending a byte; unbounded, each one keeps a thread and two descriptors for the life of
/// the process, until the fd table is full and no child can spawn.
const REQUEST_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long one write of a buffered reply held in RAM may block. A peer that stops reading
/// (a suspended phone, a relay gone to a zero window) otherwise pins the writer thread AND
/// the whole multi-MB body it holds. SSE keeps a shorter bound; a streamed disk download,
/// which holds no body in RAM, keeps a much longer one (see the write-timeout match below).
const RESPONSE_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long one write of a streamed disk download may wait for progress. The bound is per
/// send, not per transfer: a reader paused for minutes (a locked phone, Chrome's paused
/// download) resumes where it left off, while a peer stuck at a zero window forever is
/// released instead of holding a thread and three descriptors — the socket, its read
/// clone and the open file — for the life of the process.
const STREAM_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// The largest artifact `/file` will hand over. The route exists so a click can SHOW a file
/// the agent touched; anything bigger is a download, and the page falls back to revealing it
/// Whether a candidate containment root is so broad that admitting it says nothing.
///
/// Containment is meant to answer "does a session shown on this page explain that path". It
/// stops answering that the moment a root is `$HOME` or an ancestor of it, because then every
/// file the user owns is "explained". That is not hypothetical: **20 of 139 sessions on the
/// machine this was found on record `cwd == $HOME`** — QoderWork files its scheduled
/// automation there — so `$HOME` was a hosted root and `~/.zshrc` passed containment.
///
/// A session whose cwd is `$HOME` still contributes its transcript directory, which is
/// specific to it. It just no longer donates the home directory to every other session.
fn too_broad(root: &Path) -> bool {
    crate::discover::home_dir()
        .and_then(|h| h.canonicalize().ok())
        .is_some_and(|home| home.starts_with(root))
}

/// in the file manager rather than pulling 200 MB through a viewer.
pub(super) const MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;

/// Why a byte-reading route will not serve a path ([`SessionService::serve_decision`], #s7). The
/// page tells a reader which, in words: "it may be gone, or outside what this monitor may read"
/// was the one sentence for all of them, and the owner's file was neither gone nor outside
/// anything they had chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unservable {
    /// No stamp of this server's for this path: the page never offered it. Says nothing more.
    NotOffered,
    /// Offered, and no longer there — moved or deleted after the session named it.
    Gone,
    /// Offered, and gone with the Claude worktree it lived in (`<repo>/.claude/worktrees/<name>/`),
    /// which was removed after the session — the usual end of a worktree whose work merged (#s24,
    /// the owner: "just say it's gone", naming the worktree; nothing else is shown in its place).
    WorktreeRemoved(String),
    /// There, and a directory or something else with no bytes to show.
    NotAFile,
    /// There, and outside the ceiling.
    Refused(Refusal),
}

/// Which ceiling refused, so the reply can say where it is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The render allowlist (`render-policy.json`) names no directory above it.
    Allowlist,
    /// `offered`, with no allowlist: no session this monitor shows works where the file is.
    NoSession,
    /// The render policy is `never`.
    Never,
}

impl Unservable {
    /// The reply `/file` gives, in words a page can show as they are.
    pub(crate) fn response(self) -> HttpResponse {
        match self {
            Unservable::NotOffered => HttpResponse::not_found("no such path"),
            Unservable::Gone => artifact_refused(
                "410 Gone",
                "The file is no longer there: it was moved or deleted after the session named it.",
            ),
            // The page words its own sentence (it names the path), so the worktree also rides a
            // header — restricted to a name's characters, since it came from a transcript.
            Unservable::WorktreeRemoved(name) => {
                let mut headers = artifact_headers();
                let safe: String = name
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                    .collect();
                headers.push(format!("X-Gone-Worktree: {safe}"));
                HttpResponse {
                    code: "410 Gone",
                    content_type: TEXT_PLAIN,
                    body: format!(
                        "The worktree {name} was removed after the session, and this file went \
                         with it."
                    )
                    .into_bytes(),
                    headers,
                    stream: None,
                }
            }
            Unservable::NotAFile => artifact_refused("415 Unsupported Media Type", "not a file"),
            Unservable::Refused(Refusal::Allowlist) => artifact_refused(
                "403 Forbidden",
                "This monitor reads files only under the directories its render policy names \
                 (render-policy.json in its state directory), and this file is outside them.",
            ),
            Unservable::Refused(Refusal::NoSession) => artifact_refused(
                "403 Forbidden",
                "This monitor reads files only where a session it shows works (its directory, \
                 project or scratch), and this file is outside them. A render-policy.json \
                 allowlist in its state directory can name wider directories.",
            ),
            Unservable::Refused(Refusal::Never) => artifact_refused(
                "403 Forbidden",
                "This monitor's render policy is never: it shows no local file.",
            ),
        }
    }
}

/// The Claude worktree a gone path lived in, when that whole worktree is gone: the `<name>` of a
/// `<repo>/.claude/worktrees/<name>/…` path whose `<repo>/.claude/worktrees/<name>` no longer
/// exists. `None` for any other path, and for a file deleted from a worktree that is still there.
fn removed_worktree(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let (repo, rest) = text.split_once("/.claude/worktrees/")?;
    let name = rest.split('/').next().filter(|n| !n.is_empty())?;
    let root = Path::new(repo).join(".claude/worktrees").join(name);
    (!root.exists()).then(|| name.to_string())
}

/// The raster image types `/file` will serve as images. Deliberately no `image/svg+xml`: an
/// SVG is a script host, and this page's origin holds the monitor's cookie.
pub(super) fn raster_type(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        // #275: a raster format every engine this page targets draws. The page's own list
        // (`RASTER_FILE`, shared/capabilities.js) offered it as an image while this served it as
        // a download.
        "avif" => "image/avif",
        _ => return None,
    })
}

/// A `Content-Disposition` filename that cannot break out of the header: the basename, with
/// quotes, backslashes and control characters (CR/LF above all) dropped. A downloaded file is
/// named by a path the SESSION recorded, not by anything the server chose, so the sanitizing
/// belongs here rather than in a caller's assumption.
pub(super) fn download_name(path: &Path) -> String {
    let base = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download");
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    if cleaned.is_empty() {
        "download".to_string()
    } else {
        cleaned
    }
}

/// Hardening headers for every `/file` reply: never let the browser re-sniff the type we
/// chose, and run the response under an empty sandbox origin even if one slipped through.
pub(super) fn artifact_headers() -> Vec<String> {
    vec![
        "X-Content-Type-Options: nosniff".to_string(),
        "Content-Security-Policy: sandbox".to_string(),
    ]
}

/// A request whose body was over its route's bound — refused, never truncated (#270).
fn too_large() -> HttpResponse {
    HttpResponse {
        code: "413 Content Too Large",
        content_type: TEXT_PLAIN,
        body: b"request body too large".to_vec(),
        headers: Vec::new(),
        stream: None,
    }
}

/// A refusal the PAGE can act on: the status tells it whether to offer "reveal in Finder"
/// instead, and the body is the reason to show.
fn artifact_refused(code: &'static str, why: &'static str) -> HttpResponse {
    HttpResponse {
        code,
        content_type: TEXT_PLAIN,
        body: why.as_bytes().to_vec(),
        headers: artifact_headers(),
        stream: None,
    }
}

fn serve_connection<R: Into<HttpReply>>(
    stream: std::net::TcpStream,
    handler: &(dyn Fn(&Request) -> R + Send + Sync),
    gate: &AuthGate,
) -> std::io::Result<()> {
    serve_connection_timed(
        stream,
        handler,
        gate,
        REQUEST_READ_TIMEOUT,
        RESPONSE_WRITE_TIMEOUT,
    )
}

/// `serve_connection` with the socket bounds passed in, so a test can watch a timeout fire
/// without waiting out the production duration — and without a process-wide override that
/// would shorten every other test's server at once.
fn serve_connection_timed<R: Into<HttpReply>>(
    mut stream: std::net::TcpStream,
    handler: &(dyn Fn(&Request) -> R + Send + Sync),
    gate: &AuthGate,
    read_timeout: std::time::Duration,
    write_timeout: std::time::Duration,
) -> std::io::Result<()> {
    use std::io::{BufRead, BufReader, Read, Write};
    // A timeout closes the connection: the read or write returns Err, this function ends,
    // the thread ends, and both descriptors drop. The clone shares the socket's options.
    stream.set_read_timeout(Some(read_timeout))?;
    stream.set_write_timeout(Some(write_timeout))?;
    // Read the request line + headers (bounded — a monitor request is tiny; an 8 KiB cap
    // keeps a hostile peer from streaming forever).
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut headers = String::new();
    // #s417: past the cap a header is not kept, but a relay writes its own headers after the
    // client's (Go's proxy: `Host`, `User-Agent`, then the rest sorted by name), so a client could
    // push them past the cap with one long header. The rest are read, to a second bound, for
    // whether a relay's header is among them; more than that past the cap counts as relayed. (The
    // line that crosses the cap is kept whole, so a long last header is no hiding place: every
    // line after it is still read.)
    let mut past_cap = 0usize;
    let mut relayed_past_cap = false;
    // Whether the header section ended with its blank line. One cut short (the peer closed its
    // side, or the last line has no newline) may be missing a relay's headers, which come late: a
    // client behind a relay that cancels mid-headers leaves exactly that (#s417).
    let mut headers_whole = false;
    loop {
        let mut h = String::new();
        let n = reader.read_line(&mut h)?;
        if n == 0 {
            break;
        }
        if h == "\r\n" || h == "\n" {
            headers_whole = true;
            break;
        }
        // A last line with no newline is the peer closing mid-line: kept as before, and the end.
        let cut = !h.ends_with('\n');
        if headers.len() > 8192 {
            past_cap += n;
            relayed_past_cap |= came_through_a_relay(&h);
            if past_cap > HEADERS_PAST_CAP {
                relayed_past_cap = true;
                break;
            }
        } else {
            headers.push_str(&h);
        }
        if cut {
            break;
        }
    }
    // `METHOD /name?query HTTP/1.1`
    let method = line.split_whitespace().next().unwrap_or("GET").to_string();
    let target = line.split_whitespace().nth(1).unwrap_or("/");
    let (path_part, query) = target.split_once('?').unwrap_or((target, ""));
    let name = path_part.trim_start_matches('/');

    // #196 §4.2: same-user OR a valid token (query / Authorization: Bearer / cmauth cookie) —
    // except a GET of a path the host made public (#320), which needs neither.
    gate.take_up_the_file();
    // The token this request is ruled by, read ONCE (#s619 review): a page code or `--pair` may
    // pair the gate on another thread while this request is ruled on, and every step below must
    // see the same answer.
    let held = gate.token.token();
    let own_cookie = held.map(cookie_name);
    let (presented, from) = extract_token(query, &headers, own_cookie.as_deref());
    let from_cookie = matches!(from, Some(TokenFrom::Cookie | TokenFrom::LegacyCookie));
    // #350: a browser let in by the old shared cookie is given this gate's own as well.
    let migrate =
        from == Some(TokenFrom::LegacyCookie) && token_matches(held, presented.as_deref());
    let peer = stream.peer_addr().ok();
    let local = stream.local_addr().ok();
    let public = method == "GET" && gate.public.contains(&name);
    let access = match (peer, local) {
        _ if public => Access::Ok,
        (Some(p), Some(l)) => gate.decide_held(held, p, l, presented.as_deref(), from_cookie),
        // No socket identity to check — deny unless a token was presented and matches.
        _ => match presented.as_deref() {
            Some(_)
                if matches!(
                    gate.decide_held(
                        held,
                        ([127, 0, 0, 1], 0).into(),
                        ([127, 0, 0, 1], 0).into(),
                        presented.as_deref(),
                        from_cookie
                    ),
                    Access::OkSetCookie | Access::Ok,
                ) =>
            {
                Access::OkSetCookie
            }
            _ => Access::Denied,
        },
    };
    // #s417: an unpaired gate that tailnet relays can reach (it trusts a tailnet name, #331)
    // admits the same-machine leg only for a request that did not come through a relay.
    // `tailscale serve` connects from the loopback, so the peer says nothing; what says it is the
    // relay's own headers, which a client cannot remove (`X-Forwarded-For`, `X-Forwarded-Host`,
    // `Forwarded`, `Tailscale-User-Login`), and a `Host` that is not a loopback name. Either is
    // refused, and the refusal names pairing. A raw TCP relay (`tailscale serve --tcp`) sends no
    // headers and is not caught here: the relay check is (#s422, `unverified_admits`).
    let access = if held.is_none()
        && gate.trusted_hosts.is_some()
        && !public
        && !matches!(access, Access::Denied)
        && (relayed_past_cap
            || !headers_whole
            || came_through_a_relay(&headers)
            || !host_is_local(header_value(&headers, "host")))
    {
        Access::Denied
    } else {
        access
    };

    // The request body, bounded — a write route (#133) reads its prompt/target from here, and
    // mdrev's `hold` (#270) a whole document. A body over its route's bound is REFUSED (413), never
    // cut to size: this used to read the first 64 KB of a larger body and hand the route that,
    // which for a held document is a corrupted document and for any route is a lie about what
    // was sent.
    let limit = if let Some((_, limit)) = gate.body_limits.iter().find(|(route, _)| *route == name)
    {
        *limit
    } else {
        service_body_limit(name)
    };
    let declared = header_value(&headers, "content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let oversized = declared > limit;
    // Raised route budgets are for admitted clients only. Keep the small allowance so an
    // unpaired browser can still submit its pairing code, but never allocate or wait for a
    // large upload from a denied peer (including mdrev's existing document allowance).
    let denied_large_body = declared > MAX_BODY_BYTES && matches!(access, Access::Denied);
    let read_body = !oversized && !denied_large_body;
    let mut body = vec![0u8; if read_body { declared } else { 0 }];
    if read_body && declared > 0 {
        reader.read_exact(&mut body)?;
    }

    // #s618: a page code is asked for and redeemed only by this machine's own request.
    let port = local.map_or(0, |l| l.port());
    let is_local = local_asker(
        peer,
        &headers,
        port,
        headers_whole,
        past_cap > 0 || relayed_past_cap,
    );
    let from_link = query.split('&').any(|kv| kv == "from=link");
    let pairing_name = name == "pair" || name == "api/pair" || name == "api/pair/ask";

    // #s619: an unpaired gate that may be paired while it runs answers the pairing routes to this
    // machine's own requests, for page codes only; anyone else's goes to the gate as before.
    if let (None, Some(file), Some(pairing)) =
        (held, gate.turning_on.as_deref(), gate.page_pairing.as_ref())
    {
        if !denied_large_body && pairing_name && is_local {
            let call = PageCall {
                pairing,
                local: true,
                port,
                from_link,
            };
            let (r, cookie) = turn_on_route(&method, name, &body, &gate.token, file, call);
            let head = response_head(&r, &cookie);
            return stream
                .write_all(head.as_bytes())
                .and_then(|_| stream.write_all(&r.body));
        }
    }

    // #11: a small pairing POST is the way IN, so answer it before enforcing the gate
    // verdict. Large denied requests still reach the refusal without reading their body.
    if let (Some(tok), Some(codes)) = (held, gate.pair_codes.as_deref()) {
        let page = gate.page_pairing.as_ref();
        let asks = page.is_some() && name == "api/pair/ask";
        if !denied_large_body && (name == "pair" || name == "api/pair" || asks) {
            let page = page.map(|pairing| PageCall {
                pairing,
                local: is_local,
                port,
                from_link,
            });
            let (r, cookie) =
                pairing_route(&method, name, &body, tok, codes, gate.pair_command, page);
            let head = response_head(&r, &cookie);
            return stream
                .write_all(head.as_bytes())
                .and_then(|_| stream.write_all(&r.body));
        }
    }

    // The write-route verdicts (#133): a valid TOKEN was presented (not merely same-user),
    // and the Host/Origin are ours. `deny_write` on the Request enforces both + POST.
    // #s151: the Request is built only for a request a route will answer. The Host/Origin
    // verdict can ask the host's trusted-hosts check, and nothing a refusal or a public file
    // sends depends on it, so neither waits on that check. A public read is told the origin is
    // not ours: its route serves bytes that need no origin, and the verdict only ever refuses.
    let local_port = local.map(|l| l.port()).unwrap_or(0);
    // #s405: the header the verdict found foreign, kept for the refusal line. The trusted-hosts
    // check can change its answer at any moment (the tailnet names refresh in the background), so
    // the line names what this one check said, never a second check's.
    let verdict_foreign: std::cell::Cell<Option<&'static str>> = std::cell::Cell::new(None);
    let request = || {
        let foreign = if public {
            None
        } else {
            foreign_header(&headers, local_port, gate.trusted_hosts.as_ref())
        };
        verdict_foreign.set(foreign);
        Request {
            method: &method,
            name,
            query,
            body: &body,
            authenticated: token_matches(held, presented.as_deref()),
            origin_ok: !public && foreign.is_none(),
            masked: super::mask::policy().masks(host_is_local(header_value(&headers, "host"))),
        }
    };

    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    };
    // #s399: a route runs here, on this connection's thread; what `deny_mutation` refused it on is
    // read after it, and said once the reply is written. A foreign Host or Origin is named from
    // the verdict's own check (#s405), never asked again.
    let mut route_refusal = None;
    let mut route = || {
        ROUTE_REFUSAL.set(None);
        let reply: HttpReply = handler(&request()).into();
        route_refusal = ROUTE_REFUSAL.take();
        reply
    };
    let (r, set_cookie, redirect_root) = match access {
        // #341: a refused PAGE load is said on stderr — whether a cookie came, and what the browser
        // said the navigation's site was (never the token) — so a report of "it said not paired"
        // has something to be read against; and it gets the refusal as a page that retries once.
        Access::Denied if is_page_load(&method, &headers) => {
            say_refusal(refusal_line(now(), name, token_said(from), &headers));
            let refusal = HttpResponse::refusal_page_with_pairing(
                gate.refusal,
                gate.offers_pairing(held, is_local),
            );
            (refusal.into(), None, false)
        }
        Access::Denied => {
            // #s399: a refused WRITE is said too — a phone's change that never reached its route
            // left nothing on the host to say why. A refused read (a page's own fetch, a probe)
            // stays quiet: the fleet's probes would fill the log.
            if method != "GET" {
                let why = format!("no valid token at the gate ({})", token_said(from));
                say_refusal(refused_write_line(
                    now(),
                    &method,
                    name,
                    "401",
                    &why,
                    &headers,
                ));
            }
            (
                // A 401 is a well-formed reply: the fleet's `status_code` probe reads a gated
                // remote monitor as "serving" (and its own tunnel passes same-user anyway).
                HttpResponse::unauthorized(gate.refusal).into(),
                None,
                false,
            )
        }
        Access::Ok if oversized => (too_large().into(), None, false),
        Access::Ok => (
            route(),
            if migrate { presented.clone() } else { None },
            false,
        ),
        Access::OkSetCookie => {
            let tok = presented.clone().unwrap_or_default();
            // A ROOT navigation that admitted via a URL token gets a one-time 302 to the
            // bare path (+ cookie): the token never lingers in the address bar or history,
            // and NO page JS changes. This is a page-load redirect, NOT the pull-loop
            // redirect the design forbids — a fresh GET, not a cursor'd stream.
            let root_nav = name.is_empty() || name == "index.html" || name == "index";
            if root_nav && !from_cookie {
                (
                    HttpResponse::ok(TEXT_PLAIN, Vec::new()).into(),
                    Some(tok),
                    true,
                )
            } else if oversized {
                (too_large().into(), Some(tok), false)
            } else {
                (route(), Some(tok), false)
            }
        }
    };

    let cookie = set_cookie.map(|t| set_cookie_line(&t)).unwrap_or_default();
    let r = if redirect_root {
        r
    } else {
        not_modified_when(
            prepare_reply(r, &headers, &method),
            &method,
            header_value(&headers, "if-none-match"),
        )
    };
    let head = if redirect_root {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: /\r\n{cookie}\
             Content-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"
        )
    } else {
        reply_head(&r, &cookie)
    };
    match &r {
        HttpReply::Events(_) => {
            // A suspended or slow phone must not retain a writer thread indefinitely.
            stream.set_write_timeout(Some(std::time::Duration::from_secs(10)))?;
        }
        HttpReply::Buffered(response) if response.stream.is_some() => {
            // A streamed download holds its body on DISK, not in RAM, and `/file` has no
            // Range: a reader paused past a short bound (a locked phone, Chrome's paused
            // download) could only start over. The long bound is per send, so a paused
            // reader resumes, while a forever-zero-window peer is still released.
            stream.set_write_timeout(Some(STREAM_WRITE_TIMEOUT))?;
        }
        _ => {}
    }
    let written = write_reply(&mut stream, &head, &r);
    if let Some(check) = route_refusal {
        let (code, why) = match check {
            RefusedBy::Method => ("405", "wrong method for this route".to_string()),
            RefusedBy::Origin => (
                "403",
                match verdict_foreign.get() {
                    Some(which) => format!("foreign {which}"),
                    // Only a public path's request is told its origin is not ours without either
                    // header being foreign, and no public path writes.
                    None => "origin not checked (a public path)".to_string(),
                },
            ),
            RefusedBy::Token => (
                "401",
                format!("not paired: no valid token ({})", token_said(from)),
            ),
        };
        say_refusal(refused_write_line(
            now(),
            &method,
            name,
            code,
            &why,
            &headers,
        ));
    }
    written
}

/// `/pair` (the page) and `/api/pair` (redeem a code for the gate's cookie), #11. Returns the
/// reply and the `Set-Cookie` line, empty unless a code was redeemed.
fn pairing_route(
    method: &str,
    name: &str,
    body: &[u8],
    token: &str,
    codes: &std::path::Path,
    command: &str,
    page: Option<PageCall<'_>>,
) -> (HttpResponse, String) {
    use super::pairing::PageRedeem;
    let wrong = || {
        (
            json_status(
                "403 Forbidden",
                r#"{"ok":false,"message":"wrong, used or expired code"}"#.into(),
            ),
            String::new(),
        )
    };
    // #s618: on this machine, a page code waiting is the one a typed code is judged against, and
    // a miss counts there alone; with none waiting the code is a phone code, as before.
    let local_page = page.filter(|c| c.local);
    match (name, method) {
        ("pair", "GET") => match local_page {
            // Never framed (#s618 review): a site that framed it could have a click land on its
            // "Show a code" and lay a box of its own beside the page.
            Some(c) => {
                let mut r =
                    HttpResponse::html(super::pairing::pair_page_here(c.pairing.code_command));
                r.headers = vec![
                    "Content-Security-Policy: frame-ancestors 'none'".into(),
                    "X-Frame-Options: DENY".into(),
                ];
                (r, String::new())
            }
            None => (
                HttpResponse::html(super::pairing::pair_page(command)),
                String::new(),
            ),
        },
        ("api/pair/ask", "POST") => (ask_route(page, command), String::new()),
        ("api/pair/ask", _) => (
            HttpResponse::method_not_allowed("POST /api/pair/ask"),
            String::new(),
        ),
        ("api/pair", "POST") => {
            let typed = String::from_utf8_lossy(body);
            let now = super::pairing::now_secs();
            // A code a link carried is a phone code: never judged against a page code, so a site
            // that opens `/pair#code=…` spends no page code's guesses.
            if let Some(c) = local_page.filter(|c| !c.from_link) {
                let p = c.pairing;
                match super::pairing::redeem_page_code(&p.codes, &typed, now) {
                    PageRedeem::Paired => {
                        p.display.withdraw();
                        return (
                            HttpResponse::json(r#"{"ok":true}"#.into()),
                            set_cookie_line(token),
                        );
                    }
                    PageRedeem::Missed { burned } => {
                        if burned {
                            p.display.withdraw();
                        }
                        return wrong();
                    }
                    PageRedeem::NoneWaiting => {}
                }
            }
            if super::pairing::redeem_pair_code(codes, &typed, now) {
                (
                    HttpResponse::json(r#"{"ok":true}"#.into()),
                    set_cookie_line(token),
                )
            } else {
                wrong()
            }
        }
        _ => (
            HttpResponse::method_not_allowed("GET /pair, POST /api/pair"),
            String::new(),
        ),
    }
}

/// A JSON reply with `code` as its status.
fn json_status(code: &'static str, body: String) -> HttpResponse {
    HttpResponse {
        code,
        content_type: "application/json; charset=utf-8",
        body: body.into_bytes(),
        headers: Vec::new(),
        stream: None,
    }
}

/// `POST /api/pair/ask` (#s618): a browser on this machine asks for a page code, which the host
/// shows on this machine only. The reply says where it was shown, never the code. `phone_command`
/// is the host's command for a phone's code, named to a browser that may not ask.
/// The pairing routes of an unpaired gate that may be paired while it runs (#s619,
/// `design/pair-from-the-page.md` §4.6), answered only to this machine's own request. `/pair` says
/// what pairing does here before it asks; `/api/pair/ask` shows a page code as on a paired gate;
/// `/api/pair` redeems a page code and nothing else (no phone code is good before the token
/// exists, and a code a link carried is never judged against a page code). A redeemed code's use
/// is saved first, then the token file is read or created, then the gate holds that token, and
/// only then is the cookie set: a token file that cannot be written leaves the gate unpaired and
/// sets no cookie.
fn turn_on_route(
    method: &str,
    name: &str,
    body: &[u8],
    latch: &PairLatch,
    file: &dyn TokenFile,
    call: PageCall<'_>,
) -> (HttpResponse, String) {
    use super::pairing::PageRedeem;
    let wrong = || {
        (
            json_status(
                "403 Forbidden",
                r#"{"ok":false,"message":"wrong, used or expired code"}"#.into(),
            ),
            String::new(),
        )
    };
    match (name, method) {
        ("pair", "GET") => {
            let mut r = HttpResponse::html(super::pairing::pair_page_turning_on(
                call.pairing.code_command,
            ));
            r.headers = vec![
                "Content-Security-Policy: frame-ancestors 'none'".into(),
                "X-Frame-Options: DENY".into(),
            ];
            (r, String::new())
        }
        ("api/pair/ask", "POST") => (ask_route(Some(call), ""), String::new()),
        ("api/pair/ask", _) => (
            HttpResponse::method_not_allowed("POST /api/pair/ask"),
            String::new(),
        ),
        ("api/pair", "POST") => {
            if call.from_link {
                return wrong();
            }
            let p = call.pairing;
            let typed = String::from_utf8_lossy(body);
            match super::pairing::redeem_page_code(&p.codes, &typed, super::pairing::now_secs()) {
                PageRedeem::Paired => {
                    p.display.withdraw();
                    // The file is written and the latch set in one turn: a take-up of the file
                    // between the two would say the pairing command paired the gate. Every request
                    // to the unpaired gate waits for this turn: the token file's lock (which
                    // `--pair` holds only while it writes) and two syncs, once.
                    let _turn = latch.turning();
                    let token = match file.read_or_create() {
                        Ok(t) if !t.is_empty() => t,
                        Ok(_) | Err(_) => {
                            eprintln!(
                                "pairing from the page: the token could not be saved, so the \
                                 monitor stays unpaired"
                            );
                            return (
                                json_status(
                                    "500 Internal Server Error",
                                    r#"{"ok":false,"message":"The monitor could not save its pairing token, so it is not paired."}"#.into(),
                                ),
                                String::new(),
                            );
                        }
                    };
                    if latch.set(&token) {
                        file.turned_on(TurnedOn::FromThePage);
                    }
                    // The gate holds what it holds: the file's token, unless another pairing
                    // got there first, which read the same file.
                    let held = latch.token().unwrap_or(&token).to_string();
                    (
                        HttpResponse::json(r#"{"ok":true}"#.into()),
                        set_cookie_line(&held),
                    )
                }
                PageRedeem::Missed { burned } => {
                    if burned {
                        p.display.withdraw();
                    }
                    wrong()
                }
                PageRedeem::NoneWaiting => wrong(),
            }
        }
        _ => (
            HttpResponse::method_not_allowed("GET /pair, POST /api/pair"),
            String::new(),
        ),
    }
}

fn ask_route(page: Option<PageCall<'_>>, phone_command: &str) -> HttpResponse {
    use super::pairing::PageAsk;
    let Some(PageCall {
        pairing: p,
        local,
        port,
        ..
    }) = page
    else {
        return HttpResponse::method_not_allowed("GET /pair, POST /api/pair");
    };
    let host = super::pairing::HOST_WORD;
    let terminal = format!(
        "Run {} in a terminal on this {host}, then type the code it prints here.",
        p.code_command
    );
    if !local {
        return json_status(
            "403 Forbidden",
            serde_json::json!({
                "ok": false,
                "message": format!(
                    "Only a browser on this {host} itself can ask for a code. \
                     Another device pairs with {phone_command}."
                ),
            })
            .to_string(),
        );
    }
    let now = super::pairing::now_secs();
    match super::pairing::ask_page_code(&p.codes, now) {
        PageAsk::Minted(code) => {
            let (path, ignored_code) = (p.codes.clone(), code.clone());
            let ignored = Box::new(move || {
                // Unsaved, the code stays good until it expires; no page code redeems meanwhile.
                let _ = super::pairing::ignore_page_code(
                    &path,
                    &ignored_code,
                    super::pairing::now_secs(),
                );
            });
            let shown = p.display.show(
                &super::pairing::display_code(&code),
                super::pairing::PAIR_CODE_TTL_SECS,
                port,
                ignored,
            );
            // Used or burned between the mint and the show (#s618 review), its withdraw came
            // before the show took its turn: take the display down now.
            if shown
                && !super::pairing::page_code_waits(&p.codes, &code, super::pairing::now_secs())
            {
                p.display.withdraw();
            }
            let body = if shown {
                serde_json::json!({"ok": true, "shown": "dialog"})
            } else {
                serde_json::json!({"ok": true, "shown": "terminal", "message": terminal})
            };
            HttpResponse::json(body.to_string())
        }
        PageAsk::Waiting => json_status(
            "409 Conflict",
            serde_json::json!({
                "ok": false,
                "waiting": true,
                "message": format!(
                    "A code is waiting already. Type the one this {host} shows, or run {} \
                     in a terminal on it to see it again.",
                    p.code_command
                ),
            })
            .to_string(),
        ),
        PageAsk::TooSoon(secs) => {
            let mut r = json_status(
                "429 Too Many Requests",
                serde_json::json!({
                    "ok": false,
                    "retryAfter": secs,
                    "message": format!("A code was asked for a moment ago. Ask again in {secs} seconds."),
                })
                .to_string(),
            );
            r.headers.push(format!("Retry-After: {secs}"));
            r
        }
        PageAsk::Resting(until) => json_status(
            "429 Too Many Requests",
            serde_json::json!({
                "ok": false,
                "until": until,
                "message": format!(
                    "Three codes in a row went unused, so asking rests for an hour. {terminal}"
                ),
            })
            .to_string(),
        ),
        PageAsk::Failed => json_status(
            "500 Internal Server Error",
            serde_json::json!({"ok": false, "message": "The monitor could not make a code."})
                .to_string(),
        ),
    }
}

/// Below this a body goes out as it is: the gzip frame and the CPU are not worth it.
const GZIP_MIN_BYTES: usize = 16 * 1024;

/// Measured on a real 32.3 MB `/records` reply (#313): level 1 makes it 37% in 127 ms, level 3
/// 28% in 256 ms, level 6 27% in 501 ms. Where the bytes cross a network, transfer dominates —
/// at 5 MB/s level 3 saves ~0.6 s over level 1 for 0.13 s more CPU — so level 3.
const GZIP_LEVEL: u32 = 3;

/// [`identity_when`] as the listener read it from a request's headers.
#[cfg(test)]
fn identity_for(r: HttpResponse, headers: &str) -> HttpResponse {
    identity_when(r, accepts_gzip(headers))
}

/// A route can keep immutable assets precompressed. Decode only when gzip is not accepted,
/// before masking and normal network compression, so those adapters still see identity bytes.
fn identity_when(mut r: HttpResponse, accepts_gzip: bool) -> HttpResponse {
    use std::io::Read;
    let gzip = r.headers.iter().any(|header| {
        header.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("content-encoding")
                && value.trim().eq_ignore_ascii_case("gzip")
        })
    });
    if !gzip || accepts_gzip || r.stream.is_some() {
        return r;
    }
    let mut body = Vec::new();
    if let Err(error) = flate2::read::GzDecoder::new(r.body.as_slice()).read_to_end(&mut body) {
        eprintln!(
            "could not decode gzip response ({} bytes, {}): {error}",
            r.body.len(),
            r.content_type
        );
        let mut failed = HttpResponse::ok(TEXT_PLAIN, b"could not decode the response".to_vec());
        failed.code = "500 Internal Server Error";
        return failed;
    }
    r.body = body;
    r.headers.retain(|header| {
        !header
            .split_once(':')
            .is_some_and(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
    });
    r
}

/// [`gzip_when`] as the listener read it from a request's headers.
#[cfg(test)]
fn gzip_for(r: HttpResponse, method: &str, headers: &str) -> HttpResponse {
    gzip_when(
        r,
        method,
        accepts_gzip(headers),
        !host_is_local(header_value(headers, "host")),
    )
}

/// Gzip a reply for a client ACROSS A NETWORK (#313). Opening a session sends every record it
/// has — 3 MB for an 8 MB transcript, 24 MB for 70 MB, 32 MB for 107 MB — and a phone reaching
/// the monitor through `tailscale serve` paid for each byte; gzip makes them 25-43%, and the
/// session index the page re-reads every 5 s goes from 80 KB to 13 KB. A client on this machine
/// gains nothing (the loopback moves 32 MB in ~50 ms) and would pay the CPU, so a request whose
/// `Host` names the loopback — or names nothing — is answered as it always was. Only whole
/// successful text bodies over [`GZIP_MIN_BYTES`] of a GET, to a client that accepts gzip, and
/// never a body a route already encoded.
///
/// The facts: the method, whether the client accepts gzip, and whether it is across a network.
fn gzip_when(mut r: HttpResponse, method: &str, accepts_gzip: bool, remote: bool) -> HttpResponse {
    use std::io::Write;
    let text = r.content_type.starts_with("text/")
        || r.content_type.starts_with("application/json")
        || r.content_type.starts_with("application/javascript");
    let encoded = r
        .headers
        .iter()
        .any(|h| h.to_ascii_lowercase().starts_with("content-encoding:"));
    if method != "GET"
        || !r.code.starts_with("200")
        || r.stream.is_some()
        || r.body.len() < GZIP_MIN_BYTES
        || !text
        || encoded
        || !accepts_gzip
        || !remote
    {
        return r;
    }
    let mut enc = flate2::write::GzEncoder::new(
        Vec::with_capacity(r.body.len() / 3),
        flate2::Compression::new(GZIP_LEVEL),
    );
    let Ok(gz) = enc.write_all(&r.body).and_then(|_| enc.finish()) else {
        return r;
    };
    if gz.len() >= r.body.len() {
        return r;
    }
    r.body = gz;
    r.headers.push("Content-Encoding: gzip".to_string());
    r.headers.push("Vary: Accept-Encoding".to_string());
    // The same text, coded otherwise: a strong tag names exact bytes, so it goes weak (#s832).
    if let Some(at) = header_line(&r.headers, "etag") {
        if let Some((_, value)) = r.headers[at].split_once(':') {
            let value = value.trim();
            if !value.starts_with("W/") {
                r.headers[at] = format!("ETag: W/{value}");
            }
        }
    }
    r
}

/// [`mask_when`] as the listener reads it, from a request's `Host` under a mask policy.
fn mask_under(r: HttpResponse, headers: &str, policy: super::mask::MaskPolicy) -> HttpResponse {
    mask_when(
        r,
        policy.masks(host_is_local(header_value(headers, "host"))),
    )
}

/// Mask the secrets in a response to a client the mask policy covers (#365, `mask-policy.json`):
/// with `remote`, a phone over the tailnet, and never the desktop; the caller has decided which
/// (`masked`, the request's own fact). Before gzip, and only a whole, unencoded, successful body.
fn mask_when(mut r: HttpResponse, masked: bool) -> HttpResponse {
    let encoded = r
        .headers
        .iter()
        .any(|h| h.to_ascii_lowercase().starts_with("content-encoding:"));
    if !r.code.starts_with("200") || encoded || !masked {
        return r;
    }
    // A streamed file cannot be masked, so one that may carry a secret is refused (#374). The
    // masker reads JSON and plain text only — a binary download under the cap already goes out
    // as it is — so the question is whether the file is TEXT, and its head answers it: text is
    // what `/file` would have served as `text/plain`, had it fit.
    if let Some((path, _)) = &r.stream {
        if looks_like_text(path) {
            return artifact_refused(
                "413 Content Too Large",
                "too large to mask for this client — open it on the machine itself",
            );
        }
        return r;
    }
    super::mask::mask_body(r.content_type, &mut r.body);
    // A tag over the bytes before masking would let a client keep a copy masked under another
    // policy, or the desktop's and the phone's copies share a tag (#s832).
    if let Some(tag) = header_line(&r.headers, "etag") {
        r.headers[tag] = format!("ETag: {}", etag_of(&r.body));
    }
    r
}

/// The first 128 bits of SHA-256 over a body, quoted: a strong validator (#s832).
fn etag_of(body: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hex: String = Sha256::digest(body)[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("\"{hex}\"")
}

/// Where a reply's header lines hold `name` (any case), if they do.
fn header_line(headers: &[String], name: &str) -> Option<usize> {
    headers.iter().position(|h| {
        h.split_once(':')
            .is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case(name))
    })
}

/// #s832: a GET whose `If-None-Match` names the reply's own `ETag` (or is `*`) is answered
/// `304 Not Modified`, with no body and the reply's other header lines. A tag matches by the weak
/// comparison `If-None-Match` takes (RFC 9110 13.1.2): `W/` aside, the same quoted string. The
/// monitor's listener does it after [`finish_reply`], so the tag it compares is the one the
/// client was sent; a host that mounts the route table answers `If-None-Match` itself.
fn not_modified_when(reply: HttpReply, method: &str, if_none_match: Option<&str>) -> HttpReply {
    let HttpReply::Buffered(mut r) = reply else {
        return reply;
    };
    let (Some(asked), Some(at)) = (if_none_match, header_line(&r.headers, "etag")) else {
        return r.into();
    };
    if method != "GET" || !r.code.starts_with("200") || r.stream.is_some() {
        return r.into();
    }
    let opaque = |t: &str| t.trim().trim_start_matches("W/").to_string();
    let tag = opaque(r.headers[at].split_once(':').map_or("", |(_, v)| v));
    if asked.trim() != "*" && !asked.split(',').any(|t| opaque(t) == tag) {
        return r.into();
    }
    r.code = "304 Not Modified";
    r.body = Vec::new();
    r.headers.retain(|h| {
        !h.split_once(':')
            .is_some_and(|(n, _)| n.trim().eq_ignore_ascii_case("content-encoding"))
    });
    r.into()
}

/// Whether a file's first 64 KB decode as UTF-8 (a character cut at the end of the sample
/// still counts) — the test `/file` applies to a whole body, applied to what can be read
/// cheaply. An unreadable file is treated as text, so the caller refuses rather than guesses.
fn looks_like_text(path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::with_capacity(64 * 1024);
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    if file.take(64 * 1024).read_to_end(&mut head).is_err() {
        return true;
    }
    match std::str::from_utf8(&head) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none(),
    }
}

/// Whether `Accept-Encoding` accepts gzip. An explicit coding overrides the wildcard.
fn accepts_gzip(headers: &str) -> bool {
    header_value(headers, "accept-encoding").is_some_and(|value| {
        let mut wildcard = false;
        for coding in value.split(',') {
            let mut parts = coding.split(';').map(str::trim);
            let name = parts.next().unwrap_or("");
            let accepted = parts.all(|part| {
                part.strip_prefix("q=")
                    .and_then(|quality| quality.trim().parse::<f32>().ok())
                    .is_none_or(|quality| quality > 0.0)
            });
            if name.eq_ignore_ascii_case("gzip") {
                return accepted;
            }
            if name == "*" {
                wildcard = accepted;
            }
        }
        wildcard
    })
}

/// Whether a `Host` header names this machine's loopback (or is absent): such a client is on
/// this machine, and the bytes never cross a network. A name is `localhost` (or under it), or
/// an address that parses as a loopback one: `127.evil.example` is a name, not an address.
fn host_is_local(host: Option<&str>) -> bool {
    let Some(host) = host.map(str::trim).filter(|h| !h.is_empty()) else {
        return true;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(n, _)| n)
    };
    let name = name.to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// How many bytes of header lines past the 8 KiB cap are read, unkept, for a relay's headers
/// (#s417). More than this past the cap counts as relayed for an unpaired gate.
const HEADERS_PAST_CAP: usize = 64 * 1024;

/// Whether a request carries a header a relay adds (#s417): `tailscale serve`'s HTTP proxy sets
/// `X-Forwarded-For` and `X-Forwarded-Host`, and `Tailscale-User-Login` for a known user, and a
/// client cannot take them off; `Forwarded` is the standard form other proxies use.
fn came_through_a_relay(headers: &str) -> bool {
    [
        "x-forwarded-for",
        "x-forwarded-host",
        "forwarded",
        "tailscale-user-login",
    ]
    .iter()
    .any(|h| header_value(headers, h).is_some())
}

/// The status line and headers for a reply. `no-store` unless the route set its own
/// `Cache-Control`: two such headers combine, and `no-store` would win over the versioned mdrev
/// bundle's `immutable` (#270), re-fetching 600 KB of guest on every preview.
fn response_head(r: &HttpResponse, cookie: &str) -> String {
    let extra: String = r.headers.iter().map(|h| format!("{h}\r\n")).collect();
    let own_cache = r
        .headers
        .iter()
        .any(|h| h.to_ascii_lowercase().starts_with("cache-control:"));
    let cache = if own_cache {
        ""
    } else {
        "Cache-Control: no-store\r\n"
    };
    let length = match &r.stream {
        Some((_, len)) => format!("Content-Length: {len}\r\n"),
        // A 304 has no body, and a length would describe the 200 it stands for (#s832).
        None if r.code.starts_with("304") => String::new(),
        None => format!("Content-Length: {}\r\n", r.body.len()),
    };
    format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\n{length}{cookie}{extra}\
         {cache}Connection: close\r\n\r\n",
        r.code, r.content_type
    )
}

/// Write a response: its head, then its body or the file it streams. A streamed file is copied
/// for exactly the length the head announced, so one that grew since cannot overrun it; one that
/// shrank ends the connection early, which the client reads as a cut download.
fn write_response(
    stream: &mut impl std::io::Write,
    head: &str,
    r: &HttpResponse,
) -> std::io::Result<()> {
    stream.write_all(head.as_bytes())?;
    match &r.stream {
        None => stream.write_all(&r.body),
        Some((path, len)) => {
            let file = std::fs::File::open(path)?;
            std::io::copy(&mut std::io::Read::take(file, *len), stream).map(|_| ())
        }
    }
}

fn mask_reply_under(reply: HttpReply, headers: &str, policy: super::mask::MaskPolicy) -> HttpReply {
    match reply {
        HttpReply::Buffered(response) => mask_under(response, headers, policy).into(),
        HttpReply::Events(mut events) => {
            events.mask = policy.masks(host_is_local(header_value(headers, "host")));
            HttpReply::Events(events)
        }
    }
}

/// What finishing a reply needs to know about its client (#s426, `design/backend-mount.md`): the
/// facts the monitor's listener reads off the request, which a host that mounts the route table
/// in its own server gives from its own request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplyClient<'a> {
    /// The request's method. Only a GET's reply is compressed.
    pub method: &'a str,
    /// The client accepts gzip (`Accept-Encoding`).
    pub accepts_gzip: bool,
    /// The client is across a network, where compressing pays. The monitor counts a `Host` that is
    /// not the loopback as remote.
    pub remote: bool,
    /// Secrets are masked in this client's replies: the request's `masked` fact.
    pub masked: bool,
}

impl<'a> ReplyClient<'a> {
    /// The monitor listener's reading of a request's headers, under a mask policy.
    fn from_headers(method: &'a str, headers: &str, policy: super::mask::MaskPolicy) -> Self {
        let local = host_is_local(header_value(headers, "host"));
        Self {
            method,
            accepts_gzip: accepts_gzip(headers),
            remote: !local,
            masked: policy.masks(local),
        }
    }
}

/// Finish a route's reply for its client, as the monitor's listener does (#s426), so a host that
/// mounts the route table in its own server sends what the monitor sends:
/// - a body the route keeps gzipped is decoded for a client that does not accept gzip;
/// - secrets are masked for a client the mask policy covers, and a large text file that would be
///   streamed to one is refused, since a stream cannot be masked;
/// - a GET's text reply to a client across a network is gzipped;
/// - a reply that sets no `Cache-Control` gets `no-store`.
///
/// The host then writes the reply's status, content type, every header line, and its body, or the
/// file it names in `stream`, from disk.
pub fn finish_reply(response: HttpResponse, client: ReplyClient<'_>) -> HttpResponse {
    let response = identity_when(response, client.accepts_gzip);
    let response = mask_when(response, client.masked);
    let mut response = gzip_when(response, client.method, client.accepts_gzip, client.remote);
    let own_cache = response
        .headers
        .iter()
        .any(|h| h.to_ascii_lowercase().starts_with("cache-control:"));
    if !own_cache {
        response.headers.push("Cache-Control: no-store".to_string());
    }
    response
}

fn prepare_reply(reply: HttpReply, headers: &str, method: &str) -> HttpReply {
    match reply {
        HttpReply::Buffered(response) => finish_reply(
            response,
            ReplyClient::from_headers(method, headers, super::mask::policy()),
        )
        .into(),
        events => mask_reply_under(events, headers, super::mask::policy()),
    }
}

fn reply_head(reply: &HttpReply, cookie: &str) -> String {
    match reply {
        HttpReply::Buffered(response) => response_head(response, cookie),
        HttpReply::Events(_) => format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n{cookie}X-Accel-Buffering: no\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n"),
    }
}

fn write_reply(
    stream: &mut impl std::io::Write,
    head: &str,
    reply: &HttpReply,
) -> std::io::Result<()> {
    let HttpReply::Events(EventStream {
        initial,
        receiver,
        mask,
    }) = reply
    else {
        let HttpReply::Buffered(response) = reply else {
            unreachable!()
        };
        return write_response(stream, head, response);
    };
    stream.write_all(head.as_bytes())?;
    let receiver = receiver
        .lock()
        .map_err(|error| std::io::Error::other(format!("SSE receiver lock failed: {error}")))?;
    write_event(stream, initial, *mask)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        match receiver.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(event) => write_event(stream, &event, *mask)?,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                stream.write_all(b": heartbeat\n\n")?;
                stream.flush()?;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

fn write_event(
    stream: &mut impl std::io::Write,
    value: &serde_json::Value,
    mask: bool,
) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    if mask {
        super::mask::mask_body("application/json", &mut bytes);
    }
    if let (Some(epoch), Some(sequence)) = (value["epoch"].as_u64(), value["sequence"].as_u64()) {
        writeln!(stream, "id: {epoch}:{sequence}")?;
    }
    stream.write_all(b"data: ")?;
    stream.write_all(&bytes)?;
    stream.write_all(b"\n\n")?;
    stream.flush()
}

/// Where a request's token came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenFrom {
    /// `?token=` or `Authorization: Bearer` — a fresh pairing, answered with the cookie.
    Presented,
    /// The gate's own cookie ([`cookie_name`]).
    Cookie,
    /// The pre-#350 `cmauth` cookie: admits when it carries this gate's token, and is answered
    /// with the gate's own cookie so the browser no longer depends on a slot others overwrite.
    LegacyCookie,
}

/// Pull the bearer token from a request: `?token=` (query), `Authorization: Bearer`, the gate's
/// own cookie (`own`, [`cookie_name`] of its token), then the legacy `cmauth` — in that
/// precedence. A cookie named for ANOTHER token is never read: that is another server's.
fn extract_token(
    query: &str,
    headers: &str,
    own: Option<&str>,
) -> (Option<String>, Option<TokenFrom>) {
    if let Some(t) = query_get(query, "token") {
        return (Some(percent_decode(t)), Some(TokenFrom::Presented));
    }
    let (mut mine, mut legacy) = (None, None);
    for raw in headers.lines() {
        if let Some(v) = raw
            .strip_prefix("Authorization:")
            .or_else(|| raw.strip_prefix("authorization:"))
        {
            if let Some(bearer) = v.trim().strip_prefix("Bearer ") {
                return (Some(bearer.trim().to_string()), Some(TokenFrom::Presented));
            }
        }
        if let Some(v) = raw
            .strip_prefix("Cookie:")
            .or_else(|| raw.strip_prefix("cookie:"))
        {
            for kv in v.split(';') {
                if let Some((k, val)) = kv.split_once('=') {
                    let k = k.trim();
                    if own == Some(k) && mine.is_none() {
                        mine = Some(val.trim().to_string());
                    } else if k == LEGACY_COOKIE && legacy.is_none() {
                        legacy = Some(val.trim().to_string());
                    }
                }
            }
        }
    }
    match (mine, legacy) {
        (Some(t), _) => (Some(t), Some(TokenFrom::Cookie)),
        (None, Some(t)) => (Some(t), Some(TokenFrom::LegacyCookie)),
        (None, None) => (None, None),
    }
}

/// The session service's wire surface as a ROUTE TABLE (#98 §6.3): `/pull`, `/records`,
/// `/__reveal`, `/file`, then static files out of `static_dir`. Returns a plain
/// [`HttpResponse`], so a host chains its own routes in front and falls back to this —
/// `--html`'s listener is exactly that with zero routes of its own.
///
/// Takes the whole [`Request`], not just `name`/`query`: `/file` reads the local filesystem,
/// and deciding that needs the request's auth verdicts (`authenticated`, `origin_ok`), which
/// only the connection layer can compute.
pub fn service_routes(
    live: Option<&SessionService>,
    static_dir: &Path,
    req: &Request,
) -> HttpResponse {
    // mdrev's bundle and its contract (#270): `mdrev/<version>/…` and `api/mdrev/…`.
    if let Some(r) = super::mdrev::route(live, req) {
        return r;
    }
    let (name, query) = (req.name, req.query);
    if let Some(response) = super::mermaid::route(name) {
        return response;
    }
    // `/pull?session=<id>&cursor=<epoch.committed.gen.index>` — the pull-client feed. Materialize
    // the id on first pull, borrow this thread to tail it, and return the self-describing PullReply
    // JSON (committed append + provisional truncate/extend). Costs nothing when no client pulls.
    if name == "pull" {
        let Some(live) = live else {
            return HttpResponse::not_found("no live server");
        };
        let id = query_get(query, "session").unwrap_or("");
        let cursor = Cursor::from_query(query_get(query, "cursor").unwrap_or(""));
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return HttpResponse::not_found("no such agent");
        }
        let tail = query_get(query, "tail").and_then(|t| t.parse::<u64>().ok());
        let meta = query_get(query, "meta").and_then(|m| m.parse::<u64>().ok());
        return live.pull_response_meta(id, cursor, tail, meta);
    }
    // `/records?session=<id>&from=<off>&len=<n>&epoch=<e>` — the committed range read backing a
    // pull reply's `committed_ext` pointer. 409 on a stale epoch (the log was recreated by a
    // reset since the pointer was issued) — the client drops the reply and re-pulls.
    if name == "records" {
        let Some(live) = live else {
            return HttpResponse::not_found("no live server");
        };
        let id = query_get(query, "session").unwrap_or("");
        let num = |k| {
            query_get(query, k)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return HttpResponse::not_found("no such agent");
        }
        return match live.records_bytes(id, num("from"), num("len"), num("epoch")) {
            Ok(bytes) => HttpResponse::ok("application/json; charset=utf-8", bytes),
            Err(RecordsRefusal::Stale(StaleEpoch)) => HttpResponse {
                code: "409 Conflict",
                content_type: TEXT_PLAIN,
                body: b"stale epoch".to_vec(),
                headers: Vec::new(),
                stream: None,
            },
            Err(RecordsRefusal::NotARecordStart) => HttpResponse {
                code: "400 Bad Request",
                content_type: TEXT_PLAIN,
                body: b"from is not where a record starts".to_vec(),
                headers: Vec::new(),
                stream: None,
            },
        };
    }
    // `/turn-index?session=<id>&epoch=<e>&upto=<n>` — the record log's map for a page still
    // waiting for its first `upto` records (#s276); 409 on a stale epoch, as `/records`.
    if name == "turn-index" {
        let Some(live) = live else {
            return HttpResponse::not_found("no live server");
        };
        let id = query_get(query, "session").unwrap_or("");
        let num = |k| {
            query_get(query, k)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return HttpResponse::not_found("no such agent");
        }
        return match live.turn_index_json(id, num("epoch"), num("upto") as usize, req.masked) {
            Ok(bytes) => HttpResponse::ok("application/json; charset=utf-8", bytes),
            Err(StaleEpoch) => HttpResponse {
                code: "409 Conflict",
                content_type: TEXT_PLAIN,
                body: b"stale epoch".to_vec(),
                headers: Vec::new(),
                stream: None,
            },
        };
    }
    // `/search?session=<id>&epoch=<e>&upto=<n>&q=<the structured query, JSON>` — search and the
    // filter for a page still waiting for its first `upto` records (#s278); 409 on a stale epoch,
    // 400 for a query that is not one.
    if name == "search" {
        let Some(live) = live else {
            return HttpResponse::not_found("no live server");
        };
        let id = query_get(query, "session").unwrap_or("");
        let num = |k| {
            query_get(query, k)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0)
        };
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return HttpResponse::not_found("no such agent");
        }
        let Ok(q) = serde_json::from_str::<super::search_match::Query>(&percent_decode(
            query_get(query, "q").unwrap_or(""),
        )) else {
            return HttpResponse {
                code: "400 Bad Request",
                content_type: TEXT_PLAIN,
                body: b"not a search query".to_vec(),
                headers: Vec::new(),
                stream: None,
            };
        };
        return match live.search_json(id, num("epoch"), num("upto") as usize, &q, req.masked) {
            Ok(bytes) => HttpResponse::ok("application/json; charset=utf-8", bytes),
            Err(SearchRefusal::Stale(_)) => HttpResponse {
                code: "409 Conflict",
                content_type: TEXT_PLAIN,
                body: b"stale epoch".to_vec(),
                headers: Vec::new(),
                stream: None,
            },
            Err(SearchRefusal::Unreadable) => HttpResponse {
                code: "503 Service Unavailable",
                content_type: TEXT_PLAIN,
                body: b"the record log could not be read".to_vec(),
                headers: Vec::new(),
                stream: None,
            },
        };
    }
    // `/file?path=<url-encoded abs path>` — the artifact route: hand the file's BYTES to the
    // page instead of opening a Finder window on the server. This is the one route that reads
    // an arbitrary disk path, so it is guarded four ways:
    //
    //  1. PAIRING — a valid token, plus a same-origin request. Reading the local filesystem
    //     over HTTP is a capability the owner opts into (owner, 2026-08-27); unpaired, the
    //     route is not merely limited, it is absent. This matters most where the connection
    //     gate is weakest: on macOS an unpaired loopback listener admits every local user
    //     (§4.2's D3b), and the token is exactly what closes that.
    //  2. the stamp, then the ceiling — `serve_decision` above: a `File` stamp under the
    //     render allowlist (containment, where there is no allowlist), or a `Handed` stamp
    //     alone (#374), or a `Created` one alone unless its path is now a link (#s1138) —
    //     refusing in words: 410 for a file that is gone, 403 for one the ceiling holds back
    //     (#s7);
    //  3. a size cap — a viewer, not a file server: over it, the file is handed over as a
    //     DOWNLOAD streamed from disk, never shown (#374; it used to be refused, and the page
    //     revealed instead, which a phone cannot do);
    //  4. a rendering decision, never a sniff: bytes the browser can show SAFELY are shown,
    //     and everything else is handed over as a DOWNLOAD.
    //
    // (4) is the subtle one. The page is served from the monitor's own origin, which holds the
    // `cmauth` cookie, so serving a repo's `.html` (or an `.svg`, which is script-bearing) as
    // ITSELF would run that repo's markup with the monitor's credentials — a stored XSS whose
    // payload is any file the agent ever touched. So nothing is ever served as active content:
    // anything that decodes as UTF-8 goes back as `text/plain` (markup included — you get to
    // READ the file, which is the point), raster images by their own type, and everything else
    // as an `attachment` the browser saves rather than renders. `nosniff` stops the browser
    // second-guessing the type it was given; the sandbox policy is the belt to that braces.
    if name == "file" {
        let Some(live) = live else {
            return HttpResponse::not_found("no live server");
        };
        if !req.authenticated || !req.origin_ok {
            // A distinct code, so the page can fall back to revealing in the file manager
            // rather than reading this as a missing file.
            return artifact_refused(
                "401 Unauthorized",
                "reading local files requires pairing — run `agent-monitor --pair`",
            );
        }
        let Some(raw) = query_get(query, "path") else {
            return HttpResponse::not_found("no such path");
        };
        let decoded = percent_decode(raw);
        let stamp = query_get(query, "sig").map(percent_decode);
        let path = match live.serve_decision(&decoded, stamp.as_deref()) {
            Ok(path) => path,
            Err(why) => return why.response(),
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return HttpResponse::not_found("no such path");
        };
        if !meta.is_file() {
            // A directory has no bytes to hand over; revealing it is what the click meant.
            return artifact_refused("415 Unsupported Media Type", "not a file");
        }
        if meta.len() > MAX_ARTIFACT_BYTES {
            // Too big to SHOW, so it is not shown: whatever it is, it goes as an attachment the
            // browser saves, streamed rather than read into memory.
            let mut r = HttpResponse::ok("application/octet-stream", Vec::new());
            r.stream = Some((path.clone(), meta.len()));
            r.headers.push(format!(
                "Content-Disposition: attachment; filename=\"{}\"",
                download_name(&path)
            ));
            r.headers.extend(artifact_headers());
            return r;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return HttpResponse::not_found("no such path");
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut r = match raster_type(&ext) {
            Some(ct) => HttpResponse::ok(ct, bytes),
            // Not an image: show it as text only if it really IS text. `from_utf8` over the
            // whole body is the check — an extension is a claim, the bytes are the evidence.
            None if std::str::from_utf8(&bytes).is_ok() => {
                HttpResponse::ok("text/plain; charset=utf-8", bytes)
            }
            // Bytes this page cannot show safely are still the user's file: hand them over as
            // a download instead of refusing. `attachment` means the browser saves it and
            // never renders it, so the type it would have claimed stops mattering.
            None => {
                let mut r = HttpResponse::ok("application/octet-stream", bytes);
                r.headers.push(format!(
                    "Content-Disposition: attachment; filename=\"{}\"",
                    download_name(&path)
                ));
                r
            }
        };
        r.headers.extend(artifact_headers());
        return r;
    }
    // `/__reveal?path=<url-encoded abs path>` — reveal a file in the OS file manager (the
    // served page can't follow a `file://` link: browsers block http→file navigation).
    if name == "__reveal" {
        if let Some(v) = query_get(query, "path") {
            let p = percent_decode(v);
            if !super::sig::verify(
                super::sig::Cap::Reveal,
                &p,
                query_get(query, "sig").map(percent_decode).as_deref(),
            ) {
                return HttpResponse::not_found("no such path");
            }
            let path = Path::new(&p);
            // The STAMP is the gate (#79): the route once tested `exists()` alone, so any
            // caller on the loopback port could open a file-manager window on any path; then
            // it was contained like `/file`, which refused the owner's own scratchpad files
            // ("the path is gone") though they existed. Now a valid reveal stamp — minted by
            // this server for a path a hosted transcript offered — reveals the path wherever
            // it is, and containment is the fallback that re-roots a moved repository.
            if let Some(live) = live {
                if let Some(real) = live.revealable(path) {
                    crate::sys::reveal_in_file_manager(&real);
                    return HttpResponse::ok(TEXT_PLAIN, b"revealed".to_vec());
                }
            }
        }
        return HttpResponse::not_found("no such path");
    }
    // Static files: the shell, per-agent `<id>.jsonl` (static bundle), and `assets/<file>`.
    // Allow a single `assets/` subdir; block any other traversal.
    let allowed = !name.is_empty()
        && !name.contains("..")
        && (!name.contains('/')
            || name
                .strip_prefix("assets/")
                .is_some_and(|r| !r.contains('/')));
    if !allowed {
        return HttpResponse {
            code: "403 Forbidden",
            content_type: TEXT_PLAIN,
            body: b"forbidden".to_vec(),
            headers: Vec::new(),
            stream: None,
        };
    }
    // The shell's name in any case: macOS's disk reads `INDEX.HTML` as the same file.
    let file = if req.masked && name.eq_ignore_ascii_case("index.html") {
        MASKED_SHELL
    } else {
        name
    };
    match std::fs::read(static_dir.join(file)) {
        Ok(bytes) => {
            let ct = if name.ends_with(".html") {
                "text/html; charset=utf-8"
            } else if name.ends_with(".jsonl") || name.ends_with(".json") {
                "application/json; charset=utf-8"
            } else {
                "application/octet-stream"
            };
            HttpResponse::ok(ct, bytes)
        }
        Err(_) => HttpResponse::not_found("not found"),
    }
}

#[cfg(test)]
mod tests {
    const TEST_ROUTE_BODY_LIMIT: usize = 12 * 1024 * 1024;

    use super::*;
    use std::net::Ipv4Addr;

    /// #275: the page offers a PATH as an image exactly when `/file` will serve it as one. The
    /// page's list is `RASTER_FILE` in `shared/capabilities.js`; this reads it out of the module
    /// and holds it to `raster_type` in both directions over every image extension either side
    /// has ever named. They disagreed: `.svg` and `.avif` were offered as images that `/file`
    /// served as text and as a download, and `.bmp`/`.ico` the other way round.
    #[test]
    fn the_page_offers_a_path_as_an_image_exactly_when_file_serves_one() {
        let module = include_str!("../html/shared/capabilities.js");
        let line = module
            .lines()
            .find(|l| l.starts_with("const RASTER_FILE = "))
            .expect("capabilities.js declares RASTER_FILE");
        let alternation = line
            .split_once("\\.(")
            .and_then(|(_, rest)| rest.split_once(")$/i"))
            .map(|(alt, _)| alt)
            .expect("RASTER_FILE is /\\.(a|b|…)$/i");
        let mut page: Vec<String> = alternation
            .split('|')
            .flat_map(|e| match e {
                "jpe?g" => vec!["jpg".to_string(), "jpeg".to_string()],
                other => vec![other.to_string()],
            })
            .collect();
        page.sort();
        let candidates = [
            "avif", "bmp", "gif", "heic", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp",
        ];
        let mut served: Vec<String> = candidates
            .iter()
            .filter(|e| raster_type(e).is_some())
            .map(|e| e.to_string())
            .collect();
        served.sort();
        assert_eq!(
            page, served,
            "RASTER_FILE and raster_type name the same extensions"
        );
        assert!(
            raster_type("svg").is_none(),
            "an SVG is never served as an image from this origin"
        );
    }

    /// #270: a body over its route's bound is REFUSED, never cut to size. This listener used to
    /// read the first 64 KB of a larger body and hand the route that — for a held document, a
    /// corrupted document. The handler below reports the body length it was given; an oversized
    /// request must never reach it.
    #[test]
    fn an_oversized_body_is_refused_not_truncated() {
        use std::io::{Read, Write};
        let port = spawn_listener(
            0,
            std::sync::Arc::new(|r: &Request| {
                HttpResponse::ok("text/plain", r.body.len().to_string().into_bytes())
            }),
        )
        .unwrap();
        let send = |path: &str, len: usize| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let head = format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
            );
            s.write_all(head.as_bytes()).unwrap();
            // Only a body the server will read is sent in full; an oversized one is declared and
            // not sent, since the answer must not depend on reading it.
            if len <= service_body_limit(&path[1..]) {
                s.write_all(&vec![b'x'; len]).unwrap();
            }
            let mut raw = String::new();
            let _ = s.read_to_string(&mut raw);
            raw
        };
        let ok = send("/api/send", MAX_BODY_BYTES);
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(
            ok.ends_with(&MAX_BODY_BYTES.to_string()),
            "a body at the bound arrives whole"
        );
        let over = send("/api/send", MAX_BODY_BYTES + 1);
        assert!(
            over.starts_with("HTTP/1.1 413"),
            "one byte over is refused: {over}"
        );
        let held = send("/api/mdrev/hold", super::super::mdrev::HOLD_BODY_LIMIT + 1);
        assert!(
            held.starts_with("HTTP/1.1 413"),
            "hold has its own, larger bound: {held}"
        );
        // #s1428: 256 KiB is what mdrev's viewer puts in one `resolve`; a 413 there is final to it.
        for resolve in ["/api/mdrev/resolve", "/api/mdrev-review/resolve"] {
            let asked = send(resolve, 256 * 1024);
            assert!(asked.starts_with("HTTP/1.1 200"), "{resolve}: {asked}");
            assert!(
                asked.ends_with(&(256 * 1024).to_string()),
                "{resolve}: {asked}"
            );
            let refused = send(resolve, super::super::mdrev::RESOLVE_BODY_LIMIT + 1);
            assert!(refused.starts_with("HTTP/1.1 413"), "{resolve}: {refused}");
        }
    }

    /// A connection that sends nothing must be closed by the read timeout: a browser
    /// preconnect or a phone suspended behind a relay used to keep a thread and two
    /// descriptors for the life of the process.
    #[test]
    fn an_idle_connection_is_closed_by_the_read_timeout() {
        use std::io::Read;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let served = serve_connection_timed(
                stream,
                &|_: &Request| HttpResponse::ok(TEXT_PLAIN, b"too late".to_vec()),
                &AuthGate::same_user(),
                std::time::Duration::from_millis(200),
                RESPONSE_WRITE_TIMEOUT,
            );
            let _ = tx.send(served);
        });
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        client
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        // Send nothing. The server must hang up on its own; a read of 0 is that FIN.
        let mut byte = [0u8; 1];
        let n = client
            .read(&mut byte)
            .expect("the idle socket must be closed, not reset");
        assert_eq!(n, 0, "the server must close an idle connection");
        let served = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the connection thread must end with the read timeout");
        let error = served.expect_err("a timed-out read is an error, not a served request");
        assert!(
            matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "the read must end on its timeout: {error}"
        );
    }

    /// A client that asks for a large buffered reply and never reads it must be dropped by
    /// the write timeout: the writer thread used to block forever, retaining the whole
    /// multi-MB body in RAM.
    #[test]
    fn a_stalled_reader_is_dropped_by_the_write_timeout() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let served = serve_connection_timed(
                stream,
                // Big enough to fill both loopback socket buffers even where tcp_rmem/wmem
                // are tuned large (a too-small body would false-red there, never false-green).
                &|_: &Request| HttpResponse::ok(TEXT_PLAIN, vec![b'x'; 64 * 1024 * 1024]),
                &AuthGate::same_user(),
                REQUEST_READ_TIMEOUT,
                std::time::Duration::from_millis(200),
            );
            let _ = tx.send(served);
        });
        let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            client,
            "GET /big HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        // Never read a byte. The channel is the clock: a writer that never ends fails the
        // recv_timeout below rather than hanging the suite.
        let served = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the stalled writer must end on its write timeout");
        let error = served.expect_err("a timed-out write is an error, not a delivered reply");
        assert!(
            matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "the write must end on its timeout: {error}"
        );
    }

    /// The accept loop must back off errors instead of spinning (the EMFILE busy-spin), and
    /// a refused thread must be an error like any accept error — not a panic that unwinds
    /// the loop and drops the listener. The gaps between successive accepts are checked one
    /// by one: the 50/100/200/400/800 ms ladder, the 1 s cap (a fixed or uncapped sleep
    /// fails), and the reset to 50 ms after a success (an error AFTER the success proves
    /// it). A refused handle backs off at the cap like any error.
    #[test]
    fn the_accept_loop_backs_off_errors_and_survives_a_refused_thread() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let clients: Vec<std::net::TcpStream> = (0..3)
            .map(|_| std::net::TcpStream::connect(("127.0.0.1", port)).unwrap())
            .collect();
        let mut streams = clients
            .iter()
            .map(|_| listener.accept().unwrap().0)
            .collect::<Vec<_>>()
            .into_iter();
        let accepts = AtomicUsize::new(0);
        let at = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let at_in = at.clone();
        let handles = std::sync::Arc::new(AtomicUsize::new(0));
        let served = std::sync::Arc::new(AtomicUsize::new(0));
        let handles_in = handles.clone();
        let served_in = served.clone();
        std::thread::spawn(move || {
            accept_loop(
                || {
                    at_in.lock().unwrap().push(std::time::Instant::now());
                    match accepts.fetch_add(1, Ordering::SeqCst) {
                        0..=4 => Err(std::io::Error::other("fd ceiling (test)")),
                        5 | 6 | 8 => Ok(streams.next().unwrap()),
                        7 => Err(std::io::Error::other("fd ceiling again (test)")),
                        // Park like a quiet listener: the loop under test stays alive.
                        _ => loop {
                            std::thread::park();
                        },
                    }
                },
                || false,
                |stream| {
                    let n = handles_in.fetch_add(1, Ordering::SeqCst);
                    if n == 0 {
                        // The first connection's thread is refused; its stream must drop.
                        drop(stream);
                        return Err(std::io::Error::other("thread ceiling (test)"));
                    }
                    served_in.fetch_add(1, Ordering::SeqCst);
                    drop(stream);
                    Ok(())
                },
                |_| {},
            );
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while served.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            served.load(Ordering::SeqCst),
            2,
            "the loop must serve past the errors and the refused thread"
        );
        assert_eq!(handles.load(Ordering::SeqCst), 3);
        let at = at.lock().unwrap();
        let gap = |i: usize| at[i + 1].duration_since(at[i]).as_millis();
        for (i, least) in [(0, 50), (1, 100), (2, 200), (3, 400), (4, 800)] {
            assert!(
                gap(i) >= least,
                "accept gap {i} must sleep at least {least} ms"
            );
        }
        // The sixth error (the refused handle) sleeps at the cap, not past it. The upper
        // bound still catches an uncapped ladder (that sleep would be 1600 ms) while
        // leaving a loaded machine room to schedule the test thread.
        assert!(gap(5) >= 1000, "the ladder must reach the 1 s cap");
        assert!(gap(5) < 1600, "the cap must hold: gap 5 was {} ms", gap(5));
        // The error after the success sleeps the reset 50 ms, not the old 1 s; without
        // the reset this gap would be the capped 1000 ms.
        assert!(gap(7) >= 50, "the post-reset error must still back off");
        assert!(
            gap(7) < 1000,
            "success must reset the backoff: gap 7 was {} ms",
            gap(7)
        );
    }

    /// The loop says ONE line per error streak, even at the backoff cap: the quiet window
    /// is measured from the end of the sleep, not from before it, or a sustained ceiling
    /// would say a line every second. A success does not re-arm the line, and an error
    /// after a quiet window says its own. The timed core runs the whole ladder with a
    /// 200 ms cap and window; the injected sink counts what production would log.
    #[test]
    fn the_accept_loop_says_one_line_per_error_streak() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut streams = std::iter::once(listener.accept().unwrap().0);
        let accepts = std::sync::Arc::new(AtomicUsize::new(0));
        let accepts_in = accepts.clone();
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let lines_in = lines.clone();
        std::thread::spawn(move || {
            accept_loop_timed(
                || match accepts_in.fetch_add(1, Ordering::SeqCst) {
                    // Ten instant failures climb the ladder to the 200 ms cap.
                    0..=9 => Err(std::io::Error::other("fd ceiling (test)")),
                    10 => Ok(streams.next().unwrap()),
                    // Right after the success: the same streak, no new line.
                    11 => Err(std::io::Error::other("fd ceiling (test)")),
                    // A quiet gap, then a new streak says its own line.
                    12 => {
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        Err(std::io::Error::other("fd ceiling again (test)"))
                    }
                    13 => Err(std::io::Error::other("fd ceiling again (test)")),
                    // Park like a quiet listener: the loop under test stays alive.
                    _ => loop {
                        std::thread::park();
                    },
                },
                || false,
                |stream| {
                    drop(stream);
                    Ok(())
                },
                |error| lines_in.lock().unwrap().push(format!("{error}")),
                std::time::Duration::from_millis(5),
                std::time::Duration::from_millis(200),
                std::time::Duration::from_millis(200),
            );
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        // The park arm is accept #14 (counter 15); reaching it means every say decision
        // has run.
        while accepts.load(Ordering::SeqCst) < 15 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            accepts.load(Ordering::SeqCst) >= 15,
            "the loop must reach the park arm"
        );
        let lines = lines.lock().unwrap();
        assert_eq!(
            lines.len(),
            2,
            "one line per streak, not one per error at the cap: {lines:?}"
        );
        drop(client);
    }

    /// The timeout tests drive the timed cores directly with short bounds; only the source
    /// holds the production wiring. Match the whole calls, not the constant names — a
    /// comment mentioning them must not pass — and pin the fallible spawns and the
    /// EPIPE-safe stderr line.
    #[test]
    fn the_listener_serves_with_the_production_socket_bounds() {
        let source = include_str!("serve.rs");
        let wrapper = source
            .split("fn serve_connection<R: Into<HttpReply>>")
            .nth(1)
            .expect("the serve_connection wrapper");
        let wrapper = &wrapper[..wrapper.find("fn serve_connection_timed").unwrap()];
        assert!(
            wrapper.contains(
                "serve_connection_timed(\n        stream,\n        handler,\n        gate,\n        REQUEST_READ_TIMEOUT,\n        RESPONSE_WRITE_TIMEOUT,\n    )"
            ),
            "the wrapper must pass the production bounds to the timed core"
        );
        let loop_wrapper = source
            .split("fn accept_loop(")
            .nth(1)
            .expect("the accept_loop wrapper");
        let loop_wrapper = &loop_wrapper[..loop_wrapper.find("fn accept_loop_timed").unwrap()];
        assert!(
            loop_wrapper.contains(
                "accept_loop_timed(\n        accept,\n        stopped,\n        handle,\n        say,\n        std::time::Duration::from_millis(50),\n        std::time::Duration::from_secs(1),\n        std::time::Duration::from_secs(1),\n    )"
            ),
            "the wrapper must pass the production backoff bounds to the timed core"
        );
        let listener = source
            .split("pub fn spawn_streaming_listener_gated")
            .nth(1)
            .expect("the listener");
        let listener = &listener[..listener.find("fn accept_loop").unwrap()];
        assert_eq!(
            listener.matches("std::thread::Builder::new()").count(),
            2,
            "the loop thread and every connection thread must spawn fallibly"
        );
        assert!(
            listener.contains("writeln!(std::io::stderr(), \"loopback listener: {error}\")"),
            "the production error line must stay an EPIPE-safe writeln on stderr"
        );
    }

    #[test]
    fn unpaired_large_requests_are_refused_before_their_bodies_arrive() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let port = spawn_listener_gated(
            0,
            std::sync::Arc::new(move |_: &Request| {
                observed.fetch_add(1, Ordering::SeqCst);
                HttpResponse::ok(TEXT_PLAIN, b"unexpected handler call".to_vec())
            }),
            AuthGate::for_test(Some("large-body-token"))
                .with_body_limit("api/large-upload", TEST_ROUTE_BODY_LIMIT)
                .unwrap(),
        )
        .unwrap();
        for (path, length) in [
            ("/api/large-upload", MAX_BODY_BYTES + 1),
            ("/api/large-upload", TEST_ROUTE_BODY_LIMIT),
            ("/api/mdrev/hold", super::super::mdrev::HOLD_BODY_LIMIT),
            (
                "/api/mdrev/resolve",
                super::super::mdrev::RESOLVE_BODY_LIMIT,
            ),
            (
                "/api/mdrev-review/resolve",
                super::super::mdrev::RESOLVE_BODY_LIMIT,
            ),
        ] {
            for authorization in ["", "Authorization: Bearer wrong-token\r\n"] {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                    .unwrap();
                write!(stream, "POST {path} HTTP/1.1\r\nHost: phone.example\r\n{authorization}Content-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
                // Do not send the declared body or close the write side: the gate must answer
                // without waiting for upload bytes or the server's socket timeout.
                let mut response = String::new();
                stream
                    .read_to_string(&mut response)
                    .unwrap_or_else(|error| {
                        panic!("gate waited for an unpaired {path} body ({length} bytes): {error}")
                    });
                assert!(response.starts_with("HTTP/1.1 401"), "{response}");
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_explicit_mdrev_body_budget_overrides_its_default() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let handler: RouteHandler = std::sync::Arc::new(move |r: &Request| {
            observed.fetch_add(1, Ordering::SeqCst);
            assert!(r.body.iter().all(|byte| *byte == b'x'));
            HttpResponse::ok(TEXT_PLAIN, r.body.len().to_string().into_bytes())
        });
        let gate = || AuthGate::for_test(Some("document-token"));
        let limited = spawn_listener_gated(
            0,
            handler.clone(),
            gate()
                .with_body_limit("api/mdrev/hold", MAX_BODY_BYTES)
                .unwrap(),
        )
        .unwrap();
        let default = spawn_listener_gated(0, handler, gate()).unwrap();
        let post = |port, length, send_body| {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                .unwrap();
            write!(stream, "POST /api/mdrev/hold HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer document-token\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
            if send_body {
                stream.write_all(&vec![b'x'; length]).unwrap();
            }
            let mut response = String::new();
            stream
                .read_to_string(&mut response)
                .expect("an over-budget document must be refused before its body arrives");
            response
        };
        let over = post(limited, MAX_BODY_BYTES + 1, false);
        assert!(over.starts_with("HTTP/1.1 413"), "{over}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        for (port, length) in [(limited, MAX_BODY_BYTES), (default, MAX_BODY_BYTES + 1)] {
            let response = post(port, length, true);
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
            assert!(response.ends_with(&length.to_string()), "{response}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn only_an_admitted_exact_route_accepts_large_bodies_without_truncation() {
        use std::io::{Read, Write};
        let port = spawn_listener_gated(
            0,
            std::sync::Arc::new(|r: &Request| {
                HttpResponse::ok("text/plain", r.body.len().to_string().into_bytes())
            }),
            AuthGate::for_test(Some("large-body-token"))
                .with_body_limit("api/large-upload", TEST_ROUTE_BODY_LIMIT)
                .unwrap(),
        )
        .unwrap();
        let send = |path: &str, length: usize, write_body: bool| {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer large-body-token\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
            if write_body {
                stream.write_all(&vec![b'x'; length]).unwrap();
            }
            let mut response = String::new();
            stream
                .read_to_string(&mut response)
                .unwrap_or_else(|error| {
                    panic!("Read image transport response for {path} ({length} bytes): {error}")
                });
            response
        };
        let response = send("/api/large-upload", TEST_ROUTE_BODY_LIMIT, true);
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with(&TEST_ROUTE_BODY_LIMIT.to_string()));
        assert!(
            send("/api/large-upload", TEST_ROUTE_BODY_LIMIT + 1, false).starts_with("HTTP/1.1 413")
        );
        for path in [
            "/api/other-action",
            "/api/send",
            "/api/large-upload/",
            "/api/large-upload-extra",
        ] {
            assert!(
                send(path, MAX_BODY_BYTES + 1, false).starts_with("HTTP/1.1 413"),
                "{path}"
            );
        }
    }

    /// #270: a reply is `no-store` unless its route says otherwise — and a route that does gets
    /// exactly its own header, never a second one the browser would combine with it.
    #[test]
    fn a_route_may_set_its_own_cache_header() {
        let plain = response_head(&HttpResponse::ok("text/plain", b"x".to_vec()), "");
        assert!(plain.contains("Cache-Control: no-store\r\n"));
        let mut cached = HttpResponse::ok("text/javascript", b"x".to_vec());
        cached
            .headers
            .push("Cache-Control: public, max-age=31536000, immutable".to_string());
        let head = response_head(&cached, "");
        assert_eq!(head.matches("Cache-Control").count(), 1, "{head}");
        assert!(head.contains("immutable") && !head.contains("no-store"));
    }

    #[test]
    fn event_stream_frames_flush_and_close_without_a_fake_content_length() {
        use std::io::Write;
        struct Wire {
            bytes: Vec<u8>,
            flushes: usize,
        }
        impl Write for Wire {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.flushes += 1;
                Ok(())
            }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(serde_json::json!({"epoch":2,"sequence":8,"text":"line\nnext"}))
            .unwrap();
        drop(sender);
        let response = HttpReply::events(serde_json::json!({"epoch":2,"sequence":7}), receiver);
        let head = reply_head(&response, "");
        assert!(head.contains("Content-Type: text/event-stream; charset=utf-8"));
        assert!(head.contains("Cache-Control: no-store"));
        assert!(!head.contains("Content-Length:"));
        let mut wire = Wire {
            bytes: Vec::new(),
            flushes: 0,
        };
        write_reply(&mut wire, &head, &response).unwrap();
        assert_eq!(
            wire.flushes, 2,
            "each event is available without waiting for another event"
        );
        let bytes = String::from_utf8(wire.bytes).unwrap();
        let frames: Vec<_> = bytes
            .split("\r\n\r\n")
            .nth(1)
            .unwrap()
            .split("\n\n")
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(frames.len(), 2);
        assert!(frames[0].starts_with("id: 2:7\ndata: "));
        assert!(frames[1].starts_with("id: 2:8\ndata: "));
        let value: serde_json::Value =
            serde_json::from_str(frames[1].split_once("data: ").unwrap().1).unwrap();
        assert_eq!(
            value["text"], "line\nnext",
            "message newlines cannot inject SSE frames"
        );
    }

    #[test]
    fn remote_event_stream_uses_the_existing_secret_mask_policy() {
        // Assemble synthetic keys at runtime so source scans cannot mistake them for credentials.
        let secret = format!("sk-{}", "a".repeat(48));
        let (_, receiver) = std::sync::mpsc::channel();
        let response = mask_reply_under(
            HttpReply::events(serde_json::json!({"text":secret}), receiver),
            "Host: phone.example.ts.net\r\n",
            super::super::mask::MaskPolicy::Remote,
        );
        let mut bytes = Vec::new();
        write_reply(&mut bytes, "", &response).unwrap();
        let masked = String::from_utf8(bytes).unwrap();
        assert!(
            !masked.contains(&secret),
            "SSE must not bypass the existing remote masking policy"
        );
        let value: serde_json::Value =
            serde_json::from_str(masked.trim().strip_prefix("data: ").unwrap()).unwrap();
        assert_ne!(value["text"], secret);
    }

    #[test]
    fn disconnected_event_browser_stops_writing() {
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (_sender, receiver) = std::sync::mpsc::channel();
        let response = HttpReply::events(serde_json::json!({"epoch":1}), receiver);
        assert_eq!(
            write_reply(&mut Closed, "HEAD", &response)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    /// #196 D3b: the `/proc/net/tcp` matcher finds the connecting user by the client
    /// socket's row (its `local_address` is the connection's peer end, `rem_address` our
    /// listener end), and decodes the little-endian address hex + big-endian port hex
    /// correctly. A row that does not match returns nothing.
    #[test]
    fn proc_net_tcp_matcher_reads_the_peer_uid() {
        // 127.0.0.1 = octets [127,0,0,1] → memory-order hex 0100007F; ports big-endian.
        // Peer (client) 127.0.0.1:54321 (0xD431), listener 127.0.0.1:2727 (0x0AA7), uid 501.
        let contents = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 0100007F:D431 0100007F:0AA7 01 00000000:00000000 00:00000000 00000000   501        0 0\n\
   1: 0100007F:1234 0100007F:5678 01 00000000:00000000 00:00000000 00000000  1000        0 0\n";
        let lo = Ipv4Addr::LOCALHOST;
        assert_eq!(
            find_peer_uid(contents, lo, 54321, lo, 2727),
            Some(501),
            "the client row's uid, matched on peer=local / listener=rem"
        );
        // The reversed tuple (listener as peer) must NOT match — direction matters.
        assert_eq!(find_peer_uid(contents, lo, 2727, lo, 54321), None);
        // A tuple absent from the table is unknown, not a wrong uid.
        assert_eq!(find_peer_uid(contents, lo, 9999, lo, 2727), None);
    }

    /// The address/port hex decode in isolation — the endianness that bites.
    #[test]
    fn proc_addr_decodes_endianness() {
        assert_eq!(
            parse_proc_addr("0100007F:0AA7"),
            Some((Ipv4Addr::LOCALHOST, 2727))
        );
        assert_eq!(
            parse_proc_addr("0101A8C0:1F90"), // 192.168.1.1:8080
            Some((Ipv4Addr::new(192, 168, 1, 1), 8080))
        );
        assert_eq!(parse_proc_addr("short:1"), None);
    }

    /// §4.2: with a FOREIGN euid (so the same-user leg is off), the token decides.
    /// No token presented → denied; the right token → admitted (and Set-Cookie when it
    /// came by URL/header, plain OK when it was already a cookie); a wrong token → denied.
    /// Cross-user is exactly a foreign-euid peer, so this IS the shared-Mac deny path.
    #[test]
    fn the_token_gate_admits_only_the_right_token() {
        let lo = std::net::SocketAddr::from(([127, 0, 0, 1], 5000));
        let srv = std::net::SocketAddr::from(([127, 0, 0, 1], 2727));
        let gate = AuthGate::for_test(Some("secret-abc"));
        assert!(matches!(gate.decide(lo, srv, None, false), Access::Denied));
        assert!(matches!(
            gate.decide(lo, srv, Some("nope"), false),
            Access::Denied
        ));
        assert!(matches!(
            gate.decide(lo, srv, Some("secret-abc"), false),
            Access::OkSetCookie
        ));
        assert!(matches!(
            gate.decide(lo, srv, Some("secret-abc"), true),
            Access::Ok
        ));
        // A near-miss (same length, one byte off) is refused — the constant-time compare.
        assert!(matches!(
            gate.decide(lo, srv, Some("secret-abd"), false),
            Access::Denied
        ));
        // Unpaired with a foreign euid on unverifiable-loopback would admit (same-machine);
        // but a foreign euid on VERIFIABLE loopback (our matcher returns a uid) denies.
        // Here the matcher finds no /proc row → unverifiable → unpaired admits, paired denies.
        let unpaired = AuthGate::for_test(None);
        assert!(matches!(unpaired.decide(lo, srv, None, false), Access::Ok));
    }

    /// #s422 (the owner's choice on #s419): while a relay reaches the port, an unpaired gate
    /// refuses a loopback peer it cannot verify, since a raw TCP relay (`tailscale serve --tcp`)
    /// brings a tailnet device in from the loopback with no header or `Host` to tell it by; with
    /// no relay it admits it, as before. A paired gate is unchanged: the token decides. The
    /// relay is asked at each decision, so one set up or taken down is seen.
    #[test]
    fn an_unpaired_gate_refuses_an_unverified_peer_while_a_relay_reaches_its_port() {
        let lo = std::net::SocketAddr::from(([127, 0, 0, 1], 5000));
        let srv = std::net::SocketAddr::from(([127, 0, 0, 1], 2727));
        let relayed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let check: RelayCheck = {
            let relayed = relayed.clone();
            std::sync::Arc::new(move || relayed.load(std::sync::atomic::Ordering::SeqCst))
        };
        let unpaired = AuthGate::for_test(None).with_relay_check(check.clone());
        assert!(matches!(
            unpaired.decide(lo, srv, None, false),
            Access::Denied
        ));
        let v6 = std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 5000));
        let v6_srv = std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, 2727));
        assert!(matches!(
            unpaired.decide(v6, v6_srv, None, false),
            Access::Denied
        ));
        relayed.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(unpaired.decide(lo, srv, None, false), Access::Ok));
        assert!(matches!(
            unpaired.decide(v6, v6_srv, None, false),
            Access::Ok
        ));
        relayed.store(true, std::sync::atomic::Ordering::SeqCst);
        let paired = AuthGate::for_test(Some("secret-422")).with_relay_check(check);
        assert!(matches!(
            paired.decide(lo, srv, None, false),
            Access::Denied
        ));
        assert!(matches!(
            paired.decide(lo, srv, Some("secret-422"), true),
            Access::Ok
        ));
    }

    /// #317: every plain-text reply names its charset — the refusal and the error texts carry an
    /// em dash, which a zh-locale browser decoded as GBK. Held on the constructors and on the
    /// source: no reply in this file spells a bare `"text/plain"`.
    #[test]
    fn every_plain_text_reply_says_utf8() {
        for r in [
            HttpResponse::not_found("x"),
            HttpResponse::unauthorized("x"),
            HttpResponse::forbidden("x"),
            HttpResponse::method_not_allowed("x"),
        ] {
            assert_eq!(r.content_type, "text/plain; charset=utf-8", "{}", r.code);
        }
        let source = include_str!("serve.rs");
        let production = &source[..source.find("#[cfg(test)]\nmod tests").unwrap()];
        let bare = production.matches(concat!("\"text/plain", "\"")).count();
        assert_eq!(bare, 0, "a plain-text reply without its charset");
    }

    /// #341: a refused PAGE load gets the refusal as a page that retries once from itself (a
    /// navigation the page starts carries the Strict cookie a cross-site link withheld), bounded by a
    /// timestamp, and still in the host's words; any other refused request keeps the plain text.
    #[test]
    fn a_refused_page_load_retries_once_in_the_hosts_words() {
        use std::io::{Read, Write};
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the page".to_string()));
        let port = spawn_listener_gated(
            0,
            handler,
            AuthGate::for_test(Some("t0k")).with_refusal("open the dashboard with `agent-metrics`"),
        )
        .unwrap();
        let ask = |dest: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            let head = format!(
                "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nSec-Fetch-Dest: {dest}\r\nConnection: close\r\n\r\n"
            );
            s.write_all(head.as_bytes()).unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        let page = ask("document");
        assert!(page.starts_with("HTTP/1.1 401"), "{page}");
        assert!(
            page.contains("Content-Type: text/html; charset=utf-8"),
            "{page}"
        );
        assert!(page.contains("location.reload()"), "it retries: {page}");
        assert!(
            page.contains("sessionStorage") && page.contains("10000"),
            "once, bounded: {page}"
        );
        assert!(
            page.contains("open the dashboard with `agent-metrics`"),
            "in the host's words: {page}"
        );
        // #s110: and a one-tap way back, a plain link to the page itself (same-site, so it
        // carries the cookie), never a script.
        assert!(
            page.contains("<a class=\"again\" href=\"\">Try again</a>"),
            "Try again: {page}"
        );
        assert!(
            page.contains("min-height:44px"),
            "a finger's target: {page}"
        );
        assert!(!page.contains("Set-Cookie"), "{page}");
        assert!(
            !page.contains("href=\"/pair\""),
            "hosts without pairing keep their own entrypoint"
        );
        let public_page = HttpResponse::refusal_page("use <host> & pair");
        let public_page = String::from_utf8(public_page.body).unwrap();
        assert!(public_page.contains("use &lt;host&gt; &amp; pair"));
        assert!(!public_page.contains("href=\"/pair\""));
        let fetch = ask("empty");
        assert!(
            fetch.contains("Content-Type: text/plain; charset=utf-8")
                && fetch.ends_with("open the dashboard with `agent-metrics`"),
            "a fetch keeps the plain refusal: {fetch}"
        );
    }

    /// #s399: a refused WRITE is said on stderr in one line naming the status and the check that
    /// failed — the gate's token, the route's method, a foreign `Host` or a foreign `Origin`, or the
    /// route's pairing check — with the `Host` and `Origin` as sent, and never the token or a
    /// cookie's value. A write that goes through, and a refused read that is not a page load, say
    /// nothing. Each case writes to a route of its own, so cases running beside it cannot be mixed in.
    #[test]
    fn a_refused_write_says_its_code_its_check_host_and_origin_and_never_the_token() {
        use std::io::{Read, Write};
        let handler: RouteHandler = std::sync::Arc::new(|req: &Request| {
            if let Some(deny) = req.deny_write() {
                return deny;
            }
            HttpResponse::json(r#"{"ok":true}"#.into())
        });
        let paired =
            spawn_listener_gated(0, handler.clone(), AuthGate::for_test(Some("t0k"))).unwrap();
        // Unpaired, and admitting this process's own loopback on every platform: the route's own
        // pairing check is what refuses.
        let mut open = AuthGate::for_test(None);
        open.euid = current_euid();
        let unpaired = spawn_listener_gated(0, handler, open).unwrap();
        let send = |port: u16, head: String| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(head.as_bytes()).unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw.lines().next().unwrap_or("").to_string()
        };
        let said = |route: &str| -> Vec<String> {
            // The line is said after the reply is written; give the listener's thread its turn.
            let needle = format!(" to /{route} — ");
            for _ in 0..100 {
                let lines: Vec<String> = SAID_REFUSALS
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|l| l.contains(&needle))
                    .cloned()
                    .collect();
                if !lines.is_empty() {
                    return lines;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Vec::new()
        };
        let one = |route: &str| -> String {
            let lines = said(route);
            assert_eq!(lines.len(), 1, "one line for /{route}: {lines:?}");
            let line = lines[0].clone();
            assert!(line.starts_with("gate: 20"), "{line}");
            for secret in ["t0k", "wr0ng"] {
                assert!(
                    !line.contains(secret),
                    "never the token or a cookie: {line}"
                );
            }
            line
        };
        let host = format!("127.0.0.1:{paired}");

        // A cross-site POST that carries the token: the route refuses it, 403, foreign Origin.
        let status = send(
            paired,
            format!(
                "POST /api/s399-origin HTTP/1.1\r\nHost: {host}\r\nOrigin: https://evil.example\r\n\
                 Authorization: Bearer t0k\r\nSec-Fetch-Site: cross-site\r\n\
                 User-Agent: s399-test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 403 "), "{status}");
        assert_eq!(
            one("api/s399-origin").split_once(" refused ").unwrap().1,
            format!(
                "a POST to /api/s399-origin — 403, foreign Origin, host {host}, origin \
                 https://evil.example, sec-fetch-site cross-site, referrer -, user-agent s399-test"
            )
        );

        // A rebound Host: 403 too, and the line says it was the Host.
        let status = send(
            paired,
            "POST /api/s399-host HTTP/1.1\r\nHost: rebind.example:80\r\n\
             Authorization: Bearer t0k\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_string(),
        );
        assert!(status.contains(" 403 "), "{status}");
        let line = one("api/s399-host");
        assert!(
            line.contains("— 403, foreign Host, host rebind.example:80, origin -,"),
            "{line}"
        );

        // A token-less POST to a paired gate is refused at the gate, 401, and says whether a
        // cookie came: here one that did not match, never its value.
        let status = send(
            paired,
            format!(
                "POST /api/s399-token?token=wr0ng HTTP/1.1\r\nHost: {host}\r\n\
                 Cookie: {}=wr0ng\r\nReferer: http://{host}/?token=wr0ng\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n",
                cookie_name("t0k")
            ),
        );
        assert!(status.contains(" 401 "), "{status}");
        let line = one("api/s399-token");
        assert!(
            line.contains(
                "a POST to /api/s399-token — 401, no valid token at the gate (a token that did \
                 not match),"
            ),
            "{line}"
        );
        assert!(line.contains(&format!("referrer http://{host},")), "{line}");
        let status = send(
            paired,
            format!(
                "POST /api/s399-nothing HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 401 "), "{status}");
        assert!(
            one("api/s399-nothing").contains("401, no valid token at the gate (no cookie),"),
            "a token-less POST"
        );

        // The gate let it in, unpaired, and the route's own pairing check refused it.
        let open_host = format!("127.0.0.1:{unpaired}");
        let status = send(
            unpaired,
            format!(
                "POST /api/s399-unpaired HTTP/1.1\r\nHost: {open_host}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 401 "), "{status}");
        assert!(
            one("api/s399-unpaired").contains("401, not paired: no valid token (no cookie),"),
            "the route's pairing check"
        );

        // A GET to a write route: 405, the method.
        let status = send(
            paired,
            format!(
                "GET /api/s399-method HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer t0k\r\n\
                 Connection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 405 "), "{status}");
        assert!(
            one("api/s399-method").contains("a GET to /api/s399-method — 405, wrong method"),
            "the method"
        );

        // A write that goes through, and a refused read that is not a page load, say nothing.
        let status = send(
            paired,
            format!(
                "POST /api/s399-fine HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
                 Authorization: Bearer t0k\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 200 "), "{status}");
        let status = send(
            paired,
            format!(
                "GET /api/s399-read HTTP/1.1\r\nHost: {host}\r\nSec-Fetch-Dest: empty\r\n\
                 Connection: close\r\n\r\n"
            ),
        );
        assert!(status.contains(" 401 "), "{status}");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            said("api/s399-fine").is_empty(),
            "a write that went through"
        );
        let quiet_read = SAID_REFUSALS
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("/api/s399-read"));
        assert!(!quiet_read, "a refused read that is not a page load");
    }

    /// #s405: the 403 line names the header the VERDICT found foreign. The trusted-hosts check can
    /// change its answer at any moment (the tailnet names refresh in the background), so a second
    /// check after the reply could name the other header, or none. Here the check says "not ours"
    /// once and "ours" ever after, and the line still says the Origin was foreign; the check is
    /// asked once for the request.
    #[test]
    fn a_refused_write_names_the_header_the_verdict_saw_though_the_trusted_hosts_change() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let check: HostCheck = {
            let asked = asked.clone();
            std::sync::Arc::new(move |host: &str| {
                host == "phone.test" && asked.fetch_add(1, Ordering::SeqCst) > 0
            })
        };
        let handler: RouteHandler = std::sync::Arc::new(|req: &Request| {
            req.deny_write()
                .unwrap_or_else(|| HttpResponse::json(r#"{"ok":true}"#.into()))
        });
        let port = spawn_listener_gated(
            0,
            handler,
            AuthGate::for_test(Some("t0k")).with_trusted_hosts(check),
        )
        .unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(
            format!(
                "POST /api/s405-flip HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://phone.test\r\n\
                 Authorization: Bearer t0k\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        assert!(raw.starts_with("HTTP/1.1 403"), "{raw}");
        let mut line = None;
        for _ in 0..100 {
            line = SAID_REFUSALS
                .lock()
                .unwrap()
                .iter()
                .find(|l| l.contains(" to /api/s405-flip — "))
                .cloned();
            if line.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let line = line.expect("a line for the refused write");
        assert!(
            line.contains("— 403, foreign Origin, host 127.0.0.1:"),
            "the header the verdict saw: {line}"
        );
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "the check is asked once for the request"
        );
    }

    /// #s110: a refused page load's line says when, and where the navigation came from — the
    /// fetch metadata, the user agent and the referrer's origin — and never the token, not even
    /// when the referrer is the pairing URL itself.
    #[test]
    fn a_refusal_line_says_when_and_whence_and_never_the_token() {
        let headers =
            "Host: phone.test\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: navigate\r\n\
                       Sec-Fetch-Dest: document\r\n\
                       Referer: https://box.example.ts.net:2727/?token=s3cr3t#turn-4\r\n\
                       User-Agent: Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 Mobile/15E148\r\n";
        let line = refusal_line(1_791_989_495, "", "no cookie", headers);
        assert_eq!(
            line,
            "gate: 2026-10-14T14:51:35Z refused a page load of / — no cookie, sec-fetch-site \
             cross-site, mode navigate, user -, referrer https://box.example.ts.net:2727, \
             user-agent Mozilla/5.0 (iPhone) AppleWebKit/605.1.15 Mobile/15E148"
        );
        assert!(!line.contains("s3cr3t"));
        assert_eq!(
            refusal_line(0, "markdown", "no cookie", "Host: x\r\n"),
            "gate: 1970-01-01T00:00:00Z refused a page load of /markdown — no cookie, \
             sec-fetch-site -, mode -, user -, referrer -, user-agent -"
        );
        for (raw, origin) in [
            ("http://localhost:8765/go.html", "http://localhost:8765"),
            ("https://a.example?x=1", "https://a.example"),
            ("https://a.example#f", "https://a.example"),
            ("about:blank", "about:blank"),
        ] {
            assert_eq!(referrer_origin(raw), origin);
        }
        for (secs, stamp) in [
            (951_782_400, "2000-02-29T00:00:00Z"),
            (4_102_444_799, "2099-12-31T23:59:59Z"),
        ] {
            assert_eq!(utc_stamp(secs), stamp);
        }
    }

    /// #317: the gate is shared — agent-metrics serves its dashboard through this listener — so a
    /// refused request is told the HOST's way in, not the monitor's; a gate whose host says nothing
    /// keeps the monitor's words.
    #[test]
    fn a_refused_request_is_told_the_hosts_way_in() {
        use std::io::{Read, Write};
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the page".to_string()));
        let refuse = |gate: AuthGate| {
            let port = spawn_listener_gated(0, handler.clone(), gate).unwrap();
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        let host = refuse(
            AuthGate::for_test(Some("t0k")).with_refusal("open the dashboard with `agent-metrics`"),
        );
        assert!(host.starts_with("HTTP/1.1 401"), "{host}");
        assert!(
            host.contains("Content-Type: text/plain; charset=utf-8"),
            "{host}"
        );
        assert!(
            host.ends_with("open the dashboard with `agent-metrics`"),
            "{host}"
        );
        let monitor = refuse(AuthGate::for_test(Some("t0k")));
        assert!(monitor.ends_with(DEFAULT_REFUSAL), "{monitor}");
    }

    /// #313: a client across a network (the phone through `tailscale serve`, whose `Host` is the
    /// tailnet name) gets a big text reply gzipped; a client on this machine, a small body, a
    /// binary body, a non-GET, a refused coding and an already-encoded body are sent as they were.
    #[test]
    fn gzip_is_for_a_client_across_a_network() {
        use std::io::Read;
        let body = "{\"k\":\"a record, repeated\"}\n".repeat(2000).into_bytes();
        let remote = "Host: box.tail0.ts.net\r\nAccept-Encoding: gzip, deflate, br\r\n";
        let gz = gzip_for(
            HttpResponse::ok("text/plain; charset=utf-8", body.clone()),
            "GET",
            remote,
        );
        assert!(
            gz.headers.iter().any(|h| h == "Content-Encoding: gzip"),
            "{:?}",
            gz.headers
        );
        assert!(gz.headers.iter().any(|h| h == "Vary: Accept-Encoding"));
        assert!(
            gz.body.len() * 4 < body.len(),
            "{} of {}",
            gz.body.len(),
            body.len()
        );
        let mut back = Vec::new();
        flate2::read::GzDecoder::new(&gz.body[..])
            .read_to_end(&mut back)
            .unwrap();
        assert_eq!(
            back, body,
            "the bytes the page reads are the bytes the route wrote"
        );
        let json = gzip_for(
            HttpResponse::json(String::from_utf8(body.clone()).unwrap()),
            "GET",
            remote,
        );
        assert!(
            json.headers.iter().any(|h| h == "Content-Encoding: gzip"),
            "JSON too"
        );

        let unchanged = |r: HttpResponse, method: &str, headers: &str| {
            let before = r.body.clone();
            let after = gzip_for(r, method, headers);
            after.body == before
                && !after
                    .headers
                    .iter()
                    .any(|h| h.starts_with("Content-Encoding"))
        };
        let text = || HttpResponse::ok("text/plain; charset=utf-8", body.clone());
        for local in [
            "127.0.0.1:2727",
            "localhost:2727",
            "[::1]:2727",
            "app.localhost",
        ] {
            assert!(
                unchanged(
                    text(),
                    "GET",
                    &format!("Host: {local}\r\nAccept-Encoding: gzip\r\n")
                ),
                "{local} is this machine"
            );
        }
        assert!(
            unchanged(text(), "GET", "Accept-Encoding: gzip\r\n"),
            "no Host: local"
        );
        assert!(
            unchanged(text(), "GET", "Host: box.tail0.ts.net\r\n"),
            "gzip not accepted"
        );
        assert!(
            unchanged(
                text(),
                "GET",
                "Host: box.tail0.ts.net\r\nAccept-Encoding: gzip;q=0, br\r\n"
            ),
            "gzip refused"
        );
        assert!(unchanged(text(), "HEAD", remote), "HEAD");
        assert!(unchanged(text(), "POST", remote), "POST");
        assert!(
            unchanged(
                HttpResponse::ok("text/plain", b"small".to_vec()),
                "GET",
                remote
            ),
            "under the threshold"
        );
        assert!(
            unchanged(HttpResponse::ok("image/png", body.clone()), "GET", remote),
            "not text"
        );
        let mut done = text();
        done.headers.push("Content-Encoding: br".to_string());
        let kept = gzip_for(done, "GET", remote);
        assert_eq!(kept.body, body, "a body a route already encoded");
    }

    /// The same, end to end through a real listener: the head names the encoding and the
    /// COMPRESSED length, so the client reads exactly the gzip stream. The gate is PAIRED and the
    /// request carries the token: an unpaired test gate admits a same-machine peer on macOS but
    /// no one on Linux, where it would demand a same-user uid it cannot verify (CI's 401).
    #[test]
    fn a_remote_client_reads_a_gzipped_reply_whole() {
        use std::io::{Read, Write};
        let body = "{\"k\":\"a record, repeated\"}\n".repeat(2000);
        let served = body.clone();
        let handler: RouteHandler = std::sync::Arc::new(move |_: &Request| {
            HttpResponse::ok("text/plain; charset=utf-8", served.clone().into_bytes())
        });
        let port = spawn_listener_gated(0, handler, AuthGate::for_test(Some("t0k"))).unwrap();
        let get = |host: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                format!("GET /records HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer t0k\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
            let mut raw = Vec::new();
            s.read_to_end(&mut raw).unwrap();
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (
                String::from_utf8_lossy(&raw[..split]).to_string(),
                raw[split + 4..].to_vec(),
            )
        };
        let (head, gz) = get("box.tail0.ts.net:2727");
        assert!(head.contains("Content-Encoding: gzip"), "{head}");
        assert!(
            head.contains(&format!("Content-Length: {}", gz.len())),
            "{head}"
        );
        let mut back = String::new();
        flate2::read::GzDecoder::new(&gz[..])
            .read_to_string(&mut back)
            .unwrap();
        assert_eq!(back, body);
        let (head, plain) = get(&format!("127.0.0.1:{port}"));
        assert!(!head.contains("Content-Encoding"), "{head}");
        assert_eq!(plain, body.as_bytes());
    }

    /// #s832: mdrev's viewer polls a document's text every 6 s with `If-None-Match`, so a reply
    /// carrying an `ETag` is answered 304 with no body while the client names its tag (by the weak
    /// comparison: `W/` aside, in a list, or `*`), and whole once the text changes. Only a GET.
    /// Across a network the text is gzipped and its tag weak, and the poll that names it is a 304.
    #[test]
    fn a_poll_that_names_the_tag_is_answered_304_without_the_text() {
        use std::io::{Read, Write};
        let text = std::sync::Arc::new(std::sync::Mutex::new("# One\n".repeat(3000)));
        let served = text.clone();
        let handler: RouteHandler = std::sync::Arc::new(move |_: &Request| {
            let now = served.lock().unwrap().clone();
            HttpResponse::ok("text/plain; charset=utf-8", now.into_bytes()).with_etag()
        });
        let port = spawn_listener_gated(0, handler, AuthGate::for_test(Some("t0k"))).unwrap();
        let ask = |method: &str, host: &str, extra: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                format!("{method} /api/mdrev/text HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer t0k\r\n{extra}Connection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
            let mut raw = Vec::new();
            s.read_to_end(&mut raw).unwrap();
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (
                String::from_utf8_lossy(&raw[..split]).to_string(),
                raw[split + 4..].to_vec(),
            )
        };
        let tag_of = |head: &str| {
            head.lines()
                .find_map(|l| l.strip_prefix("ETag: "))
                .map(str::to_string)
        };
        let here = format!("127.0.0.1:{port}");
        let (head, body) = ask("GET", &here, "");
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let tag = tag_of(&head).expect("the text carries an ETag");
        assert_eq!(body, text.lock().unwrap().as_bytes());
        for asked in [
            tag.clone(),
            format!("W/{tag}"),
            format!("\"other\", {tag}"),
            "*".to_string(),
        ] {
            let (head, body) = ask("GET", &here, &format!("If-None-Match: {asked}\r\n"));
            assert!(
                head.starts_with("HTTP/1.1 304 Not Modified"),
                "{asked}: {head}"
            );
            assert!(body.is_empty(), "{asked}");
            assert!(!head.contains("Content-Length"), "{head}");
            assert_eq!(tag_of(&head).as_deref(), Some(tag.as_str()), "{head}");
        }
        let (head, _) = ask("GET", &here, "If-None-Match: \"other\"\r\n");
        assert!(head.starts_with("HTTP/1.1 200"), "another tag: {head}");
        let (head, _) = ask(
            "POST",
            &here,
            &format!("If-None-Match: {tag}\r\nContent-Length: 0\r\n"),
        );
        assert!(!head.starts_with("HTTP/1.1 304"), "only a GET: {head}");
        text.lock().unwrap().push_str("## Two\n");
        let (head, body) = ask("GET", &here, &format!("If-None-Match: {tag}\r\n"));
        assert!(head.starts_with("HTTP/1.1 200"), "a changed text: {head}");
        assert!(body.ends_with(b"## Two\n"));
        assert_ne!(
            tag_of(&head),
            Some(tag),
            "the changed text has a tag of its own"
        );

        let remote = "box.tail0.ts.net:2727";
        let (head, _) = ask("GET", remote, "Accept-Encoding: gzip\r\n");
        assert!(head.contains("Content-Encoding: gzip"), "{head}");
        let weak = tag_of(&head).unwrap();
        assert!(weak.starts_with("W/\""), "gzip makes the tag weak: {head}");
        let (head, body) = ask(
            "GET",
            remote,
            &format!("Accept-Encoding: gzip\r\nIf-None-Match: {weak}\r\n"),
        );
        assert!(head.starts_with("HTTP/1.1 304"), "{head}");
        assert!(!head.contains("Content-Encoding"), "{head}");
        assert!(body.is_empty());
    }

    /// #s832: masking gives a tagged body the tag of the bytes it sends, so a masked client's copy
    /// and the desktop's never share a tag, and a poll can never keep a copy masked otherwise.
    #[test]
    fn a_masked_text_carries_the_tag_of_its_masked_bytes() {
        let key = format!("sk-ant-api03-{}", "A".repeat(40));
        let text = format!("the key is {key}\n");
        let reply =
            || HttpResponse::ok("text/plain; charset=utf-8", text.clone().into_bytes()).with_etag();
        let tags = |r: &HttpResponse| {
            r.headers
                .iter()
                .filter_map(|h| h.strip_prefix("ETag: "))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let desk = mask_when(reply(), false);
        let phone = mask_when(reply(), true);
        assert_ne!(phone.body, text.as_bytes(), "the key is masked");
        assert_eq!(tags(&desk), vec![etag_of(text.as_bytes())]);
        assert_eq!(tags(&phone), vec![etag_of(&phone.body)]);
        assert_ne!(tags(&desk), tags(&phone));
    }

    #[test]
    fn mermaid_runtime_http_preserves_cache_and_negotiates_encoding() {
        use std::io::{Read, Write};
        let handler: RouteHandler = std::sync::Arc::new(|req: &Request| {
            super::super::mermaid::route(req.name)
                .unwrap_or_else(|| HttpResponse::not_found("no such runtime"))
        });
        let port =
            spawn_listener_gated(0, handler, AuthGate::for_test(Some("sample-token"))).unwrap();
        let path = super::super::mermaid::RUNTIME_PATH;
        let source = include_bytes!("../../../vendor/mermaid/mermaid.min.js");
        let compressed = include_bytes!("../../../vendor/mermaid/mermaid.min.js.gz");
        for (host, encoding, gzip) in [
            ("127.0.0.1", "gzip", true),
            ("phone.example", "gzip, deflate, br", true),
            ("phone.example", "gzip;q=0, br", false),
            ("phone.example", "*;q=1, gzip;q=0", false),
            ("phone.example", "*;q=0.5", true),
            ("phone.example", "identity", false),
            ("127.0.0.1", "", false),
        ] {
            let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(socket, "GET {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer sample-token\r\nAccept-Encoding: {encoding}\r\nConnection: close\r\n\r\n").unwrap();
            let mut raw = Vec::new();
            socket.read_to_end(&mut raw).unwrap();
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let head = String::from_utf8_lossy(&raw[..split]);
            let body = &raw[split + 4..];
            assert!(head.starts_with("HTTP/1.1 200"), "{head}");
            assert!(
                head.contains("Cache-Control: public, max-age=31536000, immutable"),
                "{head}"
            );
            assert!(!head.contains("no-store"), "{head}");
            assert!(head.contains("Vary: Accept-Encoding"), "{head}");
            assert!(
                head.contains(&format!("Content-Length: {}", body.len())),
                "{head}"
            );
            assert_eq!(head.contains("Content-Encoding: gzip"), gzip, "{head}");
            if gzip {
                assert_eq!(
                    body,
                    compressed.as_slice(),
                    "serve the stored bytes without recompression"
                );
                let mut decoded = Vec::new();
                flate2::read::GzDecoder::new(body)
                    .read_to_end(&mut decoded)
                    .unwrap();
                assert_eq!(decoded, source.as_slice());
            } else {
                assert_eq!(body, source.as_slice(), "byte-identical identity fallback");
            }
        }
        assert!(super::super::mermaid::route("mermaid.js").is_none());
        assert!(super::super::mermaid::route("mermaid/0.0.0.js").is_none());
    }

    #[test]
    fn invalid_precompressed_response_reports_a_server_error() {
        let mut response = HttpResponse::ok(TEXT_PLAIN, b"invalid gzip".to_vec());
        response.headers.push("Content-Encoding: gzip".into());
        let response = identity_for(response, "Accept-Encoding: identity\r\n");
        assert_eq!(response.code, "500 Internal Server Error");
        assert_eq!(response.body, b"could not decode the response");
        assert!(!response
            .headers
            .iter()
            .any(|h| h.starts_with("Content-Encoding:")));
    }

    /// #320: a path the host made public is read without passing the gate — a phone fetches the
    /// page's icon to put it on its Home Screen, and may not carry the pairing cookie when it
    /// does — while everything else, and anything but a GET of that path, is refused as before.
    /// Against the foreign-euid test gate, so the same-user leg admits nothing on any OS.
    #[test]
    fn a_public_path_is_read_without_the_gate() {
        use std::io::{Read, Write};
        let handler: RouteHandler = std::sync::Arc::new(|req: &Request| {
            HttpResponse::ok("text/plain; charset=utf-8", req.name.as_bytes().to_vec())
        });
        let gate = AuthGate::for_test(Some("t0k")).with_public(&["icon.png"]);
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        let send = |line: &str| -> String {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                format!("{line} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        let icon = send("GET /icon.png");
        assert!(icon.starts_with("HTTP/1.1 200"), "{icon}");
        assert!(
            icon.ends_with("icon.png"),
            "the host's route answered it: {icon}"
        );
        assert!(
            !icon.contains("Set-Cookie"),
            "a public read pairs nobody: {icon}"
        );
        for refused in [
            "GET /",
            "GET /icon.png.bak",
            "GET /api/sessions",
            "POST /icon.png",
        ] {
            let reply = send(refused);
            assert!(reply.starts_with("HTTP/1.1 401"), "{refused}: {reply}");
        }
    }

    /// #s151: the trusted-hosts check is asked only for a request a route answers. A refusal and a
    /// public file go out without it, so a slow check (the monitor's looks the tailnet's names up)
    /// cannot hold them; an admitted request with a foreign Host is still judged by it.
    #[test]
    fn only_an_admitted_request_asks_the_trusted_hosts_check() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = asked.clone();
        let check: HostCheck = std::sync::Arc::new(move |host: &str| {
            counter.fetch_add(1, Ordering::SeqCst);
            host == "box.tail0.ts.net:2727"
        });
        let handler: RouteHandler = std::sync::Arc::new(|req: &Request| {
            HttpResponse::ok(
                TEXT_PLAIN,
                format!("origin_ok={}", req.origin_ok).into_bytes(),
            )
        });
        let gate = AuthGate::for_test(Some("t0k"))
            .with_public(&["icon.png"])
            .with_trusted_hosts(check);
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        let send = |line: &str, host: &str, auth: &str| -> String {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                format!("{line} HTTP/1.1\r\nHost: {host}\r\n{auth}Connection: close\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        let refused = send("GET /api/sessions", "box.tail0.ts.net:2727", "");
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
        let icon = send("GET /icon.png", "box.tail0.ts.net:2727", "");
        assert!(icon.starts_with("HTTP/1.1 200"), "{icon}");
        assert!(icon.ends_with("origin_ok=false"), "{icon}");
        assert_eq!(asked.load(Ordering::SeqCst), 0, "neither asked the check");

        let bearer = "Authorization: Bearer t0k\r\n";
        let ours = send("GET /api/sessions", "box.tail0.ts.net:2727", bearer);
        assert!(ours.ends_with("origin_ok=true"), "{ours}");
        let foreign = send("GET /api/sessions", "evil.example:2727", bearer);
        assert!(foreign.ends_with("origin_ok=false"), "{foreign}");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "each admitted foreign Host asked once"
        );
        let loopback = send("GET /api/sessions", &format!("127.0.0.1:{port}"), bearer);
        assert!(loopback.ends_with("origin_ok=true"), "{loopback}");
        assert_eq!(
            asked.load(Ordering::SeqCst),
            2,
            "the loopback needs no check"
        );
    }

    /// A display for the page-pairing cases (#s618): records what it was asked to show, keeps the
    /// Ignore callback for the case to press, and counts withdrawals. Nothing is raised.
    #[derive(Default)]
    struct FakeDisplay {
        can_show: bool,
        shown: std::sync::Mutex<Vec<String>>,
        ignore: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
        withdrawn: std::sync::atomic::AtomicUsize,
        port: std::sync::Mutex<Option<u16>>,
        /// Uses the code (in this page codes' file) while it shows, as a browser typing it in the
        /// moment the display takes to start would.
        use_on_show: Option<std::path::PathBuf>,
    }

    impl CodeDisplay for FakeDisplay {
        fn show(
            &self,
            code: &str,
            _secs: u64,
            port: u16,
            ignored: Box<dyn FnOnce() + Send>,
        ) -> bool {
            if !self.can_show {
                return false;
            }
            *self.port.lock().unwrap() = Some(port);
            self.shown.lock().unwrap().push(code.to_string());
            *self.ignore.lock().unwrap() = Some(ignored);
            if let Some(codes) = &self.use_on_show {
                let used = super::super::pairing::redeem_page_code(
                    codes,
                    code,
                    super::super::pairing::now_secs(),
                );
                assert_eq!(used, super::super::pairing::PageRedeem::Paired);
            }
            true
        }
        fn withdraw(&self) {
            self.withdrawn
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// A paired test gate offering page pairing, its listener's port, the display, and the dir.
    fn page_pairing_gate(
        tag: &str,
        can_show: bool,
    ) -> (u16, std::sync::Arc<FakeDisplay>, std::path::PathBuf) {
        let display = std::sync::Arc::new(FakeDisplay {
            can_show,
            ..FakeDisplay::default()
        });
        page_pairing_gate_with(tag, display)
    }

    /// The directory [`page_pairing_gate`] keeps its codes in for `tag`.
    fn page_pairing_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cr-page-pair-{}-{tag}", std::process::id()))
    }

    /// [`page_pairing_gate`] with a display of the case's own.
    fn page_pairing_gate_with(
        tag: &str,
        display: std::sync::Arc<FakeDisplay>,
    ) -> (u16, std::sync::Arc<FakeDisplay>, std::path::PathBuf) {
        let dir = page_pairing_dir(tag);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the monitor".to_string()));
        let trusted: HostCheck = std::sync::Arc::new(|h: &str| h == "box.tail0.ts.net:2727");
        let gate = AuthGate::for_test(Some("secret-token"))
            .with_pair_codes(dir.join("pair-codes"))
            .with_page_pairing(
                dir.join("page-codes"),
                display.clone(),
                "agent-monitor --pair-code",
            )
            .with_trusted_hosts(trusted);
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        (port, display, dir)
    }

    /// Send `head` (the request line and headers, each ending `\r\n`, no blank line) and `body` to
    /// `port`; `whole` false closes the write half before the headers' blank line.
    fn send_raw(port: u16, head: &str, body: &str, whole: bool) -> String {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        if whole {
            let length = format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(format!("{head}{length}{body}").as_bytes())
                .unwrap();
        } else {
            s.write_all(head.as_bytes()).unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
        }
        let mut raw = String::new();
        let _ = s.read_to_string(&mut raw);
        raw
    }

    /// #s618: a browser on this machine asks, the code is shown on this machine and never in the
    /// reply, one code waits at a time, and the code typed into the page pairs that browser once.
    #[test]
    fn a_browser_on_this_machine_pairs_by_a_code_shown_here() {
        let (port, display, dir) = page_pairing_gate("flow", true);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let page = send_raw(
            port,
            &format!("GET /pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
            "",
            true,
        );
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(
            page.contains("Pair this browser") && page.contains("agent-monitor --pair-code"),
            "the page here asks for a code and names the host's terminal command"
        );
        assert!(
            page.contains("Content-Security-Policy: frame-ancestors 'none'")
                && page.contains("X-Frame-Options: DENY"),
            "the page that asks is never framed: {page}"
        );
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(
            ask.starts_with("HTTP/1.1 200") && ask.contains(r#""shown":"dialog""#),
            "{ask}"
        );
        assert!(!ask.contains("Set-Cookie"), "{ask}");
        let shown = display.shown.lock().unwrap().clone();
        assert_eq!(shown.len(), 1);
        let code = shown[0].clone();
        assert!(
            !ask.contains(&code) && !ask.contains(&code.replace('-', "")),
            "never in the reply"
        );
        let again = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(
            again.starts_with("HTTP/1.1 409"),
            "one code at a time: {again}"
        );
        assert_eq!(
            display.shown.lock().unwrap().len(),
            1,
            "and no second dialog"
        );
        let get = send_raw(
            port,
            &format!("GET /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(get.starts_with("HTTP/1.1 405"), "{get}");
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let wrong = send_raw(port, &pair, "ZZZZ-ZZZZ", true);
        assert!(
            wrong.starts_with("HTTP/1.1 403") && !wrong.contains("Set-Cookie"),
            "{wrong}"
        );
        let right = send_raw(port, &pair, &code.to_lowercase(), true);
        let named = cookie_name("secret-token");
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        assert!(
            right.contains(&format!("Set-Cookie: {named}=secret-token;")),
            "the code is swapped for the usual cookie: {right}"
        );
        assert!(
            display.withdrawn.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "a used code takes its dialog down"
        );
        let twice = send_raw(port, &pair, &code, true);
        assert!(
            twice.starts_with("HTTP/1.1 403"),
            "a code works once: {twice}"
        );
        let home = send_raw(
            port,
            &format!(
                "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {named}=secret-token\r\n"
            ),
            "",
            true,
        );
        assert!(
            home.starts_with("HTTP/1.1 200") && home.contains("the monitor"),
            "{home}"
        );
        // The next ask is spaced.
        let soon = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(
            soon.starts_with("HTTP/1.1 429") && soon.contains("Retry-After:"),
            "{soon}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s618: only a request that came to the loopback as this machine's own may ask for a page
    /// code or redeem one. Each condition flipped alone is refused the ask (no dialog) and the
    /// code (no cookie), and none of those tries burns the code waiting, which still pairs from
    /// here. A raw relay that forges every header passes (design §5): it can ask, never see.
    #[test]
    fn a_page_code_is_asked_for_and_redeemed_only_from_this_machine() {
        let (port, display, dir) = page_pairing_gate("where", true);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.starts_with("HTTP/1.1 200"), "{ask}");
        let code = display.shown.lock().unwrap()[0].clone();
        assert_eq!(
            *display.port.lock().unwrap(),
            Some(port),
            "the display names the page's port"
        );
        let pad = format!("X-Pad: {}\r\n", "a".repeat(9000));
        let flipped: [(&str, String, bool); 9] = [
            (
                "a relay's header",
                format!("{here}X-Forwarded-For: 100.64.0.9\r\n"),
                true,
            ),
            (
                "tailscale's login header",
                format!("{here}Tailscale-User-Login: someone\r\n"),
                true,
            ),
            (
                "the trusted tailnet name",
                "Host: box.tail0.ts.net:2727\r\nOrigin: https://box.tail0.ts.net:2727\r\n".into(),
                true,
            ),
            (
                "a foreign Origin",
                format!("Host: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n"),
                true,
            ),
            (
                "Origin: null",
                format!("Host: 127.0.0.1:{port}\r\nOrigin: null\r\n"),
                true,
            ),
            (
                "a relay's header past the cap",
                format!("{here}{pad}X-Forwarded-For: 100.64.0.9\r\n"),
                true,
            ),
            (
                "a foreign Origin past the cap",
                format!("Host: 127.0.0.1:{port}\r\n{pad}Origin: https://evil.example\r\n"),
                true,
            ),
            (
                "no Host",
                format!("Origin: http://127.0.0.1:{port}\r\n"),
                true,
            ),
            ("headers cut short", here.clone(), false),
        ];
        for (what, headers, whole) in &flipped {
            let ask = send_raw(
                port,
                &format!("POST /api/pair/ask HTTP/1.1\r\n{headers}"),
                "",
                *whole,
            );
            assert!(
                ask.starts_with("HTTP/1.1 403"),
                "{what}: the ask is refused: {ask}"
            );
            assert!(
                ask.contains("--pair-phone"),
                "{what}: and told the phone's way: {ask}"
            );
            // A header section the peer cut short (an end of file before its blank line) carries
            // no body, so a redeem from one never holds a code: that leg is the ask above, and
            // `local_asker`'s own case (#s618 review). The other way out of the header loop, 64 KiB
            // past the cap, is refused on its own (`any_past_cap`), as the past-the-cap legs hold.
            if !*whole {
                continue;
            }
            let typed = send_raw(
                port,
                &format!("POST /api/pair HTTP/1.1\r\n{headers}"),
                &code,
                true,
            );
            assert!(
                !typed.starts_with("HTTP/1.1 200") && !typed.contains("Set-Cookie"),
                "{what}: the page code does not pair from there: {typed}"
            );
        }
        // A code a link carried (`/pair#code=…` posts `?from=link`) is a phone code, never judged
        // against a page code: a site that opens the page with made-up codes spends none of it.
        let link = format!("POST /api/pair?from=link HTTP/1.1\r\n{here}");
        for _ in 0..super::super::pairing::PAIR_CODE_TRIES + 1 {
            let by_link = send_raw(port, &link, &code, true);
            assert!(
                by_link.starts_with("HTTP/1.1 403") && !by_link.contains("Set-Cookie"),
                "a link's code is not a page code: {by_link}"
            );
        }
        assert_eq!(
            display.shown.lock().unwrap().len(),
            1,
            "no refused ask raised a dialog"
        );
        // The forged-loopback relay: every header looks local. It may ask (a dialog the owner
        // sees), and is never told the code; it can only guess, five times per code.
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let right = send_raw(port, &pair, &code, true);
        assert!(
            right.starts_with("HTTP/1.1 200") && right.contains("Set-Cookie"),
            "the tries from elsewhere burned nothing: {right}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s618 review: a code used (or burned) between its mint and its show, while the display was
    /// still starting, is taken down as soon as the show returns, never left up for a dead code.
    #[test]
    fn a_code_gone_before_its_display_took_its_turn_is_taken_down() {
        let tag = "gone-first";
        let display = std::sync::Arc::new(FakeDisplay {
            can_show: true,
            use_on_show: Some(page_pairing_dir(tag).join("page-codes")),
            ..FakeDisplay::default()
        });
        let (port, display, dir) = page_pairing_gate_with(tag, display);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.starts_with("HTTP/1.1 200"), "{ask}");
        assert_eq!(display.shown.lock().unwrap().len(), 1, "it was shown");
        assert_eq!(
            display.withdrawn.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "and taken down, its code already used"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s618: `local_asker` alone, for what a socket in a test cannot flip: a peer that is not on
    /// the loopback. Each condition is flipped by itself against one that passes.
    #[test]
    fn only_this_machines_own_request_is_a_local_asker() {
        let here = "Host: 127.0.0.1:2727\r\nOrigin: http://127.0.0.1:2727\r\n";
        let lo: std::net::SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let lo6: std::net::SocketAddr = "[::1]:50000".parse().unwrap();
        let lan: std::net::SocketAddr = "192.168.1.5:50000".parse().unwrap();
        let tailnet: std::net::SocketAddr = "100.64.0.9:50000".parse().unwrap();
        assert!(local_asker(Some(lo), here, 2727, true, false));
        assert!(local_asker(Some(lo6), here, 2727, true, false));
        assert!(local_asker(
            Some(lo),
            "Host: localhost:2727\r\n",
            2727,
            true,
            false
        ));
        assert!(
            !local_asker(Some(lan), here, 2727, true, false),
            "a LAN peer"
        );
        assert!(
            !local_asker(Some(tailnet), here, 2727, true, false),
            "a tailnet peer"
        );
        assert!(!local_asker(None, here, 2727, true, false), "no peer");
        assert!(
            !local_asker(Some(lo), here, 2727, false, false),
            "cut short"
        );
        assert!(
            !local_asker(Some(lo), here, 2727, true, true),
            "a line past the cap"
        );
        assert!(
            !local_asker(Some(lo), here, 2728, true, false),
            "another port's Host"
        );
        assert!(
            !local_asker(
                Some(lo),
                "Origin: http://127.0.0.1:2727\r\n",
                2727,
                true,
                false
            ),
            "no Host"
        );
        assert!(
            !local_asker(
                Some(lo),
                &format!("{here}X-Forwarded-Host: 127.0.0.1:2727\r\n"),
                2727,
                true,
                false
            ),
            "a relay's header"
        );
    }

    /// #s618: where no dialog can show, the code waits for the terminal command, and the reply
    /// says so; Ignore burns a code shown; five misses burn it and take its dialog down.
    #[test]
    fn a_page_code_not_shown_waits_for_the_terminal_and_ignore_burns_one() {
        use super::super::pairing;
        let (port, _display, dir) = page_pairing_gate("terminal", false);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.starts_with("HTTP/1.1 200"), "{ask}");
        assert!(
            ask.contains(r#""shown":"terminal""#) && ask.contains("agent-monitor --pair-code"),
            "{ask}"
        );
        let code =
            pairing::terminal_page_code(&dir.join("page-codes"), pairing::now_secs()).unwrap();
        assert!(!ask.contains(&code), "{ask}");
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let right = send_raw(port, &pair, &code, true);
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        let _ = std::fs::remove_dir_all(&dir);

        let (port, display, dir) = page_pairing_gate("ignore", true);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        let code = display.shown.lock().unwrap()[0].clone();
        let ignored = display.ignore.lock().unwrap().take().unwrap();
        ignored();
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let after = send_raw(port, &pair, &code, true);
        assert!(
            after.starts_with("HTTP/1.1 403"),
            "Ignore burned it: {after}"
        );
        let _ = std::fs::remove_dir_all(&dir);

        let (port, display, dir) = page_pairing_gate("misses", true);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        let code = display.shown.lock().unwrap()[0].clone();
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        for _ in 0..pairing::PAIR_CODE_TRIES {
            assert!(send_raw(port, &pair, "ZZZZ-ZZZZ", true).starts_with("HTTP/1.1 403"));
        }
        assert!(
            display.withdrawn.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "burned by misses, its dialog goes"
        );
        let after = send_raw(port, &pair, &code, true);
        assert!(after.starts_with("HTTP/1.1 403"), "{after}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s618: a gate built without page pairing answers `/api/pair/ask` as it did before: a route
    /// like any other behind the gate, refused without the cookie; and an unpaired gate with it
    /// offers nothing.
    #[test]
    fn a_gate_without_page_pairing_answers_the_ask_as_before() {
        let dir = std::env::temp_dir().join(format!("cr-page-pair-{}-without", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the monitor".to_string()));
        let gate = AuthGate::for_test(Some("secret-token")).with_pair_codes(dir.join("pair-codes"));
        let port = spawn_listener_gated(0, handler.clone(), gate).unwrap();
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.starts_with("HTTP/1.1 401"), "{ask}");
        let display = std::sync::Arc::new(FakeDisplay {
            can_show: true,
            ..FakeDisplay::default()
        });
        let unpaired = AuthGate::for_test(None).with_page_pairing(
            dir.join("page-codes"),
            display.clone(),
            "agent-monitor --pair-code",
        );
        let port = spawn_listener_gated(0, handler, unpaired).unwrap();
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        // Admitted or refused by the unpaired gate's own rule, as any route is: never the ask's.
        assert!(!ask.contains("\"shown\""), "{ask}");
        assert!(display.shown.lock().unwrap().is_empty());
        assert!(!dir.join("page-codes").exists(), "nothing minted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A token file for the turning-on cases (#s619): a file in the case's dir, which can be told to
    /// fail its create as an unwritable state dir would, and which records each turn.
    struct FakeTokenFile {
        path: std::path::PathBuf,
        fail: bool,
        turned: std::sync::Mutex<Vec<TurnedOn>>,
        /// When set, `read_or_create` waits after writing the file until `released` is.
        hold: std::sync::atomic::AtomicBool,
        released: std::sync::atomic::AtomicBool,
    }

    impl TokenFile for FakeTokenFile {
        fn read(&self) -> Option<String> {
            std::fs::read_to_string(&self.path)
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        }
        fn read_or_create(&self) -> std::io::Result<String> {
            if self.fail {
                return Err(std::io::Error::other("the state dir is not writable"));
            }
            if let Some(t) = self.read() {
                return Ok(t);
            }
            std::fs::write(&self.path, "minted-token")?;
            if self.hold.load(std::sync::atomic::Ordering::SeqCst) {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while !self.released.load(std::sync::atomic::Ordering::SeqCst)
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            Ok("minted-token".into())
        }
        fn turned_on(&self, how: TurnedOn) {
            self.turned.lock().unwrap().push(how);
        }
    }

    /// An UNPAIRED test gate that may be paired while it runs, as the monitor makes it (#s619): its
    /// port, display, token file, latch and dir. A relay reaches its port when `relayed` says so.
    #[allow(clippy::type_complexity)]
    fn turning_on_gate(
        tag: &str,
        fail: bool,
        relayed: bool,
    ) -> (
        u16,
        std::sync::Arc<FakeDisplay>,
        std::sync::Arc<FakeTokenFile>,
        PairLatch,
        std::path::PathBuf,
    ) {
        let dir = page_pairing_dir(tag);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let display = std::sync::Arc::new(FakeDisplay {
            can_show: true,
            ..FakeDisplay::default()
        });
        let file = std::sync::Arc::new(FakeTokenFile {
            path: dir.join("auth-token"),
            fail,
            turned: Default::default(),
            hold: Default::default(),
            released: Default::default(),
        });
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the monitor".to_string()));
        let trusted: HostCheck = std::sync::Arc::new(|h: &str| h == "box.tail0.ts.net:2727");
        let relay: RelayCheck = std::sync::Arc::new(move || relayed);
        let gate = AuthGate::for_test(None)
            .with_turning_on(file.clone())
            .with_pair_codes(dir.join("pair-codes"))
            .with_page_pairing(
                dir.join("page-codes"),
                display.clone(),
                "agent-monitor --pair-code",
            )
            .with_trusted_hosts(trusted)
            .with_relay_check(relay);
        let latch = gate.latch();
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        (port, display, file, latch, dir)
    }

    /// #s619 review: the page's pairing writes the token file and sets the latch in one turn. A
    /// request whose take-up of the file comes between the two waits for the turn, and the monitor
    /// says the page paired it, not its pairing command. The page is held between the two until
    /// the request has had its chance, so a slow machine can only make the case miss the race,
    /// never fail it.
    #[test]
    fn a_request_reading_the_file_mid_pairing_waits_for_the_page_s_turn() {
        let (port, display, file, latch, _dir) = turning_on_gate("turn-on-race", false, false);
        file.hold.store(true, std::sync::atomic::Ordering::SeqCst);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.contains(r#""shown":"dialog""#), "{ask}");
        let code = display.shown.lock().unwrap()[0].clone();
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let pairing = std::thread::spawn(move || send_raw(port, &pair, &code, true));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !file.path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the page never wrote the file"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !latch.is_paired(),
            "between the file's write and the latch's set"
        );
        let get = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
        let other = std::thread::spawn(move || send_raw(port, &get, "", true));
        std::thread::sleep(std::time::Duration::from_millis(300));
        file.released
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = other.join().unwrap();
        let right = pairing.join().unwrap();
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        assert_eq!(*file.turned.lock().unwrap(), vec![TurnedOn::FromThePage]);
    }

    /// #s619: on an unpaired monitor `/pair` says, before it asks, that pairing this browser pairs
    /// the monitor; the code confirmed in the page creates the token file, the gate requires that
    /// token from the next request on, and `/pair` answers as a paired monitor's does.
    #[test]
    fn an_unpaired_monitor_is_paired_by_a_code_confirmed_in_its_page() {
        let (port, display, file, latch, dir) = turning_on_gate("turn-on", false, false);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let page = send_raw(
            port,
            &format!("GET /pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
            "",
            true,
        );
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        let (lead, ask_button) = (
            page.find("Pairing this browser pairs the monitor too")
                .expect("the page says what pairing does here"),
            page.find("id=\"ask\"").expect("the page asks"),
        );
        assert!(lead < ask_button, "it says so before it asks");
        assert!(
            page.contains("requires pairing for every browser and tool that reaches it")
                && page.contains("<code>agent-monitor --pair</code>"),
            "{page}"
        );
        assert!(
            page.contains("Content-Security-Policy: frame-ancestors 'none'")
                && page.contains("X-Frame-Options: DENY"),
            "the page that asks is never framed: {page}"
        );
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.contains(r#""shown":"dialog""#), "{ask}");
        let code = display.shown.lock().unwrap()[0].clone();
        assert!(!ask.contains(&code), "never in the reply");
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let wrong = send_raw(port, &pair, "ZZZZ-ZZZZ", true);
        assert!(
            wrong.starts_with("HTTP/1.1 403") && !wrong.contains("Set-Cookie"),
            "{wrong}"
        );
        assert!(
            !latch.is_paired() && !file.path.exists(),
            "a miss mints nothing"
        );
        let right = send_raw(port, &pair, &code, true);
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        let named = cookie_name("minted-token");
        assert!(
            right.contains(&format!("Set-Cookie: {named}=minted-token;")),
            "the cookie carries the token the file holds: {right}"
        );
        assert_eq!(std::fs::read_to_string(&file.path).unwrap(), "minted-token");
        assert!(latch.is_paired(), "the running gate is paired");
        assert_eq!(*file.turned.lock().unwrap(), vec![TurnedOn::FromThePage]);
        assert!(display.withdrawn.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        // From the next request on, the token is required, on every platform.
        let bare = send_raw(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
            "",
            true,
        );
        assert!(bare.starts_with("HTTP/1.1 401"), "{bare}");
        let home = send_raw(
            port,
            &format!(
                "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: {named}=minted-token\r\n"
            ),
            "",
            true,
        );
        assert!(
            home.starts_with("HTTP/1.1 200") && home.contains("the monitor"),
            "{home}"
        );
        // `/pair` answers as a paired monitor's does, and the used code pairs nothing again.
        let paired_page = send_raw(
            port,
            &format!("GET /pair HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
            "",
            true,
        );
        assert!(
            paired_page.contains("Pairing lets this browser read the monitor")
                && !paired_page.contains("pairs the monitor too"),
            "{paired_page}"
        );
        let twice = send_raw(port, &pair, &code, true);
        assert!(twice.starts_with("HTTP/1.1 403"), "{twice}");
        assert_eq!(file.turned.lock().unwrap().len(), 1, "it turns on once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s619: a token the host's own pairing command (`agent-monitor --pair`) writes while an
    /// unpaired monitor runs is taken up by the request that brings it, which the monitor answers
    /// with the redirect that sets its cookie (what `running_takes_token` reads), and the gate
    /// requires it from then on.
    #[test]
    fn an_unpaired_monitor_takes_up_the_token_its_pairing_command_wrote() {
        let (port, _display, file, latch, dir) = turning_on_gate("take-up", false, false);
        let bare = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
        let _ = send_raw(port, &bare, "", true);
        assert!(!latch.is_paired(), "no file, no pairing");
        std::fs::write(&file.path, "cli-token\n").unwrap();
        let opened = send_raw(
            port,
            &format!("GET /?token=cli-token HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n"),
            "",
            true,
        );
        assert!(opened.starts_with("HTTP/1.1 302"), "{opened}");
        assert!(
            opened.contains(&format!(
                "Set-Cookie: {}=cli-token;",
                cookie_name("cli-token")
            )),
            "{opened}"
        );
        assert!(latch.is_paired());
        assert_eq!(*file.turned.lock().unwrap(), vec![TurnedOn::ByTheFile]);
        let refused = send_raw(port, &bare, "", true);
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s619: a confirmed code whose token cannot be saved sets no cookie and leaves the monitor
    /// unpaired: no browser holds a token the file does not.
    #[test]
    fn an_unpaired_monitor_stays_unpaired_when_its_token_cannot_be_saved() {
        let (port, display, file, latch, dir) = turning_on_gate("unsaved", true, false);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let _ = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        let code = display.shown.lock().unwrap()[0].clone();
        let right = send_raw(
            port,
            &format!("POST /api/pair HTTP/1.1\r\n{here}"),
            &code,
            true,
        );
        assert!(
            right.starts_with("HTTP/1.1 500") && !right.contains("Set-Cookie"),
            "{right}"
        );
        assert!(right.contains("not paired"), "{right}");
        assert!(!latch.is_paired() && file.turned.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s619: an unpaired monitor is paired only by a page code, from this machine's own request: a
    /// phone code left in its file, a code a link carried, and anyone else's request pair nothing,
    /// mint nothing and show nothing; a refused page load is offered pairing only here.
    #[test]
    fn an_unpaired_monitor_is_paired_by_no_code_but_one_shown_here() {
        let (port, display, file, latch, dir) = turning_on_gate("only-here", false, true);
        let here = format!("Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n");
        let pair = format!("POST /api/pair HTTP/1.1\r\n{here}");
        let phone = super::super::pairing::mint_pair_code(
            &dir.join("pair-codes"),
            super::super::pairing::now_secs(),
        )
        .unwrap();
        let left = send_raw(port, &pair, &phone, true);
        assert!(
            left.starts_with("HTTP/1.1 403") && !left.contains("Set-Cookie"),
            "a phone code pairs no unpaired monitor: {left}"
        );
        // From another machine, through a relay's headers or by a tailnet name: never the routes.
        for (what, head) in [
            (
                "relayed",
                format!("POST /api/pair/ask HTTP/1.1\r\n{here}X-Forwarded-For: 100.64.0.9\r\n"),
            ),
            (
                "tailnet name",
                "POST /api/pair/ask HTTP/1.1\r\nHost: box.tail0.ts.net:2727\r\n".to_string(),
            ),
        ] {
            let ask = send_raw(port, &head, "", true);
            assert!(!ask.contains("\"shown\""), "{what}: {ask}");
        }
        assert!(display.shown.lock().unwrap().is_empty(), "nothing shown");
        let ask = send_raw(
            port,
            &format!("POST /api/pair/ask HTTP/1.1\r\n{here}"),
            "",
            true,
        );
        assert!(ask.contains(r#""shown":"dialog""#), "{ask}");
        let code = display.shown.lock().unwrap()[0].clone();
        let linked = send_raw(
            port,
            &format!("POST /api/pair?from=link HTTP/1.1\r\n{here}"),
            &code,
            true,
        );
        assert!(
            linked.starts_with("HTTP/1.1 403") && !linked.contains("Set-Cookie"),
            "a code a link carried is never a page code: {linked}"
        );
        assert!(!latch.is_paired() && !file.path.exists(), "nothing minted");
        // A relay reaches the port, so this machine's own browser is refused (#s422): its page
        // load is offered pairing, and another device's is not.
        let accept = "Accept: text/html\r\n";
        let refused_here = send_raw(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{accept}"),
            "",
            true,
        );
        assert!(
            refused_here.starts_with("HTTP/1.1 401") && refused_here.contains("href=\"/pair\""),
            "{refused_here}"
        );
        let refused_there = send_raw(
            port,
            &format!("GET / HTTP/1.1\r\nHost: box.tail0.ts.net:2727\r\n{accept}"),
            "",
            true,
        );
        assert!(
            refused_there.starts_with("HTTP/1.1 401") && !refused_there.contains("href=\"/pair\""),
            "{refused_there}"
        );
        // The code the link carried was not spent: typed here, it pairs.
        let right = send_raw(port, &pair, &code, true);
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        assert!(latch.is_paired());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #11: a phone pairs by a one-time code, over HTTP, against the foreign-euid test gate (so the
    /// same-user leg can admit nothing on any OS). Without the cookie `/` is refused; `/pair` is
    /// served; a wrong code is refused; the right code sets the gate's cookie; the same code
    /// again is refused; and the cookie then reaches `/`.
    #[test]
    fn a_one_time_code_pairs_a_device_once() {
        use std::io::{Read, Write};
        let dir = std::env::temp_dir().join(format!("cr-pair-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let codes = dir.join("pair-codes");
        let code = super::super::pairing::mint_pair_code(&codes, super::super::pairing::now_secs())
            .unwrap();
        let handler: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::html("the monitor".to_string()));
        let gate = AuthGate::for_test(Some("secret-token")).with_pair_codes(&codes);
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        let send = |req: String| -> String {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(req.as_bytes()).unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        let get = |path: &str, cookie: &str| {
            send(format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{cookie}Connection: close\r\n\r\n"
            ))
        };
        let post = |body: &str| {
            send(format!(
                "POST /api/pair HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ))
        };
        assert!(
            get("/", "").starts_with("HTTP/1.1 401"),
            "unpaired, / is refused"
        );
        let refused_page = send("GET /codex-workspace HTTP/1.1\r\nHost: 127.0.0.1\r\nSec-Fetch-Dest: document\r\nConnection: close\r\n\r\n".to_owned());
        assert!(refused_page.starts_with("HTTP/1.1 401"), "{refused_page}");
        assert!(refused_page.contains("<a class=\"pair\" href=\"/pair\">Pair this device</a>"));
        assert!(
            !refused_page.contains("the monitor"),
            "Private handler never sees an anonymous page load"
        );
        for path in [
            "/monitor-ui/native-entry.js",
            "/codex-workspace/monitor.css",
            "/codex-workspace/pair",
        ] {
            let refused = get(path, "");
            assert!(refused.starts_with("HTTP/1.1 401"), "{path}: {refused}");
            assert!(
                !refused.contains("Pair this device"),
                "Asset refusal does not become a pairing page"
            );
        }
        let page = get("/pair", "");
        assert!(
            page.starts_with("HTTP/1.1 200") && page.contains("Pair this device"),
            "the pairing page needs no cookie: {}",
            &page[..page.len().min(200)]
        );
        let wrong = post("ZZZZ-ZZZZ");
        assert!(
            wrong.starts_with("HTTP/1.1 403") && !wrong.contains("Set-Cookie"),
            "{wrong}"
        );
        let right = post(&super::super::pairing::display_code(&code).to_lowercase());
        assert!(right.starts_with("HTTP/1.1 200"), "{right}");
        let named = cookie_name("secret-token");
        assert!(
            right.contains(&format!("Set-Cookie: {named}=secret-token;"))
                && right.contains("HttpOnly"),
            "the code is swapped for the usual cookie: {right}"
        );
        let again = post(&code);
        assert!(
            again.starts_with("HTTP/1.1 403"),
            "a code works once: {again}"
        );
        let home = get("/", &format!("Cookie: {named}=secret-token\r\n"));
        assert!(
            home.starts_with("HTTP/1.1 200") && home.contains("the monitor"),
            "{home}"
        );
        // An unpaired gate offers no pairing: it has no token to hand out.
        let plain: RouteHandler =
            std::sync::Arc::new(|_: &Request| HttpResponse::not_found("no route"));
        let port2 =
            spawn_listener_gated(0, plain, AuthGate::for_test(None).with_pair_codes(&codes))
                .unwrap();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port2)).unwrap();
        s.write_all(b"GET /pair HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut raw = String::new();
        s.read_to_string(&mut raw).unwrap();
        assert!(
            !raw.contains("Pair this device"),
            "unpaired: no pairing page: {raw}"
        );
    }

    /// #133 wire hardening: `deny_write` gates a write on POST + same-origin + a real
    /// token, in that order (the reply names the first failing condition). A read request
    /// (GET, no token) is refused for a write even from the same user — writing requires
    /// authentication, not just loopback.
    #[test]
    fn deny_write_requires_post_same_origin_and_a_token() {
        let mk = |method, authenticated, origin_ok| Request {
            method,
            name: "api/compose",
            query: "",
            body: b"",
            authenticated,
            origin_ok,
            masked: false,
        };
        // Wrong method → 405, before anything else is even checked.
        assert_eq!(
            mk("GET", true, true).deny_write().unwrap().code,
            "405 Method Not Allowed"
        );
        // Foreign origin → 403.
        assert_eq!(
            mk("POST", true, false).deny_write().unwrap().code,
            "403 Forbidden"
        );
        // Same-origin POST but not authenticated (same-user read, no token) → 401.
        assert_eq!(
            mk("POST", false, true).deny_write().unwrap().code,
            "401 Unauthorized"
        );
        // All three satisfied → proceed.
        assert!(mk("POST", true, true).deny_write().is_none());
    }

    /// The Origin/Host allowlist (§3.2): our own loopback origin (or absent) passes; a
    /// foreign Host (DNS rebinding) or Origin (cross-site fetch) is refused.
    #[test]
    fn origin_allowlist_admits_ours_refuses_foreign() {
        assert!(
            origin_ok("Host: 127.0.0.1:2727\r\n", 2727, None),
            "our host"
        );
        assert!(
            origin_ok("Host: localhost:2727\r\n", 2727, None),
            "localhost alias"
        );
        assert!(
            origin_ok(
                "Host: 127.0.0.1:2727\r\nOrigin: http://127.0.0.1:2727\r\n",
                2727,
                None
            ),
            "our host + our origin (a same-origin POST)"
        );
        assert!(
            origin_ok("", 2727, None),
            "absent headers rely on the token"
        );
        // DNS rebinding: the page is evil.com (rebound to 127.0.0.1), Host says evil.com.
        assert!(
            !origin_ok("Host: evil.com:2727\r\n", 2727, None),
            "foreign host"
        );
        // Cross-site fetch: Host is ours, but the initiating page's Origin is evil.com.
        assert!(
            !origin_ok(
                "Host: 127.0.0.1:2727\r\nOrigin: http://evil.com\r\n",
                2727,
                None
            ),
            "foreign origin"
        );
        // Right host, wrong port — a different local service, not us.
        assert!(
            !origin_ok("Host: 127.0.0.1:9999\r\n", 2727, None),
            "wrong port"
        );
        // #331: a host the server trusts as its own — the machine's tailnet name that
        // `tailscale serve` relays to this port — passes as Host and as Origin; any other does not.
        let tailnet: HostCheck = std::sync::Arc::new(|h: &str| h == "box.tail0.ts.net:2727");
        assert!(
            origin_ok(
                "Host: box.tail0.ts.net:2727\r\nOrigin: https://box.tail0.ts.net:2727\r\n",
                2727,
                Some(&tailnet)
            ),
            "the trusted tailnet name, as Host and Origin"
        );
        assert!(
            origin_ok("Host: BOX.tail0.ts.net:2727\r\n", 2727, Some(&tailnet)),
            "a host name is case-insensitive"
        );
        assert!(
            !origin_ok("Host: box.tail0.ts.net:2727\r\n", 2727, None),
            "…and only when the server trusts it"
        );
        assert!(
            !origin_ok("Host: other.tail0.ts.net:2727\r\n", 2727, Some(&tailnet)),
            "another tailnet name is not ours"
        );
        assert!(
            !origin_ok(
                "Host: box.tail0.ts.net:2727\r\nOrigin: http://evil.com\r\n",
                2727,
                Some(&tailnet)
            ),
            "a trusted Host with a foreign Origin is still a cross-site fetch"
        );
        assert!(
            origin_ok("Host: 127.0.0.1:2727\r\n", 2727, Some(&tailnet)),
            "the loopback stays ours"
        );
    }

    /// `extract_token` reads every carrier with the right precedence and parses a `Cookie:`
    /// header without matching a look-alike key (`xcmauth`). The gate's OWN cookie wins over
    /// the legacy `cmauth`, and a cookie named for another token is never read (#350).
    #[test]
    fn extract_token_reads_query_header_and_cookie() {
        let own = cookie_name("t1");
        let own = Some(own.as_str());
        assert_eq!(
            extract_token("token=q1", "", own),
            (Some("q1".into()), Some(TokenFrom::Presented))
        );
        assert_eq!(
            extract_token("", "Authorization: Bearer h1\r\n", own),
            (Some("h1".into()), Some(TokenFrom::Presented))
        );
        assert_eq!(
            extract_token("", "Cookie: foo=1; cmauth=c1; bar=2\r\n", own),
            (Some("c1".into()), Some(TokenFrom::LegacyCookie)),
            "a pre-#350 cookie is still read"
        );
        let both = format!("Cookie: cmauth=other; {}=t1\r\n", cookie_name("t1"));
        assert_eq!(
            extract_token("", &both, own),
            (Some("t1".into()), Some(TokenFrom::Cookie)),
            "the gate's own cookie wins over the shared slot another server overwrote"
        );
        let foreign = format!("Cookie: {}=t2\r\n", cookie_name("t2"));
        assert_eq!(
            extract_token("", &foreign, own),
            (None, None),
            "another server's cookie is not ours to read"
        );
        // A cookie whose name merely ends in cmauth must not match.
        assert_eq!(
            extract_token("", "Cookie: xcmauth=nope\r\n", own),
            (None, None)
        );
    }

    /// #350: the cookie's name is the token's, stable and distinct per token, and it carries
    /// nothing of the token but a 32-bit digest prefix.
    #[test]
    fn a_gates_cookie_is_named_for_its_token() {
        let a = cookie_name("secret-token");
        assert_eq!(a, cookie_name("secret-token"), "stable");
        assert_ne!(a, cookie_name("another-token"), "distinct per token");
        assert!(
            a.starts_with("cmauth-") && a.len() == "cmauth-".len() + 8,
            "{a}"
        );
        assert!(!a.contains("secret"), "{a}");
        assert!(
            set_cookie_line("secret-token").starts_with(&format!("Set-Cookie: {a}=secret-token;")),
            "{}",
            set_cookie_line("secret-token")
        );
    }

    /// #350, the owner's lock-out: two gated servers with DIFFERENT tokens on one host, one
    /// browser's cookie jar. Pairing the second must not log the browser out of the first —
    /// it did while both wrote `cmauth` — and a browser holding only the legacy cookie is let in
    /// and handed the gate's own.
    #[test]
    fn two_gates_on_one_host_keep_their_own_cookies() {
        use std::io::{Read, Write};
        let serve = |token: &'static str, body: &'static str| {
            let handler: RouteHandler =
                std::sync::Arc::new(move |_: &Request| HttpResponse::html(body.to_string()));
            spawn_listener_gated(0, handler, AuthGate::for_test(Some(token))).unwrap()
        };
        let monitor = serve("monitor-token", "the monitor");
        let metrics = serve("metrics-token", "the metrics");
        let get = |port: u16, path: &str, cookie: &str| -> String {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(
                format!(
                    "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/html\r\n{cookie}Connection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
            let mut raw = String::new();
            s.read_to_string(&mut raw).unwrap();
            raw
        };
        // The one jar: every Set-Cookie either server sends, keyed by NAME (host-scoped).
        let mut jar: Vec<(String, String)> = Vec::new();
        let mut keep = |reply: &str| {
            for line in reply.lines() {
                if let Some(rest) = line.strip_prefix("Set-Cookie: ") {
                    let (name, value) = rest.split(';').next().unwrap().split_once('=').unwrap();
                    jar.retain(|(n, _)| n != name);
                    jar.push((name.to_string(), value.to_string()));
                }
            }
        };
        keep(&get(monitor, "/?token=monitor-token", ""));
        keep(&get(metrics, "/?token=metrics-token", ""));
        assert_eq!(jar.len(), 2, "two servers, two cookies: {jar:?}");
        let header = |jar: &[(String, String)]| {
            format!(
                "Cookie: {}\r\n",
                jar.iter()
                    .map(|(n, v)| format!("{n}={v}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        };
        let home = get(monitor, "/", &header(&jar));
        assert!(
            home.starts_with("HTTP/1.1 200") && home.contains("the monitor"),
            "pairing the second server left the first paired: {home}"
        );
        let other = get(metrics, "/", &header(&jar));
        assert!(
            other.starts_with("HTTP/1.1 200") && other.contains("the metrics"),
            "{other}"
        );
        // A browser paired before #350 holds `cmauth` alone: let in, and given the gate's own.
        let legacy = get(monitor, "/", "Cookie: cmauth=monitor-token\r\n");
        assert!(legacy.starts_with("HTTP/1.1 200"), "{legacy}");
        assert!(
            legacy.contains(&format!(
                "Set-Cookie: {}=monitor-token;",
                cookie_name("monitor-token")
            )),
            "the legacy cookie is answered with the gate's own: {legacy}"
        );
        // ...but the shared slot holding ANOTHER server's token is still a refusal.
        let clobbered = get(monitor, "/", "Cookie: cmauth=metrics-token\r\n");
        assert!(clobbered.starts_with("HTTP/1.1 401"), "{clobbered}");
    }

    /// The gate admits our OWN loopback connection (this test process is the peer and the
    /// listener) and answers a bound gated listener with 200 — the same-user path,
    /// end to end, on whatever platform CI runs. (The cross-user DENY path cannot be
    /// exercised without a second uid; it is covered by the matcher tests above.)
    #[test]
    fn a_gated_listener_admits_its_own_user() {
        use std::io::{Read, Write};
        let handler: RouteHandler =
            std::sync::Arc::new(|_req: &Request| HttpResponse::ok("text/plain", b"ok".to_vec()));
        let port = spawn_listener_gated(0, handler, AuthGate::same_user()).unwrap();
        let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "same-user connection is admitted:\n{resp}"
        );
        assert!(resp.trim_end().ends_with("ok"));
    }

    /// #s417: an unpaired gate that trusts tailnet names (#331) admits the same-machine leg only
    /// for a request no relay brought. `tailscale serve` connects from the loopback and passes
    /// the client's `Host` on (by SNI over TLS, so a client may send `Host: localhost`), and adds
    /// `X-Forwarded-For`/`X-Forwarded-Host`, which the client cannot take off; an unpaired monitor
    /// behind it answered every device on the tailnet with no token. Driven end to end on a bound
    /// listener, so the platform's real peer lookup runs: on macOS the peer is unverifiable, on
    /// Linux it is verifiably this user, and both used to admit these requests.
    #[test]
    fn an_unpaired_gate_refuses_a_request_relayed_under_a_tailnet_name() {
        use std::io::{Read, Write};
        let handler: RouteHandler =
            std::sync::Arc::new(|_req: &Request| HttpResponse::ok("text/plain", b"ok".to_vec()));
        let trusted: HostCheck = std::sync::Arc::new(|h: &str| h == "box.tail0000.ts.net");
        // A refusal the gate sends before the request has all arrived (past the second bound it
        // stops reading) may reach the client as a reset: Linux resets a socket closed with bytes
        // unread. Either way nothing was served, which is all these cases ask.
        let get_at = |port: u16, path: &str, head: &str| {
            let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            if let Err(e) = write!(s, "GET {path} HTTP/1.0\r\n{head}Connection: close\r\n\r\n") {
                return format!("not served: the write failed ({e})");
            }
            let mut resp = String::new();
            match s.read_to_string(&mut resp) {
                Ok(_) => resp,
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
                    format!("not served: reset after {} bytes", resp.len())
                }
                Err(e) => panic!("reading the reply: {e}"),
            }
        };
        let get = |port: u16, host: &str, cookie: &str| {
            get_at(port, "/api/x", &format!("Host: {host}\r\n{cookie}"))
        };
        let unpaired = spawn_listener_gated(
            0,
            handler.clone(),
            AuthGate::same_user()
                .with_trusted_hosts(trusted.clone())
                .with_public(&["icon.png"]),
        )
        .unwrap();
        let relayed = get(unpaired, "box.tail0000.ts.net", "");
        assert!(
            relayed.starts_with("HTTP/1.1 401"),
            "an unpaired gate refuses a request relayed under its tailnet name:\n{relayed}"
        );
        assert!(!relayed.trim_end().ends_with("ok"), "{relayed}");
        // A client behind the relay that names the loopback itself still carries the relay's
        // headers; a name that only starts like an address is not the loopback.
        for head in [
            format!(
                "Host: 127.0.0.1:{unpaired}\r\nX-Forwarded-Host: box.tail0000.ts.net\r\nX-Forwarded-For: 100.64.0.9\r\n"
            ),
            "Host: localhost\r\nX-Forwarded-For: 100.64.0.9\r\n".to_string(),
            "Host: localhost\r\nX-Forwarded-Host: box.tail0000.ts.net\r\n".to_string(),
            "Host: localhost\r\nForwarded: for=100.64.0.9\r\n".to_string(),
            "Host: localhost\r\nTailscale-User-Login: someone\r\n".to_string(),
            "Host: 127.evil.example\r\n".to_string(),
        ] {
            let refused = get_at(unpaired, "/api/x", &head);
            assert!(refused.starts_with("HTTP/1.1 401"), "{head:?} is refused:\n{refused}");
        }
        // A long header before the relay's own cannot push them out of sight: past the 8 KiB cap
        // they are still looked for, and a header section past the second bound counts as
        // relayed. A long header with no relay's header behind it (a big cookie) stays admitted.
        let long = |n: usize| "a".repeat(n);
        for (head, ok) in [
            (
                format!(
                    "Host: localhost\r\nUser-Agent: {}\r\nX-Forwarded-For: 100.64.0.9\r\n",
                    long(9000)
                ),
                false,
            ),
            (
                format!(
                    "Host: localhost\r\nUser-Agent: {}\r\nA-Pad: {}\r\nX-Forwarded-For: 100.64.0.9\r\n",
                    long(9000),
                    long(70_000)
                ),
                false,
            ),
            (
                format!("Host: localhost\r\nUser-Agent: {}\r\n", long(70_000)),
                true,
            ),
            (
                format!("Host: localhost\r\nCookie: c={}\r\n", long(9000)),
                true,
            ),
        ] {
            let resp = get_at(unpaired, "/api/x", &head);
            assert_eq!(
                resp.starts_with("HTTP/1.1 200 OK"),
                ok,
                "a {}-byte header section: {}",
                head.len(),
                resp.lines().next().unwrap_or("")
            );
        }
        // The machine's own loopback names keep the same-machine leg, a tunnel's included, and so
        // does a request with no `Host` (a raw relay sends none: pairing is what closes that).
        for host in [
            format!("127.0.0.1:{unpaired}"),
            format!("localhost:{unpaired}"),
            "127.0.0.1:2727".to_string(),
            "[::1]:2727".to_string(),
        ] {
            let local = get(unpaired, &host, "");
            assert!(
                local.starts_with("HTTP/1.1 200 OK"),
                "Host {host} stays admitted:\n{local}"
            );
        }
        // A header section the peer cuts short (it closes its side before the blank line, as a
        // relay does when its client cancels) is refused: the relay's headers may be what is
        // missing.
        {
            let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, unpaired)).unwrap();
            s.write_all(b"GET /api/x HTTP/1.0\r\nHost: localhost\r\nUser-Agent: aaaa")
                .unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut resp = String::new();
            s.read_to_string(&mut resp).unwrap();
            assert!(
                !resp.starts_with("HTTP/1.1 200"),
                "a cut-short request:\n{resp}"
            );
        }
        let no_host = get_at(unpaired, "/api/x", "");
        assert!(no_host.starts_with("HTTP/1.1 200 OK"), "{no_host}");
        // A public file needs no pairing, relayed or not (#320).
        let icon = get_at(unpaired, "/icon.png", "Host: box.tail0000.ts.net\r\n");
        assert!(icon.starts_with("HTTP/1.1 200 OK"), "{icon}");
        // A gate that trusts no tailnet name (`agent-replay --html`) keeps its posture behind a
        // relay of the reader's own (a codespace's forwarded port, say).
        let plain = spawn_listener_gated(0, handler.clone(), AuthGate::same_user()).unwrap();
        let forwarded = get_at(
            plain,
            "/api/x",
            "Host: x.app.github.dev\r\nX-Forwarded-For: 10.0.0.9\r\n",
        );
        assert!(forwarded.starts_with("HTTP/1.1 200 OK"), "{forwarded}");
        // A paired gate takes the relayed request with its token, as a paired phone's.
        let paired = spawn_listener_gated(
            0,
            handler,
            AuthGate::with_token("secret-s417").with_trusted_hosts(trusted),
        )
        .unwrap();
        let cookie = format!("Cookie: {}=secret-s417\r\n", cookie_name("secret-s417"));
        let with_token = get(paired, "box.tail0000.ts.net", &cookie);
        assert!(
            with_token.starts_with("HTTP/1.1 200 OK"),
            "a paired gate admits the token under its tailnet name:\n{with_token}"
        );
    }

    /// #366: a token-only gate refuses its OWN user's connection without the token — on Linux,
    /// where that peer is verifiably same-user and an ordinary paired gate admits it, as on
    /// macOS — and admits it with the token. Driven end to end on a bound listener, so the
    /// platform's real peer lookup runs.
    #[test]
    fn a_token_only_gate_refuses_its_own_user_without_the_token() {
        use std::io::{Read, Write};
        let handler: RouteHandler =
            std::sync::Arc::new(|_req: &Request| HttpResponse::ok("text/plain", b"ok".to_vec()));
        let gate = AuthGate {
            token_only: true,
            body_limits: Vec::new(),
            ..AuthGate::with_token("secret-366")
        };
        let port = spawn_listener_gated(0, handler, gate).unwrap();
        let get = |target: &str, cookie: &str| {
            let mut s = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            write!(
                s,
                "GET {target} HTTP/1.0\r\nHost: 127.0.0.1\r\n{cookie}Connection: close\r\n\r\n"
            )
            .unwrap();
            let mut resp = String::new();
            s.read_to_string(&mut resp).unwrap();
            resp
        };
        let refused = get("/", "");
        assert!(
            !refused.starts_with("HTTP/1.1 200") && !refused.starts_with("HTTP/1.1 302"),
            "no token, no entry — even for this process's own user:\n{refused}"
        );
        // The token by URL is taken: the cookie is set and the URL loses the secret…
        let paired = get("/?token=secret-366", "");
        let cookie = paired
            .lines()
            .find_map(|l| l.strip_prefix("Set-Cookie: "))
            .and_then(|c| c.split(';').next())
            .unwrap_or_else(|| panic!("the token sets the cookie:\n{paired}"));
        // …and the cookie admits.
        let admitted = get("/", &format!("Cookie: {cookie}\r\n"));
        assert!(
            admitted.starts_with("HTTP/1.1 200 OK"),
            "the cookie admits:\n{admitted}"
        );
    }

    /// `pull_reply_json` splices the provisional records inline (no re-parse) and carries the
    /// committed zone as a `{offset, len}` pointer into the on-disk record log (`null` when
    /// empty) — the Part-2 wire the client range-reads via `/records`.
    #[test]
    fn pull_reply_json_carries_pointer_and_spliced_provisional() {
        let meta = json!({ "t": "meta" });
        let s = pull_reply_json(5, 3, 0, 2, Some((128, 4096)), 1, &[r#"{"id":"p"}"#], &meta);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["epoch"], 5);
        assert_eq!(v["committed_from"], 2);
        assert_eq!(v["committed_ext"]["offset"], 128);
        assert_eq!(v["committed_ext"]["len"], 4096);
        assert_eq!(v["provisional_gen"], 3);
        assert_eq!(v["provisional_from"], 1);
        assert_eq!(v["provisional"].as_array().unwrap().len(), 1);
        assert_eq!(v["provisional"][0]["id"], "p");
        assert_eq!(v["meta"]["t"], "meta");

        // No committed delta (None or zero-length) ⇒ a null pointer, valid empty provisional.
        let v: Value =
            serde_json::from_str(&pull_reply_json(1, 0, 0, 0, None, 0, &[], &meta)).unwrap();
        assert!(v["committed_ext"].is_null());
        assert_eq!(v["provisional"].as_array().unwrap().len(), 0);
        let v: Value =
            serde_json::from_str(&pull_reply_json(1, 0, 0, 3, Some((9, 0)), 0, &[], &meta))
                .unwrap();
        assert!(v["committed_ext"].is_null(), "zero-length ⇒ null pointer");
    }

    /// A FAITHFUL port of the browser client's `consumePull` (src/html/export.js) — every rule,
    /// in the same order: the idle early-return, the epoch resync, the committed
    /// truncate-then-append, the provisional truncate-then-extend, and the cursor adoption.
    /// `dom` stands in for the `#stream` children (one entry per rendered block record).
    /// Drift between this port and the JS is itself a bug — keep them in lockstep.
    #[derive(Default)]
    struct SimClient {
        epoch: u64,
        committed: usize,
        gen: u64,
        index: usize,
        dom: Vec<Value>,
    }

    impl SimClient {
        fn cursor(&self) -> Cursor {
            Cursor {
                epoch: self.epoch,
                committed_id: self.committed,
                provisional_gen: self.gen,
                provisional_index: self.index,
            }
        }
        /// Apply one reply (`committed` already materialized from the `/records` range read,
        /// exactly as the browser driver does before calling consumePull).
        fn consume(&mut self, r: &Value, committed: &[Value]) {
            let provisional = r["provisional"].as_array().expect("provisional array");
            let repoch = r["epoch"].as_u64().expect("epoch");
            if repoch == self.epoch && committed.is_empty() && provisional.is_empty() {
                return; // idle tick
            }
            if repoch != self.epoch {
                self.dom.clear(); // resetFrom(0)
                self.committed = 0;
            }
            if !committed.is_empty() {
                let cf = r["committed_from"].as_u64().expect("committed_from") as usize;
                self.dom.truncate(cf);
                self.committed = cf;
                for b in committed {
                    self.dom.push(b.clone());
                    self.committed += 1;
                }
            }
            let pf = r["provisional_from"].as_u64().expect("provisional_from") as usize;
            self.dom.truncate(self.committed + pf);
            for b in provisional {
                self.dom.push(b.clone());
            }
            self.epoch = repoch;
            self.gen = r["provisional_gen"].as_u64().expect("gen");
            self.index = pf + provisional.len();
        }
        /// One full client poll against the live server: pull, then (phase two) range-read the
        /// committed pointer; a failed/stale range read drops the whole reply, like the browser.
        fn poll(&mut self, live: &SessionService, id: &str) {
            let reply = body(live.pull_response(id, self.cursor()));
            let r: Value = serde_json::from_str(&reply).expect("valid reply JSON");
            let committed: Vec<Value> = match &r["committed_ext"] {
                Value::Null => Vec::new(),
                ext => {
                    let (from, len, epoch) = (
                        ext["offset"].as_u64().unwrap(),
                        ext["len"].as_u64().unwrap(),
                        r["epoch"].as_u64().unwrap(),
                    );
                    match live.records_bytes(id, from, len, epoch) {
                        Err(_) => return, // 409: drop the reply whole; re-pull next tick
                        Ok(bytes) => std::str::from_utf8(&bytes)
                            .expect("utf8 records")
                            .lines()
                            .filter(|l| !l.is_empty())
                            .map(|l| serde_json::from_str(l).expect("valid record"))
                            .collect(),
                    }
                }
            };
            self.consume(&r, &committed);
        }
    }

    /// THE live-client invariant (#54): a long-lived incremental client's DOM must equal, after
    /// EVERY poll, the DOM a freshly-attached client (a page reload) builds from the same server
    /// — the user's "reloading fixes the duplicate" observation, promoted to the oracle. Drives
    /// the real pull_response/records_bytes through appends, a back-patch, activity grouping, a
    /// **The rendezvous probe** (#96): a second invocation finds the running server through the
    /// lock instead of standing up a duplicate. Both signals are required and each is tested for
    /// its own reason — a pid alone is not enough because pids are recycled, a port alone is not
    /// enough because another program may hold it, and a holder with no note has bound nothing to
    /// redirect to yet.
    #[test]
    fn existing_server_is_found_only_when_the_holder_is_alive_and_answering() {
        use crate::cache::{admit, lock, Holder, Presentation};

        let root = std::env::temp_dir().join(format!("cr-rdv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = admit::entry_dir(&root, Presentation::Html, "sid");
        std::fs::create_dir_all(&dir).unwrap();

        // A real listening port and a real live pid that is not ours.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let alive_pid = child.id();

        let write = |pid: u32, note: Option<HtmlNote>| {
            std::fs::write(
                lock::lock_path(&dir),
                serde_json::to_string(&Holder {
                    pid,
                    dir: dir.clone(),
                    note,
                })
                .unwrap(),
            )
            .unwrap();
        };

        write(alive_pid, Some(HtmlNote { port }));
        assert_eq!(
            existing_server(Some(&root), "sid"),
            Some(port),
            "a live holder that is answering IS the hand-off target"
        );

        write(alive_pid, None);
        assert_eq!(
            existing_server(Some(&root), "sid"),
            None,
            "a holder that has not bound yet has nothing to redirect to"
        );

        write(std::process::id(), Some(HtmlNote { port }));
        assert_eq!(
            existing_server(Some(&root), "sid"),
            None,
            "our own lock is not a hand-off target"
        );

        // A dead holder: the port may even still be open (another program), so the pid check is
        // what has to reject this.
        child.kill().ok();
        child.wait().ok();
        write(alive_pid, Some(HtmlNote { port }));
        assert_eq!(
            existing_server(Some(&root), "sid"),
            None,
            "a dead holder is not a hand-off target, whoever holds the port now"
        );

        // A closed port with a live pid: the port probe is what has to reject this.
        let mut child2 = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        drop(listener);
        // Reusing the server's just-freed `port` here was flaky: on a busy CI runner a parallel
        // test can bind that ephemeral port in the window before the probe, so the "closed" port
        // answers and the hand-off is wrongly found (a real port-reuse race, not a bug in the
        // code under test). std can't reserve a bound-but-not-LISTENING port without FFI, so
        // instead probe over FRESH ephemeral ports: each is closed the instant its listener drops,
        // and the ONLY way this loop fails is a parallel bind stealing every one of many tries —
        // astronomically unlikely, and it passes on the first try in the common case.
        let rejected_closed_port = (0..64).any(|_| {
            let closed = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port(); // listener dropped here → `closed` is now a closed port
            write(child2.id(), Some(HtmlNote { port: closed }));
            existing_server(Some(&root), "sid").is_none()
        });
        assert!(
            rejected_closed_port,
            "a live pid that stopped answering is not a hand-off target"
        );
        child2.kill().ok();
        child2.wait().ok();

        assert_eq!(
            existing_server(None, "sid"),
            None,
            "no cache root, no target"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// **The lock's note must name where we serve.** A peer that finds the lock held reads it to
    /// redirect; a `null` note leaves it nowhere to go.
    ///
    /// The bug this pins was one of ordering: the note used to be published right after the
    /// listener bound, but sessions are admitted lazily on their first `/pull`, so at that moment
    /// the process owned nothing and the publish silently did nothing. It is now written when the
    /// entry is admitted — the first moment the lock is ours AND the port is known.
    #[test]
    fn the_lock_note_carries_the_serving_port_once_a_session_is_admitted() {
        use crate::cache::{admit, lock, Presentation};
        use crate::Transcript;

        let base = std::env::temp_dir().join(format!("cr-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("nid.jsonl");
        let bundle = base.join("bundle");
        let root = base.join("cache"); // never the developer's real cache
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(
            &sess,
            "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n",
        )
        .unwrap();

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "nid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("nid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let _ = live.port.set(4321);

        let entry = admit::entry_dir(&root, Presentation::Html, "nid");
        assert!(
            lock::read::<HtmlNote>(&entry).is_none(),
            "nothing is owned before the first pull"
        );

        let _ = live.pull_response("nid", Cursor::default());

        let held = lock::read::<HtmlNote>(&entry).expect("the pull admitted and locked it");
        assert_eq!(held.pid, std::process::id());
        assert_eq!(
            held.note.expect("the note must not be null").port,
            4321,
            "a peer reads this to redirect instead of standing up its own server"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #163: a session a live peer owns is ROUTED, never served a second time.
    ///
    /// The pull answers with a `redirect` record the client acts on by NAVIGATING — deliberately
    /// not an HTTP 302, which `fetch` would follow transparently, leaving the page pulling
    /// another server with a cursor minted against this one's record stream. And when the holder
    /// has taken the lock but not yet published a port there is nowhere to send anyone, so the
    /// reply says that instead of inventing a target or quietly opening a second copy.
    #[test]
    fn a_session_a_peer_holds_is_redirected_not_served() {
        use crate::cache::{admit, lock, Holder};
        use crate::engine::meta_stream::Versions;
        use crate::{SessionCache, Transcript};

        let base = std::env::temp_dir().join(format!("cr-redirect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        let root = base.join("cache"); // never the developer's real cache
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(
            &sess,
            "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n",
        )
        .unwrap();

        // A peer that really exists: a live pid that is not ours, and a port that really answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let peer_port = listener.local_addr().unwrap().port();
        let mut peer = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();

        let service = |port: u16| SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: {
                let c = std::sync::Arc::new(std::sync::OnceLock::new());
                let _ = c.set(port);
                SessionCache::new(HtmlEntries::Per(html_entries(
                    root.clone(),
                    Presentation::Html,
                    Versions::current(Some(render_flavor(&FoldPolicy::default()))),
                    c,
                )))
            },
            port: {
                let c = std::sync::Arc::new(std::sync::OnceLock::new());
                let _ = c.set(port);
                c
            },
        };
        let entry = admit::entry_dir(&root, Presentation::Html, "sid");
        let hold = |note: Option<HtmlNote>| {
            std::fs::create_dir_all(&entry).unwrap();
            std::fs::write(
                lock::lock_path(&entry),
                serde_json::to_string(&Holder {
                    pid: peer.id(),
                    dir: entry.clone(),
                    note,
                })
                .unwrap(),
            )
            .unwrap();
        };

        hold(Some(HtmlNote { port: peer_port }));
        let live = service(9999);
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let r = live.pull_response("sid", Cursor::default());
        assert_eq!(r.code, "200 OK", "a hand-off is an answer, not a failure");
        let v: Value = serde_json::from_str(&body(r)).unwrap();
        assert_eq!(v["t"], json!("redirect"), "held ⇒ route, never serve: {v}");
        assert_eq!(v["url"], json!(handoff_url(peer_port, "sid")));
        assert!(
            !entry.join("records.jsonl").exists(),
            "and nothing of ours was written into the peer's entry"
        );
        drop(live);

        // Same holder, no published port: a real window (it took the lock before it bound).
        hold(None);
        let live = service(9999);
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let r = live.pull_response("sid", Cursor::default());
        assert_eq!(
            r.code, "404 Not Found",
            "`/pull` is a wire surface: a session that cannot be served is not a 200"
        );
        let v: Value = serde_json::from_str(&body(r)).unwrap();
        assert_eq!(v["t"], json!("error"), "nowhere to send anyone: {v}");
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(
            msg.contains(&peer.id().to_string()),
            "the reason names the holder: {msg:?}"
        );
        drop(live);

        // THE SELF-GUARD. The note names OUR port — which a recycled pid plus our own listener
        // would produce — so it is not evidence of a peer. Take the entry; redirecting here would
        // send the page to the server it is already talking to.
        hold(Some(HtmlNote { port: peer_port }));
        let live = service(peer_port);
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        assert_eq!(
            v["t"],
            json!("pull"),
            "a note naming our own port is us: {v}"
        );
        assert_eq!(
            lock::read::<HtmlNote>(&entry).expect("locked").pid,
            std::process::id(),
            "and the entry is now genuinely ours"
        );

        peer.kill().ok();
        peer.wait().ok();
        let _ = std::fs::remove_dir_all(&base);
    }

    /// sub-agent spawn + async completion (queue-op), commits, plus a lagging second client
    /// (missed ticks) and an interleaved third client (a second tab).
    #[test]
    fn incremental_client_always_equals_a_fresh_reload() {
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-sim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(&sess, "").unwrap();

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));

        // A live session's growth, one appended chunk per tick: turns that commit, a tool call
        // whose result back-patches, activity runs that regroup, a spawn whose async completion
        // arrives via a queue-op notification, and a queued prompt that dequeues immediately.
        let chunks: Vec<String> = vec![
            r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-07-26T10:00:00Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-07-26T10:00:01Z"}"#.into(),
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"out"}]},"timestamp":"2026-07-26T10:00:02Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"b2","name":"Grep","input":{"pattern":"x"}}]},"timestamp":"2026-07-26T10:00:03Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"done part 1"}]},"timestamp":"2026-07-26T10:00:04Z"}"#.into(),
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"spawn one"}]},"timestamp":"2026-07-26T10:00:05Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_A","name":"Task","input":{"subagent_type":"gp","description":"child","prompt":"go"}}]},"timestamp":"2026-07-26T10:00:06Z"}"#.into(),
            r#"{"type":"user","toolUseResult":{"agentId":"achild01","status":"async_launched","outputFile":"/t/a.out"},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"async_launched"}]},"timestamp":"2026-07-26T10:00:07Z"}"#.into(),
            "{\"type\":\"queue-operation\",\"operation\":\"enqueue\",\"content\":\"<task-notification>\\n<task-id>achild01</task-id>\\n<tool-use-id>toolu_A</tool-use-id>\\n<status>completed</status>\\n<summary>done</summary>\\n<result>ok</result>\\n</task-notification>\"}".into(),
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next question"}]},"timestamp":"2026-07-26T10:00:08Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"answer"}]},"timestamp":"2026-07-26T10:00:09Z"}"#.into(),
            r#"{"type":"queue-operation","operation":"enqueue","content":"typed ahead"}"#.into(),
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"typed ahead"}]},"timestamp":"2026-07-26T10:00:10Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"final"}]},"timestamp":"2026-07-26T10:00:11Z"}"#.into(),
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"one more"}]},"timestamp":"2026-07-26T10:00:12Z"}"#.into(),
        ];

        let mut steady = SimClient::default(); // polls every tick
        let mut lagging = SimClient::default(); // polls every 3rd tick (missed intervals)
        let mut other_tab = SimClient::default(); // interleaved second client
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&sess)
            .unwrap();
        for (i, chunk) in chunks.iter().enumerate() {
            use std::io::Write;
            writeln!(file, "{chunk}").unwrap();
            file.flush().unwrap();

            steady.poll(&live, "sid");
            if i % 2 == 0 {
                other_tab.poll(&live, "sid"); // a second tab pulling on its own rhythm
            }
            if i % 3 == 2 {
                lagging.poll(&live, "sid");
            }

            // THE ORACLE: a fresh client (a reload) built from the same server state right now.
            let mut fresh = SimClient::default();
            fresh.poll(&live, "sid");
            assert_eq!(
                steady.dom, fresh.dom,
                "tick {i}: steady client diverged from a fresh reload"
            );
            if i % 2 == 0 {
                assert_eq!(
                    other_tab.dom, fresh.dom,
                    "tick {i}: second-tab client diverged from a fresh reload"
                );
            }
            if i % 3 == 2 {
                assert_eq!(
                    lagging.dom, fresh.dom,
                    "tick {i}: lagging client diverged from a fresh reload"
                );
            }
            // And no duplicates by construction: consecutive user turns must have distinct ids.
            let ids: Vec<&str> = steady.dom.iter().filter_map(|b| b["id"].as_str()).collect();
            let mut seen = std::collections::HashSet::new();
            for id in &ids {
                assert!(seen.insert(*id), "tick {i}: duplicate block id {id} in DOM");
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s274: what a phone reads of a long session is pieces of the record log, and secret
    /// masking (#365) reads each reply from its first byte. A reply is whole records, wherever a
    /// piece asked to end, so a masked piece shows no part of a secret — the reviewer's leak was a
    /// piece starting or ending inside a record. Fake secrets are assembled at run time (CI runs
    /// gitleaks over every line).
    #[test]
    fn a_masked_piece_of_the_record_log_shows_no_part_of_a_secret() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base =
            std::env::temp_dir().join(format!("cr-serve-mask-pieces-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        std::fs::create_dir_all(&base).unwrap();
        let key = format!("{}{}", ["sk", "ant", "api03-"].join("-"), "Q".repeat(40));
        let tail = ["PRIVATE", "KEY-----"].join(" ");
        let pem = format!(
            "-----BEGIN RSA {tail}\n{}\n-----END RSA {tail}",
            "Z".repeat(64)
        );
        let mut transcript = String::new();
        for i in 0..6 {
            let text = format!("turn {i}: the key {key} and the block {pem} and more words");
            transcript += &serde_json::json!({"type": "user", "cwd": "/r", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 2), "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "assistant", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 2 + 1), "message": {"role": "assistant", "content": [{"type": "text", "text": format!("noted {i}")}]}}).to_string();
            transcript += "\n";
        }
        std::fs::write(&sess, transcript).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let (end, epoch) = (
            v["committed_ext"]["offset"].as_u64().unwrap()
                + v["committed_ext"]["len"].as_u64().unwrap(),
            v["epoch"].as_u64().unwrap(),
        );
        let whole = live.records_bytes("sid", 0, end, epoch).unwrap();
        assert!(
            String::from_utf8_lossy(&whole).contains(&"Q".repeat(40)),
            "the fixture's records carry the key unmasked on disk"
        );
        let starts: Vec<u64> = std::iter::once(0)
            .chain(
                whole
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| **b == b'\n')
                    .map(|(i, _)| i as u64 + 1),
            )
            .filter(|&at| at < end)
            .collect();
        let mut pieces = 0;
        for &from in &starts {
            for len in (1..=(end - from)).step_by(37) {
                let mut piece = live.records_bytes("sid", from, len, epoch).unwrap();
                super::super::mask::mask_body("application/json; charset=utf-8", &mut piece);
                let text = String::from_utf8_lossy(&piece);
                for part in ["QQQQQQQQ", "ZZZZZZZZ"] {
                    assert!(
                        !text.contains(part),
                        "a piece [{from}, +{len}) masked still shows {part:?}"
                    );
                }
                pieces += 1;
            }
        }
        assert!(pieces > 100, "many cuts were tried: {pieces}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// What a phone is sent of a session whose prompts are `prompts`: the committed records, the
    /// pull reply and the turn index, each as the listener finishes it for a masked client. With
    /// them the committed records unmasked, for a case's premise.
    fn phone_replies(name: &str, prompts: &[String]) -> (String, Vec<(&'static str, String)>) {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let sess = base.join("sid.jsonl");
        let at = |i: usize| {
            format!(
                "2026-07-26T{:02}:{:02}:{:02}Z",
                i / 3600,
                i / 60 % 60,
                i % 60
            )
        };
        let mut transcript = String::new();
        // One more turn after the last, so every prompt's record is committed.
        for (i, text) in prompts
            .iter()
            .map(String::as_str)
            .chain(["that is all"])
            .enumerate()
        {
            transcript += &serde_json::json!({"type": "user", "cwd": "/r", "timestamp": at(i * 2), "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "assistant", "timestamp": at(i * 2 + 1), "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}]}}).to_string();
            transcript += "\n";
        }
        std::fs::write(&sess, transcript).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let end = v["committed_ext"]["offset"].as_u64().unwrap()
            + v["committed_ext"]["len"].as_u64().unwrap();
        let epoch = v["epoch"].as_u64().unwrap();
        let records = live.records_bytes("sid", 0, end, epoch).unwrap();
        let query = format!("session=sid&epoch={epoch}&upto=1000000");
        let index = |masked: bool| {
            let mut req = get_request("turn-index", &query, true);
            req.masked = masked;
            let reply = service_routes(Some(&live), &base, &req);
            assert!(reply.code.starts_with("200"), "{}", reply.code);
            mask_when(reply, masked).body
        };
        let pull = body(live.pull_response("sid", Cursor::default())).into_bytes();
        let plain = live.turn_index_json("sid", epoch, 1_000_000, false);
        assert_eq!(
            String::from_utf8(index(false)).unwrap(),
            String::from_utf8(plain.expect("the plain index")).unwrap(),
            "a client that is sent unmasked records is sent the plain index"
        );
        let plain_index: Value = serde_json::from_slice(&index(false)).unwrap();
        assert_eq!(
            plain_index["turns"].as_array().unwrap().len(),
            prompts.len(),
            "premise: every prompt's turn is in the index"
        );
        let mut replies = vec![("turn index", String::from_utf8(index(true)).unwrap())];
        for (what, plain) in [("records", records.clone()), ("pull", pull)] {
            let mut bytes = plain.clone();
            super::super::mask::mask_body("application/json; charset=utf-8", &mut bytes);
            assert_eq!(bytes.len(), plain.len(), "{what}: the same length");
            replies.push((what, String::from_utf8(bytes).unwrap()));
        }
        for (what, text) in &replies {
            for line in text.lines() {
                serde_json::from_str::<Value>(line)
                    .unwrap_or_else(|e| panic!("{what} is still JSON ({e}): {line}"));
            }
        }
        let _ = std::fs::remove_dir_all(&base);
        (String::from_utf8(records).unwrap(), replies)
    }

    /// `--html`'s shell names its session in its HTML, which is not masked on the way out: a
    /// masked client is served the shell with the title masked, and an unmasked one the page as
    /// it was.
    #[test]
    fn a_masked_client_s_shell_names_no_secret_in_its_title() {
        let base = std::env::temp_dir().join(format!("cr-serve-shell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // A key behind a space, and one the title's own cut leaves short.
        let prefix = ["sk", "ant", "api03-"].join("-");
        let title = format!(
            "tern {prefix}{} and {prefix}Wj4Wj4… · Claude Code",
            "Zq7".repeat(14)
        );
        write_shell(&base, &title, "sid").unwrap();
        let shell = |name: &str, masked: bool| {
            let mut req = get_request(name, "", true);
            req.masked = masked;
            let reply = service_routes(None, &base, &req);
            assert_eq!(reply.code, "200 OK", "{name}");
            body(mask_when(reply, masked))
        };
        let plain = shell("index.html", false);
        assert_eq!(
            plain,
            build_shell(&title, "sid", true, true),
            "an unmasked client's page is as it was"
        );
        for name in ["index.html", "INDEX.HTML"] {
            let masked = shell(name, true);
            for piece in ["Zq7Z", "Wj4W"] {
                assert!(!masked.contains(piece), "{name} still shows {piece}");
            }
            assert_eq!(masked.len(), plain.len(), "{name}: only the title's bytes");
            assert!(
                masked.contains("<title>tern ***") && masked.contains(" · Claude Code</title>"),
                "{name}: the rest of the title stays"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The turn still open is sent inline in the pull reply, not by the record log: its copies
    /// are covered there too.
    #[test]
    fn the_pull_s_open_turn_shows_none_of_a_secret_in_its_label() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let mut prompts = Vec::new();
        for (shape, fill) in SHAPES.iter().zip(["Zjq2", "Wxq3", "Vkq4", "Ybq5", "Gdq6"]) {
            let secret = shaped(shape, fill);
            prompts.push((
                format!("{shape} behind code"),
                format!("key`{secret}`"),
                fill,
            ));
            prompts.push((
                format!("{shape} cut"),
                format!("{}{secret}", "a ".repeat(25)),
                fill,
            ));
        }
        let mut leaks = Vec::new();
        for (i, (name, prompt, fill)) in prompts.iter().enumerate() {
            let base =
                std::env::temp_dir().join(format!("cr-serve-mask-open-{}-{i}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&base).unwrap();
            let sess = base.join("sid.jsonl");
            let line = serde_json::json!({"type": "user", "cwd": "/r", "timestamp": "2026-07-26T10:00:00Z", "message": {"role": "user", "content": [{"type": "text", "text": prompt}]}});
            std::fs::write(&sess, format!("{line}\n")).unwrap();
            let live = SessionService {
                fold: FoldPolicy::default(),
                roots: std::sync::Mutex::new(vec![Root {
                    id: "sid".into(),
                    agent: Agent::CLAUDE,
                    path: sess.clone(),
                    cwd: "/r".into(),
                }]),
                cache: test_cache(&base),
                port: std::sync::Arc::new(std::sync::OnceLock::new()),
            };
            live.cache
                .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
            let mut pull = body(live.pull_response("sid", Cursor::default())).into_bytes();
            let plain = String::from_utf8(pull.clone()).unwrap();
            assert!(
                shown(&plain, fill).is_some(),
                "premise: {name} is in the pull reply itself: {plain}"
            );
            super::super::mask::mask_body("application/json; charset=utf-8", &mut pull);
            let text = String::from_utf8(pull).unwrap();
            serde_json::from_str::<Value>(&text).expect("still JSON");
            if let Some(around) = shown(&text, fill) {
                leaks.push(format!("{name}: {around}"));
            }
            let _ = std::fs::remove_dir_all(&base);
        }
        assert!(
            leaks.is_empty(),
            "{} leaks:\n{}",
            leaks.len(),
            leaks.join("\n")
        );
    }

    /// A made-up secret of each shape the masking knows, filled with `fill` over and over, and
    /// assembled at run time (CI runs gitleaks over every line).
    fn shaped(shape: &str, fill: &str) -> String {
        let of = |n: usize| fill.repeat(n / fill.len() + 1)[..n].to_string();
        match shape {
            "token" => format!("{}{}", ["sk", "ant", "api03-"].join("-"), of(40)),
            "jwt" => format!("eyJ{}.eyJ{}.{}", of(21), of(21), of(24)),
            "bearer" => format!("Bearer {}", of(32)),
            "url" => format!("https://hong:{}@tern.example/r.git", of(15)),
            "private key" => {
                let tail = ["PRIVATE", "KEY-----"].join(" ");
                format!(
                    "-----BEGIN RSA {tail}\n{}\n{}\n-----END RSA {tail}",
                    of(33),
                    of(33)
                )
            }
            _ => unreachable!("{shape}"),
        }
    }

    const SHAPES: [&str; 5] = ["token", "jwt", "bearer", "url", "private key"];

    /// Every four letters in a row of `fill` over and over: what may be nowhere in a masked reply.
    fn pieces_of(fill: &str) -> Vec<String> {
        let twice = fill.repeat(8);
        (0..fill.len())
            .map(|i| twice[i..i + 4].to_string())
            .collect()
    }

    /// Where `text` still shows a piece of `fill`, with a little around it.
    fn shown(text: &str, fill: &str) -> Option<String> {
        let at = pieces_of(fill).iter().find_map(|p| text.find(p.as_str()))?;
        let from = (0..=at.saturating_sub(40))
            .rev()
            .find(|&i| text.is_char_boundary(i))
            .unwrap_or(0);
        Some(text[from..].chars().take(100).collect())
    }

    /// #s1448: a turn's label is its prompt with the marks taken out, so a key behind a word with
    /// a mark between them (code, bold, a link) stands glued to the word there, where no shape
    /// starts. The body and the source are covered and the label showed the key whole. Every
    /// copy a phone reads is covered now: the record, the pull reply and the turn index, which
    /// carries the labels without the text they were cut from.
    #[test]
    fn a_label_that_glues_a_secret_to_a_word_shows_none_of_it() {
        type Form = fn(&str) -> String;
        let forms: [(&str, Form); 3] = [
            ("code", |s| format!("key`{s}` please")),
            ("bold", |s| format!("glued**{s}** now")),
            ("link", |s| format!("see[{s}](https://tern.example/x)")),
        ];
        let mut cases = Vec::new();
        for (f, (form, of)) in forms.iter().enumerate() {
            for (s, shape) in SHAPES.iter().enumerate() {
                // A private key's lines cannot stand inside a link's text or bold on one line;
                // its cut is the other case's.
                if *shape == "private key" {
                    continue;
                }
                let fill = format!("{}q{}", ["Zj", "Wx", "Vk"][f], s + 2);
                cases.push((
                    format!("{shape} behind {form}"),
                    of(&shaped(shape, &fill)),
                    fill,
                ));
            }
        }
        let prompts: Vec<String> = cases.iter().map(|c| c.1.clone()).collect();
        let (plain, replies) = phone_replies("mask-glued", &prompts);
        let mut leaks = Vec::new();
        for (name, _, fill) in &cases {
            assert!(
                shown(&plain, fill).is_some(),
                "premise: {name} is in the log"
            );
            for (what, text) in &replies {
                if let Some(around) = shown(text, fill) {
                    leaks.push(format!("{name}, in the {what}: {around}"));
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "{} leaks:\n{}",
            leaks.len(),
            leaks.join("\n")
        );
    }

    /// #s1448: a label is cut at 80 characters (the Turns pane's at 46), and a secret that runs
    /// into the cut may be shorter than its shape's least length. A secret is put at every column
    /// of the label, of every shape.
    #[test]
    fn a_label_cut_anywhere_in_a_secret_shows_none_of_it() {
        // `column` characters of short words, ending in a space.
        let pad = |column: usize| match column {
            0 => String::new(),
            n if n % 2 == 0 => "a ".repeat(n / 2),
            n => format!("bb {}", "a ".repeat((n - 3) / 2)),
        };
        let fills = ["Zjq2", "Wxq3", "Vkq4", "Ybq5", "Gdq6"];
        let mut prompts = Vec::new();
        for (shape, fill) in SHAPES.iter().zip(fills) {
            for column in (0..=90).filter(|&c| c != 1) {
                prompts.push(format!("{}{}", pad(column), shaped(shape, fill)));
            }
        }
        let (plain, replies) = phone_replies("mask-cut", &prompts);
        let mut leaks = Vec::new();
        for (shape, fill) in SHAPES.iter().zip(fills) {
            assert!(
                shown(&plain, fill).is_some(),
                "premise: {shape} is in the log"
            );
            for (what, text) in &replies {
                if let Some(around) = shown(text, fill) {
                    leaks.push(format!("{shape}, in the {what}: {around}"));
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "{} leaks:\n{}",
            leaks.len(),
            leaks.join("\n")
        );
    }

    /// #s1221: a background command's output is masked like any other output wherever it leaves
    /// the machine: in the records, a search's answer and the turn index, mid-turn and between
    /// turns. The secrets are made up, and assembled at run time (CI runs gitleaks over every
    /// line).
    #[test]
    fn a_background_commands_output_is_masked_like_any_output() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-mask-ends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let sess = base.join("sid.jsonl");
        let key = |fill: &str| format!("{}{}", ["sk", "ant", "api03-"].join("-"), fill.repeat(40));
        let at = |s: u32| format!("2026-12-23T10:00:{s:02}.000Z");
        let notice = |task: &str, what: &str| {
            format!("<task-notification>\n<task-id>{task}</task-id>\n<status>completed</status>\n<summary>Background command \"{what}\" completed (exit code 0)</summary>\n</task-notification>")
        };
        let given = |task: &str, text: String| {
            serde_json::json!({"taskId": task, "status": "completed",
                "statusMessage": format!("Exited with code 0. Full output: /tmp/skua/{task}.output"),
                "createdAt": at(0), "lastUpdatedAt": at(5),
                "result": {"content": [{"type": "text", "text": text}], "isError": false}, "roundLayout": 2})
        };
        // One in the output, one in the description, and one between turns.
        let what = format!("export KEY={}", key("W"));
        let lines = [
            serde_json::json!({"type": "user", "cwd": "/r", "timestamp": at(0), "message": {"role": "user", "content": "print the keys"}}),
            serde_json::json!({"type": "attachment", "timestamp": at(5), "attachment": {"type": "queued_command", "commandMode": "task-notification", "prompt": notice("b1", &what), "taskDelivery": given("b1", format!("the tern key is {}", key("Q")))}}),
            serde_json::json!({"type": "assistant", "timestamp": at(6), "message": {"role": "assistant", "content": [{"type": "text", "text": "One is in."}]}}),
            serde_json::json!({"type": "user", "timestamp": at(20), "origin": {"kind": "task-notification"}, "taskDelivery": given("b2", format!("the skua key is {}", key("Z"))), "message": {"role": "user", "content": notice("b2", "print another")}}),
            serde_json::json!({"type": "assistant", "timestamp": at(21), "message": {"role": "assistant", "content": [{"type": "text", "text": "Both are in."}]}}),
            serde_json::json!({"type": "user", "timestamp": at(30), "message": {"role": "user", "content": "thanks"}}),
            serde_json::json!({"type": "assistant", "timestamp": at(31), "message": {"role": "assistant", "content": [{"type": "text", "text": "Welcome."}]}}),
        ];
        let text: String = lines.iter().map(|v| format!("{v}\n")).collect();
        std::fs::write(&sess, text).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let end = v["committed_ext"]["offset"].as_u64().unwrap()
            + v["committed_ext"]["len"].as_u64().unwrap();
        let epoch = v["epoch"].as_u64().unwrap();
        let fills = ["QQQQQQQQ", "WWWWWWWW", "ZZZZZZZZ"];
        let mut records = live.records_bytes("sid", 0, end, epoch).unwrap();
        let plain = String::from_utf8(records.clone()).unwrap();
        for fill in fills {
            assert!(plain.contains(fill), "premise: {fill} is in the records");
        }
        super::super::mask::mask_body("application/json; charset=utf-8", &mut records);
        let masked = String::from_utf8(records).unwrap();
        assert!(
            masked.contains("the tern key is ") && masked.contains("the skua key is "),
            "the rest of the output stays: {masked}"
        );
        // What the server says of the session besides: its first answer, which holds the turns
        // not yet committed, and the turn index.
        let upto = plain.lines().count();
        let pull = body(live.pull_response("sid", Cursor::default())).into_bytes();
        let index = live.turn_index_json("sid", epoch, upto, true).unwrap();
        let mut replies = vec![("records", masked)];
        for (what, mut bytes) in [("pull", pull), ("turn index", index)] {
            super::super::mask::mask_body("application/json; charset=utf-8", &mut bytes);
            replies.push((what, String::from_utf8(bytes).unwrap()));
        }
        for (what, text) in &replies {
            for fill in fills {
                assert!(!text.contains(fill), "{what} still shows {fill}: {text}");
            }
        }
        // A search by a client sent masked records finds the words of the output, never a secret.
        let total = |lc: &str, masked: bool| {
            let q = super::super::search_match::Query {
                lc: lc.into(),
                whole: false,
                wanted: 0,
                tools: vec![],
            };
            let reply = live.search_json("sid", epoch, upto, &q, masked).unwrap();
            serde_json::from_slice::<Value>(&reply).unwrap()["total"]
                .as_u64()
                .unwrap()
        };
        for (secret, words) in [("qqqqqqqq", "tern key"), ("zzzzzzzz", "skua key")] {
            assert!(total(secret, false) > 0, "premise: {secret} is searched");
            assert_eq!(total(secret, true), 0, "{secret}");
            assert!(total(words, true) > 0, "{words}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s276: the turn index a page reads while its head loads. It lists the turns below the
    /// boundary the page names, read under the log's epoch (a stale one is 409, as `/records`),
    /// and it is the log's own: its sidecar grew a line per committed record. Masked like any
    /// reply to a phone — a turn's label is the prompt's own words. Fake secrets are assembled at
    /// run time (CI runs gitleaks over every line).
    #[test]
    fn the_turn_index_lists_the_turns_below_the_boundary_under_the_epoch() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-turnindex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        std::fs::create_dir_all(&base).unwrap();
        let key = format!("{}{}", ["sk", "ant", "api03-"].join("-"), "Q".repeat(40));
        let mut transcript = String::new();
        for i in 0..6 {
            let text = format!("ask {i} with {key}");
            transcript += &serde_json::json!({"type": "user", "cwd": "/r", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3), "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "assistant", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3 + 1), "message": {"role": "assistant", "content": [{"type": "tool_use", "id": format!("c{i}"), "name": "Bash", "input": {"command": "ls"}}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "user", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3 + 2), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("c{i}"), "content": "out"}]}}).to_string();
            transcript += "\n";
        }
        std::fs::write(&sess, transcript).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let epoch = v["epoch"].as_u64().unwrap();
        let ext = &v["committed_ext"];
        let records = live
            .records_bytes(
                "sid",
                0,
                ext["offset"].as_u64().unwrap() + ext["len"].as_u64().unwrap(),
                epoch,
            )
            .unwrap();
        let recs: Vec<Value> = String::from_utf8(records)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let opens: Vec<usize> = (0..recs.len())
            .filter(|&i| recs[i]["turn"].is_u64() && recs[i]["kind"] == "user")
            .collect();
        assert!(
            opens.len() >= 5,
            "the committed log holds the turns: {opens:?}"
        );

        // The page waits for the records up to the third turn's second record.
        let upto = opens[2] + 1;
        let ix: Value =
            serde_json::from_slice(&live.turn_index_json("sid", epoch, upto, false).unwrap())
                .unwrap();
        assert_eq!(
            (ix["epoch"].as_u64(), ix["upto"].as_u64()),
            (Some(epoch), Some(upto as u64))
        );
        assert_eq!(
            ix["records"].as_u64(),
            Some(recs.len() as u64),
            "a line per committed record"
        );
        let turns = ix["turns"].as_array().unwrap();
        assert_eq!(turns.len(), 3, "the turns that open below the boundary");
        for (t, &r) in turns.iter().zip(&opens) {
            assert_eq!(t["r"].as_u64(), Some(r as u64));
            assert_eq!(
                (&t["id"], &t["turn"], &t["label"]),
                (&recs[r]["id"], &recs[r]["turn"], &recs[r]["label"])
            );
        }
        let calls = |rs: &[Value]| {
            rs.iter()
                .map(|r| r.to_string().matches("\"tool\":\"Bash\"").count())
                .sum::<usize>()
        };
        assert_eq!(
            ix["tools"]["Bash"].as_u64(),
            Some(calls(&recs[..upto]) as u64),
            "the calls below the boundary: {}",
            ix["tools"]
        );

        // A stale epoch is refused, as `/records` refuses it.
        assert_eq!(
            live.turn_index_json("sid", epoch + 1, upto, false),
            Err(StaleEpoch)
        );

        // Masked like any reply a phone reads.
        let mut piece = live.turn_index_json("sid", epoch, upto, false).unwrap();
        assert!(String::from_utf8_lossy(&piece).contains(&"Q".repeat(40)));
        super::super::mask::mask_body("application/json; charset=utf-8", &mut piece);
        assert!(!String::from_utf8_lossy(&piece).contains("QQQQQQQQ"));
        assert!(
            serde_json::from_slice::<Value>(&piece).is_ok(),
            "still JSON once masked"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s278: search for a page still waiting for its first `upto` records. The reply is the
    /// matcher's answer over exactly the records the page would read below the boundary — the log's
    /// own lines — under its epoch (a stale one is 409); the filter's tools alone find the records
    /// holding such a call; and it quotes no text, so a secret in a prompt never leaves in it.
    #[test]
    fn search_answers_the_records_below_the_boundary_and_quotes_nothing() {
        use super::super::search_match::{Found, Query, Tool};
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        std::fs::create_dir_all(&base).unwrap();
        let key = format!("{}{}", ["sk", "ant", "api03-"].join("-"), "Q".repeat(40));
        let mut transcript = String::new();
        for i in 0..6 {
            let text = format!("ask petrel {i} with {key}");
            transcript += &serde_json::json!({"type": "user", "cwd": "/r", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3), "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "assistant", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3 + 1), "message": {"role": "assistant", "content": [{"type": "tool_use", "id": format!("c{i}"), "name": "Bash", "input": {"command": "ls petrel"}}]}}).to_string();
            transcript += "\n";
            transcript += &serde_json::json!({"type": "user", "timestamp": format!("2026-07-26T10:00:{:02}Z", i * 3 + 2), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("c{i}"), "content": "out"}]}}).to_string();
            transcript += "\n";
        }
        std::fs::write(&sess, transcript).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let v: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let epoch = v["epoch"].as_u64().unwrap();
        let ext = &v["committed_ext"];
        let records = live
            .records_bytes(
                "sid",
                0,
                ext["offset"].as_u64().unwrap() + ext["len"].as_u64().unwrap(),
                epoch,
            )
            .unwrap();
        let recs: Vec<Value> = String::from_utf8(records)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let opens: Vec<usize> = (0..recs.len())
            .filter(|&i| recs[i]["kind"] == "user")
            .collect();
        assert!(
            opens.len() >= 5,
            "the committed log holds the turns: {opens:?}"
        );
        let upto = opens[3];
        let query = |lc: &str, wanted: u8, tools: &[&str]| Query {
            lc: lc.into(),
            whole: false,
            wanted,
            tools: tools
                .iter()
                .map(|t| Tool {
                    name: (*t).into(),
                    prefix: false,
                })
                .collect(),
        };
        for q in [
            query("petrel", 0, &[]),
            query("petrel", super::super::search_match::U, &[]),
            query("petrel", super::super::search_match::O, &["Bash"]),
            query("", 0, &["Bash"]),
        ] {
            let reply: Value =
                serde_json::from_slice(&live.search_json("sid", epoch, upto, &q, false).unwrap())
                    .unwrap();
            let mut expect = Found::default();
            for (r, record) in recs[..upto].iter().enumerate() {
                expect.take(r, record, &q);
            }
            assert_eq!(
                reply,
                expect.reply(epoch, upto),
                "the matcher over the records below the boundary: {q:?}"
            );
            assert!(
                reply["records"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r[0].as_u64().unwrap() < upto as u64),
                "nothing at or past the boundary"
            );
        }
        let user: Value = serde_json::from_slice(
            &live
                .search_json(
                    "sid",
                    epoch,
                    upto,
                    &query("petrel", super::super::search_match::U, &[]),
                    false,
                )
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            user["total"].as_u64(),
            Some(3),
            "the three prompts below the boundary: {user}"
        );
        let calls: Value = serde_json::from_slice(
            &live
                .search_json("sid", epoch, upto, &query("", 0, &["bash"]), false)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            calls["records"].as_array().unwrap().len(),
            3,
            "the filter finds each call: {calls}"
        );

        // Nothing quoted: not the prompt's words, not the secret in it.
        let raw = String::from_utf8(
            live.search_json("sid", epoch, upto, &query("petrel", 0, &[]), false)
                .unwrap(),
        )
        .unwrap();
        assert!(!raw.contains("petrel") && !raw.contains("QQQQ"), "{raw}");

        // A client sent masked records (#365) is answered from masked records: the key's
        // characters are found unmasked, and never through the mask, so a count cannot read a
        // masked secret back one character at a time.
        let total = |masked: bool| {
            let reply: Value = serde_json::from_slice(
                &live
                    .search_json("sid", epoch, upto, &query("qqqq", 0, &[]), masked)
                    .unwrap(),
            )
            .unwrap();
            reply["total"].as_u64().unwrap()
        };
        assert!(total(false) >= 3, "the key is in every prompt");
        assert_eq!(
            total(true),
            0,
            "a masked client's search never sees the key"
        );

        // A stale epoch is refused, as `/records` refuses it.
        assert_eq!(
            live.search_json("sid", epoch + 1, upto, &query("petrel", 0, &[]), false),
            Err(SearchRefusal::Stale(StaleEpoch))
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1442: a session is let go half a minute after its last reader and taken up again by the
    /// next, as another resident whose counters used to start from the same numbers. The open turn
    /// as last drawn is kept beside the session, so after the session had grown by a turn a fresh
    /// reader was sent the turn before it, and on every look after that.
    #[test]
    fn a_session_let_go_and_taken_up_again_sends_its_newest_turn() {
        let_go("newest", |live, sess| {
            for n in 1..=3 {
                grow(sess, &[&asked(n), &answered(n)]);
                live.cache.reap(0);
                let v: Value =
                    serde_json::from_str(&body(live.pull_response("sid", Cursor::default())))
                        .unwrap();
                let open = v["provisional"].to_string();
                assert!(open.contains(&format!("the answer {n}")), "{n}: {open}");
                assert_eq!(v["provisional"].as_array().unwrap().len(), 2, "{open}");
            }
        });
    }

    /// The same numbers told a page that had been away (a phone asleep) that nothing had changed: a
    /// call's result, or how long the turn took, goes into a record the page holds, so no count
    /// moves. A page that stayed went without the length too, until something else moved the count.
    /// Here one session is let go before every look, and one never is. Either page holds what a
    /// server that never saw the session draws, ids aside (a session taken up again numbers past
    /// every id it has given, `RecordStore::adopt`). Where nothing changed a page is sent nothing: a
    /// hidden tab asks about once a minute, and would be sent the whole open turn each time.
    #[test]
    fn a_page_that_comes_back_holds_what_a_new_server_draws() {
        const CALLED: &str = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"ls"}}]},"timestamp":"2026-07-26T10:02:01Z"}"#;
        const RETURNED: &str = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"three terns"}]},"timestamp":"2026-07-26T10:02:02Z"}"#;
        const TOOK: &str = r#"{"type":"system","subtype":"turn_duration","durationMs":7000,"timestamp":"2026-07-26T10:02:09Z"}"#;
        let_go("away", |live, sess| {
            let mut page = SimClient::default();
            let kept = serving(sess, &sess.with_file_name("kept"));
            let mut stayed = SimClient::default();
            let steps = [
                asked(1),
                answered(1),
                asked(2),
                CALLED.into(),
                RETURNED.into(),
                answered(2),
                TOOK.into(),
                asked(3),
                answered(3),
            ];
            for (n, line) in steps.iter().enumerate() {
                grow(sess, &[line]);
                live.cache.reap(0);
                page.poll(live, "sid");
                let mut fresh = SimClient::default();
                let elsewhere = sess.with_file_name(format!("server-{n}"));
                fresh.poll(&serving(sess, &elsewhere), "sid");
                assert_eq!(drawn(&page), drawn(&fresh), "after line {n}: {line}");
                stayed.poll(&kept, "sid");
                assert_eq!(drawn(&stayed), drawn(&fresh), "stayed, line {n}: {line}");
                live.cache.reap(0);
                let quiet: Value =
                    serde_json::from_str(&body(live.pull_response("sid", page.cursor()))).unwrap();
                assert_eq!(quiet["provisional"], json!([]), "after line {n}: {line}");
                assert!(quiet["meta"].is_null() && quiet["committed_ext"].is_null());
            }
            let held = serde_json::to_string(&page.dom).unwrap();
            assert!(held.contains("three terns") && held.contains("the answer 3"));
            assert!(held.contains(r#""dur":7"#), "{held}");
        });
    }

    /// #s1444: a session let go and taken up again started at epoch 1 each time, so where its file
    /// had been REWRITTEN meanwhile a page that was away took the new settled turns for the ones it
    /// held, and kept the old above the new until a reload. Such a page holds what one opened now
    /// does, whichever way the file changed and wherever the server keeps the session, and what it
    /// asks under the old number is refused.
    #[test]
    fn a_page_away_while_the_file_was_rewritten_holds_what_a_fresh_one_does() {
        let said = |name: &str, n: u32| [asked(n), answered(n)].map(|l| l.replace("the ", name));
        let turns = |name: &str, n: std::ops::Range<u32>| -> Vec<String> {
            n.flat_map(|n| said(name, n)).collect()
        };
        // Rejected with its first line as it was: the file ends below the point a resume starts at.
        let mut cut = turns("heron ", 0..1);
        cut[1] = cut[1].replace("heron answer 0", "wren");
        // Every settled turn as it was, and as many records in the open one.
        let mut open_turn = turns("tern ", 0..5);
        open_turn[9] = open_turn[9].replace("tern answer 4", "gull");
        let rewrites = [
            ("grown", turns("tern ", 0..5)),
            ("its open turn alone", open_turn),
            ("shorter", turns("heron ", 0..2)),
            ("cut", cut),
            ("nothing to draw", vec![r#"{"type":"mode"}"#.into()]),
            ("begun again", turns("skua ", 0..3)),
            ("one turn", turns("wren ", 0..1)),
            ("emptied", Vec::new()),
            ("and again", turns("petrel ", 0..3)),
        ];
        for keeps in ["an entry each", "one writer", "nothing"] {
            let_go(&format!("rewritten-{}", keeps.len()), |_, sess| {
                grow(sess, &[&asked(1), &answered(1), &asked(2), &answered(2)]);
                let live = served_from(sess, &sess.with_file_name("own"), keeps);
                let mut page = SimClient::default();
                page.poll(&live, "sid");
                assert_eq!(page.dom.len(), 6, "three turns");
                for (how, lines) in &rewrites {
                    let before = page.cursor();
                    live.cache.reap(0);
                    std::fs::write(sess, "").unwrap();
                    grow(sess, &lines.iter().map(String::as_str).collect::<Vec<_>>());
                    page.poll(&live, "sid");
                    page.poll(&live, "sid"); // a range refused drops the reply before
                    holds_what_a_fresh_page_does(&page, &live, &format!("{keeps}: {how}"));
                    // The settled turns are the same: the old number stands for them still.
                    if *how == "its open turn alone" {
                        assert_eq!(page.epoch, before.epoch, "{keeps}: {how}");
                        continue;
                    }
                    // A page that held no settled turn has nothing to ask for under its number.
                    if before.committed_id == 0 {
                        continue;
                    }
                    let (old, q) = (before.epoch, Default::default());
                    assert!(live.records_bytes("sid", 0, 1, old).is_err(), "{how}");
                    let index = live.turn_index_json("sid", old, 9, false);
                    assert!(index.is_err(), "{how}");
                    let found = live.search_json("sid", old, 9, &q, false);
                    assert!(found.is_err(), "{how}");
                }
            });
        }
    }

    /// The same page where the number moved otherwise: the file rewritten under the session as it
    /// was read, and the session let go after that; the cache gone, so that no number is known; and
    /// a cache another fold made, whose records are not the ones drawn now.
    #[test]
    fn a_page_from_before_a_reset_a_lost_cache_or_another_fold_starts_over() {
        let_go("moved", |live, sess| {
            grow(sess, &[&asked(1), &answered(1), &asked(2), &answered(2)]);
            let (mut away, mut stayed) = (SimClient::default(), SimClient::default());
            away.poll(live, "sid");
            stayed.poll(live, "sid");
            std::fs::write(sess, format!("{}\n", asked(7))).unwrap();
            stayed.poll(live, "sid");
            holds_what_a_fresh_page_does(&stayed, live, "rewritten as it is read");
            let more = [7, 8, 9].map(answered);
            let next = [8, 9].map(asked);
            grow(sess, &[&more[0], &next[0], &more[1], &next[1], &more[2]]);
            live.cache.reap(0);
            stayed.poll(live, "sid");
            holds_what_a_fresh_page_does(&stayed, live, "and let go");
            away.poll(live, "sid");
            away.poll(live, "sid");
            holds_what_a_fresh_page_does(&away, live, "away since before");
        });
        for lost in ["the cache", "its log"] {
            let_go("lost", |_, sess| {
                let base = sess.with_file_name("own");
                let mut page = SimClient::default();
                grow(sess, &[&asked(1), &answered(1)]);
                page.poll(&served_from(sess, &base, "an entry each"), "sid");
                match lost {
                    "the cache" => std::fs::remove_dir_all(&base).unwrap(),
                    _ => std::fs::remove_file(test_records(&base, "sid")).unwrap(),
                }
                let more = [4, 5, 6].map(|n| [asked(n), answered(n)].join("\n"));
                std::fs::write(sess, more.join("\n") + "\n").unwrap();
                let live = served_from(sess, &base, "an entry each");
                page.poll(&live, "sid");
                page.poll(&live, "sid");
                holds_what_a_fresh_page_does(&page, &live, &format!("{lost} gone"));
            });
        }
        let_go("fold", |_, sess| {
            let base = sess.with_file_name("own");
            grow(sess, &[&asked(1), &answered(1)]);
            let before = served_from(sess, &base, "another fold");
            SimClient::default().poll(&before, "sid");
            // What that fold made of the first answer.
            let log = test_records(&base, "sid");
            let made = std::fs::read_to_string(&log).unwrap();
            assert!(made.contains("the answer 0"), "{made}");
            std::fs::write(&log, made.replace("the answer 0", "the words  0")).unwrap();
            let mut page = SimClient::default();
            page.poll(&before, "sid");
            assert!(json!(page.dom).to_string().contains("the words  0"));
            drop(before);
            let live = served_from(sess, &base, "an entry each");
            page.poll(&live, "sid");
            page.poll(&live, "sid");
            holds_what_a_fresh_page_does(&page, &live, "another fold");
        });
    }

    /// #s1461: a file written anew under its first line, and no shorter than what was folded of
    /// it, was taken for the one that had only grown, and the old turns stood above the new ones. A
    /// page opened now shows the new turns alone, whether the session was let go or the server
    /// started again.
    #[test]
    fn a_file_rewritten_under_its_first_line_is_drawn_from_its_start() {
        let turns = |name: &str, n: std::ops::Range<u32>| -> Vec<String> {
            n.flat_map(|n| [asked(n), answered(n)].map(|l| l.replace("the ", name)))
                .collect()
        };
        let mut wrong = Vec::new();
        for keeps in ["an entry each", "one writer"] {
            for again in ["let go", "a new server"] {
                let_go(
                    &format!("same-{}-{}", keeps.len(), again.len()),
                    |_, sess| {
                        grow(sess, &[&asked(1), &answered(1), &asked(2), &answered(2)]);
                        let base = sess.with_file_name("own");
                        let mut live = Some(served_from(sess, &base, keeps));
                        SimClient::default().poll(live.as_ref().unwrap(), "sid");
                        match again {
                            "let go" => drop(live.as_ref().unwrap().cache.reap(0)),
                            _ => drop(live.take()),
                        }
                        let mut lines = vec![asked(0)];
                        lines.extend(turns("heron ", 0..6).split_off(1));
                        std::fs::write(sess, lines.join("\n") + "\n").unwrap();
                        let live = live.unwrap_or_else(|| served_from(sess, &base, keeps));
                        let mut page = SimClient::default();
                        page.poll(&live, "sid");
                        let other = sess.with_file_name("other");
                        let mut fresh = SimClient::default();
                        fresh.poll(&served_from(sess, &other, "nothing"), "sid");
                        if drawn(&page) != drawn(&fresh) {
                            wrong.push(format!(
                                "{keeps}, {again}: {} blocks for {}, old turns: {}",
                                page.dom.len(),
                                fresh.dom.len(),
                                json!(page.dom).to_string().contains("the answer 1"),
                            ));
                        }
                    },
                );
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// #s1461: a session that was only appended to is resumed every time it is taken up again, by
    /// what a resume compares: its first line and the bytes below the point it starts at.
    #[test]
    fn a_session_only_appended_to_is_resumed_every_time() {
        use crate::cache::{admit::Origin, Admission};
        let_go("resumed-always", |_, sess| {
            let base = sess.with_file_name("own");
            let flavor = render_flavor(&FoldPolicy::default());
            let open = || {
                let cache: SessionCache<RecordStore, ()> = SessionCache::new(PerSession::new(
                    base.join("cache"),
                    Presentation::Html,
                    Versions::current(Some(flavor)),
                ));
                cache.register("sid", Transcript::open(Agent::CLAUDE, sess.to_path_buf()));
                let origin = match cache.admit("sid", |dir| {
                    RecordStore::open_append(
                        &dir.join("records.jsonl"),
                        FoldPolicy::default(),
                        "/r".into(),
                        Transcript::open(Agent::CLAUDE, sess.to_path_buf()),
                    )
                }) {
                    Admission::Owned { session, origin } => {
                        let _ = session.advance();
                        origin
                    }
                    Admission::Denied(_) => panic!("the isolated cache must be available"),
                };
                cache.release_all();
                origin
            };
            grow(sess, &[&asked(1), &answered(1)]);
            open();
            let lines = (2..=6).flat_map(|n| [asked(n), answered(n)]);
            let mut resumed = Vec::new();
            for line in lines {
                // Half a line first, as a writer leaves it for a moment, then the rest.
                use std::io::Write;
                let (head, tail) = line.split_at(line.len() / 2);
                let mut file = std::fs::OpenOptions::new().append(true).open(sess).unwrap();
                file.write_all(head.as_bytes()).unwrap();
                resumed.push(matches!(open(), Origin::Resumed { .. }));
                file.write_all(format!("{tail}\n").as_bytes()).unwrap();
                resumed.push(matches!(open(), Origin::Resumed { .. }));
            }
            assert_eq!(resumed, vec![true; 20]);
        });
    }

    /// How often a page is sent everything again though its session was only appended to: never,
    /// whoever takes the session up, and also where nothing is left of what was drawn for it (a
    /// server started again with `--no-cache`, a cache that is gone).
    #[test]
    fn a_session_only_appended_to_is_not_drawn_from_the_start_again() {
        let mut counts = Vec::new();
        for (keeps, again) in [
            ("an entry each", "let go"),
            ("one writer", "let go"),
            ("nothing", "let go"),
            ("an entry each", "a new server"),
            ("one writer", "a new server"),
            ("an entry each", "an entry with no number"),
            ("another fold", "a new fold"),
            ("nothing", "a new server"),
            ("an entry each", "the cache gone"),
        ] {
            let_go(&format!("appended-{}", counts.len()), |_, sess| {
                let base = sess.with_file_name("own");
                std::fs::write(sess, format!("{}\n", asked(0))).unwrap();
                let mut live = Some(served_from(sess, &base, keeps));
                let mut page = SimClient::default();
                page.poll(live.as_ref().unwrap(), "sid");
                if again == "an entry with no number" {
                    drop(live.take());
                    without_a_number(&test_records(&base, "sid").with_file_name("meta.jsonl"));
                    live = Some(served_from(sess, &base, keeps));
                    page.poll(live.as_ref().unwrap(), "sid");
                    assert_eq!(page.epoch, 1, "the number every session had");
                }
                let mut whole = 0;
                let lines = (1..=4).flat_map(|n| [answered(n - 1), asked(n)]);
                for line in lines.chain([answered(4)]) {
                    grow(sess, &[&line]);
                    match again {
                        "let go" => drop(live.as_ref().unwrap().cache.reap(0)),
                        _ => {
                            drop(live.take());
                            if again == "the cache gone" {
                                std::fs::remove_dir_all(&base).unwrap();
                            }
                            let now = if again == "a new fold" {
                                "an entry each"
                            } else {
                                keeps
                            };
                            live = Some(served_from(sess, &base, now));
                        }
                    }
                    let live = live.as_ref().unwrap();
                    let before = page.epoch;
                    page.poll(live, "sid");
                    whole += u32::from(page.epoch != before);
                    let before = page.epoch;
                    live.cache.reap(0);
                    page.poll(live, "sid"); // nothing new: a hidden tab's look
                    whole += u32::from(page.epoch != before);
                    let how = format!("{keeps}, {again}, after {line}");
                    holds_what_a_fresh_page_does(&page, live, &how);
                }
                counts.push((keeps, again, whole));
            });
        }
        assert_eq!(
            counts,
            [
                ("an entry each", "let go", 0),
                ("one writer", "let go", 0),
                ("nothing", "let go", 0),
                ("an entry each", "a new server", 0),
                ("one writer", "a new server", 0),
                ("an entry each", "an entry with no number", 0),
                ("another fold", "a new fold", 0),
                ("nothing", "a new server", 0),
                ("an entry each", "the cache gone", 0),
            ]
        );
    }

    /// What a page shows, ids aside.
    fn drawn(page: &SimClient) -> Value {
        fn without_ids(v: &mut Value) {
            match v {
                Value::Object(o) => {
                    o.remove("id");
                    o.values_mut().for_each(without_ids);
                }
                Value::Array(a) => a.iter_mut().for_each(without_ids),
                _ => {}
            }
        }
        let mut dom = Value::Array(page.dom.clone());
        without_ids(&mut dom);
        dom
    }

    /// A stream's first line as a version before #s1444 wrote it.
    fn without_a_number(meta: &Path) {
        let all = std::fs::read_to_string(meta).unwrap();
        let (head, rest) = all.split_once('\n').unwrap();
        let mut head: Value = serde_json::from_str(head).unwrap();
        head.as_object_mut().unwrap().remove("epoch");
        std::fs::write(meta, format!("{head}\n{rest}")).unwrap();
    }

    /// `page` shows what one opened on the same server now does, and no id twice.
    fn holds_what_a_fresh_page_does(page: &SimClient, live: &SessionService, how: &str) {
        let mut fresh = SimClient::default();
        fresh.poll(live, "sid");
        assert_eq!(drawn(page), drawn(&fresh), "{how}");
        let ids: Vec<_> = page.dom.iter().filter_map(|b| b["id"].as_str()).collect();
        let once: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(once.len(), ids.len(), "{how}: an id twice in {ids:?}");
    }

    /// [`serving`], with one way or another of keeping a session.
    fn served_from(sess: &Path, base: &Path, keeps: &str) -> SessionService {
        let root = base.join("cache");
        let mut versions = Versions::current(Some(render_flavor(&FoldPolicy::default())));
        let per = |versions| {
            HtmlEntries::Per(PerSession::<HtmlNote>::new(
                root.clone(),
                Presentation::Html,
                versions,
            ))
        };
        let entries = match keeps {
            "an entry each" => per(versions),
            "another fold" => {
                versions.fold += 1;
                per(versions)
            }
            "one writer" => HtmlEntries::Single(cache::SingleWriter::over_claimed_root(
                root,
                Presentation::Html,
                versions,
            )),
            "nothing" => {
                // As a run starts: with its own scratch folder empty.
                let _ = std::fs::remove_dir_all(base);
                HtmlEntries::Transient(cache::Transient::in_dir(base.to_path_buf()))
            }
            other => panic!("{other}"),
        };
        serving_with(sess, SessionCache::new(entries))
    }

    fn asked(n: u32) -> String {
        format!(
            r#"{{"type":"user","cwd":"/r","message":{{"role":"user","content":[{{"type":"text","text":"the question {n}"}}]}},"timestamp":"2026-07-26T10:0{n}:00Z"}}"#
        )
    }

    fn answered(n: u32) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"the answer {n}"}}]}},"timestamp":"2026-07-26T10:0{n}:05Z"}}"#
        )
    }

    fn grow(sess: &Path, lines: &[&str]) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(sess)
            .unwrap();
        for line in lines {
            writeln!(f, "{line}").unwrap();
        }
    }

    /// A live service over one made-up Claude session of one turn, for a case that lets it go.
    fn let_go(name: &str, case: impl FnOnce(&SessionService, &Path)) {
        let base = std::env::temp_dir().join(format!("cr-let-go-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let sess = base.join("sid.jsonl");
        grow(&sess, &[&asked(0), &answered(0)]);
        case(&serving(&sess, &base), &sess);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A server of its own for the session at `sess`, with its cache under `base`.
    fn serving(sess: &Path, base: &Path) -> SessionService {
        serving_with(sess, test_cache(base))
    }

    fn serving_with(
        sess: &Path,
        cache: SessionCache<RecordStore, ServeAux, HtmlEntries>,
    ) -> SessionService {
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.to_path_buf(),
                cwd: "/r".into(),
            }]),
            cache,
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache.register(
            "sid",
            crate::Transcript::open(Agent::CLAUDE, sess.to_path_buf()),
        );
        live
    }

    /// #s1452: a task's description comes cut at 8,191 characters, longer than the strings a cut
    /// secret was looked for in, so one that ran into the cut kept its first part in the panel.
    #[test]
    fn a_task_s_cut_description_shows_none_of_a_secret() {
        for (shape, fill) in SHAPES.iter().zip(["Zjq2", "Wxq3", "Vkq4", "Ybq5", "Gdq6"]) {
            let secret = shaped(shape, fill);
            let lead = "the tern flies by night ".repeat(400);
            let left = secret.find(fill).unwrap() + 2 * fill.len();
            let text = format!("{}\n{}…", &lead[..8190 - left], &secret[..left]);
            assert_eq!(text.chars().count(), 8192, "{shape}: as a record cuts it");
            let_go("described", |live, sess| {
                let made = json!({"type": "assistant", "timestamp": "2026-07-26T10:01:00Z",
                    "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "b1",
                        "name": "TaskCreate", "input": {"subject": "tern", "description": text}}]}});
                let done = json!({"type": "user", "timestamp": "2026-07-26T10:01:01Z",
                    "message": {"role": "user", "content": [{"type": "tool_result",
                        "tool_use_id": "b1", "content": "Task #1 created successfully: tern"}]}});
                grow(sess, &[&made.to_string(), &done.to_string()]);
                let mut pull = body(live.pull_response("sid", Cursor::default())).into_bytes();
                let plain: Value = serde_json::from_slice(&pull).unwrap();
                let task = &plain["meta"]["tasks"][0];
                assert!(task.to_string().contains(fill), "in the panel: {plain}");
                super::super::mask::mask_body("application/json; charset=utf-8", &mut pull);
                let masked = String::from_utf8(pull).unwrap();
                serde_json::from_str::<Value>(&masked).expect("still JSON");
                assert_eq!(shown(&masked, fill), None, "{shape}");
            });
        }
    }

    /// Part 2 end-to-end (no HTTP): a pull whose reply carries a `committed_ext` pointer, the
    /// `/records` range read materializing exactly the committed records, the applied cursor
    /// round-tripping to an idle re-pull, and the stale-epoch 409 path.
    #[test]
    fn pull_committed_pointer_round_trips_via_records() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-p2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sid.jsonl");
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(&sess, concat!(
            r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-07-26T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"done"}]},"timestamp":"2026-07-26T10:00:01Z"}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"next"}]},"timestamp":"2026-07-26T10:00:02Z"}"#, "\n",
        )).unwrap();

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));

        // Fresh cursor: turn 1 committed (the second user turn opened turn 2) ⇒ the reply carries
        // a pointer, not inline committed records.
        let reply = body(live.pull_response("sid", Cursor::default()));
        let v: Value = serde_json::from_str(&reply).unwrap();
        let ext = &v["committed_ext"];
        assert!(!ext.is_null(), "committed delta ⇒ pointer present");
        let (from, len) = (
            ext["offset"].as_u64().unwrap(),
            ext["len"].as_u64().unwrap(),
        );
        let epoch = v["epoch"].as_u64().unwrap();

        // Phase two: the range read materializes exactly the committed records, in order.
        let bytes = live
            .records_bytes("sid", from, len, epoch)
            .expect("current epoch serves");
        let recs: Vec<Value> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(!recs.is_empty(), "committed turn 1 delivered");
        assert_eq!(recs[0]["id"], "t1", "first committed record is user turn 1");

        // The cursor a client derives from the materialized records + reply counts round-trips
        // to an idle re-pull (null pointer, empty provisional).
        let next = Cursor {
            epoch,
            committed_id: v["committed_from"].as_u64().unwrap() as usize + recs.len(),
            provisional_gen: v["provisional_gen"].as_u64().unwrap(),
            provisional_index: v["provisional_from"].as_u64().unwrap() as usize
                + v["provisional"].as_array().unwrap().len(),
        };
        let idle: Value = serde_json::from_str(&body(live.pull_response("sid", next))).unwrap();
        assert!(idle["committed_ext"].is_null(), "idle ⇒ null pointer");
        assert_eq!(idle["provisional"].as_array().unwrap().len(), 0);

        // A pointer issued before a reset must not read a recreated log: stale epoch ⇒ Err (409).
        assert_eq!(
            live.records_bytes("sid", from, len, epoch + 1),
            Err(RecordsRefusal::Stale(StaleEpoch))
        );

        // #s274: a range read is whole records, for secret masking. An end inside a record is
        // carried on to the record's end; a start inside one is refused.
        let first_end = bytes.iter().position(|b| *b == b'\n').unwrap() as u64 + 1;
        assert!(
            bytes.len() as u64 > first_end,
            "the fixture has a second record"
        );
        let cut = live
            .records_bytes("sid", from, first_end / 2, epoch)
            .expect("a range from a record start serves");
        assert_eq!(
            cut,
            bytes[..first_end as usize],
            "an end inside the first record is carried on to its end"
        );
        let at_boundary = live
            .records_bytes("sid", from, first_end, epoch)
            .expect("an end on a boundary serves");
        assert_eq!(
            at_boundary, cut,
            "…and one already on a boundary is left as it is"
        );
        assert_eq!(
            live.records_bytes("sid", from + first_end / 2, 10, epoch),
            Err(RecordsRefusal::NotARecordStart),
            "a start inside a record is refused"
        );
        assert_eq!(
            live.records_bytes("sid", from + first_end, len - first_end, epoch)
                .unwrap(),
            bytes[first_end as usize..],
            "a start right after a framing newline serves the rest"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #314: a first pull may ask for the TAIL of the committed log. On a log over twice the budget
    /// the reply's committed zone starts at the first record inside the last `budget` bytes, and
    /// the head `[0, offset)` read on its own holds exactly the records before it — so tail + head
    /// is the whole log, in order. Under the threshold, or without the hint, the reply is whole.
    #[test]
    fn a_first_pull_may_start_at_the_tail() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-tail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let sess = base.join("sid.jsonl");
        let mut jsonl = String::new();
        for t in 0..30 {
            jsonl += &format!(
                "{{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"question {t}\"}}]}},\"timestamp\":\"2026-07-26T10:{t:02}:00Z\"}}\n{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"answer {t}: {}\"}}]}},\"timestamp\":\"2026-07-26T10:{t:02}:30Z\"}}\n",
                "lorem ipsum ".repeat(20)
            );
        }
        std::fs::write(&sess, jsonl).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        let pull = |tail: Option<u64>| -> Value {
            serde_json::from_str(&body(live.pull_response_tail(
                "sid",
                Cursor::default(),
                tail,
            )))
            .unwrap()
        };
        let records = |v: &Value, from: u64, len: u64| -> Vec<Value> {
            let bytes = live
                .records_bytes("sid", from, len, v["epoch"].as_u64().unwrap())
                .expect("current epoch serves");
            std::str::from_utf8(&bytes)
                .unwrap()
                .lines()
                .filter(|l| !l.is_empty())
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        };
        let whole = pull(None);
        assert_eq!(whole["committed_from"], 0, "no hint: the whole log");
        let log_len = whole["committed_ext"]["len"].as_u64().unwrap();
        let all = records(&whole, 0, log_len);
        assert!(
            all.len() > 20,
            "a log worth trimming: {} records",
            all.len()
        );

        let budget = log_len / 5;
        let tail = pull(Some(budget));
        let k = tail["committed_from"].as_u64().unwrap();
        let ext = &tail["committed_ext"];
        let (offset, len) = (
            ext["offset"].as_u64().unwrap(),
            ext["len"].as_u64().unwrap(),
        );
        assert!(k > 0, "the tail starts past the head: {tail}");
        assert_eq!(offset + len, log_len, "the tail runs to the end of the log");
        assert!(
            len <= budget + 2048,
            "about the budget, never the whole log: {len} of {log_len}"
        );
        let (head, rest) = (records(&tail, 0, offset), records(&tail, offset, len));
        assert_eq!(
            head.len() as u64,
            k,
            "the head holds exactly the records before `committed_from`"
        );
        assert_eq!(
            head.iter().chain(rest.iter()).cloned().collect::<Vec<_>>(),
            all,
            "head then tail is the whole log, in order"
        );

        assert_eq!(
            pull(Some(log_len))["committed_from"],
            0,
            "a log under twice the budget is sent whole"
        );
        let next = Cursor {
            epoch: tail["epoch"].as_u64().unwrap(),
            committed_id: (k as usize) + rest.len(),
            provisional_gen: tail["provisional_gen"].as_u64().unwrap(),
            provisional_index: tail["provisional_from"].as_u64().unwrap() as usize
                + tail["provisional"].as_array().unwrap().len(),
        };
        let idle: Value =
            serde_json::from_str(&body(live.pull_response_tail("sid", next, Some(budget))))
                .unwrap();
        assert!(
            idle["committed_ext"].is_null(),
            "after a tail-first open the next pull is idle: {idle}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The child-nav inversion end-to-end (no HTTP): a parent's pull registers its child's
    /// SOURCE + a parent pointer only (no title write — the parent's pull touches no other
    /// session's presentation state); the child then derives its title/breadcrumb ONCE from the
    /// parent's maintained meta on ITS first resolve, and the result is cached.
    #[test]
    fn pull_registers_child_source_only_and_child_derives_title_lazily() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!("cr-serve-inv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("proj").join("sid.jsonl");
        let sadir = base.join("proj").join("sid").join("subagents");
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&sadir).unwrap();
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(&sess, concat!(
            r#"{"type":"user","cwd":"/r","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-07-26T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"subagent_type":"general-purpose","description":"review the auth module","prompt":"go"}}]}}"#, "\n",
            r#"{"type":"user","toolUseResult":{"agentId":"achild01","status":"completed"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"done"}]}}"#, "\n",
        )).unwrap();
        std::fs::write(
            sadir.join("agent-achild01.jsonl"),
            concat!(r#"{"type":"user","message":{"content":"go"}}"#, "\n"),
        )
        .unwrap();

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CLAUDE,
                path: sess.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CLAUDE, sess.clone()));
        live.cache.aux_with("sid", |a| {
            a.title = Some(TitleInfo {
                title: "root title".into(),
                ..Default::default()
            });
        });

        // Parent's pull: reply carries the child in its meta; the side effects are ONLY a source
        // registration + the parent pointer — no title write for the child.
        let reply = body(live.pull_response("sid", Cursor::default()));
        let v: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(v["meta"]["children"][0]["id"], "achild01");
        assert_eq!(v["meta"]["children"][0]["title"], "review the auth module");
        assert!(live.cache.is_registered("achild01"), "source registered");
        assert_eq!(
            live.cache
                .aux_with("achild01", |a| a.parent.clone())
                .as_deref(),
            Some("sid"),
            "parent pointer recorded"
        );
        assert!(
            live.cache.aux_with("achild01", |a| a.title.is_none()),
            "no cross-session title write from the parent's pull"
        );

        // Child's first resolve: title/breadcrumb derived once from the parent's maintained meta.
        let (_src, t) = live.resolve_id("achild01").expect("child resolves");
        assert_eq!(t.title, "review the auth module");
        assert_eq!(t.agent_type, "general-purpose");
        assert_eq!(
            t.ancestors,
            vec![("sid".to_string(), "root title".to_string())]
        );
        assert!(
            live.cache.aux_with("achild01", |a| a.title.is_some()),
            "derived once, then cached"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    /// `$CLAUDE_REPLAY_CACHE` is a PROCESS-global override and cargo runs these tests on
    /// parallel threads in one binary, so any test that points it somewhere holds this for the
    /// whole window. Without it, a test could scan — or write into — the developer's REAL cache
    /// home, which is the one thing the isolation rule forbids.
    static CACHE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A durable cache at the TEST's own root. Since #163 there is no cache-less path: an
    /// ephemeral cache denies every session and the server answers with the reason instead of a
    /// feed, so a test that expects to be served needs a real entry. Its own root, never the
    /// developer's — the isolation rule is the same one the suite has always had.
    fn test_cache(base: &Path) -> SessionCache<RecordStore, ServeAux, HtmlEntries> {
        SessionCache::new(HtmlEntries::Per(PerSession::<HtmlNote>::new(
            base.join("cache"),
            Presentation::Html,
            Versions::current(Some(render_flavor(&FoldPolicy::default()))),
        )))
    }

    /// A reply's body as text — `/pull` answers with a status now (#163), and every test here
    /// is about what the body says.
    fn body(r: HttpResponse) -> String {
        String::from_utf8(r.body).expect("replies are utf-8 json")
    }

    /// Where `test_cache` puts `sid`'s record log.
    fn test_records(base: &Path, sid: &str) -> std::path::PathBuf {
        cache::admit::entry_dir(&base.join("cache"), Presentation::Html, sid).join("records.jsonl")
    }

    #[test]
    fn quotation_schema_27_cache_is_rebuilt_for_mermaid() {
        use crate::cache::{admit::Origin, Admission};
        use std::hash::{Hash, Hasher};

        let base = std::env::temp_dir().join(format!("cr-schema-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let source = base.join("session.jsonl");
        let mut input = String::new();
        for (role, text) in [
            ("user", "Draw a diagram"),
            ("assistant", "```mermaid\ngraph TD; A-->B\n```"),
            ("user", "Next turn"),
        ] {
            input.push_str(
                &serde_json::json!({
                    "type": role,
                    "message": {"role": role, "content": [{"type": "text", "text": text}]},
                })
                .to_string(),
            );
            input.push('\n');
        }
        std::fs::write(&source, &input).unwrap();
        let fold = FoldPolicy::default();
        // The submitted quotation build used this fingerprint before it gained Mermaid.
        // Keep its inputs fixed: a future renderer must not resume these committed records.
        let mut old = std::collections::hash_map::DefaultHasher::new();
        27_u16.hash(&mut old);
        fold.folded_kinds().hash(&mut old);
        super::super::sig::key_fingerprint().hash(&mut old);
        super::super::sig::policy_fingerprint().hash(&mut old);
        let open = |flavor| {
            let cache: SessionCache<RecordStore, ()> = SessionCache::new(PerSession::new(
                base.join("cache"),
                Presentation::Html,
                Versions::current(Some(flavor)),
            ));
            cache.register("sid", Transcript::open(Agent::CLAUDE, source.clone()));
            let origin = match cache.admit("sid", |dir| {
                RecordStore::open_append(
                    &dir.join("records.jsonl"),
                    fold.clone(),
                    "/r".into(),
                    Transcript::open(Agent::CLAUDE, source.clone()),
                )
            }) {
                Admission::Owned { session, origin } => {
                    let _ = session.advance();
                    origin
                }
                Admission::Denied(_) => panic!("the isolated cache must be available"),
            };
            cache.release_all();
            origin
        };
        let old = old.finish();
        open(old);
        assert!(matches!(open(old), Origin::Resumed { committed, .. } if committed > 0));
        assert_eq!(
            open(render_flavor(&fold)),
            Origin::Cold(cache::ColdReason::VersionChanged)
        );
        assert!(std::fs::read_to_string(test_records(&base, "sid"))
            .unwrap()
            .contains("data-mermaid"));
        assert_eq!(std::fs::read_to_string(source).unwrap(), input);
        std::fs::remove_dir_all(base).unwrap();
    }

    /// `start_server` end-to-end over real HTTP: several roots on ONE port, each answering
    /// `/pull` for its own `?session=`  — the server half of "stay on the picker, open a tab
    /// per session". Also pins where a `--no-cache` run puts things (#167 §4.3 a): a
    /// `Transient` cache whose serving artifacts land in the run's own bundle dir under the
    /// cache home — no durable entry, no lock, and never the shared root.
    #[test]
    fn start_server_hosts_every_root_on_one_port() {
        use clap::Parser as _;
        let _env = CACHE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!(
            "cr-start-multi-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // The cache home for this run — the API/env override the design keeps for exactly this
        // (§ Decisions). Everything `--no-cache` writes then lands under `base`, so the suite
        // touches neither the shared root nor a running viewer's locks.
        std::env::set_var("CLAUDE_REPLAY_CACHE", &base);
        let mut paths = Vec::new();
        for (n, text) in [("one", "first root"), ("two", "second root")] {
            let p = base.join(format!("{n}.jsonl"));
            std::fs::write(&p, format!(
                concat!(
                    r#"{{"type":"user","cwd":"/w","message":{{"role":"user","content":[{{"type":"text","text":"{}"}}]}},"timestamp":"2026-08-01T10:00:00Z"}}"#, "\n",
                    r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"ok"}}]}},"timestamp":"2026-08-01T10:00:01Z"}}"#, "\n",
                    r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"more"}}]}},"timestamp":"2026-08-01T10:00:02Z"}}"#, "\n",
                ),
                text
            )).unwrap();
            paths.push(p);
        }

        // `--no-cache` is the Transient provider (#167 §4.3 a) — a real cache that serves;
        // what it gives up is durability and coordination, not admission.
        let args = crate::Args::parse_from(["claude-replay", "--html", "--no-cache"]);
        let server = start_server(&args, &paths).expect("server starts");
        assert_eq!(server.root_ids, vec!["one".to_string(), "two".to_string()]);
        assert_eq!(
            server.dir,
            base.join("runs").join(std::process::id().to_string()),
            "the bundle is a per-RUN directory under the cache home, not $TMPDIR"
        );
        // Distinct URLs, one port.
        let (u0, u1) = (
            server.url_for_root(0).unwrap(),
            server.url_for_root(1).unwrap(),
        );
        assert_ne!(u0, u1);
        assert!(u0.contains("?session=one") && u1.contains("?session=two"));

        // Each root really answers for itself, over the wire — and its serving artifacts
        // land under the run's OWN scratch (the bundle dir), which is what `--no-cache`
        // selects since #167 step 4. Nothing is durable, nothing is locked, and nothing is
        // written to the shared root.
        for (sid, want) in [("one", "first root"), ("two", "second root")] {
            let body = http_post(server.port, &format!("/pull?session={sid}&cursor=0"))
                .unwrap_or_else(|| panic!("{sid} pull"));
            let v: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["meta"]["sid"], json!(sid));
            let entry = server.dir.join(sid);
            let records =
                std::fs::read_to_string(entry.join("records.jsonl")).unwrap_or_else(|e| {
                    panic!("{sid} serves from run scratch at {}: {e}", entry.display())
                });
            assert!(
                body.contains(want) || records.contains(want),
                "{sid} serves its own transcript"
            );
            assert!(
                !entry.join("LOCK").exists(),
                "a transient entry is never locked — no peer can exist"
            );
            assert!(
                !base.join("throwaway").exists(),
                "the durable throwaway root is retired (#167 step 4)"
            );
            assert!(
                !base.join("sessions").exists(),
                "--no-cache never touches the shared root"
            );
        }
        // #s529: dropping the server stops its listener, which lets the session state go with the
        // files it holds open (each case of the browser suite used to keep its own to the run's end).
        // Before the root goes: the state's files are inside it.
        let state = std::sync::Arc::downgrade(&server._live);
        drop(server);
        // Returns as soon as the state is gone; the bound only guards a loaded machine.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while state.upgrade().is_some() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            state.upgrade().is_none(),
            "a dropped LiveServer lets its session state go"
        );
        std::env::remove_var("CLAUDE_REPLAY_CACHE");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Whether descriptor `fd` of this process is still a socket bound to 127.0.0.1:`port` (#s656):
    /// a listener's own descriptor, still open. A closed one fails the lookup (EBADF), and one the
    /// process has reused since practically never reads true: it would have to be a socket of this
    /// process that got both the freed port and the descriptor's number. A connect to the port
    /// cannot tell this: the port reads open while any socket listens on it, which after the
    /// listener let go can be a copy of its socket held elsewhere (a child process that inherited
    /// it) or another listener the kernel gave the freed port to, and a connect whose source port
    /// is the freed port joins itself.
    #[cfg(unix)]
    fn descriptor_holds(fd: std::os::fd::RawFd, port: u16) -> bool {
        use std::os::fd::FromRawFd;
        // SAFETY: this knowingly goes outside `from_raw_fd`'s contract, which wants the
        // descriptor open and owned: here it may be closed, or reused by another thread. That is
        // harmless because the descriptor is only read (one getsockname, which on a closed
        // descriptor fails) and never closed (ManuallyDrop), so nothing of the owner's changes.
        let socket = std::mem::ManuallyDrop::new(unsafe { std::net::TcpListener::from_raw_fd(fd) });
        socket
            .local_addr()
            .is_ok_and(|at| at == std::net::SocketAddr::from(([127, 0, 0, 1], port)))
    }

    /// What a handler's probe found as the handler went (#s656).
    #[cfg(unix)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct AtDrop {
        /// The listener's own descriptor was still open ([`descriptor_holds`]).
        descriptor_open: bool,
        /// A connect to the port went through, which is all the old probe read.
        port_connects: bool,
    }

    /// A listener with a stop whose handler holds a probe: as the handler goes, the probe looks at
    /// the listener's descriptor and port and keeps what it found.
    #[cfg(unix)]
    struct Probed {
        port: u16,
        fd: std::os::fd::RawFd,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        found: std::sync::Arc<std::sync::Mutex<Option<AtDrop>>>,
    }

    #[cfg(unix)]
    impl Probed {
        /// Start it on `listener` and show it answers while its stop is held, with its handler
        /// still there. It returns once the answer's connection has let its copy of the handler
        /// go, so the listener's own thread holds the last copy and the probe runs there, where
        /// the order of the port's close and the handler's drop is the thread's own.
        fn start(listener: std::net::TcpListener) -> Probed {
            use std::os::fd::AsRawFd;
            struct Probe {
                port: u16,
                fd: std::os::fd::RawFd,
                found: std::sync::Arc<std::sync::Mutex<Option<AtDrop>>>,
            }
            impl Drop for Probe {
                fn drop(&mut self) {
                    let to = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
                    let found = AtDrop {
                        descriptor_open: descriptor_holds(self.fd, self.port),
                        port_connects: std::net::TcpStream::connect_timeout(
                            &to,
                            std::time::Duration::from_secs(1),
                        )
                        .is_ok(),
                    };
                    *self.found.lock().unwrap() = Some(found);
                }
            }
            let port = listener.local_addr().expect("a bound listener").port();
            let fd = listener.as_raw_fd();
            let found = std::sync::Arc::new(std::sync::Mutex::new(None));
            let probe = Probe {
                port,
                fd,
                found: found.clone(),
            };
            let handler: StreamingRouteHandler = std::sync::Arc::new(move |_request: &Request| {
                let _ = &probe;
                HttpResponse::ok("text/plain", b"ok".to_vec()).into()
            });
            let copies = std::sync::Arc::downgrade(&handler);
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let started =
                spawn_listener_on(listener, handler, AuthGate::same_user(), Some(stop.clone()))
                    .expect("the listener starts");
            assert_eq!(started, port);
            let body =
                http_post(port, "/anything").expect("the listener answers while its stop is held");
            assert_eq!(body, "ok");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while copies.strong_count() > 1 && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(
                copies.strong_count(),
                1,
                "the answer's connection lets its copy of the handler go"
            );
            assert_eq!(
                *found.lock().unwrap(),
                None,
                "the handler is held while the stop is"
            );
            Probed {
                port,
                fd,
                stop,
                found,
            }
        }

        /// Drop the stop, as its owner does.
        fn stop(&self) {
            drop(ListenerStop {
                port: self.port,
                stop: self.stop.clone(),
            });
        }

        /// What the probe found, once the handler has gone; `None` if it has not within the
        /// bound, which only guards a loaded machine.
        fn found_once_gone(&self) -> Option<AtDrop> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while self.found.lock().unwrap().is_none() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            *self.found.lock().unwrap()
        }
    }

    /// #s529: a listener whose stop is dropped closes its port and lets its handler go, with
    /// whatever the handler holds (a `LiveServer`'s session state and the files it keeps open),
    /// the port first: what the handler holds finds the port closed as it goes. The browser
    /// suite starts a classic server per case in one process, and each case's port and records
    /// used to stay open to the end of the run (595 descriptors over 278 cases). The probe reads
    /// the listener's own descriptor (#s656): it read a connect to the port, which also goes
    /// through while anything else holds the port, and failed the 1.551.0 gate on a loaded Mac.
    #[cfg(unix)]
    #[test]
    fn a_dropped_listener_stop_closes_its_port_and_lets_its_handler_go() {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a loopback listener");
        let probed = Probed::start(listener);
        probed.stop();
        let found = probed.found_once_gone();
        assert!(
            found.is_some_and(|found| !found.descriptor_open),
            "the accept loop ended and dropped its handler, with its port already closed: found {found:?}"
        );
        assert!(
            !descriptor_holds(probed.fd, probed.port),
            "the listener's descriptor stays closed"
        );
    }

    /// #s656: a copy of the listener's socket held elsewhere keeps the port listening after the
    /// listener closed its own descriptor, so a connect still goes through there, which the old
    /// probe read as the listener still open. That is the reading the 1.551.0 gate failed on; a
    /// copy is one thing that gives it (on macOS std marks a new socket close-on-exec only after
    /// creating it, so a child another thread spawns in between inherits it), another listener
    /// on the freed port and a connect that joins itself are the others. Which one it was cannot
    /// be known after the fact. The probe reads the listener's own descriptor, closed.
    #[cfg(unix)]
    #[test]
    fn a_copy_of_the_listeners_socket_held_elsewhere_is_not_read_as_the_listener() {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a loopback listener");
        let copy = listener
            .try_clone()
            .expect("a copy of the socket, as a child process that inherited it holds");
        let probed = Probed::start(listener);
        probed.stop();
        assert_eq!(
            probed.found_once_gone(),
            Some(AtDrop {
                descriptor_open: false,
                port_connects: true,
            }),
            "the listener's own descriptor is closed as its handler goes, while a connect still \
             goes through the copy"
        );
        drop(copy);
    }

    /// #s632: a stop that finds its loop already ended says nothing and waits for nothing. The loop
    /// ends on its own when an accept returns after the flag is set; here a connection of the
    /// test's own brings it, and the loop closes the port, then drops its handler. The stop's wake
    /// is then refused, which is stopped: no retry pause, and not the "could not wake it" line,
    /// which is said only for `Wake::CouldNot`. A connect that fails another way (the open-file
    /// ceiling) is still tried four times.
    ///
    /// #s722: the loop's end is read from the loop itself, its handler gone, never from the port.
    /// Tests in this process start listeners on port 0 that live as long as it does, and one can
    /// be given the number the loop freed: on CI every connect then went through for 30 s, which
    /// the test read as the loop still running. A wake that goes through once the loop has ended
    /// reached something else holding the number (such a listener, a copy of the socket held
    /// elsewhere, or a connect that joins itself), so the refusal is read again on a port bound
    /// and dropped for it.
    #[test]
    fn a_refused_wake_means_the_loop_already_stopped() {
        use std::sync::atomic::Ordering;
        let handler: StreamingRouteHandler = std::sync::Arc::new(|_request: &Request| {
            HttpResponse::ok("text/plain", b"ok".to_vec()).into()
        });
        // Once the listener runs, its loop holds the only copy, and drops it after its port.
        let copies = std::sync::Arc::downgrade(&handler);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let port = spawn_listener_until(0, handler, AuthGate::same_user(), Some(stop.clone()))
            .expect("the listener starts");
        stop.store(true, Ordering::SeqCst);
        // Connect until one goes through, the accept after the stop: one that fails (a parallel
        // test at the open-file ceiling) brings no accept. Then wait for the handler to go.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut woken = false;
        while copies.strong_count() > 0 {
            if !woken {
                woken = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the loop ended on the accept after its stop"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let mut port = port;
        let mut freed = 0;
        loop {
            let to = std::net::SocketAddr::from(([127, 0, 0, 1], port));
            let mut pauses = 0;
            let woke = wake_listener(
                || {
                    std::net::TcpStream::connect_timeout(&to, std::time::Duration::from_secs(1))
                        .map(drop)
                },
                |_| pauses += 1,
            );
            if woke != Wake::Woke {
                assert_eq!(
                    woke,
                    Wake::AlreadyStopped,
                    "a closed port is a stopped loop"
                );
                assert_eq!(pauses, 0, "and nothing is retried");
                break;
            }
            // Something else holds the number now: bind a port, drop it, and read that one.
            freed += 1;
            assert!(freed < 20, "a freed port refuses a connect");
            port = std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|listener| listener.local_addr())
                .expect("bind a loopback port to free")
                .port();
        }

        let mut tries = 0;
        let mut pauses = Vec::new();
        let woke = wake_listener(
            || {
                tries += 1;
                Err(std::io::Error::other("Too many open files"))
            },
            |pause| pauses.push(pause.as_millis()),
        );
        assert_eq!(
            woke,
            Wake::CouldNot,
            "a connect that cannot be made is said"
        );
        assert_eq!((tries, pauses), (4, vec![100, 200, 400]));

        let mut tries = 0;
        let woke = wake_listener(
            || {
                tries += 1;
                if tries < 3 {
                    Err(std::io::Error::other("Too many open files"))
                } else {
                    Ok(())
                }
            },
            |_| {},
        );
        assert_eq!(
            (woke, tries),
            (Wake::Woke, 3),
            "a later try that connects wakes it"
        );
    }

    /// #s529: the loop returns at the first accept after its stop is set, and neither serves
    /// nor logs what that accept brought, a connection or an error.
    #[test]
    fn the_accept_loop_returns_once_stopped() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let _client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut connection = Some(listener.accept().unwrap().0);
        for stopped_on_a_connection in [true, false] {
            let stop = AtomicBool::new(false);
            let accepts = AtomicUsize::new(0);
            let handled = AtomicUsize::new(0);
            let said = AtomicUsize::new(0);
            accept_loop_timed(
                || match accepts.fetch_add(1, Ordering::SeqCst) {
                    // Two errors of one streak: the first is said, the second is not.
                    0 | 1 => Err(std::io::Error::other("fd ceiling (test)")),
                    _ => {
                        stop.store(true, Ordering::SeqCst);
                        match (stopped_on_a_connection, connection.take()) {
                            (true, Some(stream)) => Ok(stream),
                            _ => Err(std::io::Error::other("fd ceiling, stopped (test)")),
                        }
                    }
                },
                || stop.load(Ordering::SeqCst),
                |_stream| {
                    handled.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                |_| {
                    said.fetch_add(1, Ordering::SeqCst);
                },
                std::time::Duration::from_millis(1),
                std::time::Duration::from_millis(2),
                // A window no streak here outlasts, so the count is the streak's one line.
                std::time::Duration::from_secs(60),
            );
            let case = if stopped_on_a_connection {
                "a connection"
            } else {
                "an error"
            };
            assert_eq!(
                accepts.load(Ordering::SeqCst),
                3,
                "it stops at the accept that saw the stop ({case})"
            );
            assert_eq!(
                handled.load(Ordering::SeqCst),
                0,
                "nothing is served ({case})"
            );
            assert_eq!(
                said.load(Ordering::SeqCst),
                1,
                "only the streak's first error is said, not the stopped accept's ({case})"
            );
        }
    }

    /// Minimal loopback HTTP POST for the test above (the server speaks HTTP/1.0-style
    /// close-delimited replies).
    fn http_post(port: u16, path: &str) -> Option<String> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut raw = String::new();
        s.read_to_string(&mut raw).ok()?;
        raw.split_once("\r\n\r\n").map(|(_, body)| body.to_string())
    }

    /// The `-f --html` picker hosts EVERY discovered session on one server. Roots may be
    /// different agents in different directories, so each must pull with its OWN agent and
    /// its OWN cwd — the thing the old server-wide `agent`/`cwd` fields could not express.
    #[test]
    fn multi_root_server_serves_each_root_with_its_own_agent_and_cwd() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!(
            "cr-serve-multiroot-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&bundle).unwrap();

        // A Claude session in /a and a Codex session in /b.
        let claude = base.join("claude.jsonl");
        std::fs::write(&claude, concat!(
            r#"{"type":"user","cwd":"/a","message":{"role":"user","content":[{"type":"text","text":"hello claude"}]},"timestamp":"2026-08-01T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"hi"}]},"timestamp":"2026-08-01T10:00:01Z"}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"again"}]},"timestamp":"2026-08-01T10:00:02Z"}"#, "\n",
        )).unwrap();
        let codex = base.join("codex.jsonl");
        std::fs::write(&codex, concat!(
            r#"{"type":"session_meta","payload":{"id":"cx","cwd":"/b","source":"cli"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hello codex"}]}}"#, "\n",
        )).unwrap();

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![
                Root {
                    id: "c1".into(),
                    agent: Agent::CLAUDE,
                    path: claude.clone(),
                    cwd: "/a".into(),
                },
                Root {
                    id: "x1".into(),
                    agent: Agent::CODEX,
                    path: codex.clone(),
                    cwd: "/b".into(),
                },
            ]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        for (id, agent, path) in [("c1", Agent::CLAUDE, &claude), ("x1", Agent::CODEX, &codex)] {
            live.cache
                .register(id, Transcript::open(agent, path.clone()));
        }

        for (id, want_agent, want_cwd, want_text) in [
            ("c1", "claude", "/a", "hello claude"),
            ("x1", "codex", "/b", "hello codex"),
        ] {
            let reply = body(live.pull_response(id, Cursor::default()));
            let v: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(v["meta"]["agent"], json!(want_agent), "{id} agent");
            assert_eq!(v["meta"]["cwd"], json!(want_cwd), "{id} cwd");
            assert_eq!(v["meta"]["sid"], json!(id));
            // …and it really served THAT transcript, not the other root's.
            let records = std::fs::read_to_string(test_records(&base, id)).unwrap_or_default();
            let inline = reply.contains(want_text);
            assert!(
                inline || records.contains(want_text),
                "{id} must serve its own content"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn antigravity_pulls_serve_workspace_files_and_replace_persisted_counters() {
        use crate::cache::{Cursor, MetaReader};
        use crate::engine::meta_stream::MaterializedMeta;

        let base = std::env::temp_dir().join(format!("cr-serve-agy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let project = base.join("project");
        let file = project.join("README.md");
        let sid = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let logs = base.join("brain").join(sid).join(".system_generated/logs");
        let path = logs.join("transcript_full.jsonl");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(base.join("cache")).unwrap();
        std::fs::write(&file, "project file").unwrap();
        // AGY's workspace catalog fallback has the same directory mapping as its SQLite catalog.
        std::fs::write(
            base.join("cache/last_conversations.json"),
            json!({ project.to_str().unwrap(): sid }).to_string(),
        )
        .unwrap();
        let mut transcript = String::new();
        for turn in 0..10 {
            use std::fmt::Write;
            writeln!(transcript, "{}", json!({"step_index": 2 * turn, "type": "USER_INPUT", "source": "USER_EXPLICIT", "status": "DONE", "created_at": "2026-10-07T10:00:00Z", "content": "Read the file"})).unwrap();
            writeln!(transcript, "{}", json!({"step_index": 2 * turn + 1, "type": "PLANNER_RESPONSE", "source": "MODEL", "status": "DONE", "created_at": "2026-10-07T10:00:01Z", "content": "Reply A", "tool_calls": [{"name": "read_file", "args": {"Path": "README.md"}}]})).unwrap();
        }
        std::fs::write(&path, &transcript).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(Vec::new()),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        assert_eq!(live.register_root(&path), sid);
        let pull = || {
            serde_json::from_str::<Value>(&body(live.pull_response(sid, Cursor::default())))
                .unwrap()
        };
        let first = pull();
        assert_eq!(first["meta"]["agent"], "antigravity");
        assert_eq!(first["meta"]["cwd"], json!(project));
        assert_eq!(
            live.contained_kind(&file, false),
            Some(file.canonicalize().unwrap())
        );
        let records = test_records(&base, sid);
        assert!(std::fs::read_to_string(&records)
            .unwrap()
            .contains(file.to_str().unwrap()));

        let counts = || {
            let (_, reader) = MetaReader::open(records.parent().unwrap())
                .unwrap()
                .unwrap();
            let mut meta = MaterializedMeta::default();
            for record in reader {
                meta.push(&record);
            }
            (meta.session_meta.turns, meta.session_meta.tools)
        };
        let cold = counts();
        assert!(
            cold.0 > 0 && cold.1 > 0,
            "the initial pull commits metadata"
        );
        for reply in ["Reply B", "Reply C"] {
            let replacement = path.with_extension("next");
            std::fs::write(&replacement, transcript.replace("Reply A", reply)).unwrap();
            std::fs::rename(replacement, &path).unwrap();
            pull();
            assert_eq!(counts(), cold, "the persistent metadata reflects one fold");
        }
        drop(live);
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn codex_pull_registers_distinct_threads_with_the_same_agent_path() {
        use crate::cache::Cursor;
        use crate::Transcript;
        let base = std::env::temp_dir().join(format!(
            "cr-serve-codex-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sessions = base.join("sessions/2026/07/29");
        let bundle = base.join("bundle");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&bundle).unwrap();
        let parent = sessions.join("rollout-parent.jsonl");
        std::fs::write(
            &parent,
            concat!(
                r#"{"type":"session_meta","payload":{"id":"parent","cwd":"/repo","source":"cli"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"first\"}"}}"#,
                "\n",
                r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-a","agent_path":"/root/review","kind":"started"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"{\"task_name\":\"/root/review\"}"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","call_id":"spawn-2","arguments":"{\"task_name\":\"review\",\"message\":\"second\"}"}}"#,
                "\n",
                r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-2","agent_thread_id":"child-b","agent_path":"/root/review","kind":"started"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-2","output":"{\"task_name\":\"/root/review\"}"}}"#,
                "\n",
            ),
        )
        .unwrap();
        for child_id in ["child-a", "child-b"] {
            std::fs::write(
                sessions.join(format!("rollout-{child_id}.jsonl")),
                format!(
                    "{}\n",
                    json!({
                        "type": "session_meta",
                        "payload": {
                            "id": child_id,
                            "cwd": "/repo",
                            "source": {
                                "subagent": {
                                    "thread_spawn": {
                                        "parent_thread_id": "parent",
                                        "agent_path": "/root/review"
                                    }
                                }
                            }
                        }
                    })
                ),
            )
            .unwrap();
        }

        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CODEX,
                path: parent.clone(),
                cwd: "/repo".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("parent", Transcript::open(Agent::CODEX, parent));

        let reply = body(live.pull_response("parent", Cursor::default()));
        let value: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(
            value["meta"]["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|child| child["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["child-a", "child-b"]
        );
        for child_id in ["child-a", "child-b"] {
            assert!(live.cache.is_registered(child_id));
            let (source, _) = live.resolve_id(child_id).expect("child resolves");
            assert!(source
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .contains(child_id));
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    /// RecordStore put → read_range round-trips (#74): each committed block renders to one
    /// on-disk record whose locator addresses exactly its bytes, and reading from a given
    /// committed offset returns exactly the records from there on (the pointer serve path).
    #[test]
    fn record_store_put_then_read_range_round_trips() {
        use crate::engine::BlockStore;
        let dir = std::env::temp_dir().join(format!("cr-records-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.records");
        let _ = std::fs::remove_file(&path);
        let mut store = super::super::record_store::RecordStore::open_append(
            &path,
            FoldPolicy::default(),
            "/r".into(),
            crate::Transcript::open(Agent::CLAUDE, path.clone()),
        )
        .unwrap();
        let blocks = [
            crate::model::Block::AssistantText("first".into()),
            crate::model::Block::AssistantText("second".into()),
            crate::model::Block::AssistantText("third".into()),
        ];
        let locs: Vec<_> = blocks
            .iter()
            .enumerate()
            .map(|(at, b)| store.put(b.clone(), at, &[], &[]))
            .collect();
        assert_eq!(locs.len(), 3);
        // Read from record 1 to EOF → records 1 and 2 only, each valid JSON with its text.
        let bytes = store.read_range(locs[1].offset, store.log_len());
        let got: Vec<Value> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(got.len(), 2);
        assert!(got[0].to_string().contains("second"));
        assert!(got[1].to_string().contains("third"));
        // Locator lengths address exactly one record each (framing newline excluded).
        let one = store.read_range(locs[1].offset, locs[1].offset + locs[1].len as u64);
        assert!(
            serde_json::from_slice::<Value>(&one).is_ok(),
            "locator-exact read parses"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// #s617: a committed prompt of pictures alone keeps its name. The live store renders each
    /// committed block alone, so the pictures after it come in through `put_with_next`, as the
    /// accumulator drains a turn; the count serves that one record and is cleared after it, so an
    /// empty prompt put alone is named by nothing (never a count it cannot see).
    #[test]
    fn a_committed_prompt_of_pictures_alone_is_named_by_its_pictures() {
        use crate::engine::BlockStore;
        use crate::model::{Attachment, AttachmentContent, AttachmentKind, Block};
        let dir = std::env::temp_dir().join(format!("cr-records-617-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.records");
        let _ = std::fs::remove_file(&path);
        let mut store = super::super::record_store::RecordStore::open_append(
            &path,
            FoldPolicy::default(),
            "/r".into(),
            crate::Transcript::open(Agent::CLAUDE, path.clone()),
        )
        .unwrap();
        let image = || {
            Block::Attachment(Attachment {
                given: false,
                lines: None,
                kind: AttachmentKind::Image,
                name: "image.png".into(),
                path: None,
                content: AttachmentContent::Deferred {
                    at: 0,
                    index: 0,
                    span: None,
                },
            })
        };
        let drained = [
            Block::UserText("words".into()),
            Block::AssistantText("first".into()),
            Block::UserText(String::new()),
            image(),
            image(),
            Block::AssistantText("both".into()),
            Block::UserText(String::new()),
            image(),
        ];
        for (i, b) in drained.iter().enumerate() {
            store.put_with_next(b.clone(), i, &[], &[], &drained[i + 1..]);
        }
        // A count given for one record serves only that one: the empty prompt put alone after it
        // claims no picture.
        let at = drained.len();
        store.put_with_next(
            Block::UserText(String::new()),
            at,
            &[],
            &[],
            &[image(), image()],
        );
        store.put(Block::UserText(String::new()), at + 1, &[], &[]);
        let bytes = store.read_range(0, store.log_len());
        let labels: Vec<String> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|r| r["kind"] == "user")
            .map(|r| r["label"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(
            labels,
            vec!["words", "[2 images]", "[image]", "[2 images]", ""]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s617, the live path whole: the accumulator folds a transcript into the record store as a
    /// live session does, a turn committing once the next one opens, and each committed prompt
    /// of pictures alone keeps its name, read back from the log the page pulls.
    #[test]
    fn a_live_session_commits_a_prompt_of_pictures_alone_with_its_name() {
        let dir = std::env::temp_dir().join(format!("cr-records-617-live-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.records");
        let _ = std::fs::remove_file(&path);
        let store = super::super::record_store::RecordStore::open_append(
            &path,
            FoldPolicy::default(),
            "/r".into(),
            crate::Transcript::open(Agent::CLAUDE, path.clone()),
        )
        .unwrap();
        let image =
            r#"{"type":"image","source":{"type":"base64","media_type":"image/png","data":"Zm9v"}}"#;
        let lines = [
            r#"{"type":"user","timestamp":"2026-11-20T09:00:00.000Z","message":{"content":"first turn"}}"#.to_string(),
            r#"{"type":"assistant","timestamp":"2026-11-20T09:00:01.000Z","message":{"content":[{"type":"text","text":"ok"}]}}"#.to_string(),
            format!(r#"{{"type":"user","timestamp":"2026-11-20T09:00:02.000Z","message":{{"content":[{image},{image}]}}}}"#),
            r#"{"type":"assistant","timestamp":"2026-11-20T09:00:03.000Z","message":{"content":[{"type":"text","text":"two ridges"}]}}"#.to_string(),
            format!(r#"{{"type":"user","timestamp":"2026-11-20T09:00:04.000Z","message":{{"content":[{image}]}}}}"#),
            r#"{"type":"assistant","timestamp":"2026-11-20T09:00:05.000Z","message":{"content":[{"type":"text","text":"a dune"}]}}"#.to_string(),
            r#"{"type":"user","timestamp":"2026-11-20T09:00:06.000Z","message":{"content":"last turn"}}"#.to_string(),
        ];
        let mut acc = claude_replay_core::SessionAccumulator::with_store(
            crate::adapter(Agent::CLAUDE),
            store,
        );
        let mut offset = 0;
        for line in &lines {
            acc.advance_at(offset, line);
            offset += line.len() as u64 + 1;
        }
        let store = acc.store();
        let bytes = store.read_range(0, store.log_len());
        let labels: Vec<String> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|r| r["kind"] == "user")
            .map(|r| r["label"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(labels, vec!["first turn", "[2 images]", "[image]"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// The artifact route's containment rule. `/file` is the only route that reads an
    /// arbitrary disk path, so what it REFUSES is the test worth writing: a path no hosted
    /// session explains, a symlink out of a contained tree (the case a textual prefix check
    /// loses), a directory, and anything past the size cap. And what it serves, it serves
    /// defused — a repo's `.html` comes back as `text/plain` with `nosniff`, because the page
    /// asking for it holds the monitor's cookie on the monitor's own origin.
    /// #s7, the owner: "we should allow access to anything explicitly mentioned in a transcript
    /// (and within a ceiling)". A session ran in `~/code/knack` and edited a file in a linked
    /// worktree at `~/code/knack-work/wt-b40`; the page offered it (the allowlist names `~/code`)
    /// and `/file` refused it, because containment knew only the session's own roots. Under an
    /// allowlist the File stamp is the authorization and the allowlist the ceiling — re-asked at
    /// serve time, since a stamp carries no policy; with no allowlist, containment stays the
    /// ceiling; under `never` nothing is read, handed or not. And each refusal says which.
    #[test]
    fn a_mentioned_file_is_served_under_the_allowlist_ceiling() {
        use crate::html_export::sig::{sign, with_home, Cap, Policy};
        let dir = std::env::temp_dir().join(format!("cr-file-ceiling-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (repo, worktree, beyond, store) = (
            dir.join("code/knack"),
            dir.join("code/knack-work/wt-b40"),
            dir.join("elsewhere"),
            dir.join("store"),
        );
        for d in [&repo, &worktree, &beyond, &store] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(worktree.join("tests.rs"), "#[test] fn t() {}\n").unwrap();
        std::fs::write(beyond.join("secret"), "key\n").unwrap();
        let sess = store.join("s.jsonl");
        std::fs::write(
            &sess,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\"timestamp\":\"2026-07-26T10:00:00Z\"}}\n",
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
        let code = dir.join("code").canonicalize().unwrap();
        let allow = Policy::Allow(vec![code]);
        let decide = |p: &std::path::Path, cap: Cap, policy: &Policy| {
            let path = p.display().to_string();
            live.serve_under(&path, sign(cap, &path).as_deref(), policy)
        };
        let tests_rs = worktree.join("tests.rs");

        // The owner's case: mentioned, under the allowlist, outside every root of the session.
        assert_eq!(
            decide(&tests_rs, Cap::File, &allow),
            Ok(tests_rs.canonicalize().unwrap())
        );
        // …and the same file with no allowlist: containment is the ceiling, as before.
        assert_eq!(
            decide(&tests_rs, Cap::File, &Policy::Offered),
            Err(Unservable::Refused(Refusal::NoSession))
        );
        // #s1132: a worktree of the listed repository, kept outside the list as an agent keeps
        // `~/.cache/<agent>/wt/<task>`, is served; the folder beside it is not.
        let (entry, kept) = (repo.join(".git/worktrees/s1"), dir.join("cache/wt/s1"));
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
        std::fs::write(
            entry.join("gitdir"),
            format!("{}\n", kept.join(".git").display()),
        )
        .unwrap();
        std::fs::write(entry.join("commondir"), "../..\n").unwrap();
        std::fs::write(kept.join("plan.md"), "# Plan\n").unwrap();
        std::fs::write(dir.join("cache/wt/notes.md"), "beside\n").unwrap();
        // A scratch home, so the worktree rule never turns on the runner's `$HOME` (#s1143).
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(
            with_home(&home, || decide(&kept.join("plan.md"), Cap::File, &allow)),
            Ok(kept.join("plan.md").canonicalize().unwrap())
        );
        assert_eq!(
            with_home(&home, || decide(
                &dir.join("cache/wt/notes.md"),
                Cap::File,
                &allow
            )),
            Err(Unservable::Refused(Refusal::Allowlist))
        );
        // Outside the ceiling: refused, naming the allowlist — even with a stamp minted under a
        // wider policy, which is what re-asking the ceiling at serve time is for.
        assert_eq!(
            decide(&beyond.join("secret"), Cap::File, &allow),
            Err(Unservable::Refused(Refusal::Allowlist))
        );
        assert_eq!(
            decide(&tests_rs, Cap::File, &Policy::Never),
            Err(Unservable::Refused(Refusal::Never))
        );
        assert_eq!(
            decide(&beyond.join("secret"), Cap::Handed, &Policy::Never),
            Err(Unservable::Refused(Refusal::Never)),
            "never withholds a handed file too"
        );
        assert_eq!(
            decide(&beyond.join("secret"), Cap::Handed, &allow),
            Ok(beyond.join("secret").canonicalize().unwrap()),
            "the allowlist does not withhold a handed one (#374)"
        );
        // #s1138: a file the session created is served as a handed one is…
        assert_eq!(
            decide(&beyond.join("secret"), Cap::Created, &allow),
            Ok(beyond.join("secret").canonicalize().unwrap()),
            "the allowlist does not withhold a created file"
        );
        assert_eq!(
            decide(&beyond.join("secret"), Cap::Created, &Policy::Never),
            Err(Unservable::Refused(Refusal::Never)),
            "never withholds a created file too"
        );
        // …unless its path is now a LINK: then it is served as a mention is. No ceiling stands
        // behind a created file's stamp, so a link something later put where the session's file
        // was would otherwise serve whatever it reaches (a key beside it, here). A link into a
        // listed folder still serves.
        std::os::unix::fs::symlink(beyond.join("secret"), beyond.join("swapped.md")).unwrap();
        assert_eq!(
            decide(&beyond.join("swapped.md"), Cap::Created, &allow),
            Err(Unservable::Refused(Refusal::Allowlist)),
            "a created path now a link out of every listed folder"
        );
        std::os::unix::fs::symlink(&tests_rs, beyond.join("linked.rs")).unwrap();
        assert_eq!(
            decide(&beyond.join("linked.rs"), Cap::Created, &allow),
            Ok(tests_rs.canonicalize().unwrap()),
            "a created path now a link into a listed folder"
        );
        assert_eq!(
            decide(&beyond.join("linked.rs"), Cap::Created, &Policy::Never),
            Err(Unservable::Refused(Refusal::Never)),
            "and never still withholds it"
        );
        // A created path now a link into a worktree of the listed repository, kept outside the
        // list (#s1132), is served as a mention there is: the worktree rule lets it in while a
        // home folder is known, and lets nothing in while none is (#s1143).
        std::os::unix::fs::symlink(kept.join("plan.md"), beyond.join("planned.md")).unwrap();
        assert_eq!(
            with_home(&home, || decide(
                &beyond.join("planned.md"),
                Cap::Created,
                &allow
            )),
            Ok(kept.join("plan.md").canonicalize().unwrap()),
            "a created path now a link into a listed repository's worktree"
        );
        assert_eq!(
            with_home(dir.join("no-home"), || decide(
                &beyond.join("planned.md"),
                Cap::Created,
                &allow
            )),
            Err(Unservable::Refused(Refusal::Allowlist)),
            "the same link with no home folder known"
        );
        // A file sent with SendUserFile, or attached, keeps the rule it had: a link handed over
        // is served wherever it leads, as before #s1138.
        assert_eq!(
            decide(&beyond.join("swapped.md"), Cap::Handed, &allow),
            Ok(beyond.join("secret").canonicalize().unwrap()),
            "a sent link is still served as handed"
        );
        // Gone and not-a-file are their own answers, whatever the ceiling.
        assert_eq!(
            decide(&worktree.join("gone.rs"), Cap::File, &allow),
            Err(Unservable::Gone)
        );
        assert_eq!(
            decide(&worktree, Cap::File, &allow),
            Err(Unservable::NotAFile)
        );
        // No stamp, a reveal stamp, a relative path: never offered, and nothing more is said.
        let path = tests_rs.display().to_string();
        assert_eq!(
            live.serve_under(&path, None, &allow),
            Err(Unservable::NotOffered)
        );
        assert_eq!(
            live.serve_under(&path, sign(Cap::Reveal, &path).as_deref(), &allow),
            Err(Unservable::NotOffered)
        );
        assert_eq!(
            decide(Path::new("code/x.rs"), Cap::File, &allow),
            Err(Unservable::NotOffered)
        );
        // #s24: a file in a Claude worktree that was removed says so, naming the worktree; one
        // deleted from a worktree that is still there is plainly gone.
        let wt = repo.join(".claude/worktrees");
        std::fs::create_dir_all(wt.join("kept")).unwrap();
        assert_eq!(
            decide(&wt.join("s39/crates/am-web/src/page.rs"), Cap::File, &allow),
            Err(Unservable::WorktreeRemoved("s39".into()))
        );
        assert_eq!(
            decide(&wt.join("kept/page.rs"), Cap::File, &allow),
            Err(Unservable::Gone)
        );
        let said = Unservable::WorktreeRemoved("s39".into()).response();
        assert_eq!(said.code, "410 Gone");
        assert!(said.headers.contains(&"X-Gone-Worktree: s39".to_string()));
        assert_eq!(
            String::from_utf8(said.body).unwrap(),
            "The worktree s39 was removed after the session, and this file went with it."
        );
        // The replies: a page tells gone from refused by the status, and shows the words.
        assert_eq!(Unservable::Gone.response().code, "410 Gone");
        assert_eq!(
            Unservable::Refused(Refusal::Allowlist).response().code,
            "403 Forbidden"
        );
        assert_eq!(Unservable::NotOffered.response().code, "404 Not Found");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s808: a session explains a folder reached through a symlink as it explains the folder
    /// itself. On macOS `/tmp` is a link to `/private/tmp`: the scratch a session explains is
    /// named `/tmp/claude-<uid>/<project slug>` (#283) while Claude Code records a background
    /// command's output file under `/private/tmp/…`, and the reverse is as likely. Containment
    /// canonicalizes both sides, so each is served; a sibling of the linked folder is not.
    #[cfg(unix)]
    #[test]
    fn a_folder_reached_through_a_symlink_explains_the_same_files() {
        let dir = std::env::temp_dir().join(format!("cr-file-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let real = dir.join("private-tmp");
        let tasks = real.join("claude-502").join("-w").join("s1").join("tasks");
        std::fs::create_dir_all(&tasks).unwrap();
        std::fs::write(tasks.join("b1.output"), "building\n").unwrap();
        let link = dir.join("tmp");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("b2.output"), "not explained\n").unwrap();
        let session = |name: &str, cwd: &std::path::Path| {
            let store = dir.join(name);
            std::fs::create_dir_all(&store).unwrap();
            let sess = store.join("s.jsonl");
            std::fs::write(
                &sess,
                format!(
                    "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\"timestamp\":\"2026-12-02T10:00:00Z\"}}\n",
                    cwd.display()
                ),
            )
            .unwrap();
            let live = SessionService::new(ServiceConfig {
                cache_root: None,
                presentation: Presentation::Html,
                fold: FoldPolicy::default(),
                scratch: dir.join(format!("scratch-{name}")),
                root_lock: RootLock::PerSession,
            })
            .unwrap();
            live.register_root(&sess);
            live
        };
        let real_file = tasks.join("b1.output");
        let linked_file = link
            .join("claude-502")
            .join("-w")
            .join("s1")
            .join("tasks")
            .join("b1.output");
        // Explained through the link, recorded through the real folder: the case measured.
        let by_link = session("by-link", &link.join("claude-502").join("-w"));
        assert!(by_link.contained(&real_file).is_some(), "the real path");
        assert!(by_link.contained(&linked_file).is_some(), "the linked path");
        assert!(
            by_link.contained(&other.join("b2.output")).is_none(),
            "a folder beside the link is not explained"
        );
        // And the reverse.
        let by_real = session("by-real", &real.join("claude-502").join("-w"));
        assert!(by_real.contained(&linked_file).is_some(), "the linked path");
        assert!(by_real.contained(&real_file).is_some(), "the real path");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_artifact_route_serves_only_what_a_hosted_session_explains() {
        let dir = std::env::temp_dir().join(format!("cr-file-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        let outside = dir.join("outside");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(repo.join("a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(repo.join("page.html"), "<script>alert(1)</script>").unwrap();
        std::fs::write(repo.join("bin.dat"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
        std::fs::write(outside.join("secret"), "ssh key\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.join("secret"), repo.join("escape")).unwrap();

        // The transcript lives in its own store dir, NOT above `repo`/`outside`: its parent is
        // one of the three allowed prefixes (that is where `subagents/` and workflow journals
        // live), so a shared parent would contain everything and prove nothing.
        let store = dir.join("store");
        std::fs::create_dir_all(&store).unwrap();
        let sess = store.join("s.jsonl");
        std::fs::write(
            &sess,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\"timestamp\":\"2026-07-26T10:00:00Z\"}}\n",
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
        // Every request carries the server's own stamp, because a path it never offered is
        // refused before anything else is considered (`sig`).
        let signed_for = |cap, p: &std::path::Path| {
            let s = p.display().to_string();
            let sig = crate::html_export::sig::sign(cap, &s).unwrap_or_default();
            format!("path={}&sig={sig}", s.replace(' ', "%20"))
        };
        let signed = |p: &std::path::Path| signed_for(crate::html_export::sig::Cap::File, p);
        let get = |p: &std::path::Path| {
            service_routes(Some(&live), &dir, &get_request("file", &signed(p), true))
        };

        // Inside the session's cwd: served, as text, hardened.
        let r = get(&repo.join("a.rs"));
        assert_eq!(r.code, "200 OK");
        assert_eq!(r.body, b"fn main() {}\n");
        assert!(r
            .headers
            .iter()
            .any(|h| h == "X-Content-Type-Options: nosniff"));
        assert!(r
            .headers
            .iter()
            .any(|h| h.starts_with("Content-Security-Policy:")));

        // Markup from the agent's own repo must never come back as markup: it would run on
        // the monitor's origin, which is where the pairing cookie lives.
        let r = get(&repo.join("page.html"));
        assert_eq!(r.code, "200 OK");
        assert_eq!(r.content_type, "text/plain; charset=utf-8");

        // Outside every hosted root, under `offered` (the test build's policy, and the default:
        // no allowlist, so containment is the ceiling) — refused, and refused SAYING so (#s7):
        // the path is one this page offered, so naming the refusal tells the caller nothing the
        // transcript did not, and "may be gone, or outside" was the owner's complaint.
        let refused = get(&outside.join("secret"));
        assert_eq!(refused.code, "403 Forbidden");
        assert!(
            String::from_utf8_lossy(&refused.body).contains("render-policy.json"),
            "the refusal says where the ceiling is set"
        );
        // …including by the route a textual prefix test would admit: a symlink that IS under
        // the contained tree but resolves out of it.
        #[cfg(unix)]
        assert_eq!(get(&repo.join("escape")).code, "403 Forbidden");
        // …and by traversal, which canonicalization flattens before the prefix test.
        assert_eq!(get(&repo.join("../outside/secret")).code, "403 Forbidden");
        // A file that is GONE says so, apart from a refused one (#s7).
        assert_eq!(get(&repo.join("never-written.rs")).code, "410 Gone");

        // **A path this server never offered is refused, however well it would otherwise
        // pass.** `a.rs` is inside the session's own cwd and served above; the same request
        // without the stamp, or with someone else's, is a 404. This is what stops a token
        // holder naming a file the page never showed — `.env`, `.git/config`, a key — and
        // reading it just because it happens to sit inside an indexed repo.
        let unsigned = format!("path={}", repo.join("a.rs").display());
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &unsigned, true)).code,
            "404 Not Found",
            "no stamp, no file"
        );
        let forged = format!("{unsigned}&sig={}", "0".repeat(64));
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &forged, true)).code,
            "404 Not Found",
            "a made-up stamp is not a stamp"
        );
        // A stamp is bound to ITS path: one file's signature does not open another's.
        let swapped = format!(
            "path={}&sig={}",
            repo.join("page.html").display(),
            crate::html_export::sig::sign(
                crate::html_export::sig::Cap::File,
                &repo.join("a.rs").display().to_string(),
            )
            .unwrap()
        );
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &swapped, true)).code,
            "404 Not Found",
            "a stamp names one path"
        );
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("__reveal", &unsigned, true)).code,
            "404 Not Found",
            "…and reveal answers to the same rule"
        );
        // **A stamp names its capability.** A file-manager stamp does not open the render
        // route — which is what stops a v1 link, whose page only ever reveals, from being
        // turned into a byte read by editing `__reveal` to `file` in the URL.
        let reveal_stamp = signed_for(crate::html_export::sig::Cap::Reveal, &repo.join("a.rs"));
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &reveal_stamp, true)).code,
            "404 Not Found",
            "a reveal stamp is not a licence to read"
        );

        // A directory is never SERVED (owner, 2026-08-31): it has no bytes to render, so the
        // only thing it could do is open a file-manager window.
        assert_eq!(get(&repo).code, "415 Unsupported Media Type");

        // **An over-broad root donates nothing.** A second session whose cwd is `$HOME` — 20
        // of 139 sessions on the machine this was found on, QoderWork's scheduled automation
        // — would otherwise make every file the user owns "explained", including the
        // `outside/` tree below, which lives under `$HOME` like everything else in temp.
        let home = crate::discover::home_dir().expect("HOME");
        let sess2 = store.join("home-session.jsonl");
        std::fs::write(
            &sess2,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\"timestamp\":\"2026-07-26T10:00:00Z\"}}\n",
                home.display()
            ),
        )
        .unwrap();
        live.register_root(&sess2);
        assert_eq!(
            get(&outside.join("secret")).code,
            "403 Forbidden",
            "a session rooted at $HOME must not hand the home directory to every other session"
        );
        assert_eq!(
            get(&repo.join("a.rs")).code,
            "200 OK",
            "…while the session that really does explain a file still serves it"
        );

        // `/__reveal` answers to the same rule. It used to test `exists()` alone, so any
        // caller reaching the loopback port could spawn a file-manager window on any path on
        // the machine — no bytes, but not a capability to leave open either.
        let reveal = |p: &std::path::Path| {
            service_routes(
                Some(&live),
                &dir,
                &get_request(
                    "__reveal",
                    &signed_for(crate::html_export::sig::Cap::Reveal, p),
                    true,
                ),
            )
            .code
        };
        // A stamped path that EXISTS is revealable wherever it is (#79) — decided through
        // `revealable` rather than the route, whose hit branch would open a window here — and
        // a path that is gone, stamped or not, is a 404 with no window.
        assert!(
            live.revealable(&outside.join("secret")).is_some(),
            "a stamped file outside every root is revealable: the stamp is the authorization"
        );
        assert!(
            live.revealable(&outside).is_some(),
            "…and so is a directory outside every root"
        );
        assert_eq!(
            reveal(&outside.join("never-written")),
            "404 Not Found",
            "a stamped path that is gone reveals nothing"
        );
        assert_eq!(
            reveal(Path::new("relative/secret")),
            "404 Not Found",
            "a relative path is never revealed"
        );
        // A CONTAINED directory is revealable — the affordance the v1 monitor and
        // `agent-replay --html` depend on, where a path click has nowhere else to go. Tested
        // through `contained_revealable` rather than the route, because the route's hit
        // branch spawns the file manager and a unit test must not open a window.
        assert!(
            live.contained_revealable(&repo).is_some(),
            "a contained directory can be revealed"
        );
        assert!(
            live.contained(&repo).is_none(),
            "…but never SERVED: /file stays files-only"
        );
        assert!(
            live.contained_revealable(&outside).is_none(),
            "and containment still decides, for directories as for files"
        );
        // Bytes that cannot be SHOWN safely are still the user's file: they come back as a
        // download, never as a refusal and never as a type a browser would execute.
        let r = get(&repo.join("bin.dat"));
        assert_eq!(r.code, "200 OK");
        assert_eq!(r.content_type, "application/octet-stream");
        assert!(
            r.headers
                .iter()
                .any(|h| h == "Content-Disposition: attachment; filename=\"bin.dat\""),
            "handed over as a download: {:?}",
            r.headers
        );

        // Over the cap: a viewer, not a file server — so it is not SHOWN, it is handed over as
        // a download streamed from disk (#374). It used to be refused, and the page revealed
        // instead, which a phone cannot do.
        let big = repo.join("big.txt");
        std::fs::write(&big, vec![b'x'; MAX_ARTIFACT_BYTES as usize + 1]).unwrap();
        let r = get(&big);
        assert_eq!(r.code, "200 OK");
        assert_eq!(r.content_type, "application/octet-stream");
        assert!(r.body.is_empty(), "streamed, never read into memory");
        assert_eq!(
            r.stream.as_ref().map(|(path, len)| (path.clone(), *len)),
            Some((big.canonicalize().unwrap(), MAX_ARTIFACT_BYTES + 1))
        );
        assert!(
            r.headers
                .iter()
                .any(|h| h == "Content-Disposition: attachment; filename=\"big.txt\""),
            "{:?}",
            r.headers
        );
        assert!(
            response_head(&r, "")
                .contains(&format!("Content-Length: {}\r\n", MAX_ARTIFACT_BYTES + 1)),
            "the head announces the file's length"
        );
        let mut wire = Vec::new();
        write_response(&mut wire, "HEAD\r\n\r\n", &r).unwrap();
        assert_eq!(
            wire.len(),
            "HEAD\r\n\r\n".len() + MAX_ARTIFACT_BYTES as usize + 1
        );
        // …but a streamed file cannot be masked, so a client the mask policy covers is refused
        // one that reads as text, and still given one that does not (#365 masks text only).
        let remote = "Host: phone.example.ts.net\r\n";
        let masked =
            |r: HttpResponse| mask_under(r, remote, super::super::mask::MaskPolicy::Remote);
        assert_eq!(masked(get(&big)).code, "413 Content Too Large");
        assert_eq!(
            mask_under(
                get(&big),
                "Host: 127.0.0.1:2727\r\n",
                super::super::mask::MaskPolicy::Remote
            )
            .code,
            "200 OK",
            "the desktop is not masked under `remote`"
        );
        let video = repo.join("big.mp4");
        let mut bytes = vec![0u8, 0, 0, 0x20, b'f', b't', b'y', b'p', 0xff, 0xfe];
        bytes.resize(MAX_ARTIFACT_BYTES as usize + 1, 0);
        std::fs::write(&video, bytes).unwrap();
        let r = masked(get(&video));
        assert_eq!(r.code, "200 OK", "binary carries nothing the masker reads");
        assert!(r.stream.is_some());

        // **A handed file is served wherever it lives (#374).** Its `Cap::Handed` stamp is the
        // authorization — minted only for a file the transcript handed to the reader — so the
        // file outside every root that a `File` stamp cannot open, a `Handed` stamp does.
        let handed = |p: &std::path::Path| {
            service_routes(
                Some(&live),
                &dir,
                &get_request(
                    "file",
                    &signed_for(crate::html_export::sig::Cap::Handed, p),
                    true,
                ),
            )
        };
        assert_eq!(
            get(&outside.join("secret")).code,
            "403 Forbidden",
            "mentioned, outside the ceiling: refused"
        );
        let r = handed(&outside.join("secret"));
        assert_eq!(r.code, "200 OK", "handed: served");
        assert_eq!(r.body, b"ssh key\n");
        assert_eq!(
            handed(&outside.join("never-written")).code,
            "410 Gone",
            "a handed file that is gone is gone"
        );
        assert_eq!(
            handed(&outside).code,
            "415 Unsupported Media Type",
            "a directory is not a file"
        );
        assert_eq!(
            handed(Path::new("relative/secret")).code,
            "404 Not Found",
            "a relative path is never served"
        );
        std::fs::write(outside.join("other"), "not handed\n").unwrap();
        let other = signed_for(
            crate::html_export::sig::Cap::Handed,
            &outside.join("secret"),
        )
        .replace("secret", "other");
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &other, true)).code,
            "404 Not Found",
            "a handed stamp names one path"
        );
        let r = handed(&video);
        assert!(r.stream.is_some(), "and a big one streams like any other");
        // #s836: a handed stamp minted before the domain moved is what a page or a phone that
        // loaded a compaction's re-read still holds; it opens nothing now.
        let s = outside.join("secret").display().to_string();
        let old = format!(
            "path={s}&sig={}",
            crate::html_export::sig::handed_before_s836(&s).unwrap()
        );
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &old, true)).code,
            "404 Not Found",
            "a handed stamp from before the domain moved reads as never offered"
        );
        // #s838: and one #s836 minted, before it moved again.
        let between = format!(
            "path={s}&sig={}",
            crate::html_export::sig::handed_before_s838(&s).unwrap()
        );
        assert_eq!(
            service_routes(Some(&live), &dir, &get_request("file", &between, true)).code,
            "404 Not Found",
            "a handed stamp #s836 minted reads as never offered"
        );

        // Unpaired, the route is ABSENT, not merely narrowed (owner, 2026-08-27): reading the
        // local filesystem over HTTP is a capability the owner opts into with `--pair`, and an
        // unpaired loopback listener on macOS admits every local user. Same for a request whose
        // Origin is not ours — a foreign page must not drive it with the ambient cookie.
        let a_rs = format!("path={}", repo.join("a.rs").display());
        let unpaired = service_routes(Some(&live), &dir, &get_request("file", &a_rs, false));
        assert_eq!(unpaired.code, "401 Unauthorized");
        let cross_site = service_routes(
            Some(&live),
            &dir,
            &Request {
                origin_ok: false,
                masked: false,
                ..get_request("file", &a_rs, true)
            },
        );
        assert_eq!(cross_site.code, "401 Unauthorized");

        // No live server (a static bundle): the route has no roots to reason about.
        assert_eq!(
            service_routes(None, &dir, &get_request("file", "path=/etc/hosts", true)).code,
            "404 Not Found"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `/session` is retired (#s99, design/classic-view-deprecation.md stage 4): it framed the
    /// session view for the monitor's classic hosts, and with them gone a session the service
    /// can resolve, asked for under either name the page used, is a 404 like any other path.
    #[test]
    fn the_session_route_is_retired() {
        let dir = std::env::temp_dir().join(format!("cr-sess-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sess = dir.join("s.jsonl");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &sess,
            "{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]},\"timestamp\":\"2026-07-26T10:00:00Z\"}\n",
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
        let id = live.register_root(&sess);
        for q in [
            format!("id={id}"),
            format!("session={id}"),
            format!("id={id}&chrome=embed&theme=light&artifacts=1&inset=326"),
        ] {
            let r = service_routes(Some(&live), &dir, &get_request("session", &q, false));
            assert_eq!(r.code, "404 Not Found", "/session?{q}");
        }
        // The feed the app shell reads for that same session is still served.
        let r = service_routes(
            Some(&live),
            &dir,
            &get_request("pull", &format!("session={id}"), false),
        );
        assert_eq!(r.code, "200 OK");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After a repo move the reveal path baked under the dead `first_cwd` no longer
    /// exists; `remap_reveal` re-roots it to the session's live `project_path` (found by
    /// decoding the store dir) and returns it only when the file is actually there. Tested
    /// directly — the `/__reveal` route only wraps this with the process-spawning
    /// `reveal_in_file_manager`, which a unit test must not fire.
    #[test]
    fn remap_reveal_follows_a_moved_repo_to_its_live_location() {
        let pid = std::process::id();
        let base = std::env::temp_dir().join(format!("cr-remap-{pid}"));
        let _ = std::fs::remove_dir_all(&base);
        // Where the repo lives NOW, with a real file to reveal.
        let live_repo = base.join("live-repo");
        std::fs::create_dir_all(live_repo.join("src")).unwrap();
        std::fs::write(live_repo.join("src/a.rs"), "fn main() {}").unwrap();
        // The Claude store dir is named by the live path's slug ('/' → '-'), but the
        // transcript still records the OLD, now-dead cwd.
        let slug = live_repo.display().to_string().replace('/', "-");
        let store = base.join("store").join(&slug);
        std::fs::create_dir_all(&store).unwrap();
        let sess = store.join("s.jsonl");
        std::fs::write(
            &sess,
            "{\"type\":\"user\",\"cwd\":\"/no/such/dead-repo\"}\n",
        )
        .unwrap();

        let live = SessionService::new(ServiceConfig {
            cache_root: None,
            presentation: Presentation::Html,
            fold: FoldPolicy::default(),
            scratch: base.join("scratch"),
            root_lock: RootLock::PerSession,
        })
        .unwrap();
        live.register_root(&sess);

        // A path baked under the dead `first_cwd` re-roots to the live repo.
        assert_eq!(
            live.remap_reveal(Path::new("/no/such/dead-repo/src/a.rs")),
            Some(live_repo.join("src/a.rs")),
        );
        // No hosted root explains this path → None (the route answers "no such path").
        assert_eq!(live.remap_reveal(Path::new("/somewhere/else/x")), None);
        // Under the dead root, but no such file at the live location → None (never reveal
        // a path that isn't there).
        assert_eq!(
            live.remap_reveal(Path::new("/no/such/dead-repo/src/missing.rs")),
            None,
        );

        // #s1138: a created file's moved copy that is a link is asked about too, not only the
        // dead path, which has nothing on disk to ask. Here the copy leads out of the listed repo.
        use crate::html_export::sig::{sign, Cap, Policy};
        std::fs::write(base.join("secret"), "k").unwrap();
        std::os::unix::fs::symlink(base.join("secret"), live_repo.join("src/notes.md")).unwrap();
        let dead = "/no/such/dead-repo/src/notes.md";
        let listed = Policy::Allow(vec![live_repo.canonicalize().unwrap()]);
        assert_eq!(
            live.serve_under(dead, sign(Cap::Created, dead).as_deref(), &listed),
            Err(Unservable::Refused(Refusal::Allowlist)),
            "a created file's moved copy, now a link out of the list"
        );
        assert_eq!(
            live.serve_under(dead, sign(Cap::Handed, dead).as_deref(), &listed),
            Ok(base.join("secret").canonicalize().unwrap()),
            "a sent one keeps the rule it had"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s426: `finish_reply` is what a host that mounts the route table runs on each reply, and
    /// what the monitor's own listener runs: the same reply for the same client. A remote masked
    /// client's JSON is masked, then gzipped, and gets `no-store`; the desktop's is sent as the
    /// route wrote it; a route's own `Cache-Control` stands; a body the route kept gzipped is
    /// decoded for a client that does not accept gzip; and a large text file to a masked client is
    /// refused rather than streamed unmasked.
    #[test]
    fn a_reply_is_finished_for_its_client_as_the_listener_finishes_it() {
        use std::io::Read;
        let key = format!("sk-ant-api03-{}", "A".repeat(40));
        let json = |pad: usize| {
            HttpResponse::json(format!(
                r#"{{"token":"{key}","pad":"{}"}}"#,
                "p".repeat(pad)
            ))
        };
        let phone = ReplyClient {
            method: "GET",
            accepts_gzip: true,
            remote: true,
            masked: true,
        };
        let desk = ReplyClient {
            method: "GET",
            accepts_gzip: true,
            remote: false,
            masked: false,
        };

        let r = finish_reply(json(GZIP_MIN_BYTES), phone);
        assert!(
            r.headers.iter().any(|h| h == "Content-Encoding: gzip"),
            "{:?}",
            r.headers
        );
        assert!(
            r.headers.iter().any(|h| h == "Cache-Control: no-store"),
            "{:?}",
            r.headers
        );
        let mut text = String::new();
        flate2::read::GzDecoder::new(r.body.as_slice())
            .read_to_string(&mut text)
            .unwrap();
        assert!(!text.contains(&key), "the secret is masked before gzip");
        assert!(
            text.contains(&"*".repeat(key.len())),
            "with `*` of the same length"
        );

        let r = finish_reply(json(10), desk);
        assert!(
            String::from_utf8_lossy(&r.body).contains(&key),
            "the desktop gets it as it is"
        );
        assert!(!r.headers.iter().any(|h| h.starts_with("Content-Encoding")));
        assert_eq!(
            r.headers
                .iter()
                .filter(|h| h.starts_with("Cache-Control"))
                .count(),
            1
        );

        let mut cached = HttpResponse::ok("text/javascript", b"x".to_vec());
        cached
            .headers
            .push("Cache-Control: public, max-age=31536000, immutable".into());
        let r = finish_reply(cached, phone);
        assert_eq!(
            r.headers
                .iter()
                .filter(|h| h.starts_with("Cache-Control"))
                .collect::<Vec<_>>(),
            ["Cache-Control: public, max-age=31536000, immutable"],
            "a route's own cache header stands"
        );

        let mut kept = HttpResponse::ok("text/javascript", Vec::new());
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut enc, b"window.ran = 1;").unwrap();
        kept.body = enc.finish().unwrap();
        kept.headers.push("Content-Encoding: gzip".into());
        let r = finish_reply(
            kept,
            ReplyClient {
                accepts_gzip: false,
                ..desk
            },
        );
        assert_eq!(
            r.body, b"window.ran = 1;",
            "decoded for a client without gzip"
        );
        assert!(!r.headers.iter().any(|h| h.starts_with("Content-Encoding")));

        let dir = std::env::temp_dir().join(format!("cr-finish-reply-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let big = dir.join("big.txt");
        std::fs::write(&big, b"plain text").unwrap();
        let mut streamed = HttpResponse::ok("application/octet-stream", Vec::new());
        streamed.stream = Some((big.clone(), 10));
        assert_eq!(
            finish_reply(streamed, phone).code,
            "413 Content Too Large",
            "a stream cannot be masked"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s426: the listener finishes every routed reply through `finish_reply`, reading the facts
    /// off the request's headers as it always did, so the bytes it writes are what they were.
    #[test]
    fn the_listener_reads_a_reply_client_off_the_headers() {
        use super::super::mask::MaskPolicy;
        let remote = "Host: phone.example.ts.net\r\nAccept-Encoding: gzip, br\r\n";
        assert_eq!(
            ReplyClient::from_headers("GET", remote, MaskPolicy::Remote),
            ReplyClient {
                method: "GET",
                accepts_gzip: true,
                remote: true,
                masked: true
            }
        );
        let local = "Host: 127.0.0.1:2727\r\n";
        assert_eq!(
            ReplyClient::from_headers("POST", local, MaskPolicy::Remote),
            ReplyClient {
                method: "POST",
                accepts_gzip: false,
                remote: false,
                masked: false
            }
        );
        assert!(ReplyClient::from_headers("GET", local, MaskPolicy::Always).masked);
        let r = HttpResponse::json("{}".into());
        let head = response_head(
            &finish_reply(r, ReplyClient::from_headers("GET", local, MaskPolicy::Off)),
            "",
        );
        assert_eq!(
            head.matches("Cache-Control: no-store\r\n").count(),
            1,
            "{head}"
        );
    }

    #[test]
    fn answer_meta_survives_server_restart_and_refreshes_metadata_only_changes() {
        use std::io::Write;

        let base = std::env::temp_dir().join(format!("cr-answer-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("sid.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"session_meta","payload":{"id":"s","model_provider":"openai"}}"#,
                "\n",
                r#"{"type":"turn_context","payload":{"model":"gpt-example"}}"#,
                "\n",
                r#"{"timestamp":"2026-10-30T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"go"}]}}"#,
                "\n",
                r#"{"timestamp":"2026-10-30T10:00:01Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}}"#,
                "\n",
                r#"{"timestamp":"2026-10-30T10:00:02Z","type":"token_usage_record","payload":{"response_id":"r"}}"#,
                "\n",
                r#"{"timestamp":"2026-10-30T10:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10,"output_tokens":100},"total_token_usage":{"input_tokens":10,"output_tokens":100}}}}"#,
                "\n",
            ),
        )
        .unwrap();
        let make_server = || {
            let live = SessionService {
                fold: FoldPolicy::default(),
                roots: std::sync::Mutex::new(vec![Root {
                    id: "sid".into(),
                    agent: Agent::CODEX,
                    path: path.clone(),
                    cwd: "/r".into(),
                }]),
                cache: test_cache(&base),
                port: std::sync::Arc::new(std::sync::OnceLock::new()),
            };
            live.cache
                .register("sid", Transcript::open(Agent::CODEX, path.clone()));
            live
        };
        let live = make_server();
        let first: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let cursor = Cursor {
            epoch: first["epoch"].as_u64().unwrap(),
            committed_id: first["committed_from"].as_u64().unwrap() as usize,
            provisional_gen: first["provisional_gen"].as_u64().unwrap(),
            provisional_index: first["provisional"].as_array().unwrap().len(),
        };
        assert_eq!((cursor.committed_id, cursor.provisional_index), (0, 2));
        assert!(
            (1u64 << 32..1u64 << 53).contains(&cursor.epoch),
            "a number of its own, which JavaScript holds exactly: {}",
            cursor.epoch
        );
        let old_meta = first["meta_gen"].as_u64().unwrap();
        assert!((1..=(1u64 << 53) - 1).contains(&old_meta));
        assert!(
            old_meta > u64::from(u32::MAX),
            "exercise the full query integer"
        );
        assert_eq!(first["meta"]["usage"]["ans_last"]["tok"], 100);
        let query = format!(
            "session=sid&cursor={}.{}.{}.{}&meta={old_meta}",
            cursor.epoch, cursor.committed_id, cursor.provisional_gen, cursor.provisional_index
        );
        drop(live);

        // Reopening the same readings keeps the token stable across cache reconstruction.
        let reopened = make_server();
        let unchanged: Value = serde_json::from_str(&body(service_routes(
            Some(&reopened),
            &base,
            &get_request("pull", &query, true),
        )))
        .unwrap();
        assert!(unchanged["meta"].is_null(), "{unchanged}");
        assert_eq!(unchanged["meta_gen"], old_meta);
        drop(reopened);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{}", concat!(
            r#"{"timestamp":"2026-10-30T10:00:04Z","type":"response_item","payload":{"type":"reasoning","summary":[]}}"#, "\n",
            r#"{"timestamp":"2026-10-30T10:00:05Z","type":"token_usage_record","payload":{"response_id":"r2"}}"#, "\n",
            r#"{"timestamp":"2026-10-30T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":5,"output_tokens":20},"total_token_usage":{"input_tokens":15,"output_tokens":120}}}}"#,
        )).unwrap();
        drop(file);

        // Both answers now fold in one advance, but the caught-up block cursor has not changed.
        let restarted = make_server();
        let reply: Value = serde_json::from_str(&body(service_routes(
            Some(&restarted),
            &base,
            &get_request("pull", &query, true),
        )))
        .unwrap();
        assert!(!reply["meta"].is_null(), "{reply}");
        assert_ne!(reply["meta_gen"], old_meta, "{reply}");
        assert_eq!(reply["epoch"], cursor.epoch);
        assert_eq!(reply["provisional_gen"], cursor.provisional_gen);
        assert_eq!(reply["provisional_from"], cursor.provisional_index);
        assert_eq!(reply["provisional"], json!([]));
        assert!(reply["committed_ext"].is_null());
        assert_eq!(
            reply["meta"]["open_turn_ans"],
            json!([{"turn":0,"tok":120,"ms":4000,"n":2,"model":"gpt-example"}])
        );
        assert_eq!(
            reply["meta"]["usage"]["ans_speed"],
            json!([{"model":"gpt-example","tok":120,"ms":4000,"n":2}])
        );
        assert_eq!(
            reply["meta"]["usage"]["ans_last"],
            json!({"model":"gpt-example","tok":20,"ms":2000})
        );
        drop(restarted);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn answer_meta_generation_wakes_each_reader_without_resending_codex_blocks() {
        use std::io::Write;
        let base = std::env::temp_dir().join(format!("cr-answer-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let path = base.join("sid.jsonl");
        let initial = concat!(
            r#"{"type":"session_meta","payload":{"id":"s","model_provider":"openai"}}"#,
            "\n",
            r#"{"type":"turn_context","payload":{"model":"gpt-example"}}"#,
            "\n",
            r#"{"timestamp":"2026-10-30T10:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"go"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-10-30T10:00:01Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-10-30T10:00:02Z","type":"token_usage_record","payload":{"response_id":"r"}}"#,
            "\n",
        );
        std::fs::write(&path, initial).unwrap();
        let live = SessionService {
            fold: FoldPolicy::default(),
            roots: std::sync::Mutex::new(vec![Root {
                id: "sid".into(),
                agent: Agent::CODEX,
                path: path.clone(),
                cwd: "/r".into(),
            }]),
            cache: test_cache(&base),
            port: std::sync::Arc::new(std::sync::OnceLock::new()),
        };
        live.cache
            .register("sid", Transcript::open(Agent::CODEX, path.clone()));
        let first: Value =
            serde_json::from_str(&body(live.pull_response("sid", Cursor::default()))).unwrap();
        let cursor = Cursor {
            epoch: first["epoch"].as_u64().unwrap(),
            committed_id: first["committed_from"].as_u64().unwrap() as usize,
            provisional_gen: first["provisional_gen"].as_u64().unwrap(),
            provisional_index: first["provisional"].as_array().unwrap().len(),
        };
        let old_meta = first["meta_gen"].as_u64().unwrap();
        assert_eq!(old_meta, 0);
        let first_count = r#"{"timestamp":"2026-10-30T10:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":10,"output_tokens":100},"total_token_usage":{"input_tokens":10,"output_tokens":100}}}}"#;
        let append = |line: &str| {
            writeln!(
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap(),
                "{line}"
            )
            .unwrap();
        };
        append(first_count);
        let reader_b: Value = serde_json::from_str(&body(live.pull_response_meta(
            "sid",
            cursor,
            None,
            Some(old_meta),
        )))
        .unwrap();
        let reader_b_meta = reader_b["meta_gen"].as_u64().unwrap();
        assert_ne!(reader_b_meta, old_meta);
        assert_eq!(reader_b["provisional_gen"], first["provisional_gen"]);
        assert_eq!(reader_b["provisional"], json!([]));
        assert_eq!(reader_b["meta"]["usage"]["ans_last"]["tok"], 100);
        // An empty reasoning item and response end set up a second answer without producing a
        // block; the following token_count alone changes the answer reading.
        append(
            r#"{"timestamp":"2026-10-30T10:00:04Z","type":"response_item","payload":{"type":"reasoning","summary":[]}}"#,
        );
        append(
            r#"{"timestamp":"2026-10-30T10:00:05Z","type":"token_usage_record","payload":{"response_id":"r2"}}"#,
        );
        append(
            r#"{"timestamp":"2026-10-30T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":5,"output_tokens":20},"total_token_usage":{"input_tokens":15,"output_tokens":120}}}}"#,
        );
        // A and B hold different revisions; neither reader consumes the other's update.
        let mut latest_meta = None;
        for revision in [old_meta, reader_b_meta] {
            let reply: Value = serde_json::from_str(&body(live.pull_response_meta(
                "sid",
                cursor,
                None,
                Some(revision),
            )))
            .unwrap();
            let current = reply["meta_gen"].as_u64().unwrap();
            assert_ne!(current, old_meta, "reader at {revision}: {reply}");
            assert_ne!(current, reader_b_meta, "reader at {revision}: {reply}");
            if let Some(previous) = latest_meta {
                assert_eq!(current, previous);
            }
            latest_meta = Some(current);
            assert_eq!(reply["provisional_gen"], first["provisional_gen"]);
            assert!(reply["committed_ext"].is_null());
            assert_eq!(reply["provisional"], json!([]));
            assert_eq!(reply["meta"]["usage"]["ans_last"]["tok"], 20);
            assert_eq!(reply["meta"]["open_turn_ans"][0]["turn"], 0);
        }
        let latest_meta = latest_meta.unwrap();
        let idle: Value = serde_json::from_str(&body(live.pull_response_meta(
            "sid",
            cursor,
            None,
            Some(latest_meta),
        )))
        .unwrap();
        assert!(idle["meta"].is_null());
        assert_eq!(idle["provisional_gen"], first["provisional_gen"]);
        let lagged: Value = serde_json::from_str(&body(live.pull_response_meta(
            "sid",
            cursor,
            None,
            Some(reader_b_meta),
        )))
        .unwrap();
        assert_eq!(lagged["meta_gen"], latest_meta);
        assert!(!lagged["meta"].is_null());
        assert_eq!(lagged["provisional"], json!([]));
        let old: Value = serde_json::from_str(&body(live.pull_response("sid", cursor))).unwrap();
        assert!(old["meta"].is_null(), "old client remains idle: {old}");
        assert_eq!(old["meta_gen"], latest_meta);
        assert_eq!(old["provisional_gen"], first["provisional_gen"]);
        // A duplicate counter does not wake anyone or change the metadata revision.
        append(first_count);
        let unchanged: Value = serde_json::from_str(&body(live.pull_response_meta(
            "sid",
            cursor,
            None,
            Some(latest_meta),
        )))
        .unwrap();
        assert!(unchanged["meta"].is_null());
        assert_eq!(unchanged["meta_gen"], latest_meta);
        live.cache.release_all();
        let _ = std::fs::remove_dir_all(base);
    }
}
