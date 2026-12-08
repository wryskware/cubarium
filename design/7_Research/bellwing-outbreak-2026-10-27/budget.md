---
design_status: proposal
date: 2026-10-27
topic: bellwing larvae stripping their hosts in a boom (BW-OUTBREAK budget and lever choice)
---

# BW-OUTBREAK: budget for "in a boom the larvae can strip their host plants, then crash"

Wrysk, 2026-10-27 (`design/archive/direction-2026-12-08.md`, "Bellwings and snails"): a boom should cost
something; "sure do A": the larvae strip their hosts, starve and crash. This note is the
budget and the lever choice. It changes no shipped code. It is evidence, not a decision.

Sources of numbers:
- the code at main 0732d859;
- the colony-off 24 h run of 2026-10-25 (`runs/eco-health-2026-10-25/lab-24h/continuation/colony_off`, seeds 1-4,
  commit 1ed12445). Flora and larva code have not changed since, except FAUNA-GROW indexing
  (`git diff 3642b7dc..HEAD -- crates/cubarium-voxel-flora/src` is cache code only). Its
  parameters are `lab-24h/colony_off/expanded.toml`.
  - Shipped main runs colonies on, with `larva.death_per_s` 8.3e-5. The run is the colony-off recipe at 1.5e-4.
- a probe, `bw_outbreak_probe.rs` (this folder). It loads that run's checkpoints and reads every
  larva host against its leaf. Its raw output is `probe-out.txt`. To rebuild it, copy the probe
  into `crates/cubarium-voxel-sim/examples/`. One 60 s step of s1 m1440 was also run
  (62 s wall, threads 8, slot 1).

## 1. Per host, today

**Constants that bind** (wide world, 0.125 m cells; vine per-face amounts scale with face area,
`crates/cubarium-voxel-flora/src/registry.rs:9`):

| | latticevine (per face) | crowned vaulttree (mature, wood 5) |
| --- | --- | --- |
| standing leaf at full | `leaf_mass` 0.05/4 = 0.0125 (`cover.rs:1199`) | capacity `alpha`·wood = 0.826·5 = 4.13; edible above the 0.15 `graze_refuge` floor 3.51 (`layers.rs:150-185`) |
| regrowth ceiling | `regrow_rate` 0.00328/s × 0.0125 = **4.1e-5/s per face**, refills a face in 305 s; paid from the reserve at par (`cover.rs:1917-1923`) | `foliage_rate`·wood = 0.001437·5 = **7.2e-3/s** (`step.rs:3584`), paid at 1.2 (`build` 0.2) from income and reserve; refills a crown in ~10 min while the reserve lasts |
| income | 1.1e-4/s per face at light 1 (`assimilation` 4.43e-4/4) × daylight × water (`cover.rs:1793-1799`) | 0.00656·light·foliage·daylight·μ·monod (`step.rs:3440`). At m1440 the median crowned tree nets **≈0/s even at daylight 1** (p10 −6.5e-4, p90 2.8e-3): dry (μ median 0.28-0.45) and mineral-poor (monod median 0.30-0.38) |
| reserve | **uncapped**; host vines hold 10-140 (vine 235: 35 faces, 0.44 leaf, reserve 80) | cap 1.5·wood = 7.5; host median ~0.2-0.5 of cap at m1440 |
| typical host | median 7 faces (0.09 leaf, ceiling 2.9e-4/s), p90 24-26 faces | median capacity 3.8-4.1 |
| edible now (m1440) | median 1.00 of capacity, p10 0.99 | median 0.26-0.47 of capacity, p10 0.00-0.10 |

**One larva** (`larva.rs:673-860`, bellwing table `larva.rs:127`, core `body.rs:2946-2990`).
- Its egg is 0.0006. It grows exponentially to emergence at 0.07 (body 0.06 + 1/6 reserve) over 4 h:
  r = 3.3e-4/s. Upkeep is 2.08e-5/s per unit tissue.
- Leaf per tissue built is max((g+u)/`foliage_yield`, g·n/mf):
  - on a vine, mineral binds: mf 0.01 against n_tissue 0.05, so 5 leaf per tissue;
  - on a crown, yield binds: 0.4.

| | life total | by hour (cumulative) | final-instar rate | expected per egg laid (death 0.55/h; 0.3/h) |
| --- | --- | --- | --- | --- |
| vine | **0.346** = 4.95× emergence tissue = 28 full faces | 2 %, 8 %, 30 %, 100 % | 1.15e-4/s | 0.067; 0.135 |
| vaulttree | **0.184** = 2.63× | same shape | 6.1e-5/s | 0.035; 0.072 |

70 % of a larva's leaf is eaten in its last hour. The world check holds: larvae ate 833 over
22,164 eggs in s1, 0.038 per egg, between the vine and crown figures.

**Out-eating and time to strip:**
- **Vine face:** the regrowth ceiling is out-eaten by 0.36 final-instar larvae, or ~1.7
  mixed-age larvae, per face.
  - A median 7-face vine is out-eaten by 2.5 final-instar larvae. 10 of them strip it in ~100 s
    (0.0875 / (1.15e-3 − 2.9e-4)).
  - The vine never dies. Its reserve pays the ceiling for days, and it refoliates in ~5 min
    once the larvae are gone.
  - Its spurs, nectar and fruit are paid from the reserve (`cover.rs:1955-1990`), so a stripped
    vine still feeds seedporters.
- **Crown:** while the reserve lasts, the ceiling is out-eaten by ~117 final-instar or ~560
  mixed-age larvae.
  - After the reserve runs out, regrowth is the tree's net income. At the floor (0.62 foliage)
    that net is negative, so a crown stripped with an empty reserve stays bare.
  - Such a crown can die of starvation: `died_starved_vaulttree` reached 644-1151 per seed by
    m1440, saplings included.
  - Fruit is paid from the reserve (`step.rs:3770-3795`), so a drained crown also stops fruiting.

**Is the intake realistic?** Caterpillar efficiency of conversion of ingested food (ECI) on
tree leaves is about 0.1-0.2 (Scriber & Slansky 1981, *Annu. Rev. Entomol.* 26:183-211, the
figure the code cites at `larva.rs:76`; I could not open the paper's tables to confirm it).
That means 5-10 units of leaf eaten per unit gained.
- Gypsy moth larvae eat ~1,000 cm² of leaf each (Manitoba forestry; 1,014 cm² on apple in a
  lab study).
- By dry weight that is ~3 g on oak and beech (Croatian study), and 2.0 g (males) and 6.1 g
  (females) on Douglas-fir (Andrews Forest pub2404).
- That is roughly 7-20× the final larval mass.
- The model's vine larva eats 5× (ECI 0.2), at the edge of that range. Its crown larva eats
  2.6× (ECI 0.38), 2-4× too efficient.
- `foliage_yield` 0.15 gives 7× on both hosts; 0.1 gives 10.5×.

## 2. Where the larvae sit today (probe, colony-off, m1440, seeds 1-4)

| | vine hosts | crowned vaulttree hosts |
| --- | --- | --- |
| hosts used (of available) | 446-541 (of 8,350-9,360 leafy vines) | 45-66 (of 164-209 crowned) |
| larvae | 1,158-1,405 | 395-849 |
| per host: median / p90 / max | 1.5-1.9 / 5.1-6.0 / 16-26 | 4.2-6.8 / 19-46 / 82-128 |
| share held by top 5 / top 10 hosts | 5-7 % / 8-12 % | 40-54 % / 56-70 % |
| larval demand ÷ regrowth ceiling: median, p90, max | 0.04-0.05, 0.23-0.29, 1.9-2.9 | 0.002-0.008, 0.015-0.039, 0.07-0.20 |
| hosts over the ceiling now | 4-10 (1-2 %) | 0 |
| hosts whose standing larvae would eat more than edible + reserve | 0-6 | 12-24 (a quarter to a third) |
| bare hosts (no edible leaf) holding larvae | 2-7 | 3-9, holding 50-100 larvae each |

Larvae ate 22-29 % of all vaulttree foliage taken by m1440: 150-232 of 583-848.
Browsers took the rest (littershredder crown bites 6.7k-17k, frondgrazers 65-90).
Crowned trees without larvae are as bare as hosts: s1 has 21 of 141 bare, median 0.29 of
capacity. So today's bare crowns are browse, drought and mineral first, and larvae second.

The 60 s step showed eggs going into a bare host: vaulttree 89670 had edible 0 and reserve 0,
and its larvae rose 66 → 75. A crown regrows a sliver above the dust floor, is a host again
(`stand_hosts`, `larva.rs:434`), and the nearest-host rule (`births.rs:1306-1325`) lays there.
`larva_died_starved` rose from 80 to 1,575 (s1) between m480 and m1440, 5-9 % of larval
deaths. That is a small trap that already exists, on crowns only.

**How far from stripping:**
- **Vines:** ~20× today's load per host (median ratio 0.05), and ~300× at the world scale. Larval
  vine demand is 0.013/s against a world ceiling of 77k faces × 4.1e-5 = 3.1/s, and vine
  income is similar.
- **Crowns:** the top 10-20 % of hosts are already at stripping once browse is counted.
- World-wide, larvae eat 0.17 % of leaf production (833 of 503k in s1), so the plan's "the
  plants do not notice" still holds at world scale. Per crown it no longer does.
- About two thirds of emergence comes from vines (two thirds of the standing larvae), and their
  food is unlimited. That is why the boom keeps rising.
- Vaulttree draws fall back to a vine when no crown is within `nest_search_m` 4 m
  (`births.rs:1313-1322`). From the standing ratio, about a third of crown draws end on vines.

**Sim cost:**
- Regressing the run's per-minute `fauna:` ms on bellwing count (5,644 minutes, 4 seeds,
  threads 3, idle priority) gives **0.044-0.071 ms of fauna time per adult bellwing per tick**
  (old figure ~0.1 ms, `design/7_Research/bellwing-larva-facts-2026-10-12.md` §4).
- Fauna time went from 17 to 48 ms between ~90 and ~730 adults, and tick time from ~26 to 62 ms.
  62 ms is under real time at 20 Hz, which needs 50 ms per tick.
- The larva field is negligible (`larva_vine` 0.17 ms per tick).

## 3. Levers (world-shaped), predicted

Mean-field basis:
- **Growth:** unlimited growth from m480 to m1440 is ~×3.6 in 16 h, R ≈ 1.6-1.9 per ~8 h
  generation. Adults ≈ 0.35 × standing larvae.
- **Larval leaf per standing larva:** vine 0.035/h, crown 0.020/h at y 0.4.
- **Crown supply to larvae:** ~8-15/h world-wide. That is today's 8/h larval take plus the spare
  the crowns are being drawn down by. Browsers take ~20/h.
- **Vine R:** vine R ≈ R × (vine egg share) / 0.66, where vine egg share = (1−s) + 0.32·s
  (s = `vaulttree_share`; 0.32 is the fallback).
- These are ±50 % numbers. Treat them as bracketed, not as targets.

| Lever | Knob or code | Peak adults / larvae | Hosts stripped | Crash and recovery | Stripped host dies? | Tick cost at peak (fauna, threads 3) | Risk to seedporters and loftstriders |
| --- | --- | --- | --- | --- | --- | --- | --- |
| L1 realistic intake: `foliage_yield` 0.4 → 0.15 | knob | 450-650 / 1,500-2,000 at 24 h, still rising (only the crown third is limited) | 10-25 crowns of 45-66; vines ~0 | no world crash; crown larvae starve more | crowns with a drained reserve: may (as today) | ~25-40 ms (as today) | crown fruit dips on stripped crowns; seedporters gain larvae; low |
| L2 host fidelity (lay at or near the natal or feeding host) | code: a remembered host per adult | as today (~700 and rising) | a few hundred hottest vines thin locally, 1.6× per generation per lineage host | local only: females move on when the host is bare; 9k vines untouched | vine no (reserve); crown as L1 | as today | low |
| L3 hosts by smell or leaf quality (skip hosts with little edible per larva) | code: score hosts in the 4 m search | higher than today (removes the bare-crown trap, ~+5-9 % emergence) | fewer; the load spreads | delays stripping until every reachable host is full; with vines in the pool that never comes | no | +5-10 % above today | low; works against the goal |
| L4 fewer suitable hosts: `vaulttree_share` 1.0 (vines only by the 4 m fallback, ~32 % of eggs) | knob | y 0.4: 300-550 / 850-1,550; with L1: **120-220 / 330-600** | most reachable crowns, 30-50 per world, at each peak | vine R alone 0.8-0.9 < 1, so the bust is a slow decline, ~10-15 % per generation, to a trough of ~40-80 adults; crowns with reserve refoliate in 10-30 min, drained ones sit below break-even | drained crowns can die (`died_starved_vaulttree`) | ~7-13 ms at the peak, ~30 ms less than today | **vaulttree fruit** falls in busts (reserve-paid); crowns are shared with littershredders and frondgrazers, already depleting them; loftstriders reach only young crowns (REACH-HEIGHTS, `flora/src/lib.rs:3160-3162`); seedporters gain larvae in booms |
| L5 (added) vines that pay for defoliation: a reserve cap, or refoliation slow against the 4-h larval period | flora code and knobs | not budgeted: changes vine spread and flowering | vines become strippable; split kept | real dieback (outer runners, `cover.rs:2082`) | yes, by dieback | small | vine nectar and fruit are reserve-paid and would fall; needs its own whole-web budget |

Why the plants shrug today is a world-model mismatch. A vine refoliates in 5 min and a crown
in ~10 min, while a larva takes 4 h. Real defoliated trees reflush over weeks. On the game's
compression (4 h ≈ 2-4 real weeks) that is hours. This is L5's argument; it reaches every
grazer, so it is flagged, not budgeted.

## 4. Can the player see a stripped host?

- **Vine:** yes, per face. Three tile densities: full at leafiness ≥ 0.66, thin at ≥ 0.2, bare
  runner below (`crates/cubarium-session/src/view_state/vine.rs:33-66`, used at
  `crates/cubarium/src/voxel/stand_delta.rs:759`).
  - Larvae crop a vine's faces in proportion to their leaf (`larva.rs:917-936`), so a stripped
    vine thins evenly to bare runner.
  - It refills in ~5 min (L1-L4), so on vines a strip is a brief flicker.
- **Vaulttree:** yes, by the crown's total foliage fraction, foliage ÷ (alpha·wood). Baked
  states change below 0.8 / 0.6 / 0.4 / 0.2 (`flora/src/lib.rs:3171`) with hysteresis and a
  cross-fade (`crates/cubarium/src/voxel/stand.rs:1166-1196`, fraction at `:453-456`).
  - The 0.15 graze floor sits under the last threshold, so a stripped crown draws the barest
    state (0-2 shelves).
  - Browse-bare crowns look the same, and larvae are undrawn (`larva.rs:9`). A larval strip
    reads only as "this crown went bare".

## 5. Recommendation (for the parent; no call made here)

**Set A, knobs only:**
- `fauna.founders.bellwing.larva.foliage_yield` 0.15;
- `fauna.founders.bellwing.larva.vaulttree_share` 1.0;
- the 4 m vine fallback kept, as code today.

Predicted cycle (wide world, colony-off death 0.55/h):
- **First boom:** at h4-h8 as now, crossing crown stripping at ~100 adults around h8-h12.
- **Peak:** 120-220 adults and 330-600 larvae, with 30-50 crowns bare at once.
- **Bust:** larvae starve within ~30-60 min of a strip (`starve_s` 1800 s). Emergence collapses
  one larval period later. Adults decline to ~40-80 over the next 8-16 h.
- **Recovery:** crowns with reserve refoliate in minutes once the larvae are gone; drained
  crowns take hours or die.
- **Period:** ~20-30 h from peak to peak, about 10-15 world days.
- **Tick time:** fauna ~30 ms per tick lower than today's boom.
- **The test:** a 12-h, 4-seed colony-off probe should show adults peaking under ~250 and
  `larva_died_starved` taking more than 30 % of larval deaths at the peak.

**What it costs against canon or direction:**
- `vaulttree_share` 0.5 is Wrysk's split ("i would split the larvae between vaault tree and
  latticevine", 2026-10-12, `larva.rs:50`). Set A moves most eggs onto crowns, so it needs his
  call.
- Keeping the split while still getting a bust needs L5 (vines that pay for defoliation). That
  is a flora change with its own budget.
- L2 and L3 are not recommended for this goal:
  - L2 makes local thinning without a crash.
  - L3 works against stripping.

**Still unchecked:**
- **Colonies on (shipped):** larval death is 8.3e-5, and colonies kill crown larvae. Predictions
  here are colony-off.
- **Veilhounds:** whether the boom follows their loss, which `design/ecology-balance.md`, "Failure scenarios" asks for.
- **Crown fruit for seedporters:** the size of the drop during busts.
- **Crown cover:** whether stripped crowns change cover for seedporters.
- **Vaulttree mortality** from repeated strips on top of browse and drought.
- **Emergence by host kind:** the ledger has none. This note assumes it follows the standing
  larvae.
- **The fallback share (~32 %):** inferred, not counted.
- **Tick-cost regression:** confounded by host load and idle priority (r² 0.6).
