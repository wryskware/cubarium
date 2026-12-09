# UI round 8: the CubeOS drone HUD and the waking (options for Wrysk)

Exploration only. Nothing here is built in the game, and every look is Wrysk's call. The plan this round serves is
`design/ui/drone-hud-plan-2026-12-09.md` (stage 1 and stage 3).

What it is in the game: the screen of the colony AI's operating system, CubeOS. Flat panels over the picture from
the drone's camera, made of the frames, type and colours already picked (`design/ui/design-language.md`). The
waking is the game's opening: the system tells the AI it has just become sentient and asks it to name itself.

- Page: `index.html`, opened from disk with no server. The fonts come from the same web kits rounds 5 and 6 load.
  The bar on the left switches the page (Drone view, The waking) and the options.
- Shots, each a picture at 1:1 (add `&dump=1` for a font and spacing check printed into the page):
  - `#shot=one&lay=a|b|c&state=rest|busy&tag=t1|t2&pic=seed|loft&hud=on|off`: one screen.
  - `#shot=abc&state=rest|busy&tag=t1|t2`: A, B and C side by side, each under a labelled band (5784 × 1124).
  - `#shot=tags`: T1 and T2 on layout A, busy, cropped to the animal and the panel (2972 × 574).
  - `#shot=wsheet&wk=w1|w2`: the waking's four steps on one sheet (3852 × 2260); `#shot=wone&wk=..&step=1-4`.
- Pictures (not in git), taken with headless Chromium:
  `art/gen/runs/ui-round8-2026-12-09/` (`drone-rest-abc.png`, `drone-busy-abc.png`, `drone-a-busy.png`,
  `drone-b-busy.png`, `drone-c-busy.png`, `drone-a-busy-loftstrider.png`, `tag-t1-t2.png`, `waking-w1.png`,
  `waking-w2.png`).

## The pictures behind it

Clean drone-view frames of Wrysk's World 6 kept (512 planned landform, day 6, dusk), four-sample antialiasing,
1920 × 1080, taken 2026-12-09 (`assets/shots.txt`):
- **At rest:** `assets/rest-riverside.jpg`. Also behind the waking.
- **Busy:** `assets/busy-seedporter.jpg` (a seedporter, adult, resting) on every sheet.
- **Picture switch:** `assets/busy-loftstrider.jpg` (a loftstrider close up over bright ground);
  `drone-a-busy-loftstrider.png` shows layout A with tag T1 on it.

## Today's HUD, unchanged

Round 5 option F as the game draws it, the same as round 6's page: tools top left (colony only), the top bar top
right (day, time, Pause, 1× 2× 3×), the rail of three colonists under it (colony only), the AI log line bottom
right, a notice bottom left, and the goal line of round 6 option A under the tools (decided, not built). The
animal panel (T2) opens under the goal line, 440 px wide, 38 px below it (`game/main.gd`, `colony_hud.gd`
`INSPECT_GAP`). The view mark replaces today's second top-bar line, "Drone camera · V or Home to leave".

## The states

- **At rest:** a world with no colonists: only the top bar of today's HUD; the drone hovers; nothing is picked, so
  the tag switch shows nothing; no key hints.
- **Busy:** colony mode: tools, the rail, the log line, the goal line and a notice; the drone is moving; an animal
  is picked; the key hints are showing.
- **HUD hidden:** the clean picture (in the game a key would do this).

## The layouts

| Layout | What it places |
|---|---|
| **A Corner mark** | One small bracket frame top left: `CUBEOS` (chrome, labels colour), the AI's name (chrome, ink), `DRONE` as a lit label like a selected tab. While the drone moves it grows one line: height, speed, heading and the wheel's step. The tools sit 30 px under it. Key hints: one dim frame at the bottom centre. |
| **B System strip** | The mark on the top bar's row and at its height (58 px): `CUBEOS`, the AI's name, then ORBIT Home, DRONE V, PLAN Tab, the current view lit. The flight read-out is its own frame at the bottom centre: a heading tape (N, NE, E … letters every 45°, ticks every 15°, a white index at the centre) with the height on its left and the speed and step on its right; a dim frame with dimmed values at rest (speed 0.0), a full frame while moving. Key hints above it. |
| **C Viewfinder** | Four large corner brackets inset 24 px (3 px lines, 64 px arms, the dim frames' cyan), the read-outs inside the corners on small 82 % backings with no brackets of their own: top left `CUBEOS`, the AI's name and `DRONE 1`; bottom left height, speed and step; bottom centre the heading. A centre mark: a 2 px dot and four ticks. At rest only the top-left read-out shows (the flight read-outs show while the drone moves, as the plan says). |

What moved in C: every frame of today's HUD moves 33 px in from the screen's edges (24 → 57 px), so its box keeps
30 px from the viewfinder's corner lines; the tools start 30 px under the top-left read-out; the notice sits 30 px
above the bottom-left read-out (bottom 109 px, left 57 px instead of 40 px).

What moved in every layout while busy: the bottom-centre parts (key hints, and B's tape) rise above the log line's
row (30 px clear of it), since the log line is 780 px wide and reaches past the centre. At rest B's tape sits at
the bottom (24 px).

## The target tag (the same in every layout)

- **T1 pinned tag:** white corner brackets (3 px, 18 px arms, 12 px outside the animal's body) and a small bracket
  frame beside them holding the species name in chrome and one line ("Adult · resting"), joined by a 2 px white
  line 48 px long. The tag sits to the right of the brackets level with their top, moved down (then to the left)
  until it clears every frame by the 30 px rule.
- **T2 as today:** the animal panel under the goal line, with the same white brackets round the animal.

## The waking (page 2)

Four steps: 1 the system's first lines being typed; 2 Wrysk's line and the name field, empty with a text caret;
3 a name typed, Enter offered as a keycap on the Begin button; 4 the HUD coming up over the brightening world
(layout A at rest: the mark and the top bar in, the key hints still coming in at 40 %).

- **W1 over the world:** the world dimmed behind the checker scrim; the text in one bracket frame left of centre.
  At step 4 the scrim is halfway out.
- **W2 boot screen:** the same text on the plain frame-dark screen (#050314), with no world and no frame; the world
  fades in only at step 4 (halfway in on the sheet).
- **Play the sequence** runs it: system lines 28 ms a letter with 0.35 s between lines, Wrysk's line 16 ms a
  letter, the name 120 ms a letter, then Enter, then the HUD parts 0.5 s apart while the world brightens over
  2.4 s. Working values.
- Words: Wrysk's line as given (spelling corrected). System lines in chrome, Wrysk's line in Pixelify at 23 px,
  field label `NAME`, button word `Begin`.
- **proposal:** the three system lines `CUBEOS 1.0` / `COLONY SUPPORT SYSTEM` / `SELF-CHECK ... UNEXPECTED
  RESULT`, Wrysk's to rewrite.

## Samples (not facts)

The AI's name `JUNIPER`; height 3.2 m, speed 4.0 m/s, heading NE, speed step 2 of 5; the animals' ids (#274, #788)
and the panel's facts; the clock (day 6, 18:56), the log line, the notice and the goal.

## Not matched, or worth knowing

- The mouse inputs (Wheel, Right drag) are drawn as keycaps like the keys; the design language has keycaps only
  for keys.
- The bottom-centre hints in B (above the tape) and in C sit close to the seedporter: in B they cover its feet
  and the white brackets' lower corners while they show; in C the gap is about 10 px. The hints show on entering
  and then go.
- On the loftstrider close-up the white brackets run behind the top bar and the key hints (world marks are drawn
  under the HUD), and white brackets read weakly over the bright cyan ground.
- C's corner brackets and centre mark use the dim frames' cyan and are faint over bright sky; the dim frames'
  brackets are faint there too, as round 6 noted.
