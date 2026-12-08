# Render measurements: shadow map, far cover, TAA/resolve, AA films, 4K updates, lab cures (2026-12-01/02)

Moved out of design/ledgers/colony-game.md (render thread) on 2026-12-08. All the branches named here are
merged (FAR-COVER 4de2dcef1, TAA-FIX d33fecb9f, SHADOW MAP 83522bb56, VRAM-FIT 0ac14d562, VINE-FINE 531357d3c,
RESOLVE-DEFAULT f3f0772e4). Numbers are as measured then; the default render scale has since become 100 %
(Wrysk 12-03, `design/renderer-look.md`, "Antialiasing and upscaling"), and the 67 % figures describe an option, not the default.

## Shadow map (app default, 83522bb56)
Settings > Sun shadows > Map/Traced, config light.sun_shadows, --sun-shadows. Six checks green: suite 7778,
hosted 1597/1597. RTX 3070 4x: 92.6 -> 52.9 ms. Fixed on the way: the first frame after start/load compiled 2
shaders; capture tools could get "no free frame".

## FAR-COVER (4de2dcef1)
One-sample, resolve, image AA, far plant blocks (CoreLook::far_cover) OFF; indexed quads ON; vine depth lookup in
a compact dispatch with posed-animal bounds. 3070 1440p ms (light-split-1440p-vine-depth-2-3070): one sample +
map native 22.43 (floor 21.34) | QUALITY 67 % 16.38 (under 16.67) | quality + far 2 px 14.68.
Far blocks at 2 px: instances 3.54M -> 1.41M; 4.2 % of far pixels differ > 8/255; picks agree 94.7 % far; blocks
do not sway; no independent tests yet (owed if adopted).

## TAA-FIX (d33fecb9f; art/gen/runs/taa-fix-2026-12-01/, orbit-trade.png looked at)
All 6 defects fixed, 24/24 independent tests + water/sway; off = main 0 bytes; reads/px 12.9 -> 6.2.
Trade = more moving sparkle (orbit speck RMS / band / sparkle): native 12.2/.24/17.4 -> 15.3/.28/21.7; quality
11.0/.28/15.6 -> 12.8/.27/18.0; perf band .76 -> .53. With 8 moving history frames: native 13.25/.219/18.82,
quality 11.09/.207/15.60 (4 samples then = 13.71/.325/19.43). A terrain edit restarts all history for a frame.
3070 (light-split-1440p-taa-fix-3070): resolve 0.87 -> 0.72 ms (native), 0.73 quality. At the merged tip
(light-split-1440p-taa-main-3070): one sample + map 22.54 | + resolve native 23.20 | QUALITY 67 % 16.21 |
performance 50 % 13.57 | quality + far 2 px 14.72. gpu_hosted_capture reload test: first-frame wait now 240 s,
not rerun.

## Antialiasing / upscaling (taa-proto lineage; evidence folders under art/gen/runs/, each with index.md)
- RTX 3070 1440p ms: 4 samples 106; one sample + map 22.4; + our resolve native 23.2 (resolve 0.9); OURS quality
  (1707x960) 17.1, performance (1280x720) 14.7; FSR quality 18.9, performance 16.2 (resolve 2.7). Plant vis
  9.8 -> 8.8 -> 8.4 = priced by primitives. Image AA: one sample + map 22.4; + FXAA 22.6; + SMAA 22.9; TAA + SMAA 23.7.
- Moving far orbit, speck RMS / band / sparkle: 4 samples 13.7/0.33/19.4; ours native 12.0/0.24/17.1; ours quality
  10.8/0.27/15.2; ours perf 10.2/0.73/13.9; FSR quality 5.9/0.14/8.0 (BLURS specks; a moving frame looked at);
  one sample + SMAA luma 13.7/0.30/19.6 (= 4 samples, holds still); FXAA 9.8/0.23/13.6. Animals are one-sample
  jaggy under our resolve while the world runs.
- AA-FILMS (art/gen/runs/aa-pick-2026-12-02/: orbit-far.mp4, walk-mid.mp4, still.png, cliffs-map-vs-traced.png,
  index.md; cached map sun; F = a fresh FSR capture): far orbit speck RMS / band / sparkle: A 4 samples
  15.2/.63/21.4 | B SMAA 13.4/.53/18.9 | C ours 2 fr 16.3/.58/22.8 | D ours 8 fr 16.1/.57/22.6 | E ours 67 %
  13.4/.47/19.0 | F FSR 10.1/.43/14.1. Cliffs: map 63.3 vs traced 62.6 luma (the map lifts recesses slightly).
- Branch fsr-spike 6cbe24e39: FSR port (sp-fidelity 0.3.4 vendored with a 6-line naga workaround; bug text
  art/gen/runs/fsr-spike-2026-12-01/naga-bug.md NOT filed). NEVER merge without Wrysk. DLSS on hold (licence).

## RESOLVE-DEFAULT series (merged f3f0772e4)
- RESOLVE-LEVELS (9c45eb6c6..9497cc1fc): fine animal + plant levels were picked by RENDER pixels (46 of 141
  instances a level coarser at 67 %); now by OUTPUT size. Fine faces at mid 697 k -> 932 k (+34 %), nothing at
  far; bench arm `app_default_render_levels` = the old pick. Some dark heads fainter at Smooth (pose time or
  thin-part sampling, unseparated).
- The fit: a sampling change starts the fit afresh (step 0; failures + schedule forgotten); pointless steps are
  skipped both ways (FreeFit::set_sampling / start_afresh / free_resample). Under 4 samples a scale change is no
  change. Untested: world replacement while pipelines warm.
- 3070 1440p at 198ceb806 (runs/render-60-2026-11-30/light-split-1440p-resolve-levels-d{947,139}-3070; the bench
  takes STEP4_LIGHT_DISTANCE, unset = the harness's ~27.8 voxels, NOT the app's 139): FAR 947: app_default 16.08 |
  old level pick 15.94 | Smooth 100 % 22.64 | lit 94.9. APP OPENING 139: app_default 11.66 | old pick 11.08 |
  Smooth 100 % 17.95. So 67 % held 60 at both views (0.59 ms spare at far), 100 % at neither; the level fix
  costs 0.14 / 0.57 ms. Checks at b815fe6e3 all six pass (render 1746/1746); merged main suite 7874/7874.

## 4K world updates (played save, 3840x2160 on the 5090, default 4-sample path then)
Adopts 13-16 world versions/s (the packer encodes 20); camera gap p50 31 ms; 1440p holds 20. Looks like the
frame's cost at 4K.

## Lab cures found on the way
- Godot check cache stale ("undefined symbol", shell passes=0): `cargo clean -p cubarium-godot` in the check tree
  under its lock (verified 12-02 at main 0ac14d562: shell 95, quit, lib 40/40).
- A watchdog abort mid-compile leaves /build/labd/slots/N with an inconsistent libcubarium_gpu rlib ('undefined
  hidden symbol'): under `flock -n -x /build/labd/slots/N.lock` delete that rlib/rmeta, its .fingerprint dir and
  incremental/cubarium_gpu-*.
- Lab gaps reported then: slots lack the fine models; the 5080 lane could not run 14 display-GPU or water tests;
  scripts/lab/layer_b_study.py + packages/plants_4k.py log into the player's folder.
