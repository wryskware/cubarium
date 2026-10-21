# HARVEST-BUDGET: stocks, fluxes and predicted crash thresholds per harvest pathway (wide world)

2026-10-19/20. Research only (exploration, no design_status). Written **before** the harvest-probe runs, for
`design/colony-sim-roadmap-2026-10-19.md` §5 P0 ("Harvest probe") and §2.1 (crash pathways). Every
threshold below is a prediction to be checked against the runs listed in §5; nothing here is a target or a
test pin.

**Sources.**
- Fluxes: the 24-h colony soak `runs/lab/1019-190345-colony-soak-b1df/continuation/colony/s{1..4}/census.csv`
  (main 06a2c90e, fresh wide world `config/desktop/terrarium-wide.toml`, rates over m120 → m340). That soak ran
  the study water at `water_every` 20 (before 241b205a); the probe runs at 1.
- Stocks: the two starts the probe branches from, the soak's own checkpoints at m363 (seeds 1 and 3, copied to
  `art/gen/runs/harvest-probe-2026-10-19/starts/`), read by the harvester's start row (`harvest.csv`, minute 363).
- Laws and knobs: the soak's resolved `colony/expanded.toml`; FOOD-BUDGET (`food-budget-2026-10-08.md`) for the
  laws; the food-budget decision (masses ×300 grazers and loftstriders, ×150 Veilhound, ×2 the rest; gut 7×).
- The whole-web model (`crates/cubarium-webmodel`) was **not run**. Its starts are terrarium/patch saves from
  2026-10-05 in a scratchpad that is gone, and its fits predate the mass, gut, lifespan and colony changes. Its
  structure is used (stocks, renewal, intake, the open-loop `Supply → Take` split), with wide-world numbers
  from the census. Refitting it to the wide world is a separate package.

## 1. The world at the start (m363, a 6-h wide world)

| stock | seed 1 | seed 3 | flux (soak m120 → m340, seed range) |
|---|---|---|---|
| vaulttree stands / crowned | 121 / 17 | 244 / 53 | stands +16 to +35/h (recruits); crowned +0.8 to +12/h |
| vaulttree wood / foliage (org) | 90 / 69 | 219 / 170 | largest single tree ~14–15 org whole |
| lanternberry stands | 1,635 | 2,045 | +100 to +300/h |
| standing fruit: stands / vines / nuts | 1.39 / 2.66 / 0.09 | 1.31 / 2.78 / 0.50 | fruit set 9.2–10.8/h (stands and vines); seedporters eat 0.37–0.63/h (4–6 %); the rest falls |
| dead wood (org) | 895 | 1,165 | input not logged; glowcaps 2,300–3,600 stands, capgnawers ~50 |
| ground mineral / in stands | 61,400 / 570 | 61,900 / 720 | inputs only seep and deposit; exports only by edits |
| frondgrazers (adults) | 63 (18) | 68 (18) | net +5 to +6/h; Veilhound kills 1.4–2.2/h |
| loftstriders | 2 (body 1,584) | 2 | no calves in 6 h |
| seedporters (adults) | 23 (8) | 14 (4) | Veilhound kills 0.3–5.7/h of them |
| Veilhound pack | 8 (4 adults) | 8 (4 adults) | eats 150–260 org/h of carrion |
| water: aquifer / free / pore / lake | 428 / 128 / 168 / 85 m³ | 421 / 108 / 172 / 60 m³ | stream 0.008 m³/s = 29 m³/h; aquifer −0.1 to −3.3 m³/h |

Whole world: fixation 61,000–79,000 org/h; leaf production 20,000–28,000/h; animals eat 3,300–4,100/h
(5 % of fixation, 13 % of leaf). The world is still young at m363: vaulttrees and lanternberries are still
spreading, grazers still rising. The probe reads harvest against that trend, through a no-harvest control on
the same start.

## 2. What a colonist takes (assumptions)

A colonist is ~13 kg and ~1 m (roadmap §8, Q2). It would be a new sim lineage, so its org-unit body and
intake depend on which existing lineage its mass is scaled from. **The two lineages disagree by ~50×**,
because the food-budget decision raised the leaf eaters' masses ×300 and the fruit eaters' only ×2:

- per unit body, every lineage eats about the same: grazers ~0.2/h (leaf eaten 3,150–3,840/h over ~60 grazers
  of mean body ~220, after the two loftstriders' share), seedporters 0.11–0.2/h (fruit 0.37–0.63/h is about
  half of the intake of 14–23 bodies of ~0.37);
- but org units per real kg differ: a frondgrazer (drawn 4 voxels, a 10–30 kg animal; take 20 kg) holds 450
  units at body_max, ~22 units/kg; a seedporter (0.2 m body, a marmoset ~0.35 kg) ~1.7 units/kg.

| scale | colonist body (org) | intake I_c (org/h), Kleiber-adjusted |
|---|---|---|
| grazer scale (the plants-matter scale) | ~290 | **~65** |
| geometric middle | ~80 | ~9 |
| seedporter scale | ~22 | ~1.3 |

The grazer scale is the one consistent with Wrysk's food-budget decision (animals eat a real share of the
plants); the seedporter scale is the known under-scale (seedporters eat 5 % of the fruit). The thresholds
below are given at all three, because the crash point of the food pathways moves with this choice.

**What a colonist gathers, per hour of sim time** (the sim day is 2 h, the year 10 h):
- **food:** diet half fruit, half meat (no farming in P0) → fruit 0.5·I_c, meat 0.5·I_c / 0.6 edible;
- **meat:** an adult frondgrazer carries ~560 org (the probe's hunt rows: 438–578 per removed body);
  at the grazer scale one colonist eats ~0.1 adult grazers/h;
- **wood, need basis:** fuel ~0.45 kg dry a real day (a 13 kg body, ~0.3 of a person's cooking fire) →
  ~1 org a sim day at the vaulttree's 0.42 kg/unit (`flora.vaulttree.foliage_kg_per_unit`, wood assumed
  alike) = ~0.5 org/h, about 0.04 of the largest trees per hour; **building** a 1 m colonist's shelter
  (~20 kg) is ~50 org, 3–4 large trees each, so during a build-out (the first ~3 h) about **1 tree/h per
  colonist**;
- **wood, labour basis:** one woodcutter fells and hauls a tree in ~20 min → 3 trees/h; one hunter takes
  1–2 grazers/h; a picker strips fruit faster than it sets (labour never binds fruit);
- **water:** drink ~0.5 L a real day → ~0.25 L/h at sim pace; a 10 m² garden irrigated at 5 mm/day →
  ~25 L/h. Both are ~10⁻³ of the stream.
- **mineral:** every export carries its mineral: fruit 1 % of its organic, grazer tissue 5 % (n_tissue
  0.05), wood its stand's share.

## 3. Per pathway: stock, renewal, threshold

Thresholds are in the harvest's own unit, then in colonists (C) at the grazer / middle / seedporter scale
where the pathway is food. "Crash" means within the 45-min harvest phase the stock or the consumer's intake
falls by half against the control, and the light phase (25 % of the rate) does not turn it back.

### 3.1 Fruit (lanternberry stands + latticevine beads)
- Stock ~4 org standing; renewal = fruit set P ≈ 10 org/h; seedporters eat only 4–6 % of P, the rest falls
  to litter. The harvester takes the richest holders first every minute.
- Below P the harvest only skims what would fall: seedporters lose little. Near P the harvester meets each
  new crop before most seedporters do. Above P the standing stock is gone in 4/(H − P) h and the shortfall
  is recorded; seedporter fruit intake goes to ~0, half their diet (the rest larvae and nuts).
- **Threshold H\* ≈ 9–10 org/h** (≈ P). In colonists eating half fruit: **0.3 C** (grazer scale), **2 C**
  (middle), **15 C** (seedporter scale).
- **Prediction:** a crash at 3–8 colonists on the grazer and middle scales. Recovery is quick (crops reset
  every rest period) once the harvest drops below P.

### 3.2 Felling vaulttrees (largest wood first)
- Crowned stock C0 = 17 (s1) and 53 (s3); net crown formation g ≈ +0.8/h (s1) and +9/h (s3); seedlings
  recruit 17–35/h but take hours to crown. Consumers: the two loftstriders (crown foliage), seedporters (nuts,
  tree checks, roosts), bellwing larvae and the colonies on their hosts.
- Felling F/h removes crowned trees almost one for one (the largest wood is crowned). Half the crowns go in
  the 45-min phase when F > g + 0.5·C0/0.75 h: **s1 ≈ 12/h, s3 ≈ 44/h**; over a 3-h session when F > g +
  C0/6 h: **s1 ≈ 4/h, s3 ≈ 18/h**.
- In colonists: need basis (fuel) 0.04 trees/h each, so **never** within 3–8 C; build-out basis 1 tree/h
  each → **s1 ≈ 4 C, s3 ≈ 18 C over a session**; labour basis 3 trees/h per woodcutter → **1–2 woodcutters
  (s1), 6 (s3)**.
- **Prediction:** a crash only in the sparse-crown world (s1) at build-out or labour rates; the loftstriders
  show nothing within 75 min (two bodies, slow starvation); recovery under the light rate only where 0.25·F <
  g (s1 at 2/h, s3 at all rates).

### 3.3 Hunting frondgrazers (adults first, at random)
- Adults A0 = 18 of 63–68; births come from adults only (~0.4/h per adult, ~7/h); juveniles take 5.5–11 h to
  reach birth_body; Veilhounds already kill 1.4–2.2 grazers/h. Adult inflow by maturation ~2–5/h against
  natural adult loss ~1–2/h.
- **Threshold h\* ≈ 4–5 adults/h** (adults and births fall by a third or more within 45 min above it).
- In colonists: meat need 0.1 adults/h each at the grazer scale (0.013 at the middle) → **40–50 C**;
  only **over-hunting** reaches it: 3–5 hunters at 1–2 kills/h.
- **Prediction:** no crash at colonist need; a crash at 10/h (adults −40 %, births −40 %). Recovery slow
  (maturation hours): the light rate (2.5/h) holds the adults flat at best. Watch the pack's switch to
  seedporters (`kills_chorister_seedporter`) as grazers thin.

### 3.4 Not run in the first submission (predicted no crash at colony rates)
- **Dead wood:** stock 900–1,170 org; a colonist burns ~0.5 org/h (0.05 % of the stock an hour). Hauling
  for fuel never reaches the glowcaps' supply at 3–8 C. Only clearing dead wood for building (hundreds of org)
  could, and its input rate is not logged yet: add a `dead_wood_in` column before testing it.
- **Killing Veilhounds:** not a rate question. The pack is 4 adults and 4 pups; a colony defending itself can
  kill the breeders in one encounter, and a lost species stays lost (Q4). Its downstream crash (grazer boom,
  bare turf) runs on the grazers' growth, +5–6/h toward a band of 40–90, so it needs hours and the turf's
  slack (grazers eat 13 % of leaf production) before anything bares. A later arm: `hunt` with
  `lineage = "veilhound"`, `max_total` 2 and 4, read over 3 h.
- **Water:** stream 29 m³/h, aquifer ~425 m³; colony use 0.03 m³/h at most. No pathway below ~10⁴ C. The
  dry season (off in these starts) and pumped works (P5) are the water questions; the probe's `aquifer` kind
  is there for them. Free-water withdrawal has no world command yet (only `WithdrawPore`, which returns as
  rain, and `ChargeAquifer`).
- **Digging soil:** left to TERRAIN-EDITS (batched digs at 0.125 m).
- **Mineral export:** 8 C at the grazer scale export ~20–50 mineral/h against a ground pool of 61,000: about
  0.05 %/h, 5 % a year. A slow fertility decline, not a P0 crash; read it from `ground_mineral` over the runs.

## 4. Summary of predictions

| pathway | threshold (own unit) | in colonists (grazer / middle / seedporter scale, or labour) | crash at 3–8 C? |
|---|---|---|---|
| fruit | ≈ 9–10 org/h (= fruit set) | 0.3 / 2 / 15 C | **yes** on grazer and middle scales |
| felling | s1 ≈ 4/h, s3 ≈ 18/h over a session (12 / 44 in 45 min) | build-out 4 C (s1), 18 C (s3); 1–2 woodcutters (s1) | **s1 yes**, s3 no |
| hunting grazers | ≈ 4–5 adults/h | need 40–50 C; 3–5 hunters over-hunting | **no** at need; yes if over-hunting |
| dead wood, water, mineral | — | far above 8 C | no |
| Veilhounds | one encounter | any colony that fights | the pack can be lost outright |

So the exit (two pathways crash at 3–8 colonists and recover when eased) is predicted to hold on the grazer
scale for fruit and on sparse-crown worlds for felling, and to fail for hunting at need rates. If fruit
crashes only on the grazer scale, the colonist lineage's mass scale is the design choice that decides it
(and the seedporters' ×2 masses are the known reason fruit looks so abundant).

## 5. The runs (first submission)

- Start: the soak's m363 checkpoints, seeds 1 and 3 (`starts/s{1,3}-m363`); binary 1fbcc494 (the harvester);
  `water_every` 1 (studies' fidelity since 241b205a); threads 3; staged (`run=`, check_min 3, segment 25,
  keep 1).
- Phases: harvest m363 → m408 at the full rate; light m408 → m438 at 25 % of it; end m438 (75 sim-min).
  Checkpoints let a crashed arm's recovery be extended with `resume=` after the first read.
- Arms (2 seeds each): control; fruit 3 / 9 / 20 org/h; fell 2 / 6 / 15 stands/h; hunt 1 / 4 / 10
  frondgrazer adults/h. 20 runs.
- Cost: 75 sim-min at 36–45 ms/tick on 3 threads (measured on the release build under load 33) ≈ 1.1 wall-h
  each with load and start, ≈ 3.2 thread-h; ≈ 64 thread-h in all.
- Read: `art/gen/runs/harvest-probe-2026-10-19/read.py` (each arm against its seed's control at m408 and m438,
  the pathway's stock and the consumer's intake, the crash and recovery calls of §3).

## 6. Result (2026-10-20, read `art/gen/runs/harvest-probe-2026-10-19/read.txt`)

Seeds 1 and 3 at 45 sim-min of harvest (m363–m408), then 30 min at a quarter of the rate; every arm against its
seed's control. Residuals stayed ≤ 3e-9.
- **Fruit** crashed as predicted at ≥ 9/h. At 9/h the stock fell to about a third of control (r 0.33–0.34), and at
  20/h to 2.5–3 % with a shortfall of 3.7–4.3 org. Both recovered to 0.6–0.85 of control within the light phase.
  3/h held at 0.73–0.78. Seedporter numbers fell (seed 1: 23 → 17 at 9/h and 14 at 20/h, against 22 in control),
  and none starved inside the window.
- **Felling** crashed on the sparse-crown seed only, as predicted. Seed 1 at 15/h halved the vaulttree stock
  (17 → 9, r 0.48–0.53) and foliage (69 → 18.5) and had not recovered by m438. Seed 3 at 15/h dipped to r 0.84.
  2 and 6/h held on both seeds.
- **Hunting** did not crash at 4/h. 10/h cut frondgrazers by about 15 % against control (52 vs 59–62) and was
  recovering (seed 3) or not yet recovering (seed 1). The Veilhounds' numbers and kills were unaffected.
So the predicted exit holds: fruit and sparse felling crash within 3–8 colonists' takes and recover when eased,
and hunting at need rates does not. Which pathway a colony crashes first is set by the colonist lineage's mass
scale (§2), an open design call.
