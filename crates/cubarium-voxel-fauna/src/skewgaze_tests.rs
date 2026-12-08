//! RS-SKEWGAZE: the skewgaze's pairs, ground, hunting and nest, on small hand-built scenes.
//! Expectations come from the brief's rules and hand-worked cases; fixture values (clocks
//! shortened, upkeep switched off to isolate a mechanism) are labelled `fixture:`. No shipped
//! default is pinned.

use super::*;
use crate::nesting::{Chick, Nest, Patch};
use crate::perception::{Percept, Track, class};
use crate::pods::{AgeBin, Parcel, PodBins, PodState, RimlingPod};
use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

const V: f64 = 0.25;
const SG: Founder = Founder::Skewgaze;

/// A 64 × 64 soil plain at 0.25 m (16 m a side, 16 m of air), a torus, the day clock off; the
/// soil at field capacity so plants can stand on it.
fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A full-grown vaulttree on `(x, z)`.
fn vaulttree(flora: &mut Flora, world: &World, x: i64, z: u32) {
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: seed a vaulttree");
}

/// The plain, one full-grown vaulttree at its middle, and a fauna with `cfg`.
fn scene(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    scene_with(cfg, FloraConfig { groundcover_field: false, ..FloraConfig::default() })
}

fn scene_with(cfg: FaunaConfig, fc: FloraConfig) -> (World, Flora, Fauna) {
    let world = plain();
    let mut flora = Flora::new(fc);
    vaulttree(&mut flora, &world, 32, 32);
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    (world, flora, fauna)
}

/// A founded pair at the tree: `[female, male]`, and the nest site.
fn pair(fauna: &mut Fauna, world: &World, flora: &Flora) -> ([u64; 2], NestAt) {
    let ids = found_pair(fauna, world, flora, 8.0, 8.0).expect("fixture: a pair founded at the crowned vaulttree");
    let at = body(fauna, ids[0]).nesting.patch.and_then(|p| p.nest_at).expect("the female holds the ground");
    (ids, at)
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body")
}

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.animals().iter().any(|a| a.id == id)
}

/// A bird aloft at `(x, y, z)`; its id.
fn bird(fauna: &mut Fauna, world: &World, x: f64, y_m: f64, z: f64, female: bool) -> u64 {
    let pose = Pose { x, z, heading_rad: 0.0, y_m };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    let id = fauna.view().ledger.births - 1;
    fauna.body_mut(id).nesting.female = Some(female);
    id
}

/// Put body `id`'s mouth (its middle) at `p`.
fn mouth_at(fauna: &mut Fauna, id: u64, p: (f64, f64, f64)) {
    let h = crate::body_of(fauna.config(), &body(fauna, id)).expect("a body").height_m;
    fauna.body_mut(id).pose = Pose { x: p.0, y_m: p.1 - 0.5 * h, z: p.2, heading_rad: 0.0 };
}

/// One rimling's worth of matter, organic `o`.
fn parcel(o: f64) -> Parcel {
    Parcel { organic: o, mineral: 0.05 * o, energy: 18.0 * o, dose: 0.0 }
}

/// Book `t` as introduced (a fixture's matter put in by hand).
fn introduce(fauna: &mut Fauna, o: f64, m: f64, e: f64) {
    let l = fauna.ledger_mut();
    l.introduced_organic_in += o;
    l.introduced_mineral_in += m;
    l.introduced_energy_in += e;
}

/// A hatched nest of `chicks` (organic each) on `holder`, laid by `parents`, aged `age_s`;
/// booked as introduced.
fn hatched_nest(fauna: &mut Fauna, holder: u64, at: &NestAt, parents: [u64; 2], chicks: &[f64], age_s: f64) {
    let mut cs = [Chick::default(); crate::nesting::CHICK_SLOTS];
    for (k, &o) in chicks.iter().enumerate() {
        cs[k] = Chick { organic: o, mineral: 0.05 * o, energy: 18.0 * o, dose: 0.0, unfed_s: 0.0 };
        introduce(fauna, o, 0.05 * o, 18.0 * o);
    }
    fauna.body_mut(holder).nesting.nest = Some(Nest {
        site: at.site,
        count: chicks.len() as u32,
        organic: 0.0,
        mineral: 0.0,
        energy: 0.0,
        age_s,
        hatched: true,
        unfed_s: 0.0,
        owed: 0.0,
        present: false,
        chicks: cs,
        parents,
        fledged_any: false,
    });
}

/// Body `id`'s bill holding `p`, booked as introduced.
fn fill_bill(fauna: &mut Fauna, id: u64, p: Parcel) {
    introduce(fauna, p.organic, p.mineral, p.energy);
    fauna.body_mut(id).nesting.bill = Some(p);
}

/// The layer's held matter less what its books expect, per currency.
fn residual(fauna: &Fauna) -> [f64; 3] {
    let v = fauna.view();
    let l = v.ledger;
    [v.organic() - l.expected_organic(), v.mineral() - l.expected_mineral(), v.energy() - l.expected_energy()]
}

fn nests(fauna: &mut Fauna, world: &World, flora: &mut Flora, dt: f64, newborns: &mut Vec<Animal>) {
    let view = world.view();
    fauna.lane(|cx| nests_step(cx, &view, flora, dt, newborns));
}

// ------------------------------------------------------------------ the pair

/// **Two birds pair and the bond is reciprocal; relatedness is a preference**: a female with her
/// full brother beside her and an unrelated male a little further pairs with the unrelated one,
/// each holding the other as its mate; alone with her brother she still pairs with him. Two
/// females never pair.
#[test]
fn birds_pair_by_mutual_choice_preferring_distant_kin() {
    let (world, _flora, mut fauna) = scene(FaunaConfig::default());
    let view = world.view();
    let f = bird(&mut fauna, &world, 4.0, 3.0, 4.0, true);
    let brother = bird(&mut fauna, &world, 5.0, 3.0, 4.0, false);
    let other = bird(&mut fauna, &world, 7.0, 3.0, 4.0, false);
    let f2 = bird(&mut fauna, &world, 4.0, 3.0, 5.0, true);
    assert!(fauna.config().skewgaze.meet_m >= 3.5, "fixture: all four meet");
    // fixture: the female and her brother share both parents (no bodies stand for them).
    fauna.side_mut(|s| {
        s.kin.insert(f, crate::kin::Kin::of_birth(f, (900, None), Some((901, None))));
        s.kin.insert(brother, crate::kin::Kin::of_birth(brother, (900, None), Some((901, None))));
    });
    // fixture: the second female sits out (a nest of her own keeps her from pairing).
    let at = NestAt { stand: 0, site: body(&fauna, f2).site, point: [0.0; 3] };
    hatched_nest(&mut fauna, f2, &at, [f2, 0], &[0.001], 0.0);
    fauna.lane(|cx| pair_step(cx, &view));
    assert_eq!(mate_of(&fauna, f), Some(other), "she takes the unrelated male");
    assert_eq!(mate_of(&fauna, other), Some(f), "and he her: the bond is reciprocal");
    assert_eq!(mate_of(&fauna, brother), None);
    let mates = |id: u64| fauna.bonds_of(id).into_iter().filter(|b| b.kind == crate::bonds::BondKind::Mate).map(|b| b.peer).collect::<Vec<_>>();
    assert_eq!(mates(f), vec![other]);
    assert_eq!(mates(other), vec![f]);
    assert_eq!(fauna.view().ledger.skewgaze.pairings, 1);

    // Alone with her brother, she pairs with him.
    let (world, _flora, mut fauna) = scene(FaunaConfig::default());
    let f = bird(&mut fauna, &world, 4.0, 3.0, 4.0, true);
    let brother = bird(&mut fauna, &world, 5.0, 3.0, 4.0, false);
    fauna.side_mut(|s| {
        s.kin.insert(f, crate::kin::Kin::of_birth(f, (900, None), Some((901, None))));
        s.kin.insert(brother, crate::kin::Kin::of_birth(brother, (900, None), Some((901, None))));
    });
    let view = world.view();
    fauna.lane(|cx| pair_step(cx, &view));
    assert_eq!((mate_of(&fauna, f), mate_of(&fauna, brother)), (Some(brother), Some(f)), "a relative when no one else is there");
}

// ------------------------------------------------------------------ the ground

/// Body `id`'s percept holding one sighting of body `seen`.
fn sees(fauna: &mut Fauna, id: u64, seen: u64) {
    let o = body(fauna, seen);
    let me = body(fauna, id);
    let d = ((o.pose.x - me.pose.x).powi(2) + (o.pose.z - me.pose.z).powi(2)).sqrt();
    let mut tracks = [Track::default(); crate::perception::MAX_TRACKS];
    tracks[0] = Track { known: true, id: seen, lineage: SG.index() as u8, class: class::KIN, x: o.pose.x, z: o.pose.z, y_m: o.pose.y_m, d_m: d, ..Track::default() };
    let p = Percept { n: 1, tracks, ..Percept::default() };
    fauna.side_mut(|s| s.percepts.insert(id, p));
}

fn rebuild_claims(fauna: &mut Fauna, world: &World) {
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&world.view(), &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
}

/// **Either mate chases a stranger it sees inside the ground**: the male, seeing a stranger
/// inside the pair's disc, flies at it with a chase and his call, and the stranger shuns the
/// ground (the holder's); then the female, seeing another, does the same. A stranger outside the
/// disc is not chased.
#[test]
fn a_stranger_inside_the_ground_is_chased_by_either_mate() {
    let (world, flora, mut fauna) = scene(FaunaConfig::default());
    let view = world.view();
    let ([f, m], at) = pair(&mut fauna, &world, &flora);
    let r = fauna.config().skewgaze.ground_radius_m;
    let inside = bird(&mut fauna, &world, at.point[0] + 0.5 * r, at.point[1], at.point[2], false);
    let other = bird(&mut fauna, &world, at.point[0] - 0.5 * r, at.point[1], at.point[2], true);
    let outside = bird(&mut fauna, &world, at.point[0], at.point[1], at.point[2] + 1.5 * r, false);
    rebuild_claims(&mut fauna, &world);
    let fv = flora.view();
    for (resident, stranger) in [(m, inside), (f, other)] {
        sees(&mut fauna, resident, stranger);
        let chases = fauna.view().ledger.skewgaze.chases;
        let out = crate::own::Own::run_id(&mut fauna, resident, |o| steer_own(o, &view, &fv, 1.0)).expect("the resident");
        let (_, _, why) = out.expect("it steers");
        assert_eq!(why, crate::Steer::Nest);
        assert_eq!(body(&fauna, resident).nesting.chase.map(|c| c.0), Some(stranger), "it chases the stranger");
        assert_eq!(body(&fauna, stranger).nesting.shun.map(|s| s.0), Some(f), "the stranger shuns the pair's ground");
        assert_eq!(fauna.view().ledger.skewgaze.chases, chases + 1);
    }
    // One outside the disc: no chase.
    fauna.body_mut(m).nesting.chase = None;
    sees(&mut fauna, m, outside);
    crate::own::Own::run_id(&mut fauna, m, |o| steer_own(o, &view, &fv, 1.0));
    assert_eq!(body(&fauna, m).nesting.chase, None, "a bird outside the ground is left alone");
    assert_eq!(body(&fauna, outside).nesting.shun, None);
}

/// **A bellwing's patch and a skewgaze's ground overlap without blocking**: a pair founds its
/// ground on a tree a bellwing's patch already covers; each lineage's map holds only its own
/// disc, both covering the spot.
#[test]
fn bellwing_and_skewgaze_claims_overlap_without_blocking() {
    let (world, flora, mut fauna) = scene(FaunaConfig::default());
    let tree = {
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| s.species == Plant::Vaulttree).expect("the tree");
        ((f64::from(s.site.x) + 0.5) * V, (f64::from(s.site.z) + 0.5) * V)
    };
    let pose = Pose { x: tree.0, z: tree.1, heading_rad: 0.0, y_m: 2.0 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }));
    let bw = fauna.view().ledger.births - 1;
    fauna.body_mut(bw).nesting.patch = Some(Patch { x_m: tree.0, z_m: tree.1, r_m: 3.0, low_s: 0.0, male: None, nest_at: None });
    let ([f, _], at) = pair(&mut fauna, &world, &flora);
    assert!((at.point[0] - tree.0).abs() < 1e-9 && (at.point[2] - tree.1).abs() < 1e-9, "the pair nests in the tree under the bellwing's patch");
    rebuild_claims(&mut fauna, &world);
    let maps = &fauna.core().claims;
    assert_eq!(maps.of(Founder::Bellwing).at(tree.0, tree.1).map(|d| d.owner), Some(bw));
    assert_eq!(maps.of(SG).at(tree.0, tree.1).map(|d| d.owner), Some(f));
    assert_eq!((maps.of(Founder::Bellwing).discs().len(), maps.of(SG).discs().len()), (1, 1));
}

// ------------------------------------------------------------------ hunting

fn flying_pod(count: u32, at: (f64, f64, f64)) -> RimlingPod {
    let n = f64::from(count);
    RimlingPod {
        id: 0,
        pos: [at.0, at.1, at.2],
        prev_pos: [at.0, at.1, at.2],
        state: PodState::Flying { goal: None },
        count,
        body: n * 3e-4,
        reserve: n * 1e-4,
        mineral: n * 2e-5,
        energy: n * 7e-3,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Default::default(),
    }
}

/// **A bird takes exactly one head from a hand-placed flying pod**: a hungry bird with its mouth
/// at a flying pod of five claims one head; after the tick the pod holds four and the head's
/// matter is in the bird's stomach; the next decision, inside the catch clock, claims nothing.
#[test]
fn a_bird_takes_exactly_one_head_from_a_flying_pod() {
    let (world, mut flora, mut fauna) = scene(FaunaConfig::default());
    let view = world.view();
    let p = (4.0, 3.0, 4.0);
    let b = bird(&mut fauna, &world, p.0, p.1, p.2, true);
    mouth_at(&mut fauna, b, p);
    fauna.body_mut(b).eating = true;
    let pod = fauna.pods_mut().add(flying_pod(5, p)).expect("a pod");
    let whole = fauna.pods().get(pod).cloned().expect("the pod");
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    rebuild_claims(&mut fauna, &world);
    let fv = flora.view();
    let out = crate::own::Own::run_id(&mut fauna, b, |o| steer_own(o, &view, &fv, 1.0)).expect("the bird");
    assert_eq!(out.map(|x| x.2), Some(crate::Steer::Search), "it hunts the pod");
    assert_eq!(fauna.core().pod_catches.len(), 1, "one head claimed");
    let larva = Food::Larva.index();
    let gut0 = body(&fauna, b).stomach.pools[larva].organic;
    fauna.step(&world, &mut flora);
    let left = fauna.pods().get(pod).cloned().expect("four heads left");
    assert_eq!(left.count, 4, "the pod lost exactly one head");
    let head = whole.organic() - left.organic();
    assert!((head - whole.organic() / 5.0).abs() <= 1e-12 * whole.organic(), "one head's share");
    assert_eq!(fauna.view().ledger.rimling.caught, 1);
    let gut = body(&fauna, b).stomach.pools[larva].organic;
    assert!((gut - gut0 - head).abs() <= 0.02 * head, "the head is in its stomach: {gut0} -> {gut}, head {head}");
    // Inside its catch clock it claims no more.
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    mouth_at(&mut fauna, b, p);
    let fv = flora.view();
    crate::own::Own::run_id(&mut fauna, b, |o| steer_own(o, &view, &fv, 1.0));
    assert!(fauna.core().pod_catches.is_empty(), "one catch per cooldown");
}

/// **Small prey by size**: a grown littershredder is refused, a small one (at most the knob's
/// share of the bird) is taken whole into its kill: gone from the world, its matter in the
/// bird's stomach as far as it holds and the rest lying as remains.
#[test]
fn a_grown_littershredder_is_refused_and_a_small_one_taken() {
    let (world, mut flora, mut fauna) = scene(FaunaConfig::default());
    let view = world.view();
    let place = |fauna: &mut Fauna, x: i64, body: f64| {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z: 8, founder: Founder::Blind, stores: StartingStores { body, reserve: 1.0 }, heading_rad: 0.0 }), "fixture: a littershredder");
        fauna.view().ledger.births - 1
    };
    let cfg = fauna.config().clone();
    // fixture: the small one halfway between a littershredder's smallest living body and the
    // bird's window (the bird arrives full grown), as a share of its own adult.
    let shred = cfg.founder(Founder::Blind).core;
    let window = cfg.skewgaze.prey_max_ratio * cfg.founder(SG).core.body_max;
    let grown = place(&mut fauna, 8, 1.0);
    let small = place(&mut fauna, 20, 0.5 * (shred.body_min + window) / shred.body_max);
    let b = bird(&mut fauna, &world, 2.0, 3.0, 2.0, true);
    let me = body(&fauna, b);
    assert!(body(&fauna, small).body <= cfg.skewgaze.prey_max_ratio * me.body, "fixture: the small one fits the bird's window");
    assert!(!small_prey(&cfg, &me, &body(&fauna, grown)), "a grown littershredder is too big");
    assert!(small_prey(&cfg, &me, &body(&fauna, small)));
    // At the grown one: nothing taken.
    for (target, taken) in [(grown, false), (small, true)] {
        let o = body(&fauna, target);
        let h = crate::body_of(&cfg, &o).expect("a body").height_m;
        mouth_at(&mut fauna, b, (o.pose.x, o.pose.y_m + 0.5 * h, o.pose.z));
        fauna.body_mut(b).eating = true;
        fauna.body_mut(b).nesting.strike = Some(target);
        let gut0 = body(&fauna, b).stomach.organic();
        fauna.lane(|cx| prey_step(cx, &view, &mut flora));
        assert_eq!(alive(&fauna, target), !taken, "littershredder {target}");
        assert_eq!(body(&fauna, b).stomach.organic() > gut0, taken);
    }
    assert_eq!(fauna.view().ledger.skewgaze.prey_taken, 1);
}

// ------------------------------------------------------------------ the nest

/// **Delivery only within reach of the nest's point, in 3D; the books balance through it**: a
/// male with a rimling in his bill directly above the nest, out of reach, keeps it; within
/// reach, the hungry chick takes the prey yield of it and the rest falls to the
/// litter, and the layer's books close as they did before.
#[test]
fn delivery_needs_the_nest_within_reach_and_the_books_balance() {
    let (world, mut flora, mut fauna) = scene(FaunaConfig::default());
    let ([f, m], at) = pair(&mut fauna, &world, &flora);
    let t = fauna.config().skewgaze;
    let body_max = fauna.config().founder(SG).core.body_max;
    let egg = t.egg_fraction * body_max;
    // fixture: a chick at egg size, a fifth of the way through its feeding: hungry.
    hatched_nest(&mut fauna, f, &at, [f, m], &[egg], t.incubation_s + 0.2 * t.nestling_s);
    let catch = parcel(3e-4);
    fill_bill(&mut fauna, m, catch);
    let point = (at.point[0], at.point[1], at.point[2]);
    mouth_at(&mut fauna, m, (point.0, point.1 + t.nest_reach_m + 0.3, point.2));
    let before = residual(&fauna);
    let mut born = Vec::new();
    nests(&mut fauna, &world, &mut flora, 0.0, &mut born);
    assert_eq!(body(&fauna, m).nesting.bill, Some(catch), "out of reach above the nest: he keeps it");
    assert_eq!(fauna.view().ledger.skewgaze.deliveries, 0);
    mouth_at(&mut fauna, m, (point.0, point.1 + 0.5 * t.nest_reach_m, point.2));
    nests(&mut fauna, &world, &mut flora, 0.0, &mut born);
    assert_eq!(body(&fauna, m).nesting.bill, None, "within reach: delivered");
    let chick = body(&fauna, f).nesting.nest.expect("the nest").chicks[0];
    let y = fauna.config().founder(SG).yield_by_food[Food::Larva.index()];
    assert!((chick.organic - (egg + y * catch.organic)).abs() <= 1e-15, "the chick keeps the prey yield");
    assert_eq!(fauna.view().ledger.skewgaze.deliveries, 1);
    let after = residual(&fauna);
    for k in 0..3 {
        assert!((after[k] - before[k]).abs() <= 1e-12 * (1.0 + before[k].abs()), "currency {k}: residual {} -> {}", before[k], after[k]);
    }
}

/// **One chick of two can fledge on scarce food**: a rimling every step, nine tenths of what one
/// chick's growth needs, goes to the hungry chick holding the most; the bigger chick is fed every
/// time and fledges, the smaller is never fed and starves.
#[test]
fn one_chick_of_two_fledges_on_scarce_food() {
    let mut cfg = FaunaConfig::default();
    // fixture: short clocks, and no chick upkeep, so the supply is the growth alone.
    cfg.skewgaze.nestling_s = 200.0;
    cfg.skewgaze.chick_starve_s = 40.0;
    cfg.skewgaze.chick_upkeep_share = 0.0;
    let (world, mut flora, mut fauna) = scene(cfg);
    let ([f, m], at) = pair(&mut fauna, &world, &flora);
    let t = fauna.config().skewgaze;
    let body_max = fauna.config().founder(SG).core.body_max;
    let egg = t.egg_fraction * body_max;
    let y = fauna.config().founder(SG).yield_by_food[Food::Larva.index()];
    hatched_nest(&mut fauna, f, &at, [f, m], &[1.01 * egg, egg], t.incubation_s);
    mouth_at(&mut fauna, m, (at.point[0], at.point[1], at.point[2]));
    let dt = 2.0;
    let growth = (t.fledge_fraction - t.egg_fraction) * body_max / t.nestling_s * dt;
    let mut born = Vec::new();
    for _ in 0..2_000 {
        if fauna.view().ledger.skewgaze.fledged + fauna.view().ledger.skewgaze.chicks_starved >= 2 {
            break;
        }
        if body(&fauna, m).nesting.bill.is_none() {
            fill_bill(&mut fauna, m, parcel(0.9 * growth / y));
        }
        nests(&mut fauna, &world, &mut flora, dt, &mut born);
    }
    let l = fauna.view().ledger.skewgaze;
    assert_eq!((l.fledged, l.chicks_starved), (1, 1), "one fledged, one starved");
    assert_eq!(born.len(), 1);
    assert!(born[0].organic() + born[0].fuel >= t.fledge_fraction * body_max * (1.0 - 1e-9) - 1e-12, "the fledgling is grown");
    assert_eq!(born[0].nesting.fledged.map(|x| x.0), Some(f));
    assert!(body(&fauna, f).nesting.nest.is_none(), "the nest record ends");
}

/// **A widow finishes the brood but lays no clutch alone**: the holder dies with a chick in the
/// nest; her mate takes the ground and the nest, feeds the chick to fledging, and with the brood
/// done and every wait passed lays nothing.
#[test]
fn a_widow_finishes_the_brood_and_lays_no_clutch_alone() {
    let mut cfg = FaunaConfig::default();
    // fixture: short clocks, no upkeep, no waits after a brood.
    cfg.skewgaze.nestling_s = 100.0;
    cfg.skewgaze.chick_upkeep_share = 0.0;
    cfg.skewgaze.brood_interval_s = 0.0;
    cfg.skewgaze.retry_s = 0.0;
    let (world, mut flora, mut fauna) = scene(cfg);
    let view = world.view();
    let ([f, m], at) = pair(&mut fauna, &world, &flora);
    let t = fauna.config().skewgaze;
    let body_max = fauna.config().founder(SG).core.body_max;
    hatched_nest(&mut fauna, f, &at, [f, m], &[t.egg_fraction * body_max], t.incubation_s);
    fauna.lane(|cx| {
        let j = cx.animals.binary_search_by_key(&f, |a| a.id).expect("her");
        crate::step::kill_into(cx, &mut flora, j, crate::Departure::Killed { by: Founder::Lanternjaw }, Some(&view), None);
    });
    assert!(!alive(&fauna, f));
    let widow = body(&fauna, m);
    assert!(widow.nesting.patch.is_some() && widow.nesting.nest.is_some(), "he holds the ground and the nest");
    assert_eq!(fauna.view().ledger.skewgaze.widowed, 1);
    mouth_at(&mut fauna, m, (at.point[0], at.point[1], at.point[2]));
    let y = fauna.config().founder(SG).yield_by_food[Food::Larva.index()];
    let mut born = Vec::new();
    for _ in 0..500 {
        if fauna.view().ledger.skewgaze.fledged > 0 {
            break;
        }
        if body(&fauna, m).nesting.bill.is_none() {
            fill_bill(&mut fauna, m, parcel(0.05 * body_max / y));
        }
        nests(&mut fauna, &world, &mut flora, 2.0, &mut born);
    }
    assert_eq!(fauna.view().ledger.skewgaze.fledged, 1, "the widow raised the chick");
    // Every wait passed, with reserve to spare: no clutch alone.
    for _ in 0..5 {
        nests(&mut fauna, &world, &mut flora, 2.0, &mut born);
    }
    assert!(body(&fauna, m).nesting.nest.is_none(), "no clutch alone");
    assert_eq!(fauna.view().ledger.skewgaze.broods, 0);
}

/// **Fruit keeps the adults while the chicks starve**: with no rimling caught, a hungry parent
/// at a fruiting crown bites fruit into its own stomach at every step, and none of it reaches the
/// chicks, which starve when their clock runs out.
#[test]
fn fruit_feeds_an_adult_while_its_chicks_starve() {
    let mut cfg = FaunaConfig::default();
    cfg.skewgaze.chick_starve_s = 20.0;
    // fixture: lanternberries that hang fruit fast and never drop it (the colonist's fixture).
    let mut fc = FloraConfig { groundcover_field: false, ..FloraConfig::default() };
    fc.lanternberry.fruit_per_s = 1e-3;
    fc.lanternberry.fruit_cap = 2e-3;
    fc.lanternberry.fruit_drop_s = 1e9;
    fc.lanternberry.fruit_mineral_fraction = 0.01;
    fc.lanternberry.propagule_rate = 0.0;
    fc.lanternberry.flower_s = 0.0;
    fc.lanternberry.fruit_rest_s = 0.0;
    let (mut world, mut flora, mut fauna) = scene_with(cfg, fc);
    let ([f, m], at) = pair(&mut fauna, &world, &flora);
    let wood = flora.config().species(Plant::Lanternberry).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 12, z: 12, species: Plant::Lanternberry, wood }), "fixture: a lanternberry");
    for _ in 0..40 {
        flora.step(&mut world);
    }
    let crown = {
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| s.species == Plant::Lanternberry).expect("the lanternberry");
        assert!(s.fruit > 0.0, "fixture: the lanternberry hangs fruit: {}", s.fruit);
        let (lo, hi) = crate::encounter::crown_slab_m(&fv, s, V);
        ((f64::from(s.site.x) + 0.5) * V, 0.5 * (lo + hi), (f64::from(s.site.z) + 0.5) * V)
    };
    let t = fauna.config().skewgaze;
    let body_max = fauna.config().founder(SG).core.body_max;
    let egg = t.egg_fraction * body_max;
    hatched_nest(&mut fauna, f, &at, [f, m], &[egg, egg], t.incubation_s + 0.5 * t.nestling_s);
    mouth_at(&mut fauna, m, crown);
    let view = world.view();
    let mut born = Vec::new();
    let mut fruit0 = 0.0;
    for _ in 0..40 {
        fauna.body_mut(m).eating = true;
        let gut = body(&fauna, m).stomach.pools[Food::Fruit.index()].organic;
        let before = fauna.view().ledger.skewgaze.fruit_organic;
        fauna.lane(|cx| fruit_step(cx, &view, &mut flora, 2.0));
        let bit = fauna.view().ledger.skewgaze.fruit_organic - before;
        assert!((body(&fauna, m).stomach.pools[Food::Fruit.index()].organic - gut - bit).abs() <= 1e-15, "what it bit is in its stomach");
        fruit0 += bit;
        let chicks = body(&fauna, f).nesting.nest.map(|n| n.total().organic);
        nests(&mut fauna, &world, &mut flora, 2.0, &mut born);
        if let (Some(c0), Some(c1)) = (chicks, body(&fauna, f).nesting.nest.map(|n| n.total().organic)) {
            assert!(c1 <= c0, "no fruit reaches the chicks");
        }
    }
    assert!(fruit0 > 0.0, "the adult ate fruit");
    assert_eq!(fauna.view().ledger.skewgaze.chicks_starved, 2, "the chicks starved");
    assert!(alive(&fauna, m) && alive(&fauna, f));
}
