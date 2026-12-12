//! COVER-WIRE-TESTS: an independent pass over the game's ground-cover feed
//! (`[render.meadow] cover_looks`). Expectations come from the brief's requirements, never
//! from the looks' numbers: which tufts and faces the snapshot copier hands on (through the
//! hosted app's fed path, `fill_scene`), which bricks a build of them makes, and, on a
//! headless sink, which models and instances the fine pass ends up holding.
#![forbid(unsafe_code)]

use super::super::super::*;
use super::super::super::feed::{FieldFeed, shared_pool};
use super::super::super::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
use crate::voxel::cover_feed::{self as cover, BrickCache, BrickKey, Built, CoverFaces, SPECIES};
use crate::voxel::tufts::is_tuft;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CoverStock, FieldCell, Flora, FloraConfig, FloraView, GroundCover, Site, Species, Stand};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const W: u32 = 32;
const H: u32 = 12;
const D: u32 = 8;
/// The soil's top row: every face below sits on it.
const TOP: u32 = 3;

fn world_config() -> Config {
    Config { width: W, height: H, depth: D, ..Config::default() }
}

/// A `W x H x D` world, soil up to `y` [`TOP`].
fn world() -> World {
    let mut world = World::empty(world_config());
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 0..=TOP {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn flora() -> Flora {
    Flora::new(FloraConfig { step_every: 10, ..FloraConfig::default() })
}

/// One face's stock of `species`: `cover` of the face, its per-face base at `size` of the
/// species' most and its foliage at `fill` of its cap (what the feed reads back as the face's
/// cover, size and fill).
fn stock(config: &FloraConfig, species: Species, cover: f64, size: f64, fill: f64) -> CoverStock {
    let sc = config.species(species);
    let wood = sc.wood_max * size * cover;
    CoverStock {
        species, cover, wood, foliage: fill * sc.alpha * wood, reserve: 0.0, mineral: 0.0, aeration_stress: 0.0,
        cured: false, dry_s: 0.0, defence: 0.0, light: 0.0, moisture: 1.0, water_m3: 0.0, parcel: 0.0,
    }
}

/// A field of one-face cells on the soil top, `(x, z, stock)` each, loaded like a save.
fn field(cells: Vec<(u32, u32, CoverStock)>) -> GroundCover {
    let mut cells: Vec<FieldCell> = cells.into_iter()
        .map(|(x, z, s)| FieldCell { site: Site { x, y: TOP, z }, faces: 1, stocks: vec![s] })
        .collect();
    cells.sort_by_key(|c| c.site);
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

/// A bloomcrown stand at `x` (a plant the cover looks do not draw), id 7.
fn bloomcrown(config: &FloraConfig, x: u32) -> Stand {
    let cell = FieldCell { site: Site { x, y: TOP, z: 4 }, faces: 1, stocks: Vec::new() };
    let mut s = cubarium_voxel_flora::groundcover::drawn_stand(config, &cell, &stock(config, Species::Bloomcrown, 1.0, 0.5, 1.0));
    s.id = 7;
    s
}

/// The hosted app's fed fill (`fill_scene`) of `f` at flora tick `tick` beside `stands`:
/// the stands the pack reads and the cover faces handed on.
struct Fed {
    copier: SnapshotCopier,
    feed: FieldFeed,
    snap: PackSnapshot,
    world: World,
    flora: Flora,
    fauna: Fauna,
}

impl Fed {
    fn new(on: bool) -> Fed {
        let mut copier = SnapshotCopier::new(1);
        copier.set_cover_looks(on);
        Fed { copier, feed: FieldFeed::new(shared_pool()), snap: PackSnapshot::default(), world: world(), flora: flora(),
            fauna: Fauna::new(FaunaConfig::default()) }
    }

    fn fill(&mut self, f: &GroundCover, stands: &[Stand], tick: u64) -> (Vec<Stand>, Option<Arc<CoverFaces>>) {
        let view = FloraView { field: f, stands: stands.into(), tick, ..self.flora.view() };
        self.copier.fill_scene(&self.world.view(), view, self.fauna.view(), &mut self.feed, &mut self.snap);
        let mut mirror = Mirror::default();
        mirror.apply(&mut self.snap);
        let (_, fl, _) = mirror.views(&self.snap);
        (fl.stands.to_vec(), self.snap.cover_faces())
    }
}

/// Springturf on `x` 1..4, velvetpad on 9..12, stonecushion on 17..20, all along `z` 2, adult.
fn three(config: &FloraConfig) -> GroundCover {
    let mut cells = Vec::new();
    for (species, xs) in [(Species::Springturf, 1..4), (Species::Velvetpad, 9..12), (Species::Stonecushion, 17..20)] {
        for x in xs {
            cells.push((x, 2, stock(config, species, 1.0, 1.0, 1.0)));
        }
    }
    field(cells)
}

fn tufts_by_species(stands: &[Stand]) -> BTreeMap<usize, usize> {
    let mut m = BTreeMap::new();
    for s in stands.iter().filter(|s| is_tuft(s.id)) {
        *m.entry(s.species.index()).or_default() += 1;
    }
    m
}

/// Requirement 1, on the hosted app's fed path, and the switch turned back off.
#[test]
fn with_the_switch_off_the_fed_fill_keeps_every_cover_tuft_and_feeds_no_faces() {
    let mut fed = Fed::new(false);
    let config = fed.flora.config().clone();
    let f = three(&config);
    let stands = vec![bloomcrown(&config, 28)];
    let (drawn, faces) = fed.fill(&f, &stands, 0);
    let want: BTreeMap<usize, usize> = SPECIES.iter().map(|s| (s.index(), 3)).collect();
    assert_eq!(tufts_by_species(&drawn), want, "one tuft per fully covered face, as today");
    assert!(drawn.iter().any(|s| s.id == 7), "the other plant's stand stays");
    assert!(faces.is_none(), "switch off: no cover faces handed on");

    // On for a fill, then off again: today's path comes back whole.
    let mut fed = Fed::new(true);
    let (on, _) = fed.fill(&f, &stands, 0);
    assert!(tufts_by_species(&on).is_empty());
    fed.copier.set_cover_looks(false);
    let (off, faces) = fed.fill(&f, &stands, 10);
    assert_eq!(tufts_by_species(&off), want, "switched off again: the tufts are back");
    assert!(faces.is_none(), "switched off again: no faces");
}

/// Requirement 2, on the fed path: only the three species' tufts go, their faces arrive,
/// each species' faces build bricks that draw cells, and another plant stays as it was.
#[test]
fn with_the_switch_on_the_fed_fill_hands_on_the_three_species_faces_and_keeps_other_plants() {
    let mut fed = Fed::new(true);
    let config = fed.flora.config().clone();
    let f = three(&config);
    let stands = vec![bloomcrown(&config, 28)];
    let (drawn, faces) = fed.fill(&f, &stands, 0);
    assert!(tufts_by_species(&drawn).is_empty(), "no tufts of the drawn species");
    assert!(drawn.iter().any(|s| s.id == 7 && s.species == Species::Bloomcrown), "the bloomcrown stand stays");
    let faces = faces.expect("switch on: faces handed on");
    let got: BTreeSet<(u32, usize)> = faces.faces.iter().map(|f| (f.face.site.x, f.face.species.index())).collect();
    let want: BTreeSet<(u32, usize)> = (1..4).map(|x| (x, Species::Springturf.index()))
        .chain((9..12).map(|x| (x, Species::Velvetpad.index())))
        .chain((17..20).map(|x| (x, Species::Stonecushion.index())))
        .collect();
    assert_eq!(got, want, "every covered face of the three, and nothing else (not the bloomcrown)");
    let built = cover::build(&faces, &mut BrickCache::default()).expect("built");
    for (i, sp) in SPECIES.iter().enumerate() {
        let cells: usize = built.bricks.iter().filter(|b| usize::from(b.key.look) == i)
            .map(|b| b.model.levels[0].voxels).sum();
        assert!(cells > 0, "{sp:?}'s adult faces draw cells");
    }
}

fn keys(b: &Built) -> BTreeSet<BrickKey> {
    b.bricks.iter().map(|b| b.key).collect()
}

fn springturf(x: u32) -> BrickKey {
    BrickKey::of(0, Site { x, y: TOP, z: 2 })
}

/// Requirement 3 on the fed path: a face appearing, one shrinking (its cover grazed down)
/// and faces vanishing each reach the feed and the build at the next plant step; a brick
/// whose faces all went is no longer built, and a field with no cover builds nothing.
#[test]
fn cover_appearing_shrinking_and_vanishing_reach_the_bricks_at_the_next_plant_step() {
    let mut fed = Fed::new(true);
    let c = fed.flora.config().clone();
    let st = |cover| stock(&c, Species::Springturf, cover, 1.0, 1.0);
    let velvet = stock(&c, Species::Velvetpad, 1.0, 1.0, 1.0);
    let mut cache = BrickCache::default();
    let (a, b, n) = (springturf(1), springturf(17), springturf(25));
    let v = BrickKey::of(1, Site { x: 9, y: TOP, z: 2 });
    let cover_at = |faces: &CoverFaces, x: u32| faces.faces.iter().find(|f| f.face.site.x == x).map(|f| f.face.cover);

    // Step 0: springturf bricks at x 0 and 16, velvetpad at 8.
    let (_, f0) = fed.fill(&field(vec![(1, 2, st(1.0)), (2, 2, st(1.0)), (17, 2, st(1.0)), (9, 2, velvet)]), &[], 0);
    let f0 = f0.expect("fed");
    let b0 = cover::build(&f0, &mut cache).expect("built");
    assert_eq!(keys(&b0), BTreeSet::from([a, b, v]));

    // Step 1: a face appears at x 25 (a new brick), the face at 17 grazed to 0.3 of its cover.
    let (_, f1) = fed.fill(&field(vec![(1, 2, st(1.0)), (2, 2, st(1.0)), (17, 2, st(0.3)), (9, 2, velvet), (25, 2, st(1.0))]), &[], 10);
    let f1 = f1.expect("fed");
    assert!(cover_at(&f1, 25).is_some(), "the new face is fed");
    let shrunk = cover_at(&f1, 17).expect("the grazed face is fed");
    assert!((shrunk - 0.3).abs() < 1e-6, "the grazed face's cover is fed as it is now: {shrunk}");
    let b1 = cover::build(&f1, &mut cache).expect("built");
    assert!(keys(&b1).is_superset(&BTreeSet::from([a, v, n])), "the new face's brick is built, the others kept: {:?}", keys(&b1));
    // A sparse face may open completely (the meadow's blades thin with density), so the
    // grazed brick either draws otherwise or is gone; never its old model.
    let model = |built: &Built, k: BrickKey| built.bricks.iter().find(|x| x.key == k).map(|x| x.model.clone());
    let before = model(&b0, b).expect("brick at 16");
    assert!(model(&b1, b).is_none_or(|m| *m != *before), "the grazed brick still draws its full model");

    // Step 2: the face at 17 bare (cover 0) and the velvetpad gone from the field.
    let (_, f2) = fed.fill(&field(vec![(1, 2, st(1.0)), (2, 2, st(1.0)), (17, 2, st(0.0)), (25, 2, st(1.0))]), &[], 20);
    let f2 = f2.expect("fed");
    assert!(cover_at(&f2, 17).is_none() && cover_at(&f2, 9).is_none(), "bared and gone faces leave the feed");
    let b2 = cover::build(&f2, &mut cache).expect("built");
    assert_eq!(keys(&b2), BTreeSet::from([a, n]), "a brick whose faces all went is not built");

    // Step 3: no cover left anywhere: no faces, no bricks, no paint.
    let (_, f3) = fed.fill(&field(Vec::new()), &[], 30);
    let f3 = f3.expect("switch on: an empty list, still handed on");
    assert!(f3.faces.is_empty());
    let b3 = cover::build(&f3, &mut cache).expect("built");
    assert!(b3.bricks.is_empty() && b3.flat.is_empty() && b3.quarters.is_empty(), "nothing left to draw");
}

/// Requirement 6: adult velvetpad and stonecushion (8 x 8 faces each, a whole brick) build
/// bricks with cells, and every cell sits above the support (never in the ground) within
/// its brick's columns.
#[test]
fn adult_moss_of_both_species_builds_bricks_with_cells_above_their_support() {
    let mut fed = Fed::new(true);
    let c = fed.flora.config().clone();
    let mut cells = Vec::new();
    for z in 0..8 {
        for x in 8..16 {
            cells.push((x, z, stock(&c, Species::Velvetpad, 1.0, 1.0, 1.0)));
            cells.push((x + 8, z, stock(&c, Species::Stonecushion, 1.0, 1.0, 1.0)));
        }
    }
    let (_, faces) = fed.fill(&field(cells), &[], 0);
    let faces = faces.expect("fed");
    assert_eq!(faces.faces.len(), 128);
    let built = cover::build(&faces, &mut BrickCache::default()).expect("built");
    for (look, x0, sp) in [(1u8, 8.0f32, "velvetpad"), (2, 16.0, "stonecushion")] {
        let bricks: Vec<_> = built.bricks.iter().filter(|b| b.key.look == look).collect();
        assert_eq!(bricks.len(), 1, "{sp}: one brick for its 8 x 8 faces");
        let b = bricks[0];
        assert_eq!(b.pos[0], x0);
        let fine = &b.model.levels[0];
        assert!(fine.voxels > 0 && !fine.faces.is_empty(), "{sp}: adult moss draws cells");
        assert!(fine.origin[1] >= (TOP + 1) as f32 - 1e-6, "{sp}: a cell at or below the support top ({:?})", fine.origin);
        for a in [0, 2] {
            let (lo, hi) = (fine.origin[a], fine.origin[a] + fine.dims[a] as f32 * fine.size);
            assert!(lo >= -1e-6 && hi <= 8.0 + 1e-6, "{sp}: cells within the brick's 8 columns on axis {a}: {lo}..{hi}");
        }
    }
}

// ----------------------------------------------------------------------- the presenter

const SIZE: (u32, u32) = (96, 80);

/// Render frames (at most `frames`) until `done` holds; false if it never did.
fn frames_until(sink: &mut VoxelGpuSink<Offscreen>, frames: u32, mut done: impl FnMut(&VoxelGpuSink<Offscreen>) -> bool) -> bool {
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
    let view = CoreCamera::orthographic([16., 4., 4.], 0., 85., 16.).view(SIZE);
    let mut deadline = crate::sink::gpu::voxel::warm::Deadline::after(std::time::Duration::from_secs(90));
    for _ in 0..frames {
        sink.free_frame(&view, CoreLook::default(), SIZE, true).expect("a frame");
        if done(sink) {
            return true;
        }
        if deadline.passed() {
            break;
        }
    }
    false
}

/// The bricks the fine pass holds after `head` models: every expected brick drawn exactly
/// once, its instance naming a model past `head` equal to the brick's own, and no other
/// cover instance. A failure says what was found.
fn assert_bricks_drawn(sink: &VoxelGpuSink<Offscreen>, head: usize, want: &Built, what: &str) {
    let (core, _) = sink.core.as_ref().expect("a core");
    let models = core.fine_models().expect("a fine pass");
    let (instances, _) = core.fine_instances().expect("instances");
    assert_eq!(models.len(), head + want.bricks.len(), "{what}: the pass holds the head's models and one per brick");
    let ours: Vec<_> = instances.iter().filter(|i| i.key & cover::KEY != 0 && i.key & (1 << 62) == 0 && i.key & (1 << 63) == 0).collect();
    assert_eq!(ours.len(), want.bricks.len(), "{what}: one cover instance per brick");
    for b in &want.bricks {
        let mine: Vec<_> = ours.iter().filter(|i| i.key == b.key.id()).collect();
        assert_eq!(mine.len(), 1, "{what}: brick {:?} drawn once", b.key);
        assert!(mine[0].model >= head, "{what}: brick {:?} names model {} inside the head ({head})", b.key, mine[0].model);
        assert!(models[mine[0].model] == *b.model, "{what}: brick {:?}'s instance names another model", b.key);
    }
}

/// Requirement 4 (and the presenter's side of 3): the bricks arrive at a headless sink and
/// become fine instances after the animals' models; a building library arriving later moves
/// them past the buildings without dropping or doubling a brick or the building; a brick
/// whose faces go stops drawing.
#[test]
fn bricks_reach_the_fine_pass_after_the_animals_and_a_late_building_library_keeps_both() {
    let c = world_config();
    let mut cfg = VoxelConfig {
        px_per_voxel: 4, textures: false, vine_tiles: false, lighting: crate::voxel::Lighting::Lit,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    // The render core draws the lit tier only.
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    let mut sink = match VoxelGpuSink::offscreen(&cfg, proj, None) {
        Ok(s) => s,
        Err(e) => { eprintln!("skipped: no GPU device: {e:#}"); return; }
    };
    // The model folders are named from the checkout's root; a test runs in the crate's.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    sink.set_fine_enabled(true);
    sink.fine_config.models_dir = root.join(&sink.fine_config.models_dir);
    // FINE-PLANTS-9: the head the bricks follow is the animals' models and then the fine
    // plants' slots (`prepare_fine`); the plants' models are baked for 125 mm voxels, so the
    // fine pass takes this world's as 125 mm to load them (the cover bricks never read it).
    sink.fine_config.plants_dir = root.join(&sink.fine_config.plants_dir);
    sink.fine_voxel_m = 0.125;
    // The static fine models only: with the rigs loaded the test process dies of SIGSEGV
    // at exit, cover looks on or off (a teardown fault outside this branch's change).
    sink.fine_config.rigs.clear();
    let mut late = sink.buildings_config().clone();
    late.models_dir = root.join(&late.models_dir);
    assert!(late.models_dir.join("palette.json").exists(), "the building models are tracked game files: none at {}", late.models_dir.display());
    sink.set_buildings_config(crate::voxel::buildings::BuildingsConfig { enabled: false, ..late.clone() });

    let world = world();
    let flora = flora();
    let fauna = Fauna::new(FaunaConfig::default());
    let fc = flora.config().clone();
    let mut copier = SnapshotCopier::new(1);
    copier.set_cover_looks(true);
    let mut snap = PackSnapshot::default();
    let mut stage = |sink: &mut VoxelGpuSink<Offscreen>, f: &GroundCover, tick: u64| -> Arc<CoverFaces> {
        copier.fill(&world.view(), FloraView { field: f, tick, ..flora.view() }, fauna.view(), &mut snap);
        let faces = snap.cover_faces().expect("switch on: faces");
        assert!(sink.stage_snapshot(&mut snap), "staged");
        faces
    };
    // Springturf bricks at x 0 and 16, a velvetpad brick at 8, a stonecushion brick at 24.
    let st = |sp, x| (x, 2, stock(&fc, sp, 1.0, 1.0, 1.0));
    let first = field(vec![st(Species::Springturf, 1), st(Species::Springturf, 17), st(Species::Velvetpad, 9),
        st(Species::Velvetpad, 10), st(Species::Stonecushion, 25), st(Species::Stonecushion, 26)]);
    let faces = stage(&mut sink, &first, 0);
    let want = cover::build(&faces, &mut BrickCache::default()).expect("built");
    assert_eq!(want.bricks.len(), 4, "the fixture's four bricks");

    // The bricks come in before any building library.
    let animals = |s: &VoxelGpuSink<Offscreen>| s.fine_models.as_ref().map_or(0, Vec::len);
    let in_pass = |s: &VoxelGpuSink<Offscreen>, n: usize| s.core.as_ref().and_then(|(c, _)| c.fine_instances())
        .is_some_and(|(i, _)| i.iter().filter(|i| i.key & cover::KEY != 0 && i.key >> 62 == 0).count() == n)
        && s.cover_scene.owed() == 0;
    assert!(frames_until(&mut sink, 400, |s| in_pass(s, 4)), "the bricks never reached the fine pass");
    let head = animals(&sink);
    assert!(head > 0, "the fine plants' slots are in (assets/voxel-models/fine), so the bricks follow something");
    assert_bricks_drawn(&sink, head, &want, "before the buildings");

    // The building library arrives after the bricks, with one store standing.
    sink.set_buildings_config(late.clone());
    assert!(sink.wait_buildings(std::time::Duration::from_secs(60)), "the building models load (assets/building-models)");
    let lib = sink.buildings.lib.clone().expect("a library");
    let store = lib.index(crate::voxel::buildings::Subject::Store, late.candidate(crate::voxel::buildings::Subject::Store))
        .expect("the store's candidate");
    sink.set_standing(vec![crate::voxel::buildings::Standing {
        id: 5, subject: crate::voxel::buildings::Subject::Store, anchor: [4.0, 4.0, 5.0], cells: Vec::new(),
    }]);
    let moved = head + lib.models.len();
    assert!(frames_until(&mut sink, 20, |s| s.core.as_ref().and_then(|(c, _)| c.fine_models())
        .is_some_and(|m| m.len() == moved + 4) && in_pass(s, 4)), "the pass never took the buildings in");
    assert_bricks_drawn(&sink, moved, &want, "after the buildings");
    {
        let (core, _) = sink.core.as_ref().expect("a core");
        let models = core.fine_models().expect("models");
        assert!(models[head..moved] == lib.models[..], "the building models sit after the animals', whole");
        let (instances, _) = core.fine_instances().expect("instances");
        let built: Vec<_> = instances.iter().filter(|i| i.key == (1 << 62 | 5)).collect();
        assert_eq!(built.len(), 1, "the standing store drawn once");
        assert_eq!(built[0].model, head + store, "the store names its own model");
    }

    // A plant step on: the stonecushion brick's faces are gone, the rest as they were.
    let second = field(vec![st(Species::Springturf, 1), st(Species::Springturf, 17), st(Species::Velvetpad, 9),
        st(Species::Velvetpad, 10)]);
    let faces = stage(&mut sink, &second, 10);
    let want = cover::build(&faces, &mut BrickCache::default()).expect("built");
    assert_eq!(want.bricks.len(), 3);
    assert!(frames_until(&mut sink, 400, |s| in_pass(s, 3)), "the gone brick kept drawing");
    let (core, _) = sink.core.as_ref().expect("a core");
    let (instances, _) = core.fine_instances().expect("instances");
    let gone = BrickKey::of(2, Site { x: 25, y: TOP, z: 2 }).id();
    assert!(!instances.iter().any(|i| i.key == gone), "the gone brick is not drawn");
    for b in &want.bricks {
        let i = instances.iter().find(|i| i.key == b.key.id()).expect("a kept brick drawn");
        assert!(core.fine_models().unwrap()[i.model] == *b.model, "kept brick {:?} names its own model", b.key);
    }
    let errors = sink.gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
}


