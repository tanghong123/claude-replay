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
//!   So the session the pane's record names reads ended while the conversation goes on under the
//!   new one, which a caller follows through the old transcript's `continued-in`. A parked pane
//!   counts as tied only where the look found a session running whose id starts with the job's
//!   eight digits; with no such engine in sight, it could still be running the session itself.
//! - **Codex**: a rollout the process holds open (`lsof`), named by the id in its head.
//! - Any other agent: nothing, so its sessions are always unknown.
//!
//! A process is Claude Code's by its executable, `claude` in any case but the Claude desktop
//! app's own (`…/Claude.app/Contents/MacOS/Claude`, which runs no session: the app runs each
//! session it hosts as a `claude` it ships), or by the script an interpreter runs (`node`,
//! `nodejs`, `bun` or `deno` running a `claude` or Claude Code's `cli.js`: an npm install). One whose
//! first argument is `--chrome-native-host` is Chrome's native messaging host, which runs no
//! session either (#s1159). Codex's is its exact name, `codex`.
//!
//! **Ended is earned.** A Claude session reads ended only when the look saw every Claude process
//! that could be running this user's sessions and tied each one: the process table, the
//! processes' starts (a probe that leaves out the look's own process gave no answer) and their
//! environments all answered, and no Claude process went untied. One Claude process the look
//! could not tie — a client too old to write a record, one in its first seconds before it writes
//! it, a home given as a relative path, a record that did not verify, a start `ps` listed and the
//! look could not read, a parked pane with no engine in sight, one root runs (`sudo` may keep this
//! user's home) — leaves every Claude session it did not find running unknown, since that process
//! could be running it; the sessions it did find stay alive. A look run as root never reads a
//! Claude session ended. A Codex session is alive or unknown, never ended: which Codex processes
//! run a session without holding its rollout open (an app-server holds several threads) has not
//! been measured.
//!
//! Known limits: a process of another user (but root) is not this user's; a look is a snapshot, so
//! a process started after it read the process table is not in it; and the default Claude home is
//! the looking process's (its `CLAUDE_PROJECTS_DIR` or `HOME`), so a process with no
//! `CLAUDE_CONFIG_DIR` whose `HOME` differs is read in the wrong home, finds no record and leaves
//! the sessions unknown.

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

/// The session a process runs in, with the one at the top of it
/// ([`SessionProcesses::current_session_with_root`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentSession {
    pub agent: Agent,
    /// Its own id, in lowercase: what [`SessionProcesses::current_session`] names. In a sub-agent
    /// that is a session of its own, as Antigravity's are, the sub-agent's.
    pub session: String,
    /// The id of the session at the top, in lowercase, where the agent says it: `session` itself in
    /// a top session, another in a sub-agent, and the same one however deep the sub-agent is. `None`
    /// where the agent doesn't say, so it does not mean a top session: Claude Code and Codex never
    /// do.
    pub root: Option<String>,
}

/// Whether a session runs in a live process now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Liveness {
    /// At least one live process runs it: each one, by pid.
    Alive(Vec<SessionProcess>),
    /// No live process runs it.
    Ended,
    /// The look cannot say: a probe gave no answer, a process of its agent could not be tied to
    /// a session, or its agent is one the look never reads ended. [`SessionProcesses::reads_ended`]
    /// tells the last apart from the rest.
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
    /// The looking process's pid: the starts probe always asks for it, so an answer without its
    /// row is no answer.
    me: u32,
}

impl SessionProcesses {
    /// Look at this computer's processes now: at most four bounded probes (`ps` for the process
    /// table, then for the agents' starts and environments, and `lsof` for Codex's open
    /// rollouts), each given up on after [`probe::SCAN_PROBE_LIMIT`], plus each Claude process's
    /// record. Offline, and reads no transcript but the head of a rollout Codex holds open.
    ///
    /// It answers for the sessions of the user it runs as (its effective UID). It usually takes
    /// well under a second, but blocks for as long as its probes take, up to four times the
    /// limit. A probe given up on is not started again in this process while it still runs
    /// ([`probe::probes_given_up`] counts them), and until then every look answers unknown where
    /// that probe was needed.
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
            me: std::process::id(),
        })
    }

    /// Whether `session`, a session of `agent` by its native id (in any case), runs in a live
    /// process.
    pub fn liveness(&self, agent: Agent, session: &str) -> Liveness {
        match self.running.get(&(agent, session.to_ascii_lowercase())) {
            Some(processes) => Liveness::Alive(processes.clone()),
            None if self.every_process_tied.contains(&agent) => Liveness::Ended,
            None => Liveness::Unknown,
        }
    }

    /// Whether a look can read a session of `agent` ended at all: Claude Code's alone, today. A
    /// property of this version, not of one look. For an agent it reads so, [`Liveness::Unknown`]
    /// means this look could not tell: a probe gave no answer, or a process of that agent could
    /// not be tied to a session (a `claude` in its first seconds, before it writes its record),
    /// which a later look usually can. Some last, though: a look run as root never ends a Claude
    /// session, and while root runs a `claude`, or one runs whose record never verifies (a client
    /// too old to write one, a home given as a relative path), every look reads Claude's absent
    /// sessions unknown; a caller that holds such a session alive needs a bound of its own. For
    /// any other agent Unknown is all a session not found running can read, whether or not a
    /// process runs it.
    pub fn reads_ended(agent: Agent) -> bool {
        agent == Agent::CLAUDE
    }

    /// The session this process runs in: the agent and its id, in lowercase, from what that agent
    /// puts in the environment of every command it runs, Claude Code its session's id
    /// (`CLAUDE_CODE_SESSION_ID`), Codex its thread's (`CODEX_THREAD_ID`) and Antigravity its
    /// conversation's (`ANTIGRAVITY_CONVERSATION_ID`; in a sub-agent the sub-agent's own, and
    /// [`Self::current_session_with_root`] says whose it is). `None` where none names a session id
    /// (a uuid): unset, empty, or something else. Claude Code's and Codex's are what
    /// [`Self::liveness`] is asked for; an Antigravity session it always answers unknown.
    ///
    /// One agent started from another's command inherits the other's variable, so where more than
    /// one is set the nearest of those agents up this process's parent chain decides, read with one
    /// bounded `ps`; where that `ps` gives no answer, or none of them is on the chain, it is `None`.
    /// That `ps` blocks for as long as it takes, up to [`probe::SCAN_PROBE_LIMIT`], and one given up
    /// on holds back the next `ps` of any look in this process while it still runs, as
    /// [`Self::scan`]'s does. Where one is set, no probe runs, which trusts every agent between
    /// this process and that one to set its own: an agent that sets none (one not named above, or a
    /// Codex that does not export its thread) passes on its starter's, so a command it runs is
    /// named as its starter's session. A process outlives the command that started it, so a
    /// long-lived one names the session it was started in, whatever that agent runs now.
    ///
    /// Measured (#s898, Claude Code 2.1.337): in a Bash command the variable named the session the
    /// nearest `claude`'s own record names, after the session had been moved between accounts and
    /// compacted. Codex's half is unmeasured here: no Codex ran on the machines measured, so that
    /// its thread's id is what a rollout's head names is agent-metrics' reading, not a test of one.
    ///
    /// Measured for Antigravity (#s1276, its command-line program 1.6.4 on macOS, not its IDE): the
    /// variable names the conversation's folder in its store, for a session, its sub-agent and that
    /// one's own. It runs a command in a sandbox of its own unless it is told otherwise, and there no
    /// `ps` can be run: so an Antigravity started from another agent's command gets `None` inside its
    /// sandbox, and its own session outside it. So does a Claude Code or a Codex started from
    /// Antigravity's command: `None` where it still runs in that sandbox.
    pub fn current_session() -> Option<(Agent, String)> {
        Self::current_session_with_root().map(own_id)
    }

    /// [`Self::current_session`], with the session at the top of it where the agent says that one
    /// too. Antigravity does (`ANTIGRAVITY_ROOT_CONVERSATION_ID`): in a sub-agent it names the
    /// conversation the person has, however many sub-agents are between the two. Claude Code and
    /// Codex don't.
    pub fn current_session_with_root() -> Option<CurrentSession> {
        let run = |args: &[&str], env: &[(&str, &str)]| {
            probe::run_bounded_env(args, env, probe::SCAN_PROBE_LIMIT)
        };
        current_in(
            &|name| std::env::var(name).ok(),
            &run,
            &|path| Path::new(path).is_file(),
            std::process::id(),
        )
    }

    /// The agent and id [`Self::liveness`] answers for the session `transcript` records, in
    /// lowercase: a Claude Code session by its transcript's name, which is its id, and a Codex
    /// session by the id its rollout's head names, read as a look reads a rollout Codex holds
    /// open. `None` for a transcript a look ties to no process of its own: a Claude sub-agent's,
    /// which runs in its root session's process (ask for the root), one whose name or head names
    /// no id, and any other agent's. The agent is [`crate::discover::detect_agent`]'s, which takes
    /// a transcript in Claude's format that no store holds and no head claims for Claude's, so
    /// such a file named by a uuid gets a Claude key no process runs.
    ///
    /// Measured (#s898) over every Claude transcript in one Mac's stores: where a top-level
    /// transcript's first 50 lines name a session (3,256 of 3,267), it is the file's own name; and
    /// each of 18 live `claude` processes' verified records named a session whose transcript bears
    /// that name. A moved conversation's old transcript (`continued-in`) keeps its own id, which
    /// reads ended once the move's job runs the new one.
    pub fn session_of(transcript: &Path) -> Option<(Agent, String)> {
        let agent = crate::discover::detect_agent(transcript);
        if agent == Agent::CLAUDE {
            // `<project>/<root>/subagents/agent-<id>.jsonl`: the folder it sits in, not any folder
            // up its path, which a home may be under.
            let parent = transcript.parent().and_then(Path::file_name);
            if parent.is_some_and(|name| name == "subagents") {
                return None;
            }
            let id = crate::source::stem(transcript)?;
            crate::discover::is_uuid(id).then(|| (agent, id.to_ascii_lowercase()))
        } else if agent == Agent::CODEX {
            codex_session(transcript).map(|id| (agent, id))
        } else {
            None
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
            if let Some(agent) = agent_of(argv, look.is_file) {
                agents.push((pid, agent, argv));
            }
        }
        // A table with no process in it (not even the one reading it) is no answer.
        if rows == 0 {
            return found;
        }
        // Root's look cannot tell which of root's processes run this user's sessions.
        let mut claude_complete = look.uid != 0;
        if agents.is_empty() {
            if claude_complete {
                found.every_process_tied.insert(Agent::CLAUDE);
            }
            return found;
        }
        let pids = join(agents.iter().map(|(pid, ..)| *pid).chain([look.me]));
        let Some(starts) = (look.run)(
            &claude_registry::starts_argv(&pids),
            &claude_registry::STARTS_ENV,
        )
        .map(|text| start_rows(&text)) else {
            return found;
        };
        // The look's own process is running: an answer that does not list it is no answer.
        if !matches!(starts.get(&look.me), Some(Some((owner, _))) if *owner == look.uid) {
            return found;
        }
        let mut claude: Vec<(u32, &str, &str)> = Vec::new();
        let mut codex: Vec<(u32, &str, &str)> = Vec::new();
        for (pid, agent, argv) in &agents {
            let mine = match starts.get(pid) {
                // Gone since the table was read: it runs nothing.
                None => continue,
                Some(Some((owner, start))) if *owner == look.uid => (*pid, *argv, start.as_str()),
                // Listed but not read, or root's (`sudo` may keep this user's home): it could be
                // running any of this user's sessions.
                Some(None) | Some(Some((0, _))) => {
                    if *agent == Agent::CLAUDE {
                        claude_complete = false;
                    }
                    continue;
                }
                // Another user's: not this user's sessions.
                Some(Some(_)) => continue,
            };
            if *agent == Agent::CLAUDE {
                claude.push(mine);
            } else {
                codex.push(mine);
            }
        }
        if found.tie_claude(look, &claude) && claude_complete {
            found.every_process_tied.insert(Agent::CLAUDE);
        }
        found.tie_codex(look, &codex);
        for processes in found.running.values_mut() {
            processes.sort_by_key(|p| p.pid);
            processes.dedup();
        }
        found
    }

    /// Ties each Claude process (pid, command line, start) to the session its record names;
    /// whether every one was tied.
    fn tie_claude(&mut self, look: &Look, claude: &[(u32, &str, &str)]) -> bool {
        if claude.is_empty() {
            return true;
        }
        let pids = join(claude.iter().map(|(pid, ..)| *pid));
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
            if let Some((_, argv, _)) = claude.iter().find(|(p, ..)| *p == pid) {
                homes.insert(pid, probe::claude_home_from_env(rest, argv));
            }
        }
        let mut every_one = true;
        let mut parked_jobs: Vec<String> = Vec::new();
        for (pid, _, start) in claude {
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
                Some(record) if record.parked_job.is_some() => {
                    parked_jobs.extend(record.parked_job);
                }
                Some(record) => match record.identity.session() {
                    Some(session) => self.add(Agent::CLAUDE, session, *pid, start),
                    None => every_one = false,
                },
                None => every_one = false,
            }
        }
        // A parked pane runs no session of its own only where its job's engine runs the session
        // the conversation moved to; with none in sight it could still be running one.
        for job in parked_jobs {
            let job = job.to_ascii_lowercase();
            every_one &= self
                .running
                .keys()
                .any(|(agent, session)| *agent == Agent::CLAUDE && session.starts_with(&job));
        }
        every_one
    }

    /// Ties each Codex process (pid, command line, start) to the rollouts it holds open.
    fn tie_codex(&mut self, look: &Look, codex: &[(u32, &str, &str)]) {
        if codex.is_empty() {
            return;
        }
        let pids = join(codex.iter().map(|(pid, ..)| *pid));
        let Some(out) = (look.run)(&probe::lsof_argv(&pids), &[]) else {
            return;
        };
        for (pid, files) in probe::parse_lsof(&out) {
            let Some((_, _, start)) = codex.iter().find(|(p, ..)| *p == pid) else {
                continue;
            };
            for path in files.jsonl.iter().map(Path::new).filter(|p| is_rollout(p)) {
                if let Some(session) = codex_session(path) {
                    self.add(Agent::CODEX, &session, pid, start);
                }
            }
        }
    }

    fn add(&mut self, agent: Agent, session: &str, pid: u32, start: &str) {
        self.running
            .entry((agent, session.to_ascii_lowercase()))
            .or_default()
            .push(SessionProcess {
                pid,
                start: start.to_string(),
            });
    }
}

/// The session a Codex rollout belongs to, in lowercase: the id its head names, where that is a
/// uuid. One reading for the look that ties a rollout Codex holds open and for
/// [`SessionProcesses::session_of`], so the two cannot drift.
fn codex_session(rollout: &Path) -> Option<String> {
    crate::discover::session_id(rollout)
        .filter(|id| crate::discover::is_uuid(id))
        .map(|id| id.to_ascii_lowercase())
}

/// The variable Claude Code puts in the environment of the commands it runs: its session's id.
const CLAUDE_SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// The variable Codex puts in the environment of the commands it runs: its thread's id.
const CODEX_THREAD_VAR: &str = "CODEX_THREAD_ID";
/// The variables Antigravity puts in the environment of the commands it runs (#s1276): the id of the
/// conversation the command runs in, a sub-agent's own in a sub-agent, and that of the one at the top.
const ANTIGRAVITY_CONVERSATION_VAR: &str = "ANTIGRAVITY_CONVERSATION_ID";
const ANTIGRAVITY_ROOT_VAR: &str = "ANTIGRAVITY_ROOT_CONVERSATION_ID";

/// [`SessionProcesses::current_session_with_root`] with its reads given: an environment variable by
/// name, the probes, which paths are files, and this process's pid.
fn current_in(
    var: &dyn Fn(&str) -> Option<String>,
    run: &RunProbe<'_>,
    is_file: &dyn Fn(&str) -> bool,
    me: u32,
) -> Option<CurrentSession> {
    let set = |name: &str| {
        var(name)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| crate::discover::is_uuid(value))
    };
    let mut named: Vec<CurrentSession> = [
        (Agent::CLAUDE, CLAUDE_SESSION_VAR, None),
        (Agent::CODEX, CODEX_THREAD_VAR, None),
        (
            Agent::ANTIGRAVITY,
            ANTIGRAVITY_CONVERSATION_VAR,
            Some(ANTIGRAVITY_ROOT_VAR),
        ),
    ]
    .into_iter()
    .filter_map(|(agent, own, root)| {
        Some(CurrentSession {
            agent,
            session: set(own)?,
            root: root.and_then(set),
        })
    })
    .collect();
    if named.len() > 1 {
        let of_these = |agent| named.iter().any(|session| session.agent == agent);
        let nearest = nearest_agent(run, is_file, me, &of_these)?;
        named.retain(|session| session.agent == nearest);
    }
    named.pop()
}

/// What [`SessionProcesses::current_session`] says of the answer: the session's own id, never the
/// top one's.
fn own_id(current: CurrentSession) -> (Agent, String) {
    (current.agent, current.session)
}

/// The agent nearest `me` up its parent chain, among `of_these`, from one `ps`; `None` where the
/// `ps` gives no answer, its table leaves `me` out, or none of them is on the chain.
fn nearest_agent(
    run: &RunProbe<'_>,
    is_file: &dyn Fn(&str) -> bool,
    me: u32,
    of_these: &dyn Fn(Agent) -> bool,
) -> Option<Agent> {
    let table = run(&["ps", "-axo", "pid=,ppid=,command="], &[])?;
    let mut parents: HashMap<u32, (u32, &str)> = HashMap::new();
    for line in table.lines() {
        // `ps` right-aligns its numbers: a column ends at the first space after its digits.
        let Some((pid, rest)) = line.trim_start().split_once(' ') else {
            continue;
        };
        let Some((ppid, argv)) = rest.trim_start().split_once(' ') else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) else {
            continue;
        };
        parents.insert(pid, (ppid, argv));
    }
    let (mut pid, _) = *parents.get(&me)?;
    // A chain is short; a table caught mid-change could loop.
    for _ in 0..64 {
        let (parent, argv) = parents.get(&pid)?;
        let agent = agent_of(argv, is_file).or_else(|| antigravity(argv, is_file));
        if let Some(agent) = agent.filter(|&agent| of_these(agent)) {
            return Some(agent);
        }
        if *parent == 0 || *parent == pid {
            return None;
        }
        pid = *parent;
    }
    None
}

/// The first argument of a Claude Code that Chrome started as the native messaging host of the
/// Claude in Chrome extension (#s1159, measured with 2.1.354: `…/bin/claude --chrome-native-host`,
/// Chrome its parent). It runs no session and writes no record, and it lives as long as Chrome
/// keeps it: taken for a `claude` with no record, it left every absent Claude session unknown.
const CHROME_HOST_FLAG: &str = "--chrome-native-host";

/// The agent a process (its command line, as `ps` joins it) is, among those the look reads.
///
/// Claude Code is an executable named `claude` in any case (a case-blind file system runs it
/// as `Claude` too), but for the Claude desktop app's own process,
/// `…/Claude.app/Contents/MacOS/Claude`, which runs no session: the app runs each Claude Code
/// session it hosts as a process of the `claude` it ships (`…/Application Support/Claude/
/// claude-code/<version>/…/claude.app/Contents/MacOS/claude`, measured with Claude Code 2.1.335),
/// which writes its record as any `claude` does. Taken for a `claude` with no record, the app left
/// every absent Claude session unknown on a Mac running it. Claude Code installed by npm runs as
/// its interpreter (`node /opt/homebrew/bin/claude …`), so a `node`, `bun` or `deno` whose script
/// is a `claude` or Claude Code's `cli.js` is Claude's too. Codex is an executable named `codex`.
///
/// Nor is a Claude Code started as Chrome's native messaging host ([`CHROME_HOST_FLAG`]).
fn agent_of(argv: &str, is_file: &dyn Fn(&str) -> bool) -> Option<Agent> {
    let exe = probe::exe_path(argv, is_file);
    let base = exe.rsplit('/').next().unwrap_or("");
    if base == "codex" {
        return Some(Agent::CODEX);
    }
    if base.eq_ignore_ascii_case("claude") {
        let args = argv.trim_start().get(exe.len()..).unwrap_or("");
        let host = args.split_whitespace().next() == Some(CHROME_HOST_FLAG);
        return (!host && !exe.ends_with(".app/Contents/MacOS/Claude")).then_some(Agent::CLAUDE);
    }
    if matches!(base, "node" | "nodejs" | "bun" | "deno") {
        // `exe_path` reads from the line's first word, so its length counts from there. The script
        // is one of the first words that is no flag: a flag's value may come before it
        // (`node -r ./preload.js …/cli.js`). A word naming `claude` that is the script's own
        // argument instead only leaves this user's sessions unknown.
        let rest = argv.trim_start().get(exe.len()..).unwrap_or("");
        let words: Vec<&str> = rest.split_whitespace().collect();
        let script = words
            .iter()
            .enumerate()
            .filter(|(_, word)| !word.starts_with('-'))
            .take(3)
            .find(|(_, word)| {
                let name = word.rsplit('/').next().unwrap_or("");
                name.eq_ignore_ascii_case("claude") || word.contains("claude-code/cli.")
            });
        if let Some((at, _)) = script {
            let host = words.get(at + 1) == Some(&CHROME_HOST_FLAG);
            return (!host).then_some(Agent::CLAUDE);
        }
    }
    None
}

/// Antigravity, where a command line runs its command-line program: `agy`, or `antigravity`, the name
/// of the program Homebrew's `agy` script runs in its place. Its IDE is not measured. Apart from
/// [`agent_of`], whose agents are the ones a look ties to sessions: a look can't tie Antigravity's.
fn antigravity(argv: &str, is_file: &dyn Fn(&str) -> bool) -> Option<Agent> {
    let exe = probe::exe_path(argv, is_file);
    let base = exe.rsplit('/').next().unwrap_or("");
    matches!(base, "agy" | "antigravity").then_some(Agent::ANTIGRAVITY)
}

/// The starts probe's rows by pid: the owner's UID and the start, or `None` for a row `ps` listed
/// and the look could not read.
fn start_rows(text: &str) -> HashMap<u32, Option<(u32, String)>> {
    let mut rows = HashMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(Ok(pid)) = words.next().map(str::parse::<u32>) else {
            continue;
        };
        let owner = words.next().and_then(|w| w.parse::<u32>().ok());
        let start = words.collect::<Vec<_>>().join(" ");
        rows.insert(pid, owner.filter(|_| !start.is_empty()).map(|o| (o, start)));
    }
    rows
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

    // Each holds letters: in digits alone an id in capitals is the same id, and a row about case checks
    // nothing.
    const SID: &str = "1111abcd-2222-4333-8444-555555555555";
    const OTHER: &str = "2222abcd-2222-4333-8444-555555555555";
    const NEW: &str = "3333abcd-2222-4333-8444-555555555555";
    const ROOT: &str = "4444abcd-2222-4333-8444-555555555555";
    const START: &str = "Mon Dec  7 08:04:12 2026";
    /// [`START`] as the look reports it: its words joined by single spaces.
    const START_WORDS: &str = "Mon Dec 7 08:04:12 2026";

    /// The looking process's pid in every case.
    const ME: u32 = 999;

    fn uid() -> u32 {
        // SAFETY: geteuid only reads this process's effective UID.
        unsafe { libc::geteuid() }
    }

    /// The starts probe's row for the look's own process.
    fn me_row() -> String {
        format!("{ME:>5} {:>5} {START}\n", uid())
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
        /// empty environment; no files open. The starts probe lists the look's own process too.
        fn of(procs: &[(u32, &str)]) -> Self {
            let mut table = String::from("    1 /sbin/launchd\n");
            let mut starts = me_row();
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
            self.look_as(probes, uid())
        }

        /// A look run as `look_uid`.
        fn look_as(&self, probes: &Probes, look_uid: u32) -> SessionProcesses {
            let run = |args: &[&str], env: &[(&str, &str)]| match args {
                ["ps", "-axo", "pid=,command="] => probes.table.clone(),
                ["ps", "-p", pids, "-o", "pid=,uid=,lstart="] => {
                    assert_eq!(env, claude_registry::STARTS_ENV, "the client's form");
                    assert!(
                        pids.split(',').any(|pid| pid == ME.to_string()),
                        "the look asks for its own start: {pids}"
                    );
                    probes.starts.clone()
                }
                ["ps", "eww", "-o", "pid=,command=", "-p", _] => probes.env.clone(),
                ["lsof", "-n", "-P", "-p", _, "-Fpfn"] => probes.lsof.clone(),
                other => panic!("a probe the look does not run: {other:?}"),
            };
            let home = self.home();
            // A path is a file where it has no space in it, so a path joined back from words
            // (#s266) never names one here.
            SessionProcesses::look(&Look {
                run: &run,
                is_file: &|path| !path.contains(' '),
                default_claude_home: &home,
                uid: look_uid,
                me: ME,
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
        assert_eq!(
            found.liveness(Agent::CLAUDE, &SID.to_uppercase()),
            alive(&[4242]),
            "an id is asked about in any case"
        );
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
        // A look that tied every process ends exactly the agents `reads_ended` names, a new
        // agent's included (#s898): one that found none, and one that found a process and tied it.
        world.record(4242, OTHER);
        let tied = world.look(&Probes::of(&[(4242, "claude")]));
        assert!(matches!(
            tied.liveness(Agent::CLAUDE, OTHER),
            Liveness::Alive(_)
        ));
        for look in [&found, &tied] {
            for adapter in crate::adapters() {
                let agent = adapter.agent();
                assert_eq!(
                    look.liveness(agent, SID) == Liveness::Ended,
                    SessionProcesses::reads_ended(agent),
                    "{agent:?}"
                );
            }
        }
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
            // A `ps` that finished and printed nothing (a usage error, a signal): read as an
            // answer, every Claude process would have gone and every session ended.
            (
                "empty starts",
                Probes {
                    starts: Some(String::new()),
                    ..probes.clone()
                },
            ),
            (
                "starts without the look's own row",
                Probes {
                    starts: Some(format!(" 4242 {:>5} {START}\n", uid())),
                    ..probes.clone()
                },
            ),
            (
                "a start the look cannot read",
                Probes {
                    starts: Some(format!("{} 4242 {:>5}\n", me_row(), uid())),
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
            &[("parkedJobId", &NEW[..8])],
        );
        world.record_in(&world.home(), 4300, NEW, START, &[("kind", "bg")]);
        let found = world.look(&Probes::of(&[
            (4242, "claude --resume x"),
            (4300, "claude"),
        ]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
        assert_eq!(found.liveness(Agent::CLAUDE, NEW), alive(&[4300]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended);
        // With the job's engine out of sight (gone, or a `claude` that has not yet written its record),
        // the pane could still be running the session itself: nothing absent has ended.
        let found = world.look(&Probes::of(&[(4242, "claude --resume x")]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Unknown);
        assert_eq!(found.liveness(Agent::CLAUDE, NEW), Liveness::Unknown);
        // A `parkedJobId` that is no job's eight digits is no field, as in the monitor: an
        // ordinary pane, running the session it names.
        world.record_in(&world.home(), 4242, SID, START, &[("parkedJobId", "")]);
        let found = world.look(&Probes::of(&[(4242, "claude --resume x")]));
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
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
        probes.starts = Some(format!("{} 4242 {:>5} {START}\n", me_row(), uid() + 1));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
    }

    /// Root is no other user: `sudo claude` may keep this user's home and run one of its
    /// sessions. And a look run as root cannot tell its own processes from the user's.
    #[test]
    fn root_s_claude_and_a_look_as_root_end_nothing() {
        let world = World::new("root");
        world.record(4242, SID);
        let mut probes = Probes::of(&[(4242, "claude"), (4250, "claude")]);
        probes.starts = Some(format!(
            "{} 4242 {:>5} {START}\n 4250     0 {START}\n",
            me_row(),
            uid()
        ));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Unknown);
        let found = world.look_as(&Probes::of(&[]), 0);
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Unknown);
    }

    /// Claude Code installed by npm runs as its interpreter, and a case-blind file system runs it
    /// as `Claude` too: each is a Claude process, tied by its record or leaving absent sessions
    /// unknown.
    #[test]
    fn claude_code_run_by_its_interpreter_or_in_another_case_is_claude() {
        let world = World::new("interpreter");
        for argv in [
            "node /opt/homebrew/bin/claude --resume x",
            "/usr/local/bin/node --no-warnings /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            "bun /Users/x/.bun/bin/claude",
            "nodejs /usr/bin/claude",
            "node -r ./preload.js /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js",
            "/Users/x/.local/bin/Claude",
        ] {
            let found = world.look(&Probes::of(&[(4242, argv)]));
            assert_eq!(
                found.liveness(Agent::CLAUDE, OTHER),
                Liveness::Unknown,
                "{argv}: no record, so it could be running any session"
            );
            world.record(4242, SID);
            let found = world.look(&Probes::of(&[(4242, argv)]));
            assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]), "{argv}");
            assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended, "{argv}");
            std::fs::remove_file(world.home().join("sessions/4242.json")).unwrap();
        }
        // An interpreter running anything else is no agent.
        let found = world.look(&Probes::of(&[(
            4242,
            "node /srv/app/claude-notes.js --port 8080 /srv/app/data",
        )]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended);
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
            me: ME,
        });
        assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended);
    }

    /// #s1159: Claude Code as Chrome's native messaging host runs no session and writes no record,
    /// so it leaves no absent session unknown. Only the flag as the first argument says so.
    #[test]
    fn claude_code_as_chrome_s_native_host_runs_no_session() {
        let world = World::new("native-host");
        world.record(4242, SID);
        for host in [
            "/Users/x/.local/bin/claude --chrome-native-host",
            "node /opt/homebrew/bin/claude --chrome-native-host",
            "node --no-warnings /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js --chrome-native-host",
        ] {
            let found = world.look(&Probes::of(&[(4242, "claude"), (4250, host)]));
            assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]), "{host}");
            assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended, "{host}");
            // On its own it is no Claude process at all.
            let found = world.look(&Probes::of(&[(4250, host)]));
            assert_eq!(found.liveness(Agent::CLAUDE, SID), Liveness::Ended, "{host}");
        }
        // A session whose prompt names the flag, or a longer flag, with no record of its own: it
        // could be running any session.
        for argv in [
            "/Users/x/.local/bin/claude -p what is --chrome-native-host",
            "/Users/x/.local/bin/claude --chrome-native-host-log x",
            "node /opt/homebrew/bin/claude -p what is --chrome-native-host",
            "node --chrome-native-host /opt/homebrew/bin/claude",
        ] {
            let found = world.look(&Probes::of(&[(4242, "claude"), (4250, argv)]));
            assert_eq!(
                found.liveness(Agent::CLAUDE, OTHER),
                Liveness::Unknown,
                "{argv}"
            );
        }
    }

    /// The parent chain probe's text: (pid, parent, command line) rows, padded as `ps` pads them.
    fn chain(rows: &[(u32, u32, &str)]) -> String {
        let mut text = String::from("    1     0 /sbin/launchd\n");
        for (pid, ppid, argv) in rows {
            text.push_str(&format!("{pid:>5} {ppid:>5} {argv}\n"));
        }
        text
    }

    /// `current_in` over these variables and this chain, no path with a space being a file: its answer,
    /// and whether it ran the probe.
    fn current_with_root(
        vars: &[(&str, &str)],
        table: Option<String>,
    ) -> (Option<CurrentSession>, bool) {
        current_where(vars, table, &|path| !path.contains(' '))
    }

    /// [`current_with_root`] with which paths are files.
    fn current_where(
        vars: &[(&str, &str)],
        table: Option<String>,
        is_file: &dyn Fn(&str) -> bool,
    ) -> (Option<CurrentSession>, bool) {
        let asked = std::cell::Cell::new(false);
        let run = |args: &[&str], env: &[(&str, &str)]| {
            assert_eq!(args, ["ps", "-axo", "pid=,ppid=,command="]);
            assert!(env.is_empty());
            asked.set(true);
            table.clone()
        };
        let var = |name: &str| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        };
        let answer = current_in(&var, &run, is_file, ME);
        (answer, asked.get())
    }

    /// The agent and id alone, for the agents that say no root.
    fn current(vars: &[(&str, &str)], table: Option<String>) -> (Option<(Agent, String)>, bool) {
        let (answer, asked) = current_with_root(vars, table);
        let answer = answer.map(|current| {
            assert_eq!(current.root, None, "{:?} says no root", current.agent);
            own_id(current)
        });
        (answer, asked)
    }

    /// #s898: the session a command runs in is what its agent put in its environment; where one
    /// agent was started from the other's command, the nearest agent up the chain decides.
    #[test]
    fn the_current_session_is_the_nearest_agents() {
        let claude = || Some((Agent::CLAUDE, SID.to_string()));
        let codex = || Some((Agent::CODEX, NEW.to_string()));
        // One variable answers alone, with no probe, in lowercase; an empty one is none.
        assert_eq!(current(&[], None), (None, false));
        assert_eq!(
            current(&[("CLAUDE_CODE_SESSION_ID", SID)], None),
            (claude(), false)
        );
        let upper = NEW.to_uppercase();
        assert_eq!(
            current(&[("CODEX_THREAD_ID", &upper)], None),
            (codex(), false)
        );
        assert_eq!(
            current(
                &[("CLAUDE_CODE_SESSION_ID", ""), ("CODEX_THREAD_ID", NEW)],
                None
            ),
            (codex(), false)
        );
        // A value is a session id only as a uuid, padding aside.
        assert_eq!(
            current(
                &[("CLAUDE_CODE_SESSION_ID", "test"), ("CODEX_THREAD_ID", NEW)],
                None
            ),
            (codex(), false)
        );
        assert_eq!(
            current(&[("CLAUDE_CODE_SESSION_ID", "sess-1")], None),
            (None, false)
        );
        let padded = format!(" {SID}\n");
        assert_eq!(
            current(&[("CLAUDE_CODE_SESSION_ID", &padded)], None),
            (claude(), false)
        );
        let both = [("CLAUDE_CODE_SESSION_ID", SID), ("CODEX_THREAD_ID", NEW)];
        // Codex started from Claude's Bash: a command Codex runs is Codex's.
        let codex_in_claude = chain(&[
            (500, 1, "/opt/homebrew/bin/claude --resume x"),
            (600, 500, "/bin/zsh -c codex exec 'run the tests'"),
            (700, 600, "/opt/homebrew/bin/codex exec run the tests"),
            (800, 700, "/bin/bash -lc agent-metrics badge"),
            (ME, 800, "/usr/local/bin/agent-metrics badge"),
        ]);
        assert_eq!(current(&both, Some(codex_in_claude)), (codex(), true));
        // Claude started from Codex's shell, an npm install among them.
        for claude_argv in [
            "/Users/x/.local/bin/claude -p review",
            "node /opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/cli.js -p review",
        ] {
            let claude_in_codex = chain(&[
                (500, 1, "/opt/homebrew/bin/codex"),
                (600, 500, "/bin/zsh -lc claude -p review"),
                (700, 600, claude_argv),
                (800, 700, "/bin/bash -c agent-metrics badge"),
                (ME, 800, "/usr/local/bin/agent-metrics badge"),
            ]);
            assert_eq!(current(&both, Some(claude_in_codex)), (claude(), true));
        }
        // Where the chain cannot say, nothing: no answer, a table without this process, a chain
        // with no agent on it, and a chain that loops.
        assert_eq!(current(&both, None), (None, true));
        let without_me = chain(&[(500, 1, "/opt/homebrew/bin/claude")]);
        assert_eq!(current(&both, Some(without_me)), (None, true));
        let shells = chain(&[(800, 1, "/bin/zsh"), (ME, 800, "/usr/local/bin/x")]);
        assert_eq!(current(&both, Some(shells)), (None, true));
        let loop_ = chain(&[
            (800, 801, "/bin/zsh"),
            (801, 800, "/bin/sh"),
            (ME, 800, "x"),
        ]);
        assert_eq!(current(&both, Some(loop_)), (None, true));
    }

    /// Antigravity's program as `ps` shows it under Homebrew's `agy` script, which runs it in its place.
    const AGY: &str = "/opt/homebrew/Caskroom/antigravity-cli/1.6.4,46/antigravity -p review";

    /// #s1276: an Antigravity session is named by its own variable, a sub-agent's with the
    /// conversation at the top, and no probe runs: in Antigravity's sandbox none could.
    #[test]
    fn an_antigravity_session_is_named_with_the_one_at_its_top() {
        let own = "ANTIGRAVITY_CONVERSATION_ID";
        let top = "ANTIGRAVITY_ROOT_CONVERSATION_ID";
        let named = |session: &str, root: Option<&str>| {
            Some(CurrentSession {
                agent: Agent::ANTIGRAVITY,
                session: session.to_string(),
                root: root.map(str::to_string),
            })
        };
        let (upper, upper_top) = (NEW.to_uppercase(), SID.to_uppercase());
        for (vars, want) in [
            // The session itself, then a sub-agent, whose own is the nearer one. A sub-agent's
            // sub-agent has the same two: its own, and the one at the top.
            (vec![(own, SID), (top, SID)], named(SID, Some(SID))),
            (vec![(own, NEW), (top, SID)], named(NEW, Some(SID))),
            (vec![(own, &upper), (top, SID)], named(NEW, Some(SID))),
            (vec![(own, NEW), (top, &upper_top)], named(NEW, Some(SID))),
            // Where it doesn't say the top one, neither do we.
            (vec![(own, NEW)], named(NEW, None)),
            (vec![(own, NEW), (top, "")], named(NEW, None)),
            (vec![(own, NEW), (top, "main")], named(NEW, None)),
            // The top one alone names no session: which one runs the command isn't said.
            (vec![(top, SID)], None),
            (vec![(own, "conversation-1"), (top, SID)], None),
            (vec![("ANTIGRAVITY_AGENT", "1")], None),
        ] {
            assert_eq!(current_with_root(&vars, None), (want, false), "{vars:?}");
        }
        // Its own id is what the plain answer names, in a sub-agent too.
        let (sub_agent, _) = current_with_root(&[(own, NEW), (top, SID)], None);
        assert_eq!(
            sub_agent.map(own_id),
            Some((Agent::ANTIGRAVITY, NEW.to_string()))
        );
    }

    /// #s1276: Antigravity started from Claude Code's or Codex's command, and either of them from
    /// Antigravity's: the nearest one decides, and the root goes with Antigravity's own id alone.
    #[test]
    fn the_nearest_agent_decides_where_antigravity_is_one_of_them() {
        let claude = ("/opt/homebrew/bin/claude --resume x", Agent::CLAUDE, SID);
        let codex = ("/opt/homebrew/bin/codex exec review", Agent::CODEX, NEW);
        let agy = |argv| (argv, Agent::ANTIGRAVITY, OTHER);
        let vars = [
            ("CLAUDE_CODE_SESSION_ID", SID),
            ("CODEX_THREAD_ID", NEW),
            ("ANTIGRAVITY_CONVERSATION_ID", OTHER),
            ("ANTIGRAVITY_ROOT_CONVERSATION_ID", ROOT),
        ];
        let without = |name: &str| -> Vec<(&str, &str)> {
            let left = vars.iter().filter(|(var, _)| !var.starts_with(name));
            left.copied().collect()
        };
        let under = |outer: &str, inner: &str| {
            chain(&[
                (500, 1, outer),
                (600, 500, "/bin/zsh -c agy -p 'ask claude and codex'"),
                (650, 600, "timeout 280 agy -p review"),
                (700, 650, inner),
                (800, 700, "/bin/bash -c git commit -m x"),
                (ME, 800, "/usr/local/bin/agent-metrics commit-hook"),
            ])
        };
        for (outer, inner, set) in [
            (claude, agy(AGY), without("CODEX")),
            (claude, agy("/home/x/.local/bin/agy"), without("CODEX")),
            (codex, agy(AGY), without("CLAUDE")),
            (agy(AGY), claude, without("CODEX")),
            (agy(AGY), codex, without("CLAUDE")),
            // All three are set, the third by one that is on the chain no more.
            (claude, agy(AGY), vars.to_vec()),
            (codex, agy(AGY), vars.to_vec()),
            (agy(AGY), claude, vars.to_vec()),
            (agy(AGY), codex, vars.to_vec()),
        ] {
            let (argv, agent, id) = inner;
            let root = (agent == Agent::ANTIGRAVITY).then(|| ROOT.to_string());
            let session = id.to_string();
            let want = Some(CurrentSession {
                agent,
                session,
                root,
            });
            let table = under(outer.0, argv);
            assert_eq!(
                current_with_root(&set, Some(table)),
                (want, true),
                "{argv} under {}: {set:?}",
                outer.0
            );
        }
        // Where the chain can't say, nothing: no answer, as in Antigravity's sandbox, and none of
        // them on the chain. A program that only bears its name in a path or an argument isn't it.
        let set = without("CODEX");
        assert_eq!(current_with_root(&set, None), (None, true));
        for other in [
            "/bin/zsh",
            "/Applications/antigravity/bin/server --agy",
            "/usr/bin/python3 /home/x/bin/antigravity",
            // Its IDE, not measured.
            "/Applications/Antigravity.app/Contents/MacOS/Antigravity",
        ] {
            let table = under("/bin/zsh -l", other);
            assert_eq!(
                current_with_root(&set, Some(table)),
                (None, true),
                "{other}"
            );
        }
        // Its program is known in a folder with a space in its name too.
        let spaced = "/Volumes/My Disk/antigravity-cli/antigravity";
        let table = under(claude.0, &format!("{spaced} -p review"));
        let (answer, _) = current_where(&set, Some(table), &|path| path == spaced);
        assert_eq!(
            answer.map(own_id),
            Some((Agent::ANTIGRAVITY, OTHER.to_string()))
        );
    }

    /// #s1276: the public answers themselves, over a real environment: this test's binary run again with
    /// Antigravity's variables alone, which asks no `ps`.
    #[test]
    fn the_public_answers_name_an_antigravity_sub_agent() {
        if std::env::var_os("SAY_CURRENT_SESSION").is_some() {
            let plain = SessionProcesses::current_session();
            let with_root = SessionProcesses::current_session_with_root();
            println!("said {plain:?} {with_root:?}");
            return;
        }
        let name = "session_processes::tests::the_public_answers_name_an_antigravity_sub_agent";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("SAY_CURRENT_SESSION", "1")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env("ANTIGRAVITY_CONVERSATION_ID", NEW)
            .env("ANTIGRAVITY_ROOT_CONVERSATION_ID", ROOT)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        let session = CurrentSession {
            agent: Agent::ANTIGRAVITY,
            session: NEW.to_string(),
            root: Some(ROOT.to_string()),
        };
        let want = format!(
            "said {:?} {:?}",
            Some(own_id(session.clone())),
            Some(session)
        );
        assert!(said.contains(&want), "{want}\n{said}");
    }

    /// An agent on the chain that set no variable passes on its starter's, whether one is set or
    /// two (#s1276): Claude Code's and Codex's answers are what they were before Antigravity's
    /// program was known.
    #[test]
    fn an_antigravity_that_names_no_session_is_passed_over() {
        let both = [("CLAUDE_CODE_SESSION_ID", SID), ("CODEX_THREAD_ID", NEW)];
        let table = chain(&[
            (400, 1, "/opt/homebrew/bin/claude"),
            (500, 400, "/opt/homebrew/bin/codex"),
            (600, 500, AGY),
            (ME, 600, "/usr/local/bin/agent-metrics commit-hook"),
        ]);
        let codex = Some((Agent::CODEX, NEW.to_string()));
        assert_eq!(current(&both, Some(table)), (codex, true));
    }

    /// #s1276: a look ties no Antigravity process, and reads nobody's session by one: it is neither
    /// a Codex nor an untied `claude`.
    #[test]
    fn an_antigravity_process_changes_nothing_a_look_answers() {
        let world = World::new("antigravity");
        world.record(4242, SID);
        let rollout = world.rollout(NEW);
        let mut probes = Probes::of(&[(4242, "claude"), (4250, AGY), (4251, "agy")]);
        // Even one that reads a Codex rollout is no Codex.
        let files = |pid: u32| format!("p{pid}\nf12\nn{}\n", rollout.display());
        probes.lsof = Some(files(4250) + &files(4251));
        let found = world.look(&probes);
        assert_eq!(found.liveness(Agent::CLAUDE, SID), alive(&[4242]));
        assert_eq!(found.liveness(Agent::CLAUDE, OTHER), Liveness::Ended);
        for agent in [Agent::CODEX, Agent::ANTIGRAVITY] {
            assert_eq!(found.liveness(agent, NEW), Liveness::Unknown, "{agent:?}");
        }
        assert_eq!(found.running().count(), 1);
    }

    /// Claude Code as Chrome's native messaging host (#s1159), as a binary and as an npm install.
    const CHROME_HOSTS: [&str; 2] = [
        "/Users/x/.local/bin/claude --chrome-native-host",
        "node /opt/homebrew/bin/claude --chrome-native-host",
    ];

    /// #s1172: Chrome's native messaging host runs no session, so the walk up the parent chain
    /// goes on past it to the agent above, a real claude or a Codex.
    #[test]
    fn a_chrome_native_host_on_the_chain_is_passed_over() {
        let both = [("CLAUDE_CODE_SESSION_ID", SID), ("CODEX_THREAD_ID", NEW)];
        for host in CHROME_HOSTS {
            for (above, want) in [
                ("/opt/homebrew/bin/claude --resume x", (Agent::CLAUDE, SID)),
                ("/opt/homebrew/bin/codex", (Agent::CODEX, NEW)),
            ] {
                let table = chain(&[
                    (500, 1, above),
                    (600, 500, host),
                    (800, 600, "/bin/zsh -c agent-metrics badge"),
                    (ME, 800, "/usr/local/bin/agent-metrics badge"),
                ]);
                assert_eq!(
                    current(&both, Some(table)),
                    (Some((want.0, want.1.to_string())), true),
                    "{host} under {above}"
                );
            }
        }
    }

    /// #s1172: with no agent above it, the host is not taken for one.
    #[test]
    fn a_chrome_native_host_with_no_agent_above_it_names_no_session() {
        let both = [("CLAUDE_CODE_SESSION_ID", SID), ("CODEX_THREAD_ID", NEW)];
        for host in CHROME_HOSTS {
            let table = chain(&[
                (500, 1, "/opt/google/chrome/chrome"),
                (600, 500, host),
                (800, 600, "/bin/zsh -c agent-metrics badge"),
                (ME, 800, "/usr/local/bin/agent-metrics badge"),
            ]);
            assert_eq!(current(&both, Some(table)), (None, true), "{host}");
        }
    }

    /// #s898: the key a transcript names is the one a look answers by, for a Claude transcript (by
    /// its name, the session its process's record names) and a Codex rollout (by its head, as the
    /// look reads the rollout Codex holds open); none for what no process of its own runs.
    #[test]
    fn a_transcript_names_the_key_a_look_answers_by() {
        let world = World::new("session-of");
        let project = world.root.join("claude/projects/-fixture-project");
        std::fs::create_dir_all(project.join(SID).join("subagents")).unwrap();
        let line = |session: &str| {
            json!({
                "type": "user",
                "sessionId": session,
                "uuid": "u1",
                "timestamp": "2026-12-07T08:00:00.000Z",
                "message": {"role": "user", "content": "fixture"},
            })
            .to_string()
                + "\n"
        };
        let transcript = project.join(format!("{SID}.jsonl"));
        std::fs::write(&transcript, line(SID)).unwrap();
        // A sub-agent runs in its root's process and carries its root's id; a file not named by a
        // session names none.
        let sub = project
            .join(SID)
            .join("subagents/agent-a1b2c3d4e5f6a7b8.jsonl");
        std::fs::write(&sub, line(SID)).unwrap();
        // One named like a session is still a sub-agent by the folder it sits in...
        let sub_named = project.join(SID).join(format!("subagents/{NEW}.jsonl"));
        std::fs::write(&sub_named, line(SID)).unwrap();
        // ...and a session in a home under a folder of that name is still a session.
        let homed = world
            .root
            .join("subagents/.claude/projects/-fixture-project")
            .join(format!("{OTHER}.jsonl"));
        std::fs::create_dir_all(homed.parent().unwrap()).unwrap();
        std::fs::write(&homed, line(OTHER)).unwrap();
        let unnamed = project.join("notes.jsonl");
        std::fs::write(&unnamed, line(SID)).unwrap();
        // A Codex rollout, one whose head names its id in capitals, and one naming none.
        let rollout = world.rollout(NEW);
        let shouting = world.rollout(&OTHER.to_uppercase());
        let headless = world.root.join("codex/sessions/2026/12/07/rollout-2026-12-07T09-00-00-44444444-2222-4333-8444-555555555555.jsonl");
        std::fs::write(
            &headless,
            "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/fixture\"}}\n",
        )
        .unwrap();

        assert_eq!(
            SessionProcesses::session_of(&transcript),
            Some((Agent::CLAUDE, SID.to_string()))
        );
        assert_eq!(
            SessionProcesses::session_of(&rollout),
            Some((Agent::CODEX, NEW.to_string()))
        );
        assert_eq!(
            SessionProcesses::session_of(&shouting),
            Some((Agent::CODEX, OTHER.to_string()))
        );
        assert_eq!(
            SessionProcesses::session_of(&homed),
            Some((Agent::CLAUDE, OTHER.to_string()))
        );
        for none in [&sub, &sub_named, &unnamed, &headless] {
            assert_eq!(
                SessionProcesses::session_of(none),
                None,
                "{}",
                none.display()
            );
        }

        // The look ties each process to that very key.
        world.record(4242, SID);
        let mut probes = Probes::of(&[(4242, "claude"), (4260, "/usr/local/bin/codex")]);
        probes.lsof = Some(format!(
            "p4260\nfcwd\nn/fixture/project\nf12\nn{}\nf13\nn{}\n",
            rollout.display(),
            shouting.display()
        ));
        let found = world.look(&probes);
        for (path, pid) in [(&transcript, 4242), (&rollout, 4260), (&shouting, 4260)] {
            let (agent, id) = SessionProcesses::session_of(path).unwrap();
            assert_eq!(
                found.liveness(agent, &id),
                alive(&[pid]),
                "{}",
                path.display()
            );
        }
    }

    /// The look against this machine answers, and never finds a session nobody could run. It
    /// reads this machine's processes and their records, so it is for a person to run.
    #[test]
    #[ignore = "reads this machine's processes and Claude records"]
    fn a_look_at_this_machine_answers() {
        let found = SessionProcesses::scan();
        assert!(!matches!(
            found.liveness(Agent::CLAUDE, "00000000-0000-4000-8000-000000000000"),
            Liveness::Alive(_)
        ));
        // Run from an agent's command, the session that agent runs is alive. An Antigravity one is
        // named and never tied.
        let current = SessionProcesses::current_session();
        if let Some((agent, id)) = current.filter(|(agent, _)| *agent != Agent::ANTIGRAVITY) {
            assert!(
                matches!(found.liveness(agent, &id), Liveness::Alive(_)),
                "{agent:?}"
            );
        }
    }
}
