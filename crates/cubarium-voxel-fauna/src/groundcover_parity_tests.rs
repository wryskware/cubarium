//! **A field cell is reached from where a stand of its cover is reached** (GROUNDCOVER-PARITY,
//! `design/groundcover-field-plan-2026-10-18.md` §3.5, §3.6, §4, §8: grazing comparable to
//! today's stands): the independent test pass on the fauna side, with discs a cell or more
//! wide, across the `x` wrap and at the `z` edges.
//!
//! The oracle is the stand path: the same cover species seeded on the same face with the
//! switch off is a stand whose layer discs the mouth, habitat reach, the occupancy and the
//! feeding cone already read (`mouth_foliage_offer`, `faces_reaching_layer`,
//! `build_occupancy`). A founder cell holds the founder stand's stocks per face (the flora
//! founding test), so at founding the two must agree query for query. Where no stand oracle
//! exists (two field cells overlapping) the oracle is the occupancy's own first-claim rule,
//! and where a share is asked it is worked by hand from the layer shares set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, FaceLayer, Flora, FloraConfig, FloraView, Layer, Site, Species as Plant, SpeciesConfig,
};

use crate::senses::{self, CellOccupancy, Fine};
use crate::{Command, Diet, Fauna, FaunaConfig, Food, Founder, StartingStores};

const V: f64 = 0.25;
const H: u32 = 12;
const COVERS: [Plant; 3] = [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// The covers with crown radii `crown` (metres, seedling and full ends) and, if given, the
/// one-stage `profile` and crown height; founder cover 1 (a founder cell is a founder
/// stand's stocks on one face), no curing, no propagules, no induced defence.
fn covers(field: bool, crown: [f64; 2], profile: Option<(&[Layer], [f64; 2])>) -> FloraConfig {
    let mut c = FloraConfig { groundcover_field: field, groundcover_founder_cover: 1.0, voxel_m: V, ..FloraConfig::default() };
    for s in COVERS {
        let sc = c.species_mut(s);
        sc.crown_radius_m = crown;
        if let Some((layers, height)) = profile {
            sc.profile = SpeciesConfig::one_stage(layers.to_vec());
            sc.crown_height_m = height;
        }
        sc.cure_after_s = 0.0;
        sc.cure_max_s = 0.0;
        sc.propagule_rate = 0.0;
        sc.defence_per_bite = 0.0;
    }
    c
}

/// A strip `width × depth`, soil from `y = 1` to `height(x, z)`.
fn terrain(width: u32, depth: u32, height: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(VoxelConfig { width, height: H, depth, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..width {
            for y in 1..=height(x, z) {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn random_heights(width: u32, depth: u32, seed: u64) -> Vec<u32> {
    let mut rng = Rng(seed);
    (0..width * depth).map(|_| 1 + rng.below(3) as u32).collect()
}

fn seed(flora: &mut Flora, world: &World, x: u32, z: u32, species: Plant, wood: f64) -> Site {
    assert!(flora.apply(world, FloraCommand::Seed { x: i64::from(x), z, species, wood }), "fixture: {species:?} on ({x}, {z})");
    let y = (0..H).rev().find(|&y| world.view().is_support(i64::from(x), y, z)).expect("a support");
    Site { x, y, z }
}

fn browser() -> (crate::FounderPhysiology, crate::Body) {
    let phys = FaunaConfig::default().founder(Founder::Browser).clone();
    let body = phys.adult_body();
    (phys, body)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-12)
}

/// The column offset `(|dx|, dz)` of `(cx, cz)` from `(sx, sz)` with `x` wrapped the short
/// way round a strip `width` wide.
fn offset(sx: u32, sz: u32, cx: u32, cz: u32, width: u32) -> (i64, i64) {
    let d = (i64::from(cx) - i64::from(sx)).rem_euclid(i64::from(width));
    (d.min(i64::from(width) - d), i64::from(cz) - i64::from(sz))
}

/// A two-layer cover: a wide low mat and a narrow upper layer in another row, so the reach
/// of each layer is its own (`share` 0.6 and 0.4).
fn two_layers() -> Vec<Layer> {
    vec![SpeciesConfig::mat_layer([0.0, 0.3], 1.0, 0.6, 0.3), SpeciesConfig::foliage_layer([0.7, 1.0], 0.3, 0.4, 0.3)]
}

// ------------------------------------------------------------------ the mouth's offer

/// **A field cell is offered to every mouth a stand of its species and wood on its face is
/// offered to, and to no other, with the same stock** (GROUNDCOVER-PARITY (1)). On a seeded
/// stepped strip 11 × 5, for each cover species — with its own layer profile and with a
/// wide-mat-and-narrow-top profile whose two layers sit in different rows — at three
/// per-face woods (crown discs from 1.3 to 2.7 cells), on faces at the `x` wrap and the `z`
/// edges and in the middle: a mouth over any single column of the strip (and three columns
/// off it) standing at any height 0–7 gets an offer from the field cell exactly when it gets
/// one from the stand, the same reachable stock and the same offer.
///
/// Catches: the field reached on its own column only (the pre-parity rule); a disc span or
/// radius off by one, or the box `|dx|, |dz| ≤ span` without the disc test (the corners);
/// all layers offered at the widest layer's disc (the narrow top layer offered off its
/// column); the neighbourhood walk not wrapping in `x` or overrunning `z`; a span bound from
/// the seedling crown radius only (cells at full wood missed).
#[test]
fn a_field_cell_is_offered_wherever_a_stand_of_its_species_and_wood_is() {
    let (_, body) = browser();
    let (w, d) = (11u32, 5u32);
    let heights = random_heights(w, d, 0x5eed_0001);
    let world = terrain(w, d, |x, z| heights[(z * w + x) as usize]);
    let view = world.view();
    let diet = Diet::only(Food::Foliage);
    let crown = [0.6 * V, 2.7 * V];
    let two = two_layers();
    let (mut reached, mut off_column, mut corner_refused, mut band_refused) = (0usize, 0usize, 0usize, 0usize);
    for profile in [None, Some((two.as_slice(), [3.0 * V, 3.0 * V]))] {
        let off_cfg = covers(false, crown, profile);
        let on_cfg = covers(true, crown, profile);
        for sp in COVERS {
            let sc = off_cfg.species(sp);
            for frac in [0.35, 0.7, 1.0] {
                let wood = (frac * sc.wood_max).max(sc.alive_min);
                for (x, z) in [(0u32, 0u32), (10, 4), (5, 2), (10, 1)] {
                    let mut stand = Flora::new(off_cfg.clone());
                    let mut field = Flora::new(on_cfg.clone());
                    let site = seed(&mut stand, &world, x, z, sp, wood);
                    assert_eq!(seed(&mut field, &world, x, z, sp, wood), site);
                    let (fs, ff) = (stand.view(), field.view());
                    assert_eq!(fs.stands.len(), 1, "fixture: one stand");
                    assert!(ff.stands.is_empty() && ff.field.cell_at(site).is_some(), "fixture: one field cell");
                    let st = &fs.stands[0];
                    let span = fs.layers(st).filter(|l| l.kind.bears_foliage()).map(|l| l.radius_v.floor() as i64).max().unwrap_or(0);
                    let mut cols: Vec<(i64, u32)> = (0..w).flat_map(|cx| (0..d).map(move |cz| (i64::from(cx), cz))).collect();
                    cols.extend([(-1, 0), (i64::from(w), 2), (3, d)]);
                    for &(cx, cz) in &cols {
                        let one = [(cx, cz)];
                        let in_any_band = (0..8).any(|y| crate::body::mouth_foliage_offer(&fs, &view, &one, y, &body, diet).is_some());
                        for sy in 0..8u32 {
                            let s_off = crate::body::mouth_foliage_offer(&fs, &view, &one, sy, &body, diet);
                            let f_off = crate::body::mouth_field_offer(&ff, &view, &one, sy, &body, diet);
                            let what = format!("{sp:?} wood {frac} profile {} at {site:?}, mouth ({cx}, {cz}) standing {sy}", profile.is_some());
                            assert_eq!(f_off.is_some(), s_off.is_some(), "{what}: field {f_off:?} against stand {s_off:?}");
                            if let (Some(f), Some(s)) = (f_off, s_off) {
                                assert_eq!((f.0, f.1), (site, sp), "{what}");
                                assert!(close(f.2, s.2) && close(f.3, s.3), "{what}: field (stock, offer) ({}, {}) against stand ({}, {})", f.2, f.3, s.2, s.3);
                                reached += 1;
                                off_column += usize::from((cx, cz) != (i64::from(x), z));
                            }
                            if (0..i64::from(w)).contains(&cx) && cz < d {
                                let (dx, dz) = offset(x, z, cx as u32, cz, w);
                                let in_box = dx <= span && dz.abs() <= span;
                                corner_refused += usize::from(in_box && !in_any_band && sy == 0);
                                band_refused += usize::from(in_any_band && s_off.is_none());
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(reached > 0 && off_column > 0, "vacuous: {reached} offers, {off_column} off the cell's own column");
    assert!(corner_refused > 0, "no column inside a disc's box was refused: the disc test never mattered");
    assert!(band_refused > 0, "no reached column was refused by the band: the band never mattered");
}

/// **Habitat reach of a wide field cell is the faces a stand of it feeds, and the faces whose
/// live mouth it feeds** (GROUNDCOVER-PARITY (1)–(2), plan §4). On a seeded stepped strip,
/// for each cover species at two woods, cells at the wrap, the edges and the middle: the
/// faces [`RouteMap::faces_reaching_field`] lists equal the union of
/// [`RouteMap::faces_reaching_layer`] over the stand's foliage layers on the same face,
/// and equal the faces whose live mouth (`mouth_field_offer` over that face's columns, from
/// its height) is offered the cell. Some of those faces have no mouth column on the cell's
/// own column.
///
/// Catches: habitat reach looking only at faces whose mouth covers the cell's column
/// (founding plans miss food a body can bite), or looking in a box narrower than the
/// widest disc; the band read from the wrong face; reach that disagrees with the bite.
///
/// [`RouteMap::faces_reaching_field`]: crate::encounter::RouteMap::faces_reaching_field
/// [`RouteMap::faces_reaching_layer`]: crate::encounter::RouteMap::faces_reaching_layer
#[test]
fn habitat_reach_of_a_wide_field_cell_equals_a_stands_and_the_live_mouths() {
    let (phys, body) = browser();
    let (w, d) = (12u32, 5u32);
    let heights = random_heights(w, d, 0x5eed_0002);
    let world = terrain(w, d, |x, z| heights[(z * w + x) as usize]);
    let view = world.view();
    let map = crate::encounter::RouteMap::for_founder(&view, &phys);
    let diet = Diet::only(Food::Foliage);
    let two = two_layers();
    let mut beyond = 0usize;
    for profile in [None, Some((two.as_slice(), [3.0 * V, 3.0 * V]))] {
        let crown = [0.6 * V, 2.7 * V];
        for sp in COVERS {
            for frac in [0.5, 1.0] {
                for (x, z) in [(0u32, 2u32), (11, 0), (6, 4), (5, 2)] {
                    let mut stand = Flora::new(covers(false, crown, profile));
                    let mut field = Flora::new(covers(true, crown, profile));
                    let wood = (frac * stand.config().species(sp).wood_max).max(stand.config().species(sp).alive_min);
                    let site = seed(&mut stand, &world, x, z, sp, wood);
                    seed(&mut field, &world, x, z, sp, wood);
                    let (fs, ff) = (stand.view(), field.view());
                    let st = &fs.stands[0];
                    let mut via_stand: Vec<usize> = fs
                        .layers(st)
                        .filter(|l| l.kind.bears_foliage())
                        .flat_map(|l| map.faces_reaching_layer(&fs, &view, st, &l, diet))
                        .collect();
                    via_stand.sort_unstable();
                    via_stand.dedup();
                    let cell = ff.field.cell_at(site).expect("the cell").clone();
                    let via_field = map.faces_reaching_field(&ff, &view, &cell, diet);
                    let live: Vec<usize> = (0..map.faces.len())
                        .filter(|&i| crate::body::mouth_field_offer(&ff, &view, &map.mouth_columns(i), map.faces[i].y, &body, diet).is_some())
                        .collect();
                    let what = format!("{sp:?} wood {frac} profile {} at {site:?}", profile.is_some());
                    assert_eq!(via_field, live, "{what}: habitat reach against the live mouth");
                    assert_eq!(via_field, via_stand, "{what}: habitat reach against the stand's");
                    beyond += via_field.iter().filter(|&&i| !map.mouth_columns(i).contains(&(i64::from(x), z))).count();
                }
            }
        }
    }
    assert!(beyond > 0, "no face reached a cell without a mouth column on it: the discs never mattered");
}

// ------------------------------------------------------------------ occupancy and the cone

/// The cone's environment at every cell of the world, for the gate whose edible threshold is
/// `t` (`reference · g / (1 − g) = t`).
fn cone_all(world: &World, fv: &FloraView<'_>, occ: &impl CellOccupancy, t: f64) -> Vec<Option<Fine>> {
    let view = world.view();
    let (phys, _) = browser();
    let emit = FaunaConfig::default().cue.emit_reference;
    let reference = phys.taste_reference_on(emit, V, fv.config);
    assert!(reference > 0.0 && reference.is_finite());
    let cone = senses::FeedingCone::new(&view, fv, occ, &phys, t / (reference + t), emit);
    (0..view.config.cells()).map(|i| cone.environment(i)).collect()
}

/// **The occupancy and the feeding cone show a wide field cell where a stand of it shows**
/// (GROUNDCOVER-PARITY (1), plan §3.6). One-layer covers (a mat whose disc radius is 2.2
/// cells: r² = 4.84, so offset (2, 0) is in and (2, 1), at 5, is out) on a seeded stepped
/// strip: one at the corner of the `x` wrap and `z = 0`, one full
/// and one stripped to its floors elsewhere (the last at the far `z` edge). With the switch
/// off they are stands; with it on, field cells. Every cell of the world reads the same
/// class in the two occupancies, and the same class through the feeding cone at a threshold
/// under the full covers' edible stock and at one over it.
///
/// Catches: a cell laid on its own column only (the pre-parity lay); a disc that does not
/// wrap or spills past `z`; the lay's disc a cell wider or narrower than the stand's (the
/// `reach2` rounded up instead of down, or the span rounding wrong); the cone ignoring a field cell's disc off its
/// own column (it then reports the occupancy's class whatever the threshold).
#[test]
fn occupancy_and_feeding_cone_show_a_wide_field_cell_as_a_stand_of_it() {
    let (w, d) = (12u32, 6u32);
    let heights = random_heights(w, d, 0x5eed_0003);
    let world = terrain(w, d, |x, z| heights[(z * w + x) as usize]);
    let mat = [SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)];
    let profile = Some((&mat[..], [0.0625, 0.0625]));
    let crown = [2.2 * V, 2.2 * V];
    let place = [(0u32, 0u32, Plant::Springturf, false), (6, 1, Plant::Velvetpad, false), (5, 5, Plant::Stonecushion, true)];
    let mut floras = Vec::new();
    for field in [false, true] {
        let mut flora = Flora::new(covers(field, crown, profile));
        for &(x, z, sp, strip) in &place {
            let wood = flora.config().species(sp).wood_max;
            let site = seed(&mut flora, &world, x, z, sp, wood);
            if strip {
                let taken = if field {
                    flora.take_field_foliage(site, sp, 1e9, &(0..=i64::from(H)))
                } else {
                    flora.take_foliage(site, 1e9)
                };
                assert!(taken.is_some(), "fixture: the strip");
            }
        }
        floras.push(flora);
    }
    let (stand, field) = (&floras[0], &floras[1]);
    assert!(stand.view().field.is_empty() && field.view().stands.is_empty(), "fixture: stands off, field on");
    let fauna = Fauna::new(FaunaConfig::default());
    let view = world.view();
    let occ_s = senses::build_occupancy(&view, &stand.view(), &fauna.view(), true, None);
    let occ_f = senses::build_occupancy(&view, &field.view(), &fauna.view(), true, None);
    let mut off_column = 0usize;
    for i in 0..view.config.cells() {
        let (s, f) = (occ_s.environment(i), occ_f.environment(i));
        assert_eq!(f, s, "occupancy at cell {i}: field {f:?} against stand {s:?}");
        let (x, z) = ((i % w as usize) as u32, ((i / w as usize) % d as usize) as u32);
        off_column += usize::from(f.is_some() && place.iter().all(|p| (p.0, p.1) != (x, z)));
    }
    assert!(off_column > 20, "only {off_column} classed cells off the covers' own columns: the discs were never wide");
    let fv_f = field.view();
    let full: Vec<f64> = place
        .iter()
        .filter(|p| !p.3)
        .map(|p| {
            let y = (0..H).rev().find(|&y| view.is_support(i64::from(p.0), y, p.1)).unwrap();
            fv_f.field.edible_at(fv_f.config, Site { x: p.0, y, z: p.1 })
        })
        .collect();
    let (e_min, e_max) = (full.iter().copied().fold(f64::INFINITY, f64::min), full.iter().copied().fold(0.0, f64::max));
    assert!(e_min > 0.0 && e_max.is_finite());
    for t in [0.5 * e_min, 2.0 * e_max] {
        let (cs, cf) = (cone_all(&world, &stand.view(), &occ_s, t), cone_all(&world, &fv_f, &occ_f, t));
        for i in 0..cs.len() {
            assert_eq!(cf[i], cs[i], "cone at threshold {t}, cell {i}: field {:?} against stand {:?}", cf[i], cs[i]);
        }
        let stripped = cf.iter().filter(|c| **c == Some(Fine::StrippedCrown)).count();
        let foliage = cf.iter().filter(|c| **c == Some(Fine::FoliageCrown)).count();
        if t > e_max {
            assert!(foliage == 0 && stripped > 0, "over every cover's stock the cone sees no foliage ({foliage}, {stripped})");
        } else {
            assert!(foliage > 0, "under the full covers' stock the cone sees their foliage");
        }
    }
}

/// **Where two field discs overlap, the feeding cone reads the cell the lay let claim the
/// overlap: the first in field order** (GROUNDCOVER-PARITY (1): the cone and the occupancy
/// agree on which cell a column shows). Flat ground, one-layer mats 2.4 cells wide, two
/// cells three columns apart, and the same pair across the `x` wrap (the cell at `x = 0`
/// first in field order, the one at `x = 11` second). Each pair once with the first cell
/// poor (a tenth of the second's edible stock) and once with the first stripped to its
/// floors. At a threshold between the two stocks:
/// - over the overlap, the occupancy shows the first cell's class and the cone reads the
///   first cell's stock (stripped either way);
/// - over a column only the second covers, the cone sees foliage; over one only the first
///   covers, stripped.
///
/// Catches: the cone taking the last or the richest cell over a column, or walking the
/// wrap in another order than the lay; the lay letting a later cell overwrite the first.
#[test]
fn the_feeding_cone_reads_the_field_cell_the_lay_let_claim_an_overlap() {
    let (w, d, h) = (12u32, 5u32, 3u32);
    let world = terrain(w, d, |_, _| h);
    let view = world.view();
    let mat = [SpeciesConfig::mat_layer([0.0, 1.0], 1.0, 1.0, 0.3)];
    let cfg = covers(true, [2.4 * V, 2.4 * V], Some((&mat[..], [0.0625, 0.0625])));
    let fauna = Fauna::new(FaunaConfig::default());
    let sp = Plant::Springturf;
    // (first, second, a column both cover, one only the second covers, one only the first).
    let pairs = [((3u32, 2u32), (6u32, 2u32), (4i64, 2u32), (8i64, 2u32), (1i64, 2u32)), ((0, 2), (11, 2), (11, 2), (9, 2), (2, 2))];
    for (first, second, both, only_second, only_first) in pairs {
        for strip_first in [false, true] {
            let mut flora = Flora::new(cfg.clone());
            let wood = cfg.species(sp).wood_max;
            let a = seed(&mut flora, &world, first.0, first.1, sp, wood);
            let b = seed(&mut flora, &world, second.0, second.1, sp, wood);
            assert!(a < b, "fixture: the first cell first in field order");
            let e = flora.view().field.edible_at(&cfg, b);
            let take = if strip_first { 1e9 } else { 0.9 * e };
            assert!(flora.take_field_foliage(a, sp, take, &(0..=i64::from(H))).is_some());
            let fv = flora.view();
            let ea = fv.field.edible_at(&cfg, a);
            assert!(if strip_first { ea == 0.0 } else { ea > 0.0 && ea < 0.5 * e }, "fixture: the first cell holds {ea} of {e}");
            let occ = senses::build_occupancy(&view, &fv, &fauna.view(), true, None);
            let cone = cone_all(&world, &fv, &occ, 0.5 * e);
            let at = |(x, z): (i64, u32)| view.config.index(x, h + 1, z);
            let what = format!("cells {a:?} then {b:?}, first stripped {strip_first}");
            let first_class = if strip_first { Fine::StrippedCrown } else { Fine::FoliageCrown };
            assert_eq!(occ.environment(at(both)), Some(first_class), "{what}: the occupancy over the overlap shows the first cell");
            assert_eq!(cone[at(both)], Some(Fine::StrippedCrown), "{what}: the cone over the overlap reads the first cell");
            assert_eq!(cone[at(only_second)], Some(Fine::FoliageCrown), "{what}: the second cell alone");
            assert_eq!(cone[at(only_first)], Some(Fine::StrippedCrown), "{what}: the first cell alone");
        }
    }
}

// ------------------------------------------------------------------ the browse share

/// **The browse share counts only the layers whose disc reaches the mouth** (GROUNDCOVER-
/// PARITY (1), LS-BROWSE on the field). A two-layer cover (a wide mat, share 0.6, 2.5 cells
/// across; a narrow top, share 0.4, on its own column; in two rows) on flat ground, as a
/// stand and as a field cell, its top layer bitten to its floor on both. For every single
/// mouth column and standing height where the stand's mouth is offered food, the field's
/// strip factor equals the stand's; by hand (strip exponent 1, both layers' floors at the
/// same refuge share): over the cell's own column with both rows in the band the share is
/// 0.6 / (0.6 + 0.4) = 0.6, and two columns off it (only the mat's disc there) it is 1.
///
/// Catches: the share taken over every layer in the band whatever its disc (a mouth beside
/// a stripped narrow top reads it stripped: 0.6 instead of 1).
#[test]
fn browse_share_counts_only_the_layers_whose_disc_reaches_the_mouth() {
    let (mut phys, body) = browser();
    phys.strip_exponent = 1.0;
    let (w, d, h) = (12u32, 5u32, 3u32);
    let world = terrain(w, d, |_, _| h);
    let view = world.view();
    let two = two_layers();
    let profile = Some((two.as_slice(), [2.0 * V, 2.0 * V]));
    let sp = Plant::Springturf;
    let (x, z) = (5u32, 2u32);
    let mut stand = Flora::new(covers(false, [2.5 * V, 2.5 * V], profile));
    let mut field = Flora::new(covers(true, [2.5 * V, 2.5 * V], profile));
    let wood = stand.config().species(sp).wood_max;
    let site = seed(&mut stand, &world, x, z, sp, wood);
    seed(&mut field, &world, x, z, sp, wood);
    let rows: Vec<i64> = stand.view().layers(&stand.view().stands[0]).filter(|l| l.kind.bears_foliage()).map(|l| l.cell).collect();
    assert!(rows.len() == 2 && rows[0] < rows[1], "fixture: the two layers in two rows, {rows:?}");
    let top = rows[1]..=rows[1];
    assert!(stand.take_foliage_of(site, FaceLayer::Plant, 1e9, &top).is_some());
    assert!(field.take_field_foliage(site, sp, 1e9, &top).is_some());
    let (fs, ff) = (stand.view(), field.view());
    let diet = Diet::only(Food::Foliage);
    let (mut own_both, mut beside) = (0usize, 0usize);
    for cx in 0..i64::from(w) {
        for cz in 0..d {
            for sy in 0..8u32 {
                let cols = [(cx, cz)];
                if crate::body::mouth_foliage_offer(&fs, &view, &cols, sy, &body, diet).is_none() {
                    continue;
                }
                let s = crate::step::browse_factors(&fs, &view, &phys, crate::body::Meal::Stand { root: site, place: FaceLayer::Plant, food: Food::Foliage }, &cols, sy, &body, 1.0).0;
                let f = crate::step::browse_factors(&ff, &view, &phys, crate::body::Meal::Field { cell: site, species: sp }, &cols, sy, &body, 1.0).0;
                assert!(close(f, s), "mouth ({cx}, {cz}) standing {sy}: field strip {f} against the stand's {s}");
                let band = body.mouth_layers(sy, V);
                let both = band.contains(&rows[0]) && band.contains(&rows[1]);
                if (cx, cz) == (i64::from(x), z) && both {
                    assert!(close(f, 0.6), "own column, both rows: {f}, by hand 0.6");
                    own_both += 1;
                }
                if (cx, cz) == (i64::from(x) + 2, z) && band.contains(&rows[0]) {
                    assert!(close(f, 1.0), "two columns off, the mat alone: {f}, by hand 1");
                    beside += 1;
                }
            }
        }
    }
    assert!(own_both > 0 && beside > 0, "fixture: no height put both rows {rows:?} in the band ({own_both}) or the mat beside it ({beside}); bands {:?}", (0..8).map(|y| body.mouth_layers(y, V)).collect::<Vec<_>>());
}

// ------------------------------------------------------------------ the live grid

/// A seeded world for the live grid with wide discs: stepped ground, woody stands, covers
/// of all three species whose discs reach 1–2 cells (some at the `x` wrap and the `z`
/// edges), and browsers.
fn wide_landscape(seed_: u64) -> (World, Flora, Fauna) {
    let (w, d) = (20u32, 6u32);
    let mut rng = Rng(seed_);
    let heights: Vec<u32> = (0..w * d).map(|_| 1 + rng.below(3) as u32).collect();
    let world = terrain(w, d, |x, z| heights[(z * w + x) as usize]);
    let mut flora = Flora::new(covers(true, [0.6 * V, 2.7 * V], None));
    let mut spots: Vec<(u32, u32)> = vec![(0, 0), (19, 5), (19, 2), (0, 5)];
    for _ in 0..16 {
        spots.push((rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32));
    }
    for (k, &(x, z)) in spots.iter().enumerate() {
        let sp = [Plant::Springturf, Plant::Velvetpad, Plant::Stonecushion, Plant::Bloomcrown, Plant::Springturf][k % 5];
        let sc = flora.config().species(sp);
        let wood = sc.alive_min.max((0.4 + 0.6 * (rng.below(1000) as f64 / 1000.0)) * sc.wood_max);
        let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species: sp, wood });
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    for k in 0..4 {
        let (x, z) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
        fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: k as f64 });
    }
    (world, flora, fauna)
}

/// **The live grid follows wide field discs as a fresh build would** (GROUNDCOVER-PARITY
/// (1), plan §3.6). Through a bite that strips a cell at the `x` wrap (its disc spans both
/// ends of the strip), one that strips a cell in the middle, a cell cleared, a cover seeded
/// and a woody stand seeded beside field cells (a stand's dirty columns under field discs),
/// and four plant steps, at one thread and three, every cell, pool top, body and ray of the
/// patched grid reads as the one-pass build ([`crate::cone_speed_tests::assert_live_is_fresh`]),
/// and the strips are patches, not rebuilds.
///
/// Catches: a changed field cell re-laying only its own column (its disc's other columns
/// keep the stale class); a stand's dirty column re-laid without the field cells whose discs
/// cover it; the dirty box not wrapping in `x`.
#[test]
fn the_live_grid_follows_wide_field_discs_as_a_fresh_build() {
    for (seed_, threads) in [(0x5eed_0004u64, 1usize), (0x5eed_0005, 3)] {
        let (mut world, mut flora, fauna) = wide_landscape(seed_);
        flora.step_with(&mut world, threads);
        let mut live = senses::LiveGrid::default();
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        let all = 0..=i64::from(H);
        // The wrap cell first, then one in the middle with a disc at least a cell wide.
        let pick = |flora: &Flora, wrap: bool| -> Option<(Site, Plant)> {
            let fv = flora.view();
            fv.field
                .cells()
                .iter()
                .filter(|c| fv.field.edible_at(fv.config, c.site) > 0.0)
                .filter(|c| cubarium_voxel_flora::GroundCover::shown_of(fv.config, c).is_some_and(|s| s.reach2 >= 1))
                .find(|c| (c.site.x == 0 || c.site.x == 19) == wrap)
                .map(|c| (c.site, c.stocks[0].species))
        };
        for wrap in [true, false] {
            let (site, sp) = pick(&flora, wrap).expect("fixture: a wide field cell with edible stock");
            let r0 = live.rebuilds;
            assert!(flora.take_field_foliage(site, sp, 1e9, &all).is_some());
            crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
            assert_eq!(live.rebuilds, r0, "a strip at {site:?} rebuilt the grid: {live:?}");
        }
        let gone = flora.view().field.cells()[0].site;
        assert!(flora.apply(&world, FloraCommand::Clear { x: i64::from(gone.x), z: gone.z }));
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        let bare = (0..20u32)
            .flat_map(|x| (0..6u32).map(move |z| (x, z)))
            .find(|&(x, z)| {
                let fv = flora.view();
                fv.field.column(x).iter().all(|c| c.site.z != z) && fv.stands.iter().all(|s| (s.site.x, s.site.z) != (x, z))
            })
            .expect("a bare column");
        let wood = flora.config().species(Plant::Velvetpad).wood_max;
        seed(&mut flora, &world, bare.0, bare.1, Plant::Velvetpad, wood);
        crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        // A woody seedling on a face a field cell holds: its columns are dirty under the
        // field cell's disc and the cells around.
        let under = flora.view().field.cells().iter().map(|c| c.site).find(|s| s.x > 1 && s.x < 18).expect("a field cell");
        let tiny = 2.0 * flora.config().species(Plant::Bloomcrown).alive_min;
        if flora.apply(&world, FloraCommand::Seed { x: i64::from(under.x), z: under.z, species: Plant::Bloomcrown, wood: tiny }) {
            crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        }
        for _ in 0..4 {
            flora.step_with(&mut world, threads);
            crate::cone_speed_tests::assert_live_is_fresh(&mut live, &world, &flora, &fauna, threads);
        }
        assert!(live.patches > live.rebuilds, "seed {seed_}: the patch path hardly ran ({live:?})");
    }
}
