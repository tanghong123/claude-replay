//! Opt-in secret masking for what leaves the machine (#365).
//!
//! Two surfaces carry transcript text off this machine: a `--dump-html` file someone sends on, and
//! the pages a paired phone reads over the tailnet. A transcript is full of keys an agent printed
//! or read — an `.env` it opened, a `curl -H "Authorization: Bearer …"` it ran — and nothing was
//! redacted on either. This replaces the known secret SHAPES, at render or serve time and never in
//! the transcript, with `*` of the SAME LENGTH: the bytes a page range-reads by offset (`/records`)
//! stay where they were, and a JSON string stays a JSON string.
//!
//! The rule set is small on purpose, after loongsuite-pilot's (a cheap prefilter, then rules):
//! provider keys by their published prefixes, JWTs, bearer tokens, the body of a private key, a
//! password in a URL. A generic "anything after `password=`" rule would mask half a transcript's
//! prose; a shape with a prefix is either a secret or a deliberate fake.
//!
//! **The short copies** (#s1448). A turn's label is a second, shorter copy of its prompt's words,
//! and a secret can stand in it where no shape reads it: glued to a word, once the label drops the
//! marks between them, or cut at the label's width, shorter than its shape's least length. So a
//! JSON body gets two more looks, both over its short strings (`SHORT`) alone. In one that is cut
//! (`…`), a shape that runs into the cut counts however short (`cut_shapes`). And once the whole
//! body is covered, what was covered is looked for again in every short string ([`Masker`]).
//!
//! Inside a JSON string it never touches a backslash or the byte after it, so an escape — and the
//! string's end — survives every replacement; and it leaves a string that is a base64 `data:` URI or a long
//! run of base64 alone (a pasted image), where a key's letters could occur by chance.

/// What the monitor masks, from `<state>/mask-policy.json` beside `render-policy.json`:
/// `{"mode": "remote"}`. `off` (the default when the file is absent), `remote` — only for a client
/// that is not on this machine, the phone over the tailnet (the local desktop is untouched) — or
/// `always`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskPolicy {
    Off,
    Remote,
    Always,
}

impl MaskPolicy {
    /// Read from a policy file's text; anything unreadable is `Off` — masking is opt-in.
    pub fn parse(raw: &str) -> Self {
        let v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
        match v.get("mode").and_then(|m| m.as_str()) {
            Some("remote") => Self::Remote,
            Some("always") => Self::Always,
            _ => Self::Off,
        }
    }

    /// Whether a response to this client is masked.
    pub fn masks(self, client_is_local: bool) -> bool {
        match self {
            Self::Off => false,
            Self::Remote => !client_is_local,
            Self::Always => true,
        }
    }
}

/// The monitor's policy, read once from `<state>/mask-policy.json`. Tests get `Off` and never read
/// the disk, as the render policy's do (#153).
pub fn policy() -> MaskPolicy {
    #[cfg(any(test, feature = "hermetic-tests"))]
    {
        MaskPolicy::Off
    }
    #[cfg(not(any(test, feature = "hermetic-tests")))]
    {
        static POLICY: std::sync::OnceLock<MaskPolicy> = std::sync::OnceLock::new();
        *POLICY.get_or_init(|| {
            std::fs::read_to_string(super::sig::state_dir().join("mask-policy.json"))
                .map(|raw| MaskPolicy::parse(&raw))
                .unwrap_or(MaskPolicy::Off)
        })
    }
}

/// Mask a response body as the policy says for this client (#365): a JSON body string by string,
/// a plain-text one whole. Same length, so `Content-Length` and every offset hold.
pub fn mask_body(content_type: &str, body: &mut [u8]) -> usize {
    if content_type.starts_with("application/json") {
        mask_json_bytes(body)
    } else if content_type.starts_with("text/plain") {
        mask_text_bytes(body)
    } else {
        0
    }
}

const WORD: fn(u8) -> bool = |b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';

/// A token rule: a literal prefix, the bytes the token may carry after it, and how many at least.
struct Token {
    prefix: &'static [u8],
    body: fn(u8) -> bool,
    min: usize,
    /// At most this many body bytes, when the shape is fixed (an AWS key id is exactly 16).
    max: usize,
}

fn key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}
fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}
fn upper_digit(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}
fn alnum_underscore(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The provider keys, by their published prefixes. Longer prefixes first, so `sk-ant-` is
/// Anthropic's and not the OpenAI rule's.
const TOKENS: &[Token] = &[
    Token {
        prefix: b"sk-ant-",
        body: key_char,
        min: 20,
        max: usize::MAX,
    },
    Token {
        prefix: b"sk-proj-",
        body: key_char,
        min: 20,
        max: usize::MAX,
    },
    Token {
        prefix: b"sk-",
        body: key_char,
        min: 20,
        max: usize::MAX,
    },
    Token {
        prefix: b"github_pat_",
        body: alnum_underscore,
        min: 40,
        max: usize::MAX,
    },
    Token {
        prefix: b"ghp_",
        body: alnum,
        min: 30,
        max: usize::MAX,
    },
    Token {
        prefix: b"gho_",
        body: alnum,
        min: 30,
        max: usize::MAX,
    },
    Token {
        prefix: b"ghu_",
        body: alnum,
        min: 30,
        max: usize::MAX,
    },
    Token {
        prefix: b"ghs_",
        body: alnum,
        min: 30,
        max: usize::MAX,
    },
    Token {
        prefix: b"ghr_",
        body: alnum,
        min: 30,
        max: usize::MAX,
    },
    Token {
        prefix: b"glpat-",
        body: key_char,
        min: 20,
        max: usize::MAX,
    },
    Token {
        prefix: b"xoxb-",
        body: key_char,
        min: 10,
        max: usize::MAX,
    },
    Token {
        prefix: b"xoxp-",
        body: key_char,
        min: 10,
        max: usize::MAX,
    },
    Token {
        prefix: b"xoxa-",
        body: key_char,
        min: 10,
        max: usize::MAX,
    },
    Token {
        prefix: b"xoxs-",
        body: key_char,
        min: 10,
        max: usize::MAX,
    },
    Token {
        prefix: b"AKIA",
        body: upper_digit,
        min: 16,
        max: 16,
    },
    Token {
        prefix: b"ASIA",
        body: upper_digit,
        min: 16,
        max: 16,
    },
    Token {
        prefix: b"AIza",
        body: key_char,
        min: 35,
        max: 35,
    },
];

/// Mask every secret shape in `bytes`, in place, with `*` of the same length. Returns how many
/// were masked. The bytes may be a JSON string's raw contents: escapes are never touched.
pub fn mask_text_bytes(bytes: &mut [u8]) -> usize {
    mask_shapes(bytes, None)
}

/// Mask one message's own words, as the page covers them in a record (#s1448): the shapes, and in a
/// short message the copies of what they covered (a token named, then used in an `Authorization`
/// header). What quotes a message calls this before it cuts, since a quote may hold the bare copy
/// alone. Returns the count of the shapes found.
pub fn mask_message(text: &mut [u8]) -> usize {
    Masker::default().message(text)
}

/// The shapes' pass over `bytes`; `note` keeps what it covers, for the short copies of it.
fn mask_shapes(bytes: &mut [u8], mut note: Option<&mut Noted>) -> usize {
    let (mut masked, open) = mask_private_keys(bytes);
    let mut i = 0;
    while i < bytes.len() {
        if !may_start(bytes[i]) {
            i += 1;
            continue;
        }
        if let Some((from, end)) = token_at(bytes, i).or_else(|| jwt_at(bytes, i)) {
            if let Some(noted) = note.as_deref_mut() {
                noted.shaped(&bytes[i..from], &bytes[from..end]);
            }
            star(bytes, i, end);
            masked += 1;
            i = end;
            continue;
        }
        if let Some((from, end)) = bearer_at(bytes, i) {
            if let Some(noted) = note.as_deref_mut() {
                noted.shaped(&bytes[i..from], &bytes[from..end]);
            }
            star(bytes, from, end);
            masked += 1;
            i = end;
            continue;
        }
        if let Some((from, end)) = url_password_at(bytes, i) {
            if let Some(noted) = note.as_deref_mut() {
                noted.placed(&bytes[i..from], &bytes[from..end]);
            }
            star(bytes, from, end);
            masked += 1;
            i = end;
            continue;
        }
        i += 1;
    }
    // Last, so that a secret behind the header is noted first and its copies elsewhere are covered.
    if let Some((from, to)) = open {
        star(bytes, from, to);
    }
    masked
}

/// Whether a secret's shape can start with `b`: a token's prefix, a JWT's `e`, a bearer's `b`, a URL's
/// `:`. Every other byte is passed over at once (ordinary text masked 1.5 to 2 times slower when each
/// byte tried every prefix, #s288).
fn may_start(b: u8) -> bool {
    static STARTS: std::sync::OnceLock<[bool; 256]> = std::sync::OnceLock::new();
    STARTS.get_or_init(|| {
        let mut t = [false; 256];
        for tok in TOKENS {
            t[usize::from(tok.prefix[0])] = true;
        }
        for &b in b"ebB:" {
            t[usize::from(b)] = true;
        }
        t
    })[usize::from(b)]
}

/// Mask the secrets inside every JSON string of `body` (a JSON document or JSON lines), leaving
/// the structure — quotes, escapes, keys' names — exactly where it was. Returns how many.
pub fn mask_json_bytes(body: &mut [u8]) -> usize {
    Masker::default().json(body)
}

/// Give `each` the raw contents of every JSON string of `body` that is not a blob.
fn each_string(body: &mut [u8], mut each: impl FnMut(&mut [u8])) {
    let mut i = 0;
    while i < body.len() {
        if body[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        while j < body.len() && body[j] != b'"' {
            j += if body[j] == b'\\' { 2 } else { 1 };
        }
        let end = j.min(body.len());
        if !is_blob(&body[start..end]) {
            each(&mut body[start..end]);
        }
        i = end + 1;
    }
}

/// How long a JSON string may be, in raw bytes, to be read as a copy that was shortened: the widest
/// cut is 160 characters, and a long string is the text itself.
const SHORT: usize = 1024;

/// Masks a body, then what was taken from its text: it remembers what it covered (#s1448).
#[derive(Default)]
pub struct Masker {
    noted: Noted,
}

impl Masker {
    /// [`mask_json_bytes`], and what is covered is remembered. The count is of the shapes found
    /// whole, not of the covers of their copies.
    pub fn json(&mut self, body: &mut [u8]) -> usize {
        let mut masked = 0;
        let mut cut = false;
        let noted = &mut self.noted;
        each_string(body, |s| {
            masked += mask_shapes(s, Some(noted));
            // A long text can end in a cut too (#s1452): a task's description, at 8,191 characters.
            if s.len() > SHORT && s.ends_with(CUT) {
                cut_shape_at(s, s.len() - CUT.len());
            }
            cut |= s.len() <= SHORT && !cuts(s).is_empty();
        });
        // A second walk, since a record's label comes before the text it was cut from: made only
        // for a body with something to look for, so a reply without a secret pays one walk.
        if !noted.is_empty() {
            noted.sort();
        } else if !cut {
            return masked;
        }
        each_string(body, |s| {
            if s.len() <= SHORT {
                noted.copies(s, true);
            }
        });
        masked
    }

    /// [`mask_message`], for a text that goes out beside a body, as a bundle's file does (#s1451):
    /// what was covered before is covered in it too when it is short, and what it covers is
    /// remembered.
    pub fn message(&mut self, text: &mut [u8]) -> usize {
        let masked = mask_shapes(text, Some(&mut self.noted));
        if text.len() <= SHORT {
            self.noted.sort();
            self.noted.copies(text, false);
        }
        masked
    }

    /// Remember what `message` would cover in `text` without covering it, so that a body masked
    /// first covers its copies.
    pub fn note(&mut self, text: &[u8]) {
        mask_shapes(&mut text.to_vec(), Some(&mut self.noted));
    }

    /// Mask a file's name, and remember what was covered (#s1451). `-` and `_` join the words of a
    /// name, so a shape is looked for after each of them too, where a body's pass sees none. There
    /// it counts only with a digit or a capital letter, as a cut `sk-` does: `plot-sk-learn-…` is a
    /// name's words.
    pub fn name(&mut self, name: &mut String) {
        let mut bytes = std::mem::take(name).into_bytes();
        mask_shapes(&mut bytes, Some(&mut self.noted));
        for at in 1..bytes.len() {
            if !matches!(bytes[at - 1], b'-' | b'_') {
                continue;
            }
            let piece = &mut bytes[at..];
            // Where the secret starts and ends, and where its cover does: a token's takes in its
            // prefix, a bearer's leaves the word.
            let Some((from, end, cover)) = token_at(piece, 0)
                .or_else(|| jwt_at(piece, 0))
                .map(|(from, end)| (from, end, 0))
                .or_else(|| bearer_at(piece, 0).map(|(from, end)| (from, end, from)))
            else {
                continue;
            };
            if random(&piece[from..end]) {
                self.noted.shaped(&piece[..from], &piece[from..end]);
                star(piece, cover, end);
            }
        }
        self.noted.sort();
        self.noted.copies(&mut bytes, false);
        // Only ASCII bytes are ever replaced, so the text is still UTF-8.
        *name = String::from_utf8(bytes).unwrap_or_default();
    }

    /// Mask a short plain text taken from a body's: a sidebar label, a page's title.
    pub fn short(&mut self, text: &mut String) {
        let mut bytes = std::mem::take(text).into_bytes();
        mask_shapes(&mut bytes, None);
        self.noted.sort();
        self.noted.copies(&mut bytes, false);
        // Only ASCII bytes are ever replaced, so the text is still UTF-8.
        *text = String::from_utf8(bytes).unwrap_or_default();
    }
}

/// The least length of a covered secret that is looked for anywhere: every token's body is at
/// least this long.
const ANYWHERE: usize = 8;

/// The secrets that are prefixes of a secret, as a chain up from it: `parent` is the longest of
/// them, `jump` one further up (itself at the chain's top), so that the chain is climbed in steps
/// that grow, not one at a time (2,000 tokens each a prefix of the next are climbed in 20).
#[derive(Clone, Copy)]
struct Above {
    parent: Option<usize>,
    jump: usize,
    depth: usize,
}

/// What the shapes' pass covered, as it stood.
#[derive(Default)]
struct Noted {
    /// The secrets looked for anywhere. Sorted by `sort`.
    secrets: Vec<Vec<u8>>,
    /// For each of `secrets`, the others that are prefixes of it.
    above: Vec<Above>,
    /// The first two bytes of each of `secrets`, one bit per pair: what a position is asked first.
    pairs: Vec<u64>,
    /// Each secret with the marker before it that is none (`sk-ant-`, `Bearer `, `://user:`), and
    /// the marker's length: what a cut string's end is compared with. Sorted by `sort`.
    placed: Vec<(Vec<u8>, usize)>,
    /// The first two bytes of each of `placed`, as `pairs` holds those of `secrets`.
    starts: Vec<u64>,
    sorted: bool,
}

fn pair(a: u8, b: u8) -> (usize, u64) {
    let n = usize::from(a) << 8 | usize::from(b);
    (n / 64, 1 << (n % 64))
}

impl Noted {
    /// A secret whose shape says it is one wherever it stands.
    fn shaped(&mut self, marker: &[u8], secret: &[u8]) {
        if secret.len() >= ANYWHERE {
            self.secrets.push(secret.to_vec());
        }
        self.placed(marker, secret);
    }

    /// A secret known by its place alone, as a URL's password is (`postgres`, `password`): it is
    /// looked for only behind its marker.
    fn placed(&mut self, marker: &[u8], secret: &[u8]) {
        self.placed.push(([marker, secret].concat(), marker.len()));
        self.sorted = false;
    }

    fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }

    fn sort(&mut self) {
        if self.sorted {
            return;
        }
        self.sorted = true;
        self.placed.sort();
        self.placed.dedup_by(|b, a| a.0 == b.0);
        self.starts = vec![0; 1024];
        for (whole, _) in &self.placed {
            // A marker is 3 bytes or more (`eyJ`).
            let (word, bit) = pair(whole[0], whole[1]);
            self.starts[word] |= bit;
        }
        self.secrets.sort();
        self.secrets.dedup();
        self.pairs = vec![0; 1024];
        self.above = Vec::with_capacity(self.secrets.len());
        // In sorted order a secret's prefixes come before it, so they are the top of a stack.
        let mut stack: Vec<usize> = Vec::new();
        for (i, secret) in self.secrets.iter().enumerate() {
            while stack
                .last()
                .is_some_and(|&p| !secret.starts_with(&self.secrets[p]))
            {
                stack.pop();
            }
            self.above.push(match stack.last() {
                None => Above {
                    parent: None,
                    jump: i,
                    depth: 0,
                },
                Some(&p) => {
                    // A jump pointer (Myers): as long as the two before it together, or one step.
                    let (depth, j) = (self.above[p].depth, self.above[p].jump);
                    let jj = self.above[j].jump;
                    let jump = if depth - self.above[j].depth
                        == self.above[j].depth - self.above[jj].depth
                    {
                        jj
                    } else {
                        p
                    };
                    Above {
                        parent: Some(p),
                        jump,
                        depth: depth + 1,
                    }
                }
            });
            stack.push(i);
            let (word, bit) = pair(secret[0], secret[1]);
            self.pairs[word] |= bit;
        }
    }

    /// The length of the longest noted secret `text` begins with.
    fn begins(&self, text: &[u8]) -> Option<usize> {
        let (word, bit) = pair(*text.first()?, *text.get(1)?);
        if self.pairs.get(word).is_none_or(|w| w & bit == 0) {
            return None;
        }
        // The greatest secret not after `text`; a prefix of `text` is it or one of its prefixes.
        let mut at = self
            .secrets
            .partition_point(|s| s.as_slice() <= text)
            .checked_sub(1)?;
        // Of that one and its prefixes, those no longer than what it shares with `text` are
        // prefixes of `text`: climb to the longest of them.
        let shared = self.secrets[at]
            .iter()
            .zip(text)
            .take_while(|(a, b)| a == b)
            .count();
        while self.secrets[at].len() > shared {
            let Above { parent, jump, .. } = self.above[at];
            let parent = parent?;
            at = if self.secrets[jump].len() > shared {
                jump
            } else {
                parent
            };
        }
        Some(self.secrets[at].len())
    }

    /// The two looks a short string gets: for what was noted, then for a shape cut short. In that
    /// order: a cut shape's cover (a JWT's second part, say) would break up a noted secret.
    fn copies(&self, text: &mut [u8], json: bool) {
        if !self.is_empty() {
            self.cover(text, json);
        }
        cut_shapes(text);
    }

    /// Cover what was noted where `text`, a short string, holds it: a secret anywhere, and before
    /// each cut the beginning of a marker and secret that reaches into the secret. `json`: the
    /// bytes are a JSON string's raw contents, so escapes are left whole.
    fn cover(&self, text: &mut [u8], json: bool) {
        let mut found: Vec<(usize, usize)> = Vec::new();
        for i in 0..text.len() {
            if let Some(n) = self.begins(&text[i..]) {
                found.push((i, i + n));
            }
        }
        // No secret holds a `…`, so each cut's look starts past the cut before it.
        let mut past = 0;
        for cut in cuts(text) {
            for i in past..cut.saturating_sub(1) {
                let (word, bit) = pair(text[i], text[i + 1]);
                if self.starts.get(word).is_none_or(|w| w & bit == 0) {
                    continue;
                }
                let tail = &text[i..cut];
                let at = self.placed.partition_point(|(w, _)| w.as_slice() < tail);
                if let Some((whole, marker)) = self.placed.get(at) {
                    if tail.len() > *marker && whole.starts_with(tail) {
                        found.push((i + marker, cut));
                    }
                }
            }
            past = cut + CUT.len();
        }
        if found.is_empty() {
            return;
        }
        let mut hidden = vec![false; text.len()];
        for (from, to) in found {
            hidden[from..to].fill(true);
        }
        let mut k = 0;
        while k < text.len() {
            if json && text[k] == b'\\' {
                k += if unicode_escape_at(text, k) { 6 } else { 2 };
                continue;
            }
            if hidden[k] && text[k] < 0x80 {
                text[k] = b'*';
            }
            k += 1;
        }
    }
}

/// What a label, a title and the like end in where they were cut.
const CUT: &[u8] = "…".as_bytes();

/// Where `text` was cut: each `…`, since words can follow one (a title's ` · Claude Code`).
fn cuts(text: &[u8]) -> Vec<usize> {
    if !text.contains(&CUT[0]) {
        return Vec::new();
    }
    text.windows(CUT.len())
        .enumerate()
        .filter(|(_, w)| *w == CUT)
        .map(|(i, _)| i)
        .collect()
}

/// Cover a shape that runs into a cut, though what is left of it is shorter than the shape asks:
/// for a string whose whole text is not in the same body (a session's title in the list). A
/// private key's block is `mask_private_keys`'s.
fn cut_shapes(text: &mut [u8]) {
    for cut in cuts(text) {
        cut_shape_at(text, cut);
    }
}

fn cut_shape_at(text: &mut [u8], cut: usize) {
    if let Some((from, to)) = cut_secret(&text[..cut]) {
        star(text, from, to);
    }
}

/// What tells a secret from words that begin like one (`sk-learn`, `bearer token`): a digit or a
/// capital letter.
fn random(s: &[u8]) -> bool {
    s.iter()
        .any(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
}

/// The secret `head` ends in the middle of, if it ends in one: what of it to cover.
fn cut_secret(head: &[u8]) -> Option<(usize, usize)> {
    let end = head.len();
    // How far back a run of the bytes `of` takes reaches from the cut.
    let run = |of: fn(u8) -> bool| head.iter().rposition(|&b| !of(b)).map_or(0, |p| p + 1);
    // A token or a JWT, which start at a word boundary inside the run of their characters.
    for i in run(|b| key_char(b) || b == b'.')..end {
        if !may_start(head[i]) || !starts_word(head, i) {
            continue;
        }
        if head[i..].starts_with(b"eyJ") {
            let rest = &head[i + 3..];
            // The dots first: they end the look soon where a long run is many such beginnings.
            if !rest.is_empty()
                && rest.iter().filter(|&&b| b == b'.').nth(2).is_none()
                && rest.iter().all(|&b| key_char(b) || b == b'.')
            {
                return Some((i, end));
            }
        }
        // The first prefix that stands here, as `token_at` has them.
        if let Some(t) = TOKENS.iter().find(|t| head[i..].starts_with(t.prefix)) {
            let rest = &head[i + t.prefix.len()..];
            let least = match t.prefix {
                // `ASIA` is also a word's beginning: `ASIAN…`.
                b"AKIA" | b"ASIA" => 4,
                _ => 1,
            };
            if rest.len() >= least
                && rest.len() <= t.max
                && rest.iter().all(|&b| (t.body)(b))
                && (t.prefix != b"sk-" || random(rest))
            {
                return Some((i, end));
            }
        }
    }

    // `Bearer <token>`.
    let from = run(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b));
    if let Some(word) = from.checked_sub(7) {
        if head[word..from].eq_ignore_ascii_case(b"bearer ")
            && starts_word(head, word)
            && random(&head[from..])
        {
            return Some((from, end));
        }
    }

    // `scheme://user:password`, with no `@` yet, and `scheme://host:port` is none.
    // (`url_password_at` takes a user of 64 bytes and a password of 128.)
    let after =
        run(|b| !matches!(b, b'/' | b'"' | b'\\' | b' ' | b'\n')).max(end.saturating_sub(200));
    let rest = &head[after..];
    if head[..after].ends_with(b"://") && !rest.starts_with(b"[") {
        let colon = rest.iter().position(|&b| b == b':' || b == b'@')?;
        let password = &rest[colon + 1..];
        if rest[colon] == b':' && colon > 0 && !password.contains(&b'@') && !is_port(password) {
            return Some((after + colon + 1, end));
        }
    }
    None
}

/// Whether what follows `scheme://name:` reads as a port: digits, then nothing, a character that is
/// not ASCII (words can follow an address with no space between) or a mark that ends an address.
fn is_port(rest: &[u8]) -> bool {
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    match rest.get(digits) {
        None => true,
        Some(b) => (1..=5).contains(&digits) && (!b.is_ascii() || b"),;?#`'>]|".contains(b)),
    }
}

/// A string that is a base64 `data:` URI or a long unbroken run of base64 — a pasted image's bytes.
fn is_blob(s: &[u8]) -> bool {
    let base64 = |s: &[u8]| {
        s.iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    };
    if s.starts_with(b"data:") {
        // Words can begin so too: a config map's `data:` block, a server event's line.
        return s
            .iter()
            .take(128)
            .position(|&b| b == b',')
            .is_some_and(|at| s[..at].ends_with(b";base64") && base64(&s[at + 1..]));
    }
    s.len() > 2048 && base64(s)
}

/// Replace `bytes[from..to]` with `*`, leaving every escape whole: a backslash and the byte after
/// it, or a `\uXXXX` and its four hex digits (#s286: a control character inside a private key's span,
/// as an ANSI colour code in terminal output is, read `\u****` and the record stopped being JSON).
fn star(bytes: &mut [u8], from: usize, to: usize) {
    let mut k = from;
    while k < to {
        if bytes[k] == b'\\' {
            k += if unicode_escape_at(bytes, k) { 6 } else { 2 };
            continue;
        }
        // A non-ASCII byte is part of a multi-byte character: left whole, so UTF-8 stays UTF-8.
        if bytes[k] >= 0x80 {
            k += 1;
            continue;
        }
        bytes[k] = b'*';
        k += 1;
    }
}

/// A JSON `\uXXXX` escape starts at `k`: a backslash, a `u` and four hex digits.
fn unicode_escape_at(bytes: &[u8], k: usize) -> bool {
    bytes.get(k) == Some(&b'\\')
        && bytes.get(k + 1) == Some(&b'u')
        && bytes
            .get(k + 2..k + 6)
            .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
}

/// A word boundary before `i`: a token never starts inside another word (`risk-` is not `sk-`).
/// The masker reads a JSON string's RAW bytes, so the end of an escape is a boundary too: a key alone
/// on a line follows the `n` of `\n`, and a coloured one the `m` of `\u001b[32m`; both read as inside
/// a word and went out unmasked (#s288). The backslash is not counted: JSON a tool printed carries
/// its line breaks as `\\n`, and a key after one is as much a key. Dashes that themselves start a
/// word are a boundary as well: a diff's removed line (`\n-ghp_…`), a flag (`--`). The matchers ask
/// only where their prefix stands, and no prefix starts with a dash, so each walk back covers its own
/// run alone and the whole pass stays linear (it once recursed at every byte: a tool's 100,000-dash
/// rule cost 21 s, and a debug build's stack).
fn starts_word(bytes: &[u8], i: usize) -> bool {
    if boundary(bytes, i) {
        return true;
    }
    let mut at = i;
    while at > 0 && bytes[at - 1] == b'-' {
        at -= 1;
    }
    at < i && boundary(bytes, at)
}

/// The byte before `at` ends a word: none, a non-word byte, an escape, a terminal code.
fn boundary(bytes: &[u8], at: usize) -> bool {
    at == 0 || !WORD(bytes[at - 1]) || after_escape(bytes, at) || after_terminal_code(bytes, at)
}

/// An escape ends right before `i`: `\n`, `\t`, `\r`, `\b`, `\f`, or a whole `\uXXXX`.
fn after_escape(bytes: &[u8], i: usize) -> bool {
    (i >= 2 && bytes[i - 2] == b'\\' && b"ntrbf".contains(&bytes[i - 1]))
        || (i >= 6 && unicode_escape_at(bytes, i - 6))
}

/// A terminal control sequence ends right before `i`. Either a CSI — ESC `[`, its parameter and
/// intermediate bytes (space to `?`: digits, `;`, `:`, `?`), a final byte (`@` to `~`): a colour
/// (`m`), an erased line (`K`, a progress bar's `\r\u001b[K`), a cursor shown or hidden — or a short
/// escape: ESC, intermediate bytes (space to `/`), a final byte (`0` to `~`), as `ESC ( B` and
/// `ESC 7`. The ESC is any of its spellings (`esc_ends_at`).
fn after_terminal_code(bytes: &[u8], i: usize) -> bool {
    if i < 3 || bytes[i - 1] == b'\\' {
        return false;
    }
    let last = bytes[i - 1];
    if (0x40..=0x7e).contains(&last) {
        let mut k = i - 1;
        while k > 0 && (0x20..=0x3f).contains(&bytes[k - 1]) {
            k -= 1;
        }
        if k > 0 && bytes[k - 1] == b'[' && esc_ends_at(bytes, k - 1) {
            return true;
        }
    }
    if (0x30..=0x7e).contains(&last) && last != b'[' {
        let mut k = i - 1;
        while k > 0 && (0x20..=0x2f).contains(&bytes[k - 1]) {
            k -= 1;
        }
        return esc_ends_at(bytes, k);
    }
    false
}

/// An ESC ends right before `e`: the byte itself (plain text), JSON's `\u001b`, or one a script
/// printed as text (`\x1b`, `\033`, `\0033`, `\e`).
fn esc_ends_at(bytes: &[u8], e: usize) -> bool {
    (e >= 1 && bytes[e - 1] == 0x1b)
        || (e >= 6
            && unicode_escape_at(bytes, e - 6)
            && bytes[e - 4..e].eq_ignore_ascii_case(b"001b"))
        || (e >= 4
            && bytes[e - 4] == b'\\'
            && (bytes[e - 3..e].eq_ignore_ascii_case(b"x1b") || &bytes[e - 3..e] == b"033"))
        || (e >= 5 && bytes[e - 5] == b'\\' && &bytes[e - 4..e] == b"0033")
        || (e >= 2 && bytes[e - 2] == b'\\' && matches!(bytes[e - 1], b'e' | b'E'))
}

/// A token at `i`: where its body starts (after the prefix, which is no secret) and where it ends.
fn token_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    for t in TOKENS {
        if !bytes[i..].starts_with(t.prefix) || !starts_word(bytes, i) {
            continue;
        }
        let from = i + t.prefix.len();
        let mut end = from;
        while end < bytes.len() && (t.body)(bytes[end]) && end - from < t.max {
            end += 1;
        }
        let n = end - from;
        // A fixed-length shape that runs on is some other word.
        let runs_on = t.max != usize::MAX && end < bytes.len() && (t.body)(bytes[end]);
        if n >= t.min && !runs_on {
            return Some((from, end));
        }
    }
    None
}

/// `eyJ…`.`eyJ…`.`…`: a JSON web token, three base64url segments of some length.
fn jwt_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if !bytes[i..].starts_with(b"eyJ") || !starts_word(bytes, i) {
        return None;
    }
    let seg = |from: usize| {
        let mut e = from;
        while e < bytes.len() && key_char(bytes[e]) {
            e += 1;
        }
        e
    };
    let a = seg(i);
    if a - i < 10 || bytes.get(a) != Some(&b'.') {
        return None;
    }
    let b = seg(a + 1);
    if b - a - 1 < 10 || bytes.get(b) != Some(&b'.') {
        return None;
    }
    let c = seg(b + 1);
    (c - b > 10).then_some((i + 3, c))
}

/// `Bearer <token>`, any case: the token, not the word.
fn bearer_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    const WORD_B: &[u8] = b"bearer ";
    if i + WORD_B.len() > bytes.len()
        || !bytes[i..i + WORD_B.len()].eq_ignore_ascii_case(WORD_B)
        || !starts_word(bytes, i)
    {
        return None;
    }
    let from = i + WORD_B.len();
    let mut end = from;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || b"._~+/=-".contains(&bytes[end]))
    {
        end += 1;
    }
    (end - from >= 20).then_some((from, end))
}

/// `scheme://user:password@host`: the password.
fn url_password_at(bytes: &[u8], i: usize) -> Option<(usize, usize)> {
    if !bytes[i..].starts_with(b"://") {
        return None;
    }
    let user = i + 3;
    let mut colon = user;
    while colon < bytes.len() && colon - user <= 64 {
        match bytes[colon] {
            b':' => break,
            b'/' | b'@' | b'"' | b'\\' | b' ' | b'\n' => return None,
            _ => colon += 1,
        }
    }
    if colon == user || bytes.get(colon) != Some(&b':') {
        return None;
    }
    let from = colon + 1;
    let mut at = from;
    while at < bytes.len() && at - from <= 128 {
        match bytes[at] {
            b'@' => break,
            b'/' | b'"' | b'\\' | b' ' | b'\n' => return None,
            _ => at += 1,
        }
    }
    (at > from && bytes.get(at) == Some(&b'@')).then_some((from, at))
}

/// The body of every `-----BEGIN … PRIVATE KEY-----` block, its header and footer left so the
/// reader still sees that a key was there. Returns how many, and where one that was cut before its
/// footer stands, which the caller covers.
fn mask_private_keys(bytes: &mut [u8]) -> (usize, Option<(usize, usize)>) {
    const BEGIN: &[u8] = b"-----BEGIN ";
    const KEY: &[u8] = b"PRIVATE KEY-----";
    const END: &[u8] = b"-----END ";
    let find = |hay: &[u8], needle: &[u8], from: usize| {
        hay[from.min(hay.len())..]
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|p| p + from)
    };
    let (mut masked, mut open) = (0, None);
    let mut i = 0;
    while let Some(b) = find(bytes, BEGIN, i) {
        // The header is one short line: `PRIVATE KEY-----` closes it within 64 bytes, so it is looked
        // for there alone (looked for to the end, a flood of headers with one key far after them
        // scanned the rest of the text once per header: a megabyte took 24 s, #s288).
        let window = &bytes[b..bytes.len().min(b + 64 + KEY.len())];
        let Some(k) = find(window, KEY, 0).map(|p| p + b) else {
            i = b + BEGIN.len();
            continue;
        };
        if bytes[b..k].contains(&b'\n') {
            i = b + BEGIN.len();
            continue;
        }
        let body = k + KEY.len();
        let Some(e) = find(bytes, END, body) else {
            // A short string cut before the footer (#s1448), or a long one that ends in its cut
            // (#s1452): covered up to its last cut.
            if bytes.len() <= SHORT || bytes.ends_with(CUT) {
                let last = cuts(bytes).last().copied();
                open = last.filter(|&cut| cut > body).map(|cut| (body, cut));
            }
            break;
        };
        star(bytes, body, e);
        masked += 1;
        i = e + END.len();
    }
    (masked, open)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(s: &str) -> String {
        let mut b = s.as_bytes().to_vec();
        mask_text_bytes(&mut b);
        String::from_utf8(b).unwrap()
    }

    // Fakes, assembled so this source never holds a real-looking key whole — CI's gitleaks reads
    // every line of it.
    fn fake(prefix: &str, n: usize, c: char) -> String {
        format!("{prefix}{}", c.to_string().repeat(n))
    }

    /// A private-key block's header and footer for `kind`, built from parts for the same reason.
    fn pem_lines(kind: &str) -> (String, String) {
        let tail = ["PRIVATE", "KEY-----"].join(" ");
        (
            format!("-----BEGIN {kind} {tail}"),
            format!("-----END {kind} {tail}"),
        )
    }

    #[test]
    fn every_provider_shape_is_masked_to_its_own_length() {
        for key in [
            fake("sk-ant-api03-", 40, 'A'),
            fake("sk-proj-", 40, 'b'),
            fake("sk-", 40, 'c'),
            fake("github_pat_", 60, 'D'),
            fake("ghp_", 36, 'e'),
            fake("glpat-", 20, 'f'),
            fake("xoxb-", 30, '1'),
            fake("AKIA", 16, 'Z'),
            fake("AIza", 35, 'g'),
        ] {
            let line = format!("export TOKEN={key} # set");
            let out = masked(&line);
            assert_eq!(out.len(), line.len(), "{key}: same length");
            assert!(!out.contains(&key), "{key} is masked: {out}");
            assert!(
                out.starts_with("export TOKEN=*") && out.ends_with(" # set"),
                "only the key: {out}"
            );
        }
    }

    #[test]
    fn jwts_bearer_tokens_url_passwords_and_private_keys_are_masked() {
        let jwt = format!(
            "{}.{}.{}",
            fake("eyJ", 20, 'h'),
            fake("eyJ", 20, 'i'),
            fake("", 20, 'j')
        );
        assert!(!masked(&format!("token={jwt}")).contains("eyJhh"), "a JWT");
        let bearer = masked(&format!(
            "curl -H 'Authorization: Bearer {}'",
            fake("", 32, 'k')
        ));
        assert!(
            bearer.contains("Bearer ****") && !bearer.contains("kkkk"),
            "the token, not the word: {bearer}"
        );
        let url = masked(&format!(
            "git clone https://hong:{}@example.test/r.git",
            "s3cretpass"
        ));
        assert_eq!(
            url, "git clone https://hong:**********@example.test/r.git",
            "the password only"
        );
        let (begin, end) = pem_lines("OPENSSH");
        let pem = format!("{begin}\n{}\n{end}", fake("", 64, 'l'));
        let out = masked(&pem);
        assert!(
            out.starts_with(&begin) && out.ends_with(&end),
            "header and footer stay: {out}"
        );
        assert!(!out.contains("llll"), "the body is masked: {out}");
    }

    #[test]
    fn ordinary_words_and_short_shapes_are_left_alone() {
        for s in [
            "a risk-free task-force plan",
            "sk-short",
            "the Bearer of bad news",
            "AKIA is not enough",
            "https://example.test/path:with@nothing",
            "no keys here at all",
            "https://user@host.test/",
        ] {
            assert_eq!(masked(s), s, "{s}");
        }
        // A fixed-length shape that runs on is some other word.
        let long = fake("AKIA", 20, 'Q');
        assert_eq!(masked(&long), long);
    }

    #[test]
    fn json_stays_json_and_an_image_is_left_alone() {
        let key = fake("sk-ant-api03-", 40, 'A');
        let (begin, end) = pem_lines("RSA");
        let pem = format!("{begin}\\n{}\\n{end}", fake("", 48, 'm'));
        let image = format!("data:image/png;base64,{}", fake("AKIA", 16, 'Z'));
        let doc = format!(
            "{{\"text\":\"use {key} here\\n\",\"pem\":\"{pem}\",\"img\":\"{image}\",\"q\":\"say \\\"hi\\\"\"}}\n{{\"x\":\"https://u:pw@h.test\"}}\n"
        );
        let mut b = doc.clone().into_bytes();
        let n = mask_json_bytes(&mut b);
        let out = String::from_utf8(b).unwrap();
        assert_eq!(out.len(), doc.len(), "same length, so offsets hold");
        assert_eq!(n, 3, "the key, the private key and the password: {out}");
        for line in out.lines() {
            serde_json::from_str::<serde_json::Value>(line)
                .unwrap_or_else(|e| panic!("{e}: {line}"));
        }
        let v: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        assert!(!v["text"].as_str().unwrap().contains(&key));
        assert!(
            v["text"].as_str().unwrap().ends_with("here\n"),
            "the escape survived"
        );
        assert_eq!(
            v["img"].as_str().unwrap(),
            image,
            "an image's bytes are never touched"
        );
        assert_eq!(v["q"].as_str().unwrap(), "say \"hi\"");
    }

    /// #s286: a private key's span in terminal output carries colour codes, which JSON writes as
    /// `\u001b`; the mask leaves each escape whole, so the record is still JSON and the escape still
    /// the character it was, while every character of the key's body is starred.
    #[test]
    fn an_escape_inside_a_masked_span_stays_whole() {
        let (begin, end) = pem_lines("OPENSSH");
        let body = fake("", 40, 'n');
        let text = format!("\u{1b}[1m{begin}\n{body}\u{1b}[0m\n\u{7}{end}\u{1b}[0m");
        let doc = serde_json::json!({ "out": text }).to_string() + "\n";
        assert!(
            doc.contains("\\u001b"),
            "serde writes the colour code as an escape: {doc}"
        );
        let mut b = doc.clone().into_bytes();
        assert_eq!(mask_json_bytes(&mut b), 1, "the key's body");
        let out = String::from_utf8(b).unwrap();
        assert_eq!(out.len(), doc.len(), "same length, so offsets hold");
        let v: serde_json::Value =
            serde_json::from_str(out.trim_end()).unwrap_or_else(|e| panic!("{e}: {out}"));
        let got = v["out"].as_str().unwrap();
        assert!(!got.contains("nnnn"), "the body is masked: {got}");
        assert!(got.contains(&begin) && got.contains(&end), "{got}");
        assert_eq!(
            got.matches('\u{1b}').count(),
            3,
            "every colour code survives as itself: {got:?}"
        );
        assert!(got.contains('\u{7}'), "and the bell: {got:?}");
        // A backslash that starts no `\u` escape is still skipped with the byte after it alone.
        let mut b = br#"{"t":"\uZZ ok"}"#.to_vec();
        star(&mut b, 6, 10);
        assert_eq!(&b, br#"{"t":"\u** ok"}"#);
    }

    /// #s288: a key after an escape (a line break, a tab) or a colour code starts a word. The
    /// masker reads raw JSON bytes, where such a key follows a letter, and every one of these went
    /// out whole.
    #[test]
    fn a_key_after_an_escape_or_a_colour_code_is_masked() {
        let key = fake("sk-ant-api03-", 40, 'A');
        let ghp = fake("ghp_", 36, 'e');
        let jwt = format!(
            "{}.{}.{}",
            fake("eyJ", 20, 'h'),
            fake("eyJ", 20, 'i'),
            fake("", 20, 'j')
        );
        let bearer = format!("Bearer {}", fake("", 32, 'k'));
        let texts = [
            format!("export it:\n{key}\n"),
            format!("a\t{key}"),
            format!("a\r\n{jwt}"),
            format!("headers:\n{bearer}"),
            format!("\u{1b}[32m{ghp}\u{1b}[0m"),
            format!("\u{1b}[1;31m{key}"),
            // A progress bar redraws its line: CR, erase the line, then the text.
            format!("50%\r\u{1b}[K{ghp}"),
            format!("x\u{1b}[2K{key}"),
            format!("x\u{1b}[?25h{ghp}"),
            format!("x\u{1b}[38:5:214m{ghp}"),
            // A diff's removed line, and a colour code a script printed as text.
            format!("@@ -1 +1 @@\n-{ghp}\n+REDACTED"),
            format!("echo '\\x1b[32m{ghp}'"),
            format!("echo -e '\\033[32m{ghp}'"),
            format!("echo -e '\\0033[32m{ghp}'"),
            format!("(---{key}"),
            format!("printf '\\e[1m{key}'"),
            format!("x\u{1b}(B{ghp}"),
            format!("x\u{1b}7{ghp}"),
            // JSON a tool printed: its own escapes arrive as literal `\n` and `\u001b` text.
            format!("{{\"k\":\"line\\n{key}\"}}"),
            format!("{{\"k\":\"\\u001b[33m{ghp}\"}}"),
        ];
        for text in texts {
            let doc = serde_json::json!({ "out": text }).to_string();
            let mut b = doc.clone().into_bytes();
            assert!(mask_json_bytes(&mut b) >= 1, "nothing masked in {doc}");
            let out = String::from_utf8(b).unwrap();
            assert_eq!(out.len(), doc.len(), "same length: {out}");
            let v: serde_json::Value =
                serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
            let got = v["out"].as_str().unwrap();
            for secret in ["AAAA", "eeee", "hhhh", "kkkk"] {
                assert!(!got.contains(secret), "{secret} left in {got:?}");
            }
        }
        // Plain text with the colour code's own ESC byte.
        assert!(!masked(&format!("\u{1b}[32m{ghp}")).contains("eeee"));
        // Still a word, with bodies long enough to be keys: a prefix inside a longer word after an
        // escape, a `u` and four hex digits that are no escape, a word ending in a dash.
        for s in [
            "\\nrisk-assessment-for-the-quarter-review".to_string(),
            format!("a\\nx{} end", fake("AKIA", 16, 'B')),
            "menu1234sk-abcdefghijklmnopqrstuvwxyz".to_string(),
            "pre-sk-abcdefghijklmnopqrstuvwxyz0123".to_string(),
        ] {
            assert_eq!(masked(&s), s, "{s}");
        }
    }

    /// A long run of dashes (a tool's horizontal rule) costs a linear pass: the word-start test walks
    /// back over dashes only where a prefix stands, each walk over its own run. It used to recurse once per dash
    /// at every byte: 100,000 dashes took 21 s, and overflowed a debug build's stack.
    #[test]
    fn a_long_rule_of_dashes_masks_in_linear_time() {
        let rule = "-".repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(masked(&rule), rule);
        // A flood of private-key headers with one key far after them.
        let (begin, end) = pem_lines("RSA");
        let flood = format!(
            "{}{begin}\n{}\n{end}",
            "-----BEGIN x\n".repeat(80_000),
            fake("", 48, 'p')
        );
        assert!(!masked(&flood).contains("pppp"), "the key after the flood");
        let doc =
            serde_json::json!({ "out": format!("{rule}\n{}", fake("ghp_", 36, 'e')) }).to_string();
        let mut b = doc.into_bytes();
        assert_eq!(mask_json_bytes(&mut b), 1);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    /// #s1451: a key joined to a file's name by `-` or `_` is covered, and a name whose words only
    /// begin like one stays whole, in what is masked after it too.
    #[test]
    fn a_names_words_are_no_key() {
        let named = |masker: &mut Masker, name: &str| {
            let mut covered = name.to_string();
            masker.name(&mut covered);
            covered
        };
        // Put together here: a scan of the source takes it for a token.
        let runbook = ["slack-xo", "xb-rotation-runbook.md"].concat();
        for name in [
            "plot-sk-learn-confusion-matrix.png",
            "my_sk-learn-classification-tutorial.ipynb",
            "node_modules-sk-spinner-circle-loader.css",
            &runbook,
        ] {
            let mut masker = Masker::default();
            assert_eq!(named(&mut masker, name), name);
            let mut later = name.to_string();
            masker.short(&mut later);
            assert_eq!(later, name, "nothing was noted");
        }
        // A digit, or a capital letter, and it is a key.
        for body in ["a1".repeat(12), "Qa".repeat(12)] {
            let key = fake(&["sk", "-"].concat(), 1, 'q') + &body;
            for before in ["notes-", "key_"] {
                assert_eq!(
                    named(&mut Masker::default(), &format!("{before}{key}.txt")),
                    format!("{before}{}.txt", "*".repeat(key.len()))
                );
            }
        }
    }

    /// #s1459: the two other looks after `-` and `_` in a name. A JSON web token is covered whole;
    /// a bearer's token is covered and the word stays, to the end of the run the token's characters
    /// make, a file's ending with them; and words after `bearer` are a name's words.
    #[test]
    fn a_names_web_token_and_bearer_token_are_covered() {
        let named = |name: &str| {
            let mut covered = name.to_string();
            Masker::default().name(&mut covered);
            covered
        };
        let jwt = format!("eyJ{}.eyJ{}.{}", of("h7", 21), of("h7", 21), of("h7", 24));
        let token = of("h7", 32);
        let stars = |n: usize| "*".repeat(n);
        for (name, covered) in [
            (
                format!("notes-{jwt}.txt"),
                format!("notes-{}.txt", stars(jwt.len())),
            ),
            (format!("key_{jwt}"), format!("key_{}", stars(jwt.len()))),
            (
                format!("log_Bearer {token} copy.txt"),
                format!("log_Bearer {} copy.txt", stars(32)),
            ),
            (
                format!("log-bearer {token}.txt"),
                format!("log-bearer {}", stars(36)),
            ),
            (
                "my_bearer of-the-morning-tides-and-more.txt".into(),
                "my_bearer of-the-morning-tides-and-more.txt".into(),
            ),
        ] {
            assert_eq!(mask_text_bytes(&mut name.clone().into_bytes()), 0, "{name}");
            assert_eq!(named(&name), covered);
        }
    }

    #[test]
    fn the_policy_is_off_unless_asked() {
        assert_eq!(MaskPolicy::parse(""), MaskPolicy::Off);
        assert_eq!(
            MaskPolicy::parse(r#"{"mode":"remote"}"#),
            MaskPolicy::Remote
        );
        assert_eq!(
            MaskPolicy::parse(r#"{"mode":"always"}"#),
            MaskPolicy::Always
        );
        assert!(!MaskPolicy::Remote.masks(true) && MaskPolicy::Remote.masks(false));
        assert!(MaskPolicy::Always.masks(true) && !MaskPolicy::Off.masks(false));
    }

    /// `fill` over and over, `n` characters of it.
    fn of(fill: &str, n: usize) -> String {
        fill.repeat(n / fill.len() + 1)[..n].to_string()
    }

    /// Made-up secrets of every shape the masking knows, filled from `fill`, assembled at run time.
    fn every_shape(fill: &str) -> Vec<(&'static str, String)> {
        let (begin, end) = pem_lines("RSA");
        vec![
            (
                "sk-ant",
                format!("{}{}", ["sk", "ant", "api03-"].join("-"), of(fill, 40)),
            ),
            ("sk", format!("{}{}", ["sk", ""].join("-"), of(fill, 40))),
            ("ghp", format!("ghp_{}", of(fill, 36))),
            ("github pat", format!("github_pat_{}", of(fill, 60))),
            ("glpat", format!("glpat-{}", of(fill, 20))),
            ("xoxb", format!("xoxb-{}", of(fill, 30))),
            ("AKIA", format!("AKIA{}", of(&fill.to_uppercase(), 16))),
            ("AIza", format!("AIza{}", of(fill, 35))),
            (
                "jwt",
                format!("eyJ{}.eyJ{}.{}", of(fill, 21), of(fill, 21), of(fill, 24)),
            ),
            ("bearer", format!("Bearer {}", of(fill, 32))),
            (
                "url",
                format!("https://hong:{}@tern.example/r.git", of(fill, 15)),
            ),
            ("private key", format!("{begin} {} {end}", of(fill, 66))),
        ]
    }

    fn shows(text: &str, fill: &str) -> bool {
        let twice = fill.repeat(8);
        let upper = twice.to_uppercase();
        (0..fill.len()).any(|i| text.contains(&twice[i..i + 4]) || text.contains(&upper[i..i + 4]))
    }

    fn masked_json(v: &serde_json::Value) -> String {
        let mut bytes = serde_json::to_vec(v).unwrap();
        let len = bytes.len();
        mask_json_bytes(&mut bytes);
        assert_eq!(bytes.len(), len, "the same length");
        let text = String::from_utf8(bytes).expect("still UTF-8");
        serde_json::from_str::<serde_json::Value>(&text)
            .unwrap_or_else(|e| panic!("still JSON ({e}): {text}"));
        text
    }

    /// #s1448: a session's title in the list is cut, and its whole text is not in the reply. A
    /// shape that runs into the `…` counts though it is shorter than its least length, wherever
    /// the cut falls, at the string's end or with words after it (` · Claude Code`).
    #[test]
    fn a_cut_string_alone_is_covered_up_to_its_cut() {
        let fill = "Zq7";
        let mut leaks = Vec::new();
        for (name, secret) in every_shape(fill) {
            let whole = format!("see {secret} there");
            for max in 4..whole.len() - 6 {
                let cut = super::super::label_of(&whole, max);
                for title in [cut.clone(), format!("{cut} · Claude Code")] {
                    let out = masked_json(&serde_json::json!({ "title": title }));
                    if shows(&out, fill) {
                        leaks.push(format!("{name} cut at {max}: {out}"));
                    }
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "{} leaks, first: {}",
            leaks.len(),
            leaks[0]
        );
    }

    /// #s1452: so is a long one that ends in its cut, as a task's description does at 8,191
    /// characters: a secret that ran into the cut kept its first part. What only reads like one
    /// stays, and so does a long text whose `…` is not its end.
    #[test]
    fn a_long_text_is_covered_up_to_the_cut_it_ends_in() {
        let fill = "Zq7";
        let mut leaks = Vec::new();
        for (name, secret) in every_shape(fill) {
            for around in ["the tern flies ", "海鸥 \"q\"\n"] {
                for left in 1..secret.len() {
                    let lead: String = around.chars().cycle().take(8190 - left).collect();
                    let text = format!("{lead} {}…", &secret[..left]);
                    let out = masked_json(&serde_json::json!({ "description": text }));
                    if shows(&out, fill) {
                        leaks.push(format!("{name}, {left} of it: {}", &secret[..left]));
                    }
                }
            }
        }
        assert!(
            leaks.is_empty(),
            "{} leaks, first: {}",
            leaks.len(),
            leaks[0]
        );
        let lead = "the tern flies by night ".repeat(400);
        for end in [
            "read the docs of sk-learn…",
            "send the bearer token…",
            "open http://localhost:3000…",
            "keys start with ghp_…",
            "ghp_Zq7Z… is how it starts",
        ] {
            let v = serde_json::json!({ "description": format!("{lead}{end}") });
            assert_eq!(masked_json(&v), v.to_string(), "{end}");
        }
    }

    /// A private key's header with no footer covers a long cut text to its end; a token behind the
    /// header is still noted, so its bare copy in a short string is covered too.
    #[test]
    fn a_token_behind_a_cut_private_key_is_covered_in_its_copies() {
        let fill = "Zq7";
        let token = fill.repeat(14);
        let header = ["-----BEGIN RSA PRIVATE", "KEY-----"].join(" ");
        let lead = "the tern flies by night ".repeat(60);
        let text =
            format!("{lead}{header} is how one starts. Authorization: Bearer {token} {lead}…");
        let v = serde_json::json!({ "subject": format!("use {token} here"), "description": text });
        let out = masked_json(&v);
        assert!(!shows(&out, fill), "{}", &out[out.len() - 80..]);
    }

    /// The look before a long text's cut costs one pass, whatever stands there.
    #[test]
    fn a_long_cut_text_masks_in_linear_time() {
        let started = std::time::Instant::now();
        for run in ["eyJ.", "ghp_.", "sk-.", "Bearer ", "-", "https://a:"] {
            let v = serde_json::json!({ "out": format!("{}…", run.repeat(100_000)) });
            masked_json(&v);
        }
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
    }

    /// #s1448: what a masked reply already covered is covered in its short copies too, edge or
    /// not, at every width a copy is cut to: a tool result's target (70), a command's preview
    /// (90), a list's snippet (160) and a member's title (60), beside their whole text.
    #[test]
    fn a_copy_of_a_covered_secret_is_covered_edge_or_not() {
        let fill = "zqv";
        let mut leaks = Vec::new();
        for (name, secret) in every_shape(fill) {
            let src = format!("please use `{secret}` for this");
            let glued = format!("please use{secret} for this");
            let mut copies = vec![glued.clone()];
            for width in [46, 60, 70, 80, 90, 160] {
                for lead in 0..=width {
                    let text = format!("{}{glued}", "w".repeat(lead));
                    copies.push(super::super::label_of(&text, width));
                }
            }
            let out = masked_json(&serde_json::json!({ "src": src, "copies": copies }));
            // The private key's copies hold its header and no footer only when cut.
            if shows(&out, fill) {
                let at = out.find("copies").unwrap_or(0);
                leaks.push(format!(
                    "{name}: {}",
                    out[at..].chars().take(200).collect::<String>()
                ));
            }
        }
        assert!(
            leaks.is_empty(),
            "{} leaks:\n{}",
            leaks.len(),
            leaks.join("\n")
        );
    }

    /// Words can begin with `data:` and are no image: a config map's block, a server event's line.
    #[test]
    fn a_text_that_begins_with_data_is_masked_like_any_other() {
        let fill = "zqv";
        for (name, secret) in every_shape(fill) {
            for lead in ["data:\n  API_KEY: ", "data: ", "data:,", "data:x;base64, "] {
                let text = format!("{lead}{secret} and so on, for as long as it takes");
                for max in 1..text.chars().count() {
                    let out = masked_json(&serde_json::json!({
                        "src": text,
                        "label": super::super::label_of(&text, max),
                    }));
                    assert!(!shows(&out, fill), "{name} after {lead:?} at {max}: {out}");
                }
            }
        }
        // An image's bytes stay, though they read like a key.
        let image = format!("data:image/png;base64,/{}", fake("AKIA", 16, 'Z'));
        let v = serde_json::json!({ "src": image, "label": image });
        assert_eq!(masked_json(&v), v.to_string());
    }

    /// A URL's password is an ordinary word (`postgres`): it is covered in its place alone.
    #[test]
    fn a_password_that_is_a_word_stays_a_word_elsewhere() {
        let v = serde_json::json!({
            "src": "postgres://tern:petrelnest@db/skua",
            "label": "is petrelnest up?",
            "cut": "postgres://tern:petrel…",
        });
        let out = masked_json(&v);
        assert!(out.contains("is petrelnest up?"), "{out}");
        assert!(!out.contains("tern:p"), "{out}");
    }

    /// #s1452: a password that only begins with digits is no port, and neither are more than five
    /// of them with a mark behind.
    #[test]
    fn a_cut_password_that_begins_with_digits_is_covered() {
        for left in ["2024Zq7Zq7", "20Zq7", "2024", "123456,", "123456`"] {
            let text = format!("postgres://tern:{left}…");
            let out = masked_json(&serde_json::json!({ "label": text }));
            let kept = left == "2024"; // reads as a port: digits alone
            assert_eq!(out.contains(left), kept, "{out}");
        }
        for port in ["2727`", "2727` ", "80,", "65535)"] {
            let v = serde_json::json!({ "label": format!("see `http://127.0.0.1:{port}…") });
            assert_eq!(masked_json(&v), v.to_string(), "{port}");
        }
    }

    /// What reads like the start of a secret and is ordinary words stays as written.
    #[test]
    fn ordinary_words_stay_in_a_cut_string() {
        for text in [
            "read the docs of sk-learn…",
            "sk-learn… · Claude Code",
            "send the bearer token…",
            "a risk-assessment…",
            "the ASIAN…",
            "open http://localhost:3000…",
            "打开 http://localhost:3000，再看…",
            "see `http://127.0.0.1:2727`, then…",
            "(http://localhost:3000)…",
            "see https://tern.example/a/long/path…",
            "clone git@tern.example:skua/petrel…",
            "keys start with ghp_…",
            "keys start with sk-ant-…",
            "a label with no secret at all…",
            "the eyJ…",
        ] {
            let v = serde_json::json!({ "label": text, "src": text });
            assert_eq!(masked_json(&v), v.to_string(), "{text}");
        }
    }

    /// A cut beside quotes, backslashes, emoji, CJK and control characters: the body stays JSON
    /// of the same length, and no piece of the secret is left.
    #[test]
    fn a_masked_body_with_cut_strings_stays_json_of_its_length() {
        let fill = "Zq7";
        for (name, secret) in every_shape(fill) {
            for around in ["\"q\"", "a\\b\\", "🙂🙂", "海鸥海鸥", "\u{1b}[32m\n\t"] {
                let text = format!("{around} {secret} {around} {around}");
                let glued = format!("{around} k{secret}{around}");
                for max in 1..text.chars().count() {
                    let out = masked_json(&serde_json::json!({
                        "src": format!("{around} {secret} {around}"),
                        "label": super::super::label_of(&text, max),
                        "glued": super::super::label_of(&glued, max),
                    }));
                    assert!(
                        !shows(&out, fill),
                        "{name} beside {around:?} at {max}: {out}"
                    );
                }
            }
        }
    }

    /// The longest secret is found where each is a prefix of the next, and 2,000 of them do not
    /// make every position of every short string climb 2,000 steps.
    #[test]
    fn secrets_that_are_prefixes_of_each_other_stay_linear() {
        let token = |n: usize| format!("Bearer {}", "a".repeat(n));
        let mut body = Vec::new();
        for n in 20..2020 {
            body.extend(
                serde_json::json!({ "x": token(n) })
                    .to_string()
                    .into_bytes(),
            );
            body.push(b'\n');
        }
        let short = format!("{}b", "a".repeat(8)).repeat(100);
        for _ in 0..6_000 {
            body.extend(serde_json::json!({ "x": short }).to_string().into_bytes());
            body.push(b'\n');
        }
        // And one that holds the 30th of them whole, then goes its own way.
        let held = format!("x{}b", "a".repeat(49));
        body.extend(serde_json::json!({ "x": held }).to_string().into_bytes());
        assert!(body.len() >= 7_000_000, "{}", body.len());
        let started = std::time::Instant::now();
        mask_json_bytes(&mut body);
        let took = started.elapsed();
        eprintln!(
            "masked {} bytes, 2000 nested secrets, in {took:?}",
            body.len()
        );
        let want = format!("x{}b\"}}", "*".repeat(49));
        assert!(
            body.ends_with(want.as_bytes()),
            "the longest that stands there"
        );
        let most = if cfg!(debug_assertions) { 30 } else { 2 };
        assert!(took.as_secs() < most, "{took:?}");
    }

    /// The pass over the short strings is linear: 8 MB of records holding 20,000 different keys,
    /// which agree in their first 24 bytes, each with a label that glues a piece of it. (#s288 was
    /// a megabyte in 24 s.)
    #[test]
    fn masking_many_secrets_and_their_labels_stays_linear() {
        let prefix = ["sk", "ant", "api03-"].join("-");
        let mut body = Vec::new();
        for i in 0..20_000u32 {
            let key = format!("{prefix}{}{i:08}{}", "k".repeat(11), "Zq7".repeat(8));
            let line = serde_json::json!({
                "src": format!("{} use `{key}` now", "the tern flies by night ".repeat(13)),
                "label": super::super::label_of(&format!("key{key} please"), 46),
            });
            body.extend(line.to_string().into_bytes());
            body.push(b'\n');
        }
        assert!(body.len() >= 8_000_000, "{}", body.len());
        let started = std::time::Instant::now();
        mask_json_bytes(&mut body);
        let took = started.elapsed();
        eprintln!(
            "masked {} bytes, 20000 keys and labels, in {took:?}",
            body.len()
        );
        let text = String::from_utf8(body).unwrap();
        assert!(!text.contains("kkkk"), "every label is covered");
        let most = if cfg!(debug_assertions) { 30 } else { 2 };
        assert!(took.as_secs() < most, "{took:?}");
    }
}
