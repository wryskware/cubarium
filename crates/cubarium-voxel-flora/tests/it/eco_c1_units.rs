//! **ECO-C1 independent mechanism tests (`1 org = 1 kg dry`, ground-cover `Scale::Area`,
//! explicit `productivity_scale`, clean schema 47 refusal).**
//!
//! Every check here tests an invariant or scaling law rather than pinning tuned defaults.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command, Face, FaceDir, Flora, FloraConfig, Site, Species, VineSeed, snapshot,
};

fn wet_slab(width: u32, height: u32, depth: u32, voxel_m: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height,
        depth,
        voxel_m,
        seed: 19,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let cap = cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil)
        * w.config().voxel_volume();
    let fc = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn assert_books_close(flora: &Flora, label: &str) {
    let v = flora.view();
    let o = v.organic() - v.ledger.expected_organic();
    let n = v.mineral() - v.ledger.expected_mineral();
    let e = v.energy() - v.ledger.expected_energy();
    assert!(o.abs() <= 1e-9 * v.organic().abs().max(1.0), "{label}: organic residual {o}");
    assert!(n.abs() <= 1e-9 * v.mineral().abs().max(1.0), "{label}: mineral residual {n}");
    assert!(e.abs() <= 1e-9 * v.energy().abs().max(1.0), "{label}: energy residual {e}");
}

/// Every species and `v1_base` uses unified `1 org = 1 kg dry` (`foliage_kg_per_unit == 1.0`).
#[test]
fn all_species_unify_foliage_kg_per_unit_to_one() {
    let cfg = FloraConfig::default();
    for sp in Species::ALL {
        let sc = cfg.species(sp);
        assert_eq!(
            sc.foliage_kg_per_unit, 1.0,
            "{sp:?}: foliage_kg_per_unit must be 1.0 under 1 org = 1 kg dry"
        );
        assert!(sc.wood_max > 0.0 && sc.alive_min > 0.0 && sc.alive_min < sc.wood_max);
    }
}

/// Halving `voxel_m` from `0.25 m` to `0.125 m` preserves ground-cover standing `kg dry / m²`,
/// LAI, and photosynthetic `fixed_in / m²` across `springturf`, `stonecushion`, and `velvetpad`
/// on both the `GroundCover` field and individual stands.
#[test]
fn ground_cover_voxel_halving_preserves_standing_mass_lai_and_npp_per_m2() {
    let ground_covers = [Species::Springturf, Species::Stonecushion, Species::Velvetpad];
    for species in ground_covers {
        for use_field in [true, false] {
            let run_plot = |voxel_m: f64| -> (f64, f64, f64) {
                let cells_per_side = (1.0 / voxel_m).round() as u32;
                let mut world = wet_slab(cells_per_side, 8, cells_per_side, voxel_m);
                let mut cfg = FloraConfig::for_voxel_size(voxel_m);
                cfg.groundcover_field = use_field;
                cfg.groundcover_founder_cover = 1.0;
                // When testing individual stands (`use_field == false`), turn off inter-stand
                // crown-disc shading so discrete disc overlap at 0.25 m vs 0.125 m spacing
                // does not conflate with per-m² mass scaling.
                if !use_field {
                    cfg.light_extinction_k = 0.0;
                }
                // Disable dispersal so only standing mass, LAI, and assimilation are measured.
                cfg.species_mut(species).propagule_rate = 0.0;
                // Keep demand high enough that photosynthetic assimilation is not capped at wood_max.
                cfg.species_mut(species).wood_rate = 1.0;
                let seed_wood = 0.5 * cfg.species(species).wood_max;
                let mut flora = Flora::new(cfg);
                for z in 0..cells_per_side {
                    for x in 0..i64::from(cells_per_side) {
                        assert!(
                            flora.apply(&world, Command::Seed { x, z, species, wood: seed_wood }),
                            "{species:?} field={use_field} voxel={voxel_m} at ({x},{z})"
                        );
                    }
                }
                let area_m2 = f64::from(cells_per_side * cells_per_side) * voxel_m * voxel_m;
                let standing_kg_per_m2 = flora.view().organic() / area_m2;
                let sc = flora.config().species(species);
                let total_leaf_m2: f64 = if use_field {
                    flora
                        .view()
                        .field
                        .cells()
                        .iter()
                        .flat_map(|c| c.stocks.iter())
                        .map(|s| s.foliage * sc.foliage_kg_per_unit * sc.specific_leaf_area_m2_per_kg)
                        .sum()
                } else {
                    flora
                        .view()
                        .stands
                        .iter()
                        .map(|s| s.foliage * sc.foliage_kg_per_unit * sc.specific_leaf_area_m2_per_kg)
                        .sum()
                };
                let lai = total_leaf_m2 / area_m2;
                for _ in 0..20 {
                    flora.step(&mut world);
                }
                assert_books_close(&flora, &format!("{species:?} field={use_field} voxel={voxel_m}"));
                let npp_per_m2 = flora.view().ledger.fixed_in / area_m2;
                (standing_kg_per_m2, lai, npp_per_m2)
            };

            let (mass_25, lai_25, npp_25) = run_plot(0.25);
            let (mass_125, lai_125, npp_125) = run_plot(0.125);
            assert!(mass_25 > 0.0 && lai_25 > 0.0 && npp_25 > 0.0);
            assert!(
                (mass_25 - mass_125).abs() <= 1e-12 * mass_25,
                "{species:?} field={use_field}: standing kg/m² drifted ({mass_25} vs {mass_125})"
            );
            assert!(
                (lai_25 - lai_125).abs() <= 1e-12 * lai_25,
                "{species:?} field={use_field}: LAI drifted ({lai_25} vs {lai_125})"
            );
            assert!(
                (npp_25 - npp_125).abs() <= 1e-6 * npp_25,
                "{species:?} field={use_field}: NPP/m² drifted ({npp_25} vs {npp_125})"
            );
        }
    }
}

/// `flora.productivity_scale` scales photosynthetic stand assimilation, vine assimilation, and
/// glassfilm growth linearly while leaving Beer–Lambert canopy light attenuation and TURF-FIX
/// transpiration bit-for-bit identical on tick 1.
#[test]
fn productivity_scale_scales_npp_vine_and_film_without_touching_lai_or_transpiration() {
    let run_scale = |p_world: f64| -> (f64, f64, f64, f64, f64) {
        let mut world = wet_slab(8, 12, 4, 0.25);
        // Add a wet wall at x = 6 for a latticevine and submerged soil at x = 1 for glassfilm.
        for y in 3..=6 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z: 1, material: Material::Rock });
        }
        world.apply(WorldCommand::AddWater {
            x: 1,
            y: 3,
            z: 1,
            volume_m3: world.config().voxel_volume(),
        });

        let mut cfg = FloraConfig::default();
        cfg.productivity_scale = p_world;
        cfg.groundcover_field = true;
        // Let demand exceed supply on tick 1 so fixed_in reads photosynthetic assimilation directly.
        cfg.bloomcrown.wood_rate = 10.0;
        cfg.bloomcrown.foliage_rate = 10.0;
        cfg.umbrellafrond.wood_rate = 10.0;
        cfg.springturf.wood_rate = 10.0;
        cfg.bloomcrown.propagule_rate = 0.0;
        cfg.umbrellafrond.propagule_rate = 0.0;
        cfg.springturf.propagule_rate = 0.0;
        cfg.film_seed_per_m2 = 0.1 * cfg.film_capacity_per_m2;
        let bc_half = 0.5 * cfg.bloomcrown.wood_max;
        let uf_full = cfg.umbrellafrond.wood_max;
        let st_half = 0.5 * cfg.springturf.wood_max;
        let vine_res = cfg.latticevine.founder_reserve;

        let mut flora = Flora::new(cfg);
        assert!(flora.apply(&world, Command::Seed { x: 3, z: 1, species: Species::Umbrellafrond, wood: uf_full }));
        assert!(flora.apply(&world, Command::Seed { x: 3, z: 2, species: Species::Bloomcrown, wood: bc_half }));
        assert!(flora.apply(&world, Command::Seed { x: 4, z: 2, species: Species::Springturf, wood: st_half }));
        let vine_id = flora
            .seed_vine(
                &world,
                VineSeed {
                    root: Site { x: 5, y: 2, z: 1 },
                    first: Face::new(6, 3, 1, FaceDir::NegX),
                    reserve: vine_res,
                    lineage: None,
                },
            )
            .expect("vine seeds");
        assert!(flora.seed_film(&world) >= 1, "fixture: wet face seeds glassfilm");

        let vine_before = flora.view().cover.vines().iter().find(|v| v.id == vine_id).unwrap().reserve;
        let film_before = flora.view().ground_at(Site { x: 1, y: 2, z: 1 }).unwrap().film;

        // Tick 1: measure immediate photosynthetic fixed_in, Beer–Lambert light, and TURF-FIX transpiration.
        flora.step(&mut world);
        assert_books_close(&flora, &format!("productivity_scale={p_world} tick 1"));

        let fixed = flora.view().ledger.fixed_in;
        let shaded_light = flora.view().stand_at(Site { x: 3, y: 2, z: 2 }).unwrap().light;
        let transpired = world.view().ledger.transpiration_out;
        let vine_after = flora.view().cover.vines().iter().find(|v| v.id == vine_id).unwrap().reserve;

        // Step through one simulated second (FILM_EVERY = 20 ticks) so glassfilm updates.
        for _ in 1..20 {
            flora.step(&mut world);
        }
        assert_books_close(&flora, &format!("productivity_scale={p_world} tick 20"));
        let film_after = flora.view().ground_at(Site { x: 1, y: 2, z: 1 }).unwrap().film;
        (fixed, shaded_light, transpired, vine_after - vine_before, film_after - film_before)
    };

    let (fixed_half, light_half, transp_half, vine_half, film_half) = run_scale(0.5);
    let (fixed_one, light_one, transp_one, vine_one, film_one) = run_scale(1.0);
    let (fixed_two, light_two, transp_two, vine_two, film_two) = run_scale(2.0);

    // Light attenuation (LAI / optical depth) and TURF-FIX transpiration are untouched.
    assert_eq!(light_half, light_one, "productivity_scale must not change canopy light attenuation");
    assert_eq!(light_two, light_one, "productivity_scale must not change canopy light attenuation");
    assert!(transp_one > 0.0, "fixture: transpiration runs");
    assert_eq!(transp_half, transp_one, "productivity_scale must not change transpiration");
    assert_eq!(transp_two, transp_one, "productivity_scale must not change transpiration");

    // Photosynthetic assimilation, vine gain, and glassfilm gain scale strictly with productivity_scale.
    assert!(fixed_half > 0.0 && fixed_one > fixed_half && fixed_two > fixed_one);
    assert!(
        (fixed_two / fixed_one - 2.0).abs() < 1e-6,
        "fixed_in should double at productivity_scale=2: {fixed_one} -> {fixed_two}"
    );
    assert!(
        (fixed_half / fixed_one - 0.5).abs() < 1e-6,
        "fixed_in should halve at productivity_scale=0.5: {fixed_one} -> {fixed_half}"
    );
    assert!(vine_two > vine_one && vine_one > vine_half, "vine gain scales: {vine_half} < {vine_one} < {vine_two}");
    assert!(film_two > film_one && film_one > film_half, "film net gain scales: {film_half} < {film_one} < {film_two}");
    // Net film change is `p_world * gross_growth - maintenance`: taking differences cancels
    // maintenance and verifies gross glassfilm growth scales linearly with productivity_scale.
    let film_slope_hi = film_two - film_one;
    let film_slope_lo = film_one - film_half;
    assert!(
        (film_slope_hi / film_slope_lo - 2.0).abs() < 1e-9,
        "glassfilm gross growth should scale linearly (maintenance untouched): {film_slope_lo} vs {film_slope_hi}"
    );
}

/// Pre-kg flora snapshots (schema 47 and earlier) are refused cleanly with zero dual-version loader code.
#[test]
fn schema_46_save_is_refused_cleanly() {
    let flora = Flora::new(FloraConfig::default());
    let mut raw = cubarium_voxel::savefile::decompress(&snapshot::encode(&flora))
        .expect("decompress")
        .into_owned();
    // Named-codec MessagePack envelope starts with `"schema": SCHEMA` (fixstr + fixint); patch it to 47.
    let needle = [0xa6, b's', b'c', b'h', b'e', b'm', b'a', snapshot::SCHEMA as u8];
    let pos = raw
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("named schema header present");
    raw[pos + needle.len() - 1] = 47;
    let err = format!("{:#}", snapshot::decode(&raw).expect_err("schema 47 must fail"));
    let current = snapshot::SCHEMA.to_string();
    assert!(
        err.contains("47") && err.contains(&current),
        "expected clean schema mismatch naming 47 and {current}, got: {err}"
    );
}
