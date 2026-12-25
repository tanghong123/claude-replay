//! **Whether a background wait still moves** (#s1269): when a session that waits on its own
//! background work, or that work itself, last did something. It is a row's `backgroundMovedAt`.
//!
//! The state cannot say it. `busy · background-work` stands for as long as a young child lives, and
//! for half an hour after each move of the transcript's file time, so a session that hangs inside its
//! wait reads as a healthy one. What counts here is something written:
//!
//! - a dated record in the session's own transcript, or in a helper's;
//! - an output file of a background command that grew. It holds no dates, so its size is kept from
//!   look to look, and the first look at a file takes its file time, once.
//!
//! A file time that moves with no byte written is nothing, and a child that merely lives is nothing.
//!
//! One look costs a listing of the folders and a `stat` for each file. A transcript's tail is read
//! only when its length changed and its file was written after the last thing known: a record is
//! never later than its file's time, so a folder of old helpers is never read.

use claude_replay_core::{Agent, BackgroundWork};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the looks before this one found, for one session. All times are epoch seconds.
#[derive(Default)]
pub(crate) struct BackgroundWatch {
    /// The answer: only ever later, but for a clock set back.
    at: Option<u64>,
    /// When the last look was.
    looked: u64,
    /// The length each transcript had when its tail was read.
    read: HashMap<PathBuf, u64>,
    /// The size of each output file.
    sizes: HashMap<PathBuf, u64>,
}

impl BackgroundWatch {
    /// Look again at `now`: when the session at `transcript` or its `work` last did something, never
    /// later than `now`; `None` when nothing says. A file that is gone or can't be read says nothing.
    pub(crate) fn look(
        &mut self,
        agent: Agent,
        transcript: &Path,
        work: &BackgroundWork,
        now: u64,
    ) -> Option<u64> {
        // The clock was set back: held at the new now once, so the answer doesn't run along with it.
        self.at = self.at.map(|at| at.min(now));

        let mut sizes = HashMap::with_capacity(work.outputs.len());
        for path in &work.outputs {
            let Some((wrote, size)) = written(path) else {
                continue;
            };
            match self.sizes.get(path) {
                None => self.note(wrote, now),
                // It grew since the last look, whatever its file time says.
                Some(was) if size > *was => self.note(wrote.max(self.looked), now),
                Some(_) => {}
            }
            sizes.insert(path.clone(), size);
        }
        self.sizes = sizes;

        // The latest written first: once one is no later than the answer, none after it is.
        let mut transcripts: Vec<(u64, u64, &Path)> = std::iter::once(transcript)
            .chain(work.transcripts.iter().map(PathBuf::as_path))
            .filter_map(|path| written(path).map(|(wrote, len)| (wrote, len, path)))
            .collect();
        transcripts.sort_unstable_by(|a, b| b.cmp(a));
        for (wrote, len, path) in transcripts {
            if self.at.is_some_and(|at| wrote <= at) {
                break;
            }
            if self.read.get(path) == Some(&len) {
                continue;
            }
            self.read.insert(path.to_path_buf(), len);
            match crate::index::last_record_ts(path, agent) {
                // A record dated later than now says only that something was written.
                Some(record) if record > now => self.note(wrote, now),
                Some(record) => self.note(record, now),
                None => {}
            }
        }
        self.looked = now;
        self.at
    }

    fn note(&mut self, at: u64, now: u64) {
        self.at = self.at.max(Some(at.min(now)));
    }
}

/// A file's time in epoch seconds, and its size.
fn written(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let at = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?;
    Some((at.as_secs(), meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const NOON: u64 = 1_798_113_600;
    const HOUR: u64 = 3600;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("cm-background-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        /// A file of `text` whose file time is `at`.
        fn put(&self, name: &str, text: &str, at: u64) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            touch(&path, at);
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn touch(path: &Path, at: u64) {
        std::fs::File::options()
            .append(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at))
            .unwrap();
    }

    fn record(at: u64) -> String {
        let ts = crate::state::rfc3339_from_epoch(at);
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":"terns"}},"timestamp":"{ts}"}}"#
        ) + "\n"
    }

    fn look(w: &mut BackgroundWatch, t: &Path, work: &BackgroundWork, now: u64) -> Option<u64> {
        w.look(Agent::CLAUDE, t, work, now)
    }

    /// File times that move each hour with no byte written, on the session's transcript, a helper's
    /// and an output file, are nothing: the answer stays where the last thing written put it.
    #[test]
    fn a_file_time_alone_is_no_move() {
        let s = Scratch::new("touch");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let helper = s.put("agent-a.jsonl", &record(NOON - 60), NOON - 60);
        let output = s.put("b.output", "one tern\n", NOON - 30);
        let work = BackgroundWork {
            transcripts: vec![helper.clone()],
            outputs: vec![output.clone()],
        };
        let mut w = BackgroundWatch::default();
        assert_eq!(look(&mut w, &own, &work, NOON + 60), Some(NOON));
        for hour in 1..=5 {
            let now = NOON + hour * HOUR;
            for path in [&own, &helper, &output] {
                touch(path, now);
            }
            assert_eq!(look(&mut w, &own, &work, now + 5), Some(NOON), "{hour} h");
        }
        // A monitor started now, over the transcripts' moved file times, reads the records too.
        let mut fresh = BackgroundWatch::default();
        let helpers = BackgroundWork {
            outputs: Vec::new(),
            ..work
        };
        assert_eq!(
            look(&mut fresh, &own, &helpers, NOON + 5 * HOUR + 9),
            Some(NOON)
        );
    }

    /// Each thing written moves it, to when it was written: a command's output, a helper's record, the
    /// session's own. Bytes with no date in a transcript don't.
    #[test]
    fn each_thing_written_moves_it() {
        let s = Scratch::new("moves");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let helper = s.put("agent-a.jsonl", &record(NOON - 60), NOON - 60);
        let output = s.put("b.output", "", NOON - 60);
        let work = BackgroundWork {
            transcripts: vec![helper.clone()],
            outputs: vec![output.clone()],
        };
        let mut w = BackgroundWatch::default();
        assert_eq!(look(&mut w, &own, &work, NOON + 10), Some(NOON));
        s.put("b.output", "one tern\n", NOON + HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + HOUR + 40),
            Some(NOON + HOUR)
        );
        let text = record(NOON - 60) + &record(NOON + 2 * HOUR);
        s.put("agent-a.jsonl", &text, NOON + 2 * HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + 2 * HOUR + 40),
            Some(NOON + 2 * HOUR)
        );
        let text = record(NOON) + &record(NOON + 3 * HOUR);
        s.put("own.jsonl", &text, NOON + 3 * HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + 3 * HOUR + 40),
            Some(NOON + 3 * HOUR)
        );
        let text = text + "{\"type\":\"last-prompt\",\"lastPrompt\":\"terns\"}\n";
        s.put("own.jsonl", &text, NOON + 4 * HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + 4 * HOUR + 40),
            Some(NOON + 3 * HOUR)
        );
    }

    /// A helper's last record can hold a long result after its date, so the date lies further back
    /// than the first 32 KiB.
    #[test]
    fn a_date_behind_a_long_result_is_found() {
        let s = Scratch::new("long");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let ts = crate::state::rfc3339_from_epoch(NOON + 50);
        let long = format!(
            "{{\"type\":\"user\",\"timestamp\":\"{ts}\",\"toolUseResult\":\"{}\"}}\n",
            "tern ".repeat(20_000)
        );
        let work = BackgroundWork {
            transcripts: vec![s.put("agent-a.jsonl", &(record(NOON) + &long), NOON + 50)],
            ..Default::default()
        };
        let mut w = BackgroundWatch::default();
        assert_eq!(look(&mut w, &own, &work, NOON + 60), Some(NOON + 50));
    }

    /// Files that go, folders that aren't there, a file cut short: nothing panics, and the answer
    /// stays. With nothing to go by there is none.
    #[test]
    fn what_cannot_be_read_says_nothing() {
        let s = Scratch::new("gone");
        let gone = s.0.join("gone/own.jsonl");
        let mut w = BackgroundWatch::default();
        assert_eq!(
            look(&mut w, &gone, &BackgroundWork::default(), NOON),
            None,
            "nothing says"
        );
        let undated = s.put("undated.jsonl", "{\"type\":\"mode\"}\n", NOON);
        assert_eq!(
            look(&mut w, &undated, &BackgroundWork::default(), NOON),
            None
        );

        let own = s.put("own.jsonl", &record(NOON), NOON);
        let output = s.put("b.output", "one tern\ntwo terns\n", NOON + 5);
        let work = BackgroundWork {
            // A folder where a transcript is looked for, and one that is not there.
            transcripts: vec![s.0.clone(), gone.clone()],
            outputs: vec![output.clone(), gone],
        };
        assert_eq!(look(&mut w, &own, &work, NOON + 10), Some(NOON + 5));
        s.put("b.output", "one\n", NOON + HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + HOUR),
            Some(NOON + 5),
            "cut short is not grown"
        );
        s.put("b.output", "one\ntwo\n", NOON + HOUR + 60);
        assert_eq!(
            look(&mut w, &own, &work, NOON + HOUR + 70),
            Some(NOON + HOUR + 60),
            "what it gains after the cut counts, though it was longer once"
        );
        std::fs::remove_file(&output).unwrap();
        std::fs::remove_file(&own).unwrap();
        assert_eq!(
            look(&mut w, &own, &work, NOON + 2 * HOUR),
            Some(NOON + HOUR + 60)
        );
    }

    /// Never later than now. A time in the future counts as now, once, and does not run along with the
    /// clock after that; an answer from before the clock was set back is held at the new now.
    #[test]
    fn no_answer_is_later_than_now() {
        let s = Scratch::new("future");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let output = s.put("b.output", "one tern\n", NOON + 9 * HOUR);
        let work = BackgroundWork {
            outputs: vec![output],
            ..Default::default()
        };
        let mut w = BackgroundWatch::default();
        assert_eq!(look(&mut w, &own, &work, NOON + 10), Some(NOON + 10));
        assert_eq!(look(&mut w, &own, &work, NOON + HOUR), Some(NOON + 10));

        // A record dated tomorrow, in a file written now.
        let text = record(NOON) + &record(NOON + 24 * HOUR);
        s.put("own.jsonl", &text, NOON + 2 * HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + 2 * HOUR + 5),
            Some(NOON + 2 * HOUR)
        );
        touch(&own, NOON + 3 * HOUR);
        assert_eq!(
            look(&mut w, &own, &work, NOON + 3 * HOUR),
            Some(NOON + 2 * HOUR)
        );

        // The clock goes back an hour and a half, then on.
        let back = NOON + HOUR + HOUR / 2;
        assert_eq!(look(&mut w, &own, &work, back), Some(back));
        assert_eq!(look(&mut w, &own, &work, back + 60), Some(back));
        // An output that grows then is still a move, though its file time is older than the last look.
        s.put("b.output", "one tern\ntwo terns\n", back - HOUR);
        assert_eq!(look(&mut w, &own, &work, back + 120), Some(back + 60));
    }

    /// Old helpers are not read, however many: only what was written after the answer is, and that once
    /// for each length.
    #[test]
    fn a_folder_of_old_helpers_is_not_read() {
        let s = Scratch::new("many");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let transcripts: Vec<PathBuf> = (0..200)
            .map(|i| {
                s.put(
                    &format!("agent-{i}.jsonl"),
                    &record(NOON - 60 - i),
                    NOON - 60 - i,
                )
            })
            .collect();
        let work = BackgroundWork {
            transcripts,
            ..Default::default()
        };
        let mut w = BackgroundWatch::default();
        assert_eq!(look(&mut w, &own, &work, NOON + 10), Some(NOON));
        assert_eq!(w.read.len(), 1, "the session's own alone");
        touch(&work.transcripts[7], NOON + HOUR);
        assert_eq!(look(&mut w, &own, &work, NOON + HOUR), Some(NOON));
        assert_eq!(w.read.len(), 2, "and the one whose file time moved");
    }

    /// What a look costs, printed: `cargo test -p claude-monitor --lib what_a_look_costs -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn what_a_look_costs() {
        let s = Scratch::new("cost");
        let own = s.put("own.jsonl", &record(NOON), NOON);
        let named = |kind: &str, ext: &str, text: &str| -> Vec<PathBuf> {
            (0..500)
                .map(|i| s.put(&format!("{kind}-{i}.{ext}"), text, NOON - i))
                .collect()
        };
        let outputs = named("b", "output", "one tern\n");
        let transcripts = named("agent", "jsonl", &record(NOON - 600));
        for (what, work) in [
            (
                "500 outputs",
                BackgroundWork {
                    outputs: outputs.clone(),
                    ..Default::default()
                },
            ),
            (
                "500 outputs, 500 helpers",
                BackgroundWork {
                    outputs,
                    transcripts,
                },
            ),
        ] {
            let mut w = BackgroundWatch::default();
            let began = std::time::Instant::now();
            look(&mut w, &own, &work, NOON + 1);
            let first = began.elapsed();
            let began = std::time::Instant::now();
            for i in 0..100 {
                look(&mut w, &own, &work, NOON + 2 + i);
            }
            println!(
                "{what}: first look {first:?}, later {:?}",
                began.elapsed() / 100
            );
            let began = std::time::Instant::now();
            for _ in 0..100 {
                assert!(std::fs::read_dir(&s.0).unwrap().count() > 1000);
            }
            println!("listing 1,001 entries: {:?}", began.elapsed() / 100);
        }
    }
}
