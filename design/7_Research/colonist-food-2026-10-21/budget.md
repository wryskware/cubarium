# COLONIST-FOOD: the colonist's food budget, before any change

2026-10-21. Research only (evidence, no design_status). Nothing here changes a default; the
recommendation in §4 is the author's, for Wrysk to decide.

**Sources.** Supply: the 24-h colony soak `runs/lab/1019-190345-colony-soak-b1df/continuation/colony/s{1..4}/census.csv`
(wide world 640×128×96 at 0.125 m, 960 m² floor, ~850 m² land; rates over m340 → m1440, a 6-h world to a 24-h world);
HARVEST-BUDGET (`harvest-budget-2026-10-19.md`) for dead wood and the harvest probe's crash points; the gather quick
`runs/lab/1021-203944-gather-assign-diagnostic-5fce/run/` (minute 6). Demand: `design/parameters.md` on `colony-int`
(e9af38bb) and `crates/cubarium-voxel-fauna/src/body.rs:3270–3330` (the colonist's physiology). 512²: no census
exists at 512 × 128 × 512 (the 10-18 scale spike failed at launch), so 512² is the wide world × 4.27 (floor area,
mean field, same densities); a 30-min check is submitted (§6).

## 1. Supply (organic units, per sim hour)

| food | wide world | 512² (× 4.27) | who eats it now |
|---|---|---|---|
| fruit set, lanternberry + latticevine beads | **9.4–10.5/h** (flat from m340 to m1440 although lanternberries grow 3×); standing 1.8–4.4 (mean 3.1–3.5) | ~43/h | seedporters 0.07–1.5/h; the rest falls to litter within 30 min (`fruit_drop_s`) |
| vaulttree nuts | fall 0.04–0.26/h; standing 0.2–1.1 | ~1/h | seedporters |
| carrion (every death: kills, old age) | inflow **790–1,950/h** (= mean stock 745–1,650 × decay 1.0/h, `flora.carrion_decomposition` 0.00028/s, + eaten) | 3,400–8,300/h; the one pack does not scale, so more is left | Veilhounds 160–285/h, seedporters < 1/h; **750–1,660/h decays uneaten** |
| frondgrazers alive | 28–79 animals, 8,400–20,400 org standing at m1440 | 120–340 | pack kills 1.75–3.3/h in 3 seeds; herd biomass falls 150–510 org/h under the pack, rises +360/h without one (s2) |
| dead wood (fuel, not food) | stock 900–1,170 (HARVEST-BUDGET m363); input not logged | ~4,400 | capgnawers, glowcaps |

Per holder: a fruiting lanternberry holds 0.0016–0.007 (its cap `flora.lanternberry.fruit_cap` is 0.02); a vine bead
face 0.0001. 85–90 % of the fruit is set by unvisited flowerings at `pollination_floor` 0.1 of a full crop
(`fruit_set_floor` 8.8/h against `fruit_set_visited` 1.3/h, s1). The carrion inflow is biased high by the founders'
ageing (grazer median life 24 h, all born at m0); steady grazer turnover is ~13–15k org / 24 h ≈ 550–650/h.

## 2. Demand (one colonist, body 292.5, `DAILY_COLONIST` 0.067, fruit and carrion yield 0.6)

| state | net upkeep | raw food (÷ 0.6) |
|---|---|---|
| awake, still (`maintenance_per_s` 9.31e-6 × 292.5) | 9.80/h | 16.3/h |
| asleep (`sleep_upkeep` 0.5) | 4.90/h | 8.2/h |
| walking at full cruise (+ `motor_respiration_per_s`, same rate, linear in pace) | 19.6/h | 32.7/h |
| **planning mean**: awake half the day, a working gatherer moving ~2/3 of it at cadence pace | ~9.6/h | **~16/h, ~160 a 10-h year** |

| colonists | raw food/h | per 10-h year | share of today's animal intake (3,300–4,100/h) |
|---|---|---|---|
| 6 | ~98 | ~980 | 2–3 % |
| 24 | ~390 | ~3,900 | 10–12 % |
| 100 | ~1,630 | ~16,300 | 40–50 % (2–2.7 % of fixation, 61–79k/h) |

## 3. Ratios and the gap

| food | wide: colonists it carries | 512² | gap to 6 / 24 / 100 (wide) |
|---|---|---|---|
| fruit (all of it, starving the seedporters of fruit) | **0.6** | 2.7 | × 10 / × 39 / × 160 |
| fruit, leaving the seedporters theirs | 0.5–0.6 | 2.5 | as above |
| nuts | 0.01 | 0.06 | none worth having |
| carrion left uneaten, all reached | 46–100 measured; **16–30 steady** (550–650 inflow less the pack's 160–285) | steady 125–160 (the pack does not scale) | 6: closes; 24: most of the steady leftovers; 100: 512² only |
| carrion, a quarter reached | 12–25 measured; 4–8 steady | 31–40 steady | 6 closes; 24 at 512² |
| hunting grazers beyond natural deaths | ≤ 13 without a pack; ~0 under it (the herd already falls) | — | competes with the pack directly |

So: fruit cannot feed even one colonist on the wide world; the carrion nobody eats feeds 6 easily and 24 at a stretch
(at 512² comfortably); 100 needs a new source. The gather
quick's zero assignments are not a young-world effect: the gate needs 0.125 org on one site
(`min_items` 0.25 × `units.fruit` 0.5) and a lanternberry tops out at 0.02, a vine site at ~0.0005, at any age.

## 4. Levers (number each needs; what Wrysk would see)

1. **Colonist mass** (`COLONIST_MASS_RATIO` from the grazer, body 292.5). Fruit-fed 6 C needs body ≤ ~27 (÷ 11,
   about the seedporter's scale); 24 C ≤ ~7 (÷ 43, below it). He sees no difference in the picture, but the colonist
   leaves the grazer scale the 10-09 food-budget decision chose ("animals eat a real share via mass").
2. **Colonist upkeep** (`DAILY_COLONIST` 0.067, Kleiber from the grazer's 0.06). The same ÷ 11 / ÷ 43; no animal
   lives at 0.006/day. He sees colonists that barely eat.
3. **A colony item scale** (`fauna.settlement.units.*`). Moves no food: it only moves the gate, the load and the
   store (§5). A stand passes at `units.fruit` ≤ 0.08, a vine site at ≤ 0.002. That a display knob does this is the
   bug, not a lever.
4. **Harvest yield of the fruiting plants.** Fruit set is cap- and pollination-limited: full pollination alone would
   lift it ~× 9 (to ~90/h: 5 C); `lanternberry.fruit_cap` / `fruit_per_s` × 10 → ~100/h (6 C), × 40 → ~400/h
   (24 C, 0.6 % of fixation; the reserve pays 2.5× that, `fruit_cost`), × 160 for 100 C (2.3 %). He sees laden lanternberries, a seedporter boom (they died
   out in 2 of 4 soak seeds), more fruit fall; a stand at × 10 (0.2) passes today's gate.
5. **Meat as the staple** (butcher any carcass pool, hunt as a top-up). 6 C need 6–13 % of the uneaten carrion
   (20–37 % of the steady), 24 C 23–52 % (80–150 % steady on the wide world, 15–19 % at 512²); carcasses last ~1 h (decay 1.0/h), a 1 m/s colonist crosses the 80 m world in 80 s. The pack eats
   first in the act, so its share is untouched. He sees colonists cutting up carcasses wherever they fall, fewer
   remains lying; carrion is 3–8 % of the detritus input (leaf production 20–28k/h), so the litter web barely moves.
6. **Colony farming (later).** Land fixes ~72–93 org/h per m² (gross); at a 30 % harvest index 6 / 24 / 100 C need ~4 / 16 /
   68 m² of crop (0.5 / 2 / 8 % of the wide world's land). He sees a garden plot.

**My recommendation (the author's, not binding):** keep the colonist's mass and upkeep (they are the decision's grazer
scale, and fruit can't be rescued by them without unreal numbers); make **carrion/meat the staple now** (lever 5:
the only flux that already carries 6, and 24 at 512² or with a light hunt, with no change to plants or animals); fix the gate unit-free (§5)
whatever is chosen; leave fruit a minor food until farming (lever 6) or a pollination/fruit decision (lever 4) for
100. Reason: it uses food the world already makes and throws away, and changes no ecological number.

## 5. The gate depends on UI units: yes

`jobs/gather.rs:102–116`: worth = organic / `units.<item>` ≥ `min_items`, so the threshold in organic matter is
`min_items × unit`. The same unit sets the load (`carry_items × unit`, `gather.rs:480`: 2 org of fruit, 8 of wood; a
13 kg colonist at 22.5 org/kg carries ~90 g of fruit), the work time (`fruit_work_s` per item) and the store
(`store_items` 40 × unit = 20 org of fruit, 1.2 colonist-hours). `stock.rs:117` names `ItemUnits` "the display knob".
Changing `units.fruit` 0.5 → 1.0 halves every trip and doubles the threshold.

**Unit-free form (proposed):** load in organic matter as a share of the carrier's body (`carry_body_fraction`), work
time per organic unit, store capacity in organic units, and the gate as the trip's net return in the colonist's own
physiology: a designation is worth the walk while `yield × take ≥ margin × (maintenance + motor) × body × (round trip
/ cruise + work time)`, `take` summed over the designation's sites one load can reach (a single stand never pays for
a walk), `margin` dimensionless. `ItemUnits` then only rounds counts in the UI.

## 6. Run submitted (not needed for the conclusions)

`1021-212713-colonist-food-512-0077`: `voxel_census 0.5 config=config/spike/scale-512.toml seed=1 threads=12` (CPU,
binary 2a40c86c). Census at `runs/lab/1021-212713-colonist-food-512-0077/run/stdout.log`. Read: at minute 30, the
fruit (`lantern_fruit`, `vine_fruit`, `fruit_set_*`), `nut_standing`, `carrion`, `founders_frondgrazer` against the
soak's minute-30 rows (fruit 0.49–0.53 standing, set 0.6–0.7, carrion 0.08–0.27, 20–21 grazers). A ratio near 4.27
supports §1's 512² column; it says nothing about the steady state (that needs a ≥ 6-h 512² soak).
