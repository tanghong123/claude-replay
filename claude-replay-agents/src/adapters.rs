//! The three built-in adapters — each an `impl TranscriptAdapter` over its family's
//! `model`/`metrics`/`discover` modules — plus [`REGISTRY`], the slice a facade (or a
//! third party composing its own) hands to the engine's dispatching entry points.

use crate::agents;
use claude_replay_engine::adapter::{MetricsAccumulator, SniffClaim, TranscriptAdapter};
use claude_replay_engine::discover::Candidate;
use claude_replay_engine::metrics::Metrics;
use claude_replay_engine::model::Block;
use claude_replay_engine::seam::{Message, Shaping};
use claude_replay_engine::Agent;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Every built-in adapter, in the stable order detection iterates. Qoder and QoderWork
/// write IN-BAND IDENTICAL transcripts (both open with the same keyed `runtime-config`
/// head — verified against real stores, #20), so no sniff can tell them apart: Qoder is
/// attributed by store provenance (`store_contains`, consulted before any sniff), and the
/// shared head stays QoderWork's sniff signature for out-of-store files.
pub static REGISTRY: &[&'static dyn TranscriptAdapter] = &[
    &ClaudeAdapter,
    &CodexAdapter,
    &QoderAdapter,
    &QoderWorkAdapter,
    &QwenworkAdapter,
    &AntigravityAdapter,
];

impl MetricsAccumulator for agents::claude::metrics::MetricsAcc {
    fn push(&mut self, v: &Value) {
        agents::claude::metrics::MetricsAcc::push(self, v)
    }
    /// Counts nothing; an unread line leaves the next answer's request time unknown (#s341).
    fn malformed_line(&mut self) {
        agents::claude::metrics::MetricsAcc::malformed_line(self)
    }
    /// The class of a request to a model priced by prompt length (#s56).
    fn request_pricing(&self) -> Option<claude_replay_engine::seam::RequestPricing> {
        agents::claude::metrics::MetricsAcc::request_pricing(self)
    }
    /// The API call (`message.id/requestId`) — shared by the Qoder family, whose records
    /// carry the same ids.
    fn usage_id(&self) -> Option<String> {
        agents::claude::metrics::MetricsAcc::usage_id(self)
    }
    /// An API call, whose usage only grows across its lines (#316).
    fn usage_kind(&self) -> Option<claude_replay_engine::seam::UsageKind> {
        Some(claude_replay_engine::seam::UsageKind::Call)
    }
    /// Per-push `(model, micro_credits)` for a credit-billed push (Qoder / QoderWork),
    /// cleared on every push and never persisted in `state()`.
    fn push_credits(&self) -> Option<(&str, u64)> {
        agents::claude::metrics::MetricsAcc::push_credits(self)
    }
    /// Each answer timed by its `message.id` (#s341).
    fn answer(&self) -> Option<claude_replay_engine::seam::AnswerTiming> {
        agents::claude::metrics::MetricsAcc::answer(self)
    }
    fn open_answer(&self) -> Option<claude_replay_engine::seam::AnswerTiming> {
        agents::claude::metrics::MetricsAcc::open_answer(self)
    }
    fn bump_extra(&mut self, key: &str, n: u64) {
        self.bump(key, n)
    }
    fn finish(&self) -> Metrics {
        self.clone().finish()
    }
    /// #96 §7: the resumable form. Both agents hold the same shape — per-model counters, an
    /// `extra` bag and a span — so the seam is agent-agnostic even though the two REPORT
    /// differently (Claude increments, Codex running totals), which each `push` normalises.
    fn totals(&self) -> claude_replay_engine::seam::MetricsTotals {
        agents::claude::metrics::MetricsAcc::totals(self)
    }
    /// Overridden (not the totals-only default) so the repeat-collapsing guard survives a
    /// mid-file resume — see `MetricsAcc::state`.
    fn state(&self) -> Value {
        agents::claude::metrics::MetricsAcc::state(self)
    }
    fn restore(&mut self, state: &Value) {
        agents::claude::metrics::MetricsAcc::restore(self, state)
    }
    fn reseed(
        &mut self,
        tokens: std::collections::BTreeMap<String, claude_replay_engine::seam::TokenCounts>,
        extra: std::collections::BTreeMap<String, u64>,
        span: Option<(f64, f64)>,
    ) {
        agents::claude::metrics::MetricsAcc::reseed(self, tokens, extra, span)
    }
}
impl MetricsAccumulator for agents::codex::metrics::CodexMetricsAcc {
    fn request_pricing(&self) -> Option<claude_replay_engine::seam::RequestPricing> {
        self.request_pricing
    }
    /// The running counter's reading (Codex names no request).
    fn usage_id(&self) -> Option<String> {
        self.usage_id.clone()
    }
    /// A reading of the cumulative counter, whose delta a rewrite can change (#316).
    fn usage_kind(&self) -> Option<claude_replay_engine::seam::UsageKind> {
        Some(claude_replay_engine::seam::UsageKind::CounterReading)
    }
    /// One answer per reading that moved the counter, timed from the rollout's items (#s341).
    /// None is ever open: an answer's count comes with its reading.
    fn answer(&self) -> Option<claude_replay_engine::seam::AnswerTiming> {
        self.answer.clone()
    }
    fn push(&mut self, v: &Value) {
        agents::codex::metrics::CodexMetricsAcc::push(self, v)
    }
    fn bump_extra(&mut self, key: &str, n: u64) {
        self.bump(key, n)
    }
    fn malformed_line(&mut self) {
        agents::codex::metrics::CodexMetricsAcc::malformed_line(self)
    }
    fn state(&self) -> Value {
        agents::codex::metrics::CodexMetricsAcc::state(self)
    }
    fn restore(&mut self, state: &Value) {
        agents::codex::metrics::CodexMetricsAcc::restore(self, state)
    }
    fn finish(&self) -> Metrics {
        self.clone().finish()
    }
    /// #96 §7: the resumable form. Both agents hold the same shape — per-model counters, an
    /// `extra` bag and a span — so the seam is agent-agnostic even though the two REPORT
    /// differently (Claude increments, Codex running totals), which each `push` normalises.
    fn totals(&self) -> claude_replay_engine::seam::MetricsTotals {
        agents::codex::metrics::CodexMetricsAcc::totals(self)
    }
    fn reseed(
        &mut self,
        tokens: std::collections::BTreeMap<String, claude_replay_engine::seam::TokenCounts>,
        extra: std::collections::BTreeMap<String, u64>,
        span: Option<(f64, f64)>,
    ) {
        agents::codex::metrics::CodexMetricsAcc::reseed(self, tokens, extra, span)
    }
}

/// Claude adapter — delegates to the `claude_model` / `claude_discover` implementations.
pub struct ClaudeAdapter;
impl TranscriptAdapter for ClaudeAdapter {
    fn store_transcripts(&self) -> Vec<std::path::PathBuf> {
        crate::agents::claude::discover::store_transcripts_in(
            &crate::agents::claude::discover::projects_dir(),
        )
    }
    fn store_transcripts_in(&self, root: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
        Some(crate::agents::claude::discover::store_transcripts_in(root))
    }
    fn store_subagent_transcripts(&self) -> Vec<(std::path::PathBuf, String, String)> {
        crate::agents::claude::discover::subagent_transcripts_in(
            &crate::agents::claude::discover::projects_dir(),
        )
    }

    fn agent(&self) -> Agent {
        Agent::CLAUDE
    }
    fn sniff(&self, head: &Value) -> SniffClaim {
        // Claude-format lines (sessionId/message) are only a CAN-PARSE claim: derived
        // agents (QoderWork) share the body format and OWN their distinctive heads,
        // which outranks this — no per-agent carve-outs needed here (#59).
        if head.get("sessionId").is_some() || head.get("message").is_some() {
            SniffClaim::CanParse
        } else {
            SniffClaim::No
        }
    }
    fn enrich(&self, path: &Path, blocks: &mut [Block]) {
        agents::claude::model::enrich_tree(&ClaudeAdapter, path, blocks)
    }
    fn shaping(&self) -> &'static Shaping {
        &agents::claude::model::CLAUDE_SHAPING
    }
    fn elision(&self) -> claude_replay_engine::seam::Elision {
        agents::claude::model::CLAUDE_ELISION
    }
    fn decode_line(&self, line: &str, cwd: &mut String, out: &mut Vec<Message>) {
        agents::claude::model::decode_line(line, cwd, out)
    }
    fn coverage_fields(&self) -> &'static [claude_replay_engine::seam::CoverageField] {
        agents::claude::model::COVERAGE_FIELDS
    }
    fn tool_is_interactive(&self, name: &str) -> bool {
        agents::claude::model::tool_is_interactive(name)
    }
    fn tool_question(&self, name: &str, input: &serde_json::Value) -> Option<String> {
        agents::claude::model::tool_question(name, input)
    }
    fn tool_waits_on_background(&self, name: &str) -> bool {
        agents::claude::model::tool_waits_on_background(name)
    }
    fn turn_ended(&self, raw_line: &str) -> Option<bool> {
        agents::claude::model::turn_ended(raw_line)
    }
    fn turn_aside(&self, raw_lines: &[&str]) -> Vec<bool> {
        agents::claude::model::turn_aside(raw_lines)
    }
    fn fork_origin(&self, path: &Path) -> Option<String> {
        agents::claude::discover::fork_origin(path)
    }
    fn launched_by(&self, path: &Path) -> Option<String> {
        agents::claude::discover::launched_by(path)
    }
    fn metrics_acc(&self) -> Box<dyn MetricsAccumulator> {
        // What Claude Code's transcript records of the runtime snapshot (#62): the reasoning
        // effort, the permission mode and the client version — no sandbox, no context window.
        Box::new(agents::claude::metrics::MetricsAcc::recording(&[
            "effort",
            "permission",
            "client",
        ]))
    }
    fn load_attachment(
        &self,
        line: &str,
        index: usize,
    ) -> Option<claude_replay_engine::model::LoadedAttachment> {
        agents::claude::model::nth_loaded_attachment(line, index)
    }
    fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate> {
        agents::claude::discover::candidates_scoped(cwd)
    }
    fn resolve_id(&self, id: &str) -> Option<PathBuf> {
        agents::claude::discover::transcript_by_id(id)
    }
    // One `Workflow` call launches a fleet the transcript never names (#38).
    fn spawn_run(&self, b: &claude_replay_engine::model::Block) -> Option<String> {
        agents::claude::model::workflow_run(b)
    }
    fn spawn_rosters(&self, path: &Path) -> Vec<claude_replay_engine::seam::SpawnRoster> {
        agents::claude::model::workflow_rosters(path)
    }
    // Claude Code 2.1.296 keeps a pending call out of the transcript until it resolves (#s76).
    fn client_wait(&self, path: &Path) -> Option<claude_replay_engine::seam::ClientWait> {
        agents::claude::discover::client_wait(path)
    }
    // What a session waiting in Claude Code's Yield waits for (#s1269).
    fn background_work(&self, path: &Path) -> claude_replay_engine::seam::BackgroundWork {
        agents::claude::discover::background_work(path)
    }
    // Claude Code 2.1.312 moves an interactive session into a background job (#s294).
    fn continued_in(&self, path: &Path) -> Option<claude_replay_engine::seam::Continuation> {
        agents::claude::discover::continued_in(path)
    }
    fn subagent_source(&self, root: &Path, child_id: &str) -> Option<PathBuf> {
        agents::claude::model::subagent_file(root, child_id)
    }
    fn load_tasks(&self, path: &Path) -> Option<claude_replay_engine::engine::tasks::TaskList> {
        agents::claude::discover::load_tasks(path)
    }
    fn session_card(
        &self,
        path: &Path,
        memo: Option<&claude_replay_engine::seam::CardMemo>,
    ) -> claude_replay_engine::seam::CardOutcome {
        agents::claude::discover::session_card(path, memo)
    }
    fn store_contains(&self, path: &Path) -> bool {
        path.starts_with(agents::claude::discover::projects_dir())
    }
    fn scratch_dirs(&self, path: &Path) -> Vec<std::path::PathBuf> {
        agents::claude::discover::scratch_dirs(path)
    }
    fn scratch_owner(&self, cwd: &Path) -> Option<String> {
        agents::claude::discover::scratch_owner(cwd)
    }
    /// A file the person named after an `@` in a prompt they typed (a `File` the fold marked
    /// `given`, #s836, #s838) and a pasted image's saved original (an `Image` with a path, #324). Not a
    /// file Claude Code read back into context after a compaction (the same `file` record,
    /// never `given`), a compaction's `Ref`, an editor's open file or a plan: those are the
    /// session's context, not something the person gave it.
    fn hands_over(&self, a: &claude_replay_engine::model::Attachment) -> bool {
        use claude_replay_engine::model::AttachmentKind;
        a.path.is_some()
            && match a.kind {
                AttachmentKind::Image => true,
                AttachmentKind::File => a.given,
                _ => false,
            }
    }
    // Claude Code's limits reach its status line, not its transcripts (#375).
    fn status_line_limits(
        &self,
        payload: &Value,
    ) -> Option<claude_replay_engine::seam::RateLimits> {
        agents::claude::limits::status_line_limits(payload)
    }
    fn signed_in_account(&self) -> Option<claude_replay_engine::seam::AgentAccount> {
        agents::claude::limits::signed_in_account()
    }
    fn status_line_hook(&self) -> Option<claude_replay_engine::seam::StatusLineHook> {
        Some(agents::claude::limits::status_line_hook())
    }
}

/// Codex adapter — delegates to the `codex_model` / `codex_discover` implementations.
pub struct CodexAdapter;
impl TranscriptAdapter for CodexAdapter {
    fn store_transcripts(&self) -> Vec<std::path::PathBuf> {
        crate::agents::codex::discover::store_transcripts_machine()
    }
    /// The root is taken as the sessions dir, the same thing `CODEX_SESSIONS_DIR` names.
    fn store_transcripts_in(&self, root: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
        Some(
            crate::agents::codex::discover::store_transcripts_machine_in(std::slice::from_ref(
                &root.to_path_buf(),
            )),
        )
    }
    fn store_subagent_transcripts(&self) -> Vec<(std::path::PathBuf, String, String)> {
        crate::agents::codex::discover::subagent_transcripts_machine()
    }
    /// #s14: the ChatGPT sign-in in Codex's `auth.json`, from its id token's claims. Codex reports
    /// its limits in its transcripts (`runtime.rate_limits`, each reading dated by its event), not
    /// through a status line, so this is the one hook it needs.
    fn signed_in_account(&self) -> Option<claude_replay_engine::seam::AgentAccount> {
        agents::codex::account::signed_in_account()
    }

    fn agent(&self) -> Agent {
        Agent::CODEX
    }
    fn sniff(&self, head: &Value) -> SniffClaim {
        let ty = head.get("type").and_then(Value::as_str);
        let hit = ty == Some("session_meta")
            || (head.get("payload").is_some()
                && matches!(ty, Some("response_item" | "turn_context" | "event_msg")));
        if hit {
            SniffClaim::Owns // Codex's rollout shapes are distinctive to Codex
        } else {
            SniffClaim::No
        }
    }
    fn turn_ended(&self, raw_line: &str) -> Option<bool> {
        agents::codex::model::turn_ended(raw_line)
    }
    fn tool_is_call(&self, name: &str) -> bool {
        agents::codex::model::tool_is_call(name)
    }
    fn enrich(&self, path: &Path, blocks: &mut [Block]) {
        agents::codex::model::enrich_tree(path, blocks)
    }
    fn shaping(&self) -> &'static Shaping {
        &agents::codex::model::CODEX_SHAPING
    }
    fn elision(&self) -> claude_replay_engine::seam::Elision {
        agents::codex::model::CODEX_ELISION
    }
    fn decode_line(&self, line: &str, cwd: &mut String, out: &mut Vec<Message>) {
        agents::codex::model::decode_line(line, cwd, out)
    }
    fn coverage_fields(&self) -> &'static [claude_replay_engine::seam::CoverageField] {
        agents::codex::model::COVERAGE_FIELDS
    }
    fn record_version(&self, v: &serde_json::Value) -> Option<String> {
        agents::codex::model::record_version(v)
    }
    fn line_preprocessor(&self) -> Box<dyn claude_replay_engine::adapter::LinePreprocessor> {
        Box::new(agents::codex::model::CodexLinePreprocessor::default())
    }
    fn metrics_acc(&self) -> Box<dyn MetricsAccumulator> {
        // Codex's `turn_context` / `thread_settings_applied` / token-count events record the
        // whole snapshot but the client version (#62).
        Box::new(agents::codex::metrics::CodexMetricsAcc::recording(&[
            "context",
            "effort",
            "mode",
            "sandbox",
            "approvals",
            "permission",
            "tier",
            "plan",
        ]))
    }
    fn load_attachment(
        &self,
        line: &str,
        index: usize,
    ) -> Option<claude_replay_engine::model::LoadedAttachment> {
        agents::codex::model::nth_loaded_attachment(line, index)
    }
    fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate> {
        agents::codex::discover::candidates_scoped(cwd)
    }
    fn resolve_id(&self, id: &str) -> Option<PathBuf> {
        agents::codex::discover::resolve(Some(id), false).ok()
    }
    fn subagent_source(&self, root: &Path, child_id: &str) -> Option<PathBuf> {
        agents::codex::discover::subagent_source(root, child_id)
    }
    fn subagent_sources(&self, root: &Path, ids: &[&str]) -> Vec<Option<PathBuf>> {
        agents::codex::discover::subagent_sources(root, ids)
    }
    fn session_card(
        &self,
        path: &Path,
        memo: Option<&claude_replay_engine::seam::CardMemo>,
    ) -> claude_replay_engine::seam::CardOutcome {
        agents::codex::discover::session_card(path, memo)
    }
    /// A Codex Desktop prompt's attachments: the images it carried with their paths, and the
    /// files its envelope declared (`Ref`, the only thing this adapter makes one from).
    fn hands_over(&self, a: &claude_replay_engine::model::Attachment) -> bool {
        use claude_replay_engine::model::AttachmentKind;
        a.path.is_some() && matches!(a.kind, AttachmentKind::Image | AttachmentKind::Ref)
    }
}

/// Qoder adapter — the store `~/.qoder/projects`, written by the Qoder CLI, a
/// Claude-Code-format terminal agent, and now also by the Qoder desktop app (#s468: bundle
/// `com.qoder.app` 0.5.9, measured 2026-11-13 on hong-devserver), whose sessions run on the
/// QoderWork family's engine line (client 1.1.86) and carry the family's head rows, record
/// keys and `api_retry`, so the decoder knows the family's lists as the family's adapters do.
/// Everything format-level DELEGATES to the Claude implementations (tokenizer, shaping,
/// metrics — whose shared usage fold also reads Qoder's `usage.credits` — enrichment,
/// attachments, the `subagents/agent-<id>.jsonl` sub-agent layout); only the store roots differ.
pub struct QoderAdapter;
impl TranscriptAdapter for QoderAdapter {
    fn store_transcripts(&self) -> Vec<std::path::PathBuf> {
        crate::agents::qoder::discover::store_transcripts()
    }
    fn store_transcripts_in(&self, root: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
        Some(crate::agents::claude::discover::store_transcripts_in(root))
    }
    fn store_subagent_transcripts(&self) -> Vec<(std::path::PathBuf, String, String)> {
        crate::agents::claude::discover::subagent_transcripts_in(
            &crate::agents::qoder::discover::projects_dir(),
        )
    }

    fn agent(&self) -> Agent {
        Agent::QODER
    }
    /// Never a claim: Qoder's transcripts are IN-BAND IDENTICAL to QoderWork's — real
    /// QoderWork stores write the same keyed `runtime-config` head (`reasoningEffort`/
    /// `contextWindow` present-and-null), so no head shape is distinctively Qoder's.
    /// A `~/.qoder/projects` session is attributed by store PROVENANCE instead
    /// (`store_contains`, which detection consults before any sniff); an out-of-store
    /// file with the shared head honestly labels as QoderWork.
    fn sniff(&self, _head: &Value) -> SniffClaim {
        SniffClaim::No
    }
    fn store_contains(&self, path: &Path) -> bool {
        path.starts_with(agents::qoder::discover::projects_dir())
    }
    /// The router `auto` and the alias `qmodel_latest` (#s1095), billed in Qoder's credits:
    /// a compaction's `compactUsage` credits real counts to the session's model beside the
    /// credits that price it, so without this the daily review reported every Qoder session
    /// that compacted. Its cost still reads as a lower bound, as the trait says.
    fn deliberately_unpriced(&self, model: &str) -> bool {
        agents::qoder::discover::is_credit_alias(model)
    }
    /// The Qoder CLI's temp folder for the session's project, `<per-user temp dir>/qoder-cli-<uid>/
    /// <project slug>/`, where a backgrounded command writes its output (#s928, Hong on #s930),
    /// when only the transcript's owner could have made it (#s932).
    fn scratch_dirs(&self, path: &Path) -> Vec<std::path::PathBuf> {
        agents::qoder::discover::scratch_dirs(path)
    }
    /// Claude's enrichment over EVERY candidate `subagents/` dir: a mid-session `cwd`
    /// change files the companion dir under the new cwd's slug, away from the transcript
    /// (see `qoder::discover::subagents_dirs`). Each child, at any depth, is looked for in
    /// each dir (#s669).
    fn enrich(&self, path: &Path, blocks: &mut [Block]) {
        let dirs = agents::qoder::discover::subagents_dirs(path);
        agents::claude::model::enrich_tree_in(&QoderAdapter, &dirs, blocks);
    }
    // Claude's shaping, its calls not timed from their timestamps (#s993).
    fn shaping(&self) -> &'static Shaping {
        &agents::claude::model::QODER_SHAPING
    }
    fn elision(&self) -> claude_replay_engine::seam::Elision {
        agents::claude::model::CLAUDE_ELISION
    }
    // Claude's decoder with the QoderWork family's lists (#s468), as the family's own adapters
    // decode: the desktop app writes the family's head rows and keys into this store. So its
    // head rows and keys are known to the sweep, and a Qoder-store `api_retry` is drawn as an API
    // error (#s377), as it is for the family. (A reply carrying `partialStreamIndex` is drawn cut
    // off on every decoding path, #s397, so that needed nothing here.)
    fn decode_line(&self, line: &str, cwd: &mut String, out: &mut Vec<Message>) {
        let from = out.len();
        agents::claude::model::decode_line_known(
            line,
            cwd,
            out,
            agents::qoderwork::discover::FAMILY_RECORD_TYPES,
            agents::qoderwork::discover::FAMILY_RECORD_KEYS,
            agents::qoderwork::discover::FAMILY_USAGE_KEYS,
            agents::qoderwork::discover::FAMILY_SYSTEM_SUBTYPES,
        );
        // An `@` names no file here: the client looks for one in the whole prompt it was sent, what a
        // page or a pasted text holds included, and writes a one-shot run (`-p`) as it does a
        // person's prompt. The empty list a compaction's files come after stays.
        let named = |m: &Message| matches!(m, Message::Mentions(names) if !names.is_empty());
        if out[from..].iter().any(named) {
            let mut made = out.split_off(from);
            made.retain(|m| !named(m));
            out.append(&mut made);
        }
        // The files the desktop app wrote into the prompt's text, and the pictures it keeps as a web
        // address. The record is read again for them, so only where the line can hold one.
        if agents::qoder::prompt::may_draw(line) {
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                let mut made = out.split_off(from);
                agents::qoder::prompt::draw(&v, &mut made);
                out.append(&mut made);
            }
        }
    }
    /// A file the person gave with their own prompt: one the desktop app listed in it (`given`, which
    /// the decoder and the fold set for nothing else). Never one an `@` alone names, one an agent
    /// sent, one a compaction put back into the context, one a tool read, or a path in somebody's
    /// words. Claude Code's rule takes any image with a path; here that has to be `given` too.
    fn hands_over(&self, a: &claude_replay_engine::model::Attachment) -> bool {
        use claude_replay_engine::model::AttachmentKind;
        a.given
            && a.path.is_some()
            && matches!(
                a.kind,
                AttachmentKind::Image | AttachmentKind::File | AttachmentKind::Ref
            )
    }
    // Claude Code's tool vocabulary, so Claude's interactive set (#21).
    fn tool_is_interactive(&self, name: &str) -> bool {
        agents::claude::model::tool_is_interactive(name)
    }
    fn tool_question(&self, name: &str, input: &serde_json::Value) -> Option<String> {
        agents::claude::model::tool_question(name, input)
    }
    // …and Claude's turn-lifecycle vocabulary (#194), for the same reason.
    // An API error ends the turn here whatever its `stop_reason` says (#s1282).
    fn turn_ended(&self, raw_line: &str) -> Option<bool> {
        agents::qoder::session::turn_ended(raw_line)
    }
    fn turn_stopped(&self, raw_line: &str) -> bool {
        agents::claude::model::turn_stopped(raw_line)
    }
    fn turn_aside(&self, raw_lines: &[&str]) -> Vec<bool> {
        agents::claude::model::turn_aside(raw_lines)
    }
    // The desktop app runs all its sessions in processes of its own (#s1282); the CLI has one each.
    fn desktop_app(&self) -> Option<&'static str> {
        Some(agents::qoder::session::DESKTOP_APP)
    }
    fn written_by(&self, path: &Path) -> claude_replay_engine::seam::SessionWriter {
        agents::qoder::session::written_by(path)
    }
    // Measured on this store alone (#s1282); the family's other two keep the prefix.
    fn calls_have_any_id(&self) -> bool {
        true
    }
    /// The session's sub-agents' transcripts, in every `subagents/` dir it may have (#s1282). What
    /// its backgrounded commands print is not listed: no Qoder session waits on one.
    fn background_work(&self, path: &Path) -> claude_replay_engine::seam::BackgroundWork {
        claude_replay_engine::seam::BackgroundWork {
            transcripts: agents::qoder::discover::subagents_dirs(path)
                .into_iter()
                .flat_map(agents::claude::model::helper_transcripts_in)
                .collect(),
            outputs: Vec::new(),
        }
    }
    /// Judged against Claude's list rather than copied from it (#s851): this agent's money is
    /// `usage.credits`, read both on an answer's usage and on a compaction's `compactUsage`.
    fn coverage_fields(&self) -> &'static [claude_replay_engine::seam::CoverageField] {
        agents::claude::model::QODER_COVERAGE_FIELDS
    }
    fn metrics_acc(&self) -> Box<dyn MetricsAccumulator> {
        // The family's `runtime-config` head carries `reasoningEffort`/`contextWindow` —
        // present-and-null in real stores, which is exactly "recorded, unknown" (#62).
        Box::new(agents::claude::metrics::MetricsAcc::recording(&[
            "context", "effort",
        ]))
    }
    fn load_attachment(
        &self,
        line: &str,
        index: usize,
    ) -> Option<claude_replay_engine::model::LoadedAttachment> {
        agents::claude::model::nth_loaded_attachment(line, index)
    }
    fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate> {
        agents::qoder::discover::candidates_scoped(cwd)
    }
    fn resolve_id(&self, id: &str) -> Option<PathBuf> {
        agents::qoder::discover::transcript_by_id(id)
    }
    fn subagent_source(&self, root: &Path, child_id: &str) -> Option<PathBuf> {
        agents::qoder::discover::subagent_file(root, child_id)
    }
    fn load_tasks(&self, path: &Path) -> Option<claude_replay_engine::engine::tasks::TaskList> {
        agents::qoder::discover::load_tasks(path)
    }
    fn session_card(
        &self,
        path: &Path,
        memo: Option<&claude_replay_engine::seam::CardMemo>,
    ) -> claude_replay_engine::seam::CardOutcome {
        agents::qoder::discover::session_card(path, memo)
    }
}

/// QoderWork adapter — a Claude-Code-format client with its own store and a `runtime-config`
/// head line. Everything format-level DELEGATES to the Claude implementations (tokenizer,
/// shaping, metrics, enrichment, attachments, sub-agent layout — the transcripts are
/// Claude-shaped, and the foreign `runtime-config`/unknown lines fall through the Claude
/// decoder as no-ops); only detection and the store root differ. Historical QoderWork sessions
/// may carry no usage at all; current sessions can report zeroed token counts plus
/// `usage.credits`, which the shared metrics fold converts to cost just like Qoder CLI.
pub struct QoderWorkAdapter;

/// Qwenwork adapter (#358) — derived from QoderWork, the SAME adapter over its own `Home`
/// (`~/.qwenworkcn`). It writes the same `runtime-config` head, which QoderWork alone owns at the
/// sniff level, so a Qwenwork session is recognised only by provenance: a file under its store.
/// One outside the store reads as QoderWork, the family's honest default.
pub struct QwenworkAdapter;

/// The QoderWork family's adapter, once: `$home` is the agent's `Home`, and `$owns_head` says
/// whether it claims the family's `runtime-config` head at the sniff level (QoderWork only).
macro_rules! qwork_family_adapter {
    ($name:ident, $home:expr, $owns_head:expr) => {
        impl TranscriptAdapter for $name {
            fn fork_origin(&self, path: &Path) -> Option<String> {
                agents::qoderwork::discover::fork_origin(path)
            }
            fn store_transcripts(&self) -> Vec<std::path::PathBuf> {
                agents::qoderwork::discover::store_transcripts_for(&$home)
            }
            fn store_transcripts_in(
                &self,
                root: &std::path::Path,
            ) -> Option<Vec<std::path::PathBuf>> {
                Some(agents::qoderwork::discover::store_transcripts_in(root))
            }
            // #s373: the family files spawns as Claude Code does, but walks past its own
            // duplicate project dirs, which Claude's walk would list twice.
            fn store_subagent_transcripts(&self) -> Vec<(std::path::PathBuf, String, String)> {
                agents::qoderwork::discover::subagent_transcripts_for(&$home)
            }

            fn agent(&self) -> Agent {
                $home.agent
            }

            /// Which `--field-coverage` line a transcript belongs to (#s855): this family is
            /// the one that pools engines, since Qwenwork mirrors its opencode chats under the
            /// ENGINE's version beside native chats under the CLIENT's. Answers for a mirror of
            /// ours and defaults for the app's own store.
            fn coverage_line(&self, path: &Path) -> Option<String> {
                agents::qoderwork::discover::coverage_line_for(&$home, path)
            }

            /// Qwenwork's routing modes (#s671), which its gateway resolves to a backend model
            /// it never names. Qwenwork's alone: QoderWork's ids were never measured, so a
            /// QoderWork session with such an id is still reported.
            fn deliberately_unpriced(&self, model: &str) -> bool {
                $home.agent == Agent::QWENWORK
                    && agents::qoderwork::discover::is_routing_mode(model)
            }

            /// A DESKTOP-collaboration agent: its sessions' cwd is usually `$HOME` or nothing
            /// meaningful, so a monitor groups them under the agent, not a project (#98 §4.2).
            fn workspace_anchored(&self) -> bool {
                false
            }
            fn sniff(&self, head: &Value) -> SniffClaim {
                // The `runtime-config` head is the qwork-family signature. Qoder CLI writes the
                // SAME head (both keyed with `reasoningEffort`/`contextWindow` — verified against
                // real stores, #20), and so does Qwenwork, so ownership of the shared shape stays
                // with QoderWork and the others are told apart by store provenance, which
                // detection consults before any sniff.
                if $owns_head && head.get("type").and_then(Value::as_str) == Some("runtime-config")
                {
                    SniffClaim::Owns
                } else {
                    SniffClaim::No
                }
            }
            fn store_contains(&self, path: &Path) -> bool {
                agents::qoderwork::discover::store_contains_for(&$home, path)
            }
            /// The one place the family cannot simply delegate: it keeps the spawn→child relation
            /// in SIDECARS rather than inline in the transcript, so the ids are adopted from those
            /// first — after which the shared Claude pass (which resolves children by exactly those
            /// ids) does the rest against an identical `subagents/` layout.
            fn enrich(&self, path: &Path, blocks: &mut [Block]) {
                agents::claude::model::enrich_tree(&$name, path, blocks)
            }
            // A running spawn is nameless in the transcript; its id sits in a sidecar (#37).
            fn spawn_links(&self, path: &Path) -> Vec<claude_replay_engine::seam::SpawnLink> {
                agents::qoderwork::discover::spawn_links(path)
            }
            // Claude's shaping, its calls not timed from their timestamps (#s993).
            fn shaping(&self) -> &'static Shaping {
                &agents::claude::model::QODER_SHAPING
            }
            fn elision(&self) -> claude_replay_engine::seam::Elision {
                agents::claude::model::CLAUDE_ELISION
            }
            // Claude's decoder, with the family's own head rows known (#359) and its own system
            // subtypes read (#s377).
            fn decode_line(&self, line: &str, cwd: &mut String, out: &mut Vec<Message>) {
                agents::claude::model::decode_line_known(
                    line,
                    cwd,
                    out,
                    agents::qoderwork::discover::FAMILY_RECORD_TYPES,
                    agents::qoderwork::discover::FAMILY_RECORD_KEYS,
                    agents::qoderwork::discover::FAMILY_USAGE_KEYS,
                    agents::qoderwork::discover::FAMILY_SYSTEM_SUBTYPES,
                )
            }
            // Claude Code's tool vocabulary, so Claude's interactive set (#21).
            fn tool_is_interactive(&self, name: &str) -> bool {
                agents::claude::model::tool_is_interactive(name)
            }
            fn tool_question(&self, name: &str, input: &serde_json::Value) -> Option<String> {
                agents::claude::model::tool_question(name, input)
            }
            // …and Claude's turn-lifecycle vocabulary (#194), for the same reason.
            fn turn_ended(&self, raw_line: &str) -> Option<bool> {
                agents::claude::model::turn_ended(raw_line)
            }
            fn turn_aside(&self, raw_lines: &[&str]) -> Vec<bool> {
                agents::claude::model::turn_aside(raw_lines)
            }
            /// One list for both members (#s851), which share this adapter and one `Home`.
            /// Qwenwork is the member with live data on both boxes measured — `qoderwork` reads
            /// 0 transcripts on each — so the list is tuned to the member that can be checked.
            /// The cost of that: QoderWork bills in credits and those are watched on the Qoder
            /// leg only.
            fn coverage_fields(&self) -> &'static [claude_replay_engine::seam::CoverageField] {
                agents::claude::model::QWORK_FAMILY_COVERAGE_FIELDS
            }
            fn metrics_acc(&self) -> Box<dyn MetricsAccumulator> {
                // The family's `runtime-config` head carries `reasoningEffort`/`contextWindow` —
                // present-and-null in real stores, which is exactly "recorded, unknown" (#62).
                Box::new(agents::claude::metrics::MetricsAcc::recording(&[
                    "context", "effort",
                ]))
            }
            fn load_attachment(
                &self,
                line: &str,
                index: usize,
            ) -> Option<claude_replay_engine::model::LoadedAttachment> {
                agents::claude::model::nth_loaded_attachment(line, index)
            }
            fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate> {
                agents::qoderwork::discover::candidates_scoped_for(&$home, cwd)
            }
            fn resolve_id(&self, id: &str) -> Option<PathBuf> {
                agents::qoderwork::discover::transcript_by_id_for(&$home, id)
            }
            fn subagent_source(&self, root: &Path, child_id: &str) -> Option<PathBuf> {
                agents::claude::model::subagent_file(root, child_id)
            }
            fn session_card(
                &self,
                path: &Path,
                memo: Option<&claude_replay_engine::seam::CardMemo>,
            ) -> claude_replay_engine::seam::CardOutcome {
                agents::qoderwork::discover::session_card_for(&$home, path, memo)
            }
        }
    };
}
qwork_family_adapter!(
    QoderWorkAdapter,
    agents::qoderwork::discover::QODERWORK,
    true
);
qwork_family_adapter!(
    QwenworkAdapter,
    agents::qoderwork::discover::QWENWORK,
    false
);

/// Antigravity CLI adapter for local trajectory logs and subscription limits.
pub struct AntigravityAdapter;
impl TranscriptAdapter for AntigravityAdapter {
    fn agent(&self) -> Agent {
        Agent::ANTIGRAVITY
    }
    fn sniff(&self, head: &Value) -> SniffClaim {
        if agents::antigravity::model::is_step(head) {
            SniffClaim::Owns
        } else {
            SniffClaim::No
        }
    }
    fn enrich(&self, path: &Path, blocks: &mut [Block]) {
        agents::antigravity::model::enrich_tree(path, blocks);
    }
    fn shaping(&self) -> &'static Shaping {
        &agents::antigravity::model::SHAPING
    }
    fn rewrites_transcript(&self) -> bool {
        true
    }
    fn session_id_from_path<'p>(&self, path: &'p std::path::Path) -> Option<&'p str> {
        agents::antigravity::discover::trajectory_id(path)
    }
    fn timestamp_field(&self) -> &'static str {
        "created_at"
    }
    fn elision(&self) -> claude_replay_engine::seam::Elision {
        agents::antigravity::model::ELISION
    }
    fn line_preprocessor(&self) -> Box<dyn claude_replay_engine::seam::LinePreprocessor> {
        Box::new(agents::antigravity::model::ResultLinker::default())
    }
    fn decode_line(&self, line: &str, _cwd: &mut String, out: &mut Vec<Message>) {
        agents::antigravity::model::decode_line(line, out);
    }
    fn coverage_fields(&self) -> &'static [claude_replay_engine::seam::CoverageField] {
        agents::antigravity::model::COVERAGE_FIELDS
    }
    fn tool_is_interactive(&self, name: &str) -> bool {
        agents::antigravity::model::tool_is_interactive(name)
    }
    fn metrics_acc(&self) -> Box<dyn MetricsAccumulator> {
        Box::new(agents::antigravity::metrics::MetricsAcc::default())
    }
    fn candidates_scoped(&self, cwd: &Path) -> Vec<Candidate> {
        agents::antigravity::discover::candidates_scoped(cwd)
    }
    fn resolve_id(&self, id: &str) -> Option<PathBuf> {
        agents::antigravity::discover::resolve_id(id)
    }
    fn subagent_source(&self, root: &Path, child_id: &str) -> Option<PathBuf> {
        agents::antigravity::discover::subagent_source(root, child_id)
    }
    fn subagent_sources(&self, root: &Path, ids: &[&str]) -> Vec<Option<PathBuf>> {
        agents::antigravity::discover::subagent_sources(root, ids)
    }
    fn store_contains(&self, path: &Path) -> bool {
        agents::antigravity::discover::store_contains(path)
    }
    fn store_transcripts(&self) -> Vec<PathBuf> {
        agents::antigravity::discover::store_transcripts()
    }
    fn store_transcripts_in(&self, root: &Path) -> Option<Vec<PathBuf>> {
        Some(agents::antigravity::discover::store_transcripts_in(root))
    }
    fn store_subagent_transcripts(&self) -> Vec<(PathBuf, String, String)> {
        agents::antigravity::discover::store_subagent_transcripts()
    }
    fn store_subagent_transcripts_in(&self, root: &Path) -> Option<Vec<(PathBuf, String, String)>> {
        Some(agents::antigravity::discover::store_subagent_transcripts_in(root))
    }
    fn project_dir(&self, path: &Path) -> Option<PathBuf> {
        agents::antigravity::discover::project_dir(path)
    }
    fn folder_beside_transcript(&self) -> bool {
        true
    }
    fn session_card(
        &self,
        path: &Path,
        _memo: Option<&claude_replay_engine::seam::CardMemo>,
    ) -> claude_replay_engine::seam::CardOutcome {
        use claude_replay_engine::seam::CardOutcome;
        let card = agents::antigravity::discover::session_card(path);
        if card.is_empty() {
            CardOutcome::Absent
        } else {
            CardOutcome::Fresh { card, memo: None }
        }
    }
    fn status_line_limits(
        &self,
        payload: &Value,
    ) -> Option<claude_replay_engine::seam::RateLimits> {
        agents::antigravity::limits::status_line_limits(payload)
    }
    fn status_line_account(
        &self,
        payload: &Value,
    ) -> Option<claude_replay_engine::seam::AgentAccount> {
        agents::antigravity::limits::status_line_account(payload)
    }
    fn status_line_hook(&self) -> Option<claude_replay_engine::seam::StatusLineHook> {
        Some(agents::antigravity::limits::status_line_hook())
    }
}

impl MetricsAccumulator for agents::antigravity::metrics::MetricsAcc {
    fn push(&mut self, v: &Value) {
        Self::push(self, v);
    }
    fn malformed_line(&mut self) {
        Self::malformed_line(self);
    }
    fn bump_extra(&mut self, key: &str, n: u64) {
        Self::bump_extra(self, key, n);
    }
    fn totals(&self) -> claude_replay_engine::seam::MetricsTotals {
        Self::totals(self)
    }
    fn usage_id(&self) -> Option<String> {
        Self::usage_id(self)
    }
    fn usage_kind(&self) -> Option<claude_replay_engine::seam::UsageKind> {
        Some(claude_replay_engine::seam::UsageKind::Call)
    }
    /// The class of a step to a model priced by prompt length (#s747).
    fn request_pricing(&self) -> Option<claude_replay_engine::seam::RequestPricing> {
        Self::request_pricing(self)
    }
    fn answer(&self) -> Option<claude_replay_engine::seam::AnswerTiming> {
        Self::answer(self)
    }
    fn finish(&self) -> Metrics {
        Self::finish(self)
    }
    fn state(&self) -> Value {
        Self::state(self)
    }
    fn restore(&mut self, state: &Value) {
        Self::restore(self, state);
    }
    fn reseed(
        &mut self,
        tokens: std::collections::BTreeMap<String, claude_replay_engine::seam::TokenCounts>,
        extra: std::collections::BTreeMap<String, u64>,
        span: Option<(f64, f64)>,
    ) {
        Self::reseed(self, tokens, extra, span);
    }
}

#[cfg(test)]
mod folder_tests {
    use std::path::Path;

    /// #s1241: an adapter that reads the folder outside the transcript says so by the agent alone,
    /// which nothing else can hold it to: a trait can't tell a hook written from its default.
    #[test]
    fn an_adapter_with_a_project_dir_of_its_own_says_so_by_agent() {
        // Every file of the crate, so an adapter that gets a file of its own is held to it too.
        let mut files = Vec::new();
        let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).expect("read the crate's source") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        let (hook, answer) = (
            concat!("fn project_", "dir("),
            concat!("fn folder_beside_", "transcript(&self) -> bool { true }"),
        );
        let mut with_one = Vec::new();
        for file in files {
            let code = std::fs::read_to_string(&file)
                .expect("read source")
                .lines()
                .map(|line| line.split("//").next().unwrap_or("").trim())
                .collect::<Vec<_>>()
                .join(" ");
            for block in code
                .split(concat!("impl Transcript", "Adapter for "))
                .skip(1)
            {
                let name = block.split_whitespace().next().unwrap().to_owned();
                assert_eq!(
                    block.contains(hook),
                    block.contains(answer),
                    "{name}: a project_dir of its own and folder_beside_transcript go together"
                );
                if block.contains(hook) {
                    with_one.push(name);
                }
            }
        }
        assert_eq!(with_one, ["AntigravityAdapter"], "the scan reads the impls");
    }
}

#[cfg(test)]
mod antigravity_class_tests {
    use super::*;
    use claude_replay_engine::seam::{RequestPricing, ServiceTier, TokenCounts};
    use std::collections::BTreeMap;

    /// #s747: a consumer that prices from billing classes (agent-metrics keeps each push's class
    /// beside its token delta) gets one per Gemini 3.1 Pro step, long only over the 200,000-token
    /// prompt, so it prices a session the way the fold's own cost does. A model whose price does
    /// not depend on the request has no class, and the class never outlives its push.
    #[test]
    fn each_gemini_3_1_pro_step_names_its_class_through_the_seam() {
        let step = |index: u64, model: &str, input: u64| {
            serde_json::json!({
                "type": "PLANNER_RESPONSE", "created_at": "2026-11-28T00:00:00Z",
                "step_index": index, "model": model,
                "input_tokens": input, "cache_read_tokens": 50000, "output_tokens": 1000,
            })
        };
        let mut acc = AntigravityAdapter.metrics_acc();
        let mut classes: BTreeMap<RequestPricing, TokenCounts> = BTreeMap::new();
        let mut seen = Vec::new();
        let mut before = TokenCounts::default();
        for line in [
            step(1, "gemini-3.1-pro-high", 150_001),
            step(2, "gemini-3.1-pro-high", 150_000),
            step(3, "gemini-3.8-flash-medium", 500_000),
        ] {
            acc.push(&line);
            let now = acc.totals().0.get("gemini-3.1-pro-high").copied();
            let class = acc.request_pricing();
            seen.push(class.map(|c| c.long_context));
            if let (Some(class), Some(now)) = (class, now) {
                let mut delta = now;
                delta.input -= before.input;
                delta.cache_read -= before.cache_read;
                delta.output -= before.output;
                let sum = classes.entry(class).or_default();
                sum.input += delta.input;
                sum.cache_read += delta.cache_read;
                sum.output += delta.output;
                before = now;
            }
        }
        assert_eq!(seen, [Some(Some(true)), Some(Some(false)), None]);
        let class = |long| RequestPricing {
            long_context: Some(long),
            ..Default::default()
        };
        let counts = |input| TokenCounts {
            input,
            cache_read: 50000,
            output: 1000,
            ..Default::default()
        };
        assert_eq!(
            classes,
            BTreeMap::from([
                (class(true), counts(150_001)),
                (class(false), counts(150_000))
            ]),
        );
        // The fold's own cost is the classes' price: each class at its rate, the Flash step at
        // the catalog's.
        let metrics = acc.finish();
        let prices = claude_replay_engine::metrics::PriceTable::default();
        let priced = |long, input| {
            class(long)
                .cost_with(&prices, "gemini-3.1-pro-high", counts(input))
                .0
                .expect("Gemini 3.1 Pro is priced")
        };
        let flash = (500_000.0 * 0.75 + 50_000.0 * 0.075 + 1000.0 * 3.75) / 1e6;
        let want = priced(true, 150_001) + priced(false, 150_000) + flash;
        let cost = metrics.cost_usd.expect("every step is priced");
        assert!((cost - want).abs() < 1e-12, "{cost}, expected {want}");

        // A step records no tier, so none is asserted. A line that is no step, a step with no
        // counts, and one with counts but no model (they go to the unassigned bucket) have no
        // class, and each clears the one before it.
        acc.push(&step(4, "gemini-3.1-pro-high", 150_001));
        let pushed = acc.request_pricing().expect("a long 3.1 Pro step");
        assert_eq!(pushed.tier, ServiceTier::Unknown);
        assert!(!pushed.tier_confirmed);
        acc.push(&serde_json::json!({"type": "USER_INPUT", "step_index": 5}));
        assert_eq!(acc.request_pricing(), None);
        acc.push(&step(6, "gemini-3.1-pro-high", 150_001));
        acc.push(
            &serde_json::json!({"type": "PLANNER_RESPONSE", "step_index": 7,
            "model": "gemini-3.1-pro-high"}),
        );
        assert_eq!(acc.request_pricing(), None);
        acc.push(&step(8, "gemini-3.1-pro-high", 150_001));
        let mut unnamed = step(9, "", 150_001);
        unnamed.as_object_mut().unwrap().remove("model");
        acc.push(&unnamed);
        assert_eq!(acc.request_pricing(), None);
    }
}

#[cfg(test)]
mod answer_tests {
    use super::*;

    /// #s341: the timing reaches a consumer through the seam, as agent-metrics drives it: the
    /// adapter's own accumulator, `answer` after each push and `open_answer` at the end.
    #[test]
    fn each_adapter_hands_out_its_answers_through_the_seam() {
        let line = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let mut acc = ClaudeAdapter.metrics_acc();
        acc.push(&line(
            r#"{"type":"user","timestamp":"2026-10-30T10:00:00Z"}"#,
        ));
        acc.push(&line(
            r#"{"type":"assistant","timestamp":"2026-10-30T10:00:01Z","message":{"id":"msg_01A","model":"m","usage":{"output_tokens":9}}}"#,
        ));
        assert_eq!(acc.answer(), None);
        acc.push(&line(
            r#"{"type":"assistant","timestamp":"2026-10-30T10:00:02Z","message":{"id":"msg_01B","model":"m","usage":{"output_tokens":9}}}"#,
        ));
        assert_eq!(acc.answer().map(|a| a.id).as_deref(), Some("msg_01A"));
        assert_eq!(acc.open_answer().map(|a| a.id).as_deref(), Some("msg_01B"));

        let mut acc = CodexAdapter.metrics_acc();
        acc.push(&line(
            r#"{"timestamp":"2026-10-30T10:00:03Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"output_tokens":7},"total_token_usage":{"input_tokens":1,"output_tokens":7}}}}"#,
        ));
        assert_eq!(acc.answer().and_then(|a| a.output_tokens), Some(7));
        assert_eq!(acc.open_answer(), None);
    }

    /// #s341: a line the consumer could not read (agent-metrics calls `malformed_line` for one
    /// it drops) may have been the next answer's request or its first line: that answer's `sent`
    /// and `first` are not known, an answer ended before it is not handed out again, and the
    /// next request is read again.
    #[test]
    fn an_unread_line_leaves_the_next_answer_s_start_unknown() {
        let line = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let part = |id: &str, ts: &str| {
            line(&format!(
                r#"{{"type":"assistant","timestamp":"{ts}","message":{{"id":"{id}","model":"m","usage":{{"output_tokens":9}}}}}}"#
            ))
        };
        let user = |ts: &str| line(&format!(r#"{{"type":"user","timestamp":"{ts}"}}"#));
        let mut acc = ClaudeAdapter.metrics_acc();
        acc.push(&user("2026-10-30T10:00:00Z"));
        acc.push(&part("msg_01A", "2026-10-30T10:00:01Z"));
        acc.push(&part("msg_01B", "2026-10-30T10:00:02Z"));
        assert!(acc.answer().is_some());
        acc.malformed_line();
        assert_eq!(acc.answer(), None, "not handed out again");
        acc.push(&part("msg_01C", "2026-10-30T10:00:04Z"));
        let c = acc.open_answer().unwrap();
        assert_eq!((c.sent, c.first), (None, None));
        acc.push(&user("2026-10-30T10:00:05Z"));
        acc.push(&part("msg_01D", "2026-10-30T10:00:06Z"));
        let d = acc.open_answer().unwrap();
        assert!(d.sent.is_some() && d.first.is_some());
    }

    #[test]
    fn codex_prompt_boundaries_survive_preprocessing_and_cursor_resumes() {
        use claude_replay_engine::adapter::{LinePreprocessor, PreprocessedLine};
        use claude_replay_engine::seam::{epoch_secs, AnswerTiming};
        use serde_json::json;

        let lines = [
            json!({"type": "session_meta", "payload": {"id": "s",
                "cli_version": "0.165.0", "model_provider": "openai"}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:00Z",
                "payload": {"type": "message", "role": "user", "content": []}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:01Z",
                "payload": {"type": "reasoning"}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:02Z",
                "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c",
                    "input": "await tools.exec_command({cmd: 'true'});"}}),
            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:03Z"}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:04Z",
                "payload": {"type": "message", "role": "developer", "content": []}}),
            json!({"type": "event_msg", "timestamp": "2026-11-01T10:00:20Z",
                "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 100, "output_tokens": 300},
                    "last_token_usage": {"input_tokens": 100, "output_tokens": 300}}}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:21Z",
                "payload": {"type": "message", "role": "user", "content": []}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:22Z",
                "payload": {"type": "reasoning"}}),
            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:24Z"}),
            json!({"type": "event_msg", "timestamp": "2026-11-01T10:00:24.100Z",
                "payload": {"type": "token_count", "info": {
                    "total_token_usage": {"input_tokens": 200, "output_tokens": 700},
                    "last_token_usage": {"input_tokens": 100, "output_tokens": 400}}}}),
        ];
        let fold =
            |pre: &mut dyn LinePreprocessor, acc: &mut dyn MetricsAccumulator, lines: &[Value]| {
                let mut out: Vec<AnswerTiming> = Vec::new();
                for line in lines {
                    if !matches!(pre.process(&line.to_string()), PreprocessedLine::Ignore) {
                        acc.push(line);
                        out.extend(acc.answer());
                    }
                }
                out
            };
        let whole = fold(
            &mut *CodexAdapter.line_preprocessor(),
            &mut *CodexAdapter.metrics_acc(),
            &lines,
        );
        assert_eq!(whole.len(), 2);
        assert_eq!((whole[0].sent, whole[0].first), (None, None));
        assert_eq!(whole[0].last, epoch_secs("2026-11-01T10:00:20Z"));
        assert_eq!(whole[1].sent, epoch_secs("2026-11-01T10:00:21Z"));
        assert_eq!(whole[1].last, epoch_secs("2026-11-01T10:00:24Z"));
        for cut in 1..lines.len() {
            let mut pre = CodexAdapter.line_preprocessor();
            let mut acc = CodexAdapter.metrics_acc();
            let mut got = fold(&mut *pre, &mut *acc, &lines[..cut]);
            let mut next_pre = CodexAdapter.line_preprocessor();
            let mut next_acc = CodexAdapter.metrics_acc();
            next_pre.restore(&pre.state());
            next_acc.restore(&acc.state());
            got.extend(fold(&mut *next_pre, &mut *next_acc, &lines[cut..]));
            assert_eq!(got, whole, "resumed after line {cut}");
        }
    }

    #[test]
    fn codex_missing_readings_do_not_reuse_requests_before_unseen_tools() {
        use claude_replay_engine::adapter::{LinePreprocessor, PreprocessedLine};
        use claude_replay_engine::seam::{epoch_secs, AnswerTiming};
        use serde_json::json;

        let fold =
            |pre: &mut dyn LinePreprocessor, acc: &mut dyn MetricsAccumulator, lines: &[Value]| {
                let mut out: Vec<AnswerTiming> = Vec::new();
                for line in lines {
                    if !matches!(pre.process(&line.to_string()), PreprocessedLine::Ignore) {
                        acc.push(line);
                        out.extend(acc.answer());
                    }
                }
                out
            };
        for version in ["0.146.0", "0.160.0"] {
            for reading_before in [false, true] {
                for double_end in [false, true] {
                    for intervening_prompt in [false, true] {
                        let mut lines = vec![
                            json!({"type": "session_meta", "payload": {"id": "s",
                                "cli_version": version, "model_provider": "openai"}}),
                            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:00Z",
                                "payload": {"type": "message", "role": "user", "content": []}}),
                            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:01Z",
                                "payload": {"type": "reasoning"}}),
                            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:02Z",
                                "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c",
                                    "input": "await tools.exec_command({cmd: 'true'});"}}),
                            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:02.100Z"}),
                        ];
                        if double_end {
                            lines.push(json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:02.200Z"}));
                        }
                        if intervening_prompt {
                            lines.push(json!({"type": "response_item", "timestamp": "2026-11-01T10:00:03Z",
                                "payload": {"type": "message", "role": "developer", "content": []}}));
                        }
                        lines.push(json!({"type": "response_item", "timestamp": "2026-11-01T10:00:10Z",
                            "payload": {"type": "custom_tool_call_output", "call_id": "c", "output": "ok"}}));
                        if reading_before {
                            lines.push(json!({"type": "event_msg", "timestamp": "2026-11-01T10:00:10.050Z",
                                "payload": {"type": "token_count", "info": {
                                    "total_token_usage": {"input_tokens": 100, "output_tokens": 300},
                                    "last_token_usage": {"input_tokens": 100, "output_tokens": 300}}}}));
                        }
                        lines.extend([
                            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:12Z",
                                "payload": {"type": "reasoning"}}),
                            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:13Z",
                                "payload": {"type": "message", "role": "assistant", "content": []}}),
                            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:13.500Z"}),
                            json!({"type": "event_msg", "timestamp": "2026-11-01T10:00:13.600Z",
                                "payload": {"type": "token_count", "info": {
                                    "total_token_usage": {"input_tokens": 200, "output_tokens": 700},
                                    "last_token_usage": {"input_tokens": 100, "output_tokens": 400}}}}),
                        ]);
                        let whole = fold(
                            &mut *CodexAdapter.line_preprocessor(),
                            &mut *CodexAdapter.metrics_acc(),
                            &lines,
                        );
                        let answer = whole.last().unwrap();
                        let first = reading_before
                            .then(|| epoch_secs("2026-11-01T10:00:12Z"))
                            .flatten();
                        assert_eq!(answer.first, first);
                        assert_eq!(answer.last, epoch_secs("2026-11-01T10:00:13.500Z"));
                        assert_eq!(answer.output_tokens, Some(400));
                        let sent = reading_before
                            .then(|| epoch_secs("2026-11-01T10:00:10.050Z"))
                            .flatten();
                        assert_eq!(answer.sent, sent,
                            "version={version}, reading={reading_before}, double_end={double_end}, prompt={intervening_prompt}");
                        for cut in 1..lines.len() {
                            let mut pre = CodexAdapter.line_preprocessor();
                            let mut acc = CodexAdapter.metrics_acc();
                            let mut got = fold(&mut *pre, &mut *acc, &lines[..cut]);
                            let mut next_pre = CodexAdapter.line_preprocessor();
                            let mut next_acc = CodexAdapter.metrics_acc();
                            next_pre.restore(&pre.state());
                            next_acc.restore(&acc.state());
                            got.extend(fold(&mut *next_pre, &mut *next_acc, &lines[cut..]));
                            assert_eq!(got, whole, "resumed after line {cut}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn codex_late_readings_and_compactions_preserve_safe_timing_through_the_preprocessor() {
        use claude_replay_engine::adapter::{LinePreprocessor, PreprocessedLine};
        use claude_replay_engine::seam::{epoch_secs, AnswerTiming};
        use serde_json::json;

        let fold =
            |pre: &mut dyn LinePreprocessor, acc: &mut dyn MetricsAccumulator, lines: &[Value]| {
                let mut out: Vec<AnswerTiming> = Vec::new();
                for line in lines {
                    if !matches!(pre.process(&line.to_string()), PreprocessedLine::Ignore) {
                        acc.push(line);
                        out.extend(acc.answer());
                    }
                }
                out
            };
        let usage = |ts: &str, total: u64, output: u64| {
            json!({"type": "event_msg", "timestamp": ts, "payload": {"type": "token_count",
                "info": {"total_token_usage": {"input_tokens": total, "output_tokens": total},
                    "last_token_usage": {"input_tokens": output, "output_tokens": output}}}})
        };
        let message = |ts: &str, role: &str| {
            json!({"type": "response_item", "timestamp": ts,
                "payload": {"type": "message", "role": role, "content": []}})
        };
        let mut late = vec![
            json!({"type": "session_meta", "payload": {"id": "s", "cli_version": "0.160.0"}}),
            message("2026-11-01T10:00:00Z", "user"),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:01Z", "payload": {"type": "reasoning"}}),
            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:03.100Z"}),
        ];
        let mut pre = CodexAdapter.line_preprocessor();
        let mut acc = CodexAdapter.metrics_acc();
        fold(&mut *pre, &mut *acc, &late);
        let mut old = acc.state();
        old["clock"].as_object_mut().unwrap().remove("items_unseen");
        old["clock"]
            .as_object_mut()
            .unwrap()
            .remove("awaiting_reading");
        old["clock"]["open"]
            .as_object_mut()
            .unwrap()
            .remove("uninterrupted");
        old["clock"]
            .as_object_mut()
            .unwrap()
            .remove("continuation_unknown");
        let mut resumed_pre = CodexAdapter.line_preprocessor();
        resumed_pre.restore(&pre.state());
        let mut resumed = CodexAdapter.metrics_acc();
        resumed.restore(&old);
        let tail = [
            usage("2026-11-01T10:00:04Z", 300, 300),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:05Z", "payload": {"type": "reasoning"}}),
            json!({"type": "response_item", "timestamp": "2026-11-01T10:00:08Z",
                "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c",
                    "input": "await tools.exec_command({cmd: 'true'});"}}),
            usage("2026-11-01T10:00:10Z", 900, 600),
        ];
        let restored = fold(&mut *resumed_pre, &mut *resumed, &tail);
        assert_eq!((restored[1].sent, restored[1].first), (None, None));
        late.extend([
            message("2026-11-01T10:00:22Z", "assistant"),
            usage("2026-11-01T10:00:22.500Z", 300, 300),
            usage("2026-11-01T10:00:22.600Z", 450, 150),
            message("2026-11-01T10:00:23Z", "assistant"),
            json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:24Z"}),
            usage("2026-11-01T10:00:24.100Z", 1050, 600),
        ]);
        for version in ["0.146.0", "0.160.0"] {
            for compaction in [
                json!({"type": "compacted", "timestamp": "2026-11-01T10:00:20Z"}),
                json!({"type": "response_item", "timestamp": "2026-11-01T10:00:20Z",
                    "payload": {"type": "compaction"}}),
            ] {
                let compacting = vec![
                    json!({"type": "session_meta", "payload": {"id": "s", "cli_version": version}}),
                    message("2026-11-01T10:00:03.100Z", "user"),
                    message("2026-11-01T10:00:10Z", "assistant"),
                    compaction,
                    message("2026-11-01T10:00:25Z", "assistant"),
                    json!({"type": "token_usage_record", "timestamp": "2026-11-01T10:00:26Z"}),
                    usage("2026-11-01T10:00:26.100Z", 2000, 2000),
                ];
                for (lines, is_late) in [(&late, true), (&compacting, false)] {
                    let whole = fold(
                        &mut *CodexAdapter.line_preprocessor(),
                        &mut *CodexAdapter.metrics_acc(),
                        lines,
                    );
                    if is_late {
                        assert_eq!(whole.len(), 3);
                        assert!(whole.iter().all(|a| a.sent.is_none() && a.first.is_none()));
                    } else {
                        assert_eq!(whole[0].sent, epoch_secs("2026-11-01T10:00:03.100Z"));
                        assert_eq!(whole[0].first, epoch_secs("2026-11-01T10:00:10Z"));
                        assert_eq!(whole[0].last, epoch_secs("2026-11-01T10:00:26Z"));
                    }
                    for cut in 1..lines.len() {
                        let mut pre = CodexAdapter.line_preprocessor();
                        let mut acc = CodexAdapter.metrics_acc();
                        let mut got = fold(&mut *pre, &mut *acc, &lines[..cut]);
                        let mut next_pre = CodexAdapter.line_preprocessor();
                        let mut next_acc = CodexAdapter.metrics_acc();
                        next_pre.restore(&pre.state());
                        next_acc.restore(&acc.state());
                        got.extend(fold(&mut *next_pre, &mut *next_acc, &lines[cut..]));
                        assert_eq!(got, whole, "resumed after line {cut}");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod sniff_tests {
    use super::*;

    fn claims(head: &str) -> Vec<(Agent, SniffClaim)> {
        let v: Value = serde_json::from_str(head).unwrap();
        REGISTRY.iter().map(|a| (a.agent(), a.sniff(&v))).collect()
    }

    /// EVERY `runtime-config` head — keyed or key-less — is owned by QoderWork ALONE at the
    /// sniff level. The keyed variant is NOT Qoder's signature: a real, current QoderWork
    /// store writes `reasoningEffort`/`contextWindow` too (the first head here is verbatim
    /// from one, id redacted — 72/72 heads on that store were keyed), so key presence
    /// cannot discriminate and Qoder is attributed by store provenance instead
    /// (`detect_agent_claimed` consults `store_contains` before sniffing).
    #[test]
    fn every_runtime_config_head_is_qoderworks_at_the_sniff_level() {
        let real_qoderwork = r#"{"type":"runtime-config","sessionId":"REDACTED","model":"","reasoningEffort":null,"contextWindow":null,"timestamp":1784282861519}"#;
        let keyless = r#"{"type":"runtime-config","sessionId":"s","model":"qwork-ultimate","timestamp":1785068132048}"#;
        for head in [real_qoderwork, keyless] {
            let owners: Vec<Agent> = claims(head)
                .into_iter()
                .filter(|(_, c)| matches!(c, SniffClaim::Owns))
                .map(|(a, _)| a)
                .collect();
            assert_eq!(
                owners,
                vec![Agent::QODERWORK],
                "the shared head must never flip a QoderWork session's identity: {head}"
            );
        }
    }

    /// #21: every Claude-Code-format adapter answers `true` for the human-blocking tools
    /// (one shared vocabulary, one shared list), Codex stays on the default until its
    /// equivalents are identified (as does Antigravity, which reads no tool calls yet, #s44),
    /// and ordinary work tools are `false` everywhere — the consumer's hardcoded name list
    /// moves behind the seam.
    #[test]
    fn interactive_tools_are_declared_by_the_adapter() {
        for a in REGISTRY {
            let expect_claude_family = matches!(
                a.agent(),
                Agent::CLAUDE | Agent::QODER | Agent::QODERWORK | Agent::QWENWORK
            );
            for tool in ["AskUserQuestion", "ExitPlanMode"] {
                assert_eq!(
                    a.tool_is_interactive(tool),
                    expect_claude_family,
                    "{:?} / {tool}",
                    a.agent()
                );
            }
            assert_eq!(
                a.tool_is_interactive("ask_question"),
                a.agent() == Agent::ANTIGRAVITY,
                "{:?} / ask_question",
                a.agent()
            );
            for tool in ["Bash", "Edit", "Read", "Agent", "run_command", ""] {
                assert!(!a.tool_is_interactive(tool), "{:?} / {tool:?}", a.agent());
            }
            // #s1231: the call that asks gives its first question's text, and no other call one.
            let ask =
                serde_json::json!({"questions": [{"question": " "}, {"question": "Which one?"}]});
            assert_eq!(
                a.tool_question("AskUserQuestion", &ask).as_deref(),
                expect_claude_family.then_some("Which one?"),
                "{:?}",
                a.agent()
            );
            for (tool, input) in [("Bash", &ask), ("AskUserQuestion", &serde_json::json!({}))] {
                assert_eq!(
                    a.tool_question(tool, input),
                    None,
                    "{:?} / {tool}",
                    a.agent()
                );
            }
        }
    }

    /// #s1222: Claude Code's `Yield` is the one call known to wait only for the session's own
    /// background work. Only Claude's adapter says so: Claude Code is the client it was measured
    /// in, and an agent that shares its format says it once the tool is seen there.
    #[test]
    fn a_wait_for_background_work_is_declared_by_the_adapter() {
        for a in REGISTRY {
            assert_eq!(
                a.tool_waits_on_background("Yield"),
                a.agent() == Agent::CLAUDE,
                "{:?}",
                a.agent()
            );
            assert!(!a.tool_is_interactive("Yield"), "{:?}", a.agent());
            for tool in ["Bash", "Agent", "Workflow", "AskUserQuestion", "yield", ""] {
                assert!(
                    !a.tool_waits_on_background(tool),
                    "{:?} / {tool:?}",
                    a.agent()
                );
            }
        }
    }

    /// #316: every adapter declares what its usage ids name, so a consumer merges readings of a
    /// transcript by the unit's kind and never by the agent's name — an API call for the Claude
    /// format (Claude, Qoder, QoderWork), a counter reading for Codex. An adapter added to the
    /// registry must say which, and this test names it.
    #[test]
    fn every_adapter_declares_what_its_usage_ids_name() {
        use claude_replay_engine::seam::UsageKind;
        for a in REGISTRY {
            let want = match a.agent() {
                Agent::CODEX => Some(UsageKind::CounterReading),
                Agent::CLAUDE
                | Agent::QODER
                | Agent::QODERWORK
                | Agent::QWENWORK
                | Agent::ANTIGRAVITY => Some(UsageKind::Call),
                other => panic!("{other:?} is registered: declare what its usage ids name"),
            };
            assert_eq!(a.metrics_acc().usage_kind(), want, "{:?}", a.agent());
        }
    }

    /// Every ToolUse a Claude-format adapter decodes is a call; Codex's exploration-detail
    /// carrier is the one it declares is not (it rides beside the read/search/list actions
    /// that are, and never reaches a block).
    #[test]
    fn non_call_tools_are_declared_by_the_adapter() {
        for a in REGISTRY {
            for tool in [
                "Bash",
                "Read",
                "exec_command",
                "apply_patch",
                "__codex_explore_read",
                "",
            ] {
                assert!(a.tool_is_call(tool), "{:?} / {tool:?}", a.agent());
            }
            assert_eq!(
                a.tool_is_call("__codex_explore_detail"),
                a.agent() != Agent::CODEX,
                "{:?}",
                a.agent()
            );
        }
    }

    /// A plain Claude conversation line stays a CAN-PARSE claim for Claude and NOTHING for
    /// the derived agents — untouched by the Qoder addition.
    #[test]
    fn claude_lines_are_untouched_by_the_qoder_adapter() {
        let line = r#"{"type":"user","sessionId":"s","message":{"role":"user","content":"hi"}}"#;
        for (agent, claim) in claims(line) {
            match agent {
                Agent::CLAUDE => assert!(matches!(claim, SniffClaim::CanParse)),
                _ => assert!(matches!(claim, SniffClaim::No), "{agent:?} must not claim"),
            }
        }
    }

    /// A rooted enumeration reads the root it was handed, not the process's own store.
    ///
    /// This is the whole contract: a consumer holding an alternate agent home — a container or
    /// sandbox that bound its own — must be able to enumerate it without overwriting the
    /// environment variable the adapter would otherwise read. That workaround is process-global,
    /// `unsafe` in a multithreaded program, and forces the caller to hard-code agent-to-variable
    /// names.
    #[test]
    fn a_rooted_enumeration_reads_the_root_it_was_given() {
        use claude_replay_engine::adapter::TranscriptAdapter;

        let base = std::env::temp_dir().join(format!("crr-rooted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let project = base.join("-tmp-elsewhere");
        std::fs::create_dir_all(&project).unwrap();
        // A minimal Claude-format transcript: one line is enough to be discovered.
        std::fs::write(
            project.join("11111111-2222-3333-4444-555555555555.jsonl"),
            b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
        )
        .unwrap();

        for adapter in [
            &ClaudeAdapter as &dyn TranscriptAdapter,
            &QoderAdapter as &dyn TranscriptAdapter,
        ] {
            let found = adapter
                .store_transcripts_in(&base)
                .expect("this adapter supports rooted enumeration");
            assert!(
                found.iter().any(|p| p.starts_with(&base)),
                "{:?} did not read the root it was given: {found:?}",
                adapter.agent()
            );
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    /// An adapter that does not override it answers `None`, never the process's own store.
    ///
    /// Falling back to the default store would look like success while silently ignoring the root
    /// the caller asked for — the failure mode this API exists to remove, reintroduced one layer
    /// down. `None` lets a consumer say "that agent does not support extra roots" out loud.
    ///
    /// Asserted against a nonexistent root so a passing result cannot come from real files: every
    /// adapter here DOES override the method, so what is pinned is that a rooted call never
    /// silently returns the default store's contents.
    #[test]
    fn a_rooted_call_never_answers_with_the_default_store() {
        let nowhere = std::env::temp_dir().join("crr-rooted-nowhere-does-not-exist");
        let _ = std::fs::remove_dir_all(&nowhere);
        let all: [&dyn TranscriptAdapter; 5] = [
            &ClaudeAdapter,
            &CodexAdapter,
            &QoderAdapter,
            &QoderWorkAdapter,
            &AntigravityAdapter,
        ];
        for adapter in all {
            if let Some(found) = adapter.store_transcripts_in(&nowhere) {
                assert!(
                    found.is_empty(),
                    "{:?} answered a nonexistent root with {} path(s) — it read its own store",
                    adapter.agent(),
                    found.len()
                );
            }
            if let Some(found) = adapter.store_subagent_transcripts_in(&nowhere) {
                assert!(
                    found.is_empty(),
                    "{:?} answered a nonexistent sub-agent root with {} path(s) — it read its own store",
                    adapter.agent(),
                    found.len()
                );
            }
        }
    }

    #[test]
    fn antigravity_adapter_exposes_rooted_subagent_discovery() {
        let base = std::env::temp_dir().join(format!("crr-agy-rooted-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let slot = base.join("slot-1");
        let root_id = "11111111-aaaa-bbbb-cccc-111111111111";
        let child_id = "22222222-aaaa-bbbb-cccc-222222222222";
        for id in [root_id, child_id] {
            let dir = slot.join("brain").join(id).join(".system_generated/logs");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("transcript_full.jsonl"),
                r#"{"type":"USER_INPUT","content":"hi"}"#,
            )
            .unwrap();
        }
        {
            let db = rusqlite::Connection::open(slot.join("conversation_summaries.db")).unwrap();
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

        let adapter: &dyn TranscriptAdapter = &AntigravityAdapter;
        let roots = adapter
            .store_transcripts_in(&base)
            .expect("Antigravity supports rooted enumeration");
        let subs = adapter
            .store_subagent_transcripts_in(&base)
            .expect("Antigravity supports rooted sub-agent enumeration");
        assert_eq!(roots.len(), 1);
        assert!(roots[0].starts_with(&slot));
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].1, child_id);
        assert_eq!(subs[0].2, root_id);

        let _ = std::fs::remove_dir_all(&base);
    }
}
