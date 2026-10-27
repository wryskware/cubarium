//! **GLOWCAP-3's three mechanisms**, each against its own off value: the sun's cap loss
//! scaled by the ground's dryness (`sun_cap_wet_shelter`), caps flushing only on damp ground
//! (`cap_flush_dry` / `cap_flush_wet`), and the mycelium's room growing with the food in its
//! box (`wood_max_per_substrate` / `wood_max_ceiling`). The shipped mycelium takes no sun
//! (`sun_mycelium_loss_per_s` 0).
//!
//! Hand-built like `glowcap_sun_tests`: a soil slab at field capacity open to the sky, every
//! glowcap rate that would move its stocks zero unless a test turns it on. Expectations come
//! from the fixture's own knobs and the moisture and exposure the layer reports.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const FUNGUS: Species = Species::Glowcap;

fn site() -> Site {
    Site { x: 2, y: 2, z: 0 }
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 5, height: 8, depth: 1, voxel_m: 1.0, seed: 41, ..VoxelConfig::default() });
    let water = w.config().materials.field_capacity(Material::Soil)
        * w.config().materials.pore_capacity(Material::Soil)
        * w.config().voxel_volume();
    for x in 0..5 {
        for y in 1..=2 {
            w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: water });
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// The glowcap holds still: no upkeep, no reserve, no growth, no shedding, no rot. Its
/// moisture is `available / full_water`, so `full_water` sets `μ` below 1.
fn config(full_water: f64) -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(1.0);
    c.decomposition = 0.0;
    c.wood_decomposition = 0.0;
    c.carrion_decomposition = 0.0;
    c.upkeep_q10 = 1.0;
    c.initial_mineral = 1.0;
    c.step_every = 1;
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.propagule_rate = 0.0;
        s.seed_attrition_per_s = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    let s = c.species_mut(FUNGUS);
    s.substrate_budgeted = true;
    s.substrate_required = true;
    s.rooting_radius = 0;
    s.rooting_depth = 1;
    s.wood_max = 1.0;
    s.alpha = 0.5;
    s.reserve_cap = 0.0;
    s.maintenance = 0.0;
    s.alive_min = 0.3;
    s.foliage_rate = 0.0;
    s.wood_rate = 0.0;
    s.senescence = 0.0;
    s.dark_uptake_per_s = 0.0;
    s.substrate_uptake_per_s = 10.0;
    s.substrate_yield = 0.5;
    s.energy_density = 2.0;
    s.defence_per_bite = 0.0;
    s.establish_substrate_min = 0.1;
    s.establish_water_min = 0.0;
    s.establish_saturated_max = 1.0;
    s.wilt_water = 0.0;
    s.full_water = full_water;
    s.sun_shade_max = 0.0;
    s.sun_cap_loss_per_s = 0.02;
    s.cap_flush_wet = 0.0;
    s.wood_max_per_substrate = 0.0;
    c.litter_energy_cap = c.glowcap.energy_density;
    c
}

/// A founder at `wood` with `litter` organic on its face.
fn seed(c: FloraConfig, w: &World, wood: f64, litter: f64) -> Flora {
    let mut f = Flora::new(c);
    assert!(f.apply(w, Command::SeedOnFace { site: site(), species: FUNGUS, wood }));
    let s = f.config.glowcap.clone();
    if litter > 0.0 {
        assert!(f.deposit(
            site(),
            Deposit { kind: DepositKind::Litter, organic: litter, mineral: s.n_tissue * litter, energy: s.energy_density * litter }
        ));
    }
    f
}

fn stand(f: &Flora) -> Stand {
    *f.view().fungus_at(site()).expect("the stand")
}

fn closes(f: &Flora) {
    let v = f.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!((held - expected).abs() < 1e-10 * held.abs().max(1.0), "{what}: held {held}, expected {expected}");
    }
}

#[test]
fn the_shipped_sun_spares_the_mycelium_and_dries_caps_by_the_grounds_dryness() {
    let shipped = SpeciesConfig::glowcap();
    assert_eq!(shipped.sun_mycelium_loss_per_s, 0.0, "the mycelium takes no harm from light");
    // Two moistures under the same open sun, then the shelter off: the cap loss is the
    // exposure's times `1 − shelter · μ`, and the mycelium never moves.
    let mut lost = Vec::new();
    for (full_water, shelter) in [(1.0, 1.0), (4.0, 1.0), (4.0, 0.0)] {
        let mut w = world();
        let mut c = config(full_water);
        c.glowcap.sun_mycelium_loss_per_s = shipped.sun_mycelium_loss_per_s;
        c.glowcap.sun_cap_wet_shelter = shelter;
        let mut f = seed(c, &w, 1.0, 0.0);
        let before = stand(&f);
        assert!(before.foliage > 0.0, "fixture: caps");
        f.step(&mut w);
        closes(&f);
        let after = stand(&f);
        let (mu, e, d) = (after.moisture, after.light, w.life_daylight());
        assert!(e > 0.0 && d > 0.0, "fixture: open sun by day");
        assert!(mu > 0.0, "fixture: damp ground");
        let share = (0.02 * e.min(1.0) * d * (1.0 - shelter * mu.clamp(0.0, 1.0)) * DT).min(1.0);
        assert!((after.foliage - before.foliage * (1.0 - share)).abs() < 1e-12, "μ {mu}: caps {} want {}", after.foliage, before.foliage * (1.0 - share));
        assert_eq!(after.wood, before.wood, "the sun took mycelium");
        lost.push((mu, before.foliage - after.foliage));
    }
    assert!(lost[0].0 > lost[1].0, "fixture: the second face is drier ({lost:?})");
    assert!(lost[0].1 < lost[1].1 && lost[1].1 < lost[2].1, "wet caps keep, dry ones go, shelter off loses most: {lost:?}");
}

#[test]
fn caps_flush_only_on_damp_ground_and_the_off_value_flushes_everywhere() {
    // Night-free cap growth from income: the gate scales it, or (off) leaves it alone.
    let grown = |full_water: f64, dry: f64, wet: f64| {
        let mut w = world();
        let mut c = config(full_water);
        c.glowcap.sun_cap_loss_per_s = 0.0;
        c.glowcap.foliage_rate = 0.001;
        c.glowcap.cap_flush_dry = dry;
        c.glowcap.cap_flush_wet = wet;
        let mut f = seed(c, &w, 1.0, 1.0);
        // Room for the caps to grow into: a larger capacity than the founder was given.
        f.config.glowcap.alpha = 2.0;
        let before = stand(&f).foliage;
        f.step(&mut w);
        closes(&f);
        (stand(&f).moisture, stand(&f).foliage - before)
    };
    let (mu, off) = grown(4.0, 0.0, 0.0);
    assert!(off > 0.0 && mu > 0.0 && mu < 1.0, "fixture: caps grow at μ {mu}");
    let (_, below) = grown(4.0, mu + 0.01, mu + 0.2);
    assert_eq!(below, 0.0, "no flush at or below cap_flush_dry");
    let (_, above) = grown(4.0, 0.0, mu * 0.5);
    assert!((above - off).abs() < 1e-12, "full flush from cap_flush_wet");
    let (_, half) = grown(4.0, 0.0, 2.0 * mu);
    assert!((half - 0.5 * off).abs() < 1e-9 * off, "halfway up the ramp, half the flush: {half} vs {off}");
}

#[test]
fn the_mycelium_grows_into_the_food_in_its_box_up_to_the_ceiling() {
    let grown = |k: f64, ceiling: f64, litter: f64| {
        let mut w = world();
        let mut c = config(1.0);
        c.glowcap.sun_cap_loss_per_s = 0.0;
        c.glowcap.wood_max = 0.5;
        c.glowcap.alive_min = 0.1;
        c.glowcap.wood_rate = 0.05;
        c.glowcap.wood_max_per_substrate = k;
        c.glowcap.wood_max_ceiling = ceiling;
        let mut f = seed(c, &w, 0.5, litter);
        for _ in 0..200 {
            f.step(&mut w);
        }
        closes(&f);
        stand(&f).wood
    };
    assert_eq!(grown(0.0, 0.0, 2.0), 0.5, "off: wood_max holds");
    let big = grown(0.2, 10.0, 2.0);
    assert!(big > 0.5, "a pile grows the mycelium past wood_max: {big}");
    assert!(big <= 0.5 + 0.2 * 2.0 + 1e-12, "never past wood_max + k · S of the starting pile: {big}");
    assert!(grown(0.2, 0.6, 2.0) <= 0.6 + 1e-12, "the ceiling binds");
    assert!(grown(0.2, 10.0, 0.2) < big, "a thinner pile, a smaller mycelium");
}
