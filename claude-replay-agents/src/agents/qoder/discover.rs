//! **The Qoder store's transcript discovery** — the qodercli half of the shared `discover`
//! interface. Qoder CLI is a Claude-Code-format terminal agent whose store layout is
//! identical (`~/.qoder/projects/<slug>/<id>.jsonl`, same slug convention), so this is a
//! thin wrapper over `claude_discover`'s root-parameterized internals — only the root (and
//! the agent tag on candidates) differ. Parsing likewise delegates to the Claude
//! implementations (see the `QoderAdapter` in `adapters.rs`); the format-level tells are the
//! `runtime-config` head line carrying `reasoningEffort`/`contextWindow` (detection) and
//! `usage.credits` billing (metrics), both handled on the shared Claude paths. The store now
//! also holds the Qoder desktop app's sessions (#s468), written on the QoderWork family's engine
//! line, which the adapter decodes with the family's lists.

use claude_replay_engine::seam::{Agent, Candidate, CardMemo, CardOutcome};
use std::path::{Path, PathBuf};

/// Root under which Qoder CLI writes per-project transcript dirs.
pub(crate) fn projects_dir() -> PathBuf {
    if let Ok(p) = std::env::var("QODER_PROJECTS_DIR") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    Path::new(&home).join(".qoder").join("projects")
}

/// Qoder sessions scoped strictly to `cwd` or its nearest ancestor that has sessions —
/// the same no-global-fallback scoping as the Claude store.
pub fn candidates_scoped(cwd: &Path) -> Vec<Candidate> {
    crate::agents::claude::discover::candidates_scoped_in(
        &projects_dir(),
        Agent::QODER,
        cwd,
        claude_replay_engine::seam::home_dir().as_deref(),
    )
}

/// Every main transcript in the Qoder store, newest first — the store walk is Claude's
/// (`<root>/<slug>/<id>.jsonl`; sub-agent transcripts live one level deeper under
/// `<slug>/<sid>/subagents/` and are reached through their parent, never listed here).
pub(crate) fn store_transcripts() -> Vec<PathBuf> {
    crate::agents::claude::discover::store_transcripts_in(&projects_dir())
}

/// Find a Qoder transcript by session id (`<id>.jsonl`) anywhere under its projects dir.
pub fn transcript_by_id(id: &str) -> Option<PathBuf> {
    crate::agents::claude::discover::transcript_by_id_in(&projects_dir(), id)
}

/// The model ids this store records that Qoder bills in its own credits and that no price
/// catalog can know (#s1095): `auto`, the router, and `qmodel_latest`, an alias whose target
/// moves. The Qoder app's model picker labels `qmodel_latest` with a model of the day, but a
/// transcript never records what a call resolved to, and Qoder publishes credits per plan, not a
/// price per token for any model. These two are the ids the stores hold: measured on denali and
/// hong-devserver, 2026-12-17, in answers and in `runtime-config` heads, and nothing else. The
/// app's picker names more, which no store has shown yet, so they are still reported, as #s671
/// left QoderWork's: `qmodel_38max`, a dated model and not an alias, the other vendors'
/// `*model_latest`, `qmodel_latest_preview`, and the tiers `lite`, `efficient`, `performance` and
/// `ultimate`.
pub(crate) fn is_credit_alias(model: &str) -> bool {
    matches!(model, "auto" | "qmodel_latest")
}

/// Every `subagents/` dir that may hold this session's children, in probe order: beside the
/// transcript first (Claude's layout), then `<root>/<any-slug>/<sid>/subagents` across the
/// store. The second form is real, not defensive: a mid-session `cwd` change (entering a
/// worktree) makes qodercli file the companion dir under the NEW cwd's slug while the main
/// transcript stays under the original one — observed on a live store, where the beside-
/// the-transcript probe alone finds nothing.
pub(crate) fn subagents_dirs(path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return out;
    };
    if let Some(parent) = path.parent() {
        let d = parent.join(stem).join("subagents");
        if d.is_dir() {
            out.push(d);
        }
    }
    if let Ok(projects) = std::fs::read_dir(projects_dir()) {
        for proj in projects.flatten() {
            let d = proj.path().join(stem).join("subagents");
            if d.is_dir() && !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// The on-disk transcript for `agent_id` reached from the session at `session_path` —
/// Claude's beside-the-transcript shape plus the drifted-slug dirs `subagents_dirs` probes.
pub(crate) fn subagent_file(session_path: &Path, agent_id: &str) -> Option<PathBuf> {
    subagents_dirs(session_path)
        .into_iter()
        .map(|d| d.join(format!("agent-{agent_id}.jsonl")))
        .find(|f| f.is_file())
}

/// Qoder's `session_card` — wholly Claude's tail scanner: Qoder writes the same
/// `ai-title`/`custom-title`/`last-prompt` lines into the transcript itself, so there is
/// no external title store to consult (unlike QoderWork's sidecar/database).
pub(crate) fn session_card(path: &Path, memo: Option<&CardMemo>) -> CardOutcome {
    crate::agents::claude::discover::session_card(path, memo)
}

/// The live on-disk task list for a Qoder session — the same `<root>/<sessionId>/<n>.json`
/// layout as Claude's `~/.claude/tasks`, under `~/.qoder/tasks` (`QODER_TASKS_ROOT`
/// overrides for tests).
pub(crate) fn load_tasks(path: &Path) -> Option<claude_replay_engine::seam::TaskList> {
    let root = std::env::var_os("QODER_TASKS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            Path::new(&home).join(".qoder").join("tasks")
        });
    crate::agents::claude::discover::load_tasks_in(&root, path)
}

/// The per-user root under which the Qoder CLI keeps its scratch, `qoder-cli-<uid>` in the
/// per-user temp dir, for the account `uid` (#s928). `QODER_SCRATCH_ROOT` names that folder
/// itself, for tests, as `CLAUDE_SCRATCH_ROOT` names Claude Code's `/tmp/claude-<uid>`; the real
/// one is a system directory.
///
/// The per-user temp dir is the root because it is where the CLI's own runtime puts it: Node's
/// `os.tmpdir()` reads `$TMPDIR`, which macOS sets for every login to the folder
/// `confstr(_CS_DARWIN_USER_TEMP_DIR)` names (`/var/folders/<a>/<b>/T/`). Measured on denali
/// (2026-12-08, client 1.1.86-hotfix.17): a backgrounded command's `outputFile` was
/// `<that folder>/qoder-cli-503/<project slug>/<session id>/tasks/<task id>.output`. This process
/// asks `confstr` itself rather than reading its own `$TMPDIR`: a LaunchAgent (the paired monitor)
/// is not promised one, and this repository's own cargo config moves it into `target/`. Elsewhere
/// the temp dir is `std::env::temp_dir()` (`$TMPDIR`, else `/tmp`), which is what Node reads there.
///
/// `confstr` and `$TMPDIR` both name THIS account's folder, so it serves only a transcript this
/// account owns: `None` for any other `uid`, whose folder this process cannot name. On macOS that
/// folder is the account's own (`/var/folders/…/T`, mode 700); elsewhere `$TMPDIR` is often the
/// shared `/tmp`, as Claude Code's `/tmp/claude-<uid>` is everywhere (#283), which is why
/// [`scratch_dirs`] checks who could have made the folders (#s932). An empty override names
/// nothing (a relative folder would resolve against the monitor's own cwd).
#[cfg(unix)]
fn scratch_root(uid: u32) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("QODER_SCRATCH_ROOT").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    // SAFETY: `geteuid` takes nothing and cannot fail.
    if uid != unsafe { libc::geteuid() } {
        return None;
    }
    Some(user_temp_dir().join(format!("qoder-cli-{uid}")))
}

/// This account's per-user temp dir: on macOS what `confstr(_CS_DARWIN_USER_TEMP_DIR)` names,
/// whatever `$TMPDIR` says, falling back to `std::env::temp_dir()` if it names nothing; elsewhere
/// `std::env::temp_dir()`. Asked once per process: the answer is fixed for the account.
#[cfg(unix)]
fn user_temp_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        static DARWIN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        if let Some(dir) = DARWIN.get_or_init(darwin_user_temp_dir) {
            return dir.clone();
        }
    }
    std::env::temp_dir()
}

/// `confstr(_CS_DARWIN_USER_TEMP_DIR)`, or `None` when it names nothing.
#[cfg(target_os = "macos")]
fn darwin_user_temp_dir() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 1024];
    // SAFETY: `buf` is writable for `buf.len()` bytes, and `confstr` writes at most that many,
    // NUL included. It returns the length the whole value needs, NUL included, or 0 on failure.
    let need = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    // 0 is a failure; past the buffer the value was cut, so it names no real folder.
    if need <= 1 || need > buf.len() {
        return None;
    }
    let dir = std::ffi::OsStr::from_bytes(&buf[..need - 1]);
    Some(PathBuf::from(dir))
}

/// Where the Qoder CLI keeps scratch for the PROJECT a transcript belongs to (#s928):
/// `<scratch root>/<project slug>/`, the slug being the transcript's own folder under the store,
/// as Claude Code's is (#283). A backgrounded command writes its output under it, in
/// `<session id>/tasks/<task id>.output`, and the transcript names that file; Hong's ruling on
/// #s930 offers it "from the Qoder CLI temp folder", so the project folder is the unit, never the
/// whole `qoder-cli-<uid>` root and never one session's folder. The uid is the transcript's
/// OWNER's, and only this account's own folder can be named (see [`scratch_root`]). A transcript
/// that is not there owns nothing. Off unix there is no uid to name the folder by, so nothing.
///
/// Off macOS the per-user temp dir is often the shared `/tmp`, where another account could make
/// `qoder-cli-<uid>` first or put a link in its place, and the file gate resolves links on both
/// sides. So the project's folder counts only when that owner alone could have made it what it is,
/// by the rule Claude Code's `/tmp/claude-<uid>` takes (#s931, #s932): `project_scratch`, private
/// to the Claude family, so not a doc link. A folder that is not there yet explains nothing.
/// The CLI leaves both folders 755, the account's own (measured on denali, 2026-12-09, #s936,
/// umask 022): it follows the umask, so the rule keeps them on macOS, and on a Linux account
/// whose umask is 002 they are 775 and explain nothing (#s944).
pub(crate) fn scratch_dirs(transcript: &Path) -> Vec<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = std::fs::metadata(transcript) else {
            return Vec::new();
        };
        let Some(slug) = transcript.parent().and_then(Path::file_name) else {
            return Vec::new();
        };
        scratch_root(meta.uid())
            .and_then(|root| {
                crate::agents::claude::discover::project_scratch(&root, slug, meta.uid())
            })
            .into_iter()
            .collect()
    }
    #[cfg(not(unix))]
    {
        let _ = transcript;
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// `QODER_PROJECTS_DIR` is a PROCESS-global override and cargo tests share one process,
    /// so env-scoped tests serialize on this (the same discipline as the QoderWork suite).
    static STORE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A minimal Qoder-shaped transcript: the runtime-config head that drives detection
    /// (with the `reasoningEffort`/`contextWindow` keys QoderWork's head lacks), then
    /// Claude-shaped conversation lines with credits-bearing usage.
    fn write_fixture(path: &Path) {
        let mut f = std::fs::File::create(path).unwrap();
        writeln!(f, r#"{{"type":"runtime-config","sessionId":"abc123","model":"cmodel","reasoningEffort":null,"contextWindow":null,"timestamp":1786606218598}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"hello qoder"}}]}},"timestamp":"2026-08-13T07:32:00Z","isSidechain":false}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"cmodel","content":[{{"type":"thinking","thinking":"pondering","signature":""}}],"usage":{{"input_tokens":0,"output_tokens":0,"credits":1.25}}}},"timestamp":"2026-08-13T07:32:05Z","isSidechain":false}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","message":{{"role":"assistant","model":"cmodel","content":[{{"type":"text","text":"hi","citations":null}}],"usage":{{"input_tokens":0,"output_tokens":0,"credits":0.75}}}},"timestamp":"2026-08-13T07:32:06Z","isSidechain":false}}"#).unwrap();
    }

    /// #s1095: the Qoder adapter calls the two ids its stores hold deliberately unpriced, exact
    /// ids only. The picker's dated model, the aliases and tiers no store has shown, a near miss
    /// and a Claude model are still its news, and the Claude adapter answers for none of them.
    #[test]
    fn only_the_measured_credit_aliases_are_deliberately_unpriced() {
        use claude_replay_engine::seam::TranscriptAdapter;
        let qoder = crate::adapters::QoderAdapter;
        for id in ["auto", "qmodel_latest"] {
            assert!(is_credit_alias(id), "{id}");
            assert!(qoder.deliberately_unpriced(id), "{id}");
            assert!(
                !crate::adapters::ClaudeAdapter.deliberately_unpriced(id),
                "{id}"
            );
        }
        for id in [
            "qmodel_38max",
            "qmodel_latest_preview",
            "gmodel_latest",
            "ultimate",
            "Auto",
            "qmodel_latest ",
            "qmodel",
            "",
            "claude-opus-4-8",
        ] {
            assert!(!qoder.deliberately_unpriced(id), "{id:?}");
        }
    }

    /// Discovery over a fake Qoder store: candidates come back tagged `QODER`, scoped to the
    /// cwd's slug, and a bare id resolves to its transcript — the picker/`--latest`/bare-id
    /// surface the Claude store already has, on the Qoder root.
    #[test]
    fn discovers_and_resolves_from_the_qoder_store() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = Path::new("/Users/dev/proj");
        let slug = "-Users-dev-proj";
        std::fs::create_dir_all(root.join(slug)).unwrap();
        write_fixture(&root.join(slug).join("abc123.jsonl"));

        std::env::set_var("QODER_PROJECTS_DIR", &root);
        let by_id = transcript_by_id("abc123");
        let walked = store_transcripts();
        std::env::remove_var("QODER_PROJECTS_DIR");

        let cands = crate::agents::claude::discover::candidates_scoped_in(
            &root,
            Agent::QODER,
            cwd,
            Some(Path::new("/Users/dev")),
        );
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].agent, Agent::QODER);
        assert!(cands[0].cwd_affinity, "scoped to the cwd's own slug");
        assert_eq!(
            by_id.as_deref(),
            Some(root.join(slug).join("abc123.jsonl").as_path())
        );
        assert_eq!(walked.len(), 1, "the store walk sees the one transcript");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The delegation guarantee (the same one QoderWork's suite pins): parsing a Qoder
    /// transcript AS Qoder is byte-identical to parsing it as Claude — the adapter adds
    /// detection and a store, never a format fork. Credits land in the metrics bag either
    /// way, because the fold is Claude's.
    #[test]
    fn qoder_parse_is_byte_identical_to_claude_parse() {
        let f = std::env::temp_dir().join(format!("qd-equiv-{}.jsonl", std::process::id()));
        write_fixture(&f);
        let qd = claude_replay_core::parse_session_as(Agent::QODER, &f).unwrap();
        let cl = claude_replay_core::parse_session_as(Agent::CLAUDE, &f).unwrap();
        assert_eq!(
            format!("{:?}", qd.blocks()),
            format!("{:?}", cl.blocks()),
            "blocks identical under delegation"
        );
        assert_eq!(qd.user_times, cl.user_times);
        // What the FORMAT records of the runtime snapshot is each adapter's own declaration
        // (#62) — the qwork head carries context/effort, Claude Code effort/permission/client —
        // so it is the one metric that differs by design; everything else is byte-identical.
        let declared = |m: &claude_replay_core::Metrics| m.runtime.recorded.clone();
        assert_eq!(declared(&qd.metrics), ["context", "effort"]);
        assert_eq!(declared(&cl.metrics), ["effort", "permission", "client"]);
        let undeclared = |mut m: claude_replay_core::Metrics| {
            m.runtime.recorded.clear();
            m
        };
        assert_eq!(
            undeclared(qd.metrics.clone()),
            undeclared(cl.metrics.clone())
        );
        assert_eq!(qd.agent, Agent::QODER, "identity is the only difference");
        // The credits fold: 1.25 + 0.75 = 2.00 credits, surfaced by the shared footer.
        assert_eq!(qd.metrics.extra.get("credits_micro"), Some(&2_000_000));
        assert!(
            qd.metrics.footer().contains("~2.00 credits"),
            "footer: {}",
            qd.metrics.footer()
        );
        let _ = std::fs::remove_file(&f);
    }

    /// #s468: the Qoder store now also holds the Qoder desktop app's sessions, written on the
    /// QoderWork family's engine line (1.1.86), so a session there carries the family's head rows,
    /// record keys and Bash result shape, plus four bookkeeping shapes of its own. Parsed as Qoder
    /// while the `--unknown` sweep asks, none of them is reported, and a key nobody writes still is.
    ///
    /// The report is process-global and keeps the FIRST sighting's locator, so this case reads
    /// only its own session's rows (the made-up key proves the sweep was on for it). Two shapes
    /// here are also met by other cases through Claude's own decoder (`runtime-config` in
    /// `qoder_parse_is_byte_identical_to_claude_parse`, `requestTokenAnchor` in #s397's), so in a
    /// whole-suite run either may be filed under that case's session and is held here only when
    /// this case runs first, or alone; every other shape, and every #s468 entry, is this
    /// fixture's alone.
    #[test]
    fn a_qoder_session_knows_the_family_bookkeeping() {
        use claude_replay_engine::seam::{unknown_shapes, unknown_watch_keys};
        let f = std::env::temp_dir().join(format!("qd-s468-{}.jsonl", std::process::id()));
        // Hand-written from the shapes' keys and value types: made-up ids, digests and words.
        // Each key is here because a MEASUREMENT put it there, and the measurement is named, so a
        // later reader need not reconstruct it: the #s468 shape reading for the record types and
        // their keys, and #s851 for `requestTokenAnchor.requestId` on 100% of this store's 28
        // answers with no top-level `requestId` on any. Writing a key this file cannot cite is
        // what put Claude Code's top-level `requestId` here by assumption, where it stood until
        // #s851 measured the store and three review rounds argued from it.
        let lines = [
            r#"{"type":"runtime-config","sessionId":"s-s468","model":"auto","reasoningEffort":null,"contextWindow":null,"generation":1,"timestamp":1794470400000}"#,
            r#"{"type":"workspace-directories","sessionId":"s-s468","directories":["/w/skua"],"timestamp":"2026-11-12T08:00:00.000Z"}"#,
            r#"{"type":"attachment","version":"1.1.86","sessionId":"s-s468","uuid":"x1","timestamp":"2026-11-12T08:00:01.000Z","attachment":{"type":"mcp_lazy_tools_delta","content":"Tools you may load: ring_lookup","isInitial":true,"addedNames":["ring_lookup"],"removedNames":[]}}"#,
            r#"{"type":"user","version":"1.1.86","sessionId":"s-s468","uuid":"u1","timestamp":"2026-11-12T08:00:02.000Z","humanInput":"count the skua nests","requestSetId":"rs-468","businessModelKey":"auto","businessIdentity":{"product":"app","type":"agent","id":"rs-468","model_key":"auto"},"message":{"role":"user","content":[{"type":"text","text":"count the skua nests"}]}}"#,
            r#"{"type":"assistant","version":"1.1.86","sessionId":"s-s468","uuid":"a1","timestamp":"2026-11-12T08:00:03.000Z","responseGroupId":"rg-1","requestTokenAnchor":{"request":"aa11","response":"bb22","requestId":"req-1"},"message":{"id":"m-1","role":"assistant","model":"auto","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls notes"}}]}}"#,
            r#"{"type":"user","version":"1.1.86","sessionId":"s-s468","uuid":"u2","timestamp":"2026-11-12T08:00:04.000Z","toolUseResult":{"kind":"completed","stdout":"ridge.md","stderr":"","exitCode":0,"signal":null,"interrupted":false,"isImage":false,"noOutputExpected":false,"processStarted":true},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ridge.md"}]}}"#,
            r#"{"type":"assistant","version":"1.1.86","sessionId":"s-s468","uuid":"a2","timestamp":"2026-11-12T08:00:05.000Z","responseGroupId":"rg-2","requestTokenAnchor":{"request":"cc33","response":"dd44","requestId":"req-2"},"message":{"id":"m-2","role":"assistant","model":"auto","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cat cove.md"}}]}}"#,
            r#"{"type":"user","version":"1.1.86","sessionId":"s-s468","uuid":"u3","timestamp":"2026-11-12T08:00:06.000Z","toolUseResult":{"kind":"completed","stdout":"","stderr":"cat: cove.md: No such file","exitCode":1,"signal":null,"interrupted":false,"isImage":false,"noOutputExpected":false,"isError":true,"processStarted":true},"message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"cat: cove.md: No such file","is_error":true}]}}"#,
            r#"{"type":"assistant","version":"1.1.86","sessionId":"s-s468","uuid":"a3","timestamp":"2026-11-12T08:00:07.000Z","responseGroupId":"rg-3","requestTokenAnchor":{"request":"ee55","response":"ff66","requestId":"req-3"},"aQoderKeyNobodyWrites468":1,"message":{"id":"m-3","role":"assistant","model":"auto","content":[{"type":"text","text":"Fourteen nests on the ridge."}]}}"#,
            r#"{"type":"active-leaf","sessionId":"s-s468","leafUuid":"a3","explicit":false,"timestamp":"2026-11-12T08:00:08.000Z"}"#,
        ];
        std::fs::write(&f, lines.join("\n") + "\n").unwrap();
        unknown_watch_keys(true);
        let parsed = claude_replay_core::parse_session_as(Agent::QODER, &f).unwrap();
        let _ = std::fs::remove_file(&f);
        assert_eq!(parsed.agent, Agent::QODER);
        let mut reported: Vec<String> = unknown_shapes()
            .into_iter()
            .filter(|s| s.example.as_deref() == Some("s-s468"))
            .map(|s| format!("{} {}", s.at.as_str(), s.name))
            .collect();
        reported.sort();
        assert_eq!(
            reported,
            vec!["record.key assistant.aQoderKeyNobodyWrites468".to_string()],
            "the family's shapes and the four new ones are known; the made-up key is not"
        );
    }

    /// The session card comes from the transcript's own title/prompt lines — Qoder writes
    /// `ai-title` and `last-prompt` exactly as Claude Code does.
    #[test]
    fn session_card_reads_the_transcripts_own_title_lines() {
        let d = std::env::temp_dir().join(format!("qd-card-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("abc123.jsonl");
        std::fs::write(
            &p,
            concat!(
                "{\"type\":\"ai-title\",\"sessionId\":\"abc123\",\"aiTitle\":\"配置 qoder 适配\"}\n",
                "{\"type\":\"last-prompt\",\"sessionId\":\"abc123\",\"lastPrompt\":\"do the thing\"}\n",
            ),
        )
        .unwrap();
        match session_card(&p, None) {
            CardOutcome::Fresh { card, .. } => {
                assert_eq!(card.title.as_deref(), Some("配置 qoder 适配"));
                assert_eq!(card.last_prompt.as_deref(), Some("do the thing"));
                assert_eq!(card.name, None, "a generated title is no name (#s389)");
            }
            other => panic!("expected a fresh card, got {other:?}"),
        }
        // #s389: a title the person set is the session's name, as in Claude Code.
        let named = d.join("def456.jsonl");
        std::fs::write(
            &named,
            "{\"type\":\"custom-title\",\"sessionId\":\"def456\",\"customTitle\":\"迁移脚本\"}\n",
        )
        .unwrap();
        let CardOutcome::Fresh { card, .. } = session_card(&named, None) else {
            panic!("a fresh card")
        };
        assert_eq!(card.name.as_deref(), Some("迁移脚本"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The main/sub-agent chain, end to end on Qoder's real on-disk layout: a parent
    /// `Agent` spawn whose `tool_result` carries `toolUseResult.agentId`, and the child at
    /// `<sid>/subagents/agent-<id>.jsonl` — the same flat dir Claude's enrichment walks.
    /// The child's `redacted_thinking` decodes to the placeholder, never the ciphertext.
    #[test]
    fn subagent_chain_enriches_from_the_qoder_layout() {
        use claude_replay_engine::seam::Block;
        let d = std::env::temp_dir().join(format!("qd-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let sadir = d.join("sess1").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();

        let parent = d.join("sess1.jsonl");
        std::fs::write(&parent, concat!(
            r#"{"type":"runtime-config","sessionId":"sess1","model":"cmodel","reasoningEffort":null,"contextWindow":null,"timestamp":1786606218598}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"research this"}]},"timestamp":"2026-08-13T08:00:00Z"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"cmodel","content":[{"type":"tool_use","id":"tu1","name":"Agent","input":{"description":"调研架构","prompt":"go","subagent_type":"Explore"}}],"usage":{"input_tokens":0,"output_tokens":0,"credits":2.0}},"timestamp":"2026-08-13T08:00:10Z"}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"done"}]},"toolUseResult":{"agentId":"aExplore-1234","status":"completed"},"timestamp":"2026-08-13T08:01:00Z"}"#, "\n",
        )).unwrap();
        std::fs::write(sadir.join("agent-aExplore-1234.jsonl"), concat!(
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"go"}]},"timestamp":"2026-08-13T08:00:11Z","isSidechain":true,"agentId":"aExplore-1234","parent_tool_use_id":"tu1"}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"cmodel","content":[{"type":"redacted_thinking","data":"QE:c2VjcmV0","reasoning_item":{"id":"ri1"}}],"usage":{"input_tokens":0,"output_tokens":0,"credits":0.5}},"timestamp":"2026-08-13T08:00:20Z","isSidechain":true}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"cmodel","content":[{"type":"text","text":"child answer"}],"usage":{"input_tokens":0,"output_tokens":0,"credits":0.25}},"timestamp":"2026-08-13T08:00:30Z","isSidechain":true}"#, "\n",
        )).unwrap();

        let s = claude_replay_core::parse_session_enriched_as(Agent::QODER, &parent).unwrap();
        let blocks = s.blocks();
        let sa = blocks
            .iter()
            .find_map(|b| match b {
                Block::SubAgent(sa) => Some(sa),
                _ => None,
            })
            .expect("the Agent spawn folds to a SubAgent block");
        assert_eq!(
            sa.agent_id, "aExplore-1234",
            "joined via toolUseResult.agentId"
        );
        assert!(
            !sa.blocks.is_empty(),
            "child transcript attached from subagents/"
        );
        let child_dump = format!("{:?}", sa.blocks);
        assert!(
            child_dump.contains("[redacted thinking]"),
            "redacted reasoning keeps its place in the work span"
        );
        assert!(
            !child_dump.contains("QE:"),
            "the ciphertext is never surfaced"
        );
        assert!(child_dump.contains("child answer"));
        // The parent's own credits folded through the shared accumulator.
        assert_eq!(s.metrics.extra.get("credits_micro"), Some(&2_000_000));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The DRIFTED layout observed on a live store: the session enters a worktree
    /// mid-run, so qodercli files `subagents/` under the NEW cwd's slug while the main
    /// transcript stays under the original slug. `subagents_dirs` finds the drifted dir
    /// through the store root, and enrichment attaches the child from there.
    #[test]
    fn subagents_are_found_across_a_mid_session_cwd_change() {
        use claude_replay_engine::seam::Block;
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-drift-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let orig = root.join("-Users-dev-proj");
        let drifted = root.join("-Users-dev-proj--qoder-worktrees-wt");
        std::fs::create_dir_all(&orig).unwrap();
        let sadir = drifted.join("sess2").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();

        let parent = orig.join("sess2.jsonl");
        std::fs::write(&parent, concat!(
            r#"{"type":"runtime-config","sessionId":"sess2","model":"cmodel","reasoningEffort":null,"contextWindow":null,"timestamp":1786606218598}"#, "\n",
            r#"{"type":"assistant","message":{"role":"assistant","model":"cmodel","content":[{"type":"tool_use","id":"tu1","name":"Agent","input":{"description":"survey","prompt":"go","subagent_type":"Explore"}}],"usage":{"input_tokens":0,"output_tokens":0,"credits":1.0}},"timestamp":"2026-08-13T09:00:10Z"}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"done"}]},"toolUseResult":{"agentId":"aExplore-9999","status":"completed"},"timestamp":"2026-08-13T09:01:00Z"}"#, "\n",
        )).unwrap();
        std::fs::write(
            sadir.join("agent-aExplore-9999.jsonl"),
            concat!(
                r#"{"type":"assistant","message":{"role":"assistant","model":"cmodel","content":[{"type":"text","text":"drifted child"}],"usage":{"input_tokens":0,"output_tokens":0,"credits":0.1}},"timestamp":"2026-08-13T09:00:30Z","isSidechain":true}"#,
                "\n",
            ),
        )
        .unwrap();

        std::env::set_var("QODER_PROJECTS_DIR", &root);
        let dirs = subagents_dirs(&parent);
        let by_id = subagent_file(&parent, "aExplore-9999");
        let s = claude_replay_core::parse_session_enriched_as(Agent::QODER, &parent).unwrap();
        std::env::remove_var("QODER_PROJECTS_DIR");

        assert_eq!(
            dirs,
            vec![sadir.clone()],
            "the drifted dir is the only candidate"
        );
        assert_eq!(
            by_id.as_deref(),
            Some(sadir.join("agent-aExplore-9999.jsonl").as_path())
        );
        let blocks = s.blocks();
        let sa = blocks
            .iter()
            .find_map(|b| match b {
                Block::SubAgent(sa) => Some(sa),
                _ => None,
            })
            .expect("SubAgent block");
        assert!(
            format!("{:?}", sa.blocks).contains("drifted child"),
            "the child attaches from the drifted slug"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The live task list reads from `~/.qoder/tasks/<sessionId>/<n>.json` — Claude's
    /// sidecar layout on the Qoder root, so the TUI/HTML task panel works unchanged.
    #[test]
    fn load_tasks_reads_the_qoder_tasks_store() {
        let root = std::env::temp_dir().join(format!("qd-tasks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("sess9")).unwrap();
        std::fs::write(
            root.join("sess9").join("1.json"),
            r#"{"id":"1","subject":"Implementing Slice 4","status":"in_progress"}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("sess9").join("2.json"),
            r#"{"id":"2","subject":"done thing","status":"completed"}"#,
        )
        .unwrap();
        let transcript = root.join("sess9.jsonl");

        std::env::set_var("QODER_TASKS_ROOT", &root);
        let tasks = load_tasks(&transcript);
        std::env::remove_var("QODER_TASKS_ROOT");

        let tasks = tasks.expect("task list loads");
        assert_eq!(tasks.items.len(), 2);
        assert_eq!(tasks.items[0].subject, "Implementing Slice 4");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// PROVENANCE-FIRST detection (#20 follow-up): a session inside `~/.qoder/projects` is
    /// Qoder's even though its `runtime-config` head is in-band IDENTICAL to a real
    /// QoderWork head — the store decides, before any sniff. The same bytes outside any
    /// store honestly label as QoderWork: the shared head is the qwork-family signature,
    /// and nothing in-band is distinctively Qoder's.
    #[test]
    fn detection_attributes_the_qoder_store_by_provenance() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-prov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let slug = root.join("-Users-dev-proj");
        std::fs::create_dir_all(&slug).unwrap();
        let inside = slug.join("abc123.jsonl");
        write_fixture(&inside);

        std::env::set_var("QODER_PROJECTS_DIR", &root);
        let claimed = claude_replay_core::discover::detect_agent_claimed(&inside);
        std::env::remove_var("QODER_PROJECTS_DIR");
        assert_eq!(
            claimed,
            (Agent::QODER, true),
            "the store attributes the session, marker-free"
        );

        let outside =
            std::env::temp_dir().join(format!("qd-prov-out-{}.jsonl", std::process::id()));
        write_fixture(&outside);
        assert_eq!(
            claude_replay_core::discover::detect_agent_claimed(&outside),
            (Agent::QODERWORK, true),
            "out-of-store, the shared runtime-config head sniffs as QoderWork"
        );
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s668: a Qoder sub-agent, loaded into its parent's tree by the adapter's own `enrich` (over
    /// each candidate `subagents/` dir), is folded by the family's decoder, so its `api_retry` is
    /// drawn inside the tree as in the child opened alone.
    #[test]
    fn a_sub_agent_in_its_parent_s_tree_keeps_the_family_s_own_records() {
        use claude_replay_engine::seam::{Block, SessionAccumulator, TranscriptAdapter};
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-s668-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let slug = root.join("-Users-dev-proj");
        let sadir = slug.join("sid68").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();
        let sess = slug.join("sid68.jsonl");
        std::fs::write(
            &sess,
            r##"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"subagent_type":"general-purpose","description":"child","prompt":"go"}}]}}
{"type":"user","toolUseResult":{"agentId":"aq668","status":"completed"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"done"}]}}
"##,
        )
        .unwrap();
        std::fs::write(
            sadir.join("agent-aq668.jsonl"),
            r##"{"type":"user","message":{"content":"go"}}
{"type":"system","subtype":"api_retry","level":"error","content":"Upstream answered 502 Bad Gateway","error":"server_error","error_status":502,"attempt":2,"max_retries":10,"retry_delay_ms":4000,"isSidechain":true,"agentId":"aq668","version":"1.1.71","sessionId":"sid68","timestamp":"2026-11-23T01:00:00.000Z","uuid":"rq668"}
"##,
        )
        .unwrap();
        std::env::set_var("QODER_PROJECTS_DIR", &root);
        let adapter: &'static dyn TranscriptAdapter = &crate::adapters::QoderAdapter;
        let mut acc = SessionAccumulator::new(adapter);
        let mut reader = std::io::BufReader::new(std::fs::File::open(&sess).unwrap());
        acc.advance_reader(&mut reader).unwrap();
        let mut blocks = acc.fold().0;
        adapter.enrich(&sess, &mut blocks);
        std::env::remove_var("QODER_PROJECTS_DIR");
        let drawn = blocks
            .iter()
            .find_map(|b| match b {
                Block::SubAgent(sa) => Some(format!("{:?}", sa.blocks)),
                _ => None,
            })
            .expect("a SubAgent");
        assert!(
            drawn.contains("API error: Upstream answered 502"),
            "{drawn}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s669: a grandchild filed under another of the session's candidate dirs than its parent
    /// (a `cwd` change between the two spawns) is still found: every child, at every depth, is
    /// looked for in each dir.
    #[test]
    fn a_grandchild_under_another_candidate_dir_resolves_in_the_tree() {
        use claude_replay_engine::seam::{Block, SessionAccumulator, TranscriptAdapter};
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-s669-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let here = root.join("-Users-dev-proj").join("sid69").join("subagents");
        let there = root
            .join("-Users-dev-proj--qoder-worktrees-wt")
            .join("sid69")
            .join("subagents");
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let sess = root.join("-Users-dev-proj").join("sid69.jsonl");
        std::fs::write(
            &sess,
            r##"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_C","name":"Agent","input":{"subagent_type":"general-purpose","description":"child","prompt":"go"}}]}}
{"type":"user","toolUseResult":{"agentId":"aq1","status":"completed"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_C","content":"done"}]}}
"##,
        )
        .unwrap();
        std::fs::write(
            here.join("agent-aq1.jsonl"),
            r##"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_G","name":"Agent","input":{"subagent_type":"general-purpose","description":"grandchild","prompt":"deeper"}}]},"isSidechain":true}
{"type":"user","toolUseResult":{"agentId":"aq2","status":"completed"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_G","content":"done"}]},"isSidechain":true}
"##,
        )
        .unwrap();
        std::fs::write(
            there.join("agent-aq2.jsonl"),
            r##"{"type":"assistant","message":{"content":[{"type":"text","text":"grandchild words"}]},"isSidechain":true}
"##,
        )
        .unwrap();
        std::env::set_var("QODER_PROJECTS_DIR", &root);
        let adapter: &'static dyn TranscriptAdapter = &crate::adapters::QoderAdapter;
        let mut acc = SessionAccumulator::new(adapter);
        let mut reader = std::io::BufReader::new(std::fs::File::open(&sess).unwrap());
        acc.advance_reader(&mut reader).unwrap();
        let mut blocks = acc.fold().0;
        adapter.enrich(&sess, &mut blocks);
        std::env::remove_var("QODER_PROJECTS_DIR");
        let sub = |blocks: &[Block]| {
            blocks.iter().find_map(|b| match b {
                Block::SubAgent(sa) => Some(sa.clone()),
                _ => None,
            })
        };
        let child = sub(&blocks).expect("the child");
        let grandchild = sub(&child.blocks).expect("the grandchild's spawn");
        assert!(
            format!("{:?}", grandchild.blocks).contains("grandchild words"),
            "{:?}",
            grandchild.blocks
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The Qoder CLI's scratch for the project `slug` under `root`, the root and the project's
    /// folder each made with `mode`, as the CLI makes them (#s932).
    #[cfg(unix)]
    fn cli_scratch(root: &Path, slug: &str, mode: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let project = root.join(slug);
        std::fs::create_dir_all(&project).unwrap();
        for d in [root, project.as_path()] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        project
    }

    /// #s928: a Qoder CLI session explains its project's folder in the CLI's temp folder,
    /// `<root>/<project slug>/`, the slug being the transcript's own folder: under
    /// `QODER_SCRATCH_ROOT` that root is the override, and without it this account's
    /// `<per-user temp dir>/qoder-cli-<uid>` (whose path `only_this_accounts_cli_temp_folder_is_named`
    /// holds), where this synthetic project never ran, so nothing. A transcript that is not there
    /// owns nothing, and since #s932 neither does a folder the CLI has not made yet.
    #[cfg(unix)]
    #[test]
    fn a_qoder_session_explains_its_projects_folder_in_the_cli_temp_folder() {
        use claude_replay_engine::seam::TranscriptAdapter;
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-scratch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proj = root.join("store").join("-w-nests");
        std::fs::create_dir_all(&proj).unwrap();
        let sess = proj.join("s-s928.jsonl");
        write_fixture(&sess);
        let scratch = root.join("qoder-cli-scratch");
        let adapter = &crate::adapters::QoderAdapter;

        std::env::set_var("QODER_SCRATCH_ROOT", &scratch);
        let unmade = adapter.scratch_dirs(&sess);
        let made = cli_scratch(&scratch, "-w-nests", 0o700);
        let moved = adapter.scratch_dirs(&sess);
        let missing = adapter.scratch_dirs(&proj.join("gone.jsonl"));
        std::env::remove_var("QODER_SCRATCH_ROOT");
        let real = adapter.scratch_dirs(&sess);

        assert!(unmade.is_empty(), "a folder not made yet: {unmade:?}");
        assert_eq!(moved, vec![made], "the project's folder");
        assert!(missing.is_empty(), "a missing transcript owns nothing");
        assert!(
            real.is_empty(),
            "no folder for a project the CLI never ran: {real:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s932: off macOS the CLI's temp folder is often the shared `/tmp`, so the project's folder
    /// counts only when the transcript's owner alone could have made it what it is, by #s931's
    /// rule: kept as the CLI makes it (755 under umask 022, measured on denali, #s936) and at 700,
    /// and refused when the root or the project's folder is a link, is another account's, or is
    /// writable by its group or by anyone.
    #[cfg(unix)]
    #[test]
    fn a_qoder_projects_scratch_counts_only_when_its_owner_alone_could_have_made_it() {
        use claude_replay_engine::seam::TranscriptAdapter;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("qd-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proj = root.join("store").join("-w-nests");
        std::fs::create_dir_all(&proj).unwrap();
        let sess = proj.join("s-s932.jsonl");
        write_fixture(&sess);
        let uid = std::fs::metadata(&sess).unwrap().uid();
        let adapter = &crate::adapters::QoderAdapter;
        let chmod = |p: &Path, mode: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        // Each case its own root, named by `QODER_SCRATCH_ROOT`.
        let mut seen = Vec::new();
        let mut case = |name: &str, make: &dyn Fn(&Path)| {
            let scratch = root.join(name);
            make(&scratch);
            std::env::set_var("QODER_SCRATCH_ROOT", &scratch);
            let got = adapter.scratch_dirs(&sess);
            std::env::remove_var("QODER_SCRATCH_ROOT");
            seen.push((name.to_string(), got));
        };
        case("private", &|s: &Path| {
            cli_scratch(s, "-w-nests", 0o700);
        });
        case("readable", &|s: &Path| {
            cli_scratch(s, "-w-nests", 0o755);
        });
        case("group-root", &|s: &Path| {
            cli_scratch(s, "-w-nests", 0o700);
            chmod(s, 0o770);
        });
        case("world-root", &|s: &Path| {
            cli_scratch(s, "-w-nests", 0o700);
            chmod(s, 0o1777);
        });
        case("group-project", &|s: &Path| {
            cli_scratch(s, "-w-nests", 0o700);
            chmod(&s.join("-w-nests"), 0o720);
        });
        case("linked-root", &|s: &Path| {
            let real = cli_scratch(&root.join("elsewhere-root"), "-w-nests", 0o700);
            std::os::unix::fs::symlink(real.parent().unwrap(), s).unwrap();
        });
        case("linked-project", &|s: &Path| {
            let real = cli_scratch(&root.join("elsewhere-project"), "-w-nests", 0o700);
            cli_scratch(s, "-other", 0o700);
            std::os::unix::fs::symlink(&real, s.join("-w-nests")).unwrap();
        });
        let by = |name: &str| {
            seen.iter()
                .find(|(n, _)| n == name)
                .map(|(_, got)| got.clone())
                .unwrap()
        };
        assert_eq!(by("private"), vec![root.join("private").join("-w-nests")]);
        assert_eq!(by("readable"), vec![root.join("readable").join("-w-nests")]);
        for refused in [
            "group-root",
            "world-root",
            "group-project",
            "linked-root",
            "linked-project",
        ] {
            assert!(by(refused).is_empty(), "{refused}: {:?}", by(refused));
        }
        // Another account's: the same folders, judged for a uid that did not make them.
        assert_eq!(
            crate::agents::claude::discover::project_scratch(
                &root.join("private"),
                std::ffi::OsStr::new("-w-nests"),
                uid.wrapping_add(1),
            ),
            None,
            "another account's"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s928: only the account this process runs as has its folder named: a transcript another
    /// uid owns gets none (this process cannot name that account's temp dir, and must not lend it
    /// its own), and this account's is `<per-user temp dir>/qoder-cli-<uid>`. An empty
    /// `QODER_SCRATCH_ROOT` is no override.
    #[cfg(unix)]
    #[test]
    fn only_this_accounts_cli_temp_folder_is_named() {
        let _env = STORE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("QODER_SCRATCH_ROOT", "");
        // SAFETY: `geteuid` takes nothing and cannot fail.
        let me = unsafe { libc::geteuid() };
        let other = scratch_root(me.wrapping_add(1));
        let own = scratch_root(me);
        std::env::remove_var("QODER_SCRATCH_ROOT");
        assert_eq!(other, None, "another account's transcript names no folder");
        assert_eq!(
            own,
            Some(user_temp_dir().join(format!("qoder-cli-{me}"))),
            "this account's own"
        );
    }

    /// #s928: on macOS the per-user temp dir is the one `confstr` names, whatever `$TMPDIR` says
    /// (this repository's cargo config moves `$TMPDIR` into `target/`), and it is the account's
    /// own `/var/folders/…/T` folder.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_per_user_temp_dir_on_macos_is_confstrs() {
        let dir = darwin_user_temp_dir().expect("confstr names this account's temp dir");
        assert!(dir.is_absolute(), "{}", dir.display());
        assert!(
            dir.components().any(|c| c.as_os_str() == "folders"),
            "under /var/folders: {}",
            dir.display()
        );
        assert_eq!(user_temp_dir(), dir);
    }
}
