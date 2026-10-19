# TEMPERAMENT brief (2026-10-18): three inherited dials on the rules

## Why

Wrysk parked the learned brains (2026-10-18). He wants temperament instead: per-animal traits
that shift the rules' choices, inherited so the world itself selects them.

The design is `design/temperament-2026-10-18.md`. Read all of it:
- §0 holds his five calls, which bind;
- §1 lists the rules' decision points per species, with file:line.

His calls, in short:
1. **Three traits:** bold–shy, social–loner and restless–patient. Each is a score in −1..+1 per
   animal; 0 is today's rules.
2. **Inherited:**
   - A newborn copies its mother's scores plus a small random nudge. Births have one parent.
   - Hatchlings get their layer's scores through the clutch.
   - Founders and arrivals draw fresh scores across the whole range.
3. **Visible:** a score of ±1 shifts each mapped rule number by up to ±40%, the amplitude.
4. **Fixed for life.** The rules' existing state effects (hunger, wounds, age roaming,
   sleeping alone) work on top, unchanged.
5. **Guard rails:**
   - scores are clamped to −1..+1;
   - about 1 birth in 10 draws fresh scores instead of inheriting;
   - a switch turns inheritance off (every birth fresh) as a fallback.

## Deliverable

Branch `temperament` in worktree `.claude/worktrees/temperament`, from main. Seed `target/`
first: `cp -a --reflink=auto /home/wrysk/wryskware/cubarium/target .claude/worktrees/temperament/`
(a real directory, not a symlink to /build). Commit with explicit paths as you go. Never merge,
never push.

1. **State.**
   - `Animal` (crates/cubarium-voxel-fauna/src/lib.rs:1094) gets a small `Temperament` value:
     three scores.
   - `Clutch` (lib.rs:1794) carries the layer's scores for hatchlings.
   - Bump the fauna `SCHEMA` (snapshot.rs:212) by one; old worlds are refused, as the repo
     rule says. Update every `Animal` and `Clutch` literal, including the tests and fixtures.
2. **Draws.** Keyed and deterministic, modelled on `draw_lifespan_ticks` (lib.rs:3033: id plus a
   site/tick salt).
   - **Founders and arrivals** (`introduce_body`, lib.rs:6420, and the founding paths): uniform
     over −1..+1 per trait.
   - **Births** (`newborn()`, step.rs:5926; litters, step.rs:5737; `whelp`, step.rs:5805;
     hatchlings, step.rs:7096):
     - with probability `fresh_share`, a fresh draw;
     - otherwise the mother's score plus a Gaussian nudge of sd `nudge_sd`, clamped to −1..+1.
     - With `inherit = false`, every birth is fresh.
3. **Knobs** (serde, per founder, with registry rows in the same style as the rest):
   - `temperament.amplitude`: one per trait, default 0.4;
   - `temperament.nudge_sd`: default 0.2 (a tenth of the 2-wide range);
   - `temperament.fresh_share`: default 0.1;
   - `temperament.inherit`: default true.
   - Amplitude 0 makes a trait inert, so all three at 0 is today's behaviour exactly. That is
     the A/B's off arm.
   - These are decided behaviour, so they ship on by default.
4. **Mapping.** Wire each trait into each species' rules from the doc's §1.2 table.
   - Pick 3–6 knobs per species per trait where §1.2 lists them, with §1.2's signs. "+" is the
     bold, social or restless end.
   - Make one small pure helper the only place a score turns into a number.
     - A positive quantity gets `base × (1 + amplitude × sign × score)`.
     - A quantity that can be zero or negative (e.g. `commit_value`, `give_up_value`) gets an
       additive offset, `amplitude × sign × score × scale`. `scale` is a per-knob serde knob in
       the knob's own units, with a registry row. If a knob has no sensible scale, leave it
       unwired and say so.
   - Apply it at the read sites with the repo's copy-and-override idiom
     (`Vigilance { flee_start_m: …, ..vg }`, vigil.rs:1189; the pure `give_up(tac, …)` at
     tactics.rs:943). The config tables stay untouched.
   - The lanternjaw's global `hunt.*` knobs are scaled at their read sites.
   - Curiosity knobs (`young.excursion_*`, `glider.check_search_m`, `hunt.patrol_explore`) go
     on the loner end of social–loner, as call 1 says.
   - Species with no fear table get only what §1.2 gives them (rhythm, cadence).
5. **Readout.**
   - The census/vitals log gets one line per lineage: count, then mean and sd of each trait.
     Find where the vitals lines are written (`voxel_census`, vitals).
   - This is a dev log only, never on the display.
6. **A/B spec** `config/lab/specs/temperament-ab.toml`, for the parent to submit:
   - the repo's usual short check: 8 seeds × 2 world-hours with early stop, wide world;
   - main's ecology preset with temperament on, against the same preset with all amplitudes 0;
   - modelled on a recent ecology A/B spec in `config/lab/specs/`; pick one with
     `kind = "ab"` and say which;
   - readouts: populations, loftstrider calves killed, hounds kicked dead, Veilhound diet
     share, and the trait lines at start and end;
   - `priority = -5`, threads at 12 or fewer.

## Tests (the spec; write these, don't weaken them)

- **Founders:** every score is in −1..+1, and a founding of many bodies doesn't give them all
  the same score.
- **Copying and the nudge:**
  - With `nudge_sd = 0` and `fresh_share = 0`, a newborn's scores equal its mother's: for a
    litter pup, and for a hatchling through its clutch.
  - With `nudge_sd > 0`, the newborn's scores stay in −1..+1. A mother at +1 with a large
    nudge never gives a pup above +1.
- **Fresh blood:** with `fresh_share = 1`, or `inherit = false`, newborn scores don't follow
  the mother's. Across many births from a mother at +1, some pups score below 0.
- **Fixed for life:** an animal's scores don't change over many steps, or through a save and
  load round trip.
- **Old saves:** a save at the old schema is refused.
- **The helper:**
  - At score 0, or amplitude 0, the effective number equals the config number for every wired
    knob.
  - For any score in −1..+1, a multiplicative knob stays within `base × (1 ± amplitude)`.
- **Signs, per species, as directions only:**
  - a bold hound's give-up time is longer than a shy one's, and it tests from farther;
  - a bold loftstrider's `keep_m` is shorter than a shy one's;
  - a social animal's herding comfort distance is shorter than a loner's;
  - a restless lanternjaw waits in ambush less than a patient one;
  - plus one sign test for each other wired knob family.
- **Never pin a number:** no test checks a default value, a ratio or an expected population.
  Directions and bounds only.

## Constraints

- Never write "chorister" except as a code identifier (`Founder::Chorister`). Prose, comments,
  commit messages and new file names say Veilhound.
- Heuristics read only senses and the body's own state. The scores are the body's own state.
  Shape situations; never reward behaviour.
- Every number is a serde knob with a registry row. No `unsafe`. cargo at `-j 8` or lower. No
  worktree or target under /tmp. Use FxHash or dense arrays on the sim path if you add maps.
- **No tool call over 5 minutes, ever.**
  - Wrap builds and tests in `timeout 270`.
  - If the full fauna test run doesn't fit, run the crate's tests in filtered groups. Name what
    you couldn't run, and the parent runs it through labd.
  - Never wait, poll, sleep-loop or Monitor. Don't submit lab jobs.
- The ecology thread is building the tree-guard colony on branch `colony`, which also touches
  fauna and may bump SCHEMA. Base on main. Don't touch colony code. Note any file you expect to
  conflict with it.
- Commit trailers:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_01BCL2219aartFBspT73Nfbh`.

## Decision authority

**Yours:**
- which knobs from §1.2 to wire;
- multiplicative vs additive per knob, and the additive scales;
- the struct, helper and field names;
- the readout format;
- the A/B spec details.

**Not yours:**
- the five calls (traits, inheritance, ±40%, fixed for life, cap + fresh share);
- any other ecology default or preset;
- the display.

## Return (≤40 lines)

- Commit hashes and the file list.
- The wired knobs per species per trait, with sign, kind and file:line.
- Knobs you left unwired, and why.
- Test names with raw pass/fail output, and anything you couldn't run.
- The A/B spec path and what to read from it.
- Expected conflicts with `colony`.
- Anything surprising.
