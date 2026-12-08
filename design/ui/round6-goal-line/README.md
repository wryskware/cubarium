# UI round 6: the demo's goal line (options for Wrysk)

Exploration only. Nothing here is built in the game, and every look is Wrysk's call.

What it is in the game: an objective tracker. One small line of text pinned in a screen corner over the colony
HUD. It shows only the current goal, ticks it when the goal is done, and then the next goal replaces it.
Wrysk's pick, 2026-12-07: "A is fine" (`design/colony.md`, "The first demo"). The five
goals are the working list ("that list works for now").

- Page: `index.html`, opened from disk with no server. The fonts come from the same web kits round 5 uses.
  The bar on the left switches the options. **Complete goal** runs the tick and the change on every frame on
  the page. **Reset** goes back to goal 1.
- Shots: `#shot=sheet` puts every option on one 1920 × 1080 picture. `#shot=frames` shows four frames of the
  tick and the change. `#shot=a|b|c` draws one placement at 1:1. Add `&wd=s` for the shorter wording,
  `&end=e2` for the quiet line, `&at=N` to start on goal N+1, and `&auto=N` to play N completions (used to
  check the page headless).
- Pictures (not in git): `/build/scratch/GOAL-LINE/goal-line-variants.png` and
  `/build/scratch/GOAL-LINE/goal-line-tick-frames.png`, taken with headless Chromium.
- Background: `assets/world-5-opening.jpg`, a headless capture of World 5's opening view from 2026-12-02 (the
  camera-zoom work's `bare-after-open.png`, re-saved as a JPEG).
- The HUD around the line is round 5's option F, as the game builds it today (`game/ui/colony/colony_hud.tscn`,
  `game/ui/top_bar.tscn`, `game/ui/notices.tscn`):
  - the tools frame at the top left;
  - the top bar at the top right (day, time, Pause and the speeds);
  - the rail of the demo's three colonists under the top bar;
  - the AI log folded to one line at the bottom right;
  - a notice at the bottom left.

## The line (the same in every option)

The line uses only parts the spec already decides (`design/ui/design-language.md`):
- a dim bracket frame like the AI log line: 58 px tall, the brackets 6 px outside the box, on the 80 % dark
  backing;
- the chrome label "Goal" in the labels colour, the same as the log line's "AI";
- round 4's 33 px checkbox;
- the goal in Pixelify at 21 px, the list size, in ink2.

There is no count, no timer, no progress bar and no key.

What happens when a goal is done:
1. The box ticks in 0.25 s: a hot ring, the pink dot plate and the white pixel tick, as the decided
   checkbox draws "on". The goal's words dim to the labels colour.
2. The ticked goal stays for 1.4 s.
3. It lifts 8 px and fades out in 0.3 s.
4. The next goal rises 8 px into place and fades in over 0.35 s. The frame's width follows the new goal's
   length.

## Options

| Switch | Options |
|---|---|
| Placement | **A Top left, under the tools.** 30 px below the tools frame, the gap that keeps neighbouring brackets apart. The animal panel, which opens under the tools today, would open under the line. **B Top, beside the top bar.** The same row and height as the top bar, 30 px to its left. Its right edge stays fixed and it grows leftward with a longer goal. **C Bottom left, the notices' corner.** The line takes the corner, and notices stack above it and fade as they do now. |
| Wording | **W Working.** The five goals as listed, with full stops. **S Shorter** (a proposal, no full stops): "Build a store and a cistern", "Build a grill", "Make spears", "Fill the store and cistern", "Survive the dry season". |
| After the last goal | **E1 Nothing.** After the last tick the whole frame fades out in 0.6 s. **E2 A quiet line.** "The colony came through the dry season." in the labels colour, with no box and no "Goal" label (it is not a goal). This only covers what the line shows. What the player sees at either ending is still open (design/archive/direction-2026-12-08.md). |

## Not matched, or worth knowing

- The frames' corner brackets are faint at half size and over the bright cyan ground. That is how the spec's
  dim brackets draw, and the 1:1 shots show them.
- In C, the notice keeps its built place (40 px from the left), so it does not line up with the goal line
  (24 px from the left). Building C would move the notices up by the line's height plus the 30 px gap.
- The top bar is drawn from the built scene, not from a mock-up. The lit speed uses the negative lit-dot plate
  in hot.
- The timings are working values for the mock-up.
