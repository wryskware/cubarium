//! **BIRTH-HITCHES, independent pass: the colony survey reads the plants once** (mounted in
//! `colony`).
//!
//! The oracles: [`guardable`] and the crowned-tree scan as one serial pass (the code the pooled
//! reads replaced, still here), [`vine_leaf`] read now, and the territories gathered as at
//! 9495f21ec (an ordered map of every crowned tree, vine and larva host, a larva host joining
//! only where neither set it), copied below as `base_held`. Then the real colony step, every
//! step a survey, gives the same animal and plant layers at 1 and 8 threads, with a colony on a
//! crowned tree that buds (so the survey's bud targets are used after it), one on a vine (so the
//! survey's vine leaf is used by the budget), and larvae on a sapling and on a patch key no
//! plant sets. Fixture values are labelled; no tuned number is asserted.

use super::*;
use crate::larva::Cohort;
use crate::Fauna;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FloraConfig, Species as Plant, SpurPhase, VineSeed};

const V: f64 = 0.25;
const COL: Founder = Founder::Colony;
const BW: Founder = Founder::Bellwing;

/// fixture: 48 × 64 × 16 at 0.25 m, soil rows 1–2 at field capacity, a rock wall at x 6 (z 2–13,
/// rows 1–10), the day off.
fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 48, height: 64, depth: 16, voxel_m: V, seed: 7, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, soil_hold_deg: 0.0, ..VoxelConfig::default() });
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
    for z in 2..=13 {
        for y in 1..=10 {
            w.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    w
}

struct Plants {
    /// The crowned vaulttrees: home, near, far (seeded far first, so their ids run against
    /// their sites' order).
    trees: [(Site, u64); 3],
    sapling: (Site, u64),
    vine: u64,
}

fn plants(world: &World) -> (Flora, Plants) {
    let mut fc = FloraConfig::default();
    fc.vaulttree.fruit_per_s = 0.0;
    fc.vaulttree.fruit_cap = 0.0;
    for sp in Plant::ALL {
        fc.species_mut(sp).defence_per_bite = 0.0;
    }
    let mut flora = Flora::new(fc);
    let seed = |flora: &mut Flora, x: i64, z: u32, share: f64| -> (Site, u64) {
        let wood = share * flora.config().species(Plant::Vaulttree).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree at ({x}, {z})");
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand");
        (s.site, s.id)
    };
    let far = seed(&mut flora, 34, 8, 1.0);
    let near = seed(&mut flora, 22, 8, 1.0);
    let home = seed(&mut flora, 16, 8, 1.0);
    let sapling = seed(&mut flora, 13, 12, 0.05);
    let first = Face::new(6, 3, 2, FaceDir::PosX);
    let vine = flora.seed_vine(world, VineSeed { root: Site { x: 7, y: 2, z: 2 }, first, reserve: 100.0, lineage: None }).expect("fixture: the vine");
    let mut k = 0;
    for z in 2..=13 {
        for y in 3..=9 {
            let f = Face::new(6, y, z, FaceDir::PosX);
            if f != first {
                assert!(flora.cover_face(world, vine, f, 0.3 + 0.1 * f64::from((y + z) % 7)), "fixture: cover {f:?}");
            }
            k += 1;
            if k % 6 == 0 {
                assert!(flora.set_spur(f, SpurPhase::Fruit, 2e-3), "fixture: fruit on {f:?}");
            }
        }
    }
    let fv = flora.view();
    for (site, _) in [far, near, home] {
        assert!(crate::larva::stand_hosts(&fv, fv.stand_at(site).expect("the tree")), "fixture: a crowned vaulttree at {site:?}");
    }
    assert!(!is_stand_host(fv.stand_at(sapling.0).expect("the sapling")), "fixture: the sapling is not crowned");
    (flora, Plants { trees: [home, near, far], sapling, vine })
}

fn larvae(fauna: &mut Fauna, host: LarvaHost, site: Site, count: f64) {
    let sc = fauna.config().founder(BW).core;
    let organic = count * 3.0 * sc.reproduction.egg_organic;
    let c = Cohort { count, organic, mineral: sc.n_tissue * organic, energy: sc.energy_density * organic, age_s: sc.reproduction.incubation_s + 100.0, unfed_s: 0.0, mother: None, dose: 0.0 };
    fauna.introduce_larvae(BW, host, site, None, c);
}

/// A patch key no plant sets, beside the home tree.
fn patch_key() -> (LarvaHost, Site) {
    let site = Site { x: 18, y: 2, z: 10 };
    (LarvaHost::Field { anchor: site, species: Plant::Springturf }, site)
}

/// The colony scene: a keeper on the home tree above its split with a full pool (it buds), a
/// keeper on the vine, larvae on the home tree, the vine, the sapling and the patch key.
/// The table set explicitly: no attack, no worker deaths, no sap, a fast swarm, buds anywhere,
/// every leafy vine a target, a 3 m forage reach; intents switch at once.
fn colony_scene() -> (World, Flora, Fauna, Plants) {
    let world = world();
    let (flora, p) = plants(&world);
    let mut cfg = crate::larva::insect_config();
    {
        let t = &mut cfg.colony;
        t.attack_m2_per_h = 0.0;
        t.worker_death_per_s = 0.0;
        t.sap_workers_per_m2 = 0.0;
        t.swarm_per_h = 36.0;
        t.bud_range_m = 0.0;
        t.big_vine_leaf = 0.0;
        t.forage_m = 3.0;
    }
    cfg.founders[COL.index()].intent.hold_s = 0.0;
    cfg.founders[COL.index()].intent.switch_margin = 0.0;
    let mut fauna = Fauna::new(cfg);
    let t = fauna.config().colony;
    let teachers = fauna.config().teachers;
    let home = fauna
        .introduce_colony(&world, &flora, LarvaHost::Stand(p.trees[0].1), ColonyStart { workers: t.split_workers + 3.0 * t.found_workers, pool_workers: t.found_workers })
        .expect("fixture: a colony on the home tree");
    let on_vine = fauna.introduce_colony(&world, &flora, LarvaHost::Vine(p.vine), ColonyStart { workers: 2.0 * t.found_workers, pool_workers: 0.0 }).expect("fixture: a colony on the vine");
    for id in [home, on_vine] {
        assert!(fauna.set_controller(id, crate::heuristic(COL, teachers)));
    }
    let root = flora.view().cover.vine(p.vine).expect("the vine").root;
    larvae(&mut fauna, LarvaHost::Stand(p.trees[0].1), p.trees[0].0, 200.0);
    larvae(&mut fauna, LarvaHost::Vine(p.vine), root, 200.0);
    larvae(&mut fauna, LarvaHost::Stand(p.sapling.1), p.sapling.0, 50.0);
    let (key, site) = patch_key();
    larvae(&mut fauna, key, site, 50.0);
    (world, flora, fauna, p)
}

/// The base's territories: every crowned tree (a later stand of an id setting its site), every
/// vine's root, a larva host's own site where neither set one, in an ordered map; each colony's
/// hosts in host order.
fn base_held(fauna: &Fauna, fv: &FloraView<'_>, view: &VoxelView<'_>, t: &ColonyTable) -> BTreeMap<u64, Vec<(LarvaHost, Site)>> {
    let mut hosts: BTreeMap<LarvaHost, Site> = BTreeMap::new();
    for s in fv.stands.iter().filter(|s| s.species == crate::larva::STAND_HOST && s.profile_stage >= 1) {
        hosts.insert(LarvaHost::Stand(s.id), s.site);
    }
    for vine in fv.cover.vines() {
        hosts.insert(LarvaHost::Vine(vine.id), vine.root);
    }
    for (k, h) in fauna.view().larvae.hosts() {
        hosts.entry(*k).or_insert(h.site);
    }
    let homes: Vec<(u64, LarvaHost, Site)> = fauna.animals().iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|n| (a.id, n.host, a.site))).collect();
    let owner = territories(&homes, hosts.iter().map(|(k, s)| (*k, *s)), t, view.config.voxel_m, view.config.wrap_m());
    held_by(&owner, hosts.iter().map(|(k, s)| (*k, (*k, *s)))).into_iter().collect()
}

/// **The crowned trees and the bud targets read in runs on the pool are the serial reads'**,
/// row for row in order, at every split down to runs of one stand and one vine and the last run
/// a single stand; with crowned trees whose ids run against their sites' order (so the pooled
/// list must be sorted to match).
#[test]
fn the_pooled_tree_and_target_reads_are_the_serial_reads() {
    let world = world();
    let (flora, _) = plants(&world);
    let fv = flora.view();
    let crowned: Vec<u64> = fv.stands.iter().filter(|s| is_stand_host(s)).map(|s| s.id).collect();
    assert!(crowned.len() == 3 && !crowned.windows(2).all(|w| w[0] < w[1]), "fixture: crowned ids out of stand order: {crowned:?}");
    let t = ColonyTable { big_vine_leaf: 0.0, ..ColonyTable::default() };
    let vines = vine_leaf(&fv);
    let serial = guardable(&fv, &t, &vines);
    assert!(serial.iter().any(|r| matches!(r.0, LarvaHost::Vine(_))) && serial.iter().filter(|r| matches!(r.0, LarvaHost::Stand(_))).count() == 3, "fixture: trees and the vine to guard: {serial:?}");
    let mut sites: rustc_hash::FxHashMap<u64, Site> = rustc_hash::FxHashMap::default();
    for s in fv.stands.iter().filter(|s| is_stand_host(s)) {
        sites.insert(s.id, s.site);
    }
    let n = fv.stands.len();
    assert!(n >= 4, "fixture: several stands ({n})");
    for (threads, per) in [(1, usize::MAX), (2, 1), (3, 1), (8, 1), (3, n - 1), (2, n / 2)] {
        let got = guardable_in(&fv, &t, &vines, threads, per.max(1), 1);
        assert_eq!(format!("{got:?}"), format!("{serial:?}"), "the targets, {threads} threads, runs of {per} stands");
        assert_eq!(stand_host_sites_in(&fv, threads, per.max(1)), sites, "the crowned trees, {threads} threads, runs of {per} stands");
    }
}

/// **The survey's scene holds what a read now gives and the base's territories**: its bud
/// targets are [`guardable`] now, its vine leaf is [`vine_leaf`] now (each to the bit), and each
/// colony's hosts are the base's, the sapling's and the patch key's larvae among them, each host
/// once; at 1 and 8 threads.
#[test]
fn the_survey_scene_is_the_reads_made_now_and_the_bases_territories() {
    let (world, flora, fauna, p) = colony_scene();
    let view = world.view();
    let fv = flora.view();
    let t = fauna.config().colony;
    let want = base_held(&fauna, &fv, &view, &t);
    let (key, _) = patch_key();
    let all: Vec<LarvaHost> = want.values().flatten().map(|h| h.0).collect();
    assert!(all.contains(&key) && all.contains(&LarvaHost::Stand(p.sapling.1)), "fixture: the patch key and the sapling are held: {want:?}");
    assert!(all.contains(&LarvaHost::Stand(p.trees[0].1)) && all.contains(&LarvaHost::Vine(p.vine)), "fixture: the larva-hosting tree and vine are held");
    let guarded: BTreeSet<LarvaHost> = fauna.animals().iter().filter(|a| is_colony(a)).filter_map(|a| a.anchor.map(|x| x.host)).collect();
    let lost = BTreeSet::new();
    let targets = guardable(&fv, &t, &vine_leaf(&fv));
    let leaf: Vec<(VineId, u64)> = vine_leaf(&fv).into_iter().map(|(k, x)| (k, x.to_bits())).collect();
    for threads in [1, 8] {
        let scene = Scene::of(&fauna, &fv, &view, &t, &guarded, &lost, threads);
        assert_eq!(format!("{:?}", scene.targets), format!("{targets:?}"), "{threads} threads: the bud targets");
        let got: Vec<(VineId, u64)> = scene.vines.iter().map(|(k, x)| (*k, x.to_bits())).collect();
        assert_eq!(got, leaf, "{threads} threads: every vine's leaf");
        let held: BTreeMap<u64, Vec<(LarvaHost, Site)>> = scene.held.into_iter().collect();
        assert_eq!(held, want, "{threads} threads: each colony's hosts");
    }
}

fn colony_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    let s = stride_ticks(fauna.config()).max(1);
    fauna.tick = cubarium_voxel::cadence::next_on_phase(fauna.tick, s, cubarium_voxel::cadence::LARVA);
    let mut born = Vec::new();
    fauna.lane(|cx| {
        assert!(sample_due(&*cx, s), "fixture: every colony step is a survey");
        step(cx, &world.view(), flora, &mut born)
    });
    for a in &born {
        fauna.insert(*a);
        let _ = fauna.install_founder_controller(a.id, COL);
    }
}

/// **The colony step on the pool, the survey's reads kept, is the step on one thread**: the
/// saved animal layer, the encoded plant layer and the colony books after each of the steps up
/// to two past the first bud, at 8 threads, are the one-thread run's. Every step is a survey;
/// the home colony is above its split on every step (its bud targets read after the survey),
/// the vine colony's budget reads the survey's vine leaf, and a bud happens.
#[test]
fn the_colony_step_on_the_pool_is_the_step_on_one_thread() {
    let run = |threads: usize, steps: Option<usize>| -> (Vec<(Vec<u8>, Vec<u8>, String)>, Fauna) {
        let (world, mut flora, mut fauna, _) = colony_scene();
        fauna.set_pool_threads(threads);
        let mut out = Vec::new();
        let mut budded = None;
        for k in 0..steps.unwrap_or(60) {
            colony_step(&mut fauna, &world, &mut flora);
            out.push((fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), format!("{:?}", fauna.view().ledger.colony)));
            if steps.is_none() {
                if budded.is_none() && fauna.view().ledger.colony.buds > 0 {
                    budded = Some(k);
                }
                if budded.is_some_and(|b| k >= b + 2) {
                    break;
                }
            }
        }
        (out, fauna)
    };
    let (one, f1) = run(1, None);
    assert!(f1.view().ledger.colony.buds > 0, "fixture: the home colony buds within 60 steps");
    assert!(f1.animals().iter().any(|a| is_colony(a) && matches!(a.anchor, Some(Anchor { host: LarvaHost::Vine(_) }))), "fixture: a colony on the vine");
    let (eight, _) = run(8, Some(one.len()));
    assert_eq!(eight.len(), one.len());
    for (k, (a, b)) in eight.iter().zip(&one).enumerate() {
        assert!(a.0 == b.0, "8 threads, colony step {k}: the animal layer differs");
        assert!(a.1 == b.1, "8 threads, colony step {k}: the plant layer differs");
        assert_eq!(a.2, b.2, "8 threads, colony step {k}: the colony books differ");
    }
}
