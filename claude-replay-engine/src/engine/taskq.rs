//! **`taskq` transcript decoding** — turning a shared work queue's CLI traffic into the
//! engine's own [`TaskOp`] vocabulary, for any agent whose transcript records a shell call
//! and its output.
//!
//! `taskq` (the `agentdev:taskq` skill) is a repo-rooted, cross-agent work queue —
//! `tasks/*.json` at the git root — that exists because the native `TaskCreate`/`TaskUpdate`
//! tools are harness-private and absent from some builds. A session that manages its work
//! through it therefore renders an EMPTY task panel while doing everything in a queue the
//! transcript records in full. Measured on the session that motivated this: 47 creates,
//! 36 claims, 45 dones, 14 logs, and a panel showing nothing.
//!
//! This module lives in the ENGINE, not in an agent family, because nothing in it is any
//! agent's: it reads `taskq`'s own contract — a `##taskq/v1 {json}` audit line printed last
//! on stdout, and the `--subject`/`--description`/`--active-form` flags on the command that
//! printed it. An adapter supplies two things and gets the ops: a stable per-call id, and
//! the two halves of one shell call.
//!
//! ```text
//! // at the tool CALL, where the command line is visible:
//! for op in taskq_create_ops(call_id, command) { … }
//! // at the tool RESULT, where the records are:
//! for op in taskq_ops(call_id, stdout) { … }
//! ```
//!
//! Both halves are needed because they carry different things — the record has the id, and
//! the command has the description WHOLE, where the record carries it to 8192 characters (taskq rev 5)
//! and every other text to 120 characters. The command loses where the shell rewrote its
//! text (`--description "$D"`): the record then has the only copy. An adapter that wires only
//! the result half still gets correctly-titled tasks with their briefs to 8192 characters.
//!
//! The two halves also say which calls LOST their records (#s1053): the call states the
//! mutations it runs ([`TaskOp::TaskqExpect`]), the result the records it holds
//! ([`TaskOp::TaskqHeard`]), and the fold names a call whose result came back short
//! ([`TaskList::unheard`]), for the panel side to read the queue's journal (#s1051).
//!
//! Wired for Claude Code (and so QoderWork, which delegates to that family) and for Codex.

use crate::engine::tasks::{LostCall, TaskItem, TaskList, TaskOp};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The `taskq` audit-record sentinel (agentdev `docs/taskq-DESIGN.md` §9). A mutating
/// `taskq` command prints one such line per mutation as the LAST line of its stdout, and the
/// harness captures that into the transcript — so the queue's history is already in every
/// transcript, in a form designed to be extracted. The sentinel carries no quotes,
/// backslashes or non-ASCII precisely so it survives JSON string escaping verbatim.
pub const TASKQ_SENTINEL: &str = "##taskq/v1";

/// Split a shell command into words, honouring the three quoting forms a `taskq` invocation
/// actually uses: double quotes, single quotes, and backslash-escapes (including the
/// line-continuation `\<newline>` these multi-line calls are written with).
///
/// Deliberately not a shell: no expansion, no substitution, no operator parsing. It exists to
/// recover the literal text of a `--description` argument, and anything it cannot read
/// literally it leaves alone — a wrong description is worse than none. So each word says
/// whether the shell would have rewritten it first ([`Word::expanded`]).
fn shell_words(cmd: &str) -> (Vec<Word>, bool) {
    let mut out = Vec::new();
    let (mut cur, mut has, mut expanded) = (String::new(), false, false);
    let mut chars = cmd.chars().peekable();
    let (mut dq, mut sq) = (false, false);
    while let Some(c) = chars.next() {
        match c {
            '\\' if !sq => match chars.next() {
                Some('\n') => {} // line continuation: joins, adds nothing
                Some(n) => {
                    cur.push(n);
                    has = true;
                }
                None => {}
            },
            '"' if !sq => {
                dq = !dq;
                has = true;
            }
            '\'' if !dq => {
                sq = !sq;
                has = true;
            }
            c if c.is_whitespace() && !dq && !sq => {
                if has {
                    out.push(Word {
                        text: std::mem::take(&mut cur),
                        expanded: std::mem::take(&mut expanded),
                    });
                    has = false;
                }
            }
            c => {
                // Outside single quotes the shell rewrites a backtick, and a `$` that starts a
                // parameter, a substitution or an arithmetic expansion. A `$` before a space,
                // a closing quote or the end is a dollar sign, and `\$` came through the arm
                // above as text.
                if !sq
                    && (c == '`'
                        || c == '$' && chars.peek().is_some_and(|&n| starts_expansion(n, dq)))
                {
                    expanded = true;
                }
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(Word {
            text: cur,
            expanded,
        });
    }
    (out, !dq && !sq)
}

/// One word of a shell command as [`shell_words`] reads it.
struct Word {
    /// The word with its quoting taken off.
    text: String,
    /// Whether the shell rewrote part of it before the program saw it: a `$` that starts an
    /// expansion, or a backtick, outside single quotes and not escaped (#s1053). `"$D"`,
    /// `"Intro: $D"` and `"built at `date`"` are; `'Intro: $D'` and `"costs \$5"` are not.
    /// The text of such a word is not what taskq received, so it is never recorded as if it
    /// were: the record, which taskq printed after the shell was done, has the real text.
    expanded: bool,
}

/// Whether `$` followed by `next` starts an expansion: a name (`$D`, `$1`), `${…}`, `$(…)`,
/// one of the special parameters, or, outside double quotes, `$'…'` and `$"…"`.
fn starts_expansion(next: char, in_double_quotes: bool) -> bool {
    next.is_ascii_alphanumeric()
        || matches!(
            next,
            '_' | '{' | '(' | '@' | '*' | '#' | '?' | '$' | '!' | '-'
        )
        || !in_double_quotes && matches!(next, '\'' | '"')
}

/// One `taskq` subcommand recovered from a Bash command line: its verb, the task id when the
/// verb takes one, and the `--subject`/`--description`/`--active-form` values it was given.
#[derive(Default)]
struct TaskqCall {
    verb: String,
    task: String,
    subject: String,
    description: String,
    active_form: String,
    /// `update --status <s>`; empty for the verbs that imply their own.
    status: String,
    /// `--dry-run`, `--help` or `-h`: taskq says what it would do, or how, changes nothing and
    /// prints no record (#s1053, #s1051).
    dry_run: bool,
}

/// The flags of taskq's mutating verbs that take no value (from `taskq <verb> --help`, taskq as
/// of 2026-11-19); every other flag, and `-m`, takes the word after it. A flag taskq adds later
/// without a value reads as one that takes it, which costs at most the field after it, as every
/// flag did before #s609.
const VALUELESS: &[&str] = &[
    "--any",
    "--dry-run",
    "--fifo",
    "--force",
    "--force-new",
    "--help",
    "--here",
    "--init",
    "--json",
    "--landing-lock",
    "--local",
    "--lock",
    "--new",
    "--next",
    "--no-accept",
    "--no-checks",
    "--retire",
    "--shared",
    "--skip-checks",
    "--steal",
    "--stranded",
    "--top-level",
    "--unwait",
    "--user",
    "--yes",
];

/// The `taskq` calls in one Bash command, in order — subject, description, active form.
///
/// The COMMAND has a create's text whole, where its record cuts the description at 8192 characters and
/// carried none before taskq rev 5, which is why this reads both halves. Pairing is by ORDINAL
/// within the one Bash call: the k-th `create` in the command produced the k-th create record
/// in its output. Verified across the motivating session — 31 batched calls, every one
/// matching in count.
///
/// The `create` must be TASKQ's: it is counted only when the immediately preceding word is the
/// taskq program itself. A shell block routinely mixes tools — the motivating session ran
/// `a1 repo create`, `gh issue create` and `gh pr create` in blocks that also mention taskq —
/// and a whole-command "does it say taskq" guard admitted all three, inventing three tasks and
/// leaving one stuck in-progress by shifting every later ordinal. The program word is matched
/// by BASENAME, so `taskq`, `$TQ`, `"$TQ"` and an absolute path to the script all count.
fn taskq_calls(cmd: &str) -> Vec<TaskqCall> {
    let (words, balanced) = shell_words(cmd);
    // Unclosed quoting means the tokenization is WRONG, not merely incomplete, and a wrong
    // draft is worse than none: it lands under another task's id and takes that task's row
    // with it. Measured on the migration that filed this repo's queue — a heredoc body
    // containing "It's" flipped the single-quote state, hiding the second `create` boundary,
    // so one draft was recovered where two were written; it paired with the FIRST record and
    // task #10 never appeared at all. Returning nothing costs a description, which the
    // record's own stub and `queue_tasks` both cover.
    if !balanced {
        return Vec::new();
    }
    let is_taskq = |w: &Word| {
        let base = w.text.rsplit('/').next().unwrap_or(&w.text);
        base == "taskq" || base == "$TQ" || base == "${TQ}"
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        // The verb must be TASKQ's — the word before it is the program itself.
        if i == 0 || !is_taskq(&words[i - 1]) {
            i += 1;
            continue;
        }
        let verb = words[i].text.clone();
        // `create`/`update` for the TEXT a record carries cut, and the state verbs for the
        // status a record carries but may never have reached the transcript — a mutation
        // whose stdout was piped or redirected loses its record, and the skill's rule against
        // that is a rule agents break. Measured on the session that reported it: 17 `done`
        // commands, every one of them piped, 6 records surviving.
        if !matches!(
            verb.as_str(),
            "create" | "update" | "done" | "claim" | "release" | "stop"
        ) {
            i += 1;
            continue;
        }
        let mut call = TaskqCall {
            verb,
            ..Default::default()
        };
        i += 1;
        // Every verb but `create` takes the id positionally, before its flags. An id the shell
        // supplied (`taskq done "$T"`) names no task this transcript can see, and no task id
        // starts with a dash: `taskq claim -h` asked for help, and once stood up a row named
        // `-h` (#s1051).
        if call.verb != "create" && i < words.len() && !words[i].text.starts_with('-') {
            if !words[i].expanded {
                call.task = words[i].text.clone();
            }
            i += 1;
        }
        while i < words.len()
            && (words[i].text.starts_with("--") || matches!(words[i].text.as_str(), "-m" | "-h"))
        {
            let flag = words[i].text.as_str();
            if matches!(flag, "-h" | "--help") {
                call.dry_run = true;
                i += 1;
                continue;
            }
            // `stop`'s directions take no value; `--retire` closes a lock as cancelled.
            if matches!(flag, "--cancel" | "--release" | "--retire") {
                call.status = if flag == "--release" {
                    "pending"
                } else {
                    "cancelled"
                }
                .into();
                i += 1;
                continue;
            }
            call.dry_run |= flag == "--dry-run";
            // A flag that takes no value is skipped alone, or it would take the next flag as its
            // value and the reading would stop at that flag's value (#s609:
            // `create --top-level --subject X` lost its subject and description). So is a flag
            // written with its value in the same word (`--type=bug`).
            if VALUELESS.contains(&flag) || flag.contains('=') {
                i += 1;
                continue;
            }
            if i + 1 >= words.len() {
                break;
            }
            // A value the shell rewrote is not the text taskq received (#s1053): `$D` in the
            // panel where the brief belongs was observed on two unrelated sessions (2026-08-30),
            // and `"Intro: $D"` kept it there after a whole-value check dropped the first form.
            // Empty is the honest answer from the command; the record has the real text.
            let value = if words[i + 1].expanded {
                String::new()
            } else {
                words[i + 1].text.clone()
            };
            match flag {
                "--subject" => call.subject = value,
                "--description" => call.description = value,
                "--active-form" => call.active_form = value,
                // `update --status`, and `stop`'s two directions.
                "--status" => call.status = value,
                _ => {}
            }
            i += 2;
        }
        out.push(call);
    }
    out
}

/// A task id as a call and a record can both name it, for telling which records a call's
/// result holds (#s1053): the number alone, so `s12`, `#s12` and `12` agree. A command may name
/// a shared task bare where its record prefixes it.
fn task_key(id: &str) -> String {
    id.trim_start_matches(|c: char| !c.is_ascii_digit())
        .to_string()
}

/// A `taskq` task's id as the PANEL must key it — `q` before a repo-tier number.
///
/// Two independent queues share the panel and both number from 1: the harness's own
/// `TaskCreate`/`TaskUpdate` tools, and taskq. Keyed by the bare number they collide, and
/// whichever resolved last owns the row outright. Measured on the session that reported this
/// (115 native creates beside a 34-task taskq queue): 7 of taskq's 34 survived and 27 were
/// wearing a native task's subject.
///
/// The prefix is taskq's own convention, not an invention: a user-tier task is `u12` on every
/// surface taskq has, "so a record is self-describing without its command line" (design §9,
/// rev 4). This extends that to the repo tier, which taskq leaves bare because within taskq
/// there is nothing to disambiguate from. So the panel reads `#27` native, `#q27` taskq repo,
/// `#u12` taskq user.
///
/// Already-prefixed ids pass through: a user-tier record arrives as `u12` and stays that way.
fn queue_id(task: &str) -> String {
    match task.as_bytes().first() {
        Some(b) if b.is_ascii_digit() => format!("q{task}"),
        _ => task.to_string(),
    }
}

/// The `taskq create` calls in a shell command line, as [`TaskOp::Create`]s awaiting their ids.
///
/// Mirrors the native flow exactly: the create is emitted from the CALL (only L1 sees a tool's
/// input), and the id arrives in the result. The synthetic `tool_use_id` is the shell call's own
/// id plus the create's ordinal, which is what [`taskq_ops`] resolves against — so `call_id`
/// must be the same value the adapter later hands [`taskq_ops`] for that call's output.
///
/// Takes the command LINE, not a tool input: adapters disagree about where it lives
/// (Claude's `input.command` is a string, Codex's is `input.cmd` or an argv array whose
/// `-lc` payload is the script), and unwrapping that is the adapter's job, not this one's.
///
/// Last comes what the call expects to hear back ([`TaskOp::TaskqExpect`], #s1053): a record
/// for each task it names, and one for each create or id-less call, whose task only the record
/// names. [`taskq_ops`] says what the result held, and the fold names the call when its
/// result comes back short.
pub fn taskq_create_ops(call_id: &str, cmd: &str) -> Vec<TaskOp> {
    let mut out = Vec::new();
    let mut nth_create = 0usize;
    let (mut anon, mut creates, mut tasks) = (0u32, 0u32, Vec::new());
    for call in taskq_calls(cmd) {
        // A dry run says what taskq would do: it changes nothing and prints no record.
        if call.dry_run {
            continue;
        }
        if call.task.is_empty() {
            anon += 1;
            creates += u32::from(call.verb == "create");
        } else {
            tasks.push(task_key(&call.task));
        }
        match call.verb.as_str() {
            "create" => {
                out.push(TaskOp::Create {
                    tool_use_id: format!("taskq:{call_id}#{nth_create}"),
                    subject: call.subject,
                    description: call.description,
                    active_form: call.active_form,
                    blocked_by: Vec::new(),
                });
                nth_create += 1;
            }
            // A state verb says what it did, and the COMMAND survives what the record does
            // not: a mutation whose stdout was piped or redirected leaves no record at all.
            // Measured on the session that reported this — 17 `done` commands, all piped, 6
            // records surviving, and 12 tasks the panel therefore showed as pending.
            //
            // Emitted at the CALL, so a record that DID survive lands after it and wins. The
            // residual risk is a command that failed and left no record, whose status is then
            // believed; the following successful retry overrides it, and on the machine that
            // owns the queue `enrich_from_queue` corrects it outright.
            "done" | "claim" | "release" | "stop" if !call.task.is_empty() => {
                let status = match call.verb.as_str() {
                    "done" => "completed",
                    "claim" => "in_progress",
                    // `release` returns it to the pool; `stop` does too unless it cancels.
                    _ if call.status == "cancelled" => "cancelled",
                    _ => "pending",
                };
                out.push(TaskOp::Update {
                    task_id: queue_id(&call.task),
                    status: Some(status.to_string()),
                    subject: None,
                    description: None,
                    active_form: None,
                    add_blocks: Vec::new(),
                    add_blocked_by: Vec::new(),
                });
                // The status is the command's, so the transcript heard of the task at the call
                // (#s1068): stamped with the call line's time (`TaskOp::at`).
                out.push(TaskOp::TaskqSeen {
                    task_id: queue_id(&call.task),
                    at: None,
                });
            }
            // An `update --description` carries the WHOLE new text; the record it prints cuts
            // it at 8192 characters with an ellipsis (taskq rev 5; 120 characters before), so the command
            // is applied here, and the fold keeps it when the record's cut copy lands after.
            // Where the shell rewrote the value, the command says nothing and the record's
            // text stands (#s1053).
            "update" if !call.task.is_empty() => {
                let field = |s: String| (!s.is_empty()).then_some(s);
                let (description, subject, active_form, status) = (
                    field(call.description),
                    field(call.subject),
                    field(call.active_form),
                    field(call.status),
                );
                if description.is_none()
                    && subject.is_none()
                    && active_form.is_none()
                    && status.is_none()
                {
                    continue; // nothing this command says that the panel renders
                }
                let moves = status.is_some();
                out.push(TaskOp::Update {
                    task_id: queue_id(&call.task),
                    // `--status` is read here too. It used to be left to the record, on the
                    // reasoning that the record states the transition — true, and useless
                    // when the record was piped away with the rest of stdout.
                    status,
                    subject,
                    description,
                    active_form,
                    add_blocks: Vec::new(),
                    add_blocked_by: Vec::new(),
                });
                if moves {
                    out.push(TaskOp::TaskqSeen {
                        task_id: queue_id(&call.task),
                        at: None,
                    });
                }
            }
            _ => {}
        }
    }
    if anon > 0 || !tasks.is_empty() {
        out.push(TaskOp::TaskqExpect {
            tool_use_id: call_id.to_string(),
            anon,
            creates,
            tasks,
            at: None,
            background: ends_in_background(cmd),
        });
    }
    out
}

/// Whether a `taskq` call in the command line runs in a job the shell sends to the background
/// (`… &`), whose records it then prints after the call's result came back (#s1051 round 4).
/// Read job by job (#s1076), not off the line's last character, which missed `& disown` after
/// it: a job counts when it holds a `taskq` call that changes something and the shell ends it
/// with a lone `&` ([`jobs`]). So a group sent there whole (`{ …; } &`, `( … ) &`) counts, and
/// so does `a && taskq … &`, which sends the whole list; another job's `&` does not.
fn ends_in_background(cmd: &str) -> bool {
    jobs(cmd)
        .into_iter()
        .any(|(job, background)| background && !taskq_calls(job).is_empty())
}

/// The command line cut into the jobs the shell runs one after another, each with whether the
/// shell sends it to the background (#s1076). A job ends at `;`, a newline or a lone `&` (which
/// sends it there), outside quotes and outside a group, a substitution or a compound command
/// (`( … )`, `{ … }`, `$( … )`, `${ … }`, `if … fi`, `for`/`while`/`until`/`select … done`);
/// `&&` and `||` join commands into one job, as the shell's lists do, and an `&` in a redirect
/// (`2>&1`, `<&`, `|&`, `&>`) ends nothing. A reserved word counts only where a command starts,
/// as the shell reads it: `taskq done` closes no loop. Like [`shell_words`], no shell: a
/// heredoc's body is read as commands, a quote inside a substitution inside double quotes is
/// not told apart, and a `case` is not followed (its patterns' `)` close nothing it opened).
fn jobs(cmd: &str) -> Vec<(&str, bool)> {
    let b = cmd.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut depth, mut i) = (0usize, 0usize, 0usize);
    let (mut sq, mut dq) = (false, false);
    // Whether a command may start here, the one place a reserved word is one.
    let mut head = true;
    // Every place the line is cut is an ASCII byte, so each slice ends on a character boundary.
    while i < b.len() {
        let c = b[i];
        if sq {
            sq = c != b'\'';
        } else if c == b'\\' {
            i += 1; // the next byte is taken as it is
            head = false;
        } else if dq {
            dq = c != b'"';
        } else {
            match c {
                b'\'' => (sq, head) = (true, false),
                b'"' => (dq, head) = (true, false),
                b' ' | b'\t' => {}
                b'(' | b'{' => (depth, head) = (depth + 1, true),
                b')' | b'}' => (depth, head) = (depth.saturating_sub(1), false),
                // A word where a command starts: a reserved word opens or closes a compound
                // command, and says whether a command may follow it.
                b'a'..=b'z' if head => {
                    let end = (i..b.len())
                        .find(|&j| !b[j].is_ascii_lowercase())
                        .unwrap_or(b.len());
                    let whole = b
                        .get(end)
                        .is_none_or(|&e| e.is_ascii_whitespace() || b";&|()".contains(&e));
                    head = false;
                    match if whole { &cmd[i..end] } else { "" } {
                        "if" | "while" | "until" => (depth, head) = (depth + 1, true),
                        "for" | "select" => depth += 1,
                        "then" | "do" | "else" | "elif" => head = true,
                        "fi" | "done" => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    i = end - 1; // lowercase letters alone: nothing skipped is special
                }
                b';' | b'\n' | b'&' | b'|' => {
                    head = true;
                    if depth > 0 {
                    } else if matches!(c, b'&' | b'|') && b.get(i + 1) == Some(&c) {
                        i += 1;
                    } else if c == b'&'
                        && (b.get(i + 1) == Some(&b'>')
                            || i > 0 && matches!(b[i - 1], b'>' | b'<' | b'|'))
                    {
                    } else if c != b'|' {
                        out.push((&cmd[start..i], c == b'&'));
                        start = i + 1;
                    }
                }
                _ => head = false,
            }
        }
        i += 1;
    }
    out.push((&cmd[start..], false));
    out
}

/// Task ops carried by a shell tool's RESULT, from `taskq` records.
///
/// The queue this reads is not the harness's. `taskq` is a repo-rooted, cross-agent work queue
/// (`tasks/*.json` at the git root) that exists because the native `TaskCreate`/`TaskUpdate`
/// tools are harness-private and absent from some builds — the sessions using it therefore
/// render an EMPTY task panel while doing all their work through a queue the transcript
/// records in full. Measured on the session that motivated this: 47 creates, 36 claims, 45
/// dones, 14 logs, and a panel showing nothing.
///
/// Every record becomes ONE op, and the mapping is deliberately onto the vocabulary the fold
/// already has rather than a new one — the ops are the same ops:
///
/// * `create` → a [`TaskOp::Resolve`] for the draft the COMMAND side emitted
///   ([`taskq_create_ops`]), paired by ordinal within the same Bash call. The two halves are
///   read because they carry different things: the record has the id, and the command has the
///   description whole, where the record cuts it at 8192 characters (taskq rev 5; before it, a create's
///   record carried none).
/// * `claim`/`done`/`cancel`/`release`/`update` → [`TaskOp::Update`], with the status taken
///   from `changes.status.to` — the record states the transition rather than implying it — and
///   the text an `update` record states, with or without a status (#s1053).
/// * `log` → a no-op here: a progress note changes no field the panel shows, and mapping it to
///   an `Update` would be recording a change that did not happen.
/// * `archive`/`delete`/`renumber` → left alone for now; they mean "leave the list", which the
///   append-only fold cannot express (the same reason `Snapshot` exists for `TodoWrite`).
///
/// Last comes what the result held ([`TaskOp::TaskqHeard`], #s1053): the task each record
/// names, except a record no counted verb prints (a `log`, an `evidence`; #s1064), which the fold
/// sets against what the call expected.
///
/// Re-seeing a record is HARMLESS and needs no dedupe state, which is what keeps this a
/// per-line decode like every other: `taskq list --with-history` echoes other agents' records
/// into this transcript and the journal's tail can be printed, so the same mutation
/// legitimately appears more than once — but a repeated `Update` sets the same status twice,
/// and an echoed `create` record resolves an ordinal its Bash call never created, which lands
/// nothing at all (`join` returns on an unknown `tool_use_id`).
pub fn taskq_ops(call_id: &str, text: &str) -> Vec<TaskOp> {
    let mut out = Vec::new();
    let mut nth_create = 0usize;
    let (mut heard, mut created) = (Vec::new(), 0u32);
    for line in text.lines() {
        // **The human line, for a create whose record did not survive.** `taskq create`
        // prints `Task #12 created successfully: <subject>` BEFORE its record, so the two
        // have opposite survival profiles: `| tail -1` keeps the record and drops this,
        // `| head -30` keeps this and drops the record. Measured on the reported session: 39
        // such lines, 24 of them in a result whose record was gone — 24 tasks that would
        // otherwise have no row at all, since a draft never learns its id.
        //
        // It stands the row up, titled. It deliberately does NOT resolve a command-side
        // draft: that pairing is by ordinal over create RECORDS, and mixing a second source
        // into it would misalign every later ordinal. The description comes from the queue's
        // own file where that is readable.
        if let Some(rest) = line.strip_prefix("Task #") {
            if let Some((id, subject)) = rest.split_once(" created successfully: ") {
                let numeric = id.strip_prefix('u').unwrap_or(id);
                if !numeric.is_empty() && numeric.bytes().all(|b| b.is_ascii_digit()) {
                    out.push(TaskOp::Update {
                        task_id: queue_id(id),
                        status: Some("pending".to_string()),
                        subject: Some(subject.trim().to_string()).filter(|s| !s.is_empty()),
                        description: None,
                        active_form: None,
                        add_blocks: Vec::new(),
                        add_blocked_by: Vec::new(),
                    });
                }
            }
        }
        // The sentinel must START the line, with no leading whitespace. taskq PRINTS its
        // record (`print(SENTINEL + " " + json)`), so a real one always begins a line;
        // anything indented is a QUOTATION — a doc's code block, a diff's context line, a
        // pretty-printed log — and replaying a quotation as a mutation invents tasks.
        //
        // Measured across every local transcript carrying the sentinel (2026-08-31): 786
        // occurrences at column 0 and 19 indented, and of the 377 distinct record ids seen,
        // exactly ONE appears only indented — `m2k9x1-ab3f`, the sample record printed in
        // `taskq-DESIGN.md` §9. Two unrelated sessions that had merely READ that document
        // were showing its example ("Activity pane: humanize ETA") as a real task. Every
        // indented occurrence of a genuine id also appears at column 0, so nothing real is
        // lost. An earlier `trim_start()` here was leniency with no evidence behind it.
        let Some(rest) = line.strip_prefix(TASKQ_SENTINEL) else {
            continue;
        };
        let Ok(rec) = serde_json::from_str::<Value>(rest.trim()) else {
            continue; // a mangled or truncated line is skipped, never guessed at
        };
        // A record counts toward what the result held, an echo included: the fold sets them
        // against the tasks the call named (#s1053). Only the ops a counted verb prints count
        // (#s1064; taskq 0.83.5's `build_records` calls): `create` and `update` print their
        // own, `claim` prints `claim`, `unwait` (`--unwait` leaves a lock's line) or `wait` (a
        // claim refused on a held lock joins the line), `done` prints `done` or `run` (a
        // recurring task), and `stop` prints `release`, `retire` or `cancel`. Any other record
        // (a `log`, an `evidence`, a `pass`, an `adopt`, an `archive`) is another command's, so
        // it says nothing of a mutation beside it whose record went to `/dev/null`. An op taskq
        // adds later reads as unheard, which costs one journal read; reading it as heard would
        // lose the mutation.
        let counted = matches!(
            rec.get("op").and_then(Value::as_str).unwrap_or_default(),
            "create"
                | "update"
                | "claim"
                | "unwait"
                | "wait"
                | "done"
                | "run"
                | "release"
                | "retire"
                | "cancel"
        );
        let create = rec.get("op").and_then(Value::as_str) == Some("create");
        let task = record_ops(call_id, &rec, &mut nth_create, &mut out);
        if let Some(task) = task.filter(|_| counted) {
            heard.push(task_key(&task));
            created += u32::from(create);
        }
    }
    if !heard.is_empty() {
        out.push(TaskOp::TaskqHeard {
            tool_use_id: call_id.to_string(),
            tasks: heard,
            created,
        });
    }
    out
}

/// One record's ops, onto `out` ([`taskq_ops`] says what each op becomes), and the task it
/// names; `None` for a record not trusted (no record id) or naming no task, which gives none. A
/// create resolves the `nth_create` draft of `call_id` and counts it on. The journal replay
/// ([`recover_from_journal`]) reads its records through here too.
fn record_ops(
    call_id: &str,
    rec: &Value,
    nth_create: &mut usize,
    out: &mut Vec<TaskOp>,
) -> Option<String> {
    let str_of = |k: &str| rec.get(k).and_then(|v| v.as_str()).unwrap_or_default();
    // The record id namespaces the synthetic `tool_use_id` below, so a create always pairs with
    // its OWN resolve. A record without one is not trusted.
    if str_of("rid").is_empty() {
        return None;
    }
    let task = str_of("task");
    if task.is_empty() {
        return None; // nothing to address
    }
    // When the transcript heard of the task (#s1068): the record's own time, which the queue's
    // `updated_at` for the same change carries too. Any record counts, a `log` too.
    if let Some(at) = crate::engine::time::epoch_secs(str_of("ts")) {
        out.push(TaskOp::TaskqSeen {
            task_id: queue_id(task),
            at: Some(at),
        });
    }
    // `changes.<field>.to` — where a record states the value a mutation moved a field TO.
    let to = |field: &str| {
        rec.pointer(&format!("/changes/{field}/to"))
            .and_then(|v| v.as_str())
            .map(String::from)
    };
    match str_of("op") {
        "create" => {
            // rev 5 publishes the description (and active form) a create was given, the
            // description cut at 8192 characters rather than the 120 everything else gets
            // (the active form included). That is the ONLY copy for text the shell ate before the transcript saw it — a
            // `--description "$D"`, a heredoc, a `$(cat …)` — and, since rev 5 also made
            // repo queues machine-local, the only copy at all when the transcript is read
            // anywhere but the machine that owns the checkout.
            //
            // The COMMAND still wins when it produced text: it is unbounded and exact,
            // while this is bounded. The record is the floor, not the authority.
            // The record ALONE is enough to put the task on the list, correctly titled:
            // it names its task, unlike a native "Created task #12". Emitted first so a
            // draft that does exist replaces this stub wholesale (`join` retains the id
            // out and pushes its own item), and so a create whose draft was lost — an
            // echoed record, a `--with-history` tail, a command this decoder would not
            // tokenize — still appears with its subject instead of vanishing.
            out.push(TaskOp::Update {
                task_id: queue_id(task),
                status: to("status"),
                subject: Some(str_of("subject").to_string()).filter(|s| !s.is_empty()),
                description: to("description"),
                active_form: to("activeForm"),
                add_blocks: Vec::new(),
                add_blocked_by: Vec::new(),
            });
            // Then resolve the draft the COMMAND emitted, by ordinal within this call
            // (`taskq_create_ops`) — that draft carries the description whole, where the
            // shell left it alone.
            out.push(TaskOp::Resolve {
                tool_use_id: format!("taskq:{call_id}#{nth_create}"),
                id: Some(queue_id(task)),
            });
            *nth_create += 1;
            // After the resolve, so the marks land on the row the draft became.
            if let Some(op) = lineage(rec, task) {
                out.push(op);
            }
        }
        // Every other state-moving op says where it moved to, so one arm reads them all.
        "claim" | "done" | "cancel" | "release" | "update" => {
            let status = to("status");
            let marks = lineage(rec, task);
            let (description, active_form, renamed) =
                (to("description"), to("activeForm"), to("subject"));
            // An edit of the text alone still reaches the panel (#s1053): for
            // `taskq update 7 --description "$D"` the record has the only copy of the new
            // text, since the command's value is the shell's. A record that moves neither
            // the status nor the text gives only the marks it moved (an
            // `update --follows-up`, #s606).
            if status.is_none()
                && description.is_none()
                && active_form.is_none()
                && renamed.is_none()
            {
                out.extend(marks);
                return Some(task.to_string());
            }
            // The subject comes from the record's TOP-LEVEL field, which every record
            // carries, not from `changes.subject.to`, which appears only when the subject
            // itself was edited. That distinction is load-bearing: an update for a task
            // this transcript never saw created materializes a stub (#125), and for the
            // native tools that stub is necessarily titleless — "Updated task #5 status"
            // says nothing more. A taskq record DOES name its task, so passing the subject
            // on every state op is what keeps a resumed or mid-session view from rendering
            // a row with no content.
            // A rename states its new subject in `changes` as well; either is the subject
            // the task has after this record.
            let subject =
                renamed.or_else(|| Some(str_of("subject").to_string()).filter(|s| !s.is_empty()));
            out.push(TaskOp::Update {
                task_id: queue_id(task),
                status,
                subject,
                // rev 5: an edit publishes its new text at 8192 characters. Before it, the record
                // truncated to 120 and the command was the only full copy. A cut copy
                // never replaces the whole text a command gave (the fold's `cut_of`).
                description,
                active_form,
                add_blocks: Vec::new(),
                add_blocked_by: Vec::new(),
            });
            out.extend(marks);
        }
        _ => {}
    }
    Some(task.to_string())
}

/// The task's two marks as a record states them (#s606), or `None` when it says nothing of
/// them. A `create` flattens a task's metadata into its changes (`"top_level": {"to": true}`,
/// `"follows_up": {"to": "s431"}`); any later op that touched the metadata carries all of it
/// before and after (`"metadata": {"from": {…}, "to": {…}}`), so its `to` is the whole of what
/// the task now holds, and a mark absent from it is a mark the task no longer has. Measured over
/// one session's 400-odd such records: every create carried one mark or the other as a change
/// key, and every update, claim and the rest carried them inside `metadata`. A record echoed
/// later (`--with-history`) states the marks of its own time again, as an echoed status does;
/// the queue file, where this checkout has it, corrects both (`enrich_from_queue`).
fn lineage(rec: &Value, task: &str) -> Option<TaskOp> {
    let flag = |v: Option<&Value>| {
        v.is_some_and(|x| x.as_bool() == Some(true) || x.as_str() == Some("true"))
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_string();
    let changes = rec.get("changes")?;
    let (top_level, follows_up) = if let Some(meta) = changes.pointer("/metadata/to") {
        (flag(meta.get("top_level")), text(meta.get("follows_up")))
    } else if changes.get("top_level").is_some() || changes.get("follows_up").is_some() {
        (
            flag(changes.pointer("/top_level/to")),
            text(changes.pointer("/follows_up/to")),
        )
    } else {
        return None;
    };
    Some(TaskOp::Lineage {
        task_id: queue_id(task),
        top_level,
        // A repo task's id gains the `q` its rows wear, so the mark names a row the page has.
        follows_up: if follows_up.is_empty() {
            follows_up
        } else {
            queue_id(&follows_up)
        },
    })
}

/// The records `session_id` made, out of a `taskq` journal's text (#s1051): one JSON record a
/// line, as the queue's `journal.ndjson` and `taskq history --ndjson` both print them, kept when
/// the record's `session.id` is the session's. A line that is not a record is skipped, never
/// guessed at. The id is looked for in the line before it is parsed, since a shared journal
/// holds every agent's records and one session's are a few of them.
pub fn journal_records(text: &str, session_id: &str) -> Vec<Value> {
    if session_id.is_empty() {
        return Vec::new();
    }
    text.lines()
        .filter(|line| line.contains(session_id))
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .filter(|rec| rec.pointer("/session/id").and_then(Value::as_str) == Some(session_id))
        .collect()
}

/// Put on `list` what the `taskq` calls the transcript lost (`lost`, [`TaskList::unheard`]) did,
/// out of this session's own records in the queues' journals (#s1051), oldest first.
///
/// Each record is placed in the lost call that made it (`placed`), and only those count: a
/// record no lost call made (a script's, a subagent's, which shares the session id) changes
/// nothing, so what the panel shows never turns on whether some other call lost its output. The
/// placed records are replayed into a scratch fold, the same decode a result's records get, and
/// what that builds is laid over `list` by these rules:
/// - a task the list lacks is added whole, its status included: a create whose output was piped
///   away left no row at all;
/// - a row the list has gets text it lacks;
/// - and its status moves to a placed record's when that record is the last of the session's to
///   move the task, and the session's records reached the status the row shows before it: the
///   transcript heard up to there and lost the rest. A later record of the session stands
///   instead (heard, the row already shows it; made out of the transcript's sight, it is not
///   taken). A status the journal never reached stays, since the journal may be older than the
///   transcript (a box that has not fetched, a transcript copied from elsewhere) and has not
///   seen it.
///
/// The list stays in id order.
pub fn recover_from_journal(list: &mut TaskList, records: &[Value], lost: &[LostCall]) {
    use crate::engine::tasks::TaskStatus;
    let mut fold = crate::engine::tasks::TaskFold::default();
    let mut nth_create = 0usize;
    // Each task's statuses as the session's records moved it, in order, and whether a lost
    // call made each.
    let mut moves: Vec<(String, Vec<(TaskStatus, bool)>)> = Vec::new();
    let known: Vec<String> = list.items.iter().map(|t| t.id.clone()).collect();
    for (rec, &placed) in records.iter().zip(&placed(records, lost, &known)) {
        // No draft is waiting under this call id, so a create's resolve lands nothing and its
        // record alone stands the row up, as it does for an echoed record.
        let mut ops = Vec::new();
        record_ops("journal", rec, &mut nth_create, &mut ops);
        for op in &ops {
            if placed {
                fold.apply(op);
            }
            if let TaskOp::Update {
                task_id,
                status: Some(s),
                ..
            } = op
            {
                let step = (TaskStatus::parse(s), placed);
                match moves.iter_mut().find(|(id, _)| id == task_id) {
                    Some((_, seen)) => seen.push(step),
                    None => moves.push((task_id.clone(), vec![step])),
                }
            }
        }
    }
    // A placed record is one the transcript would have heard, at its own time (#s1068).
    for (task, &at) in &fold.snapshot().heard {
        crate::engine::tasks::heard_at(&mut list.heard, task, at);
    }
    let mut added = false;
    for found in &fold.snapshot().items {
        match list.items.iter_mut().find(|t| t.id == found.id) {
            None => {
                list.items.push(found.clone());
                added = true;
            }
            Some(row) => {
                let seen = moves
                    .iter()
                    .find(|(id, _)| id == &row.id)
                    .map(|(_, s)| s.as_slice())
                    .unwrap_or_default();
                if let Some(((last, true), before)) = seen.split_last() {
                    if *last != row.status && before.iter().any(|(s, _)| *s == row.status) {
                        row.status = *last;
                    }
                }
                for (into, from) in [
                    (&mut row.subject, &found.subject),
                    (&mut row.description, &found.description),
                    (&mut row.active_form, &found.active_form),
                ] {
                    if into.is_empty() {
                        *into = from.clone();
                    }
                }
            }
        }
    }
    if added {
        list.sort();
    }
}

/// How many rows of `list` hold a description a `taskq` record cut at 8 KB ([`cut_head`]), which
/// the journal's copy may hold whole (#s1058): what makes the panel read the journals for whole
/// text. A text cut at 120 characters does not: taskq before rev 5 cut every description there,
/// and those journals hold only the cut copy, so a session of that time would read them on every
/// load for nothing. Such a text is still made whole when the journals are read anyway.
///
/// [`cut_head`]: crate::engine::tasks::cut_head
pub fn cut_briefs(list: &TaskList) -> usize {
    list.items
        .iter()
        .filter(|t| crate::engine::tasks::cut_brief(&t.description))
        .count()
}

/// Give each row of `list` that holds a text a `taskq` record cut the whole text, out of
/// `records`, this session's own records in the queues' journals, oldest first (#s1058). A
/// mutation prints its record with a description past 8 KB, and a subject or active form past
/// 120 characters, cut with an ellipsis, and that is the copy a transcript hears; the journal's
/// copy keeps every text whole since taskq 0.83.2 (agentdev#s1791, Hong's choice on #s1052). A
/// cut text takes the latest text of the same field that a record of the same task gives and
/// that runs on past the cut (a create's subject, or `changes.<field>.to`). A journal written
/// before then has only the cut copy, and the row keeps it. Nothing else of the row changes.
pub fn whole_text_from_journal(list: &mut TaskList, records: &[Value]) {
    use crate::engine::tasks::cut_head;
    for row in &mut list.items {
        let id = row.id.clone();
        for (field, text) in [
            ("subject", &mut row.subject),
            ("description", &mut row.description),
            ("activeForm", &mut row.active_form),
        ] {
            let Some(head) = cut_head(text) else {
                continue;
            };
            let whole = records
                .iter()
                .rev()
                .filter(|r| r.get("task").and_then(Value::as_str).map(queue_id) == Some(id.clone()))
                .flat_map(|r| {
                    let named = (field == "subject").then(|| r.get("subject")).flatten();
                    [r.pointer(&format!("/changes/{field}/to")), named]
                })
                .flatten()
                .filter_map(Value::as_str)
                .find(|t| t.len() > head.len() && t.starts_with(head) && cut_head(t).is_none());
            if let Some(whole) = whole {
                *text = whole.to_string();
            }
        }
    }
}

/// How long after a background `taskq create`'s result came back its record may still be written,
/// for [`placed`] (#s1076 review). taskq writes it once it has written the task, seconds after the
/// call, longer where a shared queue is slow to commit. Five minutes is a margin chosen, not
/// measured: room for a slow queue, and a subagent's create half an hour later stays off the call.
/// A create chained after a long job in the same background command (`(cargo test; taskq create
/// …) &`) writes its record later than that, and is not placed: a limit chosen over a wider window
/// (#s1082, `docs/notes/task-panel.md`, Limits).
const BACKGROUND_WRITE_SECS: f64 = 300.0;

/// Which of `records` (the session's, oldest first) the lost `calls` made (#s1051): by time and
/// by task, as the task's design says. A call's records are those made while it ran, from its
/// start to its result's line, with two seconds spare at either end (a record's time is whole
/// seconds): for each task it named, and, when it left room for some (creates, id-less claims),
/// as many records of other tasks as it left room for, the earliest first. A call run in the
/// background ([`LostCall::background`]) prints its records after its result came back, so a
/// task it named that has no record while it ran takes the first one after its start, and the
/// room it left for creates takes the earliest create records no call has taken from its start
/// on, for tasks the panel lacks, once every call has taken what it made while it ran (#s1076:
/// a create names no task); a call run in the
/// foreground that has none made none (taskq refused it), and takes nothing (round 4). A
/// call whose lines carry no time takes the last record of each task it named, the one guess open
/// to it. Nothing else is placed, so a record made after a foreground call (a subagent's, a
/// script's) never counts as the call's. The op is read only for a background create's later
/// record; otherwise time and task tell a call's records from the rest. A task is matched by its
/// number, whichever queue it is in: within one call's run, two queues' tasks of one number are
/// not told apart. `known`: the panel's rows, by id. A background create takes a create record
/// only up to [`BACKGROUND_WRITE_SECS`] after its result came back.
fn placed(records: &[Value], calls: &[LostCall], known: &[String]) -> Vec<bool> {
    let task_of = |r: &Value| {
        r.get("task")
            .and_then(Value::as_str)
            .map(task_key)
            .unwrap_or_default()
    };
    let at_of = |r: &Value| {
        r.get("ts")
            .and_then(Value::as_str)
            .and_then(crate::engine::time::epoch_secs)
    };
    let during = |call: &LostCall, r: &Value| match (call.called, call.returned, at_of(r)) {
        (Some(from), Some(to), Some(at)) => at >= from - 2.0 && at <= to + 2.0,
        _ => false,
    };
    let mut out = vec![false; records.len()];
    // Every call's named tasks first, so a record a call named is never used up as another's
    // unnamed one.
    for call in calls {
        let during = |r: &Value| during(call, r);
        for task in call.tasks.iter().filter(|t| !t.is_empty()) {
            let mine: Vec<usize> = (0..records.len())
                .filter(|&i| task_of(&records[i]) == *task)
                .collect();
            let inside: Vec<usize> = mine
                .iter()
                .copied()
                .filter(|&i| during(&records[i]))
                .collect();
            if !inside.is_empty() {
                for i in inside {
                    out[i] = true;
                }
                continue;
            }
            // A background call's named task has no upper bound in time: `cargo test && taskq
            // done s5 &` may run for an hour, and only a later record of the same task can be
            // mistaken for it (#s1082, `docs/notes/task-panel.md`, Limits).
            let pick = match call.called {
                Some(from) if call.background => mine
                    .iter()
                    .copied()
                    .find(|&i| at_of(&records[i]).is_some_and(|at| at >= from - 2.0)),
                Some(_) => None,
                None => mine.last().copied(),
            };
            if let Some(i) = pick {
                out[i] = true;
            }
        }
    }
    // Then each call's room for `anon` more (a create, an id-less claim, each made one record),
    // from the records no call has taken yet, the earliest first: two calls whose runs overlap
    // (two creates sent together, or two seconds apart) take one record each, not the same one.
    let unnamed = |call: &LostCall, out: &[bool], i: usize| {
        let task = task_of(&records[i]);
        !out[i] && !task.is_empty() && !call.tasks.contains(&task)
    };
    let create = |i: usize| records[i].get("op").and_then(Value::as_str) == Some("create");
    let mut creates_left = Vec::with_capacity(calls.len());
    for call in calls {
        let free: Vec<usize> = (0..records.len())
            .filter(|&i| unnamed(call, &out, i) && during(call, &records[i]))
            .take(call.anon as usize)
            .collect();
        let room = (call.anon as usize - free.len()).min(
            (call.creates as usize).saturating_sub(free.iter().filter(|&&i| create(i)).count()),
        );
        creates_left.push(room);
        for i in free {
            out[i] = true;
        }
    }
    // A create run in the background wrote its record after its result came back (#s1076), so
    // the room its call still has for creates takes the earliest create records no call has
    // taken from its start on, once every call has taken what it made while it ran. Only a
    // create's record, and never one for a task the panel has (`known`): a record the transcript
    // heard in between, or another command's (a subagent's `done`), is not the create's. And
    // only one made within `BACKGROUND_WRITE_SECS` of the call's result: its own record may have
    // been heard through another call (the agent read the command's output file), and a create
    // half an hour later is a subagent's, not this call's (#s1076 review).
    for (call, room) in calls.iter().zip(creates_left) {
        let Some(from) = call.called.filter(|_| call.background && room > 0) else {
            continue;
        };
        let until = call.returned.unwrap_or(from).max(from) + BACKGROUND_WRITE_SECS;
        let later: Vec<usize> = (0..records.len())
            .filter(|&i| {
                unnamed(call, &out, i)
                    && create(i)
                    && !known.contains(&queue_id(&task_of_raw(&records[i])))
                    && at_of(&records[i]).is_some_and(|at| at >= from - 2.0 && at <= until)
            })
            .take(room)
            .collect();
        for i in later {
            out[i] = true;
        }
    }
    out
}

/// The task a record names, as it names it (`s12`, `12`, `u3`); empty where it names none.
fn task_of_raw(record: &Value) -> String {
    record
        .get("task")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The `taskq` QUEUE on disk, for the repository `anchor` sits in — `tasks/*.json` at the git
/// root, plus `tasks/archive/*.json` for tasks that have been archived out of the active set
/// (taskq's own reader does the same, with an active file shadowing an archived one of the
/// same id).
///
/// Discovery-side on purpose: this reads files beside the transcript and is never part of a
/// fold, the same rule `session_tasks`/`session_runs` follow. The fold stays pure over the
/// transcript; what a queue currently says is a fact about now, read where the answer is
/// served.
///
/// The file schema is the one [`task_from_json`](crate::engine::tasks::task_from_json)
/// already parses — `{id, subject, description, activeForm, status, blockedBy}` — because
/// taskq writes the same shape Claude's own task files use.
///
/// `None` when there is no repository above `anchor`, no `tasks/` in it, or nothing parseable
/// there. Never shells out to `git`: it looks for a `.git` ENTRY, which is a directory in a
/// normal clone and a FILE in a worktree or submodule.
pub fn queue_tasks(anchor: &Path) -> Option<TaskList> {
    let root = git_root(anchor)?;
    let dir = root.join("tasks");
    let mut items: Vec<TaskItem> = Vec::new();
    // Archive first, so an active file of the same id overwrites it below.
    for (d, archived) in [(dir.join("archive"), true), (dir.clone(), false)] {
        let Ok(entries) = std::fs::read_dir(&d) else {
            if !archived {
                return None; // no `tasks/` at all — not a queue
            }
            continue;
        };
        for e in entries.flatten() {
            // taskq's own `TASKFILE_RE`: `<n>.json` and nothing else, so `journal.ndjson`
            // and any stray file in the directory are skipped rather than guessed at.
            let name = e.file_name();
            let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Some(mut t) = std::fs::read_to_string(e.path())
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .as_ref()
                .and_then(crate::engine::tasks::task_from_json)
            else {
                continue;
            };
            // These files ARE the repo tier, so they key the same way the records do, and so
            // does the task a repo task follows up.
            t.id = queue_id(&t.id);
            if !t.follows_up.is_empty() {
                t.follows_up = queue_id(&t.follows_up);
            }
            match items.iter_mut().find(|x| x.id == t.id) {
                Some(slot) => *slot = t,
                None => items.push(t),
            }
        }
    }
    (!items.is_empty()).then_some(TaskList {
        items,
        ..TaskList::default()
    })
}

/// The repository root at or above `dir` — the first ancestor holding a `.git` entry.
///
/// Bounded rather than unbounded: a pathological path cannot turn one lookup into an
/// unbounded walk, and no real repository is 64 levels deep. Stops at the filesystem root,
/// NOT at `$HOME` — a checkout under `/opt` or `/srv` is an ordinary case.
///
/// Honours `GIT_CEILING_DIRECTORIES` the way git's own discovery does: the walk stops when it
/// reaches a listed directory, without examining it or anything above. That is not decoration
/// — this workspace points `TMPDIR` at its own `target/` and sets a ceiling there precisely so
/// a fixture under it is outside a repository, exactly as it was in the system temp. Without
/// this, every scratch directory a test builds would sit inside claude-replay and inherit
/// claude-replay's queue.
pub fn git_root(dir: &Path) -> Option<PathBuf> {
    let ceilings: Vec<PathBuf> = std::env::var("GIT_CEILING_DIRECTORIES")
        .unwrap_or_default()
        .split(':')
        .filter(|p| !p.is_empty() && Path::new(p).is_absolute())
        .map(PathBuf::from)
        .collect();
    dir.ancestors()
        .take(64)
        .take_while(|d| !ceilings.iter().any(|c| c == *d))
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ops that change the panel, without the bookkeeping of what a call expected and heard
    /// (#s1053), which `the_fold_names_the_taskq_calls_whose_records_were_lost` holds.
    fn panel(ops: Vec<TaskOp>) -> Vec<TaskOp> {
        ops.into_iter()
            .filter(|op| {
                !matches!(
                    op,
                    TaskOp::TaskqExpect { .. }
                        | TaskOp::TaskqHeard { .. }
                        | TaskOp::TaskqSeen { .. }
                )
            })
            .collect()
    }

    /// #s609: a flag that takes no value is skipped alone, so the flags after it still give the
    /// draft its text; a flag with a value still takes it, `stop`'s directions read wherever they
    /// stand, and `-m` takes its message.
    #[test]
    fn valueless_taskq_flags_are_skipped_alone() {
        // Each valueless flag, and a flag written with its value, alone before the text.
        for flag in VALUELESS.iter().copied().chain(["--type=bug"]) {
            let calls = taskq_calls(&format!(
                "taskq create {flag} --subject 'Fix it' --description 'Why'"
            ));
            assert_eq!(
                (calls[0].subject.as_str(), calls[0].description.as_str()),
                ("Fix it", "Why"),
                "{flag}"
            );
        }
        // A flag with a value still takes it: the word after it is not read as a flag.
        let calls = taskq_calls("taskq create --type --subject --subject 'Fix it'");
        assert_eq!(calls[0].subject, "Fix it");
        let calls = taskq_calls("taskq stop s15 --retire -m 'no longer needed'");
        assert_eq!(calls[0].status, "cancelled");

        let calls = taskq_calls(concat!(
            "taskq create --top-level --local --subject 'Fix it' --json --description 'Why and how' ",
            "--active-form Fixing --meta k=v --user",
        ));
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].verb, "create");
        assert_eq!(calls[0].subject, "Fix it");
        assert_eq!(calls[0].description, "Why and how");
        assert_eq!(calls[0].active_form, "Fixing");

        let calls = taskq_calls(concat!(
            "taskq update s12 --shared --no-checks --status completed --subject New\n",
            "taskq stop s13 -m 'gone' --cancel\ntaskq claim --next --any\n",
            "taskq done s14 --skip-checks --outcome shipped",
        ));
        let got: Vec<_> = calls
            .iter()
            .map(|c| {
                (
                    c.verb.as_str(),
                    c.task.as_str(),
                    c.status.as_str(),
                    c.subject.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("update", "s12", "completed", "New"),
                ("stop", "s13", "cancelled", ""),
                ("claim", "", "", ""),
                ("done", "s14", "", ""),
            ]
        );
    }

    /// `taskq` records ride a Bash result's stdout and become the same task ops the native
    /// tools produce — the queue exists precisely because those tools are absent from some
    /// builds, so a session using it rendered an empty panel while doing all its work there.
    ///
    /// Pinned here: a create lands under the id the RECORD carries (no result to wait for),
    /// state ops read their status from `changes.status.to`, a `log` note changes nothing,
    /// and a mangled or rid-less line is skipped rather than guessed at.
    #[test]
    fn taskq_records_in_a_bash_result_become_task_ops() {
        let rec = |rid: &str, op: &str, task: &str, subject: &str, changes: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"ts\":\"2026-08-29T23:20:35Z\",\"repo\":\"mdviewer\",\
                 \"op\":\"{op}\",\"task\":\"{task}\",\"subject\":\"{subject}\",\
                 \"by\":\"claude-code/hong@mac\",\"changes\":{changes}}}"
            )
        };
        let text = [
            "some ordinary command output first",
            &rec(
                "r1",
                "create",
                "1",
                "Scaffold the monorepo",
                r#"{"status":{"from":null,"to":"pending"}}"#,
            ),
            &rec(
                "r2",
                "create",
                "2",
                "Engine: inline diffs",
                r#"{"status":{"from":null,"to":"pending"}}"#,
            ),
            &rec(
                "r3",
                "claim",
                "1",
                "Scaffold the monorepo",
                r#"{"status":{"from":"pending","to":"in_progress"}}"#,
            ),
            &rec(
                "r4",
                "done",
                "1",
                "Scaffold the monorepo",
                r#"{"status":{"from":"in_progress","to":"completed"}}"#,
            ),
            // A progress note moves nothing the panel shows.
            &rec(
                "r5",
                "log",
                "2",
                "Engine: inline diffs",
                r#"{"log":{"to":"a note"}}"#,
            ),
            // Not trusted: no rid to namespace the create's join, and unparsable JSON.
            "##taskq/v1 {\"op\":\"create\",\"task\":\"9\",\"subject\":\"no rid\"}",
            "##taskq/v1 {this is not json",
        ]
        .join("\n");

        // The RESULT half yields only resolves — the drafts they land come from the command.
        let ops = panel(taskq_ops("b1", &text));
        let expect = |op: &TaskOp| -> String {
            match op {
                TaskOp::Create {
                    tool_use_id,
                    subject,
                    description,
                    ..
                } => format!("create({tool_use_id}, {subject}, desc={description})"),
                TaskOp::Resolve { tool_use_id, id } => {
                    format!(
                        "resolve({tool_use_id} -> {})",
                        id.clone().unwrap_or_default()
                    )
                }
                TaskOp::Update {
                    task_id,
                    status,
                    subject,
                    description,
                    ..
                } => format!(
                    "update({task_id}, {}, {}, desc={})",
                    status.clone().unwrap_or_default(),
                    subject.clone().unwrap_or_default(),
                    description.clone().unwrap_or_default()
                ),
                _ => "other".into(),
            }
        };
        assert_eq!(
            ops.iter().map(expect).collect::<Vec<_>>(),
            vec![
                // Each create record first stands the task up on its own — titled, so a
                // create whose draft never arrived is a row rather than a hole — then
                // resolves the draft at ordinal 0 and 1 within this Bash call.
                "update(q1, pending, Scaffold the monorepo, desc=)".to_string(),
                "resolve(taskq:b1#0 -> q1)".to_string(),
                "update(q2, pending, Engine: inline diffs, desc=)".to_string(),
                "resolve(taskq:b1#1 -> q2)".to_string(),
                // State ops read their destination from `changes.status.to`, and carry the
                // subject from the record's TOP-LEVEL field so a stub is never blank.
                "update(q1, in_progress, Scaffold the monorepo, desc=)".to_string(),
                "update(q1, completed, Scaffold the monorepo, desc=)".to_string(),
            ],
            "the log note, the rid-less record and the mangled line contribute nothing"
        );

        // The COMMAND half supplies the description whole; the record cuts it at 8192 characters (120
        // characters before taskq rev 5), so the command is the source where the shell left
        // its text alone.
        let cmd = "TQ=/x/taskq\n\"$TQ\" create --subject \"Scaffold the monorepo\" \
                   --active-form \"Scaffolding\" --description \"npm workspaces at root\"\n\
                   \"$TQ\" create --subject \"Engine: inline diffs\" --description \"the engine\"\n\
                   gh issue create --title \"not a task\"\n\
                   \"$TQ\" update 1 --description \"a longer, edited brief\"";
        assert_eq!(
            panel(taskq_create_ops("b1", cmd))
                .iter()
                .map(expect)
                .collect::<Vec<_>>(),
            vec![
                "create(taskq:b1#0, Scaffold the monorepo, desc=npm workspaces at root)"
                    .to_string(),
                "create(taskq:b1#1, Engine: inline diffs, desc=the engine)".to_string(),
                // An `update --description` carries the WHOLE text; the record's copy is cut
                // at 8192 characters, so this is where an edited brief comes from.
                "update(q1, , , desc=a longer, edited brief)".to_string(),
            ],
            "`gh issue create` is another tool's verb and must not become a task"
        );

        // Re-seeing a result is harmless: an echoed create record resolves an ordinal this
        // call never created, which lands nothing (`join` returns on an unknown id).
        let again: Vec<String> = panel(taskq_ops("b1", &text)).iter().map(expect).collect();
        assert_eq!(again.len(), 6, "records re-read identically");
    }

    /// The queue read: `tasks/<n>.json` at the git root, ARCHIVE included, everything else in
    /// the directory ignored.
    ///
    /// Archive matters more than it looks: taskq moves finished tasks there, and a finished
    /// task with no recoverable description is exactly the population this exists to fill.
    /// An active file shadows an archived one of the same id, matching taskq's own reader.
    #[test]
    fn the_queue_is_read_from_the_git_root_including_archive() {
        let base = std::env::temp_dir().join(format!("tq-queue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("tasks/archive")).unwrap();
        let write = |p: std::path::PathBuf, id: &str, subject: &str, desc: &str| {
            std::fs::write(
                p,
                serde_json::json!({
                    "id": id, "subject": subject, "description": desc,
                    "activeForm": "Doing it", "status": "pending", "blockedBy": []
                })
                .to_string(),
            )
            .unwrap()
        };
        write(
            root.join("tasks/1.json"),
            "1",
            "active one",
            "from the active file",
        );
        write(
            root.join("tasks/archive/2.json"),
            "2",
            "archived one",
            "from the archive",
        );
        // Same id in both: the ACTIVE file is the answer.
        write(
            root.join("tasks/archive/1.json"),
            "1",
            "stale",
            "stale copy",
        );
        // Neither of these is a task file.
        std::fs::write(root.join("tasks/journal.ndjson"), "##taskq/v1 {}\n").unwrap();
        std::fs::write(root.join("tasks/notes.json"), "{\"id\":\"99\"}").unwrap();

        // Found from a SUBDIRECTORY — the walk goes up to the repository root.
        let deep = root.join("crates/engine/src");
        std::fs::create_dir_all(&deep).unwrap();
        let q = queue_tasks(&deep).expect("a queue above this directory");
        let mut rows: Vec<(String, String)> = q
            .items
            .iter()
            .map(|t| (t.id.clone(), t.description.clone()))
            .collect();
        rows.sort();
        assert_eq!(
            rows,
            [
                ("q1".to_string(), "from the active file".to_string()),
                ("q2".to_string(), "from the archive".to_string()),
            ],
            "`notes.json` is not `<n>.json`, and the journal is not a task"
        );

        // A directory with no repository above it, and a repository with no queue.
        assert!(queue_tasks(&base).is_none(), "no .git above `base`");
        let bare = base.join("bare");
        std::fs::create_dir_all(bare.join(".git")).unwrap();
        assert!(
            queue_tasks(&bare).is_none(),
            "a repo with no tasks/ has no queue"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A description the caller built in a shell VARIABLE is not recoverable, and must not be
    /// recorded as the variable's NAME. Reported twice on 2026-08-30 from unrelated sessions,
    /// both of which had run `--description "$D"` after a heredoc: every task in the panel
    /// showed its description as the literal `$D`.
    ///
    /// Empty is the honest answer — "no recorded description" is true, `$D` is noise. What
    /// this must NOT do is get greedy: prose that merely mentions a dollar sign is text
    /// someone quoted, and dropping it would lose real content.
    #[test]
    fn a_description_left_as_a_shell_variable_is_dropped_not_recorded() {
        let desc = |cmd: &str| {
            taskq_create_ops("b1", cmd)
                .into_iter()
                .find_map(|op| match op {
                    TaskOp::Create { description, .. } => Some(description),
                    _ => None,
                })
                .expect("a create")
        };
        for form in [
            "\"$D\"",
            "$D",
            "\"${DESCRIPTION}\"",
            "\"$1\"",
            "\"$(cat brief.txt)\"",
        ] {
            assert_eq!(
                desc(&format!("taskq create --subject S --description {form}")),
                "",
                "{form} is a reference, not text"
            );
        }
        // …and the same guard leaves real prose alone, dollar sign and all — including
        // prose that OPENS with one, which is the case a looser check would eat.
        for prose in [
            "'costs $5 a month, $ANNUAL yearly'",
            "'$5 a month, billed yearly'",
            "'${} is not a name'",
        ] {
            let text = prose.trim_matches('\'');
            assert_eq!(
                desc(&format!("taskq create --subject S --description {prose}")),
                text,
                "a description that merely contains a $ is still a description"
            );
        }
        // The subject travels the same path, so it gets the same treatment.
        let ops = taskq_create_ops("b1", "taskq create --subject \"$S\" --description real");
        assert!(matches!(
            &ops[0],
            TaskOp::Create { subject, description, .. }
                if subject.is_empty() && description == "real"
        ));
    }

    /// **Two queues, one panel: taskq ids may not collide with the harness's own.**
    ///
    /// The reported session ran 115 native `TaskCreate` calls beside a 34-task taskq queue.
    /// Both number from 1, `TaskFold` keys on the id string, and `join` retains the id out
    /// before pushing — so whichever resolved last owned the row. 7 of taskq's 34 survived;
    /// 27 were wearing a native task's subject, including the two the owner asked about.
    #[test]
    fn a_taskq_task_cannot_shadow_a_native_one_of_the_same_number() {
        let mut fold = crate::engine::tasks::TaskFold::default();
        // The harness's own tools: a create, then the result that names its id.
        fold.apply(&TaskOp::Create {
            tool_use_id: "native-1".into(),
            subject: "Weave plan() candidates into plain migrate".into(),
            description: "the native one".into(),
            active_form: String::new(),
            blocked_by: Vec::new(),
        });
        fold.on_tool_result("native-1", "Created task #27: Weave plan()…");
        // taskq's #27, arriving the way a record does.
        for op in taskq_ops(
            "b1",
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"create\",\"task\":\"27\",\
             \"subject\":\"Evolution plan: settle the remaining steps\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"}}}",
        ) {
            fold.apply(&op);
        }
        let rows: Vec<(&str, &str)> = fold
            .snapshot()
            .items
            .iter()
            .map(|t| (t.id.as_str(), t.subject.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("27", "Weave plan() candidates into plain migrate"),
                ("q27", "Evolution plan: settle the remaining steps"),
            ],
            "both rows survive, and the bare number stays the harness's"
        );
        // taskq's own user tier already carries its prefix, so it passes through untouched
        // rather than becoming `qu12`.
        for op in taskq_ops(
            "b2",
            "##taskq/v1 {\"rid\":\"r2\",\"op\":\"done\",\"task\":\"u12\",\"subject\":\"a user task\",\
             \"tier\":\"user\",\"changes\":{\"status\":{\"from\":null,\"to\":\"completed\"}}}",
        ) {
            fold.apply(&op);
        }
        assert!(
            fold.snapshot().items.iter().any(|t| t.id == "u12"),
            "a user-tier id is already namespaced by taskq itself"
        );
        // Ordering is by (prefix, NUMBER): `q10` must not file between `q1` and `q2`.
        for n in [1u32, 2, 10] {
            for op in taskq_ops(
                "b3",
                &format!(
                    "##taskq/v1 {{\"rid\":\"r{n}x\",\"op\":\"create\",\"task\":\"{n}\",\
                     \"subject\":\"t{n}\",\"changes\":{{\"status\":{{\"from\":null,\"to\":\"pending\"}}}}}}"
                ),
            ) {
                fold.apply(&op);
            }
        }
        let ids: Vec<&str> = fold
            .snapshot()
            .items
            .iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            ids,
            ["27", "q1", "q2", "q10", "q27", "u12"],
            "numbers sort as numbers inside each queue's prefix"
        );
    }

    /// **rev 5: the record publishes the description, so a description the shell ate is
    /// recoverable from the transcript alone.**
    ///
    /// taskq rev 5 (agentdev 2d74e99) puts `changes.description` on a create and an update,
    /// bounded at 8192 characters where everything else stays at 120 — and made repo queues
    /// machine-local, so `queue_tasks` can no longer be the answer for a transcript read
    /// anywhere but the machine that owns the checkout. The record is now the portable copy.
    ///
    /// The join rule: the COMMAND wins where it produced text (exact and unbounded), the
    /// record is the floor. That works because a create record stands its task up BEFORE its
    /// draft resolves, and resolving fills rather than erases.
    #[test]
    fn a_rev5_record_supplies_the_description_the_shell_ate() {
        let rec = |desc: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"r1\",\"op\":\"create\",\"task\":\"1\",\"subject\":\"Ship it\",\
                 \"changes\":{{\"status\":{{\"from\":null,\"to\":\"pending\"}},\
                 \"description\":{{\"from\":null,\"to\":\"{desc}\"}},\
                 \"activeForm\":{{\"from\":null,\"to\":\"Shipping\"}}}}}}"
            )
        };
        let run = |cmd: &str, record: &str| {
            let mut fold = crate::engine::tasks::TaskFold::default();
            for op in taskq_create_ops("b1", cmd) {
                fold.apply(&op);
            }
            for op in taskq_ops("b1", record) {
                fold.apply(&op);
            }
            let t = fold.snapshot().items[0].clone();
            (t.subject, t.description, t.active_form)
        };

        // The reported case: the shell ate the description, so the command carries none.
        assert_eq!(
            run(
                "taskq create --subject \"Ship it\" --description \"$D\"",
                &rec("from the record")
            ),
            (
                "Ship it".to_string(),
                "from the record".to_string(),
                "Shipping".to_string()
            ),
            "the record is the floor when the command half is gone"
        );
        // When the command DID carry it, that text wins — it is exact and unbounded, while
        // the record's copy is capped.
        assert_eq!(
            run(
                "taskq create --subject \"Ship it\" --description 'the full brief, uncapped' \
                 --active-form 'Shipping it'",
                &rec("the capped copy")
            ),
            (
                "Ship it".to_string(),
                "the full brief, uncapped".to_string(),
                "Shipping it".to_string()
            ),
            "the command is the authority where it has text"
        );
    }

    /// **A record QUOTED in a document is not a mutation.** taskq prints its record, so a
    /// real one begins a line; an indented one is a quotation.
    ///
    /// This is not hypothetical: `taskq-DESIGN.md` §9 prints a sample record inside an
    /// indented code block, and two unrelated sessions that had merely READ that file were
    /// showing its example — "Activity pane: humanize ETA", a task belonging to nobody — as a
    /// real row in their panel.
    #[test]
    fn a_record_quoted_in_a_document_is_not_a_mutation() {
        // The real §9 sample, as the document indents it.
        let doc = "Record format\n\n    ##taskq/v1 {\"rid\":\"m2k9x1-ab3f\",\"ts\":\
                   \"2026-08-29T06:12:33Z\",\"repo\":\"crux-web\",\"op\":\"claim\",\"task\":\"12\",\
                   \"subject\":\"Activity pane: humanize ETA\",\"changes\":{\"status\":{\"from\":\
                   \"pending\",\"to\":\"in_progress\"}}}\n\nThe sentinel contains no quotes.\n";
        assert!(
            taskq_ops("b1", doc).is_empty(),
            "an indented sample is a quotation, not something that happened"
        );
        // A diff of the journal quotes them too — with a marker column, which already fails
        // the prefix test, and with a context space, which now does.
        for quoted in [" ", "+", "-", "> ", "\t"] {
            let line = format!(
                "{quoted}##taskq/v1 {{\"rid\":\"r1\",\"op\":\"done\",\"task\":\"7\",\
                 \"subject\":\"s\",\"changes\":{{\"status\":{{\"from\":null,\"to\":\"completed\"}}}}}}"
            );
            assert!(
                taskq_ops("b1", &line).is_empty(),
                "a record behind {quoted:?} was quoted by something"
            );
        }
        // The same record, printed rather than quoted, still decodes.
        let printed =
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"done\",\"task\":\"7\",\"subject\":\"s\",\
                       \"changes\":{\"status\":{\"from\":null,\"to\":\"completed\"}}}";
        assert_eq!(
            panel(taskq_ops("b1", printed)).len(),
            1,
            "column 0 is the CLI's own output"
        );
    }

    /// **A mutation whose record was piped away is still in the COMMAND.** The transcript
    /// records `input.command` whole whatever the shell does with the output, so a state verb
    /// survives the redirection that loses its record.
    ///
    /// Measured on the session that reported this: 17 `done` commands, every one piped, six
    /// records surviving — and twelve tasks the panel therefore showed as pending.
    #[test]
    fn a_state_verb_in_the_command_moves_the_task() {
        let status = |cmd: &str| {
            taskq_create_ops("b1", cmd)
                .into_iter()
                .find_map(|op| match op {
                    TaskOp::Update {
                        task_id, status, ..
                    } => Some((task_id, status)),
                    _ => None,
                })
        };
        for (cmd, want) in [
            ("taskq done 21 --outcome 'shipped'", "completed"),
            ("taskq claim 21", "in_progress"),
            ("taskq release 21", "pending"),
            ("taskq stop 21 --release -m why", "pending"),
            ("taskq stop 21 --cancel -m obsolete", "cancelled"),
            ("taskq update 21 --status completed", "completed"),
        ] {
            assert_eq!(
                status(cmd),
                Some(("q21".to_string(), Some(want.to_string()))),
                "{cmd}"
            );
        }
        // The verb must be taskq's, and the command must have tokenized.
        assert_eq!(status("gh issue close 21 && taskq_notes done 21"), None);
        assert_eq!(
            status("D=$(cat <<'EOF'\nCursor'd\nEOF\n)\ntaskq done 21"),
            None,
            "unclosed quoting: the id after it is a guess, so nothing is claimed"
        );
    }

    /// **A create whose record was lost is still in the OUTPUT — as prose.** `taskq create`
    /// prints `Task #12 created successfully: <subject>` before its record, so the two have
    /// opposite survival profiles: `| tail -1` keeps the record, `| head -30` keeps this.
    /// Measured on the reported session: 39 such lines, 24 in results whose record was gone.
    #[test]
    fn a_create_is_recoverable_from_its_human_output() {
        let ops = taskq_ops(
            "b1",
            "Task #12 created successfully: Wire the exporter\n\
             Task #u4 created successfully: A user-tier one\n\
             note: Task #99 created successfully: quoted, not at the line start",
        );
        let rows: Vec<(String, Option<String>, Option<String>)> = ops
            .into_iter()
            .map(|op| match op {
                TaskOp::Update {
                    task_id,
                    status,
                    subject,
                    ..
                } => (task_id, status, subject),
                _ => ("?".into(), None, None),
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "q12".to_string(),
                    Some("pending".to_string()),
                    Some("Wire the exporter".to_string())
                ),
                (
                    "u4".to_string(),
                    Some("pending".to_string()),
                    Some("A user-tier one".to_string())
                ),
            ],
            "the third is quoted mid-line, and a quotation is not something that happened"
        );
    }

    /// **A command this tokenizer cannot read must produce NO drafts, not wrong ones.**
    ///
    /// [`shell_words`] is not a shell. An apostrophe inside a quoted heredoc — "It's" in a
    /// task's own prose — flips its single-quote state and hides every boundary after it, so
    /// a command that wrote two `create`s yields one. That draft then pairs with the FIRST
    /// record by ordinal, which puts the second task's text under the first task's id and
    /// drops the second task entirely. Measured on the migration that filed this repo's
    /// queue: task #9 wore #10's subject and #10 was missing from the panel.
    ///
    /// Unclosed quoting at the end of tokenization is the signal, and it is exact: it means
    /// the reader is still inside a string it never left.
    #[test]
    fn a_command_that_did_not_tokenize_yields_no_drafts() {
        // One ODD apostrophe in a heredoc body is all it takes: `Cursor'd` opens a
        // single-quote state that swallows the next `create` boundary whole.
        let broken = "TQ=/x/taskq\nD=$(cat <<'EOF'\n\
                      Parked: needs an explicit go-ahead.\n\
                      EOF\n)\n\
                      \"$TQ\" create --subject \"Sunset the compat symlinks\" --description \"$D\"\n\
                      D=$(cat <<'EOF'\n\
                      Cursor'd resume for --dump --json.\n\
                      EOF\n)\n\
                      \"$TQ\" create --subject \"Cursor resume\" --description \"$D\"";
        assert!(
            taskq_create_ops("b1", broken).is_empty(),
            "one unbalanced quote makes every boundary after it a guess"
        );
        // The records still stand both tasks up, correctly titled — which is the whole point
        // of refusing the drafts rather than trusting them.
        let recs = [1, 2]
            .map(|n| {
                format!(
                    "##taskq/v1 {{\"rid\":\"r{n}\",\"op\":\"create\",\"task\":\"{n}\",\
                     \"subject\":\"task {n}\",\"changes\":{{\"status\":{{\"from\":null,\
                     \"to\":\"pending\"}}}}}}"
                )
            })
            .join("\n");
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_ops("b1", &recs) {
            fold.apply(&op);
        }
        let rows: Vec<(&str, &str)> = fold
            .snapshot()
            .items
            .iter()
            .map(|t| (t.id.as_str(), t.subject.as_str()))
            .collect();
        assert_eq!(
            rows,
            [("q1", "task 1"), ("q2", "task 2")],
            "no draft, no hole: the record names its own task"
        );
    }

    /// The reported symptom, reproduced at the op level: a view that starts PART-WAY through a
    /// session (a durable resume, or a client that joined late) sees a `done` whose `create`
    /// lies in bytes it will never read. The fold materializes a stub for it (#125) — that is
    /// correct and deliberate — and the stub must still carry a TITLE, because unlike the
    /// native tools' "Updated task #5 status", a taskq record names its task on every op.
    ///
    /// Without the top-level subject this rendered exactly what the session showed: one task,
    /// no content.
    #[test]
    fn a_state_op_alone_still_names_its_task() {
        let done = "##taskq/v1 {\"rid\":\"r9\",\"ts\":\"2026-08-29T23:59:00Z\",\"op\":\"done\",\
                    \"task\":\"47\",\"subject\":\"Daemon: one server, many documents\",\
                    \"changes\":{\"status\":{\"from\":\"in_progress\",\"to\":\"completed\"},\
                    \"outcome\":{\"from\":null,\"to\":\"shipped\"}}}";
        let ops = panel(taskq_ops("b9", done));
        assert_eq!(ops.len(), 1, "{ops:#?}");
        let TaskOp::Update {
            task_id,
            status,
            subject,
            ..
        } = &ops[0]
        else {
            panic!("{:#?}", ops[0])
        };
        assert_eq!(task_id, "q47");
        assert_eq!(status.as_deref(), Some("completed"));
        assert_eq!(
            subject.as_deref(),
            Some("Daemon: one server, many documents"),
            "a stub built from this op is not blank"
        );
    }

    /// **A task's marks: top level, or the task it follows up** (#s606, Hong: "there is no
    /// filter for top level tasks"). A create flattens them into its changes; a later update or
    /// claim states the whole metadata after it, so a mark it drops is a mark the task lost; a
    /// repo task's follow-up names the `q` row; and the queue's own file carries them under
    /// `metadata` (where its `deferred` is too, read from there now).
    #[test]
    fn a_tasks_marks_say_whether_it_is_top_level_or_follows_another_up() {
        let mut fold = crate::engine::tasks::TaskFold::default();
        let records = [
            // A top-level create, its command half lost: the record alone stands it up.
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"create\",\"task\":\"s10\",\"subject\":\"Asked for\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\"top_level\":{\"from\":null,\"to\":true}}}",
            // A follow-up of it, and one of a repo task.
            "##taskq/v1 {\"rid\":\"r2\",\"op\":\"create\",\"task\":\"s11\",\"subject\":\"Found on the way\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\"follows_up\":{\"from\":null,\"to\":\"s10\"}}}",
            "##taskq/v1 {\"rid\":\"r3\",\"op\":\"create\",\"task\":\"7\",\"subject\":\"A local one\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\"follows_up\":{\"from\":null,\"to\":\"6\"}}}",
            // From before the marks: neither.
            "##taskq/v1 {\"rid\":\"r4\",\"op\":\"create\",\"task\":\"s12\",\"subject\":\"Old\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"}}}",
        ];
        for (n, r) in records.iter().enumerate() {
            for op in taskq_ops(&format!("b{n}"), r) {
                fold.apply(&op);
            }
        }
        let marks = |fold: &crate::engine::tasks::TaskFold| -> Vec<(String, bool, String)> {
            fold.snapshot()
                .items
                .iter()
                .map(|t| (t.id.clone(), t.top_level, t.follows_up.clone()))
                .collect()
        };
        let row = |id: &str, top: bool, of: &str| (id.to_string(), top, of.to_string());
        assert_eq!(
            marks(&fold),
            [
                row("q7", false, "q6"),
                row("s10", true, ""),
                row("s11", false, "s10"),
                row("s12", false, ""),
            ],
            "each create's mark, a repo task's follow-up named as its row"
        );
        // An update that only moves the metadata (no status): s12 becomes a follow-up; a claim
        // whose metadata no longer holds s11's mark takes it off; a log changes nothing.
        for (n, r) in [
            "##taskq/v1 {\"rid\":\"r5\",\"op\":\"update\",\"task\":\"s12\",\"subject\":\"Old\",\
             \"changes\":{\"metadata\":{\"from\":null,\"to\":{\"follows_up\":\"s10\"}}}}",
            "##taskq/v1 {\"rid\":\"r6\",\"op\":\"claim\",\"task\":\"s11\",\"subject\":\"Found on the way\",\
             \"changes\":{\"status\":{\"from\":\"pending\",\"to\":\"in_progress\"},\
             \"metadata\":{\"from\":{\"follows_up\":\"s10\"},\"to\":{\"top_level\":true}}}}",
            "##taskq/v1 {\"rid\":\"r7\",\"op\":\"log\",\"task\":\"s10\",\"subject\":\"Asked for\",\
             \"changes\":{\"log\":{\"to\":\"a note\"}}}",
        ]
        .iter()
        .enumerate()
        {
            for op in taskq_ops(&format!("c{n}"), r) {
                fold.apply(&op);
            }
        }
        assert_eq!(
            marks(&fold),
            [
                row("q7", false, "q6"),
                row("s10", true, ""),
                row("s11", true, ""),
                row("s12", false, "s10"),
            ],
            "a later record's whole metadata replaces the marks"
        );
        // A mark for a task this transcript never saw stands nothing up.
        for op in taskq_ops(
            "d1",
            "##taskq/v1 {\"rid\":\"r8\",\"op\":\"update\",\"task\":\"s99\",\"subject\":\"Elsewhere\",\
             \"changes\":{\"metadata\":{\"from\":null,\"to\":{\"top_level\":true}}}}",
        ) {
            fold.apply(&op);
        }
        assert_eq!(fold.snapshot().items.len(), 4, "a mark alone names no row");
        // A create whose command half resolves keeps the record's mark.
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_create_ops(
            "e1",
            "taskq create --subject 'With a brief' --description 'the brief'",
        ) {
            fold.apply(&op);
        }
        for op in taskq_ops(
            "e1",
            "##taskq/v1 {\"rid\":\"r9\",\"op\":\"create\",\"task\":\"s20\",\"subject\":\"With a brief\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\"follows_up\":{\"from\":null,\"to\":\"s10\"}}}",
        ) {
            fold.apply(&op);
        }
        let t = fold.snapshot().items[0].clone();
        assert_eq!(
            (t.description.as_str(), t.follows_up.as_str()),
            ("the brief", "s10"),
            "the draft's brief and the record's mark, on one row"
        );
        // The queue's file: `metadata`, a flag as a boolean.
        let file = serde_json::json!({
            "id": "8", "subject": "On disk", "status": "pending",
            "metadata": {"follows_up": "s10", "deferred": true, "deferred_reason": "waiting"}
        });
        let t = crate::engine::tasks::task_from_json(&file).unwrap();
        assert_eq!(
            (
                t.top_level,
                t.follows_up.as_str(),
                t.deferred,
                t.deferred_reason.as_str()
            ),
            (false, "s10", true, "waiting"),
            "a queue file's metadata, read where taskq writes it"
        );
        let t = crate::engine::tasks::task_from_json(&serde_json::json!({
            "id": "9", "subject": "Asked", "metadata": {"top_level": true}
        }))
        .unwrap();
        assert!(t.top_level && t.follows_up.is_empty());
    }

    /// The fold of one `taskq` call: its command at the call, then its result, as an adapter
    /// feeds them, returning the fold so a case reads the row and what went unheard.
    fn fold_call(fold: &mut crate::engine::tasks::TaskFold, call: &str, cmd: &str, result: &str) {
        for op in taskq_create_ops(call, cmd) {
            fold.apply(&op);
        }
        for op in taskq_ops(call, result) {
            fold.apply(&op);
        }
        fold.on_tool_result(call, result);
    }

    /// **#s1053: text the shell expanded is not the text taskq received.** Only a WHOLE-value
    /// reference used to be dropped, so `--description "Intro: $D"` put the literal `$D` on
    /// the panel while the record beside it carried the real text, and the command won. A
    /// value is the shell's whenever a `$` that starts an expansion, or a backtick, stands
    /// outside single quotes; single-quoted prose and an escaped `\$` are still text.
    #[test]
    fn text_the_shell_expanded_gives_way_to_the_record() {
        let desc = |cmd: &str| {
            taskq_create_ops("x1", cmd)
                .into_iter()
                .find_map(|op| match op {
                    TaskOp::Create { description, .. } => Some(description),
                    _ => None,
                })
                .expect("a create")
        };
        for form in [
            "\"Intro: $D\"",
            "\"Intro: ${D}\"",
            "\"built at `date`\"",
            "\"see $(cat f) here\"",
            "Intro:$D",
        ] {
            assert_eq!(
                desc(&format!("taskq create --subject S --description {form}")),
                "",
                "{form}: the shell rewrote it before taskq saw it"
            );
        }
        for (form, text) in [
            ("'Intro: $D'", "Intro: $D"),
            ("\"costs \\$5\"", "costs $5"),
            ("\"price in $\"", "price in $"),
            ("\"a $ sign\"", "a $ sign"),
        ] {
            assert_eq!(
                desc(&format!("taskq create --subject S --description {form}")),
                text,
                "{form} reached taskq as written"
            );
        }
        // On the fold: the record's text stands where the command's was the shell's.
        let mut fold = crate::engine::tasks::TaskFold::default();
        fold_call(
            &mut fold,
            "x2",
            "taskq create --subject 'With a brief' --description \"Intro: $D\"",
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"create\",\"task\":\"s30\",\"subject\":\"With a brief\",\
             \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\
             \"description\":{\"from\":null,\"to\":\"Intro: the real brief\"}}}",
        );
        let t = &fold.snapshot().items[0];
        assert_eq!(
            (t.id.as_str(), t.description.as_str()),
            ("s30", "Intro: the real brief")
        );
        // A task id the shell supplied names no task the transcript can see.
        assert!(
            taskq_create_ops("x3", "taskq done \"$T\" --outcome shipped")
                .iter()
                .all(|op| !matches!(op, TaskOp::Update { .. })),
            "taskq done \"$T\": the id is the shell's"
        );
    }

    /// **#s1053: an update that changes only the text reaches the panel.** taskq prints an
    /// update's new description in its record (8192 characters since rev 5), but a record whose changes
    /// hold no status used to give only its marks, so `taskq update 7 --description "$D"`
    /// changed nothing on the panel: the command's value is the shell's, and the record's was
    /// dropped. A record cut at 8192 characters never replaces the whole text the command gave.
    #[test]
    fn an_update_of_the_text_alone_reaches_the_panel() {
        let create =
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"create\",\"task\":\"s40\",\"subject\":\"Edited\",\
                      \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"},\
                      \"description\":{\"from\":null,\"to\":\"old\"}}}";
        let update = |rid: &str, to: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"update\",\"task\":\"s40\",\"subject\":\"Edited\",\
                 \"changes\":{{\"description\":{{\"from\":\"old\",\"to\":{}}}}}}}",
                serde_json::Value::String(to.to_string())
            )
        };
        // With the command half, its value the shell's.
        let mut fold = crate::engine::tasks::TaskFold::default();
        fold_call(&mut fold, "u0", "taskq create --subject Edited", create);
        fold_call(
            &mut fold,
            "u1",
            "taskq update s40 --description \"$D\"",
            &update("r2", "new text"),
        );
        assert_eq!(fold.snapshot().items[0].description, "new text");
        // The record alone.
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_ops("u2", create)
            .into_iter()
            .chain(taskq_ops("u3", &update("r3", "newer")))
        {
            fold.apply(&op);
        }
        assert_eq!(fold.snapshot().items[0].description, "newer");
        // A literal past 8192 characters: the command has it whole, the record cuts it with an ellipsis.
        let whole = "w".repeat(9000);
        let cut = format!("{}…", &whole[..8191]);
        let mut fold = crate::engine::tasks::TaskFold::default();
        fold_call(&mut fold, "u4", "taskq create --subject Edited", create);
        fold_call(
            &mut fold,
            "u5",
            &format!("taskq update s40 --description '{whole}'"),
            &update("r4", &cut),
        );
        assert_eq!(
            fold.snapshot().items[0].description.len(),
            9000,
            "the record's cut copy does not replace the whole text"
        );
    }

    /// **#s1053: the fold says which `taskq` calls lost their records.** A mutation piped or
    /// redirected away, or run in the background, leaves its result without the record the
    /// panel reads; the queue's journal still has it, and the panel side reads it only for a
    /// session that needs it (#s1051). A call is unheard when its result came back with no
    /// record for one of the mutations it ran; a call still running is not, nor is a dry run.
    #[test]
    fn the_fold_names_the_taskq_calls_whose_records_were_lost() {
        let rec = |rid: &str, op: &str, task: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"{op}\",\"task\":\"{task}\",\"subject\":\"S\",\
                 \"changes\":{{\"status\":{{\"from\":\"pending\",\"to\":\"in_progress\"}}}}}}"
            )
        };
        let mut fold = crate::engine::tasks::TaskFold::default();
        // Heard: each record came back.
        fold_call(
            &mut fold,
            "h1",
            "taskq create --subject S --description d",
            &rec("r1", "create", "s50"),
        );
        fold_call(
            &mut fold,
            "h2",
            "taskq claim s50",
            &rec("r2", "claim", "s50"),
        );
        fold_call(
            &mut fold,
            "h3",
            "taskq claim --next -m go",
            &rec("r3", "claim", "s51"),
        );
        // Not a mutation, or nothing printed by design.
        fold_call(&mut fold, "n1", "taskq list --shared", "");
        fold_call(&mut fold, "n2", "taskq claim --next --dry-run", "");
        // Lost: piped away, redirected, half of a chain, a background run.
        fold_call(
            &mut fold,
            "l1",
            "taskq create --subject T --description d > /dev/null",
            "",
        );
        fold_call(
            &mut fold,
            "l2",
            "taskq done s50 --outcome ok 2>&1 | head -3",
            "Ran task #s50",
        );
        fold_call(
            &mut fold,
            "l3",
            "taskq claim s52 && taskq log s52 -m started",
            &rec("r4", "log", "s53"),
        );
        fold_call(
            &mut fold,
            "l4",
            "taskq update s50 --description \"$D\" &",
            "Command running in background with ID: b1",
        );
        // Still running: its result has not come back.
        for op in taskq_create_ops("r9", "taskq done s50") {
            fold.apply(&op);
        }
        assert_eq!(
            fold.snapshot().unheard_ids(),
            vec!["l1", "l2", "l3", "l4"],
            "the calls whose results came back without their records"
        );
        // A replay of the recorded log rebuilds the same list.
        let mut replay = crate::engine::tasks::TaskFold::default();
        for op in fold.drain_recorded() {
            replay.apply_recorded(&op);
        }
        assert_eq!(replay.snapshot(), fold.snapshot());
    }

    /// A row holding a text a `taskq` record cut takes the whole text from a journal record of
    /// its task (#s1058): the latest that runs on past the cut, field by field. A journal that
    /// has only the cut copy, another task's text, and an ellipsis at another length change
    /// nothing.
    #[test]
    fn a_cut_text_takes_the_whole_text_a_journal_record_of_its_task_gives() {
        let long = |n: usize| {
            "word "
                .repeat(n / 5 + 2)
                .chars()
                .take(n)
                .collect::<String>()
        };
        let (desc, title, doing) = (long(8191), long(119), long(119));
        let cut = |head: &str| format!("{head}…");
        let row = |id: &str, subject: &str, description: &str, active_form: &str| TaskItem {
            id: id.into(),
            subject: subject.into(),
            description: description.into(),
            active_form: active_form.into(),
            ..TaskItem::default()
        };
        let mut list = TaskList {
            items: vec![
                row("q4", &cut(&title), &cut(&desc), "Doing it"),
                row("s5", "Five", &cut(&desc), &cut(&doing)),
                row("s6", "Six", &cut(&desc), ""),
                row("s7", "Seven", "a whole brief…", ""),
            ],
            ..TaskList::default()
        };
        let rec = |task: &str, subject: &str, changes: Value| {
            serde_json::json!({"rid": "r", "ts": "2026-12-14T10:00:00Z", "op": "update",
                "task": task, "subject": subject, "changes": changes,
                "session": {"id": "sess-1"}})
        };
        let records = [
            // A create in the repository's own queue: its subject, whole, names it.
            rec(
                "4",
                &format!("{title} whole"),
                serde_json::json!({"description": {"from": null, "to": format!("{desc} first")}}),
            ),
            rec(
                "4",
                "t",
                serde_json::json!({"description": {"to": format!("{desc} latest")}}),
            ),
            rec(
                "s5",
                "Five",
                serde_json::json!({"activeForm": {"to": format!("{doing}ing on")},
                    "description": {"to": cut(&desc)}}),
            ),
            // Another task's whole text, though it runs on from the same words.
            rec(
                "s9",
                "Nine",
                serde_json::json!({"description": {"to": format!("{desc} of s9")}}),
            ),
        ];
        whole_text_from_journal(&mut list, &records);
        // Each row's texts, each named by what it is rather than spelled out.
        let named = |t: &str| {
            [
                (format!("{title} whole"), "title whole"),
                (cut(&title), "title cut"),
                (format!("{desc} latest"), "desc latest"),
                (format!("{desc} first"), "desc first"),
                (cut(&desc), "desc cut"),
                (format!("{doing}ing on"), "doing whole"),
                (cut(&doing), "doing cut"),
            ]
            .into_iter()
            .find(|(text, _)| text == t)
            .map_or(t.to_string(), |(_, name)| name.to_string())
        };
        let shown: Vec<_> = list
            .items
            .iter()
            .map(|t| {
                format!(
                    "{} [{}] [{}] [{}]",
                    t.id,
                    named(&t.subject),
                    named(&t.description),
                    named(&t.active_form)
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                // The latest whole text of each field.
                "q4 [title whole] [desc latest] [Doing it]",
                // A journal written before taskq 0.83.2 has the cut copy only: kept.
                "s5 [Five] [desc cut] [doing whole]",
                "s6 [Six] [desc cut] []",
                // Not a cut copy: an ellipsis at any other length is the text itself.
                "s7 [Seven] [a whole brief…] []",
            ]
        );
        assert_eq!(cut_briefs(&list), 2, "s5 and s6 still hold cut briefs");
        let short_cut = TaskList {
            items: vec![row("s8", &cut(&title), &cut(&title), &cut(&doing))],
            ..TaskList::default()
        };
        assert_eq!(
            cut_briefs(&short_cut),
            0,
            "a text cut at 120 characters reads no journal of its own"
        );
    }

    /// What a lost call's records may do to the rows (#s1051 round 2). One call lost its output:
    /// it named s20 and s21, and left room for two more records (a create, an id-less claim). A
    /// row's status moves to a record the call made only when that record is the session's last
    /// word on the task and the session's records reached the row's status first: s20, whose
    /// release the transcript lost. Each other row tells this rule from another:
    /// - s21: the journal never reached the `done` the transcript heard (it may be older than the
    ///   transcript), so the call's claim does not undo it, as no rule may;
    /// - s22: the call's id-less claim was undone by a later release no lost call made (a
    ///   script's): the row keeps the status the transcript heard, where taking the call's last
    ///   record would show it claimed;
    /// - s23: no lost call made its records, so they change nothing, where reading every record
    ///   of the session (round 1) moved it;
    /// - s24: the call named it and its `done` was lost, but a release long after the call (a
    ///   script's) is the session's last word, and no lost call made it, so the row keeps what
    ///   the transcript heard, where a call's named task taken from its start on moved it;
    /// - s19, the call's create, is added, in id order.
    #[test]
    fn a_lost_call_s_record_moves_a_row_only_as_the_session_s_last_word_on_it() {
        let t = |s: u32| format!("2026-12-14T10:00:{s:02}Z");
        let secs = |s: u32| crate::engine::time::epoch_secs(&t(s));
        let rec = |rid: &str, s: u32, op: &str, task: &str, to: &str| {
            serde_json::json!({"rid": rid, "ts": t(s), "op": op, "task": task,
                "subject": "t", "changes": {"status": {"from": null, "to": to}},
                "session": {"id": "sess-1"}})
        };
        let row = |id: &str, status: crate::engine::tasks::TaskStatus| TaskItem {
            id: id.into(),
            subject: "t".into(),
            status,
            ..TaskItem::default()
        };
        use crate::engine::tasks::TaskStatus::*;
        let mut list = TaskList {
            items: vec![
                row("s20", InProgress),
                row("s21", Completed),
                row("s22", Pending),
                row("s23", InProgress),
                row("s24", InProgress),
            ],
            ..TaskList::default()
        };
        let lost = [LostCall {
            id: "l1".into(),
            tasks: vec!["20".into(), "21".into(), "24".into()],
            // Its create (s19) and its id-less claim (s22): a call takes no more unnamed
            // records than it left room for (round 4).
            anon: 2,
            creates: 1,
            called: secs(5),
            returned: secs(7),
            background: false,
        }];
        let records = [
            rec("r1", 1, "create", "s20", "pending"),
            rec("r2", 2, "claim", "s20", "in_progress"),
            rec("r3", 6, "release", "s20", "pending"),
            rec("r4", 1, "create", "s21", "pending"),
            rec("r5", 6, "claim", "s21", "in_progress"),
            rec("r6", 1, "create", "s22", "pending"),
            rec("r7", 6, "claim", "s22", "in_progress"),
            rec("r8", 30, "release", "s22", "pending"),
            rec("r9", 2, "claim", "s23", "in_progress"),
            rec("r10", 20, "release", "s23", "pending"),
            rec("r11", 6, "create", "s19", "pending"),
            rec("r12", 2, "claim", "s24", "in_progress"),
            rec("r13", 6, "done", "s24", "completed"),
            rec("r14", 40, "release", "s24", "pending"),
        ];
        let mut records = records.to_vec();
        records.sort_by_key(|r| r["ts"].as_str().unwrap_or_default().to_string());
        recover_from_journal(&mut list, &records, &lost);
        assert_eq!(
            list.items
                .iter()
                .map(|t| format!("{} {:?}", t.id, t.status))
                .collect::<Vec<_>>(),
            [
                "s19 Pending",
                "s20 Pending",
                "s21 Completed",
                "s22 Pending",
                "s23 InProgress",
                "s24 InProgress"
            ]
        );
    }

    /// **#s1051 round 4: a record made after a lost call returned is that call's only when it ran
    /// in the background.** The session heard s5's create and claim, then ran `taskq done s5` at
    /// 10:01:00 with its output thrown away; its result came back at 10:01:02 with nothing in it.
    /// The journal has no `done` from then: taskq refused it, and wrote nothing. Twenty minutes
    /// later a subagent or a script, under the same session id, ran `taskq done s5`. That record
    /// is not the lost call's, so the row keeps the claim the transcript heard; taking the first
    /// record after the call's start moved it to Completed. The same call run in the background
    /// came back at once and printed its record when it finished, so there the later record is the
    /// call's.
    #[test]
    fn a_record_made_after_a_lost_call_returned_is_its_own_only_when_it_ran_in_the_background() {
        use crate::engine::tasks::TaskStatus::*;
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let rec = |rid: &str, m: u32, s: u32, op: &str, to: &str| {
            serde_json::json!({"rid": rid, "ts": t(m, s), "op": op, "task": "s5",
                "subject": "t", "changes": {"status": {"from": null, "to": to}},
                "session": {"id": "sess-1"}})
        };
        let records = [
            rec("r1", 0, 1, "create", "pending"),
            rec("r2", 0, 2, "claim", "in_progress"),
            rec("r3", 21, 0, "done", "completed"),
        ];
        let after = |cmd: &str, result: &str| {
            let mut fold = crate::engine::tasks::TaskFold::default();
            for op in taskq_create_ops("c1", cmd) {
                let op = op.at(secs(1, 0)).unwrap_or(op);
                fold.apply(&op);
            }
            fold.on_tool_result_at("c1", result, secs(1, 2));
            let lost = fold.snapshot().unheard.clone();
            assert_eq!(lost.len(), 1, "{cmd}: {lost:#?}");
            let mut list = TaskList {
                items: vec![TaskItem {
                    id: "s5".into(),
                    subject: "t".into(),
                    status: InProgress,
                    ..TaskItem::default()
                }],
                ..TaskList::default()
            };
            recover_from_journal(&mut list, &records, &lost);
            list.items[0].status
        };
        assert_eq!(
            after("taskq done s5 --outcome ok > /dev/null", ""),
            InProgress,
            "a refused call run in the foreground made no record; a later one is not its own"
        );
        assert_eq!(
            after(
                "taskq done s5 --outcome ok",
                "Command running in background with ID: b7"
            ),
            Completed,
            "a call run in the background printed its record after its result came back"
        );
        assert_eq!(
            after("taskq done s5 --outcome ok > /dev/null &", ""),
            Completed,
            "a call its command line sent to the background with `&` did too"
        );
    }

    /// **#s1076: a create run in the background takes the record it wrote after its result came
    /// back.** A call run in the background returns at once, and taskq writes its record when it
    /// finishes. A create names no task, so it has no record of its own task to look for after
    /// its start, and the room it left for one was read only while it ran: its row never came.
    /// The same create run in the foreground with nothing made in its run was refused, and takes
    /// nothing.
    #[test]
    fn a_background_create_takes_its_record_made_after_its_result() {
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let records = [
            serde_json::json!({"rid": "r1", "ts": t(1, 9), "op": "create",
            "task": "s9", "subject": "Ring the colony",
            "changes": {"status": {"from": null, "to": "pending"}},
            "session": {"id": "sess-1"}}),
        ];
        let rows = |cmd: &str, result: &str| {
            let mut fold = crate::engine::tasks::TaskFold::default();
            for op in taskq_create_ops("c1", cmd) {
                let op = op.at(secs(1, 0)).unwrap_or(op);
                fold.apply(&op);
            }
            fold.on_tool_result_at("c1", result, secs(1, 1));
            let lost = fold.snapshot().unheard.clone();
            assert_eq!(lost.len(), 1, "{cmd}: {lost:#?}");
            let mut list = TaskList::default();
            recover_from_journal(&mut list, &records, &lost);
            list.items
                .iter()
                .map(|i| format!("{} {}", i.id, i.subject))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows("taskq create --subject 'Ring the colony' > /dev/null", ""),
            Vec::<String>::new(),
            "a create run in the foreground made nothing while it ran, so it was refused"
        );
        assert_eq!(
            rows(
                "taskq create --subject 'Ring the colony'",
                "Command running in background with ID: b9"
            ),
            ["s9 Ring the colony"],
            "a create run in the background wrote its record after its result came back"
        );
        assert_eq!(
            rows(
                "taskq create --subject 'Ring the colony' > /dev/null & disown",
                ""
            ),
            ["s9 Ring the colony"],
            "so did one its command line sent to the background"
        );
    }

    /// **#s1076: a background create's later record is a create's, for a task the panel lacks.**
    /// While the create ran in the background the session went on: it heard a `taskq log s3`
    /// and another create (s8, on the panel) before the create's own record (s9) was written, so
    /// the earliest record after the create's start is not its own. And a create taskq refused
    /// made no record: forty minutes later a subagent, under the same session id, claimed and
    /// closed s12, a task this transcript never named, whose records are no create's, so the
    /// panel gains no row for it.
    #[test]
    fn a_background_create_takes_only_a_create_s_record_for_a_task_the_panel_lacks() {
        use crate::engine::tasks::TaskStatus::*;
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let rec = |rid: &str, m: u32, s: u32, op: &str, task: &str, to: &str| {
            serde_json::json!({"rid": rid, "ts": t(m, s), "op": op, "task": task,
                "subject": format!("task {task}"),
                "changes": {"status": {"from": null, "to": to}}, "session": {"id": "sess-1"}})
        };
        let row = |id: &str, status| TaskItem {
            id: id.into(),
            subject: format!("task {id}"),
            status,
            ..TaskItem::default()
        };
        let lost = || {
            let mut fold = crate::engine::tasks::TaskFold::default();
            for op in taskq_create_ops("c1", "taskq create --subject 'task s9' > /dev/null &") {
                let op = op.at(secs(1, 0)).unwrap_or(op);
                fold.apply(&op);
            }
            fold.on_tool_result_at("c1", "", secs(1, 1));
            fold.snapshot().unheard.clone()
        };
        let shown = |list: &TaskList| {
            list.items
                .iter()
                .map(|i| format!("{} {:?}", i.id, i.status))
                .collect::<Vec<_>>()
        };
        let worked_on = [
            rec("r1", 1, 5, "create", "s8", "pending"),
            rec("r2", 1, 6, "log", "s3", "in_progress"),
            rec("r3", 1, 9, "create", "s9", "pending"),
        ];
        let mut list = TaskList {
            items: vec![row("s3", InProgress), row("s8", Pending)],
            ..TaskList::default()
        };
        recover_from_journal(&mut list, &worked_on, &lost());
        assert_eq!(
            shown(&list),
            ["s3 InProgress", "s8 Pending", "s9 Pending"],
            "the create's own record is placed past a heard log and a heard create"
        );
        let refused = [
            rec("r4", 41, 0, "claim", "s12", "in_progress"),
            rec("r5", 44, 0, "done", "s12", "completed"),
        ];
        let mut list = TaskList {
            items: vec![row("s3", InProgress)],
            ..TaskList::default()
        };
        recover_from_journal(&mut list, &refused, &lost());
        assert_eq!(
            shown(&list),
            ["s3 InProgress"],
            "a subagent's later claim and done are no create's records"
        );
    }

    /// **#s1076 review: a background create takes no create record written long after its
    /// result.** The create's own record (s9) was heard through another call (the agent read the
    /// command's output file), so the panel has s9 and the call is still lost with room for one
    /// create. Half an hour later a subagent, under the same session id, created s20: that is no
    /// record of the call's, and the panel gains no row for it.
    #[test]
    fn a_background_create_takes_no_create_record_written_long_after_its_result() {
        use crate::engine::tasks::TaskStatus::*;
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let rec = |rid: &str, m: u32, s: u32, task: &str| {
            serde_json::json!({"rid": rid, "ts": t(m, s), "op": "create", "task": task,
                "subject": format!("task {task}"),
                "changes": {"status": {"from": null, "to": "pending"}},
                "session": {"id": "sess-1"}})
        };
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_create_ops("c1", "taskq create --subject 'task s9' > /dev/null &") {
            let op = op.at(secs(1, 0)).unwrap_or(op);
            fold.apply(&op);
        }
        fold.on_tool_result_at("c1", "", secs(1, 1));
        let lost = fold.snapshot().unheard.clone();
        assert_eq!(lost.len(), 1, "{lost:#?}");
        let records = [rec("r1", 1, 5, "s9"), rec("r2", 30, 0, "s20")];
        let mut list = TaskList {
            items: vec![TaskItem {
                id: "s9".into(),
                subject: "task s9".into(),
                status: Pending,
                ..TaskItem::default()
            }],
            ..TaskList::default()
        };
        recover_from_journal(&mut list, &records, &lost);
        assert_eq!(
            list.items
                .iter()
                .map(|i| format!("{} {:?}", i.id, i.status))
                .collect::<Vec<_>>(),
            ["s9 Pending"],
            "a create made half an hour after the call's result is not the call's"
        );
    }

    /// **#s1076: a `taskq` call runs in the background when the job it is in ends with a lone
    /// `&`**, read job by job, not off the line's last character: `& disown` after it, a group
    /// sent there whole, a redirect of its output before the `&`. An `&` inside quotes, in a
    /// redirect (`2>&1`, `&>`) or in `&&` sends nothing there, and neither does another job's.
    #[test]
    fn a_taskq_call_runs_in_the_background_only_in_a_job_the_shell_sends_there() {
        for (cmd, background) in [
            ("taskq done s5 &", true),
            ("taskq done s5 & disown", true),
            ("nohup taskq done s5 > /tmp/tq.log 2>&1 &", true),
            ("taskq done s5 &>/dev/null & disown", true),
            ("{ taskq claim s5; taskq done s5; } &", true),
            ("( taskq done s5 ) & sleep 1; echo sent", true),
            ("cd /w && taskq done s5 &", true),
            ("taskq done s5 && echo ok &", true),
            ("for t in s1 s2; do taskq done $t; done &", true),
            ("if true; then taskq done s5; fi & disown", true),
            ("while read t; do taskq done $t; done < ids &", true),
            ("for t in s1 s2; do taskq done $t; done", false),
            ("taskq done s5; echo done &", false),
            ("echo if; taskq done s5 &", true),
            ("taskq done s5 && echo ok", false),
            ("taskq done s5 2>&1 | tail -1", false),
            ("taskq done s5 &>/dev/null", false),
            ("sleep 9 & taskq done s5", false),
            ("taskq done s5; sleep 9 &", false),
            ("taskq done s5 --outcome 'cats & dogs'", false),
            ("echo 'taskq done s5' &", false),
        ] {
            assert_eq!(ends_in_background(cmd), background, "{cmd}");
        }
        // What the scan reads wrong, as `docs/notes/task-panel.md` (Limits) says (#s1076 review):
        // held so a change to it is seen, not as the shell's answer, which is `after` (whether
        // the call's records print after its result came back).
        for (cmd, read, after) in [
            ("( taskq done s5 > /dev/null & )", false, true),
            ("{ taskq done s5 & }", false, true),
            ("taskq done s5 & wait", true, false),
            ("taskq done s5 # not & here", true, false),
            ("cat > notes <<EOF\ntaskq done s5 &\nEOF", true, false),
        ] {
            assert_eq!(
                ends_in_background(cmd),
                read,
                "{cmd} (its records print after its result: {after})"
            );
        }
    }

    /// **#s1082: a create run in the foreground beside a background job is read as run in the
    /// background**, as `docs/notes/task-panel.md` (Limits) says: whether a call ran there is
    /// one answer for the whole line. taskq refused the create, which made no record; two
    /// minutes later a subagent, under the same session id, created s12. Beside `taskq done s5
    /// &` the refused create takes that record and the panel gains s12. Held so a change to it is
    /// seen, not as the shell's answer, which is that the create ran in the foreground and takes
    /// nothing, as it does beside `taskq done s5;`.
    #[test]
    fn a_foreground_create_beside_a_background_job_is_read_as_run_in_the_background() {
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let rec = |rid: &str, m: u32, s: u32, op: &str, task: &str, to: &str| {
            serde_json::json!({"rid": rid, "ts": t(m, s), "op": op, "task": task,
                "subject": format!("task {task}"),
                "changes": {"status": {"from": null, "to": to}}, "session": {"id": "sess-1"}})
        };
        let records = [
            rec("r1", 1, 0, "done", "s5", "completed"),
            rec("r2", 3, 0, "create", "s12", "pending"),
        ];
        let rows = |line: &str| {
            let mut fold = crate::engine::tasks::TaskFold::default();
            for op in taskq_create_ops("c1", line) {
                let op = op.at(secs(1, 0)).unwrap_or(op);
                fold.apply(&op);
            }
            fold.on_tool_result_at("c1", "", secs(1, 1));
            let lost = fold.snapshot().unheard.clone();
            assert_eq!(lost.len(), 1, "{line}: {lost:#?}");
            let mut list = TaskList {
                items: vec![TaskItem {
                    id: "s5".into(),
                    subject: "task s5".into(),
                    ..TaskItem::default()
                }],
                ..TaskList::default()
            };
            recover_from_journal(&mut list, &records, &lost);
            list.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>()
        };
        assert_eq!(
            rows("taskq done s5 & taskq create --subject x > /dev/null"),
            ["s5", "s12"],
            "beside a background job, the refused create takes a later create record"
        );
        // The `;` stands apart: the word reader does not split on it, so `s5;` would name no task,
        // the done's own record would fill the create's slot, and this half would pass however the
        // line were read.
        assert_eq!(
            rows("taskq done s5 ; taskq create --subject x > /dev/null"),
            ["s5"],
            "with no background job on the line, it takes nothing"
        );
    }

    /// **#s1082: a `$'…'` string holding `\'` hides the `&` after it**, as
    /// `docs/notes/task-panel.md` (Limits) says: the scan reads `\'` as the string's end, so the
    /// `'` that does end it opens a string the scan never sees closed. Held so a change to it is
    /// seen, not as the shell's answer, which is that the create ran in the background and its
    /// record, written eight seconds after its result, is its own. The call is a create, which
    /// the panel counts, so the case turns red if the background test goes (a `taskq log`, which
    /// it never counts, read the same with or without one). A later `\'` outside quotes (the
    /// `echo`) balances the line for the word reader; with the one `\'` alone the line is not
    /// read at all.
    #[test]
    fn a_dollar_quote_holding_an_escaped_quote_hides_a_background_create_s_ampersand() {
        let t = |m: u32, s: u32| format!("2026-12-14T10:{m:02}:{s:02}Z");
        let secs = |m: u32, s: u32| crate::engine::time::epoch_secs(&t(m, s));
        let line = "taskq create --subject $'it\\'s done' > /dev/null & echo it\\'s sent";
        let expect: Vec<(u32, bool)> = taskq_create_ops("c1", line)
            .into_iter()
            .filter_map(|op| match op {
                TaskOp::TaskqExpect {
                    creates,
                    background,
                    ..
                } => Some((creates, background)),
                _ => None,
            })
            .collect();
        assert_eq!(
            expect,
            [(1, false)],
            "one create, read as run in the foreground"
        );
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_create_ops("c1", line) {
            let op = op.at(secs(1, 0)).unwrap_or(op);
            fold.apply(&op);
        }
        fold.on_tool_result_at("c1", "", secs(1, 1));
        let lost = fold.snapshot().unheard.clone();
        assert_eq!(lost.len(), 1, "{lost:#?}");
        let records = [
            serde_json::json!({"rid": "r1", "ts": t(1, 9), "op": "create",
            "task": "s9", "subject": "it's done",
            "changes": {"status": {"from": null, "to": "pending"}},
            "session": {"id": "sess-1"}}),
        ];
        let mut list = TaskList::default();
        recover_from_journal(&mut list, &records, &lost);
        assert_eq!(
            list.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            Vec::<&str>::new(),
            "read as a refused create in the foreground, it takes no record made after its result"
        );
        assert!(
            taskq_create_ops("c1", "taskq create --subject $'it\\'s done' > /dev/null &")
                .is_empty(),
            "with the one `\\'` alone, the line is not read"
        );
    }

    /// A lost call that left room for one record of a task it did not name (a create, an id-less
    /// claim) takes one, the earliest made while it ran, not every such record in its window
    /// (#s1051 round 4): a subagent that creates a task in the same seconds, under the same
    /// session id, keeps its row off the panel.
    #[test]
    fn a_lost_call_takes_only_as_many_unnamed_records_as_it_left_room_for() {
        let t = |s: u32| format!("2026-12-14T10:00:{s:02}Z");
        let rec = |rid: &str, s: u32, task: &str| {
            serde_json::json!({"rid": rid, "ts": t(s), "op": "create", "task": task,
                "subject": "t", "changes": {"status": {"from": null, "to": "pending"}},
                "session": {"id": "sess-1"}})
        };
        let lost = [LostCall {
            id: "l1".into(),
            anon: 1,
            called: crate::engine::time::epoch_secs(&t(5)),
            returned: crate::engine::time::epoch_secs(&t(9)),
            ..LostCall::default()
        }];
        let mut list = TaskList::default();
        recover_from_journal(
            &mut list,
            &[rec("r1", 6, "s30"), rec("r2", 7, "s31")],
            &lost,
        );
        assert_eq!(
            list.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["s30"]
        );
    }

    /// Two lost calls whose runs overlap each take a record of their own (#s1051 round 4
    /// review): two creates sent in one message run side by side, and two sent two seconds apart
    /// overlap in the two seconds spare at either end. Each left room for one record; taking the
    /// earliest in the window for both gave them the same one and dropped the other task's row.
    /// A record a call named is not used up as another's unnamed one.
    #[test]
    fn overlapping_lost_calls_each_take_a_record_of_their_own() {
        let t = |s: u32| format!("2026-12-14T10:00:{s:02}Z");
        let secs = |s: u32| crate::engine::time::epoch_secs(&t(s));
        let rec = |rid: &str, s: u32, op: &str, task: &str| {
            serde_json::json!({"rid": rid, "ts": t(s), "op": op, "task": task,
                "subject": "t", "changes": {"status": {"from": null, "to": "pending"}},
                "session": {"id": "sess-1"}})
        };
        let call = |id: &str, from: u32, to: u32, anon: u32, tasks: &[&str]| LostCall {
            id: id.into(),
            tasks: tasks.iter().map(|t| t.to_string()).collect(),
            anon,
            called: secs(from),
            returned: secs(to),
            ..LostCall::default()
        };
        let ids = |lost: &[LostCall], records: &[serde_json::Value]| {
            let mut list = TaskList::default();
            recover_from_journal(&mut list, records, lost);
            list.items.into_iter().map(|t| t.id).collect::<Vec<_>>()
        };
        let creates = [rec("r1", 6, "create", "s30"), rec("r2", 7, "create", "s31")];
        assert_eq!(
            ids(
                &[call("a", 5, 8, 1, &[]), call("b", 5, 8, 1, &[])],
                &creates
            ),
            ["s30", "s31"],
            "two creates sent together"
        );
        assert_eq!(
            ids(
                &[call("a", 5, 6, 1, &[]), call("b", 7, 8, 1, &[])],
                &creates
            ),
            ["s30", "s31"],
            "two creates two seconds apart"
        );
        let mixed = [rec("r1", 6, "claim", "s5"), rec("r2", 7, "create", "s31")];
        assert_eq!(
            ids(
                &[call("a", 5, 8, 1, &[]), call("b", 5, 8, 0, &["5"])],
                &mixed
            ),
            ["s5", "s31"],
            "a create beside a call that named s5 takes its own record, not s5's"
        );
    }

    /// A call for taskq's help changes nothing, so it names no task and expects no record.
    /// Measured on a real session (2026-12-14, #s1051): `taskq claim -h` put a row named `-h`
    /// on the panel, in progress, and named the call lost.
    #[test]
    fn a_help_call_names_no_task_and_expects_no_record() {
        for cmd in [
            "taskq claim -h",
            "taskq done s5 --help",
            "taskq done s5 -h",
            "taskq create -h",
        ] {
            assert_eq!(taskq_create_ops("h1", cmd), Vec::new(), "{cmd}");
        }
    }

    /// A journal's records for one session put back what its transcript lost (#s1051). A
    /// create piped away comes back whole, status and description included; a row the
    /// transcript heard only gets text it lacked, and keeps the status it heard, though the
    /// journal's last record for it is older; another session's records, and lines that are
    /// not records, are left alone. The lost call ran while every record here was made.
    #[test]
    fn a_lost_record_comes_back_from_the_journal_without_moving_a_heard_status() {
        let rec = |rid: &str, session: &str, op: &str, task: &str, subject: &str, changes: &str| {
            format!(
                "{{\"rid\":\"{rid}\",\"ts\":\"2026-12-14T10:00:0{}Z\",\"op\":\"{op}\",\
                 \"task\":\"{task}\",\"subject\":\"{subject}\",\"changes\":{{{changes}}},\
                 \"session\":{{\"id\":\"{session}\",\"name\":\"di-replay\"}}}}",
                &rid[1..]
            )
        };
        let journal = [
            rec(
                "r1",
                "sess-1",
                "create",
                "s7",
                "Heard",
                "\"status\":{\"from\":null,\"to\":\"pending\"},\
                 \"description\":{\"from\":null,\"to\":\"the brief\"}",
            ),
            rec(
                "r2",
                "sess-1",
                "claim",
                "s7",
                "Heard",
                "\"status\":{\"from\":\"pending\",\"to\":\"in_progress\"}",
            ),
            "not a record".to_string(),
            rec(
                "r3",
                "sess-1",
                "create",
                "s8",
                "Lost",
                "\"status\":{\"from\":null,\"to\":\"pending\"},\
                 \"description\":{\"from\":null,\"to\":\"Intro: the real brief\"}",
            ),
            rec(
                "r4",
                "sess-2",
                "create",
                "s9",
                "Another session's",
                "\"status\":{\"from\":null,\"to\":\"pending\"}",
            ),
            rec(
                "r5",
                "sess-1",
                "done",
                "s8",
                "Lost",
                "\"status\":{\"from\":\"pending\",\"to\":\"completed\"}",
            ),
        ]
        .join("\n");
        let records = journal_records(&journal, "sess-1");
        assert_eq!(
            records
                .iter()
                .map(|r| r["rid"].as_str().unwrap_or_default())
                .collect::<Vec<_>>(),
            ["r1", "r2", "r3", "r5"],
            "this session's records, in the journal's order"
        );

        // The transcript heard s7's create (without its description) and its `done`.
        let mut list = TaskList {
            items: vec![TaskItem {
                id: "s7".into(),
                subject: "Heard".into(),
                status: crate::engine::tasks::TaskStatus::Completed,
                ..TaskItem::default()
            }],
            ..TaskList::default()
        };
        let lost = [LostCall {
            id: "c1".into(),
            tasks: vec!["8".into()],
            anon: 1,
            creates: 1,
            called: crate::engine::time::epoch_secs("2026-12-14T10:00:01Z"),
            returned: crate::engine::time::epoch_secs("2026-12-14T10:00:05Z"),
            background: false,
        }];
        recover_from_journal(&mut list, &records, &lost);
        assert_eq!(
            list.items
                .iter()
                .map(|t| format!("{} {} {:?} {}", t.id, t.subject, t.status, t.description))
                .collect::<Vec<_>>(),
            [
                "s7 Heard Completed the brief",
                "s8 Lost Completed Intro: the real brief"
            ]
        );
    }

    /// **#s1053 round 3: an update record that moves one text field alone reaches the panel,
    /// and a cut copy of any of them never replaces the whole text the command gave.** taskq cuts
    /// an active form and a subject at 120 characters in its record (Python counts characters,
    /// not bytes), so a 150-character `--active-form` came back as 119 characters and an
    /// ellipsis, and now that a record applies without a status, that copy replaced the whole.
    #[test]
    fn an_update_record_of_one_text_field_lands_and_its_cut_copy_does_not() {
        let create =
            "##taskq/v1 {\"rid\":\"r1\",\"op\":\"create\",\"task\":\"s60\",\"subject\":\"Start\",\
                      \"changes\":{\"status\":{\"from\":null,\"to\":\"pending\"}}}";
        // A record names its task by the subject it has AFTER the change, cut like any text.
        let update = |rid: &str, subject: &str, field: &str, to: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"update\",\"task\":\"s60\",\"subject\":{},\
                 \"changes\":{{\"{field}\":{{\"from\":\"\",\"to\":{}}}}}}}",
                serde_json::Value::String(subject.to_string()),
                serde_json::Value::String(to.to_string())
            )
        };
        let row = |fold: &crate::engine::tasks::TaskFold| fold.snapshot().items[0].clone();
        // The record alone, carrying only the subject, then only the active form.
        let mut fold = crate::engine::tasks::TaskFold::default();
        for op in taskq_ops("a0", create)
            .into_iter()
            .chain(taskq_ops(
                "a1",
                &update("r2", "Renamed", "subject", "Renamed"),
            ))
            .chain(taskq_ops(
                "a2",
                &update("r3", "Renamed", "activeForm", "Renaming it"),
            ))
        {
            fold.apply(&op);
        }
        let t = row(&fold);
        assert_eq!(
            (t.subject.as_str(), t.active_form.as_str()),
            ("Renamed", "Renaming it"),
            "a record that moves only the subject, or only the active form, lands"
        );
        // A literal past 120 characters, none of them ASCII: the command has it whole, the
        // record cuts it to 119 characters and an ellipsis.
        let whole: String = "正在处理任务".chars().cycle().take(150).collect();
        let cut = format!("{}…", whole.chars().take(119).collect::<String>());
        fold_call(
            &mut fold,
            "a3",
            &format!("taskq update s60 --active-form '{whole}'"),
            &update("r4", "Renamed", "activeForm", &cut),
        );
        assert_eq!(
            row(&fold).active_form.chars().count(),
            150,
            "the record's cut copy of the active form does not replace the whole text"
        );
        fold_call(
            &mut fold,
            "a4",
            &format!("taskq update s60 --subject '{whole}'"),
            &update("r5", &cut, "subject", &cut),
        );
        assert_eq!(
            row(&fold).subject.chars().count(),
            150,
            "…nor of the subject"
        );
        // A later record names the task by that cut subject; the whole one stays.
        for op in taskq_ops(
            "a5",
            &format!(
                "##taskq/v1 {{\"rid\":\"r6\",\"op\":\"claim\",\"task\":\"s60\",\"subject\":{},\
                 \"changes\":{{\"status\":{{\"from\":\"pending\",\"to\":\"in_progress\"}}}}}}",
                serde_json::Value::String(cut.clone())
            ),
        ) {
            fold.apply(&op);
        }
        assert_eq!(row(&fold).subject, whole);
    }

    /// **#s1053 round 3: a `log` record answers for no mutation.** A note is not the record a
    /// claim, a done or an update prints, so a chain whose mutation went to `/dev/null` and
    /// whose log came back still lost that mutation's record, even when the log names the SAME
    /// task (the case `l3` above names another), and even for a create, whose task only its
    /// record names.
    #[test]
    fn a_log_record_does_not_answer_for_a_lost_mutation() {
        let log = |rid: &str, task: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"log\",\"task\":\"{task}\",\"subject\":\"S\",\
                 \"changes\":{{}}}}"
            )
        };
        let mut fold = crate::engine::tasks::TaskFold::default();
        fold_call(
            &mut fold,
            "g1",
            "taskq update s5 --description \"$D\" > /dev/null && taskq log s5 -m x",
            &log("r1", "s5"),
        );
        fold_call(
            &mut fold,
            "g2",
            "taskq create --subject T > /dev/null && taskq log s9 -m x",
            &log("r2", "s9"),
        );
        assert_eq!(
            fold.snapshot().unheard_ids(),
            vec!["g1", "g2"],
            "the log came back; the mutation's record did not"
        );
    }

    /// **#s1064: only a record a counted verb prints answers for it.** taskq 0.83.5's
    /// `build_records` calls: `create` and `update` print their own op, `claim` prints `claim`,
    /// `unwait` (`--unwait`) or `wait` (refused on a held lock), `done` prints `done` or, for a
    /// recurring task, `run`, and `stop` prints `release`, `retire` or `cancel`. An `archive`,
    /// an `evidence`, a `pass` or an `adopt` for the same task is another command's record, so
    /// it says nothing of the mutation beside it whose record was lost.
    #[test]
    fn only_a_record_a_counted_verb_prints_answers_for_it() {
        let rec = |rid: &str, op: &str, task: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"{op}\",\"task\":\"{task}\",\
                 \"subject\":\"S\",\"changes\":{{}}}}"
            )
        };
        let mut fold = crate::engine::tasks::TaskFold::default();
        // A claim's own `unwait` and `wait` records answer for it.
        fold_call(
            &mut fold,
            "c1",
            "taskq claim s73 --unwait",
            &rec("rc1", "unwait", "s73"),
        );
        fold_call(
            &mut fold,
            "c2",
            "taskq claim s73 -m x",
            &rec("rc2", "wait", "s73"),
        );
        for (call, op) in [
            ("w1", "archive"),
            ("w2", "evidence"),
            ("w3", "pass"),
            ("w4", "adopt"),
        ] {
            fold_call(
                &mut fold,
                call,
                &format!("taskq update s5 --description \"$D\" > /dev/null && taskq {op} s5 x"),
                &rec(&format!("r{call}"), op, "s5"),
            );
        }
        // The records the counted verbs really print still answer for them.
        let state = |rid: &str, op: &str, to: &str| {
            format!(
                "##taskq/v1 {{\"rid\":\"{rid}\",\"op\":\"{op}\",\"task\":\"s7\",\"subject\":\"S\",\
                 \"changes\":{{\"status\":{{\"from\":\"in_progress\",\"to\":\"{to}\"}}}}}}"
            )
        };
        fold_call(
            &mut fold,
            "h1",
            "taskq done s7",
            &state("q1", "run", "pending"),
        );
        fold_call(
            &mut fold,
            "h2",
            "taskq stop s7 --retire -m why",
            &state("q2", "retire", "completed"),
        );
        fold_call(
            &mut fold,
            "h3",
            "taskq stop s7 --release -m x",
            &state("q3", "release", "pending"),
        );
        fold_call(
            &mut fold,
            "h4",
            "taskq stop s7 --cancel -m x",
            &state("q4", "cancel", "cancelled"),
        );
        assert_eq!(
            fold.snapshot().unheard_ids(),
            vec!["w1", "w2", "w3", "w4"],
            "another command's record came back; the update's did not"
        );
    }
}
