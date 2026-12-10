//! RS-SKEWGAZE-TESTS: independent tests of the skewgaze (bonded territorial pairs that hunt
//! rimlings, flying or settled, fall back to fruit and carry rimlings to chicks in the nest record).
//!
//! Expectations come from the requirement (`/build/scratch/RS-SKEWGAZE/brief.md`, "Interim
//! picks" and "Deliver" 1-5; plan section 2 "Skewgaze"; the owner's "Pest review" and "Bonded
//! groups review") and from hand-worked numbers on small scenes, never from current output. No
//! shipped default is pinned: where a clock or rate matters the test sets its own value
//! (`fixture:`) or states the relation it relies on. Pods are placed by hand through the
//! groundwork's `PodField`. The skewgaze's own step is driven through its public-in-crate entry
//! ([`skewgaze::step`]) for one full clock period at a time, so the test does not depend on
//! which tick of the period it runs on.

use crate::kin::Kin;
use crate::nesting::{Chick, Nest, NestAt, Patch};
use crate::perception::{Percept, Track, class};
use crate::pods::{AgeBin, PodBins, PodState, RimlingPod};
use crate::skewgaze::{self, mate_of, small_prey, steer_own};
use crate::{Animal, Command, Departure, Fauna, FaunaConfig, Food, Founder, Pose, StartingStores, Steer};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species as Plant};

const V: f64 = 0.25;
const SG: Founder = Founder::Skewgaze;

// ------------------------------------------------------------------ fixtures

/// A 64 x 64 soil plain at 0.25 m (16 m a side, 16 m of air), the day clock off, the soil damp
/// enough for plants to stand.
fn plain(topology: Topology) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: V,
        topology,
        seed: 23,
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

/// A plain with full-grown vaulttrees at the given voxel columns, and a fauna on `cfg` with its
/// generic births off (the skewgaze's own step is driven by hand).
fn scene(cfg: FaunaConfig, topology: Topology, trees: &[(i64, u32)], fc: FloraConfig) -> (World, Flora, Fauna) {
    let world = plain(topology);
    let mut flora = Flora::new(fc);
    let wood = flora.config().species(Plant::Vaulttree).wood_max;
    for &(x, z) in trees {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species: Plant::Vaulttree, wood }), "fixture: a vaulttree at {x},{z}");
    }
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    (world, flora, fauna)
}

fn flora_cfg() -> FloraConfig {
    FloraConfig { groundcover_field: false, ..FloraConfig::default() }
}

/// One tree in the middle of a torus.
fn one_tree(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    scene(cfg, Topology::Torus, &[(32, 32)], flora_cfg())
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).unwrap_or_else(|| panic!("body {id} is in the layer"))
}

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.animals().iter().any(|a| a.id == id)
}

/// A skewgaze placed aloft at `(x, y, z)` with full stores; its id.
fn bird(fauna: &mut Fauna, world: &World, (x, y_m, z): (f64, f64, f64), female: bool) -> u64 {
    let pose = Pose { x, z, heading_rad: 0.0, y_m };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    let id = fauna.view().ledger.births - 1;
    fauna.body_mut(id).nesting.female = Some(female);
    id
}

/// The first crowned vaulttree's column centre, metres.
fn tree_xz(flora: &Flora) -> (f64, f64) {
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| s.species == Plant::Vaulttree).expect("fixture: a vaulttree");
    ((f64::from(s.site.x) + 0.5) * V, (f64::from(s.site.z) + 0.5) * V)
}

/// A pair (`[female, male]`) holding the ground at the vaulttree, and where its nest is: two
/// unpaired grown birds placed in flight beside the tree, paired and settled by one period of the
/// skewgaze's own step, laying held off for that period. (Not through `found_pair`, which this tip cannot place: see
/// `found_pair_places_a_bonded_pair_at_a_crowned_vaulttree`.)
fn founded(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> ([u64; 2], NestAt) {
    let (x, z) = tree_xz(flora);
    let f = bird(fauna, world, (x + 0.5, 3.0, z), true);
    let m = bird(fauna, world, (x + 1.0, 3.0, z), false);
    // fixture: no clutch while founding (each test lays its own nest, or none).
    let floor = fauna.config().skewgaze.lay_floor;
    fauna.config_mut().skewgaze.lay_floor = 1.0; // the whole reserve cap: a full reserve never pays a clutch
    sg_period(fauna, world, flora);
    fauna.config_mut().skewgaze.lay_floor = floor;
    assert_eq!(mate_of(fauna, f), Some(m), "fixture: the two pair");
    let at = body(fauna, f).nesting.patch.and_then(|p| p.nest_at).expect("fixture: the female holds the ground with its nest");
    ([f, m], at)
}

/// The middle of body `id` (where its mouth is) moved to `p`.
fn mouth_at(fauna: &mut Fauna, id: u64, p: (f64, f64, f64)) {
    let h = crate::body_of(fauna.config(), &body(fauna, id)).expect("a body plan").height_m;
    let heading_rad = body(fauna, id).pose.heading_rad;
    fauna.body_mut(id).pose = Pose { x: p.0, y_m: p.1 - 0.5 * h, z: p.2, heading_rad };
}

/// A coordinate on the 16 m plain, wrapped into it.
fn wrap(x: f64) -> f64 {
    x.rem_euclid(64.0 * V)
}

/// Body `id` moved so its middle is at `p`, its support face the one under it (as a placement
/// there would have it).
fn move_to(fauna: &mut Fauna, world: &World, id: u64, p: (f64, f64, f64)) {
    mouth_at(fauna, id, p);
    let a = body(fauna, id);
    let phys = *fauna.config().founder(SG);
    let flight = phys.flight.expect("a flyer");
    let (site, _) = crate::flight::placement(&world.view(), &phys, &flight, a.body, &a.pose).expect("fixture: a placeable spot");
    fauna.body_mut(id).site = site;
}

/// Matter put in by hand, booked as introduced so the books still close.
fn book_in(fauna: &mut Fauna, o: f64, m: f64, e: f64) {
    let l = fauna.ledger_mut();
    l.introduced_organic_in += o;
    l.introduced_mineral_in += m;
    l.introduced_energy_in += e;
}

/// A hatched nest on `holder` with chicks of the given organic matter, `age_s` after laying.
fn nest_with(fauna: &mut Fauna, holder: u64, at: &NestAt, parents: [u64; 2], chicks: &[f64], age_s: f64) {
    let mut cs = [Chick::default(); crate::nesting::CHICK_SLOTS];
    for (k, &o) in chicks.iter().enumerate() {
        cs[k] = Chick { organic: o, mineral: 0.04 * o, energy: 20.0 * o, dose: 0.0, unfed_s: 0.0 };
        book_in(fauna, o, 0.04 * o, 20.0 * o);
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

/// A rimling's worth of matter in body `id`'s bill, booked in.
fn bill(fauna: &mut Fauna, id: u64, o: f64) -> crate::pods::Parcel {
    let p = crate::pods::Parcel { organic: o, mineral: 0.04 * o, energy: 20.0 * o, dose: 0.0 };
    book_in(fauna, p.organic, p.mineral, p.energy);
    fauna.body_mut(id).nesting.bill = Some(p);
    p
}

/// A pod of `count` heads at `pos` in `state`, its matter booked in; its id.
fn pod(fauna: &mut Fauna, count: u32, pos: (f64, f64, f64), state: PodState) -> u64 {
    let n = f64::from(count);
    let p = RimlingPod {
        id: 0,
        pos: [pos.0, pos.1, pos.2],
        prev_pos: [pos.0, pos.1, pos.2],
        state,
        count,
        body: n * 2.0e-4,
        reserve: n * 0.6e-4,
        mineral: n * 1.5e-5,
        energy: n * 5.0e-3,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Default::default(),
    };
    book_in(fauna, p.body + p.reserve, p.mineral, p.energy);
    fauna.pods_mut().add(p).expect("fixture: a pod")
}

const FLYING: PodState = PodState::Flying { goal: None };

/// The frozen view's flying-pod bins and claim maps as a tick would build them before deciding.
fn freeze(fauna: &mut Fauna, world: &World) {
    let view = world.view();
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&view, &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
}

/// Body `id`'s decision, by day (`daylight`), on the frozen view.
fn decide(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64, daylight: f64) -> Option<(crate::controller::Actions, f64, Steer)> {
    let view = world.view();
    let fv = flora.view();
    crate::own::Own::run_id(fauna, id, |o| steer_own(o, &view, &fv, daylight)).expect("the body decides")
}

/// Body `id`'s senses holding exactly the bodies `seen` (an empty list: it sees nothing).
fn sees(fauna: &mut Fauna, id: u64, seen: &[u64]) {
    let me = body(fauna, id);
    let mut tracks = [Track::default(); crate::perception::MAX_TRACKS];
    for (k, &s) in seen.iter().enumerate() {
        let o = body(fauna, s);
        let d = ((o.pose.x - me.pose.x).powi(2) + (o.pose.z - me.pose.z).powi(2)).sqrt();
        let lineage = o.founder.map_or(0, |f| f.index() as u8);
        tracks[k] = Track { known: true, id: s, lineage, class: class::KIN, x: o.pose.x, z: o.pose.z, y_m: o.pose.y_m, d_m: d, ..Track::default() };
    }
    let p = Percept { n: seen.len() as u8, tracks, ..Percept::default() };
    fauna.side_mut(|s| s.percepts.insert(id, p));
}

/// **One full period of the skewgaze's clock**: its step offered at each of `step_s`'s ticks
/// in turn (it runs at exactly one of them), its fledglings put into the layer as the births'
/// lane does. The new bodies' ids.
fn sg_period(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> Vec<u64> {
    let view = world.view();
    let every = cubarium_voxel::ticks_at_least_one(fauna.config().skewgaze.step_s.max(DT));
    let mut ids = Vec::new();
    for _ in 0..every {
        fauna.tick += 1;
        fauna.lane(|cx| {
            let mut born = Vec::new();
            skewgaze::step(cx, &view, flora, &mut born);
            for n in born {
                ids.push(n.id);
                cx.insert(n);
            }
        });
    }
    ids
}

/// Body `id` killed where it is (a death with a corpse).
fn kill(fauna: &mut Fauna, world: &World, flora: &mut Flora, id: u64) {
    let view = world.view();
    fauna.lane(|cx| {
        let j = cx.animals.binary_search_by_key(&id, |a| a.id).expect("the body to kill");
        crate::step::kill_into(cx, flora, j, Departure::Killed { by: Founder::Lanternjaw }, Some(&view), None);
    });
    assert!(!alive(fauna, id), "fixture: body {id} died");
}

/// The layer's held matter less what its books expect, per currency.
fn residual(fauna: &Fauna) -> [f64; 3] {
    let v = fauna.view();
    let l = v.ledger;
    [v.organic() - l.expected_organic(), v.mineral() - l.expected_mineral(), v.energy() - l.expected_energy()]
}

fn assert_books_unchanged(fauna: &Fauna, before: [f64; 3], what: &str) {
    let v = fauna.view();
    let scale = [v.organic(), v.mineral(), v.energy()];
    let after = residual(fauna);
    for k in 0..3 {
        // Float sums over a few dozen transfers: a relative 1e-9 of the layer's holding.
        let tol = 1e-9 * (scale[k].abs() + before[k].abs()) + 1e-15;
        assert!((after[k] - before[k]).abs() <= tol, "{what}: currency {k} residual {} -> {}", before[k], after[k]);
    }
}

fn litter_at(flora: &Flora, s: Site) -> f64 {
    flora.view().ground.iter().find(|g| g.site == s).map_or(0.0, |g| g.litter)
}

fn body_max(fauna: &Fauna) -> f64 {
    fauna.config().founder(SG).core.body_max
}

fn larva_yield(fauna: &Fauna) -> f64 {
    fauna.config().founder(SG).yield_by_food[Food::Larva.index()]
}

/// fixture: chick clocks short enough to run in a test, and no chick upkeep unless a test says
/// so, so a chick's growth is what it is fed.
fn short_nest() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.skewgaze.nestling_s = 40.0;
    cfg.skewgaze.chick_starve_s = 12.0;
    cfg.skewgaze.chick_upkeep_share = 0.0;
    cfg
}

// ------------------------------------------------------------------ the pair

/// **The bond is reciprocal and stays the authority after a death**: a founded pair names each
/// other as mates; when the male dies the female has no mate (the dead are not partners), her
/// ground no longer names him, and a grown unrelated male who meets her becomes her mate, the
/// bond again reciprocal and her ground naming him. She keeps her ground through it.
#[test]
fn the_mate_bond_is_reciprocal_and_a_death_frees_the_survivor() {
    let mut cfg = FaunaConfig::default();
    // fixture: no clutch (a bird holding eggs or chicks finishes its brood before it pairs).
    cfg.skewgaze.lay_floor = 1.0; // the whole reserve cap: a full reserve never pays a clutch
    let (world, mut flora, mut fauna) = one_tree(cfg);
    let ([f, m], _) = founded(&mut fauna, &world, &mut flora);
    assert_eq!((mate_of(&fauna, f), mate_of(&fauna, m)), (Some(m), Some(f)), "a founded pair is bonded both ways");
    let ground = body(&fauna, f).nesting.patch.expect("her ground");

    kill(&mut fauna, &world, &mut flora, m);
    assert_eq!(mate_of(&fauna, f), None, "a dead bird is no one's mate");
    assert!(fauna.bonds_of(f).iter().all(|b| b.peer != m), "her table forgets the dead");
    sg_period(&mut fauna, &world, &mut flora);
    let p = body(&fauna, f).nesting.patch.expect("the widow keeps her ground");
    assert_eq!(p.male, None, "her ground names no dead mate");
    assert!((p.x_m - ground.x_m).abs() < 1e-9 && (p.z_m - ground.z_m).abs() < 1e-9);

    // A grown stranger male within meeting distance (meet_m is a knob: placed at a quarter of it).
    let meet = fauna.config().skewgaze.meet_m;
    let fp = body(&fauna, f).pose;
    let n = bird(&mut fauna, &world, (fp.x + 0.25 * meet, fp.y_m, fp.z), false);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!((mate_of(&fauna, f), mate_of(&fauna, n)), (Some(n), Some(f)), "the survivor pairs again, both ways");
    let mates = |fauna: &Fauna, id: u64| fauna.bonds_of(id).into_iter().filter(|b| b.kind == crate::bonds::BondKind::Mate).map(|b| b.peer).collect::<Vec<_>>();
    assert_eq!(mates(&fauna, f), vec![n], "one mate slot, the new male's");
    assert_eq!(mates(&fauna, n), vec![f]);
    assert_eq!(body(&fauna, f).nesting.patch.and_then(|p| p.male), Some(n), "the ground follows the bond");
}

/// **Mate choice prefers the less related, and a relative is still taken when alone**: a female
/// with her full brother (relatedness 1/2) beside her and her half brother (1/4) three times as
/// far pairs with the half brother; with only the full brother there she pairs with him (the
/// owner: relatedness is a preference, not a ban). Distance alone would pick the full brother,
/// and a related/unrelated test alone would see no difference between them.
#[test]
fn mate_choice_prefers_the_less_related_and_still_pairs_with_a_relative() {
    let kin_of = |fauna: &mut Fauna, id: u64, mother: u64, father: u64| {
        fauna.side_mut(|s| s.kin.insert(id, Kin::of_birth(id, (mother, None), Some((father, None)))));
    };
    let (world, mut flora, mut fauna) = scene(FaunaConfig::default(), Topology::Torus, &[], flora_cfg());
    let meet = fauna.config().skewgaze.meet_m;
    assert!(meet > 3.0, "fixture: every bird here is within meeting distance of her");
    let f = bird(&mut fauna, &world, (4.0, 3.0, 4.0), true);
    let full = bird(&mut fauna, &world, (5.0, 3.0, 4.0), false);
    let half = bird(&mut fauna, &world, (7.0, 3.0, 4.0), false);
    // fixture: parents 900 and 901 for her and the full brother; 900 and 902 for the half brother.
    kin_of(&mut fauna, f, 900, 901);
    kin_of(&mut fauna, full, 900, 901);
    kin_of(&mut fauna, half, 900, 902);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!(mate_of(&fauna, f), Some(half), "she takes the less related male though he is further");
    assert_eq!(mate_of(&fauna, half), Some(f));
    assert_eq!(mate_of(&fauna, full), None);

    let (world, mut flora, mut fauna) = scene(FaunaConfig::default(), Topology::Torus, &[], flora_cfg());
    let f = bird(&mut fauna, &world, (4.0, 3.0, 4.0), true);
    let full = bird(&mut fauna, &world, (5.0, 3.0, 4.0), false);
    kin_of(&mut fauna, f, 900, 901);
    kin_of(&mut fauna, full, 900, 901);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!((mate_of(&fauna, f), mate_of(&fauna, full)), (Some(full), Some(f)), "alone with a relative, she still pairs");
}

// ------------------------------------------------------------------ the ground

/// **Either mate chases a stranger it sees inside the ground; the stranger keeps off a while and
/// may come back after**: a stranger inside the disc that the male does not see is left alone;
/// seen, the male chases it and it shuns the pair's ground, flying out of it; the female, seeing
/// a second stranger, does the same. When the shun has run out the first stranger no longer
/// flies out, and seen inside again it is chased again.
#[test]
fn either_mate_chases_a_seen_stranger_which_keeps_off_until_its_shun_ends() {
    let (world, mut flora, mut fauna) = one_tree(FaunaConfig::default());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let r = body(&fauna, f).nesting.patch.expect("her ground").r_m;
    let (cx, cy, cz) = (at.point[0], at.point[1], at.point[2]);
    let _ = cy;
    let s1 = bird(&mut fauna, &world, (cx + 0.5 * r, 3.0, cz), false);
    let s2 = bird(&mut fauna, &world, (cx - 0.5 * r, 3.0, cz), false);
    for id in [f, m, s1, s2] {
        fauna.body_mut(id).eating = false;
    }
    freeze(&mut fauna, &world);

    // Unseen: no chase.
    sees(&mut fauna, m, &[]);
    decide(&mut fauna, &world, &flora, m, 1.0);
    assert_eq!(body(&fauna, m).nesting.chase, None, "a stranger it does not see is not chased");
    assert_eq!(body(&fauna, s1).nesting.shun, None);

    // Seen by the male.
    let chases = fauna.view().ledger.skewgaze.chases;
    sees(&mut fauna, m, &[s1]);
    let out = decide(&mut fauna, &world, &flora, m, 1.0);
    assert_eq!(body(&fauna, m).nesting.chase.map(|c| c.0), Some(s1), "the male chases the stranger");
    assert!(out.is_some(), "and flies at it");
    let (holder, until) = body(&fauna, s1).nesting.shun.expect("the stranger is driven off");
    assert_eq!(holder, f, "it shuns the pair's ground");
    assert!(until > fauna.tick(), "for a while");
    assert_eq!(fauna.view().ledger.skewgaze.chases, chases + 1);

    // The driven-off stranger, facing away from the nest, flies straight out.
    let s = body(&fauna, s1);
    fauna.body_mut(s1).pose.heading_rad = (s.pose.x - cx).atan2(s.pose.z - cz);
    freeze(&mut fauna, &world);
    let (act, _, why) = decide(&mut fauna, &world, &flora, s1, 1.0).expect("a shunning stranger inside the ground steers");
    assert!(act.forward > 0.0 && act.turn.abs() < 1e-9, "it flies straight out: {act:?}");
    assert_eq!(why, Steer::Nest);

    // Seen by the female.
    sees(&mut fauna, f, &[s2]);
    decide(&mut fauna, &world, &flora, f, 1.0);
    assert_eq!(body(&fauna, f).nesting.chase.map(|c| c.0), Some(s2), "the female chases too");
    assert_eq!(body(&fauna, s2).nesting.shun.map(|x| x.0), Some(f));

    // The shun runs out: the stranger is free to be there, and is defended against again.
    fauna.tick = until;
    freeze(&mut fauna, &world);
    sees(&mut fauna, s1, &[]);
    assert_eq!(decide(&mut fauna, &world, &flora, s1, 1.0), None, "after its shun it no longer flies out");
    let chases = fauna.view().ledger.skewgaze.chases;
    sees(&mut fauna, m, &[s1]);
    decide(&mut fauna, &world, &flora, m, 1.0);
    assert_eq!(body(&fauna, m).nesting.chase.map(|c| c.0), Some(s1), "back inside, it is chased again");
    assert!(body(&fauna, s1).nesting.shun.is_some_and(|(_, u)| u > until), "with a new shun");
    assert_eq!(fauna.view().ledger.skewgaze.chases, chases + 1);
}

/// **A bellwing's patch and a skewgaze's ground never block each other**: a new pair claims the
/// one crowned vaulttree though a bellwing's patch covers it, and the bellwing keeps its patch; a
/// hungry floater catches a rimling inside a bellwing's patch, but not inside another pair's
/// ground (so the claim it ignores is the bellwing's only).
#[test]
fn bellwing_and_skewgaze_claims_never_block_each_other() {
    let (world, mut flora, mut fauna) = one_tree(FaunaConfig::default());
    let tree = {
        let fv = flora.view();
        let s = fv.stands.iter().find(|s| s.species == Plant::Vaulttree).expect("the tree");
        ((f64::from(s.site.x) + 0.5) * V, (f64::from(s.site.z) + 0.5) * V)
    };
    let bw_patch = |x: f64, z: f64| Patch { x_m: x, z_m: z, r_m: 3.0, low_s: 0.0, male: None, nest_at: None };
    let pose = Pose { x: tree.0, z: tree.1, heading_rad: 0.0, y_m: 2.0 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }));
    let bw = fauna.view().ledger.births - 1;
    fauna.body_mut(bw).nesting.patch = Some(bw_patch(tree.0, tree.1));

    // Two unpaired birds near the tree pair and claim it under the bellwing's patch.
    let f = bird(&mut fauna, &world, (tree.0 + 1.0, 3.0, tree.1), true);
    let m = bird(&mut fauna, &world, (tree.0 + 1.5, 3.0, tree.1), false);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!(mate_of(&fauna, f), Some(m), "fixture: they pair");
    let ground = body(&fauna, f).nesting.patch.expect("the pair claims the tree inside the bellwing's patch");
    assert!(((ground.x_m - tree.0).powi(2) + (ground.z_m - tree.1).powi(2)).sqrt() < 1e-6);
    assert_eq!(body(&fauna, bw).nesting.patch, Some(bw_patch(tree.0, tree.1)), "the bellwing keeps its patch");
    freeze(&mut fauna, &world);
    assert_eq!(fauna.core().claims.of(Founder::Bellwing).at(tree.0, tree.1).map(|d| d.owner), Some(bw));
    assert_eq!(fauna.core().claims.of(SG).at(tree.0, tree.1).map(|d| d.owner), Some(f));

    // A floater hunting: inside a second bellwing's patch, well off the pair's ground.
    let off = (wrap(tree.0 + 8.0), 3.0, wrap(tree.1 + 8.0));
    assert!(8.0 * std::f64::consts::SQRT_2 > ground.r_m + 3.0, "fixture: the spot is off the pair's ground");
    let pose = Pose { x: off.0, z: off.2, heading_rad: 0.0, y_m: 2.0 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: StartingStores::FULL }));
    let bw2 = fauna.view().ledger.births - 1;
    fauna.body_mut(bw2).nesting.patch = Some(bw_patch(off.0, off.2));
    let h = bird(&mut fauna, &world, off, false);
    fauna.body_mut(h).eating = true;
    mouth_at(&mut fauna, h, off);
    sees(&mut fauna, h, &[]);
    let p1 = pod(&mut fauna, 4, off, FLYING);
    freeze(&mut fauna, &world);
    assert!(fauna.core().claims.of(Founder::Bellwing).at(off.0, off.2).is_some(), "fixture: the pod is in the bellwing's patch");
    decide(&mut fauna, &world, &flora, h, 1.0);
    assert_eq!(fauna.core().pod_catches.len(), 1, "a bellwing's patch does not keep a skewgaze from its prey");
    assert_eq!(fauna.core().pod_catches[0].pod, p1);

    // The same floater, the same pod, inside the pair's ground: no catch.
    fauna.core_mut().pod_catches.clear();
    fauna.body_mut(h).nesting.catch_tick = None;
    fauna.pods_mut().get_mut(p1).expect("the pod").pos = [tree.0 + 1.0, 3.0, tree.1];
    mouth_at(&mut fauna, h, (tree.0 + 1.0, 3.0, tree.1));
    freeze(&mut fauna, &world);
    decide(&mut fauna, &world, &flora, h, 1.0);
    assert!(fauna.core().pod_catches.is_empty(), "a floater does not hunt on another pair's ground");
}

/// **A floater settles a vacated ground**: with the one nest tree held, a second pair stays
/// groundless (and on the map); when both holders die, the floaters claim it.
#[test]
fn a_floater_pair_settles_the_ground_its_holders_left() {
    let (world, mut flora, mut fauna) = one_tree(FaunaConfig::default());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let r = body(&fauna, f).nesting.patch.expect("held").r_m;
    // Floaters off the held ground (the plain is 16 m round; the ground about 5 m in radius).
    let off = (wrap(at.point[0] + 1.6 * r), 3.0, at.point[2]);
    let g = bird(&mut fauna, &world, off, true);
    let h = bird(&mut fauna, &world, (off.0, 3.0, off.2 + 1.0), false);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!(mate_of(&fauna, g), Some(h), "fixture: the floaters pair");
    assert_eq!(body(&fauna, g).nesting.patch, None, "no free tree: no ground");
    assert_eq!(body(&fauna, h).nesting.patch, None);

    kill(&mut fauna, &world, &mut flora, f);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!(body(&fauna, g).nesting.patch, None, "the widowed male still holds it");
    kill(&mut fauna, &world, &mut flora, m);
    sg_period(&mut fauna, &world, &mut flora);
    let p = body(&fauna, g).nesting.patch.expect("the floaters settle the vacated ground");
    assert_eq!(p.nest_at.map(|n| n.stand), Some(at.stand), "at the same tree");
    assert_eq!(p.male, Some(h));
}

// ------------------------------------------------------------------ hunting

/// **A catch takes exactly one head from a pod, only in reach and by day, and a catch for the
/// nest goes into the bill**: a parent whose chick is hungry claims one head of a settled pod at
/// its mouth (Wrysk 2026-12-10: it takes rimlings that are not flying too), nothing from a flying pod a little beyond its reach straight above its mouth
/// (3D reach), nothing at night; with a flying pod of three at its mouth by day it claims one
/// head, and after the tick the pod holds two and the bill holds one head's share of every store,
/// its stomach untouched.
#[test]
fn a_catch_takes_one_head_from_a_pod_in_reach_into_the_bill() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let egg = fauna.config().skewgaze.egg_fraction * body_max(&fauna);
    let t = fauna.config().skewgaze;
    // A chick at egg size a quarter of the way through its feeding: hungry.
    nest_with(&mut fauna, f, &at, [f, m], &[egg], t.incubation_s + 0.25 * t.nestling_s);
    let reach = t.bill_reach_m;
    let p = (at.point[0] + 1.0, at.point[1], at.point[2]);
    mouth_at(&mut fauna, m, p);
    fauna.body_mut(m).eating = false;
    sees(&mut fauna, m, &[]);

    // A settled pod at its mouth: hunted and one head claimed. The claim and the catch clock
    // are cleared so the cases below start fresh.
    let settled = pod(&mut fauna, 3, p, PodState::Settled { host: crate::larva::LarvaHost::Stand(at.stand) });
    freeze(&mut fauna, &world);
    let out = decide(&mut fauna, &world, &flora, m, 1.0);
    let claims: Vec<u64> = fauna.core().pod_catches.iter().map(|c| c.pod).collect();
    assert_eq!(claims, vec![settled], "one head of the settled pod claimed");
    assert_eq!(out.map(|o| o.2), Some(Steer::Search), "a settled pod is hunted");
    fauna.core_mut().pod_catches.clear();
    fauna.body_mut(m).nesting.catch_tick = None;
    let gone = fauna.pods_mut().remove(settled).expect("the settled pod");
    book_in(&mut fauna, -gone.organic(), -gone.mineral, -gone.energy);

    // A flying pod above its mouth, just out of reach.
    let above = pod(&mut fauna, 3, (p.0, p.1 + reach + 0.1, p.2), FLYING);
    freeze(&mut fauna, &world);
    let out = decide(&mut fauna, &world, &flora, m, 1.0);
    assert!(fauna.core().pod_catches.is_empty(), "nothing out of reach in 3D");
    assert_eq!(out.map(|o| o.2), Some(Steer::Search), "it flies at the pod");
    let gone = fauna.pods_mut().remove(above).expect("the pod above");
    book_in(&mut fauna, -gone.organic(), -gone.mineral, -gone.energy);

    // At its mouth, at night.
    let at_mouth = pod(&mut fauna, 3, p, FLYING);
    let whole = fauna.pods().get(at_mouth).cloned().expect("the pod");
    freeze(&mut fauna, &world);
    decide(&mut fauna, &world, &flora, m, 0.0);
    assert!(fauna.core().pod_catches.is_empty(), "it hunts rimlings by day");

    // By day.
    decide(&mut fauna, &world, &flora, m, 1.0);
    assert_eq!(fauna.core().pod_catches.len(), 1, "one head claimed");
    let gut0 = body(&fauna, m).stomach.organic();
    let before = residual(&fauna);
    fauna.step(&world, &mut flora);
    let left = fauna.pods().get(at_mouth).cloned().expect("two heads left");
    assert_eq!(left.count, 2, "exactly one head taken");
    let cargo = body(&fauna, m).nesting.bill.expect("the catch is carried for the nest");
    let third = |x: f64| x / 3.0;
    for (got, want) in [(cargo.organic, third(whole.organic())), (cargo.mineral, third(whole.mineral)), (cargo.energy, third(whole.energy))] {
        assert!((got - want).abs() <= 1e-12 * want, "one head's share: {got} vs {want}");
    }
    assert!((left.organic() + cargo.organic - whole.organic()).abs() <= 1e-15, "the pod lost what the bill holds");
    assert!(body(&fauna, m).stomach.organic() <= gut0 + 1e-15, "carried, not eaten");
    assert_eq!(fauna.view().ledger.rimling.caught, 1);
    assert_books_unchanged(&fauna, before, "the catch");
}

/// **A grown littershredder is refused and a small one taken**: the size window is a share of the
/// bird (`prey_max_ratio`): a littershredder at that share is prey, one a twentieth over it and a
/// grown one are not, and no other ground animal of that size is. Through the bird's step, the
/// small one in reach of the mouth it flies at is taken out of the world; the grown one is not.
#[test]
fn a_grown_littershredder_is_refused_and_a_small_one_taken() {
    let (world, mut flora, mut fauna) = one_tree(FaunaConfig::default());
    let shredder = |fauna: &mut Fauna, x: i64, body: f64, founder: Founder| {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z: 8, founder, stores: StartingStores { body, reserve: 1.0 }, heading_rad: 0.0 }), "fixture: a {founder:?} placed at {x}");
        fauna.view().ledger.births - 1
    };
    let grown = shredder(&mut fauna, 8, 1.0, Founder::Blind);
    let small = shredder(&mut fauna, 20, 0.3, Founder::Blind);
    let over = shredder(&mut fauna, 40, 0.3, Founder::Blind);
    let other = shredder(&mut fauna, 50, 0.3, Founder::Browser);
    let b = bird(&mut fauna, &world, (2.0, 3.0, 2.0), true);
    let cfg = fauna.config().clone();
    let me = body(&fauna, b);
    let limit = cfg.skewgaze.prey_max_ratio * me.body;
    // fixture: the small one exactly at the window's edge, the other a twentieth over it.
    fauna.body_mut(small).body = limit;
    fauna.body_mut(over).body = 1.05 * limit;
    fauna.body_mut(other).body = limit;
    assert!(body(&fauna, grown).body > limit, "fixture: a grown littershredder is over the window");
    assert!(small_prey(&cfg, &me, &body(&fauna, small)), "at the window's edge: prey");
    assert!(!small_prey(&cfg, &me, &body(&fauna, over)), "over the window: refused");
    assert!(!small_prey(&cfg, &me, &body(&fauna, grown)), "grown: refused");
    assert!(!small_prey(&cfg, &me, &body(&fauna, other)), "not a littershredder (a browser): refused");

    for (target, taken) in [(grown, false), (small, true)] {
        let o = body(&fauna, target);
        let h = crate::body_of(&cfg, &o).expect("a body plan").height_m;
        mouth_at(&mut fauna, b, (o.pose.x, o.pose.y_m + 0.5 * h, o.pose.z));
        fauna.body_mut(b).eating = true;
        fauna.body_mut(b).nesting.catch_tick = None;
        fauna.body_mut(b).nesting.strike = Some(target);
        let taken0 = fauna.view().ledger.skewgaze.prey_taken;
        sg_period(&mut fauna, &world, &mut flora);
        assert_eq!(alive(&fauna, target), !taken, "littershredder {target} taken: {taken}");
        assert_eq!(fauna.view().ledger.skewgaze.prey_taken - taken0, u64::from(taken));
    }
}

// ------------------------------------------------------------------ the nest

/// **Delivery only within reach of the nest's point, in 3D**: cargo straight above the nest a
/// little beyond reach stays in the bill; so does cargo whose horizontal and vertical offsets are
/// each three quarters of the reach (3D distance about 1.06 reach, though each axis and the
/// plane distance are within it); at half the reach on both axes (about 0.71 reach) it is
/// delivered and the hungry chick keeps the prey yield of it.
#[test]
fn delivery_needs_the_nest_point_within_reach_in_3d() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let t = fauna.config().skewgaze;
    let egg = t.egg_fraction * body_max(&fauna);
    nest_with(&mut fauna, f, &at, [f, m], &[egg], t.incubation_s);
    let reach = t.nest_reach_m;
    let (x, y, z) = (at.point[0], at.point[1], at.point[2]);
    let chick = |fauna: &Fauna| body(fauna, f).nesting.nest.expect("the nest").chicks[0].organic;
    // fixture: the cargo is small next to a chick's need, so the chick stays hungry throughout.
    let o = 0.01 * egg;
    for (place, what) in [((x, y + reach + 0.1, z), "straight above, out of reach"), ((x + 0.75 * reach, y + 0.75 * reach, z), "each axis within reach, 3D out of it")] {
        let cargo = bill(&mut fauna, m, o);
        mouth_at(&mut fauna, m, place);
        let c0 = chick(&fauna);
        sg_period(&mut fauna, &world, &mut flora);
        assert_eq!(body(&fauna, m).nesting.bill, Some(cargo), "{what}: he keeps it");
        assert_eq!(chick(&fauna), c0, "{what}: the chick gets nothing");
        fauna.body_mut(m).nesting.bill = None;
        book_in(&mut fauna, -cargo.organic, -cargo.mineral, -cargo.energy);
    }
    assert_eq!(fauna.view().ledger.skewgaze.deliveries, 0);
    let cargo = bill(&mut fauna, m, o);
    mouth_at(&mut fauna, m, (x + 0.5 * reach, y + 0.5 * reach, z));
    let c0 = chick(&fauna);
    let before = residual(&fauna);
    sg_period(&mut fauna, &world, &mut flora);
    assert_eq!(body(&fauna, m).nesting.bill, None, "within reach: delivered");
    let y_ = larva_yield(&fauna);
    assert!((chick(&fauna) - (c0 + y_ * cargo.organic)).abs() <= 1e-12 * c0, "the chick keeps the prey yield of the cargo");
    assert_eq!(fauna.view().ledger.skewgaze.deliveries, 1);
    assert_books_unchanged(&fauna, before, "a delivery");
}

/// **Cargo falls where its carrier dies**: the male, away from the nest with a rimling in his
/// bill, is killed; the rimling's matter lies in the litter of the face he died over, the nest's
/// face gets none of it, the chick nothing, and the books close.
#[test]
fn cargo_falls_where_its_carrier_dies() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let egg = fauna.config().skewgaze.egg_fraction * body_max(&fauna);
    let inc = fauna.config().skewgaze.incubation_s;
    nest_with(&mut fauna, f, &at, [f, m], &[egg], inc);
    let away = (wrap(at.point[0] + 4.0), 2.0, wrap(at.point[2] + 3.0));
    move_to(&mut fauna, &world, m, away);
    let cargo = bill(&mut fauna, m, 3.0e-4);
    let site = body(&fauna, m).site;
    assert_ne!((site.x, site.z), (at.site.x, at.site.z), "fixture: he is away from the nest's column");
    let p = body(&fauna, m).pose;
    assert!(
        ((f64::from(site.x) + 0.5) * V - p.x).abs() <= V && ((f64::from(site.z) + 0.5) * V - p.z).abs() <= V,
        "fixture: his face is the one under him"
    );
    let (here0, nest0) = (litter_at(&flora, site), litter_at(&flora, at.site));
    let chick0 = body(&fauna, f).nesting.nest.expect("the nest").total();
    let before = residual(&fauna);
    kill(&mut fauna, &world, &mut flora, m);
    let here = litter_at(&flora, site) - here0;
    assert!(here >= cargo.organic * (1.0 - 1e-9), "the cargo lies where he died: {here} of {}", cargo.organic);
    assert_eq!(litter_at(&flora, at.site), nest0, "none of it at the nest");
    assert_eq!(body(&fauna, f).nesting.nest.expect("the nest").total(), chick0, "none of it to the chick");
    assert_eq!(fauna.view().ledger.skewgaze.cargo_dropped, 1);
    assert_books_unchanged(&fauna, before, "a carrier's death");
}

/// A lanternberry hanging fruit by `(x, z)`, its crown's middle point. fixture: fast fruit that
/// never drops, no seeds (a test's own plant, not the shipped one).
fn fruiting_bush(world: &mut World, flora: &mut Flora, x: i64, z: u32) -> (f64, f64, f64) {
    let wood = flora.config().species(Plant::Lanternberry).wood_max;
    assert!(flora.apply(world, FloraCommand::Seed { x, z, species: Plant::Lanternberry, wood }), "fixture: a lanternberry");
    for _ in 0..40 {
        flora.step(world);
    }
    let fv = flora.view();
    let s = fv.stands.iter().find(|s| s.species == Plant::Lanternberry).expect("the lanternberry");
    assert!(s.fruit > 0.0, "fixture: it hangs fruit");
    let (lo, hi) = crate::encounter::crown_slab_m(&fv, s, V);
    ((f64::from(s.site.x) + 0.5) * V, 0.5 * (lo + hi), (f64::from(s.site.z) + 0.5) * V)
}

/// **Chicks get rimlings only; fruit feeds the adult alone**: with no rimling caught, a hungry
/// parent at a fruiting crown eats fruit into its own stomach at each step; nothing goes into
/// its bill, no chick grows, and both chicks starve when their clock runs out while both adults
/// live.
#[test]
fn fruit_feeds_the_adult_and_never_the_chicks() {
    let mut cfg = short_nest();
    // fixture: chick upkeep on, so an unfed chick visibly shrinks.
    cfg.skewgaze.chick_upkeep_share = 1.0;
    let mut fc = flora_cfg();
    fc.lanternberry.fruit_per_s = 1e-3;
    fc.lanternberry.fruit_cap = 2e-3;
    fc.lanternberry.fruit_drop_s = 1e9;
    fc.lanternberry.fruit_mineral_fraction = 0.01;
    fc.lanternberry.propagule_rate = 0.0;
    fc.lanternberry.flower_s = 0.0;
    fc.lanternberry.fruit_rest_s = 0.0;
    let (mut world, mut flora, mut fauna) = scene(cfg, Topology::Torus, &[(32, 32)], fc);
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let crown = fruiting_bush(&mut world, &mut flora, 12, 12);
    let t = fauna.config().skewgaze;
    let egg = t.egg_fraction * body_max(&fauna);
    nest_with(&mut fauna, f, &at, [f, m], &[egg, egg], t.incubation_s + 0.5 * t.nestling_s);
    let fruit = Food::Fruit.index();
    let mut ate = 0.0;
    let steps = (t.chick_starve_s / t.step_s).ceil() as usize + 3;
    for _ in 0..steps {
        mouth_at(&mut fauna, m, crown);
        fauna.body_mut(m).eating = true;
        let gut = body(&fauna, m).stomach.pools[fruit].organic;
        let chicks0 = body(&fauna, f).nesting.nest.map(|n| n.total().organic);
        sg_period(&mut fauna, &world, &mut flora);
        ate += body(&fauna, m).stomach.pools[fruit].organic - gut;
        assert_eq!(body(&fauna, m).nesting.bill, None, "fruit never goes into the bill");
        if let (Some(c0), Some(c1)) = (chicks0, body(&fauna, f).nesting.nest.map(|n| n.total().organic)) {
            assert!(c1 <= c0, "no chick grows on fruit: {c0} -> {c1}");
        }
    }
    assert!(ate > 0.0, "the adult ate fruit into its own stomach");
    assert_eq!(fauna.view().ledger.skewgaze.chicks_starved, 2, "both chicks starved");
    assert_eq!(fauna.view().ledger.skewgaze.deliveries, 0);
    assert!(alive(&fauna, m) && alive(&fauna, f), "the adults live");
}

/// **On scarce deliveries one chick of two fledges, and fledging conserves matter**: two equal
/// chicks, the father bringing at each step 0.6 of what one chick's schedule needs. Fed to one
/// chick, that chick reaches the fledging size within 1/0.6 = 1.67 feeding periods; shared
/// evenly, neither would before 3.3. Within 2 feeding periods at least one fledges, as a body in
/// the layer holding at least the fledging size, and the books close through it.
#[test]
fn on_scarce_deliveries_one_chick_of_two_fledges() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let t = fauna.config().skewgaze;
    let bm = body_max(&fauna);
    let egg = t.egg_fraction * bm;
    let target = t.fledge_fraction * bm;
    let y = larva_yield(&fauna);
    nest_with(&mut fauna, f, &at, [f, m], &[egg, egg], t.incubation_s);
    let per_step = 0.6 * (target - egg) / t.nestling_s * t.step_s;
    let steps = (2.0 * t.nestling_s / t.step_s).ceil() as usize;
    let before = residual(&fauna);
    let mut young = Vec::new();
    for _ in 0..steps {
        if fauna.view().ledger.skewgaze.fledged > 0 {
            break;
        }
        mouth_at(&mut fauna, m, (at.point[0], at.point[1], at.point[2]));
        if body(&fauna, m).nesting.bill.is_none() {
            bill(&mut fauna, m, per_step / y);
        }
        young.extend(sg_period(&mut fauna, &world, &mut flora));
    }
    // What the fixture brought in is booked, so the books are compared, not the holding.
    assert_books_unchanged(&fauna, before, "deliveries and fledging");
    assert!(fauna.view().ledger.skewgaze.fledged >= 1, "one chick fledged within two feeding periods");
    let y0 = young.first().copied().expect("a fledgling body");
    let b = body(&fauna, y0);
    assert_eq!(b.founder, Some(SG));
    let held = b.organic() + b.fuel;
    assert!(held >= target * (1.0 - 1e-9), "the fledgling holds the fledging size: {held} of {target}");
}

/// **A widowed mother finishes the brood and lays no clutch alone**: her mate dies with a chick
/// in her nest; she keeps the ground and nest, raises the chick to fledging, and with every wait
/// at zero and full stores lays nothing in the steps after. The same scene with the mate alive
/// lays a clutch in those steps (so the widow's empty nest is her being alone).
#[test]
fn a_widowed_mother_finishes_the_brood_and_lays_no_clutch_alone() {
    for widowed in [true, false] {
        let mut cfg = short_nest();
        // fixture: no wait after a brood, so a pair could lay at once.
        cfg.skewgaze.brood_interval_s = 0.0;
        cfg.skewgaze.retry_s = 0.0;
        let (world, mut flora, mut fauna) = one_tree(cfg);
        let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
        let t = fauna.config().skewgaze;
        let bm = body_max(&fauna);
        let (egg, target) = (t.egg_fraction * bm, t.fledge_fraction * bm);
        nest_with(&mut fauna, f, &at, [f, m], &[egg], t.incubation_s);
        if widowed {
            kill(&mut fauna, &world, &mut flora, m);
            let her = body(&fauna, f);
            assert!(her.nesting.patch.is_some() && her.nesting.nest.is_some(), "she keeps the ground and the nest");
        } else {
            // The living mate keeps away from the nest.
            mouth_at(&mut fauna, m, (at.point[0] + 3.0, 3.0, at.point[2]));
        }
        let y = larva_yield(&fauna);
        let mut fledged_at = None;
        for k in 0..60 {
            mouth_at(&mut fauna, f, (at.point[0], at.point[1], at.point[2]));
            if fledged_at.is_none() && body(&fauna, f).nesting.bill.is_none() {
                bill(&mut fauna, f, 0.3 * (target - egg) / y);
            }
            sg_period(&mut fauna, &world, &mut flora);
            if fledged_at.is_none() && fauna.view().ledger.skewgaze.fledged > 0 {
                fledged_at = Some(k);
            }
            if fledged_at.is_some_and(|s| k >= s + 5) {
                break;
            }
        }
        assert!(fledged_at.is_some(), "widowed {widowed}: the brood is finished");
        let broods = fauna.view().ledger.skewgaze.broods;
        if widowed {
            assert_eq!(broods, 0, "no clutch alone");
            assert!(body(&fauna, f).nesting.nest.is_none());
        } else {
            assert_eq!(broods, 1, "control: with her mate she lays again");
        }
    }
}

// ------------------------------------------------------------------ the books and the map

/// **Matter is conserved through catch, carry, delivery, digestion and fledging**: from a pod of
/// two, the father catches one head for the nest and a floater catches the other to eat; ticks
/// pass (the floater digests); the father delivers at the nest and the chick, one delivery short
/// of fledging, fledges. Every currency's books close across the whole chain, and each stage
/// happened (so the balance is not that of a chain that did nothing).
#[test]
fn matter_is_conserved_through_catch_carry_delivery_digestion_and_fledging() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let t = fauna.config().skewgaze;
    let target = t.fledge_fraction * body_max(&fauna);
    let y = larva_yield(&fauna);
    let away = (wrap(at.point[0] + 7.0), 3.0, wrap(at.point[2] + 7.0));
    let pod_at = (at.point[0] + 1.0, at.point[1], at.point[2]);
    let p = pod(&mut fauna, 2, pod_at, FLYING);
    let head = fauna.pods().get(p).expect("the pod").organic() / 2.0;
    // The chick is short of fledging by half of what one head's yield gives it.
    // Its feeding period over, it is hungry until it fledges.
    nest_with(&mut fauna, f, &at, [f, m], &[target - 0.5 * y * head], t.incubation_s + t.nestling_s);
    let floater = bird(&mut fauna, &world, away, false);
    fauna.body_mut(floater).eating = true;
    fauna.body_mut(m).eating = false;
    mouth_at(&mut fauna, f, away);
    let before = residual(&fauna);

    // The father catches for the nest.
    mouth_at(&mut fauna, m, pod_at);
    sees(&mut fauna, m, &[]);
    freeze(&mut fauna, &world);
    decide(&mut fauna, &world, &flora, m, 1.0);
    assert_eq!(fauna.core().pod_catches.len(), 1, "fixture: the father claims a head");
    fauna.step(&world, &mut flora);
    assert!(body(&fauna, m).nesting.bill.is_some(), "fixture: the father carries a head");
    // The floater catches the other to eat.
    // The last head drifts off the pair's ground, where a floater may hunt.
    fauna.pods_mut().get_mut(p).expect("one head left").pos = [away.0, away.1, away.2];
    mouth_at(&mut fauna, floater, away);
    sees(&mut fauna, floater, &[]);
    freeze(&mut fauna, &world);
    fauna.body_mut(floater).eating = true;
    decide(&mut fauna, &world, &flora, floater, 1.0);
    assert_eq!(fauna.core().pod_catches.len(), 1, "fixture: the floater claims the last head");
    let gut0 = body(&fauna, floater).stomach.pools[Food::Larva.index()].organic;
    fauna.step(&world, &mut flora);
    assert!(fauna.pods().get(p).is_none(), "the pod is gone with its last head");
    assert!(body(&fauna, floater).stomach.pools[Food::Larva.index()].organic > gut0, "the floater ate a head");
    for _ in 0..40 {
        fauna.step(&world, &mut flora);
    }
    // The father at the nest delivers; the chick fledges.
    mouth_at(&mut fauna, m, (at.point[0], at.point[1], at.point[2]));
    let young = sg_period(&mut fauna, &world, &mut flora);
    let l = fauna.view().ledger;
    assert_eq!(l.rimling.caught, 2, "two heads caught");
    assert_eq!(l.skewgaze.deliveries, 1, "one delivery");
    assert_eq!((l.skewgaze.fledged, young.len()), (1, 1), "the chick fledged into the layer");
    assert_books_unchanged(&fauna, before, "the whole chain");
}

/// **Nothing leaves the map**: on a strip world (x wraps, z has walls), a stranger driven off a
/// ground that reaches the wall flies out toward the wall, and a hungry floater with nothing to
/// find ranges on; for 20 s neither is removed, both stay inside the world, and nothing is booked
/// as removed or dispersed.
#[test]
fn nothing_leaves_the_map() {
    let (world, mut flora, mut fauna) = scene(FaunaConfig::default(), Topology::Ring, &[(32, 6)], flora_cfg());
    let ([f, _m], at) = founded(&mut fauna, &world, &mut flora);
    let r = body(&fauna, f).nesting.patch.expect("her ground").r_m;
    assert!(at.point[2] < r, "fixture: the ground reaches the z = 0 wall");
    let s = bird(&mut fauna, &world, (at.point[0], 3.0, 0.5 * at.point[2]), false);
    fauna.body_mut(s).pose.heading_rad = std::f64::consts::PI; // facing the wall (toward -z)
    fauna.body_mut(s).nesting.shun = Some((f, fauna.tick() + 10_000));
    let fl = bird(&mut fauna, &world, (4.0, 3.0, 12.0), true);
    fauna.body_mut(fl).eating = true;
    let removed0 = fauna.view().ledger.removed_organic_out;
    let (w, d) = (f64::from(world.config().width) * V, f64::from(world.config().depth) * V);
    for _ in 0..400 {
        fauna.step(&world, &mut flora);
        for id in [s, fl] {
            assert!(alive(&fauna, id), "body {id} is still in the world");
            let p = body(&fauna, id).pose;
            assert!((0.0..w).contains(&p.x) && (0.0..d).contains(&p.z), "body {id} inside the map: {p:?}");
        }
    }
    assert_eq!(fauna.view().ledger.removed_organic_out, removed0, "nothing removed");
    assert_eq!(fauna.view().ledger.dispersed_by_founder[SG.index()], 0);
}


// ------------------------------------------------------------------ founding and reaching the nest

/// **Founding places a bonded pair with a claimed nest** (Deliver 5): on a plain with one
/// full-grown crowned vaulttree, `found_pair` gives two birds, bonded as mates, the female holding
/// a ground round that tree with its nest in it.
#[test]
fn found_pair_places_a_bonded_pair_at_a_crowned_vaulttree() {
    let (world, flora, mut fauna) = one_tree(FaunaConfig::default());
    let (x, z) = tree_xz(&flora);
    let [f, m] = skewgaze::found_pair(&mut fauna, &world, &flora, x, z).expect("a pair founded at the one crowned vaulttree");
    assert_eq!((mate_of(&fauna, f), mate_of(&fauna, m)), (Some(m), Some(f)));
    let p = body(&fauna, f).nesting.patch.expect("the female holds the ground");
    assert!(((p.x_m - x).powi(2) + (p.z_m - z).powi(2)).sqrt() < 1e-6, "round the tree");
    assert!(p.nest_at.is_some());
}

/// **A parent reaches its nest to feed** (Deliver 4: a chick is fed only within reach of the
/// nest point in 3D, so a parent must be able to get there): a father with a rimling in his bill
/// and a hungry chick in the nest, two metres off and flying on his own steering and flight, gets
/// his mouth within the nest's reach within 30 s.
#[test]
fn a_parent_with_cargo_flies_to_within_reach_of_its_nest() {
    let (world, mut flora, mut fauna) = one_tree(short_nest());
    let ([f, m], at) = founded(&mut fauna, &world, &mut flora);
    let t = fauna.config().skewgaze;
    let egg = t.egg_fraction * body_max(&fauna);
    nest_with(&mut fauna, f, &at, [f, m], &[egg], t.incubation_s + 0.25 * t.nestling_s);
    bill(&mut fauna, m, 1.0e-4);
    // fixture: the father driven by his lineage's heuristic, as a driver installs it on an
    // introduced body (`Fauna::set_controller`; with no controller he only rests).
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(m, crate::heuristic(SG, teachers)), "fixture: the father's controller");
    let nest = (at.point[0], at.point[1], at.point[2]);
    let mut best = f64::INFINITY;
    for _ in 0..600 {
        fauna.step(&world, &mut flora);
        let a = body(&fauna, m);
        let h = crate::body_of(fauna.config(), &a).expect("a body plan").height_m;
        let (dx, dy, dz) = (a.pose.x - nest.0, a.pose.y_m + 0.5 * h - nest.1, a.pose.z - nest.2);
        best = best.min((dx * dx + dy * dy + dz * dz).sqrt());
        if best <= t.nest_reach_m {
            break;
        }
    }
    let surface = crate::surface_m(at.site.y, V);
    let band = fauna.config().founder(SG).flight.expect("a flyer").band_max_m;
    assert!(
        best <= t.nest_reach_m,
        "the father came no nearer than {best:.2} m to the nest point (reach {} m); nest {:.2} m above its face, flight band {band} m",
        t.nest_reach_m,
        nest.1 - surface
    );
}

