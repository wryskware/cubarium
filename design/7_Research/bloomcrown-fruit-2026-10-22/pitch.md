# BLOOMCROWN-FRUIT: a big fruit for the bloomcrown (role, budget, takes)

2026-10-22. Research and pitch only (evidence, no design_status). Nothing here changes a default; every suggestion is
marked as the author's, for Wrysk to decide. The look is his: the takes below are words, not designs.

## In one minute

- **The role.** The bloomcrown becomes the open ground's big fruit. Today it pays nectar for nothing and sets no
  fruit. With fruit, bellwing visits decide its crop, and seedporters and colonists eat it and carry its seeds. It
  would be the first fruit that can really feed the colony.
- **The budget.** About 400–600 fruiting adults on the wide world, one fruit of ~4 org per plant per 10-h year, gives
  **~160–240 org/h of fruit**. That is 15–25× the world's whole fruit set today (9.4–10.5/h), enough to feed 10–15
  colonists on fruit alone. It costs each plant 16–27 % of its gross income and the world 0.4–0.8 % of fixation.
- **No new machinery for the core.** The flower → set → fruit → fall cycle and all 11 of its knobs already exist on
  the bloomcrown, at zero (`design/parameters.md:534–546`). The new work is the picture and a few small sim pieces.
- **The main risk** is to the bellwings. A flowering stage means nectar only while the flowers are open, and today
  ~90 % of bellwing stops are at bloomcrowns.

## 1. The bloomcrown today

- **What it is.** The sun forb-shrub of ridges and terraces (`flora/src/lib.rs:2147–2242`). Its life runs seed bank
  (8 h) → ground rosette (≤ 0.125 m) → juvenile, whose stem lifts the crown → adult. The adult crown is 0.375–1.0 m
  tall and 0.125–0.31 m in radius, a ring of vanes over a basal rosette.
- **Stocks.** Wood up to 0.6 org, foliage up to 1.2, reserve up to 0.3.
- **Nectar.** Made in daylight all the time (no flowering stage), 1e-4/s up to a cap of 0.02. POLLINATION, which is
  running, cuts the cap to 0.005.
- **Seed.** Dropped within 0.5 m (`hop` 2), funded at 0.0004/s.
- **Who visits it.** Frondgrazers and loftstriders crop the rosette within their mouth bands. Bellwings make ~90 % of
  their stops at it (ECO-WASTE). Nothing pollinates it, because it has nothing to pollinate.

| soak m1440 (`runs/lab/1019-190345-colony-soak-b1df/continuation/colony/s{1..4}`) | s1 | s2 | s3 | s4 |
|---|---|---|---|---|
| stands / adults (`donors_bloomcrown`) | 2,650 / 849 | 3,633 / 745 | 1,737 / 587 | 3,489 / 689 |
| holding nectar / standing nectar (org) | 1,190 / 23.1 | 1,058 / 19.5 | 756 / 13.4 | 1,003 / 19.5 |
| bellwings / seedporters alive | 92 / 36 | 225 / 0 | 195 / 0 | 24 / 7 |

## 2. The role a big fruit would play

- **Who eats it.**
  - Seedporters and colonists eat it with no diet change: their diets already list fruit (`fauna/src/body.rs:3063`,
    `:3324`).
  - A 4-org fruit passes the colony's gather gate (0.125 org a site) many times over. No stand passes that gate
    today: a lanternberry tops out at 0.02.
  - Grazers: the frondgrazer eats foliage only and reaches only the rosette. A fruit carried in the crown stays theirs
    to ignore.
  - Giving grazers fruit would be a mistake: 30–80 grazers at ~65/h each would empty the whole crop and leave the
    colony nothing.
- **What it costs the plant.** See §3. A fruiting plant visibly pays for it, with a leaner crown while the fruit
  swells.
- **How it sets.** It needs bellwing visits: a full crop after 3 visits, a floor of 0.2 with none
  (`pollination_visits` and `pollination_floor`). Bellwings then matter to the colony's food, which is a visible
  link in the web.
- **How the seeds travel.**
  - Eaten fruit: the seeds ride in the gut (`fruit_seeds_in_gut` true), so seedporters spread bloomcrowns well beyond
    today's 0.5 m.
  - Fallen fruit sowing its seeds where it lands is new code (today fallen fruit is only litter, `step.rs:3782`).
  - Colonists bringing fruit home could seed patches near the store, a natural first garden before farming. This is
    new and optional.
- **Is fruit a real colony food?** Yes, at this size (§3).

## 3. The life stage and the budget

**The stage.** It sits inside the adult, as the crop cycle that already runs for the lanternberry:

| stage | knob | starting value |
|---|---|---|
| rest | `fruit_rest_s` | ~2 h mean |
| flower | `flower_s` | 1.5 h |
| set | `pollination_floor`, `pollination_visits` | 0.2, 3 |
| swell | `fruit_per_s` | 2.8e-4/s by day, 0.3 of that at night: ~4 daylight hours to a full 4-org fruit |
| ripe and hanging | `fruit_drop_s` | ~7.5 h after set (~2 h ripe) |
| eaten or fallen | — | — |

- That is about **one fruit per plant per 10-h year**. Other starting values: `fruit_cost` 2.0,
  `fruit_mineral_fraction` 0.01.
- **The size**, roughly. Using the leaf mass map (0.038 kg dry per org), 4 org is ~150 g dry, about 1 kg fresh. That
  is pineapple-like on a 1-m plant.

**The budget.** A hand mean-field budget in the whole-web model's form. The model's flora half offers only lanternberry
fruit (`design/webmodel/flora.md:343`), so extending it is part of the build. The inputs are the soak at m1440 and the
config.

| quantity | prediction |
|---|---|
| fruiting adults (about 70 % of 590–850 have the reserve) | 400–600 |
| fruit made | **160–240 org/h** (today's world fruit: 9.4–10.5/h) |
| reserve spent, at `fruit_cost` 2 | 320–480/h: 0.4–0.8 % of fixation (61–79k/h) |
| per plant | 0.8/h against an estimated 3–5/h gross (from config, not measured): 16–27 % |
| visits needed (40–60 flowerings/h × 3) | 120–180/h: 2–6 % of bellwing stays (3k–8k/h) |
| seedporters' take (0.1/h each, at most 36 alive) | ≤ 2–4/h |
| colonists (16/h raw each) | 6 colonists take ~1/3 of their diet = ~32/h; fruit alone would carry 10–15 |
| falls to litter | the rest, ~120–200/h: +0.5–1 % of leaf litter (20–28k/h) |

**Who gains and who loses.**

- **Gain:** colonists, from a real second food; seedporters, from a large, reliable food; the bloomcrown's spread,
  through gut-carried seed; the litter web, slightly.
- **Lose:** the bloomcrown's own growth and seed. Funding 16–27 % of its gross could thin the meadows. The
  compensating knob is to move part of `propagule_rate` (0.0004/s) into the fruit, so the fruit becomes the seed
  vehicle.
- **Lose: the bellwings, possibly.** At any moment only 60–90 crowns would be in flower and holding nectar, against
  760–1,190 today. Their need is small (~3–4 org/h, ECO-WASTE), but finding those flowers may not be. The fallbacks:
  - a nectar trickle between flowerings (a new knob);
  - a longer `flower_s`.

  POLLINATION's vine clusters and lanternberries give them other flowers.
- **Grazers:** unchanged.

## 4. Alien takes (words only; his pineapple and corn are references for scale and kind)

1. **The swelling heart.** The pod at the centre of the vane ring becomes the fruit: a dense, plated mass fused from
   the flower's segments (pineapple kin), rising out of the crown.
   - The vanes fold back into a collar under it as it grows, because the fruit is paid out of the leaves.
   - When ripe, the plates part along their seams. A ripe fruit goes dark in near-IR, so bellwings and the lure
     channel ignore it, while seedporters and colonists see it plainly.
   - *He'd see:* meadows of crowns, some cupping a heavy heart over a thinned collar, the seams opening over the
     hours.
2. **The bead spindle.** A second upright spike grows from a node below the crown, wrapped in sheath-leaves, with rows
   of packed seed-beads inside (corn kin).
   - When ripe, the sheath unwinds in a spiral from the top.
   - Seedporters pick beads one by one. Colonists snap off the whole spindle.
   - *He'd see:* side spikes on the fruiting plants, their sheaths peeling over a day.
3. **The bowing gourd.** As it swells, the fruit's weight bends the stem until the fruit rests in the basal rosette.
   - A hard rind keeps grazers off.
   - When ripe, the rind splits into a star and gives off scent, so it is found by smell through the scent field
     that already exists.
   - *He'd see:* crowns bowing through the season, rind stars opening at the plants' feet.
4. **The drifting bladder** (the asteroid setting). The fruit is a thin, inflated bladder rising above the crown on a
   lengthening stalk.
   - When ripe, it tugs loose, drifts a few metres, lands and splits, and sows where it lands.
   - It is eaten mostly on the ground.
   - *He'd see:* bladders swaying over the meadow, an occasional one adrift.
   - The biggest build: a moving fruit and a landing kernel.

## 5. What building it needs

- **Sim** (Opus medium, about half a day):
  - set the 11 existing knobs on `flora.bloomcrown`;
  - census columns per fruit species, since today `fruit_set_*` lumps the species;
  - fallen fruit sowing its seeds (small, new);
  - bloomcrown fruit in the whole-web model;
  - the nectar trickle only if the check shows bellwings losing.

  Then a test-author pass, and a labd census A/B from a 24-h checkpoint (8 seeds, 2–3 h), read against §3's numbers.
  It goes after POLLINATION merges, since both edit the bloomcrown's config.
- **Renderer** (Opus high, renderer-worker, 1–2 days): a fruit part on the bloomcrown model.
  - Its stages (flower, set, swelling, ripe, spent) are driven by the crop phase and fruit ÷ cap, with every change
    faded on the frame clock.
  - Today's lanternberry fruit is scattered hashed cells (`voxel/model.rs:761`). This needs one growing object
    instead.
  - For the free colony camera: a `.glb` with stage meshes.
- **Art** (after his pick only): a subject card, then sprite-forge candidates for the chosen take at 4–5 stages, then
  the model bake.

**Author's suggestion:** take 1, the swelling heart, at pineapple scale, one per plant per year, eaten by seedporters
and colonists only, with seeds in the gut. It grows out of an anatomy the art direction already has: the crown's pod
with a "ripe" state (`design/art-direction/species-dossiers-2026-09-21.md:731–748`). The sim's core is config only,
and it is the cheapest renderer piece. Alongside it, the census A/B should watch the bellwings first.
