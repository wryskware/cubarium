//! **TEST-PASS (independent), PIPES: the spring and the Core under the pipes.** With the
//! virtual pipes on, the spring's head-driven seep and the Core's pump are delivered every
//! hydraulic substep, a substep's share at that substep's head, spread evenly over the
//! standing water joined to the spring column (`design/water-pipes-2026-10-20.md`, "The
//! spring"). Expectations are hand-worked from that rule and the head law
//! (`head = aquifer / (porosity · footprint)`, `seep = k · (head − y·Δx) · dt`), never read off
//! the solver. Every knob the spring, the Core and the pipes read here is set explicitly.

use super::{exchange, spring_substep};
use crate::weather::{DayClock, DayMode};
use crate::{Command, Config, Core, Material, Pipes, WaterSleep, World};

const VOXEL_M: f64 = 0.25;
const CELL_M3: f64 = VOXEL_M * VOXEL_M * VOXEL_M;
const SUBSTEPS: u32 = 4;

fn pipes(pool: u32) -> Pipes {
    Pipes {
        enabled: true,
        manning_rock: 0.035,
        manning_soil: 0.03,
        cfl: 0.7,
        max_steps: 16,
        theta: 1.0,
        froude_max: 0.0,
        damping_per_s: 1.0,
        damping_depth_m: 0.05,
        spring_pool_columns: pool,
        ..Pipes::default()
    }
}

/// An 8 × 6 × 1 bedrock ring (no pores anywhere), 0.25 m cells, no weather, no sleep.
fn cfg(pool: u32) -> Config {
    Config {
        width: 8,
        height: 6,
        depth: 1,
        voxel_m: VOXEL_M,
        seed: 3,
        water_substeps: SUBSTEPS,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        aquifer_porosity: 0.1,
        spring_k_m2_per_s: 0.05,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        film_retention_rock_m: 0.002,
        film_retention_soil_m: 0.004,
        free_flow_deadband: 0.0,
        free_transfer_cap: 0.0,
        water_sleep: WaterSleep { enabled: false, ..WaterSleep::default() },
        pipes: pipes(pool),
        ..Config::default()
    }
}

fn wall(w: &mut World, x: i64) {
    for y in 1..w.config.height {
        w.apply(Command::SetMaterial { x, y, z: 0, material: Material::Bedrock });
    }
}

/// `cells` of settled water in column `x` from row 1 up.
fn pour(w: &mut World, x: i64, cells: f64) {
    let mut left = cells * CELL_M3;
    for y in 1..w.config.height {
        left -= w.apply(Command::AddWater { x, y, z: 0, volume_m3: left });
    }
    assert!(left.abs() < 1e-15, "fixture: column {x} refused {left}");
}

fn col(w: &World, x: i64) -> f64 {
    let v = w.view();
    (0..w.config.height).map(|y| v.free_at(x, y, 0)).sum()
}

/// The spring at (2, 1) in a pool: columns 1..=4 stand 1.5 cells deep on the floor (row 1); a
/// bedrock wall at x = 5; column 6 stands just as deep behind the wall; columns 0 and 7 are
/// dry (0 and 7 are neighbours round the ring). So the standing water joined to the spring
/// over submerged faces is exactly columns 1..=4; column 6 is reachable only through the wall
/// or across dry ground.
fn pool_world(pool: u32) -> World {
    let mut w = World::empty(cfg(pool));
    wall(&mut w, 5);
    for x in [1, 2, 3, 4, 6] {
        pour(&mut w, x, 1.5);
    }
    w.set_spring_cell(Some((2, 1, 0)));
    // Head 2 m (0.1 · 2 m² of footprint · 2 m = 0.4 m³) over a 0.25 m spring.
    w.apply(Command::ChargeAquifer { volume_m3: 0.4 });
    w
}

/// One substep's seep at the aquifer's present head: `k (head − y Δx) dt / substeps`.
fn quarter_seep(w: &World, aquifer: f64) -> f64 {
    let head = aquifer / (0.1 * 8.0 * VOXEL_M * VOXEL_M);
    0.05 * (head - 1.0 * VOXEL_M) * w.water_dt() / f64::from(SUBSTEPS)
}

/// **One substep's spring is shared evenly over the standing water joined to it, entering
/// at each column's surface, and never through a wall or onto dry ground.** Pool cap 9 (more
/// than the four joined columns): each of 1..=4 gains a quarter of the substep's seep, in its
/// surface cell (row 2, half full); row 1 of each and columns 0, 5, 6, 7 are untouched to the
/// bit. Cap 3: the spring column and its two nearest (1 and 3) take a third each; column 4,
/// one further, nothing. Defect caught: the seep dumped into the spring column alone (a
/// one-cell mound the pipes then have to spread), shares that reach the column behind the
/// wall (a flood fill over every wet column), a pool that ignores its cap or grows farthest
/// first, a share placed at the floor instead of the surface.
#[test]
fn a_substeps_spring_is_shared_over_its_pool_and_never_through_a_wall() {
    for (cap, members) in [(9u32, vec![1i64, 2, 3, 4]), (3, vec![1, 2, 3])] {
        let mut w = pool_world(cap);
        let a0 = w.aquifer_m3;
        let before: Vec<Vec<u64>> =
            (0..8).map(|x| (0..6).map(|y| w.view().free_at(x, y, 0).to_bits()).collect()).collect();
        let want = quarter_seep(&w, a0);
        spring_substep(&mut w);
        assert!((a0 - w.aquifer_m3 - want).abs() <= 1e-12 * want, "cap {cap}: the aquifer gave {} for {want}", a0 - w.aquifer_m3);
        let share = want / members.len() as f64 / CELL_M3;
        for x in 0..8i64 {
            let v = w.view();
            if members.contains(&x) {
                let row2 = v.free_at(x, 2, 0) - f64::from_bits(before[x as usize][2]);
                assert!((row2 - share).abs() <= 1e-12, "cap {cap}: column {x}'s surface cell gained {row2}, its share is {share}");
                for y in [0u32, 1, 3, 4, 5] {
                    assert_eq!(v.free_at(x, y, 0).to_bits(), before[x as usize][y as usize], "cap {cap}: column {x} row {y} changed");
                }
            } else {
                for y in 0..6u32 {
                    assert_eq!(
                        v.free_at(x, y, 0).to_bits(),
                        before[x as usize][y as usize],
                        "cap {cap}: column {x} (outside the pool) row {y} received spring water"
                    );
                }
            }
        }
    }
}

/// **A tick's spring is four quarter-tick seeps, each at the head the last one left.** Four
/// exchanges (four substeps, each opening with the spring's share) take the aquifer from
/// `a0` by `a ← a − k (a / P − y Δx) dt / 4` four times, and every drop of it is in the free
/// water (bedrock: the pipes move it, nothing takes it). With k / P = 1 per second the falling
/// head makes the four quarters 1.9 % less than one tick's seep at the starting head, far
/// over the 1e-9 tolerance. Defect caught: the spring still delivered once per tick (at the
/// starting head, or at the end of the tick into one column), a share per substep that is a
/// whole tick's (four times the stream), a substep that reads the tick's first head.
#[test]
fn a_ticks_spring_is_four_quarter_seeps_at_the_falling_head() {
    let mut w = pool_world(9);
    let free0: f64 = (0..8).map(|x| col(&w, x)).sum();
    let mut a = w.aquifer_m3;
    let a0 = a;
    for _ in 0..SUBSTEPS {
        a -= quarter_seep(&w, a);
    }
    let once = quarter_seep(&w, a0) * f64::from(SUBSTEPS);
    assert!((once - (a0 - a)) / once > 0.01, "fixture: the head falls too little to tell");
    for _ in 0..SUBSTEPS {
        exchange(&mut w, 1);
    }
    assert!((w.aquifer_m3 - a).abs() <= 1e-9 * (a0 - a), "aquifer {} against the four-quarter law's {a}", w.aquifer_m3);
    let gained = ((0..8).map(|x| col(&w, x)).sum::<f64>() - free0) * CELL_M3;
    assert!((gained - (a0 - a)).abs() <= 1e-9 * (a0 - a), "free water gained {gained}, the aquifer gave {}", a0 - a);
}

// ------------------------------------------------------------------ the Core's pump

const BASE: f64 = 2e-4;
/// A 120 min day, the dry season its first half.
const WET_TICK: u64 = 90 * 60 * crate::TICK_HZ as u64;
const DRY_TICK: u64 = 10 * 60 * crate::TICK_HZ as u64;

/// The same pool, the stream aquifer-fed through the Core (the head-driven seep off), the
/// reservoir charged to its set point so the substep's seep has no room and the pump no surge.
fn core_world(tick: u64) -> World {
    let mut c = cfg(9);
    c.spring_k_m2_per_s = 0.0;
    c.closed_water_budget = true;
    c.initial_atmosphere_m3 = 0.0;
    c.initial_aquifer_head_m = 0.0;
    c.reentry_m3_per_s = BASE;
    c.reentry_from_aquifer = true;
    c.reentry_floor_head_m = 0.0;
    c.core = Core {
        enabled: true,
        seep_per_pump: 2.0,
        reservoir_set_s: 10.0,
        reservoir_cap_s: 40.0,
        surge_per_pump: 1.5,
        surge_band_s: 3.0,
        dry_pump_share: 0.0,
        ..Core::default()
    };
    c.day = DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() };
    c.climate.dry_season = true;
    c.climate.dry_season_every_days = 1.0;
    c.climate.dry_season_len_days = 0.5;
    c.climate.dry_season_phase_days = 0.0;
    c.climate.dry_season_len_step_days = 0.0;
    c.climate.dry_season_wet_step_days = 0.0;
    let mut w = World::empty(c);
    wall(&mut w, 5);
    for x in [1, 2, 3, 4, 6] {
        pour(&mut w, x, 1.5);
    }
    w.set_spring_cell(Some((2, 1, 0)));
    w.apply(Command::ChargeAquifer { volume_m3: 0.4 });
    let set = 10.0 * BASE;
    w.aquifer_m3 -= set;
    w.reservoir_m3 += set;
    w.ledger.core_seep += set;
    w.tick = tick;
    w.weather.swell = 0.0;
    w
}

/// **The Core's pump runs every substep at its configured rate, and not at all in the dry
/// season** (`dry_pump_share` 0). Outside the season, at the set point (no seep room, no
/// surge), one exchange pumps `BASE · dt / 4` — booked, out of the reservoir, and into the
/// free water — and a whole tick's four reads back as a stream of exactly `BASE`. Inside it,
/// one exchange pumps nothing and the free water is untouched. Defect caught: the pump left at
/// once per tick (a whole tick's draw in the first substep, or none in the substeps and the
/// tick's in the spring phase), a substep share that ignores the season, a stream rate read
/// back from one substep only.
#[test]
fn the_cores_pump_delivers_its_rate_every_substep_and_nothing_in_the_dry_season() {
    let dt = core_world(WET_TICK).water_dt();
    let quarter = BASE * dt / f64::from(SUBSTEPS);

    let mut w = core_world(WET_TICK);
    let (pumped, res, free0) = (w.ledger.core_pumped, w.reservoir_m3, (0..8).map(|x| col(&w, x)).sum::<f64>());
    exchange(&mut w, 1);
    // What the pump books is what the cells took, and a cell's fill rounds at its own volume's
    // scale (~1e-18 m³ here): 1e-9 of the share is that rounding many times over, and still a
    // millionth of the smallest wrong answer (none, or four shares).
    let got = w.ledger.core_pumped - pumped;
    assert!((got - quarter).abs() <= 1e-9 * quarter, "one substep pumped {got}, its share is {quarter}");
    assert!((res - w.reservoir_m3 - got).abs() <= 1e-15 * quarter, "the reservoir paid {} for {got}", res - w.reservoir_m3);
    let placed = ((0..8).map(|x| col(&w, x)).sum::<f64>() - free0) * CELL_M3;
    assert!((placed - quarter).abs() <= 1e-9 * quarter, "the free water gained {placed}");

    let mut t = core_world(WET_TICK);
    let pumped = t.ledger.core_pumped;
    t.step_with(1);
    let swell = t.weather.swell;
    assert!(
        (t.weather().stream_m3_s - BASE * (1.0 + swell)).abs() <= 1e-9 * BASE,
        "the tick's stream read back {} for {}",
        t.weather().stream_m3_s,
        BASE * (1.0 + swell)
    );
    assert!((t.ledger.core_pumped - pumped - BASE * (1.0 + swell) * dt).abs() <= 1e-9 * BASE * dt);

    let mut d = core_world(DRY_TICK);
    let (pumped, free0) = (d.ledger.core_pumped, (0..8).map(|x| col(&d, x)).sum::<f64>());
    exchange(&mut d, 1);
    assert_eq!(d.ledger.core_pumped, pumped, "the pump ran in the dry season");
    assert_eq!((0..8).map(|x| col(&d, x)).sum::<f64>(), free0, "spring water arrived in the dry season");
    d.step_with(1);
    assert_eq!(d.weather().stream_m3_s, 0.0, "the dry season's stream");
    assert_eq!(d.ledger.core_pumped, pumped);
}
