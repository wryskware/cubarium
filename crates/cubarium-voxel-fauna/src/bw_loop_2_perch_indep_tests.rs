//! **BW-LOOP-2, independent pass: a stand perch on a face holding two stands.** A face may
//! hold a top plant (`FaceLayer::Plant`) and a second plant beneath it (`FaceLayer::Under`);
//! a stand perch's anchor names the face and a foliage index, not which stand. The hold must
//! accept the body while it sits on *some* stand's layer of *that* index on the face, at
//! that layer's top (a crown-top perch) or under its underside (hanging), and refuse it
//! otherwise.
//!
//! The fixture is a full-grown vaulttree with a lanternberry beneath it on one face (the
//! ground-cover field off, so both are stands). Expected heights come from the layers the
//! flora view reports for each stand and the body's height, by the perch geometry (a top
//! perch rests on `(cell + 1) · v`; a hanging body's base is `cell · v − h`), never from the
//! hold under test. The fixture asserts the layout it relies on (each index at a different
//! cell on the two stands), so a flora retune that breaks it fails loudly rather than
//! letting a case pass vacuously.
//!
//! `perch_holds` is called directly on a real bellwing with its perch set by hand, so each
//! case is one perch at one height; one stepped case shows the hold gates the paid takeoff.

use super::*;
use crate::flight::{self, Shape};
use crate::{Perch, PerchAnchor};
use cubarium_voxel_flora::{CrownCache, FaceLayer, FloraView, Stand, StandLayer};

/// The face column.
const X: i64 = 8;
const Z: u32 = 4;

/// One face's foliage layers of the stand in `place`, by foliage index.
fn leafy(fv: &FloraView<'_>, site: Site, place: FaceLayer) -> Vec<StandLayer> {
    let s = fv.stand_in(site, place).expect("fixture: a stand in that place");
    let mut v: Vec<_> = fv.profile_layers(s).into_iter().filter(|l| l.foliage_index.is_some()).collect();
    v.sort_by_key(|l| l.foliage_index);
    v
}

/// A `top` stand on the face at full wood with `under` beneath it at `under_frac` of its
/// wood cap (both stands, the field off).
fn two_stands(world: &World, top: Plant, under: Plant, under_frac: f64) -> (Flora, Site) {
    let mut fc = FloraConfig::default();
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let site = full_stand(&mut flora, world, top, X, Z);
    let wood = under_frac * flora.config().species(under).wood_max;
    assert!(flora.apply(world, FloraCommand::SeedBeneath { site, species: under, wood }), "fixture: {under:?} beneath {top:?}");
    let fv = flora.view();
    assert_eq!(fv.stand_in(site, FaceLayer::Plant).map(|s| s.species), Some(top), "fixture: {top:?} is the top plant");
    assert_eq!(fv.stand_in(site, FaceLayer::Under).map(|s| s.species), Some(under), "fixture: {under:?} is beneath");
    (flora, site)
}

/// A real bellwing (its body and height are what the hold reads).
fn bellwing(world: &World) -> (Animal, Shape) {
    let mut fauna = Fauna::new(crate::larva::insect_config());
    let (x, z) = centre(X as u32, Z);
    let id = aloft(&mut fauna, world, x, z, 3.0, EAST, StartingStores::FULL);
    let a = animal(&fauna, id);
    let phys = fauna.config().founder(BW);
    let shape = Shape::of(phys, &phys.flight.expect("a flyer"), a.body);
    (a, shape)
}

/// Whether a bellwing perched as `kind` on foliage index `layer` of the face, its base at
/// `y`, is held by `fv`.
fn holds(world: &World, fv: &FloraView<'_>, site: Site, kind: PerchKind, layer: u8, y: f64) -> bool {
    let (mut a, shape) = bellwing(world);
    a.mobility.mode = MobilityMode::Perched;
    a.mobility.perch = Some(Perch { kind, anchor: PerchAnchor::Stand { site, layer } });
    a.pose.y_m = y;
    flight::perch_holds(&world.view(), fv, &a, shape, 0.0)
}

fn top_of(l: &StandLayer) -> f64 {
    (l.cell + 1) as f64 * V
}

fn under_of(l: &StandLayer, h: f64) -> f64 {
    l.cell as f64 * V - h
}

/// **Requirement 1 and 2 on a two-stand face.** A full lanternberry beneath a full
/// vaulttree. Holds: the lanternberry's layer 0 top and layer 1 top, hanging under its
/// layer 1, and the vaulttree's own layer 0 top and underside (the top stand, as before).
/// Refused: the lanternberry's layer 1 top under an index-0 anchor and its layer 0 top
/// under an index-1 anchor (another index's layer); a height between layers; the
/// lanternberry's layer 1 underside height for a crown-top perch, and its layer 1 top for a
/// hanging one (a perch checked against the other side of the layer).
///
/// Catches: the hold reading only the top stand (the lanternberry cases fail); accepting
/// any stand at any height (the between-layers case holds); ignoring the foliage index (the
/// wrong-index cases hold); a hanging perch checked against a top, or a top against an
/// underside.
#[test]
fn a_two_stand_face_holds_a_perch_on_either_stands_layer_of_its_index_and_side_only() {
    let world = plain(20, 40, 8);
    let (flora, site) = two_stands(&world, Plant::Vaulttree, Plant::Lanternberry, 1.0);
    let fv = flora.view();
    let (_, shape) = bellwing(&world);
    let h = shape.h;
    let (top, under) = (leafy(&fv, site, FaceLayer::Plant), leafy(&fv, site, FaceLayer::Under));
    assert!(top.len() >= 1 && under.len() >= 2, "fixture: vaulttree {top:?}, lanternberry {under:?}");
    let (u0, u1, t0) = (under[0], under[1], top[0]);
    assert!(u0.stock > 0.0 && u1.stock > 0.0 && t0.stock > 0.0, "fixture: leafy layers");
    assert!(u1.cell > u0.cell + 1, "fixture: the lanternberry's layers apart: {} {}", u0.cell, u1.cell);
    for (i, l) in under.iter().enumerate() {
        let same = top.iter().find(|t| t.foliage_index == l.foliage_index);
        assert!(same.is_none_or(|t| t.cell != l.cell), "fixture: the vaulttree's layer {i} at another cell");
    }
    // Every height a refused case uses is the top or underside of no layer of the anchor's
    // index on the face, on the side it is checked against (so a refusal is the rule's).
    let no_layer_at = |idx: usize, y: f64, side: fn(&StandLayer, f64) -> f64| {
        top.iter().chain(&under).filter(|l| l.foliage_index == Some(idx)).all(|l| (side(l, h) - y).abs() > 0.01)
    };
    let ctop = PerchKind::CrownTop;
    let hang = PerchKind::Underside;

    assert!(holds(&world, &fv, site, ctop, 0, top_of(&u0)), "on the lanternberry's layer 0 top {}", top_of(&u0));
    assert!(holds(&world, &fv, site, ctop, 1, top_of(&u1)), "on the lanternberry's layer 1 top {}", top_of(&u1));
    assert!(holds(&world, &fv, site, hang, 1, under_of(&u1, h)), "hanging under the lanternberry's layer 1");
    assert!(holds(&world, &fv, site, ctop, 0, top_of(&t0)), "on the vaulttree's layer 0 top");
    assert!(holds(&world, &fv, site, hang, 0, under_of(&t0, h)), "hanging under the vaulttree's layer 0");

    let y = top_of(&u1);
    assert!(no_layer_at(0, y, |l, _| top_of(l)), "fixture");
    assert!(!holds(&world, &fv, site, ctop, 0, y), "an index-0 anchor at the lanternberry's layer 1 top");
    let y = top_of(&u0);
    assert!(no_layer_at(1, y, |l, _| top_of(l)), "fixture");
    assert!(!holds(&world, &fv, site, ctop, 1, y), "an index-1 anchor at the lanternberry's layer 0 top");
    let y = 0.5 * (top_of(&u0) + under_of(&u1, h));
    assert!(no_layer_at(0, y, |l, _| top_of(l)) && no_layer_at(1, y, |l, _| top_of(l)), "fixture");
    assert!(!holds(&world, &fv, site, ctop, 0, y), "between the lanternberry's layers, index 0");
    assert!(!holds(&world, &fv, site, ctop, 1, y), "between the lanternberry's layers, index 1");
    let y = under_of(&u1, h);
    assert!(no_layer_at(1, y, |l, _| top_of(l)), "fixture");
    assert!(!holds(&world, &fv, site, ctop, 1, y), "a crown-top perch at the layer 1 underside height");
    let y = top_of(&u1);
    assert!(no_layer_at(1, y, under_of), "fixture");
    assert!(!holds(&world, &fv, site, hang, 1, y), "a hanging perch at the layer 1 top height");
}

/// **Requirement 2: the understorey stand gone, eaten bare, or grown away.** A crown-top
/// perch on the lanternberry's layer 0 top beneath a vaulttree, read against changed faces:
/// the lanternberry removed (the vaulttree left); its layer 0 stock eaten to nothing (its
/// layer 1 still leafy, and a perch there still holds); and a young lanternberry's layer 1
/// top against the face once the lanternberry is full-grown (that layer's cell has risen).
///
/// Catches: a hold that accepts a layer with no foliage stock; one that keeps a perch once
/// its stand is gone (falling back to the other stand's layer of the index); one that
/// ignores the height (a grown layer still holding the old perch).
#[test]
fn an_understorey_perch_ends_when_its_stand_is_gone_bare_or_has_grown_away() {
    let world = plain(20, 40, 8);
    let (flora, site) = two_stands(&world, Plant::Vaulttree, Plant::Lanternberry, 1.0);
    let base = flora.view();
    let under = leafy(&base, site, FaceLayer::Under);
    let (u0, u1) = (under[0], under[1]);
    let ctop = PerchKind::CrownTop;
    assert!(holds(&world, &base, site, ctop, 0, top_of(&u0)), "fixture: it holds as built");

    // Gone: the face keeps only the vaulttree.
    let only_top: Vec<Stand> = base.stands.iter().filter(|s| s.species != Plant::Lanternberry).cloned().collect();
    assert_eq!(only_top.len() + 1, base.stands.len(), "fixture: one lanternberry removed");
    let fv = FloraView { stands: (&only_top).into(), crowns: CrownCache::none(), ..base };
    assert!(!holds(&world, &fv, site, ctop, 0, top_of(&u0)), "the lanternberry gone");

    // Bare: its layer 0 eaten to nothing.
    let mut bare: Vec<Stand> = base.stands.to_vec();
    let lb = bare.iter_mut().find(|s| s.species == Plant::Lanternberry).expect("fixture");
    lb.layer_stock[u0.foliage_index.expect("leafy")] = 0.0;
    let fv = FloraView { stands: (&bare).into(), crowns: CrownCache::none(), ..base };
    let now = leafy(&fv, site, FaceLayer::Under);
    assert!(now[0].stock <= 0.0 && now[0].cell == u0.cell, "fixture: layer 0 bare in place: {:?}", now[0]);
    assert!(now[1].stock > 0.0, "fixture: layer 1 still leafy");
    assert!(!holds(&world, &fv, site, ctop, 0, top_of(&u0)), "its layer 0 eaten bare");
    assert!(holds(&world, &fv, site, ctop, 1, top_of(&u1)), "its layer 1, still leafy, holds");

    // Grown: a young lanternberry's layer 1 top, then the full-grown one's face.
    let (young, ysite) = two_stands(&world, Plant::Vaulttree, Plant::Lanternberry, 0.6);
    assert_eq!(ysite, site, "fixture: the same face");
    let yv = young.view();
    let y1 = leafy(&yv, site, FaceLayer::Under)[1];
    assert!(y1.cell < u1.cell, "fixture: the young layer 1 is lower: {} against {}", y1.cell, u1.cell);
    assert!(holds(&world, &yv, site, ctop, 1, top_of(&y1)), "on the young lanternberry's layer 1");
    assert!(!holds(&world, &base, site, ctop, 1, top_of(&y1)), "the layer grown away from the perch");
}

/// **Requirement 3: a lone glowcap and a lone plant hold as before.** A glowcap alone on a
/// face (the fungus place, no plant over it), and a lanternberry alone: the top of each
/// leafy layer holds under its own index; the same height under another index, and a
/// height a cell off, do not.
///
/// Catches: the stand lookup reading only the plant places (`Plant`, `Under`), losing the
/// lone cap; the single-stand path broken by the two-stand change.
#[test]
fn a_lone_glowcap_or_lone_plant_face_holds_as_before() {
    let world = plain(20, 24, 8);
    for species in [Plant::Glowcap, Plant::Lanternberry] {
        let mut fc = FloraConfig::default();
        fc.groundcover_field = false;
        let mut flora = Flora::new(fc);
        let site = full_stand(&mut flora, &world, species, X, Z);
        let fv = flora.view();
        assert_eq!(fv.stands_on(site).len(), 1, "fixture: {species:?} alone");
        let s = &fv.stands_on(site)[0];
        let layers: Vec<_> = fv.profile_layers(s).into_iter().filter(|l| l.foliage_index.is_some() && l.stock > 0.0).collect();
        assert!(!layers.is_empty(), "fixture: {species:?} is leafy");
        for l in &layers {
            let idx = l.foliage_index.expect("leafy") as u8;
            let y = top_of(l);
            assert!(holds(&world, &fv, site, PerchKind::CrownTop, idx, y), "{species:?} layer {idx} top {y}");
            let other = idx + 1;
            assert!(layers.iter().all(|m| m.foliage_index != Some(usize::from(other)) || top_of(m) != y), "fixture");
            assert!(!holds(&world, &fv, site, PerchKind::CrownTop, other, y), "{species:?}: index {other} at layer {idx}'s top");
            let off = y + V;
            assert!(layers.iter().all(|m| m.foliage_index != Some(usize::from(idx)) || top_of(m) != off), "fixture");
            assert!(!holds(&world, &fv, site, PerchKind::CrownTop, idx, off), "{species:?}: a cell above layer {idx}");
        }
    }
}

/// **Requirement 1 through the step: hanging under an understorey crown costs no
/// takeoff.** A bellwing put between the lanternberry's layers beneath a vaulttree and
/// driven up (lift 1) hangs under the lanternberry's layer 1, anchored on the face; held on
/// the same orders for 40 ticks it pays no takeoff and stays on that perch (a hold reading
/// the vaulttree's layer 1 instead fails each tick and pays a takeoff back under it).
#[test]
fn hanging_under_an_understorey_crown_pays_no_takeoff() {
    let world = plain(20, 40, 8);
    let (mut flora, site) = two_stands(&world, Plant::Vaulttree, Plant::Lanternberry, 1.0);
    let under = leafy(&flora.view(), site, FaceLayer::Under);
    let (u0, u1) = (under[0], under[1]);
    let mut fauna = Fauna::new(crate::larva::insect_config());
    let (x, z) = centre(X as u32, Z);
    let start = 0.5 * (top_of(&u0) + u1.cell as f64 * V) - 0.05;
    let id = aloft(&mut fauna, &world, x, z, start, EAST, StartingStores::FULL);
    fly(&mut fauna, id, 0.0, 0.0, 1.0);
    let n = until(&mut fauna, &world, &mut flora, 60, |f| mode(f, id) == MobilityMode::Perched);
    let perched = animal(&fauna, id);
    assert_eq!(perched.mobility.perch.map(|p| p.kind), Some(PerchKind::Underside), "hung in {n} ticks: {:?}", perched.mobility);
    assert!(
        matches!(perched.mobility.perch.map(|p| p.anchor), Some(PerchAnchor::Stand { site: s, layer: 1 }) if s == site),
        "under the face's layer 1: {:?}",
        perched.mobility.perch
    );
    let h = Shape::of(fauna.config().founder(BW), &bellwing_flight(&fauna), perched.body).h;
    assert!((perched.pose.y_m - under_of(&u1, h)).abs() < ON, "under the lanternberry's layer 1: {}", perched.pose.y_m);

    let before = fauna.view().ledger.takeoffs;
    steps(&mut fauna, &world, &mut flora, 40);
    let a = animal(&fauna, id);
    assert_eq!(fauna.view().ledger.takeoffs - before, 0, "hanging under the lanternberry it paid takeoffs");
    assert_eq!(a.mobility.perch, perched.mobility.perch, "on the same perch");
}
