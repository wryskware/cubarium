WATER-FIELDS uses the minute-90 seed-1 torus for timing and oracle, and the saved-start
library at ages 240 and 720 for the ecology fork. The shared timing harness is staged
unchanged into the base and tip source snapshots; it changes no simulation source.
All builds use nice 19 and two Cargo jobs. Each timing instance uses run-study slot 0
and records every thread's affinity; base/tip/base share one labd task and L3 group.

`run.py timing REPO OUT BASE TIP` measures 30 sim-min per arm after a one-minute
warmup, dry then forced steady rain. `comparison.json` holds wall tick/phase and CPU
rule means; read tip minus base mean against base1/base2 spread. No speedup gate:
Wrysk authorized the walk-distance choice regardless of savings. Each minute must
show movement and pass the existing driver/conservation checks; the steady-rain
condition must hold for every measured tick. One rolling checkpoint per arm is
replaced each minute, outside the timed window.

`run.py oracle REPO OUT BASE TIP` reuses M3's 5-minute census runner. Read
`oracle.json`: water_choice comparisons and differences, finite differing pairs'
summed old-minus-new walk steps, and old-only/new-only choices. Differences are
intended; the exact rows should still have zero differences. Water facts are at
most one second old; film eligibility can wait its own configured two seconds.

After labd's `ab` fork is done, run `read.py ECOLOGY_DIR TIMING_DIR` for thirst
(desiccation) deaths, eggs laid and organic film consumed per snail body-hour,
paired at the last common checkpoint. Read paired signs across seeds and ages;
use `scripts/studies/fork_read.py read ECOLOGY_DIR` for the broader census and
measured noise band. Zero rates are evidence, not a reason to abort. Inspect the
fork identity/liveness verdict and conservation residuals before interpreting rates.
No new rule pays movement or changes food supply. If film stocks grow unchecked,
read the snail's intake as the grazing role's response before tuning rate knobs.

Markers: WATER-FIELDS-TIMING-DONE and WATER-FIELDS-ORACLE-DONE under the command
jobs' run dirs. WATER-FIELDS-ECOLOGY-DONE aliases the ab job's ordinary DONE marker.

`run.py ecology REPO OUT BASE TIP` is the submission launcher. It builds both
pinned voxel_census binaries with two Cargo jobs, then submits a real labd `ab`
with supplied binaries (avoiding the daemon-wide automatic build job count).
`OUT/ecology-job.txt` records the fork job ID; the launcher never waits on it.
The fork uses seeds 1–2, ages 240/720, two simulated hours, and normal staged
liveness. Its out dir is the launcher's sibling `ecology/`.
