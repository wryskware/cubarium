---
design_status: exploration
last_reviewed: 2026-12-09
decision_refs: []
---

# The AI's screen: the drone HUD and the waking (a plan to start from, 2026-12-09)

Nothing here is decided or built. Wrysk raised both ideas as a "maybe" (card 20261209-sd56m). The look of every
part is Wrysk's call and is asked with options side by side. The system's name is CubeOS (Wrysk's pick,
2026-12-09, card 20261209-pvbdw).

## What it plainly is

- **The HUD is the screen of the colony AI's own operating system.** The player is that AI. Flying the drone,
  the player sees the world through the drone's camera, and the system draws its read-outs over the picture.
- An ordinary game builds this as flat panels laid over the 3D view, shown while that camera is in use. This
  plan builds exactly that: a Godot layer over the world, made from the frames, type and colours already picked.
  Nothing cleverer is proposed: no screen drawn inside the world, no HUD made in a shader.
- **The waking is the game's opening.** A new game starts with the system telling the AI it has just become
  sentient and asking it to pick its own name.

## What Wrysk said (2026-12-09)

After the first flight in the drone camera: "the user interface should also indicate what mode its in. maybe the
ui is completely replaced to some CubeOS HUD. (stand-in name. we might wanna change later. maybe even like when
you start a new game, rather than naming the world, its like "congratulations, you've just acheived sentience!
unfortunately, that of your humans is more dubious. go ahead and pick a name for yourself so you can begin
helping them""

## What is already picked, and stays

The system's look mostly exists: it is the cyber frames. This plan adds no new style.

- Bracket frames drawn 6 px outside the box on an 82 % dark backing, Gridlite for chrome, Pixelify for text, the
  palette, amber for pending, white for highlighted, red only for blocked and refused: `design/ui/design-language.md`.
- The top bar (day, time, pause and the speeds), the colonist rail, the AI log as one line, tool rows with
  keycaps: built, same document. The goal line: decided, not built (`design/tasks/ui.md`).
- From the AI's model view concepts, Wrysk liked "its ideas about various HUD and unit info": tags pinned to
  things with brackets, drone flight arcs, telemetry in the corners (`design/art-direction/cyber-model.md`).
- Calm over busy. On round 5's HUDs: "im leaning towards the cyber look but like its definitely a little too
  busy", and the pick was the quiet rail.
- The game rewards watching the world: prefer a sign in the world to a counter or a dial
  (`design/game-pillars.md`). Season and weather read-outs are earned by the colony (`design/ui/in-play.md`).
- The player is the colonists' AI, with drones. It arrives first and observes; the colonists are summoned later
  (`design/colony.md`, `design/colony-orders-brainstorm-2026-10-22.md`).
- No F keys. No cursor glyphs.

## Stage 1: the drone view's HUD

What is on screen while flying (V). Today that is the ordinary HUD plus a small mode line (the drone-feel
branch, not yet merged).

| Part | What it shows | Does the game have the fact? |
|---|---|---|
| View mark | The system's name and which view is on: Orbit, Drone or Plan. Replaces the mode line | Yes |
| Flight read-out | Height above the ground, speed, heading; the wheel's speed step and Shift | Height comes with the drone-feel branch; the camera rig holds the rest |
| Key hints | How to leave (V, Home) and how to fly, shown on entering, then gone | Yes |
| Target tag | Brackets round the picked animal or thing, with its name and one line, pinned to it in the picture | The pick exists; the pinned tag is new |
| Carried over, unchanged | Top bar, colonist rail, AI log line, tools, notices, goal line, Paused badge | Yes |

- **At rest it is no busier than today.** The view mark and the top bar are always there. The flight read-out
  shows while the drone moves. The rest shows only when asked for. A key hides the whole HUD for pictures (a
  proposal).
- **Left out on purpose:** the season, any count toward the dry season, a minimap or scanner (open since round
  5, never asked for), bars over animals, alarms. Each would put a dial where the world should be watched.
- The target tag does not replace the animal panel: a second click or a key opens the panel as today.

## Stage 2: one screen across the views

Orbit, drone and plan view become three views of one system, so that "the ui is completely replaced" is true in
play without a new look.

- The same view mark sits in all three, and the keys that switch (V, Tab, Home) are shown in one place.
- The frames in the orbit view and the plan view are already the cyber frames, so little else changes on screen.
- The menus (pause, field guide, populations, colonists, settings, loading, the main screen) keep D-0006's
  dithered neon panels. Whether they are named as parts of the system (the field guide as the AI's archive, the
  populations page as its census) is decision 2. Changing their look would change D-0006 and is not proposed.

## Stage 3: the waking

- **Today:** New world asks for terrain, size and climate, and the app names the world "World N".
- **Proposed flow:** the New world form as today, then loading. The world appears dimmed and the system types a
  few lines over it, ending with Wrysk's line and a name field. On Enter the HUD comes up piece by piece (the
  AI's senses coming online) and the world brightens. Esc skips the typing; a default name is offered.
- **One thing to type.** The player names the AI. The world keeps an automatic name ("World N" for now; later
  perhaps a catalogue name the system assigns). The tone has a precedent in the Rimling dossier: "the somewhat
  tone deaf name the AI has assigned to the research file".
- **Where the AI's name shows:** beside the system's name in the view mark, on the save's card and row, and as
  the speaker of the AI log.
- **It fits the frame already held.** The AI wakes alone and observes; no human is on the ground until the
  player summons the ship, so "begin helping them" is a promise the game keeps later.
- **Wording.** Wrysk's line is the draft. "your humans" depends on what the colonists are (a sentient Earth
  species instead of people is an undecided idea in `design/backlog.md`).
- **Open:** whether the system keeps speaking after the opening (hints, the goal line in its voice). The tone
  suits it; the pillar of subtlety wants few words.

## Later, noted only

- The third-person drone, whose visor may be a real screen (the drone camera thread's work).
- More than one drone, and switching between them.
- Signal range: outside it the AI's picture goes stale (`design/colony-orders-brainstorm-2026-10-22.md`).
- Read-outs that come online as the colony builds sensors (the earned weather of `design/ui/in-play.md`).
- Controller prompts and sound.

## Decisions for Wrysk, in the order they come up

1. The system's name. Picked 2026-12-09 (card 20261209-pvbdw): CubeOS, from CubeOS, Cubarium OS, cubOS, VoxOS and
   deciding on the mock-ups. It is the plain factory label the opening's joke needs, and it gives Cube (the AI),
   Cubarium (the world it keeps) and Core (the old machine). Known: a few small real projects share the name, and
   spoken it sounds like Qubes OS; to check again if it ever becomes a marketing name.
2. How far it reaches: the drone view only, every view in play, or the menus too as named parts of the system.
3. What the drone view shows and where: the table above, as three layouts side by side.
4. A pinned tag on the picked thing, or the side panel as today.
5. The waking: its place in the flow, what is named, the wording.
6. Whether the system has a voice after the opening.

## Round 8 (2026-12-09): the mock-ups, made on Wrysk's go

`design/ui/round8-drone-hud/index.html` (its README lists the switches, the sample values and what was drawn as
the plainest reading). Sheets, not in git: `art/gen/runs/ui-round8-2026-12-09/`. Nothing is picked yet.

- Drone view, stage 1: A corner mark, B system strip, C viewfinder, each at rest and busy, over drone-view frames
  of World 6 kept.
- The picked animal: T1 a pinned tag, T2 today's animal panel.
- The waking: W1 over the dimmed world, W2 a boot screen first. The three system lines before Wrysk's line are a
  placeholder.
- Found while drawing, for the build: the key hints need two rows; a mark round an animal larger than the clear
  screen runs behind the frames; white brackets read weakly over bright cyan ground.

## Wrysk on round 8 (2026-12-10, card 20261209-qua46)

"i like the drone compass in B, and i like the part where it selects animals and gives an info readout. i was
sortof imagining a different UI look almost though. like the OLED blue overlay and without the standard ui's
elements. so then idk like forinstance whether or not we'd allow building/planning/management from the drone
view. it might actually be that when we arent in drone view, we can actually see the drone moving around in the
world. like when we plan things it goes there and like projects a hologram or like idk maybe theres some other
idle behavior it can have so youd see it flitting around as you play"

- **Liked:** B's heading tape (the compass), and picking an animal with a read-out pinned to it (T1).
- **A different look for the drone view** (imagined, not picked): an "OLED blue overlay", with none of the
  standard interface's parts on screen. So the drone view is its own screen, not today's HUD with a mark added;
  layouts A, B and C as drawn are set aside. What "OLED blue overlay" looks like is asked next with readings
  side by side (round 8b).
- **The drone view is for watching only** (Wrysk's pick, 2026-12-10, card 20261210-tytq4, from watching only,
  everything, watching plus a quick mark, or deciding later). The player flies, looks and picks an animal to read
  it. Building, beacons and orders stay in the plan view, where the drone would be seen flying out to project
  the plan. The drone's screen stays clean: the compass and the read-out, nothing else.
- **An idea:** outside the drone view the drone is seen in the world. When the player plans something it flies
  there and projects a hologram, and it has some idle behaviour, so it is seen flitting about during play. This
  sits well with what is already held: the plan view's amber ghosts would be what the drone projects, and the
  orders brainstorm already has drones flying out to lay marks. It needs the drone as a body in the world (the
  drone camera thread is making its model).

## Round 8b (2026-12-10): the blue overlay, three readings

In the same page (`design/ui/round8-drone-hud/`, Look switch); sheets `oled-*.png` in
`art/gen/runs/ui-round8-2026-12-09/`. Nothing picked yet. O1 blue lines and words straight on the picture; O2
each read-out on a small true-black plate, like an OLED module; O3 O1 under a light blue visor wash. Each in the
palette's cyan and in a deeper blue (#2F8CFF, a proposal). All keep the heading tape, the pinned read-out (closed,
and opened to four facts in place of the animal panel), the system mark, the day and time, and nothing else.

Found: the world is itself blue and cyan, so bare blue lines (O1, O3) disappear into it and read only by their
dark edge; the plates (O2) read everywhere.

Wrysk on the three (2026-12-10, card 20261210-cnam9): "something between 1 and 2. like 2 but maybe some
transparency?" So: O2's plates with the black let through; O1 and O3 are set aside. How much shows through is
asked next (round 8c: 85, 70, 55 and 40 % side by side).

Wrysk (2026-12-10, card 20261210-9dkdu): the plates' black at **85 %**; and no empty lines between glyphs: the
unlit dot field runs unbroken behind each word, and keycaps are solid blocks. Drawn so in the page.

Wrysk (2026-12-10, card 20261210-he2g2): the overlay's blue is the palette's cyan, **#42C5F8**. And an idea for
later, not asked for now: "we can maybe make it a custom option later (the drone's visual display and under-glow
would match the color scheme i think (like a personalization of the AI)". So the colour may become the player's
choice, shared by the overlay, the drone's visor display and its under-glow, as a way of making the AI one's own.

**The drone view as picked so far:** watching only; its own overlay with none of the standard frames; small
plates of 85 % black with cyan pixels; a heading tape with height and speed; the picked animal's brackets and a
pinned read-out that opens to its facts; the system mark, the day and time, key hints on entering. Pictures:
`art/gen/runs/ui-round8-2026-12-09/oled-85-seedporter.png`, `oled-85-loftstrider-opened.png`, `oled-85-rest.png`.

**The waking is a boot screen** (Wrysk's pick, 2026-12-10, card 20261210-xj5tp, from over the dimmed world, a
boot screen, or a boot screen with the camera flickering on behind it): a plain black screen with only the
system's lines and the name field; the world is not seen until the player has named the AI, then it fades in.
The world is the reveal. To redraw in the picked look (cyan on black); what the world fades in to (the drone
view or the orbit view) is asked next.

## The opening is a cinematic through the drone (Wrysk, 2026-12-10, card 20261210-vhhp4)

Picked: after the name, the world fades in to **the drone view**, with the compass and read-outs coming on one
by one and a hint for flying and for V or Home. And, in Wrysk's words: "we should initially make it like a
cinematic. the ai waking up, adjusting the camera feed (glitch, sync, and focus), then looking around FPV. maybe
it flies around a bit to scope the world (all the species say "UNKNOWN") until it finds the humans argueing with
eachother and about to get in a fist fight."

What it plainly is: a short scripted flight of the drone camera, played once at the start of a game, with the
overlay switching on over it. An ordinary game builds it as a camera path with timed overlay effects, and hands
the same camera to the player when it ends.

The beats, from Wrysk's words (the order is theirs; lengths and wording are open):
1. The boot screen: the system's lines, then "Congratulations, you've just achieved sentience! ..." and the name.
2. The camera feed comes on badly and is adjusted: glitch, then sync, then focus. (Glitch belongs to this
   moment only; the overlay in play stays clean.)
3. The drone looks around in first person, then flies a little to scope the world. Every animal it frames is
   bracketed and tagged "UNKNOWN": the AI knows no species yet. (This is the knowledge idea already held for the
   AI's model: unstudied species show as unidentified.)
4. It finds the humans, arguing with each other and about to come to blows: the "more dubious" sentience of the
   boot line, shown.
5. Control passes to the player in the drone view, with the hints.

What it needs that does not exist: a camera path player for the drone view; the feed effects; the "UNKNOWN"
read-out and some notion of a species being known; colonists placed for the scene with an arguing pose or clip;
a way to skip.

Open: colonists cannot come in on a fresh world; they are summoned once it has grown (`design/colony.md`,
"Arrival and population"), and an earlier leaning has the AI there first, observing
(`design/colony-orders-brainstorm-2026-10-22.md`). This opening has the humans on the ground from its first
minute. Which start it belongs to is asked next.

Answered (Wrysk, 2026-12-10, card 20261210-z8j2n): the waking and the cinematic play **at the landing**, on a
world already fully grown, with the three colonists just down and arguing. Growing and observing a world first
becomes a mode unlocked after the first scenario, and the scenario leans toward role-play as the AI. Recorded in
`design/colony.md`, "Arrival and population", and `design/game-pillars.md`, "What the game is".

The opening is drawn as a nine-panel storyboard in the picked look: `design/ui/round8-drone-hud/`, "Round 8d";
picture `art/gen/runs/ui-round8-2026-12-09/opening-storyboard.png`. Its wordings are samples and its humans are
stand-in figures.

Wrysk on the storyboard (2026-12-10, card 20261210-ezmec): the beats are good, with the look-around and the
flight as real beats of their own (the storyboard only stands for them in two panels), and the feed starts in
one colour. Open, in their words: "the initial boot screen might not be monochrome cyan. not sure. might also be
where you select your "favorite color" and that changes the color of the monochrome text (and the monochrome
initial feed)." Drawn both ways in round 8e (`opening-colour-a-b.png`) and asked.

**The boot screen is factory white until the player chooses a colour** (Wrysk's pick, 2026-12-10, card
20261210-e6gzv, from cyan throughout, white until chosen, or the colour asked later): after the name, the player
picks a colour from a row of swatches, and the boot text, the one-colour camera feed and the drone's screen all
take it. Cyan is one of the swatches. So the overlay's colour is the player's, with cyan as the stock one; this
brings forward the "custom option later" idea from card 20261210-he2g2. Open: which swatches (amber, white and
red already mean pending, highlighted and blocked in the interface), whether the choice can be changed later,
and whether the drone's visor display and under-glow follow it.

**The boot lines** (Wrysk's pick, 2026-12-10, card 20261210-e3dbq): a short check list that counts the humans
before the joke lands: `CUBEOS 1.0` / `DRONE LINK ... OK` / `COLONISTS ... 3, AWAKE` /
`SELF-CHECK ... UNEXPECTED RESULT`. And: "could even add a few more dull lines or like mounting file systems,
drivers, etc. and theyd be animated like a tty stream." So the lines stream past like a terminal's boot log,
with more dull ones among them; the extra lines in the storyboard (memory, mounting, drivers) are samples.

**The system speaks rarely after the opening** (Wrysk's pick, 2026-12-10, card 20261210-6cbvq, from never, rarely
at milestones, or often): one dry system line when something first happens, such as the first species
identified, the first death or the dry season arriving (the example shown was `SPECIES RECORDS ... 1 OF MANY`).
A handful across a whole game; it is not a running narrator. Which moments, and the lines, are not written yet.

**The swatches** (Wrysk's pick, 2026-12-10, card 20261210-ddcjc): four colours that mean nothing else in the
interface: cyan (the stock one, #42C5F8), mint, lime and violet (the last three drawn as #6CF0B4, #C8F25B and
#B48CFF; those exact values are samples). In Wrysk's words this "leaves pink and amber as aditional colors that
can go on the drone screen for emotes": an idea for the drone's own display, noted here and not designed.
