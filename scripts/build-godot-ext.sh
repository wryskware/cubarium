#!/usr/bin/env bash
# Build the Godot extension (crates/cubarium-godot) and put it where game/cubarium.gdextension
# points: game/bin/libcubarium_godot.{so,dylib}. Then register the extension with the project
# (game/.godot/extension_list.cfg), which the editor would otherwise write on first import,
# so `godot --headless --path game` loads it without ever opening the editor.
#
#   scripts/build-godot-ext.sh            # debug build
#   scripts/build-godot-ext.sh --release  # release build (what the ambient piece runs)
#   scripts/build-godot-ext.sh --lib PATH # install a library built elsewhere (scripts/app-ext-remote.py)
set -euo pipefail
cd "$(dirname "$0")/.."
profile=debug
args=()
prebuilt=
if [[ "${1:-}" == "--release" ]]; then
    profile=release
    args+=(--release)
elif [[ "${1:-}" == "--lib" ]]; then
    prebuilt="$(realpath "${2:?--lib needs a path}")"
    profile=prebuilt
fi
case "$(uname -s)" in
    Darwin) lib=libcubarium_godot.dylib ;;
    *) lib=libcubarium_godot.so ;;
esac
if [[ -n "$prebuilt" ]]; then
    built="$prebuilt"
else
    cargo build -p cubarium-godot "${args[@]}"
    built="${CARGO_TARGET_DIR:-target}/$profile/$lib"
fi
mkdir -p game/bin game/.godot
# Install by rename, never by copying over the old file. A running Godot maps
# game/bin/$lib; `cp` truncates that same inode and rewrites it, and the next page the
# process faults in from it is past the file's end for a moment, which is SIGBUS
# (2026-10-08: the app died founding candidates while an agent rebuilt the extension).
# A rename leaves the running process on the old inode and the next launch on the new one.
cp "$built" "game/bin/.$lib.new"
mv -f "game/bin/.$lib.new" "game/bin/$lib"
grep -qx 'res://cubarium.gdextension' game/.godot/extension_list.cfg 2>/dev/null \
    || echo 'res://cubarium.gdextension' >> game/.godot/extension_list.cfg
echo "built game/bin/$lib ($profile)"
# MODELS-WORLD: the colony's building models where the app reads them, when missing or stale.
scripts/make-building-models.sh \
    || echo "warning: the building models were not made (scripts/make-building-models.sh); buildings keep today's picture" >&2
# Import once, headless (no window), so Godot's global class cache knows `class_name` types
# such as WorldView on a project the editor has never opened.
godot_bin="${GODOT_BIN:-$(command -v godot || command -v godot4 || true)}"
if [[ -n "$godot_bin" ]]; then
    "$godot_bin" --headless --path game --import >/dev/null 2>&1 \
        && echo "imported game/ (class cache)" \
        || echo "warning: headless import of game/ failed; run: $godot_bin --headless --path game --import" >&2
fi
