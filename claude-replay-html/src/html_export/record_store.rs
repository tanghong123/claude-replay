//! **The HTML frontend's [`BlockStore`] (#74)** — the presentation layer deciding what lives in
//! the `Session`'s `BV`: here, a [`RecordLocator`] into `<id>.records`, the append-only log of
//! **rendered wire-format JSON records**. `put` renders each committed block to its record
//! exactly once *as it commits* (the render-once side effect) and returns the locator — so the
//! `Session` itself captures the session in the form this presentation serves, `/pull` answers
//! committed zones as `{offset, len}` pointers clients range-read directly, and nothing is
//! stored twice (this replaces the former tier-b `.blocks` + `PullRender` double log).
//!
//! Read-back is deliberately impossible: a wire record is a one-way projection of its `Block`,
//! so this store implements [`BlockStore`] but NOT `BlockRead` — the type system then keeps
//! every committed consumer on the pointer path.

use super::turn_index::IndexFile;
use super::{render_blocks, EmitState};
use crate::cache::DurableStore;
use crate::engine::{BlockStore, SessionMeta};
use crate::fold::FoldPolicy;
use crate::model::{Block, BlockIndex, EpochSeconds};
use crate::Transcript;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Locator of one rendered record in the log: the record's bytes are
/// `log[offset .. offset + len]` (excluding the framing newline).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RecordLocator {
    pub offset: u64,
    pub len: u32,
}

/// What `put` needs to render: the serve run's presentation parameters. The resumable
/// [`EmitState`] (anchors/turn numbering follow on across ranges) sits beside it on the store.
struct RenderCx {
    fold: FoldPolicy,
    cwd: String,
    transcript: Transcript,
}

/// The wire-record log backing. Reads open the path per call (stateless), so a range read never
/// contends with the append handle.
struct Log {
    path: PathBuf,
    file: std::fs::File,
    len: u64,
}

pub struct RecordStore {
    log: Log,
    cx: RenderCx,
    emit: EmitState,
    /// The turn index beside the log (#s276), behind a lock of its own so a read through the
    /// session's shared store can bring a lagging one level with the log.
    index: std::sync::Mutex<IndexFile>,
}

impl RecordStore {
    /// Open the log, keeping what is there.
    ///
    /// There is no truncating constructor: a caller that wants a fresh log calls
    /// [`reset`](BlockStore::reset), and a durable open MUST be able to read the existing log
    /// before deciding whether to keep it (#96) — a constructor that truncated would destroy the
    /// evidence the decision rests on.
    pub(crate) fn open_append(
        path: &Path,
        fold: FoldPolicy,
        cwd: String,
        transcript: Transcript,
    ) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        let len = file.metadata()?.len();
        let index = IndexFile::open(path.with_extension("index"), path, len);
        Ok(Self {
            index: std::sync::Mutex::new(index),
            log: Log {
                path: path.to_path_buf(),
                file,
                len,
            },
            cx: RenderCx {
                fold,
                cwd,
                transcript,
            },
            emit: EmitState::default(),
        })
    }

    /// Cut the log to `len` bytes and leave the handle at the new end.
    /// The highest `b{n}` anchor the surviving prefix already spent, so a continuation cannot
    /// hand the same one out twice (#151). Scanned as BYTES rather than parsed: the marker is
    /// `"id":"b` with unescaped quotes, which cannot occur inside a JSON string value (there it
    /// is `\"id\":\"b`), so a transcript that merely TALKS about an anchor never matches. One
    /// pass over the prefix at resume, against a JSON parse of every record, which is the whole
    /// reason this is a scan.
    fn highest_block_anchor(&self) -> std::io::Result<usize> {
        use std::io::BufRead;
        let file = std::fs::File::open(&self.log.path)?;
        let mut reader = std::io::BufReader::new(std::io::Read::take(file, self.log.len));
        let mut line = Vec::new();
        let mut high = 0usize;
        loop {
            line.clear();
            if reader.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            high = high.max(highest_anchor_in(&line));
        }
        Ok(high)
    }

    fn cut_to(&mut self, len: u64) -> std::io::Result<()> {
        self.log.file.set_len(len)?;
        self.log.file.seek(SeekFrom::End(0))?;
        self.log.len = len;
        self.index_file().cut_to(len);
        Ok(())
    }

    fn index_file(&self) -> std::sync::MutexGuard<'_, IndexFile> {
        self.index.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The `/turn-index` reply (#s276) for a page still waiting for records `[0, upto)`, after
    /// indexing whatever the sidecar lacks.
    pub(crate) fn turn_index(&self, epoch: u64, upto: usize) -> serde_json::Value {
        self.index_file()
            .reply(&self.log.path, self.log.len, epoch, upto)
    }

    /// Current log length (EOF) — the end bound of a committed `{offset, len}` pointer.
    pub(crate) fn log_len(&self) -> u64 {
        self.log.len
    }

    /// The log's path: search on the server (#s278) reads its records outside the session lock.
    pub(crate) fn log_path(&self) -> &std::path::Path {
        &self.log.path
    }

    /// The render continuation as of the committed frontier — the open turn renders each poll
    /// from a CLONE of this (its ephemeral anchors never pollute the committed state).
    pub(crate) fn emit_snapshot(&self) -> EmitState {
        self.emit.clone()
    }

    /// `[start, end)` bytes off the log — the `/records` range read. Opens the path per call
    /// (stateless read), so live and reopened stores serve identically; empty on any I/O error
    /// or empty range (the committed zone is then simply absent from that reply).
    pub(crate) fn read_range(&self, start: u64, end: u64) -> Vec<u8> {
        let end = end.min(self.log.len);
        if end <= start {
            return Vec::new();
        }
        match std::fs::File::open(&self.log.path) {
            Ok(mut f) => {
                let mut buf = vec![0u8; (end - start) as usize];
                if f.seek(SeekFrom::Start(start)).is_ok() && f.read_exact(&mut buf).is_ok() {
                    buf
                } else {
                    Vec::new()
                }
            }
            Err(_) => Vec::new(),
        }
    }

    /// The `/records` range read, in WHOLE records (#s274): `None` when `start` is not where a
    /// record starts (byte 0, or just after a framing newline), and an end inside a record carried
    /// on to that record's end. Secret masking (#365) finds a JSON string's quotes by counting from
    /// the first byte of a reply, so a reply that starts or ends inside a record could carry a
    /// secret unmasked to a phone; every pointer the server issues is a record boundary, and a
    /// client reading a long range in pieces asks from boundaries it has seen.
    pub(crate) fn read_records(&self, start: u64, end: u64) -> Option<Vec<u8>> {
        use std::io::BufRead;
        if start > 0 {
            let mut before = [0u8; 1];
            let mut f = std::fs::File::open(&self.log.path).ok()?;
            f.seek(SeekFrom::Start(start - 1)).ok()?;
            f.read_exact(&mut before).ok()?;
            if before[0] != b'\n' {
                return None;
            }
        }
        let mut bytes = self.read_range(start, end);
        let end = start + bytes.len() as u64;
        if end < self.log.len && bytes.last().is_some_and(|b| *b != b'\n') {
            if let Ok(mut f) = std::fs::File::open(&self.log.path) {
                if f.seek(SeekFrom::Start(end)).is_ok() {
                    let mut rest =
                        std::io::BufReader::new(std::io::Read::take(f, self.log.len - end));
                    let _ = rest.read_until(b'\n', &mut bytes);
                }
            }
        }
        Some(bytes)
    }
}

impl BlockStore for RecordStore {
    type Bv = RecordLocator;

    /// #s617: a prompt of pictures alone is named by the pictures after it ("[2 images]"), which a
    /// record rendered alone cannot see; the drain can, so their count goes in with it.
    fn put_with_next(
        &mut self,
        b: Block,
        at: BlockIndex,
        user_times: &[Option<EpochSeconds>],
        turn_durations: &[Option<u64>],
        next: &[Block],
    ) -> RecordLocator {
        self.emit.images_next = super::images_following(next);
        self.put(b, at, user_times, turn_durations)
    }

    fn put_with_answers(
        &mut self,
        b: Block,
        _at: BlockIndex,
        user_times: &[Option<EpochSeconds>],
        turn_durations: &[Option<u64>],
        turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
        next: &[Block],
    ) -> RecordLocator {
        self.emit.images_next = super::images_following(next);
        self.put_record(b, user_times, turn_durations, turn_answers)
    }

    /// Render-once TO DISK: one wire record per committed block, appended with its framing
    /// newline; the locator is the `Bv` the `Session` holds. `user_times` is the session's
    /// per-turn clock — `EmitState::seen_turns` indexes into it exactly as the whole-session
    /// render does, so the record bytes are identical to a batch export's.
    fn put(
        &mut self,
        b: Block,
        _at: BlockIndex,
        user_times: &[Option<EpochSeconds>],
        turn_durations: &[Option<u64>],
    ) -> RecordLocator {
        self.put_record(b, user_times, turn_durations, &[])
    }

    /// A source truncation rebuilt the session: restart the log (truncate + rewind) and the
    /// render continuation. The epoch bump that accompanies the reset resyncs every client, so
    /// no outstanding pointer can reference the discarded bytes.
    fn reset(&mut self) {
        let _ = self.cut_to(0);
        self.emit = EmitState::default();
    }
}

impl RecordStore {
    fn put_record(
        &mut self,
        b: Block,
        user_times: &[Option<EpochSeconds>],
        turn_durations: &[Option<u64>],
        turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
    ) -> RecordLocator {
        let cx = &self.cx;
        let lines = render_blocks(
            &[b],
            user_times,
            turn_durations,
            turn_answers,
            &cx.fold,
            &cx.cwd,
            true,
            true,
            None,
            Some(&cx.transcript),
            &mut self.emit,
        );
        debug_assert_eq!(lines.len(), 1, "one wire record per block");
        let rec = &lines[0];
        let locator = RecordLocator {
            offset: self.log.len,
            len: rec.len() as u32,
        };
        let _ = self.log.file.write_all(rec.as_bytes());
        let _ = self.log.file.write_all(b"\n");
        self.log.len += rec.len() as u64 + 1;
        // The turn index grows with the log (#s276), parsed only while it is level with it.
        let mut index = self.index_file();
        if index.level_at(locator.offset) {
            if let Ok(record) = serde_json::from_str::<serde_json::Value>(rec) {
                index.push(&record, locator.offset, rec.as_bytes());
            }
        }
        drop(index);
        locator
    }
}

impl DurableStore for RecordStore {
    /// Rebuild the committed locator table by walking the log's framing newlines, **from byte
    /// `from` onward** (#109 — see [`DurableStore::load_from`]). `from` is clamped to the log's
    /// length, so an offset past the end yields nothing rather than extending the file.
    ///
    /// A **torn trailing record** is dropped *and* cut, so `log_len` stays an honest append
    /// offset: appending after a fragment would splice a new record onto half an old one and
    /// every locator past it would address garbage.
    fn load_from(&mut self, from: u64) -> std::io::Result<Vec<RecordLocator>> {
        let mut buf = Vec::new();
        let from = match std::fs::File::open(&self.log.path) {
            Ok(mut f) => {
                let from = from.min(f.metadata()?.len());
                // `from` must name a record BOUNDARY. Mid-record, the first slice below is a
                // fragment, the walk stops at once, and the torn-tail cut truncates the log to
                // `from` — discarding every complete record above it. The caller is told rather
                // than clamped: only it knows what it meant to do with the prefix.
                if from > 0 {
                    f.seek(SeekFrom::Start(from - 1))?;
                    let mut b = [0u8; 1];
                    f.read_exact(&mut b)?;
                    if b[0] != b'\n' {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "load_from: offset is not a record boundary",
                        ));
                    }
                }
                f.seek(SeekFrom::Start(from))?;
                f.read_to_end(&mut buf)?;
                from
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        let mut at = from;
        for line in buf.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break; // the writer died mid-append
            }
            if !one_record(&line[..line.len() - 1]) {
                break; // two records share this line (#168) — torn, in the same sense
            }
            out.push(RecordLocator {
                offset: at,
                len: line.len() as u32 - 1, // the locator excludes the framing newline
            });
            at += line.len() as u64;
        }
        if at != self.log.len || at != from + buf.len() as u64 {
            self.cut_to(at)?;
        }
        Ok(out)
    }

    fn backing_len(&self) -> u64 {
        self.log.len
    }

    fn digest(&self, len: u64) -> Option<u64> {
        use std::hash::Hasher;
        use std::io::BufRead;
        if self.log.len < len {
            return None;
        }
        let file = std::fs::File::open(&self.log.path).ok()?;
        let mut log = std::io::BufReader::with_capacity(1 << 16, file.take(len));
        let mut hash = std::hash::DefaultHasher::new();
        let mut read = 0;
        loop {
            let piece = log.fill_buf().ok()?;
            if piece.is_empty() {
                break;
            }
            hash.write(piece);
            let n = piece.len();
            log.consume(n);
            read += n as u64;
        }
        (read == len).then(|| hash.finish())
    }

    /// Cut the log to `n` records and **derive** the render continuation from the prefix that
    /// survives (#96 §4.3: no presentation state is persisted).
    ///
    /// The turn counters are facts about the prefix — both advance once per `UserText`/`Command`,
    /// which is exactly what the header's `turns` counts — and the sidebar accumulator starts
    /// empty because the live path never reads it (a served page builds its turn index from the
    /// records themselves; only the static bundle, which never resumes, consumes it).
    ///
    /// `next_block` is the one that cannot be counted from lines, and used to be (#151). The old
    /// rule read "one record per committed block makes `next_block` the block count", and folding
    /// ended that: a folded record carries its children inside a `blocks` part, each child spends
    /// a `block_id()`, and none of them gets a line. Measured on a real session — 13,085 lines,
    /// 27,032 ids issued, high-water mark b20775 — a resume restarted the counter near 13,085 and
    /// re-issued some seven thousand anchors. Two records then answered to one id, `#` links and
    /// every DOM→record lookup could resolve to the wrong one, and an image whose id was re-spent
    /// on a bash call opened as "That image cannot be opened".
    ///
    /// So it is derived from what the prefix actually SPENT, not from how many lines hold it.
    fn adopt(&mut self, n: usize, meta: &SessionMeta) -> std::io::Result<()> {
        let end = self.load()?.get(n).map(|l| l.offset);
        if let Some(end) = end {
            self.cut_to(end)?;
        }
        let spent = self.highest_block_anchor()?.max(n);
        self.emit = EmitState::resumed(spent, meta.turns);
        Ok(())
    }
}

/// Whether `line` (its framing newline already stripped) holds exactly ONE complete JSON value.
///
/// A brace scan, not a parse: 30 MB of `serde_json` on every resume would be paid by every
/// admission, where this is a byte walk over bytes already in memory. It has one job — catch a
/// line carrying TWO records because two writers interleaved their record/newline pairs (#168).
/// That damage is invisible to the framing walk (a merged pair reads as one locator) and fatal in
/// the browser, where each line goes through `JSON.parse`, so without a check here an entry
/// corrupted once serves a blank page forever.
fn one_record(line: &[u8]) -> bool {
    let (mut depth, mut in_str, mut escaped, mut closed) = (0i32, false, false, false);
    for &b in line {
        if escaped {
            escaped = false;
        } else if in_str {
            match b {
                b'\\' => escaped = true,
                b'"' => in_str = false,
                _ => {}
            }
        } else {
            match b {
                b'"' => in_str = true,
                b'{' | b'[' => {
                    if closed {
                        return false; // a second value on this line
                    }
                    depth += 1;
                }
                b'}' | b']' => {
                    depth -= 1;
                    if depth <= 0 {
                        closed = true;
                    }
                }
                _ => {}
            }
        }
    }
    closed && depth == 0 && !in_str && !escaped
}

/// What a second server finds when it discovers this one already holds a session (#96 §8.4):
/// where to go instead. `None` until the listener binds — a real state, not a defensive option.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HtmlNote {
    pub port: u16,
}

/// The highest `b{n}` anchor in one wire record (#151). The marker carries UNESCAPED quotes,
/// which cannot occur inside a JSON string value — there it is `\\"id\\":\\"b` — so a transcript
/// that merely quotes an anchor never counts as having spent one.
fn highest_anchor_in(line: &[u8]) -> usize {
    const MARK: &[u8] = b"\"id\":\"b";
    let mut high = 0usize;
    let mut at = 0;
    while let Some(hit) = find(&line[at..], MARK) {
        let mut k = at + hit + MARK.len();
        let (mut value, mut digits) = (0usize, 0u32);
        while k < line.len() && line[k].is_ascii_digit() {
            value = value * 10 + (line[k] - b'0') as usize;
            digits += 1;
            k += 1;
        }
        if digits > 0 && k < line.len() && line[k] == b'"' {
            high = high.max(value);
        }
        at = k.max(at + hit + MARK.len());
    }
    high
}

/// The first index of `needle` in `hay` — a plain scan, since the prefix walk needs no more.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::{Admission, Presentation, SessionCache};
    use crate::engine::meta_stream::Versions;
    use crate::Agent;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Cache = SessionCache<RecordStore, ()>;

    fn tmp(n: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "cr-recdur-{}-{n}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn user(t: &str, s: u32) -> String {
        format!("{{\"type\":\"user\",\"cwd\":\"/r\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"{t}\"}}]}},\"timestamp\":\"2026-07-26T10:00:{s:02}Z\"}}\n")
    }
    fn asst(t: &str, s: u32) -> String {
        format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{t}\"}}],\"usage\":{{\"input_tokens\":5,\"output_tokens\":8}}}},\"timestamp\":\"2026-07-26T10:00:{s:02}Z\"}}\n")
    }
    fn tool(id: &str, s: u32) -> String {
        format!("{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"Bash\",\"input\":{{\"command\":\"ls\"}}}}]}},\"timestamp\":\"2026-07-26T10:00:{s:02}Z\"}}\n")
    }
    fn result(id: &str, s: u32) -> String {
        format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":\"out\"}}]}},\"timestamp\":\"2026-07-26T10:00:{s:02}Z\"}}\n")
    }

    fn write_transcript(p: &Path, turns: usize) {
        let mut s = String::new();
        for i in 0..turns {
            let t = (i * 4) as u32;
            s.push_str(&user(&format!("ask {i}"), t));
            s.push_str(&tool(&format!("b{i}"), t + 1));
            s.push_str(&result(&format!("b{i}"), t + 2));
            s.push_str(&asst(&format!("reply {i}"), t + 3));
        }
        std::fs::write(p, s).unwrap();
    }

    fn append(p: &Path, s: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(s.as_bytes()).unwrap();
    }

    fn cache(root: &Path) -> Cache {
        Cache::new(crate::cache::PerSession::new(
            root.to_path_buf(),
            Presentation::Html,
            Versions::current(Some(7)),
        ))
    }

    /// Open through the real API and fold to EOF; returns the record log's bytes.
    fn open_and_fold(c: &Cache, root: &Path, src: &Path) -> (String, crate::cache::admit::Origin) {
        c.register(
            "s",
            crate::Transcript::open(Agent::CLAUDE, src.to_path_buf()),
        );
        let fold = crate::fold::FoldPolicy::default();
        let srcp = src.to_path_buf();
        let origin = match c.admit("s", move |dir| {
            RecordStore::open_append(
                &dir.join("records.jsonl"),
                fold.clone(),
                "/r".into(),
                crate::Transcript::open(Agent::CLAUDE, srcp.clone()),
            )
        }) {
            Admission::Owned { session, origin } => {
                let _ = session.advance();
                origin
            }
            Admission::Denied(_) => panic!("a free entry must be Owned"),
        };
        let log =
            crate::cache::admit::entry_dir(root, Presentation::Html, "s").join("records.jsonl");
        (std::fs::read_to_string(log).unwrap_or_default(), origin)
    }

    /// The brace scan, on the shapes it has to separate: one record, two records sharing a line,
    /// and the string contents that must not fool it (braces and escaped quotes are ordinary
    /// characters inside a rendered HTML body, and every record carries one).
    #[test]
    fn one_record_separates_a_single_value_from_a_merged_pair() {
        assert!(one_record(br#"{"id":"b1","t":"block"}"#));
        assert!(
            one_record(br#"{"h":"<p>a } { b</p>","p":"md"}"#),
            "braces in a string"
        );
        assert!(
            one_record(br#"{"h":"he said \"}{\" once"}"#),
            "escaped quotes"
        );
        assert!(
            !one_record(br#"{"id":"b1"}{"id":"b2"}"#),
            "two writers, one line"
        );
        assert!(
            !one_record(br#"{"id":"b1"}{"id":"#),
            "…and a torn second one"
        );
        assert!(!one_record(br#"{"id":"b1""#), "unterminated");
        assert!(!one_record(b""));
    }

    /// #168: a log where two writers interleaved leaves a line carrying TWO records. The framing
    /// walk cannot see it — a merged pair reads as one locator — and the browser's `JSON.parse`
    /// dies on it, so an entry damaged once served a blank page forever with nothing logged.
    /// Re-admitting must treat that line the way it treats a torn tail: stop, cut, refold.
    #[test]
    fn a_merged_record_line_is_cut_and_refolded() {
        let root = tmp("merged");
        let src = root.join("t.jsonl");
        write_transcript(&src, 6);
        let reference = {
            let c = cache(&root);
            let (log, _) = open_and_fold(&c, &root, &src);
            c.release_all();
            log
        };
        let log_path =
            crate::cache::admit::entry_dir(&root, Presentation::Html, "s").join("records.jsonl");

        // Damage it exactly as the race does: drop ONE framing newline, so two records share a
        // line and the file keeps the extra newline that the second writer's `write("\n")` left.
        let lines: Vec<&str> = reference.lines().collect();
        let at = lines.len() / 2;
        let damaged = format!(
            "{}\n{}{}\n\n{}\n",
            lines[..at].join("\n"),
            lines[at],
            lines[at + 1],
            lines[at + 2..].join("\n")
        );
        std::fs::write(&log_path, &damaged).unwrap();
        assert!(
            damaged.lines().any(|l| !one_record(l.as_bytes())),
            "the fixture must actually be corrupt"
        );

        // Re-admit: the entry heals instead of serving what it cannot parse.
        let c = cache(&root);
        let (healed, _) = open_and_fold(&c, &root, &src);
        c.release_all();
        for line in healed.lines() {
            assert!(
                one_record(line.as_bytes()),
                "every served line must be one record: {line}"
            );
        }
        assert_eq!(healed, reference, "and the refold restores the same log");
    }

    /// **The HTML half of the resume oracle** (#96 R5). The wire records a resumed server
    /// writes must be byte-identical to a cold run's — which is really a test of the derived
    /// `EmitState`: `next_block` (the `b{n}` anchors) and the two turn counters are *computed*
    /// from the restored prefix rather than persisted with it, and nothing else would catch a
    /// wrong derivation. The byte gate cannot: its corpus never resumes.
    #[test]
    fn a_resumed_record_log_is_byte_identical_to_a_cold_one() {
        // Cold reference: one run over the whole transcript.
        let root_a = tmp("cold");
        let src_a = root_a.join("t.jsonl");
        write_transcript(&src_a, 6);
        let cold = {
            let c = cache(&root_a);
            let (log, origin) = open_and_fold(&c, &root_a, &src_a);
            assert!(matches!(origin, crate::cache::admit::Origin::Cold(_)));
            c.release_all();
            log
        };
        assert!(cold.lines().count() > 5, "the fixture must commit records");

        // Split run: fold 4 turns, drop the process, then resume and fold the rest.
        let root_b = tmp("resumed");
        let src_b = root_b.join("t.jsonl");
        write_transcript(&src_b, 4);
        {
            let c = cache(&root_b);
            open_and_fold(&c, &root_b, &src_b);
            c.release_all();
        }
        for i in 4..6 {
            let t = (i * 4) as u32;
            append(&src_b, &user(&format!("ask {i}"), t));
            append(&src_b, &tool(&format!("b{i}"), t + 1));
            append(&src_b, &result(&format!("b{i}"), t + 2));
            append(&src_b, &asst(&format!("reply {i}"), t + 3));
        }
        let c = cache(&root_b);
        let (resumed, origin) = open_and_fold(&c, &root_b, &src_b);
        assert!(
            matches!(origin, crate::cache::admit::Origin::Resumed { .. }),
            "the second run must resume, got {origin:?}"
        );
        assert_eq!(
            resumed, cold,
            "a resumed record log must equal a cold one, byte for byte"
        );
    }

    /// #151: the continuation must start past every anchor the prefix ALREADY SPENT, not past
    /// its line count. The two were the same thing until folding began nesting records: a folded
    /// record carries its children inside a `blocks` part, and each child spends an anchor
    /// without taking a line of its own. On a real session that left the counter roughly seven
    /// thousand behind — 13,085 lines against a high-water mark of b20775 — so a resume re-issued
    /// ids the prefix had used, two records answered to one id, and every DOM→record lookup could
    /// land on the wrong one. An image whose anchor had been re-spent on a bash call opened as
    /// "That image cannot be opened".
    ///
    /// This tests the SCAN the derivation rests on, because the folded fixtures here happen to
    /// give their nested records no anchors of their own, so a whole-log uniqueness assertion
    /// over them would pass whatever `adopt` did — coverage in name only.
    #[test]
    fn a_prefix_reports_the_highest_anchor_it_spent() {
        // A record whose NESTED child holds the higher anchor: the shape that made the line count
        // an undercount in the first place.
        let nested = br#"{"id":"b12","kind":"act","body":[{"p":"blocks","items":[{"id":"b900","kind":"bash"}]}]}"#;
        assert_eq!(
            highest_anchor_in(nested),
            900,
            "a nested child's anchor counts — it was spent"
        );
        assert_eq!(highest_anchor_in(br#"{"id":"b7"}"#), 7);
        assert_eq!(
            highest_anchor_in(br#"{"kind":"user"}"#),
            0,
            "no anchor, no claim"
        );
        // A transcript that merely QUOTES an anchor has not spent one: inside a JSON string the
        // quotes are escaped, so the marker cannot match.
        assert_eq!(
            highest_anchor_in(
                br#"{"id":"b3","body":[{"p":"pre","x":"see \"id\":\"b9999\" above"}]}"#
            ),
            3,
            "an anchor named in CONTENT is not an anchor the renderer handed out"
        );
        assert_eq!(
            highest_anchor_in(br#"{"id":"bxx"}"#),
            0,
            "b must be followed by digits"
        );
        assert_eq!(
            highest_anchor_in(br#"{"id":"b12"#),
            0,
            "an unterminated id is not a claim"
        );
    }

    /// #s276: the turn index is cut with the log, wherever the log is cut. The hard case is a log
    /// cut and grown back to the SAME length over records of the same sizes: lines left from before
    /// the cut chain perfectly over the new log, so only the cut itself keeps them from being
    /// served. Here the source shrinks (the session is rebuilt, the log cut to nothing) and grows
    /// again with prompts of the same length and different words; the index must name the new ones.
    /// Then the process goes, and a resumed one answers as a cold one does.
    #[test]
    fn the_turn_index_follows_every_cut_of_the_log() {
        let root = tmp("index-cut");
        let src = root.join("t.jsonl");
        let labels_of = |log: &str| -> Vec<String> {
            log.lines()
                .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
                .filter(|r| r["kind"] == "user" && r["turn"].is_u64())
                .map(|r| r["label"].as_str().unwrap_or("").to_string())
                .collect()
        };
        let index_labels = |ix: &serde_json::Value| -> Vec<String> {
            ix["turns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["label"].as_str().unwrap_or("").to_string())
                .collect()
        };
        write_transcript(&src, 6);
        let c = cache(&root);
        let (before, _) = open_and_fold(&c, &root, &src);
        let ss = c.shared_peek("s").expect("resident");
        let ix = ss.store_read(|e, st| st.turn_index(e, usize::MAX));
        assert_eq!(index_labels(&ix), labels_of(&before));

        // Shrink the source: the session is rebuilt and its log cut to nothing…
        write_transcript(&src, 3);
        ss.advance().unwrap();
        // …then grow it back with prompts of the same length in other words.
        for i in 3..6 {
            let t = (i * 4) as u32;
            append(&src, &user(&format!("ASK {i}"), t));
            append(&src, &tool(&format!("b{i}"), t + 1));
            append(&src, &result(&format!("b{i}"), t + 2));
            append(&src, &asst(&format!("reply {i}"), t + 3));
        }
        ss.advance().unwrap();
        let log_path =
            crate::cache::admit::entry_dir(&root, Presentation::Html, "s").join("records.jsonl");
        let after = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(
            after.len(),
            before.len(),
            "the log grew back to the same length"
        );
        assert_ne!(after, before);
        let ix = ss.store_read(|e, st| st.turn_index(e, usize::MAX));
        assert_eq!(
            index_labels(&ix),
            labels_of(&after),
            "the index names the new prompts"
        );
        assert!(index_labels(&ix).contains(&"ASK 4".to_string()));
        drop(ss);
        c.release_all();

        // A resumed process answers as a cold one over the same transcript.
        let c = cache(&root);
        open_and_fold(&c, &root, &src);
        let resumed = c
            .shared_peek("s")
            .unwrap()
            .store_read(|e, st| st.turn_index(e, usize::MAX));
        c.release_all();
        let fresh_root = tmp("index-cut-fresh");
        let c = cache(&fresh_root);
        open_and_fold(&c, &fresh_root, &src);
        let cold = c
            .shared_peek("s")
            .unwrap()
            .store_read(|e, st| st.turn_index(e, usize::MAX));
        c.release_all();
        for k in ["turns", "tools", "records", "bytes"] {
            assert_eq!(resumed[k], cold[k], "{k}");
        }
    }

    /// A changed render flavor (a different fold policy) must REBUILD, not resume: the records
    /// already on disk were rendered under the old one, and splicing the two would leave a page
    /// whose halves disagree about what is folded.
    #[test]
    fn a_changed_render_flavor_rebuilds() {
        let root = tmp("flavor");
        let src = root.join("t.jsonl");
        write_transcript(&src, 3);
        {
            let c = cache(&root);
            open_and_fold(&c, &root, &src);
            c.release_all();
        }
        let c = Cache::new(crate::cache::PerSession::new(
            root.clone(),
            Presentation::Html,
            Versions::current(Some(99)), // a different render fingerprint
        ));
        let (_, origin) = open_and_fold(&c, &root, &src);
        assert_eq!(
            origin,
            crate::cache::admit::Origin::Cold(crate::cache::ColdReason::VersionChanged)
        );
    }
}
