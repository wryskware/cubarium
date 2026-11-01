//! DIG-PATH-TESTS: independent checks of DIG-PATH's terrain patch (`Packer::patch_terrain`).
//!
//! Contract (the brief's intent, not the code): a terrain edit the change record lists is
//! patched where it moved, never packed whole; what the GPU holds after the patch equals a full
//! pack of the same world (voxel bricks through the upload, roof columns, porous rows and their
//! pore bytes, the glow's air counts); the pack falls back to a full pack when the switch is off,
//! the world is another one, there is no list since the last pack, or the list holds more than a
//! quarter of the world's 8^3 bricks.
//!
//! Oracles: [`Rig`] (the images as the upload leaves them, held to the old full reference pack
//! every tick); a lit packer with the patch switched off (the full path) beside a lit one with it
//! on; the glow's air counted from scratch off the world's materials ([`Glow::set_terrain`] on a
//! fresh grid); brick and cell counts worked by hand from the edits. Edits are chosen where a
//! plausible wrong patch goes wrong: the ring's seam, a brick border in x and in y, a porous run
//! split and a new one opened, the support under a stand, a dig and its refill between two packs,
//! two far-apart digs, and a list at and just past the quarter.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{CellEdit, World};

/// [`Side::new`] in the lit tier (the glow and its air counts exist only there), the patch
/// switched `patch`.
fn lit_side(c: &Config, patch: bool) -> Side {
    let cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    let params = params_of(&cfg, proj, true);
    let mut packer = Packer::new(&params, None, false, SpeciesFaces::default(), Emission::of(&cfg));
    assert!(packer.light.is_some(), "a lit packer has its light planes");
    packer.terrain_patch = patch;
    Side { packer, planes: Planes::junk(&params), owed: BrickOwed::new(c.width, c.height, c.depth), carried: Carried::default() }
}

/// [`Side::pack`] for a lit side: the test planes hold no sky, canopy or glow image, so those
/// three are not written (the glow is checked through its air counts instead).
fn pack_lit(s: &mut Side, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, hint: Hint<'_>) {
    let c = view.config;
    s.packer.prepare_with(view, flora, fauna, 0.0, hint);
    let mut write = [true; SLOW_PLANES];
    for k in [PLANE_SKY, PLANE_CANOPY, PLANE_GLOW] {
        write[k] = false;
    }
    let mut key = 0;
    let out = s.planes.staging(write, &mut s.owed, &mut s.carried, &mut key);
    s.packer.fill_with(view, c.width, c.height, c.depth, out, hint);
}

fn edit(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// RB-PACK (was each porous run and its pore bytes): each terrain column's pore bytes as the
/// packer holds them, per row range.
fn runs(p: &Packer) -> Vec<Vec<(u32, u32, u8)>> {
    let d = &p.delta;
    d.pore_at.windows(2).map(|w| d.pore_segs[w[0] as usize..w[1] as usize].iter().map(|g| (g.lo, g.hi, g.b)).collect()).collect()
}

/// The glow's air per cell, counted afresh from `world`'s materials.
fn fresh_air(c: &Config, world: &World) -> (Vec<u16>, Vec<u16>) {
    let mut g = Glow::new(c.width, c.height, c.depth);
    g.set_terrain(c, world.view().material);
    let (t, a) = g.air_counts();
    (t.to_vec(), a.to_vec())
}

/// The lit planes the patch keeps, held to the full path and to a count from scratch.
fn same_terrain_state(c: &Config, world: &World, whole: &Packer, patched: &Packer, what: &str) {
    same_texels(whole, patched, what, false);
    assert!(whole.roof == patched.roof, "{what}: the roof table differs from a full pack's");
    assert_eq!(runs(whole), runs(patched), "{what}: the held pore bytes differ from a full pack's");
    let want = fresh_air(c, world);
    for (name, p) in [("full", whole), ("patched", patched)] {
        let l = p.light.as_ref().unwrap();
        let (t, a) = l.glow.air_counts();
        assert!(t == want.0.as_slice() && a == want.1.as_slice(), "{what}: the {name} pack's glow air counts are not the world's");
        for (k, (t, a)) in l.glow_set.grid_air_counts().into_iter().enumerate() {
            assert!(t == want.0.as_slice() && a == want.1.as_slice(), "{what}: the {name} pack's glow grid {k} air counts are not the world's");
        }
    }
}

/// What the edit's pack should have done.
#[derive(Clone, Copy, Debug)]
struct Want {
    patched: bool,
    /// Distinct 8^3 bricks the edits touch, and cells whose material differs from the last pack
    /// (only checked when patched).
    bricks: usize,
    cells: usize,
}

/// Pack `world` once in full, apply `batches` (each one `apply_batch`, one terrain version),
/// pack again, then once more with nothing changed. Three packers see the same world: the [`Rig`]
/// (flat, patch on: the images through the upload against the old full reference pack), a lit
/// packer with the patch on and one with it off. Returns the lit patched packer.
fn dig_and_check(c: &Config, mut world: World, stands: &[(i64, u32, Species, f64)], batches: &[Vec<CellEdit>], want: Want, what: &str) -> Side {
    let plants = flora(&world, stands);
    let beast = grazer(&world, 20, 1);
    let mut rig = Rig::new(c);
    let (mut lit, mut whole) = (lit_side(c, true), lit_side(c, false));
    rig.tick(&world, &plants, &beast, &format!("{what}: before"));
    pack_lit(&mut lit, &world.view(), plants.view(), beast.view(), Hint::default());
    pack_lit(&mut whole, &world.view(), plants.view(), beast.view(), Hint::default());
    let before = world.view().terrain_version;
    for b in batches {
        world.apply_batch(b);
    }
    assert!(world.view().terrain_version > before, "{what}: the fixture's edits moved no terrain version");
    rig.tick(&world, &plants, &beast, &format!("{what}: after the edit (images through the upload)"));
    pack_lit(&mut lit, &world.view(), plants.view(), beast.view(), Hint::default());
    pack_lit(&mut whole, &world.view(), plants.view(), beast.view(), Hint::default());
    for (name, t) in [("flat", rig.packer.last_terrain), ("lit", lit.packer.last_terrain)] {
        assert!(t.moved, "{what}: the {name} pack did not see the terrain move");
        assert_eq!(t.patched, want.patched, "{what}: the {name} pack patched = {}, wanted {} ({t:?})", t.patched, want.patched);
        if want.patched {
            assert_eq!((t.bricks, t.cells), (want.bricks, want.cells), "{what}: the {name} patch's (bricks, changed cells)");
        }
    }
    let w = whole.packer.last_terrain;
    assert!(w.moved && !w.patched, "{what}: with the switch off the edit was not packed in full ({w:?})");
    same_terrain_state(c, &world, &whole.packer, &lit.packer, &format!("{what}: after the edit"));
    // Nothing changed since: no terrain step at all (the patch caught the pack's version up).
    rig.tick(&world, &plants, &beast, &format!("{what}: the pack after"));
    pack_lit(&mut lit, &world.view(), plants.view(), beast.view(), Hint::default());
    pack_lit(&mut whole, &world.view(), plants.view(), beast.view(), Hint::default());
    for (name, t) in [("flat", rig.packer.last_terrain), ("lit", lit.packer.last_terrain)] {
        assert!(!t.moved, "{what}: the {name} pack after the patched one still saw the terrain move ({t:?})");
    }
    same_terrain_state(c, &world, &whole.packer, &lit.packer, &format!("{what}: the pack after"));
    lit
}

// The small world (`config()`: 32 x 14 x 5) has 4 x 2 x 1 bricks of 8^3: a quarter is 2.

/// **A dig either side of the ring's seam is patched, and the volume is a full pack's.** Soil
/// dug at x 31 and x 0 (bricks 3 and 0 of the bottom layer: two, a quarter). Rejects a patch
/// that drops or misplaces the brick across the seam, or a roof/porous rebuild that does not
/// wrap.
#[test]
fn a_dig_across_the_seam_is_patched_and_draws_a_full_pack() {
    let c = config();
    let batches = vec![vec![edit(31, 2, 2, Material::Air), edit(0, 2, 2, Material::Air)]];
    dig_and_check(&c, world(&c), &[], &batches, Want { patched: true, bricks: 2, cells: 2 }, "seam");
}

/// **Cells either side of a brick border, in x and in y, are both patched.** x 7 | 8 (bricks 0
/// and 1); on a fresh world, y 7 | 8 in the hill's column at x 12 (bricks 1 and 5, two
/// batches): the hill's top cell dug and the air above it filled, so the column's roof and
/// solidity both move across the border.
#[test]
fn cells_either_side_of_a_brick_border_are_patched() {
    let c = config();
    let x_border = vec![vec![edit(7, 2, 1, Material::Air), edit(8, 2, 1, Material::Air)]];
    dig_and_check(&c, world(&c), &[], &x_border, Want { patched: true, bricks: 2, cells: 2 }, "x border");
    // The hill at x 8..20 stands y 3..=3+z: at z 4 its top cell is y 7; y 8 is air.
    let y_border = vec![vec![edit(12, 7, 4, Material::Air)], vec![edit(12, 8, 4, Material::Rock)]];
    dig_and_check(&c, world(&c), &[], &y_border, Want { patched: true, bricks: 2, cells: 2 }, "y border");
}

/// **A dig that splits a porous run, and a fill that opens a new one, rebuild those rows as a
/// full pack lays them, pore bytes and all.** Soil at y 2 runs the whole row; digging x 14 at z
/// 0 splits it. Bedrock row y 0 holds no porous run (bedrock has no pore space; rock does);
/// soil set at x 5, z 3 opens one of length 1.
#[test]
fn a_split_porous_run_and_a_new_one_are_laid_as_a_full_pack_lays_them() {
    let c = config();
    let batches = vec![vec![edit(14, 2, 0, Material::Air), edit(5, 0, 3, Material::Soil)]];
    let lit = dig_and_check(&c, world(&c), &[], &batches, Want { patched: true, bricks: 2, cells: 2 }, "porous");
    // Worked by hand: the new run is the one cell (5, 0, 3), world index (0 · 5 + 3) · 32 + 5;
    // the dug cell (14, 2, 0) is index (2 · 5 + 0) · 32 + 14, its row split either side of it.
    // RB-PACK: the packer now holds pore bytes per terrain column (`z · 32 + x`), as the soil's
    // row ranges; restated: the filled bedrock cell's column holds a range at row 0, the dug
    // cell's column none at row 2, and its neighbours along the split row still one.
    let held = runs(&lit.packer);
    let covers = |col: usize, y: u32| held[col].iter().any(|&(lo, hi, _)| (lo..=hi).contains(&y));
    assert!(covers(3 * 32 + 5, 0), "no pore range at the filled bedrock cell");
    assert!(covers(13, 2) && covers(15, 2), "the split row's cells either side lost their pore range");
    assert!(!covers(14, 2), "the dug cell still holds a pore range");
}

/// **The support dug from under a stand flips solidity there, and the pack (stands rebuilt) is a
/// full pack's.** Stands at (1, 1) and on the hill at (12, 3); the soil under each is dug.
#[test]
fn digging_under_a_stand_is_patched_and_draws_a_full_pack() {
    let c = config();
    let stands = [(1, 1, Species::Umbrellafrond, 1.0), (12, 3, Species::Umbrellafrond, 0.6)];
    // (1, 1)'s column tops out at y 2; (12, 3)'s at 3 + 3 = 6.
    let batches = vec![vec![edit(1, 2, 1, Material::Air), edit(12, 6, 3, Material::Air)]];
    dig_and_check(&c, world(&c), &stands, &batches, Want { patched: true, bricks: 2, cells: 2 }, "under stands");
}

/// **A dig and its refill between two packs leave nothing to compose, and still patch.** Two
/// batches (two terrain versions) put (20, 2, 4) back as it was; a third digs (21, 2, 4) and
/// refills it in the same batch (no version at all). The record lists one brick, no cell differs:
/// the pack patches 0 cells, never packs whole. Rejects a patch that takes the record's cells as
/// changed without comparing, and a full pack for an edit that undid itself.
#[test]
fn a_dig_and_its_refill_between_packs_patch_nothing() {
    let c = config();
    let batches = vec![
        vec![edit(20, 2, 4, Material::Air)],
        vec![edit(20, 2, 4, Material::Soil)],
        vec![edit(21, 2, 4, Material::Air), edit(21, 2, 4, Material::Soil)],
    ];
    dig_and_check(&c, world(&c), &[], &batches, Want { patched: true, bricks: 1, cells: 0 }, "dig + refill");
}

/// **Two digs far apart in one batch are two regions: the free camera's core is told two boxes,
/// each over its own dig, never the whole terrain.** Digs at (2, 2, 0) and (20, 2, 4).
#[test]
fn two_far_digs_are_patched_and_handed_to_the_core_as_two_boxes() {
    let c = config();
    let mut world = world(&c);
    let plants = flora(&world, &[]);
    let beast = grazer(&world, 20, 1);
    let mut side = lit_side(&c, true);
    pack_lit(&mut side, &world.view(), plants.view(), beast.view(), Hint::default());
    assert_eq!(side.packer.take_core_terrain(), CoreTerrain::Whole, "the first pack is a full one");
    let cells = [(2u32, 2u32, 0u32), (20, 2, 4)];
    world.apply_batch(&cells.map(|(x, y, z)| edit(i64::from(x), y, z, Material::Air)));
    pack_lit(&mut side, &world.view(), plants.view(), beast.view(), Hint::default());
    assert!(side.packer.last_terrain.patched);
    let CoreTerrain::Boxes(boxes) = side.packer.take_core_terrain() else { panic!("the core was not told boxes for a patched dig") };
    assert_eq!(boxes.len(), 2, "two far digs: {boxes:?}");
    for (x, y, z) in cells {
        let held: Vec<_> = boxes.iter().filter(|b| b.x.contains(&x) && b.y.contains(&y) && b.z.contains(&z)).collect();
        assert_eq!(held.len(), 1, "the dig at ({x}, {y}, {z}) is in {} boxes of {boxes:?}", held.len());
        // Its own brick column, its own row: nowhere near the other dig.
        let b = held[0];
        assert!(b.x.start / 8 == x / 8 && b.x.end <= (x / 8 + 1) * 8 && b.y == (y..y + 1), "the box over ({x}, {y}, {z}) is {b:?}");
    }
    // Taken once: nothing more until the next patch.
    assert_eq!(side.packer.take_core_terrain(), CoreTerrain::Nothing);
}

/// **The quarter threshold: a list of exactly a quarter of the bricks is patched, one more brick
/// packs in full**, both drawing a full pack. A 64-wide world has 8 x 2 x 1 = 16 bricks: digs at x
/// 2, 10, 18, 26 touch 4 (a quarter, not past it); adding x 34 touches 5. Rejects the threshold
/// at `>=` (or anything under a quarter) and a patch past it.
#[test]
fn a_list_at_a_quarter_of_the_bricks_patches_and_one_past_it_packs_whole() {
    let c = Config { width: 64, ..config() };
    let at: Vec<CellEdit> = [2, 10, 18, 26].iter().map(|&x| edit(x, 2, 0, Material::Air)).collect();
    dig_and_check(&c, world(&c), &[], std::slice::from_ref(&at), Want { patched: true, bricks: 4, cells: 4 }, "a quarter");
    let mut past = at;
    past.push(edit(34, 2, 0, Material::Air));
    dig_and_check(&c, world(&c), &[], &[past], Want { patched: false, bricks: 0, cells: 0 }, "past a quarter");
}

/// **Another world at the same terrain version packs in full, never patched from the first
/// world's record.** World A and world B are built alike but for one different dig each (so they
/// stand at the same terrain version); A is packed, then B gets a further dig and is packed by
/// the same packers. B's record since that version lists only its further dig, so a patch would
/// leave A's dig in and B's first one out: the images must be B's full pack.
#[test]
fn another_world_packs_in_full() {
    let c = config();
    let mut a = world(&c);
    a.apply_batch(&[edit(4, 2, 3, Material::Air)]);
    let mut b = world(&c);
    b.apply_batch(&[edit(27, 2, 3, Material::Air)]);
    assert_eq!(a.view().terrain_version, b.view().terrain_version, "the fixture's worlds stand at one version");
    let plants = flora(&a, &[]);
    let beast = grazer(&a, 20, 1);
    let mut rig = Rig::new(&c);
    let mut side = lit_side(&c, true);
    rig.tick(&a, &plants, &beast, "world A");
    pack_lit(&mut side, &a.view(), plants.view(), beast.view(), Hint::default());
    b.apply_batch(&[edit(14, 2, 1, Material::Air)]);
    rig.tick(&b, &plants, &beast, "world B after its further dig");
    pack_lit(&mut side, &b.view(), plants.view(), beast.view(), Hint::default());
    for (name, t) in [("flat", rig.packer.last_terrain), ("lit", side.packer.last_terrain)] {
        assert!(t.moved && !t.patched, "the {name} pack patched another world's terrain ({t:?})");
    }
}

/// **A snapshot pack with no list since the last pack, or a list from another version, packs in
/// full**; with the right list it patches. The hint is the snapshot's (`Mirror::hint`): its
/// terrain, the dirty bricks it carries and the world they are of.
#[test]
fn a_snapshot_without_a_list_since_the_last_pack_packs_in_full() {
    let c = config();
    let mut world = world(&c);
    let plants = flora(&world, &[]);
    let beast = grazer(&world, 20, 1);
    let id = world.view().terrain_cache_key().map(|k| k.0);
    let brick = |x: u32, y: u32, z: u32| cubarium_gpu::voxel::brick_of(c.width, c.height, x, y, z);
    // (hint dirty list: None = no list, Some(true) = from the version last packed, Some(false) =
    // from another version), whether it patches.
    for (list, patched) in [(None, false), (Some(false), false), (Some(true), true)] {
        let mut side = lit_side(&c, true);
        let terrain = Arc::new(world.view().material.to_vec());
        let packed_at = world.view().terrain_version;
        pack_lit(&mut side, &world.view(), plants.view(), beast.view(), Hint { terrain: Some(&terrain), world: id, ..Hint::default() });
        let x = 3 + 9 * u32::from(list.is_some()) + 9 * u32::from(list == Some(true));
        world.apply_batch(&[edit(i64::from(x), 2, 2, Material::Air)]);
        let terrain = Arc::new(world.view().material.to_vec());
        let bricks = [brick(x, 2, 2)];
        let from = if list == Some(true) { packed_at } else { packed_at + 7 };
        let hint = Hint { terrain: Some(&terrain), dirty: list.map(|_| (from, &bricks[..])), world: id, ..Hint::default() };
        pack_lit(&mut side, &world.view(), plants.view(), beast.view(), hint);
        let t = side.packer.last_terrain;
        assert!(t.moved, "{list:?}: the terrain move was not seen");
        assert_eq!(t.patched, patched, "{list:?}: patched {} ({t:?})", t.patched);
        let mut whole = lit_side(&c, false);
        pack_lit(&mut whole, &world.view(), plants.view(), beast.view(), Hint::default());
        same_terrain_state(&c, &world, &whole.packer, &side.packer, &format!("snapshot list {list:?}"));
    }
}

/// **WRAP-RENDER: a dig that straddles both seams of a torus is patched, and the volume is a full
/// pack's** (the z twin of [`a_dig_across_the_seam_is_patched_and_draws_a_full_pack`]). A
/// 32 x 24 x 16 torus has 4 x 3 x 2 bricks of 8^3 (a quarter is 6); soil dug at the four columns
/// round the corner where both seams meet, x 31 | 0 by z 15 | 0, touches the four corner bricks of
/// the bottom layer. Rejects a patch that drops or misplaces a brick across the z seam, a roof or
/// porous rebuild that does not wrap in z, and core boxes that miss a side of it.
#[test]
fn a_dig_across_both_seams_of_a_torus_is_patched_and_draws_a_full_pack() {
    let c = Config { height: 24, depth: 16, topology: cubarium_voxel::config::Topology::Torus, ..config() };
    let corner = [(31i64, 15u32), (0, 15), (31, 0), (0, 0)];
    let batches = vec![corner.iter().map(|&(x, z)| edit(x, 2, z, Material::Air)).collect::<Vec<_>>()];
    dig_and_check(&c, world(&c), &[], &batches, Want { patched: true, bricks: 4, cells: 4 }, "both seams");

    // The core is told each side: every dug cell in exactly one box, inside the world.
    let mut world = world(&c);
    let plants = flora(&world, &[]);
    let beast = grazer(&world, 20, 1);
    let mut side = lit_side(&c, true);
    pack_lit(&mut side, &world.view(), plants.view(), beast.view(), Hint::default());
    let _ = side.packer.take_core_terrain();
    world.apply_batch(&batches[0]);
    pack_lit(&mut side, &world.view(), plants.view(), beast.view(), Hint::default());
    let CoreTerrain::Boxes(boxes) = side.packer.take_core_terrain() else { panic!("the core was not told boxes for a patched dig") };
    for &(x, z) in &corner {
        let (x, z) = (x as u32, z);
        let held = boxes.iter().filter(|b| b.x.contains(&x) && b.y.contains(&2) && b.z.contains(&z)).count();
        assert_eq!(held, 1, "the dig at ({x}, 2, {z}) is in {held} boxes of {boxes:?}");
    }
    assert!(boxes.iter().all(|b| b.z.end <= c.depth && b.x.end <= c.width), "a box past the world: {boxes:?}");
}

// Independent change-only pack contracts; kept under the existing CPU test module.
#[path = "rb_pack.rs"]
mod rb_pack;

// RB-PACK-2: the snapshot's soil copy.
#[path = "rb_pack_2.rs"]
mod rb_pack_2;

// RB-PACK-3: the soil copy with an unfitted journal, and recycled snapshots through
// replacement, relayout and expired history.
#[path = "rb_pack_3.rs"]
mod rb_pack_3;

// RB-PACK-3-STYLES: the change-only pack with plant colour swaps fading.
#[path = "rb_pack_styles.rs"]
mod rb_pack_styles;

// Independently authored colour-swap contracts.
#[path = "rb_pack_styles_contract.rs"]
mod rb_pack_styles_contract;
