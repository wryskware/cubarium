# UI tasks
What the player sees and clicks outside the world itself. Format and rules: design/tasks/README.md.

## Decided, not shipped
- Goal line: one line in a corner showing only the current staged goal, ticked when done and replaced by the
  next; no count or timer. Wrysk 2026-12-07 ("A is fine"). Status: HTML mock-up made (design/ui/round6-goal-line/),
  variant not picked; not built. Detail: design/demo-loop-checklist-2026-12-07.md row 3.

## Planned
- A save whose animals cannot be read loads anyway: land, water, plants and colony kept, animals re-founded from
  a plain summary, colonists by name; no migration code. Wrysk 2026-12-08. Status: handed off, not started.
  Detail: design/handoffs/save-refound-handoff-2026-12-08.md.
- "CubeOS", the colony AI's own system. The drone view gets its own screen (watching only: plates of black with
  pixels of one colour the player chooses, a heading tape, a read-out pinned to the picked animal). A game opens
  on a boot screen where the AI is named and its colour chosen, then a cinematic through the drone that ends on
  the humans arguing. Other screens keep their look but are named as parts of the system, which speaks rarely.
  Wrysk 2026-12-09 and 12-10 (cards listed in the detail). Status: the drone's screen (stage 1) is in the game since 12-10; the boot screen, the cinematic and the names
  wait on Wrysk's go.
  Detail: design/ui/drone-hud-plan-2026-12-09.md.
- The drone's sensor view: in the drone view only, an animal hidden by plants shows in the cyber look on the spot
  that hides it. Wrysk 2026-12-14 (a Veilhound's kill in reeds could not be seen). Status: not started; the look
  choices are not made. Detail: design/handoffs/drone-sensor-view-2026-12-14.md.
- Clicking an animal in the world often fails to pick it ("broken and flakey at best for a long time now").
  Wrysk 2026-12-10, card 20261210-sym9h. Status: fixed on main 12-10 (a held press lost the pick; a quick move then click read
  the previous pixel's pick; 87 of 280 test clicks hit before, 280 of 280 after). Not yet shown on Wrysk's big
  worlds: if clicks still miss there, the next suspects are a pick answer slower than 1 s and a colony tool
  taking the click.
- The regular (orbit) camera feels clunky: "the camera just moves around a lot on its own, outside of the users
  input". Wrysk 2026-12-10, card 20261210-sym9h, who asked for another audit. Status: audited 12-10 (report
  /archive/keep/cubarium/2026-12-10-camera-audit/report.md; measuring script game/tests/camera_audit_log.gd).
  Done on Wrysk's picks: edge scrolling removed; a click only picks, Follow is a button in the animal panel and
  F; the glide after a pan, turn or zoom settles in about 0.2 s. Being built: a loaded world opens where it was
  saved. Still to bring to Wrysk: the pivot moving on wheel and right-drag, the height and zoom limits.
- UI scale setting. Wrysk (noted for later, 2026-12-07). Status: not started. Detail: this entry.
- Click naming: cover plants and ripe bloomcrowns cannot be named by click; between a load and the first frame a
  click still says sky. Status: unverified, not started. Detail: this entry.
