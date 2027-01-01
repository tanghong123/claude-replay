//! **Claiming a durable entry** (#96 §8) — the machinery behind the frontend API.
//!
//! [`claim`] does everything that has to happen before a session can exist: take the lock, check
//! the versions and the source identity, align the record stream to what the content stream
//! corroborates, and decide resume-or-rebuild. What it does NOT do is build the session — it
//! knows nothing about `BV`, which is exactly why one implementation serves every presentation.
//!
//! [`SessionCache::admit`](crate::cache::SessionCache::admit) wraps this into the two-outcome
//! [`Admission`](crate::cache::Admission) a frontend actually matches on.

use super::lock::{self, Holder, Taken};
use super::stream::{anchor_of, meta_path, window_at, MetaReader, MetaWriter};
use crate::engine::meta_stream::{align, AlignError, Aligned, MetaRecord, Resume, Versions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Which frontend a durable entry belongs to. Namespaces the directory **and** the lock, so a
/// TUI and an HTML server on the same session never contend (R3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Tui,
    Html,
    /// `--dump --json --cache` (#10): a collector's sweep, resuming where its last dump of the
    /// session stopped. Its own namespace, so a sweep never waits on — or denies — a person
    /// reading the same session in the TUI.
    Json,
}

impl Presentation {
    pub fn dir_name(self) -> &'static str {
        match self {
            Presentation::Tui => "tui",
            Presentation::Html => "html",
            Presentation::Json => "json",
        }
    }
}

/// The outcome of claiming a durable entry.
#[derive(Debug)]
pub enum Claim<N> {
    /// Ours exclusively. Durable, and resumed when the cache was valid.
    Ours {
        dir: PathBuf,
        origin: Origin,
        /// The recovered state, when this was a resume. `None` on a cold start.
        resumed: Option<Box<Aligned>>,
    },
    /// Ours again, and the caller's **resident** state still describes it exactly (#109): the
    /// lock is back and nothing was loaded, aligned or recovered. See [`Backing::Retained`].
    Retained { dir: PathBuf },
    /// Not the owner. **Nothing was opened, nothing is shared.**
    Denied(Denial<N>),
}

/// What the frontend's backing says about an entry, decided **after** the lock is ours.
///
/// Three outcomes rather than an `Option<usize>`, because a re-admission has a third answer that
/// is neither a length nor a failure: *the state I already hold IS this entry*. Only the caller
/// can reach that conclusion — it is the one holding the resident session — so the decision is
/// made inside the callback rather than by a rule here.
pub enum Backing {
    /// The caller holds a resident, quiesced session whose blocks are byte-for-byte the durable
    /// entry: same backing length, same stream versions, same source anchor. Nothing was opened
    /// and nothing needs to be: [`claim`] short-circuits to [`Claim::Retained`].
    Retained,
    /// How far the content stream reaches — I1's sole authority over what the meta stream may
    /// claim.
    Committed(usize),
    /// The backing could not be opened; the lock is handed straight back.
    Unusable,
}

#[derive(Debug)]
pub enum Denial<N> {
    /// Another live process holds it. `Holder` carries what a *message* needs — never a lock.
    Held(Holder<N>),
    /// No durable slot exists to compete for.
    Unavailable(Unavailable),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// The durable root, or the entry's own backing, could not be created or written.
    UnwritableRoot,
    /// The id is not registered — there is no source to open, cached or not.
    UnknownSession,
}

/// Everything this tool writes, under ONE directory a person can find, inspect and delete:
/// `$CLAUDE_REPLAY_CACHE`, else `$XDG_CACHE_HOME` (or `~/.cache`) `/claude-replay`. The rule
/// is the engine's ([`claude_replay_core::discover::cache_home`], #s657), below every crate
/// that writes there.
///
/// The cache's own child of it is `sessions/` ([`default_root`]). A CLIENT that wants a root
/// of its own builds a provider over its own directory (#167 §4.3) — where that goes is the
/// client's business, not the cache's. It must be a SIBLING of `sessions/`, never nested
/// inside it: [`gc`] walks `<root>/<presentation>/<entry>`, so a directory under `sessions/`
/// would read as a presentation namespace and its contents as reapable entries.
pub fn cache_home() -> Option<PathBuf> {
    claude_replay_core::discover::cache_home()
}

/// Where SHARED durable entries live — the cache two viewers coordinate over.
///
/// Deliberately NOT a temp dir a serve run wipes on startup: the whole point is to survive the
/// process.
pub fn default_root() -> Option<PathBuf> {
    Some(cache_home()?.join("sessions"))
}

/// A durable entry's directory. A pure function of the three, so the caller can name the entry
/// before deciding to claim it.
pub fn entry_dir(root: &Path, p: Presentation, session: &str) -> PathBuf {
    root.join(p.dir_name()).join(session)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Resumed {
        committed: usize,
        replay_from: u64,
    },
    /// Neither resumed nor cold: the session was **never rebuilt**. Its blocks stayed resident
    /// across a release and the entry was found unchanged, so re-admitting cost one lock and one
    /// `stat` (#109). Distinct from `Resumed` because no folding happened at all.
    Retained {
        committed: usize,
    },
    Cold(ColdReason),
}

/// Why a cold fold happened. Diagnosable on purpose: "the cache did not help" is a support
/// question, and the rejection tests assert on these rather than on "it rebuilt".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdReason {
    NoPriorCache,
    SourceRewritten,
    VersionChanged,
    /// The stream held no record the content stream corroborates — a torn tail below the first
    /// resume point, or a content stream shorter than every recorded commit.
    TornStream,
    /// A checkpoint disagreed with the state folded up to it (§6.6) — the stream is corrupt, or
    /// writer and reader have drifted. Either way the cache is not to be trusted.
    CheckpointMismatch,
}

/// Take exclusive ownership of a session's durable entry, or say why not.
///
/// `open` is a **callback**, not a value, and that is the whole ordering argument: it opens the
/// frontend's backing and reports what it finds (see [`Backing`]), so it must run *after* the
/// lock is ours — otherwise a denial would leave a backing open for a session another process
/// owns, and "nothing was opened" would be a lie.
///
/// The callback is also what keeps this function free of `BV` decoding, and therefore one
/// implementation for every presentation (R5).
pub fn claim<N: serde::Serialize + serde::de::DeserializeOwned + Clone>(
    root: &Path,
    p: Presentation,
    session: &str,
    src: &Path,
    versions: Versions,
    open: impl FnOnce(&Path) -> Backing,
    alive: impl Fn(&Holder<N>) -> bool,
) -> Claim<N> {
    // Liveness undecidable (§9, non-unix): assuming a lock stale would fail INTO concurrent
    // writers, so NEVER reclaim — every holder reads as live. A held lock then denies
    // (`Held`), an absent one admits. This used to refuse the whole cache
    // (`NoLivenessCheck`, deleted at #167 step 4); conservatism serves strictly more.
    let alive = |h: &Holder<N>| !lock::liveness_decidable() || alive(h);
    let dir = entry_dir(root, p, session);
    if std::fs::create_dir_all(&dir).is_err() {
        return Claim::Denied(Denial::Unavailable(Unavailable::UnwritableRoot));
    }
    match lock::acquire::<N>(&dir, alive) {
        Ok(Taken::Held(h)) => return Claim::Denied(Denial::Held(h)),
        Ok(Taken::Owned) => {}
        Err(_) => return Claim::Denied(Denial::Unavailable(Unavailable::UnwritableRoot)),
    }
    let committed_len = match open(&dir) {
        Backing::Committed(n) => n,
        Backing::Retained => return Claim::Retained { dir },
        Backing::Unusable => {
            lock::release::<N>(&dir); // we took it and cannot use it — do not pin the session
            return Claim::Denied(Denial::Unavailable(Unavailable::UnwritableRoot));
        }
    };

    let (origin, resumed) = match recover(&dir, src, &versions, committed_len) {
        Ok(Some(a)) => (
            Origin::Resumed {
                committed: a.committed,
                replay_from: a.resume.replay_from,
            },
            Some(Box::new(a)),
        ),
        Ok(None) => (Origin::Cold(ColdReason::TornStream), None),
        Err(r) => (Origin::Cold(r), None),
    };
    Claim::Ours {
        dir,
        origin,
        resumed,
    }
}

/// Validate and align a durable entry. `Err(reason)` is a diagnosable rejection; `Ok(None)`
/// means the stream was readable but nothing in it was corroborated by the content stream.
pub(crate) fn recover(
    dir: &Path,
    src: &Path,
    versions: &Versions,
    committed_len: usize,
) -> Result<Option<Aligned>, ColdReason> {
    let Some((header, reader)) = MetaReader::open(dir).map_err(|_| ColdReason::NoPriorCache)?
    else {
        return Err(ColdReason::NoPriorCache);
    };
    if header.versions != *versions {
        return Err(ColdReason::VersionChanged);
    }
    // Identity first: a stream must never be matched against a different file at the same path.
    if anchor_of(src).map_err(|_| ColdReason::SourceRewritten)? != header.anchor {
        return Err(ColdReason::SourceRewritten);
    }
    // Feed records to the fold, stopping at what the content stream corroborates (I1).
    let records: Vec<_> = reader.collect();
    let a = match align(&records, committed_len) {
        Ok(Some(a)) => a,
        Ok(None) => return Ok(None),
        Err(AlignError::CheckpointMismatch) => return Err(ColdReason::CheckpointMismatch),
    };
    // The source must still reach the partition, and the bytes BELOW it must be unchanged —
    // everything the resume restores derives from there. Bytes at or after it are re-read and
    // folded fresh, so a rewrite there is self-correcting and needs no coverage. A file written
    // anew under the same first line can be long enough too (#s1461), so the window below the
    // partition is compared where the stream kept it.
    // The JSONL's length, a compressed rollout's decoded one (#s383): the partition is its.
    let len = claude_replay_core::source::len(src).map_err(|_| ColdReason::SourceRewritten)?;
    if len < a.resume.replay_from || !same_window(src, &a.resume) {
        return Err(ColdReason::SourceRewritten);
    }
    Ok(Some(a))
}

/// Whether the bytes below `resume` are the ones its window was made of. A point that has none says
/// nothing.
fn same_window(src: &Path, resume: &Resume) -> bool {
    resume
        .window
        .is_none_or(|kept| window_at(src, resume.replay_from).is_ok_and(|now| now == kept))
}

/// The last resume point a stream holds, read from its end: a session let go is taken up without
/// reading its history. More of it is read only where the records after that point fill what was.
fn last_resume(dir: &Path) -> Option<Resume> {
    let mut stream = std::fs::File::open(meta_path(dir)).ok()?;
    let len = stream.metadata().ok()?.len();
    let mut tail = 64 * 1024;
    loop {
        let from = len.saturating_sub(tail);
        stream.seek(SeekFrom::Start(from)).ok()?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).ok()?;
        // A first line cut by `from` is no record, and is passed over like any other such line.
        let found = bytes
            .split(|b| *b == b'\n')
            .rev()
            .find_map(|line| serde_json::from_slice::<MetaRecord>(line).ok()?.resume);
        if found.is_some() || from == 0 {
            return found;
        }
        tail *= 4;
    }
}

/// Whether a durable entry is still the one this process left behind — the half of the #109
/// witness that does not depend on the frontend's store: the stream's fold version and the
/// source's identity, with the window below the stream's last resume point (#s1461), since a
/// session let go reads on from where it was and a file written anew meanwhile would be read so.
///
/// Cheap on purpose (the stream's first line and its last records, unparsed but for those, the
/// transcript's first line and one window), because it runs on every re-admission and the whole
/// point of a retained entry is to fold nothing. The other half is the backing LENGTH, which only
/// the caller can compare — it is the one holding the resident store.
pub fn stream_unchanged(dir: &Path, src: &Path, versions: &Versions) -> bool {
    let Ok(Some((header, _))) = MetaReader::open(dir) else {
        return false;
    };
    header.versions == *versions
        && anchor_of(src).is_ok_and(|a| a == header.anchor)
        && last_resume(dir).is_none_or(|resume| same_window(src, &resume))
}

/// An epoch no session was served under before: the microseconds since 1970, which JavaScript holds
/// exactly until 2255.
pub(crate) fn new_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_micros() as u64)
}

/// The epoch of a session nothing is known of: made of its file's first line, which is what tells
/// one file from another here (`anchor_of`). So after a cache is deleted, or in a new server with
/// `--no-cache`, a page of a session that was only appended to keeps what it has, and one whose
/// file begins otherwise now starts over. Above every number counted from 1, below every
/// [`new_epoch`].
pub(crate) fn first_epoch(src: &Path) -> u64 {
    anchor_of(src).map_or_else(|_| new_epoch(), |line| (1 << 32) + u64::from(line))
}

/// The epoch an entry's stream was served under, read off its first line alone.
pub(crate) fn epoch_of(dir: &Path) -> Option<u64> {
    let (header, _) = MetaReader::open(dir).ok()??;
    Some(header.epoch).filter(|&e| e > 0)
}

/// The same for an entry that is being rejected, with how many commits its stream speaks of: a log
/// that holds fewer is not the whole of what was served. Ask before the stream is written anew.
pub(crate) fn served_of(dir: &Path) -> Option<Served> {
    let (header, records) = MetaReader::open(dir).ok()??;
    let committed = records.filter_map(|r| Some(r.resume?.id)).max();
    Some(Served {
        epoch: header.epoch,
        committed: committed.unwrap_or(0),
    })
}

/// What pages may still hold of a session: the epoch it was last served under, and how many
/// committed blocks it had then, or a few less.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Served {
    pub epoch: u64,
    pub committed: usize,
}

/// Where a writer picks the record stream up, for an entry [`claim`] granted.
pub enum Rewind {
    /// A cold start: begin a fresh stream, discarding whatever was there.
    Fresh,
    /// A resume: keep the first `n` records and cut the rest (I6) — the run that wrote them is
    /// about to re-author them from `replay_from`, and counting both would double the totals.
    Keep(usize),
    /// A retained entry (#109): keep **everything**. Nothing is being re-authored — the fold
    /// never restarted, it only stopped writing — so a cut here would discard real history.
    All,
}

/// Open the writer for an entry [`claim`] granted.
pub fn writer_for(
    dir: &Path,
    src: &Path,
    versions: Versions,
    how: Rewind,
) -> std::io::Result<MetaWriter> {
    match how {
        Rewind::Fresh => MetaWriter::create(dir, src, versions),
        Rewind::Keep(keep) => MetaWriter::open_append(dir, keep),
        Rewind::All => MetaWriter::reattach(dir),
    }
}

/// How long an untouched entry survives. Long enough that "the session I was reading last week"
/// still resumes; short enough that a machine's cache does not grow forever.
pub const KEEP_FOR: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 3600);

/// When a LOCKED entry stops being taken at its word. A lock normally makes an entry untouchable
/// without probing — probing every entry on every start is exactly the cost a sweep should not
/// pay — but a crashed holder must not pin bytes forever, so past this age the lock is probed.
///
/// Necessarily longer than [`KEEP_FOR`]: the window between them is where the lock actually does
/// something, and if it were shorter the trust would never apply at all.
pub const LOCK_TRUSTED_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

const _: () = assert!(
    LOCK_TRUSTED_FOR.as_secs() > KEEP_FOR.as_secs(),
    "a lock must be trusted for longer than an entry survives, or it protects nothing"
);

/// Delete durable entries nobody is using (#96 §11 step 9). Best-effort throughout: a sweep that
/// cannot read a directory simply keeps whatever is in it.
///
/// Called once per durable cache construction. It is a directory walk, not a read of any stream.
pub fn gc(root: &Path) {
    let now = std::time::SystemTime::now();
    let age = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
    };
    let Ok(presentations) = std::fs::read_dir(root) else {
        return;
    };
    for p in presentations.flatten() {
        let Ok(entries) = std::fs::read_dir(p.path()) else {
            continue;
        };
        for e in entries.flatten() {
            let dir = e.path();
            if !dir.is_dir() {
                continue;
            }
            // The meta stream IS the activity signal — it is appended on every commit — so its
            // mtime is how long since anything happened here. An entry with no stream yet falls
            // back to the directory's own.
            let Some(idle) = age(&meta_path(&dir)).or_else(|| age(&dir)) else {
                continue;
            };
            if idle < KEEP_FOR {
                continue;
            }
            if lock::read::<serde_json::Value>(&dir).is_some_and(|h| {
                // Below the cap a lock is trusted outright. Above it, the holder has to prove it
                // still exists — otherwise a crash would pin these bytes permanently.
                idle < LOCK_TRUSTED_FOR || lock::pid_alive(h.pid)
            }) {
                continue;
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::meta_stream::{MetaRecord, Resume};

    #[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Note;

    fn versions() -> Versions {
        Versions {
            format: 1,
            fold: 1,
            flavor: None,
        }
    }
    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cr-admit-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// Backdate an entry's meta stream by `by`, so a sweep sees the entry as that idle.
    fn age_to(dir: &Path, by: std::time::Duration) {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(meta_path(dir))
            .unwrap();
        f.set_modified(std::time::SystemTime::now() - by).unwrap();
    }

    /// A source plus a stream describing `n` commits over it.
    fn seeded(root: &Path, n: usize) -> PathBuf {
        let src = root.join("t.jsonl");
        std::fs::write(&src, "abcdefghij".repeat(50)).unwrap();
        let dir = root.join(Presentation::Tui.dir_name()).join("s1");
        let mut w = MetaWriter::create(&dir, &src, versions()).unwrap();
        for i in 1..=n {
            w.append(&MetaRecord {
                turns: Some(1),
                resume: Some(Resume {
                    id: i,
                    replay_from: (i * 10) as u64,
                    prev_ts: None,
                    pending_ts: None,
                    pre: serde_json::Value::Null,
                    metrics_state: serde_json::Value::Null,
                    window: None,
                }),
                ..Default::default()
            })
            .unwrap();
        }
        w.flush().unwrap();
        src
    }
    fn admit_at(root: &Path, src: &Path, committed: usize) -> Claim<Note> {
        claim(
            root,
            Presentation::Tui,
            "s1",
            src,
            versions(),
            |_| Backing::Committed(committed),
            |_| true,
        )
    }

    #[test]
    fn a_first_run_is_cold_with_no_prior_cache() {
        let root = tmp("first");
        let src = root.join("t.jsonl");
        std::fs::write(&src, "x\n").unwrap();
        match admit_at(&root, &src, 0) {
            Claim::Ours {
                origin, resumed, ..
            } => {
                assert_eq!(origin, Origin::Cold(ColdReason::NoPriorCache));
                assert!(resumed.is_none(), "nothing to resume from");
            }
            _ => panic!("a free entry must be Owned"),
        }
    }

    #[test]
    fn a_valid_cache_resumes_at_the_last_corroborated_commit() {
        let root = tmp("resume");
        let src = seeded(&root, 3);
        match admit_at(&root, &src, 3) {
            Claim::Ours {
                origin, resumed, ..
            } => {
                assert_eq!(
                    origin,
                    Origin::Resumed {
                        committed: 3,
                        replay_from: 30
                    }
                );
                assert_eq!(resumed.unwrap().committed, 3);
            }
            _ => panic!("expected Owned"),
        }
    }

    /// The content stream is the AUTHORITY: meta describing commits it cannot corroborate is
    /// ignored, never trusted (I1).
    #[test]
    fn meta_ahead_of_content_aligns_down() {
        let root = tmp("ahead");
        let src = seeded(&root, 3);
        match admit_at(&root, &src, 2) {
            Claim::Ours { origin, .. } => assert_eq!(
                origin,
                Origin::Resumed {
                    committed: 2,
                    replay_from: 20
                },
                "must fall back to what the content stream supports"
            ),
            _ => panic!("expected Owned"),
        }
    }

    /// #s1461: a stream that kept a window is rejected where the bytes below the resume point are
    /// others, under the same first line. One from before it was kept resumes as it did, and so does
    /// a record with a field this build does not know, which is how a version before this one reads
    /// the window.
    #[test]
    fn a_resume_compares_the_window_where_the_stream_kept_one() {
        // `after`: how many records without a resume point follow the one that has it.
        let origin = |name: &str, kept: bool, rewritten: bool, more: &str, after: usize| {
            let root = tmp(name);
            let src = seeded(&root, 3);
            std::fs::write(&src, format!("first\n{}", "abcdefghij".repeat(10))).unwrap();
            let dir = root.join(Presentation::Tui.dir_name()).join("s1");
            let mut w = MetaWriter::create(&dir, &src, versions()).unwrap();
            w.append(&MetaRecord {
                resume: Some(Resume {
                    id: 3,
                    replay_from: 30,
                    prev_ts: None,
                    pending_ts: None,
                    pre: serde_json::Value::Null,
                    metrics_state: serde_json::Value::Null,
                    window: kept.then(|| window_at(&src, 30).unwrap()),
                }),
                ..Default::default()
            })
            .unwrap();
            w.flush().unwrap();
            drop(w);
            let stream = std::fs::read_to_string(meta_path(&dir)).unwrap();
            let stream = stream.replace("\"replay_from\":30", &format!("\"replay_from\":30{more}"));
            let stream = stream + &"{\"turns\":0}\n".repeat(after);
            std::fs::write(meta_path(&dir), stream).unwrap();
            if rewritten {
                std::fs::write(&src, format!("first\n{}", "klmnopqrst".repeat(10))).unwrap();
            }
            let unchanged = stream_unchanged(&dir, &src, &versions());
            match admit_at(&root, &src, 3) {
                Claim::Ours { origin, .. } => (origin, unchanged),
                _ => panic!("a free entry must be Owned"),
            }
        };
        let resumed = (
            Origin::Resumed {
                committed: 3,
                replay_from: 30,
            },
            true,
        );
        assert_eq!(origin("window-same", true, false, "", 0), resumed);
        assert_eq!(
            origin("window-other", true, true, "", 0),
            (Origin::Cold(ColdReason::SourceRewritten), false)
        );
        assert_eq!(origin("window-none", false, true, "", 0), resumed);
        assert_eq!(
            origin("window-unknown", true, false, ",\"later\":[1]", 0),
            resumed
        );
        // The point lies further from the stream's end than one read reaches.
        assert_eq!(origin("window-far-same", true, false, "", 9_000), resumed);
        assert_eq!(
            origin("window-far-other", true, true, "", 9_000),
            (Origin::Cold(ColdReason::SourceRewritten), false)
        );
    }

    /// A rewritten source must be REJECTED, not silently resumed against — the false-accept
    /// class, which yields wrong output rather than a no-op.
    #[test]
    fn a_rewritten_source_is_rejected() {
        let root = tmp("rewrite");
        let src = seeded(&root, 3);
        std::fs::write(
            &src,
            "completely different content that is also long enough",
        )
        .unwrap();
        match admit_at(&root, &src, 3) {
            Claim::Ours {
                origin, resumed, ..
            } => {
                assert_eq!(origin, Origin::Cold(ColdReason::SourceRewritten));
                assert!(resumed.is_none());
            }
            _ => panic!("expected Owned with a cold origin"),
        }
    }

    /// A truncated source cannot reach its recorded partition.
    #[test]
    fn a_truncated_source_is_rejected() {
        let root = tmp("trunc");
        let src = seeded(&root, 3);
        std::fs::write(&src, "ab").unwrap();
        match admit_at(&root, &src, 3) {
            Claim::Ours { origin, .. } => {
                assert_eq!(origin, Origin::Cold(ColdReason::SourceRewritten))
            }
            _ => panic!("expected Owned"),
        }
    }

    /// A fold-logic bump invalidates: a resume would otherwise splice blocks built by two
    /// different folds into one session.
    #[test]
    fn a_version_change_is_rejected() {
        let root = tmp("ver");
        let src = seeded(&root, 3);
        let newer = Versions {
            format: 1,
            fold: 2,
            flavor: None,
        };
        match claim::<Note>(
            &root,
            Presentation::Tui,
            "s1",
            &src,
            newer,
            |_| Backing::Committed(3),
            |_| true,
        ) {
            Claim::Ours { origin, .. } => {
                assert_eq!(origin, Origin::Cold(ColdReason::VersionChanged))
            }
            _ => panic!("expected Owned"),
        }
    }

    /// Pre-correction quotation caches must rebuild in both non-HTML namespaces.
    #[test]
    fn pre_correction_quotation_caches_rebuild_in_tui_and_json() {
        for (presentation, prior_fold) in [Presentation::Tui, Presentation::Json]
            .into_iter()
            .flat_map(|presentation| [55, 56, 57, 58, 59, 60, 61].map(|fold| (presentation, fold)))
        {
            let root = tmp(&format!(
                "quoted-fold{prior_fold}-{}",
                presentation.dir_name()
            ));
            let src = root.join("source.jsonl");
            std::fs::write(&src, "abcdefghij".repeat(50)).unwrap();
            let dir = entry_dir(&root, presentation, "s1");
            let current = Versions::current(None);
            let mut prior = current.clone();
            prior.fold = prior_fold;
            let mut writer = MetaWriter::create(&dir, &src, prior.clone()).unwrap();
            writer
                .append(&MetaRecord {
                    turns: Some(1),
                    resume: Some(Resume {
                        id: 1,
                        replay_from: 10,
                        prev_ts: None,
                        pending_ts: None,
                        pre: serde_json::Value::Null,
                        metrics_state: serde_json::Value::Null,
                        window: None,
                    }),
                    ..Default::default()
                })
                .unwrap();
            writer.flush().unwrap();
            drop(writer);
            assert_eq!(
                recover(&dir, &src, &prior, 1).unwrap().unwrap().committed,
                1,
                "the prior entry must be valid, so version rejection is discriminating"
            );
            match claim::<Note>(
                &root,
                presentation,
                "s1",
                &src,
                current.clone(),
                |_| Backing::Committed(1),
                |_| true,
            ) {
                Claim::Ours {
                    origin, resumed, ..
                } => {
                    assert_eq!(origin, Origin::Cold(ColdReason::VersionChanged));
                    assert!(resumed.is_none(), "pre-correction blocks must not resume");
                }
                _ => panic!("a valid unheld prior entry must be owned for rebuilding"),
            }
            let mut writer = writer_for(&dir, &src, current.clone(), Rewind::Fresh).unwrap();
            writer.flush().unwrap();
            let (header, _) = MetaReader::open(&dir).unwrap().unwrap();
            assert_eq!(
                header.versions, current,
                "a fresh rebuild writes current versions"
            );
            assert!(
                recover(&dir, &src, &prior, 1).is_err(),
                "the rebuilt entry cannot use the old fold"
            );
        }
    }

    /// A live holder denies, and NOTHING is opened — the two-outcome invariant.
    #[test]
    fn a_live_holder_denies_and_opens_nothing() {
        let root = tmp("held");
        let src = seeded(&root, 1);
        let dir = root.join(Presentation::Tui.dir_name()).join("s1");
        std::fs::write(
            lock::lock_path(&dir),
            serde_json::to_string(&Holder::<Note> {
                pid: 999_999,
                dir: dir.clone(),
                note: None,
            })
            .unwrap(),
        )
        .unwrap();
        match admit_at(&root, &src, 1) {
            Claim::Denied(Denial::Held(h)) => assert_eq!(h.pid, 999_999),
            _ => panic!("a live holder must deny"),
        }
    }

    /// A fresh entry survives the sweep, and a stale unlocked one does not. (Ages are set by
    /// touching the entry's mtime — the alternative is a test that sleeps for two weeks.)
    #[test]
    fn gc_keeps_fresh_entries_and_removes_stale_ones() {
        let root = tmp("gc");
        let fresh = entry_dir(&root, Presentation::Tui, "fresh");
        let stale = entry_dir(&root, Presentation::Tui, "stale");
        for d in [&fresh, &stale] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(meta_path(d), "{}\n").unwrap();
        }
        age_to(&stale, KEEP_FOR * 2);

        gc(&root);
        assert!(fresh.exists(), "a fresh entry survives");
        assert!(!stale.exists(), "a stale one is swept");
    }

    /// A LOCK protects a stale entry — until it is old enough that a crashed holder would be
    /// pinning the bytes forever, at which point the holder has to prove it exists.
    #[test]
    fn gc_respects_a_lock_until_the_age_cap() {
        let root = tmp("gclock");
        let held = entry_dir(&root, Presentation::Tui, "held");
        let ancient = entry_dir(&root, Presentation::Tui, "ancient");
        for d in [&held, &ancient] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(meta_path(d), "{}\n").unwrap();
            std::fs::write(
                lock::lock_path(d),
                serde_json::to_string(&Holder::<Note> {
                    pid: lock::NO_PROCESS,
                    dir: d.clone(),
                    note: None,
                })
                .unwrap(),
            )
            .unwrap();
        }
        age_to(&held, KEEP_FOR * 2); // stale, but inside the lock's trust window
        age_to(&ancient, LOCK_TRUSTED_FOR * 2);

        gc(&root);
        assert!(held.exists(), "a lock is taken at its word below the cap");
        assert!(
            !ancient.exists(),
            "above the cap a dead holder no longer pins the bytes"
        );
    }

    /// The two presentations never contend: the directory and the lock are namespaced.
    #[test]
    fn presentations_do_not_contend() {
        let root = tmp("ns");
        let src = root.join("t.jsonl");
        std::fs::write(&src, "x\n").unwrap();
        let tui = claim::<Note>(
            &root,
            Presentation::Tui,
            "s",
            &src,
            versions(),
            |_| Backing::Committed(0),
            |_| true,
        );
        let html = claim::<Note>(
            &root,
            Presentation::Html,
            "s",
            &src,
            versions(),
            |_| Backing::Committed(0),
            |_| true,
        );
        assert!(matches!(tui, Claim::Ours { .. }));
        assert!(
            matches!(html, Claim::Ours { .. }),
            "a peer presentation must not be blocked"
        );
    }
}
