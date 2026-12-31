# 在你的网站里接入 mdrev

[English](embedding-quickstart.md)

> 这份说明有人从空项目照着完整走过，走不通和要猜的地方已经改在这里。哪一步和这里写的不一样，多半是说明的问题。

mdrev 是一个 Markdown 文档查看器，可以嵌进你自己的网页。接上以后，读者在你的网站里就能看文档、看两个版本之间改了什么、直接改、存回你的数据库，还能选中文字写批注。你要准备两样：Node 24 以上，和你自己的登录。

接入用的 SDK（开发包）**还在实验阶段，每次发布都可能变**。它在 mdrev 的嵌入发布包里，和查看器、写批注用的命令行 mdrev-cli 放在同一个文件夹。这份说明对应的版本是 `1.1.109`。

## 哪些事归你，哪些事归 SDK

```mermaid
flowchart LR
  subgraph B[读者的浏览器]
    V[mdrev 查看器<br/>显示、编辑、合并]
  end
  subgraph S[你的服务端]
    R[SDK：mdrevRoutes<br/>回答查看器的请求]
    A[你写：谁在看<br/>能不能看、能不能改]
    D[你写：读文档、列版本<br/>比较和存一步做完]
  end
  DB[(你的数据库)]
  N[(批注文件夹)]
  V -- 带着你的登录 cookie --> R
  R -- 每个请求都问 --> A
  R --> D
  D --> DB
  R -- 通过 mdrev-cli --> N
```

箭头是请求的方向。

| 事情 | 你的网站 | SDK 和查看器 |
|---|---|---|
| 登录、谁能看、谁能改 | 你判断 | 每个请求都来问你，不让的就拒绝 |
| 文档和版本存在哪 | 你的数据库 | 不碰数据库，只调你写的几个函数 |
| 两个人同时改 | 存的那一条语句里带上比较，不一致就不存 | 在后存的人的浏览器里合并；改到同一处时让人选 |
| 批注 | 给一个文件夹 | 读写批注；文字改了以后，找到批注原来说的是哪几个字 |

## 从空项目走到能看、能改、能批注

例子是一个只有一篇文档的小网站，不用任何框架。最后的目录是这样：

```text
my-docs-site/
  package.json          你写
  store.js              你写：文档存在哪
  server.js             你写：登录、权限、网页
  public/app.js         你写：把查看器放进网页
  public/app.css        你写：给查看器一个高度
  vendor/mdrev-embed/   第 2 步放进来的发布包：SDK、查看器和 mdrev-cli
my-docs-data/           运行后自动生成：数据库和批注，和项目并排
```

### 第 1 步：建项目

```bash
mkdir -p my-docs-site/public my-docs-site/vendor/mdrev-embed
cd my-docs-site
```

`package.json`：

```json
{
  "name": "my-docs-site",
  "private": true,
  "type": "module",
  "engines": {"node": ">=24"}
}
```

### 第 2 步：把发布包放进来

两种办法选一种，拿到的是同一个文件夹，都不用构建。

**用 Homebrew** — Mac。发布包在 `mdrev` 这个应用里，要用的是其中这几样：

```bash
brew install tanghong123/tap/mdrev
for part in bundle docs embed-sdk mdrev-cli.js package.json; do cp -R "$(brew --prefix mdrev)/libexec/$part" vendor/mdrev-embed/; done
```

**直接拿压缩包** — Linux 服务器、容器、CI，Mac 也可以：

```bash
curl -fLO https://github.com/tanghong123/homebrew-tap/releases/download/mdrev-1.1.109/mdrev-embed-1.1.109.tar.gz
tar xzf mdrev-embed-1.1.109.tar.gz -C vendor/mdrev-embed --strip-components 1
```

用到的是这几样：`embed-sdk/` 是 SDK，`bundle/` 是查看器，`mdrev-cli.js` 用来写批注。文件夹要保持完整：SDK 启动时会读自己的 `agent-guide.md`，`mdrev.js` 会从自己旁边加载 `bundle/` 里的其余文件，样式也由它加载。SDK 没有别的依赖，不用 `npm install`。

**这时应该看到**：`ls vendor/mdrev-embed` 里有 `bundle`、`embed-sdk`、`mdrev-cli.js`、`package.json`，还有别的几样。版本号写在 `vendor/mdrev-embed/package.json` 里，第 6 步要对。

### 第 3 步：写文档的存取，`store.js`

SDK 通过这几个函数拿你的文档，只有 `read` 必须有：

| 函数 | 返回什么 | 不写会怎样 |
|---|---|---|
| `read(path, rev?)` | `{text}`，可以再带 `version` 和 `mtimeMs`；没有这篇就是 `null` | 必须有 |
| `revisions(path)` | `[{rev, date, author, subject}]`，新的在前；`date` 是 ISO 8601，`subject` 是版本列表里那一行说明 | 看不到两个版本之间改了什么 |
| `save(path, text, base, by, about?)` | 存上了是 `{saved: true, version}`，没存是 `{saved: false, current}` | 文档只读 |
| `list()` | 所有文档的名字 | 查看器里不能切换到别的文档。`canRead` 不让看的，SDK 不会列出来 |
| `asset(path)` | `{bytes, type}`，没有就是 `null` | 文档里的图片不显示，见附录 |

`by` 是谁在存，就是下一步 `who` 返回的那个人。`about.subject` 是这次改动的一句说明，只有配对的 agent 来存时才有。

`path` 是文档的名字，像 `guides/setup.md`：不能以 `/` 开头，不能有 `..`，以 `.md` 结尾才按 Markdown 显示。`rev` 是版本号，格式由你定。这里用 Node 自带的 SQLite。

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

  // 新建一篇文档和它的第一个版本；已经有了就不动
  create(path, text, author) {
    const now = new Date();
    this.inOneStep(() => {
      const made = this.db
        .prepare('INSERT OR IGNORE INTO docs (path, text, sha256, updated_ms) VALUES (?, ?, ?, ?)')
        .run(path, text, sha256Hex(text), now.getTime());
      if (Number(made.changes) === 1) this.addVersion(path, text, author, '第一版', now);
    });
  }

  // 一个事务：要么都写进去，要么都不写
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

  // 不给 rev 就是现在的文字；给了就是那个版本的文字；没有就回 null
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

  // 新的在前
  async revisions(path) {
    return this.db
      .prepare('SELECT n, author, subject, at FROM versions WHERE path = ? ORDER BY n DESC')
      .all(path)
      .map(r => ({rev: `v${r.n}`, date: r.at, author: r.author, subject: r.subject}));
  }

  // base 是读者开始改时那份文字的 SHA-256（一串由文字算出来的指纹，差一个字就不同）。
  // 库里还是那份才存：比较和写入是同一条 UPDATE，新版本和它在同一个事务里
  async save(path, text, base, by, about) {
    const now = new Date();
    const version = this.inOneStep(() => {
      const done = this.db
        .prepare('UPDATE docs SET text = ?, sha256 = ?, updated_ms = ? WHERE path = ? AND sha256 = ?')
        .run(text, sha256Hex(text), now.getTime(), path, base);
      return Number(done.changes) === 1 ? this.addVersion(path, text, by.name, about?.subject ?? '在网页里保存', now) : null;
    });
    if (version) return {saved: true, version};
    const current = await this.read(path);
    if (!current) throw new Error(`没有这篇文档：${path}`);
    return {saved: false, current};
  }
}
```

换成你自己的数据库（PostgreSQL、MySQL 等）时，SQL 和驱动的写法照你的来，三条规则不能变：

- **比较和写入是同一条语句**：`UPDATE … WHERE path = ? AND sha256 = ?`，看它改了几行。先查一次、再写一次，中间别人存的内容就会被盖掉。PostgreSQL 用默认的隔离级别就行；级别更高时冲突会抛错，要接住，照样回答 `{saved: false, current}`。
- **`UPDATE` 和写新版本在同一个事务、同一个连接里。** 用连接池时，先取一个连接再开始。
- **`read` 返回的文字和版本号要是同一刻的。** 数据库允许别人在两次查询之间写入时，用一条查询取出来。

已有的文档要先补两样：一列 `sha256`，用 SDK 的 `sha256Hex` 算好；一条第一版的版本记录，不然现在这份文字在历史里查不到。你的数据库做不到第一条，就整个去掉 `save` 函数：文档变成只读，看和批注照常。

**这时应该看到**：还没有东西可看，下一步启动时才会建库。

### 第 4 步：写服务端，`server.js`

登录这一段是假的，只为了能跑起来，上线前换成你自己的。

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
// 第 2 步放进来的：SDK、查看器，和写批注用的 mdrev-cli
const RELEASE = join(here, 'vendor', 'mdrev-embed');

// 数据库和批注。放在项目外面：批注文件夹不能在别的代码的 git 仓库里
const DATA = process.env.DATA_DIR ?? resolve(here, '../my-docs-data');
mkdirSync(DATA, {recursive: true});
const store = new DocStore(join(DATA, 'docs.sqlite'));
store.create('guides/setup.md', '# 新电脑准备\n\n先装 Node 20，再用 npm 装依赖。\n\n装完跑一次构建，确认没有报错。\n', 'Ann');

// 假登录：换成你自己的。浏览器只拿到一个随机编号，它是谁记在服务端
const PEOPLE = {
  ann: {id: 'ann', name: 'Ann', editor: true},
  bo: {id: 'bo', name: 'Bo', editor: true},
  cy: {id: 'cy', name: 'Cy', editor: false},
};
const sessions = new Map();
const personOf = req => sessions.get(/(?:^|;\s*)session=([^;]+)/.exec(req.headers.cookie ?? '')?.[1]) ?? null;

// 查看器要的一切都在 /api/mdrev 下面，由 SDK 回答
const mdrev = mdrevRoutes({
  prefix: '/api/mdrev',
  store,
  access: {
    // 三个都可以是 async，去查你的数据库
    who: req => personOf(req), // 返回 {id, name}；没登录返回 null
    canRead: (who, path) => true, // 换成你的规则。不写这一项，登录的人就都能看全部文档
    canEdit: (who, path) => PEOPLE[who.id]?.editor === true, // 按 id 现查，原因见「安全」。不写这一项，谁都不能改
  },
  notes: {cli: [process.execPath, join(RELEASE, 'mdrev-cli.js')], root: join(DATA, 'notes')},
  onSaved: e => console.log(`${e.by.name} 把 ${e.path} 存成了 ${e.version}`),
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
  '/static/sdk/browser.js': 'vendor/mdrev-embed/embed-sdk/dist/browser.js', // SDK 给网页用的只有这一个文件
};
function staticFile(pathname) {
  if (FILES[pathname]) return join(here, FILES[pathname]);
  if (!pathname.startsWith('/static/mdrev/')) return null;
  const dir = join(RELEASE, 'bundle');
  const file = resolve(dir, decodeURIComponent(pathname.slice('/static/mdrev/'.length)));
  return file.startsWith(dir + sep) ? file : null; // 不许跳出这个目录
}

// 网页只能运行本站的脚本，文档里混进来的脚本跑不起来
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
<html lang="zh-Hans">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>我的文档站</title>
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
    res.writeHead(303, {location: '/', 'set-cookie': `session=${id}; Path=/; HttpOnly; SameSite=Lax`}); // 上线用 https，再加 Secure
    return res.end();
  }
  if (url.pathname !== '/') return html(res, '<p>没有这个页面。</p>', 404);

  const who = personOf(req);
  if (!who) {
    const buttons = Object.values(PEOPLE).map(p => `<button name="person" value="${p.id}">以 ${esc(p.name)} 登录</button>`);
    return html(res, `<form method="post" action="/signin">${buttons.join(' ')}</form>`);
  }
  const path = url.searchParams.get('path') ?? 'guides/setup.md';
  const config = JSON.stringify({path, reader: who.id}).replace(/</g, '\\u003c');
  html(
    res,
    `<header>我的文档站 · ${esc(who.name)}</header>
<div id="viewer"></div>
<script type="application/json" id="config">${config}</script>
<script type="module" src="/static/app.js"></script>`,
  );
}

createServer(async (req, res) => {
  try {
    if (await mdrev(req, res)) return; // 是查看器的请求，SDK 已经答完
    await site(req, res); // 其余是你自己的网站
  } catch (e) {
    console.error(e);
    if (!res.headersSent) res.writeHead(500);
    res.end();
  }
}).listen(PORT, '127.0.0.1', () => console.log(`http://127.0.0.1:${PORT}/`));
```

启动，再开一个终端试一下没登录会怎样：

```bash
node server.js
```

```bash
curl -i 'http://127.0.0.1:8080/api/mdrev/text?path=guides/setup.md'
```

**这时应该看到**：第一个终端打印出网址（可能还有一行 SQLite 是实验功能的提示，不影响）。第二个终端是 `401`，正文里有 `"reason":"signed-out"`：没登录就拿不到文档。

用 Express 的话，顺序是：你的登录在前，它在中间，解析请求体在后。

```js
app.use(yourSession); // 先认出是谁，who 里才能写 req => req.user
app.use((req, res, next) => mdrev(req, res).then(took => took || next(), next)); // 不要写成 app.use('/api/mdrev', …)，前缀会被 Express 去掉
app.use(express.json());
```

### 第 5 步：把查看器放进网页

`public/app.js`：

```js
// public/app.js
import {embedMdrev} from '/static/sdk/browser.js';

const config = JSON.parse(document.getElementById('config').textContent);
const el = document.getElementById('viewer');

// 读者在查看器里换了文档，地址栏跟着换
el.addEventListener('mdrev:navigate', e => {
  history.replaceState(null, '', `/?path=${encodeURIComponent(e.detail.path)}`);
});

await embedMdrev(el, {
  bundle: '/static/mdrev/mdrev.js',
  contract: '/api/mdrev', // 接口的前缀，和 server.js 里的 prefix 一样
  path: config.path,
  reader: config.reader, // 登录的人。不给就没有「编辑」，看和批注照常
  locale: 'zh-Hans', // 或 'en'
});
```

`public/app.css`：

```css
html, body { height: 100%; margin: 0; }
body { display: flex; flex-direction: column; font-family: system-ui, sans-serif; }
header, form { padding: 10px 16px; }
#viewer { flex: 1; min-height: 0; } /* 查看器要有高度，不然是一片空白 */
```

### 第 6 步：看、改、存、写批注

打开 `http://127.0.0.1:8080/`。

| 做什么 | 这时应该看到 |
|---|---|
| 点「以 Ann 登录」 | 「新电脑准备」这篇文档，上面有一条工具栏；工具栏最右边是第 2 步那个版本号 |
| 点「编辑」（文档名右边的铅笔），把 `Node 20` 改成 `Node 24`，按 ⌘S（Windows 按 Ctrl+S）或点「提交」 | 工具栏写着几点提交的，例如「15:54 提交」；终端打印 `Ann 把 guides/setup.md 存成了 v2` |
| 刷新网页 | 还是 `Node 24` |
| 点「修订」（「当前版本 ▾」右边，挨在一起的两个图标里左边那个） | `Node 20` 划掉，`Node 24` 标成新增 |
| 点「净稿」（右边那个） | 回到现在的全文，没有标记 |
| 点「阅读」（打开的书），选中几个字，按 `a`，写一句话，按 ⌘↩（Windows 按 Ctrl+Enter） | 那几个字标了底色，正文右边多了一个带铅笔的圆按钮，窗口最右边多了一个小圆点。点那几个字，批注打开，署名 Ann；`../my-docs-data/notes/.mdrev/annotations/guides/setup.md.jsonl` 里多了一行 |
| 换一个浏览器，用 Cy 登录 | 能看，没有「编辑」 |

工具栏上多数按钮只有图标，鼠标停一下就显示名字和用处。

查看器打开时是「净稿」：只有现在的全文。这时「当前版本 ▾」左边写的是「截至」，点数字看到的是旧版本的全文，不是改动；要看改了什么，先点「修订」。点了以后同一个地方变成「最近」，数字是往回比几个版本，`1` 就是和上一个版本比。多数笔记本屏幕放不下这些字，看到的是两个图标，「•••」和一个钟（窗口 1440 px 宽就是图标；开了配对以后，1760 px 宽也还是）：鼠标停在「•••」上，数字就出来；钟是按时间选，比如最近一小时。

控制台里不应该有红色的报错：`embedMdrev` 只向 `mdrevRoutes` 要它有的东西。

到这里就接通了。接下来把假登录、`canRead`、`canEdit` 和 `store.js` 换成你自己的。

「提交」就是存进你的数据库，和 git 无关。「编辑」旁边的选项里有「自动提交」，默认开着：点「阅读」时会顺手存一次，不是边打字边存。关掉它，没存的字留在这个浏览器里，下次打开这篇还在。

**只想让人看**：`store` 只写 `read`（要看修改就加 `revisions`），不写 `canEdit`，去掉 `notes`，网页里不传 `reader`。网站不用登录的话，`who` 对谁都返回同一个 `{id: 'guest', name: '访客'}`。

## 两个人同时改，后存的不会悄悄盖掉先存的

Ann 和 Bo 都从 v2 开始改：

1. Bo 先存。库里还是 v2，存成 v3。
2. Ann 再存，带的是 v2 的 SHA-256。你的 `UPDATE` 一行也没改到，`save` 回答 `{saved: false, current}`，`current` 是 v3 的文字。
3. SDK 把 v3 发回 Ann 的浏览器。改的不是同一处，查看器把两边合起来再存，得到 v4，里面两个人的改动都有。
4. 改的是同一处，查看器先出一条提示，Ann 的文字原样不动。点「合进来」以后，Ann 再为这一处选留自己的，还是用 Bo 的；选好之前什么都不存。没选上的那句不在新版本里：Bo 的在 v3 里还查得到，Ann 的没进过数据库，想留就先抄下来。

其实 Ann 多半不用等到存的时候才知道：网页开着时，每 6 秒问一次有没有新版本。

这不是多人实时协作：看不到对方的光标，也不会逐字同步。

## 安全：权限只由你的服务端决定

- **身份只从你的会话里取。** 网页传来的 `reader` 不能当身份用。它只管两件事：要不要显示「编辑」，和这个浏览器里没存的字算谁的。服务端根本收不到它。
- **每个请求都会问 `who` 和 `canRead`，打开和保存时再问 `canEdit`。** 规则只写在这一处。
- **`canRead` 收到的文档名，就是读者请求里写的那个。** 如果你的库把两种写法当成同一篇（不分大小写的数据库或硬盘就是这样），规则也要这样认。不然 `guides/pay.md` 不让看，换成 `Guides/Pay.md` 就能看。例子里的 SQLite 区分大小写，没有这种第二个名字。
- **`canRead` 和 `canEdit` 要按 `who.id` 现查权限，不要把权限放进 `who`。** 读者配对了 agent 的话，agent 的请求用的是配对那一刻记下的 `who`，里面的权限可能早就收回了。
- **两个默认值要记住。** 不写 `canRead`，登录的人能看全部文档；不写 `canEdit`，谁都不能改。
- **能看的人就能写批注。** SDK 没有单独的批注权限：能看这篇文档的人都能写、回复、关闭批注，也能改和删别人的批注（开了配对以后，只有写的人能改和删）。要更严，就在调 `mdrev` 之前自己拦下：

  ```js
  // 例子：只有能编辑的人才能动批注。要用解析过的 pathname 判断，不要直接比 req.url
  const {pathname} = new URL(req.url, 'http://localhost');
  if (req.method !== 'GET' && pathname.startsWith('/api/mdrev/annotations') && !personOf(req)?.editor) {
    res.writeHead(403, {'content-type': 'application/json'});
    return res.end('{"error":"你不能在这里写批注。"}');
  }
  ```

- **只能放在服务端的**：数据库、会话表和 `my-docs-data/` 文件夹。文件夹里除了批注，还有文档当前文字的副本、每条批注是谁的账号写的，和一把 SDK 自动生成的密钥，用来证明批注是从你的网站写的。这些都不要放进能从网上下载的目录。
- **`store` 或你的规则抛的错不会回给浏览器。** 读者只拿到 500 和一句固定的话；错误本身记在你服务端的错误日志里，那一行以 `mdrev:` 开头。
- **网页要带上例子里的 CSP**（浏览器的安全策略，规定网页能运行哪里的脚本）。查看器会去掉文档里的脚本，CSP 是第二道。
- **上线用 https**，会话 cookie 用 `HttpOnly`、`Secure`、`SameSite=Lax`。

## 出错了怎么查

读者的字不会因为存不上就没了：它们留在这个浏览器里，关掉标签页再打开还在，存上了才删。

打开浏览器的开发者工具，在 Network 里找 `text?path=…&base=…` 那条 `PUT`。没有这一条，说明还没到存的时候：页面上有「合进来」或让你选的卡片，就先选完；然后按一次 ⌘S 再看。有的话，看状态码和正文里的 `reason`；正文里没有 `error` 也没有 `reason`，那是你前面的网关或代理回的，不是 SDK。

| 看到 | 原因 | 怎么办 |
|---|---|---|
| 401 `signed-out` | `who` 返回了 null | 登录过期，或 cookie 没带上。重新登录后再存 |
| 403 `may-not` | `canRead` 或 `canEdit` 不让 | 查你的规则 |
| 403 `not-text` | 库里的文字以 BOM（一个看不见的文件头字符）开头 | 把它去掉再存回库里 |
| 409，偶尔一次 | 别人先存了 | 正常，查看器会合并后再存 |
| 409，每次都是 | 库里记的 `sha256` 和文字对不上 | 用 SDK 的 `sha256Hex` 算；别在入库时改换行或去空格 |
| 404 `gone` | `read` 返回了 null | 文档被删了或改了名 |
| 413 `too-large` | 超过上限，默认 4 MiB | 给 `mdrevRoutes` 传 `textMaxBytes`；网关的上限也要够 |
| 500 | 你的 `store` 或某条规则抛了错 | 看服务端的错误日志，那一行以 `mdrev: a request failed` 开头 |

其他常见的：

| 看到 | 原因 | 怎么办 |
|---|---|---|
| 网页一片空白，控制台没有报错 | 放查看器的元素没有高度 | 给它 `flex: 1; min-height: 0`，或写死一个高度 |
| 网页一片空白，控制台说 `mdrev.js` 或 `chunks/…` 加载失败 | 没有整个拷过去，或 `.js` 的类型不对 | 整个目录放在同一个前缀下；`.js` 用 `text/javascript` |
| 没有「编辑」 | 四种可能：没传 `reader`；`canEdit` 没写或返回 false；`store` 没有 `save`；文档以 BOM 开头 | 看 `stat?path=…` 的回答里 `edit` 是不是 true。是 true 就查 `reader` |
| 贴图时提示「图片没有加入」 | SDK 还不收贴图；文字照常能存 | 图片用链接 |
| 启动时报找不到 `agent-guide.md` | `embed-sdk` 没有拷全 | 按第 2 步把整个文件夹拿过来 |
| 批注存不上，502 | mdrev-cli 没跑起来，或者跑到一半出错 | 看服务端的错误日志，那一行以 `mdrev: mdrev-cli failed` 开头；多半是 `vendor/mdrev-embed` 不完整 |
| Express 下批注存不上，400 | 请求体先被 `express.json()` 读走了 | 把 `mdrev` 放到它前面 |
| 发给 agent 时说「网站没有记下这段话是谁写的」，403 `no-record` | 这条批注是用旧版本的 SDK 写的，或者被别的账号改过字 | 重写一条再发 |
| 开了配对以后，某条批注谁都改不了、也删不掉，说「分不清是谁写的」，403 `no-record` | 记着每条批注是谁写的那个文件（批注的 `.mdrev-state` 文件夹里的 `note-writers.json`）读不出来，或者服务在写进去之前就停了，或者这条批注是绕过网站放进文件夹的 | 文件读不出来时，服务端的错误日志里写着是哪个。换回一份好的（要和批注一样新），再重启；不要删掉它。这段时间网站别的功能照常。没有好的副本，看表格下面 |
| 重启以后，配对全没了 | 存配对的文件（`stateFile`）读不出来 | 服务端的错误日志里写着是哪个文件。重新配对就行，新的配对存在它旁边的另一个文件里；把坏文件移走再重启，就又只有一个文件 |

**`note-writers.json` 没有好的副本时**，用下面的办法让那些批注重新能改。这是最后一招。先停服务，把这个文件另存一份，然后：

- 文件读不出来，或者没有了：里面只写 `{"v":1,"adopted":true,"writers":{}}`。
- 文件读得出来，只是丢了几条：里面的名字不要动，把 `"since"` 连同它的值删掉，并确认有 `"adopted":true`。

再启动服务。文件读不出来的那段时间，新记下的在 `note-writers.meanwhile.json` 里，服务会自己收进来；如果日志说这个文件也读不出来，把它移到别处再启动，里面记的就丢了。代价是：开着配对时，凡是文件里没有写的人的批注，能在这篇文档上写批注的人都可以改、可以删；这些批注也不能发给 agent，要重写一条才能发。

## 附录

### 还不能做的

- 从 npm 这样的包仓库安装。升级就是把 `vendor/mdrev-embed` 整个删掉，用新版本再做一次第 2 步，并且看一眼新版本的 `embed-sdk/README.md`，你用到的选项有没有变。SDK、查看器和 mdrev-cli 要来自同一个版本，所以才放在一个文件夹里。
- 停下打字就自动存。每存一次就是一个版本，所以只在读者要存的时候存。
- 贴图上传。
- 改名。文档换了 `path`，在 SDK 看来就是另一篇，批注不会跟过去。

### 上线时要带什么

- 你的项目，包括 `vendor/`；把 `server.js` 里的 `127.0.0.1` 和端口换成你的。
- 机器上要有 Node 24。不需要 git：文档放在 git 仓库里才用得到它。不用在那里构建什么：`vendor/mdrev-embed` 在 macOS 和 Linux 上是同一份。
- 一个不会丢的磁盘文件夹，用 `DATA_DIR` 指过去。批注只能存成文件，不能存进你的数据库；备份时把它一起备份。备份或搬走之前先停服务，并且整个拿走，隐藏的 `notes/.mdrev-state` 文件夹也要带上：每条批注是谁写的，记在那里面。这个文件夹不要在任何代码的 git 仓库里，否则批注会被当成那个仓库里文件的批注。
- **批注和配对只能开一个进程。** 它们的先后顺序记在进程里，两个进程同时写同一篇的批注会丢。所以开了批注的话，整个网站开一个进程最省事；发布新版本时，也先停旧的再起新的。没开批注可以开多个，先后由你的数据库把关，但例子里的 SQLite 写法只照顾了一个进程。

### 后端不是 Node

SDK 只有 Node 版。别的语言要自己实现同一组接口：读和批注的见 [contract.md](contract.md)；保存和配对的，在 `vendor/mdrev-embed/embed-sdk/dist/` 里 `server.d.ts` 和 `agent.js` 的开头，一条一条写着（英文）。网页那一半（第 5 步）照用。

### 文档里的图片

给 `DocStore` 加一个函数，图片就能显示。`guides/setup.md` 里写 `![](pic.png)`，这里收到的 `path` 就是 `guides/pic.png`：

```js
async asset(path) {
  const row = this.db.prepare('SELECT bytes, type FROM files WHERE path = ?').get(path);
  return row ? {bytes: row.bytes, type: row.type} : null; // type 例如 'image/png'
}
```

`files` 表（`path`、`bytes`、`type` 三列）由你建，图片也由你放进去。同一条权限规则也管图片：`canRead` 会收到图片的路径。

### 检查接口有没有接对

用例子的地址，从浏览器的开发者工具里抄出 `session` 的值：

```bash
node vendor/mdrev-embed/mdrev-cli.js conform \
  --url http://127.0.0.1:8080/api/mdrev --path guides/setup.md --header 'Cookie: session=<你的值>'
```

它会逐个接口检查，写一条测试批注再删掉。每行开头 `✓` 是对了，`–` 是没做的可选接口，`✗` 是错了；最后一行是 `conforms` 就对了。有三行是 `–`，都正常：`changed`、`recent-changes` 这两个是可选接口，SDK 不提供；还有一行「the note is in the sidecar …」，加了 `--root` 才检查，给文档放在 git 仓库里的网站用。它不检查保存，保存用第 6 步试。检查时，你的服务会打印一行 `mdrev: the page said: …page.conform-check…`，是在试页面用来报告出错的那个接口，正常。

### 让读者配对自己的 agent（实验功能，可能会变）

读者可以让自己电脑上的 agent（Claude Code、Codex 这类编程助手）来处理他写的批注：agent 读批注、改文档、回复。要先开着批注，再加两处。`/mdrev-agent` 下面的请求也由同一个 `mdrev(req, res)` 回答；agent 不带你的登录 cookie，前面有登录网关的话，要放行这个前缀：

```js
// server.js，mdrevRoutes 的参数里
pairing: {
  agentPrefix: '/mdrev-agent',
  agentOrigin: 'https://docs.example', // agent 访问你网站的地址，必须是 https；只有在同一台电脑上试时可以用 http://127.0.0.1:8080
  stateFile: join(DATA, 'pairings.json'),
},
```

```js
// public/app.js，embedMdrev 的参数里
pairing: true,
```

重启服务端，刷新网页，重新登录（例子把会话记在内存里，重启就没了；重新登录之前，还开着的旧网页会在控制台报几条 401，正常），然后：

| 做什么 | 这时应该看到 |
|---|---|
| 点工具栏上的「与智能体配对」（地方不够时写「配对」；窗口窄于约 600 px 时没有这个按钮） | 一张卡片，里面有一句话，以「请用 mdrev 与这篇文档配对」开头，带着一个地址 |
| 点「复制」，把这句话发给你的 agent（Claude Code 或 Codex 的一个会话） | 几秒后，这个按钮变成 agent 的名字和「在监听」。那句话只能用一次，10 分钟后过期；过期了再点一次 |
| 写一条批注，按 ⌘↩ | 批注直接发给 agent。它改完文档会存成新版本、回复这条批注，再把它关掉。刚回复的几秒里，网页可能先用橙色写着需要你回应，因为 agent 回复了；等一下就变成已解决 |
| 点开配对以前写的批注，点「发给 …」 | 也会交给 agent：「未发送」马上变成「已发给 …」；agent 正在监听、马上就取走的话，看到的是「… 已取走这条批注」。这些批注不会自动发 |

按钮上写「未在监听」，就是 agent 停下了：这时发出去的批注会先等着，等它重新监听再处理。agent 停下一分钟左右，按钮才会这样写。要让它重新监听，到运行它的窗口里说一声。

能发的只有自己写的批注；别人写的，要自己写一条说明。SDK 从第一条批注起就记下每条是谁的账号写的，那时有没有开配对都一样，所以后来再开配对，以前写的也认得。

agent 拿到的是一个只管这篇文档的令牌（一串只有它知道的密码），每次请求仍然要过 `canRead` 和 `canEdit`，读者没有的权限它也没有。开了配对以后，记下了写的人的批注，就只有这个人能改和删。

### 发布包里的更多资料

- `vendor/mdrev-embed/embed-sdk/README.md`：SDK 的全部选项（英文）。
- [embedding-guide.md](embedding-guide.md)：查看器自己的选项，例如工具栏、深色模式（英文）。
- [contract.md](contract.md)：每个接口的说明（英文）。
