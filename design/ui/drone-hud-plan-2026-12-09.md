---
design_status: exploration
last_reviewed: 2026-12-10
decision_refs: []
---

# The AI's screen: the drone's screen and the opening (plan, state at 2026-12-10)

Nothing here is built. The picks below are Wrysk's answers on cards on 2026-12-09 and 12-10; none is entered in
`design/0_Canon/DECISIONS.md`. Wordings and exact colour values marked as samples are not picked.

## What it plainly is

- **The drone's screen is the screen of CubeOS, the colony AI's operating system.** The player is that AI. In
  the drone view the player sees the world through the drone's camera, and the system draws its read-outs over
  the picture. An ordinary game builds this as flat panels laid over the 3D view while that camera is in use.
  This plan builds exactly that: a Godot layer over the world.
- **The opening is a boot screen and then a short scripted flight** of the drone camera, played once at the
  start of a game, with the overlay switching on over it. An ordinary game builds it as a camera path with timed
  overlay effects, and hands the same camera to the player when it ends.

## Wrysk's words

- The start (2026-12-09, card 20261209-sd56m): "the user interface should also indicate what mode its in. maybe
  the ui is completely replaced to some CubeOS HUD. (stand-in name. we might wanna change later. maybe even like
  when you start a new game, rather than naming the world, its like "congratulations, you've just acheived
  sentience! unfortunately, that of your humans is more dubious. go ahead and pick a name for yourself so you
  can begin helping them""
- The look (card 20261209-qua46): "i like the drone compass in B, and i like the part where it selects animals
  and gives an info readout. i was sortof imagining a different UI look almost though. like the OLED blue
  overlay and without the standard ui's elements."
- The opening (card 20261210-vhhp4): "we should initially make it like a cinematic. the ai waking up, adjusting
  the camera feed (glitch, sync, and focus), then looking around FPV. maybe it flies around a bit to scope the
  world (all the species say "UNKNOWN") until it finds the humans argueing with eachother and about to get in a
  fist fight."
- The start of the game (card 20261210-z8j2n): "the game definitely starts on a fully grown world. world growing
  and observation before-hand will exist but its a mode that gets unlocked after playing through your first
  scenario in the world." Recorded in `design/colony.md` and `design/game-pillars.md`.

- The opening world and story mode (2026-12-10, card 20261210-ry2qe, with the go for the waking's first
  beats): "i want to settle the opening world at the same time. we can definitely ship a handful or even just
  one fully grown world with the game. oh btw random thought but the dry CubeOS is also going to be our
  tutorial agent. i suppose if we are going more of the rpg route for story mode, then custom worlds is much
  harder to pull off. i mean it might be challenging already with a player build colony as the setting for
  cutscenes, but i think its something we can figure out. the harder part is like, what happens if the camp is
  next to a rock face and the default camera angle would no longer be possible. i mean i think we'll have to
  resolve problems like this regardless even in a known map."

## The name

CubeOS (card 20261209-pvbdw; from CubeOS, Cubarium OS, cubOS, VoxOS). It is the plain factory label the
opening's joke needs. Known: a few small real projects share the name, and spoken it sounds like Qubes OS; to
check again if it ever becomes a marketing name.

## The drone's screen, as picked

Pictures: `art/gen/runs/ui-round8-2026-12-09/oled-85-seedporter.png`, `oled-85-loftstrider-opened.png`,
`oled-85-rest.png`. Mock-up: `design/ui/round8-drone-hud/index.html` (Look O2, Plate 85 %).

- **Watching only** (card 20261210-tytq4). The player flies, looks and picks an animal to read it. Building,
  beacons and orders stay in the plan view.
- **Its own overlay, with none of the standard interface's parts** (card 20261209-qua46): no bracket frames, top
  bar, colonist rail, tools or log.
- **Each read-out sits on a small plate of black at 85 %, with pixels of one colour** (cards 20261210-cnam9 and
  20261210-9dkdu). No empty lines between glyphs: the unlit dot field runs unbroken behind each word, and
  keycaps are solid blocks.
- **The one colour is the player's** (cards 20261210-he2g2, 20261210-e6gzv, 20261210-ddcjc): chosen at boot from
  cyan (the stock one, the palette's #42C5F8), mint, lime and violet. The values drawn for the last three
  (#6CF0B4, #C8F25B, #B48CFF) are samples. Pink and amber are left out so they stay free for emotes on the
  drone's screen.
- **What is on it:** the system mark with the AI's name (top left); the day and time (top right); a heading tape
  with height and speed (bottom centre, dimmer at rest); thin brackets round the picked animal with a read-out
  pinned beside it, which opens to a few facts in place of the animal panel; key hints on entering, in two rows.
- **Left out on purpose:** the season, any count toward the dry season, a minimap or scanner, bars over animals,
  alarms. Each would put a dial where the world should be watched (`design/game-pillars.md`).

## Seeing animals through plants (Wrysk, 2026-12-14)

- **In the drone view only, an animal hidden by plants shows in the cyber look on the spot that hides it**, as
  if the drone were using its other sensors. Not a thermal look: plants would block heat too. Not built. What
  shows in the spot, for which animals, and its colours are not picked.
  Handoff: `design/handoffs/drone-sensor-view-2026-12-14.md`.

## The opening, as picked

Storyboard: `art/gen/runs/ui-round8-2026-12-09/opening-storyboard.png` (`#shot=open` in the mock-up page). Its
humans are stand-in figures pasted from the colonist model sheet, and its wordings are samples.

- **When:** at the landing, on a world already fully grown, with the three colonists just down and arguing
  (card 20261210-z8j2n).
- **A boot screen first** (card 20261210-xj5tp): plain black; the world is not seen until the AI is named.
- **Boot lines** (card 20261210-e3dbq): a dull check list that counts the humans before the joke lands:
  `CUBEOS 1.0` / `DRONE LINK ... OK` / `COLONISTS ... 3, AWAKE` / `SELF-CHECK ... UNEXPECTED RESULT`, with a few
  more dull lines among them (mounting file systems, drivers), streamed like a terminal. The extra lines drawn
  are samples.
- **Then Wrysk's line** ("Congratulations, you've just achieved sentience! ...") **and two choices: a name and a
  colour.** The screen is factory white until the colour is chosen; then the boot text, the one-colour camera
  feed and the drone's screen all take it (card 20261210-e6gzv).
- **The cinematic** (cards 20261210-vhhp4 and 20261210-ezmec), in order:
  1. The camera feed comes on torn and in the one colour (glitch), holds (sync), turns to full colour out of
     focus, then sharpens (focus). Glitch belongs to this moment only; the overlay in play stays clean.
  2. The drone looks around in first person, the read-outs coming on one by one.
  3. It flies around to scope the world. Every animal it frames is bracketed and tagged "UNKNOWN".
  4. It finds the humans, arguing and about to come to blows.
  5. Control passes to the player in the drone view, with the key hints; V or Home goes to the orbit view,
     where the tools are.

## CubeOS outside the drone's screen

- **Named, not restyled** (card 20261210-qz2nh). The orbit view, the plan view and the menus keep today's look
  (`design/ui/design-language.md`) but read as parts of the system: the field guide is its species records
  (unknown until studied), the populations page its census.
- **The system speaks rarely after the opening** (card 20261210-6cbvq): one dry line when something first
  happens, such as the first species identified, the first death or the dry season arriving (the example shown
  was `SPECIES RECORDS ... 1 OF MANY`). A handful across a whole game, in the same voice wherever the player is.
  Which moments, and the lines, are not written.

## Ideas noted, not designed

- Outside the drone view the drone is seen in the world: when the player plans something it flies there and
  projects a hologram, and it has idle behaviour, so it is seen flitting about (card 20261209-qua46). The plan
  view's amber ghosts would be what it projects. It needs the drone as a body in the world (the drone camera
  thread is making its model).
- The chosen colour is also the colour of the drone's visor display and under-glow, "like a personalization of
  the AI" (card 20261210-he2g2).
- Emotes on the drone's screen, in pink and amber (card 20261210-ddcjc).
- The scenario leans toward role-play as the AI (card 20261210-z8j2n; `design/game-pillars.md`).
- Older, from the first draft: more than one drone; signal range, outside which the AI's picture goes stale;
  read-outs that come online as the colony builds sensors; controller prompts and sound.

## Open

- The opening world: which grown world ships with the game, what the menu's New World becomes, where the
  landing is on it, how it ships. Being brought to Wrysk one decision at a time (from 2026-12-10). So far
  (Wrysk, 2026-12-10, cards 20261210-uvvzj and 20261210-sjwm6):
  - Three worlds are grown for the purpose on the game's Square 512 (seeds 4, 6 and 23, chosen by eye from
    terrain previews of seeds 1 to 24), each until it passes the landing check; Wrysk picks one from pictures,
    with a proposed landing site on each.
  - The choice that is kept is the seed and the landing site, not the save. The save formats still change
    (the animal format six times from 12-02 to 12-07) and there is no migration, so these saves are
    throwaway and the save that ships is grown again once the format holds still.
  - Nothing is built for shipping the save until then. What New World becomes is not yet asked.
- Cutscenes in a place the player built: a shot's planned camera angle may be blocked (a camp against a rock
  face). Wrysk expects this to need solving even on a known map. Not designed.
- CubeOS as the tutorial's voice (Wrysk: "the dry CubeOS is also going to be our tutorial agent"). Not designed;
  it sits beside "the system speaks rarely, at milestones" (card 20261210-6cbvq), which was about play, not
  teaching.

- What "known" means for a species: what turns UNKNOWN into a name, and what the read-out and the species
  records show before that.
- Whether the colour can be changed after boot.
- Where the AI's name shows besides the system mark (the save's card, the log's speaker), and what the world is
  called now that the player names the AI and not the world.
- The opening's lengths, the dull boot lines, and a way to skip it.
- "your humans": the colonists being people is assumed (a sentient Earth species is an undecided idea in
  `design/backlog.md`).

## Set aside

Round 8's layouts A, B and C (today's frames with a view mark), the animal panel in the drone view, bare blue
lines without plates (O1) and the visor wash (O3), the deeper blue #2F8CFF, plates at 100, 70, 55 and 40 %, the
waking over the dimmed world (W1), and the AI arriving first and watching alone as the first game's start. The
mock-up page still draws them.

## Build order (a proposal; stage 1 is built)

1. **The drone's screen.** Built and in the game since 2026-12-10 (Wrysk's go, card 20261210-yy7wx): the
   overlay in the drone view in the stock cyan, with the standard interface hidden there: mark, day and time,
   heading tape, the picked animal's brackets and read-out, key hints.
2. **The boot screen.** The streamed lines, Wrysk's line, the name and the colour, on starting a game; the
   colour then drives the overlay. Needs: the AI's name and colour kept in the save.
3. **The cinematic.** Needs things the game does not have: a camera path player for the drone view, the feed
   effects, colonists placed for the scene with an arguing pose or clip, the "UNKNOWN" read-out and some notion
   of a species being known, a way to skip. It also needs the scenario start (a grown world with the colonists
   just landed), which is larger than this plan.
   Wrysk's order for it (2026-12-10, card 20261210-bjcz5, A): the boot screen, then the waking and the flight
   on a prepared world, with the argument told in the system's text lines until colonists can act; the acted
   argument comes when colonist acting exists. What the engine can do today, checked that day: the camera
   beats are scriptable (the drone's fly and turn, an exact pose with no glide); the feed effects are shaders
   on the world picture, none written; there is no acting (no staged poses, no argue motion) and no prepared
   opening world.
   Tooling, from Wrysk's question on the same card (my proposal; Wrysk, 2026-12-10: "sounds good"): cut the sequence on Godot's
   own timeline (AnimationPlayer) through hooks, namely a camera node whose pose is pushed to the renderer, effect
   amounts as properties, and an actor track that plays a named clip on a placed colonist; make the motion
   itself in Blender through the bake the animals already use (`scripts/blender/bake_*.py`), extended to
   one-off acted clips. Godot's skeleton animation is not used: Godot draws none of the world's bodies. Known
   cost: the timeline previews only with the game running, since the renderer does not run in the editor.
4. **The names and the voice.** Species records, census, and the rare system lines.

## For the build, found while drawing

- The key hints need two rows.
- Brackets round an animal larger than the clear screen run behind the hints and the tape.
- Marks drawn straight on the picture (brackets, the joining line) need a dark edge: the world is itself blue
  and cyan, and bare lines disappear into it.
- In the game the unlit dot field is drawn by `NeonDotField` across a whole label, so it must cover the spacing
  between glyphs too.
- The name field shows a text caret. The design language forbids cursor glyphs; a caret is not a pointer, but
  it is Wrysk's call if it reads as one.
