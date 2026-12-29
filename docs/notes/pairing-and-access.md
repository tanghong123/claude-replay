# Pairing, and who may read the monitor

Gzip across a network, the origin gate, tailnet names and relays, the pairing cookie, pairing from the page, and the Home Screen icon. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**Gzip** (#313, `serve.rs` `gzip_for`) is for a
client ACROSS A NETWORK only — a `Host` that is not the loopback, as `tailscale serve` hands the
monitor — so the local desktop is byte-for-byte what it was; the case
`a_phone_over_the_tailnet_reads_the_session_gzipped` reaches it as `phone.test`. That same `Host` is
why the gate must know the tailnet name (#331): `origin_ok` (the DNS-rebinding and cross-site guard
every file read and every write asks) knew only the loopback, so a PAIRED phone was told "reading
local files requires pairing". The monitor hands the gate `pair_phone::trusted_hosts(port)`: the
names this machine's `tailscale serve` relays to THIS port, plus any `AGENT_MONITOR_TRUSTED_HOSTS`
lists — never a `*.ts.net` wildcard, and only a relay the tailnet alone reaches that serves the monitor
alone (#s170, the owner: no setup opens it to Funnel, and nothing else is served at its name and port,
across the background and every foreground serve; another app there would share the monitor's origin). No reply waits on `tailscale` (#s151): the names are read in the
background from startup and again on a miss at most every 30 s, each read bounded at 3 s and a failed or
timed-out one keeping the names before it; only a check in the first 2 s waits, for the first read. And the
verdict is asked only for a request a route answers — a refusal or a public file goes out without it. On Linux the gate
also admits a VERIFIED same-user loopback peer without the cookie (D3b, `/proc/net/tcp`); macOS cannot
verify one. `AGENT_MONITOR_TOKEN_ONLY=1` turns that leg off for a paired gate — stricter only — and
the browser suite sets it on every paired monitor, so a case's unpaired browser is refused on Linux
as on macOS (#366). An UNPAIRED gate that trusts tailnet names (the monitor's) refuses a request a
relay on the machine brought (#s417): one carrying a relay's headers (`X-Forwarded-For`,
`X-Forwarded-Host`, `Forwarded`, `Tailscale-User-Login`, which a client behind `tailscale serve`
cannot take off; past the 8 KiB header cap the gate still reads 64 KiB more for those names, more
than that past the cap counts as relayed, and so does a header section the peer cuts short before
its blank line) or a `Host` that is not a loopback name (parsed: `127.evil.example` is not one).
`tailscale serve` connects from the loopback and macOS cannot verify that peer, so an unpaired
monitor behind it gave every device on the tailnet its reads, and the GETs with side effects
(`/api/ignore`, a stamped `/__reveal`), with no token. The refusal names pairing; a tunnel's
`Host` is a loopback one, a public file stays public, and a gate trusting no tailnet name
(`agent-replay --html`) is unchanged (`an_unpaired_gate_refuses_a_request_relayed_under_a_tailnet_name`).
A raw relay (`tailscale serve --tcp`) sends no headers, so **while any relay reaches the port an
unpaired gate admits no loopback peer it cannot verify** (#s422, Hong's choice on #s419): on macOS
that is every peer, the Mac's own browser included, so a monitor `tailscale serve` relays to must be
paired to be read at all. The relay check (`AuthGate::with_relay_check`, from
`pair_phone::tailnet_checks`) answers from the same background read as the trusted hosts, but counts
every relay to the port, which the trusted names do not (`relays_to`: any `Proxy` or `TCPForward`
anywhere in the serve setup, at any path, open to Funnel or not, beside another app or not, each
target read as tailscale reads it, with a known scheme or as `http://` plus the value, its port
after the last colon for a dial, and one whose port is not a number counting as a relay; the one
miss left is a target the owner writes that reads as another valid port both ways), or a name
`AGENT_MONITOR_TRUSTED_HOSTS` lists (the browser harness removes it from every monitor but the ones
that set it). The port is the one served (`ServedPort`, #s1409): under `--port 0` the reads wait for the
bind, where they once looked for a relay to port 0. Until a read has succeeded it says a relay may be there, and a read that timed out
keeps what the last one found; a `tailscale` that exits at once with a failure (Tailscale stopped)
is no relay and keeps the trusted names (#s170). An unpaired monitor reads the tailnet again on a
clock of its own (every 30 s, every 5 s until a read has said), so a relay set up while nobody
connects is seen within one interval and no reply waits on `tailscale` (#s151). A verified peer (Linux) and a paired gate are unchanged
(`an_unpaired_gate_refuses_an_unverified_peer_while_a_relay_reaches_its_port`). The pairing
cookie is named for the token it carries — `cmauth-` and eight hex digits of the token's SHA-256
(`cookie_name`, #350) — because a cookie is scoped to the HOST, not the port: while every gate wrote
`cmauth`, agent-metrics' `serve --phone` (this gate since #317, a token of its own) replaced the
monitor's cookie and the owner was told the monitor was not paired. The legacy `cmauth` is still read (admitting only on this gate's token) and is
answered with the gate's own. It is `SameSite=Strict`, which a browser WITHHOLDS from a navigation
that did not start on the site (a link in another app; the owner met it on a phone after saving a
file, #341), so a refused PAGE load gets `HttpResponse::refusal_page`: it reloads once from itself
— same-site, so the cookie comes along — bounded by a 10 s sessionStorage stamp, then shows the
host's refusal words; fetches keep the plain 401, and each refused page load is one stderr line
(never the token), which names a legacy `cmauth` that did not match apart from the gate's own.
So is each refused WRITE (#s399, for agent-metrics #s648, whose phone's change never reached its
route): a non-GET the gate refuses, and any request a route's `deny_mutation` refuses, says its
status and which check failed (the gate's token, the method, a foreign `Host` or a foreign
`Origin`, the route's pairing check), with the `Host` and `Origin` as sent (`refused_write_line`).
The foreign header is the one the verdict's own check named (#s405): the trusted tailnet names
refresh in the background, so asking again after the reply could name the other, or none.
`deny_mutation` marks its check in a thread-local the gate reads after the route, since the route
runs on its connection's thread and `Request` (built by other crates too) gains no field; the line
is said once the reply is written. A refused read that is not a page load stays quiet.
**A browser on this machine pairs from the page** (#s618, `design/pair-from-the-page.md`, Hong's
choice A on #s605, stage 1 of 2: a PAIRED monitor; stage 2 below). `/pair` loaded as the machine's own (a loopback
peer, its own `Host` present, its own `Origin` or none, no relay's headers, the header section
whole with no line past the cap: `local_asker` in `serve.rs`) offers "Show a code" and refuses to be
framed; `POST /api/pair/ask` mints a page code and the
host's `CodeDisplay` shows it ON THIS MACHINE only (`pair_dialog.rs`: osascript's `display dialog`,
its script on STDIN, so the code is in no process's arguments), or where none can show it waits for
`agent-monitor --pair-code`, which prints only to a terminal. The reply says where, never the code;
nothing logs it. Page codes live in `<state>/page-codes`, apart from the phone's, with their own
misses and a file lock beside it (`--pair-code` is a second process): one at a time, an ask every
10 s, an hour's rest after three go unused, cleared at start (where it cannot be, no page pairing
that run). A code pairs only once its use is SAVED: unsaved, a right code reads as a miss and stays
good, and a miss burns nothing, so a guess bound never rests on a write that failed (a right PHONE
code too pairs only once saved, on every gate with phone codes); a lock file that cannot be taken changes nothing at
all. A display started for a code used meanwhile is taken down. A code a link carries (`/pair#code=…`,
posted `?from=link`) is a phone code, never judged against a page code. The gate is unchanged without
`with_page_pairing`. No test raises a real dialog: the harness sets `AGENT_MONITOR_PAIR_DIALOG=0`
and the cases read the code from the monitor's state dir; the dialog's own tests run a stand-in.
**On a monitor not yet paired, the code pairs the monitor too** (#s619, stage 2, the design's 4.6).
An unpaired gate made `with_turning_on(<the host's token file>)` answers `/pair`, `/api/pair/ask`
and `/api/pair` to this machine's own request only, and for page codes only: no phone code is good
before the token exists, and a code a link carried is never judged against a page code. `/pair`
says, before its button, that pairing this browser makes the monitor require pairing for every
browser and tool. A confirmed code's use is saved first; then the token file is read or created
(`control::read_or_create_token_at`: 0600, one lock beside it, written whole by a rename, never
rotated, the one path `--pair` takes too, so two pairings at once end with one token); then the
gate's `PairLatch` takes THAT token; and only then is the cookie set. A token that cannot be saved
leaves the monitor unpaired and sets no cookie, and a file at the token path that holds no token it
can read (not a regular file, over 4 KiB, unreadable, not one word a cookie can carry) is an error,
never replaced. Each request reads the latch ONCE and is ruled by that answer throughout, so a
pairing on another thread cannot let it pass the unpaired leg and then skip the relay check; the
file's write and the latch's set are one turn, which a take-up of the file waits for. The latch is set once and every holder reads it per
request, so the switch needs no restart: the gate requires the token (with
`AGENT_MONITOR_TOKEN_ONLY`, read for every gate now, the token alone), the page says paired
(`routes::Frontend.paired` and native mode's page read the latch), `/pair` answers as a paired
monitor's, the unpaired relay clock (#s422) stops, and one stderr line says the monitor is now
paired (`control::now_paired_line`, never the token). An unpaired gate also takes up a token its
file holds now at the start of each request, so `agent-monitor --pair` against a running unpaired
monitor takes effect on the request that opens the page with it (#s604's restart note is gone).
`--pair-code` prints a code for an unpaired monitor too. A request already admitted before the
switch, a stream included, runs on. Write mode's help offers "Pair this browser" (a button to
`/pair`) to a reader at the monitor's own machine (`handle.local`), on a monitor not yet paired and
for a browser without the token alike, and never over several machines (the native app, which
holds each machine's pairing itself, #s816). The cases are `an_unpaired_monitor_*` in `serve.rs` and in
`claude-monitor/tests/startup_output.rs` (the real binary, both ways in), and
`pairings_at_once_end_with_one_token`.
**The page saves to a Home Screen as itself** (#320): the tab icon's green mark, square and opaque
(`claude-monitor/src/icons/`, rendered from `app-icon.svg` by `scripts/render-app-icon.sh`), named by
the app shell's head with a manifest and the label "Agent Monitor"; iOS also asks the root
for `apple-touch-icon.png` on its own. Those files are the ONLY paths
the gate answers unpaired (`ui::PUBLIC_ASSETS` → `AuthGate::with_public`, GET only), because a phone
fetches the icon itself and may not carry the pairing cookie. The manifest says `display: browser`,
which on iOS 26 decides nothing (#s111, measured on the 26.4 Simulator, a `browser` and a `standalone`
manifest each on two hosts): Add to Home Screen offers "Open as Web App", on by default, for either;
the app gets a COPY of Safari's cookies for its host at that moment (none on `localhost`) and keeps
its own from then on. So a phone paired in Safari before the page is saved opens the app paired, and
one saved first, or whose cookie later goes, pairs inside the app, where `/pair` is in its scope.
