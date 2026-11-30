# In-session search: one query, one facet tree

> **Status: DECIDED (owner, 2026-09-26); §1–7 BUILT (v1.314.0–v1.316.0); §8 DECIDED 2026-09-27,
> BUILT (#302, v1.320.0), then replaced by §9, BUILT (#367, v1.342.0).** Nothing is left. Task #137. §2 is
> the owner's decisions; the rest — the `tool:` token, the count wording, "a tool implies its
> class", the sort order — worked them out and was open to amendment until the implementation
> started. The implementation was filed as its own tasks (see §7). Related: `design/global-search.md`
> (#138), the ⌘K box, which shared this grammar until the owner decoupled it on 2026-09-28.

## 1. The problem

The top bar's search grew three axes, and nothing said how they combine:

- a **text query**, narrowed by **scopes** typed as a `uatobrew:` prefix (`shared/search.js`,
  the TUI's `/` grammar) or ticked in the popover;
- **tool types** (#110), which began as "cycle through the calls of one type" and became a
  search by kind (#133): they mark and step, and hide nothing on the app shell.

The code answered the combinations by accident. `activeMatches()` (app.js) returns the text
matches when there is a query and the tool filter's matches otherwise, so **typing a query
silently replaces the tool filter**. Scopes narrow the text but never the tool filter, and a
scope with no text does nothing. In the popover that reads as one set of filters with two
opposite rules: the top half needs text, the bottom half is ignored once there is text. The
count changes words between the two ("N hits in ub", "N matches") and never says which one won.

## 2. The decisions

1. **Everything narrows.** A record matches when it satisfies the text AND the scopes AND the
   tool types. Several tool types are ORed with each other (a facet's values OR; facets AND —
   the model every log viewer uses). A query plus "Bash" means Bash calls whose text matches.
2. **Scopes and tool types are one facet tree.**
   `Messages → User, Agent, Thinking` and `Tools → Bash, Read, Edit, …, MCP → server → tool`.
   Choosing "Tools" is today's `o:`; choosing "Bash" is a refinement inside it. The MCP grouping
   (#120, row 3.16 of `rendering-parity-audit.md`) is this tree's MCP branch.
3. **One grammar, typed or clicked.** The box stays the truth (#101): every facet has a typed
   form, the popover writes it into the box, and typing it ticks the popover. The ⌘K box
   (`global-search.md`) parses the same grammar.
4. **Cross-session content search is on hold** (see `global-search.md`).

## 3. The grammar

> Superseded by §9 (#367, 2026-10-02): `tool:` and the letters b, r and e are gone; tools are `o(…)` in the prefix.

Backward compatible with every query that parses today:

| form | meaning | notes |
|---|---|---|
| `word…` | text, case-insensitive, ≥ 2 characters (`MIN_NEEDLE`) | unchanged |
| `uatobre:` prefix | message/tool classes, as today | unchanged; the TUI keeps it |
| `w` in the prefix | whole words | unchanged in the grammar; see §5 for the control |
| `tool:Name` | calls of one tool, exact name | new; repeatable, values OR |
| `tool:mcp__server__*` | every tool of an MCP server; `tool:mcp__*` every MCP call | new; the prefix form, as the classic page's `[data-tool^=]` |
| leading `:` | escape a scope-shaped literal | unchanged |

`tool:` tokens may sit anywhere in the box; the prefix run stays first. The value is the name a
record's `tool` field carries — the server's display name (an Edit reads `Update`), the same on
both pages. A box holding only `tool:` tokens (no text) is a valid query: it matches every call
of those tools — today's tool filter, typed.

**Amended while implementing (2026-09-26):** a box holding only a scope prefix is NOT a facet
query. `auto:` alone searches the literal text `auto:`, as it always has — the TUI shares this
parser and the rule is load-bearing — so "scopes alone" is out. And text shorter than two
characters beside a `tool:` token runs nothing until the text is empty or long enough, rather
than being silently dropped.

## 4. What each combination means

| text | classes | tools | matches | count reads |
|---|---|---|---|---|
| — | — | — | nothing (no query) | empty |
| ✓ | — | — | records whose text matches | `N matches` |
| ✓ | ✓ | — | …inside the chosen classes | `N matches in ub` |
| — | ✓ | — | every record of the chosen classes | `N in ub` |
| — | — | ✓ | calls of the chosen tools | `N Bash` / `N in 3 tools` |
| ✓ | — | ✓ | calls of the chosen tools whose text matches | `N matches in Bash` |
| ✓ | ✓ | ✓ | the chosen tools' calls, within the classes, whose text matches | as above |

A tool implies its class: choosing Bash with `u:` ticked is an empty intersection, so ticking a
tool ticks Tools, and unticking Tools unticks its tools. ↑/↓ always step the rows of the combined
query, in document order, and the count is always that query's count, in one vocabulary
("matches"; "hits" goes). One count, one step list, no mode that another silently displaces.

**What a match SHOWS is still each page's own** (a deliberate divergence, #133): the app shell
marks and lands and hides nothing; the classic page's tool filter keeps its cut. The shared
modules own what MATCHES (`shared/search.js` for text and classes, `shared/filter.js` for tools
and the chain walk); the pages own the presentation.

## 5. The controls (app shell)

**Amended while implementing (2026-09-26).** §2's sketch names two sections, Messages and Tools,
and the seven scope classes do not fit in it: `b:` (bash output), `r:` (reads) and `e:` (edits) are
TEXT classes, not tools — `b:` counts what a Bash call printed, which is not the same question as
"this is a Bash call". Dropping them to make the sketch literal would remove a capability nobody
asked to lose. So the popover keeps its two existing sections — **Scope** (the seven classes, with
All) and **Tool types** (with None) — and the tree is the Tool types section: each tool with its
count, then MCP → server → tool. Whether the two sections should become one tree, with the classes
as a level above the tools, is left for the owner; nothing here forecloses it.

- **The popover is the tree**, each row with its count for the current text: Messages and its
  three classes, Tools and its tools, MCP and its servers and tools. Tools sort by count,
  most-used first, ties alphabetical; built-ins before the MCP branch. An MCP row reads
  `server/tool` (the single-tool server rule the classic page already has), the full name as its
  tooltip.
- **Whole words leaves the tree** and becomes a toggle beside the box (it is a match option, not
  a part of the transcript). The `w` letter keeps working in the typed prefix.
- **The filter button's badge counts every active facet**, classes included — today a scope
  narrows the results while the button reads as inactive.
- **The letter hints** in the scope rows stay (they teach the typed form) but read as the typed
  token, e.g. `u:`, not as keyboard shortcuts.
- **The popover closes on a press outside the search cluster** (#s546, 2026-11-17), as Aa's menu
  does; the query, its count and its marks stay. Before, only the funnel and Escape closed it off
  the phone, so a click into the transcript left it open over what it filters. A wheel is not a
  press, so a reader with a mouse can still scroll the filtered transcript with the menu open; a
  drag on a scrollbar and a finger's scroll each start with one, so they close it, as they close
  Aa's. On a phone with the box open a tap outside closes the top layer only, the filter first and
  the box on the next tap (#s49).
- The dead demo markup (`findTranscriptBtn`, `findTranscriptPanel`, `filterTranscriptPanel`)
  goes. `reference-shell.html` is generated: remove it in `design/agent-monitor-codex-demo.html`
  and re-run `scripts/extract-agent-monitor-demo.mjs`.

**Held** (owner, 2026-09-26): the "only matches" toggle is on hold.

**Corrected 2026-09-27.** This section used to record "active facets as chips inside the box are NOT
wanted". The owner has since said that decision was about the LEFT BAR — the sidebar's session
filter and the ⌘K box (`global-search.md`) — not this box: "chips are good for the latter". §8
builds the in-session chips; the popover stays as well.

## 6. The classic page

It is the reference page and parses the same grammar. The combination rule (§4) applies to it
too, through the shared modules; its tool filter remains a cut rather than a mark, and its menu
keeps its own markup. Where the two pages still differ after this, the difference is in what a
match shows, never in what matches.

## 7. Implementation (filed as tasks)

1. **The shared query model** — `tool:` in `splitQuery`, facets ANDed with text, one count and
   one step list, on both pages; the TUI's `/` keeps parsing everything it parses today.
2. **The app shell's facet tree** — the popover of §5, including the MCP branch (#120 folds into
   this), whole words beside the box, the badge, the dead markup.

Each with a scenario on both pages (`claude-replay-browser-tests/tests/scenarios.rs`), confirmed
red on the old code, and unit cases for the parser and the combination table in the node contract.

## 8. Filters as tokens: one shape for tools and scopes (owner, 2026-09-27)

> Superseded by §9 (#367, 2026-10-02): `scope:` and `tool:` tokens stop working; the prefix is read at the start of the box only.

### 8.1 Why

§3 left the two filters with two different treatments, and the owner named that as the problem:
"both tools and scopes are filters but somehow their treatment is very different". The scope is a
POSITIONAL, SILENT prefix — a run of `uatobrew` letters that counts only at the very start and
parses without a word, so ordinary text beginning `route:`, `about:`, `bar:` or `tab:` is quietly
read as a scope (measured on the shared parser: `route: add` searches "add" in five classes). The
tool filter is a `key:value` token allowed anywhere. `tool:Read ub:x` searches the literal `ub:x`,
because the prefix is not at the start.

### 8.2 The model

Both filters become the same thing: a **named token**, anywhere in the box, completed from a list
and then frozen.

- **Keys.** `tool:` and `scope:` — `tool:` is the canonical form, the one the popover writes and a
  chip shows; `tools:` is accepted for convenience (owner, 2026-09-28). A key is recognised only at the start
  of the box or after a space, so `about:blank` is text — `about` is not a key.
- **Completion.** Typing a key opens a drop-down under the box listing what can follow it, with
  counts for the current text:
  - `tools:` — every tool in the session, each with a **letter**. Letters are case-sensitive (52
    slots) and assigned per session: a tool gets its initial when free (Bash `B`, AskUserQuestion
    `A`, advisor `a`), the most-used tools claiming first. MCP tools take one letter per SERVER —
    the family tree the popover already draws — and digits follow the letters. Typing letters
    ticks rows: `tools:BaA` is Bash, advisor and AskUserQuestion. The drop-down shows the
    assignment, so nothing is memorised.
  - `scope:` — the seven classes and `w`, with today's letters (`u a t o b r e`, `w` whole words):
    `scope:ub`.
- **Commit.** A SPACE closes the drop-down and freezes the token into a **chip**: deletable, not
  editable (Backspace at its edge removes it whole). Letters differing between sessions is fine
  (owner, 2026-09-27); a chip still stores tool NAMES, not letters, which costs nothing and lets it
  survive a session switch and a pasted query mean the same.
- **Where chips sit.** At the left of the box, whatever position the token was typed in: every
  filter ANDs with the text and with the others, so position carries no meaning, and chips beside a
  plain input are sturdier than chips inline in editable text.
- **Escape (owner).** A leading colon escapes ONE token, up to the next space: `:tools:` searches
  the literal text `tools:`, and the rest of the box parses normally. This replaces §3's rule, where
  `:` escaped the whole query.
- **Compatibility.** The bare `ub:` prefix is still accepted (the TUI's `/` shares the parser, and
  hands know it); in the app shell a space turns it into the chip `scope:ub`, so it is never silent.
  `tool:Name` keeps working and becomes a chip the same way.

### 8.3 Defaults taken, open to amendment

The owner answered the escape rule (per token, a space ends it), accepted per-session letters, and
confirmed the reach (2026-09-27: "just do it in app shell, and accept your recommendation for TUI",
"classic just do typed grammar"). The popover mirror is the one default not yet confirmed:

- **The popover stays**, mirrored both ways: ticking a row adds or removes its chip, and a chip
  ticks its row. (Chips here are the owner's own proposal; the earlier "no chips" decision was
  about the left bar, see §5's correction.)
- **Reach (DECIDED, owner).** The app shell gets the drop-downs and chips. The classic page (the reference) and the
  TUI's `/` get the typed grammar only — `tools:Bash,Read` by NAME (letters need the drop-down that
  shows them) and `scope:ub` — and keep the bare `ub:` prefix.

### 8.4 Implementation (to be filed)

1. **The shared grammar** (`shared/search.js`, used by both pages and mirrored by the TUI):
   `tools:`/`tool:` and `scope:` tokens anywhere, names comma-separated, the per-token `:` escape,
   the bare prefix still accepted; the TUI parser follows. Node contract cases for every row of
   §8.2 and the §8.1 collisions.
2. **The app shell's token field**: the key-triggered drop-downs, the per-session letter
   assignment, space-to-chip, Backspace-deletes-chip, chips mirrored with the popover and its
   badge. Browser scenarios, red on the old code, at a narrow window too.

## 9. One prefix, tools inside it (#367, owner, 2026-10-02)

The owner, looking at which scopes and tools could ever combine: "Remove Bash output, Reads, Edits
from scope. Change All Tools to Tools (in scope), and make the individual tools the secondary
checkbox below it. Then I think we can make the search query syntax much easier." And on the
syntax: "go back to the combinable one letter selector followed by `:`. The only tricky part is
tools … something like `o(…)` to describe the tools."

### 9.1 The grammar

At the very start of the box, a run of distinct letters, then a colon:

| Letter | Searches |
|---|---|
| `u` | your turns (prompts and slash commands) |
| `a` | the agent's replies |
| `t` | thinking |
| `o` | tools — every tool, or `o(…)` the ones named |
| `w` | whole words (a match option, not a part of the transcript) |

Letters are case-insensitive and order-free; a repeated letter makes the run a word. Inside
`o(…)` the tools are named by their letters (`o(BR)`) or by name (`o(Bash,Read)`, `o(mcp__github__*)`
for a family), and case matters there (`a` and `A` are different tools). `o` and `o()` are every
tool. A leading `:` escapes the prefix (`:ua: x` searches `ua: x`). The prefix is read only at the
start; anywhere else `ua:` is text. A prefix with nothing after it is still a prefix (the app
shell's chips compose the box as prefix then text).

The old forms stop working (owner): `scope:…`, `tool:…`/`tools:…` and the letters `b`, `r`, `e`
are text now.

### 9.2 What a combination means

The letters are a UNION of classes; `o(…)` narrows the tools class and nothing else. `uo(B): x`
is `x` in your turns or in Bash calls. No letter and no tool can contradict each other, so #356's
greying, its clash label and the filter's scope intersection are gone: the owner's "1570 matches,
none visible" cannot be built.

### 9.3 Tool letters

Every tool in a session has a letter. The common ones are RESERVED (owner: "reserve letters for the
most common tools so they never change"), chosen by use on 2026-10-02 (the newest 400 Claude Code
sessions on the owner's machine): `B` Bash, `R` Read, `W` Write, `E` Update (an Edit or MultiEdit,
shown and carried as Update; the names Edit and MultiEdit resolve to it), `A` Agent, `S` Skill,
`Q` AskUserQuestion, `F` WebFetch. A reserved letter is never given to another tool, even in a
session that never called its own, so a query saved with them means the same everywhere. Every
other tool's letter depends on the session (its initial when free, else another); a saved query
names those in full. One table (`toolLetters` in `shared/search.js`) serves both pages.

### 9.4 The controls

App shell: the scope rows are User messages, Agent replies, Thinking and Tools; the session's tools
are checkboxes nested under Tools. Ticking a tool ticks Tools; unticking Tools (or All) clears the
tools. The box's chips are the prefix: the scope letters, and a wrench chip for `o(…)`. Typing `o(`
opens the tools drop-down; scope letters need none (the rows show their `u:` hints).

Classic page: its scope menu is u, a, t, Tools and whole words, and it reads a typed `o(…)` through
the same table. Its tool filter menu is its own cut, unchanged.

The terminal viewer's `/` search keeps its own `uatobrew:` letters; it is a separate grammar now.

