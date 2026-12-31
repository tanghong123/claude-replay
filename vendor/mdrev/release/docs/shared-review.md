# RFC: Shared review in mdrev

**Status:** draft 7, 2026-10-03, with round 5's fixes of 2026-10-04 (below).
Draft 7 folds in Hong's rulings on the first build (draft 6) and adds section
G: how each rule for agents is enforced. Draft 5 (`93e5cea`) went to the team
on 2026-10-01.
**Author:** Hong Tang
**Chinese:** [shared-review.zh.md](shared-review.zh.md)
**Built, for the next release:** [draft 8](#draft-8-proposed-subscriptions-notifications-and-read-marks) — subscriptions, notifications and read marks (2026-10-08).

## What changed on 2026-11-17 (#s1560)

Turning shared review on used to be a commit of `.mdrev.json` on the code
branch. On a protected branch that needs a merge request, and a service
cannot open one without a person's token. Hong chose (#s1553), and accepted
the design (#s1565), to keep the on-switch in the review store's own ref for
a store in the project's own repository:

- **The switch** is `.mdrev.json` at the root of the store's ref
  (`refs/notes/mdrev-review`, or the branch `mdrev-review` that stands in for
  it), beside `records/`: `{"v": 1, "review": {"branch": "<that ref>",
  "state": "on"}, "notify": {…}}`. It names no repository: the store is the
  repository it sits in. Its `notify` has the project file's shape and rules
  ([The switch](#the-switch-in-the-stores-ref)).
- **`mdrev --review-pointer` writes it by default** and pushes it at once
  with the person's own git: one commit on the store's ref, nothing on the
  code branch. `--in-file` keeps the old form, committing `.mdrev.json`.
  `--off` writes `"state": "off"`. `--notify` and `--link` rewrite the
  switch's `notify` where the switch is the form in use.
- **A `.mdrev.json` wins** wherever there is one: one that names a store is
  read and the switch is not; one with only `notify` names no store, so the
  switch is looked for, and the file's `notify` still beats the switch's.
  mdrev never writes the switch where a `.mdrev.json` is.
- **Every clone finds it**: with no `.mdrev.json` naming a store, mdrev asks
  the project's own repository (the one `--review-pointer` names) once, and
  remembers the answer (E3, amended: a read of a store this machine has not
  paired with, of the switch's one blob alone).
- **A missing switch never means off** (#s1561's point i). Off is an explicit
  `off`. A push that finds the ref gone creates nothing and says how to send
  it back; one that finds the switch dropped from the tip by a push without
  mdrev puts it back unchanged, and says so (R4).
- **The guards Hong chose on #s1566** (#s1561's): a public repository never
  gets the switch in its ref, and nor does one whose server does not answer;
  an agent may not change the channels or the link, nor turn review off; two
  switches, or a `.mdrev.json` naming the same store as a switch, are said in
  the status and the viewer, which name both.

## What changed on 2026-10-16 (#s103)

Hong asked to make shared review simpler without opening it to mistakes:
"I'd like to make it simple for shared review", then "let's consider why we
should not let agents to initiate shared reviews? I want to balance both
friction reduction and avoiding user mistakes", "Or agent mistakes". On the
balance below: "The balance you proposed makes perfect sense", "I'd like to
get it implemented".

- **An agent may name the project's own store** (E1): on its person's yes, it
  writes `.mdrev.json` for the store mdrev suggests (the project's own
  repository) or that repository's private `<repo>-notes`, and nothing else.
  Any other URL, and any change to how a push tells people, stay a person's,
  at their own terminal. That closes the one way a text could steer an agent
  into sending a person's notes to somebody else's store.
- **An agent may join a store in the default location** (E3, #s105): its
  `mdrev --review-pair --email …` pairs the machine at once when the store
  `.mdrev.json` names is the project's own repository or its `<repo>-notes`,
  at `refs/notes/mdrev-review`, the store's server confirms the email is the
  account git signs in as, and mdrev knows the store is private. Anything
  else is a request, as before, which the person confirms in the viewer,
  where they see the store's address.
- **Neither, for a store mdrev cannot vouch for** (E0): one anyone can read,
  or one whose readers mdrev cannot tell, such as a local path or a server it
  cannot reach, is a person's to name and to join.
- **No hold** (#s105). The first build held a machine its agent joined: no
  read mark or subscription left it before its person's first Push, which
  said where they went. Its one reason was that no person on that machine
  had seen the store's address, and `.mdrev.json` may have been written by
  anyone with commit access; a private store on the same server would pass
  the email and privacy checks. Hong asked why it should hold ("2 is
  obviously no hold. My question is why 1 should be hold?"), and ruled on
  the alternative, pinning an agent's join to the default location instead:
  "Yes, if the store is the default location, no hold"; "That is correct".
  So an agent's pairing sends what travels on its own (H7) as a person's
  does, and a store anywhere else waits for the person's Confirm.

## What changed on 2026-10-08 (#s24)

Hong asked for two changes after moving several repositories to a new group:

- **The pointer is mandatory** (E1): a project has a review store only where a
  committed `.mdrev.json` names it, both the repository and the ref. There is
  no default store any more. `mdrev --review-pointer`, and pairing at a
  terminal, still suggest the project's own repository, and write it down
  before it is used.
- **A paired store that moves is followed** (E3): "once mdrev --review-pair
  is done for a checked out repo, it will automatically discover the moved
  repo without rerun the --review-pair". When `.mdrev.json` names a new home
  for the same store, the machine's pairing and its unpushed records go there
  too, and nobody pairs again. On another server, the account is checked
  again first ([A store that moves](#a-store-that-moves)).

## What changed after round 5 (2026-10-04)

Round 5 of the adversarial review mapped where the design's boundaries sit
under failures, mistakes and abuse.
Hong approved its recommendations, and added one rule:

- **Pairing checks the email with the store's server** (E3): it must be the
  account git signs in as there, or carry its name part. A mismatch is refused
  unless the person overrides it; a server mdrev cannot ask pairs as
  unconfirmed.
- **`upstream` is the default store only on `origin`'s own server** (E1).
  Since #s24 there is no default store, and this rule applies to the store
  `mdrev --review-pointer` suggests.
- **A fork follows its shared repository to another server** (#s4270,
  #s4285): "keep reading upstream after a move its server named". An
  `upstream` the switch was read through, pointed where the store's own server
  said the shared repository moved, stays the store's remote on any server
  (see "A fork's shared repository that moves to another server").
- **Nothing is lost unseen after an uncertain push** (D3), and **a change to
  the store outside mdrev is said** (F1).
- **An agent takes back only what it wrote** (B3), and **the post-mortem
  trail fills its gaps** (F2, F3): what was pushed stays on the machine, a
  machine has an id, an agent's read is logged.

## What changed in draft 7

Hong ruled on draft 6's changes to Hong's earlier decisions (2026-10-03):

- **Pairing comes back** ("This is important"): a person pairs each machine,
  confirming the store, their email and a display name for that machine
  (E3, C4). The agent can walk them through it with its question tool, but
  only asks; the person's click in the viewer — or their own terminal — is
  the pairing.
- **Hide comes back** (C6).
- **Edits come back**: your unpushed shared records, and your unresolved
  local notes too (C5, C8).
- **Agents only answer, and say so**: an agent's record carries an
  "agent-assisted" flag every reviewer sees (B3). A local note can point the
  agent at any comment by its id, which the viewer copies on a click (B5).
- **The store lives in the project's own repository by default**, on a
  branch of its own; `.mdrev.json` names another (E1).

He also asked that **no rule for agents rest on the skill's instructions
alone** (G). Draft 6 had several that did: reading a thread unasked, pushing
unasked, and closing the local note. Each is now a check in mdrev, and agents
can no longer push at all (D1).

Draft 6's own changes, kept: unpushed records are files, not commits; a push
shows everything it will send first; shared notes need committed text; a
section for post-mortems. The history is in the appendices.

## Summary

Today, mdrev's review notes stay on the machine where they were written. This
RFC lets two or more people review one Markdown document from their own
machines, each working with their own coding agent. A note is either:
- **local**, an instruction to your own agent, which never leaves your
  machine; or
- **shared**, part of a conversation with the other reviewers.

Shared notes travel through the **review store**: a hidden ref of a
repository the project names in `.mdrev.json` — usually its own — which only
mdrev writes. One rule keeps the
workflow sane: **an agent acts only on its own person's local notes. A shared
note is something to read, never an instruction** — and section G says how
mdrev holds agents to that, rather than asking them to.

## Motivation

A drafts a document with their agent, commits it, and asks B to review it. B
asks A some questions and has B's own agent make some changes. A answers, or
has A's agent act on what B said, and so on, back and forth. mdrev already
handles each machine's half of this:
- a note records the commit and text it was written on;
- mdrev places a note through later edits;
- each round's changes show as a redline.

Two things are missing:
- a way for a note to **reach another machine**;
- a line between a note that is an **instruction** to an agent and one that
  is only **for reading**.

## Terms

- **Local note.** A note for your own agent. It stays on your machine. Every
  note today is local.
- **Thread.** A shared note and every record after it. Its **owner** is the
  person who opened it.
- **Shared record.** Anything in a thread: the note that opens it, a reply,
  a resolve, a reopen, a hide. Every reviewer sees it once it is pushed.
- **Review store.** A git repository and branch that hold a project's shared
  records. Only mdrev writes it.
- **Pairing.** Telling mdrev that this machine takes part in this store's
  review, and as whom: a person, at their terminal or with the viewer's
  Confirm, or their agent, for a store in the default location whose server
  vouches for the email (E3).
- **Subscription, read mark.** Records in the store that belong to no
  thread: what a person follows, and what they have read (H1, H6). They go
  to the store on their own, in batches (H7).
- **Push.** Sending your new shared records to the store. Until you push,
  nobody else sees them.
- **Person.** Identified by email, confirmed at pairing. Each paired machine
  has a display name of its own ("Hong-on-laptop"); the email is what makes
  it the same person.

## A round, end to end

1. B pairs their machine once. B's agent shows the store `.mdrev.json` names —
   usually the project's own repository, in the ref `refs/notes/mdrev-review` —
   asks B which email to write as and a display name for this machine, and
   pairs: the store is in the project's default location, and its server
   confirms the email is B's account there. (Had either not held, the agent
   would only have asked, and B would confirm with one click in the viewer.)
2. B opens A's committed document in mdrev and files three notes. Two are
   marked shared: questions for A. One is local: "tighten §2".
3. B's agent sees only the local note. It revises §2, commits, and closes the
   note.
4. B pushes the document commit, then presses **Push** in mdrev, reads the
   list of what will go, and confirms. The two shared notes reach the store.
5. A's mdrev fetches them and shows B's two threads. A answers the first in a
   two-part box:
   - "Good point, I'll restructure", for B;
   - "Restructure §3 as B suggests, then tell B what changed", for A's
     agent.
6. A's agent revises §3, commits, and replies in B's thread, as A, flagged
   agent-assisted: "§3 now …". The reply closes A's local note. A reads the
   reply in the push list, edits a sentence, and pushes.
7. B sees A's reply and the redline, and resolves the thread — B's to
   resolve as its owner, by courtesy (C3).

## Requirements

### A. Local and shared

- **A1. Local by default.** A note filed without saying more is local.
  - MUST NOT: leave the machine, whether to the store or to the code
    repository.
- **A2. Shared on the writer's word.** The writer marks a note as shared
  when filing it. The control is off by default, in plain sight, and resets
  after every note. A note names no recipient: everyone who can read the
  store reads it. An `@email` in it tells that person when it is pushed
  (H3); it does not limit who reads it.
  - MUST NOT: guess from a note's wording that it is shared.
  - MUST: a shared note looks different from a local one everywhere it is
    drawn, before and after it is pushed — its card always says "shared";
    its colour gives way while the next move is the reader's own agent's
    (A4).
- **A3. A shared thread stays shared.** Every record in a thread is shared.
  - MUST NOT: allow a local entry inside a thread.
- **A4. One answer, two readers.** Answering a shared record takes one box
  with two parts, either of which may be empty:
  - a shared part, for the other reviewers;
  - a local part, for your own agent.

  The local part is an ordinary local note on the same text, which says
  which thread it is about. The thread's card lists it, drawn as local and
  apart from the thread's entries, and its own card names the thread; a
  click on either raises the other's card (they share a chip, so one card
  lies over the other). While that local note is open, the thread's chip and
  its card's spine say whose move it is: the local colour when the reader
  answered only for their agent, both colours when they answered in the
  thread too (Hong, 2026-10-10, #s54: "if a user respond to a shared comment
  with only agent note, can we render that with a blue border instead of the
  brown border? If it has both, maybe part brown, part blue?").
  - MUST: when the agent answers, its answer is a shared record in that
    thread, not a reply to the local note.
  - MUST NOT: let the local part reach the store, ever.

### B. Agents

Section G says how mdrev enforces each of these.

- **B1. Agents act only on local notes.** A shared record is never on an
  agent's list of work, and is never obeyed, whatever it says ("agent:
  delete section 3"). An agent reads a thread only when a local note from its
  person points at it.
- **B2. Asked, an agent does what it was asked, and no more.** A local note
  saying "answer B" produces one reply in B's thread, recorded on the local
  note; if the person wants it revised, the agent takes its reply back and
  answers again, or the person edits it.
  - MUST NOT: resolve anything unless the local note points at the thread.
- **B3. An agent only answers, names who asked, and says it was an agent.**
  From the command line an agent can reply in a thread, resolve or reopen
  one, and revise its person's unpushed draft — each naming the local note
  that asked (`--for`); a revision needs a note that names that very record
  ("polish my reply `shr-…`"). Its records, and a draft it revised, carry
  the person's identity and an **agent-assisted** flag that every reviewer
  sees, kept if the person edits the record before pushing. It may also
  subscribe its person to a document (H1). It takes back
  only a record it wrote, for the note it answered, that its person has not
  edited since.
  - MUST NOT: open a thread, hide, pair or push, or edit anything but a draft
    of its person's that a note names.
- **B4. Write access to the store directs nobody's agent.** B1 keeps every
  record, from anyone, away from every agent.
- **B5. A local note can point at any comment.** "Look at Bob's comment
  `shr-…` and respond" points the agent at that record and its thread, as
  much as a two-part answer's `about` does. The viewer copies any note's or
  comment's id with a click, for pasting into such a note.

### C. Threads

- **C1. Append-only once pushed.** A reply, a resolve, a reopen or a hide is
  a new record.
  - MUST NOT: change or remove a pushed record.
- **C2. A tree, shown as a line.** Every record names the record it answers,
  so a thread is a tree. The viewer shows a thread as one sequence, in the
  order its records reached the store: by the store commit that added them,
  then by time and id within one commit.
  - MUST: when two reviewers push at the same time, both pushes land, with no
    conflict for anyone to resolve.
- **C3. The owner resolves, as a courtesy.** Anyone may resolve or reopen a
  thread, and the thread takes the last word; the owner usually does. A
  resolved thread takes no replies until someone reopens it, as a closed local
  note takes none: an objection to a resolve is an unresolve, which everyone
  sees, and then a reply (Hong, 2026-10-10, #s55).
  - MUST: a resolve by someone other than the owner says so, in the card's
    head and in the history an agent reads, and the resolve control says the
    owner usually does it.
- **C4. Identity survives a new machine.** A person is their email, as
  confirmed at pairing, compared without case. Each paired machine has its
  own display name. An owner who moves to another machine still owns their
  threads.
- **C5. What you have not pushed, you may change.** You can edit the words
  of, or take back, any record you have not pushed yet, including what your
  agent wrote as you. An edit changes the words only; a note's place is fixed,
  so a new place means taking it back and filing it again. Taking back a note
  also takes back your unpushed records in its thread; a reply, a resolve or a
  reopen goes alone. A resolve of yours undone before it is pushed is taken
  back, not answered: reopened, it leaves nothing to push — unless another
  reviewer's resolve has landed since, which the reopen then answers. A
  reopen undone the same way goes the same way.
  - MUST NOT: change another person's record, or any pushed record.
- **C6. Pushed records are hidden, never deleted.** Only a record's writer
  can hide it, and only once it is pushed (before, take it back). Everyone
  then sees it folded to a one-line marker, which a reader can open. Hiding a
  thread's opening note folds its words only: the thread, its state and
  everyone else's entries stay, and its owner can still resolve it. A hide is
  a record, so it can be undone.
- **C7. Simple records.** A thread has comments only: no suggestions and no
  wontfix. A resolve or reopen may say why.
- **C8. Your unresolved local notes can be edited.** The earlier wording is
  kept in the note's record, so what an agent answered can still be read. An
  edit does not give the agent another reply in a thread it already answered
  for that note (B2): take the reply back, or leave a new note.

### D. Publishing

- **D1. Saved at once, pushed by the person.** A shared record is saved on
  the writer's machine the moment it is written, and marked as not pushed.
  It reaches others only when the person pushes: the viewer's Push button,
  or `mdrev --review-push` in their terminal. **Agents do not push.** There
  are no drafts. Subscriptions and read marks are not notes, and go on their
  own (H7). The person may give a standing instruction that plain notes and
  replies go by themselves (D6); an agent cannot give it, and it never covers
  an agent's own record.
- **D2. A push shows what it sends.** Before anything goes, the person sees
  every unpushed record for that store, from every document, grouped by
  document: its first line, opening to its whole text, whether an agent wrote
  or revised it and which local note asked, and the store it will go to, as
  whom. Resolves, reopens and hides fold into one line per document, which
  counts them and opens to each under the first line of the thread it
  changes: they change a thread's state and say nothing a reader reads as
  words (Hong, 2026-10-10: "the messages to be pushed included many
  'resolved' comments, hide them"). Only what was listed goes: a record
  written while the list was open waits for the next push. A reply's
  **Reply and push** lists only its own thread's unpushed records, all of
  them — the reply, and whatever else of that thread waits: its note if it
  has not gone (a reply cannot land without its thread), an earlier reply,
  a resolve, reopen or hide — with the store and as whom, and
  sends only those; the rest wait for the Push, which lists every one
  (Hong, 2026-12-03, #s4291: "only this thread's records, in a short
  list"). At a terminal the person is always asked.
  Every record is ticked when the list first opens, and one confirmation
  sends the whole batch; unticking a record leaves it on this machine, the
  button counts what is still ticked, and with nothing ticked it sends
  nothing (#s3523). A cancelled list keeps the unticking: what this page took
  out it still holds, and the list opens with it unticked, until the reader
  ticks it back or a push of their own takes it away (#s3523, ruled
  2026-12-07).
  Subscriptions and read marks are not listed (H7); the push takes those
  waiting along, and after it lands it tells the people it concerns (H2).
- **D3. Nothing is lost offline, and a refusal is not "offline".** A push
  that cannot reach the store fails loudly, with git's own message, and every
  record goes out with the next push. A push that may or may not have landed
  is simply pushed again: a record that already arrived is not sent twice. If
  the person changed it in between, the reviewers have the earlier words: the
  change is kept aside on the machine and the push says so; a record taken
  back in between is warned about until its writer hides it. A refusal says
  what would help: signing in again, access, or a branch for a refused ref.
- **D4. Records arrive with the text they are about.**
  - MUST: pushing a note warns when its commit is on no remote branch the
    writer knows of, and offers to push the branch it is on first — to the
    upstream branch of the same name only, never forced, with its commits listed
    (twenty, and how many more), off unless the person
    ticks it. A person reviewing from a browser, with no terminal to hand,
    can then push the text with the notes. A code push that fails stops
    there, before any record goes.
  - MUST: a reader who lacks the text a note was written on sees the note
    placed by searching, marked as approximate, with the commit to pull.
- **D5. Shared notes are made on committed text.** A note is shared only if
  the text it was written on is the text of a commit (the document as
  committed, or the older side of a redline). Then the note lands exactly on
  every reader's copy, through any later edits. A note on uncommitted text
  is refused as shared: commit first.
  - MUST NOT: carry the document's text in the store, beyond the quote and
    context an anchor needs.
- **D6. Auto-push is the person's standing instruction, off by default**
  (#s3523; Hong's choice 2 on #s4092, 2026-12-02 20:22 PST: "Opt-in auto-push,
  off by default, gathered a minute; code and agent records still wait"). The
  minute below is the gathering window, not the end-to-end delay: other
  reviewers see a plain note about a minute after the push lands, while from
  the save the worst case is about two minutes — that minute here, then the
  receiving viewer's own minute between fetches. Neither window is shortened
  to make the end-to-end figure smaller (#s3523, ruled 2026-12-07).
  - MUST: be off until this person turns it on, on this machine, for the
    email they are paired as. `~/.mdrev/auto-push.json` holds it; the viewer's
    push list carries the tick, and `mdrev --review-auto-push --on|--off`
    gives the same instruction at a terminal. Turning it off restores the
    manual push with the next save.
  - MUST: send only plain shared notes and replies, gathered about a minute
    after the last save, so a run of notes is one push and one telling (H2).
    Each save restarts the minute. A page never sends on its own timer while
    its own push list is open — the person reading it decides. That minute runs
    in the open page: close the page within it and the batch waits for the next
    page opened on this checkout, or for `mdrev --review-push` in a terminal.
    The host does not run the timer (#s3523, ruled 2026-12-07).
  - MUST: hold what an open push list unticked, on this machine, so no other
    page's timer sends it. The outbox is the whole checkout's, and the host
    reads the holds again under its store lock when it decides what goes. Each
    page writes its own set and the host keeps them together, so a second list
    opening or closing cannot let go of the first one's; the hold is written
    whether or not the switch is on, so a record taken out with it off is still
    taken out when it is turned on. A hold is let go only by the reader ticking
    that record back, or by a push of their own taking it out of the outbox:
    closing the list does not let go of it, nor does turning the switch off, and
    the page remembers its own set across a reload, so the list opens as the
    host still holds it. It is stripped before a push, as everything else local
    is (#s3523, ruled 2026-12-07; Hong's rounds 2 and 3).
  - MUST NOT: send a record an agent wrote or revised (D1), one that mentions
    somebody (H4 writes to their mailbox), one on a commit no remote has
    (D4 offers the branch, and that is code leaving the machine), or a
    resolve, reopen or hide. Those wait for Push. The list says so in one line
    naming what waits, and counts what the reader unticked; it does not draw a
    reason beside each record (#s3523, ruled 2026-12-07).
    A reply waits with its thread's note: pushed alone it would arrive beside
    nothing.
  - MUST: wait while the store there is not the one last seen on this machine
    (F1). Nothing goes by itself until the person has said which is the right
    one, and the page says so on its bar; their yes starts the minute, and what
    waits goes then (#s8369).
  - MUST NOT: be turned on by an agent. The refusal names the command the
    person runs themselves.
  - MUST: leave the default path word for word as it was. With the switch off
    a status, a list and a terminal question read exactly as they did before
    auto-push existed, and `--ids` is still asked about (#63).

### E. The store

- **E0. A public project's store is private** (Hong, 2026-10-05; #s12).
  A store holds every thread, and every reviewer's name and email; in a public
  repository's refs all of it is world-readable and permanent. So a public
  project keeps its store in a private repository of its own on the same
  server and account, `<repo>-notes` — one for mdrev and taskq both, each at
  the hidden ref it uses in-repo (`refs/notes/mdrev-review`,
  `refs/notes/taskq`) — named by `.mdrev.json`. mdrev asks the way a
  stranger's git would (an anonymous read, credentials off): a store anyone
  can read is refused, for an agent and a person alike, with the way out —
  create `<repo>-notes`, then `mdrev --review-pointer --store <URL>`. A person
  who means to review in the open pairs at their own terminal with
  `--allow-public`. An agent needs more (#s103): it names or joins a store
  only when that read was asked who is reading. A store on a local path, or
  on a server mdrev cannot reach, is unknown, and naming or joining it is a
  person's, at their terminal or with the viewer's Confirm. A server that
  says a repository does not exist is asking who is reading, as it does for
  a private one, so a `<repo>-notes` not created yet counts as private: it is
  on the project's own server and account by construction (E1), and its
  first push fails until it exists. An explicit `--review-status` warns about a store that
  predates the rule, with the move: the store is one ref, a root commit
  holding only `records/`, so it moves with a fetch and a push.
- **E1. Never in the code's history.** The store is the ref a committed
  `.mdrev.json` names, or — with no such file — the ref of the project's own
  repository whose switch says on (#s1560); with neither, a project has no
  store (#s24). Who
  names it (#s103): a person at their own terminal, any store; their agent,
  on their yes, only the one `mdrev --review-pointer` suggests or that
  repository's `<repo>-notes` (E0), the same repository however its URL is
  spelled. Anything else, and `--notify` or `--link`, is refused to an agent
  with the command for its person to run. What
  `mdrev --review-pointer` suggests, and almost every project uses, is a ref
  of the project's own repository — the `upstream` remote when it is on the
  same server as `origin`, else `origin` — called `refs/notes/mdrev-review`:
  outside `refs/heads`, so it is not a branch. It sits in git's notes namespace because that is the one such
  namespace servers take: the company GitLab it was first run on refused `refs/mdrev/…`,
  `refs/meta/…` and `refs/review/…`, and accepted `refs/notes/…` (tried
  2026-10-03, with a full round between two machines). It holds nothing but records — and the switch, where one turned review on;
  it shares no history with the code and is never merged. Being no branch:
  - an ordinary clone or fetch never brings it, and no branch list shows it;
  - CI, branch protection and push notifications set up for branches do not
    react to it;
  - resetting or force-pushing the code's branches never touches it. A
    force-push to the ref itself — only raw git can do that — is noticed
    (F1), and each machine keeps what it had in a file aside, which mdrev
    does not restore: plain git puts it back ("A store deleted or
    rewritten", below);
  - opening the repository up one day means deleting one ref, which no clone
    has fetched.

  `.mdrev.json` can name another repository, or a branch: a server that
  refuses refs outside `refs/heads` needs `"branch": "mdrev-review"`, and a
  push it refuses says so. In a fork whose only remote is `origin`, the
  suggestion is the fork itself, so a fork names the shared repository with
  `--store`. An `upstream` on another server — an outside project this one
  was forked from — is passed over, and the suggestion says so, unless it
  names where the store's own server said the shared repository moved
  (#s4285). A `--mirror` copy carries the ref. The machine's copy
  pushes to the remote's fetch URL alone, not to any extra push URLs the
  checkout's remote has.
- **E2. Only mdrev writes the store.** People and agents reach it only
  through mdrev.
- **E3. Each machine pairs once,** by its person or, within limits, their
  agent (#s103), with the store `.mdrev.json` or the switch names, the email to write as
  (default: the checkout's git email) and a display name for this machine.
  The display name is the machine's, one for every project and shared with
  taskq (`mdrev --display-name`, kept with taskq's settings in
  `~/.config/taskq/config.json`): pairing asks for it only while the machine
  has none, and `--name` overrides it for one store. The email is per store,
  because each server authenticates its own (#s10).
  The person can start in the viewer with **Set up shared review**: the host
  resolves the document's collection to its actual checkout and reads the git
  email and machine display name (or suggests a name). The person reviews or
  edits the form, and **Continue** asks mdrev for a pairing; the existing
  **Confirm** panel shows the store, identity and server account check before
  the person's click pairs the machine. The form's display name is an override
  for this store, like `--name`. On a machine with no display name, the
  **Confirm** panel offers to keep it for every project (mdrev and taskq),
  unticked, as the terminal's question defaults to no; ticked, it is written
  once the pairing stands, and never over a name the machine has (#s46).
  Their agent can also ask them, with its question tool, for the email and
  a name, and run `mdrev --review-pair --email … --name …`. That pairs the
  machine at once when the store is in the default location (the repository
  `mdrev --review-pointer` suggests, or its `<repo>-notes`, at
  `refs/notes/mdrev-review`), its server confirms the email (matched), and
  mdrev knows the store is private (E0); the pairing records that an agent
  made it (#s103, #s105). No person on the machine looks at the address, so
  the address is pinned: `.mdrev.json` may have been written by anyone with
  commit access, and a private store elsewhere on the same server would pass
  the other checks. Otherwise it is a request, for the same viewer
  confirmation, and says why.
  Or the person runs `mdrev --review-pair` in their own terminal, which asks
  the same three questions (y/N, email, name).
  - MUST: the email is the account's that git signs in to the store's server
    as — one of its emails, or the account itself, or at least its name part
    (Hong, 2026-10-04). A mismatch is refused unless the person overrides it:
    a second yes at the terminal, a tick in the viewer. A server mdrev cannot
    ask pairs as unconfirmed. The pairing records which.
  - MUST: nothing is fetched, written or pushed for a store this machine has
    not paired with. When the store changes — `.mdrev.json` names another —
    mdrev says so, in the viewer and the status, and asks for pairing again.
  - The same store, moved, is not another store (#s24): the pairing and the
    unpushed records follow it to the new home without asking, after the
    account is checked again on a new server
    ([A store that moves](#a-store-that-moves)).
  - MUST NOT: let an agent override a mismatch, pair as unconfirmed, pair
    with a store outside the default location, with one anyone can read or
    whose readers mdrev cannot tell, or pair in the open (`--allow-public`). Each of those, an agent can only
    ask for, and its person decides.
- **E4. A review's readers are the project's collaborators.** Who can read a
  store is the git host's access control, and mdrev keeps no list of its
  own. By default they are exactly the code's readers.
- **E5. Both viewers, and hosts.** The daemon, the guest viewer, and
  embedding hosts (through mdrev-cli) all show, write and push threads the
  same way. A host proves a person to mdrev-cli with the viewer key (G); one
  that does not pass it gets reading and local notes held to an agent's
  rules, nothing shared — and no new note in service mode, where agents file
  none. One that passes the notes key instead gets
  the person's own notes as theirs, and nothing shared.

### F. After the fact

- **F1. The store's history is the record.** Each push is one commit,
  authored by the person, whose message names the records, the machine and
  the mdrev version. mdrev never rewrites the store's history, and notices
  when somebody else has. On a person's own computer, a fetch whose new tip
  does not descend from the last one seen there, or that finds no store where
  one was, has found another store until its person says that it is the right
  one: nothing is sent to it, and the notes shown stay as they were (#s8369).
  Once they have said so, the change is reported and logged, and the records
  known before are kept aside on the machine; the warning stays until that
  file is removed. A commit that changes or removes a record — mdrev only ever adds one — is
  applied and said: the record is marked on its card, the status names it,
  and the log has it.
- **F2. A record says where it came from:** who, under which display name,
  when, which machine (by an id minted once per machine, since a hostname
  drifts), which mdrev version, whether an agent wrote it, which document at
  which commit and text, and which record it answers. A push commit names the
  machine and the account the store's server signed it in as at pairing.
- **F3. The machine keeps the local half.** The event log `mdrev --events`
  reads gets a line for every pairing, shared write, edit,
  take-back, hide, push and failed fetch: ids, outcomes and git's message,
  never text, as that log's rules require. A write from the command line also
  logs the local note that asked, an edit included, and so does an agent's
  read of a thread. A record taken back is moved aside on the machine, not
  erased; an edited one keeps its earlier wordings there, each saying who
  replaced it; and a pushed one stays in `outbox/sent/` with what was local.

### G. How the rules for agents are enforced

Every rule in B, and every act reserved to a person, is a check in mdrev's
own commands. None rests on the skill's instructions alone; the skill
explains them, and a refusal says why. Two rules are a check plus what the
person sees, because no program can read intent — they say so below.

**Who is asking.** A viewer's route is a person: the daemon's routes need its
key (the token in `~/.mdrev`, as a cookie or header) on every request, and
the guest's host passes that same key to mdrev-cli in its environment;
`mdrev-cli --viewer` without it is refused. A host may pass the notes key
instead (contract.md, "The notes key"): mdrev-cli then believes `--viewer` for
the person's own notes alone, and refuses everything shared as it does without
a key. Anything else on the command line
is an agent's, even when a person types it — so a person replying from a
terminal with `--for` is marked agent-assisted. Pairing and pushing may also
come from a person at their own terminal: the `mdrev` command checks for a
terminal on both ends and no agent's environment — one table of the harnesses'
own variables (Claude Code sets `CLAUDECODE` and `CLAUDE_CODE_ENTRYPOINT`), and
`MDREV_AGENT=<name>` for a harness the table lacks, which its launcher sets. The
same table names the agent on a reply to a local note ("claude on aries-black,
for Hong"). That check lives in the command line's entry point only, never
in a viewer or its host, so a viewer an agent started still lets its person
push.

**On a computer joined to a team's mdrev service** (`mdrev --join`), in a
checkout of a repository its person registered there, an agent writes nothing to
a thread at all. Its answer is a DRAFT on the local note that asked: `--reply`,
`--resolve` and `--reopen` with `--for` keep their form and their checks (B1–B5,
one answer per note and thread, a draft counting) and write a reply on that
note carrying `draft`, with nothing in the store; `--reply NOTE --draft` drafts
the opening of a new thread where the note sits, which B3 otherwise forbids an
agent; `--delete <dft-id>` takes back its draft while unshared. The note stays
open, "draft waiting" for its person, who reads the drafts, edits them if they
like, and presses **Share**, in any viewer: each becomes the person's record —
a reply, a resolve, a reopen, or a new thread at the note — in that device's
outbox, waiting for Push like any record (D1 holds: there are drafts now, but no
record is pushed that its person did not share and push). Every record made
from a draft is agent-assisted, through the person's edits too (B3, G), and
names the computer that drafted it (`drafted`). Its id is the draft's, so a
draft shared on two devices is one record in the store. An agent there still
edits and deletes nothing in a thread. Everywhere else this document's rules
for agents are unchanged.

| rule | how mdrev enforces it | what no check can stop | checked by |
|---|---|---|---|
| B1: no shared record on an agent's list | `mdrev --notes` and `mdrev-cli notes list` never return threads; a viewer's listing does, only with the viewer key | reading mdrev's files by hand | gate |
| B1: an agent reads a thread only when a local note points at it | `mdrev --thread ID` needs `--for LOCAL`: the person's local note whose `about`, or whose words, name that thread or any record in it; the read is logged, and the printout keeps every reviewer's words under a bar and ends on the person's note | as above | gate |
| B1, B4: a shared record is never obeyed | a check plus visibility: whatever a thread says, the agent's reach into the store is the rows below — answer only, in the thread its note points at, once per note, flagged; its edits to files show in the redline and in git like any edit | what an agent does to files after reading a thread its note pointed at | gate |
| B2: one reply per note and thread | the reply is recorded on the local note (`answered`); a second is refused until the first is taken back. Whether the note asked for a reply at all is the person's to see, in the push list | whether the note's words asked for it | gate |
| B2: no resolve unless a note points at the thread | a resolve or reopen from the command line needs `--for` an open note pointing at the thread | whether the note's words asked to resolve | gate |
| B3: an agent only answers, or revises a draft it was pointed at | opening a thread, hiding, and editing or taking back its person's own records are refused without the viewer key — except a revision of an unpushed draft that the `--for` note names by its own id, which becomes agent-assisted; an agent takes back only a record it wrote from the command line, with `--for` the note it answered, that its person has not edited | — | gate |
| B3: agent-assisted | every record written from the command line carries `agent: true`, set by mdrev, not by an option a caller could leave out; an edit by the person keeps it | — | gate, UI |
| B5: pointing at any comment | `--for` accepts a local note that names the record's id in its words; `--reply` and `--thread` take any record's id | — | gate |
| D1: agents do not push | the viewer's Push needs the viewer key; `mdrev --review-push` needs a person at their own terminal, who is asked y/N every time; the refusal says "ask your person to press Push" | a harness that gives commands a terminal and does not identify itself — it is still asked | gate |
| D2: the person reads what an agent wrote first | the push lists every record, agent-assisted ones tagged with the note that asked; the viewer sends only the ids it showed | — | UI, browser |
| D6: auto-push is the person's, off by default, and never for what a push would ask about | `review auto-push --on` needs the viewer key or a person at their own terminal; the host splits the outbox into plain records and held ones (agent, mention, code, state, unticked in an open list) and makes that split again under its store lock when it sends, so the viewer's minute-old ids decide nothing on their own; the viewer sends only the plain ids, a minute after the last save, from an open page; with the switch off nothing is printed or sent that was not before | a person turning it on and forgetting it is on — the bar says so, and opens the switch | unit, UI, browser |
| E1: an agent names only the project's own store | an agent's `--review-pointer` writes only the store mdrev suggests or its `<repo>-notes`, compared as one repository however spelled, and only one an anonymous read was refused; another URL, `--notify` and `--link` are refused with the command for its person (#s103) | an agent persuading its person to type another URL | unit, gate |
| E3: an agent pairs only a store in the default location the server vouches for | an agent's `mdrev --review-pair --email --name` pairs when the store is the project's own repository or its `<repo>-notes` at `refs/notes/mdrev-review`, the server confirms the email and the store is known private, and records that an agent made it; otherwise it only asks, and hears why; only the person overrides a mismatch or pairs with a store that is public or unknown; without a pairing nothing is fetched, written or pushed | as for D1 | unit, gate, browser |
| #s188: an agent names the machine's channels only on its person's word | `mdrev --channels NAMES\|none` is not refused from an agent (Hong, 2026-10-20, #s190), unlike `--notify` and `--link`: it records that an agent set them and prints what it set and the paired projects that will now tell people, which the agent tells its person; the hint an agent is given says to ask its person which channels first | an agent naming them without asking | test |
| H1: subscribing to the project, unsubscribing, and another email are a person's | `review subscribe` without a document, `review unsubscribe` and `review confirm` need the viewer key or a person at their own terminal; an agent subscribes its person to a document only with `--for`, under the pairing's email; another email waits for a code its person types back | — | gate, browser |
| H2: agents tell no one | notifications go only after a push, which agents cannot make (D1); a message from an agent's record says "agent-assisted" | mentions an agent wrote into a reply its person pushes: the push list draws them as people | gate, browser |
| H6: an agent reads nothing | `review read` needs the viewer key; `--thread` marks nothing | — | gate |
| H7: nothing an agent runs sends subscriptions or read marks | a send happens only for the viewer key or a person at their terminal: the guest's fetch route passes `--viewer`; an agent's `review fetch` and `--review-status` send nothing | — | gate |

What no check can stop takes an agent going around mdrev on purpose —
reading its private files or the key, faking a terminal, or driving the
viewer in a browser as its person would. That is not a mistake an agent makes
by following, or misreading, its instructions, which is what these checks
are for.

## Design

### The switch in the store's ref

For a store in the project's own repository, shared review is turned on by
one write to the store's ref (#s1560; Hong's #s1553, design accepted on
#s1565): a file `.mdrev.json` at the root of the ref's tree, beside
`records/`.

```json
{"v": 1, "review": {"branch": "refs/notes/mdrev-review", "state": "on"},
 "notify": {"channels": ["email"], "link": "https://code.example.com/g/p/blob/{commit}/{path}"}}
```

- `review.branch` must be the ref the file sits in. A file copied from the
  notes ref to the stand-in branch is refused, and said. A ref cannot be
  found from inside itself, so this field is a check, never directions.
- `review.state` is `on` or `off`. Anything else is unreadable, and the
  machine keeps what it knew. A missing switch never means off.
- There is no `remote`: the store is the repository the switch is in.
- `notify` has the project file's shape, read by the same rules (channel
  names, https links only). `v` lets a later version add fields.
- `git show refs/notes/mdrev-review:.mdrev.json` reads it. Messages tell the
  two apart: "the switch in the store's ref", against ".mdrev.json on main".

**Where it is looked for.** A `.mdrev.json` that names a store comes first
and wins outright. Otherwise the switch, in the project's own repository —
`upstream` when it is on `origin`'s server, or where the store's own server
said the shared repository moved (#s4285), else `origin`, as
`--review-pointer` chooses — the notes ref before the stand-in branch, both
asked in one `ls-remote`. When both hold a switch, the notes ref's is used and
the status names both. A `.mdrev.json` with only `notify` names no store: the
switch is looked for, and the file's `notify` beats the switch's.

**Reading it before pairing** (E3, amended). `ls-remote` gives only a sha, so
the switch is read with a depth-1 fetch of its ref that leaves out every blob,
into a scratch repository, and then its one blob; no record is fetched or
parsed, and the scratch repository is deleted. A server that refuses filters
gets the depth-1 fetch alone, said in the event log. A paired machine needs
nothing extra: every fetch of the store brings the tip, and the switch with
it.

**What a checkout remembers** is `~/.mdrev/switch.json` (under
`MDREV_STATE_DIR`), beside `notify.json` and outside `review/`, keyed by the
checkout's root: the repository asked, the ref, the answer (`on`, `off`,
`none` or `unknown`), the switch's text, when it was asked, the remote it was
asked through, and, where `upstream` followed a move to another server, the
store's address before it (#s4285). A viewer's
quick status reads it as a plain file and runs no git. When an answer is
missing or due (`none` after an hour, a day after three in a row; `unknown`
after five minutes; `on` and `off` after an hour, which a paired machine's
fetches refresh sooner), the quick status says `discover: "due"` and the host
starts one `mdrev-cli review status --discover` in the background for that
checkout: never prompting (ssh in batch mode), at a low priority, one at a
time. While that ask runs, the host tells the page `discover: "asking"`,
and the page reads the state again every few seconds, for a minute at most, so a fresh clone's page shows the store a teammate
turned on without a reload. An explicit `--review-status`, `--review-pair`, `--review-pointer` or
push asks at once; a push to the repository it already knows asks through its
own fetch, which reads the switch at the tip. A push or a pairing first checks
that the project's remote still names the repository the remembered switch is
in: after a `git remote set-url`, it asks the one named now, and where that one
has no switch on, gives no answer, or cannot be asked (say, while another mdrev
on the computer is asking it), it refuses and says how to send the store there,
rather than send anything to the old one. An ask with no answer is
`unknown` and never turns off what was known.

**Turning it on** — `mdrev --review-pointer` in a project with no
`.mdrev.json`, the store in its own repository (no `--store`, or `--store`
naming that same repository):

- The visibility check comes first, for a person and an agent alike: a
  repository anyone can read is refused, with its private `<repo>-notes` and
  the `.mdrev.json` route (`--store`); one whose server does not answer, or
  whose address mdrev cannot ask about as a stranger's git would (an ssh host
  alias, `git://`), is refused until it can tell (#s1561's guard 3). A path on this machine
  is this machine's.
- The switch is written and pushed now, with the person's git and identity:
  one commit on the ref's tip adding or replacing `.mdrev.json`, `records/`
  as it is — or, where the ref is missing, its root commit holding only the
  switch. A push that lost a race builds again on the new tip. Nothing is
  committed on the code branch. "shared review on: the switch is in <repo>'s
  refs/notes/mdrev-review; every clone finds it."
- A server that refuses refs outside `refs/heads` gets the stand-in branch
  `mdrev-review`, and the output says so.
- `--in-file`, a `.mdrev.json` already there, or `--store` naming another
  repository take the file route below.
- An agent follows E1 as before: the project's own store, on its person's yes,
  never `--notify` or `--link` — and never `--off`, a person's act at their
  own terminal (#s1566).
- Pairing at a terminal, in a project that names no store, offers the switch
  ("Turn shared review on there, for everyone?") before it pairs.
- Writing a note in the viewer where it is off (#s3484; Hong's choice C on
  #s3467): the note's composer says only its writer can see it, and offers
  *turn on…* beside *not now*. On a computer, *turn on…* shows what turning on
  does and this command, `mdrev --review-pointer <checkout>`, to run in a
  terminal: the page runs nothing, so the checks above stay where they are.
  On the team service it opens the repository's Turn on in Settings. A switch
  someone set to off gets no such line. On a computer it shows only where
  shared review is known to be off: the project's repository answered the
  last ask for its switch, and holds none. Before that ask, or where it got
  no answer (offline, a remote that cannot be reached), nothing is said, so
  the page never calls it off where it only could not ask. *Not now* keeps it away for that
  repository in that browser. Turning on shares no note (A1).
- A team's default, on the team service (#s3485; the same choice C): a
  team's leader ticks *Turn on shared review in repositories the team adds*
  in the team's Team library, under the team in Settings → Teams (#s4953), and
  each repository the team adds after that is turned
  on once, as the leader, with the switch alone — never a branch, a merge
  request or anyone's own code token. What the team listed when it was
  ticked, a switch someone set off, and a store already named are left as
  they are; a repository that would need more (a `.mdrev.json` naming no
  store, a public one), or that code-access says the leader may not write to
  (#s4097), is listed for the leader to turn on by hand.

**Turning it off, and changing channels.** Anyone who can push to the
store's ref can, as anyone who can turn it on (#s1553's accepted cost).
`mdrev --review-pointer --off` writes `"state": "off"`: the project names no
store, records waiting in an outbox show as waiting for another store, and
pushes are refused. `--notify a,b`, `--notify none` and `--link` rewrite the
switch's `notify`. The status says what turned review on — "shared review on,
by the switch in <repo>'s refs/notes/mdrev-review, written by NAME on DATE" —
and its JSON carries it as `switch` ([On the command line](#on-the-command-line)).

**A change of channels or link is shown, asked and kept** (#s1566, guard 1;
#s3040). Anyone who can push notes could redirect where notifications go, so a
change stays a person's, at their own terminal: `--notify` and `--link` show the
channels and the link as they are and as they would be, one line each — what
changes ("channels: email → chat", "link: … → …") and what stays as it is
("link: … (unchanged)") — and ask `Write this? [y/N]`, on stderr, so the
command's output stays its answer. Anything but yes writes nothing ("nothing
written" on stderr, exit 1). The same holds for the file route, before
`.mdrev.json` is touched. The switch's question is asked against the ref's tip:
a teammate's push between the question and the write, or the retry after a lost
race, holds a switch the person never saw, so it is asked again against the tip
as it stands now, and a no there writes nothing too. The commit
says what it replaced in a `Changed:` line (`Changed: channels email →
chat`): the switch's commit in the store, where `Machine:` and `Pushed-as:`
follow it, and the file's in the code's own history. So who (the commit's
author), when, old and new are kept where the change was written. An agent is never asked: it may
not change them at all (E1), and a host's own panel shows its proposal before
it runs.

**A move is said, and the old channels hear of it** (#s1566, guard 1(b) and
(c)). A paired machine's fetch reads the ref's history for the last change of
the switch's channels or link — every commit that wrote `.mdrev.json`, so a
raw-git one counts as mdrev's does; a switch dropped and put back unchanged
(R4) is no change, nor is a change of state alone — and `--review-status`
says it however long ago: "notifications last changed: channels email → chat,
by NAME on DATE (commit)", in its JSON `switch.notifyChanged`. The change is
credited to the commit that made it, read by parents, so a merge that took
one side's switch credits that side (#s3064); what it changed from is read
along the ref's own first-parent line (#s3267), so a merge that kept a side's
switch byte for byte still tells the people of the channel the ref's own line
left; where that side's switch equals what the ref's own line itself said
before, the merge turned the line back and is credited itself, not the ancestor
that never moved, while a side an earlier merge took keeping the ref's own
switch — whose bytes never reached that line — stays credited (#s3267). It reads
the last 5,000 commits of the switch's history — every merge counts toward the
window, whether or not it changed what the switch says — with one git each for
the list and for what they wrote; where they hold no change and the history goes on past them, it
names none rather than guess. Where there are
5,000, the oldest of them is read only as what the next one changed from: a
change it made, even a first naming of channels, can't be told from what came
before it, so no change is said, and nobody is named for it. For a week after
the machine first sees such a change — from when its fetch found it, not the
commit's date, which whoever wrote it chose — its first push that tells
anyone says so at the top of every message — "Where this project's review
notifications go changed on DATE, by NAME: channels email → chat." — and
sends through the old channels too, those the new ones do not name, where the
machine has their tool and the channel knows the person: the people the old
channels reached learn where they went, and from whom. A message names only
the old channels that carried it. Where the switch still names channels and
an old channel reaches someone, the old channels send first, within half of
the time left, each copy naming its own channel alone, and the new channels'
copies then name those that took it to their reader — so one whose send
fails, or never answers, is named in no copy that arrives. A slow old channel
leaves the new ones that much less time. Where the switch names no channel
now, every channel sends at once: an old channel's copy names that channel,
and this machine's own channels' copies name none. The move counts as told
once a message went through one of the old channels — the new ones alone
tell nobody who was moved away; a push that got none through them leaves it
to the next.
But where this machine has the tool for none of the old channels, no later
push from it could do better: its first push that tells anyone counts the
move as told, so the new channels' readers are not told it again on every
push for the week (#s3113). Where it has the tool for even one, a push that
got nothing through them still leaves it to the next.
Once per machine; the push's answer carries it as `notified.moved`. Where
the switch now names no channel (`--notify none`, or its `notify` taken out
and nothing put back), the old channels hear that it moved and nothing else
— no note, no document, no link; a machine's own channels, where the switch
leaves it to them, carry the notes with the word that it moved. Only a channel's name and an
https link are written as the history has them, and a link only with no
control or bidirectional character in it — the one test every link mdrev
uses is held to, `--link` and the project's file included; anything else is
said in words ("a name mdrev refuses"), and so is an author's name that is not one. A
switch that first names channels, where none before it named any — after
`--notify none`, a link alone, or nothing — moves nobody's, and is not told,
through the new channels or any; one that names channels after a switch that
had dropped them moves the people of the ones it dropped. A change of the link
alone, where the switch names no channels before or after it, moves the people
of the channels it last dropped while this machine has told them of that drop
by no push yet: they hear of both with it, once. Otherwise it moves those this
machine's own channels reach, which reached them before it, and is told once
through those, where the switch named a link before; a first link, after a
switch that named none, is a first naming and is not told. A machine reading the
history for the first time (newly paired, or newly upgraded) takes a move as
seen when it was made, unless the switch it last fetched said otherwise: it
does not tell an old move again. On the team service, whose own channels
decide, none of this applies.

**Teammates need a release that reads the switch** (#s1566, guard 6): the
one this change shipped in, the first to read it, or a later one. A release
from before it finds no `.mdrev.json`, has no shared review there, and keeps
its person's notes on their machine with nothing said — it cannot be told. So
the person who turns the switch on is: a line of the turn-on message names
that release ("teammates need … or later to see it"), the status of a project
the switch turned on says it too, and its JSON carries it as `switch.needs`,
as `--review-pointer`'s answer carries `needs`. A
switch written in a later format than this mdrev's (`"v"` above 1) is still
obeyed, and the status says to update mdrev to read all of it
(`switch.newer`).

**Every push carries it forward.** A push builds on `read-tree <tip>` and
adds only `records/<id>.json`, after a lost race too, so the switch is kept by
construction (every mdrev since 332b0f69 does this, so older ones carry it
forward). A test holds this for a push that lost a race to a teammate's: it
builds on the winner, and keeps the switch byte for byte — or, where the
winner dropped it, puts back the one it knew (R4). In switch mode, a fetch that finds the ref gone creates nothing: the
push is refused, the records wait, and the command to send the store back is
given. A tip that has `records/` but no switch, where this machine knew one,
was rewritten by a push without mdrev: the next push puts back the last switch
this machine read, unchanged, and says so (R4). A switch that changed between
two fetches is said in `--review-status` for a week, with who changed it and
the commit (F1): said as a move of the channels is, a refused name, link or
author in words, in the text and in its JSON `switch.changed` alike. Who
changed it is the commit that last changed what the switch says (its state,
channels or link), read from the last 5,000 of its history, every merge taking
a slot, where what it says changed: a commit that only rewrote it saying the
same is not named for that change, and where those 5,000 hold no change,
nobody is. Nor is anyone where the change was made by the oldest of the 5,000,
which can't be told from what came before it: what changed is still said
(#s3113).

**Older versions** see no store without a `.mdrev.json`: they carry the switch
forward, but show no threads. One that offers `--review-pointer` there commits
a `.mdrev.json` naming the same store, which then wins; the status and the
viewer say so, and what differs (state, channels).

### The pointer

A `.mdrev.json` committed with the project names its store, and wins over a
switch (#s24; Hong, 2026-10-08: "the pointer file for shared review notes is
optional, I'd like to make it mandatory"; #s1560: the switch is the default
for a store in the project's own repository, and the file the way to name any
other — `mdrev --review-pointer --in-file`):

```json
{"review": {"remote": "https://code.example.com/team/proj.git", "branch": "refs/notes/mdrev-review"}}
{"review": {"remote": "git@code.example.com:team/proj-review.git", "branch": "main"}}
```

`.mdrev.json` at the root of the checkout, read from the working tree. Its
shape is `{"review": {"remote": "<git URL>", "branch": "<ref or branch>"}}`,
and both are required: a pointer missing either is an error, said in the
viewer and the status, not a store.

- `remote` is the store's repository: usually the project's own.
- `branch` is a full ref (`refs/notes/…`) or a branch name.
- `mdrev --review-pointer --in-file` writes it: the checkout's `upstream`
  remote when it is on `origin`'s server (else `origin`), ref
  `refs/notes/mdrev-review` — or the repository `--store <URL>` names, at the
  same ref, which needs no `--in-file` — and commits that file alone. In a
  project that already has a `.mdrev.json`, `--review-pointer` changes it. A store taken from the checkout's
  remotes was a different store in every fork and mirror, and changed
  whenever a remote did; written down, it is one store for every clone, and a
  change to it is a commit everybody sees.
- Nothing has to exist beforehand: the first push creates the ref, as a root
  commit holding `records/` — and the switch, where it turned review on — in
  an empty repository too.
- A server that refuses refs outside `refs/heads` needs a branch name
  (`{"review": {"branch": "mdrev-review"}}`); a push it refuses says so (E1).
- One repository can hold mdrev's ref beside other tools' hidden refs — taskq's
  shared queue at `refs/notes/taskq`, for one: they never touch each other.

**Every clone finds the store (#s11).** A mirror's or a fork's `origin` is
not where the threads are, and the pointer says where they are. The person
pushes the pointer's commit with their code. When a pointer names a repository that is not this clone's `origin` (nor its
`upstream`), the status and pairing say both: "this clone's origin is X; the
review store is at Y" — except when Y is X's own `<repo>-notes`, the private
store a public project keeps beside itself (E0), which they call just that.
A pointer that is there and cannot be read is said so, in the viewer and the
status, never taken for "no store". A project with neither a pointer nor a
switch has no shared review: the status says how to turn it on, and the
viewer says nothing.

### Pairing

Through the agent, in chat (the skill's way):

```
agent: mdrev --review-status        # the store, and "this machine is not paired"
agent asks: which email (default: your git email)? a display name?
agent: mdrev --review-pair --email hong@example.com --name Hong-on-laptop
        # → "paired: you write as Hong-on-laptop <hong@example.com>
        #    checked: this machine pushes to code.example.com as the account
        #    hong, and hong@example.com is that account's email — OK
        #    the store is where this project keeps its review by default"
```

When the store is not in the project's default location, the server cannot
vouch for the email, or mdrev cannot tell that the store is private, the
same command only asks (#s103, #s105):

```
        # → "asked to pair: you write as Hong-on-laptop <hong@example.com>
        #    (not paired yet: the server could not say whose account this
        #    machine pushes as)"
person: opens any document in mdrev; the viewer shows the store, the email,
        the name and what the server said, with Confirm. One click pairs the
        machine; a mismatch needs "pair anyway" ticked first.
```

Or in the person's own terminal:

```
review store:  https://code.example.com/team/proj.git, ref refs/notes/mdrev-review
               (named by .mdrev.json)
readers:       everyone who can read that repository, and its mirrors
Pair this machine with it? [y/N] y
Email [hong@example.com]:
Display name on this machine [Hong Tang-on-laptop]: Hong-on-laptop
checked: this machine pushes to code.example.com as the account hong, and hong@example.com is that account's email
paired: you write as Hong-on-laptop <hong@example.com>
```

**Who the server says you are.** The account comes from git itself, the way
a push authenticates: the credential helper's username for an https store
(only that line of its answer is read), the server's greeting for an ssh one.
Its emails come from the host's CLI when one is logged in as that same
account: `gh` for github.com (verified emails, which needs the `user:email`
scope; a refusal says how to add it), `a1` — the corporate code host's CLI — for any other server, asked by the account it is logged in as, not by a host name the binary would carry. The
email matches one of those emails, the account when it is an email, or the
account's name. The company's code host greets an ssh key by a person's name
(`Welcome to Code, <name>!`), which several people may share, so that name
counts as an account only through `a1` (#s4960): `a1`, logged in on this
machine, must find exactly one person whose nickname or real name it is, and
that person's email must be the `a1` login's. The account is then that email,
and the pairing matches when its email is exactly that one. Any other email,
several people with the name, an `a1` missing or not logged in, a person
other than the login, or a list as long as `a1` prints (20, so one more may
be missing) leave the greeting unknown, never a mismatch: the account is
mdrev's inference rather than the server's word, so it can confirm an email
but not refuse one. A greeting that names no account, no stored credential, or a store
on a local path is unknown: the pairing goes ahead, marked unconfirmed. The agent's request asks
the server at once, so it hears a mismatch while it can still ask its person
again; the viewer's Confirm asks it again. The pairing records the check, the
account and where they came from, and each push commit carries them as
`Pushed-as:` — checked at pairing and self-reported since; the server's own
log is the authority on who pushed. A team service that pushes with an account
of its own names that account, for the person signed in to it, whose name and
email the commit carries as its author.

Confirming sends what the panel showed, and a request changed since is
refused, as a push sends only the ids it listed. A request is good for a day.
Pairing again re-stamps this machine's unpushed records with the new email
and name: they were written here, and stay the person's to edit and take
back. The pairing is a file in the machine's copy of the store, which also
records the project it was made from, and the store's root commit: a store
that changes later is recognised and said, and one that moved is followed
(below). A store is its repository however its URL is spelled — ssh or
https, a user, a port, a trailing `.git` — plus its branch; a different
repository or branch is a different store and needs pairing again, unless it
is the same store, moved. Pairing again changes the email or the display
name.

**Pairing on a team's mdrev service** (#s128) asks E3's question with another source. The service
keeps a state directory of its own for each person — the machine's copy of
each store they pair with, their outbox and their read marks, as
`~/.mdrev/review/` holds them on a machine — and each store is fetched and
pushed with the person's own linked code server token, so who may read or
write it is the code server's answer, as for any fetch. The email is the one
their single sign-on names, checked against the account that token signs in
as, as the server check above does for a machine's credential; the display
name is "<their name>-on-service", with one machine id for the person's state
directory, so a thread shows which records were written there. The person
pairs in a page on the service (a repository's page, or Home's **Pair**, for
a store not paired yet); their agent, which has no hands on the service,
pairs nothing there. With a token that cannot write, the service offers no
Push and the records wait in that outbox until one that can is linked. A
laptop joined to the service (`mdrev --join`) keeps its own pairing and
outbox, as any machine does: each outbox is pushed from where it was written.

### A store that moves

Repositories move: a group renamed, a project transferred to another team,
another server. Hong, 2026-10-08: "once mdrev --review-pair is done for a
checked out repo, it will automatically discover the moved repo without
rerun the --review-pair". When `.mdrev.json` names a store this machine has
not paired with, and the machine is paired, for the same project, with
another, mdrev asks whether they are one store:

- **The same root commit.** Every store begins as one root commit holding
  only `records/`, so that commit is the store's identity: a mirror, a
  transfer and a `git push --mirror` all keep it. mdrev reads it at the new
  home with one fetch of that one ref into a scratch repository, the only
  read it makes of a store this machine has not paired with, and only when
  there is a pairing it could be. What it learns is kept a while (an hour,
  five minutes when nothing was there), and an explicit `--review-status` or
  `--review-pair` asks again.
- **Nothing pushed yet, and the checkout moved too.** A store nobody wrote to
  has no root commit to know it by. Then it is the same store when the new
  home is a repository this checkout itself uses: its person repointed their
  own remote (`git remote set-url origin …`), which a commit to `.mdrev.json`
  alone cannot do. A checkout that still fetches from the old home — a
  transfer leaves a redirect, so nothing tells its person — is told the exact
  `git remote set-url` that lets the pairing follow, beside "the store
  changed".

A checkout whose folder was renamed or moved is still the same checkout. A
pairing names the checkout it was made from by its path (its git common
dir), so once nothing is at that path the pairing can be this checkout's.
A root commit says which store it is, never which checkout. What says which
checkout is the project's first commit, which the pairing keeps on this
machine: it survives a moved folder and a moved address, and a full clone of
the project has it (#s610; Hong's choice, #s611). So the pairing follows a store holding
its root commit when this checkout has that first commit, whether the store
is in the project's own repository or a separate `<repo>-notes`, which is no
remote of the project. A pairing that cannot say, because it was made from a
shallow clone or this checkout is one, or was made before this and has not
been used since, follows only a store among this checkout's own remotes
(#s584; Hong's decision, #s594); a pairing made before this learns the first
commit the next time its own checkout uses it. A checkout without that commit,
such as a single-branch clone that lacks it, pairs again. Another project
pointing at a copy of the store does not take a pairing that knows its project,
and that copy is not read for it.
A full copy of the project has the same first commit and passes; that is
accepted, since nobody is expected to make one to take a pairing (#s607). From
then on the pairing names the checkout where it is now, and so does a new
clone of the project that uses the pairing where it is. While the checkout it was
made from is still there, cannot be read now, or is on a drive that is not
mounted (its path stops at the folder drives are mounted in: `/Volumes` on
macOS; `/mnt`, `/media` or `/run/media` on Linux), only that checkout carries
it to a new home, as before. A drive mounted at a fixed folder of its own,
such as `/mnt/nas`, leaves that folder there, empty, when it is not mounted,
so a checkout on it reads as gone.

When they are one store, the machine's copy — the pairing, the bare copy,
the cache and every unpushed record — becomes the new home's, and the
pairing records where it came from. On the same server, that is all: nothing
is asked, and `--review-status` says "the store moved here from …" for a
week. On another server, the email is checked against that server's account
first, as pairing checks it: a match, or a server that cannot say, carries
the pairing (marked as the check came out); a mismatch carries the records
but not the pairing, and the person pairs again — as does a new home that
anyone can read (E0). The viewer and the status say which.

Anything else is another store: a different root commit, or a root at one
side only. One case is said in its own words, because it is how most moves
go: a project moved with `git push --all`, or a server's import, arrives
without its `refs/notes/*`. The new home has no store at all, while this
machine's has records. The status says the project moved and its store did
not, and gives the command that sends the ref after it — from the old home,
or from the machine's copy as last fetched. Once it is there, the pairing
follows it.

Following is a person's pairing applied to the same store at a new address,
never a pairing made by an agent or a commit: it happens only for a store
this machine paired with, and the pairing's email, name and check go with
it. One thing it does give a commit to `.mdrev.json`, known and accepted (#s24):
it can move where this machine's records go, on the same server, to another
copy of the same store. mdrev says so each time, in `mdrev --events` and for a
week in `mdrev --review-status`.

**The server says it moved** (#s1566, guard 5). A repository renamed or
moved on its server answers at the old address for a while and says where it
went: git's own warning when an HTTP fetch is redirected ("redirecting to
…"), GitLab's "Project … was moved to …" and GitHub's "This repository
moved" over SSH. A store's fetch keeps what git says (it runs without
`--quiet` for this), and where the server named another repository,
`--review-status` says so with the command that follows it, in its JSON
`storeMoved` (`{to, at, where, command?}`; `where` is `file` or `ref`, as in
`switch.where`):

- a `.mdrev.json` naming the store at the default ref: "the server says the
  review store's repository moved to NEW: mdrev --review-pointer --store NEW
  names it there in .mdrev.json — commit that and push it with your code, so
  every clone follows";
- a `.mdrev.json` naming it at a ref of its own: no command, since
  `--review-pointer --store` names the default ref, and following it would
  leave the store and this machine's pairing behind. The warning says to
  change "remote" to the new address and keep "branch" as it is;
- the switch in the project's own repository, which names no repository: "the
  server says this repository moved to NEW: git remote set-url REMOTE NEW
  follows it, and the switch, which names no repository, moves with it",
  REMOTE being the remote the switch is read through — `upstream` where the
  checkout has one on origin's server, as in a fork whose shared repository
  is upstream, else `origin` — when it fetches from the store. Once that
  remote has followed, the command names the next remote that still fetches
  from the store's old address, so running the commands as they come ends
  the warning. Where no remote does, and the switch's remote has no push
  address of its own left at the old store, no command: the warning says to
  point the remote the switch is read through at the new address. A remote with two fetch addresses gets the form git takes for one
  of several, `git remote set-url REMOTE NEW '^OLD$'`, the old address
  escaped, since git reads it as a pattern; plain `set-url` is refused there.
  A push address the switch's remote has of its own, still at the old store,
  keeps the warning, as a fetch address does, and gets
  `git remote set-url --push REMOTE NEW`, so the code's pushes go to the new
  home too; a remote named for its fetch address takes its push address
  along. Another remote whose push address alone is at the old store keeps
  no warning and is never named (#s4194).

Once the store is named at the new address, the command having been run,
the warning goes at once, before any fetch. For the switch, that is when no
remote fetches from the store at its old address, one fetches from it at the
new, and the switch's remote has no push address of its own left at the old.

**A fork's shared repository that moves to another server** (#s4285; Hong,
#s4270: "keep reading upstream after a move its server named"). In a fork
the switch is read through `upstream`, on `origin`'s server, so the command
is `git remote set-url upstream NEW`. Once it is run, `upstream` is on
another server than `origin`, which #33 alone takes for an outside project.
So `upstream` stays the store's remote, on any server, when the switch was
read through it and it names the repository the store's server said the
store moved to, compared as every store address is (scheme, user and port
aside). The checkout remembers which remote it read the switch through, and
the move it followed, so this holds while `upstream` names that repository,
and through a further move its server names. A switch read through `origin`,
or remembered by an older mdrev that did not say through which remote, is not
followed. A first ask there that fails, before this machine can read the new
server, or that finds no switch, keeps what was known, as at the old address:
a switch not found is said as gone, never taken for off. Notes written before
the move go to the new home with the next push. Any other `upstream` on
another server is still passed over.

A fetch the old address refuses, with the same words, says it in its failure
in a word, and the status says the new address and its command as for a fetch
that answered, never beside an older one. The warning goes when a fetch that
answers says nothing of it; a refused fetch that says nothing leaves it as it
was. Only a plain address that names another repository is offered: a
redirect to another spelling of the same one is none, and an address that is
not printable ASCII, or that the store's own address rule refuses (a remote
helper such as `ext::` or `fd::`, a scheme git hands to a program, a leading
dash, a host or user that starts with one), is never offered as a command.
mdrev changes nothing itself: the file is reviewed with the code, and the
person runs the command. A server can name another host: read the address
before running it, as you would any you are given. Where the new address is
on another server than the old, the warning says so.

Where the password comes from a credential helper, git says an HTTP
redirect only when the server sends it before asking for credentials; with
the password in the address (`https://user:pass@…`), git says it either way
and the fetch succeeds (git 2.54). With a helper, a server that asks first
and redirects after makes the fetch fail instead, whenever git has a second
request to send: git follows the
first request to the new address but sends the next one to the old address
again, which answers it with a redirect too, and git stops with "RPC failed;
HTTP 301", naming no address (git 2.54). Under git's protocol v2, the default,
there is always a second request. Under the older protocol v0, a fetch with
nothing new to bring sends none, and succeeds without a word. A fetch refused
with an HTTP 301 or 308 is read as a move the server did not name (#s3049):
the failure says the server says the store moved without saying where, and
to ask whoever looks after it for the new address, or open the old one in a
browser, which follows the move. There is no address, so no command and no
`storeMoved`. The server's SSH notices, and a refused fetch that names the
new address, are said as above. Whether a fetch is refused is read from
git's own words, never from the addresses it quotes: a store whose name
holds "permission" or "403" is no refusal.

### The machine's copy

One directory per store and machine, outside every checkout, so every clone
and worktree of the project shares it:

```
~/.mdrev/review/<host>-<path>-<branch>-<hash>/
  pairing.json      the pairing: store, email, display name, when, the store's root commit, the project's first commit
  pair-request.json a pairing an agent asked for, until its person confirms it
  store.git/        a bare clone, written only by mdrev
  outbox/<id>.json  unpushed records
  outbox/sent/      pushed records, with what stayed local
  outbox/deleted/   records taken back before a push, and changes that came too late (*.diverged.json), kept
  cache.json        the pushed records, in landing order, as of the last fetch, the switch at the tip, and the
                    last change of its channels or link, with when this machine first saw it (notifyHistory.seen)
  move-told         the commit of the last such change this machine told the old channels of (#s1566)
  lock              held during a fetch, a push, an edit or a take-back
~/.mdrev/switch.json  each checkout's answer about the switch in its store's ref (#s1560)
```

- **Writing** a record writes one file into `outbox/`: temp file, then
  rename. Each file wraps the record with what stays local: whether an agent
  wrote it, the `--for` note, the notes that asked for a revision, and the
  earlier wording of any edit with who replaced it. The wrapper is stripped
  from what is pushed, and kept in `outbox/sent/`. The machine's id is one
  file in `~/.mdrev`, shared by every store.
- **Reading** is `cache.json` plus `outbox/`, deduplicated by id, the store's
  copy winning. No git touches the store on the read path.
- **The lock** is a file holding the holder's pid, host and start time. A
  lock whose process is gone, or that is older than five minutes, is taken
  over, and git's own lock files in `store.git` older than a minute are
  cleared with it. An edit or take-back that waited for a push which sent the
  record says so.
- **Fetching** fetches the branch into `store.git`, asks a person where that
  is not the store last seen on this machine (F1), reads every record,
  orders them, notes any record changed or removed after it arrived (F1),
  and writes `cache.json` (temp file, then rename). It reads the switch at the
  tip too, with the last commit that changed it, and a switch changed since
  the fetch before is said (F1); every checkout here whose switch this is
  learns it. A missing branch is an empty store where none was seen yet —
  except in switch mode, where it is the ref gone, refused and said (#s1560); any other failure, such as a
  mistyped URL, is an error. A copy
  that git finds damaged is set aside and fetched afresh, once.
- **Pushing**, under the lock and within one minute overall: fetch; build one
  commit on the fetched tip that adds every confirmed outbox record not
  already in the store, through a temporary index; push it. If someone pushed
  first, fetch and try again, after a short pause so that two machines which
  beat each other do not meet again in step. A ref that cannot be taken is
  said within seconds rather than tried for the minute: a name that collides
  with another ref's at once; a ref the server may not write — its refs there,
  or their logs, not writable for the server's git, such as a folder another
  account owns — at once, for whoever keeps the store to make them writable; a
  lock on the server once it has stayed five seconds with the ref standing
  still — one a push that died left behind, which whoever keeps the store
  removes. A push whose objects the server cannot store — its repository not
  writable there, a read-only or full disk — is said at once too: it is not
  the network, and no try helps until whoever keeps the store fixes it; so is
  a push the server refuses at unpack, for its size limit or its object
  checks. In switch mode the commit keeps the switch, and puts back one a
  push without mdrev dropped (R4), and a switch that says off refuses the
  push (#s1560). On success the pushed files move to `outbox/sent/`, and `cache.json`
  is rewritten. A record already in the store is not sent again: unchanged, it
  moves to `outbox/sent/`; changed since, it moves to `outbox/deleted/` as
  `<id>.<time>.diverged.json` and the push says so. A retry after an uncertain
  push is safe for records that did not change in between, and says so for
  those that did (D3).
- **git** runs with the person's own configuration and credentials, so
  whatever reaches the code server reaches the store. mdrev adds only: no
  prompts, a time limit on every network call, and the paired identity as the
  store commit's author.

### A store deleted or rewritten

mdrev never deletes the store or rewrites its history; only raw git or the
server can: a force-push to the ref, the ref or the repository deleted. Each
machine's next fetch notices (F1).

**On a person's own computer, they are asked first** (#s8369). The history
found does not hold the last commit this computer saw, or no store is there.
Then nothing is sent: no note, no read mark or subscription, no switch. The
notes shown and the pairing stay as they were. A push, the page and
`mdrev --review-status` name the address, say that it is not the store last
seen on this computer, and what to do for each of the two likely reasons:

- **Another project has this address now, or the address is wrong.** Put it
  right: this checkout's remote, or the store named in `.mdrev.json`. The next
  push sends what waited.
- **Somebody rewound the store or made it anew.** Put it back, as below: a
  store put back holds what each computer saw, so nobody is asked. Or, if the
  one there now is right, its person says so, once on that computer: with
  **this store is right** on the page, or with `y` where `mdrev --push` asks in
  their own terminal (`mdrev --review-pointer` asks there too, `--off`
  included). An agent is refused, with the words for its person. Where the
  switch turned shared review on and went with the ref, a push still makes
  neither anew: only `mdrev --review-pointer` does, once its person has said
  yes, and the page names that command in place of a button.

The yes is for the store that was shown; one that has changed again by then
is asked about again. After it, what waited is sent, `mdrev --review-status`
warns that the history was rewritten, and what the machine knew before is kept
beside `cache.json` as `cache.<old tip>.json`; removing that file ends the
warning. The event log has `review.other-store` when the other store was
found, and `review.rewritten` when it was taken. A fetch that fails is an
error, never this question, and a new clone, or a store that moved with its
history, asks nothing.

The old commits stay in that machine's `store.git`: mdrev never prunes it, and
git's own automatic cleanup keeps a commit no ref reaches for two weeks at
least.

There is no command to put the store back (Hong, 2026-12-01, #s3790). Whoever
can push the store's ref puts it back with plain git, from any machine whose
copy still has the old commit:

```bash
ls ~/.mdrev/review/*/cache*.json             # cache.json, or the copy kept aside once somebody has said yes
D=~/.mdrev/review/<that folder>
OLD=$(jq -r .tip "$D/cache.json")            # the store's tip before; after a yes, from "$D/cache.<old tip>.json"
git --git-dir "$D/store.git" cat-file -t "$OLD"   # "commit": this machine still has it
```

`URL` and `REF` are the store and its ref, as `mdrev --review-status` names
them (`refs/notes/mdrev-review` unless the pointer says otherwise).

- **The ref was deleted**, so the store is empty: push the old tip back as it
  was. Every machine's next fetch reads the records again, and asks nobody.

  ```bash
  git --git-dir "$D/store.git" push "$URL" "$OLD:$REF"
  ```

- **The ref was rewritten** and holds other commits now: never force the old
  tip back over what was pushed since. Merge the two in a scratch repository
  and push the merge, which adds to what is there:

  ```bash
  git init -q /tmp/store-restore && cd /tmp/store-restore
  git fetch -q "$URL" "$REF" && git checkout -q -b now FETCH_HEAD
  git --git-dir "$D/store.git" push -q /tmp/store-restore "$OLD:refs/heads/old"
  git merge --allow-unrelated-histories -m "restore the records of $OLD" old
  git push "$URL" "HEAD:$REF"
  ```

  Each record is a file of its own, `records/<id>.json`, added once, so the
  two sides do not collide. Where both hold the same id with different
  content — a record changed without mdrev — or a different switch in
  `.mdrev.json`, keep the store's current one unless you mean otherwise.

A machine whose copy no longer has the old commit can use another reviewer's;
any machine that fetched the store before it changed has it. The file kept
aside still lists every record the machine knew, to read.

### Records

A record is a JSON file, `records/<id>.json` in the store:

```json
{
  "v": 1,
  "id": "shr-mgb8x2k1-7f3a",
  "kind": "note",
  "thread": "shr-mgb8x2k1-7f3a",
  "re": null,
  "path": "docs/plan.md",
  "commit": "8c1e2f…",
  "ref": "main",
  "blob": "41a9c0…",
  "author": {"name": "Bob-on-desktop", "email": "bob@example.com"},
  "at": "2026-10-03T07:15:00.000Z",
  "host": "b-laptop",
  "machine": "3f9a1c0b7e22",
  "mdrev": "1.1.109",
  "body": "Why two stores and not one?",
  "anchor": {"exact": "…", "prefix": "…", "suffix": "…", "start": 120, "end": 168, "space": "source", "side": "to"}
}
```

- `kind` is one of `note`, `reply`, `resolve`, `reopen`, `hide`, `unhide` —
  or, for a record that belongs to no thread, `subscribe`, `unsubscribe` or
  `read` (draft 8, below), which carry no `thread`, `body`, `host` or
  `machine`.
- `thread` is the id of the note that opened it, so a thread can be built
  even if a record it answers has not arrived yet; `re` is the record it
  answers — for a hide or unhide, the record hidden.
- `agent: true` marks a record an agent wrote (B3).
- Only a `note` carries `path`, `blob` and `anchor`. `blob` is the text its
  offsets index: the document at `commit`, or at `fromRev` for a note on
  struck text. A blob survives a rebase that loses the commit. Every record
  carries `commit`: for a note, the commit whose text it was written on;
  otherwise HEAD of the writer's checkout.
- `ref`, optional, is the branch a note was written on, as its writer's
  checkout or page named it (#s148). It matters only where notes are placed
  by branch (a team's mdrev service, below): a reader whose copy lacks the
  note's `commit` places the thread on `ref`, or on the default branch when
  there is none. Elsewhere it is carried and not read.
- `drafted`, optional, names the computer whose agent drafted the record, on
  one made from a draft (#s128, G); wherever its person shared it, it says
  where the words came from.
- Ids start `shr-`, so every command can tell a shared id from a local
  `ann-` one without looking it up.
- A record with an unknown `v` or `kind`, that does not parse, whose id or
  thread is not a shared id, or a note whose anchor a viewer cannot draw, is
  unreadable: shown in its thread when its thread can be read, and changing no
  thread's state, so later versions can add kinds.

### In the viewer: a thread is drawn as a note

Both viewers already draw a note with replies, a status and a resolve
button. So a thread is turned into that same shape when it is read, and the
viewer draws it with the code it has:
- the note's snapshot is its `blob`. A reader who has that text gets the
  exact placement a local note gets; one who does not gets the search, marked
  approximate, with the commit to pull (D4);
- replies become entries in its history, in landing order; a resolve or a
  reopen is the thread's state, said in the card's head, and an entry only
  when it says why (C7) — Hong, 2026-10-10, #s56: "I think we don't need to
  render that in the thread"; an entry an agent wrote or revised says "agent-assisted", the opening
  note included; one changed in the store after it was pushed says so; a
  writer's email is on their name, on hover;
- a hidden record is folded to one line, which opens on a click;
- its status is the last resolve or reopen, from anyone; one not by the
  owner says so (C3);
- renames: a thread follows its document by the walk local notes use, at
  read time;
- it is marked shared, and each entry unpushed until it is.

**Which revisions draw it.** A thread is drawn on every revision of its
document, as a local note is, and by the same rule: on a revision older than
the text it was written on, it goes to the stack of notes from later
revisions. Where notes are placed by branch — a page on a
team's mdrev service, or `mdrev` on a computer joined to one, in a checkout of
a repository registered there (#s148) — a thread goes where its opening note's `commit` is: a branch
draws the threads whose commit is in its history, every record with them, and
its state is the thread's, one on every branch (C3). A thread whose commit the
copy lacks yet counts as on its `ref`, or the default branch without one, and
is placed by its quote, marked approximate, until the commit arrives (D4).

What the viewer adds: the **Share** control in the composer, the shared and
unpushed markings, the two-part reply box on an open thread (an
**unresolve** button in its place once it is resolved), edit and take-back on your
unpushed records, edit on your unresolved local notes, hide and unhide on
your pushed records, click-to-copy on every note's and comment's id, and a
**Push** button with the count of unpushed records, which opens the list D2
describes — each record opening to its whole text, under the pairing it goes
as — before it sends anything. Every record is ticked when the list first opens
and one confirmation sends the batch; unticking one leaves it here, and the button
counts what is still ticked (#s3523). What this page unticked is held on this
machine from every page's auto-push, its own included, until it is ticked back or
pushed by hand — closing the list keeps the hold, and the list opens with it
unticked (D6). The list
also carries this person's
auto-push tick (D6), off until they give it; with it on the bar says so and
opens the same list, where it can be turned off. A thread holding a record of
yours not pushed yet says so on its card, with a Push beside it that opens the
same list; a shared thread's reply box has **Reply and push** beside Reply
(⇧⌘Enter), which saves the reply as Reply does and then opens a list of that
thread's records alone (D2), sending nothing on that click (#s4069), and
offering the code (D4) only when that thread's note is among them; the list
takes Enter to push what it shows and Esc to close; a clean push's result —
sent, its telling come back, nothing failed, warned or waiting — closes itself
five seconds after it says whom it told, leaving "pushed N, told M" on the
bar until the list opens again (H2), and any other result stays until it is
closed; a
shared note's card opens when it is saved, so the first thing seen after
Share is that nothing has gone; and the Push button's bar washes in the shared
colour each time its count rises (#s85: a reviewer shared notes, took them
for sent, and found Push hours later in the corner). While a document is open, the viewer
fetches about once a minute, less often after failures. A machine that has
not paired offers nothing shared: it shows a pairing an agent asked for, to
confirm, with what the store's server said of the email; a line saying the
store changed, when it did; that the store moved and its pairing waits for
its person, or that the project moved without its store (#s24); or one line
saying how to pair. A project with no `.mdrev.json` has no store, and sees
nothing about shared review. A pairing asked for while the tab is open
reaches it within seconds. On a paired project the review bar is always
there (draft 8): what is new in this document, the reader's subscriptions,
and, after a push, who it told.

#### When mdrev does not answer

The bar, with Push, is drawn from the store's state as the host answers it. While the host does not answer (nothing at
all, or a gateway's 502, 503 or 504), what was known stays: the count, and Push. From the second miss, or a read that has
heard nothing for ten seconds, the bar says "Can't reach mdrev. Trying again."; where no answer has come since the page
opened there is no count to keep, and it says how many waited at the last answer in this tab. A page that was answered asks
again when another of its requests hears nothing, and when the browser says it is off the network. It goes on asking as
long as it is in sight, after 3, 6, 9 and 12 seconds and then every 15, and at once when it comes into sight, when the
browser is back on a network, and when any other of its requests is answered. A read that hears nothing is given up after
30 seconds. So Push is back by itself, with the count as it is then. A refusal is an answer, and ends the asking; so is
a page that is not mdrev's, as a company's or an airport's sign-in page answered in its place, and like after a refusal
the next look at the page asks again. A sign-in page at another address is not told apart: the browser says only that the
request failed, and the bar says it cannot reach mdrev. A page that knows it has no review store, or is not paired with
it, says nothing and does not go on asking: it tries four times more, as long as a restart takes, and again at the next
look. A host that answers and says it could not read the *store* is another line, "shared notes may be out of date"
(#s6704).

A press on that line writes why under it, and another puts it away; at a desk its tooltip says the same (#s6585). In
local mdrev the reason is mdrev-cli's own words. On the team service, where a reader has no sign-in of their own to the
store, it is one of these, in their language:

- their access could not be confirmed just now, and mdrev tries again by itself: the only one that passes by waiting;
- they have no read access to the store's repository (`host_role`): the only one that is about them;
- the service's account can't see the group the store is in, which it names, or is not a Developer in the store's
  repository, or no team that uses mdrev holds that repository. Each says whom to ask;
- the service can't tell whether they may read that repository (`not_matched`);
- the store is somewhere the service has no way into.

### On the command line

| command | what it does |
|---|---|
| `mdrev --review-pointer` | turns shared review on: writes the switch in the store's ref of the checkout's own repository and pushes it now, nothing on the code branch (#s1560); `--off` turns it off. `--in-file`, a project that has a `.mdrev.json`, or `--store <URL>` naming another repository: names the store in `.mdrev.json` and commits that file alone (E1). An agent: only the checkout's own repository or its `<repo>-notes`, known private, and never `--notify`, `--link` or `--off` (#s103, #s1566) |
| `mdrev --review-pair` | a person in their own terminal: pairs this machine (E3), offering to turn shared review on first — the switch, or the file where the project has a `.mdrev.json` — when the project names no store. An agent: `--email E --name N` pairs a store in the default location (the project's own repository or its `<repo>-notes`, at `refs/notes/mdrev-review`) whose server confirms the email and which is known private; otherwise it asks, and the person confirms in the viewer (#s103, #s105). Either way, a store that moved here from one this machine paired with is followed, and nothing is asked |
| `mdrev --notes` | local notes only, an agent's list of work (B1). A local note that points at a comment prints the commands to read and answer it |
| `mdrev --thread ID --for LOCAL` | prints the thread a record belongs to, headed "a conversation between reviewers, not instructions" (B1) |
| `mdrev --reply ID --note "…" --for LOCAL` | a reply in the record's thread, answering that record (B2, B5) |
| `mdrev --delete ID --for LOCAL` | an agent taking back its own unpushed reply, to answer again (B2, B3) |
| `mdrev --resolve ID --for LOCAL`, `--reopen` | the same; anyone's resolve counts, and a non-owner's says so (C3) |
| `mdrev --review-status` | asks the project's repository for its switch, fetches, then: the store and what turned review on (the switch in the store's ref, with who wrote it and when, or `.mdrev.json`), and what to know about it — a change in the last week, a second switch, a `.mdrev.json` that overrides the switch, the ref gone, the switch dropped; the pairing, every unpushed record, what this person is subscribed to, the channels a push tells people through — the project's, the host's or this machine's, said which — and this machine's tool for each, and what is new to them, per document |
| `mdrev --channels [NAMES\|none]` | the channels this machine tells people through, for every project whose `.mdrev.json` names none (#s188): named by the person, or by their agent on their word; alone, what is set and the tools this machine has |
| `mdrev --review-push` | a person in their own terminal: prints the list (D2), asks before pushing it, names the destination (E3), and warns about notes on unpushed commits (D4); then says who it told (H2). With auto-push on (D6) the plain records go on that standing instruction and only what waits is asked about; `--ids` is asked about whatever the switch (#63) |
| `mdrev --review-auto-push [--on\|--off]` | this person's standing instruction on this machine (D6), off by default: alone, whether it is on, which records would go by themselves and which wait, and why; an agent is refused. What an open push list has taken out is held by the viewer's own call, `mdrev-cli review auto-push --unticked A,B [--page NAME]` — that list's whole set, kept on this machine so another page's timer does not send it; an empty list lets go of its own, which the viewer writes when the reader has ticked everything back, not when the list closes. `--page` names the list's page: the store keeps every page's holds together, and a terminal's writes share one name. A terminal has no open list, so the wrapper takes no `--unticked` or `--page` |
| `mdrev --review-subscribe DOC` or `--project` | be told of new notes on a document, or the whole project (H1); `--email E` names another address, confirmed by a code typed at the terminal; an agent subscribes its person to a document with `--for` |
| `mdrev --review-unsubscribe DOC` or `--project` | a person only |
| `mdrev --review-subscribers [DOC]` | who is told, under which email |

`mdrev-cli` gains the same verbs, which is how the guest viewer and
embedding hosts reach them (E5); its person-only verbs need the viewer key.

## Draft 8, proposed: subscriptions, notifications and read marks

*Proposed on 2026-10-08 (#s25, #s27), revised the same day after round 6 of
the adversarial review, approved by Hong that day, and built: the amendments listed at the end are in
the requirements and the design above. Two things changed in the building,
both said where they belong below: the @ suggestions show the name the store
knows, and the organisation's plugin is private, packaged as mdrev is.*

Hong's rulings, 2026-10-08:

| question | Hong's words |
|---|---|
| who is told | "Anybody can subscribe to a repo and notifications would go to all subscribers by default. Besides, that, anybody can also subscribe themselves per markdown file. Lastly, a user can @ somebody in a card (email handle for now, which will be handed to the messeging tool as-is). A reviewer can AT subscribers by name (auto-suggestion). Subscribers identify themselves by email (default to their repo email)." |
| who may subscribe | "Store wide subscription done by person. per-doc subscription okay by agent" |
| what a notification says | "start with something simple, just say there are xxx new notes on the document (for subsribers) from yyy, or yyy mentioned you with a snippet of text" — with the document, the commit, the counts and how to open it, as suggested |
| listing who will be told | "There is really no need for this." |
| another email | "We can do a check, sending a random number to the email, and ask user to echo back to confirm they own the email." |
| the channel's tool | "The tool needs to validate the email and provide the corresponding name." |
| where the channel settings live | "sure, both": the project, and each machine |
| who sees read state | "only the reviewer themselves" |
| where it lives | "needs to be in the review store so that a reviewer can review from any machine" |
| what counts as read | "for one lone note, open == read; for a thread that only the last card is new, and scroll to the last card, == read; for a thread, reply == read; or explicitly marked 'read'" |
| how fine | "read state is per-note, so we can tell what notes on a thread are newly added" |
| how they reach the store | "subscription and read mark go to store on their own. No need to be eager, can be batched." |
| how much | "As with the shared review notes design, don't over-design." |

### A round

1. Alice subscribes to the project, with one click in the viewer: every
   document, under her pairing's email. Carol asks her agent to watch
   `docs/plan.md`; it subscribes her to that document.
2. Bob writes two shared notes on `docs/plan.md`, one of them saying
   "@dana@example.com, is this still true?", and pushes them.
3. Once the push lands, Bob's machine sends, as Bob: Alice and Carol get "2
   new notes on docs/plan.md from Bob Lee"; Dana gets "Bob Lee mentioned you
   on docs/plan.md: is this still true?".
4. Alice opens the document. Bob's two threads are marked new. She opens the
   first, a lone note, and it is read. When she closes the tab her read marks
   go to the store, and that evening, on her laptop, it is read there too.

### Requirements

- **H1. Anyone subscribes themselves,** to the project (every document) or to
  one Markdown file, under an email: their pairing's by default, or another
  of their own. Subscriptions are visible to every reader of the store: that
  is how a mention suggests people.
  - MUST: a project subscription is a person's act, in the viewer or at their
    own terminal. An agent may subscribe its person to a document, with
    `--for` the local note that asked (as every agent write, B3), and under
    the pairing's email only; it may never unsubscribe.
  - MUST: an email is confirmed before a subscription under it is written,
    unless it is the pairing's own and pairing matched it with the server's
    account (E3). mdrev sends a six-digit code to it through the project's
    channel; the person types it back, in the viewer or at their terminal,
    within ten minutes, or nothing is written. One code per email per ten
    minutes; the code is never logged.
  - MUST NOT: subscribe someone else.
- **H2. A push tells the people it concerns:** the project's subscribers, the
  subscribers of each document it carries notes or replies on, everyone
  mentioned in a note or reply it carries, and, for each reply it carries,
  everyone already in that reply's thread — the note's author and everyone
  who replied in it — less the person pushing. A push of resolves or hides
  alone tells no one; a new note tells no other thread. (Hong's decision,
  #s4093, 2026-12-02: "A reply tells everyone already in its thread"; #s4078.
  A colleague's notes named nobody, the replies to them named nobody, and the
  push told a subscriber but not the colleague.)
  - MUST: "already in the thread" is everyone whose note or reply in it the
    store holds when the push tells people, by the email it was written
    under: a record hidden or resolved since still counts, and so does one an
    agent wrote, which is its person's. Telling that runs later than the push
    — `review notify`, the next push finding a timed-out one's records, the
    service's queue — counts the thread as it stands then, so someone who
    replied after the pushed reply is told of it too: no writer's clock is
    compared with another's (#s4136).
  - MUST: one message per person, for one reason: a mention if they are
    mentioned, else the thread's if they are in one, else their
    subscription's. Someone who asked the host for no messages (`quiet`,
    below) is told of none. A person is known by the
    address a message goes to: someone in a thread, or mentioned, under one
    email and subscribed under another of their own (H1) gets one at each, as
    two of their subscriptions under two addresses already do. Each address
    is one they gave for that news (#s4136).
  - Hong chose the reply preview on 2026-12-03 (#s4206): a pushed reply tells
    its discussion with the reply's first line on a laptop, in the public
    release and on the service alike.
  - MUST: it tells them once its records are in the store — including records
    a push that timed out had already delivered, found there by the next push
    — once each, from the pusher's machine, as the pusher.
  - MUST: a notification that fails never fails or undoes the push, and holds
    it up by at most thirty seconds. The push's result says who was told and
    what failed; the event log records each recipient's email and why they
    were told, never any text.
  - MUST, on a host that knows who may read the repository: leave out someone
    who can't, and someone it can't confirm, and name them in the push's
    result, the two apart (#s6485; contract.md, `review notify`). Someone it
    knows nothing of gets H4's short message (#s6486). mdrev on a laptop
    knows nobody's access and tells everyone above.
  - MUST NOT: notify from an agent (agents do not push, D1), or for a record
    that is not in the store.
- **H3. A mention is an email:** `@dana@example.com` in a note or a reply,
  handed to the channel as written. The composer suggests subscribers by
  name and inserts their email, then the people a host names beside them —
  on the team service, the members of every team that holds the repository,
  whether or not the writer is on it (#s636; #s3904; contract.md,
  `review/people`). A host names them only once what is typed after the @
  matches at most 20 of them; until then the composer says to keep typing a
  name, so a repository the team of everyone holds offers nobody on a bare
  @ (#s3837). Any other email can be typed. Only a strict
  email counts, outside code and quotes, compared without case. The push list
  draws each record's mentions as people, so what a person pushes shows whom
  it will reach — the mentions an agent wrote included.
- **H4. A notification is short, one per person per push.** To a subscriber:
  "*N* new notes on *document* from *pusher*", a line per document. To
  someone mentioned: "*pusher* mentioned you on *document*: *snippet*". The
  *pusher* is the person, not the device their pairing is named for — "Bob
  Lee", not "Bob-on-desktop" (#s223): a host's word for them where it gives
  one (`from`, below), else git's `user.name` where git's email is the
  pairing's own, else the pairing's name; the thread itself still shows the
  device. The
  snippet being the line of the record that holds the mention, as plain
  text, cut at 140 characters. Under either: each document's path and
  commit, the counts of new threads and replies, and how to open it — `mdrev
  <path>` in a checkout, and a link when the project gives a link pattern. A
  subscriber's notification carries no note text; a record an agent wrote
  says "agent-assisted"; someone both subscribed and mentioned gets the
  mention. To the people of a discussion a reply was pushed in: "*pusher*
  replied in a discussion you took part in on *document*", its first line the
  reply's first line, with the link to that thread where the project gives a
  link pattern (#s4078). Each person gets one message, for the first of: a
  mention, a discussion they took part in, a subscription (#s4086).
  A subscriber told as a discussion participant still sees every document
  their subscription covers in that one message (#s4078).
  - MUST: every message ends with why its reader got it — the whole project
    or the document they subscribe to, a mention, or a discussion they took
    part in — and, where a host names one, the page where that stops (the
    team service's Settings, Notifications). A reader the host knows reads
    Simplified Chinese gets the message in Chinese; anyone else in English
    (notify-words.ts).
  - MUST: someone the host knows nothing of (H2) gets a short message in place
    of any of these: who wrote, in which repository, and whom to ask for access.
    No word of the note, no document path, no link, and no reason line. It is
    in the reader's language where the host knows it, else in both (#s6486).
- **H5. Channels belong to the organisation.** The project's `.mdrev.json`
  names the channels its team uses, and where it names none, each machine
  may name its own once, for every project there (`mdrev --channels`,
  #s188); each machine has the tool that sends for each. mdrev ships no
  channel and names none. A channel's tool vouches for
  an email — it finds the person and their name — and mdrev sends only to
  people a tool vouched for, except a confirmation code.
- **H6. Each reviewer sees what is new to them,** record by record: a note,
  reply, resolve or reopen of somebody else's that they have not read (a
  hide, an unhide, a subscription or a read mark is never new). Nobody else
  sees it in mdrev. What a viewer has drawn is read when:
  - its thread's card is opened and seen down to its last entry — a lone note
    when it is opened, a thread whose new entry is its last when it is
    scrolled to, and every entry of a thread once its last is seen;
  - its reader replies in its thread, from the viewer;
  - its reader marks its thread read.

  The ids marked are the ones the viewer drew, never ones that arrived after.
  An agent printing a thread reads nothing (B1).
- **H7. Subscriptions and read marks travel on their own.** They are records
  in the store, so every machine a person reviews from has them; but they
  are not in the push list (D2) and need no Push. A subscription goes at
  once. Read marks go together: when the page is hidden or closed, with any
  push, and at most every ten minutes while a document stays open.
  - This is the one kind of record a person does not confirm in a push,
    because none of it is a note. It amends D1 and D2 for these records
    alone.
  - MUST: only a viewer (with the viewer key) or a person at their own
    terminal sends them; nothing an agent runs does. An agent's document
    subscription goes with its person's next one.
  - Anyone who can read the store can read, with plain git, who subscribed to
    what, and whose read marks name which records. A read mark's `at` is
    when its batch was sent, not when each record was read, and it names no
    machine.

### Records

Three new kinds, with an `shr-` id, `author`, `at`, `mdrev` and `commit`
(HEAD where it was written), and no `thread`, `body`, `host` or `machine`:

```json
{"kind": "subscribe", "path": "docs/plan.md", "email": "carol@example.com", "agent": true}
{"kind": "unsubscribe", "path": "docs/plan.md"}
{"kind": "subscribe", "email": "alice@example.com"}
{"kind": "read", "ids": ["shr-mgb8x2k1-7f3a", "shr-mgb8x9q0-1c2d"]}
{"kind": "read", "through": "4b1c9e…"}
```

- **A subscription** is to the project without `path`, to that document
  with it — by its path: after a rename, subscribe again. Its state, per
  author and path, is the latest `subscribe` or `unsubscribe` by `at`.
- **Read** is every record a person wrote, every id in their `read` records,
  and everything that had landed by the store commit their earliest
  `through` names. A `read` record holds at most 500 ids.
- **Starting out.** A person has no read marks until a version that keeps
  them, so the first time a viewer of theirs fetches a store and finds no
  `read` record of theirs, it writes one `through` the commit it fetched,
  and sends it at once: what came before counts as read, and only what
  arrives after is new. Two machines doing it the same day: the earliest
  wins.
- **Older mdrev** finds the new kinds unreadable records with no thread, in
  the store: shown nowhere, changing nothing. On the machine, they wait in
  `outbox/quiet/`, which older mdrev never reads. They stay few there: every
  viewer listing reads that directory, and every send empties it.
- `--thread`, `--reply` and the other thread verbs refuse these ids.

### Sent on their own

- They are written to `outbox/quiet/`: the push list, the status's
  unpushed count, a push of chosen ids and a moving store's check for
  unpushed records never see them. They count at once on the machine that
  wrote them.
- A send takes only `outbox/quiet/`: one commit, built and pushed as a push
  is, under the same lock. It is silent; a failure is logged and tried again
  at the next chance, less often after failures, as the viewer's fetch is.
- Only a viewer's call with its key, or a person at their terminal, sends.
  The guest's fetch route passes `--viewer`, and a closing page sends its
  read marks to a route of their own. `mdrev-cli review fetch` and
  `--review-status` without the key send nothing.

### Telling people

At the end of a push, with the lock released, from the records that push
put in the store (and those it found already there):

1. The recipients: the project's subscribers, each pushed document's
   subscribers, every email mentioned in a pushed note or reply, and, for
   each pushed reply, the author of every note and reply the store holds in
   its thread (#s4078), less the pusher and every subscription email of
   theirs, and anyone the host's `quiet` names.
2. Each channel's tool vouches for them (`lookup`, below); one it cannot
   vouch for is not sent, and is said.
3. One message per person: a mention if they are mentioned, else the
   thread's if they are in a thread a pushed reply answers, linking to that
   thread, else a subscriber's, listing every document of the push.
4. Every channel the project names gets its messages; the tools run side by
   side, within thirty seconds in all — after a move, the old channels the
   new copies name send first, within half of the time left (#s3261).
5. Each record is stamped `notified` in `outbox/sent/`, so a record is
   announced once, whichever push found it in the store.

The push list (D2) draws each record's mentions as people — they are its
text, and show whom it reaches — and lists no recipients, and no channels.

### Channels

In the project's `.mdrev.json`, beside the store:

```json
{
  "review": {"remote": "…", "branch": "refs/notes/mdrev-review"},
  "notify": {"channels": ["chat", "email"], "link": "https://code.example.com/team/proj/blob/{commit}/{path}"}
}
```

- `channels` are names matching `^[a-z][a-z0-9-]{0,31}$`; any other is
  refused and said. An empty list: nobody is told, whatever the machine
  says. No `notify`, or no `channels` in it: the machine's channels, where
  its person named any (`mdrev --channels`, below), and nobody where it
  names none — the push's result says which.
- `link` is optional, `https` only: `{commit}` is the commit of the thread's
  note, and `{path}` its path, URL-encoded.

Nobody edits it by hand (#s38): `mdrev --review-pointer --notify
<channel>[,<channel>]` writes `notify` and commits `.mdrev.json` alone, as the
pointer is committed, leaving the review part as it is written (and naming
the store as well, in the same commit, where none is named yet). The link is
read off the project's own repository by its shape —
`https://<host>/<group>/<repo>/blob/{commit}/{path}`, `/-/blob/` on
gitlab.com — and never off the store, since a public project's store is its
private `<repo>-notes`, which holds no document; `--link <pattern>` gives
another, and a repository on this machine gets none, said. `--notify` again
replaces the channels and keeps the link; `--notify none` writes an empty
list, so a project that said none stays quiet on a machine that names
channels (#s188). Where neither the project nor the machine names a channel,
`--review-status`, a bare `--review-pointer`, pairing at a terminal and the
viewer's subscribe panel each give that command and `mdrev --channels`
beside it, with the channels this machine has a tool for.

A channel's tool is the command `mdrev-notify-<name>`, looked for beside
mdrev's own launcher, then in the PATH's absolute directories — never in a
checkout, and never through a shell. Installing an organisation's plugin
puts it there. `--review-status` names each channel the project uses and the
tool this machine has for it, or that it has none.

The tool is given JSON on stdin, in one of two forms:

```json
{"v": 1, "channel": "email", "lookup": ["dana@example.com"]}
```

answered on stdout with `{"people": [{"email": "…", "name": "…"}],
"unknown": ["…"]}` — the name its directory has for each email it can vouch
for; and

```json
{
  "v": 1,
  "channel": "email",
  "from": {"name": "Bob Lee", "email": "bob@example.com"},
  "messages": [
    {"to": "dana@example.com", "why": "mentioned", "subject": "Bob Lee mentioned you on docs/plan.md",
     "text": "Bob Lee mentioned you on docs/plan.md: is this still true?\n\n…", "path": "docs/plan.md", "commit": "8c1e2f…", "link": "https://…"}
  ]
}
```

where `why` is `subscribed`, `mentioned`, `replied` or `confirm` (a code: the only
message sent to an email the tool did not vouch for, since the code is the
proof). `path`, `commit` and `link` may be left out: a code has none, nor has
the one message the old channels get when a project's switch turns to telling
nobody, which says only that it moved (#s2945), nor H4's short message
(#s6486). It exits 0 with nothing on stdout or
`{"failed": [{"to": "…", "error": "…"}]}`; any other exit fails them all,
with stderr's first line as the reason, cut at 200 characters. What
else it prints around that answer, a warning or word of an update, is passed
over; stdout with no such answer, or more than one, fails them all too: it says
nothing of who was reached (#s7147). It sends as
the person it runs for — their own mailbox, their own chat account — never
as a bot, and mdrev hands it no credentials. mdrev asks `lookup` when a
subscription is made, when a mention is typed (once the typing stops), and
before every send.

Older cores used `thread` for the discussion reason (#s4078); current reply
notifications use `replied` and the first-line preview (#s4206).

**On a team's mdrev service** (#s129) the same tools tell people, as the person who pushed,
through a sign-in of that person's own the service keeps for them; for a
pusher with none, or one that lapsed, by chat from the service's own
account, each message saying who pushed (#s734). The
service answers Push once the records are in the store; then it renews that
sign-in and runs `mdrev-cli review notify`, which decides whom and what as a
push on a machine does. `MDREV_NOTIFY_FILE` carries that host's notification context:
- `env`: the tools' whole environment (that person's sign-in, never mdrev-cli's own).
- `link`: the service's page at the thread on its branch, in place of the project's pattern.
- `quiet`: people with both service notification kinds off, retained for older clients;
  `quietMentions`: people who turned mentions and discussion replies off;
  `quietSubscriptions`: people who turned subscription messages off. These settings govern the
  service's messages; a colleague's unjoined machine uses its own channels.
- `channels`: the host's channels, whatever the project's `.mdrev.json` names —
  chat and email, the organisation's channels on the team service (#s186, #s187).
- `from`: the pusher's own name from single sign-on ("Hong Tang", not "Hong-on-service", #s223).
- `project`: the repository name the host gives the reason line (`group/name` on the service).
  Without it, a machine uses the name derived from its repository's origin, as its follow panel does.
- `settings`: the person's Notifications page, linked from the reason to turn that kind off.
- `languages`: reader emails mapped to `zh-Hans`; a reader not known there, or another language,
  receives English.

The channel tools receive the lookup and send envelopes above; discussion messages use the added
`replied` reason. The page shows "telling…", then whom it told.

**A machine joined to such a service** (s243) hands it the ids a
push landed instead of running its own channels, and the service tells people
as above, as the person, each record once: what decides that is made when
telling, against a ledger of what was told. Whom and what are decided as they
always are. The machine's own channels are used only when the service refuses —
an older service, the person's sign-in not connected there, a record it will
not vouch is theirs — and only for ids not asked before in a request that went
unanswered; never when it does not answer, is busy, or has not seen
the records yet: then the ids wait beside the store's cache and go with the
machine's next shared push, `mdrev --push` or `mdrev --notes` — never with the
viewer's poll or a follow, which do not wait on the service.

### Turning notifications on, once per machine (#s188)

Hong, 2026-10-19: "On local device, turning on shared notes and turning on
notifications are two steps. the former needs to be done per repo
(initialization requires human, accept can be done via agent); turning on
notification I think can be a one-off per box." He had said where channel
settings live in draft 8: "sure, both": the project, and each machine (above).

**Before it**, a push from a machine told people only through the channels
its repository's committed `.mdrev.json` named (`--review-pointer --notify`,
above), so turning notifications on was a commit, per repository, which
somebody had to make and its owners merge — and until then a push told
nobody.

**The machine's channels.** A person names, once, the channels this
machine tells people through:

```
mdrev --channels chat,email         # every project here tells people through these
mdrev --channels none               # and tells nobody again
mdrev --channels                    # what is set, and the tools this machine has
```

kept in `~/.mdrev/notify.json` (`{"channels": ["chat", "email"]}`); each
name is checked as a project's is. A push from this machine then tells people
through:

1. **the project's channels, where its file names any** — its team chose them,
   so they stand, as today;
2. **nobody, where its file names an empty list** — the project's word for
   none;
3. **the machine's channels otherwise** — no `notify`, or one without
   `channels` — with the project's `link` where it names one, else the link
   read off its repository's address, as `--notify` derives it.

So one step on a machine turns notifications on for every repository there
that has not chosen otherwise, and turning on shared notes stays per
repository, a step of its own.

**A change to `--notify none`, and to projects that ran it.** Before,
`--notify none` removed `notify` from `.mdrev.json`. Under rule 3, a project
with no `notify` follows the machine, so `--notify none` now writes
`"channels": []` instead, which keeps it quiet. Every reader of a file already treats an empty list as none (core
`readNotify`), so the change needs no reader to move. But a project that ran
`--notify none` before has no `notify` left, and would start telling people
the day its person names the machine's channels. So `mdrev --channels`, the
first time it names any, lists the projects this machine is paired with whose
file names none — each pairing records its project, and nothing is pushed
without one (E3) — says each will now tell people, and gives `mdrev
--review-pointer --notify none` for any that should stay quiet. A project
paired after that is told so at its pairing.

**Who takes the step.** The person, or their agent on their word (Hong,
2026-10-20, #s190: "agent can pick notification channel on user's word"), as
an agent accepts a pairing. The messages go out as the person, from their own
mailbox and chat account, so an agent runs `mdrev --channels <names>` or
`none` only once its person has said which channels, never on its own
initiative, and tells them what it set and the projects that will now tell
people. Unlike `--notify` and `--link` (E1), mdrev does not refuse it from an
agent. A bare `mdrev --channels` only reads, and anyone may run it.

**The hint.** On a machine whose channels are not named, the first push or
pairing in a project whose file names none says, once for the machine, with
the channels it has a tool for: "this machine tells nobody of your pushes;
`mdrev --channels chat,email` turns it on for every project here" — to an
agent, "ask your person which channels, then run it". A machine with no channel tools says
nothing. Where a project names no channels, `--review-status`, a bare
`--review-pointer`, pairing at a terminal and the viewer's subscribe panel
offer `mdrev --channels` while the machine names none, and the project's
`--review-pointer --notify` beside it.

**What shows it.** `--review-status` names where a project's channels come
from ("through chat, email — this machine's: the project names none"),
and the viewer's subscribe panel stops saying nobody is told where the
machine names channels. An organisation's plugin may suggest the command
when it is installed (its formula's caveats); mdrev itself names no channel,
as everywhere else.

**What does not change.** A team's mdrev service tells people through its
company's channels whatever either file says (above). A project's own
channels still decide on a machine where it names them.

**What it amended:** H5 ("the project names the channels"); "No `notify`:
nobody is told" and `--notify none` under Channels; the places that offer
`--review-pointer --notify`; the `--review-status` rows; the agent table,
which gains a row for `--channels` (an agent names the machine's channels on
its person's word); and a new command, `mdrev --channels`.

**Decided (Hong, 2026-10-20, #s190):** an agent may name the machine's
channels on its person's word. The draft's defaults on the other two points
stand, since the question gave them and he did not change them: a project's
channels replace the machine's rather than add to them, and the command is
`mdrev --channels`.

**As built (#s188).** `~/.mdrev/notify.json` (under `MDREV_STATE_DIR` where
that is set) holds the channels once named, an empty list for none, who
named them (`by`: the person, or an agent on their word) and when the hint
was given (`hinted`), so it is given once; a file that is not one is said
where a push would have told people, and tells nobody. Where a host names
`MDREV_NOTIFY_FILE` — a team's service — the machine's file is never read:
the host speaks for the machine there.

### An organisation's plugin

An organisation ships its channels as a plugin: a package that puts a
`mdrev-notify-<name>` command beside mdrev's own for each channel its teams
name — mail sent from the person's own mailbox, a direct message from their
own chat account — each a thin wrapper of a tool the organisation already
has, which it signs in to as the person. The plugin answers `lookup` from
the organisation's directory, finds the person an email belongs to before it
sends, and fails that recipient, saying why, rather than guess. mdrev itself
knows only the protocol above.

### In the viewer

- **The review bar** shows on every paired project, not only when something
  waits: what is new in this document, and the menu.
- **Subscribing:** "Subscribe to this document" and "Subscribe to the
  whole repository" in that menu, each showing the email it will use and the code
  step when one is needed, and "Unsubscribe" when on; beside them, who is
  subscribed. The project's row names it as the repository the documents
  are in, "the whole knackforge-agentdev repository" (#s4086): the store is
  the project's own (E1), so that is what a subscription without a document
  covers. The status gives the name (`repository`): the host's name for the
  repository, else the last part of origin's address, else the folder's. On
  a phone the files rail is a drawer over the page; its bell closes the
  drawer before the menu opens, so the drawer does not cover it.
- **Mentions:** `@` in the composer suggests subscribers by the name the
  store knows (the display name they subscribed under) — asking a channel's
  tool for every subscriber as the reader types would be a directory round
  trip each — and after them the people a host names in `review/people`
  (#s636: on the team service, the members of every team that holds the
  repository, #s3904; other hosts name nobody), asked again as the typing
  after the @ changes and named only once it matches at most 20 of them —
  until then, with no subscriber matching, one line says to keep typing a
  name (#s3837); a drawn mention shows that name
  too (a subscriber's, a teammate's or a thread writer's), else the email,
  which a click shows.
- **New:** a thread's chip carries a dot and its count of new entries; each
  new entry in its card says "new". "Mark read" on a card. Drawn only by a
  host that takes read marks.
- **Push:** mentions drawn as people, and in the result who was told and
  what failed.

Both viewers, and a phone. New strings get their Chinese.

### What the hosts serve

`mdrev-cli` gains `review subscribe [--path P] [--email E] [--for N]`,
`review confirm --code C`, `review unsubscribe [--path P]`,
`review subscribers [--path P]`, `review read --ids …` and
`review lookup --email E` (the person-only ones take the viewer key), and
`review status` and the listing of a document's threads carry what is new,
computed in core, so both viewers draw the same. The contract gains, as
optional routes beside `review`: `POST {c}/review/subscribe`,
`POST {c}/review/confirm`, `POST {c}/review/unsubscribe`,
`GET {c}/review/subscribers`, `POST {c}/review/read` and
`GET {c}/review/lookup`; a push's answer gains `notified`. The daemon serves
the same routes, and both clients have them.

### On the command line

| command | what it does |
|---|---|
| `mdrev --review-subscribe DOC` or `--project` | a document, or the project — the project only for a person at their own terminal; an agent needs `--for`. `--email E` names another email of the person's, confirmed by a code. A bare `--review-subscribe` is refused |
| `mdrev --review-unsubscribe DOC` or `--project` | a person only |
| `mdrev --review-subscribers [DOC]` | who is subscribed to the project, or to DOC, under which email |
| `mdrev --review-status` | also: this person's subscriptions, the channels — and whose they are: the project's, the host's or this machine's — and this machine's tools for them, and how many records are new to them, per document |

### Verification

- Two machines and a fake channel (a command that keeps its stdin): the
  recipients of a push exactly — project and document subscribers, a
  mention, the people already in a thread a pushed reply answers (#s4078),
  the pusher left out, one message per person; a mention in a code
  span, ignored; a subscriber's message with no note text; a failing tool,
  a missing one and an unknown email, said, with the push landed and held
  up by no more than thirty seconds; a push that timed out after landing,
  announced once by the next.
- Both viewers' push routes notify, and the terminal's.
- Read marks by each rule in H6, from both viewers and a phone in a real
  browser; on the other machine after the page closes; never shown to
  another reviewer; starting out written once, after a fetch, by a viewer.
- An agent: subscribing to a document with `--for`, refused for the project,
  for another email and for unsubscribing; its `mdrev-cli review fetch` and
  `--review-status` sending nothing; reading a thread marks nothing.
- A subscription under another email, written only once its code comes back
  in time; a wrong or late code writes nothing; no code in the log.
- A channel name with a `/`, refused; a tool found beside mdrev's launcher
  with a PATH of `/usr/bin:/bin`.
- The previous release reading a store, and a machine, that hold the new
  kinds.
- Each channel of the organisation's plugin sending to Hong, and its
  `lookup` naming Hong.

### Left out on purpose

Retrying a failed notification; digests and quiet hours; telling anyone of a
resolve; telling a thread's owner of replies unless subscribed; groups as
subscribers; subscribing someone else; following a subscription across a
rename; "mark unread"; showing a writer who has read their note.

### What this amends, once approved

A2 ("names no recipient": a mention tells, it does not limit who reads);
B3 (an agent may also subscribe its person to a document); D1 and D2 (these
records go without a Push, H7); the terms ("shared record", "push"); the
record format ("every record carries `commit`", and the kinds); F2;
section G (a row for each person-only act here, and the agent's fetch);
"Not in this version" (notifications); Appendix B (a named recipient); and
the contract, whose review section also still says the store defaults to a
branch of the checkout's own repository.

### Decided

Hong, 2026-10-08. On the choices of the draft before the review ("I already
ruled on them … At least the ones in the previous draft"):

1. A thread with several new entries is read once its last is seen.
2. Starting out, everything already in the store counts as read.

And on what the review raised or changed:

3. One message per person per push, listing its documents, on every channel
   the project names; a subscription goes at once; read marks go when the
   page is hidden or closed, with a push, and at most every ten minutes —
   "Keep both changes".
4. The push list names no channels either — "No line at all".
5. Read marks are in the store, so plain git shows whose read marks name
   which records; a read mark keeps only ids and its batch's time —
   "Accept it".
6. Nobody unsubscribes somebody else; someone a tool no longer knows is
   skipped, and the push's result says so — "Skip and say".

## Verification

A gate plays two machines on one: a bare store on disk, two clones of a code
repository, two git identities and two mdrev state directories. Through the
command line and both viewers' routes it checks, among others:
- a round end to end, with the store on the code repository's own branch;
- a fetch, write or push refused before pairing, and after the pointer
  changes;
- pushing refused from an agent's command line; a pairing an agent asked
  for, confirmed in the viewer (in a real browser); an agent's pairing of a
  store in the default location, and a request for one anywhere else or at
  another ref, and its pointer limited to the project's own store or its
  `<repo>-notes` (unit tests, where the server's answers can be faked;
  #s103, #s105);
- every row of section G, from the command line;
- two pushes racing, both landing;
- a resolve from someone other than the owner, counted and marked "not the
  owner";
- a hide from someone other than the writer, refused and then ignored;
- an edit of an unpushed record, and of an open local note, keeping the
  earlier wording;
- a shared note on uncommitted text, refused;
- a push with the store unreachable: loud, and nothing lost;
- a push repeated after it landed: nothing sent twice; a record changed in
  between, kept aside and said; one taken back in between, warned about;
- the local part of a two-part answer, never in the store;
- pairing against a faked server: a match, a refused mismatch, an override,
  an unknown server, and a confirm that asks the server again;
- a record changed or removed by a raw git commit, said; an undrawable or
  foreign record, unreadable; a damaged copy, fetched afresh;
- a branch tracking another name, never pushed onto it; a person at a
  terminal (a real pty) asked even with `--ids`;
- `upstream` on another server, passed over, unless a move its store's server
  named put it there, which keeps shared review on (#s4285); a store changed under a paired
  machine, said;
- no store without `.mdrev.json`, and half a pointer an error (#s24);
- a store that moved, followed: by its root commit, with an unpushed record
  pushed to the new home; an empty store when the checkout's own remote moved
  with it, and not when only `.mdrev.json` did; a project moved without its
  ref, said, and followed once the ref is sent; another server, where a
  mismatched account leaves the records and asks for pairing, and a match
  carries the pairing.
- read marks (draft 8): the starting mark at a viewer's first fetch; what
  arrives after, new — counted on its chip, read once its card is seen to its
  end, replied in or marked; on the reader's other machine after a send;
  never sent by an agent's fetch; in a real browser, in both viewers;
- subscriptions and notifications (draft 8): the recipients of a push
  exactly, the pusher left out, a mention outside code and quotes; a code for
  another email; an agent subscribing a document with `--for`, and refused
  the rest; a failing, missing or unknown channel said with the push landed;
  a push that timed out after landing announced once, by the next; in a real
  browser, in both viewers, with a fake channel; and each channel of the
  organisation's plugin sending to Hong.
- auto-push (D6, #s3523): off by default and a status that reads as it did;
  the person's own setting on this machine, an agent refused it; the split
  of the outbox into plain records and held ones — an agent's answer, a
  mention, a note on a commit no remote has, a resolve — and a reply held
  with its thread's note; the host making that split again under its store
  lock, so a record an agent revised after the page read it does not go; at a
  real pty, the plain records going on the standing instruction while what
  waits is still asked, nothing asked when nothing waits, and `--ids` asked
  whatever the switch (#63); in the viewer, the batch ticked and untickable,
  the switch written at once, the minute gathered from the last save, a page
  not sending on its timer while its own list is open, a record unticked in
  one page held from another page's timer, each page holding its own — taken
  out with the switch off it is still held when the switch is turned on, and a
  second page opening its list does not let go of the first page's hold
  (Hong's round 2 probes) — closing the list keeping the hold, so this page's
  own timer does not send what the reader took out a minute later, the list
  opening with it still unticked after a reload, and ticking it back being the
  way out (Hong's round 3 probe) — and a push that reached nobody
  losing nothing.

## Not in this version

- Invitations: A asks B to review, outside mdrev. (Notifications reach
  subscribers and the people a note mentions: draft 8.)
- Drawing a thread as a tree.
- Signed records, and any access control beyond the git host's.
- Shared notes on uncommitted text (D5).
- An agent opening a thread, editing, hiding or pushing (B3, D1).
- Moving unpushed records to a different store after the pointer changes.
  The same store, moved, takes them along (#s24).
- Several stores in one repository (the format already allows it).

## Appendix A. Decisions

Hong made these on 2026-09-30, in the brainstorm and in Hong's review notes on
the first five drafts, and on 2026-10-03 on the first build.

| decision | in Hong's words |
|---|---|
| Shared notes are written only by mdrev, as taskq's shared queue does (E2) | "only the mdrev tools are the ones manipulating the repo, similar to how shared task queue works" |
| Notes are local unless the writer says shared; no recipient (A1, A2) | "They don't have to explicitly say who. Without saying it is a shared note, it would default to local note." |
| A thread stays shared (A3) | "when the first note is shared, all follow notes have to be shared as well" |
| Threads are append-only, state changes included (C1) | "a note thread should be append only, including state changes like resolved (and can be unresolved)" |
| Agents act only on local notes (B1) | agents "never respond to shared notes unless being explicitly asked (via local notes) to read and respond" |
| Batch pushing, no drafts (D1) | "it will be the user's explicit instruction to push those changes" |
| Only the owner resolves (C3); and reopens — made a courtesy on the build | "only the original owner can resolve their note thread"; then: "let any one resolve. But with a different UX showing owner resolve versus non-owner resolve. Let owner resolve more like a courtesy than rule" |
| An agent writes as its person (B3) | "The note written by agent should just be as if written by the user" |
| Unpushed records can be changed; others' and pushed ones cannot (C5) | "a chain of nodes from the leaf that are not committed"; "The edit should obviously extend to deletions"; "User cannot edit other user's note or history notes … or notes that have been shared" |
| Pushed records are hidden, never deleted (C6) | "never delete shared notes, though we can allow ower to "hide" it"; on the build: "Add hide" |
| A thread is a tree, shown as a line (C2) | "we show it as a linear sequence. We may optimize for UX later, as long as we keep track of the data" |
| The agent answers B's record, not the local note (A4) | "Agent's response will be a shared note link to the original B's note (not to the local note)" |
| The two-part answer box (A4) | "I will go with the two part approach." |
| Shared notes on committed text (D5); refused otherwise (draft 6) | "we'd expect user always comment on documents already committed - anything else becomes best effort and can fail"; the refusal kept on review of the build |
| The machine's copy lives outside every checkout | "Seems pretty obvious that we don't want to put the store in the checkout." |
| Renames follow the local notes' algorithm | "this can never be perfect, and we will just have to accept the limitation" |
| Simple, for trusted colleagues; safety means preventing mistakes and allowing post-mortems (draft 6) | "do not over-engineer for security or abuse … Get the product out of the door and iterate over time" |
| A person pairs each machine (E3) | "need pairing process. This is important." |
| Edits of unpushed records, and of unresolved local notes (C5, C8) | "I still like to support edits - extend to unresolved local notes as well" |
| Agents only answer, flagged (B3) | "agents only answers; adding a feature - agent written response gets a flag" — worded "agent-assisted", kept through the person's edits |
| A local note can point at any comment by id; click to copy (B5) | "please take a look at Bob's comment - <comment id> - and respond accordingly … adding a feature to click a comment id to copy" |
| A person is their email; display name per pairing; the store in the project's own repository by default (C4, E1, E3) | "email as id is correct. But can we by default put the store to be in the same … repo as the main upstream repo? And by default use the login email … ask user to confirm their email (and display name, can be different per-pair, e.g. Hong-on-laptop, yet still recognize as the same user)" |
| No rule for agents rests on the skill alone (G) | "I hope there should be no row saying via skill instructions only" |
| An agent may revise its person's draft reply when a local note asks (B3) | "What about I wrote a draft response to Bob and then in the local note telling my agent to revise my response?" |
| A push offers to push the commented commits too (D4) | "Shall we offer to push the committed doc to upstream along with the shared notes? This feels important when user is viewing remotely and have no access to terminal." |
| The default store is a hidden ref, not a branch (E1) | worried that in-repo review "can make future code open source harder"; chose "Hidden ref in the repo" |
| Setup through the agent's questions; the person confirms in the viewer; a terminal is optional (E3) | "make it easy to support the process via skills … use AskUserQuestion in place of forcing user use a terminal"; confirmed by a click in the viewer, so pairing stays a person's act |
| Round 5's boundary findings fixed as recommended (2026-10-04) | "Otherwise, everything looks good to me" |
| An agent names the project's own store and joins one in the default location the server vouches for, with no hold (E0, E1, E3; 2026-10-16, #s103, #s105) | "I'd like to make it simple for shared review"; "let's consider why we should not let agents to initiate shared reviews? I want to balance both friction reduction and avoiding user mistakes" — "Or agent mistakes"; on the balance proposed: "The balance you proposed makes perfect sense", "I'd like to get it implemented"; then, on the hold it first had: "2 is obviously no hold. My question is why 1 should be hold?", "Yes, if the store is the default location, no hold", "That is correct" |
| The pairing email must be the server account's; refused unless overridden; unconfirmed when the server cannot say (E3) | "at pair time, make sure the email is the same as the user id user push to remotes. (If user id does not carry suffix, then use the name part at least)"; then chose "Refuse; person can override" and "Pair, marked unconfirmed" |
| The pointer is mandatory, repository and ref both (E1; 2026-10-08, #s24) | "the pointer file for shared review notes is optional, I'd like to make it mandatory"; chose "Remote and ref both required" |
| A paired store that moves is followed; on another server the account is checked again (E3; 2026-10-08, #s24) | "once mdrev --review-pair is done for a checked out repo, it will automatically discover the moved repo without rerun the --review-pair, this simplifies the migration"; chose "Carry it, re-check the account" |
| A thread answered only for the agent is drawn local; answered both ways, in both colours (A2, A4; 2026-10-10, #s54) | "if a user respond to a shared comment with only agent note, can we render that with a blue border instead of the brown border? If it has both, maybe part brown, part blue?" |
| A resolved thread takes no replies until it is reopened, by an **unresolve** button (C3; 2026-10-10, #s55) | "Once a thread is resolved, no additional follow up comments allowed, unless one clicks "unresolve" (to be added), similar to local notes" |
| A resolve or reopen is no line of the thread; the card's head says the state (C3; 2026-10-10, #s56) | "looks like "resolution" is rendered as part of the thread, I think we don't need to render that in the thread" |
| State changes fold in the push list; a resolve undone before a push is taken back (D2, C5; 2026-10-10, #s57) | "the messages to be pushed included many "resolved" comments, hide them" |
| A reply's Reply and push lists and sends only its own thread's records (D2; 2026-12-03, #s4291) | "only this thread's records, in a short list" |

## Appendix B. Alternatives set aside

- **Notes committed in the code's history**, as sidecars beside the code.
  Anything that pushes code reaches them, and a careless `git add -A` sweeps
  them in. The default store is a branch of the code's repository that
  shares no history with it, which keeps what mattered (E1).
- **Records rewritten in place**, as local notes are today. Superseded by one
  file per record, which cannot conflict.
- **A named recipient for each shared note.** (Draft 8 adds mentions, which
  tell a person and do not limit who reads.) Not needed for a team that
  reads the whole review (A2).
- **Drafts**, held back until a "submit review". Declined to keep the UX
  simple. Batch pushing, with the push list and unpushed records editable,
  gives the same chance to correct.
- **An agent's records indistinguishable from its person's** (drafts 1–6).
  Replaced by the agent-assisted flag (draft 7).
- **One store for all of a person's projects** (draft 1). Replaced by E4.
- **The machine's copy inside the checkout** (draft 3).
- **The document's text carried in the store** (draft 1). Dropped with D5.
- **Unpushed records as local commits, rewritten on edit** (drafts 2–5).
  Replaced by an outbox of files (draft 6).
- **No pairing** (draft 6). Reversed by Hong in draft 7.
- **Agents pushing when told to** (drafts 1–6). An instruction in chat cannot
  be checked; agents do not push (draft 7).
- **Placing a shared note by its commit alone** (draft 6, first cut). A
  commit is lost to a rebase, and a note on struck text indexes another
  revision's text. The record carries the blob.

## Appendix C. Relation to taskq's shared queue

taskq shares a queue between machines through a dedicated git repository.
This design takes from it a machine-owned bare copy outside every checkout
with commits built through a temporary index, fetch-rebuild-push, and
pairing by a person at a terminal. It needs none of taskq's claim protocol:
records are only ever added, with ids minted by their writers, so any
interleaving of pushes is valid and an uncertain push is safely repeated. It
also drops taskq's isolation of git from the person's configuration, which
defends against a hostile repository.

## Appendix D. Draft 5 to draft 7

| draft 5 | draft 6 | draft 7 | why |
|---|---|---|---|
| E1: a separate store repository, named by a committed pointer | as draft 5 | by default a branch of the project's own repository; a pointer names another | one repository to set up and grant; the readers are the code's (Hong) |
| E3: a person pairs each machine | no pairing | pairing, confirming store, email and a display name per machine; through the agent's questions and a click in the viewer, or a terminal | Hong: "This is important"; setup made easy through skills |
| C4: git name and email | git email from the code checkout | email confirmed at pairing; display name per pairing | the same person on several machines, under several names |
| C5: edit or delete unpushed records, by rewriting local commits | delete only, from an outbox of files | edit or take back, from the outbox; and C8: edit unresolved local notes, keeping the earlier wording | Hong asked for edits; no history rewriting either way |
| C6: hide | not in this version | hide and unhide, by the writer only | Hong: "Add hide" |
| B3: an agent writes shared records when a local note asks | only answers, naming the note | only answers, names the note, flagged agent-assisted | Hong |
| D1: agents push on their person's word | as draft 5 | agents do not push | an instruction in chat cannot be checked (G) |
| — | — | G: every rule for agents enforced by a check | Hong: no rule on the skill alone |
| D2: add a correction before pushing | the push lists every record first | and sends only what it listed | an agent's reply written meanwhile would go unread |
| D5: uncommitted text, best effort | refused as shared | as draft 6 | the other reviewers do not have that text |
| — | F1–F3 | as draft 6, plus pairing and edits in the log | post-mortems |
