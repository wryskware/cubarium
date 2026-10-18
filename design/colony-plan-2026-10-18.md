---
design_status: proposal
date: 2026-10-18
decision_refs: []
---

# The tree-guard colony as an individual animal: build plan (2026-10-18)

A build plan, not canon. It turns BW-COLONY's paper colony (`runs/bw-colony/`, 2026-10-17) into
an animal that the fauna layer simulates as one individual per colony. Wrysk's words, 2026-10-18:
"maybe we can sim the colonies as individuals?? that might be really cool actually. like the
colony itself has a brain." Before that he said "sure i guess" to nests in crowned vaulttrees and
big latticevines, larvae as the main food with sap or vine fruit as a top-up, and swarming a tree
only once it is mostly stripped. Single workers are not simulated. The colony's look is his call,
and it stays undrawn for now, like the larvae.

The lineage name is still open (§12, decision 1). This document calls it "the colony" and uses
`Founder::Colony` / `colony` as a placeholder identifier.

Model scripts and outputs for this plan: `runs/bw-colony/plan/` (`individual_model.py` →
`individual.txt`, `big_vine_arms.py` → `big_vine_arms.txt`).

## 1. A new founder, or a store of its own

### What a new founder touches (counted 2026-10-18, non-test source)

- **Founder identity, compiler-forced.** About 30 exhaustive `match` arms in about 15 files.
  Adding a variant makes the compiler list every one of them.
  - `manifest.rs:184-253`: `ALL`, `index`, `name`, `role`, `manifest`. The constructor follows the
    pattern at `manifest.rs:1704-1745`, and the v2 module table is at `manifest.rs:2030-2040`.
  - `intent.rs:192-200` (`menu_of`), `controller.rs:785-800` (the heuristic factory),
    `rhythm.rs:315-366`, `sleep.rs:136-138`, `jump.rs:108-125`, `calls.rs:39,186`, `gait.rs:110`.
  - `lib.rs:2757-2768` (`gut_mass_factor`). `body.rs:2886-3184` (`FounderPhysiology::placeholder`),
    `body.rs:7114-7227` (`SenseTable`), `body.rs:7264-7291` (two per-founder number tables).
  - `cubarium-voxel-sim/src/arena.rs` (7 arms, all `unreachable!` lists),
    `cubarium-search/src/es/voxel/task.rs:180-234`, `landscape.rs:64-67`.
  - Name maps: `cubarium-search/src/es/voxel/mod.rs:136`, `cubarium/src/cli.rs:337`,
    `cubarium-observatory/src/query.rs:22`, `cubarium-webmodel/src/web/sheet.rs:18`.
- **Per-founder tables that grow by themselves.** Every `[_; Founder::COUNT]` array resizes with
  no edit:
  - the trainer: `live/window.rs:97,334-365,916`, `start.rs:667-672`, `search.rs:85-93`,
    `curiosity.rs:74`, `readout.rs:88`;
  - the hunters' prey tables: `body.rs:1955-2004`;
  - the renderer: `cubarium/src/voxel/model.rs:312`.
- **The census and vitals.** `examples/voxel_census.rs` builds its per-founder columns in about
  25 loops over `Founder::ALL` (`:692-2269`), so the colony gets its own columns automatically.
  `life.csv` and `vitals.csv` are written per body from `fauna.view().animals`
  (`cubarium-observatory/src/vitals.rs:390-462`), so they are also free.
- **The registry.** Rows are described in `cubarium-voxel-fauna/src/registry.rs:202`
  (`founder_rows`, per lineage) and dumped by `cubarium-voxel-sim/examples/params.rs` into
  `design/parameters.md`.
- **Founding.** `cubarium-voxel-sim/src/habitat.rs:1100-1150` loops over the founders and founds
  larvae at `:1145`. The colony needs a per-host founding mode here (§4).
- **The observation vector.** Each lineage has its own module list. Slots do **not** one-hot the
  lineage (`manifest.rs:780-844`: valid, sin, cos, proximity, moving, still, fresh…), and
  `PlaceKind` is not encoded anywhere. A new founder therefore moves no other lineage's inputs.
- **The renderer.** A founder with no model draws as the interim glyph (§8). That needs a skip.

### The hidden cost: every per-body loop sees it

About 216 loops iterate `fauna.animals` (fauna 98, search 46, observatory 27, sim 22,
cubarium/voxel 15, session 8). A colony placed in that store reaches every one of them unless
each one excludes it.

Riders are the precedent. A rider "has no motion, controller, sensing or strikes of its own"
(`lib.rs`, `Animal::attached`), and keeping it out took about 100 `attached` guards in 33 files,
29 of them in `step.rs`.

Two examples show what leaks if a guard is missed:
- **Lanternjaw riders would latch onto a colony.** `bearing_host` (`step.rs:7255-7290`) takes
  "the nearest living animal not of the rider's lineage, and not itself riding".
- **Other bodies would see it.** It would be a `ConeHit::Body` in other bodies' cones
  (`lib.rs:334-352`, `senses::Fine::Body`) and a track in their perception (`perception.rs:372`
  `class_of`). That changes the values (not the layout) of the Veilhound, loftstrider, seedporter
  and lanternjaw clones' inputs.

### The two options

- **A: a new `Founder` whose bodies live in `fauna.animals`.** Each body is anchored to its host
  by a new `Animal::anchor: Option<Anchor>`.
  - Free: id, birth, death and `Departure`, kin through `Animal::mother`, `life.csv`,
    `vitals.csv`, the census's per-founder columns, save and snapshot, edit tools.
  - The trainer is free too: the Window enumerates bodies by founder and scores
    `(E_end − E_start + E_given)/body_ref` with `E_end = 0` at death (`live/window.rs:5-10`).
  - Cost: about 30 compiler-forced arms, plus the anchored-body guards (about 40-60 sites, a
    subset of the rider guards plus cone, perception, scent, tremor, calls, light and herding),
    plus about 4 renderer sites.
- **C: a `Founder` identity whose bodies live in their own store** (`fauna.colonies`, as the larva
  field and the clutches do).
  - Free: nothing leaks into the 216 loops, and the renderer needs no change.
  - Cost: parallel paths for life rows, vitals, census counts (`population()`, `founder_counts`
    read `animals`), kin, save, edit, deaths, and above all the trainer.
    `window.rs` (900+ lines), `readout`, `curiosity` and the kin twins are all `Animal`-coupled.
  - Every future per-body feature would need a colony branch.

### How the trainer would step it

- **In A:** exactly as any body.
  - The founder's factory makes its controller, which the trainer replaces with a variant. The
    controller trait (`controller.rs:124`, `drive(&[f64]) -> Response`) is already
    observation-generic.
  - The body has a stable id and a score from body + brood + swarm pool. A swarm sent out is
    `E_given`, like an offspring. A colony below the floor dies `Starved`, with `E_end = 0`.
  - The colony's actions are new names in its own manifest. `BodyActions` fields are "each 0 for a
    lineage whose manifest does not declare it" (`controller.rs:52-56`), so no other lineage
    changes.
- **In C:** the Window, readout, kin and curiosity need a second enumerator and scorer. That is
  doable, but it is a fork of the trainer.

**Recommendation: A.** Wrysk asked for "one animal in the fauna system, with its own life row,
birth, death and kin", and A gives all of that and trainability for free. Its one real risk, a
missed guard leaking the colony into other species' senses or physics, is mechanical and can be
caught by one law test (§10: *others' observations are identical with and without colonies*).
C's costs are permanent and grow with every new per-body feature.

The trainer argument alone doesn't decide it, because C could be made trainable. Trainability
together with free life rows, census and kin does.

## 2. The sessile body

- **The anchor.** `Animal::anchor: Option<Anchor>`, with `Anchor { host: LarvaHost }`, reuses the
  larva field's `Stand(u64) | Vine(VineId)` (`larva.rs:145-150`). It is serde default `None`.
  - The pose is fixed at the host: a vaulttree's crown centre at mid-crown height
    (`larva::crown_band`), or a vine's root face.
  - `site` is the host's site. The body never moves.
- **What it skips: one predicate, `crate::anchored(a)`, checked early in each phase.**
  - The phases in `step::begin` (`step.rs:220-275`): circadian, maintenance, digest, n_pool, heal,
    grow, disperse, void_guts, pack upkeep, nurse. The colony has its own phase (§3).
  - Controllers and act: no steer, gait, pose physics, climb, flight, collision or `act_one`. Its
    controller runs in the colony phase at its own cadence.
  - Reproduction (`lay`, `gestate`) and drowning, desiccation and fall in `deaths`
    (`step.rs:7496`). The `body < body_min` clause stays, so death below the floor uses the shared
    path.
  - **As something other bodies sense or touch:**
    - `class_of`, the cone's body occupancy, scent and tremor emitters, calls, light beacons;
    - herding labels, `bearing_host`, groom, nurse, burrs (`grounded()` false), hunters' targets;
    - the hunters' prey columns default to false.
  - **As an observer:** no `senses`. Its observation is built by the colony phase (§5).
- **When the host dies or is stripped.**
  - **Host gone:** the stand died, is no longer crowned (`profile_stage < 1`), or the vine was
    cleared (larva field `drop_host` is the same event).
    - If the colony's body is at least the founding size, it **absconds**: its anchor moves to the
      nearest unguarded host (one move, counted `colony_absconds`).
    - Otherwise it dies `Starved`. There is no new `Departure` (§12, decision 5).
  - **Host stripped:** the colony stays.
    - Its home larvae starve as the leaf goes (the larva field does that already).
    - It lives on what it reaches and its top-up, and it swarms browsers (§6).
    - A dormant vine has no fruit and no leaf larvae. The colony lives on its reach or starves.
- **Its reach: the hosts it hunts.** Every larva-field host whose site lies within `forage_m`
  (6 m, wrapped horizontal distance) of the nest:
  - its own host at efficiency 1;
  - every other host, vaulttree or vine, at `vine_efficiency` 0.5.
  - Reaches overlap: two colonies can hunt one host (§3 makes that order-free).
  - The model shows reach is what makes the colony work. Vine larvae no colony reaches run away at
    every sap share (BW-COLONY read.txt §2).
- **Corpse.** The dead workers go to the host site's litter, never carrion. No carcass is laid,
  and nothing scavenges it. Remains drawing is skipped (§8).

## 3. Physiology

A new `crate::colony` module and a new `FounderPhysiology::colony: Option<ColonyTable>`, with
registry rows under `fauna.colony.*` (one table, as `fauna.predation.*` is). Its step runs on the
larva field's clock (`step_s` 10 s), inside `reproduce` just after `larva::step_field`
(`step.rs:5555`).

**The mapping.** W is the number of workers. Body = W × `worker_organic`.

| Model term | Body term | How |
|---|---|---|
| worker biomass W | `body` (structure) | `worker_organic` 1.3e-4 org-units (a worker is ~1/30 of the 0.0039 organic of a larva eaten by a seedporter, `runs/bw-eaters/read.txt`) |
| intake: larvae killed | new `larva::colony_take(fauna, host, fraction)` | per host, one take of `fraction = 1 − exp(−Σ_c h_c · step_s)` over every cohort, eggs included, pro rata (the `browse_larvae` pattern, `larva.rs:956`). The take is split among colonies by their share of `Σ h_c`, so the step is order-free. Booked `ledger.larva.eaten_colony` / `eaten_colony_out`. |
| hazard per larva | `h_c = eff · a · W / LA_home / D`, `D = 1 + a · Th · Σ eff·L / LA_home` | `LA_home` is the home host's leaf area: edible foliage × `leaf_m2_per_foliage` (a vaulttree at full foliage is 55 m², read.txt §1) |
| conversion 4 workers per larva | `colony_yield` 0.13 | organic killed × yield goes to brood. Mineral beyond `n_tissue` and the rest go to the host's litter, energy pro rata. |
| brood 1 h | `brood: [f64; 3]` on the body (the reserve's place) | a 3-stage Erlang lag of `brood_s`/3 each. Its last stage becomes body. It counts in the score's E. |
| sap / fruit top-up | new `Flora::take_sap(site, want)` from `Stand::reserve`, and the existing `Cover::take_fruit` on the vine's own faces | wants `sap_workers_per_m2` × `LA_home` × `worker_death` × `worker_organic` per second, straight into brood. Booked `colony_sap_in`, `colony_fruit_in`. |
| worker death 0.5/h (upkeep) | turnover: `body × worker_death_per_s × dt` | dead workers go to the host's litter (organic, mineral pro rata, energy). Replaces `maintenance`. No stomach, fuel, N-pool or growth cap. |
| W_min 5 | `body_min` = `min_workers` × `worker_organic` | the shared `deaths` clause gives `Departure::Starved` |
| split 150, swarm 0.1/h | `swarm_pool` on the body | above `split_workers`, `swarm_per_h` × (W − split) moves from body to the pool, but only while an unguarded host exists (§4) |
| found 20 | `found_workers` | a pool of 20 workers' organic founds one daughter |
| world founding 100 | `world_found_workers` | every guarded host starts here (§4) |

**How this differs from today's grow and gut.**
- Today: a bite goes to the stomach, is digested over `digestion_s` (N-pool gated) into the
  reserve, and becomes body at `growth_max_per_s × fullness`, an *absolute* rate (`step.rs:1472`).
  Upkeep is `maintenance_per_s × body`, paid from fuel, then reserve, then body. Time to adult is
  ≥ 5.5 h and gut-bound.
- The colony needs rates *proportional to its body*, in hours:
  - growth = yield × kills, about 1 h after the kill;
  - loss = 0.5/h × body, whatever the reserve.
- So the colony skips `digest`, `grow` and `maintenance` and runs its own three-line budget. That
  keeps every other lineage's metabolism untouched. Fast turnover is load-bearing: worker death
  0.25/h with conversion 2 cycles in both models (`robust.txt`, `individual.txt`).

**Knobs (`fauna.colony.*`).** Each is a serde field with a registry row.
- From the model: `attack_m2_per_h` 0.12, `handling_s` 360, `colony_yield` 0.13 (≡ 4 workers per
  larva), `worker_organic` 1.3e-4, `worker_death_per_s` 1.39e-4, `brood_s` 3600,
  `sap_workers_per_m2` 0.4, `forage_m` 6, `vine_efficiency` 0.5, `min_workers` 5,
  `split_workers` 150, `found_workers` 20, `world_found_workers` 100, `swarm_per_h` 0.1,
  `deter_below` 0.4, `deter` 0.5.
- New: `leaf_m2_per_foliage` (derived), `bud_range_m` (0 = anywhere, nearest first),
  `big_vine_leaf` (§4), `defend_cost` (§12, decision 3).
- Ships with it: the bellwing's `larva.death_per_s` 8.3e-5 (0.3/h). That is the background
  disease left once the colony takes the parasitoid's role (read.txt §6).

## 4. Breeding and founding

- **Budding.** While W > `split_workers` and an unguarded host exists within `bud_range_m`, the
  excess flows into `swarm_pool`. At `found_workers` the colony sends one swarm:
  - a newborn `Animal` of the colony lineage, `mother: Some(colony.id)`;
  - its anchor is the nearest unguarded host;
  - its body is the pool's 20 workers, booked `reproduction.given` on the mother;
  - its life row's `parent_id` and generation come from the mother.
  - Kin-weighted reward (behaviour AI §10.3) reads `mother` as it does for every lineage.
- **Unguarded** means no colony is anchored to the host. Hosts in another colony's reach can still
  be unguarded: nests are counted by anchor, not by reach.
- **Bud range.** The model shows no difference at 10 m, 20 m or unlimited
  (`individual.txt`: A 163, 162, 162). Lean: unlimited, nearest first, so a colony-free region is
  always refilled while any colony lives. "~2 colonies at founding" runs away in both models.
- **World founding** (new `Founding::PerHost`, called from `habitat.rs` beside larva founding at
  `:1145`). One colony of `world_found_workers` on:
  - every crowned vaulttree (`larva::stand_hosts`: vaulttree, `profile_stage ≥ 1`, edible
    foliage > 0);
  - every **big** latticevine with no nest already within `forage_m`.
  - Native, no mother. `founding_count` stays 0 in the physiology, so training worlds are
    unchanged until a preset turns it on.
- **"Big" vine** (proposed): a non-dormant vine whose leafy leaf (Σ leafiness × `leaf_mass`) is at
  least `big_vine_leaf` = 0.5 × the mean edible foliage of the world's crowned vaulttrees at
  founding. A smaller vine is "covered by a nearby nest" when it lies in some nest's reach.
  - Why few and leafy (`big_vine_arms.txt`):
    - 20 thin vine nests (8 m²) churn: about 500 deaths and foundings per 3 seeds × 240 h.
    - 4-6 leafy ones (20-25 m²) are stable: 1-78 deaths and foundings.

## 5. Senses and the brain

### The heuristic (`ColonyKeeper`)

It reads only its observation.
- **Forage:** the model's rule exactly. Each host in reach takes `h_c` from §3 with the colony's
  whole W. Foraging is not split by allocation. That is the Holling form the model was calibrated
  on.
- **Defend:** swarm the home crown while its foliage fraction is under `deter_below` *and* a
  foliage-browser bit it in the last sample.
- **Bud:** release the swarm pool as a swarm whenever it holds `found_workers` and an unguarded
  host is in range, to the nearest one.
- **Teacher targets:** at every sample it writes `intent.proposal` and `proposal_subject`, plus the
  action values, so the two-layer clone has targets. By default that is forage with no subject;
  it is defend when the crown is stripped and bitten, and bud when the colony releases.

### Intent menu for the behaviour thread to draft from

A new `PlaceKind::Host`, appended to the enum. `PlaceKind` enters no encoding, so nothing else
moves.

Revised with the Behaviour AI thread's menu draft (`design/behaviour-ai-2026-10-11.md` §5.1,
2026-10-18).

| intent | subject | effect | valid |
|---|---|---|---|
| `forage` | Optional(Place(Host)); none = spread | bottom-layer `focus` ∈ [0,1] on the subject host; none or focus 0 is exactly the model's Holling rule | always |
| `defend` | Nothing (the home crown) | bottom-layer `defend` strength: the deterrence of §6 at `defend_cost` | always |
| `bud` | Nothing (the nearest unguarded host, as in the heuristic) | one-shot release of the swarm pool, then back to forage | only when the pool holds `found_workers` and an unguarded host is in range |

- **No `hold`:** it would equal forage with no subject, so the teacher would label one state two
  ways.
- **Each action is gated by its intent:** `focus` acts only under forage, `defend` only under
  defend, and the release only under bud. The top layer's pick is then the visible decision for
  watching, readouts and later player commands.
- **Bud's subject stays Nothing** until the colony senses 2-3 bud targets. With one `BudTarget`
  slot there is nothing to choose, and the model shows bud range doesn't matter. The learned
  choice is bud timing: grow bigger or split early. Kin weighting already reads `mother`.
- **Brain table:** a colony-scale `hold_s` and `switch_margin`, in minutes, with registry rows.
- They resolve into new `BodyActions` fields that only the colony declares.

### What it senses: a new manifest, its own observation, about 76 inputs

| module | channels |
|---|---|
| `SelfColony` (8) | body / split, brood / body, swarm_pool / found, top-up share of upkeep (last hour), net change sign, daylight, day_sin, day_cos |
| `Home` (7) | hatched larvae (C/(1+C)), larva trend, foliage fraction (foliage / alpha·wood, as the presenter's foliage states read it), stripped, browsers biting it, seedporters on it, sap or fruit available |
| `Host` × 6 (8 each) | valid, sin, cos, proximity, larvae, foliage fraction, guarded by another colony, is_vine. The hosts in reach, nearest first. Colonies and hosts never move, so each slot keeps its host and the subject pointer doesn't jump when larva counts cross. |
| `Neighbour` × 2 (4) | valid, sin, cos, proximity of the nearest other colonies |
| `BudTarget` (5) | valid, sin, cos, proximity, foliage of the nearest unguarded host |

### What changes in the manifest and observation, and the cost

- **Nothing in any existing lineage's layout or values.** Its cues are on its own manifest, and
  no other lineage gets a colony channel in this build. Others feel the colony only through the
  world (smaller bites at a defended stripped crown, fewer larvae).
- Training cost:
  - about 20-40 colony bodies a world, at a controller period of 10 s (the field's clock; a
    per-lineage `Cadence`, `rhythm.rs:366`), against 0.25 s for walkers;
  - a 76-input GRU over 3 actions and a 4-intent head;
  - negligible next to one Veilhound.
- **Training note (not a blocker):** colony change runs in hours. A 10-minute window at a 10 s
  period gives 60 decisions with almost no score change, so a learned colony needs hours-long,
  per-lineage windows. The heuristic needs none of this.

## 6. Interactions

- **Kills:** through the larva field only (`colony_take`, §3). This is a sibling of `take_larvae`
  (`larva.rs:918`): share-based and over every cohort, where `take_larvae` is want-based, takes
  hatched larvae only and is booked to the seedporter.
- **The flora hook:**
  - `Flora::take_sap(site, want) -> Option<Taken>` from the stand's reserve, with mineral pro
    rata. This is new and small.
  - Vine fruit through the existing `take_fruit` / `take_fruit_patch` (`cover.rs:2247-2262`).
  - At s 0.1 a mean tree pays about 6.5e-4 org-units an hour: trivial to the tree.
- **Loftstrider deterrence, through the world, not the heuristic.**
  - A third factor in `browse_factors` (`step.rs:5294`): `(1 − deter)` on a foliage bite at a
    stand whose colony is defending.
  - It shrinks the bite, so the LS-BROWSE offer (`forage.rs:120`, `note_bite`) falls with it, and
    the existing give-up rule ends the stay sooner.
  - A trained loftstrider feels the same smaller bites. The forage module's rule is "a trained
    policy behaves only through the world" (`forage.rs:12`).
  - Defence is gated on stripping (`deter_below` 0.4, the vaulttree's 6-shelf foliage state).
    "Always" defence cost loftstriders 9-23 % of intake (`browse.txt`), which is why it is
    rejected.
- **Seedporters are never deterred.** Their diet is fruit, nuts and larvae. The factor applies to
  `Food::Foliage` stand meals only, so their bites, roosts and tree checks are untouched. They
  stay a rival for larvae through the field.
- **Lanternjaw:** riders never take a colony as host (`bearing_host` excludes anchored bodies).
  There is no other link.
- **Veilhound:** none. Its prey column for the colony is false, and colonies give no scent and no
  tremor.
- **Bellwing adults:** none. They don't sense colonies, and colonies don't attack adults. That
  keeps laying where it is: avoidance of 0.25 runs away at 4-m reach (read.txt §3).
- **Frondgrazer:** the same deterrence if it ever bites a stripped, defended vaulttree. Its band
  rarely reaches the crown.
- **Browsing takes workers:** not in the first build. `browse_larvae` stays larvae-only.

## 7. Census, life rows and vitals

- **Free from the founder:**
  - every per-founder census column, `pop_<name>` and the like;
  - `life.csv` rows: id, lineage, parent_id, generation, born, died, cause, offspring (= buds),
    organic_given, peak_size, intake_organic[Larva, Fruit];
  - `vitals.csv`: n, size_mean, energy.
- **New census columns:**
  - colonies: `colonies, colonies_tree, colonies_vine, colony_workers, colony_body,
    colony_brood, colony_swarm_pool`;
  - kills: `colony_kills, colony_kills_organic, colony_kills_home, colony_kills_reach`;
  - flows: `colony_sap_in, colony_fruit_in, colony_turnover_out`;
  - life events: `colony_buds, colony_absconds, colony_died_starved, colony_died_host_lost`;
  - hosts: `crowned_vaulttrees, crowned_guarded, big_vines, big_vines_guarded`;
  - defence: `colony_defending, ls_bites_deterred`;
  - larva ledger: `larva_eaten_colony, larva_eaten_colony_organic`;
  - loftstrider bites by plant: `ls_foliage_bites_vaulttree, _umbrellafrond, _lanternberry`. The
    ledger already keeps `bites_by_plant`, and §4 of the model needs these columns.
- **Sap in life rows:** sap is not a `Food`. A new `Food` variant would resize every lineage's
  `digestion_s` and stomach arrays. Sap goes to `colony_sap_in` and the vitals instead.

## 8. Renderer

- **An undrawn founder does break the display.** With no model,
  `ModelLibrary::animal` (`cubarium/src/voxel/model.rs:340-345`) returns `None`, and both paths
  then draw the interim glyph at the body's pose:
  - the CPU grid: `animal.rs:1472-1500`, the loop over `fauna.animals`;
  - the GPU figures: `figure.rs:1288-1294` → `glyph_spec` (`figure.rs:1160`).
  - A colony would show as a block in every crown.
- **What must change:**
  - skip `anchored(a)` in those two loops and in the remains pass (`animal.rs:1844`);
  - the colony gets no carcass, so it can't reach the carcass colour table.
  - That is about 4 sites, and the law test in §10 covers it.
- **What needs no change:**
  - the bake, which looks models up by founder name and falls back to specimens;
  - `SourceDump::from_model` (`model.rs:1196`) lists the colony with placeholder dimensions;
  - the model loader, which rejects only manifest names that are not founders.
- **Presets:** unchanged, because `founding_count` is 0 until a preset turns colonies on.
  `design/parameters.md` gains the colony's rows when regenerated.

## 9. The model re-run with the individual rules

Script: `runs/bw-colony/plan/individual_model.py`. It is `colony_model.py`'s bellwing side and
rates unchanged, plus:
- nests on 20 crowned trees and N_V big vines placed on the 80 × 12 m ring;
- budding per colony toward the nearest unguarded host within `R_bud`, with the mother's
  generation +1;
- death below 5 workers;
- every host founded guarded.

Three seeds, window h120-240. A = bellwing adults, L = larvae, W = workers per colony.

| arm | A (range, mean) | L | W | colony deaths / foundings | verdict |
|---|---|---|---|---|---|
| trees only, unlimited budding (BW-COLONY's set: sanity) | 110-128 (117) | 488 | 139 | 0/0 | held, steady (reproduces 116) |
| **individual: 20 trees + 20 vine nests (8 m²)** | 141-189 (162) | 673 | 100 | 496/495 | held, steady |
| 10 vine nests 12 m² | 133-159 (149) | 621 | 121 | 347/347 | held |
| **6 vine nests 20 m² (proposed "big")** | 167-211 (186) | 724 | 185 | 78/78 | held, steady |
| 4 vine nests 25 m² | 149-208 (187) | 680 | 211 | 1/1 | held |
| R_bud 10 m / unlimited | 163 / 162 | | | | held |
| world founding at 20 workers | 162 | | | | held |
| vine nests without fruit | 166 | | 103 | 813/809 | held |
| today's laying (q .3) | 181-231 (201) | 750 | 136 | 172/171 | held |
| 12 trees / 30 trees | 94 / 244 | | | | held |
| small vines in reach 0.95 / 0.8 / 0.7 | 150 / 195 / 252 | | | | held; 0.7 leaves band in 1 of 3 |
| lopsided laying sigma 1.5 | 37-160 (96) | | 66 | 1015/990 | one seed out of band |
| worker death 0.25/h, conv 2 | 105-269 | | | | cycles |

- **The prediction changes from ~116 to ~150-190 adults and ~620-720 larvae, steady.**
- **Why vine nests raise A in the model.** Its pools are exclusive: a vine nest's own larvae leave
  the tree colonies' reach, and thin vine nests churn. In the sim, reaches overlap (§2), so a big
  vine near a tree is hunted by both, and the true number should lie between 117 and these
  figures.
- **How small-vine larvae divide among nests is unmeasured, and it matters.** By laying weight,
  162. By leaf, 202. Equally, 178. Treat ±25 % as the model's own uncertainty.
- **The rules hold:**
  - unreached share ≤ ~0.1 (in reach 0.7 starts to fail);
  - colonies on every crowned tree at founding;
  - turnover in hours (0.25/h cycles).
- **Courses for the 8-h check (20 trees + 20 vines, h: A/L/W per colony):**
  - from 6 adults: 2:9/43/40, 8:9/54/11, 24:24/151/11;
  - from 36 adults: 8:65/395/21, 12:90/546/26;
  - from 150 adults: 2:272/1298/69, 8:269/892/188, 24:141/577/104.
  - A falls only after h8. In 8 h the signature is the colonies' numerical response: W per
    colony triples in the 150-arm.

## 10. Law tests (for a separate test-authoring pass before the code)

No tuned numbers are pinned. Each test states a direction or an identity.

1. `colony_kill_rate_per_larva_rises_with_larvae_after_the_colony_responds`
   - Two equal colonies, one with more larvae in reach. After several `brood_s`, its body and its
     per-larva kill rate are higher.
   - Within one step at fixed body, the per-larva rate *falls* with larvae (type II). The test
     must not assert the instantaneous form.
2. `a_starving_colony_shrinks_and_dies_below_its_floor`
   - No larvae and no top-up: the body falls every step and the colony departs `Starved` once
     below `body_min`.
   - Its organic, mineral and energy close against the litter and the ledger.
3. `a_fed_colony_grows_only_after_its_brood_lag`
   - A kill raises the brood at once and the body only after the lag.
4. `colony_takes_are_order_free`
   - Two colonies whose reaches share a host take the same total, and split it by hazard,
     whatever their order in `animals`.
5. `a_stripped_defended_tree_gives_smaller_foliage_bites_and_an_unstripped_one_does_not`
   - Loftstrider bites at a guarded crown above `deter_below` equal those at an unguarded one.
   - Below it, while defending, they are smaller, and its heuristic stay ends sooner.
6. `a_seedporter_is_never_deterred`
   - Its bites (fruit, nut, larva), its roost choice and its stays at a defending tree equal those
     at an unguarded one.
7. `others_observations_are_identical_with_and_without_colonies`
   - Every lineage's observation vector, and every body's pose and actions over N ticks of a fixed
     world, are byte-identical whether colonies exist or not. Larvae are frozen so the field
     cannot differ.
   - This is the guard against a missed `anchored` check.
8. `no_lanternjaw_rider_takes_a_colony_as_host`.
9. `an_anchored_body_never_moves_and_is_never_drawn`
   - Its pose is constant over ticks.
   - The CPU grid and the GPU figure list contain none of its cells (a world with a colony and no
     model).
10. `a_colony_buds_only_above_its_split_and_only_toward_an_unguarded_host`
    - The daughter carries `mother`, its body is the found size, and the mother's
      `reproduction.given` rises by it.
11. `a_colony_whose_host_dies_absconds_if_large_enough_else_dies`.
12. `world_founding_guards_every_crowned_vaulttree_and_every_uncovered_big_vine`.
13. `colony_flows_conserve_matter`
    - Over a run, larva tissue taken + sap + fruit = body + brood + pool change + turnover litter +
      excretion, in all three currencies.
14. `the_colony_score_is_net_energy`
    - The trainer's score for a colony is (E_end − E_start + E_given)/body_ref, with E = body +
      brood + swarm pool and E_end = 0 at death.
15. `colony_off_leaves_the_world_unchanged`
    - With `founding_count` 0 and no colony bodies, a world steps exactly as before the build.

## 11. The build in packages

**Teacher-label and diet flags for the behaviour thread** (it re-clones on top of these, so warn
it before they merge):
- **[LS-LABELS]**: shifts loftstrider teacher labels (shorter stays at stripped vaulttrees).
- **[DIETS]**: shifts lanternjaw and seedporter diets through larva numbers.
- **[NONE]**: no change with colonies off.

| # | package | files | size | order | risks | flags | schema |
|---|---|---|---|---|---|---|---|
| T | law tests §10 (opus-high, separate pass) | `cubarium-voxel-fauna/src/colony_tests.rs`, renderer test in `cubarium/src/voxel` | M | first | tests that pin numbers; test 7's harness needs a frozen-larva fixture | NONE | — |
| C1 | identity + inert anchored body: `Founder::Colony`, placeholder physiology (`founding_count` 0), manifest (§5), `menu_of`, stub heuristic, `Animal::anchor`, `anchored()` guards, renderer skips | manifest.rs, intent.rs, controller.rs, body.rs, lib.rs, step.rs, perception.rs, senses.rs, scent/still/calls/light/herding/groom/nurse, arena.rs, task.rs, landscape.rs, name maps, `cubarium/src/voxel/{animal,figure}.rs` | L (~30 arms + ~50 guards + 4 renderer sites) | after T | a missed guard leaks into others' senses or physics (test 7 catches it); the rider guard count shows the spread | NONE | bump (new `Animal` field; old worlds refused, always fresh) |
| C2 | physiology + kills + top-up: `crate::colony` step, `larva::colony_take` + ledger, `Flora::take_sap`, `fauna.colony.*` table + registry rows, bellwing larva death 0.3/h in the colony preset | colony.rs (new), larva.rs, step.rs (`reproduce` hook), lib.rs (config, ledger), registry.rs, flora lib.rs | M-L | after C1 | order-free split; conservation across three currencies; the shrinking `body_min` path | DIETS (when on) | bump (ledger, config) |
| C3 | founding + budding + abscond: `Founding::PerHost`, big-vine rule, swarm pool, daughters with `mother` | colony.rs, habitat.rs:~1145, lib.rs (Founding) | M | after C2 | founding before crowns exist (budding must fill later); churn on thin vines | DIETS | — (inside C2's bump if merged together) |
| C4 | defence: `defend` action, `browse_factors` third factor, `defend_cost`, LS bites-by-plant census | step.rs:5294, colony.rs, voxel_census.rs | S-M | after C2 | "always defend" by a future brain if defence is free (§12, decision 3) | LS-LABELS | — |
| C5 | senses + brain-readiness: the colony observation built in its phase, heuristic reads it, `PlaceKind::Host`, intent record, per-lineage cadence; the trainer enumerates it as any founder | colony.rs, manifest.rs, intent.rs, rhythm.rs; search `live/` only if a lineage gate needs the name | M | after C3 | heuristic must read only the observation; the manifest test suite (`manifest.rs:2048-2121`) loops over every founder | NONE | — |
| C6 | census + vitals columns (§7), preset arm, `design/parameters.md` regen | voxel_census.rs, observatory, `config/` preset | S | with C2-C4 | header drift in readers (no hash pins) | NONE | — |

Single workers stay unsimulated throughout. The colony stays undrawn.

### The 8-h check (after C1-C6 merge)

- **Arms:**
  - **main**: colony off, today's defaults;
  - **branch**: colony on + bellwing larva death 0.3/h;
  - **branch-6** and **branch-150**: the same, founded with 6 and 150 bellwings.
- **Runs:** 4 seeds × 8 h each, through `lab submit` with `scripts/run-study.py --slot N`. Early
  liveness read at m20, then m120, m240 and m480.
- **Pass readouts:**
  1. Numerical response: in branch-150, colony body per colony rises from m120 to m480, and the
     colonies' per-larva hazard rises with larvae in reach across seed-hours (elasticity > 0;
     today's eaters read −0.26 to −0.38).
  2. Colony body ranks with larvae in reach across colonies at m240-480.
  3. Guarding: `crowned_guarded / crowned_vaulttrees` stays near 1 after h1, with no crowned tree
     unguarded for more than one bud cycle.
  4. Bellwings: no branch arm exceeds 300 adults at m480. Branch-150 is past its peak by m480.
     The model expects a fall only after h8, so a 24-h soak follows for the level (~150-190
     expected).
  5. Neighbours: LS calf fullness p50 and LS foliage intake within ~5 % of main, and
     `ls_foliage_bites_*` shows where the withheld food went. Seedporter numbers within main's
     seed spread.
  6. Life rows: every bud has a `parent_id`, and every floor death is `Starved`.
  7. Conservation: the fauna ledger closes.

## 12. Open decisions

Each comes with a lean. Wrysk's go one at a time.

1. **The lineage's name** (code, CLI, registry, life rows). Lean: a placeholder identifier until
   he names it, since naming has been his (Veilhound).
2. **What "big" vine means.** Lean: leaf ≥ 0.5 × the mean crowned vaulttree's edible foliage,
   which gives a few leafy vine nests. 20 thin ones churn and raise adults about 40 % in the
   model.
3. **Should defending cost the colony?** A future brain will defend always if defence is free,
   and "always" costs loftstriders 9-23 % of intake. Lean: a small worker loss per deterred bite,
   so defence pays only near stripping. The heuristic keeps the threshold.
4. **A colony lifespan.** Coordinator's call (2026-10-18): a cap of about 48 h (×U[.8,1.2]),
   following Wrysk's 2026-10-15 rule ("2 days irl is probably about the right lifespan to cap
   at"). Buds retake the tree. The planner leaned none, since colonies end by starvation or host
   loss anyway.
5. **Host loss.** Lean: abscond to the nearest unguarded host if at least the founding size, else
   die `Starved`, with no new `Departure`. Counted in `colony_died_host_lost`.
6. **Bud range.** Lean: unlimited, nearest first (the model shows no difference, and it prevents
   regional extinction).
7. **(Coordinator) Option A over C.** Recommended, §1.
8. **(Coordinator) Eggs too.** Lean: the colony takes eggs and larvae pro rata, as the model does.
   `take_larvae` takes hatched larvae only.
9. **(Coordinator) The bellwing laying fallback fix** (q .3 → .5, read.txt §6). Lean: not in this
   build. Today's laying holds in band with colonies (A ~200).
