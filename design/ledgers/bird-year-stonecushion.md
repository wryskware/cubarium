# Bird, year visuals, stonecushion (thread cubarium-8f, started 2026-12-05 02:20)
Wrysk moved these three here from the play-fixes thread (12-05). Every decision below is in design/direction.md
(working copy, uncommitted with other threads' entries) in Wrysk's words.
Lessons: After merging, `cargo check --tests` the touched crates (two green branches broke main 12-07); lab specs must not name desktop paths (`lab submit` refuses one-machine jobs; ship inputs with `files`); fauna test binary does not compile inside the
slot limit: run fauna tests as a `lab submit` cargo-test job (spec to copy: /build/scratch/PIGMENT/fauna-tests.json).
Pictures: ChatGPT via a Codex worker generating inline (codex-lane dispatch); never Qwen; no local gen unless asked.
Pictures for Wrysk on a copy of save 'World 6 kept' (512 planned; only main-compatible save 12-07); iterate small first.

## Decided, not shipped (never park these)
- ROCK LOOK + EXPOSED ROCK: merged 7b8eafe73, installed. cap-grain default; [world.exposed_rock] 0 by default, not
  on the new-world screen. Wrysk has not said how it plays. Noted: `lift` brighter at midnight than noon (night light).
- STONECUSHION: branch `rock-trial` (worktree /build/cubarium-worktrees/rock-trial, off `stonecushion`): succulent
  numbers, thin-soil gate, founder_spread, shore fix, indep tests 17/17. Runs /build/scratch/ROCK-TRIAL/world/:
  49 stands at 336 min (23 on rock), still rare. TO DO: hand to the eco-balance owner, remove worktrees
  `rock-trial` + `stonecushion`. FOR WRYSK: founder shade drops every ground cover's founders; bare-rock rain
  film; clumps vs single founders; dormant colour. Velvetpad doubled in the long run (unexamined).
## In flight
- SKY LOOK: round 4 (ChatGPT) /build/scratch/SKY/belt-r4/sky-belt-r4-sheet.png: direction right, A + D + E carry (A+D+E forward; nothing built).
- EXTENSION afd105049 installed (dusk shadows). Bellwing pigment GAIN (10) not re-budgeted. Wrysk has not played most of the year/cloud work. Ask Wrysk: pillow on vesper/wardian/eidolon.
- BELLWING LIFE MERGED c146aad06, INSTALLED (12-07; schema 103, old saves dead; cubarium-a4 told). r3: 16 arrive,
  16 alive days 6/9/12, 5 pairs, 4 fledged. LONG RUN 60 days on eidolon, job 1207-135407-bellwing-long-83a9, has a
  waiter -> /build/scratch/BELLWING-LONG/{DONE,run-summary.txt,new/census.jsonl,new/save} (~9 h). OPEN: 4 male
  free seats (seek_m 64 or shun?); chases 0 / no floater starved (17% claimed); long run on main to see the map
  fill; mother alone drinks ~0.45 of a brood's need (male feeding = fallback); independent test pass for seeking.
  Mine (knobs): brood_needs_male, young grace 1 day, nests not prey, one visit sets fruit, fledglings seek at once.
- LAB JOBS ON ANY MACHINE (Wrysk 12-07, angry: r3 sat queued 5.5 h tied to the desktop): rule added to
  brief-wave-common.md; after every submit check `lab status` for where it landed.
- LANDED BELLWING = FOLDED: merged 537ebbb22, installed. A paused game still finishes a fold; wings "flat like
  paddles" noted, no work asked. MODEL WORK GOES TO ASTRA (Wrysk 12-07).
- LIGHT SHAFTS dropped (branch `light-shafts` kept unmerged). CURTAINS trial (Wrysk 12-07): renderer-worker on
  `cloud-curtains` pictures shown: only read at dusk toward the sun; asked Wrysk: park until cubes land, or retry longer reach.
- CLOUD VOXELS MERGED 765b40d9f (cell 4, near-solid, glow reach 6, reach = haze 1.5 widths; nothing drawn with no
  cloud in view; 152+41 tests green; trees removed). Extension build 1207-105419-app-ext-765b40d9f-1207-1-a4ba has a
  waiter -> `scripts/app-ext-remote.py install runs/app-ext/app-ext-765b40d9f-1207-105419` (not while Godot runs).
  Pictures /build/scratch/CLOUD-VOXELS/r3/cloud-voxels-defaults.png, .mp4. Noon clouds are pale/soft (told Wrysk).
- VIEW-DISTANCE merged to main a968d0fac (12-07): haze 96 m in metres, clouds reach = haze distance, shadows
  uncapped. Clear sky band between lowest clouds and land at the horizon: shown to Wrysk, no answer yet
  (/build/scratch/VIEW-DISTANCE/r3/view-defaults.png). warm_key_independent test sits at its 200 s limit on
  vesper (main 209 s pass, branch miss). Independent tests + voxel-size fix merged b7188cb8a (extension still
  a968d0fac: no change on World 5). BELLWING-TESTS-FIX merged d2a346cd9 (seam-crossing nesting lookups + 6 tests);
  extension rebuild at d2a346cd9 submitted. The 60-day run predates the seam fix.
- DUSK-SHADOWS merged afd105049 (no shadow-sun floor; Wrysk's go via cubarium-35, direction.md 'Shadows at sunset').
  Post tests + ext build afd105049 have a waiter. TODO from the go: soft edges at disc size; traced 128-cell march;
  4K low-sun cost; independent tests (pillar shadow lengthens at 10/5/2 deg, none below horizon).
- BELLWING for Wrysk (one at a time), still open:
  vane film colours (grey-beige at half magenta, mint at full; tips swing out and back); salmon 50:50 mix;
  plume toward camera; wing beat 0.4 s; drawn 23 cm vs 12.5 cm body; sips 0.4-0.7 m from the root beside blocky
  flowers; wall-perched bell turned to the wall?; siphon drawn up when settled. Pigment GAIN not re-budgeted
  for the 12-minute day (see MAIN note).
- YEAR: REAL LIGHT is the default (Wrysk 12-08, night uncompensated, recorded). Branch real-light tip 3281f8c65+params,
  main merged; nextest gpu+cubarium running (cargo-slot); indep tests: test-author in worktree real-light-tests
  (brief /build/scratch/REAL-LIGHT/brief-indep-tests.md). Then merge to main, cargo check --tests, then Neon merges
  main into hdr-output (both use @group(1) in rcore_post.wgsl; HDR off by default; Godot headless tests not run),
  then rebuild + install extension. Still to bring: disc look, default strengths of the two cycles, darkest night.
## Still to bring (one at a time)
Clouds after play (shadow darkness, size, storm contrast); darkest night; stonecushion follow-ups; how the time of year is read; season read-out; what life does with the
year. Then building: the year. SKEWGAZE + RIMLING go to another thread (Wrysk 12-07): not mine; pointers
design/rimling-bird-bellwing-2026-12-03.md, /build/scratch/BIRD/models/slat-throat/, direction.md bird section.
