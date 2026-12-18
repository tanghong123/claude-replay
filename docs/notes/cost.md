# What a session costs: the special cases

The data-residency surcharge, native Qoder and Qwenwork sessions that report no usage, and how the monitor prices a store again without slowing its reads. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The monitor prices a store again between reads, not in them** (#s1111). The cost ledger
(`claude-monitor/src/cost.rs`) keeps each transcript's price and fold cursor under
`<cache>/costs/`, versioned by the price catalog's fingerprint and `FOLD_VERSION`, so a release
that moves either makes every box price its whole store again (from 2026-11-18 to 2026-12-18,
24 commits changed `pricing.json` and 64 moved `FOLD_VERSION`). Until #s1111 a read of
`/api/sessions` did that work, 256 MB at a time, under the index's lock, and only reads moved it
on. On diablo (3.1 GB of transcripts, a load of 8 to 10, one read every 10 s from a cold ledger),
1.676.0's first 21 reads took 0.85 to 2.1 s, and the ledger was warm only at +227 s; #s1111 was
filed for reads of 1.2 to 3.2 s on hong-devserver, where the facts job gives up at 4 s. Now:
- A read's pass folds at most `READ_COST_BYTES` (8 MB), enough for what growing sessions appended
  and for a small store's whole first pricing.
- When that leaves a transcript partly priced (`CostLedger::take_left`), the index starts its
  pricing (`Index::price_on`, one thread per index): a `COST_BUDGET_BYTES` (32 MB) slice with the
  state locked, then 100 ms with it free, until a slice leaves nothing. A slice marks the costs
  moved and leaves the 2 s scan floor alone: a read inside the floor assembles its answer again
  from the rows as they stand (`Index::reassemble`), without a scan, so readers still share one
  scan and the state pass still ticks once per scan. The thread holds the state weakly, so a
  dropped index takes it along, and a panic in a slice ends only that thread: the next read that
  leaves work starts another.
- A snapshot transcript (Antigravity, which rewrites its file) is folded whole or not at all,
  since a cut one prices nothing. A read begins only one that fits in what it has left; a slice
  begins a larger one too, but only as its first fold, so a slice holds at most one. Before, a
  snapshot larger than the allowance was folded up to it and thrown away on every read, and never
  priced.
- A fold that stops at a line still being written is not work left: another pass would stop there
  too. Nor is a snapshot that tore or changed under its fold. A torn one is not folded again until
  it changes; a changed one is tried again by the next pass with room for it.

The same diablo run with the fix: the first read took 0.43 s and the next 17 took 0.19 to 0.29 s,
and the ledger was warm at +42 s, after 5 reads. What is left of those 0.2 to 0.3 s is the process
probe (four `ps` and one `lsof`), which runs inside a read once every 10 s and was not changed.

The cases: `a_ledger_pricing_a_store_again_goes_on_without_another_read`,
`the_pricing_between_reads_ends_when_done_and_goes_with_its_index`,
`a_snapshot_is_folded_whole_or_not_at_all`,
`a_slice_begins_a_large_snapshot_first_and_a_torn_one_waits_for_a_change` and
`a_pass_says_when_its_allowance_left_a_transcript_partly_priced`.

**A US-only answer pays the
data-residency surcharge** (#s883): Anthropic bills `inference_geo` "us" at 1.1x on every token
class for Claude 4.6 and later, on top of the long rates, the 1-hour write and fast mode (the
pricing page's Data residency pricing section). The Claude fold keeps such an answer's tokens in
`TokenCounts::us_inference`, a subset with its own long part, for any model, and `pricing.json`'s
`data_residency` rule lists the ids that pay it; `TokenCounts::price_with` and
`RequestPricing::price_with` both add it. Every Claude id the catalog prices is either listed or
left out on purpose (`every_claude_id_in_the_catalog_is_decided`), so a new model's row decides
it; another region stays news.

**A Qoder CLI answer's `input_tokens` is the whole prompt** (#s1047, filed from agent-metrics'
#s2252): its cached part is inside it, as Codex's `input_tokens` holds `cached_input_tokens`.
agent-metrics' audit (its #s2248) measured it on 675 answers of 4 sessions from clients after
1.1.102-hotfix.6 (whose four counts are all 0, #s950): input was never below the cache read, and
input over `context_usage_ratio` was exactly the 200,000-token window. Claude's `usage_tokens` read
the parts apart, so a cached read counted twice, once as input; Qoder token totals there came out
about 1.91 times too high. The fold now reads such counts with `cached_part_out`: the cache read
comes out of the input where the input holds it, then the cache write where what is left holds
that too. It does so for any usage object that carries `context_usage_ratio`, the key the Qoder CLI
writes from 1.1.102, and for every compaction's `compactUsage`, which only the Qoder family writes:
the one compaction with a cache read this repository holds, the case !111 brought from a Qoder CLI
1.1.86 store, has its whole pre-compaction context in its input (168,685 against `preTokens`
167,713) beside a cache read of 167,287 (neither box holds a `compactUsage` to check it against).
Every other usage reads as
written: Claude Code's, the QoderWork family's own stores' answers, and the Qwenwork chats mirrored
from opencode, whose input is written beside its cache read (agent-metrics #s1830 measured 85,469
input against 2,099,712 read). Not measured, because none of Hong's boxes holds an answer from such
a client (denali's 26 are all hotfix.6 zeros): whether the cache write is inside the input as well.
It is taken out on the reasoning that a whole prompt holds it. The cases are `inclusive_input_tests`
in `agents/claude/metrics.rs` and its two compaction cases, `compaction_usage_folds_its_tokens_and_credits`
and `compaction_tokens_price_a_token_billed_session`.

**A Qoder answer writes its credits on one line** (#s1061, found in the review of #s1060). The
`credits` bump in `agents/claude/metrics.rs` sits outside the repeat guard the token counts have, so
an answer that wrote `credits` on two lines would add them twice. Measured on 2026-12-14 over the
Qoder stores of all three boxes: only denali's holds credits, 1,182 answers in 29 sessions, all
written by 1.1.102-hotfix.6, and no answer (one message and request id) carries usage on a second
line, credits or not. None of them holds a compaction with credits. So the bump stays unguarded. If
a later client writes an answer's usage on more than one line, as Claude Code does, guard the
credits as the tokens are and move `FOLD_VERSION`; the cases #s1060 added pin today's sum of two
lines' credits, and change with it.

**A NATIVE Qoder or Qwenwork answer reports no usage at all, and that is the client's doing**
(#s860): both clients compute the four counts per answer — input, output, cache read, cache
creation — and write them only into their own log segments (Qwenwork 813
`model.response.completed` and 16 `turn.finished`; Qoder 3 `turn.finished` and 2
`fork.agent.completed`), never into the transcript a reader reads, whose one usage-sounding key is
`requestTokenAnchor`, whose three sub-keys are the same three on every anchor in both stores
(`request` and `response`, fixed 64-character hashes, and a uuid `requestId`) and are identifiers
by measurement: of the 9,381 values those 3,127 anchors carry, none parses as JSON or holds a
usage word. Reading those logs is ruled
out by coverage, not by taste. Counting a log session folder as a depth-2 directory under
`<store>/logs/sessions`, Qwenwork has 2,486 of them and Qoder 8; 4 and 2 name a session that has a
transcript; and 6 files in 4 folders carry counts under Qwenwork's logs, 2 files in 2 folders
under Qoder's, with 2,484 of Qwenwork's folders holding exactly one segment. So a cost joined from
there would exist for a handful of sessions and be absent for every other. The folder tally needs
that definition stated, because it moves with what you count — 2,488 at depth 2 under `logs`,
2,486 at depth 3 or 4, 4,971 directories holding files — while the files-with-counts figure
reproduced identically under every walk, and it is what carries the argument. It holds across
every extension, not just the `.jsonl` segments: the 4,970 `.log` and `.json` files beside them in
Qwenwork's log tree (388 MB in all, the largest file 209 MB; 403 MB with that tree's segments
counted in) carry no count key, nor do Qoder's 8.
**So such a session reads UNPRICED** (#s869, Hong's decision on #s864: "Mark it unpriced when
answers reported no usage at all, data-driven, INV-2 narrowed to say so"): still `0 in · 0 out`
and no figure, but `cost_partial` is set, so the footer says `unpriced`, the page's usage carries
`cost_partial`, and the monitor's ledger gives the session an entry with no known cost and the
marker, which makes every project or day total holding it a lower bound (`≥$x`). Before, a silent
answer entered no usage branch, the per-model map stayed EMPTY, `total_cost` returned `(None,
false)` from a loop with nothing to iterate, and `CostSummary::from_parts` made no summary of that,
so the session had no ledger entry and a total that left out a whole agent's spend read as
complete. `cost_usd` never moves (`design/qoder-credits-usd.md` INV-2, narrowed): only the marker
does, and only here. The trigger is narrow, and both of its facts are taken in the Claude cost fold
(`claude/metrics.rs`), which every Claude-format family uses:
- the session produced an answer that NAMES A MODEL: a record of type `assistant`, not a copied
reply (#s683), whose `/message/model` is neither empty nor `<synthetic>`, the client's own
API-error record. This is what keeps the rule off Claude: every Claude answer carrying no usage
names no model (41,123 of 41,123 over 400 transcripts), while every native answer names one;
- and the fold never took a key out of reported usage. That flag is set where the fold itself
reads, not from a list beside it, so a figure cannot exist without it: a token count (the
1-hour split included) `usage_tokens` found, even at zero, under a name that names a model
(credited to its bucket through `credit_to`; a compaction's counts at zero open no bucket and
are marked through `usage_reported_for`), from an answer's `/message/usage` (a record naming no model goes to
the last one named), an `advisor_message` entry of its `usage.iterations`, or a compaction's
`compactUsage`; or a `credits` key (an answer's or a compaction's) or an answer's stated
`cost_usd`, whatever the model. Counts under an empty name or `<synthetic>` report nothing,
since no price table names either, so a session whose only usage is the client's `<synthetic>`
API error, at zero, beside a silent answer is unpriced; a `cost_usd` in `compactUsage` is read
by nothing and reports nothing. It is key PRESENCE, never value, so a reported zero stays
priced, and so do credits under `billable: false`. Usage that merely looks implausible is not
this case.

Nothing else changed in the cost. Measured with the v1.616.0 fold and this one over all 7,287
transcripts the format sweeps would read on this box (287 Claude sessions and their 6,949
sub-agents, 13 Codex, 5 Antigravity, 1 Qoder, 9 Qwenwork and their 23 sub-agents), each fold
reading every byte, the 8 that grew meanwhile folded again from one snapshot: 33 changed, the
Qoder session, the 9 Qwenwork sessions and their 23 sub-agents, each from no marker to unpriced
with no figure on either side, and no other cost, marker or token count moved. Codex and the
Antigravity CLI are out of reach, as they write no `type: assistant` record. (Antigravity's 5 read
unpriced under both folds, for a step that names no model, which is older and not this rule.) The
byte gate's frozen corpus has no session that fires. The two facts ride in the accumulator's
state, and `FOLD_VERSION` moved to 117 with them, so a metrics cursor, a durable session entry or a
ledger entry from before (the ledger's version holds the fold's) is folded again rather than
served. A cursor without the two keys would fall back to the pair that cannot fire. The cases are
`each_usage_shape_decides_whether_a_session_reported_anything` (absent, counts, zeros, empty and
no-count usage, each the others' control), `only_a_session_that_answered_reads_unpriced_for_reporting_nothing`,
`a_session_whose_only_answers_are_copies_has_not_answered`,
`one_reporting_answer_keeps_a_session_priced`, the three `reported_usage_*` cases (an advisor
iteration alone, which once tripped `finish`'s assert; counts under a real model against
`<synthetic>` and an empty name; and what a compaction reports), `tests/reported_nothing.rs` (a metrics cursor at
every line and a session restored from its own records at every resume point, through the Claude
and the Qwenwork adapters), and in the ledger
`a_session_that_answered_and_reported_nothing_is_a_lower_bound`, which also replaces an entry as
the 1.616.0 ledger wrote it.

**Tokens a call priced in its own credits leave no lower bound** (#s1099, Hong's choice on #s1098,
2026-12-17: "Drop the mark where a call's own credits priced it"). Qoder CLI 1.1.102 writes real
token counts in a compaction's `compactUsage`, beside its credits, and the fold credits them to the
session's model, `qmodel_latest` or `auto`, which no catalog prices. So a compacted Qoder session
read `≥$2.55`, though its figure is the credits Qoder deducted and nothing was missing from it. The
Claude cost fold (`claude/metrics.rs`) now keeps whether any tokens came from a usage block that
carries no `credits` number (`uncredited_tokens`, set through `credit_to`, whose every caller says
whether its block did). Where the credits are the session's figure and every token came with
credits, the mark is dropped. The change only ever drops a mark, never adds one. The rule:
- a block "carries credits" when it has a `credits` number, at zero or under `billable: false` too:
  that is the client's own price for the call, and a failed call is billed nothing;
- with no credits figure (no credits at all, or only zero or unbillable ones), the mark is what it
  was. Nothing stands for the tokens then, and a session whose every credit was zero would
  otherwise read as having no usage at all;
- any token from a block without credits keeps the mark as it was, even on a priced model: the
  figure is the credits alone, never the credits plus an estimate (INV-3), so those tokens are not
  in it. The first version of the change dropped the mark there too, which the review caught. An
  advisor entry in `usage.iterations` never counts as carrying credits (its call's credits did not
  price it), and a stated `cost_usd` (#s662) is not credits: Hong's words name credits;
- Claude, which writes no `credits`, and Codex, whose fold is its own, are unchanged by
  construction. QoderWork's answers carry credits on the same path, so a QoderWork session priced
  wholly by its credits loses the mark too.

The flag rides in the accumulator's state as `uncredited_tokens`. A cursor without it, or a fold
reseeded from totals alone, counts any tokens as uncredited, which is the mark as it was.
`FOLD_VERSION` moved to 144 with it, so every metrics cursor, durable entry and ledger entry is
folded again (the ledger's version holds the fold's; `LEDGER_SHAPE` did not need to move). The
`--unknown` sweep used to ask only a session whose cost was a lower bound; it now asks every model
with tokens, so it still reports a model the catalog lacks (`qmodel_38max`) when credits priced
the call; its rows were unchanged on the real stores. Measured on denali before the change: of 8
Qoder-family sessions, only f086ce17 changes, from `≥$2.55` to `~$2.55`, its figure the same. The
cases are `tokens_a_call_priced_in_its_own_credits_leave_no_lower_bound` (the rows that flip, and
the rows that must not: a block without credits, a priced model or an advisor outside the credits,
no credits figure, Claude) and
`a_resumed_fold_keeps_which_tokens_came_with_credits` (a cursor at every line, and a cursor from
before the rule).
