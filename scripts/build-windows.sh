#!/usr/bin/env bash
# Build a standalone Windows (x86_64) copy of the Godot app, cross-compiled from Linux.
#
#   scripts/build-windows.sh [OUT_DIR]     # default /build/cubarium-windows
#
# Produces OUT_DIR/Cubarium/{game/Cubarium.exe,.pck,cubarium_godot.dll, config/, assets/}
# and OUT_DIR/Cubarium-windows.zip. The app reads config/ and assets/ from the folder above
# its executable (`res://..`), as it reads the repo root from game/ here.
#
# Needs: rustup target x86_64-pc-windows-gnu, mingw-w64-gcc, and Godot's 4.7.2 Windows
# export templates in ~/.local/share/godot/export_templates/4.7.2.stable/
# (windows_release_x86_64.exe, version.txt) from the official _export_templates.tpz.
#
# Windows has no FRAME-HANDOFF (it shares memory through Unix fds): frames reach Godot as bytes.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-/build/cubarium-windows}"
triple=x86_64-pc-windows-gnu
target="${CARGO_TARGET_DIR:-target}"
godot_bin="${GODOT_BIN:-$(command -v godot || command -v godot4)}"

cargo build -p cubarium-godot --release --target "$triple"
mkdir -p game/bin
# Stripped: the release profile keeps debug info (~600 MB with it, ~75 MB without).
x86_64-w64-mingw32-strip -o game/bin/.cubarium_godot.dll.new "$target/$triple/release/cubarium_godot.dll"
mv -f game/bin/.cubarium_godot.dll.new game/bin/cubarium_godot.dll

rm -rf "$out/Cubarium" "$out/Cubarium-windows.zip"
mkdir -p "$out/Cubarium/game"
"$godot_bin" --headless --path game --export-release "Windows Desktop" "$out/Cubarium/game/Cubarium.exe"
git ls-files config assets | rsync -a --files-from=- ./ "$out/Cubarium/"
(cd "$out" && zip -qr9 Cubarium-windows.zip Cubarium)
echo "built $out/Cubarium-windows.zip"
