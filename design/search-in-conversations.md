# Search in all conversations, from the left pane

> **Status: ACCEPTED, 2026-12-31** (#s1437; the owner on #s1439: "Build A: one box, names first, then
> conversations"). #s1438 is on main, and step 2 of §8 is built: `docs/notes/search-in-conversations.md`
> says how it works now. The figures were measured with a throwaway tool on one Mac's real store, which
> printed counts, sizes and times and no words. The sessions in the pictures are made up.

## 1. What it is for

The search button in the left pane opens a box that finds agents, projects and sessions by NAME.
Several readers took it for a search in what was said, and reported it as one that misses things. They
want to type a few words they remember and get back to the conversation that holds them.

## 2. What the reader sees

The same box, with a second group. Names come first, as today, and Return still goes to the first of
them (to the first conversation when no name matches). Below, **In conversations** lists one row per
session: its name, who said it, the line with the words marked, and how long ago that was said. The line said
last is first.

![The box with both groups](search-in-conversations/one-box.png)

- **It covers the sessions active in the last 14 days** (the owner, 2026-12-30: "by default limit search
  within a near term time window"). The group's head says so, and so does an empty answer, so that
  nobody reads one as "never said". A session counts by its last activity as the list shows it, which
  comes from the transcript's own lines, never by the file's time, which a copy or a sync changes. All
  of such a session is searched, its older lines too.

  ![An empty answer](search-in-conversations/nothing.png)

- It asks once typing has paused for a quarter of a second, from two characters on (two Chinese
  characters are often a whole word). Case does not matter. The words are looked for as typed, as one
  phrase, which is how the search inside a session works.
- A click or Return on a row opens the session with the same words in its own search. The page goes to
  the turn that was under way when the quoted line was written, and to the last match in it in a
  record of the same kind, a prompt or a reply. The search itself stays unfiltered, so it also counts
  the words in thinking and tool output. A leading `:` goes in front of words that would read as a
  filter there (`ua:`).
- While both groups have rows, names are cut at six, with "46 more names" under them. Otherwise a
  common word fills the box with names and the second group is never seen.
- `agent:` and `project:` narrow both groups. The rows of hidden sessions are dimmed and say why, as
  the names are now.
- It shows 40 sessions at most, and says so when there are more.

### The choice for the owner

`design/global-search.md` §2.3 (the owner, 2026-09-26) says that when this comes, it is "a mode of its
own whose results land in a session with the same query already in the top bar". The landing is kept
here. The mode is the open question:

| | what the reader does | for | against |
|---|---|---|---|
| **A. One box, two groups** (recommended) | types, and sees both | answers the report as it was made: nobody has to know there are two searches | the box does two jobs, which the earlier design argued against; names first and Return unchanged keep the jump what it is |
| **B. A mode of its own** | presses "In conversations" (or Tab) in the box, then types | keeps the two tools apart, with all the room for lines | a reader who doesn't press it still finds only names, and still thinks it is broken |
| **C. Both** | sees the first five in the box; "All 23 in conversations" opens the mode | the reach of A and the room of B | more to build and to keep right, on a phone too |

B looks like this:

![A mode of its own](search-in-conversations/own-mode.png)

## 3. How it finds them

**A words-only copy of each session, read from end to end for every search. No index.**

A transcript is almost all tool output. On the Mac measured, what people and agents said in Claude
Code's sessions is 0.3 % of the file. So the monitor keeps, for each session, a small text file with
what was said: the person's prompts (those sent while the agent worked too), commands, messages from
other sessions, and the agent's replies, each with its time. A search reads those files, newest session
first, and stops when it has enough.

### What it would cost, with the 14 days

An 18-core Mac with 64 GB, one thread throughout. The window leaves 238 of its 373 main sessions, 10.3
of 14.1 GB. (On a second, larger Mac it leaves 8.3 of 26.6 GB.)

| | |
|---|---|
| the copies on disk | 33 MB |
| to make them the first time | 14 s of one core |
| a pass that finds nothing new | nothing is read; looking at every file's length and time took 0.35 s, and the list does that already |
| a search that reads every copy | 0.007 s |
| the same with none of them in memory (the state after a restart) | 0.03 s |
| searches for one to three real words | 1 to 8 ms in the middle, 19 ms the slowest of 180 |

### The other ways, on the whole store

To tell the ways apart, all 24.8 GB (4,502 transcripts, 373 of them main sessions with 14.1 GB) were
read, with no window. The search is over the main sessions.

| | words-only copies | FTS5, by words | FTS5, by three letters | the transcripts themselves |
|---|---|---|---|---|
| on disk | **247 MB** | 118 MB | 692 MB | nothing |
| to make it the first time | **23 s** | the same 23 s, and 6 s | the same 23 s, and 39 s | nothing |
| a search that reads everything | **0.05 s** | | | 3.2 s |
| searches for one to three real words, in the middle | **2 to 47 ms** | 2 to 8 ms | 7 to 8 ms | |
| the slowest of 180 | **98 ms** | 41 ms | 127 ms | |
| memory for one search | **40 MB** | | | 930 MB |
| two Chinese characters, common: sessions found | **25** | 2 | none | |
| the inside of a word: sessions found | **229** | none | 229 | |

- **FTS5 by words** misses Chinese, which it doesn't cut into words, and any part of a word. Its answers
  differed from a plain search in 95 of 180 tries.
- **FTS5 by three letters** can't answer two characters, takes nearly three times the room, and is not
  faster in a way a reader could feel. Its smaller form (`detail=none`, 171 MB) refuses a phrase.
- **The transcripts themselves** cost 3.2 s of one core for each search with the files mostly in memory,
  more without, and they find too much: over eight phrases they named 1,141 sessions where what was
  said names 739. The rest are words in tool output.
- The full search over the copies took the same 0.05 s at a load of 12 and of 24.
- An index wins only when the copies are far larger. At ten times this whole store a search that reads
  everything would take about half a second; the copies could feed an index then, with no change to
  the page or the route.

Of the 247 MB, 198 are 53 Codex sessions, most of them made by the Codex desktop app. In the largest,
95 % of the text of the replies opens with a bracket or a tag, as a tool call written out does. The page
draws them as replies too, so they count as said. None was active in the last 14 days. Claude Code's
own copies are 49 MB.

### Keeping it current

The monitor already looks at each transcript's length and time when it draws the list. A file that grew
is read from where the last look stopped, and its new words are added to the end of its copy. A file
that was replaced or cut is read again from the start, as is one of an agent that rewrites its file.
That is what the cost ledger does today (`claude-monitor/src/cost.rs`), so its cursor and its tests are
the pattern. The two stay two reads. The ledger prices every session as the monitor starts, sub-agents'
too, and skips each line that carries no usage. The words are of two weeks' sessions, and nobody pays
for them before the search is first opened.

- As built, over 235 sessions: 35 MB of copies, the first pass 16 to 34 s of one core in ten
  runs, as the Mac's other work went (one build took 16 s, then 26 s), and a search 5 to 14 ms,
  with 41 ms the middle for a masked reader and a word that is everywhere. The pass adds under 15 MB to
  the memory the list's own scan already takes.
- On this Mac a day adds about 3 MB of words.
- The first pass takes one session at a time, newest first. Until it is done the group says how far
  it has got ("62 of 238 sessions read") and shows what it has.
- A session that leaves the window loses its copy. One that comes back has it made again; the largest
  here, 658 MB, takes about a second.
- A change to what counts as said moves a version of its own, and the copies are made again.

### Does the session's own search agree?

A row that opens a session where the same words find nothing would be worse than no row. Checked on the
sessions this Mac's monitor holds drawn, of Claude Code and Qoder, once step 2 was built:

- Of 34,435 pieces taken from drawn prompts, messages and replies, the copies lack none.
- Of 2,220 pieces taken from the copies, the session's own search misses 5. All 5 are of notices that
  agent-accounts typed and signed: the check held no key to tell them by, so it took them for prompts.
  The monitor has the key, knows them for notices and keeps none.
- The trial's rule, which read the messages' raw text, had left 60 of 2,226. For 48 the fault was in the
  session's own search, which lost a phrase that crosses bold, code or a link; #s1438 mended it. The
  other 12 went once the copies were made by the page's own Markdown walk.
- One gap was found on the way: terminal art pasted into a prompt is in the copies, and the session's own
  search didn't read it. Step 3 mended that search.
- That monitor held no Codex, Qwenwork or Antigravity session drawn, so 18 more sessions (6 of Codex, 6
  of Qoder, 5 of Qwenwork, 1 of Antigravity) were checked against the pages the viewer writes. Of 2,922
  pieces of the copies the pages lack none, and of 89,098 drawn pieces the copies lack none.

## 4. Who may see what

- **The copies** lie in the monitor's cache folder, in a folder only the user can open (0700, files
  0600), beside the costs. They hold nothing the transcripts don't, and are removed when the
  transcript goes. Deleting the cache folder is safe: they are made again.
- **The route** has the gate that reading a session has (`/pull`). Whoever passes it can already read
  every session it searches, whole. It searches only the sessions the list gives that reader.
- **Secrets.** The search inside a session quotes nothing back. This one does. Where the mask policy
  covers a reader, each line that matches is masked, then matched again, and only then quoted or
  counted, so nobody can feel for a masked secret by typing pieces of it. For a word that sits near
  secrets, with 2,164 matching lines, that took 0.16 s in all. Masking every copy first would take
  1.9 s a search. The copy is masked as text, where the page is masked as JSON: over 415,121 lines the
  two hid something in the same number, 45, and came out differently in one, hidden in both. None of those
  held a secret that a tag sets apart from the word beside it, as a key in code right after a word. The
  page covers that one and the bare words would not, so such a message keeps a covered text beside its
  words.

## 5. On a phone, over several machines, on an older machine

- **Phone:** the same box and rows; the line takes two lines at most. About 10 KB for a full answer.

  <img src="search-in-conversations/phone.png" width="293" alt="The box on a phone">

- **Several machines:** each searches its own, and the page puts the rows together by time, each naming
  its machine. A slow machine holds nobody up: its rows join when they come.
- **An older machine** has no such route and answers 404. The group then says which machine was not
  searched and why. With one machine, and that one older, the box is as it is today.

  ![A machine that can't search yet](search-in-conversations/machines.png)

- **Other agents:** all are searched, through the same reader the list uses. An agent that rewrites its
  transcript has its copy made anew each time.

## 6. What changes for others

One new optional route in `docs/backend-contract.md`; nothing that is there changes, so the contract's
version stays.

`GET /api/find?q=<words>&agent=<id>&project=<text>&limit=40` answers
`{t: "find", days, sessions: [{id, ts, who, text, at, len, hits}], more, read, of, missed}`:

- `days` is the window, the server's number, so the page says what was covered and never assumes it.
- `ts` is when the quoted message was written, and `who` is `user`, `agent`, `peer` or `command`.
- `text` is the piece around the match, with `at` and `len` marking the words in it; `hits` is how many
  messages of the session match.
- `more` says there are further sessions; `read` of `of` sessions have their copy, and `missed` of them
  could not be read.
- `agent` and `project` narrow before the limit counts, and may each come more than once. The page
  knows which agents a typed `agent:` names; what was typed after `project:` goes as it is.
- Without words it finds nothing and has the server read what is new: what the page asks as the box
  opens.

**Without it:** the box finds names only.

The merged source, which today answers the list's own routes alone, asks each machine for this one too.

## 7. Left out on purpose

- **Looking further back.** The window is one number. The likely next step is a row at the end of the
  group, "Look further back", that asks for 90 days or for everything. On this Mac everything is the
  second table: 247 MB, 9 more seconds the first time, and 0.05 s a search. Not built until the owner
  has used the 14 days.
- **A command's output.** `/context` and its like print reports nobody said. The search inside a session
  covers them.
- **Helpers' transcripts.** Their words are 36 MB more on the whole store, a seventh. But a helper's
  words are not on its parent's page, so a row for one would open on nothing. Later, once a row can
  open the helper itself.
- **Thinking and tool output.** With thinking, Claude Code's copies would be four times as large; with
  tool calls and their output, nearly thirty times. The search inside a session covers both.
- **Words apart from each other, spelling mistakes, "sounds like".** A phrase as typed is what the
  search inside a session does; a row must land.

## 8. The build, in order

1. #s1438, the phrase that crosses bold, code or a link, in the search inside a session.
2. The copies and the route in the monitor, with tests on made-up stores: growth, replacement, removal,
   a session that leaves the window and comes back, a half-written last line, masking, a search while
   the first pass runs. The 12 pieces above are explained here.
3. The group in the box, its landing, its keys, the phone and the notes, with browser cases.
4. The merged source.
