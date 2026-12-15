---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Handoff: plants that stand apart, from one general rule

Written for a new thread, from Wrysk's direction of 2026-12-14. It is a plan, not a spec. Nothing in it is
measured yet; the first step is the measurement.

## What this is, plainly

A plant is a solid thing that needs its own light, water and room. A plant that a bigger neighbour shades or
out-drinks runs at a loss and dies, so grown plants end up about as far apart as their own size, with no
spacing number written for any species. Where the ground is dry they stand further apart and open ground shows;
where it is wet they stand as a thicket. An ordinary game would place plants with a minimum distance for each
kind; Wrysk asked for the emergent version if it can be had, and the sim already has most of its parts.

## Why

- Wrysk watched a Veilhound's kill and could not see it for the plants, and then saw how dense the whole world
  is. Their world ("World 6 kept", autosave of 2026-12-14, day 10, a 64 m x 64 m map) holds 8,614
  lanternberries (0.9 m across when grown), 8,351 siphonreeds, 6,442 bloomcrowns, 1,995 umbrellafronds and 190
  vaulttrees. Grown, the lanternberries alone would need about 5,200 m2 of a 4,096 m2 map.
- For play: with thousands of berry bushes no single bush matters, and a colony could never take too many.
- Fewer plants are also the largest saving left for the plant step and the plant drawing
  (`design/tasks/performance.md`).

## Wrysk's direction (2026-12-14)

- Fewer plants, spaced wider, in groves and beds with open moss and grass between.
- All the plants, not only bushes and reeds.
- The rule should ideally be a general mechanism from which spacing emerges, not a number tuned for each
  species.

## Why plants crowd today

Read from the code on main (7af03f7f7) with arithmetic on the default clocks; not measured on a save.

1. **A plant earns 15 to 24 times its upkeep in full light.** Income is derived at the world's productivity
   (`p_world` 18) and upkeep at the biomass reference (`P_BIOMASS_REF` 3):
   `crates/cubarium-voxel-flora/src/derive.rs:141-147`, set by ECO-C4a (05f8df57f). So a lanternberry pays its
   way on 1.6 % of open-sky light (bloomcrown 1.9 %, umbrellafrond 0.6 %, siphonreed 3.0 %). Every kind of
   competition has to take about 95 % of a plant's income before anything dies or a seedling is refused.
2. **So shade does not thin.** One grown lanternberry crown passes 41 % of the light; a seedling still pays
   under four stacked crowns and is refused under five (`canopy_pays`, `step.rs:6061`).
3. **Root water is shared on paper only.** The drink is split by demand over the root box, but a plant's income
   reads the soil's moisture from before anyone drank (`step.rs:2747`); what it actually got is only recorded.
   Root boxes do not grow with the plant. Minerals are one pool a face, never shared and never short.
4. **Crowns need no room.** Any number of crowns may fill the same space.
5. **Losers do not die.** A grown lanternberry in total darkness takes about 37 game days to die, and no plant
   dies of age. Seeds fall within half a metre of the parent and lie ready for 8 hours, so any gap refills.
6. **Nothing eats seeds or seedlings**, and leaf-eaters always leave a plant 15 % of its leaves.

What is left as the limit is one plant a face: 64 to the square metre.

## Proposal: the general rule, in the order to try it

1. **A real margin.** A plant should need a real share of full light to stay alive, as real ones do (roughly a
   tenth to a quarter for sun plants, less for shade plants), not a fiftieth. This is one rule for all species:
   upkeep derived at the same productivity as income. A species' shade tolerance stays a trait it already has.
   It also makes losers die in days, since the same upkeep drains them. My arithmetic says it costs about a
   tenth of the plants' net output; check it.
2. **A crown shades as a real crown does**, so a seedling under one grown crown of its own kind cannot grow up
   (porosity halves the leaf area today), and the seedling's gate asks whether it can grow up, not only whether
   it breaks even on its first day.
3. **Crown room.** Two crowns cannot hold leaves in the same space: a plant's leaf capacity is the free part of
   its crown (`grow_stand_cause`, `step.rs:4824`; the pair loop in `light_per_stand` already visits every
   overlapping crown).
4. **Root water that is really shared.** Income follows the water a plant got, the root zone grows with the
   plant, and the bigger plant drinks first. Then dry ground carries few plants, wide apart, and the dry season
   is when the crowded ones die. This is the part that makes open ground, and not only bushes that do not
   overlap.
5. **Eaters of seeds and seedlings**, as a role, with the ecology rebalance; later, and only if gaps still
   refill too fast.

Ground cover (springturf, velvetpad) stays a carpet: it is the floor. Mushrooms are their own handoff
(`design/handoffs/glowcap-troops-2026-12-14.md`).

An abstract regulator (a crowding death, a density cap, a spacing number) would ship only as a switch that is
off (`WORKING_POLICY.md`, "Balance through roles"). Nothing above is one.

## What it puts at risk

- Every animal's numbers rest on what the plants make. The ecology rebalance topic is tuning those now
  (`design/tasks/ecology.md`, "Ecology rebalance"; plants fix about 2,580 kg a day there and animals eat 8 % of
  the leaf). Tell it before production changes, and read the pacing work that set the margin first:
  `design/handoffs/ecology-12m-pacing-blueprint-2026-12-02.md`, `design/handoffs/eco-c4a-build-handoff-2026-12-03.md`.
- Spacing by light alone gives bushes about a crown apart: still closed cover seen from above. Open ground
  needs step 4, shade under trees and enough leaf-eaters (12 frondgrazers in the save; the rebalance's band is
  50 to 80). Say this to Wrysk with the first pictures.

## First steps

1. **Measure on a copy of the save.** The example `shade_probe` (`--save DIR`) recomputes light from a save,
   counts the stands that cannot pay and does a static thinning; its vaulttree-only parts need to take any
   species (`vault_count` has the nearest-neighbour and under-a-crown counts, also vaulttree-only). For each
   species: nearest neighbour by size, crowns stacked over each stand, the spread of light and moisture, how
   many sit near break-even, deaths by cause, seedlings refused. Also the save's own stored settings, which may
   differ from the defaults used above.
2. **Predict before running.** With the static thinning, count what would stand at three or four margins
   (step 1 of the proposal), with and without steps 2 and 3. No ecology run is needed for this.
3. **Show Wrysk the densities.** The same views of their world thinned to each prediction, side by side; the
   density is a look and theirs to choose.
4. Then build to the chosen one, a step at a time, each with a short check on a grown save
   (`WORKING_POLICY.md`, "Verification runs").

## How to check

On a grown world of the game's settings: nearest grown neighbour of a species is about its crown's width on wet
ground and wider on dry; open ground exists away from water; no species is lost; the animals stay in the
rebalance's bands, or the rebalance has new bands for the new plant output.
