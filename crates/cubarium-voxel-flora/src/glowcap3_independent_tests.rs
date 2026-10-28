//! Independent expectations from Wrysk's 2026-10-26/27 direction and small budgets.
//! All moving rates are explicit; no assertion depends on a shipped preset.

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-10,
        "got {actual}, expected {expected}"
    );
}

fn at(x: u32) -> Site {
    Site { x, y: 1, z: 0 }
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 5,
        height: 5,
        depth: 1,
        voxel_m: 1.0,
        seed: 73,
        ..VoxelConfig::default()
    });
    let water = w.config().materials.field_capacity(Material::Soil)
        * w.config().materials.pore_capacity(Material::Soil)
        * w.config().voxel_volume();
    for x in 0..5 {
        w.apply(WorldCommand::AddWater {
            x,
            y: 1,
            z: 0,
            volume_m3: water,
        });
        w.apply(WorldCommand::SetMaterial {
            x,
            y: 1,
            z: 0,
            material: Material::Soil,
        });
    }
    w
}

fn config() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(1.0);
    c.step_every = 1;
    c.upkeep_q10 = 1.0;
    c.decomposition = 0.0;
    c.wood_decomposition = 0.0;
    c.carrion_decomposition = 0.0;
    c.initial_mineral = 10.0;
    c.litter_energy_cap = 4.0;
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.propagule_rate = 0.0;
        s.seed_attrition_per_s = 0.0;
        s.burr_pickup = 0.0;
        s.cure_after_s = 0.0;
    }
    let s = &mut c.glowcap;
    s.trophic = Trophic::Saprotroph;
    s.substrate_required = true;
    s.substrate_budgeted = true;
    s.substrate_uptake_per_s = 10.0 / DT;
    s.substrate_yield = 0.5;
    s.dark_uptake_per_s = 0.0;
    s.dark_damp = 0.0;
    s.rooting_radius = 0;
    s.rooting_depth = 1;
    s.wood_max = 1.0;
    s.wood_max_per_substrate = 0.5;
    s.wood_max_ceiling = 3.0;
    s.alpha = 0.2;
    s.reserve_cap = 1.0;
    s.reserve_share = 0.0;
    s.maintenance = 0.0;
    s.build = 0.25;
    s.dieback = 1.0;
    s.alive_min = 0.01;
    s.seedling_below = 1.0;
    s.foliage_rate = 0.0;
    s.wood_rate = 0.0;
    s.senescence = 0.0;
    s.reflush_below = 1.0;
    s.cap_flush_dry = 0.25;
    s.cap_flush_wet = 0.75;
    s.sun_shade_max = 0.2;
    s.sun_cap_loss_per_s = 0.0;
    s.sun_mycelium_loss_per_s = 0.0;
    s.sun_cap_wet_shelter = 1.0;
    s.sun_dark_shelter = 0.5;
    s.energy_density = 4.0;
    s.n_tissue = 0.1;
    s.wilt_water = 0.0;
    s.full_water = 1.0;
    s.graze_refuge = 0.0;
    s.defence_per_bite = 0.0;
    s.nectar_per_s = 0.0;
    s.fruit_per_s = 0.0;
    c
}

fn seed(c: FloraConfig, w: &World, xs: &[u32], wood: f64) -> Flora {
    let mut f = Flora::new(c);
    for &x in xs {
        assert!(f.apply(
            w,
            Command::SeedOnFace {
                site: at(x),
                species: Species::Glowcap,
                wood
            }
        ));
    }
    f
}

fn food(f: &mut Flora, x: u32, kind: DepositKind, organic: f64) {
    assert!(f.deposit(
        at(x),
        Deposit {
            kind,
            organic,
            mineral: 0.1 * organic,
            energy: 4.0 * organic
        }
    ));
}

fn closes(f: &Flora) {
    let v = f.view();
    for (held, expected) in [
        (v.organic(), v.ledger.expected_organic()),
        (v.mineral(), v.ledger.expected_mineral()),
        (v.energy(), v.ledger.expected_energy()),
    ] {
        near(held, expected);
    }
}

// A one-second budget with the sky and moisture supplied independently. The world
// fixture is only needed to create the stand; it is never stepped by this helper.
fn tick(
    c: &FloraConfig,
    s: &mut Stand,
    g: &mut Ground,
    light: f64,
    day: f64,
    mu: f64,
    dark: f64,
    substrate: step::Substrate,
) {
    let cause = step::grow_stand_cause(
        c,
        s,
        g,
        light,
        step::Climate {
            daylight: day,
            upkeep: 1.0,
            night: 0.25,
            to_dawn_s: (day == 0.0).then_some(4.0),
            draw_key: 17,
            dt: 1.0,
        },
        step::Drink {
            moisture: mu,
            darkness: dark,
            ..Default::default()
        },
        substrate,
        &mut step::Booked::default(),
    );
    assert_eq!(cause, None);
}

#[test]
fn sun_caps_follow_dryness_shade_dark_shelter_and_night() {
    let mut c = config();
    c.glowcap.sun_cap_loss_per_s = 0.4;
    let template = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    for (mu, light, day, dark, lost) in [
        (0.0, 1.0, 1.0, 0.0, 0.08), // .2 cap * .4 drying
        (0.5, 1.0, 1.0, 0.0, 0.04),
        (1.0, 1.0, 1.0, 0.0, 0.0),
        (0.0, 1.0, 0.0, 0.0, 0.0),
        (0.0, 0.2, 1.0, 0.0, 0.0),
        (0.0, 0.6, 0.5, 0.0, 0.02), // half exposure ramp, half daylight
        (0.0, 1.0, 1.0, 1.0, 0.04), // cave shelter still halves drying
    ] {
        let mut s = template;
        let mut g = Ground::new(at(2), 0.0);
        tick(&c, &mut s, &mut g, light, day, mu, dark, Default::default());
        near(s.wood, 1.0);
        near(s.foliage, 0.2 - lost);
        near(g.litter, lost);
        near(s.material() + g.litter, template.material());
        near(s.mineral + g.litter_mineral, template.mineral);
        near(g.litter_energy, 4.0 * lost);
    }
}

#[test]
fn damp_funded_mycelium_grows_equally_in_sun_and_at_night() {
    let mut c = config();
    c.glowcap.wood_rate = 0.2;
    let template = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    for day in [0.0, 1.0] {
        let mut s = template;
        let mut g = Ground::new(at(2), 0.0);
        tick(
            &c,
            &mut s,
            &mut g,
            1.0,
            day,
            1.0,
            0.0,
            step::Substrate {
                held: 2.0,
                gross: 0.25,
                taken: Taken {
                    organic: 0.5,
                    mineral: 0.05,
                    energy: 2.0,
                },
            },
        );
        // .25 income pays .2 construction plus .05 overhead, independent of light.
        near(s.wood, 1.2);
        near(s.reserve, 1.0);
    }
}

#[test]
fn dry_mycelium_loses_only_unpaid_upkeep_in_day_or_night() {
    let mut c = config();
    c.glowcap.maintenance = 0.1;
    c.glowcap.dieback = 2.0;
    let mut template = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    template.reserve = 0.0;
    for day in [0.0, 1.0] {
        let mut s = template;
        let mut g = Ground::new(at(2), 0.0);
        tick(&c, &mut s, &mut g, 1.0, day, 0.0, 0.0, Default::default());
        near(s.wood, 0.8); // .1 unpaid maintenance * dieback 2
        near(g.litter, 0.2);
    }
}

#[test]
fn flush_ramp_spends_reserve_by_day_and_night_never_on_dry_ground() {
    let mut c = config();
    c.glowcap.foliage_rate = 0.1;
    let mut template = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    template.foliage = 0.0;
    template.bin_foliage(&c.glowcap, 1.0);
    for day in [0.0, 1.0] {
        for (mu, caps) in [
            (0.0, 0.0),
            (0.25, 0.0),
            (0.5, 0.05),
            (0.75, 0.1),
            (1.0, 0.1),
        ] {
            let mut s = template;
            let mut g = Ground::new(at(2), 0.0);
            tick(&c, &mut s, &mut g, 1.0, day, mu, 0.0, Default::default());
            near(s.foliage, caps);
            near(s.reserve, 1.0 - 1.25 * caps);
            near(s.wood, 1.0);
        }
    }
}

#[test]
fn a_full_small_flush_finishes_within_one_fixture_night() {
    let mut c = config();
    c.glowcap.foliage_rate = 0.05; // .2 cap / .05 per second = four-second night
    let mut s = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    s.foliage = 0.0;
    s.bin_foliage(&c.glowcap, 1.0);
    let mut g = Ground::new(at(2), 0.0);
    for _ in 0..4 {
        tick(&c, &mut s, &mut g, 1.0, 0.0, 1.0, 0.0, Default::default());
    }
    near(s.foliage, 0.2);
    near(s.reserve, 0.75); // entire flush, including .05 construction respiration
    assert!(s.foliage < s.wood);
}

#[test]
fn capacity_uses_prewithdrawal_box_and_preserves_excess_body() {
    for (ceiling, growth) in [(3.0, 0.5), (1.25, 0.25), (0.5, 0.0)] {
        let mut w = world();
        let mut c = config();
        c.glowcap.build = 0.0;
        c.glowcap.reserve_cap = 0.0;
        c.glowcap.substrate_yield = 1.0;
        c.glowcap.wood_rate = 10.0 / DT;
        c.glowcap.wood_max_ceiling = ceiling;
        let mut f = seed(c, &w, &[2], 1.0);
        food(&mut f, 2, DepositKind::DeadWood, 0.4);
        food(&mut f, 2, DepositKind::Litter, 0.6);
        food(&mut f, 4, DepositKind::Litter, 100.0); // outside this box
        f.step(&mut w);
        near(f.view().fungus_at(at(2)).unwrap().wood, 1.0 + growth);
        let g = f.view().ground_at(at(2)).unwrap();
        near(g.dead_wood, 0.4 * (1.0 - growth));
        near(g.litter, 0.6 * (1.0 - growth));
        near(
            f.view().ledger.substrate_uptake[Species::Glowcap.index()],
            growth,
        );
        // The largest case now has W=1.5 but room=1+.5*.5=1.25. Capacity is
        // a growth limit, not a cull: no upkeep means the extra .25 remains.
        f.step(&mut w);
        near(f.view().fungus_at(at(2)).unwrap().wood, 1.0 + growth);
        near(
            f.view().ledger.substrate_uptake[Species::Glowcap.index()],
            growth,
        );
        closes(&f);
    }
    let mut w = world();
    let mut c = config();
    c.glowcap.wood_rate = 10.0 / DT;
    let mut bare = seed(c, &w, &[2], 1.0);
    bare.step(&mut w);
    near(bare.view().fungus_at(at(2)).unwrap().wood, 1.0);
    closes(&bare);
}

#[test]
fn overlapping_wrapped_boxes_count_each_pool_once_and_share_withdrawals() {
    let mut w = world();
    let mut c = config();
    c.glowcap.build = 0.0;
    c.glowcap.substrate_yield = 1.0;
    c.glowcap.rooting_radius = 6; // wider than the five-column ring
    c.glowcap.wood_max_per_substrate = 0.25;
    c.glowcap.wood_rate = 10.0 / DT;
    let mut f = seed(c, &w, &[1, 3], 1.0);
    food(&mut f, 2, DepositKind::Litter, 1.0);
    f.step(&mut w);
    // Each box sees the same one unit once: both have capacity 1.25. The
    // shared pool loses .25 twice, rather than being duplicated or divided early.
    for x in [1, 3] {
        near(f.view().fungus_at(at(x)).unwrap().wood, 1.25);
    }
    near(f.view().ground_at(at(2)).unwrap().litter, 0.5);
    near(
        f.view().ledger.substrate_uptake[Species::Glowcap.index()],
        0.5,
    );
    closes(&f);
}

#[test]
fn satiated_neighbour_and_dry_cap_deficit_do_not_waste_shared_food() {
    for (full_water, taken, caps) in [(1.0, 0.25, 0.1), (5.0, 0.0, 0.0)] {
        let mut w = world();
        let mut c = config();
        c.glowcap.rooting_radius = 1;
        c.glowcap.wood_max_ceiling = 1.0;
        c.glowcap.wood_rate = 10.0 / DT;
        c.glowcap.foliage_rate = 0.1 / DT;
        c.glowcap.full_water = full_water;
        let mut f = seed(c, &w, &[1, 3], 1.0);
        food(&mut f, 2, DepositKind::Litter, 1.0);
        f.take_foliage_of(at(3), FaceLayer::Fungus, 1.0, &(i64::MIN..=i64::MAX))
            .unwrap();
        f.step(&mut w);
        near(f.view().fungus_at(at(1)).unwrap().foliage, 0.2);
        near(f.view().fungus_at(at(3)).unwrap().foliage, caps);
        // Wet: .1 cap costs .125, at yield .5 takes .25 food. Dry: no
        // flush demand, and both stands already have full wood and reserve.
        near(f.view().ground_at(at(2)).unwrap().litter, 1.0 - taken);
        near(
            f.view().ledger.substrate_uptake[Species::Glowcap.index()],
            taken,
        );
        closes(&f);
    }
}

#[test]
fn flush_and_complete_shrivel_return_caps_to_local_litter_with_closed_ledgers() {
    let mut w = world();
    let mut c = config();
    c.glowcap.foliage_rate = 0.05 / DT;
    c.glowcap.sun_cap_loss_per_s = 2.0 / DT;
    let mut f = seed(c, &w, &[2], 1.0);
    f.take_foliage_of(at(2), FaceLayer::Fungus, 1.0, &(i64::MIN..=i64::MAX))
        .unwrap();
    let reserve = f.view().fungus_at(at(2)).unwrap().reserve;
    // Four wet ticks: no food, so the reserve alone pays a whole .2 flush.
    for _ in 0..4 {
        f.step(&mut w);
        closes(&f);
    }
    near(f.view().fungus_at(at(2)).unwrap().foliage, 0.2);
    near(f.view().fungus_at(at(2)).unwrap().reserve, reserve - 0.25);
    // Turn this same root box dry without changing its water stock: mu=0.
    f.config.glowcap.wilt_water = 1.0;
    f.config.glowcap.full_water = 2.0;
    let before = *f.view().fungus_at(at(2)).unwrap();
    f.step(&mut w);
    let after = f.view().fungus_at(at(2)).unwrap();
    near(after.foliage, 0.0);
    near(after.wood, 1.0);
    near(after.reserve, before.reserve);
    let g = f.view().ground_at(at(2)).unwrap();
    near(g.litter, 0.2);
    near(g.litter_energy, 0.8);
    near(g.litter_mineral, before.mineral - after.mineral);
    assert!(g.litter_mineral > 0.0);
    closes(&f);
}

#[test]
fn plant_growth_ignores_all_fungal_knobs() {
    let mut c = config();
    let mut s = seed(c.clone(), &world(), &[2], 0.5).stands[0];
    s.species = Species::Stonecushion;
    s.place = FaceLayer::Plant;
    s.foliage = 0.05;
    let mut plant = c.glowcap.clone();
    plant.trophic = Trophic::Photo;
    plant.wood_rate = 0.1;
    plant.foliage_rate = 0.1;
    plant.assimilation = 100.0;
    plant.nutrient_half = 0.0;
    plant.nutrient_draw_max = 100.0;
    plant.build = 0.0;
    plant.sun_cap_loss_per_s = 100.0;
    plant.sun_mycelium_loss_per_s = 100.0;
    let mut results = Vec::new();
    for enabled in [false, true] {
        let mut sc = plant.clone();
        sc.sun_cap_wet_shelter = if enabled { 1.0 } else { 0.0 };
        sc.cap_flush_dry = if enabled { 0.8 } else { 0.0 };
        sc.cap_flush_wet = if enabled { 1.0 } else { 0.0 };
        sc.wood_max_per_substrate = if enabled { 100.0 } else { 0.0 };
        sc.wood_max_ceiling = if enabled { 1000.0 } else { 0.0 };
        c.stonecushion = sc;
        let mut st = s;
        st.bin_foliage(&c.stonecushion, 1.0);
        let mut g = Ground::new(at(2), 10.0);
        tick(
            &c,
            &mut st,
            &mut g,
            1.0,
            1.0,
            0.1,
            0.0,
            step::Substrate {
                held: 100.0,
                ..Default::default()
            },
        );
        near(st.wood, 0.55);
        near(st.foliage, 0.1);
        results.push((st.wood, st.foliage, st.reserve, st.mineral, g.mineral));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn all_off_values_follow_hand_worked_glowcap2_day_cycle() {
    let mut c = config();
    let sc = &mut c.glowcap;
    sc.sun_cap_wet_shelter = 0.0;
    sc.cap_flush_dry = 0.0;
    sc.cap_flush_wet = 0.0;
    sc.wood_max_per_substrate = 0.0;
    sc.wood_max_ceiling = 0.0;
    sc.alpha = 2.0;
    sc.foliage_rate = 0.00015;
    sc.senescence = 0.0000375;
    sc.reflush_below = 0.25;
    sc.sun_mycelium_loss_per_s = 0.01;
    sc.sun_cap_loss_per_s = 0.002;
    let mut s = seed(c.clone(), &world(), &[2], 1.0).stands[0];
    s.foliage = 0.1;
    s.bin_foliage(&c.glowcap, 1.0);
    let mut g = Ground::new(at(2), 0.0);
    let (mut wood, mut caps, mut reserve) = (1.0_f64, 0.1_f64, 1.0_f64);
    // Dawn, day, shade, dusk, night, repeated: no income or wood construction.
    for (light, day) in [
        (1.0, 0.0),
        (1.0, 0.5),
        (1.0, 1.0),
        (0.1, 1.0),
        (0.6, 0.5),
        (1.0, 0.0),
    ]
    .repeat(2)
    {
        let exposed = light > 0.2 && day > 0.0;
        if !exposed {
            let added = (2.0 * wood - caps)
                .max(0.0)
                .min(0.00015 * wood)
                .min((0.5 * wood - caps).max(0.0))
                .min(reserve / 1.25);
            caps += added;
            reserve -= 1.25 * added;
        }
        caps *= 1.0 - 0.0000375;
        let sun = ((light - 0.2) / 0.8_f64).clamp(0.0, 1.0) * day;
        caps *= 1.0 - 0.002 * sun;
        wood -= (0.01 * sun).min(wood);
        tick(&c, &mut s, &mut g, light, day, 0.0, 0.0, Default::default());
        near(s.wood, wood);
        near(s.foliage, caps);
        near(s.reserve, reserve);
    }
}

#[test]
fn old_config_and_named_save_load_without_the_five_new_keys() {
    use serde::Serialize;
    const NEW_KEYS: [&str; 5] = [
        "sun_cap_wet_shelter",
        "cap_flush_dry",
        "cap_flush_wet",
        "wood_max_per_substrate",
        "wood_max_ceiling",
    ];
    let c = config();
    // Keep the native CBOR types: JSON would replace non-finite config
    // floats with null, fabricating a damaged save unrelated to missing keys.
    let mut doc = ciborium::Value::serialized(&c).unwrap();
    let ciborium::Value::Map(species) = &mut doc else {
        panic!("config map")
    };
    let (_, glowcap) = species
        .iter_mut()
        .find(|(key, _)| matches!(key, ciborium::Value::Text(name) if name == "glowcap"))
        .unwrap();
    let ciborium::Value::Map(knobs) = glowcap else {
        panic!("species map")
    };
    for key in NEW_KEYS {
        let i = knobs
            .iter()
            .position(|(name, _)| matches!(name, ciborium::Value::Text(name) if name == key))
            .expect("new knob present before removal");
        knobs.remove(i);
    }
    // A legacy TOML config reads with its old explicit knobs still intact.
    let text = r#"[glowcap]
trophic = "Saprotroph"
alpha = 0.2
sun_mycelium_loss_per_s = 0.0
"#;
    let old: FloraConfig = toml::from_str(text).expect("legacy config");
    near(old.glowcap.alpha, 0.2);
    near(old.glowcap.sun_mycelium_loss_per_s, 0.0);
    old.validate().unwrap();
    // The same missing-key config inside the actual named snapshot envelope.
    let mut config_doc = Vec::new();
    ciborium::into_writer(&doc, &mut config_doc).unwrap();
    let w = world();
    let f = seed(c, &w, &[2], 1.0);
    #[derive(Serialize)]
    struct OldEnvelope<'a> {
        schema: u32,
        #[serde(with = "cubarium_voxel::statecodec::bytes")]
        config: Vec<u8>,
        flora: &'a Flora,
    }
    let bytes = cubarium_voxel::statecodec::encode(&OldEnvelope {
        schema: snapshot::SCHEMA,
        config: config_doc,
        flora: &f,
    });
    let back = snapshot::decode_in_world(&bytes, &w).expect("legacy save");
    near(back.view().fungus_at(at(2)).unwrap().wood, 1.0);
    near(back.config().glowcap.alpha, 0.2);
    closes(&back);
}
