#!/bin/bash
# The whole browser suite, its test binaries side by side (#s833).
#
# Each case takes its binary's one lock (`harness::serial`), so a binary runs its cases one at a
# time and the suite's wall time is its binaries' sum when they run in turn. On a box with cores
# to spare (the owner's Linux build box) they run at once, each with its own Chrome and ports, and
# the suite takes as long as its longest binary. Every binary runs whatever the others do; the
# script prints each one's result, names the failing cases, and exits 1 when any failed.
#
# Usage: scripts/browser-suite.sh [--jobs N] [binary…] [-- filter…]
#   binary  a file of claude-replay-browser-tests/tests, without .rs (default: every one)
#   --jobs  how many run at once (default: all of them)
#   filter  what follows `--` goes to each binary as cargo test's filters (a case's name); a
#           binary with no case that matches runs nothing and passes, but a run whose filters
#           match no case in any binary fails: a misspelt or renamed case would pass unseen, and
#           taskq runs an adopted check without showing its output (#s1046)
# Chrome is the one the harness picks (`harness::browser_path`). On Linux, where nothing names one,
# the script names $MDREV_CHROME, where the owner's build box keeps its Chrome for Testing.
# Logs: target/browser-suite/<binary>.log, and the scratch of a failed case, where the run moved
# it (below), target/browser-suite/kept/. An interrupt ends every binary's processes.
set -uo pipefail

jobs=0
bins=()
filters=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jobs)
      case "${2:-}" in
        '' | *[!0-9]*) echo "browser-suite: --jobs takes a number" >&2; exit 2 ;;
      esac
      jobs=$2
      shift 2
      ;;
    --) shift; filters=("$@"); break ;;
    -h | --help) sed -n '/^set -uo/q;2,$p' "$0"; exit 0 ;;
    -*) echo "browser-suite: unknown option $1" >&2; exit 2 ;;
    *) bins+=("$1"); shift ;;
  esac
done

cd "$(dirname "$0")/.." || exit 2

if [ "$(uname -s)" = Linux ] && [ -z "${CLAUDE_REPLAY_CHROME:-}${CHROME:-}" ] \
  && [ -n "${MDREV_CHROME:-}" ]; then
  # The harness's own variable: it asserts the path exists, so a wrong one fails loudly.
  export CLAUDE_REPLAY_CHROME="$MDREV_CHROME"
fi

# On Linux Chrome keeps its singleton socket in TMPDIR, at
# `$TMPDIR/org.chromium.Chromium.XXXXXX/SingletonSocket`, which must fit in 107 bytes, and
# .cargo/config.toml points TMPDIR at the workspace's target/ (as cargo resolves it: symlinks
# followed): in a deep checkout (a build box's mirror of one) every Chrome aborts with "Socket path
# too long" before it says anything. And Codex native mode refuses a socket below a folder another
# user could replace: the build box's checkouts are under /apsara/rr, which belongs to another
# account. So on Linux the cases' scratch always goes in a folder of the script's own under /tmp,
# which is root's and sticky and which native mode accepts, removed at the end once a failed case's
# scratch is moved to kept/. It used to move only for a target/ path over 61 bytes, the Chrome
# reason alone: a checkout named `wt` stayed under /apsara and three native_mode cases read the
# server as stopped (#s948).
scratch=()
run_tmp=""
target="$(pwd -P)/target"
if [ "$(uname -s)" = Linux ]; then
  if ! run_tmp=$(mktemp -d /tmp/crbs-XXXXXX); then
    echo "browser-suite: no folder could be made under /tmp for the cases' scratch ($target is too deep for Chrome's socket, and native mode refuses a socket below a folder another user owns)" >&2
    exit 2
  fi
  echo "browser-suite: the cases' scratch goes in $run_tmp, not $target (Chrome's socket length, native mode's folder owners)"
  trap 'rm -rf "${run_tmp:?}"' EXIT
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
# A run reads only what it wrote: a binary whose status is missing failed.
rm -rf "$logs/kept"
for b in "${bins[@]}"; do rm -f "$logs/$b.status" "$logs/$b.log"; done

echo "browser-suite: building the monitor and ${#bins[@]} test binaries at $(date -u +%H:%M:%SZ)"
cargo build --release -p claude-monitor --features claude-monitor/codex-native || exit 1
targets=()
for b in "${bins[@]}"; do targets+=(--test "$b"); done
# `${a[@]+"${a[@]}"}`: macOS's bash 3.2 calls an empty array unbound under `set -u`.
cargo test ${scratch[@]+"${scratch[@]}"} -p claude-replay-browser-tests "${targets[@]}" --no-run || exit 1

# The binaries stay in the script's process group, which remote-run signals as a whole when it
# ends or stops a run. The script's own interrupt passes on as SIGTERM to every process below it,
# and to nothing else: under box-run the group is box-run's, and its starter's, so `kill 0` would
# end them and any suite beside this one. (A non-interactive shell's background jobs ignore SIGINT,
# and the harness reaps a browser only once its owner is gone.) What failed cases left is kept.
below() {
  local kid
  for kid in $(pgrep -P "$1" 2>/dev/null); do
    echo "$kid"
    below "$kid"
  done
}
keep_failed() {
  [ -n "$run_tmp" ] || return 0
  # A case that passed removed its root; what is left is a failed case's, kept for diagnosis.
  for d in "$run_tmp"/cr-browser-follow-*; do
    [ -d "$d" ] || continue
    mkdir -p "$logs/kept"
    mv "$d" "$logs/kept/"
  done
}
stop() {
  trap '' INT TERM HUP
  local pids
  pids=$(below $$)
  # shellcheck disable=SC2086 # one word per pid
  [ -z "$pids" ] || kill -TERM $pids 2>/dev/null
  wait
  keep_failed
  echo "browser-suite: stopped; every binary's processes were sent SIGTERM" >&2
  exit "$1"
}
trap 'stop 130' INT
trap 'stop 143' TERM
trap 'stop 129' HUP

echo "browser-suite: running ${#bins[@]} binaries, $jobs at once, from $(date -u +%H:%M:%SZ)"
for b in "${bins[@]}"; do
  # macOS's bash 3.2 has no `wait -n`.
  while [ "$(jobs -rp | wc -l)" -ge "$jobs" ]; do sleep 1; done
  (
    start=$(date +%s)
    cargo test ${scratch[@]+"${scratch[@]}"} -p claude-replay-browser-tests --test "$b" --no-fail-fast \
      -- --ignored --skip known_red ${filters[@]+"${filters[@]}"} < /dev/null > "$logs/$b.log" 2>&1
    echo "$? $(($(date +%s) - start))" > "$logs/$b.status"
  ) &
done
wait
trap - INT TERM HUP
keep_failed

failed=0
ran=0
for b in "${bins[@]}"; do
  if ! read -r status secs 2>/dev/null < "$logs/$b.status"; then
    status=1
    secs='?'
  fi
  result=$(grep -E '^test result' "$logs/$b.log" 2>/dev/null | tail -1)
  printf '%-22s exit %s in %4ss  %s\n' "$b" "$status" "$secs" "$result"
  counts=$(printf '%s\n' "$result" | sed -n -E 's/.* ([0-9]+) passed; ([0-9]+) failed.*/\1 \2/p')
  if [ -n "$counts" ]; then
    read -r npass nfail <<< "$counts"
    ran=$((ran + npass + nfail))
  fi
  if [ "$status" -ne 0 ]; then
    failed=1
    # libtest prints "failures:" twice: each failing case's output, then their names.
    names=$(awk '/^failures:$/ { n++; next } n == 2 && /^test result/ { exit } n == 2 && NF' \
      "$logs/$b.log" 2>/dev/null)
    if [ -n "$names" ]; then
      echo "  failed:"
      printf '%s\n' "$names" | sed 's/^ */    /'
      echo "  their output, from the top:"
      sed -n '/^failures:$/,/^failures:$/p' "$logs/$b.log" | sed '1d;$d' | head -80 | sed 's/^/    /'
    else
      echo "  no list of failures; the log ends:"
      tail -30 "$logs/$b.log" 2>/dev/null | sed 's/^/    /'
    fi
  fi
done
if [ -d "$logs/kept" ]; then
  echo "browser-suite: the failed cases' scratch is in $logs/kept/"
fi
if [ "${#filters[@]}" -gt 0 ] && [ "$failed" -eq 0 ] && [ "$ran" -eq 0 ]; then
  echo "browser-suite: no case matched the filters (${filters[*]}) in ${bins[*]}: nothing ran (a case marked known_red is skipped, and counts as none)" >&2
  failed=1
fi
echo "browser-suite: done at $(date -u +%H:%M:%SZ)"
exit "$failed"
