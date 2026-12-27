#!/bin/bash
# One leg of CI's browser suite: every COUNT-th case of the whole suite, from INDEX (#s1171).
#
# Each case takes its binary's one lock (`harness::serial`), so a runner works through a binary's
# cases one at a time, and only more runners make the suite shorter. The legs used to be named
# groups of binaries, and one grew to 88 min beside others of 20 to 50. Here every leg lists the
# whole suite, puts it in the same order and takes its own share of it, so the shares stay even
# and a new case or a new file always runs in exactly one leg.
#
# Usage: scripts/browser-leg.sh [--list] [--scratch DIR] <index> <count>
#   index      this leg, counted from 0
#   count      how many legs there are
#   --list     print the leg's share, one `<binary> <case>` a line, and run nothing
#   --scratch  the cases' scratch (their TMPDIR) goes in DIR, an absolute path to a folder that
#              exists, rather than in target/ (.cargo/config.toml): what scripts/browser-suite.sh
#              gives every leg on Linux (#s1320), and its own cases, for the reasons it gives
# The library's own cases, should it get any, go under the binary name `--lib`.
#
# It runs what the gate runs (`--ignored --skip known_red`). The skip is applied to the LISTING:
# the run names its cases with `--exact`, and under `--exact` libtest compares a `--skip` with the
# whole name too, so `--skip known_red` would skip nothing there.
#
# A leg fails when a case fails, and also when it cannot show that it ran its share: a listing
# failed or is cut short, no case is listed at all, or a binary ran another number of cases than
# it was handed (libtest passes an exact name that matches nothing). Every binary runs, whatever
# the ones before it did, and at the end the leg names each failing case, `browser-leg: failed:
# <binary> <case>`. The release monitor must be built first, as for any browser case.
set -uo pipefail

usage() {
  echo "usage: scripts/browser-leg.sh [--list] [--scratch DIR] <index> <count>   (0 <= index < count)" >&2
  exit 2
}
# No leading zero: bash would read 08 as octal. Four digits: nothing here can overflow.
number() { [[ "$1" =~ ^(0|[1-9][0-9]{0,3})$ ]]; }

list_only=false
scratch=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --list) list_only=true; shift ;;
    --scratch)
      # Absolute, since cargo would read a relative one against the workspace; there, since every
      # case would fail without it; and no quote or backslash, which would end the TOML string.
      case "${2:-}" in /*) ;; *) usage ;; esac
      case "$2" in *'"'* | *'\'*) usage ;; esac
      [ -d "$2" ] || usage
      # One key per --config: cargo refuses an inline table there.
      scratch=(--config "env.TMPDIR.value=\"$2\"" --config env.TMPDIR.force=true
        --config env.TMPDIR.relative=false)
      shift 2
      ;;
    *) break ;;
  esac
done
[ "$#" -eq 2 ] || usage
index=$1
count=$2
number "$index" && number "$count" && [ "$index" -lt "$count" ] || usage

cd "$(dirname "$0")/.." || exit 2
crate=claude-replay-browser-tests
work=$(mktemp -d) || exit 2
trap 'rm -rf "${work:?}"' EXIT
# A leg told to stop starts nothing more (#s1329): bash runs this once the cargo it waits for has
# ended. browser-suite.sh, which tells it, ends that cargo and what it started too.
trap 'exit 143' TERM

bins=(--lib)
for f in "$crate"/tests/*.rs; do bins+=("$(basename "$f" .rs)"); done
# The cargo arguments that name one binary, in `target`.
target_of() {
  if [ "$1" = --lib ]; then target=(--lib); else target=(--test "$1"); fi
}

# Cargo runs the binaries, here and below, rather than this script by their paths: their
# environment is cargo's (.cargo/config.toml's [env], CARGO_MANIFEST_DIR). They are built in one
# go. stdout carries only the share under --list, so all else goes to stderr until the run.
all=()
for b in "${bins[@]}"; do
  target_of "$b"
  all+=("${target[@]}")
done
# `${a[@]+"${a[@]}"}`: macOS's bash 3.2 calls an empty array unbound under `set -u`. The same
# --config on every cargo call: cargo would build again for another one.
if ! cargo test ${scratch[@]+"${scratch[@]}"} -p "$crate" "${all[@]}" --no-run < /dev/null >&2; then
  echo "browser-leg: the test binaries did not build" >&2
  exit 1
fi

: > "$work/listed"
for b in "${bins[@]}"; do
  target_of "$b"
  if ! cargo test ${scratch[@]+"${scratch[@]}"} -p "$crate" "${target[@]}" -- --ignored --skip known_red --list \
    < /dev/null > "$work/listing" 2> "$work/said"; then
    cat "$work/said" >&2
    echo "browser-leg: listing the cases of $b failed" >&2
    exit 1
  fi
  # libtest ends a listing with `<n> tests, <m> benchmarks`, which a listing cut short lacks.
  if ! awk -v b="$b" '
      sub(/: test$/, "") { print b, $0; n++ }
      /^[0-9]+ tests?, [0-9]+ benchmarks?$/ { said = $1 }
      END { exit !(said != "" && said + 0 == n + 0) }
    ' "$work/listing" >> "$work/listed"; then
    echo "browser-leg: the listing of $b is not whole (its count is missing or is not its cases')" >&2
    exit 1
  fi
done
if [ ! -s "$work/listed" ]; then
  echo "browser-leg: no case is listed in any binary" >&2
  exit 1
fi

# One order on every runner, whatever its locale, over the whole list: a slice of each binary on
# its own would give the first legs one case more of every binary.
if ! LC_ALL=C sort "$work/listed" > "$work/sorted" \
  || ! awk -v i="$index" -v n="$count" '(NR - 1) % n == i' "$work/sorted" > "$work/share"; then
  echo "browser-leg: the cases could not be shared out" >&2
  exit 1
fi

if "$list_only"; then
  cat "$work/share"
  exit
fi

echo "browser-leg: leg $index of $count (from 0) runs $(wc -l < "$work/share" | tr -d ' ') of $(wc -l < "$work/sorted" | tr -d ' ') cases"
failed=()
: > "$work/failed_cases"
for b in "${bins[@]}"; do
  names=()
  while read -r bin name; do
    if [ "$bin" = "$b" ]; then names+=("$name"); fi
  done < "$work/share"
  handed=${#names[@]}
  [ "$handed" -gt 0 ] || continue
  target_of "$b"
  echo "browser-leg: $b is handed $handed"
  cargo test ${scratch[@]+"${scratch[@]}"} -p "$crate" "${target[@]}" -- --ignored --exact "${names[@]}" \
    < /dev/null 2>&1 | tee "$work/log"
  status=${PIPESTATUS[0]}
  # The last result line: a failed case's own output, printed above it, may hold another.
  ran=$(sed -n -E 's/^test result: .* ([0-9]+) passed; ([0-9]+) failed;.*/\1 \2/p' "$work/log" \
    | awk '{ n = $1 + $2 } END { print n + 0 }')
  # libtest prints "failures:" twice: each failing case's output, then their names.
  awk -v b="$b" '/^failures:$/ { n++; next } n == 2 && /^test result/ { exit } n == 2 && NF { print b, $1 }' \
    "$work/log" >> "$work/failed_cases"
  if [ "$ran" -ne "$handed" ]; then
    echo "browser-leg: $b was handed $handed cases and ran $ran" >&2
    failed+=("$b")
  elif [ "$status" -ne 0 ]; then
    if ! grep -q "^$b " "$work/failed_cases"; then
      echo "browser-leg: $b exited $status and named no failing case" >&2
    fi
    failed+=("$b")
  fi
done

# `${#a[@]}` is safe on an empty array; macOS's bash 3.2 calls "${a[*]}" on one unbound.
if [ "${#failed[@]}" -gt 0 ]; then
  while read -r bin name; do
    echo "browser-leg: failed: $bin $name" >&2
  done < "$work/failed_cases"
  echo "browser-leg: leg $index of $count failed in: ${failed[*]}" >&2
  exit 1
fi
echo "browser-leg: leg $index of $count passed"
