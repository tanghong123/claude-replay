//! #s869: a session that answered and reported no usage at all is unpriced (`cost_partial`, no
//! `cost_usd`), and one answer that reported usage keeps it priced. That verdict has to hold
//! across both of the resumes a real reader goes through, not only a cold fold:
//!
//! - the ledger's: a [`MetricsFold`] cursor parked at every line boundary, the file grown, the
//!   fold resumed;
//! - the durable cache's: a [`SessionAccumulator`] restored from its own meta records, written
//!   out and read back as a restart reads them, at every resume point the records offer.
//!
//! The two facts the rule reads ride in the metrics accumulator's state, so a resume that dropped
//! either would read a silent session as priced, or a reporting one as unpriced.
use claude_replay_agents::{ClaudeAdapter, QwenworkAdapter};
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    engine::{meta_stream::align, session::InMemoryStore},
    metrics::Metrics,
    metrics_fold::{FoldStart, MetricsFold},
    model::Block,
    SessionAccumulator,
};
use serde_json::json;
use std::path::PathBuf;

fn prompt(at: u32) -> String {
    json!({
        "type": "user",
        "timestamp": format!("2026-12-06T10:00:{at:02}.000Z"),
        "message": {"role": "user", "content": "go on"},
    })
    .to_string()
}

/// An answer naming `model`; with `reported`, a usage block the cost prices, and without it no
/// usage key at all, which is what a native Qoder or Qwenwork answer is.
fn answer(at: u32, model: &str, reported: bool) -> String {
    let mut v = json!({
        "type": "assistant",
        "timestamp": format!("2026-12-06T10:00:{at:02}.500Z"),
        "message": {"role": "assistant", "id": format!("msg_{at}"), "model": model,
                    "stop_reason": "end_turn", "content": [{"type": "text", "text": "done"}]},
    });
    if reported {
        v["message"]["usage"] = json!({"input_tokens": 5, "output_tokens": 2});
    }
    v.to_string()
}

/// A model the catalog prices, so a reporting answer gives a figure.
const PRICED: &str = "claude-opus-5-5";

/// The three orders the rule distinguishes, with the verdict each must reach:
/// `(name, lines, unpriced)`.
fn sessions(silent_model: &str) -> Vec<(&'static str, Vec<String>, bool)> {
    vec![
        (
            "silent only",
            vec![
                prompt(1),
                answer(1, silent_model, false),
                prompt(2),
                answer(2, silent_model, false),
            ],
            true,
        ),
        (
            "silent, then reported",
            vec![
                prompt(1),
                answer(1, silent_model, false),
                prompt(2),
                answer(2, PRICED, true),
            ],
            false,
        ),
        (
            "reported, then silent",
            vec![
                prompt(1),
                answer(1, PRICED, true),
                prompt(2),
                answer(2, silent_model, false),
            ],
            false,
        ),
    ]
}

/// The native clients' own model names: Qoder's router and a Qwenwork routing mode.
fn adapters() -> [(&'static dyn TranscriptAdapter, &'static str); 2] {
    [
        (&ClaudeAdapter, "auto"),
        (&QwenworkAdapter, "mode-0123456789abcdef0123456789abcdef"),
    ]
}

fn scratch(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cr-reported-nothing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    p
}

fn body(lines: &[String]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn drain(fold: &mut MetricsFold) {
    while fold.next_event().expect("fold reads").is_some() {}
}

fn verdict(m: &Metrics) -> (bool, bool) {
    (m.cost_partial, m.cost_usd.is_some())
}

#[test]
fn a_metrics_cursor_at_every_line_reaches_the_cold_verdict() {
    for (adapter, silent_model) in adapters() {
        for (name, lines, unpriced) in sessions(silent_model) {
            let full = body(&lines);
            let cold = {
                let p = scratch(&format!("{name}-cold.jsonl"), &full);
                let mut f = MetricsFold::open(adapter, &p, None).unwrap();
                drain(&mut f);
                f.metrics()
            };
            assert_eq!(
                verdict(&cold),
                (unpriced, !unpriced),
                "{:?} {name}: the cold verdict",
                adapter.agent()
            );
            for split in 0..lines.len() {
                let p = scratch(&format!("{name}-{split}.jsonl"), &body(&lines[..split]));
                let cursor = {
                    let mut run1 = MetricsFold::open(adapter, &p, None).unwrap();
                    drain(&mut run1);
                    run1.cursor().unwrap()
                };
                std::fs::write(&p, &full).unwrap();
                let mut run2 = MetricsFold::open(adapter, &p, Some(&cursor)).unwrap();
                assert_eq!(run2.start(), FoldStart::Resumed, "{name}: split {split}");
                drain(&mut run2);
                let resumed = run2.metrics();
                assert_eq!(
                    verdict(&resumed),
                    verdict(&cold),
                    "{:?} {name}: resumed at line {split}",
                    adapter.agent()
                );
                assert_eq!(
                    resumed, cold,
                    "{name}: resumed at line {split}, whole metrics"
                );
            }
        }
    }
}

#[test]
fn a_restored_session_at_every_resume_point_reaches_the_cold_verdict() {
    for (adapter, silent_model) in adapters() {
        for (name, lines, unpriced) in sessions(silent_model) {
            let mut cold = SessionAccumulator::new(adapter);
            let mut offset = 0;
            for line in &lines {
                cold.advance_at(offset, line);
                offset += line.len() as u64 + 1;
            }
            let expected = cold.fold().2;
            assert_eq!(
                verdict(&expected),
                (unpriced, !unpriced),
                "{:?} {name}: the cold verdict",
                adapter.agent()
            );

            // Each resume point the records offer, and how far in it resumed.
            let mut resumed_from = Vec::new();
            for split in 1..=lines.len() {
                let mut acc = SessionAccumulator::new(adapter);
                let mut records = Vec::new();
                let mut offset = 0;
                for line in &lines[..split] {
                    acc.advance_at(offset, line);
                    offset += line.len() as u64 + 1;
                    records.extend(acc.drain_meta());
                }
                let committed = acc.committed_tail(0);
                // Through the bytes a cache holds, as a restart reads them.
                let saved = serde_json::to_vec(&committed).unwrap();
                let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
                let records: Vec<_> = records
                    .iter()
                    .map(|r| serde_json::from_slice(&serde_json::to_vec(r).unwrap()).unwrap())
                    .collect();
                let Some(aligned) = align(&records, committed.len()).unwrap() else {
                    continue;
                };
                let mut run = SessionAccumulator::restore(
                    adapter,
                    InMemoryStore,
                    loaded[..aligned.committed].to_vec(),
                    aligned.meta,
                    &aligned.resume,
                );
                let mut offset = 0;
                for line in &lines {
                    if offset >= aligned.resume.replay_from {
                        run.advance_at(offset, line);
                    }
                    offset += line.len() as u64 + 1;
                }
                let got = run.fold().2;
                assert_eq!(
                    verdict(&got),
                    verdict(&expected),
                    "{:?} {name}: resumed after line {split} (from byte {})",
                    adapter.agent(),
                    aligned.resume.replay_from
                );
                resumed_from.push(aligned.resume.replay_from);
            }
            // The case is about a resume PAST the first answer, where the prefix's facts can only
            // come from the restored state; without one it would test nothing but the cold fold.
            let first_answer_end = (lines[0].len() + lines[1].len() + 2) as u64;
            assert!(
                resumed_from.iter().any(|&at| at >= first_answer_end),
                "{:?} {name}: no resume point past the first answer: {resumed_from:?}",
                adapter.agent()
            );
        }
    }
}
