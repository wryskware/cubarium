//! VPD-TRANSPIRE (Wrysk 2026-10-20): plant transpiration falls as the air saturates.
//!
//! Every demand — a stand's, a vine's — is its soil-limited demand times
//! `f(D) = floor + (1 − floor) · min(1, D / ref)`, with `D = max(0, 1 − RH) · C(T)/C(T_mean)`
//! ([`FloraConfig::transpiration_scale`]). The cut is the air's: income, wilting and
//! dormancy read the soil, so humid air over wet soil is no drought. The expectations below
//! come from that law worked by hand, with `ref` and `floor` set explicitly in each test.
//!
//! The worlds are closed-budget strips the tests never `World::step`: the air's RH is set
//! with `AddAtmosphere` and moves only by what the plants breathe out.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command, Face, FaceDir, Flora, FloraConfig, Site, Species, VineConfig, VineSeed};

const REF: f64 = 0.3;
const FLOOR: f64 = 0.05;

fn config() -> FloraConfig {
    FloraConfig {
        transpiration_vpd_ref: REF,
        transpiration_vpd_floor: FLOOR,
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        ..FloraConfig::default()
    }
}

/// A closed-budget strip: bedrock floor, soil at `y = 1..=2` holding available water
/// `avail` (0 at the wilting point, 1 at field capacity), air above; with a rock wall at
/// `x = 6` up to `y = wall_top` when that is above zero.
fn strip(width: u32, avail: f64, wall_top: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 0.25,
        seed: 3,
        closed_water_budget: true,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let (wp, fc) = (m.wilting_point(Material::Soil), m.field_capacity(Material::Soil));
    let pore = wp + avail * (fc - wp);
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for x in 0..width as i64 {
        for y in 1..=2u32 {
            let got = w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: pore * cap });
            assert!((got - pore * cap).abs() < 1e-15, "fixture: the void took {got}");
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    for y in 1..=wall_top {
        w.apply(WorldCommand::SetMaterial { x: 6, y, z: 0, material: Material::Rock });
    }
    w
}

/// Fill the air to relative humidity `rh` (from empty) and return the world's RH after.
fn humidify(w: &mut World, rh: f64) -> f64 {
    assert_eq!(w.rh(), 0.0, "fixture: the air starts empty");
    if rh > 0.0 {
        let c = &w.config().climate;
        let total = w.view().ledger.expected_total();
        // `C = share · total · e^{cc (T − T_mean)}`; adding `v` raises the total too.
        let k = c.capacity_share * (c.cc_per_c * (w.weather().temperature_c() - c.temperature_c)).exp();
        let v = rh * k * total / (1.0 - rh * k);
        w.apply(WorldCommand::AddAtmosphere { volume_m3: v });
    }
    w.rh()
}

/// The fixture's air is warm enough that dry air is past the reference deficit (`f = 1`).
fn assert_warm(w: &World) {
    let c = &w.config().climate;
    let t = w.weather().temperature_c();
    assert!(
        (c.cc_per_c * (t - c.temperature_c)).exp() >= REF * 1.5,
        "fixture: the air at {t} C holds too little for dry air to read the reference deficit"
    );
}

// ------------------------------------------------------------------ 1. the law

#[test]
fn transpiration_falls_monotonically_as_rh_rises_and_sits_at_the_floor_from_saturation() {
    let flora = config();
    let c = cubarium_voxel::Config::default().climate;
    let t = c.temperature_c;
    let f = |rh: f64| flora.transpiration_scale(&c, rh, t);
    let mut last = f64::INFINITY;
    for k in 0..=150 {
        let rh = k as f64 / 100.0;
        let v = f(rh);
        assert!(v <= last, "f rose from {last} to {v} at RH {rh}");
        assert!((FLOOR..=1.0).contains(&v), "f {v} at RH {rh} outside floor..=1");
        last = v;
    }
    // Hand-worked points at the mean temperature (C(T)/C(T_mean) = 1): full at and past
    // the reference deficit, the floor at and above saturation, linear between.
    assert_eq!(f(0.0), 1.0);
    assert_eq!(f(1.0 - REF), 1.0);
    assert!((f(1.0 - REF / 2.0) - (FLOOR + (1.0 - FLOOR) / 2.0)).abs() < 1e-12);
    assert!((f(1.0 - REF / 4.0) - (FLOOR + (1.0 - FLOOR) / 4.0)).abs() < 1e-12);
    assert_eq!(f(1.0), FLOOR);
    assert_eq!(f(1.3), FLOOR, "supersaturated air is saturated air");
    // The deficit is a vapour-pressure one: at the same RH, warmer air dries leaves more.
    let rh = 1.0 - REF / 2.0;
    let warm = flora.transpiration_scale(&c, rh, t + 4.0);
    assert!(warm > f(rh), "4 C warmer air at RH {rh}: {warm} against {}", f(rh));
    let want = FLOOR + (1.0 - FLOOR) * ((REF / 2.0) * (c.cc_per_c * 4.0).exp() / REF).min(1.0);
    assert!((warm - want).abs() < 1e-12, "warm f {warm}, by hand {want}");
}

#[test]
fn the_open_budget_has_no_air_and_keeps_full_transpiration() {
    let flora = config();
    let mut w = World::empty(VoxelConfig { width: 4, height: 6, depth: 1, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    assert!(!w.config().closed_water_budget, "fixture: the default world is open");
    assert_eq!(flora.transpiration_scale_of(&w.view()), 1.0);
    w.apply(WorldCommand::AddWater { x: 0, y: 3, z: 0, volume_m3: 0.01 });
    assert_eq!(flora.transpiration_scale_of(&w.view()), 1.0);
}

// ------------------------------------------------------------------ 2. a stand

/// One adult stand on wet soil in dry air and in saturated air, stepped alike.
fn stand_arm(rh: f64, steps: usize) -> (World, Flora, f64) {
    let mut w = strip(5, 1.0, 0);
    assert_warm(&w);
    let got = humidify(&mut w, rh);
    let mut flora = Flora::new(config());
    let species = Species::Bloomcrown;
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(&mut w, Command::Seed { x: 2, z: 0, species, wood }), "fixture: seed refused");
    let mut water = 0.0;
    for _ in 0..steps {
        flora.step(&mut w);
        water += flora.view().stand_at(Site { x: 2, y: 2, z: 0 }).expect("standing").water_m3;
    }
    let _ = got;
    (w, flora, water)
}

#[test]
fn a_stand_in_saturated_air_over_wet_soil_draws_the_floor_and_is_not_water_stressed() {
    let steps = 5;
    let (dry_w, dry, dry_water) = stand_arm(0.0, steps);
    let (wet_w, wet, wet_water) = stand_arm(1.2, steps);
    assert!(dry_w.rh() < 1.0 - REF, "fixture: the dry arm's air stays past the reference deficit ({})", dry_w.rh());
    assert!(wet_w.rh() >= 1.0, "fixture: the humid arm's air stays saturated ({})", wet_w.rh());
    assert!(dry_water > 0.0, "the dry arm drank");
    // The soil is not limiting, so what each arm drank is its air's share of one demand.
    let ratio = wet_water / dry_water;
    assert!((ratio - FLOOR).abs() < 1e-9, "saturated air drew {ratio} of dry air's water, want the floor {FLOOR}");
    // Everything else about the stand is the dry arm's: the same μ, income, growth and
    // stress. Only the inspection field `water_m3` differs.
    let at = Site { x: 2, y: 2, z: 0 };
    let mut a = *dry.view().stand_at(at).expect("dry arm standing");
    let b = *wet.view().stand_at(at).expect("humid arm standing");
    assert!(a.moisture > 0.99, "fixture: wet soil reads full moisture ({})", a.moisture);
    assert_eq!(a.moisture, b.moisture, "humid air read as drier soil");
    a.water_m3 = b.water_m3;
    assert_eq!(a, b, "the humid arm's stand differs beyond the water it drew");
}

#[test]
fn the_ledgers_stay_exact_under_the_cut() {
    let (w, flora, _) = stand_arm(1.2, 5);
    let v = w.view();
    assert!(v.total_residual().abs() < 1e-12, "world residual {}", v.total_residual());
    assert!(v.ledger.transpiration_out > 0.0, "the stand transpired");
    assert_eq!(
        flora.view().ledger.transpired_m3,
        v.ledger.transpiration_out,
        "the plant ledger and the world's disagree"
    );
}

// ------------------------------------------------------------------ 3. a vine

/// A vine rooted at the wall's foot covering its west face at `y = 3..=6`, its economy
/// running, spread and sisters unaffordable; dry air or saturated air.
fn vine_arm(rh: f64, steps: usize) -> (World, Flora, f64) {
    let mut w = strip(10, 1.0, 7);
    assert_warm(&w);
    humidify(&mut w, rh);
    let mut c = config();
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: 1e-9,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        assimilation: 20.0,
        spread_cost: 1e12,
        sister_cost: 1e12,
        spur_reserve_min: 1e12,
        ..VineConfig::default()
    };
    let mut flora = Flora::new(c);
    let root = Site { x: 5, y: 2, z: 0 };
    let id = flora
        .seed_vine(&w, VineSeed { root, first: Face::new(6, 3, 0, FaceDir::NegX), reserve: 1.0, lineage: None })
        .expect("fixture: vine refused");
    for y in 4..=6 {
        assert!(flora.cover_face(&w, id, Face::new(6, y, 0, FaceDir::NegX), 1.0), "fixture: face {y}");
    }
    let mut drank = 0.0;
    for _ in 0..steps {
        flora.step(&mut w);
        drank += flora.view().cover.vine(id).expect("vine").drank_m3;
    }
    (w, flora, drank)
}

#[test]
fn a_vine_in_saturated_air_draws_the_floor_and_earns_as_in_dry_air() {
    let steps = 5;
    let (dry_w, dry, dry_drank) = vine_arm(0.0, steps);
    let (wet_w, wet, wet_drank) = vine_arm(1.2, steps);
    assert!(dry_w.rh() < 1.0 - REF && wet_w.rh() >= 1.0, "fixture: RH {} and {}", dry_w.rh(), wet_w.rh());
    assert!(dry_drank > 0.0, "the dry arm drank");
    let ratio = wet_drank / dry_drank;
    assert!((ratio - FLOOR).abs() < 1e-9, "saturated air drew {ratio} of dry air's water, want the floor {FLOOR}");
    // Income reads the share of the (cut) demand met, so the reserve and every other
    // number of the vine match; only `drank_m3` differs, and the root box's `water`,
    // which the humid arm left wetter (both well above the wet threshold: no dormancy).
    let mut a = dry.view().cover.vines()[0];
    let b = wet.view().cover.vines()[0];
    assert!(a.reserve != 1.0, "fixture: the economy ran");
    assert!(b.water >= a.water && a.water > 0.5, "root water: dry arm {}, humid arm {}", a.water, b.water);
    a.drank_m3 = b.drank_m3;
    a.water = b.water;
    assert_eq!(a, b, "the humid arm's vine differs beyond the water it drew");
    assert_eq!(
        wet.view().ledger.transpired_m3,
        wet_w.view().ledger.transpiration_out,
        "the plant ledger and the world's disagree"
    );
}
