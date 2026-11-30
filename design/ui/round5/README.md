# UI round 5: the whole UI in one language (options for Wrysk)

Exploration only. Nothing here is decided. Every look is Wrysk's call. The page shows labelled options
and keeps every decided part (D-0006, `design/ui/design-language.md`) exactly as decided.

- Page: `index.html`. It has a sticky bar to jump between screens and to switch options. Frames are
  scaled to fit; click a frame to see it at 1:1. `#shot=<id>&tool=a|b|c&mark=a|b|c&bk=a|b|c` renders one
  screen at 1:1 (`&ph=off` hides the tags).
- Screenshots: `art/gen/runs/ui-round5-2026-10-26/shots/<screen>-<option>.png` (not in git) (headless Chromium, 1920 × 1080).
- Assets: `assets/`.
  - `world-locked.jpg`: the locked orthographic capture, 2026-10-25.
  - `cyber-standin.jpg`: that capture edge-detected and darkened, as a stand-in for the plan view.
    It is not a look.
  - `loading-decided.jpg` and `map-editor-current.jpg`: real captures.
  - The page also reuses `../round1/assets/` and `../map-editor/assets/map-512.png`.
- Placeholders carry dashed `placeholder:` tags, and layout proposals added on 2026-11-23 carry dashed
  `proposal:` tags (one switch in the bar). The 9 × 9 tool glyphs are drawn for the mockup.

## Shared switches (they apply on every screen that uses the part)

| Part | Kept | Option A | Option B | Option C |
|---|---|---|---|---|
| Tool button (new) | — | Chip with a keycap (as the map editor's chips today) | Square tile, large pixel glyph over its name, small key in the corner | List row with a glyph and a keycap; selected uses the selected-row look |
| Blocked / refused mark (new) | — | Hot pink X (hot is also selection) | A new red token, #FF4F6E | Warm "!" (warm is also Paused and warnings) |
| Frame backing (2026-11-23) | — | As today: every bracket frame over a 66 % dark wash (62 % for the dim ones) | Darker: 82 % (80 %) | Near solid: 94 % (92 %) |

The frame backing applies to every bracket frame on screens 5 and 6 (HUD C–F and the plan view). Wrysk
picked B on 2026-11-23, and the page now opens on it; A was the look before.

Bracket position (2026-11-24, `&fo=a|b|c`, screens 5 and 6): A on the corners (as picked before), B set 6 px
outside the box, C set outside on the map editor's purple backing. Wrysk picked B on 2026-11-25 ("i think the
purple ui blends too much into the landscape"), and the page opens on it. With B and C a few frames move apart
so their brackets don't touch. Map editor option K (added then) is H on that dark backing; Wrysk picked K ("yeah K i guess ... lets keep it
consistent").

## Per screen

| Screen | Kept (decided or as built) | Options |
|---|---|---|
| 0 Shared parts | Panel, buttons, tabs, keycaps, list rows, chips, round 4 controls, cards, notice, Paused badge | New parts, proposed: tool button, pinned tag, priority dots (5 squares; amber = pending), world marks, hover line, a corner-bracket "instrument" frame |
| 1 Main screen | The hub as built (startup form: Continue, Load, New world, Map editor, Settings, Quit); New world (round 4); the Load page's save rows | A as built, centred. B: the hub plus a worlds-and-maps list beside it. C: a large title on the world, the buttons in a tab-bar box, and a card for what Continue opens. Wrysk picked C on 2026-11-26 ("yeah C looks good") |
| 2 Loading | The real capture, unchanged ("looks great") | none |
| 3 Pause hub, tabbed page | The hub, the tab strip and clock, Field guide (round 3), and Settings (round 4 controls with today's settings) | Populations is not designed yet. A: list + a tall count chart + births and deaths. B: a card per species with a big number and bars. C: one chart of every species in its own colour. Wrysk, 2026-11-25: A's detail is good, all species must also show at once, C is out ("the scales differ"), cards don't scale to more species. Added then: D rows (count, change, small chart) with the detail beside them; E a page of small cards, and a card opens A; F small cards with the detail beside them. Wrysk picked D on 2026-11-26 |
| 4 Summon | As built: title, hot rule, two selectable rows, Back and Summon | none |
| 5 Colony HUD | The content, words and states of today's HUD. Build and Beacon now open the plan view; Hunter's rack and Latrine move there | A Edge strips: today's places, in decided panels. B Bottom dock: tools, colonists and time in one dithered dock. C Instrument corners: corner-bracket frames, as in the plan view's option C |
| 5 Colony HUD, round 5b (2026-11-23) | Your leaning: the cyber look (bracket frames), the colonists as a table, not chips. A–C stay as drawn for comparison | All three use bracket frames and a table of 18 colonists (id, job · phase, H, R, F, the mark: X refused, ! stuck, \|\| interrupted; ▾ on the header is a sort proposal). Each is shown at rest (nothing picked) and busy (the Lanternjaw panel, the hunt order card, a notice, the log open, colonist 421 picked). D Cyber dock: B's dock in bracket frames; one strip along the bottom holds the tools, the newest AI line (L opens the log) and the time; the table is its own frame above it at the right, 8 rows. At rest: 2 frames. E Calm corners: C made calm; tools top left, a 7-row table top right with the time in its header, the log folded to one line bottom right. At rest: 3 frames. F Rail: the table folds to a narrow rail at the right (id, job and mark for all 18); picking a colonist slides out the full table, all 18 rows. At rest: 4 small frames (tools, time, rail, log line) |
| 5b Colonists page (new) | The tabbed page (tab strip, clock, main panel, hints) as decided | Proposal: a fourth tab, Colonists, between Populations and Settings. A Table + detail: a full table (16 of 18 rows show) with the picked colonist's facts at the right. B Rows open in place: the table across the page, and a picked row opens where it is. C Roster cards: a card per colonist, 4 wide (16 show), sorted by chips. Facts are real: job and phase, the order and its progress, what it carries, hunger, rest and fear, its last latrine visit, its mark and why, its AI log lines. Temperament (the sim has a bold score, but no query shows it), rename, work priorities and sorting are tagged `proposal:` |
| 6 Plan view | Wrysk's picks: amber = pending, white = highlighted, tags pinned with brackets, drone arcs, corner telemetry. The view's own look is a stand-in | A Side panel: a decided dithered panel on the left. B Bottom bar: layout D carried over from the map editor. C Cyber-native: translucent bracket frames, with the settings under the telemetry. Each is shown in three states: building, placing a beacon, and the orders overview |
| 7 Map editor | Layout D: bottom bar and tabbed panel | A: today's real capture. B: D in the shared parts (dithered bar, shared tool buttons, warnings as a warm notice row, the books as fact rows with a big number, dev lines out). C: floating tab-bar pieces, a narrower panel, and Tab folds the panel. Wrysk picked C on 2026-11-23 ("probably should use consistent UI motifs though"). D (added then): C's layout in the bracket frames of the HUD and the plan view. E, F, G (added after "theres elements of both that are nice ... id do something in between maybe?"): E the dithered fill with cyan corner brackets, F the panel as C with the small boxes as D, G bracket frames on a purple backing with the tabs inside the panel. H, I, J (2026-11-24, after "not sure i love the brackets. maybe they need to be offset like fully outer borders?"): the frame drawn 6 px outside the box on G's backing: H corner brackets, I a full line, J a dim full line with bright corners. Wrysk on 2026-11-24: "i think i prefer H" |

The plan view's controls are a proposal for how its functions are laid out. Tab, or the HUD's
Plan view, Build and Beacon buttons, opens it. Leave plan view, Tab or Esc closes it. It has three
tabs: Build, Beacons and Orders.
- Build holds the buildings 1–5 (Workbench locked until crafting) and the plan pieces by letter.
  A material arrow (soil, timber, stone, packed earth) and the priority dots go with them.
- A beacon has a job (fell, gather or hunt), a radius, an Until, a crew size and priority dots. These
  come from `beacons.rs`.

## Round 5b (2026-11-23): the calmer cyber HUD and the Colonists page

What you said: "i like both B and C and im leaning towards the cyber look but like its definitely a
little too busy. but that colonist view is better. i dont love the colonist chips; i think a table
format like in C is better, particularly because it can then be scrollable or even later sorted by
various things. probably going to need to have a Colonists page/manu somewhere anyway to manage them
outside of just getting a quick status view."

Why the three HUDs differ:
- D keeps the part of B you liked: everything always on lives in one place, so the rest of the screen
  stays world. The cost is a long strip across the bottom, and the busy cards land above it.
- E keeps C's corners but takes things away at rest: the log is folded to a line, and the animal
  panel and the order card only show while something is picked. Its busy state is about C's, so it
  shows how much of "too busy" was the busy state rather than the corners.
- F treats the table as something you open: at rest only the id, job and mark of each colonist show,
  so trouble (X, !, ||) is visible for all 18 without the needs columns. With 100 colonists the rail
  would scroll too.

Questions for you, in this order:
1. Which HUD: D, E or F (or a mix, such as E's corners with F's rail)? Answered 2026-11-23: F.
2. How dark should the backing behind bracket frames be: A as today, B darker, or C near solid? Answered
   2026-11-23: B.
3. Which Colonists page layout: A table + detail, B rows open in place, or C roster cards? Answered
   2026-11-23: A. Its home, answered 2026-11-23: the Colonists tab, plus a shortcut from the HUD rail that
   opens it on the picked colonist.

Shots (not in git): `art/gen/runs/ui-round5-2026-10-26/shots/`
- `hud-{d,e,f}-{rest,busy}.png`
- `colonists-{a,b,c}.png`
- `cyber-c-build-bk-{a,b,c}.png` and `hud-e-busy-bk-{a,b,c}.png` (the backing values)

Sheets (not in git): `art/gen/runs/ui-round5-2026-10-26/sheets/`
- `hud-def-rest.png`: C as drawn, then D, E and F at rest.
- `hud-def-busy.png`: C as drawn, then D, E and F busy.
- `colonists-abc.png`
- `backing.png`: the plan view C on top and HUD E busy below, each at A, B and C.
