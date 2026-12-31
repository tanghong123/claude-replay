# Putting mdrev in your website

[中文](embedding-quickstart.zh.md)

> Someone has walked this guide from an empty project to the end, and what did not work or had to be guessed is corrected here. Where a step differs from what is written, suspect the guide first.

mdrev is a Markdown document viewer you can embed in your own pages. Once it is in, your readers can read a document on your site, see what changed between two versions, edit it in place, save it to your database, and select words to write a note on them. You need two things: Node 24 or newer, and a sign-in of your own.

The SDK you integrate with is **experimental: it may change in any release**. It comes in mdrev's embedding release, in one folder with the viewer and mdrev-cli, the command line that writes notes. This page goes with version `1.1.109`.

## What is yours and what is the SDK's

```mermaid
flowchart LR
  subgraph B[The reader's browser]
    V[mdrev viewer<br/>shows, edits, merges]
  end
  subgraph S[Your server]
    R[SDK: mdrevRoutes<br/>answers the viewer's requests]
    A[You write: who is reading<br/>may they read, may they edit]
    D[You write: read a document, list versions<br/>compare and store in one step]
  end
  DB[(Your database)]
  N[(Notes folder)]
  V -- with your sign-in cookie --> R
  R -- asks on every request --> A
  R --> D
  D --> DB
  R -- through mdrev-cli --> N
```

Arrows show the direction of a request.

| What | Your site | The SDK and the viewer |
|---|---|---|
| Sign-in, who may read, who may edit | You decide | Asks you on every request, and refuses what you do not allow |
| Where documents and versions are | Your database | Never touches it; only calls the few functions you write |
| Two people editing at once | The statement that stores also compares, and stores nothing when they differ | Merges in the browser of whoever saves second; asks them where both changed the same place |
| Notes | You give a folder | Reads and writes notes; after the text changes, finds which words a note was about |

## From an empty project to reading, editing and notes

The example is a small site with one document and no framework. It ends up like this:

```text
my-docs-site/
  package.json          you write
  store.js              you write: where documents are kept
  server.js             you write: sign-in, permissions, the page
  public/app.js         you write: puts the viewer in the page
  public/app.css        you write: gives the viewer a height
  vendor/mdrev-embed/   the release, from step 2: the SDK, the viewer and mdrev-cli
my-docs-data/           made when it runs: the database and the notes, beside the project
```

### Step 1: make the project

```bash
mkdir -p my-docs-site/public my-docs-site/vendor/mdrev-embed
cd my-docs-site
```

`package.json`:

```json
{
  "name": "my-docs-site",
  "private": true,
  "type": "module",
  "engines": {"node": ">=24"}
}
```

### Step 2: put the release in it

Pick one way. Both give the same folder, and there is nothing to build.

**With Homebrew** — a Mac. The release is inside the `mdrev` application, and these are the parts of it you need:

```bash
brew install tanghong123/tap/mdrev
for part in bundle docs embed-sdk mdrev-cli.js package.json; do cp -R "$(brew --prefix mdrev)/libexec/$part" vendor/mdrev-embed/; done
```

**The tarball, without Homebrew** — a Linux server, a container, a CI job, and a Mac just as well:

```bash
curl -fLO https://github.com/tanghong123/homebrew-tap/releases/download/mdrev-1.1.109/mdrev-embed-1.1.109.tar.gz
tar xzf mdrev-embed-1.1.109.tar.gz -C vendor/mdrev-embed --strip-components 1
```

The parts you use are `embed-sdk/`, the SDK; `bundle/`, the viewer; and `mdrev-cli.js`, which writes notes. Keep the folder whole: the SDK reads its `agent-guide.md` when it starts, and `mdrev.js` loads the other files of `bundle/`, the stylesheet included, from beside itself. The SDK has no dependencies of its own, so there is no `npm install`.

**You should see** `bundle`, `embed-sdk`, `mdrev-cli.js` and `package.json`, among others, in `ls vendor/mdrev-embed`. The version is in `vendor/mdrev-embed/package.json`; step 6 checks it.

### Step 3: reading and storing documents, `store.js`

The SDK reaches your documents through these functions. Only `read` is required:

| Function | What it returns | Without it |
|---|---|---|
| `read(path, rev?)` | `{text}`, and `version` and `mtimeMs` if you like; `null` when there is no such document | Required |
| `revisions(path)` | `[{rev, date, author, subject}]`, newest first; `date` is ISO 8601, `subject` is the one line in the version list | Nobody can see what changed between two versions |
| `save(path, text, base, by, about?)` | `{saved: true, version}` when stored, `{saved: false, current}` when not | Documents are read-only |
| `list()` | Every document's name | A reader cannot switch to another document inside the viewer. The SDK leaves out what `canRead` refuses |
| `asset(path)` | `{bytes, type}`, or `null` when there is none | Pictures in documents do not show; see the appendix |

`by` is who is saving: the person `who` returns in the next step. `about.subject` is one line on what changed, there only when a paired agent saves.

`path` is the document's name, such as `guides/setup.md`: it cannot start with `/` or hold `..`, and it is shown as Markdown only when it ends in `.md`. `rev` is a version's name, in any form you like. The example uses the SQLite that comes with Node.

```js
// store.js
import {DatabaseSync} from 'node:sqlite';
import {sha256Hex} from './vendor/mdrev-embed/embed-sdk/dist/server.js';

export class DocStore {
  constructor(file) {
    this.db = new DatabaseSync(file);
    this.db.exec(`
      CREATE TABLE IF NOT EXISTS docs (
        path TEXT PRIMARY KEY, text TEXT NOT NULL, sha256 TEXT NOT NULL, updated_ms INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS versions (
        path TEXT NOT NULL, n INTEGER NOT NULL, text TEXT NOT NULL,
        author TEXT NOT NULL, subject TEXT NOT NULL, at TEXT NOT NULL,
        PRIMARY KEY (path, n)
      );
    `);
  }

  // A new document and its first version; one that is there already is left alone
  create(path, text, author) {
    const now = new Date();
    this.inOneStep(() => {
      const made = this.db
        .prepare('INSERT OR IGNORE INTO docs (path, text, sha256, updated_ms) VALUES (?, ?, ?, ?)')
        .run(path, text, sha256Hex(text), now.getTime());
      if (Number(made.changes) === 1) this.addVersion(path, text, author, 'First version', now);
    });
  }

  // One transaction: all of it is written, or none
  inOneStep(work) {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const done = work();
      this.db.exec('COMMIT');
      return done;
    } catch (e) {
      if (this.db.isTransaction) this.db.exec('ROLLBACK');
      throw e;
    }
  }

  addVersion(path, text, author, subject, at) {
    const last = this.db.prepare('SELECT COALESCE(MAX(n), 0) AS n FROM versions WHERE path = ?').get(path).n;
    this.db
      .prepare('INSERT INTO versions (path, n, text, author, subject, at) VALUES (?, ?, ?, ?, ?, ?)')
      .run(path, last + 1, text, author, subject, at.toISOString());
    return `v${last + 1}`;
  }

  async list() {
    return this.db.prepare('SELECT path FROM docs ORDER BY path').all().map(r => r.path);
  }

  // Without rev, the text as it is now; with it, that version's text; null when there is none
  async read(path, rev) {
    if (rev === undefined) {
      const row = this.db.prepare('SELECT text, updated_ms FROM docs WHERE path = ?').get(path);
      if (!row) return null;
      const {n} = this.db.prepare('SELECT MAX(n) AS n FROM versions WHERE path = ?').get(path);
      return {text: row.text, version: `v${n}`, mtimeMs: row.updated_ms};
    }
    const n = Number(/^v(\d+)$/.exec(rev)?.[1]);
    const row = n ? this.db.prepare('SELECT text FROM versions WHERE path = ? AND n = ?').get(path, n) : undefined;
    return row ? {text: row.text, version: rev} : null;
  }

  // Newest first
  async revisions(path) {
    return this.db
      .prepare('SELECT n, author, subject, at FROM versions WHERE path = ? ORDER BY n DESC')
      .all(path)
      .map(r => ({rev: `v${r.n}`, date: r.at, author: r.author, subject: r.subject}));
  }

  // base is the SHA-256 of the text the reader started from (a fingerprint worked out from the text: one letter more
  // or less and it differs). Store only while the database still holds that text: the comparison and the write are one
  // UPDATE, and the new version is in the same transaction
  async save(path, text, base, by, about) {
    const now = new Date();
    const version = this.inOneStep(() => {
      const done = this.db
        .prepare('UPDATE docs SET text = ?, sha256 = ?, updated_ms = ? WHERE path = ? AND sha256 = ?')
        .run(text, sha256Hex(text), now.getTime(), path, base);
      return Number(done.changes) === 1 ? this.addVersion(path, text, by.name, about?.subject ?? 'Saved on the page', now) : null;
    });
    if (version) return {saved: true, version};
    const current = await this.read(path);
    if (!current) throw new Error(`No such document: ${path}`);
    return {saved: false, current};
  }
}
```

With a database of your own (PostgreSQL, MySQL and so on), write the SQL and the driver calls your way. Three rules stay:

- **The comparison and the write are one statement**: `UPDATE … WHERE path = ? AND sha256 = ?`, then look at how many rows it changed. If you check first and write after, whatever someone else stored in between is overwritten. PostgreSQL's default isolation level is fine; at a higher one a clash throws an error, which you catch, and still answer `{saved: false, current}`.
- **The `UPDATE` and the new version are in one transaction, on one connection.** With a pool, take a connection before you begin.
- **The text and the version `read` returns are from the same moment.** Where your database lets others write between two queries, fetch both in one.

Documents you already have need two things first: a `sha256` column, filled with the SDK's `sha256Hex`, and a first version record each, or the text they hold now is not in their history. If your database cannot do the first rule, leave the `save` function out altogether: documents become read-only, and reading and notes still work.

**You should see** nothing yet: the database is made when the server starts, in the next step.

### Step 4: the server, `server.js`

The sign-in here is a pretend one, only so that the example runs. Put your own in its place before you go live.

```js
// server.js
import {randomUUID} from 'node:crypto';
import {existsSync, mkdirSync, readFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {extname, join, resolve, sep} from 'node:path';
import {DocStore} from './store.js';
import {mdrevRoutes} from './vendor/mdrev-embed/embed-sdk/dist/server.js';

const here = import.meta.dirname;
const PORT = 8080;
// What step 2 put here: the SDK, the viewer, and mdrev-cli, which writes the notes
const RELEASE = join(here, 'vendor', 'mdrev-embed');

// The database and the notes. Outside the project: the notes folder must not be inside a git repository of other code
const DATA = process.env.DATA_DIR ?? resolve(here, '../my-docs-data');
mkdirSync(DATA, {recursive: true});
const store = new DocStore(join(DATA, 'docs.sqlite'));
store.create('guides/setup.md', '# Setting up a new computer\n\nInstall Node 20 first, then the dependencies with npm.\n\nRun a build once, and check that it reports no error.\n', 'Ann');

// A pretend sign-in: put your own here. The browser gets a random number only; who it stands for is kept on the server
const PEOPLE = {
  ann: {id: 'ann', name: 'Ann', editor: true},
  bo: {id: 'bo', name: 'Bo', editor: true},
  cy: {id: 'cy', name: 'Cy', editor: false},
};
const sessions = new Map();
const personOf = req => sessions.get(/(?:^|;\s*)session=([^;]+)/.exec(req.headers.cookie ?? '')?.[1]) ?? null;

// Everything the viewer asks for is under /api/mdrev, and the SDK answers it
const mdrev = mdrevRoutes({
  prefix: '/api/mdrev',
  store,
  access: {
    // all three may be async, to ask your database
    who: req => personOf(req), // {id, name}; null when nobody is signed in
    canRead: (who, path) => true, // your rule. Without this line, everyone signed in can read every document
    canEdit: (who, path) => PEOPLE[who.id]?.editor === true, // looked up by id each time: "Security" says why. Without this line, nobody can edit
  },
  notes: {cli: [process.execPath, join(RELEASE, 'mdrev-cli.js')], root: join(DATA, 'notes')},
  onSaved: e => console.log(`${e.by.name} saved ${e.path} as ${e.version}`),
});

const TYPES = {
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.woff2': 'font/woff2',
  '.woff': 'font/woff',
  '.ttf': 'font/ttf',
  '.png': 'image/png',
  '.svg': 'image/svg+xml',
  '.txt': 'text/plain; charset=utf-8',
};
const FILES = {
  '/static/app.js': 'public/app.js',
  '/static/app.css': 'public/app.css',
  '/static/sdk/browser.js': 'vendor/mdrev-embed/embed-sdk/dist/browser.js', // the only file of the SDK a page uses
};
function staticFile(pathname) {
  if (FILES[pathname]) return join(here, FILES[pathname]);
  if (!pathname.startsWith('/static/mdrev/')) return null;
  const dir = join(RELEASE, 'bundle');
  const file = resolve(dir, decodeURIComponent(pathname.slice('/static/mdrev/'.length)));
  return file.startsWith(dir + sep) ? file : null; // never out of this folder
}

// The page runs this site's scripts only, so a script that slips in with a document does not run
const CSP = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob: https: http:",
  "font-src 'self'",
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'self'",
  "frame-ancestors 'none'",
].join('; ');
const html = (res, body, status = 200) => {
  res.writeHead(status, {'content-type': 'text/html; charset=utf-8', 'content-security-policy': CSP, 'cache-control': 'no-store'});
  res.end(`<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>My docs</title>
<link rel="icon" href="data:,">
<link rel="stylesheet" href="/static/app.css">
</head>
<body>${body}</body>
</html>`);
};
const esc = s => s.replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

async function site(req, res) {
  const url = new URL(req.url, 'http://localhost');
  const file = staticFile(url.pathname);
  if (file && existsSync(file)) {
    res.writeHead(200, {'content-type': TYPES[extname(file)] ?? 'application/octet-stream', 'x-content-type-options': 'nosniff', 'cache-control': 'no-cache'});
    return res.end(readFileSync(file));
  }
  if (url.pathname === '/signin' && req.method === 'POST') {
    let form = '';
    for await (const chunk of req) form += chunk;
    const person = PEOPLE[new URLSearchParams(form).get('person')];
    const id = randomUUID();
    if (person) sessions.set(id, person);
    res.writeHead(303, {location: '/', 'set-cookie': `session=${id}; Path=/; HttpOnly; SameSite=Lax`}); // live, over https, add Secure
    return res.end();
  }
  if (url.pathname !== '/') return html(res, '<p>There is no such page.</p>', 404);

  const who = personOf(req);
  if (!who) {
    const buttons = Object.values(PEOPLE).map(p => `<button name="person" value="${p.id}">Sign in as ${esc(p.name)}</button>`);
    return html(res, `<form method="post" action="/signin">${buttons.join(' ')}</form>`);
  }
  const path = url.searchParams.get('path') ?? 'guides/setup.md';
  const config = JSON.stringify({path, reader: who.id}).replace(/</g, '\\u003c');
  html(
    res,
    `<header>My docs · ${esc(who.name)}</header>
<div id="viewer"></div>
<script type="application/json" id="config">${config}</script>
<script type="module" src="/static/app.js"></script>`,
  );
}

createServer(async (req, res) => {
  try {
    if (await mdrev(req, res)) return; // one of the viewer's requests, and the SDK has answered it
    await site(req, res); // everything else is your own site
  } catch (e) {
    console.error(e);
    if (!res.headersSent) res.writeHead(500);
    res.end();
  }
}).listen(PORT, '127.0.0.1', () => console.log(`http://127.0.0.1:${PORT}/`));
```

Start it, then in a second terminal see what happens without signing in:

```bash
node server.js
```

```bash
curl -i 'http://127.0.0.1:8080/api/mdrev/text?path=guides/setup.md'
```

**You should see** the first terminal print the address (perhaps with a line saying SQLite is an experimental feature, which does no harm). The second shows `401`, with `"reason":"signed-out"` in the body: without signing in, nobody gets the document.

With Express, the order is: your sign-in first, this in the middle, body parsing after.

```js
app.use(yourSession); // knows who it is first, so that who can be req => req.user
app.use((req, res, next) => mdrev(req, res).then(took => took || next(), next)); // not app.use('/api/mdrev', …): Express would take the prefix off
app.use(express.json());
```

### Step 5: put the viewer in the page

`public/app.js`:

```js
// public/app.js
import {embedMdrev} from '/static/sdk/browser.js';

const config = JSON.parse(document.getElementById('config').textContent);
const el = document.getElementById('viewer');

// When the reader opens another document in the viewer, the address follows
el.addEventListener('mdrev:navigate', e => {
  history.replaceState(null, '', `/?path=${encodeURIComponent(e.detail.path)}`);
});

await embedMdrev(el, {
  bundle: '/static/mdrev/mdrev.js',
  contract: '/api/mdrev', // where the routes are: the same as prefix in server.js
  path: config.path,
  reader: config.reader, // who is signed in. Without it there is no "Edit"; reading and notes still work
  locale: 'en', // or 'zh-Hans'
});
```

`public/app.css`:

```css
html, body { height: 100%; margin: 0; }
body { display: flex; flex-direction: column; font-family: system-ui, sans-serif; }
header, form { padding: 10px 16px; }
#viewer { flex: 1; min-height: 0; } /* the viewer needs a height, or the page is blank */
```

### Step 6: read, edit, save, write a note

Open `http://127.0.0.1:8080/`.

| Do this | You should see |
|---|---|
| Press "Sign in as Ann" | The document "Setting up a new computer", with a toolbar above it; at the toolbar's right end, the version from step 2 |
| Press "Edit" (the pencil beside the document's name), change `Node 20` to `Node 24`, press ⌘S (Ctrl+S on Windows) or "Commit" | The toolbar says when it was committed, such as "Committed 15:54"; the terminal prints `Ann saved guides/setup.md as v2` |
| Reload the page | Still `Node 24` |
| Press "redline" (right of "current version ▾", the left one of the two icons side by side) | `Node 20` struck out, `Node 24` marked as added |
| Press "clean" (the right one) | The whole text as it is now again, with no marks |
| Press "Read" (the open book), select a few words, press `a`, write a sentence, press ⌘↩ (Ctrl+Enter on Windows) | The words tinted, a round button with a pencil right of the text, and a small dot at the window's right edge. Press the words and the note opens, signed Ann. One more line in `../my-docs-data/notes/.mdrev/annotations/guides/setup.md.jsonl` |
| Sign in as Cy in another browser | The document, with no "Edit" |

Most of the toolbar's buttons are icons: rest the pointer on one and it says its name and what it does.

The viewer opens on "clean": only the text as it is now. Left of "current version ▾" the toolbar then says "AS OF", and a number there shows an older version's whole text, not what changed; to see changes, press "redline" first. The same place then says "LAST", and the number is how many versions back to compare with: `1` is the version before. On most laptop screens there is no room for these words, and what you see is two icons instead, `•••` and a clock (a window 1440 px wide shows the icons; with pairing on, so does one of 1760): rest the pointer on `•••` and the numbers come out; the clock picks by time, such as the last hour.

The console should show nothing red: `embedMdrev` asks `mdrevRoutes` only for what it has.

That is the whole integration. Next, put your own in place of the pretend sign-in, `canRead`, `canEdit` and `store.js`.

"Commit" means stored in your database; it has nothing to do with git. The options beside "Edit" have "Auto commit", on by default: pressing "Read" then saves as well. It does not save as you type. With it off, words not saved stay in this browser, and are there the next time the document is opened.

**For reading only**: give `store` just `read` (and `revisions`, to show changes), leave out `canEdit` and `notes`, and pass no `reader` in the page. For a site without sign-in, `who` returns the same `{id: 'guest', name: 'Guest'}` for everyone.

## Two people editing at once: the second save never silently overwrites the first

Ann and Bo both start from v2:

1. Bo saves first. The database still holds v2, so that text is stored as v3.
2. Ann saves next, with the SHA-256 of v2. Your `UPDATE` changes no row, and `save` answers `{saved: false, current}`, where `current` is v3's text.
3. The SDK sends v3 back to Ann's browser. Where they changed different places, the viewer puts the two together and saves again: v4, with both people's changes.
4. Where they changed the same place, the viewer first shows a notice and leaves Ann's text as it is. After pressing "Bring in update", Ann chooses for that place whether to keep their own words or use Bo's; nothing is stored until then. The words not chosen are not in the new version: Bo's can still be found in v3, while Ann's never reached the database, so copy them first if they matter.

Mostly Ann learns of it before saving: an open page asks every 6 seconds whether there is a newer version.

This is not live co-editing: nobody sees the other's cursor, and words do not appear letter by letter.

## Security: only your server decides who may do what

- **Identity comes from your session alone.** The `reader` the page passes is not an identity. It does two things: it decides whether "Edit" is shown, and whose the unsaved words in this browser are. The server never receives it.
- **Every request asks `who` and `canRead`; opening and saving ask `canEdit` too.** Your rules are written in this one place.
- **`canRead` gets the document's name as the reader sent it.** If your store takes two spellings for one document, as a database or a disk that ignores case does, your rule must too. Otherwise a document closed as `guides/pay.md` opens as `Guides/Pay.md`. The example's SQLite tells upper and lower case apart, so it has no such second name.
- **In `canRead` and `canEdit`, look the permission up by `who.id` each time; do not carry it in `who`.** When a reader has paired an agent, the agent's requests use the `who` recorded at the moment of pairing, and a permission in it may have been taken away long since.
- **Remember the two defaults.** Without `canRead`, everyone signed in can read every document; without `canEdit`, nobody can edit.
- **Whoever can read can write notes.** The SDK has no separate permission for notes: everyone who can read a document can write, answer and close notes on it, and can also change and delete other people's (once pairing is on, only the writer can). To be stricter, stop the request yourself before you call `mdrev`:

  ```js
  // Example: only people who may edit can touch notes. Compare the parsed pathname, never req.url itself
  const {pathname} = new URL(req.url, 'http://localhost');
  if (req.method !== 'GET' && pathname.startsWith('/api/mdrev/annotations') && !personOf(req)?.editor) {
    res.writeHead(403, {'content-type': 'application/json'});
    return res.end('{"error":"You cannot write notes here."}');
  }
  ```

- **What stays on the server**: the database, the sessions, and the `my-docs-data/` folder. Besides the notes, that folder holds a copy of each document's current text, whose account wrote each note, and a key the SDK makes by itself to prove that a note was written through your site. Put none of these where the web can download them.
- **An error your `store` or your rules throw does not go to the browser.** The reader gets a 500 with one fixed sentence. The error itself goes to your server's error log, on a line that starts with `mdrev:`.
- **Send the page with the example's CSP** (a browser security policy that says where scripts may come from). The viewer removes scripts from documents; the CSP is the second line.
- **Go live over https**, with `HttpOnly`, `Secure` and `SameSite=Lax` on the session cookie.

## When something goes wrong

A reader's words are not lost because a save failed. They stay in this browser, are still there after the tab is closed and opened again, and are removed only once they are stored.

Open the browser's developer tools and find the `PUT` to `text?path=…&base=…` under Network. If there is none, nothing has been saved yet: if the page shows "Bring in update" or a card asking you to choose, finish that first, then press ⌘S once and look again. If there is one, look at its status and the `reason` in its body. A body with neither `error` nor `reason` came from a gateway or proxy in front of you, not from the SDK.

| You see | Why | What to do |
|---|---|---|
| 401 `signed-out` | `who` returned null | The sign-in ended, or the cookie was not sent. Sign in again, then save |
| 403 `may-not` | `canRead` or `canEdit` said no | Look at your rules |
| 403 `not-text` | The stored text starts with a BOM (an invisible character at the start of a file) | Remove it and store the text again |
| 409, now and then | Someone else saved first | Normal: the viewer merges and saves again |
| 409, every time | The stored `sha256` does not match the text | Work it out with the SDK's `sha256Hex`; do not change line ends or trim spaces as you store |
| 404 `gone` | `read` returned null | The document was deleted or renamed |
| 413 `too-large` | Over the limit, 4 MiB by default | Pass `textMaxBytes` to `mdrevRoutes`; your gateway's limit must be high enough too |
| 500 | Your `store` or one of your rules threw an error | Read your server's error log: the line starts with `mdrev: a request failed` |

Other common ones:

| You see | Why | What to do |
|---|---|---|
| A blank page, no error in the console | The viewer's element has no height | Give it `flex: 1; min-height: 0`, or a fixed height |
| A blank page, and the console says `mdrev.js` or `chunks/…` failed to load | The folder was not copied whole, or `.js` has the wrong type | Serve the whole folder under one prefix, `.js` as `text/javascript` |
| No "Edit" | One of four: no `reader` passed; `canEdit` missing or false; no `save` in `store`; the document starts with a BOM | See whether `edit` is true in the answer to `stat?path=…`. If it is, look at `reader` |
| Pasting a picture says "The picture was not added" | The SDK takes no pasted pictures yet; the text still saves | Link to pictures instead |
| At start, `agent-guide.md` cannot be found | Only part of `embed-sdk` was copied | Take the whole folder, as in step 2 |
| A note is not stored, 502 | mdrev-cli did not run, or failed | Read your server's error log: the line starts with `mdrev: mdrev-cli failed`. Most often `vendor/mdrev-embed` is not whole |
| With Express, a note is not stored, 400 | `express.json()` read the body first | Put `mdrev` before it |
| Sending a note to an agent says the site has no record of who wrote it, 403 `no-record` | The note was written with an older version of the SDK, or another account changed its words | Write the note again, then send it |
| With pairing on, a note can be neither changed nor deleted: the site cannot tell who wrote it, 403 `no-record` | The file that says who wrote each note, `note-writers.json` in the notes' `.mdrev-state` folder, does not read, or the server stopped before it could write it, or the note was put into the folder without the site | The server's error log names a file that does not read. Put back a good copy, as recent as the notes, and restart. Do not delete the file. The rest of the site keeps working meanwhile. No good copy: see below the table |
| After a restart every agent is unpaired | The file of the pairings, `stateFile`, does not read | The server's error log names the file. Pair again. The new pairings are kept beside it; move the broken file away and restart to have one file again |

**When there is no good copy of `note-writers.json`**, this lets those notes be changed again. It is the last resort. Stop the server, put a copy of the file aside, and then:

- The file does not read, or is gone: write `{"v":1,"adopted":true,"writers":{}}` into it, and nothing else.
- The file reads, and only some notes are lost: leave the names in it as they are, take out `"since"` with its value, and see that it has `"adopted":true`.

Start the server. It takes in by itself what it recorded in `note-writers.meanwhile.json` while the file did not read; should the log name that one too, put it aside and start again, and what it held is lost. What this costs: with pairing on, anyone who may write notes on a document can now change or delete each note that has no writer in the file, and none of those can go to an agent until it is written again.

## Appendix

### What it cannot do yet

- Install from a package registry such as npm. To upgrade, delete `vendor/mdrev-embed`, do step 2 again with the newer version, and read its `embed-sdk/README.md` for what changed in the options you use. The SDK, the viewer and mdrev-cli must come from the same release, which is why they come in one folder.
- Save by itself when typing stops. Each save is a version, so it saves only when the reader asks.
- Upload pasted pictures.
- Rename. To the SDK a document with a new `path` is another document, and its notes do not follow.

### What to take when you go live

- Your project, `vendor/` included; put your own address and port in place of `127.0.0.1` and 8080 in `server.js`.
- Node 24 on the machine. git is not needed: that is for documents kept in a git checkout. There is nothing to build there: `vendor/mdrev-embed` is the same on macOS and Linux.
- A folder on a disk that is not thrown away, named by `DATA_DIR`. Notes can only be kept as files, not in your database; back the folder up along with it. To back it up or move it, stop the server first and take all of it, the hidden folder `notes/.mdrev-state` included: that one holds who wrote each note. Keep it out of every git repository of code, or the notes are taken for notes on that repository's files.
- **Notes and pairing need a single process.** Their order is kept in the process, and two processes writing notes on one document at once can lose one. With notes on, one process for the whole site is simplest; when you deploy a new version, stop the old one before you start the new. Without notes you can run several, since your database keeps their order, but the SQLite code in the example is written for one.

### A server that is not Node

The SDK is for Node only. In another language you implement the same routes yourself: reading and notes are in [contract.md](contract.md); saving and pairing are described route by route at the top of `server.d.ts` and `agent.js` in `vendor/mdrev-embed/embed-sdk/dist/`. The page's half (step 5) stays the same.

### Pictures in documents

Add one function to `DocStore` and pictures show. When `guides/setup.md` says `![](pic.png)`, the `path` you get here is `guides/pic.png`:

```js
async asset(path) {
  const row = this.db.prepare('SELECT bytes, type FROM files WHERE path = ?').get(path);
  return row ? {bytes: row.bytes, type: row.type} : null; // type such as 'image/png'
}
```

The `files` table (`path`, `bytes`, `type`) is yours to make, and the pictures yours to put in it. The same rule covers pictures: `canRead` gets the picture's path.

### Checking that the routes are right

With the example's address, and the value of `session` copied from the browser's developer tools:

```bash
node vendor/mdrev-embed/mdrev-cli.js conform \
  --url http://127.0.0.1:8080/api/mdrev --path guides/setup.md --header 'Cookie: session=<your value>'
```

It checks the routes one by one, and writes a test note and deletes it. A line starts with `✓` when it is right, `–` for an optional route you do not have, `✗` when it is wrong; the last line is `conforms` when all is well. Three lines show `–`, as they should: `changed` and `recent-changes`, optional routes the SDK does not have, and "the note is in the sidecar …", checked only with `--root`, for documents kept in a git checkout. It does not check saving: try that with step 6. Your server prints one line while it runs, `mdrev: the page said: …page.conform-check…`: the check trying the route on which a page tells your server what went wrong.

### Letting readers pair their own agent (experimental, may change)

A reader can have an agent on their own computer (a coding assistant such as Claude Code or Codex) deal with the notes they write: it reads the notes, edits the document and answers. Notes must be on first; then add two things. The same `mdrev(req, res)` answers requests under `/mdrev-agent`. The agent does not carry your sign-in cookie, so a sign-in gateway in front of you has to let that prefix through:

```js
// server.js, among mdrevRoutes' options
pairing: {
  agentPrefix: '/mdrev-agent',
  agentOrigin: 'https://docs.example', // where the agent reaches your site; must be https. http://127.0.0.1:8080 works only for a try on one computer
  stateFile: join(DATA, 'pairings.json'),
},
```

```js
// public/app.js, among embedMdrev's options
pairing: true,
```

Restart the server, reload the page and sign in again (the example keeps its sessions in memory, so a restart ends them; until you sign in again, a page left open reports a few 401s in the console, which is normal), then:

| Do this | You should see |
|---|---|
| Press "pair with agent" in the toolbar ("pair agent" where there is less room; a window narrower than about 600 px has no such button) | A card holding one sentence that begins "be my co-writer for" and carries an address |
| Press "Copy" and send the sentence to your agent (a Claude Code or Codex session) | In a few seconds the button becomes the agent's name and "listening". The sentence works once and expires after 10 minutes; press the button again for a new one |
| Write a note, press ⌘↩ | The note goes straight to the agent. When it is done it has stored a new version, answered the note and closed it. For a few seconds after its answer the page may say in orange that it needs you, because the agent replied; then the note turns to resolved |
| Open a note written before pairing, press "send to …" | It goes to the agent too: "not sent" becomes "sent to …" at once, or "… took the note" when the agent is listening and takes it right away. These notes are not sent by themselves |

When the button says "not listening", the agent has stopped listening: what you send waits until it listens again. The button says so about a minute after the agent stops. Ask it to in the window where it runs.

Only your own notes can be sent; for someone else's, write a note of your own. The SDK records whose account wrote each note from the first one on, whether or not pairing is on at the time, so when you turn pairing on later it knows the earlier ones too.

The agent gets a token for this one document (a password only it knows), and each of its requests still goes through `canRead` and `canEdit`: it can do nothing its reader cannot. Once pairing is on, a note whose writer is recorded can be changed and deleted only by that person.

### More in the release

- `vendor/mdrev-embed/embed-sdk/README.md`: every option of the SDK.
- [embedding-guide.md](embedding-guide.md): the viewer's own options, such as the toolbar and dark mode.
- [contract.md](contract.md): the routes, one by one.
