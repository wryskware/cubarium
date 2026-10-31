#!/usr/bin/env bash
# Install wardian's cubarium pieces from the checkout $1: the app's Godot extension
# (release, plus the headless import), the display-mode unit (its
# enabled state is left as it is: see cubarium-autostart), the two commands and the
# launcher entry. Run on wardian by scripts/deploy.sh (INSTALL in config/hosts/wardian.env).
set -eu
repo=$(cd -- "${1:?usage: install.sh <checkout>}" && pwd)
src=$repo/config/wardian
# The UI fonts are never committed (game/fonts/README.md), so git archive never ships them:
# copy them once from the desktop (rsync -a game/fonts/ wardian.local:cubarium/game/fonts/).
for f in 'GridlitePEVFTRIAL-All.ttf' 'PixelifySans[wght].ttf'; do
  [ -s "$repo/game/fonts/$f" ] || echo "!! missing game/fonts/$f: the app will start black" >&2
done
(cd "$repo" && export PATH=$HOME/.cargo/bin:$PATH && scripts/build-godot-ext.sh --release)
install -Dm644 "$src/cubarium.service" "$HOME/.config/systemd/user/cubarium.service"
systemctl --user daemon-reload
install -Dm755 "$src/cubarium-window" "$HOME/.local/bin/cubarium-window"
install -Dm755 "$src/cubarium-autostart" "$HOME/.local/bin/cubarium-autostart"
mkdir -p "$HOME/.local/share/applications"
sed "s|@HOME@|$HOME|g" "$src/cubarium.desktop" > "$HOME/.local/share/applications/cubarium.desktop"
echo "installed: cubarium.service ($(systemctl --user is-enabled cubarium.service 2>/dev/null || true)), cubarium-window, cubarium-autostart, launcher entry"
