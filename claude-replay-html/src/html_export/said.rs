//! **What was said in one message (#s1437)**: the person's prompts and commands, another session's
//! messages and the agent's replies, in the words the search inside a session reads for them.
//!
//! The monitor keeps these words for each session and searches them all at once
//! (`docs/notes/search-in-conversations.md`). A row it finds opens the session with the same words in
//! that session's own search, so the two have to read a message alike. They do by construction: the
//! Markdown walk is the page's ([`super::md_html_inner`]) and so is the rule for what a tag leaves
//! ([`super::search_match::strip_str`]). Only a code block's card is left out, its language and its
//! copy button, which nobody said.
//!
//! Left out on purpose: thinking, a tool's calls and output, a command's output, skill texts, notes
//! and summaries. The search inside a session covers those.

use super::search_match::strip_str;
use super::{esc, md_html_inner, proposed_plan_body, user_pieces, Piece};
use crate::model::{ReplyContext, ReplyResponse};
use claude_replay_core::seam::Message;

/// Moves when the same message starts giving other words, so what was kept is made again.
pub const SAID_VERSION: u32 = 1;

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
}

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
    let text = text
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!text.is_empty()).then_some(Said { who, text })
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
    strip_str(&md_html_inner(src, hard_breaks, |_, body| {
        format!("<pre>{}</pre>", esc(body))
    }))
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
            assert!(page.len() > 0, "{what}: the card has words");
            assert_eq!(lines(message), page, "{what}");
        }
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
                text: "/plan\nraise the mast".into()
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
                text: "the mast is up".into()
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
