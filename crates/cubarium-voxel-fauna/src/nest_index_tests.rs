//! NEST-INDEX's grid against the scan it replaces. A child of `nest_index`, so a case can
//! build the grid directly and see whether a window's grid answered.
//!
//! The one requirement every case pins: **the count equals what the scan gives at that
//! moment** — of lineage `f`, the living bodies other than `me` and the waiting (not
//! dormant) eggs weighted by clutch size, within `r` of the point, the ring wrapped on x.
//! Small layers are also counted by hand; nothing here is a tuned number.
//!
//! Each comparison reads three ways: the scan ([`scan`]), the grid built on the spot
//! ([`NestIndex::build`] and its count), and [`count`] inside an open window, where the
//! case also checks that the window's grid (not the scan fallback) is what answered.

use super::*;
use crate::{Animal, Clutch, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::{Config as VoxelConfig, VoxelView, World};
use cubarium_voxel_flora::Site;

#[allow(dead_code)]
#[path = "predation_fixture.rs"]
mod fixture;

const A: Founder = Founder::Browser;
const B: Founder = Founder::Lanternjaw;
const C: Founder = Founder::Capgnawer;

/// A world of `width × depth` columns at `voxel_m`: only its config is read here.
fn world(width: u32, depth: u32, voxel_m: f64) -> World {
    World::empty(VoxelConfig {
        width,
        height: 1,
        depth,
        voxel_m,
        ..VoxelConfig::default()
    })
}

/// The 12 m ring, 3 m deep, at 0.25 m (cells of 1 m).
fn ring12() -> World {
    world(48, 12, 0.25)
}

/// An empty layer and a body to copy: introduced on the fixture plain, then lifted out.
fn layer() -> (Fauna, Animal) {
    let w = fixture::clock_off(1);
    let mut f = Fauna::new(FaunaConfig::default());
    let id = fixture::introduce(&mut f, &w, A, StartingStores { body: 1.0, reserve: 0.5 });
    let tpl = fixture::animal(&f, id);
    f.animals.clear();
    f.clutches.clear();
    (f, tpl)
}

fn body(f: &mut Fauna, tpl: &Animal, id: u64, founder: Option<Founder>, x: f64, z: f64) {
    let mut a = *tpl;
    a.id = id;
    a.founder = founder;
    a.pose = Pose {
        x,
        z,
        heading_rad: 0.0,
        y_m: 0.0,
    };
    f.animals.push(a);
}

fn clutch(f: &mut Fauna, lineage: Founder, sx: u32, sz: u32, count: u32, dormant: bool) {
    let dormancy = dormant.then(|| crate::Dormancy::draw(&f.config.predation, 1, f.clutches.len() as u64, 0));
    f.clutches.push(Clutch {
        site: Site { x: sx, y: 2, z: sz },
        count,
        organic: 0.0,
        mineral: 0.0,
        energy: 0.0,
        laid_tick: 0,
        lineage,
        dormancy,
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
    });
}

fn geometry(view: &VoxelView<'_>) -> (f64, f64, f64) {
    let voxel = view.config.voxel_m;
    (f64::from(view.config.width) * voxel, voxel, f64::from(view.config.depth) * voxel)
}

fn near_of(px: f64, pz: f64, r: f64, ring: f64) -> impl Fn(f64, f64) -> bool {
    move |x, z| {
        let (dx, dz) = crate::pose::wrapped_delta(px, pz, x, z, ring);
        dx * dx + dz * dz <= r * r
    }
}

fn by_scan(f: &Fauna, view: &VoxelView<'_>, me: u64, l: Founder, px: f64, pz: f64, r: f64) -> u64 {
    let (ring, voxel, _) = geometry(view);
    scan(f, me, l, &near_of(px, pz, r, ring), voxel)
}

/// The grid built now, on this layer, asked directly.
fn by_grid(f: &Fauna, view: &VoxelView<'_>, me: u64, l: Founder, px: f64, pz: f64, r: f64) -> u64 {
    let (ring, voxel, depth) = geometry(view);
    NestIndex::build(f, ring, voxel, depth).count(f, me, l, px, pz, r, &near_of(px, pz, r, ring))
}

/// Whether the open window holds a grid that is current for this view, so [`count`]
/// answered from it.
fn grid_answers(f: &Fauna, view: &VoxelView<'_>) -> bool {
    let (ring, voxel, _) = geometry(view);
    f.nest.open && f.nest.index.get().is_some_and(|ix| ix.current(f, ring, voxel))
}

/// [`count`] in a fresh window; asserts the window's grid answered.
fn by_window(f: &mut Fauna, view: &VoxelView<'_>, me: u64, l: Founder, px: f64, pz: f64, r: f64) -> u64 {
    f.nest.open();
    let n = count(f, me, l, px, pz, r, view);
    assert!(grid_answers(f, view), "the window's grid answered");
    f.nest.close();
    n
}

/// All three readings agree; returns the count.
#[track_caller]
fn agree(f: &mut Fauna, view: &VoxelView<'_>, me: u64, l: Founder, px: f64, pz: f64, r: f64) -> u64 {
    let s = by_scan(f, view, me, l, px, pz, r);
    let g = by_grid(f, view, me, l, px, pz, r);
    let w = by_window(f, view, me, l, px, pz, r);
    assert_eq!((g, w), (s, s), "grid / window vs scan at ({px}, {pz}) r {r} lineage {l:?} me {me}");
    s
}

#[test]
fn seam_nests_count_across_x_wrap() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 10, Some(A), 0.1, 1.5);
    body(&mut f, &tpl, 11, Some(A), 11.9, 1.5);
    body(&mut f, &tpl, 12, Some(A), 6.0, 1.5);
    // Clutch points (site + 0.5) × 0.25: 0.125 and 11.875 m.
    clutch(&mut f, A, 0, 6, 2, false);
    clutch(&mut f, A, 47, 6, 3, false);
    for px in [0.0, 11.95, 12.05, -0.05, 24.0, -12.0] {
        assert_eq!(agree(&mut f, &v, 0, A, px, 1.5, 0.5), 2 + 2 + 3, "at x {px}");
    }
    assert_eq!(agree(&mut f, &v, 0, A, 6.0, 1.5, 0.5), 1);
}

#[test]
fn off_ring_bodies_fold_onto_the_ring() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    for (id, x) in [(1, -0.2), (2, 12.3), (3, 24.1), (4, -11.9), (5, 36.0 - 0.25)] {
        body(&mut f, &tpl, id, Some(A), x, 1.0);
    }
    assert_eq!(agree(&mut f, &v, 0, A, 0.0, 1.0, 0.5), 5);
    assert_eq!(agree(&mut f, &v, 0, A, 12.0, 1.0, 0.5), 5);
    assert_eq!(agree(&mut f, &v, 0, A, 0.3, 1.0, 0.05), 1);
    // A clutch site beyond the ring's columns folds too: 49 → 12.375 m ≡ 0.375 m.
    clutch(&mut f, A, 49, 4, 4, false);
    assert_eq!(agree(&mut f, &v, 0, A, 0.35, 1.05, 0.1), 1 + 4);
}

#[test]
fn z_outside_the_floor_still_counts_by_distance() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 5.0, -0.3);
    body(&mut f, &tpl, 2, Some(A), 5.0, 3.4);
    body(&mut f, &tpl, 3, Some(A), 5.0, -4.0);
    body(&mut f, &tpl, 4, Some(A), 5.0, 40.0);
    // A clutch row past the floor's depth (12 rows): 20 → 5.125 m.
    clutch(&mut f, A, 20, 20, 2, false);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, 0.0, 0.5), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, 3.0, 0.5), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, -1.0, 1.0), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, -3.5, 0.6), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, 39.5, 0.6), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, 5.0, 0.2), 2);
    assert_eq!(agree(&mut f, &v, 0, A, 5.0, 1.5, 100.0), 4 + 2);
}

#[test]
fn me_is_not_counted_and_clutches_are_nobodys() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 100, Some(A), 2.0, 1.0);
    body(&mut f, &tpl, 101, Some(A), 2.0, 1.0);
    clutch(&mut f, A, 8, 4, 3, false);
    assert_eq!(agree(&mut f, &v, 100, A, 2.0, 1.0, 0.5), 1 + 3);
    assert_eq!(agree(&mut f, &v, 101, A, 2.0, 1.0, 0.5), 1 + 3);
    assert_eq!(agree(&mut f, &v, 999, A, 2.0, 1.0, 0.5), 2 + 3);
    assert_eq!(agree(&mut f, &v, 0, A, 2.0, 1.0, 0.5), 2 + 3);
}

#[test]
fn only_the_asked_lineage_counts() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 3.0, 1.0);
    body(&mut f, &tpl, 2, None, 3.0, 1.0);
    body(&mut f, &tpl, 3, None, 3.1, 1.0);
    body(&mut f, &tpl, 4, Some(B), 3.0, 1.0);
    body(&mut f, &tpl, 5, Some(B), 3.0, 1.1);
    clutch(&mut f, B, 12, 4, 7, false);
    assert_eq!(agree(&mut f, &v, 0, A, 3.0, 1.0, 0.5), 1);
    assert_eq!(agree(&mut f, &v, 0, B, 3.0, 1.0, 0.5), 2 + 7);
    assert_eq!(agree(&mut f, &v, 0, C, 3.0, 1.0, 0.5), 0);
}

#[test]
fn dormant_clutches_are_skipped_and_counts_weigh() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 4.0, 2.0);
    clutch(&mut f, A, 16, 8, 3, false); // 4.125, 2.125
    clutch(&mut f, A, 16, 8, 5, true);
    clutch(&mut f, A, 17, 8, 1, false); // 4.375, 2.125
    clutch(&mut f, A, 17, 7, 9, true);
    assert_eq!(agree(&mut f, &v, 0, A, 4.0, 2.0, 0.5), 1 + 3 + 1);
    assert_eq!(agree(&mut f, &v, 1, A, 4.0, 2.0, 0.2), 3);
}

#[test]
fn radius_beyond_half_the_ring() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    for (k, x) in [0.0, 1.5, 3.0, 5.9, 6.0, 6.1, 9.0, 11.99].into_iter().enumerate() {
        body(&mut f, &tpl, k as u64 + 1, Some(A), x, (k % 3) as f64);
    }
    clutch(&mut f, A, 24, 0, 2, false);
    // Every point is within 6 m on x and 3 m on z: all of them inside 7 m.
    assert_eq!(agree(&mut f, &v, 0, A, 0.0, 1.5, 7.0), 8 + 2);
    assert_eq!(agree(&mut f, &v, 0, A, 6.0, 1.5, 12.0), 8 + 2);
    assert_eq!(agree(&mut f, &v, 0, A, 3.0, 0.0, f64::INFINITY), 8 + 2);
    for r in [5.5, 6.0, 6.2, 6.5, 8.0, 24.0] {
        for px in [0.0, 0.5, 3.0, 6.0, 11.5, -2.0, 13.0] {
            agree(&mut f, &v, 0, A, px, 1.0, r);
        }
    }
}

#[test]
fn tiny_radius_reads_only_the_point() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 2.0, 1.0);
    body(&mut f, &tpl, 2, Some(A), 2.001, 1.0);
    body(&mut f, &tpl, 3, Some(A), 1.0, 1.0); // on a cell edge
    assert_eq!(agree(&mut f, &v, 0, A, 2.0, 1.0, 1e-6), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 2.0, 1.0, 0.0011), 2);
    assert_eq!(agree(&mut f, &v, 0, A, 1.0, 1.0, 1e-9), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 1.0 - 1e-12, 1.0, 1e-9), 1);
    assert_eq!(agree(&mut f, &v, 0, A, 1.0, 1.0, 0.0), 1);
}

#[test]
fn many_bodies_in_one_cell() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    let mut rng = SplitMix(7);
    for id in 1..=500 {
        body(&mut f, &tpl, id, Some(A), 2.0 + 0.9 * rng.unit(), 1.0 + 0.9 * rng.unit());
    }
    for _ in 0..50 {
        clutch(&mut f, A, 8 + (rng.next() % 4) as u32, 4 + (rng.next() % 4) as u32, 1 + (rng.next() % 4) as u32, false);
    }
    let eggs: u64 = f.clutches.iter().map(|c| u64::from(c.count)).sum();
    assert_eq!(agree(&mut f, &v, 0, A, 2.5, 1.5, 2.0), 500 + eggs);
    assert_eq!(agree(&mut f, &v, 250, A, 2.5, 1.5, 2.0), 499 + eggs);
    for r in [0.05, 0.1, 0.3, 0.45, 0.7] {
        agree(&mut f, &v, 0, A, 2.45, 1.45, r);
        agree(&mut f, &v, 0, A, 2.0, 1.0, r);
    }
}

#[test]
fn coarse_and_odd_grids_agree() {
    // A ring that is no whole number of 1 m cells, one narrower than a cell, and one wide
    // enough that the cell grows past 1 m (MAX_CELLS).
    for w in [world(50, 13, 0.25), world(3, 2, 0.1), world(7, 5, 0.3), world(1024, 600, 0.25)] {
        let v = w.view();
        let (ring, _, depth) = geometry(&v);
        let (mut f, tpl) = layer();
        let xs = [0.0, 0.01, ring * 0.5, ring - 0.01, ring, -0.01, ring + 0.2, 1.0, 2.0];
        let zs = [0.0, 0.01, depth * 0.5, depth - 0.01, depth, -0.2, depth + 0.3];
        let mut id = 1;
        for &x in &xs {
            for &z in &zs {
                body(&mut f, &tpl, id, Some(A), x, z);
                id += 1;
            }
        }
        clutch(&mut f, A, 0, 0, 2, false);
        clutch(&mut f, A, v.config.width - 1, v.config.depth - 1, 3, false);
        for &px in &xs {
            for &pz in &zs {
                for r in [0.005, 0.3, 1.0, 2.5, ring * 0.5, ring * 0.51] {
                    agree(&mut f, &v, 0, A, px, pz, r);
                }
            }
        }
    }
}

#[test]
fn a_clutch_laid_in_the_window_is_counted_for_its_lineage_only() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 5.0, 1.0);
    body(&mut f, &tpl, 2, Some(B), 5.0, 1.0);
    f.nest.open();
    assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 1);
    assert!(grid_answers(&f, &v));
    // Laid after the grid was built: own lineage, another lineage, a dormant one, and one
    // of a lineage that had nothing in the picture.
    clutch(&mut f, A, 20, 4, 3, false); // 5.125, 1.125
    clutch(&mut f, B, 20, 4, 4, false);
    clutch(&mut f, A, 20, 4, 6, true);
    clutch(&mut f, C, 20, 4, 2, false);
    clutch(&mut f, A, 0, 4, 9, false); // far away
    assert!(grid_answers(&f, &v), "an appended clutch keeps the picture current");
    for (l, want) in [(A, 1 + 3), (B, 1 + 4), (C, 2)] {
        let n = count(&f, 0, l, 5.0, 1.0, 0.5, &v);
        assert_eq!(n, want, "lineage {l:?}");
        assert_eq!(n, by_scan(&f, &v, 0, l, 5.0, 1.0, 0.5));
    }
    assert_eq!(count(&f, 0, A, 0.1, 1.1, 0.2, &v), 9);
    f.nest.close();
}

#[test]
fn stale_pictures_fall_back_to_the_scan() {
    let w = ring12();
    let v = w.view();
    let wide = world(64, 12, 0.25);
    let vw = wide.view();
    let fine = world(96, 24, 0.125);
    let vf = fine.view();
    let (mut base, tpl) = layer();
    body(&mut base, &tpl, 1, Some(A), 5.0, 1.0);
    body(&mut base, &tpl, 2, Some(A), 5.2, 1.0);
    body(&mut base, &tpl, 3, Some(A), 9.0, 1.0);
    clutch(&mut base, A, 20, 4, 3, false);
    let q = |f: &Fauna, v: &VoxelView<'_>| (count(f, 0, A, 5.0, 1.0, 0.5, v), by_scan(f, v, 0, A, 5.0, 1.0, 0.5));

    // Each change below would make the built picture wrong; the count follows the scan.
    let opened = || {
        let mut f = base.clone();
        f.nest.open();
        assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 2 + 3);
        f
    };
    // The tick changed (and a body walked off).
    let mut f = opened();
    f.tick += 1;
    f.animals[0].pose.x = 9.0;
    assert!(!grid_answers(&f, &v));
    let (n, s) = q(&f, &v);
    assert_eq!((n, s), (1 + 3, 1 + 3));
    // A body was born beside the point.
    let mut f = opened();
    body(&mut f, &tpl, 4, Some(A), 5.1, 1.0);
    assert!(!grid_answers(&f, &v));
    assert_eq!(q(&f, &v), (3 + 3, 3 + 3));
    // A body died.
    let mut f = opened();
    f.animals.remove(1);
    assert!(!grid_answers(&f, &v));
    assert_eq!(q(&f, &v), (1 + 3, 1 + 3));
    // The clutch list got shorter (a clutch hatched or was lost).
    let mut f = opened();
    f.clutches.pop();
    assert!(!grid_answers(&f, &v));
    assert_eq!(q(&f, &v), (2, 2));
    // Another ring or voxel size.
    let f = opened();
    assert!(!grid_answers(&f, &vw));
    let (n, s) = q(&f, &vw);
    assert_eq!(n, s);
    assert!(!grid_answers(&f, &vf));
    let (n, s) = q(&f, &vf);
    assert_eq!(n, s);
    // A body moved after the build, with the window closed: the scan answers outside it,
    // and a new window builds a new picture.
    let mut f = opened();
    f.nest.close();
    f.animals[1].pose.x = 0.5;
    f.animals[2].pose.x = 5.1;
    assert!(!grid_answers(&f, &v));
    assert_eq!(q(&f, &v), (2 + 3, 2 + 3));
    f.nest.open();
    assert_eq!(q(&f, &v), (2 + 3, 2 + 3));
    assert!(grid_answers(&f, &v));
    assert_eq!(count(&f, 0, A, 0.5, 1.0, 0.1, &v), 1);
}

#[test]
fn open_and_close_reset_the_grid() {
    let w = ring12();
    let v = w.view();
    let (mut f, tpl) = layer();
    body(&mut f, &tpl, 1, Some(A), 5.0, 1.0);
    // Outside any window: the scan answers and no grid is built.
    assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 1);
    assert!(f.nest.index.get().is_none());
    f.nest.open();
    assert!(f.nest.index.get().is_none(), "built lazily, at the first query");
    assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 1);
    assert!(f.nest.index.get().is_some());
    f.nest.close();
    assert!(f.nest.index.get().is_none());
    // Between windows the layer changes freely; the next window sees it as it stands.
    f.animals[0].pose.x = 8.0;
    body(&mut f, &tpl, 2, Some(A), 5.0, 1.0);
    assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 1);
    f.nest.open();
    assert_eq!(count(&f, 0, A, 8.0, 1.0, 0.5, &v), 1);
    f.nest.open();
    assert!(f.nest.index.get().is_none(), "reopening drops the old picture");
    f.animals[0].pose.x = 5.0;
    assert_eq!(count(&f, 0, A, 5.0, 1.0, 0.5, &v), 2);
    assert_eq!(count(&f, 0, A, 8.0, 1.0, 0.5, &v), 0);
    assert!(grid_answers(&f, &v));
    f.nest.close();
}

/// A latent disagreement: a clutch entry in the grid carries `id = u64::MAX`, so a query
/// whose `me` is `u64::MAX` drops every waiting egg the grid holds, which the scan counts.
/// No caller passes such an id today (every `me` is a body's id); left ignored for the
/// parent to decide.
#[test]
#[ignore = "NEST-INDEX: me == u64::MAX drops the grid's clutches; see the report"]
fn me_of_u64_max_still_counts_clutches() {
    let w = ring12();
    let v = w.view();
    let (mut f, _) = layer();
    clutch(&mut f, A, 20, 4, 3, false);
    assert_eq!(by_scan(&f, &v, u64::MAX, A, 5.0, 1.0, 0.5), 3);
    assert_eq!(by_grid(&f, &v, u64::MAX, A, 5.0, 1.0, 0.5), 3);
}

/// SplitMix64: a seeded stream for the property check.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

/// A coordinate on an axis of length `len` metres, cell edge about `cell`: anywhere
/// around and off the axis, clustered at its ends (the seam on x), or on a cell edge.
fn coord(rng: &mut SplitMix, len: f64, cell: f64) -> f64 {
    match rng.next() % 6 {
        0 => -len + 3.0 * len * rng.unit(),
        1 => (rng.unit() - 0.5) * 0.6,
        2 => len + (rng.unit() - 0.5) * 0.6,
        3 => (rng.next() % 64) as f64 * cell + rng.pick(&[0.0, 1e-12, -1e-12, 1e-9]),
        _ => len * rng.unit(),
    }
}

#[test]
fn random_layers_grid_equals_scan() {
    let worlds = [world(48, 12, 0.25), world(50, 13, 0.25), world(7, 5, 0.3), world(3, 2, 0.1), world(1024, 600, 0.25)];
    let lineages = [A, B, C];
    let (_, tpl) = layer();
    let mut rng = SplitMix(0x5EED_0F_4E57);
    let mut queries = 0u64;
    let mut nonzero = 0u64;
    for round in 0..80 {
        let w = &worlds[round % worlds.len()];
        let v = w.view();
        let (ring, _, depth) = geometry(&v);
        let cell = (ring / (ring.floor().max(1.0))).max(1e-3);
        let (mut f, _) = layer();
        let bodies = rng.next() % 160;
        for k in 0..bodies {
            let founder = if rng.next() % 10 == 0 { None } else { Some(rng.pick(&lineages)) };
            let (x, z) = (coord(&mut rng, ring, cell), coord(&mut rng, depth, cell));
            body(&mut f, &tpl, 1 + k, founder, x, z);
        }
        let lay = |f: &mut Fauna, rng: &mut SplitMix| {
            let sx = (rng.next() % u64::from(v.config.width + 4)) as u32;
            let sz = (rng.next() % u64::from(v.config.depth + 3)) as u32;
            let l = rng.pick(&lineages);
            clutch(f, l, sx, sz, 1 + (rng.next() % 6) as u32, rng.next() % 5 == 0);
        };
        for _ in 0..rng.next() % 50 {
            lay(&mut f, &mut rng);
        }
        f.nest.open();
        for q in 0..40 {
            // Halfway through, clutches are laid inside the window.
            if q == 20 {
                for _ in 0..rng.next() % 12 {
                    lay(&mut f, &mut rng);
                }
            }
            let me = if bodies > 0 && rng.next() % 2 == 0 { 1 + rng.next() % bodies } else { 0 };
            let l = rng.pick(&lineages);
            let (px, pz) = (coord(&mut rng, ring, cell), coord(&mut rng, depth, cell));
            let r = match rng.next() % 6 {
                0 => rng.pick(&[1e-6, 0.0, cell, 2.0 * cell]),
                1 => ring * rng.pick(&[0.49, 0.5, 0.51, 0.75, 2.0]),
                _ => 0.01 + 3.0 * rng.unit(),
            };
            let s = by_scan(&f, &v, me, l, px, pz, r);
            let n = count(&f, me, l, px, pz, r, &v);
            assert!(grid_answers(&f, &v), "round {round} query {q}: the window's grid answered");
            assert_eq!(n, s, "round {round} query {q}: window vs scan at ({px}, {pz}) r {r} {l:?} me {me}");
            assert_eq!(by_grid(&f, &v, me, l, px, pz, r), s, "round {round} query {q}: fresh grid vs scan");
            queries += 1;
            nonzero += u64::from(s > 0);
        }
        f.nest.close();
    }
    assert!(queries >= 3000);
    // The check means something only if many queries found nests.
    assert!(nonzero * 4 > queries, "{nonzero} of {queries} queries counted anything");
}
