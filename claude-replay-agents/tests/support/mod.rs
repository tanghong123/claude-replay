//! What the created-file cases share (`own_files.rs` for Claude, `own_files_codex.rs` for Codex).
use claude_replay_engine::model::Block;
use claude_replay_engine::{adapter::TranscriptAdapter, SessionAccumulator};

/// Every file call in the blocks, in order, wherever a span folded it: its name and the file of
/// the session's own it names.
pub fn calls(blocks: &[Block], out: &mut Vec<(String, Option<String>)>) {
    for b in blocks {
        match b {
            Block::ToolUse { name, own_file, .. }
                if matches!(
                    name.as_str(),
                    "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit"
                ) =>
            {
                out.push((name.clone(), own_file.clone()))
            }
            Block::Thinking { tools, .. } => calls(tools, out),
            Block::Withdrawn { reply, .. } => calls(reply, out),
            _ => {}
        }
    }
}

/// Folds `lines` cold, then resumed at every point a durable resume can take, and checks each
/// resume folds to the cold blocks; returns the cold blocks and how many resumes were taken.
pub fn every_resume_point(
    adapter: &'static dyn TranscriptAdapter,
    lines: &[String],
) -> (Vec<Block>, usize) {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
    let mut resumed = 0;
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
        let Some(aligned) = align(&records, committed.len()).unwrap() else {
            continue;
        };
        // Through the bytes a cache holds, so a field that does not survive them shows.
        let saved = serde_json::to_vec(&committed).unwrap();
        let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
        let mut run = SessionAccumulator::restore(
            adapter,
            InMemoryStore,
            loaded[..aligned.committed].to_vec(),
            aligned.meta,
            &aligned.resume,
        );
        let mut offset = 0;
        for line in lines {
            if offset >= aligned.resume.replay_from {
                run.advance_at(offset, line);
            }
            offset += line.len() as u64 + 1;
        }
        assert_eq!(run.fold().0, expected, "resumed at line {split}");
        resumed += 1;
    }
    (expected, resumed)
}
