#!/bin/bash
# The whole browser suite, in even shares (#s1320) or its test binaries side by side (#s833).
#
# Each case takes its binary's one lock (`harness::serial`), so a process runs a binary's cases one
# at a time. Binary by binary, every one at once, each with its own Chrome and ports, the suite
# takes as long as its longest binary, and two binaries are most of the suite: on 2026-12-26
# scenarios took 6,498 s and browser_follow 5,439 s, and every other one ended within 500 s. In
# shares, it takes as long as its longest share: share I of N is what CI's leg I of N runs
# (scripts/browser-leg.sh, #s1171), every N-th case of the whole suite listed in one order, so the
# shares stay even and every case runs in exactly one. All N run at once, so a binary's cases run N
# processes at a time. On the owner's build box 16 shares ran all 1,041 cases in 20 min 29 s, each
# share 924 to 1,229 s, a browser apiece: about the 15 that binary by binary starts with, but for
# the whole run. Either way every share or binary runs whatever the others do; the script prints
# each one's result, names the failing cases, and exits 1 when any failed.
#
# Usage: scripts/browser-suite.sh [--shares N | --jobs N] [binary…] [-- filter…]
#   --shares  run the whole suite in N even shares, all at once (no binary, filter or --jobs with
#             it). A share fails when it ran another number of cases than it was handed, and the
#             run fails when the shares were not handed every case between them. On Linux a run
#             that names no binary, filter or --jobs runs in 16 shares
#   binary    a file of claude-replay-browser-tests/tests, without .rs (default: every one); a run
#             that names one runs a process per binary
#   --jobs    how many binaries run at once (default: all of them)
#   filter    what follows `--` goes to each binary as cargo test's filters (a case's name); a
#             binary with no case that matches runs nothing and passes, but a run whose filters
#             match no case in any binary fails: a misspelt or renamed case would pass unseen, and
#             taskq runs an adopted check without showing its output (#s1046)
# Chrome is the one the harness picks (`harness::browser_path`). On Linux, where nothing names one,
# the script names $MDREV_CHROME, where the owner's build box keeps its Chrome for Testing.
# Logs: target/browser-suite/share-<I>.log or <binary>.log, and the scratch of a failed case, where
# the run moved it (below), target/browser-suite/kept/. An interrupt ends every process below it.
set -uo pipefail

jobs=0
jobs_named=false
shares=0
bins=()
filters=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jobs)
      case "${2:-}" in
        '' | *[!0-9]*) echo "browser-suite: --jobs takes a number" >&2; exit 2 ;;
      esac
      jobs=$2
      jobs_named=true
      shift 2
      ;;
    --shares)
      # From 1, no leading zero (bash would read 08 as octal), within browser-leg.sh's four digits.
      if ! [[ "${2:-}" =~ ^[1-9][0-9]{0,3}$ ]]; then
        echo "browser-suite: --shares takes a number from 1" >&2
        exit 2
      fi
      shares=$2
      shift 2
      ;;
    --) shift; filters=("$@"); break ;;
    -h | --help) sed -n '/^set -uo/q;2,$p' "$0"; exit 0 ;;
    -*) echo "browser-suite: unknown option $1" >&2; exit 2 ;;
    *) bins+=("$1"); shift ;;
  esac
done
if [ "$shares" -gt 0 ] && { [ "${#bins[@]}" -gt 0 ] || [ "${#filters[@]}" -gt 0 ] || "$jobs_named"; }; then
  echo "browser-suite: --shares runs the whole suite: name no binary, filter or --jobs with it" >&2
  exit 2
fi
if [ "$shares" -eq 0 ] && [ "$(uname -s)" = Linux ] && [ "${#bins[@]}" -eq 0 ] \
  && [ "${#filters[@]}" -eq 0 ] && ! "$jobs_named"; then
  shares=16
fi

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
logs=target/browser-suite
mkdir -p "$logs"
# A run reads only what it wrote: a share or binary whose status is missing failed.
rm -rf "$logs/kept"
if [ "$shares" -gt 0 ]; then
  for ((i = 0; i < shares; i++)); do rm -f "$logs/share-$i.status" "$logs/share-$i.log"; done
  # What every share builds (browser-leg.sh): the library and every file, so they find it built.
  targets=(--lib --tests)
  what="the whole suite's test binaries"
else
  if [ "${#bins[@]}" -eq 0 ]; then
    for f in claude-replay-browser-tests/tests/*.rs; do
      bins+=("$(basename "$f" .rs)")
    done
  fi
  [ "$jobs" -gt 0 ] || jobs=${#bins[@]}
  for b in "${bins[@]}"; do rm -f "$logs/$b.status" "$logs/$b.log"; done
  targets=()
  for b in "${bins[@]}"; do targets+=(--test "$b"); done
  what="${#bins[@]} test binaries"
fi

echo "browser-suite: building the monitor and $what at $(date -u +%H:%M:%SZ)"
cargo build --release -p claude-monitor --features claude-monitor/codex-native || exit 1
# `${a[@]+"${a[@]}"}`: macOS's bash 3.2 calls an empty array unbound under `set -u`.
cargo test ${scratch[@]+"${scratch[@]}"} -p claude-replay-browser-tests "${targets[@]}" --no-run || exit 1

# The binaries stay in the script's process group, which remote-run signals as a whole when it
# ends or stops a run. The script's own interrupt passes on as SIGTERM to every process below it,
# and to nothing else: under box-run the group is box-run's, and its starter's, so `kill 0` would
# end them and any suite beside this one. (A non-interactive shell's background jobs ignore SIGINT,
# and the harness reaps a browser only once its owner is gone.) What failed cases left is kept.
#
# Every process below the script goes on the list, each held (SIGSTOP) before its own children are
# looked for: one held starts nobody, so the list lacks none, however long it takes on a busy box.
# Else a leg whose binary ended meanwhile starts the next one (#s1329), and a cargo that was still
# starting its binary leaves it running (#s1333). It is whole once a look finds nobody new. Only a
# SIGKILL to the script itself in that moment leaves them held; remote-run's own reaches them too.
#
# A process is on it as PID@START: once one has ended, its number goes to somebody else's process, on a
# Mac within a second or two at times, and that one and its children are no business of a stop's. So
# each look first tells who is gone and whose number was taken, and only who is held AND was still the
# same at the next look is told to end (all who are held, when that look fails).
told=" "
held=" "
look() {
  LC_ALL=C ps -Ao pid=,ppid=,stat=,lstart= | LC_ALL=C awk -v self="$$" -v list="$told$held" '
    # One that has ended and only waits to be collected needs nothing more.
    $3 !~ /^Z/ { up[$1] = $2; is[$1] = $1 "@" $4 $5 $6 $7 $8 }
    END {
      # A look that failed says nothing, as nobody is gone by it.
      if (!(self in is)) exit
      ours[self] = 1
      n = split(list, on, " ")
      for (i = 1; i <= n; i++) {
        pid = on[i]
        sub(/@.*/, "", pid)
        same = (pid in is) && is[pid] == on[i]
        if (same) ours[pid] = 1
        else if (pid in is) print "taken=" on[i]
        else print "gone=" on[i]
      }
      for (pid in up) if (!(pid in ours) && (up[pid] in ours)) print "new=" is[pid]
    }'
}
tell() {
  local who
  for who in $2; do kill "-$1" "${who%@*}" 2>/dev/null; done
}
hold_below() {
  local line new who
  while :; do
    new=false
    for line in $(look); do
      who=${line#*=}
      if [ "${line%%=*}" = new ]; then
        # The look's own processes are among them, and gone by now.
        kill -STOP "${who%@*}" 2>/dev/null || continue
        held+="$who "
        new=true
        continue
      fi
      # Its number was taken after the look that found it and before it was held: a stranger is held,
      # and goes on.
      case "$held" in *" $who "*) tell CONT "$who" ;; esac
      told=${told/" $who "/ }
      held=${held/" $who "/ }
    done
    "$new" || break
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
  local i
  trap '' INT TERM HUP
  # A shell with a trap drops the signal that reaches a child it has only just forked, and that child
  # goes on to be the cargo it was forked for. So this looks again, for about two seconds, while
  # anyone on the list is there.
  for ((i = 0; i < 20; i++)); do
    # Who is there still is told once more, but not before a second: a second signal cuts short a Chrome
    # that is closing. And again at the end, for one that had not run since the first. Held first, as
    # the new are.
    case $i in 10 | 19)
      tell STOP "$told"
      held+=${told# }
      told=" "
      ;;
    esac
    hold_below
    # Sent to all of them before the first goes on: each then ends, and a leg (its trap) starts
    # nothing more.
    tell TERM "$held"
    tell CONT "$held"
    told+=${held# }
    held=" "
    [ "$told" != " " ] || break
    sleep 0.1
  done
  wait
  keep_failed
  echo "browser-suite: stopped; every process below it was sent SIGTERM" >&2
  exit "$1"
}
trap 'stop 130' INT
trap 'stop 143' TERM
trap 'stop 129' HUP

if [ "$shares" -gt 0 ]; then
  # A share's cases get the run's scratch folder, as a binary's do.
  leg_scratch=()
  [ -z "$run_tmp" ] || leg_scratch=(--scratch "$run_tmp")
  echo "browser-suite: running the suite in $shares shares, all at once, from $(date -u +%H:%M:%SZ)"
  for ((i = 0; i < shares; i++)); do
    (
      start=$(date +%s)
      bash scripts/browser-leg.sh ${leg_scratch[@]+"${leg_scratch[@]}"} "$i" "$shares" \
        < /dev/null > "$logs/share-$i.log" 2>&1
      echo "$? $(($(date +%s) - start))" > "$logs/share-$i.status"
    ) &
  done
else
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
fi
wait
trap - INT TERM HUP
keep_failed

failed=0
ran=0
# Each share's result. browser-leg.sh says how many cases its share holds, `leg I of N (from 0)
# runs X of T cases`, fails when a binary ran another number than it was handed, and names each
# failing case, `browser-leg: failed: <binary> <case>`. The shares' X add up to T when every case
# ran in exactly one; a share that never said its X is a failed share.
total=""
for ((i = 0; i < shares; i++)); do
  log="$logs/share-$i.log"
  if ! read -r status secs 2>/dev/null < "$logs/share-$i.status"; then
    status=1
    secs='?'
  fi
  counts=$(sed -n -E 's/^browser-leg: leg [0-9]+ of [0-9]+ \(from 0\) runs ([0-9]+) of ([0-9]+) cases$/\1 \2/p' \
    "$log" 2>/dev/null | tail -1)
  if [ -n "$counts" ]; then
    read -r handed listed <<< "$counts"
    ran=$((ran + handed))
    if [ -z "$total" ]; then
      total=$listed
    elif [ "$listed" -ne "$total" ]; then
      echo "browser-suite: share $i listed $listed cases in the suite, and an earlier share $total" >&2
      failed=1
    fi
    printf 'share %3s of %s  exit %s in %4ss  %s of %s cases\n' "$i" "$shares" "$status" "$secs" "$handed" "$listed"
  else
    printf 'share %3s of %s  exit %s in %4ss  no count of its cases\n' "$i" "$shares" "$status" "$secs"
  fi
  if [ "$status" -ne 0 ]; then
    failed=1
    names=$(sed -n 's/^browser-leg: failed: //p' "$log" 2>/dev/null)
    said=$(grep '^browser-leg: ' "$log" 2>/dev/null \
      | grep -v -E '^browser-leg: (failed: |leg [0-9]+ of [0-9]+ (\(from 0\) runs |passed$)|.* is handed [0-9]+$)')
    if [ -n "$names" ]; then
      echo "  failed:"
      printf '%s\n' "$names" | sed 's/^/    /'
    fi
    if [ -n "$said" ]; then
      echo "  browser-leg said:"
      printf '%s\n' "$said" | sed 's/^/    /'
    fi
    if grep -q '^failures:$' "$log" 2>/dev/null; then
      echo "  their output, from the top:"
      sed -n '/^failures:$/,$p' "$log" | head -80 | sed 's/^/    /'
    else
      echo "  no list of failures; the log ends:"
      tail -30 "$log" 2>/dev/null | sed 's/^/    /'
    fi
  fi
done
if [ "$shares" -gt 0 ]; then
  if [ -z "$total" ]; then
    echo "browser-suite: no share said how many cases it was handed" >&2
    failed=1
  elif [ "$ran" -ne "$total" ]; then
    echo "browser-suite: the shares were handed $ran cases between them, and the suite has $total" >&2
    failed=1
  fi
fi

# Each binary's result, when the run went binary by binary.
for b in ${bins[@]+"${bins[@]}"}; do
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
