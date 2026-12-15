//! STEP3-ENCODE mechanism checks: **the sparse walk sends what the full walk sends**. Two
//! encoders take the same snapshots (or the same live views with a hand-written description);
//! one may follow each snapshot's flora description ([`Encoder::set_sparse`]), the other walks
//! every stand and redraws the vine tiles whole, as the encoder did before this package. Their
//! packets must be equal record for record (slots, shapes, rows, marks, slot changes), and
//! their images a fresh encoder's whole image. Each case also checks the sparse walk actually
//! ran and found what it should (so a test cannot pass by falling back). Hand-built plots;
//! every rate a fixture leans on is set here.
#![forbid(unsafe_code)]

use std::sync::Arc;

use super::super::feed::{FieldDelta, FieldFeed};
use super::super::snapshot::flora_changes::StandChanges;
use super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as WorldConfig, Material, Materials, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, Site, Species, Splices, VineSeed};

const E: u32 = 40;

fn pool() -> Arc<rayon::ThreadPool> {
    Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap())
}

fn models(w: &World) -> Arc<ModelLibrary> {
    Arc::new(ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), w.config().voxel_m).unwrap())
}

fn encoder_config(w: &World) -> VoxelConfig {
    VoxelConfig { sim: cubarium_session::SimParams { world: w.config().clone(), ..Default::default() }, lighting: Lighting::Lit, ..Default::default() }
}

/// The pair under test: `(sparse, full)`, both with the vine tile layer and the pool.
fn pair(w: &World, tiles: bool) -> (Encoder, Encoder) {
    let (cfg, lib) = (encoder_config(w), models(w));
    let p = pool();
    let mut a = Encoder::new(&cfg, lib.clone()).unwrap();
    let mut b = Encoder::new(&cfg, lib).unwrap();
    for (e, sparse) in [(&mut a, true), (&mut b, false)] {
        e.set_vine_tiles(tiles);
        e.set_pool(Some(p.clone()));
        e.set_sparse(sparse);
    }
    (a, b)
}

/// **The two packets are the same**, record for record.
fn same(a: &Encoded, b: &Encoded, what: &str) {
    assert_eq!(bytemuck::cast_slice::<Instance, u8>(&a.upserts), bytemuck::cast_slice::<Instance, u8>(&b.upserts), "{what}: upserts ({} and {})", a.upserts.len(), b.upserts.len());
    assert_eq!(a.removes, b.removes, "{what}: removes");
    assert_eq!(a.slots, b.slots, "{what}: slots taken");
    assert_eq!(a.instances_whole, b.instances_whole, "{what}: whole instances");
    assert_eq!((a.shapes_from, &a.shapes), (b.shapes_from, &b.shapes), "{what}: shapes");
    assert_eq!(a.rows, b.rows, "{what}: colour rows");
    assert_eq!((&a.marks.cells, &a.marks.words, a.marks.whole), (&b.marks.cells, &b.marks.words, b.marks.whole), "{what}: marks");
    assert_eq!(a.styles, b.styles, "{what}: mark styles");
    assert_eq!(a.unmodelled, b.unmodelled, "{what}: unmodelled");
    assert_eq!(a.changes, b.changes, "{what}: slot changes");
    let glow = |e: &Encoded| e.glow.as_ref().map(|g| g.steady.clone());
    assert!(glow(a) == glow(b), "{what}: steady glow");
}

/// The same encoder and changes, with a render-only cover or the full simulation copy.
#[test]
fn published_cover_packets_match_full_cover_packets() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut live, mut full) = pair(&world, true);
    full.set_sparse(true);
    let (mut lc, mut fc) = (SnapshotCopier::new(0), SnapshotCopier::new(0));
    let (mut lf, mut ff) = (FieldFeed::new(pool()), FieldFeed::new(pool()));
    let (mut ls, mut fs) = (PackSnapshot::default(), PackSnapshot::default());
    let face = flora.view().cover.iter().next().unwrap().face;
    let nectar = flora.config().latticevine.nectar_per_flower();
    for i in 0..8 {
        match i {
            1 => assert!(flora.set_spur(face, cubarium_voxel_flora::SpurPhase::Flower, nectar)),
            2 => assert!(flora.take_nectar(face, nectar / 2.0).is_some()),
            3 => assert!(flora.take_nectar(face, nectar).is_some()),
            5.. => tick(&mut flora, &mut world),
            _ => {}
        }
        lc.fill_live_scene(&world.view(), &flora, &fauna, &mut lf, &mut ls);
        fc.fill_scene(&world.view(), flora.view(), fauna.view(), &mut ff, &mut fs);
        let now = f64::from(i) * cubarium_voxel::DT;
        let a = live.encode_snapshot(&mut ls, now);
        let b = full.encode_snapshot(&mut fs, now);
        same(&a, &b, &format!("cover publication {i}"));
        assert_eq!((&a.material, &a.fields, &a.freed), (&b.material, &b.fields, &b.freed));
        for clock in [now, now + 0.25] {
            assert!(a.glow.as_ref().unwrap().at(clock) == b.glow.as_ref().unwrap().at(clock));
        }
    }
}

/// HOOK-MEASURE: **the serial switch changes nothing the snapshot carries**. Two copiers and
/// two feeds read the same live world every post, one running the scene's parts (and the
/// feed's water and pore) one after another, the other all at once; their snapshots encode to
/// the same packets, material and field records, through plant steps, free water arriving and
/// draining, a dig, and a snapshot refilled before it is taken.
#[test]
fn the_serial_hook_switch_changes_no_snapshot() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut ea, mut eb) = pair(&world, true);
    eb.set_sparse(true);
    let (mut ca, mut cb) = (SnapshotCopier::new(0), SnapshotCopier::new(0));
    let (mut fa, mut fb) = (FieldFeed::new(pool()), FieldFeed::new(pool()));
    (ca.serial, fa.serial, cb.serial, fb.serial) = (false, false, true, true);
    let (mut sa, mut sb) = (PackSnapshot::default(), PackSnapshot::default());
    let mut now = 0.0;
    for k in 0..120u32 {
        match k {
            // Free water on the plot (the water lane), then a dig into the wet soil.
            5 | 6 | 30 => {
                for x in 2..8 {
                    world.apply(WorldCommand::AddWater { x, y: 3, z: 3, volume_m3: 0.01 });
                }
            }
            20 => {
                world.apply(WorldCommand::SetMaterial { x: 4, y: 2, z: 3, material: Material::Air });
            }
            // Filled and stepped before the encoders take it (the kept merge).
            40 | 41 => {
                ca.fill_live_scene(&world.view(), &flora, &fauna, &mut fa, &mut sa);
                cb.fill_live_scene(&world.view(), &flora, &fauna, &mut fb, &mut sb);
            }
            _ => {}
        }
        tick(&mut flora, &mut world);
        now += 0.05;
        ca.fill_live_scene(&world.view(), &flora, &fauna, &mut fa, &mut sa);
        cb.fill_live_scene(&world.view(), &flora, &fauna, &mut fb, &mut sb);
        let a = ea.encode_snapshot(&mut sa, now);
        let b = eb.encode_snapshot(&mut sb, now);
        let what = format!("post {k}");
        same(&a, &b, &what);
        assert_eq!((&a.material, &a.fields, &a.freed), (&b.material, &b.fields, &b.freed), "{what}: material and field records");
        let walked = |c: &super::super::feed::FeedCounts| {
            (c.water_emitted, c.water_bricks, c.water_dense, c.pore_columns, c.pore_columns_emitted, c.pore_emitted, c.pore_bricks, c.pore_dense)
        };
        assert_eq!(walked(&fa.counts), walked(&fb.counts), "{what}: the feed walked the same");
    }
    assert!(fa.water_shadow().iter().any(|&b| b != 0), "fixture: free water reached the water lane");
}

/// The film's current strength and the time it has eased both matter. The dense
/// encoder revisits every site, including sites whose last film was just removed.
#[test]
fn sparse_film_matches_the_full_walk_through_edits_removals_and_quiet_frames() {
    use cubarium_voxel_flora::Ground;
    let world = plot(24, 8, 0.25, |_| 0.6);
    let flora = Flora::new(FloraConfig { voxel_m: 0.25, ..Default::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut sparse, mut dense) = pair(&world, true);
    let mut ground = Vec::<Ground>::new();
    let mut rng = 71u32;
    let mut marked = false;
    for frame in 0..120 {
        let mut delta = StandChanges::default();
        if frame < 88 && frame % 4 != 3 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let site = Site { x: (rng >> 16) % 8, y: 2, z: 1 };
            let slot = ground.binary_search_by_key(&site, |g| g.site);
            if rng % 3 == 0 {
                if let Ok(i) = slot { ground.remove(i); }
            } else {
                let stock = flora.config().film_capacity_per_m2 * 0.25_f64.powi(2)
                    * f64::from(1 + (rng >> 8) % 8) / 8.0;
                let i = slot.unwrap_or_else(|i| { ground.insert(i, Ground::new(site, 0.0)); i });
                ground[i].film = stock;
            }
            delta.ground.push(site);
        }
        let f = FloraView { ground: &ground, ..flora.view() };
        let now = f64::from(frame) * 0.11;
        let a = sparse.encode_since(&world.view(), f, fauna.view(), now, Some(&delta));
        let b = dense.encode_since(&world.view(), f, fauna.view(), now, Some(&delta));
        marked |= !a.marks.words.is_empty();
        same(&a, &b, &format!("film frame {frame}"));
    }
    assert!(marked);
}

/// A soil strip `width × depth` at `voxel_m`, two voxels deep, row `z` wetted to `pore(z)` of
/// its capacity, and a rock wall across `z = 6` (`x` 14..=22, `y` 3..=5).
fn plot(width: u32, depth: u32, voxel_m: f64, pore: impl Fn(u32) -> f64) -> World {
    let config = WorldConfig { width, height: 10, depth, voxel_m, seed: 11, rain_m_per_s: 0.0, soil_hold_deg: 0.0, ..WorldConfig::default() };
    let mut world = World::empty(config);
    let cap = Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                if pore(z) > 0.0 {
                    world.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore(z) * cap });
                }
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for x in 14..=22 {
        for y in 3..=5 {
            world.apply(WorldCommand::SetMaterial { x, y, z: 6, material: Material::Rock });
        }
    }
    world
}

/// **A busy plot on a spread plant step**: springturf donors dropping packages beside them
/// (births every slice), bloomcrowns, a dry band of starving umbrellafronds (deaths) with
/// springturf beneath some (a plant under a plant), glowcaps on the donors' faces and beside
/// them (drawn beside the plant they share a face with), two latticevines on the wall.
fn busy(slices: u32) -> (World, Flora) {
    let (w, d) = (40u32, 12u32);
    let world = plot(w, d, 0.25, |z| if z >= 10 { 0.0 } else { 0.6 });
    let mut c = FloraConfig { step_every: E, plant_slices: slices, voxel_m: 0.25, ..FloraConfig::default() }.drop_seeds_checked_each_tick();
    {
        let s = c.species_mut(Species::Springturf);
        s.propagule_rate = 3.0;
        s.reserve_cap = 40.0;
    }
    c.species_mut(Species::Umbrellafrond).maintenance *= 1e4;
    let mut flora = Flora::new(c);
    let turf = flora.config().species(Species::Springturf).wood_max;
    for x in (1..i64::from(w)).step_by(4) {
        for z in [1u32, 4, 8] {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood: turf }));
        }
    }
    for x in (3..i64::from(w)).step_by(8) {
        assert!(flora.apply(&world, Command::Seed { x, z: 2, species: Species::Bloomcrown, wood: 0.4 }));
    }
    let alive = flora.config().species(Species::Umbrellafrond).alive_min;
    for x in (0..i64::from(w)).step_by(2) {
        for z in 10..d {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood: alive * 1.0001 }));
        }
    }
    for x in (0..i64::from(w)).step_by(6) {
        let site = Site { x: x as u32, y: 2, z: 10 };
        let wood = flora.config().species(Species::Springturf).alive_min * 2.0;
        flora.apply(&world, Command::SeedBeneath { site, species: Species::Springturf, wood });
    }
    let cap = flora.config().species(Species::Glowcap).wood_max * 0.6;
    for (x, z) in [(1i64, 4u32), (5, 4), (9, 1), (10, 4), (13, 8), (2, 9)] {
        flora.apply(&world, Command::Seed { x, z, species: Species::Glowcap, wood: cap });
    }
    // On the wall's camera side (`-z` faces, rooted at `z = 5`): the faces the tile layer draws.
    for (root_x, faces) in [(16u32, [16u32, 17]), (20, [20, 19])] {
        let first = Face::new(root_x, 3, 6, FaceDir::NegZ);
        let seed = VineSeed { root: Site { x: root_x, y: 2, z: 5 }, first, reserve: 20.0, lineage: None };
        let id = flora.seed_vine(&world, seed).expect("a founder vine roots at the wall's foot");
        assert!(flora.cover_face(&world, id, Face::new(faces[1], 3, 6, FaceDir::NegZ), 1.0));
        assert!(flora.cover_face(&world, id, Face::new(faces[0], 4, 6, FaceDir::NegZ), 1.0));
    }
    (world, flora)
}

fn tick(flora: &mut Flora, world: &mut World) {
    world.step();
    flora.step_clocked(world, 1);
}

/// The cells a record keeps now (`model::keeps` by its fills and accent), placed and turned.
fn cells(r: &Instance, shapes: &[ShapeDef]) -> Vec<([i32; 3], u8)> {
    let below = |t: f64, fill: u32| fill >= FULL || ((t * f64::from(FULL)) as u32) < fill;
    let id = r.stand_id();
    let fruit = (r.bits >> SPECIES_SHIFT) & 0xFF == Species::Lanternberry.index() as u32;
    let (ax, ay, az) = ((r.anchor & 4095) as i32, ((r.anchor >> 12) & 1023) as i32, ((r.anchor >> 22) & 1023) as i32);
    let q = (r.bits & BIT_QUARTER) as u8;
    let mut out: Vec<([i32; 3], u8)> = shapes[r.shape as usize]
        .cells
        .iter()
        .filter(|c| match Tag::from_byte(c.tag) {
            Some(Tag::Foliage(l) | Tag::Drape(l)) => below(model::keep_threshold(id, c.offset, l), r.fill.get(usize::from(l)).copied().unwrap_or(FULL)),
            Some(Tag::Accent) if c.material == model::WARM => {
                if fruit { below(model::keep_threshold(id, c.offset, model::FRUIT_LAYER), r.accent) } else { r.accent == FULL }
            }
            _ => true,
        })
        .map(|c| {
            let (dx, dz) = model::turn(q, c.offset[0], c.offset[2]);
            ([ax + dx, ay + c.offset[1], az + dz], c.tag)
        })
        .collect();
    out.sort_unstable();
    out
}

/// What a live record draws, its slot and clock aside: placement, colour state, canopy, wind
/// and its cells.
type Look = (u32, u32, u32, u32, [u32; 3], [[u32; 2]; LAYERS], Vec<([i32; 3], u8)>);

fn look(r: &Instance, shapes: &[ShapeDef]) -> Look {
    (r.anchor, r.bits & (BIT_QUARTER | 0xFF << SPECIES_SHIFT), r.look & 0xFF, r.site, r.wind.map(f32::to_bits), r.discs, cells(r, shapes))
}

/// What the sparse walk met over a run.
#[derive(Default, Debug)]
struct Met {
    sparse: usize,
    full: usize,
    dependants: usize,
    due: usize,
    vines: usize,
    colour_only: usize,
    removed: usize,
}

impl Met {
    fn take(&mut self, p: &Encoded) {
        if p.sparse {
            self.sparse += 1;
            self.dependants += p.visits.dependants;
            self.due += p.visits.due;
        } else {
            self.full += 1;
        }
        self.vines += usize::from(p.vine_voxels.is_some_and(|n| n > 0));
        self.colour_only += p.changes.iter().filter(|c| c.bits & change::APPEARANCE != 0 && c.bits & change::GEOMETRY == 0).count();
        self.removed += p.removes.len();
    }
}

/// **Through spread plant steps the sparse walk sends what the full walk sends**: births
/// (indices shifting under every kept stand), deaths (an identity disappearing, its slot
/// leaving then freed), a face's two plants and a fungus sharing a plant's face, glowcap
/// ground (a log laid under one), a dig beside a fungus and one under a vine face, vine faces
/// moving beside unmoved ones, a snapshot refilled twice before it is taken (A → B → C), a
/// snapshot whose base is a fill the encoders never read (a stale base: the full walk), a
/// command (a whole description), and quiet posts whose fades end by the clock alone. After
/// every post the tile layer is the cover's whole redraw, the fine list is a scan's, and at
/// the end both images are a fresh encoder's whole image.
#[test]
fn the_sparse_walk_sends_what_the_full_walk_sends_through_spread_steps() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut a, mut b) = pair(&world, true);
    let (mut feed, mut copier, mut snap, mut other) = (FieldFeed::new(pool()), SnapshotCopier::new(0), PackSnapshot::default(), PackSnapshot::default());
    let (mut ia, mut ib) = (FeedImage::default(), FeedImage::default());
    let mut met = Met::default();
    let mut now = 0.0;
    for k in 0..240u32 {
        let mut ticks = 1;
        match k {
            12 => assert!(flora.deposit(Site { x: 10, y: 2, z: 4 }, Deposit { kind: DepositKind::DeadWood, organic: 2.0, mineral: 0.0, energy: 0.0 })),
            // A dig beside a fungus (its neighbours' support) and one under a vine face.
            18 => {
                world.apply(WorldCommand::SetMaterial { x: 11, y: 2, z: 4, material: Material::Air });
            }
            24 => {
                world.apply(WorldCommand::SetMaterial { x: 17, y: 3, z: 6, material: Material::Air });
            }
            // A → B → C: filled, stepped and filled again before the encoders take it.
            30 => {
                tick(&mut flora, &mut world);
                copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
            }
            // A stale base: a fill into another buffer the encoders never take.
            40 => {
                copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut other);
                let _ = other.take_feed();
            }
            50 => assert!(flora.apply(&world, Command::Clear { x: 5, z: 1 })),
            // Quiet posts: the world stands, the clock runs past every fade.
            70..=74 => ticks = 0,
            _ => {}
        }
        for _ in 0..ticks {
            tick(&mut flora, &mut world);
        }
        now += if ticks == 0 { 1.5 } else { 0.05 };
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, &mut snap);
        let (material, fields) = snap.take_feed();
        let pa = a.encode_parts(&snap, material.clone(), fields.clone(), now);
        let pb = b.encode_parts(&snap, material, fields, now);
        let what = format!("post {k}");
        same(&pa, &pb, &what);
        assert!(!pb.sparse, "{what}: the full encoder walks whole");
        if k == 40 {
            assert!(!pa.sparse, "{what}: a description from a fill never read is walked whole");
        }
        if k == 50 {
            assert!(!pa.sparse, "{what}: a command's description is whole");
        }
        let (view, f, _) = snap.scene_views();
        assert_eq!(a.vine_mismatches(&view, f), 0, "{what}: the vine tiles are the cover's whole redraw");
        if k == 0 {
            assert!(a.vine_cells.len() >= 6, "fixture: the vines' faces draw tiles ({})", a.vine_cells.len());
        }
        assert!(a.vine_cells == b.vine_cells, "{what}: the vine tiles agree");
        for t in a.vine_cells.keys().chain(b.vine_cells.keys()) {
            assert_eq!((a.vine_fades.drawn(*t), a.vine_fades.old(*t, now)), (b.vine_fades.drawn(*t), b.vine_fades.old(*t, now)), "{what}: the vine swap at {t}");
        }
        let mut scan = Vec::new();
        super::super::fine_bloomcrowns(f, &mut scan);
        assert_eq!(a.fine_bloomcrowns(), &scan[..], "{what}: the fine list is a scan's");
        // A change without the geometry flag draws the cells it drew.
        for ch in &pa.changes {
            if ch.bits & (change::GEOMETRY | change::NEW | change::LEAVING) != 0 {
                continue;
            }
            let (Some(old), Some(new)) = (ia.instances.get(&ch.slot), pa.upserts.iter().find(|r| r.slot == ch.slot)) else { continue };
            let shapes: Vec<ShapeDef> = ia.shapes.iter().chain(&pa.shapes).cloned().collect();
            assert_eq!(cells(old, &shapes), cells(new, &shapes), "{what}: slot {} changed without the geometry flag ({:#x}) but its cells moved", ch.slot, ch.bits);
        }
        met.take(&pa);
        ia.apply(&pa);
        ib.apply(&pb);
    }
    assert!(ia == ib, "the two images agree");
    let (view, f, fa) = snap.scene_views();
    let mut fresh = Encoder::new(&encoder_config(&world), models(&world)).unwrap();
    fresh.set_vine_tiles(true);
    let mut want = FeedImage::default();
    want.apply(&fresh.whole(&view, f, fa, FieldDelta::default(), now));
    let live = |i: &FeedImage| {
        let mut v: Vec<(u64, Look)> = i.instances.values().filter(|r| !r.leaving()).map(|r| (r.stand_id(), look(r, &i.shapes))).collect();
        v.sort_unstable_by_key(|e| e.0);
        v
    };
    assert_eq!(live(&ia), live(&want), "the live stands are a fresh whole's");
    let marks = |i: &FeedImage| {
        let mut v: Vec<(u32, u32, Option<StyleKey>)> =
            i.marks.iter().map(|(&c, &w)| (c, w & !(0xFF << 16), if mark_part(w) != PART_NONE { i.styles.get(usize::from(mark_a(w))).copied().flatten() } else { None })).collect();
        v.sort_unstable_by_key(|e| e.0);
        v
    };
    assert!(marks(&ia) == marks(&want), "the marks are a fresh whole's");
    eprintln!("{met:?}");
    assert!(met.sparse >= 70, "fixture: most posts follow their description ({met:?})");
    assert!(met.full >= 3, "fixture: the first post, the stale base and the command walk whole ({met:?})");
    assert!(met.dependants > 0, "fixture: dependants were found ({met:?})");
    assert!(met.due > 0, "fixture: fades came due ({met:?})");
    assert!(met.vines > 0, "fixture: vine tiles moved locally ({met:?})");
    assert!(met.removed > 0, "fixture: a slot was freed ({met:?})");
}

/// A small level plot: soil to `y = 2` everywhere, `voxel_m` 0.25.
fn level(width: u32, depth: u32) -> World {
    plot(width, depth, 0.25, |_| 0.5)
}

/// The index and id of the plant on `site`.
fn plant_on(flora: &Flora, site: Site) -> (u32, u64) {
    let s = flora.view().stands;
    let i = s.iter().position(|s| s.site == site && s.place == FaceLayer::Plant).expect("a plant on the site");
    (i as u32, s[i].id)
}

/// The slot of the stand with `id`'s record in `p`, if `p` sends one.
fn sent(enc: &Encoder, p: &Encoded, id: u64) -> Option<Instance> {
    let slot = enc.slots().get(id)?;
    p.upserts.iter().find(|r| r.slot == slot).copied()
}

/// **A fungus follows the plants and the terrain round it without a write to its own stand**
/// (`stand::drawn_site`): the glowcap sharing a plant's face is drawn on a neighbouring face;
/// clearing the neighbours' plants one by one, digging a neighbour's support and laying a log
/// on the face it is drawn on each move it, and the hand-written descriptions name only the plant
/// removed, nothing, or the ground site. The sparse packet equals the full walk's every time,
/// and the fungus is sent at least once from each kind of change.
#[test]
fn a_fungus_moves_with_its_neighbours_plants_its_neighbours_support_and_its_log() {
    let mut world = level(24, 8);
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let q = Site { x: 10, y: 2, z: 4 };
    let wood = flora.config().species(Species::Umbrellafrond).wood_max * 0.8;
    for (x, z) in [(10i64, 4u32), (11, 4), (10, 5), (9, 4), (10, 3)] {
        assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood }));
    }
    let cap = flora.config().species(Species::Glowcap).wood_max * 0.6;
    assert!(flora.apply(&world, Command::Seed { x: 10, z: 4, species: Species::Glowcap, wood: cap }), "fixture: the glowcap shares the plant's face");
    let g = flora.view().stands.iter().find(|s| s.species == Species::Glowcap).map(|s| s.id).unwrap();
    let (mut a, mut b) = pair(&world, false);
    let mut now = 0.0;
    let (pa, pb) = (a.encode_since(&world.view(), flora.view(), fauna.view(), now, None), b.encode_since(&world.view(), flora.view(), fauna.view(), now, None));
    same(&pa, &pb, "first");
    let anchor = |e: &Encoder, img: &FeedImage| img.instances[&e.slots().get(g).unwrap()].anchor;
    let mut img = FeedImage::default();
    img.apply(&pa);
    let mut moved = [0usize; 3];
    // The neighbours' plants cleared one by one: the description names the removal only.
    for (x, z) in [(11i64, 4u32), (10, 5), (9, 4), (10, 3)] {
        let site = Site { x: x as u32, y: 2, z };
        let n = flora.view().stands.len();
        let (i, id) = plant_on(&flora, site);
        let was = anchor(&a, &img);
        assert!(flora.apply(&world, Command::Clear { x, z }));
        let c = StandChanges { splices: Some(Splices::removing(n, &[i as usize])), old_len: n as u32, new_len: n as u32 - 1, removed: vec![id], ground: vec![site], ..StandChanges::default() };
        now += 0.1;
        let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&c));
        let pb = b.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
        same(&pa, &pb, &format!("cleared ({x}, {z})"));
        assert!(pa.sparse, "the removal is followed");
        img.apply(&pa);
        if sent(&a, &pa, g).is_some_and(|r| r.anchor != was) {
            moved[0] += 1;
        }
    }
    // Plants back on three neighbours (a command: walked whole), then the free one dug.
    for (x, z) in [(11i64, 4u32), (10, 5), (9, 4)] {
        assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Umbrellafrond, wood }));
    }
    now += 0.1;
    let (pa, pb) = (a.encode_since(&world.view(), flora.view(), fauna.view(), now, None), b.encode_since(&world.view(), flora.view(), fauna.view(), now, None));
    same(&pa, &pb, "reseeded");
    img.apply(&pa);
    let was = anchor(&a, &img);
    world.apply(WorldCommand::SetMaterial { x: 10, y: 2, z: 3, material: Material::Air });
    let n = flora.view().stands.len() as u32;
    let quiet = StandChanges { old_len: n, new_len: n, ..StandChanges::default() };
    now += 0.1;
    let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&quiet));
    let pb = b.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
    same(&pa, &pb, "the free neighbour dug");
    assert!(pa.sparse && pa.visits.dependants > 0, "the dig is followed and finds the fungus: {:?}", pa.visits);
    img.apply(&pa);
    if sent(&a, &pa, g).is_some_and(|r| r.anchor != was) {
        moved[1] += 1;
    }
    // A log on the face the fungus is drawn on (a neighbour's: it reads that face's dead
    // wood): the ground site alone.
    let was = anchor(&a, &img);
    let drawn = Site { x: was & 4095, y: 2, z: (was >> 22) & 1023 };
    assert_ne!(drawn, q, "fixture: the fungus is drawn beside its plant");
    assert!(flora.deposit(drawn, Deposit { kind: DepositKind::DeadWood, organic: 5.0, mineral: 0.0, energy: 0.0 }));
    let log = StandChanges { ground: vec![drawn], ..quiet.clone() };
    now += 0.1;
    let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&log));
    let pb = b.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
    same(&pa, &pb, "a log under the fungus");
    img.apply(&pa);
    if sent(&a, &pa, g).is_some_and(|r| r.anchor != was) {
        moved[2] += 1;
    }
    assert!(moved.iter().all(|&m| m > 0), "the fungus moved from a neighbour's clearing, a dig and a log: {moved:?}");
}

/// A new top plant displaces a fungus. Later growth only affects the plant
/// beneath, even with the fungus between them in stand order.
#[test]
fn growth_in_place_revisits_the_understorey_without_displacing_the_fungus() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..Default::default() });
    let site = Site { x: 8, y: 2, z: 3 };
    for species in [Species::Glowcap, Species::Umbrellafrond] {
        let wood = flora.config().species(species).wood_max * 0.8;
        assert!(flora.apply(&world, Command::Seed { x: 8, z: 3, species, wood }));
    }
    let species = Species::Bloomcrown;
    let wood = flora.config().species(species).alive_min * 2.;
    assert!(flora.apply(&world, Command::SeedBeneath { site, species, wood }));
    let all = flora.view();
    let s = all.stands;
    assert_eq!((s[0].place, s[1].place, s[2].place), (FaceLayer::Plant, FaceLayer::Fungus, FaceLayer::Under));
    let first = FloraView { stands: std::slice::from_ref(&s[1]).into(), ..all };
    let (mut sparse, mut full) = pair(&world, false);
    for enc in [&mut sparse, &mut full] {
        enc.encode_since(&world.view(), first, fauna.view(), 0., None);
    }
    let birth = StandChanges {
        old_len: 1, new_len: 3, stands: vec![0, 2], inserted: vec![s[0].id, s[2].id],
        splices: Some(Splices::inserting(3, &[0, 2])), ..Default::default()
    };
    let packet = sparse.encode_since(&world.view(), all, fauna.view(), 0.01, Some(&birth));
    assert!(packet.sparse && sent(&sparse, &packet, s[1].id).is_some());
    same(&packet, &full.encode_since(&world.view(), all, fauna.view(), 0.01, None), "plant arrived");

    let mut changed = s.to_vec();
    changed[0].wood = flora.config().species(changed[0].species).alive_min * 2.;
    let next = FloraView { stands: (&changed).into(), ..all };
    let growth = StandChanges {
        old_len: 3, new_len: 3, stands: vec![0], splices: Some(Splices::rereading(3, [0..1])), ..Default::default()
    };
    let packet = sparse.encode_since(&world.view(), next, fauna.view(), 0.02, Some(&growth));
    assert!(packet.sparse);
    assert_eq!(packet.visits.dependants, 1);
    same(&packet, &full.encode_since(&world.view(), next, fauna.view(), 0.02, None), "only the top changed");
}

/// A buried log cannot change the winning mark, but still changes the perch.
/// Litter and changes in wood amount on the same side of the threshold do neither.
#[test]
fn only_log_transitions_revisit_glowcaps_even_when_the_log_is_hidden() {
    use cubarium_voxel_flora::Ground;
    let mut world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..Default::default() });
    let site = Site { x: 7, y: 2, z: 3 };
    let species = Species::Glowcap;
    let wood = flora.config().species(species).wood_max * 0.6;
    assert!(flora.apply(&world, Command::Seed { x: 7, z: 3, species, wood }));
    let id = flora.view().stands[0].id;
    world.apply(WorldCommand::SetMaterial { x: 7, y: 3, z: 3, material: Material::Rock });
    let (mut sparse, mut full) = pair(&world, false);
    for enc in [&mut sparse, &mut full] {
        enc.encode_since(&world.view(), flora.view(), fauna.view(), 0., None);
    }
    let c = StandChanges { old_len: 1, new_len: 1, ground: vec![site], ..Default::default() };
    let mut ground = [Ground::new(site, 0.)];
    ground[0].litter = 1.;
    for (k, (wood, moved)) in [(0., false), (2., true), (3., false), (0., true), (1., true), (0., true)].into_iter().enumerate() {
        if k == 3 {
            sparse.stands.reset_incremental();
        }
        ground[0].dead_wood = wood;
        let rows = if k == 5 { &ground[..0] } else { &ground[..] };
        let f = FloraView { ground: rows, ..flora.view() };
        let now = (k + 1) as f64 * 0.01;
        let packet = sparse.encode_since(&world.view(), f, fauna.view(), now, Some(&c));
        assert!(packet.sparse && packet.marks.cells.is_empty());
        assert_eq!(packet.visits.dependants, usize::from(moved), "step {k}");
        if moved {
            let cap = sent(&sparse, &packet, id).expect("the perch moved");
            assert_eq!((cap.anchor >> 12) & 1023, site.y + 1 + u32::from(wood > 0.));
        }
        same(&packet, &full.encode_since(&world.view(), f, fauna.view(), now, None), "hidden log");
    }
}

/// Mixed deletions, arrivals and rereads shift retained fine plants in both
/// directions. The new list follows stand order, including births on
/// each side of a non-fine plant.
#[test]
fn fine_list_follows_replaced_runs_and_keeps_the_rest_in_stand_order() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let fine = Species::Umbrellafrond;
    let plain = Species::Bloomcrown;
    let mut cfg = encoder_config(&world);
    cfg.render.fine.plants = vec![fine.name().into()];
    let lib = models(&world);
    let mut sparse = Encoder::new(&cfg, lib.clone()).unwrap();
    let mut full = Encoder::new(&cfg, lib).unwrap();
    for (x, species) in [(1, fine), (2, fine), (3, plain), (4, fine), (5, fine), (6, plain), (7, fine), (8, fine), (9, fine)] {
        let wood = flora.config().species(species).wood_max * 0.8;
        assert!(flora.apply(&world, Command::Seed { x, z: 3, species, wood }));
    }
    let all = flora.view();
    let s = all.stands;
    let old = [s[0], s[1], s[2], s[3], s[5], s[7], s[8]];
    let new = [s[1], s[2], s[3], s[4], s[5], s[6], s[7], s[8]];
    let first = FloraView { stands: (&old).into(), ..all };
    sparse.encode_since(&world.view(), first, fauna.view(), 0., None);
    full.encode_since(&world.view(), first, fauna.view(), 0., None);
    assert_eq!(sparse.fine_bloomcrowns(), [s[0].id, s[1].id, s[3].id, s[7].id, s[8].id]);
    assert_eq!(sparse.published_plants(), full.published_plants());
    let edit = Splices::removing(7, &[0])
        .then(&Splices::inserting(8, &[3, 5]))
        .then(&Splices::rereading(8, [1..3, 7..8]));
    let c = StandChanges {
        splices: Some(edit), old_len: 7, new_len: 8, stands: vec![1, 2, 3, 5, 7],
        removed: vec![s[0].id], inserted: vec![s[4].id, s[6].id], ..Default::default()
    };
    let next = FloraView { stands: (&new).into(), ..all };
    let packet = sparse.encode_since(&world.view(), next, fauna.view(), 0.05, Some(&c));
    assert!(packet.sparse);
    same(&packet, &full.encode_since(&world.view(), next, fauna.view(), 0.05, None), "mixed runs");
    assert_eq!(sparse.fine_bloomcrowns(), [s[1].id, s[3].id, s[4].id, s[6].id, s[7].id, s[8].id]);
    assert_eq!(sparse.published_plants(), full.published_plants());
}

/// On a spread step every patch of dead wood may change. Only glowcaps
/// read those patches, including ones that shifted index in this same step.
#[test]
fn a_whole_ground_change_finds_each_glowcap_once_after_a_shift() {
    let world = level(24, 8);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    for (x, species) in [(1, Species::Umbrellafrond), (7, Species::Glowcap), (8, Species::Glowcap), (16, Species::Bloomcrown)] {
        let wood = flora.config().species(species).wood_max * 0.6;
        assert!(flora.apply(&world, Command::Seed { x, z: 3, species, wood }));
    }
    let (mut sparse, mut full) = pair(&world, false);
    for encoder in [&mut sparse, &mut full] {
        encoder.encode_since(&world.view(), flora.view(), fauna.view(), 0., None);
    }
    let removed = flora.view().stands[0].id;
    assert!(flora.apply(&world, Command::Clear { x: 1, z: 3 }));
    let site = Site { x: 8, y: 2, z: 3 };
    assert!(flora.deposit(site, Deposit { kind: DepositKind::DeadWood, organic: 5., mineral: 0., energy: 0. }));
    let c = StandChanges {
        old_len: 4, new_len: 3, splices: Some(Splices::removing(4, &[0])),
        removed: vec![removed], ground_all: true, ..Default::default()
    };
    let packet = sparse.encode_since(&world.view(), flora.view(), fauna.view(), 0.05, Some(&c));
    assert!(packet.sparse);
    assert_eq!(packet.visits.dependants, 2);
    let cap = flora.view().stand_in(site, FaceLayer::Fungus).unwrap().id;
    let r = sent(&sparse, &packet, cap).expect("the fungus perches on the new log");
    assert_eq!((r.anchor >> 12) & 1023, site.y + 2);
    same(&packet, &full.encode_since(&world.view(), flora.view(), fauna.view(), 0.05, None), "shift and log");
}

/// **Fades end by the queue**: a stand's change settles once its window has passed, and a gone
/// stand's slot is removed after its fade, on versions whose descriptions name nothing (the
/// world standing still). Each post equals the full walk's; the settled record and the removal
/// arrive on the same post as the full walk's, and the sparse walk visits only what is due.
#[test]
fn fades_settle_and_slots_free_by_the_queue_alone() {
    let world = level(24, 8);
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let wood = flora.config().species(Species::Umbrellafrond).wood_max * 0.8;
    for x in [3i64, 8, 13, 18] {
        assert!(flora.apply(&world, Command::Seed { x, z: 3, species: Species::Umbrellafrond, wood }));
    }
    let (mut a, mut b) = pair(&world, false);
    let cfg = encoder_config(&world);
    let fade = f64::from(life_timing(&cfg).window());
    assert!(fade > 0.2, "fixture: a fade window");
    let mut now = 0.0;
    same(&a.encode_since(&world.view(), flora.view(), fauna.view(), now, None), &b.encode_since(&world.view(), flora.view(), fauna.view(), now, None), "first");
    // One stand gone (its slot leaves), one born (its fade runs): described exactly.
    let n = flora.view().stands.len();
    let (i, id) = plant_on(&flora, Site { x: 8, y: 2, z: 3 });
    assert!(flora.apply(&world, Command::Clear { x: 8, z: 3 }));
    let c = StandChanges { splices: Some(Splices::removing(n, &[i as usize])), old_len: n as u32, new_len: n as u32 - 1, removed: vec![id], ..StandChanges::default() };
    now += 0.05;
    let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&c));
    same(&pa, &b.encode_since(&world.view(), flora.view(), fauna.view(), now, None), "cleared");
    assert!(pa.changes.iter().any(|c| c.bits & change::LEAVING != 0), "the cleared stand's slot leaves");
    // One born: its fade runs from here.
    let n = flora.view().stands.len();
    assert!(flora.apply(&world, Command::Seed { x: 21, z: 5, species: Species::Umbrellafrond, wood }));
    let (k, id) = plant_on(&flora, Site { x: 21, y: 2, z: 5 });
    let c = StandChanges { splices: Some(Splices::inserting(n + 1, &[k as usize])), old_len: n as u32, new_len: n as u32 + 1, stands: vec![k], inserted: vec![id], ..StandChanges::default() };
    now += 0.05;
    let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&c));
    same(&pa, &b.encode_since(&world.view(), flora.view(), fauna.view(), now, None), "born");
    assert!(pa.sparse && pa.slots.len() == 1, "the birth is followed and takes a slot");
    let n = flora.view().stands.len() as u32;
    let quiet = StandChanges { old_len: n, new_len: n, ..StandChanges::default() };
    let (mut settled, mut removed) = (false, false);
    for k in 0..12 {
        now += fade / 4.0;
        let pa = a.encode_since(&world.view(), flora.view(), fauna.view(), now, Some(&quiet));
        let pb = b.encode_since(&world.view(), flora.view(), fauna.view(), now, None);
        same(&pa, &pb, &format!("quiet {k}"));
        assert!(pa.sparse, "quiet {k}: followed");
        assert!(pa.visits.listed == 0 && pa.visits.dependants == 0, "quiet {k}: nothing listed: {:?}", pa.visits);
        settled |= pa.changes.iter().any(|c| c.bits & change::SETTLED != 0);
        removed |= !pa.removes.is_empty();
    }
    assert!(settled && removed, "a settle and a removal came by the clock alone ({settled}, {removed})");
}

/// **A new slot is new geometry, with a box round its cells**: the first record of a stand
/// carries [`change::NEW`] and [`change::GEOMETRY`], no box before, and a box after that holds
/// every cell its shape draws, turned, from its anchor.
#[test]
fn a_new_slot_is_new_geometry_boxed_round_its_cells() {
    let world = level(24, 8);
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.25, ..FloraConfig::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let wood = flora.config().species(Species::Vaulttree).wood_max * 0.8;
    assert!(flora.apply(&world, Command::Seed { x: 6, z: 3, species: Species::Vaulttree, wood }));
    let (mut a, _) = pair(&world, false);
    let p = a.encode_since(&world.view(), flora.view(), fauna.view(), 0.0, None);
    assert_eq!(p.changes.len(), p.upserts.len(), "one change a slot sent");
    let c = p.changes[0];
    assert!(c.bits & change::NEW != 0 && c.bits & change::GEOMETRY != 0, "a new slot is new geometry: {c:?}");
    assert!(c.was.is_none(), "nothing before a new slot");
    let r = p.upserts[0];
    let bx = c.now.expect("a box");
    let (ax, ay, az) = ((r.anchor & 4095) as i32, ((r.anchor >> 12) & 1023) as i32, ((r.anchor >> 22) & 1023) as i32);
    let q = (r.bits & BIT_QUARTER) as u8;
    let cells = &p.shapes[r.shape as usize - p.shapes_from as usize].cells;
    assert!(cells.len() > 1, "fixture: a tree of many cells");
    for cell in cells {
        let (dx, dz) = model::turn(q, cell.offset[0], cell.offset[2]);
        let at = [ax + dx, ay + cell.offset[1], az + dz];
        assert!((0..3).all(|k| bx.lo[k] <= at[k] && at[k] <= bx.hi[k]), "cell {at:?} inside the box {bx:?}");
    }
}

/// STEP3-ENCODE-TESTS: the independent checks.
#[path = "encode_changes_independent.rs"]
mod independent;

/// APP-SHARES-TESTS: the published cover's packets against the whole cover's.
#[path = "encode_app_shares_indep.rs"]
mod app_shares_indep;

/// MARKS-INDEP: the film schedule's packets against main's walk on a live pond.
#[path = "marks_walk_indep.rs"]
mod marks_walk_indep;
