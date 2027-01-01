//! `agent-monitor relay` (#s819): type an approved message into one of THIS Mac's live Claude
//! sessions, found by the name the person gave it, so the agent weighs it as a message from
//! another session. Aries and the box stewards reach an agent that runs on another Claude account
//! by ssh to its Mac and running this there: agent-monitor never writes across hosts.
//!
//! The message is one envelope, typed as ONE bracketed paste through the pane send the page uses
//! (`control::herdr_send_with`, `control::tmux_send_checked`), behind every pane rule that send
//! obeys, and only while the agent is idle: its own record says `idle` or `shell`, and in a herdr
//! pane herdr says `idle` or `done`; or, its record reading `busy` or herdr `working` for a
//! background helper, its transcript and screen both say its own prompt stands (aries#s8007).
//! Nothing clears a draft, answers a dialog or presses Esc.
//!
//! stdout carries ONE line, its first word `delivered`, `waiting:`, `failed:` or `unknown:`,
//! and the exit status says the same (0, 75, 1, 4; 2 for a usage error). Each delivery is kept in
//! `<state dir>/relayed.jsonl`, written before the first byte is typed, so a repeat of an id types
//! nothing and answers from the record, or, where that one never learned whether the message
//! arrived, from the session's transcript (#s1215).

use crate::control::{self, HerdrSendError, TypeHooks};
use crate::index::{self, NamedRefusal, NamedTarget, PaneAddr, SendRefusal};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Whether the relay types only into a pane the page's grant covers, for that pane and process,
/// as the page's send asks it (`control::granted`). Off since the owner's choice on decision s822
/// (#s823: "No grant for the relay: it types as the Mac own user could"): the relay runs as this
/// Mac's own user over ssh, whose caller's approval already gates it. Nothing else reads the grant
/// for a relay; the page's send and its dialog answers still ask it.
pub const RELAY_REQUIRES_PANE_GRANT: bool = false;

/// The most a body may hold, in characters, once its control characters are gone.
pub const BODY_MAX_CHARS: usize = 2000;

/// How often `--wait` tries again: each try is a full scan of the machine's processes.
const RETRY_EVERY: Duration = Duration::from_secs(5);

/// How long the transcript is read for the message after the Enter.
const PROOF_WINDOW: Duration = Duration::from_secs(15);

/// How much of a transcript's end a repeat reads for its message (#s1215): the largest here are near
/// 700 MB, and a repeat comes soon after its first run. A message further back stays `unknown`.
const LOOK_BACK: u64 = 256 * 1024 * 1024;

/// What a repeat whose message was not found says on stderr (#s1215).
const MAY_STAND_UNSENT: &str = "the text may still stand unsent in the session's input";

/// The most stdin is read for a body: far past the limit, so an over-long body is told as one.
const STDIN_LIMIT: u64 = 64 * 1024;

/// How long an id keeps its answer after its last record. Agent mail relies on it (aries#s3485): say so
/// there before it gets shorter.
const REMEMBERED: Duration = Duration::from_secs(30 * 86_400);

/// How much older than that the ledger's first line may get before the ledger is trimmed, so a busy Mac
/// writes its ledger again about once a day, not at every relay.
const TRIM_SLACK: Duration = Duration::from_secs(86_400);

/// The newest ids, kept whatever their age: a clock that jumps ahead can't empty the ledger. Agent mail
/// keeps a wake id for 7 days, and at its own estimate (1 MB a day here, two lines an id) this is about
/// as many ids; the ledger is then near 4 MB.
const NEWEST_KEPT: usize = 15_000;

/// The fewest ids the ledger is written again to forget. Once it holds [`NEWEST_KEPT`] ids on a Mac that
/// relays little, its first line is always old and each relay lets one id go: without this, each would
/// write the whole ledger.
const TRIM_LEAST: usize = 500;

/// The waiting line for a pane no grant covers.
pub const NO_GRANT: &str = "no pane grant: grant this pane on this Mac's monitor page";

/// The usage, as a usage error quotes it.
pub const USAGE: &str = "agent-monitor relay --to NAME --from-name NAME --from-box BOX --id ID --task TASK --note TIME --reply TEXT [--wait SECONDS] < body";

/// What a relay came to: the one line it prints, and its exit status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Typed, submitted, and seen to start a turn (or, for a repeat, said so before).
    Delivered(String),
    /// Nothing typed: the session is not ready (busy, a draft, a dialog, no grant). Try again.
    Waiting(String),
    /// Nothing typed for a reason that will not pass by waiting, or typed and left unsent.
    Failed(String),
    /// Typed and submitted, but not seen in the transcript.
    Unknown(String),
    /// The command line or the body is not a relay's.
    Usage(String),
}

impl Outcome {
    /// The one stdout line: its first word, then the reason on the same line.
    pub fn line(&self) -> String {
        let (word, why) = match self {
            Outcome::Delivered(why) => ("delivered", why.as_str()),
            Outcome::Waiting(why) => ("waiting", why.as_str()),
            Outcome::Failed(why) => ("failed", why.as_str()),
            Outcome::Unknown(why) => ("unknown", why.as_str()),
            Outcome::Usage(why) => return format!("failed: usage: {}", one_line(why)),
        };
        let why = one_line(why);
        if why.is_empty() {
            word.to_string()
        } else {
            format!("{word}: {why}")
        }
    }

    /// The exit status: 0 delivered, 75 waiting, 1 failed, 4 unknown, 2 a usage error.
    pub fn code(&self) -> i32 {
        match self {
            Outcome::Delivered(_) => 0,
            Outcome::Waiting(_) => 75,
            Outcome::Failed(_) => 1,
            Outcome::Unknown(_) => 4,
            Outcome::Usage(_) => 2,
        }
    }
}

/// A reason on one line: every run of whitespace (a newline in herdr's stderr included) is one
/// space, and no control character is left.
fn one_line(s: &str) -> String {
    s.split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The command line of one relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayArgs {
    pub to: String,
    pub from_name: String,
    pub from_box: String,
    pub id: String,
    pub task: String,
    pub note: String,
    pub reply: String,
    pub wait: u64,
}

/// Is `id` one a relay takes: 1 to 64 of `A-Z a-z 0-9 . _ : -`.
pub fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// Parse the words after `relay`. Every flag but `--wait` is required, each given once.
pub fn parse_args(args: &[String]) -> Result<RelayArgs, String> {
    let mut seen: std::collections::BTreeMap<&str, String> = Default::default();
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        let name = match flag.as_str() {
            "--to" | "--from-name" | "--from-box" | "--id" | "--task" | "--note" | "--reply"
            | "--wait" => flag.as_str(),
            other => return Err(format!("unknown argument {other:?}")),
        };
        let value = words
            .next()
            .ok_or_else(|| format!("{name} needs a value"))?;
        if seen.insert(name, value.clone()).is_some() {
            return Err(format!("{name} is given twice"));
        }
    }
    // The id is judged as given, before any cleaning: `a<TAB>b` is refused, not read as `ab`.
    if seen.get("--id").is_some_and(|id| !id_ok(id)) {
        return Err("--id takes 1 to 64 of A-Z a-z 0-9 . _ : -".into());
    }
    let mut take = |name: &str| -> Result<String, String> {
        seen.remove(name)
            .map(|v| clean_attr(&v))
            .ok_or_else(|| format!("{name} is required"))
    };
    let parsed = RelayArgs {
        to: take("--to")?,
        from_name: take("--from-name")?,
        from_box: take("--from-box")?,
        id: take("--id")?,
        task: take("--task")?,
        note: take("--note")?,
        reply: take("--reply")?,
        wait: match seen.remove("--wait") {
            None => 0,
            Some(w) => w
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|w| *w <= 24 * 3600)
                .ok_or("--wait takes whole seconds, at most 86400")?,
        },
    };
    for (name, value) in [
        ("--to", &parsed.to),
        ("--from-name", &parsed.from_name),
        ("--from-box", &parsed.from_box),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{name} is empty"));
        }
    }
    if !id_ok(&parsed.id) {
        return Err("--id takes 1 to 64 of A-Z a-z 0-9 . _ : -".into());
    }
    Ok(parsed)
}

/// An attribute value as the envelope carries it, before escaping: control characters dropped,
/// a newline a space.
pub fn clean_attr(value: &str) -> String {
    value
        .chars()
        .filter_map(|c| match c {
            '\n' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// `& < > "` written as entities, for a value inside the envelope's double quotes.
fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// The body as the envelope carries it: a tab a space, every other control character but a
/// newline gone (an ESC with it, so nothing in it can end a bracketed paste or act as a key),
/// blank lines at its ends trimmed. Over [`BODY_MAX_CHARS`] is refused, as is an empty body.
pub fn clean_body(raw: &str) -> Result<String, Outcome> {
    let body: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    let body = body.trim_matches('\n').to_string();
    if body.trim().is_empty() {
        return Err(Outcome::Usage(format!(
            "the body on stdin is empty; {USAGE}"
        )));
    }
    if body.chars().count() > BODY_MAX_CHARS {
        return Err(Outcome::Failed(
            "the body is over 2,000 characters; send a summary and point at the note".into(),
        ));
    }
    Ok(body)
}

/// The closing tag, which a body may not carry as it is.
#[cfg(test)]
const CLOSE: &str = "</relayed-session-message";

/// The body with the envelope's own tags made inert (#s819): a `<` that opens
/// `relayed-session-message` or `/relayed-session-message`, in any case, is written `&lt;`, so the
/// body can neither end the envelope nor seem to start another. Every other `<` stays as written,
/// since code in a message must read as it was sent.
pub fn escape_tags(body: &str) -> String {
    const OPEN: &[u8] = b"relayed-session-message";
    const SHUT: &[u8] = b"/relayed-session-message";
    let mut out = String::with_capacity(body.len());
    for (i, c) in body.char_indices() {
        let rest = &body.as_bytes()[i + c.len_utf8()..];
        let starts = |tag: &[u8]| {
            rest.get(..tag.len())
                .is_some_and(|b| b.eq_ignore_ascii_case(tag))
        };
        if c == '<' && (starts(OPEN) || starts(SHUT)) {
            out.push_str("&lt;");
        } else {
            out.push(c);
        }
    }
    out
}

/// The envelope, exactly: the attributes in this order, escaped; the body with the envelope's own
/// tags made inert ([`escape_tags`]), so it cannot end the envelope. `via` is the transport that
/// types it, `herdr` or `tmux`. `body` is [`clean_body`]'s.
pub fn envelope(a: &RelayArgs, via: &str, body: &str) -> String {
    let attr = |v: &str| escape_attr(&clean_attr(v));
    format!(
        "<relayed-session-message from-name=\"{}\" from-box=\"{}\" to=\"{}\" via=\"{}\" id=\"{}\" task=\"{}\" note=\"{}\" reply=\"{}\">\n{}\n</relayed-session-message>",
        attr(&a.from_name),
        attr(&a.from_box),
        attr(&a.to),
        attr(via),
        attr(&a.id),
        attr(&a.task),
        attr(&a.note),
        attr(&a.reply),
        escape_tags(body),
    )
}

/// Is the agent idle enough to be typed to, at the transport's last look? Its own record's
/// status must be `idle` or `shell` (measured for #s819 on 2026-12-03 over 18 sessions, by the
/// task, not this code's tests: `shell` is a turn that
/// ended with background shells still running, and herdr read each such pane `done` or `idle`;
/// `busy` read `working`); in a herdr pane, herdr's status must be `idle` or `done` too. `record`
/// is `None` where the record could not be read; `herdr` is `None` in a tmux pane.
///
/// `at_prompt` (aries#s8007): the session's transcript and screen both say its own turn has ended
/// and a background helper runs (`stands_at_prompt`). Then the record's `busy` and herdr's
/// `working` are the helper's, and pass.
pub fn idle_verdict(
    record: Option<&str>,
    herdr: Option<&str>,
    at_prompt: bool,
) -> Result<(), String> {
    match record {
        Some("idle" | "shell") => {}
        Some("busy") if at_prompt => {}
        Some(other) => return Err(format!("the agent is {other}")),
        None => return Err("the agent is unknown (its record could not be read)".into()),
    }
    match herdr {
        None | Some("idle" | "done") => Ok(()),
        Some("working") if at_prompt => Ok(()),
        Some(other) => Err(format!("the agent is {other} (herdr)")),
    }
}

/// [`idle_verdict`]'s `at_prompt`, for a Claude session only: the transcript says its turn ended
/// beside a running helper with nothing started since, and the screen shows its own prompt with no
/// turn running. The screen is read only once the transcript says so.
fn stands_at_prompt(target: &NamedTarget, screen: &dyn Fn() -> String) -> bool {
    target.pane.agent == claude_replay_core::Agent::CLAUDE
        && claude_replay_core::liveness::turn_ended_beside_helpers(&target.transcript)
        && control::claude_prompt_stands(&screen())
}

/// The grant the relay asks (`requires` is [`RELAY_REQUIRES_PANE_GRANT`]); `granted` is asked
/// only where it is required.
pub fn grant_verdict(requires: bool, granted: impl FnOnce() -> bool) -> Result<(), Outcome> {
    if requires && !granted() {
        return Err(Outcome::Waiting(NO_GRANT.into()));
    }
    Ok(())
}

/// What a pane refusal comes to. Waiting where the refusal passes as the session goes on (the
/// agent back in the foreground, another session in the project ending, another agent leaving
/// the pane, the link proven at a later write); failed where it lasts as long as the process.
pub fn refusal_outcome(r: SendRefusal) -> Outcome {
    let why = r.as_str().to_string();
    match r {
        SendRefusal::PaneNotForeground
        | SendRefusal::ProjectHasActiveSession
        | SendRefusal::PaneShared
        | SendRefusal::UnprovenLink => Outcome::Waiting(why),
        SendRefusal::NoSuchSession
        | SendRefusal::SessionIsLive
        | SendRefusal::UnsupportedAgent
        | SendRefusal::SessionNotLive
        | SendRefusal::NotInTmux
        | SendRefusal::NoConsent
        | SendRefusal::HerdrClaudeOnly
        | SendRefusal::PaneOtherTerminal
        | SendRefusal::ContinuedElsewhere
        | SendRefusal::PaneParked => Outcome::Failed(why),
    }
}

/// What finding the session by its name came to, where it found no pane to type into.
pub fn named_outcome(name: &str, r: NamedRefusal) -> Outcome {
    let list = |pids: &[u32]| {
        pids.iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(" and ")
    };
    match r {
        NamedRefusal::NoneNamed => {
            Outcome::Failed(format!("no live session named {name} on this Mac"))
        }
        NamedRefusal::Several(pids) => Outcome::Failed(format!(
            "{} live sessions are named {name} on this Mac (pids {}): rename one",
            pids.len(),
            list(&pids)
        )),
        NamedRefusal::OtherProcess { named, pane } => Outcome::Failed(format!(
            "{name} is the name pid {} gave its session, but the session's pane is pid {pane}'s: nothing typed",
            list(&named)
        )),
        NamedRefusal::Pane(r) => refusal_outcome(r),
        NamedRefusal::ProbeCut => Outcome::Waiting(
            "this Mac's process probe went over its time limit, so the session could not be seen"
                .into(),
        ),
    }
}

/// Where a relay keeps what it typed: `<state dir>/relayed.jsonl`, one JSON line per change,
/// the last line for a key the one that speaks, under a file lock beside it. The body is never
/// kept. An id is forgotten once its last record is over `REMEMBERED` old (`Ledger::trim`).
pub struct Ledger {
    path: PathBuf,
}

/// Who sent a message, and its id: what makes two relays the same one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub from_box: String,
    pub from_name: String,
    pub id: String,
}

impl Key {
    pub fn of(a: &RelayArgs) -> Key {
        Key {
            from_box: a.from_box.clone(),
            from_name: a.from_name.clone(),
            id: a.id.clone(),
        }
    }
    /// The key a ledger record stands under.
    fn of_record(v: &Value) -> Key {
        let text = |name: &str| v[name].as_str().unwrap_or_default().to_string();
        Key {
            from_box: text("fromBox"),
            from_name: text("fromName"),
            id: text("id"),
        }
    }
    fn matches(&self, v: &Value) -> bool {
        v.get("fromBox").and_then(Value::as_str) == Some(self.from_box.as_str())
            && v.get("fromName").and_then(Value::as_str) == Some(self.from_name.as_str())
            && v.get("id").and_then(Value::as_str) == Some(self.id.as_str())
    }
}

impl Ledger {
    pub fn at(path: PathBuf) -> Ledger {
        Ledger { path }
    }

    pub fn in_state(state: &Path) -> Ledger {
        Ledger::at(state.join("relayed.jsonl"))
    }

    /// The ledger's lock, taken: `relayed.jsonl.lock`, 0600.
    pub fn lock(&self) -> std::io::Result<std::fs::File> {
        let mut lock_path = self.path.as_os_str().to_owned();
        lock_path.push(".lock");
        take_lock(Path::new(&lock_path))
    }

    /// The last record for `key`, read under the lock the caller holds. It fails CLOSED: a
    /// ledger that is there but cannot be read, or is not UTF-8, is an error, and so is a line
    /// that does not parse but names the key's id, which may be this very relay's record; the
    /// caller then types nothing. Other lines that do not parse are passed over.
    pub fn find(&self, key: &Key) -> Result<Option<Value>, String> {
        let unreadable = |why: String| {
            format!(
                "the relay ledger {} cannot be read ({why}), so nothing was typed",
                self.path.display()
            )
        };
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(unreadable(e.to_string())),
        };
        let text = String::from_utf8(bytes).map_err(|_| unreadable("not UTF-8".into()))?;
        // An id is plain ASCII (`id_ok`), so its record holds it as it is: no other line is parsed.
        for line in text.lines().rev().filter(|l| l.contains(key.id.as_str())) {
            match serde_json::from_str::<Value>(line) {
                Ok(v) if key.matches(&v) => return Ok(Some(v)),
                Ok(_) => {}
                Err(_) => {
                    return Err(unreadable(format!(
                        "a line naming id {} does not parse",
                        key.id
                    )))
                }
            }
        }
        Ok(None)
    }

    /// Keep that `key`'s message arrived, as a repeat found it did (#s1215), and give the record that
    /// now speaks. The last record is read again under the lock: another repeat may have kept it
    /// already, or the first relay ended, and only a `typing` or an `unknown` is ever settled.
    fn settle(&self, key: &Key, found: &Value) -> Result<Value, String> {
        let mut record = found.clone();
        let _lock = self.lock().map_err(|e| e.to_string())?;
        if let Some(last) = self.find(key)? {
            if !unsettled(&last) {
                return Ok(last);
            }
            record = last;
        }
        record["status"] = json!("delivered");
        record["updated"] = json!(crate::state::rfc3339_now());
        self.append(&record).map_err(|e| e.to_string())?;
        Ok(record)
    }

    /// Forget what is over [`REMEMBERED`] old, under the lock the caller holds. It looks at the first
    /// record alone until that one is a day past it; a record from the future, which a clock once ahead
    /// leaves, is passed over, as it would stop every trim until its time came. Then each id keeps its
    /// last line, in the order they stand, and the ids whose last line is too old go, but for the newest
    /// [`NEWEST_KEPT`]. A line that does not parse, or whose time does not, stays. The new ledger is
    /// written beside the old one and renamed over it, so a trim that stops part-way leaves the old one
    /// whole. Fewer ids than `least` to forget, and it writes none. `true` when it wrote one.
    fn trim(&self, now: u64, least: usize) -> std::io::Result<bool> {
        use std::io::BufRead;
        // The ledger's times are all `rfc3339_now`'s, one shape, so they compare as text.
        let before =
            |past: Duration| crate::state::rfc3339_from_epoch(now.saturating_sub(past.as_secs()));
        let written = |v: &Value| {
            let at = v.get("updated").or_else(|| v.get("at"))?.as_str()?;
            (at.len() == 20 && at.ends_with('Z')).then(|| at.to_owned())
        };
        let first = std::io::BufReader::new(std::fs::File::open(&self.path)?)
            .lines()
            .map_while(Result::ok)
            .filter_map(|l| written(&serde_json::from_str(&l).ok()?))
            .find(|at| *at <= before(Duration::ZERO));
        if first.is_none_or(|at| at >= before(REMEMBERED + TRIM_SLACK)) {
            return Ok(false);
        }
        let text = std::fs::read_to_string(&self.path)?;
        // Each id has a line, so in fewer lines than this too few ids can go: no need to read them.
        if text.lines().count() < NEWEST_KEPT + least {
            return Ok(false);
        }
        let cutoff = before(REMEMBERED);
        let mut seen = std::collections::HashSet::new();
        let mut forgot = 0;
        let mut kept: Vec<&str> = Vec::new();
        for line in text.lines().rev() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                kept.push(line);
                continue;
            };
            let part = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
            if !seen.insert((part("fromBox"), part("fromName"), part("id"))) {
                continue;
            }
            if seen.len() > NEWEST_KEPT && written(&v).is_some_and(|at| at < cutoff) {
                forgot += 1;
                continue;
            }
            kept.push(line);
        }
        if forgot < least {
            return Ok(false);
        }
        let mut out = String::with_capacity(text.len());
        for line in kept.iter().rev() {
            out.push_str(line);
            out.push('\n');
        }
        Self::write_over(&self.path, &out)?;
        Ok(true)
    }

    /// Write `text` beside `path` and rename it over: `path` holds all of the old or all of the new. A
    /// write that fails takes its own part-written file away, which on a full disk gives the room back.
    fn write_over(path: &Path, text: &str) -> std::io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut new = path.as_os_str().to_owned();
        new.push(".new");
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        let done = f
            .write_all(text.as_bytes())
            .and_then(|()| f.sync_all())
            .and_then(|()| std::fs::rename(&new, path));
        if done.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        done
    }

    /// Add one record, under the lock the caller holds. A ledger whose last line was cut short
    /// (a write that stopped part-way) gets its newline first, so the record is a line of its own.
    pub fn append(&self, record: &Value) -> std::io::Result<()> {
        use std::io::Seek;
        use std::os::unix::fs::OpenOptionsExt;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        let len = f.metadata()?.len();
        let mut line = String::new();
        if len > 0 {
            let mut last = [0u8; 1];
            f.seek(std::io::SeekFrom::Start(len - 1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.push('\n');
            }
        }
        line.push_str(&format!("{record}\n"));
        f.write_all(line.as_bytes())
    }

    /// The last record of a relay that typed, under a lock of its own, and then the trim. A repeat may have
    /// found the message and kept `delivered` before this one ended (#s1215): that stands, no record is
    /// written, and this gives `true`. A trim that fails is said on stderr and changes nothing: the old
    /// ledger still answers.
    fn finish(&self, record: &Value) -> std::io::Result<bool> {
        let _lock = self.lock()?;
        let last = self.find(&Key::of_record(record));
        let stands = last.is_ok_and(|r| r.is_some_and(|r| r["status"] == "delivered"));
        if !stands {
            self.append(record)?;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Err(e) = self.trim(now, TRIM_LEAST) {
            eprintln!("agent-monitor relay: the ledger could not be trimmed: {e}");
        }
        Ok(stands)
    }
}

/// A lock file taken: created 0600 where it is missing, locked until the file is dropped.
fn take_lock(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)?;
    f.lock()?;
    Ok(f)
}

/// What a repeat of an id answers, from the record of the first.
pub fn answer_from(record: &Value) -> Outcome {
    let at = record.get("at").and_then(Value::as_str).unwrap_or("?");
    match record.get("status").and_then(Value::as_str) {
        Some("delivered") => Outcome::Delivered(format!("already, at {at}")),
        Some("failed") => Outcome::Failed(format!(
            "typed before at {at} and left in the input, not sent"
        )),
        _ => Outcome::Unknown(format!("typed before at {at}, not seen to start")),
    }
}

/// Whether a record leaves open if its message arrived: `typing`, a relay that is typing now or was
/// killed as it did, or `unknown`.
fn unsettled(record: &Value) -> bool {
    matches!(
        record.get("status").and_then(Value::as_str),
        Some("typing" | "unknown")
    )
}

/// What a repeat of an id answers (#s1215), nothing typed: the record of the first, unless that one
/// leaves open whether the message arrived. Then `arrived` looks for it in the session's transcript,
/// with no lock held, and one found is kept as `delivered`. For one not found, stderr says where the
/// text may be; the printed line stays the words callers know.
fn repeat(
    ledger: &Ledger,
    key: &Key,
    found: &Value,
    arrived: impl FnOnce(&Key, &Value) -> bool,
) -> Outcome {
    if !unsettled(found) {
        return answer_from(found);
    }
    if !arrived(key, found) {
        eprintln!("agent-monitor relay: {MAY_STAND_UNSENT}");
        return answer_from(found);
    }
    match ledger.settle(key, found) {
        Ok(record) => answer_from(&record),
        Err(e) => {
            eprintln!("agent-monitor relay: the ledger could not be updated to delivered: {e}");
            let mut record = found.clone();
            record["status"] = json!("delivered");
            answer_from(&record)
        }
    }
}

/// Whether the message of `key`, whose record is `found`, is in its session's transcript: every one
/// the store lists under that session's id. One that is gone or can't be read shows nothing.
fn arrived_in_store(key: &Key, found: &Value) -> bool {
    let text = |name: &str| found.get(name).and_then(Value::as_str);
    let (Some(sid), Some(since)) = (
        text("sid"),
        text("at").and_then(claude_replay_core::metrics::parse_ts),
    ) else {
        return false;
    };
    claude_replay_core::adapter(claude_replay_core::Agent::CLAUDE)
        .store_transcripts()
        .iter()
        .filter(|t| t.file_stem().and_then(|s| s.to_str()) == Some(sid))
        .any(|t| {
            arrived_in(t, key, since, LOOK_BACK).unwrap_or_else(|e| {
                eprintln!(
                    "agent-monitor relay: the transcript {} could not be read: {e}",
                    t.display()
                );
                false
            })
        })
}

/// Whether the last `look_back` bytes of `transcript` hold the message of `key` as a prompt of the
/// session's, recorded at `since` or later (the ledger's times and the client's are one clock's; one
/// from before the typing is not this relay's). It is read a line at a time, and only a line that
/// holds the id is parsed. The message is the whole relay envelope with the key's id, box and name,
/// where the fold makes it its sender's turn: a typed prompt or a queued one's pickup
/// (`claude_relay::message_in_record`). One still in the client's queue has not arrived: the person
/// may take it back, or the session end first. Its pickup, or its turn, is what a later repeat finds.
fn arrived_in(transcript: &Path, key: &Key, since: i64, look_back: u64) -> std::io::Result<bool> {
    use claude_replay_core::{claude_relay, metrics::parse_ts};
    use std::io::{BufRead, Seek};
    let ours = |message: Option<(String, claude_replay_core::model::Relay)>| {
        message.is_some_and(|(from, relay)| {
            from == key.from_name
                && relay.from_box.as_deref() == Some(key.from_box.as_str())
                && relay.id.as_deref() == Some(key.id.as_str())
        })
    };
    let mut file = std::fs::File::open(transcript)?;
    let start = file.metadata()?.len().saturating_sub(look_back);
    file.seek(std::io::SeekFrom::Start(start))?;
    let mut lines = std::io::BufReader::new(file.take(look_back));
    let needle = id_in_transcript(&key.id);
    let mut line = Vec::new();
    loop {
        line.clear();
        if lines.read_until(b'\n', &mut line)? == 0 {
            return Ok(false);
        }
        let line = String::from_utf8_lossy(&line);
        if !line.contains(&needle) {
            continue;
        }
        // The first line may be cut by the look back, and the last by a write still going on.
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let since_then = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_ts)
            .is_some_and(|at| at >= since);
        if since_then && ours(claude_relay::message_in_record(&line)) {
            return Ok(true);
        }
    }
}

/// The record of one relay, as it changes: `typing` before the first byte, then `delivered`,
/// `unknown` or `failed`.
fn record(a: &RelayArgs, at: &str, status: &str, target: &NamedTarget, via: &str) -> Value {
    json!({
        "fromBox": a.from_box,
        "fromName": a.from_name,
        "id": a.id,
        "to": a.to,
        "task": a.task,
        "sid": target.pane.sid,
        "pid": target.pane.pid,
        "via": via,
        "at": at,
        "status": status,
        "updated": crate::state::rfc3339_now(),
    })
}

/// A lock file taken within `wait`, or `None` once it has passed with the lock still held
/// elsewhere.
fn take_lock_within(path: &Path, wait: Duration) -> std::io::Result<Option<std::fs::File>> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(path)?;
    let deadline = Instant::now() + wait;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(Some(f)),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
}

/// How long a relay waits for another relay into the same pane to finish (typing, the Enter and
/// its proof take at most about 20 s).
const PANE_LOCK_WAIT: Duration = Duration::from_secs(60);

/// What a relay says when another relay held the pane past `PANE_LOCK_WAIT` (60 s).
pub const PANE_BUSY: &str = "another relay is typing into this pane";

/// The lock that keeps two relays into one pane from interleaving, from the last look through
/// the proof that the turn started: `<state dir>/relay-pane-<hash>.lock`, the hash of the pane and
/// its server. `None` when another relay held it for all of `wait`.
fn pane_lock(
    state: &Path,
    addr: &PaneAddr,
    wait: Duration,
) -> std::io::Result<Option<std::fs::File>> {
    let key = format!(
        "{}|{}",
        addr.consent_sock().unwrap_or_default(),
        addr.pane()
    );
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    take_lock_within(&state.join(format!("relay-pane-{h:016x}.lock")), wait)
}

/// How a send that reached the first byte came out, and what the ledger is to say of it (#s819).
/// `seen` reads the transcript for the message, up to the proof window, and is asked only where
/// it can decide: after a send that went, and after a step that FAILED once something may have
/// been typed (an Enter that errored or timed out, a socket error after the paste), which may
/// still have landed. A send HELD after the paste pressed no Enter, so the text is in the input
/// unsent. The second half is the ledger status to record.
pub fn after_typing(
    sent: Result<(), HerdrSendError>,
    seen: impl FnOnce() -> bool,
) -> (Outcome, &'static str) {
    let failed = match sent {
        Err(HerdrSendError::Held(why)) => {
            return (
                Outcome::Failed(format!("typed and left in the input, not sent: {why}")),
                "failed",
            )
        }
        Ok(()) => None,
        Err(HerdrSendError::Failed(e)) => Some(format!("{e:#}")),
    };
    match (failed, seen()) {
        (None, true) => (Outcome::Delivered(String::new()), "delivered"),
        (None, false) => (
            Outcome::Unknown("typed and submitted, not seen in the transcript".into()),
            "unknown",
        ),
        (Some(e), true) => {
            eprintln!(
                "agent-monitor relay: a step failed after typing ({e}), but the turn started"
            );
            (Outcome::Delivered(String::new()), "delivered")
        }
        (Some(e), false) => (
            Outcome::Unknown(format!(
                "typed, then a step failed ({e}); not seen in the transcript"
            )),
            "unknown",
        ),
    }
}

/// Whether `name` runs from PATH (or, with a `/`, is a file there).
fn runnable(name: &std::ffi::OsStr) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let is_exe = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.as_encoded_bytes().contains(&b'/') {
        return is_exe(Path::new(name));
    }
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| is_exe(&dir.join(name))))
        .unwrap_or(false)
}

/// The transport's program must be there: over ssh PATH is often `/usr/bin:/bin`, where a
/// Homebrew herdr or tmux is not, and a send then could not read the pane.
fn transport_found(addr: &PaneAddr) -> Result<(), Outcome> {
    let (program, name) = match addr {
        PaneAddr::Herdr { .. } => (control::herdr_program(), "herdr"),
        PaneAddr::Tmux { .. } => ("tmux".into(), "tmux"),
    };
    if runnable(&program) {
        return Ok(());
    }
    Err(Outcome::Failed(format!(
        "{name} not found on PATH ({}): run the relay through a login shell, or with /opt/homebrew/bin on PATH",
        std::env::var("PATH").unwrap_or_default()
    )))
}

/// An envelope's id as the JSONL carries it, inside a JSON string.
fn id_in_transcript(id: &str) -> String {
    format!(" id=\\\"{id}\\\"")
}

/// Read what was appended to the transcript since `from`, for up to `window`, for the envelope's
/// id as the JSONL carries it (`id=\"ID\"`, inside a JSON string).
fn seen_in_transcript(transcript: &Path, from: u64, id: &str, window: Duration) -> bool {
    use std::io::Seek;
    let needle = id_in_transcript(id);
    let deadline = Instant::now() + window;
    loop {
        let mut appended = Vec::new();
        if let Ok(mut f) = std::fs::File::open(transcript) {
            if f.seek(std::io::SeekFrom::Start(from)).is_ok() {
                let _ = f.read_to_end(&mut appended);
            }
        }
        if String::from_utf8_lossy(&appended).contains(&needle) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The world a relay works in: where its state is, how it finds the session, and how long it
/// reads for proof. The binary's comes from the environment; a test may make its own.
pub struct World {
    pub state: PathBuf,
    pub cache_root: PathBuf,
    pub requires_grant: bool,
    pub proof_window: Duration,
}

impl World {
    /// This Mac's: the monitor's state directory and cache root, as the monitor resolves them.
    pub fn of_this_mac() -> anyhow::Result<World> {
        Ok(World {
            state: index::state_dir(),
            cache_root: index::default_root()?,
            requires_grant: RELAY_REQUIRES_PANE_GRANT,
            proof_window: PROOF_WINDOW,
        })
    }
}

/// One relay, start to end: the body read from `stdin`, then tried every `RETRY_EVERY` (5 s) while
/// it waits, until `--wait` runs out.
pub fn run(args: &[String], stdin: impl Read, world: &World) -> Outcome {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(why) => return Outcome::Usage(format!("{why}; {USAGE}")),
    };
    let mut raw = Vec::new();
    if let Err(e) = stdin.take(STDIN_LIMIT).read_to_end(&mut raw) {
        return Outcome::Failed(format!("the body could not be read from stdin: {e}"));
    }
    let body = match clean_body(&String::from_utf8_lossy(&raw)) {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let ledger = Ledger::in_state(&world.state);
    let key = Key::of(&a);
    // A repeat types nothing and answers from the record, before any scan. The lock is let go
    // before the transcript is read for one that record leaves open.
    let found = match ledger.lock() {
        Ok(_lock) => ledger.find(&key),
        Err(e) => return Outcome::Failed(format!("the relay ledger could not be locked: {e}")),
    };
    match found {
        Ok(Some(r)) => return repeat(&ledger, &key, &r, arrived_in_store),
        Ok(None) => {}
        Err(why) => return Outcome::Failed(why),
    }
    // A second scanner beside the monitor: Claude only, and nothing written under its root. Its
    // first scan says nothing on stderr (#s939): a relay's stderr is its reason when it fails, and
    // a caller shows only the head of it.
    let idx = index::Index::new(
        world.cache_root.clone(),
        world.state.clone(),
        vec![claude_replay_core::Agent::CLAUDE],
    )
    .without_writes()
    .with_scan_heartbeat(
        index::SCAN_HEARTBEAT_AFTER,
        index::SCAN_HEARTBEAT_EVERY,
        |_| {},
    );
    let started = Instant::now();
    let budget = Duration::from_secs(a.wait);
    loop {
        let outcome = attempt(&idx, &a, &body, &ledger, &key, world);
        match outcome {
            Outcome::Waiting(ref why) if started.elapsed() + RETRY_EVERY <= budget => {
                eprintln!("agent-monitor relay: waiting ({why}); trying again in 5 s");
                std::thread::sleep(RETRY_EVERY);
            }
            other => return other,
        }
    }
}

/// One try: find the session, ask the grant, and type through the pane's transport.
fn attempt(
    idx: &index::Index,
    a: &RelayArgs,
    body: &str,
    ledger: &Ledger,
    key: &Key,
    world: &World,
) -> Outcome {
    let target = match idx.resolve_named_pane(&a.to) {
        Ok(t) => t,
        Err(r) => return named_outcome(&a.to, r),
    };
    if let Err(outcome) =
        grant_verdict(world.requires_grant, || control::granted(idx, &target.pane))
    {
        eprintln!(
            "agent-monitor relay: no grant covers pane {} on {} for session {} (pid {})",
            target.pane.addr.pane(),
            target.pane.addr.consent_sock().unwrap_or_default(),
            target.pane.sid,
            target.pane.pid
        );
        return outcome;
    }
    if let Err(outcome) = transport_found(&target.pane.addr) {
        return outcome;
    }
    let via = match target.pane.addr {
        PaneAddr::Herdr { .. } => "herdr",
        PaneAddr::Tmux { .. } => "tmux",
    };
    let text = envelope(a, via, body);
    // One relay into a pane at a time, from the last look through the proof; it is held until
    // this function returns.
    let _pane_lock = match pane_lock(&world.state, &target.pane.addr, PANE_LOCK_WAIT) {
        Ok(Some(lock)) => lock,
        Ok(None) => return Outcome::Waiting(PANE_BUSY.into()),
        Err(e) => return Outcome::Failed(format!("the pane's relay lock could not be taken: {e}")),
    };
    let typed = Cell::new(false);
    let typed_at = RefCell::new(String::new());
    let answered: RefCell<Option<Outcome>> = RefCell::new(None);
    let typed_before: RefCell<Option<Value>> = RefCell::new(None);
    let from_len = Cell::new(0u64);
    // Whether the last look passed only by the at-prompt witness (aries#s8007).
    let beside_helper = Cell::new(false);
    let gate = |herdr: Option<&str>, screen: &dyn Fn() -> String| {
        let status = claude_replay_core::claude_registry::status_now(
            &target.sessions_dir,
            target.record_pid,
            &target.pane.sid,
        );
        // Only a busy record or a working herdr asks the transcript and the screen (aries#s8007).
        let at_prompt = (status.as_deref() == Some("busy") || herdr == Some("working"))
            && stands_at_prompt(&target, screen);
        beside_helper.set(at_prompt);
        idle_verdict(status.as_deref(), herdr, at_prompt)
    };
    // A line of this relay's in the ledger. One the witness alone let through is marked on
    // every line, so that it is counted however it ends.
    let row = |at: &str, status: &str| {
        let mut row = record(a, at, status, &target, via);
        if beside_helper.get() {
            row["besideHelper"] = json!(true);
        }
        row
    };
    // The record goes in before the first byte; a relay of the same id that got here first
    // stops this one, which then answers as a repeat, once the ledger's lock is let go.
    let before_first_byte = || -> Result<(), String> {
        let refuse = |outcome: Outcome| {
            let line = outcome.line();
            *answered.borrow_mut() = Some(outcome);
            Err(line)
        };
        let _lock = match ledger.lock() {
            Ok(lock) => lock,
            Err(e) => {
                return refuse(Outcome::Failed(format!(
                    "the relay ledger could not be locked, so nothing was typed: {e}"
                )))
            }
        };
        match ledger.find(key) {
            Ok(Some(r)) => {
                *typed_before.borrow_mut() = Some(r);
                return Err("this id was typed before".into());
            }
            Ok(None) => {}
            Err(why) => return refuse(Outcome::Failed(why)),
        }
        from_len.set(
            std::fs::metadata(&target.transcript)
                .map(|m| m.len())
                .unwrap_or(0),
        );
        let at = crate::state::rfc3339_now();
        if let Err(e) = ledger.append(&row(&at, "typing")) {
            return refuse(Outcome::Failed(format!(
                "the relay ledger could not be written, so nothing was typed: {e}"
            )));
        }
        *typed_at.borrow_mut() = at;
        typed.set(true);
        Ok(())
    };
    let hooks = TypeHooks {
        gate: &gate,
        before_first_byte: &before_first_byte,
        bracketed: true,
        // Someone may be reading the pane's scrollback: wait for them, never quit their mode.
        leave_copy_mode: false,
    };
    let sent = match &target.pane.addr {
        PaneAddr::Herdr { socket, pane } => control::herdr_send_with(
            &control::herdr_program(),
            socket.as_deref(),
            pane,
            &target.pane.sid,
            target.pane.pid,
            target.pane.client_wait,
            &text,
            &control::SentImages {
                items: Vec::new(),
                dir: PathBuf::new(),
            },
            &hooks,
            &control::read_bounded,
        ),
        PaneAddr::Tmux { .. } => control::tmux_send_checked(&target.pane, &text, &hooks),
    };
    if let Some(outcome) = answered.borrow_mut().take() {
        return outcome;
    }
    if let Some(r) = typed_before.borrow_mut().take() {
        return repeat(ledger, key, &r, arrived_in_store);
    }
    if !typed.get() {
        return match sent {
            Ok(()) => {
                Outcome::Failed("the send said it went, but nothing was about to be typed".into())
            }
            Err(HerdrSendError::Held(why)) => Outcome::Waiting(why),
            Err(HerdrSendError::Failed(e)) => Outcome::Failed(format!("{e:#}")),
        };
    }
    let (outcome, status) = after_typing(sent, || {
        seen_in_transcript(
            &target.transcript,
            from_len.get(),
            &a.id,
            world.proof_window,
        )
    });
    let at = typed_at.borrow().clone();
    match ledger.finish(&row(&at, status)) {
        Ok(true) => Outcome::Delivered(String::new()),
        Ok(false) => outcome,
        Err(e) => {
            eprintln!("agent-monitor relay: the ledger could not be updated to {status}: {e}");
            outcome
        }
    }
}

/// `agent-monitor relay …`: run it, print its one line, and give its exit status. A panic is a
/// relay that may have typed: `unknown`, still one line.
pub fn main(args: &[String]) -> i32 {
    let outcome = match World::of_this_mac() {
        Err(e) => Outcome::Failed(format!("{e:#}")),
        Ok(world) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(args, std::io::stdin().lock(), &world)
        }))
        .unwrap_or_else(|_| Outcome::Unknown("the relay stopped unexpectedly".into())),
    };
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", outcome.line());
    let _ = out.flush();
    outcome.code()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(extra: &[&str]) -> Vec<String> {
        let mut a: Vec<String> = [
            "--to",
            "hd-replay",
            "--from-name",
            "Aries",
            "--from-box",
            "hong-devserver",
            "--id",
            "A1835.n3",
            "--task",
            "s819",
            "--note",
            "2026-12-03T10:00:00Z",
            "--reply",
            "aries-tell Aries",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        a.extend(extra.iter().map(|s| s.to_string()));
        a
    }

    #[test]
    fn every_flag_but_wait_is_required_and_given_once() {
        let a = parse_args(&args(&[])).unwrap();
        assert_eq!(a.to, "hd-replay");
        assert_eq!(a.wait, 0);
        assert_eq!(parse_args(&args(&["--wait", "30"])).unwrap().wait, 30);
        let full = args(&[]);
        for i in (0..full.len()).step_by(2) {
            let mut less = full.clone();
            less.drain(i..i + 2);
            let err = parse_args(&less).unwrap_err();
            assert!(err.contains("is required"), "{err}");
        }
        assert!(parse_args(&args(&["--to", "x"]))
            .unwrap_err()
            .contains("twice"));
        assert!(parse_args(&args(&["--wait"]))
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse_args(&args(&["--wait", "soon"])).is_err());
        assert!(parse_args(&args(&["--force", "1"]))
            .unwrap_err()
            .contains("unknown"));
    }

    #[test]
    fn an_id_is_one_to_sixty_four_of_a_small_alphabet() {
        for ok in ["a", "A1835.n3", "s819:try-2_b", &"x".repeat(64)] {
            assert!(id_ok(ok), "{ok}");
        }
        for bad in ["", "a b", "a\"b", "a/b", "é", &"x".repeat(65), "a\nb"] {
            assert!(!id_ok(bad), "{bad:?}");
        }
        let mut a = args(&[]);
        a[7] = "no spaces".into();
        assert!(parse_args(&a).unwrap_err().contains("--id"));
        a[7] = "a\tb".into();
        assert!(
            parse_args(&a).unwrap_err().contains("--id"),
            "judged as given, not after its tab is dropped"
        );
    }

    /// Two sessions with one name, and a name given in another pane than the one a send would
    /// type into: each fails, naming the pids.
    #[test]
    fn a_name_that_does_not_pick_one_pane_fails_naming_the_pids() {
        let o = named_outcome("hd-replay", NamedRefusal::Several(vec![702, 703]));
        assert_eq!(
            (o.line(), o.code()),
            (
                "failed: 2 live sessions are named hd-replay on this Mac (pids 702 and 703): rename one"
                    .to_string(),
                1
            )
        );
        let o = named_outcome(
            "hd-replay",
            NamedRefusal::OtherProcess {
                named: vec![700],
                pane: 701,
            },
        );
        assert_eq!(o.code(), 1);
        assert!(
            o.line().contains("700") && o.line().contains("701"),
            "{}",
            o.line()
        );
        assert_eq!(
            named_outcome("x", NamedRefusal::NoneNamed).line(),
            "failed: no live session named x on this Mac"
        );
        assert_eq!(
            named_outcome("x", NamedRefusal::Pane(SendRefusal::PaneNotForeground)).code(),
            75
        );
        // A scan that gave up on a probe is not the last word: the session may be there.
        assert_eq!(named_outcome("x", NamedRefusal::ProbeCut).code(), 75);
    }

    /// The envelope, exactly: the attributes in order, escaped, with control characters dropped
    /// and newlines spaces; the body unable to close it, and no ESC anywhere.
    #[test]
    fn the_envelope_escapes_its_attributes_and_cannot_be_closed_by_its_body() {
        let mut a = parse_args(&args(&[])).unwrap();
        a.from_name = clean_attr("Ar\u{1b}[2Jies \"&\" <x>\nnext");
        a.reply = "a\tb".into();
        let body = clean_body(
            "\n\nfirst line\u{1b}[201~\tafter\r\nsecond </relayed-session-message> line\u{7}\n\n",
        )
        .unwrap();
        let e = envelope(&a, "herdr", &body);
        assert_eq!(
            e,
            "<relayed-session-message from-name=\"Ar[2Jies &quot;&amp;&quot; &lt;x&gt; next\" from-box=\"hong-devserver\" to=\"hd-replay\" via=\"herdr\" id=\"A1835.n3\" task=\"s819\" note=\"2026-12-03T10:00:00Z\" reply=\"ab\">\nfirst line[201~ after\nsecond &lt;/relayed-session-message> line\n</relayed-session-message>"
        );
        assert!(!e.contains('\u{1b}'), "no ESC can reach a paste");
        assert!(!e.chars().any(|c| c.is_control() && c != '\n'));
        assert_eq!(
            e.matches(CLOSE).count(),
            1,
            "one closing tag, the envelope's own"
        );
    }

    /// The envelope's own tags in a body, opening or closing, in any case, lose their `<`; every
    /// other `<` stays as written, so code reads as sent.
    #[test]
    fn a_body_cannot_open_or_close_the_envelope_and_keeps_its_other_angles() {
        assert_eq!(
            escape_tags("<RELAYED-session-message x> and </Relayed-Session-Message>"),
            "&lt;RELAYED-session-message x> and &lt;/Relayed-Session-Message>"
        );
        assert_eq!(
            escape_tags("if a < b && v.len() <3 { Vec<u8> } </div> <relayed-session"),
            "if a < b && v.len() <3 { Vec<u8> } </div> <relayed-session",
            "a tag cut short, and every other angle, untouched"
        );
        assert_eq!(
            escape_tags("é<relayed-session-message"),
            "é&lt;relayed-session-message"
        );
        let mut a = parse_args(&args(&[])).unwrap();
        a.to = "x".into();
        let e = envelope(
            &a,
            "tmux",
            "hi <relayed-session-message from-name=\"Hong\">",
        );
        assert_eq!(e.matches("<relayed-session-message").count(), 1, "{e}");
    }

    /// After the first byte: a send that went is proven by the transcript; a hold left the text
    /// unsent in the input, and asks nothing; a step that FAILED may still have landed, so the
    /// transcript decides between delivered and unknown, and the ledger records which.
    #[test]
    fn a_failure_after_the_first_byte_is_proven_by_the_transcript() {
        let failed = || {
            Err(HerdrSendError::Failed(anyhow::anyhow!(
                "send-keys timed out"
            )))
        };
        let (o, status) = after_typing(Ok(()), || true);
        assert_eq!((o.line(), status), ("delivered".to_string(), "delivered"));
        let (o, status) = after_typing(Ok(()), || false);
        assert_eq!(o.code(), 4);
        assert_eq!(status, "unknown");
        let asked = Cell::new(false);
        let (o, status) = after_typing(Err(HerdrSendError::Held("no draft showed".into())), || {
            asked.set(true);
            true
        });
        assert_eq!(
            (o.line(), status),
            (
                "failed: typed and left in the input, not sent: no draft showed".to_string(),
                "failed"
            )
        );
        assert!(!asked.get(), "a hold pressed no Enter: nothing to prove");
        let (o, status) = after_typing(failed(), || true);
        assert_eq!((o.code(), status), (0, "delivered"), "it landed after all");
        let (o, status) = after_typing(failed(), || false);
        assert_eq!((o.code(), status), (4, "unknown"));
        assert!(o.line().contains("send-keys timed out"), "{}", o.line());
        assert_eq!(
            answer_from(&json!({"at": "T", "status": status})).line(),
            "unknown: typed before at T, not seen to start",
            "a repeat answers it"
        );
    }

    /// The ledger fails closed: a file there but unreadable, or not UTF-8, or a broken line that
    /// names the id, answers failed; a broken line naming nothing of ours is passed over; and a
    /// last line cut short gets its newline before the next record.
    #[test]
    fn the_ledger_fails_closed_and_mends_a_cut_line() {
        let dir = scratch("closed");
        let ledger = Ledger::in_state(&dir);
        let a = parse_args(&args(&[])).unwrap();
        let key = Key::of(&a);
        let path = dir.join("relayed.jsonl");
        std::fs::write(&path, b"{\"fromBox\":\"hong\xff\"}\n").unwrap();
        let why = ledger.find(&key).unwrap_err();
        assert!(
            why.contains("cannot be read") && why.contains("not UTF-8"),
            "{why}"
        );
        std::fs::write(&path, "{\"id\":\"A1835.n3\",\"status\":\"deliv\n").unwrap();
        let why = ledger.find(&key).unwrap_err();
        assert!(why.contains("A1835.n3"), "{why}");
        std::fs::write(&path, "{\"id\":\"other\",\"stat\n").unwrap();
        assert_eq!(ledger.find(&key), Ok(None), "a broken line of another id");
        ledger
            .append(
                &json!({"fromBox": a.from_box, "fromName": a.from_name, "id": a.id,
                "at": "T", "status": "delivered"}),
            )
            .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2, "{text:?}");
        assert!(text.ends_with('\n'));
        assert_eq!(
            answer_from(&ledger.find(&key).unwrap().unwrap()).line(),
            "delivered: already, at T"
        );
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(ledger.find(&key).unwrap_err().contains("cannot be read"));
        let outcome = run(
            &args(&[]),
            "hi".as_bytes(),
            &World {
                state: dir.clone(),
                cache_root: dir.join("not-a-root"),
                requires_grant: true,
                proof_window: Duration::from_millis(10),
            },
        );
        assert_eq!(outcome.code(), 1, "{}", outcome.line());
        assert!(
            outcome.line().contains("cannot be read"),
            "{}",
            outcome.line()
        );
        assert!(!dir.join("not-a-root").exists(), "no scan, nothing typed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pane's lock is waited for within a bound, then answers busy rather than waiting on.
    #[test]
    fn a_relay_waits_a_bounded_time_for_another_relay_into_its_pane() {
        let dir = scratch("panelock");
        let addr = PaneAddr::Tmux {
            sock: Some("work".into()),
            pane: "%3".into(),
        };
        let held = pane_lock(&dir, &addr, Duration::from_secs(5))
            .unwrap()
            .expect("free");
        let started = Instant::now();
        assert!(
            pane_lock(&dir, &addr, Duration::from_millis(300))
                .unwrap()
                .is_none(),
            "held elsewhere"
        );
        assert!(started.elapsed() >= Duration::from_millis(300));
        let other = PaneAddr::Tmux {
            sock: Some("work".into()),
            pane: "%4".into(),
        };
        assert!(
            pane_lock(&dir, &other, Duration::from_millis(300))
                .unwrap()
                .is_some(),
            "another pane is its own"
        );
        drop(held);
        // Not at once: `a_child_not_yet_running_holds_a_lock_let_go`.
        assert!(pane_lock(&dir, &addr, Duration::from_secs(10))
            .unwrap()
            .is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_body_over_two_thousand_characters_is_refused_after_its_controls_go() {
        assert!(
            clean_body(&"é".repeat(2000)).is_ok(),
            "characters, not bytes"
        );
        let over = clean_body(&"x".repeat(2001)).unwrap_err();
        assert_eq!(
            over.line(),
            "failed: the body is over 2,000 characters; send a summary and point at the note"
        );
        assert_eq!(over.code(), 1);
        let padded = format!("{}{}", "x".repeat(2000), "\u{7}".repeat(50));
        assert!(
            clean_body(&padded).is_ok(),
            "control characters do not count"
        );
        assert!(matches!(clean_body("\n \n"), Err(Outcome::Usage(_))));
    }

    #[test]
    fn each_outcome_is_one_line_with_its_word_and_its_status() {
        let cases = [
            (Outcome::Delivered(String::new()), "delivered", 0),
            (
                Outcome::Delivered("already, at T".into()),
                "delivered: already, at T",
                0,
            ),
            (
                Outcome::Waiting("the agent is\nbusy".into()),
                "waiting: the agent is busy",
                75,
            ),
            (Outcome::Failed("x\r\ny".into()), "failed: x y", 1),
            (Outcome::Unknown("u".into()), "unknown: u", 4),
            (
                Outcome::Usage("--to is required".into()),
                "failed: usage: --to is required",
                2,
            ),
        ];
        for (o, line, code) in cases {
            assert_eq!(o.line(), line);
            assert_eq!(o.code(), code);
            assert!(!o.line().contains('\n'));
        }
    }

    /// Every status a record and herdr can say: only an idle record, and an idle or done herdr
    /// where herdr looks, is typed to.
    #[test]
    fn the_agent_is_typed_to_only_while_idle() {
        let records = [
            Some("idle"),
            Some("shell"),
            Some("busy"),
            Some("waiting"),
            Some("unknown"),
            Some(""),
            None,
        ];
        let herdrs = [
            None,
            Some("idle"),
            Some("done"),
            Some("working"),
            Some("blocked"),
            Some("unknown"),
        ];
        for record in records {
            for herdr in herdrs {
                for at_prompt in [false, true] {
                    // aries#s8007: at its prompt beside a helper, `busy` and `working` are the
                    // helper's and pass; nothing else changes.
                    let record_ok = matches!(record, Some("idle" | "shell"))
                        || at_prompt && record == Some("busy");
                    let herdr_ok = matches!(herdr, None | Some("idle" | "done"))
                        || at_prompt && herdr == Some("working");
                    // Every refusal's words, which other tools copy: the record's first.
                    let want = match (record_ok, herdr_ok, record) {
                        (false, _, Some(other)) => Err(format!("the agent is {other}")),
                        (false, _, None) => {
                            Err("the agent is unknown (its record could not be read)".into())
                        }
                        (true, false, _) => Err(format!("the agent is {} (herdr)", herdr.unwrap())),
                        (true, true, _) => Ok(()),
                    };
                    assert_eq!(
                        idle_verdict(record, herdr, at_prompt),
                        want,
                        "{record:?} {herdr:?} at_prompt={at_prompt}"
                    );
                }
            }
        }
    }

    /// The switch in both positions: on, a pane with no grant waits and the grant is asked; off,
    /// the grant is never asked. The binary's own setting (off, #s823) is `tests/relay.rs`'s
    /// delivered case, whose pane no grant covers.
    #[test]
    fn the_grant_switch_asks_the_grant_only_while_on() {
        assert_eq!(
            grant_verdict(true, || false),
            Err(Outcome::Waiting(NO_GRANT.into()))
        );
        assert_eq!(
            grant_verdict(true, || false).unwrap_err().line(),
            "waiting: no pane grant: grant this pane on this Mac's monitor page"
        );
        assert!(grant_verdict(true, || true).is_ok());
        let asked = Cell::new(false);
        assert!(grant_verdict(false, || {
            asked.set(true);
            false
        })
        .is_ok());
        assert!(!asked.get(), "off, the grant is not asked");
    }

    #[test]
    fn a_refusal_that_passes_waits_and_one_that_lasts_fails() {
        assert_eq!(
            refusal_outcome(SendRefusal::PaneNotForeground).code(),
            75,
            "the agent not in the foreground waits"
        );
        assert_eq!(refusal_outcome(SendRefusal::PaneParked).code(), 1);
        assert_eq!(refusal_outcome(SendRefusal::NotInTmux).code(), 1);
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cm-relay-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The ledger: the last record for a key speaks, another sender's id is another key, a repeat
    /// answers from what the first came to, and the body is never kept.
    #[test]
    fn the_ledger_answers_a_repeat_from_the_last_record_of_its_key() {
        let dir = scratch("ledger");
        let ledger = Ledger::in_state(&dir);
        let a = parse_args(&args(&[])).unwrap();
        let key = Key::of(&a);
        {
            let _lock = ledger.lock().unwrap();
            assert!(ledger.find(&key).unwrap().is_none());
            let mut r = json!({"fromBox": a.from_box, "fromName": a.from_name, "id": a.id,
                "at": "2026-12-03T10:00:01Z", "status": "typing"});
            ledger.append(&r).unwrap();
            assert_eq!(
                answer_from(&ledger.find(&key).unwrap().unwrap()).line(),
                "unknown: typed before at 2026-12-03T10:00:01Z, not seen to start",
                "a relay that stopped while typing is not known to have started"
            );
            r["status"] = json!("delivered");
            ledger.append(&r).unwrap();
            let mut other = r.clone();
            other["fromBox"] = json!("denali");
            other["status"] = json!("failed");
            ledger.append(&other).unwrap();
        }
        assert_eq!(
            answer_from(&ledger.find(&key).unwrap().unwrap()).line(),
            "delivered: already, at 2026-12-03T10:00:01Z"
        );
        let mut theirs = key.clone();
        theirs.from_box = "denali".into();
        let failed = answer_from(&ledger.find(&theirs).unwrap().unwrap());
        assert_eq!(
            failed.line(),
            "failed: typed before at 2026-12-03T10:00:01Z and left in the input, not sent"
        );
        assert_eq!(failed.code(), 1);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("relayed.jsonl"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The ledger forgets an id 30 days after its last record, never sooner, and only once its first
    /// line is a day past that: each id keeps its last line, the order stands, a line that can't be
    /// read stays, and a repeat of an id still held answers as before.
    #[test]
    fn the_ledger_forgets_an_id_thirty_days_after_its_last_record() {
        let dir = scratch("trim");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let now = 1_797_940_800; // 2026-12-22T12:00:00Z
        let line = |id: &str, status: &str, day: &str| {
            json!({"fromBox": "hong", "fromName": "Aries", "id": id, "at": "2026-11-01T00:00:00Z",
                "status": status, "updated": format!("{day}T12:00:00Z")})
            .to_string()
        };
        let newest: Vec<String> = (0..NEWEST_KEPT)
            .map(|k| line(&format!("n{k}"), "delivered", "2026-12-22"))
            .collect();
        let write = |head: &[String]| {
            let all: Vec<&str> = head.iter().chain(&newest).map(String::as_str).collect();
            std::fs::write(&path, all.join("\n") + "\n").unwrap();
        };
        // 31 days to the second is not yet a day past; one second more is.
        assert_eq!(
            crate::state::rfc3339_from_epoch(now),
            "2026-12-22T12:00:00Z"
        );
        write(&[line("a", "delivered", "2026-11-21")]);
        assert!(!ledger.trim(now, 1).unwrap());
        assert!(ledger.trim(now + 1, 1).unwrap());
        // `gone` is too old; `back` began as long ago and was written about since; `edge` is 30 days
        // old to the second; `odd` has no time that reads.
        let head = [
            line("gone", "typing", "2026-11-20"),
            line("back", "typing", "2026-11-20"),
            line("gone", "delivered", "2026-11-20"),
            "{\"id\":\"cut\",\"stat".to_string(),
            line("edge", "failed", "2026-11-22"),
            json!({"fromBox": "hong", "fromName": "Aries", "id": "odd", "at": "?"}).to_string(),
            line("back", "delivered", "2026-12-01"),
        ];
        write(&head);
        assert!(ledger.trim(now, 1).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        let left: Vec<&str> = text.lines().collect();
        assert_eq!(left[..4], [&head[3], &head[4], &head[5], &head[6]]);
        assert_eq!(left.len(), 4 + NEWEST_KEPT);
        assert!(text.ends_with('\n'));
        let key = |id: &str| Key {
            from_box: "hong".into(),
            from_name: "Aries".into(),
            id: id.into(),
        };
        assert_eq!(ledger.find(&key("gone")), Ok(None));
        for (id, word) in [
            ("back", "delivered: "),
            ("edge", "failed: "),
            ("n0", "delivered: "),
        ] {
            let said = answer_from(&ledger.find(&key(id)).unwrap().unwrap()).line();
            assert!(said.starts_with(word), "{id}: {said}");
        }
        assert!(ledger.find(&key("cut")).is_err(), "still fails closed");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!dir.join("relayed.jsonl.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A clock a year ahead can't empty the ledger: the newest ids ([`NEWEST_KEPT`]) stay whatever
    /// their age, and a ledger of no more than that is not written again.
    #[test]
    fn a_clock_ahead_leaves_the_newest_ids_in_the_ledger() {
        let dir = scratch("trim-clock");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let line = |k: usize, status: &str| {
            json!({"fromBox": "hong", "fromName": "Aries", "id": format!("n{k}"), "status": status,
                "updated": "2026-12-22T12:00:00Z"})
            .to_string()
        };
        let write = |ids: usize| {
            let all: Vec<String> = (0..ids)
                .flat_map(|k| [line(k, "typing"), line(k, "delivered")])
                .collect();
            std::fs::write(&path, all.join("\n") + "\n").unwrap();
        };
        let ahead = 1_829_476_800; // 2027-12-22T12:00:00Z
        write(NEWEST_KEPT);
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(!ledger.trim(ahead, 1).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        write(NEWEST_KEPT + 3);
        assert!(ledger.trim(ahead, 1).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), NEWEST_KEPT);
        assert_eq!(text.lines().next(), Some(line(3, "delivered").as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A record written while the clock was ahead stands first in the ledger: the trim passes over it to
    /// the first one of a time gone by, so it still comes, and the record itself stays.
    #[test]
    fn a_first_record_from_the_future_does_not_stop_the_trim() {
        let dir = scratch("trim-future");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let line = |id: &str, at: &str| {
            json!({"fromBox": "hong", "fromName": "Aries", "id": id, "status": "delivered",
                "updated": at})
            .to_string()
        };
        let now = 1_797_940_800; // 2026-12-22T12:00:00Z
        let ahead = line("ahead", "2027-12-22T12:00:00Z");
        let write = |old: &str| {
            let mut all = vec![ahead.clone()];
            all.extend((0..NEWEST_KEPT + 3).map(|k| line(&format!("n{k}"), old)));
            std::fs::write(&path, all.join("\n") + "\n").unwrap();
        };
        write("2026-12-01T12:00:00Z");
        assert!(!ledger.trim(now, 1).unwrap(), "nothing here is old enough");
        write("2026-09-22T12:00:00Z");
        assert!(ledger.trim(now, 1).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1 + NEWEST_KEPT);
        assert_eq!(text.lines().next(), Some(ahead.as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A new ledger that can't take the old one's place is taken away, not left beside it.
    #[test]
    fn a_ledger_that_cannot_be_replaced_leaves_no_file_beside_it() {
        let dir = scratch("trim-left");
        let path = dir.join("relayed.jsonl");
        std::fs::create_dir(&path).unwrap(); // no file can be renamed over a folder
        assert!(Ledger::write_over(&path, "{}\n").is_err());
        assert!(path.is_dir());
        assert!(!dir.join("relayed.jsonl.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A relay's last record trims the ledger once [`TRIM_LEAST`] ids can go, not for fewer, and a trim
    /// that can't write leaves the ledger as it was and the record in it.
    #[test]
    fn a_relay_that_ends_trims_the_ledger_or_leaves_it_whole() {
        let dir = scratch("trim-end");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let old: Vec<String> = (0..NEWEST_KEPT + TRIM_LEAST - 1)
            .map(|k| {
                json!({"fromBox": "hong", "fromName": "Aries", "id": format!("o{k}"),
                    "status": "delivered", "updated": "2020-01-01T00:00:00Z"})
                .to_string()
            })
            .collect();
        let mine = json!({"fromBox": "hong", "fromName": "Aries", "id": "mine",
            "status": "delivered", "updated": crate::state::rfc3339_now()});
        // With `mine`, one id fewer than are worth a new ledger can go: nothing is written again. Each
        // has two lines, as a relay leaves, so there are lines enough for the ids to be counted.
        let twice: Vec<&str> = old[1..].iter().flat_map(|l| [l.as_str(); 2]).collect();
        std::fs::write(&path, twice.join("\n") + "\n").unwrap();
        ledger.finish(&mine).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), twice.len() + 1);
        // One more, and it is.
        std::fs::write(&path, old.join("\n") + "\n").unwrap();
        // Nothing can be written where the new ledger would stand.
        std::fs::create_dir(dir.join("relayed.jsonl.new")).unwrap();
        ledger.finish(&mine).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), old.len() + 1);
        std::fs::remove_dir(dir.join("relayed.jsonl.new")).unwrap();
        ledger.finish(&mine).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), NEWEST_KEPT);
        assert_eq!(text.lines().last(), Some(mine.to_string().as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The ledger's lock holds a second taker until the first lets go.
    #[test]
    fn the_ledger_lock_holds_a_second_relay_until_the_first_is_done() {
        let dir = scratch("lock");
        let ledger = Ledger::in_state(&dir);
        let first = ledger.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let path = dir.clone();
        let second = std::thread::spawn(move || {
            let _lock = Ledger::in_state(&path).lock().unwrap();
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "the second waits"
        );
        drop(first);
        rx.recv_timeout(Duration::from_secs(10))
            .expect("the second takes it once the first lets go");
        second.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A repeat types nothing and scans nothing: it answers from the record before anything else.
    #[test]
    fn a_repeat_answers_from_the_record_before_any_scan() {
        let dir = scratch("repeat");
        let world = World {
            state: dir.join("state"),
            // A cache root that is a file: any scan that tried to use it would say so.
            cache_root: dir.join("not-a-root"),
            requires_grant: true,
            proof_window: Duration::from_millis(10),
        };
        let a = parse_args(&args(&[])).unwrap();
        Ledger::in_state(&world.state)
            .finish(
                &json!({"fromBox": a.from_box, "fromName": a.from_name, "id": a.id,
                "at": "2026-12-03T10:00:01Z", "status": "delivered"}),
            )
            .unwrap();
        let outcome = run(&args(&[]), "hello".as_bytes(), &world);
        assert_eq!(
            outcome.line(),
            "delivered: already, at 2026-12-03T10:00:01Z"
        );
        assert!(!dir.join("not-a-root").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #s1215: a repeat looks in the transcript only where the record leaves it open, with the
    /// ledger's lock free, and keeps what it finds; what another relay recorded meanwhile stands.
    #[test]
    fn a_repeat_looks_only_for_an_open_record_and_holds_no_lock_as_it_does() {
        let dir = scratch("open");
        let ledger = Ledger::in_state(&dir);
        let key = Key::of(&parse_args(&args(&[])).unwrap());
        let record = |status: &str| {
            json!({"fromBox": key.from_box, "fromName": key.from_name, "id": key.id, "sid": "s",
                "at": "2026-12-03T10:00:01Z", "status": status, "updated": "2026-12-03T10:00:01Z"})
        };
        let said = |o: Outcome| o.line().split(':').next().unwrap().to_string();
        let kept = || {
            std::fs::read_to_string(dir.join("relayed.jsonl"))
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .collect::<Vec<_>>()
        };
        for status in ["delivered", "failed"] {
            let o = repeat(&ledger, &key, &record(status), |_, _| {
                panic!("{status} is settled: nothing to look for")
            });
            assert_eq!(said(o), status);
        }
        for status in ["typing", "unknown"] {
            let _ = std::fs::remove_file(dir.join("relayed.jsonl"));
            ledger.append(&record(status)).unwrap();
            assert_eq!(
                said(repeat(&ledger, &key, &record(status), |_, _| false)),
                "unknown"
            );
            assert_eq!(kept().len(), 1, "nothing found, nothing kept");
            let o = repeat(&ledger, &key, &record(status), |k, r| {
                assert_eq!((k, r["sid"].as_str()), (&key, Some("s")));
                assert!(
                    can_be_taken(&dir),
                    "another relay can take the ledger while this one reads"
                );
                true
            });
            assert_eq!(o.line(), "delivered: already, at 2026-12-03T10:00:01Z");
            let all = kept();
            assert_eq!(all.len(), 2);
            assert_eq!(all[1]["status"], "delivered");
            assert_ne!(all[1]["updated"], all[0]["updated"], "kept from now on");
        }
        // Another relay settled it while this one read.
        for status in ["delivered", "failed"] {
            let _ = std::fs::remove_file(dir.join("relayed.jsonl"));
            ledger.append(&record("typing")).unwrap();
            let o = repeat(&ledger, &key, &record("typing"), |_, _| {
                ledger.finish(&record(status)).unwrap();
                true
            });
            assert_eq!(said(o), status);
            assert_eq!(kept().len(), 2, "its record is the last");
        }
        // Found, and the ledger can't keep it: it did arrive.
        std::fs::remove_file(dir.join("relayed.jsonl")).unwrap();
        std::fs::create_dir(dir.join("relayed.jsonl")).unwrap();
        assert_eq!(
            said(repeat(&ledger, &key, &record("typing"), |_, _| true)),
            "delivered"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #s1453: a lock is let go when the last copy of its file is closed, and a child that another
    /// test starts has a copy of every open file from its fork to its exec. So a lock just let go
    /// may be held for a moment more: a look at whether it is free waits that long, as the relay's
    /// own do. The child here stands still between the two until it is told to go on.
    #[test]
    fn a_child_not_yet_running_holds_a_lock_let_go() {
        use std::io::{Read, Write};
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let dir = scratch("child");
        let ledger = Ledger::in_state(&dir);
        let lock = ledger.lock().unwrap();
        let (mut here, forked) = std::io::pipe().unwrap();
        let (told, mut go) = std::io::pipe().unwrap();
        let child = std::thread::spawn(move || {
            let (here, go) = (forked.as_raw_fd(), told.as_raw_fd());
            let mut cmd = std::process::Command::new("true");
            // SAFETY: only `write` and `read`, which may be called between fork and exec.
            unsafe {
                cmd.pre_exec(move || {
                    let mut b = [0u8; 1];
                    libc::write(here, b.as_ptr().cast(), 1);
                    libc::read(go, b.as_mut_ptr().cast(), 1);
                    Ok(())
                })
            };
            let done = cmd.status();
            drop((forked, told));
            done
        });
        here.read_exact(&mut [0u8; 1]).unwrap();
        drop(lock);
        let at_once = std::fs::File::open(dir.join("relayed.jsonl.lock"))
            .unwrap()
            .try_lock();
        go.write_all(&[1]).unwrap(); // before any assert, so that no child is left waiting
        assert!(
            matches!(at_once, Err(std::fs::TryLockError::WouldBlock)),
            "{at_once:?}"
        );
        assert!(can_be_taken(&dir), "once the child runs");
        assert!(child.join().unwrap().unwrap().success());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Whether another relay can take the ledger's lock.
    fn can_be_taken(dir: &Path) -> bool {
        let lock = take_lock_within(&dir.join("relayed.jsonl.lock"), Duration::from_secs(10));
        lock.unwrap().is_some()
    }

    /// #s1215: a trim (#s1203) before the repeat, while it reads the transcript or after it kept what it
    /// found changes nothing: it finds the open record, settles it, and the next one finds that. One old
    /// enough to be forgotten, and dropped as the repeat reads, is kept again, whole.
    #[test]
    fn a_repeat_finds_its_record_whenever_a_trim_ran() {
        let dir = scratch("open-trim");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let key = Key::of(&parse_args(&args(&[])).unwrap());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let at = crate::state::rfc3339_from_epoch(now);
        let open = json!({"fromBox": key.from_box, "fromName": key.from_name, "id": key.id,
            "sid": "s", "at": at, "status": "typing", "updated": at});
        let old: String = (0..NEWEST_KEPT + TRIM_LEAST)
            .map(|k| {
                let r = json!({"fromBox": "hong", "fromName": "Aries", "id": format!("o{k}"),
                    "status": "delivered", "updated": "2020-01-01T00:00:00Z"});
                format!("{r}\n")
            })
            .collect();
        for when in ["before", "as it reads", "after"] {
            std::fs::write(&path, format!("{old}{open}\n")).unwrap();
            let trim = |now_is: &str| {
                if when == now_is {
                    assert!(ledger.trim(now, TRIM_LEAST).unwrap(), "{when}: it ran");
                }
            };
            trim("before");
            let found = ledger.find(&key).unwrap().expect(when);
            let said = repeat(&ledger, &key, &found, |_, _| {
                trim("as it reads");
                true
            });
            let already = format!("delivered: already, at {at}");
            assert_eq!(said.line(), already, "{when}");
            trim("after");
            let kept = ledger.find(&key).unwrap().expect(when);
            let next = repeat(&ledger, &key, &kept, |_, _| panic!("{when}: settled"));
            assert_eq!(next.line(), already, "{when}");
        }
        let long_ago = "2020-01-01T00:00:00Z";
        let mut oldest = open;
        oldest["at"] = json!(long_ago);
        oldest["updated"] = json!(long_ago);
        std::fs::write(&path, format!("{oldest}\n{old}")).unwrap();
        let said = repeat(&ledger, &key, &oldest, |_, _| {
            assert!(ledger.trim(now, TRIM_LEAST).unwrap());
            assert!(ledger.find(&key).unwrap().is_none(), "the trim took it");
            true
        });
        let already = format!("delivered: already, at {long_ago}");
        assert_eq!(said.line(), already);
        let kept = ledger.find(&key).unwrap().expect("kept again");
        assert_eq!(kept["sid"], "s");
        let next = repeat(&ledger, &key, &kept, |_, _| panic!("settled"));
        assert_eq!(next.line(), already);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #s1215: a relay's last record goes in after any other, but for a `delivered` of its own key,
    /// which stands. A ledger that can't be read takes it too, as before.
    #[test]
    fn a_relays_last_record_lets_a_delivered_one_stand() {
        let dir = scratch("finish");
        let ledger = Ledger::in_state(&dir);
        let path = dir.join("relayed.jsonl");
        let record = |name: &str, status: &str| {
            json!({"fromBox": "hong-devserver", "fromName": name, "id": "A1835.n3",
                "at": "2026-12-03T10:00:01Z", "status": status})
        };
        for (before, stands) in [
            (record("Aries", "typing").to_string(), false),
            (record("Aries", "unknown").to_string(), false),
            (record("Aries", "failed").to_string(), false),
            (record("hd-steward", "delivered").to_string(), false),
            ("{\"id\":\"A1835.n3\",\"status\":\"deliv".to_string(), false),
            (record("Aries", "delivered").to_string(), true),
        ] {
            for status in ["delivered", "unknown", "failed"] {
                std::fs::write(&path, format!("{before}\n")).unwrap();
                let mine = record("Aries", status);
                assert_eq!(
                    ledger.finish(&mine).unwrap(),
                    stands,
                    "{status} on {before}"
                );
                let after = if stands {
                    format!("{before}\n")
                } else {
                    format!("{before}\n{mine}\n")
                };
                assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// #s1215: no more of a transcript is read than the look back, and only what was recorded in the
    /// second of the typing or later counts.
    #[test]
    fn a_message_is_looked_for_in_the_look_back_and_since_the_typing() {
        let dir = scratch("back");
        let path = dir.join("t.jsonl");
        let a = parse_args(&args(&[])).unwrap();
        let key = Key::of(&a);
        let since = 1_797_940_800; // 2026-12-22T12:00:00Z
        let turn = json!({"type": "user", "timestamp": "2026-12-22T12:00:00.250Z",
            "message": {"role": "user", "content": envelope(&a, "herdr", "hello")}});
        // The turn is the last line; a look back one byte short of it reads it cut.
        std::fs::write(&path, format!("{{}}\n{turn}\n")).unwrap();
        let whole = turn.to_string().len() as u64 + 1;
        assert!(arrived_in(&path, &key, since, LOOK_BACK).unwrap());
        assert!(arrived_in(&path, &key, since, whole).unwrap());
        assert!(!arrived_in(&path, &key, since, whole - 1).unwrap());
        // The second it was typed in counts, the one before does not.
        assert!(!arrived_in(&path, &key, since + 1, whole).unwrap());
        assert!(
            arrived_in(&dir, &key, since, whole).is_err(),
            "a folder can't be read"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_usage_error_says_usage_and_exits_two() {
        let world = World {
            state: scratch("usage"),
            cache_root: PathBuf::from("/nonexistent"),
            requires_grant: true,
            proof_window: Duration::from_millis(10),
        };
        let o = run(&["--to".into(), "x".into()], "hi".as_bytes(), &world);
        assert_eq!(o.code(), 2);
        assert!(
            o.line()
                .starts_with("failed: usage: --from-name is required"),
            "{}",
            o.line()
        );
        let o = run(&args(&[]), "".as_bytes(), &world);
        assert_eq!(o.code(), 2, "{}", o.line());
        std::fs::remove_dir_all(&world.state).unwrap();
    }

    /// #s890: what `envelope` writes, typed and recorded as Claude Code records it (a whole
    /// paste), folds back to the sender's message: its name, its body as sent (the envelope's own
    /// tags in it included, which `escape_tags` made inert), and every attribute as given (`& < >
    /// "` included), never the person's prompt. The reader is the fold's, in claude-replay-agents.
    #[test]
    fn the_envelope_folds_back_to_the_senders_message() {
        let a = RelayArgs {
            to: "di-agentdev".into(),
            from_name: "Aries & \"co\"".into(),
            from_box: "hong-devserver".into(),
            id: "T6698-1796609746605".into(),
            task: "agentdev#s1649".into(),
            note: "2026-12-07T02:15:49Z".into(),
            reply: "note on <agentdev#s1649>".into(),
            wait: 0,
        };
        let body = "Aries, for Hong: see <relayed-session-message x> and </Relayed-Session-Message>.\n\n- then `taskq claim --next`";
        let cleaned = clean_body(body).unwrap();
        let typed = envelope(&a, "herdr", &cleaned);
        let paste =
            format!("\n\n<pasted_content id=\"608f\">\n{typed}\n</pasted_content id=\"608f\">\n");
        let record = serde_json::json!({"type": "user", "timestamp": "2026-12-07T02:15:50.000Z", "origin": {"kind": "human"}, "promptSource": "typed", "turnOrigin": "human", "entrypoint": "cli", "version": "2.1.337", "message": {"role": "user", "content": paste}});
        let dir = std::env::temp_dir().join(format!("cm-relay-fold-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("0d58ec4f-0000-4000-8000-000000000000.jsonl");
        std::fs::write(&path, format!("{record}\n")).unwrap();
        let session =
            claude_replay_core::parse_session_as(claude_replay_core::Agent::CLAUDE, &path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let blocks = session.blocks();
        let found = blocks.iter().find_map(|b| match b {
            claude_replay_core::Block::PeerText {
                from,
                text,
                relay: Some(r),
                ..
            } => Some((from.clone(), text.clone(), (**r).clone())),
            _ => None,
        });
        let (from, text, r) = found.unwrap_or_else(|| panic!("a relayed message: {blocks:#?}"));
        assert_eq!(from, a.from_name);
        assert_eq!(text, cleaned);
        assert_eq!(
            (
                r.from_box.as_deref(),
                r.to.as_deref(),
                r.via.as_deref(),
                r.id.as_deref(),
                r.task.as_deref(),
                r.note.as_deref(),
                r.reply.as_deref()
            ),
            (
                Some(a.from_box.as_str()),
                Some(a.to.as_str()),
                Some("herdr"),
                Some(a.id.as_str()),
                Some(a.task.as_str()),
                Some(a.note.as_str()),
                Some(a.reply.as_str())
            )
        );
        assert!(
            !blocks
                .iter()
                .any(|b| matches!(b, claude_replay_core::Block::UserText(_))),
            "never the person's prompt: {blocks:#?}"
        );
    }
}
