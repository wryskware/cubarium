#!/usr/bin/env bash
# Run inside one labd snapshot, with one cargo process at a time.
set -u
worktree="$1"; out="$2"
mkdir -p "$out"
failed=0
check() {
  local name="$1"; shift
  local rc=0
  timeout 270 "$@" > "$out/$name.log" 2>&1 || rc=$?
  printf '%s\t%s\n' "$name" "$rc" >> "$out/status.tsv"
  if ((rc != 0)); then failed=1; fi
}
printf 'check\texit_code\n' > "$out/status.tsv"
check touched-tests cargo nextest run -p cubarium-voxel --success-output immediate -E 'test(/terrain_plan::scarp::/) | (kind(test) & test(/^terrain_plan::/)) | (kind(test) & test(/^registry_world::/))'
check workspace cargo check --workspace --all-targets
check rtx cargo check -p cubarium-gpu -p cubarium --features cubarium/rtx --all-targets
check parameters cargo run -p cubarium-voxel-sim --example params -- --write "$worktree/design/parameters.md"
printf 'verification finished; failed=%s; read status.tsv and *.log\n' "$failed" > "$out/DONE"
exit "$failed"
