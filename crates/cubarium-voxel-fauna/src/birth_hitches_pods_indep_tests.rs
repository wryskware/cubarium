//! **BIRTH-HITCHES, independent pass: the rimlings' lift searches** (mounted in `pods`).
//!
//! R1: the rewritten [`hosts_near`] (and [`Found::search`] with the vine-face index) is the
//! search as it stood at 9495f21ec, copied below as `base_*` with the private helpers it used:
//! the same candidates in the same order, every field to the bit, and the same work count, over
//! many query points and reaches in a scene with several stands on one site, a fungus, a stand
//! stripped bare, stands on the x seam and at both z edges, a vine with leafy and bare faces and
//! an underside face, a dormant vine, two vines whose candidates tie in distance, a ground-cover
//! patch, reaches exactly at a host, a reach of 0 and non-finite reaches.
//!
//! R2: through the real pod step ([`step_ecology`] with [`step_motion`] between), the world at
//! pool threads 1 (every search fresh) and at 2 and 8 (lifts read ahead, brought up to date) is
//! the same: the saved animal layer, the encoded plant layer and the rimling's books, after
//! every round. The first step of each scene has every pod due to lift, earlier pods eat from a
//! stand and a vine that later pods' searches hold, two pods share one point, a pod sits under
//! the vine's overhang (its underside face nearest), and in the second scene a patch is eaten
//! before a later lift. Expectations are the one-thread twin's own bytes, never a number.

use super::*;
use crate::{Fauna, FaunaConfig};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, FaceDir, FloraConfig, Species as Plant, Stand, VineSeed};

const V: f64 = 0.25;

// ------------------------------------------------------------------ the base search (9495f21ec)

fn base_centre(site: Site, v: f64) -> (f64, f64) {
    ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v)
}

fn base_leafy_stand(fv: &FloraView<'_>, s: &Stand) -> bool {
    s.place != FaceLayer::Fungus && fv.config.species(s.species).trophic == cubarium_voxel_flora::Trophic::Photo && fv.edible_foliage(s) > 0.0
}

fn base_stand_hosts(fv: &FloraView<'_>, s: &Stand) -> bool {
    s.species == crate::larva::STAND_HOST && s.profile_stage >= 1 && fv.edible_foliage(s) > 0.0
}

fn base_hosts_stand(t: &Larva, fv: &FloraView<'_>, s: &Stand) -> bool {
    if t.any_leafy_host { base_leafy_stand(fv, s) } else { base_stand_hosts(fv, s) }
}

fn base_crown_band(fv: &FloraView<'_>, s: &Stand) -> Option<(f64, f64)> {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for l in fv.layers(s) {
        if l.stock > 0.0 {
            low = low.min(l.band_m[0]);
            high = high.max(l.band_m[1]);
        }
    }
    (low.is_finite() && high.is_finite()).then_some((low, high))
}

fn base_host_point(view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, key: LarvaHost, site: Site, anchor: Option<VineFace>) -> [f64; 3] {
    let v = view.config.voxel_m;
    let (x, z) = base_centre(site, v);
    let g = crate::surface_m(site.y, v);
    let (lo, hi) = (g + cfg.band_min_m.max(0.0), g + cfg.band_max_m.max(cfg.band_min_m.max(0.0)));
    match key {
        LarvaHost::Stand(id) => {
            let y = fv.stands_on(site).iter().find(|s| s.id == id).and_then(|s| base_crown_band(fv, s)).map_or(lo, |(a, b)| 0.5 * (a + b));
            [x, y.clamp(lo, hi), z]
        }
        LarvaHost::Vine(_) => match anchor {
            Some(f) => {
                let (dx, dy, dz) = f.dir.offset();
                let c = crate::larva::face_centre(f, v);
                [c.0 + 0.5 * v * dx as f64, c.1 + 0.5 * v * dy as f64, c.2 + 0.5 * v * dz as f64]
            }
            None => [x, lo, z],
        },
        LarvaHost::Field { .. } => [x, lo, z],
    }
}

/// `hosts_near` at 9495f21ec, verbatim but for the helpers' names.
fn base_hosts_near(view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &RimlingConfig, t: &Larva, p: [f64; 3], reach: f64, work: &mut u64) -> Vec<Cand> {
    let mut out: Vec<Cand> = Vec::new();
    let c = view.config;
    let v = c.voxel_m;
    if !(reach >= 0.0) || !reach.is_finite() || !(v > 0.0) || c.width == 0 || c.depth == 0 {
        return out;
    }
    let ring = c.wrap_m();
    let wrap = c.wrap();
    let r_cols = (reach / v).ceil() as u32 + 1;
    let cx = wrap.x((p[0] / v).floor() as i64);
    let Some(cz) = wrap.z(((p[2] / v).floor() as i64).clamp(0, i64::from(c.depth) - 1)) else { return out };
    let xs = wrap.x_span(cx, r_cols);
    let zs = wrap.z_span(cz, r_cols);
    let r2 = reach * reach;
    let dist = |q: [f64; 3]| (ring.dist2((p[0], p[2]), (q[0], q[2])) + (q[1] - p[1]) * (q[1] - p[1])).sqrt();
    for run in xs.runs() {
        if run.is_empty() {
            continue;
        }
        let lo = fv.stands.partition_point(|s| s.site.x < run.start);
        let hi = fv.stands.partition_point(|s| s.site.x < run.end);
        for s in fv.stands.range(lo..hi) {
            *work += 1;
            if s.place == FaceLayer::Fungus || !zs.contains(s.site.z) {
                continue;
            }
            let (sx, sz) = base_centre(s.site, v);
            if ring.dist2((p[0], p[2]), (sx, sz)) > r2 || !base_hosts_stand(t, fv, s) {
                continue;
            }
            let key = LarvaHost::Stand(s.id);
            let at = base_host_point(view, fv, cfg, key, s.site, None);
            out.push(Cand { host: key, site: s.site, anchor: None, at, d: dist(at), leaf: fv.edible_foliage(s) });
        }
    }
    if fv.cover.face_count() > 0 {
        let wc = cubarium_voxel_flora::WALL_CELL.max(1);
        let mut cells: Vec<(u32, u32)> = Vec::new();
        for xr in xs.runs() {
            for zr in zs.runs() {
                if xr.is_empty() || zr.is_empty() {
                    continue;
                }
                for gx in xr.start / wc..=(xr.end - 1) / wc {
                    for gz in zr.start / wc..=(zr.end - 1) / wc {
                        cells.push((gx, gz));
                    }
                }
            }
        }
        cells.sort_unstable();
        cells.dedup();
        let mut best: std::collections::BTreeMap<cubarium_voxel_flora::VineId, (f64, VineFace)> = std::collections::BTreeMap::new();
        for (gx, gz) in cells {
            for cf in fv.cover.wall_covered_in_cell(gx, gz) {
                *work += 1;
                if !(cf.leafiness > 0.0) {
                    continue;
                }
                let q = crate::larva::face_centre(cf.face, v);
                let d = dist([q.0, q.1, q.2]);
                if d > reach {
                    continue;
                }
                let e = best.entry(cf.owner).or_insert((d, cf.face));
                if (d, cf.face) < (e.0, e.1) {
                    *e = (d, cf.face);
                }
            }
        }
        let near_m = if t.vine_reach_m > 0.0 { t.vine_reach_m } else { v };
        for (id, (_, face)) in best {
            let Some(vine) = fv.cover.vine(id) else { continue };
            if vine.dormant {
                continue;
            }
            let leaf: f64 = crate::larva::vine_faces_near(view, fv, id, face, near_m).iter().map(|(_, l)| *l).sum();
            let key = LarvaHost::Vine(id);
            let at = base_host_point(view, fv, cfg, key, vine.root, Some(face));
            out.push(Cand { host: key, site: vine.root, anchor: Some(face), at, d: dist(at), leaf });
        }
    }
    let n = crate::larva::patch_cells(t, v);
    if n > 0 && !fv.field.is_empty() {
        let mut keys: std::collections::BTreeMap<(Site, cubarium_voxel_flora::Species), f64> = std::collections::BTreeMap::new();
        for xr in xs.runs() {
            for x in xr {
                for zr in zs.runs() {
                    if zr.is_empty() {
                        continue;
                    }
                    for cell in fv.field.column_window(x, zr.start, zr.end - 1) {
                        *work += 1;
                        let (sx, sz) = base_centre(cell.site, v);
                        let q = [sx, crate::surface_m(cell.site.y, v), sz];
                        let d = dist(q);
                        if d > reach {
                            continue;
                        }
                        for st in &cell.stocks {
                            if st.cover > 0.0 && st.foliage > 0.0 {
                                let e = keys.entry((crate::larva::patch_anchor(cell.site, n), st.species)).or_insert(d);
                                *e = e.min(d);
                            }
                        }
                    }
                }
            }
        }
        for ((anchor, species), d) in keys {
            let cells = crate::larva::patch_cells_of(fv, anchor, species, n);
            *work += cells.len() as u64;
            let leaf: f64 = cells.iter().map(|c| c.edible).sum();
            let Some(top) = cells.iter().max_by(|a, b| a.edible.total_cmp(&b.edible).then(b.site.cmp(&a.site))) else { continue };
            let key = LarvaHost::Field { anchor, species };
            let at = base_host_point(view, fv, cfg, key, top.site, None);
            out.push(Cand { host: key, site: top.site, anchor: None, at, d, leaf });
        }
    }
    out.sort_by(|a, b| a.d.total_cmp(&b.d).then(a.host.cmp(&b.host)));
    out
}

/// A candidate list to the bit.
type Row = (LarvaHost, Site, Option<VineFace>, [u64; 3], u64, u64);

fn rows(c: &[Cand]) -> Vec<Row> {
    c.iter().map(|c| (c.host, c.site, c.anchor, c.at.map(f64::to_bits), c.d.to_bits(), c.leaf.to_bits())).collect()
}

// ------------------------------------------------------------------ fixtures

/// 32 × 16 × 32 at 0.25 m (a ring: x wraps, z has walls), soil rows 1–2 at field capacity, the
/// day off. Rock: wall W1 at (6, 2) rows 1–12 with an overhang at (5, 12, 2); wall W2 at
/// (26, 20) rows 1–8; wall W3 at (16, 28) rows 1–8.
fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 32, height: 16, depth: 32, voxel_m: V, seed: 11, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let water = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * c.voxel_volume();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: water });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for y in 1..=12 {
        w.apply(WorldCommand::SetMaterial { x: 6, y, z: 2, material: Material::Rock });
    }
    w.apply(WorldCommand::SetMaterial { x: 5, y: 12, z: 2, material: Material::Rock });
    for y in 1..=8 {
        w.apply(WorldCommand::SetMaterial { x: 26, y, z: 20, material: Material::Rock });
        w.apply(WorldCommand::SetMaterial { x: 16, y, z: 28, material: Material::Rock });
    }
    w
}

/// fixture: fruit off (so a step moves no fruit), ground cover on as field cells.
fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    c.groundcover_field = true;
    c
}

fn tree(flora: &mut Flora, world: &World, x: i64, z: u32) -> (Site, u64) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree at ({x}, {z})");
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z && s.place == FaceLayer::Plant).expect("the stand");
    (s.site, s.id)
}

fn edible(flora: &Flora, site: Site) -> f64 {
    let fv = flora.view();
    fv.stand_in(site, FaceLayer::Plant).map_or(0.0, |s| fv.edible_foliage(s))
}

/// The vine on W1's −x faces: rows 3–9 leafy but row 6 bare, rows 10–11 bare runners, and the
/// overhang's underside leafy. Its id, the leafy wall faces and the underside face.
fn wall_vine(flora: &mut Flora, world: &World) -> (u64, Vec<VineFace>, VineFace) {
    let first = VineFace::new(6, 3, 2, FaceDir::NegX);
    let id = flora.seed_vine(world, VineSeed { root: Site { x: 5, y: 2, z: 2 }, first, reserve: 100.0, lineage: None }).expect("fixture: the wall vine");
    let mut leafy = vec![first];
    for y in 4..=11 {
        let f = VineFace::new(6, y, 2, FaceDir::NegX);
        let leaf = if y == 6 || y >= 10 { 0.0 } else { 0.5 + 0.05 * f64::from(y) };
        assert!(flora.cover_face(world, id, f, leaf), "fixture: cover {f:?}");
        if leaf > 0.0 {
            leafy.push(f);
        }
    }
    let under = VineFace::new(5, 12, 2, FaceDir::Down);
    assert!(flora.cover_face(world, id, under, 1.0), "fixture: the vine covers the overhang's underside");
    (id, leafy, under)
}

/// Springturf sown over columns `xs` × `zs` as field cells.
fn sow(flora: &mut Flora, world: &World, xs: std::ops::Range<i64>, zs: std::ops::Range<u32>) {
    let wood = flora.config().species(Plant::Springturf).wood_max;
    for z in zs {
        for x in xs.clone() {
            flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Springturf, wood });
        }
    }
}

/// The search scene of R1 (header). Returns the world, the plants and the dormant vine's id.
fn search_scene() -> (World, Flora, u64) {
    let mut world = world();
    let mut fc = flora_config();
    // fixture: any vine stepped dries at once, so the vine seeded before the one plant step is
    // dormant; everything else is put in after that step.
    fc.latticevine.dry_water = 1e9;
    fc.latticevine.wet_water = 2e9;
    fc.latticevine.dry_spell_s = 0.0;
    let mut flora = Flora::new(fc);
    let first = VineFace::new(16, 3, 28, FaceDir::NegX);
    let dormant = flora.seed_vine(&world, VineSeed { root: Site { x: 15, y: 2, z: 28 }, first, reserve: 100.0, lineage: None }).expect("fixture: the vine to go dormant");
    for y in 4..=7 {
        assert!(flora.cover_face(&world, dormant, VineFace::new(16, y, 28, FaceDir::NegX), 1.0), "fixture: the dormant vine's faces");
    }
    for _ in 0..50 {
        if flora.view().cover.vine(dormant).is_some_and(|v| v.dormant) {
            break;
        }
        flora.step(&mut world);
    }
    {
        let fv = flora.view();
        assert!(fv.cover.vine(dormant).is_some_and(|v| v.dormant), "fixture: the vine went dormant");
        assert!(fv.cover.iter().any(|f| f.owner == dormant && f.leafiness > 0.0 && !f.face.dir.is_underside()), "fixture: the dormant vine keeps a leafy wall face");
    }
    // Several stands on one site: a vaulttree with a pad beneath it and a glowcap.
    let (a, _) = tree(&mut flora, &world, 10, 6);
    let beneath = [Plant::Lanternberry, Plant::Bloomcrown, Plant::Umbrellafrond, Plant::Velvetpad].into_iter().find(|&sp| {
        let wood = flora.config().species(sp).wood_max;
        flora.apply(&world, FloraCommand::SeedBeneath { site: a, species: sp, wood })
    });
    assert!(beneath.is_some(), "fixture: a plant beneath the tree");
    let cap = flora.config().species(Plant::Glowcap).wood_max;
    assert!(
        flora.apply(&world, FloraCommand::Seed { x: 10, z: 6, species: Plant::Glowcap, wood: cap }) || flora.apply(&world, FloraCommand::Seed { x: 11, z: 6, species: Plant::Glowcap, wood: cap }),
        "fixture: a glowcap on or beside the tree's site"
    );
    // A tree stripped of its edible leaf.
    let (b, _) = tree(&mut flora, &world, 13, 9);
    let _ = crate::larva::take_leaf(&mut flora, &crate::larva::Offer::Stand(b, FaceLayer::Plant), 1e12);
    // Stands either side of the x seam and on both z edges.
    for (x, z) in [(31, 10), (0, 13), (1, 8), (20, 0), (22, 31)] {
        tree(&mut flora, &world, x, z);
    }
    let _ = wall_vine(&mut flora, &world);
    // Two vines either side of W2, covered alike, so their candidates tie in distance from a
    // point over the wall's middle.
    for (dir, rx) in [(FaceDir::NegX, 25), (FaceDir::PosX, 27)] {
        let first = VineFace::new(26, 3, 20, dir);
        let id = flora.seed_vine(&world, VineSeed { root: Site { x: rx, y: 2, z: 20 }, first, reserve: 100.0, lineage: None }).expect("fixture: a W2 vine");
        for y in 4..=7 {
            assert!(flora.cover_face(&world, id, VineFace::new(26, y, 20, dir), 1.0), "fixture: a W2 face");
        }
    }
    sow(&mut flora, &world, 12..17, 12..17);
    {
        let fv = flora.view();
        assert!(fv.stands_on(a).len() >= 2, "fixture: several stands on the tree's site");
        assert!(fv.stands.iter().any(|s| s.place == FaceLayer::Fungus), "fixture: a fungus stand");
        assert!(edible(&flora, b) == 0.0 && fv.stand_in(b, FaceLayer::Plant).is_some(), "fixture: a stand with no edible leaf");
        assert!(!fv.field.is_empty(), "fixture: field cells");
    }
    (world, flora, dormant)
}

/// The query points: a lattice over the world (with points off its x ends and z edges), the
/// tree's site centre (a reach of 0 finds it), over W2's middle (the tie), and under the
/// overhang.
fn points() -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for &x in &[-0.3, 0.03, 0.9, 1.4, 2.6, 3.1, 3.9, 5.0, 6.6, 7.97] {
        for &z in &[-0.2, 0.05, 0.7, 1.6, 2.5, 3.4, 4.0, 5.1, 6.6, 7.95] {
            for &y in &[0.8, 1.6, 3.05] {
                out.push([x, y, z]);
            }
        }
    }
    out.push([10.5 * V, 1.0, 6.5 * V]);
    out.push([26.5 * V, 6.0 * V, 20.5 * V]);
    out.push([26.5 * V, 5.5 * V, 20.5 * V]);
    out.push([5.5 * V, 11.5 * V, 2.5 * V]);
    out.push([5.5 * V, 6.0 * V, 2.5 * V]);
    out
}

// ------------------------------------------------------------------ R1

/// **The rewritten search is the old search**, candidate for candidate, to the bit, with the
/// same work, for the rimling's table and a table of crowned vaulttrees only (no patches, a
/// vine's leaf read within one voxel); and so is the search that reads a vine's faces from the
/// index (one and three threads), which the pod step uses on the pool.
#[test]
fn the_rewritten_search_is_the_old_search() {
    let (world, flora, dormant) = search_scene();
    let view = world.view();
    let fv = flora.view();
    let cfg = RimlingConfig::default();
    let rimling = table_of(&FaunaConfig::default());
    let trees_only = Larva { any_leafy_host: false, vine_reach_m: 0.0, field_patch_m: 0.0, ..rimling };
    assert!(rimling.any_leafy_host && rimling.vine_reach_m > 0.0 && crate::larva::patch_cells(&rimling, V) > 0, "fixture: the rimling table reads every kind of host");
    let index1 = VineFaces::of(&fv, 1);
    let index3 = VineFaces::of(&fv, 3);
    let ring = view.config.wrap_m();
    let mut seen_seam = false;
    let mut seen_tie = false;
    let mut seen_field = false;
    let mut seen_zero = false;
    let mut seen_at_reach = 0;
    let check = |t: &Larva, p: [f64; 3], reach: f64| -> Vec<Cand> {
        let mut w_old = 0;
        let old = base_hosts_near(&view, &fv, &cfg, t, p, reach, &mut w_old);
        let mut w_new = 0;
        let new = hosts_near(&view, &fv, &cfg, t, p, reach, &mut w_new);
        let what = format!("p {p:?}, reach {reach}, any_leafy_host {}", t.any_leafy_host);
        assert_eq!(w_new, w_old, "{what}: the work counted");
        assert_eq!(rows(&new), rows(&old), "{what}: the candidates");
        for (k, index) in [(1, &index1), (3, &index3)] {
            let f = Found::search(&view, &fv, &cfg, t, p, reach, Some(index));
            assert_eq!(f.work(), w_old, "{what}: the work counted, index of {k} threads");
            assert_eq!(rows(&f.into_cands()), rows(&old), "{what}: the candidates, index of {k} threads");
        }
        assert!(old.iter().all(|c| c.host != LarvaHost::Vine(dormant)), "{what}: a dormant vine is never a candidate");
        old
    };
    for t in [rimling, trees_only] {
        for (k, &p) in points().iter().enumerate() {
            for reach in [0.0, 0.3, 1.0, 2.2] {
                let got = check(&t, p, reach);
                seen_seam |= p[0] < 0.5 && got.iter().any(|c| c.site.x == 31);
                seen_field |= got.iter().any(|c| matches!(c.host, LarvaHost::Field { .. }));
                seen_zero |= reach == 0.0 && !got.is_empty();
                let vines: Vec<&Cand> = got.iter().filter(|c| matches!(c.host, LarvaHost::Vine(_))).collect();
                seen_tie |= vines.windows(2).any(|w| w[0].d.to_bits() == w[1].d.to_bits());
            }
            for reach in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                assert!(check(&t, p, reach).is_empty(), "a reach of {reach} finds nothing");
            }
            // Reaches exactly at each host found within 2.2 m: its distance, and for a stand the
            // plane distance to its site's centre (the stand test's bound).
            if k % 5 == 0 {
                for c in check(&t, p, 2.2) {
                    check(&t, p, c.d);
                    if matches!(c.host, LarvaHost::Stand(_)) {
                        let (sx, sz) = base_centre(c.site, V);
                        let r = ring.dist2((p[0], p[2]), (sx, sz)).sqrt();
                        let at = check(&t, p, r);
                        seen_at_reach += usize::from(at.iter().any(|x| x.host == c.host));
                    }
                }
            }
        }
    }
    assert!(seen_seam, "fixture: a stand over the x seam was found from the other side");
    assert!(seen_tie, "fixture: two vines' candidates tied in distance");
    assert!(seen_field, "fixture: a patch was a candidate");
    assert!(seen_zero, "fixture: a reach of 0 found a host");
    assert!(seen_at_reach > 0, "fixture: a stand exactly at the reach was found");
}

// ------------------------------------------------------------------ R2

/// fixture: the rimling's clocks and appetite set explicitly, so the first ecology step lifts
/// every pod and a pod's feeding moves its host's spare heads: a stay of three steps, no
/// deaths, no laying, no whole-pod landing (row hop 0), splits over three hosts by spare, and an
/// appetite of `eat` per head-second with `lift_leaf_s` 10.
fn rim_config(eat: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let r = &mut c.rimling;
    r.pod_step_s = 2.0;
    r.pod_move_s = 0.25;
    r.hop_s = 6.0;
    r.drift_s = 6.0;
    r.sense_m = 3.0;
    r.death_per_s = 0.0;
    r.lay_every_s = 1e9;
    r.eat_per_head_s = eat;
    r.lift_leaf_s = 10.0;
    r.reserve_max = 3.0;
    r.row_hop_m = 0.0;
    r.split_ways = 3;
    r.split_min_heads = 1;
    c
}

/// A pod of `heads` settled on `host` at `site` (anchored at `anchor`, standing at the host's
/// landing point), its stay run out, a third of its structure in reserve; booked as founded.
fn pod(fauna: &mut Fauna, world: &World, flora: &Flora, host: LarvaHost, site: Site, anchor: Option<VineFace>, heads: u32) -> u64 {
    let cfg = fauna.config().rimling;
    let sc = fauna.config().founder(Founder::Rimling).core;
    let at = host_point(&world.view(), &flora.view(), &cfg, host, site, anchor);
    let body = f64::from(heads) * sc.body_max;
    let reserve = body / 3.0;
    let p = RimlingPod {
        id: 0,
        pos: at,
        prev_pos: at,
        state: PodState::Settled { host },
        count: heads,
        body,
        reserve,
        mineral: sc.n_tissue * (body + reserve),
        energy: sc.energy_density * (body + reserve),
        ages: vec![AgeBin { count: heads, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Trip { to: at, stay_s: cfg.hop_s, site: Some(site), anchor },
    };
    assert!(sure_to_lift(&cfg, &p, cfg.pod_step_s), "fixture: the pod is due to lift");
    fauna
        .lane(|cx| {
            let t = Taken { organic: p.body + p.reserve, mineral: p.mineral, energy: p.energy };
            let l = cx.ledger_mut();
            l.introduced_organic_in += t.organic;
            l.introduced_mineral_in += t.mineral;
            l.introduced_energy_in += t.energy;
            l.rimling.adults_founded.add(f64::from(p.count), t);
            cx.pods.add(p)
        })
        .expect("a pod with heads")
}

fn turn(fauna: &mut Fauna, every: f64) {
    let s = cubarium_voxel::ticks_at_least_one(every.max(cubarium_voxel::DT));
    fauna.tick = (fauna.tick / s + 1) * s;
}

type Bytes = (Vec<u8>, Vec<u8>, String);

fn bytes(flora: &Flora, fauna: &Fauna) -> Bytes {
    (fauna.save(), cubarium_voxel_flora::snapshot::encode(flora), format!("{:?}", fauna.view().ledger.rimling))
}

/// Rounds of the pod clocks: an ecology step, a plant step, then a pod step's worth of motion
/// steps; the bytes after each round.
fn rounds(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, threads: usize, n: usize) -> Vec<Bytes> {
    fauna.set_pool_threads(threads);
    let r = fauna.config().rimling;
    let moves = (r.pod_step_s / r.pod_move_s).round() as usize;
    let mut out = Vec::new();
    for _ in 0..n {
        turn(fauna, r.pod_step_s);
        fauna.lane(|cx| step_ecology(cx, &world.view(), flora));
        flora.step(world);
        for _ in 0..moves {
            turn(fauna, r.pod_move_s);
            fauna.lane(|cx| step_motion(cx, &world.view(), flora));
        }
        out.push(bytes(flora, fauna));
    }
    out
}

fn assert_alike(scene: impl Fn() -> (World, Flora, Fauna), n: usize, what: &str) {
    let (mut w, mut f, mut a) = scene();
    let twin = rounds(&mut w, &mut f, &mut a, 1, n);
    assert!(a.view().ledger.rimling.lifts > 0, "fixture {what}: pods lifted");
    for threads in [2, 8] {
        let (mut w, mut f, mut a) = scene();
        let got = rounds(&mut w, &mut f, &mut a, threads, n);
        for (k, (g, t)) in got.iter().zip(&twin).enumerate() {
            assert!(g.0 == t.0, "{what}, {threads} threads, round {k}: the animal layer differs");
            assert!(g.1 == t.1, "{what}, {threads} threads, round {k}: the plant layer differs");
            assert_eq!(g.2, t.2, "{what}, {threads} threads, round {k}: the rimling's books differ");
        }
    }
}

/// The stands-and-vine scene: trees A (two pods on its one point), B and C near it, the wall
/// vine (a pod at a wall face, a pod under the overhang), pods of 60 heads, all due to lift.
/// The appetite is set from tree A's leaf so a pod's step eats about an eighth of it.
fn stands_scene() -> (World, Flora, Fauna) {
    let world = world();
    let mut flora = Flora::new(flora_config());
    let (a, ida) = tree(&mut flora, &world, 9, 5);
    let (b, idb) = tree(&mut flora, &world, 11, 8);
    let (c, idc) = tree(&mut flora, &world, 13, 4);
    let (vine, leafy, under) = wall_vine(&mut flora, &world);
    let eat = edible(&flora, a) / 1000.0;
    assert!(eat > 0.0, "fixture: tree A has leaf");
    let mut fauna = Fauna::new(rim_config(eat));
    let root = flora.view().cover.vine(vine).expect("the vine").root;
    // In id order: the two pods on A eat it first; the pod at the wall eats the vine; the pod
    // on B then lifts holding A and the vine; the pod under the overhang lifts last, its vine
    // candidate re-read after the vine was eaten (its underside face is the nearest leafy face
    // and must not be the one kept); the pod on C last of all.
    pod(&mut fauna, &world, &flora, LarvaHost::Stand(ida), a, None, 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Stand(ida), a, None, 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Vine(vine), root, Some(leafy[2]), 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Stand(idb), b, None, 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Vine(vine), root, Some(under), 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Stand(idc), c, None, 60);
    {
        // The setting matters: at B's and the overhang's points the search holds A and the vine.
        let (view, fv, cfg, t) = (world.view(), flora.view(), fauna.config().rimling, table_of(fauna.config()));
        let at_b = host_point(&view, &fv, &cfg, LarvaHost::Stand(idb), b, None);
        let mut w = 0;
        let found = hosts_near(&view, &fv, &cfg, &t, at_b, cfg.sense_m, &mut w);
        assert!(found.iter().any(|c| c.host == LarvaHost::Stand(ida)) && found.iter().any(|c| c.host == LarvaHost::Vine(vine)), "fixture: B's search holds A and the vine");
        let below = host_point(&view, &fv, &cfg, LarvaHost::Vine(vine), root, Some(under));
        let found = hosts_near(&view, &fv, &cfg, &t, below, cfg.sense_m, &mut w);
        let kept = found.iter().find(|c| c.host == LarvaHost::Vine(vine)).and_then(|c| c.anchor);
        assert!(kept.is_some_and(|f| !f.dir.is_underside()), "fixture: under the overhang the vine is found at a wall face: {kept:?}");
        let q = crate::larva::face_centre(under, V);
        let d_under = ((q.0 - below[0]).powi(2) + (q.1 - below[1]).powi(2) + (q.2 - below[2]).powi(2)).sqrt();
        assert!(found.iter().all(|c| c.host != LarvaHost::Vine(vine) || c.d > d_under), "fixture: the underside face is nearer than the wall face kept");
    }
    (world, flora, fauna)
}

/// **Read ahead and brought up to date is the search made now (stands and a vine).** Through
/// the real pod step, the world at 2 and 8 threads is the one-thread world after each of eight
/// rounds; on the first step a stale search would see tree A's leaf, and the vine's, before
/// the pods ahead of it ate (checked below: A's spare heads move).
#[test]
fn the_pod_step_with_lifts_read_ahead_is_the_step_searching_now_stands_and_vine() {
    // The fixture's premise, once: the first step's feeding moves A's spare heads.
    {
        let (w, mut f, mut a) = stands_scene();
        let cfg = a.config().rimling;
        let site_a = f.view().stands.iter().find(|s| s.site.x == 9 && s.site.z == 5 && s.place == FaceLayer::Plant).map(|s| s.site).expect("tree A");
        let before = spare(&cfg, edible(&f, site_a), 0);
        a.set_pool_threads(1);
        turn(&mut a, cfg.pod_step_s);
        a.lane(|cx| step_ecology(cx, &w.view(), &mut f));
        let after = spare(&cfg, edible(&f, site_a), 0);
        assert!(after < before, "fixture: the pods on A ate enough to move its spare heads ({before} -> {after})");
    }
    assert_alike(stands_scene, 8, "stands and vine");
}

/// The patch scene: two springturf patches side by side, a pod on the first (lowest id), then a
/// pod on the second whose search holds the first, then a pod on a tree further off; all due
/// to lift.
fn field_scene() -> (World, Flora, Fauna) {
    let world = world();
    let mut flora = Flora::new(flora_config());
    sow(&mut flora, &world, 16..32, 16..24);
    let (e, ide) = tree(&mut flora, &world, 20, 27);
    let cell = Site { x: 20, y: 2, z: 20 };
    let beside = Site { x: 25, y: 2, z: 18 };
    for c in [cell, beside] {
        assert!(flora.view().field.cell_at(c).is_some_and(|c| c.stocks.iter().any(|s| s.species == Plant::Springturf && s.foliage > 0.0)), "fixture: a springturf cell with leaf at {c:?}");
    }
    let eat = edible(&flora, e) / 1000.0;
    let mut fauna = Fauna::new(rim_config(eat));
    let t = table_of(fauna.config());
    let n = crate::larva::patch_cells(&t, V);
    assert!(n > 0, "fixture: patches on");
    let patch = LarvaHost::Field { anchor: crate::larva::patch_anchor(cell, n), species: Plant::Springturf };
    let other = LarvaHost::Field { anchor: crate::larva::patch_anchor(beside, n), species: Plant::Springturf };
    assert!(patch != other, "fixture: two patches");
    pod(&mut fauna, &world, &flora, patch, cell, None, 60);
    pod(&mut fauna, &world, &flora, other, beside, None, 60);
    pod(&mut fauna, &world, &flora, LarvaHost::Stand(ide), e, None, 60);
    {
        let (view, fv, cfg) = (world.view(), flora.view(), fauna.config().rimling);
        let at = host_point(&view, &fv, &cfg, other, beside, None);
        let mut w = 0;
        assert!(hosts_near(&view, &fv, &cfg, &t, at, cfg.sense_m, &mut w).iter().any(|c| c.host == patch), "fixture: the pod on the second patch holds the first");
    }
    (world, flora, fauna)
}

/// **A patch eaten before a lift: the search is made fresh.** Through the real pod step, the
/// world at 2 and 8 threads is the one-thread world after each of eight rounds, the first
/// step's patch eaten by the pod on it before the pod beside it lifts.
#[test]
fn the_pod_step_with_lifts_read_ahead_is_the_step_searching_now_patch_eaten() {
    assert_alike(field_scene, 8, "patch");
}
