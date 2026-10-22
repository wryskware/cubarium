# Hand-made colony fixtures (pending ORDERS-BRUSH)

ORDERS-UI-SHELL's tests read these until ORDERS-BRUSH's checkpoint 1 regenerates the real ones in
`../colony_fixtures/` from the Rust types. They are written by hand from the frozen interface in the
orders brief (2026-10-22, "The interface (frozen)"):

- `edit_paint.json`, `edit_paint_seam.json` (a stroke across x = 0), `edit_paint_hunt_click.json`;
- `reply_edit_paint.json` (`EditReply` with `ids`);
- `reply_jobs_at_tree.json`, `reply_jobs_at_animal.json`, `reply_jobs_at_ground.json`;
- `reply_colony.json`: ORDERS-SIM-A's fixture (orders 57 interrupted, 58 impossible, 59 refused,
  60 not delivered) plus `DesignationRow.at`, `NotDeliveredRow.from` / `launched_tick` and
  `ColonyReply.orders`;
- `edit_priority.json`: ORDERS-SIM-A's, copied (that branch isn't merged into main yet).

ORDERS-UI-LIVE switches the tests over (`tests/colony_hud_test.gd`, `FIXTURES`) and deletes this folder.
