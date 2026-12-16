//! Discover Antigravity CLI and IDE/App conversations and join their workspace catalog read-only.

use super::{limits::config_homes, model};
use claude_replay_engine::seam::{
    ancestors_below, bounded_lines, home_dir, Agent, Candidate, Elision, SessionCard, SNIPPET_CHARS,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use url::Url;

fn is_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Conversation logs named `transcript.jsonl` live under a UUID-named trajectory directory.
/// Use that directory to distinguish sessions whose filenames are identical.
pub(crate) fn trajectory_id(path: &Path) -> Option<&str> {
    if !matches!(
        path.file_name()?.to_str()?,
        "transcript.jsonl" | "transcript_full.jsonl"
    ) {
        return None;
    }
    let logs = path.parent()?;
    let generated = logs.parent()?;
    if logs.file_name()? != "logs" || generated.file_name()? != ".system_generated" {
        return None;
    }
    let id = generated.parent()?.file_name()?.to_str()?;
    is_uuid(id).then_some(id)
}

pub fn brain_dirs() -> Vec<PathBuf> {
    config_homes()
        .into_iter()
        .map(|h| h.join("brain"))
        .collect()
}

pub fn store_contains(path: &Path) -> bool {
    trajectory_id(path).is_some() && brain_dirs().iter().any(|dir| path.starts_with(dir))
}

fn all_transcripts_in(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let logs = entry.path().join(".system_generated/logs");
            ["transcript_full.jsonl", "transcript.jsonl"]
                .into_iter()
                .map(|name| logs.join(name))
                .find(|path| trajectory_id(path).is_some() && path.is_file())
        })
        .collect()
}

/// Maximum bytes read from `cache/last_conversations.json` to keep discovery bounded.
const MAX_WORKSPACE_CACHE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Default)]
struct ParentCache {
    /// Most recent successful parent map per canonical home (reused only on
    /// `SQLITE_BUSY` / `SQLITE_LOCKED`).
    last_good: HashMap<PathBuf, HashMap<String, String>>,
    /// Exact parent map used by the preceding `store_transcripts_across` pass per canonical home,
    /// consumed by the paired `store_subagent_transcripts_across` pass so both halves of a scan
    /// always share one partition — even on a cold-start lock followed by an immediate unlock.
    last_scan: HashMap<PathBuf, HashMap<String, String>>,
    /// The same, for the rooted pair (`store_transcripts_in`, then `store_subagent_transcripts_in`).
    /// Kept apart from `last_scan` so a rooted pair over a home the default pair also reads never
    /// takes or overwrites the default pair's map between its halves (#s1085).
    last_rooted_scan: HashMap<PathBuf, HashMap<String, String>>,
    /// The catalog error last logged per canonical home. A broken catalog is read on every scan,
    /// twice, so it is said once, and again only when its error changes or after it has read
    /// cleanly (#s909).
    logged: HashMap<PathBuf, String>,
    /// How many times each home's catalog error was logged, for the cases.
    #[cfg(test)]
    logs: HashMap<PathBuf, usize>,
}

impl ParentCache {
    /// Whether a read of `key`'s catalog that failed with `msg` is news: the first failure, or one
    /// whose error differs from the last one logged.
    fn first_report(&mut self, key: &Path, msg: &str) -> bool {
        if self.logged.get(key).is_some_and(|last| last == msg) {
            return false;
        }
        self.logged.insert(key.to_path_buf(), msg.to_string());
        #[cfg(test)]
        {
            *self.logs.entry(key.to_path_buf()).or_default() += 1;
        }
        true
    }

    /// The record a paired scan keeps for its second half.
    fn scans(&mut self, pair: ScanPair) -> &mut HashMap<PathBuf, HashMap<String, String>> {
        match pair {
            ScanPair::Default => &mut self.last_scan,
            ScanPair::Rooted => &mut self.last_rooted_scan,
        }
    }
}

/// Which paired scan a parent-map read belongs to: the default pair over this machine's homes
/// (`store_transcripts_across`, then `store_subagent_transcripts_across`) or the rooted pair over
/// a root a caller names (`store_transcripts_in`, then `store_subagent_transcripts_in`). Each pair
/// records its first half's read and takes it back in its second, so both halves partition with
/// one map; the two pairs never share a record (#s1085).
#[derive(Clone, Copy)]
enum ScanPair {
    Default,
    Rooted,
}

static PARENT_CACHE: OnceLock<Mutex<ParentCache>> = OnceLock::new();

enum ParentMapRead {
    Ok(HashMap<String, String>),
    Busy,
    Error(String),
}

fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(e, _)
            if matches!(
                e.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

fn open_catalog_raw(root: &Path) -> Result<Connection, rusqlite::Error> {
    let db = Connection::open_with_flags(
        root.join("conversation_summaries.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // If the live CLI/IDE holds the SQLite database, skip without waiting; the next discovery
    // pass will retry, and parent-map discovery reuses its last-good snapshot on lock contention.
    db.busy_timeout(std::time::Duration::ZERO)?;
    Ok(db)
}

fn has_column(db: &Connection, table: &str, col: &str) -> Result<bool, rusqlite::Error> {
    let mut stmt = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(1)? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

fn read_parent_rows(
    db: &Connection,
    sql: &str,
    parents: &mut HashMap<String, String>,
    overwrite: bool,
) -> Result<(), rusqlite::Error> {
    let mut stmt = db.prepare(sql)?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
        ))
    })?;
    for row in rows {
        let (Some(child), Some(parent)) = row? else {
            continue;
        };
        let child = child.trim();
        let parent = parent.trim();
        if !child.is_empty() && !parent.is_empty() && child != parent {
            if overwrite {
                parents.insert(child.to_string(), parent.to_string());
            } else {
                parents
                    .entry(child.to_string())
                    .or_insert_with(|| parent.to_string());
            }
        }
    }
    Ok(())
}

/// Attempt to read child-to-parent conversation IDs from `<root>/conversation_summaries.db`.
/// Distinguishes missing DB / minimal schema (`Ok(empty)`), transient SQLite lock contention
/// (`Busy`, eligible for cached reuse), and permanent corruption / IO errors (`Error`, logged
/// once per home until it changes or reads cleanly, and never pinned to a stale cache).
fn try_parent_map(root: &Path) -> ParentMapRead {
    let db_path = root.join("conversation_summaries.db");
    match fs::metadata(&db_path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return ParentMapRead::Ok(HashMap::new()),
        Err(err) => return ParentMapRead::Error(format!("{}: {err}", db_path.display())),
        Ok(_) => {}
    }
    let read = || -> Result<HashMap<String, String>, rusqlite::Error> {
        let db = open_catalog_raw(root)?;
        let mut parents = HashMap::new();
        if has_column(&db, "conversation_summaries", "parent_conversation_id")? {
            read_parent_rows(
                &db,
                "SELECT conversation_id, parent_conversation_id
                 FROM conversation_summaries
                 WHERE parent_conversation_id IS NOT NULL AND parent_conversation_id != ''",
                &mut parents,
                true,
            )?;
        }
        if has_column(&db, "conversation_parents", "parent_id")? {
            read_parent_rows(
                &db,
                "SELECT conversation_id, parent_id
                 FROM conversation_parents
                 WHERE parent_id IS NOT NULL AND parent_id != ''",
                &mut parents,
                false,
            )?;
        }
        Ok(parents)
    };
    match read() {
        Ok(parents) => ParentMapRead::Ok(parents),
        Err(err) if is_sqlite_busy(&err) => ParentMapRead::Busy,
        Err(err) => ParentMapRead::Error(format!("{}: {err}", db_path.display())),
    }
}

fn canonical_home_key(root: &Path) -> PathBuf {
    fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Read `<root>/conversation_summaries.db`, reusing the last-good snapshot only on
/// `SQLITE_BUSY` / `SQLITE_LOCKED`. When `record` names a pair, also stores the exact map used
/// in that pair's record, so the pair's sub-agent half partitions with the identical map.
fn parent_map_with_mode(root: &Path, record: Option<ScanPair>) -> HashMap<String, String> {
    let key = canonical_home_key(root);
    let cache = PARENT_CACHE.get_or_init(|| Mutex::new(ParentCache::default()));
    match try_parent_map(root) {
        ParentMapRead::Ok(fresh) => {
            if let Ok(mut guard) = cache.lock() {
                guard.logged.remove(&key);
                guard.last_good.insert(key.clone(), fresh.clone());
                if let Some(pair) = record {
                    guard.scans(pair).insert(key, fresh.clone());
                }
            }
            fresh
        }
        ParentMapRead::Busy => {
            let Ok(mut guard) = cache.lock() else {
                return HashMap::new();
            };
            let used = guard.last_good.get(&key).cloned().unwrap_or_default();
            if let Some(pair) = record {
                guard.scans(pair).insert(key, used.clone());
            }
            used
        }
        ParentMapRead::Error(msg) => {
            let mut guard = cache.lock().ok();
            if guard.as_mut().is_none_or(|g| g.first_report(&key, &msg)) {
                eprintln!("antigravity: failed to read parent catalog ({msg})");
            }
            if let Some(guard) = guard.as_mut() {
                guard.last_good.remove(&key);
                if let Some(pair) = record {
                    guard.scans(pair).insert(key, HashMap::new());
                }
            }
            HashMap::new()
        }
    }
}

#[cfg(test)]
fn parent_map(root: &Path) -> HashMap<String, String> {
    parent_map_with_mode(root, None)
}

fn merged_parent_map_live(homes: &[PathBuf]) -> HashMap<String, String> {
    let mut parents = HashMap::new();
    for home in homes {
        for (child, parent) in parent_map_with_mode(home, None) {
            parents.entry(child).or_insert(parent);
        }
    }
    parents
}

fn merged_parent_map_for_scan(homes: &[PathBuf], pair: ScanPair) -> HashMap<String, String> {
    let mut parents = HashMap::new();
    for home in homes {
        for (child, parent) in parent_map_with_mode(home, Some(pair)) {
            parents.entry(child).or_insert(parent);
        }
    }
    parents
}

fn merged_parent_map_reusing_scan(homes: &[PathBuf], pair: ScanPair) -> HashMap<String, String> {
    let cache = PARENT_CACHE.get_or_init(|| Mutex::new(ParentCache::default()));
    let mut parents = HashMap::new();
    for home in homes {
        let key = canonical_home_key(home);
        let reused = cache
            .lock()
            .ok()
            .and_then(|mut guard| guard.scans(pair).remove(&key));
        let map = reused.unwrap_or_else(|| parent_map_with_mode(home, None));
        for (child, parent) in map {
            parents.entry(child).or_insert(parent);
        }
    }
    parents
}

fn is_newer(candidate: Option<SystemTime>, current: Option<SystemTime>) -> bool {
    match (candidate, current) {
        (Some(c), Some(cur)) => c > cur,
        (Some(_), None) => true,
        _ => false,
    }
}

fn transcript_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// Deduplicated `(id, path)` pairs across `brains`. When the same conversation UUID exists in
/// multiple roots (CLI and IDE/App), the copy with the strictly newer mtime wins; ties preserve
/// root order.
fn collect_transcripts(brains: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    let mut all: Vec<(String, PathBuf, Option<SystemTime>)> = Vec::new();
    for brain in brains {
        for path in all_transcripts_in(brain) {
            let Some(id) = trajectory_id(&path).map(str::to_string) else {
                continue;
            };
            let mtime = transcript_mtime(&path);
            if let Some(&idx) = index_by_id.get(&id) {
                if is_newer(mtime, all[idx].2) {
                    all[idx].1 = path;
                    all[idx].2 = mtime;
                }
            } else {
                let idx = all.len();
                index_by_id.insert(id.clone(), idx);
                all.push((id, path, mtime));
            }
        }
    }
    all.into_iter().map(|(id, path, _)| (id, path)).collect()
}

/// Nearest existing ancestor of `id` in `present`, verifying the chain terminates without a
/// cycle. Returns `None` for root conversations, dangling parent links (parent transcript
/// missing), and cycles so no transcript is ever dropped between the root and sub-agent lists.
fn resolved_parent<'a>(
    id: &'a str,
    parents: &'a HashMap<String, String>,
    present: &HashSet<String>,
) -> Option<&'a str> {
    let mut visited = HashSet::new();
    visited.insert(id);
    let mut cur = id;
    let mut nearest_present: Option<&'a str> = None;
    while let Some(next) = parents.get(cur).map(String::as_str) {
        if !visited.insert(next) {
            return None;
        }
        if nearest_present.is_none() && present.contains(next) {
            nearest_present = Some(next);
        }
        cur = next;
    }
    nearest_present
}

/// Exact partition of transcripts under `brains` into `(roots, subagents)` using `parents`.
/// Every discovered transcript lands in exactly one side, and every sub-agent names an existing
/// ancestor whose chain terminates cleanly at a root in `roots`.
fn partition_transcripts(
    brains: &[PathBuf],
    parents: &HashMap<String, String>,
) -> (Vec<PathBuf>, Vec<(PathBuf, String, String)>) {
    let all = collect_transcripts(brains);
    let seen: HashSet<String> = all.iter().map(|(id, _)| id.clone()).collect();
    let mut roots = Vec::new();
    let mut subs = Vec::new();
    for (id, path) in all {
        if let Some(parent) = resolved_parent(&id, parents, &seen).map(str::to_string) {
            subs.push((path, id, parent));
        } else {
            roots.push(path);
        }
    }
    (roots, subs)
}

/// Maximum directory depth below an explicit container root to search for `<home>/brain` slots.
const MAX_CONTAINER_DEPTH: usize = 3;

/// Directory names skipped while walking a container root for Antigravity homes.
const SKIPPED_CONTAINER_DIRS: &[&str] = &[".system_generated", ".git", "node_modules"];

/// Whether `dir` directly holds at least one `<uuid>/.system_generated/logs/transcript*.jsonl`.
fn has_direct_transcripts(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let logs = entry.path().join(".system_generated/logs");
        ["transcript_full.jsonl", "transcript.jsonl"]
            .into_iter()
            .map(|name| logs.join(name))
            .any(|path| trajectory_id(&path).is_some() && path.is_file())
    })
}

/// Expand an explicit root path into `(homes, brains)` lists for rooted discovery.
///
/// Supports three layouts:
/// 1. Single `brain/` directory: `root` is named `brain` or directly contains
///    `<uuid>/.system_generated/logs/transcript*.jsonl` (home is `root.parent()`).
/// 2. Single `<home>` directory: `root/brain` is a directory, not a link. Its slots are not
///    searched for further homes. A home whose `brain` is a link is not this layout: the
///    container walk runs under it instead.
/// 3. Container directory: bounded breadth-first walk up to [`MAX_CONTAINER_DEPTH`] levels
///    below `root` (skipping symlinks and noise directories, and stopping descent at each
///    discovered `<home>`), collecting every `<home>` whose `<home>/brain` is a directory,
///    sorted deterministically by path. The walk is bounded in depth, not width: a root as wide
///    as `$HOME` has every folder down to two levels below it read, and a `brain` looked for in
///    each folder one level further.
///
/// A link to a home or to a `brain` is followed only when it is `root` itself (#s1085): a
/// linked `brain` is skipped in layout 2 as in layout 3, so a home lists the same whether it is
/// the root or sits inside one, and naming the linked `brain` itself as the root (layout 1) reads
/// it. A brain's own contents are read through links, as the default scan reads them. The default
/// scan does follow a home's linked `brain`; a rooted call skips it so that a link from one slot
/// to another's brain cannot list that brain twice.
fn expand_root(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    // Case 1: Single `brain/` directory (backward-compatible).
    if root.file_name() == Some(OsStr::new("brain")) || has_direct_transcripts(root) {
        let homes = root
            .parent()
            .map(|p| vec![p.to_path_buf()])
            .unwrap_or_default();
        return (homes, vec![root.to_path_buf()]);
    }

    // Case 2: Single `<home>` directory containing `brain/`.
    let direct_brain = root.join("brain");
    if is_real_dir(&direct_brain) {
        return (vec![root.to_path_buf()], vec![direct_brain]);
    }

    // Case 3: Parent container directory — bounded BFS up to MAX_CONTAINER_DEPTH. A folder is
    // queued only below the limit, so every folder read is at most MAX_CONTAINER_DEPTH - 1 deep
    // and its homes at most MAX_CONTAINER_DEPTH.
    let mut found_homes: Vec<PathBuf> = Vec::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0));

    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if SKIPPED_CONTAINER_DIRS
                .iter()
                .any(|&skip| name == OsStr::new(skip))
            {
                continue;
            }
            let child = entry.path();
            if is_real_dir(&child.join("brain")) {
                found_homes.push(child);
                continue;
            }
            let next_depth = depth + 1;
            if next_depth < MAX_CONTAINER_DEPTH {
                queue.push_back((child, next_depth));
            }
        }
    }

    // No duplicates to drop: links are never descended, so each home is reached once.
    found_homes.sort();
    let brains = found_homes.iter().map(|h| h.join("brain")).collect();
    (found_homes, brains)
}

/// Whether `path` is a directory and not a link to one.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// All `(id, path)` pairs across `brains`, preserving every physical copy of the same
/// conversation UUID across distinct brain directories. Sorted deterministically by path and
/// deduplicated only by exact identical path.
fn collect_all_transcripts(brains: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = Vec::new();
    for brain in brains {
        for path in all_transcripts_in(brain) {
            let Some(id) = trajectory_id(&path).map(str::to_string) else {
                continue;
            };
            all.push((id, path));
        }
    }
    all.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    all.dedup_by(|a, b| a.1 == b.1);
    all
}

/// Exact partition of every physical transcript under `brains` into `(roots, subagents)` using
/// `parents`, preserving sibling copies of the same conversation ID across distinct roots.
fn partition_all_transcripts(
    brains: &[PathBuf],
    parents: &HashMap<String, String>,
) -> (Vec<PathBuf>, Vec<(PathBuf, String, String)>) {
    let all = collect_all_transcripts(brains);
    let seen: HashSet<String> = all.iter().map(|(id, _)| id.clone()).collect();
    let mut roots = Vec::new();
    let mut subs = Vec::new();
    for (id, path) in all {
        if let Some(parent) = resolved_parent(&id, parents, &seen).map(str::to_string) {
            subs.push((path, id, parent));
        } else {
            roots.push(path);
        }
    }
    (roots, subs)
}

/// Root transcripts under an explicit `root` — a single `brain/` directory, a single
/// `<home>/` directory containing `brain/`, or a container directory holding nested
/// `<home>/brain` slots (bounded to depth 3; `expand_root` has the layouts and the link policy).
///
/// Preserves every physical root copy of the same conversation ID across distinct slots
/// inside `root` in deterministic path order, deduplicating exact identical paths only: one id
/// can be listed once per slot, where [`store_transcripts`] keeps the newest copy. A caller that
/// counts sessions dedupes by id.
///
/// The parent catalogs of every home found are merged, as the default scan merges its homes, so a
/// sub-agent whose parent edge is in another slot's catalog is still a sub-agent. A container's
/// answer can therefore differ from its slots' answers asked one at a time.
///
/// It records its catalog reads for [`store_subagent_transcripts_in`] on the same root, apart
/// from the default pair's record (#s1085).
pub fn store_transcripts_in(root: &Path) -> Vec<PathBuf> {
    let (homes, brains) = expand_root(root);
    if brains.is_empty() {
        return Vec::new();
    }
    let parents = merged_parent_map_for_scan(&homes, ScanPair::Rooted);
    partition_all_transcripts(&brains, &parents).0
}

/// Sub-agent transcripts under an explicit `root`: `(path, own_id, parent_id)`, the exact
/// complement of [`store_transcripts_in`] on the same root (it takes that call's recorded catalog
/// reads), preserving every physical sub-agent copy across distinct slots inside `root` in
/// deterministic path order. One id can be listed once per slot, as there.
///
/// The record is kept per home, not per root, as the default pair's is: the two calls are each
/// other's exact complement when they run back to back on one root, with no other rooted call on
/// an overlapping home between them (another thread's included). Out of that order a home whose
/// record is missing is read live.
pub fn store_subagent_transcripts_in(root: &Path) -> Vec<(PathBuf, String, String)> {
    let (homes, brains) = expand_root(root);
    if brains.is_empty() {
        return Vec::new();
    }
    let parents = merged_parent_map_reusing_scan(&homes, ScanPair::Rooted);
    partition_all_transcripts(&brains, &parents).1
}

/// Every root transcript across all default Antigravity roots (CLI and IDE/App), deduplicated
/// by conversation ID with the newer mtime winning (and earlier roots breaking ties).
pub fn store_transcripts() -> Vec<PathBuf> {
    store_transcripts_across(&config_homes())
}

fn store_transcripts_across(homes: &[PathBuf]) -> Vec<PathBuf> {
    let brains: Vec<PathBuf> = homes.iter().map(|h| h.join("brain")).collect();
    let parents = merged_parent_map_for_scan(homes, ScanPair::Default);
    partition_transcripts(&brains, &parents).0
}

/// Every sub-agent transcript across all default Antigravity roots (CLI and IDE/App):
/// `(path, own_id, parent_id)`, the exact complement of [`store_transcripts`].
pub fn store_subagent_transcripts() -> Vec<(PathBuf, String, String)> {
    store_subagent_transcripts_across(&config_homes())
}

fn store_subagent_transcripts_across(homes: &[PathBuf]) -> Vec<(PathBuf, String, String)> {
    let brains: Vec<PathBuf> = homes.iter().map(|h| h.join("brain")).collect();
    let parents = merged_parent_map_reusing_scan(homes, ScanPair::Default);
    partition_transcripts(&brains, &parents).1
}

#[derive(Default)]
struct CatalogEntry {
    title: Option<String>,
    workspaces: Vec<PathBuf>,
}

fn open_catalog(root: &Path) -> Option<Connection> {
    open_catalog_raw(root).ok()
}

fn catalog(db: &Connection, id: &str) -> Option<CatalogEntry> {
    let (title, uris): (String, String) = db
        .query_row(
            "SELECT title, workspace_uris FROM conversation_summaries WHERE conversation_id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()?;
    let uris: Vec<String> = serde_json::from_str(&uris).unwrap_or_default();
    Some(CatalogEntry {
        title: (!title.trim().is_empty()).then_some(title),
        workspaces: uris
            .iter()
            .filter_map(|uri| Url::parse(uri).ok()?.to_file_path().ok())
            .collect(),
    })
}

fn catalog_entry(path: &Path) -> Option<CatalogEntry> {
    catalog(
        &open_catalog(path.ancestors().nth(5)?)?,
        trajectory_id(path)?,
    )
}

fn workspace_cache(root: &Path) -> std::collections::BTreeMap<PathBuf, String> {
    let Ok(file) = fs::File::open(root.join("cache/last_conversations.json")) else {
        return std::collections::BTreeMap::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_WORKSPACE_CACHE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_WORKSPACE_CACHE_BYTES
    {
        return std::collections::BTreeMap::new();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn workspaces(
    id: &str,
    entry: CatalogEntry,
    cached: &std::collections::BTreeMap<PathBuf, String>,
) -> Vec<PathBuf> {
    if !entry.workspaces.is_empty() {
        return entry.workspaces;
    }
    cached
        .iter()
        .filter(|(workspace, value)| *value == id && workspace.is_absolute())
        .map(|(workspace, _)| workspace.clone())
        .collect()
}

pub fn project_dir(path: &Path) -> Option<PathBuf> {
    let entry = catalog_entry(path).unwrap_or_default();
    if !entry.workspaces.is_empty() {
        return entry.workspaces.into_iter().next();
    }
    workspaces(
        trajectory_id(path)?,
        entry,
        &workspace_cache(path.ancestors().nth(5)?),
    )
    .into_iter()
    .next()
}

fn prompts(path: &Path) -> impl Iterator<Item = String> {
    bounded_lines(path, Elision::Aggressive).filter_map(|line| {
        model::user_text(&serde_json::from_str::<Value>(&line).ok()?).map(str::to_owned)
    })
}

pub fn session_card(path: &Path) -> SessionCard {
    SessionCard {
        title: catalog_entry(path).and_then(|entry| entry.title),
        last_prompt: prompts(path).last(),
        name: None,
    }
}

pub fn candidates_scoped(cwd: &Path) -> Vec<Candidate> {
    candidates_scoped_across(&config_homes(), cwd, home_dir().as_deref())
}

#[cfg(test)]
fn candidates_scoped_in(root: &Path, cwd: &Path, home: Option<&Path>) -> Vec<Candidate> {
    candidates_scoped_across(&[root.to_path_buf()], cwd, home)
}

fn candidates_scoped_across(homes: &[PathBuf], cwd: &Path, home: Option<&Path>) -> Vec<Candidate> {
    let ancestors = ancestors_below(cwd, home);
    if ancestors.is_empty() {
        return Vec::new();
    }
    let brains: Vec<PathBuf> = homes.iter().map(|h| h.join("brain")).collect();
    let roots = partition_transcripts(&brains, &merged_parent_map_live(homes)).0;
    let catalogs: Vec<(
        PathBuf,
        Option<Connection>,
        std::collections::BTreeMap<PathBuf, String>,
    )> = homes
        .iter()
        .map(|r| (r.join("brain"), open_catalog(r), workspace_cache(r)))
        .collect();
    let candidates: Vec<_> = roots
        .into_iter()
        .filter_map(|path| {
            let id = trajectory_id(&path)?;
            let (_, db, cached) = catalogs
                .iter()
                .find(|(brain, _, _)| path.starts_with(brain))?;
            let entry = db
                .as_ref()
                .and_then(|db| catalog(db, id))
                .unwrap_or_default();
            let workspaces = workspaces(id, entry, cached);
            let ancestor = ancestors
                .iter()
                .position(|parent| workspaces.iter().any(|w| w == parent))?;
            Some((ancestor, path))
        })
        .collect();
    let Some(nearest) = candidates.iter().map(|(ancestor, _)| *ancestor).min() else {
        return Vec::new();
    };
    let project = ancestors[nearest]
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    candidates
        .into_iter()
        .filter_map(|(ancestor, path)| {
            if ancestor != nearest {
                return None;
            }
            let mtime = fs::metadata(&path).ok()?.modified().ok()?;
            let snippet = prompts(&path)
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(SNIPPET_CHARS)
                .collect();
            Some(Candidate {
                path,
                mtime,
                project: project.to_string(),
                snippet,
                cwd_affinity: nearest == 0,
                agent: Agent::ANTIGRAVITY,
            })
        })
        .collect()
}

pub fn resolve_id(id: &str) -> Option<PathBuf> {
    resolve_id_across(&brain_dirs(), id)
}

fn reaches_root(child_id: &str, root_id: &str, parents: &HashMap<String, String>) -> bool {
    let mut visited = HashSet::new();
    visited.insert(child_id);
    let mut cur = child_id;
    while let Some(next) = parents.get(cur).map(String::as_str) {
        if next == root_id {
            return true;
        }
        if !visited.insert(next) {
            return false;
        }
        cur = next;
    }
    false
}

fn best_child_transcript(homes: &[PathBuf], child_id: &str) -> Option<PathBuf> {
    let mut best: Option<(PathBuf, Option<SystemTime>)> = None;
    for home in homes {
        let logs = home
            .join("brain")
            .join(child_id)
            .join(".system_generated/logs");
        let Some(path) = ["transcript_full.jsonl", "transcript.jsonl"]
            .into_iter()
            .map(|name| logs.join(name))
            .find(|path| trajectory_id(path).is_some() && path.is_file())
        else {
            continue;
        };
        let mtime = transcript_mtime(&path);
        match &best {
            None => best = Some((path, mtime)),
            Some((_, cur_mtime)) if is_newer(mtime, *cur_mtime) => best = Some((path, mtime)),
            _ => {}
        }
    }
    best.map(|(path, _)| path)
}

/// Resolve multiple sub-agent transcripts belonging to `root`'s lineage in one catalog lookup.
pub fn subagent_sources(root: &Path, ids: &[&str]) -> Vec<Option<PathBuf>> {
    if ids.is_empty() {
        return Vec::new();
    }
    let Some(root_id) = trajectory_id(root) else {
        return vec![None; ids.len()];
    };
    let Some(root_home) = root.ancestors().nth(5).map(Path::to_path_buf) else {
        return vec![None; ids.len()];
    };
    let homes = if store_contains(root) {
        let mut h = config_homes();
        if !h.iter().any(|p| p == &root_home) {
            h.insert(0, root_home);
        }
        h
    } else {
        vec![root_home]
    };
    let parents = merged_parent_map_live(&homes);
    ids.iter()
        .map(|&child_id| {
            if !is_uuid(child_id) || child_id == root_id {
                return None;
            }
            if !reaches_root(child_id, root_id, &parents) {
                return None;
            }
            best_child_transcript(&homes, child_id)
        })
        .collect()
}

/// Resolve a sub-agent's transcript that belongs to `root`'s lineage.
pub fn subagent_source(root: &Path, child_id: &str) -> Option<PathBuf> {
    subagent_sources(root, &[child_id])
        .into_iter()
        .next()
        .flatten()
}

#[cfg(test)]
fn resolve_id_in(brain: &Path, id: &str) -> Option<PathBuf> {
    resolve_id_across(&[brain.to_path_buf()], id)
}

fn resolve_id_across(brains: &[PathBuf], id: &str) -> Option<PathBuf> {
    if id.is_empty() {
        return None;
    }
    let mut matches = collect_transcripts(brains)
        .into_iter()
        .filter(|(candidate, _)| candidate.starts_with(id))
        .map(|(_, path)| path);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many times `root`'s catalog error has been logged in this process.
    fn catalog_logs(root: &Path) -> usize {
        PARENT_CACHE
            .get()
            .and_then(|cache| cache.lock().ok())
            .and_then(|guard| guard.logs.get(&canonical_home_key(root)).copied())
            .unwrap_or(0)
    }

    #[test]
    fn a_broken_catalog_is_reported_again_only_when_its_error_changes() {
        let mut cache = ParentCache::default();
        let here = Path::new("/nowhere/antigravity");
        assert!(cache.first_report(here, "file is not a database"));
        assert!(!cache.first_report(here, "file is not a database"));
        assert!(cache.first_report(here, "permission denied"));
        assert!(!cache.first_report(here, "permission denied"));
        assert!(cache.first_report(Path::new("/elsewhere/antigravity"), "permission denied"));
    }

    #[test]
    fn antigravity_discovers_one_log_per_conversation_and_decodes_workspace_uris() {
        let root = std::env::temp_dir().join(format!("cr-agy-store-{}", std::process::id()));
        let brain = root.join("brain");
        let a = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let b = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        let first = brain.join(a).join(".system_generated/logs");
        let second = brain.join(b).join(".system_generated/logs");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let full = first.join("transcript_full.jsonl");
        let plain = second.join("transcript.jsonl");
        fs::write(first.join("transcript.jsonl"), "").unwrap();
        fs::write(&plain, "").unwrap();
        fs::write(&full, r#"{"type":"USER_INPUT","content":"first prompt"}"#).unwrap();
        let workspace = root.join("project with spaces");
        {
            let db = Connection::open(root.join("conversation_summaries.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries
                    (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT);",
            )
            .unwrap();
            let uri = Url::from_file_path(&workspace).unwrap();
            let uris = serde_json::json!([uri.as_str()]).to_string();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3)",
                [a, "Session title", &uris],
            )
            .unwrap();
        }
        let mut found = store_transcripts_in(&brain);
        found.sort();
        assert_eq!(found, [full.clone(), plain.clone()]);
        assert_eq!(trajectory_id(&full), Some(a));
        assert_eq!(trajectory_id(&plain), Some(b));
        assert_eq!(project_dir(&full), Some(workspace.clone()));
        let list = candidates_scoped_in(&root, &workspace, Some(&root));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].path, full);
        assert!(list[0].cwd_affinity);
        assert!(candidates_scoped_in(&root, &root.join("unrelated"), Some(&root)).is_empty());
        assert_eq!(resolve_id_in(&brain, "aaaa"), Some(full.clone()));
        assert_eq!(resolve_id_in(&brain, b), Some(plain));
        assert_eq!(resolve_id_in(&brain, "absent"), None);
        let card = session_card(&full);
        assert_eq!(card.title.as_deref(), Some("Session title"));
        assert_eq!(card.last_prompt.as_deref(), Some("first prompt"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn antigravity_splits_subagents_and_scans_multiple_homes() {
        let root = std::env::temp_dir().join(format!("cr-agy-multi-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cli = root.join("antigravity-cli");
        let ide = root.join("antigravity");
        let cli_root = "11111111-1111-1111-1111-111111111111";
        let ide_root = "22222222-2222-2222-2222-222222222222";
        let child_col = "33333333-3333-3333-3333-333333333333";
        let child_tbl = "44444444-4444-4444-4444-444444444444";

        let write_log = |home: &Path, id: &str| {
            let dir = home.join("brain").join(id).join(".system_generated/logs");
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("transcript_full.jsonl");
            fs::write(&path, r#"{"type":"USER_INPUT","content":"hi"}"#).unwrap();
            path
        };
        let cli_path = write_log(&cli, cli_root);
        let ide_path = write_log(&ide, ide_root);
        let child_col_path = write_log(&ide, child_col);
        let child_tbl_path = write_log(&ide, child_tbl);
        // Duplicate of cli_root inside IDE store with an older mtime should be deduplicated
        // (newer copy wins; CLI wins ties).
        let ide_dup = write_log(&ide, cli_root);
        let older = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&ide_dup)
            .unwrap()
            .set_modified(older)
            .unwrap();

        {
            let db = Connection::open(ide.join("conversation_summaries.db")).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    workspace_uris TEXT,
                    parent_conversation_id TEXT NOT NULL DEFAULT ''
                );
                CREATE TABLE conversation_parents (
                    conversation_id TEXT PRIMARY KEY,
                    parent_id TEXT NOT NULL
                ) WITHOUT ROWID;",
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Root', '[]', '')",
                [ide_root],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Sub', '[]', ?2)",
                [child_col, ide_root],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_parents VALUES (?1, ?2)",
                [child_tbl, ide_root],
            )
            .unwrap();
        }

        let homes = vec![cli.clone(), ide.clone()];
        let mut roots = store_transcripts_across(&homes);
        roots.sort();
        let mut want_roots = vec![cli_path, ide_path.clone()];
        want_roots.sort();
        assert_eq!(roots, want_roots);

        let mut subs = store_subagent_transcripts_across(&homes);
        subs.sort();
        let mut want_subs = vec![
            (
                child_col_path.clone(),
                child_col.to_string(),
                ide_root.to_string(),
            ),
            (child_tbl_path, child_tbl.to_string(), ide_root.to_string()),
        ];
        want_subs.sort();
        assert_eq!(subagent_source(&ide_path, child_col), Some(child_col_path));
        assert_eq!(subagent_source(&ide_path, ide_root), None);
        assert_eq!(subagent_source(&ide_path, cli_root), None);
        assert_eq!(subagent_source(&ide_path, "../escape"), None);
        assert_eq!(subs, want_subs);

        // Dangling parent, missing intermediate ancestor, and 2-node cycles must never drop
        // transcripts between roots and sub-agents.
        let dangling = "55555555-5555-5555-5555-555555555555";
        let missing_parent = "66666666-6666-6666-6666-666666666666";
        let grandchild = "77777777-7777-7777-7777-777777777777";
        let missing_mid = "88888888-8888-8888-8888-888888888888";
        let cyc_a = "99999999-9999-9999-9999-999999999999";
        let cyc_b = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let dangling_path = write_log(&ide, dangling);
        let grandchild_path = write_log(&ide, grandchild);
        let cyc_a_path = write_log(&ide, cyc_a);
        let cyc_b_path = write_log(&ide, cyc_b);
        {
            let db = Connection::open(ide.join("conversation_summaries.db")).unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Dangling', '[]', ?2)",
                [dangling, missing_parent],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'MissingMid', '[]', ?2)",
                [missing_mid, ide_root],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Grandchild', '[]', ?2)",
                [grandchild, missing_mid],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'CycA', '[]', ?2)",
                [cyc_a, cyc_b],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'CycB', '[]', ?2)",
                [cyc_b, cyc_a],
            )
            .unwrap();
        }
        let roots2 = store_transcripts_across(&homes);
        let subs2 = store_subagent_transcripts_across(&homes);
        assert!(
            roots2.contains(&dangling_path),
            "dangling child falls back to root"
        );
        assert!(
            roots2.contains(&cyc_a_path) && roots2.contains(&cyc_b_path),
            "cycle nodes stay roots"
        );
        assert!(
            subs2.iter().any(|(p, id, parent)| p == &grandchild_path
                && id == grandchild
                && parent == ide_root),
            "grandchild collapses missing intermediate onto existing root"
        );
        assert_eq!(
            subagent_source(&ide_path, grandchild),
            Some(grandchild_path)
        );

        // Multi-root candidates_scoped keeps only the globally nearest ancestor across homes.
        let parent_dir = root.join("ws");
        let child_dir = parent_dir.join("sub");
        fs::create_dir_all(&child_dir).unwrap();
        {
            let cli_db = Connection::open(cli.join("conversation_summaries.db")).unwrap();
            cli_db
                .execute_batch(
                    "CREATE TABLE conversation_summaries (
                        conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT
                    );",
                )
                .unwrap();
            let parent_uri = Url::from_file_path(&parent_dir).unwrap();
            cli_db
                .execute(
                    "INSERT INTO conversation_summaries VALUES (?1, 'Parent', ?2)",
                    [
                        cli_root,
                        &serde_json::json!([parent_uri.as_str()]).to_string(),
                    ],
                )
                .unwrap();
            let ide_db = Connection::open(ide.join("conversation_summaries.db")).unwrap();
            let child_uri = Url::from_file_path(&child_dir).unwrap();
            ide_db
                .execute(
                    "UPDATE conversation_summaries SET workspace_uris = ?2 WHERE conversation_id = ?1",
                    [ide_root, &serde_json::json!([child_uri.as_str()]).to_string()],
                )
                .unwrap();
        }
        let scoped = candidates_scoped_across(&homes, &child_dir, Some(&root));
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].path, ide_path);
        assert!(scoped[0].cwd_affinity);

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn antigravity_parent_map_handles_nulls_lock_contention_and_mtime_dedup() {
        use std::time::{Duration, Instant};

        let root = std::env::temp_dir().join(format!("cr-agy-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cli = root.join("antigravity-cli");
        let ide = root.join("antigravity");
        let root_id = "11111111-aaaa-1111-1111-111111111111";
        let child_a = "22222222-aaaa-2222-2222-222222222222";
        let child_b = "33333333-aaaa-3333-3333-333333333333";
        let child_c = "44444444-aaaa-4444-4444-444444444444";

        let write_log = |home: &Path, id: &str| {
            let dir = home.join("brain").join(id).join(".system_generated/logs");
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("transcript_full.jsonl");
            fs::write(&path, r#"{"type":"USER_INPUT","content":"hi"}"#).unwrap();
            path
        };
        let cli_root_path = write_log(&cli, root_id);
        let ide_root_path = write_log(&ide, root_id);
        let child_a_path = write_log(&ide, child_a);
        let child_b_path = write_log(&ide, child_b);

        // Give the IDE copy of root_id a strictly newer mtime so it wins deduplication.
        let earlier = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let later = earlier + Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&cli_root_path)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        fs::File::options()
            .write(true)
            .open(&ide_root_path)
            .unwrap()
            .set_modified(later)
            .unwrap();

        let db_path = ide.join("conversation_summaries.db");
        {
            let db = Connection::open(&db_path).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    workspace_uris TEXT,
                    parent_conversation_id TEXT
                );
                CREATE TABLE conversation_parents (
                    conversation_id TEXT PRIMARY KEY,
                    parent_id TEXT
                ) WITHOUT ROWID;",
            )
            .unwrap();
            // Include NULL rows alongside valid parent links to verify NULLs never wipe the map.
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Root', '[]', NULL)",
                [root_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'ChildA', '[]', ?2)",
                [child_a, root_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_parents VALUES (?1, NULL)",
                [root_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_parents VALUES (?1, ?2)",
                [child_b, root_id],
            )
            .unwrap();
        }

        let homes = vec![cli.clone(), ide.clone()];
        let brains = vec![cli.join("brain"), ide.join("brain")];
        assert_eq!(
            store_transcripts_across(&homes),
            vec![ide_root_path.clone()]
        );
        assert_eq!(
            resolve_id_across(&brains, root_id),
            Some(ide_root_path.clone())
        );
        let mut subs = store_subagent_transcripts_across(&homes);
        subs.sort();
        let mut want_subs = vec![
            (
                child_a_path.clone(),
                child_a.to_string(),
                root_id.to_string(),
            ),
            (
                child_b_path.clone(),
                child_b.to_string(),
                root_id.to_string(),
            ),
        ];
        want_subs.sort();
        assert_eq!(subs, want_subs);
        assert_eq!(
            subagent_sources(&ide_root_path, &[child_a, child_b, root_id]),
            vec![Some(child_a_path.clone()), Some(child_b_path.clone()), None]
        );

        // Equal mtime preserves earlier-root (CLI) precedence.
        fs::File::options()
            .write(true)
            .open(&cli_root_path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(
            store_transcripts_across(&homes),
            vec![cli_root_path.clone()]
        );

        // Hold an exclusive SQLite write lock: open/query fails immediately (zero wait), while
        // parent_map reuses its last-good snapshot so roots and sub-agents stay consistent.
        {
            let writer = Connection::open(&db_path).unwrap();
            writer
                .execute_batch(
                    "BEGIN EXCLUSIVE; UPDATE conversation_summaries SET title = 'Locked';",
                )
                .unwrap();
            let started = Instant::now();
            assert!(
                matches!(try_parent_map(&ide), ParentMapRead::Busy),
                "locked catalog must report Busy rather than an empty map or permanent error"
            );
            assert!(
                started.elapsed() < Duration::from_millis(50),
                "busy_timeout must stay zero, elapsed={:?}",
                started.elapsed()
            );
            assert_eq!(
                store_transcripts_across(&homes),
                vec![cli_root_path.clone()],
                "locked catalog must not promote sub-agents into root sessions"
            );
            let mut locked_subs = store_subagent_transcripts_across(&homes);
            locked_subs.sort();
            assert_eq!(
                locked_subs, want_subs,
                "locked catalog must keep sub-agent partition consistent"
            );
            assert_eq!(
                subagent_source(&ide_root_path, child_a),
                Some(child_a_path.clone())
            );
            writer.execute_batch("COMMIT;").unwrap();
        }

        // Once unlocked, fresh changes are picked up immediately.
        let child_c_path = write_log(&ide, child_c);
        {
            let db = Connection::open(&db_path).unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'ChildC', '[]', ?2)",
                [child_c, root_id],
            )
            .unwrap();
        }
        assert_eq!(subagent_source(&ide_root_path, child_c), Some(child_c_path));

        // Permanently corrupting the catalog reports Error (not Busy) and clears the stale cache
        // instead of holding it for the rest of the process lifetime.
        fs::write(&db_path, b"not a sqlite database").unwrap();
        assert!(matches!(try_parent_map(&ide), ParentMapRead::Error(_)));
        assert!(parent_map(&ide).is_empty());
        // It says so once, however often a scan reads it (#s909).
        assert!(!store_transcripts_across(&homes).is_empty());
        assert!(store_subagent_transcripts_across(&homes).is_empty());
        assert!(parent_map(&ide).is_empty());
        assert_eq!(catalog_logs(&ide), 1);

        // Deleting the catalog clears the cached map cleanly as well, and what it logged: the
        // catalog broken again is news again.
        fs::remove_file(&db_path).unwrap();
        assert!(parent_map(&ide).is_empty());
        fs::write(&db_path, b"not a sqlite database").unwrap();
        assert!(parent_map(&ide).is_empty());
        assert!(parent_map(&ide).is_empty());
        assert_eq!(catalog_logs(&ide), 2);
        fs::remove_file(&db_path).unwrap();
        assert!(parent_map(&ide).is_empty());

        // Oversized cache/last_conversations.json is bounded and ignored cleanly.
        let cache_dir = cli.join("cache");
        fs::create_dir_all(&cache_dir).unwrap();
        let oversized = vec![b' '; (MAX_WORKSPACE_CACHE_BYTES as usize) + 16];
        fs::write(cache_dir.join("last_conversations.json"), oversized).unwrap();
        assert!(workspace_cache(&cli).is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cold_start_lock_release_between_roots_and_subagents_never_double_counts() {
        let root = std::env::temp_dir().join(format!("cr-agy-cold-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ide = root.join("antigravity");
        let root_id = "11111111-bbbb-1111-1111-111111111111";
        let child_id = "22222222-bbbb-2222-2222-222222222222";

        let write_log = |home: &Path, id: &str| {
            let dir = home.join("brain").join(id).join(".system_generated/logs");
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("transcript_full.jsonl");
            fs::write(&path, r#"{"type":"USER_INPUT","content":"hi"}"#).unwrap();
            path
        };
        let root_path = write_log(&ide, root_id);
        let child_path = write_log(&ide, child_id);
        let db_path = ide.join("conversation_summaries.db");
        {
            let db = Connection::open(&db_path).unwrap();
            db.execute_batch(
                "CREATE TABLE conversation_summaries (
                    conversation_id TEXT PRIMARY KEY,
                    title TEXT,
                    workspace_uris TEXT,
                    parent_conversation_id TEXT NOT NULL DEFAULT ''
                );",
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Root', '[]', '')",
                [root_id],
            )
            .unwrap();
            db.execute(
                "INSERT INTO conversation_summaries VALUES (?1, 'Child', '[]', ?2)",
                [child_id, root_id],
            )
            .unwrap();
        }

        let homes = vec![ide.clone()];

        // Cold cache + DB locked during store_transcripts, then unlocked BEFORE
        // store_subagent_transcripts: both halves of this scan must use the same (empty) map so
        // child_id is listed once as a root and NOT double-counted as a sub-agent.
        {
            let writer = Connection::open(&db_path).unwrap();
            writer
                .execute_batch(
                    "BEGIN EXCLUSIVE; UPDATE conversation_summaries SET title = 'ColdLock';",
                )
                .unwrap();
            let mut roots = store_transcripts_across(&homes);
            roots.sort();
            let mut want_both = vec![root_path.clone(), child_path.clone()];
            want_both.sort();
            assert_eq!(roots, want_both);
            writer.execute_batch("COMMIT;").unwrap();
        }
        assert!(
            store_subagent_transcripts_across(&homes).is_empty(),
            "paired sub-agent pass must reuse the scan's snapshot rather than double-counting"
        );

        // The next scan pass (unlocked) converges cleanly to root + sub-agent.
        assert_eq!(store_transcripts_across(&homes), vec![root_path]);
        assert_eq!(
            store_subagent_transcripts_across(&homes),
            vec![(child_path, child_id.to_string(), root_id.to_string())]
        );

        fs::remove_dir_all(root).unwrap();
    }

    fn write_synthetic_log(brain: &Path, id: &str) -> PathBuf {
        let dir = brain.join(id).join(".system_generated/logs");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("transcript_full.jsonl");
        fs::write(&path, r#"{"type":"USER_INPUT","content":"hello"}"#).unwrap();
        path
    }

    fn write_parent_catalog(home: &Path, edges: &[(&str, &str)]) {
        let db = Connection::open(home.join("conversation_summaries.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT,
                workspace_uris TEXT,
                parent_conversation_id TEXT NOT NULL DEFAULT ''
            );",
        )
        .unwrap();
        for &(id, parent) in edges {
            db.execute(
                "INSERT OR REPLACE INTO conversation_summaries VALUES (?1, 'Synthetic', '[]', ?2)",
                [id, parent],
            )
            .unwrap();
        }
    }

    #[test]
    fn rooted_discovery_supports_single_brain_and_single_home() {
        let root =
            std::env::temp_dir().join(format!("cr-agy-rooted-single-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let home = root.join("single-home");
        let brain = home.join("brain");
        let root_id = "11111111-1111-1111-aaaa-111111111111";
        let child_id = "22222222-2222-2222-aaaa-222222222222";
        let root_path = write_synthetic_log(&brain, root_id);
        let child_path = write_synthetic_log(&brain, child_id);
        write_parent_catalog(&home, &[(root_id, ""), (child_id, root_id)]);

        // Case 1a: Explicit `brain/` directory (backward-compatible).
        assert_eq!(store_transcripts_in(&brain), vec![root_path.clone()]);
        assert_eq!(
            store_subagent_transcripts_in(&brain),
            vec![(
                child_path.clone(),
                child_id.to_string(),
                root_id.to_string()
            )]
        );

        // Case 1b: Custom-named directory directly containing `<uuid>/.system_generated/logs/...`.
        let custom_parent = root.join("custom-home");
        let custom_brain = custom_parent.join("logs-store");
        let custom_root = write_synthetic_log(&custom_brain, root_id);
        let custom_child = write_synthetic_log(&custom_brain, child_id);
        write_parent_catalog(&custom_parent, &[(root_id, ""), (child_id, root_id)]);
        assert_eq!(store_transcripts_in(&custom_brain), vec![custom_root]);
        assert_eq!(
            store_subagent_transcripts_in(&custom_brain),
            vec![(custom_child, child_id.to_string(), root_id.to_string())]
        );

        // Case 2: Explicit `<home>/` directory containing `brain/`.
        assert_eq!(store_transcripts_in(&home), vec![root_path]);
        assert_eq!(
            store_subagent_transcripts_in(&home),
            vec![(child_path, child_id.to_string(), root_id.to_string())]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rooted_discovery_expands_nested_containers_with_depth_and_symlink_bounds() {
        let root = std::env::temp_dir().join(format!("cr-agy-container-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let id_d1 = "11111111-1111-1111-bbbb-111111111111";
        let id_d2 = "22222222-2222-2222-bbbb-222222222222";
        let id_d3 = "33333333-3333-3333-bbbb-333333333333";
        let id_d4 = "44444444-4444-4444-bbbb-444444444444";
        let id_git = "55555555-5555-5555-bbbb-555555555555";
        let id_nm = "66666666-6666-6666-bbbb-666666666666";
        let id_sys = "77777777-7777-7777-bbbb-777777777777";

        // Depth 1: `<root>/<slot>/brain`
        let p_d1 = write_synthetic_log(&root.join("slot-a").join("brain"), id_d1);
        // Depth 2: `<root>/<group>/<slot>/brain`
        let p_d2 = write_synthetic_log(&root.join("group").join("slot-b").join("brain"), id_d2);
        // Depth 3: `<root>/<a>/<b>/<c>/brain` (maximum included depth)
        let p_d3 = write_synthetic_log(&root.join("a").join("b").join("c").join("brain"), id_d3);
        // Depth 4: `<root>/<a>/<b>/<c2>/<d>/brain` (beyond max_depth = 3 -> ignored)
        let _p_d4 = write_synthetic_log(
            &root.join("a").join("b").join("c2").join("d").join("brain"),
            id_d4,
        );
        // Skipped noise directories -> ignored
        let _p_git = write_synthetic_log(&root.join(".git").join("slot").join("brain"), id_git);
        let _p_nm =
            write_synthetic_log(&root.join("node_modules").join("slot").join("brain"), id_nm);
        let _p_sys = write_synthetic_log(
            &root.join(".system_generated").join("slot").join("brain"),
            id_sys,
        );

        // Symlink cycles and symlinked slots/brains must not loop or be traversed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&root, root.join("loop-to-root")).unwrap();
            symlink(root.join("a"), root.join("a").join("loop-to-a")).unwrap();
            let sym_home = root.join("sym-brain-home");
            fs::create_dir_all(&sym_home).unwrap();
            symlink(root.join("slot-a").join("brain"), sym_home.join("brain")).unwrap();
        }

        let found = store_transcripts_in(&root);
        let mut expected = vec![p_d1, p_d2, p_d3];
        expected.sort();
        assert_eq!(found, expected);
        assert!(store_subagent_transcripts_in(&root).is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rooted_container_preserves_all_physical_copies_and_splits_subagents() {
        use std::time::Duration;

        let root = std::env::temp_dir().join(format!("cr-agy-copies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let slot_a = root.join("slot-a");
        let slot_b = root.join("slot-b");
        let shared_root_id = "aaaaaaaa-1111-2222-3333-aaaaaaaaaaaa";
        let shared_child_id = "bbbbbbbb-1111-2222-3333-bbbbbbbbbbbb";
        let only_b_child_id = "cccccccc-1111-2222-3333-cccccccccccc";

        let root_a = write_synthetic_log(&slot_a.join("brain"), shared_root_id);
        let root_b = write_synthetic_log(&slot_b.join("brain"), shared_root_id);
        let child_a = write_synthetic_log(&slot_a.join("brain"), shared_child_id);
        let child_b = write_synthetic_log(&slot_b.join("brain"), shared_child_id);
        let only_b_child = write_synthetic_log(&slot_b.join("brain"), only_b_child_id);

        // Give slot_b a strictly newer mtime so default `store_transcripts_across` would pick
        // only slot_b, proving default deduplication and rooted copy-preservation stay distinct.
        let earlier = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let later = earlier + Duration::from_secs(60);
        for p in [&root_a, &child_a] {
            fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(earlier)
                .unwrap();
        }
        for p in [&root_b, &child_b] {
            fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(later)
                .unwrap();
        }

        write_parent_catalog(
            &slot_a,
            &[(shared_root_id, ""), (shared_child_id, shared_root_id)],
        );
        write_parent_catalog(
            &slot_b,
            &[(shared_root_id, ""), (only_b_child_id, shared_root_id)],
        );

        // Rooted container discovery returns BOTH physical root copies and ALL physical sub-agent
        // copies in deterministic sorted path order.
        let mut want_roots = vec![root_a.clone(), root_b.clone()];
        want_roots.sort();
        assert_eq!(store_transcripts_in(&root), want_roots);

        let mut want_subs = vec![
            (
                child_a,
                shared_child_id.to_string(),
                shared_root_id.to_string(),
            ),
            (
                child_b.clone(),
                shared_child_id.to_string(),
                shared_root_id.to_string(),
            ),
            (
                only_b_child.clone(),
                only_b_child_id.to_string(),
                shared_root_id.to_string(),
            ),
        ];
        want_subs.sort();
        assert_eq!(store_subagent_transcripts_in(&root), want_subs);

        // Default multi-home scan (`store_transcripts_across` / `store_subagent_transcripts_across`)
        // remains untouched: newer mtime wins, returning one physical copy per conversation ID.
        let homes = vec![slot_a, slot_b];
        assert_eq!(store_transcripts_across(&homes), vec![root_b]);
        let mut default_subs = store_subagent_transcripts_across(&homes);
        default_subs.sort();
        let mut want_default_subs = vec![
            (
                child_b,
                shared_child_id.to_string(),
                shared_root_id.to_string(),
            ),
            (
                only_b_child,
                only_b_child_id.to_string(),
                shared_root_id.to_string(),
            ),
        ];
        want_default_subs.sort();
        assert_eq!(default_subs, want_default_subs);

        fs::remove_dir_all(root).unwrap();
    }

    /// #s1085: a rooted pair run between the default pair's halves, on a home the default pair
    /// reads, leaves the default pair's record alone, and each pair partitions with its own first
    /// half's read even when the catalog changes in between.
    #[test]
    fn a_rooted_pair_keeps_its_own_catalog_record_apart_from_the_default_pair() {
        let root = std::env::temp_dir().join(format!("cr-agy-pairs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let brain = home.join("brain");
        let parent_id = "aaaaaaaa-0000-4000-8000-000000001085";
        let child_id = "bbbbbbbb-0000-4000-8000-000000001085";
        let parent_path = write_synthetic_log(&brain, parent_id);
        let child_path = write_synthetic_log(&brain, child_id);
        let child_as_sub = vec![(
            child_path.clone(),
            child_id.to_string(),
            parent_id.to_string(),
        )];
        let mut both = vec![parent_path.clone(), child_path.clone()];
        both.sort();
        let homes = vec![home.clone()];

        // The default pair's first half reads the child as a sub-agent.
        write_parent_catalog(&home, &[(parent_id, ""), (child_id, parent_id)]);
        assert_eq!(store_transcripts_across(&homes), vec![parent_path.clone()]);

        // The catalog drops the edge, and a whole rooted pair runs on the same home: it reads the
        // child as a root, in both of its halves.
        write_parent_catalog(&home, &[(child_id, "")]);
        assert_eq!(store_transcripts_in(&home), both);
        assert!(store_subagent_transcripts_in(&home).is_empty());

        // The default pair's second half still partitions with its first half's read: the child
        // is listed once, as a sub-agent, not lost from both lists.
        assert_eq!(store_subagent_transcripts_across(&homes), child_as_sub);

        // The same holds the other way round for a rooted pair the catalog changes under: its
        // first half read no edge, so its second half lists no sub-agent although the edge is back.
        assert_eq!(store_transcripts_in(&home), both);
        write_parent_catalog(&home, &[(child_id, parent_id)]);
        assert!(store_subagent_transcripts_in(&home).is_empty());

        fs::remove_dir_all(root).unwrap();
    }

    /// #s1085: a `brain` that is a link is skipped whether its home is the root or sits inside a
    /// container root, and read only when the link itself is the root.
    #[cfg(unix)]
    #[test]
    fn a_linked_brain_is_read_only_when_it_is_the_root_itself() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("cr-agy-linked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let real_brain = root.join("elsewhere").join("brain");
        let id = "cccccccc-0000-4000-8000-000000001085";
        write_synthetic_log(&real_brain, id);

        let container = root.join("container");
        let home = container.join("linked-home");
        fs::create_dir_all(&home).unwrap();
        symlink(&real_brain, home.join("brain")).unwrap();

        assert!(
            store_transcripts_in(&home).is_empty(),
            "the home as the root"
        );
        assert!(
            store_transcripts_in(&container).is_empty(),
            "the home inside a container root"
        );
        let through_link = store_transcripts_in(&home.join("brain"));
        assert_eq!(through_link.len(), 1, "the linked brain itself as the root");
        assert!(through_link[0].starts_with(home.join("brain")));

        fs::remove_dir_all(root).unwrap();
    }
}
