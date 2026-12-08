---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Saves and the app

Wrysk's direction for saving and loading, quitting, and the Map Editor's behaviour, moved from
`design/archive/direction-2026-12-08.md`. Each is a direct call of Wrysk's; none is recorded in the ledger. How the save is
re-founded when a layer cannot be read: `design/save-refound-plan-2026-12-08.md`.

## Saving and loading

- **Exact save-and-load is worth its size.** A world saved and loaded mid-run steps exactly as the one never
  saved. That includes the animals' water map and cue fields, at about 3.6 MB on a World 5 save: "exact
  save-and-load is worth it".
- **No code supports two save versions across a change of units.** Across the `1 org = 1 kg dry` unit change,
  the code does not carry both versions: established test worlds are regenerated, or converted by a disposable
  one-off migration only where a grown test save must be forked, never maintained in the game.
- **No loaders for stale worlds** (Wrysk marks this important: a pillar until much later, when there is a real
  cutoff). No code is kept for older world versions: "i do not want or ever need in-game loaders for stale world
  versions." A one-off conversion is fine only as a cheap, disposable script; the clock changes of
  that time found new worlds.
- **Settings take new defaults.** A save that holds a retired default takes the setting's new default, and maps
  made in the Map Editor do the same.
- **Each save keeps its own picture**, shown behind loading, and maybe behind Continue: `design/ui/design-language.md`, "The
  save's own picture".

## Quitting

- **Quit stays instant.** A quit writes no thumbnail, so Continue shows the last autosave's picture.

## The Map Editor

- **A removed plant or animal vanishes at once**, from the picture and from picking, even while the world is
  paused.
- The prompt before unsaved edits are dropped: `design/ui/design-language.md`, the map editor.
