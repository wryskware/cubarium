---
design_status: proposal
last_reviewed: 2026-12-14
decision_refs: []
---

# Glowcap troops: the build plan

A glowcap is a mycelium living unseen in the litter and dead wood of a patch of ground; where it is well fed and
the ground is damp it puts up one troop of mushrooms for about a game day. It is built the plain way: a hidden
amount kept on each ground face, a short list of networks, and one visible cluster placed on each network.

Wrysk's decisions (2026-12-14) are in `design/flora.md`, "Glowcap and other fungi"; the measurements are in
`design/handoffs/glowcap-troops-2026-12-14.md`. Line numbers below are this worktree's
(`/build/cubarium-worktrees/glowcap-troops`). Every default here is a first value with its reason, not a tuned one.

**Chosen by Wrysk since (2026-12-14):** the troop's shape is the scattered troop (see "Drawing").
**Open with Wrysk; each has a slot below and nothing here decides it:** the mushroom sizes and the biggest
allowed (S2, now chosen: see "Drawing"), what happens to "World 6 kept" (S3, now chosen: see "Saves").

## The state

**On each ground face** (`Ground`, `crates/cubarium-voxel-flora/src/lib.rs:751`), four fields beside the film's,
all `#[serde(default)]` and written only where not zero:

- `myc`, `myc_mineral`, `myc_energy`: the mycelium on the face, kg dry, with its mineral and energy as the film
  keeps its own. Three numbers, not one, so the books close when a knob changes under a save.
- `net: u32`: the network that owns the face, 0 for none. `myc > 0` exactly where `net != 0`.

**The networks** (`Flora::networks: Vec<Network>`, new, saved; the id is the index plus one; a dead network's id
is reused lowest first):

- `store` (organic, mineral, energy): the fruiting store, filled by its faces, spent on a troop.
- `wet_s`: how long the network has been wet without a break. `flushes: u32`: how many troops it has put up.
- `home: Site`: its richest wet face at the last pass, where a troop comes up and where its store falls as
  litter if it dies.
- `troop: Option<Troop>`: `site`, `caps` (organic, mineral, energy), `peak` (the most caps it has held), `age_s`.

**Derived, never saved:** each network's faces, mass, capacity, mean wetness and richest wet face (summed while
the faces step, see "Order and threads"; rebuilt by one pass over the ground on load); the faces a troop covers
(`FxHashMap<Site, u32>`, a few thousand entries); and the troop's caps as drawn, one pure function of
`(world seed, net, flushes, peak, caps)` that the animals' footprint and the renderer both call.

A network is an individual: its id spreads with its mycelium, and a face takes mycelium only from its own
network. A network cut in two by drying stays one individual in two patches, with one troop.

## The rules

Clocks: a world day is 720 s, the plant step 2 s at 1x, a bio year 40 days (so a world day is about 9 real
days), the dry season 2.5 days growing to 6, every 9.5 days. Rates are per second at these clocks and are set in
`derive.rs` from `EcologyClocks::day_s`, as the glowcap's are today (`derive.rs:183`).

Each face holding mycelium reads, once a plant step: `w`, its wetness (the glowcap's moisture ramp, `wilt_water`
to `full_water`, of the face voxel's available water, never under `dark_damp · darkness`); `sun` (sky × canopy
transmission × daylight, the film's read); `darkness` (the glowcap's ramp of sky).

1. **Capacity.** `K = k_litter · litter + k_wood · dead_wood + dark_capacity_per_m2 · area · darkness`, of the
   face's own pools. A log face holds twenty littered faces' worth, so networks centre on logs.
2. **Food.** The face wants `upkeep_per_s · m` (upkeep), then `growth_per_s · w · m · (1 − m/K)` (growth), then
   `fruit_per_s · w · m` (fruiting, only while its network's store is under its cap), times `dt`. It is paid
   from the face's litter and dead wood pro rata, `yield` of what is taken becoming tissue and the rest respired
   at once, up to `uptake_per_s · w · m · dt` and never more than half of either pool in a step. Unpaid upkeep
   is respired out of the mycelium. Fruiting moves tissue from the face to the network's store.
3. **The seep.** In the dark the same wants are also paid by `seep_per_s · darkness · w · m · dt` of drip water,
   booked as today's seep (`step.rs:4882`, `seep_organic_in`). This replaces `substrate_required`.
4. **Drying and sun.** Under `dry_below` wetness the face loses
   `(dry_death_per_s + sun_death_per_s · sun) · (1 − w/dry_below) · m · dt` to its own litter. Mycelium over
   `K` (its litter rotted away) loses `over_death_per_s` of the excess. A losing face under `gone_per_m2` dies
   whole and its `net` clears, as a dried film does (`film.rs`, "gone").
5. **Spread.** A wet face gives each of its four neighbours holding less
   `spread_per_s · w · m · dt` (at most half the difference, at most the neighbour's room under its `K`), if the
   neighbour has capacity and is its own network's or nobody's. A face nobody owns takes the id of the first
   network to reach it; a later network's move that step is dropped. This is the film's spread
   (`film.rs:460`) plus the owner.
6. **The flush**, once a plant cycle for each network: `wet_s` grows while its mean wetness is at least
   `flush_wet` and returns to 0 under `dry_below`. A network with no troop puts one up at `home` when its store
   reaches `min(max(troop_min_kg, store_cap_share · mass), troop_max_kg)` and `wet_s ≥ flush_wet_s`. The troop
   takes the store over `troop_rise_s`. After `troop_life_s` its caps die to the litter at its site over
   `troop_fade_s`; on drying ground they die sooner, by rule 4 times `cap_dry_factor`. A store over its cap
   (the network shrank) dies to the litter at `home`.
7. **Spores.** A troop that reaches its peak casts `spore_tries` spores, each to a face drawn within
   `spore_reach_m` (seeded by world seed, net, flush and try). A spore founds a network where the face is
   nobody's, has capacity and `w ≥ found_wet_min`: `inoculum_kg` moves from the troop's caps to the face under
   a new id. Nothing else of the glowcap's spores, seed bank or lottery remains.
8. **Death.** A network whose faces counted none over a whole cycle is dead: its store and caps go to the litter
   at `home` and its id is freed.
9. **A new world** founds networks on the best faces `found_spacing_m` apart (dark faces and faces with the
   most dead matter first): a disc of `found_radius_m` at capacity and a half-full store, booked
   `seeded_organic_in`.

**Knobs:** a new `FloraConfig::mycelium: MyceliumConfig`, serde by name, a registry row each (`flora.mycelium.*`,
`crates/cubarium-voxel-flora/src/registry.rs`). It reads the glowcap's species row only for what that row already
holds and others read too: `n_tissue`, `energy_density`, the darkness ramp and `dark_damp`, `wilt_water`,
`full_water`.

| Knob | Default | Why |
| --- | --- | --- |
| `k_litter` | 0.10 kg/kg | Fungal mass is 1 to 10 % of colonised litter; the top, so the eaters' food is real. A littered face (3 g) holds 0.3 g, 19 g/m² |
| `k_wood` | 0.03 kg/kg | Wood rots 12 times slower and only its surface is in reach. A 200 g log face holds 6 g |
| `dark_capacity_per_m2` | 0.020 kg/m² | A cave floor carries what a littered forest face does |
| `growth_per_s` | 0.004 | Doubles in 173 s on wet ground: an inoculated face fills in about a day |
| `upkeep_per_s` | 2.0e-4 | 14 % a day (1.6 % a real day). Today 6.7e-5, which is the ten-day reserve |
| `fruit_per_s` | 3.5e-4 | A wet network sends a quarter of its mass a day to its store: about 3 kg of caps a day on the map |
| `uptake_per_s` | 0.012 kg/kg/s | Pays upkeep, fruiting and full growth at the yield: (2e-4 + 3.5e-4 + 4e-3) / 0.4 |
| `yield` | 0.4 | Today's `substrate_yield` |
| `seep_per_s` | 0.002 | Pays upkeep and fruiting (5.5e-4) at darkness 0.5 and wetness 0.6, with a little left to spread |
| `spread_per_s` | 8.0e-4 | A front of about 0.37 m a day on wet ground (the lattice front for this rate and the growth rate): a network crosses 2 m in the wet stretch of one cycle |
| `dry_below` | 0.3 | Today's `cap_flush_dry` |
| `dry_death_per_s` | 3.2e-4 | Bone dry in shade: half gone in 3 days, so a forest network keeps about half through a 2.5-day dry season |
| `sun_death_per_s` | 0.003 per unit sun | Dry open meadow (sun 0.52): half gone in half a day, 3 % left after 2.5 days, which is under the floor |
| `over_death_per_s` | 0.002 | Mycelium whose food is gone follows it down in minutes |
| `gone_per_m2` | 5.0e-4 kg/m² | 8 mg a face, 3 % of a littered face's capacity |
| `graze_fraction` | 0.5 | Today's `mycelium_graze_fraction` |
| `store_cap_share` | 0.75 | With `fruit_per_s`: a store fills in 3 wet days, so a troop stands one day in three |
| `flush_wet`, `flush_wet_s` | 0.6, 90 s | Three game hours of wet ground: a wet spell, not a shower's edge |
| `troop_min_kg` | 0.012 | One small cap and its buttons (S2); needs a network of about 16 g, 0.85 m² of forest floor |
| `troop_max_kg` | 0.10 | The healthiest troop (S2, chosen): one 45 cm cap, two 23 cm, four 16 cm, four buttons, about 98 g |
| `troop_rise_s`, `troop_life_s`, `troop_fade_s` | 120, 720, 90 s | Up within a night (today's caps regrow in 120 s); one world day; gone in minutes |
| `cap_dry_factor` | 6 | Caps on drying ground wither six times as fast as the mycelium under them |
| `spore_tries`, `spore_reach_m` | 4, 8 m | A troop reaches the next grove; most spores land on owned ground and do nothing |
| `inoculum_kg`, `found_wet_min` | 1.5e-5, 0.3 | Twice the floor; damp enough to grow |
| `found_spacing_m`, `found_radius_m` | 2.0, 0.5 m | The first networks are a couple of metres apart, as leaf-litter fungi are |
| `troop_radius_m` | 0.125 to 0.6 m | Wrysk's shape and sizes: a small troop a quarter metre across, the healthiest (11 caps) about 1.2 m, wider with health (from `troop_min_kg` to `troop_max_kg`) |
| `cap_mass_kg` | [0.0004, 0.003, 0.009, 0.067] | S2, chosen: button about 8 cm, 16 cm, 23 cm, 45 cm, by height cubed against the 3 g of the 16 cm cap |

**Predicted on Wrysk's 64 m map** (276,000 faces; today 55,665 stands, 49 to 63 kg of mycelium, 13 to 16 kg of
caps), assuming a quarter of the map is shaded, littered floor, 100 to 150 m² is dark, and a network holds about
4 m². Neither area was measured; the first probe reads both before it runs.

| | Wet season, some days in | Late in a 2.5-day dry season |
| --- | --- | --- |
| Networks | 250 to 350: most under trees, 25 to 40 in caves, a few tens of small ones at meadow edges | The same under trees and in caves, thinner; none left in the open meadow |
| Troops standing | 60 to 90: 45 to 65 under trees and by logs, 8 to 13 in caves, 0 to 15 in the meadow and only after about 5 wet days running | 8 to 15, nearly all in caves, the odd one on ground that stayed damp |
| Mushrooms drawn | 400 to 700 (a troop is 20 to 60 g, 4 to 9 caps) | 50 to 100 |
| Mycelium | 14 to 19 kg | 7 to 9 kg, about half the forest's and all the caves' |
| Caps | 2.5 to 4 kg standing, about 3 kg built a day | 0.3 to 0.6 kg |
| Litter eaten | 15 to 20 kg a day (today 28), of a leaf fall estimated at 240 kg a day from the litter standing and its decay rate | under 5 kg a day |

Levers if the picture is wrong: more or fewer troops at once is `fruit_per_s` against `store_cap_share`; bigger
territories and fewer, bigger troops is `found_spacing_m` and `spore_tries`; meadow troops are `sun_death_per_s`.

## What the capgnawers eat

- **They smell** troops (strongly, by caps) and edible mycelium (weakly, by amount on the face): one fungal scent
  field with two sources, as today's emits caps first and then exposed mycelium (`senses.rs:969`).
- **They eat** a troop's caps from any face the troop covers, and the mycelium of the face they stand on, up to
  `graze_fraction` of it, anywhere it grows. Caps only would not feed them: the mycelium is four fifths of what
  they eat today.
- **Eggs** go within `egg_fungus_radius_m` of a face with edible mycelium, not of standing caps, so the young
  hatch on a living network whether or not its troop is up. The alternative, eggs only at a troop, makes
  breeding follow the rain and risks young hatching after the troop has gone.
- **The budget.** Measured: 143 capgnawers ate 4.6 kg of fungus in 2.3 days, 14 g a head a day, so the band of
  200 to 400 asks 2.8 to 5.6 kg a day. Wet season supply: about 3 kg of caps a day, and 7 to 9 kg of edible
  mycelium that regrows within a quarter day where it is grazed (at most about 10 kg a day). That covers the
  band. A troop is a big meal against their bite scale (`Gut::of(0.02, 120.0)`) and a grazed face a thin one, so
  intake a head is the number the first probe must read, not assume.
- **The pinch is the dry season,** which today's fungus does not feel: no caps outside caves, and half the forest
  mycelium with no regrowth. 200 to 400 capgnawers need 7 to 14 kg in 2.5 days against about 4 kg of edible
  mycelium, the caves and their half-yield litter. Expect them to dip in a dry season and to fall in a 6-day
  one. The ecology rebalance topic holds their band and must be told before the switch (package 4).

## Books, order and cost

- **Conservation.** Every path moves a triple (organic, mineral, energy) with `take_pool`, as the film does.
  Growth draws `n_tissue` from the food's own mineral, then from the face's pool, and is capped by what can be
  paid. Respiration returns mineral to the face and books `respired_out` and `heat_out`. Death goes through
  `add_litter_cap` (`step.rs:5575`). New ledger lines beside the film's (`lib.rs:5043`): `myc_grown`,
  `myc_uptake_by_pool`, `myc_respired`, `myc_to_litter`, `myc_taken`, `caps_built`, `caps_to_litter`,
  `caps_taken`. The standing-stock sum (`lib.rs:5215`) adds the faces' mycelium, the stores and the caps.
  A dug or removed face takes its mycelium with it as its film goes (`edit.rs:481`, `step.rs:1261`); a troop
  whose site is dug ends, its caps in the same parcel.
- **Order and threads.** The mycelium steps in the plant step's finish after the film (`step.rs`,
  `finish_step`), on the slice's own faces with the slice's `dt`. Each face's reads and wants are computed in
  pieces on the workers from the step-start state and returned as values. Moves, store deposits and the
  networks' sums are claims applied on one thread in site order, so results do not depend on the thread count.
  Across a slice edge a face reads its neighbour as that neighbour's last step left it, as the film does.
- **The network pass.** The sums are gathered while the slices step and close when the cycle wraps; then one
  serial pass in id order does rules 6 to 8. It reads sums at most one cycle old and never walks the ground.
  A cycle cut short by a speed change skips its pass.
- **Cost, by counts.** Out: 55,665 of 242,254 stands (23 % of every per-stand pass and of the renderer's stand
  list), their 27 ground lookups each in the feed walk (1.5 million a cycle, 37,600 a tick), their spores and
  seed-bank lottery (14,477 germinations in 2.3 days). In: 60,000 to 90,000 faces a cycle, 1,500 to 2,300 a
  tick, each one wetness read, one light read and four neighbour lookups (about 10,000 lookups a tick), and a
  pass over about 300 networks a cycle. `Ground` grows by 28 bytes a face, 7.5 MB. Lists and maps are
  `FxHashMap` or sorted `Vec`s searched as the ground is. Package 1 confirms with one timing job on a copy of
  the save, before and after, and reports the counts first.

## What leaves, and what replaces it

| Today | After |
| --- | --- |
| Glowcap stands, `FaceLayer::Fungus` (`lib.rs:980`), `Trophic::Saprotroph`, `Ground::sprouting_fungus` | Gone. `Species::Glowcap` stays as the fungus's name (ledger columns, palette rows, model keys, GPU species index) with a species row that founds nothing and never germinates |
| The saprotroph's feed and box walk (`step.rs:3487` to `3920`), its income, seep and gate (`4831` to `4882`, `5145`, `5370`), the sun on caps (`5160`) | The mycelium step (new `mycelium.rs`). The species row loses its saprotroph-only knobs (`substrate_*`, `sun_cap_*`, `sun_mycelium_loss_per_s`, `cap_flush_*`, `wood_max_per_substrate`, `establish_substrate_min`, `propagule_cap_share`, `dark_uptake_per_s`, `dark_establish_min`, `dark_spore_bias`, `dark_founder_share`); saves drop them with a note |
| Spores, the glowcap's seed cohorts and lottery (`seeds.rs:652`, `1682`, `2470`; `Dispersal::Spores` stays for the velvetpad) | Rule 7 |
| `FloraView::fungus_at` (`lib.rs:6074`), `edible_mycelium(&Stand)` (`6079`), `Flora::take_mycelium` (`7755`), `glowcap_founder_light` (`7390`) | `troops()`, `troop_at(site)`, `edible_caps(net)`, `edible_mycelium_at(site)`, `troop_caps(&mut Vec<CapDraw>)`; `take_caps(net, want)`, `take_mycelium(site, want)` on the ground pool; `found_mycelium(world)` |
| Fungal scent from stands (`senses.rs:969`) | From troops and from ground entries holding edible mycelium, scanned as the litter field scans the ground |
| `Meal::Stand` in the fungus place and `Meal::Mycelium` on a stand (`body.rs:5136`, `5254` to `5275`); `Food::face_layer` and `Food::of_stand` (`fauna/src/lib.rs:3848`, `3855`); `hunt.rs:368`; the bite (`step/act.rs:3243` to `3437`) | `Meal::Troop { net }` and `Meal::Mycelium { site }`; cap tissue becomes a food found on the ground, not on a stand; the books (`eaten_mycelium_by_founder`, cap tissue by plant) keep their lines |
| Egg sites (`step/births.rs:1936`, fauna `edit.rs:676`), light beacons keyed by stand (`light.rs:1083`, `1186`, `1466`) | A face with edible mycelium; `Source::Troop { net }`, lit while it holds caps. Package 2 checks whether saved animal state names a stand as a beacon; if it does, the fauna schema bumps too |
| Dens reading the glowcap's darkness (`step/begin.rs:64`, `found/checks.rs:431`, `session/src/map_hand.rs:275`) | Unchanged: the darkness ramp stays on the species row |
| Founding and its gates (`voxel-sim/src/found.rs:334`, `habitat.rs:3863`, the founder counts), the feeding arena's cap patch (`arena.rs:1006`, `1075`, `1112`) | Rule 9; the arena's cap patch is a founded troop |
| The web model's fungus place (`webmodel/src/flora/{model,census,stand,zones}.rs`, `fauna/model.rs:332` to `378`, `lint.rs:252`), census columns | A zone's mycelium pool and caps pool under rules 1 to 4 and 6, no spread; census columns `myc`, `net`, troop count and caps |
| Drawing from stands (`cubarium/src/voxel/stand.rs:455`, `556` to `640`, `691` to `710`; `stand_delta.rs:616`, `641`, `697`; `candle.rs`; `fine_plants.rs`; `sink/gpu/voxel.rs:4995`, `5084`, `5289`) | "Drawing" below |
| The click pick (`session/src/session.rs:3167`) | Names the troop under the pick ("glowcap", its caps and its network's health as mass over capacity). No drone or HUD text names glowcaps beyond the field guide (`game/data/field_guide.md`), which wants a new paragraph once the look is chosen |
| Glowcap stand tests (`glowcap3_*`, `glowcap_budget`, `glowcap_sun`, `testpass4_glowcap`, `spore_gate_indep`, `shared_face`, `tests/it/{glowcap,cap_spores,decay_glowcap,dark_and_tall}.rs`, and about 30 fauna test files that seed a glowcap stand) | Deleted where they test the stand; rewritten to found a troop where they test an eater |

## Saves

The flora state is written by field name (`snapshot.rs`), so the new fields load anywhere. The switch still
changes what the saved plants mean (glowcap stands nothing can step), so `SCHEMA` goes 49 to 50 in package 4,
with `no conversion: flora schema 50 refuses 49 saves` in the commit. No loader code for old saves
(WORKING_POLICY.md "Merge and iterate"). Save size falls: 55,665 stands and their spore cohorts leave, four
short fields arrive on the faces that hold mycelium; package 4 reports the measured size.

**S3, "World 6 kept": Wrysk chose A, drop and grow back (2026-12-14).** The options were:

| | What Wrysk sees | Cost |
| --- | --- | --- |
| A. Drop and found again (chosen) | The world loads with no mushrooms. The first troops come up at founder spots within a wet day or two and the networks fill in over a week. The stands' 84 kg falls as litter where it stood | A throwaway converter, about 100 lines, run once on a copy and then deleted. Mass conserved by the stands' own death path |
| B. Turn the stands into mycelium | Mycelium everywhere at three to five times the new capacity, dying back to litter over the first day; the meadow's dries off in the dry season the save is in. Network shapes come from cutting patches on a grid, not from growth | About 250 lines of throwaway code and its books. After two days it looks like A |
| C. No conversion | The new build refuses the save and a new world is founded | None; the kept world is lost to the current game |

A and B write a converted copy to a new folder; putting it among Wrysk's saves is their move or their go.

## Drawing

A troop is drawn as its caps, and nothing is drawn for a network without one. The flora gives the presenter
`CapDraw { id, site, size, fill, lit }` for each cap, from the one layout function. The presenter adds each as a
draw-only glowcap after the real stands, the way a fungus is already drawn as a copy on another face
(`stand.rs`, `Drawn::As`), with an id from a range no stand uses (`1 << 63 | net << 8 | slot`). The baked models,
the fine path's grow-in and shrink-out, the lip and the candle then work as they do, each cap with its own
candle. The cave light reads the same list. The presenter indexes stands by position in places (the candle
curves, `flora_changes.rs`): the caps get a range of their own there.

- **The shape (Wrysk 2026-12-14): the scattered troop.** Caps spread over about half a metre, the biggest in
  the middle and the smallest at the edges, each mushroom reading on its own, and a healthier network spreads
  wider. So the layout puts each cap on a face of its own within the troop's radius of its site, no two on
  touching faces while free faces remain, sizes falling from the middle outward; the radius runs from the
  low to the high `troop_radius_m` with `peak` (what a wet, well-fed network's store had to give). A cap whose
  face holds a plant stands one face over, as a fungus does today (`stand.rs`, `drawn_site`). Eaten or faded
  caps go from the edge inward. One layout, no shape switch.
- **S2, the sizes (Wrysk 2026-12-14):** a healthy troop's centrepiece is about 45 cm tall, with today's 23 cm and
  16 cm caps around it and buttons at the edges; a healthy troop of 11 caps spans about 1.2 m (wider than the
  0.5 m first guessed: 11 caps of these sizes do not fit closer without touching). `cap_mass_kg` has one entry per
  size; the 45 cm cap and the button each need a fine model baked at that size (package 3), not today's
  scaled. Mock-up: `art/gen/runs/glowcap-troops-2026-12-14/troop-sizes-sheet.png`.

## Build packages

Branches come off `glowcap-troops`. Package 1 merges to main alone (nothing founds a network yet). Packages 2,
3 and 4 merge together as the switch. Probes and timings are labd jobs the worker writes and hands back.

1. **MYC-FIELD** (flora crate; Opus high; about 1,400 lines and its tests). New `mycelium.rs`; the `Ground` and
   `Network` state; `MyceliumConfig`, its registry rows and `derive`; the ledger lines and stock sum; the hooks
   in `finish_step`, `edit.rs` and the removed-face path; `found_mycelium`; the view and take calls of the table
   above. Interface to 2, 3 and 4: those calls and `CapDraw`.
   - Probe (`examples/mycelium_probe.rs`, on copies in `/build/scratch/GLOWCAP-TROOPS/saves`): first at t = 0,
     the wetness of ground faces by habitat and the shaded and dark areas; stop there if shaded ground reads
     dry in the wet season (the soil regression of 12-11). Then glowcap stands dropped to litter, networks
     founded, animals off, 4 wet days and a dry season: networks and their sizes, front speed, mycelium by
     habitat, troops standing by habitat each quarter day, litter eaten, the books closing, and the counts and
     timing of the plant step before and after.
   - Independent tests (test-author): the three books close through growth, starvation, drying, spread, a flush,
     a fade, a spore and a bite; two networks on uniform litter never share a face; one thread and eight give
     the same state; a dry sunny face is gone in the time its knobs give and a shaded one outlasts it by their
     ratio; no flush on dry ground however full the store, one after `flush_wet_s`, the next not before the
     store refills; a dark bare face holds mycelium on the seep and a lit bare one loses it; spread stops at
     ground without capacity; a dead network returns everything to litter and frees its id; at most one troop a
     network; a save round trip rebuilds the same sums.
2. **MYC-EATERS** (fauna crate, the arena; Opus high; about 600 lines and a large test rewrite). The scent
   sources, `Meal`, the bite, egg sites, beacons, the fauna tests that seeded a stand.
   - Probe: a copy of the save through package 1's conversion with animals on, 3 days: intake a head by caps and
     mycelium, where capgnawers stand, births, the cross-layer books.
   - Independent tests: a capgnawer finds a troop by scent from outside its footprint; a bite on any covered
     face takes from the troop's pool and books cap tissue; a mycelium bite stops at `graze_fraction`; no bite
     across a ledge; an egg needs edible mycelium in its radius; a beacon is lit only while the troop holds caps.
3. **MYC-DRAW** (renderer worker; about 500 lines). "Drawing" above, the click pick, the cave light.
   - Check: headless pictures of a founded troop at three sizes, of one fading, and of a cave at night; no cap
     drawn for a network without a troop; Wrysk playing it is the test of the look.
4. **MYC-SWITCH** (sim and flora; Opus high; about 400 lines and the converter). Founding by rule 9 and its
   gates; glowcap stands no longer founded or germinated; `SCHEMA` 50; S3's converter if Wrysk picks A or B.
   Tell the ecology rebalance topic first.
   - Independent tests: a new world founds networks on dark and littered ground and none on bare lit rock; a
     schema 49 save is refused by name; the converter's output holds the input's mass.
   - Merge check, on the three merged: the handoff's "How to check" on a grown world, in pictures and counts
     against the table above.
5. **MYC-CLEAN** (flora, fauna, tests; Opus low or Sol, compile and tests as the check; about 3,000 lines out).
   Delete the saprotroph stand paths, `FaceLayer::Fungus`, the species row's dead knobs and the stand tests.
6. **MYC-WEBMODEL** (webmodel; Opus medium; about 500 lines). The zone model and census of the table above;
   its law tests against package 1's rules.

After 4 to 6 have merged: one probe of a full wet and dry cycle on the merged tip, for the capgnawers' band.

## What could be wrong, and where it shows first

- **Wetness.** The rules stand on shaded ground staying damp through the wet season and open ground drying
  between rains. The save reads most upland faces at wilting point in every season. Package 1's t = 0 read
  settles it before anything runs.
- **Territory size** sets the number of troops and is not a knob: it comes from founder spacing, spores and
  spread. Package 1's probe reads the size distribution.
- **Capgnawer intake** on big rare meals and thin faces, and their dry season. Package 2's probe reads it.
- **A network pass on sums a cycle old** is 2 s behind at 1x and 6 s at 3x: harmless for a flush that takes two
  minutes.
