---
design_status: exploration
last_reviewed: 2026-10-28
---

# Run speed: cutting the 8–24 h cost of an ecology iteration (Opus analysis)

Research note, not a decision. This is one of three independent answers to the same brief
(`/home/wrysk/.claude/jobs/56b379dc/tmp/brief-run-speed.md`). Nothing was run for it. Every
number comes from run outputs that were already paid for, and the path is named. Per-tick sim
cost is covered in `design/7_Research/sim-cost-2026-10-27.md` and `sim-voxel-2026-10-27.md`
and is not redone here. This note is about the shape of an iteration: what gets simulated,
for how long, and why.

## Short answer

- **The wall time comes from one habit.** Each arm founds its own world and simulates 12–24 h
  of it in series. The readouts that decided the last checks were visible within 20–60 sim
  minutes. The long tail mostly paid for population counts that two seeds cannot resolve.
- **New evidence: a free A/A pair.** The same code, config and seed ran on the desktop (x86)
  and on EC2 Graviton.
  - The two are byte-identical through minute 23 in all four seeds, and diverge at minute 24.
  - By 8–12 h the animal counts differ by most of the seed-to-seed spread.
  - Several "effects" flagged in the last two readings sit inside that band (§1.4).
- **The large factor is structural:**
  - fork both arms from a library of warm saves (the QUICK-CKPT grown cache already does this
    for colony quicks);
  - read rates and fluxes soon after the fork, against a measured noise band, and stop early;
  - leave generation-scale outcomes to the soak that follows a merge.

  With no per-tick speed-up, that takes **16–22 h per iteration to about 3–4.5 h (5–7×)**.
  Short forks fit on the desktop and eidolon, which takes EC2 approval and spot reclaims off
  the critical path. A dose ladder in one forked batch merges 2–3 iterations in a row into
  one (10–20× per decision).
- **Don't buy speed by lowering study fidelity.** That means water, the plant step and animal
  cadence. Don't use GPU offload either. On an aged wide world, water is already off the
  critical path, and studies have been burned by coarse water before (§2-I).

## 1. What an iteration costs today

### 1.1 Recent ecology checks

| job | seeds × sim h | host | preflight → DONE | runs lost |
|---|---|---|---|---|
| `runs/young-growth-2-2026-10-27/lab` | 2 × 12 | EC2 | 10-27 10:26 → 10-28 02:47 (16.4 h; job id 06:34) | 0, but each run resumed 4× after spot reclaims and s2 ended 3.6 h after s1 |
| `runs/film-budget-2026-10-27/lab` | 2 × 12 | EC2 | 10:26 → 04:28 (18 h) | seed 1 in both arms (2-body loftstrider resting at m126; Veilhounds asleep at m269) |
| `runs/vh-feed-2026-10-26/ec2` | 4 × m1000 | EC2 | 10-27 05:41 → 10-28 03:58 (22.3 h) | 0 |
| `runs/young-growth-2026-10-27/lab` | 2 × 12 | — | 06:19 → aborted 10-28 00:12 | the whole job: two Veilhound movement-check failures. Rerun as young-growth-2 |
| `runs/juv-growth-2026-10-26/lab-ec2` | 2 × 5 | EC2 | 05:46 → 14:42 | seed 1 in both arms (loftstrider resting at m163) |
| `runs/vh-drag-2026-10-26/ec2` | 2 × 8 | EC2 | — | 1 of 4 (loftstrider, m166) |
| bw-outbreak, capgnawer-stage, rot-eco, shredder-food, bw-crowns | 2–4 × 10–20 | desktop, eidolon | — | — |

The median check is 2 seeds × 12 h at 3 threads. The `vh-stay` wide run went to m1440.

### 1.2 Speed per run, by host (same code, config and seed)

The pair is `runs/vh-stay-2026-10-26/wide/full/stay/s1` (desktop, 44852e2f) and
`runs/vh-feed-2026-10-26/ec2/full/stay/s1` (Graviton, 876d2256). The commits differ only in
tests and the 512 config, and both `expanded.toml` files have sha256 df2299d8…. The eidolon
column is eco-health 24h colony_on s1 (10-25 main). Mean ms per tick, from `err.log`
`phases:` lines:

| sim minutes | desktop | EC2 c7g | eidolon |
|---|---:|---:|---:|
| 0–239 | 25.9 | 52.1 | 41.8 |
| 240–479 | 28.5 | 49.7 | 47.8 |
| 480–719 | 30.9 | 51.7 | 52.1 |
| 720–959 | 42.8 | 58.8 | 72.3 |
| 960–1199 | 59.4 | 59.8 | 90.7 |

- **What 12 h costs.** At 3 threads, 12 h of sim is about 6.8 h of wall on the desktop and
  about 12.3 h on Graviton (young-growth-2 main s1 averaged 46.5 ms).
- **The tick grows with world age.** Desktop fauna goes from 12 to 46 ms, the act growth of
  sim-cost §1.
- **Water is hidden late.** Young-growth-2 main s1 at m660–719: tick 52.8 = fauna 36.9 +
  flora 16.0 on the bio leg, with water 19.0 overlapped beside it.

### 1.3 What the readings decided on, and when it was visible

- **young-growth-2.**
  - Juvenile reserve p50 (`vitals.csv`) separated completely by m25: ripple-snail s1, main
    0.007 vs tip 0.259, and capgnawers likewise. It held through m720.
  - The growth result ("about 4 h shorter" for snails) came from a per-body fit of intake `f`
    (`reading.txt`): a rate.
  - Numbers at m720 were within the seed spread. "Adult by m720" missed its band in both arms.
- **film-budget.** `film_organic`, main vs tip, was 13.4 vs 44.5 (s1) and 13.9 vs 37.5 (s2) at
  **m20**, already 3×. The late readout (2.9 vs 32.6 at m720) is main's known run-down, and
  snail maturity was never reached in either arm.
- **vh-stay.** The 24 h result matched the prediction, which was arithmetic on eco-health's
  `life.csv` (`runs/vh-stay-2026-10-26/prediction.md`, `wide/reading-s12.txt`).
- **rot-eco.** It asked for 16 h, "8 game days" (`runs/rot-eco-2026-10-26/budget.md:4-6`), but
  its own steady state is a flux ratio, L = I/(h_rot + h_eat + h_fungus). The slow-rot
  half-life is 1.4 game days (`:37`), so τ ≈ 4 h.

### 1.4 The noise floor, from runs already paid for

**The A/A pair.** `vh-stay/wide/full/stay/s1–s4` (x86) against `vh-feed/ec2/full/stay/s1–s4`
(Graviton), with the same expanded config, seed and thread count. Every state column is
identical through m23 in all four seeds. The first difference is at **m24**, in springturf,
litter and the flora ledgers (which fits a libm difference between platforms), and chaos
grows it from there.

Each cell is mean |relative difference|, shown as **A/A** / **between seeds** (pairs of x86
seeds). There are 4 seeds, 3 at m720.

| stock | m120 | m240 | m480 | m720 |
|---|---|---|---|---|
| ripple-snail | .00 / .08 | .03 / .10 | .11 / .13 | .11 / .38 |
| capgnawer | .05 / .05 | .13 / .08 | .14 / .18 | .15 / .36 |
| littershredder | .03 / .06 | .06 / .09 | .15 / .17 | .19 / .24 |
| frondgrazer | .00 / .07 | .03 / .03 | .07 / .17 | .10 / .12 |
| bellwing | .01 / .10 | .05 / .12 | .22 / .25 | .36 / .39 |
| lanternjaw | .34 / .61 | .09 / .58 | .53 / 1.07 | .19 / 1.03 |
| Veilhound | .00 / .14 | .20 / .09 | .33 / .10 | .39 / .00 |
| vaulttree | .01 / .07 | .02 / .11 | .05 / .23 | .11 / .30 |
| lanternberry | .03 / .08 | .02 / .15 | .13 / .16 | .07 / .20 |
| springturf | .00 / .08 | .00 / .08 | .01 / .07 | .01 / .06 |

(The Veilhound's between-seed figure is small because every seed has the same first litter.)

- **Today's arms are already paired by founding seed.** Their noise at m720 is the A/A column
  at m720, and that noise grows with the time since the arms parted.
- **A fork read 2–4 h after branching** carries roughly the m120–m240 A/A noise, even when the
  world itself is 12 h old. Against today's read at m720, that is (A/A720 ÷ A/A240)² less
  variance: about 13× for snails, 10× for littershredders, 50× for bellwings, 30× for vaulttree,
  12× for lanternberry, and little for capgnawers (1.3×). Fork A/A in an aged world is not yet
  measured (C).
- **Effects read last week sit inside today's band:** film-budget's one-seed flags at m720
  (littershredder −33 %, bellwing +32 %, vaulttree −21 %), and young-growth-2's "lanternjaws
  about doubled" (8/11 vs 6/3), called "the clearest arm effect". With no change at all, the A/A pair shows littershredders 71 vs 46, bellwings 313 vs 217
  and 171 vs 261, Veilhounds 6 vs 2, and lanternjaws 12 vs 10. Two seed pairs read at 12 h
  resolve only effects of about 35–70 % in these counts. Chasing smaller ones costs whole
  iterations.

### 1.5 Lost runs

Four of the seven ecology A/B jobs that ran on 10-26 and 10-27 lost runs to the movement
check, and one lost the whole iteration (§1.1).
- Every failure was on a lineage of 2–7 bodies that was resting or asleep. Most came at a
  check reopened by a resume: `Runner::start` opens the movement window after **any** load
  (`crates/cubarium-voxel-sim/src/staged.rs:712-756`), and spot reclaims add resumes.
- The frozen loftstrider "predates both arms" (young-growth-2 reading): a defect of seed 1's
  world, not of the change.
- Passing checks meanwhile note "littershredder 38/68 bodies frozen (hungry and held still all
  window)" (`young-growth-2/lab/continuation/main/s1/run/status`), and after the first segment
  only the driver and ledger checks run (`staged.rs:32-49`): the "first 3 minutes" gap.

## 2. Strategies

Each strategy gives the factor with its arithmetic, what it loses and how to validate it, the
effort, the risk, and the first step.

### A. Fork both arms from a library of warm saves (paired, with common random numbers)

**What.** A soak of main, per merge batch, keeps checkpoints at set ages (for example m200,
m240, m600 and m720) for 4–8 seeds. An A/B loads one checkpoint into both arms (the main
binary, and the tip binary or tip `set=` lines), runs a 1–3 h window and reads paired
differences.

**Why it fits this code:**
- **Common random numbers come free.**
  - Randomness is keyed by (domain, seed, body id, tick) (`crates/cubarium-voxel/src/keyed.rs:19-31`;
    e.g. `voxel-fauna/src/roam.rs:456`, `rhythm.rs:192`, `sleep.rs:259`), and parallel folds run
    in chunk order (`voxel-sim/src/lib.rs:61-70`). So an A/A fork is byte-identical.
  - The tripwire becomes exact and early: `expect_metric` columns that are still identical a
    few minutes after the fork mean the change does not act. That catches the "arm ran on
    main's config" class of mistake in minutes, not at m20.
- **The pattern exists.** The QUICK-CKPT grown cache (`voxel-sim/src/grown.rs:1-17`) removed
  1.5–2.5 h of growing from each ~2 h colony quick. It is keyed by config content, seed and
  minute, not by commit, because saves by field name "read across most" code changes.
- **The loader exists.** `load=` with `set=` goes over the save's own config
  (`crates/cubarium/examples/voxel_census.rs:60-71`; `Params::over_loaded`,
  `voxel-sim/tests/it/params.rs:204-271`). The `ab` kind already launches `load=` tasks for its
  continuations (`scripts/lab/labkit/kinds/ab.py:114-148`).
- **Policy already asks for it, and names the gap.** WORKING_POLICY.md:319-321 says to branch
  slow-clock edits from a saved world; :184-185 says the launcher has no saved-start library
  yet. That gap is why checks found fresh and run 12 h.
- **A library exists by accident.** eco-health 24h kept 72–74 checkpoints per run, m23–m1440,
  17 MB each, over 8 runs (`runs/eco-health-2026-10-25/lab-24h/continuation/*/s*/run/ckpt/`).

**Factor** (3 threads, desktop and eidolon speeds from §1.2):
- **young-growth-2.**
  - 4 seeds × 2 ages (m240, m720) × 2 arms = 16 runs of 2 h each.
  - The desktop takes 1.1 h from m240 (~28 ms a tick) and 1.7 h from m720 (~43 ms); eidolon
    takes up to ~2.9 h. The 48 threads fit on the desktop and eidolon, with no EC2.
  - **About 3 h of wall against 16.4 h: 5.5×.** Compute is about 80 vCPU-h against about 170
    (four runs of 12.3–15.9 h × 3), with 4× the pairs.
- **film-budget.** Forks from m240 and m720, where main's film has run down to 2.9: **about
  3 h against 18 h, 6×.**
- **vh-feed.**
  - Forks m200 → m500 (5 h of sim; the litter at m218 and the m240/m480 reserve readouts fall
    inside) and m600 → m850 (the second conception window m720–810 and the litter near m820).
  - That is 4 seeds × 2 arms each, about 3–4.5 h on the desktop against 22.3 h: **5×.**
  - The m600 save must come from a main that has VH-STAY, or its pack was built under the old
    rule.
- **At 512².** A 12 h run takes 14–18 h even at 12 threads (58–75 ms a tick, sim-cost §1), so
  forks matter more as the world grows.

**What it loses, and the guards:**
- **The equilibrium of a rate change.** A fork shows "a transient away from the save's state
  first, not the new rate's equilibrium" (`voxel_census.rs:69-71`). This has already burned a
  merge: in 2026-10-05's glowcap-regrowth branch from old-rate saves, the decay was read as
  grazing, and the merged rate left caps at about 7 % of capacity.
  - **Rule:** a fork answers a readout only when the readout's relaxation time τ is under
    about half the window. Otherwise the fork measures rates (B), the prediction projects the
    equilibrium, and the soak confirms it.
  - τ, from the runs above: latches and reserves, minutes; film, hours; litter and dead wood,
    about 4 h; young growth to maturity, 10–20 h; adult numbers and pack persistence, one
    lifespan or more (median 24 h); woody establishment, about one game year (10 h).
- **Founding questions** (placement, the m0–180 boom) still found fresh, as today.
- **World config:** `set=world.…` is refused beside `load=` (`voxel_census.rs:68-69`), so those
  changes found fresh too.
- **A schema bump** refuses old saves, and the library regrows, as `grown.rs` does.
- **The code-default trap.** A tip that changes the code default of a knob the save holds
  would silently run main's value. So the fork tool `set=`s the difference between each
  arm's freshly resolved parameters and the save's config (the ab preflight already writes
  both `expanded.toml` files), and the identity tripwire catches the rest.
- **The library's drift.** Its state comes from an older main. The drift cancels in the paired
  difference, not in absolute levels.
- **Ages are not seeds.** Two ages of one seed are strata of one world, not independent
  replicates.

**Validation.** Replay film-budget and young-growth-2 as forks from the eco-health saves. The
paired effects should match the 12 h readings at matching horizons, in sign and rough size.
After that, the soak for each merge batch is the standing check.

**Effort.** About 2–3 days: a library spec that keeps the chosen ages, with a manifest
(commit, config hash, seed, minute, liveness verdict); an `ab` field `start_library` that
hands `stage_tasks` one shared checkpoint per (arm, seed); the `set=` difference and a
minute 2–5 identity tripwire; a test-author pass.

**Risk.** Medium, from reading a transient as an equilibrium. The τ rule and the soak cover
it.

**First step.** A `lab quick` that loads one eco-health m720 checkpoint with today's main and
steps 1 sim-minute, to show the 10-25 saves still read. If they don't, the first library is a
fresh soak.

### B. Read rates and fluxes, not end counts; project them; stop on a measured band

**What:**
- **Rates.** Read per body-hour and by stage: intake, growth, reserve, hazard by cause, births
  per adult-hour, maturation hazard.
- **Fluxes.** Read inflow and the loss rate by path for each stock. Then L∞ = I/h and
  τ = 1/h, which is rot-eco's own formula and the film probe's produced, respired,
  to-litter and consumed ledger.
- **Projection.** Use the prediction's laws: the young-growth law matches the step code to
  within 2 % in `young_maturation_tests` (`young-growth-2/prediction.md`). Use the webmodel's
  stochastic twin for counts and extinction risk.
- **Stopping.** labd stop rules exist (`scripts/lab/labkit/stops.py`; eco-health's `[[stop]]`).
  Add a band rule: finish a pair once its paired delta has left, or stayed inside, k × the A/A
  band for that readout and horizon.

**Why the rates can be trusted.** They are measured in the full sim, so space, terrain,
bunching and blocked chases are inside them. Only the projection to counts is mean field.
WMSYNC matched 220 of 523 stock checks, and space is its main gap
(`design/7_Research/fidelity-map-2026-10-18.md:442-449`). So the projection predicts the
soak; it never decides.

**Factor.** B is what lets A's window be 1–3 h instead of 12 h, and most of A's factor rests
on it. On its own, for runs that must still found fresh, rot-eco's 16 h (4τ) becomes about
5–6 h (1–1.5τ plus a fitted L∞): about 3×.

**What it loses.** These stay soak questions:
- delayed feedback (lanternjaws responding to longer-lived prey young; a pack ageing out over
  48 h);
- demographic extinction in lineages of 2–7 bodies;
- spatial redistribution over days.

Each reading states its projected generation-scale number, the soak checks it, and the in/out
table each `prediction.md` already has keeps score.

**Effort.** 2–4 days:
- one maintained paired reader in `scripts/studies/`, replacing the per-session scratch
  readers (`eco_read.py` miscounts births across resumes, per young-growth-2 `reading.txt`);
- a per-stage juvenile size column in vitals (`life.csv` has only `peak_size`);
- the band table (C) and the stop rule.

**Risk.** Low to medium.

**First step.** C.

### C. Measure the noise floor once per world; size runs by it

§1.4 is the A/A from founding. A fork needs its own: the same library save at threads 3 and 4.
The overlapped water's folds reassociate across thread counts
(`voxel-sim/examples/ecs_threads_probe.rs:1-6`), a ULP-sized perturbation. Run 4 seeds ×
2 ages × 3 h and take σ_pair per readout and horizon.

The arithmetic uses σ ≈ 1.25 × the mean |diff|, and pairs ≈ (2σ/δ)² for a change δ = 20 %:
- **snails read 4 h after a fork:** σ ≈ .04, so 1 pair;
- **bellwings read 4 h after:** σ ≈ .06, so 1 pair;
- **bellwings read 8 h after:** σ ≈ .28, so about 8 pairs;
- **bellwings read 12 h after, as today:** σ ≈ .45, so about 20 pairs.

**Factor.** Indirect: it prevents the noise-driven iterations of §1.4, and it is B's stop
input. **Effort.** Half a day plus a 3 h job. **Risk.** None. **First step.** That job.

### D. Stop losing runs

**What:**
- **Movement failures become notes, not kills,** in three cases:
  - a lineage of 2 bodies or fewer;
  - the same lineage failing in both arms of a seed at the same check (a defect of the world);
  - a window reopened by a resume after a pass.
- **The driver and ledger checks stay hard.** They catch the load path dropping controllers,
  which froze the 5 h batch (WORKING_POLICY.md:327).
- **A rolling movement window,** 3 minutes in every 60, pages instead of killing. It closes
  the "first 3 minutes" gap.
- **Only saves that passed liveness enter the library (A),** so a defect of one seed shows up
  once, not in every A/B.
- **Preflight fails on resolved keys outside `expect`** unless they are acknowledged.
  young-growth-2 expected 4 keys, changed 22 and passed, and its prediction misjudged which
  lineages moved.
- **Short forks run on owned hosts:** no spot tail.

**Factor.** On 10-26 and 10-27, a quarter to a half of run-hours were lost, plus one whole
~18 h iteration: 1.3–2× in throughput. **Risk.** Medium: a lenient check brings frozen worlds
back. The hard driver checks and the pair hold it, since a frozen arm leaves its twin at
once. **Effort.** 1–2 days (the verdict at `staged.rs:515-621`, the ab preflight).
**First step.** A brief for the verdict change, with a test-author pass.

### E. Put the critical path on the fastest host; size threads per run

- **Host.** On the same world at 3 threads, the desktop is 1.7–2× faster than Graviton, and
  eidolon is about 1.6× slower than the desktop (§1.2). Short forks fit locally.
- **Threads per run** have not been measured on aged worlds.
  - Weak evidence: SCALE-SPIKE's wide world at m60 ran 17.7 ms on 12 threads
    (`.claude/ledgers/scale.md:37`), against ~26 ms at 3 threads on the desktop. That is about
    1.5× for 4× the cores, on different code.
  - The serial lanes cap it: act's glider lane and the id-order apply (sim-cost §1).
- **Factor.** 1.5–2× from the host; 1.3–2× from threads, at 2–3× the core-hours.
- **Loses.** Nothing; threads only reorder float folds.
- **Effort.** Half a day.
- **First step.** One job: an eco-health m720 checkpoint at 3, 6, 8 and 12 threads on one L3
  group, 10 sim-minutes each.

### F. Dose ladders and factorial arms in one forked batch

- **The case.** Young growth took three A/B jobs in a day: juv-growth (5 h), young-growth
  (12 h, aborted) and young-growth-2 (12 h). The snail target needs a ladder anyway: the
  prediction says 8 h needs e 0.3 and floor 0.2.
- **The cost.** Under A, an arm costs about 2 h × 8 pairs × 3 threads ≈ 50 vCPU-h, so a
  4-arm ladder is about 200 vCPU-h in one ~3 h batch.
- **Factor.** 2–3× per decision; 10–20× on a chain, with A.
- **Loses.** Interactions need more pairs, so keep ladders one-dimensional unless the
  prediction says the knobs interact.
- **Effort.** None beyond A. **First step.** Run the next growth check as a ladder.

### G–K. Smaller levers

| lever | factor | why it ranks low | effort, risk |
|---|---|---|---|
| **G. Mean-field screening** (webmodel world day 0.13 s, `design/webmodel/flora.md:28`; the prediction's budget) | removes some runs; unmeasured | Good for skipping runs the budget already answers (young-growth-2's prediction knew the snail can't reach 8 h by the gut alone in the plausible band) and for picking ladder doses. It must never decide alone | none; low |
| **H. Smaller worlds or scenario maps** | ~2× per run | The wide world is already 640×128×96 at 0.125 m (an 80 m ring by 12 m), with lineages of 2 (loftstrider), 3–7 (Veilhound) and 3–12 (lanternjaw). Half a world leaves 1–3 bodies: more extinction noise and more §1.5 failures. Fits plant, film and water questions (WORKING_POLICY.md:341-343), e.g. a lake-only film scenario | configs; animal answers don't transfer |
| **I. Lower fidelity or bigger steps** | ≤1.2× | Water is hidden on aged worlds (§1.2), and coarse study water (`water_every` 20) grew flooded valleys and drowned turf until Wrysk chose full water at ~1.4× the cost (`voxel-sim/src/lib.rs:216-223`). A 4 s plant step halves flora (16 of 53 ms), ~1.18×, but changes growth integration everywhere; the exact propagate fix (sim-cost step 1, the other session's lane) gets part of it. Slower animal decisions change reaction chances in the app's own sim | agreement campaign; high |
| **J. GPU offload** | ~0 on aged worlds | The critical path is branchy per-body rules (act, reflex, senses). Water suits a GPU but is hidden late | weeks; high |
| **K. Skip unread work** | ~1.01× | Vitals cost 0.26 ms of a ~46 ms tick (`young-growth-2/lab/continuation/main/s1/err.log`, `vitals: readout_ms_per_tick`); the colony 0.02 ms (sim-cost §1) | — |

## 3. The example iterations, today and proposed

| iteration | today (preflight → DONE) | proposed (A + B + D, desktop and eidolon) | factor |
|---|---|---|---|
| young-growth-2 | 16.4 h, ~170 vCPU-h, 2 pairs | 16 runs × 2 h from m240 and m720: ~3 h, ~80 vCPU-h, 8 pairs | 5.5× |
| film-budget | 18 h, half the seeds lost | m240 and m720 forks × 4 seeds, 2 h: ~3 h | 6× |
| vh-feed | 22.3 h, ~430 vCPU-h (8 × 17.8 h × 3) | m200→m500 and m600→m850 forks × 4 seeds: ~4–4.5 h, ~190 vCPU-h | 5× |
| young-growth → young-growth-2 as one ladder | two jobs, about a day | one 4-arm batch, ~3 h | ~8× |

- **Adding E** (8–12 threads per run) gives about another 1.3–2×: **7–10× overall.**
- **What stays long:** the 24 h soak per merge batch, 4–8 seeds. On eidolon that is about 29 h
  of wall at its 3-thread speed; EC2 spot also works, since reclaims don't matter there. The
  soak refreshes the library and never blocks an edit (WORKING_POLICY.md:322-323).

## 4. Top 3, in order

1. **The warm-save library and paired forks (A).**
   - 5–7× on wall time alone, about half the compute and 4× the pairs. EC2 approval and spot
     reclaims leave the critical path.
   - *First step:* the `lab quick` load check of an eco-health m720 checkpoint with today's
     binary.
   - *Then:* `start_library` in `scripts/lab/labkit/kinds/ab.py`, and the replay of
     film-budget and young-growth-2 as the go/no-go.
2. **Rates and fluxes against a measured noise band, with band-based stopping (B + C).**
   - This makes a 1–3 h window decisive, projects generation-scale outcomes for the soak to
     confirm, and stops iterations chasing noise.
   - *First step:* the fork A/A job (threads 3 vs 4 from one save, 4 seeds × 2 ages × 3 h).
   - *Then:* the maintained paired reader and the band stop rule.
3. **Stop losing runs (D), and run short forks on the fastest owned host (E).**
   - 1.3–2× from recovered runs and 1.5–2× from host placement, compounding with 1.
   - *First step:* the verdict brief (small lineages, failures in both arms and reopened
     resume windows become notes), and the threads-per-run timing job.

## 5. What I would not do

- **Coarse water, a bigger plant step or slower animal decisions in studies:** ≤1.2× on aged
  worlds, it has burned studies before, and the app runs this same sim.
- **GPU offload:** it speeds up the leg that is already hidden.
- **Compressed "fast-life" configs:** they change food regrowth and hunger against lifespan and
  maturation, so the answers move.
- **Smaller worlds for animal questions** (lineages of 1–3 bodies), **surrogate-only decisions**
  (WMSYNC 220 of 523, no space), and **more seeds of the same 12–24 h runs** (power, not wall
  time).
- **Reading animal counts at 8–24 h from 1–2 seed pairs as effects** (§1.4).

## 6. Measurements that would change this ranking

1. **The fork replay** of film-budget and young-growth-2 against their 12 h readings. If the
   paired effects disagree in sign at matching horizons, A shrinks to readouts with τ ≤ 1 h.
2. **The fork A/A band.** If σ_pair 2 h after a fork from an aged save is already near today's
   12 h noise, pairing gains little. The short window and owned hosts still keep about 4×.
3. **Threads per run on an aged checkpoint.** More than 2× at 12 threads moves E to 2nd.
4. **Library compatibility.** If schema bumps refuse saves weekly, the library needs a cheap
   regrow path, such as one soak per merge batch on EC2 spot.
