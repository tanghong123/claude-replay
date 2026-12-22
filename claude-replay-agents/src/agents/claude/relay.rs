//! A message another session sent through `agent-monitor relay` (#s819), read where the relay typed
//! it (#s890).
//!
//! Aries and the box stewards reach an agent on another Claude account by having agent-monitor type
//! an envelope into its pane, one bracketed paste:
//!
//! ```text
//! <relayed-session-message from-name="Aries" from-box="hong-devserver" to="di-steward" via="herdr" id="T5901" task="agentdev-setup-hong#s924" note="2026-12-02T23:12:40-08:00" reply="note on agentdev-setup-hong#s924">
//! Aries, for Hong: <the message, verbatim>
//! </relayed-session-message>
//! ```
//!
//! The client records it as the person's typed prompt, and a paste of four lines or about 800
//! characters inside `<pasted_content>` (measured on 2026-12-07 over the 70 such prompts on the
//! Mac they reach, Claude Code 2.1.334 to 2.1.337: every one a `user` record of a person's origin,
//! typed, its text wholly one paste that is the element, 396 to 1,435 characters; none queued).
//! Hong's decision on #s819 was that agent-monitor format it "so it would be considered the same
//! as x-session messages", so the fold reads it as another session's message from its
//! `from-name`, never as the person's words.
//!
//! The envelope is the writer's, `claude-monitor/src/relay.rs` `envelope`: its attributes escaped
//! (`& < > "`), its body with every `<` that opens the element's own tag, opening or closing, in
//! any case, written `&lt;`, so the first closing tag ends it. It is unsigned: the note on its
//! task, signed by its sender, is its proof (#s819), and the pages name that note on the card.

use claude_replay_engine::seam::{Message, Relay};

const OPEN: &str = "<relayed-session-message";
const CLOSE: &str = "</relayed-session-message>";

/// What the envelope says: its sender's name, its body as the sender wrote it, and the rest.
pub(crate) struct Read {
    pub from: String,
    pub body: String,
    pub relay: Relay,
}

/// The relay's envelope, when `turn` is one: the element opens the turn at its first character,
/// or the turn is wholly one paste that is the element (the client's wrapper, as the signed inbox
/// reads it); its tag carries a `from-name`, no attribute twice, and nothing but whitespace
/// follows its first closing tag. `typed` is the turn as the fold would otherwise show it. Any
/// other text, a near miss included, is not one and stays the text it is.
pub(crate) fn read(turn: &str, typed: impl FnOnce() -> String) -> Option<Read> {
    let element = super::inbox::element_of(turn)?;
    let (attrs, open_len) = attributes(element.strip_prefix(OPEN)?)?;
    let after = element[OPEN.len() + open_len..].strip_prefix('\n')?;
    let end = after.find(CLOSE)?;
    if !after[end + CLOSE.len()..].trim().is_empty() {
        return None;
    }
    let body = &after[..end];
    let body = body.strip_suffix('\n').unwrap_or(body);
    let get = |name: &str| {
        attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    let from = get("from-name").filter(|f| !f.trim().is_empty())?;
    let body = unescape_body(body);
    if body.trim().is_empty() {
        return None;
    }
    Some(Read {
        from,
        body,
        relay: Relay {
            from_box: get("from-box"),
            to: get("to"),
            via: get("via"),
            id: get("id"),
            task: get("task"),
            note: get("note"),
            reply: get("reply"),
            typed: typed(),
        },
    })
}

/// The relayed message one transcript line records (#s1215): its sender's name and the rest of its
/// envelope, where the fold makes the line that sender's turn, a typed prompt's record or a queued
/// one's pickup alike. An agent's text, a tool's output, a sub-agent's prompt, a prompt that
/// quotes an envelope and a line that does not parse record none.
pub fn message_in_record(line: &str) -> Option<(String, Relay)> {
    let mut made = Vec::new();
    super::model::decode_line(line, &mut String::new(), &mut made);
    made.into_iter().find_map(|m| match m {
        Message::PeerText {
            from,
            relay: Some(relay),
            ..
        } => Some((from, *relay)),
        _ => None,
    })
}

/// The relayed message a prompt's text is, on the same terms ([`read`]): for a prompt the client
/// has queued, which is no turn yet.
pub fn message_in_prompt(text: &str) -> Option<(String, Relay)> {
    read(text, || text.to_string()).map(|r| (r.from, r.relay))
}

/// A tag's attributes, ` name="value"` each, then `>`: each name and its value unescaped, and how
/// far the tag runs, its `>` included. Anything else, or a name given twice, and it is not the
/// envelope (a name read two ways is read neither way). A name the writer does not write today is
/// kept and not shown, so an envelope that gains one still reads.
fn attributes(s: &str) -> Option<(Vec<(String, String)>, usize)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    loop {
        let rest = &s[at..];
        if rest.starts_with('>') {
            return Some((out, at + 1));
        }
        let rest = rest.strip_prefix(' ')?;
        let eq = rest.find("=\"")?;
        let name = &rest[..eq];
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            return None;
        }
        let close = rest[eq + 2..].find('"')? + eq + 2;
        if out.iter().any(|(k, _)| k == name) {
            return None;
        }
        out.push((name.to_string(), unescape(&rest[eq + 2..close])));
        at += 1 + close + 1;
    }
}

/// An attribute's value as the sender gave it: the writer's four entities, `&amp;` last, so an
/// escaped entity comes back as the text it was.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

/// The body as the sender wrote it: the writer's `&lt;` before the element's own tag name, opening
/// or closing, in any case, back to `<`. Every other character is as typed.
fn unescape_body(body: &str) -> String {
    const ENTITY: &str = "&lt;";
    const NAMES: [&str; 2] = ["relayed-session-message", "/relayed-session-message"];
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find(ENTITY) {
        out.push_str(&rest[..at]);
        let after = &rest[at + ENTITY.len()..];
        let names_tag = NAMES.iter().any(|n| {
            after
                .get(..n.len())
                .is_some_and(|b| b.eq_ignore_ascii_case(n))
        });
        out.push_str(if names_tag { "<" } else { ENTITY });
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The envelope exactly as `claude-monitor/src/relay.rs` `envelope` writes it, for a case.
    pub(crate) const REAL: &str = "<relayed-session-message from-name=\"Aries\" from-box=\"hong-devserver\" to=\"di-agentdev\" via=\"herdr\" id=\"T6698-1796609746605\" task=\"agentdev#s1649\" note=\"2026-12-07T02:15:49Z\" reply=\"note on agentdev#s1649\">\nAries: [Aries] You are idle at your prompt while the queue has ready work.\nRun `taskq claim --next` and work it, or say why on the task.\n(aries-tell T6698-1796609746605, for di-agentdev)\n</relayed-session-message>";

    fn pasted(element: &str) -> String {
        format!("\n\n<pasted_content id=\"608f\">\n{element}\n</pasted_content id=\"608f\">\n")
    }

    fn read_of(turn: &str) -> Option<Read> {
        read(turn, || "typed".to_string())
    }

    #[test]
    fn the_relay_envelope_reads_plain_and_wholly_pasted() {
        for turn in [REAL.to_string(), pasted(REAL)] {
            let r = read_of(&turn).unwrap_or_else(|| panic!("reads: {turn:?}"));
            assert_eq!(r.from, "Aries");
            assert_eq!(
                r.body,
                "Aries: [Aries] You are idle at your prompt while the queue has ready work.\nRun `taskq claim --next` and work it, or say why on the task.\n(aries-tell T6698-1796609746605, for di-agentdev)"
            );
            assert_eq!(r.relay.from_box.as_deref(), Some("hong-devserver"));
            assert_eq!(r.relay.to.as_deref(), Some("di-agentdev"));
            assert_eq!(r.relay.via.as_deref(), Some("herdr"));
            assert_eq!(r.relay.id.as_deref(), Some("T6698-1796609746605"));
            assert_eq!(r.relay.task.as_deref(), Some("agentdev#s1649"));
            assert_eq!(r.relay.note.as_deref(), Some("2026-12-07T02:15:49Z"));
            assert_eq!(r.relay.reply.as_deref(), Some("note on agentdev#s1649"));
            assert_eq!(r.relay.typed, "typed");
        }
    }

    #[test]
    fn a_near_miss_stays_the_persons_text() {
        let after = REAL.replacen("<relayed", "see <relayed", 1);
        let trailing = format!("{REAL}\nand one more thing");
        let twice = REAL.replacen(" to=\"di-agentdev\"", " to=\"a\" to=\"b\"", 1);
        let nameless = REAL.replacen("from-name=\"Aries\"", "from-name=\"\"", 1);
        let no_name = REAL.replacen("from-name=\"Aries\" ", "", 1);
        let unclosed = REAL.replacen("</relayed-session-message>", "", 1);
        let no_newline = REAL.replacen("\">\nAries:", "\">Aries:", 1);
        let empty = format!(
            "{}\n\n</relayed-session-message>",
            &REAL[..REAL.find('\n').unwrap()]
        );
        let paste_around = format!("look:\n{}", pasted(REAL));
        let other_ids = pasted(REAL).replacen(
            "</pasted_content id=\"608f\">",
            "</pasted_content id=\"9999\">",
            1,
        );
        for (why, turn) in [
            ("not at the turn's start", after),
            ("words after its close", trailing),
            ("an attribute given twice", twice),
            ("an empty from-name", nameless),
            ("no from-name", no_name),
            ("no closing tag", unclosed),
            ("no newline after the tag", no_newline),
            ("an empty body", empty),
            ("a paste with words around it", paste_around),
            ("a paste whose ends differ", other_ids),
        ] {
            assert!(read_of(&turn).is_none(), "{why}: {turn:?}");
        }
    }

    #[test]
    fn an_escaped_attribute_and_an_escaped_tag_read_as_sent() {
        let turn = "<relayed-session-message from-name=\"Ar &quot;&amp;&quot; &lt;x&gt; &amp;lt;\" id=\"1\">\nfirst &lt;relayed-session-message and &lt;/RELAYED-session-message&gt; and &lt;b&gt;\n</relayed-session-message>";
        let r = read_of(turn).unwrap();
        assert_eq!(r.from, "Ar \"&\" <x> &lt;");
        assert_eq!(
            r.body,
            "first <relayed-session-message and </RELAYED-session-message&gt; and &lt;b&gt;"
        );
        assert_eq!(r.relay.from_box, None);
    }

    /// #s1215: one line of a transcript records a relay's message where the fold would make it its
    /// sender's turn, and nowhere else.
    #[test]
    fn a_transcript_line_records_a_relays_message_only_as_a_prompt() {
        use serde_json::json;
        let user = |content: serde_json::Value| {
            json!({"type": "user", "timestamp": "2026-12-07T02:15:50.000Z",
                "message": {"role": "user", "content": content}})
        };
        let pickup = |mode: &str| {
            json!({"type": "attachment", "timestamp": "2026-12-07T02:15:50.000Z",
                "attachment": {"type": "queued_command", "commandMode": mode, "prompt": pasted(REAL)}})
        };
        for line in [
            user(json!(REAL)),
            user(json!(pasted(REAL))),
            pickup("prompt"),
        ] {
            let (from, relay) = message_in_record(&line.to_string()).expect("a relay's message");
            assert_eq!(from, "Aries");
            assert_eq!(relay.id.as_deref(), Some("T6698-1796609746605"));
        }
        let mut helper = user(json!(REAL));
        helper["isSidechain"] = json!(true);
        let mut meta = user(json!(REAL));
        meta["isMeta"] = json!(true);
        for (why, line) in [
            (
                "a prompt that quotes it",
                user(json!(format!("see {REAL}"))).to_string(),
            ),
            (
                "a tool result",
                user(json!([{"type": "tool_result", "tool_use_id": "t", "content": REAL}]))
                    .to_string(),
            ),
            (
                "an agent's text",
                json!({"type": "assistant", "message": {"role": "assistant",
                    "content": [{"type": "text", "text": REAL}]}})
                .to_string(),
            ),
            ("a sub-agent's prompt", helper.to_string()),
            ("the client's own words", meta.to_string()),
            ("a notice's pickup", pickup("task-notification").to_string()),
            (
                "a queued prompt, no turn yet",
                json!({"type": "queue-operation", "operation": "enqueue", "content": REAL})
                    .to_string(),
            ),
            ("a line cut short", {
                let whole = user(json!(REAL)).to_string();
                whole[..whole.len() - 3].to_string()
            }),
        ] {
            assert!(message_in_record(&line).is_none(), "{why}");
        }
        assert_eq!(message_in_prompt(&pasted(REAL)).expect("queued").0, "Aries");
        assert!(message_in_prompt(&format!("see {REAL}")).is_none());
    }

    #[test]
    fn an_attribute_the_writer_does_not_write_yet_is_kept_out_of_sight() {
        let turn = REAL.replacen(" via=\"herdr\"", " via=\"herdr\" hop=\"2\"", 1);
        let r = read_of(&turn).expect("reads");
        assert_eq!(r.relay.via.as_deref(), Some("herdr"));
    }
}
