//! VINE-SLOPE-TESTS, independent pass: **latticevine only where soil cannot hold**
//! (`design/flora.md` "Latticevine", Wrysk 2026-12-14), through the cover's behaviour.
//!
//! What must hold, whatever the mechanism:
//! - a side face carries vine only where the ground's real slope is at or above
//!   `soil_hold_deg`; at 0 or less soil holds nowhere, so every open face is the vine's;
//! - a solidity change inside a face's slope reach (the ball of radius 3 round its centre)
//!   changes its verdict at the next step, covered or not; one outside it changes nothing;
//! - the threaded spread planner and the serial loops take the same faces;
//! - a sliced step drops its vines' faces that lost their ground and drops their matter as
//!   litter down the front column, in whatever slice's columns that lands;
//! - a reload keeps the cover and reaches the same verdicts as the run it was saved from.
//!
//! The slope verdict a test turns on is placed by hand: the holding angle is set between a
//! face's slope before and after an edit, read from the estimator on twin worlds (the
//! estimator's own geometry is `cubarium-voxel/tests/it/ground_slope_indep.rs`), so each
//! test asks only whether the cover follows the truth.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::{DT, Face, FaceDir, Flora, FloraConfig, Site, VineConfig, VineId, VineSeed, face_eligible, face_exposed};

use super::prep_slice;

fn set(w: &mut World, x: i64, y: u32, z: u32, m: Material) {
    w.apply(WorldCommand::SetMaterial { x, y, z, material: m });
}

/// A ring `width × height × depth`, bedrock at `y = 0`, wet soil at `y = 1..=2`, then rock
/// wherever `rock(x, y, z)` (any `y >= 1`); no rain; the soil's holding angle `hold`.
fn world(width: u32, height: u32, depth: u32, hold: f64, rock: impl Fn(u32, u32, u32) -> bool) -> World {
    let mut w = World::empty(VoxelConfig { width, height, depth, voxel_m: 0.25, seed: 11, rain_m_per_s: 0.0, soil_hold_deg: hold, ..VoxelConfig::default() });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..width {
        for z in 0..depth {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: m.field_capacity(Material::Soil) * cap });
                set(&mut w, i64::from(x), y, z, Material::Soil);
            }
        }
    }
    for x in 0..width {
        for z in 0..depth {
            for y in 1..height {
                if rock(x, y, z) {
                    set(&mut w, i64::from(x), y, z, Material::Rock);
                }
            }
        }
    }
    w
}

/// Every vine number a test leans on set explicitly (after `latticevine.rs`'s `fast`):
/// quick spread checks, an affordable spread, litter that never decomposes.
fn fast() -> FloraConfig {
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, initial_mineral: 0.0, ..FloraConfig::default() };
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: 1e-9,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        dry_spell_s: 0.5,
        wet_spell_s: 1.0,
        leaf_fall_s: 0.5,
        assimilation: 20.0,
        underside_light: 0.15,
        leaf_mass: 0.1,
        runner_mass: 0.05,
        leaf_upkeep: 0.01,
        wood_upkeep: 0.001,
        regrow_rate: 1.0,
        spread_cost: 0.2,
        spread_check_s: DT,
        sister_cost: 0.5,
        contest_threshold: 0.3,
        contest_check_s: DT,
        energy_density: 1.0,
        ..VineConfig::default()
    };
    c.litter_energy_cap = 10.0 * c.latticevine.energy_density.max(1.0);
    c
}

/// [`fast`] with no spreading and no sisters: the cover stays what the test built.
fn fixed_cover() -> FloraConfig {
    let mut c = fast();
    c.latticevine.spread_cost = 1e12;
    c.latticevine.sister_cost = 1e12;
    c
}

fn seed(flora: &mut Flora, w: &World, root: Site, first: Face) -> VineId {
    flora.seed_vine(w, VineSeed { root, first, reserve: 1.0, lineage: None }).unwrap_or_else(|| panic!("fixture: founder on {first:?} refused"))
}

fn covered(flora: &Flora, f: Face) -> bool {
    flora.view().cover.face(f).is_some()
}

fn slope(w: &World, f: Face) -> f64 {
    w.view().ground_slope_deg(f.x, f.y, f.z, f.dir.offset()).unwrap_or_else(|| panic!("fixture: no slope at {f:?}"))
}

fn set_hold(w: &mut World, deg: f64) {
    w.set_loaded_knob("world.soil_hold_deg", cubarium_voxel::registry::toml::Value::Float(deg)).expect("the holding angle changes on a loaded world");
}

/// The crate's closure rule: every stock the ledger says should be there is there.
fn assert_closed(flora: &Flora, when: &str) {
    let v = flora.view();
    for (name, got, scale) in [
        ("organic", v.organic() - v.ledger.expected_organic(), v.organic()),
        ("mineral", v.mineral() - v.ledger.expected_mineral(), v.mineral()),
        ("energy", v.energy() - v.ledger.expected_energy(), v.energy()),
    ] {
        assert!(got.abs() <= 1e-9 * scale.abs().max(1.0), "{when}: {name} residual {got:e}");
    }
}

/// A rock cliff `x = 6..16`, `y = 1..=top`, across every `z`: its west faces look `-x` at
/// `x = 6`, their feet the soil at `(5, 2, z)`.
fn cliff(top: u32) -> impl Fn(u32, u32, u32) -> bool {
    move |x, y, _| (6..16).contains(&x) && y <= top
}

fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

// ------------------------------------------------------------- the kept verdicts

/// A covered face keeps its verdict while the terrain moves outside its slope's reach, and
/// loses it at the next step when a cell inside the reach changes. The near cell is three
/// voxels out along the face's normal, the reach's far edge (`(3, 3, 1)` from the face of
/// `(6, 3, 1)` looking `-x`: its centre 2.5 voxels from the face's centre); the far cell is
/// four out, which the ball never reads. The holding angle sits halfway between the face's
/// slope before and after the near cell is filled, so only a fresh verdict drops it.
#[test]
fn a_cell_filled_at_the_edge_of_a_faces_reach_drops_it_one_beyond_does_not() {
    let f = wf(3, 1);
    let (near, far) = ((3, 3, 1), (2, 3, 1));
    let a0 = slope(&world(24, 16, 3, 45.0, cliff(5)), f);
    let mut twin = world(24, 16, 3, 45.0, cliff(5));
    set(&mut twin, near.0, near.1, near.2, Material::Rock);
    let a1 = slope(&twin, f);
    set(&mut twin, far.0, far.1, far.2, Material::Rock);
    assert!(a0 - a1 > 1e-3, "fixture: filling the near cell must make the face gentler ({a0} -> {a1})");
    assert!((slope(&twin, f) - a1).abs() < 1e-12, "fixture: the far cell is outside the face's reach");
    let hold = 0.5 * (a0 + a1);

    let mut w = world(24, 16, 3, hold, cliff(5));
    let mut flora = Flora::new(fixed_cover());
    seed(&mut flora, &w, Site { x: 5, y: 2, z: 1 }, f);
    for _ in 0..3 {
        flora.step(&mut w);
    }
    assert!(covered(&flora, f), "fixture: steeper than the holding angle, the face is the vine's");

    set(&mut w, far.0, far.1, far.2, Material::Rock);
    assert!(face_eligible(&w.view(), f), "fixture: still the vine's after the far fill");
    flora.step(&mut w);
    flora.step(&mut w);
    assert!(covered(&flora, f), "a fill four voxels out leaves the face covered");

    set(&mut w, near.0, near.1, near.2, Material::Rock);
    assert!(face_exposed(&w.view(), f) && !face_eligible(&w.view(), f), "fixture: open, but soil's now");
    flora.step(&mut w);
    assert!(!covered(&flora, f), "a fill three voxels out, inside the reach, drops the face at the next step");
    assert_closed(&flora, "after the drop");
}

/// A bare face a vine's spread checks read as soil's ground becomes the vine's when a cell
/// inside its reach changes, and the vine takes it. The face is the cliff top's `wf(5, 1)`,
/// with a loose block of rock at `(3, 6, 1)` in front of and above it (its centre 2.5 out
/// along the normal and 1 up: inside the ball), which takes open air from in front of the
/// face and makes it read gentler. Digging the block out steepens it again. The holding
/// angle sits halfway between, under the slopes of the faces the vine stands on.
#[test]
fn a_bare_face_read_as_gentle_is_taken_once_a_dig_in_its_reach_steepens_it() {
    let t = wf(5, 1);
    let block = (3, 6, 1);
    let with_block = |x: u32, y: u32, z: u32| cliff(5)(x, y, z) || (x, y, z) == block;
    let (before, after) = (world(24, 16, 3, 45.0, with_block), world(24, 16, 3, 45.0, cliff(5)));
    let (t0, t1) = (slope(&before, t), slope(&after, t));
    assert!(t1 - t0 > 1e-3, "fixture: the dig must steepen the top face ({t0} -> {t1})");
    let hold = 0.5 * (t0 + t1);
    for f in [wf(3, 1), wf(4, 1)] {
        assert!(slope(&before, f) >= hold && slope(&after, f) >= hold, "fixture: {f:?} is the vine's throughout ({} / {} vs {hold})", slope(&before, f), slope(&after, f));
    }

    let mut w = world(24, 16, 3, hold, with_block);
    let mut flora = Flora::new(fast());
    let id = seed(&mut flora, &w, Site { x: 5, y: 2, z: 1 }, wf(3, 1));
    assert!(flora.cover_face(&w, id, wf(4, 1), 1.0), "fixture: the middle face");
    for _ in 0..20 {
        flora.step(&mut w);
    }
    assert!(covered(&flora, wf(4, 1)), "fixture: the vine holds the face under the target");
    assert!(!covered(&flora, t), "soil's ground is not taken");
    assert_eq!(flora.cover.rt.steep.get(&t), Some(&false), "fixture: the spread checks read and kept the target as soil's");

    set(&mut w, i64::from(block.0), block.1, block.2, Material::Air);
    assert!(face_eligible(&w.view(), t), "fixture: the vine's ground now");
    let mut took = None;
    for k in 0..40 {
        flora.step(&mut w);
        if covered(&flora, t) {
            took = Some(k);
            break;
        }
    }
    assert!(took.is_some(), "the steepened face was never taken in 40 steps: a stale verdict");
    assert_closed(&flora, "after the take");
}

// ------------------------------------------------------- serial and threaded agree

/// A cliff on slabs `z = 0..=4` with, beside it on `z = 5..=11`, a staircase rising east from
/// the same plane in one-voxel steps three deep: the cliff's west faces are the vine's, the
/// stair's risers away from it soil's. Founders on every cliff-foot face that takes one
/// spread for 60 steps.
fn mixed() -> (World, Flora) {
    let rock = |x: u32, y: u32, z: u32| {
        if z <= 4 {
            (6..14).contains(&x) && y <= 9
        } else {
            x >= 6 && x < 30 && y <= 3 + (x - 6) / 3
        }
    };
    let w = world(32, 16, 12, 45.0, rock);
    let mut flora = Flora::new(fast());
    let mut rooted = 0;
    for z in 0..=4 {
        rooted += usize::from(flora.seed_vine(&w, VineSeed { root: Site { x: 5, y: 2, z }, first: wf(3, z), reserve: 1.0, lineage: None }).is_some());
    }
    assert!(rooted >= 2, "fixture: {rooted} founders rooted");
    (w, flora)
}

fn cover_list(flora: &Flora) -> Vec<(Face, VineId)> {
    let mut v: Vec<(Face, VineId)> = flora.view().cover.faces().iter().map(|c| (c.face, c.owner)).collect();
    v.sort_unstable();
    v
}

#[test]
fn the_threaded_spread_planner_takes_the_serial_loops_faces_with_the_rule_on() {
    let run = |serial: bool, threads: usize| {
        let (mut w, mut flora) = mixed();
        crate::step::with_test_pieces(serial, 1, || {
            for _ in 0..60 {
                flora.step_with(&mut w, threads);
            }
        });
        (w, flora)
    };
    let (w, reference) = run(true, 1);
    let want = cover_list(&reference);
    assert!(want.len() > 8, "fixture: the founders spread ({} faces)", want.len());
    let view = w.view();
    for &(f, _) in &want {
        assert!(face_eligible(&view, f), "serial: {f:?} covered where soil holds ({:?} degrees)", view.ground_slope_deg(f.x, f.y, f.z, f.dir.offset()));
    }
    // The rule had something to refuse: an open riser next to the cover that soil holds.
    let mut nbuf = Vec::new();
    let refused = want.iter().any(|&(f, _)| {
        super::neighbours(view.config, f, &mut nbuf);
        nbuf.iter().any(|&n| !n.dir.is_underside() && face_exposed(&view, n) && !face_eligible(&view, n))
    });
    assert!(refused, "fixture: the cover reached a gentle open face it had to leave");
    for threads in [1, 4] {
        let (_, threaded) = run(false, threads);
        let got = cover_list(&threaded);
        let only_got: Vec<_> = got.iter().filter(|e| !want.contains(e)).collect();
        let only_want: Vec<_> = want.iter().filter(|e| !got.contains(e)).collect();
        assert!(only_got.is_empty() && only_want.is_empty(), "planned spread on {threads} threads: only threaded {only_got:?}, only serial {only_want:?}");
    }
}

// --------------------------------------------------------------- the sliced prep

/// Two slices in bands of `x` (`x < 12` slice 0). A wall at `z = 2..=5` looks `-z` at
/// `z = 2`: tall (`y <= 9`) for `x = 12..=20`, a one-voxel step (`y <= 3`) west of it. A vine
/// rooted at `(16, 2, 1)` (slice 1) covers its foot row from `x = 16` west to `x = 8` while soil
/// holds nowhere. Then the holding angle goes to 45: the faces the estimator now calls soil's
/// (the step's at least) must go. On slice 0's prep nothing of the vine moves; on slice 1's
/// each such face is dropped and its matter is litter on the soil under the air in front of
/// it, `(x, 2, 1)`: for the step's faces slice 0's columns, not the root's.
#[test]
fn a_sliced_prep_drops_its_vines_soil_faces_as_litter_in_another_slices_columns() {
    let rock = |x: u32, y: u32, z: u32| z >= 2 && ((12..=20).contains(&x) && y <= 9 || (5..12).contains(&x) && y <= 3);
    let mut w = world(24, 16, 6, 0.0, rock);
    let mut flora = Flora::new(fast());
    let face = |x: u32| Face::new(x, 3, 2, FaceDir::NegZ);
    let root = Site { x: 16, y: 2, z: 1 };
    let id = seed(&mut flora, &w, root, face(16));
    let row: Vec<Face> = (8..16).rev().map(face).collect();
    for &f in &row {
        assert!(flora.cover_face(&w, id, f, 0.8), "fixture: {f:?}");
    }
    for (k, cf) in flora.cover.faces.iter_mut().enumerate() {
        cf.nectar = 0.01 * (k + 1) as f64;
        cf.fruit = 0.02 * (k + 1) as f64;
    }
    let map = crate::spread::SliceMap::new(2, 0, w.config().wrap());
    assert_eq!((map.slice_of(16, 1), map.slice_of(11, 1)), (1, 0), "fixture: the slice line");
    prep_slice(&mut flora, &w, &map, 1, 2);
    assert_eq!(flora.cover.faces.len(), 9, "fixture: nothing lost while soil holds nowhere");

    set_hold(&mut w, 45.0);
    let view = w.view();
    assert!(face_eligible(&view, face(16)), "fixture: the root's face on the tall wall stays the vine's");
    let lost: Vec<Face> = row.iter().copied().filter(|&f| !face_eligible(&view, f)).collect();
    assert!(lost.iter().any(|f| f.x < 12), "fixture: some of the step's faces are soil's at 45 ({lost:?})");
    let vc = &flora.config.latticevine;
    let drops: Vec<(Face, Site, f64, f64)> = lost
        .iter()
        .map(|&f| {
            let cf = *flora.view().cover.face(f).unwrap();
            let site = Site { x: f.x, y: 2, z: 1 };
            let pre = flora.view().ground_at(site).map_or(0.0, |g| g.litter);
            (f, site, cf.leafiness * vc.leaf_mass + vc.runner_mass + cf.nectar + cf.fruit, pre)
        })
        .collect();
    // The nectar and fruit poked in above were never booked, so the books carry that gap; the
    // drop must not move it.
    let gap = |fl: &Flora| fl.view().organic() - fl.view().ledger.expected_organic();
    let (organic0, removed0, faces0, gap0) = (flora.view().organic(), flora.ledger.removed_organic_out, flora.cover.faces.len(), gap(&flora));

    prep_slice(&mut flora, &w, &map, 0, 2);
    assert_eq!(flora.cover.faces.len(), faces0, "slice 0's prep leaves slice 1's vine alone");

    prep_slice(&mut flora, &w, &map, 1, 2);
    assert_eq!(flora.cover.faces.len(), faces0 - lost.len(), "exactly the soil's faces dropped");
    for &(f, site, organic, pre) in &drops {
        assert!(!covered(&flora, f), "{f:?} dropped");
        let got = flora.view().ground_at(site).map_or(0.0, |g| g.litter) - pre;
        assert!((got - organic).abs() <= 1e-12, "{f:?}: litter at {site:?} (slice {}) rose {got}, its matter {organic}", map.slice_of(site.x, site.z));
    }
    assert!((flora.view().organic() - organic0).abs() <= 1e-12 * organic0.max(1.0), "nothing left the world");
    assert_eq!(flora.ledger.removed_organic_out, removed0, "nothing booked out");
    assert!((gap(&flora) - gap0).abs() <= 1e-12 * organic0.max(1.0), "the drop is booked: residual {gap0} -> {}", gap(&flora));
}

// ------------------------------------------------------------- save and reload

/// The cover saved mid-run and loaded back holds the same faces; then the same near fill as
/// the cache test, in both the continuing run and the reloaded one, drops the same faces at
/// the next step: those the estimator says soil now holds, and no others.
#[test]
fn a_reload_keeps_the_cover_and_reaches_the_same_verdicts() {
    let cell = (3, 3, 1);
    let a0 = slope(&world(24, 16, 3, 45.0, cliff(8)), wf(3, 1));
    let mut twin = world(24, 16, 3, 45.0, cliff(8));
    set(&mut twin, cell.0, cell.1, cell.2, Material::Rock);
    let a1 = slope(&twin, wf(3, 1));
    assert!(a0 - a1 > 1e-3, "fixture: the fill makes the foot gentler ({a0} -> {a1})");
    let hold = 0.5 * (a0 + a1);

    let mut w = world(24, 16, 3, hold, cliff(8));
    let mut flora = Flora::new(fixed_cover());
    let id = seed(&mut flora, &w, Site { x: 5, y: 2, z: 1 }, wf(3, 1));
    for y in 4..=7 {
        assert!(flora.cover_face(&w, id, wf(y, 1), 1.0), "fixture: {:?}", wf(y, 1));
    }
    for _ in 0..3 {
        flora.step(&mut w);
    }
    let saved = crate::snapshot::encode(&flora);
    let mut back = crate::snapshot::decode_in_world(&saved, &w).expect("its own format");
    assert_eq!(cover_list(&back), cover_list(&flora), "the reload keeps the covered faces");
    assert_eq!(cover_list(&flora).len(), 5, "fixture: five faces covered");

    set(&mut w, cell.0, cell.1, cell.2, Material::Rock);
    let view = w.view();
    let want: Vec<Face> = cover_list(&flora).into_iter().map(|(f, _)| f).filter(|&f| face_eligible(&view, f)).collect();
    assert!(!face_eligible(&view, wf(3, 1)), "fixture: the foot is soil's after the fill");
    let mut w2 = w.clone();
    flora.step(&mut w);
    back.step(&mut w2);
    let faces = |fl: &Flora| cover_list(fl).into_iter().map(|(f, _)| f).collect::<Vec<_>>();
    assert_eq!(faces(&flora), want, "the continuing run keeps exactly the vine's faces");
    assert_eq!(faces(&back), want, "the reloaded run reaches the same verdicts");
}

// ----------------------------------------------------- soil holding nowhere

/// With the holding angle at 0, soil holds nowhere: a gentle staircase's risers
/// (one voxel high, treads two deep, about 27 degrees) are the vine's, a founder on the
/// bottom one roots and keeps it step after step, as before the rule. At the shipped 45 the
/// same riser is refused (the fixture is a staircase the rule does change).
#[test]
fn with_soil_holding_nowhere_a_gentle_staircase_riser_is_still_covered() {
    let stair = |x: u32, y: u32, _z: u32| x >= 6 && x < 30 && y <= 3 + (x - 6) / 2;
    let first = Face::new(6, 3, 1, FaceDir::NegX);
    let root = Site { x: 5, y: 2, z: 1 };
    let shipped = world(32, 16, 3, 45.0, stair);
    assert!(face_exposed(&shipped.view(), first) && !face_eligible(&shipped.view(), first), "fixture: a gentle riser, soil's at 45");
    assert!(Flora::new(fixed_cover()).seed_vine(&shipped, VineSeed { root, first, reserve: 1.0, lineage: None }).is_none());

    for hold in [0.0] {
        let mut w = world(32, 16, 3, hold, stair);
        let view = w.view();
        for k in 0..5u32 {
            let r = Face::new(6 + 2 * k, 3 + k, 1, FaceDir::NegX);
            assert!(face_eligible(&view, r), "hold {hold}: riser {r:?} is the vine's");
        }
        let mut flora = Flora::new(fixed_cover());
        seed(&mut flora, &w, root, first);
        for _ in 0..40 {
            flora.step(&mut w);
        }
        assert!(covered(&flora, first), "hold {hold}: the riser stays covered");
        assert_eq!(flora.ledger.vine_faces_lost, 0, "hold {hold}: nothing dropped");
    }
}

