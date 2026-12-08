---
design_status: exploration
date: 2026-12-03
---
# The rimling, the new bird and the bellwing (a design note, 2026-12-03)

This note puts Wrysk's decisions of 2026-12-03 on the pest review into one description of three animals and the loop between them and the colony. The decisions are quoted and dated in `design/archive/direction-2026-12-08.md` ("Bellwings are few, like hummingbirds", "Bellwing and pest proposals: first reactions", "Territory and social groups for many species" and, above all, "Pest review, first answers"). Where a later bullet changes an earlier one, the later one stands: the bellwing stays the pollinator, and the rimling hunter is a new, unnamed bird with its own art. The note draws on two proposals (`/build/scratch/SPECIES/proposal-astra.md` for the rimling, `proposal-fable.md` for the count-per-host simulation) only where the decisions adopt them. It is exploration, not canon, and it decides nothing new. Every number marked "assumed" is a starting value to be measured, and the owner sets the final counts top-down with the rest of the roster.

Units: 1 unit of organic mass is 1 kg dry, and live weight is roughly dry / 0.3. A world day is 12 real minutes and a biological year is 40 world days (8 real hours). Plant production is the wide world's at production factor 18, measured one to two hours into a run (the pyramid tool, re-run for this note; it reproduced `design/7_Research/food-pyramid-2026-12-03.md` on the eco-balance branch exactly).

## Table 1. The three animals

| | Rimling (name kept for now) | The new bird (unnamed) | Bellwing |
|---|---|---|---|
| Settled | Three stages; any leaf; counts per host with fliers as pods; artwork wanted, stylized dots except at closest range. | A new species with its own art; bonded, territorial pairs that defend against their own kind; rimlings plus fruit; young fed rimlings only. | Stays the pollinator, with a hummingbird life; no crown larvae; numbers follow the count of flower patches; few, never thousands. |
| Live / dry mass | About 1 g live, possibly up to 2 g "depending on look and feel"; 0.3 g dry (0.6 g at 2 g). | About 80 g live ("blue jay ... around 80g"); 24 g dry. | Not settled. Today's body is 3 g dry (about 10 g live); this note budgets at that size. |
| Food | Any leaf, low or tall. | Rimlings, with fruit as a fallback. Other animal food where numbers allow: unhosted lanternjaw larvae and small littershredders (fully grown ones are too big). | Nectar from flowering plants. It does not eat rimlings. |
| Life history | Eggs in damp soil hatch after rain; young attached under a leaf about 3 world days (assumed); flying adults live about 2 world days on average under predation, up to 6 in shelter (assumed). One generation takes about 6 to 8 world days (72 to 96 real minutes), so 5 or 6 generations a year. | One brood of 2 a year per pair (assumed); incubation 5 world days and 10 more of feeding (assumed); first breeding at 1 year (assumed); median life 3 years, 24 real hours (assumed). | A female holds a flower patch, builds one small nest and raises one or two young at a time (settled). Two young a year per female, first breeding at half a year, median life 1.5 years (all assumed). |
| What limits its numbers | Its eaters, in a healthy world; leaf, in a swarm; rain, for when eggs hatch. | Rimling supply for the young, then territory. Fruit keeps adults alive through rimling lows but cannot raise young. | The count of flower patches a female can hold, then nest sites. Nectar does not limit it (see the budget). |
| Who eats it | The new bird (fliers); seedporters (attached young); the tree-guard colony (young on its own tree); lanternjaws (fliers at night, at the lure); littershredders (the dead). Not bellwings. | Not decided. Pesticide poison, through sprayed rimlings, kills it. | Lanternjaws at flowers (settled: they "keep catching bellwings at flowers"). Today's code also lets Veilhounds and seedporters take reachable ones. |
| How it is simulated | Eggs and attached young as counts on a host plant or soil patch; fliers as pods with a headcount. | Individual bodies. | Individual bodies. |

Player-facing dossiers show live weights: 1 g, 80 g, and the bellwing's once its size is chosen.

## Table 2. What the world carries (rimlings at three leaf shares)

"Leaf share" is the part of all leaf built in a year that the rimlings, held down by their eaters, actually eat. The pyramid counts a level at a 20 % share; today's bellwing larvae took about 5.4 % of all leaf (153 kg a year of crown leaf on the wide world).

| | 1 % of leaf | 2 % of leaf | 4 % of leaf |
|---|---:|---:|---:|
| Wide world (80 m x 12 m, 1,037 m² of ground): new birds | **13** (6 pairs) | **26** (13 pairs) | **51** (26 pairs) |
| Wide world: ground per pair | 161 m² | 81 m² | 40 m² |
| Wide world: flying rimlings standing / attached young standing | 940 / 2,100 | 1,900 / 4,200 | 3,800 / 8,500 |
| Wide world: frondgrazers fed at the 20 % share, if the rimlings' leaf comes out of it (14.7 today) | 14.0 | 13.2 | 11.8 |
| Wide world: loftstrider food lost, in loftstriders | 0.06 | 0.11 | 0.22 |
| 512 x 512 voxel world (64 m x 64 m, about 4,430 m²): new birds | **55** (27 pairs) | **110** (55 pairs) | **220** (110 pairs) |
| 512 world: frondgrazers fed at 20 % (63 today) | 60 | 57 | 50 |
| 512 world: flying rimlings standing | 4,000 | 8,000 | 16,000 |

"More than 16" on the wide world needs the rimlings to eat at least about 1.3 % of all leaf. At 2 % they cost the frondgrazers about one and a half animals' food and give 26 birds. Bellwings, by flower patch (section 7 of the budget): about **26 nesting females** on the wide world and about 110 on the 512 world, at one patch per 50 flowering plants or bloom clusters.

## Table 3. The assumed rates (each to be measured)

| Rate | Value | Where it comes from |
|---|---|---|
| Leaf kept by a rimling (yield) | 0.45 | The other leaf-eaters' yield. The larva field today uses 0.15; at 0.15 every bird count above falls to about 40 %. |
| Leaf eaten per flying adult produced | 1.5 g dry (5 times its body) | 0.78 g for one surviving young (0.3 g of tissue plus about 0.05 g of upkeep over 3 days, over 0.45), 0.39 g for one young that dies half-grown, 0.24 g for 2 days of adult feeding at 0.12 g a day, rounded up for eggs. |
| Young that die before flight | Half of those hatched; half of these eaten by seedporters and tree-guards | Assumed. |
| Share of flying adults the new birds take | 40 % | Assumed. Lanternjaws take 15 % (assumed); the rest die of other causes and feed littershredders. |
| New bird's spend (upkeep plus movement) | 5.6 times its dry body a year: 0.134 kg | The seedporter's measured 2.7 bodies a year, scaled to a 24 g body by mass to the -0.25 power. |
| Cost of one fledged young | 0.040 kg dry (24 g of tissue, 16 g of chick upkeep) | Assumed; one young per adult a year. |
| Share of an adult's own spend paid by rimlings | 75 % (fruit pays 25 %); chicks 100 % rimlings | The chick rule is settled; the adult split is assumed. |
| Kept fraction of rimlings / fruit | 0.80 / 0.65 | Carrion-eaters' 0.75 to 0.82; the seedporter's fruit yield. |
| Most rimlings a bird can take in a day | 2 times its average (range 1.33 to 2) | Assumed; the two proposals used 1.33 and 2.2. |
| Rimling growth with no birds | x1.5 a generation of about 6 world days | Assumed; this sets the pace of a swarm. |
| Bellwing nectar need | 0.028 kg a year per female | Today's measured spend 0.017 kg plus two young at 0.004 kg, over the nectar yield 0.90. |
| Bellwing flower patch | 50 flowering plants or open bloom clusters | Assumed; a design knob, not a budget result. |

## The loop

**A healthy world.** Rimling eggs wait in damp soil and hatch after rain. The young sit under leaves of any wild plant, where seedporters and tree-guards pick some off. Adults fly short hops between hosts. Each pair of new birds holds a stretch of ground, chases off others of its kind, and takes the fliers that cross it, about 15 a bird each world day, 27 while it has chicks. When rimlings are scarce the adults live on fruit and their brood fails. Lanternjaws take fliers at their lures at night. The rimlings eat a small share of the leaf and the birds hold them there.

**A swarm.** Feeders that have eaten a plant down lift off together (settled). In mixed wild growth the lifted group scatters and is hunted. On a dense bed of one crop it lands together on the next row and repeats. A swarm needs both enough surviving rimlings (fewer birds, or a rain-timed hatch) and dense planting. Nothing watches the colony: the same rule runs on wild growth and on crops, and only the planting differs.

**Pesticide.** Sprayed rimlings are weakened and poisonous, not all killed (settled). Weakened rimlings are the easiest to catch, so the birds hunting over a sprayed bed eat them first, and the birds die off as the poison builds up in them. The field looks clean for a while. With its pair gone, nothing holds the survivors and the next rain's hatch over that bed, and the dense rows let them swarm.

**Recovery.** A swarm ends when the bed is eaten out and the lifted groups reach mixed growth, where they scatter and are hunted, or when a dry spell stops the hatch. Eggs left in the soil can start the next generation at the next rain. The birds return slowly: a pair raises at most two young a year, a young bird breeds at one year, and an empty territory is refilled from a neighbour's young. Rimlings double in about 10 world days; a lost pair takes a year or more to replace. That difference is what makes spraying costly.

**Warning signs a player can read in the world** (none on a panel; what each looks like is an art call for the owner):

| Sign | What it means |
|---|---|
| Eaten leaves with young still attached underneath, more each day along a crop row | The rimlings are building up on the bed. |
| Several plants' feeders lifting at once, and landing together on the next row | A swarm has started. |
| No bird hunting over the fields at its usual times; no boundary fights where a pair used to defend | The pair over the fields is gone. |
| Dead birds near a sprayed bed | The poison is working through the birds. |
| Every bird in reach working one field | That field is at the edge of what they can hold. |

## The budget, worked

**1. Plants.** The wide world builds 2,022 kg of leaf a year in the frondgrazer's band and 806 kg in the loftstrider's band, 2,828 kg in all, plus 548 kg of fruit and 1,234 kg of nectar. The 512 world is scaled by ground: 8,625 + 3,437 = 12,062 kg of leaf, 2,338 kg of fruit, 5,265 kg of nectar. These are a young world's figures; a grown world may build 2.5 times the leaf, and every count below would then be 2.5 times larger at the same shares.

**2. What the rimlings eat and make.** At a 2 % share the rimlings eat 0.02 x 2,828 = 56.6 kg of leaf a year on the wide world, 71.5 % of it low leaf as the bands are built. At 1.5 g of leaf per flying adult that makes 56.6 / 0.0015 = 37,700 fliers a year, 943 a world day. At about 2 days of flying life, 1,900 are in the air or on leaves at any time. They hatched from twice as many young (half die before flight), and with about 2.25 days in the attached stage on average, 37,700 x 2 / 40 x 2.25 = 4,200 young are attached at any time. Eggs in the soil depend on rain and are not counted. The fliers' bodies are 37,700 x 0.3 g = 11.3 kg a year. At 1 % and 4 % every figure halves or doubles.

**3. What one new bird needs.** Spend 0.134 kg a year (3.4 g a world day). Rimlings pay 75 % of that and all of one fledged young: (0.75 x 0.134 + 0.040) / 0.80 = 0.176 kg of rimlings a year, 587 rimlings, 14.7 a world day (one catch every 49 real seconds averaged over the whole day). A pair with two chicks needs (2 x 0.75 x 3.4 g + 2 x 40 g / 10 days) / 0.80 = 16.3 g a day, 54 rimlings, 27 a bird (one every 27 seconds). Fruit: 0.25 x 0.134 / 0.65 = 0.052 kg a year. On fruit alone an adult needs 0.207 kg a year and raises no young.

**4. Birds carried.** Birds take 40 % of the fliers: 0.4 x 11.3 = 4.52 kg a year at 2 %, enough for 4.52 / 0.176 = 26 birds. At 1 %, 13; at 4 %, 51. On the 512 world, 55, 110 and 220. Fruit is never short: 26 birds eat 1.3 kg of the wide world's 548 kg (0.2 %), and 5.3 kg (1 %) if every bird lived on fruit alone. The other animal foods (unhosted lanternjaw larvae, small littershredders) are an extra cushion not counted here.

**5. What it costs the grazers.** At 2 %, the rimlings take 40.4 kg of low leaf, the yearly food of 40.4 / 27.6 = 1.5 frondgrazers, and 16.1 kg of tall leaf, 0.11 of a loftstrider's 147 kg. If that comes out of the frondgrazers' 20 % share, their capacity falls from 14.7 to 14.7 x 18 / 20 = 13.2 on the wide world and from 63 to 57 on the 512 world. All three shares are smaller than today's crown larvae, so the loftstriders gain tall leaf back.

**6. The other eaters.** Lanternjaws taking 15 % of the fliers get 1.7 kg a year at 2 %, the need of about 2 of the wide world's roughly 18 to 24 lanternjaws: a side dish, not a base. Seedporters and tree-guards share the young that die before flight: 37,700 x 0.15 g = 5.7 kg a year, of which they take half, 2.8 kg. Today's crown larvae build about 23 kg a year of tissue (19.1 kg of crown leaf an hour at the larva's 0.15 yield), most of it eaten by those two. Their animal food falls to about an eighth; the seedporters live mainly on fruit, but the tree-guard colony's growth needs a check. Littershredders get the dead fliers, about 5 kg a year.

**7. Bellwings.** One female needs 0.028 kg of nectar a year. In the wide-world run at minute 120, 768 bloomcrowns and 203 lanternberries were in flower and 309 vine bloom clusters were open, about 1,280 flowering units, still rising. At 50 units a patch that is 26 patches, so 26 females, each holding about 40 m² of ground; at 25 or 100 units, 51 or 13. Twenty-six females drink 0.71 kg of nectar a year, 0.06 % of the 1,234 kg made; one patch makes about 48 kg, 1,700 times its female's need. Nectar cannot hold the count; the patch rule must. Nest sites are the second limit: if a nest needs a crowned vaulttree, the wide world had 35 at minute 60 and 64 at minute 120, more than the patches. The 512 world scales to about 110 females. Adults in all: the females, any males (open), and one or two young per nest at a time, so well under 100 on the wide world.

**8. Pollination.** Lanternberries set fruit only where a bellwing visited (2026-10-09). The measured wide-world run had 109 to 450 bellwings between minutes 60 and 120 (other balance runs reached 936 and 1,930); at about 26 females, visits fall at least 4 to 17 times, so each visit must set more fruit for the 548 kg of fruit to hold.

**9. Share of birds lost before the rimlings escape.** In the held state the birds take, together, exactly what keeps the rimlings level. If a bird can take at most k times its average day, the rest escape once fewer than 1/k of the birds remain: more than 50 % lost at k = 2, 33 % at k = 1.5, 25 % at k = 1.33. At 2 % on the wide world that is losing 13, 9 or 7 of 26 birds. If crops are richer food (an idea, below) and a third of the rimlings sit on them growing twice as fast, the birds must remove a third more, and escape comes after 33 % lost at k = 2 and 11 % at k = 1.5. Locally it is sooner: birds hold territories, so a field inside one pair's ground loses all its bird pressure when that one pair (8 % of 26) dies.

**10. Pace.** With no birds the rimlings grow x1.5 a generation of about 6 world days (assumed): doubling in about 10 world days (2 real hours) and ten times in about 34 world days (7 real hours). A rain-timed hatch on a dense bed jumps ahead of this. Ten thousand fliers eat about 10,000 x 0.12 g = 1.2 kg of leaf a world day, before the attached young eat.

**11. Pesticide (assumed rates).** Suppose a bird dies when it holds the poison of about 40 sprayed rimlings, and clears half of it in 10 world days. A bird whose ground covers a sprayed bed and eats 15 to 27 rimlings a day, mostly the weakened sprayed ones, passes that in 2 to 3 world days (24 to 36 real minutes). Bellwings do not eat rimlings, so this path does not poison them.

**12. If the rimling is 2 g.** The fliers per share halve and a bird's catches per day halve; the birds carried at each share do not change, because the mass flow is the same.

## What changes in the roster and code (no design detail)

- **Bellwing:** a new life history (patch-holding female, one small nest, one or two young at a time); its crown larvae retired; lifespan, breeding and founding numbers set for a few dozen; its body size once chosen; arrival read from flower patches rather than nectar.
- **The new bird:** a new lineage, as individual bodies; pair bonds and territory (from the bonded-groups work); a diet of rimlings plus fruit, chicks fed rimlings only; carrying food to a nest; a body poison load that rises with sprayed prey and kills.
- **Rimling:** a new lineage simulated as counts per host plant and soil patch: the larva field (`crates/cubarium-voxel-fauna/src/larva.rs`) changes owner, with any leafy plant as a host and an egg bank in damp soil that hatches after rain; fliers as pods; a poison dose on records and pods.
- **Fruit set per visit:** re-measured so a few dozen bellwings keep the fruit crop.
- **Prey lists:** the new bird takes rimling fliers, unhosted lanternjaw larvae and small littershredders; seedporters and tree-guards take attached rimling young through today's larva take; lanternjaws take rimling fliers at the lure at night and keep bellwings; littershredders get dead rimlings; bellwings take none.
- **Arrival by capacity** (`crates/cubarium-voxel-sim/src/arrival.rs`): an entry for the rimling as a leaf-eater, and one for the new bird as a hunter of rimlings with a pair as its smallest group. The hunter check counts living prey bodies today, so it must also read rimling counts on hosts and in pods.
- **Player dossiers:** live weights.

**What this design needs from the pod system** (a separate thread owns it): a pod with a location, a headcount, pooled body mass, reserves and poison dose; one animal taken out at the point of a catch; a whole group lifting from a host together; scattering into smaller pods over mixed growth and landing together on a dense bed; a landed pod joining its host's count; pods that meet merging; drawing as dots that thin with distance and show bodies only at the closest range; and few enough moving pods to be cheap (the proposals aimed at a few dozen for a world's resident fliers).

## Still open

- The new bird's name ("the new bird" here).
- The looks of the rimling and the new bird, and the bellwing's size and whether it reads as a hummingbird or a large bee. The owner decides every look; nothing here is chosen.
- Counts: the leaf share, the flower-patch size, and every rate in Table 3, set top-down with the rest of the roster.
- Crops, an idea only: "maybe they are invasive non-native plants (or you have that option) and the pests love them / get extra nutrient density so they swarm", efficient to grow but needing careful planting ("greenhouses, hydroponics, etc"). Larger, hawk-like birds later, once there are more prey species, are also an idea.
- How territory and pair bonds are held: two bonded-groups proposals are under separate review (`/build/scratch/BONDS/proposal-astra.md`, `proposal-fable.md`); not designed here.
- Whether bellwing males exist and what they do, where each bird nests, brood sizes, and who eats the new bird.
- The flavor line, offered tentatively for the player dossier: *"A rumor circulates among the colonists about finding these stuck in some unpleasant places, though it could just be evoked from the somewhat tone deaf name the AI has assigned to the research file."*

## Found while budgeting

- **Nectar cannot set the bellwing count.** The world makes over a thousand times what a few dozen bellwings drink, so "numbers follow the count of flower patches" works only if a patch is a defended space with a set size; that size is a knob, not a budget result.
- **Lanternjaws can empty the flower patches.** Twenty-six females raise about 52 young a year, 0.17 kg in all, against one lanternjaw's 0.79 kg a year. Unless a catch at a flower is rare (well under one bellwing per lanternjaw a year on the wide world), the "keep catching bellwings" rule removes them.
- **Seedporters and tree-guards lose most of their animal food** when crown larvae are retired (about 23 kg a year to about 3 kg at a 2 % share). The tree-guard colony needs a check.
- **The pesticide line named the bellwing** ("bellwing die off when they accumulate too much of it"), said before the hunter became a new bird. Since bellwings do not eat rimlings, only the new bird is poisoned through prey; whether spray reaches bellwings at flowers is not decided.
- **The rimling's yield is the largest unknown.** At the larva field's 0.15 instead of 0.45 the bird counts fall to about 40 %, and "more than 16" on the wide world would need about 3 % of all leaf.
- **The production is a young world's.** A grown world may carry 2.5 times every count here at the same shares.
