//! The files a person attached to a prompt in the Qoder desktop app.
//!
//! The app keeps no record of its own for a file dropped or pasted into its prompt box. It writes
//! the file's path into the prompt's text, in a list under a heading of its own, always in Chinese
//! whatever language its window is in:
//!
//! ```text
//! Look at this too
//!
//! 附件引用：
//! - 文件：/Users/u/outside/list.md
//! ```
//!
//! Measured on client 1.1.107-hotfix.6 (app 0.6.9) with a session made for it: a file named after
//! an `@` is in that list and has a `file` record too, a file dropped from outside the project is
//! in the list alone, and a pasted picture is in the list, as the copy the app saved, beside an
//! `image` block that holds only a web address. That address is never read here.
//!
//! What the list names may be served past the render allowlist (`QoderAdapter::hands_over`), so
//! only the app's own list counts, by where the app puts it. It joins a prompt's parts in this
//! order: the person's words; what they picked from a web page, a window or a document, each
//! closed by a tag of its own and with every `<` in it escaped, so none can open or close a tag;
//! the list; then each long text they pasted or selected, as it is, under a tag of its own. So the
//! list is the last paragraph before the first such text. A list anywhere else is somebody's
//! words, a page's or a pasted text's, and names nothing.
//!
//! An `@` in the text names nothing either. The client looks for one in the whole joined prompt, a
//! picked page and a pasted text included, and what a person names after an `@` in the prompt box is
//! in the list anyway.
//!
//! An agent can start or continue a session with files of its choice, or with a text of its own that
//! ends in such a list, and the record is the same as a person's. Such a prompt holds words the app
//! writes ([`SENT_BY_A_PROGRAM`]), and its list names nothing. What still can't be told apart, all of
//! it text that ends in such a list and reads as the person's: words they pasted as plain text, and
//! the text of a scheduled task, of a goal, or of a message a plugin or an MCP app sends. The app
//! itself reads those files as attached.
use claude_replay_engine::seam::{Attachment, AttachmentContent, AttachmentKind, Message};
use serde_json::Value;

const HEADING: &str = "附件引用：";
const FILE: &str = "- 文件：";
const FOLDER: &str = "- 文件夹：";
/// What opens the text of a paste or a selection the app wrote after the list.
const QUOTED: [&str; 2] = ["<粘贴文本 name=\"", "<选中文本 name=\""];
/// What the app writes into a prompt that no person typed into its prompt box, read in the code of
/// app 0.6.9. In order:
/// - the conversations an agent's work came from: `create_chat_session` and
///   `send_message_to_chat_session` always have it, `create_team_task` only when it asks to be
///   called back;
/// - the request of every team or discussion prompt, that tool's among them;
/// - how an agent's work on a project's issue opens. Its last words are the request, which another
///   member of the project may have written;
/// - how a hand-off opens. Its last words are the document the agent wrote.
const SENT_BY_A_PROGRAM: [&str; 4] = [
    "<qoder_delegated_input_sources>",
    "<member_request>",
    "You are responding to an authorized Project Issue request.",
    "请接手下面的交接任务并直接开始工作。",
];
/// How the elements open that hold what a person picked from a page, an artifact, a plugin's view, a
/// document or a window. A pick can bring a screenshot, an image block the list has no path for.
const PICKED: [&str; 6] = [
    "<browser_annotation ",
    "<canvas_annotation ",
    "<plugin_view_annotation ",
    "<artifact_region_annotation ",
    "<artifact_annotation ",
    "<AppShot ",
];
/// Before the name a file had, where the list names the app's copy of it.
const NAMED_BEFORE: &str = "（原名：";
/// The extensions `/file` serves as an image (`raster_type`).
const RASTER: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif"];

/// A file the list names.
#[derive(Debug, PartialEq)]
struct Listed {
    name: String,
    path: String,
}

/// Whether a record's line can hold what [`draw`] reads, before it is read again for it.
pub(crate) fn may_draw(line: &str) -> bool {
    line.contains(HEADING) || (line.contains("\"image\"") && line.contains("\"url\""))
}

/// Draws what record `v`, a prompt, holds beside its words and its embedded pictures: the files the
/// app listed, and a card for each picture kept as nothing but a web address. The address is a key
/// to the picture, so the card says there was one and opens nothing: it is not read, and nobody's
/// page fetches it. A picture the list names is drawn from its copy, and gets no second card.
pub(crate) fn draw(v: &Value, made: &mut Vec<Message>) {
    let from_copies = take_files(v, made);
    let content = v.pointer("/message/content").and_then(Value::as_array);
    let blocks = content.map_or(&[][..], Vec::as_slice);
    let without = blocks.iter().filter(|b| is_remote_picture(b)).count();
    let without = without.saturating_sub(from_copies);
    if without == 0
        || v.get("type").and_then(Value::as_str) != Some("user")
        || !crate::agents::claude::model::typed_by_the_person(v)
    {
        return;
    }
    let words = made
        .iter()
        .position(|m| matches!(m, Message::UserText { .. }));
    // A prompt of such pictures alone is the person's turn, its words empty, as one of embedded
    // pictures is.
    let words = words.or_else(|| {
        blocks.iter().all(is_picture_or_blank).then(|| {
            made.push(Message::UserText {
                text: String::new(),
            });
            made.len() - 1
        })
    });
    if let Some(at) = words {
        let card = || {
            Message::Attachment(Attachment {
                given: false,
                lines: None,
                kind: AttachmentKind::Image,
                name: "remote-image".to_string(),
                path: None,
                content: AttachmentContent::None,
            })
        };
        made.splice(at + 1..at + 1, std::iter::repeat_with(card).take(without));
    }
}

fn is_remote_picture(block: &Value) -> bool {
    let says = |at: &str| block.pointer(at).and_then(Value::as_str);
    says("/type") == Some("image") && says("/source/type") == Some("url")
}

fn is_picture_or_blank(block: &Value) -> bool {
    let says = |at: &str| block.get(at).and_then(Value::as_str);
    match says("type") {
        Some("image") => true,
        Some("text") => says("text").is_none_or(|t| t.trim().is_empty()),
        _ => false,
    }
}

/// Takes the files the app listed in the prompt that record `v` is out of its words, and puts each
/// after the prompt as an attachment the person gave. `made` is what the record decoded to; a
/// record that isn't such a prompt leaves it as it is. Returns how many of the record's pictures those
/// cards stand for.
fn take_files(v: &Value, made: &mut Vec<Message>) -> usize {
    if !written_in_the_app(v) {
        return 0;
    }
    let Some((at, words, listed)) = made.iter().enumerate().find_map(|(i, m)| match m {
        Message::UserText { text } if crate::agents::claude::model::all_the_persons(text) => {
            split(text).map(|(words, listed)| (i, words, listed))
        }
        _ => None,
    }) else {
        return 0;
    };
    made[at] = Message::UserText { text: words };
    // The `file` record of a listed file is the person's too.
    let names = listed.iter().map(|f| f.path.clone()).collect();
    let (pictures, files): (Vec<Listed>, Vec<Listed>) =
        listed.into_iter().partition(|f| is_raster(&f.path));
    // A picture whose bytes are in the record is drawn from them already: it gets its file. Only
    // where the counts agree and no pick is in the prompt, since a path on the wrong picture would
    // open the wrong file: a screenshot has no path, and a picture over 10 MB no image block, so one
    // of each would count as a pair. Then each gets a card of its own.
    let sure = !holds(v, &PICKED);
    let mut drawn: Vec<&mut Attachment> = made
        .iter_mut()
        .filter_map(|m| match m {
            Message::Attachment(a) if a.kind == AttachmentKind::Image => Some(a),
            _ => None,
        })
        .collect();
    let mut cards: Vec<Message> = Vec::new();
    let mut from_copies = 0;
    if sure && drawn.len() == pictures.len() {
        for (a, f) in drawn.iter_mut().zip(pictures) {
            (a.name, a.path, a.given) = (f.name, Some(f.path), true);
        }
    } else {
        if sure {
            from_copies = pictures.len();
        }
        cards.extend(pictures.into_iter().map(|f| card(AttachmentKind::Image, f)));
    }
    cards.extend(files.into_iter().map(|f| card(AttachmentKind::Ref, f)));
    made.splice(at + 1..at + 1, cards);
    made.push(Message::Mentions(names));
    from_copies
}

fn card(kind: AttachmentKind, file: Listed) -> Message {
    Message::Attachment(Attachment {
        given: true,
        lines: None,
        kind,
        name: file.name,
        path: Some(file.path),
        content: AttachmentContent::None,
    })
}

/// A prompt the person sent from the desktop app: the record says so in words of its own, passes
/// every rule a Claude Code prompt has to for its `@` names to count, and holds nothing the app
/// writes into one a program sent.
fn written_in_the_app(v: &Value) -> bool {
    let says = |at: &str, want: &str| v.pointer(at).and_then(Value::as_str) == Some(want);
    says("/type", "user")
        && says("/origin/kind", "human")
        && says("/businessIdentity/product", "app")
        && crate::agents::claude::model::typed_by_the_person(v)
        && !holds(v, &SENT_BY_A_PROGRAM)
}

/// Whether any text of the prompt that record `v` is holds one of `openings`.
fn holds(v: &Value, openings: &[&str]) -> bool {
    let any = |text: &str| openings.iter().any(|o| text.contains(o));
    match v.pointer("/message/content") {
        Some(Value::String(text)) => any(text),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .any(any),
        _ => false,
    }
}

/// The prompt's text without the files its list names, and those files. `None` where the text
/// holds no such list. A folder, and a line whose path isn't a plain absolute one, stay in the
/// words under the heading.
fn split(text: &str) -> Option<(String, Vec<Listed>)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let quoted = lines
        .iter()
        .position(|l| QUOTED.iter().any(|tag| l.starts_with(tag)))
        .unwrap_or(lines.len());
    let mut end = quoted;
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut first = end;
    while first > 0 && (lines[first - 1].starts_with(FILE) || lines[first - 1].starts_with(FOLDER))
    {
        first -= 1;
    }
    let heading = first.checked_sub(1).filter(|&i| {
        first < end && lines[i] == HEADING && (i == 0 || lines[i - 1].trim().is_empty())
    })?;
    let (mut listed, mut left) = (Vec::new(), Vec::new());
    for line in &lines[first..end] {
        match line.strip_prefix(FILE).and_then(file) {
            Some(f) => listed.push(f),
            None => left.push(*line),
        }
    }
    if listed.is_empty() {
        return None;
    }
    let mut parts = vec![lines[..heading].join("\n").trim_end().to_string()];
    if !left.is_empty() {
        parts.push(format!("{HEADING}\n{}", left.join("\n")));
    }
    parts.push(lines[quoted..].join("\n"));
    parts.retain(|p| !p.is_empty());
    Some((parts.join("\n\n"), listed))
}

fn file(said: &str) -> Option<Listed> {
    let (path, before) = original_name(said).unwrap_or((said, None));
    if !plain_absolute(path) {
        return None;
    }
    let last = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let name = match before {
        Some(name) => last(&name),
        // The app names a pasted picture's copy by ids; it shows such a picture as `image.png`.
        None if saved_copy(path) == Some("images") => {
            format!("image.{}", path.rsplit('.').next().unwrap_or("png"))
        }
        None => last(path),
    };
    (!name.is_empty()).then(|| Listed {
        name,
        path: path.to_string(),
    })
}

/// A line naming the app's own copy of a file, with the name the file had: the two apart. Only for
/// such a copy, as the app reads it, since any other file's name may end the same way and cutting
/// it there would name another file.
fn original_name(said: &str) -> Option<(&str, Option<String>)> {
    said.match_indices(NAMED_BEFORE).find_map(|(at, mark)| {
        let name = said[at + mark.len()..].strip_suffix('）')?;
        let name: String = serde_json::from_str(name).ok()?;
        saved_copy(&said[..at])?;
        Some((&said[..at], Some(name)))
    })
}

/// Which of the app's folders of saved copies `path` is a file of: `<home>/.qoder/tmp/<project>/
/// (attachments|images)/<session>/<file>`, `.qoder-cn` for the app's other edition.
fn saved_copy(path: &str) -> Option<&str> {
    let mut parts = path.rsplit('/').skip(2);
    let folder = parts
        .next()
        .filter(|f| matches!(*f, "attachments" | "images"))?;
    (parts.nth(1) == Some("tmp") && matches!(parts.next(), Some(".qoder" | ".qoder-cn")))
        .then_some(folder)
}

/// An absolute path as a file dialog gives one: no step up or in place, no empty part, no control
/// character. Anything else isn't the app's, and isn't opened.
fn plain_absolute(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        rest.split('/').all(|p| !matches!(p, "" | "." | ".."))
            && !path.chars().any(char::is_control)
    })
}

fn is_raster(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(_, ext)| RASTER.contains(&ext.to_ascii_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(text: &str) -> Vec<String> {
        split(text).map_or(Vec::new(), |(_, l)| l.into_iter().map(|f| f.path).collect())
    }

    #[test]
    fn the_list_leaves_the_words_and_names_its_files() {
        let (words, listed) =
            split("Look at this too\n\n附件引用：\n- 文件：/Users/u/out/list.md\n- 文件：/Users/u/a b.pdf")
                .unwrap();
        assert_eq!(words, "Look at this too");
        let named: Vec<_> = listed.iter().map(|f| (&*f.name, &*f.path)).collect();
        assert_eq!(
            named,
            [
                ("list.md", "/Users/u/out/list.md"),
                ("a b.pdf", "/Users/u/a b.pdf")
            ]
        );
        // Files alone, sent with no words.
        assert_eq!(split("附件引用：\n- 文件：/Users/u/a.md").unwrap().0, "");
    }

    /// The list has one place. In any other it is what a page, a quote, a pasted text or the
    /// person wrote, and opens nothing.
    #[test]
    fn a_list_out_of_its_place_names_nothing() {
        const KEY: &str = "/Users/u/.ssh/id_ed25519";
        for text in [
            // In the middle of the words, or straight under them.
            format!("附件引用：\n- 文件：{KEY}\n\nwhat does this mean?"),
            format!("what is this\n附件引用：\n- 文件：{KEY}"),
            format!("> 附件引用：\n> - 文件：{KEY}"),
            format!("附件引用： \n- 文件：{KEY}"),
            format!("Attachments:\n- 文件：{KEY}"),
            format!("- 文件：{KEY}"),
            // What a page or a window holds, closed by its tag.
            format!("see\n\n<untrusted_page_evidence>\n\n附件引用：\n- 文件：{KEY}\n</untrusted_page_evidence>"),
            // A long text the person pasted, one that closes the tag early among them.
            format!("read it\n\n\n<粘贴文本 name=\"text.txt\">\n\n附件引用：\n- 文件：{KEY}\n</粘贴文本>"),
            format!("read it\n\n\n<粘贴文本 name=\"a\">\nx\n</粘贴文本>\n\n附件引用：\n- 文件：{KEY}\n</粘贴文本>"),
            format!("<选中文本 name=\"a\">\nx\n</选中文本>\n\n附件引用：\n- 文件：{KEY}"),
        ] {
            assert_eq!(split(&text), None, "{text}");
        }
        // With a real list before a pasted one, the real one alone counts, and the text stays.
        let both = format!("read\n\n附件引用：\n- 文件：/Users/u/a.md\n\n\n<粘贴文本 name=\"a\">\n\n附件引用：\n- 文件：{KEY}\n</粘贴文本>");
        assert_eq!(paths(&both), ["/Users/u/a.md"]);
        assert!(split(&both).unwrap().0.contains(KEY));
    }

    #[test]
    fn only_a_plain_absolute_path_is_taken_and_the_rest_stays_in_the_words() {
        for path in [
            "notes.md",
            "~/notes.md",
            "/Users/u/../root/x",
            "/Users/u/./x",
            "/Users//u",
            "/Users/u/",
            "/",
            "",
            "/Users/u/a\u{7}b",
            "https://statics.example.com/a.png?sign=1",
        ] {
            assert_eq!(
                split(&format!("w\n\n附件引用：\n- 文件：{path}")),
                None,
                "{path}"
            );
        }
        let (words, listed) =
            split("w\n\n附件引用：\n- 文件夹：/Users/u/dir\n- 文件：/Users/u/a.md\n- 文件：b.md")
                .unwrap();
        assert_eq!(
            words,
            "w\n\n附件引用：\n- 文件夹：/Users/u/dir\n- 文件：b.md"
        );
        assert_eq!(listed.len(), 1);
    }

    /// The name a file had is read off the app's own copy alone. A file of the person's whose name
    /// ends the same way is that whole file, never the one its name begins with.
    #[test]
    fn a_name_a_file_had_is_read_off_the_apps_own_copy_alone() {
        let copy = "/Users/u/.qoder/tmp/-w/attachments/s1/f-1.md";
        let (_, l) = split(&format!("附件引用：\n- 文件：{copy}（原名：\"talk.md\"）")).unwrap();
        assert_eq!((&*l[0].name, &*l[0].path), ("talk.md", copy));
        let odd = "/Users/u/id_ed25519（原名：\"a\"）";
        assert_eq!(paths(&format!("附件引用：\n- 文件：{odd}")), [odd]);
        let (_, l) =
            split("附件引用：\n- 文件：/Users/u/.qoder/tmp/-w/images/s1/1--2.png").unwrap();
        assert_eq!(l[0].name, "image.png");
    }
}
