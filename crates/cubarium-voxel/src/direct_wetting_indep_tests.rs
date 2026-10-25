//! **DIRECT-WETTING, independent pass.** Hand-worked fixtures at 0.25 m cells (a cell
//! holds 1/64 m³, a face catches rain on 1/16 m²); every knob the pour reads is set here
//! and every expectation follows from the founding's requirement, not from a run:
//!
//! - the shower falls once on every sky face: soil keeps what lands on it, rock sheds it to
//!   what lies below, and nothing is paid twice (the sky drop is exactly what fell);
//! - a bowl's water wets the soil under its floor before any of it stands: perched soil up
//!   to saturation, draining soil to field capacity with the rest recharging the aquifer;
//! - the stream is paid from its own source: a thin sky (or one at its stream floor) primes
//!   only what it can pay, and an aquifer-fed flood's bank films come out of the aquifer.

use crate::{Command, Config, Material, World, poured};

const V: f64 = 0.25;
const CELL: f64 = V * V * V;
const AREA: f64 = V * V;
/// Sums of a few dozen terms of order 1e-3 m³; f64 rounding is ~1e-18 here.
const EPS: f64 = 1e-12;

fn set(w: &mut World, xs: std::ops::RangeInclusive<i64>, ys: std::ops::RangeInclusive<u32>, zs: &[u32], m: Material) {
    for x in xs {
        for &z in zs {
            for y in ys.clone() {
                w.apply(Command::SetMaterial { x, y, z, material: m });
            }
        }
    }
}

fn books_close(w: &World, total: f64, residual: f64) {
    let v = w.view();
    assert!((v.total_water_m3() - total).abs() < EPS, "water made or lost: {} vs {total}", v.total_water_m3());
    assert!((v.total_residual() - residual).abs() < EPS, "residual {} was {residual}", v.total_residual());
}

/// A closed 12 x 8 x 2 ring, no spring or stream, soil laws set explicitly: pore capacity
/// 0.4, field capacity 0.6, conductivity 4 * 0.4 * 0.25 = 0.4 m/s, so in the shower's 60 s
/// a face's soil passes 1.5 m³, far more than any fixture sends it. Shower depth 0.01 m.
const D: f64 = 0.01;
const P: f64 = 0.4;
const FC: f64 = 0.6;

fn ring_config() -> Config {
    let mut c = Config {
        width: 12,
        height: 8,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        initial_aquifer_head_m: 0.0,
        aquifer_porosity: 0.5,
        rain_m_per_s: D / 60.0,
        evaporation_m_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        soil_layer_first_rows: 1,
        soil_layer_max: 4,
        ..Config::default()
    };
    c.climate.opening_min_s = 60.0;
    c.climate.shower.rate_r0 = 1.0;
    c.materials.soil.pore_capacity = P;
    c.materials.soil.permeability_per_s = 4.0;
    c.materials.soil.field_capacity = FC;
    c.materials.soil.wilting_point = 0.1;
    c
}

#[derive(Clone, Copy)]
enum PitFloor {
    Rock,
    /// Soil (row 2) on rock (row 1): nothing drains out under it.
    PerchedSoil,
    /// Soil rows 1..=2 on the bedrock foundation: it drains to the aquifer.
    DrainingSoil,
}

/// A **plateau with a perched pit and a low trench**, both z, no roof (all 24 columns see
/// the sky, so the shower drops 24 d A in all): rows 1..=3 rock and row 4 `plateau_top`
/// everywhere, except
/// - the **pit** at x = 4..=6, cut to row 2 (water cells rows 3..=4); `floor` sets row 2
///   (and row 1 for draining soil, which then rests on the bedrock foundation);
/// - the **trench** at x = 9..=10, cut to row 1 (rows 2..=4 open), floored with soil on the
///   foundation that drains. It is the world's low point, so the pit spills into it at row
///   5 and is perched; the trench's soil (1.5 m³ a face in the minute) takes anything.
///
/// Every drop of the shower can be kept (by soil) or stood (in the pit), so the sky pays
/// exactly 24 d A whatever the split between pit and trench.
fn plateau_pit(plateau_top: Material, floor: PitFloor) -> World {
    let mut w = World::empty(ring_config());
    let both = [0u32, 1];
    set(&mut w, 0..=11, 1..=3, &both, Material::Rock);
    set(&mut w, 0..=11, 4..=4, &both, plateau_top);
    set(&mut w, 4..=6, 3..=4, &both, Material::Air);
    match floor {
        PitFloor::Rock => {}
        PitFloor::PerchedSoil => set(&mut w, 4..=6, 2..=2, &both, Material::Soil),
        PitFloor::DrainingSoil => set(&mut w, 4..=6, 1..=2, &both, Material::Soil),
    }
    set(&mut w, 9..=10, 2..=4, &both, Material::Air);
    set(&mut w, 9..=10, 1..=1, &both, Material::Soil);
    w
}

const PLATEAU: [i64; 7] = [0, 1, 2, 3, 7, 8, 11];

fn pit_free_m3(w: &World) -> f64 {
    let mut s = 0.0;
    for x in 4..=6 {
        for z in 0..2 {
            for y in 3..=7 {
                s += w.view().free_at(x, y, z) * CELL;
            }
        }
    }
    s
}

fn pit_pore_m3(w: &World, rows: std::ops::RangeInclusive<u32>) -> f64 {
    let mut s = 0.0;
    for x in 4..=6 {
        for z in 0..2 {
            for y in rows.clone() {
                s += w.view().pore_at(x, y, z) * P * CELL;
            }
        }
    }
    s
}

/// Rain on soil beside a perched bowl is kept by that soil where it lands (it has room for
/// 10x more), so none reaches the bowl, which stands with only its own floor's rain (6 d A).
/// The sky pays once for what fell, 24 d A: neither more (a catchment counted again) nor
/// less (rain dropped).
#[test]
fn rain_kept_by_soil_beside_a_bowl_is_paid_once_and_the_bowl_gets_its_own() {
    let mut w = plateau_pit(Material::Soil, PitFloor::Rock);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    poured::pour(&mut w, true, &[]);
    for x in PLATEAU {
        for z in 0..2 {
            let f = w.view().pore_at(x, 4, z);
            assert!((f - D * AREA / (P * CELL)).abs() < EPS, "plateau soil ({x}, 4, {z}) keeps its own rain: {f}");
        }
    }
    let pit = pit_free_m3(&w);
    assert!((pit - 6.0 * D * AREA).abs() < EPS, "the pit should hold its floor's rain, {} m³; it holds {pit}", 6.0 * D * AREA);
    let paid = sky - w.atmosphere_m3();
    assert!((paid - 24.0 * D * AREA).abs() < EPS, "the sky paid {paid} m³ for a shower of {}", 24.0 * D * AREA);
    books_close(&w, total, residual);
}

/// The same plateau in bare rock keeps nothing: its rain runs off into the pit and the
/// trench (rock's edges at x = 3 and x = 7 drop into the pit), so the pit stands with more
/// than its own floor's rain, and the sky still pays exactly the 24 d A that fell (the
/// trench's soil takes the rest).
#[test]
fn rain_shed_by_rock_runs_into_the_perched_bowl_below_its_edge() {
    let mut w = plateau_pit(Material::Rock, PitFloor::Rock);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    poured::pour(&mut w, true, &[]);
    let pit = pit_free_m3(&w);
    let paid = sky - w.atmosphere_m3();
    assert!(
        pit > 6.0 * D * AREA + EPS && (paid - 24.0 * D * AREA).abs() < EPS,
        "rock's run-off should reach the pit and the shower be paid in full: pit {pit} m³ (own floor {}), paid {paid} of {}",
        6.0 * D * AREA,
        24.0 * D * AREA
    );
    books_close(&w, total, residual);
}

/// A perched bowl floored with soil on rock, under the sky: its rain (6 d A) is far less
/// than its soil's room (6 * 0.4 / 64 m³), so all of it goes into the soil, none stands.
#[test]
fn a_sky_fed_bowl_on_perched_soil_soaks_its_rain_before_any_stands() {
    let mut w = plateau_pit(Material::Soil, PitFloor::PerchedSoil);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    poured::pour(&mut w, true, &[]);
    assert_eq!(pit_free_m3(&w), 0.0, "water stands on perched soil that is not full");
    let kept = pit_pore_m3(&w, 2..=2);
    assert!((kept - 6.0 * D * AREA).abs() < EPS, "the perched floor keeps the pit's rain: {kept}");
    assert!((sky - w.atmosphere_m3() - 24.0 * D * AREA).abs() < EPS);
    books_close(&w, total, residual);
}

/// A perched bowl floored with soil that drains to the foundation: the soil passes 1.5 m³ a
/// face in the shower's minute, so none of the d A each face gets can stand; the soil keeps
/// it within field capacity (d A = 6.25e-4 m³ < 0.6 * 0.4 / 64 = 3.75e-3 m³ a face) and
/// anything past that would be the aquifer's.
#[test]
fn a_sky_fed_bowl_on_draining_soil_soaks_its_rain_up_to_field_capacity_and_stands_none() {
    let mut w = plateau_pit(Material::Soil, PitFloor::DrainingSoil);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    let aquifer = w.aquifer_m3;
    poured::pour(&mut w, true, &[]);
    let standing = pit_free_m3(&w);
    let kept = pit_pore_m3(&w, 1..=2);
    let recharged = w.aquifer_m3 - aquifer;
    for x in 4..=6 {
        for z in 0..2 {
            for y in 1..=2 {
                let f = w.view().pore_at(x, y, z);
                assert!(f <= FC + EPS, "draining soil ({x}, {y}, {z}) past field capacity: {f}");
            }
        }
    }
    assert!(
        standing.abs() < EPS && (kept + recharged - 6.0 * D * AREA).abs() < EPS,
        "the draining floor should take the pit's rain: standing {standing} m³, in its soil {kept}, recharged {recharged}"
    );
    assert!((sky - w.atmosphere_m3() - 24.0 * D * AREA).abs() < EPS);
    books_close(&w, total, residual);
}

/// A shelf 16 wide (rock to row 5, top face row 5 at x = 4..=11) with a spring on its top
/// at x = 6, z = 0; at z = 1 a bank one row higher, soil perched on rock. No rain: the
/// shower only swells the stream. Film and pipe laws are set explicitly.
fn shelf(c: Config) -> World {
    let mut w = World::empty(c);
    set(&mut w, 0..=15, 1..=1, &[0, 1], Material::Rock);
    set(&mut w, 4..=11, 2..=5, &[0, 1], Material::Rock);
    set(&mut w, 4..=11, 6..=6, &[1], Material::Soil);
    w.set_spring_cell(Some((6, 6, 0)));
    w
}

fn shelf_config() -> Config {
    let mut c = Config {
        width: 16,
        height: 12,
        depth: 2,
        voxel_m: V,
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_from_aquifer: false,
        reentry_m3_per_s: 0.001,
        reentry_floor_head_m: 0.0,
        film_retention_rock_m: 0.001,
        film_retention_soil_m: 0.004,
        film_hold_m: 0.0001,
        ..Config::default()
    };
    c.climate.opening_min_s = 60.0;
    c.climate.stream_floor_rh = 0.0;
    c.climate.storm_stream_gain = 0.0;
    c.climate.shower.rate_r0 = 1.0;
    c.climate.downpour.rate_r0 = 2.0;
    c.climate.swell_rise_s = 45.0;
    c.climate.dry_season = false;
    c.core.enabled = false;
    c.pipes.enabled = true;
    c
}

/// A sky-fed stream with a sky of 1e-7 m³ (less than one course cell's 1 mm film, 6e-5
/// m³) primes no more than that and leaves the sky empty, not negative; a sky held at its
/// stream floor primes nothing at all.
#[test]
fn a_thin_sky_primes_the_stream_only_with_what_it_holds() {
    let mut c = shelf_config();
    c.initial_atmosphere_m3 = 1e-7;
    let mut w = shelf(c);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    poured::pour(&mut w, false, &[]);
    let left = w.atmosphere_m3();
    assert!(left >= -EPS, "the stream drew the sky negative: {left}");
    let paid = sky - left;
    assert!(left.abs() < EPS, "the course wants far more than the sky holds; it should take all of it, left {left}");
    let placed = w.pooled_m3() + w.pore_m3();
    assert!((placed - paid).abs() < EPS, "placed {placed} m³ for {paid} paid");
    books_close(&w, total, residual);

    let mut c = shelf_config();
    c.climate.stream_floor_rh = 1.0;
    c.initial_atmosphere_m3 = 1e-7;
    c.initial_aquifer_head_m = 0.25; // water in the world that the sky's floor scales with
    let mut w = shelf(c);
    assert!(w.atmosphere_m3() <= w.stream_floor_m3(), "fixture: the sky is at or under its stream floor");
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    poured::pour(&mut w, false, &[]);
    assert_eq!(w.atmosphere_m3(), sky, "a sky at its stream floor paid the stream");
    assert_eq!(w.pooled_m3(), 0.0, "water on the course with nothing paid for it");
    books_close(&w, total, residual);
}

/// An **aquifer-fed** stream swollen by the shower (gain 1000) floods its bank: the bank's
/// soil fills and keeps the held film, and every m³ of course, film and soil water comes
/// out of the aquifer; the sky (no rain) is untouched.
#[test]
fn an_aquifer_fed_flood_pays_its_banks_from_the_aquifer() {
    let mut c = shelf_config();
    c.reentry_from_aquifer = true;
    c.initial_aquifer_head_m = 0.25;
    c.climate.storm_stream_gain = 1000.0;
    let mut w = shelf(c);
    let (total, residual, sky) = (w.view().total_water_m3(), w.view().total_residual(), w.atmosphere_m3());
    let (aquifer, pooled, pore) = (w.aquifer_m3, w.pooled_m3(), w.pore_m3());
    poured::pour(&mut w, true, &[]);
    assert_eq!(w.tick(), 0);
    assert!(w.view().free_at(6, 6, 0) > 0.0, "the spring's cell is dry");
    let flooded: Vec<i64> = (4..=11).filter(|&x| w.view().free_at(x, 7, 1) > 0.0).collect();
    assert!(!flooded.is_empty(), "the swollen stream flooded no bank");
    for &x in &flooded {
        assert!((w.view().pore_at(x, 6, 1) - 1.0).abs() < EPS, "flooded bank soil ({x}, 6, 1) not full");
    }
    assert_eq!(w.atmosphere_m3(), sky, "no rain: the sky pays nothing");
    let drawn = aquifer - w.aquifer_m3;
    let placed = (w.pooled_m3() - pooled) + (w.pore_m3() - pore);
    assert!(drawn > 0.0);
    assert!((drawn - placed).abs() < EPS, "aquifer paid {drawn} m³ for {placed} placed");
    books_close(&w, total, residual);
}
