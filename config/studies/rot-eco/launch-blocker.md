# Launch blocker (2026-10-26)

The brief requires an uninterrupted 16-real-hour-at-1x / 8-game-day A/B, without
mechanism early aborts, with checkpoints for daily analysis, and no production
code changes. The installed harness cannot currently express that combination.

* scripts/studies/ab.py:345–348 hard-codes check_min=3 and keep=3.
* scripts/lab/labkit/kinds/ab.py:132 calls that helper without configurable extra
  census arguments; the daemon imports it when it starts.
* crates/cubarium-voxel-sim/src/staged.rs:237–245 requires check_min>0 and keep>0.
* staged.rs:515–621 fails for awake nonmoving/nonfeeding lineages and zero grazing
  across hungry grazers even without expect= mechanism counters.
* staged.rs:732 caps the check boundary at the run end, so a huge check_min both
  removes intermediate checkpoints and still runs the liveness verdict at the end.
* staged.rs:776–827 returns Failed on that verdict and the census exits early.
* staged.rs:829–839 deletes all but keep snapshots; with daily cadence this loses
  earlier daily maps, whose per-face thresholds and mineral pools census does not save.

No stop rules were added. The unsubmitted spec is a template, not a claim these
requirements work. No daemon state, running task, production code, service, or
other worktree was modified. Merely adding unknown spec fields would be ignored.

A compliant fix needs explicit authorization for an opt-in staging flag that
retains conservation/controller checks but reports quiet biological counters
without failing; script support must pass it and a checkpoint retention count
through lab AB. The parent would then activate the lab-script change before
submission, without assuming authorization to restart labd here.

Budget and reader are prepared in this worktree and linked at the requested
run paths. Reader verification is against existing ECO-HEALTH outputs only.

## Reader verification

`timeout 270 python3 -B scripts/studies/rot-eco/read.py /home/wrysk/wryskware/cubarium/runs/eco-health-2026-10-25/lab-24h --out runs/rot-eco-2026-10-26/reader-proof`
passed: 80 arm/seed/day rows, 80 decoded maps, both arms, four seeds, early checkpoint
and target game days 0–8. Every decoded map matched independently printed census
litter; each Ground blob was fully consumed and stocks checked finite/nonnegative.
Actual map game days are reported separately from nominal targets; no future value
is substituted without its actual time label. Arm means include sample count, SD
and min–max. Zeros, including colonists, are retained.
