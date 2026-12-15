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
    // The field's cells are saved compact (SAVE-FORMAT): built as their bytes.
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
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
    // A plant with a fungus on face 1, a plant with an understorey on face 2,
    // a fungus alone on face 3 and a plant past the end of the field.
    let as_stand = |x: u32, place: FaceLayer| Stand { id: u64::from(x) * 10 + place.index() as u64, place, ..tufts[x as usize] };
    let stands = vec![
        as_stand(1, FaceLayer::Plant),
        as_stand(1, FaceLayer::Fungus),
        as_stand(2, FaceLayer::Plant),
        as_stand(2, FaceLayer::Under),
        as_stand(3, FaceLayer::Fungus),
        Stand { site: site(4, 0), ..as_stand(0, FaceLayer::Plant) },
    ];
    let mut out = Vec::new();
    merge_into((&stands).into(), &tufts, &mut out);
    let got: Vec<(u32, FaceLayer, bool)> = out.iter().map(|s| (s.site.x, s.place, is_tuft(s.id))).collect();
    assert_eq!(
        got,
        vec![
            (0, FaceLayer::Plant, true),
            (1, FaceLayer::Plant, false),
            (1, FaceLayer::Fungus, false),
            (1, FaceLayer::Under, true),
            (2, FaceLayer::Plant, false),
            (2, FaceLayer::Under, false),
            (3, FaceLayer::Plant, true),
            (3, FaceLayer::Fungus, false),
            (4, FaceLayer::Plant, false),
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
        stands: (&[]).into(),
        ground: &[],
        ledger: Box::leak(Box::default()),
        cover: Box::leak(Box::default()),
        journal: None,
        crowns: cubarium_voxel_flora::CrownCache::none(),
        burrs: &[],
        field,
        mycelium: cubarium_voxel_flora::Mycelium::none(),
    };
    let mut tufts = Tufts::default();
    let full: &'static GroundCover =
        Box::leak(Box::new(field((0..8).map(|x| cell(site(x, 1), vec![stock(T, 1.0)])).collect())));
    let one = [tuft_of(&config, full, &full.cells()[0], None, 0, 64, 64).unwrap()];
    let off = FloraView { stands: (&one).into(), ..view(none) };
    let unchanged = tufts.view(off, 64, 64);
    assert_eq!(unchanged.stands.len(), 1);
    assert!(std::ptr::eq(&unchanged.stands[0], &one[0]), "switch off: keep the original stands");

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

// ---------------------------------------------------------------------------------------
// GC4-TESTS: the field-as-tufts contract from the brief and plan §5 (a) / D7, with
// expectations worked by hand rather than read off the implementation.
// ---------------------------------------------------------------------------------------

use crate::voxel::model::{ModelCell, ModelLibrary, PlantModel, PlantStep, Tag};
use crate::voxel::stand::{Part, Stands};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};

/// A view of `flora` with `field` in it.
fn with_field<'a>(flora: &'a cubarium_voxel_flora::Flora, field: &'a GroundCover) -> FloraView<'a> {
    FloraView { field, ..flora.view() }
}

/// The drawn tufts as `(site, species)`.
fn drawn_of(t: &Tufts) -> Vec<(Site, Species)> {
    t.drawn().iter().map(|s| (s.site, s.species)).collect()
}

/// Whether the one face `s` draws through a stateful [`Tufts`] fed a fresh one-cell field
/// at springturf cover `c` (a fresh field each call: its log is new, so every cell is read).
fn shown_at(tufts: &mut Tufts, flora: &cubarium_voxel_flora::Flora, s: Site, c: f64) -> bool {
    let f = field(vec![cell(s, vec![stock(T, c)])]);
    tufts.update(with_field(flora, &f), 64, 64);
    !tufts.drawn().is_empty()
}

/// A face whose draw sits in `lo..hi`, so cover can swing either side of it in `0..1`.
fn face_with_draw_in(lo: f64, hi: f64) -> (Site, f64) {
    (1..64)
        .flat_map(|x| (1..64).map(move |z| site(x, z)))
        .map(|s| (s, face_draw(s)))
        .find(|&(_, u)| u > lo && u < hi)
        .expect("a face with a mid-range draw")
}

/// Over many faces each species draws on about its cover's share of them, the rest bare;
/// cover 0 draws nowhere and cover 1 everywhere. Catches a stack read in the wrong order
/// or summed wrongly, a draw biased or correlated with the site (rows at several heights
/// here), and a threshold off at the ends. Tolerance: 4.5 binomial standard deviations of a
/// share over n faces, `4.5·sqrt(p(1−p)/n)` (about 0.035 at p = 0.5, n = 4096); the draw
/// is a fixed hash, so this is a bound on its bias, not a flaky sample.
#[test]
fn stacked_cover_draws_each_species_on_about_its_share_of_faces() {
    let flora = cubarium_voxel_flora::Flora::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
    let n = 64 * 64;
    let sites: Vec<Site> = (0..64).flat_map(|x| (0..64).map(move |z| Site { x, y: 2 + (x + 2 * z) % 5, z })).collect();
    let build = |covers: &[(Species, f64)]| {
        field(sites.iter().map(|&s| cell(s, covers.iter().map(|&(sp, c)| stock(sp, c)).collect())).collect())
    };
    let tol = |p: f64| 4.5 * (p * (1.0 - p) / n as f64).sqrt();

    let f = build(&[(T, 0.2), (P, 0.3)]);
    let mut tufts = Tufts::default();
    tufts.update(with_field(&flora, &f), 64, 64);
    let share = |sp: Species| tufts.drawn().iter().filter(|t| t.species == sp).count() as f64 / n as f64;
    for (sp, p) in [(T, 0.2), (P, 0.3)] {
        assert!((share(sp) - p).abs() < tol(p), "{sp:?} at cover {p}: drawn on {} of faces", share(sp));
    }
    let bare = 1.0 - tufts.drawn().len() as f64 / n as f64;
    assert!((bare - 0.5).abs() < tol(0.5), "a half-covered field is bare on {bare} of faces");

    let mut none = Tufts::default();
    let zero = build(&[(T, 0.0), (P, 0.0)]);
    none.update(with_field(&flora, &zero), 64, 64);
    assert!(none.drawn().is_empty(), "cover 0 draws no tuft");

    let mut all = Tufts::default();
    let full = build(&[(P, 1.0)]);
    all.update(with_field(&flora, &full), 64, 64);
    assert_eq!(all.drawn().len(), n, "cover 1 draws a tuft on every face");
    assert!(all.drawn().iter().all(|t| t.species == P));
}

/// Which faces draw is a function of the field alone: a fresh instance, the same instance
/// asked again, and an instance that watched the cover rise from bare (rising never meets
/// the hold) all draw the same tufts with the same ids. Catches a draw seeded by the frame,
/// the update count or the instance, and ids that change between updates (which would
/// restart every stand-keyed fade).
#[test]
fn the_drawn_tufts_are_a_function_of_the_field_not_of_instance_or_frame() {
    let flora = cubarium_voxel_flora::Flora::new(FloraConfig { step_every: 3, ..FloraConfig::default() });
    let at = |c: f64| field((0..32).flat_map(|x| (0..8).map(move |z| cell(site(x, z), vec![stock(T, c)]))).collect());
    let half = at(0.5);

    let mut a = Tufts::default();
    a.update(with_field(&flora, &half), 64, 64);
    let first: Vec<u64> = a.drawn().iter().map(|t| t.id).collect();
    assert!(!first.is_empty() && first.len() < 32 * 8, "half cover draws some faces, not all");
    for _ in 0..4 {
        a.update(with_field(&flora, &half), 64, 64);
    }
    assert_eq!(a.drawn().iter().map(|t| t.id).collect::<Vec<_>>(), first, "asked again: the same tufts, same ids");

    let mut b = Tufts::default();
    for c in [0.0, 0.1, 0.25, 0.4, 0.5] {
        b.update(with_field(&flora, &at(c)), 64, 64);
    }
    assert_eq!(drawn_of(&b), drawn_of(&a), "risen from bare: the same faces as a fresh read");
    assert_eq!(b.drawn().iter().map(|t| t.id).collect::<Vec<_>>(), first);
}

/// Hysteresis through the stateful update: cover wobbling within the hold about a drawn
/// face's draw never lets it go; falling more than [`HOLD`] past the draw does; a face that
/// went and then wobbles about its draw flips back at most once (no flicker); cover rising
/// more than the hold past the draw always shows it. Catches a missing hold (flicker each
/// wobble), a hold that never releases, and held state lost between updates.
#[test]
fn cover_wobbling_within_the_hold_never_flickers_a_tuft_and_a_larger_move_does_toggle_it() {
    let flora = cubarium_voxel_flora::Flora::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
    let (s, u) = face_with_draw_in(0.2, 0.8);
    let d = HOLD / 3.0;
    let mut tufts = Tufts::default();

    assert!(shown_at(&mut tufts, &flora, s, u + d), "cover just past the draw: drawn");
    for k in 0..20 {
        let c = if k % 2 == 0 { u - d } else { u + d };
        assert!(shown_at(&mut tufts, &flora, s, c), "wobble {k} to cover {c} (draw {u}) let the tuft go");
    }
    assert!(!shown_at(&mut tufts, &flora, s, u - HOLD - d), "cover more than the hold under the draw: gone");

    let mut flips = 0;
    let mut was = false;
    for k in 0..20 {
        let c = if k % 2 == 0 { u - d } else { u + d };
        let now = shown_at(&mut tufts, &flora, s, c);
        flips += usize::from(now != was);
        was = now;
    }
    assert!(flips <= 1, "a wobble of ±{d} about the draw flipped the tuft {flips} times");

    assert!(!shown_at(&mut tufts, &flora, s, u - HOLD - d), "and down past the hold again: gone");
    assert!(shown_at(&mut tufts, &flora, s, u + HOLD + d), "cover more than the hold over the draw: drawn");
}

fn window_field(cells: &[(u32, u32, u32, f64)]) -> GroundCover {
    field(cells.iter().map(|&(x, y, z, c)| cell(Site { x, y, z }, vec![stock(T, c)])).collect())
}

/// The 3×3 and 5×5 cover read against means worked by hand on an 8-wide, 4-deep strip:
/// `x` wraps across the seam, `z` rows off the map's depth edge are not columns (they
/// neither add cover nor count in the mean), an empty column counts zero, a neighbour one
/// terrain step up still counts, and radius 0 is the face's own cover. Catches a window that
/// clamps or drops the seam, divides by `(2r + 1)²` at the edge, repeats an edge row, or
/// reads the wrong radius.
#[test]
fn the_window_cover_is_the_hand_worked_mean_across_the_seam_and_at_the_depth_edge() {
    let (w, depth) = (8, 4);
    let y = 4;
    let eps = 1e-12;

    // r = 1 across the seam at (0, z 1): columns x 7, 0, 1 × z 0, 1, 2. In it: (7, 0) 0.9,
    // own 0.3, (1, 2) 0.6, (7, 1) one step up at 0.45. Outside: x 2 and x 6 at 1.0.
    let f = window_field(&[
        (0, y, 1, 0.3),
        (1, y, 2, 0.6),
        (2, y, 1, 1.0),
        (6, y, 1, 1.0),
        (7, y, 0, 0.9),
        (7, y + 1, 1, 0.45),
    ]);
    let got = f.cover_window(Site { x: 0, y, z: 1 }, 1, T, w, depth);
    assert!((got - (0.9 + 0.3 + 0.6 + 0.45) / 9.0).abs() < eps, "seam window: {got}");
    assert!((f.cover_window(Site { x: 0, y, z: 1 }, 0, T, w, depth) - 0.3).abs() < eps, "radius 0: own cover");
    assert_eq!(f.cover_window(Site { x: 0, y, z: 1 }, 1, P, w, depth), 0.0, "a species absent from the window");

    // r = 1 at the front edge (3, z 0): z −1 is off the map, so 6 columns. (2, 0) 0.6,
    // own 0.2, (4, 1) 0.9 → 1.7 / 6 (not 1.7 / 9, nor 2.5 / 9 with row 0 counted twice).
    let f = window_field(&[(2, y, 0, 0.6), (3, y, 0, 0.2), (4, y, 1, 0.9), (3, y, 3, 1.0)]);
    let got = f.cover_window(Site { x: 3, y, z: 0 }, 1, T, w, depth);
    assert!((got - 1.7 / 6.0).abs() < eps, "front-edge window: {got}");

    // r = 2 at the back corner (7, z 3): x 5, 6, 7, 0, 1 (wrapping) × z 1, 2, 3 (4 and 5 off
    // the map) = 15 columns. In: (0, 3) 1.0, (1, 1) 0.5, (5, 2) 0.25, own 0.25. Out: (2, 3),
    // (4, 3) and (6, 0) at 1.0.
    let f = window_field(&[
        (0, y, 3, 1.0),
        (1, y, 1, 0.5),
        (2, y, 3, 1.0),
        (4, y, 3, 1.0),
        (5, y, 2, 0.25),
        (6, y, 0, 1.0),
        (7, y, 3, 0.25),
    ]);
    let got = f.cover_window(Site { x: 7, y, z: 3 }, 2, T, w, depth);
    assert!((got - 2.0 / 15.0).abs() < eps, "5×5 corner window: {got}");
}

/// `set_radius` changes what the tufts read, on the very next update and without the field
/// changing: a face whose own cover sits under its draw but whose 3×3 mean is over it draws
/// at radius 1 and not at radius 0, and back. The sweep is made far too slow to reach it
/// (one cell an update, and the face is not first), so only a re-read on the radius change
/// can show it. Catches a radius change that keeps the tufts read at the old radius.
#[test]
fn a_new_radius_rereads_every_face_at_once() {
    let flora = cubarium_voxel_flora::Flora::new(FloraConfig { step_every: 1000, ..FloraConfig::default() });
    let (s, u) = face_with_draw_in(0.3, 0.7);
    assert!(s.x >= 1 && s.z >= 1, "the face has a full ring of neighbours in the field");
    let own = (u - 0.2).max(0.01);
    // Neighbours at 1.0: the mean is (8 + own) / 9 > u for any u < 0.7.
    let mut cells = Vec::new();
    for dx in 0..3 {
        for dz in 0..3 {
            let n = Site { x: s.x + dx - 1, y: s.y, z: s.z + dz - 1 };
            cells.push(cell(n, vec![stock(T, if n == s { own } else { 1.0 })]));
        }
    }
    let f = field(cells);
    let (w, depth) = (64, 64);
    let drawn_here = |t: &Tufts| t.drawn().iter().any(|d| d.site == s);

    let mut tufts = Tufts::default();
    tufts.update(with_field(&flora, &f), w, depth);
    assert!(!drawn_here(&tufts), "radius 0: own cover {own} under the draw {u}");
    tufts.set_radius(1);
    tufts.update(with_field(&flora, &f), w, depth);
    assert!(drawn_here(&tufts), "radius 1: the 3×3 mean {} over the draw {u}", (8.0 + own) / 9.0);
    tufts.set_radius(0);
    tufts.update(with_field(&flora, &f), w, depth);
    assert!(!drawn_here(&tufts), "back to radius 0");
}

/// A soil strip and a one-voxel springturf model (a leaf on the cell over the face).
fn tuft_world() -> (World, ModelLibrary) {
    let (w, h, d) = (16, 12, 4);
    let mut world = World::empty(Config { width: w, height: h, depth: d, ..Config::default() });
    for z in 0..d {
        for x in 0..i64::from(w) {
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
    (world, lib)
}

/// Five full-cover faces along `z` 2 at `y` 3, with `edit` applied to each face's stock.
fn row_field(edit: impl Fn(u32, &mut CoverStock)) -> GroundCover {
    field(
        (2..7)
            .map(|x| {
                let mut s = stock(T, 1.0);
                edit(x, &mut s);
                cell(Site { x, y: 3, z: 2 }, vec![s])
            })
            .collect(),
    )
}

/// The run loop's pack path for the field: the copier carries it as tufts, the mirror hands
/// them out among the stands, and a change-only stand rebuild (as the packer's) names the
/// cells to upload ([`Stands::dirty`]).
struct SnapRig {
    world: World,
    lib: ModelLibrary,
    flora: cubarium_voxel_flora::Flora,
    fauna: cubarium_voxel_fauna::Fauna,
    copier: crate::sink::gpu::voxel::snapshot::SnapshotCopier,
    mirror: crate::sink::gpu::voxel::snapshot::Mirror,
    snap: crate::sink::gpu::voxel::snapshot::PackSnapshot,
    stands: Stands,
}

impl SnapRig {
    fn new(config: FloraConfig) -> SnapRig {
        let (world, lib) = tuft_world();
        let mut stands = Stands::empty(16, 12, 4);
        stands.set_plant_turn(false);
        stands.set_incremental(true);
        SnapRig {
            world,
            lib,
            flora: cubarium_voxel_flora::Flora::new(config),
            fauna: cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default()),
            copier: crate::sink::gpu::voxel::snapshot::SnapshotCopier::new(1),
            mirror: Default::default(),
            snap: Default::default(),
            stands,
        }
    }

    /// One fill, take-in and rebuild with `f` as the field: the tufts the snapshot carried.
    fn pack(&mut self, f: &GroundCover) -> usize {
        let vw = self.world.view();
        self.copier.fill(&vw, with_field(&self.flora, f), self.fauna.view(), &mut self.snap);
        self.mirror.apply(&mut self.snap);
        let (v, fl, _) = self.mirror.views(&self.snap);
        assert!(fl.field.is_empty(), "the snapshot carries the field as tufts only");
        self.stands.rebuild_with(&v, fl, &self.lib);
        fl.stands.iter().filter(|s| is_tuft(s.id)).count()
    }

    /// The `(x, z)` columns of the cells the last rebuild dirtied.
    fn dirty_columns(&self) -> Vec<(u32, u32)> {
        let s = &self.stands;
        let mut c: Vec<(u32, u32)> = s.dirty().iter().map(|&i| s.xyz(i)).map(|(x, _, z)| (x, z)).collect();
        c.sort_unstable();
        c.dedup();
        c
    }

    /// What is drawn on the cell over face `(x, 3, 2)` of [`row_field`].
    fn leaf(&self, x: i64) -> Part {
        self.stands.at(x, 4, 2)
    }
}

#[test]
fn picking_stamped_tufts_names_the_support_and_species() {
    use crate::sink::gpu::voxel::hosted::{FreePick, free_cam::SurfaceHit};

    let mut r = SnapRig::new(FloraConfig::default());
    r.stands.track_owners();
    let f = row_field(|_, _| {});
    assert_eq!(r.pack(&f), 5);
    let named = f.sorted().next().expect("a full field cell").site;
    let id = r.stands.owner_id(i64::from(named.x), named.y + 1, named.z);
    assert!(id.is_some(), "the stamped leaf has an owner");
    let mut pick = FreePick {
        at: (0, 0),
        hit: Some(SurfaceHit {
            cell: [named.x, named.y + 1, named.z],
            face: 1, kind: 2, material: 0, depth: 1.0, plant_slot: None,
        }),
        animal: None,
        stand: id,
        cam: cubarium_gpu::wgpu_backend::render_core::CoreCamera::perspective(
            [0.0; 3], 0.0, 0.0, 45.0, 1.0,
        ),
        size: (1, 1),
        tag: 0,
    };
    assert_eq!(pick.groundcover(), Some((Site { x: 2, y: 3, z: 2 }, T)));
    pick.stand = Some(42);
    assert_eq!(pick.groundcover(), None);
}

/// **Change-only through the snapshot path**: an unchanged field dirties no cell, and one
/// face going bare dirties only its own column. Catches tufts re-stamped every fill, ids
/// that churn between fills (every tuft restamped), and a change leaking to its neighbours.
#[test]
fn a_snapshot_reuploads_only_the_cells_of_the_tufts_that_changed() {
    let mut r = SnapRig::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
    let whole = row_field(|_, _| {});
    assert_eq!(r.pack(&whole), 5, "five full faces, five tufts");
    assert!((2..7).all(|x| matches!(r.leaf(x), Part::Crown { .. })));

    assert_eq!(r.pack(&whole), 5);
    assert!(r.stands.dirty().is_empty(), "an unchanged field re-uploads nothing: {:?}", r.dirty_columns());

    let one_bare = row_field(|x, s| {
        if x == 4 {
            *s = stock(T, 0.0);
        }
    });
    assert_eq!(r.pack(&one_bare), 4);
    assert_eq!(r.dirty_columns(), vec![(4, 2)], "only the bared face's column is re-uploaded");
    assert_eq!(r.leaf(4), Part::None);
    assert!([2, 3, 5, 6].iter().all(|&x| matches!(r.leaf(x), Part::Crown { .. })), "its neighbours stay");
}

/// **A cure browns the drawn tuft on the change-only path**: the cured face's cell stays
/// stamped (a colour swap, which the style fade eases, not a leave and an arrival), takes
/// other colours, and only its column is re-uploaded. The species' cured colour is set
/// here, not taken from the defaults.
///
/// Found by GC4-TESTS (2026-10-19): `stand_delta::ModelSig` once lacked
/// `ModelInputs::cured`, so a change-only rebuild kept a crown whose only change was its
/// cure, and it never browned or regreened until something else in its signature moved.
#[test]
fn a_cured_tuft_restyles_its_own_cell_in_place_on_the_change_only_path() {
    let mut config = FloraConfig { step_every: 1, ..FloraConfig::default() };
    config.species_mut(T).cured_srgb = 0x00C0_A050;
    let mut r = SnapRig::new(config);
    assert_eq!(r.pack(&row_field(|_, _| {})), 5);
    let green = r.leaf(2);
    let green_style = r.stands.style(green);
    assert!(matches!(green, Part::Crown { .. }));

    assert_eq!(r.pack(&row_field(|x, s| s.cured = x == 2)), 5);
    assert_eq!(r.dirty_columns(), vec![(2, 2)], "only the cured face's column is re-uploaded");
    let cured = r.leaf(2);
    assert!(matches!(cured, Part::Crown { .. }), "curing keeps the tuft's cell: it browns, it does not leave");
    assert_ne!(r.stands.style(cured), green_style, "the cured tuft is drawn in other colours");

    assert_eq!(r.pack(&row_field(|_, _| {})), 5);
    assert_eq!(r.dirty_columns(), vec![(2, 2)], "waking re-uploads only that column");
    assert_eq!(r.stands.style(r.leaf(2)), green_style, "and it regreens");
}

/// **Switch off**: with no field the snapshot carries the flora's stands exactly and the
/// stands draw exactly as from the live view; with the field on, the same stand is still
/// there beside the tufts. Catches a copier that drops, reorders or duplicates stands, or
/// adds tufts, when the field is off.
#[test]
fn with_the_field_off_the_snapshot_carries_the_stands_alone_and_draws_them_as_before() {
    use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
    let (world, lib) = tuft_world();
    let fc = FloraConfig::default();
    let mut flora = cubarium_voxel_flora::Flora::new(fc.clone());
    let wood = fc.species(Species::Vaulttree).wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 9, z: 1, species: Species::Vaulttree, wood }));
    assert!(!flora.view().stands.is_empty(), "a stand to carry");
    assert!(flora.view().field.is_empty(), "the field is off");
    let fauna = cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let vw = world.view();
    let grid = |v: &cubarium_voxel::VoxelView<'_>, fl: FloraView<'_>| {
        let mut s = Stands::empty(16, 12, 4);
        s.rebuild_with(v, fl, &lib);
        let cells: Vec<(u32, Part)> = s.stamped().map(|i| (i, s.at_index(i))).collect();
        let styles: Vec<Option<crate::voxel::stand::Style>> = cells.iter().map(|&(_, p)| s.style(p)).collect();
        (cells, styles)
    };

    let mut copier = SnapshotCopier::new(1);
    let mut mirror = Mirror::default();
    let mut snap = PackSnapshot::default();
    copier.fill(&vw, flora.view(), fauna.view(), &mut snap);
    mirror.apply(&mut snap);
    let (v, fl, _) = mirror.views(&snap);
    let key = |s: &Stand| (s.id, s.site, s.species, s.place);
    assert_eq!(
        fl.stands.iter().map(key).collect::<Vec<_>>(),
        flora.view().stands.iter().map(key).collect::<Vec<_>>(),
        "field off: the stands exactly, no tufts"
    );
    let live = grid(&vw, flora.view());
    assert!(!live.0.is_empty());
    assert_eq!(grid(&v, fl), live, "field off: drawn exactly as from the live view");

    let f = row_field(|_, _| {});
    let mut copier = SnapshotCopier::new(1);
    copier.fill(&vw, with_field(&flora, &f), fauna.view(), &mut snap);
    mirror.apply(&mut snap);
    let (_, fl, _) = mirror.views(&snap);
    assert_eq!(fl.stands.iter().filter(|s| !is_tuft(s.id)).map(key).collect::<Vec<_>>(), flora.view().stands.iter().map(key).collect::<Vec<_>>());
    assert_eq!(fl.stands.iter().filter(|s| is_tuft(s.id)).count(), 5, "field on: the stand and the tufts");
}

// ---------------------------------------------------------------------------------------
// GC-READERS independent pass: a pick on a tuft names its support face and its species
// (plan GC-READERS). The pick path is the packer's (`hosted.rs`: the owner the change-only
// stand grid recorded in the hit cell, decoded by `FreePick::groundcover`); the app's packer
// tracks owners on every tier (`sink/gpu/voxel.rs` Packer::new), as this rig does.
// ---------------------------------------------------------------------------------------

/// A one-leaf model for springturf and velvetpad whose leaf sits `dx` cells along x from the
/// cell over the face: a tuft drawn partly over its neighbour's face.
fn leaning_lib(dx: i32) -> ModelLibrary {
    let leaf = Tag::Foliage(cubarium_voxel_flora::MAX_FOLIAGE_LAYERS as u8);
    let mut lib = ModelLibrary::default();
    for species in [T, P] {
        let step = PlantStep {
            height_m: 1.0,
            radius_m: 1.0,
            variants: vec![vec![ModelCell { offset: [dx, 0, 0], material: 0, tag: leaf }]],
            ..Default::default()
        };
        lib.insert_plant(species, PlantModel { steps: vec![step], ..Default::default() });
    }
    lib
}

/// What a pick of the stamped cell `cell` names as ground cover, as the hosted pick builds it.
fn picked_cover(r: &SnapRig, cell: [u32; 3]) -> Option<(Site, Species)> {
    use crate::sink::gpu::voxel::hosted::{FreePick, free_cam::SurfaceHit};
    FreePick {
        at: (0, 0),
        hit: Some(SurfaceHit { cell, face: 1, kind: 2, material: 0, depth: 1.0, plant_slot: None }),
        animal: None,
        stand: r.stands.owner_id(i64::from(cell[0]), cell[1], cell[2]),
        cam: cubarium_gpu::wgpu_backend::render_core::CoreCamera::perspective([0.0; 3], 0.0, 0.0, 45.0, 1.0),
        size: (1, 1),
        tag: 0,
    }
    .groundcover()
}

/// Covers for one face holding springturf and velvetpad, chosen from the face's own draw
/// `u` so that the stacked rule (springturf's stretch `[0, cT)`, then velvetpad's) puts `u`
/// in `want`'s stretch.
fn two_species_at(site: Site, want: Species) -> FieldCell {
    let u = face_draw(site);
    let turf = if want == T { 0.5 * (1.0 + u) } else { 0.5 * u };
    cell(site, vec![stock(T, turf), stock(P, 1.0 - turf)])
}

#[test]
fn a_picked_tuft_names_its_support_face_and_species_off_its_face_across_the_seam_and_among_two() {
    let mut r = SnapRig::new(FloraConfig::default());
    r.lib = leaning_lib(1);
    r.stands.track_owners();
    let width = 16;
    let a = Site { x: 14, y: 3, z: 2 };
    let seam = Site { x: width - 1, y: 3, z: 2 };
    let pad = Site { x: 5, y: 3, z: 2 };
    let turf = Site { x: 8, y: 3, z: 2 };
    let doomed = Site { x: 10, y: 3, z: 2 };
    let cells = |with_doomed: bool| {
        let mut c = vec![
            cell(a, vec![stock(T, 1.0)]),
            cell(seam, vec![stock(T, 1.0)]),
            two_species_at(pad, P),
            two_species_at(turf, T),
        ];
        if with_doomed {
            c.push(cell(doomed, vec![stock(T, 1.0)]));
        }
        field(c)
    };
    assert_eq!(r.pack(&cells(true)), 5, "one tuft per face");
    let over = |s: Site| [(s.x + 1) % width, s.y + 1, s.z];

    // The leaf over face 15 belongs to the tuft of face 14: the pick names 14, not 15.
    assert_eq!(picked_cover(&r, over(a)), Some((a, T)), "a leaf over the neighbour's face names its own face");
    // Face 15's leaf wraps to x = 0.
    assert_eq!(over(seam)[0], 0);
    assert_eq!(picked_cover(&r, over(seam)), Some((seam, T)), "across the wrap seam");
    // The cell over face 14 holds no leaf (14's leaned away, 13 holds no cover).
    assert_eq!(picked_cover(&r, [a.x, a.y + 1, a.z]), None, "no neighbour named for an empty cell");
    // Two species on one face: the species the face draws.
    assert_eq!(picked_cover(&r, over(pad)), Some((pad, P)));
    assert_eq!(picked_cover(&r, over(turf)), Some((turf, T)));
    assert_eq!(picked_cover(&r, over(doomed)), Some((doomed, T)));

    // The doomed cell dies; after the next pack its leaf's cell names nothing.
    r.pack(&cells(false));
    assert_eq!(picked_cover(&r, over(doomed)), None, "a gone tuft's cell names nothing");
    assert_eq!(picked_cover(&r, over(a)), Some((a, T)), "its neighbours still name themselves");
}

/// The id round-trips at the edges of its fields for every species; a plain stand id, and a
/// tuft id with no species in its low bits, name no ground cover.
#[test]
fn a_tuft_id_decodes_to_its_face_and_species_at_its_field_edges() {
    let sites = [
        Site { x: 0, y: 0, z: 0 },
        Site { x: 0xFF_FFFF, y: 0xFFFF, z: 0xFFFF },
        Site { x: 0xFF_FFFF, y: 0, z: 0 },
        Site { x: 0, y: 0xFFFF, z: 0 },
        Site { x: 0, y: 0, z: 0xFFFF },
        Site { x: 191, y: 77, z: 63 },
    ];
    for site in sites {
        for species in Species::ALL {
            assert_eq!(tuft_site_species(tuft_id(site, species)), Some((site, species)), "{site:?} {species:?}");
        }
    }
    for stand in [0u64, 1, 123_456, (1 << 62) | 7] {
        assert_eq!(tuft_site_species(stand), None, "stand id {stand}");
    }
    assert_eq!(tuft_site_species(TUFT_ID | 0x3F), None, "no species 63");
}
