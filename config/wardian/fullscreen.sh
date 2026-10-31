#!/usr/bin/env bash
# Fullscreen the cubarium window once it appears (up to 60 s). Display mode's ExecStartPost.
set -u
if [ -z "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]; then
  HYPRLAND_INSTANCE_SIGNATURE=$(ls -t "/run/user/$(id -u)/hypr/" 2>/dev/null | head -1)
  export HYPRLAND_INSTANCE_SIGNATURE
fi
for _ in $(seq 120); do
  if hyprctl clients | grep -q '^Window .* -> cubarium'; then
    hyprctl dispatch focuswindow 'title:^cubarium' >/dev/null
    hyprctl dispatch fullscreen 0 >/dev/null
    exit 0
  fi
  sleep 0.5
done
echo "fullscreen.sh: no cubarium window after 60 s" >&2
