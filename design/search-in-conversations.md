# Search in all conversations, from the left pane

> **Status: PROPOSED, 2026-12-30** (#s1437). Nothing is built. The figures were measured with a
> throwaway tool on one Mac's real store, which printed counts, sizes and times and no words. The
> sessions in the pictures are made up.

## 1. What it is for

The search button in the left pane opens a box that finds agents, projects and sessions by NAME.
Several readers took it for a search in what was said, and reported it as one that misses things. They
want to type a few words they remember and get back to the conversation that holds them.

## 2. What the reader sees

The same box, with a second group. Names come first, as today, and Return still goes to the first of
them (to the first conversation when no name matches). Below, **In conversations** lists one row per
session: its name, who said it, the line with the words marked, and how long ago. The newest is first.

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
  the turn that was under way when the quoted line was written, and to the first match from there in a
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
That is what the cost ledger does today (`claude-monitor/src/cost.rs`), so its cursor, its slices of
32 MB and its tests are the pattern, and one read should feed both.

- On this Mac a day adds about 3 MB of words.
- The first pass is spread over slices, newest sessions first. Until it is done the group says how far
  it has got ("62 of 238 sessions read") and shows what it has.
- A session that leaves the window loses its copy. One that comes back has it made again; the largest
  here, 658 MB, takes about a second.
- A change to what counts as said moves a version of its own, and the copies are made again.

### Does the session's own search agree?

A row that opens a session where the same words find nothing would be worse than no row. Checked on the
16 sessions this Mac's monitor holds drawn, 14 of Claude Code and 2 of Qoder:

- Of 34,539 pieces taken from drawn prompts, commands, messages and replies, the copies lack none.
- Of 2,226 pieces taken from the copies, the session's own search misses 60. For 48 of them the cause is
  a phrase that crosses bold, code or a link: it reads "mast  stands" in "The **north mast** stands",
  with two spaces. That is a fault in today's search, filed as #s1438. **It comes first.** The other 12,
  half a percent, are of every kind and are not explained yet; the build has to.
- No Codex or Qwenwork session was among them. For the two largest Codex sessions the size of
  what the viewer draws and of the copy agree within 3 %.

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
  two hid something in the same number, 45, and came out differently in one, hidden in both.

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

`GET /api/find?q=<words>&agent=<id>&project=<id>&limit=40` answers
`{t: "find", days, sessions: [{id, ts, who, text, at, len, hits}], more, read, of}`:

- `days` is the window, the server's number, so the page says what was covered and never assumes it.
- `ts` is when the quoted line was written, and `who` is `user`, `agent`, `peer` or `command`.
- `text` is the piece around the match, with `at` and `len` marking the words in it; `hits` is how many
  lines of the session match.
- `more` says there are further sessions; `read` of `of` sessions have their copy.
- `agent` and `project` narrow before the limit counts.

**Without it:** the box finds names only.

The merged source, which today answers the list's own routes alone, asks each machine for this one too.

## 7. Left out on purpose

- **Looking further back.** The window is one number. The likely next step is a row at the end of the
  group, "Look further back", that asks for 90 days or for everything. On this Mac everything is the
  second table: 247 MB, 9 more seconds the first time, and 0.05 s a search. Not built until the owner
  has used the 14 days.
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
