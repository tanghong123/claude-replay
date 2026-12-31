# The browser suite

Running it on Linux and on a Mac, the harness every case uses, the case files and their ports, the rendering audit, the width study, scratch roots, and the hazards a case must avoid. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

**The suite runs on Linux, and a Mac runs only the cases with a macOS half** (#s833, the owner,
2026-12-04: headless Chrome on Linux, the Mac's cases once a day). On Linux
`scripts/browser-suite.sh` runs the whole suite in 16 even shares at once (#s1320; `--shares N`
for another number, on either system). Share I of N is what CI's leg I of N runs
(`scripts/browser-leg.sh`, below): every N-th case of the whole suite, so the shares stay even and
each case runs in exactly one. A case takes its binary's one lock (`harness::serial`), a lock of
its process, so a process runs a binary's cases one at a time; binary by binary the suite took as
long as its longest binary, and two binaries were most of it (on 2026-12-26 scenarios took 6,498 s
and browser_follow 5,439 s, every other binary ended within 500 s), where 16 shares ran all 1,041
cases in 20 min 29 s on the owner's build box, each share 924 to 1,229 s with a browser of its own.
A share fails when a binary in it ran another number of cases than it was handed, and the run fails
when the shares' counts do not add up to the suite; the run names each failing case, and its logs
are `target/browser-suite/share-<I>.log`. A run that names a binary, a filter (`-- <case>`) or
`--jobs` goes binary by binary as before, every binary at once, and so does a run on a Mac without
`--shares`. On Linux the cases' scratch always goes in a folder of its own under `/tmp` (the suite
hands it to each share with `browser-leg.sh --scratch`),
removed at the end once a failed case's root is moved to `target/browser-suite/kept/`: `target/`
may be too deep a path for Chrome's singleton socket (`TMPDIR` holds it there, 107 bytes at most),
and Codex native mode refuses a socket below a folder another user could replace, which `/tmp`
(root's and sticky) is not and the build box's `/apsara` (another account's) is. That `/tmp` must
allow running files (the harness runs a herdr stand-in from a case's root), so a box whose `/tmp`
is `noexec` cannot run the suite. It moved only for a deep `target/` before #s948, so
a checkout with a short path (a worktree named `wt`) failed three native_mode cases, the server read
as stopped. It prints each
binary's result and the failing cases' names, and an interrupt ends every process still below it: each is
held (SIGSTOP) before its children are looked for, so none starts another while the script makes its list, a
leg the next binary (#s1329) or a cargo the one it was asked for (#s1333). It looks again until they are gone,
for about two seconds, as one that missed its signal may have started another. Each is known by its start
time too, and is told to end only while held and still the same one: a Mac gives an ended process's number
to another program within a second or two at times, and a list of bare numbers held that one's children.
One whose parent had ended before is below it no more, and on no list.
`scripts/browser-mac-only.sh` runs the cases whose macOS half no Linux run checks (`--list` names
them, and `every_case_with_a_macos_half_is_listed_for_the_mac`, a plain test CI's `cargo test
--all` runs, holds that list to the cases that name a `target_os`, both ways); they run once a
day on main (the recurring task #s837), and for a change to macOS-specific code.
**A script a case runs is written by `harness::write_script`**, never by `std::fs::write` (#s1287): Linux
refuses to run a file any process still holds open for writing, and a child another case starts
meanwhile holds a copy of the descriptor. `tests/written_scripts.rs` reads every crate for the usual spelling of that:
a file written by `fs::write` or `File::create` and, at most 40 lines below, given a `0o7..` mode by `from_mode` in
`set_permissions`. It doesn't see any other (a `chmod` child, `set_mode`, mode `0o555`, `OpenOptions`), so those are the
author's to avoid.
`tests/harness/mod.rs` is the kit
every case uses: `Stores` (a hermetic world of agent stores under the case's scratch root —
nothing a case measures comes from this machine's sessions), record builders and
`long_session`, `Monitor::spawn` (`agent-monitor` on the case's fixed port, reaped on drop; a missing binary
PANICS naming the build — never a silent skip, which is how a blank shell once passed as
13/16; a port another listener holds moves the monitor to one the kernel has free, with a
stderr line naming the holder, and the spawn waits for the monitor's own "serving" line, so a
case reads its address from the handle — `url`, `remote_url`, `port` — and never writes the
number into one, which `no_case_writes_a_monitor_port_into_an_address` checks; scratch stays
named for the number asked, #s495; each case asks for a number no other case names, since the
build box runs the binaries at once and a shared one moves a case off its own (#s1074, which
gave the cases that shared one ports from 9401 up, and native mode's from 19849 up):
`no_two_cases_ask_for_the_same_monitor_port` finds every function that takes a port by a `u16`
or `(u16, u16)` parameter and follows each call's port to a number, through its `let`s and
tables, what the function was given and a struct's `port:` field, and fails on a number two
cases reach and on a port it cannot follow (a struct field in shorthand, `{ port }`, it does
not read). Write the
number in the case, or in a helper only one case calls: a helper that picks among several by an
`if` reads as giving each to all its callers; a restart under an open page is `Monitor::respawn`,
which brings the same monitor, its environment and arguments, back on the port the page is on, or
fails at once naming that port's holder: a second `Monitor::spawn` on the case's number would
move again, away from the tab), `chrome_tab()` — a browser with timer throttling off AND its first tab, the one way a
case opens one (#343: `first_tab` launches again, up to four times with a stderr line each,
when a fresh browser gives no tab — ~220 of ~230 failures across fifteen suite runs were that
one error, "The event waited for never came", in runs of up to 22 cases; such a browser is
dead, not slow, so waiting longer on it cannot help) — `track_idle` (#351, installed by every
scenario page before its scripts: it knows every timer, interval, frame callback, fetch and body
read the page has pending, and `window.__settle(ms)` resolves once nothing is due before the
deadline AND two frames have passed since the last change; scenarios' `settle()` waits on it,
capped at the old 700 ms — validated over 1,488 settles with no change after an early return; a
tab rendering lazily, #204, gives no frames and so waits the full 700 ms as before;
`CR_SETTLE_CHECK=<file>` re-runs that validation, `CR_PROFILE=<file>` times the settles) — `until`
(panics with what it saw), and the
two-surface vocabulary (`Surface::{Classic, AppShell}`, `turn_at_top`, `at_tail`, `scroll_by`,
`jump_to_end`, `open_last_fold`, `LiveGrowth`). `tests/browser_follow.rs` holds the
structural cases (the html server's viewport contract; `the_app_shell_*` on ports 2831–2836). `tests/files.rs` holds #272's file affordances on the app shell (2811–2814) and #374's handed
files on a phone (2933), `tests/jump_no_match.rs` the ⌘K jump-to's empty line and how the open
dialog follows the session list (3225–3232, 3256 and 3257), `tests/conversations.rs` that box's search
in all conversations and where its rows land (3401–3409 and 3412–3416), and
`tests/unsigned.rs` the unstamped-path case on both pages (2815) — its own binary, because the
signing key is read once per process and that case needs none; a case
that clicks a reveal wraps the page's `fetch` so `/__reveal` is recorded, never sent — `open -R`
must never run on the machine the suite runs on. `tests/scenarios.rs` holds scenarios written ONCE and run against BOTH pages —
the classic page (the html server's `export.js`) is the reference, the app shell is held to
the same assertions (ports 2851+). `tests/rendering_audit.rs` is the #174 rendering-control
audit (ports 2951+), and it is a different instrument from a scenario: it serves the DERIVED
corpus (`html_export::audit::audit_jsonl`, every `BlockKind` variant and every body part),
snapshots EVERY longhand computed property of EVERY element under a record root, toggles one
control, and diffs — so a control's reach is MEASURED rather than read off the stylesheet, and
a rendering nobody remembered is inside the quantifier by construction. Its claims are written
as predicates ("`−` changes `font-size` on every element inside a `[data-code]` container and
on no element outside one"), never as selector lists, and each is verified by mutation in both
directions. It also compares the two pages as a SET DIFFERENCE over cells keyed
`<record id>|<group>` (a cell both pages draw where only one page's control reaches it is an
equivalence gap, and the failure names the record, the role and the page that missed it), and
asserts that a press whose effect set is EMPTY does not move the reader — at two widths and two
themes, because cascade bugs hide at a narrow window and colour rules hide in the other theme.
Arming PROVES the page is quiet first: a page still settling moves properties on its own, and
the instrument cannot tell that from a control. Run it alone with `cargo test -p
claude-replay-browser-tests --test rendering_audit -- --ignored`. A case on EITHER surface whose failure is a QUEUED bug carries
`known_red_<task>` in its name: the gate skips it, the fix removes the marker, and the case
is never weakened (the classic page is the reference, not an oracle — #71 is a classic-page
bug the harness found). Scroll/viewport changes to `export.js` or `codex-ui/` extend the
scenarios; a served module the shell imports must be registered in `ui::asset()` (an
import-closure test walks the graph and checks every named import exists). The crate sits
OUTSIDE `default-members` — its `headless_chrome` dep is the heaviest thing the workspace
compiles, so the LOCAL root gates (`cargo test`, `cargo clippy --all-targets`) never resolve
it; CI's `cargo test --all` compiles it, its clippy step lints it with `--all` (#318), and the
`browser` job runs it (its one result, `browser (real Chrome)`, is a required check on main
since 2026-11-30, Hong's choice on #s787 after #s770 measured it). The job has eight legs, each on
a runner of its own and each `scripts/browser-leg.sh <index> <count>` (#s1171): a leg lists the
whole suite, sorts it by binary and name and takes every eighth case from its index, so the legs
stay even as files grow, and a new case or file runs in exactly one. It fails when a listing fails
or a binary ran another number of cases than it was handed, and its last lines name each failing
case (`browser-leg: failed: <binary> <case>`). `--list` prints a leg's share and runs
nothing (`scripts/browser-leg.sh --list 3 8`), which tells you the leg a case is in, and the share
of the same number when the suite runs in eight. Read Chrome's console
before diagnosing a "timed out waiting for …" on a shell:
`chrome --headless=new --enable-logging=stderr --v=0 <url>` prints `CONSOLE … Uncaught …`.
**The width study (#s517)** is a study, not a gate: `cargo run -p claude-replay-browser-tests
--example study_widths -- [--only <text>]` (after the release build CLAUDE.md's browser bullet names; port 3517) drives the
app shell at a row of window sizes and the session view at a row of host-pane sizes, mouse and
touch, the right pane shut and open, on the harness's hermetic world, and writes
`target/study-widths/<run>/`: `report.md` (per cell the layout classes, each part's box, the
chrome's controls a pointer cannot reach, how far what the view draws reaches past its edges, the
text column), `contact.html` and an MP4 sweep per surface, which needs `ffmpeg` (without one the
run says so at its start and skips only the videos). Each cell starts from a neutral page of the
monitor's origin with storage cleared; a control in a layer parked by its own state (the shut
pane, the shut drawer) is not checked and is listed in the cell's
JSON. A cell the probe could not measure is flagged everywhere and the run exits 1. It is an
example so the suite's `--ignored` runs never take it in; run it before and after a layout change
to see what moved.

**A case that reads the session TREE must say so**: the builders stamp a fixture in a fixed past
hour, so it lands in the Idle bucket and the app shell's default filter (Active recently +
Blocked, #202) leaves it out — `harness::show_every_session(&tab, url)` writes the shell's own
remembered set and reloads. Fixtures that must be placed relative to now use `harness::at`,
`rfc3339` and `rfc3339_secs_ago`; `CR_FIXTURE_DAY=YYYY-MM-DDTHH` pins the clock for a bisect.
Waiting on the outline's drawers is `harness::until_drawers_settle` — the app's own settled
signal (each open body painted at the height it declared), because `drawers-animating` clears
260 ms after a toggle while the paint can land a second later, which reads exactly like a
drawer that never opened.
**A tap in the drawer waits until its target holds still and is what the tap would meet** (#s1445): the
drawer counts as open once it has slid in, while its rows may still be folding open, and a tap on Search
then met something else. `phone_tap`, in `jump_no_match.rs` and in `browser_follow.rs` (#s1466), waits for
both, and `jump_no_match.rs`'s finger case holds the fold off to show it.
**A phone search case waits until the page has heard a move, never for a fixed time** (#s1425): after a
typing, a step or a wheel with `until_moves_land`, after bringing the transcript up or down with
`put_output_at` or `bring_transcript`. A loaded box can deliver a move's scroll event 0.7 s after it.
Till then the page has not marked its process groups anew, and a turn draws a marked group anew and
keeps any other; and a case that counts the scroll events of its next phase counts that one too.
`scrolls_come_late` plays such a box.

**A case that narrows the window past 1180px waits for `harness::until_preview_parked`** before
it hit-tests anything: below that width the preview panel stops being a grid column and becomes
a fixed overlay at z-index 50 that parks itself off-screen over a .22s transition, and a resize
can start that transition late — measured, 600 ms after a resize to 820px the panel still sat at
`translateX(0)` across the middle of the window, so a control under it (the transcript filter
popover is z-index 48) failed its hit test and read as a control something had painted over
(#211). Wait for the window to reach the new width first, or the wait answers about the old
layout.
**Headless Chrome now and then draws one frame a second on a loaded box** (#s1402): `requestAnimationFrame`
answered after 1,013ms, twice in a row, while the page's timers ran on, never 16ms late, with no long
task. A case that plays a glide frame by frame is then no glide, and says nothing about one.
`scenarios.rs`'s flick cases run in `on_whole_flicks`, which starts such a try over from a fresh page,
three at most. A pause the page's own timers stood still in too is no such pause and fails at once, and
so does one that comes after something was already wrong: the next try might not show it. A scroll event
comes with a frame too: a case that scrolls in steps and counts what the engine heard waits for each
step to be heard, not for a time (#s1434: 16 steps 90 ms apart made two events).

**A CDP key press the page does not `preventDefault` never comes back up** (#270): with this
headless Chrome one unhandled `x` became 2,177 trusted keydowns in 300 ms and kept repeating into
fields typed later, whatever the keyUp carried and with no page code involved. A case asserting a
key did NOTHING calls `harness::quiet_keys` first; a case typing INTO a field asserts `contains`.
A killed run used to leave its browsers behind — a SIGKILL runs no `Drop` and macOS has no
PDEATHSIG — and sixty such processes once exhausted the machine and took the session's
background jobs with them. `chrome()` now names each profile `cr-browser-chrome-<launching
pid>-<n>` under the workspace scratch and reaps, at launch, any marked process whose owner pid
is gone. Both halves of the mark are required, so a suite running in parallel is never in range
and the developer's own Chrome cannot be (#141). The profiles live under the scratch's
`chrome.noindex/` (`harness::browser_profiles_root`, #s391), because Spotlight skips a folder
named `.noindex` and read every write a browser case makes otherwise: over the 15 `files.rs`
cases `mds_stores` and `mds` spent 118 s of CPU with the profiles straight under `target/`, and
19 s under `chrome.noindex/`, about what an idle window of the same length costs.
**A case's browser is a `harness::Chrome`** (#s614), headless_chrome's `Browser` behind a
guard: Chrome keeps a singleton folder in the system temp folder (`getconf DARWIN_USER_TEMP_DIR`,
whatever `TMPDIR` says) and removes it only when it exits on its own, and the crate's own drop
SIGKILLs it, so every launch left one (75,886 on one Mac). The guard sends SIGTERM and waits for
the process to exit before that drop (Chrome removes the folder first; on Linux it keeps it, in
`TMPDIR`, the workspace's scratch, where `scripts/sweep-scratch.sh`'s age rule clears it), and the
reapers SIGTERM a browser before they SIGKILL it.
A launch through `harness::first_tab` is one whatever launched it; `CR_PROFILE` rows say how each
end went.

A full run leaves ~3.4 MB — except the browser
harness's roots (`cr-browser-follow-<pid>-<case>`, `cr-browser-state-<pid>`,
`chrome.noindex/cr-browser-chrome-<pid>-<n>`), one per case per run and ~0.3 GB for a walk over a long
session. A case that PASSES removes its own as its `serial()` guard goes (#s142: a day's suites
had left 741 of them, 13.6 GB); a failed case keeps its root for diagnosis, as `CR_KEEP_SCRATCH=1`
keeps every root (where `scripts/browser-suite.sh` moved the scratch under `/tmp`, it moves a
failed case's root to `target/browser-suite/kept/` before it removes that folder). The root holds each monitor's stderr (`monitor-<port>.stderr`, #s410): its
refusal lines, and every owner wait of Codex native mode that refused or took over a second (the
harness sets `AGENT_MONITOR_TRACE_OWNER`), which a native-mode case failing under load needs. What is left the sweep prunes by the LIVENESS of the pid in the name, not by
age (#205: the age rule had kept 43 GB of them after one day's runs); a running suite's roots are
never in range, so the sweep (or `scripts/sweep-scratch.sh` alone) is safe beside a live run. Everything else goes by age.
