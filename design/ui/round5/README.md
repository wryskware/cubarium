# UI round 5: the whole UI in one language (options for Wrysk)

Exploration only. Nothing here is decided. Every look is Wrysk's call. The page shows labelled options
and keeps every decided part (D-0006, `design/ui/design-language.md`) exactly as decided.

- Page: `index.html`. It has a sticky bar to jump between screens and to switch options. Frames are
  scaled to fit; click a frame to see it at 1:1. `#shot=<id>&tool=a|b|c&mark=a|b|c` renders one
  screen at 1:1.
- Screenshots: `art/gen/runs/ui-round5-2026-10-26/shots/<screen>-<option>.png` (not in git) (headless Chromium, 1920 × 1080).
- Assets: `assets/`.
  - `world-locked.jpg`: the locked orthographic capture, 2026-10-25.
  - `cyber-standin.jpg`: that capture edge-detected and darkened, as a stand-in for the plan view.
    It is not a look.
  - `loading-decided.jpg` and `map-editor-current.jpg`: real captures.
  - The page also reuses `../round1/assets/` and `../map-editor/assets/map-512.png`.
- Placeholders carry dashed `placeholder:` tags (switch in the bar). The 9 × 9 tool glyphs are drawn
  for the mockup.

## Shared switches (they apply on every screen that uses the part)

| Part | Kept | Option A | Option B | Option C |
|---|---|---|---|---|
| Tool button (new) | — | Chip with a keycap (as the map editor's chips today) | Square tile, large pixel glyph over its name, small key in the corner | List row with a glyph and a keycap; selected uses the selected-row look |
| Blocked / refused mark (new) | — | Hot pink X (hot is also selection) | A new red token, #FF4F6E | Warm "!" (warm is also Paused and warnings) |

## Per screen

| Screen | Kept (decided or as built) | Options |
|---|---|---|
| 0 Shared parts | Panel, buttons, tabs, keycaps, list rows, chips, round 4 controls, cards, notice, Paused badge | New parts, proposed: tool button, pinned tag, priority dots (5 squares; amber = pending), world marks, hover line, a corner-bracket "instrument" frame |
| 1 Main screen | The hub as built (startup form: Continue, Load, New world, Map editor, Settings, Quit); New world (round 4); the Load page's save rows | A as built, centred. B: the hub plus a worlds-and-maps list beside it. C: a large title on the world, the buttons in a tab-bar box, and a card for what Continue opens |
| 2 Loading | The real capture, unchanged ("looks great") | none |
| 3 Pause hub, tabbed page | The hub, the tab strip and clock, Field guide (round 3), and Settings (round 4 controls with today's settings) | Populations is not designed yet. A: list + a tall count chart + births and deaths. B: a card per species with a big number and bars. C: one chart of every species in its own colour |
| 4 Summon | As built: title, hot rule, two selectable rows, Back and Summon | none |
| 5 Colony HUD | The content, words and states of today's HUD. Build and Beacon now open the plan view; Hunter's rack and Latrine move there | A Edge strips: today's places, in decided panels. B Bottom dock: tools, colonists and time in one dithered dock. C Instrument corners: corner-bracket frames, as in the plan view's option C |
| 6 Plan view | Wrysk's picks: amber = pending, white = highlighted, tags pinned with brackets, drone arcs, corner telemetry. The view's own look is a stand-in | A Side panel: a decided dithered panel on the left. B Bottom bar: layout D carried over from the map editor. C Cyber-native: translucent bracket frames, with the settings under the telemetry. Each is shown in three states: building, placing a beacon, and the orders overview |
| 7 Map editor | Layout D: bottom bar and tabbed panel | A: today's real capture. B: D in the shared parts (dithered bar, shared tool buttons, warnings as a warm notice row, the books as fact rows with a big number, dev lines out). C: floating tab-bar pieces, a narrower panel, and Tab folds the panel |

The plan view's controls are a proposal for how its functions are laid out. Tab, or the HUD's
Plan view, Build and Beacon buttons, opens it. Leave plan view, Tab or Esc closes it. It has three
tabs: Build, Beacons and Orders.
- Build holds the buildings 1–5 (Workbench locked until crafting) and the plan pieces by letter.
  A material arrow (soil, timber, stone, packed earth) and the priority dots go with them.
- A beacon has a job (fell, gather or hunt), a radius, an Until, a crew size and priority dots. These
  come from `beacons.rs`.
