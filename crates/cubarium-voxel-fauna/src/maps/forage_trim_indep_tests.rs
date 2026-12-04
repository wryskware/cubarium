//! **FAUNA-TRIM 2, independent pass: the forage index patched by dirty block is a full build.**
//!
//! The law, from the change's requirement: after any sequence of plant changes (stands and
//! vine faces eaten, faces covered, fruiting and cleared, slots swap-removed and refiled, the
//! block grid rebuilt, safety rebuilds), the plant kinds the index holds after a patch are,
//! block for block and entry for entry, the ones a full build over the same view gives; and
//! the path it replaced (`Trim::Maps` old: the whole-index splice) agrees. Between patches the
//! index is the documented superset (module note), so equality is asserted wherever the index
//! patched or built.
//!
//! [`Csr::patched`] itself against a hand-worked model (each block: its kept entries and its
//! fresh ones, ascending) and against [`Csr::spliced`], on random indexes and adversarial
//! patches. No tuned number is asserted; the counts asserted are of paths the fixture must reach.

use super::*;
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed};

/// A small deterministic stream (test inputs, not ecology).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

// ------------------------------------------------------------------ Csr::patched

/// The model: block `b` holds its entries `keep` keeps, then its fresh ones, ascending.
fn model(blocks: &[Vec<u32>], keep: &dyn Fn(u32) -> bool, fresh: &[(u32, u32)]) -> Vec<Vec<u32>> {
    blocks
        .iter()
        .enumerate()
        .map(|(b, refs)| {
            let mut v: Vec<u32> = refs.iter().copied().filter(|&r| keep(r)).collect();
            v.extend(fresh.iter().filter(|p| p.0 as usize == b).map(|p| p.1));
            v.sort_unstable();
            v
        })
        .collect()
}

fn blocks_of(c: &Csr) -> Vec<Vec<u32>> {
    (0..c.start.len().saturating_sub(1)).map(|b| c.block(b).to_vec()).collect()
}

/// **`Csr::patched` is the model and `spliced`'s answer** whenever every refused entry lies in
/// a dirty block: random indexes of 1 to 9 blocks, refused sets, slots moving to other blocks,
/// new slots; and the adversarial patches: no block dirty, every block dirty with nothing
/// refused, the last block emptied and refilled in one patch, a slot leaving the first block
/// for the last, every entry refused and none fresh.
#[test]
fn csr_patched_is_the_per_block_merge_and_the_whole_splice() {
    let mut rng = Rng(0x7a11);
    let mut checked = 0;
    for case in 0..400u32 {
        let n = 1 + rng.below(9) as usize;
        // Every slot in at most one block, each block ascending (the face kinds' shape).
        let slots = rng.below(40) as u32;
        let mut pairs: Vec<(u32, u32)> = (0..slots).filter_map(|r| { let b = rng.below(n as u64) as u32; (rng.below(4) != 0).then_some((b, r)) }).collect();
        pairs.sort_unstable_by_key(|p| p.1);
        let csr = Csr::of(n, &pairs);
        let blocks = blocks_of(&csr);
        let block_of = |r: u32| pairs.iter().find(|p| p.1 == r).map(|p| p.0);
        // The listed slots: refused everywhere; a listed slot may come back in any block.
        let style = case % 6;
        let mut listed: Vec<u32> = match style {
            0 => Vec::new(),
            4 => pairs.iter().filter(|p| p.0 as usize == n - 1).map(|p| p.1).collect(),
            5 => pairs.iter().map(|p| p.1).collect(),
            _ => (0..slots + 6).filter(|_| rng.below(5) == 0).collect(),
        };
        if style == 3 {
            if let Some(p) = pairs.iter().find(|p| p.0 == 0) {
                listed.push(p.1);
            }
        }
        listed.sort_unstable();
        listed.dedup();
        let keep = |r: u32| listed.binary_search(&r).is_err();
        let mut fresh: Vec<(u32, u32)> = match style {
            0 | 5 => Vec::new(),
            4 => listed.iter().filter(|_| rng.below(3) != 0).map(|&r| ((n - 1) as u32, r)).collect(),
            3 => listed.iter().map(|&r| if block_of(r) == Some(0) { ((n - 1) as u32, r) } else { (rng.below(n as u64) as u32, r) }).collect(),
            _ => listed.iter().filter_map(|&r| { let b = rng.below(n as u64) as u32; (rng.below(2) == 0).then_some((b, r)) }).collect(),
        };
        fresh.sort_unstable();
        let mut dirty = vec![false; n];
        for &r in &listed {
            if let Some(b) = block_of(r) {
                dirty[b as usize] = true;
            }
        }
        for p in &fresh {
            dirty[p.0 as usize] = true;
        }
        match style {
            2 => dirty.iter_mut().for_each(|d| *d = true),
            1 => {
                // Extra clean blocks marked dirty: harmless.
                for d in dirty.iter_mut() {
                    *d |= rng.below(3) == 0;
                }
            }
            _ => {}
        }
        let want = model(&blocks, &keep, &fresh);
        let got = csr.patched(&dirty, keep, &fresh);
        let whole = csr.spliced(|r| if keep(r) { r } else { u32::MAX }, &fresh);
        assert_eq!(blocks_of(&got), want, "case {case} (style {style}): the patch against the model; pairs {pairs:?}, listed {listed:?}, fresh {fresh:?}, dirty {dirty:?}");
        assert_eq!((&got.start, &got.refs), (&whole.start, &whole.refs), "case {case}: the patch against the whole splice");
        assert_eq!(got.start.len(), n + 1, "case {case}: every block kept");
        checked += 1;
    }
    assert_eq!(checked, 400);
}

// ------------------------------------------------------------------ the index over a live plant layer

const V: f64 = 0.25;
const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const SURFACE_Y: u32 = 3;
const WALL_X: u32 = 16;
const WALL_TOP: u32 = SURFACE_Y + 6;

/// A watered plain on a spread plant clock (5 slices of 4-column tiles, a plant step every 10
/// ticks); a rock wall across it with an overhang each side at its top, one latticevine on
/// each face of the wall (faces in leaf, bare runners, some in fruit, some undersides);
/// lanternberries in fruit and bloomcrowns either side.
fn scene(seed: u64) -> (World, Flora, Vec<Site>) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let fc_m3 = m.field_capacity(Material::Soil) * m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc_m3 });
            }
        }
        for y in SURFACE_Y + 1..=WALL_TOP {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
        for x in [WALL_X - 1, WALL_X + 1] {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: WALL_TOP, z, material: Material::Rock });
        }
    }
    let mut fc = FloraConfig { step_every: 10, plant_slices: 5, plant_slice_tile: 4, ..FloraConfig::default() };
    fc.lanternberry.fruit_per_s = 1e-3;
    fc.lanternberry.fruit_cap = 2e-3;
    fc.lanternberry.fruit_drop_s = 1e9;
    fc.lanternberry.flower_s = 0.0;
    fc.lanternberry.fruit_rest_s = 0.0;
    let mut flora = Flora::new(fc);
    let mut fruiting = Vec::new();
    let mut taken = std::collections::BTreeSet::new();
    for k in 0..24 {
        let x = rng.below(u64::from(W)) as u32;
        let z = rng.below(u64::from(D)) as u32;
        if x.abs_diff(WALL_X) <= 2 || !taken.insert((x, z)) {
            continue;
        }
        let species = if k % 3 == 2 { Species::Bloomcrown } else { Species::Lanternberry };
        let wood = flora.config().species(species).wood_max * (0.4 + 0.6 * rng.unit());
        if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }) && species == Species::Lanternberry {
            fruiting.push(Site { x, y: SURFACE_Y, z });
        }
    }
    for (dir, root_x) in [(FaceDir::NegX, WALL_X - 1), (FaceDir::PosX, WALL_X + 1)] {
        let first = Face::new(WALL_X, SURFACE_Y + 1, 0, dir);
        let id = flora.seed_vine(&world, VineSeed { root: Site { x: root_x, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None }).expect("fixture: a vine founder");
        let mut faces = vec![first];
        for z in 0..D {
            for y in SURFACE_Y + 1..WALL_TOP {
                let f = Face::new(WALL_X, y, z, dir);
                let leaf = if rng.below(4) == 0 { 0.0 } else { 0.3 + 0.7 * rng.unit() };
                if f != first && rng.below(5) != 0 && flora.cover_face(&world, id, f, leaf) {
                    faces.push(f);
                }
            }
            // The overhang's underside.
            let under = Face::new(root_x, WALL_TOP, z, FaceDir::Down);
            if flora.cover_face(&world, id, under, 0.8) {
                faces.push(under);
            }
        }
        for &f in &faces {
            if rng.below(3) == 0 {
                let _ = flora.set_spur(f, SpurPhase::Fruit, 1e-3 * (0.1 + rng.unit()));
            }
        }
    }
    for _ in 0..20 {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    let fv = flora.view();
    assert!(fv.cover.iter().any(|c| c.face.dir.is_underside()), "fixture {seed}: an underside covered");
    assert!(fv.cover.iter().any(|c| c.fruit > 0.0 && !c.face.dir.is_underside()), "fixture {seed}: a wall face in fruit");
    assert!(fv.cover.iter().any(|c| c.leafiness > 0.0 && !c.face.dir.is_underside()), "fixture {seed}: a wall face in leaf");
    assert!(fv.stands.iter().any(|s| s.fruit > 0.0), "fixture {seed}: a stand in fruit");
    (world, flora, fruiting)
}

/// Consumers' takes between ticks: leaf cropped (some faces bare), beads eaten, stands'
/// fruit taken (some emptied).
fn takes(rng: &mut Rng, flora: &mut Flora, fruiting: &[Site]) {
    let faces: Vec<(Face, bool, bool)> = flora.view().cover.iter().map(|c| (c.face, c.leafiness > 0.0, c.fruit > 0.0)).collect();
    if faces.is_empty() {
        return;
    }
    for _ in 0..3 {
        let (f, leafy, fruit) = faces[rng.below(faces.len() as u64) as usize];
        let all = rng.below(2) == 0;
        if leafy {
            let _ = flora.crop(f, if all { 1e9 } else { 1e-5 * rng.unit() });
        }
        if fruit {
            let _ = flora.take_fruit(f, if all { 1e9 } else { 1e-5 * rng.unit() });
        }
    }
    for _ in 0..2 {
        if fruiting.is_empty() {
            break;
        }
        let s = fruiting[rng.below(fruiting.len() as u64) as usize];
        let _ = flora.take_stand_fruit(s, if rng.below(3) == 0 { 1e9 } else { 2e-4 * rng.unit() });
    }
}

/// Every `(block, slot)` entry of `c`.
fn entries(c: &Csr) -> std::collections::BTreeSet<(usize, u32)> {
    (0..c.start.len().saturating_sub(1)).flat_map(|bl| c.block(bl).iter().map(move |&r| (bl, r))).collect()
}

/// The plant kinds of `a` against `b`'s, block for block; the face kinds' block of every
/// covered slot.
fn same_plants(a: &ForageIndex, b: &ForageIndex, faces: usize, what: &str) {
    for k in Kind::PLANTS {
        let (x, y) = (&a.kinds[k as usize], &b.kinds[k as usize]);
        let (px, py) = (entries(x), entries(y));
        let only_a: Vec<_> = px.difference(&py).collect();
        let only_b: Vec<_> = py.difference(&px).collect();
        let what = format!("{what} ((block, slot) only in the first: {only_a:?}, only in the second: {only_b:?})");
        assert_eq!(x.start, y.start, "{what}: {k:?}'s block starts");
        assert_eq!(x.refs, y.refs, "{what}: {k:?}'s entries");
    }
    for s in 0..faces {
        assert_eq!(a.face_block.get(s).copied().unwrap_or(u32::MAX), b.face_block.get(s).copied().unwrap_or(u32::MAX), "{what}: slot {s}'s block");
    }
}

/// The documented superset (module note): every entry of the full build `b` is in `a`, in the
/// same block, and each block of `a` ascending.
fn superset(a: &ForageIndex, b: &ForageIndex, what: &str) {
    for k in Kind::PLANTS {
        let x = &a.kinds[k as usize];
        assert_eq!(x.start.len(), b.kinds[k as usize].start.len(), "{what}: {k:?}'s blocks");
        let missing: Vec<_> = entries(&b.kinds[k as usize]).difference(&entries(x)).copied().collect();
        assert!(missing.is_empty(), "{what}: {k:?} lacks the full build's entries (block, slot) {missing:?}");
        for bl in 0..x.start.len().saturating_sub(1) {
            assert!(x.block(bl).windows(2).all(|w| w[0] < w[1]), "{what}: {k:?}'s block {bl} ascending, each slot once");
        }
    }
}

/// The trim's own invariant: a slot's face entries lie in one block, and `face_block` names
/// it (`u32::MAX` for a slot filed nowhere), for every slot below `faces`; no slot at or past
/// `faces` (a record gone) is filed.
fn files_each_slot_where_face_block_says(a: &ForageIndex, faces: usize, what: &str) {
    let mut at = vec![u32::MAX; faces];
    for k in [Kind::FruitFace, Kind::LeafyFace] {
        for (bl, s) in entries(&a.kinds[k as usize]) {
            assert!((s as usize) < faces, "{what}: {k:?} files slot {s}, past the {faces} faces");
            let was = at[s as usize];
            assert!(was == u32::MAX || was == bl as u32, "{what}: slot {s} filed in blocks {was} and {bl}");
            at[s as usize] = bl as u32;
        }
    }
    for (s, &bl) in at.iter().enumerate() {
        assert_eq!(a.face_block.get(s).copied().unwrap_or(u32::MAX), bl, "{what}: slot {s}'s face_block");
    }
}

fn set_old_maps(on: bool) {
    crate::OLD_PATHS[crate::Trim::Maps as usize].store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 150 ticks on the spread clock, two seeds, takes every tick; on chosen ticks: a rock set
/// before a run of vine faces (they go at their slice's step by swap-removal, slots refiled),
/// the rocks taken away again, the block grid changed to a side that does not divide the
/// world (its last blocks short) and back, a fixture's fruit spur (the change list begins
/// afresh). A safety rebuild every 3 s. The index on the new path and on the old one refreshed
/// after every tick; `check(new, fresh full build, what, patched)` after every patch or build.
fn run(check: &dyn Fn(&ForageIndex, &ForageIndex, usize, &str, bool)) {
    let climb_min = 0.3;
    let (mut patches, mut listed_patches, mut shrinks, mut builds) = (0u64, 0u64, 0u64, 0u64);
    for seed in [5u64, 29] {
        let (mut world, mut flora, fruiting) = scene(seed);
        let mut rng = Rng(seed ^ 0x51ce);
        let mut cfg = MapsConfig { forage_block_m: 1.0, forage_safety_refresh_s: 3.0, ..MapsConfig::default() };
        let (mut new, mut old) = (ForageIndex::default(), ForageIndex::default());
        for t in 1..=150u64 {
            takes(&mut rng, &mut flora, &fruiting);
            let wall_run = |world: &mut World, material: Material| {
                for z in 2..7 {
                    for y in SURFACE_Y + 1..WALL_TOP {
                        world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X - 1), y, z, material });
                    }
                }
            };
            match t {
                30 => wall_run(&mut world, Material::Rock),
                70 => wall_run(&mut world, Material::Air),
                55 => cfg.forage_block_m = 0.75,
                110 => cfg.forage_block_m = 1.0,
                95 => {
                    let f = flora.view().cover.iter().find(|c| !c.face.dir.is_underside()).map(|c| c.face);
                    if let Some(f) = f {
                        let _ = flora.set_spur(f, SpurPhase::Fruit, 5e-4);
                    }
                }
                _ => {}
            }
            world.step();
            flora.step_clocked(&mut world, 1);
            let view = world.view();
            let fv = flora.view();
            let faces_now = fv.cover.face_count();
            let listed = new.touch.and_then(|c| fv.touched_since(c)).map_or(0, |l| l.faces.len());
            let faces_before = new.plants.map(|k| k.faces);
            let before = (new.plant_builds, new.plant_patches);
            set_old_maps(true);
            old.refresh(&view, &fv, &cfg, climb_min, t, None);
            set_old_maps(false);
            new.refresh(&view, &fv, &cfg, climb_min, t, None);
            let what = format!("seed {seed} tick {t}");
            let patched = new.plant_patches > before.1;
            let built = new.plant_builds > before.0;
            assert_eq!((old.plant_builds, old.plant_patches), (new.plant_builds, new.plant_patches), "{what}: both paths took the same path");
            same_plants(&new, &old, faces_now, &format!("{what}: new path against old"));
            files_each_slot_where_face_block_says(&new, faces_now, &what);
            if patched || built {
                let mut fresh = ForageIndex::default();
                fresh.refresh(&view, &fv, &cfg, climb_min, t, None);
                check(&new, &fresh, faces_now, &format!("{what}: {} against a full build", if patched { "patch" } else { "build" }), patched);
            }
            if patched {
                patches += 1;
                listed_patches += u64::from(listed > 0);
                shrinks += u64::from(faces_before.is_some_and(|was| faces_now < was));
            }
            builds += u64::from(built);
        }
    }
    eprintln!("forage trim: patches {patches} (faces listed {listed_patches}, faces fewer {shrinks}), builds {builds}");
    assert!(patches > 0 && listed_patches > 0, "fixture: patches with listed faces ran ({patches}, {listed_patches})");
    assert!(shrinks > 0, "fixture: a patch where faces were swap-removed ran");
    assert!(builds > 2, "fixture: grid and safety rebuilds interleaved ({builds})");
}

/// **FAUNA-TRIM 2's contract: the patch by dirty block is the old whole-index splice, entry
/// for entry, after every refresh; a build is a full build; a patch holds every entry a full
/// build holds (the module's superset); `face_block` names the one block each slot is filed
/// in.**
#[test]
fn the_patched_forage_index_is_the_old_paths_and_a_superset_of_a_full_build() {
    run(&|new, fresh, faces, what, patched| {
        if patched {
            superset(new, fresh, what);
        } else {
            same_plants(new, fresh, faces, what);
        }
    });
}

/// **The requirement as stated for this pass: after a patch the index is exactly a full
/// build's** (and the module's own oracle row `forage_splice` books any difference). Fails on
/// both paths alike where a vine face's beads fall to nothing in a plant step without its slot
/// on the change list (see the report: a gap of the plants' change list, not of the trim).
#[test]
fn the_patched_forage_index_is_exactly_a_full_build_after_every_patch() {
    run(&|new, fresh, faces, what, _| same_plants(new, fresh, faces, what));
}
