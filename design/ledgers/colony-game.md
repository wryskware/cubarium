# Colony game + render: working ledger (pruned 2026-12-08 by LEDGER-SPLIT; untouched since 12-07 17:59)
Merged work is in git log. Measurements (shadow map, far cover, TAA, AA films, resolve, 4K updates) and lab
cures: design/handoffs/render-aa-resolve-measurements-2026-12-02.md. Renderer follow-ups and the question
queue: design/render-followups-plan-2026-12-08.md. UI round 5 picks: design/ui/design-language.md "Layout notes".

## Facts current work depends on
- Tools: /build/cubarium-tools/ (brief-wave-common.md, cargo-slot.sh = `lab quick`, godot-slot.sh, gpu-ok.sh).
  Checks: scripts/merge-checks/submit.py <sha> --name X --only suite,ws,rtx,release[,render,water,godot].
- Godot tests: headless, one at a time; a worktree needs game/fonts + game/bin copied.
- Default render scale is 100 % (light.taa_render_ratio 1.0; Wrysk 12-03: upscaling not on by default); Smooth
  stays the default mode. Fixtures/captures that assumed 67 % must set the ratio. Default camera
  Collide::Clear holds 4 voxels off terrain: a fixture waiting for drawn == asked near terrain never settles;
  pick free_cam::Collide::Lift { margin: 1.0 } or ::Off.
- Never keep big files in the /tmp scratchpad (RAM). ComfyUI: never touch it while it works; count its queue,
  never print it.
- Windows build 9f7a2865 (Wine smoke only).

## Decided, not shipped (never park these)
- corgi.service WRITTEN; the cutover is WRYSK'S: tell them when a batch has merged.
- ORES later (mass conserved; direction.md Colony).
- fsr-spike 6cbe24e39 never merges without Wrysk; DLSS on hold (licence).
- Lanternjaw: the 30-hour probe was cancelled (Wrysk 12-02 "cancel"); branch eco-lj-grow e1a493d4d stays
  UNMERGED (the young-feeding fix later landed another way, 9807b2e53, play-fixes.md). Do not merge it or tune
  lanternjaw numbers unless Wrysk asks. Handoff: design/handoffs/lanternjaw-growth-for-rebalance-2026-12-02.md
  (untracked, another thread's).

## Owed (mine)
- game/tests/sampling_preference*.gd were updated but NOT run headless: run them on the next Godot pass.
- Independent tests: far-cover blocks (if adopted), far-level picks; FIGURE-SUN per-cube switch (if adopted).
- Not re-timed on the 3070 after the vine merge; 4K in-app bench (plan doc).

## Qs for Wrysk (one at a time; order and detail in the plan doc)
- ASKED 12-02 19:20, awaiting: far plant blocks on at 2 px? (off / 1.5 / 2 / 3; art/gen/runs/far-cover-2-2026-12-01/).
- NEXT: 75/50 % resolution (sheets ready); per-cube animal sun (needs pictures); young hounds up all night (tell).
- Building models: no pick yet (3D model design = Astra xhigh). Colonist model: no Rodin credits without a pick.
- 111 unmerged branches kept for review (count from 11-23; `git branch --list` now shows 157 local branches).

## Kept scratch
/build/scratch/FSR-NAGA + FSR-SPIKE (the naga report question). Scratch = /build/scratch/<label>.
