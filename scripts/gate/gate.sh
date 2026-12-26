#!/bin/bash
# Build the working tree, dump the fixed set, diff against $SC_GATE_DIR/BASE.
# Prints BYTE-IDENTICAL: PASS/FAIL, and exits 0 on PASS alone.
#
# HTML outputs embed the producing build's version (#55: the topbar brand + the meta
# record's "version" field), which would churn every release — those two tight patterns
# are NORMALIZED on both sides before diffing (text dumps stay version-free and raw).
# Data (BASE, NOW, the frozen inputs) lives in $SC_GATE_DIR — see gate-dir.sh / README.md.
# A missing BASE *or* a missing frozen input means rebaseline first.
set -u
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
. "$SCRIPT_DIR/gate-dir.sh"
cd "$SCRIPT_DIR/../.."
if [ ! -d "$GATE_DIR/BASE" ]; then
  echo "NO BASE at $GATE_DIR/BASE — run scripts/gate/rebaseline.sh <known-good-binary> first."
  echo "BYTE-IDENTICAL: FAIL"
  exit 1
fi
# Guard the INPUTS too, symmetrically. Without this the dumps below write 0 bytes and the
# run reports a whole-file DIFF — a missing fixture masquerading as a huge regression.
# ALL of them are frozen copies (#147): the gate measures the binary, never the machine.
# `codex_desktop` is SYNTHETIC (docs/adapter-rendering-validation.md — it carries no session
# content), so its source of truth is tracked in the repo and the frozen copy is regenerated
# from it whenever it is missing; the other inputs are real sessions and live only in $GATE_DIR.
if [ ! -f "$GATE_DIR/frozen_codex_desktop.jsonl" ]; then
  /bin/cp -f claude-replay-agents/tests/fixtures/codex-desktop.jsonl "$GATE_DIR/frozen_codex_desktop.jsonl"
fi
for f in frozen_self frozen_claude_sa frozen_codex frozen_codex_desktop; do
  if [ ! -f "$GATE_DIR/$f.jsonl" ]; then
    echo "NO INPUT at $GATE_DIR/$f.jsonl — the frozen fixture is gone."
    echo "  re-freeze + regenerate BASE from a known-good binary:"
    echo "  scripts/gate/rebaseline.sh \"\$(command -v agent-replay)\" <a-transcript.jsonl>"
    echo "BYTE-IDENTICAL: FAIL"
    exit 1
  fi
done
# The BUILD is guarded the same way. With no cargo on PATH (a non-interactive shell that never read
# the profile adding rustup's ~/.cargo/bin) or a build that fails, the dumps below would run a
# missing or stale binary, and the run would report every output as a regression: measured on a new
# machine (2026-10-04), `cargo: command not found`, then a DIFF for every file.
BUILD_LOG=$(mktemp "${TMPDIR:-/tmp}/gate-build.XXXXXX")
if ! cargo build --release > "$BUILD_LOG" 2>&1; then
  tail -20 "$BUILD_LOG"; rm -f "$BUILD_LOG"
  echo "BUILD FAILED — nothing was compared (is cargo on PATH? rustup puts it in ~/.cargo/bin)."
  echo "BYTE-IDENTICAL: FAIL"
  exit 1
fi
tail -1 "$BUILD_LOG"; rm -f "$BUILD_LOG"
BIN=./target/release/agent-replay
OUT="$GATE_DIR/NOW"; rm -rf "$OUT"; mkdir -p "$OUT"
"$SCRIPT_DIR/verify.sh" "$BIN" "$OUT"
render "$BIN" "$GATE_DIR/frozen_self.jsonl" --dump - --width 120    >| "$OUT/self.dump.txt" 2>/dev/null
render "$BIN" "$GATE_DIR/frozen_self.jsonl" --dump-html - --width 120 >| "$OUT/self.html"     2>/dev/null
# Normalize ONLY what legitimately differs between a BASE and a run of the same code: the two
# version carriers (the brand span and the top-level meta field), and the directory the frozen
# inputs live in. Pages and bundles embed each input's absolute path, and $SC_GATE_DIR sits under
# the home directory, so one BASE shared by several machines would otherwise fail on every one
# whose home differs. Every input is frozen_<name>.jsonl (a Claude session's sub-agents under
# frozen_<name>/subagents/), so whatever precedes /frozen_<name> is the data directory.
norm() {
  sed -E 's|<span class="brand-sub">v[0-9]+\.[0-9]+\.[0-9]+|<span class="brand-sub">vNORM|g; s|"version":"[0-9]+\.[0-9]+\.[0-9]+"|"version":"NORM"|g; s#[^"<>[:space:]]*/(frozen_[A-Za-z0-9_]+)#GATE_DIR/\1#g' "$1"
}
cmp_norm() { # $1=base file, $2=now file — normalized for html/jsonl, raw otherwise
  case "$1" in
    *.html|*.jsonl) diff <(norm "$1") <(norm "$2") >/dev/null 2>&1 ;;
    *)              diff -q "$1" "$2" >/dev/null 2>&1 ;;
  esac
}
FAIL=0
for f in "$GATE_DIR"/BASE/*.txt "$GATE_DIR"/BASE/*.html; do
  b=$(basename "$f")
  cmp_norm "$f" "$OUT/$b" || { echo "DIFF: $b"; FAIL=1; }
done
for d in "$GATE_DIR"/BASE/*.bundle; do
  b=$(basename "$d")
  if ! diff <(cd "$d" && find . -type f | sort) <(cd "$OUT/$b" && find . -type f | sort) >/dev/null 2>&1; then
    echo "DIFF bundle (file set): $b"; FAIL=1; continue
  fi
  while IFS= read -r rel; do
    cmp_norm "$d/$rel" "$OUT/$b/$rel" || { echo "DIFF bundle: $b/$rel"; FAIL=1; }
  done < <(cd "$d" && find . -type f | sort)
done
# The status says it too (#s1258): `a && gate.sh` must stop on a FAIL.
if [ "$FAIL" -ne 0 ]; then
  echo "BYTE-IDENTICAL: FAIL"
  exit 1
fi
echo "BYTE-IDENTICAL: PASS"
