---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Handoff: glowcaps as troops on a hidden mycelium (mushrooms out of the open fields)

Written for a new builder thread, from Wrysk's direction of 2026-12-14. It is a plan, not a spec. The
representation and the looks are Wrysk's to choose and are not chosen.

## What this is, plainly

A fungus is a mycelium living unseen in the litter and dead wood of a patch of ground. Where it is well fed and
the ground is wet, it puts up a troop of mushrooms for a short while. The player finds troops by logs, under
trees and in caves, and sees them come and go; the open meadow has none. An ordinary game builds this as a
hidden amount kept per patch of ground, with a few visible clusters placed on it.

## Why

- Wrysk's world ("World 6 kept", autosave of 2026-12-14, day 10, a 64 m x 64 m map) holds 55,665 glowcap
  stands: 14 for every square metre of the map. Wrysk saw an open field covered in thousands of mushrooms, and
  they lasted the dry season there.
- Wrysk's standing direction (`design/flora.md`, "Glowcap and other fungi"): caves, dark overhangs and under
  trees; most of the fungus is mycelium; caps are a small share, flush after a wet spell and last about a game
  day; drying hurts it, not light.

## Why the fields fill today

Read from the code on main (7af03f7f7), not measured. The numbers are the derived rates on the game's clocks.

1. **Every turf face can hold and feed a fungus.** A face holds one plant and one fungus, and neither displaces
   the other (`crates/cubarium-voxel-flora/src/lib.rs:952`). Light never gates a fungus. The only food gate is
   `establish_substrate_min` 3.12e-4 (`lib.rs:3275`), and one turf face's own leaf litter is about 25 times
   that. Spores prefer dark faces but take any lit face that passes. Nothing spaces fungi beyond one a face.
2. **The mycelium cannot dry out in a dry season.** It pays its upkeep at a moisture of about 0.01, its reserve
   lasts about 10 world days with no income at all, and the first dry season is 2.5 days. The sun harms caps
   only, and not at all on wet ground (`sun_mycelium_loss_per_s` 0, `lib.rs:3254`).
3. **Caps are permanent, not a flush.** They stand full at any moisture above about 0.33, live about 2.3 days,
   and grow back from the eaten stub in about 100 s. In a wet jungle the ground is always damp enough.
4. **A fungus with no caps still draws a mushroom.** The stalk is baked as trunk, and trunk cells are always
   drawn (`crates/cubarium/src/voxel/model.rs:946`).
5. **Capgnawers cannot hold them.** They smell and eat caps only; a bitten cap is back in about 100 s.

The doc comments on `SpeciesConfig::glowcap()` disagree with the derived rates in places (the gate is written
as 0.02, starving as "about 2 game days"); trust the derived values.

Wrysk's world has `flora.groundcover_field` off, so its turf and moss are still one stand a face.

### Measured (2026-12-14, on copies of "World 6 kept")

The explicit save (day 8, 45,007 glowcaps) and its autosave (day 10, 55,665) lie inside the first dry season,
at its start and its end. Probe: `crates/cubarium/examples/glowcap_census.rs` (branch `glowcap-troops`); the
per-stand tables and the reading script are in `/build/scratch/GLOWCAP-TROOPS/`. Rates read from the loaded
save: caps regrow full in 120 s at moisture 0.7 or more, a cap lives 2.3 days, a full reserve pays upkeep for
10.4 days, and the plant step is 2 s.

1. **Confirmed.** 60 % stand in the open, 34 % under a taller plant's crown, 5 to 6 % under a roof. Two thirds
   share their face with turf or velvetpad and a fifth stand on bare faces. Only 5 % are dark (darkness 0.5 or
   more). The litter and wood in a stand's box is a median 80 to 120 times `establish_substrate_min` (its own
   face's litter alone 3 to 5 times, not 25), and litter is nearly all of it.
2. **Confirmed.** In the dry season 76 to 79 % of stands read moisture 0, yet 91 % of the day-8 stands lived to
   day 10 with their mycelium unchanged (median ratio 1.00), paying from the reserve (median 38 % left of what
   it held on day 8). 14,477 new stands came up meanwhile, mostly on velvetpad, bare and reed faces.
3. **Corrected.** On open ground the caps do fade in the dry season: median caps 44 % of full on day 8 and
   11 % on day 10, and the open-ground stands drawn fell from 81 % to 29 %. Under trees 59 % were still drawn,
   under a roof 90 %. The mycelium is untouched, so the caps are back within minutes of the rain, and they stand
   full wherever the ground stays damp.
4. **Wrong** on the plant-cell path: a stand whose caps are under 5 % of full draws nothing; drawing starts
   between 5 and 20 %. The fine-model path was not checked.
5. **Confirmed.** The 143 capgnawers (below their band of 200 to 400) ate 1.0 kg of caps and 3.6 kg of
   mycelium in the 2.3 days between the saves, against 13 to 16 kg of caps and 49 to 63 kg of mycelium
   standing.

**Cave glowcaps** (roofed, 5 to 6 %) have no litter or wood in reach and no reserve, yet keep their mycelium.
They live on a flow, with mass conserved: their shed caps fall to their own face as litter and are eaten back
next step (enough to pay upkeep), and spores from the rest of the map die in their box as litter (most of the
cap rebuild). So caves are fed by the fields' spore rain; with the fields gone they need their own food, the
dark seep (`dark_uptake_per_s`, off today under `substrate_required`). Probe:
`crates/cubarium/examples/glowcap_feed_probe.rs` (branch `glowcap-troops`).

Two cautions. The save carries a soil regression of 12-11 (the ecology rebalance topic is fixing it): upland
soil sits at wilting point through the wet seasons too, so moisture here reads drier than intended, and a
wetter meadow will feed its glowcaps more, not less. And the litter by an open-meadow glowcap is about 70 % of
what lies under trees (box medians 24 and 34 g), so food alone does not tell meadow from forest.

## Wrysk's direction (2026-12-14)

- Mushrooms stand in troops, not across fields.
- Ideas, none chosen: more mushroom sizes; a troop that is a single stand; the fungus as a kind of ground
  cover; or another form that keeps how far the mycelium reaches, with one troop for each network, which grows
  and spreads in its area according to the network's health.

## Proposal: for the builder thread to bring to Wrysk, one choice at a time

**The form.** Two ways to build Wrysk's idea:

- A. *A hidden mycelium in the ground, with troops on it.* The mycelium is an amount kept on each face of
  ground, as the glassfilm's film already is (`Ground`, `lib.rs:751`; it grows, spreads to neighbouring faces,
  dies to litter and is grazed). Joined faces are one network. A network puts up troops at a few spots, the way
  a latticevine bloom hangs its fruit in a few bunches (`crates/cubarium-voxel-flora/src/bloom.rs`); the number
  and size of the troops follow the network's mass and health. My suggestion: the code has both halves
  already, and it takes tens of thousands of stands out of the plant step.
- B. *One stand for each network.* The stand stays, but stands for a whole troop, its reach grows with its
  mass, and networks keep each other out.

**Where troops stand.** Each of these is a cause the world has, not a cap:

- *Food.* A network's mass follows the litter and dead wood in its reach, and it fruits only above a real mass.
  Thin meadow litter then carries a faint, unseen mycelium and no troop; logs, the floor under trees and cave
  floors carry troops. Whether glowcaps should feed on leaf litter at all, or only on wood and tree litter as
  the trees' companions, is a question for Wrysk.
- *Drying.* Dry ground and sun shrink the mycelium within the length of a dry season, so open ground loses it
  and damp shade keeps it.
- *The flush.* A troop spends a store the network must build up again, so troops come up after rain and are
  gone in about a game day, even where the ground stays damp.
- *Drawing.* Nothing is drawn for a network with no caps up.

**The looks**, with pictures, are Wrysk's: the mushroom sizes, what a troop looks like, how big the biggest
may be (`design/flora.md` keeps the idea of large fungal stands).

## What it touches

- Animals that read a glowcap as one stand: the capgnawer's scent and bite (`crates/cubarium-voxel-fauna/src/
  senses.rs`, `hunt.rs`, `body.rs`, `step/act.rs`), the flora calls `fungus_at`, `edible_mycelium` and
  `take_mycelium`, and the web model. A troop is a bigger, rarer meal, so capgnawers will have to travel.
- The ecology rebalance topic holds the capgnawer's band (200 to 400) and has not yet measured the caps'
  supply. Tell it before the food changes.
- Drawing: the candle glow and the fine plant path read glowcap stands.
- Saves: form A changes the plants' saved layout. Ask Wrysk what should happen to "World 6 kept".

## First steps

1. Measure on a copy of the save, for each glowcap stand: the plant on its face, sky and darkness, mycelium
   against its capacity, caps against full, reserve, moisture, the litter and dead wood in its box, and deaths
   by cause through a dry season. This confirms or corrects the five causes above.
2. Pictures of the form and of a troop, for Wrysk's choice.

## How to check

On a grown world of the game's settings: no troop on open turf away from wood; troops by dead wood, under trees
and in caves; a troop stands about a game day and none stand late in a dry season; they return with the rain;
capgnawers stay inside their band.
