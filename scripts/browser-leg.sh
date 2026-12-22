#!/bin/bash
# One leg of CI's browser suite: every COUNT-th case of the whole suite, from INDEX (#s1171).
#
# Each case takes its binary's one lock (`harness::serial`), so a runner works through a binary's
# cases one at a time, and only more runners make the suite shorter. The legs used to be named
# groups of binaries, and one grew to 88 min beside others of 20 to 50. Here every leg lists the
# whole suite, puts it in the same order and takes its own share of it, so the shares stay even
# and a new case or a new file always runs in exactly one leg.
#
# Usage: scripts/browser-leg.sh [--list] <index> <count>
#   index   this leg, counted from 0
#   count   how many legs there are
#   --list  print the leg's share, one `<binary> <case>` a line, and run nothing
# The library's own cases, should it get any, go under the binary name `--lib`.
#
# It runs what the gate runs (`--ignored --skip known_red`). The skip is applied to the LISTING:
# the run names its cases with `--exact`, and under `--exact` libtest compares a `--skip` with the
# whole name too, so `--skip known_red` would skip nothing there.
#
# A leg fails when a case fails, and also when it cannot show that it ran its share: a listing
# failed or is cut short, no case is listed at all, or a binary ran another number of cases than
# it was handed (libtest passes an exact name that matches nothing). Every binary runs, whatever
# the ones before it did. The release monitor must be built first, as for any browser case.
set -uo pipefail

usage() {
  echo "usage: scripts/browser-leg.sh [--list] <index> <count>   (0 <= index < count)" >&2
  exit 2
}
# No leading zero: bash would read 08 as octal. Four digits: nothing here can overflow.
number() { [[ "$1" =~ ^(0|[1-9][0-9]{0,3})$ ]]; }

list_only=false
if [ "${1:-}" = --list ]; then
  list_only=true
  shift
fi
[ "$#" -eq 2 ] || usage
index=$1
count=$2
number "$index" && number "$count" && [ "$index" -lt "$count" ] || usage

cd "$(dirname "$0")/.." || exit 2
crate=claude-replay-browser-tests
work=$(mktemp -d) || exit 2
trap 'rm -rf "${work:?}"' EXIT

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
if ! cargo test -p "$crate" "${all[@]}" --no-run < /dev/null >&2; then
  echo "browser-leg: the test binaries did not build" >&2
  exit 1
fi

: > "$work/listed"
for b in "${bins[@]}"; do
  target_of "$b"
  if ! cargo test -p "$crate" "${target[@]}" -- --ignored --skip known_red --list \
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
for b in "${bins[@]}"; do
  names=()
  while read -r bin name; do
    if [ "$bin" = "$b" ]; then names+=("$name"); fi
  done < "$work/share"
  handed=${#names[@]}
  [ "$handed" -gt 0 ] || continue
  target_of "$b"
  echo "browser-leg: $b is handed $handed"
  cargo test -p "$crate" "${target[@]}" -- --ignored --exact "${names[@]}" \
    < /dev/null 2>&1 | tee "$work/log"
  status=${PIPESTATUS[0]}
  # The last result line: a failed case's own output, printed above it, may hold another.
  ran=$(sed -n -E 's/^test result: .* ([0-9]+) passed; ([0-9]+) failed;.*/\1 \2/p' "$work/log" \
    | awk '{ n = $1 + $2 } END { print n + 0 }')
  if [ "$ran" -ne "$handed" ]; then
    echo "browser-leg: $b was handed $handed cases and ran $ran" >&2
    failed+=("$b")
  elif [ "$status" -ne 0 ]; then
    failed+=("$b")
  fi
done

# `${#a[@]}` is safe on an empty array; macOS's bash 3.2 calls "${a[*]}" on one unbound.
if [ "${#failed[@]}" -gt 0 ]; then
  echo "browser-leg: leg $index of $count failed in: ${failed[*]}" >&2
  exit 1
fi
echo "browser-leg: leg $index of $count passed"
