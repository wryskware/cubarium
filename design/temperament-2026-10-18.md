---
design_status: proposal
---
# Temperament: personal dials on the rules (2026-10-18, proposal)

Wrysk, 2026-10-18, parking the brains: "maybe we could reinvest towards temperment affecting the
rules choices?" Context and the brain evidence: `design/behaviour-ai-2026-10-11.md` §0 row 11
and the end of §11.7.

On local maxima (Wrysk, 2026-10-18): "if you start from the rules' idea of whats an optimal
strategy, you likely cant get to any other maxima because everywhere nearby is just worse".
Inherited temperament is meant as that wider search, done by the world: individuals spread
wide, scored by survival and young over whole lives. It searches only along the dials it is
given.

Later idea (Wrysk, 2026-10-18): "what if at some point we like made api calls to haiku or sonnet
and asked them what the animal should do? then used that to train a new model. it would be a
really long training run i suspect, but interesting to see if theyd beat us." Parked with the
brains; the cheap first form is the model choosing the rules' intents at decision moments
(the rules still move the body), compared with rules-driven packs on whole lives, before any
model is trained on its answers. Paid API calls need his go when it comes up.

## 0. Calls (one at a time)

| # | Topic | State |
|---|---|---|
| 1 | Where an animal's temperament comes from | **inherited with a small random change** (Wrysk, 2026-10-18: "go with A for temperment"). Young copy their mother's dials (births have one parent) plus a small nudge; founders draw around the species average. Families drift toward what works in their world; on the display world drift shows over weeks. Hatchlings carry the dials on `Clutch` |
| 2 | Which traits | **three shared traits: bold–shy, social–loner, restless–patient** (Wrysk, 2026-10-18: "3 traits is a fine start"). Curiosity folds into the loner end (strays and loners are the same knobs, §1.2). Each species maps the three onto its own rule numbers (§1.2); the lanternjaw's global `hunt.*` knobs are scaled at their read sites |
| 3 | How strong | **clearly visible, extremes about ±40%** (Wrysk, 2026-10-18: "works for me"). Each trait is a score in −1..+1 per animal (0 = today's rules) that scales its species' rule numbers up to ±40% (e.g. a hound's chase give-up 12–28 s around 20; a loftstrider's move-off 5–11 m around 8). My calls, his veto: founders spread over the whole range; a pup's nudge from its mother is about a tenth of the range. Both are knobs |
| 4 | Do age and state shift it | **fixed for life** (Wrysk, 2026-10-18: "yeah A, fixed for life works."). The scores set each animal's baseline; the rules' existing state effects (hunger, wounds, age roaming, sleeping alone, §1.4) work on top. Learning from experience (a kicked animal turns shyer) is a possible later extra, not now |
| 5 | Guard rails | **the ±40% cap plus fresh blood** (Wrysk, 2026-10-18: "sg"). Scores never leave −1..+1; about 1 birth in 10 draws a fresh score instead of copying its mother, so small groups like the pack keep variety. Selection otherwise runs free; if the web breaks, fix the world, not the dials. A switch turns inheritance off (every birth fresh) as a fallback. Knobs: fresh share 0.1, the switch |
| 6 | A pack's single breeder | **one parent for now** (Wrysk, 2026-10-19: "A is fine for now"). Every birth has one parent, so there is no mating and no inbreeding today; the 1 in 10 fresh birth stands in for an outsider. When two-parent mixing comes (each trait from the mother or a mate, plus the nudge; with several packs), Wrysk's constraint: "any way we could not have oedipus incestual lineages in this game?" A mate is never close kin: a breeder pairs only with an outsider (a disperser from another family), as wolves do |
| 7 | Make it visible | **yes, lightly** (Wrysk, 2026-10-20: "yeah lets do B but we dont need to weigh everything on it. its also a dial we can always adjust at some point"). The 2 h checks (§2) found ±40% barely shows. Next: measure what the dials act on (distance from the group, threat distance at flight), one test at about ±80%, and a short clip of a bold and a shy animal side by side; he picks the strength from what he sees. Amplitude stays a knob to revisit, not a gate Clip (`voxel_temperament_capture`, art/gen/runs/temperament-clip-2026-10-20/): a seedporter runs from a Veilhound at 4.5 m bold vs 11 m shy at ±40%, 1.5 vs 14 m at ±80%. **Kept at ±40%** (Wrysk, 2026-10-20: "40% is good. 80% is way too strong") |

## 1. What the rules have today (TEMPER-MAP, 2026-10-18)

Paths are under `crates/cubarium-voxel-fauna/src/`. Knobs are per-founder physiology
(`founders[F].<path>`) unless marked global.

### 1.1 Decision points per species

- **Veilhound** (`tactics.rs:324` `Tactics::VEILHOUND`, `body.rs:1156`):
  - chase start: `pack.tactics.commit_value` (tactics.rs:1334, 2029, 2049), `test_floor`
    (1990, 2014), `test_m` (2313);
  - risk in the hunt value: kicks·`wound_cost`·(1+wound)·(1−`hunger_relief`·hunger)
    (tactics.rs:788, 817);
  - give up: `give_up()` (tactics.rs:943-955: `give_up_wound`, `give_up_spent`,
    `give_up_stall_s`, `give_up_value`) and `pack.chase_give_up_s` (pack.rs:2102);
  - persistence: `commit_s` (tactics.rs:2055, 2151), `shun_s` (pack.rs:1095);
  - after a wound: `lie_up_wound`, `hunt_again_wound` (tactics.rs:962), `retreat_m` (2222);
  - den: `whelp_leave_hunger` (tactics.rs:2077);
  - stand-off: `pack.close_in_m`, `stand_off_reach_fraction` (pack.rs:947, 975).
- **Loftstrider** (`Defence::LOFTSTRIDER`, defend.rs:168):
  - flee: `vigilance.flee_start_m` / `flee_stop_m` (vigil.rs:819, 1420);
  - move off a calm hound: `defence.keep_m` (defend.rs:585-592);
  - guard vs flee: `w_move_off`, `w_guard`, `w_go_to_calf`×`mother_weight`, `threat_m`,
    `guard_m`, `charge_m`, `leash_m` (defend.rs:382-577);
  - watching a resting hound: `vigilance.calm_margin_m`, `calm_s`, `lost_calm_s` (vigil.rs:843-992);
  - social: `herding.comfort_m`, `follow_moving` (herding.rs:187, 237-255);
  - young: `young.follow_m`→`roam_m`, `excursion_per_h`, `excursion_m`, `lost_s` (roam.rs:203-437);
  - sleep: `rest.deep_per_min`, `deep_alone_scale` (sleep.rs:244), `rest_sense` (perception.rs:611).
- **Seedporter:**
  - flee: `flee_start_m`, `refuge_search_m` (vigil.rs:1441);
  - young: `nursing.leash_m` / `follow_m` (nurse.rs:280, 336), `young.excursion_*` (roam.rs:144);
  - exploring trees: `glider.check_search_m`, `check_memory_s`, `fruit_search_m`
    (glider.rs:2019-2328);
  - social: `herding.comfort_m`;
  - roost reserve: `glider.roost_reserve_share` (glider.rs:1793);
  - water: `drop.water_max_m` (jump.rs:108).
- **Lanternjaw:**
  - patrol and ambush knobs are global `hunt.*` (knobs.rs:740): `patch_wait_s`
    (hunt.rs:1027), `patrol_give_up_s` (793, 1048), `patrol_explore` (476), `attack_explore`
    (225);
  - per-founder: `flower_ambush_m` (hunt.rs:1089), `hunter.prey_max_ratio` (predation.rs:146),
    `counter` (step.rs:4520).
- **Frondgrazer:**
  - flee: `flee_start_m` / `flee_stop_m`;
  - scanning: `scan_every_s`, `scan_kin_gain` (vigil.rs:631), `alarm_emission_factor`;
  - hunker vs run: `hunker.enter_m`, `leave_m`, `run_start_m`, `min_condition`
    (vigil.rs:1189-1220);
  - social: `herding.comfort_m`, `pull`, `herd_max` (herding.rs:97);
  - leaving a patch: `give_up_fraction` (forage.rs:158).
- **Bellwing:** `flight.flush_reaction_s`, `flush_s` (flush.rs:169), `nest_search_m`. It has
  no vigilance table.
- **Small species:**
  - littershredder: `freeze_tremor`, `withdraw_tremor`, `freeze_s` (vigil.rs:1503);
  - snails and capgnawer have no fear table.
- **All species:** `rhythm.*` (rhythm.rs:268), `cadence.pause_*` (rhythm.rs:353) and, for most,
  `drop.max_m` / `after_s` (jump.rs).

### 1.2 Candidate shared axes

"+" means the bold, social, restless or curious end.

- **Bold–shy:**
  - Veilhound: +`test_m`, −`commit_value`, +`give_up_wound`, +stall/give-up time, −`wound_cost`,
    +`lie_up_wound` (corrected 2026-10-18: a bold hound lies up later; left unwired, §2);
  - loftstrider: −`flee_start_m`, −`keep_m`, +`w_guard`, −`w_move_off`, +`charge_m`,
    −`calm_margin_m`;
  - prey: −`flee_start_m`; frondgrazer: +`hunker.enter_m`;
  - lanternjaw: +`prey_max_ratio`; bellwing: +`flush_reaction_s`; littershredder: +`freeze_tremor`.
- **Social–loner:** −`herding.comfort_m`, +`pull`, −`young.roam_m` / `excursion_m`,
  −`nursing.leash_m`, `deep_alone_scale` (its sign needs thought), +`scan_kin_gain`; Veilhound:
  −`tactics.follow_m`.
- **Restless–patient:**
  - Veilhound: −`commit_s`, −`give_up_stall_s`;
  - lanternjaw: −`patch_wait_s`, −`patrol_give_up_s`;
  - frondgrazer: +`give_up_fraction`;
  - all: −`cadence.pause_*`, −`rhythm.rest_mean_h`, −`rest.deep_per_min`.
- **Curious–cautious:** +`young.excursion_*`; seedporter +`glider.check_search_m`; lanternjaw
  +`patrol_explore`, `attack_explore`.
- **Fits no axis:**
  - `stand_off_reach_fraction`;
  - `scan_every_s` (vigilance is not shyness);
  - `alarm_emission_factor`;
  - the water and drop physics;
  - `hunger_relief` (already state-driven boldness).

### 1.3 Births and per-body state

- **Births:**
  - Every birth goes through `newborn()` (step.rs:5926-5998).
  - A litter sets `mother` = the parent and joins the parent's pack (step.rs:5737).
  - Hatchlings (step.rs:7096) record no parent. `Clutch` (lib.rs:1794) carries only the lineage.
  - Founders get a synthetic shared mother id (lib.rs:6071).
- **No fathers.** Every birth has one parent, paid from the bearer's reserve. Inheritance can
  only copy the mother. A pack records only `PackRecord.breeder`.
- **Nothing is inherited today.** The only per-body draw at birth is `lifespan_ticks`
  (`draw_lifespan_ticks`, lib.rs:3033, keyed on the id). That is the template for a keyed draw.
  Mass and size don't vary.
- **Home for the dials:** `Animal` (lib.rs:1094-1185). Adding them is a state-layout change:
  - SCHEMA 89→90, and old worlds are refused.
  - Hatchlings need the dial (or a parent id) on `Clutch`, a second layout change.
  - Spread and inheritance knobs are config, with no bump.
- **Overrides fit the rules:** pure functions (`give_up(tac, …)`) and the copy-and-override
  idiom (`Vigilance { flee_start_m: …, ..vg }`, vigil.rs:1189) take a per-body modifier
  without touching config. The global `hunt.*` lanternjaw knobs need scaling at the read site,
  or a move to per-founder.

### 1.4 What already acts like temperament (all driven by age or state)

- **Age:** roaming by age, `roam::progress` (roam.rs:183-205), which sets leash, excursions
  and lost time.
- **Situation:** sleeping lighter alone, `deep_alone_scale` (sleep.rs:244).
- **Hunger:**
  - it shortens calm-down (vigil.rs:426);
  - it lowers a hound's risk, `hunger_relief` (tactics.rs:817);
  - it gates hunkering, `min_condition` (vigil.rs:1208).
- **Memory:**
  - wound memory: lying up (tactics.rs:962), kicker memory (`kick_memory_s`);
  - lanternjaw confidence: `hunt.success_boost` / `success_memory_s` (knobs.rs:862).

## 2. As built (merged d9edf7b3, 2026-10-18)

- `crates/cubarium-voxel-fauna/src/temperament.rs`: `Animal::temperament`, `Clutch::temperament`,
  fauna SCHEMA 90. `effect` is the one place a score becomes a number; `Dials::<table>()`
  overrides at each read site; config tables untouched. Knobs `temperament.{amplitude.*,
  nudge_sd, fresh_share, inherit, scale.*}` per founder.
- A knob two traits move (a hound's `give_up_stall_s`: bold up, restless down) adds the two
  shifts and caps the sum at one amplitude (`Dials::mul2`), so call 3's ±40 % holds per number.
- Left unwired: `lie_up_wound` (its `hunt_again_wound` pair and a raw read at tactics.rs ~988
  would go out of step), `pack.chase_give_up_s` (old path, off under tactics), `test_floor`,
  `deep_alone_scale`, `attack_explore`, and the fits-no-axis knobs.
- **Bellwing young inherit through the larva field** (BW-INHERIT, fauna SCHEMA 91). Each
  larva cohort carries one real mother's scores (`larva::Cohort::mother`), never an average:
  - `lay_eggs` gives a new cohort its layer's scores.
  - When two cohorts merge, the merged one keeps b's mother with chance `b.count / (a.count +
    b.count)`, else a's (`larva::pick_mother`, a weighted reservoir pick keyed on the host, the
    tick and the merge, domain `DOMAIN_LARVA_MOTHER`). The ready pool (`ReadyPool::mother`)
    makes the same pick when a ready cohort joins its remainder.
  - Founding cohorts, and introduced ones given no mother, draw fresh, as founders do.
  - `emerge` hands the cohort's or pool's mother to `newborn`, so `at_birth`'s nudge,
    `fresh_share` and `inherit` apply; siblings from one cohort share a mother.
- Known gaps:
  - Lanternjaw founders are buried eggs, so their hatchlings draw fresh, as founders do; later
    clutches carry the layer's scores.
- Check: `config/lab/specs/temperament-ab.toml` (8 seeds × 2 h, wide terrarium, on vs all
  amplitudes 0), job 1018-235417-temperament-ab-efe9 (pinned f02542fa, before BW-INHERIT).
  Result, 2026-10-19: no measurable difference in 2 h.
  - End populations of every species are within seed noise. Kills by the small hunters
    (lanternjaw 12 vs 9, seedporter 64 vs 70) are within noise too.
  - The per-animal spread in moving share, feeding share and metres per awake minute is the
    same in both arms.
  - The Veilhounds never struck in either arm. They rested full the whole 2 h, gut fullness
    ≥ 0.985, so the pack's hunting is untested at this length.
  - Score against behaviour (36f93249 put the scores and activity shares in life.csv; job
    1019-113919-temperament-traits-b467; `scripts/studies/trait-behaviour-read.py`).
    - Off-arm correlations reach ±0.13 at n ≈ 400–800, beyond the 2/√n mark, because kin
      share both scores and surroundings. So only on-versus-off differences count.
    - Clear of the off arm:
      - restless snails move more (ρ +0.19 vs +0.06 off; metres per awake minute +0.13 vs
        +0.03);
      - social frondgrazers flee less (−0.22 vs −0.04);
      - bold seedporters rest more and feed less (+0.23 / −0.22 vs −0.02 / 0.00, n 83).
    - Everything else is indistinguishable from off: bellwing, littershredder, capgnawer.
      Lanternjaw (n ≈ 35) and loftstrider (16) are too few to tell. The hounds never moved.
    - Bold mostly moves threat responses (flight distances, hunt tactics), which a quiet 2 h
      world barely exercises.
- Everyday measures (TEMPER-VIS 290fc789; job 1020-182106-temperament-vis-3ccc: arms off, on40
  and on80, 8 seeds × 2 h, read 2026-10-21). life.csv now has `kin_m` (mean distance to the
  nearest living kin while awake), `flee_start_m` (mean threat distance at each flight or
  hunker onset) and `flee_onsets`. The ±80% arm is a reference only (call 7 closed at ±40%).
  - Social shows at ±40% in the herding species. Social frondgrazers stay nearer kin (ρ −0.24
    vs −0.08 off; −0.23 at ±80%) and flee less (−0.28 vs 0.00; −0.46 at ±80%). The other
    species show no clear kin-distance effect: most don't herd, and loftstrider (16, one
    family) is too few to tell.
  - Bold doesn't show in flight distance in ordinary life, even at ±80%. Frondgrazer onsets
    (66–76 bodies) average 4.8–5.5 m in every arm, with ρ −0.05 off, −0.04 at ±40%, −0.16 at
    ±80% (n.s.). The configured thresholds are 4 m (flight) and 2.5 m (hunker), so onsets
    mostly fall beyond them, plausibly because the herd bolts together when one bolts.
    Capgnawers and littershredders flee at about 1–1.6 m, from rules the flight-distance dial
    doesn't set. Seedporters had 3–4 onsets in all. The staged clip (34c953d4) shows the dial
    plainly, 4.5 m vs 11 m, because a lone animal watches the hound walk in from afar.
  - Restless is faint at ±40% and clear at ±80% in snails (moving share ρ +0.06 / +0.22 vs
    −0.02 off; metres per awake minute +0.12 / +0.28 vs +0.08). Bellwings and capgnawers move a
    little at ±80% only.
  - Cost: the readout runs 0.11–0.15 ms a tick, against 0.09–0.10 before `kin_m`.
