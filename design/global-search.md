# The ⌘K search: a jump-to, sharing the in-session grammar

> **Status: DECIDED (owner, 2026-09-26; amended 2026-09-27), built in #294.** Task #138. §2 is the owner's decisions; §4
> works them out and is open to amendment. Related: `design/in-session-search.md` (#137).

## 1. What it is today

⌘K, the sidebar's Search button and its mini search all open one dialog (`#searchLayer`) with
tabs All / Agent / Project / Session / Transcript (`globalRows` / `renderGlobalSearch`, app.js).
It matches agent, project and session NAMES by substring, in tree order, capped at 80 rows; an
empty query lists everything. The Transcript tab searches only the session already open — plain
substring, no scopes, no stepping — and says so in a note ("Transcript search covers the current
session only"). So the one box that looks global is a name switcher plus a weaker copy of the top
bar's search.

## 2. The decisions

1. **⌘K is a jump-to** over agents, projects and sessions. Finding text inside the open session is
   the top bar's job.
2. **The Transcript tab is removed**, with its note.
3. ~~Cross-session content search is on hold.~~ **Built 2026-12-31** (#s1437, the owner on #s1439: "one
   box, names first, then conversations"). It is a second group in this box, not a mode of its own as
   was planned here, and its results land in a session with the same query already in the top bar:
   `design/search-in-conversations.md`.
4. ~~It shares the in-session grammar.~~ **Reversed 2026-09-28** (owner: "we should decouple mac-K
   from the shared grammar entirely"). Sharing meant ⌘K called the session box's parser to strip
   its filters, so a change to the session grammar (#302) changed what ⌘K found. ⌘K now reads its
   own query (`codex-ui/jump-query.js`): `agent:` and `project:`, and everything else is text
   matched against names.

## 3. Why a jump-to and a find are different tools

Every tool this resembles keeps them apart: VS Code's ⌘P (go to a file by name) and ⌘F (find in
this file); Slack's ⌘K (jump to a channel or person) and its Search (message content). A jump-to
answers "where do I go", ranks by what you are likely to want, and is done in one keystroke; a
find answers "where does this occur" and steps through occurrences. One box doing both, badly,
is what the Transcript tab was.

## 4. Working it out

- **No tabs** (owner, 2026-09-27: tabs on this box are "pointless"). The qualifiers below narrow
  the list, and each row names its kind.
- **Placeholder** says what it does: "Go to an agent, project or session…" (today's reads
  "Search agents、Projects、Session or transcripts…", with a Chinese comma and a promise it does
  not keep).
- **Grammar**: plain words match names, as today. Qualifiers narrow the list — `agent:codex`,
  `project:knack`. Nothing else is special: the session box's filters (`tool:`, `scope:`, `ub:`)
  are plain text here (decoupled 2026-09-28, §2.4).
- **Ranking: by recency** (owner, 2026-09-26). The most recently active sessions first, so the
  list opens on what the reader was just doing.
- **A project row opens its own most recent session** (owner): the project is the address, its
  newest session is where the reader lands. It does not filter the sidebar.
- **The sidebar's session filter does not narrow this list** (owner), but a row the sidebar is
  currently not showing is drawn in a **dimmed shade** and **says why** in the sidebar's own words
  (owner, 2026-09-27): `hidden` for a session the reader hid (or whose project they hid), and the
  filter bucket they have unticked (`idle`, `blocked`, `active recently`) — both when both apply.
  Choosing it **clears what hides it**: the bucket filter to All, and Include hidden on for a
  hidden one — otherwise the reader would be dropped into a session the list beside them does not
  show. That clearing is the reader's own act (they picked the row), so it is not a filter changing
  underneath them.
- **The sidebar's session filter is not a chip in this box** (owner, 2026-09-26, placed here
  2026-09-27): moving the active filter into the search box was declined because the filter "needs
  more direct exposure" — it stays the sidebar's own glyph and drop-down (and, collapsed, the rail's
  flyout, #300). This was once filed under the in-session search by mistake; there, chips are
  wanted (`in-session-search.md` §8).
- **The two entry points stay two** (measured 2026-09-26): `searchBtn` belongs to the expanded
  sidebar and `sidebarMiniSearch` to the collapsed 64px rail (`.app.sidebar-off`), so they are one
  control in two sidebar states, not a duplicate.
- **It opens as it was left** (owner, 2026-12-31, #s1483): the words, selected, with what they found and
  the place in it. It used to open empty, so a reader who came back from a result typed again.
- **Empty, it lists the past searches over the names** (owner, 2027-01-01, #s1493: "remember the query
  history, so common queries don't have to be typed twice"), each to be made again or forgotten. They are
  this browser's own. Enter in an empty box still goes to the first name.
- **No-match wording names the scope**: when the reader has typed a query and no agent, project or
  session matches, the empty state reads `No agent, project or session name matches.` rather than
  `No matches` (which stays when the input is empty, e.g. on a fresh install with no sessions).
- **Before the list has come the dialog says so** (#s1424): until a list is read the empty state
  reads `Reading the session list…`, typed or not, and `Session scan failed — retrying` (the list's
  own toast) when the last reading failed. Over several machines a list has come once one of them
  has answered; once the wait for every one of them has run out with no answer it reads
  `No machine has answered yet`. The open dialog is drawn again as the list changes: a row chosen
  with the arrows stays chosen, else the choice is the first row, and a row that holds the focus
  keeps it.

## 5. Implementation (filed as a task)

Remove the tabs, reword the placeholder, parse qualifiers through the shared grammar module, rank
by recency, land a project row on its newest session, and dim the rows the sidebar is not showing
with the reason — choosing one clears what hides it. A scenario on the app shell (the classic rail
has no such dialog): no tabs, a name query jumps, `project:` narrows, a filtered-out session reads
as dimmed with `idle` and a hidden one with `hidden`, and picking each leaves the sidebar showing it.
