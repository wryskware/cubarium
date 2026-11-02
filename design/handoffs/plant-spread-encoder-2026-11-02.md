# PLANT-SPREAD: what the stand encoder can read instead of walking every stand

For the session that owns `crates/cubarium/src/voxel/stand_delta.rs` (not edited by PLANT-SPREAD).
Branch `plant-spread`, 2026-11-02.

## What the plant side publishes now

Since PLANT-SPREAD C, a spread plant step (`FloraConfig::plant_slices` > 1) no longer begins the
plants' change list afresh, and it keeps the crown generation. Every tick it closes an **epoch** of
the change list with **splices**: the runs of the stand list it replaced (`cubarium_voxel_flora::Splices`,
each `old..old+old_len` of the list before, `new..new+new_len` after). Every stand outside the
replaced runs is the same stand, unchanged, at its old index shifted by the runs before it. The
slice's own stands are always inside a replaced run (re-read), and so are births, deaths and faces
re-settled over the slice's edge.

A reader keeps a `TouchCursor` (`FloraView::touch_cursor()`) and asks `FloraView::touched_since(cursor)`:

- `None`: the list began afresh (a command, a whole step, the step that also steps the vines, more
  than 24 epochs behind): read everything, as today.
- `Some(t)`: `t.splices` (the epochs since, composed; `None` when no epoch closed), `t.stands`
  (indices **after** the splices whose stocks consumers' takes moved), `t.ground` (sites of takes and
  deposits), `t.faces` (vine face slots), `t.ground_all` (a spread step moved ground anywhere).

Not listed, by design: a stand's `water_m3` (the drink's receipt, settled the tick after) and
clocks only a plant step reads (`fragmented_s`).

## The encoder change (suggested)

`note_stands` compares every stand with `inc.prev` (a whole copy) and `stands()` visits every stand,
each version. With the list:

1. Keep a `TouchCursor` beside `inc.prev`. At a rebuild, `touched_since(cursor)`; on `None` keep
   today's path.
2. On `Some(t)`: move `inc.prev`, `inc.same`, `fast_slot` with `t.splices` (`Splices::apply`, or
   `Splices::dense()` for an old-index → new-index map, `u32::MAX` where replaced). The stands in
   the new runs and `t.stands` are the only ones whose values can differ from `prev`: mark exactly
   those not `same`; every other index is `same` without a compare.
3. The stand loop visits only the not-`same` indices, plus the claimants of the replaced old runs'
   stands (by id from the old `prev`), which may be gone. Keep the exceptions `note_stands` lists
   (a plant beneath reading the plant over it, a fungus its neighbours and the terrain, a glowcap
   the ground; a terrain edit's touch).
4. Take a new cursor after the rebuild.

Expected effect: per version, O(changed stands + replaced runs) instead of O(all stands); on the
grown 512² torus about 1.5–2k stands a tick instead of 71k.
