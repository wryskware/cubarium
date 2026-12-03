//! **SIM3X-EDITS, the independent pass on the grid**: after colony edits (a dig, a build, a
//! fell) the occupancy grid patched from the plant layer's journal must equal a grid built
//! from nothing from the same plants, cell for cell, stand record for stand record, pool for
//! pool. Aimed at what the implementer's random burst does not reach:
//!
//! 1. Edits on both wrap seams of a torus (the corner column x = 0, z = D-1 and the column
//!    x = W-1, z = 0), a litter pool whose support is dug out, four digs and builds stacked on
//!    one column between two reads, a column dug down to the bedrock and pools laid on the
//!    bedrock and under the top of the world, two fells across the x seam; with plant steps
//!    between the edits (spread epochs and colony epochs mixed), at one plant slice and at four.
//! 2. A reader that missed more edits than the journal keeps, and a save and load (and a
//!    clone) between an edit and the next read.
//! 3. Reads with nothing edited since do no new work: no rebuild, no column re-laid.
//!
//! Every expectation is a build from nothing; a fixture check makes sure each edit changed
//! what a fresh grid shows, so that an edit the grid ignored would fail.

use super::*;
use cubarium_voxel::CellEdit;
use cubarium_voxel_flora::DugParcel;

/// One colony commit of `cells` (each `(x, y, z, new material)`), in the order
/// `cubarium_voxel_colony::commit` makes it: each dug cell's face excavated, each fill's
/// covered face (the solid cell below) excavated, the batch written, the faces it exposed
/// marked, and a covered face's life handed back on the new top. What was dug out is carried
/// off by the colonist (not returned).
fn commit(world: &mut World, flora: &mut Flora, cells: &[(u32, u32, u32, Material)]) {
    let height = world.config().height;
    let solid = |w: &World, x: u32, y: u32, z: u32| w.view().material_at(i64::from(x), y, z).is_solid();
    let mut covered: Vec<(Site, DugParcel)> = Vec::new();
    for &(x, y, z, to) in cells {
        if solid(world, x, y, z) {
            let _ = flora.excavate(site(x, y, z));
        }
        if to.is_solid() && y > 0 && solid(world, x, y - 1, z) {
            covered.push((site(x, y, z), flora.excavate(site(x, y - 1, z))));
        }
    }
    let edits: Vec<CellEdit> = cells.iter().map(|&(x, y, z, material)| CellEdit { x: i64::from(x), y, z, material }).collect();
    world.apply_batch(&edits);
    let mut exposed = Vec::new();
    for &(x, y, z, _) in cells {
        if solid(world, x, y, z) && (y + 1 >= height || !solid(world, x, y + 1, z)) {
            exposed.push(site(x, y, z));
        }
        if !solid(world, x, y, z) && y > 0 && solid(world, x, y - 1, z) {
            exposed.push(site(x, y - 1, z));
        }
    }
    exposed.sort();
    exposed.dedup();
    flora.expose(&exposed);
    for (s, p) in covered {
        if p != DugParcel::default() {
            let _ = flora.return_from_colony(s, p);
        }
    }
}

/// A litter heap big enough to pool several cells deep.
fn heap(flora: &mut Flora, s: Site) {
    assert!(
        flora.deposit(s, Deposit { kind: DepositKind::Litter, organic: 50.0, mineral: 0.5, energy: 100.0 }),
        "fixture: a heap on {s:?}"
    );
}

/// Refresh `grid` and a grid from nothing on the same view; the patched one must be the
/// fresh one. Returns the fresh one (the next step's "before").
fn read(grid: &mut LiveGrid, fauna: &crate::Fauna, world: &World, fv: &FloraView<'_>, what: &str) -> LiveGrid {
    grid.refresh(&world.view(), fv, &fauna.view(), 1, (false, false));
    let mut fresh = LiveGrid::default();
    fresh.refresh(&world.view(), fv, &fauna.view(), 1, (false, false));
    same_as_fresh(what, grid, &fresh);
    fresh
}

/// Whether two fresh grids show different plants (the edit between them mattered).
fn differs(a: &LiveGrid, b: &LiveGrid) -> bool {
    a.cells != b.cells || a.stands.len() != b.stands.len() || index_of(&a.pools) != index_of(&b.pools)
}

fn tick(world: &mut World, flora: &mut Flora) {
    world.step();
    flora.step_clocked(world, 1);
}

/// **Seams, stacks, column ends and fells: the patched grid is a rebuild after every edit**,
/// read in the same plant tick as the edit and again after the next plant step.
#[test]
fn colony_edits_on_seams_stacks_and_column_ends_leave_the_grid_a_rebuild() {
    for (seed, slices) in [(3u64, 1u32), (11, 4)] {
        let (mut world, mut flora) = scene(seed, slices, 4);
        let fauna = crate::Fauna::new(crate::FaunaConfig::default());
        let mut grid = LiveGrid::default();
        for _ in 0..8 {
            tick(&mut world, &mut flora);
        }
        let mut before = read(&mut grid, &fauna, &world, &flora.view(), "start");
        let mut patched = 0;
        for step in 0..4 {
            let what = format!("seed {seed} slices {slices} step {step}");
            match step {
                // A pool on the corner column of both seams; its support dug out.
                0 => {
                    let s = site(0, SY, D - 1);
                    heap(&mut flora, s);
                    before = read(&mut grid, &fauna, &world, &flora.view(), &format!("{what}: the heap"));
                    commit(&mut world, &mut flora, &[(0, SY, D - 1, Material::Air)]);
                    assert!(flora.view().ground_at(s).is_none(), "{what}: the dug face's pool went with it");
                }
                // Stacked on the far seam column: dug two deep (to the bedrock), then built back.
                1 => {
                    for (y, m) in [(SY, Material::Air), (SY - 1, Material::Air), (SY - 1, Material::Rock), (SY, Material::Rock)] {
                        commit(&mut world, &mut flora, &[(W - 1, y, 0, m)]);
                    }
                }
                // Column ends: a column dug to the bedrock with a pool on it; cells built under
                // the top of the world (one on the top row) with pools on them, one clipped by
                // the top.
                2 => {
                    commit(&mut world, &mut flora, &[(1, SY, D - 1, Material::Air)]);
                    commit(&mut world, &mut flora, &[(1, SY - 1, D - 1, Material::Air)]);
                    heap(&mut flora, site(1, 0, D - 1));
                    commit(&mut world, &mut flora, &[(W - 1, H - 2, D - 1, Material::Rock), (W - 2, H - 1, D - 1, Material::Rock)]);
                    heap(&mut flora, site(W - 1, H - 2, D - 1));
                    heap(&mut flora, site(W - 2, H - 1, D - 1));
                }
                // Two fells across the x seam.
                _ => {
                    for x in [0, W - 1] {
                        let id = flora.view().stands.iter().find(|s| s.site.x == x).expect("fixture: a stand in each wrap column").id;
                        assert!(flora.fell_stand(id).is_some());
                    }
                }
            }
            let rebuilds = grid.rebuilds;
            let after = read(&mut grid, &fauna, &world, &flora.view(), &what);
            assert!(differs(&before, &after), "fixture {what}: the edit changed what a fresh grid shows");
            patched += u32::from(grid.rebuilds == rebuilds);
            tick(&mut world, &mut flora);
            before = read(&mut grid, &fauna, &world, &flora.view(), &format!("{what}, the next plant step"));
        }
        eprintln!("seed {seed} slices {slices}: {patched} of 4 edit reads patched, {} rebuilds, {} relaid", grid.rebuilds, grid.relaid);
        assert!(patched > 0, "fixture seed {seed} slices {slices}: some edit read took the patch path ({} rebuilds)", grid.rebuilds);
    }
}

/// **A reader behind the journal, or across a load or a clone, still reads a rebuild.** Thirty
/// single-cell commits (each closes a journal epoch, past what the journal keeps), then an edit
/// followed by a save and load of the plants, then an edit followed by a clone.
#[test]
fn a_grid_behind_the_journal_or_across_a_load_reads_a_rebuild() {
    for slices in [1u32, 4] {
        let (mut world, mut flora) = scene(19, slices, 4);
        let fauna = crate::Fauna::new(crate::FaunaConfig::default());
        let mut grid = LiveGrid::default();
        for _ in 0..8 {
            tick(&mut world, &mut flora);
        }
        let before = read(&mut grid, &fauna, &world, &flora.view(), "start");
        let cursor = flora.view().touch_cursor();
        for k in 0..30u32 {
            let (x, z) = (k % W, (k + k / W) % D);
            let to = if world.view().is_solid(i64::from(x), SY, z) { Material::Air } else { Material::Rock };
            commit(&mut world, &mut flora, &[(x, SY, z, to)]);
        }
        assert!(flora.view().touched_since(cursor).is_none(), "fixture slices {slices}: thirty edits outrun the journal");
        let after = read(&mut grid, &fauna, &world, &flora.view(), &format!("slices {slices}: thirty edits"));
        assert!(differs(&before, &after), "fixture: the edits changed the grid");

        let id = flora.view().stands.iter().find(|s| s.site.x == W - 1).expect("fixture: a stand in the last column").id;
        flora.fell_stand(id).unwrap();
        commit(&mut world, &mut flora, &[(0, SY, 2, Material::Air)]);
        let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
        flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("the plants load");
        let loaded = read(&mut grid, &fauna, &world, &flora.view(), &format!("slices {slices}: edits then a load"));
        assert!(differs(&after, &loaded), "fixture: the edits before the load changed the grid");

        let id = flora.view().stands.iter().find(|s| s.site.x == 0).expect("fixture: a stand in the first column").id;
        flora.fell_stand(id).unwrap();
        (world, flora) = (world.clone(), flora.clone());
        let cloned = read(&mut grid, &fauna, &world, &flora.view(), &format!("slices {slices}: an edit then a clone"));
        assert!(differs(&loaded, &cloned), "fixture: the fell before the clone changed the grid");
        tick(&mut world, &mut flora);
        read(&mut grid, &fauna, &world, &flora.view(), &format!("slices {slices}: the plant step after the clone"));
        // The last stands felled one by one, read after each: down to an empty list.
        while let Some(id) = flora.view().stands.first().map(|s| s.id) {
            flora.fell_stand(id).unwrap();
            read(&mut grid, &fauna, &world, &flora.view(), &format!("slices {slices}: {} stands left", flora.view().stands.len()));
        }
    }
}

/// **No edit, no new work**: after an edit has been read, reads of the same plants on later
/// ticks neither rebuild nor re-lay a column.
#[test]
fn reads_after_an_edit_with_nothing_new_do_no_grid_work() {
    for slices in [1u32, 4] {
        let (mut world, mut flora) = scene(29, slices, 4);
        let fauna = crate::Fauna::new(crate::FaunaConfig::default());
        let mut grid = LiveGrid::default();
        for _ in 0..8 {
            tick(&mut world, &mut flora);
        }
        read(&mut grid, &fauna, &world, &flora.view(), "start");
        commit(&mut world, &mut flora, &[(0, SY, 0, Material::Air), (5, SY + 1, 3, Material::Rock)]);
        let id = flora.view().stands.iter().find(|s| s.site.x == W - 1).expect("fixture").id;
        flora.fell_stand(id).unwrap();
        let tick0 = flora.view().tick;
        read(&mut grid, &fauna, &world, &FloraView { tick: tick0, ..flora.view() }, "the edits");
        let (rebuilds, relaid) = (grid.rebuilds, grid.relaid);
        for k in 1..=3 {
            read(&mut grid, &fauna, &world, &FloraView { tick: tick0 + k, ..flora.view() }, &format!("quiet read {k}"));
            assert_eq!((grid.rebuilds, grid.relaid), (rebuilds, relaid), "slices {slices}: quiet read {k} did work (rebuilds, columns re-laid)");
        }
    }
}
