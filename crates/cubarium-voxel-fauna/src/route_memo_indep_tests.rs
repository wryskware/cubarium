//! **PATROL-SPREAD, independent tests**: a hunter's memory of its route searches from where it
//! stands ([`RouteMemo`], the session side kind `route_memo`). Mounted in `hunt`.
//!
//! The law (the package brief): the memory changes no decision. Every body's actions, lure,
//! hunt memory, percept record and the ledger are, on every tick, what they would be if every
//! search ran fresh. So an answer is read back only from the same start (route graph, start
//! node, step budget) and for the same question (the flower and the pick's rule; the exact
//! carcass node list); a save and load (which drops it) changes nothing; it leaves with its
//! body; and the thread count and the frozen or live path do not show through it.
//!
//! The reference is the hand-worked world (which side of a wall the pick lands on, whether a
//! carcass is inside the walk's steps) and the same decision with every memory dropped, or the
//! same run with the memory never read (the test switch `route_memo_switch::OFF`). Never the
//! code's own output. Each staleness case first shows the memory in use (a remembered answer
//! read back, counted by `route_memo_switch::hits`), then changes one thing.
//!
//! Debug builds also check every remembered meal search against a fresh one, and every pick
//! against the whole route field; these tests do not lean on that (they assert the decision
//! itself), so they hold in a build without the checks too.
//!
//! `route_memo_switch` and `patrol_switch` are process-global: run under nextest (one test per
//! process), as `step::patrol_frozen_indep_tests` does.

use super::route_memo_switch::{hits, MEAL, OFF, PICK_NODE, PICK_NONE};
use super::*;
use crate::light::{Beacon, BeaconKind};
use crate::step::patrol_switch::{FROZEN_KEPT, LIVE};
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::sync::atomic::Ordering;

const LJ: Founder = Founder::Lanternjaw;

// ------------------------------------------------------------------ the split plain

/// A soil ring 48 columns around (12 m) and 12 deep (not wrapped in depth) at 0.25 m, its
/// support faces at `y = 2`, cut once by a rock wall across its whole depth at column
/// [`SPLIT`], floor to ceiling. So the plain is one strip from column 25 east round the ring
/// to column 23: from column [`HOME`] the faces just west of the wall are 7 to 9 steps east,
/// those just east of it 30 or more steps west round the ring.
const V: f64 = 0.25;
const W: u32 = 48;
const D: u32 = 12;
const H: u32 = 8;
const SURFACE_Y: u32 = 2;
const ROW: u32 = 6;
const SPLIT: i64 = 24;
/// A second wall across the whole depth, west of the split: it closes columns 18 to 23 into a
/// pocket no walk from [`HOME`] reaches (east is the split wall, west is the ring the long way).
const CUT: i64 = 17;
/// Where the lanternjaw stands: west of the split, and east of it.
const HOME: u32 = 14;
const AWAY: u32 = 34;
/// The ambush radius: three columns, so a flower over the split wall has candidate faces on
/// both sides of it (columns 21-23 and 25-27), none on the wall.
const RADIUS_M: f64 = 0.75;
/// The bellwing's light reach in height, the pick's other rule.
const LIGHT_M: f64 = 1.0;
/// A walk of 16 steps: reaches the faces west of the wall from [`HOME`] (7-9 steps), and those
/// east of it from [`AWAY`]; never the far side round the ring (30 or more).
const SOME: u32 = 16;
/// A walk of 3 steps: nothing about the flower or the carcasses from either stand.
const FEW: u32 = 3;
/// A carcass in the pocket (reachable from [`HOME`] with no cut wall), and one just east of
/// the split (out of reach from [`HOME`], 4 steps from [`AWAY`]).
const K_WEST: u32 = 21;
const K_EAST: u32 = 30;

fn col_m(c: u32) -> f64 {
    (f64::from(c) + 0.5) * V
}

fn surface() -> f64 {
    crate::surface_m(SURFACE_Y, V)
}

fn wall_at(w: &mut World, x: i64, material: Material) {
    for z in 0..D {
        for y in SURFACE_Y + 1..H {
            w.apply(WorldCommand::SetMaterial { x, y, z, material });
        }
    }
}

fn flower(col: u32, row: u32, lift_m: f64) -> Beacon {
    Beacon { kind: BeaconKind::Flower, x: col_m(col), z: col_m(row), y_m: surface() + lift_m, sky: 1.0, power: 1.0, moving: false, body: 0 }
}

/// The flower over the split wall.
fn over_split() -> Beacon {
    flower(SPLIT as u32, ROW, 0.0)
}

struct Plain {
    world: World,
    flora: Flora,
    fauna: Fauna,
    id: u64,
}

/// The step budget set to exactly `steps` (`reach_steps`: cruise speed × give-up time, in
/// voxels, floored).
fn set_steps(f: &mut Fauna, steps: u32) {
    let cruise = f.config.manifest(LJ).cruise_m_per_s;
    f.config_mut().hunt.patrol_give_up_s = (f64::from(steps) + 0.5) * V / cruise;
    assert_eq!(f.lane(|cx| reach_steps(&*cx, LJ, V)), steps, "fixture: the step budget");
}

fn stand(f: &mut Fauna, id: u64, col: u32) {
    let mut a = f.body_mut(id);
    a.pose.x = col_m(col);
    a.pose.z = col_m(ROW);
    a.site.x = col;
    a.site.z = ROW;
}

fn base_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.hunt.reachable_only = true;
    c.hunt.meal_first = true;
    c.hunt.cue_scan_m = 8.0;
    c.hunt.carcass_scan_m = 5.0;
    c.founders[LJ.index()].flower_ambush_m = RADIUS_M;
    c.founders[Founder::Bellwing.index()].senses.light_m = LIGHT_M;
    c
}

fn split_world(day: DayClock, seed: u64) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        topology: Topology::Ring,
        day,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    wall_at(&mut world, SPLIT, Material::Rock);
    world
}

/// The split plain with one hungry lanternjaw on [`HOME`], a walk of [`SOME`] steps, and no
/// flower or carcass yet.
fn plain() -> Plain {
    let world = split_world(DayClock { mode: DayMode::Off, ..DayClock::default() }, 3);
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(base_config());
    fauna.set_births_enabled(false);
    set_steps(&mut fauna, SOME);
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(HOME), z: ROW, founder: LJ, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
    let id = fauna.animals().last().expect("introduced").id;
    stand(&mut fauna, id, HOME);
    fauna.body_mut(id).eating = true;
    let mut p = Plain { world, flora, fauna, id };
    flowers(&mut p, vec![]);
    p
}

fn flowers(p: &mut Plain, list: Vec<Beacon>) {
    p.fauna.beacons.fixed(&p.world.view(), &p.flora.view(), list);
}

fn lay(p: &mut Plain, col: u32, row: u32) -> u64 {
    p.fauna.lay_remains(Site { x: col, y: SURFACE_Y, z: row }, Founder::Blind, 0.5, 0.0, V).expect("a carcass is laid")
}

/// The carcass taken away whole (eaten away, as far as the meal step can tell).
fn take(p: &mut Plain, id: u64) {
    p.fauna.lane(|cx| {
        let n = cx.remains.len();
        cx.remains.retain(|r| r.id != id);
        assert_eq!(cx.remains.len() + 1, n, "fixture: the carcass was there");
    });
}

fn build(p: &mut Plain, x: i64, material: Material) {
    wall_at(&mut p.world, x, material);
    p.world.step();
}

#[derive(Clone, Copy, Debug)]
enum Ask {
    Flower,
    Meal,
}

/// One decision of the lanternjaw in the serial lane (`Own::run`, as the step's serial redo
/// decides it), from a clean hunt memory (so a meal's give-up count never builds up between
/// the cases).
fn decide_on(world: &World, fauna: &mut Fauna, id: u64, ask: Ask) -> Option<Actions> {
    fauna.body_mut(id).hunt = HuntMemory::default();
    let view = world.view();
    fauna.lane(|cx| {
        let i = cx.animals.iter().position(|a| a.id == id).expect("the lanternjaw");
        crate::own::Own::run(cx, i, |o| match ask {
            Ask::Flower => flower_ambush(o, i, &view),
            Ask::Meal => meal_step(o, i, &view),
        })
    })
}

fn all_hits() -> [u64; 3] {
    [hits(PICK_NODE), hits(PICK_NONE), hits(MEAL)]
}

/// The decision, checked against the same decision with every memory of the body dropped
/// (actions and hunt record alike). With the remembered answers it read back, by kind.
fn decide(p: &mut Plain, ask: Ask, what: &str) -> (Option<Actions>, [u64; 3]) {
    let id = p.id;
    let mut fresh = p.fauna.clone();
    fresh.side_mut(|t| {
        t.route_memo.remove(&id);
        t.ambush_memo.remove(&id);
    });
    let want = decide_on(&p.world, &mut fresh, id, ask);
    let before = all_hits();
    let got = decide_on(&p.world, &mut p.fauna, id, ask);
    let after = all_hits();
    assert_eq!(format!("{got:?}"), format!("{want:?}"), "{what}: the decision with no memory");
    let hunt = |f: &Fauna| format!("{:?}", f.view().animal(id).expect("alive").hunt);
    assert_eq!(hunt(&p.fauna), hunt(&fresh), "{what}: the hunt record with no memory");
    assert!(p.fauna.sides_agree(), "{what}: the components hold the table's entries");
    (got, [after[0] - before[0], after[1] - before[1], after[2] - before[2]])
}

/// The flower ambush walks to a face within the radius of `b`; its patch's `x`.
fn travels_to(p: &Plain, got: Option<Actions>, b: &Beacon, what: &str) -> f64 {
    assert!(got.is_some(), "{what}: the ambush acts");
    let a = *p.fauna.view().animal(p.id).expect("alive");
    assert_eq!(a.hunt.mode, HuntMode::Travel, "{what}: it travels");
    let d = (a.hunt.patch.0 - b.x).hypot(a.hunt.patch.1 - b.z);
    assert!(d <= RADIUS_M + 1e-9, "{what}: to a face within the radius of the flower ({d} m from it)");
    a.hunt.patch.0
}

fn travels_west_of(p: &Plain, got: Option<Actions>, b: &Beacon, what: &str) {
    let x = travels_to(p, got, b, what);
    assert!(x < b.x, "{what}: to the west side of the wall ({x} against the flower's {})", b.x);
}

fn travels_east_of(p: &Plain, got: Option<Actions>, b: &Beacon, what: &str) {
    let x = travels_to(p, got, b, what);
    assert!(x > b.x, "{what}: to the east side of the wall ({x} against the flower's {})", b.x);
}

fn no_ambush(got: Option<Actions>, what: &str) {
    assert!(got.is_none(), "{what}: no face of the flower in reach: the ambush does nothing, got {got:?}");
}

fn walks_to_meal(p: &Plain, got: Option<Actions>, what: &str) {
    assert!(got.is_some(), "{what}: a carcass in reach: the meal step acts");
    let a = p.fauna.view().animal(p.id).expect("alive").hunt;
    assert_eq!(a.mode, HuntMode::Meal, "{what}: it walks to the meal");
}

fn no_meal(p: &Plain, got: Option<Actions>, what: &str) {
    assert!(got.is_none(), "{what}: no carcass in reach: no meal step, got {got:?}");
    assert_ne!(p.fauna.view().animal(p.id).expect("alive").hunt.mode, HuntMode::Meal, "{what}");
}

fn memo_of(f: &Fauna, id: u64) -> Option<RouteMemo> {
    f.side().route_memo.get(&id).cloned()
}

// ------------------------------------------------------------------ staleness: the terrain

/// **A wall that cuts the flower off, then comes down, is seen** (the route graph replaced
/// under a hunter standing still): from [`HOME`] the pick is a face west of the split; read
/// back the second time. The cut wall closes those faces into a pocket and the east faces are
/// 30+ steps round the ring: no ambush (and "none" is read back the next time). The cut wall
/// down: the west faces again.
#[test]
fn a_wall_that_cuts_the_flower_off_or_opens_it_is_seen_by_the_pick() {
    let mut p = plain();
    let f = over_split();
    flowers(&mut p, vec![f]);
    let (got, _) = decide(&mut p, Ask::Flower, "open");
    travels_west_of(&p, got, &f, "open");
    let (got, read) = decide(&mut p, Ask::Flower, "open, again");
    travels_west_of(&p, got, &f, "open, again");
    assert_eq!(read[PICK_NODE], 1, "fixture: the second pick from the same start is the one remembered");
    build(&mut p, CUT, Material::Rock);
    let (got, read) = decide(&mut p, Ask::Flower, "cut off");
    no_ambush(got, "cut off");
    assert_eq!(read, [0, 0, 0], "cut off: a new graph is a new start: nothing read back");
    let (got, read) = decide(&mut p, Ask::Flower, "cut off, again");
    no_ambush(got, "cut off, again");
    assert_eq!(read[PICK_NONE], 1, "cut off, again: the remembered 'no face in reach' is read back");
    build(&mut p, CUT, Material::Air);
    let (got, read) = decide(&mut p, Ask::Flower, "opened");
    travels_west_of(&p, got, &f, "opened");
    assert_eq!(read, [0, 0, 0], "opened: a new graph is a new start");
}

/// **A wall that cuts the carcass off, then comes down, is seen by the meal step**: the
/// carcass in the pocket is 7 steps from [`HOME`] (a meal walk, its search read back the
/// second time); the cut wall closes the pocket (no meal; read back the next time); the wall
/// down, the walk again.
#[test]
fn a_wall_that_cuts_the_carcass_off_or_opens_it_is_seen_by_the_meal_step() {
    let mut p = plain();
    lay(&mut p, K_WEST, ROW);
    let (got, _) = decide(&mut p, Ask::Meal, "open");
    walks_to_meal(&p, got, "open");
    let (got, read) = decide(&mut p, Ask::Meal, "open, again");
    walks_to_meal(&p, got, "open, again");
    assert_eq!(read[MEAL], 1, "fixture: the second search from the same start is the one remembered");
    build(&mut p, CUT, Material::Rock);
    let (got, read) = decide(&mut p, Ask::Meal, "cut off");
    no_meal(&p, got, "cut off");
    assert_eq!(read[MEAL], 0, "cut off: a new graph is a new start");
    let (got, read) = decide(&mut p, Ask::Meal, "cut off, again");
    no_meal(&p, got, "cut off, again");
    assert_eq!(read[MEAL], 1, "cut off, again: read back");
    build(&mut p, CUT, Material::Air);
    let (got, _) = decide(&mut p, Ask::Meal, "opened");
    walks_to_meal(&p, got, "opened");
}

// ------------------------------------------------------------------ staleness: the start

/// **A hunter moved to another node searches again, and its old start's answers go**: from
/// [`HOME`] the flower over the split is picked west of the wall. Stood on [`AWAY`], it is
/// asked first about another flower (on open ground, 6 columns east), then about the same
/// flower over the split, whose pick from there is east of the wall (the west faces are 30+
/// steps round the ring). An answer kept from [`HOME`] would send it west.
#[test]
fn a_hunter_moved_to_another_node_picks_the_flower_from_where_it_stands() {
    let mut p = plain();
    let f = over_split();
    let other = flower(AWAY + 6, ROW, 0.0);
    flowers(&mut p, vec![f]);
    let (got, _) = decide(&mut p, Ask::Flower, "from home");
    travels_west_of(&p, got, &f, "from home");
    let (_, read) = decide(&mut p, Ask::Flower, "from home, again");
    assert_eq!(read[PICK_NODE], 1, "fixture: remembered");
    stand(&mut p.fauna, p.id, AWAY);
    flowers(&mut p, vec![other]);
    let (got, read) = decide(&mut p, Ask::Flower, "from away, another flower");
    travels_to(&p, got, &other, "from away, another flower");
    assert_eq!(read, [0, 0, 0], "from away, another flower: nothing read back");
    flowers(&mut p, vec![f]);
    let (got, read) = decide(&mut p, Ask::Flower, "from away, the first flower");
    travels_east_of(&p, got, &f, "from away, the first flower");
    assert_eq!(read, [0, 0, 0], "from away, the first flower: the answer from home is not read back");
    let memo = memo_of(&p.fauna, p.id).expect("a memory");
    assert_eq!(memo.picks.len(), 2, "only the answers searched from where it stands now: {memo:?}");
}

/// **The same for the meal step**: the carcass east of the split is out of reach from
/// [`HOME`]; stood on [`AWAY`] (4 steps from it) it is first asked about the carcass in the
/// pocket (35 steps round the ring: none), then about the east one again (a new body on the
/// same face, so the same node list): a meal walk. An answer kept from [`HOME`] says none.
#[test]
fn a_hunter_moved_to_another_node_finds_the_carcass_it_could_not_reach() {
    let mut p = plain();
    let east = lay(&mut p, K_EAST, ROW);
    let (got, _) = decide(&mut p, Ask::Meal, "from home");
    no_meal(&p, got, "from home");
    let (_, read) = decide(&mut p, Ask::Meal, "from home, again");
    assert_eq!(read[MEAL], 1, "fixture: remembered");
    stand(&mut p.fauna, p.id, AWAY);
    take(&mut p, east);
    let west = lay(&mut p, K_WEST, ROW);
    let (got, read) = decide(&mut p, Ask::Meal, "from away, the pocket's carcass");
    no_meal(&p, got, "from away, the pocket's carcass");
    assert_eq!(read[MEAL], 0, "from away: nothing read back");
    take(&mut p, west);
    lay(&mut p, K_EAST, ROW);
    let (got, read) = decide(&mut p, Ask::Meal, "from away, the east carcass");
    walks_to_meal(&p, got, "from away, the east carcass");
    assert_eq!(read[MEAL], 0, "from away: the answer from home is not read back");
}

/// **A change of the walk's steps from the same node is searched again**, both ways and for
/// both searches: 16 steps reach the flower's west faces and the pocket's carcass from
/// [`HOME`] (7 steps or more), 3 steps reach neither. The budget is the give-up time, a config
/// value (`HuntConfig::patrol_give_up_s`); in the running game it changes only with the config.
#[test]
fn a_change_of_the_walks_steps_from_the_same_node_is_seen() {
    let mut p = plain();
    let f = over_split();
    flowers(&mut p, vec![f]);
    lay(&mut p, K_WEST, ROW);
    let (got, _) = decide(&mut p, Ask::Flower, "16 steps");
    travels_west_of(&p, got, &f, "16 steps");
    let (got, _) = decide(&mut p, Ask::Meal, "16 steps");
    walks_to_meal(&p, got, "16 steps");
    let (_, read) = decide(&mut p, Ask::Flower, "16 steps, again");
    assert_eq!(read[PICK_NODE], 1, "fixture: remembered");
    let (_, read) = decide(&mut p, Ask::Meal, "16 steps, again");
    assert_eq!(read[MEAL], 1, "fixture: remembered");
    set_steps(&mut p.fauna, FEW);
    let (got, read) = decide(&mut p, Ask::Flower, "3 steps");
    no_ambush(got, "3 steps");
    assert_eq!(read[PICK_NODE] + read[PICK_NONE], 0, "3 steps: nothing read back");
    let (got, read) = decide(&mut p, Ask::Meal, "3 steps");
    no_meal(&p, got, "3 steps");
    assert_eq!(read[MEAL], 0, "3 steps: nothing read back");
    set_steps(&mut p.fauna, SOME);
    let (got, _) = decide(&mut p, Ask::Flower, "16 steps once more");
    travels_west_of(&p, got, &f, "16 steps once more");
    let (got, _) = decide(&mut p, Ask::Meal, "16 steps once more");
    walks_to_meal(&p, got, "16 steps once more");
}

// ------------------------------------------------------------------ staleness: the question

/// **Another flower, another height, another rule is another question**, all from [`HOME`]
/// on one graph: the flower over the split (picked west of the wall); gone, and one on open
/// ground 4 columns west and 4 rows north appears (picked about it); the first flower's place
/// with the flower 1.5 m up (past the light's reach in height of every walkable face: none);
/// 0.5 m up (the west faces again); the same with the light's reach cut to 0.25 m (none);
/// the light back (read back, the west faces); the radius cut to 0.1 m (no walkable face
/// that near: none).
#[test]
fn another_flower_height_or_rule_is_searched_again() {
    let mut p = plain();
    let f = over_split();
    let g = flower(HOME - 4, ROW - 4, 0.0);
    let high = flower(SPLIT as u32, ROW, 1.5);
    let mid = flower(SPLIT as u32, ROW, 0.5);
    flowers(&mut p, vec![f]);
    let (got, _) = decide(&mut p, Ask::Flower, "the split flower");
    travels_west_of(&p, got, &f, "the split flower");
    flowers(&mut p, vec![g]);
    let (got, read) = decide(&mut p, Ask::Flower, "another flower");
    travels_to(&p, got, &g, "another flower");
    assert_eq!(read, [0, 0, 0], "another flower: nothing read back");
    flowers(&mut p, vec![high]);
    let (got, read) = decide(&mut p, Ask::Flower, "1.5 m up");
    no_ambush(got, "1.5 m up");
    assert_eq!(read, [0, 0, 0], "1.5 m up: nothing read back");
    flowers(&mut p, vec![mid]);
    let (got, read) = decide(&mut p, Ask::Flower, "0.5 m up");
    travels_west_of(&p, got, &mid, "0.5 m up");
    assert_eq!(read, [0, 0, 0], "0.5 m up: nothing read back");
    p.fauna.config_mut().founders[Founder::Bellwing.index()].senses.light_m = 0.25;
    let (got, read) = decide(&mut p, Ask::Flower, "light reach 0.25 m");
    no_ambush(got, "light reach 0.25 m");
    assert_eq!(read, [0, 0, 0], "light reach 0.25 m: nothing read back");
    p.fauna.config_mut().founders[Founder::Bellwing.index()].senses.light_m = LIGHT_M;
    let (got, read) = decide(&mut p, Ask::Flower, "light reach back");
    travels_west_of(&p, got, &mid, "light reach back");
    assert_eq!(read[PICK_NODE], 1, "fixture: the answer under the first light reach is still remembered");
    p.fauna.config_mut().founders[LJ.index()].flower_ambush_m = 0.1;
    flowers(&mut p, vec![f]);
    let (got, read) = decide(&mut p, Ask::Flower, "radius 0.1 m");
    no_ambush(got, "radius 0.1 m");
    assert_eq!(read, [0, 0, 0], "radius 0.1 m: nothing read back");
}

/// **Another carcass list is another question**, from [`HOME`] on one graph: the east
/// carcass alone (out of reach; read back the second time); the pocket's added (a walk); the
/// pocket's eaten away (none, read back); the east one gone and the pocket's face taken by
/// another body (a list of the same length, another node: a walk); that one gone and a body
/// on the face next to the first east one (the same length again: none).
#[test]
fn another_carcass_list_is_searched_again() {
    let mut p = plain();
    let east = lay(&mut p, K_EAST, ROW);
    let (got, _) = decide(&mut p, Ask::Meal, "the east carcass");
    no_meal(&p, got, "the east carcass");
    let (got, read) = decide(&mut p, Ask::Meal, "the east carcass, again");
    no_meal(&p, got, "the east carcass, again");
    assert_eq!(read[MEAL], 1, "fixture: remembered");
    let west = lay(&mut p, K_WEST, ROW);
    let (got, read) = decide(&mut p, Ask::Meal, "one added in the pocket");
    walks_to_meal(&p, got, "one added in the pocket");
    assert_eq!(read[MEAL], 0, "one added: nothing read back");
    take(&mut p, west);
    let (got, read) = decide(&mut p, Ask::Meal, "the pocket's eaten away");
    no_meal(&p, got, "the pocket's eaten away");
    assert_eq!(read[MEAL], 1, "the pocket's eaten away: the east carcass alone again, read back");
    take(&mut p, east);
    let west = lay(&mut p, K_WEST, ROW);
    let (got, read) = decide(&mut p, Ask::Meal, "the same length, the pocket's node");
    walks_to_meal(&p, got, "the same length, the pocket's node");
    assert_eq!(read[MEAL], 0, "the same length, another node: nothing read back");
    take(&mut p, west);
    lay(&mut p, K_EAST + 1, ROW);
    let (got, read) = decide(&mut p, Ask::Meal, "the same length, another east node");
    no_meal(&p, got, "the same length, another east node");
    assert_eq!(read[MEAL], 0, "the same length, another node: nothing read back");
}

// ------------------------------------------------------------------ the bound

/// **More than eight questions from one start keep the newest eight, and every answer
/// right**: ten flowers on the open ground west of the split, asked one at a time from
/// [`HOME`] (each a walk to a face within its radius), then the newest eight asked again (each
/// read back), then the oldest two (searched again). The same with ten carcasses, one at a
/// time (each a meal walk). The memory never holds more than eight of a kind.
#[test]
fn more_than_eight_questions_from_one_start_keep_the_newest_eight() {
    let mut p = plain();
    let places: [(u32, u32); 10] = [(8, 3), (8, 9), (10, 3), (10, 9), (12, 2), (12, 10), (16, 2), (16, 10), (18, 3), (18, 9)];
    let slots = ROUTE_MEMO_SLOTS;
    assert!(places.len() > slots, "fixture: more questions than slots");
    let bound = |p: &Plain, what: &str| {
        let m = memo_of(&p.fauna, p.id).expect("a memory");
        assert!(m.picks.len() <= slots && m.meals.len() <= slots, "{what}: {} picks, {} meals held", m.picks.len(), m.meals.len());
    };
    let ask_flower = |p: &mut Plain, k: usize, hit: u64, what: &str| {
        let b = flower(places[k].0, places[k].1, 0.0);
        flowers(p, vec![b]);
        let (got, read) = decide(p, Ask::Flower, what);
        travels_to(p, got, &b, what);
        assert_eq!(read[PICK_NODE], hit, "{what}: read back");
        bound(p, what);
    };
    for k in 0..places.len() {
        ask_flower(&mut p, k, 0, &format!("flower {k}, first"));
    }
    for k in (places.len() - slots..places.len()).rev() {
        ask_flower(&mut p, k, 1, &format!("flower {k}, among the newest"));
    }
    for k in 0..places.len() - slots {
        ask_flower(&mut p, k, 0, &format!("flower {k}, the oldest, dropped"));
    }
    assert_eq!(memo_of(&p.fauna, p.id).expect("a memory").picks.len(), slots);
    flowers(&mut p, vec![]);
    let ask_meal = |p: &mut Plain, k: usize, hit: u64, what: &str| {
        let id = lay(p, places[k].0, places[k].1);
        let (got, read) = decide(p, Ask::Meal, what);
        walks_to_meal(p, got, what);
        assert_eq!(read[MEAL], hit, "{what}: read back");
        bound(p, what);
        take(p, id);
    };
    for k in 0..places.len() {
        ask_meal(&mut p, k, 0, &format!("carcass {k}, first"));
    }
    for k in (places.len() - slots..places.len()).rev() {
        ask_meal(&mut p, k, 1, &format!("carcass {k}, among the newest"));
    }
    for k in 0..places.len() - slots {
        ask_meal(&mut p, k, 0, &format!("carcass {k}, the oldest, dropped"));
    }
    assert_eq!(memo_of(&p.fauna, p.id).expect("a memory").meals.len(), slots);
}

// ------------------------------------------------------------------ leaving the world

/// **The memory leaves with its body** (death in the step, removal, lift): each path, then
/// the same body put back at its own id, holds no route memory, and the components agree
/// with the table.
#[test]
fn a_body_that_dies_is_removed_or_lifted_leaves_no_route_memory() {
    for how in ["dies in the step", "removed", "lifted and restored", "lifted and set down"] {
        let mut p = plain();
        flowers(&mut p, vec![over_split()]);
        lay(&mut p, K_EAST, ROW);
        decide(&mut p, Ask::Flower, how);
        decide(&mut p, Ask::Meal, how);
        let held = memo_of(&p.fauna, p.id).expect("fixture: a memory");
        assert!(!held.picks.is_empty() && !held.meals.is_empty(), "fixture: both kinds held");
        let copy = *p.fauna.view().animal(p.id).expect("alive");
        match how {
            "dies in the step" => {
                {
                    let mut a = p.fauna.body_mut(p.id);
                    a.lifespan_ticks = 1;
                    a.age_ticks = 10;
                }
                p.fauna.step_with(&p.world, &mut p.flora, 1);
                assert!(p.fauna.view().animal(p.id).is_none(), "fixture: the body died");
                p.fauna.insert_body(copy);
            }
            "removed" => {
                p.fauna.remove_body(p.id).expect("removed");
                p.fauna.insert_body(copy);
            }
            "lifted and restored" => {
                let lifted = p.fauna.lift_body(p.id).expect("lifted");
                assert_eq!(p.fauna.restore(lifted), p.id);
            }
            _ => {
                let lifted = p.fauna.lift_body(p.id).expect("lifted");
                let spot = crate::Spot::Face(Site { x: HOME + 1, y: SURFACE_Y, z: ROW });
                assert_eq!(p.fauna.set_down_body(&p.world, lifted, spot).map_err(|e| e.1).expect("set down"), p.id);
            }
        }
        assert!(p.fauna.view().animal(p.id).is_some(), "{how}: the body is back at its id");
        assert!(memo_of(&p.fauna, p.id).is_none(), "{how}: no route memory for the id");
        assert!(p.fauna.sides_agree(), "{how}: the components hold the table's entries");
    }
}

// ------------------------------------------------------------------ the running world

/// **The running scene**: the split plain by day (11 h, the clock running), a walk of 10
/// steps, four hungry lanternjaws awake at every hour on their heuristics, five flowers fixed
/// (one over the split wall, the rest on open ground near and far), three carcasses (one in
/// the pocket, one just east of the split, one on open ground). Within the walk some of each
/// are in reach from a given stand and some not, so the meal step and the flower ambush keep
/// asking from where a waiting or eating hunter stands. Events mid-run, the same in every arm:
/// a short rock wall laid (the graph replaced), a flower moved, a carcass taken and another
/// laid, the wall taken down.
const RUN_STEPS: u32 = 10;
const RUN_TICKS: u64 = 80;

fn run_flowers(moved: bool) -> Vec<Beacon> {
    let near = if moved { flower(11, 3, 0.0) } else { flower(10, 2, 0.0) };
    vec![over_split(), near, flower(35, 9, 0.0), flower(44, 5, 0.0), flower(2, 10, 0.0)]
}

fn running() -> Plain {
    let world = split_world(DayClock { start_hour: 11.0, ..DayClock::default() }, 5);
    let flora = Flora::new(FloraConfig::default());
    let mut c = base_config();
    c.hunt.patrol = true;
    c.hunt.patrol_explore = 0.0;
    c.founders[LJ.index()].active = crate::Activity::Always;
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    set_steps(&mut fauna, RUN_STEPS);
    let teachers = fauna.config.teachers;
    let mut first = 0;
    for (k, (x, z)) in [(15u32, 6u32), (20, 3), (30, 8), (41, 4)].into_iter().enumerate() {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder: LJ, stores: StartingStores::HUNGRY, heading_rad: k as f64 }));
        let id = fauna.animals().last().expect("introduced").id;
        assert!(fauna.set_controller(id, crate::heuristic(LJ, teachers)));
        if k == 0 {
            first = id;
        }
    }
    let mut p = Plain { world, flora, fauna, id: first };
    flowers(&mut p, run_flowers(false));
    lay(&mut p, K_WEST, ROW);
    lay(&mut p, K_EAST, 4);
    lay(&mut p, 12, 10);
    p
}

fn event(p: &mut Plain, t: u64) {
    match t {
        20 => {
            for z in 3..9 {
                for y in SURFACE_Y + 1..H {
                    p.world.apply(WorldCommand::SetMaterial { x: 18, y, z, material: Material::Rock });
                }
            }
        }
        35 => flowers(p, run_flowers(true)),
        40 => {
            let gone: Vec<u64> = p.fauna.lane(|cx| cx.remains.iter().filter(|r| r.site.x == 12 && r.site.z == 10).map(|r| r.id).collect());
            for id in gone {
                take(p, id);
            }
            lay(p, 13, 9);
        }
        55 => {
            for z in 3..9 {
                for y in SURFACE_Y + 1..H {
                    p.world.apply(WorldCommand::SetMaterial { x: 18, y, z, material: Material::Air });
                }
            }
        }
        _ => {}
    }
}

/// What one tick leaves: the saved bytes (bodies with their actions' effects, lure, hunt
/// memory and percept records) and the ledger (its floats by their bits).
#[derive(PartialEq)]
struct Tick {
    save: Vec<u8>,
    ledger: String,
}

fn ledger_bits(fauna: &Fauna) -> String {
    let l = &fauna.ledger;
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    format!("{:?} enc{:?} dec{:?}", l, bits(&l.hunt_encounter_s_by_prey), bits(&l.hunt_declined_s_by_prey))
}

/// Every body's route memory by id, as text (the graph by version and size).
fn memories(f: &Fauna) -> Vec<(u64, String)> {
    let mut v: Vec<(u64, String)> = f.animals().iter().filter_map(|a| f.side().route_memo.get(&a.id).map(|m| (a.id, format!("{m:?}")))).collect();
    v.sort();
    v
}

struct Arm {
    ticks: Vec<Tick>,
    memories: Vec<Vec<(u64, String)>>,
    /// Remembered answers read back, by kind.
    read: [u64; 3],
    kept_frozen: u64,
}

fn step(p: &mut Plain, threads: usize, live: bool) {
    p.world.step();
    LIVE.store(live, Ordering::SeqCst);
    p.fauna.step_with(&p.world, &mut p.flora, threads);
    LIVE.store(false, Ordering::SeqCst);
}

/// One arm: [`RUN_TICKS`] ticks at `threads`, the memory read unless `off`, the patrol
/// through the live layer when `live`; `save_at` saves and loads the layer before that tick
/// (as a load does: routes prepared, heuristics given again, the test's fixed flowers put back).
fn arm(threads: usize, off: bool, live: bool, save_at: Option<u64>) -> Arm {
    let mut p = running();
    OFF.store(off, Ordering::SeqCst);
    let (read0, kept0) = (all_hits(), FROZEN_KEPT.load(Ordering::SeqCst));
    let mut out = Arm { ticks: Vec::new(), memories: Vec::new(), read: [0; 3], kept_frozen: 0 };
    for t in 0..RUN_TICKS {
        event(&mut p, t);
        if save_at == Some(t) {
            assert!(!memories(&p.fauna).is_empty(), "fixture: the lanternjaws hold route memories when saved");
            let mut back = Fauna::load(&p.fauna.save()).expect("the save loads");
            back.prepare_routes(&p.world.view(), threads);
            let teachers = back.config.teachers;
            let bodies: Vec<(u64, Founder)> = back.animals().iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
            for (id, f) in bodies {
                back.set_controller(id, crate::heuristic(f, teachers));
            }
            assert!(memories(&back).is_empty(), "the route memory is not saved");
            p.fauna = back;
            let list = run_flowers(t >= 35);
            flowers(&mut p, list);
        }
        step(&mut p, threads, live);
        out.ticks.push(Tick { save: p.fauna.save(), ledger: ledger_bits(&p.fauna) });
        out.memories.push(memories(&p.fauna));
    }
    OFF.store(false, Ordering::SeqCst);
    let read1 = all_hits();
    out.read = [read1[0] - read0[0], read1[1] - read0[1], read1[2] - read0[2]];
    out.kept_frozen = FROZEN_KEPT.load(Ordering::SeqCst) - kept0;
    out
}

fn first_difference(a: &Arm, b: &Arm) -> Option<(usize, &'static str)> {
    a.ticks.iter().zip(&b.ticks).enumerate().find_map(|(t, (x, y))| {
        if x.ledger != y.ledger {
            Some((t, "ledger"))
        } else if x.save != y.save {
            Some((t, "saved state"))
        } else {
            None
        }
    })
}

fn pool_of_eight() {
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
}

/// **The memory changes nothing in the running world, at one thread and eight, on the frozen
/// path and the live one**: the reference arm never reads the memory (every search fresh) at
/// one thread on the frozen path; beside it the memory read at one thread and at eight on the
/// frozen path, and at one through the live layer. After every tick each arm's saved world and
/// ledger equal the reference's, and the three arms that read the memory hold the same
/// memories. Each reading arm read back remembered picks and meal searches.
#[test]
fn the_running_world_with_the_memory_is_the_world_of_fresh_searches_at_any_thread_count_and_path() {
    pool_of_eight();
    let fresh = arm(1, true, false, None);
    assert_eq!(fresh.read, [0, 0, 0], "the switch: the reference arm read nothing back");
    let mut one: Option<Arm> = None;
    for (threads, live) in [(1, false), (8, false), (1, true)] {
        let what = format!("{threads} threads, {} path", if live { "live" } else { "frozen" });
        let with = arm(threads, false, live, None);
        eprintln!("{what}: read back {:?} (picks with a face, picks with none, meal searches)", with.read);
        assert!(with.read[PICK_NODE] + with.read[PICK_NONE] > 0, "fixture {what}: no remembered pick read back: {:?}", with.read);
        assert!(with.read[MEAL] > 0, "fixture {what}: no remembered meal search read back: {:?}", with.read);
        if !live {
            assert!(with.kept_frozen > 0, "fixture {what}: no patrol decided on the frozen view");
        }
        if let Some((t, part)) = first_difference(&fresh, &with) {
            panic!("{what}: the {part} differs from the run of fresh searches after tick {t} (read back {:?})", with.read);
        }
        match &one {
            None => one = Some(with),
            Some(one) => {
                for (t, (x, y)) in one.memories.iter().zip(&with.memories).enumerate() {
                    assert_eq!(x, y, "{what}: the route memories differ from one thread's on the frozen path after tick {t}");
                }
            }
        }
    }
}

/// **A world saved and loaded mid-run steps as the world never saved**: the memory is
/// session state (a load starts with none) and exact, so losing it changes nothing. One run
/// never saved, the memory read; beside it the same run saved and loaded at tick 30 (memories
/// held), the memory read on both sides of the load. The saved world equals the unsaved run's
/// after every tick. The ledger is compared with a third run, saved and loaded the same way
/// but never reading the memory: the load itself does not carry the session ledger's
/// `eaten_carrion_by_founder_prey` (it differs from the unsaved run's with the memory off as
/// well), so the unsaved run is no reference for the ledger across a load.
#[test]
fn a_world_saved_and_loaded_mid_run_steps_as_the_world_never_saved() {
    let never = arm(1, false, false, None);
    let saved = arm(1, false, false, Some(30));
    let saved_fresh = arm(1, true, false, Some(30));
    assert!(saved.memories[29..].iter().any(|m| !m.is_empty()) && saved.memories[40..].iter().any(|m| !m.is_empty()), "fixture: memories before and after the load");
    assert!(saved.read[MEAL] > 0 && saved.read[PICK_NODE] + saved.read[PICK_NONE] > 0, "fixture: answers read back: {:?}", saved.read);
    if let Some(t) = never.ticks.iter().zip(&saved.ticks).position(|(x, y)| x.save != y.save) {
        panic!("the saved world of the run saved and loaded at tick 30 differs from the run never saved after tick {t}");
    }
    if let Some((t, part)) = first_difference(&saved_fresh, &saved) {
        panic!("saved and loaded at tick 30: the {part} with the memory differs from the run of fresh searches after tick {t}");
    }
}
