//! TERRAIN-EDITS (independent tests): the terrain change record and the read copy that
//! follows it.
//!
//! - A dig/build order is one batch: one `terrain_version`, one `solid_version` only when a
//!   cell changed passage class (void, solid or door), one edit per changed cell (first `was`, last `now`), held in
//!   32-column chunk order; a write that keeps the material is no edit.
//! - A reader the ring dropped edits for, one ahead of the log, or a decoded world's reader
//!   asking about history the world never saw, is told `None` (rebuild globally).
//! - The overlapped tick's read copy, brought along cell by cell from the record, reads the
//!   live terrain and sky exactly, and the partial restore still returns all the water.
//!
//! Expected values are hand-worked from the scripted cells (`Config::index`'s documented
//! layout, the documented chunk formula) or come from a fresh world (`World::load` of a
//! save, whose caches start empty), never from the code's own output.

use cubarium_voxel::edit_log::{Edit, TERRAIN_LOG_CAP};
use cubarium_voxel::{CellEdit, Command, Config, Material, WaterLend, World};

/// A dry world, bedrock at row 0 and air above (`World::empty`).
fn dry(width: u32, depth: u32, height: u32) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    })
}

fn ce(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// `(y · depth + z) · width + x`, `x` wrapped: `Config::index`'s documented layout.
fn idx(w: &World, x: i64, y: u32, z: u32) -> u32 {
    let c = w.config();
    ((y * c.depth + z) * c.width) + x.rem_euclid(i64::from(c.width)) as u32
}

fn edits(w: &World, v: u64) -> Option<Vec<Edit>> {
    w.terrain_changes_since(v).map(Iterator::collect)
}

fn flips(w: &World, v: u64) -> Option<Vec<usize>> {
    w.solid_log().since(v).map(Iterator::collect)
}

/// One order, hand-worked: a cell written three ways through two spellings of its `x` (one
/// edit, `was` its first material, `now` its last), a soil → rock swap (an edit, no flip), a
/// rock → rock write and a soil → air → soil round trip (no edit), an out-of-range cell
/// (skipped), and three flips. The edits come in chunk order (`chunk = (z / 32) · ⌈70 / 32⌉
/// + x / 32`), which here differs from plain cell order. Then a swap-only order moves only
/// the terrain version, and an order that changes nothing (or is empty) moves neither.
/// Catches: a version per cell instead of per batch, a solid bump on a swap, a twice-written
/// cell keeping its middle `was` or logged twice, a net no-op logged, edits left in write or
/// cell order, and `Committed` miscounting.
#[test]
fn a_batch_is_one_version_and_one_edit_per_changed_cell() {
    let mut w = dry(70, 40, 4);
    let (b, c, d, f) = ((5, 1, 2), (40, 1, 35), (33, 2, 1), (32, 1, 32));
    w.apply_batch(&[
        ce(b.0, b.1, b.2, Material::Soil),
        ce(c.0, c.1, c.2, Material::Rock),
        ce(d.0, d.1, d.2, Material::Soil),
        ce(f.0, f.1, f.2, Material::Soil),
    ]);
    let (t0, s0) = (w.terrain_version(), w.solid_version());
    let order = [
        ce(-1, 2, 33, Material::Soil), // A, first write: air → soil
        ce(f.0, f.1, f.2, Material::Air), // F: soil → air (flip)
        ce(c.0, c.1, c.2, Material::Rock), // C: rock → rock
        ce(b.0, b.1, b.2, Material::Rock), // B: soil → rock (no flip)
        ce(d.0, d.1, d.2, Material::Air), // D: soil → air ...
        ce(69, 2, 33, Material::Rock), // A again, as x = 69: → rock
        ce(d.0, d.1, d.2, Material::Soil), // D: ... → soil again
        ce(31, 3, 31, Material::Bedrock), // E: air → bedrock (flip)
        ce(0, 4, 0, Material::Soil), // off the top: skipped
        ce(0, 1, 40, Material::Soil), // off the back: skipped
    ];
    let got = w.apply_batch(&order);
    let t1 = t0 + 1;
    assert_eq!(w.terrain_version(), t1, "one terrain version for the whole order");
    assert_eq!(w.solid_version(), s0 + 1, "one solid version: some cell flipped");
    assert_eq!(
        (got.changed, got.flips, got.terrain_version, got.solid_version),
        (4, 3, t1, s0 + 1),
        "Committed: B, E, F, A changed; E, F, A flipped"
    );
    let e = |x, y, z, was, now| Edit { cell: idx(&w, x, y, z), was, now, version: t1 };
    // Chunks: B (5, z 2) → 0, E (31, z 31) → 0, F (32, z 32) → 4, A (69, z 33) → 5. Within
    // chunk 0, B's index 2945 comes before E's 10601. (Cell order would be B, F, A, E.)
    let want = vec![
        e(b.0, b.1, b.2, Material::Soil, Material::Rock),
        e(31, 3, 31, Material::Air, Material::Bedrock),
        e(f.0, f.1, f.2, Material::Soil, Material::Air),
        e(69, 2, 33, Material::Air, Material::Rock),
    ];
    assert_eq!(edits(&w, t0), Some(want), "the order's edits, in chunk order");
    assert_eq!(
        flips(&w, s0).map(|mut v| {
            v.sort_unstable();
            v
        }),
        Some({
            let mut v = vec![
                idx(&w, 31, 3, 31) as usize,
                idx(&w, f.0, f.1, f.2) as usize,
                idx(&w, 69, 2, 33) as usize,
            ];
            v.sort_unstable();
            v
        }),
        "the solidity view lists the three flips and not the swap"
    );

    // Swap only: terrain moves, solidity does not.
    let got = w.apply_batch(&[ce(b.0, b.1, b.2, Material::Soil), ce(c.0, c.1, c.2, Material::Soil)]);
    assert_eq!((w.terrain_version(), w.solid_version()), (t1 + 1, s0 + 1), "a swap-only order");
    assert_eq!((got.changed, got.flips), (2, 0));
    assert_eq!(flips(&w, s0 + 1), Some(vec![]), "no flip since");

    // Nothing changes: no version, no edit.
    for (what, order) in [
        ("same materials", vec![ce(b.0, b.1, b.2, Material::Soil), ce(69, 2, 33, Material::Rock)]),
        ("a round trip", vec![ce(b.0, b.1, b.2, Material::Air), ce(b.0, b.1, b.2, Material::Soil)]),
        ("off the world", vec![ce(3, 9, 0, Material::Rock)]),
        ("empty", vec![]),
    ] {
        let got = w.apply_batch(&order);
        assert_eq!((w.terrain_version(), w.solid_version()), (t1 + 1, s0 + 1), "{what}: no version");
        assert_eq!(got.changed, 0, "{what}: nothing changed");
        assert_eq!(edits(&w, t1 + 1), Some(vec![]), "{what}: no edit");
    }
}

/// The ring's edges, for the material view: `TERRAIN_LOG_CAP` single edits past a version
/// still answer it, one more and it is `None`; one order larger than the ring leaves no
/// version before it answerable but the one it made (and later ones) still are; a flip pushed
/// out by later swaps makes the solidity view refuse versions before it; a version ahead of
/// the world is refused. Catches overflow not detected (a reader handed a partial list and
/// patching from it), the solid view trusting a ring that lost a flip, and an off-by-one at
/// the cap.
#[test]
fn the_record_says_none_when_it_cannot_list_everything() {
    // Cap single edits: one cell toggled soil ↔ rock (no flip), after one flip.
    let mut w = dry(3, 2, 4);
    w.apply(Command::SetMaterial { x: 0, y: 1, z: 0, material: Material::Soil });
    let (t_flip, s_flip) = (w.terrain_version(), w.solid_version());
    for k in 0..TERRAIN_LOG_CAP {
        let m = if k % 2 == 0 { Material::Rock } else { Material::Soil };
        w.apply(Command::SetMaterial { x: 0, y: 1, z: 0, material: m });
    }
    let now = w.terrain_version();
    assert_eq!(now, t_flip + TERRAIN_LOG_CAP as u64, "fixture: one version per write");
    assert_eq!(
        edits(&w, t_flip).map(|e| e.len()),
        Some(TERRAIN_LOG_CAP),
        "exactly the ring's worth since: still whole"
    );
    assert!(edits(&w, t_flip - 1).is_none(), "the flip's batch was dropped: refuse");
    assert!(flips(&w, s_flip - 1).is_none(), "the dropped edit was a flip: the solid view refuses too");
    assert_eq!(flips(&w, s_flip), Some(vec![]), "no flip since the dropped one");
    assert!(edits(&w, now + 1).is_none(), "a version ahead of the world");
    assert_eq!(edits(&w, now), Some(vec![]), "nothing since now");

    // One order bigger than the ring.
    let (wd, dp) = (64u32, 16u32);
    let rows = (TERRAIN_LOG_CAP as u32).div_ceil(wd * dp) + 1;
    let mut w = dry(wd, dp, rows + 2);
    let before = w.terrain_version();
    let mut order = Vec::new();
    for y in 1..=rows {
        for z in 0..dp {
            for x in 0..i64::from(wd) {
                order.push(ce(x, y, z, Material::Soil));
            }
        }
    }
    assert!(order.len() > TERRAIN_LOG_CAP, "fixture: the order outgrows the ring");
    let got = w.apply_batch(&order);
    assert_eq!(got.changed, order.len());
    assert_eq!(w.terrain_version(), before + 1, "still one version");
    assert!(edits(&w, before).is_none(), "an order the ring cannot hold is refused to older readers");
    assert_eq!(edits(&w, before + 1), Some(vec![]), "the version it made answers");
    w.apply_batch(&[ce(5, rows + 1, 3, Material::Rock)]);
    assert_eq!(
        edits(&w, before + 1).map(|e| e.iter().map(|e| e.cell).collect::<Vec<_>>()),
        Some(vec![idx(&w, 5, rows + 1, 3)]),
        "and a later order is listed"
    );
}

/// A decoded world knows nothing of the edits before its save: it lists nothing since its
/// own version and refuses any older one, before and after its first order. Catches a
/// decoded world answering "nothing since" for a version it never held (a reader built on the
/// original would keep stale terrain).
#[test]
fn a_decoded_world_refuses_history_it_never_saw() {
    let mut w = dry(6, 3, 5);
    w.apply_batch(&[ce(1, 1, 1, Material::Soil)]);
    w.apply_batch(&[ce(2, 1, 1, Material::Soil)]);
    let t = w.terrain_version();
    let saved = World::load(&w.save()).expect("round trip");
    assert_eq!(edits(&saved, t - 1), edits(&w, t - 1));
    let mut d = World::load(&cubarium_voxel::snapshot::v29::encode_for_tests(&w)).expect("legacy save");
    assert_eq!(d.terrain_version(), t, "fixture: the save keeps the terrain version");
    assert_eq!(edits(&d, t), Some(vec![]));
    assert!(edits(&d, t - 1).is_none(), "history before the save is not known");
    d.apply_batch(&[ce(3, 2, 2, Material::Rock)]);
    assert_eq!(edits(&d, t).map(|e| e.len()), Some(1), "its own first order is listed");
    assert!(edits(&d, t - 1).is_none(), "and still nothing older");
}

/// A small xorshift: explicit seeds, no thread or clock input.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n
    }
}

const MATS: [Material; 4] = [Material::Air, Material::Soil, Material::Rock, Material::Bedrock];

/// The overlapped tick's read copy across digs and builds between lends: after every lend
/// the copy's materials and solid bits are the live world's, its sky (memo filled at every
/// face the tick before) reads as a fresh world's, and after the restore the live world's
/// water is the copy's, cell for cell. Orders dig wet soil, fill wet air, swap soil ↔ rock,
/// write a cell twice, and cross the ring seam (x 0 / 39) and the chunk border (x 31 / 32);
/// one tick has no order and one an order that changes nothing. Catches the local copy
/// missing an edited cell or its solid bit, the copy's sky memo not brought along (stale
/// faces under or beside a dig), and a partial restore that skips cells the edits changed.
#[test]
fn the_read_copy_follows_digs_and_the_restore_stays_whole() {
    let (wd, dp, ht) = (40u32, 10u32, 9u32);
    let mut live = dry(wd, dp, ht);
    let mut ground = Vec::new();
    for z in 0..dp {
        for x in 0..i64::from(wd) {
            for y in 1..=3 {
                ground.push(ce(x, y, z, Material::Soil));
            }
        }
    }
    live.apply_batch(&ground);
    for (x, z) in [(0, 2), (39, 5), (31, 7), (32, 1), (12, 4)] {
        live.apply(Command::AddWater { x, y: 5, z, volume_m3: 2.0 });
    }
    for _ in 0..4 {
        live.step_with(1);
    }
    let mut copy = live.clone();
    let mut lend = WaterLend::default();
    let mut rng = Rng(0x5EED_0001);
    let xs = [0i64, 39, 31, 32, -1, 40];
    for tick in 0..10u32 {
        let at = format!("tick {tick}");
        copy.take_readable_from(&mut live, &mut lend);
        assert_eq!(copy.terrain_version(), live.terrain_version(), "{at}: terrain version");
        assert!(copy.view().material == live.view().material, "{at}: the copy's materials are the live world's");
        live.restore_water_from(&copy, &mut lend, 1);
        let differ = live.view().free.iter().zip(copy.view().free).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{at}: free water cells that differ after the restore");
        assert!(live.view().soil() == copy.view().soil(), "{at}: pore water");
        // (Decoded after the restore: until then the live world holds the stale water.)
        let fresh = World::load(&live.save()).expect("round trip");
        let (cv, fv) = (copy.view(), fresh.view());
        for y in 0..ht {
            for z in 0..dp {
                for x in 0..i64::from(wd) {
                    assert_eq!(cv.is_solid(x, y, z), fv.is_solid(x, y, z), "{at}: solid bit ({x}, {y}, {z})");
                    if y + 1 < ht {
                        assert_eq!(
                            cv.sky_visibility(x, y, z),
                            fv.sky_visibility(x, y, z),
                            "{at}: the copy's sky at ({x}, {y}, {z})"
                        );
                    }
                }
            }
        }

        live.step_with(1);
        let mut order = Vec::new();
        match tick {
            3 => {}
            6 => order.push(ce(12, 3, 4, live.view().material_at(12, 3, 4))),
            _ => {
                for _ in 0..1 + rng.below(5) {
                    let x = if rng.below(3) == 0 {
                        rng.below(u64::from(wd)) as i64
                    } else {
                        xs[rng.below(xs.len() as u64) as usize]
                    };
                    let (y, z) = (1 + rng.below(u64::from(ht) - 2) as u32, rng.below(u64::from(dp)) as u32);
                    let m = MATS[rng.below(4) as usize];
                    order.push(ce(x, y, z, m));
                    if rng.below(4) == 0 {
                        order.push(ce(x + i64::from(wd), y, z, MATS[rng.below(4) as usize]));
                    }
                }
                // A wet cell dug or filled: the water moves with the edit.
                order.push(ce(0, 3 + tick % 3, 2, if tick % 2 == 0 { Material::Air } else { Material::Rock }));
            }
        }
        live.apply_batch(&order);
    }
    assert!(live.view().free.iter().any(|&f| f > 0.0), "fixture: the world holds free water");
}
