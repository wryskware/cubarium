# Veilhound high-detail model, rig and clips (2026-12-06/08)
Wrysk's words on every round: design/direction.md, "Art and models", the Veilhound entry.

## State (all merged; extension at 2c91842f2 on desktop and vesper)
- MODEL = round 5. Scripts art/gen/tools/veilhound-model/; rounds art/gen/runs/veilhound-model-2026-12-07/.
- RIG: art/gen/tools/veilhound_rig.py (+ VEILHOUND-RIG.md). Game files: assets/fine-rigs/veilhound/{young,old}.
- Every game file lives in assets/ (ASSETS-HOME 28294283f; AGENTS.md rule: the game loads nothing from art/).
- Clips played: rest, walk, run, graze, asleep, upright; lie-down/get-up and rise/settle as leads; howl on the
  sim's regroup call; display during a pack meeting's display phase, howl first (Wrysk: "probably howl first").
- A hound whose rival dies within meet_m ends its meeting at once (DEAD-RIVAL 2c91842f2, tactics.rs sees_dead).
- Captures: art/gen/runs/veilhound-fine-2026-12-06/ (transitions film predates the howl and display work).
- Merge checks at 2c91842f2: suite 8785/8786, ws, release, rtx, water, godot, render 2 pass. Failures, none
  from this thread, all seen on other sessions' suites too:
  - suite: voxel::tests::load_or_create_world_resumes_saved_state... stack overflow (intermittent since 12-07 14:03)
  - render 1: hosted_warm indep blank_start... build thread at nice -4 (lead: ananicy-cpp restarted 11:27)
  - render 3: gpu_hosted_capture settled frame: core build 153 s > the test's 120 s wait
  - render 4: hosted_count across a load: test changed by RENDER-FAST 5fcdcb034 a minute before

## Open with Wrysk (one at a time)
- Yielding hound whose rival dies: walks off 2.25 s, keep-off record names the dead ~58 s (steers nothing); a
  rival dying beyond meet_m still gets the 3 s hold. ASKED whether to fix.
- Howling while displaying: asked about, not asked for (needs a new clip or pose layering).
- Sim body height 0.6 m vs drawn 0.69 m: raise the sim number?
- Veil two lobes (a leaning) vs three (switch in build.py).
- Dark paws do not read at game size. Founders draw young until 0.6 through their remaining span.
- Webpage: the clips may be marketing material (direction.md); nothing made.
- Fur: PARKED, design/veilhound-fur-parked-2026-12-07.md.

## Loose ends
- A resting hound animates, so a still camera keeps redrawing (cost not timed).
- Not tested independently: tint_old's palette padding and the old rig falling back to the young tints.
- /build/scratch/direction-recover/ (backups from the 12-07 direction.md accident): delete once Wrysk has seen it.
