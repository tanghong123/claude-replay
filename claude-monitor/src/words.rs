//! **Search in all conversations (#s1437)**: a copy of what was said in each session, without the tool
//! output it stands in, and the search that reads those copies. `docs/notes/search-in-conversations.md`
//! has the why and the measurements.
//!
//! A transcript is almost all tool output, so the words alone are small enough to read from end to end
//! for every search, and there is no index to keep. A copy is one file per session under
//! `<cache_root>/words/`: a line for each message, `<who><milliseconds>\t<words>\n`, its own newlines
//! kept as `\x0b` so that no phrase is found across two of them. Where the page covers a secret that
//! masking the words would miss, `\x1f` and the covered words follow (`Said::covered`). A head beside it
//! says how far into the transcript it reaches, so a transcript that grew is read on from there.
//!
//! Nothing here runs until somebody opens the search: then the sessions the list holds are looked at,
//! and those that moved are read by one thread, the newest first. The index's own lock is never held
//! while a transcript or a copy is read.

use claude_replay_core::engine::meta_stream::{window_at, FOLD_VERSION};
use claude_replay_core::seam::{LineSource, Message, TornTail};
use claude_replay_core::{adapter, source, Agent, PreprocessedLine};
use claude_replay_html::html_export::mask::mask_text_bytes;
use claude_replay_html::html_export::said::{said, Speaker, SAID_VERSION};
use regex::bytes::{Regex, RegexBuilder};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How far back a session's last activity may lie for its words to be kept and searched (the owner,
/// 2026-12-30: "by default limit search within a near term time window").
pub(crate) const WINDOW_DAYS: u64 = 14;

/// The most sessions one answer lists.
pub(crate) const LIMIT: usize = 40;

/// The fewest characters looked for: two Chinese characters are often a whole word.
const FEWEST: usize = 2;

/// The most characters looked for; the rest of a longer paste is not read.
const MOST: usize = 200;

/// How long a search waits for the sessions that moved to be read, before it answers with what there
/// is. What a session appended since the last search takes a few milliseconds; a first pass over the
/// whole window takes many seconds, and the answer says how far it has got.
const WAIT: Duration = Duration::from_millis(350);

/// About how many characters of the message are quoted, and how many of those stand before the match.
const QUOTED: usize = 240;
const BEFORE: usize = 60;

/// The shape of the copy and of its head.
const SHAPE: u64 = 1;

/// What a copy was made with: its shape, the rule for what counts as said, and the adapters' reading
/// of a transcript. A copy made with another is made again.
fn version() -> u64 {
    (SHAPE << 48) | (u64::from(SAID_VERSION) << 32) | u64::from(FOLD_VERSION)
}

/// One session a search may name, as the list has it.
#[derive(Clone, Debug)]
pub(crate) struct Listed {
    pub(crate) sid: String,
    pub(crate) agent: Agent,
    pub(crate) path: PathBuf,
    /// Its last activity, in the list's own seconds.
    pub(crate) ts: u64,
    /// The names its project goes by in the list, in lower case.
    pub(crate) project: String,
}

/// What to look for, and for whom.
pub struct Ask {
    pub words: String,
    /// The agents to look in, by the id a row of the list carries; every one when empty.
    pub agents: Vec<String>,
    /// Pieces of a project's name or folder, any of which will do; every project when empty.
    pub projects: Vec<String>,
    pub limit: usize,
    /// What this reader is sent is masked, so a secret is not to be found by its pieces either.
    pub masked: bool,
}

impl Listed {
    /// Whether `ask` looks in this session.
    fn asked(&self, ask: &Ask) -> bool {
        (ask.agents.is_empty() || ask.agents.iter().any(|a| a == self.agent.label()))
            && (ask.projects.is_empty()
                || ask
                    .projects
                    .iter()
                    .any(|p| self.project.contains(&p.to_lowercase())))
    }
}

/// How far a copy reaches: what its transcript was when it was read, and where to read on.
#[derive(Clone, Debug, PartialEq)]
struct Head {
    /// The transcript's file as it was found before the read.
    stamp: Stamp,
    /// The first byte of the transcript not read yet.
    at: u64,
    /// The bytes just before `at`, so that a file written anew is told from one that grew.
    window: u32,
    /// What the adapter's reader had learned by then, the working directory included.
    pre: Value,
    cwd: String,
    ts: u64,
    /// How much of the copy is good; anything after it was never finished.
    words: u64,
}

/// A file's length and the time it was last written, in nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    mtime: u64,
}

impl Stamp {
    /// The transcript `path` names as it lies on disk now, `None` when there is none.
    fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(source::resolve(path)?).ok()?;
        let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            len: meta.len(),
            mtime: u64::try_from(mtime.as_nanos()).unwrap_or(u64::MAX),
        })
    }
}

impl Head {
    fn to_json(&self) -> Value {
        json!({
            "v": version(), "len": self.stamp.len, "mtime": self.stamp.mtime, "at": self.at,
            "window": self.window, "pre": self.pre, "cwd": self.cwd, "ts": self.ts,
            "words": self.words,
        })
    }

    /// The head a file holds, unless it was made another way or cannot be read.
    fn read(path: &Path) -> Option<Self> {
        let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        if v["v"].as_u64()? != version() {
            return None;
        }
        Some(Self {
            stamp: Stamp {
                len: v["len"].as_u64()?,
                mtime: v["mtime"].as_u64()?,
            },
            at: v["at"].as_u64()?,
            window: u32::try_from(v["window"].as_u64()?).ok()?,
            pre: v["pre"].clone(),
            cwd: v["cwd"].as_str()?.to_string(),
            ts: v["ts"].as_u64()?,
            words: v["words"].as_u64()?,
        })
    }
}

/// What reading a transcript came to.
enum Made {
    /// The copy was written on, past the end its old head gave.
    Grown(Head),
    /// A copy made whole, still under a name of its own.
    Anew(PathBuf, Head),
    /// Nothing new can be read yet; the copy there is stays good.
    Same(Head),
}

/// The copies of one monitor, under its own cache root.
pub(crate) struct Words {
    dir: PathBuf,
    kept: Mutex<Kept>,
    /// Told each time a session has been read.
    read: Condvar,
}

#[derive(Default)]
struct Kept {
    /// Each session with a file in the folder, and its copy's head once that has been read. `None`
    /// until the folder has been listed.
    copies: Option<HashMap<String, Option<Arc<Head>>>>,
    /// The sessions whose transcripts moved since they were read, for the reading thread.
    behind: HashMap<String, Listed>,
    /// The sessions whose last read failed: a transcript that can't be read, a copy that can't be written.
    /// With each, whether an answer has said so: only then is it tried again, or a page that asks until
    /// all are read would have them read for ever.
    missed: HashMap<String, bool>,
    /// Whether that thread runs.
    reading: bool,
}

/// One session's newest message that holds the words.
#[derive(Debug, PartialEq)]
struct Quote {
    who: &'static str,
    ts: u64,
    text: String,
    /// Where the words stand in `text`, in UTF-16 units, as a page counts them.
    at: usize,
    len: usize,
    /// How many of the session's messages hold them.
    hits: usize,
    /// The whole message, by which a session that holds another's history is told.
    whole: Vec<u8>,
}

impl Words {
    pub(crate) fn new(cache_root: &Path) -> Arc<Self> {
        Arc::new(Self {
            dir: cache_root.join("words"),
            kept: Mutex::default(),
            read: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn copy_path(&self, sid: &str) -> PathBuf {
        self.dir.join(format!("{sid}.words"))
    }

    fn head_path(&self, sid: &str) -> PathBuf {
        self.dir.join(format!("{sid}.json"))
    }

    /// The answer to `ask` over `sessions`, which come newest first: what `GET /api/find` sends. One
    /// that looks for fewer than two characters only has the sessions that moved read, and waits for
    /// none of them.
    pub(crate) fn find(self: &Arc<Self>, sessions: &[Listed], ask: &Ask) -> Value {
        self.catch_up(sessions);
        let asked: Vec<&Listed> = sessions.iter().filter(|s| s.asked(ask)).collect();
        let words: String = ask.words.trim().chars().take(MOST).collect();
        let needle = (words.chars().count() >= FEWEST)
            .then(|| {
                RegexBuilder::new(&regex::escape(&words))
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .flatten();
        let (mut unread, missed) =
            self.wait_for(&asked, needle.as_ref().map_or(Duration::ZERO, |_| WAIT));
        let mut found = Vec::new();
        let limit = ask.limit.clamp(1, LIMIT);
        // A session resumed in a new file, or forked, starts with its origin's own lines: a message
        // both hold is one answer, the session last used.
        let mut quoted = HashSet::new();
        for session in &asked {
            let Some(needle) = &needle else { break };
            let Some(copy) = self.copy_of(&session.sid) else {
                // A copy found gone is made again by the next search, so the page is to ask again.
                if !missed.contains(&session.sid) {
                    unread.insert(session.sid.clone());
                }
                continue;
            };
            let Some(quote) = look(needle, &copy, ask.masked) else {
                continue;
            };
            if quote.ts > 0 && !quoted.insert(quote.whole) {
                continue;
            }
            let mut row = json!({
                "id": session.sid, "who": quote.who, "text": quote.text, "at": quote.at,
                "len": quote.len, "hits": quote.hits,
            });
            if quote.ts > 0 {
                row["ts"] = json!(quote.ts);
            }
            found.push(row);
            if found.len() > limit {
                break;
            }
        }
        let more = found.len() > limit;
        found.truncate(limit);
        let mut answer = json!({
            "t": "find", "days": WINDOW_DAYS, "sessions": found, "more": more,
            "read": asked.len() - unread.len(), "of": asked.len(),
        });
        if !missed.is_empty() {
            answer["missed"] = json!(missed.len());
        }
        answer
    }

    /// Look at each session's transcript, and have those that moved since their copy was made read.
    fn catch_up(self: &Arc<Self>, sessions: &[Listed]) {
        let stamps: Vec<Option<Stamp>> = sessions.iter().map(|s| Stamp::of(&s.path)).collect();
        let mut kept = self.lock();
        for (session, stamp) in sessions.iter().zip(stamps) {
            // A transcript that is gone keeps its copy until the list drops its row.
            let Some(stamp) = stamp else { continue };
            let head = self.head_of(&mut kept, &session.sid);
            if head.is_some_and(|head| head.stamp == stamp) {
                kept.missed.remove(&session.sid);
            } else if kept.missed.get(&session.sid) != Some(&false) {
                kept.behind.insert(session.sid.clone(), session.clone());
            }
        }
        if kept.behind.is_empty() || kept.reading {
            return;
        }
        let words = Arc::downgrade(self);
        // Builder, not `spawn`: at the thread ceiling it returns Err rather than panicking under the
        // lock, and the next search tries again.
        kept.reading = std::thread::Builder::new()
            .name("words".into())
            .spawn(move || read_behind(&words))
            .is_ok();
    }

    /// The head of a session's copy, read from its file the first time it is asked for.
    fn head_of(&self, kept: &mut Kept, sid: &str) -> Option<Arc<Head>> {
        let slot = self.copies(kept).get_mut(sid)?;
        if slot.is_none() {
            *slot = Head::read(&self.head_path(sid)).map(Arc::new);
        }
        slot.clone()
    }

    /// The sessions with a file in the folder, listed once: this monitor writes there, and drops what
    /// an earlier run left for a session the list no longer has ([`Words::keep`]).
    fn copies<'k>(&self, kept: &'k mut Kept) -> &'k mut HashMap<String, Option<Arc<Head>>> {
        kept.copies.get_or_insert_with(|| {
            let mut copies = HashMap::new();
            for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name.starts_with(NEW) {
                    // Left by a run that ended while it wrote; another monitor's may be in use.
                    let old = entry.metadata().and_then(|m| m.modified()).ok();
                    if old.is_some_and(|at| at.elapsed().is_ok_and(|e| e > STRAY)) {
                        let _ = fs::remove_file(entry.path());
                    }
                } else if let Some(sid) = name
                    .strip_suffix(".words")
                    .or_else(|| name.strip_suffix(".json"))
                {
                    copies.insert(sid.to_string(), None);
                }
            }
            copies
        })
    }

    /// Wait until the sessions that had moved are read, or `most` is over. Those that still are not, and
    /// those that could not be: waiting longer brings nothing of those, and an answer without them must not
    /// pass for one that looked in every session.
    fn wait_for(&self, sessions: &[&Listed], most: Duration) -> (HashSet<String>, HashSet<String>) {
        let waits = |kept: &Kept| sessions.iter().any(|s| kept.behind.contains_key(&s.sid));
        let kept = self.lock();
        let (mut kept, _) = self
            .read
            .wait_timeout_while(kept, most, |kept| waits(kept))
            .unwrap_or_else(|e| e.into_inner());
        let whole = !waits(&kept);
        let (mut unread, mut missed) = (HashSet::new(), HashSet::new());
        for session in sessions {
            if kept.behind.contains_key(&session.sid) {
                unread.insert(session.sid.clone());
            } else if let Some(said) = kept.missed.get_mut(&session.sid) {
                // An answer that is not the last a page asks for has not said it yet.
                *said |= whole;
                missed.insert(session.sid.clone());
            } else if self.head_of(&mut kept, &session.sid).is_none() {
                missed.insert(session.sid.clone());
            }
        }
        (unread, missed)
    }

    /// A session's copy as far as it is good, `None` for one without any.
    fn copy_of(&self, sid: &str) -> Option<Vec<u8>> {
        // Opened under the lock, so the file and the length are of one copy: a new one takes the
        // name under it too, and what is written on meanwhile lies past the length.
        let (file, len) = {
            let mut kept = self.lock();
            let head = self.head_of(&mut kept, sid)?;
            let file = File::open(self.copy_path(sid));
            let whole = |f: &File| f.metadata().is_ok_and(|m| m.len() >= head.words);
            match file {
                Ok(file) if whole(&file) => (file, head.words),
                // Somebody cleared the cache folder: the next search has it made again.
                _ => {
                    self.copies(&mut kept).remove(sid);
                    return None;
                }
            }
        };
        let mut copy = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        if file.take(len).read_to_end(&mut copy).is_err() {
            let mut kept = self.lock();
            self.copies(&mut kept).remove(sid);
            return None;
        }
        Some(copy)
    }

    /// Keep the copies of `sessions` alone, by a scan's own list: one whose transcript is gone, or
    /// whose last activity fell out of the window, loses its words from the disk.
    pub(crate) fn keep(&self, sessions: &HashSet<&str>) {
        let mut kept = self.lock();
        kept.behind.retain(|sid, _| sessions.contains(sid.as_str()));
        kept.missed.retain(|sid, _| sessions.contains(sid.as_str()));
        self.copies(&mut kept).retain(|sid, _| {
            let keep = sessions.contains(sid.as_str());
            if !keep {
                let _ = fs::remove_file(self.head_path(sid));
                let _ = fs::remove_file(self.copy_path(sid));
            }
            keep
        });
    }

    /// Read one session, and put what it came to in place.
    fn bring(&self, session: &Listed) {
        let old = {
            let mut kept = self.lock();
            self.head_of(&mut kept, &session.sid)
        };
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.read_on(session, old.as_deref())
        }));
        let mut kept = self.lock();
        // Dropped from the list while it was read: nothing of it is kept.
        let wanted = kept.behind.remove(&session.sid).is_some();
        let head = match made {
            Ok(Ok(made)) if wanted => match made {
                Made::Grown(head) | Made::Same(head) => Some(head),
                Made::Anew(new, head) => fs::rename(&new, self.copy_path(&session.sid))
                    .inspect_err(|_| {
                        let _ = fs::remove_file(&new);
                    })
                    .map(|()| head)
                    .ok(),
            },
            Ok(Ok(Made::Anew(new, _))) => {
                let _ = fs::remove_file(new);
                None
            }
            // One that cannot be read says nothing, and is tried again once an answer has said so; it holds
            // no other session up.
            _ => None,
        };
        if wanted && head.is_none() {
            kept.missed.insert(session.sid.clone(), false);
        }
        if let Some(head) = head {
            kept.missed.remove(&session.sid);
            // The head goes last: a copy without one is made again.
            let _ = write_new(&self.dir, &session.sid, |file| {
                file.write_all(head.to_json().to_string().as_bytes())
            })
            .and_then(|new| fs::rename(new, self.head_path(&session.sid)));
            self.copies(&mut kept)
                .insert(session.sid.clone(), Some(Arc::new(head)));
        }
        drop(kept);
        self.read.notify_all();
    }

    /// Read what `session`'s transcript gained since `old`, or all of it.
    fn read_on(&self, session: &Listed, old: Option<&Head>) -> io::Result<Made> {
        let stamp = Stamp::of(&session.path).ok_or(io::ErrorKind::NotFound)?;
        let adapter = adapter(session.agent);
        let mut src = source::open(&session.path)?;
        let len = src.len()?;
        let old = old.filter(|_| self.copy_path(&session.sid).is_file());
        let from = old.filter(|old| {
            !adapter.rewrites_transcript()
                && old.at <= len
                && window_at(&session.path, old.at).is_ok_and(|w| w == old.window)
                && fs::metadata(self.copy_path(&session.sid)).is_ok_and(|m| m.len() >= old.words)
        });
        let mut pre = adapter.line_preprocessor();
        let (mut cwd, mut ts, at) = match from {
            Some(from) => {
                pre.restore(&from.pre);
                (from.cwd.clone(), from.ts, from.at)
            }
            None => (String::new(), 0, 0),
        };
        src.seek(SeekFrom::Start(at))?;
        let reader = BufReader::with_capacity(1 << 20, src);
        let mut lines = LineSource::new(reader, at, TornTail::Stop, adapter.elision());
        let mut messages = Vec::new();
        let mut write = |out: &mut BufWriter<&mut File>| -> io::Result<()> {
            while let Some((_, line)) = lines.next()? {
                messages.clear();
                match pre.process(line) {
                    PreprocessedLine::Messages(own) => messages = own,
                    PreprocessedLine::Ignore => continue,
                    _ => adapter.decode_line(line, &mut cwd, &mut messages),
                }
                for message in &messages {
                    if let Message::LineStart(Some(at)) = message {
                        ts = (*at * 1000.0).round() as u64;
                    }
                    if let Some(said) = said(message) {
                        let who = match said.who {
                            Speaker::User => 'u',
                            Speaker::Agent => 'a',
                            Speaker::Peer => 'p',
                            Speaker::Command => 'c',
                        };
                        let kept = |s: &str| s.replace(['\x0b', '\r'], " ").replace('\n', "\x0b");
                        write!(out, "{who}{ts}\t{}", kept(&said.text))?;
                        if let Some(covered) = &said.covered {
                            write!(out, "\x1f{}", kept(covered))?;
                        }
                        writeln!(out)?;
                    }
                }
            }
            out.flush()
        };
        let (new, words) = match from {
            Some(from) => {
                // Written over whatever an unfinished pass left past the good end.
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .open(self.copy_path(&session.sid))?;
                file.seek(SeekFrom::Start(from.words))?;
                write(&mut BufWriter::new(&mut file))?;
                (None, file.stream_position()?)
            }
            None => {
                let mut end = 0;
                let new = write_new(&self.dir, &session.sid, |file| {
                    write(&mut BufWriter::new(&mut *file))?;
                    end = file.stream_position()?;
                    Ok(())
                })?;
                (Some(new), end)
            }
        };
        let at = lines.offset();
        // An agent that writes its transcript whole was caught at it: the words it had stay until the
        // file is finished.
        if let (Some(old), Some(new), true) = (old, &new, adapter.rewrites_transcript() && at < len)
        {
            fs::remove_file(new)?;
            return Ok(Made::Same(Head {
                stamp,
                ..old.clone()
            }));
        }
        let head = Head {
            stamp,
            at,
            window: window_at(&session.path, at)?,
            pre: pre.state(),
            cwd,
            ts,
            words,
        };
        Ok(match new {
            Some(new) => Made::Anew(new, head),
            None => Made::Grown(head),
        })
    }
}

/// The reading thread: the session last used first, until none is behind or the monitor's index has
/// gone.
fn read_behind(words: &Weak<Words>) {
    while let Some(words) = words.upgrade() {
        let next = {
            let mut kept = words.lock();
            let next = kept.behind.values().max_by_key(|s| s.ts).cloned();
            kept.reading = next.is_some();
            next
        };
        let Some(next) = next else { return };
        words.bring(&next);
    }
}

/// How a file still being written is named, and how old one is when nobody can be writing it.
const NEW: &str = ".new-";
const STRAY: Duration = Duration::from_secs(60 * 60);

/// A file only the user can read, written by `fill` under a name nothing looks for, in a folder only
/// the user can open. The caller gives it its real name.
fn write_new(
    dir: &Path,
    sid: &str,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let mut folder = fs::DirBuilder::new();
    folder.recursive(true);
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        folder.mode(0o700);
        options.mode(0o600);
    }
    folder.create(dir)?;
    let path = dir.join(format!("{NEW}{}-{sid}", std::process::id()));
    let written = options.open(&path).and_then(|mut file| fill(&mut file));
    if let Err(e) = written {
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// The first activity still inside the window, in seconds.
pub(crate) fn window_start() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_secs())
        .saturating_sub(WINDOW_DAYS * 24 * 60 * 60)
}

/// The newest message in `copy` that holds the words, and how many do.
///
/// A masked reader's answer comes from the masked words alone: a message is masked whole, then looked
/// at again, and only then counted or quoted, so that nobody can feel for a secret by typing pieces of
/// it. Whole, because a secret's shape can take in what stands around the words.
fn look(needle: &Regex, copy: &[u8], masked: bool) -> Option<Quote> {
    let mut newest: Option<(&[u8], &[u8], Vec<u8>)> = None;
    let (mut hits, mut at) = (0, 0);
    while at < copy.len() {
        let Some(found) = needle.find_at(copy, at) else {
            break;
        };
        let start = copy[..found.start()]
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |n| n + 1);
        let end = copy[found.start()..]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(copy.len(), |n| found.start() + n);
        let line = &copy[start..end];
        let Some(tab) = line.iter().position(|b| *b == b'\t') else {
            at = end + 1;
            continue;
        };
        if found.start() <= start + tab {
            // In the line's own head, which nobody said.
            at = start + tab + 1;
            continue;
        }
        at = end + 1;
        let mut words = line[tab + 1..].splitn(2, |b| *b == b'\x1f');
        let (own, covered) = (words.next().unwrap_or_default(), words.next());
        if found.end() > start + tab + 1 + own.len() {
            // Past the message's own words.
            continue;
        }
        let mut text = covered.filter(|_| masked).unwrap_or(own).to_vec();
        for byte in &mut text {
            if *byte == b'\x0b' {
                *byte = b'\n';
            }
        }
        if masked {
            mask_text_bytes(&mut text);
            if !needle.is_match(&text) {
                continue;
            }
        }
        hits += 1;
        newest = Some((&line[..1], &line[1..tab], text));
    }
    let (who, ts, text) = newest?;
    let whole = [who, ts, b"\t", &text].concat();
    let text = String::from_utf8_lossy(&text);
    let found = needle.find(text.as_bytes())?;
    let (text, at, len) = quote(&text, found.range());
    Some(Quote {
        who: match who {
            b"u" => "user",
            b"p" => "peer",
            b"c" => "command",
            _ => "agent",
        },
        ts: std::str::from_utf8(ts).ok()?.parse::<u64>().ok()? / 1000,
        text,
        at,
        len,
        hits,
        whole,
    })
}

/// The piece of `text` around `found`, on one line, and where the words stand in it in UTF-16 units.
fn quote(text: &str, found: Range<usize>) -> (String, usize, usize) {
    let words = &text[found.clone()];
    let before: String = {
        let mut kept: Vec<char> = text[..found.start].chars().rev().take(BEFORE + 1).collect();
        let cut = kept.len() > BEFORE;
        kept.truncate(BEFORE);
        let line = one_line(kept.iter().rev());
        format!("{}{}", if cut { "…" } else { "" }, line.trim_start())
    };
    let room = QUOTED
        .saturating_sub(before.chars().count())
        .saturating_sub(words.chars().count());
    let after: String = {
        let mut kept: Vec<char> = text[found.end..].chars().take(room + 1).collect();
        let cut = kept.len() > room;
        kept.truncate(room);
        let line = one_line(kept.iter());
        format!("{}{}", line.trim_end(), if cut { "…" } else { "" })
    };
    let units = |s: &str| s.encode_utf16().count();
    let (at, len) = (units(&before), units(words));
    (format!("{before}{words}{after}"), at, len)
}

/// `chars` with each run of spaces and line breaks as one space.
fn one_line<'c>(chars: impl Iterator<Item = &'c char>) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in chars {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if std::mem::take(&mut space) {
            out.push(' ');
        }
        out.push(*c);
    }
    if space {
        out.push(' ');
    }
    out
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
