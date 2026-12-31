# The Document Contract

*mdrev · reference · 2026-09-02 · the routes a host implements to carry mdrev's guest*

A host application that serves Markdown over HTTP can carry mdrev inside its own pages by serving the guest bundle as static files and answering the routes below under a prefix of its choosing. Everything else — the redline, anchors, diagrams, math, highlighting — happens in the reader's browser. The design and its reasons are in [embedding.md](embedding.md); this page is only what to build, and `mdrev-cli conform` checks it.

Two things to hold on to. **Texts and revisions come from the host's own store**, however it keeps them, in whatever language it is written in. **Notes are mdrev's**: they live in mdrev's sidecar in the checkout — or, for a host that keeps no checkout, in a per-person tree of the host's own (below) — and the host writes them by calling `mdrev-cli` rather than by reimplementing the format, so that a note filed in the host's page is a note in `mdrev` on any clone that carries the file.

## What needs a checkout, and what does not

The two halves of this contract do not ask the same thing of a host, and the
difference is worth knowing before you build.

**Reading is store-agnostic.** `/text`, `/revisions`, `/asset`, `/changed`,
`/recent-changes`, `/recents`, `/stat`, `/documents` and `/events` want two texts, an opaque
revision id, and a list or two. A host can answer every one of them out of a
database with no files and no git in sight — the redline, the anchors, the
diagrams, the maths and the highlighting all happen in the reader's browser
either way. Nothing below is asking for a filesystem; where the text below
says `git …`, it is showing how a checkout answers, not what an answer must
be.

**Reviewing is written in git's terms, today.** A note records the revision it
was taken on and a snapshot of the text it saw, and it is placed on a later
version by diffing from that snapshot. So `/annotations` and `/snapshot` mean
what they mean because of the store underneath: `rev` must be a commit id for
notes to travel, the snapshot is a blob, and a host stores notes by calling
`mdrev-cli` against a checkout rather than reimplementing the record, so that
one format stays one format.

A host with no checkout is not shut out. Answer `GET /annotations` with `[]`
and refuse the writes, and the reader gets the document, its history, its
redline and every list — everything except notes. That is a real and useful
viewer, and it is what most embedders will want first. Refuse them with `404`,
`405` or `501`, which `mdrev-cli conform` reads as a host that keeps no notes;
it reports any other answer as a failure, a `403` among them, since that says
this session may not write.

**Or keep notes without a checkout.** A host that serves a bare copy of a
repository rather than a checkout — a team's service, one copy per repository,
read at the branch a page shows — reads it with `mdrev-cli … --copy DIR --ref
BRANCH`, and keeps each person's notes in a tree of its own with `--notes-dir
DIR`: the same verbs, the same record format, in a directory the host chooses
per person, never inside the copy. A host serving several branches of one
repository says which in its prefix, so no route needs a parameter the contract
lacks. Such a host can also take a person's changes from a computer of theirs:
`mdrev-cli notes apply --notes-dir DIR` applies note operations (an add, a
reply, a status, an edit, a delete), each with an id of its own, in order and
each once.

## A document is (collection, path), and a reader moves without a page load

Every route below takes an optional `root`, and a host that holds more than one
folder must send it: a path stops identifying a document as soon as two
projects each have a README.md. That much has always been here. What was not
written down, and what cost three bugs on 2026-09-10, is the LIFETIME that goes
with it.

The reader moves between collections **without a page load** — the host calls
`mountMdrev(…).open(path, range, {root, cap})` and the viewer re-renders in
place, which is the point: their scroll, their open notes and the tree's
expanded branches all survive. So a fact the host states about a collection
must not outlive that move, and the viewer's mount options are split by
lifetime to say which is which:

| | | |
|---|---|---|
| **Host facts** | `contract`, `credentials`, `trustHtml` | true of the application; survive every move |
| **Collection facts** | `root`, `isGit`, `caps`, `review`, `annotate` | true of ONE folder; **replaced** on every move, never inherited |
| **Opening facts** | `path`, `range`, `rangeAsked`, `note` | `path` and `range` are set at mount and **replaced** by `open()`; `rangeAsked` and `note` are read once, at mount, and never again |

`rangeAsked` is the third lifetime, and the only one worth a paragraph. mdrev
remembers the mode each document was last read in, and that memory outranks the
range a page opens with — which is right for a reload, a bookmark or a shared
link, and wrong for a range the reader named a second ago. `mdrev doc.md
--last 1` came up clean for anyone who had last left that document clean, headed
AS OF with the redline control unlit, and read as "nothing changed". The viewer
cannot tell those apart, because both reach it as nothing but a range. So the
host says which it has: set `rangeAsked` when the reader has just asked for this
range in so many words — a command line, a "what changed since Tuesday" control
— and leave it alone for a page that is merely showing a range it was holding.
It is read once, at mount; a move to another document goes back to that
document's own preference. mdrev's own command lines write `asked=1` into the
address for exactly this, and never write it back, so the claim belongs to the
command that made it and to nothing after.

`isGit` is the one that bit. A file opened outside a checkout mounted with
`isGit: false`; the reader walked into a repository through the switcher; the
client for the new collection was built by spreading the old options, so it
carried `false`, and the redline switch, the range picker and the changed rail
stayed gone for the life of the page while the title followed the document
perfectly. State a collection fact for the collection being MOVED TO, or state
none and let the viewer ask.

`review` and `annotate` are the host's LEAVE, and each is a ceiling, never a
floor: `effective.review = review ≠ false ∧ served revisions ∧ isGit`, and
`effective.annotate = annotate ≠ false ∧ the notes route answers` — and a refusal is whole: `annotate: false` draws no notes and never asks the annotation routes, and neither refusal reserves the room the thing would have taken. `isGit` is
the fact; `review` is the choice — a host with no checkout says `isGit: false`
and needs no `review`; a host WITH a checkout that does not want redlines on a
page says `review: false`, which is the one power the routes cannot express.
Declaring a part the routes cannot serve gets nothing. Left out, both are
discovered, exactly as today; a host that says nothing is unchanged. And they
are collection facts for the same reason `isGit` is: say them for the
collection being moved to, or say none. mdrev's own host, mdrev-v2, declares
both, and is the worked example.

For a host writing against this contract the rule is short: **anything you tell
the viewer about a folder, tell it again when the reader changes folder.**

## A path that is not Markdown is source code

A host may send any text file, not only Markdown. The
viewer decides what each one is **by its path, and by nothing else** — it
neither asks the host nor looks at the content: a path ending `.md`,
`.markdown`, `.mdown` or `.mkd` is a document, rendered as it always was, and
any other path is source code. A code file is shown only as source: the
unified line diff of the range in redline, the file at the range's newer
revision in clean, its lines numbered, coloured by its language, and a line
changed in place marked word by word. The viewer files no notes on it and asks
the annotation routes nothing about it; notes on the documents beside it work
as before.

Nothing else changes for a host. `/text` answers a code path exactly as it
answers a document's — the file's text — and `/revisions`, renames, live
reload and capabilities are the same for both. The lists the host answers —
`/documents`, `/tree`, `/changed`, `/recent-changes`, `/recents` — may carry
any text path; which ones is the host's choice, and a host that lists only
Markdown has the viewer it always had. **Leave binary files out** of them. The
viewer guards anyway: a file with a NUL byte in its first 8 KB is shown as one
line saying it is binary, and one past about a megabyte or 20,000 lines on
either side of the range as its size and a line saying it is too large to show
here — but a list of files the viewer can only refuse is not much of a list.
`mdrev-cli conform --path` takes a code path as readily as a document's.

## The host's own keys, in the viewer's list of keys

The viewer's `?` opens a list of the keys it answers. The page around the
viewer is the host's, and so are the keys that page answers: a tab strip's
search, a command palette, a key that closes the tab. The viewer cannot see
them, so a host that wants its keys in the list names them in one optional
mount option, `shortcuts`, an array of rows:

```ts
shortcuts?: Array<{
  mac: string[];        // the keys as a Mac reader presses them: ['⌘K', '/']
  other?: string[];     // the same keys off a Mac: ['Ctrl+K', '/']; left out, `mac`
  what: {en: string; 'zh-Hans'?: string};  // what they do; left out, English
}>
```

Each string in `mac` or `other` is drawn as one key, as text, never as markup.
The viewer picks `mac` or `other` by the reader's computer, and `what` in the
language its own words are in (the `locale` option, the reader's choice, or the
browser's). The rows are drawn in a group of their own, after the viewer's
rows. A row without keys or without `what.en` is left out. List only keys your
page really answers where the viewer is mounted: the viewer does not check
them, and a row for a key that does nothing is the thing this option exists to
avoid. It is a host fact, read at mount: it survives every move between
documents and collections. Left out, the list has no host rows, as before.

The viewer's own rows follow the mount too. With `annotate: false` it lists
none of the notes layer's keys (`a`, `j`, `k`, `c`, `q`), which nothing
answers there; with `review: false`, none of history's (`n` and `p`, which step
a redline's changes, and the range keys `[` `]` `{` `}`). Both are read for the
collection on screen, as the options themselves are.

mdrev-v2 is the worked example: inside its tab strip it lists `⌘⇧K` (Ctrl+Shift+K
off a Mac), the strip's search of the open tabs, and a page with no strip
around it lists nothing.

## People's pictures

A host that has pictures of the people who write notes can show them beside
their names, in one optional mount option, `personPicture`:

```ts
personPicture?: (who: {email?: string; name?: string}) => string | null
```

The viewer calls it with a person as it knows them: `email`, the address the
record names them by (a shared thread's owner, a reply's `email`, or an
author that is an address), and `name`, the name it shows, either or both.
Answer an image address, which the page's own content policy must allow, or
`null` for none. An empty string, anything that is not a string, or a throw
counts as `null`. The viewer then draws a small circle before the name of each
person who wrote something: a note card's opening entry, its replies and the
line that closed it, the list of notes on one line, the dense list, and the
rows of the @ picker. The circle holds the picture, loaded lazily with an
empty `alt` (the name beside it is what is read), or the person's initials
where you answered `null` or the image did not load. An agent's entry gets
no circle, and neither does a name with nobody behind it: who resolved a
shared thread, the author in blame and in the history list.

The circle sits within the line it is drawn in and never makes that line
taller. Its width can still wrap a line that was already full, such as a
reply's heading in Chinese, and that card is then a line taller. Nothing the
viewer places moves. The function is called as the viewer draws, so answer
at once, from what you hold, and leave the image to the browser: a host that
wants to check who may see whose picture does it in the route that serves
the image, which is the host's. It is a host fact, read at mount. Left out,
there are no circles, no image is asked for, and the page is exactly as
before. mdrev-v2 passes none; the team service passes one that points at
its own route for its people's pictures.

## A star for the document

A host that keeps a reader's favourites can let them star the document they
are reading, to come back to, in one optional mount option, `star`:

```ts
star?: {
  isStarred(doc: {path: string; root?: string}): Promise<boolean>;
  setStarred(doc: {path: string; root?: string}, on: boolean): Promise<void>;
  subscribe?(changed: () => void): () => void;
}
```

The viewer then draws a star right after the document's name in its top
bar, a real button: an outline, filled once the document is starred, with
`aria-pressed` and a label that says what a press does ("Add to favourites",
"Remove from favourites", in the viewer's language). `doc` is the document on
screen: its `path`, and `root`, the collection's name as you gave it (the
`root` option, or `open`'s `other.root`), left out where you gave none.
The `doc` passed to `isStarred` and `setStarred` carries no branch; a host
that keeps favourites per branch must supply that distinction itself.

- **Asking.** The viewer calls `isStarred` at mount, at every move to another
  document, when the page becomes visible again (another browser tab), and
  whenever you call the `changed` function `subscribe` was given: call it when
  the answer may have changed somewhere the viewer cannot see, such as a star
  pressed elsewhere on your page or the viewer's pane brought to the front
  again, and return a function that stops it. Each answer is tied to the
  document it was asked for: one that arrives after the reader moved on is
  dropped. Moving focus into the viewer alone does not ask again.
  A rejection leaves the star as it was. Until the first answer the
  star is drawn dim, and a press only asks again, so a first ask that failed
  does not leave a star that cannot be pressed.
- **Pressing.** A press turns the star at once and calls `setStarred`.
  Resolve when it is done; reject when it is not, and the viewer puts the star
  back as it was and says briefly that it could not. A press while one is in
  flight does nothing.
- **Room.** The star is a piece of the bar like any other, drawn from the
  first render, so its width counts: the bar measures itself with it and folds
  for it as for any other piece. So a bar with a star may take the next fold
  where the same bar without one would not; it never cuts the document's name
  from the first fold on. The star does not print.

The list is yours: the viewer keeps no favourites and shows none. It is a
host fact, read at mount. Left out, there is no star, nothing is asked, and
the bar is exactly as before. mdrev-v2 passes none; the team service passes
one backed by the reader's favourites there.

## The routes

All under one prefix, say `/docs/api/mdrev`. Every request carries the host's own session (`credentials: 'same-origin'`), and the host decides what a session may read and write; mdrev never sees a filesystem. Errors are JSON `{"error": "…"}` with the status that fits: 400 for a bad request, 403 for a session that may not, 404 for a document or note that is not there, and 500 for one the host cannot read now. A host whose storage stops answering should say so rather than hold the request. `mdrev-v2` answers 500 `"<folder> is not answering: …"` on these routes while a collection's reads have not returned within 2 s, until they do (#s1231): the page and `pages/open` for a document, `text` of the file as it stands, `stat`, `asset`, a plain folder's `tree` and `documents`, `reveal`, and opening an editing session. Nothing else is promised. A plain folder's `recent-changes`, asked with no document or one at its top, says `skipped`. `events` and the list of collections answer without it, and `resolve` gives null for a target it cannot look at. What it asks Git or `mdrev-cli` for is not covered, and for a document in a subfolder may answer 500 first. An editing session already open takes a push and holds its write, its state saying why, and a save or a page leaving answers with that state. A picture pasted into it is answered 500 "is not answering" too, and is not saved. A paste whose own write was under way when the collection stopped answering may still leave its `.assets/` folder, or the picture in it, on the disk; the editing commit does not add it.

A host may answer **504** when a Git or mdrev-cli run it asked for did not answer within the bound that run was given: the run is ended and the error says so in its words (`git did not answer within …`, `mdrev-cli did not answer within …`), which the page shows as the host not answering, rather than holding the request with no answer (#s3435, #s2834). The bound is the run's own (#s3526): a question about which checkout a folder is in is a short probe, a local read has the host's read bound, and a command that reaches the network is given one above what `mdrev-cli` allows itself, so a slow but normal push is not ended. Reads asked together run as one `mdrev-cli batch`, and each item in it is answered within its own bound, so a local read is not held for a network command's.

A **401** is a page the host no longer knows. `mdrev-v2` marks its own pages with `<meta name="mdrev-sign-in" content="key">` (this machine's pages) or `content="phone"` (a paired phone's), and on a page so marked the viewer then says it is signed out and what signs it in again (#s789). The mark is internal to `mdrev-v2` and not part of this contract: an embedding host should not set it, since its 401 means whatever its own sign-in means, and without the mark the viewer adds no notice of its own.

### Capabilities — optional, and the shape of "may not"

A host may require that every route about a document carry a **`cap`**: an opaque string it minted for that path and can check. The viewer then cannot name a document it was not given one for, which is the point — a session says the reader may ask, a capability says what they may ask about.

Three pieces, and a host that wants none of this can ignore all three:

- The host mints one for the document it decides to serve and passes it to `mountMdrev` as `cap` (§4 of the [guide](embedding-guide.md)).
- The viewer sends it as `&cap=…` on every route about that document — `text`, `revisions`, `asset`, `snapshot`, `stat`, `edit-offer`, `events`, `annotations` and the note routes.
- Anything the document points at is asked for through `POST {prefix}/resolve`, below, because only the viewer knows what a document references and only the host knows what this reader may have.

A path with no capability, or the wrong one, is **403** — including a path that does not exist, since "you were not offered that" is the truthful answer either way and telling the two apart is how a caller maps a disk. `mdrev-cli conform --cap …` checks a host this way.

### `POST {prefix}/resolve` — required only with capabilities

```json
{"from": {"path": "docs/a.md", "cap": "…", "revs": ["4f2a9c1", "b81e07d"]}, "targets": ["docs/pic.png", "shared/b.md"]}
→ {"caps": ["…", null]}
```

The viewer has parsed a document it holds and found what that document points at; the host says which of those this reader may have, in order, `null` for each refusal. `targets` are already root-relative, resolved against the referring document. A refused reference is drawn as refused and never requested; a capability that comes back is also what opens that path as a document, so following a link needs no second conversation. Refuse the whole call with 403 if `from` is not held.

A call that gets no answer, or a 5xx, 408 or 429, is no refusal: the viewer draws what it asked about as refused for the moment and asks again, after half a second and then after twice as long each time, for about a minute, and at once when it hears that the host is back. A picture whose bytes did not come from `asset` is asked for again in the same way, one at a time. A 4xx other than those two is your answer, and is not asked about again (#s8425).

**No target leaves the collection, unless you ask for links that do.** A reference that climbs above the collection's top (`../x.md` from a document at the top) is drawn as refused by the viewer itself and never sent: it used to be folded at the top and asked for as `x.md`, which opened the wrong file. So a host that mounts the viewer as before never receives a target with a `..` segment or a leading `/`, and may refuse one outright.

**Links out of the collection, for a host that asks (optional).** Mount with `linksOut: true` and the viewer sends you a LINK (`a href`, never a picture) that climbs out, as the path from the collection's top that keeps its climb: one leading run of `../`, then plain names, however the document spelled it (`../../other/x.md` from `docs/a.md` is `../other/x.md`; a link whose path cannot be said that way stays refused). Answer such a target with an address you built, or `null`:

```json
{"from": {"path": "docs/a.md", "cap": "…"}, "targets": ["docs/pic.png", "../other/README.md", "../other/report.pdf"]}
→ {"caps": ["…", {"href": "/?root=%2Fsrc%2Fother&path=README.md&cap=…"}, {"url": "/api/mdrev/asset?root=%2Fsrc%2Fother&path=report.pdf&cap=…"}]}
```

`{href}` is a page of yours showing a document, `{url}` a file. The viewer puts either on the link as it is, with the fragment the author wrote after it, and opens it as a new page when the reader clicks; it takes nothing else from it, keeps no capability from it, and never learns what folder it names. A path on your host (`/…`) or an `http(s)` address; anything else is drawn as refused. A picture whose path climbs out is never sent, on any host, so a document's author does not decide what loads from the reader's disk; one answer per path, so a path both linked and drawn as a picture gets one answer, used for the link alone. A capability string as the answer for a `../` target is a refusal. A host that never sets the flag is unaffected, and so is one that gates nothing (mounts the viewer with no `cap` or `caps`): with no capability to ask `/resolve` about, it is never sent a `../` target, flag or not, and every reference that climbs out stays refused there.

**What mdrev-v2 answers to a link out.** It sets the flag. It answers a `../` target only when the document links to it (in the texts above), and the file it leads to, judged where it really is, lies under the reader's ceiling: with no `allow` in `~/.mdrev/roots.json`, a repository the reader has already opened; with one, anywhere under it. The answer names the file's own repository, as `mdrev <that file>` would open it: `{href}` for a document, `{url}` for any other file. Answering opens nothing: following the address opens that repository, when it is under the reader's `allow` and not open yet. Following means a top-level navigation, the reader's click: a picture or a fetch carrying a capability the page holds opens nothing, so a repository the reader removed stays removed. Never into a `.git` or a `.mdrev`, never a picture, and every refusal looks alike, whether or not the file is there. A host started with `--allow` answers none.

**One exception: a link into a place macOS asks about, before anybody has opened something there.** macOS asks its person before a program reads Downloads, Documents, Desktop, a cloud drive or another volume, so mdrev-v2 does not look there for a link nobody has followed. It answers by the names alone: a target in such a place, or one that a symbolic link leads into it, gets an address where the ceiling covers that place, whether or not a file is there, and the address names the opened folder that holds it, or else the `allow` entry that does, not the file's own repository. It says nothing about the disk, and it opens nothing without its own capability. Following it opens the place, and any other the ceiling covers that the file leads on into, and the file is then judged as above, where it really is, and shown in its own repository. Where there is no file to show, no folder is opened, there or anywhere else.

**`from.revs` is optional.** It names the commits the viewer is drawing the document at: a redline's two sides, or the one revision on screen, at most two. A host that checks targets against the document's text reads those texts too, so a link or picture in the older side of a redline (struck) is answered; a host that does not may ignore it. mdrev-v2 answers a call naming more than two with 400, and ignores a value that names no commit at which it can read the document.

**`images` is optional.** It names the subset of `targets` drawn as embedded images (`<img>`), which a host backed by a remote repository may prefetch together while keeping ordinary links on demand; hosts that do not prefetch ignore it.

**What mdrev-v2 answers.** It does not take the viewer's word for what the document points at: it renders the document itself, with the same engine and the same rules the viewer uses, and answers only targets the document links to (`a[href]`, `img[src]`, raw HTML included) in its working text, the latest text an editing session holds, or a revision `from.revs` names. Any other target is `null`, a document included: a document reached from the rail, the document list, recents or the changed files carries its own capability. Every refusal looks alike, whether or not the path exists. The team service mints for any path on the branch, which its reader may read whole.

A host may cap how many `targets` one call names, at no fewer than 500, the most the viewer names in one call; mdrev-v2 and the team service take 500, and answer a call past that with 400, whole. The viewer names each path once and asks in calls of at most 500, one after another. A call that fails ends the asking: its references and every later call's are drawn as refused, and the calls before it keep their answers.

### `GET {prefix}/text?path=&rev=`

The file's text, as `text/plain; charset=utf-8` — a document's Markdown, or, for a host that offers them, a source file's code ([above](#a-path-that-is-not-markdown-is-source-code)). The viewer reads it as UTF-8, and a file that is not decodes with replacement characters rather than failing. `rev` is a revision id the host issued through `/revisions`, or `current` for the document as it stands. A `path` that names nothing at that revision is 404; a `path` that tries to leave the host's document root (`../`) is refused. Send an `ETag` if you can: a viewer without push polls this route with `If-None-Match`, and a `304` costs nothing.

### `GET {prefix}/revisions?path=`

The revisions that touched the document, **newest first**, as a JSON array:

```json
[{"rev": "e74f9c7…", "date": "2026-09-02T10:32:34-07:00", "author": "Hong Tang", "subject": "mdrev-bundle: a build script…", "path": "docs/embedding.md", "body": "dist-release/mdrev-bundle-<version>.tar.gz — …"}]
```

`rev` is an opaque string to the viewer but **must be the git commit id** when the host wants its notes shared with the mdrev application, because a note records the revision it was taken on. `date` is ISO 8601 as a browser reads it: `2026-12-26T09:00:00Z`, or with the offset written `+08:00`. `body`, the full commit message, is optional and shows in the blame detail. An empty array means the document has no history; the viewer is then a reader with notes.

`path` is the name the document had at that revision. A host that follows renames lists the revisions of the *document* — under every name it has had — and its `/text` reads a revision under the name listed for it; `mdrev-cli revisions --path P` answers exactly this, and `mdrev-cli text --path P --rev R` reads a revision the same way. A host that lists the history of the *name* omits `path`, and its readers lose the history and the notes across a rename.

**With no `path`, the COLLECTION's own revisions** — optional, and the viewer
degrades without it. Like `/changed` it is a range question rather than a
document's, so it carries no `cap`; a path still needs the capability that
opens it. `body` is not wanted here — this listing is arithmetic, not reading —
and a host may bound how far back it goes.

What it answers is **whether this collection has any history at all**, which is
the one thing the per-document call cannot say: an empty array there means
"nothing has touched this document", and that is true both of a folder with no
history and of a draft nobody has committed yet inside a checkout. The viewer
asks this when it needs to tell those apart — a host that answers `[]` or does
not answer is taken at its word, and the reader gets a viewer with no history
controls, which is the honest reading of two empty answers.

(It measured time windows too, until 2026-09-10. A window is now read against
the document's own commits: a `past 4h` offered because some other file in the
repository had just been committed drew a redline with nothing in it.)

### `GET {prefix}/asset?path=`

A file the document refers to — an image, mostly — with its media type. The same root and the same refusal to leave it as `/text`. Send it with `X-Content-Type-Options: nosniff`, and every type but video and audio with `Content-Security-Policy: sandbox`: an SVG or HTML file opened in a tab of its own then runs no script as your origin, while an `<img>` draws it as before, and Chrome's PDF viewer still opens a PDF. A file you redirect to on another origin needs neither header, since nothing in it can run as yours. Video and audio go without the sandbox, because the browser's player fetches the file again from a sandboxed tab as another site, and a `SameSite=Strict` session cookie does not go with it ([the developer guide, §8](embedding-guide.md#8-security)).

### `GET {prefix}/annotations?path=`

The document's notes, as a JSON array of records in mdrev's shape (below). The host answers by running `mdrev-cli notes list --path P --all --records --root <checkout>` and returning its output as it is — or by reading the sidecar, `.mdrev/annotations/<path>.jsonl`, one record per line. Without `--records` the CLI judges every note against the file first — where its text is now, for an agent reading `--notes` — which the viewer does not use and which costs a word diff per snapshot: seconds, on a document with a few dozen notes, after every note and reply and on every poll. An older host that runs it that way and returns each item's `annotation` still works, slowly.

The viewer asks for a document's notes when it opens the document, in the same moment as its revisions (`GET revisions`) and the review state (`GET review`), and once its notes are drawn, every few seconds while the page is in view. A host that answers the three through mdrev-cli can run those that arrive together as one process, `mdrev-cli batch` ([the developer guide, §6](embedding-guide.md#6-notes-through-mdrev-cli)); nothing in the answers changes. A host that declares `annotate: false` is asked for neither the notes nor the review state.

### `POST {prefix}/annotations?path=`

File a note. The body is the record the viewer built: `{body, type, anchor}`, with `anchor` in source space, and the `rev` on screen — plus `fromRev` for a note on struck text, `shared: true` for a note to the other reviewers (below), and `saveId`, the page's name for this Save: a Save whose answer was lost is sent again with the same one, and the CLI answers it with the note the first try filed rather than filing a second (#s209). A note on the whole document, from the conversation in the page's corner (#s1319), carries `whole: true`, and may carry `session`, the page's short id for one conversation (letters, digits, `-` and `_`, at most 64). Its `anchor` may be left out (mdrev's page sends the empty one): the CLI gives such a note the one empty anchor itself, whatever anchor was sent, places it beside no words and never lists it as orphaned, and refuses a `whole` that is not `true` and a `session` on any other note. A reader from before 1.1.90 lists such a note as orphaned, its empty quote matching no words, and keeps both fields when it rewrites the record. Pass on those fields, and `target`, `about`, `whole` and `session` where the viewer sets them, and nothing else; a host that knows the page's branch adds it as `ref`. The CLI keeps only those fields of the body it is handed, and `ref`, and writes the rest of the note itself (#s1583): the status, the revision, and the author, which for a shared note is the review store's pairing, and otherwise `--author` when the host passes one, else this computer's user (`user@host`). A host still passes on only these: an older CLI laid what it was given over the author and status it writes, so on one of those a body passed through as it is lets a page file a note under someone else's name, already closed, or carrying fields of its own (#s1502). The host adds what it knows and stores it, and returns the record as stored, with 201: run `mdrev-cli notes add --path P --root <checkout> --viewer` with the body on stdin, and return its output. The CLI resolves the revision, writes the snapshot `blob`, places an anchor whose offsets were only a guess, and appends the line.

### `PATCH {prefix}/annotations/{id}?path=` · `POST …/{id}/replies` · `DELETE …/{id}` · `DELETE …/{id}/replies/{at}`

Close, reopen, answer, remove — and take one reply back out of a thread. `PATCH` carries `{status: "resolved" | "wontfix" | "open", resolvedBy?: {note}}`; the reply body is `{body}`, with `saveId`, the page's name for this Send: a reply sent again after its answer was lost carries the same one, and the CLI answers it with the reply its first try wrote, when the words are the same (#s212) — pass it as `notes reply ID --body … --save-id K`. A reply has no id of its own, so it is named by the note and its `at` (URL-encoded), which every listing carries. Each returns the record as it now is (204 for deleting a note). With the CLI: `notes resolve|wontfix|reopen ID --note "…"`, `notes reply ID --body "…"`, `notes delete ID`, `notes delete-reply ID --at "…"`; and, with no route of its own, `notes follow-renames [--path P] [--from OLD --to NEW]` moves records into the sidecars of the documents they are about after a rename. A host that offers reading and filing only may answer these with 501; the viewer's close and reply controls then fail, and everything else works.

### `GET {prefix}/snapshot?blob=` — optional

The text a note was taken on, by the `blob` in its record, as `text/plain`. With it the viewer places a note by walking the diff from that text to the one on screen — exact, and the same answer `mdrev-cli notes list` gives an agent — instead of searching for the quote. The viewer asks with the document the note is on (`path` and its `cap`). Answer only a blob that a note on that document names, the one its listing carries, and read it as a blob, `git cat-file blob <blob>` in the checkout; any other id is 404, as from a host without the object store, and the viewer searches.

### `GET {prefix}/documents` — optional

Every document the host holds, as `{files: [{path, cap?}]}`, so the viewer can
offer a switcher. Not what changed and not what has been opened — the viewer
has those two lists already; this is the one a reader needs to reach a document
nobody touched in the range they are looking at and they have never opened,
which otherwise means typing a path. `git ls-files -- '*.md' '**/*.md'` answers
it in a checkout — without the pathspec, and its binary files left out, for a
host that offers source code too.

It is about the host, not about a document, so it carries no `cap` of its own —
the key is the whole of the authorisation, as for `health`. But a host that
gates its reads must mint one **per row**, or every row is a document the
viewer may name and not open. A host that does not answer it leaves the viewer
without that section, which is what every viewer had before it existed.

### `GET {prefix}/tree?node=` — optional

The documents you hold, arranged the way your reader thinks of them, one level
at a time: `{nodes: [{id, label, kind, root?, path?, cap?, count?, removable?}]}`. Without
`node`, the top level; with one, that node's children.

`kind` is `branch` for something that opens — a project, a folder, a
collection — or `doc` for a document, which then carries the `root` and `path`
the viewer hands back to open it, and a `cap` if you gate reads. `id` is yours
and opaque: the viewer shows `label`, and passes `id` back when the reader
opens a branch.

`count` on a branch is how many documents are under it, all the way down: a
folder is worth opening or it is not, and the number is what says which, so it
rides with the branch rather than costing a round trip per folder to find out.
Leave it out and the row has no badge.

**Leave it out when knowing it would cost more than it is worth.** A checkout
answers this in milliseconds — git already has the list. A plain folder does
not: the only way to know is to walk it, and one of the folders a reader opens
is their home directory. mdrev's own host gives such a walk a quarter of a
second and, if it does not finish, sends no `count` at all rather than a
partial one. A number that is expensive to get and out of date once you have it
is not worth a badge; no badge says "unknown", which is true.

And a listing you truncate is not a count. mdrev's host counts separately from
listing, because those are different questions — sending a listing's cap as
the count reported a home directory as holding exactly 2000 documents, which
looked exactly like the truth. Nor is a truncated listing a level: mdrev's
host once grouped a capped walk into levels, and a folder whose first
subfolder held more than the cap lost every row after it. It now reads a plain
folder's level from the folder itself, uncapped. It counts each subfolder on a
walk of its own, waits a quarter of a second for those counts, and sends no
`count` for a subfolder whose count is not in by then.

`removable` on a TOP-LEVEL branch says the reader may take that collection out
of this listing — see `POST {prefix}/forget`. Absent means no, which is the
right answer for every nested folder and for a shell that keeps no such list.

**A row's `root` is the collection, not the branch it was listed from.** The
viewer compares a row's root with the one it has mounted to decide whether a
click is a move to another collection — a document listed under a folder but
rooted at that folder would make every sibling look foreign, and reaching it
would tear the viewer down and build it again.

A BRANCH is asked for only when it is opened, and asked again on a slow timer
while it stays open, so a large store costs nothing until someone looks and a
stale listing does not persist. THE TOP LEVEL — the call with no `node` — is
different: it is asked for ONCE per collection whether or not the reader opens
the section, because the section's header says how many documents are under it
and a number nobody fetched is no number at all. Once, and then not again until
the section is opened; a shut rail does not poll. So the top level is the one
listing to keep cheap: it is a row per collection with a count, not a walk of
anything. Nothing says a branch must be a directory: a
collection, a tag, a query are all a `branch` with children, and mdrev's own
host answers with the folders its reader has opened and the documents inside
each.

This is the richer sibling of `/documents`, which is one flat list. Answer
whichever suits your store; a host that answers neither leaves the viewer with
the changed-files list alone.

### `GET {prefix}/changed?from=&to=&since=&path=` — optional

The documents a range touched, as `{files: [{path, status, cap?}]}`, so the
viewer can offer the changed-files rail. `from` and `to` are revisions as
`/revisions` names them, `to` omitted meaning the working copy; `EMPTY` as
`from` means before the first revision, and a host that keeps history from a
fixed beginning answers it with everything it holds. `status` is one of `A`
added, `M` modified, `D` deleted, `R` renamed — a renamed document is named by
where it ended up, and a deleted one is listed but cannot be opened.

Like `/documents` it is about the range and not about one document, so it
carries no `cap` of its own — the key is the whole of the authorisation — and a
host that gates its reads mints one **per row**, or the rail is a list of names
that refuse to open. `git diff --name-status --find-renames <from> <to> --
'*.md'` answers it in a checkout.

**A window is answered as a window.** `since` is optional and carries an
instant — ISO-8601, or `@<epoch>` — set only when the reader picked a span of
time ("past 1w") rather than two revisions. `from` and `to` still come with it,
because the document beside the list is still rendered between two revisions;
`since` says the LIST is to be answered by time. The two are different
questions: "what differs between that commit and now" parts company with "what
changed this week" wherever history is not linear in commit date — a branch
merged later, a rebase, a commit landing with an older date — and a reader who
asked for a week should be told about the week. In a checkout the set is `git
log --since-as-filter=<t> --name-status --find-renames -- '*.md'` plus what the
working copy has changed — `--since-as-filter` and not `--since`, because
`--since` PRUNES the walk and gives up on the very history this exists for.
Each row's `status` is read from the diff against `from` where that diff
carries the path, and otherwise from what the window itself did to it: `A` born
inside it, `R` arrived under this name, `D` ended inside it, `M` anything else.
That case is not rare — the boundary a window resolves to can be NEWER than the
cutoff wherever an old-dated commit sits at the tip, and then the diff is empty
and the window is not. A document born and buried inside the window is not
listed at all: it does not exist to open and never existed to the reader.
**Do not resolve it yourself and pass approxidate a phrase**: git's
date parser never fails, so a cutoff that is not a timestamp reads as "now" and
answers with an empty list the reader will take for "nothing changed". Refuse
it instead. A host that does not implement `since` ignores it and answers
exactly as it does without it — the viewer sends it either way.

**The document it is about.** `path` is optional and names the document on
screen, with the `cap` that opens it where the host gates its reads (the
viewer leaves it out for a document it holds no capability for). A collection
can hold a repository of its own below it — a folder of clones, a checkout
with a clone inside — and a document there has its revisions from that
repository, so its range is that repository's and so is the list: its `from`
and `to` are that repository's commits. Each row is still named, and carries
the `cap` that opens it, as the collection names it. A host with one history
per collection ignores `path` and answers as it does without it, the same
bargain as `since`. It names the repository, not a filter: the list is every
document the range touched in it, not the one named.

**Newest first.** The list is ordered by when each document last changed inside
the range — a rail in path order buries the one that just changed under twenty
that did not. A document changed only in the working copy is newer than
anything committed and comes first; ties fall back to the path, so two
identical questions get one answer. `git log --name-only` over the range says
it in a checkout, in one pass rather than one per file.

### `GET {prefix}/recent-changes?at=&path=` — optional

What changed **lately**, as `{files: [{path, status, at, side, cap?}], skipped?}`
— the same pane as `/changed`, answering the question that is left when there
is no range to answer. The viewer asks it in exactly those cases: reading one
version cleanly, and reading a document in a collection with no history at all.

`at` is the revision on screen, omitted when that is the newest — and it is the
MIDDLE of the question rather than its end. At the tip the answer is the ten
documents changed most recently, reaching back no further than a week. From an
older revision it is five changed **before** it and five changed **after** it,
each reaching no further than a week in that direction: a reader standing in
the past is asking what was going on around them, not what has happened since.
`at` is seconds since the epoch — when that document was last touched on that
side — and `side` is `before` or `after`, which the viewer marks, because news
from ahead of the reader is a different kind of fact from news behind them. The
revision named by `at` is not itself listed: that is what the reader is
reading. `status` is `/changed`'s own vocabulary, and rows carry a `cap` each
for the same reason. `path` is `/changed`'s too: the document on screen, whose
repository the revision `at` belongs to and the lately is asked of; a host
with one history per collection ignores it.

**Newest first**, across both sides — every `after` row is newer than every
`before` one, so one order says both things.

**`skipped` is a host declining to look.** A collection with no history can
only be asked by reading the disk, and one of the folders a reader opens is
their home directory: a walk that costs more than the answer is worth reports
`{files: [], skipped: true}` rather than the part of the tree it reached. The
viewer draws nothing at all for that — not an empty list, which says "nothing
changed" and is a different statement. In a checkout the answer is one `git log
--since-as-filter=@<t> --until=@<t> --name-status --find-renames -- '*.md'`
around the anchor, plus the working copy when the reader is at the tip.

### `GET {prefix}/branches?path=` · `POST {prefix}/branch` · `GET {prefix}/notes-elsewhere?path=` — optional

For a host that keeps more than one line of history and gives each its own
page — a team's mdrev service, one page per repository and
branch. `GET branches` answers `{branches:
[{name, current, page}]}`: the branches the document is on, the default first,
the one on screen marked `current`, and for each the **host's own address** of
this document there. The revision picker then has a Branch section, and a pick
calls the mount's `onOpenPage(page)` with that address, exactly as given.
Two fields are optional, and a host that sends neither changes nothing in the
page: `default: true` marks the repository's default branch, and `protected:
true` is sent beside it only on that branch's own page, when the branch takes
no direct push. The team service sends them only while Pair with agent is on,
and reads `protected` with its token tool's
read job, never the reader's own token. With `default`, a page on any other
branch says at the top which version it shows; with `protected`, Pair with
agent offers a working copy (a branch of its own) before a pairing code, since
an agent's answers on that branch could not be pushed. A guest that does not
know them ignores them. A third optional field, `noMarkdownChanges: true`,
marks a branch that changes no document since it left the default branch, as
far as the host could tell (#s5926); the host never marks the default branch.
The Branch section keeps such a branch out of its list until Show all
branches, and typing in its search field still finds it; a guest that does not
know the field lists every branch, as before. A fourth, `last: {author, at}`,
is the branch's newest commit: who wrote it and when, in milliseconds (#s6324).
The team service sends it only while editing is on, and leaves it out of the
default branch and of a branch whose tip is the default branch's own, which has
no commit of its own; the editing branch dialog says it of a name that is taken.
The page asks `branches` again each time the revision picker or that dialog
opens, so a branch made since the page opened is listed.
`POST branch` with `{name}` makes a review branch from the newest revision of the branch on screen:
`201 {branch, from, page}`, or `403 {error, git}` when the reader may not, with
the git command that would. `page` opens at once, unless the host could not yet read
the branch it made: the page then opens once it has. A host that can tell that the
name is taken may answer `409 {error}`. `{name, jobOnly: true}`, which Pair with agent sends,
asks the host to make it only through its own job, never the reader's token: a
host with no job answers `403 {error, git}`. `GET notes-elsewhere` answers `{notes: [{id, body,
status, effective: {branch, mark?}, page}]}`, the notes this page does not
draw, which the viewer lists in its off-page panel, each opening its branch's
page the same way; `mark` (`approximate`, `several`, `squashed`) says how the
branch was decided, and a note whose branch is the one on screen opens nothing.

The viewer never builds these addresses and never navigates itself: it hands
`page` back. A host without the routes answers 404 and the viewer offers none
of it; a host that leaves `onOpenPage` out gets none of it either, and is not
asked, since a branch it cannot open is a dead end. mdrev-v2 answers none of these.

### `GET {prefix}/recents` — optional

What this reader has opened lately, as `[{root, path, at, cap?}]`, newest
first, so the viewer can offer a switcher back to a document they were in
before. `root` is the host's own name for the collection a document belongs to
— a checkout, a workspace, a project — and it is opaque: the viewer hands it
back and never parses it. `at` is milliseconds since the epoch. A `cap` per row
again, for the same reason.

Send a `label` too, if the collection has a name worth showing. Without one the
viewer takes the last slash-separated segment of `root`, which is a guess that
only means anything when the collection happens to be a directory — and which
tells two of them both called `docs` apart not at all.

This is the reader's list, not the collection's, so it may span every `root`
the host holds — and should. A switcher filtered to the collection on screen is
a switcher that cannot do the one thing it is for.

> **How a host learns what the reader is reading.** Nothing in this contract
> tells you: the reader moves between documents without a page load, which is
> the point of mounting a guest, so your page route sees the first document and
> nothing after it. There is no "now reading" call and this contract does not
> add one — it would be a promise every host had to keep for a list that is
> optional. Infer it instead: a `GET /text?rev=current` with a capability that
> opens it IS the reader reading that document, and it names the collection
> too. mdrev's own host does exactly that, guarded by the last one recorded,
> because that route is also the poll that watches the file.

### `GET {prefix}/stat?path=&cap=` — optional

When the document was last written, as `{mtimeMs}` — milliseconds since the
epoch, or `null` for a host that has no such notion. The viewer shows it beside
the document's name, and shows nothing without it.

### `GET {prefix}/edit-offer?path=&cap=` — optional

The same answer as `stat`, under a name content blockers let through. EasyPrivacy,
the tracker list that uBlock Origin, AdGuard and Brave's shields load, refuses every
URL containing `/api/stat?`, and the browser fails such a request before it leaves,
as a dropped connection. The viewer asks `edit-offer` first, both for the document's
time and, on a host that edits, for whether the document edits. A host that does not serve it answers 404, and the
viewer asks `stat` instead, as it always did: for the time it asks `stat` alone from
then on. A host may leave it out; its readers whose blocker refuses `stat` then see
no time beside the name, and Edit stays greyed where the host edits. mdrev's team
service answers both from one handler (packages/service/src/host.ts).

A host that edits and will not let this reader edit this document may say why, in one
optional field of the same answer:

```json
{"mtimeMs": null, "noEdit": {"why": "no-write", "code": "https://code.example/team/handbook/blob/main/guides/setup.md"}}
```

`why` is one word per reason; the viewer has the sentence for each, in the reader's
language, and shows Edit greyed, with a card that says it and offers a next step. The words
it knows:

- `no-branch`: what the page shows is not a branch, or the branch is gone;
- `not-a-file`: on that branch the document is a link, is not Markdown, or is not there;
- `too-large`: it is larger than the host edits;
- `file-format`: it is not UTF-8, starts with a byte-order mark, or has Windows line ends;
- `no-email`: the host knows no email address for the reader, which a commit needs;
- `no-write`: the reader's own access does not let them write to the repository;
- `service-no-write`: the host itself may not write to it, whoever asks;
- `rule`: the code server's rules refused a save in this repository within the last day;
- `unreadable`: the host cannot read the branch or the document just now;
- `write-unknown`: the host cannot tell just now whether the reader may write.

Any other word reads as "cannot be edited right now". `unreadable` and `write-unknown` are for
what may pass by itself: the viewer asks again, as it does after no answer.

With `too-large`, an optional `limit` is the most the host edits, in bytes: the card names
it, and without it says only that the document can be read here, so a host that sends none has
nothing to change. Two addresses may go with a reason: `code`, the document's page on the code
server, and `latest`, `{"branch", "page"}`, the same document on the branch everyone reads, as
`/branches` names a page. A host that leaves `noEdit` out, or answers 404, gets what it always got: no
Edit, and nothing said. Give no reason about anything the reader may not read: refuse that
as every other route here does. A 403 at `edit-offer` is taken as this page no longer being
allowed to ask, and the card offers to reload it.

### `POST {prefix}/forget` — optional

```json
{"path": "<a top-level node id>"}
→ {"ok": true}
```

Stop offering one collection in `/tree`'s top level — the rail's "Remove
folder". It removes **nothing from disk**: it drops one entry from whatever
list the shell keeps of the collections it has been asked to serve, and after
it the shell no longer serves that collection either.

**Say which rows can be removed in the listing, not by refusing afterwards.**
A shell can usually forget some of its collections and not others — the folder
it was started for, a set it was configured with — so `/tree`'s top-level nodes
carry `removable: true` where this route will work, and the viewer draws the
entry only there. A menu entry that appears and then fails is worse than one
that never appears.

Three refusals are worth spelling out, because each is the shell declining to
promise what it cannot deliver: **501** from a shell with no such list at all;
**403** for a collection the shell cannot stop serving whatever it writes down;
and **403** when removing it would leave the requesting page's own root
unserved — a page can be mounted on a directory that is merely *inside* a
top-level root, so comparing the target with the mounted root is not enough,
and the question to ask is whether that root would still be servable with the
target gone. Stranding it would answer 403 to everything the page did next
while the article stayed on screen looking healthy. **404** for a collection
the shell is not listing.

And one thing not to do: `/tree` must keep answering **403** (never 404 or 501)
for a node id it has just stopped listing. The viewer reads 404/501 on that
route as "this shell has no tree", and would take the whole section away.

### `POST {prefix}/reveal` — optional

```json
{"path": "docs/a.md", "cap": "…", "root": "…"}   a document, by the capability it was listed with
{"path": "<a node id>", "folder": true}         a folder, by the id `/tree` gave it
→ {"ok": true}
```

Show this file to the person at the machine — the rail's right-click menu asks
for it. **The viewer cannot do this and never will**: it knows a path inside a
collection and nothing about the machine it is on, and a guest that shelled out
would be a guest running commands on its host. So it asks, and the host does
whatever "show me this file" means where it runs: `open -R` on macOS,
`explorer /select,` on Windows, the enclosing folder elsewhere.

The gate is the row that was clicked, and no wider. A document carries the
capability its listing minted and is checked exactly as reading it would be; a
folder carries none — nothing mints a capability for a folder — so it is named
by the opaque node id `/tree` handed out, and the host reads it the way `/tree`
does. Neither can name anything the reader was not already being shown.

**`root` is the ROW's collection, and it is not always the one in the query.**
The tree lists every collection the reader has open, so a row can belong to
another one — and its capability was minted for THAT collection, so checking it
against the page's would refuse a row the reader was plainly offered, or, where
both collections hold that name, reveal the wrong file. Admit the named root on
the same terms you admit the one in the query — the reader must already have it
— and check the capability against it. Absent means "the collection in the
query", which is what a host serving one collection always means.

**The three answers, and why they are three.** `200` did it. **`501`, or no
route at all, means this host can NEVER reveal anything** — a server with no
desktop, a deployment where opening things is not wanted — and the viewer drops
the entry from the menu for good. Anything else is about THIS ROW: `403` a
capability that does not open it, `410` a document that is no longer on disk,
`5xx` a revealer that failed. The viewer reports those and keeps offering the
entry on every other row.

Do not answer `404` for a document that has gone. `404` is how an optional
route says it does not exist, so the viewer reads it as the host's verdict on
itself and takes the entry away from every row — which is a menu that vanishes
because one file was deleted. `410` is the status for "it was here and is not".

### `POST {prefix}/log` — optional

```json
{"lines": [{"kind": "page.gone", "was": "2026-09-25T03:45:31.000Z", "road": "listing", "root": "/srv/docs"}]}
→ 204
```

The viewer's account of what went wrong in the page — the messages it showed
the reader about a problem, a note that did not save, the host going away and
coming back, an error nobody caught — for the host to keep beside its own
logs, so a post-mortem can read what the reader was told. mdrev's own hosts
write these into the machine's event log, which `mdrev --events` reads.

It is rare by construction: nothing is sent per request, per render or per
poll, a page sends at most twenty lines a minute, and a batch is at most
twenty lines in 16 KB. `kind` always starts `page.`; `was` is when it happened
in the page, which can be well before it arrives — a page that lost its host
keeps what it could not send and sends it after a reload. The other fields are
short strings, numbers and booleans: paths, collections, statuses and
messages, never a note's text.

**A message names the URL that failed, and a URL carries its capability**:
strip every URL's query before you keep a line. A host that keeps no such log
answers `404` or `501` and is not asked again by that page; `204` for a batch
taken, `400` for one that is not a batch of page lines.

### `GET {prefix}/events?path=` — optional

Live reload. Either a `text/event-stream` that sends an event named `change` when the document changes, or **204**, which tells the viewer to poll `/text` every few seconds while its tab is visible. Answer 204 unless you already have push. A host without the route answers `404` or `501`, and the viewer polls as after a 204. Send the stream's headers at once: until they come the viewer neither hears of a change nor asks for one. A stream is a promise that changes arrive — the viewer does not poll while it holds one — so a signal that can fail silently needs a backstop: `mdrev-v2`'s file watcher is backed by a look at the file every two seconds while a page is following it.

### `GET {prefix}/review?path=` · `GET …/review/pair` · `POST …/review/pair/request` · `…/review/fetch` · `…/review/push` · `…/review/auto-push` · `…/review/pair` · `…/review/read` · `…/review/subscribe` · `…/review/confirm` · `…/review/unsubscribe` · `GET …/review/subscribers` · `GET …/review/people` · `…/review/lookup` · `POST …/annotations/{id}/hide` — optional

Shared review ([shared-review.md](shared-review.md)): the project's review store — the one `.mdrev.json` names, or, with no such file, the one the switch in the store's ref of the project's own repository turned on (a project with neither has none). `GET review` answers with the store's state — where a push goes, whether this machine is paired and as whom (with `paired.by: "agent"` when the reader's agent made the pairing, #s103), a pairing an agent asked for, every unpushed shared record, and the channels a push tells people through — `channels`, with `channelsByHost` or `channelsByMachine` saying whose they are, or, where nobody is told, `channelsHere` (the tools this machine has), `channelsQuiet` (the project's file names an empty list) and `machineQuiet` (this computer was set to tell nobody, `mdrev --channels none`) — from `mdrev-cli review status --root <checkout>`; `POST review/fetch` runs `review fetch --viewer` — which also sends the read marks and subscriptions due to go — and answers with the state after it — with `{rightStore}`, the reader's yes to `otherStore` below: the tip they were shown, or null where they were shown that none is, it runs `review fetch --right-store <tip>|none --viewer`, and any other value answers 400; `POST review/push` with `{ids}` runs `review push --ids … --viewer` and answers with its JSON; `POST review/pair` with `{email, name}` as shown, `override: true` when the reader ticked "pair anyway", and `keepName: true` when they ticked keeping the name for every project, runs `review pair --confirm --viewer` (with `--override`, and `--keep-name`, which makes the pairing's name the machine's display name, the one taskq shares, only where it has none and only once the pairing stands; a host that drops it still pairs, and the viewer tells the reader the name stayed this store's) — the reader's click confirming a pairing their agent asked for — and answers with the state after it, or 400 with the store's words when the email is not that of the account the store's server signs the reader in as, and nothing was ticked; `POST annotations/{id}/hide` with `{hidden}` runs `notes hide|unhide ID --viewer`; `POST review/read` with `{ids}` — the shared records the viewer drew and the reader has now read — runs `review read --ids … --viewer`, and with `now: true` — sent with `keepalive` as the page hides or closes, naming again the ids it marked since its last send, since their own request may not have landed yet — `review read --ids … --now --viewer` (`--now` alone when it names none), which records them, skipping any already read, and sends what waits; it answers `{marked}`, or 400. The `new` on a thread's note and entries in `GET annotations` says what is new to the reader.

**Auto-push, the reader's own standing instruction** (#s3523, optional; docs/shared-review.md D6). `POST review/auto-push` with `{on}` runs `review auto-push --on|--off --viewer` and answers with the state after it, or 400 with mdrev-cli's words — unpaired, or an agent asking (D1: an agent never turns it on, and never pushes). With `{unticked: [id…], page}` instead, or as well, it runs `review auto-push --unticked … [--page …] --viewer`: the whole set one open push list has taken out, held on this machine so another page's timer does not send it, an empty array letting go of that list's own. `page` names the list's page — the viewer sends its own tab's name for the document — and the host keeps each page's holds together, so a second list opening or closing cannot send what the first one still holds; a name that is not one, or none, writes as a terminal does, under the one name a terminal's writes share. The hold is written whether or not the switch is on, so a record taken out with it off is still taken out when it is turned on. The setting is one person's, kept on the machine that pushes, off until they turn it on; a host that does not answer the route is drawn as before, with no switch, and the page sends nothing by itself there, also when it was turned on in a terminal. Where the machine is paired, `GET review`'s answer carries `autoPush`: `{on, ids, held}` — `on` as this reader set it, `ids` the unpushed records an auto-push would send now, and `held` what waits for Push and why, each `{id, why}` with `why` one of `agent` (an agent wrote it), `code` (its commit is on no remote, D4), `mention` (it writes to somebody's mailbox, H4), `state` (it resolves, reopens or hides) or `unticked` (the reader took it out of an open push list). `ids` and `held` are given whether `on` is true or false, so a page can say what turning it on would send before the reader ticks it; a reply is held when the note it answers is. With it on, the viewer sends `ids` alone — `POST review/push` with those ids, `auto: true` and no `withCode` — about a minute after the last save, each save restarting the minute, so a run of notes is one push and one telling (H2). `auto: true` asks the store to make that split again under its own lock, so an id the page read a minute ago decides nothing by itself: a record an agent revised since, or one an open list unticked, is held and logged (`review.auto-push-held`). That minute is the gathering window, not the end-to-end delay: other reviewers see the note about a minute after the push lands, and about two minutes at worst after the save, the rest being the receiving viewer's own minute between fetches (D6). The minute runs in the open page, not in the host: a page never sends on its own timer while its own push list is open, and closing the page within that minute leaves the batch to the next page opened on this checkout, or to `mdrev --review-push` in a terminal. What an open list unticked is held from every page's timer, this page's own included, until the reader ticks that record back or a push of their own takes it out of the outbox: closing the list does not let go of it, nor does turning the switch off, and the viewer remembers its own set under its page's name across a reload, so the list opens as the host still holds it. Each page's holds are its own and the host decides on all of them together. While `GET review`'s answer carries `otherStore` (below), the page sends nothing by itself and runs no minute, and its bar says why; the reader's yes starts the minute. A send that fails leaves the records unpushed and says so. Nothing else changes: a push still shows what it sends, still offers the code separately, and every held record still waits for the reader's own Push. `mdrev --review-auto-push on|off` is the same setting from a terminal.

**What turned shared review on** (#s1560). `GET review`'s answer carries `switch` wherever this machine knows what turned shared review on or off: `{where, ref, state, by?, at?, commit?}` — `where` is `"file"` for a `.mdrev.json` naming the store, or `"ref"` for the switch in the store's ref (`.mdrev.json` at the root of `refs/notes/mdrev-review`, or of the branch `mdrev-review` standing in for it); `ref` is the store's ref; `state` is `"on"` or `"off"` (off comes with `configured: false`); `by`, `at` and `commit` say who last wrote the switch, when, and in which commit, where this machine knows. It may also carry what the reader should know: `changed` (`{what, by?, at?, commit?}`, a change to the switch seen in the last week; a state, channel or link mdrev refuses is said in words in `what`, and `by` is the author as written, the name alone where only the email is refused, or "someone whose name mdrev refuses"; `by`, `at` and `commit` are left out where the last 5,000 commits of the switch's history, every merge taking a slot whether or not it changed what the switch says, hold no change, or the change is the oldest of them, which cannot be told from what came before it), `other` (`{ref, state}`, a second switch on the other ref; the one in `ref` is used), `overrides` (`{state, differs}`, a `.mdrev.json` naming this same store, which wins over the switch there, and what differs), `gone` (the ref is gone from the repository: nothing is pushed), `dropped` (the switch has gone from the tip: the next push puts it back), `refused` (a switch that cannot be read, and why), `notifyChanged` (`{from, to, by?, at?, commit, what}`: the last change of the switch's channels or link in the ref's history, however long ago — `from` and `to` are `{channels, link?}`, `channels` null where the switch names none, `from` null where it named nothing before — and `what`, as a person reads it, which writes a channel's name or an https link only where it is one, and anything else in words ("a name mdrev refuses"); the last 5,000 commits of the switch's history are read, every merge taking a slot whether or not it changed what the switch says, the change read by parents and what it changed from measured along the ref's own first-parent line — a merge that kept a side's switch byte for byte still tells the channel the ref's line left, and one that took a side's switch equal to what that line itself said before turned it back and is credited to the merge itself, while a side whose bytes never reached that line stays credited — and where the history goes on past them and none of them changes it, it is left out, as where none ever changed, #s1566, #s3064, #s3267), `needs` (on by the switch in the store's ref: the oldest mdrev that sees it, `"1.1.86"` — a teammate's older one sees no shared review, #s1566) and `newer` (the switch's format, written by a later mdrev than this one: it is obeyed, and a newer mdrev reads all of it). `channelsBySwitch` says the channels are the switch's. A host that shows the store may show these; one that ignores them loses nothing else. `source` keeps its values. Where the store's server said, at the last fetch that answered or the last refused one that said it, that its repository moved (#s1566, guard 5), the answer carries `storeMoved`: `{to, at, where, command?}` — the address it named, when this machine first heard it, where the store is named (`file` or `ref`, as in `switch.where`), and the command a person runs to follow it: `mdrev --review-pointer --store …` for a store `.mdrev.json` names at the default ref, none for one it names at a ref of its own (`remote` is changed by hand there, `branch` kept), and `git remote set-url <remote> …` for the switch's, naming the remote the switch is read through (`upstream` where it is on origin's server, else `origin`) when that remote fetches from the store; once it has followed, the next remote that still fetches from the store's old address, so the commands run as they come end the notice (#s4145), and none when no remote does and the switch's remote has no push address of its own left at the old store (another remote whose push address alone is at the old store keeps no notice and is never named, #s4194); a remote with two or more fetch addresses gets `git remote set-url <remote> <new> '^<old>$'`, the form git takes there, and one whose own push address is still at the store gets `git remote set-url --push <remote> <new>` (both joined by `&&` where both are), #s3128. It is gone once the store is named at the address it gives: for the switch, once no remote fetches from the store at the old address, one does at the new, and the switch's remote has no push address left at the old. A fetch refused with an HTTP 301 or 308, naming no address, says the move in `fetchError` alone, with no `storeMoved` (#s3049).

**Another store at the store's address** (#s8369). Where the last fetch found there a history that does not hold the last commit this machine saw, or no store where one was, the answer carries `otherStore`: `{from, to, at}`, the last tip seen, the tip there now (null for none), and when it was first found. Nothing is sent to it, the notes and the rest of the answer stay what this machine knew, and `review/fetch` and `review/push` fail with 502 and the words for it, until the reader says it is the right one: the viewer asks them, and their press sends `rightStore`. The yes is for the tip shown, or one that descends from it; any other answers 502, with the new `otherStore` in the state. A yes to none is refused the same way where the switch turned shared review on and went with its ref: only `mdrev --review-pointer` starts that anew. A host that does not ask gives none, and the viewer then draws nothing of it.

**How to turn it on, where it is off** (#s3484; Hong's choice C on #s3467, optional). A host that can lead its reader to turning shared review on adds `turnOn` to `GET review`'s answer where it is off: `{repo, url}` — a page of the host's, http or https or a path on the host, that opens the confirm the person turns it on with — or `{repo, command}` — the command that turns it on, for a terminal. `repo` names the repository, opaque to the viewer, which remembers a reader's Not now by it. The viewer then says, in a new note's composer, that the note is the writer's alone, and offers Turn on (the `url` in a new tab, or the `command` to read) beside Not now; it says nothing while `discover` is `"asking"`, where `error` or `away` is given, or where `switch.state` is `"off"`, someone's own choice. Turning on shares no note: each stays the writer's until they tick shared. mdrev-v2 gives `{repo: <checkout>, command: "mdrev --review-pointer <checkout>"}` in a work tree with a remote and no store, error or switch set to off, and only where shared review is known to be off there: mdrev-cli's status says `switchAsked: "none"`, the repository having answered the last ask with no switch. Before the first ask, or where the ask got no answer (`switchAsked: "unknown"`: offline, a remote that cannot be reached, a switch that cannot be read), it gives none, so the page never says off where it only could not ask; the team service gives `{repo: <its name>, url: "/settings/repositories?turn-on=<its name>"}`, which opens that repository's Turn on in Settings, where the person confirms it. A host that gives no `turnOn` is drawn as before; mdrev-cli's own status never carries it.

**The switch is asked for behind the page** (#s1560). A quick status (`review status --quick`) never goes to the network. Where the checkout's switch has not been asked for, or is due again, it answers `discover: "due"`; a host that wants a fresh clone's viewer to find a switch a teammate turned on then runs `mdrev-cli review status --discover --root <checkout>` in the background — detached, at a low priority, one at a time per checkout, and ended after a limit (mdrev's own viewer gives it 40 seconds) — and, while it runs, answers `discover: "asking"` in its place, which the guest reads again every few seconds, for a minute at most, until the answer is in. A host that runs nothing passes `due` through, and the guest reads it once. Where no switch is in force, the status also says what the last ask found, from the same remembered answer and with no git: `switchAsked: "none"` when the repository answered with no switch, `"unknown"` when it gave no answer or holds a switch that cannot be read; it is absent before the first ask, where `.mdrev.json` names the store, and where `switch` says on or off (#s3484). A reader that does not know the field ignores it. The background ask never prompts (ssh runs in batch mode), takes the same lock across hosts, and answers as `--quick` does. A host that does not run it serves the same pages; such a checkout finds the switch at the reader's next explicit command (`mdrev --review-status`, `--review-pair`, `--review-pointer` or a push). `--discover` is refused inside a batch.

Subscriptions (draft 8): `GET review/subscribers` runs `review subscribers --path P` and answers the list — who is subscribed to the project, and to that document, under which email, with the name they subscribed under (a host that knows the person by another name may give that: the team service gives the name they sign in with, not the pairing's "<name>-on-service", #s636); `POST review/subscribe` with `{doc, email?}` runs `review subscribe [--path P] [--email E] --viewer` and answers `{subscribed}`, or `{confirm: {email, via}}` when a code went to that email first; `POST review/confirm` with `{code}` runs `review confirm --code C --viewer`; `POST review/unsubscribe` with `{doc}` runs `review unsubscribe [--path P] --viewer`; `GET review/lookup?email=` runs `review lookup --email E` — the name each of the project's channels has for it (or the host's, where `MDREV_NOTIFY_FILE` names channels). Each answers 400 with mdrev-cli's words when it refuses. A push's answer carries `notified`: who it told (`sent`, each `{to, channel, why, moveOnly?}`), and what failed; `moved` (`{what, by?, at?, commit, through}`: the switch's channels or link changed, this machine first saw it in the last week, and this was its first push since to get a message through one of the channels the move took people from — each message said so, and `through` names the old channels that carried one: those the new ones do not name, or, where the move dropped none (a new link, channels added), the old ones it went by — for a change of the link alone where the switch names no channels, the channels it last dropped while no push of this machine's has told their people of that drop, else this machine's own, which reached the same people — and never a channel the old switch did not tell people through; it is never empty. A switch that first names channels, after one that named nobody (`--notify none`), a link alone or nothing, moved nobody, and carries no `moved`; so does a first link, after a switch that named neither channels nor a link, unless it follows a drop of channels no push of this machine's has told — then it carries the drop's `moved`, through the dropped channels. This machine keeps when it first saw the move in the store's `cache.json` (`notifyHistory.seen`, under `~/.mdrev/review/<store>/`) and the move it told in `move-told` beside it. `at` is the commit's own date. A push that got none through an old channel — the new ones alone tell nobody who was moved away — carries no `moved`, and the next one tells it; but where this machine has the tool for none of the old channels, its first push that tells anyone counts the move as told, still with no `moved`, and no push after says it again (#s3113). Where the switch now names no channel — `--notify none`, or its `notify` taken out — the old channels' message says the move and nothing else. A `sent` entry whose message carried only that word — the move, no note, document or link — marks `moveOnly: true` (#s3689 B, #s3162), so a reader says its hearer was told of the move, not of the notes; anyone a note-carrying send also reached is still told of the notes. The field is added, never changed, and an older reader ignores it. Where the host names the channels, `MDREV_NOTIFY_FILE`, there is no `moved`, #s1566); where nobody was told, `none`, and `noneBecause` — `project` where its file names an empty list, `machine` where neither it nor this computer names a channel — with `machineHint`, given once per computer, the channels `mdrev --channels` would turn on for every project there (#s188). A confirmed pairing's state carries `channelsByMachine` when the project's pushes will tell people through this computer's channels, which the viewer says at the pairing. **A host that offers draft 8 answers `review/subscribers`**: one that answers 404 or 501 there is taken for a host from before it, and the viewer draws nothing as new and offers no subscribing — rather than badges it could never clear and a control that fails. Such a host should also leave `review fetch` without `--viewer`, as it always did, so no read mark is ever written for it. A `PATCH annotations/{id}` carrying `{body}` alone is an edit: `notes edit ID --body "…" --viewer`. A failure is the store's own words, with 502 for fetch and push. The threads themselves come and go through the note routes above: they arrive in `GET annotations` (with `--records --viewer`), drawn as notes with ids starting `shr-` and a `shared` field, and a note filed with `shared: true` opens one.

**Whom @ offers besides the subscribers** (optional; #s636, the maintainer's decision on #s639; narrowed as it is typed since #s3837). `GET review/people?path=&q=` answers `{people: [{name, email}]}`: people the reader may want to mention beside the subscribers, which the viewer lists after them when @ is typed in a shared composer. `q` is what the reader has typed after the @, in any case; no `q` is the empty text. The host answers the people it matches — those whose name contains it or whose email contains it, compared in lower case, as the viewer matches — and only when at most 20 match; past that it answers `{people: [], more: true}`, and the viewer, with nobody else to offer, says in one line to keep typing a name. A `q` that is one person's whole email, in any case, answers that person beside `more`, however many other addresses contain it, so a mention is named (#s4056). So a long list is never offered, and never sent to the page whole: it shows once the typing narrows it (#s3837). A small team's people are offered on a bare @, as before. The viewer asks again, a moment after the typing rests, as the text after the @ changes, and uses an answer that names people without `more` for any longer text that starts with its own, picking among it itself, so a host that ignores `q` and answers everyone, with no `more`, is drawn as before. An answer that names nobody is the host's word on its own text alone: a longer text is asked again, as is any text after a request that failed, and with nobody to offer the viewer says so in one line (#s4646: an empty first answer had silenced @ for the rest of the reading). An embedder's bare list, and a host without the route, are its whole word, used for every text. It also asks once with a mentioned address as `q`, for a mention drawn in a note (or someone a push told) that no answer or subscriber names yet, so a mention is called by name where a bare @ is answered `more`. An embedder's own `client` whose `reviewPeople` returns the bare list of people, as before `q`, is read as that list with no `more`. The answer may name a subscriber too; the viewer lists each email once, compared without case, and never the reader's own. `name` may be null; the viewer then shows the email alone. The team service answers it with the members of every team that holds this repository, as its code-access names them (`holders`, agent-metrics 0.12.353), whether or not the reader is on that team (the maintainer's choice on #s3904: "I want for every team holding it.") — a mention sends its line of the note and the document's path, and someone who never signed in to the host can't be asked about when a push tells people, so a team that doesn't hold the repository is not offered. Who holds it is what code-access last said for the repository, at most an access window (15 minutes) old, asked again when older; each team's members are from its `app/teams`, as of the last minute while it answers (otherwise its last answer, for up to an hour). A repository the public square holds therefore offers nobody on a bare @, and the few a longer text matches. Where code-access names no holders — a team service from before 0.12.353, or one that does not answer — or the service reads people's repositories with their own tokens alone (no token tool), it answers as it did before: the members of the reader's own teams that list this repository and offer it to their members, and nobody when no such team exists. Holding the repository through a team is a strong hint that a person may read it, not proof. It is not a list of subscribers: `review/subscribers` keeps meaning who is subscribed. A host without the route answers 404, and the viewer offers the subscribers alone; mdrev-v2 answers none of it.

**Telling people after Push** (optional; a host that runs mdrev-cli for many people, as the team service does, #s129). `review push … --no-notify --viewer` pushes and tells nobody, so the host can answer Push as soon as the records are in the store; `review notify --ids A,B --viewer`, run after it with the ids the push landed (its `sent` and `already`), tells the people they concern and answers `{sent, failed, none?, noneBecause?, machineHint?}`, the push's `notified`. Each record is announced once, whichever call reached it first. A host that sends as each person through a sign-in of its own names a file in `MDREV_NOTIFY_FILE`, readable only by it: `{"env": {…}, "link": "https://…{path}…{ref}…{note}", "quiet": ["…"], "channels": ["…"], "from": "…"}`; `from`, the pusher's own name as the host knows it, is who every message says it is from, in place of the pairing's device name (#s223), and a `from` that is not a name refuses the file as a bad `link` does. `env` is the whole environment a channel's tool runs with — built by the host, never mdrev-cli's own; `link`, an https pattern, replaces the project's in every message, with the thread's branch in `{ref}` and its id in `{note}` (either empty when there is none) beside `{commit}` and `{path}`; `quiet` lists the people who asked that host not to tell them; `channels`, where the host names any, are what every push tells people through, whatever the project's `.mdrev.json` names (a team's service: its company's channels). A file named and unreadable runs no tool, and says so in `failed`. A host that knows who may read the repository asks first: `review notify … --who` answers `{sent: [], failed: [], would: ["…"], owners?: {"…": ["…"]}}`, the addresses it would tell, telling nobody and stamping nothing; `owners` gives, for an address someone subscribed under that is not the one they pair as, the address they do, since a host knows its people by it. `review notify … --tell E,F --brief I,J --unread G,H` then tells nobody but the addresses in `--tell` (an empty one tells nobody) and `--brief`, whose people get a short message: who wrote, in which repository and whom to ask for access, with no word of the note, no path and no link (#s6486). An address in more than one is held to the narrowest: `--unread`, then `--brief`. So someone the push came to concern between the two calls, by a new subscription or a reply just fetched, is not told unasked. Each one left out is named in `failed`, no channel hearing of them, with a `why`: `cannot-read`, those in `--unread`, who can't read the repository, or `unconfirmed`, anyone else, of whom the host could not say (#s6485). A page words the two itself, in its reader's language; one that doesn't know `why` shows `error`, which says the same in English. Without these options nothing changes.

**Share** (optional): `POST annotations/{id}/share` with `{edits}` — the reader's press under a note's drafts, its agent's answers written for them to share (`draft` on a reply, below) — runs `notes share ID --viewer` with the body on stdin, and answers with the note as it now is plus `sharedAs`, the records made. Each draft becomes the reader's record in this host's outbox, waiting for Push like any other, its id derived from the draft's, so a draft shared twice, or on two hosts, is one record; the reader's edits go into the records only. It answers 400, writing nothing, when any draft would be refused — the thread resolved meanwhile, the record answered hidden, the host not paired. A host without the route answers 404, and the viewer shows the drafts with no Share.

**The viewer key.** `--viewer` says a person acted in the page — what may open a thread, edit, hide, pair or push — and mdrev-cli believes it only with the viewer key in its environment, or, for the person's own notes alone, the notes key below: `MDREV_VIEWER_KEY` set to the token in mdrev's state directory (`MDREV_STATE_DIR`, default `~/.mdrev`, file `token`), which is the key mdrev's own viewers use. Pass both on every mdrev-cli call your routes make, and `--viewer` on every note write and on the annotations listing. Without them mdrev-cli counts a call as an agent's, and checks every write as an agent's. So a host that passes neither gets reading and nothing shared. Its reader can file local notes, reply to them and close them, but cannot edit one. The replies and closes are recorded as an agent's, and a close is refused when the person has written on the note since an agent last listed it. On a computer joined to a team's mdrev service, in a repository registered there, the reader cannot file a note, since agents file none there, nor delete a personal one, and a resolve needs the document committed first. A host that passes `--viewer` with neither key has every write refused, and its listing comes without the threads. A host without these routes answers 404, and the viewer offers no Share control and no Push.

**The notes key.** A host may keep shared review out of one view, such as a preview pane, and still let its reader write their own notes there. In that view it passes the notes key in place of the viewer key: `MDREV_NOTES_KEY` set to the key in mdrev's state directory (file `notes-token`), with `--viewer` as before. mdrev-cli then takes the call as the person's for their own notes, local and personal. It files, replies to, edits, closes, reopens and deletes them as theirs, on a computer joined to a team's mdrev service too. A note it files keeps only what a viewer's Save sends — `body`, `anchor`, `type`, `rev`, `fromRev`, `target`, `about`, `ref`, `saveId`, `whole` and `session` — so no reply, draft, close, author or agent can be planted on it. It turns away everything shared, whatever the call asks, and says why: a note with `shared: true`, any id starting `shr-`, `notes share`, `hide` and `thread`, and every `review` verb. Its listing comes without the threads. mdrev's own viewer keeps the notes key beside the viewer key. A host that finds none may make it the same way: 32 random bytes as 64 lowercase hexadecimal characters and a newline, in a file of mode 0600, never replacing one that is there. In that view the host still answers 404 to `annotations/{id}/share` and to every `review` route, so the viewer shows an agent's drafts with no Share and offers no Push.

**Starting a pairing in the viewer.** `GET review/pair?path=` runs `mdrev-cli review pair --prepare --root <collection>` and returns `{root, email, name}`: the actual checkout root, its git email, and the machine's existing display name or a suggested name. It reads only: no server account check, pairing request, pairing or machine-setting write. `POST review/pair/request?path=` accepts `{email, name}` after the reader has reviewed or edited those defaults, runs `mdrev-cli review pair --email E --name N --viewer --root <collection>`, and returns `review status`. The email must be a string containing one `@` and no whitespace after trimming; the display name must be a non-empty string after trimming. This checks the store's server account and leaves a request for the existing Confirm panel. The reader's later `POST review/pair` confirms it, with the same identity and mismatch override rules as an agent's request. The display name belongs to this store's pairing; neither new route changes the machine-wide taskq setting — only the reader's `keepName` tick at Confirm does. The host resolves the collection to its checkout, and applies its normal session and document-capability checks before either route. These initiation routes are optional even for hosts that already support confirmation: the viewer asks `GET review/pair` as the unpaired notice opens (it only reads), and on 404 or 501 shows the terminal instructions, with no setup button that would lead nowhere.

### `{prefix}/edit/*`, `data-mdrev-dev-editing` and `data-not-shown-why` — not part of the contract

`mdrev-v2` answers editing routes (`edit/stream`, `edit/push`, `edit/save`, `edit/conflict`, `edit/picture`, `edit/here`) for its own page, and marks the mount element of the person's own pages with `data-mdrev-dev-editing="1"`, which tells the page bundle it may offer the Read | Edit switch. Both are internal for now (#s536 item 5): their JSON may change in any release, and an embedding host should neither answer these routes nor set the attribute. A host that does neither gets a page that reads, as before. `data-not-shown-why="refused"`, beside the `notShown` mount option, tells mdrev's own page that a document was refused outright rather than closed; it is internal too (#s772 item 5), and without it the reader is told the document's collection was closed.

### `data-mdrev-stays` — not part of the contract

mdrev's own two pages put this attribute on the mount element when they are in one of mdrev's tab strips, and the viewer writes there why it must stay loaded (`edit`, `unsaved`, `note`, `typed`, `view`, `agent`), or nothing when the strip may let it go (#s6680). It is internal, and its words may change in any release. A page without it is never written to, so an embedding host sees nothing of it and should not set it. The team service's page leaves `data-mdrev-read` beside it, internal too: the request its viewer last made for the document's text and the tag of the answer, which the service's tab strip asks with once the viewer is let go. The strip adds `back=1` to that request, and to the address of the page it loads when the tab is shown again: the service answers as ever and counts no opening. It is the shell's word to its own service, no part of any address a person sees, and not for an embedding host.

### `{prefix}/pages/agent/*` and `ReviewClient.agent` — agent pairing

The pairing routes are internal, as `edit/*` is: an embedding host need not offer them, and their shapes may
change (the mdviewer maintainer's decision, #s993). What an embedder may rely on is `ReviewClient.agent`, an
optional `AgentApi` (`packages/web/src/agent.tsx`): a client without it shows no pairing. Its `keep` and `move`
are optional too, so a client written before them still works; one without `move` shows no move question.

## The note record

One JSON object per note, the same on the wire and in the sidecar:

```json
{
  "id": "ann-mtk9c8ad-p4hk",
  "path": "docs/embedding.md",
  "rev": "6db2f14e91ebdf07a003dc5a98998c4f1ef17767",
  "blob": "61fb8f68e449fa77ffceea7a91e1011d8bf3c417",
  "created": "2026-09-02T15:33:12.101Z",
  "author": "hong@aries-black",
  "type": "comment",
  "status": "open",
  "body": "Yes, it does",
  "anchor": {
    "exact": "Does",
    "prefix": "e host team, before the spike\n\n- ",
    "suffix": " the host have revision history for",
    "start": 16395,
    "end": 16399,
    "trail": ["One Origin, No Iframe", "8. Questions for the host team, before the spike"],
    "space": "source",
    "side": "to"
  },
  "replies": [{"author": "agent@host", "body": "…", "at": "…"}],
  "resolvedBy": {"note": "what was done", "commit": "795b26b…"}
}
```

- `id` — the host may mint one; the CLI does. Its shape is `(ann|shr|dft)-[\w-]+`: `ann-`, `shr-` or `dft-` and then letters, digits, `_` or `-`. The local viewer refuses an `annotations/<id>` request whose id has any other shape before it reads the document's notes: 400, or 404 where no route takes that request. The team service takes only `ann-` and `shr-` ids on those routes: a valid prefix with any other suffix on Share (`ann-`) or Hide (`shr-`) is refused with 400 before mdrev-cli is called, as the local viewer refuses a bad id; an unsupported operation or a `dft-` draft id is 404, and no id starting with `-` reaches mdrev-cli (#s2087).
- `rev` — the git commit the note was taken on; `WORKTREE` for an uncommitted file. `blob` — a content snapshot of the document as the reviewer saw it, written to the git object store; with it a note is mapped *exactly* through later edits, without it every reader falls back to searching for the quote. The CLI writes both.
- `fromRev` — only on a note on struck text (`anchor.side: "from"`): the older revision of the redline it was taken on. Its offsets index that revision's text, and `blob` is that text; `rev` stays the revision on screen. The viewer sends it and the CLI snapshots it.
- `anchor` — `exact` is the quoted text; `start`/`end` are offsets into the Markdown **source** (`space: "source"`); `prefix`/`suffix` are the 32 characters around it; `trail` is the heading path; `side` is `to` for text in the newer revision of a redline and `from` for struck text, which exists only in the older one. A host filing a note by hand may send `exact` alone with zero offsets; the CLI locates it.
- `whole: true` — a note on the whole document, from the conversation in the page's corner (#s1319): its anchor is the one empty anchor (`exact` `""`, offsets 0), it is placed beside no words and never orphaned. `session`, only on such a note, is the page's short id for one conversation (letters, digits, `-` and `_`, at most 64), which groups its notes. Both are optional, and a note without them reads as it always did.
- `status` — `open`, `resolved`, `wontfix`. `resolvedBy.note` is what the closer said; `resolvedBy.commit` is the commit that answered it, which is where the reasoning lives.
- An agent's words say so: a reply an agent wrote carries `agent: {name, host}` — which agent, on which computer — and so does a close (`resolvedBy.agent`); the viewer draws them as the agent's, "claude on aries-black, for Hong", never as the person's. A reopen with something to say is a reply with `event: "reopened"`. A reopen also moves the close it undoes into `replies`, so a later close never replaces it: a reply with `event: "resolved"` or `"wontfix"`, at the time of that close, its words in `body`, the commit it named in `commit`, and its `agent` and `device`; `resolvedBy` is only ever the close that stands (#s5811). A note reopened by an older mdrev still holds its close in `resolvedBy`, and closing it again moves that close into `replies` as `resolved`.
- Words given with a reopen of a note that is open already are a plain reply, with no `event`; sent again, they are there once (#s6869).
- Optional, and kept by every mdrev that rewrites a record it did not write: `ref`, the branch the note was filed on; `personal: true` on a note filed on a computer joined to a team's service, which syncs it with that service for its owner alone; `device`, the computer that filed it when that was not a signed-in browser — on a note, a reply, a close (`resolvedBy.device`) and an edit, stamped by the host that knows which computer sent it, never taken from the sender's word. A record keeps any field it does not know, whichever mdrev rewrites it.
- `draft` on a reply: an agent's answer to a shared thread, written in service mode on the note that asked, for its person to share — `{id: "dft-…", kind: "reply" | "resolve" | "reopen" | "thread", re, commit, shared?}`: what it would be, the record it answers (none for a new thread at the note), the commit at HEAD when it was written, and, once shared, the record it became.
- `saveId` — the page's name for the Save that filed the note (#s209), or the Send that wrote a reply (#s212), kept on a local or personal note or reply and, for a shared thread, only in the machine's outbox entry, never in the store. `retried: true` is in the answer to a create or a reply, never in the record: the Save had filed the note, or the Send written the reply, already, and nothing new was written — a note's changed words are applied as an edit, and a reply's changed words are another reply (#s212).
- `notPushed: {on, at}` is in a listing's answer, never in the record: the note was closed with a commit the host does not have yet — answered on that computer, at that time — and the viewer says "answered on <computer>, not pushed" until the commit arrives.
- `localOnly: true` is in a listing's answer, and a create's, never in the record: in a checkout in service mode, the note is not personal — filed on a file Git does not track, or before the checkout entered service mode — so it stays on this computer and never syncs, and the viewer says "on this computer only" on its card (#s4932). A host out of service mode never sends it.

## The sidecar, and whether it travels

`<checkout>/.mdrev/annotations/<path-to-doc>.md.jsonl`, one record per line: append on create, rewrite on change. mdrev writes a self-ignoring `.mdrev/.gitignore` beside it because a local review is private; a host whose notes are meant to be shared with the mdrev application on other machines **deletes that marker and commits the sidecars** — that is the switch, and the marker says so. Two changes to one document's notes at the same moment take turns: every mdrev-cli command that changes notes holds `<sidecar>.lock` beside the file from its read to its write, for milliseconds, so a host that writes through mdrev-cli needs no lock of its own; one it has does no harm. What the lock says is mdrev's own and may change. A host leaves it alone, and one that commits the sidecars keeps `*.lock` out of its commits. A program that writes the sidecar itself, or an mdrev from before this, is kept apart from nobody. Two clones are git's ordinary merge of a line-per-record file.

**A rename, and which hosts follow it.** The sidecar sits at the name the document had when its notes were filed, and `git mv` leaves it there. A host that answers `GET {prefix}/annotations` by running `mdrev-cli notes list` follows for free: the CLI walks every record forward through the checkout's rename history and answers with the notes of the *document*, whatever it was called when each was filed. A host that reads the sidecar by path does not, and its readers lose their notes on a rename until it follows the history itself. mdrev's own two hosts follow. Not a conform check: the runner cannot rename a document in a host's checkout to find out.

## The policy to send with the page

A host that serves other people's Markdown sanitises it — the guest does, by default, showing raw HTML as code and dropping executable link schemes — and sends a Content-Security-Policy so that anything that slipped through could not run. The guest needs this much and no more:

```
Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline';
  img-src 'self' data: blob: https: http:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'
```

Scripts only from the host's origin — the bundle ships as files, and the host's own mount script must be a file too, not inline. `style-src 'unsafe-inline'` is the one allowance: mermaid, KaTeX and shiki all write inline styles. `mdrev-v2` sends exactly this header, and its page, diagrams, formulas and code render under it with no violation.

## Checking a host

```
mdrev-cli conform --url http://localhost:8080/docs/api/mdrev --path docs/guide.md --root /srv/docs
```

Every route, every shape, the refusals, and the round trip: it files a note through the host's routes, finds it in the sidecar with the same code `mdrev --notes` uses, closes it, and deletes it. Optional parts a host lacks are reported as skipped, never as failures. Exit 0 conforms.

`--root` names the COLLECTION, and a host holding more than one needs it: it is
sent as `root` on every request, exactly as the section above requires, and
without it every route asks for `--path` in whichever folder the host happened
to start with. That is the one failure worth recognising on sight, because it
does not look like itself — a wrong (or missing) collection is refused, not
404ed, so a checker that cannot name the collection reports a wall of 403s and
reads as though the host were broken. `conform` now says so at the bottom of
such a run. A host that gates its reads needs `--cap` as well, and a capability
is minted for one `(collection, path)` pair, so the two have to agree:

```
mdrev-cli conform --url https://wiki.example.com/docs/api/mdrev \
  --path team/guide.md --root /srv/collections/team \
  --cap "$(the capability that host minted for team/guide.md)" \
  --header "cookie: session=…"
```

`--root` doubles as the checkout whose sidecar the round trip reads, which only
a host running beside this process has; when it names nothing on this machine
that one check reports as skipped, and the contract checks are unaffected.
