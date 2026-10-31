#!/usr/bin/env bash
# Install wardian's cubarium pieces from the checkout $1: the display-mode unit (its
# enabled state is left as it is: see cubarium-autostart), the two commands and the
# launcher entry. Run on wardian by scripts/deploy.sh (INSTALL in config/hosts/wardian.env).
set -eu
repo=$(cd -- "${1:?usage: install.sh <checkout>}" && pwd)
src=$repo/config/wardian
install -Dm644 "$src/cubarium.service" "$HOME/.config/systemd/user/cubarium.service"
systemctl --user daemon-reload
install -Dm755 "$src/cubarium-window" "$HOME/.local/bin/cubarium-window"
install -Dm755 "$src/cubarium-autostart" "$HOME/.local/bin/cubarium-autostart"
chmod 755 "$src/fullscreen.sh"
mkdir -p "$HOME/.local/share/applications"
sed "s|@HOME@|$HOME|g" "$src/cubarium.desktop" > "$HOME/.local/share/applications/cubarium.desktop"
echo "installed: cubarium.service ($(systemctl --user is-enabled cubarium.service 2>/dev/null || true)), cubarium-window, cubarium-autostart, launcher entry"
