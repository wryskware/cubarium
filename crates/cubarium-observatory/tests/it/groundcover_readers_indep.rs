//! GC-READERS, independent pass: the Populations numbers and the plant vitals read the
//! ground-cover field as they read stands (plan GC-READERS: "with the field on, every number
//! and inspect panel shows ground cover as it does with stands").
//!
//! Units, from the field's contract (`groundcover.rs` module docs, plan GC-CONVERT): a field
//! stock occupies `A = cover × faces` support faces, and one full-cover face is one stand
//! (a stand holds one face; the conversion books each stand as cover 1 on its face). So a
//! species' face-equivalents are `Σ cover × faces`, its living tissue is `W + P + Q` (a
//! stand's `organic()` is tissue only, never the parcel in transit), its seed bank adds the
//! field's seed density, and a stress flag weighs the stock's `A`, never 1 per stock.
//!
//! Every expectation below is worked by hand from the fixture's numbers; the stand part of a
//! mixed world is read from the same world without its field (that reader predates the change).

use cubarium_voxel::statecodec::compact;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{
    Command as FloraCommand, CoverStock, FieldCell, Flora, FloraConfig, SeedDensity, Site, Species,
};
use cubarium_observatory::query::{self, PlantPopulation};
use cubarium_observatory::vitals::{Options, PlantVitals, Recorder};

const T: Species = Species::Springturf;
const P: Species = Species::Velvetpad;
const S: Species = Species::Stonecushion;
const TREE: Species = Species::Bloomcrown;

/// A soil plain two cells deep: every support face is at `y = 2`.
fn plain() -> World {
    let mut w = World::empty(VoxelConfig { width: 8, height: 6, depth: 4, voxel_m: 0.25, seed: 3, ..VoxelConfig::default() });
    for z in 0..4 {
        for x in 0..8 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config(field: bool) -> FloraConfig {
    FloraConfig { groundcover_field: field, groundcover_cover_min: 0.0, ..FloraConfig::default() }
}

fn stock(species: Species, cover: f64, wood: f64, foliage: f64, reserve: f64) -> CoverStock {
    CoverStock {
        species,
        cover,
        wood,
        foliage,
        reserve,
        mineral: 0.0,
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 1.0,
        water_m3: 0.0,
        parcel: 0.0,
    }
}

/// `flora` with its field replaced by `cells` and `seeds`, laid in the slots given (as a load
/// lays a save's records), and then run under `config`.
fn with_field(flora: &Flora, cells: Vec<FieldCell>, seeds: Vec<SeedDensity>, config: FloraConfig) -> Flora {
    let mut v = serde_json::to_value(flora).expect("the plant layer serializes");
    v["field"] = serde_json::json!({ "cells": compact::encode(&cells), "seeds": compact::encode(&seeds) });
    let mut out: Flora = serde_json::from_value(v).expect("the plant layer reads back with a hand-laid field");
    out.replace_config(config).expect("a valid config");
    out
}

fn pop<'a>(pops: &'a query::Populations, s: Species) -> &'a PlantPopulation {
    pops.plants.iter().find(|p| p.species == s.name()).expect("every species has a row")
}

fn vit(v: &[PlantVitals], s: Species) -> &PlantVitals {
    v.iter().find(|p| p.species == s.name()).expect("every species has a row")
}

fn vitals(flora: &Flora, fauna: &Fauna, world: &World) -> Vec<PlantVitals> {
    let mut r = Recorder::new(Options::default(), query::summary(world, "").wrap_m(), 0, fauna, 0.0);
    r.minute(flora, fauna, 0.0).1
}

/// **A mixed world**: springturf as a stand (a save not yet converted) and as field cells, a
/// tree stand beside, velvetpad sharing a face with springturf, fractional cover, a two-face
/// cell, cured cover with its foliage dropped, grazed-bare cover, a stock holding a parcel,
/// and seed density on a face with no cell. Each total is the stand part plus the hand sum
/// of the field part, nothing twice.
#[test]
fn populations_and_vitals_sum_a_mixed_stand_and_field_world_by_hand() {
    let world = plain();
    let fauna = Fauna::new(FaunaConfig::default());
    let mut stands = Flora::new(config(false));
    let tw = stands.config().species(T).wood_max * 0.5;
    assert!(stands.apply(&world, FloraCommand::Seed { x: 0, z: 1, species: T, wood: tw }));
    let bw = stands.config().species(TREE).wood_max * 0.5;
    assert!(stands.apply(&world, FloraCommand::Seed { x: 1, z: 3, species: TREE, wood: bw }));
    // A springturf seed cohort banked while the switch was off, and a tree's.
    assert!(stands.deposit_seeds(Site { x: 0, y: 2, z: 2 }, T, 0.25, 0.0, 0.25));
    assert!(stands.deposit_seeds(Site { x: 1, y: 2, z: 2 }, TREE, 0.5, 0.0, 0.5));
    let base = query::populations(&stands, &fauna);
    let base_v = vitals(&stands, &fauna, &world);
    assert_eq!(pop(&base, T).stands, 1, "the fixture's springturf stand stands");
    assert_eq!(pop(&base, T).cover_faces, None, "no face-equivalents with the switch off");

    // c1: springturf 3/8 (with a parcel saved: not tissue) beside velvetpad 1/2 cured, foliage
    // dropped. c2: two faces, springturf 1/4 in drought and grazed bare. c3: stonecushion full,
    // waterlogged.
    let mut t1 = stock(T, 0.375, 0.25, 0.125, 0.0625);
    t1.parcel = 0.5;
    let mut p1 = stock(P, 0.5, 0.5, 0.0, 0.25);
    p1.cured = true;
    p1.dry_s = 40.0;
    let mut t2 = stock(T, 0.25, 0.125, 0.0, 0.0);
    t2.dry_s = 30.0;
    let mut s3 = stock(S, 1.0, 1.0, 0.5, 0.25);
    s3.aeration_stress = 0.5;
    let cells = vec![
        FieldCell { site: Site { x: 3, y: 2, z: 0 }, faces: 1, stocks: vec![t1, p1] },
        FieldCell { site: Site { x: 4, y: 2, z: 0 }, faces: 2, stocks: vec![t2] },
        FieldCell { site: Site { x: 5, y: 2, z: 0 }, faces: 1, stocks: vec![s3] },
    ];
    let seeds = vec![
        SeedDensity { site: Site { x: 3, y: 2, z: 0 }, species: T, organic: 0.125, mineral: 0.0 },
        SeedDensity { site: Site { x: 5, y: 2, z: 0 }, species: S, organic: 0.25, mineral: 0.0 },
        // A bare face: seed, no cover.
        SeedDensity { site: Site { x: 6, y: 2, z: 3 }, species: P, organic: 0.0625, mineral: 0.0 },
    ];
    let mixed = with_field(&stands, cells, seeds, config(true));
    let on = query::populations(&mixed, &fauna);

    let (b, m) = (pop(&base, T), pop(&on, T));
    assert_eq!(m.stands, b.stands, "the springturf stand is counted once, as a stand");
    assert_eq!(m.cover_faces, Some(0.375 + 0.25 * 2.0), "Σ cover × faces: the two-face cell counts twice its cover");
    assert_eq!(m.organic, b.organic + (0.25 + 0.125 + 0.0625) + 0.125, "tissue W+P+Q, the parcel left out as a stand's is");
    assert_eq!(m.foliage, b.foliage + 0.125);
    assert_eq!(m.wood, b.wood + 0.25 + 0.125);
    assert_eq!(m.seed_bank, b.seed_bank + 0.125, "the banked cohort and the field's density, each once");
    assert_eq!(b.seed_bank, 0.25, "the cohort deposited is banked as given");

    let m = pop(&on, P);
    assert_eq!((m.stands, m.cover_faces), (0, Some(0.5)), "cured cover still covers its face");
    assert_eq!((m.organic, m.foliage, m.wood), (0.75, 0.0, 0.5));
    assert_eq!(m.seed_bank, 0.0625, "seed on a face with no cell is banked");

    let m = pop(&on, S);
    assert_eq!((m.stands, m.cover_faces), (0, Some(1.0)));
    assert_eq!((m.organic, m.foliage, m.wood, m.seed_bank), (1.75, 0.5, 1.0, 0.25));

    assert_eq!(pop(&on, TREE), pop(&base, TREE), "a woody species reads as before");
    assert_eq!(pop(&on, TREE).cover_faces, None, "a species the field does not hold has no face count");

    // Vitals: a flag weighs the stock's occupied faces; one vigour sample per stock, so the
    // face holding springturf and velvetpad gives each species one.
    let v = vitals(&mixed, &fauna, &world);
    let (b, m) = (vit(&base_v, T), vit(&v, T));
    assert_eq!(m.stands, b.stands);
    assert_eq!(m.cover_faces, 0.875);
    assert_eq!(m.vigour.len(), b.vigour.len() + 2, "a sample per stand and per stock");
    assert_eq!(m.drought_n, b.drought_n + 0.5, "drought on 1/4 of a two-face cell weighs half a face");
    assert_eq!((m.cured_n, m.aeration_n), (b.cured_n, b.aeration_n));
    assert_eq!(m.stressed_n, b.stressed_n + 0.5);

    let m = vit(&v, P);
    let rc = mixed.config().species(P).reserve_cap;
    assert_eq!((m.stands, m.cover_faces), (0, 0.5));
    assert_eq!(m.vigour, vec![0.25 / (rc * 0.5)], "one sample: reserve over (reserve_cap × base)");
    assert_eq!((m.cured_n, m.drought_n, m.aeration_n), (0.5, 0.5, 0.0));
    assert_eq!(m.stressed_n, 0.5, "a stock cured and dry counts its area once among the stressed");

    let m = vit(&v, S);
    assert_eq!((m.cover_faces, m.aeration_n, m.stressed_n, m.cured_n), (1.0, 1.0, 1.0, 0.0));
    assert_eq!(m.vigour.len(), 1);
}

/// **A half-covered stressed face weighs half a full one**, in the same species and flag:
/// the stress count is area, so a field that thins by half under drought reads half.
#[test]
fn a_stressed_half_cover_weighs_half_a_full_cover() {
    let world = plain();
    let fauna = Fauna::new(FaunaConfig::default());
    let empty = Flora::new(config(false));
    let cured = |cover: f64| {
        let mut s = stock(T, cover, cover, 0.0, 0.0);
        s.cured = true;
        s.dry_s = 5.0;
        vec![FieldCell { site: Site { x: 2, y: 2, z: 2 }, faces: 1, stocks: vec![s] }]
    };
    let half = with_field(&empty, cured(0.5), vec![], config(true));
    let full = with_field(&empty, cured(1.0), vec![], config(true));
    let (h, f) = (vitals(&half, &fauna, &world), vitals(&full, &fauna, &world));
    let (h, f) = (vit(&h, T), vit(&f, T));
    assert_eq!(f.stressed_n, 1.0, "a full-cover face is one stand's worth");
    assert_eq!(h.stressed_n, 0.5 * f.stressed_n);
    assert_eq!(h.cured_n, 0.5 * f.cured_n);
    assert_eq!((h.vigour.len(), f.vigour.len()), (1, 1), "one sample per stock at any cover");
}

/// **Counts do not depend on the field's slots.** Cells sit in stable slots in insertion
/// order and only the index is in site order. The same four cells founded in two orders
/// (each founder at its own cover and base, so float sums depend on their order) read the
/// same populations and vitals, bit for bit.
#[test]
fn counts_are_the_same_whatever_order_the_cells_were_founded_in() {
    let world = plain();
    let fauna = Fauna::new(FaunaConfig::default());
    // (x, z, species, cover, share of wood_max)
    let plan = [
        (1, 1, T, 0.1, 0.3),
        (2, 1, P, 0.2, 0.7),
        (3, 1, T, 0.3, 0.9),
        (4, 2, T, 0.15, 0.55),
        (2, 3, S, 0.35, 0.65),
    ];
    let build = |order: &[usize]| {
        let mut flora = Flora::new(config(true));
        for &i in order {
            let (x, z, species, cover, share) = plan[i];
            let mut c = flora.config().clone();
            c.groundcover_founder_cover = cover;
            flora.replace_config(c).unwrap();
            let wood = flora.config().species(species).wood_max * share;
            assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "founding {i}");
        }
        flora
    };
    let a = build(&[0, 1, 2, 3, 4]);
    let b = build(&[4, 3, 2, 1, 0]);
    let slots = |f: &Flora| f.view().field.cells().iter().map(|c| c.site).collect::<Vec<_>>();
    assert_ne!(slots(&a), slots(&b), "the two fields hold their cells in different slots");
    let turf_in_slots = |f: &Flora| -> f64 {
        f.view().field.cells().iter().filter_map(|c| c.stock(T)).map(|s| s.cover).sum()
    };
    assert_ne!(
        turf_in_slots(&a).to_bits(),
        turf_in_slots(&b).to_bits(),
        "fixture: a sum taken in slot order differs between the two, so the test can see one",
    );

    let (pa, pb) = (query::populations(&a, &fauna), query::populations(&b, &fauna));
    assert_eq!(pa.plants, pb.plants);
    assert!(pop(&pa, T).cover_faces.unwrap() > 0.5, "the fixture's springturf is counted");
    let (va, vb) = (vitals(&a, &fauna, &world), vitals(&b, &fauna, &world));
    for (x, y) in va.iter().zip(&vb) {
        assert_eq!(x.species, y.species);
        assert_eq!(x.cover_faces.to_bits(), y.cover_faces.to_bits(), "{}", x.species);
        assert_eq!(x.vigour, y.vigour, "{}", x.species);
        assert_eq!(x.stressed_n.to_bits(), y.stressed_n.to_bits(), "{}", x.species);
    }
}
