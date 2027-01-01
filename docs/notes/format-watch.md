# When the transcript format moves

`--unknown` and its allow-lists, the record and usage key censuses, `--field-coverage` and its engine lines, and the sweeps over every store. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**`agent-replay --unknown` is the ten-second check** (#264). It parses transcripts and prints
every shape the adapters did not recognise — a top-level record `type`, a `message.content[]`
type, or a key inside `toolUseResult` — one row per shape with a count, the client version that
wrote the first one and a session to open. Silence is the good answer.

It exists because the format moved and we found out by eye, a week late: Claude Code began
recording `toolUseResult.bashEditDiff` on 2026-09-13 (client 2.1.270) — a real unified diff for
every file-editing Bash command — and `git log -S bashEditDiff` was empty, so 975 records across
thirteen sessions carried a diff the page dropped in silence (#263).

**The reporting rule is an ALLOW-LIST, and that is the whole design.** A census of the twelve
largest sessions found **125 distinct top-level `toolUseResult` keys**; the Claude adapter read
eight. "Report any key no code reads" would have fired on 117 on its first run — `isImage` 80,791
times — and a log nobody can read is a log nobody reads. So `TOOL_RESULT_READ` and
`TOOL_RESULT_KNOWN_IGNORED` (`agents/claude/model.rs`) are a snapshot of the vocabulary as of
2026-09-20, and only a key outside both is reported. **Adding a key to the ignored list is a
deliberate act** — it says "looked at it, it carries nothing we render" — and belongs in the same
commit as the look that decided so, never in a sweep to quieten the output. That claim can be
wrong: `answers` and `annotations` sat on the ignored list while the `AskUserQuestion` card read
the reply out of the result's prose, which cannot carry a typed answer or a note, and the owner
found an answer missing from the card (#280). They are read now, and so is `afkTimeoutMs` (#281:
the card called a question the client had stopped waiting on "waiting"), so the list holds eleven.

**A new top-level KEY on a record we read is a category too** (#361, `record.key`, named
`<type>.<key>`): Claude Code's `promptId` sat on nearly every user record for weeks and no category
could see it. The census is `RECORD_KEYS_COMMON`/`RECORD_KEYS_BY_TYPE` in the Claude adapter, scoped
per record type (many keys are generic words), and the QoderWork family's own keys are known to its
adapters and the Qoder store's alone (`FAMILY_RECORD_KEYS`). It walks every record's keys, so it
runs only while the sweep asks (`unknown::watch_keys`): an ordinary parse pays nothing. (`promptId`
itself was measured as a turn key and refused, #362: it groups the client's prompt cycles, not the
reader's prompts.) The keys inside `message.usage` have a census of their own (#s882,
`USAGE_KEYS_READ`/`USAGE_KEYS_KNOWN_IGNORED`, the family's in `FAMILY_USAGE_KEYS`), reported as
`<type>.usage.<key>` beside `<type>.usage.iterations.<kind>`, so a money key a client adds is heard
the day it arrives; three keys are known only for the values measured or priced, since another
would be money the cost does not price: `fallback_credit` while null, `inference_geo` while
`global`, `not_available`, `us` or null, `server_tool_use` while its counts are 0. The Qoder family
also knows `inference_geo`'s empty word, which its CLI writes, by listing the key in its own list for
that word alone (`family_usage_value_known`, #s951), so an empty word on a Claude Code record still
reports (`usage_value_known`; `an_unknown_usage_key_reports_and_the_known_ones_do_not`,
`a_new_usage_key_is_a_record_key_row_only_while_the_sweep_watches`). The same client's
`context_usage_ratio` is in that list as a key the fold reads (#s950): it is the only fact its
transcript holds about how full the context is, so it is also a Qoder coverage row, asked of every
answer as the credits are, and a client that stops writing it shows as a drop. A record key whose
words decide how a card reads is known the same way, only for the words measured
(`record_value_known`):
`toolCallEnded` (#s949) while `stopped_during_run` or `stopped_before_run`, or `target_unavailable`
(#s968, a call to a tool the session does not have, which reads Failed by its error), or
`end_unknown` beside `toolDenialKind` `interrupted` (#s1114, Claude Code 2.1.352: the session
ended before the call's result was recorded, so it reads Cancelled with its timing unknown, never
Failed; FOLD_VERSION 147), since the
sweep reports keys, not values, and another word would otherwise pass in silence: `left_for_move`,
which the client's bundle names, and any other still report
(`tool_call_ended_is_known_only_for_its_measured_words`). `toolResultForClaude` (#s1125, Claude
Code 2.1.352) is known, and read, only as a list of one string: the client's note for a command it
killed while shutting down (`KILLED_AT_SHUTDOWN`), which the lone `is_error` result's text ends
with, on a record carrying `sandboxed` (a Bash result). Such a command reads Cancelled, its timing
known, never Failed (`killed_at_shutdown`; FOLD_VERSION 148). The note's words sit behind exactly
two or three line breaks (`KILLED_AT_SHUTDOWN_BREAKS`, #s1152, FOLD_VERSION 150): of the 11 records
on hong-devserver carrying the key, 10 read exit line, three breaks, note; the one from 2.1.353
(found 2026-12-21) reads exit line, the 17 lines the command printed, two breaks, note. So the note
follows the output after two breaks, and an empty output leaves one more. The client's join was not
read (its code is compiled) and other boxes were not measured, so any other count of breaks, like
another string, list, tool or record, reports and reads as before
(`client_2_1_352_tool_result_for_claude_is_known_only_as_the_shutdown_note`,
`a_command_killed_at_shutdown_reads_cancelled`). Clients 2.1.347 and 2.1.348 wrote the same note as
the result's tail without the key. Those calls still read Failed: there only the result's text says
it, and a command's own output could end with those words. Five unread keys of Claude Code
2.1.352 are known the same way, for the words or the shape measured:
- the record key `toolResultWriteKind` while `create` or `update` and the same word as its Write
  result's own `type`, which it restates (#s1103);
- the tool-result key `exitMeaning` only as the word for the `returnCodeInterpretation` phrase
  beside it, which it restates, by the table `EXIT_MEANINGS`: `no_match` with "No matches found"
  (#s1103), `files_differ` with "Files differ" (#s1113) and `partly_inaccessible` with "Some
  directories were inaccessible" (#s1431: a find that may have missed folders; 2 records, so no card
  says it, and whether one should is still open). A word beside another phrase reports,
  as does any word not in the table (`unknown_tool_result_keys`, as `hiddenRunFailure` is gated
  there);
- the record key `hookFeedback` on the Stop hook feedback record (#s1113), only as
  `{event: "Stop", text_at}` with `text_at` the UTF-16 length of the heading the content opens
  with, on a `rowSource` "hook" record (`hook_feedback_as_measured`). Another event, offset, key
  or record reports. It is the cleanest signal for the open question of whether such a note is
  drawn as a hook's, which is the owner's;
- the record key `toolResultParts` on a Grep or Glob result (#s1115), only as a list of
  `{kind, length}` whose kinds are the nine words seen and whose lengths add up to the result
  text's UTF-16 length (`tool_result_parts_as_measured`). On all 36 records measured on diablo
  the parts tile that text: the client's own wording apart from the hits, counts and files it
  reports. The ninth, `past_end` (#s1122, Claude Code 2.1.353), opened denali's one Grep result
  whose offset was past its last hit: the client's own sentence, before the pagination wording,
  in a text the card drew exactly. A Grep that stopped at its time limit (`timedOut: true`)
  opens with one more word, `other` (#s1124, Claude Code 2.1.352): on hong-devserver's one such
  record, a count, it is the client's notice that the search stopped and its results are
  incomplete, with the blank line after it (168 UTF-16 units, the notice's 166 in the client's
  bundle plus two line breaks), then the counts. The card draws that notice with the text (#s367),
  so the part only marks where it is. `other` is the client's catch-all word, so it is known only
  there: the first part of a timed-out Grep, which must open with it and go on with at least one
  more. `other` elsewhere, on a Grep without `timedOut: true` or on a Glob, reports. Another
  word, key, length, tool or record reports. Whether a card sets the client's wording apart is
  the owner's question. On a framed Agent result (#s1121: the result's `agentId` and
  `harnessSectionHash`, and the frame at a line start of its text, as the card unframes it) it
  is known only as the five parts `note`, `wording`, `report`, `other`, `wording` in that order,
  adding up to the one text block of the result. On the 9 web-fetch results measured on denali,
  by spans and lengths only, they tile the text the model was sent: the tools-used line and the
  saved-files tail above the frame, the frame, the indented report, a line break and the
  client's `agentId:` trailer. The report part, its indent taken off, was the copy's report block
  exactly, and each card drew exactly that report, the rule and the saved-files tail it keeps
  (#s456, #s801). So the card and the parts agree on where the report is, and the key carries
  nothing to draw. Another order, word, count of
  blocks or result reports, and so does a result with no frame, whose whole text the card would
  draw;
- the record key `apiRefusalCyberVerification` on a `model_refusal_fallback` notice (#s1120), only
  as `{type: "inactive"}` with the refusal category `cyber` (`cyber_verification_as_measured`).
  The client reads that value as an unknown status, not as no access. A tier, a reason, another
  word, or the key on another subtype or category reports: an account with a real status raises
  the question, which is the owner's, of whether the fallback note says so in our own words.

One unread key of Claude Code 2.1.353 is known the same way. On a completed web-fetch sub-agent's
Agent result, the tool-result key `pageCounts` (#s1123) is known only as `{tried, missed}`, with
`tried` a whole number of at least 1 and `missed` a whole number no larger than `tried`
(`page_counts_as_measured`). On the 7 results measured on denali, by counts and types only, `tried`
was the number of distinct pages the sub-agent fetched, and `missed` was 0 in every one. The Agents
pane draws each fetch, and the result's `toolStats` and `totalToolUseCount` are not drawn either.
The first page missed was met on diablo (#s1155, 2026-12-21: `missed` 1 of `tried` 2, on one of 13
results). That sub-agent's transcript holds exactly one failed WebFetch, which the Agents pane
draws, and the report the card shows says a page could not be fetched, so the count adds nothing
to draw. More pages missed than tried, another key or value, or another agent type or status
reports. The owner's question, whether a card should say a page could not be read, comes back with
counts if a `missed` above 0 meets a transcript with no failed fetch, or a report that does not
say a page was missed: the card would then hide a failure, as `hiddenRunFailure` was read for
(#s827).

Seven shapes of Claude Code 2.1.354 and 2.1.355 are known the same way, each unread for the reason
its comment in the code gives:
- the tool-result key `savedMemories` (#s1185) only as `{added, updated}`, whole numbers and not
  both 0, on a Bash result (`saved_memories_as_measured`);
- the tool-result key `outsideLoop` (#s1218) only as `false` on a ScheduleWakeup result
  (`outside_loop_as_measured`). The client names the key and does not say what it means; a `true`
  reports, since by its name that wakeup may never come;
- the record key `toolRefusal` (#s1185) only as `{advice}`, words that the record's own failed
  result holds (`refusal_as_measured`);
- the same key (#s1209) only as `{only_names_call: true}` on a failed result that a permission rule
  refused. The client's own description of the field, in its program, says what it means: the text
  says only that this call was denied and names no rule, so a host may leave the text out. It also
  names a `lead` that no record has shown, which reports;
- the record key `interruptedBySystem` (#s1195) only as `true` on a sub-agent's record that is one
  of the client's two interrupt lines and nothing else (`system_interrupt_as_measured`). In a main
  session it reports: the page would say the person interrupted, and whether it should is the
  owner's question;
- the record keys `clientPlatform` and `turnAttributionKey` (#s1265) only on a prompt the person sent
  (`turnOrigin` "human"): the first as "desktop_app" beside `entrypoint` "claude-desktop", the second
  as the record's own `uuid`. A prompt sent from a phone or the web reports;
- the record key `advisorWarningDate` (#s1196) only as a `YYYY-MM-DD` on the `advisor_deprecated`
  warning, while the warning's own text names that month and day (`advisor_date_as_measured`);
- a `note` part of length 0 in a framed Agent result's `toolResultParts` (#s1196), only where the
  frame opens the text. No other part may be empty.

Two features of Claude Code 2.1.354 and 2.1.356 write four keys, each unread and known only as
measured on denali (the daily review, 2026-12-23):
- the Yield tool waits until background work reports. Its result is `{content, eventCount,
  remainingWakeCount}` (#s1223), and the two counts, 0 on all 1,739 results found, are known only
  while 0 on a result with that sentence (`yield_count_as_measured`). One above 0 reports: by its
  name it may say what a card could show;
- beside that result, `toolResultForClaude` (#s1223) is a list of one string, the sentence `content`
  and the result's text hold too, which the card draws. It is known only while all three are the
  same (`yield_text_as_measured`), whatever they say: three wordings were met and there may be more.
  The shutdown note under the same name (#s1125, above) is read as before;
- the record key `pluginRow` (#s1224), a plugin keeping its own state, only as `{plugin, name, data}`
  named `state:kept` with `data` a `key`, a `value` and at most `isCarried`, on an `informational`
  record at level info with no text (`plugin_row_as_measured`). The plugin and its key are strings,
  which ones is not looked at, and `isCarried` is `true` where it is written. Another name or a
  record with text reports: a plugin may be drawing a row for the person, and whether the page shows
  it is a question of its own.

The cases: `client_2_1_352_write_kind_and_exit_meaning_are_known_only_for_their_measured_words`,
`client_2_1_358_partly_inaccessible_is_known_only_beside_its_own_phrase`,
`client_2_1_352_files_differ_and_hook_feedback_are_known_only_in_their_measured_shapes`,
`client_2_1_352_tool_result_parts_are_known_only_in_their_measured_shape`,
`client_2_1_352_tool_result_parts_other_opens_a_timed_out_grep`,
`client_2_1_353_tool_result_parts_past_end_is_known_on_a_grep_result`,
`client_2_1_352_tool_result_parts_on_an_agent_result_are_known_only_in_their_measured_shape`,
`client_2_1_352_cyber_verification_is_known_only_as_inactive_on_a_cyber_fallback`,
`client_2_1_353_page_counts_are_known_only_as_measured_on_a_web_fetch_result`,
`a_web_fetch_result_page_counts_is_known`,
`a_count_of_saved_memories_is_known_only_as_measured`,
`a_wakeup_outside_a_loop_is_known_only_as_measured`,
`a_refusals_advice_is_known_only_while_its_text_says_it`,
`a_tool_refusal_that_only_names_the_call_is_known_only_as_measured`,
`an_interrupt_by_the_system_is_known_only_in_a_sub_agent`,
`an_advisor_warnings_date_is_known_only_while_its_text_says_it`,
`an_empty_note_part_is_known_only_where_the_frame_opens_the_text`,
`a_yield_results_keys_are_known_only_as_measured` and
`a_plugins_kept_state_is_known_only_as_measured`. Keys known only
beside neighbours that no one synthetic record can hold are left out of
`every_census_key_is_known_on_its_own_record_type`, each covered by its own case.

**An attachment type that is a generic envelope is known by its content** (#s452, #s991, #s1127,
#s1164, #s1208, #s1405). `critical_system_reminder` is not in `ATTACHMENT_TYPES_KNOWN`. The attachment arm
claims a record only when its content is the marker #s452 measured, the client's slow-command note
(`SLOW_COMMAND_REMINDER`), its note on corrections in either wording (`CORRECTIONS_REMINDER`,
`CORRECTIONS_REMINDER_2`) or its time-gap note (`is_time_gap_reminder`); any other content reports
under the type's name, so a row for that name can mean new content under a type already known.

The slow-command note (#s1164, Claude Code 2.1.354) is one fixed text telling the model to make slow
commands finish sooner, on a record that also carries `slowTurn: true`. Measured on denali,
2026-12-22: 24 records in 5 transcripts, one text. It names no command, no duration and nothing of
the session, so it draws nothing. It is known by its whole text, never a prefix and never by
`slowTurn`, so a reworded note reports. The sweep does not watch an attachment's keys: the same text
with `slowTurn` false, or `slowTurn` on another known type, passes in silence. Whether to draw a note
that names a command, a duration or anything of the session is the owner's question, once one is met.
The case, over the real binary: `the_slow_turn_note_is_known_by_its_whole_text`.

The note on corrections has two wordings, each one fixed text telling the model to check its next
step against what the person corrected or asked for earlier. Neither says what was corrected, so
neither draws anything.
- #s1208's, one sentence (2.1.354, 2.1.355, 2.1.357). Measured on hong-devserver, 2026-12-22: 17
  records in 14 sessions; the 8 whose place was read each came after a prompt a person typed. Its
  words are not in the 2.1.355 program, where the other notes' are, so they can change with no new
  version.
- #s1405's (2.1.358) says "about the work" and adds a sentence, that this doesn't change how the
  model judges the person's safety. Measured there, 2026-12-29: 4 records in 4 sessions, each after
  a prompt a person typed.

Each is known by its whole text, so the next rewording reports, and so does either sentence of the
second alone. The cases: `the_corrections_note_is_known_by_its_whole_text` and
`the_corrections_notes_second_wording_is_known_by_its_whole_text`.

The time-gap note has two wordings: #s991's
"N minutes passed between your tool call and these results. The current time is N minutes later
than when you made the call." (2.1.340 on), and 2.1.353's "These results are from just now. Any
time that you saw as current before you made the call is now N minutes in the past." Both take
"N minute(s)". Past an hour #s991's takes "N hour(s) and N minute(s)" (one 2.1.345 record,
#s1127). That 2.1.353's wording does the same is inferred, never seen: none of its records ran
past an hour, so the matcher takes that form in both wordings by assumption. Measured by shape on
all four boxes, 2026-12-19: every content under the type was the marker or one of those, and
2.1.353 writes both wordings. Hours alone, another unit, a unit without its number or another
wording still reports. #s993 shows each call's time from its timestamps, so the note draws
nothing: census only, FOLD_VERSION unmoved. The cases:
`a_critical_system_reminder_attachment_is_known` and `the_time_gap_sentence_is_matched_whole`.

**A hook's answer to a permission prompt is known only as measured** (#s1398, Claude Code 2.1.358).
`hook_permission_decision` is not in `ATTACHMENT_TYPES_KNOWN` either: the arm claims a record with
exactly the four keys measured, `decision` "allow" or "deny" and `hookEvent` "PermissionRequest"
(`hook_answered_prompt`). A third decision, another event, a reason or a hook's name reports. It
draws nothing, since the call's own result says the same in `permissionDecision`: a no reads Blocked
(#s600), and a yes says on the card that a hook gave it (next). Measured on 2026-12-29 over 14 days:
11 records on denali, all in one scripted project, none on maunakea or hong-devserver. The case:
`a_hooks_answer_to_a_permission_prompt_is_known_only_as_measured`.

**What a compaction kept beside its summary is counted** (#s1469, Claude Code 2.1.358). The record
a compaction's summary fills (`isCompactSummary`) lists, in `earlierMessages`, what the agent was
also given: items with a `kind` and a `text`. The opened divider ends with a count of the messages
("user"), replies and tool calls ("call") (`KeptMessages::line`, a `note` part on the pages;
FOLD_VERSION 164, RECORD_SCHEMA 50); none of the texts is kept. A "note" is
the client's own word about the list (two texts in all), and a "user" item that is one of its two
interrupt lines is a mark: neither is counted. Not every "user" text is the person's own words (some
were pasted or relayed to the agent), and the client says that of a long reply only the start and
the end are kept. Both keys are in the `user` census and judged by value (`record_value_known`): the
list where every item is of the four kinds with a text and holds its kind's other keys and no more,
the flag beside it (`earlierMessagesSawNoMemory`) only as `true`, both only on a compaction's
summary. A "user" may have `answers` (an id of 32 letters and digits; by its name, what the message
answers, but the id was found in no other record) and `brief`; a "note" has none; a "reply" has `at`
and may have `isCut`; a "call" has `id`, `name`, `input` (an object) and `at`. Anything else reports
under the key's row, and such an item is not counted. `brief` is "other" or "asked", on one item of
each sub-agent's list and on none of a main session's: the value that the sub-agent's own prompt
record has under the same key (#s923) in all 53 compared. `isCut` was true on all
6 replies that had it, 2,184 to 2,467 characters long, where the 135 without were 1,764 at most: by
that it marks a reply that was cut. Nothing is drawn of either, and a cut reply counts as a reply.
REVISIT a kind that is none of the four, or a key or type not named here. Measured on 2026-12-31 on
one box: 1,526 records in 238 sessions, the flag `true` in every record looked at; the calls in 14
of those sessions. The cases:
`a_compaction_counts_what_it_kept_beside_the_summary`, `the_kept_list_is_known_only_as_measured`,
`a_compaction_divider_ends_with_what_it_kept` (the TUI) and the browser cases
`classic_page_says_what_a_compaction_kept` and `app_shell_says_what_a_compaction_kept`.

**A compaction's summary joins its divider past the files put back** (#s1469). The client writes
`compact_file_reference` records between the `compact_boundary` record and the summary, so the
summary reaches back to the empty divider over attachments and task rows, and over nothing else;
with no such divider it stands alone as a result block that ends with the line. Measured on
2026-12-31 on one box, client 2.1.358: none of 1,071 summaries was the record right after its
boundary, 804 had up to 10 of those files' records before them, and no other block stood between.
Before, those 804 were loose cards and their dividers opened to nothing. One compaction is one
divider that holds its summary (#108; `docs/architecture.md`), so the `compaction` record of
`--dump - --json` now holds their `summary` and no `tool` record does. An empty divider holds nothing back
from being made durable: the walk stops at any block that opens a turn, so it reaches only the open
one. The cases: `a_compaction_summary_joins_its_divider_past_the_files_put_back`,
`a_late_summary_reports_the_divider_it_fills` (a running session, whose divider was handed out
first), `a_divider_waiting_for_its_summary_is_made_durable_as_before`,
`a_compaction_divider_filled_past_its_files_counts_what_it_folds` (the TUI) and the two browser
cases above. A page that is open when the summary comes fills the divider it has drawn, with no
reload, and keeps the reader's place: `classic_page_fills_a_divider_whose_summary_comes_late` and
`app_shell_fills_a_divider_whose_summary_comes_late` (#s1478). Two signals tell it: the fold names
the divider as changed (`note_patch` in `replay.rs`) and the live session compares the open turn
with the one it served before (`prefix_intact` in `shared.rs`). The browser cases fail with both
out, not with one; the fold's own is held by `a_late_summary_reports_the_divider_it_fills`.

**The word on a sub-agent's prompt is known only as "other" or "asked"** (#s923, #s1477). The key
`brief` stands on a sub-agent's user records: the prompt that hands it its brief, a later prompt and
a compaction's summary. What "asked" says was looked for and not found. On one Mac, 2027-01-01, it
is on 21 of 241 opening prompts, by clients 2.1.341 to 2.1.357, and the calls behind both words
look the same (the model's own, on the same four types of agent, in turns the person opened), so
neither word is drawn. The constant `BRIEF` in the Claude adapter has the counts. A third word, or
the key on a main session's record, reports (`record_value_known`): REVISIT then, or once something
says what the words mean. The case: `a_brief_is_known_only_as_measured`.

**A background hook's answer is known only as a failure** (#s1467, Claude Code 2.1.358). A hook
set to run in the background (`"async": true`) writes an `async_hook_response` attachment. It is not
in `ATTACHMENT_TYPES_KNOWN`: `hook_note` claims a record whose `response` is an empty object,
`stdout` is empty, `stderr` is text, `showsHookName` is true and `exitCode` is a number other than 0
(`background_hook_failed`), and draws `<hook> failed (exit N) in the background: <first line of
stderr>`, a note in record order, since the record names no call (FOLD_VERSION 164). Anything else
reports, and draws nothing: the hooks documentation says such a hook can return `additionalContext`
and `systemMessage`, which would be a record to judge on its own. Measured on 2026-12-31: 21 records
in a day, 15 read, all of this shape; a clean background run seemed to write none. The cases:
`a_background_hook_that_failed_is_a_note`,
`a_background_hooks_answer_is_known_only_as_a_failure_that_sent_nothing_back` and the browser case
`scenario_a_hook_that_failed_in_the_background_is_noted_after_its_call`.

**A call a hook allowed says so** (#s1398, Hong's choice on #s1400: "Say "allowed by a hook" on that
card"). A hook can answer a permission prompt in the person's place, and nothing told its yes from
theirs. The call's result says it: `permissionDecision` with `decision` "accept" and `source` "hook"
(`hook_allowed_call`), read only from a record holding one result. The decoder makes it a message
(`Message::AllowedByHook`) and the fold marks the call (`ToolExecution::allowed_by_hook`,
`mark_allowed_by_hook`, shared with the golden reference; FOLD_VERSION 160). The pages and the TUI
draw a muted "allowed by a hook" beside the call's time, ahead of how long it waited, a dot between the two
(`present::tool_notes`; a second `wait` chip, RECORD_SCHEMA 47; `app-shell.md` says where), and
`--json` adds `allowed_by: "hook"`, absent otherwise. A yes the person gave says nothing, by the same
choice. Measured on 2026-12-29 over 14 days on maunakea and denali: 8 accepts, all of 2.1.358 on
denali, each with `reasonCode` "safetyCheck". One whose code begins `hook:PreToolUse` is left out: none
has been seen, and such a hook answers before the person would be asked. So is one whose code is missing,
empty or no text (#s1410, FOLD_VERSION 163). Held by
`a_hooks_yes_to_a_permission_prompt_marks_its_call`, `a_call_a_hook_allowed_says_so_in_the_stream`,
`a_call_a_hook_allowed_wears_a_note_before_its_wait`, `a_call_a_hook_allowed_says_so_beside_its_time`
(the TUI) and the browser cases `classic_page_notes_a_call_a_hook_allowed` and
`app_shell_notes_a_call_a_hook_allowed`, each also as `…_outside_the_sandbox`.

**An agent report's wording is watched too** (#s917, Hong's choice on #s919, `text.envelope`
named `agent_report_summary`). Claude Code gives the status `completed` to a report saying the
agent finished ("Agent "…" finished") and to one saying it waits on its own background work
("Agent "…" is waiting on its own background work"), which reads `AgentStatus::Waiting` until the
agent's next report; only the summary's words tell them apart. A `completed` report in neither
wording reads finished, as before, and is named here, so a change in the client's words reaches
the daily review the day it ships rather than turning every waiting agent back into a finished
one unseen (`a_report_waiting_on_its_own_work_reads_waiting_and_an_unknown_wording_is_named`).
Since #s929 (FOLD_VERSION 128) the meta stream records such a report as `AgentEvent::Waiting`
rather than `Finished`, and the header's child carries `waiting` until the agent's next report or
a resume clears it (never with `running`, so no count of active agents moved); the agent lists on
both pages and the TUI's `a` popup draw it as waiting. A `Waiting` event resets a spawn exactly
as `Finished` does but for the mark, so `SessionMeta::push` and the stream's fold stay arm for arm.

**A background command's output is read, and known only as measured** (#s1221, #s1222, Claude Code
2.1.356). When a command the agent ran in the background ends, the client writes what it printed
beside the notice, as `taskDelivery`: about nine in ten inside a mid-turn pickup
(`attachment.taskDelivery` on a `queued_command` of `commandMode` `task-notification`), the rest on
the `user` record that brings the notice between turns. Each task comes once. Measured on denali,
2026-12-23, about 1,370 of them over 3 days; the census comment on `TASK_DELIVERY` has the shape.
Two of its fields mislead: `status` is "completed" whatever the outcome, so the outcome is read from
the exit code in `statusMessage` and from `isError`; and a long text is its last
12,000 or so characters, behind a line of the client's that says so.

**An exit the client calls no failure is Completed** (#s1248): a search that finds nothing exits 1,
`isError` is then false, and the notice says why, `completed (exit code 1: No matches found)`. The row
reads `exit 1` without the failure look, and the phrase opens its output, as on a foreground call's
card (#s126). The flag and the phrase went together in 2 of 2 such ends and 374 of 374 others with a
non-zero exit (denali, 2026-12-23), so they are read only together (`Delivery::is_of`): either without
the other, or beside another exit code, is reported as a delivery not as measured.

What a page makes of it is one row where the notice came (`Block::TaskDelivery`, made by
`pickup_told`), and nothing on the command's own card. It says "Background command", the
command's description out of the notice's summary, the exit code and how long it ran
(`lastUpdatedAt` less `createdAt`), with the output folded under it. Mid-turn it is a row of the run
of calls it came in; between turns it is a line of its own. The client's line about a cut goes, the
row says the start was left out, and the file is offered as a link (`docs/notes/local-files.md`). A
sub-agent's page drew these notices already and gains the output. A main session's drew none
mid-turn. It now draws one that carries a `taskDelivery`, or that names the Yield call whose wait it
ended (`yieldCallId`, at the top of the attachment record), so that "something arrived; it follows
this line" is followed by it. An agent's report is never among them: a main session has it from the
queue, as a card. A notice with neither key draws nothing there, so older transcripts read as before.
`--json` is as it was: a main session's mid-turn row has no line in it, and every other notice keeps
the line it had (`TaskDelivery::stated`).

What `--unknown` reports:
- `record.key user.taskDelivery`: one on a `user` record that is not as measured, or is not beside
  the notice of the same command;
- `text.envelope task_delivery`: the same inside an attachment, whose keys the sweep does not walk;
- `text.envelope background_command_summary`: one read beside a notice worded otherwise than
  `Background command "…" completed (exit code N)`, the same with `N: <phrase>`, or `… failed with exit
  code N`, or giving another exit code. The row is then the notice's own line, with the output still
  under it;
- `text.envelope task_delivery_cut`: an output that opens as a cut one does and names another file
  than `statusMessage` does. Nobody has compared the two paths on real records, so this row says so
  if they ever differ; until then such a line stays in the output, as something the command printed;
- `record.key attachment.yieldCallId`: anything but a non-empty string on a mid-turn pickup of tasks'
  notices.

A command that printed nothing has a record with no fold, and the terminal offers nothing to open.
Both web pages still put their chevron on it: the classic page draws one on every call, and the app
shell gives every call's result a box, an empty one too.

A delivery not as measured says nothing of how the command ended: the row is the notice's own line.
Not met yet: what a killed or timed-out command writes, and a Yield that a Monitor's event ended,
which draws the notice's line with the event under it. The cases: `background_ends` in the Claude
adapter's tests, `a_background_commands_end_is_known_as_measured_in_both_carriers` over the real
binary, and `scenario_a_background_commands_end_is_a_line_with_its_output` on both pages.

**A Claude call's time is read from two timestamps** (#s993, Hong's choice on #s994: "every
Claude call shows its time, as Codex"). Claude's format records no run time for a call, so the
fold takes it from the `timestamp` of the record that made the call to that of the first record
carrying its result, paired by the call's id (`Shaping::time_call`, `call_duration` in the
engine), in whole milliseconds; it reaches the head as the chip a Codex call's recorded duration
already makes ("12s", "16m 50s"), on both pages and in the TUI, and `--json` as `ms`
(FOLD_VERSION 134). It is wall-clock, so it includes any wait for a permission prompt or a
question's answer. No result, a missing timestamp, or an interval that is not positive (a call and
its result in one record, as a server-side consult is written) gives no time; the request log
(`api-request-blob`, no timestamp) pairs nothing. Sub-agent transcripts follow the same rule. The
Qoder CLI and the QoderWork family, which write Claude's format, are left out (`QODER_SHAPING`):
the choice named Claude's calls, and their timestamps were not measured for it. An `Agent`/`Task`
spawn is a sub-agent card, not a call, and shows no chip.

**A started call is a record of its own** (#s1101). Claude Code 2.1.349 writes
`{type: "call-started", sessionId, timestamp, toolUseId, name, input, promptUuid, lastRowUuid}`,
exactly those eight keys and type first, when a tool call really starts: `toolUseId` is the call's
id (the `tool_use` block's `id`, the result's `tool_use_id`), `name` its tool, `input` its input,
`promptUuid` the user record that opened the turn. Measured on maunakea on 2026-12-17: 1,414
records in 5 transcripts, none in a sub-agent's, for Bash, Edit, Write and TaskStop only; on
hong-devserver a headless run wrote one for each Bash call that ran and none for the four the
permission layer refused, so it is written past the permission gate. **With a person answering
the prompt** (#s1104: client 2.1.352, interactive, maunakea, 2026-12-17; two Bash calls answered
Yes, two answered No, one by the menu's No and one by Escape, and one Write answered Yes, each the
only call of its message) no call-started was on disk while the prompt was up. It was written at
the answer, its timestamp within about 20 ms of the key and 5 to 11 s after the prompt showed, and
the result followed it by 15 to 145 ms. A No wrote none: the client wrote `declined-call`
(below) and then an error result. A Bash call's assistant record was already on disk while the prompt was
up, so in that case the call-started came after it; the one Write's assistant
record was written only once the prompt was answered, after the call-started. An Edit or a
TaskStop, and a message with two calls, are unmeasured with a person answering. Across the
stores it lands BEFORE the
assistant records of the message that makes the call (1,395 of 1,414), with a timestamp after
the call record's (p50 57 ms, max 5.9 s), and every one measured had its result later in the
file (a call that never gets one, a session killed mid-call, is unmeasured). It is in
`RECORD_TYPES_KNOWN` and draws nothing of its own (`a_call_started_record_is_known`); it gives its
call a wait (#s1107, below). How each raw-line reader
takes it: `turn_ended` and `local_role` pass it by, through `client_log_line`, since `input` nests
the call's input unescaped and a tool whose input quoted a record would otherwise read as the turn's
end (`turn_ended_reads_a_call_started_line_as_nothing`); the in-flight scan reads it as the call
running (`session-list.md`); the activity clock, `first_event_within` and so the growth proof take
its timestamp as activity (`a_started_call_is_activity`); `continued_in` and `head_entry` look only
for user records and pass it by (read, not tested). **It is no line time to the fold**
(`line_time`, FOLD_VERSION 145): taken as any line's, as the line before a thinking record it was
the thinking clock's zero, later than the thinking, and 590 of 1,158 thinking records measured lost
their duration that way, 148 more timed from it in the same second. (Where several Claude homes
link to one store, as on maunakea, count each transcript once, by its real path: listed through
every home, these counts came out elevenfold.) The record makes no message, so the previous-line
clock was the only use its time had in the fold; checked one by one, the others go by a line's own
time (`call_duration` from the call's record to its result, turn stamps, the task fold's line time,
an agent's report, a turn's duration) or by every record's (the session span, which stays as it
was), and the time chip and `--json`'s `ms` stay byte for byte
(`a_call_started_line_is_no_thinking_clock`, `a_call_started_line_adds_only_wait_ms_to_the_stream`).
RECORD_SCHEMA stays: the renderer did not change, and a durable entry is checked against the fold
version too, so every cached record is rendered again.

**A started call says how long it waited** (#s1107, Hong's choice on #s1102). A call's time runs
from its call record to its result, so a call that waited, on a permission prompt or behind an
earlier call of its message, read longer than it ran and nothing said why. Its wait is the
call-started's timestamp minus the call record's: the decoder makes it a message of its own
(`Message::CallStarted`, the record's time, kept apart from the line time above), and the fold
keeps the first for each id and records the wait when the call's result joins
(`ToolExecution::wait`, `record_wait`, shared with the golden reference; FOLD_VERSION 146), in
whichever order the two records came: before the call record, as across the stores, or after it,
as a Bash call answered at a prompt writes it. Only a call whose time was recorded gets one, so
Qoder's calls, which are not timed, and a call with no result have none; a wait that is not
positive is none too. The fold holds at most 256 call-starts waiting for their results. A resume
point is where a turn may open, and one can fall between a call-started and its call's record (a
queued prompt picked up there), so the held call-starts cross a resume in the meta stream as the
stopped replies do (`started` on a resume record, written whole when it changes; a v145 stream has
none and is refolded anyway). The cached `--json` dump and the live page fold by resume, so without
it a resumed fold lost the wait a cold fold has (`call_wait_resume.rs`, every cut). The pages
and the TUI note a wait of a second or more beside the call's time, "waited 1.60s" in the time's
own words (`present::tool_wait_note`; a `wait` chip right after the time chip, RECORD_SCHEMA 41;
`app-shell.md` says where each page draws it). The time itself is unchanged. `--json` keeps each
call's `ms` exactly as it was and adds `wait_ms`, whole milliseconds, any wait, present only when
a call-started gave one (option 1 of #s1102, Hong's choice, the contract change it covers). Measured
on maunakea, 1,400 calls: wait p50 57 ms, p90 85 ms, 18 at a second or more, the longest 5.9 s.
Held by `a_call_started_gives_its_call_a_wait` (both orders, line by line too),
`a_call_started_gives_its_call_wait_ms`, `a_call_that_waited_a_second_wears_a_wait_note`,
`a_call_that_waited_a_second_says_so_beside_its_time` (the TUI) and the browser cases
`classic_page_notes_a_call_that_waited` and `app_shell_notes_a_call_that_waited`.

**A declined call is a record of its own** (#s1106). When the person answers No to a permission
prompt (the menu's No, or Escape), Claude Code 2.1.352 writes `{type: "declined-call", sessionId,
call}`, type first, with no timestamp or uuid, right before the call's error result. `call` is
`{id, name, fromHost, madeElsewhere, at, input, message, markers}` in that order: the call's id and
tool, its input nested whole, an ISO time, two booleans (false), a string, and an array. Measured on
maunakea on 2026-12-17 over every Claude store, each transcript counted once: 2 records, both in
the one interactive transcript #s1104 made, both Bash, each with no call-started for its id and its
error result right after it. `message` equalled that result's text byte for byte both times, and
`markers` was empty, so the record carries nothing the card does not already show through the
error result. It is in `RECORD_TYPES_KNOWN`, unread, and draws nothing
(`a_declined_call_record_is_known`). Its raw readers pass it by: `turn_ended` and `local_role`
through `client_log_line` (`turn_ended_reads_no_declined_call_as_the_conversation`), and the
in-flight scan by its type, so its input is never a call or a result and the call it names reads as
its own record left it until the error result closes it
(`a_declined_call_is_neither_a_call_nor_a_result`). It has no `timestamp`, so it is no line time to
the fold and no activity of its own to the clocks; FOLD_VERSION and RECORD_SCHEMA stay. What would
change that: a `message` that differs from the result (words the person typed with the No, a RENDER
question for the owner), a non-empty `markers`, a call made elsewhere, a tool other than Bash, a
decline with no result after it, or one in a sub-agent's or a headless transcript, none of which
has been seen.

**A refused call may carry the warning its permission prompt showed** (#s1397). The record with the
call's error result can have `toolDenialNote: {rejection, text}`: `rejection` repeats the client's
refusal sentence, and `text` is one opening line of the client's and then the warning. The first six
records were met on 2.1.358; clients 2.1.356 and 2.1.357 already name the key. The call keeps the
warning in a field of its own (`ToolUse::prompt_warning`, read by `prompt_warning`; FOLD_VERSION 161,
RECORD_SCHEMA 48). Both pages and the TUI draw it under "The permission prompt showed this warning:",
before the person's own words and never as them, and right under the "rejected" note of an edit or a
write. `--json` does not carry it. The key is known in the one shape that is read: another shape, or
a call not read as refused before it ran, reports (`a_refused_call_carries_the_warning_its_prompt_showed`).
The census sees the record and not its call, so the key is known and the warning drawn nowhere on
three more kinds of record, none met yet: a refused question, which keeps its own reading; a refused
`Agent` or `Task` call, which has a card of its own (#s1412); and a result whose call is not in the
transcript. `toolDenialByPerson` (#s1399), beside
it, is known and unread, only as `true` on one failed result the person rejected; a record without it
does not say that somebody else refused.

**The errored `Agent` calls measured started no agent** (#s1412). Such a result carries no agent id
and no status word, only `is_error` and the client's text, so the fold marks the call Failed: its head
says "failed" (with a blank error too), its error stands where the report would, and `--json` says
`failed`. It read "launched" and `running` for good, and the TUI's `a active` counted it. Measured on
one machine, 2026-12-29: 6 of 2,168 calls, each naming an agent type the session lacks, 3 with
`toolUseResult` a string and 3 with none (`an_agent_call_that_errored_reads_failed`). A refused, blocked or stopped `Agent` call was met in
none of its 2,400 transcripts, where the same sweep found over 1,000 refusals of other tools; such a
call would read failed too, with the client's sentence, and so would one the person stopped while it ran
(#s949) or whose session ended under it (#s1114), which any other call reads as cancelled. REVISIT: one
met. `AgentStatus` has no word for declined, blocked or cancelled, so `--json` would need one.

**`agent-replay --field-coverage` is the other half** (#363): `--unknown` catches a NEW shape, and
cannot catch a KNOWN field going empty after a client update — a usage block that stops arriving
makes the cost a silent lower bound. Each adapter declares the short list its cost and cards read
(`COVERAGE_FIELDS`; Claude Code, Codex, the Antigravity CLI, Qoder and the QoderWork family), and
the report gives each field's fill rate per client version, flagging the newest version that
writes one clearly (`coverage::DROP`, 20 points) less often than the best version before it. Run
over a window (`--since 14d`), a drop is the news: a client update stopped writing something the
cost or a card reads. **A version is judged against its own ENGINE LINE alone** (#s855, Hong's
choice on #s861): reading a version as one client's past holds while one agent means one client,
and stops holding for a family that pools engines — Qwenwork picks an engine per chat, so a chat
on its bundled opencode engine is mirrored under the ENGINE's version (45.4% of 4,246 answers
carry `assistant.message.usage`, engine 1.18.18-beta-26111701) beside native chats under the
CLIENT's (0 of 1,058, client 1.1.71), two lines of one agent that each read as the other's past.
No choice of DENOMINATOR fixes it, which is why the fix is not a declaration: the counts never
pooled, being keyed by version already, so the defect was in the COMPARISON. `TranscriptAdapter::
coverage_line` answers which line a transcript belongs to (`None`, the default, is the one line
every other agent has), `Tally::record` keeps its meaning and `record_in_line` carries a line, and
`rows()` groups by (agent, field, line); the line rides on `Row` but is never emitted, the
`--json` row being built key by key at its caller, so that stream keeps its keys and values, and
with no line named the grouping is what it always was, down to the order. Where a line IS named a
field can have a row per line, so `--json` is no longer unique per (agent, field, version) — two
lines stating one version string give two rows — and the daily review, which keys a dropped row
`<field>@<version>`, merges them. The family answers by PROVENANCE — a transcript under one of
the mirrors this crate writes — never by the shape of a version string, since the projector
writes the family's ordinary shapes precisely so every reader takes a mirror as any other
transcript. An adapter that
pools engines without naming them keeps the default and keeps the defect: the report cannot tell
apart lines the adapter does not. Today the engine line sorts newest (18 beats 1 at the second
component) so the pooled comparison ran harmlessly; it fires the moment a native line outranks the
engine's, which a client 1.19 would, and that is the direction the cases are written in. **The
person's table shows one row per agent, field and LINE**, the line named beside the agent
(`qwenwork/opencode`). **Every left column is as wide as the rows actually shown**, floored at the
width it printed before (#s865): AGENT at 18 where a line is named and 8 where none is, FIELD at 46,
NEWEST at 12. So a box whose cells all fit prints byte-identically — which is NOT every box, and the
exception is the point: an `antigravity` box's AGENT column goes from 8 to 11, because 8 never fitted
that name and the old output was the misaligned one. That one needs no engine line at all, and is
old code newly exposed rather than a defect anyone lived with: the 8-wide column dates from #363,
but #s850 and #s851 of 2026-12-05 are what gave that agent declared fields and `qoderwork` its 9.
Two of the three widenings are load-bearing and each is named by the case that catches it when
mutated alone (`the_table_columns_line_up_for_a_box_with_two_engine_lines` for NEWEST's 12 against
an engine version of 21, `…_for_a_box_whose_agents_are_named_differently` for AGENT's 8 against 11).
FIELD's is the one no case reaches, since the longest name the adapters declare is 43 — of 36
entries across their five `COVERAGE_FIELDS` blocks, 22 of them distinct — so its WIDENING is
prophylactic and is not claimed as more. Its floor is held like the other three:
`a_table_whose_cells_fit_prints_the_width_it_always_did` compares the whole header byte for byte, so
all four fail it when removed alone, because a widening that crept in unasked would be as wrong as
the misalignment and nothing else would catch it. Per line because the table's NEWEST column names
a version and across lines there is no newest: the first attempt kept one row per (agent, field) and picked
by map order, which with no drop anywhere showed the native line's 0.0% of 1,058 while the same
field was written 45.4% of 4,246 on the mirrored one. Within a line the row shown is always the
version JUDGED, every row ahead of it being thin, so no preference beyond thin-gives-way-to-
well-counted is needed. The cases are
`two_engine_lines_of_one_agent_are_never_each_others_past` (the lines apart, the same counts
pooled, and a drop inside one line judged against that line's own past, which is set BELOW the
other line's rate so the assertion can tell grouped from pooled),
`two_engine_lines_of_one_family_are_not_each_others_past`,
`a_drop_inside_one_engine_line_is_still_shown_to_a_person` and
`two_engine_lines_with_no_drop_both_reach_a_person` (the last three end-to-end through the binary
over a store holding both lines). **Which records a row is asked of decides what it can catch**
(#s850): a row
asked only of the records that already carry what it watches has nothing left to count when the
field stops arriving, and the row VANISHES, which reads exactly like an agent nobody ran — so
Antigravity asks every `PLANNER_RESPONSE` for `input_tokens` and `output_tokens`, whose rate then
falls to 0, and asks only a step that reports usage which model spent it and which part was
cached. **The rule applies to Claude's own list, and the measurement decides which way** (#s857):
the 1-hour/5-minute cache split was asked only of the answers that WROTE to the cache, a sibling
inside the same `usage` object, and is asked of every answer that reports usage now — because the
split turned out not to depend on the write at all (measured over 1,312,997 answers, client
2.1.218 to 2.1.337: present on every one, the 1,058 that a sweep minutes earlier saw reporting
usage and writing nothing included), so widening costs no precision, where widening Antigravity's
`model` would have read a rate below one with nothing changed in the client. The share the narrow
population kept is the test: 0.99919 here, moving 0.01000 across the versions carrying
`MIN_RECORDS` answers or more, against the 0.2 a drop fires on, so the rate stays a client
property rather than becoming a workload ratio. **An agent whose records state no version gets
fill rates and no flag**: an agy step names
no client version, so its rows all key under `?` and the newest-against-the-best comparison has
nothing to compare — of six conversations measured on two boxes, the five up to 2026-11-13 carry
no `model` and the one after it does, exactly the move this report cannot flag and `--unknown`
does report, per session, as `model.unpriced`. An adapter that declares nothing is not read at
all: before #s850, `--field-coverage` over an agy transcript answered `read 0 transcript(s)`,
which was the Qoder, QoderWork and Qwenwork families' state until #s851 declared theirs. Those
three share one list per family, so what each leg rests on differs: Qoder was measured on a real
store; Qwenwork on a native store on one box and, on the other, only on the MIRRORS this crate
writes, which measure the projector and not the client; and QoderWork is DECLARED but unmeasured —
neither box has such a store, so its rows are a reading of the fold, not of a client. A row there
watches the path the COST reads, never a nearer one that would read full while the fold got
nothing: Qoder's `assistant.requestId` sits at 0 of 28 (0 of 3,602 over both stores) because the
client writes its id at `requestTokenAnchor.requestId` instead, and that 0% is the finding — a
standing 0 cannot FLAG, since the comparison is against earlier versions, so it is a line to read
and not an alarm to wait for. The declaration is held by `tests/field_coverage.rs`, whose agy case
counts the records each row is asked of, since that is the whole claim. **The row and the fold are
held to ONE path** (#s860, `the_qwork_usage_row_and_the_fold_read_one_path`): the family's
`assistant.message.usage` row and the accumulator its adapter hands out both read
`/message/usage` and nothing nearer, and they answer the same of every answer this session is
billed for — an answer reporting tokens, one reporting none, the real anchored shape, Qoder's
zeroed counts beside `usage.credits`, which the fold prices and a TOKENS-only reading of it called
uncredited, and the mirror's `usage.cost_usd`, the family's other declared money row, whose
absence had left the helper's stated-cost leg holding nothing. So a reader who teaches the cost a
nearer path without moving the row — leaving the
row reading full while the cost gets nothing, or the row at 0% while the cost quietly counts —
goes red instead of drifting. **Since #s868 the path is in ONE place**: `MESSAGE_USAGE` and the
accessor `message_usage` in the Claude `metrics.rs`, with the money leaves beside them as consts
(`credits`, `cost_usd`, the `cache_creation` split, a compaction's `compactUsage`), and every
usage coverage row reads through the same accessor and keys, so moving the path for the cost
moves the rows. What a const cannot stop is the fold ADDING a second read beside it, which no
record can show; `the_fold_names_its_money_path_in_one_place` reads the fold's own code for that,
against the const: every `"/message/…` string literal there, in any form, must be `/message/model`,
`/message/id` or the const's one definition, so a new path of any name fails it (the #s860 word
list missed `/message/spend`), and so does a deeper read of the usage object written out, which
belongs on the accessor; both reverse #s860's census on purpose, and its doc comment says why. A
`get("message")` chain, a `pointer("/message")` then `.get(…)`, another file, non-test code below
the test module and a path built at run time still go unseen; a cut that moved up fails it, since
the scan must reach the fold's last reader and both non-money paths. It also ties
the rows' `--json` names to the consts. Where they are MEANT to differ is asserted with each reason, since the row asks what the
CLIENT WROTE and the fold what THIS SESSION owes: a copied reply (#s683) is written here and
billed there; a `usage` object holding nothing the cost reads is present for the sweep and worth
nothing to the bill; and `billable: false` beside credits is written and deducts nothing, by the
published rule that a failed call costs nothing. A fourth is a clause rather than an assert, since
no single record can carry it: within one call the client repeats a cumulative usage on each line,
so two lines both count as written while the fold credits only the growth.

The channel is `claude-replay-engine/src/unknown.rs`, re-exported through `engine/seam.rs` as
`note_unknown`/`UnknownAt` so all three families and any third-party adapter report the same way.
It costs nothing when nothing is new: a recognised shape never reaches it, because the adapter's
own `match` answers first. It never holds content — a kind, a name, a count, a version and one
locator, safe to paste into an issue.

**A line that is `{}` is not a shape** (#s1210). Four files on hong-devserver, 2026-12-22, each held that
one line. They look like a test's, though what wrote them wasn't found. It holds nothing, so nothing was
dropped and it is not reported, in any store the Claude decoder reads; Antigravity's own check still
reports one. A record with any key and no type is reported as `(absent)`, and so is a line that is no
object; that name goes on no known list. The case: `an_empty_object_is_no_record_type`.

**An Antigravity command's exit code is read from the result's `exit_code` key** (#s1274), which agy
1.6.4 brought (6 results in 3 conversations on diablo, 2026-12-25; 1.5.27 wrote none), and the header
sentence, `Command exited with code N.`, is the fallback for a result without the key. The key was seen
on `run_command` results that are `DONE`, always beside the header and agreeing with it, so it is read
on those alone: a running, canceled or failed step, and another tool's result, reads as before. A value
that is no whole number an exit code can hold is not read and is reported. The cases:
`a_command_result_is_read_by_its_exit_code_key_then_by_its_header` and
`an_antigravity_exit_code_is_known_only_as_a_whole_number`.

**A command an Antigravity session ran in the background ends in a `SYSTEM_MESSAGE` step** (#s1279;
agy 1.6.4, eight tasks of made-up commands on diablo, 2026-12-26). The call's own result is `RUNNING`
and only names the task (`Tool is running as a background task with task id: <conversation>/task-N`,
then its description and its log). The end comes later, in any order, from the task as the sender:
- `Task id "<task>" finished with result:`, then `Duration: 26s`, `Command exited with code N.`, and
  `Command output:` with what it printed, or `No output from the command.`. Every exit code is worded
  so, 0 included; the step has no `exit_code` key.
- A long output is cut in its middle, under two lines of the client's that name the file holding it
  all. They stay in the output, since they say what is missing.
- `Task id "<task>" was canceled with result:` for a task the agent stopped (`manage_task`), and for a
  command that a signal ended.
- A task still running when the client goes away leaves nothing then. Once the session goes on, the
  client sends one notice for all of them (#s1337), from `sender=system`: `[Notice] All your subagents
  and background tasks have been stopped due to <why>.`, or the same of `background tasks` alone, which
  the installed client holds and no transcript has shown. Two sessions on diablo have the first, right
  after the next prompt: one whose only sub-agent had reported by then, one that had run nothing. It
  ends each command then running as cancelled, its sentence under the row. The first also ends each
  sub-agent's open round, which a message to that sub-agent opens again; under the second the
  client resumes them itself. Another wording of `[Notice] All your …` is reported.

The end is a row where it arrived, with the exit code, the time and the output under it
(`Block::TaskDelivery`, as Claude Code's is, #s1221, and for its reason): nothing goes on the call,
whose turn may have closed by then, and `--json` has no line of it. The call's own card says only that
it went to the background.
The time and the code are read above the output's own line alone, so a command that prints such words
says nothing of its end. Another wording is reported and claims no outcome (#s1331, #s1335): the end of
a command told as finished whose exit code or time we can't read, and any other message of a task's
whose first line opens with `Task` and names it, in quotes. That second kind draws no row, so the call
goes on reading as in the background. What a task sends without naming itself so is not reported, nor
what one agent writes to another. The cases are at the end of
`claude-replay-agents/tests/antigravity_subagents.rs`, and
`an_antigravity_background_end_worded_another_way_is_reported`.

**It sweeps every store, whatever directory it runs from** (#276 — it used the viewer's cwd-scoped
discovery and scanned nothing from `/tmp`): the newest 200 transcripts machine-wide, or with
`--since 1d` every one modified in that window, and `--json` gives one object per row
(`agent, count, where, name, version, example`). Sub-agent transcripts are swept beside the
sessions (#s370; `--field-coverage` too): half the refusal notes and sandbox attachments one
machine held were in sub-agents alone, where a 2.1.310 shape went unreported for two weeks. A
Claude sub-agent's row names its ROOT session as the example. It also names every MODEL that produced tokens
with no price in `claude-replay-engine/pricing.json` (`where: model.unpriced`, counted in sessions):
that session's cost silently becomes a lower bound. A model its adapter calls deliberately unpriced
is left out (`TranscriptAdapter::deliberately_unpriced`, #s671: Qwenwork's routing modes, `mode-` and
32 hex digits, which its gateway resolves to a model it never names); its cost still reads unpriced.
The Qoder adapter leaves out `auto` and `qmodel_latest` (#s1095), the two ids the Qoder stores of
denali and hong-devserver held on 2026-12-17: a router and an alias whose target moves, both billed
by Qoder in its own credits; Qoder publishes no price per token. Its answers write their counts at 0, but a
compaction writes real ones beside its credits, so every Qoder session that compacted was reported.
The ids the Qoder app's picker names and no store has shown (`qmodel_38max`, a dated model, the other
`*model_latest` aliases, the tiers `lite` to `ultimate`) are still reported, as QoderWork's were left
by #s671: add one by the same rule once a store shows it.
And every FILE a store holds that no reader can
open (`where: store.unread`, #s385, Hong's choice on #s384): a Codex rollout with an ending nothing
reads, named by that ending, or a `.jsonl.zst` that does not decode, counted in files, the example
its path. Codex compressed 3,416 of one machine's sessions to `.jsonl.zst` (#s383), and discovery
passed over every one for a month without a word. **The person's table lines up as
`--field-coverage`'s does** (#s875): the agent, name and version columns are as wide as the rows
shown, floored at the 10, 28 and 10 they always printed, so a box whose cells fit prints what it
printed before; WHERE keeps its 18, a closed set whose longest word is 17. Three cells overflowed:
`antigravity` (11), that adapter's own names (up to 46) and an opencode mirror's engine version
(21). No program parses that text (the daily review and the canary read `--json`, which this left
byte-identical; the byte gate renders no sweep; the two older cases that read it use `contains`), so
the floors are kept for the reader, and they also keep each header word in its column over a column
of `-`. Mutated one at a time, in `tests/unknown_sweep.rs`:
`the_table_columns_line_up_for_a_box_whose_agents_are_named_differently` catches the agent and name
widenings, `…_for_an_engine_version_longer_than_its_column` the version's, and
`a_table_whose_cells_fit_prints_what_it_always_did` every floor.

An internal daily review reads both sweeps and queues what it finds; it is part of the owner's
process, not of this repository (its notes are imported at the end of CLAUDE.md's *Releasing*).
