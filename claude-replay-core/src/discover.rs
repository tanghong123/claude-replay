//! The **registry half of discovery** (#87 step 3): auto-detection, id/path resolution,
//! and the cross-agent candidate sweep — every function here consults the wired adapter
//! registry. The agent-free vocabulary ([`Candidate`], the ancestor scoping, the
//! transcript-head readers) lives in `claude-replay-engine::discover` and is re-exported
//! here, so `crate::discover::*` keeps presenting the ONE discovery module.

pub use claude_replay_engine::discover::*;

use crate::Agent;
use anyhow::{anyhow, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Whether `t` is a session id in the form Claude Code and Codex write one: 36 characters, hex
/// digits in five groups joined by hyphens.
pub fn is_uuid(t: &str) -> bool {
    t.len() == 36
        && t.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn adapter_session_id(path: &Path) -> Option<&str> {
    crate::adapter::adapters()
        .iter()
        .find_map(|adapter| adapter.session_id_from_path(path))
}

/// The file-based session identity, including agent-specific transcript paths.
pub fn transcript_stem(path: &Path) -> Option<&str> {
    adapter_session_id(path).or_else(|| claude_replay_engine::source::stem(path))
}

/// The agent-specific path identity or the session id recorded in the transcript.
pub fn session_id(path: &Path) -> Option<String> {
    adapter_session_id(path)
        .map(str::to_owned)
        .or_else(|| claude_replay_engine::discover::session_id(path))
}

/// Sessions for the current directory across **every** agent, filtered to `only`
/// when set (else all agents), sorted cwd-matches-first then most-recent.
pub fn candidates_all(only: Option<Agent>) -> Vec<Candidate> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut out: Vec<Candidate> = Vec::new();
    // Each agent is scoped to cwd-or-nearest-ancestor-with-sessions, with no global
    // fallback — so a session for an unrelated directory never shows here.
    for a in crate::adapter::adapters() {
        if only.is_none() || only == Some(a.agent()) {
            out.extend(a.candidates_scoped(&cwd));
        }
    }
    out.sort_by(|a, b| {
        b.cwd_affinity
            .cmp(&a.cwd_affinity)
            .then(b.mtime.cmp(&a.mtime))
    });
    out
}

/// One transcript found by sweeping an agent's STORE, with the two facts a caller needs
/// BEFORE deciding whether to read it: who wrote it, and when it last changed.
#[derive(Debug, Clone, PartialEq)]
pub struct StoreEntry {
    /// Which agent's store this came from — provenance, not a sniff: the file was found by
    /// asking that adapter for its own transcripts.
    pub agent: Agent,
    /// Absolute path to the transcript.
    pub path: PathBuf,
    /// Last-modified time, epoch seconds. The cheap recency key: a machine can hold a
    /// gigabyte of transcripts, and the per-file `discover` reads (`latest_cwd` reads the
    /// file's end, or all of it when the end records no cwd) are worth paying only for the
    /// ones a caller's window actually covers.
    pub mtime: f64,
}

/// **Every transcript on this machine**, from every agent's own store, newest first —
/// filtered to `only` when set. The machine-wide counterpart to [`candidates_all`], which
/// deliberately scopes to the current directory so an unrelated session never shows in a
/// picker.
///
/// This is the enumeration half of the shell-out vocabulary (`claude-replay --paths --all`):
/// a consumer that cannot link the crate — a collector summarizing a week's work across
/// every repo — otherwise has to hard-code four store layouts and keep them in step with
/// this one as adapters are added. Provenance comes free: an entry's `agent` is the adapter
/// whose store held the file, so no sniffing is involved and store twins (Qoder/QoderWork,
/// whose transcripts are in-band identical) are still told apart correctly.
///
/// Files that vanish or fail to stat between the sweep and the read are skipped, not
/// reported: a store is live, and a session can be deleted while this runs.
pub fn store_all(only: Option<Agent>) -> Vec<StoreEntry> {
    let mut out: Vec<StoreEntry> = Vec::new();
    for a in crate::adapter::adapters() {
        if only.is_some_and(|w| w != a.agent()) {
            continue;
        }
        for path in a.store_transcripts() {
            let Ok(md) = std::fs::metadata(&path) else {
                continue;
            };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            out.push(StoreEntry {
                agent: a.agent(),
                path,
                mtime,
            });
        }
    }
    out.sort_by(|x, y| {
        y.mtime
            .total_cmp(&x.mtime)
            .then_with(|| x.path.cmp(&y.path))
    });
    out
}

/// Auto-detect which agent wrote a transcript: **provenance first, sniff second**.
///
/// A file inside an agent's own store IS that agent's — the same principle
/// [`detection_owned`] states ("a normal `~/.claude/projects` session is Claude's
/// without any marker") — and provenance is consulted before any content is read.
/// This is not just a shortcut: two Claude-format-derived agents can write
/// **in-band identical** transcripts (Qoder CLI and QoderWork both open with the
/// same keyed `runtime-config` head — #20), so for them the store is the *only*
/// honest discriminator.
///
/// Only out-of-store files fall through to content sniffing (#59): each adapter's
/// `sniff` is asked over the first lines; an `Owns` claim (a distinctive head:
/// Codex's `session_meta`, the `runtime-config` head) wins immediately; a mere
/// `CanParse` (Claude's adapter can parse any Claude-format lines, including
/// derived agents') is remembered and only wins if NO adapter owns any of the
/// sniffed lines — so a new Claude-format agent is labeled by its owner marker,
/// never mislabeled by the first can-parse adapter. Defaults to Claude.
pub fn detect_agent(path: &Path) -> Agent {
    detect_agent_claimed(path).0
}

/// [`detect_agent`] plus whether the label is OWNERSHIP-PROVEN (#66): `true` when
/// store provenance or a distinctive marker decided it, `false` for a
/// merely-compatible (can-parse) fallback — an unknown Claude-format-derived
/// agent's transcript parses fine but is honestly "compatible", not known to be
/// Claude's. Presenters may badge the unowned case; parse dispatch uses the agent
/// either way.
pub fn detect_agent_claimed(path: &Path) -> (Agent, bool) {
    use crate::adapter::SniffClaim;
    // Provenance beats content: inside an agent's own store, identity needs no marker —
    // and for store twins whose markers collide (Qoder/QoderWork), markers cannot decide.
    for a in crate::adapter::adapters() {
        if a.store_contains(path) {
            return (a.agent(), true);
        }
    }
    let mut can_parse: Option<Agent> = None;
    for line in crate::engine::bounded_lines(path, crate::engine::Elision::None).take(5) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        for a in crate::adapter::adapters() {
            match a.sniff(&v) {
                SniffClaim::Owns => return (a.agent(), true),
                SniffClaim::CanParse => {
                    if can_parse.is_none() {
                        can_parse = Some(a.agent());
                    }
                }
                SniffClaim::No => {}
            }
        }
    }
    (can_parse.unwrap_or(Agent::CLAUDE), false)
}

/// The project directory for a transcript with a known agent, including its store metadata.
pub fn project_path_for(agent: Agent, path: &Path) -> Option<PathBuf> {
    crate::adapter::adapter(agent)
        .project_dir(path)
        .or_else(|| project_path(path))
}

/// The git repository a session belongs to, for a transcript with a known agent:
/// [`repo_root_from`] over [`project_path_for`], so it also places a session whose agent keeps the
/// folder beside the transcript (Antigravity), where [`repo_root`] answers `None`. A session under
/// no repository gives its own folder, and one whose folder is gone gives what
/// [`project_path_for`] has for it. `None` when no folder is known.
pub fn repo_root_for(agent: Agent, path: &Path) -> Option<PathBuf> {
    project_path_for(agent, path).map(repo_root_from)
}

/// Whether `agent` keeps a session's folder beside the transcript, where [`project_path_for`] and
/// [`repo_root_for`] read it and [`project_path`] and [`repo_root`] answer `None`: true for
/// Antigravity. By the agent alone, for a caller that has its name and no transcript to look at.
pub fn folder_beside_transcript(agent: Agent) -> bool {
    crate::adapter::adapter(agent).folder_beside_transcript()
}

/// The **transcript file path** of sub-agent `child_id` spawned under the session at `root`,
/// for the given `agent`. Resolves a path; it does **not** parse. `None` if the adapter has no
/// resolvable child transcript. Routes to the agent adapter's `subagent_source` hook.
///
/// This is the **lazy, on-demand** route — the presentation layer uses it to open a child from
/// its own file (descend-and-live-tail in the TUI, the HTML server's deep links, the
/// `--dump-all-html` BFS). It's distinct from the **eager**
/// [`parse_session_enriched`](crate::parse_session_enriched), which asks the same adapter to
/// load each child's blocks at parse time.
pub fn subagent_source(agent: Agent, root: &Path, child_id: &str) -> Option<PathBuf> {
    crate::adapter::adapter(agent).subagent_source(root, child_id)
}

/// [`subagent_source`] for MANY children in ONE operation-scoped call — results in `ids`
/// order. An adapter backed by a relationship store (Codex) scans that store once for the
/// whole batch instead of once per child; for the rest it is exactly the per-child loop.
/// Use this whenever a parent's children are resolved together (the live server registering
/// a pull's child list, the enriched parse's sub-agent meta).
pub fn subagent_sources(agent: Agent, root: &Path, ids: &[&str]) -> Vec<Option<PathBuf>> {
    crate::adapter::adapter(agent).subagent_sources(root, ids)
}

/// The session `path` was FORKED from, if its agent records forks (#142) — the
/// agent-neutral facade over each adapter's `fork_origin` hook.
///
/// Follow it transitively to reach a family ROOT: a fork's transcript is largely a replay of
/// its origin's, so a consumer that lists sessions can show one row per family instead of a
/// dozen near-identical ones. `None` means this session is its own root.
pub fn fork_origin(agent: Agent, path: &Path) -> Option<String> {
    crate::adapter::adapter(agent).fork_origin(path)
}

/// The session whose tools started the session at `path` (#s653), if its agent records it —
/// the agent-neutral facade over each adapter's `launched_by` hook. A fact, not a nesting rule:
/// the monitor files only a one-shot under its starter.
pub fn launched_by(agent: Agent, path: &Path) -> Option<String> {
    crate::adapter::adapter(agent).launched_by(path)
}

/// The session the conversation at `path` continued in (#s294), when its transcript ends by
/// saying so — the agent-neutral facade over each adapter's `continued_in` hook.
pub fn continued_in(agent: Agent, path: &Path) -> Option<crate::Continuation> {
    crate::adapter::adapter(agent).continued_in(path)
}

/// The session whose scratch the working directory `cwd` lies in (#373), by the adapter of the
/// agent that ran there — see [`TranscriptAdapter::scratch_owner`](crate::adapter::TranscriptAdapter::scratch_owner).
/// A session started there belongs with the session that started it.
pub fn scratch_owner(agent: Agent, cwd: &Path) -> Option<String> {
    crate::adapter::adapter(agent).scratch_owner(cwd)
}

/// The LIVE on-disk task list for the session at `path` (#15) — the agent-neutral
/// facade over each adapter's `load_tasks` hook (Claude reads
/// `~/.claude/tasks/<session-id>/*.json`; agents with no task store return `None`).
/// Complements the transcript-derived op-log state in
/// [`Session::tasks`](crate::Session); merge with
/// [`tasks::merged`](crate::engine::tasks::merged) — disk wins per id, the op-log
/// backfills pruned files.
pub fn session_tasks(agent: Agent, path: &Path) -> Option<crate::engine::tasks::TaskList> {
    crate::adapter::adapter(agent).load_tasks(path)
}

/// The task panel's state for the session at `path`: the transcript's op-log, overlaid by the
/// live task files, then what the queue journals hold of this session's lost `taskq` records,
/// then gap-filled from the repo's `taskq` queue. The ONE call every frontend makes — the
/// sources have different authority and getting the order wrong is how a panel starts
/// inventing rows (`docs/notes/task-panel.md`).
///
/// 1. [`tasks::merged`](crate::engine::tasks::merged) — the agent's own SESSION-scoped store
///    wins per id and may add rows the op-log lost to pruning.
/// 2. [`taskq::recover_from_journal`](crate::engine::taskq::recover_from_journal) (#s1051) —
///    only when the fold named a `taskq` call that lost its records (`TaskList::unheard`): the
///    records THIS session made, by its session id and within the transcript's span, read from
///    the queues' journals ([`taskq_journal`](crate::taskq_journal)), each placed in the lost
///    call that made it, by time and task. Only those count: they may add the rows a piped
///    create left out, fill empty text, and move a status where the lost record is the
///    session's last word on the task. A row holding a description a heard record cut at 8 KB
///    reads them too, with or without a lost call, and every row holding a cut text takes the
///    whole text from them
///    ([`taskq::whole_text_from_journal`](crate::engine::taskq::whole_text_from_journal),
///    #s1058).
/// 3. [`tasks::status_from_shared`](crate::engine::tasks::status_from_shared) (#s1068) — a
///    SHARED queue's row takes the status the queue's listing holds
///    ([`taskq_journal::shared_tasks`](crate::taskq_journal::shared_tasks)), where the queue
///    changed the task at or after the transcript last heard of it and the subjects agree. It
///    never adds a row.
/// 4. [`tasks::enrich_from_queue`](crate::engine::tasks::enrich_from_queue) — the REPO-scoped
///    `taskq` queue fills empty text, and gives the status and the task's life, only where the
///    subject agrees. It never adds a row: that queue belongs to the repository, not to this
///    session.
///
/// Steps 2 to 4 cost nothing when there is nothing to find: no journal is read unless a call
/// lost its records or a row holds a description cut at 8 KB, no listing unless a row is a
/// shared queue's, and the repository's queue is not even looked for unless some task is
/// missing text a queue could supply, which is the usual case for a session that never
/// touched `taskq`.
///
/// The repository is located from [`project_path`], so a moved or renamed checkout still
/// resolves. A session that `cd`s into a DIFFERENT repository mid-run is anchored to the one
/// it started in — the same limit every `project_path` consumer has.
pub fn session_task_view(
    agent: Agent,
    path: &Path,
    oplog: &crate::engine::tasks::TaskList,
) -> crate::engine::tasks::TaskList {
    session_task_view_with(
        agent,
        path,
        oplog,
        crate::taskq_journal::taskq_from_env().as_deref(),
    )
}

/// [`session_task_view`], with the `taskq` its journal fallback runs named outright (`None`
/// reads no journal), as a test names a stand-in.
pub fn session_task_view_with(
    agent: Agent,
    path: &Path,
    oplog: &crate::engine::tasks::TaskList,
    taskq: Option<&Path>,
) -> crate::engine::tasks::TaskList {
    let mut tasks = crate::engine::tasks::merged(oplog, session_tasks(agent, path));
    let cut = crate::engine::taskq::cut_briefs(&tasks);
    if let Some(taskq) = taskq.filter(|_| !oplog.unheard.is_empty() || cut > 0) {
        if let Some(session) = session_id(path) {
            let span = crate::taskq_journal::transcript_span(agent, path);
            let records: Vec<_> = crate::taskq_journal::session_records(
                taskq,
                project_path(path).as_deref(),
                &session,
                path,
                (oplog.unheard.len(), oplog.cut_heard as usize),
            )
            .into_iter()
            .filter(|r| crate::taskq_journal::within(r, span))
            .collect();
            if !oplog.unheard.is_empty() {
                crate::engine::taskq::recover_from_journal(&mut tasks, &records, &oplog.unheard);
            }
            crate::engine::taskq::whole_text_from_journal(&mut tasks, &records);
        }
    }
    let shared = |t: &crate::engine::tasks::TaskItem| crate::engine::tasks::is_shared_id(&t.id);
    if let Some(taskq) = taskq.filter(|_| tasks.items.iter().any(shared)) {
        if let Some(queue) =
            crate::taskq_journal::shared_tasks(taskq, project_path(path).as_deref())
        {
            crate::engine::tasks::status_from_shared(&mut tasks, &queue);
        }
    }
    let wants_text = tasks
        .items
        .iter()
        .any(|t| !t.subject.is_empty() && (t.description.is_empty() || t.active_form.is_empty()));
    if wants_text {
        if let Some(queue) = project_path(path).and_then(|d| crate::engine::taskq::queue_tasks(&d))
        {
            crate::engine::tasks::enrich_from_queue(&mut tasks, &queue);
        }
    }
    tasks
}

/// The fleets launched from the session at `path`, with their current members (#38).
///
/// Discovery-side, like [`session_tasks`]: it reads files beside the transcript and is never part
/// of a fold. A workflow's roster keeps changing after the lines that launched it are settled, so
/// it is read fresh where the answer is served rather than baked into the block stream.
pub fn session_runs(agent: Agent, path: &Path) -> Vec<crate::SpawnRoster> {
    crate::adapter::adapter(agent).spawn_rosters(path)
}

/// What `agent` calls the session at `path` — its name and its most recent prompt (see
/// [`SessionCard`]). `None` for an agent that names nothing, or a
/// session not yet named.
///
/// Discovery-side: this reads a file (or an agent's own store) and is never part of a fold.
pub fn session_card(agent: Agent, path: &Path) -> Option<crate::discover::SessionCard> {
    match crate::adapter::adapter(agent).session_card(path, None) {
        crate::discover::CardOutcome::Fresh { card, .. } => Some(card),
        // With no memo there is nothing to be `Unchanged` against, so an adapter cannot
        // legitimately answer that here — treat it as nothing named rather than assert.
        _ => None,
    }
}

/// [`session_card`] with the adapter's memoization state threaded through: hand back whatever the
/// previous call returned for this same path, and get the next one.
///
/// This is the form a **repeated** consumer wants — an index that re-derives titles on a timer.
/// The memo is opaque and discardable: losing it costs one cold derivation
/// (see [`CardMemo`]). Measured on Claude, the difference between
/// re-deriving and answering from a memo is ~0.96 ms versus ~1.3 µs per session.
pub fn session_card_memo(
    agent: Agent,
    path: &Path,
    memo: Option<&crate::discover::CardMemo>,
) -> crate::discover::CardOutcome {
    crate::adapter::adapter(agent).session_card(path, memo)
}

/// Many sessions in one operation-scoped call — see
/// [`TranscriptAdapter::session_cards`](crate::adapter::TranscriptAdapter::session_cards). All
/// `items` must belong to `agent`; a consumer spanning agents groups them first, which it has to
/// do anyway to pick the adapter.
pub fn session_cards(
    agent: Agent,
    items: &[(&Path, Option<&crate::discover::CardMemo>)],
) -> Vec<crate::discover::CardOutcome> {
    crate::adapter::adapter(agent).session_cards(items)
}

/// Is the `agent` label for `path` OWNERSHIP-PROVEN (#66)? True when the sniff
/// owned it (a distinctive in-band marker) OR the file sits inside that agent's own
/// transcript store (provenance — a normal `~/.claude/projects` session is Claude's
/// without any marker). False = merely-compatible: an arbitrary path whose format
/// parses but whose author is honestly unknown.
pub fn detection_owned(agent: Agent, path: &Path) -> bool {
    detect_agent_claimed(path).1 || crate::adapter::adapter(agent).store_contains(path)
}

/// Resolve which transcript to open, across agents, and return its path.
///
/// - `target` — an explicit selection, **either a filesystem path to a `.jsonl` transcript OR
///   a bare session id**, tried in that order: if the string names an existing file, that file
///   is used (and its agent is auto-detected on open); otherwise it's looked up as a session id
///   in each in-scope agent's store. `None` means "no explicit target — fall back to `latest`".
/// - `only` — restrict the search to a single agent's store; `None` searches every agent.
/// - `latest` — used only when `target` is `None`: pick the most-recent transcript for the
///   current directory (or its nearest ancestor that has sessions; cwd-matches first, no global
///   fallback) instead of erroring.
///
/// Precedence: `target` (as a path, then as a session id) → else `latest` → else: when the
/// cwd-scoped session set has exactly ONE candidate it is auto-selected (#51 — selection is
/// only demanded on genuine ambiguity; the non-interactive `--dump*` paths land here, while
/// the interactive default opens the picker and never reaches this branch), several
/// candidates `Err` listing them, zero `Err` with the no-session message.
pub fn resolve_any(only: Option<Agent>, target: Option<&str>, latest: bool) -> Result<PathBuf> {
    if let Some(t) = target {
        let as_path = PathBuf::from(t);
        if as_path.is_file() {
            return Ok(as_path);
        }
        // Session id: look in each in-scope agent's store via its adapter.
        for a in crate::adapter::adapters() {
            if only.is_none() || only == Some(a.agent()) {
                if let Some(hit) = a.resolve_id(t) {
                    return Ok(hit);
                }
            }
        }
        return Err(anyhow!(
            "no transcript found for '{t}' (not a file, and no session id match)"
        ));
    }
    // Scoped to the cwd or its nearest ancestor that has sessions — NOT the
    // global newest. `candidates_all` sorts cwd-matches first, then most-recent,
    // with no global fallback, so an unrelated directory's session never wins.
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut cands = candidates_all(only);
    if latest {
        return cands
            .into_iter()
            .next()
            .map(|c| c.path)
            .ok_or_else(|| anyhow!("no session found for {} or its ancestors", cwd.display()));
    }
    resolve_lone(&mut cands, &cwd)
}

/// The no-target-no-`--latest` fallback (#51): exactly one cwd-scoped candidate is
/// unambiguous — use it; several demand a selection (the error names them, newest
/// first); zero keeps the no-session message. Split from [`resolve_any`] so the
/// three-way rule is unit-testable without a real store.
fn resolve_lone(cands: &mut Vec<Candidate>, cwd: &Path) -> Result<PathBuf> {
    match cands.len() {
        1 => Ok(cands.remove(0).path),
        0 => Err(anyhow!(
            "no session found for {} or its ancestors — give a session id or a path",
            cwd.display()
        )),
        n => {
            let mut msg =
                format!("{n} sessions match this directory — give a session id or use --latest:");
            for c in cands.iter().take(10) {
                let id = transcript_stem(&c.path).unwrap_or("<unnamed>");
                let age = match c.mtime.elapsed() {
                    Ok(d) if d.as_secs() < 3600 => format!("{}m ago", d.as_secs() / 60),
                    Ok(d) if d.as_secs() < 86_400 => format!("{}h ago", d.as_secs() / 3600),
                    Ok(d) => format!("{}d ago", d.as_secs() / 86_400),
                    Err(_) => String::new(),
                };
                let snippet: String = c.snippet.chars().take(60).collect();
                msg.push_str(&format!("\n  {id}  [{}] {age}  {snippet}", c.agent.label()));
            }
            if n > 10 {
                msg.push_str(&format!("\n  … and {} more", n - 10));
            }
            Err(anyhow!(msg))
        }
    }
}

/// The literal group path a session gets when it recorded NEITHER a repo nor a cwd — the
/// sentinel that lands in a `p:(unknown)` key. It is part of the persisted key format
/// (`ignored.json`), so it is named here rather than spelled inline at each site: a consumer
/// hiding such a session stores exactly `p:(unknown)`. Not a filesystem location.
pub const UNKNOWN_GROUP: &str = "(unknown)";

/// Whether a session groups under a WORKSPACE (a `p:<path>` key) or under its AGENT (an
/// `a:<label>` key) — mirrors
/// [`workspace_anchored`](crate::adapter::TranscriptAdapter::workspace_anchored).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKeyKind {
    /// A workspace-anchored session, keyed by its repo / working directory.
    Project,
    /// A desktop-collaboration agent whose cwd is noise, keyed by the agent itself.
    Agent,
}

/// A session's GROUP identity — the ONE rule the monitor's rail and any other consumer
/// (agent-metrics) share, so the persisted `p:`/`a:` hide-list key is computed in exactly one
/// place (#27).
///
/// [`key`](Self::key) is not private to the monitor: it is written to `ignored.json`, so a
/// second tool that reproduced the rule by hand had to match all four folded decisions — anchor
/// vs agent, repo-wins-over-cwd, leaf-as-label, and the `p:`/`a:` string shape — byte-for-byte,
/// with no compiler help if it got one wrong. It drifted (agent-metrics keyed on the cwd alone,
/// so a session in a SUBDIR split off a group that appears nowhere in the monitor). Compute it
/// here instead. Hiding a project therefore hides the whole repo, subdirs included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionKey {
    /// `p:<path>` or `a:<agent label>` — the STABLE identity, and exactly the string a hide
    /// list stores. The one value [`hidden_by`](Self::hidden_by) tests.
    pub key: String,
    /// Which of the two keying rules produced [`key`](Self::key).
    pub kind: SessionKeyKind,
    /// What to display: the grouped path's leaf, or the agent's label.
    pub label: String,
    /// The grouped path — the repo root (else the cwd) for a [`Project`](SessionKeyKind::Project)
    /// key, `None` for an [`Agent`](SessionKeyKind::Agent) key. For a project session that
    /// recorded neither, this is `Some(`[`UNKNOWN_GROUP`]`)` — the literal `(unknown)` sentinel
    /// that key carries, NOT a real location.
    pub path: Option<PathBuf>,
}

impl SessionKey {
    /// Is this session's GROUP covered by a hide list — an exact match of [`key`](Self::key)
    /// against `keys`? The canonical replacement for the hand-rolled "test `p:<cwd>` OR
    /// `p:<repo_root>` and hope one is the one the monitor wrote" probing (#27): with one
    /// canonical key there is exactly one string to test.
    ///
    /// This is the GROUP axis only. A per-session hide entry (the monitor's `s:<id>`) is a
    /// separate axis a consumer that keeps one checks alongside this.
    pub fn hidden_by(&self, keys: &std::collections::BTreeSet<String>) -> bool {
        keys.contains(&self.key)
    }
}

/// The GROUP key ([`SessionKey`]) for the session at `transcript` — resolve its repo root and
/// cwd, then apply [`session_key_from`]. The entry point for a consumer that holds a transcript
/// path (the monitor's scan).
///
/// Resolves through [`project_path_for`] and [`repo_root_from`] specifically — matching the
/// monitor's scan (`index.rs`), NOT the pure [`first_cwd`]: a moved/renamed repo's DEAD recorded
/// cwd would key differently from where it now lives, silently diverging from the monitor. The
/// disk-grounded pair IS the rule; keep it. It takes the agent, as an Antigravity session's folder
/// is not in its transcript: without it every one keyed as [`UNKNOWN_GROUP`] (#s1237).
pub fn session_key(agent: Agent, transcript: &Path) -> SessionKey {
    let project = project_path_for(agent, transcript);
    let repo = project.clone().map(repo_root_from);
    session_key_from(agent, repo.as_deref(), project.as_deref())
}

/// The GROUP key ([`SessionKey`]) from ALREADY-RESOLVED paths — the pure form for a consumer
/// (agent-metrics) that persists a session's cwd and repo root and must not re-read a transcript
/// per row to draw a table. [`session_key`] is this over paths it resolves itself, so there is
/// still one rule.
///
/// The rule, all four decisions #27 extracts: an agent whose sessions are
/// [`workspace_anchored`](crate::adapter::TranscriptAdapter::workspace_anchored) keys by PROJECT
/// — the repo root when there is one, else the cwd, else [`UNKNOWN_GROUP`]; the key is `p:<that
/// path>` and the label its leaf. So a session that ran in a SUBDIR (a worktree, `repo/web`)
/// joins its repo's row instead of splitting off its own. A non-anchored agent (QoderWork, whose
/// cwd is noise) keys by AGENT: `a:<label>`, no path.
pub fn session_key_from(agent: Agent, repo_root: Option<&Path>, cwd: Option<&Path>) -> SessionKey {
    if crate::adapter::adapter(agent).workspace_anchored() {
        // repo wins over cwd (normalizes a subdir `cd` up to the one repo); the sentinel only
        // when the session recorded neither.
        let proj = repo_root
            .or(cwd)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(UNKNOWN_GROUP));
        let proj_str = proj.display().to_string();
        // Leaf as the label; the `p:` prefix + FULL path is the persisted hide key.
        let leaf = proj_str.rsplit('/').next().unwrap_or(&proj_str).to_string();
        SessionKey {
            key: format!("p:{proj_str}"),
            kind: SessionKeyKind::Project,
            label: leaf,
            path: Some(proj),
        }
    } else {
        let label = agent.label().to_string();
        SessionKey {
            key: format!("a:{label}"),
            kind: SessionKeyKind::Agent,
            label,
            path: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    /// Env-scoped store roots are process-global; two tests racing on them silently scan the
    /// developer's REAL store. Hold this for the whole window (the idiom the agent crates'
    /// discover tests already use).
    static STORE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The machine-wide sweep behind `--paths --all`: every adapter's store, tagged with the
    /// agent whose store held it (PROVENANCE — no sniffing), newest first, with a `mtime` a
    /// caller can filter on before opening anything. Store twins matter here: Claude and
    /// QoderWork transcripts are in-band identical, so a content sniff could not tell these
    /// two fixtures apart — only the store they came from can.
    #[test]
    fn store_all_sweeps_every_store_and_tags_by_provenance() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join(format!("crstoreall{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let line =
            |id: &str| format!(r#"{{"type":"user","cwd":"/tmp","sessionId":"{id}"}}"#) + "\n";

        let claude = base.join("claude");
        std::fs::create_dir_all(claude.join("-tmp-a")).unwrap();
        std::fs::write(claude.join("-tmp-a/c1.jsonl"), line("c1")).unwrap();
        let qw = base.join("qw");
        std::fs::create_dir_all(qw.join("-tmp-a")).unwrap();
        // Over MIN_TRANSCRIPT_BYTES: the QoderWork store drops sub-4KB throwaways (#111).
        std::fs::write(qw.join("-tmp-a/q1.jsonl"), line("q1").repeat(200)).unwrap();
        // Empty roots for the stores this test is not about, so a real one never leaks in.
        let empty = base.join("empty");
        std::fs::create_dir_all(&empty).unwrap();

        let home = std::env::var_os("ANTIGRAVITY_CLI_HOME");
        std::env::set_var("ANTIGRAVITY_CLI_HOME", &empty);
        std::env::set_var("CLAUDE_PROJECTS_DIR", &claude);
        std::env::set_var("QODERWORK_PROJECTS_DIR", &qw);
        std::env::set_var("QWENWORK_PROJECTS_DIR", &empty);
        std::env::set_var("QODER_PROJECTS_DIR", &empty);
        std::env::set_var("CODEX_SESSIONS_DIR", &empty);
        // Codex's machine-wide store also includes `<CODEX_HOME>/archived_sessions`.
        // Isolate that root as well so this fixture never reads the developer's archive.
        std::env::set_var("CODEX_HOME", base.join("codex"));
        let all = store_all(None);
        let claude_only = store_all(Some(Agent::CLAUDE));
        match home {
            Some(home) => std::env::set_var("ANTIGRAVITY_CLI_HOME", home),
            None => std::env::remove_var("ANTIGRAVITY_CLI_HOME"),
        }
        for v in [
            "CLAUDE_PROJECTS_DIR",
            "QODERWORK_PROJECTS_DIR",
            "QWENWORK_PROJECTS_DIR",
            "QODER_PROJECTS_DIR",
            "CODEX_SESSIONS_DIR",
            "CODEX_HOME",
        ] {
            std::env::remove_var(v);
        }

        let seen: Vec<(&str, String)> = all
            .iter()
            .map(|e| {
                (
                    e.agent.label(),
                    e.path.file_name().unwrap().to_string_lossy().into_owned(),
                )
            })
            .collect();
        assert_eq!(
            seen.len(),
            2,
            "one per store, sub-agent dirs excluded: {seen:?}"
        );
        assert!(seen.contains(&("claude", "c1.jsonl".into())), "{seen:?}");
        assert!(seen.contains(&("qoderwork", "q1.jsonl".into())), "{seen:?}");
        assert!(all.iter().all(|e| e.mtime > 0.0), "mtime is populated");
        // Newest first — the order a windowed consumer walks.
        assert!(all[0].mtime >= all[1].mtime, "sorted newest-first");
        assert_eq!(claude_only.len(), 1, "--agent filters the sweep");
        assert_eq!(claude_only[0].agent, Agent::CLAUDE);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The no-target-no-`--latest` rule (#51): one cwd-scoped candidate is
    /// unambiguous and auto-selects; several error NAMING each (id, agent, snippet)
    /// so the user can pick; zero keeps the no-session error.
    #[test]
    fn lone_candidate_auto_selects_and_ambiguity_names_the_choices() {
        let cand = |stem: &str, snippet: &str| Candidate {
            path: PathBuf::from(format!("/store/{stem}.jsonl")),
            mtime: SystemTime::now(),
            project: "proj".into(),
            snippet: snippet.into(),
            cwd_affinity: true,
            agent: Agent::CLAUDE,
        };
        let cwd = PathBuf::from("/w/proj");
        // Exactly one → auto-selected.
        let mut one = vec![cand("aaaa-1111", "fix the parser")];
        assert_eq!(
            resolve_lone(&mut one, &cwd).unwrap(),
            PathBuf::from("/store/aaaa-1111.jsonl")
        );
        // Two → error names both ids and the snippets.
        let mut two = vec![
            cand("aaaa-1111", "fix the parser"),
            cand("bbbb-2222", "add the exporter"),
        ];
        let err = resolve_lone(&mut two, &cwd).unwrap_err().to_string();
        assert!(err.contains("2 sessions match"), "{err}");
        assert!(
            err.contains("aaaa-1111") && err.contains("bbbb-2222"),
            "{err}"
        );
        assert!(
            err.contains("fix the parser") && err.contains("--latest"),
            "{err}"
        );
        // Zero → the no-session error.
        let err = resolve_lone(&mut Vec::new(), &cwd).unwrap_err().to_string();
        assert!(err.contains("no session found"), "{err}");
    }

    #[test]
    fn detect_agent_sniffs_transcript_shape() {
        let dir = std::env::temp_dir();
        let codex = dir.join(format!("detect-codex-{}.jsonl", std::process::id()));
        std::fs::write(
            &codex,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"cwd\":\"/x\"}}\n",
        )
        .unwrap();
        let claude = dir.join(format!("detect-claude-{}.jsonl", std::process::id()));
        std::fs::write(
            &claude,
            "{\"sessionId\":\"abc\",\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
        )
        .unwrap();

        // QoderWork: Claude-format lines under a `runtime-config` head — the head also
        // carries `sessionId`, so Claude's adapter CAN parse it, but QoderWork OWNS the
        // distinctive head and ownership outranks can-parse (#59) — no carve-out in
        // Claude's sniff, and detection stays order-independent.
        let qoderwork = dir.join(format!("detect-qw-{}.jsonl", std::process::id()));
        std::fs::write(
            &qoderwork,
            "{\"type\":\"runtime-config\",\"sessionId\":\"abc\",\"model\":\"qwork-ultimate\",\"timestamp\":1785068132048}\n",
        )
        .unwrap();

        assert_eq!(detect_agent(&codex), Agent::CODEX);
        assert_eq!(detect_agent(&claude), Agent::CLAUDE);
        assert_eq!(detect_agent(&qoderwork), Agent::QODERWORK);
        // The claim levels behind that: Claude claims CanParse on QW's head; QW Owns it.
        {
            use crate::adapter::{adapter, SniffClaim};
            let head: Value =
                serde_json::from_str("{\"type\":\"runtime-config\",\"sessionId\":\"abc\"}")
                    .unwrap();
            assert_eq!(adapter(Agent::CLAUDE).sniff(&head), SniffClaim::CanParse);
            assert_eq!(adapter(Agent::QODERWORK).sniff(&head), SniffClaim::Owns);
        }
        // A missing/empty file falls back to Claude.
        assert_eq!(detect_agent(Path::new("/nonexistent.jsonl")), Agent::CLAUDE);

        std::fs::remove_file(&codex).ok();
        std::fs::remove_file(&claude).ok();
        std::fs::remove_file(&qoderwork).ok();
    }

    /// #27, the interchange format itself: an anchored agent keys by PROJECT, repo wins over
    /// cwd, and a SUBDIR session collapses to the SAME `p:<repo>` string as a root-cwd one —
    /// the drift that split agent-metrics off its own phantom group. The `assert_eq!`s pin the
    /// exact persisted bytes, so any future change to the key shape fails loudly here.
    #[test]
    fn session_key_from_pins_the_project_hide_key() {
        let repo = Path::new("/Users/me/proj");
        let subdir = Path::new("/Users/me/proj/web");

        // A session that ran in a subdir: repo wins, so the key is the repo, not the subdir.
        let k = session_key_from(Agent::CLAUDE, Some(repo), Some(subdir));
        assert_eq!(k.key, "p:/Users/me/proj");
        assert_eq!(k.kind, SessionKeyKind::Project);
        assert_eq!(k.label, "proj");
        assert_eq!(k.path.as_deref(), Some(repo));

        // A root-cwd session in the same repo → byte-identical key: they share ONE group.
        let root = session_key_from(Agent::CLAUDE, Some(repo), Some(repo));
        assert_eq!(root.key, k.key);

        // No repo (session under no `.git`): fall back to the cwd, key on it.
        let cwd_only = session_key_from(Agent::CLAUDE, None, Some(subdir));
        assert_eq!(cwd_only.key, "p:/Users/me/proj/web");
        assert_eq!(cwd_only.label, "web");
    }

    /// A non-anchored agent (QoderWork — its cwd is noise) keys by AGENT regardless of any
    /// path, and a session that recorded neither repo nor cwd lands on the named sentinel.
    #[test]
    fn session_key_from_agent_and_unknown_sentinel() {
        // Agent-keyed: the repo/cwd handed in are ignored, the key is `a:<label>`, no path.
        let a = session_key_from(Agent::QODERWORK, Some(Path::new("/whatever")), None);
        assert_eq!(a.key, "a:qoderwork");
        assert_eq!(a.kind, SessionKeyKind::Agent);
        assert_eq!(a.label, "qoderwork");
        assert_eq!(a.path, None);

        // Anchored but nothing recorded → the `(unknown)` sentinel, carried in both key and path.
        let u = session_key_from(Agent::CLAUDE, None, None);
        assert_eq!(u.key, format!("p:{UNKNOWN_GROUP}"));
        assert_eq!(u.key, "p:(unknown)");
        assert_eq!(u.path.as_deref(), Some(Path::new(UNKNOWN_GROUP)));
    }

    /// `hidden_by` collapses the old "test `p:<cwd>` OR `p:<repo_root>`" probing into ONE exact
    /// match: a hide list holding just the canonical repo key covers the subdir session, while
    /// the subdir's own path — the string agent-metrics used to store — does not.
    #[test]
    fn hidden_by_matches_the_one_canonical_key() {
        let k = session_key_from(
            Agent::CLAUDE,
            Some(Path::new("/Users/me/proj")),
            Some(Path::new("/Users/me/proj/web")),
        );
        let hide_repo: std::collections::BTreeSet<String> =
            ["p:/Users/me/proj".to_string()].into_iter().collect();
        assert!(
            k.hidden_by(&hide_repo),
            "canonical repo key covers the subdir session"
        );

        let hide_subdir: std::collections::BTreeSet<String> =
            ["p:/Users/me/proj/web".to_string()].into_iter().collect();
        assert!(
            !k.hidden_by(&hide_subdir),
            "the subdir path is NOT the group key — this is the drift #27 kills"
        );
    }

    /// The transcript form resolves through `project_path_for` (disk-grounded), NOT the
    /// pure `first_cwd` — so a session whose cwd is a subdir keys on the repo the `.git` walk
    /// finds, matching the monitor's scan.
    #[test]
    fn session_key_resolves_repo_from_a_transcript() {
        let pid = std::process::id();
        let base = std::env::temp_dir().join(format!("crsk{pid}"));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("myrepo");
        let sub = repo.join("crate").join("src");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let t = base.join("s.jsonl");
        std::fs::write(
            &t,
            format!("{{\"type\":\"user\",\"cwd\":\"{}\"}}\n", sub.display()),
        )
        .unwrap();

        let k = session_key(Agent::CLAUDE, &t);
        assert_eq!(k.key, format!("p:{}", repo.display()));
        assert_eq!(k.path.as_deref(), Some(repo.as_path()));
        assert_eq!(k.label, "myrepo");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1237: Antigravity's transcript names no folder; a file of its store does. The session is
    /// in its repository all the same, from a subfolder and from a worktree (whose `.git` is a file).
    #[test]
    fn a_session_whose_folder_is_beside_its_transcript_is_in_its_repository() {
        let base = std::env::temp_dir().join(format!("crskagy{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (repo, worktree) = (base.join("garden"), base.join("wt"));
        for dir in [&repo.join(".git"), &repo.join("beds/north"), &worktree] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(worktree.join(".git"), "gitdir: elsewhere\n").unwrap();
        let mut folders = serde_json::Map::new();
        for (n, (cwd, root)) in [
            (repo.join("beds/north"), &repo),
            (worktree.clone(), &worktree),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("{n}{n}{n}{n}{n}{n}{n}{n}-0000-4000-8000-000000000000");
            let logs = base
                .join("store/brain")
                .join(&id)
                .join(".system_generated/logs");
            std::fs::create_dir_all(&logs).unwrap();
            let t = logs.join("transcript_full.jsonl");
            std::fs::write(&t, r#"{"type":"USER_INPUT","content":"count the nests"}"#).unwrap();
            folders.insert(cwd.display().to_string(), id.into());
            std::fs::create_dir_all(base.join("store/cache")).unwrap();
            std::fs::write(
                base.join("store/cache/last_conversations.json"),
                serde_json::to_vec(&folders).unwrap(),
            )
            .unwrap();
            assert_eq!(repo_root(&t), None, "the transcript itself names none");
            assert_eq!(repo_root_for(Agent::ANTIGRAVITY, &t).as_ref(), Some(root));
            let k = session_key(Agent::ANTIGRAVITY, &t);
            assert_eq!(k.key, format!("p:{}", root.display()));
        }
        // An agent whose transcript names it answers as before.
        let t = base.join("s.jsonl");
        let line = serde_json::json!({"type": "user", "cwd": repo.join("beds/north")});
        std::fs::write(&t, format!("{line}\n")).unwrap();
        assert_eq!(repo_root_for(Agent::CLAUDE, &t), repo_root(&t));
        assert_eq!(repo_root(&t), Some(repo));
        assert_eq!(session_key(Agent::QODERWORK, &t).key, "a:qoderwork");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1241: the same, asked by the agent alone.
    #[test]
    fn one_agent_keeps_its_sessions_folder_beside_the_transcript() {
        let beside: Vec<_> = crate::adapter::adapters()
            .iter()
            .map(|a| a.agent())
            .filter(|&agent| folder_beside_transcript(agent))
            .collect();
        assert_eq!(beside, [Agent::ANTIGRAVITY]);
    }

    #[test]
    fn ancestors_start_at_cwd_are_parent_chain_and_stop_before_home() {
        let dirs = ancestors_below(&std::env::current_dir().unwrap(), home_dir().as_deref());
        let cwd = std::env::current_dir().unwrap();
        let home = home_dir();
        // #69: outside $HOME (or at it, or with no $HOME) there is NO auto-discovery.
        let inside_home = home
            .as_deref()
            .is_some_and(|h| cwd != h && cwd.starts_with(h));
        if !inside_home {
            assert!(
                dirs.is_empty(),
                "cwd outside $HOME must not probe: {dirs:?}"
            );
            return;
        }
        assert!(!dirs.is_empty(), "should include at least the cwd");
        assert_eq!(dirs[0], cwd, "nearest first = cwd");
        // Each entry is the parent of the previous.
        for w in dirs.windows(2) {
            assert_eq!(w[1], w[0].parent().unwrap(), "not a parent chain: {w:?}");
        }
        // $HOME itself is never probed; the chain's last entry sits directly under it.
        let home = home.unwrap();
        assert!(!dirs.contains(&home), "must stop BEFORE $HOME: {dirs:?}");
        assert_eq!(dirs.last().unwrap().parent().unwrap(), home);
    }

    /// #66: ownership is sniff-marker OR store-provenance. An arbitrary-path
    /// Claude-format file is merely compatible (parse dispatch unaffected); the
    /// same bytes inside Claude's own store are ownership-proven; a Codex head is
    /// sniff-owned anywhere.
    #[test]
    fn detection_ownership_combines_sniff_and_provenance() {
        // Reads the REAL store through `projects_dir()`, so it must not run while another
        // test has the store roots pointed at a fixture — see `STORE_ENV`.
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir();
        let stray = dir.join(format!("own-stray-{}.jsonl", std::process::id()));
        std::fs::write(
            &stray,
            "{\"sessionId\":\"abc\",\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
        )
        .unwrap();
        let (agent, sniff_owned) = detect_agent_claimed(&stray);
        assert_eq!(agent, Agent::CLAUDE);
        assert!(!sniff_owned, "claude format alone proves nothing");
        assert!(
            !detection_owned(Agent::CLAUDE, &stray),
            "arbitrary path: merely compatible"
        );
        let codex = dir.join(format!("own-codex-{}.jsonl", std::process::id()));
        std::fs::write(
            &codex,
            "{\"type\":\"session_meta\",\"payload\":{\"id\":\"s1\",\"cwd\":\"/x\"}}\n",
        )
        .unwrap();
        assert!(
            detection_owned(Agent::CODEX, &codex),
            "codex head is sniff-owned anywhere"
        );
        // Store provenance: the same Claude-format bytes inside the Claude store.
        let in_store = claude_replay_agents::claude_discover::projects_dir()
            .join("own-test-proj")
            .join("own-in-store.jsonl");
        if std::fs::create_dir_all(in_store.parent().unwrap()).is_ok()
            && std::fs::copy(&stray, &in_store).is_ok()
        {
            assert!(
                detection_owned(Agent::CLAUDE, &in_store),
                "store provenance proves ownership"
            );
            let _ = std::fs::remove_dir_all(in_store.parent().unwrap());
        }
        std::fs::remove_file(&stray).ok();
        std::fs::remove_file(&codex).ok();
    }

    /// #69 (supersedes #62's bare-root guard): auto-discovery is scoped strictly
    /// inside the home directory. A cwd outside `$HOME`, at `$HOME` itself, or
    /// with no `$HOME` probes NOTHING — and a probed chain never includes `$HOME`,
    /// so a store dir recorded AT home (QoderWork's `-Users-<name>`) or at `/`
    /// (its `-` dir, #62) can never match.
    #[test]
    fn ancestors_are_scoped_strictly_inside_home() {
        let home = Some(Path::new("/Users/hong"));
        // Outside home → nothing (this cwd used to leak `/`-recorded sessions, #62).
        assert_eq!(
            ancestors_below(Path::new("/private/tmp/some/scratch"), home),
            Vec::<PathBuf>::new()
        );
        // Home itself → nothing (QoderWork records some sessions' project dir AS home).
        assert_eq!(
            ancestors_below(Path::new("/Users/hong"), home),
            Vec::<PathBuf>::new()
        );
        // The bare root and no-home are equally barren.
        assert_eq!(ancestors_below(Path::new("/"), home), Vec::<PathBuf>::new());
        assert_eq!(
            ancestors_below(Path::new("/Users/hong/w/repo"), None),
            Vec::<PathBuf>::new()
        );
        // Inside home → cwd up to (never including) home, nearest first.
        assert_eq!(
            ancestors_below(Path::new("/Users/hong/w/repo"), home),
            vec![
                PathBuf::from("/Users/hong/w/repo"),
                PathBuf::from("/Users/hong/w")
            ]
        );
    }
}
