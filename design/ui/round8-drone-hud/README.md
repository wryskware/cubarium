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

## Round 8b: the drone view as its own OLED blue overlay

Wrysk on round 8 (card 20261209-qua46, the plan's last section): they liked B's heading tape and T1's pinned
read-out, and imagined "the OLED blue overlay and without the standard ui's elements". What that looks like is
not settled, so it is drawn three ways side by side. Nothing is picked.

What it is in the game: what the colony AI sees through its drone's camera, with a few lines and words drawn over
the picture in one blue, as a camera's or a visor's overlay (2D shapes and text over the 3D view). None of
today's HUD shows: no tools, top bar, rail, log line, goal line, notice frames, bracket frames or view tabs.
Layouts A, B and C stay on the page unchanged (Look: Round 8 layouts).

- **Switches** (the drone page; the page opens on O1 O2 O3): **Look** O1, O2, O3, all three, or the round 8
  layouts; **Blue** P or D; **Edge** 1 px or 2 px (O1 and O3); **Read-out** closed or opened. State and Picture
  work as in round 8.
- **Shots**, at 1:1 (add `&dump=1` as before):
  - `#shot=oled&state=rest|busy&blue=p|d&pic=seed|loft&tagx=closed|opened&edge=1|2`: O1, O2, O3 side by side,
    each under a labelled band (5784 × 1124).
  - `#shot=oone&look=o1|o2|o3&state=..&blue=..&pic=..&tagx=..&edge=..`: one screen (1920 × 1080).
  - `#shot=otags&blue=p|d`: the opened read-out in each reading, cropped to the seedporter and its read-out
    (2004 × 544; crop x 820, y 360, 660 × 500).
  - The dump for these screens lists, per screen, the reading and its blue, read-outs closer than 24 px to each
    other, anything past the 40 px inset, the tag's place, and every colour the overlay draws with (it should be
    the one blue, plus true black in O2).
- **Pictures** (not in git), `art/gen/runs/ui-round8-2026-12-09/`: `oled-busy-123.png`, `oled-rest-123.png`,
  `oled-busy-123-deep.png` (Blue D), `oled-o1-busy.png`, `oled-o2-busy.png`, `oled-o3-busy.png`,
  `oled-loftstrider-123.png`, `oled-tag-opened-123.png`.

### The three readings

| Reading | What it draws |
|---|---|
| **O1 Line overlay** | Thin blue lines and blue words straight on the picture, no plates, like a camera's on-screen display. Every glyph and line carries a near-black (#010208) edge: four chained 1 px drop shadows, a 1 px outline all round; the Edge switch doubles the chain to 2 px. Small corner ticks (2 px, 36 px arms, 16 px in). |
| **O2 OLED plates** | Each read-out on a plate of true black (#000, square corners, no border, 6 px × 14 px padding): the mark, the day and time, the tape (one strip with the height and the speed), the key hints (one plate for both rows), the notice and the tag. On the open picture only the brackets and the joining line, which keep O1's edge. No corner ticks. |
| **O3 Visor** | O1's lines and words over the picture seen through the drone's blue visor: the reading's blue at 15 % over the whole picture, and a radial darkening toward the edges (clear inside 58 % of the half-axes, 50 % near-black at the corners). No scanlines, noise or glitch. |

**Blue:** P is the palette's accent `#42C5F8`. **D `#2F8CFF`** is a new colour, a deeper display blue:
**proposal**, Wrysk's to accept or change. One blue per reading carries every line, word, key and mark; the
dimmer step (labels such as `CUBEOS` and `DAY 6`, units, the tape's other letters, `or`) is the same blue at
68 % opacity, and unlit step dots at 28 %.

### Where things sit (the same in all three)

- Everything keeps a 40 px inset from the screen's edges.
- **System mark** top left, one line: `CUBEOS` (dim) `JUNIPER` `DRONE`. **Day and time** top right: `DAY 6`
  (dim) `18:56`, drawn running (no `PAUSED`).
- **Heading tape** bottom centre, 734 px wide in all (762 px in O2 with its plate's padding): the height (3.2 m) at its left end, a 440 px scale
  (2.5 px a degree, letters every 45°, ticks every 15°, the current letter full and the others dim, a centre
  index 22 px tall with a 10 px cap, the ends faded over 22 % each), the speed (4.0 m/s) and the wheel's step (2
  of 5 as square dots) at its right end. At rest the speed reads 0.0 and the tape's contents are at 55 %.
- **Picked animal** (busy): corner brackets 2 px, 20 px arms, 12 px outside the body; a 2 px joining line 40 px
  long (in O1 and O3 it stops 10 px short of the name, since there is no plate edge to meet); the read-out beside
  it: the species in chrome, then the line in Pixelify 18 px. The tag sits to the right of the brackets with its
  top level with theirs, moved down 6 px at a time (then to the left) until it keeps 24 px from every other
  read-out and 40 px from the screen's edges. **Opened** (a second click in the game) grows the same block down
  under a 2 px rule: Age, Energy, Fullness, Group (labels in dim chrome, values in Pixelify 21 px, right-aligned).
- **Key hints** (busy, as on entering): round 8's two rows, 24 px above the tape. Keys are outlined caps (a 2 px
  inner line) in O1 and O3, and Gridlite's negative setting (the lit dot plate with the letters cut out, as the
  game's keycaps) in O2.
- **Notice** (busy): `Saved "World 6".` as one line of Pixelify 18 px at the bottom left.

### Drawn as the plainest reading

- **Gridlite without its unlit dot field in O1 and O3** (`'BACK' 1, 'RECT' 1`). In the game the field is a
  separate layer (`NeonDotField`), and over the open picture it would act as a backing; with the dark edge it
  became a dark mesh round every word. O2 keeps the field: it reads as the module's unlit pixels.
- The tape's "about 720 px" is the whole read-out (height, scale and speed), not the scale alone.
- The notice shows only while busy, as in round 8. The corner ticks are drawn in O1 and O3 (allowed), not in O2.
- O2's brackets and joining line carry O1's 1 px edge, since they are the only marks on the open picture.
- On the loftstrider the read-out line is that animal's own ("Adult · resting and feeding").

### Samples (not facts), in addition to round 8's

The opened read-out's facts: Age "2.1 h of 9.0 h", Energy "0.81", Fullness "71 %", Group "none".

### Seen in the pictures

- **Over the loftstrider** (bright cyan ground): in O1 and O3 the blue is all but lost against the ground and the
  words read by their dark edge, as dark lettering; they stay readable at 1:1, the small Pixelify words
  ("Speed", "Leave", the read-out's line) only just. The 2 px edge reads more surely and makes the words look
  near-black. In O1 and O3, at 1 px, Gridlite's 6 can look like an 8 over busy ground (`DAY 6`). O2 reads
  cleanly everywhere.
- On the loftstrider the brackets (top 18 px, bottom 877 px) are larger than the clear screen and run behind the
  key hints, as in round 8; the tag lands in the clock's row in O1 and O3 (24 px rule kept, about 80 px apart),
  so `LOFTSTRIDER` and `DAY 6 18:56` read as one line.
- At rest the dimmed tape is faint over the riverside's bright water in O1 and O3.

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

## Round 8c (2026-12-10): see-through plates

Wrysk on O1, O2, O3: "something between 1 and 2. like 2 but maybe some transparency?" So O2's plates, with the
black let through. The Plate switch sets the black's opacity (100, 85, 70, 55, 40 %); nothing else changes.
`#shot=oplate&pic=seed|loft&tagx=closed|opened` puts 85, 70, 55 and 40 % on one sheet (3852 × 2260). Pictures:
`art/gen/runs/ui-round8-2026-12-09/oled-plate-seedporter.png` and `oled-plate-loftstrider.png` (read-out opened).
Seen: over the bright loftstrider ground the dim labels start to fade at 55 % and are hard to read at 40 %.

Wrysk's pick (2026-12-10, card 20261210-9dkdu): **85 %**, and "can we also fix the letter spacing or fill in the
gaps so theres not those awkward empty lines between each glyph?" Done in O2: Gridlite has no letter spacing on
the plates, so its unlit dot field runs unbroken behind a word, and a keycap is a solid inverted block
(`'BACK' 900, 'RECT' 900, 'ELSH' 3`) with no seams between its glyphs. The Plate switch now starts at 85 %.
Pictures: `oled-85-seedporter.png`, `oled-85-loftstrider-opened.png`, `oled-85-rest.png`, and the two blues on
this look, `oled-85-blue-p-d.png`. For the build: in the game the dot field is drawn by `NeonDotField` across the
whole label, so it must cover the spacing between glyphs too.

Wrysk's pick (2026-12-10, card 20261210-he2g2): Blue **P**, the palette's cyan; a player-chosen colour is an
idea for later.

## Round 8d (2026-12-10): the opening as a storyboard

Nine panels in the picked look (plates of 85 % black, the palette's cyan), after Wrysk's words on card
20261210-vhhp4: the boot lines; the line and the name; the feed coming on torn and in one colour; sync; focus;
a first look with the read-outs coming on; a flight where a species is tagged UNKNOWN; the humans; the
hand-over with the key hints. `#shot=open` is the sheet, `#shot=openone&step=N` one panel.

Every wording in it is a sample (the three system lines, "No sync", "Unidentified", "Humans 3 / Sentience ·
dubious"). The humans' picture, `assets/standin-landing.jpg`, is a stand-in: three figures cut from the colonist
model sheet (`art/gen/runs/colonist-model-2026-12-07/round-2/colonist-four-sheet.png`) and pasted on the
seedporter capture. It is not a game picture: no save that loads today holds colonists on a grown world, and
there is no arguing pose yet.

Wrysk on the storyboard (2026-12-10, card 20261210-ezmec): the beats are good as drawn, the feed starting in one
colour included. Panels 6 and 7 stand for two longer beats that are there in the cinematic: the drone looks
around, then flies around. And: "i think the initial boot screen might not be monochrome cyan. not sure. might
also be where you select your "favorite color" and that changes the color of the monochrome text (and the
monochrome initial feed)."

## Round 8e (2026-12-10): where the colour comes from

`#shot=ocol`, picture `opening-colour-a-b.png`. Row A: cyan from the first line. Row B: the boot screen in a
factory white until the player, after the name, chooses a colour from a row of swatches; the screen, the
one-colour feed and the drone's overlay take it (amber in the picture). The five swatches are samples. To settle
if B is picked: amber, white and red already mean pending, highlighted and blocked in the interface.

Wrysk's pick (2026-12-10, card 20261210-e6gzv): **B**, factory white until the player chooses a colour after the
name; cyan is one of the swatches.

Wrysk's pick (2026-12-10, card 20261210-e3dbq): the boot lines are the check list that counts the colonists,
with more dull lines (mounting file systems, drivers) streaming like a terminal. The storyboard (`#shot=open`,
`opening-storyboard.png`) now shows them, in factory white, and its second panel has the colour swatches. The
page draws the lines still; the stream is not animated here.

Wrysk's pick (2026-12-10, card 20261210-6cbvq): after the opening the system speaks rarely, one dry line at a
milestone.

`#shot=oswatch`, picture `overlay-colours.png`: the drone's screen in six candidate colours for the boot
screen's swatches (cyan, mint, lime, violet, pink, amber). All six read on the plates; pink is the interface's
lit colour and amber its pending colour.

Wrysk's pick (2026-12-10, card 20261210-ddcjc): the swatches are cyan, mint, lime and violet; pink and amber are
kept for emotes on the drone's screen. The storyboard's naming panel now shows those four.
