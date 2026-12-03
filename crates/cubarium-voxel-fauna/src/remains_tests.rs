//! REMAINS: a dead body stays a body (`design/direction.md`, "A dead body stays a body",
//! 2026-12-03). Every death that leaves a corpse leaves one remains record holding the whole
//! corpse, whatever the cause; it rots on the ground carrion's rule, shedding its mineral to
//! the faces under its footprint, and ends at its spent threshold with the rest landing on
//! those faces. A child of `step`, so a case can call the departure itself.
//!
//! The fixture plain is 0.25 m voxels with every support face at `y = 2`.

use super::act::corpse_contents;
use super::deaths::depart;
use super::predation_fixture::{assert_closes, clock_off, place, SURFACE_Y, VOXEL_M};
use crate::{Actions, Command, Departure, Fauna, FaunaConfig, Founder, Remains, Scripted, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const ADULT: StartingStores = StartingStores { body: 1.0, reserve: 0.5 };

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for p in &mut c.founders {
        p.core.lifespan_median_s = 0.0;
    }
    c
}

fn scene() -> (World, Flora, Fauna) {
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    (clock_off(7), Flora::new(FloraConfig::default()), fauna)
}

/// One body of `founder` standing still at the centre of column `(x, z)`.
fn add(fauna: &mut Fauna, world: &World, founder: Founder, x: u32, z: u32) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: ADULT, heading_rad: 0.0 }));
    let id = fauna.animals().iter().map(|a| a.id).max().expect("just introduced");
    place(fauna, id, (f64::from(x) + 0.5) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M, 0.7);
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))));
    id
}

fn index(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("alive")
}

/// Body `id` dies of `cause` now, by the path that cause takes in the step: a kill or a
/// grooming through `kill`, any other death through the departure. The corpse it carried.
fn die(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64, cause: Departure) -> Taken {
    let i = index(fauna, id);
    let want = corpse_contents(&fauna.animals()[i]);
    match cause {
        Departure::Killed { .. } | Departure::Groomed => fauna.lane(|cx| super::kill(cx, flora, i, cause, Some(&world.view()))),
        _ => fauna.lane(|cx| depart(cx, &world.view(), flora, vec![(i, cause)])),
    }
    assert!(fauna.view().animal(id).is_none(), "the body is gone");
    want
}

fn record(fauna: &Fauna, id: u64) -> Remains {
    fauna.view().remains.iter().find(|r| r.id == id).expect("its remains record").clone()
}

fn flora_closes(flora: &Flora, when: &str) {
    let v = flora.view();
    for (held, expected, what) in [(v.organic(), v.ledger.expected_organic(), "organic"), (v.mineral(), v.ledger.expected_mineral(), "mineral"), (v.energy(), v.ledger.expected_energy(), "energy")] {
        assert!((held - expected).abs() <= 1e-12 * held.abs().max(1e-6), "{when}: flora {what} holds {held}, its ledger expects {expected}");
    }
}

/// What crossed the boundary is the same number on both sides, to the bit.
fn boundary_agrees(fauna: &Fauna, flora: &Flora, when: &str) {
    let (a, p) = (&fauna.ledger, &flora.view().ledger);
    assert_eq!(a.deposited_organic_out.to_bits(), p.deposited_organic_in.to_bits(), "{when}: organic over the boundary");
    assert_eq!(a.deposited_mineral_out.to_bits(), p.deposited_mineral_in.to_bits(), "{when}: mineral over the boundary");
    assert_eq!(a.deposited_energy_out.to_bits(), p.deposited_energy_in.to_bits(), "{when}: energy over the boundary");
}

/// The layer's books close, measured against the matter it took in: once the last record
/// has ended it holds nothing, and the ledger's cancellation dust is judged against what it
/// handled rather than against zero.
fn closes_handled(fauna: &Fauna, when: &str) {
    let v = fauna.view();
    let l = v.ledger;
    for (held, expected, scale, what) in [
        (v.organic(), l.expected_organic(), l.introduced_organic_in, "organic"),
        (v.mineral(), l.expected_mineral(), l.introduced_mineral_in, "mineral"),
        (v.energy(), l.expected_energy(), l.introduced_energy_in, "energy"),
    ] {
        assert!((held - expected).abs() <= 1e-12 * scale.abs().max(held.abs()).max(1e-6), "{when}: fauna {what} holds {held}, the ledger expects {expected}");
    }
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-12 * want.abs().max(1e-12), "{what}: {got} against {want}");
}

/// **Every cause of death leaves one record holding the whole corpse, and it is conserved
/// through its decomposition to its end.** For each cause a grown frondgrazer dies on fresh
/// ground; nothing reaches the ground at death; then the record rots a minute at a time: both
/// layers' books close at every step and agree on what crossed between them; every face the
/// ground gained is one of the record's faces; at the end the record is gone, and the corpse
/// is accounted for exactly: its organic matter respired by the rot or landed as carrion, its
/// mineral all shed to the ground, its energy out as heat or landed.
#[test]
fn every_cause_of_death_leaves_one_record_conserved_through_decay_to_its_end() {
    let causes = [
        Departure::Aged,
        Departure::Starved,
        Departure::Drowned,
        Departure::Desiccation,
        Departure::Fell,
        Departure::Killed { by: Founder::Lanternjaw },
        Departure::Groomed,
    ];
    for cause in causes {
        let (world, mut flora, mut fauna) = scene();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        let corpse = die(&mut fauna, &world, &mut flora, id, cause);
        assert!(corpse.organic > 0.0 && corpse.mineral > 0.0 && corpse.energy > 0.0);
        assert_eq!(fauna.view().remains.len(), 1, "{cause:?}: one record");
        let r = record(&fauna, id);
        assert_eq!((r.held, r.at_death, r.cause, r.lineage), (corpse, corpse, cause, Some(Founder::Browser)), "{cause:?}: the whole corpse");
        assert_eq!(r.faces.len(), 9, "{cause:?}: the footprint's nine faces");
        assert!(flora.view().ground.is_empty(), "{cause:?}: nothing on the ground at death");
        assert_closes(&fauna, "at death");
        let spent = fauna.config.remains.spent_fraction;
        let mut steps = 0;
        while !fauna.view().remains.is_empty() {
            fauna.lane(|cx| {
                crate::remains::decay(cx, &mut flora, 60.0);
                crate::remains::end_spent(cx, &mut flora, spent);
            });
            steps += 1;
            assert!(steps < 10_000, "{cause:?}: the record ends");
            closes_handled(&fauna, "rotting");
            flora_closes(&flora, "rotting");
            boundary_agrees(&fauna, &flora, "rotting");
            for g in flora.view().ground {
                assert!(r.faces.contains(&g.site), "{cause:?}: {:?} is under the footprint", g.site);
            }
        }
        assert!(steps > 1, "{cause:?}: it rotted a while before it ended");
        let (l, p) = (&fauna.ledger, &flora.view().ledger);
        near(l.decomposed_organic_out + p.deposited_organic_in, corpse.organic, "organic: rotted plus landed");
        near(p.deposited_mineral_in, corpse.mineral, "mineral: all of it to the ground");
        near(l.decomposed_mineral_shed + (p.deposited_mineral_in - l.decomposed_mineral_shed), corpse.mineral, "mineral split");
        near(l.decomposed_energy_out + p.deposited_energy_in, corpse.energy, "energy: rotted plus landed");
        let landed = p.deposited_organic_in;
        assert!(landed <= spent * corpse.organic * (1.0 + 1e-9), "{cause:?}: what landed is at most the spent share");
        let carrion: f64 = flora.view().ground.iter().map(|g| g.carrion).sum();
        near(carrion, landed, "the landed organic is carrion under the footprint");
        assert_eq!(l.removed_organic_out, 0.0, "nothing refused");
    }
}

/// **A kill and an old-age death of the same animal leave the same record**: two twin scenes,
/// the body killed (no eater) in one and dying of age in the other, on the same tick. The two
/// records differ in their cause alone.
#[test]
fn a_kill_and_an_old_age_death_of_the_same_animal_leave_the_same_record() {
    let twin = |cause: Departure| {
        let (world, mut flora, mut fauna) = scene();
        let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
        die(&mut fauna, &world, &mut flora, id, cause);
        (record(&fauna, id), flora.view().ground.len())
    };
    let (killed, kill_ground) = twin(Departure::Killed { by: Founder::Lanternjaw });
    let (aged, aged_ground) = twin(Departure::Aged);
    assert_eq!(killed.cause, Departure::Killed { by: Founder::Lanternjaw });
    assert_eq!(Remains { cause: Departure::Aged, ..killed }, aged, "the same body, the same record");
    assert_eq!((kill_ground, aged_ground), (0, 0), "neither put anything on the ground");
}

/// The record lies where the body did: its pose (heading included), its face and size.
#[test]
fn the_record_keeps_the_bodys_pose_size_and_time_of_death() {
    let (world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    let a = fauna.view().animal(id).copied().expect("alive");
    let tick = fauna.view().tick;
    die(&mut fauna, &world, &mut flora, id, Departure::Aged);
    let r = record(&fauna, id);
    assert_eq!((r.pose.x, r.pose.z, r.pose.heading_rad), (a.pose.x, a.pose.z, a.pose.heading_rad));
    assert_eq!(r.pose.y_m, crate::surface_m(a.site.y, VOXEL_M), "it lies on its face");
    assert_eq!((r.site, r.body, r.died_tick), (a.site, a.body, tick));
    assert_eq!(r.faces[0], Site { x: 8, y: SURFACE_Y, z: 6 }, "own face first");
    assert_eq!((r.remaining_fraction(), r.rot), (1.0, 0.0), "fresh");
}

/// **Saved and loaded mid-decay, a record rots on as it would have**: three bodies die of
/// age through the whole step and rot for a while; the layer is saved and loaded; both
/// copies step on and their records and decomposition books stay equal to the bit.
#[test]
fn a_save_and_load_mid_decay_rots_on_as_never_saved() {
    let (world, mut flora, mut fauna) = scene();
    let ids: Vec<u64> = [(4, 3), (5, 4), (20, 8)].iter().map(|&(x, z)| add(&mut fauna, &world, Founder::Browser, x, z)).collect();
    for &id in &ids {
        let mut a = fauna.body_mut(id);
        a.lifespan_ticks = a.age_ticks + 1;
    }
    for _ in 0..130 {
        fauna.step_with(&world, &mut flora, 1);
    }
    assert!(fauna.animals().is_empty(), "all three died");
    assert_eq!(fauna.view().remains.len(), 3);
    assert!(fauna.view().remains.iter().all(|r| r.rot > 0.0 && r.held.organic < r.at_death.organic), "mid-decay");
    let mut loaded = Fauna::load(&fauna.save()).expect("loads");
    assert_eq!(loaded.view().remains, fauna.view().remains, "the records as saved");
    let mut flora2 = flora.clone();
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
        loaded.step_with(&world, &mut flora2, 1);
    }
    assert_eq!(loaded.view().remains, fauna.view().remains, "the records after 200 more ticks");
    let (a, b) = (&fauna.ledger, &loaded.ledger);
    assert_eq!(
        [a.decomposed_organic_out.to_bits(), a.decomposed_energy_out.to_bits(), a.deposited_mineral_out.to_bits()],
        [b.decomposed_organic_out.to_bits(), b.decomposed_energy_out.to_bits(), b.deposited_mineral_out.to_bits()]
    );
    assert_closes(&loaded, "after the load");
}

/// **The same records at one thread and at four**: overlapping bodies die of age on one tick
/// and rot through 300 ticks of the whole step; their records and the ground they shed to
/// are the same to the bit.
#[test]
fn the_same_records_and_ground_at_one_thread_and_at_four() {
    let run = |threads: usize| {
        let (world, mut flora, mut fauna) = scene();
        let ids: Vec<u64> = [(4, 3), (5, 4), (6, 4), (20, 8)].iter().map(|&(x, z)| add(&mut fauna, &world, Founder::Browser, x, z)).collect();
        for &id in &ids {
            let mut a = fauna.body_mut(id);
            a.lifespan_ticks = a.age_ticks + 1;
        }
        for _ in 0..300 {
            fauna.step_with(&world, &mut flora, threads);
        }
        let ground: Vec<(Site, u64)> = flora.view().ground.iter().map(|g| (g.site, g.mineral.to_bits())).collect();
        (fauna.view().remains.to_vec(), ground)
    };
    let one = run(1);
    assert_eq!(one.0.len(), 4);
    assert!(!one.1.is_empty(), "they shed to the ground");
    assert_eq!(one, run(4));
}

/// **A body eaten from two mouths in one tick conserves**: two hungry littershredders stand on
/// one dead body's face and both bite it on the same tick (the act's serial pass, the second
/// search seeing the first bite). The body lost exactly what the two stomachs booked as
/// eaten off the dead, nothing crossed to the plant layer, and the books close.
#[test]
fn a_body_eaten_from_two_mouths_in_one_tick_conserves() {
    let (world, mut flora, mut fauna) = scene();
    let site = Site { x: 8, y: SURFACE_Y, z: 6 };
    let body = fauna.lay_remains(site, Founder::Browser, 0.05, 0.0, VOXEL_M).expect("laid");
    let mouths: Vec<u64> = (0..2).map(|_| add(&mut fauna, &world, Founder::Blind, 8, 6)).collect();
    for &id in &mouths {
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]))));
        let mut a = fauna.body_mut(id);
        a.eating = true;
        a.age_ticks = 0;
    }
    let held0 = record(&fauna, body).held;
    let (bites0, eaten0) = (fauna.ledger.bites_by_food[crate::Food::Carrion.index()], fauna.ledger.eaten_remains_organic);
    let mut both = false;
    for _ in 0..40 {
        let before = fauna.ledger.bites_by_food[crate::Food::Carrion.index()];
        fauna.step_with(&world, &mut flora, 2);
        both |= fauna.ledger.bites_by_food[crate::Food::Carrion.index()] - before >= 2;
        for &id in &mouths {
            fauna.body_mut(id).eating = true;
        }
    }
    assert!(both, "both mouths bit the body on one tick");
    let r = record(&fauna, body);
    let eaten = fauna.ledger.eaten_remains_organic - eaten0;
    assert!(fauna.ledger.bites_by_food[crate::Food::Carrion.index()] > bites0 + 1);
    near(held0.organic - r.held.organic - fauna.ledger.decomposed_organic_out, eaten, "the body lost what the mouths took, and its rot");
    assert_eq!(fauna.ledger.eaten_organic_in, 0.0, "nothing came across from the plants");
    assert_closes(&fauna, "after the shared meal");
}

/// `material` over the columns `x0..=x1` × `z0..=z1`, rows `y0..=y1`.
fn fill(world: &mut World, (x0, x1): (u32, u32), (z0, z1): (u32, u32), (y0, y1): (u32, u32), material: cubarium_voxel::Material) {
    for x in x0..=x1 {
        for z in z0..=z1 {
            for y in y0..=y1 {
                world.apply(cubarium_voxel::Command::SetMaterial { x: i64::from(x), y, z, material });
            }
        }
    }
}

/// **A body whose ground is dug out comes down its column and lies on what holds it now**
/// (REMAINS-FIX, defect 2's sibling). The top layer is dug out under a dead frondgrazer's whole
/// 3 × 3 footprint: once the ground is read again, the record lies one row down, its pose at
/// that face's surface, every face it holds is a support face with its own first, and its end
/// lands on those faces alone, conserved.
#[test]
fn a_body_whose_ground_is_dug_out_comes_down_and_lands_where_it_lies() {
    let (mut world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    die(&mut fauna, &world, &mut flora, id, Departure::Aged);
    assert!(record(&fauna, id).faces.len() > 1, "fixture: a footprint of several faces");
    fill(&mut world, (7, 9), (5, 7), (SURFACE_Y, SURFACE_Y), cubarium_voxel::Material::Air);
    fauna.lane(|cx| crate::remains::settle(cx, &world.view()));
    let r = record(&fauna, id);
    let down = Site { x: 8, y: SURFACE_Y - 1, z: 6 };
    assert_eq!(r.site, down, "it came down its own column");
    assert_eq!(r.pose.y_m, crate::surface_m(down.y, VOXEL_M), "its pose with it");
    assert_eq!(r.faces.first(), Some(&down));
    assert!(r.faces.iter().all(|f| world.view().is_support(i64::from(f.x), f.y, f.z)), "only faces that hold it: {:?}", r.faces);
    let faces = r.faces.clone();
    crate::remains::end_all(&mut fauna, &mut flora);
    assert!(fauna.view().remains.is_empty());
    for g in flora.view().ground {
        assert!(faces.contains(&g.site), "landed on {:?}, not under the body", g.site);
    }
    boundary_agrees(&fauna, &flora, "after the landing");
    assert_closes(&fauna, "after the landing");
    flora_closes(&flora, "after the landing");
}

/// **A body nothing holds keeps all it holds** (REMAINS-FIX): built over (rock to the world's
/// top over its whole footprint) it has no face to shed to, so a decay step and the end leave
/// its record and its stock untouched, nothing reaches the ground, and the books close; once
/// the rock is gone it lies on its face again and ends there.
#[test]
fn a_body_nothing_holds_keeps_its_stock_until_the_ground_holds_it_again() {
    let (mut world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    die(&mut fauna, &world, &mut flora, id, Departure::Aged);
    let before = record(&fauna, id);
    let top = world.config().height - 1;
    fill(&mut world, (7, 9), (5, 7), (SURFACE_Y + 1, top), cubarium_voxel::Material::Rock);
    fauna.lane(|cx| {
        crate::remains::settle(cx, &world.view());
        crate::remains::decay(cx, &mut flora, 60.0);
    });
    crate::remains::end_all(&mut fauna, &mut flora);
    let r = record(&fauna, id);
    assert!(r.faces.is_empty(), "nothing holds it: {:?}", r.faces);
    assert_eq!((r.held, r.rot, r.site), (before.held, before.rot, before.site));
    assert!(flora.view().ground.is_empty(), "nothing reached the ground");
    assert_closes(&fauna, "while it is held");
    fill(&mut world, (7, 9), (5, 7), (SURFACE_Y + 1, top), cubarium_voxel::Material::Air);
    fauna.lane(|cx| crate::remains::settle(cx, &world.view()));
    assert_eq!(record(&fauna, id).faces, before.faces, "the same ground holds it as before");
    crate::remains::end_all(&mut fauna, &mut flora);
    assert!(fauna.view().remains.is_empty());
    boundary_agrees(&fauna, &flora, "after the end");
    flora_closes(&flora, "after the end");
}

/// **A drag to where nothing holds the body is refused** (REMAINS-FIX, defect 3): the record
/// is unmoved and the call says so; a drag to a support face moves it.
#[test]
fn a_drag_to_an_unsupported_place_is_refused() {
    let (mut world, mut flora, mut fauna) = scene();
    let id = add(&mut fauna, &world, Founder::Browser, 8, 6);
    die(&mut fauna, &world, &mut flora, id, Departure::Aged);
    let before = record(&fauna, id);
    let hole = Site { x: 20, y: SURFACE_Y, z: 6 };
    fill(&mut world, (20, 20), (6, 6), (SURFACE_Y, SURFACE_Y), cubarium_voxel::Material::Air);
    let open = Site { x: 30, y: SURFACE_Y, z: 6 };
    let config = fauna.config.clone();
    let to = |s: Site| ((f64::from(s.x) + 0.5) * VOXEL_M, (f64::from(s.z) + 0.5) * VOXEL_M);
    let refused = fauna.lane(|cx| crate::remains::drag_to(crate::remains::find_mut(&mut cx.remains, id).unwrap(), &world.view(), &config, to(hole), hole));
    assert!(!refused, "no support at the hole");
    assert_eq!(record(&fauna, id), before, "the body stayed");
    let moved = fauna.lane(|cx| crate::remains::drag_to(crate::remains::find_mut(&mut cx.remains, id).unwrap(), &world.view(), &config, to(open), open));
    assert!(moved);
    assert_eq!(record(&fauna, id).site, open);
}
