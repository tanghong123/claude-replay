// A host that serves mdrev's `hold` and `resolve` alone, for the conformance check's rules on the
// size of a body (`conform_limits.rs`): at the pane's address, and at the tab's where it is given a
// limit too. A body over its address's limit gets 413 by its length, before it is read. It prints
// its base URL and serves until it is killed.
//
//   node stand_in.mjs PANE_LIMIT [TAB_LIMIT] [--host ADDRESS] [--tls KEY CERT]
import { readFileSync } from "node:fs";

const args = process.argv.slice(2);
const option = (name, n) => {
  const at = args.indexOf(name);
  return at < 0 ? [] : args.splice(at, n + 1).slice(1);
};
const [host = "127.0.0.1"] = option("--host", 1);
const [key, cert] = option("--tls", 2);
const limits = { "/api/mdrev/": Number(args[0]) };
if (args[1]) limits["/api/mdrev-review/"] = Number(args[1]);

const held = []; // the documents' texts; a document's stamp is its place here

function serve(req, res) {
  const reply = (code, body, type = "application/json") => {
    res.writeHead(code, { "content-type": type, connection: "close" });
    res.end(body);
  };
  const { pathname, searchParams } = new URL(req.url, "http://stand-in.invalid");
  // The check goes on only where the session list answers its reader.
  if (pathname === "/api/sessions") return reply(200, JSON.stringify({ sessions: [], ignoredCount: 0 }));
  const prefix = Object.keys(limits).find((p) => pathname.startsWith(p));
  const route = `${req.method} ${pathname.slice(prefix?.length ?? 0)}`;
  if (!prefix || !["POST hold", "POST resolve", "GET text"].includes(route)) return reply(404, "not served", "text/plain");
  if (route === "GET text") return reply(200, held[Number(searchParams.get("cap"))] ?? "", "text/plain");
  if (route === "POST resolve" && Number(req.headers["content-length"]) > limits[prefix]) return reply(413, "too large", "text/plain");
  const chunks = [];
  req.on("data", (chunk) => chunks.push(chunk));
  req.on("end", () => {
    const asked = JSON.parse(Buffer.concat(chunks).toString() || "{}");
    if (route === "POST hold") {
      const cap = String(held.push(asked.text) - 1);
      return reply(200, JSON.stringify({ root: "held", path: asked.name, cap, name: asked.name }));
    }
    reply(200, JSON.stringify({ caps: asked.targets.map(() => null) }));
  });
}

const { createServer } = await import(key ? "node:https" : "node:http");
const server = createServer(key ? { key: readFileSync(key), cert: readFileSync(cert) } : {}, serve);
server.listen(0, host, () => {
  const at = host.includes(":") ? `[${host}]` : host;
  console.log(`http${key ? "s" : ""}://${at}:${server.address().port}/`);
});
