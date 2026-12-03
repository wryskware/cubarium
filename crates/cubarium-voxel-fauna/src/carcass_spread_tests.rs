//! CARCASS: a death's remains shed over the supported faces under the body's footprint disc,
//! in even shares. REMAINS: every death lays a remains record holding the whole corpse,
//! whose faces these are; each case ends the record at once ([`crate::remains::end_all`]),
//! landing the whole corpse on them as its spent threshold would. A kill takes the same path
//! (`remains_tests.rs`). A child of `step`, so a case can call the departure itself.
//!
//! The fixture plain is 0.25 m voxels with every support face at `y = 2`. A grown
//! frondgrazer's disc is wider than a voxel's diagonal and narrower than three voxels
//! (asserted where it matters), so centred on a column it overlaps exactly that column and
//! its eight neighbours: nine faces on flat ground. A littershredder's disc is narrower than
//! half a voxel, so it overlaps its own column alone.

use super::act::corpse_contents;
use super::deaths::depart;
use super::predation_fixture::{animal, assert_closes, clock_off, place, SURFACE_Y, VOXEL_M};
use crate::{Actions, Command, Departure, Fauna, FaunaConfig, Food, Founder, Scripted, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const ADULT: StartingStores = StartingStores { body: 1.0, reserve: 0.5 };

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for p in &mut c.founders {
        p.core.lifespan_median_s = 0.0;
    }
    c
}

fn still() -> Box<Scripted> {
    Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))
}

/// One body of `founder` standing still at the centre of column `(x, z)`.
fn add(fauna: &mut Fauna, world: &World, founder: Founder, x: u32, z: u32) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: ADULT, heading_rad: 0.0 }));
    let id = fauna.animals().iter().map(|a| a.id).max().expect("just introduced");
    place(fauna, id, (f64::from(x) + 0.5) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M, 0.0);
    assert!(fauna.set_controller(id, still()));
    id
}

fn radius(fauna: &Fauna, id: u64) -> f64 {
    crate::body_of(&fauna.config, &animal(fauna, id)).expect("a founder").footprint_radius()
}

/// The frondgrazer's disc, centred on a column, overlaps exactly the 3 × 3 block.
fn assert_three_by_three(fauna: &Fauna, id: u64) {
    let r = radius(fauna, id);
    assert!(r > 0.5 * VOXEL_M * 2f64.sqrt() && r < 1.5 * VOXEL_M, "precondition: a 3 × 3 disc, r = {r}");
}

/// Old age for body `id`, through the departure itself; the corpse it carried.
fn die_of_age(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) -> Taken {
    let i = fauna.animals().iter().position(|a| a.id == id).expect("alive");
    let want = corpse_contents(&fauna.animals()[i]);
    fauna.lane(|cx| depart(cx, &world.view(), flora, vec![(i, Departure::Aged)]));
    assert!(fauna.view().animal(id).is_none(), "the body is gone");
    let r = fauna.view().remains.iter().find(|r| r.id == id).expect("its remains record").clone();
    assert_eq!(r.held, want, "the record holds the whole corpse");
    assert!(flora.view().ground.iter().all(|g| g.carrion == 0.0), "nothing on the ground yet");
    crate::remains::end_all(fauna, flora);
    want
}

fn carrion_at(flora: &Flora, s: Site) -> f64 {
    flora.view().ground_at(s).map_or(0.0, |g| g.carrion)
}

/// Every face holding carrion, in site order.
fn carrion_faces(flora: &Flora) -> Vec<Site> {
    flora.view().ground.iter().filter(|g| g.carrion > 0.0).map(|g| g.site).collect()
}

fn block(x0: u32, z0: u32, y: u32, w: u32) -> Vec<Site> {
    let mut v: Vec<Site> = (0..3).flat_map(|dx| (0..3).map(move |dz| Site { x: (x0 + w + dx - 1) % w, y, z: z0 + dz - 1 })).collect();
    v.sort();
    v
}

/// Conservation, exact: the plant layer received, to the bit, what the corpse held, and
/// the fauna's books close.
fn assert_conserved(fauna: &Fauna, flora: &Flora, want: Taken) {
    let l = &flora.view().ledger;
    assert_eq!(l.deposited_organic_in, want.organic, "organic received");
    assert_eq!(l.deposited_mineral_in, want.mineral, "mineral received");
    assert_eq!(l.deposited_energy_in, want.energy, "energy received");
    let g = flora.view().ground;
    let (o, m, e) = g.iter().fold((0.0, 0.0, 0.0), |(o, m, e), g| (o + g.carrion, m + g.carrion_mineral, e + g.carrion_energy));
    for (got, w, what) in [(o, want.organic, "organic"), (m, want.mineral, "mineral"), (e, want.energy, "energy")] {
        assert!((got - w).abs() <= 1e-12 * w.abs().max(1e-9), "carrion {what} on the ground {got} against {w}");
    }
    assert_eq!(fauna.ledger.removed_organic_out, 0.0, "nothing refused");
    assert_closes(fauna, "after the death");
}

fn scene() -> (World, Flora, Fauna) {
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    (clock_off(7), Flora::new(FloraConfig::default()), fauna)
}

#[test]
fn a_large_body_on_flat_ground_lands_evenly_on_its_nine_faces() {
    let (world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    assert!(want.organic > 0.0);
    let w = world.config().width;
    assert_eq!(carrion_faces(&flora), block(8, 6, SURFACE_Y, w));
    for s in block(8, 6, SURFACE_Y, w) {
        let c = carrion_at(&flora, s);
        assert!((c - want.organic / 9.0).abs() <= 1e-12 * want.organic, "{s:?} holds {c}, a ninth is {}", want.organic / 9.0);
    }
    assert_conserved(&fauna, &flora, want);
}

#[test]
fn on_a_ledge_the_unsupported_columns_take_nothing_and_a_step_takes_its_own_face() {
    let (mut world, mut flora, mut fauna) = scene();
    // Column x = 9 a hole to the bottom (no face at all); column x = 7 one voxel up.
    for z in 0..world.config().depth {
        for y in 0..=SURFACE_Y {
            world.apply(WorldCommand::SetMaterial { x: 9, y, z, material: Material::Air });
        }
        world.apply(WorldCommand::SetMaterial { x: 7, y: SURFACE_Y + 1, z, material: Material::Rock });
    }
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    let step = fauna.config.founder(Founder::Browser).step_limits(VOXEL_M);
    assert!(step.up >= 1, "precondition: a one-voxel step is a step");
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    let mut expect: Vec<Site> = (5..=7).flat_map(|z| [Site { x: 7, y: SURFACE_Y + 1, z }, Site { x: 8, y: SURFACE_Y, z }]).collect();
    expect.sort();
    assert_eq!(carrion_faces(&flora), expect, "six faces: none in the hole, the step's on its top");
    for s in expect {
        assert!((carrion_at(&flora, s) - want.organic / 6.0).abs() <= 1e-12 * want.organic);
    }
    assert_conserved(&fauna, &flora, want);
}

#[test]
fn a_footprint_with_no_other_face_falls_back_to_the_bodys_own() {
    let (mut world, mut flora, mut fauna) = scene();
    // A one-column pillar: every neighbour a hole.
    for x in 7..=9 {
        for z in 5..=7 {
            if (x, z) != (8, 6) {
                for y in 0..=SURFACE_Y {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
                }
            }
        }
    }
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    let own = Site { x: 8, y: SURFACE_Y, z: 6 };
    assert_eq!(carrion_faces(&flora), vec![own]);
    assert_eq!(carrion_at(&flora, own), want.organic, "the whole corpse, as before");
    assert_conserved(&fauna, &flora, want);
}

#[test]
fn over_standing_water_the_drowned_faces_take_their_share() {
    let (mut world, mut flora, mut fauna) = scene();
    let cell = VOXEL_M * VOXEL_M * VOXEL_M;
    for z in 5..=7 {
        world.apply(WorldCommand::AddWater { x: 9, y: SURFACE_Y + 1, z, volume_m3: 0.5 * cell });
    }
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert!(world.view().water_depth_m(9, SURFACE_Y, 6) > 0.0, "precondition: standing water beside it");
    assert_three_by_three(&fauna, id);
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    assert_eq!(carrion_faces(&flora), block(8, 6, SURFACE_Y, world.config().width));
    assert!((carrion_at(&flora, Site { x: 9, y: SURFACE_Y, z: 6 }) - want.organic / 9.0).abs() <= 1e-12 * want.organic);
    assert_conserved(&fauna, &flora, want);
}

#[test]
fn at_the_wrap_seam_the_footprint_lands_on_both_sides() {
    let (world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 0, 6);
    assert_three_by_three(&fauna, id);
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    let w = world.config().width;
    let faces = carrion_faces(&flora);
    assert_eq!(faces, block(0, 6, SURFACE_Y, w));
    assert!(faces.iter().any(|s| s.x == w - 1), "the far side of the seam holds a share");
    assert_conserved(&fauna, &flora, want);
}

#[test]
fn a_one_face_animal_lands_on_its_own_face_alone() {
    let (world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Blind, 8, 6);
    let r = radius(&fauna, id);
    assert!(r < 0.5 * VOXEL_M, "precondition: the disc is inside its column, r = {r}");
    let want = die_of_age(&mut fauna, &world, &mut flora, id);
    let own = Site { x: 8, y: SURFACE_Y, z: 6 };
    assert_eq!(carrion_faces(&flora), vec![own]);
    assert_eq!(carrion_at(&flora, own), want.organic);
    assert_conserved(&fauna, &flora, want);
}

/// Old-age deaths through the whole step: three grown grazers die on one tick; the records
/// they leave, and the ground once those end, are the same to the bit at one thread and at
/// four.
#[test]
fn the_same_ground_at_one_thread_and_at_four() {
    let run = |threads: usize| {
        let (world, mut flora, mut fauna) = scene();
        let ids: Vec<u64> = [(4, 3), (5, 4), (20, 8)].iter().map(|&(x, z)| add(&mut fauna, &world, Founder::Browser, x, z)).collect();
        for id in ids {
            let mut a = fauna.body_mut(id);
            a.lifespan_ticks = a.age_ticks + 1;
        }
        for _ in 0..3 {
            fauna.step_with(&world, &mut flora, threads);
        }
        assert!(fauna.animals().is_empty(), "all three died of age");
        assert_eq!(fauna.ledger.departed_founder(Founder::Browser, Departure::Aged), 3);
        let records: Vec<(u64, Vec<Site>, [u64; 3])> = fauna.view().remains.iter().map(|r| (r.id, r.faces.clone(), [r.held.organic.to_bits(), r.held.mineral.to_bits(), r.held.energy.to_bits()])).collect();
        assert_eq!(records.len(), 3, "three records");
        crate::remains::end_all(&mut fauna, &mut flora);
        let ground: Vec<(Site, [u64; 3])> = flora
            .view()
            .ground
            .iter()
            .map(|g| (g.site, [g.carrion.to_bits(), g.carrion_mineral.to_bits(), g.carrion_energy.to_bits()]))
            .collect();
        (records, ground)
    };
    let one = run(1);
    assert!(one.1.iter().filter(|(_, b)| f64::from_bits(b[0]) > 0.0).count() > 3, "the corpses spread");
    assert_eq!(one, run(4));
}

/// A scavenger standing on an edge face of the spread corpse finds carrion under its
/// mouth and eats it.
#[test]
fn a_scavenger_on_an_edge_face_eats_the_remains() {
    let (world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    assert_three_by_three(&fauna, id);
    die_of_age(&mut fauna, &world, &mut flora, id);
    let diet = fauna.config.founder(Founder::Blind).diet;
    assert!(diet.eats(Food::Carrion), "precondition: the littershredder eats carrion");
    let eater = add(&mut fauna, &world, Founder::Blind, 9, 7);
    assert!(fauna.set_controller(eater, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
    let edge = Site { x: 9, y: SURFACE_Y, z: 7 };
    let before = carrion_at(&flora, edge);
    for _ in 0..40 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(fauna.ledger.eaten_by_food[Food::Carrion.index()] > 0.0, "it ate carrion");
    assert!(carrion_at(&flora, edge) < before, "from the face it stands on");
}
