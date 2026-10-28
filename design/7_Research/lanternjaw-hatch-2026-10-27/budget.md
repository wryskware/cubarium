---
design_status: proposal
last_reviewed: 2026-10-27
decision_refs: []
---

# LJ-HATCH: why lanternjaws stay few, and the budget for fixing their birth rate

2026-10-27. Diagnosis, budget and a lever proposal. No shipped code changed. This decides
nothing: the trigger's rules are Wrysk's (`design/predation-and-flight-2026-09-28.md` §2.13;
the host rule is from `design/handoffs/voxel-predation-parasite-2026-10-01.md` §1). Section 4
names the calls that are his.

**Evidence.** A readout-only probe (`probe/lj_hatch_probe.rs`) read every 20-minute checkpoint
of `runs/eco-health-2026-10-25/lab-24h/continuation/colony_{on,off}/s1–s4/run/ckpt/` (72 per
world, 8 worlds). For every dormant lanternjaw egg it scored the gates that the egg bank tick
(`crates/cubarium-voxel-fauna/src/step/births.rs:1842-1932`) applies at dusk, from the saved
state. Output is in `runs/lanternjaw-hatch-2026-10-27/data/` (main checkout, not committed), and the analysis scripts are in `probe/` (run them from `runs/lanternjaw-hatch-2026-10-27/data/` (main checkout, not committed)).
The gates are read at the checkpoint 17 minutes before each dusk. Dusk is one tick per 2-hour
world day; it falls between checkpoint minutes 43 and 63, mod 120. Calibration: 39–45 % of
the egg-dusks that pass all gates at the checkpoint hatch at that dusk, against a 2/3 draw.
The host has usually moved in between. The model in §3 reproduces the measured hatch rate
of finished eggs (0.05 and 0.085 measured against 0.044 and 0.071 modelled).

Units: an "adult-day" is 24 h on the sim clock (12 world days). `colony_on` is the shipped
arm. The brief's figures (r 1.45, 15 of 20 Veilhound deaths, 398 bellwing kills) are the
`colony_off` arm, and both arms are given here.

## 0. The short version

- **Footfall is not what holds them.** An egg's 12 memory slots are full at nearly every dusk.
  The threshold passes in 90–98 % of egg-dusks, and bellwings already fill 42–51 % of the
  slots. "Eggs hear resting bellwings" would change nothing.
- **Two gates bind, and they multiply.** One is **an adult within 4 m**: the egg's own parent
  lays where it hunts and stays nearby for hours. The other is **a host within 0.75 m at the
  single dusk tick**. A laid egg passes both at only 2–5 % of its dusks, against 37–38 % for
  a founding egg.
- **So laid eggs almost never hatch:** 4 of 156 (`colony_on`) and 4 of 94 (`colony_off`).
  43–46 of each arm's 46–50 hatchlings came from the 93 founding eggs. The population is a
  founding cohort: births from laid eggs replace only 0.2–0.3 of adult deaths. The run's
  "r 1.45–2.0" counts founding-egg recruits.
- **Recommended set:** a hatchling with no host in contact *quests* for one within 3 m, using
  the existing LJ-HOSTSWITCH walk. This is a design call. Pair it with a viability twice as
  long, with upkeep cut to match (knobs). Keep the 4 m suppression: it becomes the density
  brake. Predicted: **about 10–20 adults per wide world** while the Veilhounds stand as
  today (2–4 now), and **140–600 bellwing kills a world-day** (47–100 now). Snails and
  capgnawers would be pushed out unless their own recruitment is fixed alongside.

## 1. Why eggs die unhatched

**Fates** (4 worlds per arm, from the ledger and per-egg tracking; the classifier's hatch count
matches the ledger exactly):

| | `colony_on` | `colony_off` |
|---|---|---|
| founding eggs buried / laid in 24 h | 93 / 156 | 93 / 94 |
| hatched | 46 (founding 43, laid 4) | 50 (founding 46, laid 4) |
| died of viability / of upkeep | 117 / 6 | 87 / 3 |
| lost (support gone or flooded) / eaten | 0 / 0 (nothing eats eggs, §2.13) | 1 / 0 |
| still dormant at 24 h | 80 | 47 |
| hatch share, founding / laid | **0.46 / 0.026** | **0.49 / 0.043** |

Nearly every death is viability running out. The upkeep kills only eggs whose viability draw
runs past about 13 h: an egg starts at 1.47 × `body_min` and loses 8.2e-6 of its organic
matter per second (`births.rs:1865`). The question is why the eggs stay unhatched until then.
Viability in the wide config is 7.3 h median (3.7–14.6 h), not the code's 12 h
(`config/desktop/terrarium-wide.toml:571`), so an egg sees 2–7 dusks; the dead ones saw a
median of 3.

**Gate pass rates at pre-dusk** (F = footfall ≥ threshold; A = no adult of its lineage within
`hatch_suppress_m` 4 m; H = a living, unridden non-lanternjaw that bears a hatchling, within
`parasite_attach_radius_m` 0.75 m; `predation.rs:286-294`, `births.rs:1880-1922`):

| egg-dusks | F | A | H | F∧A∧H | measured hatch per egg-dusk |
|---|---|---|---|---|---|
| founding, on / off (283 / 263) | 0.98 / 0.98 | 0.87 / 0.84 | 0.47 / 0.46 | 0.38 / 0.37 | 0.152 / 0.175 |
| laid, on / off (450 / 266) | 0.90 / 0.98 | **0.30 / 0.24** | **0.14 / 0.28** | **0.02 / 0.05** | 0.009 / 0.015 |

- **An adult too near** binds first. For laid eggs the nearest adult is at 0.06 / 2.4 / 4.3 m
  (quartiles, `colony_on`), and 37–44 % are within 1 m: the parent sits on them. It moves off
  over the hours. A pass by egg age is 0.09–0.12 at 0–2 h, 0.2–0.4 at 2–4 h and 0.45–0.6 at
  6–10 h.
- **No host in reach** binds next and gets worse with age: H is 0.23–0.33 at 0–2 h and
  0.07–0.10 at 6–10 h. Bellwings and snails are too small to bear a hatchling
  (`host_bears`, `lib.rs:1765`, needs a host body ≥ 0.23). The test is one tick at one
  dusk.
- **Too little footfall** does not bind: the median footfall is 12, the slot cap
  (`FOOTFALL_SLOTS`, `predation.rs:341`), against thresholds of 2–10.
- **No dusk within viability** is not a gate of its own. It is what turns a 1–2 % chance per
  dusk into a death.

Of the 123 dead eggs in `colony_on`:
- 41 passed every gate at some pre-dusk checkpoint, but the host had moved or the draw failed;
- 38 were clear of adults but had no host;
- 44 had an adult within 4 m at every dusk where their footfall passed.

## 2. What eggs hear today

- **Who counts** (`births.rs:1891-1902`): every lineage on the lanternjaw's prey list, read with
  `h.hunts(f)` alone (`body.rs:2092`). These are littershredder, frondgrazer, capgnawer,
  ripple-snail, bellwing, seedporter and colonist. The juveniles-only and ashore-only limits
  are not applied, so adult grazers and seedporters count, and so do snails in water. The
  Veilhound, loftstrider, other lanternjaws and the anchored colony do not count.
- **Range:** within `footfall_radius_m` 2 m, horizontal and wrapped. Tremor (organic matter ×
  speed / d², `predation.rs:327`) must reach `footfall_tremor_min` 5e-4. A bellwing (organic
  matter 0.067) is heard at 2 m at about 0.03 m/s.
- **Bellwings count.** The only exclusion is the Fly and Glide modes; a perched bellwing that
  is moving counts. Bellwings are 42 % (`colony_on`) and 51 % (`colony_off`) of all live
  heard slots. Then come snails (11–16 %), littershredders (10–12 %), grazers (9 %),
  seedporters (7 %) and capgnawers (6 %).
- **Colonists count** as footfall when on foot and moving within 2 m. They are also hosts: a
  larva can ride any non-lanternjaw body. These runs had none, so this is unmeasured.

## 3. Levers (world-shaped only)

**Budget model.** The births per adult-day are b = L × p_h × p_r:
- L = eggs laid per adult-day: 10.9 (on) and 7.6 (off); 9 is used below;
- p_h = the hatch chance of a laid egg over its dusks (`probe/age_model.py`, with per-age gate
  shares and calibration factor 0.42);
- p_r = recruits per hatchling: 0.61 and 0.58.

The deaths are μ = adult deaths per adult-day: 0.97 (on; 10 Veilhound, 4 aged) and 1.6 (off;
15 Veilhound, 5 aged). Replacement needs p_h ≈ 0.18–0.30. **Ceiling:** the 4 m suppression
by *other* adults falls as e^(−ρ·π·4²). Solving b(ρ) = μ on the 858 m² of land gives
N ≈ 17 × ln(b₀/μ) adults. That assumes random spacing, so it is an upper bound, and adults
clustered at good patches lower it.

Kill rates per lanternjaw-day (free bodies, 24 h):

| | bellwings | snails | capgnawers | all prey |
|---|---|---|---|---|
| `colony_on` | 11.7 | 5.9 | 1.6 | 24 |
| `colony_off` | 25.4 | 8.0 | 2.3 | 41 |

The prey's births per world-day are bellwings about 1,050–1,250, snails about 63 and
capgnawers about 52–58.

| lever (starting value) | p_h laid | b / μ | adults at steady state | bellwing kills / world-day | snail, capgnawer r | colonist danger | sim cost |
|---|---|---|---|---|---|---|---|
| today | 0.04–0.07 | 0.2–0.3 | founding cohort decays to 0–7 | 47–100 | 0.14, 0.08 | none measured | — |
| eggs hear resting, perched or swarming bellwings | +≤ 10 % | unchanged | unchanged, 2–4 | unchanged | unchanged | — | small |
| footfall threshold 2–10 → 1–5, radius 2 → 3 m | +≤ 10 % | unchanged | unchanged | unchanged | unchanged | — | nil |
| viability 7.3 → 14.6 h, `egg_upkeep_per_s` 8.2e-6 → 3.5e-6 | 0.11–0.17 | about 0.6 | slower decline, 3–6 | about 60–120 | slight fall | — | egg bank ×2, still < 1 % |
| `hatch_suppress_m` 4 → 1 m | 0.09–0.21 | 0.5–0.7 | 3–6 | about 60–120 | slight fall | — | nil |
| `hatch_suppress_m` off | 0.17–0.37 | 0.95–1.25 | holds or grows slowly; **no density brake left** | about 80–150 | fall | — | nil |
| `parasite_attach_radius_m` 0.75 → 2 m (knob only) | 0.25–0.30 | 0.8–1.65 | on 9, off declines | 100–200 | fall (on) | riders reach colonists 2 m off | nil |
| attach 2 m + viability ×2 | 0.55–0.58 | 1.9–3.2 | 11–20 | 140–500 | snails and capgnawers eaten out | more riders | < 1–2 % |
| **quest 3 m + viability ×2 (recommended)** | 0.66–0.70 | 2.4–3.7 | 14–23 (≈ 10–20 with clustering) | 140–600 | **snails and capgnawers eaten out** unless fixed | more riders; colonist hunts meet more counter-strikes | < 1–2 % |
| lay off the hunting patch (≥ 4 m away, at food) | ≈ founding, 0.46–0.49 | 1.6–2.6 | similar to the row above | similar | similar | eggs near camp carrion | small (a laying walk) |
| fewer young killed (p_r 0.6 → 0.8) | — | ×1.3 | not enough alone | — | — | — | — |

What sits behind the rows:
- **Bellwing hearing, footfall threshold and range:** footfall is saturated, so these do
  nothing. Smaller booms after BW-OUTBREAK will not starve the eggs of footfall either: the
  other lineages still fill about 6–7 slots, against a mean threshold of 6.
- **Sense for the bellwing proposal:** if it is wanted anyway, it would be near-IR rather than
  vibration (perched bellwings hold still). The lure is a near-IR flower mimic, and the egg
  could sense the same reflectance. It is moot for numbers.
- **Viability:** older eggs are clear of the parent but hostless, so viability alone is too
  little. It multiplies any host lever, though, because the extra dusks fall when the parent
  has gone.
- **Suppression radius:** shrinking or dropping it removes the only density-dependent term in
  recruitment, and it changes Wrysk's trigger.
- **Attach radius:** a knob, and the cheapest test. A 2 m attach moves the hatchling 2 m onto
  its host in one tick, a visible pop.
- **Quest:** reuses LJ-HOSTSWITCH (`parasite_switch_radius_m` 3 m, the lanternjaw's tremor
  range, and `parasite_switch_give_up_s` 600 s). An assumed 70 % of quests succeed. This is
  not measured.
- **Lay site:** founding eggs (`FoundingSite::AtFood`, no parent nearby) are the
  only measured analogue. Laying is in §2.13's proposal text ("on the face it stands on").
- **What kills the young:** of 46 hatchlings, 16 died young (Veilhound 9, seedporter 6,
  drowned 1).
- **Colonist danger:** a grown colonist is outside the lanternjaw's size window (`body.rs:2090`),
  so the danger comes from riders on colonists and from counter-strikes when colonists hunt
  lanternjaws. Both scale with N. Neither is measured, because these runs had no colonists.
- **Sim cost:** the egg bank loop is O(eggs × bodies) every tick (`births.rs:1880-1903`). A
  bank of 50–200 eggs against about 1,500 bodies is about 0.1–0.4 ms of a 26 ms tick. The
  16 or so extra bodies are about 1 %.

## 4. Recommendation

**Lever set** (one A/B, both arms, 4 seeds, 24 h, from the same founding):
1. **Questing hatchling.** An egg that passes footfall, the 4 m suppression and the 2/3 draw at
   dusk hatches even with no host in contact. The hatchling walks to the nearest bearing host
   within `parasite_switch_radius_m` (3 m) by the LJ-HOSTSWITCH rule, and takes it on contact.
   With none within `parasite_switch_give_up_s` (600 s), it goes on as a free juvenile
   scavenging carrion, the lineage's one food (`body.rs:2730`). Sense: the tremor it already
   hears footfall with (`senses.tremor_m` 3 m). The real analogues are flea pupae, which
   emerge on host vibration, and glochidia, which clamp on contact. The rule stays a response
   to a sensed host.
2. `egg_viability_median_s` 26,348 → **52,700** (14.6 h median, 7.3–29 h) and
   `egg_upkeep_per_s` 8.2e-6 → **3.5e-6**, so that upkeep (1.47 × `body_min` at lay) runs out
   after viability does, at ln 1.47 / 3.5e-6 ≈ 30 h. This is the §2.13 design's own
   "outlast a prey crash".
3. Unchanged: footfall (threshold 2–10, 2 m), `hatch_suppress_m` 4 m and
   `hatch_chance_per_dusk` 2/3.

**Predicted** (`colony_on` / `colony_off`):
- p_h of laid eggs 0.66 / 0.70 (today 0.044 / 0.071);
- b ≈ 3.6–3.8 per adult-day against μ ≈ 1.0 / 1.6;
- **adults ≈ 10–20 per wide world**, from the 4 m brake, with free juveniles and riders adding
  13–25 % more;
- the ballpark 16–24 is reached where the Veilhounds die out (μ ≈ 0.3–0.4) or at the top of
  the range;
- **bellwing kills 140–600 per world-day**, about 10–55 % of bellwing births;
- egg bank 50–200 eggs.

The check run should first show that the arms differ: laid-egg hatch share above 0.3 by hour
12, and recruits from laid eggs above zero by hour 6.

**Fallback if Wrysk wants a no-code test first:** `fauna.parasite_attach_radius_m=2.0` plus
item 2, both as `set=`. Predicted 11–20 adults, with the visible 2 m attach pop.

**Unchecked:**
- the quest success rate (70 % assumed);
- whether a hostless free hatchling can live on carrion (P1 hatchlings starved, but on
  2026-10-01's numbers);
- clustering against the random-spacing ceiling;
- life after 24 h: the Veilhounds are at 0–1 by then in every seed, so μ later is unknown;
- whether snail and capgnawer kills fall as they get rare;
- everything about colonists;
- food limits on L once bellwings shrink (BW-OUTBREAK).

**Snails and capgnawers:** at 10–20 lanternjaws, the kills of snail young (6–8 per
lanternjaw-day) and capgnawers (1.6–2.3) exceed or match those lineages' births. Both already
fail to recruit on their own: 67 of 155 young snail deaths and 65 of 93 young capgnawer deaths
are old age before adulthood. Their maturation needs fixing in the same pass, or before.

**Design calls for Wrysk** (one at a time):
1. **The questing hatchling.** It changes the parasite rule "with no host, the egg stays
   dormant and tries again at a later dusk". Alternative: the 2 m attach knob.
2. **The hostless hatchling's fate** after its quest: a free scavenger, or death.
3. **Keeping the 4 m adult suppression** as the density brake that sets the ceiling. This
   proposal keeps his trigger as chosen, and he may want it confirmed.
4. **Dropping the report's L1 "eggs hear bellwings"** (`food-web-gaps-2026-10-27/report.md`
   §3 L1): the data show it would not change the numbers.
