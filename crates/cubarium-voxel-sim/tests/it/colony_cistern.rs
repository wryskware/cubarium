//! CISTERN, CISTERN-2 and CISTERN-3, the implementer's checks (Wrysk, 2026-12-07: the water store
//! is "a big cistern", its own building, filled first by colonists hauling water; "real water in
//! the tank yeah, and build thirst for colonists"; "store is its own thing"; 2026-12-08: covered,
//! in the ground, lined, a plank lid with an open draw hatch). Every expectation comes from the
//! knobs each case sets, never from a shipped default:
//! - the blueprint is a pit under its floor face (`inner × depth` cells, dug, not built), a liner
//!   floor and liner walls round it, a stone kerb round the footprint on the ground and a timber lid
//!   over the inside but its one hatch cell; the tank holds its inside's volume of the world's water;
//! - a fetch moves water out of the pond and pours it into the tank: the world's water is the same
//!   water moved (no evaporation here), the tank's cells hold what was poured, every layer's books
//!   closing every tick;
//! - a full tank stops the fetches; an unbuilt one takes none;
//! - the lined pit holds its water: nothing seeps out; the sun lifts it at the open-water rate over
//!   its hatch alone, and rain reaches it only through the hatch;
//! - a thirsty colonist drinks from the pond or the tank (down to its bottom course): the water
//!   leaves the world, its thirst falls by as much, the water goes to the air, and the books close;
//! - one with no water in reach weakens and dies of thirst at its lethal span;
//! - the general store takes no water: water in hand with no cistern is poured on the ground;
//! - a save keeps the cistern and a body's thirst.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, JobKind};
use cubarium_voxel_fauna::{Departure, Fauna, FaunaConfig, Founder, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 48;
const DEPTH: u32 = 16;
/// The ground's top row: room under it for the pit and its liner floor.
const TOP: u32 = 5;
const H: u32 = 12;
const Z: u32 = 8;
/// The pond: columns `POND_X` across `POND_Z`, the top soil cell dug out and filled with water.
const POND_X: std::ops::Range<u32> = 30..34;
const POND_Z: std::ops::Range<u32> = 6..11;

/// The knobs a case sets.
#[derive(Clone, Copy)]
struct Tank {
    inner: (u32, u32),
    depth: u32,
    load_m3: f64,
    /// The world day, seconds (the thirst's clock).
    day_s: f64,
    pond: bool,
    evaporation_m_per_s: f64,
    rain_m_per_s: f64,
    thirst: bool,
}

impl Default for Tank {
    fn default() -> Tank {
        Tank { inner: (2, 2), depth: 3, load_m3: 0.004, day_s: 1e6, pond: true, evaporation_m_per_s: 0.0, rain_m_per_s: 0.0, thirst: true }
    }
}

fn sim_with(t: Tank) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: t.day_s / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: DEPTH, voxel_m: V, day, evaporation_m_per_s: t.evaporation_m_per_s, rain_m_per_s: t.rain_m_per_s, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let cell = V * V * V;
    if t.pond {
        for z in POND_Z {
            for x in POND_X {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: TOP, z, material: Material::Air });
                let got = world.apply(WorldCommand::AddWater { x: i64::from(x), y: TOP, z, volume_m3: cell });
                assert!((got - cell).abs() < 1e-12, "fixture: a full pond cell ({got})");
            }
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.cistern.inner_x = t.inner.0;
    k.cistern.inner_z = t.inner.1;
    k.cistern.depth = t.depth;
    k.cistern.load_m3 = t.load_m3;
    k.cistern.fill_s = 1.0;
    k.thirst.on = t.thirst;
    k.thirst.drink_m3_per_day = 0.002;
    k.thirst.drink_days = 0.25;
    k.thirst.weak_days = 1.0;
    k.thirst.lethal_days = 2.0;
    k.thirst.weak_slow = 0.5;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn colonist(sim: &mut Sim, x: u32) -> u64 {
    sim.spawn_colonist_arriving(At::Face { x, y: TOP, z: Z }, 0.0, 1.0, 1.0).expect("a colonist")
}

fn closes(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}");
}

/// The one cistern's water, read off the world.
fn tank(sim: &Sim) -> colony::CisternWater {
    let all = colony::cisterns(sim.fauna(), &sim.world().view());
    assert_eq!(all.len(), 1, "one cistern: {all:?}");
    all[0]
}

/// The colony's water: the hands', loose and in stores (the ledger's own sum).
fn colony_m3(sim: &Sim) -> f64 {
    colony::holdings(sim.fauna(), sim.flora().config()).m3
}

/// The floor face a cistern at column `x` stands on.
fn origin(x: u32) -> [u32; 3] {
    [x, TOP, Z - 1]
}

/// A cistern on the floor face at column `x`, its pit dug and its liner, kerb and lid built into
/// the world (as the jobs would), complete.
fn built_cistern(sim: &mut Sim, x: u32) -> u64 {
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin(x), &sim.world().view());
    for c in &bp.dig {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    for c in &bp.cells {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin(x), Vec::new(), 0.0).expect("a cistern")
}

/// The cistern's inside cells at column `x`.
fn inside(sim: &Sim, x: u32) -> Vec<[u32; 3]> {
    colony::blueprints::cistern_inside(&sim.fauna().config().settlement, origin(x), &sim.world().config())
}

/// Fill the tank at column `x` to `share` of its inside, straight into the world.
fn fill(sim: &mut Sim, x: u32, share: f64) -> f64 {
    let cells = inside(sim, x);
    let mut put = 0.0;
    for c in cells {
        put += sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: share * V * V * V });
    }
    put
}

fn thirst(sim: &Sim, id: u64) -> f64 {
    sim.fauna().animals().iter().find(|a| a.id == id).expect("alive").thirst_m3
}

/// **The blueprint** (CISTERN-3) is a pit under its floor face and the cells round it: its inside,
/// `inner × depth` cells with the top course the floor face's own, is the dig (none of it a
/// building cell) and the capacity; the liner is its floor (one course under) and the cells beside
/// it course by course (not the corners), laid in place over the ground at no cost; the kerb is
/// the footprint's ring on the ground, stone; the lid covers the inside on that course, timber,
/// all but the hatch, the front row's middle cell, which stays open.
#[test]
fn the_blueprint_is_a_lined_pit_with_a_kerb_and_a_lid_but_its_hatch() {
    let t = Tank { inner: (3, 2), depth: 3, ..Tank::default() };
    let mut sim = sim_with(t);
    let o = [4, TOP, 3];
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, o, &sim.world().view());
    let (ix, iz, d) = (t.inner.0, t.inner.1, t.depth);
    let (ox, oz) = (ix + 2, iz + 2);
    let inside = colony::blueprints::cistern_inside(&sim.fauna().config().settlement, o, &sim.world().config());
    assert_eq!(inside.len() as u32, ix * iz * d);
    assert!(inside.iter().all(|c| c[1] <= TOP && c[1] > TOP - d), "the inside is under the floor face: {inside:?}");
    let mut dig = bp.dig.clone();
    dig.sort();
    let mut want = inside.clone();
    want.sort();
    assert_eq!(dig, want, "the pit is the dig");
    let hatch = [o[0] + 1 + ix / 2, TOP + 1, o[2] + 1];
    assert_eq!(colony::blueprints::cistern_hatch(&sim.fauna().config().settlement, o, &sim.world().config()), Some(hatch));
    let (mut liner, mut kerb, mut lid) = (0u32, 0u32, 0u32);
    for c in &bp.cells {
        assert!(!inside.contains(&c.cell), "no building cell in the pit: {:?}", c.cell);
        assert_ne!(c.cell, hatch, "the hatch stays open");
        let (dx, dz) = (c.cell[0] - o[0], c.cell[2] - o[2]);
        assert!(dx < ox && dz < oz, "inside the footprint: {:?}", c.cell);
        let ring = dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1;
        match c.material {
            Material::Liner => {
                liner += 1;
                assert_eq!(c.need, None, "laid in place over the ground, at no cost");
                let corner = (dx == 0 || dx == ox - 1) && (dz == 0 || dz == oz - 1);
                assert!(!corner, "no liner at a corner: {:?}", c.cell);
                let floor = c.cell[1] == TOP - d && !ring;
                let wall = ring && c.cell[1] <= TOP && c.cell[1] > TOP - d;
                assert!(floor || wall, "a liner cell is the pit's floor or wall: {:?}", c.cell);
            }
            Material::StoneWall => {
                kerb += 1;
                assert!(ring && c.cell[1] == TOP + 1, "the kerb is the ring on the ground: {:?}", c.cell);
                assert!(matches!(c.need, Some((colony::LotKey::Cells(m), q)) if m == Material::Rock as u8 && q > 0.0), "stone: {:?}", c.need);
            }
            Material::TimberWall => {
                lid += 1;
                assert!(!ring && c.cell[1] == TOP + 1, "the lid covers the inside on the ground's course: {:?}", c.cell);
                assert!(matches!(c.need, Some((colony::LotKey::Bio(colony::stock::BioFood::Wood), q)) if q > 0.0), "wood: {:?}", c.need);
            }
            m => panic!("a {m:?} cell in a cistern: {:?}", c.cell),
        }
    }
    assert_eq!(liner, ix * iz + 2 * (ix + iz) * d, "the liner's floor and walls");
    assert_eq!(kerb, ox * oz - ix * iz, "the kerb's ring");
    assert_eq!(lid, ix * iz - 1, "the lid, but the hatch");
    let id = colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    let w = tank(&sim);
    assert_eq!(w.building, id);
    assert!(!w.complete, "not built yet");
    let want = f64::from(ix * iz * d) * V * V * V;
    assert!((w.capacity_m3 - want).abs() < 1e-12, "capacity {} against the inside's {want}", w.capacity_m3);
    assert_eq!(w.m3, 0.0);
    let state = colony::state(sim.fauna());
    assert_eq!(state.buildings.get(id).expect("it").store, None, "a cistern has no store");
    let digs: Vec<_> = state.designations.list.iter().filter(|d| matches!(d.kind, colony::DesignationKind::Dig { .. })).collect();
    let builds = state.designations.list.iter().filter(|d| matches!(d.kind, colony::DesignationKind::Build { .. })).count();
    assert!(!digs.is_empty() && builds == 0, "its pit's Dig orders open first, its Build orders once it is dug");
}

/// **A fetch moves the pond's water into the tank**: a colonist with nothing else to do walks to
/// the pond, fills, carries and pours. With no evaporation and no rain the world's water is the
/// same water moved: its total is unchanged while the hands hold none; the tank's cells hold what
/// the colony poured (`water_to_world_m3`), the pond lost what it drew (`water_from_world_m3`),
/// each trip at most one load, and every layer's books close every tick.
#[test]
fn a_fetch_moves_the_ponds_water_into_the_tank() {
    let t = Tank::default();
    let mut sim = sim_with(t);
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    let world_before = sim.world().view().total_water_m3();
    let mut fetched = false;
    for _ in 0..6000 {
        sim.step();
        closes(&sim, "every tick");
        let (_, job, carry, _) = colony::colonist(sim.fauna(), me).expect("the colonist");
        fetched |= job.kind == JobKind::Fetch;
        if let Some(h) = carry.load.as_ref() {
            assert!(h.stock.m3() <= t.load_m3 + 1e-12, "one load at most in hand: {:?}", h.stock);
        }
        let now = sim.world().view().total_water_m3();
        assert!((world_before - now - colony_m3(&sim)).abs() < 1e-12, "the world's water and the hands' are the same water");
        if tank(&sim).m3 >= 2.0 * t.load_m3 - 1e-12 && carry.load.is_none() {
            break;
        }
    }
    assert!(fetched, "it took the fetch");
    let w = tank(&sim);
    let l = colony::ledger(sim.fauna());
    assert!(w.m3 >= 2.0 * t.load_m3 - 1e-12, "two loads poured: {w:?}");
    assert!((w.m3 - l.water_to_world_m3).abs() < 1e-12, "the tank holds what was poured: {} against {}", w.m3, l.water_to_world_m3);
    assert!((l.water_from_world_m3 - l.water_to_world_m3 - colony_m3(&sim)).abs() < 1e-12, "drawn = poured + in hand");
    assert!((sim.world().view().total_water_m3() - world_before).abs() < 1e-12, "hands empty: the world's water is whole");
}

/// **A full tank stops the fetches.** A one-cell tank takes loads while it has room for one more,
/// then no colonist fetches again; it never holds more than its capacity.
#[test]
fn a_tank_with_no_room_for_a_load_takes_no_more_fetches() {
    let t = Tank { inner: (1, 1), depth: 1, load_m3: 0.004, ..Tank::default() };
    let cap = V * V * V;
    let loads = (cap / t.load_m3).floor();
    let mut sim = sim_with(t);
    let ids = [colonist(&mut sim, 12), colonist(&mut sim, 14)];
    built_cistern(&mut sim, 8);
    let mut full_at = None;
    for tick in 0..12_000u32 {
        sim.step();
        let w = tank(&sim);
        assert!(w.m3 <= cap + 1e-12, "never past its capacity: {w:?}");
        let fetching = ids.iter().any(|&id| colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind == JobKind::Fetch));
        match full_at {
            None if w.m3 >= loads * t.load_m3 - 1e-12 && !fetching => full_at = Some(tick),
            Some(_) => assert!(!fetching, "no fetch once it has no room for a load (tick {tick})"),
            None => {}
        }
        if full_at.is_some_and(|f| tick > f + 2000) {
            break;
        }
    }
    assert!(full_at.is_some(), "it filled: {:?}", tank(&sim));
    let w = tank(&sim);
    assert!(cap - w.m3 < t.load_m3 + 1e-9, "no room left for a load: {w:?}");
    closes(&sim, "full");
}

/// The pond of [`fetch_until_idle`]: columns 30..34 by 7..10, the top soil cell dug out and
/// filled to `rim_share` of a cell; the `core` columns dug a cell deeper, that cell full.
const POND4_X: std::ops::Range<u32> = 30..34;
const POND4_Z: std::ops::Range<u32> = 7..10;

/// What [`fetch_until_idle`] saw.
struct PondRun {
    pond0: f64,
    /// Each pond cell's free water at the end, m³.
    left: Vec<f64>,
    tank: colony::CisternWater,
    rim_thin_at: Option<u32>,
    core_drawn_at: Option<u32>,
}

/// **Three colonists fetch from the pond into a tank with room for all of it** until none has
/// fetched for 3000 ticks; at every tick with no fetch under way no water is reserved inbound to
/// the tank. The books close at the end.
fn fetch_until_idle(t: Tank, rim_share: f64, core: &[[u32; 2]]) -> PondRun {
    let mut sim = sim_with(Tank { pond: false, ..t });
    let cell = V * V * V;
    for z in POND4_Z {
        for x in POND4_X {
            let deep = core.contains(&[x, z]);
            for y in if deep { TOP - 1..=TOP } else { TOP..=TOP } {
                sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
            }
            if deep {
                let got = sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(x), y: TOP - 1, z, volume_m3: cell });
                assert!((got - cell).abs() < 1e-12, "fixture: a full deep cell");
            }
            let got = sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(x), y: TOP, z, volume_m3: rim_share * cell });
            assert!((got - rim_share * cell).abs() < 1e-12, "fixture: the rim's water");
        }
    }
    let pond0 = sim.world().view().stored_m3();
    let ids = [colonist(&mut sim, 14), colonist(&mut sim, 16), colonist(&mut sim, 18)];
    let b = built_cistern(&mut sim, 8);
    assert!(tank(&sim).capacity_m3 > pond0 + t.load_m3, "fixture: the tank has room for the whole pond");
    let pond_cells: Vec<[u32; 3]> = POND4_Z.flat_map(|z| POND4_X.flat_map(move |x| [[x, TOP, z], [x, TOP - 1, z]])).collect();
    let (mut idle_since, mut rim_thin_at, mut core_drawn_at) = (0u32, None, None);
    for tick in 0..60_000u32 {
        sim.step();
        let fetching = ids.iter().any(|&id| colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind == JobKind::Fetch));
        if !fetching {
            let state = colony::state(sim.fauna());
            assert!(state.reservations.inbound_cistern(b, None).abs() < 1e-15, "no fetch under way, nothing reserved inbound (tick {tick}): {:?}", state.reservations);
        }
        let view = sim.world().view();
        if rim_thin_at.is_none() && view.free_at(i64::from(POND4_X.start), TOP, POND4_Z.start) * cell < t.load_m3 {
            rim_thin_at = Some(tick);
        }
        if core_drawn_at.is_none() && core.iter().all(|c| view.free_at(i64::from(c[0]), TOP - 1, c[1]) * cell < t.load_m3) {
            core_drawn_at = Some(tick);
        }
        idle_since = if fetching { 0 } else { idle_since + 1 };
        if idle_since > 3000 {
            break;
        }
    }
    assert!(idle_since > 3000, "the fetches ended");
    let view = sim.world().view();
    let left: Vec<f64> = pond_cells.iter().map(|c| view.free_at(i64::from(c[0]), c[1], c[2]) * cell).collect();
    let w = tank(&sim);
    let l = colony::ledger(sim.fauna());
    assert!(w.capacity_m3 - w.m3 > t.load_m3, "the tank still had room: {w:?}");
    assert!((w.m3 - l.water_to_world_m3).abs() < 1e-12, "the tank holds what was poured");
    assert!(pond0 - left.iter().sum::<f64>() - w.m3 - colony_m3(&sim) > -1e-9, "the tank's water came out of the pond");
    assert!(colony::state(sim.fauna()).reservations.0.is_empty(), "nothing reserved at the end");
    closes(&sim, "the end");
    PondRun { pond0, left, tank: w, rim_thin_at, core_drawn_at }
}

/// **A tank with room keeps being fetched for as the pond recedes** (CISTERN-4). A pond with a
/// shallow rim and a deep middle: the rim one cell deep, filled to 0.4 of a cell (a load and a
/// half a cell), the middle two columns a cell deeper, that cell full, beside no bank. The tank's
/// room is more than the whole pond. The rim is drawn down under a load a cell, and the fetches
/// go on from the deep middle: at the end no pond cell holds a load, and no water is reserved
/// while no fetch is under way.
#[test]
fn a_tank_with_room_keeps_being_fetched_for_as_the_pond_recedes() {
    let t = Tank { thirst: false, ..Tank::default() };
    let r = fetch_until_idle(t, 0.4, &[[31, 8], [32, 8]]);
    assert!(r.rim_thin_at.is_some(), "the rim was drawn down under a load a cell");
    assert!(r.core_drawn_at.is_some(), "the deep middle was fetched from too: pond cells hold {:?}", r.left);
    assert!(r.left.iter().all(|&m| m < t.load_m3), "no pond cell holds a load at the end: {:?}", r.left);
}

/// **Water thinned under a load a cell is still fetched** (CISTERN-4; round 3's run stopped
/// fetching with 56 l in its pond, under 0.4 l a cell against a 0.5 l load). A flat pond of 12
/// cells each 0.2 full (0.78 of a load each, 9.4 loads in all): a colonist fills its vessel from
/// several cells within its reach. Hand-worked bound: the fetches stop only when the water within
/// reach of every face is under a load; from the bank beside a corner of the pond a colonist
/// (reach 0.5 m, so 0.75 m across: three cells at 0.25 m) reaches at least four pond cells (the
/// corner, the two beside it and the one between them), so on a level pond the fetches stop with
/// under a quarter of a load a cell: under 3 of the 9.4 loads stay. Half the pond reaching the
/// tank leaves room for the water not lying level; none does when only a cell holding a whole
/// load is drawn from.
#[test]
fn water_thinned_under_a_load_a_cell_is_still_fetched() {
    let t = Tank { thirst: false, ..Tank::default() };
    let r = fetch_until_idle(t, 0.2, &[]);
    assert!(r.tank.m3 >= r.pond0 / 2.0, "half the pond fetched at least: tank {:?} of a pond of {} m3, left {:?}", r.tank, r.pond0, r.left);
}

/// **An unbuilt cistern takes no water**: a placed blueprint with its walls still to build offers
/// no fetch, and nothing leaves the pond for it.
#[test]
fn an_unbuilt_cistern_takes_no_water() {
    let mut sim = sim_with(Tank::default());
    let me = colonist(&mut sim, 12);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin(6), &sim.world().view());
    assert!(!bp.cells.is_empty());
    colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    for _ in 0..600 {
        sim.step();
        let job = colony::colonist(sim.fauna(), me).expect("the colonist").1;
        assert_ne!(job.kind, JobKind::Fetch, "no fetch for an unbuilt cistern");
    }
    assert_eq!(colony::ledger(sim.fauna()).water_from_world_m3, 0.0);
}

/// A world holding a built, full tank at column 8 and nothing else wet, its water stepped by the
/// world's own CPU water (`water::step`; the colony's tests above run a frozen arena): the world
/// and the tank's inside cells.
fn tank_world(t: Tank) -> (World, Vec<[u32; 3]>) {
    let mut sim = sim_with(t);
    built_cistern(&mut sim, 8);
    let cap = tank(&sim).capacity_m3;
    let put = fill(&mut sim, 8, 1.0);
    assert!((put - cap).abs() < 1e-12, "fixture: full ({put} of {cap})");
    let cells = inside(&sim, 8);
    (sim.world().clone(), cells)
}

fn held(w: &World, cells: &[[u32; 3]]) -> f64 {
    cells.iter().map(|c| w.view().free_at(i64::from(c[0]), c[1], c[2])).sum::<f64>() * V * V * V
}

/// **The lined pit holds its water** (CPU water). A full pit in soil, no rain, no sun, stepped
/// 6000 ticks (300 s): its inside loses nothing (the liner is sealed); no free water stands
/// anywhere outside it; the world's books close.
#[test]
fn the_lined_pit_holds_its_water() {
    let t = Tank { pond: false, thirst: false, ..Tank::default() };
    let (mut w, cells) = tank_world(t);
    let cap = held(&w, &cells);
    let n = 6000;
    for _ in 0..n {
        cubarium_voxel::water::step(&mut w, 1);
    }
    assert!(w.view().water_residual().abs() < 1e-9, "the world's books: {}", w.view().water_residual());
    let lost = cap - held(&w, &cells);
    assert!(lost.abs() <= 1e-12, "the pit lost {lost} of {cap}");
    let mut outside = 0.0;
    for x in 0..W {
        for y in 0..H {
            for z in 0..DEPTH {
                if !cells.contains(&[x, y, z]) {
                    outside += w.view().free_at(i64::from(x), y, z);
                }
            }
        }
    }
    assert!(outside * V * V * V < 1e-9, "no free water outside the pit: {outside}");
}

/// **The sun lifts the pit's water through its hatch alone** (CPU water). Open budget, evaporation
/// `e` m/s: each tick the pit loses `e × DT × cell area` from the hatch's one column, the only
/// water open to the sky (the lid covers the rest), and nothing else.
#[test]
fn evaporation_lifts_the_pits_water_through_its_hatch_alone() {
    let e = 1e-5;
    let t = Tank { pond: false, thirst: false, evaporation_m_per_s: e, ..Tank::default() };
    let (mut w, cells) = tank_world(t);
    let before = held(&w, &cells);
    let n = 200;
    for _ in 0..n {
        cubarium_voxel::water::step(&mut w, 1);
    }
    let lost = before - held(&w, &cells);
    let secs = f64::from(n) * cubarium_voxel::DT;
    let want = secs * e * V * V;
    assert!((lost - want).abs() <= 1e-3 * want, "lost {lost} against the hatch's evaporation, {want}");
    assert!(w.view().water_residual().abs() < 1e-9, "the world's books: {}", w.view().water_residual());
}

/// **Rain reaches the pit only through its hatch** (CPU water, open budget's prescribed rain `r`
/// m/s, no sun): the pit gains at least the rain on the hatch's column and, with what runs off
/// the lid into the hatch, at most the rain on the lid and the hatch (never the kerb's or the
/// ground's beyond). Prints the share that came off the lid.
#[test]
fn rain_reaches_the_pit_only_through_its_hatch() {
    let r = 2e-5;
    let t = Tank { pond: false, thirst: false, rain_m_per_s: r, ..Tank::default() };
    let (mut w, cells) = tank_world(t);
    // Half full, so the rain has room.
    for c in &cells {
        w.apply(WorldCommand::RemoveWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: 0.5 * V * V * V });
    }
    let before = held(&w, &cells);
    let n = 200;
    for _ in 0..n {
        cubarium_voxel::water::step(&mut w, 1);
    }
    let gained = held(&w, &cells) - before;
    let per_column = f64::from(n) * r * cubarium_voxel::DT * V * V;
    let inner = f64::from(t.inner.0 * t.inner.1);
    assert!(gained >= (1.0 - 1e-3) * per_column && gained <= (1.0 + 1e-3) * inner * per_column, "gained {gained}: the hatch's rain {per_column}, the lid's and hatch's {}", inner * per_column);
    eprintln!("rain into the covered pit: {:.2} hatch columns' worth ({} columns under the lid and hatch)", gained / per_column, inner);
    assert!(w.view().water_residual().abs() < 1e-9, "the world's books: {}", w.view().water_residual());
}

/// **A thirsty colonist drinks from the tank** when it is the only water: it takes the drink job,
/// the tank's water falls by what it drank, its thirst by as much, and the water goes on to the
/// air (closed cycle: the world's total, stores and atmosphere, is unchanged); every book closes.
#[test]
fn a_thirsty_colonist_drinks_from_the_tank() {
    let mut sim = sim_with(Tank { pond: false, ..Tank::default() });
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    fill(&mut sim, 8, 0.5);
    let want = 0.5 * 0.002;
    sim.fauna_mut().body_mut(me).thirst_m3 = want;
    let before = tank(&sim).m3;
    let mut drank = false;
    for _ in 0..4000 {
        sim.step();
        closes(&sim, "every tick");
        drank |= colony::colonist(sim.fauna(), me).expect("alive").1.kind == JobKind::Drink;
        if colony::ledger(sim.fauna()).water_drunk_m3 > 0.0 {
            break;
        }
    }
    assert!(drank, "it went to drink");
    let d = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(d >= want && d < want * (1.0 + 1e-3), "it drank its thirst (what it was short when it drank): {d} of {want}");
    assert!((before - tank(&sim).m3 - d).abs() < 1e-12, "the tank lost what it drank");
    assert!(thirst(&sim, me) < 1e-3 * want, "its thirst fell by what it drank: {}", thirst(&sim, me));
}

/// **It draws from the bottom course** (CISTERN-3: a colonist lowers its vessel through the
/// hatch): with water only in the pit's lowest course, a thirsty colonist on the ground in front
/// still drinks its thirst from it, and a fetcher still pours into it.
#[test]
fn a_thirsty_colonist_drinks_from_the_pits_bottom_course() {
    let mut sim = sim_with(Tank { pond: false, ..Tank::default() });
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    let bottom: Vec<[u32; 3]> = inside(&sim, 8).into_iter().filter(|c| c[1] == TOP + 1 - 3).collect();
    for c in &bottom {
        sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: 0.5 * V * V * V });
    }
    let want = 0.5 * 0.002;
    sim.fauna_mut().body_mut(me).thirst_m3 = want;
    let before = tank(&sim).m3;
    for _ in 0..4000 {
        sim.step();
        closes(&sim, "every tick");
        if colony::ledger(sim.fauna()).water_drunk_m3 > 0.0 {
            break;
        }
    }
    let d = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(d >= want && d < want * (1.0 + 1e-3), "it drank its thirst from the bottom course: {d} of {want}");
    assert!((before - tank(&sim).m3 - d).abs() < 1e-12, "the pit lost what it drank");
    let p = sim.fauna().animals().iter().find(|a| a.id == me).expect("alive").pose;
    assert!(p.y_m >= f64::from(TOP + 1) * V - 1e-9, "it drank from the ground, never down in the pit: y {}", p.y_m);
}

/// **A thirsty colonist drinks from the pond** (no tank): the pond loses what it drank, its thirst
/// falls; the world's books (open budget: the drink leaves the world) and the colony's close.
#[test]
fn a_thirsty_colonist_drinks_from_the_pond() {
    let mut sim = sim_with(Tank::default());
    let me = colonist(&mut sim, 26);
    let want = 0.4 * 0.002;
    sim.fauna_mut().body_mut(me).thirst_m3 = want;
    let before = sim.world().view().stored_m3();
    for _ in 0..4000 {
        sim.step();
        closes(&sim, "every tick");
        if colony::ledger(sim.fauna()).water_drunk_m3 > 0.0 {
            break;
        }
    }
    let d = colony::ledger(sim.fauna()).water_drunk_m3;
    assert!(d >= want && d < want * (1.0 + 1e-3), "it drank its thirst (what it was short when it drank): {d} of {want}");
    assert!((before - sim.world().view().stored_m3() - d).abs() < 1e-12, "the pond lost what it drank");
    assert_eq!(colony_m3(&sim), 0.0, "the drink was never colony stock");
}

/// **No water in reach: it weakens, then dies of thirst at its lethal span.** A 60 s day, lethal
/// at 2 days of need (120 s from slaked): no death before 0.95 of it, dead by 1.05 of it, of
/// desiccation; past `weak_days` its thirst slows it.
#[test]
fn with_no_water_in_reach_a_colonist_weakens_and_dies_of_thirst() {
    let t = Tank { pond: false, day_s: 60.0, ..Tank::default() };
    let mut sim = sim_with(t);
    let me = colonist(&mut sim, 12);
    let k = sim.fauna().config().settlement.thirst;
    let lethal_ticks = (k.lethal_days * t.day_s / cubarium_voxel::DT) as u64;
    let mut weak_seen = false;
    let mut died = None;
    for tick in 0..lethal_ticks * 11 / 10 {
        sim.step();
        if let Some(a) = sim.fauna().animals().iter().find(|a| a.id == me) {
            let f = cubarium_voxel_fauna::thirst::speed_factor(sim.fauna().config(), a);
            let days = k.days(a.thirst_m3);
            if days > k.weak_days + 0.1 {
                assert!(f < 1.0, "weak past weak_days ({days} days): {f}");
                weak_seen = true;
            } else if days < k.weak_days {
                assert_eq!(f, 1.0, "not weak before weak_days");
            }
        } else if died.is_none() {
            died = Some(tick);
        }
    }
    assert!(weak_seen, "it weakened");
    let died = died.expect("it died of thirst");
    assert!(died as f64 >= 0.95 * lethal_ticks as f64 && died as f64 <= 1.05 * lethal_ticks as f64, "died at tick {died}, lethal at {lethal_ticks}");
    assert_eq!(sim.fauna().view().ledger.departed_founder(Founder::Colonist, Departure::Desiccation), 1, "of thirst");
}

/// **The general store takes no water** (Wrysk: "store is its own thing"): a colonist holding
/// water with a roomy store and no cistern never hauls it to the store; it pours it out on the
/// ground (booked `water_to_world_m3`), and the store holds none.
#[test]
fn the_general_store_refuses_water() {
    let mut sim = sim_with(Tank { pond: false, thirst: false, ..Tank::default() });
    let me = colonist(&mut sim, 12);
    let store = colony::place_store(sim.fauna_mut(), [20.5 * V, f64::from(TOP + 1) * V, (f64::from(Z) + 0.5) * V], V, 1000.0).unwrap();
    colony::give_carry(sim.fauna_mut(), me, colony::stock::Stock::Water { m3: 0.002 }).unwrap();
    for _ in 0..400 {
        sim.step();
        closes(&sim, "every tick");
        let job = colony::colonist(sim.fauna(), me).expect("alive").1;
        assert_ne!(job.dest, Some(colony::Dest::Store(store)), "never hauled to the store");
    }
    let state = colony::state(sim.fauna());
    assert_eq!(state.stores.get(store).expect("the store").held(colony::stock::Measure::M3), 0.0);
    assert!(colony::colonist(sim.fauna(), me).expect("alive").2.load.is_none(), "poured out");
    assert!((colony::ledger(sim.fauna()).water_to_world_m3 - 0.002).abs() < 1e-12, "into the world");
}

/// **A save keeps the cistern and a body's thirst**: the colony's state and the colonist's thirst
/// load back as they were.
#[test]
fn a_save_round_trip_keeps_the_cistern_and_the_thirst() {
    let mut sim = sim_with(Tank::default());
    let me = colonist(&mut sim, 12);
    built_cistern(&mut sim, 8);
    sim.fauna_mut().body_mut(me).thirst_m3 = 0.000123;
    sim.step();
    let back = saved::decode_fauna(&sim.fauna().save()).expect("its own save loads");
    assert_eq!(colony::state(&back), colony::state(sim.fauna()));
    let a = back.animals().iter().find(|a| a.id == me).expect("the colonist");
    assert_eq!(a.thirst_m3, thirst(&sim, me));
    assert_eq!(colony::cisterns(&back, &sim.world().view()), colony::cisterns(sim.fauna(), &sim.world().view()));
}

/// **The goal's arithmetic**: a party's water need a day is `thirst.drink_m3_per_day` each.
#[test]
fn a_partys_water_need_is_each_colonists_daily_drink() {
    let mut config = FaunaConfig::default();
    config.settlement.thirst.drink_m3_per_day = 0.002;
    assert!((colony::water_need_m3_per_day(&config, 3) - 0.006).abs() < 1e-15);
    assert_eq!(colony::water_need_m3_per_day(&config, 0), 0.0);
}
