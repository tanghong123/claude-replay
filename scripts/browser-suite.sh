#!/bin/bash
# The whole browser suite, its test binaries side by side (#s833).
#
# Each case takes its binary's one lock (`harness::serial`), so a binary runs its cases one at a
# time and the suite's wall time is its binaries' sum when they run in turn. On a box with cores
# to spare (the owner's Linux build box) they run at once, each with its own Chrome and ports, and
# the suite takes as long as its longest binary. Every binary runs whatever the others do, and the
# script exits 1 when any failed.
#
# Usage: scripts/browser-suite.sh [--jobs N] [binary…] [-- filter…]
#   binary  a file of claude-replay-browser-tests/tests (default: every one)
#   --jobs  how many run at once (default: all of them)
#   filter  what follows `--` goes to each binary as cargo test's filters (a case's name)
# Chrome is $CLAUDE_REPLAY_CHROME, else $CHROME, else $MDREV_CHROME (where the owner's build box
# names its Chrome for Testing), else what headless_chrome finds. Logs: target/browser-suite/<binary>.log.
set -uo pipefail

jobs=0
bins=()
filters=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jobs) jobs=${2:?--jobs takes a number}; shift 2 ;;
    --) shift; filters=("$@"); break ;;
    -h|--help) sed -n '2,17p' "$0"; exit 0 ;;
    -*) echo "browser-suite: unknown option $1" >&2; exit 2 ;;
    *) bins+=("$1"); shift ;;
  esac
done

cd "$(dirname "$0")/.." || exit 2

if [ -z "${CLAUDE_REPLAY_CHROME:-}${CHROME:-}" ] && [ -n "${MDREV_CHROME:-}" ]; then
  export CHROME="$MDREV_CHROME"
fi

# On Linux Chrome keeps its singleton socket in TMPDIR, at
# `$TMPDIR/org.chromium.Chromium.XXXXXX/SingletonSocket`, which must fit in 107 bytes, and
# .cargo/config.toml points TMPDIR at the workspace's target/: in a deep checkout (a build box's
# mirror of one) every Chrome aborts with "Socket path too long" before it says anything. There the
# cases' scratch goes in the temporary folder this run was given instead.
scratch=()
target="$PWD/target"
if [ "$(uname -s)" = Linux ] && [ "${#target}" -gt 61 ]; then
  run_tmp="${TMPDIR:-}"
  if [ -z "$run_tmp" ] || [ ! -d "$run_tmp" ] || [ "${#run_tmp}" -gt 61 ]; then
    echo "browser-suite: $target is too long a path for Chrome's socket, and TMPDIR names no short folder to use instead" >&2
    exit 2
  fi
  echo "browser-suite: the cases' scratch goes in $run_tmp ($target is too long a path for Chrome's socket)"
  # One key per --config: cargo refuses an inline table there.
  scratch=(--config "env.TMPDIR.value=\"$run_tmp\"" --config env.TMPDIR.force=true
    --config env.TMPDIR.relative=false)
fi
if [ "${#bins[@]}" -eq 0 ]; then
  for f in claude-replay-browser-tests/tests/*.rs; do
    bins+=("$(basename "$f" .rs)")
  done
fi
[ "$jobs" -gt 0 ] || jobs=${#bins[@]}
logs=target/browser-suite
mkdir -p "$logs"

echo "browser-suite: building the monitor and ${#bins[@]} test binaries at $(date -u +%H:%M:%SZ)"
cargo build --release -p claude-monitor --features claude-monitor/codex-native || exit 1
targets=()
for b in "${bins[@]}"; do targets+=(--test "$b"); done
# `${a[@]+"${a[@]}"}`: macOS's bash 3.2 calls an empty array unbound under `set -u`.
cargo test ${scratch[@]+"${scratch[@]}"} -p claude-replay-browser-tests "${targets[@]}" --no-run || exit 1

echo "browser-suite: running ${#bins[@]} binaries, $jobs at once, from $(date -u +%H:%M:%SZ)"
for b in "${bins[@]}"; do
  # macOS's bash 3.2 has no `wait -n`.
  while [ "$(jobs -rp | wc -l)" -ge "$jobs" ]; do sleep 1; done
  (
    start=$(date +%s)
    cargo test ${scratch[@]+"${scratch[@]}"} -p claude-replay-browser-tests --test "$b" --no-fail-fast \
      -- --ignored --skip known_red ${filters[@]+"${filters[@]}"} > "$logs/$b.log" 2>&1
    echo "$? $(( $(date +%s) - start ))" > "$logs/$b.status"
  ) &
done
wait

failed=0
for b in "${bins[@]}"; do
  read -r status secs < "$logs/$b.status" || { status=1; secs='?'; }
  result=$(grep -E '^test result' "$logs/$b.log" | tail -1)
  printf '%-22s exit %s in %4ss  %s\n' "$b" "$status" "$secs" "$result"
  if [ "$status" -ne 0 ]; then
    failed=1
    # The failing cases' names and their panics, as cargo prints them under "failures:".
    sed -n '/^failures:$/,/^test result/p' "$logs/$b.log" | head -120
  fi
done
echo "browser-suite: done at $(date -u +%H:%M:%SZ)"
exit "$failed"
