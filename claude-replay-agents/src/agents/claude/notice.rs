//! A notice from agent-accounts (#s754), the tool that moves agents between Claude accounts: a
//! move is coming, the session moved, a move was called off, no account has room, there is room
//! again. agent-accounts types each into the agent's pane as one signed element, the whole of what
//! is typed, and Claude Code records it as a prompt the person typed. The shape is
//! agentdev-toolbox's `agent-tooling/agent-accounts/docs/notice-format.md` (v1, toolbox 3a088cf):
//!
//! ```text
//! <agent-accounts v="1" kind="moved" at="…" id="aa-…" on="B" from="A" sig="<hex>">
//! <headline>what happened</headline>
//! <note>a fact</note>
//! <quote of="draft|answering">words quoted</quote>
//! <ask>what the agent does now</ask>
//! </agent-accounts>
//! ```
//!
//! It is the tool's notice only when three things hold, and anything else stays the text it is: it
//! opens a user turn at its first character (or the turn is wholly one `<pasted_content>` paste of
//! it, which is how Claude Code records a text of four lines or more: every notice is); its `sig`
//! verifies with this Mac's notice key; and its id is new to the session, which the fold checks
//! (`Replayer::notice_ids`). This module is the first two, read exactly as the toolbox's own
//! `verify_notice` reads them.
//!
//! The fold reads no files, so the key comes from a source the binary installs
//! ([`install_key_source`]); with none installed nothing verifies.

use super::inbox::{element_of, sig_matches};
use claude_replay_engine::seam::{Notice, NoticeQuote};
use std::path::PathBuf;
use std::sync::RwLock;

/// Where the key comes from, or `None` when this machine has none.
pub type KeySource = fn() -> Option<Vec<u8>>;

static SOURCE: RwLock<Option<KeySource>> = RwLock::new(None);

/// Install the key's source. The monitor and `agent-replay` install [`key_from_state_dir`].
pub fn install_key_source(source: KeySource) {
    if let Ok(mut s) = SOURCE.write() {
        *s = Some(source);
    }
}

/// agent-accounts' own place for the key: `notice-key` in `$AGENT_ACCOUNTS_STATE`, else in
/// `~/.local/state/agent-accounts`: 32 bytes. Read each time a notice is checked, so a key made
/// after the monitor started is found; refused, with one line on stderr per process, when anyone
/// but its owner may write it or it is not 32 bytes.
pub fn key_from_state_dir() -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let dir = std::env::var_os("AGENT_ACCOUNTS_STATE")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| {
                PathBuf::from(h)
                    .join(".local")
                    .join("state")
                    .join("agent-accounts")
            })
        })?;
    let path = dir.join("notice-key");
    let meta = std::fs::metadata(&path).ok()?;
    let refuse = |why: &str| {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            eprintln!(
                "agent-accounts notices: {} is {why}, so no notice is taken as the tool's",
                path.display()
            )
        });
        None
    };
    if !meta.is_file() || meta.mode() & 0o022 != 0 {
        return refuse("writable by others or not a file");
    }
    let key = std::fs::read(&path).ok()?;
    if key.len() != 32 {
        return refuse("not 32 bytes");
    }
    Some(key)
}

fn key() -> Option<Vec<u8>> {
    let source = (*SOURCE.read().ok()?)?;
    source()
}

/// The notice a user turn's text IS, when it is one whose signature verifies (checks 1 and 2).
/// `turn` is the text exactly as the client recorded it: a typed turn's content, or a queued
/// pickup's `prompt`.
pub(crate) fn verified(turn: &str) -> Option<Notice> {
    if !turn.contains(OPEN) {
        return None;
    }
    let parsed = parse(element_of(turn)?)?;
    let key = key()?;
    sig_matches(&key, &parsed.signed, &parsed.sig).then_some(parsed.notice)
}

const OPEN: &str = "<agent-accounts";
const CLOSE: &str = "</agent-accounts>";
/// v1's attributes, in the order they are written; each at most once, `sig` always last.
const ATTRS: [&str; 9] = ["v", "kind", "at", "id", "on", "from", "to", "until", "sig"];
/// The kinds v1 names. A kind added to v1 later is read as any notice is, from its headline, and
/// may carry `from`, `to` or `until`; these five carry each only where the format says.
const KINDS: [&str; 5] = ["moving", "moved", "called-off", "wait", "resume"];
const ONLY: [(&str, &[&str]); 3] = [
    ("from", &["moved"]),
    ("to", &["moving", "called-off"]),
    ("until", &["wait"]),
];

struct Parsed {
    signed: String,
    sig: String,
    notice: Notice,
}

/// The element read as `agent-accounts verify-notice` reads it: the opening tag at its first
/// character, its attributes v1's (each once, in their order, `sig` last and 32 lowercase hex
/// digits, `v="1"`, a kind, `at`, `id` and `on`, `from`, `to` and `until` only on their kinds), a
/// newline after the tag, then one line each for exactly one headline, the notes, the quotes and
/// one ask or more, in that order, a newline ending the last, the first closing tag after the
/// opening one, and nothing but whitespace after it.
fn parse(text: &str) -> Option<Parsed> {
    let (attrs, open_len) = attributes(text.strip_prefix(OPEN)?)?;
    let open_len = OPEN.len() + open_len;
    let (last, sig, sig_at) = attrs.last()?;
    if *last != "sig"
        || sig.len() != 32
        || !sig
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let names: Vec<&str> = attrs.iter().map(|(k, _, _)| *k).collect();
    let rank = |n: &str| ATTRS.iter().position(|a| *a == n);
    // Each once, each v1's, in v1's order: strictly rising ranks say all three.
    let ranks: Option<Vec<usize>> = names.iter().map(|n| rank(n)).collect();
    if !ranks?.windows(2).all(|w| w[0] < w[1]) {
        return None;
    }
    let get = |name: &str| {
        attrs
            .iter()
            .find(|(k, _, _)| *k == name)
            .map(|(_, v, _)| *v)
    };
    if get("v") != Some("1") {
        return None;
    }
    let after = text[open_len..].strip_prefix('\n')?;
    let end = after.find(CLOSE)?;
    if !after[end + CLOSE.len()..].trim().is_empty() {
        return None;
    }
    let required = |name: &str| get(name).filter(|v| !v.is_empty());
    let kind = required("kind")?;
    let (at, id, on) = (required("at")?, required("id")?, required("on")?);
    let mut kind_bytes = kind.bytes();
    if !kind_bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        || !kind_bytes.all(|b| b.is_ascii_lowercase() || b == b'-')
    {
        return None;
    }
    if KINDS.contains(&kind)
        && ONLY
            .iter()
            .any(|(name, kinds)| get(name).is_some() && !kinds.contains(&kind))
    {
        return None;
    }
    let body = &after[..end];
    let lines = body.strip_suffix('\n')?;
    let mut notice = Notice {
        kind: unescape(kind, true),
        id: unescape(id, true),
        at: unescape(at, true),
        on: unescape(on, true),
        from: get("from").map(|v| unescape(v, true)),
        to: get("to").map(|v| unescape(v, true)),
        until: get("until").map(|v| unescape(v, true)),
        headline: String::new(),
        notes: Vec::new(),
        quotes: Vec::new(),
        asks: Vec::new(),
    };
    // The parts' order: the headline (0), the notes (1), the quotes (2), the asks (3).
    let mut seen = Vec::new();
    for line in lines.split('\n') {
        match part(line)? {
            Part::Headline(t) => {
                seen.push(0);
                notice.headline = t;
            }
            Part::Note(t) => {
                seen.push(1);
                notice.notes.push(t);
            }
            Part::Quote(of, text) => {
                seen.push(2);
                notice.quotes.push(NoticeQuote { of, text });
            }
            Part::Ask(t) => {
                seen.push(3);
                notice.asks.push(t);
            }
        }
    }
    if !seen.windows(2).all(|w| w[0] <= w[1])
        || seen.iter().filter(|p| **p == 0).count() != 1
        || !seen.contains(&3)
    {
        return None;
    }
    Some(Parsed {
        signed: format!("{}>\n{body}", &text[..OPEN.len() + sig_at]),
        sig: sig.to_string(),
        notice,
    })
}

/// A tag's attributes, ` name="value"` each, then `>`: the name, the value as written, and where
/// ` name="…"` starts in `s`; and how far the tag runs, its `>` included. A name is lowercase
/// letters and `-`, a value holds no `"`, `<` or `>`; anything else and it is not the format's.
#[allow(clippy::type_complexity)]
fn attributes(s: &str) -> Option<(Vec<(&str, &str, usize)>, usize)> {
    let mut out = Vec::new();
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
        let value = &rest[eq + 2..close];
        if value.contains(['<', '>']) {
            return None;
        }
        out.push((name, value, at));
        at += 1 + close + 1;
    }
}

enum Part {
    Headline(String),
    Note(String),
    Quote(String, String),
    Ask(String),
}

/// One line of the body: `<headline>`, `<note>`, `<ask>` or `<quote of="…">`, its text never
/// empty and holding no `<`, `>` or newline, unescaped.
fn part(line: &str) -> Option<Part> {
    let words = |inner: &str| {
        (!inner.is_empty() && !inner.contains(['<', '>'])).then(|| unescape(inner, false))
    };
    let inside = |tag: &str| {
        line.strip_prefix(&format!("<{tag}>"))?
            .strip_suffix(&format!("</{tag}>"))
    };
    if let Some(inner) = inside("headline") {
        return words(inner).map(Part::Headline);
    }
    if let Some(inner) = inside("note") {
        return words(inner).map(Part::Note);
    }
    if let Some(inner) = inside("ask") {
        return words(inner).map(Part::Ask);
    }
    let (of, rest) = line.strip_prefix("<quote of=\"")?.split_once("\">")?;
    let mut of_bytes = of.bytes();
    if !of_bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        || !of_bytes.all(|b| b.is_ascii_lowercase() || b == b'-')
    {
        return None;
    }
    let text = words(rest.strip_suffix("</quote>")?)?;
    Some(Part::Quote(of.to_string(), text))
}

/// The format's escapes, read in one pass: `&amp;`, `&lt;` and `&gt;` everywhere, `&quot;` in an
/// attribute's value too. Anything else that starts with `&` is the text it is.
fn unescape(s: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let known = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
        ];
        match known
            .iter()
            .take(if attribute { 4 } else { 3 })
            .find(|(e, _)| tail.starts_with(e))
        {
            Some((e, c)) => {
                out.push(*c);
                rest = &tail[e.len()..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Sign a notice the way agent-accounts does, for tests here and in other crates: `element` with
/// ` sig="-"` ending its opening tag, replaced by the signature under `key`. It cuts the element up
/// without judging it, so it signs what [`verified`] then refuses (another version) as well.
#[doc(hidden)]
pub fn sign_for_test(key: &[u8], element: &str) -> String {
    const MARK: &str = " sig=\"-\">\n";
    let at = element
        .find(MARK)
        .expect("an opening tag ending in sig=\"-\"");
    let body_from = at + MARK.len();
    let body_to = body_from + element[body_from..].find(CLOSE).expect("a closing tag");
    let signed = format!("{}>\n{}", &element[..at], &element[body_from..body_to]);
    let sig = &super::inbox::to_hex(&super::inbox::hmac_sha256(key, signed.as_bytes()))[..32];
    element.replacen(" sig=\"-\"", &format!(" sig=\"{sig}\""), 1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The format's test key, 32 zero bytes (`docs/notice-format.md`'s samples are signed with it).
    pub(crate) fn zero_key() -> Option<Vec<u8>> {
        Some(vec![0u8; 32])
    }

    // The six samples of agentdev-toolbox's `agent-tooling/agent-accounts/docs/notice-format.md`
    // (toolbox 3a088cf), byte for byte, each signed by agent-accounts' own code with the zero key.

    pub(crate) const MOVING: &str = r#"<agent-accounts v="1" kind="moving" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-3f9a1c" on="A" to="B" sig="a2b18985a350ad5a0c80ad02c470cbd2">
<headline>Every agent is moving to Claude account B.</headline>
<note>When your turn ends (at 07:20 it is interrupted if it hasn't), this session is compacted (/compact, 5 min at most), then gets /exit and is resumed on B with the summary.</note>
<ask>Write down your on-going work where you'll find it again, and tell your subagents to do the same.</ask>
<ask>Wrap up as soon as you can.</ask>
</agent-accounts>"#;

    pub(crate) const MOVED: &str = r#"<agent-accounts v="1" kind="moved" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-7b2e04" on="B" from="A" sig="961411ea0f90e65b14b79fb6293ab549">
<headline>This session moved from Claude account A to B at 07:18: the move interrupted your turn at 07:17, at its /exit step.</headline>
<note>Your conversation was compacted first, on A, so what you have now is its summary.</note>
<note>Your background work stopped as it moved (shell · bash test-usage.sh). This session may still list it as running.</note>
<note>A worker you started yourself (claude -p, codex exec) stays on A.</note>
<quote of="answering">finish the release notes</quote>
<ask>Check `git status` and any step you left half-done before going on.</ask>
<ask>Start again what you still need of that background work.</ask>
<ask>Start again a worker you still need.</ask>
<ask>Then carry on.</ask>
</agent-accounts>"#;

    pub(crate) const MOVED_DRAFT: &str = r#"<agent-accounts v="1" kind="moved" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-c41d9e" on="B" from="A" sig="fc290a2b1be5267fc1b948ce19fe8245">
<headline>This session moved from Claude account A to B at 07:18: your Claude was stopped at 07:18, the move's last step, as it hadn't ended.</headline>
<note>Its compaction was left as it was (the move never types into a draft, a choice or a prompt), so it may have moved with its whole conversation.</note>
<note>A person had typed the draft quoted below in your box, unsent, when you were stopped.</note>
<note>A permission prompt you were waiting on was dropped: Bash command rm -r build.</note>
<note>A worker you started yourself (claude -p, codex exec) was stopped with you, unless it ran in a session of its own (then it stays on A).</note>
<quote of="draft">one more thing: keep &lt;b&gt;bold&lt;/b&gt; &amp; "quoted"</quote>
<quote of="answering">tidy the fixtures</quote>
<ask>Check `git status` and any step you left half-done before going on.</ask>
<ask>Tell the person who typed that draft, so they can send it again.</ask>
<ask>Ask again for that permission if you still need it.</ask>
<ask>Start again a worker you still need.</ask>
<ask>Then carry on.</ask>
</agent-accounts>"#;

    pub(crate) const CALLED_OFF: &str = r#"<agent-accounts v="1" kind="called-off" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-0e5f72" on="A" to="B" sig="6bee60bd1c0660449f271273d8e9d300">
<headline>The move to Claude account B was called off (the run was stopped (by a person)), so this session stays on A.</headline>
<note>The move interrupted your turn at 07:16 to compact your conversation first, and it was compacted: what you have now is its summary.</note>
<quote of="answering">tidy the fixtures</quote>
<ask>Check `git status` and any step you left half-done.</ask>
<ask>Then carry on.</ask>
</agent-accounts>"#;

    pub(crate) const WAIT: &str = r#"<agent-accounts v="1" kind="wait" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-9a6b13" on="A" until="2026-11-29T10:18:00+08:00" sig="b419161cf8360e8122cf1217480943fe">
<headline>Claude account A is at 100% of its week, and no account has room until Sun 10:18.</headline>
<note>That is when B's limit resets (if no move to it follows, until Mon 09:18, when A's own limit resets).</note>
<note>Nothing is stopped.</note>
<note>Once an account has room, you are either moved to it with your conversation, or told here to carry on.</note>
<ask>Write down your on-going work where you'll find it again, and tell your subagents to do the same.</ask>
<ask>Finish the step you're on.</ask>
<ask>Then wait at your prompt and start nothing new.</ask>
</agent-accounts>"#;

    pub(crate) const RESUME: &str = r#"<agent-accounts v="1" kind="resume" at="2026-11-29T07:18:00+08:00" id="aa-1795907880000-52c8d0" on="A" sig="661cb8eee88b40cc1f8442f3f4917cc7">
<headline>Claude account A has room again.</headline>
<ask>Carry on where you left off, from the notes you wrote down when you were asked to wait.</ask>
</agent-accounts>"#;

    pub(crate) const SAMPLES: [&str; 6] = [MOVING, MOVED, MOVED_DRAFT, CALLED_OFF, WAIT, RESUME];

    /// Claude Code's record of a paste of four lines or more: the whole turn.
    pub(crate) fn wrapped(t: &str, id: &str) -> String {
        format!("\n\n<pasted_content id=\"{id}\">\n{t}\n</pasted_content id=\"{id}\">\n")
    }

    /// The samples as the doc writes them (copied from it at toolbox 3a088cf), the same bytes the
    /// toolbox's tests pin. Each carries the sig the doc gives it, so a copy that drifted by a
    /// byte would no longer verify here.
    #[test]
    fn every_sample_of_the_format_verifies_with_the_zero_key() {
        install_key_source(zero_key);
        for s in SAMPLES {
            let n = verified(s).unwrap_or_else(|| panic!("a sample does not verify: {s}"));
            assert!(!n.headline.is_empty() && !n.asks.is_empty());
            // Re-signing the sample with its sig taken out gives the same sig: the signed bytes
            // are read as the toolbox signs them.
            let sig_at = s.find(" sig=\"").unwrap();
            let unsigned = format!("{} sig=\"-\"{}", &s[..sig_at], &s[sig_at + 6 + 32 + 1..]);
            assert_eq!(sign_for_test(&[0u8; 32], &unsigned), s);
        }
    }

    #[test]
    fn a_sample_reads_whole() {
        install_key_source(zero_key);
        let n = verified(MOVED_DRAFT).expect("verifies");
        assert_eq!(
            (n.kind.as_str(), n.id.as_str(), n.at.as_str(), n.on.as_str()),
            (
                "moved",
                "aa-1795907880000-c41d9e",
                "2026-11-29T07:18:00+08:00",
                "B"
            )
        );
        assert_eq!(
            (n.from.as_deref(), n.to.as_deref(), n.until.as_deref()),
            (Some("A"), None, None)
        );
        assert!(n
            .headline
            .starts_with("This session moved from Claude account A to B"));
        assert_eq!(n.notes.len(), 4);
        assert_eq!(
            n.quotes,
            vec![
                NoticeQuote {
                    of: "draft".into(),
                    text: r#"one more thing: keep <b>bold</b> & "quoted""#.into()
                },
                NoticeQuote {
                    of: "answering".into(),
                    text: "tidy the fixtures".into()
                },
            ]
        );
        assert_eq!(n.asks.len(), 5);
        let w = verified(WAIT).unwrap();
        assert_eq!(w.until.as_deref(), Some("2026-11-29T10:18:00+08:00"));
        let r = verified(RESUME).unwrap();
        assert!(r.notes.is_empty() && r.quotes.is_empty() && r.asks.len() == 1);
    }

    #[test]
    fn a_whole_paste_of_one_counts_and_a_part_of_one_does_not() {
        install_key_source(zero_key);
        assert!(verified(&wrapped(MOVED, "1")).is_some());
        // Words before or after the paste: the paste is only part of the turn.
        assert!(verified(&format!("look:{}", wrapped(MOVED, "1"))).is_none());
        assert!(verified(&format!("{} thanks", wrapped(MOVED, "1"))).is_none());
        // Not at the turn's first character.
        assert!(verified(&format!(" {MOVED}")).is_none());
        assert!(verified(&format!("note: {MOVED}")).is_none());
        // Whitespace after the closing tag is no text after it.
        assert!(verified(&format!("{MOVED}\n\n")).is_some());
        // A closing id that differs is no paste.
        let bad = format!("<pasted_content id=\"1\">\n{MOVED}\n</pasted_content id=\"2\">");
        assert!(verified(&bad).is_none());
    }

    /// Each refusal the toolbox's `verify-notice` names, made from a sample, then signed again
    /// where the change is to the shape rather than the bytes, so it is the shape that refuses.
    #[test]
    fn a_notice_out_of_its_shape_is_text() {
        install_key_source(zero_key);
        let unsigned = |s: &str| {
            let sig_at = s.find(" sig=\"").unwrap();
            let end = s[sig_at + 6..].find('"').unwrap() + sig_at + 6;
            format!("{} sig=\"-\"{}", &s[..sig_at], &s[end + 1..])
        };
        let resign = |s: &str| sign_for_test(&[0u8; 32], &unsigned(s));
        // The shape stands only where the change was the point: re-signed, each still verifies
        // until the change is made.
        assert!(verified(&resign(MOVED)).is_some());
        let refused = |what: &str, s: String| {
            assert!(verified(&s).is_none(), "{what} verified: {s}");
        };
        // A byte flipped after signing.
        refused(
            "a changed word",
            MOVED.replacen("Then carry on.", "Then carry on!", 1),
        );
        refused(
            "a changed attribute",
            MOVED.replacen("on=\"B\"", "on=\"C\"", 1),
        );
        // Signed under another key.
        refused("another key", sign_for_test(&[1u8; 32], &unsigned(MOVED)));
        refused(
            "another version",
            resign(&MOVED.replacen("v=\"1\"", "v=\"2\"", 1)),
        );
        refused(
            "attributes out of order",
            resign(&MOVED.replacen("on=\"B\" from=\"A\"", "from=\"A\" on=\"B\"", 1)),
        );
        refused(
            "an attribute given twice",
            resign(&MOVED.replacen("on=\"B\"", "on=\"B\" on=\"C\"", 1)),
        );
        refused(
            "an attribute v1 has not",
            resign(&MOVED.replacen("from=\"A\"", "from=\"A\" via=\"x\"", 1)),
        );
        refused(
            "an attribute on a kind it does not belong to",
            resign(&MOVED.replacen("from=\"A\"", "from=\"A\" to=\"C\"", 1)),
        );
        refused(
            "no id",
            resign(&MOVED.replacen(" id=\"aa-1795907880000-7b2e04\"", "", 1)),
        );
        refused(
            "an empty on",
            resign(&MOVED.replacen("on=\"B\"", "on=\"\"", 1)),
        );
        refused(
            "a kind not in its letters",
            resign(&MOVED.replacen("kind=\"moved\"", "kind=\"Moved\"", 1)),
        );
        // Read before the signature is, so it needs none.
        refused(
            "no newline after the tag",
            MOVED.replacen("\">\n<headline>", "\"><headline>", 1),
        );
        refused(
            "no newline before the closing tag",
            resign(&MOVED.replacen("</ask>\n</agent-accounts>", "</ask></agent-accounts>", 1)),
        );
        refused("text after the closing tag", format!("{MOVED} and more"));
        refused("no closing tag", MOVED.replacen("</agent-accounts>", "", 1));
        refused(
            "an empty part",
            resign(&MOVED.replacen(
                "<note>A worker you started yourself (claude -p, codex exec) stays on A.</note>",
                "<note></note>",
                1,
            )),
        );
        refused(
            "a line that is no part",
            resign(&MOVED.replacen(
                "<ask>Then carry on.</ask>",
                "<ask>Then carry on.</ask>\nand more",
                1,
            )),
        );
        refused(
            "parts out of order",
            resign(&MOVED.replacen(
                "<ask>Then carry on.</ask>",
                "<ask>Then carry on.</ask>\n<note>late</note>",
                1,
            )),
        );
        refused(
            "two headlines",
            resign(&RESUME.replacen("</headline>", "</headline>\n<headline>again</headline>", 1)),
        );
        refused(
            "no ask",
            resign(&RESUME.replacen("\n<ask>Carry on where you left off, from the notes you wrote down when you were asked to wait.</ask>", "", 1)),
        );
        refused(
            "a quote of no known shape",
            resign(&MOVED.replacen("of=\"answering\"", "of=\"Answering\"", 1)),
        );
        refused(
            "a short sig",
            MOVED.replacen("sig=\"961411ea", "sig=\"961411e", 1),
        );
        refused(
            "an upper-case sig",
            MOVED.replacen("sig=\"961411ea", "sig=\"961411EA", 1),
        );
        // A kind added to v1 later is read as any notice is, and may carry what it carries.
        let later = resign(
            &RESUME
                .replacen("kind=\"resume\"", "kind=\"paused\"", 1)
                .replacen(" on=\"A\"", " on=\"A\" to=\"B\"", 1),
        );
        assert_eq!(verified(&later).map(|n| n.kind), Some("paused".into()));
    }

    #[test]
    fn the_escapes_are_read_in_one_pass() {
        assert_eq!(
            unescape("&amp;lt; &lt;&gt; &quot; &x;", false),
            "&lt; <> &quot; &x;"
        );
        assert_eq!(unescape("&amp;quot; &quot;", true), "&quot; \"");
    }
}
