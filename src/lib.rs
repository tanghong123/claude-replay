//! agent-replay library — the thin assembly crate for the `agent-replay` viewer and the
//! `agent-jdi` supervisor binaries.
//!
//! The layers live in sibling crates (#71): `claude-replay-core` (parser/replay engine),
//! `claude-replay-present` (cache + shared presentation helpers + `Args`),
//! `claude-replay-tui` and `claude-replay-html` (the two frontends). This crate re-exports
//! them under their long-standing module paths (so `claude_replay::model`,
//! `claude_replay::tui::app`, … keep working), owns the CLI entry point, and hosts `jdi`.

mod dump_cache;
pub mod jdi;

pub use claude_replay_html::html_export;
pub use claude_replay_tui as tui;

pub use claude_replay_core::{
    claude_discover, codex_discover, diff, discover, engine, fold, follow, metrics, model,
    parse_session_as, parse_session_enriched_as, summary, Agent, Transcript,
};
pub use claude_replay_present::{cache, highlight, present, sys, Args, SessionCache};

use anyhow::Result;
use clap::Parser;

/// Entry point for the `agent-replay` viewer binary.
pub fn run_viewer() -> Result<()> {
    let args = Args::parse();
    // Take back what dead runs left behind (#165), on EVERY invocation — the frontends each do
    // this when they build a cache, which leaves the `--dump*` modes never reclaiming anything.
    // A machine used only for dumps would keep the leftovers forever, and those are exactly the
    // ones nobody is watching.
    sys::reclaim();
    // #s272: this Mac's key for the relayed messages a session holds, read where aries-inbox keeps
    // it; the fold itself reads no files.
    claude_replay_core::claude_inbox::install_key_source(
        claude_replay_core::claude_inbox::key_from_state_dir,
    );
    // #s754: and for the agent-accounts notices, read where agent-accounts keeps it.
    claude_replay_core::claude_notice::install_key_source(
        claude_replay_core::claude_notice::key_from_state_dir,
    );
    // The two flags `--unknown` shares (#276) each go with either of two others, which clap's own
    // `requires` cannot say — so they are refused here, before anything runs, rather than ignored.
    anyhow::ensure!(
        !args.json || args.dump.is_some() || args.unknown || args.field_coverage,
        "--json goes with --dump, --unknown or --field-coverage"
    );
    anyhow::ensure!(
        !args.cache || (args.dump.is_some() && args.json),
        "--cache goes with --dump --json (the viewer and --html use the cache unless --no-cache)"
    );
    anyhow::ensure!(
        args.since.is_none() || args.all || args.unknown || args.field_coverage,
        "--since goes with --paths --all, --unknown or --field-coverage"
    );
    // `--paths`: not a viewer at all — a shell-out entry to the `discover` path vocabulary
    // (for tools that can't link the crate, e.g. a Python collector). Resolve the same way the
    // viewer does, print the directory facts as JSON, and exit.
    if args.paths {
        return print_session_paths(&args);
    }
    // `--unknown`: parse and report what the adapters dropped because they did not know about
    // it (#264), then exit. Also not a viewer.
    if args.unknown {
        return print_unknown_shapes(&args);
    }
    // `--field-coverage` (#363): the known fields' fill rates, the other half of "did the format
    // move". Also not a viewer.
    if args.field_coverage {
        return print_field_coverage(&args);
    }

    // `--html`: open a browser instead of the TUI, but with the SAME session
    // selection as the terminal viewer — an explicit id/path or `--latest` resolves
    // directly (cwd-scoped for `--latest`); otherwise show the picker (like a bare
    // `-f`), so `-f --html` prompts when this dir has several sessions.
    if args.html {
        if args.target.is_some() || args.latest {
            let path = discover::resolve_any(args.agent, args.target.as_deref(), args.latest)?;
            return html_export::serve(&args, &path);
        }
        // No explicit target: the picker chooses. With SEVERAL matches, serve them ALL at
        // once and stay on the picker — each pick opens that session's browser tab while
        // the list remains, so there is a way back (the TUI has always had one). A single
        // match keeps the original direct-serve path untouched.
        let cands = discover::candidates_all(args.agent);
        if cands.is_empty() {
            anyhow::bail!("no transcripts found for any agent in this directory");
        }
        if cands.len() == 1 {
            return html_export::serve(&args, &cands[0].path);
        }
        let paths: Vec<std::path::PathBuf> = cands.iter().map(|c| c.path.clone()).collect();
        let server = html_export::start_server(&args, &paths)?;
        let by_path: std::collections::HashMap<_, _> = paths
            .iter()
            .cloned()
            .zip(server.root_ids.iter().cloned())
            .collect();
        let status = format!(
            "serving {} sessions at 127.0.0.1:{} — Enter/click opens a tab, Esc quits",
            server.root_ids.len(),
            server.port
        );
        tui::app::pick_session_loop(cands, &status, &mut |path| {
            if let Some(sid) = by_path.get(path) {
                server.open(sid);
            }
        })?;
        return Ok(());
    }
    // No id/path/--latest and not dumping → interactive picker ↔ viewer flow. The
    // picker merges sessions from every agent (filtered by --agent) for this dir.
    if args.target.is_none()
        && !args.latest
        && args.dump.is_none()
        && args.dump_html.is_none()
        && args.dump_all_html.is_none()
    {
        return tui::app::run_interactive(&args);
    }
    // Explicit path / session id / --latest: resolve across agents (honoring the
    // --agent filter). The agent for each opened file is auto-detected downstream.
    let path = discover::resolve_any(args.agent, args.target.as_deref(), args.latest)?;
    if args.dump_all_html.is_some() {
        html_export::dump_all_html(&args, &path)
    } else if args.dump_html.is_some() {
        html_export::dump_html(&args, &path)
    } else if args.dump.is_some() {
        if args.json {
            dump_json(&args, &path)
        } else {
            tui::app::dump(&args, &path)
        }
    } else {
        tui::app::run(&args, &path)
    }
}

/// `--dump --json` (#34): emit the structured block stream and exit — the CONTENT half of
/// the shell-out vocabulary (`--paths --all` is the discovery half). One JSON object per
/// block from the same normalized stream the text dump renders; the emission itself lives
/// in [`claude_replay_core::block_json`] beside the vocabulary it projects. `--dump -`
/// streams to stdout; with a stem (given or deduced), writes `<stem>.json` and prints the
/// stem last for scripting, mirroring the text dump's contract.
///
/// With `--cache` (#10) the same bytes come from the session's durable entry when it has one,
/// and the fold starts where the last cached dump stopped (see [`dump_cache`]).
fn dump_json(args: &Args, path: &std::path::Path) -> Result<()> {
    let agent = claude_replay_core::discover::detect_agent(path);
    // No cache home at all is a fact about the machine, not an error: the plain dump.
    let root = args.cache.then(cache::admit::default_root).flatten();
    let write = |out: &mut dyn std::io::Write| -> Result<()> {
        match &root {
            Some(root) => dump_cache::write_cached(root, agent, path, out).map(|_| ()),
            None => dump_cache::write_plain(agent, path, out),
        }
    };
    match args.dump.as_ref().and_then(|o| o.as_deref()) {
        Some("-") => {
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            write(&mut out)?;
            std::io::Write::flush(&mut out)?;
        }
        stem => {
            let stem = match stem {
                Some(s) => s.to_string(),
                None => claude_replay_present::sys::deduce_stem(path, None),
            };
            let mut f = Counted {
                inner: std::io::BufWriter::new(std::fs::File::create(format!("{stem}.json"))?),
                lines: 0,
            };
            write(&mut f)?;
            std::io::Write::flush(&mut f)?;
            eprintln!("wrote {stem}.json ({} blocks)", f.lines);
            println!("{stem}"); // last stdout line = the stem, for scripting
        }
    }
    Ok(())
}

/// A writer that counts the lines through it — the stem form's "(N blocks)": one line per
/// block, and a JSON string never holds a raw newline.
struct Counted<W> {
    inner: W,
    lines: usize,
}

impl<W: std::io::Write> std::io::Write for Counted<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.lines += buf[..n].iter().filter(|&&b| b == b'\n').count();
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The transcripts a format sweep reads, newest first (#276, #s370): every agent's MAIN sessions
/// and its SUB-AGENT transcripts, machine-wide. A shape only a sub-agent writes (a tool only
/// sub-agents call, a record a sub-agent harness writes) lives in no main session, and
/// `store_transcripts` leaves sub-agents out on purpose, since the viewer, the picker and the
/// monitor's index list sessions; the families that keep sub-agents apart list them through
/// `store_subagent_transcripts` (Claude Code, Qoder and the QoderWork family, #s373:
/// `<project>/<session>/subagents/`; Codex: a sub-agent rollout whose head names its parent). Measured 2026-11-05 on hong-devserver: 3 of
/// 6 `user.refusedMessageId` records and 4 of 8 `sandbox_instructions` attachments were in
/// sub-agents only, and a 2.1.310 shape had gone unreported for two weeks. A sub-agent's Claude
/// records carry the ROOT session's id, which is then a row's example, and opens the session
/// whose Agents pane holds it. `--since` keeps what changed inside the window, every file of it;
/// without one, the `newest` files of both kinds together, since the cap bounds how much is read.
fn sweep_transcripts(
    only: Option<claude_replay_core::Agent>,
    since: Option<&str>,
    newest: usize,
) -> anyhow::Result<Vec<discover::StoreEntry>> {
    let cutoff = since.map(window_cutoff).transpose()?;
    let mut all = discover::store_all(only);
    for a in claude_replay_core::adapters() {
        if only.is_some_and(|w| w != a.agent()) {
            continue;
        }
        for (path, _own, _parent) in a.store_subagent_transcripts() {
            // A file that vanished between the listing and the stat is skipped, as in `store_all`.
            let Ok(md) = std::fs::metadata(&path) else {
                continue;
            };
            let mtime = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            all.push(discover::StoreEntry {
                agent: a.agent(),
                path,
                mtime,
            });
        }
    }
    all.retain(|e| cutoff.is_none_or(|c| e.mtime >= c));
    all.sort_by(|x, y| {
        y.mtime
            .total_cmp(&x.mtime)
            .then_with(|| x.path.cmp(&y.path))
    });
    all.dedup_by(|x, y| x.path == y.path);
    if cutoff.is_none() {
        all.truncate(newest);
    }
    Ok(all)
}

/// `--unknown` (#264): parse transcripts and print every shape the adapters did not recognise.
///
/// Silence is the good answer — it means the format has not moved since the adapters' known
/// vocabulary was last taken. Anything printed is new, and each row says how often it has been
/// seen, which client version wrote the first one and which session to open.
///
/// With an explicit target, that session alone; otherwise the newest transcripts across every
/// agent's store. Parsing is the whole point — the reports come out of the adapters as they
/// work, so this is the same code path a reader exercises, not a second parser that could
/// disagree with it.
fn print_field_coverage(args: &Args) -> anyhow::Result<()> {
    use std::io::BufRead;
    /// How many of the newest transcripts a sweep with no window reads.
    const NEWEST: usize = 200;
    // With an explicit target, that transcript alone (#364: the version canary's one session,
    // read without touching the stores); otherwise the newest across every agent's store, its
    // sub-agents' transcripts included (#s370).
    let entries: Vec<(claude_replay_core::Agent, std::path::PathBuf)> =
        if args.target.is_some() || args.latest {
            let path = discover::resolve_any(args.agent, args.target.as_deref(), args.latest)?;
            vec![(discover::detect_agent(&path), path)]
        } else {
            sweep_transcripts(args.agent, args.since.as_deref(), NEWEST)?
                .into_iter()
                .map(|e| (e.agent, e.path))
                .collect()
        };
    let mut tally = claude_replay_core::coverage::Tally::default();
    let mut scanned = 0usize;
    for (agent, path) in entries {
        let e = (agent, path);
        let adapter = claude_replay_core::adapter(e.0);
        let fields = adapter.coverage_fields();
        if fields.is_empty() {
            continue;
        }
        // The JSONL, a compressed rollout decoded as it is read (#s383).
        let Ok(file) = claude_replay_core::source::stream(&e.1) else {
            continue;
        };
        scanned += 1;
        // Which comparison line this whole file belongs to (#s855), asked once: a file is one
        // engine's, and `None` is the one line every agent but Qwenwork answers.
        let line_name = adapter.coverage_line(&e.1);
        // The last version the file stated: Codex states it once, in its head.
        let mut version: Option<String> = None;
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if let Some(ver) = adapter.record_version(&v) {
                version = Some(ver);
            }
            tally.record_in_line(
                e.0.label(),
                line_name.as_deref(),
                version.as_deref(),
                fields,
                &v,
            );
        }
    }
    eprintln!("read {scanned} transcript(s)…");
    let rows = tally.rows();
    if args.json {
        for r in &rows {
            println!(
                "{}",
                serde_json::json!({
                    "agent": r.agent,
                    "version": r.version,
                    "field": r.field,
                    "records": r.records,
                    "present": r.present,
                    "rate": (r.rate() * 1000.0).round() / 1000.0,
                    "usual": r.usual.map(|u| (u * 1000.0).round() / 1000.0),
                    "dropped": r.dropped,
                })
            );
        }
        return Ok(());
    }
    // For a person, one row per agent, field and comparison LINE: the version judged (the newest
    // with enough records — rows come newest first within a line), its rate, and the usual rate
    // before it.
    //
    // Per LINE, not per (agent, field), because the NEWEST column names a version and across
    // lines there is no newest (#s855): the two strings come from different clients, which is
    // the whole reason the comparison is grouped. Deduping across them picked by map order and,
    // with no drop anywhere, showed the native line's 0.0% of 1,058 records while the mirrored
    // line's same field was written 45.4% of 4,246 — under a column headed NEWEST, naming a
    // version that was not the newest on the box. So a field that two clients of one agent both
    // write gets a row each, and the line is named beside the agent.
    let mut shown: Vec<&claude_replay_core::coverage::Row> = Vec::new();
    for r in &rows {
        let same = |s: &&claude_replay_core::coverage::Row| {
            s.agent == r.agent && s.field == r.field && s.line == r.line
        };
        match shown.iter().position(same) {
            None => shown.push(r),
            // A thin row gives way to a well-counted one, and that is the whole rule: within a
            // line the row this lands on is always the version JUDGED, since the judged one is
            // the newest with enough records and every row ahead of it is thin. So no "prefer
            // the dropped row" clause is needed here — at most one row of a line carries the
            // flag, and it is that one. Deduping across lines DID need such a clause, and got
            // the rest wrong anyway, which is why the key above holds the line.
            Some(i)
                if shown[i].records < claude_replay_core::coverage::MIN_RECORDS
                    && r.records >= claude_replay_core::coverage::MIN_RECORDS =>
            {
                shown[i] = r
            }
            Some(_) => {}
        }
    }
    // The AGENT column holds `agent/line` where a line is named, and its FLOOR is 18 only then,
    // 8 otherwise. Both floors are the widths this table printed before #s865; neither means the
    // column stays there, since a cell wider than its floor widens it.
    let named = shown.iter().any(|r| r.line.is_some());
    let who = |r: &claude_replay_core::coverage::Row| match &r.line {
        Some(line) => format!("{}/{line}", r.agent),
        None => r.agent.to_string(),
    };
    // Every left column is as wide as the rows actually SHOWN, floored at the width it printed
    // before, so a longer cell no longer pushes the columns after it out of line with its
    // neighbours' rows (#s865). TWO overflows are live, and mutating one width at a time says
    // which case catches each: NEWEST's 12 against an engine version of 21, the row the owner
    // met (`the_table_columns_line_up_for_a_box_with_two_engine_lines`); and, where no adapter
    // names a line, AGENT's 8 against `antigravity` at 11 and `qoderwork` at 9, which needs no
    // engine line at all (`…_for_a_box_whose_agents_are_named_differently`).
    //
    // FIELD's widening is the one a case cannot yet reach: the longest name declared is 43, of
    // 36 entries across the adapters' five `COVERAGE_FIELDS` blocks, 22 of them distinct. So
    // pinning that width back leaves every case green and only its FLOOR is held, which the pin
    // case does along with the other three — it compares the whole header byte for byte. The
    // 18 is likewise a guess that holds rather than a measurement: `qwenwork/opencode` is 17,
    // and `opencode` is the only line name `coverage_line_for` returns.
    //
    // Byte-identity holds exactly where every cell fits its floor, and is NOT universal: an
    // `antigravity` box's column goes from 8 to 11, because 8 never fitted the name — that box's
    // old output is the misaligned one. Reachable only since #s850 and #s851 of 2026-12-05 gave
    // that agent declared fields and `qoderwork` its 9, though the 8-wide column dates from #363:
    // old code, newly exposed, rather than a defect anyone lived with for long.
    let agent_w = shown
        .iter()
        .map(|r| who(r).chars().count())
        .max()
        .unwrap_or(0)
        .max(if named { 18 } else { 8 });
    let field_w = shown
        .iter()
        .map(|r| r.field.chars().count())
        .max()
        .unwrap_or(0)
        .max(46);
    let version_w = shown
        .iter()
        .map(|r| r.version.chars().count())
        .max()
        .unwrap_or(0)
        .max(12);
    println!(
        "{:<agent_w$} {:<field_w$} {:<version_w$} {:>8} {:>7} {:>7}",
        "AGENT", "FIELD", "NEWEST", "RECORDS", "RATE", "USUAL"
    );
    for r in &shown {
        println!(
            "{:<agent_w$} {:<field_w$} {:<version_w$} {:>8} {:>6.1}% {:>7}{}",
            who(r),
            r.field,
            r.version,
            r.records,
            r.rate() * 100.0,
            r.usual
                .map(|u| format!("{:.1}%", u * 100.0))
                .unwrap_or_else(|| "-".to_string()),
            if r.dropped { "  DROPPED" } else { "" }
        );
    }
    if !rows.iter().any(|r| r.dropped) {
        eprintln!("no field the newest version writes clearly less often than the ones before it");
    }
    Ok(())
}

fn print_unknown_shapes(args: &Args) -> anyhow::Result<()> {
    /// How many of the newest transcripts a sweep with no window parses.
    const NEWEST: usize = 200;
    // The per-record key census (#361) is this sweep's alone: an ordinary parse skips it. On
    // before the store is walked, which reports the files no reader can open (#s385).
    claude_replay_core::unknown::watch_keys(true);
    let paths: Vec<(claude_replay_core::Agent, std::path::PathBuf)> =
        if args.target.is_some() || args.latest {
            let path = discover::resolve_any(args.agent, args.target.as_deref(), args.latest)?;
            vec![(
                args.agent.unwrap_or_else(|| discover::detect_agent(&path)),
                path,
            )]
        } else {
            // Every agent's STORE, machine-wide (#276): the format moves under all of them, not
            // under the directory this happens to run from. `candidates_all` answered that question
            // — the viewer's, cwd-scoped — and from `/tmp` it swept nothing at all. `--since` trims
            // on mtime before a byte is read; without a window, the newest NEWEST. Sub-agent
            // transcripts are swept too (#s370).
            sweep_transcripts(args.agent, args.since.as_deref(), NEWEST)?
                .into_iter()
                .map(|e| (e.agent, e.path))
                .collect()
        };
    eprintln!("scanning {} transcript(s)…", paths.len());
    // The pricing half of "what the adapters did not know about" (#276): a model that produced
    // tokens and has no price in `pricing.json` — its cost is DROPPED, and the session's figure
    // becomes a lower bound. Keyed by family and model; the count is SESSIONS, so a session whose
    // sub-agents used the model too counts once (#s370): each transcript is keyed by the session
    // id it states (a Claude sub-agent states its root's), else by its own path.
    type Sessions = (std::collections::BTreeSet<String>, Option<String>);
    let mut unpriced: std::collections::BTreeMap<(&'static str, String), Sessions> =
        std::collections::BTreeMap::new();
    for (agent, path) in &paths {
        // A transcript that will not parse says nothing about the FORMAT moving, and one bad
        // file must not stop the sweep that would have found the thing we are looking for. A
        // compressed one that does not decode is a file the store holds and no reader can open,
        // though (#s385): that is reported.
        claude_replay_core::unknown::reading(Some(path));
        let session = match claude_replay_core::parse_session_as(*agent, path) {
            Ok(session) => session,
            Err(e) => {
                let undecodable = matches!(
                    e.kind(),
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof
                );
                if undecodable && claude_replay_core::source::is_compressed(path) {
                    claude_replay_core::unknown::note(
                        agent.label(),
                        claude_replay_core::unknown::Where::StoreUnread,
                        ".jsonl.zst (does not decode)",
                        None,
                        Some(&path.display().to_string()),
                    );
                }
                continue;
            }
        };
        // Every model with tokens is asked, not only those of a session whose cost is a lower
        // bound (#s1099): a model the agent priced in its own credits leaves no `≥`, yet the
        // catalog still has no price for it, and that is what this row reports.
        for (model, t) in &session.metrics.per_model {
            let tokens = t.input + t.cache_creation + t.cache_read + t.output;
            let priced = claude_replay_core::metrics::estimate_price(
                &claude_replay_core::metrics::ModelContext::new(model.as_str()),
                t.input,
                t.cache_creation,
                t.cache_read,
                t.output,
            )
            .is_some();
            // A model the agent says no catalog can price (a routing key, #s671) is no news.
            if tokens == 0
                || priced
                || claude_replay_core::adapter(session.agent).deliberately_unpriced(model)
            {
                continue;
            }
            let sid = discover::session_id(path);
            let key = sid.clone().unwrap_or_else(|| path.display().to_string());
            let name =
                if session.agent == claude_replay_core::Agent::ANTIGRAVITY && model.is_empty() {
                    "(no model)".to_owned()
                } else {
                    model.clone()
                };
            unpriced
                .entry((session.agent.label(), name))
                .or_insert_with(|| (Default::default(), sid))
                .0
                .insert(key);
        }
    }
    claude_replay_core::unknown::reading(None);
    let seen = claude_replay_core::unknown::snapshot();
    if args.json {
        // One object per shape, for a job to read — and silence on stdout when nothing is new.
        for s in &seen {
            println!(
                "{}",
                serde_json::json!({
                    "agent": s.agent,
                    "count": s.count,
                    "where": s.at.as_str(),
                    "name": s.name,
                    "version": s.version,
                    "example": s.example,
                })
            );
        }
        for ((agent, model), (sessions, example)) in &unpriced {
            println!(
                "{}",
                serde_json::json!({
                    "agent": agent,
                    "count": sessions.len(),
                    "where": "model.unpriced",
                    "name": model,
                    "version": null,
                    "example": example,
                })
            );
        }
        return Ok(());
    }
    if seen.is_empty() && unpriced.is_empty() {
        println!("nothing unrecognised in {} transcript(s).", paths.len());
        return Ok(());
    }
    // The rows as a person reads them: count, agent, where, name, version, example.
    let rows: Vec<(u64, &str, &str, &str, &str, &str)> = seen
        .iter()
        .map(|s| {
            (
                s.count,
                s.agent,
                s.at.as_str(),
                s.name.as_str(),
                s.version.as_deref().unwrap_or("-"),
                s.example.as_deref().unwrap_or("-"),
            )
        })
        .chain(
            unpriced
                .iter()
                .map(|((agent, model), (sessions, example))| {
                    (
                        sessions.len() as u64,
                        *agent,
                        "model.unpriced",
                        model.as_str(),
                        "-",
                        example.as_deref().unwrap_or("-"),
                    )
                }),
        )
        .collect();
    // Each left column a cell can overflow is as wide as the rows shown, floored at the width it
    // printed before (#s875, as `--field-coverage`'s table since #s865), so a box whose cells fit
    // prints what it always did. Three overflow: `antigravity` is 11 against an agent column of
    // 10, that adapter's names run to 46 against 28, and a Qwenwork opencode mirror carries its
    // engine's version, 21 against 10. WHERE stays 18: its words are a closed set, the longest
    // `toolUseResult.key` at 17. The floors also keep each header word inside its column, which
    // a column of `-` (every version on an Antigravity box) would otherwise be narrower than.
    let agent_w = rows
        .iter()
        .map(|r| r.1.chars().count())
        .max()
        .unwrap_or(0)
        .max(10);
    let name_w = rows
        .iter()
        .map(|r| r.3.chars().count())
        .max()
        .unwrap_or(0)
        .max(28);
    let version_w = rows
        .iter()
        .map(|r| r.4.chars().count())
        .max()
        .unwrap_or(0)
        .max(10);
    println!(
        "{:>8}  {:<agent_w$} {:<18} {:<name_w$} {:<version_w$} example",
        "count", "agent", "where", "name", "version"
    );
    for (count, agent, at, name, version, example) in &rows {
        println!(
            "{:>8}  {:<agent_w$} {:<18} {:<name_w$} {:<version_w$} {}",
            count, agent, at, name, version, example
        );
    }
    Ok(())
}

/// `--paths`: emit the session's directory facts as one JSON object and exit. The stable
/// shell-out contract for a non-Rust consumer (whid's Python collector) — every value comes
/// straight from a `discover` function so there is one implementation of the store-dir decode
/// and the repo-root walk, not a re-implementation per language. Each field is `null` when the
/// corresponding function returns `None`. See [`discover`] for the semantics of each.
fn print_session_paths(args: &Args) -> Result<()> {
    // `--all`: the machine-wide sweep. The store registry decides what exists; `--since`
    // trims it by mtime BEFORE any transcript is opened, because the per-file facts below
    // each open it — `latest_cwd` reads its end (#10), and a Codex rollout, whose cwd is
    // recorded only in its head, the whole of it.
    if args.all {
        let cutoff = match args.since.as_deref() {
            Some(w) => Some(window_cutoff(w)?),
            None => None,
        };
        let rows: Vec<serde_json::Value> = discover::store_all(args.agent)
            .into_iter()
            .filter(|e| cutoff.is_none_or(|c| e.mtime >= c))
            .map(|e| session_paths_json(&e.path, Some(e.agent), Some(e.mtime)))
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    let path = discover::resolve_any(args.agent, args.target.as_deref(), args.latest)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&session_paths_json(&path, args.agent, None))?
    );
    Ok(())
}

/// `90m` / `24h` / `7d` → the epoch-second cutoff that window starts at.
fn window_cutoff(w: &str) -> Result<f64> {
    let (n, unit) = w.split_at(w.len().saturating_sub(1));
    let secs: f64 = match unit {
        "m" => 60.0,
        "h" => 3600.0,
        "d" => 86400.0,
        _ => anyhow::bail!("--since takes a window like 90m, 24h or 7d (got {w:?})"),
    };
    // Unsigned integer on purpose: `-1d` would parse as a f64 and put the cutoff in the
    // FUTURE, filtering everything out with no error — the worst failure a sweep can have,
    // because an empty result looks like an answer. Same for `inf`/`NaN`.
    let n: u64 = n
        .parse()
        .map_err(|_| anyhow::anyhow!("--since takes a window like 90m, 24h or 7d (got {w:?})"))?;
    let n = n as f64;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    Ok(now - n * secs)
}

/// The `--paths` JSON object for one transcript — split from the printing so the contract can be
/// asserted without a subprocess. Every field comes straight from a `discover` function.
///
/// One shape for both forms (single target and `--all`), so a consumer parses one object: the
/// sweep supplies `agent`/`mtime` from the store entry it already holds, and the single form
/// detects the agent when the caller did not name one. `session_key` is the canonical GROUP
/// identity from [`discover::session_key_from`] — the exact string a hide list stores, so a
/// consumer tests ONE string instead of probing `p:<cwd>` or `p:<repo_root>` and hoping.
///
/// Deliberately NOT emitted: whether the session is hidden. The hide list belongs to
/// claude-monitor; a verdict here would make the viewer a reader of another tool's state, and
/// a consumer that keeps its own list would get two answers. We emit the key it tests.
fn session_paths_json(
    path: &std::path::Path,
    agent: Option<Agent>,
    mtime: Option<f64>,
) -> serde_json::Value {
    let show = |o: Option<std::path::PathBuf>| o.map(|p| p.display().to_string());
    let agent = agent.unwrap_or_else(|| discover::detect_agent(path));
    let project_path = discover::project_path_for(agent, path);
    let repo_root = project_path.clone().map(discover::repo_root_from);
    let key = discover::session_key_from(agent, repo_root.as_deref(), project_path.as_deref());
    serde_json::json!({
        "path": path.display().to_string(),
        "agent": agent.label(),
        "mtime": mtime,
        "session_id": discover::session_id(path),
        "first_cwd": show(discover::first_cwd(path)),
        "latest_cwd": show(discover::latest_cwd(path)),
        "project_path": show(project_path),
        "repo_root": show(repo_root),
        "session_key": key.key,
        "key_kind": match key.kind {
            discover::SessionKeyKind::Project => "project",
            discover::SessionKeyKind::Agent => "agent",
        },
        "label": key.label,
    })
}

#[cfg(test)]
mod paths_tests {
    use super::*;

    /// `--paths` reports each `discover` fact under a stable key (the shell-out contract for a
    /// non-Rust consumer). A transcript sitting in a real repo resolves all five to that repo.
    #[test]
    fn session_paths_json_reports_the_discover_facts() {
        let pid = std::process::id();
        let base = std::env::temp_dir().join(format!("crpaths{pid}"));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let t = repo.join("s.jsonl");
        std::fs::write(
            &t,
            format!(
                "{{\"type\":\"user\",\"cwd\":\"{}\",\"sessionId\":\"sid1\"}}\n",
                repo.display()
            ),
        )
        .unwrap();

        let v = session_paths_json(&t, None, None);
        let repo_s = repo.display().to_string();
        assert_eq!(v["path"], t.display().to_string());
        assert_eq!(v["session_id"], "sid1");
        assert_eq!(v["first_cwd"], repo_s);
        assert_eq!(v["latest_cwd"], repo_s);
        assert_eq!(v["project_path"], repo_s);
        assert_eq!(v["repo_root"], repo_s);
        // The sweep's extra facts ride the SAME object, so a consumer parses one shape.
        // `session_key` is the canonical hide/group identity — one string to test, not a
        // `p:<cwd>`-or-`p:<repo_root>` guess.
        assert_eq!(v["agent"], "claude", "detected when the caller names none");
        assert_eq!(v["session_key"], format!("p:{repo_s}"));
        assert_eq!(v["key_kind"], "project");
        assert_eq!(v["label"], "repo");
        assert!(
            v["mtime"].is_null(),
            "no mtime unless the sweep supplied one"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    /// A non-workspace-anchored agent (QoderWork, whose cwd is noise) keys by AGENT, not
    /// project — the rule lives in `discover::session_key_from`, and `--paths` must report
    /// it rather than assuming every session groups by directory.
    #[test]
    fn session_key_follows_the_agent_anchoring_rule() {
        let pid = std::process::id();
        let base = std::env::temp_dir().join(format!("crpathskey{pid}"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let t = base.join("s.jsonl");
        std::fs::write(&t, "{\"type\":\"user\",\"sessionId\":\"sid2\"}\n").unwrap();

        let v = session_paths_json(&t, Some(Agent::QODERWORK), Some(1.5));
        assert_eq!(v["agent"], "qoderwork");
        assert_eq!(v["key_kind"], "agent");
        assert_eq!(v["session_key"], "a:qoderwork");
        assert_eq!(v["mtime"], 1.5, "the sweep's mtime rides through");

        let _ = std::fs::remove_dir_all(&base);
    }

    /// `--since` is a window back from now, and anything else is a clean error rather than a
    /// silently-empty sweep.
    #[test]
    fn window_cutoff_parses_the_three_units_and_rejects_the_rest() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let approx = |got: f64, want_back: f64| (now - got - want_back).abs() < 5.0;
        assert!(approx(window_cutoff("90m").unwrap(), 5400.0));
        assert!(approx(window_cutoff("24h").unwrap(), 86400.0));
        assert!(approx(window_cutoff("7d").unwrap(), 604800.0));
        for bad in ["7", "d", "7w", "", "abcd", "-1d"] {
            assert!(window_cutoff(bad).is_err(), "{bad:?} should not parse");
        }
    }
}
