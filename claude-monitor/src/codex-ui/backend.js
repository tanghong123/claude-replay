// The one request layer (#s416; design/embedding.md, "The order of the work", step 1, which is
// design/monitor-hub.md's stage 0). Every request the page makes to the server that feeds it, and
// every URL to that server the page builds (a file, a reveal, a detached tab, mdrev's bundle and
// routes), goes through a BACKEND HANDLE. So the same components reach their server however the
// page was given them:
// - the monitor's own page: the page's origin, as it always was (the default handle);
// - another web app: under a prefix of its own (`/agents/monitor`), or at another origin;
// - the native app: each paired monitor through its own handle, whose base need not be HTTP (its
//   relay answers `app://d/<device>/…`).
// A handle also says whether the reader is LOCAL to that server (a reveal opens a Finder window on
// the server's machine, so only a reader there is offered one; elsewhere a file is a download, and
// a long session is read by turn, #s277) and where that server's pinned mdrev bundle loads from —
// both per handle, since one page may hold sessions of several monitors. The server paths
// themselves (`/pull`, `/records`, `/file`…) stay the contract's names, built by the shared modules
// and the callers as before; a test refuses a request or URL built from one anywhere but here.
import { revealHere } from "./shared/capabilities.js";
import { page } from "./view-root.js";

/** Whether a base names this machine: a loopback host, the test the server applies too (#313). */
function loopbackBase(base) {
  let host;
  try { host = new URL(base).hostname; } catch (_) { return false; }
  return host === "localhost" || /^127(\.\d{1,3}){3}$/.test(host) || host === "[::1]" || host === "::1";
}

/** A backend handle.
 *  - `base`: "" for the page's own origin (the default); a same-origin prefix ("/agents/monitor");
 *    an absolute origin, with or without a path ("https://mac.example.ts.net"); or a base in a
 *    scheme of a native host's own ("app://d/mac-mini"). A trailing slash is dropped.
 *  - `credentials`: how a fetch carries credentials ("same-origin", the default, sends the ambient
 *    cookie to the page's own origin only; a host that hands a token over another way says so).
 *  - `local`: whether the reader is at the server's machine. By default: for the page's own origin,
 *    `revealHere()`; for an absolute base, whether it is a loopback host; otherwise not. Kept for
 *    the native app, not offered to hosts (`HANDLE_WITHHELD` in kit.rs; the owner on #s815, #s816): the
 *    Mac app says This Mac's handle is local, so its files reveal in Finder and its long sessions
 *    read whole, where its own scheme's base would read as not local.
 *  - `mdrev`: the base that serves this server's pinned mdrev (`/mdrev/<version>/…`, `/markdown`,
 *    `/api/mdrev…`); the handle's own base unless a host serves mdrev elsewhere.
 *  - `mdrevVersion`: the mdrev release that server pins ("" for one that carries none), or a
 *    function that reads it where it is kept. A page that finds its server serving another since it
 *    loaded (#s352) moves it with `mdrevMoved`, which `onMdrevMoved` hears when given.
 *  - `paired`: whether that server gates its readers behind pairing, which decides what an agent's
 *    page may run in the artifact pane (#s429: read from the handle, not the page).
 *  - `write`: whether this reader's writes reach that server's sessions (#s577): "open", else what
 *    is missing — "monitor" (the server is not paired), "browser" (it is, and this reader holds no
 *    token) or "host" (the server serves no writes). By default it follows `paired`, as writing
 *    did before the server said more.
 *  - `version`: the server's own version, when it says (a saved viewport history names it). */
export function backendHandle({ base = "", credentials = "same-origin", local, mdrev, mdrevVersion = "", onMdrevMoved, paired = false, write, version = null } = {}) {
  const root = String(base || "").replace(/\/+$/, "");
  const mdrevRoot = mdrev == null ? root : String(mdrev).replace(/\/+$/, "");
  const join = (prefix, path) => {
    if (typeof path !== "string" || !path.startsWith("/")) throw new TypeError(`not a server path: ${path}`);
    return prefix + path;
  };
  const near = local != null ? !!local : root === "" || root.startsWith("/") ? revealHere() : loopbackBase(root);
  let pinned = typeof mdrevVersion === "function" ? null : String(mdrevVersion || "");
  const gate = ["open", "monitor", "browser", "host"].includes(write) ? write : paired ? "open" : "monitor";
  return Object.freeze({
    base: root,
    local: near,
    paired: !!paired,
    /** Whether this reader's writes reach the server's sessions (#s577). */
    writes: gate === "open",
    /** What writing still needs ("monitor", "browser", "host"), or "" when it is open. */
    writeNeed: gate === "open" ? "" : gate,
    version: version || null,
    /** The mdrev release this server serves now. */
    mdrevVersion: () => (pinned == null ? String(mdrevVersion() || "") : pinned),
    /** The server was found serving another mdrev release than the page was given (#s352). */
    mdrevMoved: version => {
      if (pinned != null) pinned = String(version || "");
      onMdrevMoved?.(String(version || ""));
    },
    /** The URL of a server path (`/file?path=…`), to fetch, link or load. */
    url: path => join(root, path),
    /** `fetch` of a server path, with the handle's credentials; `init` as `fetch` takes it. */
    fetch: (path, init = {}) => fetch(join(root, path), { credentials, ...init }),
    /** The URL of one of mdrev's paths on this server (its bundle, `/markdown`, `/api/mdrev…`). */
    mdrevUrl: path => join(mdrevRoot, path),
    /** `fetch` of one of mdrev's paths on this server. */
    mdrevFetch: (path, init = {}) => fetch(join(mdrevRoot, path), { credentials, ...init }),
  });
}

/** The base of the server that served this page: the directory its address names. "" for a page
 *  at the root (the monitor's), "/agents/monitor" for one a host serves at "/agents/monitor/"
 *  (#s426), and for that host's detached tabs ("/agents/monitor/markdown?…") alike. The page's own
 *  links are written relative to it for the same reason. A page served at a prefix with no trailing
 *  slash names its parent: a host serves it at the slash. */
export function pageBase(href = typeof location === "undefined" ? "" : location.href) {
  if (!href) return "";
  try {
    return new URL(".", href).pathname.replace(/\/+$/, "");
  } catch (_) {
    return "";
  }
}

/** The handle for the server that served this page, with what the page says of it: whether it is
 *  paired (`data-paired` on the page's body), whether this reader may write (`data-write`, #s577), its version (`data-version`) and its pinned mdrev (`data-mdrev`), which the page
 *  keeps, so a move the page finds (#s352) is written there too. */
export function pageHandle() {
  const facts = () => page.body()?.dataset || {};
  return backendHandle({
    base: pageBase(),
    paired: facts().paired === "true",
    write: facts().write,
    version: facts().version || null,
    mdrevVersion: () => facts().mdrev || "",
    onMdrevMoved: version => { const body = page.body(); if (body) body.dataset.mdrev = version; },
  });
}

/** The members `assets` takes (#s595), each a string: mdrev's base, its release, the Mermaid runtime. */
const ASSET_MEMBERS = Object.freeze(["mdrev", "mdrevVersion", "mermaid"]);

/** Refuse `assets` that are not `{ mdrev, mdrevVersion, mermaid }`, three strings, the last two not
 *  empty (`who` names the caller in the refusal); none at all is fine. */
export function checkAssets(given, who) {
  if (given === undefined) return;
  if (given === null || typeof given !== "object" || Array.isArray(given)) throw new Error(`${who} takes its assets as { mdrev, mdrevVersion, mermaid }, or none`);
  for (const name of Object.keys(given)) if (!ASSET_MEMBERS.includes(name)) throw new Error(`${who} takes no asset named ${name}; its assets are ${ASSET_MEMBERS.join(", ")}`);
  for (const name of ASSET_MEMBERS) {
    if (typeof given[name] !== "string" || (name !== "mdrev" && !given[name])) throw new Error(`${who} takes its assets' ${name} as ${name === "mdrev" ? "a base, \"\" for the page's root" : "a string that is not empty"}`);
  }
}

// What the host carries itself rather than reading from the server (#s595, design/app-mount.md, "Kept
// for the native app"): mdrev's bundle and the Mermaid runtime, which the native app bundles at the
// releases the kit pins, so no code from a machine runs in its page. Null where the server serves both.
let pinnedAssets = null;

/** The assets the view loads from now, or null for none: `mdrevUrl(path)` (a path of mdrev's bundle,
 *  `/mdrev/<version>/…`), `mdrevVersion` and `mermaid`. */
export const assets = () => pinnedAssets;

/** The view says what its host carries as it mounts (`checkAssets` has refused anything else). */
export function useAssets(given) {
  if (!given) { pinnedAssets = null; return; }
  const root = given.mdrev.replace(/\/+$/, "");
  pinnedAssets = Object.freeze({
    mdrevUrl: path => {
      if (typeof path !== "string" || !path.startsWith("/")) throw new TypeError(`not a bundle path: ${path}`);
      return root + path;
    },
    mdrevVersion: given.mdrevVersion,
    mermaid: given.mermaid,
  });
}

let current = pageHandle();

/** The handle the page's components use now. */
export const backend = () => current;

/** Point the page's components at another server: a host calls it before it mounts them. */
export function useBackend(handle) {
  current = handle;
}
