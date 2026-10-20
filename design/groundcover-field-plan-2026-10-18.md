# GROUNDCOVER-PLAN: groundcover as a density field, and what the vines cost

A plan, not an implementation. Main is at b2237d7d (2026-10-18). Nothing in
`design/0_Canon/DECISIONS.md` covers groundcover or the latticevine, so every design choice here
is a proposal for Wrysk. It respects his standing decisions:
- the plant pace stays at the 10 h year;
- display water runs every tick;
- woody plants overtaking grass is intended;
- at least one continuous meadow patch in the display world;
- the look is his call;
- new organisms are alien.

No code was changed and no job was submitted: an existing late-world run already gave the
baseline (§1).

---

## 1. Measured baseline

**Source.** labd jobs `1016-164014-ls-calm-check-a-c251` and `-b-1f9a`.
- 8 seeds on the **wide** world (640·128·96, 80 × 12 m, 960 m² floor).
- Each loaded a minute-240 checkpoint and ran to **minute 480**, 8 h into the 10 h year.
- 2 threads, `overlap=1`, water_every 20 (experiment fidelity; flora's step_every 40 is the
  same in every mode).
- Census binary from build job `1016-164015-build-voxel_census-cd8d1` (main of 2026-10-16),
  with the `profile` feature.

Timings are ms per tick, averaged over minutes 420–480 and then over seeds (the census's own
`phases:` / `flora:` lines). Counts are the minute-480 CSV row. Script:
`/tmp/claude-1000/-home-wrysk-wryskware-cubarium/d842ff6a-b0a5-436a-962b-e3cb284d62d3/scratchpad/gc/base.py`.

### Stands by species (minute 480, mean of 8 seeds, min–max)

| species | stands | role |
|---|---|---|
| springturf | 17,276 (14,846–23,305) | ground cover |
| velvetpad | 10,751 (7,762–13,820) | ground cover |
| stonecushion | 578 (483–770) | ground cover |
| glowcap | 6,679 (5,540–7,836) | fungus (Fungus place) |
| bloomcrown | 2,545 | photo, crown |
| lanternberry | 2,222 | woody |
| siphonreed | 1,387 | emergent |
| vaulttree | 304 | woody |
| umbrellafrond | 128 | photo, crown |
| **total** | **41,870** | |

- **The ground covers are 68 % of stands** (28,605). The census `succession:` line gives
  67–70 % of stands and **69–86 % of standing foliage**. Woody plants are 10–14 % of stands.
- Ground records number ~65k; 61.5k of them hold a seed bank (`seedbank:` line).
- Other readings at minute 480:
  - standing foliage 16.8k units;
  - leaf offtake (leaf_eaten / leaf_produced over minutes 240–480) is 17.8k / 88.8k = **20 %**;
  - meadow_patch_max 4,465 faces (1,689–12,809), with 29 patches;
  - cured springturf 486–19,877 (the dry season is running).

### Cost by phase (ms/tick, amortised over the 40-tick plant clock)

| phase | ms/tick | share |
|---|---|---|
| tick (wall) | 27.9 | |
| fauna | 23.0 | sense 18.2 (reflex 13.9, light 4.5) |
| water leg (overlapped) | 11.1 | |
| **flora** | **4.49** | **≈ 16 % of the tick** |

**Inside flora (4.49):**

| sub-phase | ms/tick | what it scales with |
|---|---|---|
| drink | 0.98 | stands and vines (root boxes) |
| light | 0.89 | stands (layer discs, shade index) |
| **cover (latticevine)** | **0.71** | vine faces |
| seed_bank | 0.69 | Ground sites with banks |
| decompose | 0.42 | Ground sites (litter) |
| feed | 0.21 | stands |
| propagate | 0.19 | donor stands |
| grow | 0.17 | stands |
| crowns | 0.11 | stands |
| prune, drown | 0.04 each | |

- A whole plant step costs about 180 ms on the wide world (4.49 × 40). It falls on one tick
  in 40.
- **Stand-proportional work** (light, drink, feed, grow, propagate, crowns, drown, prune) is
  about 2.6 ms/tick. The ground covers' linear share of that is **about 1.8 ms**.

### Latticevine

- **7,188 vines, 63,460 covered faces** (60,761 wall, 2,699 underside). That is about 9
  faces per vine and **more faces than the world has stands**. It is about 990 m² of rock
  cover, roughly the area of the floor.
- Its own phase is **0.71 ms/tick, 16 % of flora and 2.5 % of the tick**.
  - About 28 ms per plant step, ~0.44 µs per face.
  - The cost is one serial pass over every face every plant step (`cover.rs:1468-1660`:
    regrowth, leaf fall, spur clock, contest wheel). The vine and income work per vine is
    small.
- On top of that, its 7.2k root boxes sit in the shared drink split (est. ~0.15 ms; not
  separable in the profile), and the pack and render draw each covered face.

### Not measured

- **How much of fauna's 18 ms sense phase is spent on stands.** The cone occupancy
  (`fauna/src/senses.rs:1867-1878`) maps every stand every refresh, and it **fully rebuilds
  when any stand's wood changes** (`same_geometry` compares `wood`). The live grid marks
  stands per dirty column (`live_grid.rs:580-592`). Both scale with stand count.
  - A profile scope there would size the fauna-side saving.
  - It needs a code instrument, so no job was submitted (read-only brief).
- The ground covers' share of seed-bank cohorts.
- A display-fidelity d72 split. Flora's split does not depend on water_every, so the shares
  above should carry over.

---

## 2. Which species become field

The code already names the role: `SpeciesConfig::ground_cover`, "the role, not a name:
springturf, velvetpad and stonecushion carry it" (`flora/src/lib.rs:1348-1351`, set at
2420, 2575, 2681).

**Become field:**
- **Springturf** (grass): 41 % of stands.
  - Clonal (runners `clonal_share` 0.4, `runner_reach` 2), a one-cell crown, a mat layer.
  - Ecologically it is a sward, not a population of individuals: Wrysk's direction is about
    patches, spread, browning and regrowth, all of which are field behaviours.
- **Velvetpad** (moss): 26 % of stands. Spores, a clonal share, a one-cell mat. A moss
  carpet is the textbook continuous layer.
- **Stonecushion** (rock cushion): 1.4 % of stands.
  - Slow, with a two-layer crown 1–2 cells tall.
  - It earns little saving, but it carries the same `ground_cover` role, and every rule
    written for covers (overtopping, CONTEST, the census cover share) treats the three as
    one class. Keeping it as a stand means two code paths for one role.
  - Recommended: include it. It sits on rock faces, so the field must be keyed by support
    face, not by soil run (§3.9). This is decision D2.

**Stay individuals:**
- **Vaulttree, lanternberry**: woody, crowns of many cells, fruit and seedporter checks
  (`treecheck.rs:251`), larva hosts (`larva.rs:153`, vaulttree), glider perches
  (`glider.rs:79-128`), and a dead-wood line at death. This follows standard practice:
  DGVMs and gap models keep trees as individuals or cohorts.
- **Bloomcrown, umbrellafrond**: tall crowns, nectar per stand (bellwing
  `flight.rs:269-307`, `fauna/step.rs:3982-4006`), visible individual plants.
- **Siphonreed**: an emergent reed bed (`habitat.rs:66`, "a dense rate over a narrow
  habitat").
  - It could be a second-wave field: a reed bed is a stand-of-many.
  - But it is only 3 % of stands and has a tall crown. Leave it as stands.
- **Glowcap**: 16 % of stands, but a fungus.
  - It is tied to dead wood (`Ground.dead_wood`), dark habitat and an emissive cap that
    capgnawers eat (`hunt.rs:330`, Fungal cue `senses.rs:466-490`).
  - Its caps are discrete lights that read as individuals.
  - Not in this plan. The mycelium could become a Ground pool later, as the film did.

---

## 3. The field model

### 3.1 Precedent in the code

Glassfilm is already a field: "Film is a pool, not a cover slot" (`flora/src/film.rs:1-40`).
- It lives on `Ground` per support face.
- It has growth with a logistic capacity, upkeep, dry death to litter, spread between
  neighbours, light from sky × canopy transmission, and mineral from the site pool.
- Snails eat it per site (`take_film`).

The ground cover field is the same pattern with a richer budget.

### 3.2 State per field cell

A cell is first one support face (0.125 m), indexed like `Ground`. §3.9 covers coarsening.
Each cell holds:
- **cover fraction per ground-cover species**, `c_s ∈ 0..1`, with `Σ c_s ≤ 1`. Several
  species can share a cell during succession (springturf creeping over velvetpad).
- **stocks per species present**, as today's stand budget per unit cover:
  - foliage `P_s` (the edible, light-catching stock; the mat layer stays one layer);
  - base `W_s` (today's wood: rhizome or cushion tissue, `wood_max` 0.1–0.3);
  - reserve `Q_s`, which drought regrowth draws on;
  - mineral inventory, under the same fraction rule as `Stand::mineral`.
- **per-species timers and flags:**
  - `dry_s`, `cured` (dormancy, `cure_*` knobs);
  - `defence` (induced grazing defence, `defence_per_bite`, decaying at its half-life);
  - the aeration stress level.
- **seed density per species**: a scalar of organic matter in the bank. It replaces the
  `SeedCohort` list for the ground covers only.
  - Woody seeds keep their cohorts in `Ground.seeds`.
  - Seed age turns into a first-order attrition rate (`seed_attrition_per_s` already
    exists).
- Litter, dead wood, carrion and film stay on `Ground`, unchanged.

What goes away is per-stand identity: `id`, lineage, `support` (runner parent),
`profile_stage`, `crop` and `parcel`. The ground covers carry no nectar or fruit today.

### 3.3 Per plant step (the same 2 s clock)

1. **Light.**
   - Cell light = sky (the existing sky cache) × the transmission of the **individual**
     crowns over the cell. Those come from the existing shade index (`step.rs:1050-1215`),
     which then holds only woody, crown and reed stands, about a third as many.
   - Inside a cell the cover shades itself by Beer–Lambert on its own leaf area: the mat
     layer's porosity, as `mat_layer` does today.
   - Cells do not shade each other. A turf crown is one cell tall, and today's radius
     1–3-voxel discs overlapping neighbouring faces is drawing geometry more than ecology.
2. **Drink.**
   - Demand = transpiration per unit leaf area × leaf area (as now) × moisture ramp,
     drawn from the cell's **root zone**.
   - Today that is the 3×3×2 root box (`rooting_depth` 2, `rooting_radius` 1:
     `read_root_box` `step.rs:1610`).
   - After WATER-TABLE (b) lands it is the **top bucket** of the cell's (column, soil run):
     one read and one debit, split proportionally with any woody roots in the same column.
   - That is the coordination point. WATER-TABLE's brief already says "roots read the
     buckets of the columns in their footprint", so the field is the simplest consumer.
3. **Income and upkeep.**
   - The same functions as a stand: `light_response`, the moisture ramp, the
     Michaelis–Menten term on the site's mineral pool, aeration stress from the bucket's
     saturated fraction or table depth, and maintenance on `W + P`.
   - Night: no photosynthesis, as now (weather decision).
4. **Growth and senescence.**
   - Foliage toward `alpha · W_s · c_s` at `foliage_rate`.
   - Leaf senescence to the cell's litter, with `leaf_senescence` life as now. This keeps
     "95 % of growth falls as litter" (food-budget note).
5. **Vegetative spread** (runners, rhizomes, moss creep).
   - A donor cell with reserve above its `donor_min`-equivalent pushes cover into free
     space of neighbours within `runner_reach` cells.
   - Rate ∝ donor vigour × `clonal_share` × receiver free fraction × the receiver's gates
     (`establish_light_min`, `establish_water_min`, `establish_saturated_max`).
   - The donor pays the construction from its reserve. That replaces `runner_support_s`
     with a plain transfer.
   - This is the Fisher–KPP form clonal spread is usually modelled with, front speed about
     `2√(r·D)`. Today's runners already root 83 % of turf births within 2 columns
     (grass-shrink diagnosis).
   - **Canopy-aware rooting** (the waiting package from the springturf note) comes for
     free: spread into a shaded receiver is gated by its light.
6. **Seeds.**
   - Seed rain moves into neighbours' seed density through the species' kernels: Wald for
     springturf, wind for stonecushion, spores for velvetpad.
   - It can stay as sampled packets, as `propagate` does now (cheap, and the dispersal
     code is kept), while landing in a scalar.
   - Burrs:
     - Today `seeds.rs:1667-1770` sheds a package onto a passing animal from a donor stand
       (`burr_pickup · coat`).
     - From the field, a body crossing a cell with springturf cover above the donor
       threshold picks up with probability `burr_pickup · coat · c_turf`.
     - Burrs then fall off by the existing retention distribution into the target cell's
       seed density.
   - **Establishment** turns seed density into new cover in free space at a rate gated
     like today's germination. This includes the dry-season gate (`establish_water_min`
     0.2 in the dry-season winner).
7. **Competition among covers.**
   - Covers share a cell's free space.
   - Today `overtop_covers` (springturf over velvetpad, `overtop_per_check` 0.03) kills a
     pad stand outright.
   - In the field it becomes a displacement rate: turf cover converts pad cover in a cell
     at a rate ∝ turf vigour, and only where turf's gates pass.
   - "Ground that is too damp pushes turf out through each species' own stress" stays as
     each species' own aeration and drown stress.
8. **Woody plants against the field** (CONTEST semantics, Wrysk 2026-10-05).
   - A woody seed in a field cell comes up as an individual stand **sharing the face**.
     That is today's `FaceLayer::Under` / `Plant` rule (`lib.rs:860-881`,
     `seeds.rs:635-641`), with the field in the role of the cover.
   - The seedling is shaded by the field's foliage band (one cell) by the light law.
     That is sward competition, one of the MEADOW niche levers.
   - Once its crown rises above the sward, its crown shades the cell.
   - The field retreats only as its own budget fails: cover shrinks when net income is
     negative after reserve.
   - Woody plants still win by shade, never by killing at sprouting. That is his rule, and
     woody overtaking stays intended.
9. **Dormancy (drought).**
   - Per species per cell: root-zone water below `cure_water` for `cure_after_s` cures the
     cell (sheds `cure_shed` of foliage to litter, upkeep × `cure_upkeep`).
   - It wakes above `cure_resume_water` and regrows from `Q`.
   - This is his "grass goes dormant in drought and regrows from roots", per cell instead
     of per stand.
10. **Decomposition and litter.** Unchanged: litter on `Ground`, decomposed by the existing
    decompose phase. The field only adds to it.
11. **Drowning and flooding.** Standing water deeper than `drown_depth_m` over a cell kills
    cover at a rate. Today it is a per-stand kill (`step.rs:696`); a rate keeps it smooth.
12. **Mineral.** The same as stands: draw from the site pool for new tissue, return through
    litter.

### 3.4 Meadow-patch direction

- A meadow patch becomes the connected set of cells with springturf cover above a threshold
  (a readout knob, as `meadow_patch_min_faces` is, `voxel_census.rs:180, 2019`).
- That is cleaner than today's face-holder rule.
- The niche levers MEADOW tested all have field forms:
  - grazers cropping woody seedlings;
  - a drought bottleneck for seedlings;
  - sward competition (3.3.8);
  - gaps;
  - an edaphic niche.
- Nothing here changes the end state on purpose: the check (§7) compares meadow_patch_max
  with today's.

### 3.5 How grazers' bites read and deplete it

- **Today:**
  - The mouth offers come from stand layers whose discs cover the mouth columns
    (`body.rs:4600-4620` `mouth_foliage_offer`, `body.rs:4769-4790` `stands_near_mouth`).
  - Then `Meal::Stand { root, place }` bites `take_foliage_of(root, place, …)`
    (`fauna/step.rs:5187-5216`), down to the species' `graze_refuge` (0.3–0.4) and reduced
    by the stand's `defence`.
- **From the field:**
  - The mouth's columns name field cells.
  - Each cell offers `Σ_s max(0, P_s − refuge_s · cap_s) · (1 − defence_s)` in the mouth's
    band, where the cover's band is the cell above the support. Springturf may span two.
  - A new `Meal::Field { cell, species }` takes from those stocks and raises the cell's
    defence.
  - Bite size, gut and `mass_scale` are untouched, so the food-budget route (leaf eaters
    take 10–30 % of leaf growth; today 20 %) is preserved by construction if stocks match.
- **The ecological difference:** a grazer standing on a meadow bites the sward under its
  mouth. That reads as grazing a lawn, which is what Wrysk's "grazing lawns" note expects.

### 3.6 What cones and occupancy see

- **Today:** every stand's layer discs are stamped into the dense `ConeOccupancy` byte grid
  (`senses.rs:1270-1300` `StandDiscs`, rebuild `senses.rs:1946`). The feeding cone re-reads
  stand layers for edible thresholds (`senses.rs:1010-1040`).
- **From the field:** the cell above each support whose cover foliage is above a quantised
  level writes `ENV_FOLIAGE` or `ENV_STRIPPED`, through the same class codes.
  - It changes only when the cell crosses a level (a dirty list from the plant step), not
    on any wood change.
  - The feeding cone reads the cell's edible stock instead of scanning stands.
- The cone grid then maps ~13k stands instead of ~42k, and a turf growing no longer forces a
  full rebuild.

### 3.7 What the census reports

- Replace `stands_springturf`, `stands_velvetpad`, `stands_stonecushion`, `donors_*`,
  `under_*` and `recruits_*` for covers with:
  - `cover_m2_<species>` (Σ c × face area);
  - `cover_faces_<species>` (Σ c, comparable with old stand counts);
  - `cover_foliage_<species>`;
  - `cured_m2_<species>`.
- Death causes become flows: cover lost per cause (starved, drowned, shaded, drought),
  in m².
- `succession:` and the meadow-patch columns keep their names.
- Ledgers: the field books into the same FloraLedger flows (fixed_in, respired_out,
  litter, consumed), so the ledger residual check holds.

### 3.8 Founding

- Today: `founder_per_m2` colonies (`lib.rs:2392-2700`) and the habitat founding plan
  (`habitat.rs:69-78` PRODUCERS, `habitat.rs:2913-2927` `prefers`).
- From the field: founding seeds cover fractions in those colony footprints at their
  equilibrium fill. That also answers the canopy-study recommendation, "seed founders at
  equilibrium fill".

### 3.9 A coarser grid

- **Start at one cell per support face.**
  - This keeps a 1:1 map to `Ground` and the renderer.
  - It is already the big saving: no per-cell layer iteration, no shade-index queries
    among covers, one bucket read instead of an 18-voxel root box.
- **Store it on its own index, keyed like WATER-TABLE's (column, soil run) buckets,** so a
  later 2×2 or 4×4 block per cell is a grid change in both systems together. Wrysk:
  "terrain at 0.125 while sim runs coarser".
- **Wrinkles:**
  - Ground covers also sit on rock (stonecushion) and on ledges, so the key is (column
    block, **surface run**), and it includes rock surfaces that hold no soil bucket. Those
    read the bucket of the soil pocket their roots reach, as stonecushion does now.
  - In a coarse cell the drawn faces read the cell's fractions. The renderer then needs
    sub-cell variety (hash per face), or a 2×2 cell looks blocky.
  - Grazer bites and cone classes would read the coarse cell, so a bite empties a 0.25 m
    patch at once. That is fine for a grazer whose mouth spans several columns, but it
    should be checked.
- **Cost:** a 2×2 grid divides field work by about 4; 4×4 by about 16.

---

## 4. What depends on individual ground-cover stands today, and what reads the field instead

| consumer | file:line | today | from the field |
|---|---|---|---|
| Grazer mouth offer | `fauna/src/body.rs:4600-4620`, `:4769-4790` | stand layers covering mouth columns via `stands_near` | the cells under the mouth columns: edible stock above refuge |
| Grazer bite | `fauna/src/step.rs:5187-5216`, `:5311` | `Meal::Stand` → `take_foliage_of(root, place)` | `Meal::Field` → `take_field_foliage(cell, band)` |
| Bitten-cell drawing | `body.rs:4940-4975` `bitten_cell` | the stand's nearest layer cell | the cell itself |
| Hunt food test | `fauna/src/hunt.rs:330-331` | `edible_foliage(st) > 0` | field edible stock > 0 |
| Cone occupancy | `fauna/src/senses.rs:1270-1300`, `:1840-1946` | all stands' discs; rebuild on any wood change | the cell above support classed by cover level; dirty-list updates |
| Feeding cone | `senses.rs:1010-1040` | stand layers at the cell | the cell's edible stock |
| Live grid | `fauna/src/live_grid.rs:580-592` | stands per dirty column | field cells are columns: no stand marks |
| Encounter crowns | `fauna/src/encounter.rs:248` | `crown_voxels(wood)` for any stand | woody only; a field cell is one cell |
| Burr pickup | `flora/src/seeds.rs:1667-1770` (`carry_burrs` 1675) | donor springturf stand under the body | cell turf cover × `burr_pickup` × coat |
| Seed banks per site | `Ground.seeds` (`lib.rs:602-661`), `seeds.rs` gap lottery | cohorts per species | ground-cover seed density per cell; woody cohorts stay |
| CONTEST / overtopping | `seeds.rs:87-92, 500, 635-641, 1092`; `step.rs:4480-4490`; `lib.rs:860-881` | woody recruit seated `Under` a cover stand | woody recruit on a field cell; the field shades it, and it shades the field |
| Runner rooting and support | `step.rs` propagate; `runner_support_tests.rs` | daughter stand fed by its parent | spread flux paid by the donor cell |
| Snails | `film.rs` (Ground pool) | film light reads canopy transmission over the site | the same, with the field's foliage in the transmission |
| Seedporter checks | `treecheck.rs:251`, `glider.rs` | woody stands only | no change |
| Larvae | `larva.rs:153` (`STAND_HOST` = vaulttree) | no cover dependency | no change |
| Bellwing nectar | `flight.rs:269-307`, `fauna/step.rs:3982-4006` | bloomcrown stands | no change |
| Habitat founding and reach | `habitat.rs:69-78`, `:2913-2927`, `:2948` | cover species in PRODUCERS; `prefers` | field founding by the same preference; reach reads field cells |
| Census | `voxel_census.rs:1855-1875` (succession), `:2019` (meadow patches), the stand columns | stand counts by species | the cover columns of §3.7 |
| Webmodel census | `cubarium-webmodel/src/flora/census.rs` | reads stands | reads field totals (closer to its mean-field form) |
| Render and pack | `cubarium/src/voxel/stand.rs:375-445` (`Stands`), `:1478` `parts_of`, `:1718` `style_of`; `stand_delta.rs` | a model stamp per stand; foliage-state track by stand id | §5 |
| Test arena and examples | `cubarium-voxel-sim/src/arena.rs:332-2050`; `succession_study`, `velvet_niche`, `stand_niche_diag`, `phase_profile` | `stand_at` on cover species | ported or retired with the slice |

---

## 5. Visuals: today, and options from a field (the look is Wrysk's call)

**What the renderer receives today for these plants:**
- per stand: species, site, wood (picks the baked model's step), each foliage layer's fill,
  the wilt level, the cured colour (springturf `cured_srgb` straw), ripe accents (parcel
  over a package);
- a foliage state and cross-fade tracked **by stand id** (`Stands::foliage`, `FOLIAGE_FADE_S`
  2 s);
- a quarter turn per stand;
- seed-mark sprouts per Ground site.

On the stamped path the crown is a disc of radius 1–3 voxels at one cell high. On the GPU
models path (`plant_motion.rs`) each plant gets **sway** (tip ∝ height, so a tuft barely
moves) and **grow-in**: voxels arrive one by one when a plant appears, grows a step or
changes state.

**What a field can hand it per face:** cover fraction per species, foliage fill per species,
cured, defence (unused), and a stable per-face hash.

**Options (not choosing):**
- **(a) Hashed tufts with today's models.**
  - Each face with cover gets 0–1 tufts placed by its hash, with probability equal to the
    cover fraction, which keeps density visible.
  - Model step from `W`, foliage state from fill, the quarter turn from the hash, cured
    colour from the flag.
  - Grow-in and the foliage cross-fade key on (face, species) instead of stand id.
  - Closest to today's look, and the change is meant to be invisible.
  - Cost is about today's per-tuft stamping, but only where drawn.
- **(b) A ground-surface layer.** The face draws as a tile or texture tinted by species mix
  and fill, like the GPU's vine tile layer. Cheapest; a new look.
- **(c) Both, by distance.** Tufts near the camera, the layer far away. This matters for the
  colony-sim camera.
- **(d) Field-driven sway.** A sward-wide wind wave across cells instead of per-plant sway.
  It is visual only.

In every option transitions fade on the frame clock (the "animation never pops" rule): a
cell crossing a tuft threshold grows in, and cure and wake cross-fade.

---

## 6. Vines

### 6.1 How the latticevine is modelled now (`flora/src/cover.rs`)

- **Rooted only at the base.**
  - A `Vine` has one `root: Site`, a support (top) face at a wall foot or a ledge lip
    (`cover.rs:26-31`, root relation).
  - It drinks through a root box like a stand's (`VineConfig::rooting_depth` 2,
    `rooting_radius` 1) in the same per-voxel drink split as the stands
    (`drink_wants` `cover.rs:1298`).
  - It draws mineral from its root site's soluble pool (`Vine::mineral`).
  - **It takes nothing from the faces it covers.** The rock is support only.
- **Node rooting already exists, as sisters.**
  - A vine roots a **sister** where its cover reaches another support face, at least
    `sister_min_dist` 4 faces along its cover from the parent's root (`root_sister`
    `cover.rs:1926`, `sister_cost` 0.1).
  - The sister takes the faces nearer its own root.
  - So 7.2k vines carry 63k faces, about one root per 9 faces. That is real node-rooting:
    a new root wherever a runner touches the ground.
- **Leaves per face.**
  - Each covered face has `leafiness`, light from the sky cache (undersides × 0.15), and
    its own spur cycle (bud, flower, fruit, spent; nectar and beads).
  - Income is per vine over its lit leaves, limited by the share of its water demand met.
- **Growth and spread.**
  - Regreening runs out from the root (a face greens only once the face nearer the root
    is green).
  - Spread onto adjacent faces is paid from reserve (`spread_cost` 0.05), and a hold
    keeps a flowering share in reserve.
  - Contests settle shared faces between vines. Dormancy is set by the root's water.
  - "A big cover on a dry foot runs its root out of water and goes dormant."
- **Late-world cost.** See §1: 63k faces, 0.71 ms/tick (16 % of flora), with nearly all
  of it in the per-face pass every plant step (`cover.rs:1468-1660`).

### 6.2 Do real vines take water or nutrients from what they climb?

Mostly no.
- **Most climbers root in soil and use their support only mechanically.**
  - Twining stems: morning glory, wisteria, hops.
  - Tendrils: grape, pea, passionflower.
  - Hooks and spines: rattans, climbing roses.
  - Adhesive pads or clinging roots:
    - Boston ivy's tendril tips end in adhesive discs.
    - English ivy's short adventitious roots are attachment organs, cemented to bark or
      stone. Ivy is not a parasite on its host tree.
- **Climbers are cheap to build, not parasitic.**
  - A vine needs no self-supporting trunk, so a thin stem with very wide vessels feeds a
    large leaf area from soil water far below.
  - Lianas hurt their hosts by competing: they shade the crown and compete for soil water
    and nutrients through their own roots. They do not tap the host.
- **Many root at nodes.** Ivy, Virginia creeper, periwinkle and many aroids put down roots
  where a stem lies on soil (layering). A colony can become many rooted units.
- **Clinging roots can turn into absorbing roots.** Where they reach moist humus, crevice
  soil or damp mortar, the plant takes water from the pocket. It is still not taking from
  the host's tissue.
  - Lithophytes and chasmophytes live this way on rock, rooting in cracks and seeps.
- **Hemiepiphytes start on a host and root down to soil.** Strangler figs germinate in the
  canopy and send roots to the ground. Many climbing aroids (Monstera, Philodendron) start
  in soil, climb, and may lose the ground connection. Their aerial roots then take water and
  nutrients from bark-surface humus and runoff, not from the host.
- **Parasitic vines do tap hosts.**
  - Dodder (*Cuscuta*) and laurel dodder (*Cassytha*) attach with haustoria that reach the
    host's vascular tissue for water, sugars and nutrients.
  - Dodder loses its soil root soon after attaching.

**So Wrysk's read is right.** A typical vine is more like a stand with roots at the bottom
(or at a few nodes) and a large, cheap, spread-out leaf area. That is already how our
latticevine is built.

### 6.3 Options for our alien vine (Wrysk picks; costs and effects are estimates)

- **V0. Keep the biology, change the bookkeeping.** No ecological change.
  - Make the face pass event-driven:
    - a face at full leaf, not in a spur phase and not contestable needs no per-step
      work, because its upkeep is aggregated per vine;
    - spur starts go on a scheduled-event wheel (the exponential rest is already drawn per
      face, so its due time can be stored);
    - regrowth and dieback touch only faces whose leafiness is changing.
  - Saving: most of the 0.71 ms (est. ½–¾). It scales with change rather than area.
  - Effect: equal in expectation. Tested with the rate tests that already exist
    (`tests/plant_clock_rates.rs`).
  - **Outcome (2026-10-19): built on branch `vine-v0` (5eeed540 + tests + fix 45809063), not
    merged.** Ecology equal (8 seeds × 2 h paired: vine faces, flowers, fruits, visits, animals all
    within seed noise), but no cost gain: cover 0.436 → 0.423 ms/tick on a minute-240 wide world with
    65k faces, and within noise on the paired runs. Nearly every face is always in some spur phase
    (bud, flower, fruit, spent), so few faces ever go quiet; the saving would need the spur phases
    themselves scheduled. Not worth it for ~0.4 ms/tick today.
- **V1. Base-rooted cover, as now, made explicit.** No change. This is the reference.
- **V2. Node-rooted cover as a field.**
  - Drop vine individuals and lineages. Each covered face holds leafiness and drinks from
    the top bucket of the nearest support column below it within k faces ("rooted at
    nodes").
  - Cost: like the ground-cover field, cheapest.
  - Effect:
    - Vines stop being limited by one root box, so "a big cover on a dry foot goes
      dormant" is lost unless a path-length hydraulic limit replaces it.
    - Colonies lose identity: contests between lineages go, and the spread-from-root look
      changes.
    - It is not worth doing for the cost, since V0 gets most of the saving without
      changing the biology.
- **V3. Rock-seep drinker** (alien lithophyte).
  - Faces draw water from the wall itself: the pore or bucket water of the wall voxel's
    column, or a seep flux where the water table meets a cliff (springs and outlets
    already exist).
  - Cost: one bucket read per face, cheap after WATER-TABLE (b) and expensive on
    per-voxel pore.
  - Effect:
    - The vine maps wet cliffs and springs, a visible trace of the hydrology.
    - It becomes a dry-season refuge of nectar and beads for bellwings and seedporters.
    - It competes with glassfilm for wet land faces, and draws the walls' water down.
    - It ties a new organism trait to an existing system, which the alien direction
      favours.
  - **Outcome (2026-10-19): built and merged behind `flora.latticevine.seep_drinker` (default off),
    bada1f90.** Faces drink their wall cell's pore water (a row under the table draws from the aquifer);
    the root box stays a source. Paired 8 seeds × 2 h (+ 4 dry): vines take ~45 % of their water from
    walls, carry 12–20 % more faces and ~20 % more flowers, nectar and beads; water conserves exactly; every
    other plant and animal within seed noise; cost small. **Not seen:** a dry-season refuge (visits and
    bellwing/seedporter intake unchanged: pollinators, not nectar, are the limit) and wet-cliff mapping
    (walls dry only to ~0.7 of field capacity in 2 h, mostly by drainage and weather; founding fills every
    rock pore to field capacity, so all walls start wet and vines don't concentrate on wet ones). Open for
    Wrysk: flip as is, or first found rock at a drier, weather-set moisture so wet cliffs stand out.
  - **DECIDED by Wrysk 2026-10-19: found rock drier first, then switch it on.** "yeah probably try B
    for the vines, am curious." Building as ROCK-FOUNDING (drier founding as the default, seep drinker
    on by default, paired read of the wet-cliff map).
  - **Outcome (2026-10-19): merged e8f26a4b.** Paired read on the wide world (8 seeds × 2 h, plus 4 dry
    season): the map shows at founding (vines sit on wet walls ~1.7× their share for the first 30 min),
    but rain rewets open walls from 44 % to 75 % wet within ~60 min, because rock pores don't evaporate
    (roofed walls stay dry). The drinker then dries the walls its vines sit on, so vines end up on
    drier-than-average rock. In the dry season the walls keep their contrast, but vines still don't
    gather on wet walls or springs (spring share 3 % in every arm): their spread doesn't depend on the
    wall. Vines +16 %, flowers +19 %, fruit +25 %; populations, tick time and ledger unchanged. Open for
    Wrysk: whether vines should map wet cliffs by rock faces drying between rains, new vine faces needing
    a wet wall, or both.
- **V4. Host-tapper** (dodder-like).
  - The vine climbs woody crowns as well as rock, and draws reserve from vaulttree or
    lanternberry stands through a link per host.
  - Cost: new climbing geometry (vine faces are terrain-only today) and per-host links.
  - Effect:
    - A real check on woody booms ("balance through roles").
    - A new pressure on the groves Wrysk wants ("vault trees to spread for sure"), which
      may conflict with his succession end state.
    - The largest change of the five.
- **V5. Canopy starter** (hemiepiphyte-like).
  - Gut-voided vine seeds (`deposit_vine_seeds`) germinate on high ledges and must send a
    root down to a foot before they earn more than seed reserve.
  - Cost: small (a root-reach timer).
  - Effect: vines appear high first, tied to seedporter roosts, and hanging curtains grow
    from the top.

---

## 7. Expected savings, staging and tests

### Savings (estimates from §1; wide world, 2 threads, late world)

- **Flora.**
  - The ground covers' stand work is about 1.8 ms/tick. A field cell at face resolution
    costs est. 20–30 % of a stand: no layer iteration, no cover-to-cover shade queries,
    one bucket read.
  - That is **−1.3 to −1.5 ms**, plus −0.2 to −0.4 ms of seed bank (scalar density
    instead of cohorts for 2/3 of stands).
  - **About −1.6 to −1.9 ms of flora's 4.49 (−35–42 %), or −6–7 % of the 27.9 ms tick.**
- **Vine V0:** est. −0.35 to −0.5 ms more.
- **Fauna (unmeasured):** the cone grid and live grid map ~13k stands instead of ~42k, and
  turf growth stops triggering full rebuilds. This could be larger than the flora saving.
  Slice 0 measures it.
- **Pack:** stand keys 0.45 ms and canopy 0.60 ms of the wide pack (hybrid handoff H3) fall
  roughly with the ground covers' share, unless option (a) stamps as many tufts.
- **At colony-map scale:**
  - Woody stands scale with area at about 1/3 of today's count.
  - The field scales with area at 1/4–1/5 of a stand's cost per cell, or 1/16–1/20 on a
    2×2 grid.
  - The stand-proportional flora cost per m² drops about 2.5–3× at face resolution and
    about 4–5× with the coarse grid.

### Standard practice

- **DGVMs** keep woody vegetation and grass differently:
  - LPJ: grasses as fractional cover of plant functional types per grid cell, and trees as
    an average individual per type.
  - LPJ-GUESS and ED/FATES: tree cohorts or patches over a continuous herbaceous layer.
- **Gap models** (JABOWA/FORET, SORTIE) simulate trees individually and the herb layer
  coarsely or not at all.
- **Clonal spread** is commonly reaction-diffusion or a cellular automaton (Fisher–KPP
  fronts).
- **Grazing in DGVMs** removes leaf stock from the grass layer per cell (for example LPJmL's
  grazing module).

### Slices, in order

Each slice is one package that merges and iterates. Slow clocks branch from a saved world
(Verification policy). The default check is 8 seeds × 2 h, judged by spread.

0. **Probe** (optional, cheap): a profile scope on cone-occupancy refresh and the live grid,
   plus the ground-cover share of bank cohorts.
   - Check: a 10 sim-minute wide run on main.
   - It sizes the fauna saving before anything is built.
1. **Field core** behind a switch, `flora.groundcover_field`, default off. State, light from
   individual crowns, drink (root box now, top bucket once WATER-TABLE (b) merges), income,
   growth, senescence to litter, dormancy, drowning, founding at equilibrium fill, ledger
   flows, census cover columns.
   - Check (t = 0 first): founding cover in faces ≈ today's founder stands.
   - Then 8 seeds × 2 h paired main vs switch on:
     - ground-cover standing foliage within seed spread;
     - ledger residual at rounding;
     - cured share in a dry-season fixture (sign).
2. **Spread, seeds, succession.** Vegetative spread, seed density and establishment, burrs,
   turf-over-pad displacement, woody recruits on field cells (CONTEST shade both ways).
   - Check: load the minute-240 wide saves (as the 1016 jobs do) and run 2 h both arms,
     reading:
     - `meadow_patch_max` and `meadow_patches`;
     - the `succession:` woody and cover shares;
     - springturf cover vs stand-equivalent;
     - turf and pad cover trend.
   - Wrysk judges the end state, not a number.
3. **Consumers.** `Meal::Field` bites, hunt test, feeding cone, cone occupancy classes, live
   grid, burr pickup, habitat reach.
   - Check: 8 × 2 h paired, reading:
     - leaf offtake (leaf_eaten / leaf_produced; 20 % today);
     - frondgrazer and loftstrider populations;
     - consumed organic;
     - fauna `sense` ms.
4. **Presentation** by the option Wrysk picks (§5).
   - Check: headless stills main | branch, same seed and minute, big labels: a meadow, a pad
     under trees, a dry-season brown, a grazed lawn.
   - MP4 of grow-in and cure (x264 yuv444p crf 12, side by side).
5. **Flip the default and delete the stand path for ground covers.** Snapshot schema bump
   (new worlds only), test port.
   - Check: phase timings on wide at display fidelity (quick job) and the slice-3 paired
     census once more.
6. **Coarse field grid** (2×2) with the water-table buckets, if Wrysk wants coarse sim
   under 0.125 m terrain.
   - Check: the same as slice 3, plus stills for blockiness.
7. **Vine V0** (independent; it can run any time).
   - Check: the rate tests, then 8 × 2 h paired on vine faces, flowers, beads eaten, and
     cover ms.

**Tests come from a separate authoring pass** (opus-high), written before slices 1–3. They
specify behaviour, not tuned numbers:
- conservation of organic, mineral and water through the field;
- a bite never takes below refuge;
- spread never exceeds free space;
- a woody recruit is shaded by the field and shades it back;
- a cured cell wakes on water;
- a burr picked up from turf lands as seed density.

### Paired results (slices 1–3 + parity + perch, 2026-10-19)

Main 92fd5a4c (stands) vs b6f4bcc4 (field on, after PARITY ebb8614c + PERCH d3298bc3), wide 8 seeds × 2 h
(`runs/lab/1019-063706-gcperch-field-ab-f51f`) and dry season 4 × 2 h (`-gcperch-dry-ab-3864`), all on eidolon.
Comparable on growth and whole ecology: cover 27.1k vs 28.0k faces at 120 min (springturf 20.9k vs 21.5k,
velvetpad 6.0k vs 6.2k, stonecushion 237 vs 271), meadow and woody shares, every species' count and intake within
seed noise, ledger residual ≤ 5e-9. The four gaps of the first pair are closed:
- frondgrazer intake (60–120 min) 42.4 vs 40.0 (was −25 %); dry 35.8 vs 34.8 (was −31 %);
- lanternjaw founders 4.6 vs 4.7 (dry 4.0 vs 4.75; was 3.0 vs 5.25);
- dry-season wake gradual like stands (per seed within ~0.01 cured share each minute; cured at min 60 0.105 vs 0.108);
- bellwing drownings 0.6 vs 0.4 (dry 0 vs 0); flyers spend ~28 % of perched time on field cells.

Residuals, minor: frondgrazer intake 3–10 % lower late (100–120 min 67.5 vs 60.5; seed 1 −20 %), around when
stripped field cells peak; cover fills ~9 % slower in the first 20 min (fewer separate meadow patches then, equal by
min 60); litter ~10 % higher over 60–120 min, equal by 120. Tick 31.4 vs 28.7 ms (fauna 26.3 vs 22.1, flora 4.9 vs
5.4: field drink 2.9 vs 1.5 ms, seed bank 0.04 vs 0.63 ms). Read scripts: session scratchpad `gcperch-read/`.

---

## 8. Decisions for Wrysk (one at a time)

- **D1.** Should springturf, velvetpad and stonecushion become a per-face cover field while
  every shrub, tree, bloomcrown, umbrellafrond, siphonreed and glowcap stays an individual
  stand? Recommendation: yes.
  - **DECIDED by Wrysk 2026-10-18 (D1-D4 together, option A):** "yeah id go with (a). would be
    good to see some before/after photos and sims and make sure things look sane and growth and
    overall ecology is comparable". So acceptance = before/after stills + paired sims on growth
    and whole-ecology numbers.
- **D2.** Should stonecushion, only 1.4 % of stands and living on rock, join the field with
  the other two covers rather than stay a stand? Recommendation: yes, so the ground-cover
  role has one code path.
- **D3.** Is it acceptable that individual turf and moss plants lose their identity, with
  births, deaths and lineages becoming cover gained and lost per cause? Recommendation:
  yes. Patches, spread and browning, which his direction is about, all survive.
- **D4.** Should a grazer's bite take from the sward stock of the cells under its mouth,
  with each cell keeping its own refuge and induced defence? Recommendation: yes. It keeps
  the food-budget numbers and reads as grazing a lawn.
- **D5.** Should the field wait for WATER-TABLE (b), so it drinks from the top soil bucket
  from the start? Recommendation: yes for the merge, while slice 1 can begin on the
  current root box.
- **D6.** Should the field start at one cell per support face, stored so a coarser 2×2 grid
  can come later together with the soil buckets? Recommendation: yes.
- **D7.** Which look should the field draw with:
  - (a) tufts using today's models placed by cover;
  - (b) a ground-surface layer;
  - (c) tufts near and a layer far?

  Recommendation: start from (a), so the change is invisible until he chooses otherwise.
  - **DECIDED by Wrysk 2026-10-18: (a) tufts with today's models.** "go with (a). we can do
    partially filled in models as well. perhaps worth spinning an art thread to rework like a
    set of variants at different density levels that works over like a 3x3 or 5x5 voxel area
    average." So the field exposes per-face cover the renderer can average over 3×3/5×5; density
    variants are an art-thread item, not this package.
- **D8.** May the latticevine keep its biology (base-rooted, sisters rooting at nodes)
  while its per-face update becomes event-driven to cut its cost? Recommendation: yes.
  It is not an ecological change.
- **D9.** Does he want a vine biology variant pitched as its own package (rock-seep
  drinker, host-tapper, or canopy starter)? Recommendation: the rock-seep drinker, after
  the water table lands, because it ties the vine to the hydrology and gives a dry-season
  food refuge. The choice is his.

  - **DECIDED by Wrysk 2026-10-18 (D8 + D9):** vine keeps its biology now with the event-driven
    face pass (my call, unvetoed); then the rock-seep drinker: "i like the rock-seep drinker. we
    can start it after." (after WATER-TABLE (b) lands).

**Conflict flags.**
- V4 (host-tapper) works against "vault trees to spread for sure" unless it is weak.
- Option (b) or a coarse grid changes the look, which is his call.

Nothing in this plan slows the plant clock, touches display water, or stops woody plants
overtaking grass.

## 9. Astra's challenges to resolve in the build (2026-10-18)

From `design/7_Research/astra-scalability-2026-10-18.md` §5.1. These are plan details, not
changes to Wrysk's decisions; the build brief must settle each with a test.
- **Root access:** one column's top bucket is not the same as today's lateral root footprint.
  Use explicit, precomputed root-access weights over neighbouring bucket columns (rock-supported
  cover drawing from adjacent soil; cover beside a wet pocket). Test adjacent wet/dry columns and
  rock/soil boundaries.
- **Field units:** define once whether foliage/base/reserve stocks are cell totals or densities on
  occupied area; derive cover-dependent capacities from the integrated mass. Refinement test: the
  same patch as one cell or four gives the same income and capacity.
- **Extinction tails:** continuous cover and first-order seed density can leave immortal remnants.
  Keep an explicit viability/extinction rule returning residual organic/mineral stock to its pool.
  Test patch removal with no immigration, and recolonisation from a real neighbour.
- **Grazing distribution:** equal foliage totals don't guarantee equal intake; check local
  depletion, travel and resource-seeking in the paired comparison, not totals alone.
