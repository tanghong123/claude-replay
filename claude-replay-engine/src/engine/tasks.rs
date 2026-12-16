//! The **agent-neutral task/todo model** (#15): the [`TaskItem`]/[`TaskList`] vocabulary,
//! the op-log fold (replaying `TaskCreate`/`TaskUpdate` calls from the transcript into
//! point-in-time state), and the live/op-log merge. Per-agent knowledge stays thin and
//! elsewhere: Claude task calls and Codex plan/goal calls emit `Message::TaskOp`s
//! (only the tokenizer sees tool inputs), while the Claude adapter's `load_tasks` hook reads
//! the on-disk `~/.claude/tasks/<session-id>/*.json` files — the same
//! `TranscriptAdapter`-seam pattern as `subagent_source`. Codex has no independent side store;
//! its task panel is reconstructed from transcript snapshots.

use crate::model::EpochSeconds;
use serde::{Deserialize, Serialize};

/// A task's lifecycle state. Unknown strings map to [`TaskStatus::Pending`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TaskStatus {
    #[default]
    Pending,
    InProgress,
    Completed,
}

impl TaskStatus {
    pub fn parse(s: &str) -> TaskStatus {
        match s {
            "in_progress" => TaskStatus::InProgress,
            "completed" => TaskStatus::Completed,
            _ => TaskStatus::Pending,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Pending => "pending",
            TaskStatus::InProgress => "in_progress",
            TaskStatus::Completed => "completed",
        }
    }
}

/// One task — the neutral shape both sources map onto (the op-log fold and the
/// on-disk task files share it; disk adds nothing the type doesn't carry).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TaskItem {
    /// The queue id (numeric-in-a-string in Claude's scheme, e.g. `"52"`).
    pub id: String,
    pub subject: String,
    pub description: String,
    /// The in-progress spinner form ("Fixing the parser"), when recorded.
    pub active_form: String,
    pub status: TaskStatus,
    /// Ids this task blocks / is blocked by (dependency edges).
    pub blocks: Vec<String>,
    pub blocked_by: Vec<String>,
    /// What a queue file records beyond the transcript's own vocabulary (#125): who holds it,
    /// when it moved, what it asked for, what came of it, and what was written along the way.
    /// The op-log fold leaves these empty — a transcript records none of them — and
    /// [`enrich_from_queue`] fills them from the queue's files, which is where a task's life is written.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub claimed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub completed: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub updated: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub outcome: String,
    /// The acceptance criteria a `done` is checked against.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accept: Vec<String>,
    /// The commands that gate `done`; the count is what a reader needs to see.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub checks: usize,
    /// Parked on an event, and why.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub deferred_reason: String,
    /// The worklog: what was decided or found while the task was open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<TaskLogEntry>,
    /// A task a person asked for, which follows up no other task: taskq's `top_level` mark
    /// (#s606). A task filed before taskq had the marks carries neither.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub top_level: bool,
    /// The task this one follows up, by its queue id as taskq names it (`s431`): taskq's
    /// `follows_up` mark (#s606).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub follows_up: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// One worklog entry: when, by whom, and what.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TaskLogEntry {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ts: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub msg: String,
}

/// The session's task list, ordered by numeric id (falling back to string order).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TaskList {
    pub items: Vec<TaskItem>,
    /// How many descriptions cut at 8 KB the fold took from `taskq` records (#s1079): each such
    /// record makes the panel side want the journals' whole text, and when this grows a journal
    /// read it keeps no longer stands (`taskq_journal::session_records`). The op-log's alone: the
    /// panel side reads it from the fold, never from a merged list. Not drawn.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub cut_heard: u32,
    /// The `taskq` calls whose results came back without a record for every mutation they
    /// ran, in the order their results came (#s1053): piped or redirected away, run in the
    /// background, or cut short in a chain. The queue's journal still holds those records, and
    /// the panel side reads it for a session that has any, placing each record in the call that
    /// made it (#s1051). Not drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unheard: Vec<LostCall>,
    /// When the transcript last heard of each `taskq` task, by its row id (#s1068): the latest
    /// record a result printed for it, at the record's own time (taskq's clock, which the queue's
    /// `updated_at` for the same change carries), or the call whose command gave its status
    /// where the record was lost, at the call's time. The panel side sets it against the shared
    /// queue's `updated_at` ([`status_from_shared`]), so a queue's copy that has not caught up
    /// with what the transcript heard (a machine that has not fetched) never replaces it. Not
    /// drawn.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub heard: std::collections::BTreeMap<String, EpochSeconds>,
}

/// A `taskq` call whose records the transcript lost (#s1053), with what it still expected and
/// when it ran (#s1051), so a journal record can be placed in the call that made it
/// ([`recover_from_journal`](crate::engine::taskq::recover_from_journal)).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LostCall {
    /// The call's id.
    pub id: String,
    /// The tasks it named whose records did not come back, by number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<String>,
    /// How many of its creates and id-less mutations did not come back.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub anon: u32,
    /// How many of those are creates (#s1076): a call run in the background takes a create's
    /// record made after its result only for these, and only within five minutes of it
    /// (`taskq::BACKGROUND_WRITE_SECS`).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub creates: u32,
    /// When it was called, and when its result came: the times of their transcript lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called: Option<EpochSeconds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned: Option<EpochSeconds>,
    /// It ran in the background (#s1051 round 4): its result came back at once, and its records
    /// were made after, when the command finished.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
}

impl TaskList {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    /// The ids of the [`unheard`](Self::unheard) calls, in order.
    pub fn unheard_ids(&self) -> Vec<&str> {
        self.unheard.iter().map(|c| c.id.as_str()).collect()
    }
    pub(crate) fn sort(&mut self) {
        // An id may carry a queue prefix — `q27` for the taskq repo queue, `u12` for its
        // user tier, bare for the harness's own tools — so split it and sort by (prefix,
        // NUMBER). Sorting the whole string instead would file `q10` between `q1` and `q2`,
        // which is the one thing a numbered list must not do.
        fn key(id: &str) -> (&str, Option<u64>, &str) {
            let at = id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len());
            let (prefix, rest) = id.split_at(at);
            (prefix, rest.parse::<u64>().ok(), id)
        }
        self.items.sort_by(|a, b| {
            let (pa, na, sa) = key(&a.id);
            let (pb, nb, sb) = key(&b.id);
            pa.cmp(pb)
                .then(match (na, nb) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                })
                .then(sa.cmp(sb))
        });
    }
}

/// One task operation, as the L1 tokenizer saw it in the transcript — the unit the
/// [`TaskFold`] replays. Field options are "absent from the call input".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TaskOp {
    /// A `TaskCreate` call. The assigned id arrives later, in the RESULT text
    /// ("Created task #12: …"), joined by `tool_use_id`.
    Create {
        tool_use_id: String,
        subject: String,
        description: String,
        active_form: String,
        blocked_by: Vec<String>,
    },
    /// A `TaskUpdate` call — `task_id` from the input; only present fields change.
    /// The create→id join, recorded as an OP (#96). The id arrives in the tool RESULT
    /// ("Created task #12: …"), which is transcript data rather than a task op — so without
    /// this a replay strands every create in `pending` and rebuilds an EMPTY list, since
    /// `Update{task_id}` targets items that never landed. `None` ⇒ the create failed and its
    /// draft is dropped, which is what `on_tool_result` already does on an unparsable id.
    Resolve {
        tool_use_id: String,
        id: Option<String>,
    },
    Update {
        task_id: String,
        status: Option<String>,
        subject: Option<String>,
        description: Option<String>,
        active_form: Option<String>,
        add_blocks: Vec<String>,
        add_blocked_by: Vec<String>,
    },
    /// A `TodoWrite` call — the whole list, replacing whatever was there (#126).
    ///
    /// A SNAPSHOT, not an increment, and that is the point: `TodoWrite` carries no ids, so
    /// item *k* of one call has no relation to item *k* of the next, and the list must be
    /// able to SHRINK when a todo is dropped. An append-only op-log can express neither, so
    /// forcing it onto `Create`/`Update` would either strand everything in `pending` (no
    /// `Resolve` ids exist) or leave deleted todos behind forever.
    ///
    /// `tool_use_id` names the call when its result can still REFUSE it (#s69): the client
    /// validates a `TodoWrite` and may reject it, and a rejected list never stood. Absent for
    /// an agent whose results say nothing of failure (Codex), and in records written before.
    Snapshot {
        todos: Vec<Todo>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_use_id: Option<String>,
    },
    /// The `TodoWrite` call `tool_use_id` was REFUSED (#s69): its result came back an error,
    /// so the list it replaced is put back. Recorded, like [`Resolve`](Self::Resolve), because
    /// the refusal is transcript data rather than a task op — a replay of the log without it
    /// would rebuild the list the client never accepted.
    Retract { tool_use_id: String },
    /// Where a task stands among the others (#s606): taskq's two marks as a record states them,
    /// `top_level` (a task a person asked for) and `follows_up` (the task it follows up), both
    /// at once, so a later record that moves a task from one to the other replaces the first.
    /// It changes a task already on the list and never stands one up: a mark alone names no
    /// title.
    Lineage {
        task_id: String,
        top_level: bool,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        follows_up: String,
    },
    /// What a `taskq` call expects to hear back in its result (#s1053): a record for each task
    /// it names (`tasks`, by number), and `anon` more for its creates and id-less calls, whose
    /// task only the record names. Emitted at the CALL by
    /// [`taskq_create_ops`](crate::engine::taskq::taskq_create_ops); `at` is the call line's
    /// time, which the accumulator stamps ([`TaskOp::at`], #s1051), or the command's start where
    /// the adapter knows it. `background`: the command line sends its `taskq` call to the
    /// background, in a job the shell ends with a lone `&` (#s1051 round 4, #s1076). `creates`:
    /// how many of the `anon` are creates (#s1076).
    TaskqExpect {
        tool_use_id: String,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        anon: u32,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        creates: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tasks: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<EpochSeconds>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        background: bool,
    },
    /// The tasks the records in a call's RESULT name, by number (#s1053), except records no
    /// counted verb prints, such as a `log` or an `evidence` (#s1064), from
    /// [`taskq_ops`](crate::engine::taskq::taskq_ops). Set against the call's
    /// [`TaskqExpect`](Self::TaskqExpect); a result with no records emits none. `created`: how
    /// many of them are creates' records (#s1076).
    TaskqHeard {
        tool_use_id: String,
        tasks: Vec<String>,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        created: u32,
    },
    /// The call's result came back short of what it expected (#s1053): its records were piped
    /// or redirected away, it ran in the background, or a chain stopped. Recorded by
    /// [`TaskFold::on_tool_result`], like [`Resolve`](Self::Resolve), because the result is
    /// transcript data rather than a task op. Lands the call in [`TaskList::unheard`]; `at` is
    /// the result line's time (#s1051). `background`: the result says the command went on in the
    /// background, so its records come after it (#s1051 round 4).
    TaskqUnheard {
        tool_use_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<EpochSeconds>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        background: bool,
    },
    /// The transcript heard of the `taskq` task `task_id` at `at` (#s1068): a record a result
    /// printed, at the record's own time ([`taskq_ops`](crate::engine::taskq::taskq_ops)), or a
    /// state verb's command, which gives the task's status whether or not its record comes back,
    /// at the call line's time, which the accumulator stamps ([`TaskOp::at`],
    /// [`taskq_create_ops`](crate::engine::taskq::taskq_create_ops)). Kept in
    /// [`TaskList::heard`], the latest per task; with no time it keeps nothing.
    TaskqSeen {
        task_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<EpochSeconds>,
    },
    /// The client moved the call's command to the background (#s1076), so the records its
    /// `taskq` calls print come after its result. The adapter says so where its client writes it
    /// beside the result's text (Claude Code's `backgroundTaskId`, the Qoder CLI's result of
    /// `kind` "backgrounded"), ahead of the result; a call that expects nothing ignores it.
    TaskqMoved { tool_use_id: String },
}

impl TaskOp {
    /// This op stamped with the time of the transcript line it came on, when it is a `taskq`
    /// call's op that keeps one and has none yet (#s1051); `None` for any other op. Stamped
    /// before it is applied, so the op the fold records carries the time and a replay of the log
    /// places a journal record as the fold did.
    pub fn at(&self, ts: Option<EpochSeconds>) -> Option<TaskOp> {
        match self {
            TaskOp::TaskqExpect {
                tool_use_id,
                anon,
                creates,
                tasks,
                at: None,
                background,
            } => Some(TaskOp::TaskqExpect {
                tool_use_id: tool_use_id.clone(),
                anon: *anon,
                creates: *creates,
                tasks: tasks.clone(),
                at: ts,
                background: *background,
            }),
            TaskOp::TaskqUnheard {
                tool_use_id,
                at: None,
                background,
            } => Some(TaskOp::TaskqUnheard {
                tool_use_id: tool_use_id.clone(),
                at: ts,
                background: *background,
            }),
            TaskOp::TaskqSeen { task_id, at: None } => Some(TaskOp::TaskqSeen {
                task_id: task_id.clone(),
                at: ts,
            }),
            _ => None,
        }
    }
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

/// Keep `at` as when the transcript heard of `task_id`, unless it heard of it later already
/// ([`TaskList::heard`], #s1068).
pub fn heard_at(
    heard: &mut std::collections::BTreeMap<String, EpochSeconds>,
    task_id: &str,
    at: EpochSeconds,
) {
    let kept = heard.entry(task_id.to_string()).or_insert(at);
    if at > *kept {
        *kept = at;
    }
}

/// A `taskq` call whose result has not yet answered for every record it expects (#s1053).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Expecting {
    tool_use_id: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    anon: u32,
    /// How many of the `anon` are creates (#s1076).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    creates: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tasks: Vec<String>,
    /// When it was called (#s1051).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    called: Option<EpochSeconds>,
    /// Its command line sent it to the background (#s1051 round 4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    background: bool,
}

/// What is left of a text a `taskq` record cut, without its ellipsis, or `None` for a text no
/// record cut (#s1053, #s1058): taskq ends a text it cuts with `…` at 120 characters (a subject,
/// an active form), or 8192 for a description, counting characters. Only those two lengths
/// count, so a real text that happens to end in an ellipsis is never taken for a cut one.
pub fn cut_head(text: &str) -> Option<&str> {
    text.strip_suffix('…')
        .filter(|head| matches!(head.chars().count(), 119 | 8191))
}

/// Whether `text` is a description a `taskq` record cut at 8 KB ([`cut_head`]), which the
/// journal's copy may hold whole (#s1058).
pub fn cut_brief(text: &str) -> bool {
    cut_head(text).is_some_and(|head| head.chars().count() == 8191)
}

/// Whether `new` is a copy of `old` that a `taskq` record cut (#s1053): a cut copy never
/// replaces the whole text a command gave.
fn cut_of(new: &str, old: &str) -> bool {
    cut_head(new).is_some_and(|head| old.len() > head.len() && old.starts_with(head))
}

/// One entry of a [`TaskOp::Snapshot`] — the neutral shape a `TodoWrite` item maps onto.
///
/// A struct rather than a tuple because this is a PERSISTED schema (#96): the meta stream
/// carries these, and a named field can be added later without the reader guessing which
/// slot moved.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Todo {
    /// The todo's text. The tool spells this `description` or `content` depending on the
    /// caller's version — measured across 6323 real items, 5285 vs 1048, never both.
    pub text: String,
    pub status: String,
    /// The in-progress phrasing ("正在读取…"), when the caller sends one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active_form: String,
}

/// The op-log reducer: replays [`TaskOp`]s (and watches tool results for the create→id
/// join) into a point-in-time [`TaskList`]. Maintained by the accumulator as messages
/// fold — live sessions grow it; a finished transcript yields its final state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TaskFold {
    list: TaskList,
    /// `TaskCreate` calls whose id hasn't arrived yet: `tool_use_id` → draft item. **Derived,
    /// never persisted** (#96): it is exactly the creates with no matching `Resolve`.
    pending: Vec<(String, TaskItem)>,
    /// The items the latest [`Snapshot`](TaskOp::Snapshot) that names its call replaced,
    /// under that call's id, until its result says whether the client took it (#s69): a
    /// [`Retract`](TaskOp::Retract) puts them back. Serialized with the fold, never skipped —
    /// a checkpoint taken between a call and its result must still be able to retract it, and
    /// a skipped field would come back empty — and rebuilt by a replay of the log, which sets
    /// it in the same arm that applies the snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<(String, Vec<TaskItem>)>,
    /// `taskq` calls whose results have not yet answered for every record they expect
    /// (#s1053). A call leaves when its records are all heard, or when its result comes back
    /// short and lands it in [`TaskList::unheard`]; one still running stays. Serialized with
    /// the fold, like `held`, so a checkpoint between a call and its result still knows it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    expecting: Vec<Expecting>,
    /// Ops applied since the last [`drain_recorded`](Self::drain_recorded) — the meta record's
    /// delta. Not part of the fold's value, so it is skipped by serde and by `PartialEq`.
    #[serde(skip)]
    recorded: Vec<TaskOp>,
}

impl TaskFold {
    /// Apply an op, and RECORD it for the meta stream (#96) — the caller drains
    /// `recorded` at each committing drain. Separated from [`apply_recorded`](Self::apply_recorded) so a replay of
    /// the persisted log does not re-record what it is replaying.
    pub fn apply(&mut self, op: &TaskOp) {
        // A `Snapshot` that says nothing new is not recorded (#126). `TodoWrite` is rewritten
        // constantly — 268 calls in one measured session, most of them the identical list —
        // and every recorded op is persisted into the meta stream (#96). Dropping the no-ops
        // keeps the stream proportional to what actually CHANGED. Applying it is still fine
        // (it is idempotent), so only the recording is skipped.
        if let TaskOp::Snapshot { .. } = op {
            let mut probe = self.clone();
            probe.apply_recorded(op);
            if probe.list == self.list {
                return;
            }
        }
        self.recorded.push(op.clone());
        self.apply_recorded(op);
    }

    /// Apply without recording — the replay path.
    pub fn apply_recorded(&mut self, op: &TaskOp) {
        match op {
            TaskOp::Create {
                tool_use_id,
                subject,
                description,
                active_form,
                blocked_by,
            } => {
                self.pending.push((
                    tool_use_id.clone(),
                    TaskItem {
                        id: String::new(),
                        subject: subject.clone(),
                        description: description.clone(),
                        active_form: active_form.clone(),
                        status: TaskStatus::Pending,
                        blocks: Vec::new(),
                        blocked_by: blocked_by.clone(),
                        // A transcript records none of a task's LIFE — who holds it, when it
                        // moved, what came of it. The queue's files do, and `enrich` fills
                        // them in (#125).
                        ..TaskItem::default()
                    },
                ));
            }
            TaskOp::Resolve { tool_use_id, id } => self.join(tool_use_id, id.as_deref()),
            TaskOp::Update {
                task_id,
                status,
                subject,
                description,
                active_form,
                add_blocks,
                add_blocked_by,
            } => {
                let items = &mut self.list.items;
                let item = match items.iter_mut().find(|t| &t.id == task_id) {
                    Some(t) => t,
                    None => {
                        // An update for a task we never saw created (created before
                        // this transcript / by another session) — materialize a stub
                        // so its status still shows.
                        //
                        // The subject stays EMPTY on purpose (#125). It is not recoverable:
                        // the tool result carries only "Updated task #5 status", and the
                        // on-disk store is keyed by session with per-queue integer ids that
                        // COLLIDE — measured, `#8` is "P1: agent-agnostic applications" in
                        // one queue and "Fix pre-existing docscroll fixture regression" in
                        // another. Scanning sibling task directories for a matching id would
                        // attach a confidently WRONG title, which is worse than none. The
                        // frontends render the absence honestly instead.
                        items.push(TaskItem {
                            id: task_id.clone(),
                            ..TaskItem::default()
                        });
                        items.last_mut().unwrap()
                    }
                };
                if let Some(s) = status {
                    item.status = TaskStatus::parse(s);
                }
                // Each cut copy heard counts, whether or not the row takes it (#s1079): a copy
                // the same as the row's may stand for a different whole text.
                if description.as_deref().is_some_and(cut_brief) {
                    self.list.cut_heard += 1;
                }
                // A `taskq` record's cut copy never replaces the whole text (#s1053).
                if let Some(s) = subject.as_ref().filter(|s| !cut_of(s, &item.subject)) {
                    item.subject = s.clone();
                }
                if let Some(s) = description
                    .as_ref()
                    .filter(|s| !cut_of(s, &item.description))
                {
                    item.description = s.clone();
                }
                if let Some(s) = active_form
                    .as_ref()
                    .filter(|s| !cut_of(s, &item.active_form))
                {
                    item.active_form = s.clone();
                }
                for b in add_blocks {
                    if !item.blocks.contains(b) {
                        item.blocks.push(b.clone());
                    }
                }
                for b in add_blocked_by {
                    if !item.blocked_by.contains(b) {
                        item.blocked_by.push(b.clone());
                    }
                }
                self.list.sort();
            }
            TaskOp::Snapshot { todos, tool_use_id } => {
                // Replace-all — but only over a list this op is entitled to own. A session
                // mixing `TaskCreate` with `TodoWrite` would otherwise have its op-log list
                // wiped by the first snapshot. Measured across 133 Claude transcripts: none
                // use `TodoWrite`, and none mix the two — so this guard is for the future,
                // and it degrades by ignoring the snapshot rather than by losing tasks.
                if !Self::is_snapshot_built(&self.list) {
                    return;
                }
                let replaced = std::mem::take(&mut self.list.items);
                self.held = tool_use_id.clone().map(|id| (id, replaced));
                self.list.items = todos
                    .iter()
                    .enumerate()
                    .map(|(i, t)| TaskItem {
                        id: i.to_string(),
                        subject: t.text.clone(),
                        active_form: t.active_form.clone(),
                        status: TaskStatus::parse(&t.status),
                        ..TaskItem::default()
                    })
                    .collect();
                // Already in index order, and `sort` would reorder "10" before "2" only if
                // the ids were non-numeric — they are indices, so sorting is a no-op that
                // keeps the invariant honest if that ever changes.
                self.list.sort();
            }
            TaskOp::Retract { tool_use_id } => {
                if self.held.as_ref().is_some_and(|(id, _)| id == tool_use_id) {
                    if let Some((_, items)) = self.held.take() {
                        self.list.items = items;
                    }
                }
            }
            TaskOp::Lineage {
                task_id,
                top_level,
                follows_up,
            } => {
                if let Some(item) = self.list.items.iter_mut().find(|t| &t.id == task_id) {
                    item.top_level = *top_level;
                    item.follows_up = follows_up.clone();
                }
            }
            TaskOp::TaskqExpect {
                tool_use_id,
                anon,
                creates,
                tasks,
                at,
                background,
            } => {
                self.expecting.retain(|e| &e.tool_use_id != tool_use_id);
                if *anon > 0 || !tasks.is_empty() {
                    self.expecting.push(Expecting {
                        tool_use_id: tool_use_id.clone(),
                        anon: *anon,
                        creates: *creates,
                        tasks: tasks.clone(),
                        called: *at,
                        background: *background,
                    });
                }
            }
            // A record for a task the call named answers for it; any other record (a create's,
            // an id-less claim's) answers for one of its anonymous ones. An echo of another
            // call's record can stand in for a lost one only where the call left room for it.
            TaskOp::TaskqHeard {
                tool_use_id,
                tasks,
                created,
            } => {
                let Some(pos) = self
                    .expecting
                    .iter()
                    .position(|e| &e.tool_use_id == tool_use_id)
                else {
                    return;
                };
                let e = &mut self.expecting[pos];
                for t in tasks {
                    if let Some(i) = e.tasks.iter().position(|x| x == t) {
                        e.tasks.remove(i);
                    } else if e.anon > 0 {
                        e.anon -= 1;
                    }
                }
                e.creates = e.creates.saturating_sub(*created).min(e.anon);
                if e.anon == 0 && e.tasks.is_empty() {
                    self.expecting.remove(pos);
                }
            }
            TaskOp::TaskqMoved { tool_use_id } => {
                if let Some(e) = self
                    .expecting
                    .iter_mut()
                    .find(|e| &e.tool_use_id == tool_use_id)
                {
                    e.background = true;
                }
            }
            // The call keeps what it still expected and when it ran, so the panel side can place
            // a journal record in it (#s1051).
            TaskOp::TaskqUnheard {
                tool_use_id,
                at,
                background,
            } => {
                let pos = self
                    .expecting
                    .iter()
                    .position(|e| &e.tool_use_id == tool_use_id);
                let e = pos.map(|p| self.expecting.remove(p)).unwrap_or_default();
                if !self.list.unheard.iter().any(|c| &c.id == tool_use_id) {
                    self.list.unheard.push(LostCall {
                        id: tool_use_id.clone(),
                        tasks: e.tasks,
                        anon: e.anon,
                        creates: e.creates,
                        called: e.called,
                        returned: *at,
                        background: e.background || *background,
                    });
                }
            }
            TaskOp::TaskqSeen { task_id, at } => {
                if let Some(at) = *at {
                    heard_at(&mut self.list.heard, task_id, at);
                }
            }
        }
    }

    /// Whether `list` is one a [`Snapshot`](TaskOp::Snapshot) may replace: empty, or built by
    /// an earlier snapshot.
    ///
    /// DERIVED rather than tracked, on purpose. A flag would have to survive the checkpoint
    /// path, which serializes `TaskFold` wholesale — a `#[serde(skip)]` field would silently
    /// come back `false` after a checkpoint and quietly stop the todo list updating. The
    /// shape of the ids answers the question with no state at all: a snapshot numbers its
    /// items `0..n`, while op-log ids are server-assigned and start at **1**, so any real
    /// op-log list fails at index 0.
    fn is_snapshot_built(list: &TaskList) -> bool {
        list.items
            .iter()
            .enumerate()
            .all(|(i, t)| t.id == i.to_string())
    }

    /// Feed every tool result through here: a pending `TaskCreate`'s result text
    /// ("Created task #12: …") assigns the draft its id and lands it in the list.
    ///
    /// The join is RECORDED as a [`TaskOp::Resolve`] (#96), because the id arrives in
    /// transcript data rather than in an op — without it a replay of the log strands every
    /// create in `pending` and rebuilds an empty list.
    pub fn on_tool_result(&mut self, tool_use_id: &str, text: &str) {
        self.on_tool_result_at(tool_use_id, text, None);
    }

    /// [`on_tool_result`](Self::on_tool_result), with the time of the result's transcript line,
    /// which a `taskq` call that lost its records keeps (#s1051).
    pub fn on_tool_result_at(&mut self, tool_use_id: &str, text: &str, at: Option<EpochSeconds>) {
        // A `taskq` call still expecting records when its result arrives has lost them
        // (#s1053): its own records came as ops ahead of this result, and answered for what
        // they could.
        if self.expecting.iter().any(|e| e.tool_use_id == tool_use_id) {
            self.apply(&TaskOp::TaskqUnheard {
                tool_use_id: tool_use_id.to_string(),
                at,
                // Claude Code's result for a Bash call run with `run_in_background`; the
                // adapter says so of a move the text does not name (`TaskqMoved`, #s1076).
                background: text.contains("Command running in background with ID:"),
            });
        }
        if !self.pending.iter().any(|(id, _)| id == tool_use_id) {
            return; // not a create we are waiting on — record nothing
        }
        let id = text
            .split('#')
            .nth(1)
            .map(|r| {
                r.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        self.apply(&TaskOp::Resolve {
            tool_use_id: tool_use_id.to_string(),
            id,
        });
    }

    /// Feed every tool result's FAILURE flag through here, before
    /// [`on_tool_result`](Self::on_tool_result) (#s69). A `TodoWrite` the client refused — its
    /// result an error — never stood, so the list it replaced comes back, recorded as a
    /// [`TaskOp::Retract`]. One it took changes nothing, and `held` stays until the next
    /// snapshot: an acceptance records no op, so letting it go here would leave a live fold and
    /// its replay differing, while only a refusal of that same call ever reads it. Measured
    /// before this: a Qwenwork session whose refused `TodoWrite` held the pane for four records,
    /// until the agent sent the corrected list; one that ends on the refusal kept it for good.
    pub fn on_tool_outcome(&mut self, tool_use_id: &str, is_error: Option<bool>) {
        if is_error == Some(true) && self.held.as_ref().is_some_and(|(id, _)| id == tool_use_id) {
            self.apply(&TaskOp::Retract {
                tool_use_id: tool_use_id.to_string(),
            });
        }
    }

    /// Land a pending create under `id`, or drop it when the create failed (`None`).
    fn join(&mut self, tool_use_id: &str, id: Option<&str>) {
        let Some(pos) = self.pending.iter().position(|(k, _)| k == tool_use_id) else {
            return;
        };
        let (_, mut item) = self.pending.remove(pos);
        let Some(id) = id else {
            return; // the create failed — no id, no task
        };
        item.id = id.to_string();
        // A re-created id replaces the older item (shouldn't happen; be idempotent) — but
        // resolving must not ERASE what was already known about that id. A `taskq` create
        // record stands its task up before its draft resolves (so a lost draft is still a
        // titled row), and it now carries the description too; a draft whose command half
        // the shell ate would otherwise blank both on the way in. So the draft wins field by
        // field where it HAS something, and the standing row survives where it does not:
        // the command is exact and unbounded, the record is the floor.
        if let Some(prev) = self.list.items.iter().find(|t| t.id == item.id) {
            for (into, from) in [
                (&mut item.subject, &prev.subject),
                (&mut item.description, &prev.description),
                (&mut item.active_form, &prev.active_form),
            ] {
                if into.is_empty() {
                    *into = from.clone();
                }
            }
            if item.blocked_by.is_empty() {
                item.blocked_by = prev.blocked_by.clone();
            }
            if item.blocks.is_empty() {
                item.blocks = prev.blocks.clone();
            }
            if !item.top_level && item.follows_up.is_empty() {
                item.top_level = prev.top_level;
                item.follows_up = prev.follows_up.clone();
            }
            // Status is the stub's: a create draft is always `Pending`, and the row may
            // already have moved on (a `done` read before its create, on a resumed view).
            item.status = prev.status;
        }
        self.list.items.retain(|t| t.id != item.id);
        self.list.items.push(item);
        self.list.sort();
    }

    /// Take the ops applied since the last call — the meta record's `task_ops` (#96).
    pub fn drain_recorded(&mut self) -> Vec<TaskOp> {
        std::mem::take(&mut self.recorded)
    }

    pub fn snapshot(&self) -> &TaskList {
        &self.list
    }
    pub fn is_empty(&self) -> bool {
        self.list.items.is_empty() && self.pending.is_empty()
    }
}

/// Merge the live on-disk state over the op-log reconstruction: disk wins per task id
/// (it is the queue's current truth and carries full detail); op-log items fill in for
/// pruned/gc'd files. The result keeps id order, and the op-log's
/// [`unheard`](TaskList::unheard) calls.
/// **This viewer MIRRORS the agent's task store; it is not the archive of record.**
///
/// Recorded because the tempting fix keeps presenting itself (owner decision, #155). Claude
/// Code DELETES a task's JSON when it completes — the queue directory holds only the open
/// ones — so a task completed in an earlier session has no subject in any local source: no
/// `Create` op in this transcript, no file on disk, nothing in the transcript text. It is
/// therefore easy to propose that the durable meta stream (#96) retain every subject it has
/// ever seen, so titles survive the agent pruning them.
///
/// Don't. That would make the viewer a second source of truth for data its subject
/// deliberately discards, and quietly commit it to a durability promise it never made. When a
/// title is gone, the honest render is [`TaskItem::subject`] left empty and the frontends
/// saying so (#125) — a visible gap, not an invented one.
pub fn merged(oplog: &TaskList, disk: Option<TaskList>) -> TaskList {
    let Some(disk) = disk else {
        return oplog.clone();
    };
    let mut out = disk;
    // The calls whose `taskq` records were lost are the op-log's alone: no task file names
    // them (#s1053). So is when the transcript heard of each task (#s1068).
    out.unheard = oplog.unheard.clone();
    out.heard = oplog.heard.clone();
    for t in &oplog.items {
        if !out.items.iter().any(|d| d.id == t.id) {
            out.items.push(t.clone());
        }
    }
    out.sort();
    out
}

/// Bring a `taskq` task up to date from the queue's own files
/// ([`queue_tasks`](crate::engine::taskq::queue_tasks)) — **enrich only** in the sense that
/// this never adds a task and never removes one. It fills text the transcript lacks, and it
/// takes STATUS from disk outright, because the queue is where a task's current state lives.
///
/// Why the transcript has gaps at all: since taskq rev 5 a create's or an update's record
/// carries the description, cut at 8192 characters, but a record from before rev 5 carries
/// none, and a record piped or redirected away never reached the transcript. Then the fold has
/// only the COMMAND, and a description built in a shell variable, a heredoc or `$(cat …)` was
/// consumed by the shell before taskq ran. There is nothing to recover from the transcript in
/// that case; the queue's file has it, where this machine holds the queue, and the journals have
/// a lost record's (`recover_from_journal`, #s1051).
///
/// Deliberately NOT [`merged`]'s "disk wins, and disk may add". That contract fits a
/// SESSION-scoped store (`~/.claude/tasks/<session-id>/`), where every file belongs to the
/// session being viewed. A taskq queue is REPO-scoped and shared across sessions and agents,
/// so letting it add rows would show every session in a repo the whole team's queue, and
/// letting it win would let one queue's text overwrite another's on a bare numeric-id
/// collision.
///
/// The id is therefore not enough to match on, and the SUBJECT is the discriminator: a queue
/// item enriches an op-log item only when their subjects agree. Records truncate a subject to
/// ~120 chars with a trailing `…`, so a truncated op-log subject matches a disk subject it is
/// a prefix of.
///
/// An op-log item with an EMPTY subject is never enriched, on purpose. That is the #125 stub
/// — a task this transcript saw only a state op for — and it carries no evidence of WHICH
/// task it is beyond a bare id. Filling it from whatever holds that id in the repo's queue
/// would be inventing the identification, which is the same line [`merged`]'s doc draws.
pub fn enrich_from_queue(list: &mut TaskList, queue: &TaskList) {
    for item in &mut list.items {
        // A row with a subject must AGREE on it: that is what stops a queue task #7 with
        // different text from overwriting yours. A row WITHOUT one — a #125 stub, left by a
        // state op whose create this transcript never saw — matches on the id alone, and
        // takes the subject too.
        //
        // That is safe now for the same reason status is: a taskq id is namespaced `q<n>`,
        // so it cannot be a native task's number. The "a stub's subject is not recoverable"
        // doctrine was written for the native tools, where a bare `5` really is ambiguous.
        // Here the queue has exactly one #33, and it knows what it is called.
        let Some(disk) = queue.items.iter().find(|d| {
            d.id == item.id && (item.subject.is_empty() || same_subject(&item.subject, &d.subject))
        }) else {
            continue;
        };
        if item.subject.is_empty() {
            item.subject = disk.subject.clone();
        }
        if item.description.is_empty() {
            item.description = disk.description.clone();
        }
        if item.active_form.is_empty() {
            item.active_form = disk.active_form.clone();
        }
        // STATUS comes from disk outright, not only when the op-log lacks one. A task is
        // usually finished by a LATER session than the one that filed it — reported on a
        // crux-web session whose transcript holds nothing but the creates, so the panel
        // showed 12 tasks pending that the queue had long since completed.
        //
        // This is `merged`'s own rule ("disk wins per task id — it is the queue's current
        // truth"), which enrichment could not follow while a taskq id was a bare number that
        // might belong to a native task. Since ids are namespaced `q<n>` a match is
        // unambiguous, so the reason for holding back is gone.
        item.status = disk.status;
        // A task's LIFE comes from disk outright too (#125), for the same reason: a transcript
        // records none of it, and the queue file is where it is written. Owner, the three
        // stamps, what the task asked for, what came of it, what was noted along the way.
        item.owner = disk.owner.clone();
        item.created = disk.created.clone();
        item.claimed = disk.claimed.clone();
        item.completed = disk.completed.clone();
        item.updated = disk.updated.clone();
        item.outcome = disk.outcome.clone();
        item.accept = disk.accept.clone();
        item.checks = disk.checks;
        item.deferred = disk.deferred;
        item.deferred_reason = disk.deferred_reason.clone();
        item.log = disk.log.clone();
        // The marks are the queue's too (#s606): a later `--follows-up` edit is written there.
        // A file from before the marks says nothing of them, and the transcript's stand.
        if disk.top_level || !disk.follows_up.is_empty() {
            item.top_level = disk.top_level;
            item.follows_up = disk.follows_up.clone();
        }
        if item.blocked_by.is_empty() {
            item.blocked_by = disk.blocked_by.clone();
        }
        if item.blocks.is_empty() {
            item.blocks = disk.blocks.clone();
        }
    }
}

/// Whether `id` is a row of a shared `taskq` queue: `s` and the task's number (#s1068).
pub fn is_shared_id(id: &str) -> bool {
    id.strip_prefix('s')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Bring a shared-queue row's STATUS up to date from the queue's listing (#s1068), as
/// [`enrich_from_queue`] does a repository queue's row from its file. The queue is where a task's
/// current state lives, and a session that moved a task out of the transcript's sight (a
/// script's `taskq release`, a piped call whose record the journals did not place) left its row
/// showing what the transcript last heard.
///
/// Unlike a repository queue's files, a shared queue on this machine is only as fresh as its last
/// fetch, so its status is taken only where the queue changed the task at or after the time the
/// transcript last heard of it ([`TaskList::heard`]): a `done` the transcript heard, viewed on a
/// machine whose copy still says in progress, stays done. A row with no such time takes nothing.
/// Only the status is taken, never a row: the queue holds every agent's tasks. And only where
/// the row's subject agrees with the queue's: a row with no subject (a stub a lost
/// `cd ../x && taskq done s8 > /dev/null` can leave, from another repository's queue) takes
/// nothing, where `enrich_from_queue` lets a stub match on its id.
///
/// The two times are compared in whole seconds, taskq's own resolution: its records and
/// `updated_at` carry no fraction, while a state verb's call line carries milliseconds. Compared
/// exactly, a change taskq wrote in the call line's own second read as older than the call, so a
/// recurring task's `done` (whose `run` record puts it back to pending) left its row completed or
/// pending by which side of a second taskq finished on (round 2). Read in taskq's seconds, a
/// queue's change in the same second as what the transcript heard counts as at or after it, and
/// so a stale copy changed in that same second would be taken too; taskq's times cannot tell them
/// apart.
pub fn status_from_shared(list: &mut TaskList, queue: &TaskList) {
    let TaskList { items, heard, .. } = list;
    for item in items.iter_mut() {
        if !is_shared_id(&item.id) || item.subject.is_empty() {
            continue;
        }
        let Some(&heard) = heard.get(&item.id) else {
            continue;
        };
        let Some(disk) = queue
            .items
            .iter()
            .find(|d| d.id == item.id && same_subject(&item.subject, &d.subject))
        else {
            continue;
        };
        if crate::engine::time::epoch_secs(&disk.updated).is_some_and(|at| at >= heard.floor()) {
            item.status = disk.status;
        }
    }
}

/// Whether an op-log subject and a disk subject name the same task, allowing for the record's
/// ~120-char truncation (`…` is one char, so `strip_suffix` is exact).
fn same_subject(oplog: &str, disk: &str) -> bool {
    oplog == disk
        || oplog
            .strip_suffix('…')
            .is_some_and(|head| !head.is_empty() && disk.starts_with(head))
}

/// Parse ONE on-disk task file's JSON (Claude's `<n>.json` schema: `{id, subject,
/// description, activeForm, status, blocks, blockedBy}`) into a [`TaskItem`]. Shared by
/// the Claude adapter's `load_tasks`; agent-neutral in shape (an agent with a different
/// store maps its own format onto [`TaskItem`] in its adapter).
pub fn task_from_json(v: &serde_json::Value) -> Option<TaskItem> {
    let s = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let list = |k: &str| -> Vec<String> {
        v.get(k)
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    let id = s("id");
    if id.is_empty() {
        return None;
    }
    // taskq writes a task's `--meta` pairs under `metadata` (measured: every one of 248 files
    // in a user queue, none under `meta`), and a value it knows the type of as that type
    // (`"top_level": true`), so a flag reads as the boolean or its word.
    let meta = v.get("metadata").or_else(|| v.get("meta"));
    let meta_str = |k: &str| {
        meta.and_then(|m| m.get(k))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let meta_flag = |k: &str| {
        meta.and_then(|m| m.get(k))
            .is_some_and(|x| x.as_bool() == Some(true) || x.as_str() == Some("true"))
    };
    let log = v
        .get("log")
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .map(|e| TaskLogEntry {
                    ts: e
                        .get("ts")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    by: e
                        .get("by")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    msg: e
                        .get("msg")
                        .or_else(|| e.get("message"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                })
                .filter(|e| !e.msg.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(TaskItem {
        id,
        subject: s("subject"),
        description: s("description"),
        active_form: s("activeForm"),
        status: TaskStatus::parse(&s("status")),
        blocks: list("blocks"),
        blocked_by: list("blockedBy"),
        owner: s("owner"),
        created: s("created_at"),
        claimed: s("claimed_at"),
        completed: s("completed_at"),
        updated: s("updated_at"),
        outcome: s("outcome"),
        accept: list("accept"),
        checks: v
            .get("checks")
            .and_then(serde_json::Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0),
        // taskq parks a task with `--meta deferred=true` and says why beside it.
        deferred: meta_flag("deferred"),
        deferred_reason: meta_str("deferred_reason"),
        log,
        top_level: meta_flag("top_level"),
        follows_up: meta_str("follows_up"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create(id: &str, subject: &str) -> (TaskOp, String, String) {
        let tuid = format!("toolu_{id}");
        (
            TaskOp::Create {
                tool_use_id: tuid.clone(),
                subject: subject.into(),
                description: format!("{subject} — details"),
                active_form: String::new(),
                blocked_by: Vec::new(),
            },
            tuid,
            format!("Created task #{id}: {subject}"),
        )
    }

    /// The op-log round trip: create (id joined from the result text) → status
    /// updates → dependency edges; an update for a never-created id materializes a
    /// stub; the list stays in numeric id order.
    #[test]
    fn oplog_replays_create_update_and_stubs() {
        let mut f = TaskFold::default();
        let (op, tuid, result) = create("12", "fix the parser");
        f.apply(&op);
        assert!(f.snapshot().is_empty(), "no id yet — still a draft");
        f.on_tool_result(&tuid, &result);
        assert_eq!(f.snapshot().items.len(), 1);
        assert_eq!(f.snapshot().items[0].id, "12");
        assert_eq!(f.snapshot().items[0].status, TaskStatus::Pending);

        f.apply(&TaskOp::Update {
            task_id: "12".into(),
            status: Some("in_progress".into()),
            subject: None,
            description: None,
            active_form: Some("Fixing the parser".into()),
            add_blocks: vec![],
            add_blocked_by: vec!["9".into()],
        });
        let t = &f.snapshot().items[0];
        assert_eq!(t.status, TaskStatus::InProgress);
        assert_eq!(t.active_form, "Fixing the parser");
        assert_eq!(t.blocked_by, vec!["9"]);

        // An update for an unseen id → stub, sorted numerically before 12.
        f.apply(&TaskOp::Update {
            task_id: "9".into(),
            status: Some("completed".into()),
            subject: None,
            description: None,
            active_form: None,
            add_blocks: vec![],
            add_blocked_by: vec![],
        });
        let ids: Vec<&str> = f.snapshot().items.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["9", "12"], "numeric id order");
        assert_eq!(f.snapshot().items[0].status, TaskStatus::Completed);
    }

    /// Disk wins per id; op-log items survive for pruned files; order holds.
    /// The repo queue fills GAPS, and nothing else. A `taskq create` whose description was
    /// built in a shell variable, and whose record carries none (one from before taskq rev 5),
    /// leaves the op-log with a subject and no text; the queue's file has the text. Everything
    /// else about the row stays the transcript's.
    ///
    /// The subject is the discriminator, not the id: a taskq queue is REPO-scoped, so a bare
    /// numeric id collides across queues and across a session's own native tasks. Each guard
    /// below is a way that could go wrong.
    #[test]
    fn the_queue_supplies_status_and_fills_missing_text() {
        let item = |id: &str, subject: &str, desc: &str, active: &str| TaskItem {
            id: id.into(),
            subject: subject.into(),
            description: desc.into(),
            active_form: active.into(),
            ..Default::default()
        };
        let mut list = TaskList {
            items: vec![
                // The reported case: subject survived, description was eaten by the shell,
                // and the record (before rev 5) carried none.
                item("1", "Land the seam move", "", ""),
                // Half a row: the description survived, the active form did not. Pins
                // FILL rather than OVERWRITE — the queue supplies the missing half and
                // leaves the half the transcript carried.
                item("2", "Wire codex", "from the command line", ""),
                // Same id, different task — another queue, or a native task. Not ours.
                item("3", "Something else entirely", "", ""),
                // A #125 stub: a state op whose create this transcript never saw. The
                // queue knows what #4 is called, and a `q`-namespaced id cannot belong to a
                // native task, so the stub takes its name from disk.
                item("4", "", "", ""),
                // A subject the record truncated; disk has it in full.
                item(
                    "5",
                    "A subject long enough that the record cut it o…",
                    "",
                    "",
                ),
            ],
            ..Default::default()
        };
        let mut queue = TaskList {
            items: vec![
                item("1", "Land the seam move", "the brief, in full", "Moving"),
                item("2", "Wire codex", "the queue's copy", "Queued form"),
                item(
                    "3",
                    "A completely different task",
                    "not this one's text",
                    "No",
                ),
                item("4", "Named by the queue", "its brief", "Doing it"),
                item(
                    "5",
                    "A subject long enough that the record cut it off here",
                    "matched through the truncation",
                    "",
                ),
                // Present in the queue, absent from the transcript: never added.
                item("9", "Someone else's task", "not this session's", ""),
            ],
            ..Default::default()
        };
        // The queue also knows a status the transcript cannot: a task is usually FINISHED by
        // a later session than the one that filed it. Reported on a crux-web session holding
        // nothing but the creates, where 12 long-completed tasks rendered pending.
        list.items
            .push(item("6", "Filed here, finished elsewhere", "", ""));
        queue.items.push(TaskItem {
            status: TaskStatus::Completed,
            ..item("6", "Filed here, finished elsewhere", "the brief", "")
        });
        // …but only where the subject agrees, exactly as for text.
        list.items.push(item("7", "Ours", "", ""));
        queue.items.push(TaskItem {
            status: TaskStatus::Completed,
            ..item("7", "Someone else's #7", "", "")
        });
        enrich_from_queue(&mut list, &queue);
        let by = |id: &str| list.items.iter().find(|t| t.id == id).unwrap().clone();
        assert_eq!(
            by("6").status,
            TaskStatus::Completed,
            "the queue is where a task's current state lives"
        );
        assert_eq!(
            by("7").status,
            TaskStatus::Pending,
            "…and the subject still decides whether it is the same task"
        );
        list.items.retain(|t| t.id != "6" && t.id != "7");
        let seen: Vec<(&str, &str, &str)> = list
            .items
            .iter()
            .map(|t| {
                (
                    t.id.as_str(),
                    t.description.as_str(),
                    t.active_form.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("1", "the brief, in full", "Moving"),
                ("2", "from the command line", "Queued form"),
                ("3", "", ""),
                ("4", "its brief", "Doing it"),
                ("5", "matched through the truncation", ""),
            ],
            "gaps filled where the subject agrees (or the row has none); nothing added"
        );
        // …and the stub is NAMED, which is the half the tuple above does not show. A row
        // with a `q` id and no subject can only be that queue's task of that number.
        assert_eq!(
            list.items
                .iter()
                .find(|t| t.id == "4")
                .map(|t| t.subject.as_str()),
            Some("Named by the queue"),
            "a titleless stub takes its name from the queue"
        );
        assert_eq!(
            list.items
                .iter()
                .find(|t| t.id == "3")
                .map(|t| t.subject.as_str()),
            Some("Something else entirely"),
            "…while a row that HAS a name keeps it, and the disagreement still blocks the rest"
        );
        assert_eq!(
            list.items.len(),
            5,
            "the queue's own task #9 is not this session's"
        );
    }

    #[test]
    fn merged_prefers_disk_and_backfills_from_oplog() {
        let mut f = TaskFold::default();
        let (op, tuid, result) = create("3", "from the log");
        f.apply(&op);
        f.on_tool_result(&tuid, &result);
        let (op2, tuid2, result2) = create("7", "pruned from disk");
        f.apply(&op2);
        f.on_tool_result(&tuid2, &result2);

        let disk = TaskList {
            items: vec![TaskItem {
                id: "3".into(),
                subject: "from disk (richer)".into(),
                status: TaskStatus::Completed,
                ..TaskItem::default()
            }],
            ..Default::default()
        };
        let m = merged(f.snapshot(), Some(disk));
        assert_eq!(m.items.len(), 2);
        assert_eq!(m.items[0].subject, "from disk (richer)", "disk wins for #3");
        assert_eq!(m.items[0].status, TaskStatus::Completed);
        assert_eq!(m.items[1].id, "7", "op-log fills the pruned file");
    }

    /// #s1053 round 3: the calls whose `taskq` records were lost are the op-log's alone (no task
    /// file names them), so a session with native task files keeps them through the merge. The
    /// panel side (#s1051) reads them from what `merged` returns, each with what it still
    /// expected and the times of its call and its result, which place a journal record in it.
    #[test]
    fn merged_keeps_the_calls_whose_records_were_lost() {
        let mut f = TaskFold::default();
        f.apply(&TaskOp::TaskqExpect {
            tool_use_id: "c1".into(),
            anon: 0,
            creates: 0,
            tasks: vec!["5".into()],
            at: Some(10.0),
            background: false,
        });
        f.on_tool_result_at("c1", "", Some(12.5));
        let lost = LostCall {
            id: "c1".into(),
            tasks: vec!["5".into()],
            anon: 0,
            creates: 0,
            called: Some(10.0),
            returned: Some(12.5),
            background: false,
        };
        assert_eq!(f.snapshot().unheard, vec![lost.clone()]);
        let disk = TaskList {
            items: vec![TaskItem {
                id: "3".into(),
                subject: "a native task".into(),
                ..TaskItem::default()
            }],
            ..Default::default()
        };
        assert_eq!(merged(f.snapshot(), Some(disk)).unheard, vec![lost.clone()]);
        assert_eq!(merged(f.snapshot(), None).unheard, vec![lost]);
    }

    /// #125: an UPDATE for a task this transcript never created yields a stub whose
    /// subject stays EMPTY — the fold must never invent one, because the only place a
    /// title could come from is another queue whose integer ids mean different tasks.
    /// A real disk record for the SAME session still wins through `merged`.
    #[test]
    fn an_update_without_a_create_keeps_an_empty_subject() {
        let mut f = TaskFold::default();
        f.apply(&TaskOp::Update {
            task_id: "5".into(),
            status: Some("in_progress".into()),
            subject: None,
            description: None,
            active_form: None,
            add_blocks: vec![],
            add_blocked_by: vec![],
        });
        let list = f.snapshot();
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].id, "5");
        assert_eq!(
            list.items[0].subject, "",
            "no title is honest; a borrowed one would be wrong"
        );
        assert_eq!(list.items[0].status, TaskStatus::InProgress, "status shows");

        // The session's OWN store is the one safe source, and it still fills the title.
        let disk = TaskList {
            items: vec![TaskItem {
                id: "5".into(),
                subject: "the real subject".into(),
                ..TaskItem::default()
            }],
            ..Default::default()
        };
        let m = merged(f.snapshot(), Some(disk));
        assert_eq!(m.items[0].subject, "the real subject");
    }

    fn snap(todos: &[(&str, &str)]) -> TaskOp {
        TaskOp::Snapshot {
            todos: todos
                .iter()
                .map(|(d, s)| Todo {
                    text: d.to_string(),
                    status: s.to_string(),
                    ..Todo::default()
                })
                .collect(),
            tool_use_id: None,
        }
    }

    /// #126: `TodoWrite` is a replace-all. The list must be able to SHRINK — the thing an
    /// append-only op-log cannot express, and the reason this is its own op.
    #[test]
    fn a_snapshot_replaces_the_whole_list() {
        let mut f = TaskFold::default();
        f.apply(&snap(&[
            ("读取配置文件内容", "in_progress"),
            ("读取模板文件内容", "pending"),
            ("对比分析并输出结论报告", "pending"),
        ]));
        let l = f.snapshot();
        assert_eq!(l.items.len(), 3);
        assert_eq!(l.items[0].id, "0", "synthetic index ids");
        assert_eq!(l.items[0].subject, "读取配置文件内容");
        assert_eq!(l.items[0].status, TaskStatus::InProgress);

        // A later snapshot with FEWER todos shrinks the list rather than leaving orphans.
        f.apply(&snap(&[("读取配置文件内容", "completed")]));
        let l = f.snapshot();
        assert_eq!(l.items.len(), 1, "the dropped todos are gone");
        assert_eq!(l.items[0].status, TaskStatus::Completed);
    }

    /// An unchanged snapshot is applied but NOT recorded: 268 identical rewrites must not
    /// each cost a line in the persisted meta stream (#96).
    #[test]
    fn an_unchanged_snapshot_is_not_recorded() {
        let mut f = TaskFold::default();
        f.apply(&snap(&[("a", "pending")]));
        assert_eq!(f.drain_recorded().len(), 1);

        f.apply(&snap(&[("a", "pending")]));
        f.apply(&snap(&[("a", "pending")]));
        assert!(
            f.drain_recorded().is_empty(),
            "no-op rewrites add nothing to the stream"
        );

        f.apply(&snap(&[("a", "completed")]));
        assert_eq!(f.drain_recorded().len(), 1, "a real change still records");
    }

    /// The guard: a snapshot must never wipe a list the op-log built. Measured as
    /// unreachable today (no Claude transcript mixes the two), so it degrades by IGNORING
    /// the snapshot — losing a todo view is recoverable, losing the task list is not.
    #[test]
    fn a_snapshot_never_clobbers_an_op_log_list() {
        let mut f = TaskFold::default();
        let (op, tuid, _) = create("12", "a real task");
        f.apply(&op);
        f.on_tool_result(&tuid, "Created task #12: a real task");
        assert_eq!(f.snapshot().items.len(), 1);

        f.apply(&snap(&[("a todo", "pending")]));
        let l = f.snapshot();
        assert_eq!(l.items.len(), 1, "the op-log list survives");
        assert_eq!(l.items[0].id, "12");
        assert_eq!(l.items[0].subject, "a real task");

        // …and a list built only by snapshots is still replaceable.
        let mut g = TaskFold::default();
        g.apply(&snap(&[("x", "pending")]));
        g.apply(&snap(&[("y", "pending"), ("z", "pending")]));
        assert_eq!(g.snapshot().items.len(), 2);
    }

    /// A `TodoWrite` snapshot that names its call, as Claude's tokenizer writes one (#s69).
    fn snap_call(id: &str, todos: &[(&str, &str)]) -> TaskOp {
        match snap(todos) {
            TaskOp::Snapshot { todos, .. } => TaskOp::Snapshot {
                todos,
                tool_use_id: Some(id.to_string()),
            },
            _ => unreachable!(),
        }
    }

    fn texts(f: &TaskFold) -> Vec<String> {
        f.snapshot()
            .items
            .iter()
            .map(|t| t.subject.clone())
            .collect()
    }

    /// #s69: a `TodoWrite` the client refused never stood. It shows from the call, as before —
    /// the result may be a while coming — and its refusal puts back the list it replaced,
    /// recorded; one the client took stays.
    #[test]
    fn a_refused_todo_write_puts_back_the_list_it_replaced() {
        let mut f = TaskFold::default();
        f.apply(&snap_call("w1", &[("plan", "in_progress")]));
        f.on_tool_outcome("w1", Some(false));
        assert_eq!(texts(&f), ["plan"], "an accepted list stands");
        f.drain_recorded();

        f.apply(&snap_call(
            "w2",
            &[("plan", "completed"), ("bad", "pending")],
        ));
        assert_eq!(
            texts(&f),
            ["plan", "bad"],
            "with no result yet, the call's list shows, as it always did"
        );
        f.on_tool_outcome("w2", Some(true));
        assert_eq!(texts(&f), ["plan"], "refused: the previous list is back");
        assert_eq!(
            f.snapshot().items[0].status,
            TaskStatus::InProgress,
            "…as it was, status and all"
        );
        assert_eq!(
            f.drain_recorded(),
            [
                snap_call("w2", &[("plan", "completed"), ("bad", "pending")]),
                TaskOp::Retract {
                    tool_use_id: "w2".into()
                }
            ],
            "the refusal is recorded, so a replay rebuilds the same list"
        );

        f.apply(&snap_call("w3", &[("plan", "completed")]));
        f.on_tool_outcome("w3", Some(false));
        f.drain_recorded();
        assert_eq!(texts(&f), ["plan"]);
        assert_eq!(f.snapshot().items[0].status, TaskStatus::Completed);
        // A late or repeated error for a call already settled, or one that never held a list,
        // records nothing.
        f.on_tool_outcome("w2", Some(true));
        f.on_tool_outcome("unknown", Some(true));
        assert!(f.drain_recorded().is_empty());
        assert_eq!(f.snapshot().items[0].status, TaskStatus::Completed);
    }

    /// The refusal can arrive after a checkpoint was taken between the call and its result, or
    /// after the fold was rebuilt from the persisted log: both still retract, and the log replays
    /// to the same fold the live one is.
    #[test]
    fn a_refusal_retracts_across_a_checkpoint_and_a_replay() {
        let mut live = TaskFold::default();
        live.apply(&snap_call("w1", &[("first", "pending")]));
        live.on_tool_outcome("w1", Some(false));
        live.apply(&snap_call("w2", &[("refused", "pending")]));

        let checkpoint = serde_json::to_string(&live).unwrap();
        let mut resumed: TaskFold = serde_json::from_str(&checkpoint).unwrap();
        resumed.on_tool_outcome("w2", Some(true));
        assert_eq!(
            texts(&resumed),
            ["first"],
            "a checkpoint keeps what it replaced"
        );

        live.on_tool_outcome("w2", Some(true));
        let log = live.drain_recorded();
        let mut replayed = TaskFold::default();
        for op in &log {
            replayed.apply_recorded(op);
        }
        assert_eq!(texts(&replayed), ["first"]);
        assert_eq!(replayed, live, "the log rebuilds the live fold exactly");
    }

    /// What was persisted before #s69 still reads: a snapshot with no call id, and a fold with
    /// nothing held. A snapshot that names no call (Codex) is written as it always was.
    #[test]
    fn records_from_before_a_refusal_could_be_retracted_still_read() {
        let old: TaskOp =
            serde_json::from_str(r#"{"Snapshot":{"todos":[{"text":"x","status":"pending"}]}}"#)
                .unwrap();
        assert_eq!(old, snap(&[("x", "pending")]));
        let mut before = TaskFold::default();
        before.apply_recorded(&snap(&[("x", "pending")]));
        let written = serde_json::to_string(&before).unwrap();
        assert!(
            !written.contains("held"),
            "a fold holding nothing writes no field"
        );
        let fold: TaskFold = serde_json::from_str(&written).unwrap();
        assert_eq!(texts(&fold), ["x"]);
        assert!(!serde_json::to_string(&snap(&[("x", "pending")]))
            .unwrap()
            .contains("tool_use_id"));
    }

    /// A refused rewrite that changed nothing was never applied nor recorded (#126), and its
    /// refusal changes nothing either.
    #[test]
    fn a_refused_unchanged_snapshot_changes_nothing() {
        let mut f = TaskFold::default();
        f.apply(&snap_call("w1", &[("a", "pending")]));
        f.drain_recorded();
        f.apply(&snap_call("w2", &[("a", "pending")]));
        f.on_tool_outcome("w2", Some(true));
        assert!(f.drain_recorded().is_empty());
        assert_eq!(texts(&f), ["a"]);
    }

    /// The file-schema parser maps Claude's task JSON onto the neutral shape.
    #[test]
    fn task_file_json_parses() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"id":"52","subject":"s","description":"d","activeForm":"doing s",
                "status":"in_progress","blocks":["57"],"blockedBy":["54"]}"#,
        )
        .unwrap();
        let t = task_from_json(&v).unwrap();
        assert_eq!(t.id, "52");
        assert_eq!(t.status, TaskStatus::InProgress);
        assert_eq!(t.blocks, vec!["57"]);
        assert_eq!(t.blocked_by, vec!["54"]);
    }

    /// #s1068 round 2: taskq stamps its records and a task's `updated_at` in whole seconds, and
    /// a state verb's call line carries milliseconds, so a shared row's heard time is set against
    /// the queue's at taskq's resolution. A recurring task's `done` prints a `run` record that puts
    /// it back to pending: written in the call line's own second, the queue's copy read as older
    /// than the call and the row stayed completed; written in the next, the row read pending. It
    /// reads pending in both now, as a repository queue's row does. A queue's copy from a second
    /// before what the transcript heard is still older, and is not taken.
    #[test]
    fn a_shared_row_sets_the_heard_time_against_the_queue_s_in_whole_seconds() {
        let at = |s: &str| crate::engine::time::epoch_secs(s).unwrap();
        let status = |heard: &str, updated: &str| {
            let item = |status, updated: &str| TaskItem {
                id: "s12".into(),
                subject: "Twelve".into(),
                status,
                updated: updated.into(),
                ..Default::default()
            };
            let mut list = TaskList {
                items: vec![item(TaskStatus::Completed, "")],
                ..Default::default()
            };
            list.heard.insert("s12".into(), at(heard));
            let queue = TaskList {
                items: vec![item(TaskStatus::Pending, updated)],
                ..Default::default()
            };
            status_from_shared(&mut list, &queue);
            list.items[0].status
        };
        for (heard, updated, want, why) in [
            (
                "2026-12-14T10:00:00.300Z",
                "2026-12-14T10:00:00Z",
                TaskStatus::Pending,
                "written in the call line's own second",
            ),
            (
                "2026-12-14T10:00:00.999Z",
                "2026-12-14T10:00:00Z",
                TaskStatus::Pending,
                "at the end of that second",
            ),
            (
                "2026-12-14T10:00:01Z",
                "2026-12-14T10:00:01Z",
                TaskStatus::Pending,
                "in the next second, as its record said",
            ),
            (
                "2026-12-14T10:00:01.300Z",
                "2026-12-14T10:00:00Z",
                TaskStatus::Completed,
                "a queue's copy a second older",
            ),
            (
                "2026-12-14T10:00:01Z",
                "2026-12-14T10:00:00Z",
                TaskStatus::Completed,
                "a queue's copy a whole second older",
            ),
        ] {
            assert_eq!(
                status(heard, updated),
                want,
                "{why}: heard {heard}, queue {updated}"
            );
        }
    }
}
