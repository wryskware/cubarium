#!/usr/bin/env bash
# Working ledgers: short, current notes per work area (Wrysk 2026-10-10: "memories are too
# permanent. these are like, almost session bound and need to be referenced or reimported to
# context whenever theres a compaction or we start a new thread in the same work area").
# Runs as a SessionStart hook (startup, resume, clear and compact), so every ledger touched in
# the last LEDGER_DAYS days comes back into context after a compaction or in a new thread.
# A ledger untouched for longer fades out by itself; delete it when its work is done.
# Ledgers live in git at design/ledgers/ (Wrysk 2026-12-08). Read the MAIN checkout's copy, so a
# session in a worktree sees the current ledgers rather than its branch's snapshot.
proj="${CLAUDE_PROJECT_DIR:-$(pwd)}"
common=$(git -C "$proj" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
main="${common%/.git}"
dir="$main/design/ledgers"
[ -n "$common" ] && [ -d "$dir" ] || dir="$proj/design/ledgers"
days="${LEDGER_DAYS:-3}"
[ -d "$dir" ] || exit 0
mapfile -t files < <(find "$dir" -maxdepth 1 -name '*.md' ! -name README.md -mtime "-$days" -printf '%T@ %p\n' | sort -rn | cut -d' ' -f2-)
[ "${#files[@]}" -gt 0 ] || exit 0
# Budgets keep context small (Wrysk: "make sure old entries are knocked off the ledgers because
# otherwise context will start to explode with stupid junk"): a ledger over SOFT lines is flagged
# for pruning, and nothing past HARD lines is printed.
soft="${LEDGER_SOFT_LINES:-60}"
hard="${LEDGER_HARD_LINES:-80}"
# Bytes are capped too: the line budget was dodged with lines thousands of characters long (one
# ledger reached 33 KB in 57 lines). Over SOFT bytes is flagged; nothing past HARD bytes is printed.
soft_b="${LEDGER_SOFT_BYTES:-6000}"
hard_b="${LEDGER_HARD_BYTES:-7000}"
echo "WORKING LEDGERS ($dir, tracked in git): current notes for this work area. Read the one for your"
echo "topic before acting. On every update, delete what is done: merged branches, answered"
echo "questions, finished jobs, superseded facts. State now, not history; at most $soft lines and $soft_b bytes each, lines under 160 characters."
echo "Decided-but-unshipped items come first and must not be parked. Commit the ledger by explicit path once"
echo "per turn that changed it. Plans and parked items go to design docs, not ledgers: rules in WORKING_POLICY.md \"Working ledgers\"."
for f in "${files[@]}"; do
  n=$(wc -l < "$f")
  echo
  echo "===== $(basename "$f") (updated $(date -r "$f" '+%Y-%m-%d %H:%M'), $n lines) ====="
  bytes=$(wc -c < "$f")
  head -n "$hard" "$f" | head -c "$hard_b"
  if [ "$bytes" -gt "$hard_b" ]; then
    echo
    echo "[... cut at $hard_b of $bytes bytes. PRUNE THIS LEDGER NOW: it is over the byte limit.]"
  elif [ "$bytes" -gt "$soft_b" ]; then
    echo "[PRUNE THIS LEDGER: $bytes bytes is over the $soft_b-byte budget.]"
  fi
  if [ "$n" -gt "$hard" ]; then
    echo "[... $((n - hard)) lines cut. PRUNE THIS LEDGER NOW: it is over the $hard-line limit.]"
  elif [ "$n" -gt "$soft" ]; then
    echo "[PRUNE THIS LEDGER: $n lines is over the $soft-line budget.]"
  fi
done
