---
design_status: decided
decision_refs: [D-0006]
last_reviewed: 2026-12-08
---

# Game UI design language

Wrysk's picks from UI rounds 1–3 (2026-10-08/09), for the Godot app's menus: the field guide, populations, world and settings. The normal cube display stays free of UI.

Recorded as D-0006, a living direction: when Wrysk changes something, update this page. The mockups are `round1/`, `round2/` and `round3/index.html`. `round2/godot/` draws the type in Godot.

D-0006 decides the look. The layout picks and the calls on play (from round 5 on, and "In play" below) are
Wrysk's direction moved from `design/direction.md`: each keeps the strength Wrysk gave it, and a leaning is
called one.

## Direction

The direction is **pixel Neon diorama**. In his words: "something around pixel neon diorama lands best for me". He ruled out hybrid pixel/smooth.

The UI is a 1920×1080 layout drawn at native pixels, with no stretch. On a 1440p screen it sits centred. The window opens at 1920×1080, clamped to a smaller screen's usable area (his 2560×720 display: 1920×720). A window smaller than 1920×1080 shrinks the whole UI, and there Gridlite text draws solid: each dot zone and the letters fill their cells flat at the dotted version's light per area (Wrysk, 2026-10-11: "when we scale, we default back to solid").

The whole interface, the map editor included, is designed together, so that every screen keeps one design
language. The round with every screen in it is `design/ui/round5/index.html`.

## Type

There are three roles.

| Role | Font | Setting | Sizes |
|---|---|---|---|
| Title | Gridlite PE variable (Rosetta Type) | `'wght' 700, 'BACK' 90, 'RECT' 120, 'ELSH' 3.5` | 91 px name (13 px grid ×7), 52 px big numbers (×4) |
| Chrome (tabs, labels, clock, keycaps) | Gridlite PE variable | `'wght' 691, 'BACK' 135, 'RECT' 71, 'ELSH' 2.65` | 26 px (×2), upper case, 2 px letter spacing; keycaps as typed, no spacing |
| Text (lists, field note, facts, chips) | Pixelify Sans | weight 400 | 23 px field note, 21 px lists and facts, 18 px chips and small text |

The title has an offset shadow one title pixel deep: 7 px, #5A1D9D.

Titles carry **one space on each side**, so Gridlite's unlit dot field runs one letter past each end. Wrysk, 2026-10-09: "yes space. definitely." In Godot this is the `NeonTitle` label (`game/ui/neon/neon_title.gd`): set its `title`, and its `pad` adds the spaces.

**Gridlite's axes.** All four are continuous.

| Axis | Range | What it controls |
|---|---|---|
| `wght` | 1–900 | Size of the lit dots |
| `BACK` | 1–900 | Unlit dots behind each letter |
| `RECT` | 1–900 | Unlit dots across the whole line |
| `ELSH` | 1–4 | Dot shape: 1 rows, 2 columns, 3 squares, 4 rounds |

The grid is 400 units at 5200 upm, so 13 px per dot at 1×. Capitals are 7 dots tall.

**Gridlite licensing.**
- The game needs a Rosetta licence before it ships. Wrysk is fine with the roughly €90 cost.
- The Standard licence covers "App Projects", priced by app users, but doesn't name games, so confirm with Rosetta.
- The trial is licensed for testing only. It also replaces 2, Q, X, q and x with a placeholder box.
- Since 2026-12-07 the game uses the full variable font from Wrysk's Adobe Fonts subscription (`game/fonts/gridlite-pe-vf-all.ttf`, never committed) in place of the trial.
- The Adobe web kit has no minus sign. The bought font has one.

**Pixelify.** It is under the OFL. Its 5 reads like an S. Wrysk's call: "i kinda still want pixelify at 23px.. maybe revise later if it ends up being too distracting".

**Font files.** No font files go into git; `round2/fonts/fonts.json` lists where each one comes from.

## Colour

The palette is round 1's, and it hasn't been reviewed on its own.

| Token | Value | Use |
|---|---|---|
| ink | #F7F0FF | titles, values |
| ink2 | #DCD1F7 | body text, counts |
| accent | #42C5F8 | focus, live numbers, charts |
| hot | #F25BDB | selection, rules, kicker line |
| warm | #FDA243 | paused / warnings |
| bad | #FF4F6E | blocked and refused, nothing else (Wrysk, 2026-11-23) |
| labels | #A595D8 | fact and section labels |
| tabs | #E6DEFF on rgba(11,5,37,.88) | menu tabs |
| line | rgba(176,55,196,.32) | inner boxes, dividers |
| panel | #C23FD3 | main panel edge |

Wrysk chose brighter tabs only; labels keep the round 1 lavender. Gridlite's 2 px chrome dots show at about 60–80 % of their set colour, so its real contrast is lower than these values suggest.

## Panels

- **Border:** a notched 3 px line with its corners cut. The main panel uses `panel` with a 48 px soft glow, rgba(176,55,196,.30). Inner boxes (plate, live count, search, tab bar) use `line`.
- **Fill:** dithered bands.
  - Five steps, #2A1470, #24115F, #1D0D50, #160A41 and #100632, change at 18, 36, 56 and 76 % of the height.
  - Each edge is blended across ±15 px with a 4×4 Bayer ordered dither in 3 px cells.
- **Behind panels:** the world shows through a 6 px checker scrim: rgba(7,4,26,.88) and .62 in 3 px squares.

## Controls: lit dots

Gridlite's negative setting, `'wght' 1, 'BACK' 700, 'RECT' 700`, lights the dot plate and cuts the letters out.

- **Selected tab:** negative label in hot, with one space of plate on each side. Unselected tabs are plain chrome.
- **Main button:** negative label in #FFD6F6, with no frame.
- **Pressed:**
  - The main button's label switches to a bright plate, `'wght' 900, 'BACK' 240, 'RECT' 240`.
  - Both buttons drop 3 px.
- **Second button:** chrome label with a visible unlit plate, `'BACK' 320, 'RECT' 220`, inside a faint notched ring.
- **Disabled:** 40 % opacity.
- **Selected list row:** 2 px pink dots on a 4 px grid, rgba(242,91,219,.32), with a 6 px hot bar at the left.
- **Chips:** a faint dot plate; selected chips get a brighter plate and white text.
- **Keycaps:** negative labels.

## Settings controls (round 4)

Wrysk's picks, 2026-10-09: "Arrows, Dot Slider, Checkbox", and the dot row for progress ("dot row is honestly cleaner, and it matches the dot slider"). The mockup is `round4/index.html`.

- **Choice from a list: arrows.**
  - The value sits centred in an inner box (52–60 px tall), with 3×5 pixel chevrons at 4× on each side. They are labels-coloured, or cyan when focused.
  - Left and right step through the options; a click on an arrow steps too.
  - Under the value is a row of 6 px pips, one per option, with the current one in hot.
- **Steps: dot slider.**
  - A track of 6 px square dots on a 9 px pitch, lit cyan up to the handle and rgba(165,149,216,.25) beyond it.
  - The handle is a 12 × 36 px plate of #FFD6F6 dots on a 3 px grid, inside a 3 px hot ring.
  - Stop names sit under the track in chrome; the current one is in ink.
  - Two-stop choices (Smooth / Stepped) use it too.
- **On/off: checkbox.**
  - A 33 px notched box. Off is the line colour, empty.
  - On is a hot ring filled with the selected-chip dot plate, with a white pixel tick.
  - Its text sits beside it in body text. Focus glows around the box and the text.
- **Progress: dot row.**
  - The same 6 px dots on a 9 px pitch as the slider track: done in cyan, the newest dot white, the rest unlit.
  - The percentage sits to the right in chrome.
  - The small version, for terrain cards, uses 3 px dots on a 6 px pitch.
- **Disabled** is 40 %, as elsewhere.

## Focus: glow

A 3 px notched cyan line sits 6 px outside the focused thing, with an 18 px cyan glow, rgba(66,197,248,.55).

## Layout notes

- **The pause menu and the tabbed page.**
  - The pause menu stays as its own hub. Wrysk, 2026-10-09: "i think hybrid is probably better. the pause menu should be different. it has shortcuts and 'quit'. probably add other stuff there eventually too.."
  - The pause menu holds Resume, Save, Load, New world and Quit, plus shortcuts to the tabs (Field guide, Settings) and Dev metrics.
  - The tabbed page holds Field guide, Populations and Settings. G or Y opens it on Field guide.
  - The tabbed page never pauses the world; only the pause menu does. Wrysk: "field guide doesnt pause the world".
    - From a pause-menu shortcut, the world runs while the page is open, unless the player paused it with Select or P.
    - Back in the pause menu, it's paused again.

- **The loading screen is a neon panel over the dimmed world**, and the menu goes away while it shows (Wrysk,
  2026-10-09). The world behind it is the save being opened: its own picture (see "The save's own picture"
  below).

- **The save's own picture.** The picture of the save being opened is the background of the loading screen, and
  of the main screen when Continue is offered (Wrysk, 2026-12-07). The 320×160 thumbnail is too small for a full
  screen, so each save also keeps a larger picture. It stays modest in bytes, since it lives in players' cloud
  saves, and is scaled up smoothly for display.

- **The plan view uses cyber-native frames.** Wrysk, 2026-11-23, on round 5's three plan view layouts (side panel,
  bottom bar, cyber-native frames): "yeah i really like the cyber-frames".
  - Translucent bracket frames, no dithered panels in this view: the tabs (Build, Beacons, Orders) along the top, the
    tool list in a frame on the left, the picked tool's settings in a frame on the right under the telemetry.
  - Mockup: `design/ui/round5/index.html`, plan view option C; all three side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/cyber-layout-abc.png` (not in git).
  - Open, not yet asked: the scanner corner (a minimap or scan readout, not designed).
  - Built 2026-11-26 (`game/ui/colony/plan_view.tscn`). Tab, or the HUD's Plan view, Build (1) and Beacon (2)
    rows, opens it; Tab or Esc leaves. Keys inside, a working choice and not Wrysk's pick: Build 1–5 for the
    buildings and 6–0 for the plan pieces, Beacons 1–3 for the jobs. The mockup's letter keys clashed with the
    camera (W, D) and the field guide (G).
  - The picture behind the frames is the render core's plan mode. Wrysk, 2026-11-26, on its three treatments
    (captures in `art/gen/runs/cyber-render-2026-11-26/`, not in git): "i like C with but with a bit more of the
    shading from B" = the dark solid forms, with some of the volumetric treatment's shading: 50 % as a working
    value ("i like 50%"), to be tuned once seen in game ("somewhere between 25 and 50 might be a better final value").
    Record: `design/art-direction/cyber-model.md`.
- **Bracket frames sit on an 82 % dark backing.** Wrysk, 2026-11-23, on round 5's three backing values (A 66 % as
  the mockup had it, B 82 %, C 94 % near solid): "B".
  - Every bracket frame in the plan view and the colony HUD: an 82 % wash of the frame dark (rgba(5,3,20,.82)); the
    dim frames 80 %. The terrain still shows as a tint behind a frame, and text over bright or busy ground reads.
  - Mockup: `design/ui/round5/index.html`, frame backing B (now its default); the three values side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/backing-f.png` (not in git).

- **The colony HUD is the rail layout, in cyber frames** (a leaning). Wrysk, 2026-11-23, on round 5's second HUD round (D cyber
  dock, E calm corners, F rail): "i think i prefer F". Earlier the same day: "im leaning towards the cyber look but
  like its definitely a little too busy", and "i dont love the colonist chips; i think a table format like in C is
  better, particularly because it can then be scrollable or even later sorted by various things".
  - At rest: the tools frame top left, the clock top right, a narrow rail down the right with every colonist's id,
    job and trouble mark, and the AI log as one line at the bottom right.
  - Picking a colonist slides the rail out to the full table (id, doing, hunger, rest, fear, mark). The animal
    panel and order card show only while something is picked; the log opens to its last lines on demand.
  - Mockup: `design/ui/round5/index.html`, HUD option F; sheets `art/gen/runs/ui-round5-2026-10-26/sheets/
    hud-def-rest.png` and `hud-def-busy.png` (not in git).
  - Open: sorting the table (a proposal on the mockup), the keys that open the log and the rail, the size of the
    need dots at 1080p, and how the rail scrolls past about 18 colonists.

- **Bracket frames sit outside the box.** Wrysk, 2026-11-25: "B looks better to me. i think the purple ui blends
  too much into the landscape". On the HUD and the plan view the corner brackets are drawn 6 px outside the box
  (3 px lines, 18 px long; 14 px and dimmer on the dim frames), and the backing stays the 82 % dark one, not the
  map editor's purple.
  - Neighbouring frames need about 30 px between them so their brackets don't touch.
  - Mockup: `design/ui/round5/index.html`, the "Bracket position" switch (A on the corners, B this, C on purple);
    side by side in `art/gen/runs/ui-round5-2026-10-26/sheets/brackets-outside-closeup.png` and
    `brackets-outside.png` (not in git).
- **The Colonists page is a table with a detail panel.** Wrysk, 2026-11-23, on round 5's three Colonists page
  layouts (A table + detail, B rows open in place, C roster cards): "i think A is best". The page answers Wrysk's
  earlier "probably going to need to have a Colonists page/manu somewhere anyway to manage them outside of just
  getting a quick status view".
  - Left: the full colonist table (id, doing, order, carrying, hunger, rest, fear, status), scrolling under a fixed
    header. Right: the picked colonist's panel: order and progress, carrying, needs, last latrine visit, its lines
    from the AI log, and Follow.
  - Mockup: `design/ui/round5/index.html`, Colonists page option A; all three side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/colonists-abc.png` (not in git).
  - Not in the game, and still proposals on the mockup: sorting by a column, temperament, Rename and Priorities.
  - Its home is a fourth tab, Colonists, in the tabbed page (Field guide, Populations, Colonists, Settings), plus a
    shortcut: the HUD rail's header or a key opens the tabbed page straight onto it with the picked colonist
    selected. Wrysk, 2026-11-23, on tab only / own screen from the HUD / tab plus shortcut: "C works". The key is
    not chosen.

- **The Populations tab is a table with a detail panel.** Wrysk, 2026-11-25/26. On round 5's first three
  proposals: "A is good, except that its probably important to also keep a view where you can see all the
  populations at once. i dont liek C because the scales differ. cards arent great either if we start having more
  species. but something more like B with a detail view when clicking the card could be good". Then, from D rows
  with the detail beside them, E small cards that open the detail, and F small cards with the detail beside them:
  "D".
  - Left: every species as a row under a fixed header, grouped Animals then Plants: colour mark, name, count
    now, change over the span, and a small bar chart on that species' own scale. The span (6 h, 1 day, 10 days)
    is set once for the page. The list scrolls.
  - Right: the picked species' detail: its role and name, the count large with adults and juveniles, a tall count
    chart over the span, born today, died today with causes, what it eats most and what eats it.
  - No chart puts several species on one scale.
  - Proposals, not in the game: sorting by a column.
  - Mockup: `design/ui/round5/index.html`, Populations D; side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/populations-def.png` (D, E, F) and `populations-abc.png` (not in
    git).

- **The main screen is the title on the world.** Wrysk, 2026-11-26, on round 5's three main screens (A the hub
  centred as built, B the hub with a worlds list, C the title on the world): "yeah C looks good".
  - The world shows undimmed. A large title sits over it at the top left, the hub's buttons (Continue, Load, New
    world, Map editor, Settings, Quit) are in a dark box under it, and a card at the bottom right shows the save
    that Continue opens: its picture, name, day, colonists and when it was saved.
  - The world behind it is the save Continue opens (see "The save's own picture" above): the save's
    `backdrop.webp`, else its thumbnail, else the stand-in `ui/neon/art/world.png`. The loading screen shows the
    save being opened the same way behind its scrim.
  - Open: the line under the title (the mockup's is a placeholder), and what the card shows with no save.
  - Mockup: `design/ui/round5/index.html`, main screen C; side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/title-abc.png` (not in git).

- **A tool button is a list row with a keycap.** Wrysk, 2026-11-23, on round 5's three tool buttons (A chip + key,
  B glyph tile, C list row): "i like C the most too i think. B is great but C keeps the shortcut keys more readable
  which i think is more important for a game like this, especially if we implement controller use".
  - A row holds a glyph, the tool's name and its key in a keycap at the right. The selected tool uses the
    selected-row look (the hot bar at the left and the dithered row). A locked tool is dimmed and has no keycap.
  - Used for the HUD's tools (Brush, Plan view, Build, Beacon) and the plan view's buildings and plan pieces.
  - The readable key is the reason for the pick: keep the keycap at full size wherever a tool is listed, and leave
    room for a controller prompt in the same place.
  - Mockup: `design/ui/round5/index.html`, tool buttons C (now its default); the three side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/tools-abc-closeup.png` and `tools-abc.png` (not in git).

- **Blocked and refused are a red X.** Wrysk, 2026-11-23, on round 5's three marks (A hot pink X, B a new red X,
  C warm "!"): "B".
  - The red is a new token, bad, #FF4F6E, used only for these two states: a plan that can't be built (its outline,
    its X and the word on its tag) and a colonist who won't take an order (the X in the table and rail, and the
    mark over the colonist in the world).
  - Hot stays selection and warm stays Paused, warnings and pending plans, so neither can be read as "this can't
    happen".
  - Mockup: `design/ui/round5/index.html`, blocked mark B (now its default); the three side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/marks-abc-closeup.png` and `marks-abc.png` (not in git).

- **The map editor is floating pieces with a folding panel.** Wrysk, 2026-11-23, on round 5's three map editor looks
  (A as today, B the bottom bar in the shared parts, C floating pieces): "sure do C. probably should use consistent
  UI motifs though".
  - The full-width bottom bar becomes two boxes at the bottom left: the stage with its tools (list rows with
    keycaps), and the brush size with Undo and Redo. The tabbed panel at the top right is narrower. Tab folds the
    panel, and a box at the bottom right keeps the warning count while it is folded.
  - The panel shows the state chips, the warning as one warm notice row, Rebuild / Add water, Pause and speed, and
    the world's water as one big number. The books and dev lines leave the panel (dev numbers go to the dev menu).
  - Consistent motifs ("probably should", a leaning): option D in the mockup draws the same layout in the bracket
    frames of the HUD and the plan view. On C against D Wrysk said "theres elements of both that are nice. idk tbh.
    like id do something in between maybe?", so the frame style of these pieces is open. Three in-between options
    are in the mockup: E dithered fill with corner brackets, F the panel as C and the small boxes as D, G bracket
    frames on a purple backing.
  - On those (2026-11-24): "i feel like theyre all missing something, or a little off. not sure i love the
    brackets. maybe they need to be offset like fully outer borders?" Three more options draw the frame outside the
    box with a 6 px gap, on G's purple backing: H corner brackets only, I a full line, J a dim full line with
    bright corners.
  - Frame style (Wrysk, 2026-11-24, "i think i prefer H"): the corner brackets sit outside the box with a 6 px
    gap (3 px lines, 18 px long, cyan), on a purple backing (rgba(29,13,80,.86)), and the tab strip is inside
    the panel. Neighbouring frames need about 30 px between them so their brackets don't touch.
  - Backing (Wrysk, 2026-11-25, "yeah K i guess. now H looks a bit better cuz the haze but maybe lets keep it
    consistent"): the 82 % dark backing of the HUD and the plan view replaces H's purple one, so the three
    screens share one frame and one backing (see "Bracket frames sit outside the box" above). Wrysk noted that
    the purple looked a bit better over this hazy scene; consistency decided it. Mockup option K; side by side
    in `sheets/mapeditor-backing-closeup.png` and `sheets/mapeditor-backing.png`.
  - Mockup: `design/ui/round5/index.html`, map editor C to J; side by side in
    `art/gen/runs/ui-round5-2026-10-26/sheets/mapeditor-outside-closeup.png` and `mapeditor-outside.png` (C, G, H,
    I, J), `mapeditor-between.png` and `mapeditor-between-closeup.png` (C to G), A to C in `mapeditor-abc.png`
    (not in git).
  - Unsaved changes (Wrysk, 2026-11-30): the editor asks before it drops unsaved edits, matching the app Quit
    prompt. While the
    map has unsaved changes, or an edit or a map request is still in flight, Back to title, Esc (and the pad's
    Start or B), Load, Blank and Generate ask first, in the app Quit prompt's dialog and form: "This map has
    unsaved changes." over "Leave without saving?" (Back to title, Esc), "Load "<name>" without saving?",
    "Start a blank map without saving?" or "Generate a new map without saving?", with Cancel and a confirm
    button that names the action ("Leave without saving", "Load without saving", "Blank without saving",
    "Generate without saving"). Cancel leaves the editor as it was; with nothing unsaved the action runs at
    once. The wording of the second lines and buttons is a working choice, Wrysk's to change.

- At 23 px the Lanternjaw entry is taller than the panel. The entry scrolls and fades out at the bottom, and the buttons stay fixed below it.
- Prey chips wrap to four rows. The real screen needs a decision on long entries.
- The species list scrolls under a fixed search box, with the same fade, and focus keeps the selected row in view. Wrysk: "i think the compendium area definitely needs scrolling cuz it overflowed easily".

- **No F keys.** Wrysk, 2026-11-26: "can we not use the F keys? i dont have any keyboards that have them, and
  prefer better hotkeys." No function is bound to F1–F12, dev functions included. Keys sit on the main block (letters, digits,
  punctuation), clear of the camera's W, A, S, D. The keys in the mockups are proposals.

## In play

- **A top bar shows with every world** (a leaning, Wrysk 2026-12-07), at the top right, whether or not the world
  has colonists (the colony HUD, which holds the clock, shows only with colonists). It holds the sim speed
  controls, the time of day, and other facts such as the season, to the extent the game has them. The speeds are
  1x, 2x and 3x. Until the colony senses weather (below), the player's bar shows the day, the time and the speed,
  and the season and weather sit behind the dev switch. The wording, the icons and which facts sit in the bar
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
    "Lock the view", with a note that it is for ambient mode. The settings' other checkbox words: "Show the zoom
    scope", "Use fine models".
  - The camera's focus is kept on the ground, so the wheel zooms toward what is seen.
  - A wrapping world opens on a closer view, so the opening view does not show the world twice.
  - The camera should not pass into solid ground; passing into water is fine.
  - Zoom and orbit should agree about how near the ground the camera can get, and what the camera is anchored to
    should be easy to read. How is open.
  - The anchor: a leaning to try no marker, with the pointer becoming an orbit or zoom glyph at the anchor while
    the gesture runs. Whether any marker stays is undecided until Wrysk has played it.
  - Orbit drag left and right was inverted and confusing; its direction is flipped (be8e87b1b).

## Godot notes

These come from `round2/godot/specimen.gd`.

- **Fonts:**
  - One `FontVariation` per role with `variation_opentype`, keyed by `TextServer.name_to_tag`. Fractional axis values work.
  - Gridlite: antialiasing gray, hinting light (none renders dimmer and blurrier than the mockups), subpixel positioning off. Use whole multiples of 13 px.
  - Gridlite's unlit dots are drawn by the game, not the font (chrome-dots, 2026-10-11): its dot centres fall on pixel corners, where hinting turned them into stripes. Each Gridlite font keeps `wght` and `ELSH`, sets `BACK` and `RECT` to 1, and carries the role's `BACK` and `RECT` above as metadata. `NeonDotField` draws both zones cell for cell where the font would, one whole-pixel dot per cell with the light of the font's own dot (`game/ui/neon/README.md`).
  - Pixelify: default antialiasing and light hinting.
  - Letter spacing: `FontVariation.spacing_glyph`.
  - Godot draws Pixelify almost exactly like Chrome.
- **Drawing:**
  - Notched rings are four rectangles, or a nine-patch with cut corners.
  - The dithered fill is a generated texture per panel size, or a Bayer shader.
  - The scrim is a three-line canvas shader.
- **Godot project:** no stretch mode.

## Not designed yet

- Buildings and designations in the world. Wrysk, 2026-11-26: "im worried about just a simple text glyph ui.
  i think we should invest some time in making 3d/voxel models of the things we are buidling to put into the
  world as well." Today's marks are text glyphs on the screen and the buildings are interim blocks. Models are
  wanted; none is designed or picked yet.
- Long field-guide entries.
- Palette review.
- Sound.

## Pointers to direction that lives elsewhere

- How the dry season arrives (not announced; rain thins into it, and whether its length is shown once it is
  plainly under way is not settled): `design/direction.md`, "The dry season is not announced; rain thins into
  it, on three time scales" (to move to `design/weather-and-year.md`).
- How far the camera tilts up (to the world's horizon and a little past it, so the sky shows in normal play):
  `design/direction.md`, "Showing a year pass" (to move to `design/weather-and-year.md`).
