//! The monitor's index: scan → diff → card → state → one JSON snapshot for the rail.
//!
//! Everything here respects the two prohibitions the design is built on (#98): **no BLOCK
//! fold on the index path** (R7 — rows are born from bounded reads; counters come from
//! visited sessions' meta streams, read lock-free) and **no background sweep** (§3 — the
//! durable entry for a session is written by SERVING it, never by the monitor itself).
//! COST is the one deliberate carve-out (§14): it comes from the engine's cursor-resumable
//! metrics fold via [`crate::cost::CostLedger`] — bounded, budgeted, and never producing a
//! durable entry — because cost gated on visits under-reported a project 20× (measured:
//! $121 shown of $2,421 real).

use crate::cost::Snapshots;
use anyhow::Result;
use claude_replay_core::claude_registry::Identity;
use claude_replay_core::engine::meta_stream::{MaterializedMeta, FOLD_VERSION};
use claude_replay_core::liveness::{inflight_tool_in_tail, latest_tree_activity};
use claude_replay_core::probe::ClaudeHome;
use claude_replay_core::{adapters, discover, metrics, Agent};
use claude_replay_present::cache::{admit, MetaReader, Presentation};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How long after the last observed growth a row keeps reading **growing**. An agent's
/// writes land in BURSTS — a long generation appends nothing and has no tool in flight, so
/// gaps of 30–120 s between writes are the working norm — and a linger shorter than that
/// gap makes an actively-working session flap growing→idle→growing, hopping around a
/// sort that puts growing first. A minute absorbs the cadence; a session that truly
/// stopped reads idle at most a minute late.
const GROW_LINGER: Duration = Duration::from_secs(60);

/// Only transcripts touched this recently get the in-flight tail read (256 KiB): a session
/// idle for an hour is not mid-tool, and reading every historical transcript's tail each
/// cycle is exactly the class of cost the scan must not have.
const INFLIGHT_WINDOW: Duration = Duration::from_secs(30 * 60);

/// How often the process table is refreshed. Liveness is the SECONDARY signal (§5.1) —
/// it only splits idle-alive from finished — so it does not need the scan's cadence.
const PROC_REFRESH: Duration = Duration::from_secs(10);

/// Scan floor (§8): N open tabs cost one scan.
const SCAN_FLOOR: Duration = Duration::from_secs(2);

/// The ordering's ONE moving part (owner rule, 2026-08-08), applied at BOTH levels —
/// groups, and the sessions inside each group: anything active within this window sits in
/// a top bucket sorted BY NAME (active items are all "tied", so write jitter cannot
/// reorder them), and everything else sorts by recency, which is stable by construction
/// because stale mtimes are frozen. An item moves only by crossing this line.
const ACTIVE_WINDOW: Duration = Duration::from_secs(10 * 60);

/// A resolved, allowed send-prompt target (#133 idle slice): everything the spawn needs.
pub struct SendTarget {
    pub sid: String,
    pub agent: Agent,
    pub cwd: Option<String>,
}

/// Where a live agent can be typed into: a tmux pane (#133) or a herdr pane (#s226, Hong's
/// move from tmux to herdr). Both are read from the agent's own environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneAddr {
    /// The pane (`%3`) and its server's socket basename when it is not the default server.
    Tmux { sock: Option<String>, pane: String },
    /// The pane (`HERDR_PANE_ID`, like `w1:p2`) and its server's socket (`HERDR_SOCKET_PATH`).
    Herdr {
        socket: Option<String>,
        pane: String,
    },
}

impl PaneAddr {
    pub fn pane(&self) -> &str {
        match self {
            PaneAddr::Tmux { pane, .. } | PaneAddr::Herdr { pane, .. } => pane,
        }
    }
    /// May a consent grant follow a restore into this pane (#s234)? A HERDR pane whose process
    /// names the session itself (`names_exactly`); never a tmux pane, whatever its socket's name.
    pub fn grant_follows(&self, named: bool) -> bool {
        named && matches!(self, PaneAddr::Herdr { .. })
    }
    /// The socket half of a consent key: a tmux socket basename as before, a herdr server as
    /// `herdr:<socket>`, so a grant for one host can never match a pane of the other.
    pub fn consent_sock(&self) -> Option<String> {
        match self {
            PaneAddr::Tmux { sock, .. } => sock.clone(),
            PaneAddr::Herdr { socket, .. } => {
                Some(format!("herdr:{}", socket.as_deref().unwrap_or("default")))
            }
        }
    }
}

/// The named herdr session a server's socket belongs to: `~/.config/herdr/sessions/<name>/
/// herdr.sock` is `<name>` (measured on aries-black, herdr 0.9.5); the default server's
/// `~/.config/herdr/herdr.sock`, or no socket at all, is `None`.
pub fn herdr_session(socket: Option<&str>) -> Option<String> {
    let rest = socket?.strip_suffix("/herdr.sock")?;
    let (dir, name) = rest.rsplit_once('/')?;
    (dir.ends_with("/sessions") && !name.is_empty()).then(|| name.to_string())
}

/// A resolved, allowed send target for a LIVE session (#133, #s226): the pane to type into,
/// plus the pid the consent is keyed by (a pane outlives its process, so consent must not
/// carry over to whatever occupies it next).
pub struct PaneTarget {
    pub sid: String,
    pub pid: u32,
    /// The session's agent: whose input a tmux send reads off the pane's screen (#s338).
    pub agent: Agent,
    pub addr: PaneAddr,
    /// What the client says it waits on (#s76: a question, a permission prompt), read as the
    /// target resolved. The herdr and tmux sends hold while it waits (#s336); typing would answer
    /// the dialog.
    pub client_wait: bool,
    /// The process names the session exactly in its own argv (#s234): with a herdr pane, a
    /// grant for the same session, pane and server may follow it across a restore.
    pub named: bool,
    /// The session's transcript: its client home is the folder above the projects store that
    /// holds it, where a plan the dialog names by a shortened path is read (#s904).
    pub transcript: std::path::PathBuf,
}

/// Why a send-prompt was refused — each a distinct, reportable fact (mirrors the §3.1/§4
/// refusal reasons). Never an injection: the route turns these into a 4xx.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendRefusal {
    /// No session with that id in any store.
    NoSuchSession,
    /// The session has a LIVE attributed process — the tmux path, not a resume-spawn.
    SessionIsLive,
    /// Another session in the same project (cwd) is active — resuming would fork off
    /// history that live work is still writing (the owner's constraint).
    ProjectHasActiveSession,
    /// The agent's headless resume shape is not verified here (only claude, codex).
    UnsupportedAgent,
    /// (tmux path) the session has no live attributed process to inject into.
    SessionNotLive,
    /// (tmux path) the link is a cwd HEURISTIC, not proven (§3.1) — injecting could hit a
    /// different agent's pane.
    UnprovenLink,
    /// (pane path) the live agent is in neither a tmux nor a herdr pane (screen/plain tty —
    /// no injection).
    NotInTmux,
    /// (tmux path) no consent has been granted for this pane/pid, or it expired (§3.4).
    NoConsent,
    /// (herdr path) herdr's hook reports the session in a pane for Claude only, and the send
    /// proves its pane by that report (#s226), so a Codex session in herdr is not sent to.
    HerdrClaudeOnly,
    /// (pane path) another agent may be reading the pane (`pane_shared`): what is typed there
    /// could reach that agent — the one whose Bash started this session's process (#s318), or a
    /// sibling in the same pane (herdr's own check names whichever session started last; tmux has
    /// none, #s333).
    PaneShared,
    /// (pane path) the agent does not hold its pane's foreground (#s335 tmux, #s877 herdr):
    /// suspended with Ctrl-Z or put in the background, so what is typed would reach the shell or
    /// whatever runs there.
    PaneNotForeground,
    /// (tmux path) the agent holds a terminal other than its pane's (#s337): started through a pty
    /// wrapper (`script`, `asciinema rec`) or in an editor's terminal. What sits between the pane
    /// and the agent cannot be checked (an editor would take the text), so the check before
    /// typing refuses it.
    PaneOtherTerminal,
    /// (resume path) the conversation went on in another session (#s294, `continued-in`): a resume
    /// of this one would fork the conversation off at the move.
    ContinuedElsewhere,
    /// (pane path) the pane's process parked its conversation in a background job (#s294): the
    /// pane shows the background-session view, where the reader may have opened another job, and
    /// nothing says which one is open.
    PaneParked,
}

/// The pane-injection decision (#133 tmux slice, #s226 herdr), PURE over one scan's link data —
/// split out so the §3.1 refusal ladder is unit-tested without a live process or a server. The
/// order is the security order: unsupported agent, then not-live, then UNPROVEN (a cwd guess
/// must never be injected), then not-in-a-pane. Returns the pid and the pane to inject into.
fn pane_target_from(agent: Agent, link: &SendLink) -> Result<(u32, PaneAddr), SendRefusal> {
    if agent != Agent::CLAUDE && agent != Agent::CODEX {
        return Err(SendRefusal::UnsupportedAgent);
    }
    let pid = link.pid.ok_or(SendRefusal::SessionNotLive)?;
    if !link.confirmed {
        return Err(SendRefusal::UnprovenLink);
    }
    let addr = link.pane.clone().ok_or(SendRefusal::NotInTmux)?;
    if matches!(addr, PaneAddr::Herdr { .. }) && agent != Agent::CLAUDE {
        return Err(SendRefusal::HerdrClaudeOnly);
    }
    Ok((pid, addr))
}

/// Does ANOTHER session in the same project (cwd) have a live process? PURE over one scan's
/// data — the owner's constraint 2: with a live sibling we cannot tell which session drives
/// the project, so resuming would fork live work. A pane send uses the same guard, except for a
/// herdr pane its process's own record names (`pane_send_beside_siblings`). `cwd_of` maps a sid
/// to its cwd.
///
/// A headless worker the target STARTED is part of it, not another session (#s53, the owner):
/// a coordinator whose `claude -p` workers run in its repo keeps its compose box. `started_by`
/// maps a sid to the session that started it.
fn project_has_other_live(
    sid: &str,
    cwd: Option<&str>,
    links: &HashMap<String, SendLink>,
    cwd_of: impl Fn(&str) -> Option<String>,
    started_by: impl Fn(&str) -> Option<String>,
) -> bool {
    let Some(cwd) = cwd else { return false };
    links.iter().any(|(other, l)| {
        other != sid
            && l.pid.is_some()
            && cwd_of(other).as_deref() == Some(cwd)
            && started_by(other).as_deref() != Some(sid)
    })
}

/// The liveness half of an IDLE send decision (#133 resume path), pure over one scan's data:
/// the target must have NO live pid, and no OTHER session sharing its cwd may have one. Split
/// out so the owner's suppress-when-active rule is unit-tested without a live process.
fn send_liveness_ok(
    sid: &str,
    cwd: Option<&str>,
    links: &HashMap<String, SendLink>,
    procs: &[Proc],
    agent: Agent,
    cwd_of: impl Fn(&str) -> Option<String>,
    started_by: impl Fn(&str) -> Option<String>,
) -> Result<(), SendRefusal> {
    if links.get(sid).and_then(|l| l.pid).is_some() {
        return Err(SendRefusal::SessionIsLive);
    }
    if unresolved_registry_writer(procs, agent, cwd, links)
        || project_has_other_live(sid, cwd, links, cwd_of, started_by)
    {
        return Err(SendRefusal::ProjectHasActiveSession);
    }
    Ok(())
}

/// The pane-send decision of `resolve_pane_send` over one scan's state, pure: the pid and pane a
/// send to `sid` may type into, or why it may not.
fn pane_send_target(st: &State, sid: &str) -> Result<(u32, PaneAddr), SendRefusal> {
    let row = st.rows.get(sid).ok_or(SendRefusal::NoSuchSession)?;
    let (agent, cwd) = (row.agent, row.cwd.as_deref());
    st.legacy_send_policy.allow_session(agent, sid)?;
    let link = st.send_links.get(sid).cloned().unwrap_or_default();
    let (pid, addr) = pane_target_from(agent, &link)?;
    // #s294: the pane shows the background-session view, which may have another job open.
    if pid_parked(&st.procs, pid) {
        return Err(SendRefusal::PaneParked);
    }
    if pane_shared(&st.procs, pid, &addr) {
        return Err(SendRefusal::PaneShared);
    }
    if let Some(refusal) = pane_process_refusal(&st.procs, pid, &addr) {
        return Err(refusal);
    }
    if !pane_send_beside_siblings(&st.procs, pid, sid, &addr)
        && (unresolved_registry_writer(&st.procs, agent, cwd, &st.send_links)
            || project_has_other_live(
                sid,
                cwd,
                &st.send_links,
                // #s59: a sibling of another agent drives nothing of this session.
                |o| {
                    st.rows
                        .get(o)
                        .filter(|r| r.agent == agent)
                        .and_then(|r| r.cwd.clone())
                },
                |o| st.started_by(o).map(str::to_string),
            ))
    {
        return Err(SendRefusal::ProjectHasActiveSession);
    }
    Ok((pid, addr))
}

/// [`pane_send_target`] with what a send needs beside the pane: the session's agent, whether its
/// process names it exactly, and whether its client waits on a dialog right now.
fn pane_target_in(st: &State, sid: &str) -> Result<PaneTarget, SendRefusal> {
    let (pid, addr) = pane_send_target(st, sid)?;
    let row = &st.rows[sid];
    Ok(PaneTarget {
        sid: sid.to_string(),
        pid,
        agent: row.agent,
        named: st.send_links.get(sid).is_some_and(|l| l.named),
        addr,
        client_wait: claude_replay_core::adapter(row.agent)
            .client_wait(&row.path)
            .is_some(),
        transcript: row.path.clone(),
    })
}

/// The resume decision of `resolve_send` over one scan's state, pure: the session to resume, or
/// why it may not be.
fn resume_target(st: &State, sid: &str) -> Result<SendTarget, SendRefusal> {
    let row = st.rows.get(sid).ok_or(SendRefusal::NoSuchSession)?;
    let agent = row.agent;
    let cwd = row.cwd.clone();
    st.legacy_send_policy.allow_session(agent, sid)?;
    // Only claude and codex have a verified headless resume shape (agent-jdi); others
    // are refused rather than driven with an unverified CLI.
    if agent != Agent::CLAUDE && agent != Agent::CODEX {
        return Err(SendRefusal::UnsupportedAgent);
    }
    // The target must be finished and its project quiet (pure check, unit-tested).
    resume_not_moved(st, sid)?;
    send_liveness_ok(
        sid,
        cwd.as_deref(),
        &st.send_links,
        &st.procs,
        agent,
        // #s59: a sibling of another agent drives nothing of this session.
        |o| {
            st.rows
                .get(o)
                .filter(|r| r.agent == agent)
                .and_then(|r| r.cwd.clone())
        },
        |o| st.started_by(o).map(str::to_string),
    )?;
    Ok(SendTarget {
        sid: sid.to_string(),
        agent,
        cwd,
    })
}

/// A resume of a finished session whose conversation went on in another one (#s294) would fork
/// the conversation off at the move: the row that says `continuedIn` offers no send.
fn resume_not_moved(st: &State, sid: &str) -> Result<(), SendRefusal> {
    let live = st.send_links.get(sid).and_then(|l| l.pid).is_some();
    if !live && moved_on(&st.rows, sid).is_some() {
        return Err(SendRefusal::ContinuedElsewhere);
    }
    Ok(())
}

impl SendRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoSuchSession => "no such session",
            Self::SessionIsLive => "the session is live — attach to its terminal instead",
            Self::ProjectHasActiveSession => {
                "another session in this project is active — resume would fork live work"
            }
            Self::UnsupportedAgent => "sending is supported only for claude and codex sessions",
            Self::SessionNotLive => "the session is not live — use send, which resumes it",
            Self::UnprovenLink => "which pane this session drives is not proven — cannot inject",
            Self::NotInTmux => "the live agent is not in a tmux or herdr pane — cannot inject",
            Self::NoConsent => "grant consent to send into this session's terminal first",
            Self::HerdrClaudeOnly => {
                "herdr proves which session runs in a pane only for Claude: send to this one from its pane"
            }
            Self::PaneShared => {
                "another agent runs in this pane, so a send could reach it instead: send from the pane"
            }
            Self::PaneNotForeground => {
                "the agent is suspended or in the background in its pane, so a send would reach whatever runs there now: bring it back (fg) first"
            }
            Self::PaneOtherTerminal => {
                "the agent runs on another terminal than its tmux pane (a pty wrapper or an editor's terminal), and what sits between them cannot be checked: send from the pane"
            }
            Self::ContinuedElsewhere => {
                "this conversation went on in another session: send to that one"
            }
            Self::PaneParked => {
                "the pane shows Claude Code's background sessions, which may have another one open: send from the pane"
            }
        }
    }

    /// The word a session row carries when the page offers it no send (`sendBlock`, #s577): the
    /// page says why in its own words, by this word. `None` for a refusal that is no lasting fact
    /// about the session (a grant still to give, a session gone) or that another control answers
    /// (a Codex session Codex native mode owns reads as live, and native mode writes to it).
    pub fn block_code(self) -> Option<&'static str> {
        Some(match self {
            Self::NoSuchSession | Self::SessionIsLive | Self::SessionNotLive | Self::NoConsent => {
                return None
            }
            Self::ProjectHasActiveSession => "project-busy",
            Self::UnsupportedAgent => "unsupported-agent",
            Self::UnprovenLink => "unproven-pane",
            Self::NotInTmux => "no-pane",
            Self::HerdrClaudeOnly => "herdr-codex",
            Self::PaneShared => "pane-shared",
            Self::PaneNotForeground => "not-foreground",
            Self::PaneOtherTerminal => "other-terminal",
            // Never a live row's: the pane send's decision does not return it, so no `sendBlock`
            // says it; the page reads a continued conversation off the row's `continuedIn`.
            Self::ContinuedElsewhere => "continued",
            Self::PaneParked => "parked",
        })
    }
}

/// A host-installed ownership view. Inactive runtimes own no ordinary session.
pub trait NativeSessions: Send + Sync {
    fn is_active(&self) -> bool;
    fn owns_session(&self, session_id: &str) -> bool;
}

#[derive(Clone, Default)]
enum LegacySendPolicy {
    #[default]
    Standalone,
    SharedCodexRuntime(std::sync::Arc<dyn NativeSessions>),
}

impl LegacySendPolicy {
    fn allow_session(&self, agent: Agent, session_id: &str) -> Result<(), SendRefusal> {
        match (self, agent) {
            (Self::SharedCodexRuntime(owner), Agent::CODEX) if owner.owns_session(session_id) => {
                Err(SendRefusal::SessionIsLive)
            }
            _ => Ok(()),
        }
    }
    fn native_active(&self) -> bool {
        matches!(self, Self::SharedCodexRuntime(owner) if owner.is_active())
    }
}

pub struct Index {
    /// The monitor's OWN durable root (R5) — counters are read from `html/<sid>/meta.jsonl`
    /// under it; an entry existing at all is what "visited" means.
    cache_root: PathBuf,
    /// Which agents to show (R1); empty = all.
    only: Vec<Agent>,
    /// Where this index's STATE lives — captured at construction, never re-read from the
    /// environment (#153). `state_dir()` resolves process-global env at call time, so an
    /// `Index` that re-derived it on every save could write to a directory its constructor
    /// never named: the unit tests built one over a scratch cache root and their hide/unhide
    /// pair persisted `[]` over the developer's real `~/.local/state/…/ignored.json`. Holding
    /// the path makes that structurally impossible — an instance writes where it was told to.
    state_dir: PathBuf,
    /// The stores to list (#s426, `design/backend-mount.md`): `None` is every agent's store on
    /// this machine, as the process's environment and `$HOME` name them (the monitor); a host
    /// that mounts the table names its own, each an agent and a store root.
    stores: Option<Vec<(Agent, PathBuf)>>,
    /// Whether scans read this machine's processes (`ps`, `lsof`), the Claude desktop app's
    /// records, and through them herdr: what tells which session is live and in which pane.
    /// A host whose sessions do not run on its own server turns them off (#s426).
    probes: bool,
    /// Whether a scan may write under the cache root (#s819): the cost ledger's entries
    /// (`costs/`), the agent-state dumps (`state/`) and the worker edges (`started-by.json`).
    /// `agent-monitor relay` scans beside a live monitor that owns that root, so its index
    /// writes none of them ([`Index::without_writes`]).
    writes: bool,
    /// How much transcript the cost ledger folds at a time, in a read and between reads (#s1111).
    pricing: Pricing,
    /// How far the scan running now, or the last one, has got (#s939): read by `/api/scan` and the
    /// first scan's heartbeat while the scan holds `state`, so it is kept outside that lock.
    progress: ScanCount,
    /// Where and when the first scan says how far it has got ([`Index::with_scan_heartbeat`]).
    heartbeat: Heartbeat,
    /// What was said in each session, for the search in all conversations (#s1437).
    words: std::sync::Arc<crate::words::Words>,
    /// Shared with the pricing that goes on between reads (#s1111), which holds it weakly: an
    /// index that is dropped takes its state, and so its pricing, with it.
    state: std::sync::Arc<std::sync::Mutex<State>>,
}

/// How much transcript the cost ledger folds at a time (#s1111). A read's scan folds `read`, and
/// when that leaves a transcript partly priced the index goes on between reads on a thread of its
/// own: a `slice` at a time with the state locked, then a `pause` with it free, so a read waits for
/// at most one slice. Before, only reads priced, 256 MB each: a store priced again after a release
/// made every read slow until enough of them had come.
#[derive(Clone, Copy, Debug)]
struct Pricing {
    read: u64,
    slice: u64,
    pause: Duration,
}

impl Default for Pricing {
    fn default() -> Self {
        Self {
            read: crate::cost::READ_COST_BYTES,
            slice: crate::cost::COST_BUDGET_BYTES,
            pause: PRICING_PAUSE,
        }
    }
}

/// How long the pricing between reads leaves the state free after each slice (#s1111): long enough
/// for the reads waiting on the lock to take it, short enough that a store is priced in minutes.
const PRICING_PAUSE: Duration = Duration::from_millis(100);

/// What a cost pass reads besides the state (#s1111): owned, so the pricing thread carries its own.
#[derive(Clone)]
struct CostScope {
    cache_root: PathBuf,
    only: Vec<Agent>,
    /// The index lists chosen stores (#s426), so sub-agents are not banked.
    chosen_stores: bool,
}

/// When the first scan's heartbeat starts writing (#s939): a scan quicker than this says nothing.
pub const SCAN_HEARTBEAT_AFTER: Duration = Duration::from_secs(2);
/// How often the heartbeat writes a line once it has started.
pub const SCAN_HEARTBEAT_EVERY: Duration = Duration::from_secs(5);

/// Where the heartbeat's lines go: one line at a time, without its newline.
pub type ScanSink = std::sync::Arc<dyn Fn(&str) + Send + Sync>;

struct Heartbeat {
    after: Duration,
    every: Duration,
    sink: ScanSink,
}

impl Default for Heartbeat {
    fn default() -> Self {
        Self {
            after: SCAN_HEARTBEAT_AFTER,
            every: SCAN_HEARTBEAT_EVERY,
            // writeln, not eprintln: a closed stderr must not panic a scan that holds the state lock.
            sink: std::sync::Arc::new(|line: &str| {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "{line}");
            }),
        }
    }
}

/// The scan's count (#s939): the transcripts listed for this scan, how many it has gone through,
/// and its clock, each an atomic so a reader never waits on the scan.
struct ScanCount {
    origin: Instant,
    scanning: std::sync::atomic::AtomicBool,
    done: std::sync::atomic::AtomicUsize,
    total: std::sync::atomic::AtomicUsize,
    /// When the scan started, in milliseconds after `origin`.
    started_ms: std::sync::atomic::AtomicU64,
    /// How long the last finished scan took, in milliseconds.
    took_ms: std::sync::atomic::AtomicU64,
}

/// How far a scan has got (#s939), as `/api/scan` answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    /// A scan is running now.
    pub scanning: bool,
    /// The transcripts it has gone through, and how many it listed. Both are 0 until it has listed
    /// the stores; after it, the last scan's.
    pub done: usize,
    pub total: usize,
    /// Whole seconds since it started; after it, how long the last one took.
    pub seconds: u64,
}

impl ScanProgress {
    /// `/api/scan`'s reply.
    pub fn to_json(&self) -> String {
        json!({
            "scanning": self.scanning,
            "done": self.done,
            "total": self.total,
            "seconds": self.seconds,
        })
        .to_string()
    }
}

impl ScanCount {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            scanning: Default::default(),
            done: Default::default(),
            total: Default::default(),
            started_ms: Default::default(),
            took_ms: Default::default(),
        }
    }

    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    fn read(&self) -> ScanProgress {
        use std::sync::atomic::Ordering::SeqCst;
        let scanning = self.scanning.load(SeqCst);
        let ms = if scanning {
            self.now_ms().saturating_sub(self.started_ms.load(SeqCst))
        } else {
            self.took_ms.load(SeqCst)
        };
        // The total first, and the count held under it: a scan that starts between the two reads
        // resets both, and an old count over a new total of 0 would read as more done than listed.
        let total = self.total.load(SeqCst);
        ScanProgress {
            scanning,
            done: self.done.load(SeqCst).min(total),
            total,
            seconds: ms / 1000,
        }
    }

    /// A scan starts: nothing listed yet. The guard ends it, on unwind too.
    fn begin(&self) -> ScanRun<'_> {
        use std::sync::atomic::Ordering::SeqCst;
        self.done.store(0, SeqCst);
        self.total.store(0, SeqCst);
        self.started_ms.store(self.now_ms(), SeqCst);
        self.scanning.store(true, SeqCst);
        ScanRun(self)
    }
}

/// A scan running: dropped, it records how long the scan took and that none is running.
struct ScanRun<'a>(&'a ScanCount);

impl Drop for ScanRun<'_> {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::SeqCst;
        let took = self
            .0
            .now_ms()
            .saturating_sub(self.0.started_ms.load(SeqCst));
        self.0.took_ms.store(took, SeqCst);
        self.0.scanning.store(false, SeqCst);
    }
}

/// The first scan's heartbeat (#s939): once the scan has run `after`, a line every `every` saying
/// how far it has got, so a slow session still shows life; when the scan ends, if it said anything,
/// one closing line. It ends when `ended` disconnects, which the scan does as it finishes.
fn heartbeat(count: &ScanCount, beat: &Heartbeat, ended: std::sync::mpsc::Receiver<()>) {
    use std::sync::mpsc::RecvTimeoutError::Timeout;
    if !matches!(ended.recv_timeout(beat.after), Err(Timeout)) {
        return;
    }
    loop {
        let now = count.read();
        (beat.sink)(&if now.total == 0 {
            format!("agent-monitor: indexing sessions ({} s)", now.seconds)
        } else {
            format!(
                "agent-monitor: indexing sessions: {} of {} ({} s)",
                now.done, now.total, now.seconds
            )
        });
        if !matches!(ended.recv_timeout(beat.every), Err(Timeout)) {
            break;
        }
    }
    let end = count.read();
    (beat.sink)(&format!(
        "agent-monitor: indexed {} sessions in {} s",
        end.total, end.seconds
    ));
}

/// A live session found by the name the person gave it, resolved for a pane send (#s819).
pub struct NamedTarget {
    pub pane: PaneTarget,
    /// The session's transcript, which the relay reads for proof that the message started a turn.
    pub transcript: PathBuf,
    /// The process whose record carries the name, and where that record is: the relay reads its
    /// status again there right before typing.
    pub record_pid: u32,
    pub sessions_dir: PathBuf,
}

/// Why no session could be found by name, or why the one found takes no pane send (#s819).
#[derive(Debug, PartialEq, Eq)]
pub enum NamedRefusal {
    /// No live Claude process's verified record gives that name.
    NoneNamed,
    /// More than one live session has that name: the pids of each.
    Several(Vec<u32>),
    /// The session's pane takes no send, for this reason.
    Pane(SendRefusal),
    /// The session's pane is linked to a process whose record does not give the name (the same
    /// session run in two panes, one of them renamed): `named` are the pids whose records give
    /// it, `pane` the pid the pane send would type into.
    OtherProcess { named: Vec<u32>, pane: u32 },
    /// The scan gave up on a process probe (`ps` or `lsof` over its time limit, or one still
    /// stuck from before), so it could not see whether the session is there: ask again.
    ProbeCut,
}

/// The live sessions whose processes' verified records give `name` (#s819): one entry per
/// session, with each such process and its record's directory, sorted by session. Two processes
/// whose records name one session are one session.
///
/// A helper (`is_helper`) names none (#s937). Claude Code's pre-warmed `claude bg-spare` starts
/// in the pane's environment and writes a record of its own, under a session of its own, that
/// gives the pane's name. On diablo it made a relay to that pane fail as "2 live sessions are
/// named …" while Hong's answer waited. A helper is never the pane's process, so a session only
/// a helper names has no pane to type into either way.
fn named_sessions(procs: &[Proc], name: &str) -> Vec<(String, Vec<(u32, PathBuf)>)> {
    let mut found: BTreeMap<String, Vec<(u32, PathBuf)>> = BTreeMap::new();
    for p in procs.iter().filter(|p| !is_helper(&p.argv)) {
        let (Some(given), Some(sid), Some(dir)) = (
            p.given_name.as_deref(),
            p.native_session.session(),
            p.sessions_dir.as_ref(),
        ) else {
            continue;
        };
        if given == name {
            found
                .entry(sid.to_string())
                .or_default()
                .push((p.pid, dir.clone()));
        }
    }
    found.into_iter().collect()
}

/// A lookup's refusal from a scan that gave up on a probe (`cut`, #s819): only what a missing
/// source could explain becomes [`NamedRefusal::ProbeCut`], no session by the name or a pane
/// refusal; two sessions by the name, or the name given in another pane, were SEEN, and keep their
/// own answers.
fn cut_refusal(r: NamedRefusal, cut: bool) -> NamedRefusal {
    match r {
        NamedRefusal::NoneNamed | NamedRefusal::Pane(_) if cut => NamedRefusal::ProbeCut,
        other => other,
    }
}

/// The named record that speaks for the pane a send would type into (#s819): the one of the
/// process the pane is linked to, so the name and the idle check are that process's own. A pane
/// linked to another process of the session (one whose record gives no name, or another) is
/// refused: the name was given to a different pane.
fn record_for_pane(
    named: &[(u32, PathBuf)],
    pane_pid: u32,
) -> Result<(u32, PathBuf), NamedRefusal> {
    named
        .iter()
        .find(|(pid, _)| *pid == pane_pid)
        .cloned()
        .ok_or_else(|| NamedRefusal::OtherProcess {
            named: named.iter().map(|(pid, _)| *pid).collect(),
            pane: pane_pid,
        })
}

#[derive(Default)]
struct State {
    legacy_send_policy: LegacySendPolicy,
    rows: HashMap<String, Row>,
    scanned_at: Option<Instant>,
    snapshot: String,
    procs: Vec<Proc>,
    procs_at: Option<Instant>,
    /// The user's hide list (#113): keys are `s:<sid>` (one session), `p:<cwd>` (a whole
    /// project group), or `a:<label>` (a whole desktop-agent group) — the SAME strings the
    /// group map is keyed by, so a group's key IS its hide key. Read from the monitor's STATE
    /// dir (`<state_dir>/ignored.json`, #197 — user intent that cannot be recomputed belongs in
    /// XDG state, not the deletable cache) at the start and again before each hide or restore
    /// (#s1423), so a save keeps what another monitor or a person put there. It never touches an
    /// agent's data or a terminal, so it stays inside the read-only contract (R8).
    ignored: BTreeSet<String>,
    /// The hide list could not be read at the start (#s1423): each scan tries again until it can.
    ignored_unread: bool,
    /// Where the hide list was kept before, while the start's move from there is still owed
    /// (#s1426). Empty once the move has gone through, and when none failed, so the older places
    /// are not looked at again.
    older_hide_lists: Vec<PathBuf>,
    /// The cost ledger (§14) — every session's equivalent-API cost, folded incrementally
    /// through `MetricsCursor`s persisted at the monitor's own root. Lazily built on the
    /// first scan because it needs `cache_root`.
    ledger: Option<crate::cost::CostLedger>,
    /// Each sub-agent transcript's last authoritative result, with the root row it currently
    /// resolves to. A cycle can exhaust its byte budget before every child advances, so this cache
    /// preserves `Keep` entries individually; rebuilding only a root subtotal would make deferred
    /// children disappear for one poll and then jump back.
    sub_cost_entries: HashMap<PathBuf, (String, crate::cost::CostSummary)>,
    /// Sub-agent spend banked onto each ROOT row's sid (§14): derived from `sub_cost_entries` after
    /// every scan. A sub-agent rollout is not a row (it is excluded from `store_transcripts`), but
    /// its cost is real — measured 95% of one project's total. The summary retains partial state so
    /// an unpriced child cannot make the parent's subtotal look exact.
    sub_costs: HashMap<String, crate::cost::CostSummary>,
    /// Whether the pricing between reads is running (#s1111), so a scan starts at most one.
    pricing: bool,
    /// A slice of that pricing changed rows' costs since the snapshot was assembled (#s1111): a
    /// read inside the scan floor assembles it again rather than scanning, so the floor, and the
    /// state pass's one tick per scan, hold while a store is priced.
    costs_moved: bool,
    /// The agent-state pass (#194): hysteresis staging + the events/current dump.
    state_tracker: crate::state::StateTracker,
    /// Per-session attributed link from the last scan (#133): the live pid (if any), the
    /// tmux control address, and whether the link is proven. The send-prompt route reads
    /// this for both transports — idle-resume (no live pid) and tmux (a proven live link).
    send_links: HashMap<String, SendLink>,
    /// Growth of a different session contradicted this PID's explicit owner. Retain the
    /// doubt after growth stops; only process departure or newer owner growth clears it.
    /// Keyed by (pid, owner sid), with the cwd and conflicting growth observation.
    growth_conflicts: HashMap<(u32, String), (String, Instant)>,
    /// Which session started each headless worker (#s53), worker sid → starter sid: banked from a
    /// running worker's environment (`bank_started_by`) and kept in `<cache_root>/started-by.json`,
    /// because before Claude Code 2.1.329 the edge was visible only while the worker ran: its
    /// transcript did not record it (since then its `derived-from` does, #s653, read by `started_by`).
    started_by_edges: BTreeMap<String, String>,
    /// The Claude desktop app's session records (#s340), read on the process clock.
    desktop: crate::desktop_sessions::DesktopSessions,
    /// A desktop side session's starter, side session sid → starter sid, from those records.
    side_of: HashMap<String, String>,
    /// The scan's moves (#s294), built once per scan at the start of `prove_by_growth` from the
    /// rows the scan just read, and read again by `assemble`.
    moves: Moves,
    /// Every agent the last scan read whose store listed no session (#s1059), for the list to say
    /// so: an agent with no row otherwise reads the same as one the monitor does not read.
    empty_agents: Vec<Agent>,
}

impl State {
    /// The session that started `sid` as a headless worker (#s53), when this index knows it: the
    /// edge banked from the worker's environment, or — needing no sighting — the starter a one-shot
    /// session's own transcript names (#s653, Claude Code 2.1.329+), else its #373 scratch owner
    /// (knack's workers run in worktrees under their coordinator's scratchpad).
    /// `None` for a starter that is not a row here, so such a worker stays a row of its own.
    fn started_by(&self, sid: &str) -> Option<&str> {
        let row = self.rows.get(sid)?;
        let parent = self
            .started_by_edges
            .get(sid)
            .map(String::as_str)
            .or_else(|| row.one_shot.then_some(row.launched_by.as_deref()).flatten())
            .or_else(|| row.one_shot.then_some(row.spawned_by.as_deref()).flatten())?;
        (parent != sid && self.rows.contains_key(parent)).then_some(parent)
    }

    /// The sessions a search looks in (#s1437): active inside its window, and drawn as rows of the
    /// list, which a headless worker whose starter is known is not (#s53).
    fn conversations(&self) -> impl Iterator<Item = (&String, &Row)> {
        let start = crate::words::window_start();
        self.rows
            .iter()
            .filter(move |(sid, row)| row.activity() >= start && self.started_by(sid).is_none())
    }

    /// The group a session is listed under. The key IS the persisted `p:`/`a:` hide key (#27, #113):
    /// computed in ONE place — see `discover::session_key_from` for the full rule (repo wins over cwd,
    /// so hiding a project hides the whole repo, subdirs included). The `_from` form, not the
    /// transcript one, because the scan already resolved `repo`/`cwd` onto the row, so the rebuild
    /// loop stays I/O-free.
    ///
    /// #373: a session started in another session's scratch (knack's `claude -p` in a worktree under
    /// its scratchpad, a background job's tmp) belongs to the PROJECT of the session that started it —
    /// the owner: "group them under knack". Followed up the chain to the first session that is not
    /// one, and only through sessions this index knows: an id that merely looks like a session's
    /// leaves the row where it is.
    fn group_key(&self, sid: &str, row: &Row) -> discover::SessionKey {
        let mut home = row;
        for _ in 0..8 {
            match home
                .spawned_by
                .as_deref()
                .filter(|p| *p != sid)
                .and_then(|p| self.rows.get(p))
            {
                Some(parent) if !std::ptr::eq(parent, home) => home = parent,
                _ => break,
            }
        }
        discover::session_key_from(
            row.agent,
            home.repo.as_deref().map(Path::new),
            home.cwd.as_deref().map(Path::new),
        )
    }

    /// Take what a good read of the hide list found (#s1423): the file's entries are the set from
    /// now on, and with no file the set in memory stays. Whether the set changed.
    fn take_hide_list(&mut self, read: Option<BTreeSet<String>>) -> bool {
        self.ignored_unread = false;
        match read {
            Some(set) if set != self.ignored => {
                self.ignored = set;
                true
            }
            _ => false,
        }
    }
}

/// One session's attributed link, banked from the scan for the send routes (#133).
#[derive(Clone, Default)]
struct SendLink {
    /// The live agent pid, or `None` when the session is finished.
    pid: Option<u32>,
    /// The pane when the live agent is in tmux or herdr.
    pane: Option<PaneAddr>,
    /// Whether the process↔session link is proven (§3.1) — required to inject.
    confirmed: bool,
    /// The process names the session exactly in its own argv (#s234).
    named: bool,
}

/// The second line of a group: a project's FULL path (§4.2), the leaf-merge hedge: two checkouts
/// sharing a leaf, which is the label, stay distinguishable one line below. `path` is always `Some`
/// for a project key.
fn group_secondary(key: &discover::SessionKey) -> String {
    match key.kind {
        discover::SessionKeyKind::Project => tilde(
            &key.path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        ),
        discover::SessionKeyKind::Agent => "desktop agent · no workspace".to_string(),
    }
}

impl Row {
    /// When the session was last active, in seconds, as the list shows it: by its content, else by its
    /// file's time.
    fn activity(&self) -> u64 {
        self.last_event.unwrap_or_else(|| {
            self.tree_mtime
                .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0)
        })
    }
}

/// Per-session scan state, persistent across cycles — the "previous scan" half of §5's diff.
struct Row {
    path: PathBuf,
    agent: Agent,
    /// The session's EXACT working directory (`discover::project_path`) — subdir-precise,
    /// because every process-matching path keys off it: `newest_by_cwd`/`siblings` (the #145/#146
    /// heuristic doubt count), `live_sids_by_cwd` (injection gating), and `proved_pid` all compare
    /// it against a live process's `lsof` cwd, which is the real cwd, never the repo root.
    cwd: Option<String>,
    /// The git repo this session belongs to (`discover::repo_root`) — `cwd` normalized up to its
    /// `.git`. GROUPING keys off this so subdir sessions (whid's `.whid/run-…`) collapse into one
    /// project row; `cwd` stays the real dir for the process matching above.
    repo: Option<String>,
    title: String,
    /// Tree mtime at the last scan — the cheap CHANGE TRIGGER, and deliberately nothing
    /// more: an attached-but-idle agent client re-touches its transcript without appending
    /// (measured: mtime today, last content three weeks old), so mtime is when the FILE
    /// moved, not when the SESSION did.
    tree_mtime: Option<SystemTime>,
    /// The transcript's length at the last scan, the other half of the trigger: an append in
    /// the same coarse clock tick as the last scan leaves the mtime unchanged (#s136).
    transcript_len: Option<u64>,
    /// The last CONTENT timestamp in the transcript's tail — what "activity" actually
    /// means. Re-derived only when the mtime trigger fires; drives the display, the
    /// active-bucket ordering, and the growth diff.
    last_event: Option<u64>,
    /// The FIRST content timestamp — the session's start, for the rail's span display
    /// (#129), and `start_probed` so it is derived exactly ONCE: an append-only log's head
    /// never changes, and a miss costs the wide window (a re-probe per mtime tick would
    /// re-read a megabyte forever for the one session that has no head timestamp). A Claude
    /// head is settled once it holds its first prompt (#s653); until then it is under 64 KB, so
    /// a re-ask reads no more than the file.
    first_event: Option<u64>,
    start_probed: bool,
    /// The transcript's head says a one-shot run wrote it (`"entrypoint":"sdk-cli"`, what
    /// `claude -p` records) — read once, with the start. Only such a session can pair with a
    /// one-shot process (#s50).
    one_shot: bool,
    /// A one-shot session's BRIEF (#s53): the first line of the prompt it was started with, read
    /// once with the start. A worker's own title is its project's — on aries-black every knack
    /// worker read "knack" — so the Agents pane names a worker by what it was asked to do.
    brief: Option<String>,
    /// The session this one was forked from (#142), and whether we have looked. Read once the
    /// head is settled (`start_probed`): a fork's origin is fixed when it is created and no later
    /// write changes it. An edge `note_forks_from_argv` gave stands where the head names none.
    fork_from: Option<String>,
    fork_probed: bool,
    /// The session whose tools started this one (#s653), as its own transcript says (Claude Code
    /// 2.1.329's `derived-from`, via `subprocess`), read with `fork_from` and for a one-shot only:
    /// `started_by` files a ONE-SHOT under it, never an interactive session someone started from an
    /// agent's Bash.
    launched_by: Option<String>,
    /// The session whose scratch this one's cwd lies in (#373) — a knack worktree under its
    /// scratchpad, a job's tmp — and whether we have looked. Read once: a cwd never moves. Groups
    /// the session under that session's project (`assemble`), never as a project of its own.
    spawned_by: Option<String>,
    spawn_probed: bool,
    /// The agent process this session was matched to by GROWTH (#146), and that process's
    /// cwd at the time. For legacy discovery, transcript advancement supplies evidence
    /// about its writer — current native identity takes precedence. Once a session is the
    /// only grower in its directory the pairing is banked and outlives the growth that
    /// proved it. Dropped as soon as the pid is gone or has moved.
    proved_pid: Option<(u32, String)>,
    /// The agent's desktop app wrote this session last (#s1296), so none of the other processes in
    /// its folder is its own, and the transcript's mtime and length that was read at
    /// (`note_app_sessions`).
    app_wrote: bool,
    writer_read_at: Option<(Option<SystemTime>, Option<u64>)>,
    /// The validated transcript continuation, re-read whenever the transcript changes.
    continued_in: Option<claude_replay_core::Continuation>,
    /// When growth was last OBSERVED (scan clock) — drives the linger.
    grew_at: Option<Instant>,
    /// This observation was disqualified for PID attribution. Keep its activity visible;
    /// only a new transcript advancement supplies a different eligible observation.
    invalidated_growth: Option<Instant>,
    /// Counter fold of the visited entry's meta stream, keyed by the stream's mtime so a
    /// quiet session costs a `stat`, not a re-read.
    counters: Option<(SystemTime, Counters)>,
    /// Title re-derives when the transcript mtime moves past this (§4.1 under lazy: the
    /// mtime IS the refresh trigger).
    title_mtime: Option<SystemTime>,
    /// The ledger's answer for this session's OWN transcript (§14). Kept on the row so a cycle
    /// whose budget defers the fold still shows the last known subtotal or explicit unpriced state.
    cost: Option<crate::cost::CostSummary>,
}

fn merge_cost(
    left: Option<crate::cost::CostSummary>,
    right: Option<crate::cost::CostSummary>,
) -> Option<crate::cost::CostSummary> {
    match (left, right) {
        (Some(mut left), Some(right)) => {
            left.merge(right);
            Some(left)
        }
        (Some(summary), None) | (None, Some(summary)) => Some(summary),
        (None, None) => None,
    }
}

fn apply_sub_cost_update(
    entries: &mut HashMap<PathBuf, (String, crate::cost::CostSummary)>,
    path: &Path,
    root: String,
    update: crate::cost::CostUpdate,
) {
    match update {
        crate::cost::CostUpdate::Keep => {
            if let Some((old_root, _)) = entries.get_mut(path) {
                *old_root = root;
            }
        }
        crate::cost::CostUpdate::Replace(Some(summary)) => {
            entries.insert(path.to_path_buf(), (root, summary));
        }
        crate::cost::CostUpdate::Invalidate | crate::cost::CostUpdate::Replace(None) => {
            entries.remove(path);
        }
    }
}

fn aggregate_sub_costs(
    entries: &HashMap<PathBuf, (String, crate::cost::CostSummary)>,
) -> HashMap<String, crate::cost::CostSummary> {
    let mut totals = HashMap::new();
    for (root, summary) in entries.values() {
        totals
            .entry(root.clone())
            .and_modify(|total: &mut crate::cost::CostSummary| total.merge(*summary))
            .or_insert(*summary);
    }
    totals
}

/// One cost pass (§14, cost.rs) over the rows the last scan found, folding at most `allowance`
/// bytes across all of them: a read's scan runs one with a small allowance, the pricing between
/// reads one per slice (#s1111). A fold the allowance cuts keeps the row's previous price and is
/// picked up by the next pass. Returns whether the pass left a transcript partly priced for lack
/// of allowance.
fn cost_pass(st: &mut State, scope: &CostScope, allowance: u64, snapshots: Snapshots) -> bool {
    let mut budget = allowance;
    let ledger = st
        .ledger
        .get_or_insert_with(|| crate::cost::CostLedger::new(&scope.cache_root));
    for row in st.rows.values_mut() {
        match ledger.cost_with(row.agent, &row.path, &mut budget, snapshots) {
            crate::cost::CostUpdate::Keep => {}
            crate::cost::CostUpdate::Invalidate => row.cost = None,
            crate::cost::CostUpdate::Replace(cost) => row.cost = cost,
        }
    }
    // Sub-agent roll-up (§14): price every sub-agent rollout and bank it on the MAIN
    // row that (transitively) spawned it. Rows are keyed by file STEM while a rollout
    // names its parent by bare uuid, so the uuid embedded in each stem is the bridge;
    // and a parent may itself be a sub-agent, so the chain is chased — with the same
    // 64-hop cap as `family_root` — until it lands on a row.
    let mut root_of: HashMap<String, String> = HashMap::new();
    for sid in st.rows.keys() {
        if let Some(u) = trailing_uuid(sid) {
            root_of.insert(u, sid.clone());
        }
    }
    let mut seen_sub_costs = HashSet::new();
    for a in adapters() {
        if !scope.only.is_empty() && !scope.only.contains(&a.agent()) {
            continue;
        }
        // The adapters list sub-agents machine-wide only, so an index over chosen stores
        // (#s426) banks none: it would read this machine's own stores, not the host's. Its
        // rows' cost leaves out their sub-agents' spend.
        if scope.chosen_stores {
            continue;
        }
        let subs = a.store_subagent_transcripts();
        let parent: HashMap<&str, &str> = subs
            .iter()
            .map(|(_, own, up)| (own.as_str(), up.as_str()))
            .collect();
        for (path, _own, first_up) in &subs {
            let mut cur = first_up.as_str();
            let mut root = None;
            for _ in 0..64 {
                if let Some(stem) = root_of.get(cur) {
                    root = Some(stem.clone());
                    break;
                }
                match parent.get(cur) {
                    Some(&next) if next != cur => cur = next,
                    _ => break, // dangling lineage: its spend has no row to land on
                }
            }
            let Some(root) = root else { continue };
            seen_sub_costs.insert(path.clone());
            let update = ledger.cost_with(a.agent(), path, &mut budget, snapshots);
            apply_sub_cost_update(&mut st.sub_cost_entries, path, root, update);
        }
    }
    // Presence and lineage come from this scan. Deleted or now-dangling child transcripts must
    // disappear, while an extant child's `Keep` result retains its last authoritative summary.
    st.sub_cost_entries
        .retain(|path, _| seen_sub_costs.contains(path));
    st.sub_costs = aggregate_sub_costs(&st.sub_cost_entries);
    ledger.take_left()
}

#[derive(Clone)]
struct Counters {
    turns: usize,
    tools: usize,
    subs: usize,
    child_running: bool,
}

/// One process, with the session-mapping and terminal facts #112's link resolution
/// consumes — all gathered per the VERIFIED mechanisms of design/session-liveness-probe.md.
/// The expensive facts (env, fds, tty) are filled for AGENT processes only.
struct Proc {
    pid: u32,
    /// The session this Claude process's own record names, verified against its pid and start
    /// (`apply_registry`).
    native_session: Identity,
    argv: String,
    exe_base: String,
    /// The argv after the executable's whole path ([`exe_path`]), which may hold spaces: where
    /// `attach` is read, so a client under such a path is still known as one.
    after_exe: String,
    /// Working directory (`lsof -Fpfn`, the `cwd` fd) — the Claude heuristic link.
    cwd: Option<String>,
    /// Open `.jsonl` paths — Codex holds its rollout open, the probe's exact fd link.
    open_jsonl: Vec<String>,
    /// Controlling tty (`ps -o tty=`); `None` when detached (`??`).
    tty: Option<String>,
    /// The process state (`ps -o stat=`, like `S+` or `T`), whose `+` and `T` say whether it
    /// holds its terminal's foreground (`holds_foreground`, #s335); `None` when not read.
    stat: Option<String>,
    /// With tmux the nearest multiplexer, the tty of the pane's shell: the tmux server's direct
    /// child in this process's parent chain, or the process itself as the pane's command (#s337,
    /// `apply_nesting_ttys`); `None` when not read.
    pane_tty: Option<String>,
    /// `TMUX_PANE=%N` from the process ENVIRONMENT (`ps eww`) — the probe's finding: the
    /// multiplexer is visible nowhere else, and `%N` is the injection target.
    pane: Option<String>,
    /// The socket path from `TMUX=/path,pid,idx` — pane ids are unique per SERVER, so two
    /// servers each have a `%0` and the socket is what disambiguates the target.
    tmux_sock: Option<String>,
    /// `STY=<name>` — GNU screen's equivalent.
    screen: Option<String>,
    /// `HERDR_PANE_ID=wN:pN` — the herdr pane (#s226). herdr sets it in every pane it runs.
    herdr_pane: Option<String>,
    /// `HERDR_SOCKET_PATH` — which herdr server the pane belongs to (one per named session).
    herdr_socket: Option<String>,
    /// With a herdr or tmux pane in its environment, the NEAREST multiplexer up the process's
    /// parent chain (`apply_nesting_ttys`): an outer one's marker is inherited and names a pane this
    /// agent is not in, and a marker with no multiplexer up the chain names no pane at all.
    inner_mux: Option<Mux>,
    /// With a herdr or tmux pane in its environment, another agent process (not a helper) sits
    /// between this process and that nearest multiplexer (`apply_nesting_ttys`): it was started from
    /// that agent's Bash, and the pane's input goes to that agent, not to this one.
    under_agent: bool,
    /// The tmux server's pid, the second field of `TMUX=/path,pid,idx`.
    tmux_server_pid: Option<u32>,
    /// When the process started, in epoch seconds (`ps -o etime=`, so to the second) — what pairs a
    /// one-shot `claude -p` with the session it created (#s50).
    started: Option<u64>,
    /// The session whose Bash started this process (#s53), from its inherited ENVIRONMENT: Claude
    /// Code exports `CLAUDE_CODE_SESSION_ID` (its own session) and `CLAUDE_CODE_CHILD_SESSION=1`
    /// into every Bash tool command, and a `claude -p` started there carries both — measured on a
    /// running worker whose parent pid was 1, so the process tree alone would not have said. Set
    /// only when both are present.
    parent_session: Option<String>,
    /// `CLAUDE_CONFIG_DIR` from the environment: where this Claude process keeps its files (#s301).
    claude_home: Option<String>,
    /// `CLAUDE_CONFIG_DIR` was set, but not to an absolute path: where its files are is not known.
    claude_home_unknown: bool,
    /// The process's own record, `<claude home>/sessions/<pid>.json`, says it is an interactive
    /// launch (`entrypoint: cli`), whatever its argv reads like (#s301, `apply_session_files`).
    cli_launch: bool,
    /// The process's own record says its conversation was PARKED in a background job (#s294,
    /// `apply_session_files`): the session the record names (the one the process started on) and
    /// the job's id, the first eight characters of the session the conversation moved to.
    parked: Option<Parked>,
    /// The name the person gave the session in this process's verified record (#s819,
    /// `claude_registry::Record::name`): what `agent-monitor relay --to` finds a session by.
    given_name: Option<String>,
    /// Where this process's record was read, when it verified (#s819): the relay reads its status
    /// again there right before typing.
    sessions_dir: Option<PathBuf>,
}

/// What a process's own record says about a move (#s294). Measured on Claude Code 2.1.312, on
/// both moves found on this machine: the pane process's `sessions/<pid>.json` keeps the OLD
/// `sessionId` and gains `parkedJobId`, the job's short id. The job's engine writes a record of its
/// own that names the new session (`kind: bg`). A move is followed only when the job's
/// `jobs/<id>/state.json` names the whole new session (`job_hosts`), never by the prefix alone.
/// `parkedJobId` lasts as long as the process (#s349, measured on 2.1.318 in a scratch home): nothing
/// the reader did from the job list cleared it, Esc back to the conversation included, and it went
/// only with the process. The client's code also clears it when `claude agents` returns as a child
/// process, a path off by default, and when the process itself switches session.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Parked {
    /// The record's `sessionId`: the session the process was started on.
    session: String,
    /// `parkedJobId`.
    job: String,
}

impl Proc {
    /// Whether this process runs `program`, given as its path ends (`TranscriptAdapter::desktop_app`).
    fn runs(&self, program: &str) -> bool {
        self.argv
            .trim_start()
            .strip_suffix(self.after_exe.as_str())
            .is_some_and(|exe| exe.ends_with(program))
    }

    /// The session this process runs: its verified record's, else what its argv names.
    fn session_ref(&self) -> Option<SessionRef> {
        self.native_session
            .session()
            .map(|session| SessionRef::Exact(session.to_string()))
            .or_else(|| self.argv_session_ref())
    }

    /// The session this process's argv names, whatever its record says: what a growth fence is
    /// recorded against, since a scan whose record cannot be read falls back to it.
    fn argv_session_ref(&self) -> Option<SessionRef> {
        session_ref(&self.argv).or_else(|| {
            (!argv_says_one_shot(&self.argv))
                .then(|| attach_ref(&self.after_exe.split_whitespace().collect::<Vec<_>>()))
                .flatten()
        })
    }

    /// A pane's client for a background session (`claude attach <prefix>`).
    fn attach_client(&self) -> bool {
        self.after_exe.split_whitespace().next() == Some("attach")
    }
}

/// Whether `pid`'s own verified record names `sid`.
fn registry_identifies(procs: &[Proc], pid: u32, sid: &str) -> bool {
    procs
        .iter()
        .any(|p| p.pid == pid && p.native_session.session() == Some(sid))
}

/// Whether a pane send may go to `pid` beside other live sessions in its project. Only a herdr
/// pane whose process's own record names `sid` may (the owner's decision s271): herdr checks the
/// pane's session again right before typing (`herdr agent get`), and tmux has no such check — a
/// `claude` started through a pty wrapper inherits its starter's `TMUX_PANE`. That check holds
/// only while one agent reads the pane, which `pane_shared` makes sure of first: a `claude`
/// started from an agent's Bash inherits the herdr pane too, and herdr's record of the pane then
/// names the child's session. Background resume is never covered: it always needs a quiet project.
fn pane_send_beside_siblings(procs: &[Proc], pid: u32, sid: &str, addr: &PaneAddr) -> bool {
    matches!(addr, PaneAddr::Herdr { .. }) && registry_identifies(procs, pid, sid)
}

/// Whether another agent may be reading the pane `pid` is placed in, so that what is typed there
/// could reach it instead. An agent's Bash can start an interactive `claude` (or `codex`) through a
/// pty wrapper (`script -q /dev/null claude`): the child inherits the pane's markers, so it reads
/// as that pane, while the pane's input goes to the agent that started it. So it is true, in a tmux
/// pane and a herdr pane alike, when `pid` runs below another agent process (`Proc::under_agent`).
/// In tmux such a child in another directory, the lone agent process there, was linked to its
/// session, confirmed, and offered the send, which typed into its starter's input (#s318); tmux has
/// no check of the pane's session before typing, so this is the only one.
///
/// It is also true when another agent process (not a helper) is placed in the same pane of the
/// same server — in any directory — and runs below no other agent: a `claude` suspended with
/// Ctrl-Z while the pane's shell runs `codex`, or another `claude`, in the foreground. The text
/// would reach the foreground agent; in herdr its record still names the suspended session, so the
/// check before typing passes (#s258 review), and tmux has no check at all (#s333), while the
/// one-live-session rule counts only the same agent in the same directory (#s59). A one-shot the
/// pane's shell runs (`codex exec`, `claude -p`) counts as well: it reads no pane, but what is
/// typed waits in the terminal for the shell behind it, which runs it as a command once the
/// one-shot ends (a `codex -p <profile>` is no one-shot at all, #s326). So does an agent the
/// pane's shell runs in the background (`codex exec … &`), for as long as it runs: what counts is
/// being in the pane, not being in its foreground.
///
/// Below another agent, only herdr counts a sibling, and only a Claude process or a kind the
/// monitor cannot place (an extra pattern) that is no one-shot: herdr's hook is installed for
/// Claude alone, so a child `claude` rewrites herdr's record of the pane, which `herdr agent get`
/// answers before typing. In tmux it does not: the pane's input still goes to its starter, and
/// tmux keeps no record a child could rewrite. A `codex exec` or a Codex MCP server the outer
/// agent's Bash starts inherits the pane but rewrites nothing, and a `claude -p` worker an agent
/// starts reads no pane (#s53, #s332): neither takes the outer session's send away while it runs.
fn pane_shared(procs: &[Proc], pid: u32, addr: &PaneAddr) -> bool {
    let herdr = matches!(addr, PaneAddr::Herdr { .. });
    procs.iter().any(|p| {
        if p.pid == pid {
            return p.under_agent;
        }
        is_agent_exe(&p.exe_base, &p.argv)
            && (!p.under_agent || (herdr && serves(p, Agent::CLAUDE)))
            && !is_helper(&p.argv)
            && !(p.under_agent && one_shot(p))
            && Terminal::of(p).pane_addr().as_ref() == Some(addr)
    })
}

/// A live Claude process in `cwd` whose verified record names a session no row links to yet (its
/// transcript not indexed): it occupies the project as a linked session would. Helpers (`daemon`,
/// `bg-pty-host`, `bg-spare`) record a session that never gets a transcript and drive none, and a
/// process whose cwd is unknown is not counted in any project.
fn unresolved_registry_writer(
    procs: &[Proc],
    agent: Agent,
    cwd: Option<&str>,
    links: &HashMap<String, SendLink>,
) -> bool {
    let Some(cwd) = cwd else { return false };
    agent == Agent::CLAUDE && unresolved_registry_cwds(procs, links).contains(cwd)
}

/// Every directory `unresolved_registry_writer` holds, found in one pass over the processes so a
/// snapshot asks once rather than once per row.
fn unresolved_registry_cwds<'a>(
    procs: &'a [Proc],
    links: &HashMap<String, SendLink>,
) -> HashSet<&'a str> {
    procs
        .iter()
        .filter(|p| {
            !is_helper(&p.argv)
                && p.native_session
                    .session()
                    .is_some_and(|sid| links.get(sid).and_then(|link| link.pid).is_none())
        })
        .filter_map(|p| p.cwd.as_deref())
        .collect()
}

/// Each process's session, read once per scan (as #s311 did for the owners map), so a link is a
/// lookup here rather than a pass over every process for every session.
struct ProcTable<'a> {
    procs: &'a [Proc],
    by_pid: HashMap<u32, &'a Proc>,
    /// Processes by the session their verified record names (`claude_registry`).
    recorded: HashMap<&'a str, Vec<&'a Proc>>,
    /// Processes with a verified record, whatever it names.
    verified: Vec<&'a Proc>,
    /// Agent processes by the session they name exactly (`Proc::session_ref`).
    exact: HashMap<String, Vec<&'a Proc>>,
    /// Agent processes naming a session by a prefix only (`attach <prefix>`).
    prefixed: Vec<(String, &'a Proc)>,
    /// Agent processes by each transcript they hold open, in process order. `Path` hashes as it
    /// compares, so this is `holds_transcript`'s lexical equality; the test
    /// `proc_table_holding_matches_holds_transcript` compares the two.
    holding: HashMap<&'a Path, Vec<&'a Proc>>,
}

impl<'a> ProcTable<'a> {
    fn new(procs: &'a [Proc]) -> Self {
        let mut table = ProcTable {
            procs,
            by_pid: HashMap::new(),
            recorded: HashMap::new(),
            verified: Vec::new(),
            exact: HashMap::new(),
            prefixed: Vec::new(),
            holding: HashMap::new(),
        };
        for p in procs {
            table.by_pid.insert(p.pid, p);
            if let Some(sid) = p.native_session.session() {
                table.recorded.entry(sid).or_default().push(p);
                table.verified.push(p);
            }
            if !is_agent_exe(&p.exe_base, &p.argv) {
                continue;
            }
            match p.session_ref() {
                Some(SessionRef::Exact(sid)) => table.exact.entry(sid).or_default().push(p),
                Some(SessionRef::Prefix(prefix)) => table.prefixed.push((prefix, p)),
                None => {}
            }
            for path in &p.open_jsonl {
                table.holding.entry(Path::new(path)).or_default().push(p);
            }
        }
        table
    }

    /// Whether `pid`'s own verified record names `sid`.
    fn records(&self, pid: u32, sid: &str) -> bool {
        self.by_pid
            .get(&pid)
            .is_some_and(|p| p.native_session.session() == Some(sid))
    }

    /// Whether some process's verified record names `sid`.
    fn recorded(&self, sid: &str) -> bool {
        self.recorded.contains_key(sid)
    }

    /// The agent processes naming `sid` through their record or argv (`process_names_session`).
    fn naming<'s>(
        &'s self,
        sid: &'s str,
        prefix_unique: &'s dyn Fn(&str) -> bool,
    ) -> impl Iterator<Item = &'a Proc> + 's {
        let exact = self.exact.get(sid).into_iter().flatten().copied();
        let prefixed = self
            .prefixed
            .iter()
            .filter(move |(prefix, _)| sid.starts_with(prefix.as_str()) && prefix_unique(prefix))
            .map(|(_, p)| *p);
        exact.chain(prefixed)
    }

    /// The agent processes holding `transcript` open, in process order.
    fn holding<'s>(&'s self, transcript: &Path) -> impl Iterator<Item = &'a Proc> + 's {
        self.holding.get(transcript).into_iter().flatten().copied()
    }
}

/// A terminal multiplexer that hosts panes (#s226).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mux {
    Tmux,
    Herdr,
    /// screen or zellij: a multiplexer we do not drive, nearer than any herdr around it.
    Other,
}

/// How a live agent process maps to a session row, and what hosts it.
struct AgentLink {
    pid: u32,
    /// Exact link (sid in argv, or the transcript held open) vs the cwd+recency heuristic.
    confirmed: bool,
    /// The process names this session EXACTLY in its own argv (`--resume <id>`,
    /// `--session-id <id>`): what lets a consent grant follow a herdr restore (#s234).
    named: bool,
    terminal: Terminal,
}

/// Directory matching is allowed only for the selected history and unclaimed processes.
enum DirectoryMatch<'a> {
    Disabled,
    Unclaimed(&'a HashSet<u32>),
}

/// Does this argv name `sid` by the flag a launch passes — `--session-id <id>`, or `--resume <id>`
/// outside a fork — as a whole token? What lets a consent grant follow a herdr restore, which runs
/// `claude --resume <id>` (#s234). Stricter than `session_ref` on purpose (the #s234 review): no
/// bare uuid anywhere in the argv (an interactive prompt may quote another session's id), no
/// `attach` client, no path form, and no argv with `-p` in it anywhere (`argv_says_one_shot`, never
/// `one_shot`): a one-shot's prompt rides in its argv, and so does an interactive start prompt. Known gap: the
/// argv is `ps -o command`'s space-joined line, so a prompt that quotes `--resume <id>` word for word
/// reads as the flag; that can only mislead the row's badge, since `herdr agent get` must still name
/// this session before anything is typed (`control::herdr_send_verdict`).
fn names_exactly(argv: &str, sid: &str) -> bool {
    if argv_says_one_shot(argv) {
        return false;
    }
    let toks: Vec<&str> = argv.split_whitespace().collect();
    let after = |flag: &str| {
        toks.iter()
            .position(|t| *t == flag)
            .and_then(|i| toks.get(i + 1))
            .copied()
    };
    if let Some(id) = after("--session-id") {
        return id == sid;
    }
    !toks.contains(&"--fork-session") && after("--resume") == Some(sid)
}

/// What hosts the agent — and therefore whether it can be CONTROLLED (§3 of the probe:
/// injection is the multiplexer's property; a bare tty is not controllable, deliberately).
enum Terminal {
    Tmux {
        pane: String,
        /// Socket basename when it is not the default server — the disambiguator a
        /// `tmux -L <name>` target needs.
        sock: Option<String>,
    },
    /// A herdr pane (#s226) and its server's socket.
    Herdr {
        pane: String,
        socket: Option<String>,
    },
    Screen(String),
    Tty,
    Detached,
}

impl Terminal {
    fn of(p: &Proc) -> Terminal {
        // #s226: a pane of one multiplexer can sit inside a pane of the other, and the inner one
        // hands its children the OUTER pane's markers too: a herdr server started from a tmux
        // pane gives every herdr pane `TMUX_PANE`, and tmux started in a herdr pane gives every
        // tmux pane `HERDR_PANE_ID`. Typing at the outer pane reaches whatever sits there now,
        // never this agent. With both, the nearest multiplexer in the parent chain decides; with
        // no answer, the agent is in no pane we may drive. herdr sets its socket in every pane,
        // so a pane id without one is no herdr pane we can address.
        // So a herdr marker is believed only when herdr IS the nearest multiplexer up the chain
        // (`apply_nesting_ttys`, which also catches screen or zellij inside a herdr pane), and tmux
        // inside herdr is tmux only when tmux is the nearest.
        if let Some(pane) = &p.herdr_pane {
            match (p.inner_mux, &p.herdr_socket) {
                (Some(Mux::Herdr), Some(socket)) => {
                    return Terminal::Herdr {
                        pane: pane.clone(),
                        socket: Some(socket.clone()),
                    }
                }
                (Some(Mux::Tmux), _) if p.pane.is_some() => {}
                (Some(Mux::Other), _) if p.screen.is_some() => {
                    return Terminal::Screen(p.screen.clone().unwrap_or_default())
                }
                _ => {
                    return if p.tty.is_some() {
                        Terminal::Tty
                    } else {
                        Terminal::Detached
                    }
                }
            }
        }
        // #s334: a tmux marker is believed the same way, only when tmux IS the nearest
        // multiplexer up the chain (its server by the pid `TMUX` names, or by name). An agent's
        // own processes carry `TMUX_PANE` without running in the pane (Claude Code's
        // `--bg-pty-host` engine under `claude daemon run`, which inherits its attach client's,
        // and anything such a session's Bash starts), and so does whatever was launched from a
        // pane and runs outside it (an editor's terminal, a child whose starter exited). A chain
        // that could not be read (its `ps` over the bound) decides nothing, so no pane.
        match (&p.pane, &p.screen, &p.tty) {
            (Some(_), Some(sty), _) if p.inner_mux == Some(Mux::Other) => {
                Terminal::Screen(sty.clone())
            }
            (Some(_), _, tty) if p.inner_mux != Some(Mux::Tmux) => {
                if tty.is_some() {
                    Terminal::Tty
                } else {
                    Terminal::Detached
                }
            }
            (Some(pane), _, _) => Terminal::Tmux {
                pane: pane.clone(),
                sock: p
                    .tmux_sock
                    .as_deref()
                    .and_then(|s| s.rsplit('/').next())
                    .filter(|b| *b != "default")
                    .map(str::to_string),
            },
            (None, Some(sty), _) => Terminal::Screen(sty.clone()),
            (None, None, Some(_)) => Terminal::Tty,
            (None, None, None) => Terminal::Detached,
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Terminal::Tmux { .. } => "tmux",
            Terminal::Herdr { .. } => "herdr",
            Terminal::Screen(_) => "screen",
            Terminal::Tty => "tty",
            Terminal::Detached => "detached",
        }
    }
    /// The controllable target — a tmux or herdr pane, or a screen session name; `None` when
    /// the host shape has no supported control channel.
    fn target(&self) -> Option<&str> {
        match self {
            Terminal::Tmux { pane, .. } | Terminal::Herdr { pane, .. } => Some(pane),
            Terminal::Screen(name) => Some(name),
            _ => None,
        }
    }
    /// The pane the send-prompt path types into: tmux (#133) or herdr (#s226). screen and a
    /// bare tty are out of scope for injection.
    fn pane_addr(&self) -> Option<PaneAddr> {
        match self {
            Terminal::Tmux { pane, sock } => Some(PaneAddr::Tmux {
                sock: sock.clone(),
                pane: pane.clone(),
            }),
            Terminal::Herdr { pane, socket } => Some(PaneAddr::Herdr {
                socket: socket.clone(),
                pane: pane.clone(),
            }),
            _ => None,
        }
    }
}

impl Index {
    /// Where the images sent to a session are kept (#s237): the session's transcript names each
    /// one's file as its source.
    pub fn sent_images_dir(&self, sid: &str) -> PathBuf {
        self.cache_root.join("sent-images").join(sid)
    }

    /// Build the index over a cache root and a STATE directory. Both are passed in rather
    /// than resolved here (#153): a binary passes [`state_dir()`], a test passes its own
    /// scratch, and neither can reach the other's files by accident.
    pub fn new(cache_root: PathBuf, state_dir: PathBuf, only: Vec<Agent>) -> Self {
        // Reads the state path and NOTHING else (#154). Adopting a pre-#197 list is a one-time
        // migration, so it belongs at startup — see [`migrate_hide_list`] — not in a constructor
        // that runs on every launch and would have to reach outside the paths it was given.
        let (ignored, ignored_unread) = match read_ignored(&state_dir.join("ignored.json")) {
            Ok(set) => (set.unwrap_or_default(), false),
            Err(e) => {
                eprintln!(
                    "warning: the hide list at {} is unreadable ({e}) — NOT treating it as \
                     \"nothing hidden\"; the list is left alone until it can be read",
                    state_dir.join("ignored.json").display()
                );
                (BTreeSet::new(), true)
            }
        };
        let started_by_edges = read_started_by(&cache_root.join(STARTED_BY_FILE));
        Self {
            words: crate::words::Words::new(&cache_root),
            cache_root,
            only,
            state_dir,
            stores: None,
            probes: true,
            writes: true,
            pricing: Pricing::default(),
            progress: ScanCount::new(),
            heartbeat: Heartbeat::default(),
            state: std::sync::Arc::new(std::sync::Mutex::new(State {
                ignored,
                ignored_unread,
                started_by_edges,
                ..Default::default()
            })),
        }
    }

    /// Take what the start's move of the older hide list came to (#s1426, [`migrate_hide_list`]).
    /// One that failed is still owed: the index keeps `candidates` and tries again at each scan and
    /// before each hide or restore, and the list counts as not read until the move goes through.
    /// After a start where nothing failed, the older places are never looked at.
    pub fn with_hide_list_move(
        self,
        moved: Result<(), HideListTrouble>,
        candidates: &[PathBuf],
    ) -> Self {
        if moved.is_err() {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.older_hide_lists = candidates.to_vec();
            st.ignored_unread = true;
        }
        self
    }

    /// List only these stores, each an agent and a store root, instead of every agent's store on
    /// this machine (#s426): what a host that mounts the route table serves. A store whose agent
    /// cannot list a chosen root lists nothing, and says so once.
    pub fn with_stores(mut self, stores: Vec<(Agent, PathBuf)>) -> Self {
        self.stores = Some(stores);
        self
    }

    /// Read none of this machine's processes, the desktop app's records or herdr (#s426). A
    /// row then has no process: no `pid`, `term` or `target`, its state what its transcript
    /// alone shows, and nothing to send into.
    pub fn without_process_probes(mut self) -> Self {
        self.probes = false;
        self
    }

    /// Write nothing under the cache root (#s819): no cost ledger (a scan prices nothing), no
    /// agent-state pass (its dumps under `state/`, and the herdr reader it starts), and the worker
    /// edges kept in memory only. For `agent-monitor relay`, a second scanner beside the monitor
    /// that owns the root; rows then carry no cost and no `agentState`.
    pub fn without_writes(mut self) -> Self {
        self.writes = false;
        self
    }

    /// Reads none of this machine's processes and takes the agents `ps` names (`pid command…` lines)
    /// for the ones there are (#s1269), for a test of a live session's row.
    #[cfg(test)]
    pub(crate) fn with_processes(self, ps: &str) -> Self {
        self.state.lock().unwrap().procs = parse_ps(ps);
        self.without_process_probes()
    }

    /// A scan's cost pass folds at most `bytes` of transcript (#s1111), for a test whose store
    /// is far smaller than the real allowance.
    #[cfg(test)]
    fn with_cost_allowance(mut self, bytes: u64) -> Self {
        self.pricing.read = bytes;
        self
    }

    /// The pricing between reads folds `slice` bytes at a time and leaves the state free for
    /// `pause` after each (#s1111), for a test whose store is far smaller than a real slice.
    #[cfg(test)]
    fn with_pricing_slices(mut self, slice: u64, pause: Duration) -> Self {
        self.pricing.slice = slice;
        self.pricing.pause = pause;
        self
    }

    /// A row's cost as the ledger last left it, read without a scan (#s1111).
    #[cfg(test)]
    fn row_cost(&self, sid: &str) -> Option<crate::cost::CostSummary> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.rows.get(sid).and_then(|row| row.cost)
    }

    /// Whether the pricing between reads is running (#s1111), read without a scan.
    #[cfg(test)]
    fn pricing(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).pricing
    }

    /// This index's state, held weakly as the pricing between reads holds it (#s1111).
    #[cfg(test)]
    fn state_weak(&self) -> std::sync::Weak<std::sync::Mutex<State>> {
        std::sync::Arc::downgrade(&self.state)
    }

    /// When the last scan ran, and whether the pricing has moved costs since the snapshot was
    /// assembled (#s1111), read without a scan.
    #[cfg(test)]
    fn scan_and_moved(&self) -> (Option<Instant>, bool) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (st.scanned_at, st.costs_moved)
    }

    /// Where and when the first scan says how far it has got (#s939): once it has run `after`, a
    /// line every `every`, and a closing line if it said anything. By default stderr, after
    /// [`SCAN_HEARTBEAT_AFTER`], every [`SCAN_HEARTBEAT_EVERY`].
    pub fn with_scan_heartbeat(
        mut self,
        after: Duration,
        every: Duration,
        sink: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        self.heartbeat = Heartbeat {
            after,
            every,
            sink: std::sync::Arc::new(sink),
        };
        self
    }

    /// How far the scan running now, or the last one, has got (#s939). Never waits on a scan.
    pub fn scan_progress(&self) -> ScanProgress {
        self.progress.read()
    }

    /// Whether this index reads this machine's processes, the Claude desktop app's records and
    /// herdr ([`Index::without_process_probes`]). The route table leaves the Arrange choice's
    /// readers out with them.
    pub fn probes(&self) -> bool {
        self.probes
    }

    /// The pane grants in this index's state directory (#s426): what a row's `consented` reads,
    /// and what a send, a dialog and a grant ask. A host's index keeps its own, never the
    /// monitor's beside it.
    pub fn consent(&self) -> crate::consent::ConsentStore {
        crate::consent::ConsentStore::new(crate::consent::consent_file(&self.state_dir))
    }

    /// The pane passcode in this index's state directory (#s426), which a grant asks for.
    pub fn passcode(&self) -> crate::consent::Passcode {
        crate::consent::Passcode::new(crate::consent::passcode_file(&self.state_dir))
    }

    /// The transcripts one agent's stores hold: the machine-wide store, or the roots this
    /// index was given for that agent.
    fn transcripts_of(&self, a: &dyn claude_replay_core::TranscriptAdapter) -> Vec<PathBuf> {
        let Some(stores) = &self.stores else {
            return a.store_transcripts();
        };
        let mut found = Vec::new();
        for (agent, root) in stores.iter().filter(|(agent, _)| *agent == a.agent()) {
            match a.store_transcripts_in(root) {
                Some(paths) => found.extend(paths),
                None => {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        eprintln!(
                            "agent-monitor: {} cannot list a chosen store ({}); it lists nothing",
                            agent.label(),
                            root.display()
                        )
                    });
                }
            }
        }
        found
    }

    /// Install the host's live native ownership view without activating a runtime.
    pub fn require_shared_codex_runtime(&self, owner: std::sync::Arc<dyn NativeSessions>) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .legacy_send_policy = LegacySendPolicy::SharedCodexRuntime(owner);
    }

    /// Rebuild the filtered inventory after an explicit native transition.
    pub fn native_sessions_changed(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .scanned_at = None;
    }

    /// Refuse only a Codex session currently attached to this gateway.
    pub fn shared_codex_required(&self, sid: &str) -> bool {
        self.agent_for_session(sid) == Some(Agent::CODEX)
            && self
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .legacy_send_policy
                .allow_session(Agent::CODEX, sid)
                .is_err()
    }

    /// This index's hide list — under the state dir it was CONSTRUCTED with (#153).
    fn hide_list(&self) -> PathBuf {
        self.state_dir.join("ignored.json")
    }

    /// Read the hide list, first moving the older one over when that is still owed (#s1426). Says
    /// nothing on stderr: it runs at every scan, and the start gave its warning.
    fn read_hide_list(&self, st: &mut State) -> Result<Option<BTreeSet<String>>, HideListTrouble> {
        let path = self.hide_list();
        if !st.older_hide_lists.is_empty() {
            move_hide_list(&path, &st.older_hide_lists)?;
            st.older_hide_lists.clear();
        }
        read_ignored(&path).map_err(|e| HideListTrouble::Unreadable(path, e))
    }

    /// Toggle a hide key (#113): `add` inserts, else removes. Persists the set to the
    /// monitor's own root and re-assembles the snapshot in place so the very next
    /// `/api/sessions` (the client re-polls right after) reflects the change. Returns a tiny
    /// JSON ack with the current hide count.
    ///
    /// The file is read again first (#s1423), and the toggle is made on what it holds. A file
    /// that cannot be read changes nothing, on disk or in memory, and the answer says why:
    /// saving the set in memory would write over a list this monitor never saw. A change that
    /// cannot be saved is not made either, and says so: the next hide or restore reads the file
    /// again, and would drop it after the page had said it was done. With no file, a set that
    /// holds anything is saved even when the toggle changes nothing, for the same reason. While the
    /// move of an older list is owed, it is tried first, and a move that fails changes nothing
    /// (#s1426).
    pub fn set_ignore(&self, key: &str, add: bool) -> String {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.hide_list();
        let refused =
            |why: HideListTrouble| json!({ "ok": false, "error": why.refusal() }).to_string();
        let read = match self.read_hide_list(&mut st) {
            Ok(read) => read,
            Err(why) => return refused(why),
        };
        let no_file = read.is_none();
        let differed = st.take_hide_list(read);
        let changed = if add {
            st.ignored.insert(key.to_string())
        } else {
            st.ignored.remove(key)
        };
        let unsaved = changed || (no_file && !st.ignored.is_empty());
        let saved = if unsaved {
            save_ignored(&path, &st.ignored)
        } else {
            Ok(())
        };
        if changed && saved.is_err() {
            if add {
                st.ignored.remove(key);
            } else {
                st.ignored.insert(key.to_string());
            }
        }
        // Re-derive the snapshot from the unchanged rows under the new hide set (no
        // rescan needed — hiding is a view filter, not a discovery change). The
        // state pass does not re-run: hiding changes the view, not any state.
        if (changed || differed) && st.scanned_at.is_some() {
            self.reassemble(&mut st);
        }
        if let Err(e) = saved {
            return refused(HideListTrouble::Unsaved(path, e));
        }
        json!({ "ok": true, "ignored": st.ignored.len() }).to_string()
    }

    /// Assemble the snapshot again from the rows as they stand, with no scan: after a hide (#113)
    /// or a slice of the pricing between reads (#s1111). Finished the SAME way the scan finishes
    /// it, from the links and states that scan left: re-deriving the raw snapshot and skipping the
    /// state annotation is how hiding one session silently stripped `agentState*` from every row
    /// until the next scan. A hide skipped the send blocks too, and dropped a live row's
    /// `sendBlock` until the next scan.
    fn reassemble(&self, st: &mut State) {
        let mut snap = self.assemble(st, &mut Vec::new());
        annotate_send_blocks(&mut snap, st);
        annotate_agent_state(&mut snap, &st.state_tracker);
        st.snapshot = snap.to_string();
        st.costs_moved = false;
    }

    /// Identify a stored session without interpreting process liveness as writer
    /// ownership. Shared Codex mode uses this before every legacy write route.
    pub fn agent_for_session(&self, sid: &str) -> Option<Agent> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        self.scan(&mut state, &|_| {});
        state.scanned_at = Some(Instant::now());
        state.rows.get(sid).map(|row| row.agent)
    }

    /// Resolve a send-prompt target (#133 idle slice): the session must EXIST, have NO live
    /// attributed process, and its PROJECT (cwd) must have no active session — so a resume
    /// never forks off shared history that a live session is still writing, and never
    /// collides with a live writer. A fresh scan is forced (never act on stale liveness).
    pub fn resolve_send(&self, sid: &str) -> Result<SendTarget, SendRefusal> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        // Liveness must be current — a session that went live one second ago must not be
        // resumed. Always rescan for a send (it is rare and consequential).
        st.procs_at = None;
        self.scan(&mut st, &|_| {});
        st.scanned_at = Some(Instant::now());
        resume_target(&st, sid)
    }

    /// Resolve a LIVE send target (#133 tmux slice, #s226 herdr): the session must be LIVE with a
    /// PROVEN link (§3.1 — never a cwd guess; injecting into the wrong pane runs your text in a
    /// different agent) that is in a tmux or herdr pane, in a project with no other live session
    /// — unless it is a herdr pane its process's record names (`pane_send_beside_siblings`) — and
    /// never a pane another agent may be reading (`pane_shared`). Always refresh
    /// processes: the send, a grant and a dialog read each pay a full probe for current evidence.
    pub fn resolve_pane_send(&self, sid: &str) -> Result<PaneTarget, SendRefusal> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.procs_at = None;
        self.scan(&mut st, &|_| {});
        st.scanned_at = Some(Instant::now());
        pane_target_in(&st, sid)
    }

    /// Resolve a LIVE send target by the name the person gave the session (#s819, `agent-monitor
    /// relay --to`): exactly one live Claude session whose process's verified record gives that
    /// name (`nameSource` not `derived`), then the same decision as [`Index::resolve_pane_send`],
    /// on one fresh scan.
    pub fn resolve_named_pane(&self, name: &str) -> Result<NamedTarget, NamedRefusal> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let given_up = probes_given_up();
        st.procs_at = None;
        self.scan(&mut st, &|_| {});
        st.scanned_at = Some(Instant::now());
        // A scan that went on without a probe may have missed the session or its process, so
        // a refusal from it is not the last word: the relay waits and asks again. What it did
        // find is still held to every pane rule, which refuses where a fact is missing.
        let cut = probes_given_up() != given_up;
        self.named_in(&st, name).map_err(|r| cut_refusal(r, cut))
    }

    fn named_in(&self, st: &State, name: &str) -> Result<NamedTarget, NamedRefusal> {
        let mut found = named_sessions(&st.procs, name);
        let (sid, named) = match found.len() {
            0 => return Err(NamedRefusal::NoneNamed),
            1 => found.remove(0),
            _ => {
                return Err(NamedRefusal::Several(
                    found
                        .iter()
                        .filter_map(|f| f.1.first())
                        .map(|p| p.0)
                        .collect(),
                ))
            }
        };
        let pane = pane_target_in(st, &sid).map_err(NamedRefusal::Pane)?;
        let (record_pid, sessions_dir) = record_for_pane(&named, pane.pid)?;
        Ok(NamedTarget {
            pane,
            transcript: st.rows[&sid].path.clone(),
            record_pid,
            sessions_dir,
        })
    }

    /// The `/api/sessions` body: a cached snapshot, re-scanned on a ~2 s floor (§8) so any
    /// number of open tabs cost one scan. `register` is called for every session the scan
    /// finds, so a click on any row can be served. Inside the floor, costs the pricing between
    /// reads has moved since are assembled in without a scan (#s1111).
    pub fn sessions_json(&self, register: impl Fn(&Path)) -> String {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st
            .scanned_at
            .is_some_and(|t| t.elapsed() < SCAN_FLOOR && !st.snapshot.is_empty())
        {
            if st.costs_moved {
                self.reassemble(&mut st);
            }
            return st.snapshot.clone();
        }
        self.scan(&mut st, &register);
        st.scanned_at = Some(Instant::now());
        st.snapshot.clone()
    }

    /// Search what was said in every session the list holds (#s1437, `GET /api/find`): those active in
    /// the last `words::WINDOW_DAYS` days, by the list's own activity, and none that the list
    /// draws no row for. `None` from an index that may write nothing under the cache root: it keeps no
    /// copies to search.
    pub fn find(&self, ask: &crate::words::Ask, register: impl Fn(&Path)) -> Option<Value> {
        if !self.writes {
            return None;
        }
        // The list as a page has it: scanned again when the last scan is older than the floor.
        self.sessions_json(register);
        let mut sessions: Vec<crate::words::Listed> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.conversations()
                .map(|(sid, row)| {
                    let key = st.group_key(sid, row);
                    crate::words::Listed {
                        sid: sid.clone(),
                        agent: row.agent,
                        path: row.path.clone(),
                        ts: row.activity(),
                        project: format!("{}\n{}", key.label, group_secondary(&key)).to_lowercase(),
                    }
                })
                .collect()
        };
        sessions.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| a.sid.cmp(&b.sid)));
        Some(self.words.find(&sessions, ask))
    }

    /// One scan cycle, counted (#s939): [`Index::scan_progress`] reads how far it has got, and the
    /// first scan (no snapshot yet) runs the heartbeat beside it, which ends with it.
    fn scan(&self, st: &mut State, register: &dyn Fn(&Path)) {
        let first = st.snapshot.is_empty();
        let _run = self.progress.begin();
        if !first {
            self.scan_counted(st, register);
            return;
        }
        std::thread::scope(|scope| {
            let (ended, beating) = std::sync::mpsc::channel::<()>();
            let (count, beat) = (&self.progress, &self.heartbeat);
            // Builder, not `scope.spawn`: at the thread ceiling it returns Err rather than panicking
            // under the state lock, and the scan goes on without its heartbeat.
            let _ = std::thread::Builder::new()
                .name("scan-heartbeat".into())
                .spawn_scoped(scope, move || heartbeat(count, beat, beating));
            // Dropped as the scan ends, on unwind too: the heartbeat stops, and the scope joins it
            // before the scan returns.
            let _ended = ended;
            self.scan_counted(st, register);
        });
    }

    /// The scan itself: incremental by mtime and length (§8) — a session whose tree did not
    /// move costs three `stat`s and nothing else.
    fn scan_counted(&self, st: &mut State, register: &dyn Fn(&Path)) {
        use std::sync::atomic::Ordering::SeqCst;
        // #s1423: a hide list that could not be read at the start is in force once it can be; so is
        // an older one whose move failed (#s1426).
        if st.ignored_unread {
            if let Ok(read) = self.read_hide_list(st) {
                st.take_hide_list(read);
            }
        }

        // Liveness refresh on its own slower clock (§5.1).
        if self.probes && st.procs_at.is_none_or(|t| t.elapsed() > PROC_REFRESH) {
            st.procs = scan_procs();
            st.procs_at = Some(Instant::now());
            // #s340: which desktop session started which, on the same clock.
            st.side_of = st
                .desktop
                .links(crate::desktop_sessions::store_root().as_deref());
        }

        // Discovery: every agent's machine-wide store (R1). Every store is listed first, so the
        // scan knows how many transcripts it has to go through (#s939); the order is the same.
        let mut listed = Vec::new();
        for a in adapters() {
            if !self.only.is_empty()
                && !self.only.contains(&a.agent())
                && !(a.agent() == Agent::CODEX && st.legacy_send_policy.native_active())
            {
                continue;
            }
            listed.push((*a, self.transcripts_of(*a)));
        }
        // #s1059: an agent read with nothing listed is said, so an empty store is never mistaken
        // for an agent the monitor does not read. A host that chose its stores reads only the agents
        // it chose a store for; the rest are not said.
        st.empty_agents = listed
            .iter()
            .filter(|(_, paths)| paths.is_empty())
            .map(|(a, _)| a.agent())
            .filter(|agent| {
                self.stores
                    .as_ref()
                    .is_none_or(|stores| stores.iter().any(|(chosen, _)| chosen == agent))
            })
            .collect();
        self.progress
            .total
            .store(listed.iter().map(|(_, paths)| paths.len()).sum(), SeqCst);
        let mut seen: Vec<String> = Vec::new();
        for (a, paths) in listed {
            for path in paths {
                let sid = stem_of(&path);
                seen.push(sid.clone());
                register(&path);
                let now_mtime = latest_tree_activity(&path);
                let now_len = std::fs::metadata(&path).map(|m| m.len()).ok();
                let row = st.rows.entry(sid).or_insert_with(|| {
                    let cwd = discover::project_path_for(a.agent(), &path);
                    Row {
                        path: path.clone(),
                        agent: a.agent(),
                        cwd: cwd.as_ref().map(|p| p.display().to_string()),
                        repo: cwd
                            .map(discover::repo_root_from)
                            .map(|p| p.display().to_string()),
                        title: String::new(),
                        tree_mtime: None,
                        transcript_len: None,
                        last_event: None,
                        first_event: None,
                        start_probed: false,
                        one_shot: false,
                        brief: None,
                        fork_from: None,
                        fork_probed: false,
                        launched_by: None,
                        spawned_by: None,
                        spawn_probed: false,
                        proved_pid: None,
                        app_wrote: false,
                        writer_read_at: None,
                        continued_in: None,
                        grew_at: None,
                        invalidated_growth: None,
                        counters: None,
                        title_mtime: None,
                        cost: None,
                    }
                });
                // A Codex rollout changes form under its row (#s383): compressed once it has gone
                // seven days untouched, decompressed again when its thread is resumed. The row
                // keeps its key (the stem is the same) and follows the file the store lists now.
                if row.path != path {
                    row.path = path.clone();
                }
                // The mtime is only the TRIGGER. Growth — and the activity clock — come
                // from the transcript's CONTENT: an attached idle client touches the file
                // without appending, and trusting mtime made three-week-old sessions read
                // "13m" and flip growing on housekeeping. The first sighting sets the
                // baseline without claiming growth — a monitor started over an idle
                // machine must not paint everything green. The transcript's length is part
                // of the trigger (#s136): Linux stamps mtimes from a coarse clock, so an
                // append in the same tick as the last scan leaves the mtime where it was.
                if row.tree_mtime != now_mtime || row.transcript_len != now_len {
                    let prev_event = row.last_event;
                    row.last_event = last_event_ts(&row.path, row.agent).or(row.last_event);
                    let now_secs = SystemTime::now()
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    row.continued_in = read_continuation(row.agent, &row.path, now_secs);
                    if !row.start_probed {
                        let entry = head_entry(&row.path);
                        let seen = !matches!(entry, HeadEntry::Unseen);
                        row.brief = match entry {
                            HeadEntry::OneShot(brief) => Some(brief),
                            _ => None,
                        };
                        row.one_shot = row.brief.is_some();
                        // Settled once a Claude head says how it was launched (#s653): a one-shot
                        // an agent's Bash starts opens with `derived-from`, which names no
                        // entrypoint, so a head caught before its first prompt is asked again at
                        // its next write rather than read as interactive for good. A head past
                        // the 64 KB read is as whole as it gets; another agent's settles at once.
                        row.start_probed = seen
                            || row.agent != Agent::CLAUDE
                            || now_len.is_some_and(|n| n >= 64 * 1024);
                        // The start AFTER the head is judged, so the file it reads holds at least
                        // what settled it (a prompt appended between the two reads would settle a
                        // head whose start was read before it); asked on each unsettled pass, and
                        // a failed read keeps a start already found.
                        row.first_event = first_event_ts(&row.path, row.agent).or(row.first_event);
                    }
                    // #142: which session this one was forked from, and (#s653) which one's
                    // tools started it, from the head with the start: a fork's origin is fixed
                    // when it is created, and Claude writes its `derived-from` before the first
                    // prompt, so the head that settles the start holds it. An edge the engine's
                    // argv gave (`note_forks_from_argv`) is kept where the head names none.
                    if !row.fork_probed {
                        row.fork_from =
                            discover::fork_origin(row.agent, &row.path).or(row.fork_from.take());
                        row.launched_by = if row.one_shot {
                            discover::launched_by(row.agent, &row.path)
                        } else {
                            None
                        };
                        row.fork_probed = row.start_probed;
                    }
                    match (prev_event, row.last_event) {
                        // The honest signal: the content clock advanced.
                        (Some(prev), Some(now_ev)) if now_ev > prev => {
                            row.grew_at = Some(Instant::now());
                        }
                        (Some(_), Some(_)) => {} // touched, nothing new said — NOT growth
                        // No content clock at all (a transcript format with no timestamps):
                        // fall back to the mtime diff rather than never showing growth.
                        (None, None) => {
                            let moved = row.tree_mtime.zip(now_mtime).is_some_and(|(p, n)| n > p)
                                || row.transcript_len.zip(now_len).is_some_and(|(p, n)| n > p);
                            if moved {
                                row.grew_at = Some(Instant::now());
                            }
                        }
                        _ => {} // the clock just appeared — a baseline, not growth
                    }
                }
                row.tree_mtime = now_mtime;
                row.transcript_len = now_len;
                // #373: started in another session's scratch? Asked once the cwd is known — the
                // block below may be what first learns it, so the probe also runs after it.
                if !row.spawn_probed {
                    if let Some(cwd) = row.cwd.as_deref() {
                        row.spawned_by = discover::scratch_owner(row.agent, Path::new(cwd));
                        row.spawn_probed = true;
                    }
                }
                // The card re-derives when the transcript moves (§4.1 under lazy) — a
                // bounded tail read, so mtime-triggered is affordable.
                let t_mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                if row.title.is_empty() || (t_mtime.is_some() && t_mtime != row.title_mtime) {
                    // The viewer's title carries an " · <agent>" suffix to keep browser
                    // tabs distinct; here the group and the agent chip already say it.
                    let full = claude_replay_html::display_title(row.agent, &path);
                    row.title = full
                        .strip_suffix(&format!(" · {}", row.agent.label()))
                        .unwrap_or(&full)
                        .to_string();
                    row.title_mtime = t_mtime;
                    if row.cwd.is_none() {
                        row.cwd = discover::project_path_for(row.agent, &path)
                            .map(|p| p.display().to_string());
                    }
                    if row.repo.is_none() {
                        row.repo = row
                            .cwd
                            .as_deref()
                            .map(PathBuf::from)
                            .map(discover::repo_root_from)
                            .map(|p| p.display().to_string());
                    }
                    if !row.spawn_probed {
                        if let Some(cwd) = row.cwd.as_deref() {
                            row.spawned_by = discover::scratch_owner(row.agent, Path::new(cwd));
                            row.spawn_probed = true;
                        }
                    }
                }
                // Counters from the VISITED entry's meta stream (§2: fold-free read, keyed
                // by the stream's mtime).
                let meta = admit::entry_dir(&self.cache_root, Presentation::Html, &stem_of(&path))
                    .join("meta.jsonl");
                if let Ok(m) = std::fs::metadata(&meta).and_then(|m| m.modified()) {
                    if row.counters.as_ref().map(|(at, _)| *at) != Some(m) {
                        if let Some(c) = fold_counters(meta.parent().unwrap_or(Path::new(""))) {
                            row.counters = Some((m, c));
                        }
                    }
                }
                self.progress.done.fetch_add(1, SeqCst);
            }
        }
        // Presence comes from the scan (§13): a deleted transcript's row vanishes.
        st.rows.retain(|sid, _| seen.contains(sid));

        // #s819: the cost pass persists its cursors under the cache root, so an index that may
        // not write there prices nothing. A read folds a small allowance (#s1111); what it leaves
        // is priced between reads.
        if self.writes {
            let scope = self.cost_scope();
            if cost_pass(st, &scope, self.pricing.read, Snapshots::Fitting) {
                self.price_on(st, scope);
            }
        }

        self.prove_by_growth(st);
        self.note_forks_from_argv(st);
        self.bank_started_by(st);
        // #s1437: a session that is gone, or that nobody used within the window, leaves no words.
        if self.writes {
            self.words
                .keep(&st.conversations().map(|(sid, _)| sid.as_str()).collect());
        }

        let mut facts = Vec::new();
        let mut snapshot = self.assemble(st, &mut facts);
        // Bank the per-session link the assemble pass resolved (#133) for the send
        // routes: pid (finished when None), tmux address, and proven-ness.
        st.send_links = facts
            .iter()
            .map(|f| {
                (
                    f.sid.clone(),
                    SendLink {
                        pid: f.pid,
                        pane: f.pane.clone(),
                        confirmed: f.confirmed,
                        named: f.named,
                    },
                )
            })
            .collect();
        // #s577: a live row the page offers no send says why, by the pane decision itself.
        annotate_send_blocks(&mut snapshot, st);
        // The agent-state pass (#194): derive busy/wait/idle from what this tick just
        // observed and dump transitions + the snapshot under `<cache_root>/state/`. An index that
        // may not write there (#s819) runs none of it.
        if self.writes {
            st.state_tracker.tick(&self.cache_root, &facts);
        }
        annotate_agent_state(&mut snapshot, &st.state_tracker);
        st.snapshot = snapshot.to_string();
        st.costs_moved = false;
    }

    /// What the cost pass reads besides the state (#s1111).
    fn cost_scope(&self) -> CostScope {
        CostScope {
            cache_root: self.cache_root.clone(),
            only: self.only.clone(),
            chosen_stores: self.stores.is_some(),
        }
    }

    /// Price on between reads what a read's cost pass left (#s1111): a thread of its own, at most
    /// one per index, that takes the state for a slice, leaves it free for a pause, and ends when a
    /// slice leaves nothing or the index has gone. A slice marks the costs moved, so the next read
    /// puts them in its answer, assembling it again inside the scan floor rather than scanning.
    fn price_on(&self, st: &mut State, scope: CostScope) {
        if st.pricing {
            return;
        }
        let state = std::sync::Arc::downgrade(&self.state);
        let Pricing { slice, pause, .. } = self.pricing;
        // Builder, not `spawn`: at the thread ceiling it returns Err rather than panicking under the
        // state lock, and the next read's pass, which leaves the same work, tries again.
        st.pricing = std::thread::Builder::new()
            .name("cost-pricing".into())
            .spawn(move || loop {
                std::thread::sleep(pause);
                let Some(state) = state.upgrade() else {
                    return;
                };
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                // A panic in a slice ends this thread but not the pricing: the next read that
                // leaves work starts it again. Caught here, under the lock, it poisons nothing.
                let left = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    cost_pass(&mut st, &scope, slice, Snapshots::Whole)
                }));
                st.costs_moved = true;
                if !matches!(left, Ok(true)) {
                    st.pricing = false;
                    return;
                }
            })
            .is_ok();
    }

    /// Bank the pairing that GROWTH proves (#146).
    ///
    /// Without a native registration, a no-id launch has no fd or argv naming its session, so the
    /// directory match alone cannot say WHICH session an agent is driving (#145). Growth can:
    /// a transcript advances only because its own agent wrote to it. So when a directory has
    /// exactly ONE growing session and exactly ONE agent process, the pairing is forced, and
    /// it is remembered rather than recomputed — the evidence appears while the user is
    /// working and would otherwise evaporate the moment they stop typing, taking the row back
    /// to "which of these N is it?".
    ///
    /// Deliberately strict: more than one grower, or more than one candidate process, proves
    /// nothing and banks nothing. The record is dropped as soon as the pid is gone or its cwd
    /// has moved, so a reused pid cannot inherit another session's identity.
    /// #269: a live fork's ENGINE names its parent — `--session-id <child> --fork-session
    /// --resume <parent.jsonl>`. Before Claude Code 2.1.329 nothing else did: the fork's
    /// transcript mentioned its parent only inside file-history snapshots of the parent's
    /// scratchpad (since then its `derived-from` names it, which the adapter's `fork_origin`
    /// reads, #s653). So while the engine lives, the process table is how an older Claude fork
    /// joins its #142 family, and the edge is kept once seen (a fork's origin is fixed at
    /// creation). Independent of `fork_probed`: the transcript probe keeps this edge where the
    /// head names no parent, and replaces it with the head's where it does.
    fn note_forks_from_argv(&self, st: &mut State) {
        let edges: Vec<(String, String)> = st
            .procs
            .iter()
            .filter_map(|p| fork_parent_from_argv(&p.argv))
            .collect();
        for (child, parent) in edges {
            if child == parent {
                continue;
            }
            if let Some(row) = st.rows.get_mut(&child) {
                if row.fork_from.is_none() {
                    row.fork_from = Some(parent);
                }
            }
        }
    }

    /// Bank which session started each running one-shot worker (#s53): the worker's process is
    /// found as the link finds it — paired by start time, or named by its `--resume` — and its
    /// inherited `CLAUDE_CODE_SESSION_ID` names the starter. Runs BEFORE `assemble`, so the first
    /// snapshot that shows a worker already shows it under its starter rather than moving it a tick
    /// later. Only a one-shot SESSION takes an edge: an interactive session someone started from an
    /// agent's Bash carries that agent's id too, and the owner's own sessions are never nested.
    /// Persisted only when an edge is new; an edge is fixed at creation, like a fork's origin.
    fn bank_started_by(&self, st: &mut State) {
        let paired = pair_one_shots(
            &st.procs,
            st.rows
                .iter()
                .filter(|(_, r)| r.one_shot)
                .filter_map(|(sid, r)| Some((sid.as_str(), r.cwd.as_deref()?, r.first_event?))),
        );
        let named = st
            .procs
            .iter()
            .filter(|p| one_shot(p))
            .filter_map(|p| match p.session_ref() {
                Some(SessionRef::Exact(sid)) => Some((sid, p.pid)),
                _ => None,
            });
        let found: Vec<(String, u32)> = paired
            .into_iter()
            .map(|(sid, pair)| (sid, pair.pid))
            .chain(named)
            .collect();
        let mut fresh = false;
        for (sid, pid) in found {
            let Some(parent) = st
                .procs
                .iter()
                .find(|p| p.pid == pid)
                .and_then(|p| p.parent_session.clone())
            else {
                continue;
            };
            let one_shot = st.rows.get(&sid).is_some_and(|r| r.one_shot);
            if parent != sid && one_shot && !st.started_by_edges.contains_key(&sid) {
                st.started_by_edges.insert(sid, parent);
                fresh = true;
            }
        }
        if fresh {
            // Bounded by the store: a worker whose transcript is gone takes its edge with it.
            let rows = &st.rows;
            st.started_by_edges.retain(|sid, _| rows.contains_key(sid));
            // #s819: an index that may not write under the root keeps its edges in memory.
            if self.writes {
                write_started_by(&self.cache_root.join(STARTED_BY_FILE), &st.started_by_edges);
            }
        }
    }

    fn prove_by_growth(&self, st: &mut State) {
        note_app_sessions(st);
        // A verified parked record still names the old session. Resolve its continuation before
        // native precedence, growth fences and pane routing consume that identity. Re-derive
        // from the recorded source even when process probing is cached; nothing is persisted.
        st.moves = Moves::of(&st.rows);
        let moves = &st.moves;
        for p in &mut st.procs {
            p.native_session = p
                .native_session
                .recorded_session()
                .map(|session| Identity::Verified(session.to_string()))
                .unwrap_or_default();
            let Some(session) = p.parked.as_ref().map(|parked| parked.session.clone()) else {
                continue;
            };
            if p.native_session.session() == Some(session.as_str())
                && serves(p, Agent::CLAUDE)
                && !is_helper(&p.argv)
                && !one_shot(p)
                && p.tty.is_some()
            {
                if let Some(target) = moves
                    .chain(p, &session)
                    .last()
                    .filter(|target| **target != session)
                {
                    p.native_session = Identity::Continued {
                        source: session.clone(),
                        session: (*target).to_string(),
                    };
                    // The prior snapshot may still credit this PID to the old row. Retire that
                    // hint immediately, so it cannot make the continued row's project busy.
                    if st
                        .send_links
                        .get(&session)
                        .is_some_and(|link| link.pid == Some(p.pid))
                    {
                        st.send_links.remove(&session);
                    }
                }
            }
        }
        let moved: HashSet<String> = st.moves.0.keys().cloned().collect();
        // Native evidence retires the observed growth from legacy attribution, whether it
        // owns that write or contradicts a guess. After identity disappears or its owner exits,
        // only new transcript advancement can supply legacy proof again.
        let table = ProcTable::new(&st.procs);
        for (sid, row) in &mut st.rows {
            if moved.contains(sid) {
                row.proved_pid = None;
                row.invalidated_growth = row.grew_at;
            }
            let native_owner = row.agent == Agent::CLAUDE && table.recorded(sid);
            if native_owner {
                row.proved_pid = None;
            }
            // Pending growth has the same lifetime as a banked proof. Even when ambiguity
            // prevented a proof, an incompatible native sighting refutes using that old write
            // on a later Missing scan. An unknown cwd cannot rule out this project.
            let native_observation = row.grew_at.is_some()
                && row.agent == Agent::CLAUDE
                && (native_owner
                    || row.cwd.as_deref().is_some_and(|cwd| {
                        table.verified.iter().any(|p| {
                            p.cwd.as_deref().is_none_or(|actual| actual == cwd)
                                && !p.native_session.permits(sid)
                        })
                    }));
            // Exact native ownership supplies its own link. Its observed write must not
            // become legacy proof for a different process after the native owner exits.
            if native_observation {
                row.invalidated_growth = row.grew_at;
            }
            if let Some((pid, cwd)) = &row.proved_pid {
                let still = table.by_pid.get(pid).is_some_and(|p| {
                    p.cwd.as_deref() == Some(cwd.as_str()) && p.native_session.permits(sid)
                });
                if !still {
                    row.proved_pid = None;
                    row.invalidated_growth = row.grew_at;
                }
            }
        }
        // A verified record counts as an explicit owner here (`Proc::session_ref`), so growth
        // cannot borrow its process.
        let owners = explicit_process_owners(&st.procs, &st.rows);
        let known_sids: Vec<String> = st.rows.keys().cloned().collect();
        let prefix_unique = |pf: &str| known_sids.iter().filter(|s| s.starts_with(pf)).count() == 1;
        st.growth_conflicts.retain(|(pid, sid), (cwd, observed)| {
            table
                .by_pid
                .get(pid)
                .is_some_and(|p| p.cwd.as_ref() == Some(cwd))
                && st
                    .rows
                    .get(sid)
                    .is_some_and(|row| row.grew_at.is_none_or(|grew| grew <= *observed))
        });
        let shared_cwds = unclassified_agent_cwds(&st.procs);
        // Each lingering write, and whether it may still prove a link: one set aside above (its
        // proof's process went, or a record contradicted it) only fences.
        type Write = (String, bool);
        let mut growers: HashMap<(Option<Agent>, String), Vec<Write>> = HashMap::new();
        for (sid, row) in &st.rows {
            if moved.contains(sid) {
                continue;
            }
            // #s89: a ONE-SHOT session is written by its own `claude -p`, which is never a
            // candidate below, so its growth says nothing about the interactive process sharing
            // its directory. Counted as a grower it was the lone one while the person's session sat
            // idle (the daily review's run beside replay-HD), the lone candidate was that person's
            // process, and the banked proof linked the finished worker to their pane for good. A
            // one-shot is paired by TIME (`pair_one_shots`).
            // #s1296: nor does the growth of a session the agent's desktop app writes: the app wrote it, so
            // the CLI's process in its folder didn't.
            if row.one_shot || row.app_wrote {
                continue;
            }
            if let Some(t) = row.grew_at.filter(|t| t.elapsed() < GROW_LINGER) {
                if let Some(cwd) = row.cwd.as_deref() {
                    growers
                        .entry((
                            matching_scope(row.agent, cwd, &shared_cwds).0,
                            cwd.to_string(),
                        ))
                        .or_default()
                        .push((sid.clone(), row.invalidated_growth != Some(t)));
                }
            }
        }
        for ((_, cwd), writes) in growers {
            // A same-PID /clear or /resume can leave argv naming the OLD session. Do not
            // guess that the sole candidate changed owners, but do not let that stale name
            // authorize a send either. Fence all contradictory explicit owners, including a
            // retained growth proof, through the common facts/send-link boundary below.
            // The fence is recorded whatever the process's record says (#s258), against the
            // session its argv names too: a later scan whose record cannot be read (a `ps` over
            // its bound, a file caught mid-write twice) falls back to that argv, and must find
            // the doubt there. The session the record itself names is not fenced: the record
            // says the process runs it now, and the other session's write was set aside above.
            // A fence on a session the record names later gives way to it (`assemble`).
            if let [(grower, _)] = writes.as_slice() {
                let agent = st.rows[grower].agent;
                if let [p] = growth_candidates(&st.procs, agent, &cwd).as_slice() {
                    let by_argv = p
                        .argv_session_ref()
                        .and_then(|r| resolve_session_ref(r, &st.rows));
                    let observed = st.rows[grower].grew_at.expect("grower has an observation");
                    let recorded = p.native_session.session();
                    let ids = owners.get(&p.pid).into_iter().flatten().chain(by_argv);
                    for sid in ids.filter(|sid| *sid != grower && Some(sid.as_str()) != recorded) {
                        st.growth_conflicts
                            .insert((p.pid, sid.clone()), (cwd.clone(), observed));
                    }
                }
            }
            let usable: Vec<&String> = writes
                .iter()
                .filter(|(_, usable)| *usable)
                .map(|(sid, _)| sid)
                .collect();
            let [grower] = usable.as_slice() else {
                continue; // several sessions sharing candidate processes prove nothing
            };
            let grower = (*grower).clone();
            let agent = st.rows[&grower].agent;
            // Keep the existing ownership filter for proof creation: an explicitly owned
            // sibling does not make the remaining unnamed process ambiguous. The writes this
            // proves come after any contradicting record was read: a row whose cwd holds a
            // process whose record names another session had its growth set aside above.
            let mut cands = growth_candidates(&st.procs, agent, &cwd)
                .into_iter()
                .filter(|p| {
                    (p.session_ref().is_none() || process_names_session(p, &grower, &prefix_unique))
                        && owners
                            .get(&p.pid)
                            .is_none_or(|ids| ids.iter().all(|sid| *sid == grower))
                });
            let (Some(p), None) = (cands.next(), cands.next()) else {
                continue;
            };
            if !p.native_session.permits(&grower) {
                continue;
            }
            let pid = p.pid;
            // #s89: a process writes ONE session at a time, so a fresh proof takes its pid from
            // any other session's older proof (a `/resume` or `/clear` moves it on). Two rows
            // banked on one pid read as two live sessions in one pane.
            for (other, row) in st.rows.iter_mut() {
                if *other != grower
                    && row
                        .proved_pid
                        .as_ref()
                        .is_some_and(|(q, c)| *q == pid && c == &cwd)
                {
                    row.proved_pid = None;
                    row.invalidated_growth = row.grew_at;
                }
            }
            if let Some(row) = st.rows.get_mut(&grower) {
                row.proved_pid = Some((pid, cwd.clone()));
            }
        }
    }

    /// Rows → grouped JSON. Grouping is per agent KIND (§4.2): workspace-anchored agents by
    /// project, desktop agents under the agent itself.
    fn assemble(&self, st: &State, facts: &mut Vec<crate::state::RowFacts>) -> Value {
        #[derive(Default)]
        struct Group {
            kind: &'static str,
            /// The group map's key AND its hide key (#113): `p:<cwd>` / `a:<label>`.
            key: String,
            label: String,
            secondary: String,
            rows: Vec<Value>,
            cost: Option<crate::cost::CostSummary>,
            latest: u64,
            growing: usize,
            idle: usize,
            /// Any session in this group whose live agent is in a controllable terminal —
            /// the group-level badge (owner request).
            has_term: bool,
        }
        let now = SystemTime::now();
        // #133 tmux slice: the live grants, loaded ONCE for this snapshot. A row is marked
        // `consented` by matching its own `(sock, pane, sid, pid)` against these — the same
        // quadruple the send re-checks — so the badge never claims consent a send would then
        // refuse (e.g. after a restart mints a new pid).
        let grants = self.consent().active_grants();
        // #s234: a grant that follows a herdr restore (same session, pane and server, the new
        // process naming the session itself) covers the row too, as the send would find.
        let consented = |sock: Option<&str>, pane: &str, sid: &str, pid: u32, follows: bool| {
            crate::consent::covers(&grants, sock, pane, sid, pid, follows)
        };
        // #133 constraint 2 (UI hint): a row whose project has ANOTHER live session offers no
        // send affordance — the resume path would refuse it (ProjectHasActiveSession) and the
        // inject path is now suppressed the same way. Precompute the live sids per cwd (from the
        // prior scan's links — a ~2 s-stale hint; the route re-checks liveness on a fresh scan).
        // #s59: siblings of the same AGENT only — a live Codex session cannot be writing a Claude
        // session's history nor driving its pane, so it withholds nothing from it.
        let mut live_sids_by_cwd: HashMap<(Agent, &str), Vec<&str>> = HashMap::new();
        for (osid, l) in &st.send_links {
            if l.pid.is_some() {
                if let Some(r) = st.rows.get(osid) {
                    if let Some(c) = r.cwd.as_deref() {
                        live_sids_by_cwd
                            .entry((r.agent, c))
                            .or_default()
                            .push(osid.as_str());
                    }
                }
            }
        }
        let proj_has_other_live = |sid: &str, agent: Agent, cwd: Option<&str>| -> bool {
            cwd.and_then(|c| live_sids_by_cwd.get(&(agent, c)))
                .is_some_and(|v| v.iter().any(|s| *s != sid && st.started_by(s) != Some(sid)))
        };
        // #142: every session's FAMILY root — follow `fork_from` until a session that is not
        // itself a fork. A fork's transcript is 82–99% a replay of its origin's, so the rail
        // shows one row per family rather than a dozen near-identical ones.
        //
        // Guarded against the two ways the chain can fail to reach a root: a dangling edge
        // (the origin is not in the store — pruned, or a different agent) and a cycle, which
        // the data should never contain but which would hang the scan. Either way the session
        // becomes its own root, which is exactly the "unknown provenance" answer.
        let family_root = |sid: &str| -> String {
            let mut cur = sid;
            for _ in 0..64 {
                match st.rows.get(cur).and_then(|r| r.fork_from.as_deref()) {
                    Some(next) if st.rows.contains_key(next) && next != cur => cur = next,
                    _ => break,
                }
            }
            cur.to_string()
        };
        // Each agent's NEWEST session in a cwd may claim its process heuristically. Another
        // agent's newer transcript cannot drive that process (#s250), just as `serves` filters
        // the candidates by agent. `siblings` counts that agent's sessions in the cwd: the doubt
        // (#145). One session in the directory means the heuristic has nothing to get wrong;
        // several means the claim is a pick among them.
        //
        // #s50: a one-shot worker is paired with the session it created FIRST, and a paired
        // session is not the directory's to pick — so it is neither the newest nor a sibling, and
        // a coordinator keeps its own process however recently its workers wrote.
        //
        // #s1296: nor is a session the agent's desktop app wrote, for the same reason: the app's own
        // processes run it, and the CLI's process in its folder is left to the CLI's session.
        let paired = pair_one_shots(
            &st.procs,
            st.rows
                .iter()
                .filter(|(_, r)| r.one_shot)
                .filter_map(|(sid, r)| Some((sid.as_str(), r.cwd.as_deref()?, r.first_event?))),
        );
        let moves = &st.moves;
        let table = ProcTable::new(&st.procs);
        // #s1282: the agents whose desktop app runs, whose processes serve all its sessions: how its
        // program's path ends, and when the first of its processes started, where that is known.
        let running_apps: HashMap<Agent, (&str, Option<u64>)> = st
            .rows
            .values()
            .map(|row| row.agent)
            .collect::<HashSet<_>>()
            .into_iter()
            .filter_map(|agent| {
                let app = claude_replay_core::adapter(agent).desktop_app()?;
                let started: Vec<Option<u64>> = st
                    .procs
                    .iter()
                    .filter(|p| p.runs(app))
                    .map(|p| p.started)
                    .collect();
                let first = started.iter().flatten().min().copied();
                (!started.is_empty()).then_some((agent, (app, first)))
            })
            .collect();
        let unresolved_cwds = unresolved_registry_cwds(&st.procs, &st.send_links);
        // Growth proofs have the same priority here as in link resolution. A newer idle
        // transcript must not reclaim their process through the directory heuristic.
        let mut proved_links: HashMap<&str, AgentLink> = st
            .rows
            .iter()
            .filter_map(|(sid, row)| {
                if moves.0.contains_key(sid.as_str()) {
                    return None;
                }
                let (pid, cwd) = row.proved_pid.as_ref()?;
                let p = table.by_pid.get(pid).copied().filter(|p| {
                    p.cwd.as_deref() == Some(cwd.as_str()) && p.native_session.permits(sid)
                })?;
                Some((
                    sid.as_str(),
                    AgentLink {
                        pid: p.pid,
                        confirmed: true,
                        named: names_exactly(&p.argv, sid),
                        terminal: Terminal::of(p),
                    },
                ))
            })
            .collect();
        // Exact argv/open-transcript links already own a process; they cannot claim an
        // unnamed sibling just because their transcript was touched later (#s250). Resolve
        // them once and keep them out of the directory heuristic's recency and ambiguity.
        let sids: Vec<&str> = st.rows.keys().map(String::as_str).collect();
        let prefix_unique = |pf: &str| sids.iter().filter(|s| s.starts_with(pf)).count() == 1;
        let mut explicit_links: HashMap<&str, AgentLink> = st
            .rows
            .iter()
            .filter_map(|(sid, row)| {
                link_in(
                    &table,
                    sid,
                    row.agent,
                    &row.path,
                    row.cwd.as_deref(),
                    DirectoryMatch::Disabled,
                    &prefix_unique,
                )
                .map(|l| (sid.as_str(), l))
            })
            .collect();
        // Reserve every explicitly owned PID, including an additional process naming the
        // same session. Reserving only the selected session link would leave another owner
        // available for an unrelated history to claim.
        let claimed_pids: HashSet<u32> = explicit_process_owners(&st.procs, &st.rows)
            .into_keys()
            .chain(proved_links.values().map(|link| link.pid))
            .collect();
        let shared_cwds = unclassified_agent_cwds(&st.procs);
        let mut newest_by_cwd: HashMap<Scope, (&str, SystemTime)> = HashMap::new();
        let mut siblings: HashMap<Scope, usize> = HashMap::new();
        let mut unowned: Vec<(&str, &Row)> = Vec::new();
        for (sid, row) in &st.rows {
            if row.app_wrote
                || paired.contains_key(sid.as_str())
                || explicit_links.contains_key(sid.as_str())
                || proved_links.contains_key(sid.as_str())
                || moves.0.contains_key(sid.as_str())
            {
                continue;
            }
            unowned.push((sid, row));
            if let Some(cwd) = row.cwd.as_deref() {
                *siblings
                    .entry(matching_scope(row.agent, cwd, &shared_cwds))
                    .or_insert(0) += 1;
                if let Some(m) = row.tree_mtime {
                    let e = newest_by_cwd
                        .entry(matching_scope(row.agent, cwd, &shared_cwds))
                        .or_insert((sid, m));
                    if m > e.1 {
                        *e = (sid, m);
                    }
                }
            }
        }
        let beside = beside_the_newest(
            &st.procs,
            &claimed_pids,
            &shared_cwds,
            unowned,
            &newest_by_cwd,
        );
        let mut groups: HashMap<String, Group> = HashMap::new();
        for (sid, row) in &st.rows {
            let group = st.group_key(sid, row);
            let secondary = group_secondary(&group);
            let discover::SessionKey {
                key,
                kind: key_kind,
                label,
                ..
            } = group;
            let kind = match key_kind {
                discover::SessionKeyKind::Project => "project",
                discover::SessionKeyKind::Agent => "agent",
            };

            // The process link now resolves for EVERY row (#112): growing rows need it as
            // the prerequisite for the controllable-terminal fact, idle rows for the
            // alive/finished split it always drove.
            let heuristic_ok = row
                .cwd
                .as_deref()
                .and_then(|c| newest_by_cwd.get(&matching_scope(row.agent, c, &shared_cwds)))
                .is_some_and(|(newest, _)| *newest == sid.as_str());
            // A pairing that growth proved (#146) outranks the directory heuristic — it is
            // evidence about THIS session, not a pick among the directory's sessions.
            // A current verified record (#s258) outranks retained growth and recency guesses:
            // the explicit link `link()` found through it goes first.
            let registry_owned = row.agent == Agent::CLAUDE && table.recorded(sid);
            let mut link = registry_owned
                .then(|| explicit_links.remove(sid.as_str()))
                .flatten()
                .or_else(|| proved_links.remove(sid.as_str()))
                .or_else(|| {
                    let pair = paired.get(sid.as_str())?;
                    table.by_pid.get(&pair.pid).map(|p| AgentLink {
                        pid: p.pid,
                        confirmed: pair.evidence.confirmed(),
                        named: names_exactly(&p.argv, sid),
                        terminal: Terminal::Detached,
                    })
                })
                .or_else(|| explicit_links.remove(sid.as_str()))
                .or_else(|| {
                    if !heuristic_ok {
                        return None;
                    }
                    link_in(
                        &table,
                        sid,
                        row.agent,
                        &row.path,
                        row.cwd.as_deref(),
                        DirectoryMatch::Unclaimed(&claimed_pids),
                        &prefix_unique,
                    )
                });
            if let Some(link) = &mut link {
                // A fence set while the process had no usable record gives way once its record
                // names this session: the record says which session it runs now.
                if st.growth_conflicts.contains_key(&(link.pid, sid.clone()))
                    && !table.records(link.pid, sid)
                {
                    link.confirmed = false;
                    link.named = false;
                }
            }
            // #s294: a session whose conversation went on elsewhere and that no process still
            // runs is finished, whatever housekeeping its tail shows. One a process still names
            // (a later `claude --resume <it>`) is that process's, and reads as any other.
            let moved_to = moved_on(&st.rows, sid).filter(|_| link.is_none());
            let moved_away = moved_to.is_some();
            let mtime_secs = row.activity();
            // #s1282: a session that last wrote before the app started is run by no process of that
            // app's: the one that ran it is gone, and nothing shows that a reopened app takes a session
            // up again before the person writes.
            let app_runs = !moved_away
                && running_apps.get(&row.agent).is_some_and(|(app, started)| {
                    started.is_none_or(|started| mtime_secs >= started)
                        && link
                            .as_ref()
                            .and_then(|l| table.by_pid.get(&l.pid))
                            .is_none_or(|p| p.runs(app))
                });
            let wrote_lately = row.grew_at.is_some_and(|t| t.elapsed() < GROW_LINGER);
            let grew_lately = wrote_lately
                || (row
                    .tree_mtime
                    .and_then(|m| now.duration_since(m).ok())
                    .is_some_and(|d| d < INFLIGHT_WINDOW)
                    && inflight_tool_in_tail(row.agent, &row.path)
                    // #s1282: such a call says nothing where nobody can tell whose session it is.
                    && !(app_runs
                        && claude_replay_core::adapter(row.agent).written_by(&row.path)
                            == claude_replay_core::SessionWriter::NotSaid));
            let growing = !moved_away && grew_lately;
            let (state, conf) = if growing {
                ("growing", "")
            } else {
                match &link {
                    Some(l) if l.confirmed => ("idle", "confirmed"),
                    Some(_) => ("idle", "unconfirmed"),
                    None => ("finished", ""),
                }
            };
            // #145: how many sessions the heuristic was choosing BETWEEN. Launching without a
            // session id is the common case (measured: 5 of 8 live agents carry no uuid in
            // argv), and `claude --resume` then offers a PICKER — so the agent may be driving
            // any session in the directory, not the newest. Nothing on disk records which:
            // the process holds no fd to its transcript (measured: 0 `.jsonl` fds across every
            // live agent), and start-time does not separate them either (measured: in the one
            // ambiguous directory here, BOTH sessions have activity after the process began).
            // So the count is the honest statement — the size of the doubt, not a guess.
            let ambiguity = match link.as_ref().filter(|l| !l.confirmed) {
                Some(_) if paired.contains_key(sid.as_str()) => paired
                    .get(sid.as_str())
                    .map_or(1, |pair| pair.evidence.ambiguity()),
                Some(_) => row
                    .cwd
                    .as_deref()
                    .and_then(|c| {
                        siblings
                            .get(&matching_scope(row.agent, c, &shared_cwds))
                            .copied()
                    })
                    .unwrap_or(1),
                None => 1,
            };

            let visited = row.counters.is_some();
            // The agent-state pass consumes exactly what this loop already resolved
            // (#194) — growth, the process link, the activity clock — plus identity.
            let now_secs = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            facts.push(crate::state::RowFacts {
                sid: sid.clone(),
                agent: row.agent,
                path: row.path.clone(),
                cwd: row.cwd.clone(),
                title: row.title.clone(),
                growing,
                quiet_secs: now_secs.saturating_sub(mtime_secs),
                pid: link.as_ref().map(|l| l.pid),
                term: link
                    .as_ref()
                    .and_then(|l| l.terminal.target().map(str::to_string)),
                pane: link.as_ref().and_then(|l| l.terminal.pane_addr()),
                confirmed: link.as_ref().map(|l| l.confirmed).unwrap_or(false),
                named: link.as_ref().is_some_and(|l| l.named),
                parked: link.as_ref().is_some_and(|l| pid_parked(&st.procs, l.pid)),
                tree_mtime: row.tree_mtime,
                app_runs,
                process_beside: link.is_none() && beside.contains(sid.as_str()),
                wrote_lately: !moved_away && wrote_lately,
            });
            // #113: a row is hidden if its OWN key is on the list, or its whole group is.
            let row_key = format!("s:{sid}");
            let hidden = st.ignored.contains(&row_key) || st.ignored.contains(&key);
            let mut j = json!({
                "id": sid,
                "name": row.title,
                "agent": row.agent.label(),
                "state": state,
                "conf": conf,
                "visited": visited,
                "activityTs": mtime_secs,
                "activity": human_age(
                    (mtime_secs > 0)
                        .then(|| SystemTime::UNIX_EPOCH + Duration::from_secs(mtime_secs)),
                    now,
                ),
                "ignoreKey": row_key,
                "hidden": hidden,
            });
            if let Some(start) = row.first_event {
                j["startTs"] = json!(start);
            }
            // #s294: the conversation went on in another session; this one is finished.
            if let Some(next) = moved_to {
                j["continuedIn"] = json!(next);
            }
            if ambiguity > 1 {
                j["ambig"] = json!(ambiguity);
            }
            // #142: the family this session belongs to. Emitted on EVERY row (a session with
            // no forks is a family of one) so the client groups by one rule, not two.
            let root = family_root(sid);
            j["family"] = json!(root);
            if root != *sid {
                j["isFork"] = json!(true);
            }
            // #s340: a desktop side session whose starter is a row here and not of its own fork
            // family (a forked side question already draws under its family, once).
            if let Some(starter) = st.side_of.get(sid).filter(|starter| {
                st.rows.contains_key(starter.as_str())
                    && family_root(starter.as_str()) != family_root(sid)
            }) {
                j["sideOf"] = json!(starter);
            }
            // #s53: a headless worker this index knows the starter of — the shell lists it in that
            // session's Agents pane instead of the session list.
            if let Some(parent) = st.started_by(sid) {
                j["startedBy"] = json!(parent);
                if let Some(brief) = row.brief.as_deref().filter(|b| !b.is_empty()) {
                    j["brief"] = json!(brief);
                }
            }
            // Another live session prevents background resume. A herdr pane its process's record
            // names can still be injectable below; the shared composer prioritizes that.
            let proj_active = proj_has_other_live(sid, row.agent, row.cwd.as_deref())
                || (row.agent == Agent::CLAUDE
                    && row
                        .cwd
                        .as_deref()
                        .is_some_and(|c| unresolved_cwds.contains(c)));
            if proj_active {
                j["projActive"] = json!(true);
            }
            if let Some(l) = &link {
                j["pid"] = json!(l.pid);
                if table.records(l.pid, sid) {
                    j["pidSource"] = json!("claude-registry");
                }
                j["term"] = json!(l.terminal.kind());
                if let Terminal::Tmux {
                    sock: Some(sock), ..
                } = &l.terminal
                {
                    j["sock"] = json!(sock);
                }
                // #s226: a herdr pane's named session, which attaching names (`herdr --session
                // <name>`); none for the default server.
                if let Terminal::Herdr { socket, .. } = &l.terminal {
                    if let Some(name) = herdr_session(socket.as_deref()) {
                        j["herdrSession"] = json!(name);
                    }
                }
                if let Some(t) = l.terminal.target() {
                    // The controllable target (#112): a tmux or herdr pane, or a screen name.
                    j["target"] = json!(t);
                }
                // #133 tmux slice: this row can be INJECTED into iff the link is PROVEN
                // (§3.1 — never a cwd guess), it is in tmux, the agent has a driven shape
                // (claude/codex), AND its project has no other live session or it is a herdr
                // pane its process's record names (`pane_send_beside_siblings`). The
                // rail offers the terminal-send affordance only on these rows; `consented` says
                // whether a standing grant already covers this exact pane/pid (send now) or one
                // is needed first.
                let driven = matches!(row.agent, Agent::CLAUDE | Agent::CODEX);
                // #s226: herdr proves the pane's session for Claude only (`HerdrClaudeOnly`).
                let pane = l.terminal.pane_addr().filter(|addr| {
                    !matches!(addr, PaneAddr::Herdr { .. }) || row.agent == Agent::CLAUDE
                });
                // A pane another agent may be reading is never offered (`pane_shared`).
                if let Some(addr) = pane.filter(|addr| {
                    l.confirmed
                        && driven
                        && !pane_shared(&st.procs, l.pid, addr)
                        // #s335, #s877: nor a pane whose agent is suspended or backgrounded;
                        // #s337: nor a tmux pane whose agent is on another terminal than the
                        // pane's.
                        && pane_process_refusal(&st.procs, l.pid, addr).is_none()
                        // #s294: nor a pane showing the background-session view.
                        && !pid_parked(&st.procs, l.pid)
                        && (!proj_active || pane_send_beside_siblings(&st.procs, l.pid, sid, addr))
                }) {
                    j["injectable"] = json!(true);
                    // #s237: images reach a Claude session in a herdr pane only, pasted as
                    // its path (`control::herdr_send`); a tmux pane has no measured way.
                    if matches!(addr, PaneAddr::Herdr { .. }) {
                        j["sendsImages"] = json!(true);
                    }
                    j["consented"] = json!(consented(
                        addr.consent_sock().as_deref(),
                        addr.pane(),
                        sid,
                        l.pid,
                        addr.grant_follows(l.named)
                    ));
                }
            }
            if let Some((_, c)) = &row.counters {
                j["turns"] = json!(c.turns);
                j["tools"] = json!(c.tools);
                j["subs"] = json!(c.subs);
                j["child"] = json!(c.child_running);
            }
            // Cost from the LEDGER (§14), not the visit-gated meta stream: the row's own
            // transcript plus every sub-agent rollout banked on it. `costPartial` survives every
            // aggregation level: with a known subtotal it means `≥`; without one it means the
            // whole token-bearing mix is explicitly `unpriced`. `costOwn` is deliberately
            // separate from the total: the shells may split a complete roll-up only when the root
            // itself has priced usage, never by manufacturing `$0.00` from total == children.
            let sub = st.sub_costs.get(sid).copied();
            let total_cost = merge_cost(row.cost, sub);
            if let Some(total) = total_cost {
                if let Some(known) = total.known_usd {
                    j["cost"] = json!(known);
                }
                if total.partial {
                    j["costPartial"] = json!(true);
                }
                if let Some(own) = row.cost.and_then(|summary| summary.known_usd) {
                    j["costOwn"] = json!(own);
                }
                if let Some(sub) = sub {
                    if let Some(known) = sub.known_usd {
                        j["costSubs"] = json!(known);
                    }
                    if sub.partial {
                        j["costSubsPartial"] = json!(true);
                    }
                }
            }

            let g = groups.entry(key.clone()).or_insert_with(|| Group {
                kind,
                key,
                label,
                secondary,
                ..Default::default()
            });
            g.cost = merge_cost(g.cost, total_cost);
            g.latest = g.latest.max(mtime_secs);
            g.growing += usize::from(state == "growing");
            g.idle += usize::from(state == "idle");
            g.has_term |= link.as_ref().is_some_and(|l| l.terminal.target().is_some());
            g.rows.push(j);
        }

        let mut gs: Vec<Group> = groups.into_values().collect();
        // ORDER MUST BE A PURE FUNCTION OF THE DATA — the collections come out of HashMaps,
        // so every comparison bottoms out in a stable unique key — and it must be CALM.
        // State-first ordering was rejected by the owner (2026-08-08): growing flaps with
        // an agent's bursty write cadence, and an absolute growing-first rule turns that
        // flap into rows hopping. Instead, TWO BUCKETS on one line (`ACTIVE_WINDOW`):
        // active items are all tied and sort by NAME; stale items sort by recency, which
        // is stable because their mtimes are frozen. State still paints the dot and the
        // tint — it just no longer drives position.
        // This is the tree by project's order alone. The page's one list by activity goes by
        // the age each row prints, whatever it is, and by name only between equal ages (the
        // owner, 2027-01-01, agent-monitor-app#s495; `flatFamilies` in session-list.js).
        let now_secs = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let active = |ts: u64| now_secs.saturating_sub(ts) < ACTIVE_WINDOW.as_secs();
        gs.sort_by(|a, b| {
            // Active bucket first; recency compares only between two STALE items (an
            // active pair passes 0 == 0 through to the name), name asc, secondary asc.
            (
                active(b.latest),
                if active(a.latest) && active(b.latest) {
                    0
                } else {
                    b.latest
                },
                a.label.to_lowercase(),
                &a.secondary,
            )
                .cmp(&(
                    active(a.latest),
                    if active(a.latest) && active(b.latest) {
                        0
                    } else {
                        a.latest
                    },
                    b.label.to_lowercase(),
                    &b.secondary,
                ))
        });
        for g in &mut gs {
            g.rows.sort_by(|a, b| {
                let (ta, tb) = (
                    a["activityTs"].as_u64().unwrap_or(0),
                    b["activityTs"].as_u64().unwrap_or(0),
                );
                let name = |r: &Value| r["name"].as_str().unwrap_or("").to_lowercase();
                let both_active = active(ta) && active(tb);
                (
                    active(tb),
                    if both_active { 0 } else { tb },
                    name(a),
                    a["id"].as_str(),
                )
                    .cmp(&(
                        active(ta),
                        if both_active { 0 } else { ta },
                        name(b),
                        b["id"].as_str(),
                    ))
            });
        }
        // #113: a session is hidden by its own key OR its group's — count once for the
        // "Hidden (N)" reveal, and mark each group so the client can grey a whole hidden group.
        let mut hidden_count = 0usize;
        let out: Vec<Value> = gs
            .into_iter()
            .map(|g| {
                let cost_label = g.cost.map(|summary| match summary.known_usd {
                    Some(known) if summary.partial => format!("≥${known:.2}"),
                    Some(known) => format!("~${known:.2}"),
                    None => "unpriced".to_string(),
                });
                let meta = cost_label.as_ref().map_or_else(
                    || g.rows.len().to_string(),
                    |c| format!("{c} · {}", g.rows.len()),
                );
                let total = g.rows.len();
                hidden_count += g
                    .rows
                    .iter()
                    .filter(|r| r["hidden"].as_bool().unwrap_or(false))
                    .count();
                let group_hidden = st.ignored.contains(&g.key);
                let mut out = json!({
                    "kind": g.kind,
                    "label": g.label,
                    "secondary": g.secondary,
                    "metaLine": meta,
                    "hasTerm": g.has_term,
                    "growing": g.growing,
                    "idle": g.idle,
                    "total": total,
                    "ignoreKey": g.key,
                    "hidden": group_hidden,
                    "rows": g.rows,
                });
                if let Some(summary) = g.cost {
                    if let Some(known) = summary.known_usd {
                        out["cost"] = json!(known);
                    }
                    if summary.partial {
                        out["costPartial"] = json!(true);
                    }
                }
                out
            })
            .collect();
        let unlisted = hidden_unlisted(&st.ignored, &out);
        let mut answer = json!({ "groups": out, "ignoredCount": hidden_count });
        if !unlisted.is_empty() {
            answer["hiddenUnlisted"] = json!(unlisted);
        }
        if !st.empty_agents.is_empty() {
            answer["emptyAgents"] = json!(st
                .empty_agents
                .iter()
                .map(|agent| agent.label())
                .collect::<Vec<_>>());
        }
        answer
    }
}

/// Add the richer, hysteresis-gated agent verdict to each session row of an assembled
/// snapshot, IN PLACE — the tracker's verdicts exist only after its tick, which needs the
/// facts `assemble` gathers, so annotation is the last step before the one serialization.
/// (It used to take the serialized string, parse the whole machine-wide index back into a
/// tree, add five fields per row and re-emit it — on every scan tick. #26.)
///
/// `state`/`conf` are the long-standing process/index fields and remain byte-for-byte in
/// meaning.  The new names are deliberately separate: consumers can adopt busy/wait/idle and
/// its reason without breaking an older client that switches on growing/idle/finished.
/// #s577: why a LIVE row takes no message from the page, as `sendBlock` (`SendRefusal::block_code`).
/// It is the refusal of `pane_send_target`, the pure decision the pane send itself takes (less the
/// rescan the send pays for), over the links this scan just banked — so the page says what a send
/// would be told, and a second copy of the rule cannot drift from the first. Only live rows: a
/// finished row's reasons (its agent, `continuedIn`, `projActive`) are on the row already, and the
/// page reads them by the rule it offers the resume by (`composeBlock`). A row the page can type
/// into (`injectable`) carries none.
fn annotate_send_blocks(root: &mut Value, st: &State) {
    let Some(groups) = root.get_mut("groups").and_then(Value::as_array_mut) else {
        return;
    };
    for row in groups
        .iter_mut()
        .filter_map(|g| g.get_mut("rows").and_then(Value::as_array_mut))
        .flatten()
    {
        if row.get("injectable").is_some() {
            continue;
        }
        let Some(sid) = row.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        if st.send_links.get(&sid).and_then(|l| l.pid).is_none() {
            continue;
        }
        if let Some(code) = pane_send_target(st, &sid)
            .err()
            .and_then(SendRefusal::block_code)
        {
            row["sendBlock"] = json!(code);
        }
    }
}

/// #s1286: a `quiet` row isn't `growing`. The scan says so of any open call while its files' times are
/// under half an hour old, and those can't tell a sub-agent at work from a file that was only touched: the
/// state can, by the records' dates. The group's counts follow, as they do in `assemble`.
fn still_quiet_rows(group: &mut Value, tracker: &crate::state::StateTracker) {
    let Some(rows) = group.get_mut("rows").and_then(Value::as_array_mut) else {
        return;
    };
    let (mut stilled, mut idle) = (0, 0);
    for row in rows.iter_mut().filter(|r| r["state"] == "growing") {
        let quiet = row["id"]
            .as_str()
            .and_then(|sid| tracker.current(sid))
            .is_some_and(|(v, _)| v.reason == claude_replay_core::state::StateReason::Quiet);
        if !quiet {
            continue;
        }
        stilled += 1;
        // Its only process is the app's own, matched by the folder alone.
        if row.get("pid").is_some() {
            (row["state"], row["conf"]) = (json!("idle"), json!("unconfirmed"));
            idle += 1;
        } else {
            row["state"] = json!("finished");
        }
    }
    if stilled > 0 {
        group["growing"] = json!(group["growing"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(stilled));
        group["idle"] = json!(group["idle"].as_u64().unwrap_or(0) + idle);
    }
}

fn annotate_agent_state(root: &mut Value, tracker: &crate::state::StateTracker) {
    let Some(groups) = root.get_mut("groups").and_then(Value::as_array_mut) else {
        return;
    };
    for group in groups.iter_mut() {
        still_quiet_rows(group, tracker);
    }
    for row in groups
        .iter_mut()
        .filter_map(|g| g.get_mut("rows").and_then(Value::as_array_mut))
        .flatten()
    {
        let Some(sid) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let by_herdr = tracker.by_herdr(sid);
        let herdr_seen = tracker.herdr_seen(sid);
        let moved = tracker
            .background_moved(sid)
            .map(crate::state::rfc3339_from_epoch);
        let last_record = tracker
            .last_record(sid)
            .map(crate::state::rfc3339_from_epoch);
        if let Some((verdict, since)) = tracker.current(sid) {
            row["agentState"] = serde_json::to_value(verdict.state).unwrap_or(Value::Null);
            row["stateReason"] = json!(verdict.reason.as_str());
            row["stateDetail"] = json!(verdict.detail);
            row["stateConfidence"] =
                serde_json::to_value(verdict.confidence).unwrap_or(Value::Null);
            row["stateSince"] = json!(since);
            // #s1269: while it waits on its background work, when that last did something.
            row["backgroundMovedAt"] = json!(moved);
            // #s1286: while it is quiet and nobody can tell why, when it or a sub-agent last wrote.
            row["lastRecordAt"] = json!(last_record);
            // #s238: herdr's own status decided it, or the monitor derived it.
            row["stateSource"] = json!(if by_herdr { "herdr" } else { "derived" });
            // #s1018: herdr reads the finished turn's pane as seen, or not yet; absent otherwise.
            if let Some(seen) = herdr_seen {
                row["herdrSeen"] = json!(seen);
            }
            // #s298: a dialog the reader can answer from the page — a Claude session in a herdr
            // pane the monitor may type into (`sendsImages` says exactly that), waiting on a
            // question, a permission or a plan that herdr or the client itself saw, never a guess.
            use claude_replay_core::state::{AgentState, Confidence, StateReason};
            let seen = by_herdr || verdict.confidence == Confidence::Observed;
            let dialog = match verdict.reason {
                StateReason::Question => Some("question"),
                StateReason::Permission => Some("permission"),
                StateReason::PlanApproval => Some("plan"),
                _ => None,
            };
            if let (true, true, Some(dialog)) = (
                row.get("sendsImages") == Some(&json!(true)),
                verdict.state == AgentState::Wait && seen,
                dialog,
            ) {
                row["dialog"] = json!(dialog);
            }
        } else {
            // Non-immediate states pass through a one-tick stability gate. Keep the additive
            // wire shape deterministic during that first scan, while labeling the coarse
            // legacy-state fallback as inferred rather than presenting it as a verdict.
            let legacy = row
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_owned();
            row["agentState"] = json!(if legacy == "growing" { "busy" } else { "idle" });
            row["stateReason"] = json!(if legacy == "finished" {
                "exited"
            } else if legacy == "growing" {
                "starting"
            } else {
                "idle"
            });
            row["stateDetail"] = json!("state derivation is stabilizing");
            row["stateConfidence"] = json!("inferred");
            row["stateSince"] = Value::Null;
            row["backgroundMovedAt"] = Value::Null;
            row["lastRecordAt"] = Value::Null;
            row["stateSource"] = json!("derived");
        }
    }
}

/// Decode a `%XX`-percent-encoded query value (hide keys arrive via `encodeURIComponent` —
/// a `p:<cwd>` key carries `/`, `:` and spaces). Unknown/short escapes pass through literally.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (
                (b[i + 1] as char).to_digit(16),
                (b[i + 2] as char).to_digit(16),
            ) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The monitor's STATE directory — where the hide list belongs (#197): it is user INTENT
/// that cannot be recomputed, and `~/.cache` is XDG-deletable at any time. `$XDG_STATE_HOME`
/// (else `~/.local/state`), overridable by `$AGENT_MONITOR_STATE` (legacy
/// `$CLAUDE_MONITOR_STATE` honored — mirroring the cache var, for tests and for
/// `agent-metrics`' matching lookup). The directory name follows [`renamed_dir`]'s
/// migration rule: an existing `claude-monitor` keeps being used; fresh installs
/// create `agent-monitor`.
/// `state_dir()` reads PROCESS-GLOBAL env, and cargo runs a crate's tests in parallel threads
/// of ONE process — so every test that redirects it must hold this lock, or it silently
/// redirects the tests running beside it. (Observed: a `ui` test setting `AGENT_MONITOR_STATE`
/// pointed `control`'s token test at the wrong directory, and only when run together.)
#[cfg(test)]
pub(crate) static STATE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The state-env guard every test that touches the state dir must hold (#153). It does three
/// things the hand-rolled `set_var`/`remove_var` pairs did not:
///
/// 1. **Sets BOTH names.** `state_dir()` prefers `AGENT_MONITOR_STATE` over
///    `CLAUDE_MONITOR_STATE`, so a test that set only the legacy name was still pointed at the
///    developer's real directory whenever their shell exported the new one.
/// 2. **Restores what was there**, instead of clearing to "no override" — clearing hands the
///    rest of the process the real state dir even though the developer had redirected it.
/// 3. **Holds the lock for exactly the redirected window**, so the restore cannot land while a
///    neighbouring test is mid-read (cargo runs a crate's tests as threads of ONE process).
#[cfg(test)]
pub(crate) struct StateEnv {
    _lock: std::sync::MutexGuard<'static, ()>,
    prev: [(&'static str, Option<std::ffi::OsString>); 4],
}

#[cfg(test)]
impl StateEnv {
    const VARS: [&'static str; 4] = [
        "AGENT_MONITOR_STATE",
        "CLAUDE_MONITOR_STATE",
        "ANTIGRAVITY_CLI_HOME",
        "QODER_PROJECTS_DIR",
    ];

    /// Redirect the state dir at `dir` for as long as the guard lives.
    pub(crate) fn set(dir: impl AsRef<Path>) -> Self {
        let lock = STATE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let prev = Self::VARS.map(|v| (v, std::env::var_os(v)));
        for v in ["AGENT_MONITOR_STATE", "CLAUDE_MONITOR_STATE"] {
            std::env::set_var(v, dir.as_ref());
        }
        std::env::set_var("ANTIGRAVITY_CLI_HOME", dir.as_ref().join("antigravity"));
        // #s1282: a Qoder session's sub-agents are looked for in the whole store, whatever file is read.
        std::env::set_var("QODER_PROJECTS_DIR", dir.as_ref().join("qoder"));
        Self { _lock: lock, prev }
    }
}

#[cfg(test)]
impl Drop for StateEnv {
    fn drop(&mut self) {
        for (v, was) in &self.prev {
            match was {
                Some(val) => std::env::set_var(v, val),
                None => std::env::remove_var(v),
            }
        }
    }
}

pub fn state_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENT_MONITOR_STATE")
        .or_else(|| std::env::var_os("CLAUDE_MONITOR_STATE"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return p;
    }
    // #153, enforced rather than documented: under `cargo test` this crate must never resolve
    // the machine's real state dir. Reaching here means a test would read — and, one
    // `set_ignore` later, OVERWRITE — the developer's own hide list, consent grants and token.
    // That is not hypothetical: it is how `[]` replaced a live `ignored.json`.
    #[cfg(test)]
    panic!(
        "state_dir() resolved the REAL state directory inside a test — hold an \
         `index::StateEnv::set(<scratch>)` guard for the window that touches it (#153)"
    );
    #[cfg(not(test))]
    {
        let base = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state"))
            })
            .unwrap_or_else(|| PathBuf::from(".").join(".local").join("state"));
        renamed_dir(&base, "claude-monitor", "agent-monitor")
    }
}

/// The binary-rename migration rule for an on-disk directory (owner, 2026-08-22): an
/// existing OLD-named directory keeps being used — real state lives there and nothing
/// moves it — otherwise the NEW name is chosen (created by whoever writes first). When
/// BOTH exist the old one still wins (its data predates the rename; a stray new dir is
/// most likely an intermediate run's empty leftover) and a once-per-process warning
/// names both paths so the user can consolidate.
pub fn renamed_dir(base: &std::path::Path, old: &str, new: &str) -> PathBuf {
    let (old_p, new_p) = (base.join(old), base.join(new));
    if !old_p.exists() {
        return new_p;
    }
    if new_p.exists() {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            eprintln!(
                "warning: both {} and {} exist — using the former; \
                 consolidate into one (the newer name) to silence this",
                old_p.display(),
                new_p.display()
            );
        });
    }
    old_p
}

/// Read one hide-list file: `Ok(None)` = ABSENT (normal first run — silent), `Ok(Some)` =
/// parsed, `Err` = present but UNREADABLE or MALFORMED (a real problem, never "nothing is
/// hidden"). Splitting the two is the #197 fix: the old code collapsed them into an empty
/// set, so a corrupt or unreadable list silently un-hid everything.
fn read_ignored(path: &Path) -> std::io::Result<Option<BTreeSet<String>>> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    serde_json::from_str::<Vec<String>>(&raw)
        .map(|v| Some(v.into_iter().collect()))
        .map_err(std::io::Error::other)
}

/// What stops a hide list from being read, moved or saved (#s1423, #s1426).
#[derive(Debug)]
pub enum HideListTrouble {
    /// This file, a hide list, can't be read.
    Unreadable(PathBuf, std::io::Error),
    /// The hide list at this path can't be written.
    Unsaved(PathBuf, std::io::Error),
}

impl HideListTrouble {
    /// What a hide or a restore that changed nothing tells the person.
    fn refusal(&self) -> String {
        match self {
            Self::Unreadable(file, _) => format!(
                "the list of hidden sessions can't be read, so nothing was changed. Mend the \
                 file {}, or move it away, then try again.",
                file.display()
            ),
            Self::Unsaved(list, _) => {
                // The folder and not the file: a save makes a new file there and moves it into
                // place.
                let file = linked_file(list);
                format!(
                    "the list of hidden sessions can't be saved, so nothing was changed. Check \
                     that the folder {} can be written and has room, then try again.",
                    file.parent().unwrap_or(&file).display()
                )
            }
        }
    }
}

/// Adopt a pre-#197 hide list into the state dir, once, if the state file is ABSENT (#154).
///
/// The candidates are passed IN rather than derived here, for the reason #153 exists: a
/// function that resolves `~/.cache` on its own is a function a test cannot keep away from the
/// developer's real files. Both binaries pass their own cache root first and the machine's
/// env-free default second ([`xdg_cache_root`]).
///
/// The second candidate is the whole fix. A monitor started under its own
/// `$AGENT_MONITOR_CACHE` shares the STATE dir by design but has no legacy list of its own, so
/// with only the first candidate it concluded "nothing to migrate", started with an empty set,
/// and its first hide-then-unhide persisted `[]` over the shared state path — losing a list it
/// had never even read. The old copies are left in place, as #197 chose, so a downgrade is safe.
///
/// An error means a move that was owed did not happen (#s1426): the caller hands it to
/// [`Index::with_hide_list_move`], which tries again. `Ok` when there was nothing to move, when the
/// list moved, and when the state dir has a file of its own, readable or not.
pub fn migrate_hide_list(state_dir: &Path, candidates: &[PathBuf]) -> Result<(), HideListTrouble> {
    let state = state_dir.join("ignored.json");
    let moved = move_hide_list(&state, candidates);
    match &moved {
        Err(HideListTrouble::Unreadable(file, e)) => eprintln!(
            "warning: the hide list at {} is unreadable ({e}) — the previous list is not moved yet",
            file.display()
        ),
        Err(HideListTrouble::Unsaved(file, e)) => eprintln!(
            "warning: the previous hide list could not be saved to {} ({e})",
            file.display()
        ),
        Ok(()) => {
            if let Err(e) = read_ignored(&state) {
                eprintln!(
                    "warning: the hide list at {} exists but cannot be read ({e}) — not \
                     migrating over it; fix or remove the file",
                    state.display()
                );
            }
        }
    }
    moved
}

/// The move itself, with no warning: the first candidate that holds entries is copied to `state`,
/// when there is no file there.
fn move_hide_list(state: &Path, candidates: &[PathBuf]) -> Result<(), HideListTrouble> {
    match read_ignored(state) {
        Ok(Some(_)) => return Ok(()), // already migrated (or genuinely empty by the user's choice)
        Ok(None) => {}                // absent — the only case a migration may act on
        // Unreadable is NOT the same as absent: overwriting it with a legacy copy would
        // silently discard whatever it holds. It is left, and it is the one that counts.
        Err(_) if state.try_exists().unwrap_or(false) => return Ok(()),
        // Not even known to be there, so the move may still be owed (#s1426).
        Err(e) => return Err(HideListTrouble::Unreadable(state.to_path_buf(), e)),
    }
    for candidate in candidates {
        match read_ignored(candidate) {
            Ok(Some(set)) if !set.is_empty() => {
                return save_ignored(state, &set)
                    .map_err(|e| HideListTrouble::Unsaved(state.to_path_buf(), e));
            }
            Ok(_) => {}
            // Its folder is a file, so there is no list there to mend.
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {}
            // No later candidate is taken in its place (#s1426): once the state dir had a file,
            // this one's entries would never be read.
            Err(e) => return Err(HideListTrouble::Unreadable(candidate.clone(), e)),
        }
    }
    Ok(())
}

/// Persist the hide list. Writes the STATE path; the old cache copy is LEFT in place (#197) so a
/// downgrade does not lose the list — a later release removes it.
///
/// The list is written to a new file beside the old one and moved into place (#s1423), so a stop
/// in the middle, or a write that fails, leaves the old list whole, never half of the new one.
/// A failure goes back to the caller, which says it.
fn save_ignored(path: &Path, set: &BTreeSet<String>) -> std::io::Result<()> {
    let path = linked_file(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let keys: Vec<&String> = set.iter().collect();
    let json = serde_json::to_string(&keys)?;
    // Named for this process: two monitors can share the state dir.
    let mut new = path.clone().into_os_string();
    new.push(format!(".{}.new", std::process::id()));
    let written = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::File::create(&new)?;
        file.write_all(json.as_bytes())?;
        // Who may read the list stays as it was, which a new file would not keep.
        if let Ok(old) = std::fs::metadata(&path) {
            file.set_permissions(old.permissions())?;
        }
        file.sync_all()?;
        std::fs::rename(&new, &path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

/// The file a write to `path` lands in (#s1423): `path` itself or, where it is a link, what it
/// links to, followed to the end even when that file is not there yet. A rename over the link
/// itself would put a plain file in its place.
fn linked_file(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    // A bound, for links that lead round in a circle.
    for _ in 0..32 {
        let Ok(to) = std::fs::read_link(&at) else {
            break;
        };
        at = at.parent().unwrap_or(Path::new("")).join(to);
    }
    at
}

/// Fold a visited entry's meta stream into row counters — `MaterializedMeta` over every
/// record (§2.2: the index displays, it never resumes, so it does not align).
///
/// A stream folded by a DIFFERENT fold version is refused (#144). The viewer never had this
/// problem — `admit::recover` compares the header's versions and re-authors on a mismatch —
/// but the rail reads the stream directly, and discarding the header meant a `fold: 1` stream
/// was happily folded by version-3 code. The row then showed counters that a bump had already
/// invalidated, labelled as current. Returning `None` is the honest answer: the row reads
/// "tbd" (#134) until a visit re-authors the entry at the current version.
fn fold_counters(dir: &Path) -> Option<Counters> {
    let (header, reader) = MetaReader::open(dir).ok()??;
    if header.versions.fold != FOLD_VERSION {
        return None;
    }
    let mut mm = MaterializedMeta::default();
    for r in reader {
        mm.push(&r);
    }
    Some(Counters {
        turns: mm.session_meta.turns,
        tools: mm.session_meta.tools,
        subs: mm.session_meta.children.len(),
        child_running: mm.session_meta.children.iter().any(|c| c.running),
    })
}

/// How far BEFORE a one-shot's recorded start its session's first record may fall: `etime` is
/// whole seconds, so the start is known only to the second (#s50).
const ONE_SHOT_SLACK_SECS: u64 = 3;
/// How long after a one-shot starts its session's first record may arrive. Measured here
/// (2026-10-08, three runs of `claude -p`): 0.7–0.9 s; the rest is room for a loaded machine.
const ONE_SHOT_WINDOW_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneShotPair {
    pid: u32,
    evidence: OneShotEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OneShotEvidence {
    Registered,
    Timed { rivals: usize },
}

impl OneShotEvidence {
    fn confirmed(self) -> bool {
        matches!(self, Self::Registered | Self::Timed { rivals: 0 })
    }

    fn ambiguity(self) -> usize {
        match self {
            Self::Registered => 1,
            Self::Timed { rivals } => rivals + 1,
        }
    }
}

/// Pair each one-shot process with the session it created (#s50).
///
/// A legacy no-id launch has no native registration (#145), and the directory rule gives
/// a process to the NEWEST session of its cwd only. So with a coordinator and several `claude -p`
/// workers in one repo, a worker deep in a long command was not the newest, lost its process, and
/// read "exited with Bash pending" until its next write — knack on aries-black, 2026-10-07, where
/// one worker flapped busy → exited-mid-work → busy on the same pid. A one-shot is not a pick,
/// though: it starts a NEW session, whose first record lands within a second of the process. So
/// each one-shot whose argv names no session takes, in start order, the earliest unclaimed
/// one-shot session of its cwd that began inside its window. `rivals` counts the other one-shots
/// of that cwd that could have taken the same session instead (their window holds its first
/// record, and the session they took, if any, sits in this one's window too); the link is
/// confirmed only at zero, and made either way, since every candidate is alive.
fn pair_one_shots<'a>(
    procs: &[Proc],
    sessions: impl IntoIterator<Item = (&'a str, &'a str, u64)>,
) -> HashMap<String, OneShotPair> {
    // Exact native claims reserve their sessions before legacy processes compete by time.
    // Keep native workers in the result too: assembly excludes every claimed worker from
    // the directory's newest/sibling candidates, leaving its coordinator eligible.
    let reserved: HashSet<&str> = procs
        .iter()
        .filter(|p| serves(p, Agent::CLAUDE))
        .filter_map(|p| p.native_session.session())
        .collect();
    let one_shot = |p: &Proc| {
        is_agent_exe(&p.exe_base, &p.argv)
            && serves(p, Agent::CLAUDE)
            && one_shot(p)
            && !is_helper(&p.argv)
    };
    let mut out = HashMap::new();
    for p in procs.iter().filter(|p| one_shot(p)) {
        if let Some(sid) = p.native_session.session() {
            let entry = out.entry(sid.to_string()).or_insert(OneShotPair {
                pid: p.pid,
                evidence: OneShotEvidence::Registered,
            });
            entry.pid = entry.pid.min(p.pid);
        }
    }
    let mut by_cwd: HashMap<&str, Vec<(u64, &str)>> = HashMap::new();
    for (sid, cwd, first) in sessions {
        if !reserved.contains(sid) {
            by_cwd.entry(cwd).or_default().push((first, sid));
        }
    }
    let mut shots: HashMap<&str, Vec<(u64, u32)>> = HashMap::new();
    for p in procs {
        let headless_new = one_shot(p) && p.session_ref().is_none();
        if let (true, Some(cwd), Some(start)) = (headless_new, p.cwd.as_deref(), p.started) {
            shots.entry(cwd).or_default().push((start, p.pid));
        }
    }
    let within = |start: u64, first: u64| {
        first + ONE_SHOT_SLACK_SECS >= start && first <= start + ONE_SHOT_WINDOW_SECS
    };
    for (cwd, mut here) in shots {
        let Some(sessions) = by_cwd.get_mut(cwd) else {
            continue;
        };
        sessions.sort_unstable();
        here.sort_unstable();
        let mut taken = vec![false; sessions.len()];
        // Each one-shot's claim, in start order: the index of the session it took, if any.
        let mut claims: Vec<Option<usize>> = Vec::with_capacity(here.len());
        for &(start, _) in &here {
            let claim = (0..sessions.len()).find(|&i| !taken[i] && within(start, sessions[i].0));
            if let Some(i) = claim {
                taken[i] = true;
            }
            claims.push(claim);
        }
        // A rival is another one-shot that could have taken this session INSTEAD: one with no
        // claim whose window holds it, or one whose claim this process could have taken in turn.
        // A worker that began well before another already holds its own earlier session, and
        // the two cannot be swapped.
        for (k, &(start, pid)) in here.iter().enumerate() {
            let Some(i) = claims[k] else { continue };
            let (first, sid) = sessions[i];
            let rivals = here
                .iter()
                .zip(&claims)
                .enumerate()
                .filter(|&(j, (&(s, _), claim))| {
                    j != k && within(s, first) && claim.is_none_or(|c| within(start, sessions[c].0))
                })
                .count();
            let evidence = OneShotEvidence::Timed { rivals };
            out.insert(sid.to_string(), OneShotPair { pid, evidence });
        }
    }
    out
}

/// Where the worker → starter edges live (#s53), under the monitor's cache root: a cache, so an
/// unreadable file is an empty map and a deleted one only forgets workers no longer running.
const STARTED_BY_FILE: &str = "started-by.json";

fn read_started_by(path: &Path) -> BTreeMap<String, String> {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Write the edges whole, through a temporary and a rename, so a reader never sees half a map.
fn write_started_by(path: &Path, edges: &BTreeMap<String, String>) {
    let Ok(bytes) = serde_json::to_vec_pretty(edges) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// How a transcript's head says its session was launched (`head_entry`).
enum HeadEntry {
    /// No `user` record yet (a Claude head caught before its first prompt), a head that cannot be
    /// read, or another agent's, which records no `user` record: the scan settles that one by its
    /// agent, not by its head.
    Unseen,
    /// Any entrypoint but a one-shot's.
    Interactive,
    /// A one-shot run, with its BRIEF.
    OneShot(String),
}

/// Whether the transcript's head says a one-shot run wrote it — Claude Code records
/// `"entrypoint":"sdk-cli"` on the first prompt of a `claude -p` (measured 2026-10-08) where an
/// interactive session says `cli` — and if so, its BRIEF: the first line of the first `user`
/// record that holds text, at most 120 characters (empty when none does). `Unseen` until the
/// head holds a `user` record. 64 KB is the head of any transcript.
fn head_entry(path: &Path) -> HeadEntry {
    head_entry_read(path).unwrap_or(HeadEntry::Unseen)
}

fn head_entry_read(path: &Path) -> Option<HeadEntry> {
    use std::io::Read;
    let mut buf = Vec::new();
    // The JSONL's head, a compressed rollout decoded only that far (#s383).
    claude_replay_core::source::stream(path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut buf)
        .ok()?;
    // Parsed, never matched as text: a writer that spaces its JSON (`"entrypoint": "sdk-cli"`) is
    // the same record. The last line of a cut head may be partial and simply fails to parse.
    let records: Vec<Value> = String::from_utf8_lossy(&buf)
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    // The first PROMPT's entrypoint (#s653): a record the client writes before it (`mode`, a
    // hook's attachment) may carry the key too, and settling on it would read a head caught before
    // its prompt as whole: a one-shot with no brief, a fork before its `derived-from` is read. A
    // first prompt without the key is an interactive launch (a client that wrote none), so only a
    // head with no prompt yet is unseen.
    let entry = records
        .iter()
        .find(|r| r.get("type").and_then(Value::as_str) == Some("user"))?
        .get("entrypoint")
        .and_then(Value::as_str);
    if entry != Some("sdk-cli") {
        return Some(HeadEntry::Interactive);
    }
    let prompt = records.iter().find_map(|rec| {
        if rec.get("type").and_then(Value::as_str) != Some("user") {
            return None;
        }
        let text = match rec.pointer("/message/content")? {
            Value::String(t) => t.as_str(),
            Value::Array(parts) => parts
                .iter()
                .find_map(|p| p.get("text").and_then(Value::as_str))?,
            _ => return None,
        };
        let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
        Some(line.chars().take(120).collect::<String>())
    });
    Some(HeadEntry::OneShot(prompt.unwrap_or_default()))
}

/// Resolve which live agent process (if any) is behind session `sid` — the probe's §1
/// precedence, re-cut for Claude Code 2.1.278's daemon topology (#269), where the process in
/// the pane is a `claude attach <prefix>` CLIENT and the session's engine runs detached in a
/// `--bg-pty-host`. Each mechanism was measured on this machine before it was written down:
///   1. A process that NAMES `sid` — `session_ref` on its argv: `--session-id <uuid>`, a
///      `--resume <uuid|path>`, `attach <prefix>` (a prefix links only when exactly one known
///      session starts with it), or a bare uuid TOKEN. Never a substring: a background job's
///      scratchpad path carries its session's uuid, and `argv.contains(sid)` once linked a
///      session to that `bash` — "confirmed", detached — while the agent sat in a tmux pane.
///      Agent exes only. When several name the same session (the engine by `--session-id`, the
///      pane's client by prefix) the best-HOSTED wins: tmux/screen, then a tty, then detached —
///      so the pane, which is where a keystroke can go, beats the engine, which is where the
///      session merely runs. Exact. A Claude process whose own record verifies (#s258) names
///      the record's session instead of its argv's, and wins over another process's argv.
///   2. The session's transcript held OPEN by an agent process — exact (Codex holds its
///      rollout `.jsonl` open; Claude appends-and-closes, so this never fires for it).
///   3. An unclaimed agent process whose cwd matches the session's and whose argv names no
///      session — the directory heuristic, enabled by `DirectoryMatch::Unclaimed` for that
///      agent's newest remaining session in the cwd, never a daemon helper. Explicitly linked,
///      growth-proven and time-paired sessions do not compete for recency or ambiguity; their
///      processes are reserved. An unclassified agent keeps the shared directory scope.
///      **Confirmed when it is the only such process in the
///      directory** — the owner's rule (2026-09-23): "when there is only one active claude
///      process associated with a claude session, we would pair them even if the session id
///      is not in argv." With one process there is one pane, and that pane is the injection
///      target whichever session the row is labelled with; the label self-corrects on the
///      next append, because the driven session becomes the newest. Two or more processes in
///      one directory stay unconfirmed, and the row reports how many sessions it was choosing
///      between (#145).
///
/// Step 3 is the COMMON path, not a fallback: `claude --resume` with no id (the picker) is how
/// most of these sessions were launched (measured: 9 of 12 live agents here), and Claude never
/// holds its transcript open, so steps 1–2 cannot fire for them.
/// Assembly downgrades a link contradicted by sole-candidate growth before deriving either
/// the UI's send affordance or the route's send link, even when argv still names the session.
#[cfg(test)]
fn link(
    procs: &[Proc],
    sid: &str,
    agent: Agent,
    transcript: &Path,
    cwd: Option<&str>,
    directory_match: DirectoryMatch<'_>,
    prefix_unique: &dyn Fn(&str) -> bool,
) -> Option<AgentLink> {
    link_in(
        &ProcTable::new(procs),
        sid,
        agent,
        transcript,
        cwd,
        directory_match,
        prefix_unique,
    )
}

/// `link` over one scan's `ProcTable`: the named and open-transcript links are lookups, and
/// only the directory match, asked of a directory's newest session alone, reads every process.
fn link_in(
    table: &ProcTable<'_>,
    sid: &str,
    agent: Agent,
    transcript: &Path,
    cwd: Option<&str>,
    directory_match: DirectoryMatch<'_>,
    prefix_unique: &dyn Fn(&str) -> bool,
) -> Option<AgentLink> {
    let procs = table.procs;
    let mk = |p: &Proc, confirmed: bool| AgentLink {
        pid: p.pid,
        confirmed,
        named: names_exactly(&p.argv, sid),
        // A helper's pane is the one it INHERITED from the client that spawned it, never
        // where a session's UI is — see `is_helper`.
        terminal: if is_helper(&p.argv) || one_shot(p) {
            Terminal::Detached
        } else {
            Terminal::of(p)
        },
    };
    // Rank by how the process is HOSTED — a multiplexer target beats a bare tty beats
    // detached, and a helper ranks as detached whatever it inherited — then break ties on pid
    // so the choice stays a pure function of the data. Taking the FIRST match once meant the
    // lowest pid, i.e. usually the oldest: a real knack session hosted in a `tmux -L knack`
    // pane reported "detached" because a stale sibling won.
    let host = |p: &Proc| {
        let rank = match Terminal::of(p) {
            Terminal::Tmux { .. } | Terminal::Herdr { .. } | Terminal::Screen(_) => 2,
            Terminal::Tty => 1,
            Terminal::Detached => 0,
        };
        (
            if is_helper(&p.argv) || one_shot(p) {
                0
            } else {
                rank
            },
            std::cmp::Reverse(p.pid),
        )
    };
    // Agent processes all (`ProcTable` holds no other), and each names `sid`.
    let named_candidates: Vec<&Proc> = table
        .naming(sid, prefix_unique)
        .filter(|p| serves(p, agent) && p.native_session.permits(sid))
        .collect();
    // Current native ownership wins over a different process's stale launch arguments.
    // A detached native helper may use an explicit attach client, but a legacy --resume
    // argument on another process can be stale. Otherwise retain the helper's detached link.
    let recorded = |p: &Proc| p.native_session.session() == Some(sid);
    let native_helper = named_candidates
        .iter()
        .any(|p| recorded(p) && is_helper(&p.argv));
    let named = named_candidates
        .iter()
        .filter(|p| recorded(p) && !is_helper(&p.argv))
        .max_by_key(|p| host(p))
        .or_else(|| {
            named_candidates
                .iter()
                .filter(|p| !native_helper || recorded(p) || p.attach_client())
                .max_by_key(|p| host(p))
        });
    if let Some(p) = named {
        return Some(mk(p, true));
    }
    if let Some(p) = table
        .holding(transcript)
        .find(|p| serves(p, agent) && p.native_session.permits(sid))
    {
        return Some(mk(p, true));
    }
    if let (Some(cwd), DirectoryMatch::Unclaimed(claimed)) = (cwd, directory_match) {
        let cands: Vec<&Proc> = growth_candidates(procs, agent, cwd)
            .into_iter()
            .filter(|p| names_nothing(p, claimed))
            .collect();
        // The app's own process last: beside it, a CLI's session is the CLI's (#s1296).
        if let Some(p) = cands
            .iter()
            .copied()
            .max_by_key(|p| (!runs_the_app(p, agent), host(p)))
        {
            return Some(mk(p, cands.len() == 1));
        }
    }
    None
}

/// Where conversations were MOVED (#s294): a session's id → the session it continued in and when
/// the client recorded the move, for each move whose target this index knows and runs the same
/// agent.
///
/// Claude Code 2.1.312 moves an interactive session into a daemon background job under a new id
/// (measured: an idle `claude --resume A` in a herdr pane went on as B with nothing typed). The
/// pane's process keeps `--resume A` in its argv and is where the reader types B's prompts, so a
/// process named A drives B. A's transcript ends with the `continued-in` record that says so, and
/// the process's own record says it too ([`Parked`]).
///
/// Each entry is the target, the move's date, and whether the target's background job is
/// confirmed: its `<claude home>/jobs/<first eight characters>/state.json` names the target
/// (`job_hosts`).
#[derive(Default)]
struct Moves(HashMap<String, (String, u64, bool)>);

impl Moves {
    /// Every move in `rows` whose target is itself a row of the same agent. Reads each target's
    /// job `state.json` (one small file per moved row; few rows ever move). Built once per scan
    /// (`State::moves`).
    fn of(rows: &HashMap<String, Row>) -> Self {
        Moves(
            rows.iter()
                .filter_map(|(sid, r)| {
                    let c = r.continued_in.as_ref()?;
                    let (next, target) = rows.get_key_value(c.session.as_str())?;
                    (next != sid && target.agent == r.agent)
                        .then(|| (sid.clone(), (next.clone(), c.at, job_hosts(target, next))))
                })
                .collect(),
        )
    }

    /// The sessions a process's recorded source went through: `named` first, then each session
    /// a move took the conversation to while the process ran, ending at the one it drives.
    /// A move is followed only when
    ///
    /// * the process started no later than the move (a process started after it chose the old id
    ///   itself, and so did one whose start is unknown, as far as this can tell), and
    /// * the process's OWN record says its conversation was parked ([`Parked`]): its `sessionId`
    ///   is `named` and its `parkedJobId` starts the session the chain ends at. The transcript's
    ///   `continued-in` is a line any writer of the file can append; the record is the client's
    ///   word about THIS process. And
    /// * the job that id names is that session's: its `jobs/<parkedJobId>/state.json` names the
    ///   whole session id (`job_hosts`), so an eight-character prefix alone links nothing.
    ///
    /// The walk stops at a session it has already visited, so two transcripts naming each other
    /// end where they began rather than by the parity of a step count.
    fn chain<'s>(&'s self, p: &Proc, named: &'s str) -> Vec<&'s str> {
        let mut path = vec![named];
        let (Some(parked), Some(started)) = (p.parked.as_ref(), p.started) else {
            return path;
        };
        if parked.session != named {
            return path;
        }
        let mut keep = 1;
        let mut cur = named;
        while let Some((next, at, hosted)) = self.0.get(cur) {
            let (next, at, hosted) = (next.as_str(), *at, *hosted);
            if started > at || path.contains(&next) {
                break;
            }
            path.push(next);
            if hosted && next.starts_with(parked.job.as_str()) {
                keep = path.len();
            }
            cur = next;
        }
        path.truncate(keep);
        path
    }
}

/// Whether `sid`'s background job is confirmed (the second review of #s294): the job directory
/// Claude Code names by the session's first eight characters, `<claude home>/jobs/<prefix>/`,
/// holds a `state.json` that names this WHOLE session (`sessionId` or `resumeSessionId`). The
/// check is the adapter's own, the one that admits a job's `tmp` as the session's scratch
/// (`TranscriptAdapter::scratch_dirs`, #291), with the home taken from the transcript's path.
fn job_hosts(row: &Row, sid: &str) -> bool {
    let Some(prefix) = sid.get(..8) else {
        return false;
    };
    let job_tmp = Path::new("jobs").join(prefix).join("tmp");
    claude_replay_core::adapter(row.agent)
        .scratch_dirs(&row.path)
        .iter()
        .any(|dir| dir.ends_with(&job_tmp))
}

/// The session `sid`'s conversation went on in, by `sid`'s OWN transcript (#s294): its
/// `continued-in` record, already held to `move_plausible` when the scan read it. Unlike
/// [`Moves`] it does not need the target indexed, so a resume of `sid` is refused (and the row
/// says `continuedIn`) even before the target's transcript is in the index (the third review of
/// #s294). A target that IS indexed must run the same agent.
fn moved_on<'r>(rows: &'r HashMap<String, Row>, sid: &str) -> Option<&'r str> {
    let row = rows.get(sid)?;
    let c = row.continued_in.as_ref()?;
    (c.session != sid
        && rows
            .get(c.session.as_str())
            .is_none_or(|target| target.agent == row.agent))
    .then_some(c.session.as_str())
}

/// Whether `pid` is a process whose own verified record says its conversation was parked in a
/// background job (the third review of #s294). Such a pane shows Claude Code's background-session
/// view (the `claude agents` list, the parked job preselected), and the reader can go back to the
/// list and open ANOTHER job there; the record keeps `parkedJobId` and herdr keeps the old session
/// either way, and nothing on screen or on disk says which job the view has open. So the pane is a
/// send and dialog target for no session, and herdr's status for it, read off that screen, decides
/// no session's state (#s349): the session the move continued in keeps the process for liveness
/// alone. That holds with the conversation back in the pane, since Esc leaves the field set
/// ([`Parked`]) and such a pane looks like any other; only a record without the field is ordinary.
fn pid_parked(procs: &[Proc], pid: u32) -> bool {
    procs.iter().any(|p| p.pid == pid && p.parked.is_some())
}

/// Is a move dated `at` believable (the review of #s294)? Not when it is later than now or than the
/// transcript's own last write, each with a few seconds' leeway: the record is the file's word, and
/// a future date would make every later `--resume` of the old id follow it.
fn move_plausible(at: u64, now: u64, written: Option<u64>) -> bool {
    const SKEW: u64 = 5;
    at <= now + SKEW && written.is_some_and(|w| at <= w + SKEW)
}

/// The move a transcript records (#s294), as the scan reads it: the adapter's `continued_in`
/// over the file's tail, believed only when `move_plausible` against `now` and the file's own
/// last write.
fn read_continuation(
    agent: Agent,
    path: &Path,
    now: u64,
) -> Option<claude_replay_core::Continuation> {
    let written = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    discover::continued_in(agent, path).filter(|c| move_plausible(c.at, now, written))
}

/// What a process's argv says about WHICH session it drives (#269) — Claude Code's launch
/// shapes as of 2.1.278, each measured on this machine:
///
/// * `--session-id <uuid>` — the engine: `claude --bg-pty-host … -- <bin> --session-id X
///   --fork-session --resume <parent.jsonl>`. Exact, and it wins over everything after it,
///   because under `--fork-session` the `--resume` names the PARENT the fork was copied from.
/// * `--fork-session` with no `--session-id` — a new id the argv cannot name. `None`.
/// * `--resume <uuid>` or `--resume <path whose stem is a uuid>` — the same session
///   continued. Exact. `--resume` followed by anything else (the picker, a flag) names nothing.
/// * `attach <hex>` — the pane's CLIENT, which names its session by the first eight characters
///   (`claude attach f7e03d40`). A prefix; exact only when it is the whole uuid.
/// * a bare uuid token — the legacy shape, whatever flag it followed.
///
/// A whole TOKEN, never a substring — see `link`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionRef {
    Exact(String),
    Prefix(String),
}

fn session_ref(argv: &str) -> Option<SessionRef> {
    let toks: Vec<&str> = argv.split_whitespace().collect();
    let uuid_of = |t: &str| -> Option<String> {
        if is_uuid(t) {
            return Some(t.to_string());
        }
        let stem = t.rsplit('/').next().unwrap_or(t);
        let stem = stem.strip_suffix(".jsonl").unwrap_or(stem);
        is_uuid(stem).then(|| stem.to_string())
    };
    let after = |flag: &str| {
        toks.iter()
            .position(|t| *t == flag)
            .and_then(|i| toks.get(i + 1))
            .copied()
    };
    if let Some(v) = after("--session-id").and_then(uuid_of) {
        return Some(SessionRef::Exact(v));
    }
    if toks.contains(&"--fork-session") {
        return None;
    }
    if let Some(v) = after("--resume").and_then(uuid_of) {
        return Some(SessionRef::Exact(v));
    }
    // A one-shot's argv carries its PROMPT (#s50): a session id the prompt merely mentions
    // must not name the process. Only the flags above can.
    if argv_says_one_shot(argv) {
        return None;
    }
    if let Some(found) = attach_ref(toks.get(1..).unwrap_or_default()) {
        return Some(found);
    }
    toks.iter()
        .find(|t| is_uuid(t))
        .map(|t| SessionRef::Exact(t.to_string()))
}

/// `attach <hex>` at the head of the words after the executable: the session a pane's client
/// names, by its first eight characters or whole.
fn attach_ref(args: &[&str]) -> Option<SessionRef> {
    let ["attach", id, ..] = args else {
        return None;
    };
    if is_uuid(id) {
        return Some(SessionRef::Exact(id.to_string()));
    }
    (id.len() >= 8 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .then(|| SessionRef::Prefix(id.to_string()))
}

/// Claude Code 2.1.27x's daemon topology, as the process table shows it: `claude daemon run`
/// supervises, `bg-pty-host` (also the app's `claude --bg-pty-host …` form) is the pty a
/// session's engine runs in, `bg-spare` is a pre-warmed pty waiting to be claimed. None of
/// them hosts a UI, and the daemon INHERITS `TMUX_PANE` from the client that spawned it —
/// measured: `claude daemon run --spawned-by {"pid":17630}` read as pane %0 on the knack
/// server, which is that client's pane, not the daemon's. So a helper is never a candidate for
/// the directory heuristic, never counts as a process a session could be driven from, and when
/// one does name a session (the engine, by `--session-id`) it links for LIVENESS only, with a
/// terminal of Detached — a headless daemon session reading "finished" would be offered a
/// resume, which forks a session that is in fact running.
///
/// Any `codex app-server` is one too (#s1014): the Codex app's `codex app-server --listen …
/// --managed-daemon` and its `codex app-server daemon pid-update-loop`, run from
/// `~/.codex/packages/app-server-daemon/`, an editor extension's stdio server, and the one this
/// monitor's own runtime starts. None hosts a UI, and the app's sits in whatever folder its daemon
/// first started in, so a folder it shares with a session says nothing: on diablo it kept a Codex
/// CLI session a week idle reading stalled. A thread a server runs links through the rollout it
/// holds open. Read only for the `codex` program, after its options (`codex_subcommand`), so a
/// prompt that begins with the word never makes another agent's process a helper.
fn is_helper(argv: &str) -> bool {
    let mut toks = argv.split_whitespace();
    let exe = toks.next();
    matches!(toks.next(), Some("daemon" | "bg-pty-host" | "bg-spare"))
        || argv
            .split_whitespace()
            .any(|t| t == "--bg-pty-host" || t == "--bg-spare")
        || (exe.and_then(|e| e.rsplit('/').next()) == Some("codex")
            && codex_subcommand(argv) == Some("app-server"))
}

/// Whether the ARGV reads as a one-shot run, `claude -p` / `--print` (#s50): a `-p` anywhere in it,
/// a start prompt's words included, since `ps` joins argv with spaces. Use it where only the argv
/// matters (what may name a session); for a PROCESS ask `one_shot`, which its own record can
/// overrule (#s301). A one-shot answers one prompt and exits. It reads no pane — a worker a session
/// started from its Bash INHERITS that session's `TMUX_PANE` (measured on aries-black: knack's
/// workers read as pane %0, their coordinator's) — so, like a helper, it is never a directory
/// candidate and its terminal is Detached whatever it inherited; a send into that pane would type
/// into the coordinator. Unless its flags resume a session it starts a NEW one, which is what pairs
/// it (`pair_one_shots`).
fn argv_says_one_shot(argv: &str) -> bool {
    argv.split_whitespace().any(|t| t == "-p" || t == "--print")
}

/// A one-shot PROCESS (#s301): `-p`/`--print` in its argv, unless its own record says it is an
/// interactive launch. `ps` joins argv with spaces, so a start prompt such as "… mkdir -p counts …"
/// put `-p` in an interactive session's argv, and that session was never linked to its process: no
/// liveness, no send, no dialog. Without the record (a one-shot writes it only once it is under
/// way) the argv decides, the safe way: a one-shot read as interactive could be sent to through the
/// pane it inherited, its starter's. A Codex process is one when it runs Codex headless
/// (`codex_headless`), and never for a `-p`, which is Codex's `--profile` (#s326, codex-cli
/// 0.165.0): `codex -p work` read as a one-shot was never linked to its pane, and a `codex exec`
/// an agent's Bash starts inherits that agent's pane as a `claude -p` does.
fn one_shot(p: &Proc) -> bool {
    match proc_agent(p) {
        Some(Agent::CODEX) => codex_headless(&p.argv),
        _ => !p.cli_launch && argv_says_one_shot(&p.argv),
    }
}

/// Codex's global options that take a value as the next word (codex-cli 0.165.0 `--help`).
const CODEX_VALUE_OPTIONS: &[&str] = &[
    "-c",
    "--config",
    "--enable",
    "--disable",
    "--remote",
    "--remote-auth-token-env",
    "-i",
    "--image",
    "-m",
    "--model",
    "--local-provider",
    "-p",
    "--profile",
    "-s",
    "--sandbox",
    "-C",
    "--cd",
    "--add-dir",
    "-a",
    "--ask-for-approval",
];

/// Whether a Codex argv runs headless: its subcommand, the first word that is neither an option
/// nor an option's value, is `exec` (alias `e`) or `review` (both "non-interactively", codex-cli
/// 0.165.0), or the word `exec` stands anywhere. `ps` joins argv with spaces, so an interactive start
/// prompt that begins with "review" or "e", or holds the word "exec", reads as headless too: the safe
/// way, which costs that session its pane link and never sends into another agent's pane.
fn codex_headless(argv: &str) -> bool {
    matches!(codex_subcommand(argv), Some("exec" | "e" | "review"))
        || argv.split_whitespace().skip(1).any(|t| t == "exec")
}

/// A `codex` argv's subcommand: its first word after the executable that is not an option, past
/// the value of each option that takes one (`CODEX_VALUE_OPTIONS`), so `codex -c k=v exec` is an
/// `exec`. `None` when only options follow, as for an interactive start.
fn codex_subcommand(argv: &str) -> Option<&str> {
    let mut toks = argv.split_whitespace().skip(1);
    while let Some(t) = toks.next() {
        if !t.starts_with('-') {
            return Some(t);
        }
        if CODEX_VALUE_OPTIONS.contains(&t) {
            toks.next();
        }
    }
    None
}

/// Read the record Claude Code keeps for each of its processes, `<claude home>/sessions/<pid>.json`
/// (the home is `CLAUDE_CONFIG_DIR` from the process's environment, else `~/.claude`), for the
/// processes whose argv reads as a one-shot (#s301). Measured on Claude Code 2.1.312: an interactive
/// launch writes `"entrypoint": "cli"`, a `claude -p` writes `"sdk-cli"` (both say `kind:
/// interactive`). A record is believed only when it names this pid and began no earlier than the
/// process did: a file left by an earlier process with the same pid does not.
fn apply_session_files(procs: &mut [Proc], default_home: Option<&Path>) {
    for p in procs.iter_mut() {
        p.cli_launch = false;
        // A process with no terminal is never taken for an interactive launch, whatever its record
        // says (the review of #s301): a worker started from an agent's Bash has none, and one that
        // inherited "cli" would otherwise depend on the client rewriting it.
        if proc_agent(p) != Some(Agent::CLAUDE)
            || !argv_says_one_shot(&p.argv)
            || p.tty.is_none()
            || p.claude_home_unknown
        {
            continue;
        }
        let home = match (&p.claude_home, default_home) {
            (Some(h), _) => PathBuf::from(h),
            (None, Some(h)) => h.to_path_buf(),
            (None, None) => continue,
        };
        let path = home.join("sessions").join(format!("{}.json", p.pid));
        // A plain file of a record's size only: the scan holds the index's lock, and a FIFO there
        // would block the read for ever (#s266 bounded the scan's probes for the same reason).
        let small_file =
            std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 64 * 1024);
        let Some(v) = small_file
            .then(|| std::fs::read(&path).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        else {
            continue;
        };
        let own = v.get("pid").and_then(Value::as_u64) == Some(u64::from(p.pid));
        // Begun with THIS process (measured: about 2 s after it), not before it nor long after.
        let with_it = match (v.get("startedAt").and_then(Value::as_u64), p.started) {
            (Some(ms), Some(started)) => ms / 1000 + 5 >= started && ms / 1000 <= started + 60,
            _ => false,
        };
        p.cli_launch = own && with_it && v.get("entrypoint").and_then(Value::as_str) == Some("cli");
    }
}

/// Read each Claude process's own record for the session it runs (`claude_registry`), in the home
/// `apply_session_files` uses: `CLAUDE_CONFIG_DIR` from its environment, else `default_home`. A
/// process whose home is not known keeps no record, and is found as before.
fn apply_registry(procs: &mut [Proc], default_home: &Path) {
    let targets: Vec<(u32, PathBuf)> = procs
        .iter()
        .filter(|p| proc_agent(p) == Some(Agent::CLAUDE) && !p.claude_home_unknown)
        .map(|p| {
            let home = p
                .claude_home
                .as_deref()
                .map_or_else(|| default_home.to_path_buf(), PathBuf::from);
            (p.pid, home.join("sessions"))
        })
        .collect();
    let mut found = claude_replay_core::claude_registry::scan(&targets);
    let dirs: HashMap<u32, PathBuf> = targets.into_iter().collect();
    for p in procs.iter_mut() {
        let record = found.remove(&p.pid).unwrap_or_default();
        let verified = record.identity.session().is_some();
        p.given_name = record.name.filter(|_| verified);
        p.sessions_dir = verified.then(|| dirs.get(&p.pid).cloned()).flatten();
        p.parked = record
            .identity
            .session()
            .zip(record.parked_job)
            .map(|(session, job)| Parked {
                session: session.to_string(),
                job,
            });
        p.native_session = record.identity;
    }
}

/// The agent a process IS, by its executable — or `None` for one the monitor cannot place (a
/// configured extra pattern), which stays a candidate for any agent's session (#s59).
fn proc_agent(p: &Proc) -> Option<Agent> {
    builtin_agent(&p.exe_base)
}

/// The agent an executable's basename names, any case: `Agent::from_label`'s names, which already
/// take each binary's own (`qodercli`, `agy`, `qwenworkcn`). This kept a list of its own until
/// #s935: it lacked `qodercli`, so a running Qoder CLI was no agent process and its live session
/// read as finished.
fn builtin_agent(exe_base: &str) -> Option<Agent> {
    Agent::from_label(&exe_base.to_ascii_lowercase())
}

/// Whether `p` can be driving a session of `agent` (#s59): a Codex process never drives a Claude
/// session. On hong-devserver a Codex pane beside a Claude one in the same repo was taken as the
/// Claude session's process — the lower pid won the tie — and as a second candidate it made the
/// link unconfirmed, so the session read as neither attached nor writable.
fn serves(p: &Proc, agent: Agent) -> bool {
    proc_agent(p).is_none_or(|a| a == agent)
}

/// Every session named by each process's verified record or argv (`Proc::session_ref`), or by
/// an open transcript it may be writing. A verified record names the session the process runs
/// NOW, so a stale `--resume` in its argv names nothing here (#s258). Keep all owners rather
/// than only the best-hosted link: a second client of one session is already claimed too.
/// Each process is read once (#s311): its argv names at most one session, found by id or by
/// its unique prefix, and its open transcripts are looked up by path. Asking every process
/// about every session, twice a tick, doubled the scan at 4,000 sessions.
fn explicit_process_owners(
    procs: &[Proc],
    rows: &HashMap<String, Row>,
) -> HashMap<u32, HashSet<String>> {
    // `Path` hashes as it compares, so this lookup is `holds_transcript`'s lexical equality.
    let mut by_transcript: HashMap<&Path, Vec<&String>> = HashMap::new();
    for (sid, row) in rows {
        by_transcript
            .entry(row.path.as_path())
            .or_default()
            .push(sid);
    }
    let mut owners: HashMap<u32, HashSet<String>> = HashMap::new();
    for p in procs.iter().filter(|p| is_agent_exe(&p.exe_base, &p.argv)) {
        // `process_names_session`, for the one session it can name.
        let named = p.session_ref().and_then(|r| resolve_session_ref(r, rows));
        let held = p
            .open_jsonl
            .iter()
            .filter_map(|path| by_transcript.get(Path::new(path)))
            .flatten()
            .copied()
            .filter(|sid| p.native_session.permits(sid));
        for sid in named.into_iter().chain(held) {
            owners.entry(p.pid).or_default().insert(sid.clone());
        }
    }
    owners
}

/// The row a session reference names: an exact id, or a prefix only one session has.
fn resolve_session_ref(r: SessionRef, rows: &HashMap<String, Row>) -> Option<&String> {
    match r {
        SessionRef::Exact(id) => rows.get_key_value(&id).map(|(sid, _)| sid),
        SessionRef::Prefix(prefix) => {
            let mut hits = rows.keys().filter(|sid| sid.starts_with(&prefix));
            match (hits.next(), hits.next()) {
                (Some(sid), None) => Some(sid),
                _ => None,
            }
        }
    }
}

/// The processes that could have written a growing session of `agent` in `cwd`: interactive
/// agent processes there, never a helper or a one-shot.
fn growth_candidates<'a>(procs: &'a [Proc], agent: Agent, cwd: &str) -> Vec<&'a Proc> {
    procs
        .iter()
        .filter(|p| {
            is_agent_exe(&p.exe_base, &p.argv)
                && serves(p, agent)
                && !is_helper(&p.argv)
                && !one_shot(p)
                && p.cwd.as_deref() == Some(cwd)
        })
        .collect()
}

/// Whether `p` is `agent`'s desktop app, which runs its sessions in processes they share.
fn runs_the_app(p: &Proc, agent: Agent) -> bool {
    let app = claude_replay_core::adapter(agent).desktop_app();
    app.is_some_and(|app| p.runs(app))
}

/// Whether nothing says which session `p` runs, and no session has it already: what the directory
/// heuristic picks from.
fn names_nothing(p: &Proc, claimed: &HashSet<u32>) -> bool {
    p.session_ref().is_none() && !claimed.contains(&p.pid)
}

/// Which sessions the agent's desktop app wrote last (#s1296). The app runs all its sessions in
/// processes of its own, so another process that shares such a session's folder, the CLI's, isn't
/// that session's: matched to it, the CLI's own session read as run by nothing. Read only where a
/// folder holds such a process, and once for each content of the transcript, since a session begun in
/// one client can be taken up in the other.
fn note_app_sessions(st: &mut State) {
    let procs = &st.procs;
    for row in st.rows.values_mut() {
        let adapter = claude_replay_core::adapter(row.agent);
        let beside_a_process = adapter.desktop_app().is_some()
            && row
                .cwd
                .as_deref()
                .is_some_and(|cwd| !growth_candidates(procs, row.agent, cwd).is_empty());
        if !beside_a_process {
            continue;
        }
        let now = Some((row.tree_mtime, row.transcript_len));
        if row.writer_read_at != now {
            row.app_wrote =
                adapter.written_by(&row.path) == claude_replay_core::SessionWriter::DesktopApp;
            row.writer_read_at = now;
        }
        if row.app_wrote {
            row.proved_pid = None;
        }
    }
}

/// The sessions a process may be running though nothing says so and another session was matched
/// (#s1296). The directory heuristic gives a folder's newest session a process and the others none,
/// also where the folder holds a second process that names no session: a session at work in that one
/// read as run by nothing. Which of the others it runs can't be known, a session whose turn has ended
/// as well as one at work, so it may be any that wrote since the process started. `unowned` are the
/// sessions nothing else accounts for.
fn beside_the_newest<'a>(
    procs: &[Proc],
    claimed: &HashSet<u32>,
    shared_cwds: &HashSet<&str>,
    unowned: Vec<(&'a str, &'a Row)>,
    newest_by_cwd: &HashMap<Scope<'_>, (&str, SystemTime)>,
) -> HashSet<&'a str> {
    let mut folders: HashMap<&str, Vec<&Proc>> = HashMap::new();
    for p in procs {
        let interactive = is_agent_exe(&p.exe_base, &p.argv) && !is_helper(&p.argv) && !one_shot(p);
        if let Some(cwd) = p.cwd.as_deref() {
            if interactive && names_nothing(p, claimed) {
                folders.entry(cwd).or_default().push(p);
            }
        }
    }
    folders.retain(|_, held| held.len() > 1);
    let mut sessions: HashMap<Scope, Vec<(&str, &Row)>> = HashMap::new();
    for (sid, row) in unowned {
        if let Some(cwd) = row.cwd.as_deref() {
            if folders.contains_key(cwd) && !row.one_shot {
                sessions
                    .entry(matching_scope(row.agent, cwd, shared_cwds))
                    .or_default()
                    .push((sid, row));
            }
        }
    }
    let mut beside = HashSet::new();
    let its = |row: &Row, p: &Proc| serves(p, row.agent) && !runs_the_app(p, row.agent);
    let since = |row: &Row, p: &Proc| match (p.started, row.last_event) {
        (Some(started), Some(wrote)) => wrote >= started,
        _ => true,
    };
    for (scope, rows) in sessions {
        let mut left = folders[scope.1].clone();
        let newest = newest_by_cwd.get(&scope).map(|(sid, _)| *sid);
        // The newest is matched to one of them, whenever that started: the one started last of those it
        // wrote since, so the ones started before stay for older sessions.
        left.sort_by_key(|p| std::cmp::Reverse((p.started, p.pid)));
        if let Some((_, row)) = rows.iter().find(|(sid, _)| newest == Some(*sid)) {
            let its_own = left.iter().position(|p| its(row, p) && since(row, p));
            if let Some(at) = its_own.or_else(|| left.iter().position(|p| its(row, p))) {
                left.remove(at);
            }
        }
        beside.extend(rows.iter().filter_map(|(sid, row)| {
            let may_run = left.iter().any(|p| its(row, p) && since(row, p));
            (newest != Some(*sid) && may_run).then_some(*sid)
        }));
    }
    beside
}

/// Use the same lexical path equality for selecting a link and reserving its process.
/// `Path` treats redundant separators and dot components alike, without filesystem I/O.
/// `ProcTable::holding` is its lookup form; this is what the tests hold that to.
#[cfg(test)]
fn holds_transcript(process: &Proc, transcript: &Path) -> bool {
    process
        .open_jsonl
        .iter()
        .any(|path| Path::new(path) == transcript)
}

/// Whether `process` names `sid` through its verified record or its argv (`Proc::session_ref`).
fn process_names_session(process: &Proc, sid: &str, prefix_unique: &dyn Fn(&str) -> bool) -> bool {
    match process.session_ref() {
        Some(SessionRef::Exact(id)) => id == sid,
        Some(SessionRef::Prefix(prefix)) => sid.starts_with(&prefix) && prefix_unique(&prefix),
        None => false,
    }
}

/// The process scan collects a cwd only for recognized agents. A configured executable
/// whose agent kind is unknown remains a candidate for every agent (`serves`), so that
/// directory must retain the shared recency and growth scope instead of proving two owners.
fn unclassified_agent_cwds(procs: &[Proc]) -> HashSet<&str> {
    procs
        .iter()
        .filter(|p| proc_agent(p).is_none() && !is_helper(&p.argv) && !one_shot(p))
        .filter_map(|p| p.cwd.as_deref())
        .collect()
}

/// Whose sessions and processes are matched to each other by folder: one agent's in that folder, or every
/// agent's where a process there can't be told.
type Scope<'a> = (Option<Agent>, &'a str);

fn matching_scope<'a>(agent: Agent, cwd: &'a str, shared_cwds: &HashSet<&str>) -> Scope<'a> {
    ((!shared_cwds.contains(cwd)).then_some(agent), cwd)
}

/// The one marker of a Claude FORK the machine offers (#269): the engine's argv,
/// `--session-id <child> --fork-session --resume <parent.jsonl>`. Returns `(child, parent)`.
fn fork_parent_from_argv(argv: &str) -> Option<(String, String)> {
    let toks: Vec<&str> = argv.split_whitespace().collect();
    if !toks.contains(&"--fork-session") {
        return None;
    }
    let after = |flag: &str| {
        toks.iter()
            .position(|t| *t == flag)
            .and_then(|i| toks.get(i + 1))
            .copied()
    };
    let child = after("--session-id").filter(|t| is_uuid(t))?.to_string();
    let parent = after("--resume")
        .map(|t| t.rsplit('/').next().unwrap_or(t))
        .map(|st| st.strip_suffix(".jsonl").unwrap_or(st))
        .filter(|st| is_uuid(st))?
        .to_string();
    Some((child, parent))
}

/// The UUID a row's file STEM ends with — a Codex stem is `rollout-<ts>-<uuid>` and a
/// Claude stem is bare. This is the bridge the sub-agent roll-up needs (§14): a rollout
/// names its parent by bare uuid, but the index keys rows by stem. The Codex CLI resume
/// transport uses the same bridge without changing the monitor's row identity.
pub(crate) fn trailing_uuid(stem: &str) -> Option<String> {
    let tail = stem.len().checked_sub(36).and_then(|i| stem.get(i..))?;
    is_uuid(tail).then(|| tail.to_string())
}

pub(crate) use claude_replay_core::discover::is_uuid;

/// Environment variable holding extra agent-recognition patterns, comma-separated. Each entry
/// is `basename:<name>`, `argv:<substring>`, or a bare `<name>` (same as `basename:`).
const AGENT_PATTERNS_ENV: &str = "AGENT_MONITOR_AGENT_PATTERNS";
const AGENT_PATTERNS_ENV_LEGACY: &str = "CLAUDE_MONITOR_AGENT_PATTERNS";

/// What an extra recognition pattern is matched against.
///
/// A bare entry means the BASENAME, deliberately: an argv substring is the loose end here —
/// `node` or `sh` would claim every shell on the machine as an agent, and everything
/// downstream (the growth proof, the cwd heuristic) then has a phantom candidate to pick
/// among — so widening a pattern to the whole command line has to be asked for by name.
enum AgentPattern {
    /// Executable basename, compared case-insensitively like the built-ins.
    Basename(String),
    /// Substring of the full command line — the only way to see a wrapper whose basename is
    /// the interpreter (`npx codex`, `node ./node_modules/.bin/codex`).
    Argv(String),
}

impl AgentPattern {
    /// Parse the variable's value. Entries are comma-separated with no escape, so a pattern
    /// cannot contain a comma; match either side of it instead. Empty entries are skipped so
    /// a trailing comma is harmless.
    fn parse(spec: &str) -> Vec<Self> {
        spec.split(',')
            .filter_map(|entry| {
                let entry = entry.trim();
                let (make, value): (fn(String) -> Self, &str) = match entry.split_once(':') {
                    Some(("argv", v)) => (Self::Argv, v.trim()),
                    Some(("basename", v)) => (Self::Basename, v.trim()),
                    _ => (Self::Basename, entry),
                };
                (!value.is_empty()).then(|| make(value.to_string()))
            })
            .collect()
    }

    fn matches(&self, exe_base: &str, argv: &str) -> bool {
        match self {
            Self::Basename(name) => exe_base.eq_ignore_ascii_case(name),
            Self::Argv(needle) => argv.contains(needle.as_str()),
        }
    }
}

/// The parsed patterns, read ONCE. `is_agent_exe` is called for every process in the table on
/// every refresh, and re-reading plus re-splitting the variable each time would pay that cost
/// for an answer that cannot change within a run.
fn extra_agent_patterns() -> &'static [AgentPattern] {
    static PATTERNS: std::sync::OnceLock<Vec<AgentPattern>> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        std::env::var(AGENT_PATTERNS_ENV)
            .or_else(|_| std::env::var(AGENT_PATTERNS_ENV_LEGACY))
            .map(|spec| AgentPattern::parse(&spec))
            .unwrap_or_default()
    })
}

fn is_agent_exe(exe_base: &str, argv: &str) -> bool {
    builtin_agent(exe_base).is_some()
        || extra_agent_patterns()
            .iter()
            .any(|p| p.matches(exe_base, argv))
}

/// The process table (full `command=` argv — NEVER bulk `comm=`, which truncates absolute
/// paths and silently drops agents launched by one; the probe measured losing 2 of 4), plus
/// the per-AGENT-pid facts: tty, environment multiplexer markers, cwd and open `.jsonl`
/// fds — each from the probe's verified source, all batched so a refresh is a fixed handful
/// of subprocesses however many sessions exist.
fn scan_procs() -> Vec<Proc> {
    let run = |args: &[&str]| run_bounded(args, SCAN_PROBE_LIMIT);
    let mut procs = parse_ps_with(&run(&["ps", "-axo", "pid=,command="]), &|path| {
        std::path::Path::new(path).is_file()
    });
    let agent_pids: Vec<String> = procs
        .iter()
        .filter(|p| is_agent_exe(&p.exe_base, &p.argv))
        .map(|p| p.pid.to_string())
        .collect();
    if agent_pids.is_empty() {
        return procs;
    }
    let pids = agent_pids.join(",");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    apply_tty(
        &mut procs,
        &run(&["ps", "-o", "pid=,tty=,etime=,stat=", "-p", &pids]),
        now,
    );
    // The multiplexer is visible ONLY in the environment (§2 of the probe): `ps eww`
    // appends `K=V` pairs after the command.
    apply_env(
        &mut procs,
        &run(&["ps", "eww", "-o", "pid=,command=", "-p", &pids]),
    );
    if needs_parent_chain(&procs) {
        // `ucomm`, the executable's own name: `comm` is the path it was started by, which ps
        // cuts at 16 characters (the herdr server runs as `/opt/homebrew/bin/herdr server`, so
        // its `comm` loses the name; measured on aries-black).
        // #s337: with each process's tty, before `ucomm` (which may hold a space, as tmux's
        // `tmux: server` on Linux), so the pane shell's terminal is known.
        apply_nesting_ttys(&mut procs, &run(&["ps", "-axo", "pid=,ppid=,tty=,ucomm="]));
    }
    apply_lsof(&mut procs, &run(&lsof_argv(&pids)));
    let home = claude_replay_core::claude_discover::claude_home();
    apply_session_files(&mut procs, Some(&home));
    apply_registry(&mut procs, &home);
    procs
}

/// Whether the scan must read every process's parent (`apply_nesting_ttys`, one `ps -axo
/// pid=,ppid=,tty=,ucomm=`): an agent carries a herdr marker (#s226), or a tmux one (#s318 for
/// `Proc::under_agent`, #s334 for whether the marker names a pane).
fn needs_parent_chain(procs: &[Proc]) -> bool {
    procs
        .iter()
        .any(|p| p.herdr_pane.is_some() || p.pane.is_some())
}

/// `pid ppid tty ucomm` lines → for each agent carrying a herdr or tmux marker, the NEAREST
/// multiplexer up its parent chain (a pane's shell is the child of its server; a daemonized
/// server's own parent is launchd, so an outer one is never reached first), and whether another
/// agent process sits on the way to it (`Proc::under_agent`; for tmux since #s318). The
/// multiplexer decides whether a herdr or a tmux marker names a pane (`Terminal::of`; tmux since
/// #s334). The tmux server is known by the pid
/// its `TMUX` variable names (its name is `tmux` on macOS, `tmux: server` on Linux), herdr's by the
/// executable `herdr` (the server, a pane shell's DIRECT parent, measured on aries-black), and
/// screen or zellij count as a multiplexer we do not drive. Bounded; a
/// cycle or a missing parent leaves it undecided, which drives nothing. With tmux nearest it also
/// notes the tty of the pane's shell, the server's direct child on the way (#s337,
/// `Proc::pane_tty`).
fn apply_nesting_ttys(procs: &mut [Proc], table: &str) {
    nest(procs, parent_table(table, true));
}

/// [`apply_nesting_ttys`] over `pid ppid ucomm` lines, with no ttys: the tests' parent tables.
#[cfg(test)]
fn apply_nesting(procs: &mut [Proc], table: &str) {
    nest(procs, parent_table(table, false));
}

/// One process's parent, executable name and tty (`None` for `??`, Linux's `?`, or not read).
type ParentRow = (u32, String, Option<String>);

/// A `ps` table of `pid ppid [tty] ucomm` lines by pid.
fn parent_table(table: &str, ttys: bool) -> HashMap<u32, ParentRow> {
    table
        .lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let pid = it.next()?.parse().ok()?;
            let ppid = it.next()?.parse().ok()?;
            let tty = if ttys { it.next() } else { None };
            let tty = tty.filter(|t| !t.starts_with('?')).map(str::to_string);
            let comm = it.collect::<Vec<_>>().join(" ");
            let base = comm.rsplit('/').next().unwrap_or(&comm).to_string();
            Some((pid, (ppid, base, tty)))
        })
        .collect()
}

fn nest(procs: &mut [Proc], parents: HashMap<u32, ParentRow>) {
    let agents: HashSet<u32> = procs
        .iter()
        .filter(|p| is_agent_exe(&p.exe_base, &p.argv) && !is_helper(&p.argv))
        .map(|p| p.pid)
        .collect();
    for p in procs
        .iter_mut()
        .filter(|p| p.herdr_pane.is_some() || p.pane.is_some())
    {
        let tmux_server = p.tmux_server_pid;
        p.under_agent = false;
        p.inner_mux = None;
        p.pane_tty = None;
        let mut at = parents.get(&p.pid).map(|(ppid, ..)| *ppid);
        // The process below `at` in the chain: the pane's shell once `at` is the tmux server.
        let mut below = p.pid;
        for _ in 0..64 {
            let Some(pid) = at else { break };
            let Some((ppid, comm, _)) = parents.get(&pid) else {
                break;
            };
            p.under_agent |= agents.contains(&pid);
            p.inner_mux = if tmux_server == Some(pid) || comm == "tmux" || comm.starts_with("tmux:")
            {
                Some(Mux::Tmux)
            } else if comm == "herdr" {
                Some(Mux::Herdr)
            } else if matches!(comm.as_str(), "screen" | "SCREEN" | "zellij") {
                Some(Mux::Other)
            } else {
                None
            };
            if p.inner_mux == Some(Mux::Tmux) {
                p.pane_tty = parents.get(&below).and_then(|(.., tty)| tty.clone());
            }
            if p.inner_mux.is_some() || *ppid == 0 || *ppid == pid {
                break;
            }
            below = pid;
            at = Some(*ppid);
        }
    }
}

pub(crate) use claude_replay_core::probe::{
    exe_path, lsof_argv, probes_given_up, SCAN_PROBE_LIMIT,
};

/// One scan subprocess's stdout, or nothing when it gave no answer
/// ([`claude_replay_core::probe::run_bounded_env`], #s266): the scan goes on without that source,
/// and a missing source reads as no link.
fn run_bounded(args: &[&str], limit: std::time::Duration) -> String {
    run_bounded_env(args, &[], limit)
}

/// [`run_bounded`] with variables set in the child's environment. It shares the abandoned-probe
/// rule with every probe this process runs, a liveness look's included.
pub(crate) fn run_bounded_env(
    args: &[&str],
    env: &[(&str, &str)],
    limit: std::time::Duration,
) -> String {
    claude_replay_core::probe::run_bounded_env(args, env, limit).unwrap_or_default()
}

/// `pid command…` lines → bare [`Proc`]s (identity facts only). Every first word is taken for the
/// executable's whole path — the fixtures' reading; the live scan checks it ([`parse_ps_with`]).
#[cfg(test)]
fn parse_ps(out: &str) -> Vec<Proc> {
    parse_ps_with(out, &|_| true)
}

/// `pid command…` lines → bare [`Proc`]s, each executable's path checked against `is_file`
/// ([`exe_path`]). The fixtures' `parse_ps` passes a test that takes every first word whole.
fn parse_ps_with(out: &str, is_file: &dyn Fn(&str) -> bool) -> Vec<Proc> {
    let mut procs = Vec::new();
    for line in out.lines() {
        let line = line.trim_start();
        let Some((pid, argv)) = line.split_once(' ') else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        let exe = exe_path(argv, is_file);
        let exe_base = exe.rsplit('/').next().unwrap_or("").to_string();
        let after_exe = argv
            .trim_start()
            .strip_prefix(exe)
            .unwrap_or_default()
            .to_string();
        procs.push(Proc {
            pid,
            native_session: Identity::Missing,
            argv: argv.to_string(),
            exe_base,
            after_exe,
            cwd: None,
            open_jsonl: Vec::new(),
            tty: None,
            stat: None,
            pane_tty: None,
            pane: None,
            tmux_sock: None,
            screen: None,
            herdr_pane: None,
            herdr_socket: None,
            inner_mux: None,
            under_agent: false,
            tmux_server_pid: None,
            started: None,
            parent_session: None,
            claude_home: None,
            claude_home_unknown: false,
            cli_launch: false,
            parked: None,
            given_name: None,
            sessions_dir: None,
        });
    }
    procs
}

/// `pid tty etime stat` lines → the controlling tty (`??` means detached and stays `None`), the
/// start, `now` less the elapsed time, and the process state (#s335).
fn apply_tty(procs: &mut [Proc], out: &str, now: u64) {
    for line in out.lines() {
        let mut it = line.split_whitespace();
        let (Some(pid), Some(tty)) = (it.next(), it.next()) else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        let Some(p) = procs.iter_mut().find(|p| p.pid == pid) else {
            continue;
        };
        // `??` on macOS, `?` on Linux: no terminal (the review of #s337).
        if !tty.starts_with('?') {
            p.tty = Some(tty.to_string());
        }
        p.started = it
            .next()
            .and_then(crate::state::parse_etime)
            .map(|e| now.saturating_sub(e));
        p.stat = it.next().map(str::to_string);
    }
}

/// Whether a process in this state (`ps -o stat=`) holds its terminal's foreground (#s335): `+`
/// says it is in the terminal's foreground process group, and `T` that it is stopped (Ctrl-Z),
/// on macOS and Linux alike. Measured in a tmux pane on aries-black (Claude Code 2.1.314): `S+`
/// at its prompt and while a Bash call runs (the call runs in a session of its own, with no
/// tty), `T` once suspended (the pane's shell then reads `Ss+`), `S+` again after `fg`; codex-cli
/// 0.166.0 reads the same.
pub fn holds_foreground(stat: &str) -> bool {
    stat.contains('+') && !stat.contains('T')
}

/// Why a pane's process, as the last scan read it, would not take what a send types there: it
/// does not hold the pane's foreground (#s335: suspended with Ctrl-Z, or put in the background,
/// so what is typed reaches the shell, or whatever runs there now), or, in a tmux pane, it holds
/// a terminal other than the pane's (#s337: the pane shell's, `apply_nesting_ttys`), so a wrapper
/// or an editor between them takes it. The check before typing refuses both again
/// (`control::tmux_before_typing`; the herdr send reads the state alone, `agent_holds_foreground`),
/// so here they only keep the page from offering a send it would refuse; a state or a tty not
/// read refuses nothing.
///
/// The foreground holds for a herdr pane too (#s877): Claude's plain renderer leaves its last
/// frame on the screen when suspended, the input box empty and whole above the shell's prompt,
/// which the screen guard reads as an empty input, and herdr still names the session and calls it
/// idle (measured, herdr 0.9.5 and Claude Code 2.1.337: `T` suspended and after Ctrl-Z then `bg`,
/// `S+` idle and after `fg`), so only the process says the shell holds the pane. The other
/// terminal stays tmux's: a herdr pane's shell tty is not read (`pane_tty` is set with tmux
/// nearest only), and the herdr send has no `#{pane_tty}` to read it again by.
fn pane_process_refusal(procs: &[Proc], pid: u32, addr: &PaneAddr) -> Option<SendRefusal> {
    let p = procs.iter().find(|p| p.pid == pid)?;
    if p.stat
        .as_deref()
        .is_some_and(|stat| !holds_foreground(stat))
    {
        return Some(SendRefusal::PaneNotForeground);
    }
    if !matches!(addr, PaneAddr::Tmux { .. }) {
        return None;
    }
    match (p.tty.as_deref(), p.pane_tty.as_deref()) {
        (Some(tty), Some(pane)) if tty != pane => Some(SendRefusal::PaneOtherTerminal),
        _ => None,
    }
}

/// `ps eww` lines (command + environment, space-separated) → `TMUX_PANE` / `STY` /
/// `HERDR_PANE_ID` markers.
fn apply_env(procs: &mut [Proc], out: &str) {
    for line in out.lines() {
        let line = line.trim_start();
        let Some((pid, rest)) = line.split_once(' ') else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        let Some(p) = procs.iter_mut().find(|p| p.pid == pid) else {
            continue;
        };
        let (mut session, mut child) = (None, false);
        for tok in rest.split_whitespace() {
            if let Some(v) = tok.strip_prefix("TMUX_PANE=") {
                p.pane = Some(v.to_string());
            } else if let Some(v) = tok.strip_prefix("TMUX=") {
                p.tmux_sock = v.split(',').next().map(str::to_string);
                p.tmux_server_pid = v.split(',').nth(1).and_then(|pid| pid.parse().ok());
            } else if let Some(v) = tok.strip_prefix("STY=") {
                p.screen = Some(v.to_string());
            } else if let Some(v) = tok.strip_prefix("HERDR_PANE_ID=") {
                p.herdr_pane = Some(v.to_string());
            } else if let Some(v) = tok.strip_prefix("HERDR_SOCKET_PATH=") {
                p.herdr_socket = Some(v.to_string());
            } else if let Some(v) = tok.strip_prefix("CLAUDE_CODE_SESSION_ID=") {
                session = is_uuid(v).then(|| v.to_string());
            } else if tok == "CLAUDE_CODE_CHILD_SESSION=1" {
                child = true;
            }
        }
        p.parent_session = session.filter(|_| child);
        // #s301: the client's home, read from the ENVIRONMENT alone (`ps eww` prints the command
        // first, and a prompt may hold "CLAUDE_CONFIG_DIR=…"); a relative one is no answer at all.
        let home = claude_replay_core::probe::claude_home_from_env(rest, &p.argv);
        p.claude_home_unknown = home == ClaudeHome::Unknown;
        p.claude_home = match home {
            ClaudeHome::At(home) => Some(home.to_string_lossy().into_owned()),
            ClaudeHome::Default | ClaudeHome::Unknown => None,
        };
    }
}

/// `lsof -Fpfn` records → per-pid cwd (the `cwd` fd) and open `.jsonl` paths (the Codex
/// rollout link). Field format: `p<pid>`, then repeating `f<fd>` + `n<name>` pairs.
fn apply_lsof(procs: &mut [Proc], out: &str) {
    for (pid, files) in claude_replay_core::probe::parse_lsof(out) {
        if let Some(p) = procs.iter_mut().find(|p| p.pid == pid) {
            if files.cwd.is_some() {
                p.cwd = files.cwd;
            }
            p.open_jsonl.extend(files.jsonl);
        }
    }
}

/// Line `"type"`s that CARRY a timestamp but are not session ACTIVITY — housekeeping the
/// agent writes long after the user stopped. The bug they cause: a session last worked at
/// 00:55 grew a `file-history-snapshot` (a git snapshot) at 21:55, and the rail read it as
/// activity 11 h ago instead of the true ~32 h. Denylist, not allowlist: an unknown agent's
/// real turns still count; only these named noise rows are skipped. `continued-in` (#s294) is
/// the client moving the conversation ELSEWHERE: counted as activity it made the old session the
/// directory's lone grower, so a growth proof gave it the pane's process (the review of #s294).
const NON_ACTIVITY_TYPES: &[&str] = &["file-history-snapshot", "summary", "continued-in"];

/// The FIRST activity timestamp — `last_event_ts`'s head-side sibling, the start of the
/// rail's session span (#129). Escalating windows, because the head is where an agent
/// parks its bulk housekeeping: one real transcript here opens with 22 `file-history-
/// snapshot` lines of ~25 KiB each and its first real line sits 424 KiB in. The cheap
/// window resolves every other session on this machine; the wide one is the fallback, and
/// the caller probes ONCE per session (an append-only log's head never changes).
fn first_event_ts(path: &Path, agent: Agent) -> Option<u64> {
    [64 * 1024, 1024 * 1024]
        .into_iter()
        .find_map(|cap| first_event_within(path, agent, cap))
}

fn first_event_within(path: &Path, agent: Agent, cap: usize) -> Option<u64> {
    use std::io::Read;
    let mut buf = vec![0u8; cap];
    // The JSONL's head, a compressed rollout decoded only that far (#s383).
    let mut f = claude_replay_core::source::stream(path).ok()?;
    let mut n = 0;
    while n < cap {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    // The last line of a truncated window may be cut mid-record — never trust it.
    let complete = text.len() == n && n < cap;
    let mut lines: Vec<&str> = text.lines().collect();
    if !complete {
        lines.pop();
    }
    let clock = transcript_clock(agent);
    for line in lines {
        let ty = field_after(line, "\"type\":\"").next();
        if ty.is_some_and(|t| NON_ACTIVITY_TYPES.contains(&t)) {
            continue;
        }
        for ts in field_after(line, &clock) {
            if let Some(secs) = metrics::parse_ts(ts).filter(|s| *s > 0) {
                return Some(secs as u64);
            }
        }
    }
    None
}

/// Claude Code's word that the compaction it closes ran while the session sat IDLE at its
/// prompt (#s68): a `system` `informational` notice — "Compacted while idle, before the prompt
/// cache expired" — after the boundary, the summary and the attachments, about an hour after the
/// last answer. Nobody did anything, so none of that compaction is activity, and the clock reads
/// back to the last activity before its boundary. Counted, it set the row growing, published
/// `busy` for the linger, and restarted the clock a stall is measured from.
const IDLE_COMPACTION_NOTICE: &str = "Compacted while idle";

/// The last ACTIVITY timestamp in a transcript's tail: scan the final 32 KiB line-wise and
/// keep the latest timestamp on a line that is NOT [housekeeping](NON_ACTIVITY_TYPES) nor part
/// of an [idle compaction](IDLE_COMPACTION_NOTICE). Each agent's format goes through the shared
/// `parse_ts`; `None` when the window holds no parseable activity timestamp. An idle compaction
/// whose boundary lies beyond that window — 194 KB and 254 KB behind its notice, measured — is
/// read again through 4 MiB.
fn last_event_ts(path: &Path, agent: Agent) -> Option<u64> {
    match last_event_within(path, agent, 32 * 1024) {
        Activity::At(secs) => Some(secs),
        Activity::Nothing => None,
        Activity::Behind => match last_event_within(path, agent, 4 * 1024 * 1024) {
            Activity::At(secs) => Some(secs),
            Activity::Nothing | Activity::Behind => None,
        },
    }
}

/// The last dated record of a transcript of `agent`'s, for whether a background wait still moves
/// (#s1269): [`last_event_ts`], read as far back as the in-flight scan reads where its window holds
/// no date at all. A record that ends in a long result has its date before it.
pub(crate) fn last_record_ts(path: &Path, agent: Agent) -> Option<u64> {
    last_event_ts(path, agent).or_else(|| match last_event_within(path, agent, 256 * 1024) {
        Activity::At(secs) => Some(secs),
        Activity::Nothing | Activity::Behind => None,
    })
}

/// What one [`last_event_ts`] window says.
enum Activity {
    At(u64),
    Nothing,
    /// The window ends in an idle compaction whose boundary — or the activity before it — lies
    /// further back than the window reaches.
    Behind,
}

fn last_event_within(path: &Path, agent: Agent, window: u64) -> Activity {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> Option<Vec<u8>> {
        // The JSONL's tail, a compressed rollout's decoded one (#s383).
        let mut f = claude_replay_core::source::open(path).ok()?;
        let len = f.len().ok()?;
        f.seek(SeekFrom::Start(len.saturating_sub(window))).ok()?;
        let mut raw = Vec::new();
        f.read_to_end(&mut raw).ok()?;
        Some(raw)
    };
    let Some(raw) = read() else {
        return Activity::Nothing;
    };
    // Lossy: a seek into a multi-byte character costs that one severed line, not the window.
    let buf = String::from_utf8_lossy(&raw);
    let mut last: Option<u64> = None;
    // The clock as it stood at the newest compaction boundary in the window.
    let mut at_boundary: Option<Option<u64>> = None;
    let mut behind = false;
    let clock = transcript_clock(agent);
    for line in buf.lines() {
        // Field-level (no per-line JSON parse — pure cost here). Skip housekeeping rows by
        // their `"type"`; take the newest timestamp on everything else.
        let ty = field_after(line, "\"type\":\"").next();
        if ty.is_some_and(|t| NON_ACTIVITY_TYPES.contains(&t)) {
            continue;
        }
        if line.contains("\"subtype\":\"compact_boundary\"") {
            at_boundary = Some(last);
        } else if line.contains("\"subtype\":\"informational\"")
            && line.contains(IDLE_COMPACTION_NOTICE)
        {
            // Everything since the boundary was the idle compaction: back to before it.
            match at_boundary.take() {
                Some(Some(before)) => last = Some(before),
                _ => {
                    last = None;
                    behind = true;
                }
            }
            continue;
        }
        for ts in field_after(line, &clock) {
            if let Some(secs) = metrics::parse_ts(ts).filter(|s| *s > 0) {
                last = Some(last.map_or(secs as u64, |cur: u64| cur.max(secs as u64)));
            }
        }
    }
    match last {
        Some(secs) => Activity::At(secs),
        None if behind => Activity::Behind,
        None => Activity::Nothing,
    }
}

fn transcript_clock(agent: Agent) -> String {
    format!(
        "\"{}\":\"",
        claude_replay_core::adapter(agent).timestamp_field()
    )
}

/// Every quoted value following `pat` on `line`.
fn field_after<'a>(line: &'a str, pat: &str) -> impl Iterator<Item = &'a str> {
    let mut rest = line;
    let mut out = Vec::new();
    while let Some(i) = rest.find(pat) {
        let v = &rest[i + pat.len()..];
        if let Some(end) = v.find('"') {
            out.push(&v[..end]);
            rest = &v[end..];
        } else {
            break;
        }
    }
    out.into_iter()
}

/// A row's key: the transcript's stem, one key for a Codex rollout whether it is plain or
/// compressed (#s383), so a session keeps its row as Codex moves it between the two.
fn stem_of(path: &Path) -> String {
    claude_replay_core::discover::transcript_stem(path)
        .unwrap_or("session")
        .to_string()
}

/// #s1414: the entries of the hide list that no group and no row of the list carries, so the page
/// can offer each its Restore. A hide outlives what it hid: a repository inside another one loses its
/// `.git` and its sessions are filed under the outer one, a session's transcript is deleted, or a
/// project keeps only headless workers, which the list draws no row for (#s53). The entry stays, since
/// hiding is the person's to undo, and had no row left to be taken off by. The words are a group's: a
/// project's folder name over its path, an agent's label, a session's id.
fn hidden_unlisted(ignored: &BTreeSet<String>, groups: &[Value]) -> Vec<Value> {
    if ignored.is_empty() {
        return Vec::new();
    }
    let mut carried: HashSet<&str> = HashSet::new();
    for group in groups {
        for row in group["rows"].as_array().into_iter().flatten() {
            if row["startedBy"].is_null() {
                carried.extend(row["ignoreKey"].as_str());
                carried.extend(group["ignoreKey"].as_str());
            }
        }
    }
    ignored
        .iter()
        .filter(|key| !carried.contains(key.as_str()))
        .map(|key| {
            let (kind, label, secondary) = match key.split_once(':') {
                Some(("p", path)) => (
                    "project",
                    Path::new(path)
                        .file_name()
                        .map_or_else(|| path.to_string(), |leaf| leaf.to_string_lossy().into()),
                    tilde(path),
                ),
                Some(("a", label)) => ("agent", label.to_string(), String::new()),
                Some(("s", sid)) => ("session", sid.to_string(), String::new()),
                // `api/ignore` takes any key, so one of no known kind is named as it is written.
                _ => ("other", key.clone(), String::new()),
            };
            json!({ "ignoreKey": key, "kind": kind, "label": label, "secondary": secondary })
        })
        .collect()
}

/// `~`-abbreviate a home-rooted path for the group's secondary line.
fn tilde(p: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if p.starts_with(&h) => format!("~{}", &p[h.len()..]),
        _ => p.to_string(),
    }
}

/// Compact "how long ago" for the row's right edge.
fn human_age(mtime: Option<SystemTime>, now: SystemTime) -> String {
    let Some(m) = mtime else { return "—".into() };
    let Ok(d) = now.duration_since(m) else {
        return "just now".into();
    };
    let s = d.as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => {
            let h = s / 3600;
            let m = (s % 3600) / 60;
            if m == 0 {
                format!("{h}h")
            } else {
                format!("{h}h {m}m")
            }
        }
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{}d", s / 86_400),
    }
}

/// Resolve the monitor's cache root (R5): `$AGENT_MONITOR_CACHE` (legacy
/// `$CLAUDE_MONITOR_CACHE` honored), else [`renamed_dir`]'s migration rule under
/// `$XDG_CACHE_HOME`/`~/.cache`: an existing `claude-monitor` keeps being used;
/// fresh installs create `agent-monitor`; both existing warns once.
pub fn default_root() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("AGENT_MONITOR_CACHE")
        .or_else(|| std::env::var_os("CLAUDE_MONITOR_CACHE"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(p);
    }
    xdg_cache_root()
}

/// The cache root this machine would use with NO env override — `$XDG_CACHE_HOME` (else
/// `~/.cache`) under [`renamed_dir`]'s migration rule.
///
/// Split out of [`default_root`] for #154. The hide list's one-time migration has to look
/// where the entries actually ARE, and for an instance running under its own
/// `$AGENT_MONITOR_CACHE` that is not its own root: `default_root()` would hand it back the
/// override it was started with, which is empty, and the migration would conclude there was
/// nothing to migrate.
pub fn xdg_cache_root() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or_else(|| anyhow::anyhow!("no $HOME — nowhere to keep the monitor's cache"))?;
    Ok(renamed_dir(&base, "claude-monitor", "agent-monitor"))
}

#[cfg(test)]
mod tests {
    struct TestNativeOwner;
    impl super::NativeSessions for TestNativeOwner {
        fn is_active(&self) -> bool {
            true
        }
        fn owns_session(&self, _: &str) -> bool {
            true
        }
    }

    use super::*;

    /// Every step of a printed age, newest first: seconds ago, and the words. The page's one list
    /// by activity goes by these words (`ageMinutes` in session-list.js, agent-monitor-app#s495),
    /// and the node contract reads this table, so a wording added here that the page does not know
    /// fails there.
    const AGES: &[(u64, &str)] = &[
        (0, "just now"),
        (59, "just now"),
        (60, "1m"),
        (119, "1m"),
        (120, "2m"),
        (3_599, "59m"),
        (3_600, "1h"),
        (3_660, "1h 1m"),
        (7_199, "1h 59m"),
        (7_200, "2h"),
        (86_399, "23h 59m"),
        (86_400, "yesterday"),
        (172_799, "yesterday"),
        (172_800, "2d"),
        (1_036_800, "12d"),
    ];

    #[test]
    fn a_printed_age_is_one_of_the_words_the_page_sorts_by() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        for (secs, words) in AGES {
            assert_eq!(
                human_age(Some(now - Duration::from_secs(*secs)), now),
                *words,
                "{secs} s ago"
            );
        }
        assert_eq!(human_age(None, now), "—", "a row with no time");
        assert_eq!(
            human_age(Some(now + Duration::from_secs(5)), now),
            "just now",
            "a clock a little ahead"
        );
    }

    /// The page merges several machines' projects and rows by the server's calm rule (#s615,
    /// #s738), so its window is this one; a change here that missed the shared module would order
    /// one machine's tree and a merged one differently.
    #[test]
    fn the_page_s_tree_keeps_the_server_s_calm_window() {
        let js = include_str!("codex-ui/session-list.js");
        let want = format!(
            "export const CALM_SECS = {} * 60;",
            ACTIVE_WINDOW.as_secs() / 60
        );
        assert!(
            ACTIVE_WINDOW.as_secs().is_multiple_of(60) && js.contains(&want),
            "{want}"
        );
    }

    #[test]
    fn cost_merge_keeps_known_subtotals_and_unpriced_state() {
        let priced = crate::cost::CostSummary {
            known_usd: Some(12.0),
            partial: false,
        };
        let unpriced = crate::cost::CostSummary {
            known_usd: None,
            partial: true,
        };
        assert_eq!(merge_cost(None, None), None);
        assert_eq!(merge_cost(Some(priced), None), Some(priced));
        assert_eq!(
            merge_cost(Some(priced), Some(unpriced)),
            Some(crate::cost::CostSummary {
                known_usd: Some(12.0),
                partial: true,
            })
        );
    }

    #[test]
    fn sub_cost_entries_survive_keep_and_are_removed_by_clear_updates() {
        let priced = crate::cost::CostSummary {
            known_usd: Some(4.0),
            partial: false,
        };
        let unpriced = crate::cost::CostSummary {
            known_usd: None,
            partial: true,
        };
        let (p1, p2) = (PathBuf::from("child-1"), PathBuf::from("child-2"));
        let mut entries = HashMap::new();
        apply_sub_cost_update(
            &mut entries,
            &p1,
            "root-a".into(),
            crate::cost::CostUpdate::Replace(Some(priced)),
        );
        apply_sub_cost_update(
            &mut entries,
            &p2,
            "root-a".into(),
            crate::cost::CostUpdate::Replace(Some(unpriced)),
        );
        assert_eq!(
            aggregate_sub_costs(&entries).get("root-a"),
            Some(&crate::cost::CostSummary {
                known_usd: Some(4.0),
                partial: true,
            })
        );

        apply_sub_cost_update(
            &mut entries,
            &p1,
            "root-b".into(),
            crate::cost::CostUpdate::Keep,
        );
        let moved = aggregate_sub_costs(&entries);
        assert_eq!(moved.get("root-b"), Some(&priced));
        assert_eq!(moved.get("root-a"), Some(&unpriced));

        apply_sub_cost_update(
            &mut entries,
            &p1,
            "root-b".into(),
            crate::cost::CostUpdate::Invalidate,
        );
        assert!(!entries.contains_key(&p1));
        assert_eq!(aggregate_sub_costs(&entries).get("root-a"), Some(&unpriced));

        apply_sub_cost_update(
            &mut entries,
            &p2,
            "root-a".into(),
            crate::cost::CostUpdate::Replace(None),
        );
        assert!(!entries.contains_key(&p2));
        assert!(aggregate_sub_costs(&entries).is_empty());
    }

    /// #s1111: a ledger that has to price a store again (each release that moves the price
    /// catalog or `FOLD_VERSION` makes it) goes on pricing without another read. A read folds
    /// only its allowance; before, only reads moved the pricing on, so on a box with a large store
    /// and few readers every read folded a whole allowance (256 MB, 1-3 s under load) for hours.
    /// Here the store is a Codex rollout many times the read's allowance: the first read answers
    /// with its row priced in part, and the row is then priced whole with no read at all.
    #[test]
    fn a_ledger_pricing_a_store_again_goes_on_without_another_read() {
        let scratch = std::env::temp_dir().join(format!("cm-s1111-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _state_env = StateEnv::set(scratch.join("state"));
        let sessions = scratch.join("codex/sessions");
        let day = sessions.join("2026/10/01");
        std::fs::create_dir_all(&day).unwrap();
        let id = "0193a5c0-0000-7000-8000-000000s1111a";
        let sid = format!("rollout-2026-10-01T09-00-00-{id}");
        let mut body = String::new();
        for line in [
            json!({"timestamp":"2026-10-01T09:00:00.000Z","type":"session_meta",
                "payload":{"id":id,"cwd":scratch.join("project"),"originator":"codex_cli_rs","source":"cli"}}),
            json!({"timestamp":"2026-10-01T09:00:01.000Z","type":"turn_context",
                "payload":{"cwd":scratch.join("project"),"model":"gpt-5.6"}}),
        ] {
            body.push_str(&format!("{line}\n"));
        }
        // 400 usage readings, cumulative as Codex writes them: about 70 KB in all.
        for i in 1..=400u64 {
            let usage = json!({"timestamp":"2026-10-01T09:00:02.000Z","type":"event_msg",
                "payload":{"type":"token_count","info":{"total_token_usage":
                    {"input_tokens":i * 1000,"cached_input_tokens":0,"output_tokens":i * 10}}}});
            body.push_str(&format!("{usage}\n"));
        }
        std::fs::write(day.join(format!("{sid}.jsonl")), &body).unwrap();
        let index = |cache: &str| {
            Index::new(
                scratch.join(cache),
                scratch.join("state"),
                vec![Agent::CODEX],
            )
            .with_stores(vec![(Agent::CODEX, sessions.clone())])
            .without_process_probes()
        };

        // What the rollout costs, priced in one read.
        let whole = index("cache-whole");
        whole.sessions_json(|_| {});
        let expected = whole.row_cost(&sid).expect("priced in one read");
        assert!(!expected.partial, "{expected:?}");
        let expected = expected.known_usd.expect("gpt-5.6 is priced");

        let row_of = |answer: String| -> Value {
            let listed: Value = serde_json::from_str(&answer).unwrap();
            listed["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().unwrap().clone())
                .find(|row| row["id"] == sid.as_str())
                .expect("the row")
        };

        // A read whose allowance is a small part of the rollout. Its own answer, assembled under
        // the lock before any pricing slice can run, is what the read priced.
        let small = index("cache-small").with_cost_allowance(4 * 1024);
        let first = row_of(small.sessions_json(|_| {}));
        assert!(
            first["costPartial"] == true
                && first["cost"].as_f64().is_some_and(|usd| usd < expected),
            "the first read folds no more than its allowance: {first} of {expected}"
        );

        // No read from here on: the pricing goes on by itself.
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && !small.row_cost(&sid).is_some_and(|cost| !cost.partial) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let priced = small.row_cost(&sid);
        assert!(
            priced.is_some_and(|cost| !cost.partial
                && cost
                    .known_usd
                    .is_some_and(|usd| (usd - expected).abs() < 1e-9)),
            "priced whole without another read: {priced:?}, expected {expected}"
        );

        // And the next read says so, whether it scans or, inside the scan floor, assembles the
        // answer again from the costs the slices moved.
        let row = row_of(small.sessions_json(|_| {}));
        assert!(
            row["cost"]
                .as_f64()
                .is_some_and(|usd| (usd - expected).abs() < 1e-9),
            "{row}"
        );
        assert!(row.get("costPartial").is_none(), "{row}");
        drop((whole, small));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// A Codex sessions dir holding one rollout of `readings` cumulative usage readings on a
    /// priced model, and the rollout's row id (#s1111).
    fn usage_rollout(scratch: &Path, readings: u64) -> (PathBuf, String) {
        let sessions = scratch.join("codex/sessions");
        let day = sessions.join("2026/10/01");
        std::fs::create_dir_all(&day).unwrap();
        let id = "0193a5c0-0000-7000-8000-000000s1111b";
        let sid = format!("rollout-2026-10-01T09-00-00-{id}");
        let mut body = format!(
            "{}\n{}\n",
            json!({"timestamp":"2026-10-01T09:00:00.000Z","type":"session_meta",
                "payload":{"id":id,"cwd":scratch.join("project"),"originator":"codex_cli_rs","source":"cli"}}),
            json!({"timestamp":"2026-10-01T09:00:01.000Z","type":"turn_context",
                "payload":{"cwd":scratch.join("project"),"model":"gpt-5.6"}})
        );
        for i in 1..=readings {
            let usage = json!({"timestamp":"2026-10-01T09:00:02.000Z","type":"event_msg",
                "payload":{"type":"token_count","info":{"total_token_usage":
                    {"input_tokens":i * 1000,"cached_input_tokens":0,"output_tokens":i * 10}}}});
            body.push_str(&format!("{usage}\n"));
        }
        std::fs::write(day.join(format!("{sid}.jsonl")), body).unwrap();
        (sessions, sid)
    }

    /// #s1111: the pricing between reads goes a slice at a time until a slice leaves nothing, then
    /// ends; and it does not keep a dropped index's state alive, so an index takes its pricing with
    /// it (tests build many).
    #[test]
    fn the_pricing_between_reads_ends_when_done_and_goes_with_its_index() {
        let scratch = std::env::temp_dir().join(format!("cm-s1111-ends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _state_env = StateEnv::set(scratch.join("state"));
        let (sessions, sid) = usage_rollout(&scratch, 400);
        let index = |cache: &str, slice: u64, pause: Duration| {
            Index::new(
                scratch.join(cache),
                scratch.join("state"),
                vec![Agent::CODEX],
            )
            .with_stores(vec![(Agent::CODEX, sessions.clone())])
            .without_process_probes()
            .with_cost_allowance(1024)
            .with_pricing_slices(slice, pause)
        };

        // About 70 KB in 2 KB slices: some thirty-five of them, then the pricing ends.
        let sliced = index("cache-sliced", 2 * 1024, Duration::from_millis(1));
        sliced.sessions_json(|_| {});
        let (scanned, _) = sliced.scan_and_moved();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline && sliced.pricing() {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !sliced.pricing(),
            "the pricing ends once a slice leaves nothing"
        );
        // The slices leave the scan floor alone, so readers inside it share one scan and the state
        // pass ticks once per scan as before; they mark the costs moved for the next answer.
        assert_eq!(
            sliced.scan_and_moved(),
            (scanned, true),
            "a slice neither scans nor clears the scan's time"
        );
        let cost = sliced.row_cost(&sid);
        assert!(
            cost.is_some_and(|cost| !cost.partial && cost.known_usd.is_some()),
            "priced whole: {cost:?}"
        );

        // A long pause: the pricing is still waiting for its first slice when the index goes.
        let dropped = index("cache-dropped", 1024, Duration::from_secs(1));
        dropped.sessions_json(|_| {});
        assert!(
            dropped.pricing(),
            "a read that left work starts the pricing"
        );
        let state = dropped.state_weak();
        drop(dropped);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && state.upgrade().is_some() {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            state.upgrade().is_none(),
            "the pricing holds the state only for a slice"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// The rename migration rule (owner, 2026-08-22): an existing `claude-monitor` dir
    /// keeps being used — even when `agent-monitor` also exists (old data predates the
    /// rename; the warn covers the ambiguity) — and only a fresh install gets the new name.
    #[test]
    fn renamed_dir_prefers_existing_old_else_new() {
        let base = std::env::temp_dir().join(format!("cr-renamed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Neither exists: the NEW name (fresh install).
        assert_eq!(
            renamed_dir(&base, "claude-monitor", "agent-monitor"),
            base.join("agent-monitor")
        );
        // Old exists: keep using it.
        std::fs::create_dir_all(base.join("claude-monitor")).unwrap();
        assert_eq!(
            renamed_dir(&base, "claude-monitor", "agent-monitor"),
            base.join("claude-monitor")
        );
        // Both exist: old still wins (plus a once-per-process warning).
        std::fs::create_dir_all(base.join("agent-monitor")).unwrap();
        assert_eq!(
            renamed_dir(&base, "claude-monitor", "agent-monitor"),
            base.join("claude-monitor")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #133 send liveness (the owner's constraints, pure): a finished session in a quiet
    /// project is sendable; a session with its OWN live process is refused (use tmux); a
    /// session whose PROJECT has any other live session is refused (would fork live work).
    #[test]
    fn send_is_refused_for_a_live_session_or_an_active_project() {
        let cwd_of = |s: &str| match s {
            "idle-a" | "live-b" | "idle-c" => Some("/proj".to_string()),
            "elsewhere" => Some("/other".to_string()),
            _ => None,
        };
        let link = |pid: Option<u32>| SendLink {
            pid,
            ..Default::default()
        };
        let mut live: HashMap<String, SendLink> = HashMap::new();
        live.insert("idle-a".into(), link(None));
        live.insert("idle-c".into(), link(None));
        live.insert("elsewhere".into(), link(Some(999))); // live, but a DIFFERENT project

        // A finished session in a quiet project: OK.
        assert!(send_liveness_ok(
            "idle-a",
            Some("/proj"),
            &live,
            &[],
            Agent::CLAUDE,
            cwd_of,
            |_| None
        )
        .is_ok());
        // The target itself is live → refuse (tmux path).
        live.insert("idle-a".into(), link(Some(123)));
        assert_eq!(
            send_liveness_ok(
                "idle-a",
                Some("/proj"),
                &live,
                &[],
                Agent::CLAUDE,
                cwd_of,
                |_| None
            ),
            Err(SendRefusal::SessionIsLive)
        );
        // Target finished, but a SIBLING in the same project is live → refuse.
        live.insert("idle-a".into(), link(None));
        live.insert("live-b".into(), link(Some(456)));
        assert_eq!(
            send_liveness_ok(
                "idle-c",
                Some("/proj"),
                &live,
                &[],
                Agent::CLAUDE,
                cwd_of,
                |_| None
            ),
            Err(SendRefusal::ProjectHasActiveSession)
        );
        // A live session in ANOTHER project does not block this one.
        live.remove("live-b");
        assert!(send_liveness_ok(
            "idle-c",
            Some("/proj"),
            &live,
            &[],
            Agent::CLAUDE,
            cwd_of,
            |_| None
        )
        .is_ok());
    }

    #[test]
    fn native_send_restrictions_follow_live_ownership_and_release_after_disconnect() {
        struct Owner(std::sync::atomic::AtomicBool);
        impl NativeSessions for Owner {
            fn is_active(&self) -> bool {
                self.0.load(std::sync::atomic::Ordering::SeqCst)
            }
            fn owns_session(&self, id: &str) -> bool {
                self.is_active() && id == "owned"
            }
        }
        let owner = std::sync::Arc::new(Owner(std::sync::atomic::AtomicBool::new(false)));
        let policy = LegacySendPolicy::SharedCodexRuntime(owner.clone());
        assert!(policy.allow_session(Agent::CODEX, "owned").is_ok());
        owner.0.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(policy.allow_session(Agent::CODEX, "owned").is_err());
        assert!(policy.allow_session(Agent::CODEX, "unrelated").is_ok());
        assert!(policy.allow_session(Agent::CLAUDE, "owned").is_ok());
        owner.0.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(policy.allow_session(Agent::CODEX, "owned").is_ok());
    }

    /// Codex compresses a rollout untouched for seven days into `….jsonl.zst` and decompresses
    /// it again when the thread is resumed (#s383; on one machine 3,416 of 4,502 sessions were
    /// compressed, and the monitor listed none of them). The session is listed with its title and
    /// its cost read through the compressed file, and keeps ONE row, under one id, as its file
    /// changes form in either direction between scans.
    #[test]
    fn a_compressed_codex_rollout_is_listed_and_keeps_one_row_as_it_changes_form() {
        struct RestoreStores([(&'static str, Option<std::ffi::OsString>); 4]);
        impl Drop for RestoreStores {
            fn drop(&mut self) {
                for (name, previous) in &self.0 {
                    match previous {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
        let scratch = std::env::temp_dir().join(format!("cm-zst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _state_env = StateEnv::set(scratch.join("state"));
        let variables = [
            "CLAUDE_PROJECTS_DIR",
            "CODEX_HOME",
            "CODEX_SESSIONS_DIR",
            "ANTIGRAVITY_CLI_HOME",
        ];
        let _restore = RestoreStores(variables.map(|name| (name, std::env::var_os(name))));
        let codex_home = scratch.join("codex");
        let day = codex_home.join("sessions/2026/10/01");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::create_dir_all(scratch.join("claude/projects")).unwrap();
        std::env::set_var("CLAUDE_PROJECTS_DIR", scratch.join("claude/projects"));
        std::env::set_var("CODEX_HOME", &codex_home);
        std::env::set_var("CODEX_SESSIONS_DIR", codex_home.join("sessions"));
        std::env::set_var("ANTIGRAVITY_CLI_HOME", codex_home.join("empty-antigravity"));

        let id = "0193a5c0-0000-7000-8000-00000000m383";
        let sid = format!("rollout-2026-10-01T09-00-00-{id}");
        let plain = day.join(format!("{sid}.jsonl"));
        let cwd = scratch.join("project");
        let lines = [
            json!({"timestamp":"2026-10-01T09:00:00.000Z","type":"session_meta",
                "payload":{"id":id,"cwd":cwd,"originator":"codex_cli_rs","source":"cli"}}),
            json!({"timestamp":"2026-10-01T09:00:01.000Z","type":"turn_context",
                "payload":{"cwd":cwd,"model":"gpt-5.6"}}),
            json!({"timestamp":"2026-10-01T09:00:02.000Z","type":"response_item",
                "payload":{"type":"message","role":"user",
                    "content":[{"type":"input_text","text":"Sort the release notes"}]}}),
            json!({"timestamp":"2026-10-01T09:00:03.000Z","type":"event_msg",
                "payload":{"type":"token_count","info":{"total_token_usage":
                    {"input_tokens":1200,"cached_input_tokens":200,"output_tokens":80}}}}),
            json!({"timestamp":"2026-10-01T09:00:04.000Z","type":"response_item",
                "payload":{"type":"message","role":"assistant",
                    "content":[{"type":"output_text","text":"Sorted."}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&plain, &body).unwrap();
        let z = claude_replay_core::source::compress_in_place_for_tests(&plain).unwrap();

        let rows = |index: &Index| -> Vec<Value> {
            fn walk(v: &Value, sid: &str, out: &mut Vec<Value>) {
                match v {
                    Value::Object(o) => {
                        if o.get("id").and_then(Value::as_str) == Some(sid) {
                            out.push(v.clone());
                        }
                        o.values().for_each(|c| walk(c, sid, out));
                    }
                    Value::Array(a) => a.iter().for_each(|c| walk(c, sid, out)),
                    _ => {}
                }
            }
            let listed: Value = serde_json::from_str(&index.sessions_json(|_| {})).unwrap();
            let mut out = Vec::new();
            walk(&listed, &sid, &mut out);
            out
        };
        let index = Index::new(
            scratch.join("cache"),
            scratch.join("state"),
            vec![Agent::CODEX],
        );
        let got = rows(&index);
        assert_eq!(got.len(), 1, "the compressed session is one row: {got:?}");
        assert_eq!(got[0]["name"], "Sort the release notes");
        assert!(
            got[0]["cost"].as_f64().is_some_and(|usd| usd > 0.0),
            "priced through the compressed file: {:?}",
            got[0]
        );
        assert_eq!(index.agent_for_session(&sid), Some(Agent::CODEX));

        // Resumed: Codex writes the plain file back and removes the .zst; then, a week on, it
        // compresses it again. One row, the same id, each time.
        std::fs::write(&plain, &body).unwrap();
        std::fs::remove_file(&z).unwrap();
        let got = rows(&index);
        assert_eq!(got.len(), 1, "decompressed: still one row: {got:?}");
        assert!(got[0]["cost"].as_f64().is_some_and(|usd| usd > 0.0));
        claude_replay_core::source::compress_in_place_for_tests(&plain).unwrap();
        let got = rows(&index);
        assert_eq!(got.len(), 1, "compressed again: still one row: {got:?}");
        assert_eq!(got[0]["name"], "Sort the release notes");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn shared_runtime_refuses_codex_materialized_after_legacy_ownership_scan() {
        struct RestoreStores([(&'static str, Option<std::ffi::OsString>); 4]);
        impl Drop for RestoreStores {
            fn drop(&mut self) {
                for (name, previous) in &self.0 {
                    match previous {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }

        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("Read the clock for isolated legacy send fixtures")
            .as_nanos();
        let scratch = std::env::temp_dir().join(format!(
            "cm-shared-legacy-send-{}-{nonce}",
            std::process::id()
        ));
        // StateEnv holds the process-global environment lock until the store
        // overrides have also been restored. No real transcript store is read.
        let _state_env = StateEnv::set(scratch.join("state"));
        let variables = [
            "CLAUDE_PROJECTS_DIR",
            "CODEX_HOME",
            "CODEX_SESSIONS_DIR",
            "ANTIGRAVITY_CLI_HOME",
        ];
        let _restore_stores = RestoreStores(variables.map(|name| (name, std::env::var_os(name))));
        let claude_store = scratch.join("claude/projects");
        let codex_home = scratch.join("codex");
        let codex_store = codex_home.join("sessions/2026/01/01");
        for directory in [&claude_store, &codex_store] {
            std::fs::create_dir_all(directory).expect("Create isolated legacy send fixture store");
        }
        std::env::set_var("CLAUDE_PROJECTS_DIR", &claude_store);
        std::env::set_var("CODEX_HOME", &codex_home);
        std::env::set_var("CODEX_SESSIONS_DIR", codex_home.join("sessions"));
        std::env::set_var("ANTIGRAVITY_CLI_HOME", codex_home.join("empty-antigravity"));
        let standalone = Index::new(
            scratch.join("standalone-cache"),
            scratch.join("state"),
            vec![Agent::CLAUDE, Agent::CODEX],
        );
        let shared = Index::new(
            scratch.join("shared-cache"),
            scratch.join("state"),
            vec![Agent::CLAUDE, Agent::CODEX],
        );
        shared.require_shared_codex_runtime(std::sync::Arc::new(TestNativeOwner));
        let filtered = Index::new(
            scratch.join("claude-only-cache"),
            scratch.join("state"),
            vec![Agent::CLAUDE],
        );
        let thread_id = "9ff12aca-681c-48c2-a1d9-61f777c795e1";
        // The legacy Index keys rows by the complete filename stem, which is
        // different from the native app-server thread UUID.
        let sid = format!("rollout-2026-01-01T00-00-00-{thread_id}");
        assert_eq!(standalone.agent_for_session(&sid), None);
        assert_eq!(shared.agent_for_session(&sid), None);

        // This file appears between the HTTP ownership lookup above and the
        // transport's fresh scan below. Metadata alone makes it discoverable.
        let metadata = json!({
            "timestamp":"2026-01-01T00:00:00Z",
            "type":"session_meta",
            "payload":{"id":thread_id,"cwd":scratch.join("codex-project")}
        });
        std::fs::write(
            codex_store.join(format!("{sid}.jsonl")),
            format!("{metadata}\n"),
        )
        .expect("Materialize the Codex rollout after its first ownership scan");

        assert_eq!(filtered.agent_for_session(&sid), None);
        filtered.require_shared_codex_runtime(std::sync::Arc::new(TestNativeOwner));
        assert_eq!(filtered.agent_for_session(&sid), Some(Agent::CODEX));
        let listed = filtered.sessions_json(|_| {});
        assert!(
            listed.contains(&sid),
            "Native activation must invalidate the filtered snapshot"
        );

        // Standalone mode keeps the monitor's row key but resumes the native UUID.
        // Inspect it without spawning a CLI or sending anything to a live terminal.
        let target = standalone
            .resolve_send(&sid)
            .expect("Standalone mode resolves the newly discovered Codex rollout");
        assert_eq!(target.agent, Agent::CODEX);
        assert_eq!(target.sid, sid);
        let (program, arguments) = crate::control::resume_command(&target, "fixture prompt")
            .expect("Codex retains its legacy standalone resume command");
        assert_eq!(program, "codex");
        assert_eq!(&arguments[..3], &["exec", "resume", thread_id]);
        assert_eq!(arguments.last().unwrap(), "fixture prompt");
        assert!(arguments.iter().all(|argument| argument != &sid));

        // Assert the resolver refusal before exercising HTTP: even a regression
        // cannot make this test reach spawn_resume with an eligible Codex target.
        assert!(matches!(
            shared.resolve_send(&sid),
            Err(SendRefusal::SessionIsLive)
        ));
        assert!(matches!(
            shared.resolve_pane_send(&sid),
            Err(SendRefusal::SessionIsLive)
        ));
        assert_eq!(shared.agent_for_session(&sid), Some(Agent::CODEX));
        let query = format!("target={sid}");
        let request = claude_replay_html::Request {
            method: "POST",
            name: "api/send",
            query: &query,
            body: b"fixture prompt",
            authenticated: true,
            origin_ok: true,
            masked: false,
        };
        let assert_shared_refusal = |response: claude_replay_html::HttpResponse, route: &str| {
            assert_eq!(response.code, "409 Conflict");
            let body: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(body["code"], "shared_runtime_required");
            assert_eq!(
                body["error"].as_str(),
                Some("Enable Codex native mode under Write mode to use this shared server.")
            );
            // Feed each real route's response to the unchanged shared JS
            // consumers the app shell uses.
            let script = r#"
                import assert from 'node:assert/strict';
                import { pathToFileURL } from 'node:url';
                const { grantOutcome, sendOutcome, runSend } = await import(pathToFileURL(process.argv[1]));
                const response = JSON.parse(process.argv[2]);
                const route = process.argv[3];
                const message = 'Enable Codex native mode under Write mode to use this shared server.';
                const readOutcome = data => route === 'send' ? sendOutcome(data, 'resume') : grantOutcome(data);
                assert.deepEqual(readOutcome(response), { kind: 'error', tone: 'err', message });
                assert.equal(String(readOutcome(response).message), message);
                const calls = [];
                const flow = await runSend({ target: 'shared', mode: route === 'send' ? 'resume' : 'tmux',
                    consented: false, prompt: 'fixture prompt', post: async url => { calls.push(url); return response; } });
                assert.equal(flow.step, route === 'send' ? 'send' : 'grant');
                assert.equal(flow.outcome.message, message);
                assert.equal(flow.consented, false);
                assert.deepEqual(calls, [`/api/${route}?target=shared`]);
                // The former object-shaped error loses the visible message in
                // these actual consumers, so the string assertion is material.
                const incompatible = { ok: false, error: { code: response.code, message } };
                assert.equal(String(readOutcome(incompatible).message), '[object Object]');
            "#;
            let module = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../claude-replay-html/src/html/shared/control-protocol.js");
            let result = std::process::Command::new("node")
                .args(["--input-type=module", "--eval", script])
                .arg(&module)
                .arg(body.to_string())
                .arg(route)
                .output();
            let output = match result {
                Ok(output) => output,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    eprintln!("skip: no `node` on PATH for {route} legacy consumer verification");
                    return;
                }
                Err(error) => panic!(
                    "Run legacy {route} consumer with {}: {error}",
                    module.display()
                ),
            };
            assert!(
                output.status.success(),
                "Legacy {route} consumer rejected the real route response:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        };
        assert_shared_refusal(crate::control::send_route(&shared, &request), "send");
        let consent_request = claude_replay_html::Request {
            name: "api/consent",
            ..request
        };
        assert_shared_refusal(
            crate::control::consent_route(
                &shared,
                &consent_request,
                &std::sync::Mutex::new(crate::control::Attempts::default()),
            ),
            "consent",
        );
        let injection_reply = crate::control::send_tmux(&shared, &sid, "fixture prompt");
        assert_eq!(injection_reply["code"], "shared_runtime_required");
        assert!(injection_reply["error"].is_string());

        // The shared policy targets Codex rather than denying every legacy agent.
        let claude_sid = "76dd16b2-c492-4285-bef0-5198f4064517";
        let claude_project = claude_store.join("fixture-project");
        std::fs::create_dir_all(&claude_project)
            .expect("Create the isolated Claude fixture project");
        let user = json!({
            "sessionId":claude_sid,"type":"user",
            "cwd":scratch.join("claude-project"),"timestamp":"2026-01-01T00:00:00Z",
            "message":{"role":"user","content":"fixture history"}
        });
        std::fs::write(
            claude_project.join(format!("{claude_sid}.jsonl")),
            format!("{user}\n"),
        )
        .expect("Write the isolated Claude fixture history");
        let claude_target = shared
            .resolve_send(claude_sid)
            .expect("Shared Codex mode preserves legacy Claude send eligibility");
        assert_eq!(claude_target.agent, Agent::CLAUDE);
        assert_eq!(
            crate::control::resume_command(&claude_target, "fixture prompt")
                .unwrap()
                .0,
            "claude"
        );
        std::fs::remove_dir_all(&scratch).unwrap_or_else(|error| {
            panic!(
                "Remove isolated legacy send fixture {}: {error}",
                scratch.display()
            )
        });
    }

    /// #133 tmux slice — the §3.1 refusal ladder (pure): only a live, PROVEN, in-tmux,
    /// claude/codex link resolves to an injectable target. Each failure is its OWN reason,
    /// and an UNPROVEN link (the cwd guess) is refused BEFORE its pane is ever revealed.
    #[test]
    fn tmux_injection_requires_a_live_proven_tmux_link() {
        let tmux_target_from = |agent, link: &SendLink| {
            pane_target_from(agent, link).map(|(pid, addr)| match addr {
                PaneAddr::Tmux { sock, pane } => (pid, sock, pane),
                other => panic!("not a tmux pane: {other:?}"),
            })
        };
        let tmux = |confirmed: bool, in_tmux: bool| SendLink {
            pid: Some(777),
            pane: in_tmux.then(|| PaneAddr::Tmux {
                sock: Some("knack".into()),
                pane: "%3".into(),
            }),
            confirmed,
            named: false,
        };

        // The happy path: live + proven + in tmux + a driven agent.
        assert_eq!(
            tmux_target_from(Agent::CLAUDE, &tmux(true, true)),
            Ok((777, Some("knack".into()), "%3".into()))
        );
        // An agent with no verified drive shape is refused first.
        assert_eq!(
            tmux_target_from(Agent::QODERWORK, &tmux(true, true)),
            Err(SendRefusal::UnsupportedAgent)
        );
        // Not live (no pid) → resume territory, not injection.
        assert_eq!(
            tmux_target_from(Agent::CLAUDE, &SendLink::default()),
            Err(SendRefusal::SessionNotLive)
        );
        // Live but the link is a cwd GUESS → refuse (never inject on a heuristic).
        assert_eq!(
            tmux_target_from(Agent::CODEX, &tmux(false, true)),
            Err(SendRefusal::UnprovenLink)
        );
        // Live and proven, but not in tmux (a bare tty / screen) → nothing to inject into.
        assert_eq!(
            tmux_target_from(Agent::CLAUDE, &tmux(true, false)),
            Err(SendRefusal::NotInTmux)
        );
    }

    /// #133 constraint 2 (pure) — the sibling rule BOTH send paths share: a project is "busy"
    /// for the target when a DIFFERENT session in the same cwd is live. Used to refuse a
    /// resume (would fork live work) and to suppress an injection (can't tell which drives it).
    #[test]
    fn a_live_sibling_in_the_same_project_is_detected() {
        let cwd_of = |s: &str| match s {
            "a" | "b" => Some("/proj".to_string()),
            "far" => Some("/other".to_string()),
            _ => None,
        };
        let link = |pid: Option<u32>| SendLink {
            pid,
            ..Default::default()
        };
        let mut links: HashMap<String, SendLink> = HashMap::new();
        links.insert("a".into(), link(Some(1))); // the target, live (an inject candidate)
        links.insert("b".into(), link(None)); // a quiet sibling

        // Only the target is live in /proj → no other-live sibling.
        assert!(!project_has_other_live(
            "a",
            Some("/proj"),
            &links,
            cwd_of,
            |_| None
        ));
        // A second live session appears in the same project → other-live is true for BOTH,
        // so neither is injectable (ambiguous which drives the project — refuse, don't guess).
        links.insert("b".into(), link(Some(2)));
        assert!(project_has_other_live(
            "a",
            Some("/proj"),
            &links,
            cwd_of,
            |_| None
        ));
        assert!(project_has_other_live(
            "b",
            Some("/proj"),
            &links,
            cwd_of,
            |_| None
        ));
        // A live session in a DIFFERENT project does not count.
        links.insert("far".into(), link(Some(3)));
        links.insert("b".into(), link(None));
        assert!(!project_has_other_live(
            "a",
            Some("/proj"),
            &links,
            cwd_of,
            |_| None
        ));
        // A target with no cwd can have no project siblings.
        assert!(!project_has_other_live("a", None, &links, cwd_of, |_| None));
    }

    /// #133 resume shapes (verified against agent-jdi): claude resumes the SAME id with `-p`
    /// and skip-permissions; codex resumes by id; other agents have no shape.
    #[test]
    fn resume_command_shapes_match_the_agents() {
        let claude = SendTarget {
            sid: "sid-x".into(),
            agent: Agent::CLAUDE,
            cwd: None,
        };
        let (prog, args) = crate::control::resume_command(&claude, "do the thing").unwrap();
        assert_eq!(prog, "claude");
        assert!(args.windows(2).any(|w| w == ["--resume", "sid-x"]));
        assert!(args.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert_eq!(args.last().unwrap(), "do the thing");
        let codex = SendTarget {
            agent: Agent::CODEX,
            sid: "rollout-2026-01-01T00-00-00-9ff12aca-681c-48c2-a1d9-61f777c795e1".into(),
            ..claude
        };
        let (prog, args) = crate::control::resume_command(&codex, "go").unwrap();
        assert_eq!(prog, "codex");
        assert_eq!(
            &args[..3],
            &["exec", "resume", "9ff12aca-681c-48c2-a1d9-61f777c795e1"]
        );
        assert_eq!(args.last().unwrap(), "go");
    }

    /// #s251: the prompt follows `--` in both shapes, so one that starts with "-" (a list item,
    /// "-v please") arrives as the prompt. Measured without it: `claude -p "-v please"` printed
    /// the version and exited 0, and codex refused `-v` as an unexpected argument.
    #[test]
    fn a_dash_leading_prompt_resumes_as_the_prompt() {
        let claude = SendTarget {
            sid: "sid-x".into(),
            agent: Agent::CLAUDE,
            cwd: None,
        };
        let codex = SendTarget {
            sid: "9ff12aca-681c-48c2-a1d9-61f777c795e1".into(),
            agent: Agent::CODEX,
            cwd: None,
        };
        for target in [&claude, &codex] {
            for prompt in ["-v please", "- a list item", "--help", "-"] {
                let (_, args) = crate::control::resume_command(target, prompt).unwrap();
                assert_eq!(
                    &args[args.len() - 2..],
                    &["--", prompt],
                    "{} resumes {prompt:?} as its prompt",
                    target.agent.label()
                );
                assert_eq!(args.iter().filter(|a| *a == "--").count(), 1);
            }
        }
    }

    /// #s251: what a Codex resume refuses before anything runs — a prompt of just "-", which
    /// codex reads as "take the prompt from stdin" even after `--`, and a row key with no thread
    /// id, named for what is missing rather than "no resume shape". Neither spawns a process.
    #[test]
    fn a_codex_resume_refuses_a_bare_dash_and_a_key_with_no_thread_id() {
        let codex = SendTarget {
            sid: "9ff12aca-681c-48c2-a1d9-61f777c795e1".into(),
            agent: Agent::CODEX,
            cwd: None,
        };
        let why = crate::control::spawn_resume(&codex, "-")
            .unwrap_err()
            .to_string();
        assert!(why.contains("standard input"), "{why}");
        let keyless = SendTarget {
            sid: "not-a-native-id".into(),
            ..codex
        };
        let why = crate::control::spawn_resume(&keyless, "go on")
            .unwrap_err()
            .to_string();
        assert!(why.contains("names no thread id"), "{why}");
        assert!(why.contains("not-a-native-id"), "{why}");
    }

    /// #s246: both a bare UUID and a rollout row resume the same native thread. An
    /// unrecognized key must never reach the CLI, where it can start another thread.
    #[test]
    fn codex_resume_requires_a_native_uuid() {
        let native = "9ff12aca-681c-48c2-a1d9-61f777c795e1";
        for sid in [
            native.to_string(),
            format!("rollout-2026-01-01T00-00-00-{native}"),
        ] {
            let target = SendTarget {
                sid,
                agent: Agent::CODEX,
                cwd: None,
            };
            let (_, arguments) = crate::control::resume_command(&target, "fixture prompt").unwrap();
            assert_eq!(arguments[2], native);
        }
        for sid in ["", "not-a-native-id", "rollout-2026-01-01T00-00-00-invalid"] {
            let target = SendTarget {
                sid: sid.into(),
                agent: Agent::CODEX,
                cwd: None,
            };
            assert!(crate::control::resume_command(&target, "fixture prompt").is_none());
        }
    }

    /// #153, the regression that matters: an `Index` writes its hide list ONLY under the
    /// state directory it was CONSTRUCTED with — never one the ambient environment names.
    ///
    /// The bug this pins: `set_ignore` used to resolve `state_dir()` at save time, so the
    /// hide/unhide pair below (it is the shape of a real test in this very file) persisted an
    /// empty list over the developer's own `~/.local/state/…/ignored.json`. Reproduced from a
    /// clean machine: `HOME=<scratch> cargo test -p claude-monitor --lib` left exactly one
    /// file behind, `.local/state/agent-monitor/ignored.json`, two bytes, `[]`.
    ///
    /// The assertion is deliberately two-sided. Writing to the right place is half of it; the
    /// other half is that NOTHING lands anywhere else, which is what a captured path buys and
    /// an ambient one cannot.
    #[test]
    fn an_index_writes_its_hide_list_only_where_it_was_constructed() {
        let base = std::env::temp_dir().join(format!("cm-hide-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mine = base.join("mine");
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();

        // The environment points at `elsewhere` — standing in for the developer's real state
        // dir. The index is told `mine`. What the index was TOLD must win.
        let _env = StateEnv::set(&elsewhere);
        let idx = Index::new(base.join("cache"), mine.clone(), Vec::new());

        idx.set_ignore("p:/some/project", true);
        assert_eq!(
            std::fs::read_to_string(mine.join("ignored.json")).unwrap(),
            r#"["p:/some/project"]"#,
            "the hide goes to the constructed state dir"
        );
        assert!(
            !elsewhere.join("ignored.json").exists(),
            "and nothing at all reaches the ambient one"
        );

        // Unhiding back to empty is the exact sequence that wrote `[]` over a live list.
        idx.set_ignore("p:/some/project", false);
        assert_eq!(
            std::fs::read_to_string(mine.join("ignored.json")).unwrap(),
            "[]"
        );
        assert!(
            !elsewhere.join("ignored.json").exists(),
            "emptying the list still writes only where the index was told to"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #197 migration (the case the owner asked for): a hide list that exists ONLY at the old
    /// cache location is adopted into the STATE dir, and the set survives from there alone — an
    /// existing user re-hides nothing. The old copy is left in place so a downgrade is safe.
    ///
    /// #154 moved this out of `Index::new` and into an explicit startup step, so the test now
    /// drives the function that actually migrates.
    #[test]
    fn the_hide_list_migrates_from_cache_to_state() {
        let d = std::env::temp_dir().join(format!("cm-hide-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state_dir = d.join("state");
        let legacy = d.join("cache").join("ignored.json");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        // A user who hid a project and a session under the old (cache) location:
        std::fs::write(&legacy, r#"["p:/a","s:sid-1"]"#).unwrap();

        migrate_hide_list(&state_dir, std::slice::from_ref(&legacy)).unwrap();
        let want: BTreeSet<String> = ["p:/a".to_string(), "s:sid-1".to_string()]
            .into_iter()
            .collect();
        assert_eq!(
            read_ignored(&state_dir.join("ignored.json")).unwrap(),
            Some(want.clone()),
            "the cache-only list is adopted into the state dir"
        );
        assert!(legacy.exists(), "the cache copy is left for a downgrade");

        // It is ONCE. A state file that exists wins over every candidate, so a later
        // migration cannot resurrect entries the user has since removed.
        save_ignored(&state_dir.join("ignored.json"), &BTreeSet::new()).unwrap();
        migrate_hide_list(&state_dir, std::slice::from_ref(&legacy)).unwrap();
        assert_eq!(
            read_ignored(&state_dir.join("ignored.json")).unwrap(),
            Some(BTreeSet::new()),
            "an existing state file is never overwritten by a legacy copy"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #154: the bug. A second monitor under its OWN cache root shares the state dir but has no
    /// legacy list of its own — so a migration that only looked at that root concluded there was
    /// nothing to migrate, started empty, and its first hide-then-unhide persisted `[]` over the
    /// shared state path, losing a list it had never read.
    ///
    /// The fix is the second candidate: the machine's env-free default cache location, where the
    /// entries actually are. Passing the candidates in is what keeps this test hermetic — nothing
    /// here resolves `~/.cache`, exactly as #153 stopped anything resolving `~/.local/state`.
    #[test]
    fn a_second_monitor_migrates_from_the_machine_default_not_its_own_root() {
        let d = std::env::temp_dir().join(format!("cm-second-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let state_dir = d.join("state");
        // The machine's real hide list, at the DEFAULT cache location.
        let default_cache = d.join("default-cache").join("ignored.json");
        std::fs::create_dir_all(default_cache.parent().unwrap()).unwrap();
        std::fs::write(&default_cache, r#"["p:/kept","s:sid-kept"]"#).unwrap();
        // This instance's own root — fresh, and therefore empty.
        let own = d.join("own-cache").join("ignored.json");
        std::fs::create_dir_all(own.parent().unwrap()).unwrap();

        // THE BUG, stated first: with only its own root to look at, the migration finds nothing
        // and the state file stays absent — which is how an instance started empty and then
        // persisted that emptiness over a list it had never read.
        migrate_hide_list(&state_dir, std::slice::from_ref(&own)).unwrap();
        assert_eq!(
            read_ignored(&state_dir.join("ignored.json")).unwrap(),
            None,
            "its own fresh root has nothing to offer — this is the state the bug started from"
        );

        // THE FIX: the machine's env-free default is the second candidate.
        migrate_hide_list(&state_dir, &[own.clone(), default_cache]).unwrap();
        let got = read_ignored(&state_dir.join("ignored.json")).unwrap();
        assert_eq!(
            got,
            Some(
                ["p:/kept".to_string(), "s:sid-kept".to_string()]
                    .into_iter()
                    .collect()
            ),
            "the second monitor finds the list where it actually lives"
        );

        // And the index built afterwards sees it — which is the whole point: the next hide or
        // unhide now writes a SUPERSET of what was there, not an empty list over the top of it.
        let idx = Index::new(d.join("own-cache"), state_dir.clone(), Vec::new());
        idx.set_ignore("p:/added", true);
        let after = read_ignored(&state_dir.join("ignored.json"))
            .unwrap()
            .unwrap();
        assert!(
            after.contains("p:/kept") && after.contains("s:sid-kept") && after.contains("p:/added"),
            "the migrated entries survive the next toggle: {after:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #197: a MALFORMED or unreadable hide list is reported and never silently read as
    /// "nothing hidden" — the difference `read_ignored` draws between absent (Ok(None)) and
    /// broken (Err). An absent file is the normal first run.
    #[test]
    fn a_broken_hide_list_is_an_error_not_an_empty_set() {
        let d = std::env::temp_dir().join(format!("cm-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let absent = d.join("absent.json");
        let broken = d.join("broken.json");
        std::fs::write(&broken, "{ this is not a json array").unwrap();

        assert!(
            matches!(read_ignored(&absent), Ok(None)),
            "absent is not an error"
        );
        assert!(
            read_ignored(&broken).is_err(),
            "malformed is an error, not empty"
        );
        // #154: a broken STATE file is never migrated OVER. Overwriting it with a legacy copy
        // would silently discard whatever it holds — the file is unreadable, not known-empty.
        let broken_state = d.join("broken-state");
        std::fs::create_dir_all(&broken_state).unwrap();
        std::fs::write(broken_state.join("ignored.json"), "{ not an array").unwrap();
        let good_legacy = d.join("good.json");
        std::fs::write(&good_legacy, r#"["p:/keep"]"#).unwrap();
        migrate_hide_list(&broken_state, std::slice::from_ref(&good_legacy))
            .expect("the state dir's own file is the one that counts");
        assert_eq!(
            std::fs::read_to_string(broken_state.join("ignored.json")).unwrap(),
            "{ not an array",
            "a broken state file is left exactly as it was, for a human to fix"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An index for the hide list's own cases (#s1423): a state folder in scratch, holding `list`,
    /// and no store or process of this machine's.
    fn hide_list_index(case: &str, list: &str) -> (PathBuf, StateEnv, Index) {
        let base = std::env::temp_dir().join(format!("cm-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let env = StateEnv::set(base.join("state"));
        std::fs::create_dir_all(base.join("state")).unwrap();
        std::fs::write(base.join("state").join("ignored.json"), list).unwrap();
        let idx = Index::new(base.join("cache"), base.join("state"), Vec::new())
            .with_stores(Vec::new())
            .without_process_probes()
            .without_writes();
        (base, env, idx)
    }

    /// The hide entries the assembled list shows. With no session, every entry is one that no row
    /// stands for.
    fn listed_hides(idx: &Index) -> Vec<String> {
        let snapshot = idx.state.lock().unwrap().snapshot.clone();
        let answer: Value = serde_json::from_str(&snapshot).unwrap();
        answer["hiddenUnlisted"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| entry["ignoreKey"].as_str().unwrap().to_string())
            .collect()
    }

    fn hide_set(idx: &Index) -> Vec<String> {
        idx.state.lock().unwrap().ignored.iter().cloned().collect()
    }

    /// #s1423: a hide or a restore over a list that cannot be read changes neither the file nor
    /// the set in memory, and says so, naming the file.
    #[test]
    fn a_hide_list_that_cannot_be_read_is_not_saved_over() {
        let (base, _env, idx) = hide_list_index("hide-refused", r#"["p:/a"]"#);
        let list = base.join("state").join("ignored.json");
        idx.sessions_json(|_| {});
        for broken in [r#"["p:/a","p:/kept""#, r#"{"p:/kept":true}"#] {
            std::fs::write(&list, broken).unwrap();
            for (key, add) in [("p:/b", true), ("p:/a", false)] {
                let said: Value = serde_json::from_str(&idx.set_ignore(key, add)).unwrap();
                assert_eq!(said["ok"], false, "{said}");
                let error = said["error"].as_str().unwrap_or_default();
                assert!(error.contains(&list.display().to_string()), "{said}");
                assert_eq!(std::fs::read_to_string(&list).unwrap(), broken);
                assert_eq!(hide_set(&idx), ["p:/a"]);
                assert_eq!(listed_hides(&idx), ["p:/a"]);
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1423: a hide or a restore that cannot be saved is not made, in the file or in memory, and
    /// says so, naming the folder.
    #[test]
    fn a_hide_that_cannot_be_saved_is_not_made() {
        let (base, _env, idx) = hide_list_index("hide-unsaved", r#"["p:/a"]"#);
        let list = base.join("state").join("ignored.json");
        let file = || std::fs::read_to_string(&list).unwrap();
        // A folder where the new file would go: the write fails, whoever runs the test.
        let new_file = format!("ignored.json.{}.new", std::process::id());
        let in_the_way = base.join("state").join(&new_file);
        std::fs::create_dir(&in_the_way).unwrap();
        idx.sessions_json(|_| {});
        // An entry from outside is the file's, and the list shows it all the same.
        let held = r#"["p:/a","p:/outside"]"#;
        std::fs::write(&list, held).unwrap();
        for (key, add) in [("p:/b", true), ("p:/a", false)] {
            let said: Value = serde_json::from_str(&idx.set_ignore(key, add)).unwrap();
            assert_eq!(said["ok"], false, "{said}");
            let error = said["error"].as_str().unwrap_or_default();
            assert!(error.contains("can't be saved"), "{said}");
            let folder = format!("the folder {} can be", base.join("state").display());
            assert!(error.contains(&folder), "{said}");
            assert_eq!(file(), held);
            assert_eq!(hide_set(&idx), ["p:/a", "p:/outside"]);
            assert_eq!(listed_hides(&idx), ["p:/a", "p:/outside"]);
        }

        // With the file gone, an entry in memory alone is not said to be hidden, and stays.
        std::fs::remove_file(&list).unwrap();
        let said: Value = serde_json::from_str(&idx.set_ignore("p:/a", true)).unwrap();
        assert_eq!(said["ok"], false, "{said}");
        assert_eq!(hide_set(&idx), ["p:/a", "p:/outside"]);
        std::fs::write(&list, held).unwrap();

        // The move of an older list into the state dir says it could not, and goes on.
        let other = base.join("other-state");
        std::fs::create_dir_all(other.join(&new_file)).unwrap();
        let legacy = base.join("legacy.json");
        std::fs::write(&legacy, r#"["p:/old"]"#).unwrap();
        let moved = migrate_hide_list(&other, std::slice::from_ref(&legacy));
        assert!(
            matches!(moved, Err(HideListTrouble::Unsaved(..))),
            "{moved:?}"
        );
        assert!(!other.join("ignored.json").exists());

        std::fs::remove_dir(&in_the_way).unwrap();
        let said: Value = serde_json::from_str(&idx.set_ignore("p:/b", true)).unwrap();
        assert_eq!(said["ok"], true, "{said}");
        assert_eq!(file(), r#"["p:/a","p:/b","p:/outside"]"#);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Scratch for the older list's cases (#s1426): an older hide list in a cache folder, holding
    /// `list`, and a state folder with no file.
    fn older_list_scratch(case: &str, list: &str) -> (PathBuf, StateEnv, PathBuf) {
        let base = std::env::temp_dir().join(format!("cm-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let env = StateEnv::set(base.join("state"));
        std::fs::create_dir_all(base.join("state")).unwrap();
        std::fs::create_dir_all(base.join("older")).unwrap();
        let older = base.join("older").join("ignored.json");
        std::fs::write(&older, list).unwrap();
        (base, env, older)
    }

    /// The start as `main` makes it (#s1426): the move, and an index given what it came to, with no
    /// store or process of this machine's.
    fn started(base: &Path, candidates: &[PathBuf]) -> Index {
        let moved = migrate_hide_list(&base.join("state"), candidates);
        Index::new(base.join("cache"), base.join("state"), Vec::new())
            .with_stores(Vec::new())
            .without_process_probes()
            .without_writes()
            .with_hide_list_move(moved, candidates)
    }

    fn scan_now(idx: &Index) {
        idx.native_sessions_changed();
        idx.sessions_json(|_| {});
    }

    fn ignore_said(idx: &Index, key: &str, add: bool) -> Value {
        serde_json::from_str(&idx.set_ignore(key, add)).unwrap()
    }

    /// #s1426: a move that failed because the state folder could not take the new file is tried
    /// again before a hide or a restore, which changes nothing until it goes through. The older
    /// entries are then kept.
    #[test]
    fn an_older_hide_list_that_could_not_be_saved_is_moved_later() {
        let (base, _env, older) = older_list_scratch("older-unsaved", r#"["p:/old"]"#);
        let list = base.join("state").join("ignored.json");
        // A folder where the new file would go: the write fails, whoever runs the test.
        let in_the_way = base
            .join("state")
            .join(format!("ignored.json.{}.new", std::process::id()));
        std::fs::create_dir(&in_the_way).unwrap();
        let idx = started(&base, std::slice::from_ref(&older));
        scan_now(&idx);
        for (key, add) in [("p:/b", true), ("p:/old", false)] {
            let said = ignore_said(&idx, key, add);
            assert_eq!(said["ok"], false, "{said}");
            let error = said["error"].as_str().unwrap_or_default();
            assert!(error.contains("can't be saved"), "{said}");
            let folder = format!("the folder {} can be", base.join("state").display());
            assert!(error.contains(&folder), "{said}");
            assert!(!list.exists(), "nothing written");
            assert!(hide_set(&idx).is_empty());
        }

        std::fs::remove_dir(&in_the_way).unwrap();
        let said = ignore_said(&idx, "p:/b", true);
        assert_eq!(said["ok"], true, "{said}");
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            r#"["p:/b","p:/old"]"#
        );
        assert_eq!(listed_hides(&idx), ["p:/b", "p:/old"]);

        // Moved, so the older place is not looked at again, though the state file is taken away.
        std::fs::write(&older, r#"["p:/later"]"#).unwrap();
        std::fs::remove_file(&list).unwrap();
        scan_now(&idx);
        let again = ignore_said(&idx, "p:/c", true);
        assert_eq!(again["ok"], true, "{again}");
        assert_eq!(hide_set(&idx), ["p:/b", "p:/c", "p:/old"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1426: the same with an older file that could not be read, then mended. No other candidate
    /// is taken in its place, and the refusal names it.
    #[test]
    fn an_older_hide_list_that_could_not_be_read_is_moved_once_mended() {
        let broken = r#"["p:/old""#;
        let (base, _env, older) = older_list_scratch("older-unread", broken);
        let list = base.join("state").join("ignored.json");
        let second = base.join("second.json");
        std::fs::write(&second, r#"["p:/second"]"#).unwrap();
        let idx = started(&base, &[older.clone(), second]);
        scan_now(&idx);
        let refused = ignore_said(&idx, "p:/b", true);
        assert_eq!(refused["ok"], false, "{refused}");
        let error = refused["error"].as_str().unwrap_or_default();
        assert!(error.contains("can't be read"), "{refused}");
        assert!(error.contains(&older.display().to_string()), "{refused}");
        assert!(!list.exists(), "nothing written");
        assert_eq!(std::fs::read_to_string(&older).unwrap(), broken);
        assert!(hide_set(&idx).is_empty());

        std::fs::write(&older, r#"["p:/old"]"#).unwrap();
        let mended = ignore_said(&idx, "p:/b", true);
        assert_eq!(mended["ok"], true, "{mended}");
        assert_eq!(
            std::fs::read_to_string(&list).unwrap(),
            r#"["p:/b","p:/old"]"#
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1426: a scan alone makes a move that is owed, and the entries are in force with no
    /// restart. A state folder that was no folder at the start counts as owed too.
    #[test]
    fn an_older_hide_list_owed_is_moved_by_a_scan() {
        let (base, _env, older) = older_list_scratch("older-scan", r#"["p:/old"]"#);
        let state = base.join("state");
        std::fs::remove_dir(&state).unwrap();
        std::fs::write(&state, "in the way").unwrap();
        let idx = started(&base, std::slice::from_ref(&older));
        scan_now(&idx);
        assert!(listed_hides(&idx).is_empty());

        std::fs::remove_file(&state).unwrap();
        scan_now(&idx);
        assert_eq!(listed_hides(&idx), ["p:/old"]);
        let list = state.join("ignored.json");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), r#"["p:/old"]"#);

        std::fs::write(&older, r#"["p:/later"]"#).unwrap();
        std::fs::remove_file(&list).unwrap();
        scan_now(&idx);
        assert!(!list.exists(), "not moved a second time");
        assert_eq!(listed_hides(&idx), ["p:/old"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1426: when nothing needed moving, a state file taken away does not bring an older list
    /// back, at a hide or at a scan: with one moved at the start, and with none there to move.
    #[test]
    fn with_nothing_owed_the_older_hide_list_is_not_looked_at_again() {
        for (case, at_start) in [("older-moved", r#"["p:/old"]"#), ("older-none", "[]")] {
            let (base, _env, older) = older_list_scratch(case, at_start);
            let list = base.join("state").join("ignored.json");
            let idx = started(&base, std::slice::from_ref(&older));
            std::fs::write(&older, r#"["p:/later"]"#).unwrap();
            let _ = std::fs::remove_file(&list);
            scan_now(&idx);
            assert!(!list.exists(), "{case}: a scan moves nothing");
            let said = ignore_said(&idx, "p:/b", true);
            assert_eq!(said["ok"], true, "{case}: {said}");
            assert!(!hide_set(&idx).contains(&"p:/later".to_string()), "{case}");
            let _ = std::fs::remove_dir_all(&base);
        }
    }

    /// #s1426: while a move is owed, a file that appears in the state folder is the one that
    /// counts, and an older file moved away owes nothing.
    #[test]
    fn a_move_owed_ends_with_a_state_file_or_with_no_older_one() {
        {
            let (base, _env, older) = older_list_scratch("older-theirs", "{ not an array");
            let list = base.join("state").join("ignored.json");
            let idx = started(&base, std::slice::from_ref(&older));
            std::fs::write(&list, r#"["p:/theirs"]"#).unwrap();
            scan_now(&idx);
            assert_eq!(listed_hides(&idx), ["p:/theirs"]);
            std::fs::write(&older, r#"["p:/old"]"#).unwrap();
            std::fs::remove_file(&list).unwrap();
            let added = ignore_said(&idx, "p:/b", true);
            assert_eq!(added["ok"], true, "{added}");
            assert_eq!(hide_set(&idx), ["p:/b", "p:/theirs"]);
            let _ = std::fs::remove_dir_all(&base);
        }

        // An older place that can't exist, its folder being a file, owes nothing either.
        {
            let (base, _env, older) = older_list_scratch("older-nowhere", r#"["p:/old"]"#);
            let nowhere = older.join("ignored.json");
            let idx = started(&base, &[nowhere, older]);
            assert_eq!(hide_set(&idx), ["p:/old"], "the next place is taken");
            assert_eq!(ignore_said(&idx, "p:/b", true)["ok"], true);
            let _ = std::fs::remove_dir_all(&base);
        }

        let (base, _env, older) = older_list_scratch("older-away", "{ not an array");
        let idx = started(&base, std::slice::from_ref(&older));
        std::fs::remove_file(&older).unwrap();
        let added = ignore_said(&idx, "p:/b", true);
        assert_eq!(added["ok"], true, "{added}");
        assert_eq!(hide_set(&idx), ["p:/b"]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1423: the file is read again before a hide or a restore, so what was put in it or taken
    /// out of it since the start stands.
    #[test]
    fn a_hide_keeps_what_was_done_to_the_file_from_outside() {
        let (base, _env, idx) = hide_list_index("hide-outside", r#"["p:/a","p:/b"]"#);
        let list = base.join("state").join("ignored.json");
        let file = || std::fs::read_to_string(&list).unwrap();
        idx.sessions_json(|_| {});

        std::fs::write(&list, r#"["p:/b","p:/outside"]"#).unwrap();
        idx.set_ignore("p:/c", true);
        assert_eq!(file(), r#"["p:/b","p:/c","p:/outside"]"#);
        assert_eq!(listed_hides(&idx), ["p:/b", "p:/c", "p:/outside"]);

        // A restore that changes nothing writes nothing, and the list still shows the file's.
        let by_hand = r#"[ "p:/z", "p:/b" ]"#;
        std::fs::write(&list, by_hand).unwrap();
        let said: Value = serde_json::from_str(&idx.set_ignore("p:/not-there", false)).unwrap();
        assert_eq!(said, json!({ "ok": true, "ignored": 2 }));
        assert_eq!(file(), by_hand);
        assert_eq!(listed_hides(&idx), ["p:/b", "p:/z"]);

        // With no file, the set in memory is what counts, and is saved whatever is pressed.
        std::fs::remove_file(&list).unwrap();
        idx.set_ignore("p:/d", true);
        assert_eq!(file(), r#"["p:/b","p:/d","p:/z"]"#);
        for (key, add) in [("p:/d", true), ("p:/not-there", false)] {
            std::fs::remove_file(&list).unwrap();
            idx.set_ignore(key, add);
            assert_eq!(file(), r#"["p:/b","p:/d","p:/z"]"#);
        }
        // An empty set makes no file: a file, even an empty one, says no older list is wanted.
        for key in ["p:/b", "p:/d", "p:/z"] {
            idx.set_ignore(key, false);
        }
        std::fs::remove_file(&list).unwrap();
        idx.set_ignore("p:/not-there", false);
        assert!(!list.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1423: a list that could not be read at the start is tried again at each scan, and is in
    /// force once it can be, with no restart. Read well once, a scan leaves the file alone.
    #[test]
    fn a_hide_list_mended_while_the_monitor_runs_is_in_force() {
        let (base, _env, idx) = hide_list_index("hide-mended", "{ not an array");
        let list = base.join("state").join("ignored.json");
        let scan = || {
            idx.native_sessions_changed();
            idx.sessions_json(|_| {});
        };
        scan();
        scan();
        assert!(listed_hides(&idx).is_empty());
        let said: Value = serde_json::from_str(&idx.set_ignore("p:/b", true)).unwrap();
        assert_eq!(said["ok"], false, "{said}");
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "{ not an array");

        std::fs::write(&list, r#"["p:/a"]"#).unwrap();
        scan();
        assert_eq!(listed_hides(&idx), ["p:/a"]);

        std::fs::write(&list, r#"["p:/later"]"#).unwrap();
        scan();
        assert_eq!(listed_hides(&idx), ["p:/a"], "not read at every scan");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1423: a save leaves the old file whole and moves a new one into its place, and a list that
    /// is a link stays one, its target written.
    #[cfg(unix)]
    #[test]
    fn a_hide_list_is_moved_into_place_and_a_link_stays_a_link() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (base, _env, idx) = hide_list_index("hide-link", r#"["p:/a"]"#);
        let state = base.join("state");
        let list = state.join("ignored.json");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        let is_link = |path: &Path| std::fs::symlink_metadata(path).unwrap().is_symlink();

        // A second name for the old file still holds the old list: it was not written in place.
        std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::hard_link(&list, base.join("held")).unwrap();
        idx.set_ignore("p:/b", true);
        assert_eq!(read(&base.join("held")), r#"["p:/a"]"#);
        assert_eq!(read(&list), r#"["p:/a","p:/b"]"#);
        let mode = std::fs::metadata(&list).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "who may read it stays as it was");
        assert_eq!(
            std::fs::read_dir(&state).unwrap().count(),
            1,
            "nothing is left beside it"
        );

        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let mine = elsewhere.join("mine.json");
        std::fs::write(&mine, r#"["p:/a"]"#).unwrap();
        std::fs::remove_file(&list).unwrap();
        symlink("../elsewhere/mine.json", &list).unwrap();
        idx.set_ignore("p:/c", true);
        assert!(is_link(&list));
        assert_eq!(read(&mine), r#"["p:/a","p:/c"]"#);

        // A link to a file that is not there yet is written through too.
        std::fs::remove_file(&mine).unwrap();
        idx.set_ignore("p:/d", true);
        assert!(is_link(&list));
        assert_eq!(read(&mine), r#"["p:/a","p:/c","p:/d"]"#);

        // And by the move of an older list into the state dir.
        let other = base.join("other-state");
        std::fs::create_dir_all(&other).unwrap();
        symlink(elsewhere.join("theirs.json"), other.join("ignored.json")).unwrap();
        let legacy = base.join("legacy.json");
        std::fs::write(&legacy, r#"["p:/old"]"#).unwrap();
        migrate_hide_list(&other, std::slice::from_ref(&legacy)).unwrap();
        assert!(is_link(&other.join("ignored.json")));
        assert_eq!(read(&elsewhere.join("theirs.json")), r#"["p:/old"]"#);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Format a `SystemTime` as the ISO-8601 UTC shape transcripts carry
    /// (`2026-08-08T10:00:00Z`) — the inverse of `time::epoch_secs` (civil_from_days).
    /// The fixtures need timestamps RELATIVE to real now: the activity clock is the
    /// content clock, and the two-bucket rule compares it against real time, so a
    /// hardcoded stamp ages out of `ACTIVE_WINDOW` and time-bombs the test.
    fn iso_utc(st: SystemTime) -> String {
        let e = st.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (days, rem) = (e.div_euclid(86_400), e.rem_euclid(86_400));
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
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
            (rem % 3600) / 60,
            rem % 60
        )
    }

    /// One env-configured fixture run covering the index end to end — a SINGLE test because
    /// env vars are process-global and these assertions share a store. Asserts: a row is
    /// born from the card pass alone (unvisited, no counters — R7/§3); growth is a two-scan
    /// mtime diff, with the FIRST sighting never claiming growth; and a meta stream
    /// appearing at the monitor root turns the row visited with folded counters.
    /// #s426: an index over chosen stores lists their sessions and none of this machine's, and
    /// with process probing off a scan reads no processes at all.
    #[test]
    fn antigravity_clock_uses_the_adapter_even_off_the_native_path() {
        let path = std::env::temp_dir().join(format!("cm-agy-clock-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"USER_INPUT","created_at":"2026-10-07T10:00:00Z"}"#,
                "\n",
                r#"{"type":"PLANNER_RESPONSE","created_at":"2026-10-07T10:00:06Z"}"#,
                "\n",
            ),
        )
        .unwrap();
        let start = metrics::parse_ts("2026-10-07T10:00:00Z").unwrap() as u64;
        assert_eq!(first_event_ts(&path, Agent::ANTIGRAVITY), Some(start));
        assert_eq!(last_event_ts(&path, Agent::ANTIGRAVITY), Some(start + 6));
        assert_eq!(first_event_ts(&path, Agent::CLAUDE), None);
        assert_eq!(last_event_ts(&path, Agent::CODEX), None);
        std::fs::remove_file(&path).unwrap();
    }

    /// #s1414: a hide outlives what it hid. A repository inside another one is hidden, then loses its
    /// `.git`: its session is filed under the outer one, and the entry has no row left to be taken off
    /// by. The index names each such entry, and no entry a group or a row carries.
    #[test]
    fn the_index_names_each_hide_that_no_row_stands_for() {
        let base = std::env::temp_dir().join(format!("cm-index-unlisted-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let inner = base.join("outer").join("inner");
        std::fs::create_dir_all(base.join("outer").join(".git")).unwrap();
        std::fs::create_dir_all(inner.join(".git")).unwrap();
        let store = base.join("claude").join("-outer-inner");
        std::fs::create_dir_all(&store).unwrap();
        let sid = "cccccccc-0000-4000-8000-000000001414";
        let ts = iso_utc(SystemTime::now() - Duration::from_secs(600));
        let line = json!({
            "sessionId": sid, "type": "user", "cwd": inner, "timestamp": ts,
            "message": { "role": "user", "content": "hello" },
        });
        std::fs::write(store.join(format!("{sid}.jsonl")), format!("{line}\n")).unwrap();
        // A fresh cache each time: what a restarted monitor reads of the folders as they are now.
        let read = |cache: &str, hide: &[&str]| -> Value {
            let idx = Index::new(base.join(cache), base.join("state"), Vec::new())
                .with_stores(vec![(Agent::CLAUDE, base.join("claude"))])
                .without_process_probes();
            idx.sessions_json(|_| {});
            for key in hide {
                idx.set_ignore(key, true);
            }
            serde_json::from_str(&idx.sessions_json(|_| {})).unwrap()
        };
        let project = format!("p:{}", inner.display());
        let row = format!("s:{sid}");

        let json = read("cache-1", &[&project, &row]);
        assert_eq!(json["groups"][0]["ignoreKey"], json!(project), "{json}");
        assert_eq!(json["ignoredCount"], 1);
        assert!(
            json.get("hiddenUnlisted").is_none(),
            "the group and the row each carry their own entry: {json}"
        );

        std::fs::remove_dir_all(inner.join(".git")).unwrap();
        let json = read("cache-2", &["a:Qoder", "s:gone", "odd"]);
        let outer = format!("p:{}", base.join("outer").display());
        assert_eq!(json["groups"][0]["ignoreKey"], json!(outer), "{json}");
        assert_eq!(
            json["hiddenUnlisted"],
            json!([
                { "ignoreKey": "a:Qoder", "kind": "agent", "label": "Qoder", "secondary": "" },
                { "ignoreKey": "odd", "kind": "other", "label": "odd", "secondary": "" },
                { "ignoreKey": project, "kind": "project", "label": "inner",
                  "secondary": tilde(&inner.display().to_string()) },
                { "ignoreKey": "s:gone", "kind": "session", "label": "gone", "secondary": "" },
            ]),
            "each entry with no row, and not the session's own, which has one: {json}"
        );
        assert_eq!(json["ignoredCount"], 1, "it counts sessions, as it did");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1059: an agent the monitor reads and finds no session for is named in the index, so the
    /// page can say it has none; an agent with a session is not, and neither is an agent a host did
    /// not choose. A folder that is there but holds nothing this version reads counts as none.
    #[test]
    fn the_index_names_each_agent_it_read_without_a_session() {
        let base = std::env::temp_dir().join(format!("cm-index-empty-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let claude = base.join("claude").join("-tmp-empty-repo");
        std::fs::create_dir_all(&claude).unwrap();
        let ts = iso_utc(SystemTime::now() - Duration::from_secs(600));
        std::fs::write(
            claude.join("cccccccc-0000-4000-8000-000000001059.jsonl"),
            format!(
                "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/empty-repo\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n"
            ),
        )
        .unwrap();
        // Qoder's folder is there and empty; Antigravity's brain holds a conversation folder with
        // no transcript this version reads; Codex, QoderWork and Qwenwork have no folder at all.
        std::fs::create_dir_all(base.join("qoder")).unwrap();
        std::fs::create_dir_all(base.join("agy").join("brain").join("conversation-1")).unwrap();
        std::env::set_var("CLAUDE_PROJECTS_DIR", base.join("claude"));
        std::env::set_var("QODER_PROJECTS_DIR", base.join("qoder"));
        std::env::set_var("QODERWORK_PROJECTS_DIR", base.join("qw"));
        std::env::set_var("QWENWORK_PROJECTS_DIR", base.join("qwen"));
        std::env::set_var("CODEX_HOME", base.join("codex"));
        std::env::remove_var("CODEX_SESSIONS_DIR");
        std::env::set_var("ANTIGRAVITY_CLI_HOME", base.join("agy"));
        let named = |json: &Value| {
            let mut names: Vec<String> = json["emptyAgents"]
                .as_array()
                .unwrap_or_else(|| panic!("the index names empty agents: {json}"))
                .iter()
                .map(|name| name.as_str().expect("each is a name").to_string())
                .collect();
            names.sort();
            names
        };

        let idx =
            Index::new(base.join("cache"), base.join("state"), Vec::new()).without_process_probes();
        let json: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        assert_eq!(
            named(&json),
            ["antigravity", "codex", "qoder", "qoderwork", "qwenwork"],
            "every agent read without a session, and not claude, which has one"
        );

        // A host's chosen stores: only the agents it chose are said.
        let hosted = Index::new(base.join("cache-2"), base.join("state"), Vec::new())
            .with_stores(vec![(Agent::ANTIGRAVITY, base.join("chosen-agy"))])
            .without_process_probes();
        let json: Value = serde_json::from_str(&hosted.sessions_json(|_| {})).unwrap();
        assert_eq!(named(&json), ["antigravity"]);

        std::env::remove_var("ANTIGRAVITY_CLI_HOME");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_index_over_chosen_stores_lists_them_alone_and_probes_nothing() {
        let base = std::env::temp_dir().join(format!("cm-index-stores-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let machine = base.join("machine-projects");
        let chosen = base.join("chosen-projects");
        std::env::set_var("CLAUDE_PROJECTS_DIR", &machine);
        std::env::set_var("QODERWORK_PROJECTS_DIR", base.join("qw"));
        std::env::set_var("QWENWORK_PROJECTS_DIR", base.join("qwen"));
        std::env::set_var("QODER_PROJECTS_DIR", base.join("qoder"));
        std::env::set_var("CODEX_HOME", base.join("codex"));
        let write = |store: &Path, sid: &str| {
            let proj = store.join("-tmp-chosen-repo");
            std::fs::create_dir_all(&proj).unwrap();
            let ts = iso_utc(SystemTime::now() - Duration::from_secs(600));
            std::fs::write(
                proj.join(format!("{sid}.jsonl")),
                format!(
                    "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/chosen-repo\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n"
                ),
            )
            .unwrap();
        };
        let on_machine = "aaaaaaaa-0000-4000-8000-000000000001";
        let in_chosen = "bbbbbbbb-0000-4000-8000-000000000002";
        write(&machine, on_machine);
        write(&chosen, in_chosen);
        let idx = Index::new(base.join("cache"), base.join("state"), Vec::new())
            .with_stores(vec![(Agent::CLAUDE, chosen.clone())])
            .without_process_probes();
        let json: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        let ids: Vec<String> = json["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap().clone())
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            ids,
            [in_chosen],
            "the chosen store's session, and not the machine's"
        );
        assert!(
            idx.state.lock().unwrap().procs_at.is_none(),
            "no process was read"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A scratch Claude store of `n` sessions, for #s939's counts.
    fn counted_store(base: &Path, n: usize) -> PathBuf {
        let store = base.join("projects");
        let proj = store.join("-tmp-counted-repo");
        std::fs::create_dir_all(&proj).unwrap();
        let ts = iso_utc(SystemTime::now() - Duration::from_secs(600));
        for i in 0..n {
            std::fs::write(
                proj.join(format!("dddddddd-0000-4000-8000-{i:012}.jsonl")),
                format!(
                    "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/counted-repo\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n"
                ),
            )
            .unwrap();
        }
        store
    }

    fn listed_ids(json: &str) -> Vec<String> {
        let v: Value = serde_json::from_str(json).unwrap();
        v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap().clone())
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    }

    /// #s939: the scan's count is read while the scan holds the state lock — `register` runs once
    /// per transcript inside the scan, so what it reads is the count mid-scan — and after the scan
    /// none is running and every transcript listed was gone through.
    #[test]
    fn the_scan_count_is_read_mid_scan_without_the_state_lock() {
        let base = std::env::temp_dir().join(format!("cm-index-count-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let store = counted_store(&base, 3);
        let idx = Index::new(base.join("cache"), base.join("state"), vec![Agent::CLAUDE])
            .with_stores(vec![(Agent::CLAUDE, store)])
            .without_process_probes()
            .with_scan_heartbeat(Duration::ZERO, Duration::from_millis(10), |_| {});
        assert_eq!(
            idx.scan_progress(),
            ScanProgress {
                scanning: false,
                done: 0,
                total: 0,
                seconds: 0
            },
            "before any scan"
        );
        let seen = std::sync::Mutex::new(Vec::new());
        let json = idx.sessions_json(|_| {
            let now = idx.scan_progress();
            assert!(
                idx.state.try_lock().is_err(),
                "read while the scan holds the lock"
            );
            seen.lock()
                .unwrap()
                .push((now.scanning, now.done, now.total));
        });
        assert_eq!(
            *seen.lock().unwrap(),
            [(true, 0, 3), (true, 1, 3), (true, 2, 3)]
        );
        let after = idx.scan_progress();
        assert_eq!((after.scanning, after.done, after.total), (false, 3, 3));
        assert_eq!(listed_ids(&json).len(), 3, "{json}");
        let reply: Value = serde_json::from_str(&after.to_json()).unwrap();
        assert_eq!(
            reply,
            json!({ "scanning": false, "done": 3, "total": 3, "seconds": after.seconds })
        );
        // A later scan counts afresh, and the rows are the same rows in the same order.
        idx.native_sessions_changed();
        let again = idx.sessions_json(|_| {});
        assert_eq!(listed_ids(&again), listed_ids(&json));
        let after = idx.scan_progress();
        assert_eq!((after.scanning, after.done, after.total), (false, 3, 3));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s939: the first scan's heartbeat. Past its threshold (0 here) it writes the count, and a
    /// closing line when the scan ends; a quick first scan under the default threshold writes
    /// nothing; and a scan after the first writes nothing, even past the threshold. `register` holds
    /// the scan (bounded) until the sink has a count line, so the case does not race the scan.
    #[test]
    fn the_first_scan_says_how_far_it_has_got_and_no_later_one_does() {
        let base = std::env::temp_dir().join(format!("cm-index-beat-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let store = counted_store(&base, 2);
        type Lines = std::sync::Arc<(std::sync::Mutex<Vec<String>>, std::sync::Condvar)>;
        let sink = |lines: &Lines| {
            let lines = lines.clone();
            move |line: &str| {
                lines.0.lock().unwrap().push(line.to_string());
                lines.1.notify_all();
            }
        };
        let lines: Lines = Default::default();
        let idx = Index::new(base.join("cache"), base.join("state"), vec![Agent::CLAUDE])
            .with_stores(vec![(Agent::CLAUDE, store.clone())])
            .without_process_probes()
            .with_scan_heartbeat(Duration::ZERO, Duration::from_millis(10), sink(&lines));
        let counted = |l: &String| {
            l.starts_with("agent-monitor: indexing sessions: ") && l.contains(" of 2 (")
        };
        idx.sessions_json(|_| {
            let held = lines.0.lock().unwrap();
            let (held, _) = lines
                .1
                .wait_timeout_while(held, Duration::from_secs(10), |l| !l.iter().any(counted))
                .unwrap();
            assert!(held.iter().any(counted), "a count line mid-scan: {held:?}");
        });
        let first = lines.0.lock().unwrap().clone();
        assert!(first.iter().any(counted), "{first:?}");
        let last = first.last().unwrap();
        assert!(
            last.starts_with("agent-monitor: indexed 2 sessions in ") && last.ends_with(" s"),
            "the closing line ends it: {first:?}"
        );
        assert_eq!(
            first.iter().filter(|l| l.contains("indexed")).count(),
            1,
            "{first:?}"
        );
        // A later scan, past the same threshold, says nothing.
        idx.native_sessions_changed();
        idx.sessions_json(|_| {});
        assert_eq!(
            *lines.0.lock().unwrap(),
            first,
            "a later scan writes nothing"
        );

        // A quick first scan under the default threshold writes nothing.
        let quiet: Lines = Default::default();
        let idx = Index::new(base.join("cache2"), base.join("state"), vec![Agent::CLAUDE])
            .with_stores(vec![(Agent::CLAUDE, store)])
            .without_process_probes()
            .with_scan_heartbeat(SCAN_HEARTBEAT_AFTER, SCAN_HEARTBEAT_EVERY, sink(&quiet));
        idx.sessions_json(|_| {});
        assert!(
            quiet.0.lock().unwrap().is_empty(),
            "{:?}",
            quiet.0.lock().unwrap()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s819: `agent-monitor relay` scans beside a live monitor, so its index writes nothing under
    /// the cache root. The same scan with writes on makes the cost ledger's entries and the state
    /// dumps there, which is what makes the empty root mean something.
    #[test]
    fn an_index_without_writes_leaves_the_cache_root_as_it_was() {
        let base = std::env::temp_dir().join(format!("cm-index-nowrite-{}", std::process::id()));
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let store = base.join("projects");
        let proj = store.join("-tmp-nowrite-repo");
        std::fs::create_dir_all(&proj).unwrap();
        let ts = iso_utc(SystemTime::now() - Duration::from_secs(600));
        std::fs::write(
            proj.join("cccccccc-0000-4000-8000-000000000003.jsonl"),
            format!(
                "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/nowrite-repo\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n{{\"type\":\"assistant\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"assistant\",\"model\":\"claude-opus-4-1\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}],\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}}}\n"
            ),
        )
        .unwrap();
        let tree = |root: &Path| -> Vec<String> {
            fn walk(dir: &Path, out: &mut Vec<String>) {
                for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                    out.push(e.path().display().to_string());
                    if e.path().is_dir() {
                        walk(&e.path(), out);
                    }
                }
            }
            let mut out = Vec::new();
            walk(root, &mut out);
            out.sort();
            out
        };
        let quiet = base.join("quiet-cache");
        std::fs::create_dir_all(&quiet).unwrap();
        let idx = Index::new(quiet.clone(), base.join("state"), vec![Agent::CLAUDE])
            .with_stores(vec![(Agent::CLAUDE, store.clone())])
            .without_process_probes()
            .without_writes();
        let json: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        assert_eq!(json["groups"].as_array().unwrap().len(), 1, "{json}");
        assert!(tree(&quiet).is_empty(), "{:?}", tree(&quiet));
        let busy = base.join("busy-cache");
        let idx = Index::new(busy.clone(), base.join("state"), vec![Agent::CLAUDE])
            .with_stores(vec![(Agent::CLAUDE, store)])
            .without_process_probes();
        idx.sessions_json(|_| {});
        let written = tree(&busy);
        assert!(
            written.iter().any(|p| p.contains("/costs/"))
                && written.iter().any(|p| p.contains("/state/")),
            "the same scan with writes on writes there: {written:?}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s819: a session is found by the name its process's verified record gives it; one session
    /// held by two processes (an attach client and its engine) is one, and a process with no
    /// verified record, or another name, finds nothing.
    #[test]
    fn a_session_is_found_by_the_name_its_verified_record_gives() {
        let a = "11111111-2222-4333-8444-555555555555";
        let b = "22222222-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n701 claude\n702 claude\n703 claude\n");
        let named = |p: &mut Proc, sid: &str, name: &str| {
            p.native_session = Identity::Verified(sid.into());
            p.given_name = Some(name.into());
            p.sessions_dir = Some(PathBuf::from("/fixture/home/sessions"));
        };
        named(&mut procs[0], a, "hd-collab");
        named(&mut procs[1], a, "hd-collab");
        named(&mut procs[2], b, "hd-replay");
        // A name with no verified record names nothing.
        procs[3].given_name = Some("hd-replay".into());
        let found = named_sessions(&procs, "hd-collab");
        assert_eq!(found.len(), 1, "one session, two processes");
        assert_eq!(found[0].0, a);
        assert_eq!(
            found[0].1.iter().map(|p| p.0).collect::<Vec<_>>(),
            [700, 701]
        );
        assert_eq!(named_sessions(&procs, "hd-replay").len(), 1);
        assert!(named_sessions(&procs, "nobody").is_empty());
        named(&mut procs[3], a, "hd-replay");
        let two = named_sessions(&procs, "hd-replay");
        assert_eq!(
            two.iter().map(|f| f.1[0].0).collect::<Vec<_>>(),
            [703, 702],
            "two sessions"
        );
    }

    /// #s937: a helper's record names no session. Claude Code's pre-warmed `bg-spare` carries
    /// the pane's environment and gives the pane's name under a session of its own, as on diablo
    /// beside a resumed session; the daemon and a session's engine inherit theirs too. The pane's
    /// own process is the one session by that name.
    #[test]
    fn a_helper_s_record_names_no_session() {
        let pane_sid = "11111111-2222-4333-8444-555555555937";
        let spare_sid = "22222222-2222-4333-8444-555555555937";
        let daemon_sid = "33333333-2222-4333-8444-555555555937";
        let mut procs = parse_ps(&format!(
            "16743 claude --name hd-collab --resume {pane_sid}\n\
             15629 claude bg-spare --bg-spare /tmp/cc-daemon-503/d/spare/a.claim.sock\n\
             15700 claude daemon run\n\
             15710 claude --bg-pty-host /tmp/cc-daemon-503/d/pty/b.sock\n"
        ));
        for (p, sid) in procs
            .iter_mut()
            .zip([pane_sid, spare_sid, daemon_sid, daemon_sid])
        {
            p.native_session = Identity::Verified(sid.into());
            p.given_name = Some("hd-collab".into());
            p.sessions_dir = Some(PathBuf::from("/fixture/home/sessions"));
        }
        assert!(procs[1..].iter().all(|p| is_helper(&p.argv)));
        let found = named_sessions(&procs, "hd-collab");
        assert_eq!(
            found
                .iter()
                .map(|f| (f.0.as_str(), f.1.iter().map(|p| p.0).collect::<Vec<_>>()))
                .collect::<Vec<_>>(),
            [(pane_sid, vec![16743])],
            "the pane's session alone, by its own process"
        );
        // The spare alone names nothing: no session by that name, rather than one with no pane.
        assert!(named_sessions(&procs[1..], "hd-collab").is_empty());
    }

    /// #s819: a scan that gave up on a probe turns only what a missing source could explain into
    /// a wait; what it saw keeps its answer, and an uncut scan changes nothing.
    #[test]
    fn a_cut_scan_waits_only_where_a_missing_source_could_explain_the_refusal() {
        let pane = || NamedRefusal::Pane(SendRefusal::NotInTmux);
        let several = || NamedRefusal::Several(vec![1, 2]);
        let other = || NamedRefusal::OtherProcess {
            named: vec![1],
            pane: 2,
        };
        assert_eq!(
            cut_refusal(NamedRefusal::NoneNamed, true),
            NamedRefusal::ProbeCut
        );
        assert_eq!(cut_refusal(pane(), true), NamedRefusal::ProbeCut);
        assert_eq!(cut_refusal(several(), true), several());
        assert_eq!(cut_refusal(other(), true), other());
        for r in [NamedRefusal::NoneNamed, pane(), several(), other()] {
            let again = match &r {
                NamedRefusal::Pane(_) => pane(),
                NamedRefusal::Several(_) => several(),
                NamedRefusal::OtherProcess { .. } => other(),
                _ => NamedRefusal::NoneNamed,
            };
            assert_eq!(
                cut_refusal(r, false),
                again,
                "an uncut scan keeps every answer"
            );
        }
    }

    /// #s819: one session run in two panes, only one of them renamed. The pane a send would type
    /// into must be the renamed process's, whose record the idle check then reads; the other
    /// pane is refused, naming both pids.
    #[test]
    fn a_named_session_types_only_into_the_pane_of_the_process_that_gave_the_name() {
        let dir = PathBuf::from("/fixture/home/sessions");
        let named = [(700, dir.clone())];
        assert_eq!(record_for_pane(&named, 700), Ok((700, dir.clone())));
        assert_eq!(
            record_for_pane(&named, 701),
            Err(NamedRefusal::OtherProcess {
                named: vec![700],
                pane: 701
            })
        );
        // The same session under two processes, one of them named: only that one names it.
        let sid = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n701 claude\n");
        for p in procs.iter_mut() {
            p.native_session = Identity::Verified(sid.into());
            p.sessions_dir = Some(dir.clone());
        }
        procs[0].given_name = Some("hd-replay".into());
        let found = named_sessions(&procs, "hd-replay");
        assert_eq!(found.len(), 1);
        assert!(record_for_pane(&found[0].1, 701).is_err());
        assert_eq!(record_for_pane(&found[0].1, 700).unwrap().0, 700);
    }

    #[test]
    fn index_end_to_end_on_a_fixture_store() {
        // The store env vars are process-global: hold the same lock every env-setting test
        // holds (ui, control, routes), or a concurrent test's scratch stores replace the
        // fixture mid-scan.
        let base = std::env::temp_dir().join(format!("cm-index-{}", std::process::id()));
        // #153: redirect the STATE dir too, not just the stores. The scan reads consent
        // grants (`consent_path()`), so without this the fixture's view of the world depended
        // on which projects this machine's owner had granted — and `set_ignore` below wrote
        // its hide list. The guard restores whatever the developer's environment had.
        let _env = StateEnv::set(base.join("state"));
        let _ = std::fs::remove_dir_all(&base);
        let store = base.join("projects");
        let proj = store.join("-tmp-fixture-repo");
        std::fs::create_dir_all(&proj).unwrap();
        std::env::set_var("CLAUDE_PROJECTS_DIR", &store);
        // Point the OTHER stores away from the real machine, so the fixture is the world.
        std::env::set_var("QODERWORK_PROJECTS_DIR", base.join("qw"));
        std::env::set_var("QWENWORK_PROJECTS_DIR", base.join("qwen"));
        std::env::set_var("QODER_PROJECTS_DIR", base.join("qoder"));
        std::env::set_var("CODEX_HOME", base.join("codex"));

        let sid = "11111111-2222-3333-4444-555555555555";
        let t = proj.join(format!("{sid}.jsonl"));
        // A realistic transcript CARRIES a timestamp — activity comes from that content
        // clock, not the file mtime (an attached idle client re-touches without appending).
        let line = |content: &str, ts: &str| {
            format!(
                "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/fixture-repo\",\"timestamp\":\"{ts}\",\"message\":{{\"role\":\"user\",\"content\":\"{content}\"}}}}\n"
            )
        };
        let ts0 = iso_utc(SystemTime::now() - Duration::from_secs(7200));
        let ts1 = iso_utc(SystemTime::now() - Duration::from_secs(6900));
        std::fs::write(&t, line("build the thing", &ts0)).unwrap();

        let root = base.join("monitor-cache");
        // #153: the state dir is the fixture's own, never this machine's. The hide-list
        // assertions below toggle keys, and a toggle SAVES — under the ambient resolver this
        // very test wrote `[]` over the developer's real `~/.local/state/…/ignored.json`.
        let idx = Index::new(
            root.clone(),
            base.join("state"),
            vec![Agent::CLAUDE, Agent::CODEX],
        );
        let find = |json: &str| -> Value {
            let v: Value = serde_json::from_str(json).unwrap();
            v["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().unwrap().clone())
                .find(|r| r["id"] == sid)
                .expect("fixture row present")
        };

        // First sighting: a row from the card pass alone — never growing, never visited.
        let r = find(&idx.sessions_json(|_| {}));
        assert_eq!(
            r["state"], "finished",
            "first sighting sets the baseline: {r}"
        );
        assert_eq!(r["visited"], false);
        assert!(r.get("turns").is_none(), "no counters without a visit (R7)");
        assert_eq!(
            r["agentState"], "idle",
            "the additive state contract comes from the shared tracker: {r}"
        );
        assert_eq!(r["stateReason"], "exited");
        assert_eq!(r["stateConfidence"], "observed");
        assert_eq!(
            r["stateSource"], "derived",
            "#s238: no herdr pane, so derived"
        );
        assert!(
            r.get("stateDetail").is_some() && r.get("stateSince").is_some(),
            "all agentState companion fields are present: {r}"
        );

        // Hiding re-derives the snapshot WITHOUT rescanning, and that second producer has to
        // carry the same enrichment as the scan. It did not, so one click stripped `agentState*`
        // off every row until the next scan happened to put them back.
        idx.set_ignore("a:nothing-matches-this", true);
        let r = find(&idx.sessions_json(|_| {}));
        assert_eq!(
            r["agentState"], "idle",
            "a hide must not strip the state contract: {r}"
        );
        assert_eq!(r["stateReason"], "exited");
        idx.set_ignore("a:nothing-matches-this", false);

        // A bare TOUCH — mtime moves, content clock does NOT — is not growth (the crux
        // bug: an attached idle client re-touches its weeks-old transcript).
        std::thread::sleep(Duration::from_millis(2100)); // past the scan floor
        std::fs::OpenOptions::new()
            .append(true)
            .open(&t)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        let r = find(&idx.sessions_json(|_| {}));
        assert_ne!(
            r["state"], "growing",
            "a touch with no new content is not growth: {r}"
        );
        // …and the reported activity is the CONTENT time, not "just now".
        assert_eq!(
            r["activityTs"].as_u64().unwrap(),
            crate::index::metrics::parse_ts(&ts0).unwrap() as u64,
            "activity tracks the last event, not the file mtime: {r}"
        );

        // Real growth: a new line with a LATER content timestamp.
        std::thread::sleep(Duration::from_millis(2100));
        let held = SystemTime::now() + Duration::from_secs(4);
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
            f.write_all(line("more", &ts1).as_bytes()).unwrap();
            f.set_modified(held).unwrap();
        }
        let r = find(&idx.sessions_json(|_| {}));
        assert_eq!(
            r["state"], "growing",
            "a later content clock IS growth: {r}"
        );

        // #s136: an append that leaves the mtime where it was is still read. Linux stamps
        // mtimes from a coarse clock, so an append in the tick of the last scan looks like
        // no change at all when the mtime is the only trigger.
        std::thread::sleep(Duration::from_millis(2100));
        let ts2 = iso_utc(SystemTime::now() - Duration::from_secs(6600));
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
            f.write_all(line("and more", &ts2).as_bytes()).unwrap();
            f.set_modified(held).unwrap();
        }
        let r = find(&idx.sessions_json(|_| {}));
        assert_eq!(
            r["activityTs"].as_u64().unwrap(),
            crate::index::metrics::parse_ts(&ts2).unwrap() as u64,
            "an append within the mtime's tick still moves the activity clock: {r}"
        );

        // A visit: a meta stream at the monitor root turns the row visited, with counters
        // folded from the stream (§2 — no transcript read, no alignment).
        let entry = admit::entry_dir(&root, Presentation::Html, sid);
        std::fs::create_dir_all(&entry).unwrap();
        let stream = |fold: u16| {
            format!(
                "{{\"anchor\":1,\"versions\":{{\"format\":1,\"fold\":{fold}}}}}\n\
                 {{\"turns\":3,\"tools\":7}}\n\
                 {{\"turns\":2,\"tools\":1}}\n"
            )
        };
        // #144: a stream folded by ANOTHER version is refused — its numbers were produced by
        // logic this build no longer runs, and showing them as current is the bug.
        std::fs::write(
            entry.join("meta.jsonl"),
            stream(FOLD_VERSION.wrapping_add(1)),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        let r = find(&idx.sessions_json(|_| {}));
        assert!(
            r.get("turns").is_none(),
            "a stale-fold stream yields no counters: {r}"
        );

        std::fs::write(entry.join("meta.jsonl"), stream(FOLD_VERSION)).unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        let r = find(&idx.sessions_json(|_| {}));
        assert_eq!(r["visited"], true, "{r}");
        assert_eq!(r["turns"], 5, "counters are the folded deltas: {r}");
        assert_eq!(r["tools"], 8);

        // ── ordering is a pure function of the data ──────────────────────────────
        // Two sessions with IDENTICAL mtimes: their relative order must be the id
        // tiebreak, and two consecutive scans must serve the SAME order — the HashMap
        // iteration behind the rows must never leak (the reshuffling-rail bug).
        let same = SystemTime::now() - Duration::from_secs(3600);
        for tie in [
            "aaaaaaaa-0000-0000-0000-000000000001",
            "bbbbbbbb-0000-0000-0000-000000000002",
        ] {
            let p = proj.join(format!("{tie}.jsonl"));
            std::fs::write(
                &p,
                "{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"/tmp/fixture-repo\",\"message\":{\"role\":\"user\",\"content\":\"tied\"}}\n",
            )
            .unwrap();
            std::fs::OpenOptions::new()
                .append(true)
                .open(&p)
                .unwrap()
                .set_modified(same)
                .unwrap();
        }
        std::thread::sleep(Duration::from_millis(2100));
        let order = |json: &str| -> Vec<String> {
            let v: Value = serde_json::from_str(json).unwrap();
            v["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().unwrap().clone())
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect()
        };
        let first = order(&idx.sessions_json(|_| {}));
        std::thread::sleep(Duration::from_millis(2100));
        let second = order(&idx.sessions_json(|_| {}));
        assert_eq!(first, second, "order must not move when nothing changed");
        let a = first
            .iter()
            .position(|x| x.starts_with("aaaaaaaa"))
            .expect("tied row a listed");
        let b = first
            .iter()
            .position(|x| x.starts_with("bbbbbbbb"))
            .expect("tied row b listed");
        assert!(a < b, "identical mtimes break the tie by id: {first:?}");

        // ── the two-bucket rule (owner, 2026-08-08) ──────────────────────────────
        // An ACTIVE group (any activity within 10 min) sits above every stale one even
        // when the stale one wins alphabetically; and inside the active bucket order is
        // BY NAME, not by which mtime is newer — active items are deliberately tied.
        let mk = |slug: &str, sid: &str, when: SystemTime| {
            let d = store.join(slug);
            std::fs::create_dir_all(&d).unwrap();
            let p = d.join(format!("{sid}.jsonl"));
            let cwd = format!("/tmp/{}", slug.trim_start_matches("-tmp-"));
            std::fs::write(
                &p,
                format!(
                    "{{\"sessionId\":\"x\",\"type\":\"user\",\"cwd\":\"{cwd}\",\"message\":{{\"role\":\"user\",\"content\":\"hi\"}}}}\n"
                ),
            )
            .unwrap();
            std::fs::OpenOptions::new()
                .append(true)
                .open(&p)
                .unwrap()
                .set_modified(when)
                .unwrap();
        };
        let now2 = SystemTime::now();
        mk(
            "-tmp-aaa-repo",
            "cccccccc-0000-0000-0000-000000000001",
            now2 - Duration::from_secs(7200),
        );
        mk(
            "-tmp-zzz-repo",
            "dddddddd-0000-0000-0000-000000000002",
            now2 + Duration::from_secs(5),
        );
        // Make the original fixture group active too — via the CONTENT clock (a bare
        // mtime touch cannot activate a transcript whose lines carry timestamps), and
        // deliberately OLDER than zzz's clock: the active bucket must STILL order
        // fixture before zzz, by name, not recency.
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
            f.write_all(line("ping", &iso_utc(now2 - Duration::from_secs(60))).as_bytes())
                .unwrap();
        }
        std::thread::sleep(Duration::from_millis(2100));
        let v: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        let labels: Vec<String> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["label"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            labels,
            ["fixture-repo", "zzz-repo", "aaa-repo"],
            "active bucket (by name, mtime-blind) above stale (by recency)"
        );

        // ── Cost (§14): the ledger prices WITHOUT a visit, rolls sub-agents up, and sees
        // the archive ─────────────────────────────────────────────────────────────────
        // A Codex fixture store: a main rollout in the dated tree whose usage lands
        // BEFORE any model is named (the blank-model bucket — priced via the
        // accumulator's finish() attribution, #16); a sub-agent under it; that
        // sub-agent's OWN sub-agent retired into the flat archive (the roll-up must
        // chase the chain); and an archived MAIN session, which must be a row at all.
        let codex = base.join("codex");
        let dated = codex.join("sessions/2026/08/12");
        let archive = codex.join("archived_sessions");
        std::fs::create_dir_all(&dated).unwrap();
        std::fs::create_dir_all(&archive).unwrap();
        let meta_main = |id: &str| {
            format!(
                "{{\"timestamp\":\"2026-08-12T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp/codex-repo\"}}}}\n"
            )
        };
        let meta_sub = |id: &str, parent: &str| {
            format!(
                "{{\"timestamp\":\"2026-08-12T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/tmp/codex-repo\",\"thread_source\":\"subagent\",\"parent_thread_id\":\"{parent}\"}}}}\n"
            )
        };
        let usage_1m = "{\"timestamp\":\"2026-08-12T01:00:01Z\",\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":1000000,\"cached_input_tokens\":0,\"output_tokens\":0}}}}\n";
        let named = "{\"timestamp\":\"2026-08-12T01:00:02Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5.6\"}}\n";
        let unpriced = "{\"timestamp\":\"2026-08-12T01:00:02Z\",\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-5.6-codex\"}}\n";
        let main_id = "eeeeeeee-0000-0000-0000-00000000000e";
        let sub1 = "eeeeeeee-1111-0000-0000-00000000000e";
        let sub2 = "eeeeeeee-2222-0000-0000-00000000000e";
        let sub3 = "eeeeeeee-3333-0000-0000-00000000000e";
        let arch_id = "ffffffff-0000-0000-0000-00000000000f";
        let unpriced_id = "99999999-0000-0000-0000-000000000009";
        let sub_only_root_id = "77777777-0000-0000-0000-000000000007";
        let sub_only_child_id = "77777777-1111-0000-0000-000000000007";
        // Main: usage FIRST, model named after — $5 only if the blank bucket is attributed,
        // $0 under the old per-model re-derivation.
        std::fs::write(
            dated.join(format!("rollout-2026-08-12T01-00-00-{main_id}.jsonl")),
            format!("{}{usage_1m}{named}", meta_main(main_id)),
        )
        .unwrap();
        std::fs::write(
            dated.join(format!("rollout-2026-08-12T01-00-10-{sub1}.jsonl")),
            format!("{}{named}{usage_1m}", meta_sub(sub1, main_id)),
        )
        .unwrap();
        std::fs::write(
            archive.join(format!("rollout-2026-08-12T01-00-20-{sub2}.jsonl")),
            format!("{}{named}{usage_1m}", meta_sub(sub2, sub1)),
        )
        .unwrap();
        // A wholly unpriced child contributes no invented dollars but makes the root and group
        // lower bounds. Dropping this flag would make the known $15 look complete.
        std::fs::write(
            archive.join(format!("rollout-2026-08-12T01-00-30-{sub3}.jsonl")),
            format!("{}{unpriced}{usage_1m}", meta_sub(sub3, main_id)),
        )
        .unwrap();
        std::fs::write(
            archive.join(format!("rollout-2026-08-12T01-01-00-{arch_id}.jsonl")),
            format!("{}{named}{usage_1m}", meta_main(arch_id)),
        )
        .unwrap();
        std::fs::write(
            archive.join(format!("rollout-2026-08-12T01-02-00-{unpriced_id}.jsonl")),
            format!(
                "{{\"timestamp\":\"2026-08-12T01:00:00Z\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{unpriced_id}\",\"cwd\":\"/tmp/unpriced-repo\"}}}}\n{unpriced}{usage_1m}"
            ),
        )
        .unwrap();
        std::fs::write(
            dated.join(format!(
                "rollout-2026-08-12T01-03-00-{sub_only_root_id}.jsonl"
            )),
            meta_main(sub_only_root_id),
        )
        .unwrap();
        std::fs::write(
            archive.join(format!(
                "rollout-2026-08-12T01-03-10-{sub_only_child_id}.jsonl"
            )),
            format!(
                "{}{named}{usage_1m}",
                meta_sub(sub_only_child_id, sub_only_root_id)
            ),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(2100));
        let v: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        let row = |id: &str| -> Value {
            v["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().unwrap().clone())
                .find(|r| r["id"].as_str().unwrap().ends_with(id))
                .unwrap_or_else(|| panic!("row for {id}"))
        };
        let main = row(main_id);
        assert_eq!(main["visited"], false, "never visited, yet priced: {main}");
        assert!(
            (main["cost"].as_f64().unwrap() - 15.0).abs() < 1e-9,
            "own $5 (blank bucket attributed) + two sub-agents chased to the root: {main}"
        );
        assert!(
            (main["costOwn"].as_f64().unwrap() - 5.0).abs() < 1e-9,
            "the priced root share is an explicit fact: {main}"
        );
        assert!(
            (main["costSubs"].as_f64().unwrap() - 10.0).abs() < 1e-9,
            "the known sub-agent share is named: {main}"
        );
        assert_eq!(
            main["costPartial"], true,
            "an unpriced child makes the root total a lower bound: {main}"
        );
        assert_eq!(
            main["costSubsPartial"], true,
            "the sub-agent subtotal carries its own partial state: {main}"
        );
        let sub_only_root = row(sub_only_root_id);
        assert!(
            (sub_only_root["cost"].as_f64().unwrap() - 5.0).abs() < 1e-9,
            "the priced child still rolls up to its root: {sub_only_root}"
        );
        assert!(
            (sub_only_root["costSubs"].as_f64().unwrap() - 5.0).abs() < 1e-9,
            "the total is entirely the child subtotal: {sub_only_root}"
        );
        assert!(
            sub_only_root.get("costOwn").is_none(),
            "a usage-free root must not acquire an own zero-cost component: {sub_only_root}"
        );
        let archived = row(arch_id);
        assert!(
            (archived["cost"].as_f64().unwrap() - 5.0).abs() < 1e-9,
            "an archived session is a row, and priced: {archived}"
        );
        let wholly_unpriced = row(unpriced_id);
        assert!(
            wholly_unpriced.get("cost").is_none(),
            "no guessed dollar figure is emitted: {wholly_unpriced}"
        );
        assert_eq!(
            wholly_unpriced["costPartial"], true,
            "a wholly unpriced row is explicit: {wholly_unpriced}"
        );
        let codex_group = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["label"] == "codex-repo")
            .expect("codex group");
        assert_eq!(
            codex_group["metaLine"], "≥$25.00 · 3",
            "the group keeps every known subtotal and marks the unpriced child"
        );
        assert_eq!(codex_group["costPartial"], true);
        let unpriced_group = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["label"] == "unpriced-repo")
            .expect("unpriced group");
        assert_eq!(unpriced_group["metaLine"], "unpriced · 1");
        assert!(unpriced_group.get("cost").is_none());
        assert_eq!(unpriced_group["costPartial"], true);

        let _ = std::fs::remove_dir_all(&base);
    }
    /// The session START (#129) is found even when the transcript opens with a wall of
    /// housekeeping — the real shape that motivated the escalating windows: 22
    /// `file-history-snapshot` lines of ~25 KiB each, first real line 424 KiB in. Covers
    /// both hazards: the 64 KiB pass must not return a snapshot's timestamp, and a real
    /// line STRADDLING a window boundary must not be read from its truncated half.
    #[test]
    fn session_start_survives_a_wall_of_housekeeping() {
        let d = std::env::temp_dir().join(format!("cm-start-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();

        // A real line whose first byte lands just before 64 KiB, so it spans the boundary.
        let straddle = d.join("straddle.jsonl");
        let pad = 64 * 1024 - 200;
        let filler = format!(
            "{{\"type\":\"file-history-snapshot\",\"timestamp\":\"2026-08-01T00:00:00Z\",\"pad\":\"{}\"}}\n",
            "x".repeat(pad)
        );
        std::fs::write(
            &straddle,
            format!(
                "{filler}{{\"type\":\"user\",\"timestamp\":\"2026-08-02T10:00:00Z\",\"message\":{{\"role\":\"user\",\"content\":\"go\"}}}}\n"
            ),
        )
        .unwrap();
        assert_eq!(
            first_event_ts(&straddle, Agent::CLAUDE),
            metrics::parse_ts("2026-08-02T10:00:00Z").map(|s| s as u64),
            "a real line spanning the 64 KiB boundary resolves via the wide window, and \
             the snapshot's own timestamp is never mistaken for the start"
        );

        // Beyond even the wide window there is nothing to find — and saying so is correct
        // (the rail then shows no span rather than a wrong one).
        let far = d.join("far.jsonl");
        std::fs::write(&far, filler.repeat(45)).unwrap();
        assert_eq!(
            first_event_ts(&far, Agent::CLAUDE),
            None,
            "housekeeping only: no start"
        );

        let _ = std::fs::remove_dir_all(&d);
    }

    /// A `file-history-snapshot` (git housekeeping Claude writes long after the last turn)
    /// must NOT count as activity — the kwire bug: last real turn 00:55, a snapshot at
    /// 21:55, and the rail read 11 h ago instead of the true ~32 h.
    #[test]
    fn housekeeping_lines_do_not_advance_the_activity_clock() {
        let d = std::env::temp_dir().join(format!("cm-ts-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.jsonl");
        std::fs::write(
            &p,
            "{\"type\":\"user\",\"timestamp\":\"2026-08-06T16:55:00Z\",\"message\":{\"role\":\"user\",\"content\":\"go\"}}\n\
             {\"type\":\"assistant\",\"timestamp\":\"2026-08-06T16:55:05Z\",\"message\":{\"role\":\"assistant\",\"content\":\"ok\"}}\n\
             {\"type\":\"file-history-snapshot\",\"timestamp\":\"2026-08-07T13:55:48Z\"}\n",
        )
        .unwrap();
        let got = last_event_ts(&p, Agent::CLAUDE).expect("has activity");
        assert_eq!(
            got as i64,
            metrics::parse_ts("2026-08-06T16:55:05Z").unwrap(),
            "the last TURN wins, not the later snapshot"
        );
        // A file with ONLY housekeeping has no activity clock at all.
        std::fs::write(
            &p,
            "{\"type\":\"file-history-snapshot\",\"timestamp\":\"2026-08-07T13:55:48Z\"}\n",
        )
        .unwrap();
        assert!(last_event_ts(&p, Agent::CLAUDE).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #s68: Claude Code compacts a session left at its prompt about an hour after its last
    /// answer, and says so in a notice. None of that compaction is activity — counted, it set
    /// the row growing for a minute, published `busy`, and restarted the clock a stall is
    /// measured from — so the clock is the last activity before its boundary, even with the
    /// boundary far beyond the first window. A compaction that says no such thing is the agent
    /// carrying on, and counts as it always did.
    #[test]
    fn an_idle_compaction_does_not_advance_the_activity_clock() {
        let d = std::env::temp_dir().join(format!("cm-idle-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.jsonl");
        let answer = "{\"type\":\"user\",\"timestamp\":\"2026-10-09T01:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"go\"}}\n\
             {\"type\":\"assistant\",\"timestamp\":\"2026-10-09T01:15:00Z\",\"message\":{\"role\":\"assistant\",\"content\":\"done\"}}\n";
        let compaction = format!(
            "{{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"timestamp\":\"2026-10-09T02:06:00Z\"}}\n\
             {{\"type\":\"user\",\"isCompactSummary\":true,\"timestamp\":\"2026-10-09T02:06:01Z\",\"message\":{{\"role\":\"user\",\"content\":\"continued\"}}}}\n\
             {{\"type\":\"attachment\",\"timestamp\":\"2026-10-09T02:06:01Z\",\"attachment\":{{\"type\":\"invoked_skills\",\"content\":\"{}\"}}}}\n\
             {{\"type\":\"attachment\",\"timestamp\":\"2026-10-09T02:06:01Z\",\"attachment\":{{\"type\":\"model\"}}}}\n",
            "x".repeat(150 * 1024)
        );
        let notice = "{\"type\":\"system\",\"subtype\":\"informational\",\"level\":\"notice\",\"content\":\"Compacted while idle, before the prompt cache expired\",\"timestamp\":\"2026-10-09T02:06:02Z\"}\n\
             {\"type\":\"last-prompt\",\"lastPrompt\":\"go\"}\n";
        let ts = |s: &str| metrics::parse_ts(s).unwrap() as u64;

        std::fs::write(&p, format!("{answer}{compaction}{notice}")).unwrap();
        assert_eq!(
            last_event_ts(&p, Agent::CLAUDE),
            Some(ts("2026-10-09T01:15:00Z")),
            "compacted while idle: the clock is the answer's"
        );

        let prompt = "{\"type\":\"user\",\"timestamp\":\"2026-10-09T03:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"next\"}}\n";
        std::fs::write(&p, format!("{answer}{compaction}{notice}{prompt}")).unwrap();
        assert_eq!(
            last_event_ts(&p, Agent::CLAUDE),
            Some(ts("2026-10-09T03:00:00Z")),
            "a prompt after it is activity again"
        );

        std::fs::write(&p, format!("{answer}{compaction}")).unwrap();
        assert_eq!(
            last_event_ts(&p, Agent::CLAUDE),
            Some(ts("2026-10-09T02:06:01Z")),
            "a compaction that says nothing of idleness is the agent working"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #s226: an agent in a herdr pane is herdr-hosted, its pane the target. A multiplexer inside
    /// the other's pane hands its children the OUTER pane's markers too, in both directions, so
    /// with both the nearest one up the parent chain decides: herdr started from a tmux pane (201,
    /// herdr inner), tmux started in a herdr pane (203, tmux inner — sending through herdr would
    /// type into the tmux client), and an agent whose chain names neither is in no pane we may
    /// drive (204). The named session comes from the socket path, as measured on aries-black.
    #[test]
    fn a_herdr_pane_is_the_host_even_with_an_inherited_tmux_pane() {
        let sid = "99999999-1111-2222-3333-444444444444";
        let mut procs = parse_ps(&format!(
            "  201 /Users/x/.local/bin/claude --resume {sid}\n\
             202 /Users/x/.local/bin/claude\n\
             203 /Users/x/.local/bin/claude\n\
             204 /Users/x/.local/bin/claude\n\
             205 /Users/x/.local/bin/claude\n\
             206 /Users/x/.local/bin/claude\n\
             207 /Users/x/.local/bin/claude\n\
             208 /Users/x/.local/bin/claude\n"
        ));
        apply_tty(
            &mut procs,
            "  201 ttys010\n  202 ttys011\n  203 ttys012\n  204 ttys013\n  205 ttys014\n  206 ttys015\n  207 ttys016\n  208 ttys017\n",
            0,
        );
        let herdr = "HERDR_ENV=1 HERDR_PANE_ID=w1:p2 HERDR_WORKSPACE_ID=w1 HERDR_SOCKET_PATH=/Users/x/.config/herdr/sessions/trial/herdr.sock";
        let both = format!("TMUX=/tmp/tmux-501/work,89,0 TMUX_PANE=%7 {herdr}");
        apply_env(
            &mut procs,
            &format!(
                "  201 claude {both}\n\
                 202 claude HERDR_PANE_ID=w2:p1 HERDR_SOCKET_PATH=/Users/x/.config/herdr/herdr.sock\n\
                 203 claude {both}\n\
                 204 claude {both}\n\
                 205 claude HERDR_PANE_ID=w3:p1\n\
                 206 claude TMUX=/tmp/tmux-501/odd,95,0 TMUX_PANE=%2 {herdr}\n\
                 207 claude STY=1234.pts-0.host {herdr}\n\
                 208 claude {herdr}\n"
            ),
        );
        // ucomm as ps gives it. 201: zsh in a herdr pane (the shell is the server's direct
        // child, measured), the herdr server started from a tmux pane's zsh. 202/205: plain herdr
        // panes. 203: zsh in a tmux pane whose daemonized server is launchd's child (tmux was
        // started from a herdr pane, measured). 204: nothing up the chain is a multiplexer. 206:
        // a tmux server known only by the pid `TMUX` names. 207: screen inside a herdr pane. 208:
        // zellij inside a herdr pane.
        apply_nesting(
            &mut procs,
            "    1     0 launchd\n\
               50     1 tmux\n\
               51    50 zsh\n\
               60    51 herdr\n\
               61    60 zsh\n\
              201    61 claude\n\
               65     1 herdr\n\
               66    65 zsh\n\
              202    66 claude\n\
              205    66 claude\n\
               70     1 tmux\n\
               71    70 zsh\n\
              203    71 claude\n\
               80     1 login\n\
               81    80 zsh\n\
              204    81 claude\n\
               95     1 tmux3.5a\n\
               96    95 zsh\n\
              206    96 claude\n\
              100    61 screen\n\
              101   100 zsh\n\
              207   101 claude\n\
              110    61 zellij\n\
              111   110 zsh\n\
              208   111 claude\n",
        );
        let l = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/nope.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .expect("argv link");
        assert_eq!(
            l.terminal.kind(),
            "herdr",
            "herdr wins over the inherited TMUX_PANE"
        );
        assert_eq!(l.terminal.target(), Some("w1:p2"));
        assert_eq!(
            l.terminal.pane_addr(),
            Some(PaneAddr::Herdr {
                socket: Some("/Users/x/.config/herdr/sessions/trial/herdr.sock".into()),
                pane: "w1:p2".into(),
            })
        );
        assert_eq!(Terminal::of(&procs[1]).kind(), "herdr");
        assert_eq!(
            Terminal::of(&procs[2]).pane_addr(),
            Some(PaneAddr::Tmux {
                sock: Some("work".into()),
                pane: "%7".into()
            }),
            "tmux inside a herdr pane is tmux, never the herdr pane around it"
        );
        assert_eq!(
            Terminal::of(&procs[3]).kind(),
            "tty",
            "undecided: no pane to drive"
        );
        assert_eq!(Terminal::of(&procs[3]).pane_addr(), None);
        assert_eq!(
            Terminal::of(&procs[4]).kind(),
            "tty",
            "a herdr pane id with no socket is no herdr pane we can address"
        );
        assert_eq!(
            Terminal::of(&procs[5]).kind(),
            "tmux",
            "a tmux server known by its pid, whatever ps calls it"
        );
        assert_eq!(
            Terminal::of(&procs[6]).kind(),
            "screen",
            "screen inside a herdr pane is screen, never the herdr pane around it"
        );
        assert_eq!(
            Terminal::of(&procs[7]).pane_addr(),
            None,
            "zellij inside a herdr pane: no pane we may drive"
        );
        // The named session attaching needs; the default server names none.
        assert_eq!(
            herdr_session(Some("/Users/x/.config/herdr/sessions/trial/herdr.sock")).as_deref(),
            Some("trial")
        );
        assert_eq!(
            herdr_session(Some("/Users/x/.config/herdr/herdr.sock")),
            None
        );
        assert_eq!(herdr_session(None), None);
        // A herdr grant can never match a tmux pane's, nor another herdr server's.
        let herdr = PaneAddr::Herdr {
            socket: None,
            pane: "w1:p2".into(),
        };
        assert_eq!(herdr.consent_sock().as_deref(), Some("herdr:default"));
        assert_ne!(
            herdr.consent_sock(),
            PaneAddr::Tmux {
                sock: None,
                pane: "w1:p2".into()
            }
            .consent_sock()
        );
        // A proven herdr link resolves to its pane, like a tmux one.
        let send = SendLink {
            pid: Some(201),
            pane: Some(herdr.clone()),
            confirmed: true,
            named: true,
        };
        assert_eq!(pane_target_from(Agent::CLAUDE, &send), Ok((201, herdr)));
        // herdr's hook proves the pane's session for Claude only.
        assert_eq!(
            pane_target_from(Agent::CODEX, &send),
            Err(SendRefusal::HerdrClaudeOnly)
        );
    }

    /// #s266 (collab #s298): ChatGPT's Codex helpers sit under a path with spaces, their first
    /// word ending `…/Codex`. Read whole they are `Codex (Service)` and friends, not agents, while
    /// a real `codex` stays one, and a path that names no file at all keeps the first-word reading.
    #[test]
    fn an_executable_path_with_spaces_is_read_whole() {
        const FW: &str = "/Applications/ChatGPT.app/Contents/Frameworks/Codex Framework.framework/Versions/154.0.8037.57/Helpers";
        let files = [
            format!("{FW}/Codex (Service).app/Contents/MacOS/Codex (Service)"),
            format!("{FW}/browser_crashpad_handler"),
            "/opt/homebrew/bin/codex".to_string(),
        ];
        let is_file = |p: &str| files.iter().any(|f| f == p);
        let procs = parse_ps_with(
            &format!(
                "  94402 {FW}/Codex (Service).app/Contents/MacOS/Codex (Service) --type=utility --utility-sub-type=network.mojom.NetworkService\n\
                 94341 {FW}/browser_crashpad_handler --monitor-self\n\
                 102 /opt/homebrew/bin/codex exec\n\
                 103 /gone/after/upgrade/codex resume\n"
            ),
            &is_file,
        );
        let bases: Vec<&str> = procs.iter().map(|p| p.exe_base.as_str()).collect();
        assert_eq!(
            bases,
            [
                "Codex (Service)",
                "browser_crashpad_handler",
                "codex",
                "codex"
            ]
        );
        let agents: Vec<u32> = procs
            .iter()
            .filter(|p| is_agent_exe(&p.exe_base, &p.argv))
            .map(|p| p.pid)
            .collect();
        assert_eq!(agents, [102, 103], "the helpers are not Codex sessions");
    }

    /// #s266, on a Mac with the ChatGPT desktop app installed: every helper it ships under its Codex
    /// framework, written as `ps` writes a running one, is read whole with the real file test —
    /// named for itself and never an agent — where the first word alone reads `Codex`, an agent's
    /// name. Ignored, since it needs that app; run it by name where the app is.
    #[test]
    #[ignore = "needs the ChatGPT desktop app installed"]
    fn the_installed_chatgpt_helpers_read_as_helpers() {
        let versions = std::path::Path::new(
            "/Applications/ChatGPT.app/Contents/Frameworks/Codex Framework.framework/Versions",
        );
        let mut helpers = Vec::new();
        for version in std::fs::read_dir(versions)
            .expect("ChatGPT is installed")
            .flatten()
        {
            let Ok(apps) = std::fs::read_dir(version.path().join("Helpers")) else {
                continue;
            };
            for app in apps.flatten() {
                let Ok(bins) = std::fs::read_dir(app.path().join("Contents/MacOS")) else {
                    continue;
                };
                helpers.extend(bins.flatten().map(|b| b.path()));
            }
        }
        assert!(!helpers.is_empty(), "no Codex helper is installed");
        let table: String = helpers
            .iter()
            .enumerate()
            .map(|(i, path)| format!("{} {} --type=utility\n", 9000 + i, path.display()))
            .collect();
        let procs = parse_ps_with(&table, &|path| std::path::Path::new(path).is_file());
        for (p, path) in procs.iter().zip(&helpers) {
            let name = path.file_name().unwrap().to_string_lossy();
            assert_eq!(p.exe_base, name, "{} read whole", path.display());
            assert!(
                !is_agent_exe(&p.exe_base, &p.argv),
                "{name} is not an agent"
            );
        }
        let first_word_reads_codex = procs
            .iter()
            .filter(|p| {
                p.argv
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .ends_with("/Codex")
            })
            .count();
        assert!(
            first_word_reads_codex > 0,
            "the first word alone read some as Codex"
        );
    }

    /// The #112 parsers and link precedence, against fixture strings shaped exactly like
    /// the probe's verified sources — no live processes needed.
    #[test]
    fn probe_parsers_and_link_precedence() {
        let mut procs = parse_ps(
            "  101 /Users/x/.local/bin/claude --resume 99999999-1111-2222-3333-444444444444\n\
             102 /opt/homebrew/bin/codex exec\n\
             103 /Users/x/.local/bin/claude\n\
             104 bash -c cargo test claude\n",
        );
        assert_eq!(procs.len(), 4);
        assert_eq!(procs[0].exe_base, "claude");
        assert_eq!(
            procs[3].exe_base, "bash",
            "a tool shell is not an agent exe"
        );

        apply_tty(&mut procs, "  101 ttys006\n  102 ??\n  103 ttys009\n", 0);
        assert_eq!(procs[0].tty.as_deref(), Some("ttys006"));
        assert!(procs[1].tty.is_none(), "?? is detached");
        // The review of #s337: Linux's `ps` writes `?` for no terminal.
        apply_tty(&mut procs, "  104 ?\n", 0);
        assert!(procs[3].tty.is_none(), "? is detached");

        apply_env(
            &mut procs,
            "  101 claude TERM=xterm TMUX=/tmp/tmux-501/work,89,0 TMUX_PANE=%7 HOME=/Users/x\n\
             103 claude STY=1234.pts-0.host TERM=screen\n",
        );
        in_tmux(&mut procs);
        assert_eq!(procs[0].pane.as_deref(), Some("%7"));
        assert_eq!(procs[2].screen.as_deref(), Some("1234.pts-0.host"));

        apply_lsof(
            &mut procs,
            "p102\nfcwd\nn/Users/x/code/repo\nf12\nn/Users/x/.codex/sessions/2026/08/08/rollout-abc.jsonl\np103\nfcwd\nn/Users/x/other\n",
        );
        assert_eq!(procs[1].cwd.as_deref(), Some("/Users/x/code/repo"));
        assert_eq!(procs[1].open_jsonl.len(), 1, "the Codex rollout fd");
        assert!(procs[2].open_jsonl.is_empty());

        // Precedence 1: sid in argv — exact, tmux terminal from the env.
        let l = link(
            &procs,
            "99999999-1111-2222-3333-444444444444",
            Agent::CLAUDE,
            Path::new("/nope.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .expect("argv link");
        assert!(l.confirmed);
        assert_eq!(l.pid, 101);
        assert_eq!(l.terminal.target(), Some("%7"));
        assert_eq!(l.terminal.kind(), "tmux");
        assert!(
            matches!(&l.terminal, Terminal::Tmux { sock: Some(s), .. } if s == "work"),
            "a non-default socket names the server the pane id is scoped to"
        );

        // Precedence 2: the transcript held open — exact even with no argv id (Codex).
        let l = link(
            &procs,
            "rollout-abc",
            Agent::CODEX,
            Path::new("/Users/x/.codex/sessions/2026/08/08/rollout-abc.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .expect("fd link");
        assert!(l.confirmed);
        assert_eq!(l.pid, 102);
        assert_eq!(l.terminal.kind(), "detached", "?? tty, no multiplexer");

        // Precedence 3: cwd heuristic — unconfirmed, screen terminal; and pid 101 (which
        // carries ANOTHER session's uuid) must never heuristically claim this one.
        let l = link(
            &procs,
            "some-other-sid",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            Some("/Users/x/other"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("cwd link");
        assert!(
            link(
                &procs,
                "some-other-sid",
                Agent::CLAUDE,
                Path::new("/n.jsonl"),
                Some("/Users/x/other"),
                DirectoryMatch::Disabled,
                &|_| true
            )
            .is_none(),
            "only the NEWEST session of a cwd may claim a process heuristically"
        );
        assert!(
            l.confirmed,
            "the owner's rule (#269): a lone agent process in the directory is paired, not hedged"
        );
        assert_eq!(l.pid, 103);
        assert_eq!(l.terminal.target(), Some("1234.pts-0.host"));
        // 102 is a `codex exec`, Codex's one-shot (#s326): linked above by the transcript it holds
        // open, it is no candidate for the newest session of its cwd, as a `claude -p` is none.
        assert!(link(
            &procs,
            "zzz",
            Agent::CODEX,
            Path::new("/n.jsonl"),
            Some("/Users/x/code/repo"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .is_none());
        // An interactive codex there, with no uuid in its argv, matches its own cwd heuristically…
        procs[1].argv = "/opt/homebrew/bin/codex".into();
        let l = link(
            &procs,
            "zzz",
            Agent::CODEX,
            Path::new("/n.jsonl"),
            Some("/Users/x/code/repo"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("codex cwd heuristic");
        assert!(l.confirmed, "alone in its cwd (#269)");
        assert_eq!(l.pid, 102);
        // …while 101, which carries ANOTHER session's uuid, is excluded from the heuristic
        // pool entirely (the probe's UNCONFIRMED cross-check as a hard rule).
        assert!(session_ref(&procs[0].argv).is_some() && session_ref(&procs[1].argv).is_none());
    }

    /// #s1014: the Codex app's server (`codex app-server`, the daemon's `--managed-daemon` server
    /// and its `daemon pid-update-loop`) is a helper, never a directory candidate. Its folder is
    /// wherever the daemon first started (`~/code/codex_test` on both denali and diablo, measured
    /// 2026-12-12), so sharing it says nothing of any session. On diablo the server, started on
    /// 2026-12-11, was linked by folder to a Codex CLI session idle since 2026-12-04, so its
    /// one unanswered prompt read as stalled, a live process gone quiet, and that session lit
    /// Hong's "needs you" for a week. A thread the server runs still links through the rollout
    /// it holds open, as any Codex process's does, and as a helper it has no pane, whatever pane
    /// it inherited. Any `codex app-server` is one, after Codex's options too; a Claude prompt that
    /// begins with the word is not.
    #[test]
    fn the_codex_app_server_is_never_a_directory_candidate() {
        let probe = |extra: &str| {
            let mut procs = parse_ps(&format!(
                "  201 /Users/x/.codex/packages/app-server-daemon/releases/0.177.3-aarch64-apple-darwin/bin/codex app-server --listen unix:// --analytics-default-enabled --managed-daemon\n\
                 202 /Users/x/.codex/packages/app-server-daemon/releases/0.177.3-aarch64-apple-darwin/bin/codex app-server daemon pid-update-loop\n\
                 203 /opt/homebrew/bin/codex -c model=o3 app-server\n{extra}"
            ));
            apply_tty(
                &mut procs,
                "  201 ??\n  202 ??\n  203 ??\n  204 ttys004\n",
                0,
            );
            // The server inherited a pane from whatever started its daemon.
            apply_env(
                &mut procs,
                "  201 codex TERM=xterm TMUX=/tmp/tmux-501/default,89,0 TMUX_PANE=%3\n",
            );
            in_tmux(&mut procs);
            apply_lsof(
                &mut procs,
                "p201\nfcwd\nn/Users/x/code/codex_test\nf9\nn/Users/x/.codex/sessions/2026/12/11/rollout-app.jsonl\np202\nfcwd\nn/Users/x/code/codex_test\np203\nfcwd\nn/Users/x/code/codex_test\np204\nfcwd\nn/Users/x/code/codex_test\n",
            );
            procs
        };
        let procs = probe("");
        assert!(procs.iter().all(|p| p.exe_base == "codex"));
        assert_eq!(
            procs[0].pane.as_deref(),
            Some("%3"),
            "the inherited pane is read"
        );
        assert!(procs.iter().all(|p| is_helper(&p.argv)));
        assert!(!is_helper(
            "/Users/x/.local/bin/claude app-server is down, look"
        ));
        assert!(!is_helper("/opt/homebrew/bin/codex fix the app-server"));
        let by_folder = |procs: &[Proc]| {
            link(
                procs,
                "rollout-cli",
                Agent::CODEX,
                Path::new("/Users/x/.codex/sessions/2026/12/04/rollout-cli.jsonl"),
                Some("/Users/x/code/codex_test"),
                DirectoryMatch::Unclaimed(&HashSet::new()),
                &|_| true,
            )
        };
        assert!(
            by_folder(&procs).is_none(),
            "the servers and the loop sit in the session's folder, and run no CLI session there"
        );
        // The thread whose rollout the server holds open is still its own, with no pane.
        let l = link(
            &procs,
            "rollout-app",
            Agent::CODEX,
            Path::new("/Users/x/.codex/sessions/2026/12/11/rollout-app.jsonl"),
            Some("/Users/x/code/codex_test"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("the open rollout links the server's own thread");
        assert!(l.confirmed);
        assert_eq!(l.pid, 201);
        assert_eq!(
            l.terminal.kind(),
            "detached",
            "a helper's pane is the one it inherited"
        );
        // The control: an interactive codex in that folder is still matched by it.
        let procs = probe("  204 /opt/homebrew/bin/codex\n");
        let l = by_folder(&procs).expect("an interactive codex in the folder");
        assert_eq!(l.pid, 204);
        assert!(
            l.confirmed,
            "alone in its folder once the server is no candidate (#269)"
        );
    }

    /// #s205: the probe's `lsof` resolves no names. Without `-n -P` it looked up every network
    /// socket of every agent process, and one app's 23 connections held the session list on
    /// "Scanning…" for 30 s a pass; the probe reads only `cwd` and `.jsonl` paths.
    #[test]
    fn the_probe_s_lsof_resolves_no_host_or_port_names() {
        let argv = lsof_argv("4399,21496");
        assert_eq!(argv[0], "lsof");
        assert!(argv.contains(&"-n"), "no host names: {argv:?}");
        assert!(argv.contains(&"-P"), "no port names: {argv:?}");
        assert!(
            argv.windows(2).any(|w| w == ["-p", "4399,21496"]),
            "{argv:?}"
        );
        assert_eq!(argv.last(), Some(&"-Fpfn"), "the fields apply_lsof reads");
    }

    /// #269 (a): a process that merely CONTAINS a session's uuid — a background job's
    /// scratchpad path — never links, and the agent that IS in the pane is found by the
    /// directory instead: alone there, so paired (the owner's rule), in tmux, injectable.
    #[test]
    fn a_script_carrying_the_uuid_never_links_and_the_pane_agent_is_paired() {
        let sid = "4d5c259b-466e-401c-a9e9-0ab8b3fb7316";
        let mut procs = parse_ps(&format!(
            "  14121 bash /tmp/claude-502/-Users-x-crux-web/{sid}/scratchpad/flakehunt.sh /tmp/o\n\
             21496 claude --dangerously-skip-permissions --resume\n"
        ));
        apply_tty(&mut procs, "  14121 ??\n  21496 ttys021\n", 0);
        apply_env(
            &mut procs,
            "  21496 claude TMUX=/private/tmp/tmux-502/crux-web-c0b3b1,5801,0 TMUX_PANE=%0\n",
        );
        in_tmux(&mut procs);
        apply_lsof(&mut procs, "p21496\nfcwd\nn/Users/x/code/crux-web\n");
        let cwd = Some("/Users/x/code/crux-web");
        let l = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("link");
        assert_eq!(
            l.pid, 21496,
            "the agent in the pane, never the bash that names the uuid"
        );
        assert!(l.confirmed, "alone in its directory: paired");
        assert_eq!(l.terminal.kind(), "tmux");
        assert_eq!(l.terminal.target(), Some("%0"));
        // And when this session is not the directory's newest, nothing links — certainly not
        // the script, which is what `argv.contains(sid)` used to hand back as "confirmed".
        assert!(link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Disabled,
            &|_| true
        )
        .is_none());
    }

    /// #269 (b)(c)(d): `claude attach <8 chars>` names the session by a prefix — linked when
    /// exactly one known session starts with it, refused when two do, and a hex run inside an
    /// unrelated token is not a name at all.
    #[test]
    fn an_attach_prefix_links_only_when_it_is_unambiguous() {
        let sid = "f7e03d40-e8c1-4fcb-a60c-31b68cc21817";
        let mut procs =
            parse_ps("  20277 claude attach f7e03d40\n  24423 claude attach 6a22e5fb\n");
        apply_tty(&mut procs, "  20277 ttys018\n  24423 ttys023\n", 0);
        apply_env(
            &mut procs,
            "  20277 claude TMUX=/private/tmp/tmux-502/claude-replay-d36797,5407,0 TMUX_PANE=%0\n\
             24423 claude TMUX=/private/tmp/tmux-502/mdviewer-28920a,6467,0 TMUX_PANE=%0\n",
        );
        in_tmux(&mut procs);
        let l = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|pf| pf == "f7e03d40",
        )
        .expect("prefix link");
        assert!(l.confirmed);
        assert_eq!(l.pid, 20277);
        assert!(
            matches!(&l.terminal, Terminal::Tmux { sock: Some(s), .. } if s == "claude-replay-d36797")
        );
        // (c) two known sessions share the prefix: a pick, refused.
        assert!(link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| false
        )
        .is_none());
        // (d) the shapes, one by one.
        assert_eq!(
            session_ref("claude attach f7e03d40"),
            Some(SessionRef::Prefix("f7e03d40".into()))
        );
        assert_eq!(
            session_ref(&format!("claude attach {sid}")),
            Some(SessionRef::Exact(sid.into()))
        );
        assert_eq!(
            session_ref(&format!("claude --resume {sid}")),
            Some(SessionRef::Exact(sid.into()))
        );
        assert_eq!(
            session_ref(&format!(
                "claude --resume /Users/x/.claude/projects/p/{sid}.jsonl"
            )),
            Some(SessionRef::Exact(sid.into())),
            "a path names the session its stem is"
        );
        assert_eq!(
            session_ref(&format!(
                "claude --bg-pty-host /tmp/cc/pty/f7e03d40.sock 173 46 -- /bin --session-id {sid} --fork-session --resume /p/99999999-1111-2222-3333-444444444444.jsonl"
            )),
            Some(SessionRef::Exact(sid.into())),
            "--session-id wins; under --fork-session the --resume is the PARENT"
        );
        assert_eq!(
            session_ref("claude --fork-session --resume 99999999-1111-2222-3333-444444444444"),
            None,
            "a fork with no --session-id has an id the argv cannot name"
        );
        for picker in [
            "claude --dangerously-skip-permissions --resume",
            "claude --resume",
            "claude --resume --verbose",
            "claude",
            "claude --resume /tmp/f7e03d40-notes.txt",
        ] {
            assert_eq!(session_ref(picker), None, "{picker:?} names nothing");
        }
    }

    /// #269 (e)(f) and the helpers: one agent process in a directory is paired; two are a
    /// pick; a `bg-spare` or the daemon in that directory is neither — and the daemon's
    /// inherited TMUX_PANE is not a pane a session can be reached through.
    #[test]
    fn a_lone_agent_is_paired_and_daemon_helpers_never_count() {
        let cwd = Some("/Users/x/proj");
        let lone = |ps: &str, lsof: &str| {
            let mut procs = parse_ps(ps);
            apply_lsof(&mut procs, lsof);
            procs
        };
        // (e) one process, no id anywhere: paired.
        let procs = lone("  900 claude\n", "p900\nfcwd\nn/Users/x/proj\n");
        let l = link(
            &procs,
            "s",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("lone");
        assert!(l.confirmed && l.pid == 900);
        // (f) two: a pick, unconfirmed (the case the knack test pins from the other side).
        let procs = lone(
            "  700 claude\n  900 claude\n",
            "p700\nfcwd\nn/Users/x/proj\np900\nfcwd\nn/Users/x/proj\n",
        );
        assert!(
            !link(
                &procs,
                "s",
                Agent::CLAUDE,
                Path::new("/n.jsonl"),
                cwd,
                DirectoryMatch::Unclaimed(&HashSet::new()),
                &|_| true
            )
            .unwrap()
            .confirmed
        );
        // A pre-warmed spare pty in the same directory does not make it two.
        let mut procs = lone(
            "  900 claude\n  19654 claude bg-spare --bg-spare /tmp/cc/spare/d3acb794.claim.sock\n",
            "p900\nfcwd\nn/Users/x/proj\np19654\nfcwd\nn/Users/x/proj\n",
        );
        apply_tty(&mut procs, "  900 ??\n  19654 ttys034\n", 0);
        let l = link(
            &procs,
            "s",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("lone");
        assert!(
            l.confirmed && l.pid == 900,
            "the spare is a helper, not a candidate"
        );
        // The daemon inherited the client's pane (measured); it is never a link, and the engine
        // that names a session links DETACHED — liveness, not a target.
        let sid = "39c9c62e-e288-406a-923e-424ff29d6abd";
        let mut procs = lone(
            &format!(
                "  52638 /Users/x/.local/bin/claude daemon run --origin transient --spawned-by {{\"pid\":17630}}\n\
                 15974 /Users/x/ClaudeCode.app/Contents/MacOS/claude --bg-pty-host /tmp/cc/pty/39c9c62e.sock 173 46 -- /bin --session-id {sid} --name knack\n"
            ),
            "p52638\nfcwd\nn/Users/x/proj\np15974\nfcwd\nn/Users/x/proj\n",
        );
        apply_env(
            &mut procs,
            "  52638 claude TMUX=/private/tmp/tmux-502/knack-98db47,5228,0 TMUX_PANE=%0\n",
        );
        assert!(is_helper(&procs[0].argv) && is_helper(&procs[1].argv));
        let l = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("engine");
        assert_eq!(l.pid, 15974);
        assert!(l.confirmed, "the engine names its session exactly");
        assert_eq!(
            l.terminal.kind(),
            "detached",
            "an engine is where a session runs, not where it is typed into"
        );
        assert!(
            link(
                &procs,
                "other",
                Agent::CLAUDE,
                Path::new("/n.jsonl"),
                cwd,
                DirectoryMatch::Unclaimed(&HashSet::new()),
                &|_| true
            )
            .is_none(),
            "neither helper is a directory candidate for any other session"
        );
    }

    /// #269: a fork's engine names its parent, and that edge reaches the row even though the
    /// transcript probe already answered `None` — so `knack deve (2)` folds under `knack deve`.
    #[test]
    fn a_fork_joins_its_family_from_the_engines_argv() {
        let child = "39c9c62e-e288-406a-923e-424ff29d6abd";
        let parent = "b0bb9596-4060-4a9b-9834-a2bc736d2f6c";
        let engine = format!(
            "claude --bg-pty-host /tmp/cc/pty/39c9c62e.sock 173 46 -- /bin --session-id {child} --fork-session --resume /Users/x/.claude/projects/p/{parent}.jsonl --name knack"
        );
        assert_eq!(
            fork_parent_from_argv(&engine),
            Some((child.to_string(), parent.to_string()))
        );
        assert_eq!(
            fork_parent_from_argv(&format!("claude --resume {child}")),
            None
        );
        assert_eq!(
            fork_parent_from_argv(&format!(
                "claude --session-id {child} --resume /p/{parent}.jsonl"
            )),
            None,
            "a resume that is not a fork names no parent"
        );

        let scratch = std::env::temp_dir().join(format!("cm-fork-{}", std::process::id()));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut st = State {
            procs: parse_ps(&format!("  15974 {engine}\n")),
            ..State::default()
        };
        st.rows
            .insert(child.into(), growth_row("/Users/x/knack", false));
        st.rows
            .insert(parent.into(), growth_row("/Users/x/knack", false));
        assert!(st.rows[child].fork_probed && st.rows[child].fork_from.is_none());
        idx.note_forks_from_argv(&mut st);
        assert_eq!(st.rows[child].fork_from.as_deref(), Some(parent));
        assert!(st.rows[parent].fork_from.is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s334: each of a fixture's processes carrying a tmux marker runs in a shell of its own under
    /// the tmux server its `TMUX` names (pid 2 where it names none), so the marker is believed, as
    /// on a machine where tmux is the nearest multiplexer up its chain.
    fn in_tmux(procs: &mut [Proc]) {
        let mut table = String::from("1 0 launchd\n2 1 tmux\n");
        for p in procs.iter().filter(|p| p.pane.is_some()) {
            let server = p.tmux_server_pid.unwrap_or(2);
            let shell = 1_000_000 + p.pid;
            table += &format!(
                "{server} 1 tmux\n{shell} {server} zsh\n{} {shell} {}\n",
                p.pid, p.exe_base
            );
        }
        apply_nesting(procs, &table);
    }

    /// #146: growth is the one signal that says WHICH session a no-id agent is driving —
    /// a transcript advances only because its own agent wrote to it. Strict on purpose: a
    /// forced pairing needs exactly one grower AND exactly one candidate, and the record is
    /// dropped the moment the process is gone.
    fn growth_row(cwd: &str, growing: bool) -> Row {
        Row {
            path: PathBuf::from("/tmp/x.jsonl"),
            agent: Agent::CLAUDE,
            cwd: Some(cwd.to_string()),
            // This helper exercises cwd-based process matching, not repo grouping; the group
            // path falls back to `cwd` when `repo` is None, so the rows still group by `cwd`.
            repo: None,
            title: "t".into(),
            tree_mtime: None,
            transcript_len: None,
            last_event: None,
            first_event: None,
            start_probed: true,
            one_shot: false,
            brief: None,
            fork_from: None,
            fork_probed: true,
            launched_by: None,
            spawned_by: None,
            spawn_probed: true,
            proved_pid: None,
            app_wrote: false,
            writer_read_at: None,
            continued_in: None,
            grew_at: growing.then(Instant::now),
            invalidated_growth: None,
            counters: None,
            title_mtime: None,
            cost: None,
        }
    }

    /// A Claude transcript for `sid` in a store under `home`, and its background job's
    /// `state.json` (`<home>/jobs/<sid's first eight characters>/`) naming `job_session`: what
    /// `job_hosts` reads (#s294).
    fn hosted_transcript(home: &Path, sid: &str, job_session: &str) -> PathBuf {
        let path = home.join("projects/-w-h").join(format!("{sid}.jsonl"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        let job = home.join("jobs").join(&sid[..8]);
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(
            job.join("state.json"),
            json!({"backend": "daemon", "template": "bg", "sessionId": job_session}).to_string(),
        )
        .unwrap();
        path
    }

    fn registry_row<'a>(snapshot: &'a Value, sid: &str) -> &'a Value {
        snapshot["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["rows"].as_array().unwrap())
            .find(|row| row["id"] == sid)
            .expect("registered session in snapshot")
    }

    fn send_links_of(facts: &[crate::state::RowFacts]) -> HashMap<String, SendLink> {
        facts
            .iter()
            .map(|f| {
                (
                    f.sid.clone(),
                    SendLink {
                        pid: f.pid,
                        pane: f.pane.clone(),
                        confirmed: f.confirmed,
                        named: f.named,
                    },
                )
            })
            .collect()
    }

    /// The owner's decision on #s258: a pane its process's own record names may be sent to beside
    /// another live session in its project in herdr (which checks the pane's session again before
    /// typing), never in tmux; and background resume still needs a quiet project.
    #[test]
    fn a_registry_named_pane_beside_a_live_sibling_takes_a_send_in_herdr_only() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-assembly-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let live = "11111111-2222-4333-8444-555555555555";
        let sibling = "22222222-2222-4333-8444-555555555555";
        let old = "33333333-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let herdr = "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n701 claude HERDR_PANE_ID=w1:p4 HERDR_SOCKET_PATH=/fixture/herdr.sock\n";
        let tmux = "700 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%6\n701 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%4\n";
        for (env, in_herdr) in [(herdr, true), (tmux, false)] {
            let mut procs = parse_ps("700 claude\n701 claude\n702 codex\n");
            for p in &mut procs {
                p.cwd = Some(cwd.into());
            }
            procs[0].native_session = Identity::Verified(live.into());
            procs[1].native_session = Identity::Verified(sibling.into());
            apply_env(&mut procs, env);
            if in_herdr {
                apply_nesting(
                    &mut procs,
                    "60 1 herdr\n61 60 zsh\n700 61 claude\n701 61 claude\n",
                );
            } else {
                in_tmux(&mut procs);
            }
            let mut st = State {
                procs,
                ..Default::default()
            };
            for (sid, age) in [(live, 300), (sibling, 200), (old, 10)] {
                let mut row = growth_row(cwd, false);
                row.tree_mtime = Some(SystemTime::now() - Duration::from_secs(age));
                st.rows.insert(sid.into(), row);
            }
            // A proof banked from growth must not keep a pid whose record names another session.
            st.rows.get_mut(old).unwrap().proved_pid = Some((700, cwd.into()));
            st.rows.get_mut(live).unwrap().grew_at = Some(Instant::now());
            st.rows.get_mut(sibling).unwrap().grew_at = Some(Instant::now());
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            let row = registry_row(&snapshot, live);
            assert_eq!(row["pid"], 700);
            assert_eq!(row["pidSource"], "claude-registry");
            assert_eq!(row["target"], if in_herdr { "w1:p6" } else { "%6" });
            assert!(st.send_links[live].confirmed);
            assert_eq!(
                row["state"], "growing",
                "identity expiry must preserve actual activity"
            );
            assert_eq!(registry_row(&snapshot, sibling)["state"], "growing");
            assert_eq!(
                row["projActive"], true,
                "the resume restriction remains visible"
            );
            assert!(
                registry_row(&snapshot, old).get("pid").is_none(),
                "a newer history cannot borrow the registered process"
            );
            if in_herdr {
                assert_eq!(row["injectable"], true);
                assert!(matches!(
                    pane_send_target(&st, live),
                    Ok((700, PaneAddr::Herdr { .. }))
                ));
            } else {
                assert_ne!(
                    row["injectable"], true,
                    "tmux keeps the one-live-session rule"
                );
                assert_eq!(
                    pane_send_target(&st, live),
                    Err(SendRefusal::ProjectHasActiveSession)
                );
            }
            assert_eq!(
                send_liveness_ok(
                    old,
                    Some(cwd),
                    &st.send_links,
                    &st.procs,
                    Agent::CLAUDE,
                    |_| Some(cwd.into()),
                    |_| None
                ),
                Err(SendRefusal::ProjectHasActiveSession)
            );
            // Alone in its project, the tmux pane takes the send as before.
            st.procs.retain(|p| p.pid != 701);
            st.send_links.remove(sibling);
            assert!(pane_send_target(&st, live).is_ok());
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The registry admits the very process it names. A background session's pane is its
    /// `claude attach` client, a different pid, so beside a live sibling that pane is refused.
    #[test]
    fn an_attach_client_beside_a_live_sibling_is_not_admitted_by_its_engines_record() {
        let sid = "11111111-2222-4333-8444-555555555555";
        let sibling = "22222222-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let client = "/Applications/Claude Code/claude";
        let mut procs = parse_ps_with(
            &format!(
                "700 claude --bg-pty-host -- claude --session-id {sid}\n800 {client} attach {}\n701 claude\n",
                &sid[..8]
            ),
            &|path| !path.starts_with('/') || path == client,
        );
        assert!(
            procs[1].attach_client(),
            "the client is read past a spaced path"
        );
        assert_eq!(
            procs[1].session_ref(),
            Some(SessionRef::Prefix(sid[..8].into()))
        );
        for p in &mut procs {
            p.cwd = Some(cwd.into());
        }
        procs[0].native_session = Identity::Verified(sid.into());
        apply_env(
            &mut procs,
            "800 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n701 claude HERDR_PANE_ID=w1:p4 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "60 1 herdr\n61 60 zsh\n800 61 claude\n701 61 claude\n",
        );
        let linked = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/fixture/session.jsonl"),
            Some(cwd),
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .unwrap();
        assert_eq!(linked.pid, 800);
        let mut st = State {
            procs,
            ..Default::default()
        };
        for s in [sid, sibling] {
            st.rows.insert(s.into(), growth_row(cwd, false));
        }
        st.send_links.insert(
            sid.into(),
            SendLink {
                pid: Some(800),
                pane: linked.terminal.pane_addr(),
                confirmed: linked.confirmed,
                named: linked.named,
            },
        );
        st.send_links.insert(
            sibling.into(),
            SendLink {
                pid: Some(701),
                confirmed: true,
                ..Default::default()
            },
        );
        assert_eq!(
            pane_send_target(&st, sid),
            Err(SendRefusal::ProjectHasActiveSession)
        );
    }

    /// Helpers record a session that never gets a transcript, and a process whose cwd is unknown
    /// is in no project: neither keeps a project occupied.
    #[test]
    fn helpers_and_processes_of_unknown_cwd_occupy_no_project() {
        let sid = "11111111-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let links = HashMap::new();
        for argv in [
            "claude daemon run",
            "claude --bg-spare",
            "claude bg-pty-host",
        ] {
            let mut procs = parse_ps(&format!("700 {argv}\n"));
            procs[0].cwd = Some(cwd.into());
            procs[0].native_session = Identity::Verified(sid.into());
            assert!(
                !unresolved_registry_writer(&procs, Agent::CLAUDE, Some(cwd), &links),
                "{argv}"
            );
        }
        let mut procs = parse_ps("700 claude\n");
        procs[0].native_session = Identity::Verified(sid.into());
        assert!(!unresolved_registry_writer(
            &procs,
            Agent::CLAUDE,
            Some(cwd),
            &links
        ));
        procs[0].cwd = Some(cwd.into());
        assert!(unresolved_registry_writer(
            &procs,
            Agent::CLAUDE,
            Some(cwd),
            &links
        ));
        assert!(!unresolved_registry_writer(
            &procs,
            Agent::CLAUDE,
            Some("/fixture/other"),
            &links
        ));
    }

    #[test]
    fn native_registry_switches_override_launch_arguments_and_retained_growth() {
        let old = "11111111-2222-4333-8444-555555555555";
        let current = "22222222-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!("700 claude --resume {old}\n"));
        procs[0].native_session = Identity::Verified(current.into());
        procs[0].cwd = Some("/fixture/project".into());
        let unique = |_: &str| true;
        assert!(link(
            &procs,
            old,
            Agent::CLAUDE,
            Path::new("/old.jsonl"),
            Some("/fixture/project"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &unique
        )
        .is_none());
        let linked = link(
            &procs,
            current,
            Agent::CLAUDE,
            Path::new("/current.jsonl"),
            Some("/fixture/project"),
            DirectoryMatch::Disabled,
            &unique,
        )
        .unwrap();
        assert_eq!(linked.pid, 700);
        assert!(linked.confirmed);
        assert!(
            !linked.named,
            "registry identity does not expand argv-based grant carryover"
        );
        // No usable record (none written, or one that did not verify): the argv's
        // `--resume <id>` names the session exactly, as before the record was read.
        procs[0].native_session = Identity::Missing;
        let named = link(
            &procs,
            old,
            Agent::CLAUDE,
            Path::new("/old.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &unique,
        )
        .unwrap();
        assert!(named.confirmed && named.named);
    }

    /// A record that did not verify is no record: the scan reads it as Missing, so the argv rules
    /// and the directory rule apply exactly as they did before records were read.
    #[test]
    fn an_unverified_record_leaves_the_process_to_the_argv_and_directory_rules() {
        let root =
            std::env::temp_dir().join(format!("cm-registry-unverified-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        let pid = std::process::id();
        // A start no process has: the record names this pid but was not written by it.
        std::fs::write(
            root.join("sessions").join(format!("{pid}.json")),
            json!({"pid": pid, "sessionId": "11111111-2222-4333-8444-555555555555",
                   "procStart": "Thu Jan  1 00:00:00 1970"})
            .to_string(),
        )
        .unwrap();
        let mut procs = parse_ps(&format!("{pid} claude\n"));
        apply_registry(&mut procs, &root);
        assert_eq!(procs[0].native_session, Identity::Missing);
        let unique = |_: &str| true;
        let guessed = link(
            &procs,
            "22222222-2222-4333-8444-555555555555",
            Agent::CLAUDE,
            Path::new("/newest.jsonl"),
            Some("/fixture/project"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &unique,
        );
        assert!(guessed.is_none(), "this process has no cwd in the fixture");
        procs[0].cwd = Some("/fixture/project".into());
        let guessed = link(
            &procs,
            "22222222-2222-4333-8444-555555555555",
            Agent::CLAUDE,
            Path::new("/newest.jsonl"),
            Some("/fixture/project"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &unique,
        )
        .unwrap();
        assert!(
            guessed.confirmed,
            "the lone process in the directory pairs, as on main"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn native_registry_owner_exit_does_not_transfer_observed_growth() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-exit-growth-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let native = "11111111-2222-4333-8444-555555555555";
        let legacy = "22222222-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let mut procs = parse_ps("700 claude\n701 claude\n");
        for p in &mut procs {
            p.cwd = Some(cwd.into());
            p.pane = Some(format!("%{}", p.pid));
            p.tmux_sock = Some("fixture".into());
        }
        in_tmux(&mut procs);
        procs[1].native_session = Identity::Verified(native.into());
        let mut st = State {
            procs,
            ..Default::default()
        };
        for (sid, age) in [(native, 10), (legacy, 0)] {
            let mut row = growth_row(cwd, true);
            row.tree_mtime = Some(SystemTime::now() - Duration::from_secs(age));
            st.rows.insert(sid.into(), row);
        }
        idx.prove_by_growth(&mut st);
        let before = idx.assemble(&st, &mut Vec::new());
        assert_eq!(registry_row(&before, native)["pid"], 701);
        assert_eq!(registry_row(&before, legacy)["pid"], 700);
        st.procs.retain(|p| p.pid == 700);
        for _ in 0..3 {
            idx.prove_by_growth(&mut st);
            assert!(st.rows[native].proved_pid.is_none(),
                "a departed native owner's write cannot prove the surviving process owns its session");
            let mut facts = Vec::new();
            let snapshot = idx.assemble(&st, &mut facts);
            assert!(registry_row(&snapshot, native).get("pid").is_none());
            assert_eq!(
                registry_row(&snapshot, native)["state"],
                "growing",
                "recent activity remains visible after ownership ends"
            );
            assert_eq!(registry_row(&snapshot, legacy)["pid"], 700);
            assert_eq!(registry_row(&snapshot, legacy)["injectable"], true);
            st.send_links = facts
                .iter()
                .map(|f| {
                    (
                        f.sid.clone(),
                        SendLink {
                            pid: f.pid,
                            pane: f.pane.clone(),
                            confirmed: f.confirmed,
                            named: f.named,
                        },
                    )
                })
                .collect();
            assert!(pane_target_from(Agent::CLAUDE, &st.send_links[legacy]).is_ok());
            assert!(
                !project_has_other_live(
                    legacy,
                    Some(cwd),
                    &st.send_links,
                    |_| Some(cwd.into()),
                    |_| None
                ),
                "no departed session remains as a phantom sibling in the pane send guard"
            );
            assert!(!unresolved_registry_writer(
                &st.procs,
                Agent::CLAUDE,
                Some(cwd),
                &st.send_links
            ));
        }
        // New legacy advancement can still establish ownership after native evidence ends.
        st.rows.get_mut(native).unwrap().grew_at = Some(Instant::now());
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows[native].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(700)
        );
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_prevents_growth_from_claiming_a_different_session() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-growth-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let live = "11111111-2222-4333-8444-555555555555";
        let old = "22222222-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n");
        procs[0].native_session = Identity::Verified(live.into());
        procs[0].cwd = Some("/fixture/project".into());
        let mut st = State {
            procs,
            ..Default::default()
        };
        st.rows
            .insert(live.into(), growth_row("/fixture/project", false));
        st.rows
            .insert(old.into(), growth_row("/fixture/project", true));
        idx.prove_by_growth(&mut st);
        assert!(st.rows[old].proved_pid.is_none());
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_contradiction_discards_growth_before_a_record_disappears() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-proof-expiry-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let old = "11111111-2222-4333-8444-555555555555";
        let current = "22222222-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        for (identity, extra_process, registered) in [
            (Identity::Verified(current.into()), false, 0),
            (Identity::Verified(current.into()), true, 0),
            (Identity::Verified(old.into()), false, 0),
            (Identity::Verified(old.into()), true, 0),
            (Identity::Verified(old.into()), true, 1),
        ] {
            let mut procs = parse_ps(if extra_process {
                "700 claude\n701 claude\n"
            } else {
                "700 claude\n"
            });
            for p in &mut procs {
                p.cwd = Some(cwd.into());
                p.pane = Some(format!("%{}", p.pid));
                p.tmux_sock = Some("fixture".into());
            }
            in_tmux(&mut procs);
            procs[registered].native_session = identity;
            let mut st = State {
                procs,
                ..Default::default()
            };
            let mut past = growth_row(cwd, true);
            past.proved_pid = Some((700, cwd.into()));
            past.tree_mtime = Some(SystemTime::now() - Duration::from_secs(10));
            st.rows.insert(old.into(), past);
            let mut now = growth_row(cwd, false);
            now.tree_mtime = Some(SystemTime::now());
            st.rows.insert(current.into(), now);
            idx.prove_by_growth(&mut st);
            assert!(
                st.rows[old].proved_pid.is_none(),
                "native-superseded proof expires"
            );
            let first_snapshot = idx.assemble(&st, &mut Vec::new());
            let native_owned = st
                .procs
                .iter()
                .any(|p| p.native_session.session() == Some(old));
            // A process whose record names a session is an explicit owner, so `current` leaves
            // the directory's recency to `old` and an unnamed process there pairs with it (#s250).
            let unnamed_left = st
                .procs
                .iter()
                .any(|p| p.native_session.session().is_none());
            assert_eq!(
                registry_row(&first_snapshot, old).get("pid").is_some(),
                native_owned || unnamed_left,
                "native ownership supplies a current link without retaining the legacy proof"
            );
            for p in &mut st.procs {
                p.native_session = Identity::Missing;
            }
            // A production scan runs growth attribution again before assembling the row.
            idx.prove_by_growth(&mut st);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            let old_row = registry_row(&snapshot, old);
            assert!(
                old_row.get("pid").is_none(),
                "missing identity cannot revive old proof"
            );
            assert_ne!(old_row["injectable"], true);
            // New transcript advancement may supply new legacy evidence after the transition.
            st.rows.get_mut(old).unwrap().grew_at = Some(Instant::now());
            idx.prove_by_growth(&mut st);
            assert_eq!(st.rows[old].proved_pid.is_some(), !extra_process);
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_identity_now_does_not_make_earlier_growth_unambiguous() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-earlier-growth-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut procs = parse_ps("700 claude\n701 claude\n");
        for p in &mut procs {
            p.cwd = Some("/fixture/project".into());
            p.pane = Some(format!("%{}", p.pid));
            p.tmux_sock = Some("fixture".into());
        }
        in_tmux(&mut procs);
        let mut st = State {
            procs,
            ..Default::default()
        };
        st.rows
            .insert("growing".into(), growth_row("/fixture/project", true));
        st.rows.get_mut("growing").unwrap().tree_mtime = Some(SystemTime::now());
        // A valid different session identifies the writer only NOW. It cannot prove that the
        // other process wrote during the earlier growth window.
        st.procs[0].native_session =
            Identity::Verified("11111111-2222-4333-8444-555555555555".into());
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows["growing"].proved_pid.is_none(),
            "current identity cannot narrow historical growth ambiguity"
        );
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_unproved_growth_expires_before_identity_disappears() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-pending-growth-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let old = "11111111-2222-4333-8444-555555555555";
        let current = "22222222-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        for (identity, missing_cwd) in [
            (Identity::Verified(current.into()), false),
            (Identity::Verified(current.into()), true),
        ] {
            let mut procs = parse_ps("700 claude\n");
            procs[0].pane = Some("%0".into());
            procs[0].tmux_sock = Some("fixture".into());
            in_tmux(&mut procs);
            if !missing_cwd {
                procs[0].cwd = Some(cwd.into());
            }
            procs[0].native_session = identity;
            let mut st = State {
                procs,
                ..Default::default()
            };
            let mut past = growth_row(cwd, true);
            past.tree_mtime = Some(SystemTime::now() - Duration::from_secs(10));
            st.rows.insert(old.into(), past);
            let mut now = growth_row(cwd, false);
            now.tree_mtime = Some(SystemTime::now());
            st.rows.insert(current.into(), now);
            idx.prove_by_growth(&mut st);
            let first = idx.assemble(&st, &mut Vec::new());
            assert!(registry_row(&first, old).get("pid").is_none());
            st.procs[0].native_session = Identity::Missing;
            st.procs[0].cwd = Some(cwd.into());
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            let next = idx.assemble(&st, &mut facts);
            assert!(registry_row(&next, old).get("pid").is_none(),
                "an unproved pre-contradiction write cannot gain authority after identity disappears");
            st.send_links = facts
                .iter()
                .map(|f| {
                    (
                        f.sid.clone(),
                        SendLink {
                            pid: f.pid,
                            pane: f.pane.clone(),
                            confirmed: f.confirmed,
                            named: f.named,
                        },
                    )
                })
                .collect();
            assert!(st.send_links[old].pid.is_none());
            assert_eq!(st.send_links[current].pid, Some(700));
            assert!(
                !project_has_other_live(
                    current,
                    Some(cwd),
                    &st.send_links,
                    |_| Some(cwd.into()),
                    |_| None
                ),
                "no phantom sibling reaches the send guard"
            );
            let following = idx.assemble(&st, &mut Vec::new());
            assert_eq!(registry_row(&following, current)["injectable"], true);
            st.rows.get_mut(old).unwrap().grew_at = Some(Instant::now());
            idx.prove_by_growth(&mut st);
            assert_eq!(
                st.rows[old].proved_pid.as_ref().map(|(pid, _)| *pid),
                Some(700)
            );
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_worker_still_blocks_background_resume() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-occupied-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let active = "11111111-2222-4333-8444-555555555555";
        let idle = "22222222-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let mut procs = parse_ps(&format!("700 claude -p --resume {active}\n"));
        procs[0].cwd = Some(cwd.into());
        let mut st = State {
            procs,
            ..Default::default()
        };
        let mut worker = growth_row(cwd, false);
        worker.one_shot = true;
        st.rows.insert(active.into(), worker);
        st.rows.insert(idle.into(), growth_row(cwd, false));
        for identity in [Identity::Verified(active.into()), Identity::Missing] {
            st.procs[0].native_session = identity;
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            let links = send_links_of(&facts);
            for sid in [active, idle] {
                assert!(
                    send_liveness_ok(
                        sid,
                        Some(cwd),
                        &links,
                        &st.procs,
                        Agent::CLAUDE,
                        |_| Some(cwd.into()),
                        |_| None
                    )
                    .is_err(),
                    "a still-running worker must not make its project resumable"
                );
            }
            // Without a record the worker is linked by its argv's `--resume`, as on main.
            assert_eq!(links[active].pid, Some(700));
            if st.procs[0].native_session.session().is_some() {
                assert!(
                    send_liveness_ok(
                        idle,
                        Some(cwd),
                        &links,
                        &st.procs,
                        Agent::CLAUDE,
                        |_| Some(cwd.into()),
                        |sid| (sid == active).then(|| idle.into())
                    )
                    .is_ok(),
                    "an identified coordinator's own worker keeps its existing exception"
                );
                let worker = st.rows.remove(active).unwrap();
                let snapshot = idx.assemble(&st, &mut Vec::new());
                assert_eq!(registry_row(&snapshot, idle)["projActive"], true);
                assert!(
                    send_liveness_ok(
                        idle,
                        Some(cwd),
                        &HashMap::new(),
                        &st.procs,
                        Agent::CLAUDE,
                        |_| Some(cwd.into()),
                        |_| None
                    )
                    .is_err(),
                    "an unindexed native session still occupies its project"
                );
                st.rows.insert(active.into(), worker);
            }
        }
        st.procs.clear();
        assert!(send_liveness_ok(
            idle,
            Some(cwd),
            &HashMap::new(),
            &st.procs,
            Agent::CLAUDE,
            |_| None,
            |_| None
        )
        .is_ok());
        std::fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    fn native_registry_ownership_beats_other_processes_stale_arguments() {
        let sid = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!("600 claude --resume {sid}\n700 claude\n"));
        apply_env(
            &mut procs,
            "600 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%1\n700 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%2\n",
        );
        in_tmux(&mut procs);
        procs[1].native_session = Identity::Verified(sid.into());
        let linked = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/fixture/session.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .unwrap();
        assert_eq!(linked.pid, 700);
        assert_eq!(linked.terminal.target(), Some("%2"));
        procs[1].argv = format!("claude --bg-pty-host -- --session-id {sid}");
        let helper = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/fixture/session.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .unwrap();
        assert_eq!(
            helper.pid, 700,
            "a native helper cannot borrow a stale resume pane"
        );
        assert_eq!(helper.terminal.kind(), "detached");
        // A native background engine's inherited pane remains unusable, while its actual
        // attach client can still supply the terminal for this same session.
        procs.extend(parse_ps(&format!("800 claude attach {}\n", &sid[..8])));
        apply_env(
            &mut procs,
            "800 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%3\n",
        );
        in_tmux(&mut procs);
        let attached = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/fixture/session.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .unwrap();
        assert_eq!(attached.pid, 800);
        assert_eq!(attached.terminal.target(), Some("%3"));
    }

    #[test]
    fn native_registry_workers_reserve_sessions_and_bank_exact_parents() {
        let scratch =
            std::env::temp_dir().join(format!("cm-registry-workers-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let native = "11111111-2222-4333-8444-555555555555";
        let legacy = "22222222-2222-4333-8444-555555555555";
        let parent_a = "33333333-2222-4333-8444-555555555555";
        let parent_b = "44444444-2222-4333-8444-555555555555";
        let cwd = "/fixture/project";
        let mut procs = parse_ps("700 claude -p native\n701 claude -p legacy\n702 claude\n");
        for p in &mut procs {
            p.cwd = Some(cwd.into());
        }
        procs[0].started = Some(1_000);
        procs[0].native_session = Identity::Verified(native.into());
        procs[0].parent_session = Some(parent_a.into());
        procs[1].started = Some(1_002);
        procs[1].parent_session = Some(parent_b.into());
        let sessions = [(native, cwd, 1_001), (legacy, cwd, 1_003)];
        let pairs = pair_one_shots(&procs, sessions);
        assert_eq!(
            pairs[native],
            OneShotPair {
                pid: 700,
                evidence: OneShotEvidence::Registered
            },
            "the native owner reserves its session"
        );
        assert_eq!(
            pairs[legacy],
            OneShotPair {
                pid: 701,
                evidence: OneShotEvidence::Timed { rivals: 0 }
            }
        );
        let mut st = State {
            procs,
            ..Default::default()
        };
        for (sid, _, first) in sessions {
            let mut row = growth_row(cwd, true);
            row.one_shot = true;
            row.first_event = Some(first);
            row.tree_mtime = Some(SystemTime::now());
            st.rows.insert(sid.into(), row);
        }
        for parent in [parent_a, parent_b] {
            st.rows.insert(parent.into(), growth_row(cwd, false));
        }
        st.rows.get_mut(parent_a).unwrap().tree_mtime =
            Some(SystemTime::now() - Duration::from_secs(10));
        idx.prove_by_growth(&mut st);
        idx.bank_started_by(&mut st);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(registry_row(&snapshot, native)["pid"], 700);
        assert_eq!(registry_row(&snapshot, legacy)["pid"], 701);
        assert_eq!(registry_row(&snapshot, native)["state"], "growing");
        assert_eq!(registry_row(&snapshot, legacy)["state"], "growing");
        assert_eq!(registry_row(&snapshot, parent_a)["pid"], 702);
        assert_eq!(st.started_by(native), Some(parent_a));
        assert_eq!(st.started_by(legacy), Some(parent_b));
        // A later registry record for the legacy worker preserves both original parent edges.
        st.procs[1].native_session = Identity::Verified(legacy.into());
        idx.prove_by_growth(&mut st);
        idx.bank_started_by(&mut st);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(registry_row(&snapshot, native)["state"], "growing");
        assert_eq!(registry_row(&snapshot, legacy)["state"], "growing");
        assert_eq!(st.started_by(native), Some(parent_a));
        let reloaded = read_started_by(&scratch.join("cache").join(STARTED_BY_FILE));
        assert_eq!(reloaded[native], parent_a);
        assert_eq!(reloaded[legacy], parent_b);
        let again = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        assert_eq!(again.state.lock().unwrap().started_by_edges, reloaded);
        idx.bank_started_by(&mut st);
        assert_eq!(
            st.started_by(native),
            Some(parent_a),
            "stable on the next scan"
        );
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// Sessions in different SUBDIRS of one repo collapse into a single project group
    /// (keyed by `repo`), while a session under no repo stands alone (fallback to `cwd`). The
    /// grouping keys off `repo`; `cwd` is untouched, so the process matching that keys off it
    /// (siblings/proved_pid) is unaffected.
    #[test]
    fn subdir_sessions_group_under_their_repo() {
        let scratch = std::env::temp_dir().join(format!("cm-group-{}", std::process::id()));
        // `assemble` reads the consent store, which resolves `state_dir()` — so this test must
        // pin it to a scratch (#153), not lean on whatever OTHER concurrent test happened to have
        // the env set. It was the one assemble-caller without the guard, and it flaked under a
        // parallel run whose scheduling left no sibling guard live at the moment it called through.
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut st = State::default();
        let mut a = growth_row("/repo/crate-a", false);
        a.repo = Some("/repo".into());
        let mut b = growth_row("/repo/crate-b", false);
        b.repo = Some("/repo".into());
        let solo = growth_row("/loose", false); // repo: None ⇒ falls back to cwd
        st.rows.insert("a".into(), a);
        st.rows.insert("b".into(), b);
        st.rows.insert("solo".into(), solo);

        let v: Value = idx.assemble(&st, &mut Vec::new());
        let groups = v["groups"].as_array().unwrap();

        let repo = groups
            .iter()
            .find(|g| g["ignoreKey"] == "p:/repo")
            .expect("the two subdir sessions share one repo group");
        assert_eq!(repo["total"].as_u64(), Some(2));
        let ids: Vec<&str> = repo["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&"a") && ids.contains(&"b"));
        // A subdir never forms its own group…
        assert!(groups.iter().all(|g| g["ignoreKey"] != "p:/repo/crate-a"));
        // …and a repo-less session still stands alone under its own cwd.
        assert!(groups.iter().any(|g| g["ignoreKey"] == "p:/loose"));
    }

    /// #373: a session started in another session's scratch — knack's `claude -p` in a worktree
    /// under its scratchpad — is listed in THAT session's project group (the owner: "group them
    /// under knack"), not as a project of its own, also two levels down; a session whose recorded
    /// owner this index does not know keeps its own group.
    #[test]
    fn a_session_started_in_another_s_scratch_groups_under_its_project() {
        let scratch = std::env::temp_dir().join(format!("cm-scratch-group-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut st = State::default();
        let parent = "96b453d7-0d7b-4e63-af27-4f7e0ef030eb";
        let mut knack = growth_row("/w/knack", false);
        knack.repo = Some("/w/knack".into());
        let wt = format!("/private/tmp/claude-502/-w-knack/{parent}/scratchpad/wt-240");
        let mut child = growth_row(&wt, false);
        child.repo = Some(wt.clone()); // a worktree is a git root of its own
        child.spawned_by = Some(parent.into());
        let child_id = "2eecdbdc-4a29-42ae-9177-ba338c8c34ab";
        let wt2 = format!("/private/tmp/claude-502/-w-knack/{child_id}/scratchpad/wt-ci");
        let mut grandchild = growth_row(&wt2, false);
        grandchild.repo = Some(wt2.clone());
        grandchild.spawned_by = Some(child_id.into());
        let mut orphan = growth_row(
            "/private/tmp/claude-502/-w-x/aaaaaaaa-0000-4000-8000-000000000000/scratchpad/wt-9",
            false,
        );
        orphan.spawned_by = Some("aaaaaaaa-0000-4000-8000-000000000000".into()); // no such session here
        st.rows.insert(parent.into(), knack);
        st.rows.insert(child_id.into(), child);
        st.rows.insert("grandchild".into(), grandchild);
        st.rows.insert("orphan".into(), orphan);

        let v: Value = idx.assemble(&st, &mut Vec::new());
        let groups = v["groups"].as_array().unwrap();
        let knack = groups
            .iter()
            .find(|g| g["ignoreKey"] == "p:/w/knack")
            .expect("the knack group");
        let ids: Vec<&str> = knack["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&parent) && ids.contains(&child_id) && ids.contains(&"grandchild"),
            "the worktree sessions sit in the knack group, two levels down too: {ids:?}"
        );
        assert!(
            groups.iter().all(
                |g| !g["ignoreKey"].as_str().unwrap_or("").contains("wt-240")
                    && !g["ignoreKey"].as_str().unwrap_or("").contains("wt-ci")
            ),
            "no worktree forms a project group: {:?}",
            groups.iter().map(|g| &g["ignoreKey"]).collect::<Vec<_>>()
        );
        assert!(
            groups.iter().any(|g| g["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == "orphan")
                && g["ignoreKey"] != "p:/w/knack"),
            "an owner this index does not know leaves the row where its own cwd puts it"
        );
    }

    #[test]
    fn growth_proves_which_session_an_agent_is_driving() {
        let scratch = std::env::temp_dir().join(format!("cm-proof-{}", std::process::id()));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let cwd = "/Users/x/proj";
        let procs = |spec: &str, lsof: &str| {
            let mut p = parse_ps(spec);
            apply_lsof(&mut p, lsof);
            p
        };

        // One grower, one candidate — the pairing is forced.
        let mut st = State {
            procs: procs(
                "  900 claude
",
                "p900
fcwd
n/Users/x/proj
",
            ),
            ..State::default()
        };
        st.rows.insert("live".into(), growth_row(cwd, true));
        st.rows.insert("old".into(), growth_row(cwd, false));
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows["live"].proved_pid.as_ref().map(|(p, _)| *p),
            Some(900),
            "the growing session is the one being written"
        );
        assert!(
            st.rows["old"].proved_pid.is_none(),
            "the quiet one proves nothing"
        );

        // The proof OUTLIVES the growth that established it — that is the point.
        st.rows.get_mut("live").unwrap().grew_at = None;
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows["live"].proved_pid.is_some(),
            "banked, not recomputed"
        );

        // …but not the process. A dead pid takes its proof with it.
        st.procs.clear();
        idx.prove_by_growth(&mut st);
        assert!(st.rows["live"].proved_pid.is_none(), "no process, no proof");

        // Two growers in one directory force nothing.
        let mut st2 = State {
            procs: procs(
                "  900 claude
",
                "p900
fcwd
n/Users/x/proj
",
            ),
            ..State::default()
        };
        st2.rows.insert("a".into(), growth_row(cwd, true));
        st2.rows.insert("b".into(), growth_row(cwd, true));
        idx.prove_by_growth(&mut st2);
        assert!(
            st2.rows["a"].proved_pid.is_none() && st2.rows["b"].proved_pid.is_none(),
            "ambiguous growth is not evidence"
        );

        // Neither do two candidate processes.
        let mut st3 = State {
            procs: procs(
                "  900 claude
  901 claude
",
                "p900
fcwd
n/Users/x/proj
p901
fcwd
n/Users/x/proj
",
            ),
            ..State::default()
        };
        st3.rows.insert("live".into(), growth_row(cwd, true));
        idx.prove_by_growth(&mut st3);
        assert!(
            st3.rows["live"].proved_pid.is_none(),
            "which process wrote it?"
        );
    }

    /// #s89: the daily review's `claude -p` wrote a session in a directory where the person's
    /// interactive session sat idle. The one-shot was the lone grower and the person's process the
    /// lone candidate, so growth "proved" the finished worker was written by that process, and the
    /// banked proof kept it live, in the person's pane, for as long as the process lived. A
    /// one-shot proves nothing; and once the person's session grows, the pid is its alone.
    #[test]
    fn a_one_shot_s_growth_never_proves_the_interactive_process_beside_it() {
        let scratch = std::env::temp_dir().join(format!("cm-proof-s89-{}", std::process::id()));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let cwd = "/Users/x/proj";
        let mut procs = parse_ps("  900 claude --dangerously-skip-permissions --resume\n");
        apply_lsof(&mut procs, "p900\nfcwd\nn/Users/x/proj\n");
        let mut st = State {
            procs,
            ..State::default()
        };
        let mut worker = growth_row(cwd, true);
        worker.one_shot = true;
        st.rows.insert("worker".into(), worker);
        st.rows.insert("person".into(), growth_row(cwd, false));
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows["worker"].proved_pid.is_none(),
            "a one-shot's growth proves nothing about the interactive process beside it"
        );

        // A proof banked before this fix, or by a session the process has since left, gives way to
        // the session the process writes now.
        st.rows.get_mut("worker").unwrap().proved_pid = Some((900, cwd.to_string()));
        st.rows.get_mut("worker").unwrap().grew_at = None;
        st.rows.get_mut("person").unwrap().grew_at = Some(Instant::now());
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows["person"].proved_pid.as_ref().map(|(p, _)| *p),
            Some(900),
            "the session it writes now holds the pid"
        );
        assert!(
            st.rows["worker"].proved_pid.is_none(),
            "and no other session keeps a proof on it"
        );
    }

    /// The knack bug: a session really hosted in a `tmux -L knack` pane reported "detached"
    /// because an OLDER agent process sharing its cwd matched the heuristic first. Among
    /// equally-eligible candidates the one with a real terminal wins.
    #[test]
    fn the_cwd_heuristic_prefers_a_terminal_hosted_process() {
        let mut procs = parse_ps("  700 claude\n  900 claude\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/Users/hong/code/knack\np900\nfcwd\nn/Users/hong/code/knack\n",
        );
        // The older pid is detached; the newer one is the pane the user is sitting in.
        apply_env(
            &mut procs,
            "  900 claude TMUX=/private/tmp/tmux-502/knack-98db47,8436,0 TMUX_PANE=%0\n",
        );
        in_tmux(&mut procs);

        let l = link(
            &procs,
            "sid",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            Some("/Users/hong/code/knack"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("cwd link");
        assert_eq!(l.pid, 900, "the tmux-hosted process, not the first match");
        assert!(
            !l.confirmed,
            "two agent processes in one directory: a pick, not a proof (#269)"
        );
        assert_eq!(l.terminal.kind(), "tmux");
        assert_eq!(l.terminal.target(), Some("%0"));
        assert!(
            matches!(&l.terminal, Terminal::Tmux { sock: Some(s), .. } if s == "knack-98db47"),
            "a per-project tmux server names the socket its pane id is scoped to"
        );

        // With no terminal anywhere the choice must still be deterministic, not ps order.
        let mut bare = parse_ps("  900 claude\n  700 claude\n");
        apply_lsof(
            &mut bare,
            "p700\nfcwd\nn/Users/hong/code/knack\np900\nfcwd\nn/Users/hong/code/knack\n",
        );
        let l = link(
            &bare,
            "sid",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            Some("/Users/hong/code/knack"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("cwd link");
        assert_eq!(
            l.pid, 700,
            "ties break on pid, whatever order ps listed them"
        );
        assert!(!l.confirmed, "still two candidates");
    }

    #[test]
    fn is_agent_exe_recognizes_the_builtin_basenames_only() {
        assert!(is_agent_exe("claude", "claude"));
        assert!(is_agent_exe("codex", "codex --model gpt-5"));
        assert!(is_agent_exe("qoderwork", "qoderwork"));
        assert!(is_agent_exe("qoder", "qoder"));
        // The Qoder CLI's binary is `qodercli` (#s935): missed, its live session read as finished.
        assert!(is_agent_exe("qodercli", "qodercli -p hello"));
        assert!(is_agent_exe("agy", "agy"));
        assert!(is_agent_exe(
            "QwenWorkCN",
            "/Applications/QwenWorkCN.app/Contents/MacOS/QwenWorkCN"
        ));
        assert!(is_agent_exe("qwenwork", "qwenwork"));
        // A wrapper is NOT an agent without a configured pattern: the interpreter's basename
        // says nothing, and matching its command line by default would claim every `node`.
        assert!(!is_agent_exe("npx", "npx codex --model gpt-5"));
        assert!(!is_agent_exe("node", "node ./node_modules/.bin/codex"));
    }

    /// The monitor names a process's agent exactly as the engine names a label (#s935): every
    /// binary name, in any case, places the agent `Agent::from_label` gives it, and a name it
    /// does not know places none.
    #[test]
    fn a_process_s_agent_is_the_engine_s_label_for_its_binary() {
        let names = [
            ("claude", Agent::CLAUDE),
            ("codex", Agent::CODEX),
            ("qoderwork", Agent::QODERWORK),
            ("qoder", Agent::QODER),
            ("qodercli", Agent::QODER),
            ("qwenwork", Agent::QWENWORK),
            ("qwenworkcn", Agent::QWENWORK),
            ("agy", Agent::ANTIGRAVITY),
            ("antigravity", Agent::ANTIGRAVITY),
        ];
        for (name, agent) in names {
            assert_eq!(
                Agent::from_label(name),
                Some(agent),
                "{name}: the engine's label"
            );
            assert_eq!(builtin_agent(name), Some(agent), "{name}: the monitor's");
            assert_eq!(
                builtin_agent(&name.to_ascii_uppercase()),
                Some(agent),
                "{name}: any case"
            );
        }
        for name in ["node", "npx", "bash", "qoder-helper", ""] {
            assert_eq!(builtin_agent(name), None, "{name}: no agent");
        }
    }

    #[test]
    fn agent_patterns_parse_by_kind_and_default_to_basename() {
        // The parsed form is tested directly rather than through $CLAUDE_MONITOR_AGENT_PATTERNS:
        // the variable is read once per process, and a test that mutates the environment would
        // race every other test in the binary for a value none of them can restore in time.
        let pats = AgentPattern::parse("argv:npx codex, basename:my-agent ,my-other-agent, ,");
        assert_eq!(pats.len(), 3, "empty entries are skipped");

        // argv: sees the wrapper's command line, whatever the interpreter is called.
        assert!(pats[0].matches("npx", "npx codex --model gpt-5"));
        assert!(!pats[0].matches("npx", "npx tsc"));

        // basename: stays out of the command line entirely.
        assert!(pats[1].matches("MY-AGENT", "anything"), "case-insensitive");
        assert!(!pats[1].matches("bash", "bash /usr/local/bin/my-agent"));

        // A bare entry is a basename, not a substring of argv.
        assert!(pats[2].matches("my-other-agent", ""));
        assert!(!pats[2].matches("bash", "bash /usr/local/bin/my-other-agent"));
    }

    /// The process table's start time is `now` less `ps`'s elapsed time (#s50).
    #[test]
    fn a_process_start_is_now_less_its_elapsed_time() {
        let mut procs = parse_ps("  7 claude -p hi\n");
        apply_tty(&mut procs, "  7 ?? 01:40\n", 1_000);
        assert_eq!(procs[0].started, Some(900));
        assert!(procs[0].tty.is_none());
    }

    /// #s50: a one-shot carries its PROMPT in argv, so a session id the prompt mentions never
    /// names it; its flags still do.
    #[test]
    fn a_one_shot_is_named_by_its_flags_never_by_its_prompt() {
        let sid = "19fe604e-d16f-4bbe-adfc-c6ff07463983";
        let brief =
            format!("claude -p Review the run of {sid} and report --output-format stream-json");
        assert!(argv_says_one_shot(&brief));
        assert_eq!(session_ref(&brief), None);
        let resumed = format!("claude -p next --resume {sid} --output-format stream-json");
        assert_eq!(session_ref(&resumed), Some(SessionRef::Exact(sid.into())));
        assert!(!argv_says_one_shot(
            "claude --dangerously-skip-permissions --resume"
        ));
        // Linked by its flag, a resumed one-shot is still headless: never the pane it inherited.
        let mut procs = parse_ps(&format!("  401 {resumed}\n"));
        apply_env(
            &mut procs,
            "  401 claude TMUX=/private/tmp/tmux-501/default,88,0 TMUX_PANE=%0\n",
        );
        in_tmux(&mut procs);
        let l = link(
            &procs,
            sid,
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &|_| true,
        )
        .expect("link");
        assert!(l.confirmed);
        assert_eq!(l.terminal.kind(), "detached");
    }

    /// #s301: an interactive launch whose start prompt holds `-p` ("mkdir -p counts") is an
    /// interactive process once its own record says `entrypoint: cli`, and its session is linked
    /// in its pane by the directory rule; a `claude -p`'s record (`sdk-cli`), a record left by an
    /// earlier process with the same pid, or none at all leave the argv's one-shot reading.
    #[test]
    fn an_interactive_prompt_holding_dash_p_is_no_one_shot_by_its_own_record() {
        let home = std::env::temp_dir().join(format!("cm-cli-launch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        let record = |pid: u32, entrypoint: &str, started_ms: u64| {
            std::fs::write(
                home.join("sessions").join(format!("{pid}.json")),
                format!(r#"{{"pid":{pid},"sessionId":"x","entrypoint":"{entrypoint}","kind":"interactive","startedAt":{started_ms}}}"#),
            )
            .unwrap();
        };
        let launch = "claude --model haiku Count the nests, then run mkdir -p counts";
        let mut procs = parse_ps(&format!(
            "  601 {launch}\n  602 {launch}\n  603 claude -p Count the nests\n  604 {launch}\n"
        ));
        // Each started 10 s before `now`.
        apply_tty(
            &mut procs,
            "  601 ttys001 00:10\n  602 ttys002 00:10\n  603 ?? 00:10\n  604 ttys004 00:10\n",
            10_000,
        );
        apply_env(
            &mut procs,
            &format!(
                "  601 claude HERDR_PANE_ID=w1:p1 CLAUDE_CONFIG_DIR={home}\n  602 claude CLAUDE_CONFIG_DIR={home}\n  603 claude CLAUDE_CONFIG_DIR={home}\n",
                home = home.display()
            ),
        );
        record(601, "cli", 9_992_000);
        record(602, "cli", 5_000_000); // an earlier process with this pid
        record(603, "sdk-cli", 9_992_000);
        apply_session_files(&mut procs, None);
        let shot: Vec<bool> = procs.iter().map(one_shot).collect();
        assert_eq!(
            shot,
            [false, true, true, true],
            "{:?}",
            procs.iter().map(|p| p.cli_launch).collect::<Vec<_>>()
        );
        // 604 has no CLAUDE_CONFIG_DIR: the default home is read, and holds no record of it.
        apply_session_files(&mut procs, Some(&home));
        assert!(one_shot(&procs[3]));
        // Linked by the directory rule, alone in its cwd.
        apply_lsof(&mut procs, "p601\nfcwd\nn/w/petrel\n");
        let l = link(
            &procs[..1],
            "5a5a5a5a-0000-4000-8000-000000000601",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            Some("/w/petrel"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("linked");
        assert_eq!(l.pid, 601);
        assert!(l.confirmed);

        // The integrated growth matcher must use the same process classification as link:
        // a start prompt's `-p` cannot exclude an interactive process from growth evidence.
        let idx = Index::new(home.join("cache"), home.join("state"), Vec::new());
        let mut st = State {
            procs: vec![procs.remove(0)],
            ..State::default()
        };
        st.rows
            .insert("interactive".into(), growth_row("/w/petrel", true));
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows["interactive"]
                .proved_pid
                .as_ref()
                .map(|(pid, _)| *pid),
            Some(601)
        );

        // The review of #s301: what a `cli` record cannot overrule. Each process below has a
        // record saying `cli`, begun with it, yet stays a one-shot.
        let mut more = parse_ps(&format!(
            "  611 {launch}\n  612 {launch}\n  613 {launch}\n  614 {launch}\n  615 {launch} CLAUDE_CONFIG_DIR={h}\n  616 {launch}\n  617 {launch}\n",
            h = home.display()
        ));
        apply_tty(
            &mut more,
            // 611 has no terminal (a worker started from an agent's Bash); 612 no known start.
            "  611 ?? 00:10\n  613 ttys013 00:10\n  614 ttys014 00:10\n  615 ttys015 00:10\n  616 ttys016 00:10\n  617 ttys017 00:10\n",
            10_000,
        );
        let env = |pid: u32, extra: &str| format!("  {pid} {launch} {extra}\n");
        let mut env_out = String::new();
        for pid in [611, 612, 614, 617] {
            env_out += &env(pid, &format!("CLAUDE_CONFIG_DIR={}", home.display()));
        }
        // 613: a relative home is no answer; 615: the home named in its PROMPT, not its environment.
        env_out += &env(613, "CLAUDE_CONFIG_DIR=relative/home");
        // Its argv ends "… CLAUDE_CONFIG_DIR=<home>", and its environment holds none.
        env_out += &format!(
            "  615 {launch} CLAUDE_CONFIG_DIR={} TERM=xterm\n",
            home.display()
        );
        apply_env(&mut more, &env_out);
        for pid in 611..=617 {
            record(pid, "cli", 9_992_000);
        }
        // 614: the record names another pid; 616: not JSON; 617: begun long after this process.
        std::fs::write(
            home.join("sessions/614.json"),
            r#"{"pid":999,"entrypoint":"cli","startedAt":9992000}"#,
        )
        .unwrap();
        std::fs::write(home.join("sessions/616.json"), "{not json").unwrap();
        record(617, "cli", 9_995_000_000);
        apply_session_files(&mut more, None);
        let held: Vec<(u32, bool)> = more.iter().map(|p| (p.pid, one_shot(p))).collect();
        assert!(held.iter().all(|(_, shot)| *shot), "{held:?}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// #s294, the synthetic repro: an idle `claude --resume A` in a herdr pane, and Claude Code moves
    /// the conversation into a background job as B with nothing typed. A's transcript ends with
    /// `continued-in` B, the job's engine is a `bg-spare` whose argv names nothing (its own
    /// `kind: bg` record names B), and the pane's process
    /// still names A, and its own record says it was parked in B's job. B is the live row on that
    /// pane for liveness, but no pane send and no word from herdr, since the pane shows the
    /// background-session view; and A is finished, its resume refused. A process started
    /// AFTER the move named A itself and keeps it, and so does one whose record says nothing.
    #[test]
    fn a_conversation_moved_into_a_background_job_keeps_its_pane() {
        let scratch = std::env::temp_dir().join(format!("cm-moved-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let a = "aaaaaaaa-0000-4000-8000-000000000294";
        let b = "bbbbbbbb-0000-4000-8000-000000000294";
        let now = 1_791_400_000u64;
        let moved_at = now - 3_600;
        // B's transcript in a store, and its job's `state.json` naming it: what `job_hosts` reads.
        let home = scratch.join("home");
        let b_path = hosted_transcript(&home, b, b);
        let job_session = b;
        let parked = |procs: &mut Vec<Proc>| {
            for p in procs.iter_mut().filter(|p| p.pid == 700) {
                p.native_session = Identity::Verified(a.into());
                p.parked = Some(Parked {
                    session: a.into(),
                    job: "bbbbbbbb".into(),
                });
            }
        };
        let world = |pane_etime: &str| {
            let mut procs = parse_ps(&format!(
                "  700 claude --resume {a}\n  701 claude bg-spare --bg-spare /tmp/cc-daemon-501/d/spare/s.claim.sock\n"
            ));
            apply_tty(
                &mut procs,
                &format!("  700 ttys003 {pane_etime}\n  701 ttys017 05:00:00\n"),
                now,
            );
            let herdr = "HERDR_ENV=1 HERDR_PANE_ID=w1:pC HERDR_SOCKET_PATH=/Users/x/.config/herdr/herdr.sock";
            apply_env(
                &mut procs,
                &format!("  700 claude {herdr}\n  701 claude {herdr}\n"),
            );
            apply_nesting(
                &mut procs,
                "  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  700 61 claude\n  701 1 claude\n",
            );
            apply_lsof(
                &mut procs,
                "p700\nfcwd\nn/w/harbor\np701\nfcwd\nn/w/harbor\n",
            );
            parked(&mut procs);
            procs
                .iter_mut()
                .find(|p| p.pid == 701)
                .unwrap()
                .native_session = Identity::Verified(b.into());
            let mut st = State {
                procs,
                ..Default::default()
            };
            let mut old = growth_row("/w/harbor", false);
            old.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(moved_at));
            old.last_event = Some(moved_at);
            old.continued_in = Some(claude_replay_core::Continuation {
                session: b.into(),
                at: moved_at,
            });
            st.rows.insert(a.into(), old);
            let mut new = growth_row("/w/harbor", false);
            new.path = b_path.clone();
            new.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 5));
            new.last_event = Some(now - 5);
            st.rows.insert(b.into(), new);
            st
        };
        fn find<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
            match v {
                Value::Object(m) if m.get("id").and_then(|i| i.as_str()) == Some(id) => Some(v),
                Value::Object(m) => m.values().find_map(|c| find(c, id)),
                Value::Array(a) => a.iter().find_map(|c| find(c, id)),
                _ => None,
            }
        }

        // The pane's process has run for a day: it is the one that moved the conversation.
        let mut st = world("1-00:00:00");
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        let row_b = find(&snapshot, b).expect("B's row");
        assert_eq!(row_b["id"], job_session);
        let native_client = st.procs.iter().find(|p| p.pid == 700).unwrap();
        let parked_job = native_client.parked.as_ref().unwrap();
        assert!(job_session.starts_with(&parked_job.job));
        assert_eq!(
            st.rows[a].continued_in.as_ref().unwrap().session,
            job_session
        );
        let engine = st.procs.iter().find(|p| p.pid == 701).unwrap();
        assert_eq!(engine.native_session.session(), Some(job_session));
        assert!(is_helper(&engine.argv));
        assert_eq!(row_b["pid"], 700, "{row_b}");
        assert_eq!(row_b["term"], "herdr");
        assert_eq!(row_b["target"], "w1:pC");
        // The third review of #s294, point 1: the pane shows the background-session view, where
        // the reader may have opened another job, so B keeps the pane for liveness and state and
        // is offered no pane send (and so no dialog: `dialog` rides on `sendsImages`).
        assert!(row_b.get("injectable").is_none(), "{row_b}");
        assert!(row_b.get("sendsImages").is_none(), "{row_b}");
        let fact_b = facts.iter().find(|f| f.sid == b).unwrap();
        assert!(fact_b.confirmed, "argv and transcript say so together");
        assert!(
            !fact_b.named,
            "the argv names A, so no grant follows a restore onto B"
        );
        let row_a = find(&snapshot, a).expect("A's row");
        assert!(
            row_a.get("pid").is_none(),
            "A no longer holds the process: {row_a}"
        );
        assert_eq!(row_a["state"], "finished");
        assert_eq!(row_a["continuedIn"], b);
        assert!(fact_b.parked, "herdr's word for that pane is not B's");
        let fact_a = facts.iter().find(|f| f.sid == a).unwrap();
        assert!(!fact_a.parked, "A holds no process");
        // The row that says `continuedIn` offers no send: a resume of A would fork the
        // conversation off at the move (the second review of #s294, point 2).
        st.send_links = send_links_of(&facts);
        assert_eq!(
            resume_not_moved(&st, a),
            Err(SendRefusal::ContinuedElsewhere)
        );
        assert_eq!(resume_not_moved(&st, b), Ok(()));
        // The resume decision itself refuses A (the third review: removing the check from it
        // went unnoticed), and B, live in the pane, is refused its pane send as parked.
        assert_eq!(
            resume_target(&st, a).err(),
            Some(SendRefusal::ContinuedElsewhere)
        );
        assert_eq!(
            pane_send_target(&st, b).map(|(pid, _)| pid),
            Err(SendRefusal::PaneParked)
        );
        // B not indexed yet and no process for A: A's own `continued-in` still refuses its
        // resume, which would fork the conversation off at the move.
        let mut unindexed = world("1-00:00:00");
        unindexed.rows.remove(b);
        unindexed.procs.retain(|p| p.pid != 700);
        idx.prove_by_growth(&mut unindexed);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&unindexed, &mut facts);
        assert_eq!(find(&snapshot, a).unwrap()["continuedIn"], b);
        unindexed.send_links = send_links_of(&facts);
        assert_eq!(
            resume_target(&unindexed, a).err(),
            Some(SendRefusal::ContinuedElsewhere)
        );

        // Native source identity wins for plain clients and stale launch arguments alike.
        for argv in [
            "claude".to_string(),
            "claude --resume eeeeeeee-0000-4000-8000-000000000294".to_string(),
        ] {
            let mut st = world("1-00:00:00");
            let client = st.procs.iter_mut().find(|p| p.pid == 700).unwrap();
            client.after_exe = argv
                .strip_prefix("claude")
                .unwrap()
                .trim_start()
                .to_string();
            client.argv = argv;
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            let snapshot = idx.assemble(&st, &mut facts);
            assert_eq!(find(&snapshot, job_session).unwrap()["pid"], 700);
            assert!(
                facts
                    .iter()
                    .find(|fact| fact.sid == job_session)
                    .unwrap()
                    .parked
            );
        }
        let mut mismatch = world("1-00:00:00");
        mismatch
            .procs
            .iter_mut()
            .find(|p| p.pid == 700)
            .unwrap()
            .parked
            .as_mut()
            .unwrap()
            .job = "cccccccc".into();
        idx.prove_by_growth(&mut mismatch);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&mismatch, &mut facts);
        assert_ne!(find(&snapshot, job_session).unwrap()["pid"], 700);
        assert!(facts.iter().all(|f| f.parked == (f.pid == Some(700))));

        // The second review of #s294, point 2: a pane whose record says it was parked, but whose
        // move cannot be followed, is a send target for no session. Its record still names A and
        // herdr may still report A, while the pane shows the job. Three ways the chain fails: the
        // job's `state.json` names another session (point 3: the prefix alone links nothing), A's
        // `continued-in` went out of its tail, and B is not indexed yet.
        let check_astray = |st: &mut State, why: &str| {
            idx.prove_by_growth(st);
            let mut facts = Vec::new();
            let snapshot = idx.assemble(st, &mut facts);
            assert!(
                facts.iter().all(|f| f.parked == (f.pid == Some(700))),
                "{why}: a row is parked exactly when it holds the parked process"
            );
            let row_a = find(&snapshot, a).unwrap();
            assert_eq!(row_a["pid"], 700, "{why}: the record names A: {row_a}");
            assert!(row_a.get("injectable").is_none(), "{why}: {row_a}");
            assert!(row_a.get("continuedIn").is_none(), "{why}: {row_a}");
            st.send_links = send_links_of(&facts);
            assert_eq!(
                pane_send_target(st, a).map(|(pid, _)| pid),
                Err(SendRefusal::PaneParked),
                "{why}"
            );
        };
        std::fs::write(
            home.join("jobs/bbbbbbbb/state.json"),
            json!({"sessionId": "bbbbbbbb-ffff-4000-8000-000000000294"}).to_string(),
        )
        .unwrap();
        check_astray(&mut world("1-00:00:00"), "the job names another session");
        hosted_transcript(&home, b, b);
        let mut out_of_tail = world("1-00:00:00");
        out_of_tail.rows.get_mut(a).unwrap().continued_in = None;
        check_astray(&mut out_of_tail, "continued-in out of the tail");
        let mut unindexed = world("1-00:00:00");
        unindexed.rows.remove(b);
        check_astray(&mut unindexed, "B not indexed");
        // With the record's `parkedJobId` gone (a process that switched session, or a `claude
        // agents` child that returned), the pane is A's again and sendable.
        let mut taken_back = world("1-00:00:00");
        taken_back.rows.get_mut(a).unwrap().continued_in = None;
        for p in &mut taken_back.procs {
            p.parked = None;
        }
        idx.prove_by_growth(&mut taken_back);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&taken_back, &mut facts);
        assert_eq!(find(&snapshot, a).unwrap()["injectable"], true);
        taken_back.send_links = send_links_of(&facts);
        assert!(matches!(pane_send_target(&taken_back, a), Ok((700, _))));

        // The review of #s294, point 1: as the client moves the conversation, A's tail grows (its
        // own enqueues), and then the reader types into B. Neither growth proof may hand A the
        // pane: A is no grower and its older proof goes; B keeps the verified native process
        // and is still the one herdr's A stands for.
        let mut st = world("1-00:00:00");
        st.rows.get_mut(a).unwrap().grew_at = Some(Instant::now());
        st.rows.get_mut(a).unwrap().proved_pid = Some((700, "/w/harbor".into()));
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows[a].proved_pid.is_none(),
            "a moved session keeps no proof"
        );
        assert!(st.rows[b].proved_pid.is_none(), "B has not grown yet");
        st.rows.get_mut(b).unwrap().grew_at = Some(Instant::now());
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows[b].proved_pid.is_none(),
            "native ownership outranks growth"
        );
        let mut facts = Vec::new();
        idx.prove_by_growth(&mut st);
        let snapshot = idx.assemble(&st, &mut facts);
        let row_b = find(&snapshot, b).unwrap();
        assert_eq!(row_b["pid"], 700, "{row_b}");
        assert!(
            row_b.get("injectable").is_none(),
            "the parked pane is not sendable: {row_b}"
        );
        assert!(find(&snapshot, a).unwrap().get("pid").is_none());
        let fact_b = facts.iter().find(|f| f.sid == b).unwrap();
        assert!(fact_b.parked, "proved, and moved");

        // A cached process identity is derived again when the transcript takes A back.
        st.rows.get_mut(a).unwrap().continued_in = None;
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.procs
                .iter()
                .find(|p| p.pid == 700)
                .unwrap()
                .native_session
                .session(),
            Some(a)
        );
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        assert_eq!(find(&snapshot, a).unwrap()["pid"], 700);
        assert!(
            facts.iter().find(|f| f.sid == a).unwrap().parked,
            "the record still says parked: the pane draws the job list, whoever it links to"
        );

        // A previous snapshot's link to A must not survive the verified move.
        let mut stale = world("1-00:00:00");
        stale.send_links.insert(
            a.into(),
            SendLink {
                pid: Some(700),
                ..Default::default()
            },
        );
        idx.prove_by_growth(&mut stale);
        assert!(!stale.send_links.contains_key(a));

        // Point 2: the reader quits the pane and picks A again with `claude --resume` (the picker,
        // no id), typing nothing yet. That process names no session, so nothing says herdr's A is
        // B: whatever the directory rule links it to, its pane is an ordinary one.
        let mut st = world("1-00:00:00");
        st.procs.retain(|p| p.pid != 700);
        let mut picker = parse_ps("  703 claude --resume\n");
        apply_tty(&mut picker, "  703 ttys003 00:01:00\n", now);
        let herdr =
            "HERDR_ENV=1 HERDR_PANE_ID=w1:pC HERDR_SOCKET_PATH=/Users/x/.config/herdr/herdr.sock";
        apply_env(&mut picker, &format!("  703 claude {herdr}\n"));
        apply_nesting(
            &mut picker,
            "  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  703 61 claude\n",
        );
        apply_lsof(&mut picker, "p703\nfcwd\nn/w/harbor\n");
        st.procs.extend(picker);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert!(facts.iter().all(|f| !f.parked));

        // The process's own record does not say it was parked: the transcript alone moves nothing,
        // and A keeps its process.
        let mut st = world("1-00:00:00");
        for p in &mut st.procs {
            p.parked = None;
        }
        idx.prove_by_growth(&mut st);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(find(&snapshot, a).unwrap()["pid"], 700);
        assert_ne!(find(&snapshot, b).unwrap()["pid"], 700);

        // A record that does not verify is no record, for its `parkedJobId` too
        // (`a_parked_job_requires_the_same_verified_process_record`): nothing then says the pane
        // was parked, so the argv links A, the pane is sent to as any pane is, and only the live
        // session beside it refuses the send (#s349, the review of MR !27).
        let mut unverified = world("1-00:00:00");
        let client = unverified.procs.iter_mut().find(|p| p.pid == 700).unwrap();
        client.native_session = Identity::Missing;
        client.parked = None;
        idx.prove_by_growth(&mut unverified);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&unverified, &mut facts);
        let row_a = find(&snapshot, a).unwrap();
        assert_eq!(row_a["pid"], 700, "{row_a}");
        assert_eq!(row_a["injectable"], true, "{row_a}");
        assert_ne!(find(&snapshot, b).unwrap()["pid"], 700);
        assert!(facts.iter().all(|f| !f.parked));
        unverified.send_links = send_links_of(&facts);
        assert_eq!(
            pane_send_target(&unverified, a).map(|(pid, _)| pid),
            Err(SendRefusal::ProjectHasActiveSession)
        );

        // Without the move, the same machine reads as before the fix: A holds the pane and B
        // has only its detached engine, with no pane.
        let mut before = world("1-00:00:00");
        before.rows.get_mut(a).unwrap().continued_in = None;
        let snapshot = idx.assemble(&before, &mut Vec::new());
        assert_eq!(find(&snapshot, a).unwrap()["pid"], 700);
        assert_ne!(find(&snapshot, b).unwrap()["pid"], 700);

        // The moved session is not the directory's to pick: with its tree touched last and another
        // agent with no session id in the directory, it still holds no process (measured live: an
        // unrelated `claude` in the repo was handed to it, unconfirmed).
        let mut st = world("1-00:00:00");
        let mut other = parse_ps("  702 claude\n");
        apply_tty(&mut other, "  702 ttys009 02:00:00\n", now);
        apply_lsof(&mut other, "p702\nfcwd\nn/w/harbor\n");
        st.procs.extend(other);
        st.rows.get_mut(a).unwrap().tree_mtime =
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 1));
        idx.prove_by_growth(&mut st);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        let row_a = find(&snapshot, a).unwrap();
        assert!(row_a.get("pid").is_none(), "{row_a}");
        assert_eq!(find(&snapshot, b).unwrap()["pid"], 700);

        // A process started after the move chose A itself: it is A's, and B is not on its pane.
        let mut st = world("00:10:00");
        idx.prove_by_growth(&mut st);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(find(&snapshot, a).unwrap()["pid"], 700);
        assert_ne!(find(&snapshot, b).unwrap()["pid"], 700);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// The second review of #s294: a real `sessions/<pid>.json` goes through `apply_registry`, its
    /// `procStart` verified against this test process by `ps`, then `prove_by_growth` and
    /// `assemble`. Nothing on the process is set by hand. While the record carries
    /// `parkedJobId` and the job's `state.json` names B, the pane is B's (for liveness alone,
    /// never a pane send). A record without the field (the process switched session, or the
    /// client's `claude agents` child returned) gives the pane back to A.
    #[test]
    fn a_parked_record_on_disk_moves_the_pane_end_to_end() {
        let scratch = std::env::temp_dir().join(format!("cm-moved-e2e-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let home = scratch.join("home");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        let a = "aaaaaaaa-0000-4000-8000-000000000295";
        let b = "bbbbbbbb-0000-4000-8000-000000000295";
        let me = std::process::id();
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let moved_at = now - 60;
        let out = std::process::Command::new("ps")
            .args(["-o", "lstart=", "-p", &me.to_string()])
            .env("LC_ALL", "C")
            .env("TZ", "UTC")
            .output()
            .unwrap();
        let start = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let record = |parked: Option<&str>| {
            let mut r = json!({"pid": me, "sessionId": a, "procStart": start,
                "kind": "interactive", "entrypoint": "cli"});
            if let Some(job) = parked {
                r["parkedJobId"] = json!(job);
            }
            std::fs::write(home.join(format!("sessions/{me}.json")), r.to_string()).unwrap();
        };
        let b_path = hosted_transcript(&home, b, b);
        let world = || {
            let mut procs = parse_ps(&format!("  {me} claude --resume {a}\n"));
            apply_tty(&mut procs, &format!("  {me} ttys003 1-00:00:00\n"), now);
            let herdr =
                "HERDR_ENV=1 HERDR_PANE_ID=w1:pE HERDR_SOCKET_PATH=/Users/x/.config/herdr/herdr.sock";
            apply_env(&mut procs, &format!("  {me} claude {herdr}\n"));
            apply_nesting(
                &mut procs,
                &format!("  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  {me} 61 claude\n"),
            );
            apply_lsof(&mut procs, &format!("p{me}\nfcwd\nn/w/e2e\n"));
            apply_registry(&mut procs, &home);
            let mut st = State {
                procs,
                ..Default::default()
            };
            let mut old = growth_row("/w/e2e", false);
            old.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(moved_at));
            old.last_event = Some(moved_at);
            old.continued_in = Some(claude_replay_core::Continuation {
                session: b.into(),
                at: moved_at,
            });
            st.rows.insert(a.into(), old);
            let mut new = growth_row("/w/e2e", false);
            new.path = b_path.clone();
            new.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 5));
            new.last_event = Some(now - 5);
            st.rows.insert(b.into(), new);
            st
        };
        let pid_of = |snapshot: &Value, sid: &str| registry_row(snapshot, sid).get("pid").cloned();

        record(Some("bbbbbbbb"));
        let mut st = world();
        assert!(st.procs[0].parked.is_some(), "the record verified");
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        assert_eq!(pid_of(&snapshot, b), Some(json!(me)));
        assert!(registry_row(&snapshot, b).get("injectable").is_none());
        assert_eq!(pid_of(&snapshot, a), None);
        assert_eq!(registry_row(&snapshot, a)["continuedIn"], b);
        let fact_b = facts.iter().find(|f| f.sid == b).unwrap();
        assert!(fact_b.parked);

        // Cleared by the client: A's again, and sendable.
        record(None);
        let mut st = world();
        st.rows.get_mut(a).unwrap().continued_in = None;
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        assert_eq!(pid_of(&snapshot, a), Some(json!(me)));
        assert_eq!(registry_row(&snapshot, a)["injectable"], true);
        assert!(facts.iter().all(|f| !f.parked));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s294: moves chain. A conversation moved twice reaches the session the process's own record
    /// names, and the sessions before it are what herdr may still name. A move to a session this
    /// index does not know, or of another agent, is not followed; a process started after a move,
    /// of unknown start, or whose record names another session or no job follows nothing; two
    /// transcripts naming each other stop where the walk began to repeat; an `attach` client of the
    /// old session follows its move.
    #[test]
    fn moves_chain_and_stop_at_an_unknown_session() {
        let mut rows: HashMap<String, Row> = HashMap::new();
        let moved = |to: &str, at: u64| {
            let mut r = growth_row("/w/h", false);
            r.continued_in = Some(claude_replay_core::Continuation {
                session: to.into(),
                at,
            });
            r
        };
        let a = "aaaaaaaa-0000-4000-8000-000000000001";
        let b = "bbbbbbbb-0000-4000-8000-000000000002";
        let c = "cccccccc-0000-4000-8000-000000000003";
        let x = "eeeeeeee-0000-4000-8000-000000000004";
        let k = "dddddddd-0000-4000-8000-000000000005";
        let y = "ffffffff-0000-4000-8000-000000000006";
        let home = std::env::temp_dir().join(format!("cm-moves-chain-{}", std::process::id()));
        let hosted = |row: Row, sid: &str| Row {
            path: hosted_transcript(&home, sid, sid),
            ..row
        };
        rows.insert(a.into(), moved(b, 100));
        rows.insert(b.into(), hosted(moved(c, 200), b));
        rows.insert(c.into(), hosted(growth_row("/w/h", false), c));
        rows.insert(x.into(), moved("99999999-0000-4000-8000-000000000000", 100));
        let mut codex = growth_row("/w/h", false);
        codex.agent = Agent::CODEX;
        rows.insert(k.into(), codex);
        rows.insert(y.into(), moved(k, 100));
        let moves = Moves::of(&rows);
        assert!(!moves.0.contains_key(x), "an unknown target");
        assert!(!moves.0.contains_key(y), "another agent's session");
        let proc_of = |argv: &str, started: Option<u64>, parked: Option<(&str, &str)>| {
            let mut p = parse_ps(&format!("  9 {argv}\n")).remove(0);
            p.started = started;
            p.parked = parked.map(|(session, job)| Parked {
                session: session.into(),
                job: job.into(),
            });
            p
        };
        let resume_a = format!("claude --resume {a}");
        let p = proc_of(&resume_a, Some(50), Some((a, "cccccccc")));
        assert_eq!(moves.chain(&p, a), vec![a, b, c], "alive for both moves");
        let p = proc_of(&resume_a, Some(50), Some((a, "bbbbbbbb")));
        assert_eq!(
            moves.chain(&p, a),
            vec![a, b],
            "the record names b's job: the walk ends there"
        );
        let p = proc_of(&resume_a, Some(150), Some((a, "cccccccc")));
        assert_eq!(moves.chain(&p, a), vec![a], "started after the first move");
        let p = proc_of(&resume_a, None, Some((a, "cccccccc")));
        assert_eq!(moves.chain(&p, a), vec![a], "an unknown start");
        let p = proc_of(&resume_a, Some(50), None);
        assert_eq!(moves.chain(&p, a), vec![a], "no record of a parked job");
        let p = proc_of(&resume_a, Some(50), Some((c, "cccccccc")));
        assert_eq!(
            moves.chain(&p, a),
            vec![a],
            "the record is another session's"
        );
        let p = proc_of(&resume_a, Some(50), Some((a, "eeeeeeee")));
        assert_eq!(
            moves.chain(&p, a),
            vec![a],
            "a job on no session of the chain"
        );
        // The second review of #s294, point 3: the prefix alone links nothing. b's job directory
        // holds a `state.json` naming another session with the same eight characters, so the walk
        // stops before b and goes on to c, whose job is confirmed.
        hosted_transcript(&home, b, "bbbbbbbb-ffff-4000-8000-000000000002");
        let shaky = Moves::of(&rows);
        assert!(!shaky.0[a].2, "b's job does not name b");
        let p = proc_of(&resume_a, Some(50), Some((a, "bbbbbbbb")));
        assert_eq!(shaky.chain(&p, a), vec![a], "b's job is not b's");
        let p = proc_of(&resume_a, Some(50), Some((a, "cccccccc")));
        assert_eq!(shaky.chain(&p, a), vec![a, b, c], "c's job is c's");
        hosted_transcript(&home, b, b);
        // No `state.json` at all: nothing confirms the job.
        let mut bare: HashMap<String, Row> = HashMap::new();
        bare.insert(a.into(), moved(b, 100));
        bare.insert(b.into(), growth_row("/w/h", false));
        let p = proc_of(&resume_a, Some(50), Some((a, "bbbbbbbb")));
        assert_eq!(Moves::of(&bare).chain(&p, a), vec![a], "no job file");

        // Two transcripts naming each other: the walk stops at a session already visited.
        let mut cyc: HashMap<String, Row> = HashMap::new();
        cyc.insert(a.into(), moved(b, 100));
        cyc.insert(b.into(), hosted(moved(a, 100), b));
        let cycle = Moves::of(&cyc);
        let p = proc_of(&resume_a, Some(50), Some((a, "bbbbbbbb")));
        assert_eq!(cycle.chain(&p, a), vec![a, b]);

        // `claude attach <a's prefix>`: the one known session with that prefix moved, and the
        // client follows its move to b (it was linked to neither, the review of #s294).
        let mut attach = proc_of("claude attach aaaaaaaa", Some(50), Some((a, "bbbbbbbb")));
        attach.tty = Some("ttys004".into());
        let only_a = |pf: &str| pf == "aaaaaaaa";
        let mut two: HashMap<String, Row> = HashMap::new();
        two.insert(a.into(), moved(b, 100));
        two.insert(b.into(), hosted(growth_row("/w/h", false), b));
        attach.native_session = Identity::Continued {
            source: a.into(),
            session: b.into(),
        };
        assert_eq!(Moves::of(&two).chain(&attach, a), vec![a, b]);
        let l = link(
            std::slice::from_ref(&attach),
            b,
            Agent::CLAUDE,
            Path::new("/b.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &only_a,
        )
        .expect("the attach client drives b");
        assert!(l.confirmed && !l.named);
        assert!(link(
            std::slice::from_ref(&attach),
            a,
            Agent::CLAUDE,
            Path::new("/a.jsonl"),
            None,
            DirectoryMatch::Disabled,
            &only_a,
        )
        .is_none());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The review of #s294, point 4: a move dated in the future, or after the transcript's last
    /// write, is not believed; a few seconds' leeway is.
    #[test]
    fn a_move_dated_later_than_now_or_its_file_is_not_believed() {
        let now = 1_791_400_000;
        assert!(move_plausible(now - 60, now, Some(now - 59)));
        assert!(move_plausible(now + 3, now, Some(now + 1)));
        assert!(
            !move_plausible(now + 3_600, now, Some(now + 3_600)),
            "the future"
        );
        assert!(
            !move_plausible(now - 60, now, Some(now - 600)),
            "after the file's last write"
        );
        assert!(!move_plausible(now - 60, now, None), "no write time");
    }

    /// The third review of #s294: the scan's own read of a move, driven from a transcript in the
    /// client's format (the shape `continued_in`'s adapter test holds): believed when it is dated
    /// before now and the file's last write; a future date, or a file last written before the
    /// move it names, is not; a conversation record after it takes the session back.
    #[test]
    fn the_scan_reads_a_move_from_a_real_transcript() {
        let dir = std::env::temp_dir().join(format!("cm-read-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = "aaaaaaaa-0000-4000-8000-000000000296";
        let b = "bbbbbbbb-0000-4000-8000-000000000296";
        let user = format!(
            r#"{{"type":"user","timestamp":"2026-10-27T09:00:00.000Z","sessionId":"{a}","message":{{"role":"user","content":"hi"}}}}"#
        );
        let moved = |when: &str| {
            format!(
                r#"{{"type":"continued-in","timestamp":"{when}","sessionId":"{a}","continuedInSessionId":"{b}"}}"#
            )
        };
        let enqueue = format!(
            r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"2026-10-28T02:14:53.261Z","sessionId":"{a}","content":"q"}}"#
        );
        let write = |name: &str, lines: &[&str]| {
            let p = dir.join(name);
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            p
        };
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let past = moved("2026-10-28T02:14:53.223Z");
        let got = read_continuation(
            Agent::CLAUDE,
            &write("moved.jsonl", &[&user, &past, &enqueue]),
            now,
        );
        assert_eq!(
            got,
            Some(claude_replay_core::Continuation {
                session: b.into(),
                at: 1_793_153_693,
            })
        );
        assert_eq!(
            read_continuation(Agent::CLAUDE, &write("taken.jsonl", &[&past, &user]), now),
            None,
            "taken back"
        );
        let future = moved("2099-01-01T00:00:00.000Z");
        assert_eq!(
            read_continuation(
                Agent::CLAUDE,
                &write("future.jsonl", &[&user, &future]),
                now
            ),
            None,
            "dated in the future"
        );
        let stale = write("stale.jsonl", &[&user, &past]);
        std::fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_793_000_000))
            .unwrap();
        assert_eq!(
            read_continuation(Agent::CLAUDE, &stale, now),
            None,
            "the file was last written before the move it names"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s50: two one-shots started inside each other's window each take a session — both are
    /// alive — but neither pairing is confirmed.
    #[test]
    fn one_shots_started_together_pair_unconfirmed() {
        let mut procs = parse_ps("  301 claude -p a\n  302 claude -p b\n  303 claude -p c\n");
        apply_tty(
            &mut procs,
            "  301 ?? 10:00\n  302 ?? 09:58\n  303 ?? 01:00\n",
            10_000,
        );
        apply_lsof(
            &mut procs,
            "p301\nfcwd\nn/w\np302\nfcwd\nn/w\np303\nfcwd\nn/w\n",
        );
        let pairs = pair_one_shots(
            &procs,
            [
                ("s1", "/w", 9_401),
                ("s2", "/w", 9_403),
                ("s3", "/w", 9_941),
            ],
        );
        assert_eq!(
            pairs["s1"],
            OneShotPair {
                pid: 301,
                evidence: OneShotEvidence::Timed { rivals: 1 }
            }
        );
        assert_eq!(
            pairs["s2"],
            OneShotPair {
                pid: 302,
                evidence: OneShotEvidence::Timed { rivals: 1 }
            }
        );
        assert_eq!(
            pairs["s3"],
            OneShotPair {
                pid: 303,
                evidence: OneShotEvidence::Timed { rivals: 0 }
            },
            "alone in its window: confirmed"
        );
        // Two workers started fourteen seconds apart (measured here, 2026-10-08): the second's
        // session lies in the first's window, but the first holds its own earlier session, which
        // the second could never have begun. No swap, so both are confirmed.
        let mut apart = parse_ps("  501 claude -p a\n  502 claude -p b\n");
        apply_tty(&mut apart, "  501 ?? 01:00\n  502 ?? 00:46\n", 2_060);
        apply_lsof(&mut apart, "p501\nfcwd\nn/w\np502\nfcwd\nn/w\n");
        let pairs = pair_one_shots(&apart, [("a", "/w", 2_001), ("b", "/w", 2_015)]);
        assert_eq!(
            pairs["a"],
            OneShotPair {
                pid: 501,
                evidence: OneShotEvidence::Timed { rivals: 0 }
            }
        );
        assert_eq!(
            pairs["b"],
            OneShotPair {
                pid: 502,
                evidence: OneShotEvidence::Timed { rivals: 0 }
            }
        );
        // A session that began long before any live one-shot is nobody's.
        let none = pair_one_shots(&procs, [("old", "/w", 2_000)]);
        assert!(none.is_empty());
    }

    /// #s226, what the attention report reads (agreed with Aries): a session alone in its directory
    /// and running in a herdr pane is a row with `term: "herdr"`, its pane as `target`, the named
    /// session it belongs to as `herdrSession`, and an injectable link — while a grant for the
    /// same pane id on a tmux server would not count for it.
    #[test]
    fn a_herdr_session_s_row_says_herdr_and_offers_the_send() {
        let scratch = std::env::temp_dir().join(format!("cm-herdr-row-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut procs = parse_ps("  700 claude --resume\n");
        apply_tty(&mut procs, "  700 ttys004 10:00\n", 1_791_400_000);
        apply_env(
            &mut procs,
            "  700 claude HERDR_ENV=1 HERDR_PANE_ID=w1:p2 HERDR_SOCKET_PATH=/Users/x/.config/herdr/sessions/trial/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  700 61 claude\n",
        );
        apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\n");
        let mut st = State {
            procs,
            ..Default::default()
        };
        let now = 1_791_400_000u64;
        let mut row = growth_row("/w/harbor", false);
        row.first_event = Some(now - 600);
        row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 5));
        row.last_event = Some(now - 5);
        st.rows.insert("h1".into(), row);
        idx.consent()
            .grant(None, "w1:p2", "h1", 700)
            .expect("a tmux-keyed grant");
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        fn find<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
            match v {
                Value::Object(m) if m.get("id").and_then(|i| i.as_str()) == Some(id) => Some(v),
                Value::Object(m) => m.values().find_map(|c| find(c, id)),
                Value::Array(a) => a.iter().find_map(|c| find(c, id)),
                _ => None,
            }
        }
        let row = find(&snapshot, "h1").expect("the row");
        assert_eq!(row["term"], "herdr", "{row}");
        assert_eq!(row["target"], "w1:p2");
        assert_eq!(row["herdrSession"], "trial");
        assert_eq!(
            row["injectable"], true,
            "a lone, proven herdr link can be sent to"
        );
        assert_eq!(row["sendsImages"], true, "#s237: and sent images to");
        assert_eq!(
            row["consented"], false,
            "a tmux grant for the same pane id does not count"
        );
        assert!(row.get("sock").is_none(), "no tmux socket on a herdr row");
        assert_eq!(
            facts[0].pane,
            Some(PaneAddr::Herdr {
                socket: Some("/Users/x/.config/herdr/sessions/trial/herdr.sock".into()),
                pane: "w1:p2".into(),
            })
        );
        idx.consent()
            .grant(
                Some("herdr:/Users/x/.config/herdr/sessions/trial/herdr.sock"),
                "w1:p2",
                "h1",
                700,
            )
            .expect("the herdr grant");
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(find(&snapshot, "h1").expect("the row")["consented"], true);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s426: an index keeps its pane grants and passcode in the state directory it was given,
    /// so a host's index beside a monitor never reads the monitor's grants. A grant in the
    /// environment's directory marks no row of an index given another, and a passcode set
    /// there asks nothing of it.
    #[test]
    fn an_index_reads_its_grants_and_passcode_from_its_own_state_directory() {
        let scratch = std::env::temp_dir().join(format!("cm-own-state-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("monitor-state"));
        let own = scratch.join("host-state");
        let idx = Index::new(scratch.join("cache"), own.clone(), Vec::new());
        let socket = "/Users/x/.config/herdr/sessions/trial/herdr.sock";
        let mut procs = parse_ps("  700 claude --resume\n");
        apply_tty(&mut procs, "  700 ttys004 10:00\n", 1_791_400_000);
        apply_env(
            &mut procs,
            &format!("  700 claude HERDR_ENV=1 HERDR_PANE_ID=w1:p2 HERDR_SOCKET_PATH={socket}\n"),
        );
        apply_nesting(
            &mut procs,
            "  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  700 61 claude\n",
        );
        apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\n");
        let mut st = State {
            procs,
            ..Default::default()
        };
        let now = 1_791_400_000u64;
        let mut row = growth_row("/w/harbor", false);
        row.first_event = Some(now - 600);
        row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 5));
        row.last_event = Some(now - 5);
        st.rows.insert("h1".into(), row);
        let consented = |st: &State| {
            fn find<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
                match v {
                    Value::Object(m) if m.get("id").and_then(|i| i.as_str()) == Some(id) => Some(v),
                    Value::Object(m) => m.values().find_map(|c| find(c, id)),
                    Value::Array(a) => a.iter().find_map(|c| find(c, id)),
                    _ => None,
                }
            }
            let snapshot = idx.assemble(st, &mut Vec::new());
            find(&snapshot, "h1").expect("the row")["consented"].clone()
        };
        let herdr = format!("herdr:{socket}");

        crate::consent::ConsentStore::open()
            .grant(Some(&herdr), "w1:p2", "h1", 700)
            .expect("a grant in the environment's state directory");
        assert_eq!(
            consented(&st),
            false,
            "the environment's grant is not this index's"
        );
        crate::consent::Passcode::open()
            .set("monitor's code")
            .expect("a passcode in the environment's state directory");
        assert!(
            !idx.passcode().is_set(),
            "nor is the environment's passcode"
        );

        idx.consent()
            .grant(Some(&herdr), "w1:p2", "h1", 700)
            .expect("a grant in the index's own");
        assert_eq!(consented(&st), true, "its own grant marks the row");
        assert!(own.join("consent.json").is_file());
        idx.passcode().set("host's code").expect("its own passcode");
        assert!(idx.passcode().verify("host's code"));
        assert!(!idx.passcode().verify("monitor's code"));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// A newer session from another agent must not take the directory heuristic away from
    /// an unnamed Claude process in Herdr. A named Claude sibling still blocks writing.
    #[test]
    fn a_newer_codex_session_does_not_hide_an_unnamed_herdr_claude() {
        let scratch =
            std::env::temp_dir().join(format!("cm-herdr-agent-scope-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let sibling = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!(
            "700 claude\n701 claude --session-id {sibling}\n900 codex\n"
        ));
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np701\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(&mut procs, "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/Users/x/.config/herdr/sessions/trial/herdr.sock\n");
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n",
        );
        let mut st = State {
            procs,
            ..State::default()
        };
        for (sid, agent, modified) in [
            ("older", Agent::CLAUDE, 1),
            (sibling, Agent::CLAUDE, 5),
            ("current", Agent::CLAUDE, 3),
            ("codex", Agent::CODEX, 4),
        ] {
            let mut row = growth_row("/w/harbor", false);
            row.agent = agent;
            row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(modified));
            st.rows.insert(sid.into(), row);
        }
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        let current = facts.iter().find(|f| f.sid == "current").unwrap();
        assert_eq!(
            current.pid,
            Some(700),
            "another agent's newer transcript cannot hide Claude"
        );
        assert!(current.confirmed);
        assert!(matches!(&current.pane, Some(PaneAddr::Herdr { pane, .. }) if pane == "w1:p6"));
        assert_eq!(facts.iter().find(|f| f.sid == "older").unwrap().pid, None);
        assert_eq!(
            facts.iter().find(|f| f.sid == "codex").unwrap().pid,
            Some(900)
        );
        st.send_links = facts
            .iter()
            .map(|f| {
                (
                    f.sid.clone(),
                    SendLink {
                        pid: f.pid,
                        pane: f.pane.clone(),
                        confirmed: f.confirmed,
                        named: f.named,
                    },
                )
            })
            .collect();
        let snapshot = idx.assemble(&st, &mut Vec::new());
        let current = snapshot["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .find(|r| r["id"] == "current")
            .unwrap();
        assert_eq!(current["target"], "w1:p6");
        assert_eq!(
            current["projActive"], true,
            "the named Claude sibling still blocks sending"
        );
        assert!(current.get("injectable").is_none());

        // The Codex session alone cannot suppress the live Claude pane's compose affordance.
        st.rows.remove(sibling);
        st.procs.retain(|p| p.pid != 701);
        st.send_links.remove(sibling);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        let current = snapshot["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .find(|r| r["id"] == "current")
            .unwrap();
        assert_eq!(current["injectable"], true);
        assert!(current.get("projActive").is_none());

        // A second unnamed Claude keeps the link unconfirmed, with only Claude histories
        // counted as possible owners; the newer Codex history adds no ambiguity.
        let mut second = parse_ps("702 claude\n");
        apply_lsof(&mut second, "p702\nfcwd\nn/w/harbor\n");
        st.procs.extend(second);
        let mut facts = Vec::new();
        let snapshot = idx.assemble(&st, &mut facts);
        assert!(!facts.iter().find(|f| f.sid == "current").unwrap().confirmed);
        let current = snapshot["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .find(|r| r["id"] == "current")
            .unwrap();
        assert_eq!(current["ambig"], 2);
        assert!(current.get("injectable").is_none());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// Growth by another agent in the same directory is not a second possible writer of
    /// this transcript; two growing sessions of the same agent remain ambiguous.
    #[test]
    fn growth_proofs_are_scoped_to_each_agent_in_a_shared_directory() {
        // The scanner probes cwd only for recognized agents. Configure the extra executable
        // in an isolated test process, before its once-per-run pattern cache is initialized.
        const CHILD: &str = "CM_CONFIGURED_GROWTH_TEST";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "index::tests::growth_proofs_are_scoped_to_each_agent_in_a_shared_directory",
                ])
                .env(CHILD, "1")
                .env(AGENT_PATTERNS_ENV, "custom-agent")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let scratch =
            std::env::temp_dir().join(format!("cm-growth-agent-scope-{}", std::process::id()));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut procs = parse_ps("700 claude\n900 codex\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        let mut st = State {
            procs,
            ..State::default()
        };
        st.rows
            .insert("claude".into(), growth_row("/w/harbor", true));
        let mut codex = growth_row("/w/harbor", true);
        codex.agent = Agent::CODEX;
        st.rows.insert("codex".into(), codex);
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows["claude"].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(700)
        );
        assert_eq!(
            st.rows["codex"].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(900)
        );
        for row in st.rows.values_mut() {
            row.proved_pid = None;
        }
        st.rows
            .insert("second-claude".into(), growth_row("/w/harbor", true));
        idx.prove_by_growth(&mut st);
        assert!(st.rows["claude"].proved_pid.is_none());
        assert!(st.rows["second-claude"].proved_pid.is_none());
        assert_eq!(
            st.rows["codex"].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(900)
        );

        // An extra recognized process whose kind is unknown may serve either agent. Its cwd
        // is a shared scope, so neither grower acquires a proof from that ambiguous evidence.
        let mut unclassified = parse_ps("800 custom-agent\n");
        assert!(is_agent_exe(
            &unclassified[0].exe_base,
            &unclassified[0].argv
        ));
        apply_lsof(&mut unclassified, "p800\nfcwd\nn/w/harbor\n");
        st.procs.extend(unclassified);
        st.rows.remove("second-claude");
        for row in st.rows.values_mut() {
            row.proved_pid = None;
        }
        idx.prove_by_growth(&mut st);
        assert!(st.rows.values().all(|row| row.proved_pid.is_none()));
    }

    /// #s1282, from the store and the process list to the rows: while the Qoder desktop app runs, a
    /// session it wrote is working when a sub-agent alone writes, and quiet when only its file's time
    /// moves (#s1286), with the time of its last record, and then neither its row nor its group says
    /// `growing`; one the CLI wrote beside it is over with no `qodercli`. With the app closed all are.
    #[test]
    fn a_desktop_app_s_rows_follow_their_files_while_the_app_runs() {
        const APP: &str = "700 /Applications/Qoder.app/Contents/MacOS/Qoder\n";
        let base = std::env::temp_dir().join(format!("cm-qoder-app-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _env = StateEnv::set(base.join("state"));
        let store = base.join("projects");
        let project = store.join("-w-terns");
        std::fs::create_dir_all(&project).unwrap();
        let at = |age: u64| iso_utc(SystemTime::now() - Duration::from_secs(age));
        let session = |sid: &str, product: &str, age: u64| {
            let ts = at(age);
            std::fs::write(project.join(format!("{sid}.jsonl")), format!(
                "{}\n{}\n",
                format_args!(r#"{{"type":"user","cwd":"/w/terns","businessIdentity":{{"product":"{product}"}},"message":{{"role":"user","content":"count the terns"}},"timestamp":"{ts}"}}"#),
                format_args!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"call_{sid}","name":"Agent","input":{{}}}}]}},"timestamp":"{ts}"}}"#),
            )).unwrap();
            ts
        };
        // Each file's time is now, whatever its records say.
        session("helped", "app", 900);
        let wrote = session("touched", "app", 900);
        session("cli", "cli", 30);
        let helpers = project.join("helped/subagents");
        std::fs::create_dir_all(&helpers).unwrap();
        let ts = at(20);
        std::fs::write(helpers.join("agent-a1.jsonl"), format!(
            r#"{{"type":"assistant","isSidechain":true,"message":{{"role":"assistant","content":[{{"type":"text","text":"counting"}}]}},"timestamp":"{ts}"}}"#
        ) + "\n").unwrap();

        let reasons = |tag: &str, ps: &str| {
            let idx = Index::new(base.join(tag), base.join("state"), vec![Agent::QODER])
                .with_stores(vec![(Agent::QODER, store.clone())])
                .with_processes(ps);
            idx.sessions_json(|_| {});
            // A verdict that has to hold is published on the next scan.
            idx.native_sessions_changed();
            let list: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
            ["helped", "touched", "cli"].map(|sid| {
                let row = registry_row(&list, sid);
                let reason = row["stateReason"].as_str().unwrap().to_string();
                let last = if reason == "quiet" {
                    json!(wrote)
                } else {
                    Value::Null
                };
                assert_eq!(row["lastRecordAt"], last, "{tag}, {sid}");
                assert_eq!(row["backgroundMovedAt"], Value::Null, "{tag}, {sid}");
                if reason == "quiet" {
                    assert_eq!(row["state"], "finished", "{tag}, {sid}");
                }
                // Its open call and its files' times, both of now, keep any other row `growing`.
                let growing = ["helped", "touched", "cli"]
                    .into_iter()
                    .filter(|sid| registry_row(&list, sid)["state"] == "growing")
                    .count();
                assert_eq!(growing, if tag == "runs" { 2 } else { 3 }, "{tag}");
                assert_eq!(list["groups"][0]["growing"], growing, "{tag}");
                reason
            })
        };
        const OVER: &str = "exited-mid-work";
        assert_eq!(reasons("runs", APP), ["tool", "quiet", OVER]);
        assert_eq!(reasons("closed", ""), [OVER, OVER, OVER]);
        assert_eq!(
            reasons(
                "other",
                "700 /Applications/QoderWork.app/Contents/MacOS/QoderWork\n"
            ),
            [OVER, OVER, OVER],
            "another app is not this one"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1282: which rows the running app may be running: one matched to no process, or to the app's own,
    /// that wrote since the app started. One another process runs is that process's, one whose
    /// conversation went on elsewhere is over whatever moved in it, and one older than the app's first
    /// process was run by an app that is gone. A start that isn't known rules nothing out.
    #[test]
    fn a_desktop_app_may_run_what_no_other_process_does_since_it_started() {
        let scratch = std::env::temp_dir().join(format!("cm-qoder-runs-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        const APP: &str = "/Applications/Qoder.app/Contents/MacOS/Qoder";
        let mut procs = parse_ps(&format!(
            "700 {APP}\n701 {APP} --helper\n800 /Users/kit/.qoder/bin/qodercli\n"
        ));
        for (p, cwd) in procs.iter_mut().zip(["/w/app", "/w/helper", "/w/cli"]) {
            p.cwd = Some(cwd.into());
        }
        // A helper the app started again later says nothing of when the app itself did.
        (procs[0].started, procs[1].started) = (Some(now - 600), Some(now - 60));
        let mut st = State {
            procs,
            ..State::default()
        };
        for (sid, wrote, runs_in) in [
            ("since", 500, None),
            ("before", 700, None),
            ("in-the-app", 500, Some((700, "/w/app"))),
            ("in-the-cli", 500, Some((800, "/w/cli"))),
            ("went-on", 500, None),
        ] {
            let mut row = growth_row(&format!("/w/{sid}"), true);
            row.agent = Agent::QODER;
            row.last_event = Some(now - wrote);
            row.proved_pid = runs_in.map(|(pid, cwd)| (pid, cwd.to_string()));
            row.continued_in = (sid == "went-on").then(|| claude_replay_core::Continuation {
                session: "since".into(),
                at: now - 500,
            });
            st.rows.insert(sid.into(), row);
        }
        let may_run = |st: &State| {
            let mut facts = Vec::new();
            idx.assemble(st, &mut facts);
            let mut held: Vec<_> = facts
                .iter()
                .filter(|f| f.app_runs)
                .map(|f| f.sid.clone())
                .collect();
            held.sort();
            let gone = facts.iter().find(|f| f.sid == "went-on").unwrap();
            assert!(!gone.wrote_lately, "it went on elsewhere");
            held
        };
        assert_eq!(may_run(&st), ["in-the-app", "since"]);
        (st.procs[0].started, st.procs[1].started) = (None, None);
        assert_eq!(may_run(&st), ["before", "in-the-app", "since"]);
        let _ = std::fs::remove_dir_all(scratch);
    }

    /// #s1286: a quiet row the scan called `growing` is what it would be with no growth: `finished`, or
    /// `idle` where the app's own process was matched by the folder; its group counts it so. Any other row
    /// that grows is left alone.
    #[test]
    fn a_quiet_row_is_not_growing_nor_counted_so() {
        use claude_replay_core::state::{AgentState, Confidence, StateReason, Verdict};
        let mut tracker = crate::state::StateTracker::default();
        for (sid, state, reason) in [
            ("quiet", AgentState::Idle, StateReason::Quiet),
            ("matched", AgentState::Idle, StateReason::Quiet),
            ("still", AgentState::Idle, StateReason::Quiet),
            ("works", AgentState::Busy, StateReason::Tool),
            ("asks", AgentState::Wait, StateReason::Question),
        ] {
            let verdict = Verdict {
                state,
                reason,
                detail: String::new(),
                confidence: Confidence::Observed,
            };
            tracker.publish(sid, verdict, false);
        }
        let row = |sid: &str, state: &str| json!({"id": sid, "state": state, "conf": ""});
        let mut matched = row("matched", "growing");
        matched["pid"] = json!(700);
        let mut root = json!({"groups": [
            {"growing": 4, "idle": 1, "rows": [
                row("quiet", "growing"), matched, row("works", "growing"), row("asks", "growing"),
                row("still", "finished"),
            ]},
            {"growing": 1, "idle": 0, "rows": [row("unknown", "growing")]},
        ]});
        annotate_agent_state(&mut root, &tracker);
        let says = |g: usize| -> Vec<String> {
            root["groups"][g]["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    format!(
                        "{} {}",
                        r["state"].as_str().unwrap(),
                        r["conf"].as_str().unwrap()
                    )
                })
                .collect()
        };
        assert_eq!(
            says(0),
            [
                "finished ",
                "idle unconfirmed",
                "growing ",
                "growing ",
                "finished "
            ]
        );
        assert_eq!(says(1), ["growing "]);
        let counts = |g: usize| (&root["groups"][g]["growing"], &root["groups"][g]["idle"]);
        assert_eq!(counts(0), (&json!(2), &json!(2)));
        assert_eq!(counts(1), (&json!(1), &json!(0)));
    }

    /// #s1286 (the review of !32536296 found it held by nothing): beside the running app the scan calls a
    /// row with a call open `growing` for half an hour though nothing was written for over a minute, as any
    /// agent's; but one that doesn't say whose it is, never.
    #[test]
    fn an_open_call_keeps_a_row_growing_beside_the_running_app() {
        let base = std::env::temp_dir().join(format!("cm-qoder-growing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _env = StateEnv::set(base.join("state"));
        std::fs::create_dir_all(&base).unwrap();
        let idx = Index::new(base.join("cache"), base.join("state"), Vec::new());
        let mut st = State {
            procs: parse_ps("700 /Applications/Qoder.app/Contents/MacOS/Qoder\n"),
            ..State::default()
        };
        let now = SystemTime::now();
        let writers = [("app", Some("app")), ("cli", Some("cli")), ("unsaid", None)];
        for (sid, product) in writers {
            for minutes in [2, 9, 11, 29, 31] {
                let wrote = now - Duration::from_secs(minutes * 60);
                let ts = iso_utc(wrote);
                let identity = product.map_or(String::new(), |p| {
                    format!(r#""businessIdentity":{{"product":"{p}"}},"#)
                });
                let path = base.join(format!("{sid}-{minutes}.jsonl"));
                std::fs::write(&path, format!(
                    "{}\n{}\n",
                    format_args!(r#"{{"type":"user",{identity}"message":{{"role":"user","content":"count the terns"}},"timestamp":"{ts}"}}"#),
                    format_args!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"call_1","name":"Bash","input":{{}}}}]}},"timestamp":"{ts}"}}"#),
                )).unwrap();
                let mut row = growth_row(&format!("/w/{sid}-{minutes}"), false);
                row.agent = Agent::QODER;
                row.path = path;
                row.last_event = Some(
                    wrote
                        .duration_since(SystemTime::UNIX_EPOCH)
                        .unwrap()
                        .as_secs(),
                );
                row.tree_mtime = Some(wrote);
                st.rows.insert(format!("{sid}-{minutes}"), row);
            }
        }
        let growing = |st: &State| {
            let list = idx.assemble(st, &mut Vec::new());
            writers.map(|(sid, _)| {
                [2, 9, 11, 29, 31]
                    .into_iter()
                    .filter(|m| registry_row(&list, &format!("{sid}-{m}"))["state"] == "growing")
                    .collect::<Vec<_>>()
            })
        };
        let all = vec![2, 9, 11, 29];
        assert_eq!(growing(&st), [all.clone(), all.clone(), vec![]]);
        st.procs.clear();
        assert_eq!(growing(&st), [all.clone(), all.clone(), all], "app closed");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1282: beside the running app the sessions it isn't known to have written keep their reading: the
    /// QoderWork family's, whose calls carry ids the scan doesn't read, and a Qoder session of a client too
    /// old to say who it is. At work, with a call open, each has said Done, never that someone must act.
    #[test]
    fn a_session_not_known_to_be_the_app_s_keeps_its_reading_beside_it() {
        let base = std::env::temp_dir().join(format!("cm-qoder-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _env = StateEnv::set(base.join("state"));
        let stores: Vec<(Agent, PathBuf)> = [
            (Agent::QODER, "call_1", "old-client"),
            (Agent::QODERWORK, "msg_2", "qoderwork"),
            (Agent::QWENWORK, "msg_3", "qwenwork"),
            (Agent::QWENWORK, "fc_4", "qwenwork-fc"),
        ]
        .into_iter()
        .map(|(agent, id, sid)| {
            let store = base.join(agent.label());
            let project = store.join("-w-terns");
            std::fs::create_dir_all(&project).unwrap();
            let ts = iso_utc(SystemTime::now() - Duration::from_secs(120));
            // The family's stores list no transcript as short as these two lines.
            let filler = " on the cliff".repeat(1000);
            std::fs::write(project.join(format!("{sid}.jsonl")), format!(
                "{}\n{}\n",
                format_args!(r#"{{"type":"user","cwd":"/w/terns","message":{{"role":"user","content":"count the terns{filler}"}},"timestamp":"{ts}"}}"#),
                format_args!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{}}}}]}},"timestamp":"{ts}"}}"#),
            )).unwrap();
            (agent, store)
        })
        .collect::<HashMap<_, _>>()
        .into_iter()
        .collect();
        let agents = stores.iter().map(|(agent, _)| *agent).collect();
        let idx = Index::new(base.join("cache"), base.join("state"), agents)
            .with_stores(stores)
            .with_processes(
                "700 /Applications/Qoder.app/Contents/MacOS/Qoder\n\
                 701 /Applications/QoderWork.app/Contents/MacOS/QoderWork\n",
            );
        idx.sessions_json(|_| {});
        idx.native_sessions_changed();
        let list: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
        for sid in ["old-client", "qoderwork", "qwenwork", "qwenwork-fc"] {
            let row = registry_row(&list, sid);
            assert_eq!(
                (&row["state"], &row["agentState"], &row["stateReason"]),
                (&json!("finished"), &json!("idle"), &json!("exited")),
                "{sid}"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1296: the Qoder app and the Qoder CLI write into one store, and a folder can hold a session of
    /// each. The CLI's process is the CLI session's, whichever wrote last, whichever is seen growing and
    /// whether or not the app runs: matched to the app's, it made the CLI's live session read as run by
    /// nothing, and a prompt for the app's session was typed at the CLI's.
    #[test]
    fn a_desktop_app_s_session_never_takes_the_process_beside_it() {
        const APP: &str = "700 /Applications/Qoder.app/Contents/MacOS/Qoder\n";
        const CLI: &str = "800 /Users/kit/.qoder/bin/qodercli\n";
        let base = std::env::temp_dir().join(format!("cm-qoder-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _env = StateEnv::set(base.join("state"));
        std::fs::create_dir_all(&base).unwrap();
        let idx = Index::new(base.join("cache"), base.join("state"), Vec::new());
        let now = SystemTime::now();
        let prompt = |product: &str| {
            format!(
                r#"{{"type":"user","businessIdentity":{{"product":"{product}"}},"message":{{"role":"user","content":"count the terns"}}}}"#
            ) + "\n"
        };
        for (ps, newer, grows) in [
            (format!("{APP}{CLI}"), "app", "app"),
            (format!("{APP}{CLI}"), "app", "both"),
            (format!("{APP}{CLI}"), "cli", "none"),
            (CLI.to_string(), "app", "app"),
            (CLI.to_string(), "app", "none"),
        ] {
            let case = format!("{newer} newer, {grows} growing, {ps}");
            let mut st = State {
                procs: parse_ps(&ps),
                ..State::default()
            };
            let cli = st.procs.len() - 1;
            st.procs[cli].cwd = Some("/w/terns".into());
            for sid in ["app", "cli"] {
                let path = base.join(format!("{sid}.jsonl"));
                std::fs::write(&path, prompt(sid)).unwrap();
                let mut row = growth_row("/w/terns", grows == sid || grows == "both");
                row.agent = Agent::QODER;
                row.path = path;
                row.tree_mtime = Some(now - Duration::from_secs(if newer == sid { 5 } else { 60 }));
                st.rows.insert(sid.into(), row);
            }
            // A proof an earlier version banked, or one from before the app took the session up.
            st.rows.get_mut("app").unwrap().proved_pid = Some((800, "/w/terns".into()));
            let pids = |st: &mut State| {
                idx.prove_by_growth(st);
                let mut facts = Vec::new();
                idx.assemble(st, &mut facts);
                ["app", "cli"].map(|sid| {
                    let f = facts.iter().find(|f| f.sid == sid).unwrap();
                    (f.pid, f.confirmed)
                })
            };
            assert_eq!(pids(&mut st), [(None, false), (Some(800), true)], "{case}");
            assert!(st.rows["app"].proved_pid.is_none(), "{case}");
            // Taken up in the CLI, by a prompt that says so, it is the CLI's from then on.
            let row = st.rows.get_mut("app").unwrap();
            let text = std::fs::read_to_string(&row.path).unwrap() + &prompt("cli");
            row.transcript_len = Some(text.len() as u64);
            std::fs::write(&row.path, text).unwrap();
            row.tree_mtime = Some(now);
            for row in st.rows.values_mut() {
                (row.proved_pid, row.grew_at) = (None, None);
            }
            assert_eq!(pids(&mut st), [(Some(800), true), (None, false)], "{case}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1296: a folder with more processes that name no session than its newest session takes. Each one
    /// left over may run any other session that wrote since the process started, and nobody can tell
    /// which. One last written before every such process started is run by none of them, and a call it
    /// left open was cut off.
    #[test]
    fn a_process_left_over_in_a_folder_may_run_another_session_of_it() {
        let scratch = std::env::temp_dir().join(format!("cm-beside-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        const NAMED: &str = "--resume 11111111-2222-4333-8444-555555555555";
        const OTHER_AGENT: &str = "another agent's";
        const HOLDS_D: &str = "--holds-d-open";
        // The processes (arguments, seconds since the start), what sets session `b` apart, and who may be run.
        type Case<'a> = (&'a [(&'a str, Option<u64>)], &'a str, &'a [&'a str]);
        let cases: &[Case] = &[
            (&[("", Some(300))], "", &[]),
            (&[("", Some(300)), ("", Some(600))], "", &["b", "c"]),
            (&[("", None), ("", None)], "", &["b", "c"]),
            (
                &[("", Some(300)), ("", Some(400)), ("", Some(600))],
                "",
                &["b", "c"],
            ),
            // Started after `c` last wrote (30 s ago), after `b` did (20 s ago), then after `a` did too
            // (10 s ago).
            (&[("", Some(15)), ("", Some(25))], "", &["b"]),
            (&[("", Some(15)), ("", Some(600))], "", &["b", "c"]),
            (&[("", Some(15)), ("", Some(16))], "", &[]),
            (&[("", Some(5)), ("", Some(600))], "", &[]),
            (&[("", Some(5)), ("", Some(6))], "", &[]),
            // Neither of these is a process nothing is known of.
            (&[("", Some(300)), (NAMED, Some(600))], "", &[]),
            (&[("", Some(300)), ("-p count", Some(600))], "", &[]),
            // Nor may these run a session of this folder: another agent's process, a helper, and one that
            // holds another folder's session open.
            (&[("", Some(300)), (OTHER_AGENT, Some(600))], "", &[]),
            (&[("", Some(300)), ("daemon run", Some(600))], "", &[]),
            (&[("", Some(300)), (HOLDS_D, Some(600))], "", &[]),
            // `b` is one of them only where it may be.
            (&[("", Some(300)), ("", Some(600))], "a worker", &["c"]),
            (&[("", Some(300)), ("", Some(600))], "elsewhere", &["c"]),
            (&[("", Some(300)), ("", Some(600))], "the app's", &["c"]),
            // `a` is the newest by its file's time alone, last written long before either started: it is
            // matched to one all the same, so only one is left.
            (
                &[("", Some(300)), ("", Some(600))],
                "a is only touched",
                &["b", "c"],
            ),
        ];
        for agent in [Agent::QODER, Agent::CLAUDE] {
            let (qoder, claude) = ("/Users/kit/.qoder/bin/qodercli", "/opt/homebrew/bin/claude");
            let (exe, other) = if agent == Agent::QODER {
                (qoder, claude)
            } else {
                (claude, qoder)
            };
            for (held, b, may_run) in cases {
                let ps: String = held
                    .iter()
                    .enumerate()
                    .map(|(i, (args, _))| match *args {
                        OTHER_AGENT => format!("{} {other}\n", 800 + i),
                        _ => format!("{} {exe} {args}\n", 800 + i),
                    })
                    .collect();
                let mut st = State {
                    procs: parse_ps(&ps),
                    ..State::default()
                };
                for (p, (args, age)) in st.procs.iter_mut().zip(*held) {
                    p.cwd = Some("/w/terns".into());
                    p.started = age.map(|age| now - age);
                    if *args == HOLDS_D {
                        p.open_jsonl = vec!["/store/d.jsonl".into()];
                    }
                }
                if held.iter().any(|(args, _)| *args == HOLDS_D) {
                    let mut row = growth_row("/w/skuas", false);
                    row.agent = agent;
                    row.path = "/store/d.jsonl".into();
                    st.rows.insert("d".into(), row);
                }
                for (sid, age) in [("a", 10), ("b", 20), ("c", 30)] {
                    let mut row = growth_row("/w/terns", false);
                    row.agent = agent;
                    row.last_event = Some(now - age);
                    row.tree_mtime = Some(SystemTime::now() - Duration::from_secs(age));
                    if sid == "a" && *b == "a is only touched" {
                        row.last_event = Some(now - 5000);
                    }
                    if sid == "b" {
                        row.one_shot = *b == "a worker";
                        row.app_wrote = *b == "the app's";
                        if *b == "elsewhere" {
                            row.cwd = Some("/w/skuas".into());
                        }
                    }
                    st.rows.insert(sid.into(), row);
                }
                let mut facts = Vec::new();
                idx.assemble(&st, &mut facts);
                let mut found: Vec<&str> = facts
                    .iter()
                    .filter(|f| f.process_beside)
                    .map(|f| f.sid.as_str())
                    .collect();
                found.sort();
                assert_eq!(found, *may_run, "{}: {held:?}, b {b}", agent.label());
                let linked: Vec<&str> = facts
                    .iter()
                    .filter(|f| f.pid.is_some() && f.sid != "d")
                    .map(|f| f.sid.as_str())
                    .collect();
                assert_eq!(linked, ["a"], "{}: {held:?}, b {b}", agent.label());
            }
        }
        // The app's own process, in that folder too, is no process of the CLI's.
        let mut st = State {
            procs: parse_ps(
                "700 /Applications/Qoder.app/Contents/MacOS/Qoder\n800 /Users/kit/.qoder/bin/qodercli\n",
            ),
            ..State::default()
        };
        for p in &mut st.procs {
            p.cwd = Some("/w/terns".into());
            p.started = Some(now - 300);
        }
        // `a` is the newest by its file's time alone, and the CLI's one process is matched to it all the same.
        for (sid, age, wrote) in [("a", 10, 5000), ("b", 20, 20)] {
            let mut row = growth_row("/w/terns", false);
            row.agent = Agent::QODER;
            row.last_event = Some(now - wrote);
            row.tree_mtime = Some(SystemTime::now() - Duration::from_secs(age));
            st.rows.insert(sid.into(), row);
        }
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert!(facts.iter().all(|f| !f.process_beside), "the app's own");
        // Nor is it the newest session's, whose own process is there, though the app's has the lower pid.
        let newest = facts.iter().find(|f| f.sid == "a").unwrap();
        assert_eq!((newest.pid, newest.confirmed), (Some(800), false));
        let _ = std::fs::remove_dir_all(scratch);
    }

    /// #s1296, from the store and the process list to the rows: two Qoder CLI sessions in one folder, each
    /// at a command in a `qodercli` that doesn't say which it runs. Neither asks for a person, the older one
    /// also once it is quiet, and with a third session between them whose turn has ended and whose process
    /// was quit; with its own process gone its call was cut off, and it does.
    #[test]
    fn two_cli_sessions_at_work_in_one_folder_ask_for_nobody() {
        let base = std::env::temp_dir().join(format!("cm-qoder-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let _env = StateEnv::set(base.join("state"));
        let store = base.join("projects");
        let project = store.join("-w-terns");
        std::fs::create_dir_all(&project).unwrap();
        let reasons = |tag: &str, ps: &str, older: u64| {
            let now = SystemTime::now();
            for (sid, age) in [("newer", 20), ("older", older)] {
                let wrote = now - Duration::from_secs(age);
                let ts = iso_utc(wrote);
                let path = project.join(format!("{sid}.jsonl"));
                std::fs::write(&path, format!(
                    "{}\n{}\n",
                    format_args!(r#"{{"type":"user","cwd":"/w/terns","businessIdentity":{{"product":"cli"}},"message":{{"role":"user","content":"count the terns"}},"timestamp":"{ts}"}}"#),
                    format_args!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"call_{sid}","name":"Bash","input":{{}}}}]}},"timestamp":"{ts}"}}"#),
                )).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(wrote)
                    .unwrap();
            }
            let idx = Index::new(base.join(tag), base.join("state"), vec![Agent::QODER])
                .with_stores(vec![(Agent::QODER, store.clone())])
                .with_processes(ps);
            for p in &mut idx.state.lock().unwrap().procs {
                p.cwd = Some("/w/terns".into());
            }
            idx.sessions_json(|_| {});
            idx.native_sessions_changed();
            let list: Value = serde_json::from_str(&idx.sessions_json(|_| {})).unwrap();
            ["newer", "older"].map(|sid| {
                let row = registry_row(&list, sid);
                (
                    row["agentState"].as_str().unwrap().to_string(),
                    row["stateReason"].as_str().unwrap().to_string(),
                )
            })
        };
        const ONE: &str = "800 /Users/kit/.qoder/bin/qodercli\n";
        const TWO: &str =
            "800 /Users/kit/.qoder/bin/qodercli\n801 /Users/kit/.qoder/bin/qodercli\n";
        let is = |state: &str, reason: &str| (state.to_string(), reason.to_string());
        let tool = || is("busy", "tool");
        assert_eq!(reasons("two", TWO, 40), [tool(), tool()]);
        assert_eq!(
            reasons("two-quiet", TWO, 900),
            [tool(), is("idle", "quiet")]
        );
        assert_eq!(
            reasons("one", ONE, 40),
            [tool(), is("idle", "exited-mid-work")]
        );
        // Its process may as well run the one that ended: nobody can tell.
        let wrote = SystemTime::now() - Duration::from_secs(30);
        let ts = iso_utc(wrote);
        let ended = project.join("ended.jsonl");
        std::fs::write(&ended, format!(
            "{}\n{}\n",
            format_args!(r#"{{"type":"user","cwd":"/w/terns","businessIdentity":{{"product":"cli"}},"message":{{"role":"user","content":"count the skuas"}},"timestamp":"{ts}"}}"#),
            format_args!(r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{{"type":"text","text":"Four skuas."}}]}},"timestamp":"{ts}"}}"#),
        )).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&ended)
            .unwrap()
            .set_modified(wrote)
            .unwrap();
        assert_eq!(reasons("ended-between", TWO, 40), [tool(), tool()]);
        assert_eq!(
            reasons("ended-between-one", ONE, 40),
            [tool(), is("idle", "exited-mid-work")]
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1282: the app's program is known by its whole path, with or without arguments, and neither the
    /// CLI, the app's helper programs, nor another app is it.
    #[test]
    fn a_desktop_app_is_known_by_its_program_s_path() {
        let app = claude_replay_core::adapter(Agent::QODER)
            .desktop_app()
            .unwrap();
        let contents = "/Applications/Qoder.app/Contents";
        for (argv, runs) in [
            (format!("{contents}/MacOS/Qoder"), true),
            (
                format!("{contents}/MacOS/Qoder --import file:///x/loader.js"),
                true,
            ),
            (
                "/Users/kit/Applications/Qoder.app/Contents/MacOS/Qoder".into(),
                true,
            ),
            (format!("{contents}/Frameworks/Qoder"), false),
            ("/Users/kit/.qoder/bin/qodercli -r s1".into(), false),
            (
                "qodercli /Applications/Qoder.app/Contents/MacOS/Qoder".into(),
                false,
            ),
            (
                "/Applications/QoderWork.app/Contents/MacOS/QoderWork".into(),
                false,
            ),
        ] {
            let procs = parse_ps(&format!("700 {argv}\n"));
            assert_eq!(procs[0].runs(app), runs, "{argv}");
        }
    }

    #[test]
    fn a_quiet_antigravity_process_keeps_its_session_live_and_read_only() {
        let scratch = std::env::temp_dir().join(format!("cm-agy-link-{}", std::process::id()));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let cwd = "/w/harbor";
        let mut procs = parse_ps("700 /opt/bin/agy\n900 codex\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        assert!(is_agent_exe(&procs[0].exe_base, &procs[0].argv));
        let mut st = State {
            procs,
            ..State::default()
        };
        let mut agy = growth_row(cwd, false);
        agy.agent = Agent::ANTIGRAVITY;
        agy.tree_mtime = Some(SystemTime::now() - Duration::from_secs(3600));
        st.rows.insert("agy-session".into(), agy);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        let row = registry_row(&snapshot, "agy-session");
        assert_eq!(row["pid"], 700);
        assert_eq!(row["state"], "idle");
        assert!(row.get("injectable").is_none());
        let _ = std::fs::remove_dir_all(scratch);
    }

    /// An open transcript reserves its process as firmly as an argv identity. Removing
    /// that session from recency must not give its process to an older history.
    #[test]
    fn an_open_transcript_owner_cannot_be_claimed_by_an_older_history() {
        let scratch = std::env::temp_dir().join(format!("cm-open-owner-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut procs = parse_ps("900 codex\n");
        apply_lsof(
            &mut procs,
            "p900\nfcwd\nn/w/harbor\nf12\nn/w/current.jsonl\n",
        );
        apply_env(&mut procs, "900 codex TMUX_PANE=%1\n");
        in_tmux(&mut procs);
        let mut st = State {
            procs,
            ..State::default()
        };
        for (sid, modified) in [("older", 1), ("current", 2)] {
            let mut row = growth_row("/w/harbor", false);
            row.agent = Agent::CODEX;
            row.path = PathBuf::from(if sid == "current" {
                "/w/./current.jsonl".to_string()
            } else {
                format!("/w/{sid}.jsonl")
            });
            row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(modified));
            st.rows.insert(sid.into(), row);
        }
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert_eq!(
            facts.iter().find(|f| f.sid == "current").unwrap().pid,
            Some(900)
        );
        assert_eq!(facts.iter().find(|f| f.sid == "older").unwrap().pid, None);
        st.send_links = facts
            .iter()
            .map(|f| {
                (
                    f.sid.clone(),
                    SendLink {
                        pid: f.pid,
                        pane: f.pane.clone(),
                        confirmed: f.confirmed,
                        named: f.named,
                    },
                )
            })
            .collect();
        let snapshot = idx.assemble(&st, &mut Vec::new());
        let current = snapshot["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .find(|r| r["id"] == "current")
            .unwrap();
        assert_eq!(
            current["injectable"], true,
            "no phantom live sibling blocks the real owner"
        );
        assert!(current.get("projActive").is_none());

        let mut remaining = parse_ps("901 codex\n");
        apply_lsof(&mut remaining, "p901\nfcwd\nn/w/harbor\n");
        st.procs.extend(remaining);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert_eq!(
            facts.iter().find(|f| f.sid == "current").unwrap().pid,
            Some(900)
        );
        assert_eq!(
            facts.iter().find(|f| f.sid == "older").unwrap().pid,
            Some(901)
        );
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A same-PID /clear or /resume leaves argv naming the old session. Conflicting
    /// growth must fence that old link, including an already consented tmux pane.
    #[test]
    fn conflicting_growth_withholds_send_from_a_stale_argv_owner() {
        let scratch = std::env::temp_dir().join(format!("cm-stale-argv-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let owner = "11111111-2222-4333-8444-555555555555";
        for argv in [
            format!("claude --resume {owner}"),
            format!("claude --session-id {owner}"),
            "claude attach 11111111".into(),
        ] {
            for (herdr, retained) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut procs = parse_ps(&format!("701 {argv}\n900 codex\n"));
                apply_lsof(
                    &mut procs,
                    "p701\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
                );
                if herdr {
                    apply_env(&mut procs, "701 claude HERDR_PANE_ID=w1:p6\n");
                    apply_nesting(&mut procs, "1 0 launchd\n60 1 herdr\n701 60 claude\n");
                } else {
                    apply_env(&mut procs, "701 claude TMUX_PANE=%3\n");
                    in_tmux(&mut procs);
                }
                let mut st = State {
                    procs,
                    ..State::default()
                };
                let mut old = growth_row("/w/harbor", false);
                old.proved_pid = retained.then(|| (701, "/w/harbor".into()));
                st.rows.insert(owner.into(), old);
                st.rows
                    .insert("new-session".into(), growth_row("/w/harbor", true));
                let mut codex = growth_row("/w/harbor", true);
                codex.agent = Agent::CODEX;
                st.rows.insert("codex".into(), codex);
                // A separate unnamed process makes normal ownership unambiguous. Its
                // departure then leaves exactly the stale named process as the candidate.
                let mut unnamed = parse_ps("700 claude\n");
                apply_lsof(&mut unnamed, "p700\nfcwd\nn/w/harbor\n");
                st.procs.extend(unnamed);
                idx.prove_by_growth(&mut st);
                assert_eq!(
                    st.rows["new-session"]
                        .proved_pid
                        .as_ref()
                        .map(|(pid, _)| *pid),
                    Some(700)
                );
                let mut before = Vec::new();
                idx.assemble(&st, &mut before);
                assert!(before.iter().find(|f| f.sid == owner).unwrap().confirmed);
                st.procs.retain(|p| p.pid != 700);
                idx.prove_by_growth(&mut st);
                assert!(
                    st.rows["new-session"].proved_pid.is_none(),
                    "do not guess a new owner"
                );
                for idle in [false, true] {
                    if idle {
                        st.rows.get_mut("new-session").unwrap().grew_at = None;
                        idx.prove_by_growth(&mut st);
                    }
                    let mut facts = Vec::new();
                    let snapshot = idx.assemble(&st, &mut facts);
                    let old = facts.iter().find(|f| f.sid == owner).unwrap();
                    assert_eq!(old.pid, Some(701));
                    let send = SendLink {
                        pid: old.pid,
                        pane: old.pane.clone(),
                        confirmed: old.confirmed,
                        named: old.named,
                    };
                    assert_eq!(
                        pane_target_from(Agent::CLAUDE, &send),
                        Err(SendRefusal::UnprovenLink),
                        "{argv}, herdr={herdr}, idle={idle}"
                    );
                    assert!(!old.named, "a stale name cannot carry restore consent");
                    let row = snapshot["groups"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|g| g["rows"].as_array().unwrap())
                        .find(|r| r["id"] == owner)
                        .unwrap();
                    assert!(row.get("injectable").is_none());
                }
                // Fresh growth of the original session is independent recovery evidence.
                st.rows.get_mut(owner).unwrap().grew_at = Some(Instant::now());
                idx.prove_by_growth(&mut st);
                let mut facts = Vec::new();
                idx.assemble(&st, &mut facts);
                assert!(facts.iter().find(|f| f.sid == owner).unwrap().confirmed);
                assert!(facts.iter().find(|f| f.sid == "codex").unwrap().confirmed);

                // A new contradiction fences again. Process exit discards that fence;
                // the PID can subsequently belong to a new explicit launch.
                st.rows.get_mut(owner).unwrap().grew_at = None;
                st.rows.get_mut("new-session").unwrap().grew_at = Some(Instant::now());
                idx.prove_by_growth(&mut st);
                let at = st.procs.iter().position(|p| p.pid == 701).unwrap();
                let process = st.procs.remove(at);
                idx.prove_by_growth(&mut st);
                st.rows.get_mut("new-session").unwrap().grew_at = None;
                st.procs.push(process);
                idx.prove_by_growth(&mut st);
                let mut facts = Vec::new();
                idx.assemble(&st, &mut facts);
                assert!(facts.iter().find(|f| f.sid == owner).unwrap().confirmed);
            }
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// #s258 beside #s250: a `claude --resume S1` that `/clear`s to S2 keeps S1 in its argv. With
    /// a verified record naming S2, the record answers what the growth fence could only doubt:
    /// S2 is linked to the process and a herdr send may go to it beside a live sibling, and S1 is
    /// linked to nothing. With no record, the fence holds as on main: S1 is unconfirmed and
    /// unsendable, and nothing guesses S2's process. The fence needs the stale process to be the
    /// directory's only candidate, so that case has no sibling process.
    #[test]
    fn a_cleared_resume_follows_its_record_and_without_one_is_fenced() {
        let scratch =
            std::env::temp_dir().join(format!("cm-cleared-resume-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        let s2 = "22222222-2222-4333-8444-555555555555";
        let s3 = "33333333-2222-4333-8444-555555555555";
        let cwd = "/w/harbor";
        for recorded in [true, false] {
            let ps = if recorded {
                format!("701 claude --resume {s1}\n702 claude --session-id {s3}\n")
            } else {
                format!("701 claude --resume {s1}\n")
            };
            let mut procs = parse_ps(&ps);
            apply_lsof(
                &mut procs,
                "p701\nfcwd\nn/w/harbor\np702\nfcwd\nn/w/harbor\n",
            );
            apply_env(
                &mut procs,
                "701 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
                 702 claude HERDR_PANE_ID=w1:p7 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
            );
            apply_nesting(
                &mut procs,
                "1 0 launchd\n60 1 herdr\n701 60 claude\n702 60 claude\n",
            );
            if recorded {
                procs[0].native_session = Identity::Verified(s2.into());
            }
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row(cwd, false));
            st.rows.insert(s2.into(), growth_row(cwd, true));
            if recorded {
                st.rows.insert(s3.into(), growth_row(cwd, false));
            }
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let fact = |sid: &str| facts.iter().find(|f| f.sid == sid).unwrap();
            if recorded {
                assert_eq!(fact(s2).pid, Some(701));
                assert!(fact(s2).confirmed);
                assert_eq!(fact(s3).pid, Some(702), "the sibling is live");
                assert!(
                    matches!(pane_send_target(&st, s2), Ok((701, PaneAddr::Herdr { .. }))),
                    "the record's session takes a herdr send beside a live sibling"
                );
                assert_eq!(fact(s1).pid, None, "the stale argv names nothing");
                assert!(pane_send_target(&st, s1).is_err());
            } else {
                let old = fact(s1);
                assert_eq!(old.pid, Some(701));
                assert!(!old.confirmed && !old.named, "the growth fence holds");
                assert_eq!(
                    pane_send_target(&st, s1).map(|(pid, _)| pid),
                    Err(SendRefusal::UnprovenLink)
                );
                assert_eq!(
                    fact(s2).pid,
                    None,
                    "no owner is guessed for the new session"
                );
            }
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A target that exits during the growth linger cannot borrow a named sibling's
    /// process, even while a different agent is also growing in the directory.
    #[test]
    fn lingering_growth_never_takes_a_siblings_explicit_process() {
        let scratch =
            std::env::temp_dir().join(format!("cm-growth-exit-owner-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let sibling = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!("701 claude --session-id {sibling}\n900 codex\n"));
        apply_lsof(
            &mut procs,
            "p701\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        let mut st = State {
            procs,
            ..State::default()
        };
        let mut departed = growth_row("/w/harbor", true);
        departed.proved_pid = Some((700, "/w/harbor".into()));
        st.rows.insert("departed".into(), departed);
        let mut owner = growth_row("/w/harbor", false);
        owner.proved_pid = Some((701, "/w/harbor".into()));
        st.rows.insert(sibling.into(), owner);
        let mut codex = growth_row("/w/harbor", true);
        codex.agent = Agent::CODEX;
        st.rows.insert("codex".into(), codex);
        idx.prove_by_growth(&mut st);
        assert!(
            st.rows["departed"].proved_pid.is_none(),
            "the departed process stays departed"
        );
        assert_eq!(
            st.rows[sibling].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(701)
        );
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert_eq!(
            facts.iter().find(|f| f.sid == "departed").unwrap().pid,
            None
        );
        assert_eq!(
            facts.iter().find(|f| f.sid == sibling).unwrap().pid,
            Some(701)
        );
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A retained growth proof already owns its PID even when an older history receives
    /// a newer idle-maintenance mtime. The entire facts/send-eligibility chain must agree.
    #[test]
    fn a_growth_proven_owner_reserves_its_process_from_newer_idle_history() {
        let scratch = std::env::temp_dir().join(format!("cm-proof-owner-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut procs = parse_ps("700 claude\n900 codex\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(&mut procs, "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/Users/x/.config/herdr/sessions/trial/herdr.sock\n");
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n",
        );
        let mut st = State {
            procs,
            ..State::default()
        };
        for (sid, agent, modified, growing) in [
            ("current", Agent::CLAUDE, 3, true),
            ("older", Agent::CLAUDE, 4, false),
            ("codex", Agent::CODEX, 5, true),
        ] {
            let mut row = growth_row("/w/harbor", growing);
            row.agent = agent;
            row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(modified));
            st.rows.insert(sid.into(), row);
        }
        idx.prove_by_growth(&mut st);
        assert_eq!(
            st.rows["current"].proved_pid.as_ref().map(|(pid, _)| *pid),
            Some(700)
        );
        for growing in [true, false] {
            st.rows.get_mut("current").unwrap().grew_at = growing.then(Instant::now);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            assert_eq!(
                facts.iter().find(|f| f.sid == "current").unwrap().pid,
                Some(700)
            );
            assert_eq!(facts.iter().find(|f| f.sid == "older").unwrap().pid, None);
            st.send_links = facts
                .iter()
                .map(|f| {
                    (
                        f.sid.clone(),
                        SendLink {
                            pid: f.pid,
                            pane: f.pane.clone(),
                            confirmed: f.confirmed,
                            named: f.named,
                        },
                    )
                })
                .collect();
            let snapshot = idx.assemble(&st, &mut Vec::new());
            let current = snapshot["groups"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|g| g["rows"].as_array().unwrap())
                .find(|r| r["id"] == "current")
                .unwrap();
            assert_eq!(current["injectable"], true);
            assert!(current.get("projActive").is_none());
        }
        st.procs.retain(|p| p.pid != 700);
        idx.prove_by_growth(&mut st);
        assert!(st.rows["current"].proved_pid.is_none());
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        assert_eq!(facts.iter().find(|f| f.sid == "current").unwrap().pid, None);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// #s298: a row says `dialog` — question, permission or plan — only for a session the page can
    /// answer (`sendsImages`: a Claude session in a herdr pane it may type into) and only for a
    /// wait herdr or the client itself saw; an inferred permission, a busy session or a row it
    /// cannot type into says nothing.
    #[test]
    fn a_row_offers_a_dialog_only_where_one_was_seen_and_can_be_answered() {
        use claude_replay_core::state::{AgentState, Confidence, StateReason, Verdict};
        let v = |state, reason, confidence| Verdict {
            state,
            reason,
            detail: String::new(),
            confidence,
        };
        let mut tracker = crate::state::StateTracker::default();
        let cases = [
            (
                "q",
                true,
                v(
                    AgentState::Wait,
                    StateReason::Question,
                    Confidence::Observed,
                ),
                false,
                Some("question"),
            ),
            (
                "p",
                true,
                v(
                    AgentState::Wait,
                    StateReason::PlanApproval,
                    Confidence::Observed,
                ),
                false,
                Some("plan"),
            ),
            (
                "h",
                true,
                v(
                    AgentState::Wait,
                    StateReason::Permission,
                    Confidence::Inferred,
                ),
                true,
                Some("permission"),
            ),
            (
                "g",
                true,
                v(
                    AgentState::Wait,
                    StateReason::Permission,
                    Confidence::Inferred,
                ),
                false,
                None,
            ),
            (
                "b",
                true,
                v(AgentState::Busy, StateReason::Tool, Confidence::Observed),
                true,
                None,
            ),
            (
                "t",
                false,
                v(
                    AgentState::Wait,
                    StateReason::Question,
                    Confidence::Observed,
                ),
                false,
                None,
            ),
        ];
        let mut rows = Vec::new();
        for (sid, answerable, verdict, by_herdr, _) in &cases {
            tracker.publish(sid, verdict.clone(), *by_herdr);
            rows.push(if *answerable {
                json!({"id": sid, "sendsImages": true})
            } else {
                json!({"id": sid})
            });
        }
        let mut root = json!({"groups": [{"rows": rows}]});
        annotate_agent_state(&mut root, &tracker);
        for (i, (sid, _, _, _, want)) in cases.iter().enumerate() {
            let row = &root["groups"][0]["rows"][i];
            assert_eq!(row["dialog"].as_str(), *want, "{sid}: {row}");
        }
    }

    /// #s1018: a row says whether herdr reads its finished turn as seen (`herdrSeen`), and says
    /// nothing where herdr has no seen bit for it.
    #[test]
    fn a_row_carries_herdrs_seen_bit_for_a_finished_turn() {
        use claude_replay_core::state::{AgentState, Confidence, StateReason, Verdict};
        let ended = Verdict {
            state: AgentState::Idle,
            reason: StateReason::EndedQuestion,
            detail: String::new(),
            confidence: Confidence::Observed,
        };
        let mut tracker = crate::state::StateTracker::default();
        tracker.publish_seen("seen", ended.clone(), Some(true));
        tracker.publish_seen("unseen", ended.clone(), Some(false));
        tracker.publish_seen("none", ended, None);
        let mut root =
            json!({"groups": [{"rows": [{"id": "seen"}, {"id": "unseen"}, {"id": "none"}]}]});
        annotate_agent_state(&mut root, &tracker);
        let rows = &root["groups"][0]["rows"];
        assert_eq!(rows[0]["herdrSeen"], true, "{}", rows[0]);
        assert_eq!(rows[1]["herdrSeen"], false, "{}", rows[1]);
        assert!(rows[2].get("herdrSeen").is_none(), "{}", rows[2]);
    }

    /// #s234's review: only the flags a launch passes name a session for a grant to follow — never
    /// a bare id in an interactive prompt, an `attach` client, a fork's parent, a one-shot, `-r`
    /// or a path.
    #[test]
    fn only_a_launch_flag_names_a_session_for_a_grant_to_follow() {
        let sid = "3f1e2d3c-0000-4000-8000-000000000a01";
        let child = "11111111-0000-4000-8000-000000000000";
        for (argv, want) in [
            (format!("claude --resume {sid}"), true),
            (format!("claude --session-id {sid} --name x"), true),
            (format!("claude pick up where {sid} left off"), false),
            (format!("claude attach {sid}"), false),
            (format!("claude attach {}", &sid[..8]), false),
            (format!("claude --fork-session --resume {sid}"), false),
            (
                format!("claude --session-id {child} --fork-session --resume {sid}"),
                false,
            ),
            (format!("claude -p --resume {sid}"), false),
            (format!("claude -r {sid}"), false),
            (format!("claude --resume /x/{sid}.jsonl"), false),
            ("claude --resume".to_string(), false),
            (format!("claude --resume {child}"), false),
        ] {
            assert_eq!(names_exactly(&argv, sid), want, "{argv}");
        }
    }

    /// #s234 (Hong's option 1 on #s233): herdr restores a session as `claude --resume <id>`, a new
    /// process. Its row keeps the grant made for the old one when that process names the session
    /// itself, in the same herdr pane on the same server; a process found by its directory alone
    /// (`claude --resume` with no id) does not, though it is the same pane.
    #[test]
    fn a_herdr_restore_of_the_same_session_keeps_its_grant_on_the_row() {
        let scratch = std::env::temp_dir().join(format!("cm-herdr-restore-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let sid = "3f1e2d3c-0000-4000-8000-000000000a01";
        let socket = "/Users/x/.config/herdr/sessions/trial/herdr.sock";
        let now = 1_791_400_000u64;
        let world = |argv: &str| {
            let mut procs = parse_ps(&format!("  701 claude {argv}\n"));
            apply_tty(&mut procs, "  701 ttys004 00:20\n", now);
            apply_env(
                &mut procs,
                &format!(
                    "  701 claude HERDR_ENV=1 HERDR_PANE_ID=w1:p2 HERDR_SOCKET_PATH={socket}\n"
                ),
            );
            apply_nesting(
                &mut procs,
                "  1 0 launchd\n  60 1 herdr\n  61 60 zsh\n  701 61 claude\n",
            );
            apply_lsof(&mut procs, "p701\nfcwd\nn/w/harbor\n");
            let mut st = State {
                procs,
                ..Default::default()
            };
            let mut row = growth_row("/w/harbor", false);
            row.first_event = Some(now - 600);
            row.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 5));
            row.last_event = Some(now - 5);
            st.rows.insert(sid.into(), row);
            st
        };
        // The grant was made for the process before the restore.
        idx.consent()
            .grant(Some(&format!("herdr:{socket}")), "w1:p2", sid, 700)
            .expect("the grant");
        let consented = |st: &State| {
            let mut facts = Vec::new();
            let snapshot = idx.assemble(st, &mut facts);
            fn find<'a>(v: &'a Value, id: &str) -> Option<&'a Value> {
                match v {
                    Value::Object(m) if m.get("id").and_then(|i| i.as_str()) == Some(id) => Some(v),
                    Value::Object(m) => m.values().find_map(|c| find(c, id)),
                    Value::Array(a) => a.iter().find_map(|c| find(c, id)),
                    _ => None,
                }
            }
            let row = find(&snapshot, sid).expect("the row").clone();
            assert_eq!(row["injectable"], true, "{row}");
            (row["consented"].clone(), facts[0].named)
        };
        assert_eq!(
            consented(&world(&format!("--resume {sid}"))),
            (json!(true), true),
            "the restored process names its session: the grant follows it"
        );
        assert_eq!(
            consented(&world("--resume")),
            (json!(false), false),
            "found by its directory alone: a new grant is needed"
        );
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s50, as aries-black showed it: a coordinator and two `claude -p` workers in one repo, both
    /// workers carrying the coordinator's `TMUX_PANE`. The first worker, deep in a long Bash, is
    /// not the directory's newest session; the second wrote last. Each worker keeps its OWN
    /// process, the coordinator keeps its pane (alone among the directory's candidates, so
    /// confirmed), a finished worker session stays finished, and no worker is offered the pane.
    #[test]
    fn one_shot_workers_pair_with_their_sessions_and_leave_the_coordinator_its_pane() {
        let scratch = std::env::temp_dir().join(format!("cm-one-shot-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let now = 1_791_400_000u64;
        let mut procs = parse_ps(
            "  100 claude --dangerously-skip-permissions --resume\n\
             201 claude -p You are a builder on B74 --permission-mode bypassPermissions --output-format stream-json --verbose\n\
             202 claude -p You are a reviewer on B71 --permission-mode bypassPermissions --output-format stream-json --verbose\n",
        );
        apply_tty(
            &mut procs,
            "  100 ttys003 02:00:00\n  201 ?? 10:00\n  202 ?? 02:00\n",
            now,
        );
        let pane = "TMUX=/private/tmp/tmux-501/default,88,0 TMUX_PANE=%0";
        apply_env(
            &mut procs,
            &format!("  100 claude {pane}\n  201 claude {pane}\n  202 claude {pane}\n"),
        );
        // The coordinator in the pane; its workers below its Bash.
        apply_nesting(
            &mut procs,
            "1 0 launchd\n88 1 tmux\n90 88 zsh\n100 90 claude\n110 100 zsh\n201 110 claude\n\
             120 100 zsh\n202 120 claude\n",
        );
        assert!(!procs[0].under_agent && procs[1].under_agent && procs[2].under_agent);
        apply_lsof(
            &mut procs,
            "p100\nfcwd\nn/w/knack\np201\nfcwd\nn/w/knack\np202\nfcwd\nn/w/knack\n",
        );
        let mut st = State {
            procs,
            ..Default::default()
        };
        let at = |secs_ago: u64| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - secs_ago));
        let row = |first_ago: u64, wrote_ago: u64, one_shot: bool| {
            let mut r = growth_row("/w/knack", false);
            r.first_event = Some(now - first_ago);
            r.tree_mtime = at(wrote_ago);
            r.last_event = Some(now - wrote_ago);
            r.one_shot = one_shot;
            r
        };
        st.rows.insert("coord".into(), row(7_200, 300, false));
        st.rows.insert("w1".into(), row(599, 240, true)); // mid-Bash: quiet for four minutes
        st.rows.insert("w2".into(), row(119, 5, true)); // the directory's newest
        st.rows.insert("w0".into(), row(5_000, 4_000, true)); // an earlier worker, finished
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        let fact = |sid: &str| facts.iter().find(|f| f.sid == sid).expect("a row");
        assert_eq!(
            fact("w1").pid,
            Some(201),
            "the quiet worker keeps its own process"
        );
        assert_eq!(fact("w2").pid, Some(202));
        assert!(fact("w1").confirmed && fact("w2").confirmed);
        assert_eq!(fact("w0").pid, None, "a finished worker stays finished");
        assert_eq!(
            fact("coord").pid,
            Some(100),
            "the coordinator keeps its process"
        );
        assert!(
            fact("coord").confirmed,
            "alone among the directory's candidates"
        );
        assert_eq!(fact("coord").pane.as_ref().map(|t| t.pane()), Some("%0"));
        for w in ["w1", "w2"] {
            assert!(
                fact(w).pane.is_none() && fact(w).term.is_none(),
                "a worker is never offered the pane it inherited"
            );
        }
    }

    /// #s53: the starter is read from the environment only when Claude Code marked the process a
    /// child session; a stray `CLAUDE_CODE_SESSION_ID` alone, or a malformed one, names nobody.
    #[test]
    fn a_process_names_its_starter_only_as_a_marked_child() {
        let parent = "491ffb04-574b-4635-bad7-74d06fa212c6";
        let mut procs = parse_ps("  1 claude -p a\n  2 claude -p b\n  3 claude -p c\n");
        apply_env(
            &mut procs,
            &format!(
                "  1 claude CLAUDE_CODE_SESSION_ID={parent} CLAUDE_CODE_CHILD_SESSION=1 CLAUDE_PID=46771\n\
                 2 claude CLAUDE_CODE_SESSION_ID={parent}\n\
                 3 claude CLAUDE_CODE_SESSION_ID=not-a-uuid CLAUDE_CODE_CHILD_SESSION=1\n"
            ),
        );
        assert_eq!(procs[0].parent_session.as_deref(), Some(parent));
        assert_eq!(procs[1].parent_session, None, "not marked a child");
        assert_eq!(procs[2].parent_session, None, "not a session id");
    }

    /// #s53, the whole path: a running worker's environment names its coordinator, the edge is
    /// banked before the snapshot is drawn, the row says `startedBy`, a monitor started afresh
    /// reads the edge back after the worker is gone, and the coordinator's compose box survives
    /// its own live worker but not an unrelated live session.
    #[test]
    fn a_worker_is_banked_under_its_starter_and_kept_across_a_restart() {
        let scratch = std::env::temp_dir().join(format!("cm-started-by-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _env = StateEnv::set(scratch.join("state"));
        let coord = "491ffb04-574b-4635-bad7-74d06fa212c6";
        let worker = "622a5571-da63-47a2-945c-e5c65feccc13";
        let now = 1_791_400_000u64;
        let mut procs = parse_ps(
            "  100 claude --dangerously-skip-permissions --resume\n\
             201 claude -p You are a builder --output-format stream-json --verbose\n",
        );
        apply_tty(&mut procs, "  100 ttys003 02:00:00\n  201 ?? 05:00\n", now);
        apply_env(
            &mut procs,
            &format!(
                "  100 claude TMUX=/private/tmp/tmux-501/default,88,0 TMUX_PANE=%0\n\
                 201 claude TMUX=/private/tmp/tmux-501/default,88,0 TMUX_PANE=%0 \
                 CLAUDE_CODE_SESSION_ID={coord} CLAUDE_CODE_CHILD_SESSION=1\n"
            ),
        );
        apply_lsof(&mut procs, "p100\nfcwd\nn/w/knack\np201\nfcwd\nn/w/knack\n");
        let row = |first_ago: u64, one_shot: bool| {
            let mut r = growth_row("/w/knack", false);
            r.first_event = Some(now - first_ago);
            r.tree_mtime = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(now - 10));
            r.one_shot = one_shot;
            r
        };
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut st = State {
            procs,
            ..Default::default()
        };
        st.rows.insert(coord.into(), row(7_200, false));
        st.rows.insert(worker.into(), row(299, true));
        idx.bank_started_by(&mut st);
        assert_eq!(st.started_by(worker), Some(coord));
        assert_eq!(
            st.started_by(coord),
            None,
            "the owner's own session is nobody's worker"
        );
        let v: Value = idx.assemble(&st, &mut Vec::new());
        let rows: Vec<&Value> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["rows"].as_array().unwrap())
            .collect();
        let started =
            |sid: &str| rows.iter().find(|r| r["id"] == sid).unwrap()["startedBy"].clone();
        assert_eq!(started(worker), json!(coord));
        assert_eq!(started(coord), Value::Null);
        // #s1414: the list draws no worker, and no project that holds only workers. Hidden, each is
        // named with the hides no row stands for.
        let hidden = |st: &mut State, project: &str, keys: &[&str]| {
            let mut lone = row(299, true);
            lone.cwd = Some(project.into());
            st.rows.insert(worker.into(), lone);
            st.ignored = keys.iter().map(|k| k.to_string()).collect();
            let v = idx.assemble(st, &mut Vec::new());
            v["hiddenUnlisted"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| e["ignoreKey"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        let own = format!("s:{worker}");
        assert_eq!(
            hidden(&mut st, "/w/alone", &["p:/w/alone", &own]),
            ["p:/w/alone", own.as_str()],
            "a project of one worker, and the worker itself"
        );
        assert_eq!(
            hidden(&mut st, "/w/knack", &["p:/w/knack", &own]),
            [own.as_str()],
            "the project its starter is listed in has its own row"
        );
        st.ignored.clear();
        // The coordinator's own live worker is part of it; an unrelated live session is not.
        let links: HashMap<String, SendLink> =
            [(coord, Some(100)), (worker, Some(201)), ("other", None)]
                .into_iter()
                .map(|(s, pid)| {
                    (
                        s.to_string(),
                        SendLink {
                            pid,
                            ..Default::default()
                        },
                    )
                })
                .collect();
        let cwd_of = |_: &str| Some("/w/knack".to_string());
        let starter = |o: &str| st.started_by(o).map(str::to_string);
        assert!(!project_has_other_live(
            coord,
            Some("/w/knack"),
            &links,
            cwd_of,
            starter
        ));
        let mut busy = links.clone();
        busy.insert(
            "other".into(),
            SendLink {
                pid: Some(300),
                ..Default::default()
            },
        );
        assert!(project_has_other_live(
            coord,
            Some("/w/knack"),
            &busy,
            cwd_of,
            starter
        ));
        // A fresh monitor, the worker long gone: the edge comes back from the cache root.
        let again = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let mut st2 = again.state.lock().unwrap();
        st2.rows.insert(coord.into(), row(7_200, false));
        st2.rows.insert(worker.into(), row(299, true));
        assert_eq!(st2.started_by(worker), Some(coord), "kept across a restart");
        // A starter this index does not know leaves the worker a row of its own.
        st2.rows.remove(coord);
        assert_eq!(st2.started_by(worker), None);
    }

    /// #s53 with no sighting at all: a one-shot session started in another session's scratch
    /// (#373: knack's workers run in worktrees under their coordinator's scratchpad) is that
    /// session's worker. An INTERACTIVE session there is not — it is the owner's own.
    #[test]
    fn a_one_shot_session_in_a_session_s_scratch_is_its_worker() {
        let mut st = State::default();
        let coord = "96b453d7-0d7b-4e63-af27-4f7e0ef030eb";
        st.rows.insert(coord.into(), growth_row("/w/knack", false));
        let mut worker = growth_row("/tmp/claude-502/-w-knack/x/scratchpad/wt-1", false);
        worker.spawned_by = Some(coord.into());
        worker.one_shot = true;
        st.rows.insert("w".into(), worker);
        let mut own = growth_row("/tmp/claude-502/-w-knack/x/scratchpad/wt-2", false);
        own.spawned_by = Some(coord.into());
        st.rows.insert("own".into(), own);
        assert_eq!(st.started_by("w"), Some(coord));
        assert_eq!(st.started_by("own"), None);
    }

    /// #s1437: a search looks in the rows the list draws: a worker whose starter is known is drawn in
    /// that session's Agents pane and is none, and a session last used before the window is out.
    #[test]
    fn a_search_looks_in_the_sessions_the_list_draws() {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut st = State::default();
        let mut add = |sid: &str, ago: u64, change: &dyn Fn(&mut Row)| {
            let mut row = growth_row("/w/harbour", false);
            row.last_event = Some(now - ago);
            change(&mut row);
            st.rows.insert(sid.into(), row);
        };
        let day = 24 * 60 * 60;
        add("starter", 60, &|_| {});
        add("worker", 60, &|row| {
            row.spawned_by = Some("starter".into());
            row.one_shot = true;
        });
        add("no starter here", 60, &|row| {
            row.spawned_by = Some("elsewhere".into());
            row.one_shot = true;
        });
        add("nearly out", 14 * day - 60, &|_| {});
        add("out", 14 * day + 60, &|_| {});
        // Its file was touched today, by a sync or a copy; nobody used it.
        add("touched", 20 * day, &|row| {
            row.tree_mtime = Some(SystemTime::now())
        });
        let mut found: Vec<&str> = st.conversations().map(|(sid, _)| sid.as_str()).collect();
        found.sort_unstable();
        assert_eq!(found, ["nearly out", "no starter here", "starter"]);
    }

    /// #s653, measured on Claude Code 2.1.330 in a throwaway home: a session's own `derived-from`
    /// names a fork's parent (`via: fork`, after `mode` and `atis-latch`) and the session whose
    /// Bash started a one-shot (`via: subprocess`, its first line). With no process in sight, the
    /// fork joins its parent's family and the one-shot is filed under its starter; an interactive
    /// session started the same way stays the owner's own, and a resume (which names the session
    /// itself) changes nothing. Before, a finished Claude fork was a family of one and such a
    /// worker a row of its own. The fork and the worker are first seen as they are made, before
    /// their first prompt (the fork's head without its `derived-from` yet, the worker's with only
    /// its `derived-from`), and the scan asks their heads again once they are whole.
    #[test]
    fn a_claude_session_s_own_transcript_names_its_parent_and_its_starter() {
        struct RestoreStores([(&'static str, Option<std::ffi::OsString>); 2]);
        impl Drop for RestoreStores {
            fn drop(&mut self) {
                for (name, previous) in &self.0 {
                    match previous {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
        let scratch = std::env::temp_dir().join(format!("cm-derived-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _state_env = StateEnv::set(scratch.join("state"));
        let variables = ["CLAUDE_PROJECTS_DIR", "CLAUDE_DESKTOP_SESSIONS_DIR"];
        let _restore = RestoreStores(variables.map(|name| (name, std::env::var_os(name))));
        let cwd = scratch.join("derived-project");
        let slug = cwd.display().to_string().replace(['/', '.'], "-");
        let store = scratch.join("claude/projects");
        let dir = store.join(&slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(scratch.join("desktop")).unwrap();
        std::env::set_var("CLAUDE_PROJECTS_DIR", &store);
        std::env::set_var("CLAUDE_DESKTOP_SESSIONS_DIR", scratch.join("desktop"));

        let parent = "6a5c0f2e-1d64-4b2e-9a51-6530000000a1";
        let fork = "6a5c0f2e-1d64-4b2e-9a51-6530000000b2";
        let worker = "6a5c0f2e-1d64-4b2e-9a51-6530000000c3";
        let own = "6a5c0f2e-1d64-4b2e-9a51-6530000000d4";
        let resumed = "6a5c0f2e-1d64-4b2e-9a51-6530000000e5";
        // A fork from before 2.1.329: its head names no parent, its engine's argv did.
        let older = "6a5c0f2e-1d64-4b2e-9a51-6530000000f6";
        let derived = |sid: &str, from: &str, via: &str| {
            json!({"type":"derived-from","v":1,"sessionId":sid,
                "sessions":[{"type":"claude_code_session","id":from,"via":via}]})
        };
        let turn = |sid: &str, entry: &str, prompt: &str, at: u32| {
            [
                json!({"type":"queue-operation","operation":"enqueue","sessionId":sid,
                    "timestamp":format!("2026-11-22T03:{at:02}:00.000Z")}),
                json!({"type":"user","entrypoint":entry,"sessionId":sid,"cwd":cwd,
                    "uuid":format!("u-{sid}"),"version":"2.1.330",
                    "timestamp":format!("2026-11-22T03:{at:02}:01.000Z"),
                    "message":{"role":"user","content":prompt}}),
                json!({"type":"assistant","sessionId":sid,"cwd":cwd,"uuid":format!("a-{sid}"),
                    "parentUuid":format!("u-{sid}"),"version":"2.1.330",
                    "timestamp":format!("2026-11-22T03:{at:02}:02.000Z"),
                    "message":{"role":"assistant","model":"claude-opus-5-5",
                        "content":[{"type":"text","text":"ok"}]}}),
            ]
        };
        let write = |sid: &str, head: Vec<Value>, entry: &str, prompt: &str, at: u32| {
            let body: String = head
                .into_iter()
                .chain(turn(sid, entry, prompt, at))
                .map(|l| format!("{l}\n"))
                .collect();
            std::fs::write(dir.join(format!("{sid}.jsonl")), body).unwrap();
        };
        let lines =
            |head: Vec<Value>| -> String { head.iter().map(|l| format!("{l}\n")).collect() };
        let index = Index::new(
            scratch.join("cache"),
            scratch.join("state"),
            vec![Agent::CLAUDE],
        );
        // Caught as they are made: the fork before its `derived-from`, the worker before its prompt.
        std::fs::write(
            dir.join(format!("{fork}.jsonl")),
            lines(vec![
                json!({"type":"mode","mode":"normal","sessionId":fork}),
                json!({"type":"atis-latch","sessionId":fork}),
            ]),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("{older}.jsonl")),
            lines(vec![
                json!({"type":"mode","mode":"normal","sessionId":older}),
            ]),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("{worker}.jsonl")),
            lines(vec![
                json!({"type":"derived-from","v":1,"sessionId":worker,
                "sessions":[{"type":"claude_code_session","id":parent,"via":"subprocess",
                    "started":worker}]}),
                json!({"type":"queue-operation","operation":"enqueue","sessionId":worker,
                    "timestamp":"2026-11-22T03:09:59.000Z"}),
            ]),
        )
        .unwrap();
        // A client that wrote no entrypoint on its prompt: an interactive launch, settled at once.
        let keyless = "6a5c0f2e-1d64-4b2e-9a51-653000000107";
        std::fs::write(
            dir.join(format!("{keyless}.jsonl")),
            lines(vec![
                json!({"type":"user","sessionId":keyless,"cwd":cwd,"uuid":"u-k",
                    "timestamp":"2026-11-22T03:30:01.000Z",
                    "message":{"role":"user","content":"An older client"}}),
                json!({"type":"assistant","sessionId":keyless,"cwd":cwd,"uuid":"a-k",
                    "parentUuid":"u-k","timestamp":"2026-11-22T03:30:02.000Z",
                    "message":{"role":"assistant","model":"claude-opus-5-5",
                        "content":[{"type":"text","text":"ok"}]}}),
            ]),
        )
        .unwrap();
        let _ = index.sessions_json(|_| {});
        {
            let mut st = index.state.lock().unwrap();
            let (f, w) = (&st.rows[fork], &st.rows[worker]);
            assert!(
                !f.fork_probed && !f.start_probed,
                "a head with no prompt is asked again"
            );
            assert!(
                !w.start_probed && !w.one_shot,
                "nor is the worker taken for interactive"
            );
            assert!(
                w.first_event.is_some(),
                "its start is read while it settles"
            );
            let k = &st.rows[keyless];
            assert!(
                k.start_probed && !k.one_shot && k.first_event.is_some(),
                "a prompt without the key settles as interactive, with its start"
            );
            // As `note_forks_from_argv` does while the older fork's engine runs.
            st.rows.get_mut(older).unwrap().fork_from = Some(parent.to_string());
            // Past the scan floor, as two seconds later.
            st.scanned_at = None;
        }
        write(parent, vec![], "cli", "Plan the release", 0);
        write(
            fork,
            vec![
                json!({"type":"mode","mode":"normal","sessionId":fork}),
                json!({"type":"atis-latch","sessionId":fork}),
                derived(fork, parent, "fork"),
            ],
            "cli",
            "Try the other way",
            5,
        );
        write(
            worker,
            vec![json!({"type":"derived-from","v":1,"sessionId":worker,
                "sessions":[{"type":"claude_code_session","id":parent,"via":"subprocess",
                    "started":worker}]})],
            "sdk-cli",
            "Review the diff",
            10,
        );
        write(
            own,
            vec![derived(own, parent, "subprocess")],
            "cli",
            "My own session",
            15,
        );
        write(
            resumed,
            vec![derived(resumed, resumed, "resume")],
            "cli",
            "Carry on",
            20,
        );
        write(
            older,
            vec![json!({"type":"mode","mode":"normal","sessionId":older})],
            "cli",
            "An older fork",
            25,
        );

        let listed: Value = serde_json::from_str(&index.sessions_json(|_| {})).unwrap();
        let mut rows = Vec::new();
        fn walk(v: &Value, out: &mut Vec<Value>) {
            match v {
                Value::Object(o) => {
                    if o.get("id").is_some() && o.get("family").is_some() {
                        out.push(v.clone());
                    }
                    o.values().for_each(|c| walk(c, out));
                }
                Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
                _ => {}
            }
        }
        walk(&listed, &mut rows);
        let row = |sid: &str| {
            rows.iter()
                .find(|r| r["id"] == sid)
                .unwrap_or_else(|| panic!("{sid} is listed: {rows:?}"))
                .clone()
        };
        assert_eq!(
            row(fork)["family"],
            parent,
            "the fork is in its parent's family"
        );
        assert_eq!(row(fork)["isFork"], true);
        assert_eq!(row(parent)["family"], parent);
        assert_eq!(
            row(worker)["startedBy"],
            parent,
            "the one-shot is its starter's"
        );
        assert_eq!(row(worker)["brief"], "Review the diff");
        for sid in [parent, fork, worker, keyless] {
            assert!(
                row(sid)["startTs"].is_u64(),
                "{sid} has its start: {rows:?}"
            );
        }
        assert_eq!(row(worker)["family"], worker, "a worker is no fork");
        assert!(
            row(own).get("startedBy").is_none(),
            "an interactive session started from an agent's Bash is the owner's own"
        );
        assert_eq!(
            row(resumed)["family"],
            resumed,
            "a resume names the session itself"
        );
        assert_eq!(
            row(older)["family"],
            parent,
            "the argv's edge stands where the head names no parent"
        );
        assert!(row(resumed).get("startedBy").is_none());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s854: a BRANCH joins its parent's family, as a fork does. Client 2.1.337's `/branch`
    /// opens a session with copies of its parent's records, each keeping the parent's record
    /// whole with the `sessionId` rewritten and `forkedFrom` added, and writes its own
    /// `derived-from` only after them — past the 64 KB head on the one branch session measured,
    /// whose earliest sits at byte 414,060 — so `forkedFrom` on an early copy is the
    /// only name of the parent in reach. This fixture therefore carries no `derived-from` at all.
    ///
    /// The byte-level case is held by `a_branch_names_its_parent_through_forked_from` in the
    /// adapter. What this holds is the monitor's own wiring, which needed NO change: the scan
    /// already asks the adapter for a fork origin, so the family follows. Before, such a session
    /// was a family of one.
    #[test]
    fn a_claude_branch_joins_its_parents_family() {
        struct RestoreStores([(&'static str, Option<std::ffi::OsString>); 2]);
        impl Drop for RestoreStores {
            fn drop(&mut self) {
                for (name, previous) in &self.0 {
                    match previous {
                        Some(value) => std::env::set_var(name, value),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }
        let scratch = std::env::temp_dir().join(format!("cm-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let _state_env = StateEnv::set(scratch.join("state"));
        let variables = ["CLAUDE_PROJECTS_DIR", "CLAUDE_DESKTOP_SESSIONS_DIR"];
        let _restore = RestoreStores(variables.map(|name| (name, std::env::var_os(name))));
        let cwd = scratch.join("branch-project");
        let slug = cwd.display().to_string().replace(['/', '.'], "-");
        let store = scratch.join("claude/projects");
        let dir = store.join(&slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(scratch.join("desktop")).unwrap();
        std::env::set_var("CLAUDE_PROJECTS_DIR", &store);
        std::env::set_var("CLAUDE_DESKTOP_SESSIONS_DIR", scratch.join("desktop"));

        let parent = "7b6d1f3e-2e75-4c3f-ab62-7640000000a1";
        let branch = "7b6d1f3e-2e75-4c3f-ab62-7640000000b2";
        let turn = |sid: &str, prompt: &str, at: u32| {
            [
                json!({"type":"user","entrypoint":"cli","sessionId":sid,"cwd":cwd,
                    "uuid":format!("u-{sid}"),"version":"2.1.337",
                    "timestamp":format!("2026-12-05T04:{at:02}:01.000Z"),
                    "message":{"role":"user","content":prompt}}),
                json!({"type":"assistant","sessionId":sid,"cwd":cwd,"uuid":format!("a-{sid}"),
                    "parentUuid":format!("u-{sid}"),"version":"2.1.337",
                    "timestamp":format!("2026-12-05T04:{at:02}:02.000Z"),
                    "message":{"role":"assistant","model":"claude-opus-5-5",
                        "content":[{"type":"text","text":"ok"}]}}),
            ]
        };
        let write = |sid: &str, head: Vec<Value>, prompt: &str, at: u32| {
            let body: String = head
                .into_iter()
                .chain(turn(sid, prompt, at))
                .map(|l| format!("{l}\n"))
                .collect();
            std::fs::write(dir.join(format!("{sid}.jsonl")), body).unwrap();
        };
        let index = Index::new(
            scratch.join("cache"),
            scratch.join("state"),
            vec![Agent::CLAUDE],
        );
        write(parent, vec![], "Plan the release", 0);
        // The four head records measured ahead of the copies, then one copy: the parent's own
        // record, its version kept and its id rewritten, with `forkedFrom` naming the parent and
        // the message it came from.
        write(
            branch,
            vec![
                json!({"type":"history-suppression","sessionId":branch}),
                json!({"type":"session-owner","sessionId":branch}),
                json!({"type":"api-request-route","sessionId":branch}),
                json!({"type":"api-request-route","sessionId":branch}),
                json!({"type":"user","sessionId":branch,"cwd":cwd,"uuid":"u-copied",
                    "version":"2.1.336","timestamp":"2026-12-05T03:59:00.000Z",
                    "forkedFrom":{"sessionId":parent,"messageUuid":"u-copied"},
                    "message":{"role":"user","content":"Plan the release"}}),
            ],
            "Try the other way",
            5,
        );
        let listed: Value = serde_json::from_str(&index.sessions_json(|_| {})).unwrap();
        let mut rows = Vec::new();
        fn walk(v: &Value, out: &mut Vec<Value>) {
            match v {
                Value::Object(o) => {
                    if o.get("id").is_some() && o.get("family").is_some() {
                        out.push(v.clone());
                    }
                    o.values().for_each(|c| walk(c, out));
                }
                Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
                _ => {}
            }
        }
        walk(&listed, &mut rows);
        let row = |sid: &str| {
            rows.iter()
                .find(|r| r["id"] == sid)
                .unwrap_or_else(|| panic!("{sid} is listed: {rows:?}"))
                .clone()
        };
        assert_eq!(
            row(branch)["family"],
            parent,
            "the branch is in its parent's family"
        );
        assert_eq!(
            row(branch)["isFork"],
            true,
            "and is grouped as a fork is, by the one family rule"
        );
        assert_eq!(row(parent)["family"], parent);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// #s653 (#s652's correction note): a resume with no prompt after it leaves the client's
    /// ledger, `derived-from` and the data-flow records, as the transcript's newest lines. None of
    /// them carries a timestamp, so the content clock stays where the conversation left it: the
    /// resume is no activity and no growth.
    #[test]
    fn a_resume_that_writes_only_the_ledger_is_no_activity() {
        let dir = std::env::temp_dir().join(format!("cm-ledger-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("r.jsonl");
        let conversation = concat!(
            r#"{"type":"user","sessionId":"r","timestamp":"2026-11-22T03:00:01.000Z","message":{"role":"user","content":"hi"}}"#,
            "\n",
            r#"{"type":"assistant","sessionId":"r","timestamp":"2026-11-22T03:00:02.000Z","message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}}"#,
            "\n",
        );
        std::fs::write(&p, conversation).unwrap();
        let before = last_event_ts(&p, Agent::CLAUDE);
        assert!(before.is_some());
        let ledger = concat!(
            r#"{"type":"derived-from","v":1,"sessionId":"r","sessions":[{"type":"claude_code_session","id":"r","via":"resume"}]}"#,
            "\n",
            r#"{"type":"data-flow-incomplete","v":1,"sessionId":"r","codes":[3]}"#,
            "\n",
            r#"{"type":"data-flow-records","v":1,"sessionId":"r","records":[{"response_id":"x"}]}"#,
            "\n",
        );
        std::fs::write(&p, format!("{conversation}{ledger}")).unwrap();
        assert_eq!(
            last_event_ts(&p, Agent::CLAUDE),
            before,
            "the ledger moves no clock"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s1101: a `call-started` (client 2.1.349) is a call starting, and while it runs it can be
    /// the transcript's newest line: its timestamp is activity, at the session's head and at its
    /// tail, so the clock moves and the session grows when a call starts.
    #[test]
    fn a_started_call_is_activity() {
        let dir = std::env::temp_dir().join(format!("cm-call-started-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("c.jsonl");
        let prompt = concat!(
            r#"{"type":"user","sessionId":"c","timestamp":"2026-12-17T01:00:00.000Z","message":{"role":"user","content":"build it"}}"#,
            "\n",
        );
        std::fs::write(&p, prompt).unwrap();
        let before = last_event_ts(&p, Agent::CLAUDE).expect("the prompt's time");
        let started = concat!(
            r#"{"type":"call-started","sessionId":"c","timestamp":"2026-12-17T01:00:07.000Z","toolUseId":"toolu_c","name":"Bash","input":{"command":"cargo build"},"promptUuid":"u1","lastRowUuid":"u1"}"#,
            "\n",
        );
        std::fs::write(&p, format!("{prompt}{started}")).unwrap();
        assert_eq!(
            last_event_ts(&p, Agent::CLAUDE),
            Some(before + 7),
            "the call's start moves the clock"
        );
        std::fs::write(&p, started).unwrap();
        assert_eq!(
            first_event_within(&p, Agent::CLAUDE, 64 * 1024),
            Some(before + 7),
            "and dates a head"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn head_one_shot(path: &Path) -> Option<String> {
        match head_entry(path) {
            HeadEntry::OneShot(brief) => Some(brief),
            _ => None,
        }
    }

    /// #s53: a one-shot session's head names it and its brief (the first line of its first
    /// prompt, a string or text parts); an interactive session has no brief at all.
    #[test]
    fn a_one_shot_head_gives_its_brief() {
        let dir = std::env::temp_dir().join(format!("cm-brief-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let queued = r#"{"type":"queue-operation","operation":"enqueue","sessionId":"x","timestamp":"2026-10-08T10:00:00Z"}"#;
        let worker = file(
            "w.jsonl",
            &format!(
                "{queued}\n{}\n",
                r#"{"type":"user","entrypoint":"sdk-cli","message":{"role":"user","content":"\n  You are a builder on B74.\nRead the rules first."},"timestamp":"2026-10-08T10:00:01Z"}"#
            ),
        );
        assert_eq!(
            head_one_shot(&worker).as_deref(),
            Some("You are a builder on B74.")
        );
        let parts = file(
            "p.jsonl",
            r#"{"type":"user","entrypoint":"sdk-cli","message":{"role":"user","content":[{"type":"text","text":"review B71"}]},"timestamp":"2026-10-08T10:00:01Z"}"#,
        );
        assert_eq!(head_one_shot(&parts).as_deref(), Some("review B71"));
        let spaced = file(
            "s.jsonl",
            r#"{"type": "user", "entrypoint": "sdk-cli", "message": {"role": "user", "content": "spaced out"}}"#,
        );
        assert_eq!(
            head_one_shot(&spaced).as_deref(),
            Some("spaced out"),
            "the record, not its spelling"
        );
        let own = file(
            "o.jsonl",
            r#"{"type":"user","entrypoint":"cli","message":{"role":"user","content":"hi"},"timestamp":"2026-10-08T10:00:01Z"}"#,
        );
        assert_eq!(head_one_shot(&own), None);
        assert!(matches!(head_entry(&own), HeadEntry::Interactive));
        // #s653: a head with no prompt yet says nothing either way, so the scan asks again.
        let early = file(
            "e.jsonl",
            r#"{"type":"derived-from","v":1,"sessionId":"e","sessions":[{"type":"claude_code_session","id":"p","via":"subprocess","started":"e"}]}"#,
        );
        assert!(matches!(head_entry(&early), HeadEntry::Unseen));
        // A first prompt without the key is an interactive launch, whatever a later record says.
        let older = file(
            "k.jsonl",
            &format!(
                "{}\n{}\n",
                r#"{"type":"user","sessionId":"k","message":{"role":"user","content":"hi"},"timestamp":"2026-10-08T10:00:01Z"}"#,
                r#"{"type":"user","entrypoint":"sdk-cli","sessionId":"k","message":{"role":"user","content":"again"},"timestamp":"2026-10-08T10:00:09Z"}"#
            ),
        );
        assert!(matches!(head_entry(&older), HeadEntry::Interactive));
        // Nor does a record before the prompt that carries the key: only the prompt's counts.
        let before = file(
            "b.jsonl",
            r#"{"type":"attachment","entrypoint":"sdk-cli","sessionId":"b","timestamp":"2026-10-08T10:00:00Z"}"#,
        );
        assert!(matches!(head_entry(&before), HeadEntry::Unseen));
    }

    /// #s59, measured on hong-devserver: a Claude session and a Codex session in one repo, the
    /// Claude client in one tmux pane and Codex in another, neither naming its session in argv. Each
    /// session links to its OWN agent's process — confirmed, since it is the only one of its agent in
    /// the directory — so the Claude session is writable in its pane. Before, the Codex process
    /// (the lower pid) won the Claude session, unconfirmed, with no pane to write to.
    #[test]
    fn each_session_links_to_its_own_agents_process() {
        let mut procs = parse_ps(
            "  51668 claude --dangerously-skip-permissions --resume\n  9807 codex resume --yolo\n",
        );
        apply_tty(&mut procs, "  51668 ttys005\n  9807 ttys007\n", 0);
        apply_env(
            &mut procs,
            "  51668 claude TMUX=/private/tmp/tmux-502/agent-metrics-0b78ae,76226,0 TMUX_PANE=%0\n\
             9807 codex TMUX=/private/tmp/tmux-502/agent-metrics-0b78ae,76226,0 TMUX_PANE=%2\n",
        );
        in_tmux(&mut procs);
        apply_lsof(
            &mut procs,
            "p51668\nfcwd\nn/Users/x/code/agent-metrics\np9807\nfcwd\nn/Users/x/code/agent-metrics\n",
        );
        let cwd = Some("/Users/x/code/agent-metrics");
        let claude = link(
            &procs,
            "d755c274-ca98-4e2f-be95-435c76353e7b",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("the Claude session links");
        assert_eq!(claude.pid, 51668, "to the claude process, never codex");
        assert!(
            claude.confirmed,
            "the only Claude process in the directory: confirmed"
        );
        assert_eq!(claude.terminal.target(), Some("%0"));
        let codex = link(
            &procs,
            "019c0000-0000-7000-8000-000000000000",
            Agent::CODEX,
            Path::new("/r.jsonl"),
            cwd,
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("the Codex session links");
        assert_eq!((codex.pid, codex.confirmed), (9807, true));
        assert_eq!(codex.terminal.target(), Some("%2"));
    }

    /// #s311: the owners map reads each process once, and must say exactly what asking every
    /// process about every session said: an exact id, a prefix only when one session has it,
    /// an open transcript under any spelling of its path, and nothing a non-agent names.
    #[test]
    fn explicit_owners_read_once_agree_with_asking_every_session() {
        let one = "11111111-2222-4333-8444-555555555555";
        let twin_a = "abcdef01-2222-4333-8444-000000000001";
        let twin_b = "abcdef01-2222-4333-8444-000000000002";
        let held = "99999999-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!(
            "701 claude --resume {one}\n\
             702 claude attach 11111111\n\
             703 claude attach abcdef01\n\
             704 claude --session-id 00000000-0000-4000-8000-000000000000\n\
             705 codex\n\
             706 claude\n\
             707 vim {one}\n\
             708 claude --resume {held}\n"
        ));
        // #s258: a verified record names the session the process runs now, over its argv.
        procs[7].native_session = Identity::Verified(one.into());
        apply_lsof(
            &mut procs,
            "p705\nfcwd\nn/w/harbor\nf12\nn/x//proj/./held.jsonl\np706\nfcwd\nn/w/harbor\nf9\nn/x/proj/other.jsonl\n",
        );
        let mut rows = HashMap::new();
        for (sid, path) in [
            (one, "/x/proj/one.jsonl"),
            (twin_a, "/x/proj/a.jsonl"),
            (twin_b, "/x/proj/b.jsonl"),
            (held, "/x/proj/held.jsonl"),
        ] {
            let mut row = growth_row("/w/harbor", false);
            row.path = PathBuf::from(path);
            rows.insert(sid.to_string(), row);
        }
        let known: Vec<&str> = rows.keys().map(String::as_str).collect();
        let prefix_unique = |pf: &str| known.iter().filter(|s| s.starts_with(pf)).count() == 1;
        let mut asked: HashMap<u32, HashSet<String>> = HashMap::new();
        for p in procs.iter().filter(|p| is_agent_exe(&p.exe_base, &p.argv)) {
            for (sid, row) in &rows {
                if process_names_session(p, sid, &prefix_unique)
                    || (holds_transcript(p, &row.path) && p.native_session.permits(sid))
                {
                    asked.entry(p.pid).or_default().insert(sid.clone());
                }
            }
        }
        let owners = explicit_process_owners(&procs, &rows);
        assert_eq!(owners, asked);
        let of = |pid: u32| owners.get(&pid).map(|s| s.len()).unwrap_or(0);
        assert!(owners[&701].contains(one) && owners[&702].contains(one));
        assert_eq!(of(703), 0, "a prefix two sessions share names neither");
        assert_eq!(of(704), 0, "an id no session has names nothing");
        assert!(
            owners[&705].contains(held),
            "a held transcript, however its path is spelled"
        );
        assert_eq!(of(706), 0);
        assert_eq!(of(707), 0, "only an agent process owns a session");
        assert_eq!(
            owners.get(&708),
            Some(&HashSet::from([one.to_string()])),
            "a verified record outranks a stale --resume"
        );
    }

    /// The scan's process-matching cost, as #s311 measured it: 800 processes of which 60 are
    /// agents, no records (an older client's path), the median of 15 passes of `prove_by_growth`
    /// and `assemble` at 300, 1,000 and 4,000 sessions. Run with `cargo test --release -p
    /// claude-monitor --lib scan_cost -- --ignored --nocapture`; it prints, and asserts nothing.
    #[test]
    #[ignore]
    fn scan_cost_with_many_sessions_and_processes() {
        let scratch = std::env::temp_dir().join(format!("cm-scan-cost-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let sid = |i: usize| format!("{i:08x}-2222-4333-8444-555555555555");
        let mut ps = String::new();
        let mut lsof = String::new();
        let mut env = String::new();
        for pid in 1000..1800 {
            let agent = pid % 800 < 60;
            if !agent {
                ps.push_str(&format!("{pid} /bin/zsh -l\n"));
                continue;
            }
            // A third name their session in argv, the rest are plain launches.
            if pid % 3 == 0 {
                ps.push_str(&format!("{pid} claude --resume {}\n", sid(pid % 300)));
            } else {
                ps.push_str(&format!("{pid} claude\n"));
            }
            lsof.push_str(&format!("p{pid}\nfcwd\nn/w/p{}\n", pid % 40));
            env.push_str(&format!(
                "{pid} claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%{pid}\n"
            ));
        }
        for sessions in [300, 1000, 4000] {
            let mut procs = parse_ps(&ps);
            apply_lsof(&mut procs, &lsof);
            apply_env(&mut procs, &env);
            in_tmux(&mut procs);
            let mut st = State {
                procs,
                ..State::default()
            };
            for i in 0..sessions {
                let mut row = growth_row(&format!("/w/p{}", i % 100), false);
                row.path = PathBuf::from(format!("/x/{}.jsonl", sid(i)));
                row.tree_mtime = Some(SystemTime::now() - Duration::from_secs(86_400 + i as u64));
                st.rows.insert(sid(i), row);
            }
            let mut times = Vec::new();
            for _ in 0..15 {
                let t = Instant::now();
                idx.prove_by_growth(&mut st);
                let mut facts = Vec::new();
                idx.assemble(&st, &mut facts);
                times.push(t.elapsed());
                st.send_links = facts
                    .iter()
                    .map(|f| {
                        (
                            f.sid.clone(),
                            SendLink {
                                pid: f.pid,
                                pane: f.pane.clone(),
                                confirmed: f.confirmed,
                                named: f.named,
                            },
                        )
                    })
                    .collect();
            }
            times.sort();
            eprintln!("scan cost: {sessions} sessions, median {:?}", times[7]);
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The review of #s258: an agent in a herdr pane starts an interactive `claude` from its Bash
    /// through a pty wrapper. The child inherits the pane's `HERDR_PANE_ID` and socket, its record
    /// names its own session, and herdr's record of the pane names the child too, so the check
    /// before typing cannot tell them apart and the text would reach the outer agent's input.
    /// Neither session is sent to through that pane, in the same directory or another one.
    #[test]
    fn a_herdr_pane_shared_with_a_child_agent_takes_no_send() {
        let scratch = std::env::temp_dir().join(format!("cm-shared-pane-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let outer = "11111111-2222-4333-8444-555555555555";
        let child = "22222222-2222-4333-8444-555555555555";
        for child_cwd in ["/w/harbor", "/w/elsewhere"] {
            let mut procs = parse_ps("700 claude\n900 claude\n");
            apply_lsof(
                &mut procs,
                &format!("p700\nfcwd\nn/w/harbor\np900\nfcwd\nn{child_cwd}\n"),
            );
            apply_env(
                &mut procs,
                "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
                 900 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
            );
            apply_nesting(
                &mut procs,
                "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n800 700 script\n900 800 claude\n",
            );
            assert!(!procs[0].under_agent && procs[1].under_agent);
            procs[0].native_session = Identity::Verified(outer.into());
            procs[1].native_session = Identity::Verified(child.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(outer.into(), growth_row("/w/harbor", false));
            st.rows.insert(child.into(), growth_row(child_cwd, false));
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            for (sid, pid) in [(outer, 700), (child, 900)] {
                assert_eq!(st.send_links[sid].pid, Some(pid));
                assert!(
                    st.send_links[sid].confirmed,
                    "each record names its own session"
                );
                assert_eq!(
                    pane_send_target(&st, sid),
                    Err(SendRefusal::PaneShared),
                    "{sid} with the child in {child_cwd}"
                );
                assert!(registry_row(&snapshot, sid).get("injectable").is_none());
            }
            // The child gone, the pane is the outer agent's alone again.
            st.procs.retain(|p| p.pid != 900);
            st.send_links.remove(child);
            assert!(matches!(
                pane_send_target(&st, outer),
                Ok((700, PaneAddr::Herdr { .. }))
            ));
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The review of #s258: a `codex exec` (or a Codex MCP server) the outer `claude`'s Bash starts
    /// inherits the herdr pane, but herdr's hook is Claude's alone, so it never rewrites herdr's
    /// record of the pane: the outer session keeps its send and its compose box while it runs.
    #[test]
    fn a_codex_child_in_a_herdr_pane_leaves_the_outer_send() {
        let scratch = std::env::temp_dir().join(format!("cm-codex-child-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let outer = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n900 codex exec --json fix-it\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(
            &mut procs,
            "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
             900 codex HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n800 700 zsh\n900 800 codex\n",
        );
        assert!(!procs[0].under_agent && procs[1].under_agent);
        assert_eq!(procs[1].tty, None, "a Bash tool's child has no terminal");
        procs[0].native_session = Identity::Verified(outer.into());
        let mut st = State {
            procs,
            ..State::default()
        };
        st.rows.insert(outer.into(), growth_row("/w/harbor", false));
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        st.send_links = send_links_of(&facts);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert!(matches!(
            pane_send_target(&st, outer),
            Ok((700, PaneAddr::Herdr { .. }))
        ));
        assert_eq!(registry_row(&snapshot, outer)["injectable"], true);
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// #s332: a coordinator `claude` in a herdr pane whose Bash starts `claude -p` workers (#s53).
    /// A worker is a Claude process, so the `serves` leg would count it although it runs below the
    /// coordinator; it is passed over as a one-shot, which reads no pane, and the coordinator keeps
    /// its send and its compose box while the workers run.
    #[test]
    fn a_claude_one_shot_worker_in_a_herdr_pane_leaves_the_coordinator_its_send() {
        let scratch =
            std::env::temp_dir().join(format!("cm-oneshot-worker-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let outer = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n900 claude -p fix-it\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(
            &mut procs,
            "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
             900 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n800 700 zsh\n900 800 claude\n",
        );
        assert!(!procs[0].under_agent && procs[1].under_agent);
        assert!(one_shot(&procs[1]) && serves(&procs[1], Agent::CLAUDE));
        procs[0].native_session = Identity::Verified(outer.into());
        let mut st = State {
            procs,
            ..State::default()
        };
        st.rows.insert(outer.into(), growth_row("/w/harbor", false));
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        st.send_links = send_links_of(&facts);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert!(matches!(
            pane_send_target(&st, outer),
            Ok((700, PaneAddr::Herdr { .. }))
        ));
        assert_eq!(registry_row(&snapshot, outer)["injectable"], true);
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The review of #s258: the `under_agent` half of `pane_shared` on its own. An outer
    /// one-shot `claude -p` in a herdr pane starts an interactive `claude` through a pty wrapper; a
    /// one-shot reads no pane and so is no sibling, so only the child's running below another agent
    /// refuses its session, whose pane input reaches the outer agent's terminal.
    #[test]
    fn a_claude_below_a_one_shot_in_a_herdr_pane_takes_no_send() {
        let scratch = std::env::temp_dir().join(format!("cm-under-oneshot-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let child = "22222222-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude -p fix-it\n900 claude\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(
            &mut procs,
            "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
             900 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n800 700 script\n900 800 claude\n",
        );
        assert!(one_shot(&procs[0]));
        assert!(!procs[0].under_agent && procs[1].under_agent);
        procs[1].native_session = Identity::Verified(child.into());
        let mut st = State {
            procs,
            ..State::default()
        };
        st.rows.insert(child.into(), growth_row("/w/harbor", false));
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        st.send_links = send_links_of(&facts);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(st.send_links[child].pid, Some(900));
        assert!(st.send_links[child].confirmed);
        assert_eq!(pane_send_target(&st, child), Err(SendRefusal::PaneShared));
        assert!(registry_row(&snapshot, child).get("injectable").is_none());
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// #s318: an agent in a TMUX pane starts an interactive `claude` (or `codex`) from its Bash
    /// through a pty wrapper, in another directory. The child inherits `TMUX_PANE` and, the lone
    /// agent process of its directory, is linked to its session, confirmed; but the pane's input
    /// goes to its starter, and tmux has no check before typing, so the child's session takes no
    /// send. The starter keeps its own: tmux keeps no record of the pane a child could rewrite.
    #[test]
    fn a_tmux_child_agent_in_another_directory_takes_no_send() {
        for child_agent in [Agent::CLAUDE, Agent::CODEX] {
            let exe = if child_agent == Agent::CLAUDE {
                "claude"
            } else {
                "codex"
            };
            let scratch =
                std::env::temp_dir().join(format!("cm-tmux-child-{exe}-{}", std::process::id()));
            std::fs::create_dir_all(&scratch).unwrap();
            let _env = StateEnv::set(scratch.join("state"));
            let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
            let outer = "11111111-2222-4333-8444-555555555555";
            let child = "22222222-2222-4333-8444-555555555555";
            let mut procs = parse_ps(&format!("700 claude\n900 {exe}\n"));
            apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/skua\n");
            apply_env(
                &mut procs,
                &format!(
                    "700 claude TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3\n\
                     900 {exe} TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3\n"
                ),
            );
            assert!(
                needs_parent_chain(&procs),
                "a tmux marker asks for the parents"
            );
            apply_nesting(
                &mut procs,
                &format!(
                    "1 0 launchd\n50 1 tmux\n61 50 zsh\n700 61 claude\n750 700 zsh\n\
                     800 750 script\n900 800 {exe}\n"
                ),
            );
            assert!(!procs[0].under_agent && procs[1].under_agent, "{exe}");
            let mut st = State {
                procs,
                ..State::default()
            };
            // Each the newest of its directory, so the directory rule pairs each lone process.
            let mut row = growth_row("/w/harbor", false);
            row.tree_mtime = Some(SystemTime::now());
            st.rows.insert(outer.into(), row);
            let mut row = growth_row("/w/skua", false);
            row.agent = child_agent;
            row.tree_mtime = Some(SystemTime::now());
            st.rows.insert(child.into(), row);
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            assert_eq!(st.send_links[child].pid, Some(900), "{exe}");
            assert!(st.send_links[child].confirmed, "{exe}");
            assert_eq!(registry_row(&snapshot, child)["target"], "%3", "{exe}");
            assert_eq!(
                pane_send_target(&st, child),
                Err(SendRefusal::PaneShared),
                "{exe}"
            );
            assert!(
                registry_row(&snapshot, child).get("injectable").is_none(),
                "{exe}"
            );
            assert!(
                matches!(
                    pane_send_target(&st, outer),
                    Ok((700, PaneAddr::Tmux { .. }))
                ),
                "{exe}"
            );
            assert_eq!(registry_row(&snapshot, outer)["injectable"], true, "{exe}");
            std::fs::remove_dir_all(scratch).unwrap();
        }
        // The walk stops at the pane's multiplexer, here known by the pid `TMUX` names alone: an
        // agent that started the tmux server itself (one run in the foreground) is above the
        // pane, not between it and the agent in it.
        let mut procs = parse_ps("600 claude\n700 claude\n");
        apply_env(
            &mut procs,
            "700 claude TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%1\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n600 1 claude\n50 600 tmux-next\n61 50 zsh\n700 61 claude\n",
        );
        assert!(!procs[1].under_agent);
        assert_eq!(procs[1].inner_mux, Some(Mux::Tmux));
    }

    /// #s333: a `claude` in a tmux pane is suspended with Ctrl-Z and the pane's shell runs another
    /// agent in the foreground — a `codex` in the same directory, or a `claude` in another. The
    /// one-live-session rule counts neither (another agent; another directory), and tmux has no
    /// check before typing, so the suspended session's send would type into the foreground agent.
    /// An agent below no other in the same pane counts as its sibling, and the session takes none.
    #[test]
    fn a_tmux_pane_with_a_suspended_session_and_a_foreground_agent_takes_no_send() {
        for (n, (exe, dir)) in [
            ("codex", "/w/harbor"),
            ("claude", "/w/skua"),
            ("claude -p fix-it", "/w/skua"),
        ]
        .into_iter()
        .enumerate()
        {
            let scratch =
                std::env::temp_dir().join(format!("cm-tmux-suspended-{n}-{}", std::process::id()));
            std::fs::create_dir_all(&scratch).unwrap();
            let _env = StateEnv::set(scratch.join("state"));
            let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
            let s1 = "11111111-2222-4333-8444-555555555555";
            let mut procs = parse_ps(&format!("700 claude\n900 {exe}\n"));
            apply_lsof(
                &mut procs,
                &format!("p700\nfcwd\nn/w/harbor\np900\nfcwd\nn{dir}\n"),
            );
            let pane = "TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3";
            apply_env(
                &mut procs,
                &format!("700 claude {pane}\n900 {exe} {pane}\n"),
            );
            apply_nesting(
                &mut procs,
                &format!("1 0 launchd\n50 1 tmux\n61 50 zsh\n700 61 claude\n900 61 {exe}\n"),
            );
            let mut st = State {
                procs,
                ..State::default()
            };
            let mut row = growth_row("/w/harbor", false);
            row.tree_mtime = Some(SystemTime::now());
            st.rows.insert(s1.into(), row);
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            assert_eq!(st.send_links[s1].pid, Some(700), "{exe}");
            assert!(st.send_links[s1].confirmed, "{exe}");
            assert_eq!(registry_row(&snapshot, s1)["target"], "%3", "{exe}");
            assert_eq!(
                pane_send_target(&st, s1),
                Err(SendRefusal::PaneShared),
                "{exe}"
            );
            assert!(
                registry_row(&snapshot, s1).get("injectable").is_none(),
                "{exe}"
            );
            // The foreground agent gone, the pane is the session's alone again.
            st.procs.retain(|p| p.pid != 900);
            assert!(
                matches!(pane_send_target(&st, s1), Ok((700, PaneAddr::Tmux { .. }))),
                "{exe}"
            );
            std::fs::remove_dir_all(scratch).unwrap();
        }
        // The same pane id on another tmux server is another pane: no sibling.
        let mut procs = parse_ps("700 claude\n900 codex\n");
        apply_env(
            &mut procs,
            "700 claude TMUX=/fixture/harbor.sock,50,0 TMUX_PANE=%0\n\
             900 codex TMUX=/fixture/skua.sock,51,0 TMUX_PANE=%0\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n50 1 tmux\n61 50 zsh\n700 61 claude\n51 1 tmux\n62 51 zsh\n\
             900 62 codex\n",
        );
        let addr = Terminal::of(&procs[0]).pane_addr().unwrap();
        assert!(!pane_shared(&procs, 700, &addr));
    }

    /// #s577: every lasting reason a session takes no message has words on the page, which says
    /// it by the row's `sendBlock` (`control-store.js`), so a new refusal cannot reach the page as a
    /// word it does not know.
    #[test]
    fn every_send_block_has_words_on_the_page() {
        let page = include_str!("codex-ui/control-store.js");
        use SendRefusal::*;
        let all = [
            NoSuchSession,
            SessionIsLive,
            ProjectHasActiveSession,
            UnsupportedAgent,
            SessionNotLive,
            UnprovenLink,
            NotInTmux,
            NoConsent,
            HerdrClaudeOnly,
            PaneShared,
            PaneNotForeground,
            PaneOtherTerminal,
            ContinuedElsewhere,
            PaneParked,
        ];
        let codes: Vec<_> = all.iter().filter_map(|r| r.block_code()).collect();
        assert_eq!(codes.len(), 10, "{codes:?}");
        for code in codes {
            assert!(
                page.contains(&format!("\"{code}\": \"")),
                "no words for {code}"
            );
        }
        assert_eq!(
            NoConsent.block_code(),
            None,
            "a grant still to give is asked for, not a reason"
        );
    }

    /// #s334: a tmux marker names a pane only when tmux is the nearest multiplexer up the chain.
    /// Claude Code's background shape: the attach client sits in pane %3, while the session's
    /// engine (`--bg-pty-host`) runs under `claude daemon run`, which inherits the client's
    /// `TMUX_PANE`; a `claude` the session's Bash starts through `script` in another directory
    /// carries it too, with only helpers between it and launchd, so `under_agent` cannot refuse
    /// it (#s318) and the marker must not be believed: no send, which would type into the client's
    /// pane. The client keeps its pane. A marker inherited outside tmux (an editor's terminal
    /// launched from a pane) and one whose chain could not be read (an empty table) name no pane.
    #[test]
    fn a_tmux_marker_names_a_pane_only_with_tmux_nearest() {
        let scratch = std::env::temp_dir().join(format!("cm-tmux-nearest-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let outer = "11111111-2222-4333-8444-555555555555";
        let child = "22222222-2222-4333-8444-555555555555";
        let mut procs = parse_ps(&format!(
            "800 claude attach 11111111\n300 claude daemon run\n\
             310 claude --bg-pty-host -- claude --session-id {outer}\n900 claude\n"
        ));
        apply_tty(&mut procs, "800 ttys003\n300 ??\n310 ??\n900 ttys030\n", 0);
        apply_lsof(
            &mut procs,
            "p800\nfcwd\nn/w/harbor\np310\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/skua\n",
        );
        let pane = "TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3";
        apply_env(
            &mut procs,
            &format!(
                "800 claude {pane}\n300 claude {pane}\n310 claude {pane}\n900 claude {pane}\n"
            ),
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n50 1 tmux\n61 50 zsh\n800 61 claude\n300 1 claude\n310 300 claude\n\
             320 310 zsh\n330 320 script\n900 330 claude\n",
        );
        assert!(!procs[3].under_agent, "only helpers above it");
        assert_eq!(Terminal::of(&procs[0]).kind(), "tmux");
        assert_eq!(
            Terminal::of(&procs[2]).kind(),
            "detached",
            "no terminal of its own"
        );
        assert_eq!(Terminal::of(&procs[3]).kind(), "tty");
        let mut st = State {
            procs,
            ..State::default()
        };
        let mut row = growth_row("/w/skua", false);
        row.tree_mtime = Some(SystemTime::now());
        st.rows.insert(child.into(), row);
        let mut row = growth_row("/w/harbor", false);
        row.tree_mtime = Some(SystemTime::now());
        st.rows.insert(outer.into(), row);
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        st.send_links = send_links_of(&facts);
        let mut snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(st.send_links[child].pid, Some(900));
        assert!(st.send_links[child].confirmed);
        assert_eq!(registry_row(&snapshot, child)["term"], "tty");
        assert!(registry_row(&snapshot, child).get("injectable").is_none());
        assert_eq!(pane_send_target(&st, child), Err(SendRefusal::NotInTmux));
        // #s577: the row the page offers no send says why, in the pane decision's own word; the
        // client's, which the page types into, says nothing.
        annotate_send_blocks(&mut snapshot, &st);
        assert_eq!(registry_row(&snapshot, child)["sendBlock"], "no-pane");
        assert!(registry_row(&snapshot, outer).get("sendBlock").is_none());
        // The session keeps its client's pane: the child, carrying %3 below helpers only, is in no
        // pane, so it is no sibling there (#s333).
        assert_eq!(st.send_links[outer].pid, Some(800));
        assert!(matches!(
            pane_send_target(&st, outer),
            Ok((800, PaneAddr::Tmux { .. }))
        ));
        assert_eq!(registry_row(&snapshot, outer)["injectable"], true);
        std::fs::remove_dir_all(scratch).unwrap();

        // Read with tmux nearest, a process is in the pane; read again with no table (its `ps`
        // over the bound), it is in none: the last answer does not stand.
        let mut procs = parse_ps("700 claude\n");
        apply_tty(&mut procs, "700 ttys040\n", 0);
        apply_env(
            &mut procs,
            "700 claude TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n50 1 tmux\n61 50 zsh\n700 61 claude\n",
        );
        assert_eq!(Terminal::of(&procs[0]).kind(), "tmux");
        apply_nesting(&mut procs, "");
        assert_eq!(Terminal::of(&procs[0]).kind(), "tty");
        // An editor's terminal launched from a pane: no tmux above it.
        apply_nesting(
            &mut procs,
            "1 0 launchd\n40 1 Electron\n41 40 Code Helper\n42 41 zsh\n700 42 claude\n",
        );
        assert_eq!(Terminal::of(&procs[0]).kind(), "tty");
        // screen inside a tmux pane is screen's, which is not driven.
        let mut procs = parse_ps("700 claude\n");
        apply_env(
            &mut procs,
            "700 claude TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3 STY=62.work\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n50 1 tmux\n61 50 zsh\n62 61 screen\n63 62 zsh\n700 63 claude\n",
        );
        assert_eq!(Terminal::of(&procs[0]).kind(), "screen");
        // zellij inside a tmux pane leaves the marker but is nearer: no pane we drive.
        let mut procs = parse_ps("700 claude\n");
        apply_tty(&mut procs, "700 ttys041\n", 0);
        apply_env(
            &mut procs,
            "700 claude TMUX=/fixture/tmux.sock,50,0 TMUX_PANE=%3\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n50 1 tmux\n61 50 zsh\n62 61 zellij\n63 62 zsh\n700 63 claude\n",
        );
        assert_eq!(Terminal::of(&procs[0]).kind(), "tty");
        // A marker with no `TMUX` beside it: the server is known by its name, Linux's included.
        let mut procs = parse_ps("700 claude\n");
        apply_env(&mut procs, "700 claude TMUX_PANE=%3\n");
        apply_nesting(
            &mut procs,
            "1 0 systemd\n50 1 tmux: server\n61 50 bash\n700 61 claude\n",
        );
        assert_eq!(Terminal::of(&procs[0]).kind(), "tmux");
    }

    /// #s335: a `claude` in a tmux pane suspended with Ctrl-Z (`T`) or put in the background (no
    /// `+`) leaves the pane to its shell, which would run a send as a command. Its session is not
    /// offered the send, and a send is refused; in the foreground (`S+`) it sends, and a state the
    /// scan did not read refuses nothing here (the send reads it again before typing).
    #[test]
    fn a_tmux_session_whose_agent_left_the_foreground_takes_no_send() {
        let scratch = std::env::temp_dir().join(format!("cm-tmux-fg-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        for (stat, sends) in [
            (Some("S+"), true),
            (Some("T"), false),
            (Some("S"), false),
            (Some("Ss+"), true),
            (None, true),
        ] {
            let mut procs = parse_ps("700 claude\n");
            apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\n");
            apply_env(
                &mut procs,
                "700 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%3\n",
            );
            apply_nesting(
                &mut procs,
                "1 0 launchd\n88 1 tmux\n61 88 zsh\n700 61 claude\n",
            );
            let line = match stat {
                Some(stat) => format!("700 ttys022 01:00 {stat}\n"),
                None => "700 ttys022 01:00\n".to_string(),
            };
            apply_tty(&mut procs, &line, 3600);
            procs[0].native_session = Identity::Verified(s1.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row("/w/harbor", false));
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            assert_eq!(st.send_links[s1].pid, Some(700), "{stat:?}");
            assert!(st.send_links[s1].confirmed, "{stat:?}");
            let injectable = registry_row(&snapshot, s1).get("injectable").is_some();
            if sends {
                assert!(
                    matches!(pane_send_target(&st, s1), Ok((700, PaneAddr::Tmux { .. }))),
                    "{stat:?}"
                );
                assert!(injectable, "{stat:?}");
            } else {
                assert_eq!(
                    pane_send_target(&st, s1),
                    Err(SendRefusal::PaneNotForeground),
                    "{stat:?}"
                );
                assert!(!injectable, "{stat:?}");
            }
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// #s877: the same in a herdr pane. Suspended in the plain renderer, Claude leaves its input
    /// box drawn above the shell's prompt, the screen guard reads it as an empty input, and herdr
    /// still names the session and says `idle` (measured: herdr 0.9.5, Claude Code 2.1.337, `T`
    /// suspended and after Ctrl-Z then `bg`, `S+` idle and after `fg`), so the process is what
    /// says the shell holds the pane. Not offered the send, nor images, and a send is refused; in
    /// the foreground it sends, and a state not read refuses nothing here (the send reads it
    /// again before typing).
    #[test]
    fn a_herdr_session_whose_agent_left_the_foreground_takes_no_send() {
        let scratch = std::env::temp_dir().join(format!("cm-herdr-fg-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        for (stat, sends) in [
            (Some("S+"), true),
            (Some("Ss+"), true),
            (Some("T"), false),
            (Some("TN"), false),
            (Some("S"), false),
            (None, true),
        ] {
            let mut procs = parse_ps("700 claude\n");
            apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\n");
            apply_env(
                &mut procs,
                "700 claude HERDR_ENV=1 HERDR_PANE_ID=w1:p2 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
            );
            apply_nesting(
                &mut procs,
                "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n",
            );
            let line = match stat {
                Some(stat) => format!("700 ttys022 01:00 {stat}\n"),
                None => "700 ttys022 01:00\n".to_string(),
            };
            apply_tty(&mut procs, &line, 3600);
            procs[0].native_session = Identity::Verified(s1.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row("/w/harbor", false));
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let mut snapshot = idx.assemble(&st, &mut Vec::new());
            annotate_send_blocks(&mut snapshot, &st);
            assert_eq!(st.send_links[s1].pid, Some(700), "{stat:?}");
            assert!(st.send_links[s1].confirmed, "{stat:?}");
            let row = registry_row(&snapshot, s1);
            assert_eq!(row["term"], "herdr", "{stat:?}");
            if sends {
                assert!(
                    matches!(pane_send_target(&st, s1), Ok((700, PaneAddr::Herdr { .. }))),
                    "{stat:?}"
                );
                assert_eq!(row["injectable"], true, "{stat:?}");
                assert_eq!(row["sendsImages"], true, "{stat:?}");
            } else {
                assert_eq!(
                    pane_send_target(&st, s1),
                    Err(SendRefusal::PaneNotForeground),
                    "{stat:?}"
                );
                assert!(row.get("injectable").is_none(), "{stat:?}");
                assert!(row.get("sendsImages").is_none(), "{stat:?}");
                assert_eq!(row["sendBlock"], "not-foreground", "{stat:?}");
            }
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// #s337: a `claude` the person runs through a pty wrapper in a tmux pane (`script -q /dev/null
    /// claude`, measured: the wrapper's child holds a pty of its own, `Ss+`) is not offered the
    /// send, which the check before typing refuses (the wrapper or an editor between them would
    /// take the text). A plain `claude` under the pane's shell, and one that is the pane's own
    /// command, are; and with no ttys read nothing is refused.
    #[test]
    fn a_tmux_session_on_another_terminal_than_its_pane_takes_no_send() {
        let scratch = std::env::temp_dir().join(format!("cm-tmux-tty-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        for (table, tty, refusal) in [
            (
                "1 0 ?? launchd\n88 1 ?? tmux\n61 88 ttys022 zsh\n650 61 ttys022 script\n700 650 ttys023 claude\n",
                "ttys023",
                Some(SendRefusal::PaneOtherTerminal),
            ),
            (
                "1 0 ?? launchd\n88 1 ?? tmux\n61 88 ttys022 zsh\n700 61 ttys022 claude\n",
                "ttys022",
                None,
            ),
            ("1 0 ?? launchd\n88 1 ?? tmux\n700 88 ttys022 claude\n", "ttys022", None),
            // The review of f4d9790d: the pane shell's tty counts, not the parent's (a claude
            // started from a shell a wrapper runs), and Linux's two-word `tmux: server`.
            (
                "1 0 ?? launchd\n88 1 ?? tmux\n61 88 ttys022 zsh\n650 61 ttys022 script\n660 650 ttys023 zsh\n700 660 ttys023 claude\n",
                "ttys023",
                Some(SendRefusal::PaneOtherTerminal),
            ),
            (
                "1 0 ? systemd\n88 1 ? tmux: server\n61 88 pts/3 bash\n700 61 pts/4 claude\n",
                "pts/4",
                Some(SendRefusal::PaneOtherTerminal),
            ),
            (
                "1 0 ? systemd\n88 1 ? tmux: server\n61 88 pts/3 bash\n700 61 pts/3 claude\n",
                "pts/3",
                None,
            ),
            (
                "1 0 ?? launchd\n88 1 ?? tmux\n61 88 ?? zsh\n650 61 ?? script\n700 650 ttys023 claude\n",
                "ttys023",
                None,
            ),
        ] {
            let mut procs = parse_ps("700 claude\n");
            apply_lsof(&mut procs, "p700\nfcwd\nn/w/harbor\n");
            apply_env(
                &mut procs,
                "700 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%3\n",
            );
            apply_nesting_ttys(&mut procs, table);
            apply_tty(&mut procs, &format!("700 {tty} 01:00 Ss+\n"), 3600);
            procs[0].native_session = Identity::Verified(s1.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row("/w/harbor", false));
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            assert_eq!(st.send_links[s1].pid, Some(700), "{table}");
            let injectable = registry_row(&snapshot, s1).get("injectable").is_some();
            match refusal {
                Some(refusal) => {
                    assert_eq!(pane_send_target(&st, s1), Err(refusal), "{table}");
                    assert!(!injectable, "{table}");
                }
                None => {
                    assert!(
                        matches!(pane_send_target(&st, s1), Ok((700, PaneAddr::Tmux { .. }))),
                        "{table}"
                    );
                    assert!(injectable, "{table}");
                }
            }
        }
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// #s340: a desktop side session's row names its starter (`sideOf`) when the starter is a row
    /// here, so the page nests it; never when the starter is not a row, and never when the two are
    /// one fork family already (a forked side question draws under its family, once).
    #[test]
    fn a_desktop_side_session_row_names_its_starter() {
        let scratch = std::env::temp_dir().join(format!("cm-side-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let (starter, side, fork) = (
            "11111111-2222-4333-8444-555555555555",
            "22222222-2222-4333-8444-555555555555",
            "33333333-2222-4333-8444-555555555555",
        );
        let mut st = State::default();
        for sid in [starter, side, fork] {
            st.rows.insert(sid.into(), growth_row("/w/harbor", false));
        }
        st.rows.get_mut(fork).unwrap().fork_from = Some(starter.into());
        st.side_of = HashMap::from([
            (side.to_string(), starter.to_string()),
            (fork.to_string(), starter.to_string()),
            (
                "44444444-2222-4333-8444-555555555555".to_string(),
                starter.to_string(),
            ),
        ]);
        st.rows.insert(
            "55555555-2222-4333-8444-555555555555".into(),
            growth_row("/w/harbor", false),
        );
        st.side_of.insert(
            "55555555-2222-4333-8444-555555555555".into(),
            "66666666-2222-4333-8444-555555555555".into(),
        );
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(registry_row(&snapshot, side)["sideOf"], starter);
        assert!(registry_row(&snapshot, starter).get("sideOf").is_none());
        assert!(
            registry_row(&snapshot, fork).get("sideOf").is_none(),
            "a fork of its starter draws in its family"
        );
        assert!(
            registry_row(&snapshot, "55555555-2222-4333-8444-555555555555")
                .get("sideOf")
                .is_none(),
            "a starter that is not a row here"
        );
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The review of #s258: a `claude` in a herdr pane is suspended with Ctrl-Z and the pane's shell
    /// runs `codex` in the foreground. herdr's hook is Claude's alone, so herdr's record of the pane
    /// still names the suspended session and the check before typing would pass, while the text
    /// reaches the Codex. A Codex running below no other agent counts as the pane's sibling.
    #[test]
    fn a_foreground_codex_beside_a_suspended_claude_takes_its_send() {
        let scratch = std::env::temp_dir().join(format!("cm-fg-codex-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let _env = StateEnv::set(scratch.join("state"));
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        let mut procs = parse_ps("700 claude\n900 codex\n");
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
        );
        apply_env(
            &mut procs,
            "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
             900 codex HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        );
        apply_nesting(
            &mut procs,
            "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n900 61 codex\n",
        );
        assert!(!procs[0].under_agent && !procs[1].under_agent);
        procs[0].native_session = Identity::Verified(s1.into());
        let mut st = State {
            procs,
            ..State::default()
        };
        st.rows.insert(s1.into(), growth_row("/w/harbor", false));
        idx.prove_by_growth(&mut st);
        let mut facts = Vec::new();
        idx.assemble(&st, &mut facts);
        st.send_links = send_links_of(&facts);
        let snapshot = idx.assemble(&st, &mut Vec::new());
        assert_eq!(st.send_links[s1].pid, Some(700));
        assert_eq!(pane_send_target(&st, s1), Err(SendRefusal::PaneShared));
        assert!(registry_row(&snapshot, s1).get("injectable").is_none());
        // The Codex gone, the pane is the Claude's alone again.
        st.procs.retain(|p| p.pid != 900);
        assert!(matches!(
            pane_send_target(&st, s1),
            Ok((700, PaneAddr::Herdr { .. }))
        ));
        std::fs::remove_dir_all(scratch).unwrap();
    }

    /// The review of #s258: the same pane with the foreground Codex started as `codex -p work`,
    /// and as a `codex exec` or a `claude -p` the pane's own shell runs. Codex's `-p` is
    /// `--profile`, not a one-shot (#s326 reads it so); the other two are one-shots, and they
    /// still count, since only a one-shot below another agent is passed over (#s333 review): what
    /// is typed waits for the pane's shell. Each is the pane's sibling, and the suspended Claude's
    /// session takes no send.
    #[test]
    fn a_foreground_profile_codex_beside_a_suspended_claude_takes_no_send() {
        for (argv, headless) in [
            ("codex -p work", false),
            ("codex exec fix", true),
            ("claude -p fix-it", true),
        ] {
            let scratch =
                std::env::temp_dir().join(format!("cm-fg-codex-p-{}", std::process::id()));
            std::fs::create_dir_all(&scratch).unwrap();
            let _env = StateEnv::set(scratch.join("state"));
            let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
            let s1 = "11111111-2222-4333-8444-555555555555";
            let mut procs = parse_ps(&format!("700 claude\n900 {argv}\n"));
            apply_lsof(
                &mut procs,
                "p700\nfcwd\nn/w/harbor\np900\nfcwd\nn/w/harbor\n",
            );
            apply_env(
                &mut procs,
                &format!(
                    "700 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n\
                     900 {argv} HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n"
                ),
            );
            apply_nesting(
                &mut procs,
                "1 0 launchd\n60 1 herdr\n61 60 zsh\n700 61 claude\n900 61 codex\n",
            );
            assert_eq!(one_shot(&procs[1]), headless, "{argv}");
            procs[0].native_session = Identity::Verified(s1.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row("/w/harbor", false));
            idx.prove_by_growth(&mut st);
            let mut facts = Vec::new();
            idx.assemble(&st, &mut facts);
            st.send_links = send_links_of(&facts);
            let snapshot = idx.assemble(&st, &mut Vec::new());
            assert_eq!(st.send_links[s1].pid, Some(700), "{argv}");
            assert_eq!(
                pane_send_target(&st, s1),
                Err(SendRefusal::PaneShared),
                "{argv}"
            );
            assert!(
                registry_row(&snapshot, s1).get("injectable").is_none(),
                "{argv}"
            );
            std::fs::remove_dir_all(scratch).unwrap();
        }
    }

    /// `ProcTable::holding` is `holds_transcript` looked up by path: every agent process holding a
    /// transcript, however its path is spelled, in process order.
    #[test]
    fn proc_table_holding_matches_holds_transcript() {
        let mut procs = parse_ps("701 claude\n702 codex\n703 claude\n704 vim\n");
        apply_lsof(
            &mut procs,
            "p701\nf9\nn/x/proj/a.jsonl\np702\nf9\nn/x//proj/./a.jsonl\nf10\nn/x/proj/b.jsonl\n\
             p703\nf9\nn/x/proj/b.jsonl\np704\nf9\nn/x/proj/a.jsonl\n",
        );
        let table = ProcTable::new(&procs);
        for path in ["/x/proj/a.jsonl", "/x/proj/b.jsonl", "/x/proj/c.jsonl"] {
            let path = Path::new(path);
            let looked_up: Vec<u32> = table.holding(path).map(|p| p.pid).collect();
            let asked: Vec<u32> = procs
                .iter()
                .filter(|p| is_agent_exe(&p.exe_base, &p.argv) && holds_transcript(p, path))
                .map(|p| p.pid)
                .collect();
            assert_eq!(looked_up, asked, "{}", path.display());
        }
        assert_eq!(
            table.holding(Path::new("/x/proj/a.jsonl")).count(),
            2,
            "a path spelled two ways is one transcript; vim holds none"
        );
    }

    /// The review of #s258: a growth fence is recorded against the session the argv names even
    /// while a verified record names another, because a later scan may read no record (a `ps` over
    /// its bound, a file caught mid-write twice) and fall back to that argv. `claude --resume S1`
    /// `/clear`s to S2 and S2 grows with the record readable; then the record cannot be read and S2
    /// has been idle past the linger, so nothing fences afresh: S1 must still be unconfirmed and
    /// unsendable. Once the record names S1 again (a `/resume` back), the fence gives way to it.
    #[test]
    fn a_fence_recorded_beside_a_record_holds_once_the_record_is_lost() {
        let scratch = std::env::temp_dir().join(format!("cm-lost-record-{}", std::process::id()));
        let _env = StateEnv::set(scratch.join("state"));
        std::fs::create_dir_all(&scratch).unwrap();
        let idx = Index::new(scratch.join("cache"), scratch.join("state"), Vec::new());
        let s1 = "11111111-2222-4333-8444-555555555555";
        let s2 = "22222222-2222-4333-8444-555555555555";
        let cwd = "/w/harbor";
        for env in [
            "701 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%3\n",
            "701 claude HERDR_PANE_ID=w1:p6 HERDR_SOCKET_PATH=/fixture/herdr.sock\n",
        ] {
            let mut procs = parse_ps(&format!("701 claude --resume {s1}\n"));
            apply_lsof(&mut procs, "p701\nfcwd\nn/w/harbor\n");
            apply_env(&mut procs, env);
            if procs[0].pane.is_some() {
                in_tmux(&mut procs);
            } else {
                apply_nesting(&mut procs, "1 0 launchd\n60 1 herdr\n701 60 claude\n");
            }
            procs[0].native_session = Identity::Verified(s2.into());
            let mut st = State {
                procs,
                ..State::default()
            };
            st.rows.insert(s1.into(), growth_row(cwd, false));
            st.rows.insert(s2.into(), growth_row(cwd, true));
            let scan = |st: &mut State| {
                idx.prove_by_growth(st);
                let mut facts = Vec::new();
                idx.assemble(st, &mut facts);
                st.send_links = send_links_of(&facts);
            };
            // Round 1: the record names S2, which grows.
            scan(&mut st);
            assert_eq!(st.send_links[s2].pid, Some(701));
            assert!(st.send_links[s2].confirmed);
            assert_eq!(
                st.send_links[s1].pid, None,
                "the record answers for the process"
            );

            // Round 2: no record, and S2 quiet for longer than the linger.
            st.procs[0].native_session = Identity::Missing;
            st.rows.get_mut(s2).unwrap().grew_at = Some(
                Instant::now()
                    .checked_sub(GROW_LINGER + Duration::from_secs(1))
                    .expect("the clock reaches back past the linger"),
            );
            scan(&mut st);
            let old = &st.send_links[s1];
            assert_eq!(old.pid, Some(701), "the argv names S1 again");
            assert!(
                !old.confirmed && !old.named,
                "the fence from round 1 holds: {env}"
            );
            assert_eq!(pane_send_target(&st, s1), Err(SendRefusal::UnprovenLink));

            // Round 3: the record names S1, which says which session the process runs now.
            st.procs[0].native_session = Identity::Verified(s1.into());
            scan(&mut st);
            assert!(
                st.send_links[s1].confirmed,
                "the fence gives way to the record"
            );
            assert!(matches!(pane_send_target(&st, s1), Ok((701, _))));
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// #s326: Codex's `-p` is `--profile`, so `codex -p work` is an interactive launch: it is no
    /// one-shot, keeps the tmux pane it runs in, and is its directory's candidate. Codex's one-shot
    /// is `codex exec` (alias `e`), Detached whatever pane it inherited, as `claude -p` stays.
    #[test]
    fn a_codex_started_with_a_profile_is_no_one_shot() {
        let mut procs = parse_ps("700 codex -p work\n701 claude -p fix-it\n");
        for (argv, shot) in [
            ("codex exec --json fix-it", true),
            ("codex -p work exec fix-it", true),
            ("codex e fix-it", true),
            // The alias after options that take a value, and with one written `--opt=value`.
            ("codex -p work e fix-it", true),
            ("codex -m o3 -C /tmp e fix-it", true),
            ("codex --config=model=o3 -c sandbox=x e fix-it", true),
            ("codex -p work review", true),
            ("codex --search exec resume --last", true),
            ("codex -p work", false),
            ("codex --no-alt-screen -m o3", false),
            ("codex fix the review", false),
            ("codex resume 5a5a5a5a-0000-4000-8000-000000000700", false),
        ] {
            let p = &parse_ps(&format!("900 {argv}\n"))[0];
            assert_eq!(one_shot(p), shot, "{argv}");
        }
        apply_lsof(
            &mut procs,
            "p700\nfcwd\nn/w/harbor\np701\nfcwd\nn/w/petrel\n",
        );
        apply_env(
            &mut procs,
            "700 codex TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%3\n\
             701 claude TMUX=/fixture/tmux.sock,88,0 TMUX_PANE=%4\n",
        );
        in_tmux(&mut procs);
        assert!(!one_shot(&procs[0]) && one_shot(&procs[1]));
        assert_eq!(Terminal::of(&procs[0]).kind(), "tmux");
        let l = link(
            &procs,
            "5a5a5a5a-0000-4000-8000-000000000700",
            Agent::CODEX,
            Path::new("/c.jsonl"),
            Some("/w/harbor"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .expect("the codex is its directory's process");
        assert_eq!(l.pid, 700);
        assert!(l.confirmed);
        assert_eq!(l.terminal.kind(), "tmux");
        assert!(link(
            &procs,
            "5a5a5a5a-0000-4000-8000-000000000701",
            Agent::CLAUDE,
            Path::new("/n.jsonl"),
            Some("/w/petrel"),
            DirectoryMatch::Unclaimed(&HashSet::new()),
            &|_| true,
        )
        .is_none_or(|l| l.terminal.kind() == "detached"));
    }
}
