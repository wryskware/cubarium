---
design_status: exploration
last_reviewed: 2026-10-27
decision_refs: []
---

# FOOD-WEB-GAPS: where the web is thin, what niches are missing, and which failures can end the colony

2026-10-27. Research and writing only: no code, runs or builds. This report decides nothing. Each topic in it is a
proposal to bring to Wrysk one at a time. Looks and names are Wrysk's; the placeholder words below are only labels.

**What Wrysk asked for** (`design/ecology-balance.md`, "Failure scenarios", 10-26/27):
- a failure "has to affect the colonists ... like its a lose-game scenario";
- "think out of the box ... other animals or niches we should add";
- one or two scenarios that play out in 24 h real, time-lapsed with eco stats, as pitch-deck slides.

**Wrysk's answers of 2026-10-27,** relayed by the coordinator. They are direction, built in below:
1. "starving veilhounds should definitely be more bold and attack colonists for food." Over-hunting, or fencing off all
   the frondgrazers as livestock with none left for the hounds, makes them very aggressive toward colonists. Two things
   drive it: hunger, and a "disposition towards colonists" meter still to be added (the animals' sentiment line in
   `design/colony.md`, "The game"). This is chain #1.
2. Disease is "always a good route". Wrysk isn't sold on a snail-borne version, because it's unclear why colonists would
   kill snails. Wrysk prefers lanternjaws as the trigger:
   - colonists kill them out of fear;
   - or, the version Wrysk likes, colonists harvest lanternjaw tails for a valuable "glow orb" material that lets them
     build artificial lights.
3. Lanternjaws should be scavengers.
4. The night insect hunter could be the lanternjaw ("or one possibility").

**Sources.**
- The run: `/home/wrysk/wryskware/cubarium/runs/eco-health-2026-10-25/summary.txt`, the 24 h study from line 232. Arm
  `colony_off` (tree-guard colonies off) is at lines 234–327; arm `colony_on` (the shipped default) at 329–422.
- Per-minute columns come from `.../lab-24h/{early,continuation}/<arm>/s<N>/census.csv`. They were read with a throwaway
  script, sampled at m0/240/720/1200/1440 and at the last row.
- No colonist was placed in this run (summary.txt:245–247, :340–342). Every claim about colonists comes from code and
  plans.
- Clock: 1× real time, a game day is 2 h, a game year 10 h; 24 h real is 12 game days.

## 0. The short version

- **The web is a tree, not a mesh.** Most lineages have one food class and one main eater. Three of eleven are not
  replacing themselves at 24 h (Veilhound, loftstrider, ripple-snail); a fourth, the capgnawer, has been fixed since. The
  two big herbivore stocks, bellwings and frondgrazers, are held by old age, not by eaters.
- **The hound → bellwing cascade does not run on today's web.**
  - Bellwings boom with or without Veilhounds: seeds that lost the pack ended at 685 and 733, seeds that kept it at 730
    and 563.
  - Hounds caused 16 % of adult bellwing deaths (308 of 1,903, :271).
  - The tree-guard colony is the brake that bites (427 with it vs 708 without, :331 vs :236).
  - Larvae eat about 0.15 % of all leaf growth, so a boom costs nothing today.
- **Wrysk's two chains:**
  - Chain #1, the hungry pack, runs mostly on existing code. It needs hunger-driven boldness, the disposition meter, and
    the pack's baseline fixes in flight.
  - The glow-orb chain needs lanternjaws numerous enough to hold something first, about 4–6× today's numbers. Their
    egg-hatch gate, not food, is what keeps them few.

## 1. The web as it runs

### 1.1 Who eats whom (code)

| lineage | eats | struck by |
|---|---|---|
| littershredder | litter, carrion (`crates/cubarium-voxel-fauna/src/body.rs:2482`) | lanternjaw, seedporter |
| frondgrazer | foliage 0–0.5 m (`body.rs:2596`) | Veilhound; lanternjaw (young only, `body.rs:2110`) |
| lanternjaw | carrion of its kills and found carcasses (`body.rs:2758`; `scavenge_carrion: true`, `body.rs:2730`); main prey bellwing and capgnawer (`prey_weight`, `body.rs:2109`) | Veilhound (a lone hound can't take an adult: it needs 2–4 packmates, `body.rs:2748-2752`); seedporter (free juveniles). Its larvae ride hosts as ectoparasites; seedporters groom them off (`groom.rs:1`) |
| capgnawer | caps, litter (`body.rs:2841`) | lanternjaw |
| loftstrider | foliage 0.8–3.5 m (`body.rs:2910`) | Veilhound |
| ripple-snail | glassfilm (`body.rs:3392`) | lanternjaw, only ashore (`body.rs:2111`) |
| bellwing | nectar (`body.rs:3022`); larvae eat vine and vaulttree leaves | lanternjaw, Veilhound, seedporter at rest; seedporter and tree-guard eat larvae |
| seedporter | fruit, carrion, larvae (`body.rs:3084`); catches shredders, bellwings, lanternjaw young (`body.rs:3110`) | Veilhound, lanternjaw (young, grounded) |
| Veilhound (`Founder::Chorister`) | carrion of its kills (`body.rs:3228`); strikes frondgrazer, lanternjaw, loftstrider, bellwing, seedporter, colonist (`body.rs:3205-3216`, COLONIST-BODY) | nothing (one death by a loftstrider kick, :372) |
| tree-guard colony | larvae on its host, plus a sap or vine-fruit top-up (`body.rs:3279`; `colony.rs:1-40`); deters browsing (`colony.rs:28-31`); absconds when its host is gone (`colony.rs:22-26`) | nothing (anchored, `body.rs:2089`) |
| colonist | fruit, carrion (`body.rs:3345`); hunts by colony job: not flyers, and the prey must be at least 0.1 of a colonist's body (`crates/cubarium-voxel-colony/src/quarry.rs:8-10`) | Veilhound, lanternjaw; a lanternjaw larva can ride any non-lanternjaw body (`step/births.rs:1947-1979`) |

- **Pollination:**
  - bellwings make nearly all stand flower visits;
  - seedporters pollinate vine flowers by contact (`body.rs:3096`);
  - an unvisited flowering sets 0.1 of a full crop (`design/7_Research/colonist-food-2026-10-21/budget.md` §1).

### 1.2 What holds each lineage (`colony_off` arm; r = recruits per adult death)

| lineage | m0 → m1440 (median [min–max]) | r | what holds it | single points of failure |
|---|---|---|---|---|
| bellwing | 94 → 708 [563–733] (:236–238) | 2.02 | **old age**, 55 % of adult deaths (1,039 of 1,903). Predators take 45 %: lanternjaw 388, Veilhound 308, seedporter 165 (:271) | the main pollinator; two larva hosts |
| frondgrazer | 21 → 82 [65–90], still rising (:251–253) | 1.31 | **old age** (105 of 130 adult deaths); 0 starved; Veilhound kills 25 adults + 51 young (:284) | one eater |
| littershredder | 21 → 59 [55–103] (:257) | 1.32 | **eaters of young**: seedporter 105, lanternjaw 47 (:290) | none |
| seedporter | 10 → 16 [8–24] (:266) | 1.07 | mixed (:299) | its fruit depends on bellwing pollination |
| lanternjaw | 0 → 2 [0–6]; gone in 1/4 (:254–256) | 1.45 (n = 29) | **births and the hounds**: 15 of 20 adult deaths are Veilhound kills (:287); 0 starved (census) | the egg gate; one eater |
| capgnawer | 16 → 28 [21–48] (:239) | 0.05; 0.19 after the fix (`runs/capgnawer-stage-2026-10-25/capgnawer.txt`) | nothing; recruitment failed (:274) | one food, one eater |
| ripple-snail | 21 → (peak 80) → 20 [15–31] (:263) | **0.14** | **lanternjaw on young ashore**: 104 of 164 young deaths (:296) | one food, one eater, one habitat |
| loftstrider | 2 → 2; gone in 1/4 (:260) | **0.00** | no recruit; 4 of 8 calves killed by Veilhounds (:293) | one family |
| Veilhound | 4 → 1 [0–3]; gone in 2/4 (:242, :302–314) | **0.33** | its own breeding: one litter per seed at m220; pups removed at independence; founders age out; breeder reserve 0.05–0.38 afterwards | one pack, one breeder |
| tree-guard (`colony_on`) | 16 → 80 [60–113] (:343) | 10 | its food: 137 young starved (:377) | one food |

**Kills by count:**
- Veilhound: bellwing 331, frondgrazer 76, seedporter 32, lanternjaw 24, loftstrider 4.
- Lanternjaw: bellwing 398, ripple-snail 126, littershredder 56, capgnawer 36, seedporter (young) 25.
- Seedporter: bellwing 171, littershredder 137, lanternjaw young 10.

**The lanternjaw's demography** (census, last row per world, `colony_off` s1–s4):

| column | per world |
|---|---|
| founding eggs buried | 21–24 |
| eggs laid in 24 h | 13–45 (`colony_on` up to 97) |
| eggs hatched | 10–17 |
| eggs that died unhatched | 20–29 (`colony_on` 14–51) |
| alive at a time | 0–12 |
| starved | 0 |
| carrion eaten | 14–35 org (`colony_on` 3–60) |

Hatching needs 2–10 distinct prey heard over a clock-day, dusk, and no adult of its own near
(`crates/cubarium-voxel-fauna/src/predation.rs:284-293`, `:343-356`). Eggs stay viable for 6–24 h. So most eggs die
waiting, and its numbers are capped by the hatch gate and by hound kills, not by food.

### 1.3 Plants and pools

- **Leaves.** Cumulative `leaf_eaten` / `leaf_produced` is 21–24 % at m1440, inside Wrysk's 10–30 %.
- **Larvae.** `larva_leaf_eaten` is 730–920 against 5.4–6.7e5 produced, about 0.15 %. A stripping outbreak needs about
  100× that on a host; that number belongs to BW-OUTBREAK's budget.
- **Tree-guards hold larvae.** Larvae on vines at m1440: 325–785 with colonies on, 1,158–1,405 off. With them on, seed s2
  held at 185 bellwings (:411–422).
- **Carrion.** About 800–2,600 org stands at any time; 750–1,660 org/h decays uneaten
  (`colonist-food-2026-10-21/budget.md` §1). Lanternjaws eat 14–60 org a day, about 0.1 % of the carrion going by.
- **Succession is still moving at 24 h.**
  - Springturf falls from about 26k to 17.6–21.5k stands.
  - Stonecushion rises from about 0.5k to 11–12.6k.
  - Glowcap reaches 27–29k.
  - Siphonreed peaks near 2.1–2.5k, then halves.

### 1.4 The five weakest points

1. **The Veilhound can't replace itself** (r 0.33, gone in 2/4). Everything top-down hangs on it, including the
   lanternjaws' numbers.
2. **Bellwings have no eater that rises with them,** and their boom costs the world nothing.
3. **Frondgrazers are held by age.** They are also the colony's one meat stock, shared with the pack
   (`colonist-food-2026-10-21/budget.md` §3).
4. **The water thread is film → snail → lanternjaw only.** Colonists have no water need (the fauna and colony crates
   contain no "thirst" or "drink").
5. **The lanternjaw and the small specialists can't build numbers in a closed world.**
   - The lanternjaw's egg gate keeps it at 0–12.
   - The capgnawer, loftstrider and snail sit near zero recruitment.
   - Each asteroid is a closed web with no immigration (`design/game-pillars.md`, "The setting"; MacArthur & Wilson 1967), and at
     2–15 bodies bad luck is extinction (Gilpin & Soulé 1986).

## 2. Gaps against real guild structure

| guild | present | gap |
|---|---|---|
| Apex predator | one Veilhound pack | No redundancy. |
| Mesopredator | lanternjaw | Held down by hounds, a set-up for mesopredator release (Crooks & Soulé 1999; Prugh et al. 2009). |
| Aerial and night insectivore | nothing on the wing; the lanternjaw lures at rest | The main missing role. Wrysk suggests the lanternjaw could fill it. The real controllers are bats and nightjars (Boyles et al. 2011). |
| Scavenger | littershredder, seedporter, and the lanternjaw by switch | Wrysk wants the lanternjaw as a scavenger. Today it takes about 0.1 % of the carrion. The real analogues are hyenas (Kruuk 1972) and vultures, whose loss fed disease (Ogada et al. 2012; Markandya et al. 2008). |
| Decomposers and wood-borers | decay, glowcap, shredder, capgnawer | No animal wood-borer. Timber only rots by water (`crates/cubarium-voxel-colony/src/wear.rs:1-23`). |
| Seed predator | seedporter eats nuts | The seed bank and fallen fruit (85–90 % of fruit) go uneaten (Janzen 1971; Jones et al. 1998). |
| Pollinators | bellwing, seedporter by contact, the 0.1 floor | Fruit hangs on one flyer (Kremen et al. 2002). |
| Aquatic | film, snail | No predator, reed eater or decomposer in the water. |
| Parasites and disease | lanternjaw larvae as ectoparasites; grooming | No disease. The sickness seam returns 1 (`design/latrine-2026-10-26.md:25-27`). |
| Mutualists | pollination, seed carriage, tree-guards | No root mutualist; the 10-27 mycelium plan is its seat (Smith & Read 2008). |
| Ecosystem engineers | plants; colonists dig | No animal engineer (Jones, Lawton & Shachak 1994). |
| Browse bands | 0–0.5 m and 0.8–3.5 m | The 0.5–0.8 m band is free. |

**What the world suggests:**
- **The red dwarf:**
  - flares as a disturbance (Shields, Ballard & Johnson 2016);
  - low UV, which favours a big fungal guild (Wrysk 10-27);
  - near-IR as a trophic signal.
- **The Core:** a spring-seep community that dies with the pump (Van Dover 2000).
- **The colonists' light and waste:**
  - near-IR lamps, glow-orb lights above all, pull bellwings the way street lights pull moths (Owens & Lewis 2018), and
    the predators follow (Rydell 1992);
  - latrines, dumps, butcher waste and stores are rich new patches that something should eat.
- **Faces and torus:** habitat patches persist only if flyers or dormant stages cross between them.

## 3. Niches, pitched by role (placeholders only)

**Cost:**
- **field:** a per-site or per-host pool, like the larva field; cheap.
- **body:** a new `Founder`: about 30 match arms in about 15 files, plus the per-body loops
  (`design/colony-plan-2026-10-18.md` §1).

### L. The lanternjaw as keystone (Wrysk's answers 2–4; no new body)

- **L1. Numbers that follow the bellwings.**
  - Proposal, a design call: eggs "hear" resting, perched and swarming bellwings as prey footfall, so hatching rises with
    the dawn and dusk swarms. That is a numerical response by situation, not by reward.
  - The arithmetic:
    - lanternjaws kill about 100 bellwings per world per day, roughly 25 per lanternjaw-day at a mean of about 4 alive;
    - the bellwing surplus is recruits minus adult deaths: about 490 a day with colonies off (962 − 476), and about 300
      with them on (625 − 328, :365);
    - so holding the boom takes 12–20 more lanternjaws, **about 16–24 per wide world (4–6×)**. Fewer if the kill rate
      rises with swarm density (a type II response, Holling 1959).
  - Their food is not limiting (0 starved).
  - **Side effects:** 4–6× more lanternjaws also hit their other main prey. Snail young are already at r 0.14 and
    capgnawers at 0.19, and both could go extinct unless the extra take falls on bellwings. The colonists, whom
    lanternjaws strike, get more danger too.
- **L2. Scavenger.**
  - Today the switch is on but takes about 0.1 % of the carrion going by.
  - Following the carrion scent is the seat (SCENT-CARRION, `design/pollination-carrion-plan-2026-10-22.md`). The
    analogue is the spotted hyena (Kruuk 1972).
  - What matters for the colony is the carcasses near camp: butcher waste, kills dragged near the den, harvested bodies.
    The whole carrion pool doesn't matter here.
- **L3. Night bellwing hunter.**
  - This is already its main kill (398). L1 makes it a regulator.
  - The alternative is N2 below, as a separate body.
  - The trade-off: folding roles into one lineage makes the harvest chain strong, but leaves the web with one more single
    point of failure.
- **L4. Glow-orb harvest.**
  - A butcher product from the lure or tail, and lights built from it. Needs building.
  - Orb lights are near-IR flower mimics, so they pull bellwings to camp, and the remaining lanternjaws hunt at them.

### Other candidates (ranked)

- **N1. Insect blight.**
  - Role: a fungal disease of bellwing larvae and roosts; transmission rises with larva density and wetness.
  - Its cadaver caps feed capgnawers, and colonists too if Wrysk picks "edible" over "dangerous".
  - Holds bellwing booms with a real bust. Analogue: *Entomophaga* on gypsy moth (Hajek 1999; Elkinton & Liebhold 1990).
  - Cost: a **field** (a hazard on the larva cohorts, like the tree-guards', `colony.rs:8-13`). Low.
- **N7. Filth flies.**
  - Role: breeds in carcasses, dung, latrines and dumps; eaten by the lanternjaw's lure and by seedporters.
  - Carries sickness to stores and food. It is the link from uncleaned carcasses to colonists.
  - Analogue: house flies as disease carriers (Graczyk et al. 2001); cholera and sanitation (Snow 1855).
  - Cost: a **field**, plus sickness.
- **N4. Seed and store raider.**
  - Role: eats fallen fruit, seeds and stores; a second lanternjaw prey.
  - Analogues: Jones et al. 1998 (acorns → mice → disease); Stenseth et al. 2003 (rodents and stores); Ostfeld & Holt
    2004 (predators cut rodent-borne disease).
  - Cost: a **body** (small walker) or a field. Medium.
- **N5. Wood-borer.**
  - Role: eats dead wood and timber walls.
  - Analogues: termites (Bignell & Eggleton 2000; Rust & Su 2012); bark beetles (Kurz et al. 2008).
  - Cost: a **field** beside the water wear in `wear.rs`. Low-medium.
- **N8. Mid-band browser (0.5–0.8 m).**
  - Role: a second meat staple for the pack and the colony. It eats flowering crowns, so it also pulls on the nectar
    supply under bellwings.
  - Analogue: browsers sharing out height (du Toit 1990).
  - Cost: a **body** on the frondgrazer template. Medium.
- **N2. Night aerial insectivore.** The separate-body alternative to L3 (Boyles et al. 2011). Medium-high.
- **N9. Shore ambusher.**
  - Role: eats snails in the water and makes water points dangerous.
  - Analogue: crocodilians at water points (Lamarque et al. 2009).
  - Cost: a **body**. Medium-high.
- **N10. Water engineer.**
  - Role: eats reeds; its dams hold dry-season water.
  - Analogue: beavers (Naiman, Johnston & Kelley 1988; Hood & Bayley 2008).
  - Cost: high, and it needs a colonist water need.
- **N11. Root mutualist.** Groves regrow only where it survives (Smith & Read 2008; Nuñez, Horton & Simberloff 2009).
  Fold it into the mycelium plan.
- **N6. Snail fluke.** Demoted, since Wrysk isn't sold on it. Analogue: schistosomiasis (Sokolow et al. 2015).
- **N12. Second pollinator.** Redundancy for fruit (Klein et al. 2007).

## 4. Lose-game chains

**Markers:** **exists**, **weak** (in code but too small, slow or unproven), **needs building**.

### A. "Hungry pack" (Wrysk's chain #1)

1. Colonists over-hunt grazers (`jobs/hunt.rs`, `quarry.rs`) — **exists**. Or they pen them as livestock — **needs
   building**.
2. The pack goes hungry; the breeder reserve is already 0.05–0.38 — **exists**. The pack also dies out with no player in
   2/4 seeds — **too strong today**. Fix it first (VH-STAY, VH-FEED, VH-DRAG).
3. Hunger raises boldness: a hungry pack accepts riskier targets (colonists, pens) — **needs building**.
   - The seat is the pack's prey choice (`body.rs:1027`) with a hunger term, beside the fixed bold–shy temperament.
4. A disposition meter toward colonists, moved by what colonists do (killing hounds, taking their kills, penning their
   prey, maybe feeding them) — **needs building** (`design/colony.md`, "The game", "The animals' sentiment").
5. Hounds strike colonists in their size window — **exists** (`body.rs:3205-3216`). Colonists defend by party odds
   (`design/hunt-odds-2026-10-25.md`).
6. Colonists die — loss.
   - Branch: if the colony kills the pack, the lanternjaws lose 75 % of their adult deaths (:287) and rise. That leads to
     night kills at camp, or into chain B.

- **Timescale:** a big meal every 1–2 game days (2–4 h real), so hunger builds within hours of the grazers going. Fits
  24 h.
- **Signs:**
  - grazer count;
  - the pack's mean reserve and its hunts given up (`hound_give_ups`);
  - hounds seen near camp, and standoffs;
  - the disposition meter;
  - pen losses.

  Sensors: a census board, plus sightings at the camp's edge.
- **Avoid or recover:** leave wild refuges and quotas, leave carcasses for the pack, fence in stone, travel in groups.
  Killing the pack opens chain B's branch.
- **Analogues:** lion attacks on people rose where wild prey was depleted (Packer et al. 2005). Wolf attacks are tied to
  habituation and depleted prey (Linnell et al. 2002). Food-conditioned bears (Herrero 1985).

### B. "Glow harvest" (Wrysk's lanternjaw route)

1. Colonists kill lanternjaws for glow orbs, or out of fear. The hunt job **exists**; lanternjaws counter-strike
   (**exists**); orbs and lights **need building**.
2. Lanternjaws fall — **exists**. At 0–12 alive they go extinct fast, so this needs L1 first.
3. Night predation on bellwings drops. The lanternjaw does 46 % of adult bellwing predation (398 of 861) — **weak** until
   L1 makes it a regulator.
4. A bellwing and larva outbreak — **in flight** (BW-OUTBREAK). Stripping reaches the colony's food — **needs building**
   (Wrysk's call: crops later, or a meadow host now; analogue: armyworm, Rose, Dewhurst & Page 2000).
5. Carcasses near camp go uncleaned: butcher waste, harvested bodies, hound kills — **needs L2**. Then flies (N7) and
   sickness — **needs building**.
6. Orb lamps pull bellwing swarms into camp at night, and the surviving lanternjaws hunt there — **needs building** (the
   lure behaviour exists).
7. Prey release:
   - snails and capgnawers recover;
   - raiders (N4, if built) boom on the freed fruit and seed, bringing store losses and rodent-type disease (Ostfeld &
     Holt 2004).
   - A disease route needing no new species: butchering lanternjaws as a zoonosis (Wolfe et al. 2005); it needs only
     sickness.
8. Sickness or starvation — loss.

- **Timescale:** removal takes hours; the bellwing response about a day; sickness hours. Fits 24 h if lanternjaws start
  numerous.
- **Signs:**
  - lanternjaw and egg counts;
  - night swarms at camp lights;
  - larvae per host;
  - carcasses near camp;
  - fly density;
  - sick colonists.
- **Avoid or recover:** harvest quotas, harvesting away from camp, burying or burning carcasses, keeping den refuges,
  shading the lamps. The tension is the point: fewer lanternjaws are safer tonight and worse next week.

### C. "Swarm year" (felling)

1. Felling vaulttrees (`jobs/fell.rs`) — **exists**.
2. Tree-guards abscond or starve (`colony.rs:22-26`) — **exists**.
3. Larvae lose their brake (427 vs 708) — **exists**.
4. Outbreak, then the colony's food stripped, then starvation — as in B.4.

- **Timescale:** hours. Fits 24 h.
- This is the best-evidenced chain, and the fallback if L1 can't be made to hold bellwings.

### D. "Gnawed larder"

A fruit surge (exists) feeds raiders (N4, needs building), who eat the stores (store and pile exist) before the dry
season (an option). The lanternjaws boom on the raiders. Timescale: hours plus the dry season.

### E. "Bad water"

Waste sited near water (exists) breeds flies (N7, needs building), which bring sickness (needs building). Timescale:
hours. The snail-fluke variant is demoted.

### F. "Dry pump"

Over-drawing water, or hunting the water engineer (N10), through the dry season (an option) leaves no water (needs a
water need). One dry season; long-game value.

### G. "Rotten walls"

Timber walls (exist) host borers (N5, needs building); the walls fail and predators reach the sleepers (exists).
Probably longer than 24 h.

### H. "Silent groves"

Killing pollinators and seed carriers keeps groves from returning (exists). Game years.

**Ranking:**

| rank | chain | timescale |
|---|---|---|
| 1 | A, "hungry pack" | hours; fits 24 h |
| 2 | B, "glow harvest" | about a day once lanternjaws are numerous |
| 3 | C, "swarm year" | hours |
| 4 | D, "gnawed larder" | hours plus the dry season |
| 5 | E, "bad water" | hours |
| 6 | F, "dry pump" | one dry season |
| 7 | G, "rotten walls" | probably over 24 h |
| 8 | H, "silent groves" | game years |

## 5. Recommendation

**Showcase 1: chain A.** No new species. Build order:
1. Veilhound fixes, with r ≥ 1 and no colony.
2. Hunger-driven boldness in the pack's prey choice.
3. The disposition meter.
4. A colony A/B, hunting quota high vs low, 24 h.
5. Pens when livestock arrives.

**Showcase 2: chain B.** Build order:
1. L1, lanternjaw numbers by bellwing-heard hatching. Budget it first: about 16–24 per wide world, and check that the
   snail and capgnawer survive it.
2. BW-OUTBREAK.
3. A link from larvae to the colony's food (Wrysk's call).
4. L4, orbs and lights.
5. Sickness, through L2 + N7 (carcasses and flies) or butchering.

If L1 can't hold bellwings without losing the snail or capgnawer, chain C carries the bellwing story instead.

**For robustness beyond the showcases:** N1 (the blight), N4 (the raider), then N8 (the mid-band browser).

**Unchecked:**
- no colonist was in the run, so every colonist link is from code;
- whether colonists count as "prey heard" for lanternjaw eggs;
- the size of a hunger-driven boldness effect;
- the fixes in flight: the capgnawer fix, the 10-27 glowcap and littershredder changes, and the Veilhound, juvenile and
  calf fixes;
- plants still in succession at 24 h;
- the dry season was off, and nothing was run at 512²;
- siphonreed reach, checked by mouth band only;
- loftstrider calves still juvenile at m1440;
- the analogues show plausibility only. Each chain needs a budget and a predicted number before any run.

## References (cited from memory; spot-check before any pitch slide)

Bignell & Eggleton 2000, Termites in ecosystems (Kluwer) · Boyles et al. 2011 Science 332:41 · Crooks & Soulé 1999
Nature 400:563 · du Toit 1990 Afr J Ecol 28:55 · Elkinton & Liebhold 1990 Annu Rev Entomol 35:571 · Gilpin & Soulé 1986
in Conservation Biology (Sinauer) · Graczyk et al. 2001 Microbes Infect 3:231 · Hajek 1999 Microbiol Mol Biol Rev
63:814 · Herrero 1985 Bear Attacks · Holling 1959 Can Entomol 91:293 · Hood & Bayley 2008 Biol Conserv 141:556 · Janzen
1971 Annu Rev Ecol Syst 2:465 · Jones, Lawton & Shachak 1994 Oikos 69:373 · Jones et al. 1998 Science 279:1023 · Klein
et al. 2007 Proc R Soc B 274:303 · Kremen, Williams & Thorp 2002 PNAS 99:16812 · Kruuk 1972 The Spotted Hyena (Chicago) ·
Kurz et al. 2008 Nature 452:987 · Lamarque et al. 2009 FAO Forestry Paper 157 · Linnell et al. 2002 The fear of wolves
(NINA Oppdragsmelding 731) · MacArthur & Wilson 1967 Island Biogeography · Markandya et al. 2008 Ecol Econ 67:194 ·
Naiman, Johnston & Kelley 1988 BioScience 38:753 · Nuñez, Horton & Simberloff 2009 Ecology 90:2352 · Ogada, Keesing &
Virani 2012 Ann NY Acad Sci 1249:57 · Ostfeld & Holt 2004 Front Ecol Environ 2:13 · Owens & Lewis 2018 Ecol Evol
8:11337 · Packer et al. 2005 Nature 436:927 · Prugh et al. 2009 BioScience 59:779 · Rose, Dewhurst & Page 2000 African
Armyworm Handbook (NRI) · Rust & Su 2012 Annu Rev Entomol 57:355 · Rydell 1992 Funct Ecol 6:744 · Shields, Ballard &
Johnson 2016 Phys Rep 663:1 · Smith & Read 2008 Mycorrhizal Symbiosis · Snow 1855 On the Mode of Communication of
Cholera · Sokolow et al. 2015 PNAS 112:9650 · Stenseth et al. 2003 Front Ecol Environ 1:367 · Van Dover 2000 Ecology of
Deep-Sea Hydrothermal Vents · Wolfe et al. 2005 Emerg Infect Dis 11:1822 · Yates et al. 2002 BioScience 52:989
