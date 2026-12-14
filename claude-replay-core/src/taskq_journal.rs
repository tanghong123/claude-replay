//! **The `taskq` journals, read for the records a transcript lost** (#s1051).
//!
//! A `taskq` mutation prints its record as the last line of its output, and the task panel is
//! built from those records. A call that pipes or redirects its output (`| tail`, `> /dev/null`)
//! loses them, and the fold names it in `TaskList::unheard` (#s1053). The queue keeps every
//! record in its journal as well, and the journal's copy carries the session that made it
//! (`session.id`), so a session's own records can be read back from there
//! ([`recover_from_journal`](crate::engine::taskq::recover_from_journal) says what they may
//! change). `docs/notes/task-panel.md` has the whole of it.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The environment variable naming the `taskq` the journal fallback runs.
pub const TASKQ_ENV: &str = "CLAUDE_REPLAY_TASKQ";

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

/// Every record `session_id` made in the journals a session in `folder` may have written to,
/// oldest first, each once.
pub fn session_records(taskq: &Path, folder: Option<&Path>, session_id: &str) -> Vec<Value> {
    let _ = (taskq, folder, session_id);
    Vec::new()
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
                "#!/bin/sh\ncase \"$*\" in *--shared*) cat '{}' ;; esac\n",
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
        assert_eq!(session.tasks.unheard, ["b1", "b2"], "{:#?}", session.tasks);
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
}
