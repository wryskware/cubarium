---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: [D-0005]
---

# How the world is drawn

Wrysk's direction for the renderer, its look and its frame rate, moved from `design/archive/direction-2026-12-08.md`; a leaning,
like the rest of this page, except where it cites D-0005. How the game looks is Wrysk's call.

Plans and records this page rests on: `design/render-architecture-2026-10-20.md` (the free camera's
architecture), `design/render-feed-plan-2026-11-01.md` and `design/render-feed-1-plan-2026-11-01.md` (the
change-list feed), `design/render-followups-plan-2026-12-08.md` (open follow-ups), and
`design/handoffs/render-aa-resolve-measurements-2026-12-02.md` (the antialiasing measurements).

## The renderer's architecture

- **Godot owns the app; the Rust renderer draws the world** (decided, D-0005). Godot is the application
  layer; the world is drawn by the Rust (wgpu) renderer inside it, lit by its own lighting model. Godot's own
  lighting fell far short of the old renderer's, which is why. D-0005 also keeps the pixel-scale raster. The
  free camera drawn smooth (see "The camera's look") is a later leaning that sits in tension with that; only
  Wrysk can change the ledger.
- **One app renderer.** Every world opens in the render core. Which camera a world opens with:
  `design/ui/in-play.md`, "The camera".
- **The world lives on the GPU, fed by change lists.** The CPU packing step is replaced, not tuned: the sim
  sends the cells whose on-screen value changed, and a compute pass writes them into the GPU's copy of the
  world. Plants and animals move to the GPU in the same push. The old CPU compose stays as the test
  reference. Research: `design/7_Research/render-feed-2026-11-01.md` (§6, and the measured counts in §9).
- **The staged rebuild behind it**: the camera never waits on world packing; changes are journalled as they
  are written; plants are drawn as instances and animals as interpolated poses; then the GPU budget. Research:
  `design/7_Research/render-map-2026-10-31.md`, `design/7_Research/astra-render-rethink-2026-10-31.md`.
- **Straight to the end state; pixel identical is not a requirement.** No effort goes into in-between steps.
  A render change is judged by what is visible (captures, the bench); exact pack oracles are diagnostics, not
  merge gates. Wrysk: "pixel identical is not a requirement".
- **The CPU renderer stays basic for good**, kept for PNG diagnostics.
- **Fine plants are drawn into the coarse plants' target**, not the animals' multisampled layers: Wrysk accepted
  it ("C is fine") while saying the question was unclear to them.
- *Idea, not a ruling:* ordinary near-low-poly models turned into voxels by a geometry shader at the right level
  of detail, in place of the fine format's one record per voxel face.

## Frame rate and target cards

- **60 pictures a second is a requirement**, as 20 ticks a second is (Wrysk's word). Wrysk wants it at 1440p
  on the RTX 3070 as well ("id like 60 fps at 2k on the 3070.."), and would like much higher than 60,
  otherwise the game cannot really ship to other people's computers. 60 at 1440p on Wrysk's own card is
  required.
- **The default look should run well on a 3070**: a 3070 should be more than adequate for an indie game. This
  says where the work should go; it does not change the 60 a second requirement.
- **Playtesting does not need 4K; 1440p is enough**, for now. The full 20 Hz sim speed is required.
- **The earlier aims** (2026-10-23): at least 60 pictures a second at 4K, and nearer 120 on Wrysk's own card;
  device memory probably 4 GB at most, perhaps 6 to 8 GB at 4K. Upscalers are for weaker cards only. The cost
  of a picture scales with the screen's pixels.
- **Approximate freely**: "this is a game. games approximate things all the time".
- **Plants' level of detail**: a plan for it is asked for. Higher-resolution plant models up close are a
  leaning ("probably"), which the plan must leave room for. Wrysk's own questions for it: why plant geometry
  is so expensive, and whether it is mainly the distance; whether far plants can merge, or drop to a lower
  level of detail so the extra geometry is not sent, and whether that would be expensive to work out; or
  whether a geometry shader could merge the meshes. How plants look: `design/flora.md`.
- **Far ground cover draws as coarser blocks** (Wrysk, 2026-12-13, from side-by-side sheets): below 8 output
  pixels a world voxel, ground-cover bricks switch to one-voxel blocks (`render.meadow.cover_far_px = 8`). In
  the opening view and closer it cannot be told from the finer bricks; pulled out, distant cover is slightly
  coarser. It halves the ground cover's triangles (15.9 to 7.4 million in the mature forest) and saves the
  RTX 3070 2.1 ms a picture. A lower plant-detail setting (`render.fine.normal_px = 8`) was shown beside it
  and not taken: shrubs and coral plants turn into plain cubes for 1 to 2.4 ms.
- **Measured 2026-12-13 on the RTX 3070 machine** (1440p, mature forest, Smooth at 100 %, mapped shadows):
  27.8 ms of card time a picture, 25 pictures a second and 9 ticks a second delivered. Plant geometry costs
  by triangle count (about 25 million a picture), not mainly by distance: near, opening and pulled-out views
  cost 27.6, 27.8 and 34.9 ms, and no plant cell is drawn under 2 pixels.

## Exactness relaxed for speed

A leaning: the picture need not be exact. Wrysk does not think it needs "super exactness", least of all
where overlapping plants make the work plainly redundant. Each relaxed look is shown side by side first.

- **One lit square a pixel** where a texture square is smaller than a pixel (exact where squares are bigger
  than pixels) is accepted, and ships only once the speckled ground no longer bands or sparkles with it.
  Pictures: `art/gen/runs/render-relax-2026-12-01/` (sheets and film),
  `art/gen/runs/render-relax-2026-12-01/films/owner-still-banding-on-speckled-ground.png` and
  `speckled-ground-today-left-one-lit-square-right-frame-300.png`.
- **Plants keep casting shade** in the normal picture; switching it off was rejected as the picture (it
  "looks bad") and is kept as a low-graphics switch (below).
- Wrysk asked whether shade is still worked out for plainly hidden places, which may be visible only from
  certain angles.
- Parked: the far-zoom shimmer of the small pink plants, which is in today's picture too.

## Low-graphics mode

- A look trade that buys speed can ship as a low-graphics setting without becoming the default look.
- **Plants casting no shade** is fine as a low-graphics switch.
- The other relaxations may be kept as switches for that mode ("maybe"). What else the mode holds is not
  settled.

## Antialiasing and upscaling

- **The temporal resolve does not ship**: everything flickers in it. Wrysk: "we are not shipping that".
  Four samples a pixel (MSAA) is what Wrysk plays with, for its nicer look, and in play it does not
  noticeably lower their frame rate. (This replaces the earlier calls that kept the temporal "smooth" mode
  as the default, at 67 % and then at 100 % scale.) The smooth mode's flicker is parked:
  `design/parked-smooth-mode-flicker-2026-12-03.md`.
- **Single-frame edge filters are worth a look.** Other games offer image-based filters (FXAA, CMAA, SMAA)
  beside multisampling; Wrysk named them as a pointer, not a request for one filter. Which, if any, ships is
  unjudged. A rerun of the default antialiasing choice with FXAA, SMAA and FSR is on
  `design/tasks/look-and-render.md`.
- **Antialiasing and render scale are two settings** (2026-12-13; Wrysk: "you should also have a zero AA
  option, and scaling is not even the same setting as AA"). Antialiasing: Off (one sample a pixel, nothing
  blended over frames), Smooth (blended over frames) or 4 samples. Render scale: 100, 67 or 50 %, the size the
  3D scene is drawn at before it is brought to the window's size, under every antialiasing choice. Under Smooth
  the temporal resolve brings it up; under Off and 4 samples a plain bilinear upscale does (a default open to
  Wrysk's veto). At 100 % nothing is added.
- **Upscaling is not on by default.** The default render scale is 100 %; the lower scales stay as settings.
- **Upscalers: FSR first; DLSS waits.** The FSR trial runs first, and DLSS is not pursued until FSR is judged.
  What weighs against DLSS is its licence terms (NVIDIA to be notified, their marks on the splash screen and
  credits), not `unsafe` code inside a library.
- Comparisons: the six antialiasing looks on World 5, moving and stopped, `art/gen/runs/aa-pick-2026-12-02/`;
  timings on the RTX 5090 at 4K, `runs/sim-bench/2026-12-03-aa-timing/table.txt`.

## Shadows and the sun

- **The default sun is the cached, filtered shadow map**; the traced sun stays available as a setting
  (`light.sun_shadows`). What the map changes against the traced sun: softer, filtered shadow edges; ground
  cover casts no sun shadow; animals just off screen cast shadows into view; a dead or eaten plant's shadow
  lingers up to half a second; plant shadows do not sway with the wind. Sheets and films:
  `art/gen/runs/shadow-map-3-2026-12-01/`.
- **The map is kept cheap.** It is updated incrementally with the plants that changed that tick (a plant
  updates every 2 s, so the map never needs building whole each frame); casters off screen or hidden from the
  sun are not drawn into it; ground cover casts no shadow, since nothing under it would be visible anyway;
  the sun moves slowly (a day is about 80 minutes), so its motion needs no redraw every frame. Measurements:
  `runs/render-60-2026-11-30/light-split-1440p-shadow-map-3070`.
- **Shadows follow the sun**: a new sun projection swaps in once every visible tile is painted for it, with
  no cross-fade (`light.shadow_swap_painted`).
- In play (2026-12-05) Wrysk found the traced shadows clearly better looking than the map, and the GPU
  seemed less busy with them on. That was a remark, not a ruling on the default.
- How the map came about: an earlier cached sun map was measured a dead end and its code removed, and Wrysk
  asked for another strategy to improve or simplify shadows; the shadow-map prototype followed, pictures
  first. How shadows look is Wrysk's call.
- **Open: do shorter days cost frame time** by rebuilding the sun's shadow map more often? Wrysk asked it on
  the 3x study (2026-12-02); not yet measured.

## The camera's look and render scale

- **The free camera is drawn smooth, with antialiased edges**: Wrysk found the smooth look much better than
  the pixel version.
- **The fixed camera is orthographic**, snapping between the four cardinal views: "the point isnt just that
  its fixed, its that its orthographic too". That it is a setting and the orbit camera the default:
  `design/ui/in-play.md`, "The camera".
- **Falling water is a soft sheet**, accepted without enthusiasm: "i guess C is okay. i dont love it".
- The render scale is 100 % by default (see "Antialiasing and upscaling").
- No far top-down zoom.

## Effects

- **Nothing pops.** Glowing things never change brightness all at once; every effect and every change of a
  plant's colour, tone or glow eases on the frame clock.
- **Each lit effect has its own switch** under `[light]`, off by default until Wrysk picks it. Pixel art is
  only for illustration: light, shadow, bloom and water may be smooth.
- **Haze only for repeats.** Wrysk hates haze that hides what is otherwise fine and visible. There is no haze
  before a start distance, measured along the ground, then a fast ramp: "1.5 with 1.0 ramp. maybe even do
  1.25 with 1.0 ramp". Since 2026-12-07 the haze is full at a fixed 96 m from the eye, not a share of the
  map; the start and ramp scale to that (see the pointers below).
- **Water follows the weather.** Screen-space water is the default, and its look depends on the weather (wind,
  rain, storm). Ray-traced water is a later option; lakes that are less of a mirror, done with shaders, are
  low priority.
- **Plain voxels first.** Wrysk is not convinced by voxel textures; textures are opt-in.

## Faults Wrysk named on the first play with the new ground cover (2026-12-05, at 1440p on the RTX 5080)

- A hard border where the moss changes level of detail, which does not follow the distance from the camera.
- Grass and vines that do not draw at all from some angles, even up close.
- 5 to 29 pictures a second, far below what was measured, with the GPU near 30 % busy, which Wrysk read as
  rendering not being the bottleneck.
- Plant changes not eased: a lantern coming on, grass changing colour or a patch of vines vanishing in one
  jump, seen from a still viewpoint (against "Nothing pops" above).
- An "OUT OF VRAM" notice with 11 of 16 GB in use.
- The fine vine repeating the same square everywhere, not the vine Wrysk approved: `design/flora.md`,
  "Latticevine".

## Pointers to direction that lives elsewhere

- The camera's default, panning, zoom and anchor: `design/ui/in-play.md`, "The camera".
- How plants and ground cover look: `design/flora.md`.
- The haze distance fixed at 96 m from the eye on any map and at any voxel size, and nothing drawn beyond a
  3x3 tile of map copies: `design/weather-and-year.md`, "The horizon and how far the world is drawn".
- Sun shadows not capped past the map, and shadows at sunset (no floor on the shadow sun's height; terrain
  shades at long range at a low sun): `design/weather-and-year.md`, "The horizon and how far the world is drawn".
- The horizon (the land curves away, with haze) and how far the camera tilts up: `design/weather-and-year.md`, "The horizon and how far the world is drawn".
- Clouds, the sky and how the year shows: `design/weather-and-year.md`, "Clouds" and "The year"; sunlight as
  real light by default, the near-white noon sun and HDR output: the same, "How the season shows by day".

