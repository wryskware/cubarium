//! **ECO-C1 independent integration tests**: end-to-end plant–herbivore–predator–decomposer
//! mass/mineral/energy conservation under unified `1 org = 1 kg dry`, plus clean refusal of
//! pre-kg fauna saves (schema 98).

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species};

fn wet_arena() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 24,
        height: 12,
        depth: 12,
        voxel_m: 0.25,
        seed: 29,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let cap = cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil)
        * w.config().voxel_volume();
    let fc = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    for z in 0..12 {
        for x in 0..24i64 {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Across plant growth, grazing, digestion, dung/litter deposition, scavenging/predation, and
/// fungal decomposition, the combined flora + fauna ledgers conserve organic matter, mineral,
/// and energy to `< 1e-9` under `1 org = 1 kg dry`.
#[test]
fn world_plant_herbivore_predator_decomposer_conserves_matter_in_kg_dry() {
    let mut world = wet_arena();
    let mut fc = FloraConfig::default();
    fc.groundcover_field = true;
    let bc_full = fc.bloomcrown.wood_max;
    let st_full = fc.springturf.wood_max;
    let gc_half = 0.5 * fc.glowcap.wood_max;
    let mut flora = Flora::new(fc);

    for (x, z) in [(6, 5), (7, 5), (8, 5), (9, 5), (10, 5), (12, 6), (13, 6)] {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Bloomcrown, wood: bc_full }));
    }
    for x in 5..=14i64 {
        for z in 4..=7u32 {
            let _ = flora.apply(&world, FloraCommand::Seed { x, z, species: Species::Springturf, wood: st_full });
        }
    }
    // Lay dead wood, litter, and carrion in kg dry so glowcaps, littershredders, and Veilhounds all feed.
    let log_site = Site { x: 16, y: 2, z: 6 };
    assert!(flora.deposit(log_site, Deposit { kind: DepositKind::DeadWood, organic: 0.05, mineral: 0.05 * 0.02, energy: 0.05 * 2.0 }));
    assert!(flora.apply(&world, FloraCommand::Seed { x: 16, z: 6, species: Species::Glowcap, wood: gc_half }));
    assert!(flora.deposit(Site { x: 11, y: 2, z: 5 }, Deposit { kind: DepositKind::Litter, organic: 0.06, mineral: 0.06 * 0.02, energy: 0.06 * 2.0 }));
    assert!(flora.deposit(Site { x: 15, y: 2, z: 5 }, Deposit { kind: DepositKind::Carrion, organic: 0.5, mineral: 0.5 * 0.05, energy: 0.5 * 2.5 }));

    let mut fauna = Fauna::new(FaunaConfig::default());
    let hungry = StartingStores { body: 1.0, reserve: 0.25 };
    for (x, z, founder) in [
        (7, 5, Founder::Browser),
        (11, 5, Founder::Blind),
        (15, 5, Founder::Chorister),
    ] {
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder { x, z, founder, stores: hungry, heading_rad: 0.0 }
        ));
    }
    let teachers = fauna.config().teachers;
    let bodies: Vec<(u64, Founder)> = fauna
        .animals()
        .iter()
        .filter_map(|a| a.founder.map(|f| (a.id, f)))
        .collect();
    for (id, founder) in bodies {
        fauna.set_controller(id, cubarium_voxel_fauna::heuristic(founder, teachers));
    }

    for _ in 0..300 {
        world.step();
        flora.step(&mut world);
        fauna.step(&world, &mut flora);
    }

    let fl = flora.view();
    let fa = fauna.view();
    assert!(fa.ledger.bites > 0, "fixture: animals actually fed in kg dry");
    assert!(fa.ledger.eaten_organic_in > 0.0, "fixture: food ingested in kg dry");
    assert!(fl.ledger.fixed_in > 0.0, "fixture: plants fixed carbon in kg dry");

    for (name, residual, scale) in [
        ("flora organic", fl.organic() - fl.ledger.expected_organic(), fl.organic().abs().max(1.0)),
        ("flora mineral", fl.mineral() - fl.ledger.expected_mineral(), fl.mineral().abs().max(1.0)),
        ("flora energy", fl.energy() - fl.ledger.expected_energy(), fl.energy().abs().max(1.0)),
        ("fauna organic", fa.organic() - fa.ledger.expected_organic(), fa.organic().abs().max(1.0)),
        ("fauna mineral", fa.mineral() - fa.ledger.expected_mineral(), fa.mineral().abs().max(1.0)),
        ("fauna energy", fa.energy() - fa.ledger.expected_energy(), fa.energy().abs().max(1.0)),
    ] {
        assert!(
            residual.abs() <= 1e-9 * scale,
            "{name} residual {residual} exceeded 1e-9 × {scale}"
        );
    }
    for a in fauna.animals() {
        assert!(a.body.is_finite() && a.reserve.is_finite() && a.mineral.is_finite() && a.energy.is_finite());
    }
}

/// Pre-kg fauna snapshots (schema 98) are refused cleanly with zero dual-version loader code.
#[test]
fn fauna_schema_98_save_is_refused_cleanly() {
    let fauna = Fauna::new(FaunaConfig::default());
    let mut raw = cubarium_voxel::savefile::decompress(&fauna.save())
        .expect("decompress")
        .into_owned();
    // The current schema's header (ECO-C1 was 99; later bumps keep refusing 98).
    let current = u8::try_from(cubarium_voxel_fauna::SCHEMA).expect("a one-byte schema");
    let needle = [0xa6, b's', b'c', b'h', b'e', b'm', b'a', current];
    let pos = raw
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("named schema header present");
    raw[pos + needle.len() - 1] = 98;
    let err = format!("{:#}", Fauna::load(&raw).expect_err("schema 98 must fail"));
    assert!(
        err.contains("98") && err.contains(&current.to_string()),
        "expected clean schema mismatch naming 98 and {current}, got: {err}"
    );
}

/// **Staged fresh-world flux check (Package C1)**: founds a fresh `terrarium-d72` world
/// (all shipped lineages under `1 org = 1 kg dry`, today's 2 h day / 10 h year clocks),
/// steps 30 simulated minutes (36,000 ticks), prints biomass/NPP/grazing/fullness fluxes,
/// and asserts `< 1e-9` organic/mineral/energy conservation and zero NaNs.
#[test]
#[ignore]
fn staged_fresh_world_flux_check() {
    use cubarium_voxel_sim::params::{Layers, Params};
    use cubarium_voxel_sim::{LayerConfig, Seeds, Sim, SimConfig};

    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let preset = manifest.join("../../config/desktop/terrarium-d72.toml");
    let text = std::fs::read_to_string(&preset).expect("read terrarium-d72.toml");
    let doc: toml::Table = text.parse().expect("parse terrarium-d72.toml");
    let p = Params::resolve(&Layers { file: Some(doc), genome: None, sets: vec![] })
        .expect("resolve terrarium-d72.toml");

    let cfg = SimConfig::experiment();
    let founded = cubarium_voxel_sim::found::found_with_water_every(
        &p.world,
        &LayerConfig::new(&p, p.world.voxel_m),
        p.fauna.founder_counts(),
        Seeds::from(1),
        false,
        cfg.water_every,
    );
    assert!(founded.terrain_rejection.is_none(), "terrain rejected: {:?}", founded.terrain_rejection);
    assert!(founded.accepted, "founding not accepted: {}", founded.seeded.acceptance.reasons());

    let mut fauna = founded.fauna;
    cubarium_voxel_sim::saved::restore(&mut fauna, &[]).expect("install heuristic controllers");
    let mut sim = Sim::ambient(founded.world, founded.flora, fauna, cfg);

    let start_stands = sim.flora().view().stands.len();
    let start_field_cells = sim.flora().view().field.cells().len();
    let start_animals = sim.fauna().animals().len();
    let start_flora_org = sim.flora().view().organic();
    let start_fauna_org = sim.fauna().view().organic();

    let ticks: u64 = 30 * 60 * u64::from(cubarium_voxel_fauna::TICK_HZ);
    for _ in 0..ticks {
        sim.step();
    }

    let fl = sim.flora().view();
    let fa = sim.fauna().view();
    let flora_o = fl.organic() - fl.ledger.expected_organic();
    let flora_n = fl.mineral() - fl.ledger.expected_mineral();
    let flora_e = fl.energy() - fl.ledger.expected_energy();
    let fauna_o = fa.organic() - fa.ledger.expected_organic();
    let fauna_n = fa.mineral() - fa.ledger.expected_mineral();
    let fauna_e = fa.energy() - fa.ledger.expected_energy();

    let mut by_founder = [0usize; Founder::COUNT];
    let mut reserve_frac_sum = 0.0;
    for a in sim.fauna().animals() {
        assert!(
            a.body.is_finite() && a.reserve.is_finite() && a.mineral.is_finite() && a.energy.is_finite(),
            "non-finite animal state: {a:?}"
        );
        if let Some(f) = a.founder {
            by_founder[f.index()] += 1;
            let cap = sim.fauna().config().founder(f).core.reserve_of(a.body);
            if cap > 0.0 {
                reserve_frac_sum += (a.reserve / cap).clamp(0.0, 2.0);
            }
        }
    }
    let end_animals = sim.fauna().animals().len();
    let mean_res_frac = if end_animals > 0 { reserve_frac_sum / end_animals as f64 } else { 0.0 };
    let graze_share = if fl.ledger.fixed_in > 0.0 { fa.ledger.eaten_organic_in / fl.ledger.fixed_in } else { 0.0 };

    eprintln!("=== C1 STAGED FRESH-WORLD FLUX CHECK (terrarium-d72, seed {}, 30 sim-min / {ticks} ticks) ===", founded.seed);
    eprintln!("  stands: {start_stands} -> {} | field_cells: {start_field_cells} -> {}", fl.stands.len(), fl.field.cells().len());
    eprintln!("  animals: {start_animals} -> {end_animals} | births: {} | deaths: {} | bites: {} | mean_reserve_frac: {:.3}", fa.ledger.births, fa.ledger.deaths, fa.ledger.bites, mean_res_frac);
    eprintln!("  flora_org: {:.4} -> {:.4} kg dry | fauna_org: {:.4} -> {:.4} kg dry", start_flora_org, fl.organic(), start_fauna_org, fa.organic());
    eprintln!("  fixed_in: {:.4} kg | eaten: {:.4} kg ({:.1}% of fixed_in) | flora_respired: {:.4} kg | transpired: {:.4} m3", fl.ledger.fixed_in, fa.ledger.eaten_organic_in, 100.0 * graze_share, fl.ledger.respired_out, fl.ledger.transpired_m3);
    for f in Founder::ALL {
        let label = match f {
            Founder::Chorister => "veilhound",
            _ => f.name(),
        };
        if by_founder[f.index()] > 0 {
            eprintln!("    {label:16}: {}", by_founder[f.index()]);
        }
    }
    eprintln!("  residuals: flora=({flora_o:.3e}, {flora_n:.3e}, {flora_e:.3e}) fauna=({fauna_o:.3e}, {fauna_n:.3e}, {fauna_e:.3e})");

    assert!(fl.ledger.fixed_in > 0.0, "plants fixed carbon");
    assert!(fa.ledger.bites > 0 && fa.ledger.eaten_organic_in > 0.0, "animals fed in kg dry");
    assert!(end_animals > 0, "animals survived 30 sim-min");
    for (name, r, s) in [
        ("flora organic", flora_o, fl.organic().abs().max(1.0)),
        ("flora mineral", flora_n, fl.mineral().abs().max(1.0)),
        ("flora energy", flora_e, fl.energy().abs().max(1.0)),
        ("fauna organic", fauna_o, fa.organic().abs().max(1.0)),
        ("fauna mineral", fauna_n, fa.mineral().abs().max(1.0)),
        ("fauna energy", fauna_e, fa.energy().abs().max(1.0)),
    ] {
        assert!(r.abs() <= 1e-9 * s, "{name} residual {r} exceeded 1e-9 * {s}");
    }
}
