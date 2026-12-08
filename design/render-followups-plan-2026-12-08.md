# Render follow-ups and the colony/render question queue (moved from the colony-game ledger)

Moved out of design/ledgers/colony-game.md on 2026-12-08 so it survives the ledger's pruning. Exploration, not
canon. State as of 2026-12-02..07; the measurements behind it are in
design/handoffs/render-aa-resolve-measurements-2026-12-02.md. Check git log before starting any item: other
threads move the renderer.

## Open renderer follow-ups (not started unless noted)
- STILL-EDGE DRIFT under Smooth: a resolved edge drifts up to ~20 code values over ~10 s after the camera stops
  or a highlight clears; the first jitter cycle's average != the resting value. Suspects: the centred first
  sample; mass in sixteenths with a 1/16 floor. Needs a change to the resolve's sums + independent tests.
- Water wind/rain ease on the wall clock after a pause (no trail; watch).
- VINE-FINE (merged 531357d3c), not blocking: switch-off byte parity not redone after the fit merge; a lasting
  vine-only shortage retries at one dropped frame per rebake; the matrix's Night row is as bright as day; the
  sheet Wrysk saw predates 5,947 changed wall pixels (defect fixes).
- VRAM-FIT (merged 0ac14d562) untested: a real driver OOM; a running world.
- Far-cover blocks: if Wrysk picks a handover size, re-time on the 3070 at current main, write independent
  tests, then make it the default.
- 4K in-app bench: /build/scratch/PLAY-FIXES/bench-template/ (arms.sh root= a tree with the app built; save
  /build/scratch/PLAY-FIXES/save/), default vs one-sample + map + resolve, with a per-phase split of the frame.
  State the card time first (memory: card time is a cost).
- Other follow-ups: torus ortho haze; Collide::Lift tilt moves the orbit pivot; water on the shared render device.
- FIGURE-SUN per-cube switch is OFF (look HELD; tests owed if adopted).
- LATER (Codex): the rules crate without `par` fails to compile.

## Wrysk's earlier answers (recorded in design/archive/direction-2026-12-08.md, earlier uncommitted text there)
FULL 20 Hz REQUIRED; 60 pictures/s REQUIRED, wanted at 1440p on the 3070; exactness may be relaxed (a leaning).
Kept: the 72 MB 5080 shader cache. Render scale 12-02: "yah that scale sounds fine"; then 12-03 the default
became 100 %.

## Question queue for Wrysk (one at a time, in this order, as left on 12-07)
- Far plant blocks on at 2 px? (asked 12-02 19:20; options off / 1.5 / 2 / 3; pictures
  art/gen/runs/far-cover-2-2026-12-01/).
- NEXT: 75/50 % resolution (sheets ready); per-cube animal sun (needs pictures); young hounds up all night (tell).
- Later: the ripe bloomcrown fine model lacks glow/halo; a last-tick death stays whole when paused.
- 0. (low) lanternjaw young: host after the quest gives up? a 2nd food?
- 2. Other animals' far models off-size. 3. Glowcap look. 4. Births / repeat arrivals design pass.
- 5. Building models pick. 6. May I run a merge a worker was refused? 7. Step 4's 7 look Qs (low priority now).
- Colonist model: no Rodin credits without a pick. 111 unmerged branches kept for review.
