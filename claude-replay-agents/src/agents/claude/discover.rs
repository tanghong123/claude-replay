//! **Claude's transcript discovery** — the Claude half of the shared `discover` interface
//! (mirrors `codex_discover`). Locates Claude Code's per-project transcripts under
//! `~/.claude/projects/<slug>/<id>.jsonl`, scoped to the cwd or its nearest ancestor with
//! sessions. The agent-neutral pieces — the [`Candidate`] type, `ancestors_below`,
//! `detect_agent`, `first_cwd`, and the cross-agent `resolve_any`/`candidates_all`
//! dispatchers — live in the facade crate's `discover`.

use claude_replay_engine::seam::{
    Agent, BackgroundWork, Candidate, CardMemo, CardOutcome, ClientWait, SessionCard,
};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// How much of a transcript's tail to scan for the title lines.
///
/// They are appended *repeatedly* as a session evolves, so the current value is the LAST
/// occurrence — which makes this a tail read, not a head read. 256 KiB is the same window
/// `agent-jdi` already uses for its in-flight-tool check, and it comfortably spans the last
/// several turns of even a very chatty session.
const TAIL_BYTES: u64 = 256 * 1024;

/// Root under which Claude Code writes per-project transcript dirs.
pub fn projects_dir() -> PathBuf {
    if let Ok(p) = std::env::var("CLAUDE_PROJECTS_DIR") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    Path::new(&home).join(".claude").join("projects")
}

/// The Claude home holding [`projects_dir`]: its parent, as [`client_wait`] finds a transcript's
/// home from the store above it. Per-process files such as `sessions/<pid>.json` live here, so a
/// relocated store (a test's included) never reads the user's ordinary home.
pub fn claude_home() -> PathBuf {
    let projects = projects_dir();
    projects
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Root under which Claude Code writes its per-user scratch: `/tmp/claude-<uid>` (#283).
/// `CLAUDE_SCRATCH_ROOT` points it elsewhere, for tests — the real one is a system directory.
fn scratch_root(uid: u32) -> PathBuf {
    if let Ok(p) = std::env::var("CLAUDE_SCRATCH_ROOT") {
        return PathBuf::from(p);
    }
    PathBuf::from(format!("/tmp/claude-{uid}"))
}

/// Where Claude Code keeps scratch for the PROJECT a transcript belongs to (#283):
/// `<scratch root>/<project slug>/`, beside the store's own `<projects>/<project slug>/`.
///
/// Measured on the owner's machine (2026-09-25): under `/private/tmp/claude-502` each project slug
/// holds one directory per id — `scratchpad/`, `tasks/*.output`, `images/` — and the ids are not
/// only the project's sessions: a sub-agent or a workflow agent a session spawned keeps its own id
/// there, and the parent's transcript names paths in it. So the project is the unit, as broad as
/// the session's cwd (which containment already admits) and never the whole per-user root.
///
/// The uid is the transcript's OWNER: the account that ran Claude Code is the one that owns the
/// scratch. `502` is one account's uid, never a constant.
///
/// The per-user root sits in a temp folder every account shares (`/tmp`), so the project's folder
/// counts only when that owner alone could have made it what it is (#s931): see
/// `project_scratch`, private to this crate, so not a doc link.
pub fn scratch_dirs(transcript: &Path) -> Vec<PathBuf> {
    // A transcript that is not there owns nothing — neither scratch below.
    if std::fs::metadata(transcript).is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // A root session's transcript sits directly in its project's store directory.
        if let (Ok(meta), Some(slug)) = (
            std::fs::metadata(transcript),
            transcript.parent().and_then(Path::file_name),
        ) {
            out.extend(project_scratch(&scratch_root(meta.uid()), slug, meta.uid()));
        }
    }
    if let Some(job) = job_tmp_dir(transcript) {
        out.push(job);
    }
    if let Some(uploads) = uploads_dir(transcript) {
        out.push(uploads);
    }
    out
}

/// The files the session's background work writes to (#s1269): its helpers' transcripts, and what its
/// commands print into, `<scratch root>/<project slug>/<session id>/tasks/<id>.output`.
///
/// Measured over 24 such folders of clients 2.1.356 to 2.1.358 (2026-12-24): 5,429 entries, all named
/// `.output`, up to 703 in one folder; each folder whose session's transcript was still there lay
/// under that transcript's own project slug (23 of 23); and the 317 that were links all led to a
/// helper's transcript. A link is therefore left out: that transcript is listed itself, and its dated
/// records say more than its size. The project's folder counts only as [`scratch_dirs`] counts it,
/// when nobody but the transcript's owner could have made it.
///
/// A forked session's commands can print under the id of the session it was forked from: 7 of 10
/// forks did (client 2.1.346, 2026-12-24), for up to 18 hours, and then under their own. Those
/// outputs aren't listed. That folder is the other session's too, and what the other one's commands
/// print would then pass for this one's.
pub(crate) fn background_work(transcript: &Path) -> BackgroundWork {
    #[cfg(unix)]
    let outputs = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(transcript)
            .map(|m| task_outputs(&scratch_root(m.uid()), m.uid(), transcript))
            .unwrap_or_default()
    };
    #[cfg(not(unix))]
    let outputs = Vec::new();
    BackgroundWork {
        transcripts: super::model::helper_transcripts(transcript),
        outputs,
    }
}

/// The output files, links left out, of the session at `transcript` under the per-user scratch
/// `root` of `uid`. The folder's own listing says which are links, so none is opened or measured.
#[cfg(unix)]
fn task_outputs(root: &Path, uid: u32, transcript: &Path) -> Vec<PathBuf> {
    let (Some(slug), Some(session)) = (
        transcript.parent().and_then(Path::file_name),
        transcript.file_stem(),
    ) else {
        return Vec::new();
    };
    let Some(project) = project_scratch(root, slug, uid) else {
        return Vec::new();
    };
    std::fs::read_dir(project.join(session).join("tasks"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "output"))
        .collect()
}

/// The project's folder under the per-user scratch root, `<root>/<slug>`, when only `uid` could
/// have made it what it is (#s931): the root and the project's folder are each a real directory,
/// not a symbolic link, owned by `uid`, and writable by neither its group nor anyone else.
///
/// The root is `/tmp/claude-<uid>`, in a temp folder every account on the machine may write. The
/// file gate resolves links on both sides before it compares (`contained_kind`), so another account
/// that made `claude-<uid>` first, or put a link in its place, would have had the session explain
/// wherever it pointed. Claude Code makes both folders itself with mode 700 (measured on diablo,
/// 2026-12-09: `/private/tmp/claude-503` and every project folder in it, `drwx------`, the
/// account's own), and inside a folder only its owner may write nobody else can plant anything, so
/// the two checks cover what is below them. A folder that is not there yet explains nothing.
/// Another family whose agent keeps a per-user scratch in a shared temp folder uses it too.
#[cfg(unix)]
pub(crate) fn project_scratch(root: &Path, slug: &std::ffi::OsStr, uid: u32) -> Option<PathBuf> {
    let dir = root.join(slug);
    (private_to(root, uid) && private_to(&dir, uid)).then_some(dir)
}

/// Whether `dir` is a directory only `uid` may change: not a symbolic link (the folder's own entry
/// is read, never what it points to), owned by `uid`, and with no write bit for its group or others.
#[cfg(unix)]
fn private_to(dir: &Path, uid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.file_type().is_dir() && m.uid() == uid && m.mode() & 0o022 == 0)
}

/// The session whose scratch a working directory lies in (#373), when it lies in one: a session
/// started THERE was started by that one. knack's agent ran `claude -p` in git worktrees under its
/// own scratchpad (`<scratch root>/<project slug>/<session id>/scratchpad/wt-240`, 13 of them
/// measured on the owner's machine, 2026-10-04), and each landed in the list as a project of its
/// own; the owner wants them under the project of the session that started them.
///
/// Two layouts, both Claude Code's own:
/// - **the per-project scratch**: `<scratch root>/<project slug>/<session id>/…`. The root is
///   `$CLAUDE_SCRATCH_ROOT` when set, else any `/tmp/claude-<uid>` (or `/private/tmp/claude-<uid>`,
///   which is what a macOS process records as its cwd). The component after the slug must be a
///   whole session id (a UUID); a directory that merely looks like one is the caller's to refuse,
///   since only it knows which sessions exist.
/// - **a background job's tmp** (#291): `<claude home>/jobs/<eight characters>/tmp/…`, counted only
///   when the job's `state.json` names a session starting with those characters (`sessionId`, or
///   `resumeSessionId`), exactly as [`scratch_dirs`] admits it.
///
/// Reads nothing but that `state.json`, so it is cheap enough for a scan; the answer never changes
/// for a cwd, so a caller asks once.
pub fn scratch_owner(cwd: &Path) -> Option<String> {
    let comps: Vec<&str> = cwd
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    // The per-project scratch, under the configured root…
    if let Ok(root) = std::env::var("CLAUDE_SCRATCH_ROOT") {
        if let Ok(rest) = cwd.strip_prefix(&root) {
            let mut it = rest.components().filter_map(|c| c.as_os_str().to_str());
            if let (Some(_slug), Some(sid)) = (it.next(), it.next()) {
                if is_session_id(sid) {
                    return Some(sid.to_string());
                }
            }
        }
    }
    // …or under `/tmp/claude-<uid>` (`/private/tmp` on macOS).
    let tmp_at = match comps.as_slice() {
        ["tmp", ..] => Some(1),
        ["private", "tmp", ..] => Some(2),
        _ => None,
    };
    if let Some(i) = tmp_at {
        let root_ok = comps
            .get(i)
            .and_then(|c| c.strip_prefix("claude-"))
            .is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()));
        if root_ok {
            if let Some(sid) = comps.get(i + 2).filter(|c| is_session_id(c)) {
                return Some((*sid).to_string());
            }
        }
    }
    // A background job's tmp.
    let j = comps.iter().position(|c| *c == "jobs")?;
    let (prefix, tmp) = (comps.get(j + 1)?, comps.get(j + 2)?);
    if *tmp != "tmp" || prefix.len() != 8 {
        return None;
    }
    let mut home = PathBuf::from("/");
    for c in &comps[..j] {
        home.push(c);
    }
    let state = std::fs::read_to_string(home.join("jobs").join(prefix).join("state.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&state).ok()?;
    ["sessionId", "resumeSessionId"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(serde_json::Value::as_str))
        .find(|sid| sid.starts_with(prefix) && is_session_id(sid))
        .map(str::to_string)
}

/// A whole session id: Claude Code names sessions by a UUID (`8-4-4-4-12` hex).
fn is_session_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Where Claude Code saves the images pasted into a session (#324): `<claude home>/uploads/<session
/// id>/<8 hex>-image.png`, named by an `inlined_image_paths` record right after the prompt (client
/// 2.1.283). The directory is the WHOLE session id — unlike a job's, not a prefix — so it needs no
/// check beyond the name. A sub-agent gets its ROOT session's, as with the job tmp: a child is
/// handed no pasted images of its own. `<claude home>` comes from the transcript's path, never
/// from `$HOME`.
fn uploads_dir(transcript: &Path) -> Option<PathBuf> {
    let (home, session) = job_home_and_session(transcript)?;
    Some(home.join("uploads").join(session))
}

/// A BACKGROUND session's own workspace (#291): `<claude home>/jobs/<first eight characters of the
/// session id>/tmp`. Claude Code gives every daemon-hosted session a directory there — `state.json`
/// (the job's facts), `timeline.jsonl` (its state history) and an empty `tmp/` — and an agent uses
/// that `tmp` as a scratch the way it uses the per-project one: measured on the owner's machine
/// (2026-09-26), one session had built git worktrees, a helper script and logs in it, and 749 of its
/// 69,985 transcript lines name paths there.
///
/// The directory name is only a PREFIX, so it is not enough on its own: the job's `state.json` must
/// NAME this transcript's session (`sessionId`, or `resumeSessionId` — a resumed session keeps the
/// entry it was created with). Without that check a session would claim the scratch of any other
/// whose id happens to start with the same eight characters.
///
/// **A sub-agent gets its ROOT session's job tmp**, deliberately: the job belongs to the session
/// the daemon hosts, its `tmp` is where that session's work happens, and a child spawned inside it
/// reads and writes the same files. (Its own id has no job directory at all.)
///
/// `<claude home>` comes from the transcript's own path — the parent of the `projects/` directory it
/// sits under — never from `$HOME`, so a test's store stays hermetic and a relocated store is
/// followed rather than guessed at.
fn job_tmp_dir(transcript: &Path) -> Option<PathBuf> {
    let (home, session) = job_home_and_session(transcript)?;
    let prefix = session.get(..8)?;
    let dir = home.join("jobs").join(prefix);
    let state = std::fs::read_to_string(dir.join("state.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&state).ok()?;
    let names = ["sessionId", "resumeSessionId"];
    let named = names
        .iter()
        .any(|k| v.get(*k).and_then(serde_json::Value::as_str) == Some(session.as_str()));
    named.then(|| dir.join("tmp"))
}

/// The store's `<claude home>` and the SESSION a transcript belongs to — its own id for a root
/// transcript, its root's for a sub-agent.
///
/// Both come from the path's SHAPE, not from a directory's name: a root session is
/// `<store>/<slug>/<sid>.jsonl` and a spawn is `<store>/<slug>/<sid>/subagents/agent-*.jsonl`, so
/// the store is two (or four) levels up and the home is its parent — `~/.claude/projects` →
/// `~/.claude`. Keyed on the name `projects` it would find nothing in a relocated store, which is
/// every store a test builds (`CLAUDE_PROJECTS_DIR`).
fn job_home_and_session(transcript: &Path) -> Option<(PathBuf, String)> {
    let parent = transcript.parent()?;
    let (store, session) = if parent.file_name() == Some(std::ffi::OsStr::new("subagents")) {
        let root = parent.parent()?; // <store>/<slug>/<sid>
        (
            root.parent()?.parent()?,
            root.file_name()?.to_str()?.to_string(),
        )
    } else {
        (
            parent.parent()?,
            transcript.file_stem()?.to_str()?.to_string(),
        )
    };
    Some((store.parent()?.to_path_buf(), session))
}

/// What Claude Code says a live session is waiting on (#s76), from its per-process status file
/// `<claude home>/sessions/<pid>.json`: `status` `waiting` with `waitingFor` `input needed` (an
/// `AskUserQuestion`) or `permission prompt` (a call awaiting permission — and a plan awaiting
/// approval, which the client reports the same way). Measured on 2.1.296, which keeps the pending
/// call itself out of the transcript until it resolves, so the transcript alone reads Thinking.
///
/// The file is named for a PROCESS, so the session is found by the `sessionId` it names; when
/// more than one does (a crashed process's file left behind, then a resume), the one updated last
/// speaks. A permission prompt while the session is in plan mode — the transcript's last
/// `permission-mode` record says `plan` — is the plan's approval.
pub fn client_wait(transcript: &Path) -> Option<ClientWait> {
    let (home, session) = job_home_and_session(transcript)?;
    let mut newest: Option<(u64, serde_json::Value)> = None;
    for entry in std::fs::read_dir(home.join("sessions")).ok()?.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(v) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        else {
            continue;
        };
        if v.get("sessionId").and_then(serde_json::Value::as_str) != Some(session.as_str()) {
            continue;
        }
        let at = v
            .get("updatedAt")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if newest.as_ref().is_none_or(|(t, _)| at > *t) {
            newest = Some((at, v));
        }
    }
    let (_, v) = newest?;
    if v.get("status").and_then(serde_json::Value::as_str) != Some("waiting") {
        return None;
    }
    match v.get("waitingFor").and_then(serde_json::Value::as_str)? {
        "input needed" => Some(ClientWait::Question),
        "permission prompt" if in_plan_mode(transcript) => Some(ClientWait::PlanApproval),
        "permission prompt" => Some(ClientWait::Permission),
        _ => None,
    }
}

/// Is the session in plan mode, by the last `permission-mode` record in its transcript's tail?
/// The client writes one when the mode is set and again among the records it appends at a turn's
/// end, so the last 256 KB is where the current one is.
fn in_plan_mode(transcript: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 256 * 1024;
    let Ok(mut f) = std::fs::File::open(transcript) else {
        return false;
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).is_err() {
        return false;
    }
    let mut tail = Vec::new();
    if f.read_to_end(&mut tail).is_err() {
        return false;
    }
    String::from_utf8_lossy(&tail)
        .lines()
        .rev()
        .filter(|l| l.contains("\"permission-mode\""))
        .find_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            (v.get("type")?.as_str()? == "permission-mode")
                .then(|| v.get("permissionMode")?.as_str().map(|m| m == "plan"))
                .flatten()
        })
        .unwrap_or(false)
}

/// The records that take a moved session BACK: a turn's own records. One of them after a
/// `continued-in` means the old session was taken up again. Anything else may follow the move:
/// the client's bookkeeping (`cost-state`, `last-prompt`, `custom-title`, …) and the move's own
/// `queue-operation` enqueues. One transcript reviewed for #s294 had five enqueues 33–41 ms after
/// its `continued-in` and nothing more, and the new session opened a second later holding that
/// same queue. Every real take-back seen there went on with a `user` record.
const CONVERSATION_TYPES: &[&str] = &["user", "assistant"];

/// The session a Claude conversation was MOVED to (#s294). Claude Code 2.1.312 moves an
/// interactive session into a daemon background job under a new id ("parking" it, measured: an
/// idle `claude --resume A` in a herdr pane started `claude daemon run` and went on as B with
/// nothing typed), and ends A's transcript with
/// `{"type":"continued-in","continuedInSessionId":B,"timestamp":…}`. The pane's process still
/// names A in its argv, so this record is what says the pane now shows B.
///
/// Read from the last 64 KB: the record must be the transcript's last CONVERSATION-level line
/// (`CONVERSATION_TYPES`: a `user` or `assistant` record), and must name a session id. A cut
/// first line in the window, or a line still being written, is skipped.
pub fn continued_in(transcript: &Path) -> Option<claude_replay_engine::seam::Continuation> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: u64 = 64 * 1024;
    let mut f = std::fs::File::open(transcript).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail).ok()?;
    for line in String::from_utf8_lossy(&tail).lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(ty) = v.get("type").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if ty == "continued-in" {
            let session = v.get("continuedInSessionId")?.as_str()?;
            if session.is_empty() || !session.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
                return None;
            }
            let at = v
                .get("timestamp")
                .and_then(serde_json::Value::as_str)
                .and_then(claude_replay_engine::seam::parse_ts)
                .filter(|s| *s > 0)?;
            return Some(claude_replay_engine::seam::Continuation {
                session: session.to_string(),
                at: at as u64,
            });
        }
        if CONVERSATION_TYPES.contains(&ty) {
            return None;
        }
    }
    None
}

/// How much of a transcript's head holds its first `derived-from` record (#s653): the client
/// writes it as the session is made, before the first prompt (measured on 2.1.330: line 1 of a
/// one-shot an agent's Bash started, line 3 of a fork, after `mode` and `atis-latch`), so for
/// those it sits well inside this bound.
///
/// A BRANCH is the exception, and the reason `fork_origin` does not rely on that record (#s854):
/// `/branch` writes copies of the parent's records FIRST, so on the one branch session measured
/// the first of its five `derived-from` records is at byte 414,060 — far past this. Raising the
/// bound to reach it was never the trade, since this probe runs for every session in a scan;
/// the branch's parent is read from `forkedFrom` on an early copy instead.
const DERIVED_FROM_HEAD: u64 = 64 * 1024;

/// The other session a Claude session derives from by `via` (#s653): the first entry of the
/// head's first `derived-from` record, `{type, v, sessionId, sessions: [{type, id, via}]}`, that
/// is a `claude_code_session` reached `via` and names a session other than this one (the
/// record's own `sessionId` and the transcript's stem). A resume or a compaction writes an entry
/// naming the session itself, so a session that was only resumed answers `None`; a fork also
/// inherits its parent's `resume` and `compact` entries (#s800), which name the parent but are
/// not read here, since only the `via` asked for is. REVISIT a fork of a fork, predicted from the
/// client's code and not measured: its parent's own fork entry comes first in the list (`[...,
/// fork G, fork P]`), so this, taking the first, would answer the grandparent G, not P.
///
/// That REVISIT has its evidence now, and the two readers of this one list deliberately run in
/// OPPOSITE directions: `derived_from_unknown`'s `parent_via` (`model.rs`) takes the LAST entry
/// of a via, because #s800 measured that a derived session writes its parent's list and then its
/// own entry — so the last of a via is its own parent, and the fix for the REVISIT above is to
/// read the last here too. Not done in #s854, on purpose: it would change which session an
/// existing fork of a fork is linked to, which is the monitor's family wiring and not this
/// task's subject, and no fork of a fork has been measured. #s854 also narrows what it can
/// reach — `forkedFrom` is asked first and names the direct parent, so for any client writing
/// the copy marker this path no longer decides. Settled in its own task with its own
/// measurement; until then neither direction is an accident.
///
/// Measured 2026-11-22 in a throwaway Claude home with client 2.1.330: a fork
/// (`--resume A --fork-session`) writes `{id: A, via: "fork"}`; a one-shot started with A's id in
/// `CLAUDE_CODE_SESSION_ID` (as an agent's Bash starts it) writes `{id: A, via: "subprocess",
/// started: <itself>}`. Parsed, never matched as text; a cut last line fails to parse.
fn derived_from(path: &Path, via: &str) -> Option<String> {
    let head = head_text(path)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    derived_from_in(&head, stem, via)
}

/// The head every question about where a session came from is answered from: at most
/// `DERIVED_FROM_HEAD` bytes, read ONCE. `fork_origin` asks three questions of it (#s854) and an
/// ordinary session answers `None` to all three, so a read per question would have cost every
/// session in a scan three reads of 64 KB to learn nothing.
fn head_text(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(DERIVED_FROM_HEAD)
        .read_to_end(&mut head)
        .ok()?;
    Some(String::from_utf8_lossy(&head).into_owned())
}

/// [`derived_from`] over a head already read. A cut last line fails to parse and is dropped,
/// which is what bounds this to the head at all.
fn derived_from_in(head: &str, stem: &str, via: &str) -> Option<String> {
    let record = head
        .lines()
        .filter(|l| l.contains("\"derived-from\""))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v.get("type").and_then(serde_json::Value::as_str) == Some("derived-from"))?;
    let own = record
        .get("sessionId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    record.get("sessions")?.as_array()?.iter().find_map(|e| {
        let id = e.get("id")?.as_str()?;
        (e.get("type")?.as_str()? == "claude_code_session"
            && e.get("via")?.as_str()? == via
            && !id.is_empty()
            && id != own
            && id != stem)
            .then(|| id.to_string())
    })
}

/// The parent a Claude session was copied from: a FORK's parent (#142, #s653) or a BRANCH's
/// (#s854, the `/branch` command of client 2.1.337). Until client 2.1.329 a fork's transcript did
/// not name its parent at all, and only a live fork engine's argv did (`note_forks_from_argv` in
/// the monitor).
///
/// Three questions of ONE head, and their order is the decision:
///
/// 1. `forkedFrom` on a copied record, which names the parent DIRECTLY. Asked first because a
///    direct name beats an inherited one: a branch OF A FORK carries its parent's `fork` entry,
///    which names the GRANDparent, so asking `fork` first would answer the wrong session.
///    The client writes `forkedFrom` on a FORK's copies as well (read from its code, recorded in
///    the census beside `requestSessionId`), so on a plain fork 1 and 2 name the same session and
///    asking 1 first changes nothing there. The order is load-bearing only for the inherited
///    cases, which is what `a_branch_of_a_fork_takes_its_direct_parent_over_an_inherited_entry`
///    holds.
/// 2. a `fork` entry — a plain fork's measured answer, unchanged by this.
/// 3. a `branch` entry, last, and defence in depth rather than a path anything measured takes:
///    on a real branch the copies come BEFORE the `derived-from` record, so a head holding that
///    record holds `forkedFrom`-bearing copies too and 1 has already answered. What is left for
///    3 is a client that writes a `branch` entry without `forkedFrom` on its copies, which
///    nobody has seen — and the branch of a branch below, where it answers the wrong session if
///    asked before 1.
///
/// Why 1 is not just a tidier 3. The copies are large (at least 80,000 bytes on the branch
/// measured: 11 lines over 4,000 characters, one over 32,000), so the first `derived-from` record
/// sits PAST the 64 KB head and neither 2 nor 3 can see it; only `forkedFrom`, on the small first
/// copy, is inside. And 2 would not answer even inside the head, because `derived_from` reads the
/// FIRST `derived-from` record, whose list was measured as `[compact P, branch P]` — no `fork`
/// entry at all, one naming the parent appearing only on the later records.
///
/// REVISIT, each predicted from the shape and NOT measured on a real session, though the first
/// two are held by cases built from the shapes above: a branch of a fork and a branch of a
/// branch, where 1 answers the nearest parent because each copy's `forkedFrom` is rewritten as
/// it is copied, which is why 1 is asked first. A fork of a fork is the shape where 2 and 3
/// would still be reached — by a client that writes the entry and no copy marker — and there
/// `derived_from_in`'s first-match answers the GRANDparent, since a derived session's head
/// carries its parent's entries before its own. That is #s863's question, not this one's: for
/// any client writing the copy marker, 1 has already answered.
pub fn fork_origin(path: &Path) -> Option<String> {
    let head = head_text(path)?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    forked_from_in(&head, stem)
        .or_else(|| derived_from_in(&head, stem, "fork"))
        .or_else(|| derived_from_in(&head, stem, "branch"))
}

/// The parent named by `forkedFrom` on the first record of the head carrying one (#s854): a
/// branch opens with copies of its parent's records, each keeping the parent's record whole with
/// the `sessionId` rewritten and one key added, `forkedFrom: {sessionId, messageUuid}` — the
/// parent and the parent record's uuid (measured on denali with client 2.1.337: 17 copies, 11 of
/// them attachments, 5 user records and the parent's compact boundary).
///
/// The first PARSABLE such record, never a line number: a record is readable only if its whole
/// line falls inside the head, and on that branch the first copy was under 2,000 characters while
/// later ones ran past 32,000.
///
/// `forkedFrom` must be a top-level object holding a `sessionId` string, so a transcript that
/// merely MENTIONS the key in its text answers `None`. That is not hypothetical: on
/// hong-devserver 8 transcripts match the string `forkedFrom` and not one carries it as a key —
/// this task's own description among them, which is how the string first read as 8 branches.
fn forked_from_in(head: &str, stem: &str) -> Option<String> {
    head.lines()
        .filter(|l| l.contains("\"forkedFrom\""))
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        // Against the FILE's name only, and deliberately not against the record's own
        // `sessionId` the way `derived_from_in` checks its record's (#s854 review): the two
        // `sessionId`s mean different things. There, the record is the session's own
        // `derived-from`, so an entry naming it is a self-edge. Here, the record is a COPY of
        // the PARENT's, and `/branch` rewriting its `sessionId` is what makes them differ — a
        // copy the client left unrewritten has `sessionId` equal to `forkedFrom.sessionId`,
        // both the parent, and that is the parent's name and not a self-edge. Measured: adding
        // the symmetric check turned such a copy's answer from the parent into `None`, which is
        // a family of one for a session whose parent the file names perfectly well.
        .find_map(|v| {
            let id = v.get("forkedFrom")?.get("sessionId")?.as_str()?.to_string();
            (!id.is_empty() && id != stem).then_some(id)
        })
}

/// The session whose tools started this Claude session (#s653), from its own `derived-from`
/// record: until client 2.1.329 only a live process's inherited `CLAUDE_CODE_SESSION_ID` said so
/// (`bank_started_by` in the monitor).
pub fn launched_by(path: &Path) -> Option<String> {
    derived_from(path, "subprocess")
}

/// All transcript files under a store root — shared with the QoderWork store, whose
/// on-disk layout (`<root>/<slug>/<id>.jsonl`) is identical to Claude Code's.
pub(crate) fn all_transcripts_in(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<(SystemTime, PathBuf)> = Vec::new();
    let Ok(projects) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    for proj in projects.flatten() {
        let Ok(entries) = std::fs::read_dir(proj.path()) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                let mtime = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                out.push((mtime, p));
            }
        }
    }
    out.sort_by_key(|(mtime, _)| std::cmp::Reverse(*mtime));
    out.into_iter().map(|(_, p)| p).collect()
}

/// The slug Claude Code uses for a directory: '/' and '.' replaced by '-'.
fn slug_for(dir: &Path) -> String {
    dir.to_string_lossy().replace(['/', '.'], "-")
}

/// Transcript files inside one project dir (`<root>/slug`), with mtimes.
fn transcripts_in_project(root: &Path, slug: &str) -> Vec<(SystemTime, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root.join(slug)) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((mtime, p));
        }
    }
    out
}

/// The `(mtime, path)` transcripts of the **nearest ancestor of `cwd`** (up the directory
/// chain, strictly inside `home` — #69) that owns any — the "no global fallback" scoping both
/// scoped Claude lookups share (a directory with no session history up its chain yields
/// nothing, so unrelated projects never leak in). Mirrors
/// `codex_discover::nearest_ancestor_sessions`.
fn nearest_project_transcripts(
    root: &Path,
    cwd: &Path,
    home: Option<&Path>,
) -> Vec<(SystemTime, PathBuf)> {
    claude_replay_engine::seam::ancestors_below(cwd, home)
        .into_iter()
        .map(|dir| transcripts_in_project(root, &slug_for(&dir)))
        .find(|t| !t.is_empty())
        .unwrap_or_default()
}

/// Claude sessions scoped strictly to `cwd` or its nearest ancestor that has sessions — no
/// global fallback (see `nearest_project_transcripts`).
pub fn candidates_scoped(cwd: &Path) -> Vec<Candidate> {
    candidates_scoped_in(
        &projects_dir(),
        Agent::CLAUDE,
        cwd,
        claude_replay_engine::seam::home_dir().as_deref(),
    )
}

/// [`candidates_scoped`] over an arbitrary Claude-layout store root, tagging candidates with
/// `agent` — shared with the QoderWork store. `home` bounds the ancestor probe (#69).
pub(crate) fn candidates_scoped_in(
    root: &Path,
    agent: Agent,
    cwd: &Path,
    home: Option<&Path>,
) -> Vec<Candidate> {
    let cwd_slug = slug_for(cwd);
    let mut scoped = nearest_project_transcripts(root, cwd, home);
    scoped.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
    scoped
        .into_iter()
        .map(|(mtime, path)| {
            let proj_slug = path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let project = proj_slug
                .rsplit('-')
                .next()
                .unwrap_or(&proj_slug)
                .to_string();
            Candidate {
                path: path.clone(),
                mtime,
                project,
                snippet: first_user_snippet(&path),
                cwd_affinity: proj_slug == cwd_slug,
                agent,
            }
        })
        .collect()
}

fn first_user_snippet(path: &Path) -> String {
    for line in
        claude_replay_engine::seam::bounded_lines(path, claude_replay_engine::seam::Elision::None)
            .take(80)
    {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) == Some("user") {
            if let Some(s) = v.pointer("/message/content").and_then(|c| c.as_str()) {
                let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                return s
                    .chars()
                    .take(claude_replay_engine::seam::SNIPPET_CHARS)
                    .collect();
            }
        }
    }
    String::new()
}

/// Every MAIN transcript in a Claude-format store, MACHINE-WIDE (#98): the top-level
/// `*.jsonl` of every project directory. Sub-agent transcripts live under
/// `<project>/<stem>/subagents/` — subdirectories, excluded by construction.
pub(crate) fn store_transcripts_in(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(projects) = std::fs::read_dir(root) else {
        return out;
    };
    for p in projects.flatten() {
        if !p.path().is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(p.path()) else {
            continue;
        };
        for f in files.flatten() {
            let path = f.path();
            if path.extension().and_then(|e| e.to_str()) == Some("jsonl") && path.is_file() {
                out.push(path);
            }
        }
    }
    out
}

/// Every SUB-AGENT transcript in a Claude-format store, MACHINE-WIDE, with its lineage:
/// `(path, own id, parent session id)` — the complement of [`store_transcripts_in`]'s
/// exclusion, for the cost roll-up. Sub-agent activity in this store is NOT inside the
/// main transcript (the assumption the adapter default encodes): modern stores file each
/// spawn as `<project>/<sid>/subagents/agent-<id>.jsonl`, so a consumer folding only
/// main transcripts misses everything the sub-agents burned.
///
/// Lineage comes from the PATH alone — the parent is the `<sid>` directory component —
/// so listing a store reads no file contents. (A sub-agent's own spawns land in the same
/// `<sid>/subagents/` dir, so every file's path-derived parent is already the root
/// session.)
pub(crate) fn subagent_transcripts_in(root: &Path) -> Vec<(PathBuf, String, String)> {
    let mut out = Vec::new();
    let Ok(projects) = std::fs::read_dir(root) else {
        return out;
    };
    for p in projects.flatten() {
        subagent_transcripts_of_project(&p.path(), &mut out);
    }
    out
}

/// One project dir's share of [`subagent_transcripts_in`]: each `<sid>/subagents/agent-*.jsonl`
/// below `project`, its parent the `<sid>` directory's name. A store that has to choose which
/// project dirs to walk (the QoderWork family's skips duplicates, #s373) calls this per dir.
pub(crate) fn subagent_transcripts_of_project(
    project: &Path,
    out: &mut Vec<(PathBuf, String, String)>,
) {
    let Ok(sids) = std::fs::read_dir(project) else {
        return;
    };
    for sid in sids.flatten() {
        let dir = sid.path().join("subagents");
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue; // a `<sid>.jsonl` file, or a session dir without spawns
        };
        let parent = sid.file_name().to_string_lossy().into_owned();
        for f in files.flatten() {
            let path = f.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().and_then(|e| e.to_str()) == Some("jsonl")
                && stem.starts_with("agent-")
                && path.is_file()
            {
                out.push((path.clone(), stem.to_string(), parent.clone()));
            }
        }
    }
}

/// The newest Claude transcript for `cwd` **or its nearest ancestor that has one**:
/// the session id (filename stem), path, and mtime — never a session from an
/// unrelated directory. Used by the `agent-jdi` Claude adapter to pick a resume
/// target, so `resume` in a directory with no history fails cleanly rather than
/// grabbing some other project's session.
pub fn latest_for_cwd(cwd: &Path) -> Option<(String, PathBuf, SystemTime)> {
    let mut ts = nearest_project_transcripts(
        &projects_dir(),
        cwd,
        claude_replay_engine::seam::home_dir().as_deref(),
    );
    ts.sort_by_key(|(m, _)| std::cmp::Reverse(*m));
    ts.into_iter().next().map(|(m, p)| {
        let id = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (id, p, m)
    })
}

/// The deterministic transcript path for a Claude `session_id` in `cwd` — the file
/// Claude Code *will* write. May not exist yet (used by `agent-jdi start` to follow
/// a fresh run whose id was pinned via `--session-id`).
pub fn transcript_path(cwd: &Path, id: &str) -> PathBuf {
    projects_dir()
        .join(slug_for(cwd))
        .join(format!("{id}.jsonl"))
}

/// Find a Claude transcript by session id (`<id>.jsonl`) anywhere under the projects
/// dir. This is Claude's half of `discover::resolve_any`'s id lookup (mirroring
/// `codex_discover::resolve`).
pub fn transcript_by_id(id: &str) -> Option<PathBuf> {
    transcript_by_id_in(&projects_dir(), id)
}

/// [`transcript_by_id`] over an arbitrary Claude-layout store root.
pub(crate) fn transcript_by_id_in(root: &Path, id: &str) -> Option<PathBuf> {
    let needle = format!("{id}.jsonl");
    all_transcripts_in(root)
        .into_iter()
        .find(|p| p.file_name().and_then(|n| n.to_str()) == Some(needle.as_str()))
}

/// The Claude tasks store root: `~/.claude/tasks`, or the `CLAUDE_JDI_TASKS_ROOT`
/// override (kept name-compatible with agent-jdi's, which reads the same store).
fn tasks_root() -> PathBuf {
    std::env::var_os("CLAUDE_JDI_TASKS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join(".claude").join("tasks")
        })
}

/// The LIVE on-disk task list for the session transcript at `path` (#15): the session
/// id (== the `.jsonl` stem) names `~/.claude/tasks/<id>/<n>.json`, one file per task,
/// ordered numerically (a string sort gives 18, 19, 2, 20). `None` when the dir is
/// missing or nothing parses — the caller then falls back to the transcript's op-log.
/// This is Claude's half of `discover::session_tasks` (the `TranscriptAdapter::load_tasks`
/// hook); files may be pruned/gc'd, which the op-log merge backfills.
/// What Claude's `session_card` remembers between calls: how far it has already scanned, and
/// what it found. Versioned so a future shape change is a cache miss rather than a misread.
#[derive(serde::Serialize, serde::Deserialize)]
struct Memo {
    v: u8,
    /// Byte offset scanned up to — everything below it has been examined.
    at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_prompt: Option<String>,
    /// Whether `title` came from a `custom-title`. A user's name outranks a generated one, so an
    /// incremental scan must not let a later `ai-title` overwrite it.
    #[serde(default)]
    custom: bool,
}

const MEMO_V: u8 = 1;

/// Claude's half of `TranscriptAdapter::session_card`: the session's name and its most recent
/// prompt.
///
/// Claude Code writes three line types and **rewrites them as the session evolves**:
/// `custom-title` (`customTitle` — what the user named it), `ai-title` (`aiTitle` — what the
/// agent named it) and `last-prompt` (`lastPrompt`). Each is taken from its LAST occurrence, and
/// a user's name beats a generated one.
///
/// **Incremental.** With a memo, only the bytes appended since the last call are scanned; with
/// none — or one that cannot be trusted — the last [`TAIL_BYTES`] are. The three cases:
///
/// | file vs `memo.at` | meaning | work |
/// |---|---|---|
/// | equal | nothing appended | `Unchanged` — one `stat` |
/// | longer | appended | scan the append only |
/// | shorter | compacted, or a different file at this path | cold rescan of the tail |
///
/// The shrink case is a **rebuild, never a trust**: a shorter file invalidates the offset, and an
/// offset into a rewritten file names nothing. (The same rule, and the same reason, as #96's
/// resume.)
pub(crate) fn session_card(path: &Path, memo: Option<&CardMemo>) -> CardOutcome {
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else {
        return CardOutcome::Absent;
    };
    let prev: Option<Memo> = CardMemo::decode(memo).filter(|m: &Memo| m.v == MEMO_V && m.at <= len);

    // Resume where the last scan stopped, or cold-read the tail. #193 §9.3: the memoized
    // catch-up is CAPPED — a session not visited for a long time (or one that appended a
    // single huge line) used to be read whole, pre-reserved; past `TAIL_BYTES` of gap the
    // scan re-windows to the tail instead, exactly the cold read. The card protocol already
    // tolerates a re-derived card, so the only cost is re-reading a window it would have
    // read cold anyway.
    let from = match &prev {
        Some(m) if len.saturating_sub(m.at) <= TAIL_BYTES => m.at,
        _ => len.saturating_sub(TAIL_BYTES),
    };
    if let Some(m) = &prev {
        if from == len {
            // Nothing appended. The memo still has to come back: its offset is the thing that
            // makes the NEXT call cheap too.
            return CardOutcome::Unchanged {
                memo: CardMemo::encode(m).unwrap_or_else(|| CardMemo::new(serde_json::Value::Null)),
            };
        }
    }

    let Some(text) = read_from(path, from, len) else {
        return CardOutcome::Absent;
    };
    // A cold read starts mid-file, so its first line is severed — parsing half a record is how a
    // truncated title reaches the UI. A resumed read starts exactly on a boundary we wrote.
    let skip_severed = prev.is_none() && from > 0;

    let mut title = prev.as_ref().and_then(|m| m.title.clone());
    let mut custom = prev.as_ref().is_some_and(|m| m.custom);
    let mut last_prompt = prev.as_ref().and_then(|m| m.last_prompt.clone());

    for l in text.lines().skip(usize::from(skip_severed)) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else {
            continue;
        };
        let field = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        match v.get("type").and_then(|t| t.as_str()) {
            Some("custom-title") => {
                if let Some(t) = field("customTitle") {
                    title = Some(t);
                    custom = true;
                }
            }
            // A generated title never displaces one the user chose.
            Some("ai-title") => {
                if !custom {
                    title = field("aiTitle").or(title);
                }
            }
            Some("last-prompt") => last_prompt = field("lastPrompt").or(last_prompt),
            _ => {}
        }
    }

    // The person's own name is the title only when a `custom-title` line set it (#s389).
    let name = if custom { title.clone() } else { None };
    let card = SessionCard {
        title,
        last_prompt,
        name,
    };
    let next = CardMemo::encode(&Memo {
        v: MEMO_V,
        at: len,
        title: card.title.clone(),
        last_prompt: card.last_prompt.clone(),
        custom,
    });
    if card.is_empty() {
        // Nothing named yet. Still hand back the memo when we have one, so the next call resumes
        // instead of re-reading this tail — "no title yet" is the normal early state of every
        // session, and it is the one that would otherwise pay full price forever.
        return match next {
            Some(memo) if prev.is_some() => CardOutcome::Unchanged { memo },
            _ => CardOutcome::Absent,
        };
    }
    CardOutcome::Fresh { card, memo: next }
}

/// `[from, to)` of `path` as text, or `None` if it cannot be read.
fn read_from(path: &Path, from: u64, to: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut buf = Vec::with_capacity((to.saturating_sub(from)) as usize);
    f.take(to.saturating_sub(from)).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

pub(crate) fn load_tasks(path: &Path) -> Option<claude_replay_engine::seam::TaskList> {
    load_tasks_in(&tasks_root(), path)
}

/// [`load_tasks`] over an arbitrary tasks-store root — shared with the Qoder store, whose
/// layout (`<root>/<sessionId>/<n>.json`) is identical to Claude's `~/.claude/tasks`.
pub(crate) fn load_tasks_in(
    root: &Path,
    path: &Path,
) -> Option<claude_replay_engine::seam::TaskList> {
    let id = path.file_stem()?.to_str()?;
    let dir = root.join(id);
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("json"))
        .collect();
    entries.sort_by_key(|p| {
        p.file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(u64::MAX)
    });
    let mut items = Vec::new();
    for p in entries {
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if let Some(t) = claude_replay_engine::seam::task_from_json(&v) {
            items.push(t);
        }
    }
    (!items.is_empty()).then_some(claude_replay_engine::seam::TaskList {
        items,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #s653, measured on Claude Code 2.1.330 in a throwaway home: a fork's head names its parent
    /// (`via: fork`, its third line, after `mode` and `atis-latch`), and a one-shot started with a
    /// session's id in `CLAUDE_CODE_SESSION_ID` names that session (`via: subprocess`, its first
    /// line). A resume or a compaction names the session itself, which is no origin; a later
    /// `derived-from` does not change the first; a session with none says nothing.
    #[test]
    fn a_claude_head_names_its_fork_parent_and_its_starter() {
        let dir = std::env::temp_dir().join(format!("cr-derived-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = "aaaaaaaa-0000-4000-8000-000000000653";
        let b = "bbbbbbbb-0000-4000-8000-000000000653";
        let c = "cccccccc-0000-4000-8000-000000000653";
        let user = |sid: &str| {
            format!(
                r#"{{"type":"user","timestamp":"2026-11-22T03:00:00.000Z","sessionId":"{sid}","message":{{"role":"user","content":"hi"}}}}"#
            )
        };
        let derived = |sid: &str, from: &str, via: &str| {
            format!(
                r#"{{"type":"derived-from","v":1,"sessionId":"{sid}","sessions":[{{"type":"claude_code_session","id":"{from}","via":"{via}"}}]}}"#
            )
        };
        let write = |sid: &str, lines: &[String]| {
            let p = dir.join(format!("{sid}.jsonl"));
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            p
        };
        let forked = write(
            b,
            &[
                format!(r#"{{"type":"mode","mode":"normal","sessionId":"{b}"}}"#),
                format!(r#"{{"type":"atis-latch","sessionId":"{b}"}}"#),
                derived(b, a, "fork"),
                user(b),
                derived(b, c, "fork"),
            ],
        );
        assert_eq!(fork_origin(&forked).as_deref(), Some(a));
        assert_eq!(launched_by(&forked), None, "a fork is not a launch");
        let launched = write(
            c,
            &[
                format!(
                    r#"{{"type":"derived-from","v":1,"sessionId":"{c}","sessions":[{{"type":"claude_code_session","id":"{a}","via":"subprocess","started":"{c}"}}]}}"#
                ),
                user(c),
            ],
        );
        assert_eq!(launched_by(&launched).as_deref(), Some(a));
        assert_eq!(fork_origin(&launched), None);
        let resumed = write(
            a,
            &[user(a), derived(a, a, "resume"), derived(a, a, "compact")],
        );
        assert_eq!(
            fork_origin(&resumed),
            None,
            "a resume names the session itself"
        );
        assert_eq!(launched_by(&resumed), None);
        let plain = write("dddddddd-0000-4000-8000-000000000653", &[user("d")]);
        assert_eq!(fork_origin(&plain), None);
        assert_eq!(launched_by(&plain), None);
        // #s718: started from inside a Claude session whose id did not reach it (2.1.331+).
        let e = "eeeeeeee-0000-4000-8000-000000000653";
        let unnamed = write(
            e,
            &[
                format!(
                    r#"{{"type":"derived-from","v":1,"sessionId":"{e}","sessions":[{{"type":"unknown","id":null,"via":"subprocess","started":"{e}"}}]}}"#
                ),
                user(e),
            ],
        );
        assert_eq!(
            launched_by(&unnamed),
            None,
            "an unknown entry names no starter"
        );
        assert_eq!(fork_origin(&unnamed), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s800, the shapes measured 2026-12-01: a fork inherits its parent's derivation list, so
    /// its first `derived-from` (line 8 or 9) may name the parent via `resume` and `compact`
    /// before `fork`, via `compact` before `fork`, or via `fork` alone. The parent is found
    /// wherever the fork entry stands (also first, before a compaction of the fork itself, as a
    /// later record of a measured fork lists it), and none of these is a launch. A later record
    /// is not read: only the head's first.
    #[test]
    fn a_fork_with_inherited_entries_still_names_its_parent() {
        let dir = std::env::temp_dir().join(format!("cr-derived-s800-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = "aaaaaaaa-0000-4000-8000-000000000800";
        let entry = |id: &str, via: &str| {
            format!(r#"{{"type":"claude_code_session","id":"{id}","via":"{via}"}}"#)
        };
        let derived = |sid: &str, entries: &[String]| {
            format!(
                r#"{{"type":"derived-from","v":1,"sessionId":"{sid}","sessions":[{}]}}"#,
                entries.join(",")
            )
        };
        // Lines of bookkeeping ahead of it, as measured (the record on line 8 or 9).
        let head = |sid: &str, n: usize| -> Vec<String> {
            (0..n)
                .map(|i| {
                    format!(r#"{{"type":"mode","mode":"normal","n":{i},"sessionId":"{sid}"}}"#)
                })
                .collect()
        };
        let shapes = [
            (
                "bbbbbbbb-0000-4000-8000-000000000800",
                7,
                vec![(true, "resume"), (true, "compact"), (true, "fork")],
            ),
            (
                "cccccccc-0000-4000-8000-000000000800",
                8,
                vec![(true, "compact"), (true, "fork")],
            ),
            (
                "dddddddd-0000-4000-8000-000000000800",
                7,
                vec![(true, "fork")],
            ),
            // The fork entry first, then a compaction of the fork itself (`false`: its own id).
            (
                "eeeeeeee-0000-4000-8000-000000000800",
                8,
                vec![(true, "fork"), (false, "compact")],
            ),
        ];
        for (sid, n, vias) in shapes {
            let mut lines = head(sid, n);
            let first: Vec<String> = vias
                .iter()
                .map(|&(parent, v)| entry(if parent { p } else { sid }, v))
                .collect();
            lines.push(derived(sid, &first));
            lines.push(format!(
                r#"{{"type":"user","timestamp":"2026-12-01T03:00:00.000Z","sessionId":"{sid}","message":{{"role":"user","content":"hi"}}}}"#
            ));
            let path = dir.join(format!("{sid}.jsonl"));
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            assert_eq!(fork_origin(&path).as_deref(), Some(p), "{vias:?}");
            assert_eq!(launched_by(&path), None, "{vias:?}: a fork is not a launch");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s854: the ORDER of `fork_origin`'s three questions, which is the decision in it.
    ///
    /// A branch OF A FORK inherits its parent's `fork` entry, which names the GRANDparent, and a
    /// branch of a branch inherits a `branch` entry doing the same — so either entry asked before
    /// `forkedFrom` answers the wrong session. The first head here carries both inherited
    /// entries, so BOTH reorderings fail it: `fork` first answers the grandparent, and `branch`
    /// first answers it too, since `derived_from_in` takes the first matching entry.
    ///
    /// The whole shape is PREDICTED from the client's code and the entry lists measured, not
    /// measured as a session — no branch of a fork has been seen — as the fork-of-a-fork case in
    /// `model.rs` is labelled. Each PIECE of it is measured: that a fork's list carries `fork`
    /// naming its own parent, that a branch's carries `branch`, and that a session copied from
    /// either inherits its entries (#s800). What no session shows is the two naming DIFFERENT
    /// sessions: on the one real branch, `fork` and `branch` name the same parent, so nothing
    /// measured exercises the ordering this holds. That is the gap the fixture fills, and the
    /// reason it is labelled rather than presented as a reading.
    #[test]
    fn a_branch_of_a_fork_takes_its_direct_parent_over_an_inherited_entry() {
        let dir = std::env::temp_dir().join(format!("cr-order-s854-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = "aaaaaaaa-0000-4000-8000-000000000860";
        let g = "ffffffff-0000-4000-8000-000000000860";
        let derived = |sid: &str, vias: &[(&str, &str)]| {
            let entries: Vec<String> = vias
                .iter()
                .map(|(id, via)| {
                    format!(r#"{{"type":"claude_code_session","id":"{id}","via":"{via}"}}"#)
                })
                .collect();
            format!(
                r#"{{"type":"derived-from","v":1,"sessionId":"{sid}","sessions":[{}]}}"#,
                entries.join(",")
            )
        };
        let copy = |sid: &str| {
            format!(
                r#"{{"type":"system","sessionId":"{sid}","forkedFrom":{{"sessionId":"{p}","messageUuid":"eeeeeeee-0000-4000-8000-000000000001"}}}}"#
            )
        };
        let write = |sid: &str, lines: Vec<String>| {
            let path = dir.join(format!("{sid}.jsonl"));
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            path
        };

        // A branch of a fork that had itself compacted: the copy names P directly, while the
        // inherited entries name G by both `fork` and `branch`.
        let child = "11111111-0000-4000-8000-000000000860";
        let inherited = &[(g, "compact"), (g, "branch"), (g, "fork"), (p, "branch")];
        let both = write(child, vec![copy(child), derived(child, inherited)]);
        assert_eq!(
            fork_origin(&both).as_deref(),
            Some(p),
            "forkedFrom names the direct parent; either entry asked first answers the grandparent"
        );
        // The same head WITHOUT the copy: the inherited entry answers, which is what proves the
        // entries above are reachable — otherwise a `derived-from` record nobody could read would
        // leave the case green with no contest in it at all.
        let alone = "22222222-0000-4000-8000-000000000860";
        let entries_only = write(alone, vec![derived(alone, inherited)]);
        assert_eq!(
            fork_origin(&entries_only).as_deref(),
            Some(g),
            "with no copy the inherited fork entry answers, so this head's entries are read"
        );

        // A branch of a branch, where only `branch` entries are inherited.
        let grandchild = "33333333-0000-4000-8000-000000000860";
        let branch_chain = write(
            grandchild,
            vec![
                copy(grandchild),
                derived(grandchild, &[(g, "compact"), (g, "branch"), (p, "branch")]),
            ],
        );
        assert_eq!(
            fork_origin(&branch_chain).as_deref(),
            Some(p),
            "each copy is rewritten as it is copied, so forkedFrom names the nearest parent"
        );

        // A copy the client left UNREWRITTEN: its own `sessionId` is still the parent's, so the
        // record's two ids agree while the FILE's name is the branch's. The parent is named
        // perfectly well and must still answer. A CONSTRUCTED shape, as the three above are —
        // no session has shown it, and it is the same one `requestSessionId`'s REVISIT (4) in
        // `model.rs` already names. What was measured is the EFFECT: a symmetric "ignore an id
        // equal to the record's own `sessionId`" guard, which `derived_from_in` rightly has for
        // its own record, turned this answer from the parent into `None` — a family of one — so
        // the #s854 review rejected it. Red if that guard comes back.
        let unrewritten = "44444444-0000-4000-8000-000000000860";
        let kept_id = write(unrewritten, vec![copy(p)]);
        assert_eq!(
            fork_origin(&kept_id).as_deref(),
            Some(p),
            "a copy whose sessionId was not rewritten still names its parent"
        );
        // And the check that IS deliberate here: a marker naming the FILE is a self-edge and
        // names no parent. It had no case anywhere — dropping it left every target green — and
        // the comment over it claims it is the considered one, so it gets the assertion the
        // rejected guard never had.
        let itself = "55555555-0000-4000-8000-000000000860";
        let self_edge = write(
            itself,
            vec![format!(
                r#"{{"type":"system","sessionId":"{itself}","forkedFrom":{{"sessionId":"{itself}","messageUuid":"eeeeeeee-0000-4000-8000-000000000002"}}}}"#
            )],
        );
        assert_eq!(
            fork_origin(&self_edge),
            None,
            "a marker naming the file itself is no edge"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s854, the shape measured on denali with client 2.1.337, one multi-megabyte branch
    /// session (its size is not recorded: it was live, and grew 27% in the hour the measurement
    /// was checked in, so any figure here would read as stale fact. The byte OFFSET below cannot
    /// move, a transcript being append-only, which is why it is the number kept):
    /// a `/branch` opens with copies of its parent's records — 17 of them, each keeping
    /// the parent's record whole with the `sessionId` rewritten and one key added, `forkedFrom:
    /// {sessionId, messageUuid}`, on types `system`, `user` and `attachment`. `sessionId` had
    /// exactly one distinct value over all 17 (the parent), `messageUuid` seventeen (the message
    /// each copy came from).
    ///
    /// The copies are large, so all FIVE of that session's `derived-from` records sit far past
    /// the 64 KB head, the earliest at byte 414,060 — the derived-from path cannot answer for
    /// such a session at all, and `forkedFrom` on the small first copy is the only name of the
    /// parent inside the head. 11 of the 17 carriers end inside it; the 12th is a 32 KB line
    /// crossing the boundary, so a reader must take the first PARSABLE carrier rather than
    /// assume the Nth parses.
    ///
    /// Red before the change: `fork_origin` asked only for an entry via `fork`, and the first
    /// `derived-from` record's list was measured as `[compact P, branch P]` — a `fork` entry
    /// appears only on the later records — so it answered `None` whether or not the record was in
    /// reach.
    #[test]
    fn a_branch_names_its_parent_through_forked_from() {
        let dir = std::env::temp_dir().join(format!("cr-branch-s854-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = "aaaaaaaa-0000-4000-8000-000000000854";
        // The four head records measured ahead of the copies.
        let bookkeeping = |sid: &str| -> Vec<String> {
            [
                "history-suppression",
                "session-owner",
                "api-request-route",
                "api-request-route",
            ]
            .iter()
            .map(|t| format!(r#"{{"type":"{t}","sessionId":"{sid}"}}"#))
            .collect()
        };
        // A copy: the parent's record whole, its id rewritten, plus `forkedFrom`. `fill` is what
        // makes a line long, as the real copies are.
        let copy = |sid: &str, kind: &str, fill: usize| {
            format!(
                r#"{{"type":"{kind}","sessionId":"{sid}","forkedFrom":{{"sessionId":"{p}","messageUuid":"eeeeeeee-0000-4000-8000-000000000001"}},"pad":"{}"}}"#,
                "x".repeat(fill)
            )
        };
        let derived = |sid: &str, vias: &[(&str, &str)]| {
            let entries: Vec<String> = vias
                .iter()
                .map(|(id, via)| {
                    format!(r#"{{"type":"claude_code_session","id":"{id}","via":"{via}"}}"#)
                })
                .collect();
            format!(
                r#"{{"type":"derived-from","v":1,"sessionId":"{sid}","sessions":[{}]}}"#,
                entries.join(",")
            )
        };
        let user = |sid: &str, text: &str| {
            format!(
                r#"{{"type":"user","timestamp":"2026-12-05T09:00:00.000Z","sessionId":"{sid}","message":{{"role":"user","content":"{text}"}}}}"#
            )
        };
        let write = |sid: &str, lines: Vec<String>| {
            let path = dir.join(format!("{sid}.jsonl"));
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            path
        };

        // The measured session: a small first copy inside the head, huge copies after it, and the
        // first `derived-from` pushed past 64 KB — where it also holds no `fork` entry.
        let big = "bbbbbbbb-0000-4000-8000-000000000854";
        let mut lines = bookkeeping(big);
        lines.push(copy(big, "system", 100));
        lines.push(copy(big, "attachment", 40_000));
        lines.push(copy(big, "attachment", 30_000));
        lines.push(derived(big, &[(p, "compact"), (p, "branch")]));
        lines.push(user(big, "hi"));
        let measured = write(big, lines);
        assert!(
            std::fs::metadata(&measured).unwrap().len() > 64 * 1024,
            "the fixture must push its derived-from past the head, or it proves nothing"
        );
        assert_eq!(
            fork_origin(&measured).as_deref(),
            Some(p),
            "the parent is named by forkedFrom on the first copy"
        );
        assert_eq!(
            launched_by(&measured),
            None,
            "a branch is a copy, not a launch"
        );

        // A branch whose FIRST carrier is itself past the head: nothing inside names the parent,
        // and the honest answer is None rather than a guess.
        let out = "cccccccc-0000-4000-8000-000000000854";
        let mut lines = bookkeeping(out);
        lines.push(copy(out, "system", 70 * 1024));
        lines.push(derived(out, &[(p, "compact"), (p, "branch")]));
        let unreachable = write(out, lines);
        assert_eq!(
            fork_origin(&unreachable),
            None,
            "a carrier whose line crosses the head does not parse, so nothing names the parent"
        );

        // A branch with NO copies, so its `derived-from` is inside the head (after this
        // fixture's four bookkeeping records, as on a real session it follows `mode` and
        // `atis-latch`): the `branch` entry answers, where `fork` alone would not. Not "a small
        // branch": the copies come FIRST on a real one, so a head holding that record holds
        // `forkedFrom` carriers too and question 1 has already answered. This shape is what
        // reaches question 3 — a client that writes the entry and no copy marker, or one whose
        // head holds the record and no PARSABLE carrier — and nothing has shown either.
        let small = "dddddddd-0000-4000-8000-000000000854";
        let mut lines = bookkeeping(small);
        lines.push(derived(small, &[(p, "compact"), (p, "branch")]));
        lines.push(user(small, "hi"));
        let in_head = write(small, lines);
        assert_eq!(
            fork_origin(&in_head).as_deref(),
            Some(p),
            "an entry via branch names the parent too"
        );

        // Text that merely MENTIONS the key, and the key nested rather than top-level. The first
        // is how 8 transcripts on hong-devserver read as branches on a byte grep, this task's own
        // description among them.
        let said = "eeeeeeee-0000-4000-8000-000000000854";
        let mentions = write(
            said,
            vec![
                user(
                    said,
                    "the record carries forkedFrom, an object of two strings",
                ),
                format!(
                    r#"{{"type":"user","sessionId":"{said}","message":{{"role":"user","forkedFrom":{{"sessionId":"{p}"}}}}}}"#
                ),
            ],
        );
        assert_eq!(
            fork_origin(&mentions),
            None,
            "a mention in text, and the key nested, name no parent"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #s294: a transcript that ENDS by moving its conversation to another session names it and
    /// when; bookkeeping after the move does not change that; a conversation record after it
    /// means the old session was taken up again; and a record with no id or time names nothing.
    #[test]
    fn a_transcript_ending_in_continued_in_names_the_session_it_moved_to() {
        let dir = std::env::temp_dir().join(format!("cr-continued-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = "aaaaaaaa-0000-4000-8000-000000000294";
        let b = "bbbbbbbb-0000-4000-8000-000000000294";
        let user = format!(
            r#"{{"type":"user","timestamp":"2026-10-27T09:00:00.000Z","sessionId":"{a}","message":{{"role":"user","content":"hi"}}}}"#
        );
        let moved = format!(
            r#"{{"type":"continued-in","timestamp":"2026-10-28T02:14:53.223Z","sessionId":"{a}","continuedInSessionId":"{b}"}}"#
        );
        let cost = format!(r#"{{"type":"cost-state","sessionId":"{a}"}}"#);
        let write = |name: &str, lines: &[&str]| {
            let p = dir.join(name);
            std::fs::write(&p, lines.join("\n") + "\n").unwrap();
            p
        };
        let want = Some(claude_replay_engine::seam::Continuation {
            session: b.to_string(),
            at: 1_793_153_693,
        });
        assert_eq!(continued_in(&write("ends.jsonl", &[&user, &moved])), want);
        assert_eq!(
            continued_in(&write(
                "book.jsonl",
                &[&user, &moved, &cost, "{\"type\":\"cos"]
            )),
            want,
            "bookkeeping and a line being written may follow the move"
        );
        // The move's own queue: enqueues a few ms after it, the new session opening with them.
        let enqueue = |n: u32| {
            format!(
                r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"2026-10-28T02:14:53.26{n}Z","sessionId":"{a}","content":"q{n}"}}"#
            )
        };
        let queued: Vec<String> = (0..5).map(enqueue).collect();
        let mut lines: Vec<&str> = vec![&user, &moved];
        lines.extend(queued.iter().map(String::as_str));
        assert_eq!(
            continued_in(&write("queued.jsonl", &lines)),
            want,
            "the move's own enqueues do not take the session back"
        );
        assert_eq!(
            continued_in(&write("again.jsonl", &[&moved, &user])),
            None,
            "a conversation record after the move: the old session was taken up again"
        );
        assert_eq!(continued_in(&write("plain.jsonl", &[&user, &cost])), None);
        let no_id = format!(
            r#"{{"type":"continued-in","timestamp":"2026-10-28T02:14:53.223Z","sessionId":"{a}"}}"#
        );
        assert_eq!(continued_in(&write("noid.jsonl", &[&user, &no_id])), None);
        let no_ts =
            format!(r#"{{"type":"continued-in","sessionId":"{a}","continuedInSessionId":"{b}"}}"#);
        assert_eq!(continued_in(&write("nots.jsonl", &[&user, &no_ts])), None);
        assert_eq!(continued_in(&dir.join("absent.jsonl")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #283: a session's scratch is its PROJECT's directory under Claude Code's per-user root,
    /// `/tmp/claude-<uid>/<project slug>` — the uid being the transcript's owner, never a constant
    /// (the owner's is 502 because that is the account's uid). Nothing for a transcript that is not
    /// there to own anything.
    #[cfg(unix)]
    #[test]
    fn a_session_s_scratch_is_its_project_s_under_the_owner_s_root() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("cr-scratch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("-Users-dev-repo");
        std::fs::create_dir_all(&project).unwrap();
        let transcript = project.join("f4d4b2d3-c2c0-4e5e-917d-4617babf9cb4.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        let uid = std::fs::metadata(&transcript).unwrap().uid();
        if std::env::var_os("CLAUDE_SCRATCH_ROOT").is_none() {
            // The root is the owner's, by uid; which project folder under it counts is
            // `project_scratch`'s (#s931), held by the case below.
            assert_eq!(
                scratch_root(uid),
                PathBuf::from(format!("/tmp/claude-{uid}"))
            );
        }
        assert!(scratch_dirs(&project.join("absent.jsonl")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s931: the per-user root sits in a temp folder every account may write, so its project
    /// folder counts only when the transcript's owner alone could have made it what it is: the
    /// root and the project's folder each a real directory, owned by that uid, writable by no
    /// group and no one else. Claude Code makes both with mode 700. A link in either place, a
    /// folder another account could write, one owned by another uid (here: asked for a uid that is
    /// not the owner's) and one not there yet explain nothing.
    #[cfg(unix)]
    #[test]
    fn a_project_s_scratch_counts_only_when_its_owner_alone_could_have_made_it() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let base = std::env::temp_dir().join(format!("cr-scratch-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let private = |p: &Path, mode: u32| {
            std::fs::create_dir_all(p).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let slug = std::ffi::OsStr::new("-Users-dev-repo");
        let root = base.join("claude-1");
        private(&root, 0o700);
        private(&root.join(slug), 0o700);
        let uid = std::fs::metadata(&root).unwrap().uid();
        assert_eq!(
            project_scratch(&root, slug, uid),
            Some(root.join(slug)),
            "the folders Claude Code makes, the owner's with mode 700"
        );
        assert_eq!(
            project_scratch(&root, slug, uid.wrapping_add(1)),
            None,
            "a root another account owns"
        );
        assert_eq!(
            project_scratch(&root, std::ffi::OsStr::new("-absent"), uid),
            None,
            "a project folder not made yet"
        );
        // Writable by its group or by anyone: another account could swap what is inside.
        for (at, mode) in [("root", 0o770), ("root", 0o703), ("project", 0o720)] {
            let r = base.join(format!("claude-{at}-{mode:o}"));
            private(&r, if at == "root" { mode } else { 0o700 });
            private(&r.join(slug), if at == "project" { mode } else { 0o700 });
            assert_eq!(
                project_scratch(&r, slug, uid),
                None,
                "the {at} folder with mode {mode:o}"
            );
        }
        // A link in place of the root, or of the project's folder, to a folder that would pass.
        let linked_root = base.join("claude-link");
        std::os::unix::fs::symlink(&root, &linked_root).unwrap();
        assert_eq!(
            project_scratch(&linked_root, slug, uid),
            None,
            "a linked root"
        );
        let r = base.join("claude-2");
        private(&r, 0o700);
        std::os::unix::fs::symlink(root.join(slug), r.join(slug)).unwrap();
        assert_eq!(
            project_scratch(&r, slug, uid),
            None,
            "a linked project folder"
        );
        // And through `scratch_dirs`, under the root this run points it at.
        if std::env::var_os("CLAUDE_SCRATCH_ROOT").is_none() {
            let store = base.join("store").join(slug);
            std::fs::create_dir_all(&store).unwrap();
            let transcript = store.join("f4d4b2d3-c2c0-4e5e-917d-4617babf9cb4.jsonl");
            std::fs::write(&transcript, "{}\n").unwrap();
            let want = scratch_root(uid).join(slug);
            assert_eq!(
                scratch_dirs(&transcript).contains(&want),
                project_scratch(&scratch_root(uid), slug, uid).is_some(),
                "scratch_dirs lists the project folder exactly when it passes"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1269: what a session's background work writes to. Its commands' output files under its own
    /// `tasks/`, never a link (a helper's transcript is listed as one, below) nor another session's;
    /// its helpers' transcripts, a workflow's members among them, and not the files beside them.
    /// Nothing where there is no such folder, or where another account could have made it.
    #[cfg(unix)]
    #[test]
    fn a_session_s_background_work_is_its_own_outputs_and_helpers() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let base = std::env::temp_dir().join(format!("cr-background-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let slug = "-Users-dev-repo";
        let sid = "f4d4b2d3-c2c0-4e5e-917d-4617babf9cb4";
        let project = base.join("store").join(slug);
        let transcript = project.join(format!("{sid}.jsonl"));
        let put = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "{}\n").unwrap();
        };
        put(&transcript);
        let uid = std::fs::metadata(&transcript).unwrap().uid();
        let root = base.join("claude-1");
        assert!(
            task_outputs(&root, uid, &transcript).is_empty(),
            "no folder"
        );
        assert!(super::super::model::helper_transcripts(&transcript).is_empty());

        let helpers = project.join(sid).join("subagents");
        let flat = helpers.join("agent-a1.jsonl");
        let member = helpers.join("workflows/wf_1/agent-b1.jsonl");
        put(&flat);
        put(&member);
        put(&helpers.join("agent-a1.meta.json"));
        put(&helpers.join("workflows/wf_1/journal.jsonl"));
        let mut found = super::super::model::helper_transcripts(&transcript);
        found.sort();
        assert_eq!(found, [flat.clone(), member]);

        let tasks = root.join(slug).join(sid).join("tasks");
        put(&tasks.join("b1.output"));
        put(&tasks.join("notes.txt"));
        put(&root.join(slug).join("another-session/tasks/b9.output"));
        std::os::unix::fs::symlink(&flat, tasks.join("a1.output")).unwrap();
        let mode = |p: &Path, mode: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        mode(&root, 0o700);
        mode(&root.join(slug), 0o700);
        assert_eq!(
            task_outputs(&root, uid, &transcript),
            [tasks.join("b1.output")]
        );
        mode(&root, 0o777);
        assert!(
            task_outputs(&root, uid, &transcript).is_empty(),
            "a root anyone may write in is not the session's"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #324: the directory Claude Code saves a session's pasted images in, `<claude home>/uploads/
    /// <session id>/`, is that session's — for a root transcript and for its sub-agents alike — and
    /// only that session's: another session's uploads are not.
    #[test]
    fn a_session_s_uploads_are_its_scratch() {
        let root = std::env::temp_dir().join(format!("cr-uploads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join(".claude");
        let project = home.join("projects").join("-Users-dev-repo");
        let sid = "1e813d86-0000-4000-8000-000000000324";
        let transcript = project.join(format!("{sid}.jsonl"));
        let child = project.join(sid).join("subagents").join("agent-a1.jsonl");
        std::fs::create_dir_all(child.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        std::fs::write(&child, "{}\n").unwrap();
        let uploads = home.join("uploads").join(sid);
        assert!(
            scratch_dirs(&transcript).contains(&uploads),
            "{:?}",
            scratch_dirs(&transcript)
        );
        assert!(
            scratch_dirs(&child).contains(&uploads),
            "a sub-agent has its root session's uploads: {:?}",
            scratch_dirs(&child)
        );
        let other = home
            .join("uploads")
            .join("1e813d86-0000-4000-8000-000000000999");
        assert!(
            !scratch_dirs(&transcript).contains(&other),
            "another session's uploads are not this one's"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #373: a working directory inside a session's scratch names that session — the shape of
    /// knack's worktrees (13 on the owner's machine, `…/<project slug>/<session id>/scratchpad/
    /// wt-240`) under `/tmp` and macOS's `/private/tmp`, and a job's tmp only when its `state.json`
    /// names a session with that prefix. Anything else is nobody's scratch.
    #[test]
    fn a_cwd_inside_a_session_scratch_names_that_session() {
        let sid = "96b453d7-0d7b-4e63-af27-4f7e0ef030eb";
        for cwd in [
            format!("/private/tmp/claude-502/-Users-hong-code-knack/{sid}/scratchpad/wt-240"),
            format!("/tmp/claude-502/-Users-hong-code-knack/{sid}/scratchpad/wt-ci"),
            format!("/tmp/claude-1000/-home-dev-knack/{sid}"),
        ] {
            assert_eq!(
                scratch_owner(Path::new(&cwd)).as_deref(),
                Some(sid),
                "{cwd}"
            );
        }
        for cwd in [
            // Not a session id in the id's place.
            "/private/tmp/claude-502/-Users-hong-code-knack/scratchpad/wt-240".to_string(),
            "/private/tmp/claude-502/-Users-hong-code-knack/96b453d7/scratchpad".to_string(),
            // Not Claude Code's scratch root.
            format!("/private/tmp/other-502/-Users-hong-code-knack/{sid}/scratchpad"),
            format!("/tmp/claude-x/-slug/{sid}"),
            // An id somewhere else entirely.
            format!("/Users/hong/code/{sid}/wt-240"),
            "/Users/hong/code/knack".to_string(),
        ] {
            assert_eq!(scratch_owner(Path::new(&cwd)), None, "{cwd}");
        }

        // A background job's tmp: owned by the session its state.json names, and by nothing
        // without one or when it names a session of another prefix.
        //
        // The fake home's ANCESTRY is part of what is under test — the first `jobs` component
        // decides, and a session's scratch above it answers before that — so it is built under a
        // fixed base no rule claims, not under `temp_dir()`. That is the checkout's `target/`
        // (.cargo/config.toml), and a checkout in a background job's tmp or in a session's
        // scratchpad, where agents keep their worktrees, handed the fake job's cwd to the real
        // owner (#s3).
        let root = Path::new("/tmp").join(format!("cr-scratch-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(scratch_owner(&root), None, "the fixture's base is nobody's");
        let job = root.join(".claude").join("jobs").join("b0bb9596");
        std::fs::create_dir_all(job.join("tmp").join("wt-1")).unwrap();
        let cwd = job.join("tmp").join("wt-1");
        assert_eq!(scratch_owner(&cwd), None, "no state.json, no owner");
        std::fs::write(
            job.join("state.json"),
            r#"{"sessionId":"aaaaaaaa-0000-4000-8000-000000000000"}"#,
        )
        .unwrap();
        assert_eq!(
            scratch_owner(&cwd),
            None,
            "a state.json naming another prefix is not this job's"
        );
        let owner = "b0bb9596-4060-4a9b-9834-a2bc736d2f6c";
        std::fs::write(
            job.join("state.json"),
            format!("{{\"sessionId\":\"{owner}\"}}"),
        )
        .unwrap();
        assert_eq!(scratch_owner(&cwd).as_deref(), Some(owner));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #s76: Claude Code 2.1.296 keeps a pending call out of the transcript while it waits, and
    /// says so in `<claude home>/sessions/<pid>.json` instead. Each `waitingFor` it was seen
    /// writing maps to its wait; a permission prompt in plan mode is the plan's approval; the
    /// file is found by the session it names, and of two naming it the one updated last speaks.
    #[test]
    fn the_client_s_own_status_file_says_what_a_session_waits_on() {
        let root = std::env::temp_dir().join(format!("cr-clientwait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join(".claude");
        let project = home.join("projects").join("-Users-dev-repo");
        let sessions = home.join("sessions");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&sessions).unwrap();
        let sid = "c1d148c9-8751-465a-a008-967370624851";
        let transcript = project.join(format!("{sid}.jsonl"));
        let mode = |m: &str| {
            format!("{{\"type\":\"permission-mode\",\"permissionMode\":\"{m}\",\"sessionId\":\"{sid}\"}}\n")
        };
        std::fs::write(&transcript, mode("default")).unwrap();
        let status = |pid: u32, session: &str, at: u64, status: &str, waiting: Option<&str>| {
            let waiting = waiting.map_or(String::new(), |w| format!(",\"waitingFor\":\"{w}\""));
            std::fs::write(
                sessions.join(format!("{pid}.json")),
                format!("{{\"pid\":{pid},\"sessionId\":\"{session}\",\"status\":\"{status}\",\"updatedAt\":{at}{waiting}}}"),
            )
            .unwrap();
        };

        assert_eq!(
            client_wait(&transcript),
            None,
            "no status file: nothing said"
        );
        status(101, sid, 10, "busy", None);
        assert_eq!(client_wait(&transcript), None, "busy is not a wait");
        status(101, sid, 11, "waiting", Some("input needed"));
        assert_eq!(client_wait(&transcript), Some(ClientWait::Question));
        status(101, sid, 12, "waiting", Some("permission prompt"));
        assert_eq!(client_wait(&transcript), Some(ClientWait::Permission));
        std::fs::write(&transcript, mode("plan")).unwrap();
        assert_eq!(
            client_wait(&transcript),
            Some(ClientWait::PlanApproval),
            "a permission prompt in plan mode is the plan's approval"
        );
        status(101, sid, 13, "waiting", Some("something new"));
        assert_eq!(
            client_wait(&transcript),
            None,
            "an unknown wait claims nothing"
        );

        // Another session's file says nothing about this one…
        std::fs::remove_file(sessions.join("101.json")).unwrap();
        status(
            202,
            "00000000-0000-4000-8000-000000000000",
            99,
            "waiting",
            Some("input needed"),
        );
        assert_eq!(client_wait(&transcript), None);
        // …and of two naming this session (a crashed process's, then the resumed one's), the
        // newer speaks.
        status(303, sid, 20, "waiting", Some("input needed"));
        status(404, sid, 30, "idle", None);
        assert_eq!(
            client_wait(&transcript),
            None,
            "the resumed process is idle"
        );
        status(404, sid, 31, "waiting", Some("input needed"));
        assert_eq!(client_wait(&transcript), Some(ClientWait::Question));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// #291: a background session's own workspace, `<claude home>/jobs/<sid[..8]>/tmp`, is its
    /// scratch too — but only when the job's `state.json` NAMES that session, because the directory
    /// is keyed by a prefix. A sub-agent gets its ROOT session's, which is where its parent works.
    #[test]
    fn a_background_session_s_job_tmp_is_its_scratch_when_the_job_names_it() {
        let root = std::env::temp_dir().join(format!("cr-jobtmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join(".claude");
        let project = home.join("projects").join("-Users-dev-repo");
        std::fs::create_dir_all(&project).unwrap();
        let sid = "b0bb9596-4060-4a9b-9834-a2bc736d2f6c";
        let transcript = project.join(format!("{sid}.jsonl"));
        std::fs::write(&transcript, "{}\n").unwrap();
        let job = home.join("jobs").join("b0bb9596");
        let tmp = job.join("tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        let has_tmp = |t: &Path| scratch_dirs(t).contains(&tmp);

        // No job directory at all — nothing but the project scratch.
        assert!(!has_tmp(&transcript), "no state.json, no claim");

        // A job whose state names ANOTHER session that shares the prefix: still nothing.
        let other = "b0bb9596-0000-4000-8000-000000000000";
        std::fs::write(
            job.join("state.json"),
            format!("{{\"sessionId\":\"{other}\",\"resumeSessionId\":\"{other}\"}}"),
        )
        .unwrap();
        assert!(
            !has_tmp(&transcript),
            "eight characters are a prefix, not an identity: a job that names another session \
             keeps its own scratch"
        );

        // The job names this session.
        std::fs::write(
            job.join("state.json"),
            format!(
                "{{\"sessionId\":\"{sid}\",\"resumeSessionId\":\"{sid}\",\"backend\":\"daemon\"}}"
            ),
        )
        .unwrap();
        assert!(
            has_tmp(&transcript),
            "…and this one is its own: {:?}",
            scratch_dirs(&transcript)
        );

        // Named as the RESUMED session alone (a session resumed into an older job entry).
        std::fs::write(
            job.join("state.json"),
            format!("{{\"sessionId\":\"{other}\",\"resumeSessionId\":\"{sid}\"}}"),
        )
        .unwrap();
        assert!(
            has_tmp(&transcript),
            "a resumed session keeps the entry it was created with"
        );

        // A sub-agent of that session: its parent's job tmp, since that is where the work is.
        std::fs::write(
            job.join("state.json"),
            format!("{{\"sessionId\":\"{sid}\",\"resumeSessionId\":\"{sid}\"}}"),
        )
        .unwrap();
        let subs = project.join(sid).join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        let child = subs.join("agent-4f2b1c.jsonl");
        std::fs::write(&child, "{}\n").unwrap();
        assert!(
            has_tmp(&child),
            "a spawn reads and writes its root's workspace"
        );

        // A transcript outside any `projects/` store understands nothing, and says so.
        let stray = root.join("loose.jsonl");
        std::fs::write(&stray, "{}\n").unwrap();
        assert!(!has_tmp(&stray));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sub-agent listing is the complement of the main listing: `agent-*.jsonl` under
    /// `<project>/<sid>/subagents/`, parented to `<sid>` by path alone — main transcripts
    /// and stray files contribute nothing.
    #[test]
    fn subagent_listing_pairs_each_spawn_with_its_session() {
        let root = std::env::temp_dir().join(format!("cr-subs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sid = "f4d4b2d3-c2c0-4e5e-917d-4617babf9cb4";
        let subs = root.join("-Users-dev-repo").join(sid).join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        std::fs::write(
            root.join("-Users-dev-repo").join(format!("{sid}.jsonl")),
            "{}\n",
        )
        .unwrap();
        std::fs::write(subs.join("agent-aExplore-1234.jsonl"), "{}\n").unwrap();
        std::fs::write(subs.join("notes.txt"), "not a transcript").unwrap();

        let got = subagent_transcripts_in(&root);
        assert_eq!(got.len(), 1, "only the agent-*.jsonl: {got:?}");
        let (path, own, parent) = &got[0];
        assert!(path.ends_with("subagents/agent-aExplore-1234.jsonl"));
        assert_eq!(own, "agent-aExplore-1234");
        assert_eq!(parent, sid, "the parent is the <sid> path component");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn slug_matches_claude_code_convention() {
        let p = Path::new("/Users/dev/projects/claude-toolbox");
        assert_eq!(slug_for(p), "-Users-dev-projects-claude-toolbox");
    }

    /// #69: a store dir recorded AT the home directory (QoderWork writes some
    /// sessions' project cwd as `$HOME`, growing a `-Users-<name>` dir) must never
    /// match — the ancestor probe stops strictly below home, so a cwd inside home
    /// with no session history of its own finds NOTHING rather than home's sessions.
    #[test]
    fn sessions_recorded_at_home_never_match_a_subdir_cwd() {
        let root = std::env::temp_dir().join(format!("cr-home-scope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = Path::new("/Users/dev");
        let cwd = home.join("w").join("repo");
        let line = r#"{"sessionId":"h1","type":"user","message":{"role":"user","content":"hi"}}"#;
        // The misbehaving store: ONLY a project dir for home itself (and one for `/`, #62).
        for slug in [slug_for(home), "-".to_string()] {
            std::fs::create_dir_all(root.join(&slug)).unwrap();
            std::fs::write(root.join(&slug).join("h1.jsonl"), format!("{line}\n")).unwrap();
        }
        assert!(
            candidates_scoped_in(&root, Agent::QODERWORK, &cwd, Some(home)).is_empty(),
            "home-recorded sessions leaked into a subdir cwd"
        );
        // Sanity: the same store WITH a real project dir for the cwd still discovers it.
        std::fs::create_dir_all(root.join(slug_for(&cwd))).unwrap();
        std::fs::write(
            root.join(slug_for(&cwd)).join("h2.jsonl"),
            format!("{line}\n"),
        )
        .unwrap();
        let cands = candidates_scoped_in(&root, Agent::QODERWORK, &cwd, Some(home));
        assert_eq!(cands.len(), 1);
        assert!(cands[0].cwd_affinity);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A picker title must not stop short of a wide terminal. The snippet cap is a MEMORY bound,
    /// not a display width — it used to be 72 chars, which with the picker's ~35 fixed columns
    /// made every title end around column 107 however wide the window was. The picker fits each
    /// row to the terminal itself, so discovery's job is only to keep enough for it to fit.
    #[test]
    fn a_long_first_prompt_survives_past_one_terminal_row() {
        let root = std::env::temp_dir().join(format!("cr-snippet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = Path::new("/Users/dev");
        let cwd = home.join("w").join("repo");
        // 400 characters of prompt — longer than any single row, shorter than the cap.
        let prompt: String = std::iter::repeat_n("word ", 80).collect::<String>();
        let prompt = prompt.trim();
        let dir = root.join(slug_for(&cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("s1.jsonl"),
            format!(
                "{{\"sessionId\":\"s1\",\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{prompt}\"}}}}\n"
            ),
        )
        .unwrap();

        let cands = candidates_scoped_in(&root, Agent::CLAUDE, &cwd, Some(home));
        assert_eq!(cands.len(), 1);
        assert_eq!(
            cands[0].snippet.chars().count(),
            prompt.chars().count(),
            "a prompt under the cap must survive whole — a 200-column terminal has room for it"
        );
        assert!(
            cands[0].snippet.chars().count() > 72,
            "the old cap would have stopped here"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `session_card` with no memo, unwrapped to the card — the shape the pre-memo tests wrote
    /// against, kept so they keep asserting the same behaviour.
    fn cold(p: &Path) -> Option<SessionCard> {
        match session_card(p, None) {
            CardOutcome::Fresh { card, .. } => Some(card),
            _ => None,
        }
    }

    fn card_tmp(name: &str, body: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cr-card-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.jsonl");
        std::fs::write(&p, body).unwrap();
        p
    }

    /// The three line types, and the two rules that decide between them: a title the USER set
    /// beats one the agent generated, and the LAST occurrence of each wins — Claude Code rewrites
    /// all three as the session evolves, so an earlier one is simply stale.
    #[test]
    fn session_card_prefers_the_users_title_and_the_latest_of_each() {
        let p = card_tmp(
            "prec",
            concat!(
                r#"{"type":"ai-title","aiTitle":"first guess"}"#,
                "\n",
                r#"{"type":"last-prompt","lastPrompt":"an early ask"}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"My Name"}"#,
                "\n",
                r#"{"type":"ai-title","aiTitle":"second guess"}"#,
                "\n",
                r#"{"type":"last-prompt","lastPrompt":"the latest ask"}"#,
                "\n",
            ),
        );
        let c = cold(&p).expect("named");
        assert_eq!(c.title.as_deref(), Some("My Name"), "the user's name wins");
        assert_eq!(
            c.last_prompt.as_deref(),
            Some("the latest ask"),
            "latest wins"
        );
        assert_eq!(c.label(), Some("My Name"));
        // #s389: the person's own name, and the only name a tool may send off the computer.
        assert_eq!(c.name.as_deref(), Some("My Name"), "the person named it");
    }

    /// With no user title, the agent's is the name — and it is still the LAST one.
    #[test]
    fn session_card_falls_back_to_the_agents_title() {
        let p = card_tmp(
            "ai",
            concat!(
                r#"{"type":"ai-title","aiTitle":"early"}"#,
                "\n",
                r#"{"type":"ai-title","aiTitle":"current"}"#,
                "\n",
            ),
        );
        let c = cold(&p).unwrap();
        assert_eq!(c.title.as_deref(), Some("current"));
        assert_eq!(
            c.name, None,
            "a generated title is not the person's name (#s389)"
        );
    }

    /// #s389: the person's name holds across a resumed read (the memo keeps whose the title is),
    /// and a later generated title displaces neither it nor the title.
    #[test]
    fn session_card_keeps_the_persons_name_across_a_resumed_read() {
        let first = concat!(
            r#"{"type":"ai-title","aiTitle":"a guess"}"#,
            "\n",
            r#"{"type":"custom-title","customTitle":"Release notes"}"#,
            "\n",
        );
        let p = card_tmp("resume-name", first);
        let (card, memo) = match session_card(&p, None) {
            CardOutcome::Fresh { card, memo } => (card, memo.expect("a memo")),
            other => panic!("{other:?}"),
        };
        assert_eq!(card.name.as_deref(), Some("Release notes"));
        std::fs::write(
            &p,
            format!(
                "{first}{}\n",
                r#"{"type":"ai-title","aiTitle":"a later guess"}"#
            ),
        )
        .unwrap();
        let CardOutcome::Fresh { card, .. } = session_card(&p, Some(&memo)) else {
            panic!("grown: a fresh card")
        };
        assert_eq!(card.title.as_deref(), Some("Release notes"));
        assert_eq!(card.name.as_deref(), Some("Release notes"));
    }

    /// A session with only a prompt has no name, and `label` degrades to it — which is what a
    /// consumer with room for one line shows.
    #[test]
    fn session_card_degrades_to_the_last_prompt() {
        let p = card_tmp(
            "lastonly",
            "{\"type\":\"last-prompt\",\"lastPrompt\":\"do the thing\"}\n",
        );
        let c = cold(&p).unwrap();
        assert_eq!(c.title, None);
        assert_eq!(c.label(), Some("do the thing"));
    }

    /// Nothing to say ⇒ `None`, not an empty card: a card with neither field is indistinguishable
    /// from no card, and a consumer must not have to check both.
    #[test]
    fn session_card_is_none_when_nothing_is_named() {
        let p = card_tmp(
            "plain",
            "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
        );
        assert!(cold(&p).is_none());
        assert!(cold(Path::new("/nope/missing.jsonl")).is_none());
    }

    /// Blank values are not names. An agent that writes `""` must not blank out the row.
    #[test]
    fn session_card_ignores_empty_values() {
        let p = card_tmp(
            "blank",
            concat!(
                r#"{"type":"custom-title","customTitle":"Real"}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"   "}"#,
                "\n",
            ),
        );
        assert_eq!(cold(&p).unwrap().title.as_deref(), Some("Real"));
    }

    /// **The tail is bounded, and its first line is severed.** A transcript larger than the
    /// window is read from the end, so the first line in view is half a record — parsing it is
    /// how a truncated title reaches the UI. The title must come from the tail regardless.
    #[test]
    fn session_card_reads_a_bounded_tail_and_skips_the_severed_line() {
        let filler = format!("{{\"type\":\"user\",\"pad\":\"{}\"}}\n", "x".repeat(4096));
        let mut body = String::new();
        while body.len() < (TAIL_BYTES as usize) + 64 * 1024 {
            body.push_str(&filler);
        }
        // A title BELOW the window must not be found; one inside it must.
        let mut early = String::from("{\"type\":\"custom-title\",\"customTitle\":\"too old\"}\n");
        early.push_str(&body);
        early.push_str("{\"type\":\"ai-title\",\"aiTitle\":\"in the tail\"}\n");
        let p = card_tmp("tail", &early);
        assert!(
            std::fs::metadata(&p).unwrap().len() > TAIL_BYTES,
            "fixture must exceed the window"
        );
        let c = cold(&p).expect("the tail names it");
        assert_eq!(
            c.title.as_deref(),
            Some("in the tail"),
            "a title outside the window is out of scope, and the severed first line is skipped"
        );
    }

    fn append_to(p: &Path, s: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(s.as_bytes()).unwrap();
    }
    const AI: &str = "{\"type\":\"ai-title\",\"aiTitle\":\"first\"}\n";
    const LP: &str = "{\"type\":\"last-prompt\",\"lastPrompt\":\"ask one\"}\n";

    /// **Nothing appended ⇒ `Unchanged`, and the memo comes back.** This is the case the whole
    /// interface exists for: the common answer, at the cost of one `stat`.
    #[test]
    fn an_unchanged_file_answers_unchanged_and_returns_its_memo() {
        let p = card_tmp("memo-idle", &format!("{AI}{LP}"));
        let CardOutcome::Fresh { card, memo } = session_card(&p, None) else {
            panic!("first call is Fresh")
        };
        assert_eq!(card.title.as_deref(), Some("first"));
        let memo = memo.expect("Claude always memoizes");

        match session_card(&p, Some(&memo)) {
            CardOutcome::Unchanged { memo: back } => {
                assert_eq!(back, memo, "the memo survives an unchanged call unchanged")
            }
            other => panic!("expected Unchanged, got {other:?}"),
        }
    }

    /// An append with **no** title line must keep the title the memo remembers — the incremental
    /// scan sees only the new bytes, so anything it does not re-find has to come from the memo.
    #[test]
    fn an_append_without_a_title_keeps_the_remembered_one() {
        let p = card_tmp("memo-keep", &format!("{AI}{LP}"));
        let CardOutcome::Fresh { memo, .. } = session_card(&p, None) else {
            panic!()
        };
        append_to(
            &p,
            "{\"type\":\"assistant\",\"message\":{\"content\":\"work\"}}\n",
        );

        let CardOutcome::Fresh { card, .. } = session_card(&p, memo.as_ref()) else {
            panic!("the file grew, so this is Fresh")
        };
        assert_eq!(card.title.as_deref(), Some("first"), "carried by the memo");
        assert_eq!(card.last_prompt.as_deref(), Some("ask one"));
    }

    /// An append that DOES rename the session wins over the memo — the memo is a starting point,
    /// not an answer.
    #[test]
    fn an_append_with_a_new_title_supersedes_the_memo() {
        let p = card_tmp("memo-new", &format!("{AI}{LP}"));
        let CardOutcome::Fresh { memo, .. } = session_card(&p, None) else {
            panic!()
        };
        append_to(&p, "{\"type\":\"ai-title\",\"aiTitle\":\"second\"}\n");
        let CardOutcome::Fresh { card, .. } = session_card(&p, memo.as_ref()) else {
            panic!()
        };
        assert_eq!(card.title.as_deref(), Some("second"));
    }

    /// A user's name outranks a generated one **across calls** too: the memo has to carry the
    /// fact that the title was user-set, or the next `ai-title` in an append silently wins.
    #[test]
    fn a_custom_title_survives_a_later_ai_title_in_an_append() {
        let p = card_tmp(
            "memo-custom",
            "{\"type\":\"custom-title\",\"customTitle\":\"Mine\"}\n",
        );
        let CardOutcome::Fresh { card, memo } = session_card(&p, None) else {
            panic!()
        };
        assert_eq!(card.title.as_deref(), Some("Mine"));
        append_to(&p, "{\"type\":\"ai-title\",\"aiTitle\":\"generated\"}\n");
        let CardOutcome::Fresh { card, .. } = session_card(&p, memo.as_ref()) else {
            panic!()
        };
        assert_eq!(
            card.title.as_deref(),
            Some("Mine"),
            "a generated title must not displace the user's, even a call later"
        );
    }

    /// **A shrunk file is a rebuild, never a trust.** An offset into a rewritten file names
    /// nothing, so the memo is discarded and the tail rescanned.
    #[test]
    fn a_shrunk_file_discards_the_memo_and_rescans() {
        let p = card_tmp("memo-shrink", &format!("{AI}{LP}"));
        let CardOutcome::Fresh { memo, .. } = session_card(&p, None) else {
            panic!()
        };
        // Compaction: a different, shorter file at the same path, with a different name.
        std::fs::write(&p, "{\"type\":\"ai-title\",\"aiTitle\":\"rebuilt\"}\n").unwrap();
        let CardOutcome::Fresh { card, .. } = session_card(&p, memo.as_ref()) else {
            panic!()
        };
        assert_eq!(
            card.title.as_deref(),
            Some("rebuilt"),
            "the stale offset must not be believed"
        );
    }

    /// A memo that is foreign, stale-format, or garbage is a **cache miss**, never an error —
    /// the rule that makes the memo safe to persist across upgrades.
    #[test]
    fn an_unusable_memo_falls_back_to_the_cold_path() {
        let p = card_tmp("memo-junk", &format!("{AI}{LP}"));
        for junk in [
            serde_json::json!("not an object"),
            serde_json::json!({"v": 99, "at": 0}),
            serde_json::json!({"at": "not a number"}),
            serde_json::json!({}),
        ] {
            let m = CardMemo::new(junk.clone());
            match session_card(&p, Some(&m)) {
                CardOutcome::Fresh { card, .. } => {
                    assert_eq!(
                        card.title.as_deref(),
                        Some("first"),
                        "cold path still works"
                    )
                }
                other => panic!("{junk} should cold-path, got {other:?}"),
            }
        }
    }

    /// A session with no title yet still memoizes — that is the state most sessions are in early,
    /// and the one that would otherwise re-read its tail on every single refresh forever.
    #[test]
    fn an_unnamed_session_still_memoizes_after_the_first_call() {
        let p = card_tmp("memo-unnamed", "{\"type\":\"user\",\"m\":1}\n");
        assert!(
            matches!(session_card(&p, None), CardOutcome::Absent),
            "nothing named, and nothing to resume from yet"
        );
        // Once it HAS been scanned with a memo in hand, an unchanged unnamed file is Unchanged.
        let m = CardMemo::encode(&Memo {
            v: MEMO_V,
            at: std::fs::metadata(&p).unwrap().len(),
            title: None,
            last_prompt: None,
            custom: false,
        })
        .unwrap();
        assert!(matches!(
            session_card(&p, Some(&m)),
            CardOutcome::Unchanged { .. }
        ));
    }

    /// The incremental path must reach the same answer as a cold read — the equivalence that
    /// makes memoization safe rather than merely fast.
    #[test]
    fn incremental_equals_cold() {
        let p = card_tmp("memo-equiv", &format!("{AI}{LP}"));
        let mut memo = match session_card(&p, None) {
            CardOutcome::Fresh { memo, .. } => memo,
            _ => panic!(),
        };
        for i in 0..12 {
            append_to(&p, &format!("{{\"type\":\"user\",\"n\":{i}}}\n"));
            if i % 4 == 0 {
                append_to(
                    &p,
                    &format!("{{\"type\":\"ai-title\",\"aiTitle\":\"t{i}\"}}\n"),
                );
            }
            if i % 3 == 0 {
                append_to(
                    &p,
                    &format!("{{\"type\":\"last-prompt\",\"lastPrompt\":\"p{i}\"}}\n"),
                );
            }
            memo = match session_card(&p, memo.as_ref()) {
                CardOutcome::Fresh { memo, .. } => memo,
                CardOutcome::Unchanged { memo } => Some(memo),
                CardOutcome::Absent => None,
            };
            let incremental = match session_card(&p, memo.as_ref()) {
                CardOutcome::Fresh { card, .. } => Some(card),
                CardOutcome::Unchanged { .. } => cold(&p), // unchanged ⇒ the caller's card stands
                CardOutcome::Absent => None,
            };
            assert_eq!(incremental, cold(&p), "step {i}: incremental == cold");
        }
    }
}
