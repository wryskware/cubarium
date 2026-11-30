//! DIG-512-TESTS: independent checks of DIG-512's local pack paths after a patched terrain edit.
//!
//! Contract (the brief's intent, not the code): after a patched edit every incremental structure
//! equals a full rebuild of the same world, and switching each local path off gives the same
//! result. Covered here through the packer: the stands restamped only where the flips reach them
//! (baked models, oracle = the same packer with the terrain patch off, which rebuilds the stands
//! from nothing, packed in lockstep); the weather's column tops patched from the columns the
//! patch names (oracle = a whole read, and the columns worked by hand); the snapshot copier's
//! pore water re-read only in the edited brick columns when the saturated zone stays put, else
//! whole (oracle = the live world packed directly); one dig order at the terrain record's cap
//! (patched) and one cell past it (whole, never a partial patch), both drawing a full pack.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::weather::{column_tops, patch_column_tops};
use cubarium_voxel::edit_log::TERRAIN_LOG_CAP;
use cubarium_voxel::{CellEdit, World};

fn edit(x: i64, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x, y, z, material }
}

/// **A patched dig names every column it changed, and the tops patched in those columns are a
/// whole read's.** On the small world (soil to row 2 outside the hill): digs either side of the
/// seam (x 31 and 0, z 2: top 3 → 2), a fill floating over x 5 (top 3 → 7) and a cell under the
/// top at (2, 1, 1) (unchanged), in one order of two bricks (x 24..32 and 0..8, rows 0..8). The
/// pack is patched, from the version packed to the new one, with exactly those four columns
/// (`x + z · 32`); patching the old tops there gives the hand-worked tops and equals
/// [`column_tops`] of the dug world. Rejects a column list that drops a column (the seam's other
/// side, a column whose top did not move) or a stale `from`.
#[test]
fn a_patched_dig_names_every_column_it_changed_and_the_patched_tops_are_a_whole_reads() {
    let c = config();
    let mut world = world(&c);
    let plants = flora(&world, &[]);
    let beast = grazer(&world, 20, 1);
    let mut side = Side::new(&c, None, false);
    side.pack(&world.view(), plants.view(), beast.view(), Hint::default());
    let (tops0, _) = column_tops(&world.view());
    let v0 = world.view().terrain_version;
    world.apply_batch(&[
        edit(31, 2, 2, Material::Air),
        edit(0, 2, 2, Material::Air),
        edit(5, 6, 0, Material::Rock),
        edit(2, 1, 1, Material::Air),
    ]);
    let v1 = world.view().terrain_version;
    side.pack(&world.view(), plants.view(), beast.view(), Hint::default());
    assert!(side.packer.last_terrain.patched, "fixture: the order is patched ({:?})", side.packer.last_terrain);
    let col = |x: u32, z: u32| z * c.width + x;
    let mut want = vec![col(31, 2), col(0, 2), col(5, 0), col(2, 1)];
    want.sort_unstable();
    let (from, to, mut cols) = side.packer.tops_patch.clone().expect("a patched edit hands the column tops its columns");
    cols.sort_unstable();
    assert_eq!((from, to), (v0, v1), "the patch is from the version packed to the world's");
    assert_eq!(cols, want, "the columns the order changed");
    let mut tops = tops0.clone();
    let after = world.view();
    let floor = patch_column_tops(&after, &mut tops, &cols);
    for (x, z, top) in [(31, 2, 2), (0, 2, 2), (5, 0, 7), (2, 1, 3)] {
        assert_eq!(tops[col(x, z) as usize], top, "the top of ({x}, {z})");
    }
    assert_eq!((tops, floor), column_tops(&after), "patched tops against a whole read");
}

/// Three lockstep packers with the baked models: patched with the stands told of the flips (the
/// product's path), the terrain patch off (a full pack, the stands rebuilt from nothing: the
/// oracle), and the patch on with the stand notice off (`stand_patch`: DIG-PATH's reset).
struct Three {
    told: Side,
    full: Side,
    reset: Side,
}

impl Three {
    fn new(c: &Config) -> Three {
        let lib = models(c);
        let mut full = Side::new(c, Some(lib.clone()), false);
        full.packer.terrain_patch = false;
        let mut reset = Side::new(c, Some(lib.clone()), false);
        reset.packer.stand_patch = false;
        Three { told: Side::new(c, Some(lib), false), full, reset }
    }

    fn pack(&mut self, world: &World, plants: &Flora, beast: &Fauna, what: &str, patched: bool) {
        for s in [&mut self.told, &mut self.full, &mut self.reset] {
            s.pack(&world.view(), plants.view(), beast.view(), Hint::default());
        }
        for (name, s) in [("told", &self.told), ("reset", &self.reset)] {
            assert_eq!(s.packer.last_terrain.patched, patched, "{what}: the {name} pack patched ({:?})", s.packer.last_terrain);
        }
        same_texels(&self.full.packer, &self.told.packer, &format!("{what}: told against the full pack"), false);
        same_texels(&self.full.packer, &self.reset.packer, &format!("{what}: stand notice off against the full pack"), false);
    }
}

/// The stand cells a packer holds, as `(cell, part kind)`.
fn stand_cells(p: &Packer) -> Vec<(u32, std::mem::Discriminant<crate::voxel::stand::Part>)> {
    p.stands.stamped().map(|i| (i, std::mem::discriminant(&p.stands.at_index(i)))).collect()
}

/// **Digs and fills through and under baked-model stands, each patched, pack as a full pack
/// does, with the stand notice on and off.** A frond across the seam's neighbourhood with a
/// cover beside it, a bloomcrown on the hill with a fungus sharing its face (drawn on a
/// neighbouring face), a small frond under the roof slab. Each order stays within two 8³ bricks
/// so it is patched: a shell of rock over the first frond's crown (x −1..=3: both sides of the
/// seam) and dug again; the soil under it dug; a shell over the bloomcrown's crown and dug; the
/// fungus's neighbouring faces built over; single cells beside the third frond. The shells are
/// checked to clip stand cells (so the notice has something to restamp). Rejects a restamp that
/// misses a real model's cells, the seam, a cover's or fungus's moved cells.
#[test]
fn digs_through_baked_model_stands_pack_as_a_full_pack_with_the_stand_notice_on_and_off() {
    let c = config();
    let mut world = world(&c);
    let mut plants = flora(
        &world,
        &[(1, 1, Species::Umbrellafrond, 1.0), (2, 1, Species::Springturf, 1.0), (12, 3, Species::Bloomcrown, 1.0), (25, 2, Species::Umbrellafrond, 0.5)],
    );
    let wood = plants.config().species(Species::Glowcap).wood_max * 0.6;
    assert!(plants.apply(&world, FloraCommand::Seed { x: 12, z: 3, species: Species::Glowcap, wood }), "fixture: the fungus on the bloomcrown's face");
    let beast = grazer(&world, 20, 1);
    let mut three = Three::new(&c);
    three.pack(&world, &plants, &beast, "before", false);

    let shell = |xs: std::ops::RangeInclusive<i64>, ys: std::ops::RangeInclusive<u32>, zs: std::ops::RangeInclusive<u32>, m: Material, world: &World| {
        let v = world.view();
        let mut order = Vec::new();
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    // Only the air: the shell clips what grows there and leaves the ground.
                    let air = !v.material_at(x, y, z).is_solid();
                    if (m.is_solid() && air) || (!m.is_solid() && v.material_at(x, y, z) == Material::Rock) {
                        order.push(edit(x, y, z, m));
                    }
                }
            }
        }
        order
    };
    // Frond at (1, 1): its support is row 2, its anchor row 3. x −1..=3 is bricks 3 and 0.
    let fill = shell(-1..=3, 4..=7, 0..=2, Material::Rock, &world);
    let held = stand_cells(&three.full.packer);
    world.apply_batch(&fill);
    three.pack(&world, &plants, &beast, "a shell over the first frond", true);
    assert_ne!(stand_cells(&three.full.packer), held, "fixture: the shell clips stand cells");
    let dig = shell(-1..=3, 4..=7, 0..=2, Material::Air, &world);
    world.apply_batch(&dig);
    three.pack(&world, &plants, &beast, "the shell dug", true);
    assert_eq!(stand_cells(&three.full.packer), held, "fixture: dug again, the frond is back");
    world.apply_batch(&[edit(1, 2, 1, Material::Air), edit(1, 1, 1, Material::Air)]);
    three.pack(&world, &plants, &beast, "the soil under the frond dug", true);
    world.apply_batch(&[edit(1, 2, 1, Material::Soil)]);
    three.pack(&world, &plants, &beast, "the support put back", true);

    // Bloomcrown at (12, 3): support row 6, anchor 7; x 10..=14 is brick 1, rows 7..=12 bricks 1, 5.
    let held = stand_cells(&three.full.packer);
    let fill = shell(10..=14, 7..=12, 2..=4, Material::Rock, &world);
    world.apply_batch(&fill);
    three.pack(&world, &plants, &beast, "a shell over the bloomcrown", true);
    assert_ne!(stand_cells(&three.full.packer), held, "fixture: the shell clips stand cells");
    let dig = shell(10..=14, 7..=12, 2..=4, Material::Air, &world);
    world.apply_batch(&dig);
    three.pack(&world, &plants, &beast, "the bloomcrown's shell dug", true);
    // The fungus's neighbouring faces (11, 13 at z 3; 12 at z 2 and 4) built over, then dug.
    let around = [(11, 3), (13, 3), (12, 2), (12, 4)];
    world.apply_batch(&around.map(|(x, z)| edit(x, 7, z, Material::Rock)));
    three.pack(&world, &plants, &beast, "the fungus's neighbours built over", true);
    world.apply_batch(&around.map(|(x, z)| edit(x, 7, z, Material::Air)));
    three.pack(&world, &plants, &beast, "the fungus's neighbours dug", true);

    // Single cells beside and over the third frond, one order each.
    for (k, (x, y, z)) in [(24, 4, 2), (26, 5, 2), (25, 6, 1), (25, 8, 3), (23, 3, 2)].into_iter().enumerate() {
        world.apply_batch(&[edit(x, y, z, Material::Rock)]);
        three.pack(&world, &plants, &beast, &format!("cell {k} by the third frond filled"), true);
        world.apply_batch(&[edit(x, y, z, Material::Air)]);
        three.pack(&world, &plants, &beast, &format!("cell {k} by the third frond dug"), true);
    }
}

/// Pack `world` live and through the copier (fill, take in, pack from the mirror's views with its
/// hint, mark packed); returns the hint's owed pore bricks (8³ brick numbers) as the pack saw them
/// (`None` = whole). RB-PACK: was the owed pore ranges of the old sweep.
fn through_copier(live: &mut Side, snapped: &mut Side, copier: &mut snapshot::SnapshotCopier, mirror: &mut Mirror, snap: &mut PackSnapshot, world: &World, plants: &Flora, beast: &Fauna) -> Option<Vec<u32>> {
    live.pack(&world.view(), plants.view(), beast.view(), Hint::default());
    copier.fill(&world.view(), plants.view(), beast.view(), snap);
    mirror.apply(snap);
    let owed = {
        let (view, flora, fauna) = mirror.views(snap);
        let hint = mirror.hint(snap);
        let owed = match hint.pore {
            snapshot::WaterHint::Bricks(b) => Some(b.to_vec()),
            _ => None,
        };
        snapped.pack(&view, flora, fauna, hint);
        owed
    };
    mirror.packed();
    owed
}

/// 24 × 10 × 16 (bricks 3 × 2 × 2): bedrock, rock, soil rows 2..=4 holding pore water that varies
/// by column (free water poured into row 4 before it was made soil).
fn wet_world(head_m: f64) -> World {
    let c = Config {
        width: 24,
        height: 10,
        depth: 16,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: head_m,
        ..Config::default()
    };
    let mut w = World::empty(c.clone());
    let mut ground = Vec::new();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            ground.push(edit(x, 1, z, Material::Rock));
            ground.push(edit(x, 2, z, Material::Soil));
            ground.push(edit(x, 3, z, Material::Soil));
        }
    }
    w.apply_batch(&ground);
    let v = c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            w.apply(Command::AddWater { x, y: 4, z, volume_m3: v * 0.05 * f64::from(1 + (x as u32 * 7 + z * 3) % 5) });
        }
    }
    let soil: Vec<_> = (0..c.depth).flat_map(|z| (0..i64::from(c.width)).map(move |x| edit(x, 4, z, Material::Soil))).collect();
    w.apply_batch(&soil);
    w
}

/// The pore read of every cell.
fn pores(world: &World) -> Vec<f64> {
    let v = world.view();
    (0..v.material.len()).map(|i| v.pore(i)).collect()
}

/// **A listed dig that leaves the saturated zone where it was owes only its brick column's pore
/// rows, and the pack through the copier draws the live pack**; with the local path switched off
/// it owes the whole grid and draws the same. The sweep is long (1000 fills), so the window it
/// adds is a handful of cells: anything else owed is the edit's. The order (wet soil at
/// (13, 4, 10) made rock, the dry soil under it dug) is in brick column (1, 1): x 8..16, z 8..16,
/// every row. Checked first: it moves pore reads of solid cells in that column (so a stale column
/// would show). Rejects a copier that keeps the
/// edited column's old pore water, one that owes the wrong brick column (x and z swapped, or z
/// taken as the brick row), and one that owes the whole grid for a dig the zone ignores.
#[test]
fn a_dig_that_keeps_the_saturated_zone_owes_only_its_brick_columns_pore_and_packs_as_live() {
    for local in [true, false] {
        let mut world = wet_world(0.0);
        let c = world.config().clone();
        let n = c.cells();
        let plants = Flora::new(cubarium_voxel_flora::FloraConfig::default());
        let beast = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
        let (mut live, mut snapped) = (Side::new(&c, None, false), Side::new(&c, None, false));
        let mut copier = snapshot::SnapshotCopier::new(1000);
        copier.set_pore_local(local);
        let (mut mirror, mut snap) = (Mirror::default(), PackSnapshot::default());
        through_copier(&mut live, &mut snapped, &mut copier, &mut mirror, &mut snap, &world, &plants, &beast);
        same_texels(&live.packer, &snapped.packer, "the first pack", false);

        let sat = world.view().soil().map(|s| s.sat_rows());
        let before = pores(&world);
        world.apply_batch(&[edit(13, 4, 10, Material::Rock), edit(13, 3, 10, Material::Air)]);
        assert_eq!(world.view().soil().map(|s| s.sat_rows()), sat, "fixture: the edit keeps the saturated zone");
        let after = pores(&world);
        let column = |i: usize| {
            let (x, _, z) = c.coords(i);
            (8..16).contains(&x) && (8..16).contains(&z)
        };
        assert!(
            (0..n).any(|i| column(i) && world.view().material[i].is_solid() && before[i] != after[i]),
            "fixture: the edit moves pore reads in its brick column"
        );
        let owed = through_copier(&mut live, &mut snapped, &mut copier, &mut mirror, &mut snap, &world, &plants, &beast);
        same_texels(&live.packer, &snapped.packer, &format!("local {local}: after the dig"), false);
        if local {
            // RB-PACK: owed as 8³ bricks now (numbered `bx + bw · (by + bh · bz)`, bricks 3 × 2 × 2):
            // brick column (1, 1) is bricks 1 + 3 · (0 + 2) = 7 and 1 + 3 · (1 + 2) = 10.
            let owed = owed.expect("a listed dig the zone ignores owes bricks, not the whole grid");
            let brick = |i: usize| {
                let (x, y, z) = c.coords(i);
                (x as u32 / 8) + 3 * (y / 8 + 2 * (z / 8))
            };
            let missing: Vec<_> = (0..n).filter(|&i| column(i) && !owed.contains(&brick(i))).map(|i| c.coords(i)).take(5).collect();
            assert!(missing.is_empty(), "cells of the dug brick column not owed: {missing:?}…");
            assert!(owed.iter().all(|b| [7, 10].contains(b)), "owed {owed:?}, more than the dug brick column's bricks 7 and 10");
        } else {
            assert!(owed.is_none(), "switched off, a dig owes the whole pore grid ({:?} bricks)", owed.map(|o| o.len()));
        }
    }
}

/// **A dig in an interval that also moved the saturated zone owes the whole pore grid, and the
/// pack through the copier draws the live pack.** A world charged to a 3 m water table is packed
/// before its first step (no saturated rows yet); then a dig and a step that raises the zone,
/// changing pore reads far from the dig (checked first). Rejects a copier that takes the dig's
/// columns alone whenever the record lists the edit (the zone's rows elsewhere stale).
#[test]
fn a_dig_with_the_saturated_zone_moved_owes_the_whole_pore_grid() {
    let mut world = wet_world(3.0);
    let c = world.config().clone();
    let plants = Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let beast = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let (mut live, mut snapped) = (Side::new(&c, None, false), Side::new(&c, None, false));
    let mut copier = snapshot::SnapshotCopier::new(1000);
    let (mut mirror, mut snap) = (Mirror::default(), PackSnapshot::default());
    through_copier(&mut live, &mut snapped, &mut copier, &mut mirror, &mut snap, &world, &plants, &beast);
    let sat = world.view().soil().map(|s| s.sat_rows());
    let before = pores(&world);
    world.apply_batch(&[edit(13, 3, 10, Material::Air)]);
    // One period of the slow water (the water table runs on its own phase of it since
    // TICK-TAILS, no longer on the first tick): the interval holds the dig and the zone's move.
    for _ in 0..c.slow_water_every.max(1) {
        world.step();
    }
    let after = pores(&world);
    assert_ne!(world.view().soil().map(|s| s.sat_rows()), sat, "fixture: the steps moved the saturated zone");
    let far = |i: usize| {
        let (x, _, z) = c.coords(i);
        !((8..16).contains(&x) && (8..16).contains(&z))
    };
    assert!((0..c.cells()).any(|i| far(i) && before[i] != after[i]), "fixture: pore reads moved outside the dug brick column");
    let owed = through_copier(&mut live, &mut snapped, &mut copier, &mut mirror, &mut snap, &world, &plants, &beast);
    same_texels(&live.packer, &snapped.packer, "after the dig and the zone's move", false);
    assert!(owed.is_none(), "the zone moved: the whole pore grid is owed ({:?} bricks)", owed.map(|o| o.len()));
}

/// **One dig order of exactly the record's cap patches; one cell more packs whole** — never a
/// partial patch — and both draw a full pack. The world is sized off the cap so both orders stay
/// within a quarter of the bricks (the other whole-pack rule): 64 × 8 rows of rock, deep enough
/// for four times the bricks the larger order touches. The order digs whole 8³ bricks in turn
/// (then the one cell more starts another), so its brick count is worked from the cap.
#[test]
fn a_dig_order_of_the_caps_cells_patches_and_one_more_packs_whole() {
    const B: usize = 8 * 8 * 8;
    let needed = (TERRAIN_LOG_CAP + 1).div_ceil(B);
    let (width, height) = (64u32, 8u32);
    let per_layer = (width / 8) as usize;
    let depth = 8 * (4 * needed).div_ceil(per_layer) as u32;
    let c = Config { width, height, depth, voxel_m: 1.0, rain_m_per_s: 0.0, evaporation_m_per_s: 0.0, initial_aquifer_head_m: 0.0, ..Config::default() };
    let bricks_total = per_layer * (depth / 8) as usize;
    assert!(4 * needed <= bricks_total, "fixture: the larger order is within a quarter of the bricks");
    // Cell k of the order: brick k / 512 (along x, then z), cell k % 512 within it.
    let cell = |k: usize| {
        let (b, i) = (k / B, k % B);
        let (bx, bz) = (b % per_layer, b / per_layer);
        let (x, y, z) = (i % 8, (i / 8) % 8, i / 64);
        ((bx * 8 + x) as i64, y as u32, (bz * 8 + z) as u32)
    };
    for (n, patched) in [(TERRAIN_LOG_CAP, true), (TERRAIN_LOG_CAP + 1, false)] {
        let mut world = World::empty(c.clone());
        let rock: Vec<_> = (0..c.cells()).map(|i| c.coords(i)).filter(|&(_, y, _)| y > 0).map(|(x, y, z)| edit(i64::from(x), y, z, Material::Rock)).collect();
        world.apply_batch(&rock);
        let plants = Flora::new(cubarium_voxel_flora::FloraConfig::default());
        let beast = Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
        let mut side = Side::new(&c, None, false);
        side.pack(&world.view(), plants.view(), beast.view(), Hint::default());
        let order: Vec<_> = (0..n).map(|k| {
            let (x, y, z) = cell(k);
            edit(x, y, z, Material::Air)
        }).collect();
        assert_eq!(world.apply_batch(&order).changed, n, "fixture: every cell of the order changed");
        side.pack(&world.view(), plants.view(), beast.view(), Hint::default());
        let t = side.packer.last_terrain;
        assert!(t.moved, "{n} cells: the pack saw the terrain move");
        assert_eq!(t.patched, patched, "{n} cells: patched {} ({t:?})", t.patched);
        if patched {
            assert_eq!((t.bricks, t.cells), (n.div_ceil(B), n), "{n} cells: the patch's bricks and cells");
        }
        let mut fresh = Side::new(&c, None, false);
        fresh.pack(&world.view(), plants.view(), beast.view(), Hint::default());
        same_texels(&fresh.packer, &side.packer, &format!("{n} cells against a fresh pack"), false);
    }
}
