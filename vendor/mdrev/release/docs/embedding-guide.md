# Embedding mdrev

*mdrev · developer guide · for the team putting mdrev inside their own application*

mdrev renders a Markdown document as a **redline** between two revisions — insertions, deletions and moves marked in the prose, with blame per change — and carries **review notes** anchored to the text, which agents and people act on from the command line. This guide is how to put that inside an application you already have: one that serves Markdown over HTTP, in any language, with its own pages, sessions and routes.

You will serve some static files, add one script to a page, implement six small JSON routes — a handful more if you want the rail, the switcher and the tree — and call one command-line program from the routes that write notes. Nothing of mdrev listens on your machine. The design behind these choices, and its measurements, is in [embedding.md](embedding.md); the exact route specification is [contract.md](contract.md). This guide walks the work in order.

If your server is Node, there is a shorter way: the embedding SDK answers these routes for you, saving included, and mounts the viewer with one call. It is in this release, as `embed-sdk/`: in `mdrev-embed-1.1.109.tar.gz` on the GitHub release page, and inside the `mdrev` application Homebrew installs (§1). It is experimental, and may change in any release. [embedding-quickstart.md](embedding-quickstart.md) walks it from an empty project, also [in Chinese](embedding-quickstart.zh.md). Come back here for the viewer's own options (§4).

## 1. What is in the box

```text
mdrev-embed-1.1.109/
  README.md
  bundle/              the guest — what the reader's browser runs
    mdrev.js             the entry: an ES module exporting mountMdrev   (~510 KB)
    mdrev.css            the stylesheet, scoped under .mdrev-host       (~88 KB)
    chunks/              lazy pieces: diagrams, math, code grammars     (~5.7 MB, fetched on demand)
    assets/              KaTeX fonts, fetched only by documents with formulas
  mdrev-cli            the command line your annotation routes run
  mdrev-cli.js         (its code, self-contained; the launcher above runs it with node)
  embed-sdk/           the embedding SDK, for a Node server; experimental, may change in any release
    dist/                server.js for your server, browser.js for your page, and their types
    README.md            every option
    agent-guide.md       what the server hands to a reader's agent; server.js needs it to start
    package.json         the release's own version
  mdrev-v2             the sample host: run it against any git checkout
  mdrev-v2.js
  package.json         one line, so node reads the two .js files as ES modules
  example/             the sample host's source — the worked example, ~3,200 lines
  docs/                this guide, the quickstart for a Node server, the contract, the design
```

Four things, each with one job; the SDK is only for a server in Node:

| | What it is | Where it runs |
|---|---|---|
| **the bundle** | mdrev's viewer, complete: diff, rendering, anchors, diagrams, math, highlighting, the review UI | the reader's browser, served by you as static files |
| **`mdrev-cli`** | mdrev's note store as a program: list, add, reply, resolve, wontfix, reopen, delete — JSON in, JSON out | your server, one short-lived process per call |
| **the embedding SDK** | the routes of §5 answered for you, saving and pairing included, over a few functions you write; and one call that mounts the bundle. Experimental | your Node server, and one file of it in the page |
| **`mdrev-v2`** | a complete host in ~3,200 lines of TypeScript: serves a checkout, implements the contract, mints capabilities, mounts the bundle in a page of its own, and has the command line to drive it | wherever you want to see the whole thing work before writing your own |

Requirements: **node 20 or newer** on the machine that runs `mdrev-cli` or `mdrev-v2`, and **git** there for `mdrev-v2`, or when the documents are in a git checkout. Notes on documents you keep elsewhere, in a database say, need no git. The bundle needs a browser that loads ES modules — every current one. Nothing is installed globally; the tree runs where it is unpacked.

### How the pieces fit

Two boundaries, and everything below is a consequence of where they fall. The
first is the **network**: the bundle runs in the reader's browser and reaches
your server only through the contract's routes, on your origin, carrying your
session. The second is the **process**: your routes reach mdrev's note store
only by running `mdrev-cli`, a short-lived program, one call at a time.

Nothing of mdrev listens on your machine, and nothing of mdrev holds state
between requests. Your application keeps its pages, its sessions and its
documents; mdrev brings a renderer and a note format.

```mermaid
flowchart TB
  subgraph browser["THE READER'S BROWSER"]
    page["YOUR PAGE<br/>your header, your navigation, your session"]
    bundle["THE BUNDLE — bundle/mdrev.js + mdrev.css<br/>· the engine: Markdown to HTML, and the redline<br/>· the review UI: chips, cards, picker, rail<br/>· diagrams, formulas, highlighting — lazy chunks"]
    page --- bundle
  end

  subgraph server["YOUR SERVER"]
    static["static files §3"]
    routes["the contract — 15 JSON routes §5<br/>6 required · 9 optional"]
    store[("YOUR STORE<br/>git, or a database")]
    routes -- "reading" --> store
  end

  subgraph spawned["A PROCESS YOUR ROUTES SPAWN"]
    cli["mdrev-cli §6<br/>one per call, JSON in and out"]
  end

  sidecar[("the sidecar — one JSON line per note<br/>in the checkout, beside the documents")]
  elsewhere["the mdrev application,<br/>other clones, agents"]

  bundle == "/static/mdrev/* — served by you" ==> static
  bundle == "{contract}/… — same origin, your cookie,<br/>never a filesystem" ==> routes
  routes == "notes" ==> cli
  cli --> sidecar
  elsewhere -. "the same file, read and written<br/>by things outside this picture" .-> sidecar

  classDef yours fill:none,stroke-dasharray:4 3
  class page,static,routes,store yours
```

**Reading both pictures.** A **dashed box is yours to build**; a solid one
ships in the release. A **thick arrow crosses a boundary** — the network, or
the process — and in the whole system there are only three places it can
happen, which is the point of this section. A **thin arrow stays on one side**
of both. The **dotted arrow is not a request at all**: it is the same file,
reached by something outside the picture. And the plain line between your page
and the bundle is neither a call nor a crossing — the bundle is mounted
*inside* the page, and once `mountMdrev` returns they are one document.

`mdrev-v2` is the same picture with every box filled in: it *is* a host — page,
routes, store and capabilities — and the one you can read (§10). Run it to see
the whole thing work before you write your own, then keep it as the worked
example of each route.

**Three journeys, traced.** The same picture read as paths — a read, a write,
and a thing only your machine can do. Notice where each one STOPS: the
redline never leaves the browser, a note crosses both boundaries, and a
reveal is a thing the browser cannot do at all. That is the whole of the
routing.

```mermaid
%% Declared reveal-first on purpose: this layout engine places sibling
%% subgraphs right to left, so THIS order reads redline, note, reveal on the
%% page — simplest journey first. Reordering these blocks reverses the picture.
flowchart TB
  subgraph reveal["REVEAL IN FINDER<br/>the browser cannot"]
    direction TB
    v1(["right-click a row"]) --> v2["the bundle POSTs<br/>the row it drew"]
    v2 == "POST /reveal" ==> v3["your host: open -R,<br/>or 501 and the entry<br/>leaves the menu"]
  end

  subgraph note["A NOTE<br/>crosses both boundaries"]
    direction TB
    n1(["select, type, ⌘↩"]) --> n2["the bundle POSTs<br/>body and anchor"]
    n2 == "POST /annotations" ==> n3["your route —<br/>your permissions"]
    n3 == "one process" ==> n4["mdrev-cli: the rev,<br/>a snapshot blob,<br/>the anchor placed"]
    n4 --> n5[("one line, appended")]
  end

  subgraph redline["A REDLINE<br/>never leaves the browser"]
    direction TB
    r1(["'last 2 changes'"]) --> r2["the bundle asks<br/>for two texts"]
    r2 == "GET /text ×2" ==> r3["your routes,<br/>from your store"]
    r3 --> r4["the bundle diffs them<br/>and draws the redline"]
  end
```

**Where each thing is answered.** The left column is what the reader does; the
rest is which module does the work and what it costs you to offer it. The route
names are written bare here for room — every one of them hangs under **your own
prefix**, the `contract` you pass at the mount, so `/text` is really
`{contract}/text` (§5).

| The reader … | Answered by | You provide, under `{contract}` |
|---|---|---|
| reads a document, plainly | the bundle, in the browser | `GET /text` |
| sees a **redline** between two revisions | the bundle: it fetches both texts and diffs them in the browser — you never render | `GET /text` twice, `GET /revisions` |
| picks a range, or widens one | the bundle's picker, from your revision list | `GET /revisions` |
| sees **blame** per change | the bundle, from the pair-diffs of adjacent revisions | `GET /text` once per revision in the range, cached in the page |
| sees an image, follows a link | your routes; the bundle never names a path it was not given | `GET /asset`, and `POST /resolve` if you gate |
| opens the **rail** of what a range touched | your routes; the bundle only draws it | `GET /changed`, and `/tree` or `/documents` |
| moves to another document or collection | the bundle re-renders in place — no page load — and tells you through `onNavigate` / `onOpenOther` | the listing routes above |
| **files a note** | `mdrev-cli`, through your route | run `notes add`, relay its JSON |
| closes, replies to, reopens a note | `mdrev-cli`, through your route | `notes resolve` / `reply` / `reopen` / `delete` |
| sees a note placed on text that has since moved | `mdrev-cli` at filing time (it stores a snapshot blob) and the bundle at reading time | `GET /snapshot`, or nothing and it searches |
| watches an agent revise the document | your push, or the bundle's poll | `GET /events`: a stream, or **204** for "poll me" |
| right-clicks a row to reveal it on disk | your host — the browser cannot, and will not be asked twice if you answer **501** | `POST /reveal`, optional |
| takes a collection out of the switcher | your host | `POST /forget`, optional |
| is told something went wrong — a note that did not save, a document that can no longer be shown | your host keeps the page's account of it, for a post-mortem | `POST /log`, optional |
| acts on a note from the terminal, tomorrow | the `mdrev` application, reading the same sidecar | nothing — it is the same file |

The pattern in that table is the design: **everything about a DOCUMENT is
rendered in the browser, and everything about your STORE, your PERMISSIONS and
your MACHINE is yours.** The viewer asks; it never decides. When a route is
missing the feature that needed it is simply absent — no rail, no switcher, no
reveal — and the rest is unaffected.

### Getting it

The same tree, three ways.

**With Homebrew** — a developer's Mac, with Apple silicon or Intel, on macOS 13.5 or later; the application carries the node it runs on, built for the Mac's own CPU, so Homebrew installs no node for it:

```bash
brew install tanghong123/tap/mdrev     # the mdrev application, with the kit inside it
brew upgrade tanghong123/tap/mdrev     # later versions
```

The kit is not a formula of its own on GitHub: it ships inside the `mdrev` application, whose keg you use by path — you copy `bundle/` into your own static files and run `mdrev-cli` from wherever you keep it — and `mdrev-cli` and `mdrev-v2` are linked into Homebrew's `bin` beside `mdrev` (`/opt/homebrew/bin` on Apple silicon, `/usr/local/bin` on Intel). `brew --prefix mdrev` (`/opt/homebrew/opt/mdrev` on Apple silicon) is a path that stays the same across upgrades, so a deployment script can refer to it:

```text
$(brew --prefix mdrev)/libexec                the release tree; the kit is the part of it below
$(brew --prefix mdrev)/libexec/bundle         the guest — copy it into your static files
$(brew --prefix mdrev)/libexec/embed-sdk      the embedding SDK, for a Node server (experimental)
$(brew --prefix mdrev)/libexec/example        the sample host's source
$(brew --prefix mdrev)/libexec/docs           this guide, the contract, the design
$(brew --prefix mdrev)/bin/mdrev-cli          the commands, on the node the application carries
$(brew --prefix mdrev)/bin/mdrev-v2
```

`brew pin mdrev` holds a version while you qualify the next one: the bundle, `mdrev-cli` and the embedding SDK together, which all carry the release's version. `brew info tanghong123/tap/mdrev` says which is current. The commands run on the node the application carries (Node 24, built for the Mac's CPU), never on Homebrew's or one from `PATH`.

**The tarball, without Homebrew** — a Linux server, a container, a CI job. Every release is on GitHub, tagged `mdrev-1.1.109`, with three tarballs: `mdrev-1.1.109-macos-arm64.tar.gz` and `mdrev-1.1.109-macos-x64.tar.gz`, the application with the kit inside it, for a Mac with Apple silicon and for an Intel Mac, and `mdrev-embed-1.1.109.tar.gz`, the kit alone — the tree above, exactly as unpacked. Their names notwithstanding, `mdrev-cli`, `mdrev-v2`, the bundle and the embedding SDK in the first two are pure JavaScript and run wherever node ≥ 20 and git are (each one's own node is used on macOS and left alone elsewhere); only the `mdrev` application's Finder integration is macOS-only:

```bash
curl -LO https://github.com/tanghong123/homebrew-tap/releases/download/mdrev-1.1.109/mdrev-embed-1.1.109.tar.gz
tar xzf mdrev-embed-1.1.109.tar.gz -C /opt        # → /opt/mdrev-embed-1.1.109
```

Unpacked, the tree runs where it is — `/opt/mdrev-embed-1.1.109/mdrev-cli` — with node on the path. The releases page lists the current version.

**From source** — `bash scripts/build-release.sh` in a checkout of the repository emits both tarballs into `dist-release/public/`.

## 2. See it work first — ten minutes

Run the sample host against a git checkout that has Markdown in it:

```bash
tar xzf mdrev-embed-1.1.109.tar.gz
cd mdrev-embed-1.1.109
./mdrev-v2 ~/src/your-docs/README.md --last 3   # or --root ~/src/your-docs for the whole checkout
# mdrev-v2: README.md @ /Users/you/src/your-docs
#   http://127.0.0.1:4600/?path=README.md&from=…&code=…
```

It starts **one** background host and reuses it: every later `mdrev-v2 <file>`, in this checkout or any other, is a URL and a browser tab on that same server. A folder it has not served before is added to its registry as the reader opens it (`~/.mdrev/v2.json`'s neighbour, `roots.json`), so a review that spans repositories is one server and one recents list rather than a process per checkout. `--status` lists the folders it has opened, `--stop` ends it, and `--port` runs a private one instead.

What bounds it is the `allow` list in that same `roots.json`: entries a reader put there themselves, which no automatically-added folder can widen. Set one and a document outside it is refused however it is spelled; leave it empty and the boundary is the folders the reader has opened. That is the sample standing in for the permissions your own application already has — §8.

Open the address it printed — it carries a **one-time code**, good for ten minutes, which becomes a cookie; the address without it works from then on (the sample has no sessions, so this key is how it knows its user; §8). The page is the host's and it is bare: mdrev fills it, because on this host mdrev *is* the application. You get the document's last three changes as a redline (with no range it opens as it stands), a range picker at the top to widen it, change bars in the margin, and a rail of the other files the range touched. **Your host is the one that will have a header and a navigation of its own** — this one deliberately has none left, so that anything you see on the page came from the guest and you can tell at a glance which side any bug is on. §10 says which parts of the sample to copy and which exist only because the sample became the product. Select a sentence, press `a` (or click the pen that appears beside the selection), type a note, save it with ⌘↩. The chip that appears is a note in mdrev's own store:

```bash
./mdrev-cli notes list --root ~/src/your-docs
```

That listing is what an agent reads; if the `mdrev` application is installed on the same machine, `mdrev --notes` in that checkout shows the same note, because both read the same file: `~/src/your-docs/.mdrev/annotations/<path>.jsonl`. This is the whole point of the arrangement — a note filed in your page is a note in mdrev everywhere the checkout goes, and the other way round.

**The modes, one page.** The sample host mounts the guest with everything on. To see the other ways a host can take mdrev — a plain reader, review without notes, notes without history, no toolbar, a collapsed toolbar with three controls, a dark host, a Chinese one, a phone, a document in the page's own flow — open the gallery:

```bash
./mdrev-v2 ~/src/your-docs/README.md --modes
# mdrev-v2: README.md @ /Users/you/src/your-docs
#   http://127.0.0.1:4600/modes?path=README.md&code=…
```

One document, one mount at a time, and beside it the exact `mountMdrev` call that made it and the routes a host must serve for it. `example/modes.ts` is the table; §3 says what each option costs. Started with `--code-files` as well, it has one more mount: a source file, shown as a code file is (§5, *Source code*).

Now check the sample against the contract it claims to implement:

```bash
KEY="x-mdrev-token: $(cat ~/.mdrev/token)"
CAP=$(curl -s -H "$KEY" 'http://127.0.0.1:4600/?path=README.md' | sed -n 's/.*data-cap="\([^"]*\)".*/\1/p')

./mdrev-cli conform --url http://127.0.0.1:4600/api/mdrev --path README.md --root ~/src/your-docs \
  --header "$KEY" --cap "$CAP"
```

Eighteen checks pass. Two things there are the sample's and not yours: the header is its key, where your host will want its own session (§9); and `--cap` is the capability it minted for that document, scraped out of its page because that is where a reader gets one too (§8). A host that gates nothing needs neither. When your own host passes the same command, you are done; the rest of this guide is how to get there.

## 3. Serve the bundle

Copy `bundle/` somewhere your server serves static files from, whole. The entry imports its chunks **relative to its own URL** — `mdrev.js` at `/static/mdrev/mdrev.js` fetches `/static/mdrev/chunks/…` — so the directory must stay together under one prefix. Nothing in it is loaded until a document needs it: a document with no diagram or formula costs nine files — the two entries, the engine's runtime, and the highlighter's core and two themes — about 750 KB uncompressed and 220 KB gzipped; diagram renderers, KaTeX and code grammars arrive only for the documents that use them.

Serve `.js` as `text/javascript`, `.css` as `text/css`, `.woff2` as `font/woff2`. The files are content-hashed except the two entries, so `chunks/` and `assets/` can be cached for as long as you like; give `mdrev.js` and `mdrev.css` a short max-age, or version the prefix (`/static/mdrev-0.16/`) when you upgrade. `mdrev-v2` does it in a dozen lines (`example/server.ts`, "the guest, as static files").

## 4. Put it in a page

Decide first how much of mdrev this page takes. There are four real hosts,
and the one you are writing is one of them:

| You serve | The reader gets | You declare |
|---|---|---|
| `/text` and `/asset` only | a Markdown viewer — outline, print, display; and `toolbar` / `controls` are yours | nothing, or `isGit: false` for a right first paint |
| …plus `/revisions` over a checkout | redlines, the range picker, folds, blame | `review: true` for a right first paint; `review: false` to serve history and *not* offer redlines here |
| …plus `/annotations` (no git needed) | notes, replies, a review that stays with the document | `annotate: true` for a right first paint; `annotate: false` to keep notes off this page |
| everything | what `mdrev` itself is | both — as mdrev's own hosts do |

A declaration is a ceiling and a first-paint hint, never the reason
something works: the routes are the floor, and a host that declares nothing
is discovered exactly as before.

```html
<link rel="stylesheet" href="/static/mdrev/mdrev.css">

<main id="main">
  <div id="review" data-path="guides/setup.md"></div>
</main>

<script type="module" src="/static/review.js"></script>
```

```js
// /static/review.js — a file, not an inline script (see §8)
import {mountMdrev} from '/static/mdrev/mdrev.js';

const el = document.getElementById('review');
const mounted = mountMdrev(el, {
  contract: '/docs/api/mdrev',            // where your routes live (§5)
  path: el.dataset.path,                  // the document, as your routes name it
  range: {last: 1},                       // the newest change, as a redline
  onNavigate: (path, range) => {          // the reader moved: remember it if you like
    const q = new URLSearchParams({path});
    if (range.from) q.set('from', range.from);
    if (range.to !== 'WORKTREE') q.set('to', range.to);
    history.replaceState(null, '', '?' + q);
  },
});

// show another document without losing the reader's place, notes or range:
mounted.open('guides/deploy.md');

// ...or one in a different collection: a client for that root, swapped into
// the same page. The reader keeps the tree they opened and the notes they
// left; only the document changes. `cap` is the capability the row carried,
// and `isGit` — if you know it — spares the viewer a round trip to find out.
// The range on screen belongs to the history being left, so with none given
// this opens the document as a plain mount would: as it stands, or as this
// reader last read it.
mounted.open('README.md', undefined, {root: otherRoot, cap, isGit: true});

// print the document, from your own menu or shortcut:
mounted.print();

// later, if the page removes the element:
mounted.unmount();
```

When a new user command explicitly requests a range, pass `asked: true` inside
the range argument to `mounted.open`. As with the mount's `rangeAsked`, this
shows that requested comparison even if the document was last read clean;
ordinary tab switching leaves the reader's current mode alone.

For several preserved viewer panes, call `mounted.setActive(false)` on hidden
panes and `mounted.setActive(true)` on the selected one. Hidden panes release
their document stream and pause annotation, review-store and file-tree polling,
including when their iframe retains a layout box. Resuming a working-tree range
revalidates its document; a range pinned to two revisions stays fixed.
Activity and keyboard focus are separate: the host decides whether selecting
a pane should focus its viewer or keep focus on a keyboard-operated tab bar.
The viewer retains its reading position and note drafts. This also avoids
spending the browser's per-origin HTTP connections on hidden documents.
Use `mounted.open(path, undefined, {hash: '#heading'})` to reveal a heading
through the viewer's ordinary reader-jump path without replacing its range.

The options, all of them:

| Option | Meaning | Default |
|---|---|---|
| `contract` | the prefix your routes answer under; every fetch the viewer makes goes to `{contract}/…` on the same origin | required |
| `path` | the document, in whatever form your `/text` route accepts | required |
| `range` | what to show first: `{last: N}` — from the Nth most recent revision to the document as it stands; or `{from, to}` with revision ids from your `/revisions`; `from: null` reads the document plainly; `to` left out means "as it stands" | a plain read, unless this reader last read the document in redline: then that, at the range they last picked there, or its newest change; with a `note` or `hash` named, ending at the document as it stands, so what the link points at is there |
| `rangeAsked` | the reader asked for `range` **just now**, in so many words — a command line, a "what changed since Tuesday" control. mdrev remembers the mode each document was last read in, and that memory outranks the range a page opens with: right for a reload, a bookmark or a shared link, wrong for a range a reader named a second ago, which came up clean and read as "nothing changed". The viewer cannot tell those apart — both arrive as nothing but a range — so this is you saying which you have. Leave it out for a page that is merely showing a range it was holding. Read once, at mount: a move to another document goes back to that document's own preference. Setting it also makes the viewer call your `onNavigate` once at mount, with the very path and range you passed — that is how the claim is spent, so the address you keep no longer carries it into a reload | `false` |
| `note` | the comment to open at — a shared record's `shr-` id, or a note's `ann-` id — when your address names one (a link from an unread list or a notification). The viewer scrolls to it, opens its card and marks read what that draws. Read once, at mount, never written back: the next move leaves it, so keep it out of the address you write after `onNavigate` | none |
| `onNavigate(path, range)` | the reader chose another range or document. `range` is `{from, to}`; `to === 'WORKTREE'` is "as it stands", `from === 'EMPTY'` is "before the first revision", `from === null` a plain read. The viewer never touches your URL — this is how you keep it in step | — |
| `onOpenDocument(path, range, hash?)` | the reader picked another document in the current collection, from the file rail or a document link. A host with document tabs handles the request here, before this viewer moves; keep this mount alive to preserve its reading position and drafts. `hash` is a link's heading fragment, when present. One fragment is not a heading: `#mdrev-compare=<from>..<to>`, with two full 40-character commit IDs, asks for the linked document as a redline from the first commit to the second. The viewer passes it on as it passes any fragment; a host that honours it opens that range, as mdrev's own host does for the guide's links, and one that does not opens the document as named. Without this callback, navigation stays inside the viewer as before. Same-document heading links stay inside the viewer either way | — |
| `hash` | a heading fragment to reveal once the initial document renders; accepts a leading `#` and percent-encoded headings | none |
| `onOpenOther(root, path, cap)` | the reader picked a document from somewhere else — a recents row, a tree leaf, a link out of this collection. `root` is your own opaque name for the collection, handed back exactly as `/recents` or `/tree` gave it, and `cap` is the capability that row carried, if you minted one. Answer it with `mounted.open(path, undefined, {cap})` when the collection is the one already mounted and `mounted.open(path, undefined, {root, cap})` when it is not — **pass the `cap` either way**: a capability is minted for a (collection, path) pair, so the one that opens a sibling is not the one the mount was given, and a move inside a collection that drops it leaves the viewer asking with the wrong capability or none — **not** by navigating the page: a reload costs the reader everything the viewer was holding, the file tree's open branches included. Left out, the viewer has nowhere to send the click | — |
| `onOpenPage(page)` | go to a page **you** named: a branch from your optional `/branches`, or a note drawn on another branch from `/notes-elsewhere` (contract.md). The viewer hands back `page` exactly as you gave it and never navigates itself. Left out, the Branch section and those notes are not offered | — |
| `onSignIn()` | take the reader to sign in again, and back to this page: called when they press **Sign in** on the card that says their sign-in has ended, so the document cannot be edited (contract.md, `edit-offer`). Left out, that card offers to reload the page instead | — |
| `fileRail` | show the rail beside the document — the files a range touched, and your `/tree` of everything else. Needs `/changed`, and `/tree` or `/documents`, or it has nothing to list. It gives way to the document: where your mount cannot keep a 600px reading column beside it (and beside a pinned outline), the rail is not drawn, and it returns as the reader left it when the mount is wide enough | `false` |
| `toolbar` | for a **plain reader** — a host serving `/text` and `/asset` and no more: `'none'` shows no toolbar at all (the keys still work), `'collapsible'` opens one on demand, `'always'` is today's. Honoured only while neither history nor notes is in play: the moment your host offers `/revisions` in a checkout or `/annotations`, the toolbar is present and its controls are not yours to hide — the range picker is what review *is*, the notes control what annotation *is* | `'always'` |
| `controls` | which of a plain reader's controls are on the toolbar: `{outline, display, wrap, column, print, fullscreen, source}`, each `true`/`false`, absent meaning on. A hidden control is gone, not greyed. `source` brings its neighbour along: the Copy original button, which copies the whole Markdown at the version on screen, shows and hides with it. Same rule as `toolbar`: a plain reader only | all on |
| `theme` | `'light'`, `'dark'` or `'system'`: the host owns the theme, and the viewer drops its own control rather than offer a second switch that can disagree with yours. Left out, the viewer keeps the control and remembers the reader's choice | the viewer's |
| `locale` | the viewer's own words, in the reader's language: `'en'` or `'zh-Hans'`. Not the document's script — that is `lang` — and a Chinese document does not imply a Chinese reader. When your application has a language setting it has already asked, so say it here: it outranks the reader's own choice and the browser's preference, and the viewer shows no language control, as with `theme`. A host fact, unchanged by a move between folders. A page shows one language at a time: with two viewers mounted that name different ones, both show the one named last, and the other's is back once that viewer is unmounted. Left out, the reader chooses in the display menu, or `navigator.languages` decides | the reader's |
| `reloadToken` | bump it to re-read the document. For a shell where the file changes under the reader's own hand — an editor — because refetching keeps their scroll, their open notes and their range where remounting would lose all three. It is also how to have a change read at once: pressing clean or redline on a code file, and `open()` with the range already on screen, re-read nothing — the viewer draws the text it holds, which your `/events` stream or its poll of `/text` keeps current | — |
| `client` | answer the contract in-process instead of over HTTP, for a shell that already HAS the documents: an editor plugin, a desktop application, anything embedding the core. It replaces every fetch; `contract` is then unused | fetches |
| `scrollParent` | the element that scrolls, when the viewer is one section of a page you scroll: an element, or `'page'` for the document itself. Left out, the viewer fills its element and scrolls inside it | own pane |
| `phone` | the phone's layout (below, **On a phone**): `'auto'` gives it to a finger on a phone-sized screen, `'always'` whatever the device, `'never'` keeps the desktop layout | `'auto'` |
| `shortcuts` | your own keys, for the viewer's list of keys (`?`): an array of `{mac, other?, what}`. `mac` is the keys as a Mac reader presses them, `['⌘K', '/']`, each string drawn as one key; `other` the same keys off a Mac, `['Ctrl+K', '/']`, and left out it is `mac`; `what` says what they do, `{en: 'search documents', 'zh-Hans': '搜索文档'}`, in English and, where you have it, Chinese, which falls back to English. They are drawn as text in a group of their own after the viewer's rows. List only keys your page answers around the viewer: the viewer cannot check them. A host fact, read at mount and kept through every move. The viewer's own rows follow your leave: none of the notes keys under `annotate: false`, none of the change and range keys under `review: false` (contract.md, "The host's own keys") | no host rows |
| `personPicture(who)` | pictures of the people who write notes, for a host that has them: given `{email?, name?}`, the person as the viewer knows them, answer an image address, or `null` for none. The viewer draws a small circle before each writer's name — note cards' entries, the notes on a line, the dense list, the @ picker — with the picture, loaded lazily, or their initials where you answered `null` or the image did not load. No circle for an agent's entry, or for a name with nobody behind it (who resolved a shared thread, blame, history). The circle sits within its line, so nothing the viewer places moves. Answer at once, from what you hold: the image is the browser's to fetch, and who may see whose picture is your image route's to decide. A host fact, read at mount (contract.md, "People's pictures") | no circles, and no image asked for |
| `star` | a star right after the document's name, for a host that keeps favourites: `{isStarred(doc), setStarred(doc, on), subscribe?(changed)}`, where `doc` is `{path, root?}`, the document on screen and the collection you named it in. The viewer asks `isStarred` at mount, at every move, when the page is shown again, and whenever you call the `changed` that `subscribe` was given (a star pressed elsewhere on your page; return what stops it), and drops an answer for a document the reader has left. A press turns the star at once and calls `setStarred`: resolve when done, reject when not, and the star goes back with a brief message; a press while one is in flight does nothing, and one before the first answer only asks again. The star is a piece of the bar like any other: the bar measures itself with it and folds for it as for any other piece. It does not print. A host fact, read at mount (contract.md, "A star for the document") | no star, and nothing asked |
| `onPrint()` | you print your own way. The toolbar keeps its print control either way — putting THIS document on paper is what you embedded the viewer for; this says only who carries it out. Left out, the guest prints the document alone (below) | the guest prints |
| `credentials` | the `fetch` credentials mode; `'same-origin'` sends your session cookie | `'same-origin'` |
| `root` | **which collection these documents belong to**, your own opaque string, sent with every request. A host that holds more than one store of anything needs it: a path stops identifying a document as soon as two projects each have a `README.md`. One store, leave it out | none |
| `isGit` | whether this collection has history at all. Everything that only means something WITH history — the picker, the redline switch, the rail's change marks, blame — is hidden when it is `false`. Left out, the viewer ASKS (the document's revisions, then the collection's), so this is an optimisation for the first paint and never load-bearing | asked |
| `review` | your leave for history, a **ceiling**: `false` hides the redline switch, the picker, folds and blame even over a checkout — the one thing `isGit` cannot say, since `isGit` is a fact and this is a choice. `true` grants nothing the routes do not serve. Left out, discovered. Per collection, like `isGit`: say it for the collection being moved to, or say none | discovered |
| `annotate` | your leave for notes, the same shape: `false` hides the notes control, the selection invite and the rail beside the clean view (a dot for each note, where it is) even where `/annotations` answers; `true` grants nothing without the route. Left out, the clean view keeps that rail's room from its first paint and gives it back if `/annotations` turns out not to answer, so a host without notes says `false` to have none from the start. With both `review` and `annotate` effectively off the document is a **plain reader**, and `toolbar` / `controls` take effect | discovered |
| `caps` | capabilities for more than one document at once, `{path: cap}`, where `cap` gives one. The listing routes hand theirs over as rows arrive, so this is for what the host knows up front | none |
| `trustHtml` | let raw HTML in documents RUN — scripts included. Off, it renders with everything executable removed (§8) | `false` |
| `linksOut` | send your `/resolve` the LINKS that climb out of the collection (`../other/x.md`), as the path from the collection's top that keeps its climb, and answer each with an address you built: `{href}` for a page showing a document, `{url}` for a file, or `null`. The viewer opens either as a new page when the reader clicks, and learns nothing else from it. A picture whose path climbs out is never sent, on any host. Only a host that gates with capabilities (mounts with `cap` or `caps`) is sent one; a host that gates nothing never is. Off, every reference that climbs out is drawn refused and never sent, which is what a host built before this expects (contract.md, "Links out of the collection") | `false` |
| `cap` | the capability your routes will check for `path`, if you gate reads (§8) | none |

**Sizing.** Without `scrollParent`, the viewer is `height: 100%` of its element and scrolls its own pane, so the element needs a height: in a flex column, `#review { flex: 1; min-height: 0 }` (that is `mdrev-v2`'s page). With `scrollParent`, the element grows to its content and your container scrolls; the viewer measures against that container for its change bars and note chips.

**On a phone.** Your mount has mdrev's phone layout without asking for it:
wherever the reader's primary pointer is a finger and one side of the screen
is a phone's (either way up), the viewer lays itself out for it —

- upright, the text takes the screen's width, and the change bars and note
  chips stand just off either side, an arrow away: ‹ › at the bottom right
  move the page a side at a time, and nothing else moves it sideways, so a
  scroll down never drifts;
- held sideways, the text keeps the reading measure, centred, with the change
  bars and chips in its margins and no arrows; the width setting is in the Aa
  menu there, and its full width is the upright layout, the text taking the
  screen — remembered on the device;
- the toolbar is two rows, without the controls a phone cannot use on it
  (print, which is in the Aa menu, the width setting, every note open at once;
  full screen where the browser has none), and the reader can put it away and
  bring it back — remembered on the device;
- where the viewer scrolls its own pane, the title row and the toolbar slide
  up out of the way as the reader reads down, and come back on any scroll up,
  as Safari's own bar does; at the top they are always there, and while a menu
  of theirs is open or the keyboard is in them they stay. Only the reader's own
  scrolling moves them: a jump, a place kept across a change of view or a
  fold opening leaves them where they are. They slide over the text and the
  text does not move for them;
- notes stay chips until tapped, the outline is a peek, and your `fileRail`, if
  you pass it, is a drawer behind a folder button rather than a column;
- a mount with no document says to pick one from the files, with a button that
  opens that drawer.

`phone: 'never'` keeps the desktop layout, for a host whose own shell answers
small screens; `phone: 'always'` gives the phone layout on any screen — a kiosk,
a tablet shell, or the gallery's **On a phone** tab showing it on a desktop.

What stays yours: **the lists** — leave `fileRail` out and answer no `/recents`
for a reader that should see this one document and nothing else; **the page's
head** — mdrev cannot set your `<link rel="apple-touch-icon">` or
`apple-mobile-web-app-title`, which are what an iPhone's Add to Home Screen
shows, and a Home Screen web app keeps its own cookies, apart from Safari's;
and a `<meta name="viewport" content="width=device-width, initial-scale=1">`,
without which a phone lays your page out at desktop width and the viewer never
sees a phone-sized screen. Where you scroll the page yourself (`scrollParent`),
the arrows are fixed to the screen's bottom right rather than to the mount.

**Edges.** On a phone, parts of the screen's edge are unsafe: the island held
sideways, the rounded corners, the status bar and the home indicator. Give the
viewer the whole box out to the screen's edge and say how much of each edge of
your mount is unsafe, with four lengths on the mount or above it:
`--mdrev-edge-left`, `--mdrev-edge-right`, `--mdrev-edge-top` and
`--mdrev-edge-bottom`, each `0px` by default. The viewer then paints its bar
and its page out to the edge and keeps its controls, its text and its
furniture that far in, as Safari's own bars do. Set each edge from your own
box: a mount that fills the screen sets them from
`env(safe-area-inset-left, 0px)` and the others; a mount in a column sets an
edge only where it touches the screen, as
`max(0px, env(safe-area-inset-right, 0px) - <its distance from that edge>)`,
and `0px` where it does not. Two mistakes are silent. Write `0px`, not `0`,
inside `max()` and `calc()`: a bare `0` makes the value invalid, and the viewer
reads that edge as 0. And drop your own padding on the edges you hand over, or
the viewer steps in twice. On paper the edges are 0.

**The note bar on a touch screen.** With a mouse, the bar that offers a note
on selected words (a pen, their source, a quote) stands beside them. On a touch screen — a tablet's
as well as a phone's, wherever `(pointer: coarse)` holds — the system opens
its own menu there (Copy, Look Up, Translate) and takes the tap, so while words
are selected the bar stands at one spot in the lower right instead: on the row
of the viewer's conversation button, just left of it, and it stays there while
the reader scrolls. Like the arrows, it is fixed to the mount's bottom right,
or, where you scroll the page yourself (`scrollParent`), to the screen's. It
keeps as far in from the right and bottom edges you give (**Edges**) as the
viewer's other controls at the foot do. So if your page floats buttons of its
own over the foot of the mount, count the band they take in
`--mdrev-edge-bottom`, and the bar, like those controls, stands above it.
There is nothing else to set.

**Printing.** The toolbar has a print control, and `mounted.print()` is the same
action for your own menu or shortcut. It borrows the document's name for the
length of the print — a browser takes the PDF's filename from `document.title`
— and gives your title straight back; and because the viewer's stylesheet is
scoped under the mount and so can say nothing about your header or sidebar, it
isolates the mount for the duration so your application does not come out on
the paper with the document. Pass `onPrint` and none of that happens: you print,
and you decide what belongs on the sheet.

**Keyboard.** The viewer's shortcuts (`a` annotate, `n`/`p` next and previous change, `j`/`k` next and previous note, `[` `]` widen a redline's range, `Escape`) act only while the reader is engaged with the mount — a click or focus inside it — so they do not collide with yours. Some browser keys are taken too. While the reader is engaged with the mount, ⌘A / Ctrl+A is taken from your page and selects the document alone, not your page around it. Outside the mount and in any text field the key stays the browser's; while the viewer's own modal (its key list, an enlarged picture) is open, it selects nothing. ⌘F / Ctrl+F, while the reader is engaged with the mount, opens the viewer's own find instead of the browser's, which cannot see text the viewer has folded away; pressed again it brings the cursor back to that box, and pressed in the box's field it closes it. Outside the mount it stays the browser's, and so does Ctrl+F in a text field on a Mac, where it moves the cursor, and ⌘F / Ctrl+F in the field that names a new branch, which keeps every key but `Escape` to itself; while the viewer's own modal is open, it does nothing. And the zoom keys: while the reader is engaged with the mount, ⌘= / ⌘+, ⌘− and ⌘0 (or Ctrl with the same keys) size the document's text a step larger, a step smaller or back to its default, instead of zooming your page, in a note being written and in the find box as well; outside the mount they stay the browser's, and so do they in the field that names a new branch, which keeps every key but `Escape` to itself. The viewer's own modal also quiets the letter shortcuts: while the key list, an enlarged picture or the notice that a document is no longer available is open, `n`, `j`, `[` and the rest do nothing, so a letter pressed then does not move the document behind it. `Escape`, which closes it, still acts, and the other ⌘ / Ctrl keys are not held back by this. And in the source view, a copy of the selection ⌘A made writes the document's newer text as a file, without the line numbers, change markers or removed lines the pane draws; the copy listener is on your page's `document`, but it acts only on that selection, so every other copy on your page is the browser's.

**Pinch.** Over a diagram or an image the viewer takes the pinch gesture and sizes THAT PICTURE, rather than letting the browser zoom your whole page to inspect one flowchart. It is taken nowhere else: a pinch over the prose, your header or anything outside a picture is left alone, so pinching there zooms your page as it always does. The zoom keys are another matter; see Keyboard. (A pinch reaches a page as a `wheel` event with `ctrlKey`, which is also what ctrl+wheel sends from a mouse; both do the same thing here.)

**Theme.** Every colour is a token with a fallback: set any of these on the element or an ancestor and the viewer follows. It picks light or dark from `prefers-color-scheme` on its own; a host with its own dark switch sets the tokens under its own selector.

```css
.mdrev-host {           /* the class mountMdrev puts on the element */
  --mdrev-bg: #fff;        --mdrev-bg-soft: #f6f7f8;  --mdrev-bg-inset: #eef0f2;
  --mdrev-ink: #1f2933;    --mdrev-ink-soft: #52606d; --mdrev-ink-faint: #9aa5b1;
  --mdrev-rule: #d9e2ec;   --mdrev-rule-soft: #e8eef4;
  --mdrev-accent: #0b6e4f; --mdrev-accent-soft: #e3f3ec; --mdrev-on-accent: #fff;
  --mdrev-code-bg: #f4f5f7;
  --mdrev-ins-bg: …; --mdrev-ins-fg: …;   /* inserted text */
  --mdrev-del-bg: …; --mdrev-del-fg: …;   /* deleted text */
  --mdrev-mod-bg: …; --mdrev-mod-fg: …;   /* a changed block's bar */
  --mdrev-mark-bg: …; --mdrev-mark-ink: …; /* words the author highlighted, ==like this==: ground, letters */
  --mdrev-shadow: …;
}
```

Set only what you want to change; the rest keeps mdrev's own look. The stylesheet is scoped under `.mdrev-host` — none of its rules reach your page, and yours reach the viewer only through the tokens.

**A font for tables drawn in text.** A table or box drawn in a code block with Chinese in it lines up only in a font whose Han is exactly twice its Latin. Set `--mdrev-wide-mono` to such a font stack and the viewer uses it on those blocks alone. Without it they stay in the reader's own monospace, and a reader whose font cannot line them up is told how to get one. The bundle does not carry a font.

**Rendering without mounting.** The same module exports the engine, for a preview or a static page rendered with the same code the viewer uses:

```js
import {engine} from '/static/mdrev/mdrev.js';
engine.renderPlain(markdown).html;
engine.renderDiff(before, after);        // {html, changes, stats}
```

**Raw HTML in the documents.** Markdown is half HTML, and people write it:
`<details>` around a long log, `<img width>`, `<kbd>`, `<div align="center">`.
mdrev renders all of it and drops everything that executes — `<script>`,
`<iframe>`, every `on*` handler, every URL outside `http`, `https` and
`mailto` — which is what GitHub, GitLab and Obsidian each do, and the default
here. Pass `{html: 'escape'}` to show the HTML as source instead, or
`{html: 'trust'}` to pass it through untouched; `trust` is only for documents
the reader wrote, since `<img onerror>` in one document runs in every reader's
session. `mountMdrev`'s `trustHtml` option is the same switch for the viewer.

## 5. Implement the contract

Fifteen routes under the prefix you gave as `contract` — six you must answer, nine you may, plus `POST {contract}/resolve` if you mint capabilities (§8).

**None of these paths is fixed, so none of them can collide with yours.** Only the last segment is mdrev's — `text`, `revisions`, `annotations` — and the whole set hangs under whatever prefix you passed as `contract`: `/docs/api/mdrev`, `/internal/review/v2`, anything on your origin you already own. Mount two viewers against two prefixes if you like. Nothing in the bundle contains an absolute URL; every request it makes is `{contract}/<route>`, and `bundle/` is likewise served from wherever you copied it (§3) — the one rule there being that the directory stays together, since the entry loads its chunks relative to its own URL.

What is fixed, and is worth a moment if you are fitting this to a framework that reserves names: the final segment of each route, the sub-paths `annotations/{id}` and `annotations/{id}/replies`, and the query parameters the viewer sends — `path`, `rev`, `blob`, `cap`, `root`, `node`, `from`, `to`, `since`. Everything else is yours. Reading is store-agnostic: `text`, `revisions`, `asset`, `changed`, `recents`, `stat`, `documents` and `events` want two texts, an opaque revision id and a list or two, and a host can answer every one from a database with no files. Notes are the half written in git's terms — see [what needs a checkout](contract.md#what-needs-a-checkout-and-what-does-not); answer `GET /annotations` with `[]` and refuse the writes, and you have the document, its history and its redline without them. Every one is a same-origin request carrying your session; what a session may read, and which `path`s exist, is entirely your decision — the viewer never sees a filesystem. Errors are `{"error": "…"}` with a fitting status: 400 bad request, 403 may not, 404 not there. [contract.md](contract.md) has every shape; this is the table to build from.

| Route | Returns | Notes |
|---|---|---|
| `GET /text?path=&rev=` | the file's text — a document's Markdown, or source code (below) — `text/plain; charset=utf-8` | `rev` is an id from `/revisions`, or `current` for the document as it stands. Send an `ETag`; the viewer polls with `If-None-Match` when you have no push, and a 304 is free. Refuse `..` |
| `GET /revisions?path=` | `[{rev, date, author, subject, body?}]`, **newest first** | `rev` must be the **git commit id** if notes are to be shared with the mdrev application, because a note records the revision it was taken on. `[]` means no history: the viewer is then a reader with notes. **With no `path`** — optional — the COLLECTION's own revisions, which is how the viewer tells "this folder has no history" from "this document has none yet" |
| `GET /asset?path=` | the file, with its media type, `X-Content-Type-Options: nosniff` and, but for video and audio, `Content-Security-Policy: sandbox` | images a document refers to, and files it links to; same root and refusals as `/text`. The sandbox keeps an SVG or HTML file opened in a tab from running script as your site (§8) |
| `GET /annotations?path=` | `[note]` | `mdrev-cli notes list --path P --all --records --root R`, returned as it is (§6) |
| `POST /annotations?path=` | the note as stored, **201** | `mdrev-cli notes add --path P --root R` with the request body on stdin |
| `PATCH /annotations/{id}?path=` `POST /annotations/{id}/replies?path=` `DELETE /annotations/{id}?path=` | the note as it now is; 204 for delete | `notes resolve\|wontfix\|reopen ID --note "…"`, `notes reply ID --body "…"`, `notes delete ID`. A read-and-file-only host may answer 501 |
| `GET /documents` — optional | `{files: [{path, cap?}]}` | every document you hold, for the viewer's switcher — not what changed, not what was opened. `git ls-files -- '*.md' '**/*.md'`. Gating? Mint a `cap` **per row**, or the rows are documents the viewer may name and not open |
| `GET /snapshot?blob=` — optional | the text a note was taken on, `text/plain` | `git cat-file blob <blob>`, only for a blob a note on the asked document names; 404 for any other. With it, notes are placed by walking the diff from that text — exact; without it, by searching for the quote |
| `GET /tree?node=` — optional | `{nodes: [{id, label, kind, root?, path?, cap?, count?, removable?}]}` | your documents arranged your way, one level at a time. `kind` is `branch` (opens; pass its `id` back) or `doc` (carries `root`/`path` to open). A BRANCH is asked for only when it is opened; the TOP level is asked for once per collection whether or not the reader opens the section, because its header carries `count`. A branch need not be a directory. `count` is how many documents are under it — **leave it out when knowing would cost more than the number is worth**, and the row simply has no badge |
| `GET /changed?from=&to=&since=&path=` — optional | `{files: [{path, status, cap?}]}` | what a range touched, for the rail. `status` is `A`/`M`/`D`/`R`; a rename is named by where it ended up. `EMPTY` as `from` means before the first revision. `since` is an instant, sent when the reader picked a WINDOW ("the past week") rather than two revisions — answer the window literally, not the commit it resolved to. `path` (with its `cap`) is the document on screen, for a host whose collection holds a repository of its own below it; one history per collection? Ignore it. Gating? A `cap` **per row**, as for `/documents` |
| `GET /recents` — optional | `[{root, path, at, label?, cap?}]`, newest first | what this reader opened lately, for the switcher. `root` is your opaque name for the collection — handed back, never parsed; send a `label` for what to call it on screen. Span every collection you hold: filtered to the one on screen, it cannot do its job |
| `GET /stat?path=&cap=` — optional | `{mtimeMs}` | when the document was last written, or `null`. Shown beside its name; nothing shown without it |
| `POST /reveal` — optional | `{ok: true}` | show a file to the person at the machine — the rail's right-click menu. The body names the row: a document by its `path` and the `cap` its listing minted, plus the `root` of the row's OWN collection when that is not the one in the query; a folder by the node id `/tree` gave it, with `folder: true`. **501 means you never can** and the viewer drops the entry; `403`/`410`/`5xx` are about that one row and it keeps offering the rest |
| `POST /forget` — optional | `{ok: true}` | stop listing a collection — the same menu, on a top-level row you marked `removable`. Refuse with a reason rather than letting a row be offered an entry that fails |
| `GET /events?path=` — optional | `text/event-stream`, or **204** | 204 means "poll"; answer that unless you already have push (§7) |

**The viewer asks for the optional ones anyway.** It has no way to know which
you built, so it tries; a 404 is a perfectly good answer and it simply does
without — no rail, no switcher, no time beside the name. What that costs you is
cosmetic and worth knowing before it surprises you: those 404s show up in the
browser's console on every page load, in red, next to nothing that is actually
wrong. Answering `{"files": []}` or `[]` instead of 404 quiets them, and says
the same thing.

**Shared review's routes** (`review/…`) are in contract.md and are optional
the same way: a host that answers none of them gets the viewer without shared
review. One of them is for a host that knows who its reader works with. `GET
review/people?path=&q=` answers `{people: [{name, email}]}`: the people @ offers
after the subscribers when the reader mentions someone in a shared note. A
mention sends its line of the note and the document's path to the person it
names, and nothing checks that they may read the document, so list people
you have good reason to think can: the members of every team that holds the
repository, say, rather than everyone the reader knows. `q` is what the
reader has typed after the @. Answer the people whose name or email contains
it, in lower case, and when more than 20 match, answer `{people: [], more:
true}` instead: the viewer then says to keep typing a name, so a long list is
never offered or sent whole, and shows once the typing narrows it. The viewer
asks again as the typing changes. A host that ignores `q` and answers
everyone still works: the viewer picks among them. A 404 is a fine answer
here too: @ then offers the subscribers alone.

Texts and revisions come from **your** store, however you keep it. `mdrev-v2` keeps them in git and answers `/text` with `git show <rev>:<path>` and `/revisions` with one `git log --format=…` — see `example/server.ts`, which is short enough to read top to bottom. If your documents are in git, those two commands are the whole backend; if they are in a database, the same two routes over your tables.

### Source code

You may send any text file, not only Markdown. The guest decides what each one is **by its path**, and by nothing else: a path ending `.md`, `.markdown`, `.mdown` or `.mkd` is a document, rendered as it always was; any other path is source code. A code file is shown only as source — the unified line diff of the range in redline, the file at the range's newer revision in clean — with its lines numbered, coloured by its language (the extension, or a name like `Makefile` or `Dockerfile`, picks the grammar; one it does not know is plain text), and a line changed in place marked word by word. What only a document has is not drawn for it: the rendered/source switch, the outline, folding deletions, and notes. The guest asks your annotation routes nothing about a code file, and notes on the Markdown beside it work as before.

Nothing else changes for you. `/text` answers a code path as it answers a document's, with the file's text, and `/revisions`, renames, live reload and capabilities are the same. Which files to offer is your choice: put them in `/documents`, `/tree`, `/changed` and `/recents` as you put documents there. **Leave binary files out** of those lists. The guest guards anyway — a file with a NUL in its first 8 KB is one line saying it is binary, and one past about a megabyte or 20,000 lines is its size and a line saying it is too large to show — but a list of files it can only refuse is not much of a list. `mdrev-cli conform --path src/app.ts` checks a host on a code path as it does on a document.

To see it on the sample, add `--code-files`: it lists every text file in the checkout, opens any file by its path, and its gallery (`--modes`) gains a *Source code* mount. It runs a private host of its own, because the switch is for trying this and for the build's own checks; the `mdrev` application shows Markdown and nothing else.

## 6. Notes, through mdrev-cli

Notes are mdrev's, not yours: they live in mdrev's **sidecar** — `<checkout>/.mdrev/annotations/<path-to-doc>.md.jsonl`, one JSON record per line — and `mdrev-cli` writes them. Your annotation routes are thin: run the command, relay its output, map its exit code. That is the reason there is one implementation of the record, the revision resolution and the content snapshot, and nothing for a second one to drift from.

Install the `mdrev-embed` tree on the machine that runs your server (§1, *Getting it*), with node on the path, and run `mdrev-cli` from it by its full path. Every call takes `--root <checkout>`. `--author <who>` is optional: a host with more than one reader passes the session's user so the note says who filed it; without it a note is by the server's user, which is fine for a single-user host (`mdrev-v2` does that).

| Your route | Run | stdin | stdout |
|---|---|---|---|
| `GET /annotations` | `mdrev-cli notes list --path P --all --records --root R` | — | `[note]` — return it as it is; without `--records` every note is judged against the file first, which the viewer does not use and which takes seconds on a busy document |
| `POST /annotations` | `mdrev-cli notes add --path P --root R --author U` | the request body: `{body, anchor, type?, saveId?}` — `saveId` names the Save, so one sent again after a lost answer is answered with the note already filed; a note on the whole document adds `whole: true`, and maybe `session`; its `anchor` may be left out, and the CLI replaces it | the stored note, with `id`, `rev`, `blob`, `created`, and the anchor placed |
| `POST …/{id}/replies` | `mdrev-cli notes reply ID --body "…" --root R --author U`, with `--save-id K` when the body carries `saveId`, so a reply sent again is written once | — | the note |
| `PATCH …/{id}` `{status: "resolved"}` | `mdrev-cli notes resolve ID --note "…" --force --root R --author U` | — | the note, with `resolvedBy` |
| `PATCH …/{id}` `{status: "wontfix"}` | `mdrev-cli notes wontfix ID --note "…" --force …` | — | the note |
| `PATCH …/{id}` `{status: "open"}` | `mdrev-cli notes reopen ID …` | — | the note |
| `DELETE …/{id}` | `mdrev-cli notes delete ID --root R` | — | `{deleted, path}` |

`--force` is there because a command run from your server, with no terminal, is taken for an agent's, and an agent's close of a note its person has replied to, reopened with words or edited since it last listed it is refused (exit 1), so that it acts on those words first. Your reader is closing a note they see whole in your page, so pass it.

One verb has no route, because it is housekeeping rather than a reader's action: `mdrev-cli notes follow-renames [--path P] [--from OLD --to NEW] --root R` moves each note whose document was renamed into that document's sidecar (notes are read across a rename without it; this is for keeping the records where the documents are), and `--from OLD --to NEW` says two names are one document when git could not pair them.

Exit codes: **0** done, **1** a bad request (message on stderr, prefixed `mdrev-cli: `), **2** no such note or document. Map them to 200/201, 400, 404. The sketch below, in Rust, is the whole of a route; `example/server.ts` has the same in TypeScript.

```rust
// POST {prefix}/annotations?path=…   (Rust, std only, illustrative)
let out = Command::new("/opt/mdrev/mdrev-cli")   // wherever you keep the tree (§1, Getting it)
    .args(["notes", "add", "--path", &path, "--root", &checkout, "--author", &session.user])
    .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
    .spawn()?;
out.stdin.as_ref().unwrap().write_all(request_body)?;
let done = out.wait_with_output()?;
match done.status.code() {
    Some(0) => (201, "application/json", done.stdout),
    Some(2) => (404, "application/json", error_json(&done.stderr)),
    _       => (400, "application/json", error_json(&done.stderr)),
}
```

What `add` does with the record it is given: resolves the revision the document is at (`rev`), writes a content snapshot of the document into the git object store (`blob`, so the note can be mapped *exactly* through later edits rather than searched for), locates the anchor in the source and records its offsets, mints an `id`, appends the line. The viewer sends a full anchor; a route of your own, or an agent, may send a quote alone:

```bash
echo '{"body": "tighten this", "anchor": {"exact": "small corpus"}}' \
  | mdrev-cli notes add --path README.md --root ~/src/your-docs --author reviewer@example
```

```json
{
  "author": "reviewer@example", "status": "open", "type": "comment", "body": "tighten this",
  "anchor": {
    "exact": "small corpus", "start": 15, "end": 27,
    "prefix": "# Your docs\n\nA ", "suffix": " to try mdrev on. The setup guid", "trail": [], "space": "source"
  },
  "rev": "24d4995784b54a61bd008397f514e1889c5a7163",
  "blob": "0c1f4b2e6a6f0d9f4a5b1e6c2d3a4b5c6d7e8f90",
  "path": "README.md", "id": "ann-mtktuosa-cucu", "created": "2026-09-03T00:52:10.085Z"
}
```

`start` and `end` are offsets into the Markdown source; `prefix` and `suffix` are the 32 characters around the quote; `trail` is the heading path when the filer knows it. A quote that occurs nowhere in the document is stored as given, and the viewer shows it in its off-page stack rather than beside text it cannot find.

Three things to decide:

- **Concurrency.** The CLI rewrites the sidecar on every change but create. Serialise the calls for one document — a mutex keyed by `path` in your process is enough — so two closes at the same instant cannot lose one another. Two *clones* are git's ordinary merge of a line-per-record file.
- **Whether notes travel.** mdrev writes a self-ignoring `.mdrev/.gitignore` beside the sidecars, because a local review is private. A host whose notes should be seen by mdrev on other machines **deletes that marker and commits `.mdrev/`** — that is the switch, and the file says so.
- **Permissions.** Who may file, close or delete whose note is yours, applied at the routes before the command runs; `mdrev-cli` enforces none.

Two more verbs for a host that would rather not read git itself: `mdrev-cli text --path P [--rev R]` and `mdrev-cli revisions --path P` answer `/text` and `/revisions` in the contract's shapes.

And one for a host whose page asks several of these at once. Opening a document, the viewer asks for its revisions, its notes and the review state in the same moment, and each command is a process start of its own, a few hundred milliseconds. `mdrev-cli batch` runs them in one process. Its stdin is a JSON list of command lines without the repository, which the batch's own line names once for all of them (`--root R`, or `--copy D --ref B --notes-dir N`, and `--state-dir`); an item that names its own is refused:

```sh
echo '[["revisions","--path","doc.md"],["notes","list","--path","doc.md","--all","--records","--viewer"],["review","status","--quick"]]' \
  | mdrev-cli batch --root ~/src/your-docs
```

Each item runs as it would alone, in order, and answers one line of JSON as soon as it is done: `{"i":0,"code":0,"out":"…","err":""}`, the item's place in the list, its exit code, and its stdout and stderr as strings. Parse `out` as you would the command's own answer, and answer that route while the rest still run. An item that fails (1, or 2 for no such document) has that as its answer, and the rest still run. It takes only these four read commands: `revisions`, `text`, `notes list` (without `--follow`) and `review status` (without `--fetch`). Each does in a batch exactly what it does alone, including what it already writes alone: a plain `notes list` by an agent still records what that agent has read, a listing in service mode still syncs, and `review status` still follows a review store that moved. A command that changes notes or the store runs alone, as before. The batch exits 0 when it ran the items, and 1, running none of them, when the batch itself is wrong: stdin that is not such a list, or an item it does not take. mdrev's own host waits a few milliseconds for reads that come together, runs them as one batch, and runs a read that comes alone as it always did.

## 7. Live reload

While an agent rewrites a document, the reader's redline follows it. Two ways to provide that, and the viewer takes whichever you offer:

- **Push.** `GET /events?path=` returns a `text/event-stream` and sends `event: change` (any data) when the document changes. `mdrev-v2` watches the directory — and, because a file watcher can go quiet (macOS's did, for eight seconds and more, on a loaded machine), also looks at the file every two seconds while a page is following it. A stream promises that changes arrive; back your signal the same way if it can fail silently.
- **Poll.** `GET /events` returns **204**. The viewer then re-fetches `/text?rev=current` every few seconds while its tab is visible, with `If-None-Match`; your `ETag` turns each poll into a 304.

Start with 204. Add the stream when you have a change signal to hand.

## 8. Security

Your documents are other people's. Five lines of defence, in the order they matter:

1. **Filtered HTML, on by default.** A document's raw HTML renders — `<details>`, `<kbd>`, `<img width>`, `<div align>` — and everything in it that executes does not: `<script>`, `<style>`, `<iframe>` and their contents are gone, every `on*` handler is stripped, and link and image URLs are held to `http`, `https`, `mailto` and relative paths (`javascript:` and `data:` are dropped). The parse is the platform's — `template.innerHTML` in a browser — because a hand-written tag stripper is where mutation XSS lives. A host whose authors it trusts sets `trustHtml: true`; don't unless you have a reason.
2. **A Content-Security-Policy on the page**, so that anything that slipped through could not run. This is the whole header the guest needs:

   ```text
   Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline';
     img-src 'self' data: blob: https: http:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'
   ```

   `script-src 'self'` is why the mount script in §4 is a file: no inline script runs under it. `style-src 'unsafe-inline'` is the one allowance — diagrams, formulas and highlighted code all write inline styles. `img-src` admits `https:` and `http:` because a document's pictures are often not on the host that serves the document, and refusing them shows the reader an empty box rather than a picture; `connect-src 'self'` still stands, so an image URL is the only outbound channel this page has. A host that would rather not fetch from anywhere sends a narrower `img-src` of its own — this policy is the sample host's, not the guest's requirement. `mdrev-v2` sends exactly this and renders diagrams, math and code under it with no violation. If you send a CSP today, merge these sources into it; if you send none, the guest needs nothing.
3. **A sandbox on every file `/asset` sends, but video and audio.** A document's pictures, and the files it links to, come from your origin, where your session lives, and a file in a repository is not always one its reader wrote. Drawn in the page through an `<img>`, an SVG runs nothing. Opened in a tab of its own — a link to it, or *Open image in new tab* — an SVG or an HTML file runs its scripts as your site, and can call every route your page can. Send every asset except a video or an audio file (below) with

   ```text
   Content-Security-Policy: sandbox
   ```

   and an opened file gets an origin of its own and no scripts, while an `<img>` draws exactly as before. Keep it on PDFs as well: Chrome's own PDF viewer opens a PDF sent with it, from the address bar and from a document's link alike. If you already send a policy with files, add `sandbox` to it.

   Leave it off video and audio (`video/*`, `audio/*`). The browser's player in that tab fetches the file again, and from a sandboxed page that fetch comes from another site: a `SameSite=Strict` session cookie stays behind, your route refuses the request, and the clip never plays. A player renders no markup, so nothing runs there. Send every asset with

   ```text
   X-Content-Type-Options: nosniff
   ```

   so a file is only ever what its type says: an HTML file named `.mp4` is a video the browser cannot play, never a page. `mdrev-v2` sends both from one function, `sendAsset()`.
4. **Your session, on every request.** The viewer fetches with `credentials: 'same-origin'`, so a cookie your page already has is sent without being told, including on the event stream. It puts nothing in a URL beyond `path`, `rev`, `blob`, `cap`, `root`, `node`, `from`, `to`, `since` and note ids — no token of yours can leak through a request it makes. If your session arrives as a key in the page URL, rewrite it into a cookie *before* serving the page that mounts the viewer, so the first fetch already carries it.
5. **Capabilities, if a path is not the same as permission.** A session says the reader may ask. It says nothing about what they may NAME, and your `path` parameter is a name they choose. If that gap matters — and it does the moment one reader's documents are not every reader's — mint a capability per document and require it:

   ```js
   mountMdrev(el, {contract: '/docs/api/mdrev', path, cap: capabilityFor(user, path)});
   ```

   The viewer then sends `&cap=…` on every route about that document, and asks `POST {contract}/resolve` for anything the document points at — one round trip per render, or one more call per 500 distinct references past that, with the referring document named, so your answer can depend on where the reference came from. A path you will not mint for comes back `null`, and the viewer draws that image or link as refused instead of requesting it. [contract.md](contract.md) has the shapes.

   Said plainly, because it is easy to oversell: this does not stop a reader from asking your page for a document. It stops the VIEWER — and anything running alongside it in that page — from naming a file you did not offer. What makes that worth having is where the check lands: one place, per reference, where your own permissions already live.

Diagrams render with mermaid at `securityLevel: 'strict'`, formulas with KaTeX at `trust: false`, both in the reader's browser from text you served — the same trust boundary as the Markdown.

**The sample, worked through.** `mdrev-v2` has no sessions, so it stands in for one: it listens on the loopback interface only, refuses any `Host` but its own (which closes DNS rebinding), and answers only a request carrying its key — a random secret kept at `~/.mdrev/token`, mode 0600, so another account on the same machine cannot read it. The address it prints carries a **one-time code** derived from that key, good for ten minutes and spent on first open, because a printed address ends up in shell history and in screenshots; the page turns it into a `SameSite=Strict` cookie and drops it from the address bar. A command line sends the key itself as `x-mdrev-token`.

On top of that it does the capability half in about forty lines, and that part is not a stand-in — it is the pattern:

- The page mints for the document it serves: a document in the repository it serves, tracked or not, which is the collection the reader opened. A file that is not a document — an image, a PDF, an untracked key sitting in the directory — is never offered by the page or the rail (a `--code-files` host lists source files too, by its own choice).
- `POST /resolve` mints only for what a held document really links to. The host renders the document itself, with the engine the viewer uses, and checks each target against its links: the working text, an editing session's latest text, and the revisions the viewer says it draws (`from.revs`). So an untracked key the document does not link to is refused, however the page names it, and so is a picture from outside the repository.
- A link out of the repository is followed only up to the reader's ceiling. The page mounts with `linksOut: true`, so the viewer sends such a link as `../…`, and the host answers it with an address of its own only when the file it leads to, where it really is, lies under the reader's `allow` in `~/.mdrev/roots.json`, or, with no `allow`, in a repository already opened. The address opens the file's own repository, as `mdrev <that file>` does; answering opens nothing, and only the reader's click on it does: a top-level navigation, never a picture or a fetch carrying a capability the page holds.
- The root is a whole repository: `--root <dir>` serves the checkout `<dir>` is in, as opening any file in it does. `--allow <dir>` puts a floor under the whole chain: repeatable, relative to `--root` as given, and no sequence of references can end up outside it however a document spells the path.

Together they are the answer to "what can a reader of one document reach": that document, what it points at, a link out as far as the reader's own ceiling and only on a click, and nothing outside the boundary. Swap the boundary check for your own permissions and you have the same thing for real users.

## 9. Check it

```bash
mdrev-cli conform --url https://docs.example/docs/api/mdrev --path guides/setup.md \
  --root /srv/docs --header "Cookie: session=…"
```

It exercises every route and every shape, the refusals, and the round trip: files a note through your routes, finds it in the sidecar with the same code `mdrev --notes` uses, closes it, deletes it. The checks:

```text
✓ GET /revisions — 2 revisions, newest first
✓ GET /text?rev=current — 324 chars
✓ GET /text?rev=<oldest> — 217 chars
✓ GET /text for a missing document — 404
✓ GET /text refuses a path that escapes the root — 404
✓ GET /asset — text/plain; charset=utf-8
– GET /changed — not offered: the viewer shows no changed-files rail
– GET /recents — not offered: the viewer shows no switcher of recent documents
– GET /stat — not offered: the viewer shows no time beside the name
– GET /documents — not offered: the viewer shows no switcher
✓ GET /events — 204: the viewer polls
✓ GET /annotations — 0 notes
✓ POST /annotations — ann-mtktuosa-cucu at rev 24d4995, with a snapshot blob
✓ rev is a git commit — 24d4995784b54a61bd008397f514e1889c5a7163
✓ GET /annotations lists the new note
✓ the note is in the sidecar mdrev reads — state exact
✓ PATCH /annotations/{id} — resolved
✓ DELETE /annotations/{id} — back to 0 notes

conforms (4 optional parts skipped)
```

That is a host that answered the six required routes and nothing else — the
smallest thing that conforms. Build the optional ones and those four dashes
become ticks, which is what `mdrev-v2` scores. A host that gates reads answers
**403** where this one answers 404, and the runner takes either: a refusal is a
refusal.

Optional parts you lack are reported as skipped (`–`), never as failures; `--json` gives the same list as data; exit 0 conforms. `--root` names the checkout your host serves so the runner can read the sidecar directly — run it on the host's machine, or against a mount of the same checkout; without `--root` that one check is skipped. Run it in CI against a staging host: it takes a second.

## 10. Reading the sample

`example/` is `mdrev-v2` as source, deliberately small, and organised the way this guide is:

- `server.ts` — `createHost()`: the static files, then the contract route by route. `inside()` is the path guard; `mdrev()` is how a command line is run and its exit code read; the `annotations` block is §6 in forty lines; `subscribe()` is the push half of §7; `CSP` and `sendAsset()` are §8.
- `page.ts` — the page, and `HOST_SCRIPT`, the mount of §4 as the file the policy requires. **Do not copy this one's layout.** It had a header, a file list and a column, which is what a host looks like and what this guide showed you; then `mdrev` began dispatching to this host by default, and chrome announcing itself as a sample became a lie about what the reader was looking at. So it is now the mount and nothing else. What to take from it is the *mount*: the element that carries `data-path`, `data-cap` and `data-contract`, the range read from the address rather than hardcoded, and `onNavigate` writing it back so a reload and a shared link land where the reader was. Put those inside whatever chrome your application already has.
- `bin.ts` — the command line. Note `defaultCli()`: the sample runs the `mdrev-cli` beside it, which is the layout this release ships.
- `roots.ts` — which folders this host will serve, and the file it keeps them in. This is the sample standing in for the permissions your application already has (§8): `allow` is a ceiling a reader sets, `opened` is the working set that grows as they open documents, and a path is servable only when it is inside both.
- `daemon.ts` — how one background host is found, started and stopped, so that every later `mdrev-v2 <file>` is a browser tab on the server already running. Nothing here is about the contract; it is the sample being an application.

It is written for a git checkout because that is what this repository reviews its own documents with; the shape carries to any store. `mdrev-v2` is also the mdrev application rather than a demonstration of one — `mdrev` opens it, and the viewer it replaced is retired — which is why the sample is a host you can read, and why its page stopped looking like a sample.

## 11. Upgrading, and what stays stable

- Upgrade the **bundle and `mdrev-cli` together**, from one release, and the embedding SDK with them where you use it. The first two share the note record and the anchor format; a mismatch shows as notes that place by search instead of exactly, not as breakage. The SDK's version is the release's, in `embed-sdk/package.json`; it is experimental, so its options may change in any release, and its `README.md` says what they are. With Homebrew that is one command, `brew upgrade tanghong123/tap/mdrev`, since all of it is one keg; with the tarball, unpack the new version beside the old and switch your static files and your `mdrev-cli` path in the same deploy.
- The **sidecar is append-and-rewrite JSON lines** and has only gained fields. Notes filed by an earlier version keep working; a record a newer version writes carries fields an older reader ignores.
- The **contract** is versioned with this guide. Routes are added, not changed; a host that passes `conform` today passes it after an upgrade until the runner says otherwise, and the runner is the definition.
- The **edge lengths**, `--mdrev-edge-left`, `-right`, `-top` and `-bottom` (§4, **Edges**), are stable like the theme tokens: their names and their `0px` default stay.
- The two entries, `mdrev.js` and `mdrev.css`, are not content-hashed; version their URL prefix or give them a short cache life.

Numbers, so that expectations are set: in a current Chrome the redline of a 100 KB document appears in about a tenth of a second, a 400 KB one in under half a second, once per range change, with the page usable meanwhile; a plain read is a few milliseconds per 10 KB. Range blame — which revision introduced each change — costs one `/text` per revision in the range, cached in the page; for the usual range, the newest change, that is two.
