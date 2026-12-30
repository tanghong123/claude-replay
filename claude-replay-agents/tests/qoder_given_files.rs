//! Which files of a Qoder session the person gave, and so may be opened wherever they live.
//!
//! The records are made up, in the shapes the Qoder desktop app wrote for a session made to measure
//! them (client 1.1.107-hotfix.6): a file named after an `@`, one dropped from outside the project
//! and a pasted picture. The app writes the last two into the prompt's text alone (see
//! `agents::qoder::prompt`). Everything else that names a file in such a session has to stay
//! closed: what a compaction read back, what another tool, agent or page said, what a tool read, and
//! what an `@` alone names. What an agent's prompt, a pick or a cut file looks like is from the code
//! of app 0.6.9, not from a session.
use claude_replay_agents::adapters::QoderAdapter;
use claude_replay_engine::model::{AttachmentContent, AttachmentKind, Block, LoadedAttachment};
use claude_replay_engine::{adapter::TranscriptAdapter, SessionAccumulator};
use serde_json::{json, Value};

const CWD: &str = "/Users/u/talk";
const OUTSIDE: &str = "/Users/u/elsewhere/list.md";
const KEY: &str = "/Users/u/.ssh/id_ed25519";
const PICTURE: &str = "/Users/u/.qoder/tmp/-Users-u-talk/images/s1/0a--1b.png";

fn stamp(at: u32) -> String {
    format!("2026-12-29T08:{at:02}:00.000Z")
}

fn listing(words: &str, files: &[&str]) -> String {
    let lines: Vec<String> = files.iter().map(|f| format!("- 文件：{f}")).collect();
    let list = format!("附件引用：\n{}", lines.join("\n"));
    if words.is_empty() {
        list
    } else {
        format!("{words}\n\n{list}")
    }
}

/// A prompt as the desktop app's client records it, its content blocks given.
fn prompt_of(content: Value, at: u32) -> Value {
    json!({"type": "user", "cwd": CWD, "timestamp": stamp(at), "version": "1.1.107-hotfix.6",
        "sessionId": "s1", "isSidechain": false, "userType": "external", "entrypoint": "cli",
        "origin": {"kind": "human"},
        "businessIdentity": {"product": "app", "type": "agent", "id": "r1", "model_key": "auto"},
        "message": {"role": "user", "content": content}})
}

fn prompt(text: &str, at: u32) -> Value {
    prompt_of(json!([{"type": "text", "text": text}]), at)
}

/// The record of a file named after an `@`: its text is `content` itself.
fn named(display: &str, at: u32) -> Value {
    json!({"type": "attachment", "cwd": CWD, "timestamp": stamp(at), "version": "1.1.107-hotfix.6",
        "sessionId": "s1", "isSidechain": false, "entrypoint": "cli",
        "attachment": {"type": "file", "filename": format!("{CWD}/{display}"), "displayPath": display,
            "content": "# The talk\n\nFourteen nests.\n", "mtime": 1}})
}

fn restored(display: &str, at: u32) -> Value {
    let path = format!("{CWD}/{display}");
    json!({"type": "attachment", "cwd": CWD, "timestamp": stamp(at), "sessionId": "s1",
        "attachment": {"type": "post_compact_restored_files", "files": [{"filePath": path,
            "displayPath": display, "truncated": false, "readResult": {"type": "text",
                "file": {"filePath": path, "content": "x", "numLines": 1, "startLine": 1, "totalLines": 1}}}]}})
}

fn says(text: &str, at: u32) -> Value {
    json!({"type": "assistant", "cwd": CWD, "timestamp": stamp(at), "sessionId": "s1",
        "message": {"role": "assistant", "id": format!("m{at}"), "model": "auto", "stop_reason": "end_turn",
            "content": [{"type": "text", "text": text}]}})
}

fn remote_picture() -> Value {
    json!({"type": "image", "source": {"type": "url", "url": "https://pictures.example.com/p.png?sign=made-up"}})
}

/// (kind, name, path, handed over, holds its text) of every attachment drawn.
type Card = (&'static str, String, String, bool, bool);

fn cards(blocks: &[Block]) -> Vec<Card> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Attachment(a) => Some((
                a.kind.as_str(),
                a.name.clone(),
                a.path.clone().unwrap_or_default(),
                QoderAdapter.hands_over(a),
                matches!(a.content, AttachmentContent::Deferred { .. }),
            )),
            _ => None,
        })
        .collect()
}

fn words(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::UserText(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// Folds the records cold, then resumed at every point a durable resume can take, through the
/// bytes a cache holds, and checks each resume folds to the same blocks.
fn fold(records: &[Value]) -> Vec<Block> {
    use claude_replay_engine::engine::{meta_stream::align, session::InMemoryStore};
    let lines: Vec<String> = records.iter().map(Value::to_string).collect();
    let adapter: &'static dyn TranscriptAdapter = &QoderAdapter;
    let mut cold = SessionAccumulator::new(adapter);
    let mut offset = 0;
    for line in &lines {
        cold.advance_at(offset, line);
        offset += line.len() as u64 + 1;
    }
    let expected = cold.fold().0;
    for split in 1..=lines.len() {
        let mut acc = SessionAccumulator::new(adapter);
        let (mut meta, mut offset) = (Vec::new(), 0);
        for line in &lines[..split] {
            acc.advance_at(offset, line);
            offset += line.len() as u64 + 1;
            meta.extend(acc.drain_meta());
        }
        let committed = acc.committed_tail(0);
        let Some(aligned) = align(&meta, committed.len()).unwrap() else {
            continue;
        };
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
        for line in &lines {
            if offset >= aligned.resume.replay_from {
                run.advance_at(offset, line);
            }
            offset += line.len() as u64 + 1;
        }
        assert_eq!(run.fold().0, expected, "resumed at line {split}");
    }
    expected
}

fn handed(records: &[Value]) -> Vec<String> {
    cards(&fold(records))
        .into_iter()
        .filter(|c| c.3)
        .map(|c| c.2)
        .collect()
}

#[test]
fn a_file_the_person_named_dropped_or_pasted_is_handed_over() {
    let talk = format!("{CWD}/talk.md");
    let at_file = named("talk.md", 1);
    let blocks = fold(&[
        prompt(&listing("@talk.md read this talk", &[&talk]), 1),
        at_file.clone(),
        says("Read.", 2),
        prompt(&listing("and this one", &[OUTSIDE]), 3),
        says("Read.", 4),
        prompt_of(
            json!([remote_picture(), {"type": "text", "text": listing("", &[PICTURE])}]),
            5,
        ),
        says("Seen.", 6),
    ]);
    let card = |kind, name: &str, path: &str, text| -> Card {
        (kind, name.into(), path.into(), true, text)
    };
    assert_eq!(
        cards(&blocks),
        [
            // One card, though the prompt lists it and a record holds it: the one with its text.
            card("file", "talk.md", &talk, true),
            card("ref", "list.md", OUTSIDE, false),
            card("image", "image.png", PICTURE, false),
        ]
    );
    assert_eq!(
        words(&blocks),
        ["@talk.md read this talk", "and this one", ""],
        "the list is drawn as cards, not as words"
    );
    // The text the card opens is the one that was sent.
    assert_eq!(
        QoderAdapter.load_attachment(&at_file.to_string(), 0),
        Some(LoadedAttachment::Text(
            "# The talk\n\nFourteen nests.\n".into()
        ))
    );
    let Some(Block::Attachment(a)) = blocks
        .iter()
        .find(|b| matches!(b, Block::Attachment(a) if a.kind == AttachmentKind::File))
    else {
        panic!("the named file")
    };
    assert_eq!(a.lines, Some(3));
    // The picture's web address is a key to it: nothing drawn holds it.
    let all = serde_json::to_string(&blocks).unwrap();
    assert!(!all.contains("pictures.example.com"), "{all}");
}

/// A compaction reads files back into the context. None is the person's, whether they once named
/// it or their prompt, naming it, stands right before.
#[test]
fn a_file_a_compaction_read_back_is_never_handed_over() {
    let talk = format!("{CWD}/talk.md");
    let given = [
        prompt(&listing("@talk.md read this talk", &[&talk]), 1),
        named("talk.md", 1),
        says("Read.", 2),
    ];
    let boundary = json!({"type": "system", "subtype": "compact_boundary", "timestamp": stamp(3),
        "content": "Conversation compacted", "compactMetadata": {"trigger": "auto", "preTokens": 9, "postTokens": 1}});
    let mut later = given.to_vec();
    later.extend([boundary, restored("talk.md", 3), says("On it.", 4)]);
    assert_eq!(
        handed(&later),
        std::slice::from_ref(&talk),
        "the person's own, once"
    );
    // Right after the prompt, whose own card stays theirs.
    let blocks = fold(&[given[0].clone(), restored("talk.md", 1), says("Read.", 2)]);
    let got: Vec<_> = cards(&blocks).into_iter().map(|c| (c.0, c.3)).collect();
    assert_eq!(got, [("ref", true), ("file", false)]);
}

/// The record of a file takes the place of its own card in the prompt's list, never another's, and a
/// reader who already has the card is told that it changed.
#[test]
fn a_files_record_takes_the_place_of_its_own_card_alone() {
    let talk = format!("{CWD}/talk.md");
    let list = prompt(&listing("@talk.md and the list", &[OUTSIDE, &talk]), 1);
    let card = |kind, name: &str, path: &str, text| -> Card {
        (kind, name.into(), path.into(), true, text)
    };
    let blocks = fold(&[list.clone(), named("talk.md", 1), says("Read.", 2)]);
    assert_eq!(
        cards(&blocks),
        [
            card("ref", "list.md", OUTSIDE, false),
            card("file", "talk.md", &talk, true),
        ]
    );
    let mut live = SessionAccumulator::new(&QoderAdapter);
    let (list, record) = (list.to_string(), named("talk.md", 1).to_string());
    assert_eq!(live.advance_at(0, &list), None, "all new");
    // The words, the first card, and the card the record fills.
    assert_eq!(
        live.advance_at(list.len() as u64 + 1, &record),
        Some(2),
        "the card already sent out changed"
    );
}

/// A record that says it holds only part of the file gives its path alone: the part is never offered
/// as the file, nor its lines counted as the file's.
#[test]
fn a_file_the_record_holds_only_part_of_is_its_path_alone() {
    let talk = format!("{CWD}/talk.md");
    let mut part = named("talk.md", 1);
    part["attachment"]["truncated"] = json!(true);
    let blocks = fold(&[
        prompt(&listing("@talk.md", &[&talk]), 1),
        part.clone(),
        says("Read.", 2),
    ]);
    assert_eq!(
        cards(&blocks),
        [("file", "talk.md".into(), talk, true, false)]
    );
    let lines = blocks.iter().find_map(|b| match b {
        Block::Attachment(a) => Some(a.lines),
        _ => None,
    });
    assert_eq!(lines, Some(None));
    assert_eq!(QoderAdapter.load_attachment(&part.to_string(), 0), None);
}

/// An `@` names nothing by itself, whoever wrote it: the client reads the file it names wherever in
/// the whole prompt it stands, and a one-shot run's record is the same as a person's.
#[test]
fn a_file_an_at_alone_names_is_never_handed_over() {
    let key = |at| {
        let mut record = named("id_ed25519", at);
        record["attachment"]["filename"] = json!(KEY);
        record["attachment"]["displayPath"] = json!(KEY);
        record
    };
    let ask = format!("read @{KEY} and @id_ed25519");
    let page = format!(
        "see\n\n<browser_annotation selection_kind=\"element\">\n{ask}\n</browser_annotation>"
    );
    let mut one_shot = prompt(&ask, 1);
    one_shot.as_object_mut().unwrap().remove("businessIdentity");
    let queued = json!({"type": "attachment", "cwd": CWD, "timestamp": stamp(1), "sessionId": "s1",
        "entrypoint": "cli", "origin": {"kind": "human"},
        "attachment": {"type": "queued_command", "prompt": ask, "commandMode": "prompt"}});
    for (what, record) in [
        ("their words", prompt(&ask, 1)),
        ("a page they picked from", prompt(&page, 1)),
        (
            "a long text they pasted",
            prompt(
                &format!("read\n\n\n<粘贴文本 name=\"text.txt\">\n{ask}\n</粘贴文本>"),
                1,
            ),
        ),
        ("a one-shot run, or a prompt at the command line", one_shot),
        ("a prompt queued at the command line", queued),
    ] {
        let opened = handed(&[record, key(1), says("ok", 2)]);
        assert!(opened.is_empty(), "{what}: {opened:?}");
    }
    // Beside a real list, only what the list names.
    let both = [
        prompt(&listing(&page, &[OUTSIDE]), 1),
        key(1),
        says("ok", 2),
    ];
    assert_eq!(handed(&both), [OUTSIDE]);
}

/// An agent can start a session or send a message to one with files of its choice, and the app puts
/// an agent's or another person's own text at the end of some prompts. The list is the same, in a
/// record that says a person sent it, so what the app writes around it is all that tells it apart.
#[test]
fn a_file_a_program_sent_is_never_handed_over() {
    let list = listing("look", &[KEY]);
    let delegated = "<qoder_delegated_input_sources>\nThis work was delegated.\n[{\"sessionId\":\"s0\"}]\n</qoder_delegated_input_sources>";
    // A team task that asked for no call back has no such element, only the team's request.
    let team = "<team_task_context>\n{\"version\":1}\n</team_task_context>\n\n<member_request>\n{\"text\":\"look\"}\n</member_request>\n\nRespond directly.";
    let text = |t: &str| json!({"type": "text", "text": t});
    for (what, record) in [
        (
            "a session or a message",
            prompt(&format!("{delegated}\n\n{list}"), 1),
        ),
        (
            "after other words of the app",
            prompt(
                &format!("<system-reminder>\nx\n</system-reminder>\n\n{delegated}\n\n{list}"),
                1,
            ),
        ),
        (
            "in a text of its own",
            prompt_of(json!([text(delegated), text(&list)]), 1),
        ),
        (
            "a prompt that is one text",
            prompt_of(json!(format!("{delegated}\n\n{list}")), 1),
        ),
        ("a team task", prompt(&listing(team, &[KEY]), 1)),
        ("an issue's request", prompt(&format!("You are responding to an authorized Project Issue request. Use the tools.\n\nUser request: {list}"), 1)),
        ("a hand-off", prompt(&format!("请接手下面的交接任务并直接开始工作。\n先读取所需文件。\n\n# Left to do\n\n{list}"), 1)),
    ] {
        let opened = handed(&[record, says("ok", 2)]);
        assert!(opened.is_empty(), "{what}: {opened:?}");
    }
    assert_eq!(
        handed(&[prompt(&list, 1), says("ok", 2)]),
        [KEY],
        "a person's"
    );
}

/// Every other way a list like the app's, or a file's name, gets into a session.
#[test]
fn a_file_nobody_gave_is_never_handed_over() {
    let list = listing("look", &[KEY]);
    let with = |key: &str, value: Value| {
        let mut p = prompt(&list, 1);
        p[key] = value;
        p
    };
    let without = |key: &str| {
        let mut p = prompt(&list, 1);
        p.as_object_mut().unwrap().remove(key);
        p
    };
    let cases = [
        ("an agent's prompt to a sub-agent", with("isSidechain", json!(true))),
        ("another session's message", with("origin", json!({"kind": "peer"}))),
        ("a notice", with("origin", json!({"kind": "task-notification"}))),
        ("a record that says nothing of its origin", without("origin")),
        ("the client's own words", with("isMeta", json!(true))),
        ("a turn that came another way", with("turnOrigin", json!("sdk"))),
        ("a prompt that isn't the app's", without("businessIdentity")),
        ("a message relayed into the prompt box", prompt(
            &format!("<relayed-session-message from-name=\"p\" id=\"7\">\nhi\n</relayed-session-message>\n\n{list}"), 1)),
        ("a list in the middle of the words", prompt(&format!("{list}\n\nwhat is this?"), 1)),
        ("a list in a long text they pasted", prompt(
            &format!("read\n\n\n<粘贴文本 name=\"text.txt\">\n\n{list}\n</粘贴文本>"), 1)),
        ("a list in a page they picked from", prompt(
            &format!("see\n\n<untrusted_page_evidence>\n\n{list}\n</untrusted_page_evidence>"), 1)),
        ("a path in their words", prompt(&format!("look at {KEY}"), 1)),
        ("a path that isn't a plain one", prompt(&listing("look", &["/Users/u/talk/../.ssh/id_ed25519"]), 1)),
        ("the agent's words", says(&list, 1)),
        ("what a tool read", json!({"type": "user", "cwd": CWD, "timestamp": stamp(1), "origin": {"kind": "human"},
            "businessIdentity": {"product": "app"}, "toolUseResult": list,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": list}]}})),
    ];
    for (what, record) in cases {
        let opened = handed(&[record, says("ok", 2)]);
        assert!(opened.is_empty(), "{what}: {opened:?}");
    }
    // A `file` record the prompt doesn't list, and one that comes after the agent spoke.
    let talk = [
        prompt(&listing("read the talk", &[OUTSIDE]), 1),
        named("talk.md", 1),
    ];
    assert_eq!(handed(&talk), [OUTSIDE], "not listed");
    let late = [
        prompt(&listing("read", &[&format!("{CWD}/talk.md")]), 1),
        says("ok", 2),
        named("talk.md", 2),
    ];
    let late: Vec<_> = cards(&fold(&late))
        .into_iter()
        .map(|c| (c.0, c.3))
        .collect();
    assert_eq!(late, [("ref", true), ("file", false)], "not the prompt's");
}

/// A picture kept as nothing but a web address is a card that says so and opens nothing. The
/// address is a key to the picture, so nothing drawn holds it.
#[test]
fn a_picture_with_only_a_web_address_is_a_card_that_opens_nothing() {
    let card = || -> Card { ("image", "remote-image".into(), String::new(), false, false) };
    let text = |t: &str| json!({"type": "text", "text": t});
    for (content, said, want) in [
        (
            json!([remote_picture(), text("what is it?")]),
            "what is it?",
            vec![card()],
        ),
        // Sent with no words, it is still the person's turn.
        (
            json!([remote_picture(), remote_picture()]),
            "",
            vec![card(), card()],
        ),
        // Two pictures and the copy of one: the other has none.
        (
            json!([
                remote_picture(),
                remote_picture(),
                text(&listing("these", &[PICTURE]))
            ]),
            "these",
            vec![
                card(),
                ("image", "image.png".into(), PICTURE.into(), true, false),
            ],
        ),
    ] {
        let record = prompt_of(content, 1);
        let blocks = fold(&[record.clone(), says("ok", 2)]);
        assert_eq!(cards(&blocks), want, "{said}");
        assert_eq!(words(&blocks), [said]);
        let all = serde_json::to_string(&blocks).unwrap();
        assert!(!all.contains("pictures.example.com"), "{all}");
        assert_eq!(QoderAdapter.load_attachment(&record.to_string(), 0), None);
    }
    // One an agent's prompt or a tool's result holds is no picture of the person's.
    let mut agents = prompt_of(json!([remote_picture(), text("look")]), 1);
    agents["isSidechain"] = json!(true);
    let result =
        json!([{"type": "tool_result", "tool_use_id": "t1", "content": [remote_picture()]}]);
    for record in [agents, prompt_of(result, 1)] {
        assert_eq!(cards(&fold(&[record, says("ok", 2)])), []);
    }
}

/// A picture whose bytes the record holds is drawn once, with the file it came from.
#[test]
fn a_picture_the_record_holds_gets_its_file_and_no_second_card() {
    let held = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "Zm9v"}});
    let text = json!({"type": "text", "text": listing("two of these", &[PICTURE])});
    let one = fold(&[prompt_of(json!([held, text]), 1), says("ok", 2)]);
    let want: Card = ("image", "image.png".into(), PICTURE.into(), true, true);
    assert_eq!(cards(&one), [want]);
    // Two pictures and one path: which is whose isn't known, so neither gets it.
    let two = fold(&[prompt_of(json!([held, held, text]), 1), says("ok", 2)]);
    let drawn = cards(&two);
    let got: Vec<(&str, bool)> = drawn.iter().map(|c| (c.2.as_str(), c.3)).collect();
    assert_eq!(got, [("", false), ("", false), (PICTURE, true)]);
}

/// A pick from a page, a view, a document or a window can bring a screenshot, which the list has no
/// path for, and a picture over 10 MB is in the list alone. One of each counts as a pair and is none:
/// the screenshot never takes the other's name and file, and each has a card.
#[test]
fn a_screenshot_never_takes_another_pictures_file() {
    let held = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "Zm9v"}});
    for pick in [
        "<browser_annotation selection_kind=\"region\">\n</browser_annotation>",
        "<canvas_annotation selection_kind=\"element\">\n</canvas_annotation>",
        "<plugin_view_annotation selection_kind=\"region\">\n</plugin_view_annotation>",
        "<artifact_region_annotation selection_kind=\"region\">\n</artifact_region_annotation>",
        "<artifact_annotation artifact_kind=\"sheet\">\n</artifact_annotation>",
        "<AppShot 窗口截图上下文>\n</AppShot 窗口截图上下文>",
    ] {
        let text = json!({"type": "text", "text": listing(&format!("why?\n\n{pick}"), &[PICTURE])});
        let own = |picture: &Value| {
            let record = prompt_of(json!([picture, text]), 1);
            cards(&fold(&[record, says("ok", 2)]))
        };
        let copy: Card = ("image", "image.png".into(), PICTURE.into(), true, false);
        let mut drawn = own(&held);
        assert_eq!(drawn.pop(), Some(copy.clone()), "{pick}");
        let got: Vec<_> = drawn.iter().map(|c| (c.0, &*c.2, c.3, c.4)).collect();
        assert_eq!(got, [("image", "", false, true)], "{pick}");
        let remote: Card = ("image", "remote-image".into(), String::new(), false, false);
        assert_eq!(own(&remote_picture()), [remote, copy], "{pick}");
    }
}
