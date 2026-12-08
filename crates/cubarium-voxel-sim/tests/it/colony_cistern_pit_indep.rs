//! CISTERN-3, the independent pass over building and using the pit (Wrysk, 2026-12-08: the
//! cistern is a pit dug into the ground, lined, a low stone kerb round its rim and a plank lid over
//! it with one open draw hatch; 3 x 3 inside, 4 deep at 0.125 m cells). Expectations come from the
//! requirement; every knob a case depends on is set here, never read off a shipped default.
//!
//! - **Nothing is built into a body**: two colonists stand in the footprint when the cistern is
//!   placed, one where the kerb goes and one over the middle of the pit to be. Until the cistern is
//!   finished no cell of it becomes solid where a body stands (its feet's cell or the one over
//!   it), no body ever stands inside a solid cell, and no body is ever more than 0.375 m down in
//!   the pit (deeper than a colonist climbs out of). At the end nobody is in the pit.
//! - **It draws at the lowest water level**: the finished pit holding only a thin film in its
//!   bottom course (a tenth of each cell, about 1.8 L), a thirsty colonist with no other water
//!   drinks its thirst from it, standing dry on the ground, kerb or lid within reach of the hatch, and
//!   the pit loses what it drank.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::BuildingKind;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.125;
const H: u32 = 18;
/// The ground's top soil row: the cistern's floor face.
const TOP: u32 = 8;
/// The footprint's low corner (the kerb's ring is 5 x 5 from here).
const X0: u32 = 6;
const Z0: u32 = 6;
const INNER: u32 = 3;
const DEEP: u32 = 4;
/// From the requirement: a colonist climbs out of nothing deeper than this, metres.
const CLIMB_OUT_M: f64 = 0.375;
const WORK_S: f64 = 1.0;

fn sim_with(thirst: bool, width: u32, depth: u32) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: 1e6 / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width, height: H, depth, voxel_m: V, day, evaporation_m_per_s: 0.0, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..width {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.cistern.inner_x = INNER;
    k.cistern.inner_z = INNER;
    k.cistern.depth = DEEP;
    k.cistern.fill_s = 1.0;
    k.cistern.load_m3 = 0.005;
    k.dig.walls.stone.work_s_per_unit = WORK_S;
    k.dig.walls.timber.work_s_per_unit = WORK_S;
    k.dig.dig_soil_s = WORK_S;
    k.dig.build_s = WORK_S;
    k.thirst.on = thirst;
    k.thirst.drink_m3_per_day = 0.002;
    k.thirst.drink_days = 0.25;
    k.thirst.weak_days = 1e3;
    k.thirst.lethal_days = 2e3;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn origin() -> [u32; 3] {
    [X0, TOP, Z0]
}

/// Whether horizontal position (x, z), metres, is over the footprint (kerb ring included).
fn over_footprint(x: f64, z: f64) -> bool {
    let (lo_x, hi_x) = (f64::from(X0) * V, f64::from(X0 + INNER + 2) * V);
    let (lo_z, hi_z) = (f64::from(Z0) * V, f64::from(Z0 + INNER + 2) * V);
    x > lo_x && x < hi_x && z > lo_z && z < hi_z
}

/// How far below the ground face a body stands over the footprint, metres (0 elsewhere).
fn down_in_pit(a: &cubarium_voxel_fauna::Animal) -> f64 {
    if over_footprint(a.pose.x, a.pose.z) { (f64::from(TOP + 1) * V - a.pose.y_m).max(0.0) } else { 0.0 }
}

/// The cells a body stands in: its feet's and the one over it.
fn body_cells(a: &cubarium_voxel_fauna::Animal, config: &VoxelConfig) -> [[u32; 3]; 2] {
    let x = (a.pose.x / V).floor().rem_euclid(f64::from(config.width)) as u32;
    let z = (a.pose.z / V).floor().rem_euclid(f64::from(config.depth)) as u32;
    let y = (a.pose.y_m / V + 1e-6).floor().max(0.0) as u32;
    [[x, y, z], [x, y + 1, z]]
}

fn at(sim: &Sim) -> String {
    sim.fauna().animals().iter().map(|a| format!("{}@({:.3},{:.3},{:.3})", a.id, a.pose.x, a.pose.y_m, a.pose.z)).collect::<Vec<_>>().join(" ")
}

/// **Placing the cistern on colonists standing in its footprint builds nothing into them, traps
/// nobody in the pit, and finishes with nobody inside.**
#[test]
fn a_cistern_placed_on_standing_colonists_builds_nothing_into_them_and_traps_nobody() {
    let mut sim = sim_with(false, 28, 16);
    // Soil goes to a dump. This small map cannot fit the default covered pile beside the
    // store and cistern, so give all 36 excavated cells a place to go.
    let dump = (8..15).flat_map(|z| (17..24).map(move |x| [x, TOP + 1, z])).collect();
    colony::jobs::dig::designate_dump(sim.fauna_mut(), dump).expect("room for the excavated soil");
    // A store clear of the site for stone.
    colony::place_store(sim.fauna_mut(), [20.5 * V, f64::from(TOP + 1) * V, (f64::from(Z0) + 0.5) * V], V, 1000.0).expect("a store");
    let on_kerb = sim.spawn_colonist(At::Face { x: X0, y: TOP, z: Z0 + 2 }, 0.0).expect("a colonist where the kerb goes");
    let on_pit = sim.spawn_colonist(At::Face { x: X0 + 2, y: TOP, z: Z0 + 2 }, 0.0).expect("a colonist over the pit to be");
    let helper = sim.spawn_colonist(At::Face { x: 16, y: TOP, z: Z0 + 2 }, 0.0).expect("a colonist outside");
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin(), &sim.world().view());
    let id = colony::blueprints::place(sim.fauna_mut(), bp.clone()).expect("placed");
    colony::blueprints::grant_supply(sim.fauna_mut(), id).expect("granted");
    for who in [on_kerb, on_pit] {
        let a = sim.fauna().animals().iter().find(|a| a.id == who).expect("spawned");
        assert!(over_footprint(a.pose.x, a.pose.z), "fixture: colonist {who} starts in the footprint");
    }
    assert!(bp.cells.iter().any(|c| c.cell == [X0, TOP + 1, Z0 + 2]), "fixture: a kerb cell goes where colonist {on_kerb} stands");

    let built = |sim: &Sim| -> Vec<bool> {
        let v = sim.world().view();
        bp.cells.iter().map(|c| v.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]) == c.material).collect()
    };
    let bound_s = (bp.cells.len() + bp.dig.len()) as f64 * (WORK_S + 60.0);
    let ticks = (bound_s * f64::from(TICK_HZ)).ceil() as u64;
    let mut was = built(&sim);
    let mut stood: Vec<[u32; 3]> = sim.fauna().animals().iter().flat_map(|a| body_cells(a, sim.world().config())).collect();
    let mut done = false;
    for t in 1..=ticks {
        sim.step();
        let now = built(&sim);
        let standing: Vec<[u32; 3]> = sim.fauna().animals().iter().flat_map(|a| body_cells(a, sim.world().config())).collect();
        for (i, c) in bp.cells.iter().enumerate() {
            if now[i] && !was[i] {
                assert!(!stood.contains(&c.cell) && !standing.contains(&c.cell), "tick {t}: {:?} built into a body standing there: {}", c.cell, at(&sim));
            }
        }
        let v = sim.world().view();
        for a in sim.fauna().animals() {
            let feet = body_cells(a, sim.world().config())[0];
            assert!(!v.material_at(i64::from(feet[0]), feet[1], feet[2]).is_solid(), "tick {t}: colonist {} stands inside solid {feet:?}: {}", a.id, at(&sim));
            assert!(down_in_pit(a) <= CLIMB_OUT_M + 1e-9, "tick {t}: colonist {} is {:.3} m down in the pit: {}", a.id, down_in_pit(a), at(&sim));
        }
        (was, stood) = (now, standing);
        if colony::cisterns(sim.fauna(), &sim.world().view())[0].complete {
            done = true;
            break;
        }
    }
    assert!(done, "the cistern was finished within {bound_s} s: {}", at(&sim));
    assert!(built(&sim).iter().all(|b| *b), "every cell of the cistern stands");
    for a in sim.fauna().animals() {
        assert!(down_in_pit(a) == 0.0, "colonist {} is left in the finished pit: {}", a.id, at(&sim));
    }
    assert_eq!(sim.fauna().animals().len(), 3, "all three colonists alive ({helper} the helper)");
}

/// **A thirsty colonist draws from the pit's bottom course when that is all the water there is**:
/// a thin film, a tenth of each bottom cell.
#[test]
fn a_thirsty_colonist_draws_a_thin_film_from_the_pits_bottom_course_from_outside() {
    let mut sim = sim_with(true, 40, 20);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin(), &sim.world().view());
    for c in &bp.dig {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    for c in &bp.cells {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin(), Vec::new(), 0.0).expect("a finished cistern");
    let bottom = TOP + 1 - DEEP;
    let mut put = 0.0;
    for z in Z0 + 1..=Z0 + INNER {
        for x in X0 + 1..=X0 + INNER {
            put += sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(x), y: bottom, z, volume_m3: 0.1 * V * V * V });
        }
    }
    let held = |sim: &Sim| colony::cisterns(sim.fauna(), &sim.world().view())[0].m3;
    assert!((held(&sim) - put).abs() < 1e-12, "fixture: the cistern counts the film ({} of {put})", held(&sim));
    let me = sim.spawn_colonist(At::Face { x: 18, y: TOP, z: Z0 + 2 }, 0.0).expect("a colonist");
    let want = 0.4 * 0.002;
    assert!(want < put, "fixture: the film holds the thirst");
    sim.fauna_mut().body_mut(me).thirst_m3 = want;
    let reach = sim.fauna().config().settlement.reach_m;
    let hatch = ((f64::from(X0 + 1 + INNER / 2) + 0.5) * V, (f64::from(Z0 + 1) + 0.5) * V);
    let before = held(&sim);
    let mut drank_at = None;
    for t in 1..=u64::from(200 * TICK_HZ) {
        sim.step();
        let a = sim.fauna().animals().iter().find(|a| a.id == me).expect("alive");
        assert!(down_in_pit(a) == 0.0, "tick {t}: it went down into the pit: {}", at(&sim));
        let [x, y, z] = body_cells(a, sim.world().config())[0];
        assert!(sim.world().view().free_at(i64::from(x), y, z) == 0.0, "tick {t}: it went into water: {}", at(&sim));
        if colony::ledger(sim.fauna()).water_drunk_m3 > 0.0 {
            drank_at = Some((a.pose, [x, y, z]));
            break;
        }
    }
    let Some((p, [x, y, z])) = drank_at else { panic!("it never drank from the film: {}", at(&sim)) };
    let d = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(d >= want * (1.0 - 1e-9), "it drank its thirst: {d} of {want}");
    assert!((before - held(&sim) - d).abs() < 1e-12, "the pit lost what it drank ({} for {d})", before - held(&sim));
    assert!(p.y_m >= f64::from(TOP + 1) * V - 1e-9, "it drank at or above ground level: y {}", p.y_m);
    let support = sim.world().view().material_at(i64::from(x), y - 1, z);
    assert!(matches!(support, Material::Soil | Material::StoneWall | Material::TimberWall), "it drank standing on the ground, kerb or lid: {support:?} below {x},{y},{z}");
    let dist = (p.x - hatch.0).hypot(p.z - hatch.1);
    assert!(dist <= reach + 1e-9, "it drank from within its reach ({reach} m) of the hatch: {dist:.3} m");
}
