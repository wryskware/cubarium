//! **GC-FAUNA: the animals' faster readers of the ground-cover field equal the plain ones** —
//! the implementer's tests (an independent pass follows). Each fast path is checked against the
//! plain computation it replaced, written out here, on small fixtures: laws, not numbers from a
//! run.
//!
//! - The neighbourhood walk read from the column index hands out the cells, spans and order
//!   the walk over whole columns of `x` did, and stops where it stopped.
//! - A patrol scan's field cells read from the index are the whole field's in site order with
//!   only cells beyond the scan left out.
//! - A fruit cone's hit reads fruit as the full crown list (stands and field cells) did.
//! - One feeding cone reading many cells (its showings kept) reads each as a fresh cone does.
//! - The occupancy grid, patched through field cells that grow, are grazed, spread, come and
//!   go, equals a grid built from nothing after every read, and a listed cell whose showing did
//!   not move dirties nothing.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, CrownCache, Flora, FloraConfig, FloraView, Site, Species, SpeciesConfig};

use super::LiveGrid;
use super::patch_follow_grid_indep_tests::same_as_fresh;
use crate::senses::{self, CellOccupancy};
use crate::{Fauna, FaunaConfig, Founder};

const V: f64 = 0.25;
const W: u32 = 14;
const H: u32 = 12;
const D: u32 = 7;
const COVERS: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// A `W × H × D` strip of the given topology, soil (moist) to a random height 1..=3 per
/// column; the field switch on, the covers' crowns `0.6 → 2.7` cells across their wood (discs
/// from the cell's own column to two cells round), spreading by runners; a plant step every
/// `step_every` ticks in `slices` slices. Covers seeded on about three columns in four (the
/// wrap columns always), and a few woody stands among them.
fn field_world(seed: u64, topology: Topology, slices: u32, step_every: u32) -> (World, Flora) {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, topology, seed, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let mut rng = Rng(seed);
    for z in 0..D {
        for x in 0..i64::from(W) {
            let top = 1 + rng.below(3) as u32;
            for y in 1..=top {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.7 * cap });
            }
        }
    }
    let mut fc = FloraConfig::for_voxel_size(V).drop_seeds_checked_each_tick();
    fc.groundcover_field = true;
    // Room for two covers on a face: a second founded beside the first.
    fc.groundcover_founder_cover = 0.4;
    (fc.step_every, fc.plant_slices, fc.plant_slice_tile) = (step_every, slices, 2);
    for s in COVERS {
        let sc = fc.species_mut(s);
        // A mat one cell high at any size: its rows stay put while its disc grows.
        sc.profile = SpeciesConfig::one_stage(vec![SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)]);
        sc.crown_height_m = [0.0625, 0.0625];
        sc.crown_radius_m = [0.6 * V, 2.7 * V];
        sc.propagule_rate = 4.0;
    }
    let mut flora = Flora::new(fc);
    for z in 0..D {
        for x in 0..W {
            if x != 0 && x != W - 1 && rng.below(4) == 0 {
                continue;
            }
            let species = if rng.below(6) == 0 { Species::Bloomcrown } else { COVERS[rng.below(3) as usize] };
            let sc = flora.config().species(species).clone();
            let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
            flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood });
        }
    }
    let fv = flora.view();
    assert!(fv.field.len() > 40, "fixture: a field ({} cells)", fv.field.len());
    assert!(fv.field.column(0).next().is_some() && fv.field.column(W - 1).next().is_some(), "fixture: field cells in both wrap columns");
    (world, flora)
}

// ------------------------------------------------------------------ the neighbourhood walk

/// The walk as it was: every cell of each column of `x` in reach, in site order, kept where
/// its `z` lies in that column's merged rows.
fn plain_near(fv: &FloraView<'_>, wrap: cubarium_voxel::Wrap, cols: &[(i64, u32)], mut f: impl FnMut(Site, i64) -> bool) {
    if fv.field.is_empty() {
        return;
    }
    let (width, depth) = (i64::from(wrap.width), i64::from(wrap.depth));
    let spans: Vec<i64> = Species::ALL.iter().map(|&sp| cubarium_voxel_flora::reach_span(fv.config, sp)).collect();
    let span = cubarium_voxel_flora::field_reach_span(fv.config);
    let mut xs: Vec<(u32, u32, u32)> = Vec::new();
    for &(cx, cz) in cols {
        if !(0..width).contains(&cx) || i64::from(cz) >= depth {
            continue;
        }
        let zs = wrap.z_span(cz, span as u32);
        for k in 0..(2 * span + 1).min(width) {
            let x = (cx - span.min((width - 1) / 2) + k).rem_euclid(width) as u32;
            for run in zs.runs() {
                if !run.is_empty() {
                    xs.push((x, run.start, run.end - 1));
                }
            }
        }
    }
    xs.sort_unstable();
    let mut merged: Vec<(u32, u32, u32)> = Vec::new();
    for (x, z0, z1) in xs {
        match merged.last_mut() {
            Some(m) if m.0 == x && z0 <= m.2.saturating_add(1) => m.2 = m.2.max(z1),
            _ => merged.push((x, z0, z1)),
        }
    }
    for &(x, z0, z1) in &merged {
        for c in fv.field.column(x).filter(|c| (z0..=z1).contains(&c.site.z)) {
            let span_c = c.stocks.iter().map(|s| spans[s.species.index()]).max().unwrap_or(0);
            if !f(c.site, span_c) {
                return;
            }
        }
    }
}

/// **The neighbourhood walk from the column index is the walk over whole columns**: for one
/// column, a handful and a broad scatter (wrap columns, the first and last rows, columns off
/// the strip), on a torus and a ring, every cell, its span and the order are the plain walk's,
/// and a caller that stops after `k` cells gets the plain walk's first `k`.
///
/// Catches: a window that drops a column's last row or reaches the next column of `x`; cells
/// handed out in column order `(z, y)` instead of site order (the feeding cone's first claim
/// and the re-lay's order follow it); a stop that does not stop.
#[test]
fn the_near_walk_from_the_index_is_the_walk_over_whole_columns() {
    for (seed, topology) in [(0x6cfa_0101u64, Topology::Torus), (0x6cfa_0102, Topology::Ring)] {
        let (mut world, mut flora) = field_world(seed, topology, 1, 1);
        for _ in 0..30 {
            flora.step_with(&mut world, 1);
        }
        let fv = flora.view();
        let wrap = world.view().config.wrap();
        let mut rng = Rng(seed ^ 0x55);
        let mut sets: Vec<Vec<(i64, u32)>> = vec![vec![(0, 0)], vec![(i64::from(W) - 1, D - 1)], vec![(0, D - 1), (i64::from(W) - 1, 0)], vec![(-1, 2), (i64::from(W), 3), (3, D)]];
        for n in [1usize, 1, 2, 3, 5, 9, 25, 60] {
            sets.push((0..n).map(|_| (rng.below(u64::from(W)) as i64, rng.below(u64::from(D)) as u32)).collect());
        }
        let mut handed = 0;
        for cols in &sets {
            let mut want = Vec::new();
            plain_near(&fv, wrap, cols, |s, sp| {
                want.push((s, sp));
                true
            });
            let mut got = Vec::new();
            crate::body::each_field_cell_near_in(&fv, wrap, cols, |c, sp| {
                got.push((c.site, sp));
                true
            });
            assert_eq!(got, want, "{topology:?}: columns {cols:?}");
            handed += got.len();
            for k in [1usize, 2, 7] {
                let mut first = Vec::new();
                crate::body::each_field_cell_near_in(&fv, wrap, cols, |c, sp| {
                    first.push((c.site, sp));
                    first.len() < k
                });
                assert_eq!(first, want[..k.min(want.len())], "{topology:?}: columns {cols:?}, stopped after {k}");
            }
        }
        assert!(handed > 200, "fixture: the walks handed out cells ({handed})");
    }
}

// ------------------------------------------------------------------ the patrol scan

/// **A patrol scan's field cells from the index are the whole field's inside the scan, in
/// site order**: for poses across the strip (on the wrap's seam, off the ring image to either
/// side, at the first and last rows) and scans from nothing to wider than the world, the cells
/// the index hands out, kept where the scan's own distance test keeps them, are exactly the
/// whole field's so kept, in the same order; and what it hands out is in site order.
///
/// Catches: a window a cell too narrow (a cell whose centre is just inside the scan left out);
/// the `x` window not wrapping (a pose at `x = 0` missing the cells at `W - 1`); the columns
/// read in window order instead of ascending `x` (the squares' sums then add in another order).
#[test]
fn a_patrol_scans_field_cells_are_the_whole_fields_inside_the_scan() {
    for (seed, topology) in [(0x6cfa_0201u64, Topology::Torus), (0x6cfa_0202, Topology::Ring)] {
        let (world, flora) = field_world(seed, topology, 1, 1);
        let view = world.view();
        let fv = flora.view();
        let ring = view.config.wrap_m();
        let (wm, dm) = (f64::from(W) * V, f64::from(D) * V);
        let mut rng = Rng(seed ^ 0x77);
        let mut poses = vec![(0.01, 0.01), (wm - 0.01, dm - 0.01), (-0.3, 0.5), (wm + 0.4, 1.0), (-wm - 0.2, 0.9), (0.5 * wm, 0.0)];
        for _ in 0..20 {
            poses.push((rng.unit() * wm, rng.unit() * dm * 0.999));
        }
        let mut inside = 0;
        for &(px, pz) in &poses {
            for scan in [0.0, 0.1, 0.6, 1.3, 2.9, 50.0] {
                let keep = |site: Site| {
                    let (x, z) = ((f64::from(site.x) + 0.5) * V, (f64::from(site.z) + 0.5) * V);
                    let (dx, dz) = ring.delta((px, pz), (x, z));
                    dx * dx + dz * dz <= scan * scan
                };
                let got: Vec<Site> = crate::hunt::field_in_reach(&fv, &view, (px, pz), scan).iter().map(|c| c.site).collect();
                assert!(got.windows(2).all(|p| p[0] < p[1]), "{topology:?} pose ({px}, {pz}) scan {scan}: not in site order");
                let got: Vec<Site> = got.into_iter().filter(|&s| keep(s)).collect();
                let want: Vec<Site> = fv.field.sorted().map(|c| c.site).filter(|&s| keep(s)).collect();
                assert_eq!(got, want, "{topology:?} pose ({px}, {pz}) scan {scan}");
                inside += want.len();
            }
        }
        assert!(inside > 500, "fixture: cells inside the scans ({inside})");
    }
}

// ------------------------------------------------------------------ the fruit cone

/// **A fruit cone's hit reads fruit as the full crown list did**: over every cell of a field
/// world with woody stands among the covers (some hung with fruit), whether the hit holds
/// fruit is what the crown list of stands and field cells together says — a stand's layer on
/// the hit's row with fruit hanging.
///
/// Catches: a stand's fruit missed by the stands-only read (a stand left out, or its layers
/// read off another column).
#[test]
fn a_fruit_hit_reads_as_the_full_crown_list() {
    let (world, flora) = field_world(0x6cfa_0301, Topology::Torus, 1, 1);
    let view = world.view();
    let base = flora.view();
    let mut stands: Vec<_> = base.stands.to_vec();
    for (k, s) in stands.iter_mut().enumerate() {
        s.fruit = if k % 2 == 0 { 1.0 } else { 0.0 };
    }
    let fv = FloraView { stands: (&stands).into(), crowns: CrownCache::none(), ..base };
    let (mut fruit, mut field_layers) = (0, 0);
    for cell in 0..view.config.cells() {
        let (x, y, z) = view.config.coords(cell);
        let all = crate::flight::crown_layers_at(&view, &fv, i64::from(x), z);
        field_layers += all.iter().filter(|(o, _)| o.stand_in().is_none()).count();
        let want = all
            .iter()
            .any(|(o, l)| l.cell == i64::from(y) && o.stand_in().and_then(|(s, p)| fv.stand_in(s, p)).is_some_and(|s| s.fruit > 0.0));
        let got = crate::flight::fruit_at_hit(&view, &fv, cell, false, (0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 0.0);
        assert_eq!(got, want, "cell ({x}, {y}, {z})");
        fruit += usize::from(got);
    }
    assert!(fruit > 0 && field_layers > 0, "fixture: fruit hits ({fruit}) and field layers in the crown lists ({field_layers})");
}

// ------------------------------------------------------------------ the feeding cone

/// **One feeding cone reading many cells reads each as a fresh cone does**: a cone keeps the
/// field showings it has read; over every cell of the world, read in a scrambled order and
/// then again, at a threshold between the covers' stocks and at none, each reading equals the
/// reading of a cone made for that cell alone.
///
/// Catches: a kept showing filed under the wrong cell, or kept across cells whose showings
/// differ (a cell read through another's disc or rows).
#[test]
fn one_feeding_cone_reads_each_cell_as_a_fresh_cone() {
    let (world, mut flora) = field_world(0x6cfa_0401, Topology::Torus, 1, 1);
    // Some cells grazed to their floors: the field holds both classes.
    let all = 0..=i64::from(H);
    let sites: Vec<(Site, Species)> = flora.view().field.cells().iter().step_by(3).map(|c| (c.site, c.stocks[0].species)).collect();
    for (site, sp) in sites {
        let _ = flora.take_field_foliage(site, sp, 1e9, &all);
    }
    let view = world.view();
    let fv = flora.view();
    let fauna = Fauna::new(FaunaConfig::default());
    let occ = senses::build_occupancy(&view, &fv, &fauna.view(), true, None);
    let phys = FaunaConfig::default().founder(Founder::Browser).clone();
    let emit = FaunaConfig::default().cue.emit_reference;
    let mut order: Vec<usize> = (0..view.config.cells()).collect();
    let mut rng = Rng(0x6cfa_0402);
    for k in (1..order.len()).rev() {
        order.swap(k, rng.below(k as u64 + 1) as usize);
    }
    let mut crowns = 0;
    for gate in [0.0, 0.3, 0.9] {
        let kept = senses::FeedingCone::new(&view, &fv, &occ, &phys, gate, emit);
        for &cell in order.iter().chain(order.iter()) {
            let fresh = senses::FeedingCone::new(&view, &fv, &occ, &phys, gate, emit);
            let want = fresh.environment(cell);
            assert_eq!(kept.environment(cell), want, "gate {gate}, cell {:?}", view.config.coords(cell));
            crowns += usize::from(matches!(want, Some(senses::Fine::FoliageCrown | senses::Fine::StrippedCrown)));
        }
    }
    assert!(crowns > 100, "fixture: crown cells read ({crowns})");
}

// ------------------------------------------------------------------ the occupancy grid

/// **The grid patched through a growing, grazed and spreading field equals a fresh grid**:
/// a field world stepped by the plant clock (a slice a tick, and two slices over four ticks),
/// with field cells bitten (some to their floors), cleared and seeded between steps (a second
/// cover beside a cell's first, which may widen its disc alone), its grid
/// read every tick at one thread and at three equals, after every read, a grid built from
/// nothing ([`same_as_fresh`]: every byte, the stand records, the pools). Field sites listed
/// with the showing the grid laid are passed over, and the run holds such sites, sites whose
/// showing moved, and moves of the disc alone.
///
/// Catches: a listed cell passed over whose showing did move (its disc's columns stale); a
/// moved disc re-laid on its new columns only (the columns it left keep its class), or a moved
/// class laid on the columns only one disc covers; the grid's record of the laid showings not
/// renewed on a rebuild (a load, a clone).
#[test]
fn the_grid_through_a_changing_field_equals_a_fresh_grid() {
    let (mut listed, mut moved, mut disc_only) = (0u64, 0u64, 0u64);
    for (seed, slices, step_every, threads) in [(0x6cfa_0501u64, 20u32, 20u32, 1usize), (0x6cfa_0502, 2, 4, 3)] {
        let (mut world, mut flora) = field_world(seed, Topology::Torus, slices, step_every);
        let fauna = Fauna::new(FaunaConfig::default());
        let mut grid = LiveGrid::default();
        let mut rng = Rng(seed ^ 0x99);
        let all = 0..=i64::from(H);
        for tick in 0..160u32 {
            // Bites: most small, some to the floors.
            let cells: Vec<(Site, Species)> = flora.view().field.cells().iter().map(|c| (c.site, c.stocks[0].species)).collect();
            for _ in 0..3 {
                if let Some(&(site, sp)) = cells.get(rng.below(cells.len() as u64) as usize) {
                    let want = if rng.below(4) == 0 { 1e9 } else { 1e-3 * rng.unit() };
                    let _ = flora.take_field_foliage(site, sp, want, &all);
                }
            }
            // A second cover founded beside a cell's first, at another size: its disc widens
            // (or not) with the rows and class unchanged.
            if tick % 5 == 2 {
                let fv = flora.view();
                let pick = fv.field.cells().get(rng.below(fv.field.len() as u64) as usize).map(|c| (c.site, c.stocks.iter().map(|s| s.species).collect::<Vec<_>>()));
                if let Some((site, held)) = pick
                    && let Some(&sp) = COVERS.iter().find(|s| !held.contains(s))
                {
                    let sc = flora.config().species(sp).clone();
                    let wood = sc.alive_min + rng.unit() * (sc.wood_max - sc.alive_min);
                    let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(site.x), z: site.z, species: sp, wood });
                }
            }
            match tick {
                40 => {
                    let gone = flora.view().field.cells()[0].site;
                    assert!(flora.apply(&world, FloraCommand::Clear { x: i64::from(gone.x), z: gone.z }));
                }
                60 => {
                    let wood = flora.config().species(Species::Velvetpad).wood_max;
                    let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(W - 1), z: D / 2, species: Species::Velvetpad, wood });
                }
                // A clone of both, and a load of the plants: the grid rebuilds and keeps up.
                90 => {
                    world = world.clone();
                    flora = flora.clone();
                }
                120 => {
                    let bytes = cubarium_voxel_flora::snapshot::encode(&flora);
                    flora = cubarium_voxel_flora::snapshot::decode_in_world(&bytes, &world).expect("the plants load");
                }
                _ => {}
            }
            world.step();
            flora.step_clocked(&mut world, threads);
            let (view, fv) = (world.view(), flora.view());
            grid.refresh(&view, &fv, &fauna.view(), threads, (false, false));
            let mut fresh = LiveGrid::default();
            fresh.refresh(&view, &fv, &fauna.view(), threads, (false, false));
            same_as_fresh(&format!("seed {seed:#x} slices {slices} threads {threads} tick {tick}"), &grid, &fresh);
        }
        assert!(grid.patches > 4 * grid.rebuilds, "seed {seed:#x}: the patch path hardly ran ({grid:?})");
        listed += grid.field_listed;
        moved += grid.field_moved;
        disc_only += grid.field_disc_only;
    }
    assert!(moved > 0 && listed > moved, "fixture: listed sites passed over and moved ({listed} listed, {moved} moved)");
    assert!(disc_only > 0, "fixture: moves of a disc alone ({disc_only} of {moved} moved)");
}

