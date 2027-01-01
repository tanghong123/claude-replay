//! HTML export: render a transcript to a single self-contained `.html`.
//!
//! **Structure vs. data.** The page is a fixed shell (CSS + a renderer script,
//! both embedded at compile time) plus an **append-only JSONL stream** of block
//! objects. A one-off export inlines that stream in a `<script>`; a live export
//! (`-f`) additionally writes it to a companion `<stem>.jsonl` and tells the page
//! to poll it, so new blocks can simply be appended as the session grows. The
//! renderer has exactly one code path: parse a line, dispatch on `t`, append DOM.
//!
//! Rust does the work the browser can't — markdown → HTML (`pulldown-cmark`),
//! syntax highlighting (`syntect`), diff computation, and the Claude-Code-style
//! collapsed summary strings — and ships the results as ready-to-insert
//! fragments. Everything that reaches the page is HTML-escaped here; the renderer
//! uses `textContent` for all raw text so nothing can inject markup.

use crate::diff::{diff_row_groups, DiffKind};
use crate::fold::FoldPolicy;
use crate::highlight;
use crate::model::{
    AssistantPhase, AttachmentContent, Block, Inbox, LoadedAttachment, Notice, Relay, ReplyContext,
    ReplyResponse, TaskDelivery, ToolStatus,
};
use crate::present::{
    compaction_summary, display_name, edit_summary, not_applied, run_changes, spawn_chip,
    thinking_summary, tool_execution_failed, tool_execution_summary, tool_notes, write_content,
    NotApplied, WRITE_PREVIEW,
};
use crate::{discover, Agent, Transcript};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{json, Map, Value};
use std::path::Path;

// This module is the render core (markdown → HTML, the JSON block emitter, page assembly).
// The offline bundles (`dump_html`/`dump_all_html`) live in `bundle`; the `--html` live
// server in `serve`. All three public entries are re-exported so `html_export::{dump_html,
// dump_all_html, serve}` stays the crate's surface.
pub mod audit; // the derived rendering-audit corpus (#174 P1)
mod bundle;
pub mod mask; // opt-in secret masking for what leaves the machine (#365)
pub(crate) mod mdrev; // mdrev's embedded viewer in the app shell's preview pane (#270)
mod mermaid;

/// Versioned URL of the browser runtime pinned into this build.
pub fn mermaid_runtime_path() -> &'static str {
    mermaid::RUNTIME_PATH
}
pub mod pairing;
mod record_store;
pub mod said; // what was said in one message, in the words the page's search reads (#s1437)
mod search_match; // search and the filter answered by the server, the page's matcher ported (#s278)
mod serve;
pub mod shared;
pub(crate) mod sig; // capability signatures for the local-file routes
mod turn_index; // the record log's map: turns and summaries for a page awaiting its head (#s276)
pub use bundle::{dump_all_html, dump_html};
pub use mdrev::{
    install as install_mdrev, this_users_state_dir as mdrev_state_dir, version as mdrev_version,
    Kit as MdrevKit,
};
pub use serve::{
    existing_server, finish_reply, get_request, handoff_url, mint_token, query_get, serve,
    service_body_limit, service_routes, spawn_listener, spawn_listener_gated,
    spawn_streaming_listener_gated, start_server, AuthGate, CodeDisplay, EventStream, HostCheck,
    HttpReply, HttpResponse, LiveServer, PairLatch, RelayCheck, ReplyClient, Request, RootLock,
    RouteHandler, ServiceConfig, SessionService, StaleEpoch, StreamingRouteHandler, TokenFile,
    TurnedOn,
};

const CSS: &str = include_str!("../html/export.css");
const JS: &str = include_str!("../html/export.js");

/// Where a page keeps its theme, reading preferences, folds and view (#s124). Every page reaches
/// the browser's stores only through `crPageStore`, emitted ahead of `export.js`; an export for a
/// frame sandboxed without its origin (where every store throws, and a host's lint flags the very
/// names) takes the in-memory one, and its text then names no browser store at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PageStore {
    /// The browser's own stores, each access guarded: the default, and every served page's.
    #[default]
    Browser,
    /// Memory for the page's life (`--no-storage`).
    Memory,
}

impl PageStore {
    fn script(self) -> &'static str {
        match self {
            PageStore::Browser => include_str!("../html/page-store.js"),
            PageStore::Memory => include_str!("../html/page-store-memory.js"),
        }
    }
}

/// Rows of a diff shown before the `⋯ N more lines` expander.
const DIFF_PREVIEW: usize = 12;
/// Lines of tool output shown before the expander.
const OUTPUT_PREVIEW: usize = 12;
/// How often (ms) a live page re-reads its companion JSONL.
pub(super) const POLL_MS: u64 = 2000;

// ── HTML escaping ────────────────────────────────────────────────────────

/// Escape text for HTML body/attribute context. Covers `&<>"'` so the same
/// function is safe in both places.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

// ── syntax highlighting → CSS classes ────────────────────────────────────

/// Map the shared Claude-Code palette (as 256-colour indices from `highlight`)
/// onto the four `--kw/--str/--fn/--com` token classes. Default text gets no
/// span so it inherits the surrounding colour.
fn syntax_class(fg: u8) -> Option<&'static str> {
    match fg {
        81 => Some("kw"),   // keyword / storage
        141 => Some("kw"),  // number / constant (purple)
        197 => Some("kw"),  // self / language variable
        148 => Some("fn"),  // function / macro
        186 => Some("str"), // string
        242 => Some("com"), // comment
        _ => None,
    }
}

/// Syntax-highlight `code`, returning one HTML fragment per line.
fn highlight_lines(code: &str, token: &str) -> Vec<String> {
    highlight::highlight_spans(code, token)
        .into_iter()
        .map(|spans| {
            let mut out = String::new();
            for s in spans {
                let text = esc(&s.text);
                match s.fg.and_then(syntax_class) {
                    Some(c) => out.push_str(&format!("<span class=\"{c}\">{text}</span>")),
                    None => out.push_str(&text),
                }
            }
            out
        })
        .collect()
}

// ── markdown → native HTML ───────────────────────────────────────────────

/// Render markdown to HTML. Tables/lists/blockquotes become native elements (the
/// browser wraps — no width maths); fenced code becomes a `.fence` card with a
/// language label, a copy button, and syntect-highlighted spans. Raw HTML in the
/// source is **escaped**, never passed through.
fn md_html(src: &str) -> String {
    md_html_inner(src, false, fence_html)
}

/// Render untrusted native message Markdown using the same link policy as every page.
pub fn render_markdown(source: &str) -> String {
    md_html(source)
}

/// [`md_html`] with single newlines kept as line breaks — the USER-turn render (#93):
/// a typed prompt's line structure is literal (CC preserves it), unlike assistant
/// markdown where a single newline is a soft wrap.
fn md_html_user(src: &str) -> String {
    md_html_inner(src, true, fence_html)
}

// ── Pasted terminal art inside a user turn ────────────────────────────────────────────
//
// A user turn is a markdown document (people write prose, `code`, lists) — but it is also
// where pasted TERMINAL OUTPUT lands, and markdown destroys that: HTML collapses runs of
// spaces, the paragraph parse strips leading indentation, and a proportional font gives
// `│` and letters different widths. A box drawn in a terminal arrives here as
// `│ │` — the alignment gone and unrecoverable.
//
// So the markdown default stays, and runs that are unmistakably art are lifted OUT of it
// into a verbatim part. The detector is deliberately TIGHT: a missed paste renders exactly
// as it does today (no loss), while a false positive would set someone's prose in a
// monospace box. It therefore needs an ANCHOR of certainty and corroborating BULK —
// one stray glyph in a paragraph is never enough:
//
//   * `strong` — the line is unmistakably machine-shaped: box-drawing/block characters
//     (U+2500–U+259F), a line that is nothing but structure (`{`, `},`, `]`), a JSON
//     member (`"key": …`), or a structural terminator (ends in `{`, `[`, `;`, `}`, `]`).
//   * `good`   — strong, OR interior padding (2+ spaces between text), OR a leading indent.
//   * a run of consecutive `good` lines qualifies iff it holds >= 3 non-blank lines,
//     >= 2 of them strong, and the strong ones are at least HALF of it.
//
// Two exclusions carry their weight (both were false positives on a real 3,630-message
// corpus before they went in): inline code spans are stripped before the test, because
// prose ABOUT box characters ("emit a `├─┼─┤` rule between rows") is authored markdown
// and renders correctly already; and fenced blocks are skipped entirely, markdown having
// handled them properly all along. Measured on that corpus the rule fires on 0.11% of
// user turns and every hit is real terminal art.

/// A line with its inline code spans removed — an unterminated backtick swallows the rest,
/// which biases toward NOT detecting (the tight direction).
fn without_code_spans(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for c in line.chars() {
        if c == '`' {
            in_code = !in_code;
        } else if !in_code {
            out.push(c);
        }
    }
    out
}

/// A JSON member — `"key": value` — the shape that makes a pasted config unmistakable.
fn is_json_member(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('"') else {
        return false;
    };
    let Some(close) = rest.find('"') else {
        return false;
    };
    rest[close + 1..].trim_start().starts_with(':')
}

/// Ends the way structure ends, not the way a sentence does. A trailing comma is stripped
/// first (`},` `],`); `:` is deliberately NOT here — prose ends with a colon all the time.
fn ends_structurally(t: &str) -> bool {
    let t = t.trim_end();
    let t = t.strip_suffix(',').unwrap_or(t);
    matches!(t.chars().last(), Some('{' | '[' | ';' | '}' | ']'))
}

/// The ANCHOR: this line could not plausibly be prose. Code spans are stripped first, so a
/// sentence *about* structure ("emit a `├─┼─┤` rule") is not mistaken for the thing itself.
fn is_anchor(line: &str) -> bool {
    let bare = without_code_spans(line);
    let t = bare.trim();
    if t.is_empty() {
        return false;
    }
    // Terminal art.
    t.chars().any(|c| ('\u{2500}'..='\u{259F}').contains(&c))
        // Nothing but structure: `{`, `},`, `]`, `);`.
        || t.chars().all(|c| "{}[]()<>,;:".contains(c))
        || is_json_member(t)
        || ends_structurally(t)
}

/// A run of 2+ spaces BETWEEN text — column padding, not sentence spacing at the margins.
fn has_interior_padding(line: &str) -> bool {
    let (mut seen_text, mut run) = (false, 0usize);
    for c in line.trim_end().chars() {
        if c == ' ' {
            if seen_text {
                run += 1;
            }
        } else {
            if seen_text && run >= 2 {
                return true;
            }
            run = 0;
            seen_text = true;
        }
    }
    false
}

fn has_leading_indent(line: &str) -> bool {
    !line.trim().is_empty() && line.chars().take_while(|c| *c == ' ' || *c == '\t').count() >= 2
}

/// Corroborating evidence — necessary for every line of a run, sufficient for none.
fn looks_preformatted(line: &str) -> bool {
    is_anchor(line) || has_interior_padding(line) || has_leading_indent(line)
}

/// The `[start, end)` line ranges of `lines` that are pasted terminal art (see the note above).
fn preformatted_runs(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    let mut fenced = false;
    for (i, line) in lines.iter().enumerate() {
        let is_fence = line.trim_start().starts_with("```");
        if is_fence {
            fenced = !fenced;
        }
        // A fenced block is markdown's business and already renders verbatim.
        let member = if fenced || is_fence {
            false
        } else if looks_preformatted(line) {
            true
        } else {
            // A blank line stays inside a run only when art resumes right after it (a box's
            // empty row); otherwise it ends the run.
            line.trim().is_empty()
                && start.is_some()
                && lines.get(i + 1).is_some_and(|n| looks_preformatted(n))
        };
        match (member, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                spans.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        spans.push((s, lines.len()));
    }
    spans.retain(|&(s, e)| {
        let body = lines[s..e].iter().filter(|l| !l.trim().is_empty());
        let (total, anchored) = body.fold((0usize, 0usize), |(t, a), l| {
            (t + 1, a + usize::from(is_anchor(l)))
        });
        total >= 3 && anchored >= 2 && anchored * 2 >= total
    });
    spans
}

/// One piece of a user turn: prose, read as Markdown, or pasted terminal art, kept as typed.
enum Piece {
    Prose(String),
    Art(String),
}

/// A user turn cut into its pieces: one piece of prose when no art is detected in it.
fn user_pieces(text: &str) -> Vec<Piece> {
    let lines: Vec<&str> = text.split('\n').collect();
    let runs = preformatted_runs(&lines);
    if runs.is_empty() {
        return vec![Piece::Prose(text.to_string())];
    }
    let mut pieces = Vec::new();
    let mut prose_from = 0usize;
    let flush = |from: usize, to: usize, pieces: &mut Vec<Piece>| {
        if from < to {
            let prose = lines[from..to].join("\n");
            if !prose.trim().is_empty() {
                pieces.push(Piece::Prose(prose));
            }
        }
    };
    for (s, e) in runs {
        flush(prose_from, s, &mut pieces);
        pieces.push(Piece::Art(lines[s..e].join("\n")));
        prose_from = e;
    }
    flush(prose_from, lines.len(), &mut pieces);
    pieces
}

/// A user turn's body parts: markdown for prose, a verbatim `raw` part for pasted art.
/// A turn with no detected art emits exactly one `md` part — byte-identical to before.
fn user_body_parts(text: &str) -> Vec<Value> {
    user_pieces(text)
        .into_iter()
        .map(|piece| match piece {
            Piece::Prose(prose) => json!({ "p": "md", "h": md_html_user(&prose) }),
            Piece::Art(art) => json!({ "p": "raw", "x": art }),
        })
        .collect()
}

/// The Markdown every card is parsed with, and every label read from a card's source.
const MD_OPTIONS: Options = Options::ENABLE_TABLES.union(Options::ENABLE_STRIKETHROUGH);

/// The words Markdown `src` shows once its card renders it, for a label (#s895): the card's own
/// parse ([`MD_OPTIONS`]), keeping text, code and raw HTML as written (a card shows raw HTML as
/// literal text) and dropping the marks — the `**`, the backticks, a link's target, a heading's
/// `#`, a bullet — so a turn reads in the Turns pane and the sticky strip as its card reads. An
/// ordered item keeps its number, as the card draws it; a picture is `[image]`, as the card's
/// link to it opens. A block opens and ends with a space, so an item's words never run into a
/// list or a fence nested in it; [`label_of`] folds them with the rest.
fn md_plain(src: &str) -> String {
    let mut out = String::new();
    // Each open list's next number, `None` for a bulleted one.
    let mut lists: Vec<Option<u64>> = Vec::new();
    for ev in Parser::new_ext(src, MD_OPTIONS) {
        match ev {
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                out.push_str(&t)
            }
            Event::Start(Tag::List(first)) => {
                out.push(' ');
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                out.push(' ');
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                out.push(' ');
                if let Some(Some(n)) = lists.last_mut() {
                    out.push_str(&format!("{n}. "));
                    *n += 1;
                }
            }
            Event::Start(Tag::Image { .. }) => out.push_str("[image] "),
            Event::SoftBreak
            | Event::HardBreak
            | Event::Rule
            | Event::Start(
                Tag::Paragraph
                | Tag::Heading { .. }
                | Tag::CodeBlock(_)
                | Tag::BlockQuote(_)
                | Tag::Table(_)
                | Tag::TableHead
                | Tag::TableRow
                | Tag::TableCell,
            )
            | Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::Item
                | TagEnd::CodeBlock
                | TagEnd::BlockQuote(_)
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell,
            ) => out.push(' '),
            _ => {}
        }
    }
    out
}

/// The one walk behind every Markdown card. `fence` draws a code block from its language and its
/// body: the page's card ([`fence_html`]), or the code alone for a reader of its words ([`said`]).
fn md_html_inner(src: &str, hard_breaks: bool, fence_html: fn(&str, &str) -> String) -> String {
    let opts = MD_OPTIONS;
    let mut out = String::new();
    // Fenced-code accumulator: (language token, body).
    let mut fence: Option<(String, String)> = None;
    // Table state: are we inside the head row (→ <th>) or the body (→ <td>)?
    let mut in_head = false;
    // Whether each open link and image kept its target (#s108), so a refused one closes the
    // span it opened. An image can sit inside a link, so each kind keeps its own stack.
    let mut links: Vec<bool> = Vec::new();
    let mut images: Vec<bool> = Vec::new();

    for ev in Parser::new_ext(src, opts) {
        // Inside a fence every event is raw text; collect until it closes.
        if let Some((_, body)) = fence.as_mut() {
            match ev {
                Event::Text(t) => {
                    body.push_str(&t);
                    continue;
                }
                Event::End(TagEnd::CodeBlock) => {
                    let (lang, body) = fence.take().expect("fence is Some");
                    out.push_str(&fence_html(&lang, &body));
                    continue;
                }
                _ => continue,
            }
        }
        match ev {
            Event::Start(Tag::Paragraph) => out.push_str("<p>"),
            Event::End(TagEnd::Paragraph) => out.push_str("</p>"),
            Event::Start(Tag::Heading { level, .. }) => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                };
                out.push_str(&format!("<div class=\"md-h{n}\">"));
            }
            Event::End(TagEnd::Heading(_)) => out.push_str("</div>"),
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strikethrough) => out.push_str("<del>"),
            Event::End(TagEnd::Strikethrough) => out.push_str("</del>"),
            Event::Start(Tag::BlockQuote(_)) => out.push_str("<blockquote>"),
            Event::End(TagEnd::BlockQuote(_)) => out.push_str("</blockquote>"),
            Event::Start(Tag::List(Some(n))) => out.push_str(&format!("<ol start=\"{n}\">")),
            Event::Start(Tag::List(None)) => out.push_str("<ul>"),
            Event::End(TagEnd::List(true)) => out.push_str("</ol>"),
            Event::End(TagEnd::List(false)) => out.push_str("</ul>"),
            Event::Start(Tag::Item) => out.push_str("<li>"),
            Event::End(TagEnd::Item) => out.push_str("</li>"),
            Event::Start(Tag::Table(_)) => out.push_str("<table>"),
            Event::End(TagEnd::Table) => out.push_str("</tbody></table>"),
            Event::Start(Tag::TableHead) => {
                in_head = true;
                out.push_str("<thead><tr>");
            }
            Event::End(TagEnd::TableHead) => {
                in_head = false;
                out.push_str("</tr></thead><tbody>");
            }
            Event::Start(Tag::TableRow) => out.push_str("<tr>"),
            Event::End(TagEnd::TableRow) => out.push_str("</tr>"),
            Event::Start(Tag::TableCell) => out.push_str(if in_head { "<th>" } else { "<td>" }),
            Event::End(TagEnd::TableCell) => out.push_str(if in_head { "</th>" } else { "</td>" }),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let live = live_link_target(&dest_url);
                links.push(live);
                out.push_str(&link_open(&dest_url, live, ""));
            }
            Event::End(TagEnd::Link) => out.push_str(link_close(links.pop())),
            // Never emit <img>: a remote src would break "no network".
            Event::Start(Tag::Image { dest_url, .. }) => {
                let live = live_link_target(&dest_url);
                images.push(live);
                out.push_str(&link_open(&dest_url, live, "[image] "));
            }
            Event::End(TagEnd::Image) => out.push_str(link_close(images.pop())),
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                fence = Some((lang, String::new()));
            }
            Event::Code(t) => out.push_str(&format!("<code>{}</code>", esc(&t))),
            Event::Text(t) => out.push_str(&esc(&t)),
            // Raw HTML is shown as literal text, not injected.
            Event::Html(t) | Event::InlineHtml(t) => out.push_str(&esc(&t)),
            Event::SoftBreak => {
                if hard_breaks {
                    out.push_str("<br>");
                } else {
                    out.push(' ');
                }
            }
            Event::HardBreak => out.push_str("<br>"),
            Event::Rule => out.push_str("<hr>"),
            _ => {}
        }
    }
    // An unterminated fence still renders.
    if let Some((lang, body)) = fence {
        out.push_str(&fence_html(&lang, &body));
    }
    out
}

/// A Markdown link's opening tag: a live link that opens in a new tab, or, for a target the
/// page does not open ([`live_link_target`]), a span holding the same words with the target as
/// its title, so the reader can still see where it pointed.
fn link_open(dest: &str, live: bool, lead: &str) -> String {
    if live {
        format!(
            "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">{lead}",
            esc(dest)
        )
    } else {
        format!("<span title=\"{}\">{lead}", esc(dest))
    }
}

/// The tag that closes what [`link_open`] opened.
fn link_close(live: Option<bool>) -> &'static str {
    if live.unwrap_or(true) {
        "</a>"
    } else {
        "</span>"
    }
}

/// Whether a Markdown link or image keeps its target as a live link (#s108). Transcript text is
/// not the reader's own: an agent quoting a web page carries that page's links in, and every
/// page draws it, the monitor's included, whose origin holds the pairing cookie and may make
/// same-origin writes. So a target stays a link only when it names no scheme (a fragment, a
/// relative path) or one of `http`, `https` and `mailto`. `javascript:`, `vbscript:`, `data:`,
/// `file:` and every other scheme (`tel:` and `ssh:` too) are drawn as words. A browser drops
/// ASCII tabs and newlines from a URL and trims leading controls and spaces, so
/// `java&#x09;script:` is `javascript:` to it: a target holding any control character is refused
/// outright rather than parsed. Headless Chrome opened an `about:blank` tab for a clicked
/// `javascript:` link and ran nothing with the page's origin, but that is one browser's
/// behaviour, and these pages are read in iOS Safari and, exported, in any browser.
fn live_link_target(dest: &str) -> bool {
    if dest.chars().any(char::is_control) {
        return false;
    }
    match dest.trim().split_once(':') {
        // A colon after a `/`, `?` or `#` is inside a relative path, a query or a fragment.
        Some((scheme, _)) if !scheme.contains(['/', '?', '#']) => matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto"
        ),
        _ => true,
    }
}

fn proposed_plan_body(text: &str) -> Option<&str> {
    let text = text.trim();
    let inner = text.strip_prefix("<proposed_plan>\n")?;
    let inner = inner.strip_suffix("\n</proposed_plan>")?.trim();
    (!inner.is_empty()).then_some(inner)
}

/// `AskUserQuestion`'s answer, lifted into the same interaction shape Codex's
/// `request_user_input` already renders (#237).
///
/// The client writes the outcome as one sentence — `Your questions have been answered:
/// "<question>"="<choice>".` — so the pairs are parsed out of it.
///
/// The OPTIONS the reader was offered are no longer missing (#255): they live in the call's
/// `input`, and the variant now carries them as `asked`, lifted by the adapter exactly the way
/// `published` is. `asked_section` folds them in beside these answers, with the pick marked.
fn ask_user_question_projection(output: &str) -> Option<Value> {
    let body = output.split_once("answered:")?.1;
    // Walk the `"<question>"="<answer>"` pairs. Splitting on a separator was tried and let the
    // sentence that follows the last pair ("You can now continue…") run into the answer: the
    // quote that CLOSES a value is the only reliable end, so each side is read between quotes.
    let mut rows: Vec<Value> = Vec::new();
    let chars: Vec<char> = body.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '"' {
            i += 1;
            continue;
        }
        let q_start = i + 1;
        let Some(q_end) = (q_start..chars.len()).find(|&k| chars[k] == '"') else {
            break;
        };
        // The pair's hinge: `"="` and nothing else joins a question to its answer.
        if chars.get(q_end + 1) != Some(&'=') || chars.get(q_end + 2) != Some(&'"') {
            i = q_end + 1;
            continue;
        }
        let a_start = q_end + 3;
        let Some(a_end) = (a_start..chars.len()).find(|&k| chars[k] == '"') else {
            break;
        };
        let question: String = chars[q_start..q_end].iter().collect();
        let answer: String = chars[a_start..a_end].iter().collect();
        if !question.trim().is_empty() && !answer.trim().is_empty() {
            rows.push(json!({ "id": question.trim(), "label": answer.trim() }));
        }
        i = a_end + 1;
    }
    Some(json!({
        "kind": "request_user_input",
        "resolved": !rows.is_empty(),
        "answers": rows,
    }))
}

/// #255: what the call OFFERED, folded into the interaction card beside what came back — and
/// #280, what the reader said to each question, in whatever shape they said it.
///
/// The transcript records every question with its header, its multi-select flag and every
/// option's label AND description; the card used to show the first question's text and the
/// labels that were eventually picked. On a two-question call offering three options each, that
/// is 2 of the 8 things the asker wrote, and the options that were DECLINED — where the
/// trade-off is written — never reached the reader at all.
///
/// #280: the reply comes from the question itself (`AskedQuestion::answer`/`notes`, which the
/// adapter reads from the result's structured half), and it says what matching labels never
/// could — see [`reading`]. The owner's report was a two-question call whose second answer was
/// typed rather than picked: nothing ticked, and the words themselves drawn nowhere.
///
/// A record whose questions carry no reply falls back to the rows parsed out of the result's
/// PROSE, where `chosen` is matched per QUESTION and two things make that less obvious than it
/// looks (both measured on a real four-question call):
///
///   - the answer row's `id` is the question text as the RESULT prose carried it, which is
///     TRUNCATED — so a row belongs to the question it is a prefix of, not one that equals it;
///   - a multi-select answer comes back COMMA-JOINED ("okr, dms-mcp-server"), so an option is
///     chosen when it matches the whole answer or any comma-separated part of it.
///
/// That fallback only ticks. The prose cannot be read back in general — a quote the reader typed
/// ends the quoted answer early — so words it failed to match are not trusted to be the reader's.
///
/// Matching per question rather than against every answer also stops an option ticking because
/// a DIFFERENT question happened to be answered with the same word.
fn asked_section(asked: &crate::model::Asked, answers: &[Value]) -> Value {
    let row_for = |question: &str| -> Vec<String> {
        answers
            .iter()
            .find(|a| {
                a.get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .is_some_and(|id| !id.is_empty() && question.starts_with(id))
            })
            .and_then(|a| a.get("label").and_then(Value::as_str))
            .map(|label| {
                let mut parts: Vec<String> =
                    label.split(", ").map(|p| p.trim().to_string()).collect();
                parts.push(label.trim().to_string());
                parts
            })
            .unwrap_or_default()
    };
    let structured = replied(asked);
    Value::Array(
        asked
            .questions
            .iter()
            .map(|q| {
                let (chosen, typed) = if structured {
                    reading(q)
                } else {
                    let picked = row_for(&q.question);
                    let chosen = q
                        .options
                        .iter()
                        .map(|o| picked.iter().any(|p| p == &o.label))
                        .collect();
                    (chosen, String::new())
                };
                let mut row = json!({
                    "header": q.header,
                    "question": q.question,
                    "multi": q.multi_select,
                    "options": q.options.iter().zip(chosen).map(|(o, chosen)| {
                        let mut option = json!({
                            "label": o.label,
                            "description": o.description,
                            "chosen": chosen,
                        });
                        // #282: the asker's drawing for this option, when there is one.
                        if !o.preview.is_empty() {
                            option["preview"] = json!(o.preview);
                        }
                        option
                    }).collect::<Vec<_>>(),
                });
                if let Some(obj) = row.as_object_mut() {
                    if !typed.is_empty() {
                        obj.insert("typed".into(), json!(typed));
                    }
                    if !q.notes.is_empty() {
                        obj.insert("notes".into(), json!(q.notes));
                    }
                }
                row
            })
            .collect(),
    )
}

/// #280: whether the call's questions carry the reader's reply themselves — the structured half
/// of the result was there to read.
fn replied(asked: &crate::model::Asked) -> bool {
    asked
        .questions
        .iter()
        .any(|q| q.answer.is_some() || !q.notes.is_empty())
}

/// #280: which of a question's options its answer names, and what is left over — the reader's
/// OWN words, typed in the client instead of (or, on a multi-select, beside) a pick.
///
/// A single-select answer is ONE string: it is an option's label or it is the reader's words,
/// and it is never split — "Both - ask for …, and …" is a sentence the reader wrote, not the
/// option "Both", and a comma inside it is punctuation. A multi-select answer is the picked labels
/// joined with `", "`, so it is walked label by label (longest first, so a label that itself
/// holds a comma is still one pick); a stretch that names no option is typed words.
fn reading(q: &crate::model::AskedQuestion) -> (Vec<bool>, String) {
    let mut chosen = vec![false; q.options.len()];
    let Some(answer) = q.answer.as_deref().map(str::trim).filter(|a| !a.is_empty()) else {
        return (chosen, String::new());
    };
    if let Some(i) = q.options.iter().position(|o| o.label == answer) {
        chosen[i] = true;
        return (chosen, String::new());
    }
    if !q.multi_select {
        return (chosen, answer.to_string());
    }
    let mut labels: Vec<(usize, &str)> = q
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| (i, o.label.as_str()))
        .filter(|(_, l)| !l.is_empty())
        .collect();
    labels.sort_by_key(|(_, l)| std::cmp::Reverse(l.len()));
    let mut typed: Vec<&str> = Vec::new();
    let mut rest = answer;
    loop {
        let whole = |l: &str| rest.len() == l.len() || rest[l.len()..].starts_with(", ");
        let taken = match labels.iter().find(|(_, l)| rest.starts_with(l) && whole(l)) {
            Some(&(i, l)) => {
                chosen[i] = true;
                l.len()
            }
            None => {
                let end = rest.find(", ").unwrap_or(rest.len());
                typed.push(rest[..end].trim());
                end
            }
        };
        match rest[taken..].strip_prefix(", ") {
            Some(next) => rest = next,
            None => break,
        }
    }
    typed.retain(|t| !t.is_empty());
    (chosen, typed.join(", "))
}

/// #281: why an interaction call came back without an answer, in the card's words' terms:
/// `why` is `timeout` (with the `seconds` the client waited), `declined`, `failed`, or `none` when
/// the result says nothing the adapter could name. #s684: `discuss` when the reader chose to discuss
/// the questions instead, and a decline carries `said`, the reader's own words, when they wrote any.
fn unanswered_json(why: Option<crate::model::Unanswered>, said: Option<&str>) -> Value {
    use crate::model::Unanswered;
    match why {
        Some(Unanswered::TimedOut { after_ms }) => {
            json!({ "why": "timeout", "seconds": (after_ms + 500) / 1000 })
        }
        Some(Unanswered::Declined) => match said {
            Some(said) => json!({ "why": "declined", "said": said }),
            None => json!({ "why": "declined" }),
        },
        Some(Unanswered::Discussed) => json!({ "why": "discuss" }),
        Some(Unanswered::Failed) => json!({ "why": "failed" }),
        None => json!({ "why": "none" }),
    }
}

fn request_user_input_projection(output: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(output.trim()).ok()?;
    let answers = value.get("answers")?.as_object()?;
    let rows = answers
        .iter()
        .flat_map(|(id, answer)| {
            answer
                .get("answers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(move |value| {
                    value
                        .as_str()
                        .map(|label| json!({ "id": id, "label": label }))
                })
        })
        .collect::<Vec<_>>();
    Some(json!({
        "kind": "request_user_input",
        "resolved": !rows.is_empty(),
        "answers": rows,
    }))
}

fn fence_html(lang: &str, body: &str) -> String {
    let token = lang.split_whitespace().next().unwrap_or("");
    if token.eq_ignore_ascii_case("mermaid") {
        return format!(
            "<div class=\"fence mermaid-fence\" data-mermaid><div class=\"fence-h\">\
             <span class=\"fence-lang\">mermaid</span>\
             <button class=\"mermaid-source\" type=\"button\" aria-pressed=\"false\">source</button>\
             <button class=\"cpy\" type=\"button\">copy</button></div>\
             <div class=\"mermaid-diagram\" role=\"img\" aria-label=\"Mermaid diagram\" aria-busy=\"true\"></div>\
             <p class=\"mermaid-error\" role=\"status\" hidden></p>\
             <pre hidden><code>{}</code></pre></div>",
            esc(body.trim_end_matches('\n'))
        );
    }
    let code = highlight_lines(body.trim_end_matches('\n'), token).join("\n");
    let label = if token.is_empty() { "code" } else { token };
    format!(
        "<div class=\"fence\"><div class=\"fence-h\"><span class=\"fence-lang\">{}</span>\
         <button class=\"cpy\">copy</button></div><pre><code>{code}</code></pre></div>",
        esc(label)
    )
}

// ── block → JSON ─────────────────────────────────────────────────────────

/// The presentation kind driving `data-kind` (and the renderer's header shape) — the fine
/// projection of the one shared classification (`model::BlockKind`, M13): `think`/`act`
/// split, `tool` for a bare result.
fn html_kind(b: &Block) -> &'static str {
    crate::model::block_kind(b).html()
}

/// Is this block rendered as a collapsible fold? User prose and assistant prose
/// are always-open cards; everything else folds.
fn is_fold(b: &Block) -> bool {
    crate::model::foldable(b)
}

/// A prompt's words for the Turns pane and the sticky strip, which [`label_of`] cuts to each one's
/// width: a pasted block (#s79, the fence the adapter writes for the client's `<pasted_content>`)
/// is one `[pasted]` there, never its fence or its lines — what the person TYPED names the turn —
/// and the rest reads as its card renders it ([`md_plain`], #s895). A reply is named by its
/// response, else the quote it answers, as written: the card shows a selection literally.
fn prompt_words(text: &str, reply: Option<&ReplyContext>) -> String {
    if let Some(item) = reply.and_then(|context| context.items.first()) {
        let response = match &item.response {
            Some(ReplyResponse::Comment { text } | ReplyResponse::FollowingText { text }) => {
                text.as_str()
            }
            None => "",
        };
        return if response.trim().is_empty() {
            item.quote.clone()
        } else {
            response.to_string()
        };
    }
    if !text.contains("pasted") {
        return md_plain(text);
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        match fence {
            Some(f) if line == f => fence = None,
            Some(_) => {}
            None => match line.strip_suffix("pasted") {
                Some(f) if f.len() >= 3 && f.chars().all(|c| c == '`') => {
                    fence = Some(f);
                    // A paragraph of its own, as the fence it stands for interrupts the lines
                    // around it.
                    kept.extend(["", PASTED, ""]);
                }
                _ => kept.push(line),
            },
        }
    }
    md_plain(&kept.join("\n")).replace(PASTED, "[pasted]")
}

/// Where a paste stood, through the parse: a character nobody types (Unicode's private use), so
/// no Markdown reads it — not a link definition named `pasted`, not the person's own fence around
/// the paste, where an escape would show its backslashes — and it becomes `[pasted]` after.
const PASTED: &str = "\u{E000}";

/// The label of a prompt of pictures alone (#s617): `[image]`, or `[N images]`.
fn images_label(n: usize) -> String {
    if n == 1 {
        "[image]".to_string()
    } else {
        format!("[{n} images]")
    }
}

/// The Turns-pane label of another session's message (#s79): its sender, then the message as its
/// card reads ([`md_plain`], #s895) — unless the message already opens with the sender's name, as
/// these agents' do ("skua-HD here: …", or `**skua-HD**` in bold), when the name is not said
/// twice. Its words, which [`label_of`] cuts to each place's width.
fn peer_words(from: &str, text: &str) -> String {
    let text = md_plain(text);
    if text.trim_start().starts_with(from) {
        text
    } else {
        format!("{from}: {text}")
    }
}

/// What a relayed message says of itself, for its card's head (#s890): each field the envelope
/// gave, under the envelope's own names. What was typed (the envelope) stays in the transcript.
fn relay_json(r: &Relay) -> Value {
    let mut o = Map::new();
    for (k, v) in [
        ("box", &r.from_box),
        ("to", &r.to),
        ("via", &r.via),
        ("id", &r.id),
        ("task", &r.task),
        ("note", &r.note),
        ("reply", &r.reply),
    ] {
        if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
            o.insert(k.into(), json!(v));
        }
    }
    Value::Object(o)
}

fn label_of(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return one;
    }
    let cut: String = one.chars().take(max).collect();
    format!("{cut}…")
}

fn chip(text: impl Into<String>) -> Value {
    json!({ "x": text.into() })
}

fn chip_class(class: &str, text: impl Into<String>) -> Value {
    json!({ "c": class, "x": text.into() })
}

fn push_chip(head: &mut Map<String, Value>, value: Value) {
    head.entry("chips".to_string())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("chips is always an array")
        .push(value);
}

/// How a call or a background command ended, and its time: one chip, in the failure colour when
/// it failed.
fn push_execution(head: &mut Map<String, Value>, execution: &crate::model::ToolExecution) {
    let summary = tool_execution_summary(execution);
    if summary.is_empty() {
        return;
    }
    let chip = if tool_execution_failed(execution) {
        chip_class("fail", summary)
    } else {
        chip(summary)
    };
    push_chip(head, chip);
}

/// Split `text` into `{p:"pre"}` (bounded preview + hidden tail) body parts.
/// Strip ANSI SGR escapes. `/context`'s stdout is terminal art, and the escapes are noise in
/// every surface that is not a terminal.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI … final byte in @-~; anything shorter is malformed and dropped with it.
            for f in chars.by_ref() {
                if ('\x40'..='\x7e').contains(&f) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `/context`'s output as STRUCTURE: the model, the totals, and one row per category.
///
/// The terminal draws a grid of block glyphs on the left and the facts beside it on the right,
/// so each line is `<grid…>   <fact>` — the grid is a picture of the same numbers the facts
/// state, and only the facts survive here. A page can draw its own bar, which is the point.
///
/// Returns `None` when nothing recognisable is found, so an output shape this does not know
/// falls back to being shown verbatim. A client that changes this report should degrade to
/// "unstyled", never to "missing".
fn context_report(output: &[String]) -> Option<Value> {
    /// The block glyphs the grid is drawn from — dropped wherever they lead a line.
    const GRID: [char; 4] = ['\u{26c1}', '\u{26c0}', '\u{26f6}', '\u{26dd}'];
    let text = output
        .iter()
        .map(|c| strip_ansi(c))
        .collect::<Vec<_>>()
        .join("\n");
    let mut model = String::new();
    let mut totals = String::new();
    let mut rows: Vec<Value> = Vec::new();
    let mut extras: Vec<Value> = Vec::new();
    for raw in text.lines() {
        // Drop the grid: a leading run of block glyphs and the spaces between them.
        let fact = raw
            .trim_start_matches(|c: char| GRID.contains(&c) || c == ' ')
            .trim();
        if fact.is_empty() {
            continue;
        }
        // `99.2k/1m tokens (10%)` — the one line that states the whole budget.
        if totals.is_empty() && fact.contains('/') && fact.contains("tokens") && fact.contains('%')
        {
            totals = fact.to_string();
            continue;
        }
        // The markdown twin, when that is what was captured instead.
        if let Some(rest) = fact.strip_prefix("**Tokens:**") {
            totals = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = fact.strip_prefix("**Model:**") {
            model = rest.trim().to_string();
            continue;
        }
        // `System prompt: 4.9k tokens (0.5%)`, and `Free space: 867.1k (86.7%)` without the word.
        if let Some((label, value)) = fact.split_once(": ") {
            let value = value.trim();
            if value.ends_with(')') && value.contains('(') {
                if let Some((amount, pct)) = value.rsplit_once('(') {
                    let amount = amount.trim().trim_end_matches("tokens").trim();
                    let pct = pct.trim_end_matches(')').trim();
                    if !amount.is_empty() && pct.ends_with('%') {
                        rows.push(
                            json!({ "label": label.trim(), "tokens": amount, "percent": pct }),
                        );
                        continue;
                    }
                }
            }
            // `Auto-compact window: 1m tokens` and friends: a fact with no share of the bar.
            if !value.is_empty() && !label.starts_with('/') {
                extras.push(json!({ "label": label.trim(), "value": value }));
                continue;
            }
        }
        // The model is the first line naming a context window, before any category.
        if model.is_empty() && rows.is_empty() && fact.contains("context)") {
            model = fact.to_string();
        }
    }
    if totals.is_empty() && rows.is_empty() {
        return None;
    }
    Some(json!({ "p": "ctx", "model": model, "totals": totals, "rows": rows, "extras": extras }))
}

fn pre_part(text: &str) -> Value {
    json!({ "p": "pre", "x": text, "cap": OUTPUT_PREVIEW })
}

/// What folds under an agent-accounts notice's headline (#s754): its notes as prose, each quote
/// verbatim under a line saying whose words they were, and its asks as a numbered list, so a page
/// that draws a fold's parts shows the whole notice. The notice's own words are the tool's
/// Markdown; a quote is a person's, never read as Markdown.
fn notice_body_parts(n: &Notice) -> Vec<Value> {
    let mut out = Vec::new();
    // Notes and asks are plain lines, never Markdown: a note may quote a command, and `rm *.log
    // *.tmp` must not turn italic, nor a note opening `1. ` into a list. Only the backticks the
    // writer puts around a command are drawn, as code.
    if !n.notes.is_empty() {
        let html: String = n
            .notes
            .iter()
            .map(|t| format!("<p>{}</p>", notice_line_html(t)))
            .collect();
        out.push(json!({ "p": "md", "h": html }));
    }
    for q in &n.quotes {
        let whose = match q.of.as_str() {
            "draft" => "A draft a person had typed, unsent:",
            "answering" => "The prompt the session was answering:",
            _ => "Quoted:",
        };
        out.push(json!({ "p": "md", "h": md_html(whose) }));
        out.push(pre_part(&q.text));
    }
    if !n.asks.is_empty() {
        let items: String = n
            .asks
            .iter()
            .map(|a| format!("<li>{}</li>", notice_line_html(a)))
            .collect();
        out.push(json!({ "p": "md", "h": format!("<ol>{items}</ol>") }));
    }
    out
}

/// One plain line of a notice as HTML: escaped, with each pair of backticks drawn as code. An
/// odd backtick leaves the line as it is.
fn notice_line_html(t: &str) -> String {
    let pieces: Vec<&str> = t.split('`').collect();
    if pieces.len().is_multiple_of(2) {
        return esc(t);
    }
    pieces
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i % 2 == 1 {
                format!("<code>{}</code>", esc(p))
            } else {
                esc(p)
            }
        })
        .collect()
}

/// Numbered, syntax-highlighted source rows (`Write` bodies, `Read` output).
fn numbered_part(content: &str, token: &str, cap: usize) -> Value {
    let html = highlight_lines(content, token);
    let rows: Vec<Value> = html
        .iter()
        .enumerate()
        .map(|(i, h)| json!([i + 1, h]))
        .collect();
    json!({ "p": "num", "rows": rows, "cap": cap })
}

/// Diff rows for an Edit, as `[tag, num|null, text]` triples for the JS renderer. Delegates
/// the classification + line-numbering to the shared [`diff_row_groups`] (the same
/// logic the TUI renders), so real-file-line-number (patch) vs local-numbering (fallback)
/// behavior can't drift between the two presenters. The gutter grouping is a TUI concern —
/// here the groups are simply flattened.
/// A change's `+N` / `−N` head chips, each only when non-zero.
fn change_chips(adds: usize, dels: usize) -> Vec<Value> {
    let mut chips = Vec::new();
    if adds > 0 {
        chips.push(chip_class("add", format!("+{adds}")));
    }
    if dels > 0 {
        chips.push(chip_class("del", format!("−{dels}")));
    }
    chips
}

fn diff_part(b: &Block) -> Option<(Value, usize, usize)> {
    let Block::ToolUse { diffs, patch, .. } = b else {
        return None;
    };
    let mut rows: Vec<Value> = Vec::new();
    let (mut adds, mut dels) = (0usize, 0usize);
    for row in diff_row_groups(diffs, patch.as_deref())
        .into_iter()
        .flat_map(|g| g.rows)
    {
        let tag = match row.kind {
            DiffKind::Ctx => "ctx",
            DiffKind::Add => {
                adds += 1;
                "add"
            }
            DiffKind::Del => {
                dels += 1;
                "del"
            }
        };
        // `num` is a number for context/adds (and old-side deletions from a patch), or
        // null for a fallback deletion — `json!(Option)` serializes exactly that.
        rows.push(json!([tag, row.num, row.text]));
    }
    if rows.is_empty() {
        return None;
    }
    Some((
        json!({ "p": "diff", "rows": rows, "cap": DIFF_PREVIEW }),
        adds,
        dels,
    ))
}

/// The same rows, for ONE FILE of a Bash command's edit diff (#263). `diff_part` reads the
/// whole patch off the block, which is right for an Edit (one file) and wrong for a
/// `bashEditDiff` (up to five, plus the names of any beyond the cap). A file the transcript
/// named but recorded no hunks for comes back `None` — there is nothing to draw but the name,
/// which the note beside it carries.
fn diff_part_of(hunks: &[crate::model::Hunk]) -> Option<(Value, usize, usize)> {
    let mut rows: Vec<Value> = Vec::new();
    let (mut adds, mut dels) = (0usize, 0usize);
    for row in diff_row_groups(&[], Some(hunks))
        .into_iter()
        .flat_map(|g| g.rows)
    {
        let tag = match row.kind {
            DiffKind::Ctx => "ctx",
            DiffKind::Add => {
                adds += 1;
                "add"
            }
            DiffKind::Del => {
                dels += 1;
                "del"
            }
        };
        rows.push(json!([tag, row.num, row.text]));
    }
    if rows.is_empty() {
        return None;
    }
    Some((
        json!({ "p": "diff", "rows": rows, "cap": DIFF_PREVIEW }),
        adds,
        dels,
    ))
}

/// Split hunks into runs that share a file (#263) — `bashEditDiff` emits them file by file, so
/// a run is contiguous, and an Edit's hunks all carry `None` and come back as one run.
fn hunks_by_file(hunks: &[crate::model::Hunk]) -> Vec<&[crate::model::Hunk]> {
    let mut runs: Vec<&[crate::model::Hunk]> = Vec::new();
    let mut start = 0;
    for i in 1..hunks.len() {
        if hunks[i].file != hunks[start].file {
            runs.push(&hunks[start..i]);
            start = i;
        }
    }
    if !hunks.is_empty() {
        runs.push(&hunks[start..]);
    }
    runs
}

/// Resolve a tool target to an absolute path the way the TUI's
/// `resolve_target_path` does (`~/` → `$HOME`, relative → joined onto `cwd` — the block's
/// own recorded cwd, #173), for the header's `file://` "open" link. `None` when it can't be
/// made absolute (no cwd and a relative target). Existence is **not** required — the
/// export may be opened later or on another machine, and a stale `file://` link
/// simply fails; the browser can't reveal-in-Finder regardless.
/// A path this page OFFERS, stamped: the routes act only on paths this server rendered a link
/// to, so a token holder cannot name a file the page never showed (`html_export::sig`). Unsigned
/// when there is no key — the link then falls to copying the path, which acts on nothing.
///
/// Two stamps for two capabilities. `sig` reveals the path in the file manager and is always
/// minted: it hands over no bytes, and on a page that renders nothing inline it is the only thing
/// a click can do. `fsig` renders the bytes, and exists only for a path the render policy allows —
/// not stamping IS the restriction.
///
/// A file the transcript HANDED to the reader (`handed`, #374) carries a `Cap::Handed` stamp in
/// `fsig` instead: the page asks `/file` for it the same way, and the route serves it wherever it
/// lives, since sending it to the reader is the intent the allowlist and containment stand in for.
/// A file the session created itself (#s1138) carries a `Cap::Created` stamp, served the same way.
fn offered_path(abs: &str, given: Given) -> Map<String, Value> {
    let mut offer = Map::new();
    if let Some(s) = sig::sign(sig::Cap::Reveal, abs) {
        offer.insert("sig".into(), json!(s));
    }
    if let Some(s) = file_stamp(abs, given) {
        offer.insert("fsig".into(), json!(s));
    }
    offer.insert("path".into(), json!(abs));
    offer
}

/// How a transcript came by a file it offers, which decides its bytes stamp.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Given {
    /// Only named: a `Cap::File` stamp, where the render policy allows it.
    Mentioned,
    /// Sent to the reader, or attached by them (#374): `Cap::Handed`.
    Handed,
    /// Created whole by the session: its own `Write` (#s1138), or a file its Codex patch added
    /// (#s1139): `Cap::Created`.
    Created,
}

impl Given {
    fn handed(handed: bool) -> Self {
        if handed {
            Given::Handed
        } else {
            Given::Mentioned
        }
    }
}

/// The stamp that lets a page read `abs`'s bytes, if any: `Cap::Handed` or `Cap::Created` for a
/// file handed over (every policy but `never`), else `Cap::File` where the render policy allows it.
fn file_stamp(abs: &str, given: Given) -> Option<String> {
    let cap = match given {
        Given::Mentioned => {
            return sig::may_render(abs)
                .then(|| sig::sign(sig::Cap::File, abs))
                .flatten()
        }
        Given::Handed => sig::Cap::Handed,
        Given::Created => sig::Cap::Created,
    };
    sig::may_hand().then(|| sig::sign(cap, abs)).flatten()
}

fn resolve_abs(cwd: &str, target: &str) -> Option<String> {
    if let Some(rest) = target.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok()) {
            return Some(format!("{}/{rest}", home.trim_end_matches('/')));
        }
    }
    if target.starts_with('/') {
        return Some(target.to_string());
    }
    if cwd.is_empty() {
        return None;
    }
    Some(format!("{}/{target}", cwd.trim_end_matches('/')))
}

/// Emitter state: monotonic ids so every block deep-links (`#b7` / `#t3`).
struct Emitter<'a> {
    fold: &'a FoldPolicy,
    /// Session cwd — resolves relative tool targets to absolute `file://` links.
    cwd: &'a str,
    /// Emit reveal-in-Finder path links on file tools? Only for served `--html`
    /// (a `--dump-html` file is shared and its abs paths don't port).
    reveal: bool,
    /// Emit cross-agent navigation links (`child: "?session=<id>"`) on spawn/completion
    /// blocks? True for the multi-file modes (`--dump-all-html`, served) where each agent
    /// has its own stream to navigate to; false for the single-file `--dump-html`.
    linked: bool,
    /// Materialize embedded attachments into `<bundle>/assets/` and link the block to the
    /// written file? Set only for the offline `--dump-all-html` bundle (portable + offline
    /// downloadable); `None` for served (`reveal` Blob/data-URI) and single-file exports.
    assets: Option<&'a mut AssetSink>,
    /// The transcript these blocks came from — the source for loading a `Deferred` attachment's
    /// bytes on demand (once, when the block is emitted), instead of holding them resident.
    /// `None` when no loading is needed (a portable `--dump-html` shows the name only) or in a
    /// unit test with no backing file.
    transcript: Option<&'a Transcript>,
    next_block: crate::model::BlockIndex,
    turn: usize,
    /// The sidebar rows, in emit order — see [`SideEntry`].
    turns: Vec<SideEntry>,
    /// How many images follow the block being emitted, for a prompt of pictures alone (#s617),
    /// whose label names them. Set by `render_blocks`, which sees the blocks after it: a prompt and
    /// its images come from one transcript line, so they are always in one range.
    images_after: usize,
}

/// One sidebar row: a user turn, or (since #108) a compaction **epoch tick**. A session
/// that compacted fifteen times reads as fifteen chapters instead of one flat turn list,
/// which is the whole reason to surface the boundary at all.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct SideEntry {
    /// The anchor to scroll to — `t<N>` for a turn, `b<N>` for an epoch.
    pub id: String,
    /// The row's text.
    pub label: String,
    /// An epoch tick rather than a turn (styled as a seam; not numbered).
    pub epoch: bool,
    /// A notice's tick (#s754): a seam too, with the tool's glyph.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub notice: bool,
}

impl SideEntry {
    fn turn(id: String, label: String) -> Self {
        Self {
            id,
            label,
            epoch: false,
            notice: false,
        }
    }
    fn epoch(id: String, label: String) -> Self {
        Self {
            id,
            label,
            epoch: true,
            notice: false,
        }
    }
    fn notice(id: String, label: String) -> Self {
        Self {
            id,
            label,
            epoch: false,
            notice: true,
        }
    }
}

impl Emitter<'_> {
    fn block_id(&mut self) -> String {
        self.next_block += 1;
        format!("b{}", self.next_block)
    }

    /// Load a `Deferred` attachment's bytes from the transcript on demand — returns `None` for a
    /// path-only (`None`) locator, a missing transcript, or a read/miss. The returned value is
    /// owned and dropped by the caller after it's embedded, so nothing stays resident.
    fn load_attachment(&self, content: &AttachmentContent) -> Option<LoadedAttachment> {
        // #193: the locator travels whole — the span hint rides along, so an elided value
        // loads by direct seek and everything else by the ordinal walk.
        self.transcript?.load_attachment(content).ok().flatten()
    }

    /// What a page draws of a relayed message besides the words (#s272). Its pictures are the
    /// image attachments after it, offered as a prompt's are.
    fn inbox_json(&self, inbox: &Inbox) -> Value {
        let mut o = Map::new();
        o.insert("from".into(), json!(inbox.from));
        for (k, v) in [
            ("via", &inbox.via),
            ("kind", &inbox.kind),
            ("at", &inbox.at),
            ("to", &inbox.to),
            ("task", &inbox.task),
            ("guess", &inbox.guess),
        ] {
            if let Some(v) = v {
                o.insert(k.into(), json!(v));
            }
        }
        if !inbox.about.is_empty() {
            o.insert("about".into(), json!(inbox.about));
        }
        if let Some(q) = &inbox.reply_to {
            o.insert("reply_to".into(), json!(q));
        }
        if !inbox.instructions.is_empty() {
            o.insert("do".into(), json!(inbox.instructions));
        }
        Value::Object(o)
    }

    /// One block → its JSON object, recursing into a turn's absorbed tool calls.
    fn block(&mut self, b: &Block, ts: Option<f64>, turn_secs: Option<u64>) -> Value {
        let kind = html_kind(b);
        let mut o = Map::new();
        o.insert("t".into(), json!("block"));
        o.insert("kind".into(), json!(kind));
        if is_fold(b) {
            o.insert("fold".into(), json!(true));
            o.insert("open".into(), json!(u8::from(!self.fold.collapses(b))));
        }

        let mut head = Map::new();
        let mut body: Vec<Value> = Vec::new();

        match b {
            Block::UserText(text) | Block::UserReply { text, .. } => {
                let reply = match b {
                    Block::UserReply { context, .. } => Some(context),
                    _ => None,
                };
                self.turn += 1;
                let id = format!("t{}", self.turn);
                let words = match self.images_after {
                    // #s617: pictures alone are named by how many, as a paste is `[pasted]`.
                    n if n > 0 && text.trim().is_empty() => images_label(n),
                    _ => prompt_words(text, reply),
                };
                let (side, full) = (label_of(&words, 46), label_of(&words, 80));
                self.turns.push(SideEntry::turn(id.clone(), side));
                o.insert("id".into(), json!(id));
                o.insert("turn".into(), json!(self.turn));
                o.insert("label".into(), json!(full));
                // The turn's SOURCE, verbatim, beside its rendered parts: the page offers a
                // "show as raw" toggle (globally or for one turn), and markdown rendering is
                // lossy — collapsed padding and stripped indentation cannot be recovered from
                // the HTML. The detector above catches art it is sure about; this is the
                // reader's own escape hatch for everything it deliberately let through.
                // Measured at 0.73% of a large session's record stream — the whole of the
                // user's typing is a rounding error beside its tool output.
                o.insert("src".into(), json!(text));
                body.extend(user_body_parts(text));
                if let Block::UserReply { context, .. } = b {
                    o.insert("reply_context".into(), json!(context));
                }
            }
            // A relayed message from the person, verified (#s272): their turn like any prompt —
            // the same id, label, source and body, drawn from their words alone — plus `inbox`,
            // what the relay wrote beside them, which both pages draw as the card's chips, a
            // quote, the pictures and the relay's instructions folded away.
            Block::UserInbox { text, inbox } => {
                self.turn += 1;
                let id = format!("t{}", self.turn);
                let words = prompt_words(text, None);
                self.turns
                    .push(SideEntry::turn(id.clone(), label_of(&words, 46)));
                o.insert("id".into(), json!(id));
                o.insert("turn".into(), json!(self.turn));
                o.insert("label".into(), json!(label_of(&words, 80)));
                // No `src`: what was typed is the element, not these words, so the card offers no
                // "show as typed" (the paste is in the transcript).
                body.extend(user_body_parts(text));
                o.insert("inbox".into(), self.inbox_json(inbox));
            }
            // Another session's message (#s79): it opens a turn as a prompt does — the Turns pane
            // and the sticky strip list it, labelled with its sender — but its kind is `peer`, so
            // nothing that means "what the person typed" (the `u:` class, the right-hand bubble)
            // claims it. The body is the message alone, rendered as Markdown like a reply.
            Block::PeerText {
                from,
                mode,
                text,
                relay,
                ..
            } => {
                self.turn += 1;
                let id = format!("t{}", self.turn);
                let words = peer_words(from, text);
                self.turns
                    .push(SideEntry::turn(id.clone(), label_of(&words, 46)));
                o.insert("id".into(), json!(id));
                o.insert("turn".into(), json!(self.turn));
                o.insert("label".into(), json!(label_of(&words, 80)));
                o.insert("src".into(), json!(text));
                head.insert("from".into(), json!(from));
                if let Some(m) = mode {
                    head.insert("mode".into(), json!(m));
                }
                // #s890: a message agent-monitor relay typed says where it came from and where the
                // note that proves it is; the card shows both. What was typed is the envelope, kept
                // in the transcript, so it is not repeated here.
                if let Some(r) = relay {
                    head.insert("relay".into(), relay_json(r));
                }
                body.push(json!({ "p": "md", "h": md_html(text) }));
            }
            // A sub-agent spawn (kind "agent") — a fold whose header names the agent
            // and whose body carries the prompt, agent id, and result. Full drill-down
            // (child sections, `↓ Children`, hash routing) is a later stage; this makes
            // the spawn render as an ordinary agent-hued fold for now.
            Block::SubAgent(sa) => {
                o.insert("id".into(), json!(self.block_id()));
                head.insert("badge".into(), json!("Agent"));
                head.insert(
                    "preview".into(),
                    json!(format!("{}: {}", sa.agent_type, sa.description)),
                );
                head.insert("chips".into(), json!([chip(spawn_chip(sa))]));
                // Cross-agent navigation: link the spawn to the child's own stream.
                if self.linked && !sa.agent_id.is_empty() {
                    head.insert("child".into(), json!(format!("?session={}", sa.agent_id)));
                    head.insert("child_id".into(), json!(sa.agent_id));
                }
                if !sa.prompt.trim().is_empty() {
                    body.push(json!({ "p": "md", "h": md_html(&sa.prompt) }));
                }
                if !sa.agent_id.is_empty() {
                    body.push(json!({ "p": "note", "x": format!("⏺ {}   {}", sa.agent_id, sa.agent_type) }));
                }
                if let Some(r) = &sa.result {
                    body.push(json!({ "p": "md", "h": md_html(r) }));
                }
            }
            // A sub-agent completion event (kind "agent") — the "different message later"
            // paired with the "launched" spawn above. Header names the agent + the done
            // verb; body carries the returned result.
            Block::AgentDone {
                agent_id,
                agent_type,
                description,
                status,
                result,
            } => {
                o.insert("id".into(), json!(self.block_id()));
                head.insert("badge".into(), json!("Agent"));
                let preview = if agent_type.is_empty() {
                    description.clone()
                } else {
                    format!("{agent_type}: {description}")
                };
                head.insert("preview".into(), json!(preview));
                head.insert("chips".into(), json!([chip(status.done_verb())]));
                // Cross-agent navigation: link the completion to the agent's own stream.
                if self.linked && !agent_id.is_empty() {
                    head.insert("child".into(), json!(format!("?session={agent_id}")));
                    head.insert("child_id".into(), json!(agent_id));
                }
                // The agent id — so the reader can find the finished agent's transcript
                // (navigable via `child` above in multi-file mode; the id shows either way).
                if !agent_id.is_empty() {
                    body.push(json!({ "p": "note", "x": format!("⏺ {agent_id}   {agent_type}") }));
                }
                if let Some(r) = result {
                    body.push(json!({ "p": "md", "h": md_html(r) }));
                }
            }
            Block::AssistantText(text) => {
                o.insert("id".into(), json!(self.block_id()));
                let rendered = if let Some(plan) = proposed_plan_body(text) {
                    head.insert("presentation".into(), json!("proposed_plan"));
                    plan
                } else {
                    text
                };
                body.push(json!({ "p": "md", "h": md_html(rendered) }));
            }
            // #s305: a reply the person cut off mid-stream is drawn as the prose it is, then a
            // note saying it stopped there — both pages already draw a `note` part, quietly, as
            // the line under a call.
            Block::AssistantCutOff(text) => {
                o.insert("id".into(), json!(self.block_id()));
                body.push(json!({ "p": "md", "h": md_html(text) }));
                body.push(json!({ "p": "note", "x": crate::model::CUT_OFF_NOTE }));
            }
            Block::AssistantMessage {
                text,
                phase,
                inferred,
            } => {
                o.insert("id".into(), json!(self.block_id()));
                o.insert(
                    "phase".into(),
                    json!(match phase {
                        AssistantPhase::Commentary => "commentary",
                        AssistantPhase::Final => "final",
                    }),
                );
                // The phase is data for whoever wants it; `phaseInferred` says whether it was
                // STATED by the transcript. Only a stated phase may change how the prose looks
                // (`.ablock.phase-*` in export.css) — see `Block::AssistantMessage`.
                if *inferred {
                    o.insert("phaseInferred".into(), json!(true));
                }
                let rendered = if let Some(plan) = proposed_plan_body(text) {
                    head.insert("presentation".into(), json!("proposed_plan"));
                    plan
                } else {
                    text
                };
                body.push(json!({ "p": "md", "h": md_html(rendered) }));
            }
            // A dim, always-open `⧗ queued: …` marker (kind "queue") — an in-flight
            // mid-turn prompt not yet picked up. Not a turn (no sidebar entry). The
            // `⧗ queued:` affordance + dim styling come from `.kind-queue` in the CSS.
            Block::QueueEvent { text } => {
                o.insert("id".into(), json!(self.block_id()));
                body.push(json!({ "p": "md", "h": md_html(text) }));
            }
            // A surfaced attachment (kind "attachment") — an always-open card naming the
            // file, with a download (embedded content) or reveal (path-only) affordance.
            // On a portable exported page (`--dump-html`, `reveal == false`) only the
            // name shows; the served `--html` page also gets the path/content to act on.
            Block::Attachment(a) => {
                o.insert("id".into(), json!(self.block_id()));
                let downloadable = matches!(a.content, AttachmentContent::Deferred { .. });
                head.insert("att_kind".into(), json!(a.kind.as_str()));
                head.insert("att_name".into(), json!(a.name.clone()));
                head.insert("att_dl".into(), json!(downloadable));
                // #261: the size the transcript recorded, as the same `chips` the tool heads
                // use — so both pages show it through the head module they already share
                // rather than each growing a rule for attachments.
                if let Some(n) = a.lines {
                    head.insert("chips".into(), json!([chip(format!("{n} lines"))]));
                }
                // Only a served page (`--html`, `reveal == true`) gets the payload/path
                // to act on; a portable `--dump-html` export shows the name alone. The
                // JS downloads embedded content via a Blob (text) or a `data:` URI
                // (image) — no server endpoint needed — and reveals a path via `/__reveal`.
                // The bytes are loaded from the transcript here, at emit time (once per
                // attachment), embedded, and dropped — never held resident.
                if self.reveal {
                    if let Some(p) = &a.path {
                        // Signed like a tool header's path: the routes act only on what was
                        // offered, and an attachment's path is offered the same way. Two
                        // stamps, because they permit different things — `att_sig` reveals it
                        // in the file manager, `att_fsig` renders its bytes in the page, and
                        // only the second answers to the render policy.
                        //
                        // #374: a file the USER attached (the adapter says which) is handed over,
                        // so its bytes stamp is `Cap::Handed`, honoured wherever the file lives.
                        if let Some(s) = sig::sign(sig::Cap::Reveal, p) {
                            head.insert("att_sig".into(), json!(s));
                        }
                        let handed = self
                            .transcript
                            .is_some_and(|t| crate::adapter(t.agent()).hands_over(a));
                        if let Some(s) = file_stamp(p, Given::handed(handed)) {
                            head.insert("att_fsig".into(), json!(s));
                        }
                        head.insert("att_path".into(), json!(p));
                    }
                    match self.load_attachment(&a.content) {
                        Some(LoadedAttachment::Text(t)) => {
                            head.insert("att_text".into(), json!(t));
                        }
                        Some(LoadedAttachment::Base64 { mime, b64 }) => {
                            head.insert(
                                "att_datauri".into(),
                                json!(format!("data:{mime};base64,{b64}")),
                            );
                        }
                        None => {}
                    }
                } else if let Some(loaded) = self.load_attachment(&a.content) {
                    if let Some(sink) = self.assets.as_deref_mut() {
                        // Offline bundle: write the embedded bytes into `assets/` and link the
                        // block to the file (a real offline download), de-conflicting names.
                        if let Some(href) = sink.materialize(&a.name, a.path.as_deref(), &loaded) {
                            head.insert("att_href".into(), json!(href));
                        }
                    }
                }
            }
            Block::Command { name, args, output } => {
                self.turn += 1;
                let id = format!("t{}", self.turn);
                let label = if args.trim().is_empty() {
                    name.clone()
                } else {
                    format!("{name} — {}", label_of(args, 60))
                };
                self.turns
                    .push(SideEntry::turn(id.clone(), label_of(&label, 46)));
                o.insert("id".into(), json!(id));
                o.insert("turn".into(), json!(self.turn));
                o.insert("label".into(), json!(label_of(&label, 80)));
                head.insert("badge".into(), json!(name));
                head.insert("preview".into(), json!(label_of(args, 90)));
                let n = args.lines().count();
                if n > 1 {
                    head.insert("chips".into(), json!([chip(format!("{n} lines"))]));
                }
                if !args.trim().is_empty() {
                    body.push(json!({ "p": "md", "h": md_html(args) }));
                }
                // `/context` is a REPORT, not a wall of terminal output (#235). Its stdout is
                // ANSI block-art and its markdown twin is a table; both render as an unreadable
                // `<pre>` if treated as plain output. The command NAME is what selects this — the
                // owner's bar was that guessing from the body's shape does not count as a
                // reliable indicator, and the name is carried verbatim in `<command-name>`.
                let structured = if name == "/context" {
                    context_report(output)
                } else {
                    None
                };
                if let Some(report) = structured {
                    body.push(report);
                } else {
                    for chunk in output {
                        body.push(pre_part(chunk));
                    }
                }
            }
            // A notice from agent-accounts, verified (#s754): the tool's, never the person's, and
            // like a compaction NOT a turn — no `t<N>` id, no `turn` field: the work after it
            // reads as part of the turn before, and the sidebar gives it a tick of its own. Its
            // headline is the head; the rest folds under it; `notice` carries it read whole, for a
            // page that draws it as its own.
            Block::AccountNotice { notice, .. } => {
                let id = self.block_id();
                o.insert("id".into(), json!(id));
                head.insert("summary".into(), json!(notice.headline));
                o.insert("notice".into(), json!(notice));
                body.extend(notice_body_parts(notice));
                self.turns
                    .push(SideEntry::notice(id, label_of(&notice.headline, 46)));
            }
            // A context-compaction divider (kind "compaction") — a hairline seam whose
            // summary is the fold body. It is deliberately NOT a turn: no `t<N>` id, no
            // sidebar row, no `turn` field. The sidebar marks the epoch instead (#108).
            Block::Compaction {
                trigger,
                pre_tokens,
                post_tokens,
                summary,
                cause,
            } => {
                let id = self.block_id();
                let text = compaction_summary(*trigger, *cause, *pre_tokens, *post_tokens);
                o.insert("id".into(), json!(id));
                // `epoch` is what tells the renderer to add the sidebar seam — the record has no
                // `turn`, so the turn-driven sidebar path would otherwise pass it by.
                o.insert("epoch".into(), json!(true));
                head.insert("summary".into(), json!(text.clone()));
                // The facts behind the summary, structured (#86): a page that draws the epoch
                // as a glyph and "from → to" must not parse prose. Sizes only when both are
                // known, as the summary shows them.
                head.insert("compact_trigger".into(), json!(trigger.as_str()));
                // #s828: why the client compacted, where its notice said (`away`, `cache`).
                if let Some(cause) = cause {
                    head.insert("compact_cause".into(), json!(cause.as_str()));
                }
                if *pre_tokens > 0 && *post_tokens > 0 {
                    head.insert("compact_pre".into(), json!(pre_tokens));
                    head.insert("compact_post".into(), json!(post_tokens));
                }
                self.turns.push(SideEntry::epoch(id, text));
                if !summary.is_empty() {
                    body.push(json!({ "p": "md", "h": md_html(summary) }));
                }
            }
            Block::Thinking {
                text,
                duration_secs,
                tools,
            } => {
                o.insert("id".into(), json!(self.block_id()));
                // The exact collapsed summary the TUI renders — one shared source so the two
                // can't drift; HTML prepends the `✻` glyph.
                let summary = thinking_summary(text, *duration_secs, tools);
                head.insert("summary".into(), json!(format!("✻ {summary}")));
                // #s23: what the run CHANGED rides its line, green and red — both counts, as the
                // Claude app draws a run ("+158 −0"): the edits it holds are one tap away.
                if let Some((adds, dels)) = run_changes(tools) {
                    head.insert(
                        "chips".into(),
                        json!([
                            chip_class("add", format!("+{adds}")),
                            chip_class("del", format!("−{dels}")),
                        ]),
                    );
                }
                // #s827: what its calls' output reported that their exit codes hid, so a closed
                // run says so.
                if let Some(hidden) = crate::present::run_hidden_failure(tools) {
                    push_chip(&mut head, chip_class("hiddenfail", hidden.phrase()));
                }
                // #s381: and a call in it that ran outside the sandbox, so a closed run says so.
                if crate::present::run_outside_sandbox(tools) {
                    push_chip(
                        &mut head,
                        chip_class("sandbox", crate::model::OUTSIDE_SANDBOX),
                    );
                }
                if !tools.is_empty() {
                    let items: Vec<Value> =
                        tools.iter().map(|t| self.block(t, None, None)).collect();
                    body.push(json!({ "p": "blocks", "items": items }));
                }
                if !text.trim().is_empty() {
                    body.push(json!({ "p": "think", "h": md_html(text) }));
                }
            }
            // #s920: a sub-agent's task notice draws as the result line it was, on its own or as
            // a row of the run it arrived in.
            Block::ToolResult(text) | Block::TaskNotice(text) => {
                o.insert("id".into(), json!(self.block_id()));
                head.insert("name".into(), json!("Result"));
                head.insert("target".into(), json!(label_of(text, 70)));
                body.push(pre_part(text));
            }
            // #s1221: a background command's end is a line of the same shape: "Background
            // command", what it was, how it ended in the words a call's card uses, and its output
            // folded under it. A notice worded another way is the line it says, whole under it.
            Block::TaskDelivery(d) => {
                o.insert("id".into(), json!(self.block_id()));
                match &d.description {
                    Some(what) => {
                        head.insert("name".into(), json!(TaskDelivery::NAME));
                        head.insert("target".into(), json!(what));
                    }
                    None => {
                        head.insert("name".into(), json!("Result"));
                        head.insert("target".into(), json!(label_of(&d.line, 70)));
                        body.push(pre_part(&d.line));
                    }
                }
                if let Some(execution) = &d.execution {
                    push_execution(&mut head, execution);
                }
                // The client kept only the end of a long output. The file it kept whole is offered
                // as #s808's is, and its path is never drawn: a page that offers nothing says only
                // that the start was left out.
                if d.cut {
                    body.push(json!({ "p": "note", "x": TaskDelivery::CUT }));
                    if let Some(path) = d.full_output.as_deref().filter(|_| self.reveal) {
                        let name = path.rsplit('/').next().unwrap_or(path);
                        let mut offer = offered_path(path, Given::Mentioned);
                        offer.insert("name".into(), json!(name));
                        body.push(json!({
                            "p": "note",
                            "x": format!("{name} — the whole output"),
                            "file": Value::Object(offer),
                        }));
                    }
                }
                if let Some(output) = &d.output {
                    body.push(pre_part(output));
                }
            }
            // #s378: a reply the safety classifier stopped. Both pages draw a bare result as its
            // name and target with the body folded under it, so the mark is that: the classifier
            // as the name, the category the client recorded as the target, the note to the
            // model as the body.
            Block::SafetyStop { category, note } => {
                o.insert("id".into(), json!(self.block_id()));
                head.insert("name".into(), json!(crate::model::safety_stop_line(None)));
                if let Some(c) = category.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                    head.insert("target".into(), json!(c));
                }
                body.push(pre_part(note));
            }
            // #s500: a reply the client withdrew for a broken tool call, under the note it wrote
            // in its place. Drawn like the mark above: one line as the name, and folded under it
            // the withdrawn reply's thinking and text, in order, as body parts both pages already
            // draw (a nested record would be a card of its own inside the mark), then the
            // client's note to the model.
            Block::Withdrawn { note, reply } => {
                o.insert("id".into(), json!(self.block_id()));
                head.insert("name".into(), json!(crate::model::WITHDRAWN_LINE));
                for b in reply {
                    match b {
                        Block::Thinking { text, .. } if !text.trim().is_empty() => {
                            body.push(json!({ "p": "think", "h": md_html(text) }));
                        }
                        Block::AssistantText(t)
                        | Block::AssistantCutOff(t)
                        | Block::AssistantMessage { text: t, .. } => {
                            body.push(json!({ "p": "md", "h": md_html(t) }));
                        }
                        _ => {}
                    }
                }
                body.push(pre_part(note));
            }
            Block::ToolUse {
                name,
                target,
                diffs,
                output,
                read_lines,
                cwd,
                execution,
                published,
                asked,
                delivered,
                sent,
                sent_to,
                saved_output,
                background_output,
                saved_copy,
                prompt_warning,
                own_file,
                ..
            } => {
                o.insert("id".into(), json!(self.block_id()));
                // The tool's display name (same as the fold header) drives the
                // client-side "filter by tool use" dropdown — one `data-tool` per
                // tool fold, counted and grouped in the browser.
                o.insert("tool".into(), json!(display_name(name)));
                // The run a workflow call launched (#38). A STATIC fact of the call — its id
                // never changes — so it is safe in a cached record; the run's MEMBERS are not,
                // and ride the meta instead. This is what lets the page attach a live fleet to
                // the block that started it without the block itself ever going stale.
                if let Some(run) = self
                    .transcript
                    .and_then(|t| crate::adapter(t.agent()).spawn_run(b))
                {
                    o.insert("run".into(), json!(run));
                }
                head.insert("name".into(), json!(display_name(name)));
                // #s355: a message to another session says who it went to, ahead of its summary.
                match sent_to.as_deref() {
                    Some(to) => head.insert(
                        "target".into(),
                        json!(crate::present::send_head(target, to)),
                    ),
                    None => head.insert("target".into(), json!(target)),
                };
                // #237: an AskUserQuestion is an interaction too — the same card Codex's
                // `request_user_input` gets, rather than a bare head whose first question was
                // lifted into the target and whose options were dropped.
                if name.eq_ignore_ascii_case("request_user_input")
                    || name.eq_ignore_ascii_case("AskUserQuestion")
                {
                    // #255: the questions and options go on HERE, where every call gets them —
                    // answered or not. The result-driven projection below replaces this card
                    // when an answer exists, and re-attaches the same section with the picks
                    // marked. Putting them only there would have missed a call still waiting,
                    // which is exactly when seeing the choice is most use.
                    let mut card = json!({
                        "kind": "request_user_input",
                        "resolved": false,
                        "answers": [],
                    });
                    if let (Some(a), Some(obj)) = (asked, card.as_object_mut()) {
                        obj.insert("asked".into(), asked_section(a, &[]));
                    }
                    head.insert("interaction".into(), card);
                }
                head.insert(
                    "dot".into(),
                    json!(matches!(kind, "edit" | "write" | "skill" | "agent")),
                );
                // File-acting tools (read/write/edit) get a reveal-in-Finder path
                // link — ONLY when served (`--html`), where a click can reach the
                // local `/__reveal` endpoint. A `--dump-html` file is meant to be
                // shared, and its absolute paths don't resolve on another machine,
                // so its headers stay plain text.
                // …and so does a tool that DELIVERS a local file (#207: `SendUserFile` names the
                // file it sent; its kind is the generic `tool`, but its target is a path on this
                // machine and a reader wants the same reveal every other path offers).
                let names_a_file =
                    matches!(kind, "read" | "write" | "edit") || name == "SendUserFile";
                if self.reveal && names_a_file && !target.is_empty() {
                    // #173: resolve against the block's OWN recorded cwd (running-current), not
                    // the session `first_cwd` — a mid-session `cd` moved it. Fall back to the
                    // session cwd when the block carries none.
                    let base = if cwd.is_empty() { self.cwd } else { cwd };
                    // The target is a LABEL, and for a multi-file `SendUserFile` it carries a
                    // count of the others: `~/dir/first.jpg +2` (the claude family's
                    // `tool_target`). Resolving that whole string made the reveal ask for a file
                    // called "first.jpg +2", which exists nowhere — the owner caught it in the
                    // tooltip, reading `Reveal /Users/…/D-六面总览.jpg +2`. Only the first path is
                    // a path; the suffix is prose about the rest. Scoped to the tool that
                    // produces the suffix, so a file genuinely ending in " +2" is still revealed
                    // correctly everywhere else.
                    //
                    // #275: the call's own list names the first file exactly; the label is the
                    // fallback for a block that carries no list.
                    let target: &str = if name == "SendUserFile" {
                        delivered.first().map(String::as_str).unwrap_or_else(|| {
                            target
                                .rsplit_once(" +")
                                .filter(|(_, count)| {
                                    !count.is_empty() && count.bytes().all(|b| b.is_ascii_digit())
                                })
                                .map_or(target.as_str(), |(first, _)| first)
                        })
                    } else {
                        target.as_str()
                    };
                    // #374: what a send DELIVERED is handed to the reader — downloadable wherever
                    // it lives — unless the call failed or the reader declined it.
                    let handed = name == "SendUserFile"
                        && !matches!(
                            execution.as_ref().and_then(|e| e.status),
                            Some(
                                ToolStatus::Failed
                                    | ToolStatus::Declined
                                    | ToolStatus::Blocked
                                    | ToolStatus::Cancelled
                            )
                        );
                    if let Some(abs) = resolve_abs(base, target) {
                        // #s1138 (Hong's choice on #s1137): a file the session created itself is
                        // handed over too, its first content already in the transcript whole.
                        let given = if handed {
                            Given::Handed
                        } else if own_file.as_deref() == Some(abs.as_str()) {
                            Given::Created
                        } else {
                            Given::Mentioned
                        };
                        head.extend(offered_path(&abs, given));
                    }
                    // #275: a send that delivered SEVERAL files offers every one of them. The
                    // header can name only the first — the rest were a "+2" with nothing behind
                    // it, neither openable nor revealable.
                    if delivered.len() > 1 {
                        let files: Vec<Value> = delivered
                            .iter()
                            .filter_map(|p| resolve_abs(base, p))
                            .map(|abs| Value::Object(offered_path(&abs, Given::handed(handed))))
                            .collect();
                        head.insert("files".into(), json!(files));
                    }
                }
                // #s1397: the warning the permission prompt showed on a call the person refused. It
                // leads the body, before their own words, since they answered it: a note, so it
                // never reads as the call's output. An edit's or a write's body leads with the note
                // that it was rejected, so there it goes right under that.
                let warning = prompt_warning
                    .as_deref()
                    .map(|w| json!({ "p": "note", "x": crate::present::prompt_warning_note(w) }));
                if !matches!(kind, "edit" | "write") {
                    body.extend(warning.clone());
                }
                // An artifact this call published (its URL, name and description). Two jobs:
                // the header's label becomes a real link, and the page can group every
                // republish back into the handful of artifacts they address — twenty calls
                // for two decks, in the session that motivated this. A STATIC fact of the
                // call, so it is safe in a cached record.
                if let Some(p) = published.as_deref() {
                    head.insert(
                        "artifact".into(),
                        json!({
                            "url": p.url,
                            "name": p.name,
                            "icon": p.icon,
                            "desc": p.description,
                        }),
                    );
                    // #s182: a publish that EDITED a file of the artifact in place carries the
                    // edit's hunks, drawn as an Edit card draws them: the change on the head, its
                    // summary and the diff in the body. When the result applied fewer edits than
                    // were sent, the note says so and the head claims no count, since which edits
                    // took is not recorded; the diff below is then what was asked for.
                    if let Some((part, adds, dels)) = diff_part(b) {
                        match crate::present::edits_applied_note(p.edits_applied, diffs.len()) {
                            Some(short) => body.push(json!({ "p": "note", "x": short })),
                            None => {
                                for chip in change_chips(adds, dels) {
                                    push_chip(&mut head, chip);
                                }
                                body.push(json!({ "p": "note", "x": edit_summary(adds, dels) }));
                            }
                        }
                        body.push(part);
                    }
                    // #s155: a publish that REMOVED files from the artifact says so, as a change
                    // does — the count on the head, so a closed card shows it, and the names in
                    // the body. A removed file has nowhere to link, so they are plain words.
                    if !p.removed.is_empty() {
                        push_chip(
                            &mut head,
                            chip_class("del", crate::present::removed_files_chip(p.removed.len())),
                        );
                        body.push(json!({
                            "p": "note",
                            "x": crate::present::removed_files_note(&p.removed),
                        }));
                    }
                }
                let token = highlight::token_for_target(target);
                match kind {
                    "edit" => match not_applied(
                        name,
                        target,
                        false,
                        execution.as_ref(),
                        output.as_deref(),
                    ) {
                        // #s22: an edit that changed nothing says why, in place of a diff that
                        // never happened — or, rejected by the reader, says so above the diff
                        // they said no to. Neither carries a `+N`/`−N`: nothing changed. #s954: one
                        // stopped while it ran says so above its diff, as a rejected one does, and
                        // claims no count either: how much of it took is not recorded.
                        Some(NotApplied::Failed(reason)) => body.push(pre_part(&reason)),
                        Some(NotApplied::Rejected(said) | NotApplied::Stopped(said)) => {
                            body.push(json!({ "p": "note", "x": said }));
                            body.extend(warning);
                            body.extend(diff_part(b).map(|(part, _, _)| part));
                        }
                        None => {
                            if let Some((part, adds, dels)) = diff_part(b) {
                                head.insert("chips".into(), json!(change_chips(adds, dels)));
                                body.push(json!({ "p": "note", "x": edit_summary(adds, dels) }));
                                body.push(part);
                            }
                            // An edit keeps no receipt, but an adapter's note ABOUT it does — a
                            // rename (#s21) — beside the diff or alone.
                            if let Some(out) = output.as_deref().filter(|o| !o.trim().is_empty()) {
                                body.push(pre_part(out));
                            }
                        }
                    },
                    "write" => {
                        // An overwrite carries the harness's structuredPatch — CC
                        // renders it as a diff like an Edit (#92); only a fresh-file
                        // write keeps the numbered-content preview.
                        let overwrite = matches!(
                            b,
                            Block::ToolUse { patch: Some(h), .. } if !h.is_empty()
                        );
                        let content = write_content(diffs);
                        match not_applied(
                            name,
                            target,
                            overwrite,
                            execution.as_ref(),
                            output.as_deref(),
                        ) {
                            // #s22, as for an edit: a write that failed shows no preview of a
                            // file that was never written.
                            Some(NotApplied::Failed(reason)) => body.push(pre_part(&reason)),
                            Some(NotApplied::Rejected(said) | NotApplied::Stopped(said)) => {
                                body.push(json!({ "p": "note", "x": said }));
                                body.extend(warning);
                                if overwrite {
                                    body.extend(diff_part(b).map(|(part, _, _)| part));
                                } else {
                                    body.push(numbered_part(content, token, WRITE_PREVIEW));
                                }
                            }
                            None if overwrite => {
                                if let Some((part, adds, dels)) = diff_part(b) {
                                    head.insert("chips".into(), json!(change_chips(adds, dels)));
                                    body.push(
                                        json!({ "p": "note", "x": edit_summary(adds, dels) }),
                                    );
                                    body.push(part);
                                }
                            }
                            None => {
                                let n = content.lines().count();
                                // #s23: a new file is its lines ADDED, `+N` in green as every
                                // other change says it, where it used to read `N lines`.
                                head.insert(
                                    "chips".into(),
                                    json!([chip_class("add", format!("+{n}"))]),
                                );
                                body.push(json!({
                                    "p": "note",
                                    "x": format!("Wrote {n} lines to {target}"),
                                }));
                                body.push(numbered_part(content, token, WRITE_PREVIEW));
                            }
                        }
                    }
                    // #173: `BlockKind::Read` covers five tools, but only two of them return
                    // the BYTES OF A FILE — and a numbered gutter is a claim about a file.
                    // On a Grep/Glob/LS result the gutter counts RESULT ROWS 1..n, numbers
                    // that look like file line numbers sitting next to Grep's own `path:line:`
                    // prefixes; and the highlight token is the TARGET's extension
                    // (`token_for_target`), so `Glob("**/*.rs")` syntax-highlighted a listing
                    // of PATHS as Rust. The search tools take the generic stream arm below,
                    // which is what their output has always been.
                    "read" if matches!(name.as_str(), "Read" | "NotebookRead") => {
                        // A FILE fact (`toolUseResult.file.numLines`) — present only for the
                        // two arms that read a file, which is why the chip stays here and the
                        // search tools fall through to the generic output-line count.
                        if let Some(n) = read_lines {
                            head.insert("chips".into(), json!([chip(format!("{n} lines"))]));
                        }
                        if let Some(out) = output {
                            body.push(numbered_part(out, token, WRITE_PREVIEW));
                        }
                    }
                    // #s83: a message to another agent is the words it SENT, as Markdown (the
                    // receiving side, #s79, draws the same words as Markdown too), and then the
                    // client's delivery receipt as a quiet note: "in that session's inbox, not yet
                    // read", or the only place a failed send says "No agent named 'x' is
                    // reachable". The receipt used to be the whole card.
                    _ if sent.is_some() => {
                        if let Some(text) = sent.as_deref() {
                            body.push(json!({ "p": "md", "h": md_html(text) }));
                        }
                        if let Some(out) = output.as_deref().filter(|o| !o.trim().is_empty()) {
                            body.push(
                                json!({ "p": "note", "x": crate::present::send_receipt(out) }),
                            );
                            // #s456: a resumed sub-agent's report, brought back by the send, is
                            // the reply under the receipt — Markdown, as on its Agent card.
                            if let Some(reply) = crate::present::send_reply(out) {
                                body.push(json!({ "p": "md", "h": md_html(reply) }));
                            }
                        }
                    }
                    _ => {
                        if let Some(out) = output {
                            let n = out.lines().count();
                            head.insert("chips".into(), json!([chip(format!("{n} lines"))]));
                            // Each agent words its answer differently — Codex returns JSON,
                            // Claude returns one sentence — so the projection is per tool and the
                            // interaction shape is shared (#237).
                            let answered = if name.eq_ignore_ascii_case("request_user_input") {
                                request_user_input_projection(out)
                            } else if name.eq_ignore_ascii_case("AskUserQuestion") {
                                // #280: the prose is a sentence for the agent, and the client has
                                // reworded it before ("Your questions have been answered:" became
                                // "The user answered:"). A reply the questions carry themselves is
                                // a reply whatever that sentence says.
                                ask_user_question_projection(out).or_else(|| {
                                    asked.as_deref().filter(|a| replied(a)).map(|_| {
                                        json!({
                                            "kind": "request_user_input",
                                            "resolved": true,
                                            "answers": [],
                                        })
                                    })
                                })
                            } else {
                                None
                            };
                            // #281: a call that has come back is not waiting, whatever it
                            // brought. The card drawn while it waited is replaced every time: by
                            // the answer when the result is one — even where no pair could be
                            // read out of the prose, which is still underneath — and otherwise by
                            // why there is none. It used to be replaced only by a parsed answer,
                            // so 25 of the owner's 223 questions said "Waiting for user input"
                            // about a question long over.
                            let interactive = name.eq_ignore_ascii_case("request_user_input")
                                || name.eq_ignore_ascii_case("AskUserQuestion");
                            let why = asked.as_deref().and_then(|a| a.unanswered);
                            let said = asked.as_deref().and_then(|a| a.said.as_deref());
                            let card = match (why, answered) {
                                (None, Some(mut found)) => {
                                    if let Some(obj) = found.as_object_mut() {
                                        obj.insert("resolved".into(), json!(true));
                                    }
                                    Some(found)
                                }
                                (why, _) if interactive => Some(json!({
                                    "kind": "request_user_input",
                                    "resolved": true,
                                    "answers": [],
                                    "unanswered": unanswered_json(why, said),
                                })),
                                _ => None,
                            };
                            if let Some(mut interaction) = card {
                                // #255: the questions and their options ride along, with the
                                // pick marked — so the card shows what was on offer, not just
                                // what was taken.
                                if let (Some(a), Some(obj)) = (asked, interaction.as_object_mut()) {
                                    let rows = obj
                                        .get("answers")
                                        .and_then(Value::as_array)
                                        .cloned()
                                        .unwrap_or_default();
                                    obj.insert("asked".into(), asked_section(a, &rows));
                                }
                                head.insert("interaction".into(), interaction);
                            }
                            // #s115: a Bash output the client cut (#s114) offers the file holding
                            // the whole of it, above the part it shows, as the #s28 notes offer a
                            // file a command changed: its stamps under the render policy, its name
                            // leading the note as the link both pages draw. The notice opening the
                            // output still names the path, for a page that offers nothing.
                            if let Some(path) = saved_output.as_deref().filter(|_| self.reveal) {
                                let name = path.rsplit('/').next().unwrap_or(path);
                                let mut offer = offered_path(path, Given::Mentioned);
                                offer.insert("name".into(), json!(name));
                                body.push(json!({
                                    "p": "note",
                                    "x": format!("{name} — the whole output"),
                                    "file": Value::Object(offer),
                                }));
                            }
                            // #s808: a command run in the background offers the file its output
                            // is written into, the same way: the output here is the client's
                            // sentence naming it, and nothing else on the page reaches it. A
                            // command still running is read as far as it has written.
                            if let Some(path) = background_output.as_deref().filter(|_| self.reveal)
                            {
                                let name = path.rsplit('/').next().unwrap_or(path);
                                let mut offer = offered_path(path, Given::Mentioned);
                                offer.insert("name".into(), json!(name));
                                body.push(json!({
                                    "p": "note",
                                    "x": format!("{name} — the command's output"),
                                    "file": Value::Object(offer),
                                }));
                            }
                            // #s814: an Artifact read of one file offers the copy the client
                            // saved, the same way: the text here names it and does not carry the
                            // file. An HTML copy opens as any offered page does: on a paired
                            // monitor in the pane's frame sandboxed without the monitor's origin,
                            // else as text; and `/file` serves it as text under a sandbox policy,
                            // so a copy of an artifact other people wrote reaches nothing of the
                            // monitor's.
                            if let Some(path) = saved_copy.as_deref().filter(|_| self.reveal) {
                                let name = path.rsplit('/').next().unwrap_or(path);
                                let mut offer = offered_path(path, Given::Mentioned);
                                offer.insert("name".into(), json!(name));
                                body.push(json!({
                                    "p": "note",
                                    "x": format!("{name} — the saved copy"),
                                    "file": Value::Object(offer),
                                }));
                            }
                            body.push(pre_part(out));
                        } else if let Some(a) = asked {
                            // #255: nothing has come back yet — this is a question the reader
                            // is being asked RIGHT NOW. Showing the options while they are live
                            // is the whole point of surfacing them; waiting for the answer to
                            // draw the choice would be too late to be useful.
                            head.insert(
                                "interaction".into(),
                                json!({
                                    "kind": "request_user_input",
                                    "resolved": false,
                                    "answers": [],
                                    "asked": asked_section(a, &[]),
                                }),
                            );
                        }
                        // A Bash command that EDITED files records its diff beside the output
                        // (#263). Not an Edit — the head names the COMMAND — so each file
                        // names itself in a note above its rows, and a file the transcript
                        // could not diff (a tarball, or one past `bashEditDiff`'s five-file
                        // cap) is named with nothing under it, which is all the record knows.
                        if let Block::ToolUse { patch: Some(h), .. } = b {
                            let (mut all_adds, mut all_dels) = (0usize, 0usize);
                            for group in hunks_by_file(h) {
                                let Some(file) = group[0].file.as_deref() else {
                                    continue;
                                };
                                let part = diff_part_of(group);
                                let (adds, dels) =
                                    part.as_ref().map_or((0, 0), |(_, a, d)| (*a, *d));
                                all_adds += adds;
                                all_dels += dels;
                                let mut note = json!({
                                    "p": "note",
                                    "x": crate::present::file_edit_summary(file, adds, dels),
                                });
                                // #s28, the owner: "can we provide user the ability to open such
                                // files?" On a served page the file the command changed is OFFERED
                                // as a head's path is — its stamps under the render policy — and
                                // both pages draw the name that leads the note as that link.
                                if self.reveal {
                                    let at = if cwd.is_empty() {
                                        self.cwd
                                    } else {
                                        cwd.as_str()
                                    };
                                    if let Some(abs) = resolve_abs(at, file) {
                                        let mut offer = offered_path(&abs, Given::Mentioned);
                                        offer.insert(
                                            "name".into(),
                                            json!(file.rsplit('/').next().unwrap_or(file)),
                                        );
                                        note["file"] = Value::Object(offer);
                                    }
                                }
                                body.push(note);
                                if let Some((rows, _, _)) = part {
                                    body.push(rows);
                                }
                            }
                            // #s20: the change on the head too, as an Edit's head carries it, so a
                            // closed card (the app shell starts every finished call closed) says
                            // the command changed files and by how much.
                            if all_adds > 0 {
                                push_chip(&mut head, chip_class("add", format!("+{all_adds}")));
                            }
                            if all_dels > 0 {
                                push_chip(&mut head, chip_class("del", format!("−{all_dels}")));
                            }
                        }
                    }
                }
                if let Some(execution) = execution {
                    push_execution(&mut head, execution);
                    // #s1107 (Hong's choice on #s1102): a wait of a second or more before the call
                    // ran, right after its time, muted. Classed, so the app shell draws it in its
                    // badge column, which a phone keeps while it hides the state pill; its word
                    // keeps it from reading as the call's time (`tool-head.js`). That a hook allowed
                    // the call (#s1398, Hong's choice on #s1400) is a note of the same class before it:
                    // the pages draw the two in one box.
                    for note in tool_notes(execution) {
                        push_chip(&mut head, chip_class("wait", note));
                    }
                    // #s827: what the command's output reported that its exit code hid. Classed
                    // like the sandbox mark below, so the app shell draws it in its badge column
                    // and the classic page as a chip in the failure colour; the call's status, and
                    // so the `fail` chip, are left as they were.
                    if let Some(hidden) = execution.hidden_failure {
                        push_chip(&mut head, chip_class("hiddenfail", hidden.phrase()));
                    }
                    // #s381: a command that ran outside the sandbox the session ran with. Classed,
                    // so the app shell draws it as a badge of its own beside the change counts
                    // (a phone hides the state pill), and the classic page as a chip in its colour.
                    if execution.outside_sandbox {
                        push_chip(
                            &mut head,
                            chip_class("sandbox", crate::model::OUTSIDE_SANDBOX),
                        );
                    }
                }
            }
        }

        if let Some(ts) = ts {
            o.insert("ts".into(), json!(ts));
        }
        // #257: how long this turn took, in whole seconds. Absent for 19% of turns, which is
        // why it is written only when known — a reader must show nothing rather than a zero.
        if let Some(secs) = turn_secs {
            o.insert("dur".into(), json!(secs));
        }
        if !head.is_empty() {
            o.insert("head".into(), Value::Object(head));
        }
        o.insert("body".into(), json!(body));
        Value::Object(o)
    }
}

// ── document assembly ────────────────────────────────────────────────────

/// Build the append-only JSONL stream: one `meta` line, then one line per block. `transcript`
/// is the source for loading `Deferred` attachment bytes on demand (`None` when no loading is
/// needed — a portable export shows the name only).
#[allow(clippy::too_many_arguments)]
fn build_jsonl(
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    linked: bool,
    transcript: Option<&Transcript>,
    meta: Value,
) -> (String, Vec<SideEntry>) {
    build_jsonl_inner(
        blocks,
        user_times,
        turn_durations,
        turn_answers,
        fold,
        cwd,
        reveal,
        linked,
        None,
        transcript,
        meta,
    )
}

/// [`build_jsonl`] with an optional [`AssetSink`] — the offline bundle threads one through
/// so each stream materializes its attachments into a shared, de-conflicted `assets/` dir.
#[allow(clippy::too_many_arguments)]
/// The `Emitter`'s cross-block state, exposed so a consumer can render a block **range** continuing
/// from a prior render — render the committed prefix once, then the open turn from the carried-
/// forward state — instead of re-rendering the whole session every poll. Carrying it keeps the
/// settled anchors (`#bN`), turn numbers, and sidebar entries stable across ranges. `Default` is the
/// from-scratch start, so a single whole-session render is byte-identical to before.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct EmitState {
    next_block: crate::model::BlockIndex,
    turn: usize,
    /// How many user turns have been consumed from `user_times` so far (indexes into it).
    seen_turns: usize,
    /// The sidebar rows, accumulated across ranges — see [`SideEntry`].
    turns: Vec<SideEntry>,
    /// The pictures right after the LAST block of the next range, when it is a prompt of pictures
    /// alone and the range ends there (#s617): `RecordStore::put_with_next` renders one block at a
    /// time and knows what its drain holds after it. Used once, then cleared.
    pub(super) images_next: usize,
}

/// How many pictures open `next` (#s617): the attachments a prompt of pictures alone is named by.
pub(super) fn images_following(next: &[Block]) -> usize {
    next.iter()
        .take_while(
            |n| matches!(n, Block::Attachment(a) if a.kind == crate::model::AttachmentKind::Image),
        )
        .count()
}

impl EmitState {
    /// The continuation implied by a restored committed prefix of `blocks` blocks holding
    /// `turns` user turns (#96) — see the `RecordStore::adopt` that calls it
    /// for why every field here is derived rather than persisted.
    pub(super) fn resumed(blocks: usize, turns: usize) -> Self {
        Self {
            next_block: blocks,
            turn: turns,
            seen_turns: turns,
            turns: Vec::new(),
            images_next: 0,
        }
    }
}

/// Render `blocks` to one JSON wire record per block, **continuing** the `Emitter` state in `st`
/// (so a later range's anchors/turns follow on). `user_times` is the WHOLE session's per-turn
/// timestamps; `st.seen_turns` indexes into it. This is the resumable core the render-once path
/// (§9) rides: committed blocks pass through once as they commit; the open turn re-renders each poll
/// from a *clone* of the committed state (its ephemeral anchors never pollute the committed state).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_blocks(
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    linked: bool,
    assets: Option<&mut AssetSink>,
    transcript: Option<&Transcript>,
    st: &mut EmitState,
) -> Vec<String> {
    render_blocks_from(
        blocks,
        user_times,
        turn_durations,
        turn_answers,
        0,
        fold,
        cwd,
        reveal,
        linked,
        assets,
        transcript,
        st,
    )
}

/// Render using a turn-answer slice starting at an absolute turn index.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_blocks_from(
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
    answer_base: usize,
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    linked: bool,
    assets: Option<&mut AssetSink>,
    transcript: Option<&Transcript>,
    st: &mut EmitState,
) -> Vec<String> {
    let mut em = Emitter {
        fold,
        cwd,
        reveal,
        linked,
        assets,
        transcript,
        next_block: st.next_block,
        turn: st.turn,
        turns: std::mem::take(&mut st.turns),
        images_after: 0,
    };
    let mut lines = Vec::with_capacity(blocks.len());
    for (i, b) in blocks.iter().enumerate() {
        // A prompt of pictures alone is named by the pictures after it (#s617): read from this
        // range, or, where the range ends at it, from what the store's drain held after it.
        em.images_after = match b {
            Block::UserText(t) if t.trim().is_empty() && i + 1 < blocks.len() => {
                images_following(&blocks[i + 1..])
            }
            Block::UserText(t) if t.trim().is_empty() => st.images_next,
            _ => 0,
        };
        // `user_times[i]` is the ith user turn's timestamp (see `model::parse_main`).
        let (ts, dur, ans) = if b.opens_turn() {
            let t = user_times.get(st.seen_turns).copied().flatten();
            // The same cursor: `turn_durations` is the whole session's, aligned one-for-one
            // with `user_times` (#257).
            let d = turn_durations.get(st.seen_turns).copied().flatten();
            let a = st
                .seen_turns
                .checked_sub(answer_base)
                .and_then(|turn| turn_answers.get(turn))
                .and_then(Option::as_ref);
            st.seen_turns += 1;
            (t, d, a)
        } else {
            (None, None, None)
        };
        let mut record = em.block(b, ts, dur);
        if let Some(answer) = ans {
            record["ans"] = json!(answer);
        }
        lines.push(record.to_string());
    }
    st.next_block = em.next_block;
    st.turn = em.turn;
    st.turns = em.turns;
    st.images_next = 0;
    lines
}

#[allow(clippy::too_many_arguments)]
fn build_jsonl_inner(
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    turn_answers: &[Option<crate::engine::session::AnswerSpeed>],
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    linked: bool,
    assets: Option<&mut AssetSink>,
    transcript: Option<&Transcript>,
    meta: Value,
) -> (String, Vec<SideEntry>) {
    let mut st = EmitState::default();
    let lines = render_blocks(
        blocks,
        user_times,
        turn_durations,
        turn_answers,
        fold,
        cwd,
        reveal,
        linked,
        assets,
        transcript,
        &mut st,
    );
    let mut out = Vec::with_capacity(lines.len() + 1);
    out.push(meta.to_string());
    out.extend(lines);
    (out.join("\n"), st.turns)
}

/// The page shell: embedded CSS, the inline snapshot, the renderer, and (in live
/// mode) the companion path + poll interval the renderer appends from.
/// `store` is where the page keeps its state (#s124): the browser's stores, or memory.
pub(super) fn build_html(
    title: &str,
    jsonl: &str,
    turns: &[SideEntry],
    live: Option<&str>,
    store: PageStore,
) -> String {
    build_page(title, jsonl, turns, live, None, false, store)
}

/// The shared shell for a multi-file bundle (`--dump-all-html` / served `--html`): no
/// inline snapshot and an empty sidebar (the JS fetches `?session=<id>`.jsonl, defaulting
/// to `root_id`, and fills the sidebar as turns arrive). `live` makes the page poll its
/// stream (served `--html -f`); a static offline bundle sets it false.
pub(super) fn build_shell(title: &str, root_id: &str, live: bool, pull: bool) -> String {
    build_page(
        title,
        "",
        &[],
        None,
        Some((root_id, live, pull)),
        false,
        PageStore::Browser,
    )
}

/// An offline directory shell knows whether any root or child stream needs Mermaid.
pub(super) fn build_bundle_shell(
    title: &str,
    root_id: &str,
    has_mermaid: bool,
    store: PageStore,
) -> String {
    build_page(
        title,
        "",
        &[],
        None,
        Some((root_id, false, false)),
        has_mermaid,
        store,
    )
}

/// The page template. `multi` = Some((root_id, live)) makes it a multi-file shell (fetch
/// `?session=<id>`.jsonl, polling when `live`); None inlines `jsonl` + the server-rendered
/// `turns` sidebar.
fn build_page(
    title: &str,
    jsonl: &str,
    turns: &[SideEntry],
    live: Option<&str>,
    multi: Option<(&str, bool, bool)>,
    bundle_has_mermaid: bool,
    store: PageStore,
) -> String {
    let page_store = store.script();
    let sidebar: String = turns
        .iter()
        .map(|e| {
            let class = if e.epoch {
                "side-epoch"
            } else if e.notice {
                "side-epoch side-notice"
            } else {
                "side-item"
            };
            format!(
                "<div class=\"{class}\" data-t=\"{}\" tabindex=\"0\">{}</div>",
                esc(&e.id),
                esc(&e.label)
            )
        })
        .collect();
    let live_attrs = match (live, multi) {
        // A multi-file shell: `data-multi`/`data-root`, plus `data-poll` when served live
        // (navigation between agents is a full page load carrying `?session=<id>`).
        (_, Some((root, live_multi, pull))) => {
            let poll = if live_multi {
                format!(" data-poll=\"{POLL_MS}\"")
            } else {
                String::new()
            };
            // `data-pull` selects the pull-client transport (#85: ONE transport for every
            // server-backed page — a static page pulls once, a live page keeps polling; only
            // the offline bundle, served flat by any file server, omits it and fetches
            // `<id>.jsonl` directly).
            let pull_attr = if pull { " data-pull=\"1\"" } else { "" };
            format!(
                " data-multi=\"1\" data-root=\"{}\"{poll}{pull_attr}",
                esc(root)
            )
        }
        (Some(src), None) => format!(" data-src=\"{}\" data-poll=\"{POLL_MS}\"", esc(src)),
        (None, None) => String::new(),
    };
    // The shared modules, inlined ahead of export.js (html_export/shared.rs): this page must
    // stand alone from file://, so what the monitor serves as ES modules arrives here as a
    // classic script publishing the same names on `window.__shared`.
    let shared_js = shared::inline_all();
    // Server-backed pages fetch the declared versioned runtime lazily. A single-file
    // export needs it only if it contains diagrams. The bundle writer checks every stream.
    let mermaid_runtime = if !multi.is_some_and(|(_, _, pull)| pull)
        && (bundle_has_mermaid || live.is_some() || mermaid::contains_diagram(jsonl))
    {
        mermaid::inline_runtime()
    } else {
        String::new()
    };
    let mermaid_path = mermaid::RUNTIME_PATH;
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta name="mermaid-runtime" content="{mermaid_path}">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="icon" href="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><rect width='32' height='32' rx='7' fill='%236d4fa1'/><path d='M12 9l12 7-12 7z' fill='%23fff'/></svg>">
<title>{title_esc}</title>
<style>
{CSS}
</style>
</head>
<body{live_attrs}>
<div id="topbar">
  <div class="tbrow">
    <div class="brand">agent-replay <span class="brand-sub">v{version}</span></div>
    <div class="sessionbits" id="sessionbits"></div>
    <button id="btn-exp" class="tbtn ticon" title="Expand all">▾▾</button>
    <button id="btn-col" class="tbtn ticon" title="Collapse all">▸▸</button>
    <button id="btn-raw" class="tbtn ticon" title="Show user turns as raw text — exactly as typed, whitespace intact">{{}}</button>
    <button id="btn-wide" class="tbtn ticon" title="Wide mode — drop the reading-width cap for diff-heavy sessions">⇔</button>
    <button id="btn-hist" class="tbtn ticon" title="Save the viewport history — the last hour of what you did and what the page did, as kinds, heights and timings; no content">⧗</button>
    <button id="btn-theme" class="tbtn">◐ Dark</button>
  </div>
  <!-- Filter and Agents sit LEFT of the search box (#156). The box is the only thing here that
       flexes, so anything after it is pinned to the right edge — which is exactly where the task
       panel is anchored, and their menus opened underneath it. Tasks stays on the right, beside
       the panel it opens; it has no menu of its own to be covered. -->
  <div class="tbrow">
    <button id="btn-turns" class="tbtn ticon" aria-expanded="false" aria-controls="sidebar" aria-label="Turns" title="Turns">☰</button>
    <button id="btn-top" class="tbtn ticon" aria-label="Go to the top" title="Go to the top: the session's first record">⤒</button>
    <div class="toolfilter" id="filternav">
      <button id="btn-tools" class="tbtn"><span class="tf-label">Filter<span class="tf-chev"> ▾</span></span><span class="tf-prev" title="Previous match (N)">‹</span><span class="tf-next" title="Next match (n)">›</span><span class="tf-x" title="Clear filter">✕</span></button>
      <div id="toolmenu">
        <div class="menu-head">Filter by type / tool</div>
        <div id="toolitems"></div>
      </div>
    </div>
    <button id="btn-up" class="tbtn ticon" style="display:none" title="Back to the parent session">↑</button>
    <div class="toolfilter" id="agentnav" style="display:none">
      <button id="btn-agents" class="tbtn disabled"><span class="tf-label">Agents<span class="tf-chev"> ▾</span></span></button>
      <div id="agentmenu">
        <div class="menu-head">Sub-agents of this session</div>
        <div id="agentitems"></div>
      </div>
    </div>
    <div class="toolfilter" id="artifactnav" style="display:none">
      <button id="btn-artifacts" class="tbtn disabled"><span class="tf-label">Artifacts<span class="tf-chev"> ▾</span></span></button>
      <div id="artifactmenu">
        <div class="menu-head">Artifacts published from this session</div>
        <div id="artifactitems"></div>
      </div>
    </div>
    <div class="searchbox">
      <span class="mag">⌕</span>
      <input id="q" placeholder="Search transcript" title="⏎ next · ⇧⏎ previous · a uatow: prefix scopes by type — o(…) narrows the tools, e.g. o(B): for Bash; w requires whole words (e.g. tw:) · a leading : searches the literal text" autocomplete="off" autocorrect="off" autocapitalize="off" spellcheck="false">
      <span id="qcount"></span>
      <span id="qprev" class="qnav" title="Previous match (⇧⏎)">▲</span>
      <span id="qnext" class="qnav" title="Next match (⏎)">▼</span>
      <span class="qscopewrap">
        <span id="qscope" class="qscope" title="Restrict search by message type or whole words — mirrors the uatow: prefix (gray = defaults)"><svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M1.5 2.5h13L9.75 8.4v4.6l-3.5 1.5V8.4L1.5 2.5z"/></svg></span>
        <div id="qscopemenu">
          <div class="menu-head">Search only…</div>
          <label class="qs-item"><input type="checkbox" id="qs-u"> user messages (u)<span class="qs-n" id="qsn-u"></span></label>
          <label class="qs-item"><input type="checkbox" id="qs-a"> agent responses (a)<span class="qs-n" id="qsn-a"></span></label>
          <label class="qs-item"><input type="checkbox" id="qs-t"> thinking (t)<span class="qs-n" id="qsn-t"></span></label>
          <label class="qs-item"><input type="checkbox" id="qs-o"> tools (o)<span class="qs-n" id="qsn-o"></span></label>
          <label class="qs-item qs-whole"><input type="checkbox" id="qs-w"> whole words (w)</label>
        </div>
      </span>
    </div>
    <div class="toolfilter" id="tasknav" style="display:none">
      <button id="btn-tasks" class="tbtn"><span class="tf-label">Tasks<span class="tf-chev"> ▾</span></span></button>
    </div>
  </div>
</div>
<div id="taskpanel">
  <div class="taskpanel-head">
    <span class="tp-title" id="tp-title">Session tasks</span>
    <span class="tp-center autofocus" title="Auto-center on running tasks">⌖</span>
    <span class="tp-x" title="Close">✕</span>
  </div>
  <div class="tasks" id="taskbox"></div>
</div>
<div class="layout" id="layout">
  <nav id="sidebar">
    <div class="side-head">Turns</div>
    <div id="turnlist">{sidebar}</div>
    <div class="usage" id="usage"></div>
    <div class="usage" id="runtime"></div>
    <div class="legend">
      <span class="key">j k</span><span class="what">move</span>
      <span class="key">space</span><span class="what">fold</span>
      <span class="key">[ ]</span><span class="what">turn</span>
      <span class="key">/</span><span class="what">search</span>
      <span class="key">− +</span><span class="what">code size</span>
      <span class="key">w</span><span class="what">wrap</span>
    </div>
  </nav>
  <main id="main">
    <section class="session-header">
      <nav id="crumbs" style="display:none"></nav>
      <div class="session-title" id="title">{title_esc}</div>
      <div class="session-meta" id="meta"></div>
    </section>
    <div id="stickybar"><span class="caret">❯</span><span id="stickytext"></span></div>
    <div id="stream"></div>
  </main>
</div>
<button id="newbadge">↓ Jump to bottom</button>
<div id="livechip">⤓ following live</div>
<script id="session-data" type="application/jsonl">
{jsonl_esc}
</script>
<script>
{shared_js}
</script>
{mermaid_runtime}<script>
{page_store}{JS}
</script>
</body>
</html>
"#,
        title_esc = esc(title),
        version = env!("CARGO_PKG_VERSION"),
        // `</script>` inside the payload would close the tag early.
        jsonl_esc = jsonl.replace("</", "<\\/"),
    )
}

/// Format a byte count for the meta row.
fn human_tokens(n: u64) -> String {
    match n {
        0 => "0".into(),
        n if n >= 1_000_000 => format!("{:.2}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.1}K", n as f64 / 1e3),
        n => n.to_string(),
    }
}

/// User turns in a block list (the sidebar count).
fn count_turns(blocks: &[Block]) -> usize {
    blocks.iter().filter(|b| b.opens_turn()).count()
}

/// Tool calls in a block list, including those absorbed into a thinking turn.
fn count_tools(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            Block::ToolUse { .. } => 1,
            Block::Thinking { tools, .. } => crate::model::run_calls(tools),
            _ => 0,
        })
        .sum()
}

/// The render half of `snapshot`: an already-parsed session → the meta line + block-record
/// JSONL. Shared by the one-shot `snapshot` (parses first) and the incremental live follower
/// (M16, which folds only the delta via a `FollowParser` and passes the result straight here).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_snapshot(
    agent: Agent,
    path: &Path,
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    answers: &crate::engine::session::AnswerReadings,
    m: &crate::metrics::Metrics,
    cwd: &str,
    fold: &FoldPolicy,
    reveal: bool,
    tasks: &crate::engine::TaskList,
) -> (String, Vec<SideEntry>) {
    let session_id = session_id(path);
    // Prefer the repo/dir name as the display title; fall back to the session id
    // when the transcript records no cwd.
    let display = repo_name(cwd).unwrap_or_else(|| session_id.clone());
    let mut meta = meta_json(
        agent,
        &display,
        &session_id,
        cwd,
        count_turns(blocks),
        count_tools(blocks),
        usage_json(m, false),
        tasks,
        json!({ "path": path.display().to_string(), "duration_secs": m.duration_secs }),
    );
    add_answer_usage(&mut meta, answers);
    // The blocks hold only attachment locators; the served/bundle paths load their bytes on
    // demand from this transcript. (A portable `--dump-html` never loads — it shows the name.)
    let transcript = Transcript::open(agent, path);
    build_jsonl(
        blocks,
        user_times,
        turn_durations,
        &answers.turns,
        fold,
        cwd,
        reveal,
        false, // single-file snapshot: no cross-agent links
        Some(&transcript),
        meta,
    )
}

/// The session id — the transcript file stem (the UUID Claude/Codex names it; a compressed
/// rollout's is its plain name's, #s383).
pub(super) fn session_id(path: &Path) -> String {
    claude_replay_core::discover::transcript_stem(path)
        .unwrap_or("session")
        .to_string()
}

/// The repo/directory name for a session cwd (its last path segment), for the page
/// title — `/Users/hong/personal/claude-replay` → `claude-replay`. `None` when the
/// cwd is empty (no title to derive; callers fall back to the session id).
fn repo_name(cwd: &str) -> Option<String> {
    Path::new(cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// The browser-tab / header title — chosen so a human can pick this session out of a row of
/// tabs. A store transcript is named by a bare session id (a UUID, or a Codex `rollout-…`),
/// which is meaningless in a tab, so we show its **project directory** instead (from the
/// recorded cwd); a transcript the user named and pointed at directly keeps its **file stem**.
/// The session name leads (it's the part that survives tab truncation) and the agent label is
/// appended, so a Claude and a Codex view of the same repo stay distinct.
pub fn display_title(agent: Agent, path: &Path) -> String {
    let stem = session_id(path);
    let name = if looks_like_session_id(&stem) {
        // A machine-generated stem names nothing. Ask the agent what the session is called
        // (#106) before falling back to the repo it was working in — a title the user or the
        // agent chose beats a directory name, which is shared by every session in that repo.
        crate::Transcript::open(agent, path.to_path_buf())
            .card()
            .and_then(|c| c.title)
            .or_else(|| {
                discover::first_cwd(path).and_then(|cwd| repo_name(&cwd.display().to_string()))
            })
            .unwrap_or(stem)
    } else {
        stem // a file the user named → the stem is the meaningful name
    };
    // #66: a merely-compatible detection — no in-band owner marker AND not in any
    // known store (e.g. an unknown Claude-format-derived agent's file handed in by
    // path) — is badged honestly rather than passed off as the parsing agent.
    let owned = discover::detection_owned(agent, path);
    if owned {
        format!("{name} · {}", agent.label())
    } else {
        format!("{name} · compatible ({})", agent.label())
    }
}

/// Does a transcript's file stem look machine-generated (a session UUID or a Codex
/// `rollout-…` name) rather than something a human would recognize?
fn looks_like_session_id(stem: &str) -> bool {
    stem.starts_with("rollout-") || is_uuid(stem)
}

/// A 8-4-4-4-12 hex UUID (the Claude/Codex session-id filename shape).
fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Enough to generate + locate one agent's stream. The root and every discovered
/// sub-agent get one; `source` is the transcript the stream is parsed from.
#[derive(Clone)]
pub(super) struct AgentInfo {
    pub(super) id: String,
    pub(super) source: std::path::PathBuf,
    pub(super) title: String,
    pub(super) agent_type: String,
    /// The ancestry from the root down to this agent's parent — `(id, title)` each — for
    /// the breadcrumb. Empty for the root.
    pub(super) ancestors: Vec<(String, String)>,
}

/// A direct child spawned in a source's blocks — enough to register + resolve its own
/// source. NOT recursive: grandchildren live in each child's own source, discovered when
/// that child's stream is generated.
pub(super) struct ChildRef {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) agent_type: String,
    pub(super) source: Option<std::path::PathBuf>,
    /// Whether the sub-agent index holds this agent finished: a **synchronous** `Agent` spawn's
    /// result (and `status: "completed"`) lands inline on its `tool_use`, an async `Task`'s
    /// completion is a later `AgentDone` block, and a call that put it back to work since opens
    /// it again (#s912). The children's `running` flag is its negation.
    pub(super) terminal: bool,
    /// The index holds it waiting on its own background work (#s917), terminal until its next
    /// report: the children's `waiting` flag (#s929).
    pub(super) waiting: bool,
}

/// One entry of a meta record's `children`: `{id, title, type, running}`, and `waiting: true` for
/// an agent waiting on its own background work (#s929). The key is written only when set, as
/// `usage.compacted` is, so a session with no waiting agent serves the record it always did.
fn child_json(
    id: &str,
    description: &str,
    agent_type: &str,
    running: bool,
    waiting: bool,
) -> Value {
    let title = if description.is_empty() {
        agent_type
    } else {
        description
    };
    let mut o = json!({ "id": id, "title": title, "type": agent_type, "running": running });
    if waiting {
        o["waiting"] = json!(true);
    }
    o
}

/// The direct sub-agents spawned in this source (its own `SubAgent` blocks). Drives lazy
/// stream generation — parsing ONE source reveals only its direct children.
fn collect_child_refs(blocks: &[Block]) -> Vec<ChildRef> {
    // Terminal-ness from the sub-agent index (derived from spawn + finish events), not the
    // spawn block's status — the step off reading a back-patched block. Byte-identical: every
    // non-empty-id spawn is in the map, with the same terminal value the back-patch produced.
    let agents = crate::engine::build_sub_agents(blocks);
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::SubAgent(sa) if !sa.agent_id.is_empty() => Some(ChildRef {
                id: sa.agent_id.clone(),
                description: sa.description.clone(),
                agent_type: sa.agent_type.clone(),
                source: None,
                terminal: agents
                    .get(&sa.agent_id)
                    .map(|m| m.status.is_terminal())
                    .unwrap_or(false),
                waiting: agents
                    .get(&sa.agent_id)
                    .is_some_and(|m| m.status == crate::model::AgentStatus::Waiting),
            }),
            _ => None,
        })
        .collect()
}

/// The render half of `agent_stream`: an already-parsed agent (blocks + times + metrics) plus
/// its `AgentInfo` (title / ancestry) → the per-agent stream jsonl (meta with ancestors +
/// running-flagged children + usage, then block records) and the direct child refs. Shared by
/// the one-shot `agent_stream` (parses first) and the incremental live tailer (M16, which
/// folds only the delta via a `FollowParser` and passes the result straight here).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_agent_stream(
    agent: Agent,
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    info: &AgentInfo,
    blocks: &[Block],
    user_times: &[Option<f64>],
    turn_durations: &[Option<u64>],
    answers: &crate::engine::session::AnswerReadings,
    m: &crate::metrics::Metrics,
    tasks: &crate::engine::TaskList,
    assets: Option<&mut AssetSink>,
) -> (String, Vec<ChildRef>) {
    let (mut meta, child_refs) = agent_meta(agent, cwd, info, blocks, m, tasks);
    add_answer_usage(&mut meta, answers);
    // Each agent's attachment locators point into its OWN source transcript; load from there.
    let transcript = Transcript::open(agent, &info.source);
    let (jsonl, _) = build_jsonl_inner(
        blocks,
        user_times,
        turn_durations,
        &answers.turns,
        fold,
        cwd,
        reveal,
        true,
        assets,
        Some(&transcript),
        meta,
    );
    (jsonl, child_refs)
}

/// The ONE place a meta wire record is assembled (#65) — every field shared by the
/// three call shapes (stream/pull/snapshot) is inserted here exactly once, so a new
/// meta field (like #15's `tasks` or #55's `version`, which previously had to be
/// added in three places and once wasn't) cannot drift between paths. The
/// differently-sourced parts arrive as arguments; the per-shape extras via `extra`
/// (serde_json's map is ordered alphabetically on serialize, so key parity is what
/// matters, not insertion order).
#[allow(clippy::too_many_arguments)]
fn meta_json(
    agent: Agent,
    title: &str,
    sid: &str,
    cwd: &str,
    turns: usize,
    tools: usize,
    usage: Value,
    m_tasks: &crate::engine::TaskList,
    extra: Value,
) -> Value {
    let mut o = json!({
        "t": "meta", "title": title, "agent": agent.label(), "sid": sid,
        "cwd": cwd, "turns": turns, "tools": tools,
        "usage": usage,
        "version": env!("CARGO_PKG_VERSION"),
        "tasks": m_tasks.items,
    });
    if let (Value::Object(dst), Value::Object(src)) = (&mut o, extra) {
        for (k, v) in src {
            dst.insert(k, v);
        }
    }
    o
}

/// Add the session's answer speed and most recent answer to a usage object.
fn add_answer_usage(meta: &mut Value, readings: &crate::engine::session::AnswerReadings) {
    add_answer_usage_fields(meta, readings.speeds(), readings.last.as_ref());
}

fn add_answer_usage_fields(
    meta: &mut Value,
    speeds: Vec<crate::engine::session::AnswerSpeed>,
    last: Option<&crate::engine::session::LastAnswer>,
) {
    if !speeds.is_empty() {
        meta["usage"]["ans_speed"] = json!(speeds);
    }
    if let Some(last) = last {
        meta["usage"]["ans_last"] = json!({
            "model": crate::metrics::short_model(&last.model), "tok": last.tok, "ms": last.ms,
        });
    }
}

/// The shared usage sub-object; `with_duration` matches the stream/pull shape
/// (duration inside usage) vs the snapshot shape (top-level duration).
fn usage_json(m: &crate::metrics::Metrics, with_duration: bool) -> Value {
    let mut u = json!({
        "input": human_tokens(m.input_tokens), "output": human_tokens(m.output_tokens),
        "cache_read": human_tokens(m.cache_read_tokens),
        "cost": m.cost_usd.map(|c| m.cost_label(c)), "model": m.model_label(),
    });
    // A null cost alone is ambiguous: it means either no token usage or wholly unpriced usage.
    // Keep the exception key absent for the common complete/no-usage cases, but carry it when the
    // metrics fold omitted at least one token-bearing model so direct sub-agent views retain the
    // same four-state cost semantics as the machine-wide index.
    if m.cost_partial {
        u["cost_partial"] = json!(true);
    }
    // #108. The KEY is omitted (not set to null) when the session never compacted, so a
    // non-compacting session's wire record is unchanged — the property that keeps this
    // feature invisible to every transcript it doesn't apply to.
    if let Some(label) = m.compaction_label() {
        u["compacted"] = json!(label);
    }
    // Credits-billed agents (Qoder) report zero tokens, so credits are their NATIVE cost
    // figure — `cost` above carries the same money converted at the published plan rate
    // (design/qoder-credits-usd.md), and the panel shows both rather than asking a reader to
    // trust the conversion blind. Key omitted when absent, same as `compacted`, so
    // token-billed sessions' wire records are unchanged.
    if let Some(c) = m.credits() {
        u["credits"] = json!(format!("~{c:.2}"));
    }
    // The client's OWN tally (#240), beside ours rather than instead of it. `cost` above stays
    // our per-call sum over the whole transcript; this one is what Claude Code recorded, which
    // is a PREFIX of the session — it stops when the CLI process does. `coverage` is what lets
    // the page say so instead of showing a stale figure as a current one. Key omitted when the
    // transcript records no tally, so every other agent's wire record is unchanged.
    if let Some(r) = m.reported_cost.as_ref() {
        u["reported"] = json!({
            "cost": format!("${:.2}", r.usd),
            "complete": r.complete,
            "epochs": r.epochs,
            "from": r.from_ms,
            "through": r.through_ms,
            "unknown_model": r.unknown_model,
        });
    }
    if m.runtime != crate::metrics::RuntimeInfo::default() {
        let limits = m.runtime.rate_limits.as_ref();
        u["runtime"] = json!({
            "context_left": m.context_left_percent(),
            "context_used_tokens": m.runtime.context_used_tokens,
            "context_window_tokens": m.runtime.context_window_tokens,
            "effort": m.runtime.reasoning_effort.as_deref(),
            "approvals": m.runtime.approval_policy.as_deref(),
            "sandbox": m.runtime.sandbox.as_deref(),
            "permission": m.runtime.permission_profile.as_deref(),
            "mode": m.runtime.collaboration_mode.as_deref(),
            "tier": m.runtime.service_tier.as_deref(),
            "client": m.runtime.client_version.as_deref(),
            "recorded": m.runtime.recorded,
            "plan": limits.and_then(|l| l.plan_type.as_deref()),
            "reached": limits.and_then(|l| l.reached.as_deref()),
            "primary": limits.and_then(|l| l.primary.as_ref()),
            "secondary": limits.and_then(|l| l.secondary.as_ref()),
        });
    }
    if with_duration {
        u["duration_secs"] = json!(m.duration_secs);
    }
    u
}

/// Build a session's `meta` wire record (title / agent / cwd / turn+tool counts / usage / ancestry
/// / children) and its [`ChildRef`]s from the current blocks. This is the cheap O(N)-**count** part
/// of a stream render, separated from the O(N)-**render** of the blocks — so the render-once live
/// path (`/pull`) can rebuild meta each poll (light) while rendering only the changed block tail.
pub(super) fn agent_meta(
    agent: Agent,
    cwd: &str,
    info: &AgentInfo,
    blocks: &[Block],
    m: &crate::metrics::Metrics,
    tasks: &crate::engine::TaskList,
) -> (Value, Vec<ChildRef>) {
    // This agent's spawned children, in launch order, each flagged running (a spawn with
    // no matching completion yet, or one put back to work since its last, #s912) vs done —
    // drives the "Agents ▾" menu (active first).
    let child_refs = collect_child_refs(blocks);
    let children: Vec<Value> = child_refs
        .iter()
        .map(|c| {
            // Running iff the sub-agent index holds it unfinished: neither completion signal
            // fired (an inline-terminal status for a sync `Agent`, an `AgentDone` for an async
            // `Task`), or a later call put it back to work (#s912). Waiting (#s929) iff its
            // latest report said it waits on its own background work.
            child_json(&c.id, &c.description, &c.agent_type, !c.terminal, c.waiting)
        })
        .collect();
    let ancestors: Vec<Value> = info
        .ancestors
        .iter()
        .map(|(id, title)| json!({ "id": id, "title": title }))
        .collect();
    let meta = meta_json(
        agent,
        &info.title,
        &info.id,
        cwd,
        count_turns(blocks),
        count_tools(blocks),
        usage_json(m, true),
        tasks,
        json!({
            "agent_type": &info.agent_type, "ancestors": ancestors, "children": children,
            "path": info.source.display().to_string(),
        }),
    );
    (meta, child_refs)
}

/// Assemble the `/pull` meta wire record from the engine's **maintained** `SessionMeta`
/// (turn/tool counts + children, kept current by the accumulator as the tail advances) +
/// presentation info (title / ancestry / agent label) + metrics — the trivial transform from
/// engine facts to the html client's shape. Produces the same JSON [`agent_meta`] derives by
/// scanning the blocks (the oracle test proves it), without any per-poll block scan; `agent_meta`
/// stays as the block-scan assembler for the `/stream`/bundle paths (and as the oracle).
pub(super) fn assemble_meta(
    agent: Agent,
    cwd: &str,
    info: &AgentInfo,
    sm: &crate::engine::SessionMeta,
    m: &crate::metrics::Metrics,
    tasks: &crate::engine::TaskList,
) -> Value {
    let children: Vec<Value> = sm
        .children
        .iter()
        .map(|c| child_json(&c.id, &c.description, &c.agent_type, c.running, c.waiting))
        .collect();
    let ancestors: Vec<Value> = info
        .ancestors
        .iter()
        .map(|(id, title)| json!({ "id": id, "title": title }))
        .collect();
    meta_json(
        agent,
        &info.title,
        &info.id,
        cwd,
        sm.turns,
        sm.tools,
        usage_json(m, true),
        tasks,
        json!({
            "agent_type": &info.agent_type, "ancestors": ancestors, "children": children,
            "path": info.source.display().to_string(),
        }),
    )
}

/// The `AgentInfo` for a child `c` discovered in `parent`'s source: its title is its
/// description (else its type), and its ancestry is the parent's ancestry + the parent.
pub(super) fn child_info(
    agent: Agent,
    root_path: &Path,
    parent: &AgentInfo,
    c: ChildRef,
) -> Option<AgentInfo> {
    let source = c
        .source
        .or_else(|| discover::subagent_source(agent, root_path, &c.id))?;
    let title = if c.description.is_empty() {
        c.agent_type.clone()
    } else {
        c.description
    };
    let mut ancestors = parent.ancestors.clone();
    ancestors.push((parent.id.clone(), parent.title.clone()));
    Some(AgentInfo {
        id: c.id,
        source,
        title,
        agent_type: c.agent_type,
        ancestors,
    })
}

/// Begins the stand-in for a held file's href. In a record's JSON it reads `\u001f`, which no
/// masking rule touches.
const HELD: char = '\u{1f}';

// The asset sink for the offline bundle — populated by the block emitter (render),
// constructed by `bundle`.
/// De-conflicting writer for embedded attachments in an offline bundle: materializes each
/// attachment into `<bundle>/assets/` under a unique filename and returns its relative
/// `assets/<name>` href. Names that collide across the tree get a `-N` suffix.
pub(super) struct AssetSink {
    dir: std::path::PathBuf,
    used: std::collections::HashMap<String, usize>,
    /// Every name given to a file of this run, in small letters: to macOS `A.txt` and `a.txt` are
    /// one file, and a dump made elsewhere may be copied there.
    taken: std::collections::HashSet<String>,
    /// `Some` for a masked dump (#s1451): a file waits here, under its name, until its stream is
    /// masked, so that what the stream shows to be a secret is covered in it too (`bundle`).
    held: Option<Vec<(String, Vec<u8>)>>,
    /// Of a masked dump: the secrets covered in the files, the files written as they are, and
    /// every file this run wrote.
    secrets: usize,
    as_they_are: Vec<String>,
    written: std::collections::HashSet<std::ffi::OsString>,
}

impl AssetSink {
    fn new(bundle_dir: &Path) -> std::io::Result<Self> {
        let dir = bundle_dir.join("assets");
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            used: std::collections::HashMap::new(),
            taken: std::collections::HashSet::new(),
            held: None,
            secrets: 0,
            as_they_are: Vec::new(),
            written: std::collections::HashSet::new(),
        })
    }

    /// Write `content` under a unique name derived from `name`/`path`; return the
    /// `assets/<file>` href, or `None` if the bytes couldn't be written. A masked dump holds the
    /// file instead and returns a stand-in for the href, which `write_held` replaces.
    fn materialize(
        &mut self,
        name: &str,
        path: Option<&str>,
        content: &LoadedAttachment,
    ) -> Option<String> {
        let bytes: Vec<u8> = match content {
            LoadedAttachment::Text(t) => t.clone().into_bytes(),
            LoadedAttachment::Base64 { b64, .. } => crate::diff::base64_decode(b64)?,
        };
        // Basename only (no traversal); ensure an extension for images.
        let raw = path.unwrap_or(name);
        let mut base = Path::new(raw)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("attachment")
            .to_string();
        if base.is_empty() {
            base = "attachment".into();
        }
        if let LoadedAttachment::Base64 { mime, .. } = content {
            if !base.contains('.') {
                if let Some(ext) = mime.rsplit('/').next().filter(|e| !e.is_empty()) {
                    base = format!("{base}.{ext}");
                }
            }
        }
        if let Some(held) = &mut self.held {
            held.push((base, bytes));
            return Some(format!("{HELD}{}", held.len() - 1));
        }
        self.write(base, &bytes)
    }

    fn write(&mut self, base: String, bytes: &[u8]) -> Option<String> {
        // De-conflict: first use keeps the name, later ones get `-N` before the extension. A name
        // another file already has is passed over (#s1459): the `a-1.txt` a second `a.txt` was
        // given may be what a third file is called, and the other way round.
        let n = self.used.entry(base.clone()).or_insert(0);
        let fname = loop {
            let fname = if *n == 0 {
                base.clone()
            } else {
                match base.rsplit_once('.') {
                    Some((stem, ext)) => format!("{stem}-{n}.{ext}"),
                    None => format!("{base}-{n}"),
                }
            };
            *n += 1;
            if self.taken.insert(fname.to_lowercase()) {
                break fname;
            }
        };
        std::fs::write(self.dir.join(&fname), bytes).ok()?;
        Some(format!("assets/{fname}"))
    }
}

#[cfg(test)]
mod tests {
    /// #255: which option a question's answer picked, and the two things about the recorded
    /// answer that make it less obvious than it looks. Both were measured on one real
    /// four-question call before the rule was written.
    #[test]
    fn an_answer_ticks_its_own_question_s_option_however_it_was_recorded() {
        use crate::model::{Asked, AskedOption, AskedQuestion};
        let q = |header: &str, question: &str, multi: bool, opts: &[&str]| AskedQuestion {
            header: header.into(),
            question: question.into(),
            multi_select: multi,
            options: opts
                .iter()
                .map(|l| AskedOption {
                    label: (*l).into(),
                    description: String::new(),
                    preview: String::new(),
                })
                .collect(),
            answer: None,
            notes: String::new(),
        };
        let asked = Asked {
            unanswered: None,
            said: None,
            questions: vec![
                q("MCP", "Which MCP servers?", true, &["okr", "dms", "none"]),
                q(
                    "Release",
                    "Cut it now, or hold?",
                    false,
                    &["Cut now", "Hold"],
                ),
                // Its option shares a label with the first question's — a naive match against
                // every answer would tick it.
                q("Extras", "Anything else?", false, &["okr", "nothing"]),
            ],
        };
        // The row ids are the question text as the RESULT prose carried it — TRUNCATED.
        let answers = vec![
            serde_json::json!({ "id": "Which MCP serv", "label": "okr, dms" }),
            serde_json::json!({ "id": "Cut it now, or", "label": "Hold" }),
            serde_json::json!({ "id": "Anything else?", "label": "nothing" }),
        ];
        let out = asked_section(&asked, &answers);
        let chosen = |i: usize| -> Vec<String> {
            out[i]["options"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["chosen"] == serde_json::json!(true))
                .map(|o| o["label"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            chosen(0),
            vec!["okr".to_string(), "dms".to_string()],
            "a multi-select answer comes back COMMA-JOINED, so both of its options tick"
        );
        assert_eq!(
            chosen(1),
            vec!["Hold".to_string()],
            "a truncated row id still finds the question it is a prefix of"
        );
        assert_eq!(
            chosen(2),
            vec!["nothing".to_string()],
            "and matching is per QUESTION: the `okr` here is NOT ticked by the first \
             question's answer"
        );
    }

    /// #282: an option's preview rides the card's data when the asker drew one, verbatim, and
    /// is absent otherwise.
    #[test]
    fn an_option_s_preview_rides_the_card() {
        use crate::model::{Asked, AskedOption, AskedQuestion};
        let option = |label: &str, preview: &str| AskedOption {
            label: label.into(),
            description: String::new(),
            preview: preview.into(),
        };
        let asked = Asked {
            questions: vec![AskedQuestion {
                header: "Layout".into(),
                question: "Which layout?".into(),
                multi_select: false,
                options: vec![option("Board", "┌─┐\n└─┘"), option("List", "")],
                answer: Some("Board".into()),
                notes: String::new(),
            }],
            unanswered: None,
            said: None,
        };
        let out = asked_section(&asked, &[]);
        assert_eq!(out[0]["options"][0]["preview"], json!("┌─┐\n└─┘"));
        assert_eq!(out[0]["options"][0]["chosen"], json!(true));
        assert!(out[0]["options"][1].get("preview").is_none(), "{out}");
    }

    /// #280: what an answer the QUESTION carries says — which options it names, and the
    /// reader's own words where it names none. A single-select answer is never split: the
    /// owner's typed reply began "Both - …" and held a comma, and it is neither the option
    /// "Both" nor two answers.
    #[test]
    fn a_carried_answer_reads_as_picks_and_the_reader_s_own_words() {
        use crate::model::{AskedOption, AskedQuestion};
        let q = |multi: bool, opts: &[&str], answer: Option<&str>| AskedQuestion {
            header: String::new(),
            question: "?".into(),
            multi_select: multi,
            options: opts
                .iter()
                .map(|l| AskedOption {
                    label: (*l).into(),
                    description: String::new(),
                    preview: String::new(),
                })
                .collect(),
            answer: answer.map(str::to_string),
            notes: String::new(),
        };
        let read = |q: &AskedQuestion| {
            let (chosen, typed) = super::reading(q);
            let picked: Vec<&str> = q
                .options
                .iter()
                .zip(chosen)
                .filter(|(_, c)| *c)
                .map(|(o, _)| o.label.as_str())
                .collect();
            (picked.join("|"), typed)
        };
        let owner = "Both - knack should ask by default, and say per-skill consent comes later.";
        let cases: [(AskedQuestion, (&str, &str)); 8] = [
            (q(false, &["Yes", "No"], Some("Yes")), ("Yes", "")),
            (
                q(false, &["(a) on init", "Both", "Park it"], Some(owner)),
                ("", owner),
            ),
            (q(false, &["Yes", "No"], None), ("", "")),
            (
                q(true, &["engine", "html", "tui"], Some("engine, tui")),
                ("engine|tui", ""),
            ),
            (
                q(
                    true,
                    &["engine", "html", "tui"],
                    Some("engine, the docs too, tui"),
                ),
                ("engine|tui", "the docs too"),
            ),
            (
                q(
                    true,
                    &["Comment, worklog note", "Edit"],
                    Some("Comment, worklog note, Edit"),
                ),
                ("Comment, worklog note|Edit", ""),
            ),
            (q(true, &["engine", "html"], Some("html")), ("html", "")),
            (
                q(true, &["engine", "html"], Some("engineering, html")),
                ("html", "engineering"),
            ),
        ];
        for (question, (picked, typed)) in cases {
            assert_eq!(
                read(&question),
                (picked.to_string(), typed.to_string()),
                "answer {:?} over options {:?} (multi: {})",
                question.answer,
                question
                    .options
                    .iter()
                    .map(|o| &o.label)
                    .collect::<Vec<_>>(),
                question.multi_select
            );
        }
    }

    use super::{preformatted_runs, user_body_parts};

    /// Helper: the `p` tag of each body part a user turn emits.
    fn shape(text: &str) -> Vec<String> {
        user_body_parts(text)
            .iter()
            .map(|v| v["p"].as_str().unwrap_or("?").to_string())
            .collect()
    }

    /// #s617: a prompt of pictures alone (empty words, the images after it) is a turn named by its
    /// pictures, in the Turns pane and the sticky strip alike: `[image]`, or `[N images]`. Its
    /// record keeps kind `user` and its empty source, so `--json` and the `u:` class still read it
    /// as the person's. Empty words with no picture after them keep their empty label.
    #[test]
    fn a_prompt_of_pictures_alone_is_named_by_its_pictures() {
        let img = || {
            Block::Attachment(crate::model::Attachment {
                given: false,
                lines: None,
                kind: crate::model::AttachmentKind::Image,
                name: "image.png".into(),
                path: None,
                content: AttachmentContent::Deferred {
                    at: 0,
                    index: 0,
                    span: None,
                },
            })
        };
        let file = Block::Attachment(crate::model::Attachment {
            given: false,
            lines: None,
            kind: crate::model::AttachmentKind::File,
            name: "notes.md".into(),
            path: Some("/repo/notes.md".into()),
            content: AttachmentContent::Deferred {
                at: 0,
                index: 0,
                span: None,
            },
        });
        let blocks = vec![
            Block::UserText("first".into()),
            Block::AssistantText("ok".into()),
            Block::UserText(String::new()),
            img(),
            img(),
            Block::AssistantText("two".into()),
            Block::UserText(String::new()),
            img(),
            Block::AssistantText("one".into()),
            Block::UserText(String::new()),
            file,
        ];
        let (jsonl, turns) = build_jsonl(
            &blocks,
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
        let users: Vec<(String, String, String)> = jsonl
            .lines()
            .skip(1)
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|r| r["kind"] == "user")
            .map(|r| {
                (
                    r["kind"].as_str().unwrap_or("").to_string(),
                    r["label"].as_str().unwrap_or("").to_string(),
                    r["src"].as_str().unwrap_or("?").to_string(),
                )
            })
            .collect();
        let user =
            |label: &str, src: &str| ("user".to_string(), label.to_string(), src.to_string());
        assert_eq!(
            users,
            vec![
                user("first", "first"),
                user("[2 images]", ""),
                user("[image]", ""),
                user("", "")
            ]
        );
        let side: Vec<&str> = turns.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(side, vec!["first", "[2 images]", "[image]", ""]);
    }

    /// A pasted terminal box is lifted out of the markdown into a VERBATIM part, and comes
    /// back byte-for-byte. Through markdown it arrived as `│ │`: HTML collapses the padding
    /// runs, so the right-hand edge — the thing that makes it a rectangle — was gone and
    /// unrecoverable. The prose around it stays markdown.
    #[test]
    fn a_pasted_box_is_lifted_out_verbatim() {
        let text = "It printed this:\n\n\
                    ╭──────────────────╮\n\
                    │  code: GVRC-XGRD │\n\
                    │                  │\n\
                    ╰──────────────────╯\n\n\
                    then it hung.";
        assert_eq!(shape(text), vec!["md", "raw", "md"]);
        let parts = user_body_parts(text);
        let raw = parts[1]["x"].as_str().expect("raw part carries text");
        assert!(raw.starts_with('╭') && raw.ends_with('╯'));
        // Every drawn row is the same width — the property markdown destroyed.
        let widths: std::collections::BTreeSet<usize> =
            raw.lines().map(|l| l.chars().count()).collect();
        assert_eq!(widths.len(), 1, "the box is still rectangular: {raw}");
    }

    /// Prose that TALKS ABOUT box characters is not art. Every glyph here sits inside a
    /// code span — the author's own "this is literal" marker, which markdown already
    /// renders correctly — so stripping code spans before the test keeps this prose.
    /// (A real corpus false positive before that exclusion existed.)
    #[test]
    fn prose_about_box_characters_stays_markdown() {
        let text = "  Update `render_table` to emit a rule between rows:\n\
                    \x20 top `┌─┬─┐`, header, `├─┼─┤`, row, bottom `└─┴─┘`.\n\
                    \x20 Use the existing `table_border()` helper for each.";
        assert_eq!(shape(text), vec!["md"]);
    }

    /// Indented prose has the corroborating signal but no ANCHOR — three indented lines
    /// are a wrapped instruction, not a paste. (The other corpus false positive.)
    #[test]
    fn indented_prose_without_an_anchor_stays_markdown() {
        let text = "  You are running unattended. The human is asleep.\n\
                    \x20 Execute the tasks below to completion without stopping.\n\
                    \x20 Skip anything already done; do not create duplicates.";
        assert_eq!(shape(text), vec!["md"]);
        assert!(preformatted_runs(&text.split('\n').collect::<Vec<_>>()).is_empty());
    }

    /// One glyph is an anchor without bulk: a lone rule in a paragraph is typography, and
    /// two art lines are still under the three-line floor. Both stay prose — the tight
    /// direction, where a miss costs only today's rendering.
    #[test]
    fn an_anchor_without_bulk_stays_markdown() {
        assert_eq!(shape("Section one\n────────────\nSection two"), vec!["md"]);
        assert_eq!(shape("┌────┐\n└────┘"), vec!["md"]);
    }

    /// Pasted JSON is the common case — no box art anywhere, just structure and nesting.
    /// Markdown strips the leading indentation of every continuation line, so the blob
    /// arrived flat and unreadable; the structural anchors catch it and it comes back
    /// exactly as pasted.
    #[test]
    fn pasted_json_keeps_its_indentation() {
        let text = "it failed with:\n\
                    {\n\
                    \x20 \"error\": {\n\
                    \x20   \"category\": \"auth\",\n\
                    \x20   \"code\": 2\n\
                    \x20 }\n\
                    }";
        assert_eq!(shape(text), vec!["md", "raw"]);
        let parts = user_body_parts(text);
        let raw = parts[1]["x"].as_str().expect("raw part");
        assert!(
            raw.contains("\n    \"category\": \"auth\","),
            "nesting survives verbatim: {raw}"
        );
    }

    /// The anchors must not fire on prose that merely ends in punctuation. A colon is
    /// deliberately not structural — English sentences end with one constantly.
    #[test]
    fn prose_ending_in_a_colon_is_not_structure() {
        let text = "  Here is what I want:\n\
                    \x20 first, read the file;\n\
                    \x20 then summarize it for me.";
        // `first, read the file;` ends structurally, but one anchor cannot carry a run.
        assert_eq!(shape(text), vec!["md"]);
    }

    /// A fenced block is markdown's own verbatim construct — already correct, with
    /// highlighting — so the detector never reaches inside one.
    #[test]
    fn fenced_art_is_left_to_markdown() {
        let text = "look:\n\n```\n╭────╮\n│ hi │\n╰────╯\n```\n\ndone";
        assert_eq!(shape(text), vec!["md"]);
    }

    /// Every user turn ships its SOURCE beside the rendered parts, so the page can offer
    /// "show as raw" — globally or for one turn — without asking the server for anything.
    /// Markdown rendering is lossy (this indent does not survive it), so the source cannot
    /// be recovered from the HTML and has to travel. Measured at 0.73% of a large session's
    /// record stream.
    #[test]
    fn a_user_turn_ships_its_source_for_the_raw_toggle() {
        use super::{render_blocks, EmitState};
        use crate::fold::FoldPolicy;
        use crate::model::Block;
        let text = "look:\n    indented — markdown would eat this indent";
        let blocks = vec![Block::UserText(text.into())];
        let mut st = EmitState::default();
        let lines = render_blocks(
            &blocks,
            &[Some(1.0)],
            &[],
            &[],
            &FoldPolicy::default(),
            "",
            false,
            false,
            None,
            None,
            &mut st,
        );
        let rec: serde_json::Value = serde_json::from_str(&lines[0]).expect("one wire record");
        assert_eq!(rec["kind"], "user");
        assert_eq!(
            rec["src"], text,
            "the turn carries its own source, byte for byte"
        );
        // And the rendered half is still there beside it — the toggle switches between them.
        assert!(rec["body"].as_array().is_some_and(|b| !b.is_empty()));
    }

    #[test]
    fn quoted_reply_ships_additive_metadata_and_identical_legacy_body() {
        use crate::model::{ReplyContext, ReplyItem, ReplyResponse};
        let text = "<!-- reply 1 -->\n> earlier text\n\nuser comment";
        let context = ReplyContext {
            version: 1,
            items: vec![ReplyItem {
                quote: "earlier text".into(),
                response: Some(ReplyResponse::FollowingText {
                    text: "user comment".into(),
                }),
            }],
            request: None,
            context: String::new(),
        };
        let emit = |block| {
            let lines = render_blocks(
                &[block],
                &[Some(1.0)],
                &[],
                &[],
                &FoldPolicy::default(),
                "",
                false,
                false,
                None,
                None,
                &mut EmitState::default(),
            );
            serde_json::from_str::<serde_json::Value>(&lines[0]).unwrap()
        };
        let old = emit(Block::UserText(text.into()));
        let new = emit(Block::UserReply {
            text: text.into(),
            context: context.clone(),
        });
        assert_eq!(new["src"], text);
        assert_eq!(new["body"], old["body"]);
        assert_eq!(new["kind"], "user");
        assert_eq!(new["turn"], old["turn"]);
        assert_eq!(new["id"], old["id"]);
        assert_eq!(new["reply_context"], serde_json::to_value(context).unwrap());
        assert_eq!(new["label"], "user comment");
    }

    #[test]
    fn reply_labels_are_canonical_and_unicode_safe() {
        use crate::model::{ReplyContext, ReplyItem, ReplyResponse};
        let short = format!("{}a🙂", "🙂".repeat(39));
        let long = "🙂".repeat(81);
        for (response, expected) in [
            (
                Some(ReplyResponse::Comment {
                    text: short.clone(),
                }),
                short,
            ),
            (
                Some(ReplyResponse::FollowingText {
                    text: " first\n comment ".into(),
                }),
                "first comment".into(),
            ),
            (
                Some(ReplyResponse::Comment {
                    text: " \n ".into(),
                }),
                "selected fallback".into(),
            ),
            (None, "selected fallback".into()),
            (
                Some(ReplyResponse::Comment { text: long }),
                format!("{}…", "🙂".repeat(80)),
            ),
        ] {
            let context = ReplyContext {
                version: 1,
                items: vec![ReplyItem {
                    quote: "selected fallback".into(),
                    response,
                }],
                request: Some("unrelated request".into()),
                context: String::new(),
            };
            let block = Block::UserReply {
                text: "complete native envelope".into(),
                context,
            };
            let lines = render_blocks(
                &[block],
                &[Some(1.0)],
                &[],
                &[],
                &FoldPolicy::default(),
                "",
                false,
                false,
                None,
                None,
                &mut EmitState::default(),
            );
            let record: Value = serde_json::from_str(&lines[0]).unwrap();
            assert_eq!(record["label"], expected);
        }
    }

    /// #s895: a turn's label reads as its card renders it — a prompt's, a relayed one's, another
    /// session's and a reply's — the Markdown's marks gone and what they mark kept, and what the
    /// card shows as written (an identifier, a glob, raw HTML) shown as written.
    #[test]
    fn a_turn_label_reads_as_its_card_renders_it() {
        use crate::model::{ReplyContext, ReplyItem};
        let label_of_block = |block: Block| {
            let lines = render_blocks(
                &[block],
                &[Some(1.0)],
                &[],
                &[],
                &FoldPolicy::default(),
                "",
                false,
                false,
                None,
                None,
                &mut EmitState::default(),
            );
            let record: Value = serde_json::from_str(&lines[0]).unwrap();
            record["label"].as_str().unwrap().to_string()
        };
        let prompt = |text: &str| label_of_block(Block::UserText(text.into()));
        let peer = |from: &str, text: &str| {
            label_of_block(Block::PeerText {
                from: from.into(),
                mode: None,
                text: text.into(),
                addr: None,
                relay: None,
            })
        };
        assert_eq!(
            prompt("**ready** to land `0d2410e7`, see [the run](https://example.com/run)"),
            "ready to land 0d2410e7, see the run"
        );
        assert_eq!(
            prompt("## Plan\n- *first* the gate\n- ~~then~~ the suite"),
            "Plan first the gate then the suite"
        );
        assert_eq!(
            prompt("1. read\n2. walk\n\n```rust\nfn main() {}\n```"),
            "1. read 2. walk fn main() {}"
        );
        // A list numbered from 3 keeps its numbers; a block nested in an item, and a table's
        // cells and rows, keep their words apart.
        assert_eq!(prompt("3. read\n4. walk"), "3. read 4. walk");
        assert_eq!(
            prompt("- a\n  - b\n- c\n  1. d\n- e\n  ```\n  x\n  ```\n- f\n  > g"),
            "a b c 1. d e x f g"
        );
        assert_eq!(
            prompt("| a | b |\n|---|---|\n| c | d |\n\nafter"),
            "a b c d after"
        );
        // What the card shows as written stays: an identifier, a glob, a tag, an escape.
        assert_eq!(
            prompt("rename foo_bar_baz in src/*.rs and *.md, keep <div> and \\*"),
            "rename foo_bar_baz in src/*.rs and *.md, keep <div> and *"
        );
        assert_eq!(prompt("a ![chart](c.png) here"), "a [image] chart here");
        // A paste is `[pasted]` beside what was typed, never a link, even with a definition
        // of that name in the prompt.
        assert_eq!(
            prompt("look at **this**\n```pasted\n**raw** paste\n```\n\n[pasted]: /x"),
            "look at this [pasted]"
        );
        // ...inside the person's own fence too, with no escape showing.
        assert_eq!(
            prompt("here is the error:\n```\n````pasted\ninner\n````\n```"),
            "here is the error: [pasted]"
        );
        // A paste stands apart from the lines around it, as its fence does on the card, so a
        // mark opened before it and closed after it marks nothing.
        assert_eq!(prompt("**a\n```pasted\nx\n```\nb**"), "**a [pasted] b**");
        // Another session's message: the name said once, bold or not.
        assert_eq!(
            peer("skua-HD", "**skua-HD** here: `v1.623.0` is out"),
            "skua-HD here: v1.623.0 is out"
        );
        assert_eq!(
            peer("skua-HD", "**ready** for review"),
            "skua-HD: ready for review"
        );
        // A reply's label is its response, or the quote it answers, as written: the card shows a
        // selection literally (`replyHtml`).
        let context = ReplyContext {
            version: 1,
            items: vec![ReplyItem {
                quote: "the **gate** passed".into(),
                response: None,
            }],
            request: None,
            context: String::new(),
        };
        assert_eq!(
            label_of_block(Block::UserReply {
                text: "envelope".into(),
                context,
            }),
            "the **gate** passed"
        );
    }

    /// The overwhelming majority of turns hold no art at all, and those must emit exactly
    /// what they always did: ONE markdown part, byte-identical.
    #[test]
    fn ordinary_prose_emits_one_markdown_part_unchanged() {
        let text = "Please fix the **auth** bug in `src/lib.rs`:\n- check the token path";
        let parts = user_body_parts(text);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0]["h"], super::md_html_user(text));
    }

    use super::serve::{percent_decode, query_get};
    use super::*;
    use crate::model::{Hunk, ToolExecution};

    /// The resumable-render property (render-once foundation, §9): rendering a block list in two
    /// ranges while carrying `EmitState` produces the EXACT same wire records — and the same sidebar
    /// turns — as rendering it whole. This is what lets the live server render committed blocks once
    /// and the open turn from the carried state, instead of re-rendering everything each poll.
    /// #93: a typed prompt's single newlines are literal line breaks (CC preserves
    /// them); assistant markdown keeps the soft-wrap rule.
    #[test]
    fn user_prompt_newlines_are_hard_breaks() {
        assert!(md_html_user("line one\nline two").contains("<br>"));
        assert!(!md_html("line one\nline two").contains("<br>"));
    }

    /// #s108: a Markdown target stays a live link only for the web, mail, or no scheme at all; a
    /// script, a data URL or a local file is drawn as its words, however the scheme is spelt.
    #[test]
    fn a_markdown_link_to_a_script_or_a_file_is_drawn_as_words() {
        for (src, href) in [
            ("[x](https://example.com/a)", "https://example.com/a"),
            ("[x](HTTP://example.com/a)", "HTTP://example.com/a"),
            (
                "[x](mailto:someone@example.com)",
                "mailto:someone@example.com",
            ),
            ("[x](#turn-3)", "#turn-3"),
            ("[x](docs/a:b.md)", "docs/a:b.md"),
            ("[x](?q=a:b)", "?q=a:b"),
        ] {
            let html = md_html(src);
            assert!(
                html.contains(&format!("<a href=\"{href}\"")),
                "{src}: {html}"
            );
            assert!(!html.contains("<span"), "{src}: {html}");
        }
        for (src, words) in [
            ("[x](javascript:alert(1))", ">x</span>"),
            ("[x](JavaScript:alert(1))", ">x</span>"),
            ("[x](java&#x09;script:alert(1))", ">x</span>"),
            ("[x](vbscript:msgbox)", ">x</span>"),
            ("[x](data:text/html;base64,PHNjcmlwdD4=)", ">x</span>"),
            ("[x](file:///etc/hosts)", ">x</span>"),
            ("[x](tel:+15550100)", ">x</span>"),
            ("![x](javascript:alert(1))", ">[image] x</span>"),
        ] {
            let html = md_html(src);
            assert!(!html.contains("<a "), "{src}: {html}");
            assert!(html.contains("<span title=\""), "{src}: {html}");
            assert!(html.contains(words), "{src}: {html}");
        }
        // A refused image inside a live link closes its own span and leaves the link whole.
        assert_eq!(
            md_html("[![x](javascript:alert(1))](https://example.com/)"),
            "<p><a href=\"https://example.com/\" target=\"_blank\" rel=\"noopener noreferrer\">\
             <span title=\"javascript:alert(1)\">[image] x</span></a></p>"
        );
    }

    /// Credits-billed sessions (Qoder): the usage sub-object carries a `credits` key; a
    /// token-billed session's wire record is unchanged (key absent, like `compacted`).
    #[test]
    fn usage_json_carries_credits_only_when_reported() {
        let mut m = crate::metrics::Metrics::default();
        assert!(usage_json(&m, false).get("credits").is_none());
        m.extra.insert("credits_micro".into(), 12_664_262);
        assert_eq!(usage_json(&m, false)["credits"], json!("~12.66"));
    }

    #[test]
    fn usage_json_distinguishes_unpriced_usage_from_no_usage() {
        let mut m = crate::metrics::Metrics::default();
        assert!(
            usage_json(&m, false).get("cost_partial").is_none(),
            "no usage must not acquire a cost state"
        );
        m.cost_partial = true;
        let usage = usage_json(&m, false);
        assert_eq!(usage["cost"], Value::Null);
        assert_eq!(usage["cost_partial"], json!(true));
    }

    #[test]
    fn usage_json_carries_persisted_runtime_snapshot() {
        use crate::metrics::{RateLimitWindow, RateLimits};
        let mut m = crate::metrics::Metrics::default();
        m.runtime.context_window_tokens = Some(200_000);
        m.runtime.context_used_tokens = Some(50_000);
        m.runtime.reasoning_effort = Some("xhigh".into());
        m.runtime.sandbox = Some("danger-full-access".into());
        m.runtime.rate_limits = Some(RateLimits {
            primary: Some(RateLimitWindow {
                used_percent: 12.5,
                window_minutes: 10_080,
                resets_at: Some(1234),
            }),
            ..RateLimits::default()
        });
        let runtime = &usage_json(&m, false)["runtime"];
        assert_eq!(runtime["context_left"], json!(75));
        assert_eq!(runtime["effort"], json!("xhigh"));
        assert_eq!(runtime["primary"]["used_percent"], json!(12.5));
    }

    /// #62: the snapshot says which facts the agent's format records, and the client
    /// version rides along — a declaration alone is enough to emit the object, so a pane
    /// can say "unknown" for a recorded fact it has not seen.
    #[test]
    fn usage_json_carries_the_runtime_declaration_and_client() {
        let mut m = crate::metrics::Metrics::default();
        assert!(usage_json(&m, false).get("runtime").is_none());
        m.runtime.recorded = vec!["effort".into(), "permission".into(), "client".into()];
        m.runtime.client_version = Some("2.1.234".into());
        let runtime = &usage_json(&m, false)["runtime"];
        assert_eq!(
            runtime["recorded"],
            json!(["effort", "permission", "client"])
        );
        assert_eq!(runtime["client"], json!("2.1.234"));
        assert_eq!(runtime["effort"], json!(null));
    }

    #[test]
    fn assistant_phase_is_structural_html_data() {
        let blocks = vec![
            Block::AssistantMessage {
                text: "working".into(),
                phase: AssistantPhase::Commentary,
                inferred: false,
            },
            Block::AssistantMessage {
                text: "done".into(),
                phase: AssistantPhase::Final,
                inferred: false,
            },
            Block::AssistantMessage {
                text: "narrating".into(),
                phase: AssistantPhase::Commentary,
                inferred: true,
            },
        ];
        let out = stream(&blocks, &FoldPolicy::none());
        assert_eq!(out[0]["phase"], json!("commentary"));
        assert_eq!(out[1]["phase"], json!("final"));
        assert!(out[0].get("phaseInferred").is_none());
        assert!(out[1].get("phaseInferred").is_none());
        // An inferred phase is still DATA — it just carries the flag that stops `export.js`
        // from restyling the prose, so a Claude session keeps looking like Claude Code.
        assert_eq!(out[2]["phase"], json!("commentary"));
        assert_eq!(out[2]["phaseInferred"], json!(true));
    }

    #[test]
    fn render_blocks_split_equals_whole() {
        let blocks = vec![
            Block::UserText("first question".into()),
            Block::AssistantText("thinking out loud".into()),
            Block::ToolUse {
                name: "Bash".into(),
                target: "ls".into(),
                diffs: vec![],
                output: Some("a\nb".into()),
                patch: None,
                read_lines: None,
                cwd: String::new(),
                execution: None,
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            },
            Block::UserText("second question".into()),
            Block::AssistantText("done".into()),
        ];
        let times = vec![Some(1.0), Some(2.0)];
        let fold = FoldPolicy::default();
        let r = |bs: &[Block], st: &mut EmitState| {
            render_blocks(
                bs,
                &times,
                &[],
                &[],
                &fold,
                "",
                false,
                false,
                None,
                None,
                st,
            )
        };

        let mut whole_st = EmitState::default();
        let whole = r(&blocks, &mut whole_st);

        // Split after the first turn (as a commit boundary would), carrying state across.
        let k = 3;
        let mut st = EmitState::default();
        let mut split = r(&blocks[..k], &mut st);
        split.extend(r(&blocks[k..], &mut st));

        assert_eq!(
            whole, split,
            "resumable render: split == whole (stable anchors/turns)"
        );
        assert_eq!(
            whole_st.turns, st.turns,
            "sidebar turns identical across the split"
        );
    }

    /// Emit `blocks` to the block-stream JSON (skipping the meta line) with the
    /// given fold policy and no timestamps — the shape the tests assert on. Uses
    /// `reveal = true` (served-mode shape, where file tools carry a `path`).
    fn stream(blocks: &[Block], fold: &FoldPolicy) -> Vec<Value> {
        stream_from(blocks, fold, None)
    }

    /// [`stream`] with an explicit transcript source, for tests whose blocks carry `Deferred`
    /// attachment locators that must be loaded (embedded) at emit time.
    fn stream_from(
        blocks: &[Block],
        fold: &FoldPolicy,
        transcript: Option<&Transcript>,
    ) -> Vec<Value> {
        let times: Vec<Option<f64>> = Vec::new();
        let (jsonl, _turns) = build_jsonl(
            blocks,
            &times,
            &[],
            &[],
            fold,
            "/repo",
            true,
            false,
            transcript,
            json!({ "t": "meta" }),
        );
        jsonl
            .lines()
            .skip(1) // meta line
            .map(|l| serde_json::from_str::<Value>(l).expect("valid JSON block line"))
            .collect()
    }

    /// ORACLE for the `/pull` meta (the byte-identity gate never drives `/pull`, so this test is
    /// the equivalence proof): the meta assembled from the engine's **maintained** `SessionMeta`
    /// must equal, as JSON, the one [`agent_meta`] derives by scanning the blocks — covering the
    /// thinking-absorbed tool count, the spawn-is-a-child-not-a-tool rule, child launch order, and
    /// `running` from both completion signals (a terminal spawn status / a later `AgentDone`).
    #[test]
    fn assemble_meta_equals_agent_meta_oracle() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = |id: &str, status| {
            Block::SubAgent(SubAgent {
                agent_id: id.into(),
                tool_use_id: format!("t_{id}"),
                agent_type: "gp".into(),
                phase: None,
                description: format!("do {id}"),
                prompt: "go".into(),
                status,
                result: None,
                output_file: None,
                blocks: Vec::new(),
                subtree_cost: None,
            })
        };
        let tool = || Block::ToolUse {
            name: "Bash".into(),
            target: "ls".into(),
            diffs: vec![],
            output: Some("out".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let blocks = vec![
            Block::UserText("first".into()),
            tool(), // 1 top-level tool
            Block::Thinking {
                text: "hm".into(),
                duration_secs: Some(2),
                tools: vec![tool(), tool()], // +2 absorbed ⇒ tools == 3
            },
            spawn("a1", AgentStatus::Running), // async child, completed by AgentDone below
            spawn("a2", AgentStatus::Completed), // sync child, terminal on the spawn itself
            Block::AgentDone {
                agent_id: "a1".into(),
                agent_type: "gp".into(),
                description: "do a1".into(),
                status: AgentStatus::Completed,
                result: None,
            },
            Block::UserText("second".into()),
            // #s912: a3 reports, then a message puts it back to work.
            spawn("a3", AgentStatus::AsyncLaunched),
            Block::AgentDone {
                agent_id: "a3".into(),
                agent_type: "gp".into(),
                description: "do a3".into(),
                status: AgentStatus::Completed,
                result: None,
            },
            {
                let mut send = tool();
                if let Block::ToolUse {
                    name,
                    target,
                    output,
                    resumes,
                    ..
                } = &mut send
                {
                    *name = "SendMessage".into();
                    *target = "a3".into();
                    *output = None;
                    *resumes = Some("a3".into());
                }
                send
            },
            // #s929: a4 reports that it waits on its own background work.
            spawn("a4", AgentStatus::AsyncLaunched),
            Block::AgentDone {
                agent_id: "a4".into(),
                agent_type: "gp".into(),
                description: "do a4".into(),
                status: AgentStatus::Waiting,
                result: None,
            },
        ];
        let info = AgentInfo {
            id: "agent-x".into(),
            source: std::path::PathBuf::from("/tmp/x.jsonl"),
            title: "child agent".into(),
            agent_type: "general-purpose".into(),
            ancestors: vec![("root".into(), "root title".into())],
        };
        let mut m = crate::metrics::Metrics::default();
        m.input_tokens = 1234;
        m.output_tokens = 56789;
        m.cache_read_tokens = 42;
        m.cost_usd = Some(1.234);
        m.model = "claude-x".into();
        m.duration_secs = 5;

        // Both assemblers receive the SAME task list (#15) — parity includes it.
        let tasks = crate::engine::TaskList {
            items: vec![crate::engine::TaskItem {
                id: "3".into(),
                subject: "meta parity".into(),
                status: crate::engine::TaskStatus::InProgress,
                ..Default::default()
            }],
            ..Default::default()
        };
        let (oracle, _children) = agent_meta(Agent::CLAUDE, "/repo", &info, &blocks, &m, &tasks);
        let maintained = crate::engine::SessionMeta::build(&blocks);
        let got = assemble_meta(Agent::CLAUDE, "/repo", &info, &maintained, &m, &tasks);
        assert_eq!(
            got, oracle,
            "assemble_meta(SessionMeta) == agent_meta(blocks)"
        );
        assert_eq!(
            oracle["tasks"][0]["subject"], "meta parity",
            "meta carries tasks"
        );
        // Guard the fixture's coverage: the counts exercised the nested/spawn rules.
        assert_eq!(oracle["turns"], 2);
        assert_eq!(
            oracle["tools"], 4,
            "spawns excluded, absorbed tools included"
        );
        assert_eq!(oracle["children"].as_array().unwrap().len(), 4);
        assert_eq!(
            oracle["children"][3],
            json!({ "id": "a4", "title": "do a4", "type": "gp", "running": false, "waiting": true }),
            "a4 waits on its own work (#s929)"
        );
        assert!(
            oracle["children"][0].get("waiting").is_none(),
            "the key is written only when set"
        );
        assert_eq!(
            oracle["children"][2]["running"], true,
            "a3 back to work after its report (#s912)"
        );
        assert_eq!(
            oracle["children"][0]["running"], false,
            "AgentDone cleared a1"
        );
        assert_eq!(
            oracle["children"][1]["running"], false,
            "a2 terminal on spawn"
        );
    }

    /// Write a one-line transcript to a temp file so an attachment `Deferred { at: 0 }` locator
    /// can be loaded from it. Returns the path (the caller removes it).
    fn att_transcript(line: &str) -> std::path::PathBuf {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "cr-html-att-{}-{}.jsonl",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::File::create(&p)
            .unwrap()
            .write_all(format!("{line}\n").as_bytes())
            .unwrap();
        p
    }

    fn bash(cmd: &str, out: &str) -> Block {
        Block::ToolUse {
            name: "Bash".into(),
            target: cmd.into(),
            diffs: vec![],
            output: Some(out.into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        }
    }

    fn subagent(id: &str, children: Vec<Block>) -> Block {
        use crate::model::{AgentStatus, SubAgent};
        Block::SubAgent(SubAgent {
            agent_id: id.into(),
            tool_use_id: format!("t_{id}"),
            agent_type: "gp".into(),
            phase: None,
            description: format!("do {id}"),
            prompt: "go".into(),
            status: AgentStatus::Completed,
            result: None,
            output_file: None,
            blocks: children,
            subtree_cost: None,
        })
    }

    /// The `linked` flag emits a `child: "?session=<id>"` nav link on spawn AND
    /// completion blocks; without it (single-file `--dump-html`) no such link appears.
    #[test]
    fn linked_flag_emits_child_nav_link() {
        use crate::model::AgentStatus;
        let spawn = subagent("a1", vec![]);
        let done = Block::AgentDone {
            agent_id: "a1".into(),
            agent_type: "gp".into(),
            description: "do a1".into(),
            status: AgentStatus::Completed,
            result: None,
        };
        let times: Vec<Option<f64>> = Vec::new();
        let blocks = [spawn, done];
        // linked = true
        let (j, _) = build_jsonl(
            &blocks,
            &times,
            &[],
            &[],
            &FoldPolicy::none(),
            "/r",
            false,
            true,
            None,
            json!({ "t": "meta" }),
        );
        for line in j.lines().skip(1) {
            let o: Value = serde_json::from_str(line).unwrap();
            assert_eq!(o["head"]["child"], json!("?session=a1"), "line: {line}");
            assert_eq!(o["head"]["child_id"], json!("a1"));
        }
        // linked = false → no child link
        let (j2, _) = build_jsonl(
            &blocks,
            &times,
            &[],
            &[],
            &FoldPolicy::none(),
            "/r",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        for line in j2.lines().skip(1) {
            let o: Value = serde_json::from_str(line).unwrap();
            assert!(o["head"].get("child").is_none(), "no child when unlinked");
        }
    }

    /// `collect_child_refs` finds only the source's DIRECT children (grandchildren live in
    /// each child's own source and surface when that child's stream is generated).
    #[test]
    fn collect_child_refs_direct_only() {
        let blocks = vec![
            Block::UserText("root".into()),
            subagent("a1", vec![subagent("a2", vec![])]), // a2 is nested (grandchild)
            subagent("a3", vec![]),
        ];
        let ids: Vec<String> = collect_child_refs(&blocks)
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, vec!["a1", "a3"], "direct children only — not a2");
    }

    /// The offline bundle materializes embedded attachments into `assets/`, decoding
    /// base64, and de-conflicts colliding names with a `-N` suffix.
    #[test]
    fn asset_sink_writes_and_deconflicts() {
        use crate::model::LoadedAttachment;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-assets-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut sink = AssetSink::new(&base).unwrap();
        // Text attachment → written verbatim.
        let h1 = sink
            .materialize("notes.md", None, &LoadedAttachment::Text("hi".into()))
            .unwrap();
        assert_eq!(h1, "assets/notes.md");
        assert_eq!(
            std::fs::read_to_string(base.join("assets/notes.md")).unwrap(),
            "hi"
        );
        // Same name again → de-conflicted.
        let h2 = sink
            .materialize("notes.md", None, &LoadedAttachment::Text("bye".into()))
            .unwrap();
        assert_eq!(h2, "assets/notes-1.md");
        // Base64 image → decoded; extension derived from the mime when missing.
        let h3 = sink
            .materialize(
                "shot",
                None,
                &LoadedAttachment::Base64 {
                    mime: "image/png".into(),
                    b64: "aGk=".into(), // "hi"
                },
            )
            .unwrap();
        assert_eq!(h3, "assets/shot.png");
        assert_eq!(std::fs::read(base.join("assets/shot.png")).unwrap(), b"hi");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #s1459: a name that `-N` made for one file is given to no other, whichever of the two comes
    /// first, and a name that clashes with none stays.
    #[test]
    fn asset_sink_gives_no_name_twice() {
        use crate::model::LoadedAttachment;
        let base = std::env::temp_dir().join(format!("cr-assets-twice-{}", std::process::id()));
        let mut wrong = Vec::new();
        for (names, files) in [
            (
                &["a.txt", "a.txt", "a-1.txt", "b.txt"][..],
                &["a.txt", "a-1.txt", "a-1-1.txt", "b.txt"][..],
            ),
            (
                &["a-1.txt", "a.txt", "a.txt"],
                &["a-1.txt", "a.txt", "a-2.txt"],
            ),
            (
                &["a-1", "a-2", "a", "a", "a"],
                &["a-1", "a-2", "a", "a-3", "a-4"],
            ),
            (
                &["a.txt", "A.txt", "A-1.TXT"],
                &["a.txt", "A-1.txt", "A-1-1.TXT"],
            ),
        ] {
            let _ = std::fs::remove_dir_all(&base);
            let mut sink = AssetSink::new(&base).unwrap();
            let hrefs: Vec<String> = names
                .iter()
                .enumerate()
                .map(|(n, name)| {
                    let text = LoadedAttachment::Text(n.to_string());
                    sink.materialize(name, None, &text).unwrap()
                })
                .collect();
            let held: Vec<String> = hrefs
                .iter()
                .map(|href| std::fs::read_to_string(base.join(href)).unwrap())
                .collect();
            let own: Vec<String> = (0..names.len()).map(|n| n.to_string()).collect();
            let want: Vec<String> = files.iter().map(|f| format!("assets/{f}")).collect();
            if held != own || hrefs != want {
                wrong.push(format!("{names:?}: {hrefs:?} hold {held:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn query_get_parses_pairs() {
        assert_eq!(query_get("session=a1&from=42", "session"), Some("a1"));
        assert_eq!(query_get("session=a1&from=42", "from"), Some("42"));
        assert_eq!(query_get("session=a1", "from"), None);
    }

    /// #s124: an export for a frame sandboxed without its origin names none of the browser's
    /// stores — not even guarded, since a host's lint matches the text — and keeps its state in
    /// memory; the default page still reaches them through the one page store. A diagram's page
    /// is checked too, because it inlines the vendored Mermaid runtime.
    #[test]
    fn a_no_storage_page_names_no_browser_store() {
        const NAMES: [&str; 4] = [
            "localStorage",
            "sessionStorage",
            "indexedDB",
            "document.cookie",
        ];
        let named =
            |text: &str| -> Vec<&str> { NAMES.into_iter().filter(|n| text.contains(n)).collect() };
        let diagram = serde_json::json!({"h": md_html("```mermaid\nflowchart LR\n A --> B\n```")})
            .to_string();
        for jsonl in ["{}", diagram.as_str()] {
            let memory = build_html("t", jsonl, &[], None, PageStore::Memory);
            assert!(
                memory.contains("var crPageStore"),
                "the memory store is emitted"
            );
            assert_eq!(named(&memory), Vec::<&str>::new(), "a --no-storage page");
            let browser = build_html("t", jsonl, &[], None, PageStore::Browser);
            assert_eq!(named(&browser), vec!["localStorage", "sessionStorage"]);
        }
        assert!(build_html("t", &diagram, &[], None, PageStore::Memory)
            .contains("id=\"mermaid-runtime\""));
        // Only the page store may name them: the renderer, its stylesheet, every shared module
        // the pages inline, and the bundle shell all reach a store through `crPageStore`.
        for (source, text) in [
            ("export.js", JS),
            ("export.css", CSS),
            ("shared modules", &super::shared::inline_all()),
            ("page-store-memory.js", PageStore::Memory.script()),
        ] {
            assert_eq!(named(text), Vec::<&str>::new(), "{source}");
        }
        assert_eq!(
            named(&build_bundle_shell("t", "root", false, PageStore::Memory)),
            Vec::<&str>::new()
        );
    }

    /// #s636: the classic page's search field takes no help with its words, as the app shell's two
    /// do (#s635, `ui.rs` `the_search_fields_take_no_correction`): Return steps through hits, and a
    /// query is never prose, so a correction or a capital first letter only gets in the way.
    #[test]
    fn the_classic_search_field_takes_no_correction() {
        let html = build_shell("My session", "root-9f3d", false, false);
        let field = html
            .split("<input id=\"q\" ")
            .nth(1)
            .and_then(|s| s.split('>').next())
            .expect("the classic page's search field");
        for attr in [
            r#"autocomplete="off""#,
            r#"autocorrect="off""#,
            r#"autocapitalize="off""#,
            r#"spellcheck="false""#,
        ] {
            assert!(field.contains(attr), "#q carries {attr}: {field}");
        }
    }

    /// The multi-file shell carries `data-multi`/`data-root` and no inline snapshot;
    /// `live` adds `data-poll` (what `--html` serves); a dump's page omits it.
    #[test]
    fn build_shell_is_multi_file_without_inline() {
        let html = build_shell("My session", "root-9f3d", false, false);
        assert!(html.contains("data-multi=\"1\""), "multi flag");
        assert!(html.contains("data-root=\"root-9f3d\""));
        assert!(!html.contains("data-poll"), "static bundle does not poll");
        // Live served shell polls its stream.
        let live = build_shell("My session", "root-9f3d", true, false);
        assert!(live.contains("data-poll"), "live shell polls: {live:.0}");
        assert!(
            !live.contains("data-pull=\"1\""),
            "stream transport: no data-pull body attr"
        );
        // Live served shell in pull mode carries data-pull (the pull-client transport).
        let pull = build_shell("My session", "root-9f3d", true, true);
        assert!(
            pull.contains("data-pull=\"1\""),
            "pull transport flag: {pull:.0}"
        );
        // The inline session-data script is present but EMPTY (no block stream baked in).
        let inline = html
            .split("id=\"session-data\"")
            .nth(1)
            .and_then(|s| s.split("</script>").next())
            .unwrap_or("");
        assert!(
            !inline.contains("\"t\":\"block\""),
            "shell inlines no blocks: {inline:?}"
        );
    }

    /// #64 the bundle completeness contract: EVERY embedded, non-inline-rendered
    /// object in a transcript — prompt images, tool-result images, `file`
    /// attachments, `plan_file_reference` plans, ExitPlanMode plans — materializes
    /// into the offline bundle's assets/ with a working `att_href` link. (Path-only
    /// attachments like `edited_text_file` carry no embedded bytes — nothing to
    /// dump, by design; portable single-file `--dump-html` stays name-only.)
    #[test]
    fn bundle_materializes_every_embedded_object() {
        use std::io::Write;
        let base = std::env::temp_dir().join(format!("cr-bundle-complete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let sess = base.join("one-of-each.jsonl");
        // Zm9v / YmFy = "foo"/"bar" — tiny valid base64 payloads.
        let jsonl = concat!(
            "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"look\"},{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"image/png\",\"data\":\"Zm9v\"}}]}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"r1\",\"name\":\"Read\",\"input\":{\"file_path\":\"/w/shot.png\"}}]}}\n",
            "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"r1\",\"content\":[{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"image/jpeg\",\"data\":\"YmFy\"}}]}]}}\n",
            "{\"type\":\"attachment\",\"attachment\":{\"type\":\"file\",\"filename\":\"/w/notes.md\",\"displayPath\":\"notes.md\",\"content\":{\"type\":\"text\",\"file\":{\"filePath\":\"/w/notes.md\",\"content\":\"# notes body\"}}}}\n",
            "{\"type\":\"attachment\",\"attachment\":{\"type\":\"plan_file_reference\",\"planFilePath\":\"/p/big-plan.md\",\"planContent\":\"# the referenced plan\"}}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"ep1\",\"name\":\"ExitPlanMode\",\"input\":{\"plan\":\"# the exit plan\"}}]}}\n"
        );
        std::fs::File::create(&sess)
            .unwrap()
            .write_all(jsonl.as_bytes())
            .unwrap();
        let out = base.join("bundle");
        use clap::Parser as _;
        let args = crate::Args::parse_from([
            "claude-replay",
            sess.to_str().unwrap(),
            "--dump-all-html",
            out.to_str().unwrap(),
        ]);
        dump_all_html(&args, &sess).unwrap();
        // Every embedded object landed in assets/.
        let assets: Vec<String> = std::fs::read_dir(out.join("assets"))
            .expect("assets dir exists")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        for expect in ["notes.md", "big-plan.md", "plan.md"] {
            assert!(
                assets
                    .iter()
                    .any(|a| a.contains(expect.trim_end_matches(".md")) || a == expect),
                "missing {expect} in assets: {assets:?}"
            );
        }
        let images = assets
            .iter()
            .filter(|a| a.ends_with(".png") || a.ends_with(".jpg") || a.ends_with(".jpeg"))
            .count();
        assert!(
            images >= 2,
            "prompt + tool-result images materialized: {assets:?}"
        );
        // And each attachment record links its asset.
        let stream_file = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
            .expect("agent stream present");
        let stream = std::fs::read_to_string(stream_file).unwrap();
        let hrefs = stream.matches("\"att_href\":\"assets/").count();
        assert!(
            hrefs >= 5,
            "all five embedded objects linked (got {hrefs}):\n{stream}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// End-to-end: `dump_all_html` writes `index.html` + one `<id>.jsonl` per agent, with
    /// the root's agent blocks carrying `child:` nav links and each child stream holding
    /// its own transcript.
    #[test]
    fn dump_all_html_writes_navigable_bundle() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-bundle-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sess.jsonl");
        let sadir = base.join("sess").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();
        let parent = r##"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_A","name":"Agent","input":{"subagent_type":"gp","description":"Dig in","prompt":"go"}}]}}
{"type":"user","toolUseResult":{"agentId":"a1","status":"async_launched"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_A","content":"async_launched"}]}}
{"type":"queue-operation","operation":"enqueue","content":"<task-notification>\n<task-id>a1</task-id>\n<tool-use-id>toolu_A</tool-use-id>\n<status>completed</status>\n<summary>Agent \"Dig in\" finished</summary>\n<result>ok</result>\n</task-notification>"}
"##;
        std::fs::File::create(&sess)
            .unwrap()
            .write_all(parent.as_bytes())
            .unwrap();
        let child = r##"{"type":"user","message":{"content":"go"}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"c1","name":"Read","input":{"file_path":"/x"}}]}}
"##;
        std::fs::File::create(sadir.join("agent-a1.jsonl"))
            .unwrap()
            .write_all(child.as_bytes())
            .unwrap();

        let out = base.join("bundle");
        use clap::Parser as _;
        let args = crate::Args::parse_from([
            "claude-replay",
            sess.to_str().unwrap(),
            "--dump-all-html",
            out.to_str().unwrap(),
        ]);
        dump_all_html(&args, &sess).unwrap();

        // Files: shell + root stream + child stream.
        assert!(out.join("index.html").is_file(), "index.html written");
        assert!(out.join("sess.jsonl").is_file(), "root stream written");
        assert!(out.join("a1.jsonl").is_file(), "child stream written");

        // Root stream: the agent blocks link to the child.
        let root = std::fs::read_to_string(out.join("sess.jsonl")).unwrap();
        let agent_lines: Vec<Value> = root
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|o| o["head"]["badge"] == json!("Agent"))
            .collect();
        assert_eq!(agent_lines.len(), 2, "spawn + completion");
        for o in &agent_lines {
            assert_eq!(o["head"]["child"], json!("?session=a1"));
        }

        // Root meta lists its children (for the "Agents ▾" menu) with a running flag, and
        // has no ancestors (it is the root breadcrumb origin).
        let root_meta: Value = serde_json::from_str(root.lines().next().unwrap()).unwrap();
        assert_eq!(root_meta["ancestors"], json!([]), "root has no ancestors");
        assert_eq!(root_meta["children"][0]["id"], json!("a1"));
        assert_eq!(
            root_meta["children"][0]["running"],
            json!(false),
            "a1 completed → not running"
        );

        // Child stream: its own meta + the Read tool block; its ancestry points at the root.
        let cj = std::fs::read_to_string(out.join("a1.jsonl")).unwrap();
        let recs: Vec<Value> = cj
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect();
        assert_eq!(recs[0]["sid"], json!("a1"), "child meta sid");
        // #81: every live/bundle meta carries its transcript path — the header's
        // click-to-copy writes THIS (an absent path used to flash "copied" over an
        // empty clipboard write).
        assert!(
            recs[0]["path"]
                .as_str()
                .is_some_and(|p| p.ends_with(".jsonl")),
            "child meta path: {:?}",
            recs[0]["path"]
        );
        assert_eq!(
            recs[0]["ancestors"],
            json!([{ "id": "sess", "title": "sess · compatible (claude)" }]),
            "child breadcrumb points at the root (titled by session name + agent)"
        );
        // The lone Read folds into an activity-span record (#57); its tool block
        // rides nested inside the span's body.
        assert!(
            cj.contains(r#""tool":"Read""#),
            "child transcript rendered: {recs:?}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn mermaid_bundle_runtime_tracks_all_sessions() {
        use clap::Parser as _;
        let base = std::env::temp_dir().join(format!("cr-mermaid-bundles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let diagram = "```mermaid\nflowchart LR\n A[Sample] --> B[Result]\n```";
        for (name, root_has_diagram, child_has_diagram) in [
            ("none", false, false),
            ("root", true, false),
            ("child", false, true),
        ] {
            let dir = base.join(name);
            let children = dir.join("sess/subagents");
            std::fs::create_dir_all(&children).unwrap();
            let source = dir.join("sess.jsonl");
            let message = |text: &str| {
                serde_json::json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}}).to_string() + "\n"
            };
            let root = message(if root_has_diagram { diagram } else { "A synthetic root without a diagram." })
                + "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"spawn\",\"name\":\"Agent\",\"input\":{\"subagent_type\":\"gp\",\"description\":\"Sample child\",\"prompt\":\"Sample work\"}}]}}\n"
                + "{\"type\":\"user\",\"toolUseResult\":{\"agentId\":\"a1\",\"status\":\"async_launched\"},\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"spawn\",\"content\":\"async_launched\"}]}}\n";
            std::fs::write(&source, root).unwrap();
            std::fs::write(
                children.join("agent-a1.jsonl"),
                message(if child_has_diagram {
                    diagram
                } else {
                    "A synthetic child without a diagram."
                }),
            )
            .unwrap();
            let output = dir.join("bundle");
            let args = crate::Args::parse_from([
                "agent-replay",
                source.to_str().unwrap(),
                "--dump-all-html",
                output.to_str().unwrap(),
            ]);
            dump_all_html(&args, &source).unwrap();
            let html = std::fs::read_to_string(output.join("index.html")).unwrap();
            assert!(
                output.join("a1.jsonl").exists(),
                "the child must be included: {name}"
            );
            assert_eq!(
                html.contains("id=\"mermaid-runtime\""),
                root_has_diagram || child_has_diagram,
                "runtime presence for {name}"
            );
            if !root_has_diagram && !child_has_diagram {
                assert!(
                    html.len() < 1_000_000,
                    "a no-diagram shell grew to {} bytes",
                    html.len()
                );
            }
        }
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn dump_all_html_keeps_reused_codex_agent_paths_distinct() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-codex-bundle-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let sessions = base.join("sessions/2026/07/29");
        std::fs::create_dir_all(&sessions).unwrap();
        let parent = sessions.join("rollout-parent.jsonl");
        let child_a = sessions.join("rollout-child-a.jsonl");
        let child_b = sessions.join("rollout-child-b.jsonl");
        std::fs::write(
            &parent,
            concat!(
                r#"{"type":"session_meta","payload":{"id":"parent","cwd":"/repo","source":"cli"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-1","arguments":"{\"task_name\":\"review\",\"message\":\"review first\"}"}}"#,
                "\n",
                r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-1","agent_thread_id":"child-a","agent_path":"/root/review","kind":"started"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-1","output":"{\"task_name\":\"/root/review\"}"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"agent_message","author":"/root/review","content":[{"type":"input_text","text":"Message Type: FINAL_ANSWER\nPayload:\nPASS"}]}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call","name":"spawn_agent","namespace":"collaboration","call_id":"spawn-2","arguments":"{\"task_name\":\"review\",\"message\":\"review second\"}"}}"#,
                "\n",
                r#"{"type":"event_msg","payload":{"type":"sub_agent_activity","event_id":"spawn-2","agent_thread_id":"child-b","agent_path":"/root/review","kind":"started"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"spawn-2","output":"{\"task_name\":\"/root/review\"}"}}"#,
                "\n",
            ),
        )
        .unwrap();
        for (child, id, body) in [
            (&child_a, "child-a", "first child body"),
            (&child_b, "child-b", "second child body"),
        ] {
            std::fs::write(
                child,
                format!(
                    "{}\n{}\n",
                    json!({
                        "type": "session_meta",
                        "payload": {
                            "id": id,
                            "cwd": "/repo",
                            "source": {
                                "subagent": {
                                    "thread_spawn": {
                                        "parent_thread_id": "parent",
                                        "agent_path": "/root/review",
                                        "agent_nickname": "Nash"
                                    }
                                }
                            }
                        }
                    }),
                    json!({
                        "type": "response_item",
                        "payload": {
                            "type": "message",
                            "role": "user",
                            "content": [{"type": "input_text", "text": body}]
                        }
                    })
                ),
            )
            .unwrap();
        }

        let out = base.join("bundle");
        use clap::Parser as _;
        let args = crate::Args::parse_from([
            "claude-replay",
            parent.to_str().unwrap(),
            "--dump-all-html",
            out.to_str().unwrap(),
        ]);
        dump_all_html(&args, &parent).unwrap();

        assert!(out.join("index.html").is_file());
        assert!(out.join("rollout-parent.jsonl").is_file());
        assert!(out.join("child-a.jsonl").is_file());
        assert!(out.join("child-b.jsonl").is_file());

        let root = std::fs::read_to_string(out.join("rollout-parent.jsonl")).unwrap();
        let root_meta: Value = serde_json::from_str(root.lines().next().unwrap()).unwrap();
        assert_eq!(root_meta["agent"], json!("codex"));
        assert_eq!(
            root_meta["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|child| child["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            vec!["child-a", "child-b"]
        );
        assert!(
            root_meta["children"]
                .as_array()
                .unwrap()
                .iter()
                .all(|child| child["running"] == json!(true)),
            "persistent Codex agents have no terminal lifecycle event"
        );
        let links = root
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|record| record["head"]["badge"] == json!("Agent"))
            .filter_map(|record| record["head"]["child"].as_str().map(str::to_string))
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            links,
            [
                "?session=child-a".to_string(),
                "?session=child-b".to_string()
            ]
            .into_iter()
            .collect()
        );

        for (child_id, body) in [
            ("child-a", "first child body"),
            ("child-b", "second child body"),
        ] {
            let child_stream =
                std::fs::read_to_string(out.join(format!("{child_id}.jsonl"))).unwrap();
            let child_meta: Value =
                serde_json::from_str(child_stream.lines().next().unwrap()).unwrap();
            assert_eq!(child_meta["sid"], json!(child_id));
            assert_eq!(child_meta["ancestors"][0]["id"], json!("rollout-parent"));
            assert!(
                child_stream.contains(body),
                "{child_id} transcript rendered"
            );
        }

        std::fs::remove_dir_all(base).unwrap();
    }

    /// Regression: a **synchronous** `Agent` spawn signals completion *inline* on its
    /// `tool_result` (`toolUseResult.status == "completed"` + `agentId`), with **no** later
    /// `<task-notification>` and therefore no `AgentDone` block. The "Agents ▾" running flag
    /// must still read `false` — it reads the spawn's own terminal status, not only the
    /// (absent) `AgentDone`. Before the fix, such an agent showed "running" forever.
    #[test]
    fn sync_agent_spawn_is_not_running() {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-syncagent-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sess = base.join("sess.jsonl");
        let sadir = base.join("sess").join("subagents");
        std::fs::create_dir_all(&sadir).unwrap();
        // Spawn + inline completed result (mirrors the real `Agent` tool: no task-notification).
        let parent = r##"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_S","name":"Agent","input":{"subagent_type":"gp","description":"Map APIs","prompt":"go"}}]}}
{"type":"user","toolUseResult":{"agentId":"s1","status":"completed","content":"the report"},"message":{"content":[{"type":"tool_result","tool_use_id":"toolu_S","content":"the report"}]}}
"##;
        std::fs::File::create(&sess)
            .unwrap()
            .write_all(parent.as_bytes())
            .unwrap();
        std::fs::File::create(sadir.join("agent-s1.jsonl"))
            .unwrap()
            .write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"go\"}}\n")
            .unwrap();

        let out = base.join("bundle");
        use clap::Parser as _;
        let args = crate::Args::parse_from([
            "claude-replay",
            sess.to_str().unwrap(),
            "--dump-all-html",
            out.to_str().unwrap(),
        ]);
        dump_all_html(&args, &sess).unwrap();

        let root = std::fs::read_to_string(out.join("sess.jsonl")).unwrap();
        // Exactly ONE agent line (the spawn) — no separate completion event exists.
        let agent_lines = root
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|o| o["head"]["badge"] == json!("Agent"))
            .count();
        assert_eq!(
            agent_lines, 1,
            "sync spawn has no separate completion block"
        );
        let root_meta: Value = serde_json::from_str(root.lines().next().unwrap()).unwrap();
        assert_eq!(root_meta["children"][0]["id"], json!("s1"));
        assert_eq!(
            root_meta["children"][0]["running"],
            json!(false),
            "sync Agent completed inline → not running"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    fn tool(name: &str, target: &str) -> Block {
        Block::ToolUse {
            name: name.into(),
            target: target.into(),
            diffs: vec![],
            output: Some("out".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        }
    }

    /// A sub-agent spawn emits the "Agent" badge + `type: description` preview + a
    /// "launched" chip (never the terminal status); its completion emits a separate
    /// AgentDone block with the "completed" chip. The JS renders badge+preview via its
    /// `head.badge` branch.
    #[test]
    fn agent_spawn_and_done_emit_badge_preview_and_status_chip() {
        use crate::model::{AgentStatus, SubAgent};
        let spawn = Block::SubAgent(SubAgent {
            agent_id: "a1".into(),
            tool_use_id: "t".into(),
            agent_type: "general-purpose".into(),
            phase: None,
            description: "Design the engine".into(),
            prompt: "go".into(),
            status: AgentStatus::Completed, // back-patched; must NOT surface as "done"
            result: None,
            output_file: None,
            blocks: vec![],
            subtree_cost: None,
        });
        let s = stream(&[spawn], &FoldPolicy::none());
        assert_eq!(s[0]["head"]["badge"], json!("Agent"));
        assert_eq!(
            s[0]["head"]["preview"],
            json!("general-purpose: Design the engine")
        );
        assert_eq!(s[0]["head"]["chips"], json!([{ "x": "launched" }]));

        let done = Block::AgentDone {
            agent_id: "a1".into(),
            agent_type: "general-purpose".into(),
            description: "Design the engine".into(),
            status: AgentStatus::Completed,
            result: Some("done.".into()),
        };
        let d = stream(&[done], &FoldPolicy::none());
        assert_eq!(d[0]["head"]["badge"], json!("Agent"));
        assert_eq!(d[0]["head"]["chips"], json!([{ "x": "completed" }]));
    }

    #[test]
    fn every_tool_fold_carries_its_display_name_as_data_tool() {
        // The `tool` field drives the client-side tool-use filter; it must match the
        // fold header's display name (Edit/MultiEdit → "Update", others verbatim).
        let cases = [
            ("Bash", "Bash"),
            ("Read", "Read"),
            ("Edit", "Update"),
            ("MultiEdit", "Update"),
            ("Write", "Write"),
            ("Skill", "Skill"),
            ("Task", "Task"),
            ("Agent", "Agent"),
            ("WebFetch", "WebFetch"), // a generic tool keeps its own name
        ];
        for (name, want) in cases {
            let out = stream(&[tool(name, "x")], &FoldPolicy::none());
            assert_eq!(out[0]["tool"], json!(want), "tool={name}");
        }
        // Non-tool blocks carry no `tool` attribute.
        let out = stream(&[Block::AssistantText("hi".into())], &FoldPolicy::none());
        assert!(
            out[0].get("tool").is_none(),
            "assistant text has no data-tool"
        );
    }

    fn edit_with_patch() -> Block {
        Block::ToolUse {
            name: "Edit".into(),
            target: "src/x.rs".into(),
            diffs: vec![],
            output: None,
            patch: Some(vec![Hunk {
                file: None,
                old_start: 10,
                new_start: 10,
                lines: vec![
                    " context".into(),
                    "-gone".into(),
                    "+added one".into(),
                    "+added two".into(),
                ],
            }]),
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        }
    }

    /// #s155: a publish that removed files from its artifact carries the count on its head, as a
    /// change does, and the names in a note; a publish that removed nothing carries neither.
    #[test]
    fn an_artifact_publish_that_removed_files_says_so() {
        let publish = |removed: Vec<String>| Block::ToolUse {
            name: "Artifact".into(),
            target: "Deck".into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: Some(Box::new(crate::model::Published {
                name: "Deck".into(),
                url: "https://example.test/artifact/x".into(),
                description: String::new(),
                icon: String::new(),
                removed,
                edits_applied: None,
            })),
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(
            &[
                publish(vec!["old/a.json".into(), "old/b.json".into()]),
                publish(vec![]),
            ],
            &FoldPolicy::pages_default(),
        );
        assert_eq!(
            out[0]["head"]["chips"],
            json!([{ "c": "del", "x": "−2 files" }]),
            "the count on the head"
        );
        assert_eq!(
            out[0]["body"],
            json!([{ "p": "note", "x": "Removed from the artifact: old/a.json, old/b.json" }]),
            "the names in the body"
        );
        assert!(out[1]["head"].get("chips").is_none(), "{}", out[1]["head"]);
        assert_eq!(out[1]["body"], json!([]));
    }

    /// #s182: an Artifact publish that edited a file of the artifact draws the edit as an Edit
    /// card does — the change on the head, its summary and the diff in the body — and, when the
    /// result applied fewer edits than were sent, says so and claims no count on the head.
    #[test]
    fn an_artifact_edit_draws_its_diff_and_says_when_fewer_were_applied() {
        let edit = |applied: Option<usize>| Block::ToolUse {
            name: "Artifact".into(),
            target: "Deck".into(),
            diffs: vec![
                ("title: Draft\n".into(), "title: Final\n".into()),
                ("v: 1\n".into(), "v: 2\n".into()),
            ],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: Some(Box::new(crate::model::Published {
                name: "Deck".into(),
                url: "https://example.test/artifact/x".into(),
                description: String::new(),
                icon: String::new(),
                removed: Vec::new(),
                edits_applied: applied,
            })),
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(
            &[edit(Some(2)), edit(Some(1))],
            &FoldPolicy::pages_default(),
        );
        assert_eq!(
            out[0]["head"]["artifact"]["url"],
            "https://example.test/artifact/x"
        );
        assert_eq!(
            out[0]["head"]["chips"],
            json!([{ "c": "add", "x": "+2" }, { "c": "del", "x": "−2" }]),
            "the change on the head"
        );
        let body = out[0]["body"].as_array().unwrap();
        assert_eq!(
            body[0],
            json!({ "p": "note", "x": "Added 2 lines, removed 2 lines" })
        );
        assert_eq!(body[1]["p"], "diff", "{}", out[0]["body"]);
        assert!(
            out[1]["head"].get("chips").is_none(),
            "short: no count claimed, {}",
            out[1]["head"]
        );
        let body = out[1]["body"].as_array().unwrap();
        assert_eq!(body[0], json!({ "p": "note", "x": "Applied 1 of 2 edits" }));
        assert_eq!(body[1]["p"], "diff", "the diff asked for, under the note");
    }

    #[test]
    fn fold_structure_marks_kind_and_default_open() {
        let fold = FoldPolicy::default();
        let blocks = vec![
            Block::UserText("hi".into()),
            bash("ls", "a\nb"),
            edit_with_patch(),
        ];
        let out = stream(&blocks, &fold);

        // User prose: an always-open card, not a fold.
        assert_eq!(out[0]["kind"], "user");
        assert!(out[0].get("fold").is_none(), "user turn is not a fold");

        // Bash folds by default (data-open 0); Edit opens by default (data-open 1).
        assert_eq!(out[1]["kind"], "bash");
        assert_eq!(out[1]["fold"], json!(true));
        assert_eq!(out[1]["open"], json!(0), "bash starts collapsed");

        assert_eq!(out[2]["kind"], "edit");
        assert_eq!(out[2]["open"], json!(1), "edit starts expanded");

        // --full unfolds everything.
        let full = stream(&blocks, &FoldPolicy::none());
        assert_eq!(full[1]["open"], json!(1), "--full opens bash too");
    }

    #[test]
    fn tool_execution_status_and_duration_are_structured_header_chips() {
        use crate::model::{ToolDuration, ToolExecution, ToolStatus};
        let mut block = bash("cargo test", "boom");
        let Block::ToolUse { execution, .. } = &mut block else {
            unreachable!()
        };
        *execution = Some(ToolExecution {
            status: Some(ToolStatus::Failed),
            exit_code: Some(7),
            duration: Some(ToolDuration {
                secs: 0,
                nanos: 42_000_000,
            }),
            outside_sandbox: false,
            hidden_failure: None,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        });
        let out = stream(&[block], &FoldPolicy::default());
        assert!(out[0]["head"]["chips"]
            .as_array()
            .unwrap()
            .contains(&json!({"c": "fail", "x": "exit 7 · 42ms"})));
    }

    /// #s993 (Hong's choice on #s994): a Claude call's head carries its time as a plain chip, read
    /// from its record's timestamp and its result record's, as a Codex call's head carries the
    /// duration its rollout records: an edit's card and a command's inside its run. Parsed from a
    /// hand-written transcript through the public entry, so the page code is the Codex path's.
    #[test]
    fn a_claude_call_s_head_carries_its_time() {
        let lines = [
            r#"{"type":"user","cwd":"/w","timestamp":"2026-12-11T09:59:59.000Z","message":{"role":"user","content":"rename the tern field"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:00:00.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"/w/tern.rs","old_string":"a","new_string":"b"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-11T10:12:34.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"e1","content":"The file /w/tern.rs has been updated."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:12:34.500Z","message":{"role":"assistant","content":[{"type":"text","text":"Renamed; now counting."}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:12:35.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"count-terns --all"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-11T10:29:25.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"42"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-11T10:29:26.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Renamed and counted."}]}}"#,
        ];
        let path = std::env::temp_dir().join(format!("cr-s993-html-{}.jsonl", std::process::id()));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let blocks = crate::parse_session_as(crate::Agent::CLAUDE, &path)
            .unwrap()
            .blocks();
        let _ = std::fs::remove_file(&path);
        fn heads(v: &Value, out: &mut Vec<Value>) {
            match v {
                Value::Object(o) => {
                    if let Some(h) = o.get("head") {
                        out.push(h.clone());
                    }
                    o.values().for_each(|x| heads(x, out));
                }
                Value::Array(a) => a.iter().for_each(|x| heads(x, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        for record in stream(&blocks, &FoldPolicy::default()) {
            heads(&record, &mut all);
        }
        let timed = |time: &str| {
            all.iter().any(|h| {
                h["chips"]
                    .as_array()
                    .is_some_and(|c| c.contains(&json!({"x": time})))
            })
        };
        assert!(timed("12m 34s"), "the edit's head: {all:#?}");
        assert!(timed("16m 50s"), "the command's head: {all:#?}");
    }

    /// #s1107 (Hong's choice on #s1102): a call whose `call-started` came a second or more after
    /// its call record wears a muted note beside its time chip, "waited" and the wait in the
    /// chip's own words, classed `wait` so the app shell draws it in its badge column, which a
    /// phone keeps. A wait under a second, or no `call-started`, gives none. The time chip is
    /// what it was, from the call's record to its result.
    #[test]
    fn a_call_that_waited_a_second_wears_a_wait_note() {
        let lines = [
            r#"{"type":"user","cwd":"/w","timestamp":"2026-12-17T01:00:00.000Z","message":{"role":"user","content":"count the terns"}}"#,
            r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:06.600Z","toolUseId":"b1","name":"Bash","input":{"command":"count-terns --north"},"promptUuid":"u1","lastRowUuid":"u1"}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:05.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"count-terns --north"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-17T01:00:08.250Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b1","content":"42"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:09.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"b2","name":"Bash","input":{"command":"count-terns --south"}}]}}"#,
            r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:10.000Z","toolUseId":"b2","name":"Bash","input":{"command":"count-terns --south"},"promptUuid":"u1","lastRowUuid":"u1"}"#,
            r#"{"type":"user","timestamp":"2026-12-17T01:00:10.500Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b2","content":"7"}]}}"#,
            r#"{"type":"call-started","sessionId":"s","timestamp":"2026-12-17T01:00:11.900Z","toolUseId":"b3","name":"Bash","input":{"command":"count-terns --east"},"promptUuid":"u1","lastRowUuid":"u1"}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:11.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"b3","name":"Bash","input":{"command":"count-terns --east"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-17T01:00:13.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b3","content":"2"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:14.000Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"b4","name":"Bash","input":{"command":"count-terns --west"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-17T01:00:15.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"b4","content":"1"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-17T01:00:16.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Fifty-two."}]}}"#,
        ];
        let path = std::env::temp_dir().join(format!("cr-s1107-html-{}.jsonl", std::process::id()));
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let blocks = crate::parse_session_as(crate::Agent::CLAUDE, &path)
            .unwrap()
            .blocks();
        let _ = std::fs::remove_file(&path);
        fn heads(v: &Value, out: &mut Vec<Value>) {
            match v {
                Value::Object(o) => {
                    if let Some(h) = o.get("head") {
                        out.push(h.clone());
                    }
                    o.values().for_each(|x| heads(x, out));
                }
                Value::Array(a) => a.iter().for_each(|x| heads(x, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        for record in stream(&blocks, &FoldPolicy::default()) {
            heads(&record, &mut all);
        }
        let chips = |flag: &str| -> Vec<Value> {
            all.iter()
                .find(|h| h["target"].as_str().is_some_and(|t| t.contains(flag)))
                .unwrap_or_else(|| panic!("the {flag} call's head: {all:#?}"))["chips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        };
        for (flag, time, note, why) in [
            ("--north", "3.25s", Some("waited 1.60s"), "1.6 s: the note"),
            (
                "--south",
                "1.50s",
                Some("waited 1s"),
                "exactly a second, its call-started after its call record: the note",
            ),
            ("--east", "2s", None, "0.9 s: no note"),
            ("--west", "1s", None, "no call-started: no note"),
        ] {
            let c = chips(flag);
            let at = c.iter().position(|c| c == &json!({"x": time}));
            assert!(at.is_some(), "{flag}: the time chip as it was: {c:?}");
            let waits: Vec<&Value> = c.iter().filter(|c| c["c"] == "wait").collect();
            match note {
                Some(note) => {
                    assert_eq!(waits, vec![&json!({"c": "wait", "x": note})], "{why}");
                    assert_eq!(
                        c.get(at.unwrap() + 1),
                        Some(&json!({"c": "wait", "x": note})),
                        "{flag}: right after the time chip: {c:?}"
                    );
                }
                None => assert!(waits.is_empty(), "{why}: {c:?}"),
            }
        }
        // A run's own line carries no note: the wait is the call's.
        assert!(
            !all.iter().any(|h| h["target"]
                .as_str()
                .is_none_or(|t| !t.contains("count-terns"))
                && h["chips"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|c| c["c"] == "wait"))),
            "only a call's head wears the note: {all:#?}"
        );
    }

    /// #s1398 (Hong's choice on #s1400): a call a hook allowed at its permission prompt wears a note
    /// of the `wait` class right after its time chip, ahead of how long it waited; a call without
    /// the mark wears none.
    #[test]
    fn a_call_a_hook_allowed_wears_a_note_before_its_wait() {
        use crate::model::{ToolDuration, ToolExecution, ToolStatus};
        let chips = |hook: bool, wait: Option<ToolDuration>| -> Vec<Value> {
            let mut block = bash("count-terns --north", "42");
            let Block::ToolUse { execution, .. } = &mut block else {
                unreachable!()
            };
            *execution = Some(ToolExecution {
                status: Some(ToolStatus::Completed),
                duration: Some(ToolDuration { secs: 3, nanos: 0 }),
                wait,
                allowed_by_hook: hook,
                ..ToolExecution::NONE
            });
            let records = stream(&[block], &FoldPolicy::default());
            let text = serde_json::to_string(&records).unwrap();
            assert_eq!(text.contains("allowed by a hook"), hook, "{text}");
            fn waits(v: &Value, out: &mut Vec<Value>) {
                match v {
                    Value::Object(o) if o.get("c") == Some(&json!("wait")) => out.push(v.clone()),
                    Value::Object(o) => o.values().for_each(|x| waits(x, out)),
                    Value::Array(a) => a.iter().for_each(|x| waits(x, out)),
                    _ => {}
                }
            }
            let mut out = Vec::new();
            records.iter().for_each(|r| waits(r, &mut out));
            out
        };
        let (hook, waited) = (
            json!({"c": "wait", "x": "allowed by a hook"}),
            json!({"c": "wait", "x": "waited 12s"}),
        );
        let wait = Some(ToolDuration { secs: 12, nanos: 0 });
        assert_eq!(chips(true, wait), [hook.clone(), waited.clone()], "both");
        assert_eq!(chips(true, None), [hook], "the hook's alone");
        assert_eq!(chips(false, wait), [waited], "the wait's alone");
        assert!(chips(false, None).is_empty(), "neither");
    }

    /// #s381: a Bash call that ran outside the sandbox its session ran with carries a classed chip
    /// after its execution summary, which the app shell draws as a badge and the classic page in
    /// its own colour; one that did not carries none.
    #[test]
    fn a_call_outside_the_sandbox_carries_a_sandbox_chip() {
        use crate::model::{ToolExecution, ToolStatus};
        let with = |outside| {
            let mut block = bash("curl https://tern.example/nests", "42");
            let Block::ToolUse { execution, .. } = &mut block else {
                unreachable!()
            };
            *execution = Some(ToolExecution {
                status: Some(ToolStatus::Completed),
                exit_code: Some(0),
                duration: None,
                outside_sandbox: outside,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            });
            stream(&[block], &FoldPolicy::default())[0]["head"]["chips"].clone()
        };
        let marked = with(true);
        let chips = marked.as_array().unwrap();
        assert_eq!(
            chips.last(),
            Some(&json!({"c": "sandbox", "x": crate::model::OUTSIDE_SANDBOX})),
            "{marked}"
        );
        assert!(
            !with(false)
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["c"] == "sandbox"),
            "only an outside call is marked"
        );
        // A run holding such a call wears the mark on its own line too, so it shows closed.
        let mut call = bash("curl https://tern.example/nests", "42");
        if let Block::ToolUse { execution, .. } = &mut call {
            *execution = Some(ToolExecution {
                status: None,
                exit_code: None,
                duration: None,
                outside_sandbox: true,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            });
        }
        let run = Block::Thinking {
            text: String::new(),
            duration_secs: Some(3),
            tools: vec![bash("ls nests", "north.txt"), call],
        };
        let out = stream(&[run], &FoldPolicy::default());
        assert!(
            out[0]["head"]["chips"].as_array().is_some_and(
                |c| c.contains(&json!({"c": "sandbox", "x": crate::model::OUTSIDE_SANDBOX}))
            ),
            "{}",
            out[0]["head"]
        );
    }

    /// #s827: a Bash call whose output reported a failure its exit code hid carries a classed
    /// chip saying what it reported, before the sandbox mark, and never the `fail` chip, which
    /// stays the status's; a run holding such calls says failed tests first.
    #[test]
    fn a_call_whose_output_reported_a_hidden_failure_carries_a_hiddenfail_chip() {
        use crate::model::{HiddenFailure, ToolExecution, ToolStatus};
        let execution = |status, hidden, outside| ToolExecution {
            status,
            exit_code: None,
            duration: None,
            outside_sandbox: outside,
            hidden_failure: hidden,
            stop_timing_unknown: false,
            wait: None,
            allowed_by_hook: false,
        };
        let call = |e: Option<ToolExecution>| {
            let mut block = bash("cargo test 2>&1 | tail -5", "test result: FAILED");
            if let Block::ToolUse { execution, .. } = &mut block {
                *execution = e;
            }
            block
        };
        // The classed chips alone: a head also carries plain ones (its output's size).
        let chips = |b: Block| {
            let all = stream(&[b], &FoldPolicy::default())[0]["head"]["chips"].clone();
            let classed: Vec<Value> = all
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c.get("c").is_some())
                .collect();
            json!(classed)
        };
        let hidden = |x: &str| json!({"c": "hiddenfail", "x": x});
        let sandbox = json!({"c": "sandbox", "x": crate::model::OUTSIDE_SANDBOX});
        let tests = chips(call(Some(execution(
            None,
            Some(HiddenFailure::Tests),
            true,
        ))));
        assert_eq!(
            tests,
            json!([hidden(crate::model::REPORTED_FAILED_TESTS), sandbox]),
            "the mark alone, before the sandbox's"
        );
        let other = chips(call(Some(execution(
            None,
            Some(HiddenFailure::Other),
            false,
        ))));
        assert_eq!(other, json!([hidden(crate::model::REPORTED_A_FAILURE)]));
        assert_eq!(
            chips(call(None)),
            json!([]),
            "a call without it is not marked"
        );
        // A call the result already failed keeps its failure chip and wears the mark beside it.
        let failed = chips(call(Some(execution(
            Some(ToolStatus::Failed),
            Some(HiddenFailure::Tests),
            false,
        ))));
        let failed = failed.as_array().unwrap();
        assert_eq!(failed[0]["c"], "fail", "{failed:?}");
        assert!(failed.contains(&hidden(crate::model::REPORTED_FAILED_TESTS)));
        // A run says what its calls reported, failed tests first, whatever their order.
        let run = |tools| Block::Thinking {
            text: String::new(),
            duration_secs: Some(3),
            tools,
        };
        let line = |b: Block| {
            stream(&[b], &FoldPolicy::default())[0]["head"]["chips"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|c| c["c"] == "hiddenfail")
                .collect::<Vec<_>>()
        };
        let mixed = run(vec![
            call(Some(execution(None, Some(HiddenFailure::Other), false))),
            call(Some(execution(None, Some(HiddenFailure::Tests), false))),
            call(None),
        ]);
        assert_eq!(
            line(mixed),
            vec![hidden(crate::model::REPORTED_FAILED_TESTS)]
        );
        let lint = run(vec![
            call(None),
            call(Some(execution(None, Some(HiddenFailure::Other), false))),
        ]);
        assert_eq!(line(lint), vec![hidden(crate::model::REPORTED_A_FAILURE)]);
        assert!(line(run(vec![call(None)])).is_empty());
    }

    /// §8.8 per-kind keylines: the emitter tags each fold with `kind` (→ `data-kind`),
    /// and the stylesheet paints a per-kind keyline in BOTH fold states, with the
    /// filter hit applied as a CLASS override (`!important`), never an inline box-shadow
    /// — so the two rules don't fight.
    #[test]
    fn per_kind_keyline_attr_and_class() {
        let out = stream(
            &[edit_with_patch(), bash("ls", "x"), tool("Read", "/f")],
            &FoldPolicy::none(),
        );
        assert_eq!(out[0]["kind"], "edit");
        assert_eq!(out[1]["kind"], "bash");
        assert_eq!(out[2]["kind"], "read");
        // The keyline hues are keyed off data-kind in the stylesheet, in both states.
        assert!(CSS.contains(".fold[data-kind=\"edit\"]"), "edit keyline");
        assert!(CSS.contains(".fold[data-kind=\"read\"]"), "read keyline");
        assert!(
            CSS.contains(".fold-h.filter-hit") && CSS.contains("!important"),
            "filter hit must be a class override, not inline"
        );
        // No inline box-shadow keyline may be emitted (it would beat the class rule).
        assert!(
            !out.iter().any(|b| b.to_string().contains("box-shadow")),
            "keylines come from the stylesheet, not inline"
        );
    }

    /// §8.2 an authored-open fold emits `open:1` (the driver), and the renderer sets its
    /// header target to the expanded pre-wrap form inline — collapsed is one ellipsized
    /// line, expanded wraps — synced by `setFold` on every toggle.
    #[test]
    fn open_fold_wrap_contract() {
        // Edit opens by default.
        let out = stream(&[edit_with_patch()], &FoldPolicy::default());
        assert_eq!(out[0]["open"], json!(1));
        // The JS renders the expanded target inline and keeps it in sync.
        assert!(
            JS.contains("pre-wrap") && JS.contains("overflowWrap"),
            "setFold/renderBlock sync the expanded header target inline"
        );
        // The stylesheet no longer hard-codes the expanded target via a data-open rule
        // (that treatment moved to inline JS per §8.2).
        assert!(
            !CSS.contains(".fold[data-open=\"1\"] > .fold-h .tool-target"),
            "expanded target is inline now, not a CSS descendant rule"
        );
    }

    /// The fixed top bar abbreviates a bare session UUID to its first group. Codex puts the
    /// same UUID at the end of `rollout-<datetime>-<uuid>`, so that trailing group must win
    /// over blindly taking the stem's first eight characters (`rollout-`).
    /// #98: unpinned, a growth above the viewport that nobody scrolled for (an image decoding,
    /// a late reflow) is healed by putting the last anchor the reader settled on back at its
    /// offset — the same body observer that heals the pinned tail. The anchor is refreshed per
    /// scroll frame and per apply, and cleared the moment a scroll begins so a resize heard
    /// between a scroll and its frame cannot undo the scroll.
    /// #114: the classic page's small cap expansions ride with folds and raws across a reload.
    #[test]
    fn cap_expansions_survive_a_reload() {
        assert!(JS.contains("caps: Array.from(capOpen), seen: records.length"));
        assert!(JS.contains("if (Array.isArray(vs0.caps)) capOpen = new Set(vs0.caps);"));
    }

    /// #99: a turn's chrome never enters a selection — a drag across a one-line prompt selected
    /// the caret, the time, "{}" and "#" as separate lines.
    #[test]
    fn turn_chrome_never_enters_a_selection() {
        let css = include_str!("../html/export.css");
        assert!(css.contains(".uturn .caret, .uturn .ts, .uturn .rawbtn, .uturn .alink, .fold-h .alink, .morebtn, .clampbtn, .codebar { user-select: none; }"));
    }

    /// #104: above the shared haystack limit the classic page searches on Enter.
    #[test]
    fn a_large_session_searches_on_enter() {
        // The shared limit, which a case may lower for one page with `?liveSearchLimit` (#308).
        assert!(
            JS.contains("function searchIsLive() { return haystackChars() <= liveSearchLimit; }")
        );
        assert!(JS.contains("|| shared.LIVE_SEARCH_LIMIT;"));
        // #308: the Enter that runs a pending search also steps.
        assert!(JS.contains("if (totalHits) stepHit(e.shiftKey ? -1 : 1);"));
        assert!(JS.contains("recSize.push(shared.recordTextSize(b));"));
        assert!(JS.contains("if (e.key === \"Enter\" && pendingSearch) {"));
    }

    /// #112: the classic page's time formatting is the shared module's.
    #[test]
    fn times_are_the_shared_modules() {
        assert!(JS.contains("var fmtTime = shared.fmtTime;"));
        assert!(JS.contains("var fmtDur = shared.fmtDur;"));
        assert!(super::shared::SHARED
            .iter()
            .any(|(name, _)| *name == "time"));
    }

    /// #121: the request-for-input card is the shared module's on the classic page too — the
    /// words live in `shared/interaction.js`, not in either page.
    #[test]
    fn the_request_for_input_card_is_the_shared_modules() {
        assert!(JS.contains("if (shared.isInteraction(head.interaction)) {"));
        assert!(JS.contains(
            "fb.insertAdjacentHTML(\"beforeend\", shared.interactionHtml(head.interaction, head.target, CLASSIC_INTERACTION));"
        ));
        assert!(
            !JS.contains("Waiting for user input"),
            "the classic page takes the card's words from the shared module"
        );
        let module = super::shared::shared_source("interaction").unwrap();
        assert!(module.contains(r#"const WAITING_TITLE = "Waiting for user input";"#));
        assert!(CSS.contains(".irq-answers {"));
    }

    /// #122: the result body — the ⎿ gutter and the output beside it — is one rule in
    /// `shared/parts.js`, and the classic page (the reference for the shape) runs it.
    #[test]
    fn the_result_body_is_the_shared_modules() {
        assert!(JS.contains(
            r#"host.insertAdjacentHTML("beforeend", shared.resultBodyHtml("", CLASSIC_RESULT));"#
        ));
        assert!(JS.contains(
            r#"var CLASSIC_RESULT = { result: "result", lead: "lead", box: "resultbox" };"#
        ));
        // The mark lives in the module, nowhere else: two pages, one vocabulary.
        assert!(
            !JS.contains("\"⎿\""),
            "the classic page takes the gutter glyph from the shared module, never its own literal"
        );
        let module = super::shared::shared_source("parts").unwrap();
        assert!(module.contains(r#"const RESULT_MARK = "⎿";"#));
        assert!(CSS.contains(".result > .resultbox { flex: 1; min-width: 0; }"));
    }

    /// #117: the classic page reads a tool head through the shared module — the display name
    /// and the chips are one vocabulary with the app shell's state pill.
    #[test]
    fn tool_heads_are_the_shared_module() {
        assert!(JS.contains("shared.toolHead(head).chips.forEach(function (c) {"));
        assert!(JS.contains("var toolName = shared.toolHead(head).name;"));
        // …and nowhere else: a head's chips reach the page only through the module, so the two
        // pages cannot drift back into reading the wire's chip text each in its own way.
        assert!(
            !JS.contains("head.chips"),
            "the classic page reads a head's chips through the shared module, never directly"
        );
        assert!(super::shared::SHARED
            .iter()
            .any(|(name, _)| *name == "tool-head"));
        // The launch event is not liveness (present.rs spawn_chip): an async spawn's chip reads
        // "launched" whatever its status, so the module groups it with the terminal words.
        let module = super::shared::shared_source("tool-head").unwrap();
        assert!(module.contains(r#"const DONE_WORDS = new Set(["completed", "done", "finished", "stopped", "launched", "waiting"]);"#));
        // #s929: the waiting report's head has a state of its own.
        assert!(module.contains(r#"status === WAITING_WORD ? "waiting""#));
        assert!(!module.contains("RUNNING_WORDS"));
    }

    /// #111: the classic page's haystack rules are the shared module's.
    #[test]
    fn search_haystack_is_the_shared_modules() {
        assert!(JS.contains(
            "function ownTextParts(b) { return shared.ownTextParts(b, shared.stripTags); }"
        ));
        assert!(JS.contains("var directMask = shared.directMask;"));
        assert!(JS.contains("var countOcc = shared.countOcc;"));
        assert!(super::shared::SHARED
            .iter()
            .any(|(name, _)| *name == "search"));
    }

    /// #109: the classic page's "user turns as raw" preference is the shared reading
    /// preference (one key with the app shell), its pre-#109 key folded in once.
    #[test]
    fn raw_user_turns_is_a_shared_reading_preference() {
        assert!(JS.contains("var rawUser = reading.rawUser;"));
        assert!(JS.contains("wide: \"claude-replay-export-wide\", rawUser: RAW_KEY }, lsDel);"));
        assert!(
            JS.contains("JSON.stringify({ size: ms, wrap: wrap, wide: wide, rawUser: rawUser })")
        );
        assert!(!JS.contains("lsSet(RAW_KEY"));
    }

    /// #108: the classic page's caps run on the shared module — split, label, rows, memory —
    /// keeping its own class names and its DOM-walking ordinal stamping.
    #[test]
    fn caps_are_the_shared_modules() {
        assert!(JS.contains("var split = shared.capSplit(rows, cap);"));
        assert!(JS.contains(
            "var btn = el(\"button\", \"morebtn\", shared.capLabel(split.hidden.length, toLine));"
        ));
        assert!(JS.contains(
            "return shared.numRowsHtml(rows, CLASSIC_ROWS); // Rust-escaped + syntect spans"
        ));
        assert!(JS.contains("return shared.diffRowsHtml(rows, CLASSIC_ROWS, CLASSIC_MARKS);"));
        assert!(JS.contains("var MAX_BUFFER_LINES = shared.MAX_BUFFER_LINES;"));
        assert!(JS.contains("if (shared.capOpenHas(capOpen, recId, k)) expandMore(btns[k]);"));
        assert!(JS.contains("shared.rememberCap(capOpen, blk67.id, more.dataset.ord, hiddenLineCount(hidden67, more));"));
        assert!(super::shared::SHARED
            .iter()
            .any(|(name, _)| *name == "parts"));
    }

    /// #98: a growth the reader did not cause is healed against the last anchor they settled
    /// on, whether they are following the tail or reading. Since #140 step 4 this page owns
    /// none of that machinery — the anchor, the observers and the healing are the shared
    /// engine's, and the rule is pinned where it now lives. The page's side of the contract is
    /// that it hands the engine an element whose size change carries the signal.
    #[test]
    fn unpinned_growth_is_healed_by_the_last_anchor() {
        let engine = super::shared::shared_source("virtual-window").expect("the engine is shared");
        // Following: the tail moved away and is converged back on. Reading: what they are
        // looking at moved, and the anchor puts it back.
        assert!(engine.contains(
            "if (this.following && this.gapToBottom() <= 1) return;\n    this.transact(\"displaced\", { spontaneous: true });"
        ));
        // The position is KEPT — a change heard after the fact is measured against where the
        // reader was, not against the view it has already moved (#196 stage 2: a spontaneous
        // transaction takes `P` as stored, and the placement adds the reader's scroll since it
        // was read; the engine's own mutations re-read it first, and every transaction re-reads
        // it where it left the reader).
        assert!(engine.contains("if (options.spontaneous) return this.position;"));
        // A page laid out anew since `P` was read is not read again (#s886).
        assert!(engine.contains(
            "if (!this.position || (!held && this.position.at !== this.readTop() && !this.inFlight())) {"
        ));
        assert!(engine.contains(
            "if (this.position && this.relaidSince(this.position, options)) return this.position;\n      this.position = this.captureDomAnchor() || this.modelAnchor();"
        ));
        assert!(engine.contains(
            "if (held && this.anchorResolves(held)) { this.readLanding(held); held.at = this.inFlight() ? this.wrote.to : this.readTop(); held.width = this.mount.getBoundingClientRect().width; held.seen = performance.now(); return; }"
        ));
        // …and this page hands over the two elements whose size changes carry it: the mounted
        // run, and the whole document for a growth in the chrome AROUND it.
        assert!(JS.contains(
            "mount: { top: topPad, window: vwin, bottom: botPad, content: document.body },"
        ));
        assert!(
            !JS.contains("viewAnchor"),
            "the page keeps no anchor of its own"
        );
    }

    #[test]
    fn topbar_snips_codex_rollout_to_uuid_prefix() {
        // The shortener is a shared module since #50 (html/shared/ids.js), inlined into every
        // page ahead of the page script; the page reads it rather than keeping a copy.
        let ids = super::shared::shared_source("ids").expect("the ids module is in SHARED");
        assert!(
            ids.contains(r"(?:^|-)([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
                && ids.contains("return uuid ? uuid[1]")
                && JS.contains("var snipId = shared.snipId;"),
            "the session id shortener extracts a trailing UUID's first group"
        );
    }

    /// The search box supports the `uatow:` prefix (#367): a run of distinct letters at the
    /// start — u (user+command), a (assistant), t (think+act), o (every tool kind), w (whole
    /// words) — in any order, `o(…)` narrowing the tools, with a leading `:` escaping it. The
    /// contract with the JS: the one parser, the kind-based gate, and a tooltip that teaches it.
    #[test]
    fn search_supports_scoped_and_whole_word_prefixes() {
        // #111: the scope classes and the word rules moved to html/shared/search.js; the
        // scope PARSER stays the page's.
        let search = super::shared::shared_source("search").unwrap();
        #[allow(non_snake_case)]
        let SEARCH = search;
        // #367: the grammar is the shared module's prefix reader (design/in-session-search.md §8)
        // — the letter run at the start, `o(…)` for tools, the leading-colon escape.
        assert!(
            SEARCH.contains("function parsePrefix")
                && SEARCH.contains("function querySpans")
                && JS.contains("shared.splitQuery(q.value, undefined, resolveSearchTools)"),
            "the order-free letter-run grammar is the one parser — the shared module's (#101, #367)"
        );
        assert!(
            SEARCH.contains(r#"if (s.charAt(lead) === ":" && s.length > lead + 1) {"#),
            "a leading colon escapes the prefix (owner, #302)"
        );
        assert!(
            JS.contains("var q = shared.splitQuery(v, undefined, resolveSearchTools);"),
            "the page runs the shared split (#118)"
        );
        assert!(
            SEARCH.contains("function directMask")
                && SEARCH.contains(r#"k === "user" || k === "command""#)
                && SEARCH.contains(r#"k === "assistant""#)
                && SEARCH.contains(r"^(bash|edit|write|read|skill|tool)$"),
            "scope gating maps u/a/t/o onto the record kinds via one class table"
        );
        assert!(
            JS.contains("recSearchParts")
                && JS.contains("function countRec")
                && JS.contains("each absorbed child tool owns its command/output"),
            "thinking prose and absorbed tool content have independent search projections"
        );
        assert!(
            SEARCH.contains("function wholeAt")
                && SEARCH.contains(r"const WORD = /^[\p{L}\p{N}\p{M}_]/u;")
                && JS.contains("whole words"),
            "w: uses explicit Unicode-aware word boundaries"
        );
        assert!(
            build_shell("t", "root", false, false).contains("uatow: prefix"),
            "the search box tooltip mentions the scope syntax"
        );
    }

    /// The scope's visible face: four type checkboxes plus a whole-word toggle that
    /// rewrite the `uatow:` prefix in the box (#367: b, r and e are gone — `o(…)` names tools),
    /// and lights up reading back the active letters when a prefix is typed by hand.
    /// The box stays the single source of truth — one parser feeds both faces.
    #[test]
    fn search_scope_dropdown_mirrors_the_prefix() {
        let shell = build_shell("t", "root", false, false);
        for id in [
            "id=\"qscope\"",
            "id=\"qscopemenu\"",
            "id=\"qs-u\"",
            "id=\"qs-a\"",
            "id=\"qs-t\"",
            "id=\"qs-o\"",
            "id=\"qs-w\"",
        ] {
            assert!(
                shell.contains(id),
                "the dropdown is in the search box: {id}"
            );
        }
        assert!(
            shell.contains("user messages")
                && shell.contains("agent responses")
                && shell.contains("thinking")
                && shell.contains("tools (o)")
                && shell.contains("whole words (w)")
                && !shell.contains("id=\"qs-b\"")
                && !shell.contains("bash output"),
            "the type choices and whole-word modifier are named, letters included"
        );
        assert!(
            JS.contains("applyScopeFromMenu") && JS.contains("syncQScope"),
            "checkbox changes rewrite the prefix; typing re-checks the boxes"
        );
        assert!(
            JS.contains("classCounts") && JS.contains("function updateScopeCounts"),
            "every choice shows the current query's per-class hit count"
        );
        for id in ["qsn-u", "qsn-a", "qsn-t", "qsn-o"] {
            assert!(shell.contains(id), "the count slot exists: {id}");
        }
        assert!(
            shell.contains("<svg") && !shell.contains("scope \u{25be}"),
            "the trigger is a funnel icon, not a letter readback"
        );
        assert!(
            JS.contains("search(q.value); syncQScope();"),
            "typing re-derives the dropdown state from the box"
        );
        assert!(
            CSS.contains(".qscope.on") && CSS.contains("#qscopemenu.on"),
            "the active trigger and the open menu are styled"
        );
    }

    /// Search stepping is RECORD-first and EVERY press MOVES: the hit-record list (from
    /// the record-text counts) drives the ▲▼/⏎ walk; per record the walk visits each
    /// rendered mark once — or the record itself, once, when the DOM could mark nothing —
    /// then crosses to the next hit record. No record is skipped (the old walk cycled
    /// among the few markable blocks and rebuilt the window once per skip, freezing the
    /// page) and no press stalls in place (an occurrence the DOM cannot address is not a
    /// separate stop).
    #[test]
    fn search_stepping_is_record_first_and_every_press_moves() {
        assert!(
            JS.contains("EVERY press MOVES"),
            "the stall-free contract is stated where the walk lives"
        );
        assert!(
            JS.contains("never skip"),
            "a mark-less hit record gets a landing"
        );
        assert!(
            JS.contains("at most one") && !JS.contains("while (tries++"),
            "boundary crosses are bounded — the unbounded skip scan is gone"
        );
    }

    /// A queued in-flight prompt streams as kind "queue" — an always-open marker
    /// (not a fold, no turn id), carrying the prompt text as its body.
    #[test]
    fn queue_marker_streams_as_always_open_kind() {
        let blocks = vec![Block::QueueEvent {
            text: "fix the table".into(),
        }];
        let out = stream(&blocks, &FoldPolicy::default());
        assert_eq!(out[0]["kind"], "queue");
        assert!(out[0].get("fold").is_none(), "queue marker is not a fold");
        assert!(out[0].get("turn").is_none(), "queue marker is not a turn");
        let html = out[0]["body"][0]["h"].as_str().unwrap();
        assert!(html.contains("fix the table"), "carries the text: {html}");
    }

    /// #374: an attachment the adapter says the USER handed over (Claude: an `@`-mentioned file,
    /// a pasted image's original; Codex: a declared file) carries a `Handed` bytes stamp; one
    /// the agent's context merely points at (a Claude compaction `Ref`) keeps the `File` stamp
    /// the allowlist and containment narrow. Without a transcript there is no adapter to ask.
    #[test]
    fn an_attachment_the_user_handed_over_is_stamped_as_handed() {
        use crate::model::{Attachment, AttachmentKind};
        let att_given = |kind, path: &str, given| {
            Block::Attachment(Attachment {
                given,
                lines: None,
                kind,
                name: "x".into(),
                path: Some(path.into()),
                content: AttachmentContent::None,
            })
        };
        let att = |kind, path: &str| att_given(kind, path, false);
        let fsig = |agent, b: Block| -> String {
            let line = r#"{"type":"user","message":{"content":"hi"}}"#;
            let src = Transcript::open(agent, att_transcript(line));
            let out = stream_from(&[b], &FoldPolicy::none(), Some(&src));
            out[0]["head"]["att_fsig"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        let handed = |agent, kind, path: &str| {
            let s = fsig(agent, att(kind, path));
            (
                sig::verify(sig::Cap::Handed, path, Some(&s)),
                sig::verify(sig::Cap::File, path, Some(&s)),
            )
        };
        use crate::Agent;
        let pasted = "/h/.claude/uploads/s-1/0a1b-image.png";
        assert_eq!(
            handed(Agent::CLAUDE, AttachmentKind::Image, pasted),
            (true, false)
        );
        // #s836: a Claude `file` attachment is the person's only where the fold found their
        // prompt naming it after an `@` (`given`); the same record for a file read back after a
        // compaction keeps the `File` stamp the allowlist narrows.
        assert_eq!(
            handed(Agent::CLAUDE, AttachmentKind::File, "/d/notes.md"),
            (false, true),
            "a file the person did not give is only mentioned"
        );
        let given = fsig(
            Agent::CLAUDE,
            att_given(AttachmentKind::File, "/d/notes.md", true),
        );
        assert!(sig::verify(sig::Cap::Handed, "/d/notes.md", Some(&given)));
        assert!(!sig::verify(sig::Cap::File, "/d/notes.md", Some(&given)));
        assert_eq!(
            handed(Agent::CLAUDE, AttachmentKind::Ref, "/d/notes.md"),
            (false, true)
        );
        assert_eq!(
            handed(Agent::CLAUDE, AttachmentKind::Edited, "/d/a.rs"),
            (false, true)
        );
        assert_eq!(
            handed(Agent::CODEX, AttachmentKind::Ref, "/d/spec.pdf"),
            (true, false)
        );
        assert_eq!(
            handed(Agent::CODEX, AttachmentKind::Image, "/d/shot.png"),
            (true, false)
        );
        let none = stream(&[att(AttachmentKind::Image, pasted)], &FoldPolicy::none());
        let s = none[0]["head"]["att_fsig"].as_str().unwrap_or("");
        assert!(!sig::verify(sig::Cap::Handed, pasted, Some(s)));
    }

    /// A surfaced attachment streams as kind "attachment". On a served page it carries
    /// the payload (`att_text`) or reveal path to act on; on a portable export
    /// (`reveal == false`) only the name is emitted.
    #[test]
    fn attachment_streams_payload_only_when_served() {
        // A real transcript carrying the `file` body; the block holds only a `Deferred` locator.
        let line = r#"{"type":"attachment","attachment":{"type":"file","filename":"/w/notes.md","displayPath":"notes.md","content":{"type":"text","file":{"filePath":"/w/notes.md","content":"hello"}}}}"#;
        let tpath = att_transcript(line);
        let src = Transcript::open(crate::Agent::CLAUDE, &tpath);
        let file = Block::Attachment(crate::model::Attachment {
            given: false,
            lines: None,
            kind: crate::model::AttachmentKind::File,
            name: "notes.md".into(),
            path: Some("/w/notes.md".into()),
            content: AttachmentContent::Deferred {
                at: 0,
                index: 0,
                span: None,
            },
        });
        // Served (reveal = true): name + downloadable flag + inline text (loaded) + path.
        let served = stream_from(std::slice::from_ref(&file), &FoldPolicy::none(), Some(&src));
        assert_eq!(served[0]["kind"], "attachment");
        assert!(served[0].get("fold").is_none(), "attachment is not a fold");
        let h = &served[0]["head"];
        assert_eq!(h["att_name"], "notes.md");
        assert_eq!(h["att_dl"], json!(true));
        assert_eq!(h["att_text"], "hello");
        assert_eq!(h["att_path"], "/w/notes.md");

        // Exported (reveal = false): name/kind only — no bytes, no path (portable).
        let times: Vec<Option<f64>> = Vec::new();
        let (jsonl, _) = build_jsonl(
            std::slice::from_ref(&file),
            &times,
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        assert_eq!(rec["head"]["att_name"], "notes.md");
        assert!(
            rec["head"].get("att_text").is_none(),
            "no bytes when exported"
        );
        assert!(
            rec["head"].get("att_path").is_none(),
            "no path when exported"
        );
        let _ = std::fs::remove_file(&tpath);
    }

    #[test]
    fn everything_is_html_escaped() {
        let blocks = vec![Block::UserText(
            "danger <script>alert(1)</script> & \"quotes\" and <b>x</b>".into(),
        )];
        let out = stream(&blocks, &FoldPolicy::none());
        let html = out[0]["body"][0]["h"].as_str().unwrap();
        assert!(html.contains("&lt;script&gt;"), "tag escaped: {html}");
        assert!(!html.contains("<script>"), "no raw script tag: {html}");
        assert!(html.contains("&amp;"), "ampersand escaped: {html}");

        // The page wrapper must also neutralize a literal `</script>` in the
        // payload so it can't close the data island early.
        let page = build_html("t", "{\"x\":\"</script>\"}", &[], None, PageStore::Browser);
        assert!(
            !page.contains("\"</script>\"}"),
            "payload </script> broken up"
        );
        assert!(page.contains("<\\/script>"));
    }

    #[test]
    fn proposed_plan_is_projected_without_literal_transport_tags() {
        let out = stream(
            &[Block::AssistantMessage {
                text: "<proposed_plan>\n# Safe migration\n\n- Keep fallback\n</proposed_plan>"
                    .into(),
                phase: AssistantPhase::Final,
                inferred: false,
            }],
            &FoldPolicy::none(),
        );
        assert_eq!(out[0]["head"]["presentation"], "proposed_plan");
        let html = out[0]["body"][0]["h"].as_str().unwrap();
        assert!(html.contains("Safe migration"));
        assert!(!html.contains("proposed_plan"));
    }

    /// #280: an `AskUserQuestion` whose questions carry the reader's reply draws it — however
    /// badly the result's prose reads back. The prose here is the client's own shape: the typed
    /// answer's quotes end its quoted value early, and the notes-only answer has no quotes at
    /// all, so the prose alone yields a truncated second answer and no third.
    #[test]
    fn an_ask_user_question_reply_comes_from_the_questions_not_the_prose() {
        use crate::model::{Asked, AskedOption, AskedQuestion};
        let q = |question: &str, opts: &[&str], answer: Option<&str>, notes: &str| AskedQuestion {
            header: String::new(),
            question: question.into(),
            multi_select: false,
            options: opts
                .iter()
                .map(|l| AskedOption {
                    label: (*l).into(),
                    description: String::new(),
                    preview: String::new(),
                })
                .collect(),
            answer: answer.map(str::to_string),
            notes: notes.into(),
        };
        let typed = "Both - ask for the \"manage\" privilege, and say consent comes later.";
        let asked = Asked {
            unanswered: None,
            said: None,
            questions: vec![
                q(
                    "Exit code?",
                    &["exit 2", "exit 0"],
                    Some("exit 2"),
                    "check the installer",
                ),
                q("Where?", &["on init", "Both"], Some(typed), ""),
                q("Which name?", &["--manage", "--own"], None, "follow sync"),
            ],
        };
        let block = |output: &str| Block::ToolUse {
            name: "AskUserQuestion".into(),
            target: "Exit code? +2".into(),
            diffs: vec![],
            output: Some(output.into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: Some(Box::new(asked.clone())),
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let prose = format!(
            "The user answered: \"Exit code?\"=\"exit 2\" notes: check the installer, \
             \"Where?\"=\"{typed}\", \"Which name?\"=(no option selected) notes: follow sync. \
             Read the answers carefully."
        );
        let out = stream(&[block(&prose)], &FoldPolicy::none());
        let card = &out[0]["head"]["interaction"];
        assert_eq!(card["resolved"], true, "{card}");
        let chosen = |i: usize| -> Vec<&str> {
            card["asked"][i]["options"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["chosen"] == true)
                .map(|o| o["label"].as_str().unwrap())
                .collect()
        };
        assert_eq!(chosen(0), vec!["exit 2"], "{card}");
        assert_eq!(card["asked"][0]["notes"], "check the installer", "{card}");
        assert_eq!(
            chosen(1),
            Vec::<&str>::new(),
            "a typed \"Both - …\" is not the option \"Both\": {card}"
        );
        assert_eq!(card["asked"][1]["typed"], typed, "verbatim, whole: {card}");
        assert_eq!(chosen(2), Vec::<&str>::new(), "{card}");
        assert!(card["asked"][2].get("typed").is_none(), "{card}");
        assert_eq!(card["asked"][2]["notes"], "follow sync", "{card}");

        // A notes-only reply is the one shape the prose parser finds NO pair in — the card still
        // says it was answered, rather than waiting on a question the reader has already put
        // down.
        let alone = Asked {
            unanswered: None,
            said: None,
            questions: vec![q(
                "Which name?",
                &["--manage", "--own"],
                None,
                "follow sync",
            )],
        };
        let mut notes_only = block(
            "Your questions have been answered: \"Which name?\"=(no option selected) notes: \
             follow sync. You can now continue.",
        );
        if let Block::ToolUse { asked, .. } = &mut notes_only {
            *asked = Some(Box::new(alone));
        }
        let out = stream(&[notes_only], &FoldPolicy::none());
        let card = &out[0]["head"]["interaction"];
        assert_eq!(card["resolved"], true, "{card}");
        assert_eq!(card["asked"][0]["notes"], "follow sync", "{card}");
    }

    /// #281: a question card whose call has COME BACK is never "waiting". Without an answer it
    /// says why — the reason the adapter named, or `none` when it named none (a Codex output that
    /// is not an answer shape) — and an answer the prose cannot be parsed for still says the
    /// question was answered: the client wrote "answered:", and the raw result is underneath.
    #[test]
    fn a_question_that_came_back_is_never_waiting() {
        use crate::model::{Asked, AskedOption, AskedQuestion, Unanswered};
        let asked = |why: Option<Unanswered>| Asked {
            questions: vec![AskedQuestion {
                header: "Q".into(),
                question: "Cut it now?".into(),
                multi_select: false,
                options: ["Yes", "No"]
                    .iter()
                    .map(|l| AskedOption {
                        label: (*l).into(),
                        description: String::new(),
                        preview: String::new(),
                    })
                    .collect(),
                answer: None,
                notes: String::new(),
            }],
            unanswered: why,
            said: None,
        };
        let card = |name: &str, output: &str, a: Option<Asked>| -> Value {
            let block = Block::ToolUse {
                name: name.into(),
                target: "Cut it now?".into(),
                diffs: vec![],
                output: Some(output.into()),
                patch: None,
                read_lines: None,
                cwd: String::new(),
                execution: None,
                published: None,
                asked: a.map(Box::new),
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            };
            stream(&[block], &FoldPolicy::none())[0]["head"]["interaction"].clone()
        };
        let timed_out = card(
            "AskUserQuestion",
            "No response after 60s — the user may be away from keyboard.",
            Some(asked(Some(Unanswered::TimedOut { after_ms: 60_000 }))),
        );
        assert_eq!(timed_out["resolved"], true, "{timed_out}");
        assert_eq!(
            timed_out["unanswered"],
            json!({"why": "timeout", "seconds": 60}),
            "{timed_out}"
        );
        assert_eq!(
            timed_out["asked"][0]["question"], "Cut it now?",
            "the questions are still listed: {timed_out}"
        );
        for (why, word) in [
            (Unanswered::Declined, "declined"),
            (Unanswered::Failed, "failed"),
        ] {
            let c = card(
                "AskUserQuestion",
                "The user doesn't want to proceed with this tool use.",
                Some(asked(Some(why))),
            );
            assert_eq!(
                (c["resolved"].clone(), c["unanswered"]["why"].clone()),
                (json!(true), json!(word)),
                "{c}"
            );
        }
        // #s684: a decline with the reader's own words carries them; a bare one carries none.
        let mut said = asked(Some(Unanswered::Declined));
        said.said = Some("Not before the gate is green.".into());
        let c = card("AskUserQuestion", "The user doesn't want…", Some(said));
        assert_eq!(
            c["unanswered"],
            json!({"why": "declined", "said": "Not before the gate is green."}),
            "{c}"
        );
        // …and a question the reader chose to discuss says so, with what they had answered by
        // then on its question, ticked, and their notes beside it.
        let mut discussed = asked(Some(Unanswered::Discussed));
        discussed.questions[0].answer = Some("Yes".into());
        discussed.questions[0].notes = "after the release".into();
        let c = card(
            "AskUserQuestion",
            "The user wants to clarify…",
            Some(discussed),
        );
        assert_eq!(c["resolved"], true, "{c}");
        assert_eq!(c["unanswered"], json!({"why": "discuss"}), "{c}");
        let options = &c["asked"][0]["options"];
        assert_eq!(
            (options[0]["chosen"].clone(), options[1]["chosen"].clone()),
            (json!(true), json!(false)),
            "{c}"
        );
        assert_eq!(c["asked"][0]["notes"], "after the release", "{c}");
        let codex = card("request_user_input", "the client closed the prompt", None);
        assert_eq!(
            (
                codex["resolved"].clone(),
                codex["unanswered"]["why"].clone()
            ),
            (json!(true), json!("none")),
            "an output that is no answer shape is still a call that came back: {codex}"
        );
        let unparsed = card(
            "AskUserQuestion",
            "Your questions have been answered: none of it parses. You can now continue.",
            Some(asked(None)),
        );
        assert_eq!(unparsed["resolved"], true, "{unparsed}");
        assert!(
            unparsed.get("unanswered").is_none(),
            "the client said it was answered, so the card does not say otherwise: {unparsed}"
        );
    }

    #[test]
    fn request_user_input_answer_has_a_structured_projection() {
        let block = Block::ToolUse {
            name: "request_user_input".into(),
            target: String::new(),
            diffs: vec![],
            output: Some(
                r#"{"answers":{"rollout_entry":{"answers":["恢复 Classic 默认 (Recommended)"]}}}"#
                    .into(),
            ),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(&[block], &FoldPolicy::none());
        assert_eq!(out[0]["head"]["interaction"]["kind"], "request_user_input");
        assert_eq!(out[0]["head"]["interaction"]["resolved"], true);
        assert_eq!(
            out[0]["head"]["interaction"]["answers"][0]["label"],
            "恢复 Classic 默认 (Recommended)"
        );
    }

    /// #s28: on a served page each file a shell command changed is OFFERED on the note that names
    /// it — its path and its reveal stamp, beside the name the note leads with — so a page can draw
    /// the name as a link; a portable export offers nothing.
    #[test]
    fn a_shell_commands_changed_file_is_offered_on_its_note() {
        let bash = Block::ToolUse {
            name: "Bash".into(),
            target: "python3 edit.py".into(),
            diffs: vec![],
            output: None,
            patch: Some(vec![Hunk {
                old_start: 1,
                new_start: 1,
                lines: vec!["-a".into(), "+b".into()],
                file: Some("/repo/CLAUDE.md".into()),
            }]),
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream_from(std::slice::from_ref(&bash), &FoldPolicy::none(), None);
        let note = out[0]["body"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["p"] == "note")
            .expect("a note")
            .clone();
        assert_eq!(note["x"], json!("CLAUDE.md · Added 1 line, removed 1 line"));
        assert_eq!(note["file"]["path"], json!("/repo/CLAUDE.md"));
        assert_eq!(note["file"]["name"], json!("CLAUDE.md"));
        assert!(note["file"]["sig"].is_string(), "the reveal stamp: {note}");
        // A portable export (`--dump-html`, `reveal: false`).
        let (jsonl, _) = build_jsonl(
            &[bash],
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/repo",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        let note = rec["body"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["p"] == "note")
            .expect("a note")
            .clone();
        assert!(
            note.get("file").is_none(),
            "a portable export offers no path: {note}"
        );
    }

    /// #s115: on a served page a Bash output the client cut opens with a note offering the file
    /// that holds the whole of it — its path, its reveal stamp and its name, which leads the note
    /// as the link — above the output, whose notice still names the path; a portable export offers
    /// nothing, and an output that was not cut has no note.
    #[test]
    fn a_cut_bash_outputs_saved_file_is_offered_above_it() {
        let bash = |saved: Option<&str>| Block::ToolUse {
            name: "Bash".into(),
            target: "cargo test".into(),
            diffs: vec![],
            output: Some(
                "[Output too large: the first 13 of 387,096 bytes are shown below. Full output \
                 saved to: /w/tool-results/b1.txt]\n\nline 1\nline 2"
                    .into(),
            ),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: saved.map(String::from),
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream_from(
            &[bash(Some("/w/tool-results/b1.txt")), bash(None)],
            &FoldPolicy::none(),
            None,
        );
        let body = out[0]["body"].as_array().unwrap();
        assert_eq!(body[0]["p"], json!("note"), "the note leads: {body:?}");
        assert_eq!(body[0]["x"], json!("b1.txt — the whole output"));
        assert_eq!(body[0]["file"]["path"], json!("/w/tool-results/b1.txt"));
        assert_eq!(body[0]["file"]["name"], json!("b1.txt"));
        assert!(
            body[0]["file"]["sig"].is_string(),
            "the reveal stamp: {body:?}"
        );
        assert_eq!(body[1]["p"], json!("pre"));
        assert!(
            out[1]["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "an output that was not cut has no note: {}",
            out[1]
        );
        // A portable export (`--dump-html`, `reveal: false`).
        let (jsonl, _) = build_jsonl(
            &[bash(Some("/w/tool-results/b1.txt"))],
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        assert!(
            rec["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "a portable export offers no path: {rec}"
        );
    }

    /// #s1221: a background command's end is a line with its exit code and time, what it printed
    /// folded under it. A cut output says its start was left out, and its file is a stamped link on a
    /// page that offers files and named nowhere on one that doesn't.
    #[test]
    fn a_background_commands_end_is_a_line_with_its_output_folded_under_it() {
        const FILE: &str = "/private/tmp/skua/tasks/b1.output";
        // The row a main session's mid-turn notice makes, read from a transcript.
        let rows = |given: Value, summary: &str| {
            let notice = format!("<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>{summary}</summary>\n</task-notification>");
            let lines = [
                json!({"type":"user","cwd":"/w","timestamp":"2026-12-23T10:00:00.000Z","message":{"role":"user","content":"go"}}),
                json!({"type":"attachment","timestamp":"2026-12-23T10:00:09.000Z","yieldCallId":"toolu_y","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":notice,"taskDelivery":given}}),
            ];
            let path = std::env::temp_dir().join(format!("cr-s1221-{}.jsonl", std::process::id()));
            std::fs::write(&path, format!("{}\n{}\n", lines[0], lines[1])).unwrap();
            let blocks = crate::parse_session_as(Agent::CLAUDE, &path)
                .unwrap()
                .blocks();
            let _ = std::fs::remove_file(&path);
            blocks
        };
        let given = |code: i32, text: &str| {
            json!({"taskId":"b1","status":"completed",
                "statusMessage":format!("Exited with code {code}. Full output: {FILE}"),
                "createdAt":"2026-12-23T10:00:00.000Z","lastUpdatedAt":"2026-12-23T10:00:02.500Z",
                "result":{"content":[{"type":"text","text":text}],"isError":code != 0},"roundLayout":2})
        };
        let good = "Background command \"count the nests\" completed (exit code 0)";
        let bad = "Background command \"count the nests\" failed with exit code 3";
        let draw = |given: Value, summary: &str| {
            let out = stream_from(&rows(given, summary), &FoldPolicy::none(), None);
            assert_eq!(out.len(), 2, "{out:#?}");
            out[1].clone()
        };

        let r = draw(given(0, "41 nests"), good);
        assert_eq!(r["kind"], json!("tool"));
        assert_eq!(r["fold"], json!(true));
        assert_eq!(
            r["head"],
            json!({"name": "Background command", "target": "count the nests",
                "chips": [{"x": "exit 0 · 2.50s"}]})
        );
        assert_eq!(r["body"], json!([pre_part("41 nests")]));
        assert_eq!(
            draw(given(3, "41 nests"), bad)["head"]["chips"],
            json!([{"c": "fail", "x": "exit 3 · 2.50s"}]),
            "a failure in the failure colour"
        );
        let r = draw(given(0, ""), good);
        assert_eq!(r["body"], json!([]), "nothing printed, nothing under it");
        assert!(r.get("fold").is_none(), "and nothing to open: {r}");

        // Cut: said in the page's own words, the file offered as a link and named nowhere else.
        let cut = given(
            0,
            &format!("[… earlier output omitted; full output: {FILE}]\nst 41: two eggs"),
        );
        let r = draw(cut.clone(), good);
        assert_eq!(
            r["body"][0],
            json!({"p": "note", "x": "The start of the output was left out"})
        );
        assert_eq!(r["body"][1]["x"], json!("b1.output — the whole output"));
        assert_eq!(r["body"][1]["file"]["path"], json!(FILE));
        assert!(r["body"][1]["file"]["sig"].is_string(), "stamped: {r}");
        assert_eq!(r["body"][2], pre_part("st 41: two eggs"));
        assert_eq!(r["body"].as_array().unwrap().len(), 3);
        let (jsonl, _) = build_jsonl(
            &rows(cut, good),
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        assert!(
            jsonl.contains("The start of the output was left out") && !jsonl.contains(FILE),
            "a page that offers nothing names no file: {jsonl}"
        );

        // A notice worded another way is its own line, whole under it, and the output after it.
        let r = draw(given(0, "41 nests"), "Command \"count\" is done");
        assert_eq!(r["head"]["name"], json!("Result"));
        assert_eq!(r["head"]["target"], json!("Command \"count\" is done"));
        assert_eq!(
            r["body"],
            json!([pre_part("Command \"count\" is done"), pre_part("41 nests")])
        );
    }

    /// #s808: on a served page a Bash command run in the background opens with a note offering the
    /// file its output is written into — its path, its reveal stamp and its name, which leads the
    /// note as the link — above the client's sentence, which still names the path; a portable
    /// export offers nothing, and a command run in the foreground has no note.
    #[test]
    fn a_background_commands_output_file_is_offered_above_its_sentence() {
        let path = "/private/tmp/claude-502/-w/s1/tasks/b1.output";
        let bash = |background: Option<&str>| Block::ToolUse {
            name: "Bash".into(),
            target: "cargo test".into(),
            diffs: vec![],
            output: Some(format!(
                "Command running in background with ID: b1. Output is being written to: {path}"
            )),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: background.map(String::from),
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream_from(&[bash(Some(path)), bash(None)], &FoldPolicy::none(), None);
        let body = out[0]["body"].as_array().unwrap();
        assert_eq!(body[0]["p"], json!("note"), "the note leads: {body:?}");
        assert_eq!(body[0]["x"], json!("b1.output — the command's output"));
        assert_eq!(body[0]["file"]["path"], json!(path));
        assert_eq!(body[0]["file"]["name"], json!("b1.output"));
        assert!(
            body[0]["file"]["sig"].is_string(),
            "the reveal stamp: {body:?}"
        );
        assert_eq!(body[1]["p"], json!("pre"));
        assert!(
            out[1]["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "a command run in the foreground has no note: {}",
            out[1]
        );
        let (jsonl, _) = build_jsonl(
            &[bash(Some(path))],
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        assert!(
            rec["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "a portable export offers no path: {rec}"
        );
    }

    /// #s814: on a served page an Artifact read of one file opens with a note offering the copy the
    /// client saved — its path, its reveal stamp and its name, which leads the note as the link —
    /// above the client's text, which still names the path; a portable export offers nothing, and
    /// a read with no copy has no note.
    #[test]
    fn an_artifact_reads_saved_copy_is_offered_above_its_text() {
        let path = "/private/tmp/claude-502/-w/s1/scratchpad/artifact-files/c1/page.html";
        let read = |copy: Option<&str>| Block::ToolUse {
            name: "Artifact".into(),
            target: "page.html".into(),
            diffs: vec![],
            output: Some(format!(
                "File saved: {path} (2048 bytes, text/html, sha256 00ff)"
            )),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: copy.map(String::from),
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream_from(&[read(Some(path)), read(None)], &FoldPolicy::none(), None);
        let body = out[0]["body"].as_array().unwrap();
        assert_eq!(body[0]["p"], json!("note"), "the note leads: {body:?}");
        assert_eq!(body[0]["x"], json!("page.html — the saved copy"));
        assert_eq!(body[0]["file"]["path"], json!(path));
        assert_eq!(body[0]["file"]["name"], json!("page.html"));
        assert!(
            body[0]["file"]["sig"].is_string(),
            "the reveal stamp: {body:?}"
        );
        assert_eq!(body[1]["p"], json!("pre"));
        assert!(
            out[1]["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "a read with no copy has no note: {}",
            out[1]
        );
        let (jsonl, _) = build_jsonl(
            &[read(Some(path))],
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        assert!(
            rec["body"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["p"] != "note"),
            "a portable export offers no path: {rec}"
        );
    }

    /// #s23: on the pages a run carries what it changed — `+N` and `−N`, green and red, both
    /// counts — and the edits inside it start closed (the pages' default folds edits; the TUI's
    /// does not). A fresh-file Write says its size as `+N`.
    #[test]
    fn a_run_carries_its_change_and_its_edits_start_closed() {
        let fresh = Block::ToolUse {
            name: "Write".into(),
            target: "new.md".into(),
            diffs: vec![(String::new(), "a\nb\n".into())],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let run = Block::Thinking {
            text: String::new(),
            duration_secs: Some(4),
            tools: vec![edit_with_patch(), fresh.clone()],
        };
        let out = stream(&[run], &FoldPolicy::pages_default());
        let chips: Vec<(String, String)> = out[0]["head"]["chips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["c"].as_str().unwrap().into(),
                    c["x"].as_str().unwrap().into(),
                )
            })
            .collect();
        assert_eq!(
            chips,
            [
                ("add".to_string(), "+4".to_string()),
                ("del".to_string(), "−1".to_string())
            ],
            "the edit's +2 −1 and the new file's +2, summed"
        );
        assert!(
            out[0]["head"]["summary"]
                .as_str()
                .unwrap()
                .contains("edited 1 file, created 1 file"),
            "{}",
            out[0]["head"]["summary"]
        );
        let items = out[0]["body"][0]["items"].as_array().unwrap();
        assert!(
            items.iter().all(|i| i["open"] == json!(0)),
            "its edits start closed on the pages: {items:?}"
        );
        let open = stream(&[edit_with_patch()], &FoldPolicy::default());
        assert_eq!(
            open[0]["open"],
            json!(1),
            "…and open under the TUI's default"
        );
        let written = stream(&[fresh], &FoldPolicy::pages_default());
        assert_eq!(written[0]["head"]["chips"][0]["x"], json!("+2"));
    }

    /// #s22: an edit that changed nothing says why in place of its diff (failed), or says it was
    /// rejected above the diff the reader refused; neither claims `+N`/`−N` or `Added N lines`.
    #[test]
    fn a_not_applied_edit_says_so_instead_of_claiming_a_change() {
        let with = |status: ToolStatus, output: Option<&str>| match edit_with_patch() {
            Block::ToolUse {
                name,
                target,
                diffs,
                patch,
                ..
            } => Block::ToolUse {
                name,
                target,
                diffs,
                output: output.map(str::to_string),
                patch,
                read_lines: None,
                cwd: String::new(),
                execution: Some(ToolExecution {
                    status: Some(status),
                    exit_code: None,
                    duration: None,
                    outside_sandbox: false,
                    hidden_failure: None,
                    stop_timing_unknown: false,
                    wait: None,
                    allowed_by_hook: false,
                }),
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            },
            _ => unreachable!(),
        };
        let parts = |b: Block| {
            let out = stream(&[b], &FoldPolicy::none());
            let chips: Vec<String> = out[0]["head"]["chips"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| c["x"].as_str().unwrap_or("").to_string())
                .collect();
            let body: Vec<(String, String)> = out[0]["body"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let x = p["x"].as_str().unwrap_or("").to_string();
                    (p["p"].as_str().unwrap_or("").to_string(), x)
                })
                .collect();
            (chips, body)
        };
        let (chips, body) = parts(with(
            ToolStatus::Failed,
            Some("Error: String to replace not found in file."),
        ));
        assert_eq!(chips, ["failed"]);
        assert_eq!(
            body,
            [(
                "pre".to_string(),
                "Error: String to replace not found in file.".to_string()
            )]
        );
        let (chips, body) = parts(with(ToolStatus::Declined, None));
        assert_eq!(chips, ["declined"]);
        assert_eq!(
            body,
            [
                (
                    "note".to_string(),
                    "User rejected update to src/x.rs".to_string()
                ),
                ("diff".to_string(), String::new()),
            ]
        );
        // #s600: a hook or a rule stopped it: its word, and the client's reason as it wrote it.
        let (chips, body) = parts(with(
            ToolStatus::Blocked,
            Some("PreToolUse:Edit hook error: [guard] generated file"),
        ));
        assert_eq!(chips, ["blocked"]);
        assert_eq!(
            body,
            [(
                "pre".to_string(),
                "PreToolUse:Edit hook error: [guard] generated file".to_string()
            )]
        );
    }

    /// #s1397: the warning a refused call's permission prompt showed is a note under its own label
    /// on every card such a call draws: ahead of the person's words, and apart from them; right
    /// under the note that an edit or a write was rejected, and above the change. A call without
    /// one draws what it did.
    #[test]
    fn a_refused_call_draws_the_warning_its_prompt_showed() {
        const WARNING: &str = "This counts every nest.\n  - the closed ones too";
        let refused = |mut b: Block, words: Option<&str>, warning: Option<&str>| {
            let Block::ToolUse {
                output,
                execution,
                prompt_warning,
                ..
            } = &mut b
            else {
                unreachable!()
            };
            *output = words.map(str::to_string);
            *prompt_warning = warning.map(str::to_string);
            *execution = Some(ToolExecution {
                status: Some(ToolStatus::Declined),
                exit_code: None,
                duration: None,
                outside_sandbox: false,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            });
            stream(&[b], &FoldPolicy::none())[0]["body"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let x = p["x"].as_str().unwrap_or("").to_string();
                    (p["p"].as_str().unwrap_or("").to_string(), x)
                })
                .collect::<Vec<(String, String)>>()
        };
        let part = |p: &str, x: &str| (p.to_string(), x.to_string());
        let said = part(
            "note",
            &format!("The permission prompt showed this warning:\n{WARNING}"),
        );
        let bash = || tool("Bash", "count-nests --all");
        assert_eq!(
            refused(bash(), None, Some(WARNING)),
            std::slice::from_ref(&said)
        );
        assert_eq!(
            refused(bash(), Some("the north plots only"), Some(WARNING)),
            [said.clone(), part("pre", "the north plots only")],
            "before the person's words, and apart from them"
        );
        assert!(refused(bash(), None, None).is_empty(), "none without one");
        for name in ["Read", "Grep", "Skill", "WebFetch"] {
            assert_eq!(
                refused(tool(name, "nests"), None, Some(WARNING)),
                std::slice::from_ref(&said),
                "{name}"
            );
        }
        let mut send = tool("SendMessage", "Reply to skua-HD");
        if let Block::ToolUse { sent, .. } = &mut send {
            *sent = Some("both are counted".into());
        }
        assert_eq!(
            refused(send, None, Some(WARNING)),
            [said.clone(), part("md", "")],
            "above the message it would have sent"
        );
        assert_eq!(
            refused(edit_with_patch(), None, Some(WARNING)),
            [
                part("note", "User rejected update to src/x.rs"),
                said.clone(),
                part("diff", ""),
            ]
        );
        let mut write = tool("Write", "src/new.rs");
        if let Block::ToolUse { diffs, .. } = &mut write {
            *diffs = vec![(String::new(), "fn nests() {}\n".into())];
        }
        assert_eq!(
            refused(write, None, Some(WARNING)),
            [
                part("note", "User rejected write to src/new.rs"),
                said.clone(),
                part("num", ""),
            ]
        );
        let mut overwrite = edit_with_patch();
        if let Block::ToolUse { name, .. } = &mut overwrite {
            *name = "Write".into();
        }
        assert_eq!(
            refused(overwrite, None, Some(WARNING)),
            [
                part("note", "User rejected update to src/x.rs"),
                said,
                part("diff", ""),
            ]
        );
    }

    /// #s954: an edit the person stopped WHILE it ran (Cancelled, #s949) may have run in part, so
    /// it keeps its diff under a note saying so, never the "Error: not applied" that claims the
    /// change never happened, whatever result text it kept; it claims no `+N`/`−N` either. A
    /// fresh write stopped that way keeps its preview the same way.
    #[test]
    fn an_edit_stopped_while_it_ran_keeps_its_diff() {
        let stopped = |b: Block, output: Option<&str>| match b {
            Block::ToolUse {
                name,
                target,
                diffs,
                patch,
                ..
            } => Block::ToolUse {
                name,
                target,
                diffs,
                output: output.map(str::to_string),
                patch,
                read_lines: None,
                cwd: String::new(),
                execution: Some(ToolExecution {
                    status: Some(ToolStatus::Cancelled),
                    exit_code: None,
                    duration: None,
                    outside_sandbox: false,
                    hidden_failure: None,
                    stop_timing_unknown: false,
                    wait: None,
                    allowed_by_hook: false,
                }),
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            },
            _ => unreachable!(),
        };
        let parts = |b: Block| {
            let out = stream(&[b], &FoldPolicy::none());
            let chips: Vec<String> = out[0]["head"]["chips"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| c["x"].as_str().unwrap_or("").to_string())
                .collect();
            let body: Vec<(String, String)> = out[0]["body"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let x = p["x"].as_str().unwrap_or("").to_string();
                    (p["p"].as_str().unwrap_or("").to_string(), x)
                })
                .collect();
            (chips, body)
        };
        let said = "Stopped while it ran; may be partly applied".to_string();
        for output in [None, Some("Error: the call was interrupted")] {
            let (chips, body) = parts(stopped(edit_with_patch(), output));
            assert_eq!(chips, ["cancelled"], "{output:?}");
            assert_eq!(
                body,
                [
                    ("note".to_string(), said.clone()),
                    ("diff".to_string(), String::new())
                ],
                "{output:?}: the stopped edit says so above its diff"
            );
        }
        let mut fresh = edit_with_patch();
        if let Block::ToolUse {
            name,
            target,
            diffs,
            patch,
            ..
        } = &mut fresh
        {
            *name = "Write".into();
            *target = "src/new.rs".into();
            *diffs = vec![(String::new(), "fn a() {}\nfn b() {}".into())];
            *patch = None;
        }
        let (chips, body) = parts(stopped(fresh, None));
        assert_eq!(chips, ["cancelled"]);
        assert_eq!(
            body,
            [
                ("note".to_string(), said),
                ("num".to_string(), String::new())
            ],
            "a stopped fresh write says so above its preview"
        );

        // #s956: the run that holds them says so on its line, as both pages draw it: an edit that
        // may have run in part is neither a change nor "not applied", and claims no `+N`/`−N`.
        let mut fresh = edit_with_patch();
        if let Block::ToolUse {
            name,
            target,
            diffs,
            patch,
            ..
        } = &mut fresh
        {
            *name = "Write".into();
            *target = "src/new.rs".into();
            *diffs = vec![(String::new(), "fn a() {}".into())];
            *patch = None;
        }
        let run = Block::Thinking {
            text: String::new(),
            duration_secs: None,
            tools: vec![stopped(edit_with_patch(), None), stopped(fresh, None)],
        };
        let out = stream(&[run], &FoldPolicy::pages_default());
        assert_eq!(out[0]["head"]["summary"], json!("✻ 2 edits stopped"));
        assert!(
            out[0]["head"]["chips"].is_null(),
            "nothing claims a change: {}",
            out[0]["head"]
        );
        // And one whose stop is not placed (Antigravity's CANCELED) says only that it stopped.
        let mut unplaced = stopped(edit_with_patch(), Some("Step was canceled"));
        if let Block::ToolUse {
            execution: Some(e), ..
        } = &mut unplaced
        {
            e.stop_timing_unknown = true;
        }
        let (chips, body) = parts(unplaced);
        assert_eq!(chips, ["cancelled"]);
        assert_eq!(
            body,
            [
                (
                    "note".to_string(),
                    "Stopped; may be partly applied".to_string()
                ),
                ("diff".to_string(), String::new())
            ],
            "a stop with no before or during says only that"
        );
    }

    /// #s962: an Antigravity edit whose step was CANCELED, carried from a transcript through the
    /// adapter's fold to its card: the fold marks the stop as placed neither before nor during the
    /// run (#s956), so the card says only that it stopped, above the diff it may have applied in
    /// part. The test above sets that mark by hand; this one reads it from the adapter.
    #[test]
    fn an_antigravity_edit_canceled_says_only_that_it_stopped() {
        let id = "c962c962-0000-4000-8000-000000000962";
        let root = std::env::temp_dir().join(format!("cr-s962-agy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let logs = root.join("brain").join(id).join(".system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let path = logs.join("transcript_full.jsonl");
        let steps = [
            json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT",
                "status": "DONE", "created_at": "2026-12-10T09:00:00Z",
                "content": "rename the tern field"}),
            json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE",
                "status": "DONE", "created_at": "2026-12-10T09:00:01Z",
                "tool_calls": [{"name": "edit_file", "args": {"Path": "/w/tern.rs",
                    "Target": "field_a", "Replacement": "PROBE_S962_AGY"}}]}),
            json!({"step_index": 2, "source": "MODEL", "type": "GENERIC",
                "status": "CANCELED", "created_at": "2026-12-10T09:00:02Z",
                "content": "Step was canceled"}),
        ];
        let text: String = steps.iter().map(|s| format!("{s}\n")).collect();
        std::fs::write(&path, text).unwrap();
        let parsed = Transcript::open(crate::Agent::ANTIGRAVITY, &path).parse();
        std::fs::remove_dir_all(&root).unwrap();
        let blocks = parsed.unwrap().blocks();
        fn edits(blocks: &[Block], out: &mut Vec<Block>) {
            for b in blocks {
                match b {
                    Block::ToolUse { name, .. } if name == "Edit" => out.push(b.clone()),
                    Block::Thinking { tools, .. } => edits(tools, out),
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        edits(&blocks, &mut found);
        let [edit] = &found[..] else {
            panic!("one edit in the fold: {blocks:#?}");
        };
        let Block::ToolUse { execution, .. } = edit else {
            unreachable!()
        };
        let exec = execution
            .as_ref()
            .expect("the canceled step's result joined its call");
        assert_eq!(exec.status, Some(ToolStatus::Cancelled), "{exec:?}");
        assert!(
            exec.stop_timing_unknown,
            "a CANCELED step does not say before or during: {exec:?}"
        );
        let out = stream(std::slice::from_ref(edit), &FoldPolicy::none());
        let body: Vec<(String, String)> = out[0]["body"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let x = p["x"].as_str().unwrap_or("").to_string();
                (p["p"].as_str().unwrap_or("").to_string(), x)
            })
            .collect();
        assert_eq!(
            body,
            [
                (
                    "note".to_string(),
                    crate::present::STOPPED_MAYBE_PARTLY.to_string()
                ),
                ("diff".to_string(), String::new())
            ],
            "the card says only that it stopped, above its diff: {}",
            out[0]
        );
        assert!(
            !out[0].to_string().contains("while it ran"),
            "nothing places the stop: {}",
            out[0]
        );
    }

    #[test]
    fn diff_rows_classify_add_del_context_with_real_line_numbers() {
        let out = stream(&[edit_with_patch()], &FoldPolicy::none());
        let body = out[0]["body"].as_array().unwrap();
        // First body part is the `⎿ Added…` note; the diff part follows.
        let diff = body.iter().find(|p| p["p"] == "diff").expect("diff part");
        let rows = diff["rows"].as_array().unwrap();
        // Context advances both sides (to old/new line 11), so the deletion is
        // old-line 11 and the insertions are new-lines 11 and 12 — the shared
        // `diff_row_groups` numbering the TUI renders too.
        assert_eq!(rows[0], json!(["ctx", 10, "context"]));
        assert_eq!(rows[1], json!(["del", 11, "gone"]));
        assert_eq!(rows[2], json!(["add", 11, "added one"]));
        assert_eq!(rows[3], json!(["add", 12, "added two"]));

        // Header chips report the tallies.
        let chips = out[0]["head"]["chips"].as_array().unwrap();
        assert!(chips.contains(&json!({ "c": "add", "x": "+2" })));
        assert!(chips.contains(&json!({ "c": "del", "x": "−1" })));
    }

    #[test]
    fn diff_without_patch_uses_local_numbering() {
        let block = Block::ToolUse {
            name: "Edit".into(),
            target: "f".into(),
            diffs: vec![("old line\nkeep".into(), "keep\nnew line".into())],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(&[block], &FoldPolicy::none());
        let diff = out[0]["body"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["p"] == "diff")
            .unwrap();
        let rows = diff["rows"].as_array().unwrap();
        // A deletion has no new-side number (null gutter); insertions/context do.
        assert!(rows.iter().any(|r| r[0] == "del" && r[1].is_null()));
        assert!(rows.iter().any(|r| r[0] == "add" && r[1].is_number()));
    }

    #[test]
    fn user_turn_timestamps_thread_through_in_order() {
        let blocks = vec![
            Block::UserText("first".into()),
            Block::AssistantText("reply".into()),
            Block::UserText("second".into()),
        ];
        let times = vec![Some(1000.0), Some(2000.0)]; // one per user turn
        let (jsonl, turns) = build_jsonl(
            &blocks,
            &times,
            &[],
            &[],
            &FoldPolicy::none(),
            "/repo",
            true,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let objs: Vec<Value> = jsonl
            .lines()
            .skip(1)
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(objs[0]["ts"], json!(1000.0));
        assert!(objs[1].get("ts").is_none(), "assistant text has no ts");
        assert_eq!(objs[2]["ts"], json!(2000.0));
        // Both user turns feed the sidebar.
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].id, "t1");
        assert_eq!(turns[1].id, "t2");
    }

    /// #108: the compaction divider is a fold whose header is the seam text and whose body is
    /// the continuation summary — and it is NOT a turn: no `t<N>` id, no `turn` field, no
    /// turn-numbered sidebar row. Its `epoch` flag is what puts a chapter break in the
    /// sidebar instead, both server-rendered and (via the record) in the live renderer.
    #[test]
    fn compaction_emits_an_epoch_divider_that_is_not_a_turn() {
        let blocks = vec![
            Block::UserText("before".into()),
            Block::Compaction {
                trigger: crate::model::CompactTrigger::Auto,
                pre_tokens: 996_000,
                post_tokens: 18_000,
                summary: "continued…".into(),
                cause: None,
            },
            Block::UserText("after".into()),
        ];
        let (jsonl, turns) = build_jsonl(
            &blocks,
            &[Some(1000.0), Some(2000.0)],
            &[],
            &[],
            &FoldPolicy::default(),
            "/repo",
            true,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let objs: Vec<Value> = jsonl
            .lines()
            .skip(1)
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let d = &objs[1];
        assert_eq!(d["kind"], json!("compaction"));
        assert_eq!(d["epoch"], json!(true));
        assert_eq!(d["fold"], json!(true));
        assert_eq!(d["open"], json!(0), "collapsed by the default policy");
        assert_eq!(
            d["head"]["summary"],
            json!("context compacted · auto · 996.0k → 18.0k")
        );
        assert!(d["body"][0]["h"].as_str().unwrap().contains("continued"));
        assert!(d.get("turn").is_none(), "a compaction is not a turn: {d}");
        // The two REAL turns keep `t1`/`t2` — the divider must not consume a turn number,
        // or every deep link after a compaction would shift.
        assert_eq!(objs[0]["id"], json!("t1"));
        assert_eq!(objs[2]["id"], json!("t2"));
        // Sidebar: turn, epoch seam, turn — the epoch sits between them, unnumbered.
        let rows: Vec<(&str, bool)> = turns
            .iter()
            .map(|e| (e.id.as_str(), e.epoch))
            .collect::<Vec<_>>();
        assert_eq!(rows, vec![("t1", false), ("b1", true), ("t2", false)]);
        assert!(
            d["head"].get("compact_cause").is_none(),
            "no cause where no notice named one: {d}"
        );
    }

    /// #s828: a divider whose notice named its cause carries it in the head, as a word the app
    /// shell's tick reads (`compact_cause`), and says it in the summary every page shows.
    #[test]
    fn a_compactions_cause_rides_its_head() {
        use crate::model::{CompactCause, CompactTrigger};
        for (cause, word, summary) in [
            (
                CompactCause::WhileAway,
                "away",
                "context compacted · auto · while away · 996.0k → 18.0k",
            ),
            (
                CompactCause::CacheExpired,
                "cache",
                "context compacted · auto · after the prompt cache expired · 996.0k → 18.0k",
            ),
        ] {
            let blocks = vec![
                Block::UserText("before".into()),
                Block::Compaction {
                    trigger: CompactTrigger::Auto,
                    pre_tokens: 996_000,
                    post_tokens: 18_000,
                    summary: "continued…".into(),
                    cause: Some(cause),
                },
            ];
            let (jsonl, _) = build_jsonl(
                &blocks,
                &[Some(1000.0)],
                &[],
                &[],
                &FoldPolicy::default(),
                "/repo",
                true,
                false,
                None,
                json!({ "t": "meta" }),
            );
            let d: Value = serde_json::from_str(jsonl.lines().nth(2).unwrap()).unwrap();
            assert_eq!(d["kind"], json!("compaction"));
            assert_eq!(d["head"]["compact_cause"], json!(word));
            assert_eq!(d["head"]["summary"], json!(summary));
        }
    }

    /// #s754: a notice from agent-accounts is a record of its own kind, like a compaction no turn
    /// (no `t<N>` id, no `turn`) but a tick in the sidebar, its headline the head and what it says
    /// in `notice`, its notes, quotes and asks folded under it; the turns around it keep `t1` and
    /// `t2`.
    #[test]
    fn a_notice_is_a_record_of_its_own_and_no_turn() {
        use crate::model::{Notice, NoticeQuote};
        let notice = Notice {
            kind: "moved".into(),
            id: "aa-1-000001".into(),
            at: "2026-11-29T07:18:00+08:00".into(),
            on: "B".into(),
            from: Some("A".into()),
            to: None,
            until: None,
            headline: "This session moved from Claude account A to B at 07:18.".into(),
            notes: vec![
                "Your conversation was compacted first.".into(),
                "1. A dropped prompt: Bash command rm *.log *.tmp".into(),
            ],
            quotes: vec![NoticeQuote {
                of: "draft".into(),
                text: "keep <b>bold</b>".into(),
            }],
            asks: vec!["Check `git status`.".into(), "Then carry on.".into()],
        };
        let blocks = vec![
            Block::UserText("before".into()),
            Block::AccountNotice {
                text: "```pasted\n<agent-accounts …>\n```".into(),
                notice,
            },
            Block::UserText("after".into()),
        ];
        let (jsonl, turns) = build_jsonl(
            &blocks,
            &[Some(1000.0), Some(2000.0)],
            &[],
            &[],
            &FoldPolicy::default(),
            "/repo",
            true,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let objs: Vec<Value> = jsonl
            .lines()
            .skip(1)
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let d = &objs[1];
        assert_eq!(d["kind"], json!("notice"));
        assert_eq!(d["fold"], json!(true));
        assert_eq!(d["open"], json!(0), "collapsed by the default policy");
        assert_eq!(
            d["head"]["summary"],
            json!("This session moved from Claude account A to B at 07:18.")
        );
        assert_eq!(d["notice"]["from"], json!("A"));
        assert!(d.get("turn").is_none() && d.get("epoch").is_none(), "{d}");
        let parts: Vec<&str> = d["body"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["p"].as_str().unwrap())
            .collect();
        assert_eq!(parts, ["md", "md", "pre", "md"], "{d}");
        assert_eq!(
            d["body"][2]["x"],
            json!("keep <b>bold</b>"),
            "a quote verbatim"
        );
        // Notes and asks are plain lines: no emphasis, no list from a note, a command's
        // backticks as code.
        assert_eq!(
            d["body"][0]["h"],
            json!("<p>Your conversation was compacted first.</p><p>1. A dropped prompt: Bash command rm *.log *.tmp</p>"),
            "{d}"
        );
        assert_eq!(
            d["body"][3]["h"],
            json!("<ol><li>Check <code>git status</code>.</li><li>Then carry on.</li></ol>"),
            "{d}"
        );
        assert_eq!(
            (objs[0]["id"].clone(), objs[2]["id"].clone()),
            (json!("t1"), json!("t2"))
        );
        let rows: Vec<(&str, bool)> = turns.iter().map(|e| (e.id.as_str(), e.notice)).collect();
        assert_eq!(
            rows,
            [("t1", false), ("b1", true), ("t2", false)],
            "a tick between the turns"
        );
    }

    #[test]
    fn write_body_keeps_full_content_behind_the_cap() {
        // 30 lines, cap is WRITE_PREVIEW (10) — but grep-ability means ALL rows
        // must be present in the file (the JS hides the tail; it isn't dropped).
        let content: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let block = Block::ToolUse {
            name: "Write".into(),
            target: "out.txt".into(),
            diffs: vec![(String::new(), content)],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(&[block], &FoldPolicy::none());
        let num = out[0]["body"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["p"] == "num")
            .unwrap();
        assert_eq!(
            num["rows"].as_array().unwrap().len(),
            30,
            "all 30 rows emitted, not truncated"
        );
        assert_eq!(num["cap"], json!(WRITE_PREVIEW));
    }

    /// #173: the five tools behind `BlockKind::Read` are ONE kind but not one provenance.
    /// Only `Read`/`NotebookRead` hand back the bytes of a file, so only they earn the
    /// numbered gutter; a `Grep`/`Glob`/`LS` result is a stream and renders as one.
    #[test]
    fn only_file_reads_get_the_numbered_gutter() {
        let part = |b: Block| -> String {
            let out = stream(&[b], &FoldPolicy::none());
            let parts = out[0]["body"].as_array().unwrap().clone();
            assert_eq!(parts.len(), 1, "one body part: {parts:?}");
            parts[0]["p"].as_str().unwrap().to_string()
        };
        // The two that read a file keep the gutter.
        assert_eq!(part(tool("Read", "/f.rs")), "num");
        assert_eq!(part(tool("NotebookRead", "/n.ipynb")), "num");
        // The three that list or search do not — a gutter there numbers RESULT rows, and
        // `token_for_target` would highlight a listing of paths as the target's language.
        assert_eq!(part(tool("Grep", "needle")), "pre");
        assert_eq!(part(tool("Glob", "**/*.rs")), "pre");
        assert_eq!(part(tool("LS", "/dir")), "pre");
        // All five stay the `read` kind — the keyline and the type filter are unchanged.
        for name in ["Read", "NotebookRead", "Grep", "Glob", "LS"] {
            let out = stream(&[tool(name, "/x")], &FoldPolicy::none());
            assert_eq!(out[0]["kind"], json!("read"), "{name} keeps its kind");
        }
    }

    /// The "n lines" chip follows the same provenance split: a file read reports the FILE's
    /// line count (`toolUseResult.file.numLines`), which the search tools never carry, so
    /// their chip is the generic count of the output they actually printed.
    #[test]
    fn the_lines_chip_is_the_file_count_only_where_a_file_was_read() {
        let with_read_lines = |name: &str, n: Option<usize>| -> Value {
            let block = Block::ToolUse {
                name: name.into(),
                target: "/f.rs".into(),
                diffs: vec![],
                output: Some("one\ntwo".into()),
                patch: None,
                read_lines: n,
                cwd: String::new(),
                execution: None,
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            };
            stream(&[block], &FoldPolicy::none())[0]["head"]["chips"].clone()
        };
        // 42 is the FILE's length; the two printed lines are only the preview.
        assert_eq!(
            with_read_lines("Read", Some(42)),
            json!([chip("42 lines".to_string())]),
        );
        // No file fact, no chip — the read arm has never invented one.
        assert_eq!(with_read_lines("Read", None), Value::Null);
        // A Grep result carries no `file.numLines`, so it reports what it printed.
        assert_eq!(
            with_read_lines("Grep", None),
            json!([chip("2 lines".to_string())]),
        );
    }

    #[test]
    fn markdown_renders_tables_lists_and_fences_natively() {
        let md =
            "# Title\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n- one\n- two\n\n```rs\nlet x = 1;\n```";
        let html = md_html(md);
        assert!(html.contains("<table>") && html.contains("<th>"), "{html}");
        assert!(html.contains("<ul><li>one</li>"), "{html}");
        assert!(html.contains("class=\"fence\"") && html.contains("class=\"cpy\""));
        assert!(html.contains("class=\"md-h1\""));
    }

    #[test]
    fn mermaid_source_is_escaped_and_kept_separate_from_ordinary_code() {
        let html = md_html("```mermaid\nflowchart LR\n A[\"<script>alert(1)</script>\"] --> B\n```\n\n```rust\nlet x = 1;\n```");
        assert_eq!(html.matches("data-mermaid").count(), 1);
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("<pre hidden><code>flowchart LR"));
        assert_eq!(html.matches("class=\"cpy\"").count(), 2);
    }

    #[test]
    fn activity_summary_reuses_the_tui_string() {
        let think = Block::Thinking {
            text: "reasoned".into(),
            duration_secs: Some(5),
            tools: vec![bash("ls", "x")],
        };
        let out = stream(&[think], &FoldPolicy::none());
        assert_eq!(out[0]["kind"], "act");
        let summary = out[0]["head"]["summary"].as_str().unwrap();
        assert!(
            summary.starts_with("✻ Thought for 5s, listed 1 directory"),
            "{summary}"
        );
        // The absorbed Bash rides along as a nested block part.
        let has_nested = out[0]["body"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["p"] == "blocks");
        assert!(has_nested, "nested tool blocks present");
    }

    /// Regression: in an offline bundle an image attachment must materialize to `assets/`
    /// and carry `att_kind:"image"` + `att_href` (no `att_datauri`) — that is exactly the
    /// pair the JS now uses to render the image inline, matching the served page.
    #[test]
    fn bundle_image_attachment_emits_href_for_inline_render() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-bimg-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // A real transcript carrying the base64 image; the block holds only a locator.
        let line = r#"{"type":"user","message":{"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"aGk="}}]}}"#;
        let tpath = att_transcript(line);
        let src = Transcript::open(crate::Agent::CLAUDE, &tpath);
        let img = Block::Attachment(crate::model::Attachment {
            given: false,
            lines: None,
            kind: crate::model::AttachmentKind::Image,
            name: "image.png".into(),
            path: None,
            content: AttachmentContent::Deferred {
                at: 0,
                index: 0,
                span: None,
            },
        });
        let mut sink = AssetSink::new(&base).unwrap();
        let (jsonl, _) = build_jsonl_inner(
            std::slice::from_ref(&img),
            &[],
            &[],
            &[],
            &FoldPolicy::none(),
            "/w",
            false, // exported/bundle (not served)
            false,
            Some(&mut sink),
            Some(&src),
            json!({ "t": "meta" }),
        );
        let rec: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        let h = &rec["head"];
        assert_eq!(h["att_kind"], "image");
        assert!(
            h.get("att_href").and_then(|v| v.as_str()).is_some(),
            "bundled image links to assets/: {h}"
        );
        assert!(h.get("att_datauri").is_none(), "no data URI in a bundle");
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_file(&tpath);
    }

    #[test]
    fn file_tools_get_an_absolute_path_link_but_bash_does_not() {
        let blocks = vec![
            Block::ToolUse {
                name: "Edit".into(),
                target: "src/x.rs".into(), // relative → resolved against cwd
                diffs: vec![("a".into(), "b".into())],
                output: None,
                patch: None,
                read_lines: None,
                cwd: String::new(),
                execution: None,
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            },
            bash("ls -la", "out"),
        ];
        let out = stream(&blocks, &FoldPolicy::none()); // stream() uses reveal = true
                                                        // The Edit header carries the resolved absolute path (cwd + target).
        assert_eq!(out[0]["head"]["path"], json!("/repo/src/x.rs"));
        // Bash is a command, not a file — no path link.
        assert!(out[1]["head"].get("path").is_none(), "bash has no path");
    }

    /// #207: a tool that DELIVERED a file offers that file the way a read or a write does — the
    /// owner asked for the delivered path to be "handled like any other file paths". Its kind is
    /// the generic `tool`, so the link is keyed on the name; the stamp is the same one, and a
    /// dump (shared elsewhere) still carries no local path.
    /// A multi-file delivery's target is a LABEL — `first.jpg +2` — and only the first part of it
    /// is a path. Resolving the whole string asked the file manager for a file named "… +2",
    /// which exists nowhere; the owner caught it in the tooltip, reading
    /// `Reveal /Users/…/D-六面总览.jpg +2`. What is SHOWN keeps the count; what is ACTED ON does
    /// not.
    /// #237: an `AskUserQuestion` answer becomes the same interaction the Codex path renders.
    /// Claude words it as one sentence rather than JSON, which is why the projection is per tool.
    #[test]
    fn an_ask_user_question_answer_becomes_an_interaction() {
        let one = ask_user_question_projection(
            "Your questions have been answered: \"How should the repo be created?\"=\"Private\". You can now continue.",
        )
        .expect("a projection");
        assert_eq!(
            one["kind"],
            json!("request_user_input"),
            "the shared card's shape"
        );
        assert_eq!(one["resolved"], json!(true));
        assert_eq!(
            one["answers"][0]["id"],
            json!("How should the repo be created?")
        );
        assert_eq!(one["answers"][0]["label"], json!("Private"));

        // Two questions in one call — the pairs are separated by `", "` between the quotes.
        let two = ask_user_question_projection(
            "Your questions have been answered: \"Which library?\"=\"serde\", \"Which edition?\"=\"2021\".",
        )
        .expect("a projection");
        let answers = two["answers"].as_array().expect("answers");
        assert_eq!(answers.len(), 2, "both pairs: {two}");
        assert_eq!(answers[1]["id"], json!("Which edition?"));
        assert_eq!(answers[1]["label"], json!("2021"));

        // An output this does not recognise yields NO projection, so no card is drawn at all —
        // better than an empty one asserting the reader was asked something.
        assert!(ask_user_question_projection("something else entirely").is_none());
        // …and a recognised preamble with no pairs in it resolves to unanswered rather than
        // inventing an answer.
        let empty = ask_user_question_projection("Your questions have been answered: none yet")
            .expect("a projection");
        assert_eq!(empty["resolved"], json!(false), "{empty}");
    }

    /// #235: `/context` is parsed into a report, from the terminal output as it is actually
    /// written — a grid of block glyphs on the left and the facts beside it on the right, wrapped
    /// in ANSI colour. The grid is a picture of the same numbers the facts state, so only the
    /// facts are kept and the page draws its own bar.
    #[test]
    fn a_context_command_becomes_a_report() {
        // Two categories, one of them a SINGLE WORD — the first cut of this rejected those and
        // silently dropped Skills and Messages, which is exactly the kind of hole a fixture with
        // only two-word labels would never show.
        let out = vec![String::from(
            "\u{1b}[1m Context Usage\u{1b}[22m\n\
             \u{26c1} \u{26c1} \u{26f6}   Opus 5 (1M context)\n\
             \u{26f6} \u{26f6} \u{26f6}   99.2k/1m tokens (10%)\n\
             \u{26f6} \u{26f6} \u{26f6}   \u{26c1} System prompt: 4.9k tokens (0.5%)\n\
             \u{26f6} \u{26f6} \u{26f6}   \u{26c1} Skills: 5.1k tokens (0.5%)\n\
             \u{26f6} \u{26f6} \u{26f6}   \u{26f6} Free space: 867.1k (86.7%)\n\
             Auto-compact window: 1m tokens",
        )];
        let report = context_report(&out).expect("a report");
        assert_eq!(report["p"], json!("ctx"));
        assert_eq!(report["model"], json!("Opus 5 (1M context)"));
        assert_eq!(report["totals"], json!("99.2k/1m tokens (10%)"));
        let rows = report["rows"].as_array().expect("rows");
        assert_eq!(
            rows.iter()
                .map(|r| r["label"].as_str().unwrap_or(""))
                .collect::<Vec<_>>(),
            vec!["System prompt", "Skills", "Free space"],
            "every category, single-word labels included"
        );
        assert_eq!(
            rows[1]["tokens"],
            json!("5.1k"),
            "the word `tokens` is not part of the amount"
        );
        assert_eq!(
            rows[2]["tokens"],
            json!("867.1k"),
            "…and a row that omits it parses the same"
        );
        assert_eq!(
            report["extras"][0],
            json!({ "label": "Auto-compact window", "value": "1m tokens" }),
            "a fact with no share of the bar is kept beside the rows"
        );
        // An output this does not recognise is shown verbatim rather than as an empty report.
        assert!(context_report(&[String::from("nothing familiar here")]).is_none());
    }

    #[test]
    fn a_multi_file_delivery_reveals_the_file_not_the_label() {
        let blocks = vec![Block::ToolUse {
            name: "SendUserFile".into(),
            target: "video/tour.mp4 +2".into(),
            diffs: vec![],
            output: Some("3 files delivered to user.".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        }];
        let out = stream(&blocks, &FoldPolicy::none());
        assert_eq!(
            out[0]["head"]["path"],
            json!("/repo/video/tour.mp4"),
            "the count is prose about the other files, not part of this one's path"
        );
        assert_eq!(
            out[0]["head"]["target"],
            json!("video/tour.mp4 +2"),
            "…and the label still says how many others there were"
        );
        // A file whose name really does end that way is still revealed as itself: only the tool
        // that mints the suffix is treated this way, and only when what follows is a count.
        let odd = vec![Block::ToolUse {
            name: "Read".into(),
            target: "notes +2".into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        }];
        assert_eq!(
            stream(&odd, &FoldPolicy::none())[0]["head"]["path"],
            json!("/repo/notes +2"),
            "another tool's target is a path in full, spaces and all"
        );
    }

    /// #s355: a SendMessage head says who the message went to, ahead of its summary; with no
    /// summary the recipient alone; an address the fold could not name, shortened.
    #[test]
    fn a_message_card_head_names_who_it_went_to() {
        let msg = |target: &str, to: &str| Block::ToolUse {
            name: "SendMessage".into(),
            target: target.into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: Some("In the notes repo.".into()),
            sent_to: Some(to.into()),
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(
            &[
                msg("where the write-up lives", "skua-HD"),
                msg("petrel-HD", "petrel-HD"),
                msg("a first word", "uds:/tmp/cc-socks/202.sock"),
            ],
            &FoldPolicy::none(),
        );
        let heads: Vec<_> = out.iter().map(|r| r["head"]["target"].clone()).collect();
        assert_eq!(
            heads,
            [
                json!("→ skua-HD · where the write-up lives"),
                json!("→ petrel-HD"),
                json!("→ local session 202 · a first word"),
            ]
        );
    }

    /// #s83: a SendMessage card is the message it sent, as Markdown, and then the receipt's
    /// sentence as a quiet note; the receipt's JSON used to be the whole card. A receipt that is
    /// not the client's JSON is kept as it is.
    #[test]
    fn a_message_card_shows_what_was_sent_above_its_receipt() {
        let msg = |output: &str| Block::ToolUse {
            name: "SendMessage".into(),
            target: "Reply to skua-HD: both done".into(),
            diffs: vec![],
            output: Some(output.into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: Some("skua-HD: both are done.\n\n- `s244` closed\n- the review is posted".into()),
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(
            &[msg(
                r#"{"success":true,"message":"“Reply to skua-HD: both done” → uds:/tmp/cc-socks/1.sock; in that session's inbox, not yet read","msg_id":"m-1"}"#,
            )],
            &FoldPolicy::none(),
        );
        let rec = &out[0];
        assert_eq!(
            rec["head"]["target"],
            json!("Reply to skua-HD: both done"),
            "{rec}"
        );
        let body = rec["body"].as_array().expect("a body");
        assert_eq!(
            body[0]["p"],
            json!("md"),
            "the message comes first, as Markdown: {rec}"
        );
        let html = body[0]["h"].as_str().unwrap_or_default();
        assert!(
            html.contains("<li>") && html.contains("<code>s244</code>"),
            "rendered, not verbatim: {html}"
        );
        assert_eq!(
            body[1],
            json!({"p": "note", "x": "“Reply to skua-HD: both done” → uds:/tmp/cc-socks/1.sock; in that session's inbox, not yet read"}),
            "the receipt is its sentence, not its JSON"
        );
        assert_eq!(body.len(), 2, "{rec}");
        let odd = stream(&[msg("Resuming agent ae89757")], &FoldPolicy::none());
        assert_eq!(
            odd[0]["body"][1],
            json!({"p": "note", "x": "Resuming agent ae89757"}),
            "a receipt that is not the JSON is kept as it is"
        );
    }

    /// #275: a multi-file send offers EVERY file, each stamped the way the header's path is — the
    /// header can name only the first. The first path comes from the call's own list now, not
    /// from picking the label apart; one file needs no list, since the header IS that file.
    #[test]
    fn a_multi_file_delivery_offers_every_file() {
        let send = |delivered: &[&str]| Block::ToolUse {
            name: "SendUserFile".into(),
            target: "video/tour.mp4 +2".into(),
            diffs: vec![],
            output: Some("3 files delivered to user.".into()),
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: delivered.iter().map(|d| d.to_string()).collect(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(
            &[send(&[
                "/repo/video/tour.mp4",
                "notes.md",
                "/elsewhere/deck.html",
            ])],
            &FoldPolicy::none(),
        );
        let head = &out[0]["head"];
        assert_eq!(head["path"], json!("/repo/video/tour.mp4"), "{head}");
        let files = head["files"].as_array().expect("every file is listed");
        assert_eq!(
            files.iter().map(|f| f["path"].clone()).collect::<Vec<_>>(),
            vec![
                json!("/repo/video/tour.mp4"),
                json!("/repo/notes.md"),
                json!("/elsewhere/deck.html")
            ],
            "in the order the call named them, a relative one resolved against the cwd"
        );
        assert!(
            files
                .iter()
                .all(|f| f.get("sig").is_some() && f.get("fsig").is_some()),
            "…each stamped for both capabilities, like the header's path: {head}"
        );
        let one = stream(&[send(&["/repo/video/tour.mp4"])], &FoldPolicy::none());
        assert!(
            one[0]["head"].get("files").is_none(),
            "one file needs no list — the header is that file: {}",
            one[0]["head"]
        );
    }

    /// #374: what a send DELIVERED is handed to the reader, so its bytes stamp is `Handed` —
    /// which `/file` honours wherever the file lives — and not `File`, which the allowlist and
    /// containment narrow. A send that failed or was declined handed nothing over.
    #[test]
    fn a_delivered_file_is_stamped_as_handed_unless_the_send_failed() {
        use crate::model::{ToolExecution, ToolStatus};
        let send = |status: Option<ToolStatus>| Block::ToolUse {
            name: "SendUserFile".into(),
            target: "/films/tour.mp4 +1".into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: status.map(|status| ToolExecution {
                status: Some(status),
                exit_code: None,
                duration: None,
                outside_sandbox: false,
                hidden_failure: None,
                stop_timing_unknown: false,
                wait: None,
                allowed_by_hook: false,
            }),
            published: None,
            asked: None,
            delivered: vec!["/films/tour.mp4".into(), "/films/tour-zh.mp4".into()],
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let stamps = |b: Block| -> Vec<(String, String)> {
            let out = stream(&[b], &FoldPolicy::none());
            let head = &out[0]["head"];
            let mut all = vec![(
                head["path"].as_str().unwrap().to_string(),
                head["fsig"].as_str().unwrap_or("").to_string(),
            )];
            for f in head["files"].as_array().expect("both files") {
                all.push((
                    f["path"].as_str().unwrap().to_string(),
                    f["fsig"].as_str().unwrap_or("").to_string(),
                ));
            }
            all
        };
        for (path, fsig) in stamps(send(Some(ToolStatus::Completed)))
            .into_iter()
            .chain(stamps(send(None)))
        {
            assert!(sig::verify(sig::Cap::Handed, &path, Some(&fsig)), "{path}");
            assert!(!sig::verify(sig::Cap::File, &path, Some(&fsig)), "{path}");
        }
        for status in [
            ToolStatus::Failed,
            ToolStatus::Declined,
            ToolStatus::Blocked,
            ToolStatus::Cancelled,
        ] {
            for (path, fsig) in stamps(send(Some(status))) {
                assert!(
                    !sig::verify(sig::Cap::Handed, &path, Some(&fsig)),
                    "{status:?}: nothing was handed over, {path}"
                );
            }
        }
        // Any other tool's path is a mention, stamped `File` as before.
        let read = Block::ToolUse {
            name: "Read".into(),
            target: "/films/tour.mp4".into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        let out = stream(&[read], &FoldPolicy::none());
        let fsig = out[0]["head"]["fsig"].as_str().unwrap_or("");
        assert!(sig::verify(sig::Cap::File, "/films/tour.mp4", Some(fsig)));
        assert!(!sig::verify(
            sig::Cap::Handed,
            "/films/tour.mp4",
            Some(fsig)
        ));
    }

    /// #s1138 (Hong's choice on #s1137): a call naming a file the session created itself carries
    /// a `Created` stamp for it, handed over as a sent file's `Handed` one is, so `/file` serves it
    /// wherever it lives. Only the path the fold marked: a call whose own file is another path, and
    /// one with none, keep the `File` stamp the render policy gives a mention.
    #[test]
    fn a_file_the_session_created_is_stamped_as_created() {
        let call = |name: &str, target: &str, cwd: &str, own: Option<&str>| Block::ToolUse {
            name: name.into(),
            target: target.into(),
            diffs: vec![],
            output: None,
            patch: None,
            read_lines: None,
            cwd: cwd.into(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: own.map(String::from),
        };
        let stamp = |b: Block| -> (String, String) {
            let out = stream(&[b], &FoldPolicy::none());
            let head = &out[0]["head"];
            (
                head["path"].as_str().unwrap_or("").to_string(),
                head["fsig"].as_str().unwrap_or("").to_string(),
            )
        };
        let notes = "/cache/agent/notes.md";
        for b in [
            call("Write", notes, "", Some(notes)),
            call("Edit", "notes.md", "/cache/agent", Some(notes)),
            call("Read", notes, "/w", Some(notes)),
        ] {
            let (path, fsig) = stamp(b);
            assert_eq!(path, notes);
            assert!(sig::verify(sig::Cap::Created, notes, Some(&fsig)), "{path}");
            assert!(!sig::verify(sig::Cap::Handed, notes, Some(&fsig)), "{path}");
            assert!(!sig::verify(sig::Cap::File, notes, Some(&fsig)), "{path}");
        }
        for b in [
            call("Edit", notes, "", None),
            call("Edit", notes, "", Some("/cache/agent/other.md")),
        ] {
            let (path, fsig) = stamp(b);
            assert_eq!(path, notes);
            assert!(sig::verify(sig::Cap::File, notes, Some(&fsig)), "{path}");
            assert!(
                !sig::verify(sig::Cap::Created, notes, Some(&fsig)),
                "{path}"
            );
        }
        // A file sent with SendUserFile keeps its `Handed` stamp, whatever the fold marked.
        let mut sent = call("SendUserFile", notes, "", None);
        if let Block::ToolUse { delivered, .. } = &mut sent {
            delivered.push(notes.into());
        }
        let (path, fsig) = stamp(sent);
        assert_eq!(path, notes);
        assert!(sig::verify(sig::Cap::Handed, notes, Some(&fsig)), "{path}");
        assert!(
            !sig::verify(sig::Cap::Created, notes, Some(&fsig)),
            "{path}"
        );
    }

    /// #s1139: a file a Codex patch added carries the same stamp, read through Codex's own fold:
    /// the path the fold marks is the one the page resolves the card's target to, for a file in
    /// the session's folder, one under the home folder (drawn as `~/…`) and one elsewhere. A file
    /// Codex only updated keeps the mention's stamp.
    #[test]
    fn a_file_a_codex_patch_added_is_stamped_as_created() {
        let home = std::env::var("HOME").expect("a home folder");
        let added = [
            "/w/repo/in.md".to_string(),
            format!("{}/.cache/agent/notes.md", home.trim_end_matches('/')),
            "/var/elsewhere/out.md".to_string(),
        ];
        let updated = "/var/elsewhere/conf.toml";
        let mut changes = serde_json::Map::new();
        for path in &added {
            changes.insert(path.clone(), json!({"type": "add", "content": "x\n"}));
        }
        changes.insert(
            updated.into(),
            json!({"type": "update", "unified_diff": "@@ -1 +1 @@\n-x\n+y\n", "move_path": null}),
        );
        let lines = [
            json!({"timestamp": "2026-12-22T09:00:00.000Z", "type": "session_meta", "payload": {
                "id": "019f0000-0000-7000-8000-000000001139", "cwd": "/w/repo",
                "originator": "codex-tui", "cli_version": "0.174.0"}}),
            json!({"timestamp": "2026-12-22T09:00:00.500Z", "type": "world_state", "payload": {
                "full": true, "state": {"environments": {"environments": {"local": {}}}}}}),
            json!({"timestamp": "2026-12-22T09:00:01.000Z", "type": "event_msg", "payload": {
                "type": "item_completed", "item": {"type": "FileChange", "id": "p1",
                "status": "completed", "changes": changes}}}),
        ];
        let dir = std::env::temp_dir().join(format!("cr-codex-created-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path =
            dir.join("rollout-2026-12-22T09-00-00-019f0000-0000-7000-8000-000000001139.jsonl");
        std::fs::write(&path, lines.map(|l| format!("{l}\n")).concat()).unwrap();
        let blocks = claude_replay_core::parse_session(&path).unwrap().blocks();
        let _ = std::fs::remove_dir_all(&dir);
        let stamps: std::collections::HashMap<String, String> =
            stream(&blocks, &FoldPolicy::none())
                .iter()
                .filter_map(|r| {
                    let head = &r["head"];
                    Some((
                        head["path"].as_str()?.to_string(),
                        head["fsig"].as_str().unwrap_or("").to_string(),
                    ))
                })
                .collect();
        for path in &added {
            let fsig = stamps
                .get(path)
                .unwrap_or_else(|| panic!("{path}: {stamps:?}"));
            assert!(sig::verify(sig::Cap::Created, path, Some(fsig)), "{path}");
        }
        assert!(
            sig::verify(sig::Cap::File, updated, Some(&stamps[updated])),
            "{stamps:?}"
        );
    }

    #[test]
    fn a_delivered_file_gets_the_same_reveal_link_as_a_read() {
        let blocks = vec![
            Block::ToolUse {
                name: "SendUserFile".into(),
                target: "video/tour.mp4".into(), // relative → resolved against cwd
                diffs: vec![],
                output: Some("1 file delivered to user.".into()),
                patch: None,
                read_lines: None,
                cwd: String::new(),
                execution: None,
                published: None,
                asked: None,
                delivered: Vec::new(),
                sent: None,
                sent_to: None,
                saved_output: None,
                background_output: None,
                saved_copy: None,
                prompt_warning: None,
                resumes: None,
                own_file: None,
            },
            bash("ls -la", "out"),
        ];
        let out = stream(&blocks, &FoldPolicy::none()); // stream() uses reveal = true
        assert_eq!(out[0]["head"]["path"], json!("/repo/video/tour.mp4"));
        assert!(
            out[0]["head"].get("sig").is_some(),
            "…stamped for the reveal capability: {}",
            out[0]["head"]
        );
        assert!(
            out[1]["head"].get("path").is_none(),
            "bash is still not a file"
        );
    }

    #[test]
    fn dump_mode_omits_reveal_path_so_shared_files_dont_carry_local_paths() {
        let edit = Block::ToolUse {
            name: "Edit".into(),
            target: "src/x.rs".into(),
            diffs: vec![("a".into(), "b".into())],
            output: None,
            patch: None,
            read_lines: None,
            cwd: String::new(),
            execution: None,
            published: None,
            asked: None,
            delivered: Vec::new(),
            sent: None,
            sent_to: None,
            saved_output: None,
            background_output: None,
            saved_copy: None,
            prompt_warning: None,
            resumes: None,
            own_file: None,
        };
        // reveal = false (the `--dump-html` shape): the header still names the file
        // but carries no absolute `path` for the browser to link/reveal.
        let times: Vec<Option<f64>> = Vec::new();
        let (jsonl, _) = build_jsonl(
            std::slice::from_ref(&edit),
            &times,
            &[],
            &[],
            &FoldPolicy::none(),
            "/repo",
            false,
            false,
            None,
            json!({ "t": "meta" }),
        );
        let obj: Value = serde_json::from_str(jsonl.lines().nth(1).unwrap()).unwrap();
        assert_eq!(obj["head"]["target"], json!("src/x.rs"));
        assert!(
            obj["head"].get("path").is_none(),
            "dump omits the reveal path"
        );
    }

    #[test]
    fn resolve_abs_handles_absolute_relative_and_missing_cwd() {
        assert_eq!(
            resolve_abs("/repo", "/etc/hosts").as_deref(),
            Some("/etc/hosts")
        );
        assert_eq!(
            resolve_abs("/repo", "src/a.rs").as_deref(),
            Some("/repo/src/a.rs")
        );
        assert_eq!(
            resolve_abs("/repo/", "src/a.rs").as_deref(),
            Some("/repo/src/a.rs")
        );
        assert_eq!(
            resolve_abs("", "src/a.rs"),
            None,
            "no cwd, relative → unresolvable"
        );
    }

    #[test]
    fn percent_decode_round_trips_paths_with_spaces_and_unicode() {
        assert_eq!(percent_decode("/a/b.rs"), "/a/b.rs");
        assert_eq!(percent_decode("/a%20b/c.rs"), "/a b/c.rs"); // space
        assert_eq!(
            percent_decode("/Users/h/%E2%9C%93/x"),
            "/Users/h/\u{2713}/x" // ✓ (multi-byte utf-8)
        );
        assert_eq!(percent_decode("/a%2Fb"), "/a/b"); // encoded slash
        assert_eq!(percent_decode("bad%2"), "bad%2"); // truncated escape passes through
    }

    #[test]
    fn html_flag_parses_and_conflicts_with_the_dump_modes() {
        use crate::Args;
        use clap::Parser as _;
        // `--html` alone, and with `-f`.
        assert!(
            Args::try_parse_from(["claude-replay", "sid", "--html"])
                .unwrap()
                .html
        );
        let live = Args::try_parse_from(["claude-replay", "sid", "-f", "--html"]).unwrap();
        assert!(live.html && live.follow);
        // Mutually exclusive with the file-writing dump modes.
        assert!(
            Args::try_parse_from(["claude-replay", "sid", "--html", "--dump-html", "-"]).is_err()
        );
        assert!(Args::try_parse_from(["claude-replay", "sid", "--html", "--dump", "-"]).is_err());
    }

    #[test]
    fn live_mode_wires_the_companion_poll() {
        let page = build_html(
            "t",
            "{\"t\":\"meta\"}",
            &[],
            Some("run.jsonl"),
            PageStore::Browser,
        );
        assert!(page.contains("<body data-src=\"run.jsonl\" data-poll="));
        assert!(page.contains(&format!("data-poll=\"{POLL_MS}\"")));
        // A one-off export's <body> carries no companion attributes.
        let oneoff = build_html("t", "{}", &[], None, PageStore::Browser);
        assert!(oneoff.contains("<body>"), "plain body tag, no data-src");
    }

    #[test]
    fn title_uses_project_dir_for_uuid_and_stem_for_named_file() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::temp_dir().join(format!(
            "cr-title-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&base).unwrap();

        // A store transcript is named by a UUID → the title shows the project dir (from cwd),
        // with the agent appended: `<project> · <agent>`.
        let uuid = base.join("12345678-90ab-cdef-1234-567890abcdef.jsonl");
        std::fs::write(
            &uuid,
            "{\"type\":\"user\",\"cwd\":\"/Users/me/code/knack\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        // Temp-dir files sit outside every store → honestly badged (#66).
        assert_eq!(
            display_title(Agent::CLAUDE, &uuid),
            "knack · compatible (claude)"
        );

        // A transcript the user named and pointed at directly keeps its file stem.
        let named = base.join("my-session.jsonl");
        std::fs::write(
            &named,
            "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        assert_eq!(
            display_title(Agent::CLAUDE, &named),
            "my-session · compatible (claude)"
        );

        // The UUID shape is recognized regardless of case; a non-UUID/non-store stem is kept.
        assert!(looks_like_session_id(
            "12345678-90AB-cdef-1234-567890abcdef"
        ));
        assert!(looks_like_session_id("rollout-2026-07-27T10-00-00-abc"));
        assert!(!looks_like_session_id("knack"));

        let _ = std::fs::remove_dir_all(&base);
    }

    /// The QoderWork title regression pin: a NEW-style store session — no `<sid>-session.json`
    /// sidecar, because QoderWork stopped writing them (~July 2026) — must get its title from
    /// the SQLite store in a DEFAULT build. This broke once when the DB reader sat behind an
    /// off-by-default feature only the release passed: a plain `cargo build` showed every new
    /// session as its cryptic workspace-dir leaf (`msr69v34k38fdyyj`). The reader is now
    /// compiled in by `cfg(target_os = "macos")`, and this test is the tripwire — it fails
    /// (with exactly that leaf as the wrong answer) if the DB half ever leaves the default
    /// macOS build again.
    #[cfg(target_os = "macos")]
    #[test]
    fn qoderwork_title_comes_from_the_db_in_a_default_build() {
        let base = std::env::temp_dir().join(format!("cr-qwdb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // The real store shape: a workspace-slug project dir, a UUID-named transcript, and
        // NO sidecar beside it.
        let projects = base.join("projects");
        let proj = projects.join("-Users-x--qoderwork-workspace-mchat42");
        std::fs::create_dir_all(&proj).unwrap();
        let sid = "11111111-2222-3333-4444-555555555555";
        let transcript = proj.join(format!("{sid}.jsonl"));
        std::fs::write(
            &transcript,
            "{\"type\":\"user\",\"cwd\":\"/Users/x/.qoderwork/workspace/mchat42\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        let db = base.join("agents.db");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(&format!(
                "create table sub_chats (id text, name text, chat_id text, session_id text, updated_at integer);
                 insert into sub_chats values ('s1','重构解析器模块','mchat42','{sid}',100);",
            ))
            .unwrap();
        std::env::set_var("QODERWORK_DB", &db);
        std::env::set_var("QODERWORK_PROJECTS_DIR", &projects);
        let title = display_title(Agent::QODERWORK, &transcript);
        std::env::remove_var("QODERWORK_DB");
        std::env::remove_var("QODERWORK_PROJECTS_DIR");
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(
            title, "重构解析器模块 · qoderwork",
            "a sidecar-less store session must be titled from the SQLite store in the \
             default build — 'mchat42' here means it fell back to the workspace leaf"
        );
    }

    #[test]
    fn every_turn_opener_emits_its_answer_and_untimed_records_omit_it() {
        use crate::engine::session::AnswerSpeed;
        use crate::model::{Inbox, ReplyContext};
        let inbox = Inbox {
            from: "sender".into(),
            id: "id".into(),
            via: None,
            kind: None,
            at: None,
            about: vec![],
            to: None,
            task: None,
            guess: None,
            reply_to: None,
            instructions: String::new(),
        };
        let blocks = vec![
            Block::UserText("user".into()),
            Block::UserReply {
                text: "reply".into(),
                context: ReplyContext {
                    version: 1,
                    items: vec![],
                    request: None,
                    context: String::new(),
                },
            },
            Block::UserInbox {
                text: "inbox".into(),
                inbox,
            },
            Block::Command {
                name: "/test".into(),
                args: String::new(),
                output: vec![],
            },
            Block::PeerText {
                from: "peer".into(),
                mode: None,
                text: "hello".into(),
                addr: None,
                relay: None,
            },
            Block::UserText("untimed".into()),
        ];
        let speed = AnswerSpeed {
            tok: 64,
            ms: 2000,
            n: 1,
            model: "opus4.8".into(),
        };
        let mut answers = vec![Some(speed); 5];
        answers.push(None);
        let lines = render_blocks(
            &blocks,
            &[Some(1.0); 6],
            &[],
            &answers,
            &FoldPolicy::none(),
            "",
            false,
            false,
            None,
            None,
            &mut EmitState::default(),
        );
        for (i, line) in lines.iter().enumerate() {
            let v: Value = serde_json::from_str(line).unwrap();
            if i < 5 {
                assert_eq!(
                    v["ans"],
                    json!({"tok":64,"ms":2000,"n":1,"model":"opus4.8"})
                );
            } else {
                assert!(v.get("ans").is_none());
            }
        }
    }
}
