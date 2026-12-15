//! Independent CPU contracts for RB-PACK. Hand-built worlds, fixed-seed bounded
//! properties, and whole-pack / row-by-row oracles. No device or window is opened.
#![forbid(unsafe_code)]

use super::super::*;
use cubarium_gpu::plants::{PlantList, unpack_cell};
use cubarium_voxel::{CellEdit, water};
use cubarium_voxel_flora::{CrownCache, FaceLayer, Stand};
use proptest::{
    prelude::*,
    test_runner::{Config as PropConfig, RngSeed, TestRunner},
};

fn runner(cases: u32, seed: u64) -> TestRunner {
    TestRunner::new(PropConfig {
        cases,
        rng_seed: RngSeed::Fixed(seed),
        failure_persistence: None,
        max_shrink_iters: 64,
        ..PropConfig::default()
    })
}

fn small() -> Config {
    Config {
        width: 32,
        height: 20,
        depth: 10,
        voxel_m: 0.125,
        seed: 0x5242,
        initial_aquifer_head_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        ..Config::default()
    }
}

fn bed(c: &Config) -> World {
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=9 {
                mat[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c.clone(), mat).unwrap();
    water::begin(&mut w);
    w
}

fn put(w: &mut World, x: u32, y: u32, z: u32, material: Material) {
    w.apply_batch(&[CellEdit {
        x: i64::from(x),
        y,
        z,
        material,
    }]);
}

fn pour(w: &mut World, x: u32, y: u32, z: u32, cells: f64) {
    w.apply(Command::AddWater {
        x: i64::from(x),
        y,
        z,
        volume_m3: cells * w.config().voxel_volume(),
    });
}

fn soak(w: &mut World, x: u32, z: u32) {
    pour(w, x, 10, z, 0.4);
    water::infiltrate(w, 1.0, 1);
}

fn view<'a>(f: &'a Flora, stands: &'a [Stand], tick: u64) -> FloraView<'a> {
    FloraView {
        stands: stands.into(),
        tick,
        crowns: CrownCache::none(),
        ..f.view()
    }
}

/// A synthetic model makes overlap, a moving first cell, and foliage states explicit.
fn library() -> Arc<ModelLibrary> {
    use crate::voxel::model::{ModelCell, PlantModel, PlantStep, StateInfo, Tag};
    let cells = |wide: bool| {
        let mut v = vec![ModelCell {
            offset: [0, 0, 0],
            material: 1,
            tag: Tag::Trunk,
        }];
        for x in if wide { -2..=2 } else { 0..=0 } {
            v.push(ModelCell {
                offset: [x, 2, 0],
                material: 3,
                tag: Tag::Foliage(0),
            });
        }
        v
    };
    let mut lib = ModelLibrary::default();
    for sp in [
        Species::Bloomcrown,
        Species::Umbrellafrond,
        Species::Springturf,
        Species::Vaulttree,
        Species::Glowcap,
    ] {
        lib.insert_plant(
            sp,
            PlantModel {
                steps: vec![PlantStep {
                    height_m: 1.0,
                    radius_m: 0.25,
                    variants: vec![{
                        let mut v = cells(true);
                        if sp == Species::Vaulttree {
                            v.push(ModelCell {
                                offset: [0, 0, -1],
                                material: 1,
                                tag: Tag::Trunk,
                            });
                        }
                        v
                    }],
                    states: vec![vec![cells(false)]],
                }],
                states: vec![
                    StateInfo {
                        name: "full".into(),
                        start: 1.0,
                    },
                    StateInfo {
                        name: "bare".into(),
                        start: 0.0,
                    },
                ],
                ..PlantModel::default()
            },
        );
    }
    Arc::new(lib)
}

struct CpuSide {
    side: Side,
    list: PlantList,
}

impl CpuSide {
    fn new(c: &Config, lib: Option<Arc<ModelLibrary>>, whole: bool) -> Self {
        let mut cfg = VoxelConfig {
            sim: cubarium_session::SimParams {
                world: c.clone(),
                ..Default::default()
            },
            lighting: Lighting::Lit,
            foliage_fade_s: 0.0,
            ..VoxelConfig::default()
        };
        cfg.light.volumetric = false;
        cfg.light.colour_fade_s = 0.0;
        cfg.light.emit_fade_s = 0.0;
        cfg.plants.turn = false;
        cfg.figures.plants = PlantDraw::Models;
        let proj =
            Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
        let params = params_of(&cfg, proj, true);
        let mut p = Packer::new(&params, lib, false, SpeciesFaces::default(), Emission::OFF);
        p.configure(&cfg, &params);
        // The pack-only equivalent of SkyBake::Never: no asynchronous sky work.
        p.light.as_mut().unwrap().bake = false;
        if whole {
            p = p.full_only();
        }
        Self {
            side: Side {
                packer: p,
                planes: Planes::junk(&params),
                owed: BrickOwed::new(c.width, c.height, c.depth),
                carried: Carried::default(),
            },
            list: PlantList::default(),
        }
    }

    fn pack(&mut self, v: &VoxelView<'_>, f: FloraView<'_>, a: FaunaView<'_>, hint: Hint<'_>) {
        let s = &mut self.side;
        let now = v.tick as f64;
        s.packer.set_film_now(Some(Instant::now()));
        s.packer.prepare_with(v, f, a, now, hint);
        let mut write = [true; SLOW_PLANES];
        for k in [PLANE_SKY, PLANE_CANOPY, PLANE_GLOW] {
            write[k] = false;
        }
        let mut key = 0;
        let mut out = s
            .planes
            .staging(write, &mut s.owed, &mut s.carried, &mut key);
        out.plants = Some(&mut self.list);
        let c = v.config;
        s.packer.fill_with(v, c.width, c.height, c.depth, out, hint);
    }
}

struct Pair {
    delta: CpuSide,
    whole: CpuSide,
}
impl Pair {
    fn new(c: &Config, lib: Option<Arc<ModelLibrary>>) -> Self {
        Self {
            delta: CpuSide::new(c, lib.clone(), false),
            whole: CpuSide::new(c, lib, true),
        }
    }
    fn pack(&mut self, v: &VoxelView<'_>, f: FloraView<'_>, a: FaunaView<'_>, what: &str) {
        self.delta.pack(v, f, a, Hint::default());
        self.whole.pack(v, f, a, Hint::default());
        // Preserve the actual plant number. The existing oracle resolves it away.
        let numbered = |l: &PlantList| {
            let mut cells: Vec<_> = l
                .cells
                .iter()
                .filter_map(|&c| {
                    let (xyz, plant, _, dying, _) = unpack_cell(c);
                    (!dying).then_some((xyz, plant, c[1] >> 20, c[3]))
                })
                .collect();
            cells.sort_unstable();
            let live = cells.iter().map(|c| c.1 as usize).max().unwrap_or(0);
            let recs: Vec<_> = l
                .plants
                .iter()
                .take(live + 1)
                .map(|p| [p.x.to_bits(), p.amp.to_bits(), p.lag.to_bits()])
                .collect();
            (cells, recs)
        };
        assert_eq!(
            numbered(&self.delta.list),
            numbered(&self.whole.list),
            "{what}: numbered plants"
        );
        same_texels(
            &self.whole.side.packer,
            &self.delta.side.packer,
            what,
            false,
        );
        assert_eq!(
            self.delta.side.packer.planes().3,
            self.whole.side.packer.planes().3,
            "{what}: canopy"
        );
        exact_pores(&self.delta.side.packer, v, what);
    }
}

fn exact_pores(p: &Packer, v: &VoxelView<'_>, what: &str) {
    let c = v.config;
    for col in 0..(c.width * c.depth) as usize {
        let (x, z) = (col % c.width as usize, col / c.width as usize);
        let mut held = vec![0u8; c.height as usize];
        let d = &p.delta;
        let mut end = None;
        for seg in &d.pore_segs[d.pore_at[col] as usize..d.pore_at[col + 1] as usize] {
            assert!(
                seg.lo <= seg.hi && seg.hi < c.height,
                "{what}: range bounds"
            );
            assert!(end.is_none_or(|e| e < seg.lo), "{what}: overlapping ranges");
            end = Some(seg.hi);
            held[seg.lo as usize..=seg.hi as usize].fill(seg.b);
        }
        for y in 0..c.height {
            let expected =
                (v.pore(c.index(x as i64, y, z as u32)).clamp(0.0, 1.0) as f32 * 255.0 + 0.5) as u8;
            assert_eq!(
                held[y as usize], expected,
                "{what}: held pore ({x},{y},{z})"
            );
        }
    }
}

fn plants(w: &World) -> Flora {
    let mut fc = FloraConfig::default();
    for sp in [
        Species::Bloomcrown,
        Species::Umbrellafrond,
        Species::Springturf,
        Species::Vaulttree,
        Species::Glowcap,
    ] {
        let sc = fc.species_mut(sp);
        sc.foliage_state_below = vec![0.5];
        sc.foliage_state_hysteresis = 0.05;
    }
    let mut f = Flora::new(fc);
    for (x, sp) in [
        (6, Species::Bloomcrown),
        (9, Species::Umbrellafrond),
        (23, Species::Springturf),
    ] {
        let wood = f.config().species(sp).wood_max * 0.8;
        assert!(f.apply(
            w,
            FloraCommand::Seed {
                x,
                z: 3,
                species: sp,
                wood
            }
        ));
    }
    f
}

#[test]
fn same_slot_drawn_inputs_and_lifecycle_match_whole() {
    let c = small();
    let mut w = bed(&c);
    let mut f = plants(&w);
    let a = Fauna::new(FaunaConfig::default());
    let mut pair = Pair::new(&c, Some(library()));
    pair.pack(&w.view(), f.view(), a.view(), "initial");
    pair.pack(&w.view(), f.view(), a.view(), "unchanged fast path");
    let original = f.view().stands.to_vec();
    let mut stands = original.clone();
    stands[0].moisture = 0.0;
    pair.pack(
        &w.view(),
        view(&f, &stands, 0),
        a.view(),
        "same id/slot, wilt changed",
    );
    stands[0].moisture = 1.0;
    stands[0].crop.phase = cubarium_voxel_flora::CropPhase::Fruit;
    stands[0].fruit = f.config().species(stands[0].species).fruit_cap;
    pair.pack(
        &w.view(),
        view(&f, &stands, 0),
        a.view(),
        "ripeness changed",
    );
    // The animal's public consumption API runs between plant steps.
    let st = f.view().stands[0];
    let taken = f.take_foliage(st.site, st.foliage * 0.8).expect("bite");
    assert!(
        taken.organic > 0.0,
        "fixture: consumption really changed foliage"
    );
    pair.pack(&w.view(), f.view(), a.view(), "between-step bite");
    assert!(f.apply(&w, FloraCommand::Clear { x: 9, z: 3 }));
    pair.pack(&w.view(), f.view(), a.view(), "death");
    seed(&mut f, &w, 9, 3, Species::Vaulttree, 0.7);
    pair.pack(&w.view(), f.view(), a.view(), "slot reused");
    seed(&mut f, &w, 16, 3, Species::Umbrellafrond, 0.5);
    pair.pack(&w.view(), f.view(), a.view(), "new stand");
    for _ in 0..2 {
        w.step_with(1);
        f.step(&mut w);
        pair.pack(&w.view(), f.view(), a.view(), "plant step");
    }
}

#[test]
fn changed_neighbour_rewrites_shared_canopy_columns() {
    let c = small();
    let w = bed(&c);
    let f = plants(&w);
    let a = Fauna::new(FaunaConfig::default());
    let mut pair = Pair::new(&c, Some(library()));
    let mut st = f.view().stands.to_vec();
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "initial");
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "keep both");
    let before = pair.delta.side.packer.planes().3.to_vec();
    st[1].foliage *= 0.05;
    for n in &mut st[1].layer_stock {
        *n *= 0.05;
    }
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "neighbour thinned");
    assert_ne!(
        before,
        pair.whole.side.packer.planes().3,
        "fixture: canopy bytes moved"
    );
}

#[test]
fn dirty_overlap_split_and_first_cell_moves_keep_numbering() {
    runner(8, 0x5242_0004)
        .run(
            &(
                1u32..5,
                prop::collection::vec((0usize..3, any::<bool>()), 3..8),
            ),
            |(shift, events)| {
                let c = small();
                let w = bed(&c);
                let f = plants(&w);
                let a = Fauna::new(FaunaConfig::default());
                let mut st = f.view().stands.to_vec();
                st[1].site.x = st[0].site.x + shift;
                let mut pair = Pair::new(&c, Some(library()));
                pair.pack(&w.view(), view(&f, &st, 0), a.view(), "overlap");
                for (k, present) in events {
                    let mut active = st.clone();
                    if present {
                        active[k].site.x = (active[k].site.x + 2) % c.width;
                        while active
                            .iter()
                            .enumerate()
                            .any(|(i, s)| i != k && s.site == active[k].site)
                        {
                            active[k].site.x = (active[k].site.x + 1) % c.width;
                        }
                        active.sort_by_key(|s| (s.site, s.place));
                    } else {
                        active.remove(k);
                    }
                    pair.pack(
                        &w.view(),
                        view(&f, &active, 0),
                        a.view(),
                        "merge/split/first cell",
                    );
                    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "restore");
                }
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn sparse_dense_and_missing_water_journals_refresh_next_pack() {
    let mut c = small();
    c.rain_m_per_s = 0.03;
    let mut w = bed(&c);
    // More than a brick's wet cells forces the sparse-brick path, not the wet-set path.
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 11..14 {
                pour(&mut w, x, y, z, 0.4);
            }
        }
    }
    let f = Flora::new(FloraConfig::default());
    let a = Fauna::new(FaunaConfig::default());
    let mut pair = Pair::new(&c, None);
    pair.pack(&w.view(), f.view(), a.view(), "initial wet set");
    let key = w.free_water_key();
    pour(&mut w, 4, 12, 3, 0.3);
    let ch = w.free_water_changes_since(key).unwrap();
    assert!(!ch.is_dense() && !ch.is_empty(), "fixture: sparse journal");
    pair.pack(&w.view(), f.view(), a.view(), "sparse");
    for kind in 0..3 {
        let old = w.free_water_key();
        w = match kind {
            0 => w.clone(),
            1 => World::load(&w.save()).unwrap(),
            _ => bed(&c),
        };
        water::begin(&mut w);
        pour(&mut w, 18, 17, 8, 0.8);
        soak(&mut w, 18, 8);
        assert!(
            w.free_water_changes_since(old).is_none(),
            "fixture: new identity"
        );
        pair.pack(&w.view(), f.view(), a.view(), "clone/load/replacement");
    }
    let key = w.free_water_key();
    water::rain(&mut w);
    assert!(
        w.free_water_changes_since(key).unwrap().is_dense(),
        "fixture: rain is dense"
    );
    pair.pack(&w.view(), f.view(), a.view(), "dense rain");
    let old = w.free_water_key();
    let old_soil = w.soil_water_key();
    for _ in 0..65 {
        pour(&mut w, 27, 15, 7, 0.01);
        let _ = w.free_water_key();
        soak(&mut w, 3, 3);
        w.apply(Command::WithdrawPore {
            x: 3,
            y: 9,
            z: 3,
            volume_m3: c.voxel_volume(),
        });
        let _ = w.soil_water_key();
    }
    assert!(
        w.soil_water_changes_since(old_soil).is_none(),
        "fixture: soil reader lost history"
    );
    assert!(
        w.free_water_changes_since(old).is_none(),
        "fixture: reader lost history"
    );
    pair.pack(&w.view(), f.view(), a.view(), "65 versions behind");
}

#[test]
fn pore_ranges_are_exact_after_sparse_edits_and_global_head_moves() {
    runner(6, 0x5242_0002)
        .run(
            &prop::collection::vec((0u32..32, 0u32..10, 1u32..9, any::<bool>()), 3..7),
            |events| {
                let c = small();
                let mut w = bed(&c);
                let f = Flora::new(FloraConfig::default());
                let a = Fauna::new(FaunaConfig::default());
                let mut pair = Pair::new(&c, None);
                pair.pack(&w.view(), f.view(), a.view(), "dry");
                let old = w.soil_water_key();
                soak(&mut w, 3, 3);
                let ch = w.soil_water_changes_since(old).unwrap();
                assert!(
                    !ch.is_empty() && !ch.is_dense(),
                    "fixture: sparse soil write"
                );
                pair.pack(&w.view(), f.view(), a.view(), "sparse pore rise");
                w.apply(Command::WithdrawPore {
                    x: 3,
                    y: 9,
                    z: 3,
                    volume_m3: c.voxel_volume(),
                });
                pair.pack(&w.view(), f.view(), a.view(), "pore fall");
                for (x, z, y, build) in events {
                    put(
                        &mut w,
                        x,
                        y,
                        z,
                        if build { Material::Rock } else { Material::Air },
                    );
                    pair.pack(&w.view(), f.view(), a.view(), "range split/rejoin");
                }
                w.apply(Command::ChargeAquifer { volume_m3: 100.0 });
                water::water_table(&mut w, 1);
                let sat = w.view().soil().unwrap().sat_rows();
                assert!(sat > 1, "fixture: saturated zone rose");
                pair.pack(&w.view(), f.view(), a.view(), "global saturated rise");

                w.apply(Command::ChargeAquifer { volume_m3: -1000.0 });
                water::water_table(&mut w, 1);
                assert!(
                    w.view().soil().unwrap().sat_rows() < sat,
                    "fixture: zone fell"
                );
                pair.pack(&w.view(), f.view(), a.view(), "global saturated fall");
                w.apply(Command::ChargeAquifer { volume_m3: 100.0 });
                water::water_table(&mut w, 1);
                pair.pack(&w.view(), f.view(), a.view(), "zone restored");
                let before_edit = w.view().soil().unwrap().sat_rows();
                w.apply(Command::ChargeAquifer { volume_m3: -1000.0 });
                // This one-column edit cannot draw water from the now empty aquifer.
                put(&mut w, 3, 0, 3, Material::Soil);
                assert!(
                    w.view().soil().unwrap().sat_rows() < before_edit,
                    "fixture: local edit lowers the global zone"
                );
                pair.pack(
                    &w.view(),
                    f.view(),
                    a.view(),
                    "local edit moved distant pore columns",
                );
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn journalled_soil_is_copied_even_when_snapshot_is_refilled() {
    let c = small();
    let mut w = bed(&c);
    let f = Flora::new(FloraConfig::default());
    let a = Fauna::new(FaunaConfig::default());
    let mut copier = snapshot::SnapshotCopier::new(16);
    let mut mirror = Mirror::default();
    let mut snap = PackSnapshot::default();
    let mut held = CpuSide::new(&c, None, false);
    for tick in 0..5 {
        copier.fill(&w.view(), f.view(), a.view(), &mut snap);
        // A journalled write after fill, before apply: the earlier copy is still numbered.
        let key = w.soil_water_key();
        soak(&mut w, 3 + tick, 3);
        assert!(!w.soil_water_changes_since(key).unwrap().is_empty());
        copier.fill(&w.view(), f.view(), a.view(), &mut snap);
        mirror.apply(&mut snap);
        let (v, sf, sa) = mirror.views(&snap);
        for i in 0..c.cells() {
            assert_eq!(v.pore(i), w.view().pore(i), "fill {tick}: soil cell {i}");
        }
        held.pack(&v, sf, sa, mirror.hint(&snap));
        exact_pores(&held.side.packer, &w.view(), "snapshot exact this pack");
        let mut fresh = CpuSide::new(&c, None, true);
        fresh.pack(&w.view(), f.view(), a.view(), Hint::default());
        same_texels(
            &fresh.side.packer,
            &held.side.packer,
            "snapshot versus live full",
            false,
        );
        mirror.packed();
    }
}

#[test]
fn column_fills_matches_each_row_in_edge_empty_and_split_columns() {
    runner(16, 0x5242_0005)
        .run(
            &(
                2u32..12,
                3u32..30,
                1u32..6,
                prop::collection::vec(any::<u8>(), 1..30),
            ),
            |(width, height, depth, pattern)| {
                let c = Config {
                    width,
                    height,
                    depth,
                    ..small()
                };
                let mut mat = vec![Material::Air; c.cells()];
                for z in 0..depth {
                    for x in 0..width {
                        if x == 0 && z == 0 {
                            continue;
                        } // guaranteed empty edge column
                        for y in 0..height {
                            mat[c.index(i64::from(x), y, z)] =
                                match pattern[(x + y + z) as usize % pattern.len()] % 4 {
                                    0 => Material::Air,
                                    1 => Material::Bedrock,
                                    2 => Material::Rock,
                                    _ => Material::Soil,
                                };
                        }
                    }
                }
                let mut w = World::from_terrain(c.clone(), mat).unwrap();
                water::begin(&mut w);
                for z in 0..depth {
                    for x in 0..width {
                        for y in 0..height {
                            let original = w.view().material_at(i64::from(x), y, z);
                            if c.materials.pore_capacity(original) > 0.0 {
                                put(&mut w, x, y, z, Material::Air);
                                pour(&mut w, x, y, z, 0.2);
                                put(&mut w, x, y, z, original);
                            }
                        }
                    }
                }
                for saturated in [false, true, false] {
                    w.apply(Command::ChargeAquifer {
                        volume_m3: if saturated { 100.0 } else { -1000.0 },
                    });
                    water::water_table(&mut w, 1);
                    let v = w.view();
                    let soil = v.soil().unwrap();
                    for col in 0..(width * depth) as usize {
                        let mut rows = vec![0.0; height as usize];
                        let mut end = None;
                        soil.column_fills(&c.materials, col, |lo, hi, fill| {
                            assert!(
                                lo <= hi && hi < height,
                                "range {lo}..={hi} outside height {height}"
                            );
                            assert!(
                                end.is_none_or(|e| e < lo),
                                "ranges must be disjoint and ascending"
                            );
                            end = Some(hi);
                            rows[lo as usize..=hi as usize].fill(fill);
                        });
                        for y in 0..height {
                            prop_assert_eq!(
                                rows[y as usize],
                                soil.fill(&c.materials, col, y),
                                "column {}, row {}",
                                col,
                                y
                            );
                        }
                    }
                }
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn under_and_fungus_dependencies_are_not_kept_with_their_own_record() {
    let c = small();
    let mut w = bed(&c);
    let f = plants(&w);
    let a = Fauna::new(FaunaConfig::default());
    let mut st = f.view().stands.to_vec();
    let mut under = st[2];
    under.id += 100;
    under.site = st[0].site;
    under.place = FaceLayer::Under;
    let mut fungus = st[0];
    fungus.id += 200;
    fungus.species = Species::Glowcap;
    fungus.place = FaceLayer::Fungus;
    let sc = f.config().species(Species::Glowcap);
    fungus.wood = sc.wood_max * 0.8;
    fungus.foliage = fungus.wood * sc.alpha;
    fungus.layer_stock.fill(0.0);
    fungus.layer_stock[0] = fungus.foliage;
    st.extend([under, fungus]);
    st.sort_by_key(|s| (s.site, s.place));
    let mut pair = Pair::new(&c, Some(library()));
    pair.pack(
        &w.view(),
        view(&f, &st, 0),
        a.view(),
        "under and fungus initial",
    );
    pair.pack(
        &w.view(),
        view(&f, &st, 0),
        a.view(),
        "eligible same own records",
    );
    let before: Vec<_> = pair.whole.side.packer.stands.cells().collect();
    let top = st
        .iter_mut()
        .find(|s| s.site == under.site && s.place == FaceLayer::Plant)
        .unwrap();
    top.species = Species::Vaulttree;
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "top trunk changed");
    assert_ne!(
        before,
        pair.whole.side.packer.stands.cells().collect::<Vec<_>>(),
        "fixture: top dependency moves drawn cells"
    );
    let drawn = crate::voxel::stand::drawn_site(&w.view(), view(&f, &st, 0), &fungus);
    let mut neighbour = st[0];
    neighbour.site = drawn;
    neighbour.id += 300;
    neighbour.place = FaceLayer::Plant;
    st.push(neighbour);
    st.sort_by_key(|s| (s.site, s.place));
    pair.pack(
        &w.view(),
        view(&f, &st, 0),
        a.view(),
        "fungus neighbour occupied",
    );
    assert_ne!(
        drawn,
        crate::voxel::stand::drawn_site(&w.view(), view(&f, &st, 0), &fungus),
        "fixture: fungus changes face"
    );
    put(&mut w, 7, 10, 3, Material::Rock);
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "build beside fungus");
    put(&mut w, 7, 10, 3, Material::Air);
    pair.pack(&w.view(), view(&f, &st, 0), a.view(), "dig beside fungus");
}

#[test]
fn unchanged_foliage_continues_settling_and_can_unsettle() {
    use crate::voxel::stand::Stands;
    use std::time::Duration;
    let c = small();
    let w = bed(&c);
    let f = plants(&w);
    let lib = library();
    let mut st = f.view().stands.to_vec();
    let mut delta = Stands::empty(c.width, c.height, c.depth);
    let mut whole = Stands::empty(c.width, c.height, c.depth);
    delta.set_incremental(true);
    whole.set_incremental(false);
    for s in [&mut delta, &mut whole] {
        s.set_plant_turn(false);
        s.set_foliage_fade_s(1.0);
    }
    let start = Instant::now();
    let mut previous = Vec::new();
    let mut changes = 0;
    for (k, millis) in [0, 100, 350, 600, 1200, 1400, 1650, 1900, 2500]
        .into_iter()
        .enumerate()
    {
        if k == 1 || k == 5 {
            let fraction = if k == 1 { 0.1 } else { 1.0 };
            st[0].foliage = fraction * f.config().species(st[0].species).alpha * st[0].wood;
            st[0].layer_stock.fill(0.0);
            st[0].layer_stock[0] = st[0].foliage;
        }
        for s in [&mut delta, &mut whole] {
            s.set_film_now(Some(start + Duration::from_millis(millis)));
            s.rebuild_with(&w.view(), view(&f, &st, 0), &lib);
        }
        let marks = |s: &Stands| {
            let mut cells = s
                .cells()
                .map(|(x, y, z)| {
                    let p = s.at(i64::from(x), i64::from(y), z);
                    ((x, y, z), p.is_block(), s.style(p))
                })
                .collect::<Vec<_>>();
            cells.sort_by_key(|c| c.0);
            cells
        };
        let got = marks(&delta);
        assert_eq!(got, marks(&whole), "foliage frame {k} ({millis} ms)");
        if k > 0 && got != previous {
            changes += 1;
        }
        previous = got;
    }
    assert!(
        changes >= 2,
        "fixture: both foliage transitions changed drawn cells"
    );
}

#[test]
fn each_journalled_soil_fill_is_current_after_the_previous_was_consumed() {
    let c = small();
    let mut w = bed(&c);
    let f = Flora::new(FloraConfig::default());
    let a = Fauna::new(FaunaConfig::default());
    let mut copier = snapshot::SnapshotCopier::new(16);
    let mut mirror = Mirror::default();
    let mut snap = PackSnapshot::default();
    for tick in 0..4 {
        if tick > 0 {
            let key = w.soil_water_key();
            soak(&mut w, 3 + tick, 3);
            assert!(
                !w.soil_water_changes_since(key).unwrap().is_empty(),
                "fixture: journalled soil write"
            );
        }
        copier.fill(&w.view(), f.view(), a.view(), &mut snap);
        mirror.apply(&mut snap);
        let (v, _, _) = mirror.views(&snap);
        for i in 0..c.cells() {
            assert_eq!(v.pore(i), w.view().pore(i), "fill {tick}, soil {i}");
        }
        mirror.packed();
    }
}
