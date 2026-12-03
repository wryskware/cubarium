//! SIM2RENDER-TESTS: the independent pass's checks that packing by change gives the renderer
//! what packing everything gives it.
//!
//! The requirement (the package's brief): for the same simulation the renderer receives the same
//! content as before. Change-driven packing fails by staleness, so every check here holds the
//! change path against a reference that packs everything from scratch at that moment:
//! - the live scene copy ([`SnapshotCopier::fill_live_scene`], following each snapshot's own
//!   journal cursor) against the live layer itself;
//! - the change-following encoder (sparse marks, reused glow packet) against a second encoder
//!   fed a dense copy ([`SnapshotCopier::fill_scene`]) with [`Encoder::set_sparse`] off, which
//!   walks every site and rebuilds the glow every packet;
//! - the colony host lookup by hinted site against a plain search by id.
//!
//! Two fields are left out of the flora comparison: a stand's drink receipt (`water_m3`) and a
//! ground entry's `fragmented_s`. The plant journal does not list them (`touched.rs`'s module
//! note), and no renderer code reads them (`grep` over `crates/cubarium/src`,
//! `crates/cubarium-session/src` and `crates/cubarium-gpu/src` finds them only in constructors).
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::encode::{Encoded, MarkGlow};
use cubarium_voxel_flora::{CoveredFace, SpurPhase};

/// A small fixed-seed generator (splitmix64): every failure replays from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// What a renderer can be given of a flora layer: stands, ground, covered faces and burrs, with
/// the two unjournalled observation fields zeroed (module note).
#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    stands: Vec<Stand>,
    ground: Vec<Ground>,
    faces: Vec<Option<CoveredFace>>,
    burrs: Vec<cubarium_voxel_flora::Burr>,
}

fn drawn(v: FloraView<'_>) -> Drawn {
    let mut stands = v.stands.to_vec();
    stands.iter_mut().for_each(|s| s.water_m3 = 0.0);
    let mut ground = v.ground.to_vec();
    ground.iter_mut().for_each(|g| g.fragmented_s = 0.0);
    let faces = (0..v.cover.face_count()).map(|i| v.cover.in_slot(i).copied()).collect();
    Drawn { stands, ground, faces, burrs: v.burrs.to_vec() }
}

fn first_difference(a: &Drawn, b: &Drawn) -> String {
    if a.stands.len() != b.stands.len() {
        return format!("stand counts {} and {}", a.stands.len(), b.stands.len());
    }
    if let Some(i) = a.stands.iter().zip(&b.stands).position(|(x, y)| x != y) {
        return format!("stand {i}: {:?} vs {:?}", a.stands[i], b.stands[i]);
    }
    if a.ground != b.ground {
        let i = a.ground.iter().zip(&b.ground).position(|(x, y)| x != y);
        return format!("ground (counts {} and {}), first differing entry {i:?}", a.ground.len(), b.ground.len());
    }
    if a.faces != b.faces {
        return "covered faces".into();
    }
    if a.burrs != b.burrs {
        return "burrs".into();
    }
    "nothing".into()
}

fn assert_copy_is_live(snap: &PackSnapshot, flora: &Flora, label: &str) {
    let (got, want) = (drawn(snap.scene_views().1), drawn(flora.view()));
    assert!(got == want, "{label}: the live copy is stale: {}", first_difference(&got, &want));
}

// ------------------------------------------------------------------ 1. per-snapshot journals

/// **A live copy left behind until the journal can no longer answer for it, or handed another
/// flora (a load, earlier or at the same tick), still equals the live layer.** One copier fills
/// two buffers as the hosted post does: A every tick, B now and then. Between B's fills the
/// layer moves by spread plant steps (births, deaths, splices), takes, deposits on new sites and
/// vine visits. B is filled once a few ticks behind (the journal answers: the change path is
/// taken) and once after the journal stopped answering for its cursor (the dense fallback must
/// take over, never a partial replay). Then the layer is replaced by a clone of an earlier save
/// and by a clone at the same tick with other content.
#[test]
fn a_live_copy_behind_the_journal_or_after_a_load_still_equals_the_live_layer() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut feed = producer();
    let mut copier = SnapshotCopier::new(0);
    let (mut a, mut b) = (PackSnapshot::default(), PackSnapshot::default());
    let mut rng = Rng(0x5172);
    let nudge = |flora: &mut Flora, rng: &mut Rng| {
        let v = flora.view();
        let s = (!v.stands.is_empty()).then(|| v.stands[rng.below(v.stands.len() as u64) as usize]);
        let face = (v.cover.face_count() > 0).then(|| v.cover.in_slot(rng.below(v.cover.face_count() as u64) as usize).map(|f| f.face)).flatten();
        let fresh = Site { x: rng.below(40) as u32, y: 3, z: rng.below(10) as u32 };
        match rng.below(4) {
            0 => { if let Some(s) = s { flora.take_foliage(s.site, s.foliage * 0.3); } }
            1 => { flora.deposit(fresh, Deposit { kind: DepositKind::Litter, organic: 1e-3, mineral: 0.0, energy: 1e-3 }); }
            2 => { if let Some(f) = face { flora.visit_face(f); } }
            _ => {}
        }
    };
    let mut post = |copier: &mut SnapshotCopier, snap: &mut PackSnapshot, world: &World, flora: &Flora| {
        copier.fill_live_scene(&world.view(), flora, &fauna, &mut feed, snap);
        snap.take_feed();
    };
    post(&mut copier, &mut a, &world, &flora);
    post(&mut copier, &mut b, &world, &flora);

    // B a few ticks behind: the journal still answers for its cursor.
    for k in 0..4 {
        tick(&mut flora, &mut world);
        nudge(&mut flora, &mut rng);
        post(&mut copier, &mut a, &world, &flora);
        assert_copy_is_live(&a, &flora, &format!("A, short lag tick {k}"));
    }
    let cursor = b.scene_cursor.expect("a live fill keeps its cursor");
    assert!(flora.view().touched_since(cursor).is_some_and(|t| !t.is_empty()), "fixture: the journal answers for B a few ticks behind, with changes");
    post(&mut copier, &mut b, &world, &flora);
    assert_copy_is_live(&b, &flora, "B, a few ticks behind");

    // B left behind until the journal no longer answers for it.
    let cursor = b.scene_cursor.expect("a live fill keeps its cursor");
    let mut lost = None;
    for k in 0..240 {
        tick(&mut flora, &mut world);
        nudge(&mut flora, &mut rng);
        post(&mut copier, &mut a, &world, &flora);
        assert_copy_is_live(&a, &flora, &format!("A, long lag tick {k}"));
        if flora.view().touched_since(cursor).is_none() {
            lost = Some(k);
            break;
        }
    }
    assert!(lost.is_some(), "fixture: the journal stops answering for a cursor left behind");
    // A few more ticks past the loss, so B's buffer and the live list differ in length and order.
    for _ in 0..3 {
        tick(&mut flora, &mut world);
        nudge(&mut flora, &mut rng);
    }
    post(&mut copier, &mut b, &world, &flora);
    assert_copy_is_live(&b, &flora, "B, after the journal lost its cursor");

    // A load of an earlier save between posts: another flora, at an earlier tick.
    let earlier = flora.clone();
    for _ in 0..5 {
        tick(&mut flora, &mut world);
        nudge(&mut flora, &mut rng);
        post(&mut copier, &mut a, &world, &flora);
    }
    flora = earlier;
    post(&mut copier, &mut a, &world, &flora);
    assert_copy_is_live(&a, &flora, "A, after loading an earlier save");
    for k in 0..3 {
        tick(&mut flora, &mut world);
        nudge(&mut flora, &mut rng);
        post(&mut copier, &mut a, &world, &flora);
        assert_copy_is_live(&a, &flora, &format!("A, tick {k} after the load"));
    }

    // A load at the same tick with other content: every stand bitten, a new ground site.
    let mut other = flora.clone();
    let sites: Vec<Site> = other.view().stands.iter().map(|s| s.site).collect();
    for site in sites {
        let foliage = other.view().stand_at(site).map_or(0.0, |s| s.foliage);
        other.take_foliage(site, foliage * 0.5);
    }
    other.deposit(Site { x: 39, y: 3, z: 9 }, Deposit { kind: DepositKind::Litter, organic: 1e-2, mineral: 0.0, energy: 1e-2 });
    assert_eq!(other.view().tick, flora.view().tick, "fixture: the same tick");
    flora = other;
    post(&mut copier, &mut a, &world, &flora);
    assert_copy_is_live(&a, &flora, "A, after a load at the same tick");
    post(&mut copier, &mut b, &world, &flora);
    assert_copy_is_live(&b, &flora, "B, after a load at the same tick");
}

// ------------------------------------------------------------------ 2. colony host lookup

/// **The colony's host lookup by hinted site finds exactly the stand a search by id finds**,
/// whatever the hint: the host's own site, a site where another stand now stands (the host
/// died and was replaced there by another id, or moved in the dense order), an empty site, or
/// none. A wrong answer would draw a trail on another stand's crown and trunk (and size the
/// colony's leaf by another stand in the simulation). Stand lists are real stands from the busy
/// fixture with their ids reshuffled, several to a site, sorted by site as the layer keeps them.
#[test]
fn the_hinted_host_lookup_finds_what_a_search_by_id_finds_for_any_hint() {
    let (_, flora) = busy(20);
    let base: Vec<Stand> = flora.view().stands.to_vec();
    assert!(base.len() >= 20, "fixture: enough stands");
    let mut rng = Rng(0xC010);
    let mut queries = 0;
    let mut replaced_at_hint = 0;
    for round in 0..60 {
        // Shuffle identities, put several stands on some sites, drop a few (dead hosts).
        let mut list = base.clone();
        let n = list.len();
        for i in 0..n {
            let j = rng.below(n as u64) as usize;
            let id = list[i].id;
            list[i].id = list[j].id;
            list[j].id = id;
        }
        for _ in 0..rng.below(6) {
            let (i, j) = (rng.below(n as u64) as usize, rng.below(n as u64) as usize);
            list[i].site = list[j].site;
        }
        let dead: Vec<u64> = (0..rng.below(4)).map(|_| list[rng.below(n as u64) as usize].id).collect();
        list.retain(|s| !dead.contains(&s.id));
        list.sort_by_key(|s| s.site);
        let view = FloraView { stands: &list, ..flora.view() };
        let ids: Vec<u64> = base.iter().map(|s| s.id).collect();
        for _ in 0..40 {
            let id = ids[rng.below(ids.len() as u64) as usize];
            let hint = match rng.below(4) {
                0 => list.iter().find(|s| s.id == id).map(|s| s.site),
                1 => Some(list[rng.below(list.len() as u64) as usize].site),
                2 => Some(Site { x: 1000, y: 0, z: 0 }),
                _ => None,
            };
            let want = list.iter().find(|s| s.id == id);
            let got = view.stand_by_id_near(id, hint);
            assert!(
                match (got, want) {
                    (Some(g), Some(w)) => std::ptr::eq(g, w),
                    (None, None) => true,
                    _ => false,
                },
                "round {round}: id {id} hint {hint:?}: got {:?}, a search by id finds {:?}",
                got.map(|s| (s.id, s.site)),
                want.map(|s| (s.id, s.site)),
            );
            queries += 1;
            replaced_at_hint += u32::from(hint.is_some_and(|h| view.stands_on(h).iter().any(|s| s.id != id)));
        }
    }
    assert!(queries > 2000 && replaced_at_hint > 200, "fixture: hints at sites another stand holds ({replaced_at_hint} of {queries})");
}

// ------------------------------------------------------------------ 3. shared buffers

/// **A packet still holding the simulation's shared buffers keeps its own content while the
/// simulation moves on, and lets them go when released.** A live post is held while the
/// simulation adds a body, steps its animals, opens and drains vine flowers and steps its plants;
/// the held packet's roster, clutches, larvae, colony events, burrs and covered faces must stay
/// what they were at the post (no aliasing of a buffer the simulation later writes), and once
/// the packet is released (what the pack thread does with a spent buffer) the simulation must be
/// the only holder again, so its next write does not keep a second copy alive.
#[test]
fn a_held_packet_keeps_its_content_while_the_sim_moves_and_lets_go_when_released() {
    use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};
    let (mut world, mut flora) = busy_at(20, 0.25);
    let mut fauna = Fauna::new(FaunaConfig::default());
    for x in [3, 9, 27] {
        assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder { x, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    }
    let mut feed = producer();
    let mut copier = SnapshotCopier::new(0);
    let mut snap = PackSnapshot::default();
    copier.fill_live_scene(&world.view(), &flora, &fauna, &mut feed, &mut snap);
    type Held = (Vec<cubarium_voxel_fauna::Animal>, Vec<cubarium_voxel_fauna::Clutch>, usize, Drawn);
    let freeze = |snap: &PackSnapshot| -> Held {
        let (_, f, a) = snap.scene_views();
        (a.animals.to_vec(), a.clutches.to_vec(), a.colony_events.len(), drawn(f))
    };
    let held = freeze(&snap);
    assert_eq!(Arc::strong_count(&flora.shared_cover()), 2,
        "even while the packet is held, only the live layer and this probe own the stepping cover");
    let larvae_before = format!("{:?}", snap.scene_views().2.larvae);
    let faces: Vec<Face> = {
        let v = flora.view();
        (0..v.cover.face_count()).filter_map(|i| v.cover.in_slot(i).map(|f| f.face)).collect()
    };
    assert!(!faces.is_empty() && held.0.len() == 3, "fixture: vines and three bodies");

    // The simulation moves on: a body added, animals stepped, flowers opened and drained, plants.
    assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder { x: 15, z: 2, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 1.0 }));
    let full = flora.config().latticevine.nectar_per_flower();
    for (k, &f) in faces.iter().enumerate() {
        assert!(flora.set_spur(f, SpurPhase::Flower, full * (0.5 + 0.1 * k as f64)), "fixture: a flower opens");
    }
    flora.take_nectar(faces[0], full * 0.2);
    for _ in 0..6 {
        tick(&mut flora, &mut world);
        fauna.step(&world, &mut flora);
    }
    let moved = freeze_live(&flora, &fauna);
    assert!(moved.0 != held.0 && moved.3.faces != held.3.faces, "fixture: the roster and the cover moved");

    let now = freeze(&snap);
    assert!(now.0 == held.0, "the held packet's roster changed under it");
    assert!(now.1 == held.1, "the held packet's clutches changed under it");
    assert_eq!(now.2, held.2, "the held packet's colony events changed under it");
    assert!(now.3.faces == held.3.faces, "the held packet's covered faces changed under it");
    assert!(now.3.burrs == held.3.burrs, "the held packet's burrs changed under it");
    assert_eq!(format!("{:?}", snap.scene_views().2.larvae), larvae_before, "the held packet's larvae changed under it");

    // Released: the simulation is the only holder of every shared buffer again.
    snap.release_scene();
    let (cover, burrs, inputs) = (flora.shared_cover(), flora.shared_burrs(), fauna.render_inputs());
    assert_eq!(Arc::strong_count(&cover), 2, "cover: the live layer and this probe only");
    assert_eq!(Arc::strong_count(&burrs), 2, "burrs: the live layer and this probe only");
    assert_eq!(Arc::strong_count(&inputs.animals), 2, "roster: the live layer and this probe only");
    assert_eq!(Arc::strong_count(&inputs.clutches), 2, "clutches: the live layer and this probe only");
    assert_eq!(Arc::strong_count(&inputs.larvae), 2, "larvae: the live layer and this probe only");
    assert_eq!(Arc::strong_count(&inputs.events), 2, "colony events: the live layer and this probe only");
}

fn freeze_live(flora: &Flora, fauna: &Fauna) -> (Vec<cubarium_voxel_fauna::Animal>, Vec<cubarium_voxel_fauna::Clutch>, usize, Drawn) {
    let a = fauna.view();
    (a.animals.to_vec(), a.clutches.to_vec(), a.colony_events.len(), drawn(flora.view()))
}

// ------------------------------------------------------------------ 4. marks, film, seeds, glow

/// The pair: `change` follows each live snapshot's description and may reuse its glow packet;
/// `dense` walks everything and builds the glow every packet. Lit, emissive, eased glow with
/// nectar levels and a fade short enough to finish inside the run (every value set here).
/// Animals stamped (REMAINS-MODEL): only then are the dead bodies marks the two must agree on
/// (drawn as figures they are no mark at all, and the carcass steps would test nothing).
fn lit_pair(world: &World, tiles: bool) -> (Encoder, Encoder, VoxelConfig, Arc<ModelLibrary>) {
    let mut cfg = encoder_config(world);
    cfg.figures.animals = crate::voxel::figure::AnimalDraw::Stamped;
    cfg.light.emission = true;
    cfg.light.emit_fade_s = 0.4;
    cfg.light.flower_nectar_glow = true;
    let lib = models(world);
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
    let mut change = Encoder::new(&cfg, lib.clone()).unwrap();
    let mut dense = Encoder::new(&cfg, lib.clone()).unwrap();
    for (e, sparse) in [(&mut change, true), (&mut dense, false)] {
        e.set_vine_tiles(tiles);
        e.set_pool(Some(pool.clone()));
        e.set_sparse(sparse);
    }
    (change, dense, cfg, lib)
}

#[derive(Debug, Default)]
struct Seen {
    posts: u32,
    sparse_ground: u32,
    reused: u32,
    rebuilt: u32,
    glowing: u32,
    eased: u32,
    carcass_pairs: u32,
    seed_faded_quietly: u32,
    film_sites: u32,
    jumps: u32,
}

/// **The change path draws what the dense path draws, frame after frame**, over long random
/// sequences on the busy fixture with vine flowers lit: plant ticks, nectar takes (stock-only
/// cover edits), flowers opening and closing, vine visits, bites, litter, carcasses laid side by
/// side (overlapping bodies) and on a site changed twice in one post, seed landings that fade
/// as the clock passes, posts skipped, quiet posts, and frame-clock jumps forward and back.
/// After every post the two receivers must hold the same marks (by style), instances, slots,
/// shapes, rows and fields, and the two glow packets must give the same sources and emitter
/// cells at the packet's time and later frame times. Expectation: the dense encoder is the
/// reference by construction (everything packed from scratch). The run must reuse the glow
/// packet on some posts and rebuild it on others, with eased emitters present, or a green run
/// proves nothing.
#[test]
fn change_packing_draws_what_dense_packing_draws_through_random_edits_and_clock_jumps() {
    let mut total = Seen::default();
    for (seed, tiles) in [(11u64, true), (12, false), (13, true)] {
        let s = run_render_sequence(seed, tiles, 180, |_, _, _| {});
        eprintln!("seed {seed} tiles {tiles}: {s:?}");
        total.posts += s.posts;
        total.sparse_ground += s.sparse_ground;
        total.reused += s.reused;
        total.rebuilt += s.rebuilt;
        total.glowing += s.glowing;
        total.eased += s.eased;
        total.carcass_pairs += s.carcass_pairs;
        total.seed_faded_quietly += s.seed_faded_quietly;
        total.film_sites += s.film_sites;
        total.jumps += s.jumps;
    }
    eprintln!("total: {total:?}");
    assert!(total.reused > 20 && total.rebuilt > 20, "fixture: glow reused and rebuilt: {total:?}");
    assert!(total.glowing > 20 && total.eased > 20, "fixture: glow sources and eased emitters: {total:?}");
    assert!(total.sparse_ground > 20, "fixture: posts on the sparse ground-mark path: {total:?}");
    assert!(total.carcass_pairs > 0 && total.seed_faded_quietly > 0 && total.jumps > 0, "fixture: overlapping carcasses, seed fades on quiet posts, clock jumps: {total:?}");
}

/// One random sequence (the test above); `each` gets every post's two packets, the change
/// path's first, after the CPU checks.
fn run_render_sequence(seed: u64, tiles: bool, steps: u32, mut each: impl FnMut(Encoded, Encoded, &World)) -> Seen {
    let mut rng = Rng(seed);
    let (mut world, mut flora) = busy_at(20, 0.25);
    {
        let mut c = flora.config().clone();
        c.seed_mark_recent_s = 0.5;
        flora.set_config_rebinned(c);
    }
    world.set_wall_clock(Some(123456.0));
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (mut change, mut dense, _cfg, _lib) = lit_pair(&world, tiles);
    let (mut feed_c, mut feed_d) = (producer(), producer());
    let (mut copier_c, mut copier_d) = (SnapshotCopier::new(0), SnapshotCopier::new(0));
    let (mut snap_c, mut snap_d) = (PackSnapshot::default(), PackSnapshot::default());
    let (mut image_c, mut image_d) = (FeedImage::default(), FeedImage::default());
    let faces: Vec<Face> = {
        let v = flora.view();
        (0..v.cover.face_count()).filter_map(|i| v.cover.in_slot(i).map(|f| f.face)).collect()
    };
    let full = flora.config().latticevine.nectar_per_flower();
    // Open every flower at the start so the eased glow has emitters.
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Flower, full));
    }
    // REMAINS: a dead body of the first lineage, on the animal layer.
    let voxel_m = world.config().voxel_m;
    let carcass = |fauna: &mut Fauna, site: Site, heading: f64| {
        fauna.lay_remains(site, cubarium_voxel_fauna::Founder::ALL[0], 0.4, heading, voxel_m).is_some()
    };
    let mut seen = Seen::default();
    let mut now = 0.0f64;
    let mut last_glow: Option<Arc<MarkGlow>> = None;
    let mut seed_sites: Vec<Site> = Vec::new();
    for step in 0..steps {
        let label = format!("seed {seed} tiles {tiles} step {step}");
        match rng.below(100) {
            0..=24 => {
                for _ in 0..=rng.below(2) {
                    tick(&mut flora, &mut world);
                }
            }
            25..=34 => {
                let f = faces[rng.below(faces.len() as u64) as usize];
                flora.take_nectar(f, full * 0.15);
            }
            35..=39 => {
                let f = faces[rng.below(faces.len() as u64) as usize];
                let phase = if rng.chance(50) { SpurPhase::Flower } else { SpurPhase::Fruit };
                flora.set_spur(f, phase, full * (0.2 + 0.8 * rng.unit()));
            }
            40..=42 => {
                let f = faces[rng.below(faces.len() as u64) as usize];
                flora.visit_face(f);
            }
            43..=48 => {
                let stands = flora.view().stands;
                if !stands.is_empty() {
                    let s = stands[rng.below(stands.len() as u64) as usize];
                    flora.take_foliage(s.site, s.foliage * 0.4);
                }
            }
            49..=53 => {
                // A carcass, and another beside it: their bodies overlap.
                let site = Site { x: 2 + rng.below(30) as u32, y: 3, z: 1 + rng.below(8) as u32 };
                let side = Site { x: site.x + 1, ..site };
                let laid = carcass(&mut fauna, site, rng.unit() * 6.0) && carcass(&mut fauna, side, rng.unit() * 6.0);
                seen.carcass_pairs += u32::from(laid);
            }
            54..=57 => {
                // One site changed twice in one post: litter on, then a dead body laid on it.
                let site = Site { x: rng.below(40) as u32, y: 3, z: rng.below(10) as u32 };
                flora.deposit(site, Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.05 });
                carcass(&mut fauna, site, 0.5);
            }
            58..=62 => {
                let site = Site { x: rng.below(40) as u32, y: 3, z: rng.below(10) as u32 };
                let e = flora.config().species(Species::Bloomcrown).energy_density;
                if flora.deposit_seeds(site, Species::Bloomcrown, 0.02, 0.003, e * 0.02) {
                    seed_sites.push(site);
                }
            }
            63..=65 => {
                let ground = flora.view().ground;
                if let Some(g) = ground.iter().find(|g| g.film > 0.0) {
                    let site = g.site;
                    flora.take_film(site, 1e9);
                }
            }
            _ => {}
        }
        // The frame clock: on, or a jump forward past the ease's jump, or back (a load).
        match rng.below(100) {
            0..=2 => {
                now += 7.0;
                seen.jumps += 1;
            }
            3 => {
                now = (now - 3.0).max(0.0);
                seen.jumps += 1;
            }
            _ => now += 0.05 + 0.1 * rng.unit(),
        }
        if rng.chance(25) {
            continue; // a skipped post: changes accumulate
        }
        let seed_marks_before: Vec<bool> = {
            let (_, v, _) = snap_c.scene_views();
            seed_sites.iter().map(|&s| v.ground_at(s).is_some_and(|g| g.seed_mark(v.tick, v.config).is_some())).collect()
        };
        copier_c.fill_live_scene(&world.view(), &flora, &fauna, &mut feed_c, &mut snap_c);
        copier_d.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed_d, &mut snap_d);
        if let Some(c) = snap_c.flora_changes().and_then(|d| d.changes().cloned()) {
            if !c.ground_all {
                seen.sparse_ground += 1;
                // A seed mark that went out on a post whose changes do not name its site: only
                // the clock moved it.
                let (_, v, _) = snap_c.scene_views();
                seen.seed_faded_quietly += seed_sites
                    .iter()
                    .zip(&seed_marks_before)
                    .filter(|&(s, &was)| was && !c.ground.contains(s) && !v.ground_at(*s).is_some_and(|g| g.seed_mark(v.tick, v.config).is_some()))
                    .count() as u32;
            }
        }
        seen.film_sites += snap_c.scene_views().1.ground.iter().filter(|g| g.film > 0.0).count().min(1) as u32;
        let pc = change.encode_snapshot(&mut snap_c, now);
        let pd = dense.encode_snapshot(&mut snap_d, now);
        // The pack thread is done with the change path's buffer: release it, as hosted does.
        snap_c.release_scene();
        image_c.apply(&pc);
        image_d.apply(&pd);
        seen.posts += 1;
        assert_eq!(marks(&image_c), marks(&image_d), "{label}: marks");
        assert!(image_c.instances == image_d.instances, "{label}: instances");
        assert_eq!(image_c.slots, image_d.slots, "{label}: slots");
        assert!(image_c.shapes == image_d.shapes, "{label}: shapes");
        assert!(image_c.rows == image_d.rows, "{label}: colour rows");
        assert!(image_c.water == image_d.water && image_c.pore == image_d.pore && image_c.material == image_d.material, "{label}: fields");
        let (gc, gd) = (pc.glow.clone().expect("lit"), pd.glow.clone().expect("lit"));
        for later in [0.0, 0.1, 0.25, 0.6, 2.0] {
            let (a, b) = (gc.at(now + later), gd.at(now + later));
            assert!(a.0 == b.0, "{label}: glow sources at +{later} s ({} and {})", a.0.len(), b.0.len());
            assert!(a.1 == b.1, "{label}: glow emitter cells at +{later} s ({} and {})", a.1.len(), b.1.len());
        }
        let (sources, cells) = gc.at(now);
        seen.glowing += u32::from(!sources.is_empty());
        seen.eased += u32::from(!cells.is_empty());
        if last_glow.as_ref().is_some_and(|g| Arc::ptr_eq(g, &gc)) {
            seen.reused += 1;
        } else {
            seen.rebuilt += 1;
        }
        last_glow = Some(gc);
        each(pc, pd, &world);
    }
    seen
}

// ------------------------------------------------------------------ 5. on the device

/// **On the device, the GPU world fed the change path's packets holds and draws what the one
/// fed the dense path's packets does.** The random sequence above (vine flowers lit, bites,
/// carcasses side by side, seed landings fading, nectar takes, skipped posts, clock jumps) is
/// fed into two lit offscreen sinks; a few packets are staged together before a flip now and
/// then (frames that withheld). After each flip and its compose, the two GPU worlds' terrain
/// and mark lanes must be equal word for word, and at checkpoints the render core's pictures
/// of a fixed camera equal byte for byte. Skipped when no device opens.
#[test]
fn on_the_device_the_change_fed_world_draws_what_the_dense_fed_world_draws() {
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
    use crate::sink::gpu::voxel::{OffscreenOptions, VoxelGpuSink};
    let (world0, _) = busy_at(20, 0.25);
    let mut cfg = encoder_config(&world0);
    cfg.light.emission = true;
    cfg.light.emit_fade_s = 0.4;
    cfg.light.flower_nectar_glow = true;
    cfg.px_per_voxel = 4;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let c = cfg.sim.world.clone();
    let open = || -> Option<VoxelGpuSink<crate::sink::gpu::voxel::Offscreen>> {
        let proj = crate::sink::gpu::voxel::Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
        match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
            Ok(mut s) => {
                s.open_feed(&cfg, &c).expect("the GPU world");
                Some(s)
            }
            Err(e) => {
                eprintln!("skipped: no GPU device: {e:#}");
                None
            }
        }
    };
    let (Some(mut change), Some(mut dense)) = (open(), open()) else { return };
    let size = (120, 72);
    let view = CoreCamera::orthographic([20.0, 3.0, 6.0], 0.0, 85.0, 12.0).view(size);
    let look = CoreLook::default();
    let mut posts = 0u32;
    let mut pictures = 0u32;
    let mut rng = Rng(0xD3);
    run_render_sequence(12, false, 120, |pc, pd, world| {
        change.stage_lists(Box::new(pc));
        dense.stage_lists(Box::new(pd));
        posts += 1;
        // Now and then a frame withholds: the next flip carries several versions.
        if posts > 1 && rng.chance(30) {
            return;
        }
        for sink in [&mut change, &mut dense] {
            sink.feed_frame(true).expect("the flip");
            let mut frames = 0;
            while sink.feed_withholds() || sink.feed_world.as_ref().unwrap().owed_compose() {
                sink.feed_frame(false).expect("a frame");
                frames += 1;
                assert!(frames < 64, "the load or compose does not end");
            }
        }
        let lanes = |s: &VoxelGpuSink<crate::sink::gpu::voxel::Offscreen>| s.feed_world.as_ref().unwrap().read_lanes(&s.gpu).expect("read back");
        let (a, b) = (lanes(&change), lanes(&dense));
        let bad_t = a.0.iter().zip(&b.0).filter(|(x, y)| x != y).count();
        let bad_m = a.1.iter().zip(&b.1).filter(|(x, y)| x != y).count();
        assert_eq!((bad_t, bad_m), (0, 0), "post {posts}: terrain and mark words differing between the change-fed and dense-fed GPU worlds");
        if posts % 15 == 1 {
            let picture = |s: &mut VoxelGpuSink<crate::sink::gpu::voxel::Offscreen>| {
                s.stage_fed(&world.view());
                s.free_frame(&view, look, size, true).expect("a free frame");
                s.render_core(&view, look, size, None).expect("a picture").0
            };
            let (pa, pb) = (picture(&mut change), picture(&mut dense));
            let differ = pa.chunks_exact(4).zip(pb.chunks_exact(4)).filter(|(x, y)| x != y).count();
            assert_eq!(differ, 0, "post {posts}: pixels differing between the change-fed and dense-fed pictures");
            let first = &pa[..4];
            assert!(pa.chunks_exact(4).filter(|p| *p != first).count() > 100, "fixture: post {posts}: the picture shows something");
            pictures += 1;
        }
    });
    assert!(posts > 50 && pictures > 3, "fixture: posts {posts}, pictures {pictures}");
}
