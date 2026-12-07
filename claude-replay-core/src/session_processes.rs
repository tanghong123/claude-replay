//! **Which sessions a live process runs now** (#s889): one bounded look at this computer's agent
//! processes, which answers for a session, by its agent and native id, whether a process runs it
//! now — [`Liveness::Alive`] with each such process's pid and start, [`Liveness::Ended`], or
//! [`Liveness::Unknown`]. Made for agent-metrics, whose agent badge stays bound to a session
//! while that session's process is alive (agent-metrics #s1752, #s1754); it reads the processes
//! through the probes the monitor's scan reads them through ([`crate::probe`]) and believes a
//! Claude record by the monitor's own rule ([`crate::claude_registry`]).
//!
//! What ties a process to a session:
//! - **Claude Code**: the process's own record, `<claude home>/sessions/<pid>.json`, verified
//!   against that pid and its start; the home is the process's `CLAUDE_CONFIG_DIR`, else the
//!   default one. A record carrying `parkedJobId` (#s294) ties its process to NO session: its pane
//!   shows Claude Code's background-session view for as long as the process lives, and the job's
//!   own engine, a process with a record of its own, runs the session the conversation moved to.
//! - **Codex**: a rollout the process holds open (`lsof`), named by the id in its head.
//! - Any other agent: nothing, so its sessions are always unknown.
//!
//! **Ended is earned.** A Claude session reads ended only when the look saw every Claude process
//! this user runs and tied each one: the process table, the processes' starts and their
//! environments all answered, and no Claude process went untied. One Claude process the look
//! could not tie — a client too old to write a record, one in its first seconds before it writes
//! it, a home given as a relative path, a record that did not verify — leaves every Claude
//! session it did not find running unknown, since that process could be running it; the sessions
//! it did find stay alive. A Codex session is alive or unknown, never ended: which Codex
//! processes run a session without holding its rollout open (an app-server holds several
//! threads) has not been measured.
//!
//! Known limits: a process is an agent's by its executable's name (`claude`, `codex`), as the
//! monitor knows one, so a Claude Code run under another executable (an npm install run by
//! `node`) is not seen; a process of another user is not this user's; and a look is a snapshot,
//! so a process started after it read the process table is not in it.

use crate::claude_registry;
use crate::probe::{self, ClaudeHome};
use crate::Agent;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// One process running a session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionProcess {
    pub pid: u32,
    /// When the process started, as `ps -o lstart=` prints it in the C locale and UTC, its words
    /// joined by single spaces (`Mon Dec 7 08:04:12 2026`): with the pid, what tells this process
    /// from a later one given the same pid. Claude Code records its own start in this form.
    pub start: String,
}

/// Whether a session runs in a live process now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Liveness {
    /// At least one live process runs it: each one, by pid.
    Alive(Vec<SessionProcess>),
    /// No live process runs it.
    Ended,
    /// The look cannot say: a probe gave no answer, a process of its agent could not be tied to
    /// a session, or its agent is one the look does not read.
    Unknown,
}

/// One look at which sessions this computer's agent processes run ([`SessionProcesses::scan`]).
#[derive(Debug, Clone, Default)]
pub struct SessionProcesses {
    running: HashMap<(Agent, String), Vec<SessionProcess>>,
    /// The agents every one of whose processes this look tied, so a session of theirs it did not
    /// find running has ended.
    every_process_tied: HashSet<Agent>,
}

/// A probe by its arguments and environment, answering as [`probe::run_bounded_env`] does.
type RunProbe<'a> = dyn Fn(&[&str], &[(&str, &str)]) -> Option<String> + 'a;

/// What a look runs and reads, so a test can give it the probes' text.
struct Look<'a> {
    run: &'a RunProbe<'a>,
    is_file: &'a dyn Fn(&str) -> bool,
    default_claude_home: &'a Path,
    uid: u32,
}

impl SessionProcesses {
    /// Look at this computer's processes now: at most four bounded probes (`ps` for the process
    /// table, then for the agents' starts and environments, and `lsof` for Codex's open
    /// rollouts), each given up on after [`probe::SCAN_PROBE_LIMIT`], plus each Claude process's
    /// record. Offline, and reads no transcript but the head of a rollout Codex holds open.
    pub fn scan() -> Self {
        let run = |args: &[&str], env: &[(&str, &str)]| {
            probe::run_bounded_env(args, env, probe::SCAN_PROBE_LIMIT)
        };
        // SAFETY: geteuid has no preconditions and only reads this process's effective UID.
        let uid = unsafe { libc::geteuid() };
        Self::look(&Look {
            run: &run,
            is_file: &|path| Path::new(path).is_file(),
            default_claude_home: &crate::claude_discover::claude_home(),
            uid,
        })
    }

    /// Whether `session`, a session of `agent` by its native id, runs in a live process.
    pub fn liveness(&self, agent: Agent, session: &str) -> Liveness {
        match self.running.get(&(agent, session.to_string())) {
            Some(processes) => Liveness::Alive(processes.clone()),
            None if self.every_process_tied.contains(&agent) => Liveness::Ended,
            None => Liveness::Unknown,
        }
    }

    /// Every session this look found running, with the processes that run it, in no order.
    pub fn running(&self) -> impl Iterator<Item = (Agent, &str, &[SessionProcess])> {
        self.running
            .iter()
            .map(|((agent, session), processes)| (*agent, session.as_str(), processes.as_slice()))
    }

    fn look(look: &Look) -> Self {
        let mut found = Self::default();
        let Some(table) = (look.run)(&["ps", "-axo", "pid=,command="], &[]) else {
            return found;
        };
        let mut rows = 0;
        let mut agents: Vec<(u32, Agent, &str)> = Vec::new();
        for line in table.lines() {
            let Some((pid, argv)) = line.trim_start().split_once(' ') else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            rows += 1;
            let exe = probe::exe_path(argv, look.is_file);
            if let Some(agent) = agent_of(exe.rsplit('/').next().unwrap_or("")) {
                agents.push((pid, agent, argv));
            }
        }
        // A table with no process in it (not even the one reading it) is no answer.
        if rows == 0 {
            return found;
        }
        if agents.is_empty() {
            found.every_process_tied.insert(Agent::CLAUDE);
            return found;
        }
        let pids = join(agents.iter().map(|(pid, ..)| *pid));
        let Some(starts) = (look.run)(
            &claude_registry::starts_argv(&pids),
            &claude_registry::STARTS_ENV,
        )
        .map(|text| claude_registry::parse_process_starts(&text, look.uid)) else {
            return found;
        };
        // A process `ps -p` no longer lists has gone since the table was read, and one of another
        // user is not this user's: neither runs a session here.
        let mine = |of: Agent| -> Vec<(u32, &str)> {
            agents
                .iter()
                .filter(|(pid, agent, _)| *agent == of && starts.contains_key(pid))
                .map(|(pid, _, argv)| (*pid, *argv))
                .collect()
        };
        if found.tie_claude(look, &mine(Agent::CLAUDE), &starts) {
            found.every_process_tied.insert(Agent::CLAUDE);
        }
        found.tie_codex(look, &mine(Agent::CODEX), &starts);
        for processes in found.running.values_mut() {
            processes.sort_by_key(|p| p.pid);
            processes.dedup();
        }
        found
    }

    /// Ties each Claude process to the session its record names; whether every one was tied.
    fn tie_claude(
        &mut self,
        look: &Look,
        claude: &[(u32, &str)],
        starts: &HashMap<u32, String>,
    ) -> bool {
        if claude.is_empty() {
            return true;
        }
        let pids = join(claude.iter().map(|(pid, _)| *pid));
        let Some(env) = (look.run)(&["ps", "eww", "-o", "pid=,command=", "-p", &pids], &[]) else {
            return false;
        };
        let mut homes: HashMap<u32, ClaudeHome> = HashMap::new();
        for line in env.lines() {
            let Some((pid, rest)) = line.trim_start().split_once(' ') else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            if let Some((_, argv)) = claude.iter().find(|(p, _)| *p == pid) {
                homes.insert(pid, probe::claude_home_from_env(rest, argv));
            }
        }
        let mut every_one = true;
        for (pid, _) in claude {
            let start = &starts[pid];
            let home: PathBuf = match homes.get(pid) {
                Some(ClaudeHome::Default) => look.default_claude_home.to_path_buf(),
                Some(ClaudeHome::At(home)) => home.clone(),
                Some(ClaudeHome::Unknown) | None => {
                    every_one = false;
                    continue;
                }
            };
            let record =
                claude_registry::read_record(&home.join("sessions"), *pid, look.uid, Some(start));
            match record {
                Some(record) if record.parked_job.is_some() => {}
                Some(record) => match record.identity.session() {
                    Some(session) => self.add(Agent::CLAUDE, session, *pid, start),
                    None => every_one = false,
                },
                None => every_one = false,
            }
        }
        every_one
    }

    /// Ties each Codex process to the rollouts it holds open.
    fn tie_codex(&mut self, look: &Look, codex: &[(u32, &str)], starts: &HashMap<u32, String>) {
        if codex.is_empty() {
            return;
        }
        let pids = join(codex.iter().map(|(pid, _)| *pid));
        let Some(out) = (look.run)(&probe::lsof_argv(&pids), &[]) else {
            return;
        };
        for (pid, files) in probe::parse_lsof(&out) {
            if !codex.iter().any(|(p, _)| *p == pid) {
                continue;
            }
            for path in files.jsonl.iter().map(Path::new).filter(|p| is_rollout(p)) {
                if let Some(session) =
                    crate::discover::session_id(path).filter(|id| crate::discover::is_uuid(id))
                {
                    self.add(Agent::CODEX, &session, pid, &starts[&pid]);
                }
            }
        }
    }

    fn add(&mut self, agent: Agent, session: &str, pid: u32, start: &str) {
        self.running
            .entry((agent, session.to_string()))
            .or_default()
            .push(SessionProcess {
                pid,
                start: start.to_string(),
            });
    }
}

/// The agent whose processes the look reads, by the executable's exact name. The monitor's scan
/// ignores case; this look must not, since the Claude desktop app's own process is
/// `…/Claude.app/Contents/MacOS/Claude` and runs no session: the app runs each Claude Code session
/// it hosts as a process of the `claude` it ships (`…/Application Support/Claude/claude-code/
/// <version>/…/claude.app/Contents/MacOS/claude`, measured with Claude Code 2.1.335), which writes
/// its record as any `claude` does. Taken for a `claude` with no record, the app left every absent
/// Claude session unknown on a Mac running it.
fn agent_of(exe_base: &str) -> Option<Agent> {
    match exe_base {
        "claude" => Some(Agent::CLAUDE),
        "codex" => Some(Agent::CODEX),
        _ => None,
    }
}

/// A Codex rollout's name: `rollout-…jsonl`.
fn is_rollout(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
}

fn join(pids: impl Iterator<Item = u32>) -> String {
    pids.map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SID: &str = "11111111-2222-4333-8444-555555555555";
    const OTHER: &str = "22222222-2222-4333-8444-555555555555";
    const NEW: &str = "33333333-2222-4333-8444-555555555555";
    const START: &str = "Mon Dec  7 08:04:12 2026";
    /// [`START`] as the look reports it: its words joined by single spaces.
    const START_WORDS: &str = "Mon Dec 7 08:04:12 2026";

    fn uid() -> u32 {
        // SAFETY: geteuid only reads this process's effective UID.
        unsafe { libc::geteuid() }
    }

    /// The text each probe gives, `None` for one that gave no answer.
    #[derive(Clone)]
    struct Probes {
        table: Option<String>,
        starts: Option<String>,
        env: Option<String>,
        lsof: Option<String>,
    }

    impl Probes {
        /// Processes by pid and command line, each started at [`START`] by this user, with an
        /// empty environment; no files open.
        fn of(procs: &[(u32, &str)]) -> Self {
            let mut table = String::from("    1 /sbin/launchd\n");
            let mut starts = String::new();
            let mut env = String::new();
            for (pid, argv) in procs {
                table.push_str(&format!("{pid:>5} {argv}\n"));
                starts.push_str(&format!("{pid:>5} {:>5} {START}\n", uid()));
                env.push_str(&format!("{pid:>5} {argv} HOME=/Users/x TERM=xterm\n"));
            }
            Self {
                table: Some(table),
                starts: Some(starts),
                env: Some(env),
                lsof: Some(String::new()),
            }
        }
    }

    /// A scratch Claude home and Codex store for one case.
    struct World {
        root: PathBuf,
    }

    impl World {
        fn new(case: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "cr-session-processes-{case}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("home/sessions")).unwrap();
            Self { root }
        }

        fn home(&self) -> PathBuf {
            self.root.join("home")
        }

        /// The record Claude Code writes for `pid` in `home`.
        fn record_in(
            &self,
            home: &Path,
            pid: u32,
            session: &str,
            start: &str,
            extra: &[(&str, &str)],
        ) {
            let mut record = json!({
                "pid": pid,
                "sessionId": session,
                "procStart": start,
                "kind": "interactive",
                "entrypoint": "cli",
            });
            for (key, value) in extra {
                record[*key] = json!(value);
            }
            std::fs::create_dir_all(home.join("sessions")).unwrap();
            std::fs::write(
                home.join("sessions").join(format!("{pid}.json")),
                record.to_string(),
            )
            .unwrap();
        }

        fn record(&self, pid: u32, session: &str) {
            self.record_in(&self.home(), pid, session, START, &[]);
        }

        /// A Codex rollout whose head names `session`.
        fn rollout(&self, session: &str) -> PathBuf {
            let dir = self.root.join("codex/sessions/2026/12/07");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("rollout-2026-12-07T08-00-00-{session}.jsonl"));
            let head = json!({
                "timestamp": "2026-12-07T08:00:00.000Z",
                "type": "session_meta",
                "payload": {"id": session, "cwd": "/fixture/project"},
            });
            std::fs::write(&path, format!("{head}\n")).unwrap();
            path
        }

        fn look(&self, probes: &Probes) -> SessionProcesses {
            let run = |args: &[&str], env: &[(&str, &str)]| match args {
                ["ps", "-axo", "pid=,command="] => probes.table.clone(),
                ["ps", "-p", _, "-o", "pid=,uid=,lstart="] => {
                    assert_eq!(env, claude_registry::STARTS_ENV, "the client's form");
                    probes.starts.clone()
                }
                ["ps", "eww", "-o", "pid=,command=", "-p", _] => probes.env.clone(),
                ["lsof", "-n", "-P", "-p", _, "-Fpfn"] => probes.lsof.clone(),
                other => panic!("a probe the look does not run: {other:?}"),
            };
            let home = self.home();
            SessionProcesses::look(&Look {
                run: &run,
                is_file: &|_| true,
                default_claude_home: &home,
                uid: uid(),
            })
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn alive(pids: &[u32]) -> Liveness {
        Liveness::Alive(
            pids.iter()
                .map(|pid| SessionProcess {
                    pid: *pid,
                    start: START_WORDS.into(),
                })
                .collect(),
        )
    }

    #[test]
    fn a_live_record_is_alive_with_its_pid_and_start_and_every_other_session_ended() {
        let world = World::new("live");
        world.record(4242, SID);
        let found = world.look(&Probes::of(&[(
            4242,
            "/opt/homebrew/bin/claude --resume x",
        )]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended);
        assert_eq!(
            found.running().collect::<Vec<_>>(),
            vec![(
                Agent::CLAUDE,
                SID,
                &[SessionProcess {
                    pid: 4242,
                    start: START_WORDS.into()
                }][..]
            )]
        );
    }

    /// A record outlives the process that wrote it when it ends without removing it, and its pid
    /// may come back on another process: neither keeps its session alive.
    #[test]
    fn a_stale_record_keeps_no_session_alive() {
        let world = World::new("stale");
        // Its process has gone: nothing has its pid.
        world.record(4243, SID);
        let found = world.look(&Probes::of(&[]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
        // Its pid went to a process of no agent.
        let found = world.look(&Probes::of(&[(4243, "/bin/sleep 30")]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
        // Its pid went to another Claude, started later, which has not written its own yet: that
        // process runs a session the look cannot name, so no absent session has ended.
        world.record_in(&world.home(), 4243, SID, "Sun Dec  6 01:00:00 2026", &[]);
        let found = world.look(&Probes::of(&[(4243, "claude")]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Unknown);
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Unknown);
    }

    #[test]
    fn an_agent_the_look_cannot_tell_is_unknown() {
        let world = World::new("cannot-tell");
        let found = world.look(&Probes::of(&[]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
        for agent in [
            Agent::QODERWORK,
            Agent::QODER,
            Agent::QWENWORK,
            Agent::ANTIGRAVITY,
        ] {
            assert_eq!(found.liveness(agent, SID), Liveness::Unknown, "{agent:?}");
        }
        assert_eq!(
            found.liveness(Agent::CODEX, SID),
            Liveness::Unknown,
            "a Codex session is never ended, even with no Codex running"
        );
    }

    /// No answer is never an empty answer: a probe that gave nothing makes nothing ended.
    #[test]
    fn a_probe_that_gave_no_answer_is_unknown_never_ended() {
        let world = World::new("no-answer");
        world.record(4242, SID);
        let probes = Probes::of(&[(4242, "claude")]);
        for (what, probes) in [
            (
                "table",
                Probes {
                    table: None,
                    ..probes.clone()
                },
            ),
            (
                "empty table",
                Probes {
                    table: Some(String::new()),
                    ..probes.clone()
                },
            ),
            (
                "starts",
                Probes {
                    starts: None,
                    ..probes.clone()
                },
            ),
            (
                "environments",
                Probes {
                    env: None,
                    ..probes.clone()
                },
            ),
            (
                "this process's environment",
                Probes {
                    env: Some(String::new()),
                    ..probes.clone()
                },
            ),
        ] {
            let found = world.look(&probes);
            assert_eq!(
                found.liveness(Agent::CLAUDE, OTHER),
                Liveness::Unknown,
                "{what}"
            );
            assert_ne!(
                found.liveness(Agent::CLAUDE, SID),
                Liveness::Ended,
                "{what}"
            );
        }
        let found = world.look(&Probes {
            table: None,
            ..Probes::of(&[])
        });
        assert_eq!(
            found.liveness(Agent::CLAUDE, OTHER),
            Liveness::Unknown,
            "with no table, not even an empty machine is known"
        );
    }

    /// One Claude process the look cannot tie leaves the sessions it did not find unknown; the
    /// ones it found stay alive, and Codex is read on its own.
    #[test]
    fn one_untied_claude_process_leaves_absent_sessions_unknown() {
        let world = World::new("untied");
        world.record(4242, SID);
        let rollout = world.rollout(NEW);
        let mut probes = Probes::of(&[
            (4242, "claude"),
            (4250, "claude"),
            (4260, "/usr/local/bin/codex"),
        ]);
        probes.lsof = Some(format!(
            "p4260\nfcwd\nn/fixture/project\nf12\nn{}\nf13\nn/Users/x/.codex/history.jsonl\n",
            rollout.display()
        ));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Unknown);
        assert_eq!(found.liveness(Agent::CODEX, NEW), alive(&[4260]));
        assert_eq!(found.liveness(Agent::CODEX, OTHER), Liveness::Unknown);
        // Its lsof gave no answer: nothing ties a Codex session, and Claude is as it was.
        let found = world.look(&Probes {
            lsof: None,
            ..probes
        });
        assert_eq!(found.liveness(Agent::CODEX, NEW), Liveness::Unknown);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
    }

    /// #s294: a pane whose conversation moved into a background job keeps a record naming the
    /// old session as long as it lives; the job's own engine runs the new one.
    #[test]
    fn a_parked_pane_runs_no_session_of_its_own() {
        let world = World::new("parked");
        world.record_in(
            &world.home(),
            4242,
            SID,
            START,
            &[("parkedJobId", "33333333")],
        );
        world.record_in(&world.home(), 4300, NEW, START, &[("kind", "bg")]);
        let found = world.look(&Probes::of(&[
            (4242, "claude --resume x"),
            (4300, "claude"),
        ]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
        assert_eq!(found.liveness(Agent::CLAUDE, NEW), alive(&[4300]));
    }

    #[test]
    fn every_process_running_a_session_is_reported_by_pid() {
        let world = World::new("two");
        world.record(4300, SID);
        world.record(4242, SID);
        let found = world.look(&Probes::of(&[(4300, "claude"), (4242, "claude")]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242, 4300]));
    }

    /// #s301: each process's record is in its own home, from its environment; a home relative to
    /// a directory the look does not know is no answer.
    #[test]
    fn a_record_is_read_in_the_home_the_process_s_environment_names() {
        let world = World::new("home");
        let account = world.root.join("accounts/second");
        world.record_in(&account, 4242, SID, START, &[]);
        let mut probes = Probes::of(&[(4242, "claude")]);
        probes.env = Some(format!(
            " 4242 claude HOME=/Users/x CLAUDE_CONFIG_DIR={}\n",
            account.display()
        ));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended);
        probes.env = Some(" 4242 claude CLAUDE_CONFIG_DIR=accounts/second\n".into());
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Unknown);
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Unknown);
    }

    /// Another user's Claude is not this user's, and a process that left between the table and
    /// the starts runs nothing.
    #[test]
    fn processes_of_another_user_or_gone_since_the_table_run_nothing_here() {
        let world = World::new("not-ours");
        let mut probes = Probes::of(&[(4242, "claude"), (4250, "claude")]);
        probes.starts = Some(format!(" 4242 {:>5} {START}\n", uid() + 1));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
    }

    /// The executable is known by its whole path, so a helper whose path holds a space and an
    /// agent's name is no agent (#s266).
    #[test]
    fn an_agent_is_known_by_its_executable() {
        let world = World::new("exe");
        let helper = "/Applications/ChatGPT.app/Contents/Frameworks/Codex Framework.framework/Helpers/Codex (Service)";
        // The Claude desktop app's own process runs no session (its sessions are `claude`s).
        let desktop = "/Applications/Claude.app/Contents/MacOS/Claude";
        let probes = Probes::of(&[
            (4242, helper),
            (4250, "/usr/bin/vim claude"),
            (4260, desktop),
        ]);
        let run = |args: &[&str], _: &[(&str, &str)]| match args {
            ["ps", "-axo", ..] => probes.table.clone(),
            other => panic!("no agent runs, so nothing else is asked: {other:?}"),
        };
        let home = world.home();
        let found = SessionProcesses::look(&Look {
            run: &run,
            is_file: &|path| path == helper || path == "/usr/bin/vim" || path == desktop,
            default_claude_home: &home,
            uid: uid(),
        });
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
    }

    /// The look against this machine answers, and never finds a session nobody could run.
    #[test]
    fn a_look_at_this_machine_answers() {
        let found = SessionProcesses::scan();
        assert!(!matches!(
            found.liveness(Agent::CLAUDE, "00000000-0000-4000-8000-000000000000"),
            Liveness::Alive(_)
        ));
    }
}
