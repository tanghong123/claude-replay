//! Offline HTML bundles: the `--dump-html` single self-contained file and the
//! `--dump-all-html` directory bundle (one `<id>.jsonl` per sub-agent, cross-linked).
//! Thin orchestration — parse each transcript via the library `parse_session*`, render
//! through `super`'s block/stream helpers, and write the files.

use super::mask::Masker;
use super::{
    build_bundle_shell, build_html, child_info, display_title, render_agent_stream,
    render_snapshot, session_id, AgentInfo, AssetSink, ChildRef, PageStore,
};
use crate::fold::FoldPolicy;
use crate::{discover, Agent, Args};
use anyhow::{Context, Result};
use std::path::Path;

/// The whole append-only stream for `path` right now: the `meta` line followed by
/// one line per block. Re-run each poll cycle in live mode; the loop appends only
/// the lines that are new since the previous cycle.
fn build_stream(
    agent: Agent,
    path: &Path,
    fold: &FoldPolicy,
    reveal: bool,
) -> Result<(String, Vec<super::SideEntry>)> {
    // One parse yields blocks + per-turn times + metrics + cwd (design §3.3 / Phase 4).
    let s = crate::parse_session_as(agent, path)
        .with_context(|| format!("read transcript {}", path.display()))?;
    let cwd = s
        .cwd
        .clone()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let blocks = s.blocks();
    let tasks = crate::discover::session_task_view(agent, path, &s.tasks);
    Ok(render_snapshot(
        agent,
        path,
        &blocks,
        &s.user_times,
        &s.turn_durations,
        &s.answer_readings,
        &s.metrics,
        &cwd,
        fold,
        reveal,
        &tasks,
    ))
}

/// The stream with its secrets masked when `--mask-secrets` asks (#365): JSON-aware, the same
/// length, so the file is the same shape with `*` where a key was. `masker` remembers what it
/// covered, for the labels and the title the page holds outside the stream (#s1448).
fn masked(args: &Args, masker: &mut Masker, jsonl: String) -> String {
    if !args.mask_secrets {
        return jsonl;
    }
    note_names(masker, &jsonl);
    let mut bytes = jsonl.into_bytes();
    let n = masker.json(&mut bytes);
    if n > 0 {
        eprintln!("masked {n} secret(s)");
    }
    // Only ASCII bytes are ever replaced, so the text is still UTF-8.
    String::from_utf8(bytes).unwrap_or_default()
}

/// Remember the secrets that the names of a stream's attachments hold (#s1451), so that the
/// stream's pass covers them: `-` and `_` join the words of a name, where a body's pass sees no
/// shape.
fn note_names(masker: &mut Masker, jsonl: &str) {
    for line in jsonl.lines().filter(|line| line.contains("\"att_name\":")) {
        let record: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
        if let Some(name) = record["head"]["att_name"].as_str() {
            masker.name(&mut name.to_string());
        }
    }
}

/// A masked dump's files (#s1451): covered as the page covers a message, the text ones, and
/// written once their stream is masked. What is not text goes as it is and is named at the end.
impl AssetSink {
    /// Before the stream is masked: what the held files show to be secrets, so that the
    /// stream's copies of them are covered.
    fn note(&self, masker: &mut Masker) {
        for (_, bytes) in self.held.iter().flatten() {
            if std::str::from_utf8(bytes).is_ok() {
                masker.note(bytes);
            }
        }
    }

    /// After it is: cover and write the held files, and give their records the names they got.
    fn write_held(&mut self, masker: &mut Masker, jsonl: String) -> String {
        let held = self.held.as_mut().map(std::mem::take).unwrap_or_default();
        if held.is_empty() {
            return jsonl;
        }
        let hrefs: Vec<Option<String>> = held
            .into_iter()
            .map(|(name, mut bytes)| {
                let text = std::str::from_utf8(&bytes).is_ok();
                let found = if text { masker.message(&mut bytes) } else { 0 };
                // A covered character of a name is `_`, and the record links the covered name.
                let mut covered = name.clone();
                masker.name(&mut covered);
                let name: String = covered
                    .chars()
                    .zip(name.chars())
                    .map(|(now, was)| if now == was { was } else { '_' })
                    .collect();
                // A file that could not be written has a null href: no link, to the page.
                let href = self.write(name, &bytes);
                if let Some(file) = href.as_deref().and_then(|h| h.strip_prefix("assets/")) {
                    self.secrets += found;
                    self.written.insert(file.into());
                    if !text {
                        self.as_they_are.push(file.to_string());
                    }
                }
                href
            })
            .collect();
        // The stand-ins, in one walk: `"att_href":"\u001f<n>"`, which only a record's own field
        // reads as, since a quote inside a string is escaped.
        let mut parts = jsonl.split("\"att_href\":\"\\u001f");
        let mut out = parts.next().unwrap_or_default().to_string();
        for part in parts {
            let (n, rest) = part.split_once('"').unwrap_or_default();
            let href = n.parse::<usize>().ok().and_then(|n| hrefs.get(n)?.as_ref());
            out.push_str("\"att_href\":");
            out.push_str(&serde_json::json!(href).to_string());
            out.push_str(rest);
        }
        out
    }

    /// What was covered in the files, which were left as they are, and how many files in
    /// `assets/` are not this run's, as an earlier dump's into the same folder are not. None of
    /// those is touched.
    fn report(&self) {
        if self.secrets > 0 {
            eprintln!("masked {} secret(s) in assets/", self.secrets);
        }
        if !self.as_they_are.is_empty() {
            eprintln!(
                "not masked in assets/, since masking covers text alone: {} file(s): {}",
                self.as_they_are.len(),
                self.as_they_are.join(", ")
            );
        }
        if self.held.is_some() {
            let others = std::fs::read_dir(&self.dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| !entry.path().is_dir())
                .filter(|entry| !self.written.contains(&entry.file_name()))
                .count();
            if others > 0 {
                eprintln!(
                    "assets/ also holds {others} file(s) that this run did not write; \
                     they are left as they are"
                );
            }
        }
    }
}

/// The store a dumped page keeps its state in: memory under `--no-storage` (#s124).
fn page_store(args: &Args) -> PageStore {
    if args.no_storage {
        PageStore::Memory
    } else {
        PageStore::Browser
    }
}

/// Entry point for `--dump-html`. Writes a shareable file → no reveal-in-Finder
/// path links (their absolute `file://` paths don't resolve on another machine).
pub fn dump_html(args: &Args, path: &Path) -> Result<()> {
    let agent = discover::detect_agent(path);
    let fold = args.page_fold_policy();
    let reveal = false;
    let (jsonl, mut turns) = build_stream(agent, path, &fold, reveal)?;
    let mut masker = Masker::default();
    let jsonl = masked(args, &mut masker, jsonl);
    // The page title identifies the session in a browser tab; files are named by session id.
    let mut title = display_title(agent, path);
    if args.mask_secrets {
        for turn in &mut turns {
            masker.short(&mut turn.label);
        }
        masker.short(&mut title);
    }

    // `--dump-html -` streams the page to stdout (pipes / tests); never live.
    let stem = match args.dump_html.as_ref().and_then(|o| o.as_deref()) {
        Some("-") => {
            print!(
                "{}",
                build_html(&title, &jsonl, &turns, None, page_store(args))
            );
            return Ok(());
        }
        Some(s) => s.to_string(),
        None => crate::sys::deduce_stem(path, None),
    };

    // A dump is a SNAPSHOT — one self-contained file, no companion, no follower. Watching a
    // session is `--html`, which serves the same content live over the pull protocol and gets
    // the durable cache with it; the companion-file variant was a second, uncached way to do
    // the same thing.
    let html_path = format!("{stem}.html");
    std::fs::write(
        &html_path,
        build_html(&title, &jsonl, &turns, None, page_store(args)),
    )
    .with_context(|| format!("write {html_path}"))?;
    eprintln!("wrote {html_path}");
    println!("{stem}");
    Ok(())
}

/// Parse ONE agent's source transcript (NOT the whole tree) into its stream jsonl: the
/// `meta` line + one line per block, cross-linked to its direct children via `child:`.
/// The single generator both paths share — the offline dump (eager over every source) and
/// the live server (lazy, one source per *requested* agent) — so a live tailer re-parses
/// only the ONE agent being viewed, not the tree. Returns the jsonl + the direct child
/// refs (to register/queue). `cwd` is the session cwd (shared by every agent).
fn agent_stream(
    agent: Agent,
    fold: &FoldPolicy,
    cwd: &str,
    reveal: bool,
    info: &AgentInfo,
    assets: Option<&mut AssetSink>,
) -> Result<(String, Vec<ChildRef>)> {
    // Parse via the canonical `parse_session_as` — the same entry `build_stream` uses, so both
    // HTML paths go through one place. `cwd` stays the caller-supplied session cwd (every agent
    // in a tree shares the root's, which a sub-agent transcript may not itself record).
    let s = crate::parse_session_as(agent, &info.source)
        .with_context(|| format!("read transcript {}", info.source.display()))?;
    let blocks = s.blocks();
    // The task panel's state (#15): op-log from the transcript, overlaid by the live
    // task files when they still exist — so an offline dump carries the task state.
    let tasks = crate::discover::session_task_view(agent, &info.source, &s.tasks);
    let (jsonl, mut children) = render_agent_stream(
        agent,
        fold,
        cwd,
        reveal,
        info,
        &blocks,
        &s.user_times,
        &s.turn_durations,
        &s.answer_readings,
        &s.metrics,
        &tasks,
        assets,
    );
    for child in &mut children {
        child.source = s
            .sub_agents
            .get(&child.id)
            .and_then(|meta| meta.transcript.clone());
    }
    Ok((jsonl, children))
}

/// `--dump-all-html`: write an offline **directory bundle** — a shared `index.html` shell
/// plus one `<id>.jsonl` per agent reachable from the root, cross-linked via `child:` so
/// the whole tree is navigable offline. Serve the dir with any static file server.
///
/// **Completeness contract (#64):** every EMBEDDED, non-inline-rendered object in the
/// transcripts — prompt images, tool-result images, `file` attachments,
/// `plan_file_reference` plans, ExitPlanMode plans (any `AttachmentContent::Deferred`)
/// — materializes into `assets/` with an `att_href` link on its record (pinned by
/// `bundle_materializes_every_embedded_object`). Path-only attachments (e.g.
/// `edited_text_file`) carry no embedded bytes — nothing to dump. The portable
/// single-file `--dump-html` deliberately stays name-only (no embedded objects).
///
/// Unlike
/// the lazy served path, this walks EVERY reachable agent eagerly (blocking is fine for a
/// one-shot export) and materializes embedded attachments into `assets/`.
pub fn dump_all_html(args: &Args, path: &Path) -> Result<()> {
    let agent = discover::detect_agent(path);
    let fold = args.page_fold_policy();
    let out_dir = match args.dump_all_html.as_ref().and_then(|o| o.as_deref()) {
        Some(s) => std::path::PathBuf::from(s),
        None => std::path::PathBuf::from(crate::sys::deduce_stem(path, None)),
    };
    std::fs::create_dir_all(&out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let cwd = discover::first_cwd(path)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let title = display_title(agent, path);
    let root_id = session_id(path);
    let mut sink = AssetSink::new(&out_dir).with_context(|| "create assets dir")?;
    sink.held = args.mask_secrets.then(Vec::new);

    // BFS over sources from the root; each agent's stream is parsed from its OWN source,
    // its direct children discovered and queued (grandchildren surface when a child runs).
    let mut queue = std::collections::VecDeque::from([AgentInfo {
        id: root_id.clone(),
        source: path.to_path_buf(),
        title: title.clone(),
        agent_type: String::new(),
        ancestors: Vec::new(),
    }]);
    let mut seen = std::collections::HashSet::new();
    let mut count = 0usize;
    let mut has_mermaid = false;
    let mut masker = Masker::default();
    while let Some(info) = queue.pop_front() {
        if !seen.insert(info.id.clone()) || !info.source.exists() {
            continue;
        }
        let (jsonl, children) = agent_stream(agent, &fold, &cwd, false, &info, Some(&mut sink))?;
        has_mermaid |= super::mermaid::contains_diagram(&jsonl);
        sink.note(&mut masker);
        let jsonl = masked(args, &mut masker, jsonl);
        let jsonl = sink.write_held(&mut masker, jsonl);
        std::fs::write(
            out_dir.join(format!("{}.jsonl", info.id)),
            format!("{jsonl}\n"),
        )
        .with_context(|| format!("write stream {}", info.id))?;
        count += 1;
        for c in children {
            if let Some(ci) = child_info(agent, path, &info, c) {
                queue.push_back(ci);
            }
        }
    }
    let mut shell_title = title;
    if args.mask_secrets {
        masker.short(&mut shell_title);
    }
    std::fs::write(
        out_dir.join("index.html"),
        build_bundle_shell(&shell_title, &root_id, has_mermaid, page_store(args)),
    )
    .with_context(|| "write index.html")?;

    sink.report();
    eprintln!(
        "wrote {} — {count} agent stream(s) + index.html",
        out_dir.display()
    );
    eprintln!(
        "  serve it:  (cd {} && python3 -m http.server)  then open http://localhost:8000/",
        out_dir.display()
    );
    println!("{}", out_dir.display());
    Ok(())
}
