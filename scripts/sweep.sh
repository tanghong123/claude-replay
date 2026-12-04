#!/usr/bin/env bash
# Prune orphaned build artifacts from target/.
#
# WHY THIS EXISTS. Cargo never garbage-collects `target/`: every artifact it has ever built
# stays until something deletes it. A workspace-wide version bump changes the metadata hash of
# every crate and of every test, example and bin target, so it mints a COMPLETE new set of
# artifacts and orphans the previous one — permanently. This repo bumps the version on every
# completed task, which is what turned ~200 MB of live artifacts into a 64 GB `target/`: 241
# hash-variants of the engine rlib, 345 of the root test binary, 118 of the `parse` example.
# The size settings in Cargo.toml (`debug = "line-tables-only"`, deps at `debug = false`) were
# working the whole time — per-artifact sizes are tiny. Retention was the problem.
#
# WHAT IT KEEPS. Not a guess and not an mtime heuristic: it asks cargo. Two builds and two
# clippy runs with `--message-format=json` report the `filenames` of every unit the real gates
# need — dev with `--all-targets` (what `cargo test` builds), release (what `scripts/gate/gate.sh`
# builds), and `cargo clippy --all-targets -D warnings` with and without `--all` (the landing
# gate's and CLAUDE.md's). Everything else is an orphan by construction. So a sweep costs NO
# rebuild of those gates: run it right after a build and the next build is still fully warm.
# Builds the gates above do not make are not kept: the browser suite's `codex-native` monitor and
# its test binaries, `cargo doc`, and CI's `cargo test --all`.
#
# WHAT IT DROPS, profile by profile:
# - files in `deps/` and `examples/` that no live unit wrote;
# - unit folders under `build/` that no live unit named (#s840). cargo 1.100 keeps a unit's whole
#   output there, `build/<package>/<hash>/` with its `fingerprint/` and `out/` (its rlib, its test
#   binary), and no `deps/` at all; older cargo keeps a build script's compile and its run in
#   `build/<package>-<hash>/`. On denali they were 54 GB of a 59 GB `target/` before this pass;
# - `.fingerprint/<package>-<hash>` folders (older cargo) whose hash no kept unit carries.
# A live unit names its folder through its files and a build script run's `out_dir`. cargo names
# a binary, an example and a workspace library's rlib only by its copy in `target/<profile>/`: a
# hard link on Linux, a COPY on macOS, so a file of the same name less its hash whose inode, or
# failing that whose bytes, match that copy is the unit's own and is kept (the sweep before #s840
# dropped every workspace rlib this way, and the next build compiled the workspace again). A
# profile whose build failed keeps everything, since a failed
# build names too few units and the rest would be built again. A profile is pruned under cargo's
# own lock files, so no build is cut short; one that finished a unit after the sweep asked cargo
# may build it again.
#
# Also removed: `incremental/` (the global cargo config sets `incremental = false` for sccache's
# sake, so anything there is legacy), the headless-Chrome profiles the browser harness leaves
# behind — by the liveness of the test process that made them (#205), not by age — and other test
# scratch older than a day — `.cargo/config.toml` points TMPDIR at `target/`, so pid-keyed
# scratch dirs collect here in the tens of thousands (#164 moved them out of macOS's unsweepable
# /var/folders precisely so this could reach them).
#
# Usage:  scripts/sweep.sh [--dry-run]
set -euo pipefail

cd "$(dirname "$0")/.."
TARGET="$PWD/target"
DRY=""
[[ "${1:-}" == "--dry-run" ]] && DRY=1

[[ -d "$TARGET" ]] || { echo "no target/ — nothing to sweep"; exit 0; }

usage() { du -sk "$TARGET" 2>/dev/null | awk '{print $1}'; }
BEFORE=$(usage)

LIVE=$(mktemp)
JSON=$(mktemp)
ERR=$(mktemp)
trap 'rm -f "$LIVE" "$JSON" "$ERR"' EXIT

# One cargo run, its JSON appended for the live set. On a failure, says so with the end of what
# cargo said, and returns 1.
ask() {
  local what=$1 sub=$2
  shift 2
  if cargo "$sub" --message-format=json "$@" >> "$JSON" 2> "$ERR"; then
    return 0
  fi
  echo "    $what failed; the end of what cargo said:" >&2
  tail -n 5 "$ERR" | sed 's/^/      /' >&2
  return 1
}

echo "==> asking cargo which artifacts are live"
# Each profile's build must succeed for it to be pruned (below).
DEV_OK=1
REL_OK=1
: > "$JSON"
ask "the dev build (debug/ is left whole)" build --all-targets || DEV_OK=""
ask "the release build (release/ is left whole)" build --release || REL_OK=""
# clippy's units (checked, and the build scripts it compiles) are a gate's too, with the whole
# workspace (`--all`, the landing gate's) and without it (CLAUDE.md's), each with the gates'
# `-D warnings`: its flags are in the fingerprint, so a run without them would leave every
# workspace crate to be checked again. `--keep-going` checks every unit past a lint. Its names
# only add to what is kept, so a failure keeps the profile from nothing; what it did not check
# goes, and the next clippy checks it again.
ask "clippy --all-targets" clippy --all-targets --keep-going -- -D warnings || true
ask "clippy --all --all-targets" clippy --all --all-targets --keep-going -- -D warnings || true
# Every file a unit wrote, and every folder a build script ran in: each names its unit's folder.
python3 -c '
import json, sys
for line in sys.stdin:
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact":
        for f in m.get("filenames") or []:
            print(f)
    elif m.get("reason") == "build-script-executed" and m.get("out_dir"):
        print(m["out_dir"])
' < "$JSON" | sort -u > "$LIVE"

live_count=$(wc -l < "$LIVE" | tr -d ' ')
if [[ "$live_count" -lt 20 ]]; then
  echo "refusing to sweep: cargo reported only $live_count live artifacts (a failed build?)" >&2
  exit 1
fi
echo "    $live_count live artifact files"

# One pass in Python rather than a `grep` per file — there are six figures of them.
echo "==> pruning orphaned artifacts, build folders and fingerprints"
DRY="$DRY" LIVE="$LIVE" TARGET="$TARGET" DEV_OK="$DEV_OK" REL_OK="$REL_OK" python3 -c '
import fcntl, filecmp, os, re, shutil, time

dry = bool(os.environ.get("DRY"))
target = os.path.realpath(os.environ["TARGET"])
ok = {"debug": bool(os.environ.get("DEV_OK")), "release": bool(os.environ.get("REL_OK"))}
with open(os.environ["LIVE"]) as fh:
    live = {os.path.realpath(line.rstrip("\n")) for line in fh if line.strip()}

HASH = re.compile(r"[0-9a-f]{16}")
FLAT = re.compile(r".+-[0-9a-f]{16}")
SUFFIX = re.compile(r"-([0-9a-f]{16})(?=\.|$)")
LOCKS = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
verb = "would drop" if dry else "dropped"


def stem(name):
    # A file named for comparison: no -<hash> (libx-<hash>.rlib is libx.rlib), underscores for
    # dashes (cargo writes a binary copy under the target name, the hashed file under the crate
    # name).
    return SUFFIX.sub("", name).replace("-", "_")


# The live files cargo named only by a hash-free copy in target/<profile>/: a binary, an example,
# and a workspace library rlib.
inodes = set()
copies = {}
for p in live:
    try:
        st = os.stat(p)
    except OSError:
        continue
    inodes.add((st.st_dev, st.st_ino))
    name = os.path.basename(p)
    if not SUFFIX.search(name):
        copies.setdefault((stem(name), st.st_size), []).append(p)


def is_live_copy(entry):
    # The file a live copy was made from: the same inode (a hard link, Linux), or the same name
    # and bytes (a copy, macOS). A different build differs within its first pages (the Mach-O
    # UUID, the ELF build id), so a comparison stops early.
    st = entry.stat(follow_symlinks=False)
    if (st.st_dev, st.st_ino) in inodes:
        return True
    for copy in copies.get((stem(entry.name), st.st_size), ()):
        try:
            if filecmp.cmp(entry.path, copy, shallow=False):
                return True
        except OSError:
            pass
    return False


def entries(d):
    try:
        with os.scandir(d) as it:
            return list(it)
    except OSError:
        return []


def take_locks(pdir):
    # Every lock cargo keeps for the profile, or none: a busy one gives back the rest, so the
    # sweep never holds one while cargo waits on it holding another.
    deadline = time.time() + 600
    said = False
    while True:
        held = []
        busy = False
        for name in LOCKS:
            path = os.path.join(pdir, name)
            if not os.path.exists(path):
                continue
            try:
                fd = os.open(path, os.O_RDWR)
            except OSError:
                busy = True
                break
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                os.close(fd)
                busy = True
                break
            held.append(fd)
        if not busy:
            return held
        for fd in held:
            os.close(fd)
        if time.time() > deadline:
            return None
        if not said:
            print("    waiting for a cargo building in %s/" % os.path.basename(pdir))
            said = True
        time.sleep(5)


def size_of(top):
    total = 0
    for root, _dirs, files in os.walk(top):
        for f in files:
            try:
                total += os.lstat(os.path.join(root, f)).st_size
            except OSError:
                pass
    return total


def remove_tree(path):
    if not dry:
        shutil.rmtree(path, ignore_errors=True)
        return not os.path.lexists(path)
    return True


def prune_files(profile, sub, kept_hashes):
    d = os.path.join(target, profile, sub)
    if not os.path.isdir(d):
        return
    dropped = freed = kept = 0
    for e in entries(d):
        try:
            if not e.is_file(follow_symlinks=False):
                continue
            if e.path in live or is_live_copy(e):
                kept += 1
                m = SUFFIX.search(e.name)
                if m:
                    kept_hashes.add(m.group(1))
                continue
            size = e.stat(follow_symlinks=False).st_size
            if not dry:
                os.unlink(e.path)
            dropped += 1
            freed += size
        except OSError:
            pass
    print("    %-22s %s %d orphans (%.1f GB), kept %d live"
          % ("%s/%s:" % (profile, sub), verb, dropped, freed / 2 ** 30, kept))


def unit_of(path, base):
    rel = os.path.relpath(path, base)
    if rel == "." or rel.startswith(".."):
        return None
    parts = rel.split(os.sep)
    if len(parts) >= 2 and HASH.fullmatch(parts[1]):
        return os.path.join(base, parts[0], parts[1])
    if FLAT.fullmatch(parts[0]):
        return os.path.join(base, parts[0])
    return None


def holds_live_copy(unit):
    for f in entries(os.path.join(unit, "out")):
        try:
            if f.is_file(follow_symlinks=False) and is_live_copy(f):
                return True
        except OSError:
            pass
    return False


def prune_units(profile, kept_hashes):
    base = os.path.join(target, profile, "build")
    if not os.path.isdir(base):
        return
    named = {u for u in (unit_of(p, base) for p in live) if u}
    units = []
    for e in entries(base):
        if not e.is_dir(follow_symlinks=False):
            continue
        if FLAT.fullmatch(e.name):
            units.append(e.path)
            continue
        for h in entries(e.path):
            if h.is_dir(follow_symlinks=False) and HASH.fullmatch(h.name):
                units.append(h.path)
    keep = {u for u in units if u in named or holds_live_copy(u)}
    for u in keep:
        kept_hashes.add(os.path.basename(u)[-16:])
    if units and not keep:
        # Not one folder on disk is one cargo named: the paths do not match (a moved target/?),
        # and dropping on that reading would drop every live unit.
        print("    %-22s left as it is: none of its %d folders is one cargo named"
              % (profile + "/build:", len(units)))
        return
    dropped = freed = 0
    for u in units:
        if u in keep:
            continue
        size = size_of(u)
        if not remove_tree(u):
            continue
        dropped += 1
        freed += size
        parent = os.path.dirname(u)
        if not dry and parent != base:
            try:
                os.rmdir(parent)
            except OSError:
                pass
    print("    %-22s %s %d unit folders (%.1f GB), kept %d live"
          % (profile + "/build:", verb, dropped, freed / 2 ** 30, len(keep)))


def prune_fingerprints(profile, kept_hashes):
    # Older cargo keeps a unit fingerprint in .fingerprint/<package>-<hash>, the hash its output
    # names carry. One no kept unit carries is an orphan; its age says nothing, since cargo
    # rewrites the files inside and never the folder.
    d = os.path.join(target, profile, ".fingerprint")
    if not os.path.isdir(d):
        return
    folders = [e for e in entries(d) if e.is_dir(follow_symlinks=False) and FLAT.fullmatch(e.name)]
    keep = [e for e in folders if e.name[-16:] in kept_hashes]
    if folders and not keep:
        print("    %-22s left as it is: none of its %d folders is a kept unit"
              % (profile + "/.fingerprint:", len(folders)))
        return
    dropped = 0
    for e in folders:
        if e.name[-16:] not in kept_hashes and remove_tree(e.path):
            dropped += 1
    print("    %-22s %s %d, kept %d" % (profile + "/.fingerprint:", verb, dropped, len(keep)))


for profile in ("debug", "release"):
    pdir = os.path.join(target, profile)
    if not os.path.isdir(pdir):
        continue
    if not ok[profile]:
        print("    %-22s left as it is: the %s build failed" % (profile + "/:", profile))
        continue
    held = [] if dry else take_locks(pdir)
    if held is None:
        print("    %-22s left as it is: cargo kept building there for ten minutes" % (profile + "/:"))
        continue
    try:
        kept_hashes = {SUFFIX.search(os.path.basename(p)).group(1)
                       for p in live if SUFFIX.search(os.path.basename(p))}
        prune_files(profile, "deps", kept_hashes)
        prune_files(profile, "examples", kept_hashes)
        prune_units(profile, kept_hashes)
        prune_fingerprints(profile, kept_hashes)
    finally:
        for fd in held:
            os.close(fd)
'

# Legacy incremental state: the global cargo config disables incremental compilation (sccache
# cannot cache incremental units), so nothing here is ever read again.
for d in debug/incremental release/incremental; do
  if [[ -d "$TARGET/$d" ]]; then
    if [[ -n "$DRY" ]]; then
      echo "    would drop $d ($(du -sh "$TARGET/$d" | awk '{print $1}'))"
    else
      rm -rf "${TARGET:?}/$d"
    fi
  fi
done

# Test scratch (TMPDIR lives here): the browser harness's roots by the LIVENESS of the test
# process that made them, everything else by age — scripts/sweep-scratch.sh (#205).
echo "==> pruning test scratch"
bash "$(dirname "$0")/sweep-scratch.sh" "$TARGET" ${DRY:+--dry-run}

AFTER=$(usage)
awk -v b="$BEFORE" -v a="$AFTER" -v dry="${DRY:-}" 'BEGIN {
  printf "%s: %.1f GB -> %.1f GB (%.1f GB %s)\n",
    (dry == "" ? "SWEPT" : "DRY RUN (nothing deleted)"),
    b/1024/1024, a/1024/1024, (b-a)/1024/1024,
    (dry == "" ? "reclaimed" : "would be reclaimed")
}'
