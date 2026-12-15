//! RS-RIMLING: the rimling's eggs, young, pods and eaters (the implementer's checks; the
//! independent pass is separate). Expectations come from the brief's rules on small fixtures
//! built here; every rimling number is read from the config, never pinned.
//!
//! Fixtures are at the 0.25 m reference voxel: soil at `y = 1..=2` (wet: at field capacity),
//! so a plain column's support face is `y = 2`; a rock column at `x = 6` carries a latticevine
//! on its `−x` faces at `z = 2`, rows 3..=10.

use super::*;
use crate::larva::{Cohort, LarvaHost};
use cubarium_voxel_flora::Taken;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, Species as Plant, VineSeed};

const V: f64 = 0.25;
const RL: Founder = Founder::Rimling;
const WALL_X: i64 = 6;
const WALL_Z: u32 = 2;

// ------------------------------------------------------------------ fixtures

fn world(wet: bool) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 16,
        depth: 32,
        voxel_m: V,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                if wet {
                    w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                }
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for y in 1..=12 {
        w.apply(WorldCommand::SetMaterial { x: WALL_X, y, z: WALL_Z, material: Material::Rock });
    }
    w
}

fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.vaulttree.fruit_per_s = 0.0;
    c.vaulttree.fruit_cap = 0.0;
    c
}

/// A full-grown vaulttree on `(x, z)`, a rimling host: its site and id.
fn tree(flora: &mut Flora, world: &World, x: i64, z: u32) -> (Site, u64) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree at ({x}, {z})");
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| i64::from(s.site.x) == x && s.site.z == z).expect("the stand");
    assert!(crate::larva::hosts_stand(&Larva::RIMLING, &fv, s), "fixture: a leafy stand hosts rimling young");
    (s.site, s.id)
}

/// The vine on the wall's `−x` faces at `z = WALL_Z`, rows 3..=10, every face leafy.
fn vine(flora: &mut Flora, world: &World) -> (u64, Vec<Face>) {
    let first = Face::new(WALL_X as u32, 3, WALL_Z, FaceDir::NegX);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: WALL_X as u32 - 1, y: 2, z: WALL_Z }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for y in 4..=10 {
        let f = Face::new(WALL_X as u32, y, WALL_Z, FaceDir::NegX);
        assert!(flora.cover_face(world, id, f, 1.0), "fixture: cover {f:?}");
        faces.push(f);
    }
    (id, faces)
}

/// The default world's config (the rimling's larva table on), with `f` applied to its knobs.
fn config(f: impl Fn(&mut RimlingConfig)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    assert!(c.founder(RL).larva.is_some(), "the rimling has its larva table");
    f(&mut c.rimling);
    c
}

fn table(fauna: &Fauna) -> Larva {
    fauna.config().founder(RL).larva.expect("the rimling's larva table")
}

/// `count` hatched young of `body` each, `age` past hatching, at the tissue stoichiometry.
fn young(fauna: &Fauna, count: f64, body: f64, age: f64) -> Cohort {
    let sc = fauna.config().founder(RL).core;
    let organic = count * body;
    Cohort {
        count,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        age_s: sc.reproduction.incubation_s + age,
        unfed_s: 0.0,
        mother: None,
        dose: 0.0,
    }
}

/// A young body a third of the way to emergence.
fn young_body(fauna: &Fauna) -> f64 {
    let (_, target) = crate::larva::emerge_size(fauna, RL).expect("a larva lineage");
    let egg = fauna.config().founder(RL).core.reproduction.egg_organic;
    egg + (target - egg) / 3.0
}

/// A pod of `heads` settled on `host` at `site`, a third of its structure in reserve.
fn settled(fauna: &Fauna, world: &World, flora: &Flora, host: LarvaHost, site: Site, heads: u32) -> RimlingPod {
    let cfg = fauna.config().rimling;
    let sc = fauna.config().founder(RL).core;
    let at = host_point(&world.view(), &flora.view(), &cfg, host, site, None);
    let body = f64::from(heads) * sc.body_max;
    let reserve = body / 3.0;
    RimlingPod {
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
        trip: Trip { to: at, stay_s: 0.0, site: Some(site), anchor: None },
    }
}

/// `pod` into the layer, booked introduced (founded adults), so the books stay closed.
fn add(fauna: &mut Fauna, pod: RimlingPod) -> u64 {
    fauna
        .lane(|cx| {
            let t = Taken { organic: pod.body + pod.reserve, mineral: pod.mineral, energy: pod.energy };
            let l = cx.ledger_mut();
            l.introduced_organic_in += t.organic;
            l.introduced_mineral_in += t.mineral;
            l.introduced_energy_in += t.energy;
            l.rimling.adults_founded.add(f64::from(pod.count), t);
            cx.pods.add(pod)
        })
        .expect("a pod with heads")
}

fn pods(fauna: &Fauna) -> Vec<RimlingPod> {
    fauna.view().pods.pods().to_vec()
}

fn on(fauna: &Fauna, host: LarvaHost) -> f64 {
    fauna.view().larvae.host(host).map_or(0.0, |h| h.count())
}

/// The next turn of a clock of `every` seconds: the tick set to its next due tick.
fn turn(fauna: &mut Fauna, every: f64) {
    let s = cubarium_voxel::ticks_at_least_one(every.max(cubarium_voxel::DT));
    fauna.tick = (fauna.tick / s + 1) * s;
}

fn ecology(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.pod_step_s);
    fauna.lane(|cx| step_ecology(cx, &world.view(), flora));
}

fn motion(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.pod_move_s);
    fauna.lane(|cx| step_motion(cx, &world.view(), flora));
}

fn eggs_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    turn(fauna, fauna.config().rimling.egg_step_s);
    fauna.lane(|cx| crate::rimling_eggs::step(cx, &world.view(), flora));
}

fn field_step(fauna: &mut Fauna, world: &World, flora: &mut Flora) {
    turn(fauna, table(fauna).step_s);
    let mut born = Vec::new();
    fauna.lane(|cx| crate::larva::step_field(cx, &world.view(), flora, &mut born));
    assert!(born.is_empty(), "a counted lineage has no bodies");
}

/// A rain begins and ends between two of the eggs' steps.
fn shower(fauna: &mut Fauna) {
    fauna.lane(|cx| {
        cx.eggs.note_rain(true);
        cx.eggs.note_rain(false);
    });
}

fn edible(flora: &Flora, site: Site) -> f64 {
    let fv = flora.view();
    fv.stand_in(site, FaceLayer::Plant).map_or(0.0, |s| fv.edible_foliage(s))
}

/// Insects take a stand's edible leaf down to about `keep`.
fn strip_to(flora: &mut Flora, site: Site, keep: f64) {
    for _ in 0..64 {
        let e = edible(flora, site);
        if e <= keep * 1.0001 || flora.take_foliage_by_insects_in(site, FaceLayer::Plant, e - keep).is_none() {
            break;
        }
    }
}

fn rel(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-9 * got.abs().max(want.abs()).max(1e-12)
}

/// **The books balance** (the brief's debug check): for each stage, its heads and each currency
/// are what came in less what went out; the young are the larva field's (the rimling its only
/// lineage here); and both layers' own books close.
fn books_balance(fauna: &Fauna, flora: &Flora, when: &str) {
    let v = fauna.view();
    let b = &v.ledger.rimling;
    let sum = |f: &[Flow], k: usize| f.iter().map(|x| [x.heads, x.organic, x.mineral, x.energy][k]).sum::<f64>();
    let eggs_now = [v.eggs.eggs() as f64, v.eggs.organic(), v.eggs.mineral(), v.eggs.energy()];
    let pods_now = [v.pods.heads() as f64, v.pods.organic(), v.pods.mineral(), v.pods.energy()];
    // Each stage within float dust of its throughput.
    let near = |got: f64, want: f64, through: f64| (got - want).abs() <= 1e-9 * through.max(1e-12);
    for k in 0..4 {
        let eggs_in = sum(&[b.eggs_founded, b.eggs_laid], k);
        let eggs = eggs_in - sum(&[b.eggs_hatched], k) - sum(&b.eggs_died, k);
        assert!(near(eggs_now[k], eggs, eggs_in), "{when}: the eggs' book {k}: {} against {eggs}", eggs_now[k]);
        // Respired matter carries no heads and no mineral; excretion no heads. Laying pays matter
        // out of the pods but no adult heads: `adults_laid.heads` counts the eggs (RimlingBooks).
        let adults_in = sum(&[b.adults_founded, b.adults_emerged, b.adults_leaf], k);
        let laid = if k == 0 { 0.0 } else { sum(&[b.adults_laid], k) };
        let adults = adults_in - sum(&[b.adults_respired, b.adults_excreted], k) - laid - sum(&b.adults_died, k) - sum(&b.adults_caught, k);
        assert!(near(pods_now[k], adults, adults_in), "{when}: the adults' book {k}: {} against {adults}", pods_now[k]);
    }
    let l = &v.ledger.larva;
    let young = l.founded + l.hatched
        - l.emerged as f64
        - l.eaten_seedporter
        - l.eaten_browser
        - l.eaten_colony
        - l.died_background
        - l.died_host
        - l.died_starved;
    let pooled = v.larvae.pool_count();
    assert!(near(v.larvae.count_of(RL) + pooled, young, l.founded + l.hatched), "{when}: the young's heads {} against {young}", v.larvae.count_of(RL));
    let fv = flora.view();
    for (name, got, want) in [
        ("fauna organic", v.organic(), v.ledger.expected_organic()),
        ("fauna mineral", v.mineral(), v.ledger.expected_mineral()),
        ("fauna energy", v.energy(), v.ledger.expected_energy()),
        ("flora organic", fv.organic(), fv.ledger.expected_organic()),
        ("flora mineral", fv.mineral(), fv.ledger.expected_mineral()),
        ("flora energy", fv.energy(), fv.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "{when}: the {name} ledger must close: {got} against {want}");
    }
}

// ------------------------------------------------------------------ eggs

/// **Dry eggs wait; wet eggs hatch after rain.** Mature eggs under a tree: with no rain since
/// they came of age neither batch hatches; after a shower the wet soil's eggs hatch onto the
/// tree, the dry soil's wait. Wetting that soil later does not hatch them without a new rain
/// (the shower that passed dry is spent); the next one does.
#[test]
fn dry_eggs_wait_and_wet_eggs_hatch_after_rain() {
    let wet_world = world(true);
    let moist = crate::body::ground_moisture(&wet_world.view(), 10, 2, 10);
    assert!(moist > 0.0, "fixture: the wet soil holds water");
    let run = |w: &World| {
        let mut flora = Flora::new(flora_config());
        let (site, id) = tree(&mut flora, w, 10, 10);
        let mut fauna = Fauna::new(config(|r| r.egg_hatch_moisture = 0.5 * moist));
        let (x, z) = ((10.5) * V, (10.5) * V);
        let plan = RimlingFounding { require_damp_soil: false, head_limit: usize::MAX, near: Some((x, z, 0.5)), egg_cells: 1, eggs_per_cell: 40, young_hosts: 0, young_per_host: 0.0, pods: 0, heads_per_pod: 0 };
        let got = fauna.found_rimlings(w, &flora, &plan);
        assert_eq!(got.eggs, 40, "fixture: the eggs are founded");
        books_balance(&fauna, &flora, "founded");
        (flora, fauna, site, LarvaHost::Stand(id))
    };
    // Wet soil.
    let (mut flora, mut fauna, _, host) = run(&wet_world);
    eggs_step(&mut fauna, &wet_world, &mut flora);
    assert_eq!((fauna.view().eggs.eggs(), on(&fauna, host)), (40, 0.0), "no rain since they matured: they wait");
    shower(&mut fauna);
    eggs_step(&mut fauna, &wet_world, &mut flora);
    let b = fauna.view().ledger.rimling;
    assert!(b.eggs_hatched.heads > 0.0 && on(&fauna, host) > 0.0, "after the shower the wet soil's eggs hatch onto the tree");
    assert_eq!(fauna.view().eggs.eggs(), 0, "every egg hatched or died unviable");
    assert!(rel(b.eggs_hatched.heads + b.eggs_died[EGG_UNVIABLE].heads, 40.0));
    books_balance(&fauna, &flora, "wet hatch");

    // Dry soil.
    let mut dry_world = world(false);
    assert!(crate::body::ground_moisture(&dry_world.view(), 10, 2, 10) < 0.5 * moist, "fixture: the dry soil is dry");
    let (mut flora, mut fauna, _, host) = run(&dry_world);
    shower(&mut fauna);
    eggs_step(&mut fauna, &dry_world, &mut flora);
    assert_eq!((fauna.view().eggs.eggs(), on(&fauna, host)), (40, 0.0), "a shower that does not wet the soil hatches nothing");
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * dry_world.config().voxel_volume();
    // Free water cannot be added into a solid voxel (it is refused): wet the column as
    // `world(true)` does, the water into the cell before it is soil again.
    for y in 1..=2 {
        dry_world.apply(WorldCommand::SetMaterial { x: 10, y, z: 10, material: Material::Air });
        dry_world.apply(WorldCommand::AddWater { x: 10, y, z: 10, volume_m3: m.field_capacity(Material::Soil) * cap });
        dry_world.apply(WorldCommand::SetMaterial { x: 10, y, z: 10, material: Material::Soil });
    }
    let wetted = crate::body::ground_moisture(&dry_world.view(), 10, 2, 10);
    assert!(wetted >= 0.5 * moist, "fixture: the egg cell's soil is wetted ({wetted} against {})", 0.5 * moist);
    eggs_step(&mut fauna, &dry_world, &mut flora);
    assert_eq!(fauna.view().eggs.eggs(), 40, "wetted later, they wait for the next rain");
    shower(&mut fauna);
    eggs_step(&mut fauna, &dry_world, &mut flora);
    assert!(on(&fauna, host) > 0.0, "the next rain hatches them");
    books_balance(&fauna, &flora, "dry then wet");
}

// ------------------------------------------------------------------ young

/// **A stand replaced on the same face does not inherit young**: the young are keyed by the
/// stand's id, so with the tree cleared and another seeded on its face they die (to litter) and
/// the new stand holds none.
#[test]
fn a_stand_replaced_on_the_same_face_does_not_inherit_young() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let (site, old) = tree(&mut flora, &w, 10, 10);
    let mut fauna = Fauna::new(config(|_| {}));
    let body = young_body(&fauna);
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(old), site, None, young(&fauna, 30.0, body, 100.0));
    assert!(flora.apply(&w, FloraCommand::Clear { x: 10, z: 10 }));
    let (site2, new) = tree(&mut flora, &w, 10, 10);
    assert_eq!(site2, site, "fixture: the same face");
    assert_ne!(new, old, "fixture: a new stand");
    let litter0 = flora.view().ground_at(site).map_or(0.0, |g| g.litter);
    field_step(&mut fauna, &w, &mut flora);
    assert_eq!(on(&fauna, LarvaHost::Stand(new)), 0.0, "the new stand inherits none");
    assert_eq!(on(&fauna, LarvaHost::Stand(old)), 0.0, "the old stand's young are gone");
    assert!(rel(fauna.view().ledger.larva.died_host, 30.0), "they died with their host");
    assert!(flora.view().ground_at(site).map_or(0.0, |g| g.litter) > litter0, "to litter");
    books_balance(&fauna, &flora, "replaced");
}

/// **Young feed on a stand, a vine face and a field patch**: each host's leaf goes down and is
/// booked to its class; on the vine only faces near the young's anchor lose leaf.
#[test]
fn young_feed_on_a_stand_a_vine_face_and_a_field_patch() {
    let w = world(true);
    let mut fc = flora_config();
    fc.groundcover_field = true;
    let mut flora = Flora::new(fc);
    let (site, id) = tree(&mut flora, &w, 14, 14);
    let (vid, faces) = vine(&mut flora, &w);
    let wood = flora.config().species(Plant::Springturf).wood_max;
    for z in 16..24 {
        for x in 16..24 {
            flora.apply(&w, FloraCommand::Seed { x, z, species: Plant::Springturf, wood });
        }
    }
    let fv = flora.view();
    let cell = fv
        .field
        .cell_at(Site { x: 20, y: 2, z: 20 })
        .filter(|c| c.stocks.iter().any(|s| s.species == Plant::Springturf && s.foliage > 0.0))
        .map(|c| c.site)
        .expect("fixture: a springturf field cell with leaf");
    let mut fauna = Fauna::new(config(|_| {}));
    let t = table(&fauna);
    let n = crate::larva::patch_cells(&t, V);
    assert!(n > 0, "fixture: field patches on");
    let patch = LarvaHost::Field { anchor: crate::larva::patch_anchor(cell, n), species: Plant::Springturf };
    let body = young_body(&fauna);
    let root = flora.view().cover.vine(vid).expect("the vine").root;
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), site, None, young(&fauna, 40.0, body, 100.0));
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Vine(vid), root, Some(faces[0]), young(&fauna, 40.0, body, 100.0));
    fauna.introduce_larvae_on(&flora, RL, patch, cell, None, young(&fauna, 40.0, body, 100.0));
    let leaf_far0 = flora.view().cover.face(*faces.last().unwrap()).map(|c| c.leafiness).unwrap();
    let tree0 = edible(&flora, site);
    let stock = |flora: &Flora| {
        flora.view().field.cell_at(cell).and_then(|c| c.stocks.iter().find(|s| s.species == Plant::Springturf).map(|s| s.foliage)).unwrap_or(0.0)
    };
    let field0 = stock(&flora);
    field_step(&mut fauna, &w, &mut flora);
    let l = fauna.view().ledger.larva;
    assert!(l.leaf_vaulttree > 0.0 && edible(&flora, site) < tree0, "young eat the tree's leaf");
    assert!(l.leaf_vine > 0.0, "young eat the vine's leaf");
    assert!(l.leaf_field > 0.0 && stock(&flora) < field0, "young eat the patch's leaf");
    let r = fauna.view().ledger.rimling;
    assert!(r.young_leaf.iter().all(|&x| x > 0.0), "booked by host class: {:?}", r.young_leaf);
    let far = flora.view().cover.face(*faces.last().unwrap()).map(|c| c.leafiness).unwrap();
    let reach = t.vine_reach_m;
    assert!(reach > 0.0 && reach < 7.0 * V, "fixture: the far face is out of the young's reach");
    assert_eq!(far, leaf_far0, "a face out of the young's reach keeps its leaf");
    books_balance(&fauna, &flora, "fed");
}

// ------------------------------------------------------------------ pods

/// **A stripped host lifts its pod**: with its tree's leaf gone and no other host near, the
/// settled pod lifts and drifts.
#[test]
fn a_stripped_host_lifts_its_pod() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let (site, id) = tree(&mut flora, &w, 10, 10);
    let mut fauna = Fauna::new(config(|r| {
        r.death_per_s = 0.0;
        r.lay_every_s = 1e9;
    }));
    let p = settled(&fauna, &w, &flora, LarvaHost::Stand(id), site, 50);
    add(&mut fauna, p);
    ecology(&mut fauna, &w, &mut flora);
    assert!(!pods(&fauna)[0].flying(), "a leafy host keeps its pod");
    strip_to(&mut flora, site, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = pods(&fauna);
    assert_eq!(ps.len(), 1);
    assert_eq!(ps[0].state, PodState::Flying { goal: None }, "stripped, it lifts; no host near: it drifts");
    assert_eq!(fauna.view().ledger.rimling.lifts, 1);
}

/// **A dense row takes the pod whole; sparse hosts split it.** A pod lifting off a stripped tree
/// goes whole to the full tree beside it (and lands there); beside three trees each with leaf
/// for under half the pod, it splits among them by their spare leaf, each child at least
/// `split_min_heads`.
#[test]
fn a_dense_row_takes_the_pod_whole_while_sparse_hosts_split_it() {
    let knobs = |r: &mut RimlingConfig| {
        r.death_per_s = 0.0;
        r.lay_every_s = 1e9;
        r.split_min_heads = 5;
    };
    // Dense.
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let (a, ida) = tree(&mut flora, &w, 10, 10);
    let (_, idb) = tree(&mut flora, &w, 12, 10);
    let mut fauna = Fauna::new(config(knobs));
    let cfg = fauna.config().rimling;
    let p = settled(&fauna, &w, &flora, LarvaHost::Stand(ida), a, 100);
    add(&mut fauna, p);
    strip_to(&mut flora, a, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = pods(&fauna);
    assert_eq!(ps.len(), 1, "taken whole");
    assert_eq!((ps[0].count, ps[0].state), (100, PodState::Flying { goal: Some(LarvaHost::Stand(idb)) }));
    assert_eq!(fauna.view().ledger.rimling.splits, 0);
    for _ in 0..40 {
        motion(&mut fauna, &w, &mut flora);
    }
    assert_eq!(pods(&fauna)[0].state, PodState::Settled { host: LarvaHost::Stand(idb) }, "it lands on the row's next tree");

    // Sparse: three trees each with leaf for 40 heads' stay.
    let mut flora = Flora::new(flora_config());
    let (a, ida) = tree(&mut flora, &w, 10, 10);
    let others = [tree(&mut flora, &w, 12, 10), tree(&mut flora, &w, 10, 12), tree(&mut flora, &w, 8, 10)];
    let per = cfg.eat_per_head_s * cfg.lift_leaf_s;
    assert!(per > 0.0);
    for (s, _) in others {
        strip_to(&mut flora, s, 40.5 * per);
        let spare = (edible(&flora, s) / per).floor();
        assert!((30.0..50.0).contains(&spare), "fixture: a sparse host holds about 40 heads ({spare})");
    }
    let mut fauna = Fauna::new(config(knobs));
    let p = settled(&fauna, &w, &flora, LarvaHost::Stand(ida), a, 100);
    add(&mut fauna, p);
    strip_to(&mut flora, a, 0.0);
    ecology(&mut fauna, &w, &mut flora);
    let ps = pods(&fauna);
    assert!(ps.len() >= 2, "split: {} pods", ps.len());
    assert_eq!(ps.iter().map(|p| p.count).sum::<u32>(), 100, "every head goes somewhere");
    let mut goals: Vec<LarvaHost> = ps.iter().filter_map(|p| if let PodState::Flying { goal: Some(g) } = p.state { Some(g) } else { None }).collect();
    assert_eq!(goals.len(), ps.len(), "each part flies to a host");
    goals.sort();
    goals.dedup();
    assert_eq!(goals.len(), ps.len(), "to different hosts");
    assert!(ps.iter().all(|p| p.count >= cfg.split_min_heads.max(5)), "no child under the minimum");
    assert_eq!(fauna.view().ledger.rimling.splits as usize, ps.len() - 1);
}

/// **A merge keeps ages and stores**: two pods' heads, age bins and every store add; flying
/// pods side by side with one heading merge in an ecology step, opposed ones do not.
#[test]
fn merge_keeps_ages_and_stores() {
    let mk = |count: u32, born: f64, x: f64, to: f64| RimlingPod {
        id: 0,
        pos: [x, 1.0, 4.0],
        prev_pos: [x, 1.0, 4.0],
        state: PodState::Flying { goal: None },
        count,
        body: f64::from(count) * 3e-4,
        reserve: f64::from(count) * 1e-4,
        mineral: f64::from(count) * 1.4e-5,
        energy: f64::from(count) * 8e-3,
        ages: vec![AgeBin { count, born_s: born }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: f64::from(count) * 1e-6,
        trip: Trip { to: [to, 1.0, 4.0], stay_s: 0.0, site: None, anchor: None },
    };
    // The world is 8 m round in x: +x toward 4.0, -x toward 0.6.
    let (a, b) = (mk(30, 0.0, 2.0, 4.0), mk(20, 100.0, 2.3, 4.0));
    let mut m = a.clone();
    merge(&mut m, b.clone(), 4);
    assert_eq!(m.count, 50);
    assert_eq!(m.ages.iter().map(|b| b.count).sum::<u32>(), 50, "the bins hold every head");
    assert!(m.ages.iter().any(|x| x.born_s == 0.0 && x.count == 30) && m.ages.iter().any(|x| x.born_s == 100.0 && x.count == 20), "both ages kept: {:?}", m.ages);
    for (got, want) in [(m.body, a.body + b.body), (m.reserve, a.reserve + b.reserve), (m.mineral, a.mineral + b.mineral), (m.energy, a.energy + b.energy), (m.dose, a.dose + b.dose)] {
        assert!(rel(got, want), "a store adds: {got} against {want}");
    }

    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let mut fauna = Fauna::new(config(|r| {
        r.death_per_s = 0.0;
        r.merge_m = 1.0;
    }));
    add(&mut fauna, a.clone());
    add(&mut fauna, b.clone());
    add(&mut fauna, mk(10, 50.0, 2.6, 0.6));
    ecology(&mut fauna, &w, &mut flora);
    let ps = pods(&fauna);
    assert_eq!(ps.len(), 2, "the two with one heading merge, the opposed one stays");
    assert_eq!(ps.iter().map(|p| p.count).collect::<Vec<_>>(), vec![50, 10]);
    assert_eq!(fauna.view().ledger.rimling.merges, 1);
}

/// **A lit lure takes one head of a flying pod**: a pod near a lanternjaw's lit lure is drawn
/// to it and the hungry jaw strikes, taking one head into its stomach and then recovering; a
/// second pod within the draw but out of the strike turns toward the lure.
#[test]
fn a_lit_lure_takes_one_head_of_a_flying_pod() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let mut fauna = Fauna::new(config(|r| r.death_per_s = 0.0));
    assert!(fauna.apply(&w, Command::IntroduceFounder { x: 16, z: 16, founder: Founder::Lanternjaw, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    let jaw = fauna.animals()[0].id;
    fauna.lane(|cx| {
        let a = &mut cx.animals[0];
        a.founder_state.lure = 1.0;
        a.eating = true;
        a.strike = None;
        if a.state == crate::State::Asleep {
            a.state = crate::State::Resting;
        }
    });
    let lures = crate::light::pod_lures(&fauna, &w.view());
    assert_eq!(lures.len(), 1, "fixture: the lure is lit");
    let l = lures[0];
    assert!(l.ready, "fixture: the jaw can strike");
    let cfg = fauna.config().rimling;
    assert!(cfg.lure_draw_m > 2.0 * cfg.lure_strike_m, "fixture: a draw wider than the strike");
    let mut near = RimlingPod { trip: Trip { to: [l.at[0] + 6.0, l.at[1], l.at[2]], ..Default::default() }, ..settled(&fauna, &w, &flora, LarvaHost::Stand(1), Site { x: 1, y: 2, z: 1 }, 20) };
    near.state = PodState::Flying { goal: None };
    near.pos = [l.at[0] + 0.5 * cfg.lure_strike_m, l.at[1], l.at[2]];
    let mut far = near.clone();
    let off = 0.5 * (cfg.lure_draw_m + cfg.lure_strike_m);
    far.pos = [l.at[0], l.at[1], l.at[2] + off];
    far.trip.to = [l.at[0], l.at[1], l.at[2] + off + 6.0];
    let organic0 = near.body / 20.0;
    let (pn, pf) = (add(&mut fauna, near), add(&mut fauna, far));
    let swallowed0 = fauna.view().ledger.swallowed.organic;
    motion(&mut fauna, &w, &mut flora);
    let v = fauna.view();
    assert_eq!(v.pods.get(pn).map(|p| p.count), Some(19), "one head taken");
    assert_eq!(v.ledger.lure_kills[RL.index()], 1);
    assert!(rel(v.ledger.rimling.adults_caught[CAUGHT_LURE].heads, 1.0));
    assert!(v.ledger.swallowed.organic - swallowed0 >= organic0 * 0.999, "into the jaw's stomach");
    let a = v.animal(jaw).expect("the jaw");
    assert!(a.strike.is_some_and(|s| s.phase == crate::StrikePhase::Recovery), "it recovers after the strike");
    let pf_now = v.pods.get(pf).expect("the far pod");
    let d = |p: [f64; 3]| ((p[0] - l.at[0]).powi(2) + (p[2] - l.at[2]).powi(2)).sqrt();
    assert!(d(pf_now.pos) < off - 1e-6, "the far pod is drawn toward the lure ({} from {off})", d(pf_now.pos));
    assert_eq!(pf_now.count, 20, "one strike a jaw a step");
    books_balance(&fauna, &flora, "lure");
}

/// **Deaths reach litter, never carrion**: a pod past its lineage's median life dies whole on
/// its host; its matter goes to the litter of the host's face, none to carrion.
#[test]
fn deaths_reach_litter_never_carrion() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let (site, id) = tree(&mut flora, &w, 10, 10);
    let mut fauna = Fauna::new(config(|r| r.lay_every_s = 1e9));
    let life = fauna.config().founder(RL).core.lifespan_median_s;
    assert!(life > 0.0);
    let mut p = settled(&fauna, &w, &flora, LarvaHost::Stand(id), site, 40);
    let dead_organic = p.body + p.reserve;
    fauna.tick = cubarium_voxel::ticks_at_least_one(2.0 * life);
    p.ages[0].born_s = 0.0;
    add(&mut fauna, p);
    let g0 = flora.view().ground_at(site).map_or((0.0, 0.0), |g| (g.litter, g.carrion));
    ecology(&mut fauna, &w, &mut flora);
    assert!(pods(&fauna).is_empty(), "the old pod dies whole");
    let b = fauna.view().ledger.rimling;
    assert!(rel(b.adults_died[ADULT_OLD].heads, 40.0), "of old age");
    let g1 = flora.view().ground_at(site).map_or((0.0, 0.0), |g| (g.litter, g.carrion));
    assert!(g1.0 - g0.0 >= 0.5 * dead_organic, "to the host's litter ({} of {dead_organic})", g1.0 - g0.0);
    assert_eq!(g1.1, g0.1, "never carrion");
    books_balance(&fauna, &flora, "deaths");
}

// ------------------------------------------------------------------ eaters

/// **The seedporter takes young on a low field patch**: a grounded seedporter's mouth over a
/// springturf patch holding exposed young finds them.
#[test]
fn a_seedporter_reaches_young_on_a_field_patch() {
    let w = world(true);
    let mut fc = flora_config();
    fc.groundcover_field = true;
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Springturf).wood_max;
    for z in 16..24 {
        for x in 16..24 {
            flora.apply(&w, FloraCommand::Seed { x, z, species: Plant::Springturf, wood });
        }
    }
    let mut fauna = Fauna::new(config(|_| {}));
    assert!(fauna.apply(&w, Command::IntroduceFounder { x: 20, z: 20, founder: Founder::Seedporter, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    let a = fauna.animals()[0];
    let phys = *fauna.config().founder(Founder::Seedporter);
    assert!(phys.eating_diet().eats(crate::Food::Larva), "fixture: the seedporter eats young");
    assert_eq!(crate::step::glider_larva_in_reach(&fauna, &w.view(), &flora.view(), &a, &phys), None, "no young yet");
    let n = crate::larva::patch_cells(&table(&fauna), V);
    let cell = Site { x: 20, y: 2, z: 20 };
    assert!(flora.view().field.cell_at(cell).is_some(), "fixture: a patch cell under the seedporter");
    let patch = LarvaHost::Field { anchor: crate::larva::patch_anchor(cell, n), species: Plant::Springturf };
    let body = young_body(&fauna);
    // Introduced with no flora: exposed (no cover read).
    fauna.introduce_larvae(RL, patch, cell, None, young(&fauna, 30.0, body, 100.0));
    let got = crate::step::glider_larva_in_reach(&fauna, &w.view(), &flora.view(), &a, &phys).map(|(h, _)| h);
    assert_eq!(got, Some(patch), "its mouth reaches the patch's young");
}

/// **The tree-guard takes young on its own tree only**: a colony on one tree, young on it and on
/// a tree in its reach; one colony step takes from its own tree and leaves the other's.
#[test]
fn the_colony_takes_young_on_its_own_tree_only() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let (home_site, home) = tree(&mut flora, &w, 10, 10);
    let (other_site, other) = tree(&mut flora, &w, 14, 10);
    let mut c = config(|_| {});
    assert!(c.colony.hunt_home_only, "the shipped rule");
    c.colony.worker_death_per_s = 0.0;
    c.colony.sap_workers_per_m2 = 0.0;
    c.colony.swarm_per_h = 0.0;
    c.colony.forage_m = 4.0;
    let mut t = c.founder(RL).larva.expect("the table");
    t.death_per_s = 0.0;
    t.crowd_death_per_s = 0.0;
    t.period_s = 1.0e9;
    c.founders[RL.index()].larva = Some(t);
    let mut fauna = Fauna::new(c);
    let body = young_body(&fauna);
    fauna.introduce_larvae(RL, LarvaHost::Stand(home), home_site, None, young(&fauna, 120.0, body, 100.0));
    fauna.introduce_larvae(RL, LarvaHost::Stand(other), other_site, None, young(&fauna, 120.0, body, 100.0));
    let id = fauna.introduce_colony(&w, &flora, LarvaHost::Stand(home), crate::colony::ColonyStart { workers: 400.0, pool_workers: 0.0 }).expect("fixture: a colony");
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::heuristic(Founder::Colony, teachers)));
    let s = crate::colony::stride_ticks(fauna.config()).max(1);
    fauna.tick = (fauna.tick / s + 1) * s;
    let mut born = Vec::new();
    fauna.lane(|cx| crate::colony::step(cx, &w.view(), &mut flora, &mut born));
    assert!(on(&fauna, LarvaHost::Stand(home)) < 120.0, "it takes young on its own tree");
    assert_eq!(on(&fauna, LarvaHost::Stand(other)), 120.0, "and none on a neighbour's");
}

// ------------------------------------------------------------------ books

/// **The books balance over a few hundred ticks** of the whole layer: founded eggs, young and
/// pods, a cohort ready to emerge, a shower; every tick each stage's heads and currencies are
/// what came in less what went out, and both layers' books close.
#[test]
fn currency_and_stage_books_balance_over_a_few_hundred_ticks() {
    let w = world(true);
    let mut flora = Flora::new(flora_config());
    let trees = [tree(&mut flora, &w, 10, 10), tree(&mut flora, &w, 12, 10), tree(&mut flora, &w, 10, 13), tree(&mut flora, &w, 14, 14)];
    let _ = vine(&mut flora, &w);
    let moist = crate::body::ground_moisture(&w.view(), 10, 2, 10);
    let mut fauna = Fauna::new(config(|r| {
        r.hop_s = 4.0;
        r.lay_every_s = 2.0;
        r.egg_mature_s = 3.0;
        r.death_per_s = 0.01;
        r.egg_hatch_moisture = 0.5 * moist;
        r.lay_moisture_min = 0.0;
        // Founded adults carry a small reserve; they lay from it all.
        r.lay_reserve_floor = 0.0;
    }));
    let plan = RimlingFounding { require_damp_soil: false, head_limit: usize::MAX, near: Some((11.0 * V, 11.0 * V, 2.0)), egg_cells: 2, eggs_per_cell: 30, young_hosts: 2, young_per_host: 20.0, pods: 2, heads_per_pod: 40 };
    let got = fauna.found_rimlings(&w, &flora, &plan);
    assert!(got.eggs > 0 && got.young > 0.0 && got.pods > 0, "fixture: every stage founded: {got:?}");
    let (_, target) = crate::larva::emerge_size(&fauna, RL).expect("a larva lineage");
    let period = table(&fauna).period_s;
    let (s, id) = trees[3];
    fauna.introduce_larvae_on(&flora, RL, LarvaHost::Stand(id), s, None, young(&fauna, 25.5, 0.999 * target, period));
    books_balance(&fauna, &flora, "founded");
    for k in 0..480 {
        if k == 100 {
            shower(&mut fauna);
        }
        fauna.step_with(&w, &mut flora, 1);
        books_balance(&fauna, &flora, &format!("tick {k}"));
    }
    let b = fauna.view().ledger.rimling;
    assert!(b.adults_emerged.heads > 0.0, "young emerged into pods");
    assert!(b.eggs_hatched.heads > 0.0, "eggs hatched after the shower");
    assert!(b.adults_laid.heads > 0.0, "pods laid");
    assert!(b.lifts > 0, "pods lifted");
    let stocks = fauna.view().rimling_stocks();
    assert!(stocks.adults > 0, "adults remain: {stocks:?}");
    // The cost by counts (read in the test log with --nocapture).
    eprintln!(
        "rimling cost over 480 ticks: young hosts stepped {}, pod moves {}, candidates read {}, lifts {}, splits {}, merges {}",
        b.work_young_hosts, b.work_pod_moves, b.work_candidates, b.lifts, b.splits, b.merges
    );
}

// ------------------------------------------------------------------ BIRTH-HITCHES helpers

/// A search's candidates as comparable text (`Debug` prints each number exactly).
fn shown(f: Found) -> (u64, String) {
    (f.work(), format!("{:?}", f.into_cands()))
}

/// BIRTH-HITCHES: **a vine's faces near a face, read from the index of every vine's faces, are
/// the box scan's**: from each face of the wall vine, at two reaches, with one face cropped bare
/// and a second vine's faces beside it on the same wall (another owner, never counted), at one
/// and three threads.
#[test]
fn a_vines_faces_read_from_the_index_are_the_box_scans() {
    let world = world(false);
    let mut flora = Flora::new(flora_config());
    let (id, faces) = vine(&mut flora, &world);
    let other = Face::new(WALL_X as u32, 3, WALL_Z, FaceDir::PosX);
    let id2 = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X as u32 + 1, y: 2, z: WALL_Z }, first: other, reserve: 100.0, lineage: None })
        .expect("fixture: a second vine");
    for y in 4..=6 {
        assert!(flora.cover_face(&world, id2, Face::new(WALL_X as u32, y, WALL_Z, FaceDir::PosX), 1.0), "fixture: the second vine's faces");
    }
    let bare = faces[2];
    while flora.crop(bare, 1.0).is_some() {}
    let view = world.view();
    let fv = flora.view();
    assert_eq!(fv.cover.face(bare).map(|f| f.leafiness), Some(0.0), "fixture: a face cropped bare");
    for threads in [1, 3] {
        let index = VineFaces::of(&fv, threads);
        assert_eq!(index.of_vine(id).len(), faces.len(), "every face of the vine, {threads} threads");
        for &at in &faces {
            for reach in [0.5, 1.0] {
                let scan = crate::larva::vine_faces_near(&view, &fv, id, at, reach);
                assert!(!scan.is_empty() || at == bare, "fixture: leaf near {at:?}");
                let read = crate::larva::vine_faces_near_of(&view, &fv, id, at, reach, index.of_vine(id));
                assert_eq!(format!("{read:?}"), format!("{scan:?}"), "from {at:?} within {reach} m, {threads} threads");
            }
        }
    }
}

/// BIRTH-HITCHES: **a search read ahead and brought up to date with the hosts eaten since is the
/// search made now**, candidate for candidate and with the same count read: three vaulttrees
/// and the wall vine in reach; then one tree stripped bare, one grazed, and the vine's nearest
/// face cropped bare and another grazed, each noted as the pod step notes a take.
#[test]
fn a_search_read_ahead_and_brought_up_to_date_is_the_search_made_now() {
    let world = world(false);
    let mut flora = Flora::new(flora_config());
    let (a, _) = tree(&mut flora, &world, 10, 6);
    let (b, _) = tree(&mut flora, &world, 14, 9);
    let (_c, _) = tree(&mut flora, &world, 9, 13);
    let (id, faces) = vine(&mut flora, &world);
    let cfg = RimlingConfig::default();
    let t = Larva::RIMLING;
    let p = [2.0, 1.2, 1.5];
    let reach = 4.0;
    let view = world.view();
    let (ahead, index) = {
        let fv = flora.view();
        let index = VineFaces::of(&fv, 2);
        (Found::search(&view, &fv, &cfg, &t, p, reach, Some(&index)), index)
    };
    let before = shown(Found::search(&view, &flora.view(), &cfg, &t, p, reach, None));
    assert!(before.1.contains("Vine") && before.1.matches("Stand").count() >= 3, "fixture: the trees and the vine are in reach: {}", before.1);

    let mut written = Written::default();
    let eat = |flora: &mut Flora, written: &mut Written, offer: crate::larva::Offer| {
        written.note(&flora.view(), &offer);
        crate::larva::take_leaf(flora, &offer, 1e9);
    };
    eat(&mut flora, &mut written, crate::larva::Offer::Stand(a, FaceLayer::Plant));
    let keep = edible(&flora, b) / 3.0;
    strip_to(&mut flora, b, keep);
    written.note(&flora.view(), &crate::larva::Offer::Stand(b, FaceLayer::Plant));
    let near = faces.iter().copied().min_by(|x, y| {
        let d = |f: Face| {
            let q = crate::larva::face_centre(f, V);
            (q.0 - p[0]).hypot(q.2 - p[2]).hypot(q.1 - p[1])
        };
        d(*x).total_cmp(&d(*y)).then(x.cmp(y))
    });
    eat(&mut flora, &mut written, crate::larva::Offer::Vine(vec![(near.expect("a face"), 1.0)]));
    let grazed = faces[5];
    let leaf = flora.view().cover.face(grazed).map_or(0.0, |f| f.leafiness);
    assert!(flora.crop(grazed, 0.3 * leaf * flora.config().latticevine.leaf_mass).is_some(), "fixture: a face grazed");
    written.note(&flora.view(), &crate::larva::Offer::Vine(vec![(grazed, 1.0)]));

    let fv = flora.view();
    let now = shown(Found::search(&view, &fv, &cfg, &t, p, reach, None));
    assert_ne!(now.1, before.1, "fixture: the takes changed what a search finds");
    assert_eq!(shown(Found::search(&view, &fv, &cfg, &t, p, reach, Some(&index))), now, "the index's search is the box scan's");
    let mut ahead = ahead;
    assert!(ahead.refresh(&view, &fv, &cfg, &t, &index, &written), "no patch was eaten");
    assert_eq!(shown(ahead), now, "brought up to date, the search read ahead is the search now");
    let _ = id;
}

/// BIRTH-HITCHES: a search read ahead is not brought up to date once a patch was eaten (a
/// patch's candidate reads its cells whole): the pod step searches afresh.
#[test]
fn a_search_read_ahead_is_searched_afresh_once_a_patch_is_eaten() {
    let world = world(false);
    let flora = Flora::new(flora_config());
    let cfg = RimlingConfig::default();
    let t = Larva::RIMLING;
    let view = world.view();
    let fv = flora.view();
    let index = VineFaces::of(&fv, 1);
    let mut ahead = Found::search(&view, &fv, &cfg, &t, [2.0, 1.0, 2.0], 2.0, Some(&index));
    let mut written = Written::default();
    written.note(&fv, &crate::larva::Offer::Field(Plant::Springturf, Vec::new()));
    assert!(!ahead.refresh(&view, &fv, &cfg, &t, &index, &written));
}
