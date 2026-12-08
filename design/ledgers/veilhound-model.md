# Veilhound high-detail model and rig (2026-12-06/07)
Wrysk's words on every round: design/direction.md, "Art and models", the Veilhound bullet (committed ce7d243a6).

## State
- MODEL = ROUND 5 (round 3's head on round 4's body). Build scripts: art/gen/tools/veilhound-model/ (README).
  Rounds 1-6 outputs, briefs: art/gen/runs/veilhound-model-2026-12-07/. Concept art: art/gen/runs/veilhound-art-2026-12-06/.
  3D model design goes to Astra xhigh with a measured fit (Wrysk).
- RIG: art/gen/tools/veilhound_rig.py (+ VEILHOUND-RIG.md; Blender round trip works). The game reads
  art/gen/runs/veilhound-rig-2026-12-06/young/rig and old/rig (round 5; TRACKED in git since 12-07, Wrysk: "the poses are fine from the clips to include in the game").
  12 placeholder clips; 62 of 64 bones.
- ENGINE: merged (FINE-DIM cf0b40ad8, veilhound-fine c7459fb3d, veilhound-feet 6607d28b0). FineRig::veilhound()
  on by default; clips by state (asleep, run, walk, graze, upright when alert/hunting, rest); old rig from 0.6
  of lifespan. Merge suite 10,648/10,648 at c7459fb3d.
- IN THE APP: desktop and vesper (~/cubarium) at 496d3138f (12-07). Launchers on both. WAITING on Wrysk's play.
- Captures: art/gen/runs/veilhound-fine-2026-12-06/ (states sheet, walk/upright films, feet sheet).
- All scratch folders and worktrees removed.

## In flight (12-07)
- Rigs are GAME FILES in assets/fine-rigs/ (rule in AGENTS.md: the game loads nothing from art/). ASSETS-HOME
  merged 28294283f; /build/cubarium-tools/slot-mirror.sh mirrors assets/ files over 20 MB (.prev kept).
- VEILHOUND-CLIPS MERGED 8de728be0: transitions (Lead: lie-down/get-up, rise/settle; the bellwing's landing
  shares it), howl on `regroup_howl` (a call stays due while its signal lasts). Film and sheet:
  art/gen/runs/veilhound-fine-2026-12-06/veilhound-fine-transitions.{mp4,-sheet.png} (made BEFORE the howl fix).
- Clips merge suite at 8de728be0: 10,852 of 10,853; the one failure is
  hosted_warm_tests::indep::blank_start_indep_a_world_waiting_on_a_lowered_build... (a build-thread priority
  timing test, hosted_warm_indep_tests.rs:107; not this thread's code, not rerun). The ASSETS-HOME suite on
  vesper (1207-093206-...-ac5f) was still running at 2.9 h; superseded by the clips suite, which includes it.
- Extension at 8de728be0 installed on desktop and vesper.
- VEILHOUND-DISPLAY merged 384c0ce0e, HOWL-FIRST merged a30204864 (Wrysk: "probably howl first i guess"): a
  call with the display is howled first, standing, then the rise and display; a call once reared is dropped.
  Suite on 384c0ce0e: job 1207-132103-VEILHOUND-DISPLAY-merge--0176 (read runs/lab/<job>/summary.txt). No
  full suite on a30204864 (focused runs: 48/48 fine_pose, 39/39 app). Extension at a30204864: desktop job
  1207-134229-app-ext-a30204864-1207-1-ad85, install from runs/app-ext/app-ext-a30204864-1207-134229; vesper
  .deploy-ext.sh launched (DEPLOY_DONE / DEPLOY_FAILED).
- Howling WHILE displaying: asked about, not asked for; needs a new clip or pose layering.
- DEAD-RIVAL MERGED 2c91842f2 (Wrysk: "fix the hound displaying at a dead rival"): the meeting ends at once
  when the rival's remains lie within meet_m (tactics.rs sees_dead); cause was the carcass list being meals
  only (Veilhounds leave their own dead). Merge checks submitted with scripts/merge-checks/submit.py
  (label dead-rival; labd-watch reports each; whole-workspace GPU suites are refused now). Extension at
  2c91842f2: desktop job 1207-164320-app-ext-2c91842f2-1207-1-d191, install from
  runs/app-ext/app-ext-2c91842f2-1207-164320; vesper .deploy-ext.sh launched.
- OPEN for Wrysk (same blind spot, not fixed): a yielder walks off 2.25 s from a rival that died; its keep-off
  record names the dead for ~58 s (steers nothing); a rival dying beyond meet_m still gets the 3 s hold;
  unverified: the survivor's ran_off may name a dead id while the dead hound's memory lingers.
- Webpage: Wrysk says the clips may be marketing material (direction.md, Veilhound entry, 819e78cf9). Nothing made.
- 12-07 accident: design/direction.md emptied by my script, rebuilt from Lore's db (10:39 copy); backups in
  /build/scratch/direction-recover/ (delete once Wrysk has seen the report).

## Unsolved / open with Wrysk (one at a time)
- FUR: parked by Wrysk, not accepted. Round 4 fur "stringy"; round 6 solid masses "didnt help at all". Wanted:
  "thick coat against the body, but floofy at the edges"; the concept art's fur was "decent".
- Sim body height 0.6 m vs drawn 0.69 m (drawn = sim size rule): raise the sim number?
- Veil two lobes (a leaning) vs three (switch in build.py). Head front view never judged on its own.
- Clips' poses accepted by Wrysk for the game (12-07). `display`, `howl` and the one-shot transitions are
  unused by the engine (the sim has no pack-meeting/display state).
- Dark paws do not read at game size. Founders draw young until 0.6 through their remaining span.
- A resting hound animates, so a still camera keeps redrawing (cost not timed). No timings taken at all.
- Not tested independently: tint_old's palette padding and the old rig falling back to the young tints.
