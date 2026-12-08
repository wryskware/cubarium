---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# The interface in play

Wrysk's calls on how the game is played through the interface: the top bar, the weather readout, picking and
the camera, moved from `design/direction.md`. Each is a leaning unless it says otherwise. The look of the
app's screens is D-0006, in `design/ui/design-language.md`.

- **A top bar shows with every world** (a leaning, Wrysk 2026-12-07), at the top right, whether or not the world
  has colonists (the colony HUD, which holds the clock, shows only with colonists). It holds the sim speed
  controls, the time of day, and other facts such as the season, to the extent the game has them. The speeds are
  1x, 2x and 3x (Wrysk's pick). Until the colony has sensed them (see below), the player's bar shows the day, the
  time and the speed; the season and weather sit behind the dev switch. The wording, the icons and which facts sit in the bar
  are still Wrysk's to pick.
- **The dev panel shows the sim's tick speed and its ms** (the same leaning). A dev setting probably shows the
  full season and weather, in place of the limited information the colony has sensed.
- **The weather and the season are earned by the colony** (a leaning, Wrysk 2026-12-01). The UI should probably
  show the season, though maybe not until the colonists have built a weather beacon. The readout could start as
  plain felt words ("warm" "cold" "downpour" "drizzle") and grow more detailed (temperature in °C, rain rate)
  once they build beacons. The season cannot be shown until they have done more research into it. Open: where
  the cutoff for detail sits, and what research reveals the season. No read-out says when the dry season is
  coming: `design/colony.md`, "The dry season's coming has no read-out".
- **A click on grass, moss or a building picks the ground under it** (Wrysk, 2026-12-07). Naming the cover plant
  itself may follow later as separate work.
- **The camera** (Wrysk, 2026-12-01 and 12-02, after playing).
  - Panning: "panning should feel 1:1 with the mouse movement at all zoom levels", by drag and by the movement
    keys. The movement keys' panning needs no other adjustment.
  - The orbit (free) camera is always the world default. The fixed camera is a setting, not a key: the checkbox
    "Lock the view", perhaps with a note that it is for ambient mode. The settings' other checkbox words: "Show the zoom
    scope", "Use fine models".
  - The camera's focus is kept on the ground, so the wheel zooms toward what is seen.
  - A wrapping world opens on a closer view, so the opening view does not show the world twice.
  - The camera should not pass into solid ground; passing into water is fine.
  - Zoom and orbit should agree about how near the ground the camera can get, and what the camera is anchored to
    should be easy to read. How is open.
  - The anchor: no marker. The pointer was to become an orbit or zoom glyph while a gesture runs; after playing
    it, Wrysk ruled the cursor glyphs go (2026-12-05: "get rid of the cursor glyphs. they look stupid").
  - Orbit drag left and right was inverted and confusing; its direction is flipped (be8e87b1b).

## Pointers to direction that lives elsewhere

- How the dry season arrives (not announced; rain thins into it, and whether its length is shown once it is
  plainly under way is not settled): `design/direction.md`, "The dry season is not announced; rain thins into
  it, on three time scales" (to move to `design/weather-and-year.md`).
- How far the camera tilts up (to the world's horizon and a little past it, so the sky shows in normal play):
  `design/direction.md`, "Showing a year pass" (to move to `design/weather-and-year.md`).
