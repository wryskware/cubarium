#!/usr/bin/env bash
# Session-start hook: list the working notes, so a new or compacted session can find its own.
# It prints an index (one line per ledger), never the ledgers themselves. Hook output is added to
# every session's context, and Claude Code replaces anything over 10,000 characters with a short
# preview, so a hook that prints the ledgers in full reaches nobody.
# The ledgers live in the main checkout, so a session in a worktree lists the same ones.
proj="${CLAUDE_PROJECT_DIR:-$(pwd)}"
common=$(git -C "$proj" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
dir="${common%/.git}/.claude/ledgers"
[ -n "$common" ] && [ -d "$dir" ] || dir="$proj/.claude/ledgers"
[ -d "$dir" ] || exit 0
days="${LEDGER_DAYS:-7}"   # a ledger untouched for longer drops off the list
max="${LEDGER_MAX:-20}"    # the list never grows past this many lines
mapfile -t files < <(find "$dir" -maxdepth 1 -name '*.md' ! -name README.md -mtime "-$days" -printf '%T@ %p\n' \
  | sort -rn | head -n "$max" | cut -d' ' -f2-)
[ "${#files[@]}" -gt 0 ] || exit 0
echo "Working notes in $dir (local, one file per thread or topic), newest first."
echo "Read the one for your topic before you act. The others belong to other threads."
for f in "${files[@]}"; do
  title=$(head -n 1 "$f" | sed 's/^#* *//' | cut -c1-80)
  printf '  %-28s %3d lines  %s  %s\n' "$(basename "$f")" "$(wc -l < "$f")" "$(date -r "$f" '+%m-%d %H:%M')" "$title"
done
exit 0
