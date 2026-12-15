//! RF-ENCODE checkpoint 2: the encoder's packets applied by [`FeedImage`] against the live
//! world, on small hand-built worlds with the repository's baked models. No device is opened.
//!
//! Expectations come from the world itself: the lanes from a fresh quantisation, the marks
//! and the instance set from a **fresh encoder's** whole packet of the same state (it shares
//! no shadow, slot or palette with the encoder under test).
#![forbid(unsafe_code)]

use super::super::feed::FieldFeed;
use super::super::super::palette::KeyBits;
use super::*;
use cubarium_voxel::config::Topology;
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site};

pub(crate) fn config(topology: Topology) -> Config {
    Config { width: 32, height: 14, depth: 6, topology, soil_hold_deg: 0.0, ..Config::default() }
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

/// Bedrock, rock, a soil floor and a raised soil bank, and a pool.
fn world(c: &Config) -> World {
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            set(&mut w, x, 0, z, Material::Bedrock);
            set(&mut w, x, 1, z, Material::Rock);
            set(&mut w, x, 2, z, Material::Soil);
            if (10..20).contains(&x) {
                set(&mut w, x, 3, z, Material::Soil);
            }
        }
    }
    let v = c.voxel_volume();
    for z in 0..c.depth {
        for x in -2..4i64 {
            w.apply(Command::AddWater { x, y: 3, z, volume_m3: v });
        }
    }
    w
}

fn site(w: &World, x: i64, z: u32) -> Site {
    let v = w.view();
    let y = (0..v.config.height).rev().find(|&y| v.material_at(x, y, z).is_solid()).expect("ground");
    Site { x: x.rem_euclid(i64::from(v.config.width)) as u32, y, z }
}

fn seed(f: &mut Flora, w: &World, x: i64, z: u32, species: Species, of_max: f64) {
    let wood = f.config().species(species).wood_max * of_max;
    assert!(f.apply(w, FloraCommand::Seed { x, z, species, wood }), "a support face at ({x}, {z})");
}

fn grazer(w: &World, x: i64, z: u32) -> Fauna {
    let mut f = Fauna::new(FaunaConfig::default());
    assert!(f.apply(w, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    f
}

/// Animals stamped (REMAINS-MODEL): only then are dead bodies marks, which the scripts' carcass
/// steps exercise (drawn as figures they are no mark at all).
fn voxel_cfg(c: &Config) -> VoxelConfig {
    let mut cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        lighting: Lighting::Lit,
        ..VoxelConfig::default()
    };
    cfg.figures.animals = crate::voxel::figure::AnimalDraw::Stamped;
    cfg
}

fn models(c: &Config) -> Arc<ModelLibrary> {
    let root = crate::manifest_dir().join("../../assets/voxel-models");
    Arc::new(ModelLibrary::load(&root, c.voxel_m).expect("the baked models"))
}

/// A mark word with its `a` resolved: the style key's bits for a keyed part, else the byte.
fn resolved(word: u32, styles: &[Option<StyleKey>]) -> (u32, Option<KeyBits>, u8) {
    let a = mark_a(word);
    if mark_part(word) != PART_NONE {
        let key = styles.get(usize::from(a)).copied().flatten().map(|k| key_bits(&k));
        (word & !(0xFF << 16), key, 0)
    } else {
        (word & !(0xFF << 16), None, a)
    }
}

type Drawn = (u32, u32, u32, u32, [u32; 3], [[u32; 2]; LAYERS], ShapeDef);

/// Whether a threshold (`model::keep_threshold`) is below a 24-bit fill: `model::keeps`.
fn below(threshold: f64, fill: u32) -> bool {
    fill >= FULL || ((threshold * f64::from(FULL)) as u32) < fill
}

/// What an instance draws now: its placement, colour state, canopy and wind, and its shape
/// by content, thinned by its fills and accent as `model::keeps` thins it (a fill held
/// within its band draws the same cells, so the cells are compared, not the fill).
fn drawn(r: &Instance, shapes: &[ShapeDef]) -> Drawn {
    let mut shape = shapes.get(r.shape as usize).cloned().expect("an instance's shape was sent");
    let id = r.stand_id();
    let species = (r.bits >> SPECIES_SHIFT) & 0xFF;
    let fruit = Species::ALL.iter().find(|s| s.index() as u32 == species) == Some(&Species::Lanternberry);
    shape.cells.retain(|c| match Tag::from_byte(c.tag) {
        Some(Tag::Foliage(l) | Tag::Drape(l)) => below(model::keep_threshold(id, c.offset, l), r.fill.get(usize::from(l)).copied().unwrap_or(FULL)),
        Some(Tag::Accent) if c.material == model::WARM => {
            if fruit { below(model::keep_threshold(id, c.offset, model::FRUIT_LAYER), r.accent) } else { r.accent == FULL }
        }
        _ => true,
    });
    (r.anchor, r.bits & (BIT_QUARTER | 0xFF << SPECIES_SHIFT), r.look & 0xFF, r.site, r.wind.map(f32::to_bits), r.discs, shape)
}

pub(crate) struct Rig {
    cfg: VoxelConfig,
    lib: Arc<ModelLibrary>,
    pub(crate) world: World,
    pub(crate) flora: Flora,
    pub(crate) fauna: Fauna,
    feed: FieldFeed,
    enc: Encoder,
    image: FeedImage,
    now: f64,
    last: Encoded,
}

impl Rig {
    pub(crate) fn new(c: &Config) -> Rig {
        let cfg = voxel_cfg(c);
        let lib = models(c);
        let world = world(c);
        let flora = Flora::new(FloraConfig::default());
        let fauna = grazer(&world, 6, 1);
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
        // RF-SWITCH: the compare runs in parallel chunks, as the hosted pack runs it.
        let mut enc = Encoder::new(&cfg, lib.clone()).expect("the shape library");
        enc.set_pool(Some(pool.clone()));
        Rig { cfg, lib, world, flora, fauna, feed: FieldFeed::new(pool), enc, image: FeedImage::default(), now: 0.0, last: Encoded::default() }
    }

    /// One version: encode, check the packet's form, apply it, and hold the image to the
    /// live world.
    fn post(&mut self, what: &str) {
        let view = self.world.view();
        let mut fields = FieldDelta::default();
        self.feed.fill(&view, &mut fields);
        let p = self.enc.encode(&view, self.flora.view(), self.fauna.view(), fields, self.now);
        let n = self.world.config().cells();
        for lane in [&p.material, &p.fields.water, &p.fields.pore] {
            assert!(lane.whole || lane.cells.windows(2).all(|q| q[0] < q[1]), "{what}: lane cells ascending and unique");
        }
        assert!(p.marks.cells.windows(2).all(|q| q[0] < q[1]), "{what}: mark cells ascending and unique");
        assert!(p.marks.cells.iter().all(|&c| (c as usize) < n), "{what}: marks in the world");
        assert!(p.upserts.windows(2).all(|q| q[0].slot < q[1].slot), "{what}: one upsert a slot");
        assert!(p.upserts.iter().all(|u| !p.removes.contains(&u.slot)), "{what}: no slot both upserted and removed");
        self.image.apply(&p);
        self.check(what);
        self.last = p;
    }

    /// RF-SWITCH: the next version's packet (encoded, checked and applied to the image).
    pub(crate) fn next_checked(&mut self, what: &str) -> Encoded {
        self.post(what);
        self.last.clone()
    }

    /// RF-SWITCH: the world's whole packet at the rig's clock, as an install makes it (the
    /// producer started again from the world's lanes); the image starts again from it.
    pub(crate) fn whole(&mut self) -> Encoded {
        let view = self.world.view();
        let mut fields = FieldDelta::default();
        self.feed.reset_from(&view, &mut fields);
        let p = self.enc.whole(&view, self.flora.view(), self.fauna.view(), fields, self.now);
        self.image.apply(&p);
        p
    }

    /// RF-SWITCH: the image of every packet taken, and the config the rig encodes with.
    pub(crate) fn image(&self) -> &FeedImage {
        &self.image
    }

    pub(crate) fn cfg(&self) -> &VoxelConfig {
        &self.cfg
    }

    /// FEED-STEP: the rig's frame clock (its encoder's), seconds.
    pub(crate) fn now(&self) -> f64 {
        self.now
    }

    fn check(&self, what: &str) {
        assert_live(&self.image, &self.cfg, &self.lib, &self.world, &self.flora, &self.fauna, self.now, what);
    }

    /// The world and plants move `ticks` ticks; the clock `dt` seconds.
    fn step(&mut self, ticks: u32, dt: f64) {
        for _ in 0..ticks {
            self.world.step_with(1);
            self.flora.step(&mut self.world);
        }
        self.now += dt;
    }
}

/// **`image` is the live world** (`world`, `flora`, `fauna`): its lanes a fresh
/// quantisation; its marks and live instance set what a fresh encoder of `cfg` drawing `lib`
/// sends whole at frame-clock `now`; every slot names its stand; every row a fresh whole
/// needs is held.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assert_live(image: &FeedImage, cfg: &VoxelConfig, lib: &Arc<ModelLibrary>, world: &World, flora: &Flora, fauna: &Fauna, now: f64, what: &str) {
    {
        let view = world.view();
        let c = view.config;
        // Lanes: a fresh quantisation.
        let (mut water, mut pore, mut mat) = (Vec::new(), Vec::new(), Vec::new());
        for z in 0..c.depth {
            for y in 0..c.height {
                for x in 0..c.width {
                    let src = c.index(i64::from(x), y, z);
                    water.push(super::super::water_byte(view.free[src]));
                    pore.push(super::super::pore_byte(view.pore(src)));
                    mat.push(view.material[src] as u8);
                }
            }
        }
        assert!(image.water == water, "{what}: the water lane is the world's");
        assert!(image.pore == pore, "{what}: the pore lane is the world's");
        assert!(image.material == mat, "{what}: the material lane is the world's");
        // Marks and instances: a fresh encoder's whole packet of the same state.
        let mut fresh = Encoder::new(cfg, lib.clone()).unwrap();
        let w = fresh.whole(&view, flora.view(), fauna.view(), FieldDelta::default(), now);
        let mut want = FeedImage::default();
        want.apply(&w);
        let marks = |img: &FeedImage| {
            let mut v: Vec<(u32, (u32, Option<KeyBits>, u8))> = img.marks.iter().map(|(&c, &w)| (c, resolved(w, &img.styles))).collect();
            v.sort_unstable_by_key(|e| e.0);
            v
        };
        let (got, exp) = (marks(image), marks(&want));
        assert_eq!(got.len(), exp.len(), "{what}: mark count");
        for (g, e) in got.iter().zip(&exp) {
            assert_eq!(g, e, "{what}: the mark at cell {}", e.0);
        }
        for (&cell, &word) in &image.marks {
            if mark_part(word) != PART_NONE {
                assert!(image.styles.get(usize::from(mark_a(word))).is_some_and(|s| s.is_some()), "{what}: mark {cell}'s style slot is filled");
            }
        }
        // Instances: the live (not leaving) set by stand, each drawing what a fresh whole
        // draws.
        let set = |img: &FeedImage| {
            let mut v: Vec<(u64, Drawn)> =
                img.instances.values().filter(|r| r.alive() && !r.leaving()).map(|r| (r.stand_id(), drawn(r, &img.shapes))).collect();
            v.sort_by_key(|e| e.0);
            v
        };
        let (got, exp) = (set(image), set(&want));
        assert_eq!(got.iter().map(|e| e.0).collect::<Vec<_>>(), exp.iter().map(|e| e.0).collect::<Vec<_>>(), "{what}: the instance set");
        for (g, e) in got.iter().zip(&exp) {
            let brief = |d: &Drawn| (d.0, d.1, d.2, d.3, d.4, d.5, d.6.cells.len(), d.6.top, d.6.fruit);
            assert!(g.1 == e.1, "{what}: stand {} draws as a fresh whole draws it:\n got {:?}\nwant {:?}", e.0, brief(&g.1), brief(&e.1));
        }
        for (slot, r) in &image.instances {
            assert_eq!(image.slots.get(slot), Some(&r.stand_id()), "{what}: slot {slot} names its stand");
            assert_eq!(r.slot, *slot);
            if r.prev_shape != NO_SHAPE {
                assert!((r.prev_shape as usize) < image.shapes.len(), "{what}: a previous shape was sent");
            }
        }
        // Every colour row a fresh whole needs is held.
        for k in want.rows.keys() {
            assert!(image.rows.contains_key(k), "{what}: colour row {k}");
        }
    }
}

/// **The applier equals the live world after every packet**: lanes, marks (ground marks,
/// carcasses), and the instance set, through showers, digs, builds, plant steps, births and
/// deaths, on a ring and a torus with stands and digs on the seams, one tick a version and
/// ten (a 10× period).
#[test]
fn the_image_fed_every_packet_is_the_live_world() {
    for topology in [Topology::Ring, Topology::Torus] {
        let c = config(topology);
        let mut r = Rig::new(&c);
        let w = i64::from(c.width);
        for &(x, z, sp, of) in &[
            (5i64, 1u32, Species::Umbrellafrond, 1.0),
            (6, 1, Species::Springturf, 1.0),
            (14, 2, Species::Bloomcrown, 0.6),
            (w - 1, 0, Species::Umbrellafrond, 0.5),
            (24, c.depth - 1, Species::Lanternberry, 0.8),
            (20, 4, Species::Glowcap, 0.6),
        ] {
            seed(&mut r.flora, &r.world, x, z, sp, of);
        }

        r.post("first");
        assert!(r.last.material.whole && r.last.marks.whole, "the first version sends whole lanes and marks");
        assert!(!r.last.upserts.is_empty() && r.last.upserts.iter().all(|u| u.bits & BIT_SETTLED != 0), "the first version draws every stand as it stands");
        let v = c.voxel_volume();
        let (mut seen_marks, mut seen_over) = (0, false);
        let mut dead: Option<(Site, f64, f64)> = None;
        for t in 0..48u32 {
            let ticks = if t % 6 == 5 { 10 } else { 1 };
            match t {
                3 => seed(&mut r.flora, &r.world, 28, 3, Species::Stonecushion, 0.7),
                // REMAINS: the body is laid on the animal layer, laid again on each new one.
                6 => dead = Some((site(&r.world, 17, 4), 1.0, 0.8)),
                9 => {
                    // Digs on the seams and next to a tree; a build.
                    set(&mut r.world, 0, 2, 0, Material::Air);
                    set(&mut r.world, w - 1, 2, c.depth - 1, Material::Air);
                    set(&mut r.world, 15, 3, 2, Material::Air);
                    for x in 0..4 {
                        set(&mut r.world, x, 9, 2, Material::Rock);
                    }
                }
                14 => assert!(r.flora.apply(&r.world, FloraCommand::Clear { x: 14, z: 2 })),
                18 => dead = Some((site(&r.world, 17, 4), 40.0, 0.8)),
                22 => seed(&mut r.flora, &r.world, 14, 2, Species::Bloomcrown, 1.0),
                30 => assert!(r.flora.apply(&r.world, FloraCommand::Clear { x: 5, z: 1 })),
                _ => {}
            }
            if (4..30).contains(&t) {
                for x in [2i64, 11, w - 1] {
                    r.world.apply(Command::AddWater { x, y: 10, z: t % c.depth, volume_m3: v * 0.3 });
                }
            }
            r.fauna = grazer(&r.world, 6 + i64::from(t / 4), 1);
            if let Some((at, organic, left)) = dead {
                lay_dead(&mut r.fauna, &r.world, at, organic, left);
            }
            r.step(ticks, 0.25 * f64::from(ticks));
            r.post(&format!("{topology:?} version {t} ({ticks} ticks)"));
            seen_marks = seen_marks.max(r.image.marks.len());
            seen_over = seen_over || r.image.marks.values().any(|&m| m & MARK_OVER_PLANTS != 0);
        }
        assert!(seen_marks > 0 && seen_over, "fixture: ground marks and a carcass were compared");
    }
}

/// **Slots are stable while a stand lives and freed only after its fade**: a cleared stand
/// is sent leaving in its own slot, which no new stand takes until its fade has passed; then
/// it is removed and the next new stand takes it.
#[test]
fn a_slot_lives_with_its_stand_and_frees_after_the_fade() {
    let c = config(Topology::Ring);
    let mut r = Rig::new(&c);
    let fade = r.cfg.foliage_fade_s.max(f64::from(r.cfg.light.colour_fade_s));
    assert!(fade > 0.0, "fixture: a fade window");
    // Stand species drawn as instances (not the ground covers the cover looks draw).
    seed(&mut r.flora, &r.world, 5, 1, Species::Umbrellafrond, 1.0);
    seed(&mut r.flora, &r.world, 20, 3, Species::Glowcap, 1.0);
    r.post("first");
    let id = |r: &Rig, x: u32| r.flora.view().stands.iter().find(|s| s.site.x == x).map(|s| s.id).unwrap();
    let (a, b) = (id(&r, 5), id(&r, 20));
    let (sa, sb) = (r.enc.slots().get(a).unwrap(), r.enc.slots().get(b).unwrap());
    for i in 0..6 {
        r.step(1, 0.5);
        r.post(&format!("living {i}"));
        assert_eq!((r.enc.slots().get(a), r.enc.slots().get(b)), (Some(sa), Some(sb)), "a living stand keeps its slot");
    }
    assert!(r.flora.apply(&r.world, FloraCommand::Clear { x: 5, z: 1 }));
    r.step(1, 0.1);
    r.post("cleared");
    let up = r.last.upserts.iter().find(|u| u.slot == sa).expect("the cleared stand is sent");
    assert!(up.leaving() && up.stand_id() == a, "sent leaving, in its own slot");
    assert!(r.last.removes.is_empty(), "not removed before its fade");
    seed(&mut r.flora, &r.world, 26, 2, Species::Umbrellafrond, 1.0);
    r.step(1, 0.1);
    r.post("born while the other fades");
    let s1 = r.enc.slots().get(id(&r, 26)).unwrap();
    assert!(s1 != sa && s1 != sb, "a fading stand's slot is not given away");
    assert_eq!(r.enc.slots().get(a), Some(sa), "the fading stand still holds its slot");
    r.step(1, fade + 0.1);
    r.post("faded");
    assert_eq!(r.last.removes, vec![sa], "removed once its fade has passed");
    assert_eq!(r.enc.slots().get(a), None);
    seed(&mut r.flora, &r.world, 10, 4, Species::Glowcap, 1.0);
    r.step(1, 0.1);
    r.post("born after");
    assert_eq!(r.enc.slots().get(id(&r, 10)), Some(sa), "the freed slot is taken next");
}

/// **An unchanged world sends empty lists** once every fade has settled.
#[test]
fn an_unchanged_world_sends_nothing() {
    let c = config(Topology::Torus);
    let mut r = Rig::new(&c);
    seed(&mut r.flora, &r.world, 5, 1, Species::Umbrellafrond, 1.0);
    seed(&mut r.flora, &r.world, 24, 3, Species::Lanternberry, 0.8);
    let at = site(&r.world, 17, 4);
    lay_dead(&mut r.fauna, &r.world, at, 1.0, 0.8);
    for i in 0..4 {
        r.step(1, 0.2);
        r.post(&format!("moving {i}"));
    }
    // Every fade ends, the world unstepped.
    for _ in 0..2 {
        r.now += 10.0;
        r.post("settling");
    }
    r.now += 0.5;
    r.post("still");
    let p = &r.last;
    assert!(p.is_empty(), "nothing moved, nothing sent: {:?}", (&p.material, &p.fields, &p.marks, &p.upserts, &p.removes, p.rows.len(), p.shapes.len()));
}

/// **The shape library holds every baked step, variant and state** of both voxel sizes,
/// within the GPU's packing.
#[test]
fn the_shape_library_holds_every_baked_model_within_the_packing() {
    for voxel_m in [0.125, 0.25] {
        let c = Config { voxel_m, ..config(Topology::Ring) };
        let lib = models(&c);
        let shapes = ShapeLib::from_models(&lib, GrowOrder::RootUp).expect("every model fits the packing");
        let mut want = 0;
        for sp in Species::ALL.iter() {
            let Some(m) = lib.plant(*sp) else { continue };
            for st in &m.steps {
                want += st.variants.len() * (1 + st.states.len());
            }
        }
        assert!(want > 0, "fixture: models");
        assert_eq!(shapes.len(), want, "{voxel_m}: a shape per step, variant and state");
        for s in &shapes.shapes {
            assert!(s.cells.iter().all(|c| Tag::from_byte(c.tag).is_some()), "baked cells carry file tags");
            // Root up: the top cell arrives last, the root first.
            if s.top > 0 {
                for c in &s.cells {
                    let want = (f64::from(c.offset[1].clamp(0, s.top)) / f64::from(s.top) * 65535.0).round() as u16;
                    assert_eq!(c.rank, want);
                }
            }
        }
    }
}

/// **RENDER-UNDER as a shape**: a plant beneath, at each turn, keeps every cell outside the
/// trunk over it where it was, moves each cell inside it toward the camera to the first cell
/// the trunk does not hold, and never puts two cells in one place. A dressed fruit is its
/// own shape with the fruit's ramp, made once.
#[test]
fn under_and_dressed_shapes_are_made_once_by_their_rules() {
    let c = config(Topology::Ring);
    let lib = models(&c);
    let mut enc = Encoder::new(&voxel_cfg(&c), lib.clone()).unwrap();
    let id = |enc: &Encoder, sp: Species, step: u32| enc.shapes.get(&ShapeKey::Model { species: sp.index() as u8, step, variant: 0, state: 0 }).unwrap();
    let frond = lib.plant(Species::Umbrellafrond).unwrap();
    let over = id(&enc, Species::Umbrellafrond, frond.steps.len() as u32 - 1);
    // A cover beneath of the turf's widest step: its cells around the anchor meet the trunk.
    let turf = lib.plant(Species::Springturf).unwrap();
    let base = id(&enc, Species::Springturf, turf.steps.len() as u32 - 1);
    let n0 = enc.shapes.len();
    for q in 0..4u8 {
        for oq in 0..4u8 {
            let s = enc.under(base, q, over, oq).unwrap();
            assert_eq!(enc.under(base, q, over, oq).unwrap(), s, "made once");
            let turned = |q: u8, o: [i32; 3]| {
                let (dx, dz) = model::turn(q, o[0], o[2]);
                (dx, o[1], dz)
            };
            let trunk: FxHashSet<_> = enc.shapes.shapes[over as usize]
                .cells
                .iter()
                .filter(|c| Tag::from_byte(c.tag) == Some(Tag::Trunk))
                .map(|c| turned(oq, c.offset))
                .collect();
            let src = enc.shapes.shapes[base as usize].cells.clone();
            let got = &enc.shapes.shapes[s as usize].cells;
            let mut at = FxHashSet::default();
            for c in got {
                let p = turned(q, c.offset);
                assert!(!trunk.contains(&p), "q {q}/{oq}: no cell left in the trunk");
                assert!(at.insert(p), "q {q}/{oq}: one cell a place");
            }
            for c in &src {
                let p = turned(q, c.offset);
                if !trunk.contains(&p) {
                    assert!(got.contains(c), "q {q}/{oq}: a cell outside the trunk stays");
                } else {
                    let mut f = p;
                    while trunk.contains(&f) {
                        f.2 -= 1;
                    }
                    let moved = got.iter().any(|g| turned(q, g.offset) == f && g.tag == c.tag && g.material == c.material);
                    assert!(moved || src.iter().any(|o| turned(q, o.offset) == f), "q {q}/{oq}: a trunk cell moves in front, or yields to its own");
                }
            }
        }
    }
    assert!(enc.shapes.len() > n0, "fixture: under shapes were made");
    let bloom = lib.plant(Species::Bloomcrown).unwrap();
    let base = id(&enc, Species::Bloomcrown, bloom.steps.len() as u32 - 1);
    let draw = crate::voxel::fruit::FruitDraw::new(cubarium_voxel_flora::CropStage::Ripe, 1.0, 1.0).expect("a fruit draw");
    let d = enc.dressed(base, draw).unwrap();
    let mut unripe = draw;
    unripe.ripe = false;
    assert_eq!(enc.dressed(base, unripe).unwrap(), d, "ripeness is a colour, not a shape");
    let def = &enc.shapes.shapes[d as usize];
    assert!(def.fruit.is_some() && def.top == enc.shapes.shapes[base as usize].top, "a fruit ramp, banded by the base's top");
    assert!(def.cells.iter().any(|c| c.tag == Tag::Fruit.to_byte()), "the plates are dressed on");
}

// --- checkpoint 3: the packet, the merge, fill_scene, mesh classes ---------------------------

use super::super::prepared::{Handover, Prepared};
use super::super::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium_gpu::voxel::Carried;

impl Rig {
    /// One version encoded and applied to the image (the image every packet reaches), no
    /// check.
    fn next(&mut self) -> Encoded {
        let view = self.world.view();
        let mut fields = FieldDelta::default();
        self.feed.fill(&view, &mut fields);
        let p = self.enc.encode(&view, self.flora.view(), self.fauna.view(), fields, self.now);
        self.image.apply(&p);
        p
    }
}

/// The world moves one scripted version `t`: births, deaths, a carcass, digs, a build and
/// showers, as the first test's script; then `step`.
pub(crate) fn script(r: &mut Rig, t: u32) {
    let c = r.world.config().clone();
    let w = i64::from(c.width);
    match t {
        0 => {
            for &(x, z, sp, of) in &[(5i64, 1u32, Species::Umbrellafrond, 1.0), (14, 2, Species::Bloomcrown, 0.6), (24, c.depth - 1, Species::Lanternberry, 0.8)] {
                seed(&mut r.flora, &r.world, x, z, sp, of);
            }
        }
        // A birth: a stand species drawn as an instance (not one of the ground covers the
        // cover looks draw, `[render.meadow] cover_looks`, which have no instance).
        3 => seed(&mut r.flora, &r.world, 28, 3, Species::Glowcap, 0.7),
        5 => {
            let at = site(&r.world, 17, 4);
            lay_dead(&mut r.fauna, &r.world, at, 40.0, 0.8);
        }
        7 => {
            set(&mut r.world, 0, 2, 0, Material::Air);
            set(&mut r.world, w - 1, 2, c.depth - 1, Material::Air);
            for x in 0..4 {
                set(&mut r.world, x, 9, 2, Material::Rock);
            }
        }
        9 => assert!(r.flora.apply(&r.world, FloraCommand::Clear { x: 14, z: 2 })),
        12 => seed(&mut r.flora, &r.world, 14, 2, Species::Glowcap, 1.0),
        14 => assert!(r.flora.apply(&r.world, FloraCommand::Clear { x: 5, z: 1 })),
        _ => {}
    }
    if (2..14).contains(&t) {
        for x in [2i64, 11, w - 1] {
            r.world.apply(Command::AddWater { x, y: 10, z: t % c.depth, volume_m3: c.voxel_volume() * 0.3 });
        }
    }
    let ticks = if t % 5 == 4 { 10 } else { 1 };
    r.step(ticks, 0.25 * f64::from(ticks));
}

/// REMAINS: a dead body of the first lineage lying on `at`, holding `left` of the `organic` it
/// died with (eaten down off its record).
pub(crate) fn lay_dead(fauna: &mut Fauna, world: &World, at: Site, organic: f64, left: f64) {
    let id = fauna.lay_remains(at, Founder::ALL[0], organic, 0.0, world.config().voxel_m).expect("a body");
    if left < organic {
        let taken = cubarium_voxel_fauna::ecs::colony_lane(fauna.ecs_mut(), |l| l.take_remains(id, organic - left));
        assert!(taken.organic > 0.0, "fixture: eaten down");
    }
}

/// A deterministic choice in `0..n`.
fn pick(state: &mut u64, n: u64) -> u64 {
    *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (*state >> 33) % n
}

fn packet(generation: u64, lists: Encoded) -> Box<Prepared> {
    let mut p = Prepared::bare(generation, Vec::new(), Carried::default());
    p.lists = Some(Box::new(lists));
    Box::new(p)
}

/// The presenter's side of the hand-over: what it adopted, as a receiver holds it.
struct Presenter {
    adopted: u64,
    image: FeedImage,
    held: Option<Box<Prepared>>,
}

impl Presenter {
    fn new() -> Presenter {
        Presenter { adopted: 0, image: FeedImage::default(), held: None }
    }

    /// Adopt `p`: its lists applied; the image must be the one the packet's own version
    /// reached (`want[seq]`).
    fn adopt(&mut self, h: &Handover, p: Box<Prepared>, want: &[FeedImage], what: &str) {
        assert_eq!(p.base, self.adopted, "{what}: a packet is handed out on its base only");
        let lists = p.lists.as_deref().expect("lists");
        self.image.apply(lists);
        assert!(self.image == want[p.seq as usize], "{what}: the adopted image is packet {}'s", p.seq);
        self.adopted = p.seq;
        h.recycle(p);
    }

    /// One frame: take and adopt, skip, take and hold, or give a held packet back.
    fn frame(&mut self, h: &Handover, generation: u64, rng: &mut u64, want: &[FeedImage], what: &str) {
        if let Some(p) = self.held.take() {
            if pick(rng, 2) == 0 { h.give_back(p) } else { self.adopt(h, p, want, what) }
            return;
        }
        match pick(rng, 4) {
            0 => {}
            1 => self.held = h.take(generation, self.adopted),
            _ => {
                if let Some(p) = h.take(generation, self.adopted) {
                    self.adopt(h, p, want, what);
                }
            }
        }
    }

    /// Adopt whatever waits, to the end.
    fn drain(&mut self, h: &Handover, generation: u64, want: &[FeedImage], what: &str) {
        if let Some(p) = self.held.take() {
            h.give_back(p);
        }
        while let Some(p) = h.take(generation, self.adopted) {
            self.adopt(h, p, want, what);
        }
    }
}

/// **The merge** (§5.4): for any order of publishes, takes, skips, holds and give-backs,
/// each adopted packet leaves the presenter's image equal to the image its newest version
/// reached by applying every packet in turn; at the end, the last one's.
#[test]
fn any_order_of_publishes_and_takes_adopts_the_newest_image() {
    let c = config(Topology::Ring);
    for run in 0..4u64 {
        let mut r = Rig::new(&c);
        let h = Handover::default();
        h.reset(1, (c.width, c.height, c.depth));
        let mut want = vec![FeedImage::default()];
        let mut pres = Presenter::new();
        let mut rng = run * 7919 + 1;
        for t in 0..18 {
            script(&mut r, t);
            let p = r.next();
            want.push(r.image.clone());
            h.publish(packet(1, p));
            for _ in 0..pick(&mut rng, 3) {
                pres.frame(&h, 1, &mut rng, &want, &format!("run {run} version {t}"));
            }
        }
        pres.drain(&h, 1, &want, &format!("run {run} drain"));
        assert_eq!(pres.adopted, want.len() as u64 - 1, "run {run}: the last packet adopted");
        assert!(h.absorbed() > 0, "fixture: run {run} merged packets");
    }
}

/// **The cap** (§4.5, §4.6): a list past the cap, alone (a dig's material, a shower's
/// water) or merged (versions 3 to 10 wait unadopted: their instance and mark records add
/// up), arrives whole from the encoder's image, and the adopted image is still the newest
/// packet's.
#[test]
fn a_list_past_the_cap_arrives_whole() {
    let c = config(Topology::Ring);
    let cap = 1;
    let mut r = Rig::new(&c);
    let h = Handover::default();
    h.reset(1, (c.width, c.height, c.depth));
    let mut want = vec![FeedImage::default()];
    let mut pres = Presenter::new();
    let mut capped = [0u32; 5];
    for t in 0..18 {
        script(&mut r, t);
        let p = r.next();
        want.push(r.image.clone());
        let view = r.world.view();
        h.publish_feed(packet(1, p), cap, &r.enc.images(&view));
        if (3..=10).contains(&t) {
            continue;
        }
        let p = h.take(1, pres.adopted).expect("a packet waits");
        let l = p.lists.as_deref().unwrap();
        for (i, lane) in [&l.material, &l.fields.water, &l.fields.pore].into_iter().enumerate() {
            assert!(lane.whole || lane.cells.len() <= cap, "version {t}: lane {i} within the cap or whole");
            capped[i] += u32::from(lane.whole && p.base > 0);
        }
        assert!(l.marks.whole || l.marks.cells.len() <= cap, "version {t}: marks within the cap or whole");
        assert!(l.instances_whole || l.upserts.len() + l.removes.len() <= cap, "version {t}: instances within the cap or whole");
        capped[3] += u32::from(l.marks.whole && p.base > 0);
        capped[4] += u32::from(l.instances_whole && p.base > 0);
        pres.adopt(&h, p, &want, &format!("version {t}"));
    }
    assert_eq!(pres.adopted, want.len() as u64 - 1);
    assert!(capped.iter().all(|&n| n > 0), "fixture: every kind went past the cap after the first packet: {capped:?}");
}

/// **A generation reset drops the old lists**: packets of the old world waiting at the
/// reset are never handed out, a late one is dropped, and the new world's whole packet
/// alone makes the image.
#[test]
fn a_generation_reset_drops_old_lists() {
    let c = config(Topology::Ring);
    let mut r = Rig::new(&c);
    let h = Handover::default();
    h.reset(1, (c.width, c.height, c.depth));
    for t in 0..4 {
        script(&mut r, t);
        h.publish(packet(1, r.next()));
    }
    script(&mut r, 4);
    let late = r.next();
    h.reset(2, (c.width, c.height, c.depth));
    assert!(!h.waiting() && h.take(2, 0).is_none(), "nothing of world 1 is handed out after the reset");
    h.publish(packet(1, late));
    assert!(!h.waiting(), "a packet of world 1 published late is dropped");
    let view = r.world.view();
    let mut fields = FieldDelta::default();
    r.feed.reset_from(&view, &mut fields);
    let whole = r.enc.whole(&view, r.flora.view(), r.fauna.view(), fields, r.now);
    let mut want = FeedImage::default();
    want.apply(&whole);
    h.publish(packet(2, whole));
    let p = h.take(2, 0).expect("world 2's packet");
    let mut got = FeedImage::default();
    got.apply(p.lists.as_deref().unwrap());
    assert!(got == want, "the new world's image is its whole packet's alone");
}

/// **`encode_snapshot` through `fill_scene`** gives the image the direct encode gives,
/// version by version, on a ring and a torus; a snapshot refilled before it is encoded
/// keeps its records, so the lanes still match.
#[test]
fn encoding_through_fill_scene_gives_the_direct_image() {
    for topology in [Topology::Ring, Topology::Torus] {
        let c = config(topology);
        let mut r = Rig::new(&c);
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
        let mut feed = FieldFeed::new(pool);
        let mut copier = SnapshotCopier::new(0);
        let mut snap = PackSnapshot::default();
        let mut enc = Encoder::new(&r.cfg, r.lib.clone()).unwrap();
        let mut image = FeedImage::default();
        for t in 0..18 {
            script(&mut r, t);
            r.next();
            copier.fill_scene(&r.world.view(), r.flora.view(), r.fauna.view(), &mut feed, &mut snap);
            if t >= 16 {
                // A refill before the encoder took the snapshot: the next encode is one
                // version late (fades start later), so only the lanes are compared.
                continue;
            }
            image.apply(&enc.encode_snapshot(&mut snap, r.now));
            assert!(image == r.image, "{topology:?} version {t}: the snapshot's image is the direct one");
        }
        image.apply(&enc.encode_snapshot(&mut snap, r.now));
        let lanes = |i: &FeedImage| (i.material.clone(), i.water.clone(), i.pore.clone());
        assert!(lanes(&image) == lanes(&r.image), "{topology:?}: a refilled snapshot's lanes are the direct ones");
    }
}

/// **Mesh classes from material and marks** (§2.4): kept up by each packet's records,
/// they equal [`feed_class`] of the image's material and marks at every cell, which is
/// terrain for solid material, the mark's class for a mark, and nothing for plants.
#[test]
fn mesh_classes_follow_material_and_marks() {
    use cubarium_gpu::wgpu_backend::mesh_core::mesher::{GLYPH, STOP, TERRAIN};
    let c = config(Topology::Torus);
    let mut r = Rig::new(&c);
    let mut prep: Option<cubarium_gpu::wgpu_backend::mesh_core::MeshPrep> = None;
    let (w, h, d) = (c.width, c.height, c.depth);
    for t in 0..18 {
        script(&mut r, t);
        let p = r.next();
        let view = r.world.view();
        match prep.as_mut() {
            None => prep = Some(r.enc.mesh_prep(&view, true)),
            Some(m) => {
                r.enc.update_mesh(m, &view, &p);
            }
        }
        let solid = prep.as_ref().unwrap().solid();
        for z in 0..d {
            for y in 0..h {
                for x in 0..w {
                    let i = ((z * h + y) * w + x) as usize;
                    let m = r.image.material[i];
                    let mark = r.image.marks.get(&(i as u32)).copied().unwrap_or(0);
                    let want = feed_class(m, mark);
                    assert_eq!(solid.class(x as i32, y as i32, z as i32), want, "version {t}: cell ({x}, {y}, {z})");
                }
            }
        }
    }
    // The rule itself: terrain by material, a log mark stops the sun, air is nothing.
    assert_eq!(feed_class(Material::Rock as u8, 0), TERRAIN);
    assert_eq!(feed_class(Material::StoneWall as u8, 0), TERRAIN);
    assert_eq!(feed_class(Material::Air as u8, 0), 0);
    assert_eq!(feed_class(Material::Air as u8, mark_word(6 << 2, 0, 0, 0)), GLYPH | STOP);
    assert_eq!(feed_class(Material::Air as u8, mark_word(4 << 2, 0, 0, 0)), GLYPH);
}

#[path = "encode_independent.rs"]
mod independent;

// --- RF-SWITCH ---------------------------------------------------------------------------

/// **The parallel compare sends what the serial one sends**: two encoders fed the same
/// versions of the scripted world (births, deaths, a carcass, digs, showers, ten-tick steps),
/// one comparing in parallel chunks of two stands on a pool and one serially, give the same
/// lists every version: upserts, removals, slots, colour rows, shapes and marks.
#[test]
fn the_parallel_compare_sends_what_the_serial_one_sends() {
    for topology in [Topology::Ring, Topology::Torus] {
        let c = config(topology);
        let mut r = Rig::new(&c);
        let mut serial = Encoder::new(&r.cfg, r.lib.clone()).unwrap();
        let mut drawn = 0;
        for t in 0..18 {
            script(&mut r, t);
            let view = r.world.view();
            let mut fields = FieldDelta::default();
            r.feed.fill(&view, &mut fields);
            let a = r.enc.encode(&view, r.flora.view(), r.fauna.view(), fields.clone(), r.now);
            let b = serial.encode(&view, r.flora.view(), r.fauna.view(), fields, r.now);
            let what = format!("{topology:?} version {t}");
            assert_eq!(a.upserts, b.upserts, "{what}: upserts");
            assert_eq!(a.removes, b.removes, "{what}: removals");
            assert_eq!(a.slots, b.slots, "{what}: slot additions");
            assert_eq!(a.rows, b.rows, "{what}: colour rows");
            assert_eq!((a.shapes_from, &a.shapes), (b.shapes_from, &b.shapes), "{what}: shapes");
            assert_eq!((&a.marks.cells, &a.marks.words), (&b.marks.cells, &b.marks.words), "{what}: marks");
            assert_eq!(a.unmodelled, b.unmodelled, "{what}: unmodelled");
            drawn += a.upserts.len();
        }
        assert!(drawn > 4, "{topology:?}: the script moved stands ({drawn} upserts)");
    }
}

/// **A new clock epoch moves no fade** (RF-LIFE's clock is f32 seconds from the epoch): a
/// stand born just before the frame clock passes [`REBASE_S`] past the epoch fades from
/// frame-clock `T`; the version after the crossing carries a new epoch and sends its record
/// again with `t0` counted from it, so epoch + `t0` is still `T` (to f32's 2 ms there).
#[test]
fn a_new_epoch_moves_no_fade() {
    let c = config(Topology::Ring);
    let mut r = Rig::new(&c);
    seed(&mut r.flora, &r.world, 5, 1, Species::Umbrellafrond, 1.0);
    r.post("first");
    assert_eq!(r.last.epoch, 0.0, "the first version's epoch is its clock");
    let born_at = REBASE_S - 0.5;
    r.now = born_at - 0.25;
    // A stand species drawn as an instance (not a ground cover the cover looks draw).
    seed(&mut r.flora, &r.world, 20, 3, Species::Glowcap, 1.0);
    r.step(1, 0.25);
    r.post("born");
    let id = r.flora.view().stands.iter().find(|s| s.site.x == 20).map(|s| s.id).unwrap();
    let slot = r.enc.slots().get(id).unwrap();
    let born = *r.last.upserts.iter().find(|u| u.slot == slot).expect("the new stand is sent");
    assert_eq!(born.bits & BIT_SETTLED, 0, "fixture: it fades in");
    assert_eq!(r.last.epoch, 0.0, "no new epoch yet");
    assert_eq!(f64::from(born.t0), born_at);
    r.step(1, 1.0);
    r.post("past the rebase point");
    assert_eq!(r.last.epoch, (born_at + 1.0).floor(), "a new epoch, whole seconds");
    let again = r.last.upserts.iter().find(|u| u.slot == slot).expect("a record still fading goes again");
    assert!((r.last.epoch + f64::from(again.t0) - born_at).abs() < 2e-3, "its fade starts where it did: {} + {}", r.last.epoch, again.t0);
    assert_eq!((again.shape, again.prev_shape, again.bits), (born.shape, born.prev_shape, born.bits), "nothing else moved");
}

/// **The sky-cut's boxes follow the material records**: one box per 8³ brick column holding
/// records, its rows those they span; nothing without records; whole for a whole lane; and
/// a merge of two packets keeps both packets' boxes.
#[test]
fn sky_cut_boxes_follow_the_material_records() {
    use super::super::CoreTerrain;
    use cubarium_gpu::wgpu_backend::render_core::skycut::CellBox;
    let c = Config { width: 32, height: 14, depth: 16, ..Config::default() };
    let t = |x: u32, y: u32, z: u32| (z * c.height + y) * c.width + x;
    let lane = |cells: Vec<u32>| Lane { vals: vec![1; cells.len()], cells, whole: false };
    assert_eq!(boxes_of(&lane(Vec::new()), &c), CoreTerrain::Nothing);
    assert_eq!(boxes_of(&Lane { cells: Vec::new(), vals: vec![0; 32 * 14 * 16], whole: true }, &c), CoreTerrain::Whole);
    let mut cells = vec![t(1, 2, 0), t(6, 5, 7), t(9, 3, 9)];
    cells.sort_unstable();
    let first = boxes_of(&lane(cells), &c);
    assert_eq!(
        first,
        CoreTerrain::Boxes(vec![CellBox { x: 0..8, y: 2..6, z: 0..8 }, CellBox { x: 8..16, y: 3..4, z: 8..16 }]),
        "two brick columns, each over the rows its records span"
    );
    let older = Encoded { boxes: first, ..Encoded::default() };
    let mut newer = Encoded { boxes: boxes_of(&lane(vec![t(31, 13, 15)]), &c), ..Encoded::default() };
    newer.absorb(older);
    let CoreTerrain::Boxes(b) = &newer.boxes else { panic!("merged boxes: {:?}", newer.boxes) };
    assert_eq!(b.len(), 3, "the merge keeps both packets' boxes");
    assert!(b.contains(&CellBox { x: 24..32, y: 13..14, z: 8..16 }));
}

/// RF-SWITCH 3: **mark emitters and vine swaps ease on the frame clock** under the feed
/// (`MarkGlow::at`, what the presenter feeds `LifeFeed::mark_emitters` and `vine_fades`
/// each frame). A flower targeted at t = 1 with a 2 s fade: its glow source and emitter
/// table entry rise from nothing to its colour by t = 3, never falling on the way; a steady
/// source is there throughout. A vine cell whose tile swaps at t = 1 shows its old tile at
/// a share that falls from 1 to 0 over the colour fade (4 s here), and is gone after.
#[test]
fn mark_emitters_and_vine_swaps_ease_on_the_frame_clock() {
    use crate::voxel::colour_fade::VineFades;
    use crate::voxel::glow_ease::{Ease, GlowEase, Kind, Target};
    let (w, h) = (16u32, 8u32);
    let cell = |x: u32, y: u32, z: u32| (z * h + y) * w + x;
    let flower = cell(3, 4, 5);
    let rgb = [0.6f32, 0.3, 0.9];
    let mut ease = GlowEase::new(Ease { fade_s: 2.0, ..Ease::STEPS });
    ease.update(0.0, std::iter::empty());
    ease.update(1.0, [Target { cell: flower, rgb, level: 1.0, kind: Kind::Steady, seed: 7 }]);
    let vine = cell(9, 2, 1);
    let mut vines = VineFades::new(4.0);
    vines.begin(1.0);
    vines.switch(vine, (1, 2), (3, 4), 1.0);
    let glow = MarkGlow { dims: (w, h), steady: vec![([1, 1, 1], [0.2, 0.2, 0.2])], ease: Some(ease), vines };
    let mut last = -1.0f32;
    for t in [1.0, 1.5, 2.0, 2.5, 3.0, 4.0] {
        let (sources, cells) = glow.at(t);
        assert!(sources.contains(&([1, 1, 1], [0.2, 0.2, 0.2])), "t {t}: the steady source");
        let (_, got) = *sources.iter().find(|s| s.0 == [3, 4, 5]).expect("the flower's source");
        assert!(got[0] >= last - 1e-6, "t {t}: the flower never dims while it rises ({got:?})");
        last = got[0];
        if t <= 1.0 {
            assert!(got[0] < 0.05, "t {t}: it starts from nothing ({got:?})");
        }
        if t >= 3.0 {
            for k in 0..3 {
                assert!((got[k] - rgb[k]).abs() < 1e-3, "t {t}: at its colour ({got:?})");
            }
        }
        let e = cells.iter().find(|c| c.cell == flower).expect("the flower's table entry");
        assert!(cells.windows(2).all(|p| p[0].cell < p[1].cell), "cell order");
        let v = cells.iter().find(|c| c.cell == vine).and_then(|c| c.vine);
        let share = v.map_or(0.0, |(tile, s)| {
            assert_eq!(tile, (1, 2), "the old tile");
            s
        });
        let want = (1.0 - (t - 1.0) / 4.0).max(0.0) as f32;
        assert!(t >= 1.0 && (share - want).abs() < 0.35, "t {t}: the old tile's share {share} near {want}");
        let _ = e;
    }
    let (_, cells) = glow.at(5.5);
    assert!(cells.iter().all(|c| c.cell != vine || c.vine.is_none()), "the swap is over");
}

/// **A dev glyph is an instance drawing `stand::parts_of_in`'s cells** (RF-SWITCH 4a): with
/// no model in the library every stand is a dev glyph, and each instance's shape, placed at
/// its anchor unturned (x wrapped round the ring, z round a torus), is exactly the cells
/// and parts the stamp places, tagged trunk, crown or heart; its rows hold the species'
/// glyph colours at the look's wilt level.
#[test]
fn a_dev_glyph_draws_the_stamps_cells() {
    for topology in [Topology::Ring, Topology::Torus] {
        let c = config(topology);
        let (w, d) = (c.width, c.depth);
        let cfg = voxel_cfg(&c);
        let world = world(&c);
        let mut flora = Flora::new(FloraConfig::default());
        for &(x, z, sp) in &[(5i64, 1u32, Species::Umbrellafrond), (14, 0, Species::Bloomcrown), (i64::from(w) - 1, d - 1, Species::Vaulttree), (24, 3, Species::Glowcap)] {
            seed(&mut flora, &world, x, z, sp, 1.0);
        }
        let fauna = Fauna::new(FaunaConfig::default());
        let mut enc = Encoder::new(&cfg, Arc::new(ModelLibrary::default())).expect("an empty library");
        let view = world.view();
        let p = enc.whole(&view, flora.view(), fauna.view(), FieldDelta::default(), 0.0);
        let mut image = FeedImage::default();
        image.apply(&p);
        assert_eq!(p.unmodelled, 0, "{topology:?}: every stand drawn");
        assert_eq!(image.instances.len(), flora.view().stands.len(), "{topology:?}: one instance a stand");
        let depth = stand::torus_depth(&view);
        for r in image.instances.values() {
            let st = *flora.view().stands.iter().find(|s| s.id == r.stand_id()).expect("its stand");
            let shape = &image.shapes[r.shape as usize];
            assert_eq!(r.bits & BIT_QUARTER, 0, "a glyph is never turned");
            let (ax, ay, az) = (r.anchor & 4095, (r.anchor >> 12) & 1023, r.anchor >> 22);
            let wrap = |x: i64, z: i64| (x.rem_euclid(i64::from(w)), if depth.is_some() { z.rem_euclid(i64::from(d)) } else { z });
            let mut got: Vec<((i64, i64, i64), u8)> = shape
                .cells
                .iter()
                .map(|c| {
                    let (x, z) = wrap(i64::from(ax) + i64::from(c.offset[0]), i64::from(az) + i64::from(c.offset[2]));
                    ((x, i64::from(ay) + i64::from(c.offset[1]), z), c.tag)
                })
                .collect();
            // The stamp's placement: one part a cell, a trunk beating a crown, else the later.
            let mut placed: std::collections::BTreeMap<(i64, i64, i64), Part> = std::collections::BTreeMap::new();
            for (cell, part) in stand::parts_of_in(flora.view(), &st, 0, depth) {
                let (x, z) = wrap(cell.x, i64::from(cell.z));
                let at = placed.entry((x, i64::from(cell.y), z)).or_insert(part);
                if !matches!(at, Part::Trunk(_)) {
                    *at = part;
                }
            }
            let mut want: Vec<((i64, i64, i64), u8)> = placed
                .into_iter()
                .map(|(cell, part)| {
                    let tag = match part {
                        Part::Trunk(_) => Tag::Trunk,
                        Part::Crown { heart: true, .. } => Tag::Accent,
                        Part::Crown { .. } => Tag::Foliage(0),
                        other => panic!("a stand places only trunk and crown, not {other:?}"),
                    };
                    (cell, tag.to_byte())
                })
                .collect();
            got.sort_unstable();
            want.sort_unstable();
            assert!(!want.is_empty());
            assert_eq!(got, want, "{topology:?}: {:?}'s glyph", st.species);
            assert!(r.fill.iter().all(|&f| f == FULL), "full fills");
            // Its rows: the glyph's colours, a crown's at the look's wilt level (trunk and
            // heart keys carry no tint).
            let tint = (r.look & 15) as u8;
            let has_row = |t: u8| image.rows.values().any(|row| row.1 == role_of(None) && row.0 == stand::glyph_style(st.species, f32::from(t) / f32::from(model::WILT_LEVELS - 1), None));
            assert!(has_row(0), "{topology:?}: {:?}'s trunk row in its glyph colours", st.species);
            if shape.cells.iter().any(|c| c.tag == Tag::Foliage(0).to_byte()) {
                assert!(has_row(tint), "{topology:?}: {:?}'s crown row at the look's wilt", st.species);
            }
        }
    }
}

/// **A growing plant remeshes no terrain chunk** (RF-SWITCH 4a, plan §2.4): plants are in no
/// mesh class (the classes come from material and mark words), so a version whose only
/// changes are instances (stands growing) makes no chunk mesh; one with mark or
/// material records meshes only chunks touching a reclassed cell. Every mesh carries its
/// chunk's classes exactly as the encoder's classes hold them (what the presenter takes in
/// with it).
#[test]
fn a_growing_plant_remeshes_no_terrain_chunk() {
    use cubarium_gpu::wgpu_backend::mesh_core::mesher::CHUNK;
    let c = config(Topology::Ring);
    let mut r = Rig::new(&c);
    for &(x, z, sp) in &[(5i64, 1u32, Species::Umbrellafrond), (14, 2, Species::Bloomcrown), (24, 4, Species::Springturf)] {
        seed(&mut r.flora, &r.world, x, z, sp, 0.05);
    }
    r.fauna = Fauna::new(FaunaConfig::default());
    let _ = r.next();
    let view = r.world.view();
    let mut prep = r.enc.mesh_prep(&view, false);
    let (mut plant_only, mut grown) = (0, 0);
    for t in 0..30u32 {
        let before = prep.solid().clone();
        r.step(4, 1.0);
        let p = r.next();
        let view = r.world.view();
        let meshes = r.enc.update_mesh(&mut prep, &view, &p);
        for (ch, m) in &meshes {
            assert_eq!(m.classes.as_deref(), Some(&prep.solid().chunk_classes(*ch)[..]), "version {t}: chunk {ch:?} carries its classes");
        }
        if p.material.is_empty() && p.marks.cells.is_empty() {
            assert!(meshes.is_empty(), "version {t}: instances alone ({} upserts) meshed {} chunks", p.upserts.len(), meshes.len());
            plant_only += 1;
            grown += usize::from(!p.upserts.is_empty());
        }
        // Every chunk meshed touches a cell whose class moved.
        let moved: Vec<[u32; 3]> = {
            let (w, h, d) = (c.width, c.height, c.depth);
            let mut v = Vec::new();
            for z in 0..d {
                for y in 0..h {
                    for x in 0..w {
                        if before.class(x as i32, y as i32, z as i32) != prep.solid().class(x as i32, y as i32, z as i32) {
                            v.push([x, y, z]);
                        }
                    }
                }
            }
            v
        };
        for (ch, _) in &meshes {
            let (lo, hi) = (ch.map(|v| (v * CHUNK) as i64 - 1), ch.map(|v| ((v + 1) * CHUNK) as i64));
            let near = moved.iter().any(|m| (0..3).all(|k| {
                let v = i64::from(m[k]);
                // x round the ring.
                if k == 0 { (lo[0]..=hi[0]).any(|x| x.rem_euclid(i64::from(c.width)) == v) } else { (lo[k]..=hi[k]).contains(&v) }
            }));
            assert!(near, "version {t}: chunk {ch:?} meshed with no reclassed cell near it");
        }
    }
    assert!(plant_only > 0 && grown > 0, "fixture: versions whose only change was plants ({plant_only}, {grown} with upserts)");
}

#[path = "encode_vanish_round3.rs"]
mod vanish_round3;

#[test]
fn vine_stamp_feed_publishes_only_changed_marks() {
    use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

    let mut r = Rig::new(&config(Topology::Ring));
    seed(&mut r.flora, &r.world, 16, 2, Species::Bloomcrown, 0.8);
    let a = Face::new(5, 3, 5, FaceDir::NegZ);
    let b = Face::new(4, 3, 4, FaceDir::PosX);
    let c = Face::new(7, 3, 5, FaceDir::NegZ);
    let control = Face::new(9, 3, 5, FaceDir::NegZ);
    for (face, root) in [
        (a, Site { x: 5, y: 2, z: 4 }),
        (b, Site { x: 4, y: 3, z: 4 }),
        (c, Site { x: 7, y: 2, z: 4 }),
        (control, Site { x: 9, y: 2, z: 4 }),
    ] {
        set(&mut r.world, face.x.into(), face.y, face.z, Material::Rock);
        assert!(r.flora.seed_vine(&r.world, VineSeed { root, first: face, reserve: 1.0, lineage: None }).is_some());
    }
    use super::super::snapshot::{PackSnapshot, SnapshotCopier};

    let mut copier = SnapshotCopier::new(0);
    let mut snap = PackSnapshot::default();
    let mut post = |r: &mut Rig, label: Option<&str>| {
        copier.fill_live_scene(&r.world.view(), &r.flora, &r.fauna, &mut r.feed, &mut snap);
        let label = label?;
        let packet = r.enc.encode_snapshot(&mut snap, r.now);
        r.image.apply(&packet);
        r.check(label);
        Some(packet)
    };
    let index = |x| cubarium_gpu::voxel::VoxelStaging::index(32, 14, x, 3, 4) as u32;
    let first = post(&mut r, Some("vine publication baseline")).unwrap();
    assert!(first.marks.whole);
    assert_eq!(first.marks.cells, [index(5), index(7), index(9)]);
    let stand = r.flora.view().stands[0].id;
    assert!(r.image().slots.values().any(|&id| id == stand), "the packed stand has a pick slot");

    r.world.advance_tick();
    assert!(post(&mut r, Some("untouched")).unwrap().marks.is_empty());

    assert!(r.flora.set_spur(b, SpurPhase::Flower, 1.0));
    r.world.advance_tick();
    assert!(post(&mut r, Some("losing face changes")).unwrap().marks.is_empty());

    // Skip the intermediate version. The new one owes both visible changes.
    assert!(r.flora.set_spur(a, SpurPhase::Fruit, 1.0));
    r.world.advance_tick();
    assert!(post(&mut r, None).is_none());
    assert!(r.flora.set_spur(c, SpurPhase::Flower, 1.0));
    r.world.advance_tick();
    let both = post(&mut r, Some("skipped a version with a visible change")).unwrap();
    assert!(!both.marks.whole);
    assert_eq!(both.marks.cells, [index(5), index(7)]);
    assert!(both.marks.words.iter().all(|&word| word != 0));
    assert!(both.upserts.is_empty() && both.removes.is_empty(), "the stand's instance and pick slot stay put");

    assert_eq!(r.flora.clear_vines_at(Site { x: 5, y: 2, z: 4 }), 1);
    r.world.advance_tick();
    let revealed = post(&mut r, Some("expose the previously losing flower")).unwrap();
    assert!(!revealed.marks.whole);
    assert_eq!(revealed.marks.cells, [index(5)]);
    assert_ne!(revealed.marks.words[0], 0);
}

#[test]
fn plain_stamp_glow_follows_nectar_removal_and_reset() {
    use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

    let mut r = Rig::new(&config(Topology::Ring));
    r.cfg.light.emission = true;
    r.cfg.light.emit_fade_s = 0.0;
    r.cfg.light.flower_nectar_glow = true;
    r.cfg.light.flower_cycle = false;
    r.enc = Encoder::new(&r.cfg, r.lib.clone()).unwrap();
    let face = |x| Face::new(x, 3, 5, FaceDir::NegZ);
    let root = |x| Site { x, y: 2, z: 4 };
    for x in [5, 7, 9] {
        set(&mut r.world, x.into(), 3, 5, Material::Rock);
        r.flora.seed_vine(&r.world, VineSeed {
            root: root(x), first: face(x), reserve: 1.0, lineage: None,
        }).unwrap();
    }
    let full = r.flora.config().latticevine.nectar_per_flower();
    let rgb = srgb_linear(colours::BELL_MOUTH);
    let sources = |p: Encoded| p.glow.unwrap().at(0.0).0;
    assert!(r.flora.set_spur(face(5), SpurPhase::Flower, full));
    assert_eq!(sources(r.whole()), [([5, 3, 4], rgb)]);
    assert_eq!(r.enc.stands.stamped().count(), 3);
    assert_eq!(r.enc.stamp_emitters.len(), 1);

    r.flora.take_nectar(face(5), full / 2.0).unwrap();
    let sip = r.next();
    assert!(sip.marks.is_empty(), "only the nectar stock changed");
    assert_eq!(sources(sip), [([5, 3, 4], rgb.map(|v| v * 0.5))]);

    assert_eq!(r.flora.clear_vines_at(root(5)), 1);
    assert!(r.flora.set_spur(face(7), SpurPhase::Flower, full));
    assert_eq!(sources(r.next()), [([7, 3, 4], rgb)]);
    assert_eq!(r.flora.clear_vines_at(root(7)), 1);
    assert!(sources(r.whole()).is_empty());
}

#[test]
fn hidden_flower_tracks_light_under_a_carcass() {
    use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

    let c = config(Topology::Ring);
    let mut r = Rig::new(&c);
    r.cfg.light.emission = true;
    r.cfg.light.emit_fade_s = 0.0;
    r.cfg.light.flower_cycle = false;
    r.enc = Encoder::new(&r.cfg, r.lib.clone()).unwrap();

    // Pick a real footprint on the flat bank without assuming a particular model shape.
    lay_dead(&mut r.fauna, &r.world, site(&r.world, 25, 3), 40.0, 40.0);
    let body = r.whole();
    let cell = body.marks.cells.iter().copied().find(|&t| {
        t % c.width >= 20 && (t / c.width) % c.height == 3 && t / (c.width * c.height) > 0
    }).expect("a carcass cell above soil");
    let (x, z) = (cell % c.width, cell / (c.width * c.height));
    let root = Site { x, y: 2, z };
    let face = Face::new(x, 3, z - 1, FaceDir::PosZ);
    set(&mut r.world, x.into(), 3, z - 1, Material::Rock);
    r.flora.seed_vine(&r.world, VineSeed { root, first: face, reserve: 1.0, lineage: None }).unwrap();
    let bare = r.next();
    assert_ne!(r.image.marks[&cell] & MARK_OVER_PLANTS, 0);
    let (mut sources, cells) = bare.glow.unwrap().at(0.0);
    assert!(cells.is_empty());

    let full = r.flora.config().latticevine.nectar_per_flower();
    assert!(r.flora.set_spur(face, SpurPhase::Flower, full));
    let hidden = r.next();
    assert!(hidden.marks.is_empty(), "the carcass still owns the visible mark");
    let rgb = srgb_linear(colours::BELL_MOUTH);
    sources.push(([x, 3, z], rgb));
    let (lit, cells) = hidden.glow.unwrap().at(0.0);
    assert_eq!(lit, sources);
    assert_eq!(cells.len(), 1);
    assert_eq!((cells[0].cell, cells[0].rgb), (cell, rgb));

    r.fauna = Fauna::new(FaunaConfig::default());
    let revealed = r.next();
    assert_eq!(r.image.marks[&cell] & MARK_OVER_PLANTS, 0);
    assert_eq!(revealed.glow.unwrap().at(0.0).0, [([x, 3, z], rgb)]);

    // An internal grid reset has to retire the old source even on a delta packet.
    r.enc.stands.reset_incremental();
    assert_eq!(r.flora.clear_vines_at(root), 1);
    let cleared = r.next();
    assert!(!cleared.marks.whole && !r.image.marks.contains_key(&cell));
    assert!(cleared.glow.unwrap().at(0.0).0.is_empty());
}
