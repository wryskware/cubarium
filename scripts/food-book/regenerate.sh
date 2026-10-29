#!/usr/bin/env bash
# FOOD-BOOK: regenerate every data file from existing runs (no sims).
#
#   scripts/food-book/regenerate.sh [OUT_DIR]
#
# OUT_DIR defaults to runs/food-book-2026-10-29 of the main checkout. Writes runs.json,
# knobs.json, budget.json, yardsticks.json and budget.js there; README.md is hand-written and
# left alone. Fails if budget.js and the Rust example disagree (check.mjs, 1e-9 relative).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
main="$(dirname "$(cd "$repo" && realpath "$(git rev-parse --git-common-dir)")")"
data="${FOOD_BOOK_DATA_ROOT:-$main}"
out="${1:-$data/runs/food-book-2026-10-29}"
params="$data/runs/lab/1029-041712-fork-bw-starve-fix-9fbc/tip/fork/1a240.params.toml"
mkdir -p "$out"
python3 "$here/runs.py" "$out"
(cd "$repo" && cargo run -q -j 4 --release -p cubarium-webmodel --example food_book -- \
    "params=$params" "runs=$out/runs.json" "out=$out")
node "$here/check.mjs" "$out"
node "$here/compare.mjs" "$out"
python3 "$here/yardsticks.py" "$out"
cp "$here/budget.js" "$out/budget.js"
echo "food book regenerated in $out"
