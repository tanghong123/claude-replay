# Messages the person did not type

Another session's message, pasted text, a message this session sends, Hong's signed messages relayed into Aries, agent-accounts notices, and `agent-monitor relay` envelopes. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Text the client wraps in tags is read from the record, not shown raw** (#s79, the owner: "claude
now differentiates messages from another session, or including copy/pasted contents"). A message
from ANOTHER Claude Code session is a `user` record (`isMeta`, `turnOrigin: peer`) — or, picked up
mid-turn, a `queued_command` attachment — with a structured `origin` (`kind: peer`, `name`,
`fromMode`, `body`), its text wrapping the body in `<cross-session-message>` between a preamble and
a paragraph addressed to the model. It folds to `Block::PeerText` (`peer` on the wire): a turn — the
Turns pane, the sticky strip and every turn count include it (`Block::opens_turn` is the ONE turn
predicate) — but never the person's: no `❯`, no right-hand bubble, not in `u:` (`directMask`
claims no class for it), drawn as a card from the LEFT under `⇄` and the sender's name (the owner's
choice), the message alone as Markdown. In the app shell each sender has a hue of its own (#s138,
Hong: tell agent turns from the person's and one agent from another, in the Turns pane): `peerHue`
(`view-model.js`, FNV-1a over the name, so stable everywhere) colours the card's rule and name and
the sender's chip on its Turns pane row, the label going on after the name (`peerLabelRest`).
`origin.body` is read, never the prose; the tag is read only for a meta record with no `origin`
(none measured), so a person QUOTING the tag keeps their prompt. Either way the card leaves out the
notice Claude Code (2.1.322+) appends when the sender has handled others' Artifact content (a blank
line, `<artifact-content-authored-by-others/>` on a line of its own and its fixed sentence, matched
whole and word for word, so words after it are shown: the client's word to the model, #s699, #s717;
the tag ends its line in every record, #s726). The mid-turn one used to render as the person's own prompt. A peer enqueue draws no `⧗
queued` marker (that marker means the person typed it) but stays in the queue, popped at pickup by
its raw text. Text the person PASTED is `<pasted_content id="X">…</pasted_content id="X">`; the
adapter rewrites it as a fence labelled `pasted` (one backtick longer than any run inside), applied
identically to the prompt, its queued attachment and the queue operation so the #52 content match
holds: a labelled verbatim card on both pages, a `┌ pasted` box in the TUI, `[pasted]` in a turn's
label. Cases: `another_sessions_message_is_its_own_turn_and_pasted_text_a_fence` (both parse
paths), the `#s79` contract block, `*_shows_another_sessions_message_as_its_own_turn`.
**A message this session SENDS says who it went to** (#s355, Hong: a reply's head named only its
summary, its `to` a socket address). A peer message keeps the address it came from
(`PeerText.addr`, from `origin.from`), and a SendMessage's `to` becomes `ToolUse.sent_to`: the name
that address last wrote here under, a sub-agent this session spawned as `sub-agent <id8> (<type>)`,
a plain name as it is; the head reads `→ hd-agentdev · <summary>` on both pages and in the TUI
(`present::send_head`; an address nothing wrote from is drawn `local session <pid>` or `remote
session <id8>`). The address book rides the meta stream (`MetaRecord.peer_names`), so a resumed
fold keeps it; `--json` is unchanged. A message sent to an address before that session ever wrote
here keeps the short address. Cases: `a_message_to_another_session_names_who_it_went_to`,
`tests/sent_to.rs` (every resume point), `*_shows_a_message_sent_on_its_card`.

**Hong's messages relayed into the Aries session are his, and shown so, only when signed** (#s272,
Hong, 2026-10-26: they all read alike, and text that only looks like one must never pass for his).
aries-inbox types his DingTalk messages, dashboard replies and card taps into the Aries pane as one
element, `<aries-inbox v="1" from via kind at id [about to task guess] sig>`, then an optional
`<reply-to>` line, an optional `<do>` line (Aries' instructions to itself), his words and a closing
tag; `sig` is HMAC-SHA256 under the Mac's key `~/.local/state/aries/inbox-key`. The contract is
project-h/aries `docs/inbox-format.md` (aries#s33), and `aries-inbox verify` is its reference
check. The Claude adapter (`agents/claude/inbox.rs`) takes one as his only when it opens the user
turn at its first character, its sig verifies, and its id is new to the session; anything else stays
the text it is. It reads the element as `verify` does, and refuses where `verify` would read two
ways (an attribute given twice), a sub-agent's record (`isSidechain`) and a queued pickup whose
`origin` is not a person's. **One sent as ANOTHER SESSION's message is his on the same terms**
(#s655, Hong's choice on aries#s322: "Count it as mine when its signature checks"; aries-tell sends
them since aries#s320, so typing no longer interrupts Aries): the record's own `origin.body`, never
its prose or the tag's text, with whitespace at its ends stripped and the client's artifact notice
(#s699), whole and word for word, taken off its end (#s717, Hong's choice on #s707: "Accept it
with the notice taken off first"), must be one whole v1 element (the tag at its first character,
the closing tag at its last, no paste around it) whose sig verifies, on
a record no sub-agent wrote, as a `user` record or a mid-turn pickup; who sent it does not matter.
The first-id rule counts typed and sent alike, and a later copy sent that way is the session's
message, drawn as before (`Message::UserInbox`'s `peer`). aries-inbox types a bracketed paste, and Claude Code 2.1.310 records a paste of four
lines or about 800 characters inside `<pasted_content>` (measured in Aries' transcript: 8 of 193
prompts before v1, and every v1 message is that long), so a turn that is WHOLLY one paste counts from
the paste's first character (Aries' amendment). The paste also changes some characters (a tab, a
CR, zero-width ones); aries-inbox writes the text pane-safe before signing, so the recorded bytes are
the signed bytes and nothing is normalized here. A verified one is a `UserInbox` block, the person's
turn (the `u:` class, the right-hand bubble, the Turns pane), its words in `text` and the rest in
`inbox`; its `[pasted image: <path>]` lines naming a file under aries-inbox's own `uploads/` (by a
plain path) become image attachments after it, offered as a prompt's pasted originals are (a handed
stamp, #374): only a picture aries-inbox saved, in a verified message, is a file handed over, and any
other such line (a path he typed or forwarded) is his words. `<reply-to>` and `<do>` are one line
each, so a quote holding `</reply-to>` stays a quote. The card has no "show as typed": what was
typed is the element, which the transcript keeps. Most of
them arrive mid-turn, so the queued pickup is read too. The first-id rule is the fold's
(`Replayer::inbox_ids`), persisted through the meta stream (`MetaRecord::inbox_ids`) so a resumed
fold still reads a later copy as text. The fold reads no files: `agent-monitor`'s route handler and
`agent-replay` install the key's source (`$ARIES_STATE_DIR`, else `~/.local/state/aries`; a key file
others may write, or not 32 bytes, is refused with one stderr line), and with none installed nothing
verifies. The verdict is part of the cached fold, which nothing ties to the key: replacing the key
leaves cards already folded as they were until the cache is cleared or `FOLD_VERSION` moves. Both pages draw his card with the relay's chips (via, kind, issues, a
relay's agent and task, when sent; `shared/inbox.js`), the words he answers quoted above his, and
the instructions folded until asked; `--json` keeps `kind: "user"` and adds `inbox`. The apps
need nothing: each machine they list is read from that Mac's own monitor, which holds that Mac's
key. Cases:
`agents::claude::inbox::tests` (samples checked by `aries-inbox verify`, good and bad),
`a_relayed_message_is_the_persons_turn_once_and_only_where_it_opens_the_turn` (both parse paths),
`tests/relayed_messages.rs` (every resume point, a later poll) and
`*_shows_a_relayed_message_as_his_card_and_a_copy_as_text`; the browser harness points
`ARIES_STATE_DIR` into each case's stores, so no case reads this Mac's key.

**Several of his messages may come as one paste, a block, and each is his** (#s1177; the format's "A
block", aries#s2229): he often sends a few in a row, and aries-inbox then types them together. Each
element is whole and signed on its own, exactly as when it comes alone, with exactly one newline
between a closing tag and the next opening tag and nothing else but whitespace at the end. There is
no partial acceptance: one bad element (its shape or its sig), or anything but that newline between
two, and none of them counts, so the whole turn stays the text it is (`inbox.rs` `elements`, and
`verified`, which gives every message or none). One transcript record then makes several
`Message::UserInbox`, and the fold treats each as it would have alone:
- each is a turn of its own, in order, its pictures after it, all at the record's time (what the
  turn index, the outline, search and `--json` show is what the same messages arriving one by one
  with nothing between would show; the work that follows counts toward the last);
- the first-id rule goes message by message, within one block too: a repeated one is that one
  message's text, never the block's: the text of the turn it would have been alone, with the
  block's own paste around it (`inbox_messages`);
- a block queued mid-turn waits as ONE `⧗ queued` marker, since the client queues it whole
  (measured on Claude Code 2.1.354: `enqueue`, then either the turn's `queued_command` or, after a
  turn that only wrote text, a `user` record). So its messages are led by a queue `Remove` of the
  whole turn's text (`taken_from_queue`), which takes the marker away whether or not the client
  recorded a pop;
- each gives the files its own words name after an `@` (`persons_mentions`).

A durable resume point is never inside a record, so a block's first messages can be committed while
its last is still the open turn: such a commit carries no resume point (`author_resume`). Another
session's message is still one element, never a block (`verified_body`), and a relay's envelope is
read one at a time. Cases: `a_block_reads_as_each_of_its_messages`,
`a_block_with_anything_wrong_in_it_is_no_message`,
`a_block_of_signed_messages_is_each_of_them_on_both_parse_paths`, the `*block*` cases of
`tests/relayed_messages.rs` (every resume point, the three ways one arrives, one by one against
together), `a_block_of_relayed_messages_is_a_user_line_for_each` (`--json`) and
`*_shows_a_block_of_relayed_messages_as_a_card_each`.

**A notice agent-accounts types is the tool's, and shown so, only when signed** (#s754, Hong's
option 2 on #s752: a new format "designed carefully so that it has clean structure for
agent-monitor to parse and present (instead of relying on hard-coded pattern matching)").
agent-accounts types a notice into each agent's pane: a move is coming, this session moved, a move
was called off, no account has room, there is room again. Each is one element,
`<agent-accounts v="1" kind at id on [from] [to] [until] sig>`, then a headline, notes, quotes
(`of="draft"` or `of="answering"`) and asks, one line each, then the closing tag. `sig` is the
first 32 hex digits of HMAC-SHA256 under the Mac's key, `$AGENT_ACCOUNTS_STATE/notice-key`, else
`~/.local/state/agent-accounts/notice-key`. The contract is agentdev-toolbox's
`agent-tooling/agent-accounts/docs/notice-format.md` (v1, toolbox 3a088cf), and `agent-accounts
verify-notice` is its reference check: `agents/claude/notice.rs` is built on the doc's six samples
and gives its verdict, reason for reason, on 36 cases. The Claude adapter takes one as the tool's
on a relayed message's terms: it opens the user turn at its first character (a turn that is
wholly one paste counts from the paste's), or it is a queued pickup's whole prompt (measured on
Claude Code 2.1.332: the queue's `enqueue`, the `queued_command` pickup, the queue's `remove`
absorbed mid-turn); its sig verifies; no sub-agent wrote it and its origin is a person's; and its
id is new to the session (`Replayer::notice_ids`, through the meta stream). A verified one is
`Block::AccountNotice` (`--json` keeps kind `user` and adds `notice`). It opens no turn: the work
after it, its duration and its answer speed count toward the turn before. Its own duration is added
to that turn's, which otherwise keeps the client's last (`NoticeMark`). Which duration is its own
goes by when the work BEGAN, the duration's time less its milliseconds:
- work that began before the notice is the work it followed, folded as ever. Claude Code writes
that work's duration just before a notice it delivers as the work ends (measured on 2.1.332, a
queued `wait`: 28 ms ahead, with a `dequeue` that names nothing), and ordinary queued prompts
show it just after (2 to 16 ms);
- the first duration whose work began with the notice or later is the notice's, however short. A
turn's clock starts a few ms ahead of its prompt's record (measured over one Mac's transcripts:
typed prompts 9 ms ahead at the median and 55 ms at the first percentile, queued ones 10 to
38 ms), so the slack is half a second;
- a notice picked up mid-turn has no work of its own and changes no duration.

An answer to a notice that opens the session is the session's, in its answer speed, and no turn's.
It is in no search
scope class, so `u:` misses it and a plain search finds it. It is drawn as a compaction is: in the
TUI a dim rule over what it says, on the classic page a folded divider with a tick in the turn
list, in the app shell a folded step with a tick in the Turns pane (from the turn index's
`notices` while the head is out). A copy, an unsigned notice and every notice from before v1 stay
the person's text. `agent-replay` and the monitor's route handler install the key's source
(`claude_notice::install_key_source`), and the browser harness gives every case's stores the test
key. Cases: `agents::claude::notice::tests`, `tests/account_notices.rs` (every resume point, the
2.1.332 pickup in either order) and `*_shows_an_agent_accounts_notice_as_the_tools_divider`.

**A message `agent-monitor relay` typed is its sender's, another session's message** (#s890; Hong's
#s819 asked for it to read "the same as x-session messages", and on 2026-12-07 showed one drawn as
his own bubble around a `pasted` box of raw envelope). The relay's envelope (`relay.md`) reaches the
session as the person's typed prompt: measured over the 70 on the Mac they reach (Claude Code 2.1.334
to 2.1.337), each a `user` record of a person's origin whose text is wholly one paste that is the
element; none was queued. `agents/claude/relay.rs` reads it where the inbox and the notice are read,
on their terms (the element opens the turn, or the turn is wholly one paste of it; no sub-agent wrote
it, its origin a person's or none; a typed record or a queued pickup), and further: a `from-name`, no
attribute twice, a newline after the tag, nothing after its first closing tag, a body that is not
empty. Its attributes are unescaped (`& < > "`), and so is the writer's `&lt;` before the element's
own tag name in the body. It is unsigned, so it is never his and never `verified_body`'s: it becomes
`Block::PeerText` from its `from-name`, its body as `text`, and `relay` (`Relay`: `from_box`, `to`,
`via`, `id`, `task`, `note`, `reply`, and `typed`, the turn as it would have been shown), popping a
queued copy by `typed` as a prompt is popped. Pages draw #s79's card, its head saying "relayed from
<box> via <transport>" in place of "another session", with the task as a chip whose title names the
signed note (`shared/inbox.js` `relayHead` for both pages, the TUI's header `relay_head` after it),
and a reply only where it is not a note on that task. `--json` states it as another session's
message (#s901, Hong's option 1 on #s892, "Kind peer, like x-session messages"): kind `peer`, `from`
the sender, `text` the body, and `relay` the envelope's other attributes (`from_box`, `to`, `via`,
`id`, `task`, `note`, `reply`; left out when the envelope gave none of them), never the turn as typed.
Before #s901 it was the person's prompt as typed, kind `user`. An envelope typed without being
recorded as a paste (none of the 70 measured was) whose body holds a client tag such as
`<command-name>` folded to that tag's block before #s890, and is a `peer` line now too (#s894).
Being unsigned, an envelope a person pastes whole (to ask about one) reads as its sender's card too.
`TYPED_BY_A_TOOL` still names the tag, so none of it gives a file. Cases:
`agents::claude::relay::tests`,
`a_message_agent_monitor_relay_typed_is_its_senders_on_both_parse_paths`,
`the_envelope_folds_back_to_the_senders_message` (the monitor's own `envelope`, through the fold),
`a_relayed_message_is_a_peer_line_as_another_sessions_is`,
`a_relayed_message_is_its_senders_card_saying_it_was_relayed` (TUI) and
`*_shows_a_relayed_message_as_its_senders_card`.
