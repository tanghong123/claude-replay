# Search in all conversations

What was said in every recent session, searched at once: the copies it reads, what counts as said, who may see what, and the route. `design/search-in-conversations.md` has the reasons and the measurements (#s1437). Keep this note current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`).

**What it reads is a copy of the words, never the transcripts** (`claude-monitor/src/words.rs`). A
transcript is almost all tool output, so what was said is under a hundredth of it. Each session has
one text file under `<cache_root>/words/`, a line for each message: who said it, when, and the words,
its own line breaks kept as `\x0b`. A search reads them from end to end, the session last used first,
and stops when it has enough. There is no index; the design says at what size one would pay.

**What counts as said is one function, `said` (`claude-replay-html/src/html_export/said.rs`)**: the
person's prompts (those sent while the agent worked too) and commands, other sessions' messages, and
the agent's replies. Thinking, tool calls and their output, a command's output, skill texts, notes and
summaries are not.
- A row opens its session with the same words in that session's own search, so the two must read a
  message alike. `said` therefore renders the message with the page's own Markdown walk
  (`md_html_inner`) and strips it by the search's own rule (`strip_str`). Only a code card's head, its
  language and its button, is left out. `a_messages_words_are_the_ones_the_sessions_own_search_reads`
  holds the two together, line for line.
- A change to what it gives moves `SAID_VERSION`. The copies are made again then, and after a move of
  `FOLD_VERSION`.

**A copy follows its transcript.** The head beside it (`<sid>.json`) holds how far it reaches, a CRC
of the bytes just before that point, and what the adapter's reader had learned. A transcript that grew
is read on from there; one replaced or cut is read whole into a new file, which then takes the name.
An agent that rewrites its transcript (`rewrites_transcript`) is read whole each time, and one caught
half written keeps the words it had. Compressed rollouts go by their decoded offsets.
- The cost ledger reads the same files with a cursor of its own. The two are not one read: the ledger
  prices every session as the monitor starts, sub-agents' too, and skips every line that carries no
  usage, while the words are of two weeks' sessions and only once somebody searches.

**Nothing runs until somebody opens the search.** A find looks at each transcript's length and time,
and one thread reads those that moved, the session last used first. The find waits at most `WAIT` for
it, then answers with what there is and says how many sessions are read. No transcript or copy is read
under the index's lock. A session that can't be read counts as read, so nobody waits for it, and is said
to be `missed`, so an answer without it doesn't pass for "never said". It is tried again only once a
whole answer has said so: tried at every ask, it could keep a page asking for ever. A copy found gone, as
after the cache folder was cleared, counts as unread, so the page asks again and gets it.
- What is dropped needs no search: each scan of the list removes the copies of sessions it no longer
  holds, and of those out of the window (`Words::keep`).

**The window is `WINDOW_DAYS`, 14** (the owner, 2026-12-30: "by default limit search within a near term
time window"), by the list's own activity (`Row::activity`), which comes from the transcript's lines
and not from the file's time. The page takes the number from the answer.

**It looks in the sessions the list draws** (`State::conversations`). A headless worker whose starter
is known has no row (#s53) and is left out. A hidden session is found, and the page dims it. A session
resumed in a new file, or forked, holds its origin's own lines: a message two sessions both hold is one
answer, the session last used.

**This search quotes, so masking comes before counting.** For a reader the mask policy covers
(`Request::masked`), each message that matches is masked whole, matched again, and only then counted
or quoted. The page finds a secret up to a tag, and the words have none (`key` right before a secret in
code), so a message whose words alone would show more keeps a covered text beside them (`Said::covered`).
Otherwise a reader could type a secret a letter at a time and watch the rows
(`a_masked_reader_finds_no_part_of_a_secret`). The folder is the user's alone (0700, files 0600), and
an index that may write nothing (`Index::without_writes`) answers 404.

**The route is `GET /api/find`** (`docs/backend-contract.md`). It has the gate every read has, and
names only sessions `/api/sessions` lists. The page's part, the second group in the jump-to box, is
the next step of #s1437.
