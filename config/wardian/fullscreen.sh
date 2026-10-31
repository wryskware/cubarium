#!/usr/bin/env bash
# Fullscreen the cubarium window once it appears (up to 60 s). Display mode's ExecStartPost.
# Hyprland 0.57 with a Lua config takes Lua dispatches; the window is picked by address
# (it has no class, and "title:" selectors need a full-match regex).
set -u
if [ -z "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]; then
  HYPRLAND_INSTANCE_SIGNATURE=$(ls -t "/run/user/$(id -u)/hypr/" 2>/dev/null | head -1)
  export HYPRLAND_INSTANCE_SIGNATURE
fi
for _ in $(seq 120); do
  addr=$(hyprctl clients | awk '/^Window .* -> cubarium/{print $2; exit}')
  if [ -n "$addr" ]; then
    hyprctl dispatch "hl.dsp.focus({ window = \"address:0x$addr\" })" >/dev/null
    hyprctl dispatch 'hl.dsp.window.fullscreen({ action = "set" })' >/dev/null
    exit 0
  fi
  sleep 0.5
done
echo "fullscreen.sh: no cubarium window after 60 s" >&2
