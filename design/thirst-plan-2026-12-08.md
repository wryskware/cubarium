# Animal thirst and the ecology balance pass: the plan (2026-12-08)

Exploration, not canon. Wrysk's words are in design/archive/direction-2026-12-08.md "Animals get thirst" (2026-12-08). Merged from two
independent proposals: /build/scratch/THIRST-PLAN/astra/proposal.md and /build/scratch/THIRST-PLAN/neon/proposal.md
(their budgets, sources and code citations are there).

**Plain game:** an animal gets thirsty. Water comes back with what it eats (green leaf, fruit, nectar and prey are
wet; cured straw is dry), and when that is not enough it walks to the nearest bank it can reach and drinks real water
from the world. An ordinary game builds exactly that: a thirst meter on each animal, a "go and drink" goal that walks
down a distance-to-water map, and a drink that takes water out of the pond. No departures. Animals whose food covers
their water carry no meter at all, so they cost nothing.

## The water budget (both proposals agree)

Need per world day from real animals' water turnover by body size (Nagy and Peterson 1988; Whiteman et al. 2019),
scaled by the game's metabolic clock; water in food per dry kg from real tissue moisture (green leaf about 2, cured
straw about 0.1 to 0.4, fruit and nectar about 4, prey about 2.3 L per dry kg). Every number is a knob.

| Lineage | Drinks on green food | Drinks on cured straw | Verdict |
|---|---|---|---|
| Frondgrazer | 0.17 to 0.35 L a day | about 1.4 L a day (4 to 8 times more) | drinks; the dry season pulls it to water |
| Loftstrider | 1.6 to 2.1 L a day | up to 6.6 L a day if all its leaf cured | drinks; wades to drink |
| Veilhound | about 0.8 L a day | the same (prey water does not cure) | drinks a little: the wolf answer (wolves get much of their water from prey, and drink) |
| Everyone else | 0 | 0 | food covers it: seedporter, capgnawer, snail, bellwing, lanternjaw, littershredder, rimling, skewgaze, tree-guard |
| Colonist | unchanged | unchanged | the demo loop's own thirst, untouched |

Starting thresholds (knobs): go to drink at half a day's need, stop when nearly full, slow from one day short,
die of thirst (`Desiccation`, a normal carcass) at two to three days short.

## Packages

Each package gets an independent test-author pass; every run through labd; one fauna save change, no schema bump
(the save is named-field: new fields load old saves at their defaults; a wild animal's saved thirst of 0 already
means fully watered).

- **A. Budget and readouts.** The pyramid tool gains the water budget (need, food water green and cured, drinking
  per lineage, a herd's dry-season draw against the lake); the census gains per-lineage water from food, water drunk,
  drink trips, thirst deaths, cured leaf eaten, cured-turf share and animals within a few metres of water. Files:
  `cubarium-voxel-sim/src/pyramid.rs`, `cubarium-webmodel` pyramid tool and example, `cubarium/examples/voxel_census.rs`.
  Parallel with B and C.
- **B. Body and meals.** A wild thirst table per lineage (need, thresholds), the food-water table with a cured-turf
  value, the clock on drinking lineages only, water credited once at swallowing from the dry mass actually swallowed
  (the bite carries whether its leaf was cured), slowing and death. `thirst.rs` dispatches by founder: the colonist
  branch calls today's code unchanged; `thirst::applies` is not widened (the colony uses it as an eligibility test).
  Files: fauna `wild_thirst.rs` (new), `thirst.rs` (dispatch only), `lib.rs`, knobs and registry, `step/act.rs`,
  `step/maintenance.rs`, `step/deaths.rs`. Parallel with A and C. The demo-loop thread sees the `thirst.rs` diff
  before it lands.
- **C. Reachable water.** One nearest-drinking-bank field per drinking lineage on its own walking graph, built from
  the snail's WATER-FIELDS distance code (`maps/water.rs`), the snail's own map untouched. A source is a face where
  the mouth reaches free surface water at least a few millimetres deep, in the bank or a wadeable shallow; never
  through a wall, under an overhang or into the colony's cistern. Repaired from the water journal only where the
  shore changed; a stable lake costs nothing. Built only once a drinking lineage is alive. Files: fauna
  `maps/drinking.rs` (new), `maps/water.rs` (share the distance code), map module. Parallel with A and B.
- **D. Going to drink.** A thirsty, awake animal finishes its bite and walks down the field; at the bank it stands
  and drinks. Flight from danger wins at once, even mid-drink; routine thirst waits out sleep, a weak animal wakes.
  The drink is a claim committed once per tick in body order after the colony's own drink commit
  (`Command::RemoveWater`, the amount actually taken returned as `AddAtmosphere`, as the colonists do), so water is
  conserved and a herd can drink a small pond dry. After B and C.
- **E. Probes and cost.** Small fixtures (a flat shore, a ridge between an animal and the near pond, a pond drunk
  dry, a fed and a fasting grazer, green against cured food), then the profile: thirst's cost reported apart
  (body clock, map repair, controller, commit). Gate: about 0.25 ms added at the median tick on a grown 512 world.
- **F. The balance pass.** From the food pyramid down, every change with a predicted number before its run, short
  probes on the small world, one long confirmation on the game's 512 world (`terrarium-512.toml` with the stacked
  terrain, seasons on) of about 40 world days, read at the first dry season, the recovery and after the skewgaze's
  arrival. It settles: who holds the rimling on the game's 512 world; whether the skewgaze arrives (a pulse-smoothed
  readiness over a rimling generation, if the trace shows real supply missed by the one-day check) and raises
  chicks; thirst, the first dry season and whether upland turf cures inside it (the first dry spell is 2.5 days,
  the same as the turf's cure delay); the herd at the water and whether the Veilhound finds it there (measured
  first; a small rule only if it never does); and the ecology task items that fold in (the `prey_of` fault, the
  rider growth fault, bellwing pigment; stonecushion when its branch is ready).

Order: B and C in parallel; A and D after B (D also after C); E after D; F after E. Thirst ships switched on, like
any new behaviour; E checks the grazers live on the small world before the long run.

## Risks

- Shore repair could spike the tick (rain flipping many faces, a pond drying, a terrain edit): bound the work per
  tick, profile storm onset and edits, keep the snail's staggering.
- A herd that looks right for the wrong reason: green banks already draw grazers. The census separates food, drinks
  and encounters, and a run with thirst off is the control.
- The colony: never let wildlife drink from the cistern, never touch the colonist's thirst or the contested last cup
  order; the demo-loop thread reviews the shared diffs.
- Calves on a cliff bank: the field is the adult's; a calf that cannot follow detours a little or waits.

## Calls made (Wrysk can veto; each is a knob)

- Veilhounds drink a little (the wolf answer), so a hound visits water about once a day even without a herd.
- No herd rule up front: grazers eating the same drying ground get thirsty together. E measures whether they reach
  the water as a herd; a follow rule only if they straggle.
- The turf's cure delay is a balance knob: F sets it so upland turf cures inside the first dry season if the run
  shows it does not.
