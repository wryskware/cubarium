# Bird art, bellwing pigment and the ecology balance: working plan (moved from the play-fixes ledger)

Moved out of design/ledgers/play-fixes.md (thread cubarium-76) on 2026-12-08 so it survives the ledger's
pruning. Exploration, not canon: nothing here is decided beyond the Wrysk quotes it carries, and those are
recorded with their source in design/archive/direction-2026-12-08.md where noted. State as of 2026-12-07; the bird and rimling
were later built by the rimling+skewgaze thread (design/ledgers/rimling-skewgaze.md), so check there first.

## Who orchestrates the ecology balance
Wrysk, 2026-12-03 07:10: "i dont like the back and forth. maybe you should take over orchestrating"; "you can
still use neon agents on it tho" (= codex-lane engine antigravity, model neon). So: do not ask Wrysk to pick
between tuning dials or hand them prompts to relay; decide from the budget and report results. Method: balance
from the food pyramid down. Worker tools: /build/cubarium-tools. Dossiers on settled decisions only; no bellwing
life-history tuning meanwhile.

The ecology clocks were decided by Wrysk with neon (12-min day, 8-h year, lengthening dry seasons); never edit
that design/archive/direction-2026-12-08.md section on main (the series extends it).

## Pest review (Wrysk 2026-12-03; design/fauna.md, "The bellwing, the pest and the new bird")
Full write-up: design/rimling-bird-bellwing-2026-12-03.md. Proposals: /build/scratch/SPECIES/proposal-astra.md
(rimling) and proposal-fable.md (latchmote). In short: bellwings few and bird-like; a new swarming pest (the
RIMLING: name kept, ~1 g live, 3 stages, count-per-host sim, any leaf) is the bird's prey; colony loop:
pesticide sinks bellwings -> pest swarms eat crops. The bellwing stays the pollinator with a hummingbird life
(flower-patch territory, one nest, no larvae). The ~80 g territorial rimling hunter is a NEW bird species (own
art; name leaning "skewgaze", design/fauna.md, "The new bird, the skewgaze"). Swarm trigger: crowding + dense planting. The bird eats rimlings +
fruit; seedporter, tree-guard, lanternjaw and littershredder eat rimlings. Wrysk: 2 % leaf share; pesticide
harms bellwings too.
- Astra's budget fixes (/build/scratch/SPECIES/budget-fixes-astra.md): nectar 1,234 kg was POTENTIAL, not real.
  TODO: the pyramid tool reads FloraLedger::nectar_made. Larva food loss is small; spray via nectar residue.
- OPEN DESIGN ITEM (Wrysk's): the lanternjaw's niche. It must still lure bellwings; the lure also draws
  capgnawers; hunting it for orbs must have a consequence.
- Counts come from the pyramid.

## Bird art (Wrysk decides every look; promote nothing; follow the picture Wrysk reacted to)
Concept images: transparent PNG, NO glow. 4 jay-size voxel models + the new small bellwing KEPT in
art/gen/runs/bird-candidates-2026-12-04/ (untracked; working copies /build/scratch/BIRD/models/<label>/).
- Spoon tips OUT. SLAT-THROAT = Wrysk's favourite and the bird's working look (favourite, not canon): keep the
  offset pupils + tongue.
- THROAT (models/brief-slat-throat-scales.md): ONE oblong piece tapering into the breast (shape of concept G),
  raised scale-stitch-crochet scales (ref r4/ref/wrysk-scale-pattern-reference.png), growing out of the body.
  Built and shown 12-04 (slat-throat-throat-closeup.png, slat-throat-sheet.png; ball version in throat-ball/).
  Wrysk: 'looks good ... basically there'; scales too uniform (script-made pinecone); NO more nitpicking on the
  rough models, an artist's pass comes later. Throat concept pick 'probably J'
  (r4/gpt-r7-slat-throat-crochet-1.png) went to the model worker.
- BELLWING model (bell 10.5 cm, vanes 23 cm, models/bellwing/): palettes cobalt-cyan and cobalt + magenta lip
  (vivid-plum OUT). Colour from DIET ONLY (pigment from pink flowers, like flamingos; no inherited lines), shown
  as BLUSH-LIP (Wrysk's pick: lip, underside, band above the lip, vane edges go cyan->magenta; the bell stays
  cobalt; bellwing-blush-sheet.png, blush_bellwing.py).
- Ask: siphon built 8 cm vs the picture's 5.8. The in-game bellwing model and sim body were NOT changed then.
- The 256-voxel model limit is face packing (crates/cubarium-gpu/src/fine.rs:49), raisable.
- In-game bellwing look, Wrysk 2026-12-08 on /build/scratch/BELLWING-LOOK/bellwing-sheet.png: "everything in the
  picture looks fine to me". Kept as is: the vane film colours (grey-beige at half magenta, mint at full), the
  salmon 50:50 mix, the close-zoom vane pose, the 23 cm drawn size and the 0.4 s beat.
- Wall perch, Wrysk 2026-12-08: a bellwing landed on a wall turns its bell so the lip rests against the wall,
  "like a moth on a tree trunk" (today it stays upright, side-on). Being built on branch bellwing-wall.
- Sip distance, Wrysk 2026-12-08: leave it (0.4-0.7 m off the plant's root) and accept the size clash with block
  flowers until flowers get detailed models; then the bellwing should sip at the flower itself.

## Bellwing pigment: proposal ready to put to Wrysk (not yet said, not decided)
Pigment 0..1 per body. Only BLOOMCROWN nectar carries it (hot-pink vanes, the main nectar plant: nectar_per_s
6.3e-5 vs lanternberry 3.4e-5, which has blue leaves/orange lantern and no pigment; latticevine is tiny). Gain
per unit of bloomcrown nectar drunk, fade with a half-life of a few world days, young start at 0; knobs.
Renderer: one number per animal blending two palette rows.

## Stonecushion (from thread cubarium-a7, 12-03)
Wrysk 12-03: "id rather it do it when its ready" = fold STONECUSHION into the rebalance when ready. It is an
alien succulent (design/flora.md, "Ground cover looks"). The assessment then: already slow and
dry-site; missing: transpiration down several-fold, reserve_cap up ~2x, cure_* on (long cure_after_s, low
upkeep), light_half / establish_light_min up, defence_per_bite up mildly; optional small rock-support gate
(flora lib.rs stonecushion() ~2768). The look redraw is separate (MOSS-3). Since 12-05 the stonecushion work is
in thread cubarium-8f (design/ledgers/bird-year-stonecushion.md, branches rock-trial / stonecushion).
Wrysk 2026-12-08, bare rock: the stonecushion keeps to thin soil and does not root on fully bare rock ("A
works"). If it stays too sparse, letting it root on rock next to soil is the next option. Idea for later, not
planned: gravel and sand as kinds of ground between rock and soil.
Wrysk 2026-12-08, spread: clumps. Founders are placed in small groups and most spread is by runners, so a world
shows a few tight cushions on rock ledges, not lone plants dotted about. (Branch rock-trial: runners are half
the spread today, a placeholder; founders are single.)
Wrysk 2026-12-08, founder shade: fixed for every ground cover, so new worlds start with the founders each plant
asks for (turf asked 242 and got 92 on the trial); the starting balance of every new world shifts. Being built
with the clumps on branch stonecushion-2. Both merged 9302ae962.
Wrysk 2026-12-08, the stonecushion's niche: it stalled at 29 stands because turf takes the thin soil on rock
ledges. Answer: "B ... makes more sense. ... turf should not be able to grow without like close to a voxel of
soil." So turf struggles on thin soil (browns off and thins there in dry spells) and the stonecushion wins its
niche; the ecology rebalance tunes it. In this sim "thin" is the share of soil cells in a plant's root box (a
crack or pocket in rock), not depth: one voxel of soil is already 25 cm.

## Set aside by the balance thread (agent's own list, not Wrysk-parked)
Loftstrider pair; bellwing boom (who eats them?); recruitment run; independent tests for the pyramid tool
(census window reader, vitals pooling, founding scaling, land rescale).
