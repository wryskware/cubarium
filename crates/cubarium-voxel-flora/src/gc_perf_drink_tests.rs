//! Independent checks of the field drink's ordered split and of booking it after turnover.

use super::{Active, DrinkScratch, drink_split, with_test_pieces};
use crate::{Command, DeathCause, Flora, FloraConfig, Site, Species, groundcover};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const TURF: Species = Species::Springturf;
const PAD: Species = Species::Velvetpad;

fn face(x: u32) -> Site {
    Site { x, y: 2, z: 0 }
}

#[test]
fn field_shares_fold_in_want_order_across_chunk_boundaries() {
    let flora = Flora::new(FloraConfig::default());
    with_test_pieces(false, 1, || {
        for tiny in [f64::EPSILON / 2.0, f64::EPSILON / 4.0] {
            // Two competitors ask equally at each voxel. Each voxel has exactly half
            // their total want. Stock 0 sees its large share first, stock 1 sees it last.
            let per: Vec<_> = (0..8).map(|v| if v == 0 { 1.0 } else { tiny }).collect();
            let order: Vec<_> = (0..8u32).map(|v| (v, 0)).chain((0..8).rev().map(|v| (v, 1))).collect();
            let mut scratch = DrinkScratch {
                field_ids: vec![(face(0), TURF), (face(1), PAD)],
                field_wants: order.iter().map(|&(v, k)| (v, k, 2.0 * per[v as usize])).collect(),
                ..DrinkScratch::default()
            };
            scratch.cell.0.push(per.iter().enumerate().map(|(v, &share)| (v, [4.0 * share, 2.0 * share])).collect());

            let mut expected = [0.0f64; 2];
            for &(v, k) in &order {
                expected[k as usize] += per[v as usize]; // Exactly half this voxel's receipt.
            }
            assert_ne!(expected[0].to_bits(), expected[1].to_bits(), "fixture is sensitive to sum order");

            for threads in [1, 2, 8] {
                drink_split(&flora, threads, &mut scratch, false);
                let got: Vec<_> = scratch.field_got.iter().map(|v| v.to_bits()).collect();
                assert_eq!(got, expected.map(f64::to_bits), "{threads} workers, share {tiny}");
            }
        }
    });
}

#[test]
fn planned_field_drink_credits_keys_after_dig_death_and_replacement() {
    let (dug, dead, displaced, moved, new) = (face(0), face(1), face(2), face(3), face(4));
    let mut world = World::empty(VoxelConfig {
        width: 5,
        height: 5,
        depth: 1,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let mats = &world.config().materials;
    let wet = mats.field_capacity(Material::Soil) * mats.pore_capacity(Material::Soil);
    for s in [dug, dead, displaced, moved, new] {
        world.apply(WorldCommand::AddWater { x: s.x.into(), y: s.y, z: s.z, volume_m3: wet });
        world.apply(WorldCommand::SetMaterial { x: s.x.into(), y: s.y, z: s.z, material: Material::Soil });
    }

    let mut c = FloraConfig {
        groundcover_field: true,
        groundcover_cover_min: 0.125,
        groundcover_founder_cover: 1.0,
        plant_slices: 1,
        step_every: 1,
        initial_mineral: 0.0,
        ..FloraConfig::default()
    };
    for species in [TURF, PAD] {
        let sc = c.species_mut(species);
        sc.alive_min = 0.25;
        sc.wood_max = 1.25;
        sc.alpha = 0.5;
        sc.reserve_cap = 0.5;
        sc.n_tissue = 0.125;
        sc.energy_density = 2.0;
        sc.transpiration_m_per_s = 0.01;
        sc.rooting_radius = 0;
        sc.rooting_depth = 1;
        sc.wilt_water = 0.0;
        sc.full_water = 0.25;
    }
    let mut flora = Flora::new(c);
    for site in [dug, dead, displaced, moved] {
        assert!(flora.apply(&world, Command::SeedOnFace { site, species: TURF, wood: 1.0 }));
    }
    world.advance_tick();

    with_test_pieces(false, 1, || {
        let mut step = flora.begin_planned_clocked(&world, 8).expect("fixture: a plant step");
        flora.read_planned(&mut step, &world, 8);
        assert_eq!(step.scratch.field_ids, [dug, dead, displaced, moved].map(|s| (s, TURF)));
        assert_eq!(step.scratch.field_slots, [0, 1, 2, 3]);
        // The stocks do not compete here: one stock and one want per voxel.
        // The plain share of each stock is all of the accepted water at its root.
        assert_eq!(step.scratch.field_wants.len(), 4);
        let planned: Vec<_> = step.scratch.field_wants.iter().enumerate().map(|(k, &(v, stock, _))| {
            assert_eq!(k, stock as usize);
            let [_, accepted] = step.scratch.cell[v as usize];
            assert!(accepted > 0.0, "fixture: stock {k} planned water");
            accepted
        }).collect();

        world.apply(WorldCommand::SetMaterial { x: dug.x.into(), y: dug.y, z: dug.z, material: Material::Air });
        groundcover::prune(&flora.config, &mut flora.field, &mut flora.ledger, &world.view(), &Active::all(), 8);
        for (site, cause) in [(dead, DeathCause::Starved), (displaced, DeathCause::Displaced)] {
            let mut gone = Vec::new();
            let cell = flora.field.cell_mut(site).unwrap();
            cell.stocks[0].cover = 0.0;
            assert!(groundcover::settle_viability(&flora.config, cell, &mut flora.ground,
                &mut flora.ledger, &[cause; Species::COUNT], &mut gone));
            flora.field.forget(&gone);
            flora.field.take(site).unwrap();
        }
        for (site, species) in [(displaced, PAD), (new, TURF)] {
            assert!(flora.apply(&world, Command::SeedOnFace { site, species, wood: 1.0 }));
        }
        assert_eq!(flora.field.slot(moved), Some(0), "survivor occupies the dug stock's slot");
        assert_eq!(flora.field.slot(displaced), Some(1), "replacement occupies the dead stock's slot");
        assert_eq!(flora.field.slot(new), Some(2), "new turf occupies the displaced turf's slot");

        flora.plan_drink(&mut step, &world, 8);
        let water_of = |f: &Flora, s: Site, sp| f.field.cell_at(s).unwrap().stock(sp).unwrap().water_m3.to_bits();
        assert_eq!(water_of(&flora, moved, TURF), planned[3].to_bits());
        assert_eq!(water_of(&flora, displaced, PAD), 0.0f64.to_bits());
        assert_eq!(water_of(&flora, new, TURF), 0.0f64.to_bits());

        // Digging changed the live water available to one root. Other roots still give
        // their receipts even when the stock that asked has gone; the replacement is dry.
        let mut plan = flora.take_drink_plan().expect("fixture: a pending drink");
        plan.withdraw(&mut world);
        flora.finish_drink(plan);
        let expected = planned[1] + planned[2] + planned[3];
        let v = world.view();
        assert_eq!(v.ledger.transpiration_out.to_bits(), expected.to_bits());
        assert_eq!(flora.ledger.transpired_m3.to_bits(), expected.to_bits());
        assert_eq!(water_of(&flora, moved, TURF), planned[3].to_bits());
        assert_eq!(water_of(&flora, displaced, PAD), 0.0f64.to_bits());
        assert_eq!(water_of(&flora, new, TURF), 0.0f64.to_bits());
        assert!((v.total_water_m3() - v.ledger.expected_total()).abs() <= 32.0 * f64::EPSILON);
        let f = flora.view();
        assert_eq!(f.organic(), f.ledger.expected_organic());
        assert_eq!(f.mineral(), f.ledger.expected_mineral());
        assert_eq!(f.energy(), f.ledger.expected_energy());
    });
}
