//! COVER-DRAPE-TESTS: an independent pass over grass hung over the gentle slope steps
//! (`[render.meadow] cover_drape`, `design/flora.md` "Latticevine", Wrysk 2026-12-14).
//!
//! Requirements: where soil holds at a riser face (`VoxelView::soil_holds`), a tread's ground
//! cover is drawn down over the riser below its edge; walls are left alone. Drawing only. The
//! default is hang and `off` draws exactly today's cells. The riser takes the tread's own cover
//! (species, density, state); the tread cells win where they overlap a drape; no drape cell is in
//! solid ground. The marks follow a dig within the slope's reach (3 voxels) at the next feed.
//!
//! Oracles: hand-laid worlds whose risers are worked out by hand (and checked against the soil
//! rule itself as a fixture check), today's face reader ([`read`], which the change left alone),
//! drawn voxels decoded from the built bricks, and the voxel crate's slope-query counter. The
//! faces come through the hosted app's route: the snapshot copier switched as `hosted.rs` does.
use super::*;
use crate::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium_gpu::fine::word_voxel;
use cubarium_voxel::profile::{self, Count};
use cubarium_voxel::{Command, Config, Material, Topology, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CoverStock, FieldCell, Flora, GroundCover};
use std::collections::{BTreeMap, BTreeSet};

/// A world `w × h × d` whose column `(x, z)` is soil up to `base + rise(x, z)`.
fn ground(w: u32, h: u32, d: u32, topology: Topology, base: u32, rise: impl Fn(u32, u32) -> u32) -> World {
    let mut world = World::empty(Config { width: w, height: h, depth: d, topology, ..Config::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 0..=base + rise(x, z) {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A grown stock of `species`: `cover` of the face, its base at the species' most and its foliage
/// at `fill` of its cap, `cured` or green.
fn stock(config: &FloraConfig, species: Species, cover: f64, fill: f64, cured: bool) -> CoverStock {
    let sc = config.species(species);
    let wood = sc.wood_max * cover;
    CoverStock {
        species, cover, wood, foliage: fill * sc.alpha * wood, reserve: 0.0, mineral: 0.0, aeration_stress: 0.0,
        cured, dry_s: 0.0, defence: 0.0, light: 0.0, moisture: 1.0, water_m3: 0.0, parcel: 0.0,
    }
}

/// A field of one-face cells, `(site, stock)` each, loaded like a save.
fn field(cells: Vec<(Site, CoverStock)>) -> GroundCover {
    let mut cells: Vec<FieldCell> = cells.into_iter().map(|(site, s)| FieldCell { site, faces: 1, stocks: vec![s] }).collect();
    cells.sort_by_key(|c| c.site);
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

/// The hosted app's copier over one world, switched as `hosted.rs` switches it.
struct Fed {
    world: World,
    flora: Flora,
    fauna: Fauna,
    copier: SnapshotCopier,
    snap: PackSnapshot,
}

impl Fed {
    fn new(world: World, way: CoverDrape) -> Fed {
        let mut copier = SnapshotCopier::new(1);
        copier.set_cover_looks(true);
        copier.set_cover_drape(way);
        Fed::with(world, copier)
    }

    fn with(world: World, copier: SnapshotCopier) -> Fed {
        Fed { world, flora: Flora::new(FloraConfig { step_every: 10, ..FloraConfig::default() }),
            fauna: Fauna::new(FaunaConfig::default()), copier, snap: PackSnapshot::default() }
    }

    /// One fill at flora tick `tick` (a plant step every 10): the cover faces handed on.
    fn fill(&mut self, f: &GroundCover, tick: u64) -> Arc<CoverFaces> {
        let view = FloraView { field: f, tick, ..self.flora.view() };
        self.copier.fill(&self.world.view(), view, self.fauna.view(), &mut self.snap);
        self.snap.cover_faces().expect("the cover looks are on")
    }

    /// Today's faces for the same field: the face reader the change left alone, never marked.
    fn plain(&self, f: &GroundCover, tick: u64) -> CoverFaces {
        read(&self.world.view(), FloraView { field: f, tick, ..self.flora.view() })
    }
}

/// Each face's draped sides by `(x, z)`, only those with any.
fn marks(faces: &CoverFaces) -> BTreeMap<(u32, u32), u8> {
    faces.faces.iter().filter(|f| f.drape_sides() != 0).map(|f| ((f.face.site.x, f.face.site.z), f.drape_sides())).collect()
}

/// Every voxel a brick's finest level draws, in world eighths (x and z unwrapped, from the
/// brick's corner), with its colour.
fn drawn(b: &Brick) -> BTreeMap<[i32; 3], [u32; 3]> {
    let l = &b.model.levels[0];
    assert!((l.size - 0.125).abs() < 1e-6, "the finest level is the eighths");
    l.faces.iter().map(|f| {
        let v = word_voxel(f[0]);
        let at = |k: usize| ((b.pos[k] + l.origin[k] + (v[k] as f32 + 0.5) * l.size) * 8.0).floor() as i32;
        ([at(0), at(1), at(2)], b.model.palette[(f[1] & 0xFFF) as usize].base.map(f32::to_bits))
    }).collect()
}

/// The world voxel (unwrapped) of an eighth.
fn voxel(e: [i32; 3]) -> [i32; 3] {
    e.map(|v| v.div_euclid(8))
}

/// The voxels the marked faces draw that today's faces do not, by brick, with their colours.
fn drape_voxels(marked: &CoverFaces, plain: &CoverFaces) -> BTreeMap<BrickKey, BTreeMap<[i32; 3], [u32; 3]>> {
    let a = build(marked, &mut BrickCache::default()).expect("built");
    let b = build(plain, &mut BrickCache::default()).expect("built");
    let before: BTreeMap<BrickKey, BTreeMap<[i32; 3], [u32; 3]>> = b.bricks.iter().map(|x| (x.key, drawn(x))).collect();
    a.bricks.iter().map(|x| {
        let old = before.get(&x.key).cloned().unwrap_or_default();
        (x.key, drawn(x).into_iter().filter(|(p, _)| !old.contains_key(p)).collect())
    }).collect()
}

/// Whether the world voxel `p` (x wrapped, z in the world) is solid ground.
fn solid(world: &World, p: [i32; 3]) -> bool {
    let c = world.config();
    assert!(p[1] >= 0 && p[1] < c.height as i32 && p[2] >= 0 && p[2] < c.depth as i32, "{p:?} is in the world");
    world.view().is_solid(i64::from(p[0]), p[1] as u32, p[2] as u32)
}

// ---- The hillside: a gentle stair beside 8-tall walls ----------------------------------

const W: u32 = 32;
const H: u32 = 28;
const D: u32 = 8;
const BASE: u32 = 10;
/// The row of faces.
const ROW: u32 = 3;

/// A stair of one-voxel risers every three columns rising toward `+x` (x 4..16), a landing,
/// a plateau 8 voxels above the landing (x 20..26), and the landing's height again.
fn rise(x: u32) -> u32 {
    match x {
        0..4 => 0,
        4..16 => (x - 4) / 3,
        16..20 => 3,
        20..26 => 11,
        _ => 3,
    }
}

fn top(x: u32) -> u32 {
    BASE + rise(x)
}

fn hillside() -> World {
    ground(W, H, D, Topology::Ring, BASE, |x, _| rise(x))
}

/// Full green springturf on the top of every column `x` in `xs`, along [`ROW`].
fn turf(xs: impl Iterator<Item = u32>) -> GroundCover {
    let c = FloraConfig::default();
    field(xs.map(|x| (Site { x, y: top(x), z: ROW }, stock(&c, Species::Springturf, 1.0, 1.0, false))).collect())
}

/// By hand: the treads at x 7, 10 and 13 each drop one voxel on their `-x` side (bit 1); the
/// plateau's edge treads at x 20 (`-x`) and 25 (`+x`) drop eight; every other side of the row
/// is closed (the ground is the same along z).
fn gentle_risers() -> BTreeMap<(u32, u32), u8> {
    [7, 10, 13].into_iter().map(|x| ((x, ROW), 0b0010)).collect()
}

/// Fixture check: the soil rule itself reads the stair's risers as holding and the plateau's
/// edges as walls (so the expectations below follow the requirement, not a reading of mine).
fn check_hillside_fixture(world: &World) {
    let v = world.view();
    for x in [7, 10, 13] {
        assert!(v.soil_holds(x, top(x), ROW, (-1, 0, 0)), "fixture: the stair's riser below x {x} is gentle");
    }
    assert!(!v.soil_holds(20, top(20), ROW, (-1, 0, 0)), "fixture: the plateau's west edge is a wall");
    assert!(!v.soil_holds(25, top(25), ROW, (1, 0, 0)), "fixture: the plateau's east edge is a wall");
}

/// **1. The default is hang, and `off` draws exactly today's cells.** Through `load_config`
/// and the copier switched as `hosted.rs` switches it: a config with no `cover_drape` key (empty,
/// or other meadow keys) loads hang and drapes the stair's risers as hang; `off` hands on today's
/// faces (the unchanged face reader's) and builds today's bricks, model for model; `fold`
/// loads as fold; an unknown mode is refused. Rejects a default left at off or at the enum's
/// first variant, a default that stops at the config, and an off that still marks or adds cells.
#[test]
fn the_default_config_hangs_and_off_draws_todays_cells() {
    let dir = Scratch::new("default");
    let fed_with = |cfg: &crate::voxel::VoxelConfig| {
        let mut copier = SnapshotCopier::new(1);
        copier.set_cover_looks(cfg.render.meadow.cover_looks);
        copier.set_cover_drape(cfg.render.meadow.cover_drape);
        Fed::with(hillside(), copier)
    };
    let f = turf(4..26);
    for text in ["", "[render.meadow]\nsheen = 0.5\n"] {
        let cfg = dir.load(text).unwrap_or_else(|e| panic!("{text:?} loads: {e:#}"));
        assert_eq!(cfg.render.meadow.cover_drape, CoverDrape::Hang, "{text:?}: no cover_drape key means hang");
        assert!(cfg.render.meadow.cover_looks, "the cover looks are on by default (the drape draws through them)");
        let mut fed = fed_with(&cfg);
        let faces = fed.fill(&f, 0);
        assert_eq!(marks(&faces), gentle_risers(), "{text:?}: the default drapes the gentle risers");
        assert!(faces.faces.iter().filter(|f| f.drape_sides() != 0).all(|f| f.drape_way() == CoverDrape::Hang));
    }

    let off = dir.load("[render.meadow]\ncover_drape = \"off\"\n").expect("off loads");
    assert_eq!(off.render.meadow.cover_drape, CoverDrape::Off);
    let mut fed = fed_with(&off);
    let faces = fed.fill(&f, 0);
    let today = fed.plain(&f, 0);
    assert_eq!(faces.faces, today.faces, "off: today's faces, no mark");
    let (a, b) = (build(&faces, &mut BrickCache::default()).expect("built"), build(&today, &mut BrickCache::default()).expect("built"));
    assert_eq!(a.bricks.len(), b.bricks.len());
    for (x, y) in a.bricks.iter().zip(&b.bricks) {
        assert_eq!(x.key, y.key);
        assert_eq!(*x.model, *y.model, "off: brick {:?} draws today's model", x.key);
    }
    // The same faces built with the default drape do add cells (the comparison can see one).
    let mut hung = Fed::new(hillside(), CoverDrape::Hang);
    let hung = hung.fill(&f, 0);
    assert!(drape_voxels(&hung, &today).values().any(|v| !v.is_empty()), "the hang adds cells to these faces");

    let fold = dir.load("[render.meadow]\ncover_drape = \"fold\"\n").expect("fold loads");
    assert_eq!(fold.render.meadow.cover_drape, CoverDrape::Fold);
    assert!(dir.load("[render.meadow]\ncover_drape = \"drip\"\n").is_err(), "an unknown mode is refused, not read as a default");
}

/// **2. Only gentle risers.** On one hillside, the stair's one-voxel risers are draped (the side
/// that drops, and only it) and the 8-tall walls of the plateau beside it are not; every drawn
/// drape voxel is open air in front of a gentle riser or on its lip, never in solid ground and
/// never in front of a wall. Rejects draping every open side, draping by drop height alone the
/// wrong way, the wrong side bit, and drape cells placed into the ground or the wall's foot.
#[test]
fn a_gentle_stair_is_draped_and_the_walls_beside_it_are_not() {
    let world = hillside();
    check_hillside_fixture(&world);
    let f = turf(4..26);
    let mut fed = Fed::new(world, CoverDrape::Hang);
    let faces = fed.fill(&f, 0);
    assert_eq!(marks(&faces), gentle_risers());
    let today = fed.plain(&f, 0);
    // The air in front of each gentle riser, and the air over its tread (the lip).
    let mut allowed = BTreeSet::new();
    for x in [7i32, 10, 13] {
        let y = top(x as u32) as i32;
        allowed.insert([x - 1, y, ROW as i32]);
        allowed.insert([x, y + 1, ROW as i32]);
    }
    let mut n = 0;
    for (key, cells) in drape_voxels(&faces, &today) {
        for p in cells.keys().map(|&e| voxel(e)) {
            n += 1;
            assert!(!solid(&fed.world, p), "brick {key:?}: a drape voxel {p:?} in solid ground");
            assert!(allowed.contains(&p), "brick {key:?}: a drape voxel {p:?} away from the gentle risers (walls at x 19 and 26)");
        }
    }
    assert!(n > 0, "the stair's risers draw drape cells");
}

/// **3. A dig while the world runs.** Fills at successive plant steps of the same copier: a dig
/// 4 voxels across from the riser (outside the slope's reach of every face) leaves the marks
/// as they were and reads no slope again; a dig in front of the stair's lowest riser that
/// turns it into the lip of an 8-deep cut, leaving the air in front of it open, takes its mark
/// at the next feed while the other risers keep theirs. Rejects verdicts kept after the
/// terrain moved within reach (the riser would still drape over a cliff), and a far dig that
/// re-reads or moves the marks.
#[test]
fn a_dig_within_the_risers_reach_changes_its_mark_at_the_next_feed_and_one_beyond_it_does_not() {
    profile::set_fine(true);
    let slope_reads = || profile::count(Count::SlopeQueries);
    let mut fed = Fed::new(hillside(), CoverDrape::Hang);
    let f = turf(4..26);
    let m0 = marks(&fed.fill(&f, 0));
    assert_eq!(m0, gentle_risers());
    let n = slope_reads();
    assert_eq!(marks(&fed.fill(&f, 10)), m0, "the next plant step, nothing moved");
    assert_eq!(slope_reads(), n, "nothing moved: no slope read again");
    // The far dig: under the ground at x 7, z 7 (rows 8..=10), four voxels across from the row.
    for y in 8..=10 {
        fed.world.apply(Command::SetMaterial { x: 7, y, z: 7, material: Material::Air });
    }
    assert_eq!(marks(&fed.fill(&f, 20)), m0, "a dig beyond every face's reach leaves the marks alone");
    assert_eq!(slope_reads(), n, "a dig beyond every face's reach reads no slope");
    // The near dig: x 2..=6, rows 3..=10, every z: the ground in front of the riser below x 7
    // falls eight voxels; the air at (6, 11) in front of it stays air. 320 cells.
    for z in 0..D {
        for x in 2..=6 {
            for y in 3..=BASE {
                fed.world.apply(Command::SetMaterial { x, y, z, material: Material::Air });
            }
        }
    }
    let v = fed.world.view();
    assert!(!v.soil_holds(7, top(7), ROW, (-1, 0, 0)), "fixture: the riser below x 7 is a cut's lip now");
    assert!(v.soil_holds(10, top(10), ROW, (-1, 0, 0)), "fixture: the riser below x 10 is still gentle");
    let f = turf(7..26); // the dug treads' cover is gone with their ground
    let m = marks(&fed.fill(&f, 30));
    let mut want = gentle_risers();
    want.remove(&(7, ROW));
    assert_eq!(m, want, "the dug riser loses its drape at the next feed, the others keep theirs");
    assert!(slope_reads() > n, "the dug riser's soil was read again");
}

/// **4. The copier's switch order gives the same cells.** `set_cover_drape` before or after
/// `set_cover_looks`, and the looks switched off and on again after the drape was set, hand on
/// the same marked faces, for every way; the way not the default shows (fold, off). Rejects a
/// drape way dropped when the looks' reader is made after it, or reset to the default when the
/// looks are switched again.
#[test]
fn the_copiers_switch_order_gives_the_same_faces() {
    let f = turf(4..26);
    for way in [CoverDrape::Off, CoverDrape::Hang, CoverDrape::Fold] {
        let mut after = SnapshotCopier::new(1);
        after.set_cover_looks(true);
        after.set_cover_drape(way);
        let mut before = SnapshotCopier::new(1);
        before.set_cover_drape(way);
        before.set_cover_looks(true);
        let mut again = SnapshotCopier::new(1);
        again.set_cover_drape(way);
        again.set_cover_looks(true);
        again.set_cover_looks(false);
        again.set_cover_looks(true);
        let faces: Vec<Vec<CoverFace>> = [after, before, again].into_iter()
            .map(|c| Fed::with(hillside(), c).fill(&f, 0).faces.clone())
            .collect();
        assert_eq!(faces[0], faces[1], "{way:?}: the drape set after or before the looks");
        assert_eq!(faces[0], faces[2], "{way:?}: the looks switched off and on again keep the drape");
        let got = BTreeMap::from_iter(faces[0].iter().filter(|f| f.drape_sides() != 0).map(|f| ((f.face.site.x, f.face.site.z), (f.drape_sides(), f.drape_way()))));
        let want: BTreeMap<_, _> = if way == CoverDrape::Off {
            BTreeMap::new()
        } else {
            gentle_risers().into_iter().map(|(k, s)| (k, (s, way))).collect()
        };
        assert_eq!(got, want, "{way:?}: the risers drawn this way");
    }
}

// ---- One riser between two flat treads ------------------------------------------------

/// A 16-wide world, soil to row 2 and one more row on x 4..12: risers below x 4 (`-x`) and
/// x 11 (`+x`). The tread tested is x 11 (brick 8), its riser's air (12, 3).
fn step() -> World {
    ground(16, 10, 8, Topology::Ring, 2, |x, _| u32::from((4..12).contains(&x)))
}

const UP: Site = Site { x: 11, y: 3, z: 3 };
const LOW: Site = Site { x: 12, y: 2, z: 3 };

/// The drape voxels of `cells` on the one tread `UP` (no lower tread face), checked to sit in
/// its riser's air or on its lip and in no solid ground, by brick.
fn drape_of(cells: Vec<(Site, CoverStock)>) -> (BTreeMap<BrickKey, BTreeMap<[i32; 3], [u32; 3]>>, CoverFaces) {
    let f = field(cells);
    let mut fed = Fed::new(step(), CoverDrape::Hang);
    let faces = fed.fill(&f, 0);
    let today = fed.plain(&f, 0);
    let d = drape_voxels(&faces, &today);
    for p in d.values().flat_map(|c| c.keys()).map(|&e| voxel(e)) {
        assert!(p == [12, 3, 3] || p == [11, 4, 3], "a drape voxel {p:?} off the riser's air and lip");
        assert!(!solid(&fed.world, p));
    }
    (d, today)
}

fn colours_of(cells: &BTreeMap<[i32; 3], [u32; 3]>) -> BTreeSet<[u32; 3]> {
    cells.values().copied().collect()
}

/// **5. The riser takes the tread's own cover, density and state.** A velvetpad or
/// stonecushion tread drapes in its own species' brick; a green and a cured springturf tread
/// drape only colours their own tread draws, and the cured drape colours are not the green
/// tread's (straw over the riser of a cured slope); a grazed tread (a third of the cover, a
/// third of the foliage) drapes fewer cells than a full one. Rejects a drape always drawn as
/// springturf, in the species' green whatever its state, or at full density.
#[test]
fn a_moss_tread_drapes_moss_and_a_cured_or_grazed_tread_drapes_in_its_own_state() {
    let c = FloraConfig::default();
    let s = step();
    assert!(s.view().soil_holds(UP.x, UP.y, UP.z, (1, 0, 0)), "fixture: the riser below x 11 is gentle");

    for (look, species) in [(1u8, Species::Velvetpad), (2, Species::Stonecushion)] {
        let (d, _) = drape_of(vec![(UP, stock(&c, species, 1.0, 1.0, false))]);
        let keys: Vec<_> = d.iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| *k).collect();
        assert_eq!(keys, vec![BrickKey::of(usize::from(look), UP)], "{species:?}: the drape is drawn in its own brick");
    }

    // The tread's own colours: today's build of the same face.
    let own = |cells: Vec<(Site, CoverStock)>| -> BTreeSet<[u32; 3]> {
        let mut fed = Fed::new(step(), CoverDrape::Off);
        let f = field(cells);
        let faces = fed.fill(&f, 0);
        let built = build(&faces, &mut BrickCache::default()).expect("built");
        built.bricks.iter().flat_map(|b| drawn(b).into_values()).collect()
    };
    let green = vec![(UP, stock(&c, Species::Springturf, 1.0, 1.0, false))];
    let cured = vec![(UP, stock(&c, Species::Springturf, 1.0, 1.0, true))];
    let (dg, _) = drape_of(green.clone());
    let (dc, _) = drape_of(cured.clone());
    let key = BrickKey::of(0, UP);
    let (dg, dc) = (&dg[&key], &dc[&key]);
    assert!(!dg.is_empty() && !dc.is_empty(), "both treads drape");
    let (own_green, own_cured) = (own(green), own(cured));
    assert!(colours_of(dg).is_subset(&own_green), "the green drape takes the green tread's colours");
    assert!(colours_of(dc).is_subset(&own_cured), "the cured drape takes the cured tread's colours");
    assert!(!colours_of(dc).is_subset(&own_green), "the cured drape is not drawn in the green tread's colours");

    let (dz, _) = drape_of(vec![(UP, stock(&c, Species::Springturf, 1.0 / 3.0, 1.0 / 3.0, false))]);
    let grazed = dz.get(&key).map_or(0, BTreeMap::len);
    assert!(grazed < dg.len(), "a grazed tread drapes fewer cells ({grazed}) than a full one ({})", dg.len());
}

/// **The tread cells win where a drape meets them.** A cured tread over a green lower tread
/// (different colours, so a drape cell drawn over a tread cell would show): every voxel today's
/// build draws keeps its colour with the drape on, and the drape still adds cells.
#[test]
fn the_lower_treads_own_cells_win_where_the_drape_meets_them() {
    let c = FloraConfig::default();
    let f = field(vec![(UP, stock(&c, Species::Springturf, 1.0, 1.0, true)), (LOW, stock(&c, Species::Springturf, 1.0, 1.0, false))]);
    let mut fed = Fed::new(step(), CoverDrape::Hang);
    let faces = fed.fill(&f, 0);
    assert_eq!(marks(&faces), BTreeMap::from([((UP.x, UP.z), 0b0001)]), "only the upper tread drapes, over +x");
    let today = fed.plain(&f, 0);
    let a = build(&faces, &mut BrickCache::default()).expect("built");
    let b = build(&today, &mut BrickCache::default()).expect("built");
    let (mut kept, mut added) = (0, 0);
    for brick in &b.bricks {
        let now = drawn(a.bricks.iter().find(|x| x.key == brick.key).expect("the brick is still built"));
        let was = drawn(brick);
        for (p, colour) in &was {
            if let Some(c) = now.get(p) {
                assert_eq!(c, colour, "brick {:?}: the tread's cell at {p:?} was drawn over", brick.key);
                kept += 1;
            }
        }
        added += now.keys().filter(|p| !was.contains_key(*p)).count();
    }
    assert!(kept > 0 && added > 0, "kept {kept}, added {added}");
}

// ---- Seams ------------------------------------------------------------------------------

/// **6a. A riser on the wrapped x edge is draped once.** A 16-wide ring whose upper tread
/// wraps across `x` 15 | 0, both ways round: exactly one face marks the seam's riser (the upper
/// tread, on the side toward the seam), and its drape is drawn by its own brick into the seam's
/// air (unwrapped past the edge) or on its lip, never into the ground. Rejects a seam riser
/// missed (x not wrapped in the air or slope reading), marked from both treads, or drawn into
/// the lower tread's solid column.
#[test]
fn a_riser_on_the_wrapped_x_edge_is_draped_once() {
    let c = FloraConfig::default();
    // (high columns, the seam's upper tread and its side bit, its riser's air unwrapped,
    //  the mid riser's tread and side bit)
    let cases = [(8..16, 15u32, 0b0001u8, 16i32, 8u32, 0b0010u8), (0..8, 0, 0b0010, -1, 7, 0b0001)];
    for (high, seam, bit, air_x, mid, mid_bit) in cases {
        let h = high.clone();
        let world = ground(16, 10, 8, Topology::Ring, 2, move |x, _| u32::from(h.contains(&x)));
        let y = |x: u32| 2 + u32::from(high.contains(&x));
        let f = field((0..16).map(|x| (Site { x, y: y(x), z: 3 }, stock(&c, Species::Springturf, 1.0, 1.0, false))).collect());
        let mut fed = Fed::new(world, CoverDrape::Hang);
        let faces = fed.fill(&f, 0);
        assert_eq!(marks(&faces), BTreeMap::from([((seam, 3), bit), ((mid, 3), mid_bit)]), "seam tread {seam}: one mark per riser");
        let today = fed.plain(&f, 0);
        let d = drape_voxels(&faces, &today);
        let seam_key = BrickKey::of(0, Site { x: seam, y: 3, z: 3 });
        let lip = [seam as i32, 4, 3];
        let front = [air_x, 3, 3];
        let mut at_seam = 0;
        for (key, cells) in &d {
            for p in cells.keys().map(|&e| voxel(e)) {
                assert!(!solid(&fed.world, p), "{key:?}: {p:?} in solid ground");
                if p == front || p == lip {
                    assert_eq!(*key, seam_key, "the seam's drape drawn by another brick");
                    at_seam += usize::from(p == front);
                }
                // The seam's air, wrapped, belongs to the seam drape only (never drawn at both ends).
                assert!(p[0].rem_euclid(16) != air_x.rem_euclid(16) || p == front, "{key:?}: {p:?} draws the seam's air from the other end");
            }
        }
        assert!(at_seam > 0, "seam tread {seam}: its riser is draped");
    }
}

/// **6b. A riser at the closed z wall does not reach outside.** A ring 8 deep whose upper
/// tread is z 0..4: the tread at z 0 (its `-z` past the wall) and the low tread at z 7 (its
/// `+z` past the wall) are not draped, the riser at z 3 | 4 is, and no drape cell of either way
/// lies outside z 0..8. Control: the same ground on a torus (z wraps) does drape z 0 over its
/// `-z` side, so the ring's answer is not an accident of the fixture.
#[test]
fn a_riser_at_the_closed_z_wall_does_not_reach_outside() {
    let c = FloraConfig::default();
    let rise = |_: u32, z: u32| u32::from(z < 4);
    let f = field((0..8).map(|z| (Site { x: 5, y: 2 + rise(0, z), z }, stock(&c, Species::Springturf, 1.0, 1.0, false))).collect());
    for way in [CoverDrape::Hang, CoverDrape::Fold] {
        let mut fed = Fed::new(ground(16, 10, 8, Topology::Ring, 2, rise), way);
        let faces = fed.fill(&f, 0);
        assert_eq!(marks(&faces), BTreeMap::from([((5, 3), 0b0100)]), "{way:?}: only the inner riser, over +z");
        let today = fed.plain(&f, 0);
        let mut n = 0;
        for (key, cells) in drape_voxels(&faces, &today) {
            for e in cells.keys() {
                n += 1;
                assert!((0..64).contains(&e[2]), "{way:?} {key:?}: a drape cell at z eighth {} outside the world", e[2]);
                assert!(!solid(&fed.world, voxel(*e)), "{way:?}: {e:?} in solid ground");
            }
        }
        assert!(n > 0, "{way:?}: the inner riser draws cells");
    }
    let mut torus = Fed::new(ground(16, 10, 8, Topology::Torus, 2, rise), CoverDrape::Hang);
    assert_eq!(marks(&torus.fill(&f, 0)), BTreeMap::from([((5, 0), 0b1000), ((5, 3), 0b0100)]), "control: on a torus z 0 drapes over z 7");
}

/// **7. With the drape off, no slope is read.** The voxel crate's own slope-query counter over a
/// fill of the hillside: off reads none; hang, on the same faces, reads some (the counter is
/// live). Rejects an off that still asks the soil rule and only hides the marks.
#[test]
fn with_the_drape_off_no_slope_is_read() {
    profile::set_fine(true);
    let f = turf(4..26);
    let n = profile::count(Count::SlopeQueries);
    let faces = Fed::new(hillside(), CoverDrape::Off).fill(&f, 0);
    assert!(marks(&faces).is_empty());
    assert_eq!(profile::count(Count::SlopeQueries), n, "off: no slope read");
    let faces = Fed::new(hillside(), CoverDrape::Hang).fill(&f, 0);
    assert_eq!(marks(&faces), gentle_risers());
    assert!(profile::count(Count::SlopeQueries) > n, "control: the hang reads the risers' slopes");
}

/// A scratch folder of this test's own on the build drive (never /tmp), removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = crate::manifest_dir().join("../../target/test-scratch").join(format!("cover-drape-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn load(&self, text: &str) -> anyhow::Result<crate::voxel::VoxelConfig> {
        let file = self.0.join("drape.toml");
        std::fs::write(&file, text).unwrap();
        crate::voxel::load_config(&file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
