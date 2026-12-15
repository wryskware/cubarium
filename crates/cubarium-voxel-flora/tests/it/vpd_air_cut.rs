//! **VPD-TRANSPIRE, independent tests** (written from the rule, not from the
//! implementation's output).
//!
//! The rule: every plant demand — a stand's, a ground-cover stock's, a vine's root box and a
//! seep vine's wall faces — is its soil-limited demand times
//! `f = floor + (1 − floor) · min(1, D / ref)`, `D = max(0, 1 − RH) · C(T) / C(T_mean)`.
//! The cut is the air's: what a plant reads of the soil (`μ`, a vine's `water`) and its
//! dormancy stay the soil's, so humid air over dry ground is still drought. Water is
//! conserved exactly.
//!
//! Worlds are tiny and hand-built: bedrock at `y = 0`, soil at `y = 1..=2`, a one-voxel rock
//! wall at `x = 6`, `y = 1..=TOP`, 0.25 m voxels, **closed water budget**, no rain. RH is set
//! by adding vapour to the atmosphere store ([`set_rh`]). Except in the ledger test the
//! plant layer is stepped alone, one tick, so the world's `transpiration_out` is exactly the
//! drink, and the drink is read before anything is withdrawn. Every knob a test leans on —
//! `transpiration_vpd_floor`, `transpiration_vpd_ref`, each species' ramp and thirst — is
//! set here, so retuning the defaults changes none of these expectations.

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Materials, World};
use cubarium_voxel_flora::{
    Command, DT, Face, FaceDir, Flora, FloraConfig, Site, Species, VineConfig, VineId, VineSeed,
};

const TOP: u32 = 8;
const WIDTH: u32 = 13;

/// Stand and field depth rate (m/s), or vine volume rate (m³/s per full face): small
/// enough that one tick's drink is a sliver of any root box, so the draw is the demand and
/// never the supply.
const THIRST: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    Stand,
    GroundCover,
    VineRoot,
    VineSeep,
}

const PATHS: [Path; 4] = [
    Path::Stand,
    Path::GroundCover,
    Path::VineRoot,
    Path::VineSeep,
];

// ------------------------------------------------------------------ fixtures

fn pore_for(m: Material, a: f64) -> f64 {
    let mats = Materials::DEFAULT;
    let (wp, fc) = (mats.wilting_point(m), mats.field_capacity(m));
    wp + a * (fc - wp)
}

/// Soil at available water `soil_a` (on soil's own scale), the wall's rock at `wall_a`.
fn world(soil_a: f64, wall_a: f64) -> World {
    let mut cells: BTreeMap<(i64, u32), (Material, f64)> = BTreeMap::new();
    for x in 0..WIDTH as i64 {
        for y in 1..=2 {
            cells.insert((x, y), (Material::Soil, pore_for(Material::Soil, soil_a)));
        }
    }
    for y in 1..=TOP {
        cells.insert((6, y), (Material::Rock, pore_for(Material::Rock, wall_a)));
    }
    let mut w = World::empty(VoxelConfig {
        width: WIDTH,
        height: TOP + 4,
        depth: 1,
        voxel_m: 0.25,
        seed: 7,
        rain_m_per_s: 0.0,
        closed_water_budget: true,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let vol = w.config().voxel_volume();
    for (&(x, y), &(m, pore)) in &cells {
        let want = pore * Materials::DEFAULT.pore_capacity(m) * vol;
        if want > 0.0 {
            let got = w.apply(WorldCommand::AddWater {
                x,
                y,
                z: 0,
                volume_m3: want,
            });
            assert!(
                (got - want).abs() < 1e-15,
                "fixture: the void took {got} of {want}"
            );
        }
        w.apply(WorldCommand::SetMaterial {
            x,
            y,
            z: 0,
            material: m,
        });
    }
    w
}

/// `C(T)/C(T_mean)` for the air now: the deficit's temperature factor.
fn warmth(w: &World) -> f64 {
    let c = &w.config().climate;
    (c.cc_per_c * (w.weather().temperature_c() - c.temperature_c)).exp()
}

/// Add vapour until the air's RH is `target`: RH = (A₀ + a) / (share · (W + a) · warmth)
/// with `W` the world's whole water (atmosphere `A₀` included), solved for `a`. Returns the
/// RH the world then reports.
fn set_rh(w: &mut World, target: f64) -> f64 {
    let a0 = w.atmosphere_m3();
    let k = w.config().climate.capacity_share * warmth(w);
    let total = w.view().stored_m3() + a0;
    let a = (target * k * total - a0) / (1.0 - target * k);
    if a > 0.0 {
        w.apply(WorldCommand::AddAtmosphere { volume_m3: a });
    }
    let rh = w.rh();
    assert!(
        (rh - target).abs() < 1e-9,
        "fixture: RH {rh}, wanted {target}"
    );
    rh
}

/// The air a test names by its deficit `D` (the rule's input, on the mean temperature's
/// scale), whatever temperature the fresh world's weather holds: `RH = 1 − D / warmth`.
#[derive(Clone, Copy, Debug)]
enum Air {
    /// No vapour at all: RH 0, `D = warmth` (within a few per cent of 1, far over any ref
    /// used here).
    Bone,
    /// `D` exactly this.
    Deficit(f64),
    /// RH 1.1, supersaturated: `D = 0`.
    Saturated,
}

fn set_air(w: &mut World, air: Air) {
    let rh = match air {
        Air::Bone => 0.0,
        Air::Deficit(d) => 1.0 - d / warmth(w),
        Air::Saturated => 1.1,
    };
    assert!((0.0..=1.1).contains(&rh), "fixture: {air:?} needs RH {rh}");
    set_rh(w, rh);
}

/// Every knob a test leans on set explicitly. No decomposition, no vine economy or spread.
/// The ground-cover field on. Stands and stocks: ramp wilt 0.2 → full 0.6 on the available-water scale, a 1-voxel
/// radius, 2-deep root box.
fn config(floor: f64, vref: f64, seep: bool) -> FloraConfig {
    let mut c = FloraConfig {
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        transpiration_vpd_floor: floor,
        transpiration_vpd_ref: vref,
        // Ground covers live as per-face stocks (the field), not as stands.
        groundcover_field: true,
        ..FloraConfig::default()
    };
    for s in [Species::Bloomcrown, Species::Springturf] {
        let sc = c.species_mut(s);
        sc.transpiration_m_per_s = THIRST;
        sc.wilt_water = 0.2;
        sc.full_water = 0.6;
        sc.rooting_depth = 2;
        sc.rooting_radius = 1;
        sc.water_depth_min_m = 0.0;
    }
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: THIRST,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        dry_spell_s: 4.0 * DT,
        wet_spell_s: 4.0 * DT,
        leaf_fall_s: 1e9,
        assimilation: 0.0,
        leaf_upkeep: 0.0,
        wood_upkeep: 0.0,
        regrow_rate: 0.0,
        spread_cost: 1e12,
        spread_check_s: DT,
        sister_cost: 1e12,
        spur_reserve_min: 1e12,
        seep_drinker: seep,
        ..VineConfig::default()
    };
    c
}

fn west(y: u32) -> Face {
    Face::new(6, y, 0, FaceDir::NegX)
}

const STAND_X: u32 = 2;
const COVER_X: u32 = 10;

fn west_foot() -> Site {
    Site { x: 5, y: 2, z: 0 }
}

fn seed(flora: &mut Flora, w: &World, x: u32, species: Species) {
    let wood = flora.config().species(species).wood_max;
    assert!(
        flora.apply(
            w,
            Command::Seed {
                x: i64::from(x),
                z: 0,
                species,
                wood
            }
        ),
        "fixture: {species:?} refused at x = {x}"
    );
    // The fixture plants what it names: springturf as a field stock, bloomcrown a stand.
    let site = Site { x, y: 2, z: 0 };
    let in_field = flora
        .view()
        .field
        .cell_at(site)
        .and_then(|c| c.stock(species))
        .is_some();
    let a_stand = flora.view().stand_at(site).is_some();
    assert_eq!(
        (in_field, a_stand),
        (
            species == Species::Springturf,
            species != Species::Springturf
        ),
        "fixture: {species:?} at x = {x} is a field stock {in_field}, a stand {a_stand}"
    );
}

fn vine(flora: &mut Flora, w: &World) -> VineId {
    let id = flora
        .seed_vine(
            w,
            VineSeed {
                root: west_foot(),
                first: west(3),
                reserve: 5.0,
                lineage: None,
            },
        )
        .expect("fixture: vine refused");
    for y in 4..=6 {
        assert!(
            flora.cover_face(w, id, west(y), 1.0),
            "fixture: face {y} refused"
        );
    }
    id
}

/// One path's plant alone, in its own world: soil wet (available water 1) for the root
/// paths; for the seep path the soil is at the wilting point and the wall at field capacity,
/// so every face sends all its demand to the wall (`μ_root = 0`) and the draw is the faces'.
fn arm(path: Path, floor: f64, vref: f64) -> (World, Flora) {
    let (soil_a, wall_a) = if path == Path::VineSeep {
        (0.0, 1.0)
    } else {
        (1.0, 0.0)
    };
    let w = world(soil_a, wall_a);
    let mut flora = Flora::new(config(floor, vref, path == Path::VineSeep));
    match path {
        Path::Stand => seed(&mut flora, &w, STAND_X, Species::Bloomcrown),
        Path::GroundCover => seed(&mut flora, &w, COVER_X, Species::Springturf),
        Path::VineRoot | Path::VineSeep => {
            vine(&mut flora, &w);
        }
    }
    (w, flora)
}

/// One plant step's draw, m³, in `air`: what the world booked as transpired.
fn draw(path: Path, air: Air, floor: f64, vref: f64) -> f64 {
    let (mut w, mut flora) = arm(path, floor, vref);
    set_air(&mut w, air);
    let t0 = w.view().ledger.transpiration_out;
    flora.step(&mut w);
    let d = w.view().ledger.transpiration_out - t0;
    assert!(d > 0.0, "fixture: {path:?} drank nothing in {air:?}");
    d
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs())
}

// ------------------------------------------------------------- 1. every path is cut

/// **The cut reaches every demand path.** Floor 0.2, ref 0.3: in supersaturated air
/// (`D = 0`) each path draws `floor` = 0.2 of its draw in vapour-free air (`D ≈ 1 ≥ ref`,
/// `f = 1`); at `D = 0.15`, half the reference, `f = 0.2 + 0.8 · 0.5 = 0.6`. A path left
/// uncut draws the same in every air.
///
/// Tolerance: the plant layer reads RH and T through the weather view's `f32`s, so
/// `D = 0.15` carries ~1e-6 relative error; saturated air has `D = 0` whatever the rounding.
#[test]
fn every_demand_path_is_cut_by_the_air() {
    let (floor, vref) = (0.2, 0.3);
    for path in PATHS {
        let dry = draw(path, Air::Bone, floor, vref);
        let mid = draw(path, Air::Deficit(0.15), floor, vref);
        let sat = draw(path, Air::Saturated, floor, vref);
        assert!(
            close(sat / dry, 0.2, 1e-9),
            "{path:?}: saturated air drew {} of the dry air's draw, want the floor 0.2",
            sat / dry
        );
        assert!(
            close(mid / dry, 0.6, 1e-5),
            "{path:?}: D = 0.15 drew {} of the dry air's draw, want 0.6",
            mid / dry
        );
    }
}

// ------------------------------------------------- 2. dry air and the rule switched off

/// **Where the air is dry, or the rule is off, the demand is the old one.** Per path, the
/// old demand is the floor-1 arm (`f ≡ 1`). It must equal: `D` 0.5 and 0.31 under floor 0.2
/// / ref 0.3 (both on the plateau); saturated air under floor 1; and saturated air under
/// ref 0 (the knob's "0: always full"). Relative 1e-12: one multiply by a value within an
/// ulp of 1.
#[test]
fn dry_air_and_a_disabled_rule_draw_the_old_demand() {
    for path in PATHS {
        let old = draw(path, Air::Bone, 1.0, 0.3);
        for (label, air, floor, vref) in [
            ("dry air on the plateau", Air::Deficit(0.5), 0.2, 0.3),
            ("dry air just over the ref", Air::Deficit(0.31), 0.2, 0.3),
            ("floor 1, saturated air", Air::Saturated, 1.0, 0.3),
            ("ref 0, saturated air", Air::Saturated, 0.2, 0.0),
        ] {
            let got = draw(path, air, floor, vref);
            assert!(
                close(got, old, 1e-12),
                "{path:?}, {label}: drew {got:e}, old demand {old:e}"
            );
        }
    }
}

// ------------------------------------------------- 3. humid air does not hide drought

/// **Humid air over dry soil is still drought.** In supersaturated air (the air's cut at its
/// floor, 0.05), each plant reads exactly what the soil offers, as it does in dry air:
///
/// - a stand and a ground-cover stock on soil at available water 0.4 read `μ = 0.5`
///   (ramp 0.2 → 0.6), and on soil at 0.1 read `μ = 0` — wilting;
/// - a vine whose root box reads 0.1 (under `dry_water` 0.2) goes dormant once its dry spell
///   has run, while one on wet soil in the same air stays awake;
/// - its `water` (what dormancy reads) is the soil's 0.1, not something inflated by the
///   smaller demand being met.
///
/// A rule that read stress off the cut demand (or its share met) would see less stress in
/// humid air and fail here.
#[test]
fn humid_air_over_dry_soil_still_reads_drought() {
    let (floor, vref) = (0.05, 0.3);
    for (soil_a, want_mu) in [(0.4, 0.5), (0.1, 0.0)] {
        for air in [Air::Bone, Air::Saturated] {
            let mut w = world(soil_a, 0.0);
            set_air(&mut w, air);
            let mut flora = Flora::new(config(floor, vref, false));
            seed(&mut flora, &w, STAND_X, Species::Bloomcrown);
            seed(&mut flora, &w, COVER_X, Species::Springturf);
            flora.step(&mut w);
            let v = flora.view();
            let stand = v
                .stand_at(Site {
                    x: STAND_X,
                    y: 2,
                    z: 0,
                })
                .expect("stand still standing");
            assert!(
                (stand.moisture - want_mu).abs() < 1e-9,
                "stand on soil a = {soil_a}, {air:?}: μ {}, want {want_mu}",
                stand.moisture
            );
            let stock = v
                .field
                .cell_at(Site { x: COVER_X, y: 2, z: 0 })
                .and_then(|c| c.stock(Species::Springturf))
                .unwrap_or_else(|| {
                    panic!("fixture: no ground-cover stock at x = {COVER_X}, soil {soil_a}, {air:?}; cells {:?}", v.field.cells())
                });
            assert!(
                (stock.moisture - want_mu).abs() < 1e-9,
                "ground cover on soil a = {soil_a}, {air:?}: μ {}, want {want_mu}",
                stock.moisture
            );
        }
    }

    for (soil_a, want_dormant) in [(0.1, true), (1.0, false)] {
        let mut w = world(soil_a, 0.0);
        set_air(&mut w, Air::Saturated);
        let mut flora = Flora::new(config(floor, vref, false));
        let id = vine(&mut flora, &w);
        for _ in 0..8 {
            flora.step(&mut w);
        }
        let v = *flora.view().cover.vine(id).expect("vine still standing");
        assert_eq!(
            v.dormant, want_dormant,
            "vine on soil a = {soil_a} in saturated air: dormant {}, water {}",
            v.dormant, v.water
        );
        if soil_a < 0.5 {
            assert!(
                (v.water - soil_a).abs() < 1e-3,
                "vine's water {} in saturated air, the soil offers {soil_a}",
                v.water
            );
        }
    }
}

// ------------------------------------------------------------- 4. the ledger closes

/// **Water is conserved while the air crosses the whole ramp.** A stand, a ground-cover stock
/// and a seep vine (root box and wall faces both drinking) share one closed world, stepped
/// with its own water and weather for 300 ticks; vapour is added at ticks 100 and 200 so RH
/// climbs from dry air through the ramp to saturation. Every tick the world receives exactly
/// what the plants booked; at the end the world's total residual is rounding (1e-10 of its
/// water: a few hundred ticks of f64 sums over a few dozen cells). And the mechanism is
/// live: the saturated third draws well under the dry third (floor 0.05).
#[test]
fn the_closed_ledger_holds_while_humidity_swings() {
    let mut w = world(1.0, 1.0);
    let mut flora = Flora::new(config(0.05, 0.3, true));
    seed(&mut flora, &w, STAND_X, Species::Bloomcrown);
    seed(&mut flora, &w, COVER_X, Species::Springturf);
    let id = vine(&mut flora, &w);
    let total0 = w.view().stored_m3() + w.atmosphere_m3();
    let r0 = w.view().total_residual();
    let mut phase = [0.0f64; 3];
    let (mut rh_lo, mut rh_hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for tick in 0..300 {
        let p = tick / 100;
        if tick == 100 {
            let rh = w.rh();
            set_rh(&mut w, rh.max(0.85));
        } else if tick == 200 {
            let rh = w.rh();
            set_rh(&mut w, rh.max(1.3));
        }
        w.step();
        let rh = f64::from(w.view().weather.rh);
        rh_lo[p] = rh_lo[p].min(rh);
        rh_hi[p] = rh_hi[p].max(rh);
        let (wt, ft) = (
            w.view().ledger.transpiration_out,
            flora.view().ledger.transpired_m3,
        );
        flora.step(&mut w);
        let dw = w.view().ledger.transpiration_out - wt;
        let df = flora.view().ledger.transpired_m3 - ft;
        assert!(
            (dw - df).abs() <= 1e-12 * dw.abs().max(df.abs()) + 1e-300,
            "tick {tick}: the world got {dw:e}, the plants booked {df:e}"
        );
        phase[p] += dw;
    }
    assert!(
        flora.view().cover.vine(id).is_some(),
        "fixture: the vine lived through"
    );
    // The fixture did what it says: dry air, then the ramp, then saturated air.
    assert!(
        rh_hi[0] < 0.7,
        "fixture: the first third's RH reached {}",
        rh_hi[0]
    );
    assert!(
        rh_lo[2] >= 1.0,
        "fixture: the last third's RH fell to {}",
        rh_lo[2]
    );
    assert!(
        phase[2] < 0.25 * phase[0],
        "saturated air drew {:e}, dry air {:e}: the air's cut is not acting",
        phase[2],
        phase[0]
    );
    let drift = w.view().total_residual() - r0;
    assert!(
        drift.abs() <= 1e-10 * total0,
        "the closed cycle drifted {drift:e} of {total0:e} m³"
    );
}

// ------------------------------------------------------ 5. the temperature's direction

/// **Cold air at the same RH dries leaves less** (the warm side is in `vpd_transpire.rs`; a
/// deficit that grew with `|T − T_mean|` would pass that one). Hand-worked under a climate
/// of mean 26 °C and `cc_per_c` 0.07 with floor 0 and ref 0.3, at RH 0.9:
/// `D = 0.1 · e^{0.07 (T − 26)}`, so 26 °C gives `1/3` and 16 °C `0.1 e^{−0.7} / 0.3 =
/// 0.16553`. Cold air can leave the plateau: RH 0.5 at 16 °C is `D = 0.24829`,
/// `f = 0.82764`, though RH 0.5 at the mean is full. Saturated air is the floor at any
/// temperature (no deficit to warm up).
#[test]
fn cold_air_at_the_same_humidity_transpires_less_and_saturated_air_is_the_floor_at_any_temperature()
{
    let mut climate = cubarium_voxel::weather::Climate::default();
    climate.temperature_c = 26.0;
    climate.cc_per_c = 0.07;
    let c = FloraConfig {
        transpiration_vpd_floor: 0.0,
        transpiration_vpd_ref: 0.3,
        ..FloraConfig::default()
    };
    for (rh, t, want) in [
        (0.9, 26.0, 1.0 / 3.0),
        (0.9, 16.0, 0.165_53),
        (0.5, 26.0, 1.0),
        (0.5, 16.0, 0.827_64),
    ] {
        let got = c.transpiration_scale(&climate, rh, t);
        assert!(
            (got - want).abs() < 5e-5,
            "RH {rh} at {t} °C: f {got}, want {want}"
        );
    }
    let floored = FloraConfig {
        transpiration_vpd_floor: 0.1,
        ..c
    };
    for t in [6.0, 26.0, 46.0] {
        let got = floored.transpiration_scale(&climate, 1.0, t);
        assert!(
            (got - 0.1).abs() < 1e-12,
            "saturated air at {t} °C: f {got}, want the floor"
        );
    }
}
