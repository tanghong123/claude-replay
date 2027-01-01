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
(`a_masked_reader_finds_no_part_of_a_secret`). A short message that holds a secret twice, once where no
shape reads it, is covered in both places, as its record is (`mask_message`,
`a_masked_reader_finds_no_bare_copy_of_a_covered_secret`, #s1448), in the covered text too (#s1454).
A longer message's bare copy stays, as in its record. The folder is the user's alone (0700, files 0600), and
an index that may write nothing (`Index::without_writes`) answers 404.

**The route is `GET /api/find`** (`docs/backend-contract.md`). It has the gate every read has, and
names only sessions `/api/sessions` lists.

## The page's part

**The box asks; the group under the names shows** (`codex-ui/conversations.js`, `ConversationSearch`,
which knows no page; `app-mount.js` draws). It asks once without words as the box opens, which has the
server read what is new and tells the page whether that server searches at all: until it has answered,
and after a 404, the box is the name finder it was. Then it asks 250 ms after the last key, from two
characters, and again a second later while `read` is under `of`. A closed box asks nothing.
- **It opens as it was left** (#s1483, agent-monitor-app#s487: "the previous search results are lost, and I
  need to type again"): the words, their rows and the place in them, however it was closed.
  - `leave` gives what `open` takes back. The rows stand at once and the same words are asked again behind
    them; half an answer replaces no whole one, or rows would go and come back.
  - The words are selected, so the next key begins new ones. Opened by a finger the field takes no focus, so
    no keyboard covers the rows.
  - A place is the rows in sight, each by its key and how far under the list's top it stood, not a scroll
    offset: what is asked again may bring a row above them. It is where most of them are now, since any one
    may go to the top as its session says something. It holds over every write, until the reader moves the
    results, by whatever means, or types.
  - They last as long as the page, and over its loading again: iOS lets go of an app's page in the
    background. For that the words and the place, never what was found, are in `sessionStorage` (`am-jump`),
    which ends with the tab or the app. An emptied field is forgotten there.
- **An empty box lists the past searches** (#s1493, agent-monitor-app#s491: "remember the query history, so
  common queries don't have to be typed twice"), the newest first, over the names: five, or two in a window
  under 720px tall with no touch screen, and a row that brings the rest. One pressed is made again at once;
  on a phone the keyboard goes down for its rows.
  - Words are kept once the reader is done with them: the box closed or gone out of sight, its field emptied
    (at once, or a letter at a time: the words it began with) or typed over whole. Kept at a key, each
    beginning of them would be a search. Letters an input method still holds are none. They must have found
    something, be two characters or more, and one typed again in another case is the same one.
  - Thirty are kept, in this browser's `localStorage` (`am-prod-searches`), so each device and each address has
    its own. No server is told: other readers of the same monitor would be shown them. What was found is not
    kept. Each has an ✕ that forgets it, and the group's Clear forgets them all.
  - The choice stays on the first name, so ⌘K and Enter still go where they went, and nowhere until a name has come;
    an arrow up reaches the searches (`tests/jump_past.rs`).
- With fewer than two characters in it, a box whose server searches says over the names that it searches
  conversations too, and how far back (`scopeLine`, #s1476): a reader of the empty box had taken it for a finder
  of names. It stands over them because the names may be eighty rows. Until the session list has come it isn't
  drawn: over "No machine has answered yet" it read as a promise nobody keeps.
- With words typed, a box without the group says why: nobody has answered yet, or only names are searched here.
  The Mac app's relay once refused `/api/find` with a 404, and the box fell back to names without a word
  (agent-monitor-app#s482). The app's own test now holds its relay to the route table in `conform.mjs`.
- The last answer's rows stay as they are while the next one is out, though they answer other words. So
  Return opens none of them unless an arrow chose it: it asks at once instead (`ConversationSearch.now`),
  and nobody is taken to a row they have not seen. A click on one opens it, with the words it was found by.
- While an input method holds words (`compose`, #s1449) nothing is asked, not even the next ask of
  sessions still being read, and the group says "Waiting for your words…" over the rows it keeps, which
  Return treats as it does those of any other words. Committing or dropping them asks again. A real
  composition is Chrome's `Input.imeSetComposition`: `while_words_are_composed_the_group_waits_for_them`.
- With nothing found one line says how the search stands and what it covered (`nothingLine`), "there"
  when `agent:` or `project:` narrowed it: a session outside may well say the words.
- A session found that the list holds no row for (just begun, or of a machine whose list failed) is not
  drawn but counted, in that line or at the head's right: the box never says nobody said it (#s1450).
- `agent:` is asked by the ids the list knows, so words typed before the list has come are asked again
  when it does.
- The rows go by when each line was said, the last first. The server's order, the session last used
  first, only decides which forty come.
- Names come first and are cut at six only while conversations stand under them (`NAMES_CUT`). A row
  is addressed by its place in the drawing, and kept across a redraw by its key, as the names are.
- A line quoted is a transcript's own text. It is cut at the mark first and each piece escaped after,
  never the other way round.

**A row lands on the line it quotes** (`landSaid` in `session-view.js`, by the view's `find(words, {ts,
who})`). The same words go into the session's own search, behind a `:` where they would read as one of its
filters (`plainQuery`). The page then goes to the last match in a record of the same kind in the turn that
was under way at `ts`, since the line quoted is the newest that holds the words; failing that to the
nearest match of that kind, then the nearest of any, then the turn itself.
- Only a record that opens a turn has a time, so the turn is what `ts` finds. A copy's times are whole
  seconds and a turn's may hold a fraction, so a turn's is rounded down before the two are compared.
- Where the session's own search gave up (five asks) the earlier turns were not searched, and for a line
  written in one of them the page goes to that turn, not to a later match among those it holds (#s1450).
- A long session opens with its end. The landing waits for the turn index, the turn's records and the
  server's search of what is not here yet, and goes when it has what it needs. A reader who scrolls,
  steps, types or opens another session first is not moved.
- The field takes no focus, so a phone's keyboard stays down.

The cases are `claude-replay-browser-tests/tests/conversations.rs` and
`claude-monitor/tests/codex_conversations.test.mjs`.

## Over several machines

**Each machine searches its own, and the merged source puts the lines together** (`merged-source.js`,
`find`; `codex_conversations.test.mjs`, and `cmdk_over_two_machines_finds_what_was_said_on_both` over two
monitors). It keeps the last search, with each machine's answer or its ask still out:
- **A slow machine holds nobody up.** Once one machine has answered, the others get 600 ms (a monitor
  itself takes up to 350 ms while it reads sessions). The page asks the same again a second later while
  one is at it, gets what has come, and the machines that are done are not asked again.
- **The box names a machine the rows don't speak for** (`machinesLine`), or its silence would read as
  "never said": still searching, too old to search (a 404: not asked again until the box next opens, as
  it may have been upgraded), or no answer (tried again every 3 s while the box is open).
- Where no machine can search it answers 404 and the box finds names alone; where none has answered, 504,
  and the group says "no answer, trying again".
- The page gives an ask up as the reader types on or closes the box, and with it every machine's.
