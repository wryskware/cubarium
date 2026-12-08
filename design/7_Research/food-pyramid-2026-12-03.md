---
design_status: exploration
---
# What a world can carry at each level (2026-12-03)

This note works out how many animals of each lineage the plants of a world can feed, and how many hunters those animals can feed, for three world sizes. It sets today's founding roster against those numbers. It answers Wrysk's request of 2026-12-03 in `design/ecology-balance.md`, "Principles of balance" ("Balance from the food pyramid down"). It is measurement and arithmetic, not a decision.

## Table 1. The pyramid at three world sizes (production factor 18, plants one to two hours old)

| | Terrarium, 32 m x 6 m | Wide, 80 m x 12 m | Square, 64 m x 64 m (`w512`) |
|---|---:|---:|---:|
| Dry ground, m² | 218 (measured) | 1,037 (measured) | about 4,430 (estimated) |
| Fixed by plants, kg/h | 502 | 2,392 | 10,205 |
| Leaf built in the frondgrazer's band / the loftstrider's band, kg a year | 424 / 169 | 2,022 / 806 | 8,625 / 3,437 |
| Fruit / nectar / leaf fall, kg a year | 115 / 259 / 282 | 548 / 1,234 / 1,346 | 2,338 / 5,265 / 5,742 |
| Glowcap caps / glassfilm, kg a year | 212 / 270 | 1,010 / 1,284 | 4,311 / 5,480 |
| Frondgrazers fed by 10 / 20 / 30 % of their leaf; founded | 1.5 / 3.1 / 4.6; **8** | 7.3 / 14.7 / 22.0; **24** | 31 / 63 / 94; **102** |
| Loftstriders fed by 10 / 20 / 30 % of their leaf; founded | 0.1 / 0.2 / 0.3; **2** | 0.5 / 1.1 / 1.6; **2** | 2.3 / 4.7 / 7.0; **2** |
| Veilhounds fed by 10 / 25 / 50 % of the frondgrazers' yield, herd at its 20 % size; founded | 0.13 / 0.33 / 0.65; **4** | 0.62 / 1.55 / 3.1; **4** | 2.6 / 6.6 / 13.2; **8** |
| Littershredders / capgnawers / ripple-snails at 20 %; founded | 67 / 32 / 138; 8 / 6 / 8 | 319 / 153 / 659; 24 / 18 / 24 | 1,362 / 651 / 2,811; 102 / 77 / 102 |
| Bellwings / seedporters at 20 %; founded | 2,424 / 11; 6 / 4 | 11,549 / 51; 108 / 12 | 49,276 / 219; 461 / 51 |

A year is the biological year of 40 world days, 8 real hours. "Fed by 20 %" means the lineage alone takes a fifth of its food's yearly production. A hunter's figure is how many it supports when hunters take that share of the prey's yearly yield: the young the prey make in a year, each grown to a carcass.

## Table 2. One adult a year (wide world, spend measured in three seeds)

| Lineage | Body, kg | Carcass, kg | Spend, kg | Must swallow, kg | Young a year, at most | Pregnancy, h | First breeding, h | Life, h |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Frondgrazer | 5.5 | 6.19 | 10.5 | 27.6 | 1.92 | 2.4 | 3.4 | 24 |
| Loftstrider | 36 | 41.4 | 43.3 | 110.5 (147.4 stripped) | 1.0 | 3.6 | 6.7 | 48 |
| Veilhound | 7.5 | 8.81 | 22.7 | 28.3 carrion | 1.0 (one litter of 4 a pack) | 1.4 | 3.5 | 24 |
| Seedporter | 0.45 | 0.51 | 1.22 | 2.13 fruit | 3.85 | 2.8 | 3.5 | 24 |
| Lanternjaw | 0.42 | 0.49 | 0.26 | 0.79 carrion | 16.4 | eggs | 2.1 | 16 |
| Littershredder | 0.12 | 0.14 | 0.10 | 0.84 | 31.6 | eggs | 1.5 | 12 |
| Capgnawer | 0.20 | 0.24 | 0.12 | 1.32 | 31.6 | eggs | 1.5 | 12 |
| Ripple-snail | 0.047 | 0.054 | 0.071 | 0.39 | 31.6 | eggs | 1.1 | 12 |
| Bellwing | 0.003 | 0.0034 | 0.017 | 0.021 nectar | 90.9 | larva | 0.5 | 4 |

"Must swallow" is the spend plus the cost of the young it makes, divided by the share of its food it keeps (0.45 for leaf, 0.82 carrion for the Veilhound). The Veilhound's measured spend is 9.9 kg of upkeep and 12.8 kg of movement. The config's own figure, at the lint's assumed movement, is 11.7 kg. That figure includes 1.9 kg of movement; the hounds move about seven times as much.

## Table 3. Where today's roster exceeds its level (founding over capacity at the middle share)

| World | Veilhounds on frondgrazers (25 %) | Loftstriders (20 %) | Frondgrazers (20 %) |
|---|---:|---:|---:|
| Terrarium | x12.3 (a pack of 4 needs a herd of 38; the leaf feeds 3.1) | x8.7 | x2.6 |
| Wide | x2.6 (needs 38; the leaf feeds 14.7) | x1.8 | x1.6 |
| Square 512 | x1.2 (two packs need 76; the leaf feeds 63) | within (4.7 fed, 2 founded) | x1.6 |

Nothing else is over. Every smaller lineage is founded at a quarter or less of what a fifth of its food could feed.

## How the figures were made

The tool `crates/cubarium-webmodel/examples/pyramid.rs` prints every figure above with the parameters behind it. It resolves a preset as the simulation does and runs no simulation. The command for the wide world is:

`cargo run -p cubarium-webmodel --example pyramid -- config=config/desktop/terrarium-wide.toml census=$L/s3/census.csv from=60 to=120 vitals=$L/s3/vitals/vitals.csv vitals=$L/s4/vitals/vitals.csv vitals=$L/s5/vitals/vitals.csv vitals_from=60`, with `L=/home/wrysk/wryskware/cubarium/runs/eco-dials-2026-12-03/lab/continuation/p18`.

The terrarium adds `land=217.7`, the dry support area its own plant census measured (13,933 faces). The square world has no run. Its ground is its footprint times the wide world's ratio of support faces to floor (1.08), and its production is the wide world's scaled by ground. Its lake is assumed to scale the same way.

- **Plants.** The code cannot give a grown world's production without a run. The figures are measured in the wide whole-world run at factor 18, seed 3, over minutes 60 to 120, which includes the first dry season from minute 84. Seeds 4 and 5 built 3 to 9 % more leaf. Leaf is the census's `leaf_produced`. It is split by mouth band with the terrarium's measured four-hour split (64 % low, 26 % tall; `grazer-budget-2026-12-03.md`), because the census has no band split. Fruit is the stands' fruit made plus the vines' fruit set. Leaf fall is leaf built less leaf eaten less the growth of standing foliage. Nectar has no ledger: it is the flowering stands counted by the census times the config's nectar rate in daylight, plus every vine face at its long-run rate. Caps are the standing caps turned over at the glowcap's leaf life. Film is the lake area at the film's best logistic yield.
- **The world is young.** In the plant-only runs at factor 6, leaf built rose 2.5 to 3 times from the first hour to the fifth (17 to 51 kg/h on the terrarium, 101 to 258 kg/h on the wide world) and was still rising. If a grown world at factor 18 builds 2.5 times the leaf of these two-hour figures, every leaf capacity is 2.5 times larger. The design ceiling in the flora code is 27 kg a year per m² of springturf: 28,000 kg a year on the wide ground, 14 times the measured low-band leaf.
- **Animals.** Spend is upkeep plus movement, measured from the vitals of three seeds after minute 60 per body at full size. Young are the most the reproduction settings allow (`young_per_adult_year`): litters a year times young a litter, or the year over the breeding cycle. A pack has one breeder, so its litter of up to four counts as one young per adult. A carcass is the body plus half its reserve cap (assumption, `carcass_reserve=0.5`). Hunters are assumed to eat the whole carcass (`edible=1`): the simulation turns the whole corpse into carrion and has no edible-share parameter.

## Where the roster breaks, level by level

**Plants to plant-eaters.** The low band feeds 14.7 frondgrazers on the wide world if they take a fifth of it. Twenty-four are founded, x1.6. The founding count is set by density (8 per 346 m² of ground), so the square world is also x1.6. The terrarium founds 8 on 218 m² and is x2.6. The two-hour runs did not starve the herds, because they ate standing leaf built up before they came and took about a third of the growth. The loftstrider pair needs 295 kg a year stripped. The wide world's tall band builds 806 kg, so the pair takes 37 %. Bellwing larvae also ate 19 kg/h of leaf in the vaulttree crowns, a fifth of the tall band's 101 kg/h, so the two together take more than half. On the terrarium the pair would take 1.7 times the tall band's growth.

**Plant-eaters to hunters.** One Veilhound needs 28.3 kg of carrion a year. One adult frondgrazer at the most makes 1.92 young a year, grown to 6.19 kg: 11.9 kg. So each hound needs the whole yield of 2.4 frondgrazers, or of 9.5 at a quarter take. A pack of four at a quarter take needs a herd of 38. The wide world's leaf feeds 15.

Recruitment also comes late. A founding frondgrazer gives birth no earlier than 2.6 hours (a 9.6-minute surplus hold, then 2.4 hours of pregnancy). A calf needs 3.4 hours at a full gut to reach breeding size and 6 hours to reach adult size. In the two-hour runs no frondgrazer was born. The pack had to live on the standing herd, about 149 kg or 10.5 hours of its need, and on bellwings. A bellwing carcass is 3.4 g, so a pack of four living on bellwings alone would need 4,095 an hour. The whole wide world holds 300 to 950. The frondgrazer is also lighter than its hunter (5.5 kg against 7.5 kg).

## The Veilhound: the numbers behind three ways out (no choice made)

**(a) A larger prey base, a smaller pack.** Herd that sustains a pack of 2: 47 / 19 / 9 frondgrazers at a 10 / 25 / 50 % take. A pack of 4: 95 / 38 / 19. At today's young-world leaf a herd of 38 needs about 2,680 m² of ground (70 m² per frondgrazer at the 20 % share), and a herd of 19 needs about 1,340 m². The wide world has 1,037 m². At 2.5 times the leaf (a grown world) the wide world feeds about 37 frondgrazers, close to the herd a pack of 4 needs at a quarter take.

**(b) A cheap hunter that eats one large meal and rests.** The spend a year per hound that the herd allows a pack of 4:

| Herd | 10 % take | 25 % take | 50 % take |
|---|---:|---:|---:|
| Wide, at its 20 % size (15) | 3.1 kg (0.14 of today's 22.7) | 8.5 kg (0.37) | 17.4 kg (0.77) |
| Wide, at founding (24) | 5.4 kg (0.24) | 14.2 kg (0.62) | 28.8 kg (1.27) |
| Square 512, at its 20 % size (63) | 14.8 kg (0.65) | 37.7 kg (1.66) | 75.8 kg (3.34) |

A hound's upkeep alone is 9.9 kg a year. At a quarter take on the wide world, a pack of 4 lives only if its whole spend, upkeep included, falls to 8.5 kg: no movement and upkeep cut to 0.86 of today's. At half the herd's yield, movement can be at most 7.5 kg a year, 0.59 of what the hounds move now.

**(c) A visiting pack.** A pack of 4 eats 14.1 kg an hour while it stays: 2.3 frondgrazers. At the most recruitment the herd can manage, it regrows one hour's take in 0.95 hours (herd of 10), 0.47 (20), 0.24 (40) or 0.12 (80). A one-day visit of 12 minutes needs 0.19 / 0.09 / 0.05 / 0.02 hours. These are floors. A herd makes nothing for its first 2.6 hours. A calf takes 6 hours to grow. Breeding adults that were eaten stop making young until replacements breed, about 6 hours later. A herd of 20 that loses 2.3 adults in a visit makes 11 % fewer young for about 6 hours.

## The other hunters

- **Lanternjaw.** It needs 0.79 kg of carrion a year. The prey yield of its prey table at founding counts on the wide world is 622 kg a year, enough for 197 at a quarter take. The founding hatches about 24 (measured); the tool's 54 counts nine clutches of six eggs, an upper bound. It is within its level by a factor of eight or more. Its size window stops it taking grown frondgrazers or seedporters. Littershredders, capgnawers, ripple-snails and young of the larger lineages carry it.
- **Seedporter as a hunter of littershredders.** If it lived on prey alone it would need 1.85 kg of carrion a year. Littershredders at founding (24 on the wide world) yield 105 kg a year, enough for 14 seedporters at a quarter take. Twelve are founded, and they live mainly on fruit: 548 kg a year feeds 51 at a fifth. Within.
- **Bellwings.** Nectar would feed about a hundred times the founded number. The runs held them at 300 to 950 on the wide world, so something other than nectar limits them (larval hosts or colony kills, not checked here).

## Inputs that would let one table set the whole roster (a proposal, not built)

1. **Ground area**, the dry support area the founding already measures.
2. **Production per m² by food** at a stated world age: the production factor `p_world` together with a measured table like Table 1's per m², ideally from a grown world.
3. **The share each level may take**: one share for plant-eaters of their food, one for hunters of their prey's yield.
4. **A minimum viable group per lineage**: a pack of 2 or 4, a loftstrider pair or family, a herd of some size.
5. Each lineage's spend, young a year and carcass, which the six clock inputs already derive.

A derived roster would found each plant-eater at share x production / need. It would found each hunter at share x prey yield / need. It would leave out any lineage whose figure falls below its minimum group, so "one group per world" would become "one group per so many m²". For example, at today's two-hour leaf and the shares used here, a pack of 2 would need about 1,340 m² of ground, a pack of 4 about 2,680 m², and a loftstrider pair about 1,900 m².

## What was assumed or could not be computed

- No run of a grown world at factor 18 exists. All production is measured at age one to two hours, and grown-world capacity may be 2.5 to 3 times larger.
- The leaf band split comes from a factor-6 terrarium at four hours. In the wide world's first hour at factor 6, the tall band was only 8 % of the leaf, not 26 %.
- Nectar, caps and film are code rates times census stocks or areas, not measured flows. The square world's ground, lake and production are scaled from the wide world.
- There is no edible-share parameter. The whole corpse becomes carrion, which decays with a time constant of 1.5 hours.
- Young a year are ceilings. Realised recruitment, juvenile deaths and deaths of old age (one third of adults a year at a 24-hour life) are not subtracted.
