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
  Wrysk 2026-12-09 and 12-10 (cards listed in the detail). Status: looks picked on mock-ups, nothing built.
  Detail: design/ui/drone-hud-plan-2026-12-09.md.
- Clicking an animal in the world often fails to pick it ("broken and flakey at best for a long time now").
  Wrysk 2026-12-10, card 20261210-sym9h. Status: being diagnosed (branch pick-triage), no cause known yet.
- The regular (orbit) camera feels clunky: "the camera just moves around a lot on its own, outside of the users
  input". Wrysk 2026-12-10, card 20261210-sym9h, who asked for another audit. Status: audit running (branch
  camera-audit); each proposed change goes to Wrysk before it is built.
- UI scale setting. Wrysk (noted for later, 2026-12-07). Status: not started. Detail: this entry.
- Click naming: cover plants and ripe bloomcrowns cannot be named by click; between a load and the first frame a
  click still says sky. Status: unverified, not started. Detail: this entry.
