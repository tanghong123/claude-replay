#!/bin/bash
# The browser cases with a macOS half that no Linux run checks (#s833).
#
# The browser suite runs on Linux (CI's browser legs, and the owner's build box); these cases
# branch on the platform, and only a Mac runs their macOS half: once a day on main, in the owner's
# own process (as the daily review of transcript formats is), and for a change to macOS-specific
# code. Each line of CASES is `<test binary> <case>`, and
# fixture_environment's `every_case_with_a_macos_half_is_listed_for_the_mac` holds the list to
# the cases that name a target_os.
#
# Usage: scripts/browser-mac-only.sh            build the monitor, then run them (macOS only)
#        scripts/browser-mac-only.sh --list     print the list
set -euo pipefail

CASES='
browser_follow a_paired_browser_opened_from_another_app_s_link_can_write
browser_follow the_write_switch_says_why_it_is_off_for_this_reader
files a_touch_screen_s_tapped_record_link_goes_back_to_its_resting_look
fixture_environment a_dropped_browser_takes_its_singleton_folder_with_it
fixture_environment a_reaped_browser_takes_its_singleton_folder_with_it
layout_sync arranged_like_the_codex_app_shows_the_threads_it_lists
'

if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$1" != --list ]; }; then
  echo "usage: scripts/browser-mac-only.sh [--list]" >&2
  exit 2
fi
if [ "${1:-}" = --list ]; then
  printf '%s\n' "$CASES" | awk 'NF'
  exit 0
fi
if [ "$(uname -s)" != Darwin ]; then
  echo "browser-mac-only: these cases are the ones only a Mac checks; run them on macOS" >&2
  exit 2
fi

cd "$(dirname "$0")/.."
# The cases drive the release monitor, built with Codex native mode as for any browser case.
cargo build --release -p claude-monitor --features claude-monitor/codex-native
status=0
for bin in $(printf '%s\n' "$CASES" | awk 'NF {print $1}' | sort -u); do
  names=$(printf '%s\n' "$CASES" | awk -v b="$bin" '$1 == b {print $2}')
  # A case renamed or gone stops the run, rather than leaving its half unchecked in silence.
  listed=$(cargo test -q -p claude-replay-browser-tests --test "$bin" -- --list --ignored | sed -n 's/: test$//p')
  for name in $names; do
    # Not `printf | grep -q`: under pipefail grep's early exit can fail printf, and a case would
    # read as gone.
    if ! grep -qx "$name" <<< "$listed"; then
      echo "browser-mac-only: $bin has no case $name" >&2
      exit 1
    fi
  done
  # shellcheck disable=SC2086 # one word per case name
  if ! cargo test -p claude-replay-browser-tests --test "$bin" -- --ignored --exact $names; then
    status=1
  fi
done
exit "$status"
