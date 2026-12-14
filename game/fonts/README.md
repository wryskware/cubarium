# UI fonts

The neon UI (`game/ui/neon/`) uses two fonts. The font files are never committed; `scripts/fetch-ui-fonts.sh` puts them here. The `.import` files are committed so the import settings travel with the repository.

| File | Font | Source | Import |
|---|---|---|---|
| `PixelifySans[wght].ttf` | Pixelify Sans (variable weight), OFL | https://github.com/google/fonts/tree/main/ofl/pixelifysans | antialiasing gray, hinting light |
| `gridlite-pe-vf-all.ttf` | Gridlite PE variable (the full font, v1.004), Rosetta Type | Wrysk's copy from their Adobe Fonts subscription (2026-12-07), put here by hand; `scripts/fetch-ui-fonts.sh` only reports whether it is present | antialiasing gray, hinting light (matches the browser mockups; none renders dimmer and blurrier), subpixel positioning off, no mipmaps, no MSDF |

Our own dot font, a trial beside Gridlite (2026-12-13):

| File | Font | Source | Import |
|---|---|---|---|
| `cubarium-dots.ttf` | Cubarium Dots (a working name): our own dot font with Gridlite's lattice, metrics and four axes | built by `scripts/install-dot-font.sh` from the glyph table `design/ui/dot-font/hand/glyphs.txt` (about 7 s) | none: `game/ui/neon/dot_font.gd` reads the file directly and sets Gridlite's import settings on it |

The game uses it only when the dev panel's "Dot font" row is set to Ours (stored in the settings file, `[view] dot_font`); otherwise, and wherever the file is missing, the dot text is Gridlite. After changing the table, run the script again and set the row to Gridlite and back to Ours.

Trial fonts for the chrome-dots comparison (2026-10-11, `game/tests/font_trial_shots.gd`). Nothing in the game uses them; `scripts/fetch-ui-fonts.sh` doesn't fetch them. The trial loads each file directly with gray antialiasing, hinting none and subpixel positioning off, so they need no `.import` file.

| File | Font | Source | Licence |
|---|---|---|---|
| `Doto[ROND,wght].ttf` | Doto (variable: ROND dot shape, wght dot size) | https://github.com/google/fonts/tree/main/ofl/doto (upstream https://github.com/oliverlalan/Doto) | OFL 1.1 (`OFL.txt` in both repos) |
| `Punctum[ROND,wght].ttf` | Punctum v1.000 (variable: ROND dot shape, wght dot size) | https://github.com/sundyme/punctum, `fonts/` | OFL 1.1 for the fonts (`OFL.txt`); the repo's MIT `LICENSE` covers only its site and tooling |
| `MatrixMonoScreen-Regular.ttf` | Matrix Mono Screen v1.800 (static, square dots) | https://github.com/FriedOrange/MatrixSans, release v1.800 zip, `fonts/ttf/` | OFL 1.1 (`OFL.txt`) |

Gridlite PE:
- The game needs a Rosetta Type licence before it ships (design/ui/design-language.md, "Gridlite licensing").
- Until 2026-12-07 the game used Rosetta's trial file (`GridlitePEVFTRIAL-All.ttf`, v1.007), which replaces 2, Q, X, q and x with a placeholder box. The full font has them.
- The full font's dot lattice sits half a cell right of the pen and above the baseline (the trial's sat on them); `game/ui/neon/gridlite.gd` `ORIGIN` and the theme fonts' `baseline_offset` are set for the full font.

After fetching, run `godot --headless --path game --import`.
