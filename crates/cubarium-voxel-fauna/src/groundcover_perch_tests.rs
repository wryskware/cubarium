//! **Flyers on ground-cover field cells** (GC-PERCH): the independent test pass. A field
//! cover's crown is the crown a stand of its species would have at the stock's per-face
//! size (`wood / (cover · faces)`, `foliage / (cover · faces)`) on the cell's face, so a
//! flyer lands, perches, hangs and shelters on it as on such a stand; fruit and the
//! glider's climbable crowns read stands only; a `PerchAnchor::Field` perch is lost as a
//! stand perch is, and survives a snapshot.
//!
//! Expected values come from the fixture's own arithmetic or from the pre-existing stand
//! path (a hand-built `Stand` at the per-face sizes, read through `FloraView`), never from
//! the field path under test. The covers' anatomy is set in this file (`cover_config`), so
//! no species default is assumed: a trunk under two foliage discs, crown height and radius
//! growing linearly with wood.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    CoverStock, CrownCache, FieldCell, Flora, FloraConfig, FloraView, GroundCover, Site, Species as Plant,
    SpeciesConfig, Stand, StandLayer,
};

use crate::flight::{self, CrownOwner, Shape};
use crate::{
    Animal, Command, Fauna, FaunaConfig, Founder, MobilityMode, Perch, PerchAnchor, PerchKind, Pose, Scripted,
    StartingStores,
};

const V: f64 = 0.25;
const TURF: Plant = Plant::Springturf;
const PAD: Plant = Plant::Velvetpad;
const BW: Founder = Founder::Bellwing;
/// The top of a plain column's support face `y = 2`.
const SURFACE: f64 = 0.75;
/// A perched body sits on its perch within this, metres.
const ON: f64 = 0.02;

// ------------------------------------------------------------------ fixtures

/// The field switch as given; founders fill half a face; springturf and velvetpad a trunk
/// `[0, 0.5]` under a wide foliage disc `[0.5, 0.75]` (radius 1 × crown) and a narrower one
/// `[0.75, 1]` (0.6 × crown), each half the foliage cap; crown height `1 → 2 m` and radius
/// `0.25 → 0.75 m` over `wood / wood_max`; no refuge, no defence, no curing, no seed.
fn cover_config(field: bool) -> FloraConfig {
    let mut c = FloraConfig {
        groundcover_field: field,
        voxel_m: V,
        groundcover_founder_cover: 0.5,
        ..FloraConfig::default()
    };
    for s in [TURF, PAD] {
        let sc = c.species_mut(s);
        sc.crown_height_m = [1.0, 2.0];
        sc.crown_radius_m = [0.25, 0.75];
        sc.profile = SpeciesConfig::one_stage(vec![
            SpeciesConfig::trunk_layer([0.0, 0.5], 0.1, 0.5),
            SpeciesConfig::foliage_layer([0.5, 0.75], 1.0, 0.5, 0.3),
            SpeciesConfig::foliage_layer([0.75, 1.0], 0.6, 0.5, 0.3),
        ]);
        sc.graze_refuge = 0.0;
        sc.defence_per_bite = 0.0;
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
    }
    c
}

/// A flat plain `width × 20 × depth`, soil at `y = 1..=2` (support face `y = 2`).
fn plain(width: u32, depth: u32) -> World {
    let mut w = World::empty(VoxelConfig { width, height: 20, depth, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn centre(x: u32, z: u32) -> (f64, f64) {
    ((f64::from(x) + 0.5) * V, (f64::from(z) + 0.5) * V)
}

/// A stock of `species` filling `cover` of a cell of `faces` faces, at per-face base
/// `wood_pf` and per-face foliage `fill · alpha · wood_pf` (cell totals stored, as the field
/// keeps them).
fn stock(config: &FloraConfig, species: Plant, cover: f64, faces: u32, wood_pf: f64, fill: f64) -> CoverStock {
    let a = cover * f64::from(faces);
    let alpha = config.species(species).alpha;
    CoverStock {
        species,
        cover,
        wood: wood_pf * a,
        foliage: fill * alpha * wood_pf * a,
        reserve: 0.0,
        mineral: 0.0,
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        parcel: 0.0,
    }
}

/// A field holding exactly `cells` (sorted by site, stocks by species, as the field keeps
/// them), built through its serialized form: the field's cell list is crate-private (and
/// saved compact, as its positional bytes: SAVE-FORMAT).
fn field_of(mut cells: Vec<FieldCell>) -> GroundCover {
    cells.sort_by_key(|c| c.site);
    for c in &mut cells {
        c.stocks.sort_by_key(|s| s.species);
    }
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("fixture: a field")
}

/// A stand of `species` on `site` at per-face base `wood` and foliage `foliage`, binned as
/// the flora bins a stand: the pre-existing reference a cover's crown must equal. Every
/// other field is a seeded stand's, copied.
fn stand_like(template: &Stand, config: &FloraConfig, species: Plant, site: Site, wood: f64, foliage: f64) -> Stand {
    let mut st = *template;
    st.site = site;
    st.species = species;
    st.wood = wood;
    st.foliage = foliage;
    st.bin_layers(config);
    st
}

/// A seeded springturf stand with the switch off: the template [`stand_like`] copies.
fn template(config: &FloraConfig) -> Stand {
    let mut off = config.clone();
    off.groundcover_field = false;
    let world = plain(8, 4);
    let mut flora = Flora::new(off);
    let wood = flora.config().species(TURF).wood_max * 0.5;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 2, z: 2, species: TURF, wood }));
    *flora.view().stands.first().expect("fixture: a template stand")
}

/// The foliage layers of `st`, bottom-up, read through the stand path.
fn stand_foliage(config: &FloraConfig, st: &Stand) -> Vec<StandLayer> {
    cubarium_voxel_flora::layers_of(config, st, V)
        .into_iter()
        .filter(|l| l.foliage_index.is_some())
        .collect()
}

fn bellwing_shape(fauna: &Fauna, a: &Animal) -> Shape {
    let phys = fauna.config().founder(BW);
    Shape::of(phys, &phys.flight.expect("a flyer"), a.body)
}

fn band_max(fauna: &Fauna) -> f64 {
    fauna.config().founder(BW).flight.expect("a flyer").band_max_m
}

fn aloft(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(
        fauna.apply(
            world,
            Command::IntroduceAloft {
                pose: Pose { x, z, heading_rad: 0.0, y_m },
                founder: BW,
                stores: StartingStores::FULL,
            },
        ),
        "fixture: a bellwing at ({x}, {y_m}, {z})"
    );
    fauna.view().ledger.births - 1
}

fn lift(fauna: &mut Fauna, id: u64, lift: f64) {
    assert!(fauna.set_controller(
        id,
        Box::new(Scripted::new(vec![crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]).lifting(lift)),
    ));
}

fn animal(fauna: &Fauna, id: u64) -> Animal {
    *fauna.view().animal(id).expect("the body is alive")
}

/// Step until `done` or `cap` ticks (bounded); the ticks taken.
fn until(fauna: &mut Fauna, world: &World, flora: &mut Flora, cap: usize, done: impl Fn(&Fauna) -> bool) -> usize {
    let mut n = 0;
    while !done(fauna) && n < cap {
        fauna.step(world, flora);
        n += 1;
    }
    n
}

/// A springturf cover founded on `(8, 4)` at per-face base `wood_frac · wood_max` with the
/// switch on, or the same seed as a stand with it off.
fn turf_on_8_4(field: bool, wood_frac: f64) -> (World, Flora, Site) {
    let world = plain(16, 8);
    let mut flora = Flora::new(cover_config(field));
    let wood = flora.config().species(TURF).wood_max * wood_frac;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 8, z: 4, species: TURF, wood }));
    let fv = flora.view();
    if field {
        assert!(fv.stands.is_empty() && fv.field.cell_at(site(8, 4)).is_some(), "fixture: a field cell, no stand");
    } else {
        assert!(fv.field.is_empty() && fv.stand_at(site(8, 4)).is_some(), "fixture: a stand, no field");
    }
    (world, flora, site(8, 4))
}

// ------------------------------------------------------------------ 1. the cover's crown

/// **A field cover's crown entries are a stand's of the same species at the per-face sizes,
/// on the same face, wrap and edges included.** Four hand-built cells on a 12 × 6 strip: one
/// on `(0, 0)` (x wraps, z edge) of two faces at cover 0.4; one on `(11, 5)` of three faces at
/// cover 0.3 whose foliage fills only its lower disc; one holding springturf and velvetpad;
/// one whose stock holds no foliage. At every column, the cover entries owned by each
/// `(cell, species)` equal, layer for layer, what a stand at `wood / (cover · faces)` and
/// `foliage / (cover · faces)` on that cell's face gives; and nothing else appears. The
/// wrapped corner's wide disc is also checked by hand: its radius is the fixture's
/// `(0.25 + 0.6 · 0.5) m = 2.2` cells, so it covers exactly the wrapped columns within 2.2.
///
/// Catches: the per-face division dropping `faces` or `cover` (a crown 1.25-3.3× the
/// wood); a disc that does not wrap in x or that runs off the z edge; a stock with no
/// foliage, or a disc holding none, still read; a cover read under another cell's owner.
#[test]
fn a_covers_crown_is_a_stand_of_its_species_at_the_per_face_size() {
    let config = cover_config(true);
    let world = plain(12, 6);
    let view = world.view();
    let (w, d) = (12i64, 6u32);
    let (tw, pw) = (config.species(TURF).wood_max, config.species(PAD).wood_max);
    let cells = vec![
        FieldCell { site: site(0, 0), faces: 2, stocks: vec![stock(&config, TURF, 0.4, 2, 0.6 * tw, 1.0)] },
        FieldCell { site: site(11, 5), faces: 3, stocks: vec![stock(&config, TURF, 0.3, 3, 0.9 * tw, 0.3)] },
        FieldCell {
            site: site(6, 3),
            faces: 1,
            stocks: vec![stock(&config, TURF, 0.5, 1, 0.4 * tw, 1.0), stock(&config, PAD, 0.4, 1, 0.7 * pw, 1.0)],
        },
        FieldCell { site: site(3, 2), faces: 1, stocks: vec![stock(&config, TURF, 0.5, 1, 0.5 * tw, 0.0)] },
    ];
    let field = field_of(cells.clone());
    let flora = Flora::new(config.clone());
    let base = flora.view();
    let fv = FloraView { field: &field, stands: (&[]).into(), crowns: CrownCache::none(), config: &config, ..base };
    let tpl = template(&config);

    // The partial stock fills only its lower disc: its upper disc must never be read.
    let partial = &cells[1].stocks[0];
    let per = |x: f64| x / (partial.cover * 3.0);
    let pst = stand_like(&tpl, &config, TURF, cells[1].site, per(partial.wood), per(partial.foliage));
    let pl = stand_foliage(&config, &pst);
    assert!(pl.len() == 2 && pl[0].stock > 0.0 && pl[1].stock == 0.0, "fixture: only the lower disc holds foliage");

    let mut owners = 0;
    let mut entries = 0usize;
    for cell in &cells {
        for s in &cell.stocks {
            let a = s.cover * f64::from(cell.faces);
            let st = stand_like(&tpl, &config, s.species, cell.site, s.wood / a, s.foliage / a);
            let stands = [st];
            let sv = FloraView { field: GroundCover::none(), stands: (&stands).into(), crowns: CrownCache::none(), config: &config, ..base };
            let owner = CrownOwner::Field { site: cell.site, species: s.species };
            for cz in 0..d {
                for cx in 0..w {
                    let got: Vec<StandLayer> = flight::crown_layers_at(&view, &fv, cx, cz)
                        .into_iter()
                        .filter(|(o, _)| *o == owner)
                        .map(|(_, l)| l)
                        .collect();
                    let want: Vec<StandLayer> =
                        flight::crown_layers_at(&view, &sv, cx, cz).into_iter().map(|(_, l)| l).collect();
                    assert_eq!(got, want, "{owner:?} at column ({cx}, {cz})");
                    entries += want.len();
                }
            }
            owners += 1;
        }
    }
    assert_eq!(owners, 5);
    // Nothing but those owners: the totals match column by column.
    let mut total = 0usize;
    for cz in 0..d {
        for cx in 0..w {
            let all = flight::crown_layers_at(&view, &fv, cx, cz);
            assert!(all.iter().all(|(o, _)| matches!(o, CrownOwner::Field { .. })), "only field owners at ({cx}, {cz})");
            assert!(
                all.iter().all(|(o, _)| *o != CrownOwner::Field { site: site(3, 2), species: TURF }),
                "a stock with no foliage is never read"
            );
            total += all.len();
        }
    }
    assert_eq!(total, entries, "no entries beyond the stands' own");
    assert!(entries > 20, "fixture: the crowns cover columns ({entries})");

    // The wrapped corner's wide disc, by hand: radius 2.2 cells about (0, 0).
    let corner = CrownOwner::Field { site: site(0, 0), species: TURF };
    for cz in 0..d {
        for cx in 0..w {
            let dx = cx.min(w - cx);
            let dz = i64::from(cz);
            let want = ((dx * dx + dz * dz) as f64) <= 2.2 * 2.2;
            let got = flight::crown_layers_at(&view, &fv, cx, cz)
                .iter()
                .any(|(o, l)| *o == corner && l.foliage_index == Some(0));
            assert_eq!(got, want, "the corner's wide disc at ({cx}, {cz})");
        }
    }
}

// ------------------------------------------------------------------ 2 + 7. landing

/// **A flyer descending onto a field cover lands on its top as `PerchAnchor::Field`; with the
/// switch off the same seed is a stand and the landing is the stand's, at the same height.**
/// A springturf founded on `(8, 4)` at half its wood max; a bellwing 0.3 m over the crown top
/// (the top of the stand's highest foliage disc, read off the switch-off stand) descends at
/// full down-lift. On: perched on the top, anchored `Field { (8,2,4), springturf, 1 }` (its
/// upper disc), and it holds there 20 ticks. Off: anchored `Stand { (8,2,4), 1 }` at that
/// height, and only stand owners are read.
///
/// Catches: a cover's top not landed on (the flyer falls through to the ground); the anchor
/// filed as a stand's (the perch then never holds); a perch that does not hold at the height
/// it landed (a per-face mismatch between the landing and the hold); the switch off reading
/// a field.
#[test]
fn a_flyer_lands_on_a_covers_top_as_on_a_stand_of_it() {
    let (world, off, s) = turf_on_8_4(false, 0.5);
    let top = {
        let l = off.view().layers_at(s).filter(|l| l.foliage_index.is_some()).max_by_key(|l| l.cell).expect("a crown");
        assert_eq!(l.foliage_index, Some(1), "fixture: the top disc is the second");
        (l.cell + 1) as f64 * V
    };
    assert!(top > SURFACE + 0.5, "fixture: the crown top {top} is well off the ground");
    let (x, z) = centre(8, 4);
    for field in [true, false] {
        let (world, mut flora, s) = turf_on_8_4(field, 0.5);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let id = aloft(&mut fauna, &world, x, z, top + 0.3);
        lift(&mut fauna, id, -1.0);
        let n = until(&mut fauna, &world, &mut flora, 200, |f| animal(f, id).mobility.mode == MobilityMode::Perched);
        let a = animal(&fauna, id);
        assert_eq!(a.mobility.mode, MobilityMode::Perched, "field {field}: landed in {n} ticks");
        let want = if field {
            PerchAnchor::Field { site: s, species: TURF, layer: 1 }
        } else {
            PerchAnchor::Stand { site: s, layer: 1 }
        };
        assert_eq!(a.mobility.perch, Some(Perch { kind: PerchKind::CrownTop, anchor: want }), "field {field}");
        assert!((a.pose.y_m - top).abs() <= ON, "field {field}: on the top {top}, at {}", a.pose.y_m);
        lift(&mut fauna, id, 0.0);
        for _ in 0..20 {
            fauna.step(&world, &mut flora);
        }
        let b = animal(&fauna, id);
        assert_eq!(b.mobility.mode, MobilityMode::Perched, "field {field}: it holds the perch");
        assert_eq!(b.mobility.perch, a.mobility.perch, "field {field}: on the same perch");
        if !field {
            let view = world.view();
            let fv = flora.view();
            let owners = flight::crown_layers_at(&view, &fv, 8, 4);
            assert!(!owners.is_empty() && owners.iter().all(|(o, _)| matches!(*o, CrownOwner::Stand(at, _) if at == s)), "off: stands only");
        }
    }
    let _ = world;
}

/// **A flyer rising under a field cover hangs from its lower disc's underside.** The cover of
/// [`a_flyer_lands_on_a_covers_top_as_on_a_stand_of_it`]; a bellwing on column `(9, 4)` (inside
/// both discs, off the trunk) 0.3 m over the ground rises at full lift: perched `Underside`,
/// anchored `Field { (8,2,4), springturf, 0 }`, its top at the disc's bottom.
///
/// Catches: the underside read skipping field covers (it rises through to the ceiling); the
/// lower disc's index or owner mislabelled.
#[test]
fn a_flyer_rising_under_a_cover_hangs_from_its_underside() {
    let (world, mut flora, s) = turf_on_8_4(true, 0.5);
    let tpl = template(flora.config());
    let cell = flora.view().field.cell_at(s).expect("the cell").clone();
    let st = &cell.stocks[0];
    let a = st.cover * f64::from(cell.faces);
    let lowest = stand_foliage(flora.config(), &stand_like(&tpl, flora.config(), TURF, s, st.wood / a, st.foliage / a))[0];
    let underside = lowest.cell as f64 * V;
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = centre(9, 4);
    let id = aloft(&mut fauna, &world, x, z, SURFACE + 0.3);
    let h = bellwing_shape(&fauna, &animal(&fauna, id)).h;
    assert!(SURFACE + 0.3 + h < underside - 0.2, "fixture: it starts well under the disc at {underside}");
    lift(&mut fauna, id, 1.0);
    let n = until(&mut fauna, &world, &mut flora, 200, |f| animal(f, id).mobility.mode == MobilityMode::Perched);
    let b = animal(&fauna, id);
    assert_eq!(b.mobility.mode, MobilityMode::Perched, "hung up in {n} ticks");
    assert_eq!(
        b.mobility.perch,
        Some(Perch { kind: PerchKind::Underside, anchor: PerchAnchor::Field { site: s, species: TURF, layer: 0 } })
    );
    let h = bellwing_shape(&fauna, &b).h;
    assert!((b.pose.y_m + h - underside).abs() <= ON, "its top at the underside {underside}: {}", b.pose.y_m + h);
}

// ------------------------------------------------------------------ 3. losing the perch

/// **A field perch holds exactly while its cell, its species' stock, foliage and layer stock
/// remain at the height it was taken.** `perch_holds` on a bellwing perched on springturf's
/// upper disc on `(8, 2, 4)` (per-face base half its max, full foliage), against hand-built
/// fields. Holds: as built; the same per-face sizes kept as two faces at cover 0.25; growth
/// too small to move the disc's cell. Lost: foliage 0; the cell holding only velvetpad of
/// identical anatomy and size (the same layer index at the same height, another species);
/// springturf on another cell only; no cell; foliage filling only the lower disc (the upper
/// holds none, while a perch on the lower disc's top still holds); growth to full wood
/// (the disc's cell rises). An underside perch on the lower disc is lost with growth too.
///
/// Catches: the lookup ignoring the anchor's species or site; the foliage or layer-stock
/// gate dropped; the per-face division missing from the hold (a perch lost on a two-face
/// cell); a height test that ignores growth.
#[test]
fn a_field_perch_holds_only_while_its_cell_stock_layer_and_height_remain() {
    let config = cover_config(true);
    let world = plain(16, 8);
    let view = world.view();
    let flora = Flora::new(config.clone());
    let base = flora.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = centre(8, 4);
    let id = aloft(&mut fauna, &world, x, z, SURFACE + 2.0);
    let a0 = animal(&fauna, id);
    let shape = bellwing_shape(&fauna, &a0);
    let tw = config.species(TURF).wood_max;
    let alpha = config.species(TURF).alpha;
    let s = site(8, 4);
    let tpl = template(&config);
    let layers_at = |wood_pf: f64, fill: f64| stand_foliage(&config, &stand_like(&tpl, &config, TURF, s, wood_pf, fill * alpha * wood_pf));
    let full = layers_at(0.5 * tw, 1.0);
    let top1 = (full[1].cell + 1) as f64 * V;
    let top0 = (full[0].cell + 1) as f64 * V;
    let under0 = full[0].cell as f64 * V - shape.h;
    assert_eq!(layers_at(0.505 * tw, 1.0)[1].cell, full[1].cell, "fixture: slight growth keeps the cell");
    assert_eq!(layers_at(0.505 * tw, 1.0)[0].cell, full[0].cell, "fixture: slight growth keeps the cell");
    assert!(layers_at(tw, 1.0)[1].cell > full[1].cell, "fixture: full growth raises the top disc");
    assert!(layers_at(tw, 1.0)[0].cell > full[0].cell, "fixture: full growth raises the lower disc");

    let holds = |cells: Vec<FieldCell>, kind: PerchKind, layer: u8, y: f64| {
        let field = field_of(cells);
        let fv = FloraView { field: &field, stands: (&[]).into(), crowns: CrownCache::none(), config: &config, ..base };
        let mut a = a0;
        a.mobility.mode = MobilityMode::Perched;
        a.mobility.perch = Some(Perch { kind, anchor: PerchAnchor::Field { site: s, species: TURF, layer } });
        a.pose.y_m = y;
        flight::perch_holds(&view, &fv, &a, shape, 0.0)
    };
    let one = |sp: Plant, cover: f64, faces: u32, wood_pf: f64, fill: f64| FieldCell {
        site: s,
        faces,
        stocks: vec![stock(&config, sp, cover, faces, wood_pf, fill)],
    };
    let top = PerchKind::CrownTop;

    assert!(holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 1.0)], top, 1, top1), "as built");
    assert!(holds(vec![one(TURF, 0.25, 2, 0.5 * tw, 1.0)], top, 1, top1), "the same per-face sizes on two faces");
    assert!(holds(vec![one(TURF, 0.5, 1, 0.505 * tw, 1.0)], top, 1, top1), "growth inside the cell");
    assert!(!holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 1.0)], top, 1, top1 + 0.5 * V), "off the top");

    assert!(!holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 0.0)], top, 1, top1), "foliage 0");
    // Velvetpad has the same anatomy here; at the same per-face size its upper disc is at the
    // same cell: only the species tells it from the anchor's.
    let pad_wood = 0.5 * config.species(PAD).wood_max;
    let pad = stand_foliage(&config, &stand_like(&tpl, &config, PAD, s, pad_wood, config.species(PAD).alpha * pad_wood));
    assert_eq!(pad[1].cell, full[1].cell, "fixture: velvetpad's upper disc at the same cell");
    assert!(!holds(vec![one(PAD, 0.5, 1, pad_wood, 1.0)], top, 1, top1), "only another species on the cell");
    let mut elsewhere = one(TURF, 0.5, 1, 0.5 * tw, 1.0);
    elsewhere.site = site(9, 4);
    assert!(!holds(vec![elsewhere], top, 1, top1), "springturf on another cell only");
    assert!(!holds(vec![], top, 1, top1), "no cell");

    let low = layers_at(0.5 * tw, 0.3);
    assert!(low[0].stock > 0.0 && low[1].stock == 0.0, "fixture: 0.3 of the cap fills only the lower disc");
    assert!(!holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 0.3)], top, 1, top1), "the upper disc holds no foliage");
    assert!(holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 0.3)], top, 0, top0), "the lower disc's top still holds");

    assert!(!holds(vec![one(TURF, 0.5, 1, tw, 1.0)], top, 1, top1), "growth moved the top off the body");
    assert!(holds(vec![one(TURF, 0.5, 1, 0.5 * tw, 1.0)], PerchKind::Underside, 0, under0), "an underside as built");
    assert!(!holds(vec![one(TURF, 0.5, 1, tw, 1.0)], PerchKind::Underside, 0, under0), "growth moved the underside");
}

/// **A flyer perched on a cover leaves when the cover is grazed bare or the cell is
/// cleared.** It lands as in [`a_flyer_lands_on_a_covers_top_as_on_a_stand_of_it`]; then the
/// cover's foliage is bitten off whole (`Flora::take_field_foliage`, no refuge), or the face
/// is cleared (`Clear`): within 5 ticks it is flying.
///
/// Catches: a field perch never re-checked (a flyer left sitting on air).
#[test]
fn a_flyer_leaves_a_cover_grazed_bare_or_cleared() {
    let (_, off, s) = turf_on_8_4(false, 0.5);
    let top = (off.view().layers_at(s).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown") + 1)
        as f64
        * V;
    let (x, z) = centre(8, 4);
    for clear in [false, true] {
        let (world, mut flora, s) = turf_on_8_4(true, 0.5);
        let mut fauna = Fauna::new(FaunaConfig::default());
        let id = aloft(&mut fauna, &world, x, z, top + 0.3);
        lift(&mut fauna, id, -1.0);
        until(&mut fauna, &world, &mut flora, 200, |f| animal(f, id).mobility.mode == MobilityMode::Perched);
        assert!(
            matches!(animal(&fauna, id).mobility.perch.map(|p| p.anchor), Some(PerchAnchor::Field { .. })),
            "fixture: perched on the cover"
        );
        lift(&mut fauna, id, 0.0);
        if clear {
            assert!(flora.apply(&world, cubarium_voxel_flora::Command::Clear { x: 8, z: 4 }), "fixture: cleared");
            assert!(flora.view().field.cell_at(s).is_none(), "fixture: the cell is gone");
        } else {
            assert!(flora.take_field_foliage(s, TURF, 1e9, &(i64::MIN..=i64::MAX)).is_some(), "fixture: bitten");
            let left = flora.view().field.cell_at(s).and_then(|c| c.stock(TURF)).map_or(0.0, |st| st.foliage);
            assert!(left <= 1e-12, "fixture: bare ({left})");
        }
        let n = until(&mut fauna, &world, &mut flora, 5, |f| animal(f, id).mobility.mode == MobilityMode::Fly);
        assert_eq!(animal(&fauna, id).mobility.mode, MobilityMode::Fly, "clear {clear}: it left ({n} ticks)");
    }
}

// ------------------------------------------------------------------ 4. shelter

/// **Under a cover a flyer is sheltered and has cover overhead; inside its disc it is inside
/// foliage.** The cover of the landing test; a bellwing on column `(9, 4)` 0.3 m over the
/// ground: `flyer_sheltered` and `cover_overhead` read true, and false with the field taken
/// away or on column `(13, 4)`, off every disc. A body whose middle is in the lower disc's
/// cell is `inside_foliage` there, and not with the field taken away.
///
/// Catches: the shelter, overhead or inside-foliage reads skipping field covers.
#[test]
fn under_a_cover_a_flyer_is_sheltered_and_inside_its_disc_is_inside_foliage() {
    let (world, flora, s) = turf_on_8_4(true, 0.5);
    let view = world.view();
    let fv = flora.view();
    let bare = FloraView { field: GroundCover::none(), ..fv };
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = centre(9, 4);
    let id = aloft(&mut fauna, &world, x, z, SURFACE + 0.3);
    let a = animal(&fauna, id);
    let shape = bellwing_shape(&fauna, &a);
    let band = band_max(&fauna);
    let (far_x, _) = centre(13, 4);
    let far = aloft(&mut fauna, &world, far_x, z, SURFACE + 0.3);
    let b = animal(&fauna, far);

    assert!(flight::flyer_sheltered(&view, &fv, &a, band), "under the cover: sheltered");
    assert!(!flight::flyer_sheltered(&view, &bare, &a, band), "no field: open sky");
    assert!(!flight::flyer_sheltered(&view, &fv, &b, band), "off the discs: open sky");
    assert!(flight::cover_overhead(&view, &fv, shape, band, &a.pose), "under the cover: overhead");
    assert!(!flight::cover_overhead(&view, &bare, shape, band, &a.pose), "no field: nothing overhead");
    assert!(!flight::cover_overhead(&view, &fv, shape, band, &b.pose), "off the discs: nothing overhead");

    let tpl = template(flora.config());
    let cell = fv.field.cell_at(s).expect("the cell");
    let st = &cell.stocks[0];
    let ar = st.cover * f64::from(cell.faces);
    let lowest = stand_foliage(flora.config(), &stand_like(&tpl, flora.config(), TURF, s, st.wood / ar, st.foliage / ar))[0];
    // The middle of the body at the middle of the disc's cell.
    let base = (lowest.cell as f64 + 0.5) * V - 0.5 * shape.h;
    assert!(flight::inside_foliage(&view, &fv, shape, x, z, base), "inside the lower disc");
    assert!(!flight::inside_foliage(&view, &bare, shape, x, z, base), "no field: open air");
    assert!(!flight::inside_foliage(&view, &fv, shape, far_x, z, base), "off the discs: open air");
}

// ------------------------------------------------------------------ 5. stand-only reads

/// **Fruit is read off stands only.** A hand-built view: a lanternberry hanging fruit on
/// `(6, 2, 3)` at a small wood, and a field cell on the same face whose springturf crown is
/// wider. A ray cell in a disc only the cover reaches holds no fruit; a cell in the
/// lanternberry's own crown does (the control).
///
/// Catches: a cover's owner taken for the stand on its face (fruit read off a grass disc).
#[test]
fn fruit_is_read_off_stands_only_never_off_a_cover_on_the_same_face() {
    let config = cover_config(true);
    let world = plain(12, 8);
    let view = world.view();
    let s = site(6, 3);
    let mut off = config.clone();
    off.groundcover_field = false;
    let mut seeded = Flora::new(off);
    let lw = 0.2 * seeded.config().species(Plant::Lanternberry).wood_max;
    assert!(seeded.apply(&world, cubarium_voxel_flora::Command::Seed { x: 6, z: 3, species: Plant::Lanternberry, wood: lw }));
    let mut berry = *seeded.view().stand_at(s).expect("fixture: the lanternberry");
    berry.fruit = 1.0;
    let stands = [berry];
    let field = field_of(vec![FieldCell {
        site: s,
        faces: 1,
        stocks: vec![stock(&config, TURF, 0.5, 1, config.species(TURF).wood_max, 1.0)],
    }]);
    let base = seeded.view();
    let fv = FloraView { field: &field, stands: (&stands).into(), crowns: CrownCache::none(), config: &config, ..base };

    let mut cover_only = None;
    let mut stand_cell = None;
    for cz in 0..8u32 {
        for cx in 0..12i64 {
            let all = flight::crown_layers_at(&view, &fv, cx, cz);
            for (o, l) in &all {
                let shared = all.iter().any(|(p, m)| matches!(p, CrownOwner::Stand(..)) && m.cell == l.cell);
                match o {
                    CrownOwner::Field { .. } if !shared => cover_only = cover_only.or(Some((cx, l.cell, cz))),
                    CrownOwner::Stand(..) => stand_cell = stand_cell.or(Some((cx, l.cell, cz))),
                    _ => {}
                }
            }
        }
    }
    let (fx, fy, fz) = cover_only.expect("fixture: a disc cell only the cover reaches");
    let (sx, sy, sz) = stand_cell.expect("fixture: the lanternberry's crown cell");
    let hit = |x: i64, y: i64, z: u32| {
        let cell = view.config.index(x, y as u32, z);
        flight::fruit_at_hit(&view, &fv, cell, false, (0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 0.0)
    };
    assert!(hit(sx, sy, sz), "the control: the lanternberry's crown holds fruit");
    assert!(!hit(fx, fy, fz), "a grass disc holds no fruit");
}

/// **A glider's climbable crowns are stands only.** A seedporter put down with its base
/// exactly on a field cover's crown top glides (no perch); put down on the top of a climbable
/// stand rooted on the same face, it perches there (the control). The lanternberry's crown
/// and the cover's top are at different heights.
///
/// Catches: a cover's owner taken for the stand on its face in the glider's rest read.
#[test]
fn a_glider_never_rests_on_a_cover_only_on_a_stand() {
    let world = plain(16, 8);
    let s = site(8, 4);
    let mut config = cover_config(true);
    config.species_mut(TURF).crown_height_m = [2.5, 3.0];
    let mut flora = Flora::new(config);
    let lw = flora.config().species(Plant::Lanternberry).wood_max;
    let tw = flora.config().species(TURF).wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 8, z: 4, species: TURF, wood: tw }));
    assert!(
        flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 8, z: 4, species: Plant::Lanternberry, wood: lw }),
        "fixture: a lanternberry beside the cover"
    );
    let fv = flora.view();
    assert!(fv.stand_at(s).is_some() && fv.field.cell_at(s).is_some(), "fixture: a stand and a cover on one face");
    let view = world.view();
    let all = flight::crown_layers_at(&view, &fv, 8, 4);
    let top_of = |stand: bool| {
        all.iter()
            .filter(|(o, _)| matches!(o, CrownOwner::Stand(..)) == stand)
            .map(|(_, l)| (l.cell + 1) as f64 * V)
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let (cover_top, stand_top) = (top_of(false), top_of(true));
    assert!(cover_top.is_finite() && stand_top.is_finite(), "fixture: both crowns over the column");
    assert!(cover_top > stand_top + V, "fixture: the cover's top {cover_top} over the stand's {stand_top}");
    let mut fc = FaunaConfig::default();
    let sp = &mut fc.founders[Founder::Seedporter.index()];
    sp.glider.as_mut().expect("a glider").climb_min_stand_m = 0.0;
    let (x, z) = centre(8, 4);
    for (y, rests) in [(cover_top, false), (stand_top, true)] {
        let mut fauna = Fauna::new(fc.clone());
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft {
                pose: Pose { x, z, heading_rad: 0.0, y_m: y },
                founder: Founder::Seedporter,
                stores: StartingStores::FULL,
            },
        ));
        let id = fauna.view().ledger.births - 1;
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))));
        fauna.step(&world, &mut flora);
        let a = animal(&fauna, id);
        if rests {
            assert_eq!(a.mobility.mode, MobilityMode::Perched, "the control: on the lanternberry's top");
            assert!(matches!(a.mobility.perch.map(|p| p.anchor), Some(PerchAnchor::Stand { site, .. }) if site == s));
        } else {
            assert_ne!(a.mobility.mode, MobilityMode::Perched, "no rest on the cover's top {cover_top}");
        }
    }
}

// ------------------------------------------------------------------ 6. snapshot

/// **A fauna snapshot holding a field perch round-trips; a save tagged schema 91 is refused.**
/// The bellwing of the landing test, perched on the cover: the layer read back holds the
/// same bodies, the `Field` perch included. The same bytes with their leading schema tag
/// set to 91 (the layout before `PerchAnchor::Field`) do not load.
///
/// Catches: `PerchAnchor::Field` not serialized whole (site, species or layer lost); the
/// schema not bumped past 91.
#[test]
fn a_field_perch_survives_a_snapshot_and_a_schema_91_save_is_refused() {
    let (_, off, s) = turf_on_8_4(false, 0.5);
    let top = (off.view().layers_at(s).filter(|l| l.foliage_index.is_some()).map(|l| l.cell).max().expect("a crown") + 1)
        as f64
        * V;
    let (world, mut flora, s) = turf_on_8_4(true, 0.5);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (x, z) = centre(8, 4);
    let id = aloft(&mut fauna, &world, x, z, top + 0.3);
    lift(&mut fauna, id, -1.0);
    until(&mut fauna, &world, &mut flora, 200, |f| animal(f, id).mobility.mode == MobilityMode::Perched);
    let want = Some(Perch { kind: PerchKind::CrownTop, anchor: PerchAnchor::Field { site: s, species: TURF, layer: 1 } });
    assert_eq!(animal(&fauna, id).mobility.perch, want, "fixture: perched on the cover");

    let bytes = fauna.save();
    let back = Fauna::load(&bytes).expect("the layer round-trips");
    assert_eq!(back.view().animals, fauna.view().animals, "the same bodies");
    assert_eq!(back.view().animal(id).expect("the flyer").mobility.perch, want, "the field perch");

    let older = cubarium_voxel::statecodec::retag(&bytes, 91).expect("fixture: a named envelope");
    assert!(Fauna::load(&older).is_err(), "a schema-91 save is refused");
}

// ------------------------------------------------------------------ 7. the plant beneath

/// **Fruit is read off the stand whose crown the ray hit, beneath a face's top plant too**
/// (STILL-REST-4). A hand-built view: a springturf holding a face's top place and a
/// lanternberry hanging fruit beneath it (`FaceLayer::Under`), the turf hanging none. A ray
/// cell in the lanternberry's crown holds fruit; a cell only the turf's crown reaches does
/// not (the control).
///
/// Catches: a crown cell's stand read as the face's top plant (`stand_at`), so fruit on the
/// plant beneath is never seen and a cover beneath a fruiting crown is seen as fruit.
#[test]
fn fruit_is_read_off_the_stand_beneath_a_faces_top_plant() {
    use cubarium_voxel_flora::FaceLayer;
    let world = plain(12, 8);
    let view = world.view();
    let s = site(6, 3);
    let mut config = cover_config(false);
    config.species_mut(TURF).crown_radius_m = [0.75, 0.75];
    let mut seeded = Flora::new(config);
    let lw = 0.2 * seeded.config().species(Plant::Lanternberry).wood_max;
    let tw = seeded.config().species(TURF).wood_max;
    assert!(seeded.apply(&world, cubarium_voxel_flora::Command::Seed { x: 6, z: 3, species: Plant::Lanternberry, wood: lw }));
    assert!(seeded.apply(&world, cubarium_voxel_flora::Command::Seed { x: 2, z: 3, species: TURF, wood: tw }));
    let mut berry = *seeded.view().stand_at(s).expect("fixture: the lanternberry");
    let mut turf = *seeded.view().stand_at(site(2, 3)).expect("fixture: the turf");
    turf.site = s;
    turf.place = FaceLayer::Plant;
    turf.fruit = 0.0;
    berry.place = FaceLayer::Under;
    berry.fruit = 1.0;
    let stands = [turf, berry];
    let base = seeded.view();
    let fv = FloraView { stands: (&stands).into(), crowns: CrownCache::none(), ..base };
    assert!(fv.stand_in(s, FaceLayer::Under).is_some_and(|b| b.fruit > 0.0), "fixture: the fruit beneath");
    let mut berry_cell = None;
    let mut turf_only = None;
    for cz in 0..8u32 {
        for cx in 0..12i64 {
            let all = flight::crown_layers_at(&view, &fv, cx, cz);
            for (o, l) in &all {
                let berry_here = all.iter().any(|(p, m)| matches!(p, CrownOwner::Stand(_, FaceLayer::Under)) && m.cell == l.cell);
                match o {
                    CrownOwner::Stand(_, FaceLayer::Under) => berry_cell = berry_cell.or(Some((cx, l.cell, cz))),
                    CrownOwner::Stand(_, FaceLayer::Plant) if !berry_here => turf_only = turf_only.or(Some((cx, l.cell, cz))),
                    _ => {}
                }
            }
        }
    }
    let (bx, by, bz) = berry_cell.expect("fixture: the lanternberry's crown cell");
    let (tx, ty, tz) = turf_only.expect("fixture: a cell only the turf's crown reaches");
    let hit = |x: i64, y: i64, z: u32| {
        let cell = view.config.index(x, y as u32, z);
        flight::fruit_at_hit(&view, &fv, cell, false, (0.0, 0.0, 0.0), (1.0, 0.0, 0.0), 0.0)
    };
    assert!(hit(bx, by, bz), "the lanternberry beneath the turf holds fruit");
    assert!(!hit(tx, ty, tz), "the control: the turf's crown holds none");
}

/// **A glider never rests on the plant beneath a climbable crown** (STILL-REST-4). A
/// lanternberry tall enough to climb holds a face's top place, a springturf beneath it
/// (`FaceLayer::Under`, too short to climb). A seedporter put down with its base on the
/// turf's top does not perch there; put down on the lanternberry's top it does (the control).
///
/// Catches: a crown layer's stand read as the face's top plant (`stand_at`) in the glider's
/// rest and landing reads, so the climbable crown above lets it rest on the sward beneath.
#[test]
fn a_glider_never_rests_on_the_plant_beneath_a_climbable_crown() {
    use cubarium_voxel_flora::FaceLayer;
    let world = plain(16, 8);
    let s = site(8, 4);
    let mut flora = Flora::new(FloraConfig { voxel_m: V, groundcover_field: false, ..FloraConfig::default() });
    let lw = flora.config().species(Plant::Lanternberry).wood_max;
    let tw = flora.config().species(TURF).wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 8, z: 4, species: Plant::Lanternberry, wood: lw }));
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::SeedBeneath { site: s, species: TURF, wood: tw }), "fixture: the turf beneath");
    let fv = flora.view();
    assert_eq!(fv.stand_in(s, FaceLayer::Plant).map(|t| t.species), Some(Plant::Lanternberry), "fixture: the lanternberry on top");
    assert_eq!(fv.stand_in(s, FaceLayer::Under).map(|t| t.species), Some(TURF), "fixture: the turf beneath");
    let view = world.view();
    let all = flight::crown_layers_at(&view, &fv, 8, 4);
    let tops = |place: FaceLayer| -> Vec<f64> {
        all.iter().filter(|(o, _)| matches!(o, CrownOwner::Stand(_, p) if *p == place)).map(|(_, l)| (l.cell + 1) as f64 * V).collect()
    };
    let (under, over) = (tops(FaceLayer::Under), tops(FaceLayer::Plant));
    let turf_top = under.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let berry_top = over.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(turf_top.is_finite() && berry_top.is_finite(), "fixture: both crowns over the column");
    assert!(over.iter().all(|&t| (t - turf_top).abs() > 1e-6), "fixture: no lanternberry layer tops out at the turf's top {turf_top}");
    let mut fc = FaunaConfig::default();
    // Put down as low as the turf's top (the shipped least glide height would refuse it).
    fc.founders[Founder::Seedporter.index()].glider.as_mut().expect("a glider").glide_min_height_m = 0.0;
    let climb = fc.founders[Founder::Seedporter.index()].glider.expect("a glider").climb_min_stand_m;
    let height = |sp: Plant, w: f64| fv.config.species(sp).crown_height_m_at(w);
    assert!(height(Plant::Lanternberry, lw) >= climb && height(TURF, tw) < climb, "fixture: the lanternberry climbable, the turf not");
    let (x, z) = centre(8, 4);
    for (y, rests) in [(turf_top, false), (berry_top, true)] {
        let mut fauna = Fauna::new(fc.clone());
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft {
                pose: Pose { x, z, heading_rad: 0.0, y_m: y },
                founder: Founder::Seedporter,
                stores: StartingStores::FULL,
            },
        ));
        let id = fauna.view().ledger.births - 1;
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))));
        fauna.step(&world, &mut flora);
        let a = animal(&fauna, id);
        if rests {
            assert_eq!(a.mobility.mode, MobilityMode::Perched, "the control: on the lanternberry's top");
        } else {
            assert_ne!(a.mobility.mode, MobilityMode::Perched, "no rest on the turf's top {turf_top} beneath the lanternberry");
        }
    }
}

#[path = "still_rest_34_glide_indep_tests.rs"]
mod still_rest_34_glide_indep;
