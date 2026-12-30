//! **The agent-state pass** (#194, design/agent-states.md): derive busy / wait / idle
//! per session per scan tick from what the scan already observed, and dump state
//! CHANGES where any other application can consume them:
//!
//! - `<cache_root>/state/events.jsonl` — append-only transitions ([`StateEvent`] per
//!   line, schema-versioned). No heartbeats, no repeats: a session busy for an hour
//!   writes nothing. Rotated at [`EVENTS_ROTATE_BYTES`] (one previous generation kept).
//! - `<cache_root>/state/current.json` — the snapshot, atomically replaced every tick,
//!   `scanned_at` refreshed either way: the monitor's own heartbeat, so a consumer can
//!   tell "all quiet" from "monitor gone".
//!
//! The DERIVATION is the engine's pure [`derive_state`] — nothing here is carried
//! across ticks except hysteresis staging, so the hook-era failure mode (state asserted
//! once, stuck forever) cannot exist. This module only GATHERS: the transcript-side
//! facts through the engine ([`inflight_tools_in_tail`], [`tail_pulse`]) with a
//! per-mtime cache so a quiet session costs nothing, and the one OS fact the engine
//! must not own — does the attributed process have a live, recent CHILD (a tool
//! actually executing) — through a single `ps` per tick, run only when some session
//! needs the answer.
//!
//! **herdr decides where it can see** (#s238, Hong: "herdr's status is very reliable, since the
//! agent's process runs inside it"): for a session in a herdr pane that herdr names as that
//! pane's session, herdr's own status sets the STATE (`herdr_decides`); the derivation keeps
//! only the reason and detail that agree with it, and a wait the derivation observed stands.
//! herdr is read in the background (`HerdrReader`), so a slow or hung herdr never holds the
//! scan, and an answer older than the transcript's last write is not used.

use crate::background::BackgroundWatch;
use claude_replay_core::adapter;
use claude_replay_core::liveness::inflight_tools_in_tail;
use claude_replay_core::state::{
    derive_state, tail_pulse, AgentState, PendingTool, SessionProcess, StateEvent, StateReason,
    StateSignals, Verdict, STALL_AFTER_SECS,
};
use claude_replay_core::{Agent, SessionWriter};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};

/// What the scan hands over per session — everything the derivation needs that the
/// index already computed (growth, attribution), plus identity for the event payload.
pub(crate) struct RowFacts {
    pub sid: String,
    pub agent: Agent,
    pub path: PathBuf,
    pub cwd: Option<String>,
    pub title: String,
    /// The rail's growing signal (content-clock advance within the linger window).
    pub growing: bool,
    /// Seconds since the last observed content activity (falls back to tree mtime).
    pub quiet_secs: u64,
    /// The attributed LIVE agent process, when the link resolved.
    pub pid: Option<u32>,
    /// The controllable terminal target (tmux pane / screen name), when one exists.
    pub term: Option<String>,
    /// The pane a send types into, when the link is in tmux (#133) or herdr (#s226).
    pub pane: Option<crate::index::PaneAddr>,
    /// Whether the process↔session link is PROVEN (#133 §3.1): sid-in-argv, fd held, or
    /// growth-proved — NEVER a cwd heuristic. Only a proven link may be injected into.
    pub confirmed: bool,
    /// The process names the session exactly in its own argv (#s234).
    pub named: bool,
    /// The linked process is parked (#s294, `index::pid_parked`): its pane draws Claude Code's
    /// background sessions, so herdr's status for that pane says nothing of this session (#s349).
    pub parked: bool,
    /// The tree mtime — the cache key for the content-derived facts.
    pub tree_mtime: Option<SystemTime>,
    /// This agent's desktop app runs, the session's last record is no older than that app's start, and
    /// the scan matched it to no process but the app's own (#s1282): whether one runs it can't be known
    /// when that app wrote it.
    pub app_runs: bool,
    /// Its folder holds a process that names no session, beside the one its newest session is matched to,
    /// that started before this one last wrote (#s1296, `index::beside_the_newest`): it may run this
    /// session, and whether it does can't be known.
    pub process_beside: bool,
    /// The transcript's own dated content moved within the linger: `growing` less what a file time
    /// alone says (#s1282).
    pub wrote_lately: bool,
}

/// A session with NO live process that has been quiet longer than this needs no
/// content reads at all: it is `idle · exited` by rule 1, and re-reading hundreds of
/// long-dead transcripts every tick would be the cold-start stall R7 exists to forbid.
/// While an agent's desktop app runs (#s1282), its sessions that wrote since it started are read at any
/// age, once for each change: one the app wrote keeps an open question and an unfinished turn's `quiet`
/// (#s1286), and its sub-agents may still be writing. So is a session a process beside it may run
/// (#s1296), as long as that process does.
const INTEREST_QUIET_SECS: u64 = 3600;

/// Rotate `events.jsonl` past this size, keeping one previous generation.
pub const EVENTS_ROTATE_BYTES: u64 = 4 * 1024 * 1024;

/// A recent child of the agent process = a tool actually executing. "Recent" is judged
/// against the session's quiet time plus this slack, so a long-lived MCP server child
/// (started at session birth) does not read as a running tool, while the child of the
/// pending call — spawned at roughly the last content write — does.
const CHILD_AGE_SLACK_SECS: u64 = 180;

#[derive(Default)]
pub(crate) struct StateTracker {
    /// Content-derived facts, keyed by the tree mtime and the transcript's length that
    /// produced them — a quiet session's tick costs one `stat` and no reads.
    content: HashMap<String, ContentFacts>,
    /// Hysteresis staging + the last PUBLISHED verdict per session.
    staged: HashMap<String, Staged>,
    /// herdr's word on its panes' agents (#s238).
    herdr: HerdrReader,
    /// #s1269: for each session that has waited on its background work, what that work wrote. Kept
    /// when the wait is said no more, so a wait said again goes on from what is known. #s1282: and for
    /// one whose process can't be known, what its sub-agents wrote.
    background: HashMap<String, BackgroundWatch>,
}

struct ContentFacts {
    at: Option<SystemTime>,
    /// The transcript's length when read. The mtime alone misses an append made in the same
    /// clock tick as the last read: Linux stamps mtimes from a coarse clock (a few ms), and a
    /// session whose final append landed so stayed `wait` after its turn ended (#s136).
    len: Option<u64>,
    pending: Vec<PendingTool>,
    last: claude_replay_core::state::TailLast,
    final_text: Option<String>,
    asked: Vec<(String, String)>,
    queued_prompt: bool,
    last_tool_error: bool,
    /// The turn's last word was a failure note (#249) — see `StateSignals::last_failure`.
    last_failure: bool,
    ends_with_question: bool,
    /// Which client wrote the session (#s1282); asked only while the agent's desktop app runs.
    writer: Option<SessionWriter>,
}

impl ContentFacts {
    /// Whether the turn is still open as far as the transcript says: a call or a queued prompt is, or its
    /// last word neither ended the turn nor stopped it.
    fn unfinished(&self) -> bool {
        use claude_replay_core::state::TailLast;
        !self.pending.is_empty()
            || self.queued_prompt
            || !matches!(self.last, TailLast::AssistantEnded | TailLast::Stopped)
    }
}

struct Staged {
    /// The last verdict written to the stream (with its publish timestamp).
    published: Option<(Verdict, String)>,
    /// The previous tick's derivation — the one-tick stability gate.
    candidate: Option<(AgentState, StateReason)>,
    /// herdr decided the published verdict (#s238), as this tick last saw it.
    by_herdr: bool,
    /// #s1018: for a finished turn herdr decided, whether herdr reads its pane as seen: `idle`
    /// (the person has looked at it since it finished) against `done` (not yet). `None` for a
    /// session herdr did not decide, or one still working or waiting.
    herdr_seen: Option<bool>,
    /// While the published reason is `background-work` (#s1269) or `quiet` (#s1286), when the session or
    /// its background work last did something, in epoch seconds, as this tick saw it.
    last_moved: Option<u64>,
}

impl StateTracker {
    /// The latest published verdict for `sid`.
    ///
    /// The monitor index exposes this as additive `agentState*` fields in its existing
    /// `/api/sessions` rows.  Keeping the accessor here means the browser consumes the same
    /// hysteresis-gated verdict that is written to `state/current.json`; it never grows a
    /// second, UI-only state classifier.
    pub(crate) fn current(&self, sid: &str) -> Option<(&Verdict, &str)> {
        self.staged
            .get(sid)
            .and_then(|s| s.published.as_ref())
            .map(|(verdict, since)| (verdict, since.as_str()))
    }

    /// Whether herdr decided `sid`'s published verdict (#s238): the row's `stateSource`.
    pub(crate) fn by_herdr(&self, sid: &str) -> bool {
        self.staged.get(sid).is_some_and(|s| s.by_herdr)
    }

    /// Whether herdr reads `sid`'s finished turn as seen (#s1018): the row's `herdrSeen`. herdr
    /// reports a finished agent `done` until its pane is focused, then `idle` (`herdr --skill`:
    /// "explicit focus commands mark the target seen"), so a turn that ended with a question to
    /// the person, read there, need not light the list's heads (Hong, on #s1016: "auto-clear the
    /// flag without me having to open the session. I think herdr already does this").
    pub(crate) fn herdr_seen(&self, sid: &str) -> Option<bool> {
        self.staged.get(sid).and_then(|s| s.herdr_seen)
    }

    /// When `sid` or its background work last did something, in epoch seconds (#s1269): the row's
    /// `backgroundMovedAt`. `None` unless its published reason is `background-work`.
    pub(crate) fn background_moved(&self, sid: &str) -> Option<u64> {
        self.moved(sid, StateReason::BackgroundWork)
    }

    /// When the session or one of its sub-agents last wrote a dated record, in epoch seconds: the row's
    /// `lastRecordAt` (#s1286). `None` unless its published reason is `quiet`.
    pub(crate) fn last_record(&self, sid: &str) -> Option<u64> {
        self.moved(sid, StateReason::Quiet)
    }

    fn moved(&self, sid: &str, reason: StateReason) -> Option<u64> {
        let staged = self.staged.get(sid)?;
        let (published, _) = staged.published.as_ref()?;
        (published.reason == reason).then_some(staged.last_moved)?
    }

    /// A published verdict, for a test of what a row says about it.
    #[cfg(test)]
    pub(crate) fn publish(&mut self, sid: &str, verdict: Verdict, by_herdr: bool) {
        self.staged.insert(
            sid.into(),
            Staged {
                published: Some((verdict, "2026-10-28T10:00:00Z".into())),
                candidate: None,
                by_herdr,
                herdr_seen: None,
                last_moved: None,
            },
        );
    }

    /// A published verdict herdr decided, with herdr's seen bit (#s1018), for a test of the row.
    #[cfg(test)]
    pub(crate) fn publish_seen(&mut self, sid: &str, verdict: Verdict, seen: Option<bool>) {
        self.publish(sid, verdict, true);
        if let Some(staged) = self.staged.get_mut(sid) {
            staged.herdr_seen = seen;
        }
    }

    /// One tick: derive every interesting session's state, publish transitions, and
    /// rewrite the snapshot. `facts` is what the scan's assemble pass observed.
    pub(crate) fn tick(&mut self, cache_root: &Path, facts: &[RowFacts]) {
        let dir = cache_root.join("state");
        let _ = std::fs::create_dir_all(&dir);
        let now = epoch_now();
        let now_ts = rfc3339_from_epoch(now);

        // The children probe is one `ps` for the whole tick, and only when some session
        // actually needs rule 5's answer (pending non-interactive tool, not growing).
        let mut children: Option<HashMap<u32, Vec<(u32, u64)>>> = None;

        let mut snapshot: Vec<serde_json::Value> = Vec::new();
        let mut events: Vec<StateEvent> = Vec::new();
        // herdr's last answer per server, read once per tick (#s238).
        let mut herdr_answers: HashMap<String, Option<HerdrAnswer>> = HashMap::new();

        for f in facts {
            let writer = self.writer(f);
            let unmatched = (writer == Some(SessionWriter::DesktopApp) || f.process_beside)
                .then(|| self.unmatched(f, now));
            let quiet_secs = unmatched.map_or(f.quiet_secs, |u| u.quiet_secs);
            // #s1282: a process that can't be known has no children to ask about, no status file and no
            // fleet, and the app's own process says nothing of one session. Nor is it a CLI session's.
            // One whose writer isn't said keeps it, as it did.
            let pid = f
                .pid
                .filter(|_| matches!(writer, None | Some(SessionWriter::NotSaid)));
            let interesting = pid.is_some()
                || quiet_secs < INTEREST_QUIET_SECS
                || unmatched.is_some_and(|u| u.unfinished);
            // herdr's status for this session, when it sits in a live herdr pane, herdr names it
            // as that pane's session, and herdr looked after the transcript last moved: a pane
            // whose agent was replaced or never reported, or an answer older than the newest
            // write, is left to the derivation. So is a parked pane, whichever id herdr names for
            // it (#s349): herdr reads the screen, which there is the job list's own input (idle
            // with the session working) or whichever job the reader opened (blocked by another
            // job's dialog), and nothing says which job that is. The session's own wait is in its
            // engine's record, and the derivation reads that.
            let herdr_status = match (&f.pane, f.pid) {
                (
                    Some(crate::index::PaneAddr::Herdr {
                        socket: Some(socket),
                        pane,
                    }),
                    Some(_),
                ) if !f.parked => herdr_answers
                    .entry(socket.clone())
                    .or_insert_with(|| self.herdr.answer(socket))
                    .as_ref()
                    .filter(|a| f.tree_mtime.is_none_or(|m| m <= a.asked_at))
                    .and_then(|a| {
                        a.panes.iter().find(|p| {
                            &p.pane == pane && p.session.as_deref() == Some(f.sid.as_str())
                        })
                    })
                    .map(|p| (p.status.clone(), p.focused)),
                _ => None,
            };
            // #s1266: the monitor has only just met this pane's server, and herdr has not said
            // its first word yet.
            let herdr_unheard = match (&f.pane, f.pid) {
                (
                    Some(crate::index::PaneAddr::Herdr {
                        socket: Some(socket),
                        ..
                    }),
                    Some(_),
                ) if !f.parked && matches!(herdr_answers.get(socket), Some(None)) => {
                    self.herdr.first_ask_out(socket)
                }
                _ => false,
            };
            let (herdr_status, herdr_focused) = match herdr_status {
                Some((status, focused)) => (Some(status), focused),
                None => (None, false),
            };
            let (verdict, by_herdr) = if !interesting {
                (
                    // Rule 1 without any reads: long-quiet and processless is exited.
                    Verdict {
                        state: AgentState::Idle,
                        reason: StateReason::Exited,
                        detail: String::new(),
                        confidence: claude_replay_core::state::Confidence::Observed,
                    },
                    false,
                )
            } else {
                let process = match (unmatched, pid) {
                    (Some(_), _) => SessionProcess::Unknown,
                    (None, Some(_)) => SessionProcess::Alive,
                    (None, None) => SessionProcess::Gone,
                };
                let content = self.content_facts(f);
                // #s1282: where the transcript doesn't say who wrote it, a call left open is a session
                // at work or one that was cut off, and nobody can tell which: it is not reported, and
                // the session is over in the plain word.
                let pending = match writer {
                    Some(SessionWriter::NotSaid) if unmatched.is_none() => &[][..],
                    _ => &content.pending[..],
                };
                let needs_children =
                    pid.is_some() && !f.growing && pending.iter().any(|t| !t.interactive);
                let tool_children = if needs_children {
                    let table = children.get_or_insert_with(ps_children);
                    pid.map(|pid| has_recent_child(table, pid, quiet_secs + CHILD_AGE_SLACK_SECS))
                } else {
                    None
                };
                // #252, gathered the same way `tool_children` is: only when it could change
                // the verdict. A session that is growing, or has a tool pending, is already
                // busy or already waiting — the fleet question only matters for one that would
                // otherwise read idle. `spawn_rosters` short-circuits on an `is_dir` probe, so
                // the sessions that never ran a workflow (42 of 53 measured here) pay one stat.
                // `pid.is_some()` matters for CORRECTNESS, not just cost: a workflow's agents
                // run INSIDE the parent process, so if that process is gone the run is gone
                // too — and its journal is frozen with members that never recorded a result,
                // which would otherwise read as a live fleet forever. A dead process reaches
                // the `Exited` rule before the fleet rule anyway; this stops us paying for the
                // probe, and stops the signal being a lie.
                let fleet_running = pid.is_some()
                    && !f.growing
                    && pending.is_empty()
                    && adapter(f.agent)
                        .spawn_rosters(&f.path)
                        .iter()
                        .flat_map(|r| &r.members)
                        .any(|m| !m.status.is_terminal());
                let signals = StateSignals {
                    process,
                    tool_children,
                    // #s1282: a file time says nothing of a session judged by its files.
                    grew_recently: match process {
                        SessionProcess::Unknown => f.wrote_lately,
                        _ => f.growing,
                    },
                    quiet_secs,
                    pending: pending.to_vec(),
                    queued_prompt: content.queued_prompt,
                    last: content.last,
                    ends_with_question: content.ends_with_question,
                    final_line: content.final_text.as_deref().map(first_line_snippet),
                    asked: content
                        .asked
                        .iter()
                        .map(|(id, q)| (id.clone(), first_line_snippet(q)))
                        .collect(),
                    last_tool_error: content.last_tool_error,
                    last_failure: content.last_failure,
                    fleet_running,
                    // What the client says it waits on, outside its transcript (#s76): asked of
                    // a live process only, since a dead one's status file speaks for no one.
                    client_wait: pid.and_then(|_| adapter(f.agent).client_wait(&f.path)),
                };
                let derived = derive_state(&signals);
                match herdr_status
                    .as_deref()
                    .and_then(|status| herdr_decides(&derived, status))
                {
                    Some(decided) => (decided, true),
                    None => (derived, false),
                }
            };

            let staged = self.staged.entry(f.sid.clone()).or_insert(Staged {
                published: None,
                candidate: None,
                by_herdr: false,
                herdr_seen: None,
                last_moved: None,
            });
            let key = (verdict.state, verdict.reason);
            let differs = staged
                .published
                .as_ref()
                .is_none_or(|(p, _)| (p.state, p.reason) != key);
            // Wait and attention-idle transitions publish immediately — they are what a
            // consumer is waiting to hear. Everything else needs one stable tick, the
            // anti-flap the growth hold gives the rail. A wait herdr SAW is no inference to
            // steady either (#s238), and ten quiet minutes have held already (#s1286).
            // What must hold is the state: an agent at work changes its kind of work from one
            // tick to the next, and a row that waited on both to hold went on saying it waited on
            // the reader after the answer (#s1233). A new reason inside the published state is
            // the lesser news, and holds as a pair, so that work writes no event a tick.
            let immediate = matches!(
                verdict.reason,
                StateReason::Question
                    | StateReason::PlanApproval
                    | StateReason::Exited
                    | StateReason::ExitedMidWork
                    | StateReason::Quiet
            ) || (by_herdr && verdict.state == AgentState::Wait);
            let same_state = staged
                .published
                .as_ref()
                .is_some_and(|(p, _)| p.state == verdict.state);
            // #s1266: a stall, or a permission nobody saw asked for, is a guess that the agent is
            // not at work, and herdr is about to say whether it is. Until its first word on this
            // server the guess is neither published nor staged; an ask that failed is a word too,
            // so a herdr that does not answer holds nothing back.
            let guess = herdr_unheard
                && (verdict.reason == StateReason::Stalled
                    || verdict.confidence == claude_replay_core::state::Confidence::Inferred);
            let stable = staged
                .candidate
                .is_some_and(|c| c == key || (!same_state && c.0 == verdict.state));
            if differs && !guess && (immediate || stable) {
                // A first sighting that is merely idle·exited, or idle·quiet, is bookkeeping, not news:
                // publishing hundreds of them on every monitor restart would bury the
                // signal consumers subscribe for.
                let first = staged.published.is_none();
                let newsworthy =
                    !(first && matches!(verdict.reason, StateReason::Exited | StateReason::Quiet));
                if newsworthy {
                    events.push(StateEvent {
                        v: 1,
                        ts: now_ts.clone(),
                        sid: f.sid.clone(),
                        agent: f.agent.label().to_string(),
                        cwd: f.cwd.clone(),
                        title: f.title.clone(),
                        state: verdict.state,
                        prev: staged.published.as_ref().map(|(p, _)| p.state),
                        reason: verdict.reason,
                        detail: verdict.detail.clone(),
                        confidence: verdict.confidence,
                        pid: f.pid,
                        term: f.term.clone(),
                    });
                }
                staged.published = Some((verdict.clone(), now_ts.clone()));
            }
            if !differs {
                // The same state and reason, now seen (herdr's, or the client's own wait), or about
                // something else: the published verdict says how it is known and what it is about
                // now, a question asked since the last one was answered among them (#s1231). No event
                // is written for it. herdr's own word that a turn is done has no line to give, so an
                // empty one takes none away, save an answered question's, which is over.
                if let Some((p, _)) = staged.published.as_mut() {
                    p.confidence = verdict.confidence;
                    if !verdict.detail.is_empty() || verdict.reason == StateReason::Question {
                        p.detail.clone_from(&verdict.detail);
                    }
                }
            }
            if !differs
                || staged
                    .published
                    .as_ref()
                    .is_some_and(|(p, _)| p == &verdict)
            {
                staged.by_herdr = by_herdr;
                // #s1018: herdr's seen bit, for a finished turn herdr decided. A wait the
                // derivation observed is never herdr's to clear: herdr disagreeing about it
                // decided nothing (`herdr_decides`). A turn that finishes in the pane herdr has
                // focused reads `idle` at once, whoever is looking (the #s1018 review), so `idle`
                // counts as seen only once the focus has moved away: the person was there to move it.
                staged.herdr_seen = match herdr_status.as_deref() {
                    Some(status @ ("idle" | "done"))
                        if by_herdr && verdict.state == AgentState::Idle =>
                    {
                        Some(status == "idle" && !herdr_focused)
                    }
                    _ => None,
                };
            }
            if !guess {
                staged.candidate = Some(key);
            }
            // #s1269, #s1286: only a row that says it waits on its background work, or that it is quiet,
            // is looked at.
            let dated = staged.published.as_ref().is_some_and(|(p, _)| {
                matches!(p.reason, StateReason::BackgroundWork | StateReason::Quiet)
            });
            staged.last_moved = dated
                .then(|| {
                    self.background.entry(f.sid.clone()).or_default().look(
                        f.agent,
                        &f.path,
                        &adapter(f.agent).background_work(&f.path),
                        now,
                    )
                })
                .flatten();

            if let Some((p, since)) = &staged.published {
                snapshot.push(serde_json::json!({
                    "sid": f.sid,
                    "agent": f.agent.label(),
                    "cwd": f.cwd,
                    "title": f.title,
                    "state": p.state,
                    "reason": p.reason,
                    "detail": p.detail,
                    "confidence": p.confidence,
                    "since": since,
                    "pid": f.pid,
                    "term": f.term,
                }));
            }
        }
        // Sessions that vanished from the store drop out of staging with them.
        let live: std::collections::HashSet<&str> = facts.iter().map(|f| f.sid.as_str()).collect();
        self.staged.retain(|sid, _| live.contains(sid.as_str()));
        self.content.retain(|sid, _| live.contains(sid.as_str()));
        self.background.retain(|sid, _| live.contains(sid.as_str()));

        append_events(&dir.join("events.jsonl"), &events);
        write_current(&dir.join("current.json"), &now_ts, &snapshot);
    }

    /// Which client wrote a session that `app_runs` holds for (#s1282). `None` for any other: a process
    /// of its own is matched, or its agent's desktop app doesn't run or started after its last record.
    /// Asked once for each content of the transcript, since a session begun in one client can be taken
    /// up in the other.
    fn writer(&mut self, f: &RowFacts) -> Option<SessionWriter> {
        if !f.app_runs {
            return None;
        }
        let content = self.content_facts(f);
        // An hour's quiet with no process and the turn finished is over whoever wrote it, so nothing
        // more is read.
        if f.pid.is_none() && f.quiet_secs >= INTEREST_QUIET_SECS && !content.unfinished() {
            return None;
        }
        if content.writer.is_none() {
            let writer = adapter(f.agent).written_by(&f.path);
            self.content.get_mut(&f.sid)?.writer = Some(writer);
        }
        self.content.get(&f.sid)?.writer
    }

    /// What the files say of a session whose process can't be known (#s1282).
    fn unmatched(&mut self, f: &RowFacts, now: u64) -> Unmatched {
        let content = self.content_facts(f);
        let unfinished = content.unfinished();
        // An open question is a wait however long the files are still.
        let works = unfinished && !content.pending.iter().any(|t| t.interactive);
        // While a sub-agent works, the session's own transcript is still: up to 19 minutes, measured,
        // with the sub-agent's own never still for longer than 126 s. The call that started it is open
        // then as a rule, but a turn left at half an answer has a sub-agent at work as well (#s1300). So
        // the latest dated record of either says how long the work is quiet. It can change the verdict
        // only once the transcript alone would end the work.
        let quiet_secs = if works && f.quiet_secs >= STALL_AFTER_SECS {
            self.background
                .entry(f.sid.clone())
                .or_default()
                .look(
                    f.agent,
                    &f.path,
                    &adapter(f.agent).background_work(&f.path),
                    now,
                )
                .map_or(f.quiet_secs, |at| f.quiet_secs.min(now.saturating_sub(at)))
        } else {
            f.quiet_secs
        };
        Unmatched {
            quiet_secs,
            unfinished,
        }
    }

    /// The content-derived facts, recomputed only when the tree mtime or the transcript's
    /// length moved.
    fn content_facts(&mut self, f: &RowFacts) -> &ContentFacts {
        let len = std::fs::metadata(&f.path).map(|m| m.len()).ok();
        let stale = self
            .content
            .get(&f.sid)
            .is_none_or(|c| c.at != f.tree_mtime || c.len != len);
        if stale {
            let a = adapter(f.agent);
            let pending: Vec<PendingTool> = inflight_tools_in_tail(f.agent, &f.path)
                .into_iter()
                .map(|t| PendingTool {
                    interactive: a.tool_is_interactive(&t.name),
                    waits_on_background: a.tool_waits_on_background(&t.name),
                    id: t.id,
                    name: t.name,
                    started: t.started,
                })
                .collect();
            let pulse = tail_pulse(a, &f.path);
            let ends_with_question = pulse
                .final_text
                .as_deref()
                .is_some_and(|t| a.ends_with_question(t));
            self.content.insert(
                f.sid.clone(),
                ContentFacts {
                    at: f.tree_mtime,
                    len,
                    pending,
                    last: pulse.last,
                    final_text: pulse.final_text,
                    asked: pulse.asked,
                    queued_prompt: pulse.queued_prompt,
                    last_tool_error: pulse.last_tool_error,
                    last_failure: pulse.last_failure,
                    ends_with_question,
                    writer: None,
                },
            );
        }
        self.content.get(&f.sid).expect("just inserted")
    }
}

/// A session whose process can't be known (#s1282), by its files.
#[derive(Clone, Copy)]
struct Unmatched {
    /// Seconds since the last dated record of its transcript or its sub-agents'.
    quiet_secs: u64,
    /// The turn is still open: a question to the person, a call or a queued prompt, or no word that ended
    /// it. Such a session is judged at any age.
    unfinished: bool,
}

/// How often herdr is asked while a session sits in one of its panes and a tick looked within
/// `HERDR_LOOKED`.
const HERDR_ASK: std::time::Duration = std::time::Duration::from_secs(2);

/// How recently a tick must have looked for herdr to be asked at the full pace: a page polls
/// every few seconds.
const HERDR_LOOKED: std::time::Duration = std::time::Duration::from_secs(30);

/// How many times slower herdr is asked after that. Twice `HERDR_ASK` and the longest ask
/// (`HERDR_STEP`) together stay inside `HERDR_FRESH`, so the answer a rare look meets stands.
const HERDR_SLOWER: u32 = 2;

/// How long herdr's last answer stands. A server that stopped answering (gone, hung, its socket
/// no longer this user's) leaves its sessions to the derivation after this.
const HERDR_FRESH: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a server is still asked after the last tick that wanted it. A tick runs only when
/// something reads the list, and with no page open that may be a program that reads it every
/// couple of minutes. At 30 s (#s1266) the asker had gone by the next such read, every tick met
/// the server anew with no answer, and a session herdr read working showed as stalled for as long
/// as no page was open. An ask costs about 7 ms of CPU (denali, 2026-12-24, herdr 0.9.5), so the
/// slower pace is about 0.2% of one core.
const HERDR_WANTED: std::time::Duration = std::time::Duration::from_secs(3600);

type HerdrRead = dyn Fn(&str) -> anyhow::Result<Vec<crate::control::HerdrPane>> + Send + Sync;

/// herdr's last answer for one server: its panes, and when the ask began, on the wall clock a
/// transcript's mtime is read on, so a session whose transcript moved after herdr looked is left
/// to the derivation (the newer evidence wins).
#[derive(Clone)]
pub(crate) struct HerdrAnswer {
    asked_at: SystemTime,
    got: Instant,
    panes: Vec<crate::control::HerdrPane>,
}

/// herdr's word on its panes' agents (#s238): one `herdr agent list` per server every
/// `HERDR_ASK`, on a thread of its own while a tick has wanted that server within `HERDR_WANTED`,
/// `HERDR_SLOWER` times slower once none has within `HERDR_LOOKED`.
/// The scan holds the state lock and a herdr step may take seconds (`HERDR_STEP`), so a tick
/// never asks: it takes the last answer while it is fresh, and the first tick that meets a server
/// has none yet and derives as before. One asker per server, and it alone forgets its server,
/// as it ends.
pub(crate) struct HerdrReader {
    read: Arc<HerdrRead>,
    servers: Arc<Mutex<HashMap<String, HerdrServer>>>,
    askers: std::sync::atomic::AtomicU64,
    every: std::time::Duration,
    fresh: std::time::Duration,
    wanted_for: std::time::Duration,
}

#[derive(Default)]
struct HerdrServer {
    /// The asker thread serving it, 0 for none.
    asker: u64,
    wanted: Option<Instant>,
    /// An ask has ended, well or not, since the monitor met the server (#s1266).
    asked: bool,
    answer: Option<HerdrAnswer>,
}

impl Default for HerdrReader {
    fn default() -> Self {
        Self::with(Arc::new(crate::control::herdr_agent_list))
    }
}

impl HerdrReader {
    fn with(read: Arc<HerdrRead>) -> Self {
        Self::timed(read, HERDR_ASK, HERDR_FRESH, HERDR_WANTED)
    }

    fn timed(
        read: Arc<HerdrRead>,
        every: std::time::Duration,
        fresh: std::time::Duration,
        wanted_for: std::time::Duration,
    ) -> Self {
        HerdrReader {
            read,
            servers: Arc::default(),
            askers: std::sync::atomic::AtomicU64::new(1),
            every,
            fresh,
            wanted_for,
        }
    }

    /// The server's last answer while it is fresh, starting its asker when it has none. A failed
    /// ask keeps the answer before it until that ages out.
    fn answer(&self, socket: &str) -> Option<HerdrAnswer> {
        let mut servers = self.servers.lock().unwrap_or_else(|e| e.into_inner());
        let server = servers.entry(socket.to_string()).or_default();
        server.wanted = Some(Instant::now());
        if server.asker == 0 {
            let id = self
                .askers
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            server.asker = id;
            let (read, servers, socket) =
                (self.read.clone(), self.servers.clone(), socket.to_string());
            let (every, wanted_for) = (self.every, self.wanted_for);
            let spawned = std::thread::Builder::new()
                .name("herdr-asker".into())
                .spawn(move || {
                    // However the asker ends — unwanted, or a read that panicked — it forgets its
                    // server, so the next tick that wants it starts another.
                    let _forget = ForgetOnExit {
                        servers: servers.clone(),
                        socket: socket.clone(),
                        id,
                    };
                    loop {
                        let asked_at = SystemTime::now();
                        let answer = read(&socket);
                        let mut all = servers.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(server) = all.get_mut(&socket).filter(|s| s.asker == id) else {
                            return;
                        };
                        server.asked = true;
                        if let Ok(panes) = answer {
                            server.answer = Some(HerdrAnswer {
                                asked_at,
                                got: Instant::now(),
                                panes,
                            });
                        }
                        let unread = server.wanted.map(|w| w.elapsed());
                        if unread.is_none_or(|t| t > wanted_for) {
                            return;
                        }
                        drop(all);
                        let looked = unread.is_some_and(|t| t <= HERDR_LOOKED);
                        std::thread::sleep(if looked { every } else { every * HERDR_SLOWER });
                    }
                });
            if spawned.is_err() {
                server.asker = 0;
            }
        }
        server
            .answer
            .as_ref()
            .filter(|a| a.got.elapsed() <= self.fresh)
            .cloned()
    }

    /// Whether the first ask of this server is still out: herdr has neither answered nor failed
    /// to since the monitor met it (#s1266). `HERDR_STEP` bounds it.
    fn first_ask_out(&self, socket: &str) -> bool {
        let servers = self.servers.lock().unwrap_or_else(|e| e.into_inner());
        servers
            .get(socket)
            .is_some_and(|s| s.asker != 0 && !s.asked)
    }
}

/// Removes an asker's server from the reader as the asker ends, unless a newer asker serves it.
struct ForgetOnExit {
    servers: Arc<Mutex<HashMap<String, HerdrServer>>>,
    socket: String,
    id: u64,
}

impl Drop for ForgetOnExit {
    fn drop(&mut self) {
        let mut all = self.servers.lock().unwrap_or_else(|e| e.into_inner());
        if all.get(&self.socket).is_some_and(|s| s.asker == self.id) {
            all.remove(&self.socket);
        }
    }
}

/// The verdict once herdr's status for the session's pane is heard (#s238). herdr draws the pane,
/// so it sees what the transcript cannot (a dialog open, a spinner running) and its status sets
/// the STATE over the derivation's INFERENCES; the derivation keeps the reason and detail that
/// agree with it, and otherwise the plainest reason for that state stands in. A wait the
/// derivation OBSERVED (a pending question or plan, the client's own wait) stands whatever herdr
/// says, herdr deciding it only when it agrees (`blocked`): the client said so itself, and a
/// herdr rule that missed its dialog must not hide a session that needs a person.
///
/// - `working` is busy: a derived busy reason stays (a tool and its name, a wait for the session's
///   own background work); the inferred permission wait on a named tool is that tool running;
///   anything else is thinking.
/// - `blocked` is a wait: a derived wait stays; a tool the derivation had running is that tool
///   awaiting permission; anything else a permission that names nothing. A wait for the session's
///   own background work (#s1226) is among those: it is never what waits on a person.
/// - `idle` and `done` (finished since the pane was last looked at) are idle: a derived idle
///   reason stays (a turn that ended on a question, an error or a failure still asks for a
///   person), except a stall, which is the derivation's guess at a turn that should be running;
///   and a workflow fleet stays busy, since its members run where herdr's screen does not show.
///   Anything else is done.
/// - `unknown`, or anything else, leaves the derivation as it is: `None`.
///
/// Whatever herdr decided is `Observed`.
pub(crate) fn herdr_decides(derived: &Verdict, status: &str) -> Option<Verdict> {
    use claude_replay_core::state::Confidence;
    let keep = |v: &Verdict| Verdict {
        confidence: Confidence::Observed,
        ..v.clone()
    };
    let seen = |state, reason, detail: &str| Verdict {
        state,
        reason,
        detail: detail.to_string(),
        confidence: Confidence::Observed,
    };
    if !matches!(status, "working" | "blocked" | "idle" | "done") {
        return None;
    }
    if derived.state == AgentState::Wait && derived.confidence == Confidence::Observed {
        // herdr agreeing (blocked) says so; disagreeing, it decides nothing.
        return (status == "blocked").then(|| derived.clone());
    }
    Some(match status {
        "working" => match (derived.state, derived.reason) {
            (AgentState::Busy, _) => keep(derived),
            (AgentState::Wait, StateReason::Permission) if !derived.detail.is_empty() => {
                seen(AgentState::Busy, StateReason::Tool, &derived.detail)
            }
            _ => seen(AgentState::Busy, StateReason::Thinking, ""),
        },
        "blocked" => match (derived.state, derived.reason) {
            (AgentState::Wait, _) => keep(derived),
            (AgentState::Busy, StateReason::Tool) => {
                seen(AgentState::Wait, StateReason::Permission, &derived.detail)
            }
            _ => seen(AgentState::Wait, StateReason::Permission, ""),
        },
        _ => match (derived.state, derived.reason) {
            (AgentState::Idle, StateReason::Stalled) => {
                seen(AgentState::Idle, StateReason::Done, "")
            }
            (AgentState::Idle, _) | (AgentState::Busy, StateReason::Fleet) => keep(derived),
            _ => seen(AgentState::Idle, StateReason::Done, ""),
        },
    })
}

fn first_line_snippet(t: &str) -> String {
    let line = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut s: String = line.chars().take(160).collect();
    if s.len() < line.len() {
        s.push('…');
    }
    s
}

pub(crate) fn rfc3339_now() -> String {
    rfc3339_from_epoch(epoch_now())
}

fn epoch_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Epoch seconds → `YYYY-MM-DDTHH:MM:SSZ`, no dependencies (civil-from-days,
/// the Hinnant algorithm).
pub(crate) fn rfc3339_from_epoch(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// One `ps` for the whole tick: pid → children as `(child_pid, age_secs)`.
fn ps_children() -> HashMap<u32, Vec<(u32, u64)>> {
    let mut map: HashMap<u32, Vec<(u32, u64)>> = HashMap::new();
    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid=,etime="])
        .output()
    else {
        return map;
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut it = line.split_whitespace();
        let (Some(pid), Some(ppid), Some(etime)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) else {
            continue;
        };
        // Unparseable reads as 0 (recent): the direction that keeps a session busy rather than
        // inventing a permission wait.
        map.entry(ppid)
            .or_default()
            .push((pid, parse_etime(etime).unwrap_or(0)));
    }
    map
}

/// `ps` etime (`[[dd-]hh:]mm:ss`, macOS and procps alike) → seconds; `None` when it does not
/// parse. Shared with the process table's start times (`index`, #s50), which must not guess.
pub(crate) fn parse_etime(s: &str) -> Option<u64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<u64> = rest
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let hms = match parts.as_slice() {
        [h, m, sec] => h * 3600 + m * 60 + sec,
        [m, sec] => m * 60 + sec,
        [sec] => *sec,
        _ => return None,
    };
    Some(days * 86400 + hms)
}

/// Whether `pid` has a DIRECT child younger than `max_age_secs` — the "a tool is
/// actually executing" fact of rule 5.
fn has_recent_child(table: &HashMap<u32, Vec<(u32, u64)>>, pid: u32, max_age_secs: u64) -> bool {
    table
        .get(&pid)
        .is_some_and(|kids| kids.iter().any(|(_, age)| *age <= max_age_secs))
}

fn append_events(path: &Path, events: &[StateEvent]) {
    if events.is_empty() {
        return;
    }
    // Rotate BEFORE appending, so a consumer tailing the live file sees a clean break.
    if std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > EVENTS_ROTATE_BYTES {
        let _ = std::fs::rename(path, path.with_extension("jsonl.1"));
    }
    use std::io::Write;
    let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    for e in events {
        if let Ok(line) = serde_json::to_string(e) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Atomic replace: consumers never observe a torn snapshot.
fn write_current(path: &Path, scanned_at: &str, sessions: &[serde_json::Value]) {
    let body = serde_json::json!({ "v": 1, "scanned_at": scanned_at, "sessions": sessions });
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cm-state-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The process number of a made-up session. A tick asks the real `ps` whether that process has a
    /// fresh child ("a tool is running"), so it is one no process can have: Linux ends at 4,194,304
    /// and macOS at 99,999, whose numbers go round every few minutes on a busy Mac (#s1420). It is
    /// positive as an `i32` too.
    const NO_PROCESS: u32 = 2_000_000_000;

    fn facts(sid: &str, path: &Path, pid: Option<u32>, quiet: u64) -> RowFacts {
        RowFacts {
            sid: sid.into(),
            agent: Agent::CLAUDE,
            path: path.to_path_buf(),
            cwd: Some("/w".into()),
            title: "t".into(),
            growing: false,
            quiet_secs: quiet,
            pid,
            term: None,
            pane: None,
            confirmed: false,
            named: false,
            parked: false,
            tree_mtime: std::fs::metadata(path).and_then(|m| m.modified()).ok(),
            app_runs: false,
            process_beside: false,
            wrote_lately: false,
        }
    }

    fn append(path: &Path, line: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// One session in Qoder's store, its records dated by their age in seconds. The store this machine
    /// has is out of reach while it lives: a session's sub-agents are looked for in the whole of it.
    struct Qoder {
        _env: crate::index::StateEnv,
        root: PathBuf,
        path: PathBuf,
        now: u64,
    }

    impl Qoder {
        /// A session whose prompt is `age` old and names `product`, or no client.
        fn new(tag: &str, product: impl Into<Option<&'static str>>, age: u64) -> Self {
            let root = scratch(tag);
            let q = Self {
                _env: crate::index::StateEnv::set(root.join("state")),
                path: root.join("s1.jsonl"),
                root,
                now: epoch_now(),
            };
            q.asks(product, age);
            q
        }
        /// The person's prompt, `age` old.
        fn asks(&self, product: impl Into<Option<&'static str>>, age: u64) {
            let at = self.at(age);
            let identity = product.into().map_or(String::new(), |p| {
                format!(r#""businessIdentity":{{"product":"{p}"}},"#)
            });
            self.write(&format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"count the terns"}}]}},{identity}"timestamp":"{at}"}}"#
            ));
        }
        fn at(&self, age: u64) -> String {
            rfc3339_from_epoch(self.now - age)
        }
        fn write(&self, line: &str) {
            append(&self.path, line);
        }
        /// The assistant's word, `age` old: a text, or a call of `name` left open.
        fn says(&self, stop: &str, content: &str, age: u64) {
            let at = self.at(age);
            self.write(&format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":{stop},"content":[{content}]}},"timestamp":"{at}"}}"#
            ));
        }
        fn calls(&self, name: &str, age: u64) {
            let input = if name == "AskUserQuestion" {
                r#"{"questions":[{"question":"Which cliff?"}]}"#
            } else {
                "{}"
            };
            let call = format!(
                r#"{{"type":"tool_use","id":"call_1_terns","name":"{name}","input":{input}}}"#
            );
            self.says(r#""tool_use""#, &call, age);
        }
        fn sub_agent_says(&self, age: u64) {
            let dir = self.root.join("s1/subagents");
            std::fs::create_dir_all(&dir).unwrap();
            let at = self.at(age);
            let line = format!(
                r#"{{"type":"assistant","isSidechain":true,"message":{{"role":"assistant","content":[{{"type":"text","text":"still counting"}}]}},"timestamp":"{at}"}}"#
            );
            append(&dir.join("agent-a1.jsonl"), &line);
        }
        fn row(&self, quiet: u64, app_runs: bool) -> RowFacts {
            RowFacts {
                agent: Agent::QODER,
                app_runs,
                ..facts("s1", &self.path, None, quiet)
            }
        }
        /// What a row says once its verdict has held.
        fn verdict(&self, row: &RowFacts) -> (AgentState, StateReason) {
            self.verdict_in(&mut StateTracker::default(), row)
        }
        /// The same, in a tracker that may have read the session before.
        fn verdict_in(&self, tr: &mut StateTracker, row: &RowFacts) -> (AgentState, StateReason) {
            for _ in 0..2 {
                tr.tick(&self.root, std::slice::from_ref(row));
            }
            let (verdict, _) = tr.current("s1").unwrap();
            (verdict.state, verdict.reason)
        }
    }

    impl Drop for Qoder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    const OVER: (AgentState, StateReason) = (AgentState::Idle, StateReason::Exited);
    const CUT_OFF: (AgentState, StateReason) = (AgentState::Idle, StateReason::ExitedMidWork);
    const QUIET: (AgentState, StateReason) = (AgentState::Idle, StateReason::Quiet);

    /// #s1282: a session the Qoder desktop app wrote, matched to no process while the app runs, is
    /// judged by its files, and by rule 1 once the app is closed. Each case is one ending of the
    /// transcript, how long it has been quiet, and what the row says with the app running and closed.
    #[test]
    fn a_desktop_app_s_session_is_judged_by_its_files_while_the_app_runs() {
        use AgentState::{Busy, Idle, Wait};
        type Ending = fn(&Qoder, u64);
        let question: Ending = |q, age| q.calls("AskUserQuestion", age);
        let command: Ending = |q, age| q.calls("Bash", age);
        let mid_answer: Ending =
            |q, age| q.says("null", r#"{"type":"text","text":"Counting."}"#, age);
        let answer: Ending = |q, age| {
            q.says(
                r#""end_turn""#,
                r#"{"type":"text","text":"Forty terns."}"#,
                age,
            )
        };
        let stop: Ending = |q, age| {
            q.says("null", r#"{"type":"text","text":"Counting."}"#, age + 1);
            let at = q.at(age);
            q.write(&format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}},"timestamp":"{at}"}}"#
            ));
        };
        let error: Ending = |q, age| {
            let at = q.at(age);
            q.write(&format!(
                r#"{{"type":"assistant","isApiErrorMessage":true,"error":"unknown","message":{{"role":"assistant","model":"<synthetic>","stop_reason":null,"content":[{{"type":"text","text":"API Error: no answer in this fixture."}}]}},"timestamp":"{at}"}}"#
            ));
        };
        let prompt_only: Ending = |_, _| {};
        let cases = [
            (
                "a question",
                question,
                30,
                (Wait, StateReason::Question),
                CUT_OFF,
            ),
            (
                "a question over lunch",
                question,
                7200,
                (Wait, StateReason::Question),
                OVER,
            ),
            ("a command", command, 30, (Busy, StateReason::Tool), CUT_OFF),
            (
                "a long command",
                command,
                590,
                (Busy, StateReason::Tool),
                CUT_OFF,
            ),
            ("a command past ten minutes", command, 601, QUIET, CUT_OFF),
            ("a command past the hour", command, 3660, QUIET, OVER),
            ("a command hours ago", command, 7200, QUIET, OVER),
            (
                "a prompt",
                prompt_only,
                30,
                (Busy, StateReason::Starting),
                OVER,
            ),
            (
                "mid-answer",
                mid_answer,
                30,
                (Busy, StateReason::Thinking),
                OVER,
            ),
            ("a prompt, past ten minutes", prompt_only, 601, QUIET, OVER),
            ("mid-answer, past ten minutes", mid_answer, 601, QUIET, OVER),
            ("mid-answer past the hour", mid_answer, 3660, QUIET, OVER),
            ("an answer", answer, 30, (Idle, StateReason::Done), OVER),
            (
                "an answer, past ten minutes",
                answer,
                601,
                (Idle, StateReason::Done),
                OVER,
            ),
            ("an answer past the hour", answer, 3660, OVER, OVER),
            ("a stop", stop, 5, OVER, OVER),
            ("a stop past the hour", stop, 3660, OVER, OVER),
            ("an error", error, 30, (Idle, StateReason::Failed), OVER),
            (
                "an error, past ten minutes",
                error,
                601,
                (Idle, StateReason::Failed),
                OVER,
            ),
        ];
        for (i, (what, end, quiet, running, closed)) in cases.into_iter().enumerate() {
            let q = Qoder::new(&format!("app-{i}"), "app", quiet);
            end(&q, quiet);
            assert_eq!(
                q.verdict(&q.row(quiet, true)),
                running,
                "{what}, app running"
            );
            assert_eq!(
                q.verdict(&q.row(quiet, false)),
                closed,
                "{what}, app closed"
            );
            // The app's own process, matched by its folder alone, says nothing of the session.
            let matched = RowFacts {
                pid: Some(std::process::id()),
                ..q.row(quiet, true)
            };
            assert_eq!(q.verdict(&matched), running, "{what}, its process matched");
        }
    }

    /// #s1282: a sub-agent alone writing keeps its session working, by its records' dates: with the
    /// session's own transcript still for 15 minutes, and for longer than an hour. Once its records go
    /// quiet, whatever its file time says, so does the session (#s1286), and the row's time is the
    /// sub-agent's last record.
    #[test]
    fn a_sub_agent_alone_writing_keeps_a_desktop_app_s_session_working() {
        let working = (AgentState::Busy, StateReason::Tool);
        for (quiet, sub_agent, says) in [
            (900, 20, working),
            (5400, 20, working),
            (900, 700, QUIET),
            (5400, 4000, QUIET),
        ] {
            let q = Qoder::new("app-sub", "app", quiet);
            q.calls("Agent", quiet);
            q.sub_agent_says(sub_agent);
            let row = q.row(quiet, true);
            assert_eq!(
                q.verdict(&row),
                says,
                "still {quiet} s, sub-agent {sub_agent} s"
            );
            assert_ne!(q.verdict(&q.row(quiet, false)), working, "app closed");
            let mut tr = StateTracker::default();
            q.verdict_in(&mut tr, &row);
            let last = (says == QUIET).then(|| q.now - sub_agent);
            assert_eq!(
                tr.last_record("s1"),
                last,
                "still {quiet} s, sub-agent {sub_agent} s"
            );
            assert_eq!(
                tr.background_moved("s1"),
                None,
                "it waits on no background work"
            );
        }
        // #s1300: with no call open, the turn at half an answer or its prompt not taken up yet, the
        // sub-agent's records count as well. A turn that ended is judged by its own end.
        let thinking = (AgentState::Busy, StateReason::Thinking);
        let starting = (AgentState::Busy, StateReason::Starting);
        let done = (AgentState::Idle, StateReason::Done);
        for (stop, sub_agent, says) in [
            (Some("null"), 20, thinking),
            (Some("null"), 700, QUIET),
            (None, 20, starting),
            (None, 700, QUIET),
            (Some(r#""end_turn""#), 20, done),
        ] {
            let q = Qoder::new("app-sub-no-call", "app", 900);
            if let Some(stop) = stop {
                q.says(stop, r#"{"type":"text","text":"Counting."}"#, 900);
            }
            q.sub_agent_says(sub_agent);
            let what = format!("no call open, stop {stop:?}, sub-agent {sub_agent} s");
            let row = q.row(900, true);
            let mut tr = StateTracker::default();
            assert_eq!(q.verdict_in(&mut tr, &row), says, "{what}");
            let last = (says == QUIET).then(|| q.now - sub_agent);
            assert_eq!(tr.last_record("s1"), last, "{what}");
        }
        // The next tick reads what the sub-agent wrote since the last.
        let q = Qoder::new("app-sub-next", "app", 900);
        q.calls("Agent", 900);
        q.sub_agent_says(700);
        let mut tr = StateTracker::default();
        tr.tick(&q.root, &[q.row(900, true)]);
        assert_eq!(tr.current("s1").unwrap().0.reason, StateReason::Quiet);
        q.sub_agent_says(2);
        for _ in 0..2 {
            tr.tick(&q.root, &[q.row(900, true)]);
        }
        assert_eq!(tr.current("s1").unwrap().0.reason, StateReason::Tool);
        assert_eq!(
            tr.last_record("s1"),
            None,
            "at work again, it has no such time"
        );
    }

    /// #s1286: a session goes quiet in one event, which says so to the programs that follow
    /// `events.jsonl`, and none more is written while it stays quiet. A monitor that starts finds it so
    /// and writes none, as for a session that is over.
    #[test]
    fn a_session_that_goes_quiet_is_told_once() {
        let q = Qoder::new("app-quiet-events", "app", 601);
        q.calls("Bash", 601);
        let reasons = || -> Vec<String> {
            std::fs::read_to_string(q.root.join("state/events.jsonl"))
                .unwrap_or_default()
                .lines()
                .map(|l| {
                    serde_json::from_str::<serde_json::Value>(l).unwrap()["reason"].to_string()
                })
                .collect()
        };
        let mut started = StateTracker::default();
        started.tick(&q.root, &[q.row(601, true)]);
        assert_eq!(started.current("s1").unwrap().0.reason, StateReason::Quiet);
        assert_eq!(reasons(), Vec::<String>::new());
        let mut follows = StateTracker::default();
        q.verdict_in(&mut follows, &q.row(500, true));
        for quiet in [601, 660, 4000] {
            follows.tick(&q.root, &[q.row(quiet, true)]);
            assert_eq!(
                follows.last_record("s1"),
                Some(q.now - 601),
                "quiet {quiet} s"
            );
        }
        assert_eq!(reasons(), [r#""tool""#, r#""quiet""#]);
    }

    /// #s1282: the Qoder CLI writes into the same store and has a process of its own for each session,
    /// so with the app running beside it a session it wrote with no process is still over, and one
    /// with a process is that process's: a quiet call with no child is a guessed permission wait.
    #[test]
    fn a_cli_session_beside_the_running_app_keeps_rule_1() {
        let q = Qoder::new("app-cli", "cli", 30);
        q.calls("Bash", 30);
        assert_eq!(q.verdict(&q.row(30, true)), CUT_OFF);
        // Nor is the app's own process its, when its folder alone matches it.
        let matched = RowFacts {
            pid: Some(std::process::id()),
            ..q.row(30, true)
        };
        assert_eq!(q.verdict(&matched), CUT_OFF);
        // This process has no child of its own, so the call reads as waiting for a person.
        let live = RowFacts {
            pid: Some(u32::MAX),
            ..q.row(30, false)
        };
        assert_eq!(
            q.verdict(&live),
            (AgentState::Wait, StateReason::Permission)
        );
    }

    /// #s1296: a session beside a process that may be its own is judged by its files as the app's are,
    /// whichever client wrote it and whether or not the app runs: never cut off, never said to wait for a
    /// permission, and quiet after ten minutes. With no such process it is what it was.
    #[test]
    fn a_session_a_process_beside_it_may_run_is_judged_by_its_files() {
        use AgentState::{Busy, Idle, Wait};
        let cases = [
            (None, "Bash", 30, (Busy, StateReason::Tool), CUT_OFF),
            (Some("cli"), "Bash", 30, (Busy, StateReason::Tool), CUT_OFF),
            (Some("cli"), "Bash", 601, QUIET, CUT_OFF),
            (Some("cli"), "Bash", 7200, QUIET, OVER),
            (
                Some("cli"),
                "AskUserQuestion",
                601,
                (Wait, StateReason::Question),
                CUT_OFF,
            ),
            (Some("cli"), "", 30, (Idle, StateReason::Done), OVER),
        ];
        for (i, (product, call, quiet, beside, alone)) in cases.into_iter().enumerate() {
            let q = Qoder::new(&format!("beside-{i}"), product, quiet);
            if call.is_empty() {
                let text = r#"{"type":"text","text":"Forty terns."}"#;
                q.says(r#""end_turn""#, text, quiet);
            } else {
                q.calls(call, quiet);
            }
            let case = format!("{product:?}, {call:?}, {quiet} s");
            for app_runs in [false, true] {
                let row = RowFacts {
                    process_beside: true,
                    ..q.row(quiet, app_runs)
                };
                assert_eq!(q.verdict(&row), beside, "{case}, app runs: {app_runs}");
            }
            assert_eq!(q.verdict(&q.row(quiet, false)), alone, "{case}, alone");
        }
    }

    /// #s1282: a transcript that doesn't say which client wrote it reads as it did before its calls were
    /// known: over, in the plain word, whatever is open in it, and with the app's own process matched by
    /// its folder it is never said to wait. With the app closed its open call was cut off.
    #[test]
    fn a_session_that_does_not_say_who_wrote_it_is_never_said_to_need_someone() {
        for (i, call) in ["Bash", "AskUserQuestion"].into_iter().enumerate() {
            for quiet in [30, 601, 7200] {
                let q = Qoder::new(&format!("app-unsaid-{i}-{quiet}"), None, quiet);
                q.calls(call, quiet);
                let row = q.row(quiet, true);
                assert_eq!(q.verdict(&row), OVER, "{call}, {quiet} s");
                if quiet == 30 {
                    assert_eq!(q.verdict(&q.row(quiet, false)), CUT_OFF, "{call}, closed");
                    let matched = RowFacts {
                        pid: Some(std::process::id()),
                        ..row
                    };
                    assert_eq!(
                        q.verdict(&matched),
                        (AgentState::Busy, StateReason::Starting),
                        "{call}, the app's process matched"
                    );
                }
            }
        }
    }

    /// #s1282: a session begun in the CLI and taken up in the app is the app's from that prompt on, for a
    /// tracker that knew it as the CLI's.
    #[test]
    fn a_cli_session_taken_up_in_the_app_is_judged_by_its_files() {
        let q = Qoder::new("app-taken-up", "cli", 300);
        q.calls("Bash", 300);
        let mut tr = StateTracker::default();
        assert_eq!(q.verdict_in(&mut tr, &q.row(300, true)), CUT_OFF);
        q.asks("app", 20);
        q.calls("Bash", 20);
        assert_eq!(
            q.verdict_in(&mut tr, &q.row(20, true)),
            (AgentState::Busy, StateReason::Tool)
        );
    }

    /// #s1282: a file touched after its last dated record is not work: an answer stays done.
    #[test]
    fn a_file_s_time_alone_does_not_put_a_desktop_app_s_session_to_work() {
        let q = Qoder::new("app-touched", "app", 300);
        q.says(
            r#""end_turn""#,
            r#"{"type":"text","text":"Forty terns."}"#,
            300,
        );
        let mut row = RowFacts {
            growing: true,
            ..q.row(300, true)
        };
        assert_eq!(q.verdict(&row), (AgentState::Idle, StateReason::Done));
        row.wrote_lately = true;
        assert_eq!(q.verdict(&row), (AgentState::Busy, StateReason::Thinking));
    }

    /// #252 end to end — a session whose workflow fleet is still running is BUSY, read off
    /// the real journal on disk rather than a synthesised signal. The launching turn has ENDED
    /// and nothing is pending, which is exactly the shape that used to read `Done`.
    #[test]
    fn a_live_fleet_keeps_the_session_busy() {
        let root = scratch("fleet");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"fan it out"}]},"timestamp":"2026-08-14T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Launched the run."}]},"timestamp":"2026-08-14T10:00:05Z"}"#, "\n",
        )).unwrap();

        // No journal yet: the launching turn ended and nothing is pending, so this is `Done`.
        // `current.json` is the full picture every tick; `events.jsonl` only records CHANGES,
        // so the snapshot is what a state assertion should read.
        let verdict = |root: &Path| -> (String, String) {
            let cur: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
            )
            .unwrap();
            (
                cur["sessions"][0]["state"].as_str().unwrap_or("?").into(),
                cur["sessions"][0]["reason"].as_str().unwrap_or("?").into(),
            )
        };

        let mut tr = StateTracker::default();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 6)]);
        assert_eq!(
            verdict(&root),
            ("idle".to_string(), "done".to_string()),
            "the shape of the bug: a launched fleet leaves the parent looking finished"
        );

        // Now the run's journal says two members STARTED and neither has returned.
        let runs = root.join("s1/subagents/workflows/wf_1");
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(
            runs.join("journal.jsonl"),
            concat!(
                r#"{"type":"launched"}"#,
                "\n",
                r#"{"type":"started","agentId":"a1","label":"find:one","phase":"Find"}"#,
                "\n",
                r#"{"type":"started","agentId":"a2","label":"find:two","phase":"Find"}"#,
                "\n",
            ),
        )
        .unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 900)]);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 901)]);
        assert_eq!(
            verdict(&root),
            ("busy".to_string(), "fleet".to_string()),
            "…and with members running it is busy — note the 900s of quiet, which without this \
             would have aged the session into `Stalled`, i.e. into the BLOCKED bucket"
        );

        // A member returning ends it: the run is over and the session is idle again.
        std::fs::write(
            runs.join("journal.jsonl"),
            concat!(
                r#"{"type":"launched"}"#,
                "\n",
                r#"{"type":"started","agentId":"a1","label":"find:one","phase":"Find"}"#,
                "\n",
                r#"{"type":"started","agentId":"a2","label":"find:two","phase":"Find"}"#,
                "\n",
                r#"{"type":"result","agentId":"a1","result":"done one"}"#,
                "\n",
                r#"{"type":"result","agentId":"a2","result":"done two"}"#,
                "\n",
            ),
        )
        .unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 902)]);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 903)]);
        assert_eq!(
            verdict(&root).1,
            "done",
            "every member returned, so the fleet no longer holds the session busy"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s365: the same worker where the scan's window opens inside the blob, so the blob's head
    /// is out of sight and its ids read as lines of their own. It still died of nothing, and one
    /// cut off mid-call past such a blob reads as that call alone.
    #[test]
    fn a_window_opening_inside_a_blob_leaves_exited_and_exited_mid_work_as_they_are() {
        let transcript = |last: &str| {
            let pad = "x".repeat(1_000);
            let room = "y".repeat(261_000);
            format!(
                concat!(
                    r#"{{"type":"user","entrypoint":"sdk-cli","message":{{"role":"user","content":"run the brief"}},"timestamp":"2026-10-30T01:00:00Z"}}"#,
                    "\n",
                    r#"{{"type":"assistant","entrypoint":"sdk-cli","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"toolu_a","name":"Bash","input":{{"command":"make"}}}}]}},"timestamp":"2026-10-30T01:00:05Z"}}"#,
                    "\n",
                    r#"{{"type":"user","entrypoint":"sdk-cli","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_a","content":"ok"}}]}},"timestamp":"2026-10-30T01:00:30Z"}}"#,
                    "\n",
                    r#"{{"type":"api-request-blob","sessionId":"s1","hash":"h1","message":{{"role":"assistant","content":[{{"type":"text","text":"{pad}"}},{{"type":"tool_use","id":"toolu_a","name":"Bash","input":{{"command":"make"}}}}]}}}}"#,
                    "\n",
                    r#"{{"type":"user","entrypoint":"sdk-cli","message":{{"role":"user","content":"{room}"}},"timestamp":"2026-10-30T01:00:35Z"}}"#,
                    "\n",
                    "{last}\n",
                ),
                pad = pad,
                room = room,
                last = last,
            )
        };
        let root = scratch("cut-blob");
        let write = |name: &str, last: &str| {
            let text = transcript(last);
            let edge = text.len() - 262_144;
            let blob = text.find("api-request-blob").unwrap();
            assert!(blob < edge, "the blob's head lies outside the window");
            assert!(
                edge < blob + text[blob..].find("\"toolu_a\"").unwrap(),
                "the blob's ids lie inside it"
            );
            let path = root.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let finished = write(
            "s1.jsonl",
            r#"{"type":"assistant","entrypoint":"sdk-cli","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"worker result: success"}]},"timestamp":"2026-10-30T01:00:40Z"}"#,
        );
        let cut_off = write(
            "s2.jsonl",
            r#"{"type":"assistant","entrypoint":"sdk-cli","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_b","name":"Read","input":{"file_path":"x"}}]},"timestamp":"2026-10-30T01:00:40Z"}"#,
        );

        let mut tr = StateTracker::default();
        tr.tick(
            &root,
            &[
                facts("s1", &finished, None, 900),
                facts("s2", &cut_off, None, 900),
            ],
        );
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        let row = |sid: &str| -> (String, String, String) {
            let s = cur["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["sid"] == sid)
                .unwrap_or_else(|| panic!("{sid} in the snapshot: {cur}"));
            let field = |k: &str| s[k].as_str().unwrap_or("?").to_string();
            (field("state"), field("reason"), field("detail"))
        };
        assert_eq!(
            row("s1"),
            ("idle".to_string(), "exited".to_string(), String::new()),
            "a worker that finished and exited died of nothing"
        );
        assert_eq!(
            row("s2"),
            (
                "idle".to_string(),
                "exited-mid-work".to_string(),
                "exited with Read pending".to_string()
            ),
            "the one call on a whole line, not the blob's"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s329: a `claude -p` worker that finished (its last turn `end_turn`) and exited reads
    /// `idle · exited`, though its tail's first whole line is the client's copy of a call whose
    /// result lies before the window: the blob is written after the result, so it once read as a
    /// call still running and the worker as `exited-mid-work`. A worker cut off mid-call still
    /// reads that way.
    #[test]
    fn a_finished_one_shot_exited_and_one_cut_off_mid_call_exited_mid_work() {
        let root = scratch("one-shot");
        let finished = root.join("s1.jsonl");
        std::fs::write(&finished, format!(
            concat!(
                r#"{{"type":"user","entrypoint":"sdk-cli","message":{{"role":"user","content":"run the brief"}},"timestamp":"2026-10-30T01:00:00Z"}}"#, "\n",
                r#"{{"type":"assistant","entrypoint":"sdk-cli","message":{{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{{"type":"tool_use","id":"toolu_a","name":"Bash","input":{{"command":"make"}}}}]}},"timestamp":"2026-10-30T01:00:05Z"}}"#, "\n",
                r#"{{"type":"user","entrypoint":"sdk-cli","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_a","content":"{out}"}}]}},"timestamp":"2026-10-30T01:00:30Z"}}"#, "\n",
                r#"{{"type":"api-request-blob","sessionId":"s1","hash":"h1","message":{{"role":"assistant","content":[{{"type":"tool_use","id":"toolu_a","name":"Bash","input":{{"command":"make"}}}}]}}}}"#, "\n",
                r#"{{"type":"api-request","sessionId":"s1","id":"q1","keep":2,"tail":["h1"]}}"#, "\n",
                r#"{{"type":"assistant","entrypoint":"sdk-cli","message":{{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{{"type":"text","text":"worker result: success"}}]}},"timestamp":"2026-10-30T01:00:40Z"}}"#, "\n",
                r#"{{"type":"last-prompt","sessionId":"s1","lastPrompt":"run the brief"}}"#, "\n",
            ),
            // Past the scan's 256 KiB, so the window's edge falls inside the result.
            out = "x".repeat(300_000),
        ))
        .unwrap();
        let cut_off = root.join("s2.jsonl");
        std::fs::write(&cut_off, concat!(
            r#"{"type":"user","entrypoint":"sdk-cli","message":{"role":"user","content":"run the brief"},"timestamp":"2026-10-30T01:00:00Z"}"#, "\n",
            r#"{"type":"assistant","entrypoint":"sdk-cli","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"make"}}]},"timestamp":"2026-10-30T01:00:05Z"}"#, "\n",
        ))
        .unwrap();

        let mut tr = StateTracker::default();
        tr.tick(
            &root,
            &[
                facts("s1", &finished, None, 900),
                facts("s2", &cut_off, None, 900),
            ],
        );
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        let row = |sid: &str| -> (String, String, String) {
            let s = cur["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["sid"] == sid)
                .unwrap_or_else(|| panic!("{sid} in the snapshot: {cur}"));
            let field = |k: &str| s[k].as_str().unwrap_or("?").to_string();
            (field("state"), field("reason"), field("detail"))
        };
        assert_eq!(
            row("s1"),
            ("idle".to_string(), "exited".to_string(), String::new()),
            "a worker that finished and exited died of nothing"
        );
        assert_eq!(
            row("s2"),
            (
                "idle".to_string(),
                "exited-mid-work".to_string(),
                "exited with Bash pending".to_string()
            ),
            "a worker cut off mid-call still needs a look"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1101 end to end: a live session whose tail ends on a `call-started` (client 2.1.349),
    /// the call's own record not written yet, reads `busy · tool · Bash` while it sits inside the
    /// stall window, past the permission threshold, with no child. Without the scan reading it, the
    /// call's record alone, with no child, read as a permission wait.
    #[test]
    fn a_started_call_reads_as_that_tool_running() {
        let root = scratch("call-started");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","sessionId":"s1","uuid":"u1","message":{"role":"user","content":"build it"},"timestamp":"2026-12-17T01:00:00Z"}"#, "\n",
            r#"{"type":"call-started","sessionId":"s1","timestamp":"2026-12-17T01:00:05.057Z","toolUseId":"toolu_cs","name":"Bash","input":{"command":"cargo build","description":"Build"},"promptUuid":"u1","lastRowUuid":"u1"}"#, "\n",
        ))
        .unwrap();
        let mut tr = StateTracker::default();
        // Five minutes quiet: past the permission threshold, inside the stall window.
        let f = facts("s1", &t, Some(NO_PROCESS), 300);
        tr.tick(&root, std::slice::from_ref(&f));
        tr.tick(&root, std::slice::from_ref(&f));
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        let s = &cur["sessions"][0];
        assert_eq!(
            (
                s["state"].as_str(),
                s["reason"].as_str(),
                s["detail"].as_str()
            ),
            (Some("busy"), Some("tool"), Some("Bash")),
            "{cur}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1222 end to end: a live session in Claude Code's Yield (client 2.1.356), which waits for the
    /// session's own background work and writes no `call-started`, reads `busy · background-work`
    /// (#s1226), naming no tool, past the permission threshold and past the stall window (1,882 quiet
    /// seconds, the longest measured), with no child; the state files carry that word. What the
    /// adapter says of the call travels with it: a Bash waiting beside a Yield is still the
    /// permission wait, by its own name, and an hour's quiet ends it.
    #[test]
    fn a_session_waiting_in_a_yield_reads_busy() {
        let root = scratch("yield");
        let write = |sid: &str, calls: &[&str]| {
            let t = root.join(format!("{sid}.jsonl"));
            let mut text = String::from(concat!(
                r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"count the terns"},"timestamp":"2026-12-22T01:00:00Z"}"#,
                "\n",
                r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_bg","name":"Bash","input":{"command":"count-terns","run_in_background":true}}]},"timestamp":"2026-12-22T01:00:02Z"}"#,
                "\n",
                r#"{"type":"user","uuid":"u2","parentUuid":"a1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"Command running in background"}]},"timestamp":"2026-12-22T01:00:03Z"}"#,
                "\n",
            ));
            for call in calls {
                text.push_str(call);
                text.push('\n');
            }
            std::fs::write(&t, text).unwrap();
            t
        };
        let yielded = r#"{"type":"assistant","uuid":"a2","parentUuid":"u2","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_y","name":"Yield","input":{}}]},"timestamp":"2026-12-22T01:00:05Z"}"#;
        let bash = r#"{"type":"assistant","uuid":"a3","parentUuid":"a2","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"count-gulls"}}]},"timestamp":"2026-12-22T01:00:05Z"}"#;
        let alone = write("alone", &[yielded]);
        let beside = write("beside", &[yielded, bash]);
        let mut tr = StateTracker::default();
        let rows = [
            facts("alone", &alone, Some(NO_PROCESS), 1_882),
            facts("beside", &beside, Some(NO_PROCESS), 25),
        ];
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        let read = |tr: &StateTracker, sid: &str| {
            let (v, _) = tr.current(sid).expect("published");
            (v.state, v.reason, v.detail.clone())
        };
        assert_eq!(
            read(&tr, "alone"),
            (AgentState::Busy, StateReason::BackgroundWork, String::new()),
            "a Yield waits for the session's own work, not for a person"
        );
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        let events = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        let event = events
            .lines()
            .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
            .find(|e| e["sid"] == "alone")
            .expect("its event");
        for said in [&cur["sessions"][0], &event] {
            assert_eq!(
                (said["state"].as_str(), said["reason"].as_str()),
                (Some("busy"), Some("background-work")),
                "{said}"
            );
        }
        assert_eq!(
            read(&tr, "beside"),
            (
                AgentState::Wait,
                StateReason::Permission,
                "Bash".to_string()
            ),
            "the Bash beside it is what waits"
        );
        // Its result lost and its turn never ended: an hour's quiet with no child ends it, as a
        // stall.
        let rows = [facts("alone", &alone, Some(NO_PROCESS), 3_600)];
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            read(&tr, "alone"),
            (AgentState::Idle, StateReason::Stalled, String::new())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The published row of a session whose tail is a Yield with no result (#s1222), then `after`,
    /// 300 seconds quiet, with a live process.
    fn after_a_lost_yield(tag: &str, after: &[&str]) -> (AgentState, StateReason, String) {
        let root = scratch(tag);
        let t = root.join("s1.jsonl");
        let mut text = String::from(concat!(
            r#"{"type":"user","sessionId":"s1","uuid":"u1","message":{"role":"user","content":"count the terns"},"timestamp":"2026-12-22T01:00:00Z"}"#,
            "\n",
            r#"{"type":"assistant","sessionId":"s1","uuid":"a1","parentUuid":"u1","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_lost","name":"Yield","input":{}}]},"timestamp":"2026-12-22T01:00:05Z"}"#,
            "\n",
        ));
        for line in after {
            text.push_str(line);
            text.push('\n');
        }
        std::fs::write(&t, text).unwrap();
        let mut tr = StateTracker::default();
        let f = facts("s1", &t, Some(NO_PROCESS), 300);
        tr.tick(&root, std::slice::from_ref(&f));
        tr.tick(&root, std::slice::from_ref(&f));
        let (v, _) = tr.current("s1").expect("published");
        let row = (v.state, v.reason, v.detail.clone());
        let _ = std::fs::remove_dir_all(&root);
        row
    }

    const RESUMED: &str = r#"{"type":"user","sessionId":"s1","uuid":"u2","message":{"role":"user","content":"go on"},"timestamp":"2026-12-22T01:20:00Z"}"#;
    const ENDED: &str = r#"{"type":"assistant","sessionId":"s1","uuid":"a2","parentUuid":"u2","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Forty terns."}]},"timestamp":"2026-12-22T01:20:04Z"}"#;

    /// #s1222: a wait cannot outlast the turn it was made in. A Yield that never got its result (the
    /// process killed and resumed into the same file), then a turn that ended: the session sits at
    /// its prompt and reads `idle · done`, not `busy · background-work`.
    #[test]
    fn a_yield_with_a_turn_end_after_it_is_done() {
        assert_eq!(
            after_a_lost_yield("yield-ended", &[RESUMED, ENDED]),
            (
                AgentState::Idle,
                StateReason::Done,
                "Forty terns.".to_string()
            )
        );
    }

    /// #s1222: a turn begun after that end is judged by what it holds alone: a prompt with no
    /// answer yet is starting, and a Yield of its own is a wait again.
    #[test]
    fn a_new_turn_after_a_lost_yield_is_judged_alone() {
        let prompt = r#"{"type":"user","sessionId":"s1","uuid":"u3","parentUuid":"a2","message":{"role":"user","content":"and the gulls"},"timestamp":"2026-12-22T01:30:00Z"}"#;
        let again = r#"{"type":"assistant","sessionId":"s1","uuid":"a3","parentUuid":"u3","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_live","name":"Yield","input":{}}]},"timestamp":"2026-12-22T01:30:05Z"}"#;
        assert_eq!(
            after_a_lost_yield("yield-new-turn", &[RESUMED, ENDED, prompt]),
            (AgentState::Busy, StateReason::Starting, String::new())
        );
        assert_eq!(
            after_a_lost_yield("yield-new-yield", &[RESUMED, ENDED, prompt, again]),
            (AgentState::Busy, StateReason::BackgroundWork, String::new())
        );
    }

    /// #s1222, a guard: a Yield whose turn has not ended is still the wait it was made for.
    #[test]
    fn a_yield_whose_turn_has_not_ended_reads_busy() {
        assert_eq!(
            after_a_lost_yield("yield-open", &[]),
            (AgentState::Busy, StateReason::BackgroundWork, String::new())
        );
    }

    /// #s1226: a Yield made while a tool's verdict stands is a change of reason, so it is published
    /// after one stable tick, as any busy reason is: the tool's name goes, one event says so, and
    /// the ticks after it write nothing more.
    #[test]
    fn a_yield_after_a_running_tool_publishes_the_wait_and_drops_the_tools_name() {
        let root = scratch("yield-after-tool");
        let t = root.join("s1.jsonl");
        let mut text = String::from(concat!(
            r#"{"type":"user","sessionId":"s1","uuid":"u1","message":{"role":"user","content":"count the terns"},"timestamp":"2026-12-22T01:00:00Z"}"#,
            "\n",
            r#"{"type":"assistant","sessionId":"s1","uuid":"a1","parentUuid":"u1","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"count-terns"}}]},"timestamp":"2026-12-22T01:00:02Z"}"#,
            "\n",
        ));
        std::fs::write(&t, &text).unwrap();
        let mut tr = StateTracker::default();
        let read = |tr: &StateTracker| {
            let (v, _) = tr.current("s1").expect("published");
            (v.reason, v.detail.clone())
        };
        let events = || {
            std::fs::read_to_string(root.join("state/events.jsonl"))
                .unwrap()
                .lines()
                .count()
        };
        for _ in 0..2 {
            tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        }
        assert_eq!(read(&tr), (StateReason::Tool, "Bash".to_string()));
        assert_eq!(events(), 1);

        text.push_str(concat!(
            r#"{"type":"user","sessionId":"s1","uuid":"u2","parentUuid":"a1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_b","content":"Command running in background"}]},"timestamp":"2026-12-22T01:00:03Z"}"#,
            "\n",
            r#"{"type":"assistant","sessionId":"s1","uuid":"a2","parentUuid":"u2","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_y","name":"Yield","input":{}}]},"timestamp":"2026-12-22T01:00:05Z"}"#,
            "\n",
        ));
        std::fs::write(&t, &text).unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        assert_eq!(
            read(&tr),
            (StateReason::Tool, "Bash".to_string()),
            "one tick is not steady yet"
        );
        for _ in 0..3 {
            tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        }
        assert_eq!(read(&tr), (StateReason::BackgroundWork, String::new()));
        assert_eq!(events(), 2, "one event for the change, none after it");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1101 review, end to end: a started call that never got its result, the session taken up
    /// again and its turn ended after it, sits at an idle prompt. It reads `idle · done`, as the
    /// session read before the record existed, never `busy · tool · Bash` until 256 KiB of tail
    /// pass the record by. The call's own record (`stop_reason: tool_use`) ends nothing.
    #[test]
    fn a_started_call_with_a_turn_end_after_it_is_done() {
        let root = scratch("call-started-ended");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","sessionId":"s1","uuid":"u1","message":{"role":"user","content":"build it"},"timestamp":"2026-12-17T01:00:00Z"}"#, "\n",
            r#"{"type":"call-started","sessionId":"s1","timestamp":"2026-12-17T01:00:05.057Z","toolUseId":"toolu_lost","name":"Bash","input":{"command":"cargo build"},"promptUuid":"u1","lastRowUuid":"u1"}"#, "\n",
            r#"{"type":"assistant","sessionId":"s1","uuid":"a1","parentUuid":"u1","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_lost","name":"Bash","input":{"command":"cargo build"}}]},"timestamp":"2026-12-17T01:00:05Z"}"#, "\n",
            r#"{"type":"user","sessionId":"s1","uuid":"u2","message":{"role":"user","content":"go on"},"timestamp":"2026-12-17T01:20:00Z"}"#, "\n",
            r#"{"type":"assistant","sessionId":"s1","uuid":"a2","parentUuid":"u2","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Built."}]},"timestamp":"2026-12-17T01:20:04Z"}"#, "\n",
        ))
        .unwrap();
        let mut tr = StateTracker::default();
        let f = facts("s1", &t, Some(NO_PROCESS), 300);
        tr.tick(&root, std::slice::from_ref(&f));
        tr.tick(&root, std::slice::from_ref(&f));
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        let s = &cur["sessions"][0];
        assert_eq!(
            (s["state"].as_str(), s["reason"].as_str()),
            (Some("idle"), Some("done")),
            "{cur}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The end-to-end pass on a real (fixture) transcript: a pending AskUserQuestion
    /// with a live process publishes `wait · question` IMMEDIATELY; answering it and
    /// ending the turn publishes `idle · ended-question` after one stable tick; the
    /// files land under `<root>/state/` in the documented shapes.
    #[test]
    fn transitions_are_derived_published_and_dumped() {
        let root = scratch("e2e");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"I read both."},{"type":"tool_use","id":"toolu_q1","name":"AskUserQuestion","input":{"questions":[{"question":"Which color?"}]}}]},"timestamp":"2026-08-14T10:00:05Z"}"#, "\n",
        )).unwrap();

        let mut tr = StateTracker::default();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        assert_eq!(ev.lines().count(), 1, "one immediate wait event:\n{ev}");
        let e: StateEvent = serde_json::from_str(ev.lines().next().unwrap()).unwrap();
        assert_eq!(
            (e.state, e.reason),
            (AgentState::Wait, StateReason::Question)
        );
        // The call's own question, not the words before it (#s1231).
        assert_eq!(e.detail, "Which color?");
        assert_eq!(e.pid, Some(NO_PROCESS));

        // It is answered and another asked before the next tick (#s1231): the row says the new one,
        // the wait's own start unmoved, and no second event is written.
        use std::io::Write;
        let row = || -> serde_json::Value {
            let text = std::fs::read_to_string(root.join("state/current.json")).unwrap();
            serde_json::from_str::<serde_json::Value>(&text).unwrap()["sessions"][0].clone()
        };
        let since = row()["since"].clone();
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_q1","content":"blue","is_error":false}}]}},"timestamp":"2026-08-14T10:00:10Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":null,"content":[{{"type":"tool_use","id":"toolu_q2","name":"AskUserQuestion","input":{{"questions":[{{"question":"Which size?"}}]}}}}]}},"timestamp":"2026-08-14T10:00:12Z"}}"#).unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        assert_eq!(
            (&row()["reason"], &row()["detail"], &row()["since"]),
            (&"question".into(), &"Which size?".into(), &since)
        );
        // So it does with one tick between that finds the agent at work, which publishes nothing by
        // itself.
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_q2","content":"small","is_error":false}}]}},"timestamp":"2026-08-14T10:00:14Z"}}"#).unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        assert_eq!(
            tr.staged["s1"].candidate,
            Some((AgentState::Busy, StateReason::Thinking))
        );
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":null,"content":[{{"type":"tool_use","id":"toolu_q3","name":"AskUserQuestion","input":{{"questions":[{{"question":"Which shape?"}}]}}}}]}},"timestamp":"2026-08-14T10:00:16Z"}}"#).unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        assert_eq!(
            (&row()["reason"], &row()["detail"], &row()["since"]),
            (&"question".into(), &"Which shape?".into(), &since)
        );
        // One whose words can't be read says the agent's last ones, not the answered question's.
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_q3","content":"round","is_error":false}}]}},"timestamp":"2026-08-14T10:00:18Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":null,"content":[{{"type":"tool_use","id":"toolu_q4","name":"AskUserQuestion","input":{{}}}}]}},"timestamp":"2026-08-14T10:00:20Z"}}"#).unwrap();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        assert_eq!(
            (&row()["reason"], &row()["detail"]),
            (&"question".into(), &"I read both.".into())
        );
        let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        assert_eq!(ev.lines().count(), 1, "still the one wait:\n{ev}");

        // The last is answered and the turn ends.
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_q4","content":"none","is_error":false}}]}},"timestamp":"2026-08-14T10:00:30Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{{"type":"text","text":"Blue it is — want me to apply it?"}}]}},"timestamp":"2026-08-14T10:00:35Z"}}"#).unwrap();
        drop(f);
        let fresh = facts("s1", &t, Some(NO_PROCESS), 5);
        tr.tick(&root, std::slice::from_ref(&fresh)); // candidate tick (non-immediate)
        tr.tick(&root, std::slice::from_ref(&fresh)); // stable → published
        let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        assert_eq!(ev.lines().count(), 2, "the idle transition landed:\n{ev}");
        let e: StateEvent = serde_json::from_str(ev.lines().nth(1).unwrap()).unwrap();
        assert_eq!(
            (e.state, e.reason, e.prev),
            (
                AgentState::Idle,
                StateReason::EndedQuestion,
                Some(AgentState::Wait)
            )
        );

        // The snapshot heartbeat exists and carries the session.
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        assert!(cur["scanned_at"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(cur["sessions"][0]["sid"], "s1");
        assert_eq!(cur["sessions"][0]["state"], "idle");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1233: an answered question leaves the row once the agent has been at work for two ticks,
    /// though each finds another kind of work. Inside the published state a new reason still needs
    /// two ticks alike, so work that changes every tick writes nothing more, and one odd tick
    /// between two alike publishes nothing.
    #[test]
    fn an_answer_takes_the_question_off_the_row_whatever_work_follows() {
        use AgentState::{Busy, Wait};
        let root = scratch("answered");
        let t = root.join("s1.jsonl");
        let user = |content: &str| {
            format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{content}]}},"timestamp":"2026-08-14T10:00:00Z"}}"#
            )
        };
        let agent = |stop: &str, content: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":{stop},"content":[{content}]}},"timestamp":"2026-08-14T10:00:05Z"}}"#
            )
        };
        let result = |id: &str| {
            user(&format!(
                r#"{{"type":"tool_result","tool_use_id":"toolu_{id}","content":"ok","is_error":false}}"#
            ))
        };
        let bash = |id: &str| {
            agent(
                "null",
                &format!(
                    r#"{{"type":"tool_use","id":"toolu_{id}","name":"Bash","input":{{"command":"true"}}}}"#
                ),
            )
        };
        let go = r#"{"type":"text","text":"go"}"#;
        let ask = r#"{"type":"tool_use","id":"toolu_q1","name":"AskUserQuestion","input":{"questions":[{"question":"Which color?"}]}}"#;
        let mut tr = StateTracker::default();
        let mut lines = vec![user(go)];
        // The line written since the tick before, whether the session is still growing, and what the
        // row then says, with the events written so far.
        let steps = [
            (
                Some(agent("null", ask)),
                true,
                (Wait, StateReason::Question),
                1,
            ),
            (Some(result("q1")), true, (Wait, StateReason::Question), 1),
            (Some(bash("b1")), true, (Busy, StateReason::Tool), 2),
            (Some(result("b1")), true, (Busy, StateReason::Tool), 2),
            (Some(bash("b2")), true, (Busy, StateReason::Tool), 2),
            (Some(result("b2")), true, (Busy, StateReason::Tool), 2),
            (None, true, (Busy, StateReason::Thinking), 3),
            (
                Some(agent(
                    r#""end_turn""#,
                    r#"{"type":"text","text":"All set."}"#,
                )),
                false,
                (Busy, StateReason::Thinking),
                3,
            ),
            (Some(user(go)), true, (Busy, StateReason::Thinking), 3),
        ];
        for (i, (line, growing, says, events)) in steps.into_iter().enumerate() {
            lines.extend(line);
            std::fs::write(&t, lines.join("\n") + "\n").unwrap();
            let row = RowFacts {
                growing,
                ..facts("s1", &t, Some(NO_PROCESS), 5)
            };
            tr.tick(&root, &[row]);
            let (verdict, _) = tr.current("s1").unwrap();
            let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
            assert_eq!(
                ((verdict.state, verdict.reason), ev.lines().count()),
                (says, events),
                "tick {i}:\n{ev}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1231: a question whose result was lost (the client died with it open) is over once its turn
    /// is, though the tail holds it with no result for good, whether or not the client wrote that the
    /// call started (#s1101). The row says the one that is open.
    #[test]
    fn a_row_says_the_open_question_not_one_whose_result_was_lost() {
        let root = scratch("lostresult");
        let t = root.join("s1.jsonl");
        let user = |at: &str, text: &str| {
            format!(
                r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}},"timestamp":"2026-08-14T{at}Z"}}"#
            )
        };
        let agent = |at: &str, stop: &str, content: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":{stop},"content":[{content}]}},"timestamp":"2026-08-14T{at}Z"}}"#
            )
        };
        let ask = |id: &str, question: &str| {
            format!(
                r#"{{"type":"tool_use","id":"{id}","name":"AskUserQuestion","input":{{"questions":[{{"question":"{question}"}}]}}}}"#
            )
        };
        let started = r#"{"type":"call-started","toolUseId":"toolu_lost","name":"AskUserQuestion","input":{},"timestamp":"2026-08-14T10:00:04Z"}"#;
        let blue = r#"{"type":"text","text":"Blue it is."}"#;
        let lines = [
            started.to_string(),
            user("10:00:00", "go"),
            agent("10:00:05", "null", &ask("toolu_lost", "Which colour?")),
            user("11:00:00", "blue"),
            agent("11:00:05", r#""end_turn""#, blue),
            user("11:01:00", "now the size"),
            agent("11:01:05", "null", &ask("toolu_open", "Which size?")),
        ];
        for (wrote, lines) in [("no start", &lines[1..]), ("the start", &lines[..])] {
            std::fs::write(&t, lines.join("\n") + "\n").unwrap();
            let mut tr = StateTracker::default();
            tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
            let cur: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
            )
            .unwrap();
            let row = &cur["sessions"][0];
            assert_eq!(
                (&row["reason"], &row["detail"]),
                (&"question".into(), &"Which size?".into()),
                "the client wrote {wrote}"
            );
        }

        // One whose words can't be read, the agent having said nothing: no line at all, rather than
        // the question before it, which was answered.
        let answered = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_lost","content":"blue"}]},"timestamp":"2026-08-14T10:00:06Z"}"#;
        let unread =
            r#"{"type":"tool_use","id":"toolu_unread","name":"AskUserQuestion","input":{}}"#;
        let mut lines = lines[1..3].to_vec();
        let mut tr = StateTracker::default();
        let mut says = |lines: &[String]| {
            std::fs::write(&t, lines.join("\n") + "\n").unwrap();
            tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
            let (verdict, _) = tr.current("s1").unwrap();
            (verdict.reason, verdict.detail.clone())
        };
        assert_eq!(
            says(&lines),
            (StateReason::Question, "Which colour?".to_string())
        );
        lines.extend([answered.to_string(), agent("10:00:08", "null", unread)]);
        assert_eq!(says(&lines), (StateReason::Question, String::new()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s136: an append that leaves the mtime where it was is still read. Linux stamps mtimes
    /// from a coarse clock, so a turn's last append inside the tick of the previous read kept
    /// the cached content: the session stayed `wait · question` after its turn ended (a Code
    /// runner failed the case above this way). The mtime is held here, so it fails anywhere.
    #[test]
    fn an_append_within_one_mtime_tick_is_read() {
        let root = scratch("tick");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"Which color?"},{"type":"tool_use","id":"toolu_q1","name":"AskUserQuestion","input":{"questions":[{"question":"Which color?"}]}}]},"timestamp":"2026-08-14T10:00:05Z"}"#, "\n",
        )).unwrap();
        let held = std::fs::metadata(&t).unwrap().modified().unwrap();

        let mut tr = StateTracker::default();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);

        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"toolu_q1","content":"blue","is_error":false}}]}},"timestamp":"2026-08-14T10:00:30Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{{"type":"text","text":"Blue it is."}}]}},"timestamp":"2026-08-14T10:00:35Z"}}"#).unwrap();
        // The append landed in the same tick as the first read.
        f.set_modified(held).unwrap();
        drop(f);
        let fresh = facts("s1", &t, Some(NO_PROCESS), 5);
        assert_eq!(fresh.tree_mtime, Some(held), "the mtime is held");
        tr.tick(&root, std::slice::from_ref(&fresh));
        tr.tick(&root, std::slice::from_ref(&fresh));

        let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        assert_eq!(ev.lines().count(), 2, "the idle transition landed:\n{ev}");
        let e: StateEvent = serde_json::from_str(ev.lines().nth(1).unwrap()).unwrap();
        assert_eq!((e.state, e.reason), (AgentState::Idle, StateReason::Done));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s68 end to end: a session Claude Code compacted while idle at its prompt stays
    /// `idle · done`, idle since its answer. The compaction put that answer far beyond the
    /// tail's first window, and read there the session was a turn with no word yet:
    /// `busy · thinking`, then — the clock run out — `idle · stalled`, the BLOCKED bucket.
    #[test]
    fn an_idle_compaction_leaves_the_session_idle_since_its_answer() {
        let root = scratch("idlecompact");
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-10-09T01:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"Shipped it."}]},"timestamp":"2026-10-09T01:15:00Z"}"#, "\n",
        )).unwrap();
        let published = |root: &Path| -> (String, String, String) {
            let cur: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
            )
            .unwrap();
            let s = &cur["sessions"][0];
            let field = |k: &str| s[k].as_str().unwrap_or("?").to_string();
            (field("state"), field("reason"), field("since"))
        };
        let mut tr = StateTracker::default();
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 5)]);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 6)]);
        let idle = published(&root);
        assert_eq!((idle.0.as_str(), idle.1.as_str()), ("idle", "done"));

        // Fifty-one minutes on, Claude Code compacts it while idle.
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        writeln!(f, r#"{{"type":"system","subtype":"compact_boundary","level":"info","content":"Conversation compacted","timestamp":"2026-10-09T02:06:00Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","isCompactSummary":true,"isVisibleInTranscriptOnly":true,"message":{{"role":"user","content":"This session is being continued."}},"timestamp":"2026-10-09T02:06:01Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"attachment","attachment":{{"type":"invoked_skills","content":"{}"}},"timestamp":"2026-10-09T02:06:01Z"}}"#, "x".repeat(150 * 1024)).unwrap();
        writeln!(f, r#"{{"type":"system","subtype":"informational","level":"notice","content":"Compacted while idle, before the prompt cache expired","timestamp":"2026-10-09T02:06:02Z"}}"#).unwrap();
        drop(f);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 3060)]);
        tr.tick(&root, &[facts("s1", &t, Some(NO_PROCESS), 3061)]);
        assert_eq!(
            published(&root),
            idle,
            "still idle · done, and idle since the answer"
        );
        let ev = std::fs::read_to_string(root.join("state/events.jsonl")).unwrap();
        assert_eq!(ev.lines().count(), 1, "nothing new to report:\n{ev}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A long-dead session costs no content reads and publishes nothing — a monitor
    /// restart over a machine of old transcripts must not bury consumers in
    /// `idle · exited` bookkeeping.
    #[test]
    fn dead_history_is_silent_and_read_free() {
        let root = scratch("dead");
        let t = root.join("old.jsonl");
        std::fs::write(&t, "not even valid json\n").unwrap();
        let mut tr = StateTracker::default();
        tr.tick(&root, &[facts("old", &t, None, INTEREST_QUIET_SECS + 1)]);
        assert!(
            !root.join("state/events.jsonl").exists(),
            "no events for dead history"
        );
        assert!(tr.content.is_empty(), "no content reads were spent");
        // The snapshot still carries it, so `current.json` is the full picture.
        let cur: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("state/current.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cur["sessions"][0]["state"], "idle");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Rotation: a full events file is renamed to `.1` before the next append.
    #[test]
    fn events_rotate_with_one_generation() {
        let root = scratch("rot");
        let dir = root.join("state");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.jsonl");
        std::fs::write(&path, vec![b'x'; (EVENTS_ROTATE_BYTES + 1) as usize]).unwrap();
        let e = StateEvent {
            v: 1,
            ts: "2026-08-14T00:00:00Z".into(),
            sid: "s".into(),
            agent: "claude".into(),
            cwd: None,
            title: String::new(),
            state: AgentState::Busy,
            prev: None,
            reason: StateReason::Tool,
            detail: "Bash".into(),
            confidence: claude_replay_core::state::Confidence::Observed,
            pid: None,
            term: None,
        };
        append_events(&path, std::slice::from_ref(&e));
        assert!(
            path.with_extension("jsonl.1").exists(),
            "rotated generation"
        );
        let live = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            live.lines().count(),
            1,
            "the live file holds only the new event"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The dependency-free RFC3339 formatter against known instants.
    #[test]
    fn rfc3339_formats_known_instants() {
        assert_eq!(rfc3339_from_epoch(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_from_epoch(1_786_666_739), "2026-08-14T00:18:59Z");
    }

    /// The etime parser across `ps`'s shapes.
    #[test]
    fn etime_parses_all_shapes() {
        assert_eq!(parse_etime("05"), Some(5));
        assert_eq!(parse_etime("01:05"), Some(65));
        assert_eq!(parse_etime("02:01:05"), Some(7265));
        assert_eq!(parse_etime("3-02:01:05"), Some(3 * 86400 + 7265));
        assert_eq!(parse_etime("a:b"), None);
        assert_eq!(parse_etime("1:2:3:4"), None);
    }

    fn verdict(state: AgentState, reason: StateReason, detail: &str) -> Verdict {
        Verdict {
            state,
            reason,
            detail: detail.into(),
            confidence: claude_replay_core::state::Confidence::Inferred,
        }
    }

    fn seen(state: AgentState, reason: StateReason, detail: &str) -> Verdict {
        Verdict {
            confidence: claude_replay_core::state::Confidence::Observed,
            ..verdict(state, reason, detail)
        }
    }

    /// #s238: herdr's status sets the state over the derivation's inferences; the derivation keeps
    /// only the reason and detail that agree with it, an observed wait stands, and whatever herdr
    /// decided is observed.
    #[test]
    fn herdr_decides_the_state_and_keeps_the_reasons_that_agree() {
        use AgentState::{Busy, Idle, Wait};
        use StateReason::*;
        let cases = [
            // working
            (seen(Busy, Tool, "Bash"), "working", (Busy, Tool, "Bash")),
            (
                seen(Busy, QueuedPrompt, ""),
                "working",
                (Busy, QueuedPrompt, ""),
            ),
            (
                seen(Busy, BackgroundWork, ""),
                "working",
                (Busy, BackgroundWork, ""),
            ),
            (
                verdict(Wait, Permission, "Bash"),
                "working",
                (Busy, Tool, "Bash"),
            ),
            (
                verdict(Wait, Permission, ""),
                "working",
                (Busy, Thinking, ""),
            ),
            (
                seen(Idle, Done, "All set."),
                "working",
                (Busy, Thinking, ""),
            ),
            (seen(Idle, Stalled, ""), "working", (Busy, Thinking, "")),
            // blocked
            (
                verdict(Wait, Permission, "Bash"),
                "blocked",
                (Wait, Permission, "Bash"),
            ),
            (
                seen(Busy, Tool, "Bash"),
                "blocked",
                (Wait, Permission, "Bash"),
            ),
            (seen(Busy, Thinking, ""), "blocked", (Wait, Permission, "")),
            (
                seen(Busy, BackgroundWork, ""),
                "blocked",
                (Wait, Permission, ""),
            ),
            (
                seen(Idle, Done, "All set."),
                "blocked",
                (Wait, Permission, ""),
            ),
            // idle and done
            (
                seen(Idle, Done, "All set."),
                "idle",
                (Idle, Done, "All set."),
            ),
            (
                seen(Idle, EndedQuestion, "Apply it?"),
                "done",
                (Idle, EndedQuestion, "Apply it?"),
            ),
            (
                seen(Idle, Failed, "API error"),
                "idle",
                (Idle, Failed, "API error"),
            ),
            (seen(Idle, Stalled, ""), "idle", (Idle, Done, "")),
            (
                seen(Busy, Fleet, "2 running"),
                "idle",
                (Busy, Fleet, "2 running"),
            ),
            (seen(Busy, Tool, "Bash"), "done", (Idle, Done, "")),
            (seen(Busy, BackgroundWork, ""), "idle", (Idle, Done, "")),
            (seen(Busy, BackgroundWork, ""), "done", (Idle, Done, "")),
            (seen(Busy, Starting, ""), "idle", (Idle, Done, "")),
            (verdict(Wait, Permission, "Bash"), "idle", (Idle, Done, "")),
        ];
        for (derived, status, (state, reason, detail)) in cases {
            let v = herdr_decides(&derived, status).expect(status);
            assert_eq!(
                (v.state, v.reason, v.detail.as_str()),
                (state, reason, detail),
                "{derived:?} + herdr {status}"
            );
            assert_eq!(
                v.confidence,
                claude_replay_core::state::Confidence::Observed
            );
        }
        // A wait the derivation observed (the client's own, a pending question or plan) stands:
        // herdr decides it only by agreeing.
        for derived in [
            seen(Wait, Question, "Which?"),
            seen(Wait, PlanApproval, "plan ready for approval"),
            seen(Wait, Permission, ""),
        ] {
            assert_eq!(herdr_decides(&derived, "blocked").as_ref(), Some(&derived));
            for status in ["working", "idle", "done"] {
                assert_eq!(
                    herdr_decides(&derived, status),
                    None,
                    "{derived:?} + herdr {status}"
                );
            }
        }
        for status in ["unknown", "", "sleeping"] {
            assert_eq!(
                herdr_decides(&seen(Busy, Tool, "Bash"), status),
                None,
                "{status}"
            );
            assert_eq!(
                herdr_decides(&seen(Wait, Question, "?"), status),
                None,
                "{status}"
            );
        }
    }

    fn pane(pane: &str, session: &str, status: &str) -> crate::control::HerdrPane {
        crate::control::HerdrPane {
            pane: pane.into(),
            session: Some(session.into()),
            status: status.into(),
            focused: false,
        }
    }

    fn ms(n: u64) -> std::time::Duration {
        std::time::Duration::from_millis(n)
    }

    /// Wait until the reader's answer for `socket` passes `ok` (it asks in the background).
    fn heard(
        reader: &HerdrReader,
        socket: &str,
        ok: impl Fn(&HerdrAnswer) -> bool,
    ) -> Option<HerdrAnswer> {
        let until = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(a) = reader.answer(socket).filter(|a| ok(a)) {
                return Some(a);
            }
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(ms(10));
        }
    }

    /// #s238: herdr is asked on a clock of its own, one ask at a time per server, so a look
    /// never waits and an answer is never a page poll old; a failed ask keeps the answer before
    /// it; the asker stops once no tick wants the server; and a server forgotten and met again
    /// still has one asker.
    #[test]
    fn the_herdr_reader_asks_on_its_own_clock_one_ask_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (asks, inside, most) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(gate);
        let (a, i, m) = (asks.clone(), inside.clone(), most.clone());
        let reader = HerdrReader::timed(
            Arc::new(move |_: &str| {
                let now = i.fetch_add(1, SeqCst) + 1;
                m.fetch_max(now, SeqCst);
                let n = a.fetch_add(1, SeqCst);
                if n == 0 {
                    // The first ask holds until the test lets it go.
                    let _ = gate.lock().unwrap().recv();
                }
                // Each ask takes longer than the clock's step.
                std::thread::sleep(ms(80));
                i.fetch_sub(1, SeqCst);
                match n {
                    0 => Ok(vec![pane("w1:p1", "s1", "working")]),
                    _ => anyhow::bail!("herdr did not answer"),
                }
            }),
            ms(50),
            std::time::Duration::from_secs(5),
            ms(1000),
        );
        assert!(reader.answer("/s/herdr.sock").is_none(), "no answer yet");
        // The look returned while the ask it started is still out: it never waits on herdr.
        let until = Instant::now() + std::time::Duration::from_secs(5);
        while inside.load(SeqCst) == 0 && Instant::now() < until {
            std::thread::sleep(ms(5));
        }
        assert_eq!(inside.load(SeqCst), 1, "the ask is out");
        assert!(reader.answer("/s/herdr.sock").is_none(), "still no answer");
        go.send(()).unwrap();
        let first = heard(&reader, "/s/herdr.sock", |_| true).expect("an answer");
        assert_eq!(first.panes, vec![pane("w1:p1", "s1", "working")]);
        // Asked again with no look in between, and every failure keeps the first answer.
        std::thread::sleep(ms(400));
        assert!(
            asks.load(SeqCst) >= 2,
            "asked on its own clock: {}",
            asks.load(SeqCst)
        );
        assert_eq!(
            reader.answer("/s/herdr.sock").map(|a| a.panes),
            Some(first.panes.clone()),
            "a failed ask keeps the answer before it"
        );
        assert_eq!(most.load(SeqCst), 1, "never two asks at once");
        // Unwanted for longer than `wanted_for`, the asker forgets the server and stops.
        std::thread::sleep(ms(1600));
        assert!(
            reader.servers.lock().unwrap().is_empty(),
            "forgotten by its asker"
        );
        let stopped = asks.load(SeqCst);
        std::thread::sleep(ms(300));
        assert_eq!(asks.load(SeqCst), stopped, "no tick wants it: no more asks");
        assert_eq!(most.load(SeqCst), 1);
    }

    /// #s238: an asker whose read panics forgets its server, so the next look starts another
    /// rather than leaving herdr silently off for that server.
    #[test]
    fn a_herdr_asker_that_panics_leaves_its_server_to_a_new_one() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let asks = Arc::new(AtomicUsize::new(0));
        let a = asks.clone();
        let reader = HerdrReader::timed(
            Arc::new(move |_: &str| {
                if a.fetch_add(1, SeqCst) == 0 {
                    panic!("a read that panics");
                }
                Ok(vec![pane("w1:p1", "s1", "idle")])
            }),
            ms(50),
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        );
        assert!(reader.answer("/s/herdr.sock").is_none());
        let until = Instant::now() + std::time::Duration::from_secs(5);
        while !reader.servers.lock().unwrap().is_empty() && Instant::now() < until {
            std::thread::sleep(ms(10));
        }
        assert!(
            reader.servers.lock().unwrap().is_empty(),
            "the dead asker's server is forgotten"
        );
        assert_eq!(
            heard(&reader, "/s/herdr.sock", |_| true).map(|a| a.panes),
            Some(vec![pane("w1:p1", "s1", "idle")]),
            "the next look starts a new asker"
        );
    }

    fn herdr_world(tag: &str) -> (PathBuf, PathBuf) {
        let root = scratch(tag);
        let t = root.join("s1.jsonl");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"end_turn","content":[{"type":"text","text":"All set."}]},"timestamp":"2026-08-14T10:00:05Z"}"#, "\n",
        )).unwrap();
        // The transcript's last write is well before herdr's first look.
        std::fs::File::options()
            .write(true)
            .open(&t)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
        (root, t)
    }

    fn in_pane(sid: &str, t: &Path, at: &str) -> RowFacts {
        RowFacts {
            pane: Some(crate::index::PaneAddr::Herdr {
                socket: Some("/s/herdr.sock".into()),
                pane: at.into(),
            }),
            ..facts(sid, t, Some(NO_PROCESS), 5)
        }
    }

    fn now_is(tr: &StateTracker, sid: &str) -> (AgentState, StateReason, bool) {
        let (v, _) = tr.current(sid).expect(sid);
        (v.state, v.reason, tr.by_herdr(sid))
    }

    /// #s238 end to end: a session herdr names in its pane takes herdr's status and the row says
    /// so; a pane whose session herdr names differently is left to the derivation; a wait herdr
    /// sees publishes on the tick that hears it.
    #[test]
    fn a_session_herdr_names_in_its_pane_takes_herdrs_status() {
        let (root, t) = herdr_world("herdr");
        let status = Arc::new(Mutex::new("working"));
        let said = status.clone();
        let mut tr = StateTracker {
            herdr: HerdrReader::timed(
                Arc::new(move |_: &str| {
                    let status = *said.lock().unwrap();
                    Ok(vec![
                        pane("w1:p1", "s1", status),
                        pane("w1:p2", "other", "blocked"),
                    ])
                }),
                ms(30),
                std::time::Duration::from_secs(10),
                std::time::Duration::from_secs(10),
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());

        // The transcript says the turn ended; herdr sees the agent working.
        let rows = [in_pane("s1", &t, "w1:p1"), in_pane("s2", &t, "w1:p2")];
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Busy, StateReason::Thinking, true)
        );
        assert_eq!(
            now_is(&tr, "s2"),
            (AgentState::Idle, StateReason::Done, false),
            "herdr names another session in that pane: the derivation stands"
        );

        // herdr sees a dialog: the wait publishes on the first tick that hears it.
        *status.lock().unwrap() = "blocked";
        assert!(heard(&tr.herdr, "/s/herdr.sock", |a| a.panes[0].status
            == "blocked")
        .is_some());
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Wait, StateReason::Permission, true)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1226 end to end: herdr's word over a session that waits in Yield. `working` agrees and keeps
    /// the wait's own reason; a dialog herdr sees is a permission that names nothing, since a Yield
    /// is never what waits on a person; at its prompt the session is done, as after any busy tool.
    #[test]
    fn herdrs_status_over_a_session_waiting_in_a_yield() {
        let (root, t) = herdr_world("herdr-yield");
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"count the terns"}]},"timestamp":"2026-12-22T01:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_y","name":"Yield","input":{}}]},"timestamp":"2026-12-22T01:00:05Z"}"#, "\n",
        )).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&t)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
        for (status, state, reason) in [
            ("working", AgentState::Busy, StateReason::BackgroundWork),
            ("blocked", AgentState::Wait, StateReason::Permission),
            ("idle", AgentState::Idle, StateReason::Done),
        ] {
            let mut tr = StateTracker {
                herdr: HerdrReader::timed(
                    Arc::new(move |_: &str| Ok(vec![pane("w1:p1", "s1", status)])),
                    ms(30),
                    std::time::Duration::from_secs(10),
                    std::time::Duration::from_secs(10),
                ),
                ..StateTracker::default()
            };
            assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
            let rows = [in_pane("s1", &t, "w1:p1")];
            tr.tick(&root, &rows);
            tr.tick(&root, &rows);
            assert_eq!(now_is(&tr, "s1"), (state, reason, true), "herdr {status}");
            let (v, _) = tr.current("s1").unwrap();
            assert_eq!(v.detail, "", "herdr {status} names no tool");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1018: for a finished turn herdr decided, herdr's seen bit is kept: `done` until the pane is
    /// focused, then `idle`, and `done` again after the next turn ends. A turn still working, or a
    /// wait, carries none: herdr's seen state speaks of a finished turn only. `idle` in the pane
    /// herdr has focused is not seen yet (a turn that finishes there reads `idle` at once, whoever
    /// is looking); the focus moving away makes it seen.
    #[test]
    fn herdr_says_whether_a_finished_turn_was_seen() {
        let (root, t) = herdr_world("herdr-seen");
        let status = Arc::new(Mutex::new(("done", false)));
        let said = status.clone();
        let mut tr = StateTracker {
            herdr: HerdrReader::timed(
                Arc::new(move |_: &str| {
                    let (status, focused) = *said.lock().unwrap();
                    Ok(vec![crate::control::HerdrPane {
                        focused,
                        ..pane("w1:p1", "s1", status)
                    }])
                }),
                ms(30),
                std::time::Duration::from_secs(10),
                std::time::Duration::from_secs(10),
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
        let rows = [in_pane("s1", &t, "w1:p1")];
        for (now, focused, seen) in [
            ("done", false, Some(false)),
            ("idle", false, Some(true)),
            ("working", true, None),
            ("blocked", false, None),
            ("done", false, Some(false)),
            ("idle", true, Some(false)),
            ("idle", false, Some(true)),
        ] {
            *status.lock().unwrap() = (now, focused);
            assert!(
                heard(&tr.herdr, "/s/herdr.sock", |a| a.panes[0].status == now
                    && a.panes[0].focused == focused)
                .is_some()
            );
            tr.tick(&root, &rows);
            tr.tick(&root, &rows);
            assert_eq!(
                tr.herdr_seen("s1"),
                seen,
                "herdr says {now}, focused {focused}"
            );
        }
        // A finished turn's line stays while records still arrive after it: herdr's word that it is
        // done, over a derivation that reads those as work, has no line of its own (#s1231).
        let line = |tr: &StateTracker| tr.current("s1").unwrap().0.detail.clone();
        assert_eq!(line(&tr), "All set.");
        tr.tick(
            &root,
            &[RowFacts {
                growing: true,
                ..in_pane("s1", &t, "w1:p1")
            }],
        );
        assert_eq!(line(&tr), "All set.");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s349, measured on Claude Code 2.1.318 with a scratch home and herdr server: a parked pane
    /// draws the job list, whose own input herdr reads as idle while the session works, or whichever
    /// job the reader opened, whose dialog herdr reads as blocked while the session sits idle. herdr
    /// names the old session there, which matches nothing, until the job's engine restarts and
    /// names the moved one, which these rows hold: the id does not help, and the record never says
    /// which job is open. So herdr decides nothing for a parked pane, whatever it reads, while the
    /// same answers still decide for a pane that is not parked.
    #[test]
    fn a_parked_panes_herdr_status_decides_nothing() {
        let (root, ended) = herdr_world("herdr-parked");
        // A prompt and nothing after it: the derivation reads this session as working.
        let working = root.join("working.jsonl");
        std::fs::write(&working, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-14T10:00:00Z"}"#, "\n",
        )).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&working)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(60))
            .unwrap();
        let mut tr = StateTracker {
            herdr: HerdrReader::timed(
                Arc::new(|_: &str| {
                    Ok(vec![
                        pane("w1:p1", "busy", "idle"),
                        pane("w1:p2", "done", "blocked"),
                        pane("w1:p3", "opened", "working"),
                        pane("w1:p4", "free", "idle"),
                        pane("w1:p5", "plain", "blocked"),
                    ])
                }),
                ms(30),
                std::time::Duration::from_secs(10),
                std::time::Duration::from_secs(10),
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
        let parked = |f: RowFacts| RowFacts { parked: true, ..f };
        let rows = [
            parked(in_pane("busy", &working, "w1:p1")),
            parked(in_pane("done", &ended, "w1:p2")),
            parked(in_pane("opened", &ended, "w1:p3")),
            in_pane("free", &working, "w1:p4"),
            in_pane("plain", &ended, "w1:p5"),
        ];
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "busy"),
            (AgentState::Busy, StateReason::Starting, false),
            "the job list's own input is idle to herdr: the session is still working"
        );
        assert_eq!(
            now_is(&tr, "done"),
            (AgentState::Idle, StateReason::Done, false),
            "another job's dialog is open in the pane: this session asks nothing"
        );
        assert_eq!(
            now_is(&tr, "opened"),
            (AgentState::Idle, StateReason::Done, false),
            "another job working in the pane: this session has ended its turn"
        );
        assert_eq!(
            now_is(&tr, "free"),
            (AgentState::Idle, StateReason::Done, true),
            "the same answer for a pane that is not parked decides, as ever"
        );
        assert_eq!(
            now_is(&tr, "plain"),
            (AgentState::Wait, StateReason::Permission, true),
            "as does a dialog in a pane that is not parked"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A session whose turn never ended, with no call pending, an hour quiet: by its transcript
    /// alone a stall (#s1266).
    fn silent_world(tag: &str) -> (PathBuf, RowFacts) {
        let (root, t) = herdr_world(tag);
        std::fs::write(&t, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"count the terns"}]},"timestamp":"2026-12-24T17:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":null,"content":[{"type":"text","text":"Counting."}]},"timestamp":"2026-12-24T17:00:05Z"}"#, "\n",
        )).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&t)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(3_600))
            .unwrap();
        let row = RowFacts {
            quiet_secs: 3_600,
            ..in_pane("s1", &t, "w1:p1")
        };
        (root, row)
    }

    /// Wait until `ok`, for a test that waits on the asker's thread.
    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + std::time::Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "still waiting until {what}");
            std::thread::sleep(ms(5));
        }
    }

    /// #s1266: with no page open the list may be read only every couple of minutes (denali on
    /// 2026-12-24: 133 s apart). herdr is still asked between two such reads, so each of them
    /// finds its word and a session herdr reads working never shows as stalled.
    #[test]
    fn a_session_herdr_reads_working_stays_busy_between_rare_reads() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (root, row) = silent_world("herdr-rare");
        let rows = [row];
        let asks = Arc::new(AtomicUsize::new(0));
        let a = asks.clone();
        let mut tr = StateTracker {
            herdr: HerdrReader::timed(
                Arc::new(move |_: &str| {
                    a.fetch_add(1, SeqCst);
                    Ok(vec![pane("w1:p1", "s1", "working")])
                }),
                ms(20),
                HERDR_FRESH,
                HERDR_WANTED,
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        let busy = (AgentState::Busy, StateReason::Thinking, true);
        assert_eq!(now_is(&tr, "s1"), busy);
        for read in 1..=4 {
            // The last read is made 133 s old, and the asker goes round on that at least once.
            if let Some(s) = tr.herdr.servers.lock().unwrap().get_mut("/s/herdr.sock") {
                s.wanted = Instant::now().checked_sub(std::time::Duration::from_secs(133));
            }
            let before = asks.load(SeqCst);
            until("the asker goes round, or has gone", || {
                asks.load(SeqCst) >= before + 3 || tr.herdr.servers.lock().unwrap().is_empty()
            });
            // Without its word the row could stay busy only because a guess is held back.
            let word = tr.herdr.answer("/s/herdr.sock");
            assert!(word.is_some(), "read {read}: herdr's word is there");
            tr.tick(&root, &rows);
            assert_eq!(now_is(&tr, "s1"), busy, "read {read}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s1266: a monitor that has just started has no word from herdr until the first ask ends, and
    /// on a busy Mac that may be after a few reads. Until then a stall, or a permission nobody saw
    /// asked for, is not published: what herdr then says is.
    #[test]
    fn a_restarted_monitor_publishes_no_guess_before_herdrs_first_word() {
        let (root, silent) = silent_world("herdr-first");
        let asking = root.join("s2.jsonl");
        std::fs::write(&asking, concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"count the terns"}]},"timestamp":"2026-12-24T17:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"m","stop_reason":"tool_use","content":[{"type":"tool_use","id":"toolu_b","name":"Bash","input":{"command":"make"}}]},"timestamp":"2026-12-24T17:00:05Z"}"#, "\n",
        )).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&asking)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(120))
            .unwrap();
        let rows = [
            silent,
            RowFacts {
                quiet_secs: 120,
                ..in_pane("s2", &asking, "w1:p2")
            },
        ];
        // What the transcripts say with no herdr to ask.
        let mut alone = StateTracker::default();
        let bare: Vec<RowFacts> = rows
            .iter()
            .map(|r| RowFacts {
                pane: None,
                ..facts(&r.sid, &r.path, r.pid, r.quiet_secs)
            })
            .collect();
        alone.tick(&root, &bare);
        alone.tick(&root, &bare);
        let stalled = (AgentState::Idle, StateReason::Stalled, false);
        let guessed = (AgentState::Wait, StateReason::Permission, false);
        assert_eq!(now_is(&alone, "s1"), stalled);
        assert_eq!(now_is(&alone, "s2"), guessed);

        for answers in [true, false] {
            let (go, gate) = std::sync::mpsc::channel::<()>();
            let gate = Mutex::new(gate);
            let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let a = asks.clone();
            let mut tr = StateTracker {
                herdr: HerdrReader::timed(
                    Arc::new(move |_: &str| {
                        if a.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                            // The first ask is out until the test lets it end.
                            let _ = gate.lock().unwrap().recv();
                        }
                        if !answers {
                            anyhow::bail!("herdr did not answer");
                        }
                        Ok(vec![
                            pane("w1:p1", "s1", "working"),
                            pane("w1:p2", "s2", "working"),
                        ])
                    }),
                    ms(20),
                    HERDR_FRESH,
                    HERDR_WANTED,
                ),
                ..StateTracker::default()
            };
            for read in 1..=4 {
                tr.tick(&root, &rows);
                for sid in ["s1", "s2"] {
                    assert!(
                        tr.current(sid).is_none(),
                        "{sid}, read {read}, herdr not heard yet: {:?}",
                        tr.current(sid)
                    );
                }
            }
            go.send(()).unwrap();
            until("the first ask has ended", || {
                asks.load(std::sync::atomic::Ordering::SeqCst) >= 2
            });
            tr.tick(&root, &rows);
            tr.tick(&root, &rows);
            if answers {
                assert_eq!(
                    now_is(&tr, "s1"),
                    (AgentState::Busy, StateReason::Thinking, true)
                );
                assert_eq!(
                    now_is(&tr, "s2"),
                    (AgentState::Busy, StateReason::Tool, true)
                );
            } else {
                // A herdr that does not answer holds nothing back.
                assert_eq!(now_is(&tr, "s1"), stalled);
                assert_eq!(now_is(&tr, "s2"), guessed);
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The other side of #s1266: herdr's word stands only while herdr goes on answering. Once its
    /// last answer has aged out the transcript decides again, so a herdr that is gone keeps no
    /// session busy.
    #[test]
    fn a_herdr_that_stops_answering_leaves_a_silent_session_stalled() {
        let (root, row) = silent_world("herdr-gone");
        let rows = [row];
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let g = gone.clone();
        let mut tr = StateTracker {
            herdr: HerdrReader::timed(
                Arc::new(move |_: &str| {
                    if g.load(std::sync::atomic::Ordering::SeqCst) {
                        anyhow::bail!("herdr did not answer");
                    }
                    Ok(vec![pane("w1:p1", "s1", "working")])
                }),
                ms(20),
                ms(1500),
                HERDR_WANTED,
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Busy, StateReason::Thinking, true)
        );
        gone.store(true, std::sync::atomic::Ordering::SeqCst);
        until("the last answer has aged out", || {
            tr.herdr.answer("/s/herdr.sock").is_none()
        });
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Idle, StateReason::Stalled, false)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s238: herdr's answer is older than the transcript's last write (a question answered, a
    /// prompt submitted after herdr looked), so the newer evidence, the derivation, decides.
    #[test]
    fn a_transcript_newer_than_herdrs_answer_is_left_to_the_derivation() {
        let (root, t) = herdr_world("herdr-stale");
        let mut tr = StateTracker {
            // Asked once: the next ask is a minute away.
            herdr: HerdrReader::timed(
                Arc::new(|_: &str| Ok(vec![pane("w1:p1", "s1", "blocked")])),
                std::time::Duration::from_secs(60),
                std::time::Duration::from_secs(60),
                std::time::Duration::from_secs(60),
            ),
            ..StateTracker::default()
        };
        assert!(heard(&tr.herdr, "/s/herdr.sock", |_| true).is_some());
        let rows = [in_pane("s1", &t, "w1:p1")];
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Wait, StateReason::Permission, true)
        );
        // The transcript moves after herdr looked.
        std::fs::File::options()
            .write(true)
            .open(&t)
            .unwrap()
            .set_modified(SystemTime::now() + std::time::Duration::from_secs(1))
            .unwrap();
        let rows = [in_pane("s1", &t, "w1:p1")];
        tr.tick(&root, &rows);
        tr.tick(&root, &rows);
        assert_eq!(
            now_is(&tr, "s1"),
            (AgentState::Idle, StateReason::Done, false)
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
