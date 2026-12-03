//! CARCASS, the independent pass: an ordinary death lays the corpse over the supported
//! faces its body's footprint disc covers. These cases come from the requirement and from
//! conservation as **both layers' books** see it, not from the corpse's shares alone, and
//! from poses and readers the implementer's file (`carcass_spread_tests.rs`) leaves out.
//!
//! REMAINS: a death now lays a remains record that sheds to these faces as it rots and lands
//! its last on them when it is spent; every case here ends the record at once
//! ([`crate::remains::end_all`]) so the faces receive the whole corpse, and a kill, on the
//! one path, lands exactly as an ordinary death does.
//!
//! The fixture plain is 0.25 m voxels with every support face at `y = 2` (bedrock at
//! `y = 0`). A grown frondgrazer's disc, centred on a column, overlaps that column and its
//! eight neighbours (asserted where a case leans on it).

use super::act::{corpse_contents, corpse_faces};
use super::deaths::depart;
use super::predation_fixture::{animal, assert_closes, clock_off, place, plain_of_height, SURFACE_Y, VOXEL_M};
use crate::{Actions, Command, Departure, Fauna, FaunaConfig, Food, Founder, MobilityMode, Pose, Scripted, Senses, StartingStores, WallClimb};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Provision, Site, Taken};

const ADULT: StartingStores = StartingStores { body: 1.0, reserve: 0.5 };
const Y: u32 = SURFACE_Y;

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for p in &mut c.founders {
        p.core.lifespan_median_s = 0.0;
    }
    c
}

fn new_fauna() -> Fauna {
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    f
}

fn still() -> Box<Scripted> {
    Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))
}

/// One body of `founder` at the centre of column `(x, z)` on the fixture plain's surface.
fn add(fauna: &mut Fauna, world: &World, founder: Founder, x: u32, z: u32) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: ADULT, heading_rad: 0.0 }), "introducing a {}", founder.name());
    let id = fauna.animals().iter().map(|a| a.id).max().expect("just introduced");
    place(fauna, id, (f64::from(x) + 0.5) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M, 0.0);
    assert!(fauna.set_controller(id, still()));
    id
}

fn index(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("alive")
}

/// Old age for every body in `ids`, in one departure (the step hands it id order).
fn die_together(fauna: &mut Fauna, world: &World, flora: &mut Flora, ids: &[u64]) -> Vec<Taken> {
    let mut ids = ids.to_vec();
    ids.sort();
    let want: Vec<Taken> = ids.iter().map(|&id| corpse_contents(&fauna.animals()[index(fauna, id)])).collect();
    let dying: Vec<(usize, Departure)> = ids.iter().map(|&id| (index(fauna, id), Departure::Aged)).collect();
    fauna.lane(|cx| depart(cx, &world.view(), flora, dying));
    crate::remains::end_all(fauna, flora);
    for &id in &ids {
        assert!(fauna.view().animal(id).is_none(), "body {id} is gone");
    }
    want
}

fn die(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) -> Taken {
    die_together(fauna, world, flora, &[id])[0]
}

fn kill(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) -> Taken {
    let i = index(fauna, id);
    let want = corpse_contents(&fauna.animals()[i]);
    fauna.lane(|cx| super::kill(cx, flora, i, Departure::Killed { by: Founder::Lanternjaw }, Some(&world.view())));
    crate::remains::end_all(fauna, flora);
    want
}

fn carrion_at(flora: &Flora, s: Site) -> f64 {
    flora.view().ground_at(s).map_or(0.0, |g| g.carrion)
}

fn carrion_faces(flora: &Flora) -> Vec<Site> {
    flora.view().ground.iter().filter(|g| g.carrion > 0.0).map(|g| g.site).collect()
}

fn ground_carrion(flora: &Flora) -> f64 {
    flora.view().ground.iter().map(|g| g.carrion).sum()
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-12 * want.abs().max(1e-9), "{what}: {got} against {want}");
}

/// The plant layer's own books close: what it holds is what its ledger expects.
fn assert_flora_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!((held - expected).abs() <= 1e-12 * held.abs().max(1e-6), "{when}: flora {what} holds {held}, its ledger expects {expected}");
    }
}

/// Everything the corpse held reached the plant layer, to the bit, and nothing was refused.
fn assert_received(fauna: &Fauna, flora: &Flora, want: Taken) {
    let l = &flora.view().ledger;
    assert_eq!(l.deposited_organic_in.to_bits(), want.organic.to_bits(), "organic received");
    assert_eq!(l.deposited_mineral_in.to_bits(), want.mineral.to_bits(), "mineral received");
    assert_eq!(l.deposited_energy_in.to_bits(), want.energy.to_bits(), "energy received");
    assert_eq!(fauna.ledger.removed_organic_out, 0.0, "nothing refused");
    assert_eq!(fauna.ledger.removed_mineral_out, 0.0, "nothing refused");
}

/// The mineral in both layers together.
fn world_mineral(fauna: &Fauna, flora: &Flora) -> f64 {
    fauna.view().mineral() + flora.view().mineral()
}

/// A flat soil plain like the fixture's, `width × depth` at 0.25 m, on `topology`.
fn plain_on(width: u32, depth: u32, topology: Topology) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: VOXEL_M,
        seed: 7,
        topology,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Columns `(i, j)` (unwrapped, in voxels) that a disc of radius `r_vox` centred at
/// `(cx, cz)` (voxels) strictly overlaps: plain geometry, the test's own reference.
fn disc_columns(cx: f64, cz: f64, r_vox: f64) -> Vec<(i64, i64)> {
    let reach = r_vox.ceil() as i64 + 1;
    let (ci, cj) = (cx.floor() as i64, cz.floor() as i64);
    let mut out = Vec::new();
    for i in ci - reach..=ci + reach {
        for j in cj - reach..=cj + reach {
            let dx = if cx < i as f64 { i as f64 - cx } else if cx > (i + 1) as f64 { cx - (i + 1) as f64 } else { 0.0 };
            let dz = if cz < j as f64 { j as f64 - cz } else if cz > (j + 1) as f64 { cz - (j + 1) as f64 } else { 0.0 };
            if dx * dx + dz * dz < r_vox * r_vox {
                out.push((i, j));
            }
        }
    }
    out
}

fn radius(fauna: &Fauna, id: u64) -> f64 {
    crate::body_of(&fauna.config, &animal(fauna, id)).expect("a founder").footprint_radius()
}

fn assert_three_by_three(fauna: &Fauna, id: u64) {
    let r = radius(fauna, id);
    assert!(r > 0.5 * VOXEL_M * 2f64.sqrt() && r < 1.5 * VOXEL_M, "precondition: a 3 × 3 disc, r = {r}");
}

// ---------------------------------------------------------------------------------------
// The world's mineral books.

/// **Spreading a corpse provisions every brand-new ground face it touches.** Under the
/// default lazy provisioning a face's first deposit brings `initial_mineral` in from
/// outside (`seeded_mineral_in`), so the world's mineral (both layers) after an ordinary
/// death is what it was plus `initial_mineral` for every ground face the death created:
/// nine on fresh flat ground, and (REMAINS, one path for every dead body) the same nine for a
/// kill of the same body on the same face. The books still close in each layer: the import is
/// booked, not lost or invented.
#[test]
fn a_spread_death_imports_seed_mineral_once_per_new_ground_face_and_both_books_close() {
    let seed_mineral = 0.75; // explicit, not the default
    let run = |spread: bool| {
        let world = clock_off(7);
        let mut fc = FloraConfig::default();
        fc.initial_mineral = seed_mineral;
        assert_eq!(fc.provision, Provision::Lazy, "precondition: lazy provisioning");
        let mut flora = Flora::new(fc);
        let mut fauna = new_fauna();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        assert_three_by_three(&fauna, id);
        let (g0, s0, m0) = (flora.view().ground.len(), flora.view().ledger.seeded_mineral_in, world_mineral(&fauna, &flora));
        let corpse = if spread { die(&mut fauna, &world, &mut flora, id) } else { kill(&mut fauna, &world, &mut flora, id) };
        let (g1, s1, m1) = (flora.view().ground.len(), flora.view().ledger.seeded_mineral_in, world_mineral(&fauna, &flora));
        let new_faces = g1 - g0;
        near(s1 - s0, seed_mineral * new_faces as f64, "seed mineral booked per new face");
        assert!(((m1 - m0) - (s1 - s0)).abs() <= 1e-12 * m1.abs().max(1.0), "the world's mineral moved by {} against the seed import {}", m1 - m0, s1 - s0);
        assert_flora_closes(&flora, "after the death");
        assert_closes(&fauna, "after the death");
        (new_faces, s1 - s0, corpse.mineral)
    };
    let (spread_faces, spread_seed, corpse_mineral) = run(true);
    let (kill_faces, kill_seed, _) = run(false);
    assert_eq!(spread_faces, 9, "a 3 × 3 footprint on fresh ground makes nine ground faces");
    assert_eq!(kill_faces, 9, "a kill lands on the same footprint");
    let extra = spread_seed - kill_seed;
    near(extra, 0.0, "a kill imports what an ordinary death does");
    eprintln!(
        "CARCASS mineral: initial_mineral {seed_mineral} -> spread imports {spread_seed} over {spread_faces} faces, one face {kill_seed}; extra {extra} = {:.3} corpses' mineral (corpse mineral {corpse_mineral}); default initial_mineral {}",
        extra / corpse_mineral,
        FloraConfig::default().initial_mineral
    );
}

/// The same death with the world's faces provisioned at creation imports nothing: the
/// world's mineral is the same before and after, and the books close.
#[test]
fn with_every_face_provisioned_at_creation_a_spread_death_imports_no_mineral() {
    let world = clock_off(7);
    let mut fc = FloraConfig::default();
    fc.initial_mineral = 0.75;
    fc.provision = Provision::AtCreation;
    let mut flora = Flora::in_world(&world, fc);
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    let (s0, m0) = (flora.view().ledger.seeded_mineral_in, world_mineral(&fauna, &flora));
    assert!(s0 > 0.0, "precondition: the faces are provisioned");
    die(&mut fauna, &world, &mut flora, id);
    assert_eq!(flora.view().ledger.seeded_mineral_in, s0, "no new seed mineral");
    near(world_mineral(&fauna, &flora), m0, "the world's mineral");
    assert_eq!(carrion_faces(&flora).len(), 9);
    assert_flora_closes(&flora, "after the death");
    assert_closes(&fauna, "after the death");
}

// ---------------------------------------------------------------------------------------
// Poses.

/// On a torus both seams wrap: a body at the corner column `(0, 0)` lands on the nine faces
/// round it, the far row and the far column included. On a ring the `z` edge is a wall:
/// the row past it takes nothing and the six faces this side share the whole corpse.
#[test]
fn at_the_corner_of_a_torus_both_seams_wrap_and_a_rings_z_edge_takes_nothing_past_it() {
    let n = 16u32;
    for topology in [Topology::Torus, Topology::Ring] {
        let world = plain_on(n, n, topology);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        let id = add(&mut fauna, &world, Founder::Browser, 0, 0);
        assert_three_by_three(&fauna, id);
        let want = die(&mut fauna, &world, &mut flora, id);
        let zs: Vec<u32> = if topology == Topology::Torus { vec![0, 1, n - 1] } else { vec![0, 1] };
        let mut expect: Vec<Site> = [0, 1, n - 1].iter().flat_map(|&x| zs.iter().map(move |&z| Site { x, y: Y, z })).collect();
        expect.sort();
        assert_eq!(carrion_faces(&flora), expect, "{topology:?}");
        for &s in &expect {
            near(carrion_at(&flora, s), want.organic / expect.len() as f64, &format!("{topology:?} share at {s:?}"));
        }
        assert_received(&fauna, &flora, want);
        assert_flora_closes(&flora, "after the death");
        assert_closes(&fauna, "after the death");
    }
}

/// On a slope each column gives the face a body standing there would stand on: a column
/// one step up gives its raised face, one step down its lowered face, a column under a
/// low roof the floor under the roof (not the roof's top), and a column beyond the step
/// either way nothing.
#[test]
fn on_a_slope_each_column_gives_its_face_within_the_step_and_none_beyond_it() {
    let mut world = plain_of_height(DayClock { mode: DayMode::Off, ..DayClock::default() }, 7, 8);
    let mut fauna = new_fauna();
    let step = fauna.config.founder(Founder::Browser).step_limits(VOXEL_M);
    assert!(step.up == 1 && step.down == 1, "precondition: the grazer's step is one voxel each way here: {step:?}");
    let set = |w: &mut World, x: i64, y: u32, z: u32, m: Material| w.apply(WorldCommand::SetMaterial { x, y, z, material: m });
    // x = 7, z = 5..=6: one down (face y = 1).
    for z in 5..=6 {
        set(&mut world, 7, 2, z, Material::Air);
    }
    // x = 7, z = 7: two down (face y = 0, the bedrock): beyond the step.
    for y in 1..=2 {
        set(&mut world, 7, y, 7, Material::Air);
    }
    // x = 9, z = 6..=7: one up (face y = 3).
    for z in 6..=7 {
        set(&mut world, 9, 3, z, Material::Rock);
    }
    // x = 9, z = 5: two up (face y = 4): beyond the step.
    for y in 3..=4 {
        set(&mut world, 9, y, 5, Material::Rock);
    }
    // x = 8, z = 7: a roof two voxels over the floor (faces y = 2 and y = 4).
    set(&mut world, 8, 4, 7, Material::Rock);
    let mut flora = Flora::new(FloraConfig::default());
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    let want = die(&mut fauna, &world, &mut flora, id);
    let mut expect = vec![
        Site { x: 7, y: 1, z: 5 },
        Site { x: 7, y: 1, z: 6 },
        Site { x: 8, y: Y, z: 5 },
        Site { x: 8, y: Y, z: 6 },
        Site { x: 8, y: Y, z: 7 },
        Site { x: 9, y: 3, z: 6 },
        Site { x: 9, y: 3, z: 7 },
    ];
    expect.sort();
    assert_eq!(carrion_faces(&flora), expect);
    for &s in &expect {
        near(carrion_at(&flora, s), want.organic / 7.0, &format!("share at {s:?}"));
    }
    assert_received(&fauna, &flora, want);
    assert_flora_closes(&flora, "after the death");
    assert_closes(&fauna, "after the death");
}

/// Off the ground: a littershredder hanging on a cliff on its way down (its pose over the
/// lower column, its `site` the face it climbed from) lands whole on the face it climbed
/// from, nothing in the cliff's column; a bellwing dying in flight a metre up lands whole
/// on the support face below it. Both conserved.
#[test]
fn a_climber_on_a_cliff_and_a_flyer_aloft_land_whole_on_their_own_face() {
    // The climber.
    let mut world = clock_off(7);
    for y in 1..=2 {
        world.apply(WorldCommand::SetMaterial { x: 11, y, z: 4, material: Material::Air });
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Blind, 10, 4);
    let from = Site { x: 10, y: Y, z: 4 };
    let r = radius(&fauna, id);
    {
        let mut a = fauna.body_mut(id);
        a.pose.x = 11.0 * VOXEL_M + r * (1.0 + 1e-6); // hanging beside the cliff, over x = 11
        a.mobility.climb = Some(WallClimb { ascending: false, from, to: Site { x: 11, y: 0, z: 4 }, dir: (1, 0), progress_m: 0.2, rise_m: 2.0 * VOXEL_M });
    }
    let want = die(&mut fauna, &world, &mut flora, id);
    assert_eq!(carrion_faces(&flora), vec![from]);
    assert_eq!(carrion_at(&flora, from), want.organic);
    assert_received(&fauna, &flora, want);
    assert_closes(&fauna, "after the climber's death");

    // The flyer.
    let world = clock_off(7);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Bellwing, 8, 6);
    {
        let mut a = fauna.body_mut(id);
        a.mobility.mode = MobilityMode::Fly;
        a.pose.y_m = 3.0 * VOXEL_M + 1.0;
    }
    let want = die(&mut fauna, &world, &mut flora, id);
    let below = Site { x: 8, y: Y, z: 6 };
    assert_eq!(carrion_faces(&flora), vec![below]);
    assert_eq!(carrion_at(&flora, below), want.organic);
    assert_received(&fauna, &flora, want);
    assert_closes(&fauna, "after the flyer's death");
}

/// The body's own face no longer a support face (the column dug out under it before it
/// died) while its neighbours are: the body lies on what holds it now (REMAINS: it comes down
/// its own column as a live body would, or rests on its supported neighbours), so every share
/// lands on a support face and none in the air over the hole; the whole body is received, and
/// both layers' books close through the plant layer's next step with nothing to book out.
/// (Until REMAINS-FIX the own face took a share into the air and the plant step booked it out
/// as removed.)
#[test]
fn an_unsupported_own_face_sheds_only_to_faces_that_hold_the_body() {
    let mut world = clock_off(7);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    for y in 1..=2 {
        world.apply(WorldCommand::SetMaterial { x: 8, y, z: 6, material: Material::Air });
    }
    let own = Site { x: 8, y: Y, z: 6 };
    assert!(!world.view().is_support(8, Y, 6), "precondition: the own face is gone");
    let want = die(&mut fauna, &world, &mut flora, id);
    let faces = carrion_faces(&flora);
    assert!(!faces.is_empty(), "the body landed somewhere");
    for f in &faces {
        assert!(world.view().is_support(i64::from(f.x), f.y, f.z), "a share on {f:?}, which holds nothing: {faces:?}");
    }
    assert_eq!(carrion_at(&flora, own), 0.0, "nothing shed into the air over the hole");
    assert_received(&fauna, &flora, want);
    let removed0 = flora.view().ledger.removed_organic_out;
    flora.step(&mut world);
    assert_eq!(flora.view().ledger.removed_organic_out, removed0, "no share to book out");
    assert_flora_closes(&flora, "after the plant step");
    assert_closes(&fauna, "after the death");
}

// ---------------------------------------------------------------------------------------
// Order.

/// Three grown grazers on overlapping footprints dying in one departure: every face holds
/// the sum of the ninths of the bodies whose 3 × 3 block covers it (a death does not see
/// the carrion an earlier one left), and it is the same whichever body has the lower id.
#[test]
fn overlapping_deaths_in_one_tick_add_their_shares_whatever_their_order() {
    let spots = [(8u32, 6u32), (9, 6), (9, 7)];
    let run = |order: &[usize]| {
        let world = clock_off(7);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        let ids: Vec<u64> = order.iter().map(|&k| add(&mut fauna, &world, Founder::Browser, spots[k].0, spots[k].1)).collect();
        // The corpse each spot left, whichever id it had.
        let mut by_spot = [Taken::default(); 3];
        for (&k, &id) in order.iter().zip(&ids) {
            by_spot[k] = corpse_contents(&animal(&fauna, id));
        }
        die_together(&mut fauna, &world, &mut flora, &ids);
        // Every body gone, the fauna holds zero: its ledger's residual is judged against
        // what passed through it (three corpses' worth of sums), not against zero.
        let v = fauna.view();
        for (held, expected, through, what) in [
            (v.organic(), v.ledger.expected_organic(), fauna.ledger.deposited_organic_out, "organic"),
            (v.mineral(), v.ledger.expected_mineral(), fauna.ledger.deposited_mineral_out, "mineral"),
            (v.energy(), v.ledger.expected_energy(), fauna.ledger.deposited_energy_out, "energy"),
        ] {
            assert!((held - expected).abs() <= 1e-12 * through, "fauna {what}: holds {held}, ledger expects {expected}, {through} passed through");
        }
        assert_flora_closes(&flora, "after the deaths");
        (flora.view().ground.iter().map(|g| (g.site, g.carrion, g.carrion_mineral)).collect::<Vec<_>>(), by_spot)
    };
    let (a, corpses) = run(&[0, 1, 2]);
    let (b, _) = run(&[2, 0, 1]);
    for (&(x, z), c) in spots.iter().zip(&corpses) {
        assert!(c.organic > 0.0, "precondition: a corpse at ({x}, {z})");
    }
    for (x, z) in (7..=10u32).flat_map(|x| (5..=8u32).map(move |z| (x, z))) {
        let want: f64 = spots
            .iter()
            .zip(&corpses)
            .filter(|(s, _)| x.abs_diff(s.0) <= 1 && z.abs_diff(s.1) <= 1)
            .map(|(_, c)| c.organic / 9.0)
            .sum();
        let at = |g: &[(Site, f64, f64)]| g.iter().find(|e| e.0 == Site { x, y: Y, z }).map_or(0.0, |e| e.1);
        near(at(&a), want, &format!("({x}, {z}) one order"));
        near(at(&b), want, &format!("({x}, {z}) the other order"));
    }
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert_eq!(p.0, q.0);
        near(p.1, q.1, "organic, either order");
        near(p.2, q.2, "mineral, either order");
    }
}

// ---------------------------------------------------------------------------------------
// Shares.

/// Awkward corpse contents (mineral and energy from zero through subnormal to huge, and
/// arbitrary fractions): every share on every face is finite and non-negative, and the
/// plant layer receives exactly the corpse, to the bit.
#[test]
fn shares_are_finite_non_negative_and_add_back_to_the_corpse_for_awkward_contents() {
    let mut lcg = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        lcg = lcg.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (lcg >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut values = vec![0.0, f64::from_bits(1), 1e-300, 1.0 / 3.0, 0.1, 7.0, 1e15, 1e300];
    for _ in 0..12 {
        values.push(next() * 10f64.powi((next() * 40.0) as i32 - 20));
    }
    for (k, &m) in values.iter().enumerate() {
        let e = values[(k * 5 + 3) % values.len()];
        let world = clock_off(7);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        {
            let mut a = fauna.body_mut(id);
            a.mineral = m;
            a.n_pool = 0.0;
            a.energy = e;
            a.fuel_energy = 0.0;
        }
        assert_three_by_three(&fauna, id);
        let want = die(&mut fauna, &world, &mut flora, id);
        for g in flora.view().ground {
            for (v, what) in [(g.carrion, "organic"), (g.carrion_mineral, "mineral"), (g.carrion_energy, "energy"), (g.mineral, "soluble mineral")] {
                assert!(v.is_finite() && v >= 0.0, "mineral {m}, energy {e}: {what} {v} at {:?}", g.site);
            }
        }
        assert_eq!(carrion_faces(&flora).len(), 9, "mineral {m}, energy {e}");
        let l = &flora.view().ledger;
        assert_eq!(l.deposited_organic_in.to_bits(), want.organic.to_bits(), "mineral {m}, energy {e}: organic");
        assert_eq!(l.deposited_mineral_in.to_bits(), want.mineral.to_bits(), "mineral {m}, energy {e}: mineral");
        assert_eq!(l.deposited_energy_in.to_bits(), want.energy.to_bits(), "mineral {m}, energy {e}: energy");
    }
}

/// A corpse with nothing in it lays nothing and books nothing but the death; a body whose
/// pose is not finite lands whole on its own face, as before.
#[test]
fn an_empty_corpse_lays_nothing_and_a_non_finite_pose_lands_on_its_own_face() {
    let world = clock_off(7);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    {
        let mut a = fauna.body_mut(id);
        a.body = 0.0;
        a.reserve = 0.0;
        a.fuel = 0.0;
        a.fuel_energy = 0.0;
        a.mineral = 0.0;
        a.n_pool = 0.0;
        a.energy = 0.0;
        a.gut = Taken::default();
        a.bowel = Taken::default();
        a.stomach = crate::Stomach::default();
        a.gut_seeds = crate::GutSeedLots::default();
    }
    let want = die(&mut fauna, &world, &mut flora, id);
    assert_eq!((want.organic, want.mineral, want.energy), (0.0, 0.0, 0.0), "precondition: an empty corpse");
    assert!(flora.view().ground.is_empty(), "no ground made");
    assert_eq!(flora.view().ledger.seeded_mineral_in, 0.0, "no seed mineral imported");
    assert_eq!(fauna.ledger.departed_founder(Founder::Browser, Departure::Aged), 1);
    // (The stores were emptied by hand, outside the books, so the fauna's own residual is
    // not the question here: only that the death moved nothing.)
    let l = &fauna.ledger;
    assert_eq!([l.deposited_organic_out, l.deposited_mineral_out, l.deposited_energy_out], [0.0; 3], "nothing deposited");
    assert_eq!([l.removed_organic_out, l.removed_mineral_out, l.removed_energy_out], [0.0; 3], "nothing removed");

    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    fauna.body_mut(id).pose.x = f64::NAN;
    let want = die(&mut fauna, &world, &mut flora, id);
    let own = Site { x: 8, y: Y, z: 6 };
    assert_eq!(carrion_faces(&flora), vec![own]);
    assert_eq!(carrion_at(&flora, own), want.organic);
    assert_received(&fauna, &flora, want);
}

/// Every lineage, grown, dying on flat ground: the faces are exactly the columns its disc
/// strictly overlaps (the test's own geometry), the shares are even and add to the corpse.
/// Prints each lineage's face count and share against the 0.05-unit floor-mark and scent
/// thresholds, and the face counts the same discs reach on a 0.125 m world.
#[test]
fn every_lineage_lands_on_the_columns_its_disc_overlaps_with_even_shares() {
    let mut report = Vec::new();
    for founder in [Founder::Blind, Founder::Browser, Founder::Lanternjaw, Founder::Capgnawer, Founder::Loftstrider, Founder::Seedporter, Founder::Chorister, Founder::Colonist] {
        let world = plain_of_height(DayClock { mode: DayMode::Off, ..DayClock::default() }, 7, 24);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        if !fauna.apply(&world, Command::IntroduceFounder { x: 24, z: 6, founder, stores: ADULT, heading_rad: 0.0 }) {
            report.push(format!("{}: not introduced on the plain", founder.name()));
            continue;
        }
        let id = fauna.animals().iter().map(|a| a.id).max().expect("just introduced");
        place(&mut fauna, id, 24.5 * VOXEL_M, 6.5 * VOXEL_M, 0.0);
        assert!(fauna.set_controller(id, still()));
        let r = radius(&fauna, id);
        let a = animal(&fauna, id);
        let w = i64::from(world.config().width);
        let mut expect: Vec<Site> = disc_columns(a.pose.x / VOXEL_M, a.pose.z / VOXEL_M, r / VOXEL_M)
            .into_iter()
            .map(|(i, j)| Site { x: i.rem_euclid(w) as u32, y: Y, z: j as u32 })
            .collect();
        if !expect.contains(&a.site) {
            expect.push(a.site);
        }
        expect.sort();
        let want = die(&mut fauna, &world, &mut flora, id);
        assert_eq!(carrion_faces(&flora), expect, "{}", founder.name());
        let n = expect.len() as f64;
        for &s in &expect {
            near(carrion_at(&flora, s), want.organic / n, &format!("{} share at {s:?}", founder.name()));
        }
        assert_received(&fauna, &flora, want);
        assert_closes(&fauna, founder.name());
        // The same disc's widest reach on a 0.125 m world, over centres across a column.
        let fine = (0..10)
            .flat_map(|i| (0..10).map(move |j| (i, j)))
            .map(|(i, j)| disc_columns(100.0 + (i as f64 + 0.5) / 10.0, 100.0 + (j as f64 + 0.5) / 10.0, r / 0.125).len())
            .max()
            .unwrap_or(0);
        report.push(format!(
            "{}: r {r:.4} m, {} faces at 0.25 m, corpse {:.4} organic / {:.4} mineral, share {:.4} (>= 0.05: {}), up to {fine} faces at 0.125 m",
            founder.name(),
            expect.len(),
            want.organic,
            want.mineral,
            want.organic / n,
            want.organic / n >= 0.05
        ));
    }
    eprintln!("CARCASS lineages:\n{}", report.join("\n"));
    assert!(report.iter().filter(|l| !l.contains("not introduced")).count() >= 2, "at least the grazer and the loftstrider ran: {report:?}");
}

// ---------------------------------------------------------------------------------------
// Readers.

/// A littershredder standing on a share's face eats from it: on the face one step up and
/// on the far corner. The carrion the ground lost is exactly what the plant layer booked
/// as consumed, and both layers' books close.
#[test]
fn a_scavenger_eats_from_a_raised_face_and_a_far_corner_and_the_books_close() {
    for (x, z, raised) in [(9u32, 6u32, true), (7, 5, false)] {
        let mut world = clock_off(7);
        if raised {
            for zz in 5..=7 {
                world.apply(WorldCommand::SetMaterial { x: 9, y: 3, z: zz, material: Material::Rock });
            }
        }
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        assert_three_by_three(&fauna, id);
        die(&mut fauna, &world, &mut flora, id);
        let face = Site { x, y: if raised { 3 } else { Y }, z };
        let before = carrion_at(&flora, face);
        assert!(before > 0.0, "precondition: a share on {face:?}");
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Blind, stores: StartingStores { body: 1.0, reserve: 0.2 }, heading_rad: 0.0 }));
        let eater = fauna.animals().iter().map(|a| a.id).max().expect("introduced");
        assert_eq!(animal(&fauna, eater).site, face, "precondition: it stands on the share's face");
        {
            let mut a = fauna.body_mut(eater);
            a.pose = Pose { x: (f64::from(x) + 0.5) * VOXEL_M, z: (f64::from(z) + 0.5) * VOXEL_M, heading_rad: 0.0, y_m: crate::surface_m(face.y, VOXEL_M) };
        }
        assert!(fauna.set_controller(eater, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
        let (c0, k0) = (ground_carrion(&flora), flora.view().ledger.consumed_organic_out);
        for _ in 0..40 {
            fauna.step_with(&world, &mut flora, 1);
        }
        assert!(fauna.ledger.eaten_by_food[Food::Carrion.index()] > 0.0, "{face:?}: it ate carrion");
        assert!(carrion_at(&flora, face) < before, "{face:?}: from the face it stands on");
        let lost = c0 - ground_carrion(&flora);
        let consumed = flora.view().ledger.consumed_organic_out - k0;
        assert!(lost > 0.0);
        assert!((lost - consumed).abs() <= 1e-9 * lost.max(1e-9), "{face:?}: the ground lost {lost} carrion, the plant layer booked {consumed} consumed");
        assert_flora_closes(&flora, "after the meal");
        assert_closes(&fauna, "after the meal");
    }
}

/// The detritus scent reads every face that took a share: after one field update a far
/// corner of the footprint holds scent, for a kill as for an ordinary death (REMAINS: one
/// path; before it a kill's single face left that corner without any). Prints the
/// source nodes each corpse saturates under the emit rule (`min(detritus / emit_reference, 1)`).
#[test]
fn the_scent_field_reads_every_face_that_took_a_share() {
    let corner_after_one_update = |spread: bool| {
        let world = clock_off(7);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = new_fauna();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        assert_three_by_three(&fauna, id);
        if spread {
            die(&mut fauna, &world, &mut flora, id);
        } else {
            kill(&mut fauna, &world, &mut flora, id);
        }
        let reference = fauna.config.cue.emit_reference;
        let sources = flora.view().ground.iter().filter(|g| g.carrion + g.litter > 0.0).count();
        let saturated = flora.view().ground.iter().filter(|g| g.carrion + g.litter >= reference).count();
        let mut senses = Senses::with_cue(fauna.config.cue);
        senses.update(&world.view(), &flora.view());
        let at = |x: u32, z: u32| {
            let pose = Pose { x: (f64::from(x) + 0.5) * VOXEL_M, z: (f64::from(z) + 0.5) * VOXEL_M, heading_rad: 0.0, y_m: 3.0 * VOXEL_M };
            senses.sample_cue(&world.view(), &pose, Y).expect("a node")
        };
        (at(7, 5), at(9, 7), sources, saturated, reference)
    };
    let (spread_a, spread_b, spread_sources, spread_saturated, reference) = corner_after_one_update(true);
    let (kill_a, kill_b, kill_sources, kill_saturated, _) = corner_after_one_update(false);
    assert!(spread_a > 0.0 && spread_b > 0.0, "the spread corpse's corners smell: {spread_a}, {spread_b}");
    assert!(kill_a > 0.0 && kill_b > 0.0, "a kill's corners smell the same way: {kill_a}, {kill_b}");
    assert_eq!(spread_sources, 9);
    assert_eq!(kill_sources, 9);
    eprintln!("CARCASS scent: emit_reference {reference}; one face: {kill_sources} source, {kill_saturated} saturated; spread: {spread_sources} sources, {spread_saturated} saturated");
}

/// The faces `corpse_faces` gives are the faces the corpse lands on, in the order the
/// requirement names: own face first, then `x` then `z`.
#[test]
fn corpse_faces_list_the_own_face_first_then_x_then_z() {
    let world = clock_off(7);
    let mut fauna = new_fauna();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    let a = animal(&fauna, id);
    let faces = corpse_faces(&world.view(), &fauna.config, &a);
    let mut expect = vec![Site { x: 8, y: Y, z: 6 }];
    for x in 7..=9u32 {
        for z in 5..=7u32 {
            if (x, z) != (8, 6) {
                expect.push(Site { x, y: Y, z });
            }
        }
    }
    assert_eq!(faces, expect);
}
