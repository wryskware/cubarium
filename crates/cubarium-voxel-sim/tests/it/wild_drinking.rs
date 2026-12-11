//! A closed, still pond. Only wild mouths can move its water in the static schedule.
mod independent;

use cubarium_voxel::{Command as Edit, Config, Material, World, weather::DayClock};
use cubarium_voxel_fauna::{Activity, Animal, Command, Fauna, FaunaConfig, Founder, StartingStores, State, Steer, heuristic};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.25;
const Z: u32 = 10;
const EAST: f64 = std::f64::consts::FRAC_PI_2;

fn arena(threads: usize, hour: f64) -> Sim {
    let mut world = World::empty(Config {
        width: 32, depth: 24, height: 20, voxel_m: V, closed_water_budget: true,
        day: DayClock { start_hour: hour, ..Default::default() }, ..Default::default()
    });
    for z in 0..24 {
        for x in 0..32 {
            world.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Rock });
        }
    }
    let mut cfg = FaunaConfig::default();
    cfg.maps.drink_work_per_tick = 10_000;
    for f in [Founder::Browser, Founder::Loftstrider] {
        cfg.founders[f.index()].active = Activity::Diurnal;
    }
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    Sim::new_static(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap: false, water_every: 1 })
}

fn introduce(sim: &mut Sim, founder: Founder, x: u32, z: u32) -> u64 {
    sim.with_layers_mut(|w, _, fa| {
        assert!(fa.apply(w, Command::IntroduceFounder { x: x.into(), z, founder, stores: StartingStores::FULL, heading_rad: EAST }));
        let id = fa.animals().last().unwrap().id;
        assert!(fa.set_controller(id, heuristic(founder, fa.config().teachers)));
        id
    })
}

fn make_thirsty(sim: &mut Sim, id: u64, days: f64) {
    let a = animal(sim, id);
    let need = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(sim.fauna().config(), &a);
    assert!(need > 0.0);
    sim.fauna_mut().body_mut(id).thirst_m3 = days * need;
}

fn animal(sim: &Sim, id: u64) -> Animal { *sim.fauna().view().animal(id).expect("alive") }

fn pond(sim: &mut Sim, x: u32, y: u32, m3: f64) {
    let added = sim.world_mut().apply(Edit::AddWater { x: x.into(), y, z: Z, volume_m3: m3 });
    assert!((added - m3).abs() < 1e-12);
}

fn volume(sim: &Sim, x: u32, y: u32) -> f64 { sim.world().view().free_at(x.into(), y, Z) * V.powi(3) }

fn booked(sim: &Sim, f: Founder) -> f64 { sim.fauna().view().ledger.thirst.drunk_m3[f.index()] }

#[test]
fn grazers_walk_and_finish_at_a_bank_on_one_and_four_threads() {
    for threads in [1, 4] {
        let mut sim = arena(threads, 12.0);
        let id = introduce(&mut sim, Founder::Browser, 6, Z);
        make_thirsty(&mut sim, id, 0.65);
        pond(&mut sim, 10, 2, 0.01);
        let air = sim.world().atmosphere_m3();
        let mut walked = false;
        let mut sips = 0;
        for _ in 0..240 {
            let before = booked(&sim, Founder::Browser);
            sim.step();
            let a = animal(&sim, id);
            walked |= a.site.x != 6 && sim.fauna().steer_of(id) == Some(Steer::Drink);
            if booked(&sim, Founder::Browser) > before {
                sips += 1;
                assert!(walked && a.site.x.abs_diff(10) <= 1);
                assert_eq!(a.founder_state.held.forward, 0.0);
            }
            if sips > 0 && !a.drinking { break; }
        }
        assert!(sips > 1 && !animal(&sim, id).drinking, "the grazer finishes a sustained drink");
        let drank = booked(&sim, Founder::Browser);
        assert!((0.01 - volume(&sim, 10, 2) - drank).abs() < 1e-12);
        assert!((sim.world().atmosphere_m3() - air - drank).abs() < 1e-12);
        assert!(sim.world().view().water_residual().abs() < 1e-10);
        assert!(sim.world().view().atmosphere_residual().abs() < 1e-10);
    }
}

#[test]
fn loftstrider_lowers_its_mouth_over_the_bank() {
    let mut sim = arena(1, 12.0);
    let id = introduce(&mut sim, Founder::Loftstrider, 9, Z);
    make_thirsty(&mut sim, id, 0.65);
    sim.world_mut().apply(Edit::SetMaterial { x: 10, y: 1, z: Z, material: Material::Air });
    pond(&mut sim, 10, 1, 0.01);
    assert!(sim.fauna().config().founder(Founder::Loftstrider).adult_body().mouth_floor_m > 0.0);
    for _ in 0..30 { sim.step(); }
    assert!(booked(&sim, Founder::Loftstrider) > 0.0);
}

#[test]
fn sleepers_wait_for_weakness() {
    let mut sim = arena(1, 0.0);
    let id = introduce(&mut sim, Founder::Browser, 9, Z);
    pond(&mut sim, 10, 2, 0.01);
    make_thirsty(&mut sim, id, 0.65);
    for _ in 0..15 { sim.step(); }
    assert_eq!(animal(&sim, id).state, State::Asleep);
    assert_eq!(booked(&sim, Founder::Browser), 0.0);
    let weak = sim.fauna().config().wild_thirst.weak_days;
    make_thirsty(&mut sim, id, weak);
    for _ in 0..240 {
        sim.step();
        if !animal(&sim, id).drinking { break; }
    }
    assert!(booked(&sim, Founder::Browser) > 0.0 && !animal(&sim, id).drinking);
}

#[test]
fn a_cistern_declared_during_a_drink_protects_the_water() {
    let mut sim = arena(1, 12.0);
    let depth = sim.fauna().config().settlement.cistern.depth.max(1);
    let ground_y = depth + 1;
    let (width, map_depth) = (sim.world().config().width, sim.world().config().depth);
    for y in 1..=ground_y {
        for z in 0..map_depth {
            for x in 0..width {
                sim.world_mut().apply(Edit::SetMaterial { x: x.into(), y, z, material: Material::Rock });
            }
        }
    }
    let origin = [9, ground_y, Z - 1];
    let inside = cubarium_voxel_colony::blueprints::cistern_inside(
        &sim.fauna().config().settlement,
        origin,
        sim.world().config(),
    );
    let water = *inside
        .iter()
        .filter(|c| c[1] == ground_y)
        .min_by_key(|c| (c[2], c[0]))
        .expect("top course of pit");
    sim.world_mut().apply(Edit::SetMaterial {
        x: water[0].into(),
        y: water[1],
        z: water[2],
        material: Material::Air,
    });
    let added = sim.world_mut().apply(Edit::AddWater {
        x: water[0].into(),
        y: water[1],
        z: water[2],
        volume_m3: 0.01,
    });
    assert!((added - 0.01).abs() < 1e-12);

    let id = introduce(&mut sim, Founder::Browser, water[0] - 1, water[2]);
    make_thirsty(&mut sim, id, 0.65);
    for _ in 0..20 { sim.step(); }
    let drank = booked(&sim, Founder::Browser);
    assert!(drank > 0.0 && animal(&sim, id).drinking);

    let bp = cubarium_voxel_colony::blueprints::plan(
        sim.fauna().config(),
        cubarium_voxel_colony::BuildingKind::Cistern,
        origin,
        &sim.world().view(),
    );
    cubarium_voxel_colony::blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert!(cubarium_voxel_colony::cistern_cells(sim.fauna(), &sim.world().view()).contains(&water));
    for _ in 0..20 { sim.step(); }
    assert_eq!(booked(&sim, Founder::Browser), drank);
}

#[test]
fn a_threat_interrupts_a_sip() {
    let mut sim = arena(1, 12.0);
    let grazer = introduce(&mut sim, Founder::Browser, 9, Z);
    pond(&mut sim, 10, 2, 0.01);
    make_thirsty(&mut sim, grazer, 0.65);
    for _ in 0..20 { sim.step(); }
    assert!(booked(&sim, Founder::Browser) > 0.0 && animal(&sim, grazer).drinking);
    introduce(&mut sim, Founder::Chorister, 13, Z);
    for _ in 0..20 {
        let before = booked(&sim, Founder::Browser);
        sim.step();
        if sim.fauna().steer_of(grazer) == Some(Steer::Flee) {
            assert_eq!(before, booked(&sim, Founder::Browser));
            assert!(animal(&sim, grazer).drink_goal.is_none());
            return;
        }
    }
    panic!("the grazer should flee the hound");
}

#[test]
fn herd_empties_one_pond_then_drinks_from_the_next() {
    let mut sim = arena(1, 12.0);
    let tiny = 0.0004;
    pond(&mut sim, 10, 2, tiny);
    pond(&mut sim, 16, 2, 0.01);
    let mut cfg = sim.fauna().config().clone();
    cfg.maps.min_drink_depth_m = 0.0;
    sim.fauna_mut().replace_config(cfg).unwrap();
    for (x, z) in [(9, Z), (10, Z - 1), (10, Z + 1)] {
        let id = introduce(&mut sim, Founder::Browser, x, z);
        make_thirsty(&mut sim, id, 0.8);
    }
    for _ in 0..240 {
        sim.step();
        if volume(&sim, 16, 2) < 0.01 { break; }
    }
    assert_eq!(volume(&sim, 10, 2), 0.0);
    assert!(volume(&sim, 16, 2) < 0.01);
    assert!((tiny + 0.01 - volume(&sim, 16, 2) - booked(&sim, Founder::Browser)).abs() < 1e-12);
}

#[test]
fn wild_sips_commit_on_each_schedule_without_a_colony() {
    use cubarium_voxel_sim::ScheduleMode;
    for (mode, overlap, threads) in [
        (ScheduleMode::Static, false, 1), (ScheduleMode::FrozenWater, false, 1),
        (ScheduleMode::Live, false, 1), (ScheduleMode::Live, true, 1), (ScheduleMode::Live, true, 4),
    ] {
        let mut sim = arena(threads, 12.0);
        sim.set_mode(mode);
        sim.set_overlap(overlap);
        let id = introduce(&mut sim, Founder::Browser, 9, Z);
        make_thirsty(&mut sim, id, 0.65);
        // Rock walls confine this cell during the live water leg.
        sim.world_mut().apply(Edit::SetMaterial { x: 10, y: 1, z: Z, material: Material::Air });
        pond(&mut sim, 10, 1, 0.01);
        let mut sips = 0;
        for _ in 0..30 {
            let a = animal(&sim, id);
            let config = sim.fauna().config();
            let rate = cubarium_voxel_fauna::wild_thirst::body_need_m3_per_day(config, &a)
                * config.founder(Founder::Browser).drink_days_per_s;
            let before = booked(&sim, Founder::Browser);
            sim.step();
            let took = booked(&sim, Founder::Browser) - before;
            if took > 0.0 {
                assert!((took - rate * cubarium_voxel::DT).abs() < 1e-10, "one sip per tick");
                sips += 1;
            }
        }
        assert!(sips > 1, "{mode:?}, overlap {overlap}, {threads} threads");
    }
}

#[test]
fn fed_veilhound_drinks_between_hunts() {
    let mut sim = arena(1, 12.0);
    let mut config = sim.fauna().config().clone();
    config.founders[Founder::Chorister.index()].active = Activity::Always;
    sim.fauna_mut().replace_config(config).unwrap();
    let hound = introduce(&mut sim, Founder::Chorister, 9, Z);
    make_thirsty(&mut sim, hound, 0.65);
    pond(&mut sim, 10, 2, 0.01);
    for _ in 0..20 { sim.step(); }
    assert!(booked(&sim, Founder::Chorister) > 0.0);
}

/// A hunter lying awake: it holds still and never feeds.
struct LyingStill;

impl cubarium_voxel_fauna::Controller for LyingStill {
    fn drive(&mut self, _observation: &[f64]) -> cubarium_voxel_fauna::Response {
        cubarium_voxel_fauna::Response::Bounded(cubarium_voxel_fauna::Actions::REST)
    }
    fn reset(&mut self) {}
}

/// **GRAZER-DRINK**: a thirsty grazer one step from a bank with a lanternjaw lying awake beside
/// it, in contact (within `still_threat_near_m`), its head toward it. The grazer senses it as a
/// threat lying still (posture REST), which before GRAZER-DRINK clamped it down for good; it
/// walks to the water and drinks within the hunker's calm, the stillness window and 20 s for
/// the step and the sip. The lanternjaw lies still throughout. (Its head toward the grazer
/// keeps FEAR's walk-off from a watched rester, another rule, out of the case.)
#[test]
fn a_thirsty_grazer_drinks_beside_a_resting_hunter() {
    use cubarium_voxel_fauna::perception::{class, posture};
    let mut sim = arena(1, 12.0);
    let mut config = sim.fauna().config().clone();
    config.founders[Founder::Lanternjaw.index()].active = Activity::Always;
    sim.fauna_mut().replace_config(config).unwrap();
    let grazer = introduce(&mut sim, Founder::Browser, 9, Z);
    pond(&mut sim, 10, 2, 0.01);
    make_thirsty(&mut sim, grazer, 0.65);
    let lj = introduce(&mut sim, Founder::Lanternjaw, 8, Z + 1);
    assert!(sim.fauna_mut().set_controller(lj, Box::new(LyingStill)));
    let (g, h) = (animal(&sim, grazer).pose, animal(&sim, lj).pose);
    let (dx, dz) = (g.x - h.x, g.z - h.z);
    sim.fauna_mut().body_mut(lj).pose.heading_rad = dx.atan2(dz);
    let c = sim.fauna().config();
    assert!(dx.hypot(dz) <= c.predation.still_threat_near_m, "fixture: the lanternjaw is in contact");
    let bound = ((c.founder(Founder::Browser).hunker.calm_s + c.predation.still_after_s + 20.0) * f64::from(cubarium_voxel_fauna::TICK_HZ)).ceil() as usize;
    let (mut sensed, mut drank) = (false, false);
    for _ in 0..bound {
        sim.step();
        sensed |= sim.fauna().percept(grazer).is_some_and(|p| {
            p.tracks().iter().any(|t| t.id == lj && t.class == class::THREAT && !t.moving && t.posture == posture::REST)
        });
        if booked(&sim, Founder::Browser) > 0.0 {
            drank = true;
            break;
        }
    }
    assert!(sensed, "fixture: the grazer senses the lanternjaw as a threat lying still");
    assert!(drank, "the grazer drinks within {bound} ticks beside the resting lanternjaw");
    let now = animal(&sim, lj).pose;
    assert!((now.x - h.x).hypot(now.z - h.z) < 1e-9, "the lanternjaw lay still");
}
