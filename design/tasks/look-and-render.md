# Look and render tasks
Light, sky, shadows and how the world is drawn. Format and rules: design/tasks/README.md.

## Decided, not shipped
- Real light is the default, night brightness uncompensated. Wrysk 2026-12-08. Status: built on an unmerged
  branch; renderer test fallout being fixed. Detail: design/weather-and-year.md "How the season shows by day".
- Sunset shadows, rest of the go: soften with distance at the sun disc's drawn size; a traced 128-cell march for
  long low-sun shadows. Wrysk 2026-12-07. Status: the no-floor part merged afd105049; these parts not built.
  Detail: design/weather-and-year.md "The horizon and how far the world is drawn".
- The sky: belt concepts A, D and E carry forward (round 4). Wrysk 2026-12-05. Status: nothing built.
  Detail: design/weather-and-year.md "The night sky".

## Planned
- Build the year: how the time of year shows in the sky, light and life, after Wrysk settles the disc look, the
  two cycles' strengths and the darkest night. Status: planned. Detail: design/weather-and-year.md "The year".
- The bloomcrown with a fruit is broken in the fine model: a big ball on the ground. Wrysk 2026-12-07. Status:
  seen in a film; not checked since the fine-plants merge. Detail: this entry.
- Rerun the default anti-aliasing choice with FXAA, SMAA and FSR. Wrysk (noted for later, 2026-12-07).
  Status: not started. Detail: design/renderer-look.md "Antialiasing and upscaling".
- Renderer follow-ups (still-edge drift under Smooth, far-cover blocks once picked, VRAM-fit tests, others).
  Status: not started unless noted there. Detail: design/render-followups-plan-2026-12-08.md.
- Far plain-tile vines lack the drift. Status: unverified. Detail: this entry.
- Fine glow matches the far model: a ripe fruit's seam glow fades in over the far model's 4 s, and the fine
  glowcap's lip brightness and light pool equal the far one's (measured on the new glowcap). Wrysk 2026-12-08.
  Status: not started.
- Forest-floor litter and wood cover (fallen logs and the like) as models: "something we should think about doing
  soon". Wrysk 2026-12-08. Status: not started; to plan with Wrysk.
- When nectar flowers get detailed models, move the bellwing's sip point onto the flower (today it hovers
  0.4-0.7 m off the root beside block flowers). Wrysk 2026-12-08. Status: waits on detailed flowers.
  Detail: design/bird-art-and-eco-balance-plan-2026-12-08.md "Bird art".

## Parked
- Smooth-mode flicker (animal outlines, ledge edges, terrace crawl). Wrysk 2026-12-03. Until Wrysk raises
  graphics performance or asks. Detail: design/parked-smooth-mode-flicker-2026-12-03.md.
- The Veilhound's fur: round 5 stays; strands and solid masses were both rejected. Wrysk 2026-12-07. Until Wrysk
  raises it. Detail: design/veilhound-fur-parked-2026-12-07.md.
- A Veilhound that lost a face-off keeps walking away for about 2 s after its rival dies (its keep-off record
  still names the dead hound). Wrysk 2026-12-08: leave it. Until Wrysk raises it. Detail: `sees_dead` in
  crates/cubarium-voxel-fauna/src/tactics.rs covers only the hound still facing off.
- Light curtains under clouds (translucent sheets from cloud edges toward their shadows). Wrysk 2026-12-08:
  park them. Until Wrysk raises it. The trial (on the old shader clouds, only read at dusk toward the sun) is
  branch `cloud-curtains`, unmerged; it would need re-hanging from the cloud voxels.
  Pictures: /build/scratch/CLOUD-CURTAINS/curtains-sheet.png.
- Piecewise vaulttree and lanternberry groves, built from fine pieces. Wrysk 2026-12-07. Until Wrysk has decent
  piece models made. Detail: design/parked-piecewise-vaulttree-2026-12-07.md.
