//! **TERRAIN-STACK, independent pass** (round 3). Expectations come from the briefs'
//! requirements, worked by hand or stated as laws, never from the generator's output:
//!
//! - the terrace law (`terrarium::terrace`) is monotone, rises one storey per storey, stays
//!   within a storey of its profile, makes a riser share of 0 a jump and keeps the formula
//!   the terrarium used before the refactor (commit 59fc2355), so its terrain is unchanged;
//! - weathering wraps: a mesa over the corner of the torus weathers as one in the middle;
//! - an arch laid and carved is whole on the finished voxels (rock over a clear opening,
//!   the deck reaching rock that stands to the opening's floor on both sides), and one broken
//!   after the carve is not called whole; on finished small worlds no thin
//!   free-standing wall stands away from the arches; the largest walkable component holds
//!   almost all the dry land and goes round both ways;
//! - the tarn is a sealed raised lake with the recipe's feed, founded out of the inventory
//!   (no water made), its feed taken only from the aquifer over the stream's floor; with no
//!   tarn site the map still founds.
//!
//! Fixtures: a 32 m torus at 0.25 m (128 × 64 × 128), the recipe below written out here.
use super::StackRecipe;
use super::stack::{Field, Geo, K};
use crate::terrarium::terrace;
use crate::{Config, Landform, Topology, World};

/// A recipe for a 32 m torus at 0.25 m: one composition cell, every length scaled to it.
fn recipe() -> StackRecipe {
    StackRecipe {
        cell_m: 32.0,
        table_m: 2.5,
        table_range_m: [0.5, 1.0],
        lake_radius_m: [6.0, 7.5],
        lake_warp_m: 1.5,
        lake_jitter_m: 1.5,
        lake_depth_m: 0.9,
        lake_deep_reach_m: 3.0,
        arms: 2,
        arm_length_m: [3.0, 6.0],
        arm_width_m: [2.5, 4.0],
        arm_warp_m: 1.0,
        arm_warp_wavelength_m: 6.0,
        basin_reach_m: 9.0,
        uplands: 4,
        upland_distance_m: [3.0, 7.0],
        upland_radius_m: [4.5, 7.0],
        upland_warp_m: 1.5,
        upland_warp_wavelength_m: 8.0,
        upland_soft_m: 3.0,
        accents: 1,
        accent_crest_m: [8.0, 9.0],
        shoulder_crest_m: [5.5, 7.0],
        crest_floor_m: 4.5,
        reach_m: [2.0, 5.0],
        reach_wavelength_m: 10.0,
        lead_m: [-0.75, 1.25],
        lead_wavelength_m: 8.0,
        storey_m: [1.5, 2.25],
        storey_wavelength_m: 8.0,
        drift_wavelength_m: 8.0,
        texture_wavelength_m: 6.0,
        min_tread_m2: 4.0,
        max_top_m: 9.0,
        spire_max_m: 10.0,
        arch_span_m: [3.0, 6.0],
        arch_window_m: 1.0,
        arch_width_m: 1.5,
        arch_skew_m: 2.5,
        arch_pier_m: 1.0,
        hall_size_m: [1.5, 1.0, 2.0],
        hall_roof_m: 0.5,
        tarn_radius_m: 1.25,
        tarn_rim_m: 0.5,
        tarn_min_height_m: 2.5,
        spill_max_m: 2.0,
        fall_reach_m: 12.0,
        spill_width_m: 1.0,
        tarn_feed_m3_per_s: 2.5e-3,
        aquifer_draw_m: 0.25,
        // Round 5's landmarks need a world over 24.5 m; this 16 m world tests round 3's stack.
        landmarks: [0, 0],
        ..StackRecipe::default()
    }
}

const INVENTORY_M: f64 = 2.75;

fn config(seed: u64, r: StackRecipe) -> Config {
    let mut s = crate::terrain_plan::Settings::default();
    s.stack = Some(r);
    s.random_translation = false;
    s.water.inventory_m = INVENTORY_M;
    Config {
        seed,
        width: 128,
        depth: 128,
        height: 64,
        voxel_m: 0.25,
        topology: Topology::Torus,
        landform: Landform::Planned(s),
        ..Config::default()
    }
}

fn prepare(c: &Config) -> crate::terrain_plan::PreparedTerrain {
    let Landform::Planned(ref s) = c.landform else { unreachable!() };
    crate::terrain_plan::prepare(c, s, &s.layout(c)).expect("the small stacked world prepares")
}

/// The first of seeds 1..=6 whose world finds a tarn (fixture selection: not every world
/// has a site).
fn tarn_seed() -> u64 {
    (1..=6)
        .find(|&seed| prepare(&config(seed, recipe())).report.stack.as_ref().and_then(|s| s.tarn.as_ref()).is_some())
        .expect("a tarn on one of seeds 1..=6")
}

// ---- 1. The terrace law -------------------------------------------------------------------

/// The formula `terrarium.rs` cut its massif with before the law was lifted out (commit
/// 59fc2355, `Build::column`), transcribed: the reference for "the terrarium is unchanged".
fn round2_terrarium(h: f64, foot: f64, phase: f64, storey: f64, tread: f64, riser: f64) -> f64 {
    let u = (h - foot - phase) / storey;
    let (n, f) = (u.floor(), u - u.floor());
    let step = tread * f + (1.0 - tread) * crate::noise::smoothstep(1.0 - riser, 1.0, f);
    foot + phase + storey * (n + step)
}

/// A small deterministic generator for the law's parameter sweep.
struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

/// Over 300 drawn parameter sets (voxel-unit storeys as the terrarium uses, metre ones as the
/// stack does): the terraced height never falls as the profile climbs, a storey of profile
/// lifts it exactly a storey, it stays within a storey of the profile (it is the profile
/// with each storey's rise redistributed), and it is the terrarium's old formula bit for bit.
#[test]
fn indep_terrace_law_is_monotone_rises_a_storey_and_matches_the_old_terrarium() {
    let mut g = Lcg(0x7e44_ace5);
    for case in 0..300 {
        let storey = if case % 2 == 0 { g.range(4.0, 30.0) } else { g.range(1.0, 3.0) };
        let (foot, phase) = (g.range(-5.0, 20.0), g.range(-storey, storey));
        let tread = g.range(0.0, 0.95);
        let riser = if case % 7 == 0 { 0.0 } else if case % 7 == 1 { 1.0 } else { g.range(0.0, 1.0) };
        let t = |h: f64| terrace(h, foot, phase, storey, tread, riser);
        let steps = 400;
        let span = 4.0 * storey;
        let mut last = f64::NEG_INFINITY;
        for k in 0..=steps {
            let h = foot - storey + span * k as f64 / steps as f64;
            let v = t(h);
            assert!(v.is_finite(), "case {case}: non-finite at {h}");
            let tol = 1e-9 * storey.max(h.abs());
            assert!(v >= last - tol, "case {case}: falls at {h}: {last} -> {v}");
            last = v;
            assert!((t(h + storey) - (v + storey)).abs() < tol.max(1e-9), "case {case}: a storey of profile is a storey of rise at {h}");
            assert!((v - h).abs() <= storey * (1.0 + 1e-9), "case {case}: strays {} from the profile at {h}", v - h);
            assert_eq!(v.to_bits(), round2_terrarium(h, foot, phase, storey, tread, riser).to_bits(), "case {case}: differs from the terrarium's formula at {h}");
        }
    }
}

/// A riser share of 0 is a cliff: the whole riser (the storey less the tread's climb) is
/// taken in a vanishing span at the storey boundary. A share of 1 is a ramp: no jump at all.
/// Storey 2 m, tread climbing a quarter of it: the jump is 0.75 x 2 = 1.5 m.
#[test]
fn indep_riser_share_zero_jumps_and_one_ramps() {
    let (storey, tread) = (2.0, 0.25);
    for b in [0.0, 2.0, 4.0, 6.0] {
        let cliff = |h: f64| terrace(h, 0.0, 0.0, storey, tread, 0.0);
        let jump = cliff(b) - cliff(b - 1e-9);
        assert!((jump - 1.5).abs() < 1e-6, "the cliff at {b} rises {jump}");
        let ramp = |h: f64| terrace(h, 0.0, 0.0, storey, tread, 1.0);
        assert!((ramp(b) - ramp(b - 1e-9)).abs() < 1e-6, "the ramp jumps at {b}");
    }
}


// ---- 2. Weathering wraps ------------------------------------------------------------------

fn hand_field(c: &Config, ground: impl Fn([f64; 2]) -> f64, mass: impl Fn([f64; 2]) -> bool) -> Field {
    let g = Geo::new(c, [0.0, 0.0]);
    let n = g.w * g.d;
    Field {
        geo: g,
        ground: (0..n).map(|i| ground(g.local(i))).collect(),
        loose: vec![0.0; n],
        slabs: vec![[[0.0; 2]; K]; n],
        mass_of: (0..n).map(|i| if mass(g.local(i)) { 0 } else { u16::MAX }).collect(),
        sheer: vec![0.0; n],
        spire: vec![false; n],
        protect: vec![false; n],
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: Vec::new(),
        mass_top_m: Vec::new(),
        channel_cut_m3: 0.0,
    }
}

/// An 8 m caprock mesa (4 m tall) in the middle of the torus and the same mesa centred on
/// the corner, where both seams cut it in four: exactly the same columns rolled by 64 in x
/// and z. A one-column pit 8 m off the mesa's centre (moving with it) is the plain's single
/// lowest column, so the drainage's flood starts at the same place relative to the mesa in
/// both. With the bed table level (no position-dependent warp) nothing in weathering knows
/// where a seam is, so the corner mesa weathers into the middle one rolled. Tolerance: a
/// fifth of a voxel per column (a seam that blocked flow would leave the talus and cuts of
/// the mesa's seam-side faces, tenths of a metre, undone), and 1 % on the volumes moved.
/// Both runs keep their books.
#[test]
fn indep_weathering_is_the_same_across_the_seams() {
    let c = config(1, recipe());
    let r = StackRecipe { bed_warp_m: 0.0, erosion_mantle_m: 0.25, ..recipe() };
    let wd = |d: f64| super::compose::wrapd(d, 32.0);
    let run = |cx: f64| {
        let inside = move |p: [f64; 2]| wd(p[0] - cx).abs().max(wd(p[1] - cx).abs()) < 4.0;
        let pit = move |p: [f64; 2]| (0.0..0.25).contains(&wd(p[0] - cx - 8.0)) && (0.0..0.25).contains(&wd(p[1] - cx - 8.0));
        let mut f = hand_field(&c, |p| if inside(p) { 5.0 } else if pit(p) { 0.9 } else { 1.0 }, inside);
        assert_eq!(f.ground.iter().filter(|&&h| h < 1.0).count(), 1, "fixture: one pit column");
        let before: f64 = f.ground.iter().sum();
        let e = super::erode::weather(&mut f, &r, 7);
        let a = c.voxel_m * c.voxel_m;
        let change = (f.ground.iter().sum::<f64>() - before) * a;
        assert!(e.removed_m3 > 0.0, "the mesa at {cx} did not weather");
        assert!((change + e.in_transport_m3).abs() < 1e-6 * e.removed_m3, "mesa at {cx}: material made or lost: {change}");
        (f, e)
    };
    let (mid, em) = run(16.0);
    let (corner, ec) = run(0.0);
    let (w, d) = (c.width as usize, c.depth as usize);
    let mut worst = (0.0f64, 0usize, 0usize);
    for z in 0..d {
        for x in 0..w {
            let m = ((z + 64) % d) * w + (x + 64) % w;
            let diff = (corner.ground[z * w + x] - mid.ground[m]).abs();
            if diff > worst.0 {
                worst = (diff, x, z);
            }
        }
    }
    assert!(worst.0 <= 0.2 * c.voxel_m, "the corner mesa weathers differently at ({}, {}): {} m", worst.1, worst.2, worst.0);
    assert!((em.removed_m3 - ec.removed_m3).abs() < 0.01 * em.removed_m3, "removed {} vs {}", em.removed_m3, ec.removed_m3);
    assert!((em.deposited_m3 - ec.deposited_m3).abs() < 0.01 * em.deposited_m3.max(1e-9));
}

// ---- 3. Arches ----------------------------------------------------------------------------

/// Whether an arch stands whole on finished voxels, read off the voxels alone: at the crown
/// (`crown`, world m) the deck's top row (from `top`, m) is rock, and under the deck a clear
/// opening at least `arch_window_m` tall; along the deck's direction `u` both ways, on its
/// centre line and a quarter of its width either side, the deck's top row stays rock until a
/// column that is rock all the way from the deck down to the opening's floor (the abutment),
/// within the longest span plus the skew and pier allowances.
fn whole(volume: &crate::generate::Volume, r: &StackRecipe, crown: [f64; 2], top: f64, u: [f64; 2]) -> Result<(), String> {
    let c = &volume.config;
    let v = c.voxel_m;
    let (w, d, plane) = (c.width as i64, c.depth as i64, (c.width * c.depth) as usize);
    let col = |p: [f64; 2]| {
        let x = ((p[0] / v).floor() as i64).rem_euclid(w);
        let z = ((p[1] / v).floor() as i64).rem_euclid(d);
        (z * w + x) as usize
    };
    let solid = |i: usize, y: i32| y >= 0 && (y as u32) < c.height && volume.material[y as usize * plane + i].is_solid();
    let deck = (top / v).round() as i32 - 1;
    let at = col(crown);
    if !solid(at, deck) {
        return Err(format!("no rock at the deck's top over the crown {crown:?}"));
    }
    let mut y = deck;
    while y >= 0 && solid(at, y) {
        y -= 1;
    }
    let open_top = y;
    while y >= 0 && !solid(at, y) {
        y -= 1;
    }
    let floor = y;
    let window = (r.arch_window_m / v).floor() as i32;
    if open_top - floor < window {
        return Err(format!("the opening under the crown is {} rows, not {window}", open_top - floor));
    }
    let n = [-u[1], u[0]];
    let reach = r.arch_span_m[1] + r.arch_skew_m + r.arch_pier_m;
    for lat in [-0.25 * r.arch_width_m, 0.0, 0.25 * r.arch_width_m] {
        for sign in [-1.0, 1.0] {
            let mut t = 0.0;
            loop {
                t += 0.5 * v;
                if t > reach {
                    return Err(format!("no abutment within {reach} m (lat {lat}, side {sign})"));
                }
                let p = [0, 1].map(|k| crown[k] + n[k] * lat + sign * u[k] * t);
                let i = col(p);
                if (floor + 1..=deck).all(|y| solid(i, y)) {
                    break;
                }
                if !solid(i, deck) {
                    return Err(format!("the deck ends in the air {t} m out (lat {lat}, side {sign})"));
                }
            }
        }
    }
    Ok(())
}

/// Two 6 m faces across a 1 m valley (a square face at x = 12, an oblique one at
/// x = 18 + (z - 16)), the arch found between two uplands placed either side and laid, then
/// the whole carve run (undercuts, tidy, unsupported removal, soil): the finished voxels hold
/// it whole, and the site's own audit agrees. Then two ways to break it on those voxels: the
/// deck cut through its full width at the crown, and one abutment cut down to the floor
/// across the deck's width. Neither is whole, and the audit (which decides move or drop)
/// must say so too.
#[test]
fn indep_an_arch_survives_the_carve_whole_and_a_broken_one_is_not_called_whole() {
    let c = config(1, recipe());
    let r = recipe();
    let streams = crate::terrain_plan::Streams::default();
    let mut comp = super::compose::compose(&c, &r, &streams);
    comp.uplands.truncate(2);
    for (m, x) in comp.uplands.iter_mut().zip([8.0, 22.0]) {
        m.cell = 0;
        m.blob.centre = [x, 16.0];
    }
    let oblique = |z: f64| 18.0 + (z - 16.0);
    let rock = |p: [f64; 2]| p[0] < 12.0 || p[0] > oblique(p[1]);
    let mut f = hand_field(&c, |p| if rock(p) { 6.0 } else { 1.0 }, |_| false);
    let table = 1.0;
    let mut site = super::stack::find_arches(&f, &r, &comp, table)[0].first().expect("fixture: an arch spans the valley").clone();
    super::stack::lay_arch(&mut f, &r, &mut site, table);
    let carved = super::carve::carve(&c, &r, &f, &[], table, 5);
    let g = f.geo;
    let crown = g.at(site.start, site.u, 0.5 * (site.span[0] + site.span[1]));
    whole(&carved.volume, &r, crown, site.top, site.u).expect("the carved arch is whole");
    assert!(site.complete(&carved.volume, &g, &r), "the audit refuses a whole arch: {:?}", site.audit(&carved.volume, &g, &r));

    let v = c.voxel_m;
    let plane = g.w * g.d;
    let nrm = [-site.u[1], site.u[0]];
    let hw = 0.5 * r.arch_width_m + 2.0 * v;
    let clear = |vol: &mut crate::generate::Volume, t0: f64, t1: f64, rows: std::ops::Range<i32>| {
        let mut t = t0;
        while t <= t1 {
            let mut l = -hw;
            while l <= hw {
                let i = g.col(g.at(g.at(site.start, site.u, t), nrm, l));
                for y in rows.clone() {
                    vol.material[y as usize * plane + i] = crate::Material::Air;
                }
                l += 0.5 * v;
            }
            t += 0.5 * v;
        }
    };
    let mid = 0.5 * (site.span[0] + site.span[1]);
    let deck_rows = ((site.crown / v).floor() as i32 - 1)..((site.top / v).round() as i32 + 2);
    let mut cut = carved.volume.clone();
    clear(&mut cut, mid - 0.25, mid + 0.25, deck_rows);
    assert!(whole(&cut, &r, [crown[0] + 0.5 * site.u[0], crown[1] + 0.5 * site.u[1]], site.top, site.u).is_err(), "fixture: the cut deck still reads whole");
    assert!(!site.complete(&cut, &g, &r), "a deck cut through at the crown passes the audit");
    let floor_row = (site.floor / v).round() as i32;
    let mut lost = carved.volume.clone();
    let near_end = site.lines.iter().map(|l| l.2).fold(f64::INFINITY, f64::min);
    clear(&mut lost, near_end - v, site.span[1] + r.arch_skew_m + r.arch_pier_m, floor_row..(site.top / v).round() as i32 + 2);
    assert!(whole(&lost, &r, crown, site.top, site.u).is_err(), "fixture: the arch with a lost abutment still reads whole");
    assert!(!site.complete(&lost, &g, &r), "an arch with one abutment gone passes the audit");
}

// ---- 4. The finished world ----------------------------------------------------------------

/// No thin free-standing wall (the round-2 ramp slab): raised ground at most ~2 m thick
/// across one axis (1 m of drop within 1 m on both sides), standing on its own. From each
/// such column, the ground joined to it at no more than 1 m under it is its body; a body that
/// reaches any column that is not thin is attached to broad ground (a spur or a ledge of a
/// mass, allowed). A body of thin columns only, at least 2 m long (8 columns) and not thin
/// both ways throughout (a spire), is a free-standing wall. Arch decks are excluded within
/// their span, skew and pier allowance of the crown. Seeds 1..=3.
#[test]
fn indep_no_thin_free_standing_wall_stands_on_the_finished_world() {
    let r = recipe();
    for seed in 1..=3 {
        let c = config(seed, recipe());
        let made = prepare(&c);
        let stack = made.report.stack.clone().unwrap();
        let (w, d) = (c.width as i64, c.depth as i64);
        let v = c.voxel_m;
        let idx = |x: i64, z: i64| (z.rem_euclid(d) * w + x.rem_euclid(w)) as usize;
        let s = |x: i64, z: i64| made.volume.surface[idx(x, z)] as f64 * v;
        let k = (1.0 / v).round() as i64;
        let rise = 1.0;
        let thin_x = |x: i64, z: i64| {
            let h = s(x, z);
            (1..=k).any(|j| s(x - j, z) <= h - rise) && (1..=k).any(|j| s(x + j, z) <= h - rise)
        };
        let thin_z = |x: i64, z: i64| {
            let h = s(x, z);
            (1..=k).any(|j| s(x, z - j) <= h - rise) && (1..=k).any(|j| s(x, z + j) <= h - rise)
        };
        let near_arch = |x: i64, z: i64| {
            let p = [(x as f64 + 0.5) * v, (z as f64 + 0.5) * v];
            stack.arch_sites.iter().any(|&(q, _, _)| {
                let dx = super::compose::wrapd(p[0] - q[0], 32.0);
                let dz = super::compose::wrapd(p[1] - q[1], 32.0);
                dx.hypot(dz) <= 0.5 * r.arch_span_m[1] + r.arch_skew_m + r.arch_pier_m
            })
        };
        let mut walls = Vec::new();
        let mut seen = vec![false; (w * d) as usize];
        for z in 0..d {
            for x in 0..w {
                if seen[idx(x, z)] || near_arch(x, z) || !(thin_x(x, z) || thin_z(x, z)) {
                    continue;
                }
                let h0 = s(x, z);
                let mut body = vec![(x, z)];
                let mut mark = rustc_hash::FxHashSet::default();
                mark.insert(idx(x, z));
                let (mut attached, mut pillar) = (false, true);
                let mut q = 0;
                while q < body.len() && body.len() <= 400 {
                    let (bx, bz) = body[q];
                    q += 1;
                    let (tx, tz) = (thin_x(bx, bz), thin_z(bx, bz));
                    if !tx && !tz {
                        attached = true;
                        break;
                    }
                    pillar &= tx && tz;
                    for (nx, nz) in [(bx + 1, bz), (bx - 1, bz), (bx, bz + 1), (bx, bz - 1)] {
                        if s(nx, nz) > h0 - rise && mark.insert(idx(nx, nz)) {
                            body.push((nx, nz));
                        }
                    }
                }
                attached |= body.len() > 400;
                for &(bx, bz) in &body {
                    seen[idx(bx, bz)] = true;
                }
                if !attached && !pillar && body.len() >= 8 {
                    walls.push((x, z, h0, body.len()));
                }
            }
        }
        assert!(walls.is_empty(), "seed {seed}: free-standing walls (x, z, top m, columns): {walls:?}");
    }
}

/// The walk gate on the finished voxels: the largest step component (0.5 m step) goes round
/// the torus both ways, and on the columns' top surfaces (a stricter graph than every support
/// face: no walking under decks) its component holds at least 85 % of the dry columns,
/// "almost the whole dry land" less room for mass tops left cliff-only by design. Seeds 1..=3.
#[test]
fn indep_the_largest_walk_holds_the_dry_land_and_wraps_both_ways() {
    for seed in 1..=3 {
        let c = config(seed, recipe());
        let made = prepare(&c);
        let routes = made.walk_routes(0.5);
        let largest = routes.first().expect("a component");
        assert!(largest.round_x && largest.round_z, "seed {seed}: the largest walk does not go round both ways: {largest:?}");
        let wet = &made.sites[0].columns;
        let n = wet.len();
        let wrap = c.wrap();
        let climb = crate::walk::climb_voxels(0.5, c.voxel_m) as i32;
        let mut parent: Vec<usize> = (0..n).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for i in 0..n {
            for j in wrap.neighbours4(i) {
                if (made.volume.surface[i] - made.volume.surface[j]).abs() <= climb {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let mut dry_in = vec![0usize; n];
        let dry = (0..n).filter(|&i| !wet[i]).count();
        for i in 0..n {
            if !wet[i] {
                let r0 = root(&mut parent, i);
                dry_in[r0] += 1;
            }
        }
        let best = *dry_in.iter().max().unwrap();
        assert!(dry > 0);
        let share = best as f64 / dry as f64;
        assert!(share >= 0.85, "seed {seed}: the largest walk holds {:.1} % of the dry land", 100.0 * share);
    }
}

// ---- 5. The tarn's water ------------------------------------------------------------------

/// The ceiling founding may not pass: the starting aquifer plus `inventory_m` over the
/// footprint (a planned lake joined to the aquifer pours what its geometry takes and never
/// more, `hydrate.rs`; under the open budget there is no sky store).
fn ceiling(c: &Config) -> f64 {
    let footprint = c.width as f64 * c.depth as f64 * c.cell_area();
    c.aquifer_volume_for_head(c.initial_aquifer_head_m) + INVENTORY_M * footprint
}

/// The tarn is declared as a sealed raised lake with the recipe's feed, the install keeps
/// it (it stands on the founded world, holding water), and founding makes no water: the
/// world stores no more than its starting aquifer and inventory, with the ledger closed.
#[test]
fn indep_the_tarn_is_sealed_and_founded_out_of_the_inventory() {
    let seed = tarn_seed();
    let c = config(seed, recipe());
    let made = prepare(&c);
    assert_eq!(made.raised.len(), 1, "one tarn declared");
    let lake = made.raised[0];
    assert!(lake.sealed, "the tarn's bed is sealed");
    assert_eq!(lake.feed_m3_per_s, recipe().tarn_feed_m3_per_s, "the declared feed is the recipe's");
    assert!(!c.closed_water_budget, "fixture: an open budget (no sky store)");
    let world = World::new(c.clone());
    let e = crate::raised::extents(&world);
    assert_eq!(e.len(), 1);
    let e = e[0].as_ref().expect("the install dropped the tarn");
    let held: f64 = e.cells.iter().map(|&i| world.view().free[i]).sum::<f64>() * c.voxel_volume();
    assert!(held > 0.0, "the tarn founded dry");
    let got = world.view().stored_m3();
    assert!(got <= ceiling(&c) * (1.0 + 1e-9), "stored {got} m3 over the aquifer + inventory {} m3", ceiling(&c));
    assert!(world.view().total_residual().abs() < 1e-8);
}

/// The feed comes only from the aquifer over the stream's floor. Against the same world
/// unfed: fed, the aquifer ends lower, by no more than the feed's rate times the time run,
/// and never stands under its floor. With both worlds' floors raised over the aquifer's
/// head, the fed world's water is the unfed world's (the feed has nothing to take). 300
/// steps; the ledger stays closed in every run.
#[test]
fn indep_the_tarn_feed_draws_only_over_the_stream_floor() {
    let seed = tarn_seed();
    let fed = recipe();
    let unfed = StackRecipe { tarn_feed_m3_per_s: 0.0, ..recipe() };
    let steps = 300;
    let run = |r: StackRecipe, raise_floor: bool| {
        let mut w = World::new(config(seed, r));
        // The stream's floor is the feed's with the Core's drawdown off; with it on the feed
        // runs to the drawdown's low-water floor (LAKE-DRAWDOWN, `lake_drawdown_tests`).
        w.config.core.drawdown = false;
        if raise_floor {
            let head = w.config.aquifer_head_m(w.aquifer_m3);
            w.config.reentry_floor_head_m = head + 1.0;
        }
        let floor = w.config.aquifer_volume_for_head(w.config.reentry_floor_head_m);
        let mut lowest = f64::INFINITY;
        for _ in 0..steps {
            w.step();
            lowest = lowest.min(w.aquifer_m3);
        }
        assert!(w.view().total_residual().abs() < 1e-6, "books: {}", w.view().total_residual());
        let free: f64 = {
            let v = w.view();
            (0..v.free.len()).filter(|&i| !v.material[i].is_solid()).map(|i| v.free[i]).sum::<f64>() * w.config().voxel_volume()
        };
        (w.aquifer_m3, free, lowest, floor, w.water_dt())
    };
    let (aq_fed, _, lowest, floor, dt) = run(fed.clone(), false);
    let (aq_unfed, _, _, _, _) = run(unfed.clone(), false);
    let most = fed.tarn_feed_m3_per_s * dt * steps as f64;
    assert!(aq_fed < aq_unfed, "the feed took nothing from the aquifer: {aq_fed} vs {aq_unfed}");
    assert!(aq_unfed - aq_fed <= most * 1.01, "the aquifer gave {} for a feed of at most {most}", aq_unfed - aq_fed);
    assert!(lowest >= floor - 1e-9, "the feed drew the aquifer under its floor: {lowest} < {floor}");
    let (aq_a, free_a, _, _, _) = run(fed, true);
    let (aq_b, free_b, _, _, _) = run(unfed, true);
    assert!((aq_a - aq_b).abs() < 1e-6 && (free_a - free_b).abs() < 1e-6, "under the floor the feed still ran: aquifer {aq_a} vs {aq_b}, free {free_a} vs {free_b}");
}

/// No tarn site (a sill must stand 50 m over the table, above every mass and the ceiling):
/// the map still prepares, declares no raised lake, runs a water course, and founds without
/// making water, with closed books.
#[test]
fn indep_with_no_tarn_site_the_map_still_founds() {
    let r = StackRecipe { tarn_min_height_m: 50.0, ..recipe() };
    let c = config(1, r);
    let made = prepare(&c);
    let stack = made.report.stack.clone().unwrap();
    assert!(stack.tarn.is_none() && made.raised.is_empty(), "a tarn where none can stand");
    assert!(!made.river.is_empty(), "no water course");
    let world = World::new(c.clone());
    assert!(crate::raised::extents(&world).is_empty());
    assert!(world.view().stored_m3() <= ceiling(&c) * (1.0 + 1e-9));
    assert!(world.view().total_residual().abs() < 1e-8);
}
