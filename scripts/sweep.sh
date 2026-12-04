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
# WHAT IT KEEPS. Not a guess and not an mtime heuristic: it asks cargo. Two builds with
# `--message-format=json` report the `filenames` of every unit the real gates need — dev with
# `--all-targets` (what `cargo test` and `cargo clippy --all-targets` build) and release (what
# `scripts/gate/gate.sh` builds). Everything else in `deps/` and `examples/` is an orphan by
# construction. So a sweep costs NO rebuild: run it right after a build and the next build is
# still fully warm.
#
# THE BUILD DIRECTORY TOO (#s840). Each unit also has a folder under `build/`: cargo 1.100 keeps a
# unit's whole output there, `build/<package>/<hash>/` with its `fingerprint/` and `out/` (its
# rlib, its test binary), and no `deps/` at all; older cargo kept a build script's compile and its
# run in `build/<package>-<hash>/`. A version bump orphans those folders as it orphans the files
# in `deps/`, and on denali they were 54 GB of a 59 GB `target/` that the `deps/` pass could not
# see. So the same builds, and `cargo clippy --all-targets` (whose checked units are a gate's
# too), name each live unit's folder: through its files, the hard link behind a binary's copy in
# target/<profile>/, and a build script run's `out_dir`. Every other unit folder under `build/`
# goes. A profile whose build failed keeps everything, since a failed build names too few units
# and the rest would be built again; and a profile is pruned only under cargo's own locks, so a
# build running beside the sweep never loses a unit it is writing.
#
# Also removed: `incremental/` (the global cargo config sets `incremental = false` for sccache's
# sake, so anything there is legacy), stale `.fingerprint` entries, the headless-Chrome profiles
# the browser harness leaves behind — by the liveness of the test process that made them (#205),
# not by age — and other test scratch older than a day — `.cargo/config.toml` points TMPDIR at
# `target/`, so pid-keyed scratch dirs collect here in the tens of thousands (#164 moved them out
# of macOS's unsweepable /var/folders precisely so this could reach them).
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
trap 'rm -f "$LIVE" "$JSON"' EXIT

echo "==> asking cargo which artifacts are live"
# Each profile's build must succeed for its folders to be pruned (below).
DEV_OK=1
REL_OK=1
cargo build --all-targets --message-format=json > "$JSON" 2>/dev/null || DEV_OK=""
cargo build --release --message-format=json >> "$JSON" 2>/dev/null || REL_OK=""
# clippy's own units (checked, and the build scripts it compiles) are a gate's too, with the
# whole workspace (`--all`, the landing gate's) and without it (CLAUDE.md's), each with the gates'
# `-D warnings`: its flags are in the fingerprint, so a run without them would leave every
# workspace crate to be checked again. Its names only add to what is kept, so its exit status, a
# lint included, gates nothing.
cargo clippy --all-targets --message-format=json -- -D warnings >> "$JSON" 2>/dev/null || true
cargo clippy --all --all-targets --message-format=json -- -D warnings >> "$JSON" 2>/dev/null || true
[[ -n "$DEV_OK" ]] || echo "    the dev build failed: debug/ keeps its build folders" >&2
[[ -n "$REL_OK" ]] || echo "    the release build failed: release/ keeps its build folders" >&2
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

# Orphans, profile by profile, under cargo's own locks so a build running beside the sweep never
# loses a unit it is writing: the files in deps/ and examples/ that no live unit wrote, and the
# unit folders under build/ that no live unit named (#s840). A folder is `build/<package>/<hash>`
# (cargo 1.100) or `build/<package>-<hash>` (older cargo). A live path inside one names it; cargo
# names a binary only by the copy it puts in target/<profile>/, a hard link to the file in the
# unit's own folder (or in deps/), so a file sharing a live path's inode is live too. One pass in
# Python rather than a `grep` per file — there are six figures of them.
echo "==> pruning orphaned artifacts and build folders"
DRY="$DRY" LIVE="$LIVE" TARGET="$TARGET" DEV_OK="$DEV_OK" REL_OK="$REL_OK" python3 -c '
import fcntl, os, re, shutil, time

dry = bool(os.environ.get("DRY"))
target = os.path.realpath(os.environ["TARGET"])
ok = {"debug": bool(os.environ.get("DEV_OK")), "release": bool(os.environ.get("REL_OK"))}
with open(os.environ["LIVE"]) as fh:
    live = {os.path.realpath(line.rstrip("\n")) for line in fh if line.strip()}
inodes = set()
for p in live:
    try:
        st = os.stat(p)
    except OSError:
        continue
    inodes.add((st.st_dev, st.st_ino))

HASH = re.compile(r"[0-9a-f]{16}")
FLAT = re.compile(r".+-[0-9a-f]{16}")
LOCKS = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
verb = "would drop" if dry else "dropped"


def take_locks(pdir):
    # Every lock cargo keeps for the profile, or none: a busy one gives back the rest, so the
    # sweep never holds one while cargo waits on it holding another.
    deadline = time.time() + 600
    said = False
    while True:
        held = []
        for name in LOCKS:
            path = os.path.join(pdir, name)
            if not os.path.exists(path):
                continue
            fd = os.open(path, os.O_RDWR)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                os.close(fd)
                break
            held.append(fd)
        else:
            return held
        for fd in held:
            os.close(fd)
        if time.time() > deadline:
            return None
        if not said:
            print("    waiting for a cargo building in %s/" % os.path.basename(pdir))
            said = True
        time.sleep(5)


def shares_live_inode(entry):
    st = entry.stat(follow_symlinks=False)
    return (st.st_dev, st.st_ino) in inodes, st.st_size


def prune_files(profile, sub):
    d = os.path.join(target, profile, sub)
    if not os.path.isdir(d):
        return
    dropped = freed = kept = 0
    with os.scandir(d) as it:
        for e in it:
            if not e.is_file(follow_symlinks=False):
                continue
            try:
                linked, size = shares_live_inode(e)
                if e.path in live or linked:
                    kept += 1
                    continue
                if not dry:
                    os.unlink(e.path)
                dropped += 1
                freed += size
            except OSError:
                pass
    print("    %-18s %s %d orphans (%.1f GB), kept %d live"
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


def holds_live_binary(unit):
    try:
        with os.scandir(os.path.join(unit, "out")) as it:
            for f in it:
                if f.is_file(follow_symlinks=False) and shares_live_inode(f)[0]:
                    return True
    except OSError:
        pass
    return False


def size_of(top):
    total = 0
    for root, _dirs, files in os.walk(top):
        for f in files:
            try:
                total += os.lstat(os.path.join(root, f)).st_size
            except OSError:
                pass
    return total


def prune_units(profile):
    base = os.path.join(target, profile, "build")
    if not os.path.isdir(base):
        return
    named = {u for u in (unit_of(p, base) for p in live) if u}
    units = []
    with os.scandir(base) as it:
        for e in it:
            if not e.is_dir(follow_symlinks=False):
                continue
            if FLAT.fullmatch(e.name):
                units.append(e.path)
                continue
            with os.scandir(e.path) as hashes:
                for h in hashes:
                    if h.is_dir(follow_symlinks=False) and HASH.fullmatch(h.name):
                        units.append(h.path)
    keep = {u for u in units if u in named or holds_live_binary(u)}
    if units and not keep:
        # Not one folder on disk is one cargo named: the paths do not match (a moved target/?),
        # and dropping on that reading would drop every live unit.
        print("    %-18s left as it is: none of its %d folders is one cargo named"
              % (profile + "/build:", len(units)))
        return
    dropped = freed = 0
    for u in units:
        if u in keep:
            continue
        freed += size_of(u)
        dropped += 1
        if not dry:
            shutil.rmtree(u, ignore_errors=True)
            parent = os.path.dirname(u)
            if parent != base:
                try:
                    os.rmdir(parent)
                except OSError:
                    pass
    print("    %-18s %s %d unit folders (%.1f GB), kept %d live"
          % (profile + "/build:", verb, dropped, freed / 2 ** 30, len(keep)))


for profile in ("debug", "release"):
    pdir = os.path.join(target, profile)
    if not os.path.isdir(pdir):
        continue
    if not ok[profile]:
        print("    %-18s left as it is: the %s build failed" % (profile + "/:", profile))
        continue
    held = [] if dry else take_locks(pdir)
    if held is None:
        print("    %-18s left as it is: cargo kept building there for ten minutes" % (profile + "/:"))
        continue
    try:
        prune_files(profile, "deps")
        prune_files(profile, "examples")
        prune_units(profile)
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

# Fingerprints for units whose artifacts are gone. They only make cargo re-check freshness once,
# so mtime is a good enough rule here.
for d in debug/.fingerprint release/.fingerprint; do
  [[ -d "$TARGET/$d" ]] || continue
  if [[ -n "$DRY" ]]; then
    echo "    $d: $(find "$TARGET/$d" -maxdepth 1 -mindepth 1 -mtime +7 | wc -l | tr -d ' ') stale"
  else
    find "$TARGET/$d" -maxdepth 1 -mindepth 1 -mtime +7 -exec rm -rf {} + 2>/dev/null || true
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
