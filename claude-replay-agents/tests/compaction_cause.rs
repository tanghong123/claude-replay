//! #s828: Claude Code 2.1.335 writes a notice a few records after a compaction it ran while the
//! person was away, or after the prompt cache expired, and names the cause by the notice's `tag`.
//! The fold gives that cause to the divider the notice follows, reaching back over the files the
//! compaction put back. A resume begins at a line that opens a turn, and nothing between a boundary
//! and its notice opens one, so the divider is folded again with its notice on every path. This
//! pins that every resume point folds what a cold fold does.
use claude_replay_agents::ClaudeAdapter;
use claude_replay_engine::{
    adapter::TranscriptAdapter,
    model::{Block, CompactCause},
    SessionAccumulator,
};
use serde_json::{json, Value};

fn at(s: u32) -> String {
    format!("2026-12-03T01:{:02}:{:02}.000Z", s / 60, s % 60)
}

fn base(kind: &str, s: u32) -> Value {
    json!({"type": kind, "version": "2.1.335", "sessionId": "s-s828", "uuid": format!("{kind}-{s}"),
           "timestamp": at(s)})
}

fn with(mut v: Value, more: Value) -> String {
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    v.to_string()
}

fn prompt(text: &str, s: u32) -> String {
    with(
        base("user", s),
        json!({"message": {"role": "user", "content": text}}),
    )
}

fn answer(text: &str, s: u32) -> String {
    with(
        base("assistant", s),
        json!({"message": {"id": format!("m{s}"), "role": "assistant", "model": "claude-opus-5-5",
                           "stop_reason": "end_turn", "content": [{"type": "text", "text": text}]}}),
    )
}

/// The measured shape: the boundary, its summary, the files the compaction put back, the model in
/// use, the notice.
fn compaction(tag: Option<&str>, s: u32) -> Vec<String> {
    let mut lines = vec![
        with(
            base("system", s),
            json!({"subtype": "compact_boundary", "isMeta": false, "level": "info",
                   "content": "Conversation compacted",
                   "compactMetadata": {"trigger": "auto", "preTokens": 594718, "postTokens": 8617}}),
        ),
        with(
            base("user", s + 1),
            json!({"isCompactSummary": true,
                   "message": {"role": "user", "content": "This session is being continued…"}}),
        ),
    ];
    for (i, name) in ["nests.md", "burrows.md"].iter().enumerate() {
        lines.push(
            json!({"type": "attachment", "version": "2.1.335", "sessionId": "s-s828",
                   "timestamp": at(s + 2 + i as u32),
                   "attachment": {"type": "file", "filename": format!("/w/{name}"), "displayPath": name,
                                  "content": {"type": "text", "file": {"filePath": format!("/w/{name}"), "content": "one"}}}})
            .to_string(),
        );
    }
    // The model in use, which every measured notice had after the files: it folds to a note.
    lines.push(
        json!({"type": "attachment", "version": "2.1.335", "sessionId": "s-s828", "timestamp": at(s + 3),
               "attachment": {"type": "model", "identity": {"modelId": "claude-opus-5-5", "marketingName": "Opus 5.5"},
                              "text": "model"}})
        .to_string(),
    );
    if let Some(tag) = tag {
        lines.push(with(
            base("system", s + 4),
            json!({"subtype": "informational", "level": "notice", "isMeta": false, "tag": tag,
                   "content": "Compacted while idle, before the prompt cache expired"}),
        ));
    }
    lines
}

/// #s1469: a running session hands the divider out before its summary is written, with the files
/// the compaction put back after it. The summary then fills that divider, and the fold names the
/// divider, not the last block, as what changed; every resume point folds the same.
#[test]
fn a_late_summary_reports_the_divider_it_fills() {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let file = |name: &str, s: u32| {
        with(
            base("attachment", s),
            json!({"attachment": {"type": "compact_file_reference",
                   "filename": format!("/w/{name}"), "displayPath": name}}),
        )
    };
    // A finished turn ahead, so that the divider's place in the session is not its place among the
    // blocks still open.
    let mut lines = vec![prompt("Count the tern nests.", 1), answer("Forty.", 2)];
    lines.extend([prompt("And the petrels?", 3), answer("Nine.", 4)]);
    lines.extend(compaction(None, 10).into_iter().take(1));
    lines.push(file("nests.md", 11));
    lines.push(file("burrows.md", 12));
    let summary = compaction(None, 10).swap_remove(1);

    let mut acc = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in &lines {
        acc.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let before = acc.fold().0;
    let divider = before
        .iter()
        .position(|b| matches!(b, Block::Compaction { .. }))
        .unwrap();
    assert_eq!(divider + 3, before.len(), "two files after it: {before:#?}");
    assert_eq!(acc.committed_len(), 2, "the first turn is durable");

    let floor = acc.advance_at(offset, &summary);
    assert_eq!(
        floor,
        Some(divider),
        "the divider already handed out changed"
    );
    let after = acc.fold().0;
    assert_eq!(after.len(), before.len(), "no loose card: {after:#?}");
    assert!(
        matches!(&after[divider], Block::Compaction { summary, .. } if !summary.is_empty()),
        "{after:#?}"
    );
    lines.push(summary);
    resume_everywhere(&lines, &after);
}

/// #s1469: a divider still waiting for its summary holds nothing back from being made durable,
/// and a summary that arrives after a turn has opened does not reach it: it is appended, and no
/// block already handed out changes.
#[test]
fn a_divider_waiting_for_its_summary_is_made_durable_as_before() {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut lines = vec![prompt("Count the tern nests.", 1), answer("Forty.", 2)];
    lines.extend(compaction(None, 10).into_iter().take(1));
    lines.push(with(
        base("attachment", 11),
        json!({"attachment": {"type": "compact_file_reference",
               "filename": "/w/nests.md", "displayPath": "nests.md"}}),
    ));
    lines.push(prompt("And the skua burrows?", 20));
    lines.push(answer("Twelve.", 21));

    let mut acc = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in &lines {
        acc.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    assert_eq!(
        acc.committed_len(),
        4,
        "the first turn, its divider and the file are durable"
    );
    let floor = acc.advance_at(offset, &compaction(None, 30).swap_remove(1));
    assert_eq!(floor, None, "nothing handed out changed");
    let after = acc.fold().0;
    assert!(
        matches!(&after[2], Block::Compaction { summary, .. } if summary.is_empty()),
        "{after:#?}"
    );
    assert!(
        matches!(after.last(), Some(Block::ToolResult(_))),
        "{after:#?}"
    );
}

fn causes(blocks: &[Block]) -> Vec<Option<CompactCause>> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Compaction { cause, .. } => Some(*cause),
            _ => None,
        })
        .collect()
}

/// Folds `lines` resumed at every point a resume can begin, through the bytes a cache holds,
/// checks each against the cold fold `expected`, and returns each resume's line and committed
/// block count.
fn resume_everywhere(lines: &[String], expected: &[Block]) -> Vec<(usize, usize)> {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut resumed = Vec::new();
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
        // Through the bytes a cache holds, as a restart reads them.
        let saved = serde_json::to_vec(&committed).unwrap();
        let loaded: Vec<Block> = serde_json::from_slice(&saved).unwrap();
        let records: Vec<_> = records
            .iter()
            .map(|r| serde_json::from_slice(&serde_json::to_vec(r).unwrap()).unwrap())
            .collect();
        let aligned = align(&records, committed.len()).unwrap().unwrap_or(aligned);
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
        resumed.push((split, aligned.committed));
    }
    resumed
}

/// A LIVE reader already holds the divider when its notice lands, a poll or more later, so the
/// poll that brings the notice must say the divider changed: `changed_from` at or below it, the
/// prefix it lets the reader keep unchanged. Without that a windowed page keeps the divider it drew
/// without a cause.
#[test]
fn a_live_reader_is_told_the_divider_changed_when_its_notice_lands() {
    let mut lines = vec![prompt("Count the tern nests.", 1), answer("Forty.", 2)];
    lines.extend(compaction(Some("compacted_while_away"), 10));
    let notice = lines.pop().unwrap();
    let dir = std::env::temp_dir().join(format!("cr-s828-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("live.jsonl");
    let mut written = String::new();
    let mut fp = claude_replay_engine::FollowParser::open(&ClaudeAdapter, &path);
    let mut before: Vec<Block> = Vec::new();
    for line in &lines {
        written.push_str(line);
        written.push('\n');
        std::fs::write(&path, written.as_bytes()).unwrap();
        before = fp.poll_delta().unwrap().expect("advanced").0;
    }
    let divider = before
        .iter()
        .position(|b| matches!(b, Block::Compaction { .. }))
        .expect("the reader holds the divider before its notice");
    assert_eq!(causes(&before), [None], "no cause yet: {before:#?}");

    written.push_str(&notice);
    written.push('\n');
    std::fs::write(&path, written.as_bytes()).unwrap();
    let (after, _t, _m, changed_from) = fp.poll_delta().unwrap().expect("the notice advances");
    assert_eq!(
        causes(&after),
        [Some(CompactCause::WhileAway)],
        "{after:#?}"
    );
    assert!(
        changed_from <= divider,
        "a reader keeping [..{changed_from}] would still hold the divider at {divider} with no cause"
    );
    assert_eq!(&before[..changed_from], &after[..changed_from]);

    // The light pull path hears it from the engine's own back-patch signal, as for every other
    // block the fold rewrites in place once a reader holds it.
    let mut light = claude_replay_engine::FollowParser::open(&ClaudeAdapter, &path);
    let mut shown = String::new();
    for line in &lines {
        shown.push_str(line);
        shown.push('\n');
        std::fs::write(&path, shown.as_bytes()).unwrap();
        light.advance_stream().unwrap().expect("advanced");
    }
    std::fs::write(&path, written.as_bytes()).unwrap();
    let (reset, floor) = light
        .advance_stream()
        .unwrap()
        .expect("the notice advances");
    assert!(!reset);
    assert!(
        floor.is_some_and(|f| f <= divider),
        "the notice back-patched the divider at {divider}: {floor:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_compactions_cause_survives_every_resume_point() {
    let adapter: &'static dyn TranscriptAdapter = &ClaudeAdapter;
    let mut lines = vec![prompt("Count the tern nests.", 1), answer("Forty.", 2)];
    lines.extend(compaction(Some("compacted_while_away"), 10));
    lines.push(prompt("And the skua burrows?", 20));
    lines.push(answer("Twelve.", 21));
    // A compaction the context forced: no notice follows it.
    lines.extend(compaction(None, 30));
    lines.push(prompt("And the petrels?", 40));
    lines.push(answer("Nine.", 41));
    lines.extend(compaction(Some("compacted_after_cache_expiry"), 50));
    lines.push(prompt("And the gulls?", 60));
    lines.push(answer("Thirty.", 61));

    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in &lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
    assert_eq!(
        causes(&expected),
        [
            Some(CompactCause::WhileAway),
            None,
            Some(CompactCause::CacheExpired)
        ],
        "each divider with its own notice's cause: {expected:#?}"
    );
    // A cache that holds a divider writes its cause, and one with none writes nothing.
    let saved = serde_json::to_string(&expected).unwrap();
    assert_eq!(saved.matches("\"cause\"").count(), 2, "{saved}");

    let resumed = resume_everywhere(&lines, &expected);
    // The resumes reached past each compaction: a committed prefix that holds a divider is
    // restored from the cache's bytes, cause and all.
    let committed: Vec<usize> = resumed.iter().map(|&(_, c)| c).collect();
    let with_divider = |n: usize| {
        expected[..n]
            .iter()
            .filter(|b| matches!(b, Block::Compaction { .. }))
            .count()
    };
    assert!(
        committed.iter().any(|&c| with_divider(c) == 3),
        "a resume after the third divider committed it: {resumed:?}"
    );
}
