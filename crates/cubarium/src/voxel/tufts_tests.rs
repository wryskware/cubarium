use super::*;
use cubarium_voxel_flora::{CoverStock, FloraConfig};

const T: Species = Species::Springturf;
const P: Species = Species::Velvetpad;

fn stock(species: Species, cover: f64) -> CoverStock {
    CoverStock {
        species,
        cover,
        wood: 0.5 * cover,
        foliage: 0.5 * cover,
        reserve: 0.0,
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

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 4, z }
}

/// A field from cells laid by hand (its fields are the flora crate's; it loads like a save).
fn field(cells: Vec<FieldCell>) -> GroundCover {
    let mut cells = cells;
    cells.sort_by_key(|c| c.site);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

fn cell(site: Site, stocks: Vec<CoverStock>) -> FieldCell {
    FieldCell { site, faces: 1, stocks }
}

#[test]
fn a_face_draws_the_species_whose_stacked_stretch_holds_its_draw() {
    let covers = [(T, 0.3), (P, 0.5)];
    assert_eq!(pick(&covers, 0.1, None, 0.0), Some(T));
    assert_eq!(pick(&covers, 0.3, None, 0.0), Some(P));
    assert_eq!(pick(&covers, 0.79, None, 0.0), Some(P));
    assert_eq!(pick(&covers, 0.8, None, 0.0), None, "past the covers' sum: bare");
    assert_eq!(pick(&[(T, 0.0), (P, 0.5)], 0.0, None, 0.0), Some(P), "a zero stretch draws nothing");
}

#[test]
fn a_held_tuft_stays_until_its_edge_moves_the_hold_past_the_draw() {
    let hold = 0.03;
    assert_eq!(pick(&[(T, 0.49)], 0.5, Some(T), hold), Some(T), "edge 0.01 short: held");
    assert_eq!(pick(&[(T, 0.46)], 0.5, Some(T), hold), None, "edge past the hold: let go");
    assert_eq!(pick(&[(T, 0.49)], 0.5, None, hold), None, "not held: no tuft");
    // Held turf whose stretch shrank under the draw keeps the face from the pad above it.
    assert_eq!(pick(&[(T, 0.49), (P, 0.4)], 0.5, Some(T), hold), Some(T));
    assert_eq!(pick(&[(T, 0.49), (P, 0.4)], 0.5, None, hold), Some(P));
}

#[test]
fn faces_draw_tufts_in_proportion_to_cover_and_more_cover_never_takes_one_away() {
    let sites: Vec<Site> = (0..64).flat_map(|x| (0..64).map(move |z| site(x, z))).collect();
    for c in [0.1, 0.5, 0.9] {
        let drawn = sites.iter().filter(|&&s| pick(&[(T, c)], face_draw(s), None, 0.0).is_some()).count();
        let share = drawn as f64 / sites.len() as f64;
        assert!((share - c).abs() < 0.03, "cover {c}: {share} of faces drawn");
    }
    for &s in &sites {
        let u = face_draw(s);
        assert!((0.0..1.0).contains(&u));
        if pick(&[(T, 0.40)], u, None, 0.0).is_some() {
            assert!(pick(&[(T, 0.41)], u, None, 0.0).is_some(), "growth never takes a tuft away");
        }
    }
}

#[test]
fn a_tuft_carries_its_stock_and_an_id_of_its_face_and_species() {
    let config = FloraConfig::default();
    let mut s = stock(T, 1.0);
    s.cured = true;
    s.moisture = 0.25;
    let f = field(vec![cell(site(3, 2), vec![s])]);
    let t = tuft_of(&config, &f, &f.cells()[0], None, 0, 64, 64).expect("full cover draws");
    assert_eq!((t.site, t.species, t.place), (site(3, 2), T, FaceLayer::Plant));
    assert!(t.cured && t.moisture == 0.25 && t.wood == s.wood && t.foliage == s.foliage);
    assert!(is_tuft(t.id) && t.id == tuft_id(site(3, 2), T));
    assert_ne!(tuft_id(site(3, 2), T), tuft_id(site(3, 2), P));
    assert_ne!(tuft_id(site(3, 2), T), tuft_id(site(2, 3), T));
}

#[test]
fn a_tuft_takes_the_plant_place_or_goes_beneath_a_stand_and_never_a_third_place() {
    let config = FloraConfig::default();
    let f = field((0..4).map(|x| cell(site(x, 0), vec![stock(T, 1.0)])).collect());
    let tufts: Vec<Stand> =
        f.cells().iter().map(|c| tuft_of(&config, &f, c, None, 0, 64, 64).expect("drawn")).collect();
    // Stand-ins for flora stands: a plant on face 1, a plant and an understorey on face 2,
    // a fungus on face 3.
    let as_stand = |x: u32, place: FaceLayer| Stand { id: u64::from(x) * 10 + place.index() as u64, place, ..tufts[x as usize] };
    let stands = vec![
        as_stand(1, FaceLayer::Plant),
        as_stand(2, FaceLayer::Plant),
        as_stand(2, FaceLayer::Under),
        as_stand(3, FaceLayer::Fungus),
    ];
    let mut out = Vec::new();
    merge_into(&stands, &tufts, &mut out);
    let got: Vec<(u32, FaceLayer, bool)> = out.iter().map(|s| (s.site.x, s.place, is_tuft(s.id))).collect();
    assert_eq!(
        got,
        vec![
            (0, FaceLayer::Plant, true),
            (1, FaceLayer::Plant, false),
            (1, FaceLayer::Under, true),
            (2, FaceLayer::Plant, false),
            (2, FaceLayer::Under, false),
            (3, FaceLayer::Plant, true),
            (3, FaceLayer::Fungus, false),
        ]
    );
}

#[test]
fn the_tufts_follow_the_field_and_an_empty_field_leaves_the_view_alone() {
    let config = FloraConfig { step_every: 1, ..FloraConfig::default() };
    let none = GroundCover::none();
    let view = |field: &'static GroundCover| FloraView {
        config: Box::leak(Box::new(config.clone())),
        tick: 0,
        stands: &[],
        ground: &[],
        ledger: Box::leak(Box::default()),
        cover: Box::leak(Box::default()),
        crowns: cubarium_voxel_flora::CrownCache::none(),
        burrs: &[],
        field,
    };
    let mut tufts = Tufts::default();
    let off = view(none);
    assert!(std::ptr::eq(tufts.view(off, 64, 64).stands, off.stands), "switch off: the stands as they are");

    let full: &'static GroundCover =
        Box::leak(Box::new(field((0..8).map(|x| cell(site(x, 1), vec![stock(T, 1.0)])).collect())));
    let v = tufts.view(view(full), 64, 64);
    assert_eq!(v.stands.len(), 8, "full cover: a tuft on every face");
    assert!(v.field.is_empty(), "the field is drawn once, as tufts");

    // The same faces bare: a re-read (another field's log) takes every tuft away.
    let bare: &'static GroundCover =
        Box::leak(Box::new(field((0..8).map(|x| cell(site(x, 1), vec![stock(T, 0.0)])).collect())));
    assert!(tufts.view(view(bare), 64, 64).stands.is_empty());
}

/// A field drawn through [`Tufts::view`] stamps each drawn tuft's model on its face as a
/// stand's would be; with the field empty the grid is the stands' alone.
#[test]
fn a_drawn_tuft_stamps_its_model_on_its_face() {
    use crate::voxel::model::{ModelCell, ModelLibrary, PlantModel, PlantStep, Tag};
    use crate::voxel::stand::{Part, Stands};
    use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};

    let mut world = World::empty(Config { width: 16, height: 12, depth: 4, ..Config::default() });
    for z in 0..4 {
        for x in 0..16 {
            for y in 0..=3 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let leaf = Tag::Foliage(cubarium_voxel_flora::MAX_FOLIAGE_LAYERS as u8);
    let mut lib = ModelLibrary::default();
    let step = PlantStep {
        height_m: 1.0,
        radius_m: 1.0,
        variants: vec![vec![ModelCell { offset: [0, 0, 0], material: 0, tag: leaf }]],
        ..Default::default()
    };
    lib.insert_plant(T, PlantModel { steps: vec![step], ..Default::default() });

    let flora = cubarium_voxel_flora::Flora::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
    let f = field(vec![cell(Site { x: 5, y: 3, z: 2 }, vec![stock(T, 1.0)])]);
    let grid = |view: FloraView<'_>| {
        let mut stands = Stands::empty(16, 12, 4);
        stands.set_plant_turn(false);
        stands.rebuild_with(&world.view(), view, &lib);
        stands
    };
    let mut tufts = Tufts::default();
    let drawn = grid(tufts.view(FloraView { field: &f, ..flora.view() }, 16, 4));
    assert!(matches!(drawn.at(5, 4, 2), Part::Crown { .. }), "the tuft's leaf on the cell over its face");
    assert_eq!(drawn.stamped().count(), 1);
    let bare = grid(tufts.view(flora.view(), 16, 4));
    assert_eq!(bare.stamped().count(), 0, "no field, nothing drawn");
}
