#!/usr/bin/env bash
# GPT-image lane through the Codex CLI (no API key; uses Codex's built-in image_generation).
# Usage: gpt_image.sh <run-dir> <count> <prompt-file> [--edit <reference.png>...]
# Writes <run-dir>/NNNN.png and <run-dir>/codex-last.md. Reasoning high.
# Model: the newest release of the Sol family, read from Codex's own catalog
# (~/.codex/models_cache.json), the same source and rule codex-lane's dispatch uses, so a new
# release is picked up with no edit here (Wrysk, 2026-12-04). GPT_IMAGE_MODEL overrides it with
# another family (astra, terra) or a full slug (gpt-6.2-sol).
set -euo pipefail
run="$1"; n="$2"; pf="$3"; shift 3
mkdir -p "$run"
imgs=()
if [ "${1:-}" = "--edit" ]; then shift; for r in "$@"; do imgs+=(-i "$r"); done; fi
model="$(python3 -I - "${GPT_IMAGE_MODEL:-sol}" <<'PY'
import json, os, re, sys
want = sys.argv[1]
if "-" in want:
    print(want); sys.exit()
try:
    models = json.load(open(os.path.expanduser("~/.codex/models_cache.json"))).get("models", [])
except (OSError, ValueError):
    models = []
best = None
for m in models:
    hit = re.fullmatch(r"gpt-(\d+(?:\.\d+)*)-([a-z]+)", m.get("slug", ""))
    if not hit or hit.group(2) != want or m.get("visibility") == "hide":
        continue
    version = [int(x) for x in hit.group(1).split(".")]
    if best is None or version > best[0]:
        best = (version, m["slug"])
if best is None:
    sys.exit(f"gpt_image.sh: no Codex model family '{want}' in ~/.codex/models_cache.json; "
             "set GPT_IMAGE_MODEL to a full slug, or run codex once to refresh the catalog")
print(best[1])
PY
)"
echo "gpt_image.sh: model $model" >&2
task="You are an image-generation operator. Use your image_generation tool.
Generate $n image(s) from the prompt below. Save every result as a PNG into the directory
$(realpath "$run") named 0001.png, 0002.png, ... (continue numbering after any existing files).
Do not edit any other file. Do not add text, labels or captions to the images. If reference
images were attached, treat them as the design to keep consistent, not as a style to copy.
After saving, print one line per file: <filename> | <size> | <one-sentence description>.

PROMPT:
$(cat "$pf")"
codex exec -m "$model" -c model_reasoning_effort=high -c 'features.image_generation=true' \
  --sandbox workspace-write -C "$(realpath "$run")" --skip-git-repo-check \
  "${imgs[@]}" -o "$run/codex-last.md" "$task"
