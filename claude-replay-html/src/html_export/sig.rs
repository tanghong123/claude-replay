//! **Capability signatures for the local-file routes** — `/file` and `/__reveal` act only on
//! paths this server itself OFFERED, not on any path a caller can name.
//!
//! Containment already asks "does a session shown here explain that path". That is a real
//! check, but it answers at the granularity of a REPOSITORY: everything inside a project the
//! monitor has indexed passes, `.git/config` and `.env` included, and one load of the session
//! list registers every project the user has ever run an agent in. So a token holder could
//! name a file the page never showed and read it.
//!
//! The signature closes that. Every path the renderer puts in a record is stamped with a MAC,
//! and the routes refuse a path whose MAC does not check out. What is reachable becomes
//! exactly what was rendered, which is the property the containment rule was standing in for.
//!
//! **The key is persisted, and it has to be.** The JSON record stream is CACHED (see
//! `render_flavor`), so a signature minted today is replayed tomorrow; a per-process key would
//! invalidate every cached page on restart. It lives beside the pairing token in the monitor's
//! state dir at 0600 — the same "same-user guarantee is the file permissions" argument, and
//! the same directory, so an installation has one key across `agent-replay --html`
//! and `agent-monitor`. A key fingerprint is folded into `render_flavor`,
//! so replacing the key re-renders rather than silently breaking every link.
//!
//! It is NOT a replacement for the other gates: `/file` still requires the pairing token and a
//! same-origin request. Since #s7 a `File` stamp IS the authorization to read — the transcript
//! mentioned the path and the render policy allowed it — under a CEILING the route re-asks at
//! serve time ([`ceiling`]): the allowlist, or, with no allowlist, containment as before.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
// Both uses sit behind the switch below: under test (this crate's, or a dependent's with
// `hermetic-tests`, #s321) the key and the policy are fixed.
#[cfg(not(any(test, feature = "hermetic-tests")))]
use std::sync::OnceLock;

/// HMAC-SHA256 (RFC 2104) — written out rather than pulled in, because `sha2` is already in
/// this workspace's tree and `hmac` is not, and the construction is fifteen lines of
/// specification. The nesting is what matters: a bare `H(key ‖ msg)` is length-extendable, so
/// an attacker holding one signature could mint one for a LONGER path.
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new()
        .chain_update(ipad)
        .chain_update(msg)
        .finalize();
    Sha256::new()
        .chain_update(opad)
        .chain_update(inner)
        .finalize()
        .into()
}

/// Where the monitor keeps its 0600 secrets. Compiled OUT of the test build (#153): with the
/// key and the policy both fixed under `cfg(test)`, nothing in this crate's tests can reach
/// the developer's real state directory, and the compiler is what says so. A dependent's tests
/// link this crate WITHOUT `cfg(test)`, so they get the same fixed values through the
/// `hermetic-tests` feature (#s321): claude-monitor's tests resolve this directory from a
/// process-wide variable each test redirects in turn, and the first stamp of a run minted a key
/// file into whichever test's scratch held it, racing that test's cleanup, or read the
/// developer's own key when none did.
///
/// Resolved by the same rule
/// `claude_monitor::index::state_dir` uses — deliberately duplicated rather than depended on,
/// since this crate sits BELOW the monitor and must not reach up. If the two ever disagreed
/// the signature would simply fail to verify, which fails closed.
#[cfg(not(any(test, feature = "hermetic-tests")))]
pub(crate) fn state_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("AGENT_MONITOR_STATE")
        .or_else(|| std::env::var_os("CLAUDE_MONITOR_STATE"))
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return p;
    }
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state")))
        .unwrap_or_else(|| PathBuf::from(".").join(".local").join("state"));
    // Both names, older first: the monitor renamed its directory and kept reading the old one,
    // so whichever exists is the installation's real state dir.
    for name in ["claude-monitor", "agent-monitor"] {
        let p = base.join(name);
        if p.is_dir() {
            return p;
        }
    }
    base.join("agent-monitor")
}

/// The signing key, minted once and persisted at 0600. `None` when it can neither be read nor
/// written, which makes every path unsigned and therefore unclickable — a degraded page, not
/// an open one.
fn key() -> Option<&'static [u8; 32]> {
    // Tests get a FIXED key and never touch the disk. A unit test that minted the real key
    // would write into the developer's own state directory, and one that read it would make
    // the suite depend on whether this machine has ever run the monitor.
    #[cfg(any(test, feature = "hermetic-tests"))]
    {
        static TEST_KEY: [u8; 32] = [7u8; 32];
        Some(&TEST_KEY)
    }
    #[cfg(not(any(test, feature = "hermetic-tests")))]
    {
        static KEY: OnceLock<Option<[u8; 32]>> = OnceLock::new();
        KEY.get_or_init(|| {
            let path = state_dir().join("file-sig-key");
            if let Ok(hex) = std::fs::read_to_string(&path) {
                if let Some(k) = from_hex(hex.trim()) {
                    return Some(k);
                }
            }
            let mut buf = [0u8; 32];
            {
                use std::io::Read;
                std::fs::File::open("/dev/urandom")
                    .ok()?
                    .read_exact(&mut buf)
                    .ok()?;
            }
            // Mode set AT OPEN, never write-then-chmod: a world-readable window is exactly the
            // hole the permission is there to close (`ensure_token` makes the same argument).
            std::fs::create_dir_all(path.parent()?).ok()?;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            use std::io::Write;
            opts.open(&path)
                .ok()?
                .write_all(to_hex(&buf).as_bytes())
                .ok()?;
            Some(buf)
        })
        .as_ref()
    }
}

/// Which offered paths a page may RENDER — the bytes-into-the-browser capability. Three
/// settings, and they are a filter on what gets a `Cap::File` stamp rather than a new access
/// axis: since every route acts only on stamped paths, not stamping IS the restriction.
///
/// Revealing in the file manager is deliberately NOT governed here. It hands over no bytes and
/// is the only thing a path click can do on the pages that render nothing inline
/// (`agent-replay --html`, the v1 monitor), so restricting it would cost a real affordance to
/// buy nothing.
///
/// Machine-wide rather than per-binary, and that is the point: the capability is governed by
/// the policy, not by which page you happened to open. A restriction that applied only to the
/// v2 front-end would be undone by opening the same session in v1.
#[derive(Clone, PartialEq)]
// A dependent's test build (`hermetic-tests`) reads no policy file, so only the default is built.
#[cfg_attr(feature = "hermetic-tests", allow(dead_code))]
pub(crate) enum Policy {
    /// No page renders a local file. Paths still reveal.
    Never,
    /// Every offered path may render — what shipped before this setting existed.
    Offered,
    /// Only offered paths under one of these directories, canonicalized, or in a git worktree of
    /// a repository under one of them, wherever it sits (#s1132).
    Allow(Vec<PathBuf>),
}

/// `render-policy.json` in the state dir, beside the key:
///
/// ```json
/// { "mode": "allowlist", "dirs": ["~/personal", "~/code"] }
/// ```
///
/// `mode` is `never`, `offered` (the default when the file is absent or unreadable), or
/// `allowlist`. `~` is expanded; a directory that does not resolve is dropped, and an
/// allowlist that ends up empty renders nothing — an allowlist naming only paths that do not
/// exist is a mistake, and the safe reading of a mistake is "no".
///
/// It lives in the STATE dir on purpose. Losing a widening config fails safe; losing a
/// NARROWING one silently widens, and the cache is a directory designed to be wiped.
pub(crate) fn policy() -> &'static Policy {
    // Tests get the DEFAULT and never read the disk — the same argument `key()` makes one
    // function up (#153). Reading the real file made every rendering assertion depend on
    // whether this developer had narrowed their own policy: the suite would agree with CI
    // only by coincidence, and a genuine allowlist regression would show up as "passes on
    // CI, fails on my machine" rather than as a failing test.
    #[cfg(any(test, feature = "hermetic-tests"))]
    {
        static TEST_POLICY: Policy = Policy::Offered;
        &TEST_POLICY
    }
    #[cfg(not(any(test, feature = "hermetic-tests")))]
    {
        static POLICY: OnceLock<Policy> = OnceLock::new();
        POLICY.get_or_init(|| {
            let Ok(raw) = std::fs::read_to_string(state_dir().join("render-policy.json")) else {
                return Policy::Offered;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
                return Policy::Offered;
            };
            match v.get("mode").and_then(|m| m.as_str()) {
                Some("never") => Policy::Never,
                Some("allowlist") => Policy::Allow(
                    v.get("dirs")
                        .and_then(|d| d.as_array())
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str())
                                .map(expand_tilde)
                                .filter_map(|p| p.canonicalize().ok())
                                .collect()
                        })
                        .unwrap_or_default(),
                ),
                _ => Policy::Offered,
            }
        })
    }
}

#[cfg(not(any(test, feature = "hermetic-tests")))]
fn expand_tilde(s: &str) -> PathBuf {
    match s.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|| PathBuf::from(s)),
        None => PathBuf::from(s),
    }
}

/// Whether this offered path may be RENDERED. Canonicalized before the prefix test, so a
/// symlink out of an allowed directory is outside it — the same rule containment applies, for
/// the same reason.
pub(crate) fn may_render(path: &str) -> bool {
    decide(policy(), path)
}

/// Whether a file the transcript HANDED to the reader may be served (#374) — a `Cap::Handed`
/// stamp. Every setting but `never`: an allowlist narrows what a page may render of the paths a
/// transcript mentions, and a file sent to the reader, or attached by them, was never a mention.
/// `never` means no page reads a local file at all, and that holds for these too.
pub(crate) fn may_hand() -> bool {
    hands(policy())
}

fn hands(policy: &Policy) -> bool {
    !matches!(policy, Policy::Never)
}

/// Where `path` lives on disk for the ceiling's question: the path itself resolved, or — for one
/// that is not there (#s24: a file in a worktree removed before the page was rendered) — its
/// nearest existing ancestor resolved, with the rest joined on. A path that is gone is still
/// offered under the allowlist, so a tap reaches `/file`, which re-asks existence and the ceiling
/// when it serves and says the file is gone (naming a removed worktree). Without this the page
/// offered no file stamp, and a phone could only copy the path.
fn resolved(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = path.canonicalize() {
        return Some(real);
    }
    if !path.is_absolute() {
        return None;
    }
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        let name = at.file_name()?;
        if name == ".." {
            return None;
        }
        rest.push(name.to_owned());
        at = at.parent()?;
        if let Ok(real) = at.canonicalize() {
            return Some(rest.iter().rev().fold(real, |p, n| p.join(n)));
        }
    }
}

/// The decision itself, taken apart from where the policy comes from so a test can put every
/// setting through the real function instead of restating it.
fn decide(policy: &Policy, path: &str) -> bool {
    match policy {
        Policy::Never => false,
        Policy::Offered => true,
        Policy::Allow(dirs) => {
            let Some(real) = resolved(Path::new(path)) else {
                return false;
            };
            listed(dirs, &real)
        }
    }
}

/// Whether a real (canonical) path is under the allowlist: inside one of its directories, or
/// inside a git worktree of a repository that is, wherever the worktree sits (#s1132, Hong's
/// choice on #s1134). An agent that keeps its worktrees outside the list
/// (`~/.cache/de-aries/wt/<task>`, each a checkout of `~/code/aries-build`) writes documents in
/// them, and the same repository's files showed from one folder and not from the other.
fn listed(dirs: &[PathBuf], real: &Path) -> bool {
    dirs.iter().any(|d| real.starts_with(d))
        || home().is_some_and(|h| in_listed_worktree(dirs, real, &h))
}

/// The home folder, resolved, for [`in_listed_worktree`]'s guard. Read once, as the policy is:
/// every offered path outside the list asks it. With no home folder known (`$HOME` unset, or
/// naming no folder) the worktree rule lets nothing in (#s1143): it cannot tell whether a
/// worktree holds the keys and logins kept there. Kept so until the monitor restarts, which
/// errs the same way.
fn home() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(h) = TEST_HOME.with(|t| t.borrow().clone()) {
        return home_from(Some(h));
    }
    // Named in full: the import above is for the key and the policy alone, and a test build
    // (this crate's, or a dependent's with `hermetic-tests`) leaves it out.
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| home_from(std::env::var_os("HOME")))
        .clone()
}

/// The home folder a value of `$HOME` names, resolved: a home reached by a link is compared as
/// the folder the link reaches, so the guard cannot be stepped around by a link. `None` when it
/// is unset or names no folder. (A trailing `/` needs no resolving: `Path::starts_with` compares
/// whole components, so `/u/me/` is `/u/me` to it either way.) The process's own read goes
/// through it, so a case can hold that read to resolving with a linked value (#s1148): the build
/// box's `$HOME` is already canonical, and no case may set the process's.
fn home_from(var: Option<std::ffi::OsString>) -> Option<PathBuf> {
    PathBuf::from(var?).canonicalize().ok()
}

// A case's own home folder for `home`, so a case can put the guard through `decide` and
// `ceiling` without touching the process's `$HOME`, which every other case reads. Each case runs
// on a thread of its own.
#[cfg(test)]
thread_local! {
    static TEST_HOME: std::cell::RefCell<Option<std::ffi::OsString>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `f` with `home` as the home folder [`home`] reads, then gives the thread its own back. A
/// case that opens a worktree gives it a scratch home, so it never turns on the runner's `$HOME`.
#[cfg(test)]
pub(crate) fn with_home<T>(home: impl Into<std::ffi::OsString>, f: impl FnOnce() -> T) -> T {
    TEST_HOME.with(|t| *t.borrow_mut() = Some(home.into()));
    let out = f();
    TEST_HOME.with(|t| *t.borrow_mut() = None);
    out
}

/// Whether one of `real`'s folders is a git worktree, vouched for by git, of a repository under
/// one of `dirs`. Only the worktree's own folder and what it holds are let in, never the folder
/// around it. A worktree that holds the home folder never counts, so a checkout made at `~` or
/// above it cannot open the keys and logins kept there.
fn in_listed_worktree(dirs: &[PathBuf], real: &Path, home: &Path) -> bool {
    real.ancestors()
        .filter(|w| !home.starts_with(w))
        .filter_map(worktree_repository)
        .any(|repo| dirs.iter().any(|d| repo.starts_with(d)))
}

/// The repository folder `w` is a worktree of, when git vouches for it: `w/.git` is a file, never a
/// link to one, naming an entry in the repository's `worktrees/`, and that entry's `gitdir` names
/// `w/.git` itself back. A `.git` file anywhere else, naming a listed repository, is not recorded
/// there and opens nothing, and nor does a link to a real worktree's `.git` file (#s1132 review):
/// read through, it would borrow that worktree's record, and any folder holding one would open.
/// Paths git writes relative (`worktree.useRelativePaths`) are read from the file that holds them.
/// A bare repository is its own folder; any other is the folder holding its `.git`. `None` for a
/// main checkout (`.git` is a folder), a submodule (its git folder is under `modules/`), and every
/// folder with no `.git` at all.
fn worktree_repository(w: &Path) -> Option<PathBuf> {
    // `w` is a folder of a canonical path, so `w/.git` is canonical unless it is itself a link.
    let dotgit = w.join(".git");
    if !std::fs::symlink_metadata(&dotgit).ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&dotgit).ok()?;
    let named = text.lines().next()?.strip_prefix("gitdir: ")?;
    let entry = w.join(named).canonicalize().ok()?;
    let common = match std::fs::read_to_string(entry.join("commondir")) {
        Ok(c) => entry.join(c.lines().next()?).canonicalize().ok()?,
        Err(_) => entry.parent()?.parent()?.to_path_buf(),
    };
    if entry.parent()? != common.join("worktrees") {
        return None;
    }
    let back = std::fs::read_to_string(entry.join("gitdir")).ok()?;
    if entry.join(back.lines().next()?).canonicalize().ok()? != dotgit {
        return None;
    }
    if common.file_name()? == ".git" {
        Some(common.parent()?.to_path_buf())
    } else {
        Some(common)
    }
}

/// Where a byte-reading route's CEILING stands for a real (canonical) path, re-asked at serve
/// time (#s7): a stamp carries no policy, and one minted under a wider setting still sits in an
/// open tab or a copied link after the owner narrows it. The path must already be canonical,
/// which is why this is not [`decide`]: that canonicalizes for itself and calls a path that is
/// gone "not allowed", which would report a deleted file as a refused one.
pub(crate) enum Ceiling {
    /// Under one of the allowlist's directories, or in a worktree of a repository that is.
    Inside,
    /// Outside every one of them — or the policy is `never`.
    Outside,
    /// `offered`: no allowlist names a ceiling, so the routes keep containment as theirs.
    None,
}

pub(crate) fn ceiling(policy: &Policy, real: &std::path::Path) -> Ceiling {
    match policy {
        Policy::Never => Ceiling::Outside,
        Policy::Offered => Ceiling::None,
        Policy::Allow(dirs) if listed(dirs, real) => Ceiling::Inside,
        Policy::Allow(_) => Ceiling::Outside,
    }
}

/// The EFFECTIVE policy, folded into `render_flavor` — not the file's bytes, so a comment or a
/// reordering does not force a re-render, but a real change does. Without this a tightened
/// policy would leave every already-cached page still carrying the stamps it minted when the
/// policy was loose.
pub(crate) fn policy_fingerprint() -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match policy() {
        Policy::Never => 0u8.hash(&mut h),
        Policy::Offered => 1u8.hash(&mut h),
        Policy::Allow(dirs) => {
            2u8.hash(&mut h);
            let mut ds: Vec<_> = dirs.iter().map(|d| d.display().to_string()).collect();
            ds.sort();
            ds.hash(&mut h);
        }
    }
    h.finish()
}

/// A short, non-secret fingerprint of the key, folded into `render_flavor` so that replacing
/// the key invalidates the cached records that carry its signatures instead of leaving a page
/// full of links that verify against nothing.
pub(crate) fn key_fingerprint() -> u64 {
    let Some(k) = key() else { return 0 };
    let d = Sha256::digest(k);
    u64::from_le_bytes(d[..8].try_into().unwrap_or_default())
}

/// What a stamp permits. A stamp names a capability as well as a path, so a link minted for
/// one route cannot be replayed against the other.
///
/// This is not hypothetical tidiness. Before it, the two routes shared one stamp, and a v1
/// page's link — which its own JavaScript only ever sent to `/__reveal`, because v1 set no
/// artifacts opt-in (`PageChrome::artifacts`, removed with `/session` in #s99) — could be
/// turned into a byte read by editing `__reveal` to `file` in the URL. Demonstrated on a live
/// v1: same path, same stamp, 200 and the file's contents.
/// Not an escalation (the caller already needs the pairing token and a same-origin request),
/// but it meant "v1 only opens Finder" was a property of which JavaScript shipped rather than
/// of the server — and a policy that restricts RENDERING cannot rest on that.
#[derive(Clone, Copy)]
pub(crate) enum Cap {
    /// Serve the bytes to the page (`/file`).
    File,
    /// Open the OS file manager on it (`/__reveal`).
    Reveal,
    /// Read a document the page handed the server to hold for mdrev (#270): Markdown a transcript
    /// carries, which is not a file, so it cannot share `File`'s namespace of absolute paths.
    Held,
    /// Serve the bytes of a file the transcript HANDED to the reader (#374): one an agent sent
    /// with `SendUserFile`, or one the user attached to a prompt (a pasted image's original, an
    /// `@`-mentioned file, a file declared with a Codex Desktop prompt). The same route as `File`,
    /// but the stamp is its own authorization, as a reveal stamp is (#79): handing a file over
    /// is the intent the render allowlist and containment stand in for when a transcript merely
    /// MENTIONS a path. Minted by [`may_hand`]'s rule, so `never` still mints nothing.
    Handed,
    /// Serve the bytes of a file the session CREATED whole (Claude's `Write`, a file a Codex patch
    /// added), and of every later call naming it (#s1138, Hong's choice on #s1137). Handed over as
    /// a sent file is, by [`may_hand`]'s rule, but its own capability so the route can tell the two
    /// apart: a created path that is now a link is served as a mention is, under the ceiling, while
    /// a sent or attached file keeps [`Cap::Handed`]'s rule as it stood.
    Created,
}

impl Cap {
    fn as_str(self) -> &'static str {
        match self {
            Cap::File => "file",
            Cap::Reveal => "reveal",
            Cap::Held => "held",
            // #s836: "handed2". A Claude file read back into context after a compaction was
            // stamped as handed, and a handed stamp is served past the render allowlist with
            // no ceiling to ask again. A page or phone that loaded one keeps it, so the domain
            // moves: every stamp minted under the old rule stops verifying, and a page loaded
            // again gets new ones for what is still handed.
            // #s838: "handed3". A file named by a prompt the person did not write (a sub-agent's,
            // another origin's, a relayed message's, a reply's quote, a one-shot's) could be
            // stamped as handed between the two releases; none was ever seen, but the domain
            // moves again so that no release has to have been skipped for that to hold.
            Cap::Handed => "handed3",
            Cap::Created => "created1",
        }
    }
}

/// Stamp a path the renderer is about to offer, for ONE capability. `None` when there is no
/// key — an unsigned path is inert, which is the safe direction to fail.
pub(crate) fn sign(cap: Cap, path: &str) -> Option<String> {
    sign_in(cap.as_str(), path)
}

fn sign_in(domain: &str, path: &str) -> Option<String> {
    let msg = format!("{domain}:{path}");
    Some(to_hex(&hmac_sha256(key()?, msg.as_bytes())))
}

/// A handed stamp as it was minted before #s836 moved the domain: what a page or a phone that
/// loaded one still holds.
#[cfg(test)]
pub(crate) fn handed_before_s836(path: &str) -> Option<String> {
    sign_in("handed", path)
}

/// A handed stamp as #s836 minted it, before #s838 moved the domain again.
#[cfg(test)]
pub(crate) fn handed_before_s838(path: &str) -> Option<String> {
    sign_in("handed2", path)
}

/// Whether `sig` is this server's stamp for `path` AND for this capability. Constant-time,
/// and false without a key — no key, nothing offered, nothing served.
pub(crate) fn verify(cap: Cap, path: &str, sig: Option<&str>) -> bool {
    let (Some(want), Some(sig)) = (sign(cap, path), sig) else {
        return false;
    };
    super::serve::ct_eq(want.as_bytes(), sig.as_bytes())
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// Only the real key is read back from disk; a `hermetic-tests` build never reads one.
#[cfg_attr(feature = "hermetic-tests", allow(dead_code))]
fn from_hex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stamp is deterministic, bound to its exact path, and survives the hex round trip.
    ///
    /// The length case is the one worth naming: a bare `H(key ‖ msg)` would let a holder of
    /// one signature extend the message and mint another, which for a PATH means turning a
    /// stamp for `/repo/a` into one for `/repo/a…/etc/shadow`. HMAC's nesting is what makes
    /// that impossible, so an extended path must not verify under the shorter one's stamp.
    #[test]
    fn a_stamp_names_exactly_one_path() {
        let p = "/repo/src/lib.rs";
        let s = sign(Cap::File, p).expect("a key");
        assert_eq!(s.len(), 64, "hex-encoded SHA-256");
        assert_eq!(
            sign(Cap::File, p).as_deref(),
            Some(s.as_str()),
            "deterministic"
        );
        assert!(verify(Cap::File, p, Some(&s)));
        for other in [
            "/repo/src/lib.rs2",     // extended — the length-extension case
            "/repo/src/lib.r",       // truncated
            "/repo/src/../../etc/x", // a different path entirely
            "",
        ] {
            assert!(
                !verify(Cap::File, other, Some(&s)),
                "{other} must not verify"
            );
        }
        assert!(!verify(Cap::File, p, None), "no stamp is not a stamp");
        assert!(!verify(Cap::File, p, Some("")), "nor is an empty one");
        let made_up = "f".repeat(64);
        assert!(!verify(Cap::File, p, Some(&made_up)), "nor a made-up one");
    }

    /// **A stamp names a capability too.** This is what stops a v1 link — minted for the file
    /// manager, because v1 renders nothing inline — from being edited into a byte read by
    /// changing `__reveal` to `file` in the URL.
    #[test]
    fn a_stamp_names_exactly_one_capability() {
        let p = "/repo/src/lib.rs";
        let reveal = sign(Cap::Reveal, p).expect("a key");
        let file = sign(Cap::File, p).expect("a key");
        assert_ne!(reveal, file, "one path, two capabilities, two stamps");
        assert!(verify(Cap::Reveal, p, Some(&reveal)));
        assert!(verify(Cap::File, p, Some(&file)));
        assert!(
            !verify(Cap::File, p, Some(&reveal)),
            "a reveal stamp must not open the render route"
        );
        assert!(
            !verify(Cap::Reveal, p, Some(&file)),
            "…nor the other way round"
        );
    }

    /// The render policy is a filter on which paths get a `Cap::File` stamp. Reveal is never
    /// filtered: it hands over no bytes, and on a page that renders nothing inline it is the
    /// only thing a click can do.
    #[test]
    fn the_policy_decides_only_what_may_render() {
        let here = env!("CARGO_MANIFEST_DIR");
        let real = format!("{here}/Cargo.toml");
        let gone = format!("{here}/no-such-file-here");
        assert!(!decide(&Policy::Never, &real), "never means never");
        assert!(
            decide(&Policy::Offered, &real),
            "offered means everything offered"
        );
        assert!(
            decide(&Policy::Allow(vec![PathBuf::from(here)]), &real),
            "inside an allowed directory"
        );
        // #s24: a path that is gone is judged by where it would be — its nearest existing
        // ancestor, resolved — so a file in a worktree removed before the page was drawn is still
        // offered, and a tap reaches `/file`, which says it is gone. It used to be refused however
        // wide the list, and a phone could only copy the path.
        assert!(
            decide(&Policy::Allow(vec![PathBuf::from(here)]), &gone),
            "a gone path inside an allowed directory"
        );
        assert!(
            decide(
                &Policy::Allow(vec![PathBuf::from(here)]),
                &format!("{here}/.claude/worktrees/s39/src/page.rs")
            ),
            "…however deep the part that is gone"
        );
        assert!(
            !decide(
                &Policy::Allow(vec![PathBuf::from(here).join("src")]),
                &format!("{here}/no-such-dir/x.rs")
            ),
            "a gone path outside every allowed directory"
        );
        assert!(
            !decide(
                &Policy::Allow(vec![PathBuf::from("/")]),
                "no-such-relative-path"
            ),
            "a relative path is never resolved"
        );
        assert!(
            !decide(&Policy::Allow(vec![PathBuf::from(here).join("src")]), &real),
            "outside every allowed directory"
        );
        assert!(
            !decide(&Policy::Allow(vec![]), &real),
            "an allowlist naming nothing allows nothing — the safe reading of a mistake"
        );
        // Whatever the policy says, REVEAL is still stamped: it is the capability the policy
        // deliberately does not govern.
        assert!(sign(Cap::Reveal, &real).is_some());
    }

    /// #374: a handed-over file has a stamp of its own. It is not a `File` stamp, so the route
    /// can tell "the transcript handed this over" from "the transcript mentioned this", and
    /// neither opens the other's door; and every policy but `never` mints it, an allowlist
    /// included, because an allowlist narrows mentions.
    #[test]
    fn a_handed_stamp_is_its_own_and_only_never_withholds_it() {
        let p = "/Users/someone/Movies/demo.mp4";
        let handed = sign(Cap::Handed, p).expect("a key");
        let file = sign(Cap::File, p).expect("a key");
        assert_ne!(handed, file);
        assert!(verify(Cap::Handed, p, Some(&handed)));
        assert!(
            !verify(Cap::File, p, Some(&handed)),
            "a handed stamp is not a file stamp"
        );
        assert!(
            !verify(Cap::Handed, p, Some(&file)),
            "…nor a file stamp a handed one"
        );
        assert!(!verify(
            Cap::Handed,
            "/Users/someone/.ssh/id_ed25519",
            Some(&handed)
        ));
        assert!(!hands(&Policy::Never), "never means never, handed or not");
        assert!(hands(&Policy::Offered));
        // #s836: a stamp minted in the old domain (a Claude file read back after a compaction
        // was one) verifies as nothing now, handed or file.
        let old = handed_before_s836(p).expect("a key");
        assert_ne!(old, handed);
        assert!(!verify(Cap::Handed, p, Some(&old)));
        assert!(!verify(Cap::File, p, Some(&old)));
        // #s838: and so does one #s836 minted.
        let between = handed_before_s838(p).expect("a key");
        assert_ne!(between, handed);
        assert!(!verify(Cap::Handed, p, Some(&between)));
        assert!(!verify(Cap::File, p, Some(&between)));
        assert!(
            hands(&Policy::Allow(vec![])),
            "an allowlist, even an empty one, does not withhold a handed file"
        );
        // #s1138: a created file's stamp is its own too, neither handed nor file.
        let created = sign(Cap::Created, p).expect("a key");
        assert!(verify(Cap::Created, p, Some(&created)));
        assert!(
            !verify(Cap::Handed, p, Some(&created)),
            "a created stamp is not handed"
        );
        assert!(!verify(Cap::File, p, Some(&created)), "…nor a file stamp");
        assert!(
            !verify(Cap::Created, p, Some(&handed)),
            "nor a handed one its"
        );
        assert!(!verify(Cap::Created, p, Some(&file)), "nor a file one its");
    }

    /// Hex is the wire form; it must round-trip a key exactly, and refuse anything else.
    #[test]
    fn the_key_hex_round_trips() {
        let k = [0x00u8, 0xff, 0x10, 0x9a]
            .iter()
            .cycle()
            .take(32)
            .copied()
            .collect::<Vec<_>>();
        let k: [u8; 32] = k.try_into().unwrap();
        assert_eq!(from_hex(&to_hex(&k)), Some(k));
        assert_eq!(from_hex("short"), None);
        assert_eq!(from_hex(&"z".repeat(64)), None, "not hex");
    }

    /// A scratch folder of the test's own, canonical: macOS reaches its temp folder by a link.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cr-sig-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false", "-c", "credential.helper="])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn shown(p: &Path) -> String {
        p.display().to_string()
    }

    /// #s1132, Hong's choice on #s1134. An agent keeps git worktrees outside the listed folders
    /// (`~/.cache/de-aries/wt/<task>`, each a checkout of `~/code/aries-build`), and a document it
    /// wrote there showed only in Finder. A file in a worktree opens when the worktree's
    /// repository is under the list, wherever the worktree sits: stamped when the page is drawn,
    /// and served when it is asked for. The worktree here is made by git, so the layout is git's.
    #[test]
    fn a_worktree_of_a_listed_repository_opens_wherever_it_sits() {
        let dir = scratch("worktree");
        let (listed, repo) = (dir.join("code"), dir.join("code/aries"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let wt = dir.join("cache/agent/wt/s1");
        git(&repo, &["worktree", "add", "-q", "--detach", &shown(&wt)]);
        std::fs::create_dir_all(wt.join("docs")).unwrap();
        std::fs::write(wt.join("docs/plan.md"), "# Plan\n").unwrap();
        std::fs::write(dir.join("cache/agent/notes.md"), "beside it\n").unwrap();
        let allow = Policy::Allow(vec![listed]);
        let doc = wt.join("docs/plan.md");
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        with_home(home, || {
            assert!(decide(&allow, &shown(&doc)), "drawn with a file stamp");
            assert!(matches!(ceiling(&allow, &doc), Ceiling::Inside), "served");
            assert!(
                decide(&allow, &shown(&wt.join("docs/gone.md"))),
                "a file gone from it is judged where it was (#s24)"
            );
            // Only the worktree: the folder that holds it is no checkout of anything.
            let beside = dir.join("cache/agent/notes.md");
            assert!(!decide(&allow, &shown(&beside)));
            assert!(matches!(ceiling(&allow, &beside), Ceiling::Outside));
            // Only a listed repository's worktree: a list naming another folder opens nothing.
            let other = Policy::Allow(vec![dir.join("elsewhere")]);
            assert!(!decide(&other, &shown(&doc)));
            assert!(matches!(ceiling(&other, &doc), Ceiling::Outside));
            assert!(!decide(&Policy::Never, &shown(&doc)), "never means never");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A worktree as git records it, written by hand: the worktree's `.git` file names the
    /// repository's record of it, and that record names the `.git` file back.
    fn record(wt: &Path, dotgit: &str, entry: &Path, back: &str) {
        std::fs::create_dir_all(wt).unwrap();
        std::fs::create_dir_all(entry).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {dotgit}\n")).unwrap();
        std::fs::write(entry.join("gitdir"), format!("{back}\n")).unwrap();
        std::fs::write(entry.join("commondir"), "../..\n").unwrap();
        std::fs::write(wt.join("a.md"), "# A\n").unwrap();
    }

    /// Only what git vouches for opens. The repository's record of a worktree
    /// (`.git/worktrees/<name>/gitdir`) must name the very folder whose `.git` file points at it,
    /// so a `.git` file written anywhere else naming a listed repository opens nothing, nor does
    /// one naming the repository's git folder itself, or a submodule's. Paths git writes relative
    /// (`worktree.useRelativePaths`, git 2.48) count as absolute ones do, and so does a worktree of
    /// a bare repository, which is its own repository folder.
    #[test]
    fn a_worktree_opens_only_where_git_vouches_for_it() {
        let dir = scratch("vouch");
        let listed = dir.join("code");
        let allow = Policy::Allow(vec![{
            std::fs::create_dir_all(&listed).unwrap();
            listed.clone()
        }]);
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let opens = |p: &Path| with_home(&home, || decide(&allow, &shown(p)));
        let outside =
            |p: &Path| with_home(&home, || matches!(ceiling(&allow, p), Ceiling::Outside));

        let rel = listed.join("rel/.git/worktrees/w");
        record(
            &dir.join("cache/rel-wt"),
            "../../code/rel/.git/worktrees/w",
            &rel,
            "../../../../../cache/rel-wt/.git",
        );
        assert!(opens(&dir.join("cache/rel-wt/a.md")), "recorded relative");

        let bare = listed.join("bare.git/worktrees/b");
        let bare_wt = dir.join("cache/bare-wt");
        record(
            &bare_wt,
            &shown(&bare),
            &bare,
            &shown(&bare_wt.join(".git")),
        );
        assert!(opens(&bare_wt.join("a.md")), "a bare repository's worktree");

        // A `.git` file naming the record of ANOTHER worktree: the record names rel-wt, not this.
        let forged = dir.join("cache/forged");
        std::fs::create_dir_all(&forged).unwrap();
        std::fs::write(forged.join(".git"), format!("gitdir: {}\n", shown(&rel))).unwrap();
        std::fs::write(forged.join("a.md"), "# A\n").unwrap();
        assert!(
            !opens(&forged.join("a.md")),
            "a .git file the record does not name"
        );

        // One naming the repository's git folder itself: no worktree record at all.
        let plain = dir.join("cache/plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(
            plain.join(".git"),
            format!("gitdir: {}\n", shown(&listed.join("rel/.git"))),
        )
        .unwrap();
        std::fs::write(plain.join("a.md"), "# A\n").unwrap();
        assert!(!opens(&plain.join("a.md")), "the git folder itself");

        // A git folder outside the repository's `worktrees/` (a submodule's) is no worktree
        // record, even with a `gitdir` file naming this folder back.
        let module = listed.join("rel/.git/modules/m");
        let sub = dir.join("cache/sub");
        record(&sub, &shown(&module), &module, &shown(&sub.join(".git")));
        assert!(!opens(&sub.join("a.md")), "a submodule's git folder");

        // A worktree of a repository the list does not name.
        let other = dir.join("elsewhere/x/.git/worktrees/o");
        let other_wt = dir.join("cache/other-wt");
        record(
            &other_wt,
            &shown(&other),
            &other,
            &shown(&other_wt.join(".git")),
        );
        assert!(!opens(&other_wt.join("a.md")), "an unlisted repository");

        // A `.git` that is a LINK to a real worktree's `.git` file (#s1132 review, P1): git's
        // record names the file the link reaches, not the link, so the folder holding it is no
        // worktree. Read through, such a link in `~/.ssh` opened the keys there.
        let abs = listed.join("abs/.git/worktrees/a");
        let abs_wt = dir.join("cache/abs-wt");
        record(&abs_wt, &shown(&abs), &abs, &shown(&abs_wt.join(".git")));
        assert!(opens(&abs_wt.join("a.md")), "the worktree the link reaches");
        let keys = dir.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::os::unix::fs::symlink(abs_wt.join(".git"), keys.join(".git")).unwrap();
        std::fs::write(keys.join("id_test"), "not a key\n").unwrap();
        assert!(!opens(&keys.join("id_test")), "a linked .git");
        assert!(outside(&keys.join("id_test")));
        // The same through a relative link at the worktree's own depth, where the relative
        // `gitdir` it reads resolves to the same record.
        let sibling = dir.join("cache/sibling");
        std::fs::create_dir_all(&sibling).unwrap();
        std::os::unix::fs::symlink("../rel-wt/.git", sibling.join(".git")).unwrap();
        std::fs::write(sibling.join("id_test"), "not a key\n").unwrap();
        assert!(
            !opens(&sibling.join("id_test")),
            "a linked .git beside a worktree recorded relative"
        );
        assert!(outside(&sibling.join("id_test")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The home guard is the one pages and routes ask (#s1132 review, S1 and S2): `decide` and
    /// `ceiling` read the home folder resolved, so a home reached by a link still stops a
    /// worktree that holds it; only resolving `$HOME` catches that one. A home written with a
    /// trailing `/` is held too, though `Path::starts_with` would hold it unresolved (#s1143).
    /// With no home folder known, no worktree opens, and the listed folders still do (#s1143).
    #[test]
    fn the_home_guard_holds_where_pages_and_routes_ask() {
        let dir = scratch("home-routes");
        let entry = dir.join("code/dots/.git/worktrees/h");
        let wt = dir.join("h");
        record(&wt, &shown(&entry), &entry, &shown(&wt.join(".git")));
        std::fs::create_dir_all(wt.join("me")).unwrap();
        std::fs::create_dir_all(dir.join("other")).unwrap();
        std::os::unix::fs::symlink(&wt, dir.join("linked-home")).unwrap();
        std::fs::write(dir.join("code/plain.md"), "# Plain\n").unwrap();
        let allow = Policy::Allow(vec![dir.join("code")]);
        let judged = |home: PathBuf, doc: &Path| {
            with_home(home, || {
                (
                    decide(&allow, &shown(doc)),
                    matches!(ceiling(&allow, doc), Ceiling::Inside),
                )
            })
        };
        let doc = wt.join("a.md");
        assert_eq!(
            judged(dir.join("other"), &doc),
            (true, true),
            "home beside it"
        );
        assert_eq!(judged(wt.join("me"), &doc), (false, false), "holding home");
        assert_eq!(
            judged(dir.join("linked-home"), &doc),
            (false, false),
            "home reached by a link"
        );
        assert_eq!(
            judged(PathBuf::from(format!("{}/", shown(&wt.join("me")))), &doc),
            (false, false),
            "home written with a trailing /"
        );
        let nowhere = dir.join("no/such/home");
        assert_eq!(
            judged(nowhere.clone(), &doc),
            (false, false),
            "no home folder known: no worktree opens"
        );
        assert_eq!(
            judged(nowhere, &dir.join("code/plain.md")),
            (true, true),
            "no home folder known: a listed folder still opens"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The home folder a case reads when it gives none is the process's own `$HOME`, resolved
    /// (#s1143). Cases that never give one read it too (the refusals outside the worktree rule);
    /// this is the one that checks the value. Read-only: it never sets `$HOME`, which every case
    /// shares.
    #[test]
    fn the_home_folder_is_the_processs_own_resolved() {
        let own = home_from(std::env::var_os("HOME"));
        assert!(
            own.is_some(),
            "cargo test runs with a HOME that names a folder"
        );
        assert_eq!(home(), own);
    }

    /// A `$HOME` reached by a link is read as the folder it reaches, and one that is unset or
    /// names no folder is no home at all (#s1148). The process's own read goes through
    /// `home_from`, and the build box's `$HOME` is already canonical, so this case holds
    /// `home_from` to resolving; that `home()` still calls it is not checked here.
    #[test]
    fn a_linked_home_is_read_as_the_folder_it_reaches() {
        let dir = scratch("home-from");
        let real = dir.join("real-home");
        std::fs::create_dir_all(&real).unwrap();
        let link = dir.join("linked-home");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = real.canonicalize().unwrap();
        assert_eq!(home_from(Some(link.into_os_string())), Some(real.clone()));
        assert_eq!(
            home_from(Some(dir.join("real-home/").into_os_string())),
            Some(real),
            "a trailing slash names the same folder"
        );
        assert_eq!(home_from(None), None, "HOME unset");
        assert_eq!(
            home_from(Some(dir.join("no-such-home").into_os_string())),
            None,
            "HOME naming no folder"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A worktree that holds the home folder opens nothing, so a checkout of a listed repository
    /// made at `~` (or above it) cannot open the keys and logins kept under it. One beside the
    /// home folder, or inside it, opens as any other.
    #[test]
    fn a_worktree_holding_the_home_folder_opens_nothing() {
        let dir = scratch("home");
        let entry = dir.join("code/dots/.git/worktrees/h");
        let wt = dir.join("h");
        record(&wt, &shown(&entry), &entry, &shown(&wt.join(".git")));
        let dirs = vec![dir.join("code")];
        let doc = wt.join("a.md");
        assert!(
            in_listed_worktree(&dirs, &doc, &dir.join("me")),
            "beside home"
        );
        assert!(in_listed_worktree(&dirs, &doc, &dir), "inside home");
        assert!(!in_listed_worktree(&dirs, &doc, &wt), "home itself");
        assert!(
            !in_listed_worktree(&dirs, &doc, &wt.join("me")),
            "holding home"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
