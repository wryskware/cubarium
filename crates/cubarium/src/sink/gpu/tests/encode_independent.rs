//! Independent RF-ENCODE state-machine and scene checks. No GPU or wall-clock waits.
#![forbid(unsafe_code)]

use super::super::super::{
    feed::FieldFeed,
    pore_byte,
    prepared::{Handover, Prepared},
    snapshot::{PackSnapshot, SnapshotCopier},
    water_byte,
};
use super::super::*;
use cubarium_gpu::voxel::Carried;
use cubarium_voxel::config::Topology;
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{
    Carcass, Command as PlantCommand, CrownCache, Deposit, DepositKind, Flora, FloraConfig, Site,
};
use std::collections::BTreeMap;

fn world(topology: Topology) -> World {
    let c = Config {
        width: 24,
        height: 18,
        depth: 8,
        voxel_m: 0.125,
        seed: 0x656e,
        topology,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            cells[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=3 {
                cells[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c, cells).unwrap();
    w.set_wall_clock(Some(123456.0));
    cubarium_voxel::water::begin(&mut w);
    w
}
fn plant(f: &mut Flora, w: &World, x: i64, z: u32) -> u64 {
    let species = Species::Bloomcrown;
    let sc = f.config().species(species);
    let wood = (sc.wood_max * 0.4).max(sc.alive_min * 2.0);
    assert!(f.apply(
        w,
        PlantCommand::Seed {
            x,
            z,
            species,
            wood
        }
    ));
    f.view()
        .stands
        .iter()
        .find(|s| s.site.x == x as u32 && s.site.z == z)
        .unwrap()
        .id
}
fn config(w: &World) -> VoxelConfig {
    VoxelConfig {
        sim: cubarium_session::SimParams {
            world: w.config().clone(),
            ..Default::default()
        },
        lighting: Lighting::Lit,
        ..Default::default()
    }
}
fn models(w: &World) -> Arc<ModelLibrary> {
    Arc::new(
        ModelLibrary::load(
            &crate::manifest_dir().join("../../assets/voxel-models"),
            w.config().voxel_m,
        )
        .unwrap(),
    )
}
fn producer() -> FieldFeed {
    FieldFeed::new(Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap(),
    ))
}
fn post(
    e: &mut Encoder,
    feed: &mut FieldFeed,
    w: &World,
    f: &Flora,
    a: &Fauna,
    now: f64,
) -> Encoded {
    let mut fields = FieldDelta::default();
    feed.fill(&w.view(), &mut fields);
    e.encode(&w.view(), f.view(), a.view(), fields, now)
}
fn lanes_match_world(image: &FeedImage, w: &World) {
    let v = w.view();
    let c = v.config;
    let mut at = 0;
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                let i = c.index(i64::from(x), y, z);
                assert_eq!(
                    image.material[at], v.material[i] as u8,
                    "material {x},{y},{z}"
                );
                assert_eq!(image.water[at], water_byte(v.free[i]), "water {x},{y},{z}");
                assert_eq!(image.pore[at], pore_byte(v.pore(i)), "pore {x},{y},{z}");
                at += 1;
            }
        }
    }
}
// Compare the current plant's drawn cells rather than fade clocks, slot numbers or
// numeric fills held within a threshold band. Shapes and thresholds are model data.
fn plants(image: &FeedImage) -> BTreeMap<u64, (u32, u32, u32, Vec<ShapeCell>)> {
    image
        .instances
        .values()
        .filter(|r| r.alive() && !r.leaving())
        .map(|r| {
            assert_eq!(image.slots.get(&r.slot), Some(&r.stand_id()));
            let cells = image.shapes[r.shape as usize]
                .cells
                .iter()
                .filter(|c| match Tag::from_byte(c.tag) {
                    Some(Tag::Foliage(l) | Tag::Drape(l)) => {
                        model::keep_threshold(r.stand_id(), c.offset, l)
                            < f64::from(r.fill[usize::from(l)]) / f64::from(FULL)
                    }
                    _ => true,
                })
                .copied()
                .collect();
            (
                r.stand_id(),
                (
                    r.anchor,
                    r.look,
                    r.bits & (BIT_QUARTER | (255 << SPECIES_SHIFT)),
                    cells,
                ),
            )
        })
        .collect()
}
fn marks(image: &FeedImage) -> BTreeMap<u32, (u32, Option<StyleKey>)> {
    // These fixtures use keyed ground/carcass marks; tile vines are disabled.
    image
        .marks
        .iter()
        .map(|(&cell, &word)| {
            let style = image.styles.get(mark_a(word) as usize).copied().flatten();
            (cell, (word & !(255 << 16), style))
        })
        .collect()
}

#[test]
fn rf_independent_live_image_at_one_and_ten_ticks() {
    for topology in [Topology::Ring, Topology::Torus] {
        for speed in [1, 10] {
            let mut w = world(topology);
            let mut f = Flora::new(FloraConfig::default());
            plant(&mut f, &w, 0, 0);
            plant(&mut f, &w, 23, 7);
            let a = Fauna::new(FaunaConfig::default());
            let cfg = config(&w);
            let lib = models(&w);
            let (mut enc, mut feed, mut image) = (
                Encoder::new(&cfg, lib.clone()).unwrap(),
                producer(),
                FeedImage::default(),
            );
            let mut saw_carcass = false;
            for frame in 0..9 {
                match frame {
                    1 => {
                        w.apply(Command::RainPulse {
                            volume_m3: w.config().voxel_volume() * 5.0,
                        });
                    }
                    2 => {
                        w.apply(Command::SetMaterial {
                            x: -1,
                            y: 3,
                            z: 0,
                            material: Material::Air,
                        });
                    }
                    3 => {
                        w.apply(Command::SetMaterial {
                            x: -1,
                            y: 3,
                            z: 0,
                            material: Material::Rock,
                        });
                    }
                    4 => {
                        plant(&mut f, &w, 12, 4);
                    }
                    5 => {
                        assert!(f.apply(&w, PlantCommand::Clear { x: 0, z: 0 }));
                    }
                    6 => {
                        let site = Site { x: 0, y: 3, z: 7 };
                        assert!(f.deposit(
                            site,
                            Deposit {
                                kind: DepositKind::Carrion,
                                organic: 3.0,
                                mineral: 0.2,
                                energy: 3.0
                            }
                        ));
                        assert!(f.lay_carcass(
                            site,
                            Carcass {
                                lineage: Founder::Browser.index() as u8,
                                heading_rad: 0.7,
                                organic: 3.0
                            }
                        ));
                    }
                    8 => {
                        f.take_carrion(Site { x: 0, y: 3, z: 7 }, f64::MAX);
                    }
                    _ => {}
                }
                if frame != 0 {
                    for _ in 0..speed {
                        w.set_wall_clock(Some(123456.0 + w.tick() as f64 * cubarium_voxel::DT));
                        w.step_with(1);
                    }
                }
                let now = f64::from(frame) * 0.1;
                let packet = post(&mut enc, &mut feed, &w, &f, &a, now);
                if frame == 6 {
                    saw_carcass |= packet.marks.words.iter().any(|w| w & MARK_OVER_PLANTS != 0);
                }
                image.apply(&packet);
                lanes_match_world(&image, &w);
                let mut fresh = Encoder::new(&cfg, lib.clone()).unwrap();
                let oracle_packet = post(&mut fresh, &mut producer(), &w, &f, &a, now);
                let mut oracle = FeedImage::default();
                oracle.apply(&oracle_packet);
                assert_eq!(
                    plants(&image),
                    plants(&oracle),
                    "plants {topology:?}, {speed}x, post {frame}"
                );
                assert_eq!(
                    marks(&image),
                    marks(&oracle),
                    "marks {topology:?}, {speed}x, post {frame}"
                );
                if frame == 0 {
                    assert!(post(&mut enc, &mut feed, &w, &f, &a, now).is_empty());
                }
            }
            assert!(saw_carcass, "fixture exercised carcass marks");
        }
    }
}

#[test]
fn rf_independent_slots_wait_for_the_longer_fade() {
    let w = world(Topology::Ring);
    let mut f = Flora::new(FloraConfig::default());
    let first = plant(&mut f, &w, 0, 0);
    let survivor = plant(&mut f, &w, 12, 4);
    let a = Fauna::new(FaunaConfig::default());
    let mut cfg = config(&w);
    cfg.foliage_fade_s = 0.25;
    cfg.light.colour_fade_s = 1.5;
    let (mut e, mut feed) = (Encoder::new(&cfg, models(&w)).unwrap(), producer());
    post(&mut e, &mut feed, &w, &f, &a, 0.0);
    let old = e.slots().get(first).unwrap();
    let stable = e.slots().get(survivor).unwrap();
    assert!(f.apply(&w, PlantCommand::Clear { x: 0, z: 0 }));
    let p = post(&mut e, &mut feed, &w, &f, &a, 0.1);
    assert!(p.upserts.iter().any(|r| r.slot == old && r.leaving()));
    let second = plant(&mut f, &w, 3, 2);
    post(&mut e, &mut feed, &w, &f, &a, 0.2);
    assert_ne!(e.slots().get(second), Some(old));
    let end = 0.1 + cfg.foliage_fade_s.max(f64::from(cfg.light.colour_fade_s));
    assert!(
        !post(&mut e, &mut feed, &w, &f, &a, end - 0.001)
            .removes
            .contains(&old)
    );
    assert_eq!(e.slots().get(first), Some(old));
    assert!(
        post(&mut e, &mut feed, &w, &f, &a, end)
            .removes
            .contains(&old)
    );
    assert_eq!(e.slots().get(first), None);
    let third = plant(&mut f, &w, 20, 6);
    post(&mut e, &mut feed, &w, &f, &a, end + 0.1);
    assert_eq!(e.slots().get(third), Some(old), "lowest free slot reused");
    assert_eq!(e.slots().get(survivor), Some(stable));
}

#[test]
fn rf_independent_fill_band_suppresses_only_invisible_changes() {
    let w = world(Topology::Ring);
    let mut fc = FloraConfig::default();
    // Keep canopy-disc transmission fixed while testing drawn-cell fill bands.
    fc.light_extinction_k = 0.0;
    fc.species_mut(Species::Bloomcrown)
        .foliage_state_below
        .clear();
    let mut f = Flora::new(fc);
    let id = plant(&mut f, &w, 12, 4);
    let a = Fauna::new(FaunaConfig::default());
    let cfg = config(&w);
    let mut e = Encoder::new(&cfg, models(&w)).unwrap();
    let initial = e.encode(&w.view(), f.view(), a.view(), FieldDelta::default(), 0.0);
    let r = initial.upserts.iter().find(|r| r.stand_id() == id).unwrap();
    let mut thresholds: Vec<f64> = e.shapes().shapes[r.shape as usize]
        .cells
        .iter()
        .filter_map(|c| match Tag::from_byte(c.tag) {
            Some(Tag::Foliage(l) | Tag::Drape(l)) => Some(model::keep_threshold(id, c.offset, l)),
            _ => None,
        })
        .filter(|&f| f > 0.0 && f < 1.0)
        .collect();
    thresholds.extend([0.0, 1.0]);
    thresholds.sort_by(f64::total_cmp);
    thresholds.dedup();
    let band = thresholds
        .windows(3)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
        .expect("model has thinning thresholds");
    let (lo, hi, next) = (band[0], band[1], band[2]);
    let mut s = *f.view().stands.iter().find(|s| s.id == id).unwrap();
    let capacity =
        cubarium_session::view_state::foliage_layers(&s, f.config().species(s.species)).1;
    let total = f.config().species(s.species).alpha * s.wood;
    let mut encode_fill = |fill: f64| {
        s.foliage = total * fill;
        for (v, cap) in s.layer_stock.iter_mut().zip(capacity) {
            *v = cap * fill;
        }
        let mut v = f.view();
        v.stands = std::slice::from_ref(&s);
        v.crowns = CrownCache::none();
        e.encode(&w.view(), v, a.view(), FieldDelta::default(), 0.0)
    };
    assert_eq!(encode_fill((lo + hi) / 2.0).upserts.len(), 1);
    assert!(
        encode_fill((lo + 3.0 * hi) / 4.0).upserts.is_empty(),
        "fill stayed inside the same drawn-cell band"
    );
    assert_eq!(
        encode_fill((hi + next) / 2.0).upserts.len(),
        1,
        "crossed a cell's threshold"
    );
}

// A deliberately small receiver model, driven by fixture operations rather than
// Encoded::absorb or FeedImage::apply. Repeated keys, zero marks, slot reuse and
// removal/upsert conflicts are generated in every seeded state-machine run.
const N: usize = 12;
fn base() -> FeedImage {
    FeedImage {
        material: vec![0; N],
        water: vec![0; N],
        pore: vec![0; N],
        ..Default::default()
    }
}
fn record(slot: u32, id: u64, value: u32) -> Instance {
    Instance {
        slot,
        id: split_id(id),
        bits: BIT_ALIVE,
        anchor: value,
        ..Default::default()
    }
}
struct Whole(FeedImage);
fn whole_lane(vals: &[u8]) -> Lane {
    Lane {
        cells: Vec::new(),
        vals: vals.to_vec(),
        whole: true,
    }
}
impl WholeImages for Whole {
    fn material(&self) -> Option<Lane> {
        Some(whole_lane(&self.0.material))
    }
    fn water(&self) -> Option<Lane> {
        Some(whole_lane(&self.0.water))
    }
    fn pore(&self) -> Option<Lane> {
        Some(whole_lane(&self.0.pore))
    }
    fn marks(&self) -> Option<MarkList> {
        let ordered: BTreeMap<_, _> = self.0.marks.iter().map(|(&c, &w)| (c, w)).collect();
        Some(MarkList {
            cells: ordered.keys().copied().collect(),
            words: ordered.values().copied().collect(),
            whole: true,
        })
    }
    fn instances(&self) -> Option<(Vec<Instance>, Vec<(u32, u64)>)> {
        let ordered: BTreeMap<_, _> = self.0.instances.iter().map(|(&s, &r)| (s, r)).collect();
        Some((
            ordered.values().copied().collect(),
            ordered.values().map(|r| (r.slot, r.stand_id())).collect(),
        ))
    }
}
fn packet(generation: u64, lists: Encoded) -> Box<Prepared> {
    let mut p = Prepared::bare(generation, Vec::new(), Carried::default());
    p.tick = lists.tick;
    p.lists = Some(Box::new(lists));
    Box::new(p)
}
fn random(state: &mut u64, n: u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 32) % n
}
fn change(model: &mut FeedImage, cell: u32, step: u64) -> Encoded {
    let byte = (step % 251 + 1) as u8;
    let word = if step % 3 == 0 {
        0
    } else {
        MARK_PRESENT | (byte as u32) << 8
    };
    let i = cell as usize;
    model.material[i] = byte;
    model.water[i] = byte.wrapping_add(1);
    model.pore[i] = byte.wrapping_add(2);
    if word == 0 {
        model.marks.remove(&cell);
    } else {
        model.marks.insert(cell, word);
    }
    let lane = |val| Lane {
        cells: vec![cell],
        vals: vec![val],
        whole: false,
    };
    let mut p = Encoded {
        tick: step,
        material: lane(model.material[i]),
        fields: FieldDelta {
            water: lane(model.water[i]),
            pore: lane(model.pore[i]),
        },
        marks: MarkList {
            cells: vec![cell],
            words: vec![word],
            whole: false,
        },
        ..Default::default()
    };
    let slot = cell % 3;
    if step % 2 == 0 {
        model.instances.remove(&slot);
        model.slots.remove(&slot);
        p.removes.push(slot);
    } else {
        let r = record(slot, step + 100, byte as u32);
        model.instances.insert(slot, r);
        model.slots.insert(slot, r.stand_id());
        p.upserts.push(r);
        p.slots.push((slot, r.stand_id()));
    }
    p
}
fn adopt(
    h: &Handover,
    p: Box<Prepared>,
    adopted: &mut u64,
    image: &mut FeedImage,
    expected: &[FeedImage],
) {
    assert_eq!(p.base, *adopted);
    image.apply(p.lists.as_ref().unwrap());
    assert_eq!(
        *image, expected[p.seq as usize],
        "adopted sequence {}",
        p.seq
    );
    *adopted = p.seq;
    h.recycle(p);
}

#[test]
fn rf_independent_seeded_handover_model_property() {
    let mut actions = [0; 6];
    for seed in 1..=32 {
        let h = Handover::default();
        h.reset(1, (N as u32, 1, 1));
        let (mut model, mut image) = (base(), base());
        let mut expected = vec![model.clone()];
        let (mut held, mut adopted, mut rng) = (None, 0, seed);
        for _ in 0..120 {
            let action = random(&mut rng, 6) as usize;
            actions[action] += 1;
            match action {
                0 | 1 => {
                    let cell = random(&mut rng, N as u64) as u32;
                    let p = change(&mut model, cell, expected.len() as u64);
                    expected.push(model.clone());
                    h.publish_feed(packet(1, p), usize::MAX, &Whole(model.clone()));
                }
                2 if held.is_none() => {
                    held = h.take(1, adopted);
                }
                3 => {
                    if let Some(p) = held.take() {
                        h.give_back(p);
                    }
                }
                4 => {
                    if let Some(p) = held.take().or_else(|| h.take(1, adopted)) {
                        adopt(&h, p, &mut adopted, &mut image, &expected);
                    }
                }
                _ => {} // A skipped frame may also keep a taken packet while publishes continue.
            }
        }
        if let Some(p) = held.take() {
            h.give_back(p);
        }
        while let Some(p) = h.take(1, adopted) {
            adopt(&h, p, &mut adopted, &mut image, &expected);
        }
        assert_eq!(
            adopted as usize,
            expected.len() - 1,
            "seed {seed}: drain reaches newest"
        );
        assert_eq!(image, model, "seed {seed}");
    }
    assert!(actions.iter().all(|&n| n > 0));
}

#[test]
fn rf_independent_all_cap_kinds_alone_and_after_merge() {
    for kind in 0..5 {
        for merged in [false, true] {
            let mut model = base();
            let mut packets = Vec::new();
            for cell in 0..3 {
                let mut p = Encoded::default();
                let lane = Lane {
                    cells: vec![cell],
                    vals: vec![cell as u8 + 1],
                    whole: false,
                };
                match kind {
                    0 => {
                        model.material[cell as usize] = lane.vals[0];
                        p.material = lane;
                    }
                    1 => {
                        model.water[cell as usize] = lane.vals[0];
                        p.fields.water = lane;
                    }
                    2 => {
                        model.pore[cell as usize] = lane.vals[0];
                        p.fields.pore = lane;
                    }
                    3 => {
                        let word = MARK_PRESENT | cell + 1;
                        model.marks.insert(cell, word);
                        p.marks = MarkList {
                            cells: vec![cell],
                            words: vec![word],
                            whole: false,
                        };
                    }
                    _ => {
                        let r = record(cell, cell as u64 + 40, cell);
                        model.instances.insert(cell, r);
                        model.slots.insert(cell, r.stand_id());
                        p.upserts.push(r);
                        p.slots.push((cell, r.stand_id()));
                    }
                }
                packets.push(p);
            }
            let mut together = packets[1].clone();
            together.absorb(packets[0].clone());
            assert_eq!(
                together.cap(2, &Whole(model.clone())),
                0,
                "exactly cap stays listed"
            );
            let h = Handover::default();
            h.reset(1, (N as u32, 1, 1));
            if merged {
                for p in packets {
                    h.publish_feed(packet(1, p), 2, &Whole(model.clone()));
                }
            } else {
                let mut all = packets.pop().unwrap();
                all.absorb(together);
                h.publish_feed(packet(1, all), 2, &Whole(model.clone()));
            }
            let p = h.take(1, 0).unwrap();
            let l = p.lists.as_ref().unwrap();
            assert!(
                match kind {
                    0 => l.material.whole,
                    1 => l.fields.water.whole,
                    2 => l.fields.pore.whole,
                    3 => l.marks.whole,
                    _ => l.instances_whole,
                },
                "kind {kind}, merged {merged}"
            );
            let mut image = base();
            // Replacement must clear stale receiver-only entries, not just append the whole list.
            if kind == 3 {
                image.marks.insert(11, MARK_PRESENT);
            }
            if kind == 4 {
                image.instances.insert(11, record(11, 999, 0));
                image.slots.insert(11, 999);
            }
            image.apply(l);
            assert_eq!(image, model, "kind {kind}, merged {merged}");
        }
    }
}

#[test]
fn rf_independent_reset_rejects_waiting_returned_and_late_lists() {
    let h = Handover::default();
    h.reset(7, (N as u32, 1, 1));
    let mut old = base();
    let p = change(&mut old, 11, 1);
    h.publish_feed(packet(7, p.clone()), usize::MAX, &Whole(old.clone()));
    let returned = h.take(7, 0).unwrap();
    h.publish_feed(
        packet(7, change(&mut old, 10, 2)),
        usize::MAX,
        &Whole(old.clone()),
    );
    h.give_back(returned);
    h.reset(8, (N as u32, 1, 1));
    assert!(h.take(7, 0).is_none());
    assert!(h.take(8, 0).is_none());
    h.give_back(packet(7, p.clone()));
    h.publish_feed(packet(7, p), usize::MAX, &Whole(old));
    assert!(h.take(8, 0).is_none());
    let mut newest = base();
    let p = change(&mut newest, 0, 3);
    h.publish_feed(packet(8, p), usize::MAX, &Whole(newest.clone()));
    let p = h.take(8, 0).unwrap();
    assert_eq!((p.base, p.seq), (0, 1));
    let mut image = base();
    image.apply(p.lists.as_ref().unwrap());
    assert_eq!(image, newest);
}

#[test]
fn rf_independent_snapshot_refills_keep_earlier_changes() {
    for topology in [Topology::Ring, Topology::Torus] {
        let mut w = world(topology);
        let mut f = Flora::new(FloraConfig::default());
        plant(&mut f, &w, 23, 7);
        let a = Fauna::new(FaunaConfig::default());
        let cfg = config(&w);
        let lib = models(&w);
        let (mut direct, mut from_snap) = (
            Encoder::new(&cfg, lib.clone()).unwrap(),
            Encoder::new(&cfg, lib).unwrap(),
        );
        let (mut df, mut sf) = (producer(), producer());
        let mut copier = SnapshotCopier::new(1);
        let mut snap = PackSnapshot::default();
        let (mut want, mut got) = (FeedImage::default(), FeedImage::default());
        for round in 0..3 {
            for refill in 0..3 {
                let x = (round * 3 + refill) as i64;
                w.apply(Command::AddWater {
                    x,
                    y: 17,
                    z: 0,
                    volume_m3: w.config().voxel_volume() * 0.75,
                });
                w.apply(Command::SetMaterial {
                    x,
                    y: 3,
                    z: 7,
                    material: if refill % 2 == 0 {
                        Material::Rock
                    } else {
                        Material::Air
                    },
                });
                // The direct receiver sees every post; the snapshot is refilled twice
                // before the encoder can take it. All three disjoint edits must survive.
                want.apply(&post(&mut direct, &mut df, &w, &f, &a, 0.0));
                copier.fill_scene(&w.view(), f.view(), a.view(), &mut sf, &mut snap);
            }
            got.apply(&from_snap.encode_snapshot(&mut snap, 0.0));
            assert_eq!(got, want, "round {round}, {topology:?}");
            lanes_match_world(&got, &w);
        }
    }
}
