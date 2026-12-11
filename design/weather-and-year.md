---
design_status: leaning
last_reviewed: 2026-12-08
decision_refs: []
---

# Weather and the year

Wrysk's direction for the weather, the clouds, the dry season's arrival and how a year shows in the sky, moved
from `design/archive/direction-2026-12-08.md`; a leaning, like the rest of this page. Nothing here is decided by the ledger. How the
sky, the clouds and the light look is Wrysk's call, picked from pictures.

The water behind the weather (the closed cycle, the cloud store that rains by its thickness and burns off as the
air warms, and the dry season as the Core's pump going off): `design/water.md`, "The water cycle".

## The weather

- **Rain comes from the air.** It is drawn from humidity, temperature and the time of day, by a climate preset
  for each world (the default is tropical jungle).
- **Rain comes in spells sized on the game clock** (Wrysk, 2026-12-10, card 20261208-kqqkt: "irl you get days
  where half or the entire day is rain. other days have a storm front come in for an hour and thats it"):
  - rainy days: steady rain for half to all of a game day, under an overcast sky;
  - storm fronts: clouds roll in, about an hour of hard rain, often with lightning, then it clears;
  - fair days between, perhaps with a brief afternoon shower;
  - the dry season draws mostly fair days, so the accumulated rain is clearly flatter across it; in its heart the
    air is desert-dry (Wrysk 2026-12-11, card 20261211-rv2zb, about 20 %), so no rain falls there, and a spell
    still running as the air dries ends then rather than stay overcast over dry ground;
  - a fuller sky brings the next spell sooner in the wet season (Wrysk 2026-12-10, same card, A), so a lake
    world's extra evaporation rains out then, not later in a dry season.
  - Built as a weather state machine on the closed water cycle (`Climate::spells`, RAIN-SPELLS): the rain of a
    spell follows the water the sky holds, and a spell waits for the sky to hold it.
- **The day clock is a setting.** Its working length (12 real minutes) and the year's:
  `design/ecology-balance.md`, "Clocks and pace".
- **The day sky is a red dwarf's**: dimmer and redder than ours, with a lilac zenith. The noon sunlight itself is
  near-white (see "How the season shows by day").
- **Weather runs on three time scales.** Rain and weather timing is to be re-set for the 12-minute day and the
  season clock, with:
  - short rain storms that make sense within one day;
  - rainier and drier days, a trend over a day or more;
  - a larger seasonal trend on top.
- What else follows the weather: the grass wind (`design/flora.md`, "Grass wind") and the look of water
  (`design/renderer-look.md`, "Effects"). What the colony can read of the weather and the season:
  `design/ui/in-play.md`.

## Clouds

- **Clouds are objects in the sky**, not a shader: "theyre objects in the sky now". They are a stored volume of
  cloud voxels in a layer above the sim volume, several layers thick, drawn as translucent cubes; a thicker cloud
  is more layers. Wrysk's first feeling was that this layer is simulated too, though it need not be voxel by
  voxel, and if it is, its voxels have nothing to simulate but the cloud and the atmosphere.
- **They are seen, and block the view when the camera zooms out far enough**, as Wrysk first felt it, not
  sure it would work: it depends on how it looks when cloudy and whether it really blocks the camera. On the
  world tried, the zoom available before the clouds hide the camera seems sufficient. Not showing them could also be a
  convenience the player chooses.
- **Cube bodies, smooth shadows (partly a reading).** Wrysk likes the blocky clouds for the vibes, but the ground
  shadows look far better off solid shapes; shadows from the blocky clouds look confusing and glitchy. Claude's
  reading, to confirm: blocky cloud bodies, ground shadows cast from the smooth cloud shapes, and no porthole or
  other special handling for the zoomed-out camera. The cube bodies are since confirmed (above); shadows from the
  smooth shapes are not. Trial: `/build/scratch/CLOUDS/clouds-sheet.png` and `clouds-move.mp4` (World 5; soft,
  blocky and deck looks; solid, clear-view and off camera modes).
- **Cloud cells.** The defaults are 4-voxel cloud cells (12 layers), near-solid opacity and a glow reaching a
  middle way in. Wrysk accepted these, still leaning toward finer cells if they are not more expensive; finer
  cells cost about 0.3 to 0.5 ms of a 4K frame against under 0.1. Sheet:
  `/build/scratch/CLOUD-VOXELS/r2/cloud-voxels-sheet.png`.
- **Sunset glow on the clouds** (an idea to consider). At a low sun the clouds themselves are shaded warm on the
  sun's side; no light need be cast on the world. The glow reaches in by thickness: thin clouds glow through,
  thick ones keep a cooler core, with a reach setting up to all the way through (Wrysk felt some clouds glow with
  colour all the way through, though unsure). The default reach is the middle one above.
- **Curtains under the clouds, a look trial** (a feeling, not decided). Translucent sheets hang from the clouds
  along the light, strongest at the cloud and fading as they come down, gone by about half to three quarters of
  the way to the ground, with an uneven lower end. They can be faked with translucent low-poly surface meshes that
  follow the shafts. They grew from an idea of helping cloud shadows read in a far zoom, without spending cycles
  up close. Light shafts (sunlit air marched under the clouds) were tried and dropped: very little visual effect,
  an even glow and no columns from the game camera (`/build/scratch/LIGHT-SHAFTS/shafts-sheet.png`).
- **Later ideas, not decided**: clouds seen over the world from far out (there may not be enough world yet for
  it to work), and satellite views from "orbit".

## The dry season's arrival

- **It is not announced.** No read-out says when the dry season starts: it should be somewhat hard to predict.
  The demo's version: `design/colony.md`, "The dry season's coming has no read-out".
- **Rain thins into it.** Into the dry season it rains less often, gradually, on the three time scales above;
  the start need not be a switch.
- **A watchful player should be able to notice it**; subtle is fine. The principle behind this: see the pointers below.
- Not settled: any numbers, how unpredictable the start is, and whether the dry season's length is shown once it
  is plainly under way.

## The Core's dry and wet cycle over the game

- **The dry seasons are not tied to the year.** They are the Core's cycle, which lengthens the dry seasons and
  shortens the wet ones as the game goes on: `design/ecology-balance.md`, "Clocks and pace"; the lake's answer to
  it: `design/water.md`, "The water cycle" ("The lake's return").
- **Repairing the Core caps the dry seasons; it does not end them** (Wrysk 2026-12-11, card 20261211-rv2zb, "just
  a thought"). So there is still a reason to terraform: one ending is colonists irrigating the map until it is more
  lush than they found it and carries them through dry seasons. Plants dying or dying back in a dry season is not
  necessarily bad, and may be wanted.
- **Harsh years are a second pressure** (a leaning). Because the year's seasons slip against the sun's distance
  (see "What drives the year"), some years are harsher; a dry season would bite harder in one, and so would heat
  and drought. Wrysk sees this as a second challenge as the game goes on, beside the lengthening dry seasons, and
  a real reason for them to grow harsh.
- Unexplained so far: why the whole world shares one season and one weather at a time, when the torus is meant
  to stand for the whole planetoid.

## The year

### What drives the year

- **The year shows in the sun and in other bodies in the sky** (their forms were left open; most are taken up
  below), drawing on the Setting, an asteroid belt of micro
  worlds round a red dwarf (see the pointers below).
- **The sun changes two ways over the orbit, each with its own strength setting**: by tilt (day length and noon
  height) and by distance (the red sun swells and brightens, then shrinks and dims). Both, even at the risk of
  overcomplicating it; the numbers are tuned later.
- **Tilt and distance are not in step.** The tilt season slips a little each year against the orbit, a fast
  precession, so years differ in character over a "great year" of a few years.
- **The counted year is the seasons' year**: summer to summer, 40 world days, the working 8-hour biological year
  (`design/ecology-balance.md`, "Clocks and pace"). The orbit is the slower cycle drifting through it; a year is
  harsh when the near sun lands in its summer. The calendar and the once-a-year rules count this year.

### The seasons are real

- **The sim reads the seasons.** Their effect on life starts at zero and is raised once the food web is balanced.
- **The sun's distance acts on life by light and heat.** A near sun grows plants, nectar and fruit faster, and
  also dries the land: more evaporation, soil drying sooner, dry seasons biting harder, so a near sun in a long
  summer is a bright but parching year. Light and heat each have their own strength setting, both held at zero
  until the food web is balanced.
- **Animals wake and sleep by the drawn sun.** Waking, sleeping and hunting windows follow the drawn sunrise and
  sunset already, while the year's effect on life is still zero; plant growth keeps today's fixed light. This
  moves waking time by about 12 % either way across the year.

### How the season shows by day

- **Mainly by colour, with brightness as a smaller lever.** The season shifts the colour of the light and the
  sky, and the tilt (summer and winter) drives it. Which colours is Wrysk's to pick from pictures. Sheet:
  `/build/scratch/YEAR-SUN/year-sheet.png`.
- **Sunlight is real light, and it is the default.** A face is lit by the sun's colour times its strength times
  how squarely the face meets it, plus the sky's soft light; the palette colours are the surfaces' own, and an
  exposure step follows. Night is not compensated for now: Wrysk wants a feel for the baseline (Wrysk had expected exposure to be
  normalised, night about as bright as day but for the sky). Sheets (save
  "World 6 kept"): `/build/scratch/REAL-LIGHT/light-sheet.png`, `light-close.png` and `sun-colour.png`, then
  `/build/scratch/REAL-LIGHT/r2/light-sheet.png`.
- **The noon sun is near-white**, so the palette shows as painted. The air reddens it toward dusk (a low sun
  shines through more air), and the season shows as a stylised tint lever on the low winter sun: deeper red, a
  more violet sky.
- **HDR output**: Wrysk would not mind it too, as a separate piece of work.

### The night sky

- **Both the belt and neighbour worlds**, the arc first (said of the arc, before the belt became a cloud). A big neighbour adds visible glow at night. The looks
  of the belt, the neighbours and the big neighbour's glow are Wrysk's to pick from pictures.
- **The belt is a cloud we are inside, not an arc.** The sky is seen from inside a cloud of micro worlds round
  the star; no thin arc (even the Milky Way is not one). Every look in the arc round is out
  (`/build/scratch/SKY/arc-r1/sky-arc-r1-sheet.png`).
- **The target**: "something between milkyway / saturns rings / asteroid belt, but done in a obviously Cubarium
  style", made of worlds that look to varying degrees like ours, living ones with different biomes and rocky
  ones (like the purple glow rock world shown). The second round, worlds scattered in every direction, chose nothing; its A, D and E (a big red-lit
  neighbour, dusk, crowded rocks) were the usable ones and B (a big neighbour veined with cyan and magenta
  life-glow) the one to argue about (`/build/scratch/SKY/cloud-r1/sky-cloud-r1-sheet.png`).
- **Round 4 was much better**, closer to what Wrysk imagined (`/build/scratch/SKY/belt-r4/sky-belt-r4-sheet.png`):
  A (an overhead world river), D (a receding rubble sheet) and E (a living rubble neighbour), and F and G (the
  same from a lower camera) all have decent parts. B, C and H were not named.
- **No moon** (a leaning): "moonlight" should maybe always come from the neighbour worlds.
- **How dark a night with nothing in the sky is** (not decided): a leaning to truly dark nights with stars only,
  since the glowing plants light them and the player has time to light the colonists' night paths, to be judged
  on previews running from that to a faint constant floor from the belt. A colony should not start at a time with
  no light from the neighbours.

## The horizon and how far the world is drawn

- **The world has a horizon.** The repeats stop at a set distance and fade out, far copies are no longer drawn,
  and the camera may tilt up to the horizon and a little past it, so the belt shows above the land in normal
  play. The land ends probably in a curve with haze, dropping away like a small world (shown haze, curve, deep
  curve and curve with haze: `/build/scratch/HORIZON/horizon-sheet.png`).
- **Nothing on screen needs drawing beyond a 3x3 tile of map copies** (sun shadows excepted, below): haze lets you see about 1 to 1.5 map widths away,
  and the horizon bends away.
- **The view distance is fixed, not a share of the map.** The haze is full at 96 m from the eye, on any map size
  and at any voxel size. Where the haze starts and how fast it ramps: `design/renderer-look.md`, "Effects".
- **Sun shadows past the map are not capped.** A 3x3 cap was tried; it saved nothing and lost the long low-sun
  shadows, so the shadows came back while the 96 m haze stayed.
- **Shadows at sunset** follow the sun down to the horizon, soften with distance from the caster at the sun's
  drawn size, fade with its light, and are gone once the disc has set. The shadow sun has no floor on its height:
  terrain shades at long range at a low sun (a hill puts the valley in its shadow) rather than stopping at a
  march cap. Very long shadows are no problem, since low enough a hill occludes the sun and no smaller shadows
  need casting. How the sun's shadows are made: `design/renderer-look.md`, "Shadows and the sun".

## Pointers to direction that lives elsewhere

- The Setting (an asteroid belt round a red dwarf, each asteroid its own micro world): `design/game-pillars.md`, "The setting".
- The Core, whose maintenance cycle is the dry season: `design/game-pillars.md`, "The setting".
- The subtlety principle behind the dry season's quiet arrival: `design/game-pillars.md`, "What the game is".
- The idea of the world warping back into a sphere when zoomed far out: `design/backlog.md`, "Ideas from Wrysk's direction log (not decided)", "The world".
