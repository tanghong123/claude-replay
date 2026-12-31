# Serving local files

Capability stamps, which paths may render, files a transcript hands over, secret masking, and offering both the file and its place in the file manager. Split out of CLAUDE.md on 2026-12-08 (#s910); keep it current when you change this area. `#s…` is a task in this repository's shared queue (`taskq get`), a bare `#…` an earlier task or issue.

A served page's file links are **capability-stamped**: the renderer signs each offered path
with an HMAC (key at `<state>/file-sig-key`, 0600), and `/file` and `/__reveal` act only on a
path carrying the stamp for THAT capability. So a route acts only on what was offered, and a
reveal link cannot be edited into a byte read. `claude-replay-html/src/html_export/sig.rs` is
the whole story. Tests never touch the key or the policies on disk: the html crate's own get fixed
values under `cfg(test)`, and claude-monitor's, which link it without that, get the same through
its `hermetic-tests` feature, enabled from claude-monitor's dev-dependencies only (#s321: the
first stamp of a run minted a real key into whichever test's state dir the process-wide variable
named, racing that test's cleanup). No shipped build enables it; with it every stamp is forgeable.

**Which paths may RENDER is a setting**, `<state>/render-policy.json`:
`{"mode": "allowlist", "dirs": ["~/personal", "~/code"]}` — `mode` is `never`, `offered` (the
default when the file is absent) or `allowlist`. It governs rendering bytes into the page, not
revealing in the file manager: reveal hands over nothing and is the only thing a click can do
on the pages that render nothing inline. The effective policy is folded into `render_flavor`,
so changing it re-renders rather than leaving cached pages stamped under the old one.
The policy decides which paths get a FILE stamp, and **under an allowlist the stamp is the
authorization and the allowlist the ceiling** (#s7, the owner: "we should allow access to anything
explicitly mentioned in a transcript (and within a ceiling)"): `/file` serves a stamped path that is
still there and still under the allowlist — re-asked at serve time, since a stamp carries no policy —
wherever the session ran. Containment used to be required too, and refused the owner a file a session
in `~/code/knack` had just edited in its linked worktree `~/code/knack-work/wt-b40`. It is now the
ceiling only under `offered` (no allowlist, the default, which therefore does not widen) and the
relocation fallback (`remap_reveal`).
**A worktree of a listed repository is under the list wherever it sits** (#s1132, Hong's choice on
#s1134). An agent kept git worktrees in `~/.cache/de-aries/wt/<task>`, each a checkout of
`~/code/aries-build`, and a document it wrote there showed only in Finder. A path is under the
allowlist when one of its folders is a worktree git vouches for, of a repository under the list
(`sig::worktree_repository`): the folder's `.git` file names an entry in the repository's
`worktrees/`, and that entry's `gitdir` names the `.git` file back. Only the worktree's own folder
counts, never the folder around it. A hand-written `.git` file, a submodule's and a main checkout
count for nothing, and a worktree that holds the home folder never counts (`$HOME` resolved, so a
linked home holds too). With no home folder known (`$HOME` unset, or naming no folder) no
worktree counts at all, and the listed folders still open (#s1143): the guard fails closed. Each
case that opens a worktree gives `sig::with_home` a scratch home. Cases that give none read the
process's own (the refusals outside the worktree rule);
`the_home_folder_is_the_processs_own_resolved` is the one that checks it, and
`a_linked_home_is_read_as_the_folder_it_reaches` holds `home_from`, which that read goes through, to
resolving a linked `$HOME` (#s1148). A `.git` that is a link to a real worktree's counts for nothing
either (review #s1136): read through, a link in `~/.ssh` borrowed the worktree's record and opened
the keys beside it. The stamp when a page is drawn and `/file`'s ceiling both ask it, and
`RECORD_SCHEMA` 42 drew the cached pages again.
Containment asks whether a hosted session
EXPLAINS the path (containment: its cwd, its project, its transcript's directory, and — #283 — the
agent's own scratch for that project, `TranscriptAdapter::scratch_dirs`: for Claude
`/tmp/claude-<uid>/<project slug>/`, where a session's spawned agents keep theirs too; `<uid>` is
the transcript owner's, `CLAUDE_SCRATCH_ROOT` moves it for tests). That root sits in a temp folder
every account may write, and containment resolves links on both sides, so another account that made
`claude-<uid>` first, or a link in its place, would have had a session explain wherever it pointed:
the project's folder counts only when it and the root are each a real directory (not a link), owned
by that uid, writable by no group and no one else (#s931). Claude Code makes both with mode 700
(measured on diablo, 2026-12-09); a test's scratch is made the same way (`Stores::claude_scratch`).
**A Qoder CLI session explains its project's folder in the CLI's temp folder** (#s928; Hong on
#s930: "Offer it from the Qoder CLI temp folder"): `<per-user temp dir>/qoder-cli-<uid>/<project
slug>/`, where a command the CLI moved to the background writes its output
(`<session id>/tasks/<task id>.output`, the result's `outputFile`, which the call carries as
`ToolUse::background_output` and a page offers as #s808's note).
When a Claude Code command ends and the client kept only the end of a long output (#s1221,
`TaskDelivery::full_output`), the row of its end offers the same file the same way: stamped under
the render policy, its name leading the note. The path is never drawn as text, and a page that offers
nothing says only that the start of the output was left out.
The per-user temp dir is what the CLI's own runtime reads, `$TMPDIR`, which macOS sets to
`confstr(_CS_DARWIN_USER_TEMP_DIR)` (`/var/folders/…/T/`); the adapter asks `confstr` itself, since
a LaunchAgent has no promised `$TMPDIR` and this repository's cargo config moves it, and uses
`std::env::temp_dir()` elsewhere. Either names only this account's folder, so a transcript another
account owns explains none. On macOS that folder is the account's own (mode 700); elsewhere
`$TMPDIR` is often the shared `/tmp`, as Claude Code's `/tmp/claude-<uid>` is everywhere, so the
project's folder takes #s931's rule too (#s932): it and `qoder-cli-<uid>` each a real directory,
the transcript owner's, writable by no group and no one else. The CLI leaves both 755 under
umask 022 (measured on denali, 2026-12-09, #s936): it follows the umask, so on a Linux account
whose umask is 002 the folders are 775 and explain nothing (#s944, deferred until a Linux user of
the Qoder CLI turns up; easing it loosens a check, which is the owner's).
`QODER_SCRATCH_ROOT` names the `qoder-cli-<uid>` folder for tests (an empty one names nothing), and
`Stores::qoder_scratch` makes a test's scratch so the rule keeps it.
**A background session also explains its own job workspace** (#291): Claude Code gives every
daemon-hosted session
`<claude home>/jobs/<first 8 chars of its id>/tmp`, and an agent uses it as a scratch — one session
had built git worktrees and logs there, named on 749 of its transcript's lines. The eight
characters are a PREFIX, so the job's `state.json` must name that session (`sessionId` or
`resumeSessionId`) before its tmp counts; a sub-agent gets its ROOT session's, which is where its
parent works. The home comes from the transcript's own path — the parent of the store holding the
project slugs — never from `$HOME`, so a relocated store is followed and a test's store stays
hermetic. **A session explains its pasted images' originals too** (#324): Claude Code 2.1.283 saves
each to `<claude home>/uploads/<whole session id>/` and names the paths in an `inlined_image_paths`
record a record or two after the prompt; the fold puts each path on its image, in order and only when
the counts agree (the inline copy is a re-encoded, downscaled JPEG — 921×2000 against a 1320×2868
PNG, measured), so the image gets reveal and the app shell's pane opens the original, falling back
to the embedded copy, with a note saying so, if the original is gone. A sub-agent gets its root's uploads. A refusal says
which (`Unservable`, #s7): 410 for a file that is gone, 403 with the ceiling's words for one held
back, 404 only for a path the page never offered; the preview pane shows them as they are. A path that is gone
when the page is drawn is still offered under an allowlist, judged by its nearest existing ancestor
(`sig::resolved`, #s24): it used to get no file stamp, so a phone could only copy it. A file that went
with a Claude worktree removed after the session (`<repo>/.claude/worktrees/<name>/…`, the usual end
of a worktree whose work merged) is answered 410 naming the worktree (`X-Gone-Worktree`), and the pane
says so; nothing is shown in its place (the owner: "just say it's gone").

**A file the transcript HANDS to the reader is served wherever it lives** (#374, the owner): what an
agent sent with `SendUserFile` (unless the send failed or was declined) and what the user attached to
a prompt (`TranscriptAdapter::hands_over` — Claude: an `@`-mentioned file, a pasted image's original;
Codex: an attached image, a file declared with the prompt) carry a `Cap::Handed` stamp in
`fsig`/`att_fsig`, minted under every render policy but `never` — an allowlist narrows what a
transcript MENTIONS, and sending a file is not a mention. `/file` and mdrev's routes share one rule,
`SessionService::serve_decision`: a `File` stamp under the ceiling, or a `Handed` stamp alone, which is its
own authorization as a reveal stamp is (#79). Measured before it on the owner's machine: 35 of 88
delivered files (a film in `~/Movies`, a demo repo the session never worked in) and 10 of 10 pasted
originals (`uploads` was not allowlisted) could only be revealed or copied, which a phone cannot use.
And `/file` no longer refuses a file over its 8 MB viewer cap: it STREAMS it from disk as a download
(`HttpResponse::stream`), never shown — except that a client the mask policy covers is refused one
that reads as text (its first 64 KB decode as UTF-8), since a stream cannot be masked.

**A file the session created itself is handed over too** (#s1138, Hong's choice on #s1137: "Open
files the session created itself", after he asked on #s1133 for "a general mechanism" for what
agents write under `~/.cache`). A call naming a file the same transcript created whole carries it
(`ToolUse::own_file`), and its head offers it with a stamp of its own, `Cap::Created`, which
`/file` and mdrev's routes serve as a handed one, wherever the file lives. Created whole means a Claude `Write` whose result was no error and says
`create` (`toolUseResult.type`): its input holds the whole file, so nothing opens whose first
content the transcript has not shown. A `Write` whose result says `update` overwrote a file already
there, "a file someone else made" in the option he chose, and counts for nothing, though its whole
new content is in the transcript too. Every later call naming a created path in the transcript
carries it (an `Edit`, a `Read`, another `Write`); a call naming it before the `Write`, a failed or
declined `Write`, one whose result does not say `create` (or is marked an error though it does), a
file the session only edited and one a shell command wrote carry nothing. The
adapter says which calls name a file, which may create one and what their result says when they
did (`Shaping::file_call`). The Qoder family, which writes Claude's
format, is left out (`QODER_SHAPING`): its stores were not measured. The fold keeps the created
paths and the meta stream carries the committed ones (`created_files`), and `FOLD_VERSION` 149 and
`RECORD_SCHEMA` 43 made the caches again. A path named in prose opens from the best offer a head made for it
(`openReference`), so the heads are the one place it is stamped. Measured before it on denali, in
the de-aries session behind #s1132 (with its 80 sub-agents): 1,277 file heads named a `~/.cache`
file outside its worktrees that the same transcript had written with a `Write` that went through
(`create` and `update` alike, so an upper bound), against 152 that another transcript of the
session had and 167 that none had. A rule across a session's transcripts would be a task of its
own. Since no ceiling stands behind a created file's stamp, a created path that is now a link (or
a moved repository's copy of it that is one) loses it, and `/file` serves it as a mention, under
the ceiling, which asks where the link leads: a link put where the session's file was would
otherwise serve whatever it reaches. A link into a listed folder still opens. Only the last
component is asked: a folder above the file that became a link, or a hard link put at the path,
still serves as handed. That is why the stamp is its own: a file sent with `SendUserFile` or
attached to a prompt keeps `Cap::Handed`'s rule as it stood, a link among them served wherever it
leads (review #s1142 found the guard reaching them when it was keyed on `Cap::Handed`, beyond what
#s1137 decided). The cases are `claude-replay-agents/tests/own_files.rs` (cold, resumed at every
point, the full parse, a cache from before the field, the QoderWork family marking nothing),
`a_file_the_session_created_is_stamped_as_created`, the links in
`a_mentioned_file_is_served_under_the_allowlist_ceiling` and the moved copy in
`remap_reveal_follows_a_moved_repo_to_its_live_location`.

**A file a Codex patch added counts the same way** (#s1139, `claude-replay-agents/tests/own_files_codex.rs`
and `a_file_a_codex_patch_added_is_stamped_as_created`). From 0.147 on Codex records a finished
patch as a `FileChange` item, which the adapter draws as one edit per file; after each file it
ADDED it writes an empty result only the fold reads (`FILE_ADDED`), and that is what creates the
file. One difference from Claude: Codex's "Add File" silently replaces a file already there, and its
record looks the same either way (its source at 0.147, 0.160 and 0.174: the patch knows the
overwritten content and drops it, and the turn's diff is not saved). Hong chose to count every file
Codex added all the same (#s1160): what it wrote is whole in the transcript, what it replaced is
gone. Nothing is created by a patch that failed, was declined, was rejected or carries no status; by
an update, a move (where the file went is not the session's) or a delete; by a path that is not
absolute (it is relative to the patch's own folder, which may not be the session's) or that holds a
line break (the card's header line would name another file); or by a patch run on another machine.
Clients from 2026-12-20 on record on the patch where it ran (`environment_cwd`). An older one does
not, so its patch counts only while the session is known to have this machine alone, whose id is
`local` (`Machines`). That is what its `world_state` records say: a whole one names every machine by
id, and one after it names what changed, so a partial record says which there are only after a whole
one in the same transcript. Silence creates nothing: a fork that points at its parent's transcript
(`history_base`), where the parent's other machine goes unsaid until a whole record comes, and a
session whose environment context is off. Nor does anything such a client adds once another machine
is named, there or in a patch's own text (`*** Environment ID: `), not even a file it added here: its
record cannot say which is which. A machine is named in a `world_state` record by id, or by name in
the `roster` that a feature of 0.178, off by default, writes beside an empty map (#s1181). All 26
sessions from 0.145 on across the three Macs name this one alone. Known gaps, where a file Codex
added here still doesn't open: a session from before 0.147, whose patch is one call with only prose
to say it worked; and, by a client from 0.147 to 2026-12-20, a fork that points at its parent's
transcript, until its first whole record; a session whose environment context is off; and one whose
records hold only a roster, `local` alone in it included, since its names can be aliases; this
machine listed there under an alias counts as another one, for the rest of that transcript. The marks
came with `FOLD_VERSION` 151 and the page's stamp with `RECORD_SCHEMA` 44. When it was built no Codex
session on the three Macs (74) held such a record, so it rests on Codex's source and hand-written
cases.

**Which Claude file the person gave is read from the fold, not the record** (#s836, #s838): Claude
Code writes the same `file` attachment record, with the same keys (measured on 2.1.336), for a file
a prompt names after an `@` and for each file it reads back into context after a compaction,
`/compact`'s included — and `hands_over` took every one for the person's, so a re-read was served
past the allowlist. On two Macs, 0 of 10,975 file attachments were named with an `@`: every one was
a re-read. So the Claude decoder ends a record THE PERSON TYPED with the names they gave
(`Message::Mentions`, which draws nothing), and the fold marks `Attachment::given` on a `File` that
follows that prompt's block with nothing but attachments between and that one of the names names
(`Attachment::named_by`); `hands_over` requires `given`, which is false in a cache from before it.
A record the person typed is a `user` record or a queued prompt's pickup that no sub-agent wrote
(`isSidechain`), of no origin but a person's, not meta, with no `turnOrigin` but a person's and no
`sdk` entrypoint (a one-shot's prompt is as often an agent's), and whose prompt holds no element
another tool typed into the pane (`agent-monitor relay`'s envelope, a relayed message or a notice
whose signature did not verify). A reply gives the person's own words alone, never the passages it
quotes, and a prompt laid out as a reply that the reply parser did not take gives nothing, since
its quotes cannot be told from its words. Every rule costs at most a file the person did give,
which falls back to the allowlist. The `Cap::Handed` signing domain moved twice (`handed2`, then
`handed3`), so every stamp minted under an older rule verifies as nothing and the route reads it as
never offered; `FOLD_VERSION` and `RECORD_SCHEMA` moved with each, so folds and rendered records
are made again. The cases are
`agents::claude::model::tests::only_a_prompt_the_person_wrote_gives_a_file_on_both_parse_paths`
(every record class, both parse paths), `tests/given_files.rs` (cold and resumed at every point, and
a cache from before the field), the stamp and route tests refusing either older domain, and the
phone case `a_phone_downloads_what_the_session_handed_over_wherever_it_lives`, which serves a named
file outside the allowlist and refuses a compaction's re-read.

**The Qoder CLI writes a compaction's re-reads as one record** (#s1097): an attachment of type
`post_compact_restored_files`, whose `files` list holds each file put back into the context with
the Read result it was given (client 1.1.102-hotfix.6; one record on denali, 4 whole files, each
read earlier in the session). Each entry draws as Claude Code's re-read does, a `File` chip with its
text downloadable from the transcript, and is never `given`, not even right after a prompt that
names it: the client read it back, the person didn't give it.
An entry that is not whole (`truncated`, none seen, or a read that is not text) draws as a path to
reveal, as `compact_file_reference` does, rather than a chip that offers part of a file as the file.
The case is `agents::claude::model::tests::a_qoder_compactions_restored_files_draw_one_chip_each`,
and `transcript::tests::a_compactions_restored_files_load_by_their_place_on_the_line` loads each
chip's text by its place among the line's downloadable chips.

**What a person attached in the Qoder desktop app is handed over too**, by a rule of its own
(`QoderAdapter::hands_over`, `agents::qoder::prompt`). The app keeps no record for a file dropped or
pasted into its prompt box: it writes each path into the prompt's text, under the heading `附件引用：`,
in Chinese whatever language its window is in. Measured on client 1.1.107-hotfix.6 (app 0.6.9) with
a session made for it: a file named after an `@` is in that list and has a `file` record too, whose
`content` is the text itself; a file dropped from outside the project is in the list alone; a pasted
picture is in the list as the copy the app saved under `~/.qoder/tmp`, beside an `image` block
holding only a signed web address. That address is a key to the picture: it is never read, drawn or
fetched, and a picture opens from the saved copy or, once that is gone, not at all. One the list
names no copy of is a card named `remote-image` that opens nothing, as Codex's is.
Only a file the list names is `given`, and only where the app puts its list: the last paragraph of
the prompt, before the long texts the person pasted or selected (each under a tag the app writes
after the list), under a blank line, in a record that says a person sent it from the app
(`origin.kind` `human`, `businessIdentity.product` `app`) and passes every rule a Claude prompt has
to for its `@` names to count. What a person picks from a page, a window or a document comes before
the list, closed by a tag, so a list written there counts for nothing. Neither does a list in the
middle of the words, a path that isn't a plain absolute one, a folder, a path in anybody's words, a
file a tool read or one a compaction put back. A file the prompt lists and a record holds is one
card, the one that keeps its text, which the pane shows once the file itself is gone. A record that
says it holds only part of the file (`truncated`) gives its path alone, as a compaction's does.

An `@` names nothing in a Qoder session (`QoderAdapter::decode_line` drops the names). The client
looks for one in the whole prompt it is sent, so a page the person picked from or a text they pasted
could name a file, and it writes `entrypoint` `cli` and `origin.kind` `human` for a one-shot run
(`qodercli -p`) too, so nothing tells an agent's run from a person's. Nothing is lost in the app,
whose list has every file named in its prompt box. One named at the command line stays under the
allowlist.

An agent can start a session or send a message to one with files of its choice, and the app writes
them as it writes a person's, `origin.kind` `human` included. What tells such a prompt apart is what
the app writes around the list (`SENT_BY_A_PROGRAM`), and one that holds any of it gives nothing.
This is from the code of app 0.6.9, not measured in a session: `create_chat_session` and
`send_message_to_chat_session` always put `<qoder_delegated_input_sources>` first, `create_team_task`
only with `callbackMode` `supervise`, which is not its default. A team's prompt always holds
`<member_request>`, whoever asked, and so does a shared discussion's; a file a person gives there
stays under the allowlist too. Two prompts of the app end in a text the person did not write, which
could end like the list: an agent's work on a project's issue, whose request another member may have
written, and a hand-off, whose document an agent wrote. Each opens with a sentence of the app's.

A picture whose bytes the record holds gets the path the list has for it only where the two counts
agree and the prompt holds no pick from a page, a view, a document or a window. A pick's screenshot
has no path and a picture over 10 MB no image block, so one of each would make a pair; with a pick,
each gets a card of its own.

What can't be told apart, all of it text that ends in such a list and reads as the person's:
- words the person pasted as plain text, which the app itself reads as attached (Codex Desktop's
  envelope has the same);
- the text of a scheduled task. It is sent as it was written, with the task's files listed under it,
  and nothing in the prompt or, in the code read, in its record says a schedule sent it. A task an
  agent makes never has files, so a file in the list is one a person gave the task, unless the
  agent wrote the task's own text to end like the list;
- the text of a goal, and a message a plugin or an MCP app sends, which the app marks no more than a
  task's;
- a folder whose name holds a line break: what follows the break may read as another file.

A prompt picked up from the queue in the middle of a turn keeps its list as words, and gives nothing.
The QoderWork family hands nothing over. The cases are `claude-replay-agents/tests/qoder_given_files.rs` and
`agents::qoder::prompt::tests`.

**What leaves the machine can have its secrets masked** (#365, opt-in, `html_export/mask.rs`):
`<state>/mask-policy.json` beside `render-policy.json` — `{"mode": "remote"}` masks every JSON and
plain-text response to a client whose `Host` is not the loopback (the phone over the tailnet, the
same test as gzip), `always` masks the desktop too, `off` is the default — and `--mask-secrets`
masks a `--dump-html`/`--dump-all-html` file. Applied to what is SERVED, never to the transcript
or the cache, so the desktop and the phone read one cache. The rules are prefix scans (provider
keys, JWTs, bearer tokens, a private key's body, a URL's password), each at a word's start — which in
JSON's raw bytes includes the end of an escape (`\n`, `\\n` in JSON a tool printed, `\uXXXX`), of a
terminal code (`\u001b[32m`, a progress bar's `\r\u001b[K`, `ESC ( B`, ESC printed as `\033` or `\e`) and
a diff's `-`, or a key alone on a line went out whole (#s288) — replacing the secret with `*` of
the SAME length — `/records` range-reads by byte offset, and a JSON string stays one — never
touching an escape (a backslash and the byte after it, or a whole `\uXXXX`: a colour code inside a
private key's span once read `\u****`, which is not JSON, #s286), nor a base64 `data:` URI or a long base64
run (a pasted image).
The cases are `a_phone_over_the_tailnet_sees_secrets_masked_and_the_desktop_does_not` and
`tests/dump_html_mask.rs`; their fake keys are assembled at run time because CI runs gitleaks over
every line.

**A shorter copy of a text gets a second look** (#s1448). A turn's label is its prompt's words with
the Markdown marks taken out, cut at 46 or 80 characters, and a shape's pass over the reply missed
a secret in it two ways: glued to a word once the marks between them are gone (`` key`<secret>` ``),
where no shape starts, and cut shorter than its shape's least length. A sidebar label and the
page's title in a dumped file were not masked at all. So a JSON body is walked twice (the second
time only if something was covered or a short string is cut). The first walk covers the shapes and
keeps what it covered (`Masker`). The second reads each string of 1,024 raw
bytes or less: a secret kept is covered wherever it stands there, edge or not, and before each `…`
so is the beginning of its marker and secret that reaches into the secret; then a shape that runs
into a `…` counts however short, for a string whose whole text is not in the reply (a session's
title in the list). That order matters: covering a cut shape first (a JWT's second part) breaks the
kept secret it is part of. A `…` counts wherever it stands, since words follow one in a page's
title. What keeps ordinary words readable: a cut `sk-` or `Bearer` needs a digit or a capital in
what is left (`sk-learn…` stays; `Bearer Token…` does not), a cut `AKIA`/`ASIA` needs four
characters (`ASIAN…`), digits after `://name:` read as a port where nothing, a mark that ends an address or a
character that is not ASCII follows, and a password, which has
no shape of its own (`postgres`), is looked for only behind its `://user:` where it was cut. A private key whose
footer was cut off is covered to the cut. The pass stays linear: sorted lists asked first by two
bytes, never each secret against the whole body, and secrets that are prefixes of each other are
climbed by jump pointers (one by one, 2,000 of them cost 24 s on 7 MB).
The turn index carries labels without the text they were cut from, so for a masked client
`turn_index_json` takes each row's label, reply context and sender from its record, masked, read
from the log and kept nowhere. A dump masks its sidebar's labels and its title with what the
streams' walk kept (`Masker::short`); the count it prints is of the shapes found whole in
the streams. `--html`'s shell names its session in its HTML, which is `text/html` and so is not masked
on the way out: a second shell is written beside it with the title masked (`write_shell`), and a
masked client that asks for `index.html` is served that one. Unmasked bytes do not change.
A directory dump writes its attachments into `assets/`, and with the flag covers those that are text
as it covers a message, and their names with `_`; an image or other bytes that are no text are
written as they are and named on stderr. Files already in `assets/` that the run did not write stay
as they are, and with the flag stderr says how many. No two attachments share a file: a later one of
a name gets `-N` before the extension, past any name a file of the run already has, in capital or small letters alike, since macOS takes the two for one file (#s1459,
`asset_sink_gives_no_name_twice`, `a_bundle_s_records_each_link_their_own_file`). In either dump a key joined to an attachment's name by `-` or
`_`, which a body's pass does not see, is covered too where it has a digit or a capital letter
(`sk-learn-…` stays). A Google key with `-` or `_` right after it is not seen, in a name as in a body:
its length is fixed, so it reads as part of a longer word (#s1451,
`a_masked_bundle_shows_no_piece_of_a_secret_in_its_folder`, `a_names_words_are_no_key`).
The cases: `a_label_that_glues_a_secret_to_a_word_shows_none_of_it` and
`a_label_cut_anywhere_in_a_secret_shows_none_of_it` (serve: records, pull and index),
`a_copy_of_a_covered_secret_is_covered_edge_or_not`, `a_cut_string_alone_is_covered_up_to_its_cut`,
`ordinary_words_stay_in_a_cut_string`, `a_masked_body_with_cut_strings_stays_json_of_its_length`,
`masking_many_secrets_and_their_labels_stays_linear`,
`secrets_that_are_prefixes_of_each_other_stay_linear` (mask), `the_pull_s_open_turn_shows_none_of_a_secret_in_its_label`
and
`a_masked_client_s_shell_names_no_secret_in_its_title` (serve) and
`a_masked_dump_shows_no_piece_of_a_secret_in_its_labels_or_title` (`tests/dump_html_mask.rs`).

**Two longer cuts** (#s1452). A task's description comes cut at 8,191 characters (`taskq`'s record cuts it),
longer than the strings above, so a secret that ran into the cut kept its first part in the task panel. A
long string that ENDS in `…` is now looked at there as a short one is, a private key without its footer
included; a `…` inside a long text is not a cut. And the end of a failed resume's output (400 bytes,
`error_tail` in `claude-monitor/src/control.rs`) began wherever its length put it: a secret whose beginning
was cut off has no shape, and no mask finds it. The tail now begins behind such a secret, for every client,
masked or not. It is told from the last 64 KB of the output (it was 1.6 KB, which an agent's colours could fill).
`a_long_text_is_covered_up_to_the_cut_it_ends_in`, `a_long_cut_text_masks_in_linear_time` (mask),
`a_task_s_cut_description_shows_none_of_a_secret` (serve) and
`a_failed_resumes_error_tail_starts_inside_no_secret` (control).

**Every file view offers BOTH halves** (#272, the owner: "offering both for now"): showing the file
in the page — or downloading it, for bytes the page does not show (`/file`'s `Content-Disposition:
attachment`) — AND revealing it in the file manager, wherever the server offered each stamp
(`canReveal` in `shared/capabilities.js` is the one rule: a path and the REVEAL stamp, never the
file stamp standing in). In the app shell the preview pane — where every "show me the file" click
lands — carries ONE reveal control in its head for whatever it shows (image, page, Markdown, text,
a download, an error), and a prompt card carries a reveal beside its own action, as the
Only for a reader at THIS machine (#s29, the owner: "only offer reveal in file manager when
accessing locally and offer download the file when accessing remotely"): `revealHere()`
(`shared/capabilities.js`) is LOCALITY — the page loaded from a loopback host, the server's own test
for gzip and masking — and `besideAction` puts, beside a file's own action, the file manager for a
reader here and the file as a download for one elsewhere (a phone over the tailnet, another
desktop), each where the server offered what it needs; a reveal-only path is COPIED elsewhere. It
was the 760px breakpoint (#335), which missed a remote desktop and a narrow local window both; the
width still decides what a phone's LAYOUT withholds (`onPhone()`: the pane's ↗, whose page has no
way back) and offers (the review sheet). **A download on a touch-first device is the system share sheet** (#s36, the
owner: Photos, Files, or an app, where Safari showed a preview box): `attachment-viewer.js` hands the
file to `navigator.share` on `pointer: coarse` (a phone or a tablet; never a desktop, whose share sheet
is not a download), keeps it ready for the next tap when iOS says the tap expired during the fetch,
and streams anything over 64 MB (`?inMemoryMax=` for a case) to the browser's own download from
`/file`; a desktop saves to Downloads as before
(`a_phone_download_opens_the_share_sheet_and_a_desktop_saves`). Every control whose tap does that
says so (#s730, Hong on a real iPhone: "the button shows like a down arrow which is not ideal"):
`handOver` gives it the share glyph and the word Share where `shareHere` holds, ↓ and Download
elsewhere and for a file it knows is too large to hold
(`a_phone_shares_where_a_desktop_downloads`). `a_phone_is_never_offered_the_file_manager` is the audit:
a remote phone clicks every kind of offered path in the app shell and meets no reveal and sends no
`/__reveal`; a local narrow window keeps its reveal. A case about what a REMOTE reader is offered
opens the monitor as one (`Monitor::spawn_remote`, `harness::remote_phone`, `open_remote`).
Nothing reveals automatically, not even on a refusal (v2's fallback did):
a reveal is a side effect on the reader's desktop. Reveal is interim — a web file browser will
replace it — so no new reveal-only path is added (mdrev's `/reveal` answers 501 for this reason).
Three rules keep the offer honest (#275). A PATH is offered as an image exactly when `/file` serves
it as one — `RASTER_FILE` in `shared/capabilities.js` is held to `raster_type` by a test, and an
SVG is never one from this origin (its source is shown as text; embedded SVG bytes still draw).
A path offered with NO stamp (a server with no usable key) is COPIED on both pages, never sent to
`/__reveal` unsigned, which is refused every time. And every file a multi-file `SendUserFile`
delivered is offered (`ToolUse::delivered` → `head.files`), not only the first the header names.
