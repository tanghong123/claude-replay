//! **QoderWork's transcript discovery** — the QoderWork half of the shared `discover`
//! interface. QoderWork is a Claude-Code-format client whose store layout is identical
//! (`~/.qoderwork/projects/<slug>/<id>.jsonl`, same slug convention), so this is a thin
//! wrapper over `claude_discover`'s root-parameterized internals — only the root (and the
//! agent tag on candidates) differ. Parsing likewise delegates to the Claude implementations
//! (see the `QoderWorkAdapter` in `adapter.rs`); the one format difference is the
//! `runtime-config` head line, which drives detection.

use claude_replay_engine::seam::{Agent, Candidate, CardMemo, CardOutcome, SessionCard, SpawnLink};
use std::path::{Path, PathBuf};

/// Where an agent of the QoderWork family keeps everything. QoderWork is the first; an agent
/// derived from it writes the same store layout, sidecars and title database under its own names,
/// so the family's discovery takes a `Home` rather than hard-coding one.
pub(crate) struct Home {
    pub(crate) agent: Agent,
    /// `~/<dir>/projects/<slug>/<id>.jsonl` — the transcripts.
    pub(crate) dir: &'static str,
    /// Overrides the projects root (tests, alternate installs).
    pub(crate) projects_env: &'static str,
    /// `~/Library/Application Support/<app>/data/agents.db` — the title database (macOS).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    app: &'static str,
    /// Overrides the title database.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    db_env: &'static str,
}

/// The family's own top-level record types, known to its adapters alone (#359), and to the Qoder
/// store's, whose desktop app runs the family's engine (#s468). Looked at on the real stores (keys
/// and value types, no content): `runtime-config` {model, reasoningEffort, contextWindow,
/// generation, timestamp} — the family's metrics already record context and effort;
/// `workspace-directories` {directories: list} and `worktree-state` {worktreeSession: null so far} —
/// bookkeeping; `active-leaf` {leafUuid, explicit, timestamp, compactBoundaryUuid?} — names the live
/// branch of a rewound conversation, which the page does not draw as branches (revisit if it ever
/// does). `runtime-config.model` is read by the metrics fold: a reply naming the router buckets
/// under the head's selection; the other records carry nothing the page renders.
pub(crate) const FAMILY_RECORD_TYPES: &[&str] = &[
    "active-leaf",
    "runtime-config",
    "workspace-directories",
    "worktree-state",
];

/// The `system` subtypes the family writes that Claude Code does not, which Claude's decoder folds
/// for the family's adapters and the Qoder store's alone (#s377, #s468), so a Claude Code record
/// that ever takes the name is still reported. `api_retry` is one record per retry of a failed API
/// request, the family's form of Claude Code's `api_error`, and is drawn as that is: `{level:
/// "error", content, error, error_status, attempt, max_retries, retry_delay_ms}`. Measured
/// 2026-11-06 on aries-black: 18 Qwenwork records (1.1.59, 1.1.71) and 15 QoderWork records, all in
/// sub-agent transcripts, the assistant's reply right after it in 17 of the 18. `files_changed` is
/// the opencode mirror's own (#s662): the files one of the engine's steps changed, `{files: [<an
/// absolute path>…]}`, drawn as a note naming them; neither client writes it.
pub(crate) const FAMILY_SYSTEM_SUBTYPES: &[&str] = &["api_retry", super::opencode::FILES_CHANGED];

/// The top-level keys the family writes on Claude's record types beyond Claude's own (#361), from
/// the 2026-10-02 census of the QoderWork and Qwenwork stores (keys only): known to the family's
/// adapters, and the Qoder store's (#s468), alone, as its head rows are (#359).
pub(crate) const FAMILY_RECORD_KEYS: &[&str] = &[
    // On the family's SYSTEM records too (Claude writes it on user records only); the first
    // sweep's report on a QoderWork compaction (2026-10-02).
    "isCompactSummary",
    // Once, on a QoderWork assistant record flagged `isApiErrorMessage`: the client's fallback
    // wording for the failure. The record's own message, which the page shows as the API error
    // (#236), already says what failed; looked at in the first sweep (2026-10-02).
    "errorFallbackMessage",
    // #s375 (Qwenwork 1.1.71, measured 2026-11-06 on aries-black): the error's code on the same
    // `isApiErrorMessage` record, beside `error`, `errorDetails` and `errorFallbackMessage`. Met on
    // ONE record, in a sub-agent transcript: "402", with `error` "billing_error". The client's
    // bundled SDK builds the record from the code and the fallback text, and its own window looks
    // the code up in a table of its own wording, which the transcript does not keep; the record's
    // text is the fallback, which the page draws as the failure note. The code is not in that
    // text, and this one's text names no billing, credit or quota cause. The owner chose on #s483
    // that a failure a retry cannot fix says so ahead of the client's words (#s484): the record's
    // `error` "billing_error" is one by Claude Code's own rule, so its note opens with "A retry
    // cannot fix this · " and this code stays unread. The SDK can also write
    // `isContentFilteredMessage` here, not yet met, to be judged as its own row. REVISIT: the key
    // on a record NOT flagged `isApiErrorMessage`, or on one whose text is empty or "[No
    // content]", where the code would be the only cause left.
    "displayErrorCode",
    "parent_tool_use_id",
    "humanInput",
    "requestSetId",
    "requestTokenAnchor",
    // #s397 (Qwenwork 1.1.71, measured 2026-11-06 on aries-black): an integer on an assistant
    // record salvaged from a reply whose stream FAILED partway. The client's bundled worker sets it
    // in one place, under the failed stream's snapshot: each block that had arrived is written as
    // an assistant record carrying the block's index there, then the failure as an API-error record
    // (`error`, `errorDetails`, and `displayErrorCode` 406 for a refusal), as Claude Code flags a
    // reply cut off with Esc (`isAbortedMidStream`, #s305). Met on ONE record in the whole store,
    // in a sub-agent transcript: the value 0, one text block, `stop_reason` null, no usage, the
    // next record the API error (`error` "unknown"). Read (`cut_off_text`): the text is an
    // `AssistantCutOff` block, drawn with the cut-off line above the failure note; `--json`
    // still says `assistant`. No usage arrives for the partial, so the cost counts none for it.
    // Kept to the family's list, so a Claude Code record carrying it is still news. REVISIT: (1)
    // the key on a record holding a `tool_use` or `thinking` block, where a call that never ran
    // would be drawn as one that did (#s305's own REVISIT); (2) a value that is not a
    // non-negative integer, which reads as no mark; (3) a salvaged record NOT followed by an
    // API-error record; (4) a Claude Code record carrying it.
    "partialStreamIndex",
    "requiresActiveLeafCommit",
    "attempt",
    "max_retries",
    "retry_delay_ms",
    "error_status",
    "status",
    "request_id",
    "request_set_id",
    "model_key",
    "queue_type",
    "queue_count",
    "wait_time_ms",
    "queue_wait_elapsed_ms",
    "queue_max_wait_ms",
    "service_available",
    // Qwenwork 1.1.71 (#s228, measured 2026-10-23): only on the user records that open a turn,
    // naming the model the turn was sent to. Where present it matched the `runtime-config`
    // head's selection on every keyed turn (12/12 across three switch sessions, 2026-11-18),
    // but some turn-openers carry no key at all (2 of 3 in one session), so the metrics fold
    // reads the head, which the client rewrites on every picker change. Revisit if the key
    // turns up on a tool result, an `isMeta` or a non-user record.
    "businessModelKey",
    // #s468 (the Qoder desktop app, client 1.1.86-hotfix.2, measured 2026-11-13 on hong-devserver,
    // one session in the Qoder store, keys and value types only): an object `{product: "app",
    // type: "agent", id, model_key: "auto"}` on the 2 user records that open a turn, beside
    // `businessModelKey` "auto", its `id` the record's `requestSetId`. The sibling of
    // `businessModelKey`: the product surface and the model key the turn was sent with, where
    // the reply's `message.model` names the router for this family (the fold resolves it
    // through the head). REVISIT if `model_key` names a concrete model that differs from the
    // head's selection, or the key turns up on another record type.
    "businessIdentity",
    // #s468 (same session): a uuid string on every assistant record (28), constant over the
    // records of one API answer and paired one to one with `requestTokenAnchor.requestId`, which
    // already groups an answer. The NESTED id is the one meant here, and saying so matters: this
    // client writes no TOP-LEVEL `requestId` at all — the key the fold's usage dedup reads, so a
    // reader who takes the pairing for THAT key concludes the opposite of the truth, as #s851
    // did. 0 of the 28 answers HERE carry it, and 0 of 3,602 across both stores, every one of
    // those a client's own record: the 3,574 beyond these 28 are the other agent's, measured on
    // hong-devserver, which has a native store and no mirror of ours. So the count that speaks
    // for THIS client is still the 28. REVISIT if one `responseGroupId` spans several ids: a
    // retried or continued answer the page might want to join. (`responseGroupId` is this
    // agent's alone: 0% on the qwork mirrors, so it is no key for the family.)
    "responseGroupId",
    // #s662: the opencode mirror's `files_changed` record, the absolute paths one of the
    // engine's steps changed (measured 2026-11-23 on aries-black: 53 patch parts, 1 to 17 paths
    // each, every one under its chat's folder). Read by the family's decoder (the note).
    "files",
    // !111 (Qoder CLI 1.1.86-hotfix.5, measured 2026-11-30 on a colleague's Mac: 278 records,
    // every one on a `compact_boundary` system line; QoderWork: 0 on that box): the
    // summarization call's own usage — `input_tokens`/`output_tokens`/`cache_*`, `credits`,
    // `billable` — where the boundary line itself carries no `message.usage`. Since CLI
    // 1.1.86 the compaction's credits live only here, so the metrics fold reads it
    // (claude/metrics.rs). REVISIT if the key turns up on a non-`compact_boundary` record,
    // or Claude Code ever writes it: it is deliberately absent from Claude's
    // `RECORD_KEYS_BY_TYPE`, and a Claude-side sighting means the format moved.
    "compactUsage",
    // #s926 (Qoder CLI 1.1.86-hotfix.17, measured 2026-12-08 on denali over that box's whole Qoder
    // store): the boolean true on the user record that opens a sub-agent's transcript, after its
    // `promptId` (the parent session's id) on a record already marked `isSidechain`. Met on 2
    // records, line 1 of each of the store's only 2 sub-agent transcripts, both of one session and
    // each started by one of its 2 Agent calls; never on a main-session record, never another
    // value. Unread: the Agents pane already names each sub-agent, its type and its prompt, and
    // with no sub-agent of this client lacking the key it says no more than "this is a sub-agent",
    // which the transcript says. REVISIT: (1) a false value, or a sub-agent transcript of this
    // client without the key (it would then tell one kind of sub-agent from another, which the
    // Agents pane might show); (2) the key on a main-session record, on a record other than a
    // sub-agent's first prompt, or on a record that is not `user`.
    "isDelegatedTask",
    // #s1096 (Qoder CLI 1.1.102-hotfix.6, measured 2026-12-17 on denali over the one compaction of
    // that box's one Qoder session, keys and value types only): the boolean true on the records the
    // client writes to rebuild the context right after a compaction. That is the user record
    // carrying the continuation summary (beside `isCompactSummary` and `isVisibleInTranscriptOnly`)
    // and the 6 context attachments written again after it (`skill_listing`, `environment`,
    // `mcp_instructions_delta`, `mcp_lazy_tools_delta`, `agent_listing_delta`, `session_context`),
    // each a type in Claude's `ATTACHMENT_TYPES_KNOWN` that draws nothing. The same types written
    // at the session's start and before the compaction carry no such key, and neither does the
    // restored-files attachment written after them. Unread: client bookkeeping, since the boundary
    // and `isCompactSummary` already draw the compaction and its summary. Kept to the family's
    // list, so a Claude Code record carrying it is still news. REVISIT: a false value, or the key
    // on a record type other than `user` or `attachment`.
    "isCompactionPrefix",
    // #s1096 (same compaction): on the `compact_boundary` system record, beside
    // `isCompactSummary`, `compactMetadata` and `compactUsage`, an array of one UUID-shaped
    // string: the request id of the summarization call. Unread: the fold already counts that call
    // once, keyed `compact:<record uuid>` (claude/metrics.rs), and the page shows no request id
    // for answers either. It is a client-written alternative to that minted id, for #s777 and
    // #s784 to weigh. REVISIT: more than one id (several summarization calls in one compaction,
    // which the fold counts as one call), or the key on a record other than `compact_boundary`.
    "modelRequestIds",
    // #s1165 (the Qoder desktop app, client 1.1.102-hotfix.6, measured 2026-12-22 on denali over
    // that box's whole Qoder store): the structured cause of a failed answer, on the
    // `isApiErrorMessage` record beside `error` ("unknown") and `errorDetails`: an object of four
    // keys, `{kind: "invalid_request", status: 423, providerSource: "qoder", causeCodes:
    // ["101400", "423"]}`. Met on ONE record, in a main session. Unread: the record's own text,
    // which the page draws as the failure note, already names the status and the cause (a server
    // that was draining), and the rest is the provider's bookkeeping. `kind` in particular must
    // not reach `retry_cannot_fix`: it says `invalid_request` here for a failure that passes by
    // itself. Kept to the family's list, so a Claude Code record carrying it is still news.
    // REVISIT: (1) a failure a retry cannot fix (billing, credits, quota) whose class is only in
    // `kind` while `error` says "unknown": `retry_cannot_fix` reads `resendCannotCure` and `error`
    // "billing_error" alone, so the page would lose the mark the owner chose on #s483 (#s484);
    // (2) a record whose text is empty or names no cause, where this would be the only cause left;
    // (3) the key on a record not flagged `isApiErrorMessage`; (4) a new key inside the object,
    // which this census of top-level keys does not see.
    "modelError",
];

/// The keys the family writes inside an answer's `message.usage` beyond Claude Code's own (#s882),
/// known to the family's adapters and the Qoder store's alone, as `FAMILY_RECORD_KEYS` are: the
/// shared decoder reports for them under `claude`, so without this list each would read as a
/// Claude Code key, and a Claude Code record carrying one is still news. No Qoder or QoderWork
/// store was on denali when this list was made (2026-12-06), so the Qoder keys come from the shapes
/// the tests pin; the Qwenwork mirrors there (24 transcripts with their sub-agents, 1,927 usage
/// objects) carry Claude's four token counts alone. A Qoder CLI store is on denali since (one
/// session, client 1.1.86-hotfix.17): the daily review that first read it, on 2026-12-08, filed
/// a tool result's keys and a record key from it (#s925, #s926) and no usage key. Resumed on
/// client 1.1.102-hotfix.6, that session's answers write a Claude-shaped `message.usage` (the four
/// token counts, `server_tool_use`, `service_tier`, `cache_creation`, `inference_geo` and more),
/// and the review of 2026-12-09 filed a value (#s951) and a key (#s950) from it.
///
/// A key of Claude Code's own is listed here only for words the family writes that Claude Code
/// does not (`family_usage_value_known` in the Claude model), so the same word on a Claude Code
/// record still reports.
pub(crate) const FAMILY_USAGE_KEYS: &[&str] = &[
    // Read: Qoder's and QoderWork's money, the deduction (`design/qoder-credits-usd.md` INV-1).
    crate::agents::claude::metrics::USAGE_CREDITS,
    // Read: `false` on a failed call, which deducts nothing, so its credits are skipped.
    "billable",
    // Ignored: the figure before the client's adjustment; `credits` is the one deducted (A-1).
    "original_credits",
    // Ignored: QoderWork's id of the request (the shape pinned 2026-08-27). The fold keys an
    // answer by `message.id` and the top-level `requestId`.
    "request_id",
    // Read: what the opencode engine figured a step cost, as the Qwenwork mirror writes it (#s662),
    // only where above zero.
    crate::agents::claude::metrics::USAGE_COST_USD,
    // Read (#s950): the share of its context the Qoder CLI says an answer used, a float 0 to 1,
    // the last key of its usage from 1.1.102-hotfix.6. Measured on denali, 2026-12-09, value types
    // only: all 22 usage objects of its one session, rising from about 0.07 to about 0.10, never
    // falling; its heads write `contextWindow` null, so it is the session's one context fact. The
    // fold keeps the latest (`RuntimeInfo::context_used_ratio`), and the context row and the
    // footer read context left from it.
    crate::agents::claude::metrics::USAGE_CONTEXT_RATIO,
    // #s951: Claude Code's region key, listed for the family's empty word. Measured on denali,
    // 2026-12-09, value types only: the Qoder CLI (1.1.102-hotfix.6) writes it as the empty string
    // on all 22 usage objects of its one session, with no other word anywhere in the Qoder store,
    // beside four token counts of 0 (those answers' cost is their credits). The empty word names
    // no region, and the cost reads US-only inference from exactly `us`, so it carries no
    // surcharge. Any other word reports here as it does for Claude Code.
    crate::agents::claude::metrics::USAGE_INFERENCE_GEO,
];

/// QoderWork itself.
pub(crate) const QODERWORK: Home = Home {
    agent: Agent::QODERWORK,
    dir: ".qoderwork",
    projects_env: "QODERWORK_PROJECTS_DIR",
    app: "QoderWork",
    db_env: "QODERWORK_DB",
};

/// Qwenwork (#358) — derived from QoderWork: `~/.qwenworkcn/projects`, and its titles in
/// `~/Library/Application Support/QwenWorkCN/data/agents.db`.
pub(crate) const QWENWORK: Home = Home {
    agent: Agent::QWENWORK,
    dir: ".qwenworkcn",
    projects_env: "QWENWORK_PROJECTS_DIR",
    app: "QwenWorkCN",
    db_env: "QWENWORK_DB",
};

/// Root under which an agent of the family writes per-project transcript dirs.
pub(crate) fn projects_dir_for(home: &Home) -> PathBuf {
    if let Ok(p) = std::env::var(home.projects_env) {
        return PathBuf::from(p);
    }
    let user = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    Path::new(&user).join(home.dir).join("projects")
}

/// QoderWork sessions scoped strictly to `cwd` or its nearest ancestor that has sessions —
/// the same no-global-fallback scoping as the Claude store.
pub fn candidates_scoped(cwd: &Path) -> Vec<Candidate> {
    candidates_scoped_for(&QODERWORK, cwd)
}

/// [`candidates_scoped`] for any agent of the family.
pub(crate) fn candidates_scoped_for(home: &Home, cwd: &Path) -> Vec<Candidate> {
    let mut out = Vec::new();
    for root in roots_for(home) {
        out.extend(crate::agents::claude::discover::candidates_scoped_in(
            &root,
            home.agent,
            cwd,
            claude_replay_engine::seam::home_dir().as_deref(),
        ));
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.mtime));
    out
}

/// Every root this home's transcripts are under: the store, and for an agent with a second
/// engine the mirrors of its chats ([`super::opencode`], #s657), brought up to date first.
pub(crate) fn roots_for(home: &Home) -> Vec<PathBuf> {
    let mut roots = vec![projects_dir_for(home)];
    if super::opencode::mirror_root_for(home).is_some() {
        super::opencode::refresh(home);
    }
    // A folder `QWENWORK_MIRROR_DIR` names that the mirror did not take is not walked (#s662).
    if let Some(mirror) = super::opencode::listed_root_for(home) {
        roots.push(mirror);
    }
    roots
}

/// Which `--field-coverage` comparison line a transcript of this home belongs to (#s855): the
/// opencode engine for one of our MIRRORS, and the home's own line — the default, `None` — for a
/// transcript in the app's store.
///
/// Provenance, never the version string's shape: the projector writes the family's ordinary
/// shapes so every reader takes a mirror as any other transcript, and that is the only reason
/// this question needs the path at all. `listed_root_for` is the same test `store_contains_for`
/// uses for a mirror, and is read without bringing the mirror up to date; it answers `None` for
/// every home but Qwenwork's, so QoderWork and Qoder keep the default by construction rather
/// than by a special case.
pub(crate) fn coverage_line_for(home: &Home, path: &Path) -> Option<String> {
    super::opencode::listed_root_for(home)
        .is_some_and(|m| path.starts_with(m))
        .then(|| "opencode".to_string())
}

/// Whether `path` is under one of this home's roots, read without bringing a mirror up to date.
pub(crate) fn store_contains_for(home: &Home, path: &Path) -> bool {
    path.starts_with(projects_dir_for(home))
        || super::opencode::listed_root_for(home).is_some_and(|m| path.starts_with(m))
}

/// A transcript smaller than this is single-prompt junk (measured: QoderWork's throwaway
/// sessions are ~2–3 KB with one user line; the smallest REAL session on this store is
/// ~60 KB). A cheap `stat` gate that cuts the noise the monitor's desktop-agent group drowns
/// in (#111).
const MIN_TRANSCRIPT_BYTES: u64 = 4096;

/// The store slug for `$HOME` — e.g. `/Users/hong` → `-Users-hong`.
///
/// A QoderWork session filed under it did NOT run in a workspace: QoderWork's own workspaces
/// live at `~/.qoderwork/workspace/<id>`, so `$HOME` is where everything *else* lands. On this
/// machine that is 31 of 68 visible sessions, and every one is scheduled automation — a
/// memory-reflection worker, three stereotyped prompts, four of them byte-identical repeats
/// (design/qoderwork-rail-noise.md). They are an order of magnitude smaller than real sessions
/// on every axis: median 6 user turns against 70, 84 KB against 910 KB.
///
/// Excluded on WHERE they ran, never on what they said: a prompt-text rule would work today
/// and break silently the moment the user renames their own tooling, and it would bake one
/// person's automation into a general viewer. The slug comparison needs no file read.
fn home_slug() -> Option<String> {
    let home = claude_replay_engine::seam::home_dir()?;
    Some(home.to_string_lossy().replace('/', "-"))
}

/// Whether a project-dir slug is a MOUNTED-account/session artifact — `-accounts-*-mnt` or
/// `-sessions-*-mnt`. QoderWork writes these as SYMLINKS into the real workspace dirs, so
/// walking them double-counts sessions under a junk slug (owner decision #111: hide them).
fn is_mount_slug(name: &str) -> bool {
    (name.starts_with("-accounts-") || name.starts_with("-sessions-")) && name.ends_with("-mnt")
}

/// Every MAIN transcript in the QoderWork store the monitor should show (#111) — its OWN
/// walk, not the Claude shim, because QoderWork's store has junk the others do not:
///   - `-accounts-*-mnt` / `-sessions-*-mnt` project slugs are skipped ([`is_mount_slug`]);
///   - symlinked project dirs are skipped outright (the mount slugs are symlinks, and
///     following them re-walks the workspace sessions they point at);
///   - transcripts below [`MIN_TRANSCRIPT_BYTES`] are dropped as single-prompt junk.
///
/// It walks top-level `<project>/*.jsonl` only — the shape the picker already discovers. The
/// deeper `<project>/<uuid>/<uuid>.jsonl` sessions (QoderWork's `$HOME`-cwd sessions, #69) are
/// left for a later coverage pass: surfacing them would ADD rows to an already-crowded group
/// rather than cut the noise this task targets.
#[cfg(test)]
pub(crate) fn store_transcripts() -> Vec<PathBuf> {
    store_transcripts_for(&QODERWORK)
}

/// Every transcript in the store of any agent of the family.
pub(crate) fn store_transcripts_for(home: &Home) -> Vec<PathBuf> {
    roots_for(home)
        .iter()
        .flat_map(|r| store_transcripts_in(r))
        .collect()
}

/// The same scan rooted at an explicit projects dir, so a caller holding an alternate store
/// (a container or sandbox that bound its own agent home) can enumerate it without reaching
/// through the process environment.
pub(crate) fn store_transcripts_in(root: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(projects) = std::fs::read_dir(root) else {
        return out;
    };
    let home = home_slug();
    for proj in projects.flatten() {
        let slug = proj.file_name().to_string_lossy().to_string();
        let dir = proj.path();
        if duplicates_a_project(&slug, &dir) {
            continue;
        }
        // Sessions that ran outside any workspace — automation, not conversations (#151).
        if home.as_deref() == Some(slug.as_str()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for f in files.flatten() {
            let path = f.path();
            let big_enough = f
                .metadata()
                .map(|m| m.len() >= MIN_TRANSCRIPT_BYTES)
                .unwrap_or(false);
            if big_enough
                && path.is_file()
                && path.extension().and_then(|e| e.to_str()) == Some("jsonl")
            {
                out.push(path);
            }
        }
    }
    out
}

/// Whether a project dir re-walks another one (#111): a mount slug ([`is_mount_slug`]), or any
/// dir that is a symlink — QoderWork writes its mount slugs as symlinks into the real workspace
/// dirs, and following one lists everything below that workspace a second time.
fn duplicates_a_project(slug: &str, dir: &Path) -> bool {
    is_mount_slug(slug)
        || std::fs::symlink_metadata(dir)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
}

/// Every SUB-AGENT transcript in a family store, with its lineage `(path, own id, parent session
/// id)` (#s373): what the monitor banks onto its root session's cost and what the format sweeps
/// read (#s370). The family files each spawn as Claude Code does,
/// `<project>/<sid>/subagents/agent-<id>.jsonl`, so the lineage is the path's
/// ([`subagent_transcripts_of_project`](crate::agents::claude::discover::subagent_transcripts_of_project)),
/// but the walk keeps the family's own rule for DUPLICATE project dirs
/// ([`duplicates_a_project`]). Claude's walk follows a symlinked dir, which here would list each
/// sub-agent below it twice and bank its spend twice.
///
/// Measured 2026-11-05 on aries-black before this was listed: QoderWork's sub-agents carried
/// 1,018.68 credits beside their main transcripts' 695.21 (62 sessions, 412 sub-agent files), and
/// none of their records was in a main transcript (0 of 10,482 message ids, 0 of 41,711 uuids),
/// so nothing listed here is counted already. Qwenwork's (11 sessions, 42 files, clients 1.1.59
/// and 1.1.71) wrote no usage at all, in sub-agents or mains. The store held 1 symlinked project
/// dir in Qwenwork and 3 in QoderWork, each pointing inside the store.
///
/// Only the duplicate rule applies. The home-slug skip and the size floor decide which MAIN
/// transcripts are rows; a sub-agent whose main is no row has no root to land on in the monitor,
/// so its cost is not banked anyway, and the sweep reads it, which is the point of listing it.
///
/// The mirrors of an agent's opencode chats (#s659) keep their sub-agents in the same layout, so
/// they are walked too. The sub-agents there are the engine's child sessions, each with its own
/// steps' tokens, which no step of the parent's counts: a parent's step is its own model call.
pub(crate) fn subagent_transcripts_for(home: &Home) -> Vec<(PathBuf, String, String)> {
    let mut out = subagent_transcripts_in(&projects_dir_for(home));
    if let Some(mirror) = super::opencode::listed_root_for(home) {
        out.extend(subagent_transcripts_in(&mirror));
    }
    out
}

/// [`subagent_transcripts_for`] rooted at an explicit projects dir.
pub(crate) fn subagent_transcripts_in(root: &Path) -> Vec<(PathBuf, String, String)> {
    let mut out = Vec::new();
    let Ok(projects) = std::fs::read_dir(root) else {
        return out;
    };
    for proj in projects.flatten() {
        let slug = proj.file_name().to_string_lossy().to_string();
        let dir = proj.path();
        if duplicates_a_project(&slug, &dir) {
            continue;
        }
        crate::agents::claude::discover::subagent_transcripts_of_project(&dir, &mut out);
    }
    out
}

/// Find a QoderWork transcript by session id (`<id>.jsonl`) anywhere under its projects dir.
pub fn transcript_by_id(id: &str) -> Option<PathBuf> {
    transcript_by_id_for(&QODERWORK, id)
}

/// [`transcript_by_id`] for any agent of the family.
pub(crate) fn transcript_by_id_for(home: &Home, id: &str) -> Option<PathBuf> {
    roots_for(home)
        .iter()
        .find_map(|r| crate::agents::claude::discover::transcript_by_id_in(r, id))
}

/// Where QoderWork keeps its chat metadata. Overridable so a test — or a non-standard install —
/// can point elsewhere; `None` when there is no database to read.
///
/// macOS-only because QoderWork is an Electron app that ships there; a build on another
/// platform simply finds nothing and every session falls back to its snippet.
#[cfg(target_os = "macos")]
pub(crate) fn db_path_for(home: &Home) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(home.db_env).map(PathBuf::from) {
        return p.exists().then_some(p);
    }
    let user = std::env::var_os("HOME").map(PathBuf::from)?;
    let p = user
        .join("Library/Application Support")
        .join(home.app)
        .join("data/agents.db");
    p.exists().then_some(p)
}

/// What QoderWork's `session_card` remembers: the tail scan's state (delegated to Claude's, since
/// the transcript format is Claude's) plus the database row version the title came from.
#[derive(serde::Serialize, serde::Deserialize)]
struct Memo {
    v: u8,
    /// Claude's memo for the transcript half — `last_prompt` comes from the tail, as it does for
    /// Claude, because QoderWork writes `last-prompt` lines too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tail: Option<serde_json::Value>,
    /// The title source's `updated_at` when the title was read — the sidecar's, or the
    /// database's when there is no sidecar. The title lives OUTSIDE the transcript either
    /// way, so this is what "unchanged" means for it: the transcript can sit still while a
    /// rename lands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

/// Bumped to 2 when the title source gained the sidecar (#143): a v1 memo's stamp came from
/// the database, so comparing it against a sidecar stamp would be meaningless.
const MEMO_V: u8 = 2;

/// QoderWork's half of `TranscriptAdapter::session_card`.
///
/// The title is **not in the transcript** — QoderWork keeps it in SQLite, `sub_chats.name`, joined
/// on `session_id` = the transcript's stem. The most recent prompt *is* in the transcript, in the
/// same `last-prompt` lines Claude writes, so that half delegates to Claude's scanner rather than
/// being written twice.
///
/// That split is why the staleness rule cannot live in the caller: **a QoderWork title changes
/// when the database changes, with the transcript untouched.** Both halves are therefore checked,
/// and `Unchanged` needs both to agree.
#[cfg(test)]
pub(crate) fn session_card(path: &Path, memo: Option<&CardMemo>) -> CardOutcome {
    session_card_for(&QODERWORK, path, memo)
}

/// A session's card for any agent of the family — its title comes from ITS database.
pub(crate) fn session_card_for(home: &Home, path: &Path, memo: Option<&CardMemo>) -> CardOutcome {
    let prev: Option<Memo> = CardMemo::decode(memo).filter(|m: &Memo| m.v == MEMO_V);

    // The transcript half, via Claude's incremental scanner.
    let tail_memo = prev
        .as_ref()
        .and_then(|m| m.tail.clone())
        .map(CardMemo::new);
    let tail = crate::agents::claude::discover::session_card(path, tail_memo.as_ref());

    let (last_prompt, tail_next, tail_changed) = match tail {
        CardOutcome::Fresh { card, memo } => (card.last_prompt, memo, true),
        // "The card you have" — and the half of it we own is recorded in the memo, so recover it
        // from there rather than re-reading the file we were just told did not change.
        CardOutcome::Unchanged { memo } => {
            let lp = tail_last_prompt(&memo);
            (lp, Some(memo), false)
        }
        CardOutcome::Absent => (None, None, prev.is_some()),
    };

    // The title half: the sidecar first, the database as the fallback (#143).
    let (title, title_at) = match sidecar_title(path).or_else(|| db_title(home, path)) {
        Some((t, at)) => (Some(t), Some(at)),
        None => (None, None),
    };
    let title_changed = prev.as_ref().map(|m| m.title_at) != Some(title_at);

    // QoderWork's title (its sidecar or its database) does not say who gave it (#s389).
    let card = SessionCard {
        title,
        last_prompt,
        name: None,
    };
    let next = CardMemo::encode(&Memo {
        v: MEMO_V,
        tail: tail_next.map(|m| m.value().clone()),
        title_at,
        title: card.title.clone(),
    });

    if prev.is_some() && !tail_changed && !title_changed {
        if let Some(memo) = next {
            return CardOutcome::Unchanged { memo };
        }
    }
    if card.is_empty() {
        return match next {
            Some(memo) if prev.is_some() => CardOutcome::Unchanged { memo },
            _ => CardOutcome::Absent,
        };
    }
    CardOutcome::Fresh { card, memo: next }
}

/// The `last_prompt` Claude's scanner stored in the memo it just handed back — an `Unchanged`
/// answer means "the card you have", and this recovers that half of it from the memo rather than
/// re-reading the file.
fn tail_last_prompt(memo: &CardMemo) -> Option<String> {
    memo.value()
        .get("last_prompt")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// The title QoderWork writes beside the transcript, as `<sid>-session.json` (#143), with its
/// `updated_at` as the staleness stamp.
///
/// The sidecar is checked first because it costs nothing this crate does not already have (a
/// plain JSON read, works on every platform) — but it is now the LEGACY source: QoderWork
/// stopped writing it around July 2026 (a new session gets only an encrypted `<sid>/state.json`
/// dir), so for every session since, the database is the only place the title exists at all.
///
/// A forked session's own title is `"<root title> (Fork)"`, which is what it should read as;
/// grouping forks into families is a separate concern (design/qoderwork-fork-families.md).
/// The session this one was forked from, from the same sidecar (#142).
///
/// `fork_from` is QoderWork's own record of the copy, so the family is exact rather than
/// inferred from overlapping content — which matters, because a fork's transcript shares no
/// BYTES with its origin (every line carries its own ids and timestamps) even where 99% of
/// the conversation is identical.
///
/// An empty value means "not a fork" and is normalized to `None`, so a root never claims to
/// descend from nothing-in-particular.
pub(crate) fn fork_origin(path: &Path) -> Option<String> {
    let v = sidecar(path)?;
    let from = v.get("fork_from")?.as_str()?.trim();
    (!from.is_empty()).then(|| from.to_string())
}

/// The `<sid>-session.json` beside a transcript, parsed. `None` when absent or unreadable —
/// a store that predates the sidecar simply has no metadata here.
fn sidecar(path: &Path) -> Option<serde_json::Value> {
    let stem = path.file_stem()?.to_str()?;
    let side = path.with_file_name(format!("{stem}-session.json"));
    serde_json::from_str(&std::fs::read_to_string(side).ok()?).ok()
}

fn sidecar_title(path: &Path) -> Option<(String, i64)> {
    let v = sidecar(path)?;
    let title = v.get("title")?.as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    // `updated_at` is epoch millis, the same shape the DB's column has, so the memo's
    // staleness comparison is unchanged.
    let at = v.get("updated_at").and_then(serde_json::Value::as_i64);
    Some((title.to_string(), at.unwrap_or(0)))
}

/// `sub_chats.name` + `updated_at` for the session at `path`, or `None`.
///
/// Exact join first (`session_id` = the transcript stem — verified to resolve every row on a real
/// install). Falls back to the containing chat's name via the workspace slug, which covers
/// sessions the newer table does not know about; that title belongs to the CHAT and so may be
/// shared by several sessions, which is still better than a bare UUID.
#[cfg(target_os = "macos")]
fn db_title(home: &Home, path: &Path) -> Option<(String, i64)> {
    let db = db_path_for(home)?;
    // Read-only, so a running QoderWork is never disturbed and we can never write its store.
    let conn = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .ok()?;
    let stem = path.file_stem()?.to_str()?;
    let exact: Option<(String, i64)> = conn
        .query_row(
            "select name, coalesce(updated_at, 0) from sub_chats where session_id = ?1",
            [stem],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    if let Some(hit) = exact.filter(|(n, _)| !n.trim().is_empty()) {
        return Some(hit);
    }
    // Fallback: the chat that owns this workspace directory.
    let slug = path.parent()?.file_name()?.to_str()?;
    let chat_id = slug.rsplit_once("workspace-")?.1;
    conn.query_row(
        "select name, coalesce(updated_at, 0) from chats where id = ?1",
        [chat_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
    .filter(|(n, _): &(String, i64)| !n.trim().is_empty())
}

/// Off macOS there is no database to read (`db_path_for` is a macOS path), so QoderWork sessions
/// carry only what the transcript and any legacy sidecar say.
#[cfg(not(target_os = "macos"))]
fn db_title(_home: &Home, _path: &Path) -> Option<(String, i64)> {
    None
}

// ── The spawn → child relation, which QoderWork keeps OUT OF BAND ─────────────────────
//
// Claude Code names a child in the parent transcript — `toolUseResult.agentId` — and the shared
// enrichment resolves `subagents/agent-<agentId>.jsonl` from it. QoderWork writes that same key,
// but ONLY on the result: a spawn that is still running has no id anywhere in the transcript, so
// its `SubAgent` folds anonymous and the viewer shows an inert chip with no child behind it —
// exactly when watching the child is most useful. (Verified on a live session: five running
// `Agent` spawns, zero occurrences of `agentId`; and on 402 finished spawns elsewhere in the
// same store, every one of them carrying it.)
//
// The id is on disk from the start all the same, beside the child it names:
//
//   <session>/subagents/task-<agent>.json        { parentToolUseId, agentId, agentType, … }
//   <session>/subagents/agent-<agent>.meta.json  { toolUseId, agentType, … }  ← id in the name
//
// Both key on the parent's `tool_use` id, which every spawn carries in-band from its first line.
// The id they yield is the SAME one the eventual result carries, so a child keeps one identity
// for its whole life: adopting it early only makes the link exist sooner, and when the result
// finally lands it confirms what the viewer already showed.

/// `<transcript-dir>/<session-id>/subagents`, when it exists.
fn subagents_dir(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_str()?;
    let dir = path.parent()?.join(stem).join("subagents");
    dir.is_dir().then_some(dir)
}

/// A routing mode written as a model id (#s671): `mode-` and 32 lowercase hex digits. Qwenwork's
/// engine sends it to the Qwenwork gateway as its model and the gateway picks the backend model,
/// which nothing local names, and Qwenwork bills in plan credits, so no catalog can price it.
pub(crate) fn is_routing_mode(model: &str) -> bool {
    model.strip_prefix("mode-").is_some_and(|hex| {
        hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Where `path`'s spawns keep their sidecars: a session's `<dir>/<id>/subagents`, and for a
/// sub-agent's own transcript the folder it sits in, since every descendant of a session is
/// filed there flat with its sidecar (#s669: a child read `<folder>/agent-<id>/subagents`, which
/// never exists, so its own spawns still running were never named).
fn sidecars_dir(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    if parent.file_name().is_some_and(|n| n == "subagents") {
        return Some(parent.to_path_buf());
    }
    subagents_dir(path)
}

/// This session's out-of-band spawn identity, read from the sidecars beside its children.
///
/// The `is_dir` probe short-circuits every session that spawned nothing — one `stat`, which is
/// what a live follower pays per poll for asking. A sub-agent's own file has its folder, so a
/// view of a child lists it as a view of the session does (#s669).
///
/// `task-*.json` is preferred because it names the agent id outright; `*.meta.json` is the
/// fallback, where the id is the file's own stem. A sidecar that parses but does not name the
/// parent is skipped rather than guessed at.
pub(crate) fn spawn_links(path: &Path) -> Vec<SpawnLink> {
    let Some(dir) = sidecars_dir(path) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<SpawnLink> = Vec::new();
    let mut metas: Vec<PathBuf> = Vec::new();
    for e in entries.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("task-") && name.ends_with(".json") {
            if let Some(link) = task_link(&path) {
                out.push(link);
            }
        } else if name.starts_with("agent-") && name.ends_with(".meta.json") {
            metas.push(path);
        }
    }
    // Only for spawns no task file claimed — the meta file's id comes from its name.
    for path in metas {
        let Some(link) = meta_link(&path) else {
            continue;
        };
        if !out.iter().any(|l| l.tool_use_id == link.tool_use_id) {
            out.push(link);
        }
    }
    out
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// A `task-*.json`: the parent's tool-use id and the child's id, both named outright.
fn task_link(path: &Path) -> Option<SpawnLink> {
    let v = read_json(path)?;
    Some(SpawnLink {
        tool_use_id: v.get("parentToolUseId")?.as_str()?.to_string(),
        agent_id: v.get("agentId")?.as_str()?.to_string(),
    })
}

/// An `agent-<id>.meta.json`: the parent's tool-use id inside, the child's id in the file name.
fn meta_link(path: &Path) -> Option<SpawnLink> {
    let v = read_json(path)?;
    let agent_id = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".meta.json"))
        .and_then(|n| n.strip_prefix("agent-"))?
        .to_string();
    Some(SpawnLink {
        tool_use_id: v.get("toolUseId")?.as_str()?.to_string(),
        agent_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// #s671: a routing mode is `mode-` and exactly 32 lowercase hex digits, nothing near it.
    #[test]
    fn a_routing_mode_is_mode_and_32_lowercase_hex_digits() {
        let hex = "0123456789abcdef".repeat(2);
        assert!(is_routing_mode(&format!("mode-{hex}")));
        assert!(!is_routing_mode(&format!("mode-{}", hex.to_uppercase())));
        assert!(!is_routing_mode(&format!("mode-{}", &hex[1..])));
        assert!(!is_routing_mode(&format!("mode-{hex}0")));
        assert!(!is_routing_mode(&format!("mode-{}g", &hex[1..])));
        assert!(!is_routing_mode(&format!("model-{hex}")));
        assert!(!is_routing_mode("mode-test"));
        assert!(!is_routing_mode("qwen3-coder-plus"));
    }

    /// `QODERWORK_PROJECTS_DIR` is a PROCESS-global override, and cargo runs these tests on
    /// parallel threads in one binary: without this, whichever test called `remove_var`
    /// first unset it for the other mid-walk, and that one silently scanned the developer's
    /// REAL store (68 live transcripts where the fixture has 1) — a flake that failed a
    /// different test on each run. Hold this for the whole env-scoped window.
    static STORE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// #s669: a sub-agent's own transcript reads its spawns' sidecars from the folder it sits
    /// in, where every descendant of the session is filed flat, so a child opened alone names
    /// its own spawn still running; a session reads its `<id>/subagents` as before.
    #[test]
    fn a_sub_agent_reads_its_spawns_sidecars_from_its_own_folder() {
        let d = std::env::temp_dir().join(format!("qw-s669-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let sadir = d.join("sid").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();
        std::fs::write(
            sadir.join("agent-ag2.meta.json"),
            r#"{"toolUseId":"toolu_G","agentType":"general-purpose"}"#,
        )
        .unwrap();
        let has = |links: Vec<SpawnLink>| {
            links
                .iter()
                .any(|l| l.tool_use_id == "toolu_G" && l.agent_id == "ag2")
        };
        assert!(has(spawn_links(&sadir.join("agent-ac1.jsonl"))));
        assert!(has(spawn_links(&d.join("sid.jsonl"))));
        assert!(spawn_links(&d.join("other.jsonl")).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// PROVENANCE-FIRST detection (#20 follow-up): a session under `~/.qoderwork/projects`
    /// keeps its QoderWork identity even with the KEYED `runtime-config` head — real
    /// QoderWork stores write `reasoningEffort`/`contextWindow` too (72/72 heads on the
    /// store that surfaced #20's misdetection), so only the store can tell it apart from
    /// Qoder CLI. This is the head shape #20 originally claimed for Qoder alone.
    #[test]
    fn detection_attributes_the_qoderwork_store_by_provenance() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-prov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let slug = root.join("-Users-dev-proj");
        std::fs::create_dir_all(&slug).unwrap();
        let p = slug.join("qw1.jsonl");
        std::fs::write(
            &p,
            concat!(
                r#"{"type":"runtime-config","sessionId":"qw1","model":"","reasoningEffort":null,"contextWindow":null,"timestamp":1784282861519}"#,
                "\n",
            ),
        )
        .unwrap();

        std::env::set_var("QODERWORK_PROJECTS_DIR", &root);
        let claimed = claude_replay_core::discover::detect_agent_claimed(&p);
        std::env::remove_var("QODERWORK_PROJECTS_DIR");
        assert_eq!(claimed, (Agent::QODERWORK, true));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #358: Qwenwork, derived from QoderWork, writes the SAME `runtime-config` head; a session
    /// under its own store (`~/.qwenworkcn/projects`) is Qwenwork by provenance, while the very
    /// same file outside any store still reads as QoderWork — the shared head's owner — and a
    /// session id resolves only within the store it belongs to.
    #[test]
    fn a_qwenwork_store_session_is_qwenwork_by_provenance() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qwen-prov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        let slug = store.join("-Users-dev--qwenworkcn-workspace-abc");
        std::fs::create_dir_all(&slug).unwrap();
        let head = concat!(
            r#"{"type":"runtime-config","sessionId":"qn1","model":"","reasoningEffort":null,"contextWindow":null,"generation":1,"timestamp":1784282861519}"#,
            "\n",
        );
        let p = slug.join("qn1.jsonl");
        std::fs::write(&p, head).unwrap();
        let loose = root.join("qn2.jsonl");
        std::fs::write(&loose, head).unwrap();

        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        let claimed = claude_replay_core::discover::detect_agent_claimed(&p);
        let outside = claude_replay_core::discover::detect_agent_claimed(&loose);
        let found = transcript_by_id_for(&QWENWORK, "qn1");
        let not_qoderwork = transcript_by_id("qn1");
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        assert_eq!(
            claimed,
            (Agent::QWENWORK, true),
            "its store makes it Qwenwork"
        );
        assert_eq!(
            outside.0,
            Agent::QODERWORK,
            "out of any store, the shared head reads as QoderWork"
        );
        assert_eq!(
            found.as_deref(),
            Some(p.as_path()),
            "its id resolves in its own store"
        );
        assert_eq!(not_qoderwork, None, "and not in QoderWork's");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The delegation guarantee: parsing a QoderWork transcript AS QoderWork is byte-identical
    /// to parsing it as Claude (same blocks, times, metrics) — the adapter adds detection and a
    /// store, never a format fork. Fixture mirrors the real shape: runtime-config head,
    /// multi-text user line, a tool call + result.
    /// The #111 store walk: `-accounts-*-mnt` / `-sessions-*-mnt` slugs and symlinked
    /// project dirs are skipped, and transcripts below the junk floor are dropped — only
    /// the real, big-enough workspace sessions come back.
    #[test]
    fn store_walk_skips_mounts_symlinks_and_junk() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        // Distinct from the other env-scoped test's root: they used to share one path and
        // delete each other's fixtures.
        let root = std::env::temp_dir().join(format!("qw-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("QODERWORK_PROJECTS_DIR", &root);
        let big = vec![b'x'; (MIN_TRANSCRIPT_BYTES + 10) as usize];

        // A real workspace project with one real and one junk transcript.
        let ws = root.join("-Users-hong--qoderwork-workspace-abc");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(ws.join("real.jsonl"), &big).unwrap();
        std::fs::write(ws.join("junk.jsonl"), b"{\"type\":\"user\"}\n").unwrap();

        // A mounted-account slug with a big transcript — excluded by name.
        let acct = root.join("-accounts-deadbeef-mnt");
        std::fs::create_dir_all(&acct).unwrap();
        std::fs::write(acct.join("x.jsonl"), &big).unwrap();

        // A mounted-session slug that is a SYMLINK into the real workspace — excluded, and
        // must not re-surface real.jsonl under the junk slug.
        #[cfg(unix)]
        std::os::unix::fs::symlink(&ws, root.join("-sessions-cafe-mnt")).unwrap();

        let got = store_transcripts();
        assert_eq!(
            got.len(),
            1,
            "only the one real workspace transcript: {got:?}"
        );
        assert!(got[0].ends_with("real.jsonl"));

        std::env::remove_var("QODERWORK_PROJECTS_DIR");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s373: the family lists each sub-agent transcript ONCE, with the session dir it sits in as
    /// its parent, past the duplicate project dirs its main walk skips: a symlinked mount slug and
    /// a plain symlink to the same workspace. Claude's walk follows both, so reusing it, as Qoder
    /// does, listed the one sub-agent three times and the monitor would have banked its spend
    /// three times. A sub-agent of a session the main walk shows no row for (the home slug's) is
    /// still listed, for the format sweeps. Both agents of the family answer from their own store.
    #[test]
    fn the_family_lists_each_sub_agent_once_past_duplicate_project_dirs() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-subs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ws = root.join("-Users-hong--qoderwork-workspace-abc");
        let subs = ws.join("s1").join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::write(ws.join("s1.jsonl"), b"{}\n").unwrap();
        std::fs::write(subs.join("agent-a1.jsonl"), b"{}\n").unwrap();
        std::fs::write(subs.join("agent-a1.meta.json"), b"{}").unwrap();
        std::fs::create_dir_all(ws.join("s2")).unwrap(); // a session dir with no spawns
        let elsewhere = root.join("-Users-hong");
        let elsewhere_subs = elsewhere.join("s3").join("subagents");
        std::fs::create_dir_all(&elsewhere_subs).unwrap();
        std::fs::write(elsewhere_subs.join("agent-b1.jsonl"), b"{}\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&ws, root.join("-sessions-cafe-mnt")).unwrap();
            std::os::unix::fs::symlink(&ws, root.join("-Users-hong--qoderwork-workspace-abc2"))
                .unwrap();
        }

        let mut got = subagent_transcripts_in(&root);
        got.sort();
        let mut want = vec![
            (
                elsewhere_subs.join("agent-b1.jsonl"),
                "agent-b1".to_string(),
                "s3".to_string(),
            ),
            (
                subs.join("agent-a1.jsonl"),
                "agent-a1".to_string(),
                "s1".to_string(),
            ),
        ];
        want.sort();
        assert_eq!(got, want, "each sub-agent once, its session its parent");
        #[cfg(unix)]
        assert_eq!(
            crate::agents::claude::discover::subagent_transcripts_in(&root).len(),
            4,
            "Claude's walk follows both links, the trap this walk keeps out"
        );

        for home in [&QODERWORK, &QWENWORK] {
            std::env::set_var(home.projects_env, &root);
            let mut listed = subagent_transcripts_for(home);
            std::env::remove_var(home.projects_env);
            listed.sort();
            assert_eq!(listed, want, "{} lists its own store", home.app);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #358: Qwenwork is the same adapter over its own home, so its parse of a family transcript —
    /// the head rows Qwenwork writes included — is QoderWork's, block for block and metric for
    /// metric. (QoderWork's own equivalence with Claude is the test below.)
    #[test]
    fn qwenwork_parse_is_qoderworks_parse() {
        let f = std::env::temp_dir().join(format!("qn-equiv-{}.jsonl", std::process::id()));
        std::fs::write(&f, concat!(
            r#"{"type":"workspace-directories","sessionId":"s","directories":["/w"]}"#, "\n",
            r#"{"type":"runtime-config","sessionId":"s","model":"qwen-x","reasoningEffort":null,"contextWindow":200000,"generation":null,"timestamp":1785068132048}"#, "\n",
            r#"{"type":"worktree-state","sessionId":"s","worktreeSession":null}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"do it"}]},"timestamp":"2026-07-26T12:15:33Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"model":"qwen-x"},"timestamp":"2026-07-26T12:15:40Z"}"#, "\n",
            r#"{"type":"user","toolUseResult":{"stdout":"","isHardFailure":false},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"no","is_error":true}]},"timestamp":"2026-07-26T12:15:41Z"}"#, "\n",
            r#"{"type":"active-leaf","sessionId":"s","leafUuid":"u","explicit":false,"timestamp":1785068132049}"#, "\n",
        )).unwrap();
        let qn = claude_replay_core::parse_session_as(Agent::QWENWORK, &f).unwrap();
        let qw = claude_replay_core::parse_session_as(Agent::QODERWORK, &f).unwrap();
        assert_eq!(
            format!("{:?}", qn.blocks()),
            format!("{:?}", qw.blocks()),
            "blocks identical"
        );
        assert_eq!(qn.user_times, qw.user_times);
        assert_eq!(qn.metrics, qw.metrics, "metrics identical");
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn qoderwork_parse_is_byte_identical_to_claude_parse() {
        let f = std::env::temp_dir().join(format!("qw-equiv-{}.jsonl", std::process::id()));
        std::fs::write(&f, concat!(
            r#"{"type":"runtime-config","sessionId":"s","model":"qwork-ultimate","timestamp":1785068132048}"#, "
",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"<system-reminder>env</system-reminder>"},{"type":"text","text":"do it"}]},"timestamp":"2026-07-26T12:15:33Z"}"#, "
",
            r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"model":"qwork-ultimate"},"timestamp":"2026-07-26T12:15:40Z"}"#, "
",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"timestamp":"2026-07-26T12:15:41Z"}"#, "
",
        )).unwrap();
        let qw = claude_replay_core::parse_session_as(Agent::QODERWORK, &f).unwrap();
        let cl = claude_replay_core::parse_session_as(Agent::CLAUDE, &f).unwrap();
        // #s993: a Claude call carries its time from its record's timestamp and its result's; the
        // family's calls do not, so the blocks are identical but for that one second.
        let claude = format!("{:?}", cl.blocks());
        let untimed = claude.replace(
            "execution: Some(ToolExecution { status: None, exit_code: None, duration: Some(ToolDuration { secs: 1, nanos: 0 }), outside_sandbox: false, hidden_failure: None, stop_timing_unknown: false, wait: None, allowed_by_hook: false })",
            "execution: None",
        );
        assert_ne!(claude, untimed, "Claude's call carries its time");
        assert_eq!(
            format!("{:?}", qw.blocks()),
            untimed,
            "blocks identical under delegation"
        );
        assert_eq!(qw.user_times, cl.user_times);
        // What the FORMAT records of the runtime snapshot is each adapter's own declaration
        // (#62) — the qwork head carries context/effort, Claude Code effort/permission/client —
        // so it is the one metric that differs by design; everything else is byte-identical.
        let declared = |m: &claude_replay_core::Metrics| m.runtime.recorded.clone();
        assert_eq!(declared(&qw.metrics), ["context", "effort"]);
        assert_eq!(declared(&cl.metrics), ["effort", "permission", "client"]);
        let undeclared = |mut m: claude_replay_core::Metrics| {
            m.runtime.recorded.clear();
            m
        };
        assert_eq!(
            undeclared(qw.metrics.clone()),
            undeclared(cl.metrics.clone())
        );
        assert_eq!(
            qw.agent,
            Agent::QODERWORK,
            "identity is the only difference"
        );
        let _ = std::fs::remove_file(&f);
    }

    /// Current QoderWork transcripts can carry the same credit-billed usage shape as Qoder
    /// CLI. Store provenance must preserve the QoderWork identity while the shared Claude
    /// metrics fold exposes both native credits and their subscription-rate USD conversion.
    /// Historical QoderWork sessions without usage remain unpriced; this test pins the newer
    /// on-disk shape observed on 2026-08-27.
    #[test]
    fn current_qoderwork_credits_are_priced_through_the_shared_fold() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-credits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let slug = root.join("-Users-dev--qoderwork-workspace-current");
        std::fs::create_dir_all(&slug).unwrap();
        let p = slug.join("qw-credits.jsonl");
        std::fs::write(
            &p,
            concat!(
                r#"{"type":"runtime-config","sessionId":"qw-credits","model":"qwork-ultimate","reasoningEffort":null,"contextWindow":null,"timestamp":1787792414000}"#,
                "\n",
                r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"qwork-ultimate","content":[{"type":"text","text":"one"}],"usage":{"input_tokens":0,"output_tokens":0,"credits":2.5,"original_credits":2.5,"billable":true,"request_id":"r1"}},"timestamp":"2026-08-27T01:00:00Z"}"#,
                "\n",
                r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"qwork-ultimate","content":[{"type":"text","text":"two"}],"usage":{"input_tokens":0,"output_tokens":0,"credits":0.75,"original_credits":0.75,"billable":true,"request_id":"r2"}},"timestamp":"2026-08-27T01:01:00Z"}"#,
                "\n",
            ),
        )
        .unwrap();

        std::env::set_var("QODERWORK_PROJECTS_DIR", &root);
        let session = claude_replay_core::parse_session(&p).unwrap();
        std::env::remove_var("QODERWORK_PROJECTS_DIR");

        assert_eq!(session.agent, Agent::QODERWORK, "store provenance wins");
        assert_eq!(session.metrics.extra.get("credits_micro"), Some(&3_250_000));
        assert!((session.metrics.cost_usd.expect("priced from credits") - 0.0325).abs() < 1e-12);
        assert!(
            session.metrics.footer().contains("~$0.03")
                && session.metrics.footer().contains("~3.25 credits"),
            "footer: {}",
            session.metrics.footer()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #143: the title comes from `<sid>-session.json` beside the transcript — no database,
    /// no feature flag, no platform assumption. A blank or absent sidecar yields nothing so
    /// the DB fallback still gets its turn.
    #[test]
    fn the_sidecar_supplies_the_title() {
        let d = std::env::temp_dir().join(format!("qw-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let t = d.join("abc123.jsonl");
        std::fs::write(&t, b"{}\n").unwrap();

        assert_eq!(sidecar_title(&t), None, "no sidecar, no title");

        std::fs::write(
            d.join("abc123-session.json"),
            r#"{"id":"abc123","title":"安装MCP服务器 (Fork)","updated_at":1780315233809,
                "fork_from":"fcd5fe45"}"#,
        )
        .unwrap();
        assert_eq!(
            sidecar_title(&t),
            Some(("安装MCP服务器 (Fork)".to_string(), 1780315233809)),
            "the fork's own title, with updated_at as the staleness stamp"
        );

        // A blank title must not shadow the database fallback.
        std::fs::write(
            d.join("abc123-session.json"),
            br#"{"id":"abc123","title":"   ","updated_at":1}"#,
        )
        .unwrap();
        assert_eq!(sidecar_title(&t), None, "blank is not a title");

        // A sidecar with no updated_at is still usable — the stamp just never moves.
        std::fs::write(
            d.join("abc123-session.json"),
            br#"{"id":"abc123","title":"no stamp"}"#,
        )
        .unwrap();
        assert_eq!(sidecar_title(&t), Some(("no stamp".to_string(), 0)));

        let _ = std::fs::remove_dir_all(&d);
    }

    /// Discovery over a fake QoderWork store: candidates come back tagged `QoderWork`, scoped
    /// to the cwd's slug, and a bare id resolves to its transcript — the picker/`--latest`/
    /// bare-id surface the Claude store already has, on the QoderWork root.
    #[test]
    fn discovers_and_resolves_from_the_qoderwork_store() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = Path::new("/Users/dev/proj");
        let slug = "-Users-dev-proj";
        std::fs::create_dir_all(root.join(slug)).unwrap();
        let mut f = std::fs::File::create(root.join(slug).join("abc123.jsonl")).unwrap();
        writeln!(f, r#"{{"type":"runtime-config","sessionId":"abc123","model":"qwork-ultimate","timestamp":1785068132048}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"hello qoderwork"}}]}},"timestamp":"2026-07-26T12:15:33Z"}}"#).unwrap();

        // Env-scoped: the override is process-global, so serialize against other env users.
        std::env::set_var("QODERWORK_PROJECTS_DIR", &root);
        // #69: through the PUBLIC surface (env $HOME), a cwd outside the real home
        // discovers nothing — even though its slug exists in the store.
        assert!(
            candidates_scoped(cwd).is_empty(),
            "cwd outside $HOME must not auto-discover"
        );
        let by_id = transcript_by_id("abc123");
        std::env::remove_var("QODERWORK_PROJECTS_DIR");
        // With the matching home bound, the store discovers and scopes normally.
        let cands = crate::agents::claude::discover::candidates_scoped_in(
            &root,
            Agent::QODERWORK,
            cwd,
            Some(Path::new("/Users/dev")),
        );

        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].agent, Agent::QODERWORK);
        assert!(cands[0].cwd_affinity, "scoped to the cwd's own slug");
        assert_eq!(
            by_id.as_deref(),
            Some(root.join(slug).join("abc123.jsonl").as_path())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Env vars are process-global; these tests point `QODERWORK_DB` at a fixture, so they must
    /// not run concurrently with each other.
    static DB_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(target_os = "macos")]
    fn fixture(name: &str) -> (PathBuf, PathBuf) {
        let d = std::env::temp_dir().join(format!("cr-qw-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // The project slug carries the chat id, which is the `chats` fallback's join key.
        let proj = d
            .join("projects")
            .join("-Users-x--qoderwork-workspace-mchat01");
        std::fs::create_dir_all(&proj).unwrap();
        let src = proj.join("aaaa-bbbb.jsonl");
        std::fs::write(
            &src,
            "{\"type\":\"last-prompt\",\"lastPrompt\":\"do the thing\"}\n",
        )
        .unwrap();
        let db = d.join("agents.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(
            "create table sub_chats (id text, name text, chat_id text, session_id text, updated_at integer);
             create table chats (id text, name text, updated_at integer);",
        )
        .unwrap();
        (src, db)
    }

    #[cfg(target_os = "macos")]
    fn card_of(src: &Path, memo: Option<&CardMemo>) -> CardOutcome {
        session_card(src, memo)
    }

    /// The exact join: `sub_chats.session_id` IS the transcript stem (verified against a real
    /// install, where it resolved every row). The transcript half still supplies `last_prompt`.
    #[cfg(target_os = "macos")]
    #[test]
    fn title_comes_from_sub_chats_and_last_prompt_from_the_transcript() {
        let _g = DB_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let (src, db) = fixture("exact");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "insert into sub_chats values ('s1','重构解析器模块','mchat01','aaaa-bbbb',100)",
                [],
            )
            .unwrap();
        std::env::set_var("QODERWORK_DB", &db);

        let CardOutcome::Fresh { card, .. } = card_of(&src, None) else {
            panic!("named")
        };
        assert_eq!(card.title.as_deref(), Some("重构解析器模块"));
        assert_eq!(
            card.last_prompt.as_deref(),
            Some("do the thing"),
            "the prompt still comes from the transcript, as it does for Claude"
        );
        std::env::remove_var("QODERWORK_DB");
    }

    /// **The property the whole memo design rests on**: a QoderWork title changes when the
    /// DATABASE changes, with the transcript untouched. A caller-side mtime rule would pin the
    /// old title forever; the adapter notices because it checks the row version too.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_rename_is_seen_even_though_the_transcript_never_moved() {
        let _g = DB_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let (src, db) = fixture("rename");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute(
            "insert into sub_chats values ('s1','before','mchat01','aaaa-bbbb',100)",
            [],
        )
        .unwrap();
        std::env::set_var("QODERWORK_DB", &db);

        let CardOutcome::Fresh { card, memo } = card_of(&src, None) else {
            panic!()
        };
        assert_eq!(card.title.as_deref(), Some("before"));
        let len_before = std::fs::metadata(&src).unwrap().len();

        // Nothing at all happens ⇒ Unchanged.
        assert!(
            matches!(card_of(&src, memo.as_ref()), CardOutcome::Unchanged { .. }),
            "quiet session, quiet database"
        );

        // Rename in the DB only. The transcript is byte-for-byte the same.
        conn.execute(
            "update sub_chats set name='after', updated_at=200 where id='s1'",
            [],
        )
        .unwrap();
        assert_eq!(std::fs::metadata(&src).unwrap().len(), len_before);

        let CardOutcome::Fresh { card, .. } = card_of(&src, memo.as_ref()) else {
            panic!("a database rename must be noticed")
        };
        assert_eq!(card.title.as_deref(), Some("after"));
        std::env::remove_var("QODERWORK_DB");
    }

    /// The fallback: a session the newer table does not know about still gets its CHAT's name,
    /// via the workspace slug. Shared across that chat's sessions, and better than a bare UUID.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_unknown_session_falls_back_to_its_chats_name() {
        let _g = DB_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let (src, db) = fixture("chatfb");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "insert into chats values ('mchat01','Prepare interview',7)",
                [],
            )
            .unwrap();
        std::env::set_var("QODERWORK_DB", &db);
        let CardOutcome::Fresh { card, .. } = card_of(&src, None) else {
            panic!()
        };
        assert_eq!(card.title.as_deref(), Some("Prepare interview"));
        std::env::remove_var("QODERWORK_DB");
    }

    /// No database — an install that has none, or a non-macOS build — degrades to the
    /// transcript alone. Never an error.
    #[test]
    fn without_a_database_only_the_transcript_speaks() {
        let _g = DB_ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("QODERWORK_DB", "/nope/definitely/not/here.db");
        let d = std::env::temp_dir().join(format!("cr-qw-nodb-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("x.jsonl");
        std::fs::write(
            &src,
            "{\"type\":\"last-prompt\",\"lastPrompt\":\"only this\"}\n",
        )
        .unwrap();
        match session_card(&src, None) {
            CardOutcome::Fresh { card, .. } => {
                assert_eq!(card.title, None, "no database, no title");
                assert_eq!(card.last_prompt.as_deref(), Some("only this"));
            }
            other => panic!("expected the transcript half, got {other:?}"),
        }
        std::env::remove_var("QODERWORK_DB");
    }

    /// The out-of-band spawn table: `task-*.json` names the child outright; a `*.meta.json`
    /// covers a spawn no task file claimed, taking the id from its own file name. A session
    /// that spawned nothing answers with an empty table and one `stat`.
    #[test]
    fn sidecars_name_the_children_a_running_transcript_cannot() {
        let d = std::env::temp_dir().join(format!("qw-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let sa = d.join("s1").join("subagents");
        std::fs::create_dir_all(&sa).unwrap();
        let t = d.join("s1.jsonl");
        std::fs::write(&t, b"{}\n").unwrap();

        assert!(
            spawn_links(&d.join("nosuch.jsonl")).is_empty(),
            "a session with no subagents dir has no links"
        );

        std::fs::write(
            sa.join("task-aExplore-11.json"),
            br#"{"parentToolUseId":"call_a","agentId":"aExplore-11","agentType":"Explore"}"#,
        )
        .unwrap();
        // Only a meta file for this one — the id has to come from the file name.
        std::fs::write(
            sa.join("agent-ageneral-22.meta.json"),
            br#"{"toolUseId":"call_b","agentType":"general-purpose"}"#,
        )
        .unwrap();
        // Both forms for a third: the task file claims it, the meta file is ignored.
        std::fs::write(
            sa.join("task-aExplore-33.json"),
            br#"{"parentToolUseId":"call_c","agentId":"aExplore-33","agentType":"Explore"}"#,
        )
        .unwrap();
        std::fs::write(
            sa.join("agent-aExplore-33.meta.json"),
            br#"{"toolUseId":"call_c","agentType":"stale"}"#,
        )
        .unwrap();
        // Neither names a parent — skipped, never guessed at.
        std::fs::write(sa.join("task-orphan.json"), br#"{"agentId":"aOrphan"}"#).unwrap();

        let mut links = spawn_links(&t);
        links.sort_by(|a, b| a.tool_use_id.cmp(&b.tool_use_id));
        let seen: Vec<(String, String)> = links
            .into_iter()
            .map(|l| (l.tool_use_id, l.agent_id))
            .collect();
        assert_eq!(
            seen,
            vec![
                ("call_a".into(), "aExplore-11".into()),
                ("call_b".into(), "ageneral-22".into()),
                ("call_c".into(), "aExplore-33".into()),
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #s657: a chat Qwenwork ran on its opencode engine is written out as a mirror beside the
    /// store, from a database of the test's own: listed and found under its chat's id, Qwenwork by
    /// provenance, titled from the chat's name, and drawn by the family's reader. As the engine's
    /// log grows, the mirror grows in place; a removal builds it again under a new first line.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_opencode_chat_is_mirrored_listed_and_kept_current() {
        use claude_replay_engine::seam::{block_kind, BlockKind};
        use rusqlite::{params, Connection};
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-opencode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        std::fs::create_dir_all(&store).unwrap();
        let harness = root.join(".harness/flash-cli/qwenwork");
        std::fs::create_dir_all(&harness).unwrap();
        let app = root.join("agents.db");
        let dir = "/work/chats/opencode-1";
        let chat = "c0ffee00-0000-4000-8000-000000000001";

        let a = Connection::open(&app).unwrap();
        a.execute_batch(
            "create table sub_chats (session_id text, ext text, name text, updated_at integer);
             create table chats (id text, name text, updated_at integer);",
        )
        .unwrap();
        let ext = serde_json::json!({ "engineSessionBindingV1": {
            "engineId": "opencode", "workingDirectory": dir, "nativeSessionId": "ses_one", "generation": 1,
        }});
        a.execute(
            "insert into sub_chats values (?1, ?2, 'Tidy the notes', 5)",
            params![chat, ext.to_string()],
        )
        .unwrap();
        // Rows the schema allows whose chat id or binding is not text (NULL, a blob, bytes that
        // are not UTF-8): each skipped, the others still mirrored. Each names an engine session of
        // its own, so a row read as a chat would show as a mirror of its own.
        for (n, (id, ext)) in [
            ("null", "?1"),
            ("x'6162'", "?1"),
            ("cast(x'ff61' as text)", "?1"),
            ("'c0ffee00-0000-4000-8000-0000000000b4'", "cast(?1 as blob)"),
        ]
        .into_iter()
        .enumerate()
        {
            let other = serde_json::json!({ "engineSessionBindingV1": {
                "engineId": "opencode", "workingDirectory": format!("/work/chats/bad-{n}"), "nativeSessionId": format!("ses_bad{n}"), "generation": 1,
            }});
            a.execute(
                &format!("insert into sub_chats values ({id}, {ext}, 'Not a chat', 6)"),
                params![other.to_string()],
            )
            .unwrap();
        }
        drop(a);

        let e = Connection::open(harness.join("qwenwork.db")).unwrap();
        e.execute_batch(
            // An engine schema with no `agent` column reads as before (#s659).
            "create table session (id text, parent_id text, directory text, version text, time_created integer);
             create table event_sequence (aggregate_id text, seq integer);
             create table event (aggregate_id text, seq integer, type text, data text);
             insert into session values ('ses_one', null, '/work/chats/opencode-1', '1.0.0', 1000);
             insert into event_sequence values ('ses_one', 0);",
        )
        .unwrap();
        let add = |e: &Connection, ty: &str, data: serde_json::Value| {
            let seq: i64 = e
                .query_row(
                    "select seq + 1 from event_sequence where aggregate_id = 'ses_one'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            e.execute(
                "insert into event values ('ses_one', ?1, ?2, ?3)",
                params![seq, ty, data.to_string()],
            )
            .unwrap();
            e.execute(
                "update event_sequence set seq = ?1 where aggregate_id = 'ses_one'",
                [seq],
            )
            .unwrap();
        };
        let message = |id: &str, role: &str, done: bool| {
            let mut info = serde_json::json!({ "id": id, "role": role, "modelID": "mode-test", "time": { "created": 1000 } });
            if done {
                info["time"]["completed"] = serde_json::json!(9000);
            }
            serde_json::json!({ "sessionID": "ses_one", "info": info })
        };
        let part = |p: serde_json::Value| serde_json::json!({ "sessionID": "ses_one", "part": p, "time": 1 });
        // A turn with enough in it to clear the store's size floor.
        let long = "a line the agent printed\n".repeat(200);
        add(&e, "message.updated.1", message("msg_u1", "user", false));
        add(
            &e,
            "message.part.updated.1",
            part(
                serde_json::json!({ "id": "prt_u1", "messageID": "msg_u1", "type": "text", "text": "tidy the notes" }),
            ),
        );
        add(
            &e,
            "message.updated.1",
            message("msg_a1", "assistant", false),
        );
        add(
            &e,
            "message.part.updated.1",
            part(
                serde_json::json!({ "id": "prt_b1", "messageID": "msg_a1", "type": "tool", "tool": "bash", "callID": "call_1", "state": { "status": "completed", "input": { "command": "ls" }, "output": long, "time": { "start": 2000, "end": 2100 } } }),
            ),
        );
        add(
            &e,
            "message.part.updated.1",
            part(
                serde_json::json!({ "id": "prt_t1", "messageID": "msg_a1", "type": "text", "text": "Done.", "time": { "start": 2200, "end": 2300 } }),
            ),
        );
        add(
            &e,
            "message.updated.1",
            message("msg_a1", "assistant", true),
        );

        // Each row that is not a chat names a session of its own holding the same turn, so reading
        // one as a chat would mirror it.
        for n in 0..4 {
            e.execute(
                "insert into session values (?1, null, ?2, '1.0.0', 1000)",
                params![format!("ses_bad{n}"), format!("/work/chats/bad-{n}")],
            )
            .unwrap();
            e.execute(
                "insert into event_sequence select ?1, seq from event_sequence where aggregate_id = 'ses_one'",
                params![format!("ses_bad{n}")],
            )
            .unwrap();
            e.execute(
                "insert into event select ?1, seq, type, data from event where aggregate_id = 'ses_one'",
                params![format!("ses_bad{n}")],
            )
            .unwrap();
        }

        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        std::env::set_var("QWENWORK_DB", &app);
        super::super::opencode::refresh_now(&QWENWORK);
        let listed = store_transcripts_for(&QWENWORK);
        let found = transcript_by_id_for(&QWENWORK, chat);
        let path = found.clone().expect("the chat's mirror is found by its id");
        let claimed = claude_replay_core::discover::detect_agent_claimed(&path);
        let card = session_card_for(&QWENWORK, &path, None);
        let first = std::fs::read_to_string(&path).unwrap();
        let blocks = claude_replay_core::parse_session_as(Agent::QWENWORK, &path)
            .unwrap()
            .blocks();

        // The engine never rewrites an event; the test does, to see what a refresh reads (#s659).
        e.execute(
            "update event set data = replace(data, 'tidy the notes', 'a rewritten prompt') \
             where aggregate_id = 'ses_one' and seq = 2",
            [],
        )
        .unwrap();
        // The log grows: the mirror grows in place, from the events past what was read.
        add(&e, "message.updated.1", message("msg_u2", "user", false));
        add(
            &e,
            "message.part.updated.1",
            part(
                serde_json::json!({ "id": "prt_u2", "messageID": "msg_u2", "type": "text", "text": "and the index" }),
            ),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let grown = std::fs::read_to_string(&path).unwrap();
        // Another process's copy of the file (the same bytes under a new inode): what this process
        // kept no longer says what the file holds, so the whole log is read again.
        let copy = path.with_extension("copy");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::rename(&copy, &path).unwrap();
        add(
            &e,
            "message.updated.1",
            message("msg_a2", "assistant", false),
        );
        add(
            &e,
            "message.part.updated.1",
            part(
                serde_json::json!({ "id": "prt_t2", "messageID": "msg_a2", "type": "text", "text": "Indexed.", "time": { "start": 3000, "end": 3100 } }),
            ),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let reread = std::fs::read_to_string(&path).unwrap();
        // A part is removed: built again.
        add(
            &e,
            "message.part.removed.1",
            serde_json::json!({ "sessionID": "ses_one", "messageID": "msg_a1", "partID": "prt_t1" }),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let rebuilt = std::fs::read_to_string(&path).unwrap();
        // The log goes back to before the second reply (the engine's database put back from an
        // older copy): what was written from the events it lost goes, and the removal with them.
        e.execute(
            "delete from event where aggregate_id = 'ses_one' and seq > 8",
            [],
        )
        .unwrap();
        e.execute(
            "update event_sequence set seq = 8 where aggregate_id = 'ses_one'",
            [],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let gone_back = std::fs::read_to_string(&path).unwrap();
        // The session's version changes, which every record carries: built again under it.
        e.execute(
            "update session set version = '1.0.1' where id = 'ses_one'",
            [],
        )
        .unwrap();
        add(&e, "message.updated.1", message("msg_u3", "user", false));
        super::super::opencode::refresh_now(&QWENWORK);
        let re_versioned = std::fs::read_to_string(&path).unwrap();
        // The log's position runs ahead of its events for a moment (a sequence written before its
        // event, which the engine has not been seen to do): the event is read once it is there,
        // though the position no longer moves.
        let ahead: i64 = e
            .query_row(
                "select seq + 1 from event_sequence where aggregate_id = 'ses_one'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        e.execute(
            "update event_sequence set seq = ?1 where aggregate_id = 'ses_one'",
            [ahead],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        e.execute(
            "insert into event values ('ses_one', ?1, 'message.part.updated.1', ?2)",
            params![
                ahead,
                part(
                    serde_json::json!({ "id": "prt_u3", "messageID": "msg_u3", "type": "text", "text": "and the summary" })
                )
                .to_string()
            ],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let caught_up = std::fs::read_to_string(&path).unwrap();
        // The version changes with no event to go with it (#s662): built again under it all the
        // same, where the check for an unchanged log once skipped it.
        e.execute(
            "update session set version = '1.0.2' where id = 'ses_one'",
            [],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let re_versioned_quietly = std::fs::read_to_string(&path).unwrap();
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        std::env::remove_var("QWENWORK_DB");

        assert!(
            path.starts_with(root.join("opencode-mirror")),
            "{}",
            path.display()
        );
        assert_eq!(path.file_stem().and_then(|s| s.to_str()), Some(chat));
        assert!(listed.contains(&path), "listed with the store: {listed:?}");
        let mirrors: Vec<_> = listed
            .iter()
            .filter(|p| p.starts_with(store.parent().unwrap().join("opencode-mirror")))
            .collect();
        assert_eq!(mirrors, [&path], "one mirror, the chat's: {listed:?}");
        assert_eq!(claimed, (Agent::QWENWORK, true), "Qwenwork by provenance");
        match card {
            CardOutcome::Fresh { card, .. } => {
                assert_eq!(card.title.as_deref(), Some("Tidy the notes"))
            }
            other => panic!("no card: {other:?}"),
        }
        let kinds: Vec<BlockKind> = blocks.iter().map(block_kind).collect();
        assert!(kinds.contains(&BlockKind::User), "{kinds:?}");
        assert!(kinds.contains(&BlockKind::Assistant), "{kinds:?}");
        assert!(grown.starts_with(&first), "a growing log only appends");
        assert!(grown.contains("and the index"), "what the log added");
        assert!(
            !grown.contains("a rewritten prompt"),
            "a chat that grew is read past its last position only"
        );
        assert!(
            reread.contains("a rewritten prompt") && reread.contains("Indexed."),
            "a file this process did not leave: the whole log is read again"
        );
        assert!(
            rebuilt.contains("a rewritten prompt"),
            "a removal: the whole log is read again"
        );
        assert_ne!(
            rebuilt.lines().next(),
            first.lines().next(),
            "a rebuild has a new first line"
        );
        assert!(!rebuilt.contains("\"Done.\""), "the removed reply is gone");
        assert!(
            !gone_back.contains("Indexed.") && gone_back.contains("\"Done.\""),
            "a log that went back is read whole again"
        );
        assert!(
            re_versioned.contains("\"version\":\"1.0.1\"")
                && !re_versioned.contains("\"version\":\"1.0.0\""),
            "every record under the session's new version"
        );
        assert!(
            caught_up.contains("and the summary"),
            "an event behind a position already reached is still read"
        );
        assert!(
            re_versioned_quietly.contains("\"version\":\"1.0.2\"")
                && !re_versioned_quietly.contains("\"version\":\"1.0.1\""),
            "a version that changed alone is read too"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s942: a generation a turn runs in is named first as a candidate
    /// (`engineSessionCandidateV1.binding`). A new chat with a candidate alone is mirrored and
    /// listed, and a chat with a binding and a later candidate mirrors the candidate's generation
    /// after the bound one, in the chat's own folder. Both shapes were measured on denali; the
    /// values here are made up.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_pending_generation_is_mirrored() {
        use rusqlite::{params, Connection};
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        std::fs::create_dir_all(&store).unwrap();
        let harness = root.join(".harness/flash-cli/qwenwork");
        std::fs::create_dir_all(&harness).unwrap();
        let app = root.join("agents.db");
        let new_chat = "c0ffee00-0000-4000-8000-0000000000a1";
        let grown_chat = "c0ffee00-0000-4000-8000-0000000000a2";
        let binding = |native: &str, dir: &str, generation: u64, history: &str| {
            serde_json::json!({
                "engineId": "opencode", "workingDirectory": dir, "nativeSessionId": native,
                "generation": generation, "historyState": history, "subChatId": "sub",
            })
        };
        let candidate = |b: serde_json::Value| serde_json::json!({ "apiProtocol": "p", "modelId": "m", "binding": b });

        let a = Connection::open(&app).unwrap();
        a.execute_batch(
            "create table sub_chats (session_id text, ext text, name text, updated_at integer);
             create table chats (id text, name text, updated_at integer);",
        )
        .unwrap();
        let alone = serde_json::json!({
            "engineSessionCandidateV1": candidate(binding("ses_new", "/work/chats/pending-1", 1, "pending")),
        });
        let grown = serde_json::json!({
            "engineSessionBindingV1": binding("ses_g1", "/work/chats/pending-2", 1, "invalidated"),
            "engineSessionCandidateV1": candidate(binding("ses_g2", "/work/chats/pending-2", 2, "pending")),
        });
        for (chat, ext, name) in [
            (new_chat, alone, "A new chat"),
            (grown_chat, grown, "A grown chat"),
        ] {
            a.execute(
                "insert into sub_chats values (?1, ?2, ?3, 5)",
                params![chat, ext.to_string(), name],
            )
            .unwrap();
        }
        drop(a);

        let e = Connection::open(harness.join("qwenwork.db")).unwrap();
        e.execute_batch(
            "create table session (id text, parent_id text, directory text, version text, time_created integer);
             create table event_sequence (aggregate_id text, seq integer);
             create table event (aggregate_id text, seq integer, type text, data text);",
        )
        .unwrap();
        // One whole turn of `ses`, with enough in it to clear the store's size floor.
        let turn = |ses: &str, dir: &str, created: i64, prompt: &str| {
            e.execute(
                "insert into session values (?1, null, ?2, '1.0.0', ?3)",
                params![ses, dir, created],
            )
            .unwrap();
            let long = "a line the agent printed\n".repeat(200);
            let events = [
                (
                    "message.updated.1",
                    serde_json::json!({ "sessionID": ses, "info": { "id": format!("msg_u_{ses}"), "role": "user", "modelID": "m", "time": { "created": created } } }),
                ),
                (
                    "message.part.updated.1",
                    serde_json::json!({ "sessionID": ses, "time": 1, "part": { "id": format!("prt_u_{ses}"), "messageID": format!("msg_u_{ses}"), "type": "text", "text": prompt } }),
                ),
                (
                    "message.updated.1",
                    serde_json::json!({ "sessionID": ses, "info": { "id": format!("msg_a_{ses}"), "role": "assistant", "modelID": "m", "time": { "created": created } } }),
                ),
                (
                    "message.part.updated.1",
                    serde_json::json!({ "sessionID": ses, "time": 1, "part": { "id": format!("prt_b_{ses}"), "messageID": format!("msg_a_{ses}"), "type": "tool", "tool": "bash", "callID": format!("call_{ses}"), "state": { "status": "completed", "input": { "command": "ls" }, "output": long, "time": { "start": created + 1, "end": created + 2 } } } }),
                ),
                (
                    "message.updated.1",
                    serde_json::json!({ "sessionID": ses, "info": { "id": format!("msg_a_{ses}"), "role": "assistant", "modelID": "m", "time": { "created": created, "completed": created + 3 } } }),
                ),
            ];
            for (seq, (ty, data)) in events.iter().enumerate() {
                e.execute(
                    "insert into event values (?1, ?2, ?3, ?4)",
                    params![ses, seq as i64, ty, data.to_string()],
                )
                .unwrap();
            }
            e.execute(
                "insert into event_sequence values (?1, ?2)",
                params![ses, events.len() as i64 - 1],
            )
            .unwrap();
        };
        turn(
            "ses_new",
            "/work/chats/pending-1",
            1000,
            "a new chat's first turn",
        );
        turn(
            "ses_g1",
            "/work/chats/pending-2",
            1000,
            "the first generation",
        );
        turn(
            "ses_g2",
            "/work/chats/pending-2",
            2000,
            "the second generation",
        );

        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        std::env::set_var("QWENWORK_DB", &app);
        super::super::opencode::refresh_now(&QWENWORK);
        let listed = store_transcripts_for(&QWENWORK);
        let new_path = transcript_by_id_for(&QWENWORK, new_chat);
        let grown_path = transcript_by_id_for(&QWENWORK, grown_chat);
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        std::env::remove_var("QWENWORK_DB");

        let new_path = new_path.expect("a chat with a candidate alone is mirrored");
        assert!(listed.contains(&new_path), "and listed: {listed:?}");
        let new_text = std::fs::read_to_string(&new_path).unwrap();
        assert!(new_text.contains("a new chat's first turn"), "{new_text}");
        let grown_path = grown_path.expect("the grown chat is mirrored");
        let grown_text = std::fs::read_to_string(&grown_path).unwrap();
        let first = grown_text.find("the first generation");
        let second = grown_text.find("the second generation");
        assert!(
            first.is_some() && second.is_some() && first < second,
            "the candidate's generation after the bound one: {first:?} {second:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s662: a folder `QWENWORK_MIRROR_DIR` names that holds someone's files is not taken, and
    /// its transcripts, sub-agents included, are neither listed nor read as Qwenwork's; one the
    /// mirror took (it carries the mark) is.
    #[test]
    fn a_mirror_folder_not_taken_is_not_walked() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-not-taken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        std::fs::create_dir_all(&store).unwrap();
        let someones = root.join("someones");
        let slug = someones.join("-work-theirs");
        std::fs::create_dir_all(slug.join("t1").join("subagents")).unwrap();
        let theirs = slug.join("t1.jsonl");
        let line = r#"{"type":"user","message":{"role":"user","content":"theirs"},"sessionId":"t1","timestamp":"2026-11-23T01:00:00Z"}"#;
        std::fs::write(&theirs, format!("{line}\n").repeat(60)).unwrap();
        std::fs::write(
            slug.join("t1").join("subagents").join("agent-x.jsonl"),
            format!("{line}\n"),
        )
        .unwrap();
        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        std::env::set_var("QWENWORK_DB", root.join("no-agents.db"));
        std::env::set_var("QWENWORK_MIRROR_DIR", &someones);
        let listed = store_transcripts_for(&QWENWORK);
        let contained = store_contains_for(&QWENWORK, &theirs);
        let subs = subagent_transcripts_for(&QWENWORK);
        // The same folder once it carries the mark: the mirror's.
        std::fs::write(someones.join(".opencode-mirror"), b"").unwrap();
        let listed_taken = store_transcripts_for(&QWENWORK);
        let subs_taken = subagent_transcripts_for(&QWENWORK);
        std::env::remove_var("QWENWORK_MIRROR_DIR");
        std::env::remove_var("QWENWORK_DB");
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        assert!(!listed.contains(&theirs), "{listed:?}");
        assert!(!contained);
        assert!(subs.is_empty(), "{subs:?}");
        assert!(listed_taken.contains(&theirs), "{listed_taken:?}");
        assert_eq!(subs_taken.len(), 1, "{subs_taken:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s662: two chats share a folder; the one with two generations keeps its first one's history
    /// when the other gains a generation, after a restart too (what a refresh found is kept on
    /// disk, not in the process), and the other's earlier session joins it; a chat deleted in the
    /// app loses its join.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_chat_in_a_shared_folder_keeps_its_history_when_a_neighbour_gains_a_generation() {
        use rusqlite::{params, Connection};
        use serde_json::json;
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-opencode-joins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        std::fs::create_dir_all(&store).unwrap();
        let harness = root.join(".harness/flash-cli/qwenwork");
        std::fs::create_dir_all(&harness).unwrap();
        let app = root.join("agents.db");
        let dir = "/work/shared";
        let (chat_a, chat_b) = (
            "c0ffee00-0000-4000-8000-0000000000a1",
            "c0ffee00-0000-4000-8000-0000000000b1",
        );
        let binding = |native: &str, generation: u64| {
            json!({ "engineSessionBindingV1": {
                "engineId": "opencode", "workingDirectory": dir, "nativeSessionId": native, "generation": generation,
            }})
            .to_string()
        };
        let a = Connection::open(&app).unwrap();
        a.execute_batch(
            "create table sub_chats (session_id text, ext text, name text, updated_at integer);
             create table chats (id text, name text, updated_at integer);",
        )
        .unwrap();
        a.execute(
            "insert into sub_chats values (?1, ?2, 'Two goes', 5)",
            params![chat_a, binding("ses_a2", 2)],
        )
        .unwrap();
        a.execute(
            "insert into sub_chats values (?1, ?2, 'One go', 6)",
            params![chat_b, binding("ses_b1", 1)],
        )
        .unwrap();

        let e = Connection::open(harness.join("qwenwork.db")).unwrap();
        e.execute_batch(
            "create table session (id text, parent_id text, directory text, version text, time_created integer);
             create table event_sequence (aggregate_id text, seq integer);
             create table event (aggregate_id text, seq integer, type text, data text);",
        )
        .unwrap();
        // A session in the folder holding one prompt.
        let begin = |e: &Connection, sid: &str, created: i64, prompt: &str| {
            e.execute(
                "insert into session values (?1, null, ?2, '1.0.0', ?3)",
                params![sid, dir, created],
            )
            .unwrap();
            let events = [
                (
                    "message.updated.1",
                    json!({ "sessionID": sid, "info": { "id": format!("msg_{sid}"), "role": "user", "modelID": "mode-test", "time": { "created": created } } }),
                ),
                (
                    "message.part.updated.1",
                    json!({ "sessionID": sid, "part": { "id": format!("prt_{sid}"), "messageID": format!("msg_{sid}"), "type": "text", "text": prompt }, "time": 1 }),
                ),
            ];
            for (n, (ty, data)) in events.iter().enumerate() {
                e.execute(
                    "insert into event values (?1, ?2, ?3, ?4)",
                    params![sid, n as i64 + 1, ty, data.to_string()],
                )
                .unwrap();
            }
            e.execute(
                "insert into event_sequence values (?1, ?2)",
                params![sid, events.len() as i64],
            )
            .unwrap();
        };
        begin(&e, "ses_a1", 1000, "the first go of two");
        begin(&e, "ses_b1", 2000, "the only go so far");
        begin(&e, "ses_a2", 3000, "the second go of two");

        let mirrors = root.join("opencode-mirror").join("-work-shared");
        let read = |chat: &str| std::fs::read_to_string(mirrors.join(format!("{chat}.jsonl")));
        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        std::env::set_var("QWENWORK_DB", &app);
        super::super::opencode::refresh_now(&QWENWORK);
        let a_first = read(chat_a).unwrap();
        let b_first = read(chat_b).unwrap();

        // A restart, then the neighbour gains a generation.
        super::super::opencode::forget_kept();
        begin(&e, "ses_b2", 4000, "the next go");
        a.execute(
            "update sub_chats set ext = ?1 where session_id = ?2",
            params![binding("ses_b2", 2), chat_b],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let a_after = read(chat_a).unwrap();
        let b_after = read(chat_b).unwrap();
        let joins = super::super::opencode::read_joins(&root.join("opencode-mirror"));

        // A restart, then both gain a generation before the next refresh (the review of #s662).
        super::super::opencode::forget_kept();
        begin(&e, "ses_a3", 5000, "the third go of three");
        begin(&e, "ses_b3", 6000, "the third go of b");
        a.execute(
            "update sub_chats set ext = ?1 where session_id = ?2",
            params![binding("ses_a3", 3), chat_a],
        )
        .unwrap();
        a.execute(
            "update sub_chats set ext = ?1 where session_id = ?2",
            params![binding("ses_b3", 3), chat_b],
        )
        .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let a_both = read(chat_a).unwrap();
        let b_both = read(chat_b).unwrap();

        // The neighbour is deleted in the app: its join goes, and the chat keeps its own.
        a.execute("delete from sub_chats where session_id = ?1", [chat_b])
            .unwrap();
        super::super::opencode::forget_kept();
        super::super::opencode::refresh_now(&QWENWORK);
        let joins_left = super::super::opencode::read_joins(&root.join("opencode-mirror"));
        let a_last = read(chat_a).unwrap();
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        std::env::remove_var("QWENWORK_DB");

        assert!(
            a_first.contains("the first go of two") && a_first.contains("the second go of two"),
            "the chat that misses one joins the spare session"
        );
        assert!(b_first.contains("the only go so far"));
        assert!(
            a_after.contains("the first go of two") && a_after.contains("the second go of two"),
            "its history stands when the neighbour gains a generation"
        );
        assert_eq!(a_after, a_first, "and its mirror is left alone");
        assert!(
            b_after.contains("the only go so far") && b_after.contains("the next go"),
            "the neighbour's earlier session joins it"
        );
        assert!(!b_after.contains("the first go of two"));
        assert_eq!(
            joins.get(chat_a).map(Vec::as_slice),
            Some(["ses_a1".to_string(), "ses_a2".to_string()].as_slice())
        );
        assert_eq!(
            joins.get(chat_b).map(Vec::as_slice),
            Some(["ses_b1".to_string(), "ses_b2".to_string()].as_slice())
        );
        assert!(
            [
                "the first go of two",
                "the second go of two",
                "the third go of three"
            ]
            .iter()
            .all(|t| a_both.contains(t)),
            "both gaining at once, the chat keeps its history"
        );
        assert!(
            ["the only go so far", "the next go", "the third go of b"]
                .iter()
                .all(|t| b_both.contains(t)),
            "and so does the neighbour"
        );
        assert!(!joins_left.contains_key(chat_b), "{joins_left:?}");
        assert!(joins_left.contains_key(chat_a), "{joins_left:?}");
        assert!(a_last.contains("the first go of two"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s659: a sub-agent the engine ran for a chat's task call (a child session, `parent_id` the
    /// chat's) is mirrored in the family's layout beside the chat's mirror, on the sidechain, with
    /// a sidecar naming the call, so the call links to its child while it still runs and the reader
    /// draws the child's records under it; it is listed with the store's sub-agents, and it grows
    /// on its own while the chat's own log is quiet.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_opencode_sub_agent_is_mirrored_beside_its_chat_and_linked_to_its_call() {
        use rusqlite::{params, Connection};
        use serde_json::json;
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qw-opencode-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = root.join("projects");
        std::fs::create_dir_all(&store).unwrap();
        let harness = root.join(".harness/flash-cli/qwenwork");
        std::fs::create_dir_all(&harness).unwrap();
        let app = root.join("agents.db");
        let dir = "/work/chats/opencode-2";
        let chat = "c0ffee00-0000-4000-8000-000000000002";

        let a = Connection::open(&app).unwrap();
        a.execute_batch(
            "create table sub_chats (session_id text, ext text, name text, updated_at integer);
             create table chats (id text, name text, updated_at integer);",
        )
        .unwrap();
        let ext = json!({ "engineSessionBindingV1": {
            "engineId": "opencode", "workingDirectory": dir, "nativeSessionId": "ses_main", "generation": 1,
        }});
        a.execute(
            "insert into sub_chats values (?1, ?2, 'Survey the notes', 5)",
            params![chat, ext.to_string()],
        )
        .unwrap();
        drop(a);

        let e = Connection::open(harness.join("qwenwork.db")).unwrap();
        e.execute_batch(
            "create table session (id text, parent_id text, directory text, version text, time_created integer, agent text);
             create table event_sequence (aggregate_id text, seq integer);
             create table event (aggregate_id text, seq integer, type text, data text);
             insert into session values ('ses_main', null, '/work/chats/opencode-2', '1.0.0', 1000, 'build');
             insert into session values ('ses_kid', 'ses_main', '/work/chats/opencode-2', '1.0.0', 3000, 'general');
             insert into event_sequence values ('ses_main', 0);
             insert into event_sequence values ('ses_kid', 0);",
        )
        .unwrap();
        let add = |e: &Connection, sid: &str, ty: &str, data: serde_json::Value| {
            let seq: i64 = e
                .query_row(
                    "select seq + 1 from event_sequence where aggregate_id = ?1",
                    [sid],
                    |r| r.get(0),
                )
                .unwrap();
            e.execute(
                "insert into event values (?1, ?2, ?3, ?4)",
                params![sid, seq, ty, data.to_string()],
            )
            .unwrap();
            e.execute(
                "update event_sequence set seq = ?1 where aggregate_id = ?2",
                params![seq, sid],
            )
            .unwrap();
        };
        let message = |sid: &str, id: &str, role: &str, done: bool| {
            let mut info = json!({ "id": id, "role": role, "modelID": "mode-test", "time": { "created": 1000 } });
            if done {
                info["time"]["completed"] = json!(9000);
            }
            json!({ "sessionID": sid, "info": info })
        };
        let part =
            |sid: &str, p: serde_json::Value| json!({ "sessionID": sid, "part": p, "time": 1 });
        let task = |status: &str, named: bool, out: Option<&str>| {
            let mut state = json!({ "status": status, "input": { "description": "Survey notes", "prompt": "find the notes", "subagent_type": "general" }, "time": { "start": 2000 } });
            if named {
                state["metadata"] = json!({ "sessionId": "ses_kid" });
            }
            if let Some(out) = out {
                state["output"] = json!(out);
                state["time"]["end"] = json!(8000);
            }
            json!({ "id": "prt_task", "messageID": "msg_a1", "type": "tool", "tool": "task", "callID": "call_task", "state": state })
        };
        // The chat: a prompt, then a task call that runs, named from its second running update.
        let long = "a note the agent read\n".repeat(200);
        add(
            &e,
            "ses_main",
            "message.updated.1",
            message("ses_main", "msg_u1", "user", false),
        );
        add(
            &e,
            "ses_main",
            "message.part.updated.1",
            part(
                "ses_main",
                json!({ "id": "prt_u1", "messageID": "msg_u1", "type": "text", "text": "survey the notes" }),
            ),
        );
        add(
            &e,
            "ses_main",
            "message.updated.1",
            message("ses_main", "msg_a1", "assistant", false),
        );
        // A command first, so the chat clears the store's size floor and is listed.
        add(
            &e,
            "ses_main",
            "message.part.updated.1",
            part(
                "ses_main",
                json!({ "id": "prt_b0", "messageID": "msg_a1", "type": "tool", "tool": "bash", "callID": "call_ls", "state": { "status": "completed", "input": { "command": "ls" }, "output": long, "time": { "start": 1500, "end": 1600 } } }),
            ),
        );
        add(
            &e,
            "ses_main",
            "message.part.updated.1",
            part("ses_main", task("running", false, None)),
        );
        // The child: its prompt, a tool, and a reply still being written.
        add(
            &e,
            "ses_kid",
            "message.updated.1",
            message("ses_kid", "msg_k1", "user", false),
        );
        add(
            &e,
            "ses_kid",
            "message.part.updated.1",
            part(
                "ses_kid",
                json!({ "id": "prt_k1", "messageID": "msg_k1", "type": "text", "text": "find the notes" }),
            ),
        );
        add(
            &e,
            "ses_kid",
            "message.updated.1",
            message("ses_kid", "msg_k2", "assistant", false),
        );
        add(
            &e,
            "ses_kid",
            "message.part.updated.1",
            part(
                "ses_kid",
                json!({ "id": "prt_k2", "messageID": "msg_k2", "type": "tool", "tool": "read", "callID": "call_read", "state": { "status": "completed", "input": { "filePath": "/work/notes.md" }, "output": long, "time": { "start": 3100, "end": 3200 } } }),
            ),
        );

        std::env::set_var("QWENWORK_PROJECTS_DIR", &store);
        std::env::set_var("QWENWORK_DB", &app);
        // The child is under way before its call names it: mirrored, linked to no call yet.
        super::super::opencode::refresh_now(&QWENWORK);
        let early = transcript_by_id_for(&QWENWORK, chat).expect("the chat's mirror");
        let early_child = std::fs::read_to_string(
            early
                .parent()
                .unwrap()
                .join(chat)
                .join("subagents")
                .join("agent-ses_kid.jsonl"),
        )
        .expect("a child under way is mirrored");
        // The call names it: every record of the child's now names the call.
        add(
            &e,
            "ses_main",
            "message.part.updated.1",
            part("ses_main", task("running", true, None)),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let main = transcript_by_id_for(&QWENWORK, chat).expect("the chat's mirror");
        let child = main
            .parent()
            .unwrap()
            .join(chat)
            .join("subagents")
            .join("agent-ses_kid.jsonl");
        let meta = child.with_file_name("agent-ses_kid.meta.json");
        let first_child = std::fs::read_to_string(&child).expect("the sub-agent's mirror");
        let running_main = std::fs::read_to_string(&main).unwrap();
        let listed_mains = store_transcripts_for(&QWENWORK);
        let meta_body = std::fs::read_to_string(&meta).expect("the sub-agent's sidecar");
        let child_mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&child).unwrap().permissions().mode() & 0o777
        };
        let running_links = spawn_links(&main);
        let listed = subagent_transcripts_for(&QWENWORK);
        let running = claude_replay_core::parse_session_enriched_as(Agent::QWENWORK, &main)
            .unwrap()
            .blocks();

        // The child goes on while the chat's own log is quiet: its mirror grows.
        add(
            &e,
            "ses_kid",
            "message.part.updated.1",
            part(
                "ses_kid",
                json!({ "id": "prt_k3", "messageID": "msg_k2", "type": "text", "text": "Three notes.", "time": { "start": 3300, "end": 3400 } }),
            ),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let grown_child = std::fs::read_to_string(&child).unwrap();
        // The call ends: its result names the child.
        add(
            &e,
            "ses_main",
            "message.part.updated.1",
            part("ses_main", task("completed", true, Some("Three notes."))),
        );
        super::super::opencode::refresh_now(&QWENWORK);
        let finished = claude_replay_core::parse_session_enriched_as(Agent::QWENWORK, &main)
            .unwrap()
            .blocks();
        let finished_main = std::fs::read_to_string(&main).unwrap();
        let finished_child = std::fs::read_to_string(&child).unwrap();
        // The same log taken whole, into a mirror root of its own.
        std::env::set_var("QWENWORK_MIRROR_DIR", root.join("whole-again"));
        super::super::opencode::refresh_now(&QWENWORK);
        let whole_main_path =
            transcript_by_id_for(&QWENWORK, chat).expect("the chat's mirror, taken whole");
        let whole_main = std::fs::read_to_string(&whole_main_path).unwrap();
        let whole_child = std::fs::read_to_string(
            whole_main_path
                .parent()
                .unwrap()
                .join(chat)
                .join("subagents")
                .join("agent-ses_kid.jsonl"),
        )
        .unwrap();
        std::env::remove_var("QWENWORK_MIRROR_DIR");
        // The engine no longer has the child (it never drops one; the test does): its files go,
        // and it is no longer listed, so no cost of it is banked onto the chat.
        e.execute("delete from session where id = 'ses_kid'", [])
            .unwrap();
        super::super::opencode::refresh_now(&QWENWORK);
        let kid_gone = (child.exists(), meta.exists());
        let subs_after_kid_gone = subagent_transcripts_for(&QWENWORK);
        // The chat is deleted in the app (its row goes): its mirror goes, sub-agents and all.
        let a = Connection::open(&app).unwrap();
        a.execute("delete from sub_chats where session_id = ?1", [chat])
            .unwrap();
        drop(a);
        super::super::opencode::refresh_now(&QWENWORK);
        let after_delete = store_transcripts_for(&QWENWORK);
        let subs_after_delete = subagent_transcripts_for(&QWENWORK);
        std::env::remove_var("QWENWORK_PROJECTS_DIR");
        std::env::remove_var("QWENWORK_DB");

        let early_records: Vec<serde_json::Value> = early_child
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(
            early_records
                .iter()
                .all(|r| r["parent_tool_use_id"] == json!("")),
            "no call names it yet"
        );
        assert_ne!(
            early_child.lines().next(),
            first_child.lines().next(),
            "named, it is built again under a new first line"
        );
        let records: Vec<serde_json::Value> = first_child
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(!records.is_empty());
        assert!(
            records.iter().all(|r| r["type"] != "runtime-config"),
            "a sub-agent's file has no head of its own, as the family's"
        );
        for r in &records {
            assert_eq!(r["isSidechain"], json!(true), "{r}");
            assert_eq!(r["agentId"], json!("ses_kid"), "{r}");
            assert_eq!(r["parent_tool_use_id"], json!("call_task"), "{r}");
            assert_eq!(r["sessionId"], json!(chat), "{r}");
        }
        assert_eq!(records[0]["type"], json!("user"));
        assert!(
            records[0]["promptId"]
                .as_str()
                .is_some_and(|p| p.starts_with("mirror-")),
            "its first record carries when the file was begun: {}",
            records[0]
        );
        let meta: serde_json::Value = serde_json::from_str(&meta_body).unwrap();
        assert_eq!(meta["toolUseId"], json!("call_task"));
        assert_eq!(meta["agentType"], json!("general"));
        assert_eq!(meta["description"], json!("Survey notes"));
        assert!(
            running_links
                .iter()
                .any(|l| l.tool_use_id == "call_task" && l.agent_id == "ses_kid"),
            "the running call links to its child: {running_links:?}"
        );
        assert!(
            listed
                .iter()
                .any(|(p, _, parent)| p == &child && parent == chat),
            "listed with the store's sub-agents, under its chat: {listed:?}"
        );
        let sub = |blocks: &[claude_replay_engine::seam::Block]| {
            blocks.iter().find_map(|b| match b {
                claude_replay_engine::seam::Block::SubAgent(s) => Some(s.clone()),
                _ => None,
            })
        };
        let r = sub(&running).expect("the task call is a sub-agent block");
        assert_eq!(r.agent_id, "ses_kid", "linked while it runs");
        assert!(
            !r.blocks.is_empty(),
            "the child's records are drawn under it"
        );
        assert!(
            grown_child.starts_with(&first_child) && grown_child.len() > first_child.len(),
            "a child that goes on grows its mirror while the chat is quiet"
        );
        let f = sub(&finished).expect("still a sub-agent block");
        assert_eq!(f.agent_id, "ses_kid");
        assert!(f.blocks.len() >= r.blocks.len());
        assert!(listed_mains.contains(&main), "{listed_mains:?}");
        assert!(
            first_child.len() as u64 >= MIN_TRANSCRIPT_BYTES,
            "the child is big enough to be listed, were it a session"
        );
        assert!(
            !listed_mains
                .iter()
                .any(|p| p.components().any(|c| c.as_os_str() == "subagents")),
            "a sub-agent is never a session of its own: {listed_mains:?}"
        );
        assert!(
            finished_main.starts_with(&running_main) && finished_main.len() > running_main.len(),
            "the chat's mirror grew in place"
        );
        assert!(finished_child.starts_with(&grown_child), "and the child's");
        assert!(
            whole_main_path.starts_with(root.join("whole-again")),
            "{}",
            whole_main_path.display()
        );
        let rest = |s: &str| s.lines().skip(1).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            rest(&finished_main),
            rest(&whole_main),
            "grown, the chat's mirror holds what the whole log writes"
        );
        let unstamped = |s: &str| {
            let mut v: Vec<serde_json::Value> = s
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            if let Some(o) = v.first_mut().and_then(|f| f.as_object_mut()) {
                o.remove("promptId");
            }
            v
        };
        assert_eq!(
            unstamped(&finished_child),
            unstamped(&whole_child),
            "and so does the sub-agent's"
        );
        assert_eq!(
            kid_gone,
            (false, false),
            "a child the chat no longer has: its files go"
        );
        assert!(
            !subs_after_kid_gone.iter().any(|(p, _, _)| p == &child),
            "and it is no longer listed: {subs_after_kid_gone:?}"
        );
        assert!(!main.exists(), "a deleted chat's mirror goes");
        assert!(!child.exists(), "and its sub-agents with it");
        assert!(
            !after_delete.contains(&main),
            "it is no longer listed: {after_delete:?}"
        );
        assert!(
            subs_after_delete.is_empty(),
            "nor its sub-agents: {subs_after_delete:?}"
        );
        assert_eq!(child_mode, 0o600);
        let _ = std::fs::remove_dir_all(&root);
    }
}
