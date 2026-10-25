---
design_status: exploration
last_reviewed: 2026-10-22
---

# Wall materials: the budget before tuning (WALL-MATERIALS, 2026-10-22)

Wrysk's call (colony P1 Q3, 2026-10-22): "i think all options are valid building materials. choosing what to build
out of has different advantages and costs. stone is the most durable but takes much longer. wood is maybe the most
comfortable, but also costs a lot of the world's ecology (a naive player might fell too many trees and then things
go bad). neon door is fine i guess."

Every number below is a knob default (`fauna.settlement.dig.walls.*`, `world.materials.{timber,stone,earth}_wall.*`),
a proposal, computed before any run. The lab quicks (one per material, ids in the package's handback) measure the
build and the wear on the wide world at seed 1.

## 1. What a cell costs, from the world's own physics

A cell is 0.125 m on the wide world: 1.953e-3 m³.

| wall | stock | per m³ of wall (`per_m3`) | per cell | where the density comes from |
|---|---|---|---|---|
| timber | wood (org) | **4.61 org/m³** | 0.0090 org | a grown vaulttree (`flora.vaulttree`, `wood_max` 5.0, crown 6.5 m × 1.85 m radius): trunk π·(0.15·1.85)²·(0.45·6.5) = 0.708 m³ solid, limbs π·(0.6·1.85)²·(0.10·6.5)·(1 − 0.85) = 0.377 m³; 5.0 org in 1.085 m³ |
| stone | dug rock (cells) | **1.0** | 1 cell | dressed ashlar has no voids: a cell of rock lays a cell of wall |
| earth | dug spoil (cells) | **1.36** | 1 or 2 cells (1.36 on average) | rammed earth ~1.9 t/m³ over the ~1.4 t/m³ of the ground it is dug from; whole cells, rounded along the blueprint so a run of n cells costs round(1.36 n) |

The door keeps `dig.door` (one cell of dug rock); its look is the neon panel (`[built] door = 1`).

## 2. Build time

Work at the cell is `work_s_per_unit` × the cell's cost. The ratio is hand labour per m³ of wall: rammed earth ~10
person-hours, a solid log or plank wall ~15, dressed and laid stone ~40 (dressing is most of it), so 1 : 1.5 : 4,
set on the old 4 s a cell for earth:

| wall | per unit | per wall cell |
|---|---|---|
| earth | 2.94 s per cell of spoil | 4.0 s on average (2.94 or 5.88) |
| timber | 667 s per org of wood | 6.0 s |
| stone | 16 s per cell of rock | 16 s |

## 3. A shelter's total cost

The shipped template (`dig.shelter`) is one colonist's: 8 × 8 cells inside (1 m²), 8 high, walls one cell thick, a
roof over the 10 × 10 footprint, a 3-cell doorway: **364 wall and roof cells and 24 door cells** on flat ground. A
shelter for six at the same 1 m² a head is 24 × 16 inside (3 × 2 m): **1116 wall and roof cells**, the same 24 door
cells. Colonist-hours are the work at the cell plus getting the stock (the dig's `dig_rock_s` 6 s and `dig_soil_s`
3 s a cell, felling's `fell_s` 30 s a tree); walking and hauling are not counted.

| | timber | stone | earth |
|---|---|---|---|
| **one colonist**: stock | 3.28 org of wood | 364 rock cells | 495 spoil cells |
| work at the cells | 0.61 h | 1.62 h | 0.40 h |
| getting the stock | 1 tree felled (0.5 min) | 0.61 h digging | 0.41 h digging |
| **six colonists**: stock | 10.0 org of wood | 1116 rock cells | 1518 spoil cells |
| work at the cells | 1.86 h | 4.96 h | 1.24 h |
| getting the stock | 3 trees felled (1.5 min) | 1.86 h digging | 1.26 h digging |

Plus the door: 24 rock cells and 96 s of work. The sim day is 2 h, so a six-colonist stone shelter is about 2.5 sim
days of one colonist's work at the walls alone; earth about 0.6 of a day.

## 4. Timber against the grove (wide world, seed 1)

A felled grown vaulttree gives `fell_wood_fraction` 0.8 × 5.0 = **4.0 org** of wood (the rest stays as its stump's
dead wood and its leaves' litter). At founding (`colony_dig_build mode=quick arrive_min=0`, seed 1, minute 2): **17
vaulttrees, 2 of them grown** (≥ 0.8 of `wood_max`), 44.8 org of wood in them (35.9 fellable); every stand together
188 org (150 fellable).

| timber | wood | grown vaulttrees | share of the vaulttrees' fellable wood (seed 1, founding) |
|---|---|---|---|
| one one-colonist shelter | 3.28 org | 0.8 | 9 % |
| six one-colonist shelters | 19.7 org | 4.9 | 55 % |
| one six-colonist shelter | 10.0 org | 2.5 (more than the 2 grown at founding) | 28 % |

So timber is cheap in labour and comfortable, and the ecology pays it: housing six colonists in timber fells the
grown part of the grove and then some. The colony's arrival grove (minute 180) is in the quick's `grove at arrival`
line; the lab runs print it.

## 5. Wear under the wide world's rain

A cell's wear per second is `soak / soak_life_s + flow / flow_life_s` (`crate::wear`), soak its pore water above
field capacity as a share of what lies above it, flow the deepest free water against one of its faces. Defaults:

| wall | `soak_life_s` | `flow_life_s` | worn into |
|---|---|---|---|
| earth | 7200 s (a sim day fully soaked) | 1800 s (half an hour in standing or running water) | soil, in place (rebuilt by ramming it again) |
| timber | 36000 s (a sim year, 10 h) | 36000 s | air; its wood to the dead-wood pool of the face below |
| stone | never | never | — |

What the rain does (R0 = 3.5e-5 m/s, 126 mm/h; showers at 1 R0, downpours at 2):
- an earth roof cell holds 0.25 × 0.125 m = 31 mm of water in its pores, 20 mm of it below field capacity: a shower
  brings it to field capacity in ~10 min and to full in ~5 min more. A roof cell over air does not drain (a probe
  this package ran, not committed: a cell's fill held level for an hour after its water went in), so after a long
  shower the inside of an earth roof stays soaked until it evaporates: **an earth roof wears out in about 2 h (a
  sim day) after its first long shower**; walls under the roof's edge soak through it, walls in the dry wear only
  at their foot (a pond or a stream: 30 min);
- a timber roof (rock's pore numbers: 2.5 mm of pores a cell) soaks in minutes in any shower and likewise holds:
  **a timber roof rots in about 10 h** (a sim year), its walls far slower;
- dressed stone does not wear.

These are the estimates the knobs give before any run; the quicks print each minute's `wear_mean`, `wear_max`,
`worn_out` and `raining`, so the first runs show how fast a real roof under the wide world's rain goes.

## 6. Comfort

A colonist asleep inside a complete shelter pays `sleep_upkeep` × (1 − `sleep_saving`) × its basal upkeep. The
colonist's basal upkeep is 9.31e-6 org/s per unit body; at its ~292-org adult body that is 2.72e-3 org/s, half of it
asleep (`sleep_upkeep` 0.5): 1.36e-3 org/s, **4.9 org a sim-night hour**. Savings (a proposal; through a 0.125 m wall
timber, k ≈ 0.13 W/m·K, loses about a tenth of the heat stone, k ≈ 2, does, and packed earth, k ≈ 0.9, about half):

| shelter | `sleep_saving` | org saved per hour asleep | per sim day (~1 h asleep) of a 14.7-org day's upkeep |
|---|---|---|---|
| timber | 0.3 | 1.47 | 10 % |
| earth | 0.15 | 0.73 | 5 % |
| stone | 0.1 | 0.49 | 3 % |
| none | 0 | 0 | 0 |

## 7. Open points for Wrysk

- Packed earth as the cheap, quick, least durable wall is the coordinator's reading, not his words.
- Timber rots only when wet (wood rots wet, lasts dry); his words don't say how timber wears.
- The comfort mechanism (a shelter cuts the sleeper's upkeep) and its three numbers are a proposal.
- A one-colonist timber shelter fells about one grown vaulttree; whether that is "a lot of the world's ecology"
  depends on how many shelters a colony builds against a grove of ~2 grown trees at founding.
