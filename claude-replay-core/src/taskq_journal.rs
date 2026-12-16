//! **The `taskq` journals, read for the records a transcript lost** (#s1051).
//!
//! A `taskq` mutation prints its record as the last line of its output, and the task panel is
//! built from those records. A call that pipes or redirects its output (`| tail`, `> /dev/null`)
//! loses them, and the fold names it in `TaskList::unheard` (#s1053), with what it still
//! expected and when it ran. The queue keeps every record in its journal as well, and the
//! journal's copy carries the session that made it (`session.id`), so a session's own records
//! can be read back from there and placed in the lost call that made each
//! ([`recover_from_journal`](crate::engine::taskq::recover_from_journal) says how, and what they
//! may change). A record a transcript did hear has its longer texts cut, which the journal's copy
//! keeps whole since taskq 0.83.2, so a row holding a cut text takes the whole one from there
//! ([`whole_text_from_journal`](crate::engine::taskq::whole_text_from_journal), #s1058).
//! `docs/notes/task-panel.md` has the whole of it.
//!
//! Discovery-side, like [`queue_tasks`](crate::engine::taskq::queue_tasks): what a journal holds
//! is a fact about now, read where the answer is served, and only for a session whose fold named
//! a lost call, or whose rows hold a description cut at 8 KB. The journals read:
//! - the repository's own queue: `tasks/journal.ndjson` at the git root, a plain file;
//! - its shared queue: `taskq history --shared --ndjson --repo <the session's folder>`;
//! - the person's queues: `taskq history --user --ndjson`, and the same with `--local`.
//!
//! The shared journal of a busy repository is large (here on 2026-12-14: 17k records and 15 MB,
//! a quarter second to read, and 79 MB, 1.4 s, for another), and the monitor builds the task view
//! on every pull, so what one read of a journal finds for a transcript is kept until it loses
//! another call or hears another description cut, or for [`KEEP`] ([`session_records`]): once per
//! queue per load, as the task's design set. Reading takes no lock on the queue and never
//! fetches.
//!
//! A shared queue's listing is read here too ([`shared_tasks`], #s1068), for a session with a
//! row of that queue: the status the queue holds stands where the queue changed the task after
//! the transcript last heard of it.
//!
//! [`TASKQ_ENV`] names the `taskq` to run, and `none` (or nothing) reads no journal at all, the
//! file included: tests, the byte gate and every `cargo` run get that (`.cargo/config.toml`), so
//! nothing they render varies with this machine's queues.

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The environment variable naming the `taskq` the journal fallback runs.
pub const TASKQ_ENV: &str = "CLAUDE_REPLAY_TASKQ";

/// How long what a journal held for a transcript is kept, while it loses no other call, before
/// it is read again: a call run in the background prints its record after its result came
/// back, and a shared queue's records from another machine arrive with its next fetch.
pub const KEEP: Duration = Duration::from_secs(600);

/// How long one `taskq history` may take before its answer is given up on: a read of the largest
/// journal measured (79 MB) took 1.4 s.
const LIMIT: Duration = Duration::from_secs(5);

/// The `taskq` the fallback runs: [`TASKQ_ENV`] when it names one, `taskq` on the `PATH` when it
/// is unset, and `None` when it says `none` or is empty.
pub fn taskq_from_env() -> Option<PathBuf> {
    taskq_from(std::env::var_os(TASKQ_ENV).as_deref())
}

fn taskq_from(value: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    match value {
        None => Some(PathBuf::from("taskq")),
        Some(v) if v.is_empty() || v == "none" => None,
        Some(v) => Some(PathBuf::from(v)),
    }
}

/// One journal: where it is read from.
enum Journal {
    File(PathBuf),
    History(Vec<String>),
}

impl Journal {
    /// The name what it held is kept under.
    fn key(&self) -> String {
        match self {
            Journal::File(p) => format!("file {}", p.display()),
            Journal::History(args) => format!("history {}", args.join(" ")),
        }
    }
}

/// The journals a session in `folder` may have written to.
fn journals(folder: Option<&Path>) -> Vec<Journal> {
    let history = |args: &[&str]| Journal::History(args.iter().map(|a| a.to_string()).collect());
    let mut out = Vec::new();
    if let Some(folder) = folder {
        if let Some(root) = crate::engine::taskq::git_root(folder) {
            let file = root.join("tasks").join("journal.ndjson");
            if file.is_file() {
                out.push(Journal::File(file));
            }
        }
        // `--shared`: a plain `history` reads the local queue, and printed nothing in a
        // repository whose queue is shared. The folder joins its flag with `=`, so one whose
        // name starts with `-` is never read as a flag.
        let repo = format!("--repo={}", folder.display());
        out.push(history(&["history", "--shared", "--ndjson", &repo]));
    }
    out.push(history(&["history", "--user", "--ndjson"]));
    out.push(history(&["history", "--user", "--local", "--ndjson"]));
    out
}

/// What one read of a journal found for a transcript's session.
struct Read {
    /// When it was read.
    at: Instant,
    /// What the transcript wanted of the journals then (`session_records`).
    wanting: (usize, usize),
    records: Arc<Vec<Value>>,
}

/// What each journal held for each transcript, by the journal and the transcript's path. Not
/// by session: a subagent's transcript carries its parent's session id and loses calls of its
/// own, and a read the parent's losses started must not stand for the subagent's.
type Kept = HashMap<(String, PathBuf), Read>;

fn kept() -> &'static Mutex<Kept> {
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// Every record `session_id` made in the journals a session in `folder` may have written to,
/// oldest first, each once, for the transcript at `path`. `taskq` is the program
/// [`taskq_from_env`] names, and `wanting` what the transcript wants of the journals: how many
/// of its calls lost their records, and how many descriptions cut at 8 KB it heard from records
/// (#s1058, `TaskList::cut_heard`, #s1079).
///
/// A journal is read again for a transcript only once either count has grown since its last
/// read, or [`KEEP`] has passed: the shared journal of one repository here is 79 MB and takes
/// taskq 1.4 s to print (2026-12-14), and the monitor builds the task view on every pull. A
/// record a lost call made, or one whose cut copy a result printed, is in the journal before its
/// result reaches the transcript, so the read it starts finds it. The cut copies are counted as
/// heard, not as rows holding one: a description replaced by one that differs only past the cut
/// leaves the row's cut copy as it was, and a cut that moves to another row leaves as many rows
/// cut. A row whose whole text no journal holds (one written before taskq 0.83.2, an echoed
/// record) stays cut and reads the journals again each [`KEEP`] while it is viewed, as a lost
/// call does. A `taskq` that hangs is given up on after five seconds, and every later read while
/// it still runs gets no answer at once ([`run_bounded_env`](crate::probe::run_bounded_env)), so
/// a hung queue holds a view up once.
///
/// A journal that cannot be read gives what its last read found, or nothing: a `taskq` that is
/// missing, that refuses or prints nothing (a repository whose shared queue this machine never
/// accepted), or that is given up on. A read keeps every record its last one found as well, so
/// one cut short (part of the journal printed, then a failure) loses none: a journal only ever
/// grows. So recovered rows never blink out of a live page, and an empty answer never means the
/// session made no records.
pub fn session_records(
    taskq: &Path,
    folder: Option<&Path>,
    session_id: &str,
    path: &Path,
    wanting: (usize, usize),
) -> Vec<Value> {
    records_kept(taskq, folder, session_id, path, wanting, KEEP)
}

fn records_kept(
    taskq: &Path,
    folder: Option<&Path>,
    session_id: &str,
    path: &Path,
    wanting: (usize, usize),
    keep: Duration,
) -> Vec<Value> {
    if session_id.is_empty() {
        return Vec::new();
    }
    let mut all: Vec<Value> = Vec::new();
    for journal in journals(folder) {
        let key = (journal.key(), path.to_path_buf());
        let (fresh, before) = {
            let kept = kept().lock().unwrap();
            let last = kept.get(&key);
            (
                last.filter(|r| {
                    wanting.0 <= r.wanting.0 && wanting.1 <= r.wanting.1 && r.at.elapsed() < keep
                })
                .map(|r| Arc::clone(&r.records)),
                last.map(|r| Arc::clone(&r.records)),
            )
        };
        let records = match fresh {
            Some(records) => records,
            None => {
                let text = match &journal {
                    Journal::File(p) => std::fs::read_to_string(p).ok(),
                    Journal::History(args) => {
                        let program = taskq.to_string_lossy();
                        let argv: Vec<&str> = std::iter::once(program.as_ref())
                            .chain(args.iter().map(String::as_str))
                            .collect();
                        crate::probe::run_bounded_env(&argv, &[], LIMIT)
                    }
                };
                // A journal is never empty, so a read that printed nothing failed. One that
                // printed part keeps what the last read found besides.
                let records = match text.filter(|t| !t.trim().is_empty()) {
                    Some(t) => {
                        let mut found = crate::engine::taskq::journal_records(&t, session_id);
                        let rid = |r: &Value| {
                            r.get("rid")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        };
                        let have: std::collections::HashSet<String> =
                            found.iter().map(rid).collect();
                        for r in before.iter().flat_map(|b| b.iter()) {
                            if !have.contains(&rid(r)) {
                                found.push(r.clone());
                            }
                        }
                        Arc::new(found)
                    }
                    None => before.unwrap_or_default(),
                };
                kept().lock().unwrap().insert(
                    key,
                    Read {
                        at: Instant::now(),
                        wanting,
                        records: Arc::clone(&records),
                    },
                );
                records
            }
        };
        all.extend(records.iter().cloned());
    }
    // A record can sit in two journals (a queue moved from one tier to the other keeps its
    // history): each counts once, by its record id.
    let mut seen = std::collections::HashSet::new();
    all.retain(|r| {
        let rid = r.get("rid").and_then(Value::as_str).unwrap_or_default();
        rid.is_empty() || seen.insert(rid.to_string())
    });
    let ts = |r: &Value| {
        r.get("ts")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    all.sort_by_key(ts);
    all
}

/// The span a transcript covers, as epoch seconds: its first timestamp, and when it was last
/// written. A record of its session outside it was made by another transcript of that session
/// (a subagent shares its parent's id), or before this one began. Either end is `None` when it
/// cannot be read.
pub fn transcript_span(agent: crate::Agent, path: &Path) -> (Option<f64>, Option<f64>) {
    use std::io::BufRead;
    let field = crate::adapter::adapter(agent).timestamp_field();
    let first = std::fs::File::open(path).ok().and_then(|f| {
        std::io::BufReader::new(f)
            .lines()
            .take(50)
            .map_while(Result::ok)
            .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
            .find_map(|v| {
                v.get(field)
                    .and_then(Value::as_str)
                    .and_then(crate::seam::epoch_secs)
            })
    });
    let last = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64());
    (first, last)
}

/// Whether a record was made within `span`, with two seconds to spare at either end: a record's
/// time is whole seconds, a transcript's to the millisecond. A record without a readable time is
/// left out.
pub fn within(rec: &Value, span: (Option<f64>, Option<f64>)) -> bool {
    let Some(at) = rec
        .get("ts")
        .and_then(Value::as_str)
        .and_then(crate::seam::epoch_secs)
    else {
        return false;
    };
    span.0.is_none_or(|from| at >= from - 2.0) && span.1.is_none_or(|to| at <= to + 2.0)
}

/// What a shared queue's listing gives a row (#s1068): the fields
/// [`status_from_shared`](crate::engine::tasks::status_from_shared) reads, and nothing else of
/// the 11 MB `taskq list` prints for this repository. Each field is read as any JSON value and
/// kept only when it is a string, so a task whose field is `null` or a number gives no row and
/// costs the others nothing.
#[derive(serde::Deserialize)]
struct Listed {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    subject: Value,
    #[serde(default)]
    status: Value,
    #[serde(default)]
    updated_at: Value,
}

/// What one read of a shared queue's listing found, and when.
type KeptListing = HashMap<String, (Instant, Arc<crate::engine::tasks::TaskList>)>;

fn kept_listings() -> &'static Mutex<KeptListing> {
    static KEPT: OnceLock<Mutex<KeptListing>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// Every task in the shared queue of the repository `folder` lies in (#s1068), as
/// `taskq list --shared --all --json` prints it, each with its id, subject, status and when the
/// queue last changed it; `None` when there is none to give. The repository is found from
/// `folder` (`git_root`), so every transcript of one queue shares a read.
///
/// The listing is the queue's current state as this machine last fetched it, never fetched
/// here and read without a lock: 0.25 s and 11 MB for this repository's 1,076 tasks (taskq
/// 0.83.11, 2026-12-15), and the monitor builds the task view on every pull, so what a read found
/// is kept for [`KEEP`], one read per queue. A read that fails, prints nothing or prints what is
/// not a listing (a repository whose shared queue this machine never accepted, a `taskq` given
/// up on after five seconds) gives what the last one found, or nothing, and is not tried again
/// until [`KEEP`] has passed. So does one that gives no shared task this reads (none at all, or
/// none with an `s` id and string fields): the probe reads what a `taskq` printed whatever its
/// exit, and a failed one that printed `[]` would otherwise put an empty listing in place of a
/// good one, while a listing with no such task gives no row a status anyway.
/// Only line 1 is the listing, as taskq's help says of `--json`.
///
/// What was kept for a queue no transcript has asked about in ten [`KEEP`]s is let go at the
/// next read of any queue: a worktree is a repository of its own here, and a monitor that runs
/// for weeks sees many come and go.
pub fn shared_tasks(
    taskq: &Path,
    folder: Option<&Path>,
) -> Option<Arc<crate::engine::tasks::TaskList>> {
    shared_tasks_kept(taskq, folder, KEEP)
}

fn shared_tasks_kept(
    taskq: &Path,
    folder: Option<&Path>,
    keep: Duration,
) -> Option<Arc<crate::engine::tasks::TaskList>> {
    let folder = folder?;
    let repo = crate::engine::taskq::git_root(folder).unwrap_or_else(|| folder.to_path_buf());
    let key = format!("{}\u{0}{}", taskq.display(), repo.display());
    let last = kept_listings().lock().unwrap().get(&key).cloned();
    if let Some((at, tasks)) = &last {
        if at.elapsed() < keep {
            return (!tasks.items.is_empty()).then(|| Arc::clone(tasks));
        }
    }
    // The folder joins its flag with `=`, so one whose name starts with `-` is never a flag.
    let program = taskq.to_string_lossy();
    let flag = format!("--repo={}", repo.display());
    let text = crate::probe::run_bounded_env(
        &[&program, "list", "--shared", "--all", "--json", &flag],
        &[],
        LIMIT,
    );
    let items = text
        .and_then(|t| serde_json::from_str::<Vec<Listed>>(t.lines().next()?).ok())
        .map(|listed| {
            listed
                .into_iter()
                .filter_map(|t| {
                    let text = |v: &Value| v.as_str().map(str::to_string);
                    let id = text(&t.id).filter(|id| crate::engine::tasks::is_shared_id(id))?;
                    Some(crate::engine::tasks::TaskItem {
                        id,
                        subject: text(&t.subject)?,
                        status: crate::engine::tasks::TaskStatus::parse(t.status.as_str()?),
                        updated: text(&t.updated_at)?,
                        ..Default::default()
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|items| !items.is_empty());
    let tasks = match items {
        Some(items) => Arc::new(crate::engine::tasks::TaskList {
            items,
            ..Default::default()
        }),
        None => last.map(|(_, tasks)| tasks).unwrap_or_default(),
    };
    let mut kept = kept_listings().lock().unwrap();
    kept.retain(|_, (at, _)| at.elapsed() < KEEP * 10);
    kept.insert(key, (Instant::now(), Arc::clone(&tasks)));
    drop(kept);
    (!tasks.items.is_empty()).then_some(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Agent;

    #[test]
    fn the_variable_names_the_taskq_or_turns_the_journals_off() {
        assert_eq!(taskq_from(None), Some(PathBuf::from("taskq")));
        assert_eq!(taskq_from(Some("none".as_ref())), None);
        assert_eq!(taskq_from(Some("".as_ref())), None);
        assert_eq!(
            taskq_from(Some("/opt/x/taskq".as_ref())),
            Some(PathBuf::from("/opt/x/taskq"))
        );
    }

    /// End to end (#s1051): a Claude session whose `taskq` creates were piped away gets their
    /// rows back from the journals, by its session id. One task comes from the repository's own
    /// queue file, one from the shared queue a stand-in `taskq` prints. Records another session
    /// made, or this one made before the transcript began, stay out, and so does everything
    /// when no `taskq` is named.
    #[test]
    fn a_session_whose_taskq_output_was_piped_away_gets_its_rows_from_the_journals() {
        let sid = format!("sess-journal-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("tasks")).unwrap();

        let rec = |rid: &str, ts: &str, session: &str, task: &str, subject: &str, desc: &str| {
            serde_json::json!({"rid": rid, "ts": ts, "op": "create", "task": task,
                "subject": subject, "tier": "shared",
                "changes": {"status": {"from": null, "to": "pending"},
                            "description": {"from": null, "to": desc}},
                "session": {"id": session, "name": "di-replay"}})
            .to_string()
        };
        // The repository's own queue: a numbered task, which the panel shows as `q4`.
        std::fs::write(
            repo.join("tasks").join("journal.ndjson"),
            rec(
                "r1",
                "2026-12-14T10:00:03Z",
                &sid,
                "4",
                "Local lost",
                "from the file",
            ) + "\n",
        )
        .unwrap();
        // The shared queue, through the stand-in.
        let shared = base.join("shared.ndjson");
        std::fs::write(
            &shared,
            [
                rec("r2", "2026-12-13T09:00:00Z", &sid, "s11", "Before", "x"),
                rec(
                    "r3",
                    "2026-12-14T10:00:05Z",
                    &sid,
                    "s12",
                    "Shared lost",
                    "Intro: the real brief",
                ),
                rec(
                    "r4",
                    "2026-12-14T10:00:05Z",
                    "another",
                    "s13",
                    "Another session",
                    "y",
                ),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let stand_in = base.join("taskq");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\ncase \"$1 $2\" in 'history --shared') cat '{}' ;; esac\n",
                shared.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let call = |id: &str, ts: &str, cmd: &str| {
            serde_json::json!({"type": "assistant", "timestamp": ts, "sessionId": sid,
                "cwd": repo, "message": {"content": [{"type": "tool_use", "id": id,
                    "name": "Bash", "input": {"command": cmd}}]}})
            .to_string()
        };
        let result = |id: &str, ts: &str, text: &str| {
            serde_json::json!({"type": "user", "timestamp": ts, "sessionId": sid, "cwd": repo,
                "message": {"content": [{"type": "tool_result", "tool_use_id": id,
                    "content": text}]}})
            .to_string()
        };
        let transcript = base.join(format!("{sid}.jsonl"));
        std::fs::write(
            &transcript,
            [
                serde_json::json!({"type": "user", "timestamp": "2026-12-14T10:00:00Z",
                    "sessionId": sid, "cwd": repo, "message": {"content": "file the work"}})
                .to_string(),
                call(
                    "b1",
                    "2026-12-14T10:00:02Z",
                    "taskq create --local --subject 'Local lost' > /dev/null",
                ),
                result("b1", "2026-12-14T10:00:04Z", ""),
                call(
                    "b2",
                    "2026-12-14T10:00:04Z",
                    "taskq create --subject 'Shared lost' --description \"Intro: $D\" | tail -0",
                ),
                result("b2", "2026-12-14T10:00:06Z", ""),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();

        let session = crate::parse_session_as(Agent::CLAUDE, &transcript).unwrap();
        assert_eq!(
            session.tasks.unheard_ids(),
            ["b1", "b2"],
            "{:#?}",
            session.tasks
        );
        let rows = |taskq: Option<&Path>| {
            crate::discover::session_task_view_with(
                Agent::CLAUDE,
                &transcript,
                &session.tasks,
                taskq,
            )
            .items
            .iter()
            .map(|t| format!("{} {} {:?} {}", t.id, t.subject, t.status, t.description))
            .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(Some(&stand_in)),
            [
                "q4 Local lost Pending from the file",
                "s12 Shared lost Pending Intro: the real brief"
            ]
        );
        assert!(rows(None).is_empty(), "no taskq named, no journal read");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// When a journal is read again, and what a failed read keeps (#s1051). The shared journal of
    /// one repository here is 79 MB and takes taskq 1.4 s to print, and the monitor builds the
    /// task view on every pull: a session's records are read again only once it has lost another
    /// call, or once [`KEEP`] has passed. A read that fails (a refusal, a `taskq` given up on)
    /// keeps what the last one found, so recovered rows never blink out of a live page.
    #[test]
    fn a_journal_is_read_again_when_more_was_lost_and_a_failed_read_keeps_the_last() {
        let sid = format!("sess-reread-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-reread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let (records, count, fail) = (
            base.join("shared.ndjson"),
            base.join("count"),
            base.join("fail"),
        );
        std::fs::write(
            &records,
            serde_json::json!({"rid": "r1", "ts": "2026-12-14T10:00:00Z", "op": "create",
                "task": "s1", "subject": "t", "session": {"id": sid}})
            .to_string()
                + "\n",
        )
        .unwrap();
        let stand_in = base.join("taskq");
        std::fs::write(
            &stand_in,
            format!(
                "#!/bin/sh\ncase \"$1 $2\" in 'history --shared') echo x >> '{}'; \
                 [ -f '{}' ] && exit 1; cat '{}' ;; esac\n",
                count.display(),
                fail.display(),
                records.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let hour = Duration::from_secs(3600);
        let transcript = base.join(format!("{sid}.jsonl"));
        let read = |lost: usize, keep: Duration| {
            records_kept(&stand_in, Some(&base), &sid, &transcript, (lost, 0), keep).len()
        };
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        assert_eq!((read(1, hour), reads()), (1, 1), "the first read");
        assert_eq!((read(1, hour), reads()), (1, 1), "nothing more lost: kept");
        assert_eq!(
            (read(2, hour), reads()),
            (1, 2),
            "another call lost: read again"
        );
        std::fs::write(&fail, "").unwrap();
        assert_eq!(
            (read(3, hour), reads()),
            (1, 3),
            "a failed read keeps the last"
        );
        assert_eq!(
            (read(3, Duration::ZERO), reads()),
            (1, 4),
            "and so does one past the keep time"
        );
        // A read cut short prints part of the journal and no error a reader sees: what the last
        // read found stays, since a journal only grows.
        std::fs::remove_file(&fail).unwrap();
        let line = |rid: &str| {
            serde_json::json!({"rid": rid, "ts": "2026-12-14T10:00:00Z", "op": "create",
                "task": "s1", "subject": "t", "session": {"id": sid}})
            .to_string()
                + "\n"
        };
        std::fs::write(&records, line("r1") + &line("r2")).unwrap();
        assert_eq!(read(4, hour), 2, "the whole journal");
        std::fs::write(&records, line("r2")).unwrap();
        assert_eq!(
            read(5, hour),
            2,
            "part of it: r1 is kept from the last read"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A stand-in `taskq` at `base/taskq`: `body` runs for a `--shared` history, and any other
    /// call prints nothing.
    fn stand_in(base: &Path, body: &str) -> PathBuf {
        let path = base.join("taskq");
        std::fs::write(
            &path,
            format!("#!/bin/sh\ncase \"$1 $2\" in 'history --shared') {body} ;; esac\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    /// A Claude transcript's lines for session `sid` in `cwd`: a Bash call or its result, at
    /// `ts` (a line without a timestamp when `None`), a subagent's when `side`.
    struct Lines<'a> {
        sid: &'a str,
        cwd: &'a Path,
        side: bool,
    }

    impl Lines<'_> {
        fn line(&self, ts: Option<&str>, mut v: Value) -> String {
            v["sessionId"] = self.sid.into();
            v["cwd"] = self.cwd.display().to_string().into();
            v["isSidechain"] = self.side.into();
            if let Some(ts) = ts {
                v["timestamp"] = ts.into();
            }
            v.to_string()
        }
        fn user(&self, ts: &str, text: &str) -> String {
            self.line(
                Some(ts),
                serde_json::json!({"type": "user", "message": {"content": text}}),
            )
        }
        fn call(&self, ts: Option<&str>, id: &str, cmd: &str, background: bool) -> String {
            let mut input = serde_json::json!({"command": cmd});
            if background {
                input["run_in_background"] = true.into();
            }
            self.line(
                ts,
                serde_json::json!({"type": "assistant", "message": {"content": [
                    {"type": "tool_use", "id": id, "name": "Bash", "input": input}]}}),
            )
        }
        fn result(&self, ts: Option<&str>, id: &str, text: &str) -> String {
            self.line(
                ts,
                serde_json::json!({"type": "user", "message": {"content": [
                    {"type": "tool_result", "tool_use_id": id, "content": text}]}}),
            )
        }
    }

    fn rows(path: &Path, taskq: &Path) -> Vec<String> {
        let session = crate::parse_session_as(Agent::CLAUDE, path).unwrap();
        crate::discover::session_task_view_with(Agent::CLAUDE, path, &session.tasks, Some(taskq))
            .items
            .iter()
            .map(|t| format!("{} {} {:?}", t.id, t.subject, t.status))
            .collect()
    }

    /// Each journal record is placed in the lost call that made it (#s1051 round 2, as the task's
    /// design says: by time and by task). A create needs the call's own time, from its line to
    /// its result's. A call that names its task takes that task's records from its start on,
    /// since one run in the background prints its record after its result came back. A call
    /// whose lines carry no time gets its named tasks only. A record no lost call made stays off
    /// the panel: a script's create while an unrelated call lost its output, and a subagent's,
    /// which carries the parent's session id and sits inside the parent's span. Each transcript
    /// gets the rows its own lost calls made.
    #[test]
    fn each_lost_call_gets_the_records_it_made_and_no_others() {
        let sid = format!("sess-place-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let at = |s: u32| format!("2026-12-14T10:00:{s:02}Z");
        let rec = |rid: &str, s: u32, op: &str, task: &str, subject: &str, to: &str| {
            serde_json::json!({"rid": rid, "ts": at(s), "op": op, "task": task,
                "subject": subject, "tier": "shared", "changes": {"status": {"to": to}},
                "session": {"id": sid}})
            .to_string()
        };
        let journal = base.join("shared.ndjson");
        std::fs::write(
            &journal,
            [
                rec("c1", 3, "create", "s20", "Parent lost", "pending"),
                rec("c0", 6, "claim", "s5", "Five", "in_progress"),
                rec("c2", 11, "done", "s5", "Five", "completed"),
                rec("c3", 15, "create", "s21", "Script made", "pending"),
                rec("c4", 31, "create", "s22", "Sub lost", "pending"),
                rec("c6", 40, "done", "s7", "Seven", "completed"),
                rec("c7", 45, "create", "s23", "Untimed", "pending"),
                rec("c5", 50, "claim", "s6", "Six", "in_progress"),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let taskq = stand_in(&base, &format!("cat '{}'", journal.display()));

        let p = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        let parent = base.join(format!("{sid}.jsonl"));
        let heard = format!(
            "Claimed task #s5\n##taskq/v1 {}",
            rec("c0", 6, "claim", "s5", "Five", "in_progress")
        );
        std::fs::write(
            &parent,
            [
                p.user(&at(0), "file the work"),
                p.call(
                    Some(&at(2)),
                    "p1",
                    "taskq create --subject 'Parent lost' | tail -1",
                    false,
                ),
                p.result(Some(&at(4)), "p1", ""),
                p.call(Some(&at(5)), "p0", "taskq claim s5", false),
                p.result(Some(&at(7)), "p0", &heard),
                p.call(Some(&at(10)), "p2", "taskq done s5 > /dev/null", false),
                p.result(Some(&at(12)), "p2", ""),
                p.call(Some(&at(20)), "p3", "taskq claim s6 | tail -0", true),
                p.result(
                    Some(&at(21)),
                    "p3",
                    "Command running in background with ID: bx",
                ),
                p.call(None, "p4", "taskq done s7 | tail -1", false),
                p.result(None, "p4", ""),
                p.call(
                    None,
                    "p5",
                    "taskq create --subject 'Untimed' | tail -1",
                    false,
                ),
                p.result(None, "p5", ""),
                p.user(&at(59), "thanks"),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let s = Lines {
            sid: &sid,
            cwd: &repo,
            side: true,
        };
        let sub_dir = base.join(&sid).join("subagents");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let sub = sub_dir.join("agent-a1.jsonl");
        std::fs::write(
            &sub,
            [
                s.user(&at(29), "file one more"),
                s.call(
                    Some(&at(30)),
                    "a1",
                    "taskq create --subject 'Sub lost' > /dev/null",
                    false,
                ),
                s.result(Some(&at(32)), "a1", ""),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();

        assert_eq!(
            rows(&parent, &taskq),
            [
                "s5 Five Completed",
                "s6 Six InProgress",
                "s7 Seven Completed",
                "s20 Parent lost Pending"
            ],
            "the parent: its own lost calls' records, in id order"
        );
        assert_eq!(
            rows(&sub, &taskq),
            ["s22 Sub lost Pending"],
            "the subagent: its own lost create only"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// What one transcript's read kept never stands for another's (#s1051 round 2): a subagent
    /// carries its parent's session id, and a parent read with more lost calls must not keep a
    /// subagent whose own lost calls grow from reading again.
    #[test]
    fn a_subagent_reads_again_when_its_own_lost_calls_grow() {
        let sid = format!("sess-sub-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let (journal, count) = (base.join("shared.ndjson"), base.join("count"));
        std::fs::write(
            &journal,
            serde_json::json!({"rid": "r1", "ts": "2026-12-14T10:00:31Z", "op": "create",
                "task": "s30", "subject": "Sub", "changes": {"status": {"to": "pending"}},
                "session": {"id": sid}})
            .to_string()
                + "\n",
        )
        .unwrap();
        let taskq = stand_in(
            &base,
            &format!(
                "echo x >> '{}'; cat '{}'",
                count.display(),
                journal.display()
            ),
        );
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let at = |s: u32| format!("2026-12-14T10:00:{s:02}Z");
        let p = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        let parent = base.join(format!("{sid}.jsonl"));
        let mut lines = vec![p.user(&at(0), "go")];
        for (i, s) in [(1, 2), (2, 4), (3, 6)] {
            let id = format!("p{i}");
            lines.push(p.call(Some(&at(s)), &id, "taskq done s9 > /dev/null", false));
            lines.push(p.result(Some(&at(s + 1)), &id, ""));
        }
        std::fs::write(&parent, lines.join("\n") + "\n").unwrap();
        let s = Lines {
            sid: &sid,
            cwd: &repo,
            side: true,
        };
        let sub_dir = base.join(&sid).join("subagents");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let sub = sub_dir.join("agent-a1.jsonl");
        let mut sub_lines = vec![
            s.user(&at(29), "one more"),
            s.call(Some(&at(30)), "a1", "taskq done s8 > /dev/null", false),
            s.result(Some(&at(31)), "a1", ""),
        ];
        std::fs::write(&sub, sub_lines.join("\n") + "\n").unwrap();

        rows(&parent, &taskq);
        assert_eq!(reads(), 1, "the parent's three lost calls: one read");
        rows(&sub, &taskq);
        assert_eq!(
            reads(),
            2,
            "the subagent's own lost call: a read of its own"
        );
        sub_lines.push(s.call(
            Some(&at(32)),
            "a2",
            "taskq create --subject 'Sub' > /dev/null",
            false,
        ));
        sub_lines.push(s.result(Some(&at(33)), "a2", ""));
        std::fs::write(&sub, sub_lines.join("\n") + "\n").unwrap();
        assert_eq!(
            rows(&sub, &taskq),
            ["s8  Completed", "s30 Sub Pending"],
            "its own done, from the command, and its create, from the journal"
        );
        assert_eq!(reads(), 3, "the subagent lost another call: read again");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1079: a kept journal read stands for a transcript only while it has heard no other
    /// record cutting a description at 8 KB. Counting the rows that hold a cut kept a stale read
    /// for up to [`KEEP`] in two ways: a long description replaced by one that differs only past
    /// the cut (the same cut copy, so the old whole text showed), and the cut moving from one row
    /// to another (as many rows cut as before, so the new one stayed cut).
    #[test]
    fn a_kept_journal_read_is_read_again_when_the_transcript_hears_another_cut_record() {
        let sid = format!("sess-recut-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-recut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let long = |text: &str| -> String { text.repeat(600).chars().take(8191).collect() };
        let (head, other) = (long("the brief goes on "), long("another brief runs "));
        let first = format!("{head} and ends one way");
        let second = format!("{head} and ends another way");
        let whole_other = format!("{other} to its own end");
        let rec = |rid: &str, s: u32, op: &str, task: &str, desc: &str| {
            serde_json::json!({"rid": rid, "ts": format!("2026-12-14T10:00:{s:02}Z"), "op": op,
                "task": task, "subject": "Long brief", "tier": "shared",
                "changes": {"description": {"to": desc}},
                "session": {"id": sid, "name": "di-replay"}})
            .to_string()
        };
        let (journal, count) = (base.join("shared.ndjson"), base.join("count"));
        let taskq = stand_in(
            &base,
            &format!(
                "echo x >> '{}'; cat '{}'",
                count.display(),
                journal.display()
            ),
        );
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let l = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        let transcript = base.join(format!("{sid}.jsonl"));
        let mut lines = vec![l.user("2026-12-14T10:00:00Z", "file the long brief")];
        let mut journal_lines: Vec<String> = Vec::new();
        // One call: its command (the text is the shell's), and the record it printed, cut.
        let mut step = |id: &str, s: u32, cmd: &str, record: String, whole: String| {
            lines.push(l.call(
                Some(&format!("2026-12-14T10:00:{:02}Z", s - 1)),
                id,
                cmd,
                false,
            ));
            lines.push(l.result(
                Some(&format!("2026-12-14T10:00:{:02}Z", s + 1)),
                id,
                &format!("Task updated\n##taskq/v1 {record}"),
            ));
            journal_lines.push(whole);
            std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();
            std::fs::write(&journal, journal_lines.join("\n") + "\n").unwrap();
        };
        let rows = || {
            let session = crate::parse_session_as(Agent::CLAUDE, &transcript).unwrap();
            crate::discover::session_task_view_with(
                Agent::CLAUDE,
                &transcript,
                &session.tasks,
                Some(&taskq),
            )
            .items
            .iter()
            .map(|t| (t.id.clone(), t.description.clone()))
            .collect::<Vec<_>>()
        };
        let cut = |text: &str| format!("{text}…");
        let create = "taskq create --subject 'Long brief' --description \"$D\"";
        step(
            "c1",
            3,
            create,
            rec("w1", 3, "create", "s40", &cut(&head)),
            rec("w1", 3, "create", "s40", &first),
        );
        assert_eq!(rows(), [("s40".to_string(), first.clone())]);
        assert_eq!(reads(), 1);
        // The description replaced by one that differs only past the cut.
        step(
            "c2",
            6,
            "taskq update s40 --description \"$D\"",
            rec("w2", 6, "update", "s40", &cut(&head)),
            rec("w2", 6, "update", "s40", &second),
        );
        assert_eq!(
            rows(),
            [("s40".to_string(), second.clone())],
            "the new whole text, not the kept read's"
        );
        assert_eq!(reads(), 2, "another cut record heard: read again");
        // The cut moves to another row: s40 is short now, and s41 holds a cut.
        step(
            "c3",
            9,
            "taskq update s40 --description 'now short'",
            rec("w3", 9, "update", "s40", "now short"),
            rec("w3", 9, "update", "s40", "now short"),
        );
        step(
            "c4",
            12,
            create,
            rec("w4", 12, "create", "s41", &cut(&other)),
            rec("w4", 12, "create", "s41", &whole_other),
        );
        assert_eq!(
            rows(),
            [
                ("s40".to_string(), "now short".to_string()),
                ("s41".to_string(), whole_other.clone()),
            ],
            "the row the cut moved to takes its whole text"
        );
        assert_eq!(reads(), 3);
        assert_eq!(rows()[1].1, whole_other);
        assert_eq!(reads(), 3, "and the next view keeps that read");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1058: a record a transcript heard carries a description past 8 KB cut, at 8191
    /// characters and an ellipsis, and the journal's copy keeps it whole (taskq 0.83.2,
    /// agentdev#s1791, Hong's choice on #s1052). A row holding a cut copy takes the whole text
    /// from this session's records in the journals, though no call lost its records; a row
    /// holding none reads no journal at all.
    #[test]
    fn a_heard_record_s_cut_description_takes_the_whole_text_from_the_journal() {
        let sid = format!("sess-whole-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let head: String = "the brief goes on "
            .repeat(500)
            .chars()
            .take(8191)
            .collect();
        let whole = format!("{head} and ends past the cut");
        let cut = format!("{head}…");
        let rec = |desc: &str| {
            serde_json::json!({"rid": "w1", "ts": "2026-12-14T10:00:03Z", "op": "create",
                "task": "s40", "subject": "Long brief", "tier": "shared",
                "changes": {"status": {"from": null, "to": "pending"},
                            "description": {"from": null, "to": desc}},
                "session": {"id": sid, "name": "di-replay"}})
            .to_string()
        };
        let (journal, count) = (base.join("shared.ndjson"), base.join("count"));
        std::fs::write(&journal, rec(&whole) + "\n").unwrap();
        let taskq = stand_in(
            &base,
            &format!(
                "echo x >> '{}'; cat '{}'",
                count.display(),
                journal.display()
            ),
        );
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let l = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        let transcript = |name: &str, record: &str| {
            let path = base.join(format!("{name}.jsonl"));
            std::fs::write(
                &path,
                [
                    l.user("2026-12-14T10:00:00Z", "file the long brief"),
                    l.call(
                        Some("2026-12-14T10:00:02Z"),
                        "c1",
                        "taskq create --subject 'Long brief' --description \"$D\"",
                        false,
                    ),
                    l.result(
                        Some("2026-12-14T10:00:04Z"),
                        "c1",
                        &format!("Task #s40 created successfully: Long brief\n##taskq/v1 {record}"),
                    ),
                ]
                .join("\n")
                    + "\n",
            )
            .unwrap();
            path
        };
        let description = |path: &Path| {
            let session = crate::parse_session_as(Agent::CLAUDE, path).unwrap();
            assert!(session.tasks.unheard_ids().is_empty(), "nothing was lost");
            crate::discover::session_task_view_with(
                Agent::CLAUDE,
                path,
                &session.tasks,
                Some(&taskq),
            )
            .items
            .iter()
            .find(|t| t.id == "s40")
            .map(|t| t.description.clone())
            .unwrap_or_default()
        };
        let heard_cut = transcript("cut", &rec(&cut));
        assert_eq!(
            description(&heard_cut),
            whole,
            "the cut copy the transcript heard takes the journal's whole text"
        );
        assert_eq!(reads(), 1, "read once, for the row holding a cut copy");
        assert_eq!(description(&heard_cut), whole);
        assert_eq!(reads(), 1, "the next view of it keeps that read");
        // A lost call and a cut row are counted apart: one more loss with one cut row fewer is
        // still more lost, and reads again.
        records_kept(&taskq, Some(&repo), &sid, &heard_cut, (1, 0), KEEP);
        assert_eq!(reads(), 2, "another lost call reads again");
        let heard_whole = transcript("whole", &rec("a short brief"));
        assert_eq!(description(&heard_whole), "a short brief");
        assert_eq!(reads(), 2, "a row holding no cut copy reads no journal");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1068: a shared-queue row takes the status the queue holds, as a repository queue's row
    /// takes its file's, where the queue changed the task after the transcript last heard of it:
    /// a claim the session released out of the transcript's sight (a script's `taskq release`)
    /// showed in progress for good. Where the transcript heard later than the queue's copy (a
    /// machine that has not fetched), the transcript's status stands, and that counts a status a
    /// lost call's command gave too. A row the queue lacks, or whose subject differs (another
    /// repository's task of that number), keeps its status, and the queue adds no row.
    #[test]
    fn a_shared_row_takes_the_queue_s_status_where_the_queue_changed_it_after_the_transcript() {
        let sid = format!("sess-shared-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let at = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let task = |id: &str, subject: &str, status: &str, updated: &str| {
            serde_json::json!({"id": id, "subject": subject, "status": status,
                "updated_at": updated, "description": "", "tier": "shared"})
        };
        let (listing, count) = (base.join("listing.json"), base.join("count"));
        std::fs::write(
            &listing,
            serde_json::json!([
                task("s5", "Five", "completed", &at(30, 0)),
                task("s6", "Six", "in_progress", &at(30, 0)),
                task("s7", "Seven", "in_progress", &at(0, 3)),
                task("s9", "Other", "completed", &at(50, 0)),
                task("s10", "Ten", "pending", &at(50, 0)),
                task("s11", "Eleven", "completed", &at(50, 0)),
            ])
            .to_string(),
        )
        .unwrap();
        // The journal holds one record, which a third session's lost `claim --next` made.
        let (next, history) = (format!("{sid}-next"), base.join("history.ndjson"));
        std::fs::write(
            &history,
            serde_json::json!({"rid": "r-n1", "ts": at(45, 1), "op": "claim", "task": "s11",
                "subject": "Eleven", "tier": "shared", "changes": {"status": {"to": "in_progress"}},
                "session": {"id": next}})
            .to_string()
                + "\n",
        )
        .unwrap();
        let taskq = base.join("taskq");
        std::fs::write(
            &taskq,
            format!(
                "#!/bin/sh\ncase \"$1 $2\" in 'list --shared') echo x >> '{}'; cat '{}' ;; \
                 'history --shared') cat '{}' ;; esac\n",
                count.display(),
                listing.display(),
                history.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&taskq, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let l = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        let heard = |id: &str, m: u32, s: u32, verb: &str, task: &str, subject: &str, to: &str| {
            let record = serde_json::json!({"rid": format!("r-{id}"), "ts": at(m, s), "op": verb,
                "task": task, "subject": subject, "tier": "shared",
                "changes": {"status": {"to": to}}, "session": {"id": sid}});
            [
                l.call(Some(&at(m, s)), id, &format!("taskq {verb} {task}"), false),
                l.result(
                    Some(&at(m, s + 1)),
                    id,
                    &format!("Task #{task} {verb}\n##taskq/v1 {record}"),
                ),
            ]
        };
        let mut lines = vec![l.user(&at(0, 0), "work the queue")];
        lines.extend(heard("c5", 0, 5, "claim", "s5", "Five", "in_progress"));
        lines.extend(heard("c6", 0, 10, "claim", "s6", "Six", "in_progress"));
        lines.extend(heard("c7", 0, 15, "done", "s7", "Seven", "completed"));
        lines.extend(heard("c8", 0, 20, "claim", "s8", "Eight", "in_progress"));
        lines.extend(heard("c9", 0, 25, "claim", "s9", "Nine", "in_progress"));
        // The done of s6 piped away: the command says what it did, at 10:40.
        lines.push(l.call(Some(&at(40, 0)), "c6b", "taskq done s6 > /dev/null", false));
        lines.push(l.result(Some(&at(40, 2)), "c6b", ""));
        lines.push(l.user(&at(59, 0), "thanks"));
        let transcript = base.join(format!("{sid}.jsonl"));
        std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();

        let rows = |path: &Path, taskq: Option<&Path>| {
            let session = crate::parse_session_as(Agent::CLAUDE, path).unwrap();
            crate::discover::session_task_view_with(Agent::CLAUDE, path, &session.tasks, taskq)
                .items
                .iter()
                .map(|t| format!("{} {} {:?}", t.id, t.subject, t.status))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&transcript, Some(&taskq)),
            [
                "s5 Five Completed",
                "s6 Six Completed",
                "s7 Seven Completed",
                "s8 Eight InProgress",
                "s9 Nine InProgress",
            ],
            "s5 released or closed out of the transcript's sight takes the queue's status; s6's \
             piped done and s7's heard done are later than the queue's copy; s8 is not in the \
             queue; s9 there is another task; s10 is no row of this session's"
        );
        assert_eq!(reads(), 1, "the queue's listing is read once");
        // Another transcript of the same queue keeps that read.
        let other = base.join("other.jsonl");
        std::fs::write(&other, lines.join("\n") + "\n").unwrap();
        assert_eq!(rows(&other, Some(&taskq))[0], "s5 Five Completed");
        assert_eq!(reads(), 1, "one read for every transcript of a queue");
        // A record the journal placed in a lost call counts as heard at its own time: the claim
        // the call named no task for, closed later out of the transcript's sight.
        let n = Lines {
            sid: &next,
            cwd: &repo,
            side: false,
        };
        let lost_next = base.join(format!("{next}.jsonl"));
        std::fs::write(
            &lost_next,
            [
                n.user(&at(44, 0), "take the next one"),
                n.call(
                    Some(&at(45, 0)),
                    "n1",
                    "taskq claim --next --shared > /dev/null",
                    false,
                ),
                n.result(Some(&at(45, 2)), "n1", ""),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        assert_eq!(rows(&lost_next, Some(&taskq)), ["s11 Eleven Completed"]);
        assert_eq!(
            rows(&transcript, None)[0],
            "s5 Five InProgress",
            "no taskq named, no listing read"
        );
        // A session with no shared row runs no listing.
        let local = base.join("local.jsonl");
        std::fs::write(
            &local,
            [
                l.user(&at(0, 0), "a local one"),
                l.call(Some(&at(0, 5)), "q1", "taskq claim 3", false),
                l.result(Some(&at(0, 6)), "q1", "Claimed task #3"),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        rows(&local, Some(&taskq));
        assert_eq!(reads(), 1, "no shared row, no listing read");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1068: a shared queue's listing is read again only once [`KEEP`] has passed, and a read
    /// that fails or prints what is not a listing gives what the last one found, so a row never
    /// loses the status the queue gave it to a queue that stopped answering.
    #[test]
    fn a_shared_listing_is_kept_and_a_failed_read_gives_the_last() {
        let base = std::env::temp_dir().join(format!("tq-listing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git").join("x")).unwrap();
        let (listing, count, fail) = (
            base.join("listing.json"),
            base.join("count"),
            base.join("fail"),
        );
        std::fs::write(
            &listing,
            r#"[{"id": "s5", "subject": "Five", "status": "completed", "updated_at": "2026-12-14T10:30:00Z"}, {"id": "u3", "subject": "Mine", "status": "pending"}, {"id": "s6", "subject": null, "status": "completed", "updated_at": "2026-12-14T10:30:00Z"}, {"id": 7, "updated_at": 5}]"#,
        )
        .unwrap();
        let taskq = base.join("taskq");
        std::fs::write(
            &taskq,
            format!(
                "#!/bin/sh\ncase \"$1 $2\" in 'list --shared') echo x >> '{}'; \
                 [ -f '{}' ] && {{ echo 'not a listing'; exit 1; }}; cat '{}' ;; esac\n",
                count.display(),
                fail.display(),
                listing.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&taskq, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let reads = || {
            std::fs::read_to_string(&count)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let hour = Duration::from_secs(3600);
        let ids = |keep: Duration, folder: &Path| {
            shared_tasks_kept(&taskq, Some(folder), keep)
                .map(|l| {
                    l.items
                        .iter()
                        .map(|t| format!("{} {:?} {}", t.id, t.status, t.updated))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let five = ["s5 Completed 2026-12-14T10:30:00Z"];
        assert_eq!(
            ids(hour, &repo),
            five,
            "a shared queue's tasks alone, and a task whose field is not a string gives no row"
        );
        assert_eq!(reads(), 1);
        assert_eq!(ids(hour, &repo.join(".git").join("x")), five);
        assert_eq!(
            reads(),
            1,
            "a folder inside the same repository keeps the read"
        );
        std::fs::write(&fail, "").unwrap();
        assert_eq!(
            ids(Duration::ZERO, &repo),
            five,
            "a failed read gives the last"
        );
        assert_eq!(reads(), 2);
        assert_eq!(
            ids(hour, &repo),
            five,
            "and is not tried again until the keep time"
        );
        assert_eq!(reads(), 2);
        // Round 2: `--json` gives its result on line 1 (taskq's help), so what follows it is no
        // part of the listing; and a read that lists no task at all (a `taskq` that failed after
        // printing `[]`) gives the last too, since no row takes a status from it anyway.
        std::fs::remove_file(&fail).unwrap();
        std::fs::write(
            &listing,
            "[{\"id\": \"s5\", \"subject\": \"Five\", \"status\": \"pending\", \
             \"updated_at\": \"2026-12-14T10:31:00Z\"}]\nnote: the queue was fetched 3 h ago\n",
        )
        .unwrap();
        let later = ["s5 Pending 2026-12-14T10:31:00Z"];
        assert_eq!(ids(Duration::ZERO, &repo), later, "line 1 is the listing");
        std::fs::write(&listing, "[]\n").unwrap();
        assert_eq!(
            ids(Duration::ZERO, &repo),
            later,
            "a listing of no task gives the last"
        );
        std::fs::write(
            &listing,
            "[{\"id\": \"u3\", \"subject\": \"Mine\", \"status\": \"pending\"}, \
             {\"id\": \"s6\", \"subject\": null, \"status\": \"completed\"}]\n",
        )
        .unwrap();
        assert_eq!(
            ids(Duration::ZERO, &repo),
            later,
            "nor does one whose every task is dropped"
        );
        assert_eq!(reads(), 5);
        // What was kept for a queue no transcript has asked about for ten keep times is let go.
        if let Some(old) = Instant::now().checked_sub(KEEP * 11) {
            let stale = format!("stale\u{0}{}", base.display());
            kept_listings()
                .lock()
                .unwrap()
                .insert(stale.clone(), (old, Arc::default()));
            ids(Duration::ZERO, &repo);
            assert!(
                !kept_listings().lock().unwrap().contains_key(&stale),
                "a listing kept past ten keep times is dropped"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1068 round 2: a recurring task's `done` prints a `run` record that puts it back to
    /// pending, and the queue says pending from that record's second. The row reads pending
    /// whether taskq wrote the record in the call line's own second or in the next, as a
    /// repository queue's row does: the heard time and the queue's are set against each other in
    /// taskq's whole seconds. Before, the call line's milliseconds made a record written in the
    /// same second read as older than the call, and the row stayed completed.
    #[test]
    fn a_recurring_task_s_done_reads_pending_whatever_second_taskq_wrote_it_in() {
        let sid = format!("sess-recurring-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("tq-recurring-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let listing = base.join("listing.json");
        std::fs::write(
            &listing,
            serde_json::json!([
                {"id": "s12", "subject": "Twelve", "status": "pending",
                 "updated_at": "2026-12-14T10:00:00Z"},
                {"id": "s13", "subject": "Thirteen", "status": "pending",
                 "updated_at": "2026-12-14T10:01:01Z"},
            ])
            .to_string(),
        )
        .unwrap();
        let taskq = base.join("taskq");
        std::fs::write(
            &taskq,
            format!(
                "#!/bin/sh\ncase \"$1 $2\" in 'list --shared') cat '{}' ;; esac\n",
                listing.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&taskq, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let l = Lines {
            sid: &sid,
            cwd: &repo,
            side: false,
        };
        // A call at `call` whose result came back at `back` with the record taskq wrote at `ts`.
        let heard = |id: &str, call: &str, back: &str, ts: &str, cmd: &str, op: &str, to: &str| {
            let task = cmd.split(' ').nth(2).unwrap();
            let subject = if task == "s12" { "Twelve" } else { "Thirteen" };
            let record = serde_json::json!({"rid": format!("r-{id}"), "ts": ts, "op": op,
                "task": task, "subject": subject, "tier": "shared",
                "changes": {"status": {"to": to}}, "session": {"id": sid}});
            [
                l.call(Some(call), id, cmd, false),
                l.result(
                    Some(back),
                    id,
                    &format!("Task #{task}\n##taskq/v1 {record}"),
                ),
            ]
        };
        let mut lines = vec![l.user("2026-12-14T09:58:00Z", "run the daily ones")];
        for (id, call, back, ts, cmd, op, to) in [
            (
                "c12",
                "2026-12-14T09:59:00.100Z",
                "2026-12-14T09:59:00.600Z",
                "2026-12-14T09:59:00Z",
                "taskq claim s12",
                "claim",
                "in_progress",
            ),
            (
                "d12",
                "2026-12-14T10:00:00.300Z",
                "2026-12-14T10:00:00.800Z",
                "2026-12-14T10:00:00Z",
                "taskq done s12",
                "run",
                "pending",
            ),
            (
                "c13",
                "2026-12-14T10:00:30.100Z",
                "2026-12-14T10:00:30.600Z",
                "2026-12-14T10:00:30Z",
                "taskq claim s13",
                "claim",
                "in_progress",
            ),
            (
                "d13",
                "2026-12-14T10:01:00.300Z",
                "2026-12-14T10:01:01.200Z",
                "2026-12-14T10:01:01Z",
                "taskq done s13",
                "run",
                "pending",
            ),
        ] {
            lines.extend(heard(id, call, back, ts, cmd, op, to));
        }
        lines.push(l.user("2026-12-14T10:05:00Z", "thanks"));
        let transcript = base.join(format!("{sid}.jsonl"));
        std::fs::write(&transcript, lines.join("\n") + "\n").unwrap();
        assert_eq!(
            rows(&transcript, &taskq),
            ["s12 Twelve Pending", "s13 Thirteen Pending"],
            "s12's run record was written in its call line's second, s13's in the next"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
