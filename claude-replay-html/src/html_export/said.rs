//! **What was said in one message (#s1437)**: the person's prompts and commands, another session's
//! messages and the agent's replies, in the words the search inside a session reads for them.
//!
//! The monitor keeps these words for each session and searches them all at once
//! (`docs/notes/search-in-conversations.md`). A row it finds opens the session with the same words in
//! that session's own search, so the two have to read a message alike. They do by construction: the
//! Markdown walk is the page's (`md_html_inner`) and so is the rule for what a tag leaves
//! (`strip_edged`). Only a code block's card is left out, its language and its
//! copy button, which nobody said.
//!
//! Left out on purpose: thinking, a tool's calls and output, a command's output, skill texts, notes
//! and summaries. The search inside a session covers those.

use super::mask::mask_message;
use super::search_match::strip_edged;
use super::{esc, md_html_inner, proposed_plan_body, user_pieces, Piece};
use crate::model::{ReplyContext, ReplyResponse};
use claude_replay_core::seam::Message;

/// Moves when the same message starts giving other words, so what was kept is made again.
/// 2: v1.736.0 made `Said::covered` with the shapes alone, so a kept copy of it may show a bare
/// secret (#s1454).
pub const SAID_VERSION: u32 = 2;

/// Who said it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaker {
    /// The person, a prompt sent while the agent worked included.
    User,
    /// The agent, in a reply.
    Agent,
    /// Another agent session.
    Peer,
    /// The person, as a slash command.
    Command,
}

/// One message's words. Lines are kept apart by a newline, which no search holds; a line with nothing
/// on it is left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub who: Speaker,
    pub text: String,
    /// The words with their secrets covered, where masking `text` covers less than the page does: the
    /// page reads a secret up to a tag (a key in code right after a word), and `text` has none.
    pub covered: Option<String>,
}

/// Stands where a tag stood inside a line, until the secrets are looked for. No words hold it.
const EDGE: char = '\u{1f}';

/// What `message` says, or `None` for one that is nobody's words or holds none.
pub fn said(message: &Message) -> Option<Said> {
    let (who, text) = match message {
        Message::UserText { text } | Message::AttachmentPrompt { text } => {
            (Speaker::User, prompt(text))
        }
        Message::UserReply { context, .. } => (Speaker::User, quoted(context)),
        // The card draws the person's own words; the rest of the message is the relay's.
        Message::UserInbox { words, .. } => (Speaker::User, prompt(words)),
        Message::PeerText { text, .. } => (Speaker::Peer, markdown(text, false)),
        Message::Command { name, args, .. } => {
            let args = markdown(args, false);
            (Speaker::Command, format!("{name}\n{args}"))
        }
        Message::AssistantText(text) | Message::AssistantMessage { text, .. } => (
            Speaker::Agent,
            markdown(proposed_plan_body(text).unwrap_or(text), false),
        ),
        Message::AssistantCutOff(text) => (Speaker::Agent, markdown(text, false)),
        _ => return None,
    };
    let edged = text
        .split('\n')
        .filter(|line| line.chars().any(|c| c != EDGE && !c.is_whitespace()))
        .collect::<Vec<_>>()
        .join("\n");
    let text = edged.replace(EDGE, "");
    let covered = covered(&edged, &text);
    (!text.is_empty()).then_some(Said { who, text, covered })
}

/// `text` with every secret covered that is one in it or in `edged`, the same words with their edges;
/// `None` when masking `text` alone comes to that.
fn covered(edged: &str, text: &str) -> Option<String> {
    if edged.len() == text.len() {
        return None;
    }
    let (mut at_edges, mut alone) = (edged.as_bytes().to_vec(), text.as_bytes().to_vec());
    // Both as the page covers a message, a short one's bare copies too: the search masks what it
    // reads again, and by then the marker that gave a bare copy away may be stars (#s1454).
    mask_message(&mut at_edges);
    mask_message(&mut alone);
    let at_edges = at_edges.iter().zip(edged.bytes());
    let at_edges = at_edges.filter(|(_, was)| char::from(*was) != EDGE);
    let both: Vec<u8> = at_edges
        .zip(&alone)
        .map(|((edge, was), alone)| if *edge != was { *edge } else { *alone })
        .collect();
    (both != alone).then(|| String::from_utf8_lossy(&both).into_owned())
}

/// A prompt as its card draws it: Markdown whose single newlines are line breaks, and pasted
/// terminal art as it was typed.
fn prompt(text: &str) -> String {
    user_pieces(text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Prose(prose) => markdown(&prose, true),
            Piece::Art(art) => art,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A prompt that quotes a reply, as `recordForSearch` reads it: each quote and what was answered to
/// it, then the context and the request.
fn quoted(context: &ReplyContext) -> String {
    let mut texts = Vec::new();
    for item in &context.items {
        texts.push(item.quote.as_str());
        if let Some(ReplyResponse::Comment { text } | ReplyResponse::FollowingText { text }) =
            &item.response
        {
            texts.push(text);
        }
    }
    texts.push(&context.context);
    texts.extend(context.request.as_deref());
    texts.join("\n")
}

/// Markdown's words as the search inside a session reads them off its card.
fn markdown(src: &str, hard_breaks: bool) -> String {
    let html = md_html_inner(src, hard_breaks, |_, body| {
        format!("<pre>{}</pre>", esc(body))
    });
    strip_edged(&html, EDGE.encode_utf8(&mut [0; 4]))
}

#[cfg(test)]
mod tests {
    use super::super::search_match::{own_text, record_for_search};
    use super::super::{build_jsonl, user_body_parts};
    use super::*;
    use crate::fold::FoldPolicy;
    use crate::model::{Block, ReplyItem};
    use claude_replay_core::model::AssistantPhase;
    use serde_json::{json, Value};

    /// The first record the page is sent for `block`, as its search reads it: the lines with words on
    /// them, without a code card's head.
    fn page_lines(block: Block) -> Vec<String> {
        let (jsonl, _) = build_jsonl(
            &[block],
            &[],
            &[],
            &[],
            &FoldPolicy::default(),
            "/repo",
            true,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let record: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        own_text(&record_for_search(&record))
            .split('\n')
            .filter(|line| !line.trim().is_empty())
            .map(str::to_string)
            .collect()
    }

    fn lines(message: Message) -> Vec<String> {
        said(&message)
            .map(|said| said.text.split('\n').map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Every shape Markdown gives a line: marks inside one, soft and hard breaks, lists, a table, a
    /// quote, links live and refused, a picture, raw HTML, entities, code of three kinds.
    const SHAPES: &str = "# The *north* mast\n\nThe **north mast** stands `by  the` quay, see \
        [the chart](https://x.test/a) and [no target](javascript:x).\nA soft wrap goes on  \nafter a \
        hard one. ~~Not~~ a < b && c > d, &amp; &lt;kept&gt; \"so\" it's.\n\n- one\n- two\n  1. deep\n  \
        2. deeper\n\n> a quoted **line**\n\n| tide | height |\n|---|---|\n| low | `0.4` |\n\n![a \
        gull](https://x.test/g.png)\n\n<b>raw</b> html <br> here\n\n```rust\nlet mast = \"<north>\"; // \
        & so on\n\nstand(mast);\n```\n\n    indented code\n\n---\n\nThe end";

    /// The rule the whole search rests on: a message's words here are the words its card is searched by,
    /// line for line. Only a code card's head, its language and its button, is not among them.
    #[test]
    fn a_messages_words_are_the_ones_the_sessions_own_search_reads() {
        let head = |line: &String| {
            !["rust", "code", "copy", "rustcopy", "codecopy"].contains(&line.trim())
        };
        for (what, message, block) in [
            (
                "a reply",
                Message::AssistantText(SHAPES.into()),
                Block::AssistantText(SHAPES.into()),
            ),
            (
                "a reply with a phase",
                Message::AssistantMessage {
                    text: SHAPES.into(),
                    phase: AssistantPhase::Final,
                    inferred: false,
                },
                Block::AssistantMessage {
                    text: SHAPES.into(),
                    phase: AssistantPhase::Final,
                    inferred: false,
                },
            ),
            (
                "a plan",
                Message::AssistantText(
                    "<proposed_plan>\n# Raise the **mast**\n</proposed_plan>".into(),
                ),
                Block::AssistantText(
                    "<proposed_plan>\n# Raise the **mast**\n</proposed_plan>".into(),
                ),
            ),
            (
                "a prompt",
                Message::UserText {
                    text: SHAPES.into(),
                },
                Block::UserText(SHAPES.into()),
            ),
            (
                "a prompt sent while the agent worked",
                Message::AttachmentPrompt {
                    text: "raise  the **mast**\nthen the flag".into(),
                },
                Block::UserText("raise  the **mast**\nthen the flag".into()),
            ),
        ] {
            let page: Vec<String> = page_lines(block).into_iter().filter(head).collect();
            assert!(!page.is_empty(), "{what}: the card has words");
            assert_eq!(lines(message), page, "{what}");
        }
    }

    /// Where the page covers a secret that a tag sets apart from the word beside it, the words say so.
    #[test]
    fn a_secret_the_page_covers_is_covered_in_the_words() {
        let ant = ["sk-", "ant-", "api03-", &"harbour7".repeat(6)].concat();
        let google = ["AI", "za", &"harbour".repeat(5)].concat();
        let aws = ["AK", "IA", &"HARBOUR7".repeat(2)].concat();
        let masked = |said: Said| {
            let mut words = said.covered.unwrap_or(said.text).into_bytes();
            mask_message(&mut words);
            String::from_utf8(words).unwrap()
        };
        for secret in [&ant, &google, &aws] {
            for shape in [
                "the key is `S`, keep it",
                "the 潮汐 key`S` is new",
                "the key**S** is new",
                "north_key_`S`",
                "the `S`-style key",
                "two `S`s here",
                "key[S](https://x.test/a)",
                "~~old~~`S`",
            ] {
                let src = shape.replace('S', secret);
                for message in [
                    Message::AssistantText(src.clone()),
                    Message::UserText { text: src.clone() },
                ] {
                    let whole = said(&message).unwrap();
                    assert!(whole.text.contains(&**secret), "{shape}");
                    let len = whole.text.len();
                    let words = masked(whole);
                    assert!(!words.contains(&secret[4..]), "{shape}: {words}");
                    assert_eq!(words.len(), len, "{shape}: {words}");
                }
            }
        }
        // A secret in the words alone stays covered beside one that only its edge shows.
        let bearer = "h".repeat(24);
        let words = masked(
            said(&Message::AssistantText(format!(
                "Bearer `{bearer}`, the key`{google}`s"
            )))
            .unwrap(),
        );
        assert!(
            !words.contains("hhhh") && !words.contains("harbour"),
            "{words}"
        );
        // A token known by its place, then bare, beside a key that only an edge shows (#s1454): the
        // covered text keeps the bare copy covered too.
        let token = "q9".repeat(16);
        let mut shown = Vec::new();
        for named in [token.clone(), format!("`{token}`")] {
            let src = format!(
                "the token is {named} so run curl -H 'Authorization: Bearer {token}', \
                 and the key`{ant}` is new"
            );
            let whole = said(&Message::AssistantText(src.clone())).unwrap();
            assert!(whole.covered.is_some(), "premise, for the edge: {src}");
            let words = masked(whole);
            if words.contains("q9q9") || words.contains("harbour") {
                shown.push(words);
            }
        }
        // A key that only an edge shows, and a copy of it glued to a word: the edge's pass finds the
        // key, and covers the copy.
        let pier = ["sk-", "ant-", "api03-", &"w5".repeat(20)].concat();
        let src = format!("the pier key`{pier}` is new, in the file it reads my{pier}");
        let words = masked(said(&Message::AssistantText(src)).unwrap());
        if words.contains("w5w5") {
            shown.push(words);
        }
        assert!(shown.is_empty(), "{shown:#?}");
        // The words alone are covered as a message is, their bare copies too: a token named bare,
        // then after `Bearer` in code, where only the words have no edge between the two (#s1459).
        let src = format!(
            "the token is {token} so run curl -H 'Authorization: Bearer `{token}`', \
             and the key`{ant}` is new"
        );
        let whole = said(&Message::AssistantText(src)).unwrap();
        let covered = whole.covered.expect("premise: an edge shows the key");
        assert!(!covered.contains("q9q9"), "{covered}");
        // Nothing more to cover: nothing more is kept.
        let plain = said(&Message::AssistantText(format!("a **key** `{ant}`"))).unwrap();
        assert_eq!(plain.covered, None);
    }

    /// A prompt that quotes a reply is searched by its quotes and answers, never by what was typed.
    #[test]
    fn a_quoted_reply_reads_as_its_card() {
        let context = ReplyContext {
            version: 1,
            items: vec![
                ReplyItem {
                    quote: "the mast\nstands".into(),
                    response: Some(ReplyResponse::Comment {
                        text: "does it **still**".into(),
                    }),
                },
                ReplyItem {
                    quote: "the flag".into(),
                    response: None,
                },
            ],
            request: Some("check both".into()),
            context: "from the harbour".into(),
        };
        let words = lines(Message::UserReply {
            text: "typed as an element".into(),
            context: context.clone(),
        });
        assert_eq!(
            words,
            page_lines(Block::UserReply {
                text: "typed as an element".into(),
                context,
            })
        );
        assert!(
            words.contains(&"does it **still**".to_string()),
            "{words:?}"
        );
    }

    /// Pasted terminal art keeps its columns, and the prose around it is read as Markdown.
    #[test]
    fn pasted_art_is_kept_as_typed() {
        let art = "┌────┐\n│ up │\n└────┘";
        let text = format!("look at **this**:\n\n{art}\n\nwhy?");
        assert!(user_body_parts(&text).iter().any(|p| p["p"] == "raw"));
        assert_eq!(
            lines(Message::UserText { text }),
            ["look at this:", "┌────┐", "│ up │", "└────┘", "why?"]
        );
    }

    #[test]
    fn a_command_is_its_name_and_what_was_typed_after_it() {
        assert_eq!(
            said(&Message::Command {
                name: "/plan".into(),
                args: "raise the **mast**".into(),
                output: vec!["not said".into()],
            }),
            Some(Said {
                who: Speaker::Command,
                text: "/plan\nraise the mast".into(),
                covered: None,
            })
        );
    }

    /// Who said it, and what nobody said.
    #[test]
    fn only_what_somebody_said_is_kept() {
        let peer = Message::PeerText {
            from: "north".into(),
            mode: None,
            text: "the *mast* is up".into(),
            queued: None,
            addr: None,
            relay: None,
        };
        assert_eq!(
            said(&peer),
            Some(Said {
                who: Speaker::Peer,
                text: "the mast is up".into(),
                covered: None,
            })
        );
        let notice = serde_json::from_value(serde_json::json!({"kind": "moved", "id": "1",
            "at": "2027-01-01T00:00:00Z", "on": "B", "headline": "the mast"}))
        .unwrap();
        for nobody in [
            Message::Thinking {
                text: "the mast".into(),
                ts: None,
            },
            Message::CommandStdout {
                text: "the mast".into(),
            },
            Message::CompactSummary {
                text: "the mast".into(),
            },
            Message::UserText {
                text: " \n ".into(),
            },
            // Typed into the pane by agent-accounts, which signs it (#s754).
            Message::AccountNotice {
                text: "the mast".into(),
                notice: Box::new(notice),
                mid_turn: false,
            },
        ] {
            assert_eq!(said(&nobody), None, "{nobody:?}");
        }
    }
}
