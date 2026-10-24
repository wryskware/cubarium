//! **DIRECT-WETTING-2**: the direct founding's ground water around standing and running
//! water. Hand-worked tiny fixtures at 0.25 m cells (a cell holds 1/64 m³, a face catches
//! rain on 1/16 m²); every knob the pour reads is set here, and every expectation follows
//! from the rule, not from a run:
//!
//! - a pool standing on soil perched on rock fills that soil to saturation out of its own
//!   water, and stands lower by exactly that; soil beside it, with no water over it, is
//!   left as it was (the soil model moves water only down a column);
//! - rain a rock face sheds runs onto the perched ground below it, which keeps it;
//! - the spring's course holds water at tick 0, the soil perched under it is full, and the
//!   opening shower's swollen stream leaves its held film and full soil on banks the
//!   steady stream does not reach;
//! - the books close in every case.

use crate::{Command, Config, Material, World, poured};

const V: f64 = 0.25;
const CELL: f64 = V * V * V;
const AREA: f64 = V * V;
const EPS: f64 = 1e-12;

fn books_close(w: &World, total: f64, residual: f64) {
    let v = w.view();
    assert!((v.total_water_m3() - total).abs() < EPS, "water made or lost: {} vs {total}", v.total_water_m3());
    assert!((v.total_residual() - residual).abs() < EPS, "residual {} was {residual}", v.total_residual());
}

fn set(w: &mut World, xs: std::ops::RangeInclusive<i64>, ys: std::ops::RangeInclusive<u32>, zs: &[u32], m: Material) {
    for x in xs {
        for &z in zs {
            for y in ys.clone() {
                w.apply(Command::SetMaterial { x, y, z, material: m });
            }
        }
    }
}

fn closed(width: u32, height: u32, rain_m_per_s: f64, atmosphere_m3: f64) -> Config {
    let mut c = Config {
        width,
        height,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: atmosphere_m3,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s,
        evaporation_m_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        ..Config::default()
    };
    c.climate.opening_min_s = 60.0;
    c.climate.shower.rate_r0 = 1.0;
    c
}

/// A pool of one full row over soil perched on rock, under a roof the shower cannot get
/// through: its 4 soil cells (pore capacity `p`, dry) take `4 p` cells of its water and
/// are saturated; the 4 cells of pool keep `1 - p` each. A soil patch two columns over,
/// dry and roofed alike, stays dry.
#[test]
fn a_pool_on_perched_soil_fills_the_soil_under_it_and_not_the_soil_beside_it() {
    let mut w = World::empty(closed(10, 9, 0.01, 1.0));
    let both = [0u32, 1];
    set(&mut w, 0..=9, 0..=1, &both, Material::Rock);
    // The bowl: walls at x = 0 and 3 to row 4, soil floor at row 2 under x = 1..=2.
    set(&mut w, 0..=0, 2..=4, &both, Material::Rock);
    set(&mut w, 3..=3, 2..=4, &both, Material::Rock);
    set(&mut w, 1..=2, 2..=2, &both, Material::Soil);
    // The patch beside it: soil at row 2 under x = 5, open to the bowl's side.
    set(&mut w, 5..=5, 2..=2, &both, Material::Soil);
    // A roof over everything.
    set(&mut w, 0..=9, 7..=7, &both, Material::Rock);
    for x in 1..=2 {
        for z in both {
            let took = w.apply(Command::AddWater { x, y: 3, z, volume_m3: CELL });
            assert!((took - CELL).abs() < EPS);
        }
    }
    let p = w.config().materials.pore_capacity(Material::Soil);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());

    poured::pour(&mut w, true, &[]);

    for z in both {
        for x in 1..=2 {
            assert!((w.view().pore_at(x, 2, z) - 1.0).abs() < EPS, "soil under the pool at ({x}, 2, {z})");
            let left = w.view().free_at(x, 3, z);
            assert!((left - (1.0 - p)).abs() < EPS, "the pool stands lower by the soil's room: {left}");
            assert_eq!(w.view().free_at(x, 4, z), 0.0);
        }
        assert_eq!(w.view().pore_at(5, 2, z), 0.0, "the soil beside the pool, with nothing over it, is untouched");
    }
    assert!((w.atmosphere_m3() - sky).abs() < EPS, "no rain reached under the roof");
    books_close(&w, total, residual);
}

/// A rock block's flat top (3 columns) sheds all its rain over its two edges, a quarter of
/// the top's rain to each edge cell; the east edge's share lands on a soil bench perched
/// on rock (row 2, under x = 4..=5), whose first column keeps it with its own rain, all of
/// it, where it lands. The same bench with no rock above it keeps only its own rain.
#[test]
fn rain_shed_by_rock_soaks_the_perched_ground_it_runs_onto() {
    // A shower of 0.01 m: R0 = 0.01 / 60 m/s for the minute at rate 1.
    let rain = 0.01 / 60.0;
    let d = rain * 60.0;
    let mut cfg = closed(14, 9, rain, 10.0);
    cfg.climate.shower.rate_r0 = 1.0;
    let mut w = World::empty(cfg);
    let both = [0u32, 1];
    set(&mut w, 0..=13, 0..=1, &both, Material::Rock);
    // The block: x = 1..=3, rows 2..=5.
    set(&mut w, 1..=3, 2..=5, &both, Material::Rock);
    // Bench A against it (x = 4..=5) and bench B in the open (x = 9..=10), both soil on rock.
    set(&mut w, 4..=5, 2..=2, &both, Material::Soil);
    set(&mut w, 9..=10, 2..=2, &both, Material::Soil);
    let p = w.config().materials.pore_capacity(Material::Soil);
    let fill = |m3: f64| m3 / (p * CELL);
    assert!(2.5 * d * AREA < p * CELL, "the fixture's bench keeps everything it gets");
    let (total, residual) = (w.view().total_water_m3(), w.view().total_residual());

    poured::pour(&mut w, true, &[]);

    for z in both {
        let foot = w.view().pore_at(4, 2, z);
        let far = w.view().pore_at(5, 2, z);
        // 3 top cells per z, 2 edges per z: each edge gets 1.5 cells' rain.
        assert!((foot - fill(2.5 * d * AREA)).abs() < EPS, "the block's foot keeps its own and the shed rain: {foot}");
        assert!((far - fill(d * AREA)).abs() < EPS, "the bench's far column keeps its own rain: {far}");
        for x in 9..=10 {
            let open = w.view().pore_at(x, 2, z);
            assert!((open - fill(d * AREA)).abs() < EPS, "the open bench keeps only its own rain: {open}");
        }
    }
    books_close(&w, total, residual);
}

/// A shelf 16 wide with a spring on its top row at x = 6, z = 0: the course runs west to
/// the lip at x = 3 along z = 0; at z = 1 a bank one row higher, soil perched on rock.
fn shelf(gain: f64, bed: Material) -> World {
    let mut c = closed(16, 12, 0.0, 1.0);
    c.reentry_from_aquifer = false;
    c.reentry_m3_per_s = 0.001;
    c.climate.stream_floor_rh = 0.0;
    c.climate.storm_stream_gain = gain;
    c.climate.shower.rate_r0 = 1.0;
    c.climate.downpour.rate_r0 = 2.0;
    c.climate.swell_rise_s = 45.0;
    c.core.enabled = false;
    c.climate.dry_season = false;
    c.pipes.enabled = true;
    c.film_retention_rock_m = 0.001;
    c.film_retention_soil_m = 0.004;
    c.film_hold_m = 0.0001;
    let mut w = World::empty(c);
    set(&mut w, 0..=15, 1..=1, &[0, 1], Material::Rock);
    set(&mut w, 4..=11, 2..=4, &[0, 1], Material::Rock);
    set(&mut w, 4..=11, 5..=5, &[0], bed);
    set(&mut w, 4..=11, 5..=5, &[1], Material::Rock);
    set(&mut w, 4..=11, 6..=6, &[1], Material::Soil);
    w.set_spring_cell(Some((6, 6, 0)));
    w
}

/// The steady stream runs in its bed at tick 0 and fills the soil perched under it, paid
/// for by the stream's own store; soil off its course stays dry, and the bank above it,
/// which the steady stream does not reach, stays dry without a shower.
#[test]
fn the_course_holds_water_at_tick_zero_and_fills_the_perched_soil_under_it() {
    let mut w = shelf(0.0, Material::Soil);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    let pore = w.pore_m3();

    poured::pour(&mut w, false, &[]);

    assert_eq!(w.tick(), 0);
    for x in 4..=6 {
        assert!(w.view().free_at(x, 6, 0) > 0.0, "dry course cell ({x}, 6, 0)");
        assert!((w.view().pore_at(x, 5, 0) - 1.0).abs() < EPS, "perched soil under the course at ({x}, 5, 0)");
        assert_eq!(w.view().free_at(x, 7, 1), 0.0, "the bank is over the steady stream");
        assert_eq!(w.view().pore_at(x, 6, 1), 0.0, "the bank's soil is not under water");
    }
    assert_eq!(w.view().pore_at(10, 5, 0), 0.0, "soil off the course stays dry");
    let paid = sky - w.atmosphere_m3();
    assert!(paid > 0.0);
    assert!((paid - (w.pooled_m3() + w.pore_m3() - pore)).abs() < EPS, "the stream's store paid for water and soil");
    books_close(&w, total, residual);
}

/// With the opening shower the stream swells; a swell this large (some 370 times the
/// steady flow) stands the stream over the bank upstream of the lip cell (where the flow
/// speeds over the edge and runs shallower), and the bank is left as the flood leaves it:
/// its soil full, the held film on it. Without the shower the same world's bank stays dry.
#[test]
fn the_opening_showers_flood_leaves_the_banks_it_covered_wet() {
    let mut w = shelf(1000.0, Material::Rock);
    let (total, residual) = (w.view().total_water_m3(), w.view().total_residual());
    poured::pour(&mut w, true, &[]);
    let film = w.config().film_retention_soil_m / V;
    for x in 5..=6 {
        assert!((w.view().pore_at(x, 6, 1) - 1.0).abs() < EPS, "the flooded bank's soil at ({x}, 6, 1)");
        let f = w.view().free_at(x, 7, 1);
        assert!((f - film).abs() < EPS, "the flood's held film on the bank at ({x}, 7, 1): {f}");
        assert!(w.view().free_at(x, 6, 0) > 0.0, "dry course cell ({x}, 6, 0)");
    }
    assert_eq!(w.view().pore_at(10, 6, 1), 0.0, "the bank past the course stays dry");
    books_close(&w, total, residual);

    let mut calm = shelf(1000.0, Material::Rock);
    poured::pour(&mut calm, false, &[]);
    for x in 4..=6 {
        assert_eq!(calm.view().pore_at(x, 6, 1), 0.0, "no shower, no flood over the bank");
        assert_eq!(calm.view().free_at(x, 7, 1), 0.0);
    }
}
