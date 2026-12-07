//! **ECO-BW, change 1: a layer spreads her clutches over the leafy crowns in her search**
//! (Wrysk 2026-11-30: "spread clutches to unused leafy crowns (stop piling onto the nearest
//! crown)"). From the rule's statement: of the leafy crowns within her nest search she takes the
//! one with the fewest larvae (eggs included) for its edible leaf, the nearest among equals,
//! then the first in the stands' order; she lays where she is only at that crown; there is no
//! cap, so with every crown loaded she still lays, on the least loaded; a crown past her search
//! is never chosen; and the choice is the same at any thread count.
//!
//! A child of `larva_tests`, sharing its fixtures. Two full-grown vaulttrees 5 m apart
//! (columns 8 and 28 of a 40-column world), so a layer in one crown's disc is far outside the
//! other's; the search range is set here in every case, so no shipped value decides one.

use super::*;
use crate::step::LarvaGoal;

const A_X: i64 = 8;
const B_X: i64 = 28;
const ROW: u32 = 8;

/// The bellwing laying into the field: vaulttrees only, no deaths, a one-tick surplus hold, no
/// clutch wait, no nest brake, a long interval (one clutch per case), and a nest search of
/// `search_m`.
fn layer_config(search_m: f64) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_least_loaded = true;
    });
    let phys = &mut cfg.founders[BW.index()];
    phys.active = crate::Activity::Always;
    phys.flight.as_mut().expect("a flyer").nest_search_m = search_m;
    let core = &mut phys.core;
    core.reproduction = crate::Reproduction {
        surplus_hold_s: DT,
        surplus_share: 1.0,
        birth_interval_s: 1.0e6 * DT,
        incubation_s: 1.0e6 * DT,
        clutch_hold_max_s: 0.0,
        nest_radius_m: 0.0,
        litters_per_year: 0,
        ..core.reproduction
    };
    cfg
}

/// The world, its two trees `(a, b)` (site, id), both crowned and leafy, the same size.
fn two_trees() -> (World, Flora, (Site, u64), (Site, u64)) {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let a = vaulttree(&mut flora, &world, A_X, ROW);
    let b = vaulttree(&mut flora, &world, B_X, ROW);
    let fv = flora.view();
    let (sa, sb) = (fv.stand_at(a.0).expect("tree a"), fv.stand_at(b.0).expect("tree b"));
    assert_eq!(fv.edible_foliage(sa), fv.edible_foliage(sb), "fixture: equal leaf, so loads compare by count");
    let radius = flora.config().species(Plant::Vaulttree).crown_radius_m_at(sa.wood);
    let reach = larva_table_of(&crate::larva::insect_config()).lay_reach_m;
    assert!(radius + reach < 2.5, "fixture: a crown's laying disc ({radius} m) reaches neither the other tree 5 m off nor the midpoint");
    (world, flora, a, b)
}

fn larva_table_of(cfg: &FaunaConfig) -> crate::larva::Larva {
    cfg.founders[BW.index()].larva.unwrap_or(crate::larva::Larva::BELLWING)
}

/// A bellwing held still in tree `at`'s crown, at its band's foot over the trunk: laying
/// reach of that crown and of no other. Its id.
fn layer_in(fauna: &mut Fauna, world: &World, flora: &Flora, at: Site) -> u64 {
    let fv = flora.view();
    let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(at).expect("the tree")).expect("a crown");
    let (x, z) = ((f64::from(at.x) + 0.5) * V, (f64::from(at.z) + 0.5) * V);
    layer_at(fauna, world, x, z, low + 0.05)
}

fn layer_at(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    hold(fauna, id, 0.0, 0.0);
    id
}

fn index_of(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("the layer")
}

/// `n` eggs standing on tree `t`.
fn load(fauna: &mut Fauna, t: (Site, u64), n: f64) {
    let egg = fauna.config().founder(BW).core.reproduction.egg_organic;
    put(fauna, LarvaHost::Stand(t.1), t.0, None, (n, egg, 0.0));
}

fn on(fauna: &Fauna, t: (Site, u64)) -> f64 {
    fauna.view().larvae.host(LarvaHost::Stand(t.1)).map_or(0.0, |h| h.count())
}

fn goal(fauna: &mut Fauna, id: u64, world: &World, flora: &Flora) -> LarvaGoal {
    let i = index_of(fauna, id);
    crate::step::larva_goal(fauna, i, &world.view(), flora).expect("a crown in range")
}

fn flies_to(g: LarvaGoal, t: Site) -> bool {
    match g {
        LarvaGoal::Fly(p) => (p.x - (f64::from(t.x) + 0.5) * V).abs() < 1e-9 && (p.z - (f64::from(t.z) + 0.5) * V).abs() < 1e-9,
        LarvaGoal::Here(_) => false,
    }
}

fn here_on(g: LarvaGoal, t: (Site, u64)) -> bool {
    matches!(g, LarvaGoal::Here(at) if at.key == LarvaHost::Stand(t.1))
}

fn clutches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.clutches_by_founder[BW.index()]
}

/// Steps until the bellwing has laid one clutch, at most `ticks`. Whether it did.
fn lays_within(fauna: &mut Fauna, world: &World, flora: &mut Flora, ticks: u32) -> bool {
    let before = clutches(fauna);
    for _ in 0..ticks {
        fauna.step(world, flora);
        if clutches(fauna) > before {
            return true;
        }
    }
    false
}

/// **The clutch goes to the unused crown, not the crowded one she is at.** In tree A's crown
/// with 40 eggs standing on A and tree B, 5 m off inside her 6 m search, unused: her goal is a
/// flight to B, and held where she is she lays nothing on A. Set in B's crown, she lays there,
/// and A keeps its 40.
///
/// Catches: the nearest crown still taken; the crown she is at taken whatever its load; loads
/// read from the wrong host.
#[test]
fn the_clutch_goes_to_the_unused_crown_in_range_not_the_crowded_one_she_is_at() {
    let (world, mut flora, a, b) = two_trees();
    let mut fauna = Fauna::new(layer_config(6.0));
    load(&mut fauna, a, 40.0);
    let id = layer_in(&mut fauna, &world, &flora, a.0);
    let g = goal(&mut fauna, id, &world, &flora);
    assert!(flies_to(g, b.0), "the unused crown B is her goal: {g:?}");
    assert!(!lays_within(&mut fauna, &world, &mut flora, 10), "held in the crowded crown, she lays nothing there");
    assert_eq!(on(&fauna, a), 40.0, "A keeps its load");
    assert_eq!(on(&fauna, b), 0.0, "nothing reached B yet");

    // Moved into B's crown, she lays there.
    let fv = flora.view();
    let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(b.0).expect("tree b")).expect("a crown");
    fauna.body_mut(id).pose = Pose { x: (f64::from(b.0.x) + 0.5) * V, z: (f64::from(b.0.z) + 0.5) * V, y_m: low + 0.05, heading_rad: EAST };
    assert!(here_on(goal(&mut fauna, id, &world, &flora), b), "in B's crown, B is where she lays");
    assert!(lays_within(&mut fauna, &world, &mut flora, 10), "she lays in B");
    assert!(on(&fauna, b) > 0.0, "her eggs are on B");
    assert_eq!(on(&fauna, a), 40.0, "and none on A");
}

/// **With every crown loaded she still lays, on the least loaded.** No cap: A (she is in it)
/// holds 40 eggs and B 80, both far past what a crown feeds; she lays on A, where she is. With
/// the loads the other way round (A 80, B 40), her goal is B and she lays nothing on A.
///
/// Catches: a "full" cap that holds her clutch; the comparison inverted; the crown she is at
/// laid on whatever the other holds.
#[test]
fn with_every_crown_loaded_she_still_lays_on_the_least_loaded() {
    for (on_a, on_b) in [(40.0, 80.0), (80.0, 40.0)] {
        let (world, mut flora, a, b) = two_trees();
        let mut fauna = Fauna::new(layer_config(6.0));
        load(&mut fauna, a, on_a);
        load(&mut fauna, b, on_b);
        let id = layer_in(&mut fauna, &world, &flora, a.0);
        let g = goal(&mut fauna, id, &world, &flora);
        if on_a < on_b {
            assert!(here_on(g, a), "A ({on_a}) is less loaded than B ({on_b}): she lays where she is: {g:?}");
            assert!(lays_within(&mut fauna, &world, &mut flora, 10), "she lays on A");
            assert!(on(&fauna, a) > on_a, "her eggs went on A");
            assert_eq!(on(&fauna, b), on_b, "B untouched");
        } else {
            assert!(flies_to(g, b.0), "B ({on_b}) is less loaded than A ({on_a}): her goal is B: {g:?}");
            assert!(!lays_within(&mut fauna, &world, &mut flora, 10), "she lays nothing on A");
            assert_eq!(on(&fauna, a), on_a, "A untouched");
        }
    }
}

/// **A crown past her search is never chosen.** Search 4 m, B unused 5 m off, A (she is in it)
/// holding 40 eggs: she lays on A. Out of A's crown, 1 m beyond A away from B (6 m from B, the
/// unused one still out of range): her goal is A.
///
/// Catches: the range dropped when loads are read (an unused crown anywhere wins).
#[test]
fn a_crown_out_of_range_is_not_chosen() {
    let (world, mut flora, a, b) = two_trees();
    let mut fauna = Fauna::new(layer_config(4.0));
    load(&mut fauna, a, 40.0);
    let id = layer_in(&mut fauna, &world, &flora, a.0);
    assert!(here_on(goal(&mut fauna, id, &world, &flora), a), "B is out of her 4 m search: she lays on A");
    assert!(lays_within(&mut fauna, &world, &mut flora, 10), "she lays on A");
    assert_eq!(on(&fauna, b), 0.0, "nothing on B");

    let mut fauna = Fauna::new(layer_config(4.0));
    load(&mut fauna, a, 40.0);
    let y = flora.view().stand_at(a.0).map(|s| crate::larva::crown_band(&flora.view(), s).expect("a crown").0).expect("tree a") + 0.05;
    let id = layer_at(&mut fauna, &world, (f64::from(A_X as u32) + 0.5) * V - 1.0, (f64::from(ROW) + 0.5) * V, y);
    let g = goal(&mut fauna, id, &world, &flora);
    assert!(here_on(g, a) || flies_to(g, a.0), "only A is in range: {g:?}");
}

/// **Equal loads: the nearer, then the first in the stands' order.** Two unused crowns: from a
/// point 0.5 m nearer B than A (outside both laying discs), her goal is B; from the midpoint, where both are equally loaded
/// and equally far, it is A, the first in the stands' (site) order.
///
/// Catches: a tie broken by something that differs between runs (a hash or a pass order).
#[test]
fn equal_loads_go_to_the_nearer_crown_then_the_first_in_order() {
    let (world, flora, a, b) = two_trees();
    let mut fauna = Fauna::new(layer_config(6.0));
    let mid = 0.5 * ((f64::from(A_X as u32) + 0.5) + (f64::from(B_X as u32) + 0.5)) * V;
    let z = (f64::from(ROW) + 0.5) * V;
    let near_b = layer_at(&mut fauna, &world, mid + 0.25, z, 1.25);
    let middle = layer_at(&mut fauna, &world, mid, z, 1.25);
    let g = goal(&mut fauna, near_b, &world, &flora);
    assert!(flies_to(g, b.0), "nearer B: {g:?}");
    let g = goal(&mut fauna, middle, &world, &flora);
    assert!(flies_to(g, a.0), "a tie: the first in the stands' order, A: {g:?}");
}

/// **The choice is the same at 1, 2 and 8 threads.** Three crowns 3 m apart along a row (the
/// middle one loaded, one end lightly loaded, the other unused) and eight layers held still
/// where two crowns' laying discs overlap or in one crown (two pairs exactly between two
/// trees, so equal distances come up), laying a clutch every 21 ticks for 300 ticks, so every
/// clutch changes the loads the next choices read and several layers lay on the same tick:
/// the larva field and the clutch count are the same whatever the thread count, and both
/// overlapping pairs of crowns received clutches.
///
/// Catches: a choice that reads another layer's clutch from the same tick in an order that
/// depends on the pool's split.
#[test]
fn the_crown_choice_is_the_same_at_any_thread_count() {
    let run = |threads: usize| {
        let world = world(48, 64, 16);
        let mut flora = Flora::new(flora_config());
        let trees: Vec<(Site, u64)> = [8i64, 20, 32].iter().map(|&x| vaulttree(&mut flora, &world, x, ROW)).collect();
        let mut cfg = layer_config(6.0);
        cfg.founders[BW.index()].core.reproduction.birth_interval_s = 20.0 * DT;
        let mut fauna = Fauna::new(cfg);
        fauna.set_pool_threads(threads);
        load(&mut fauna, trees[1], 30.0);
        load(&mut fauna, trees[0], 5.0);
        let fv = flora.view();
        let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(trees[1].0).expect("a tree")).expect("a crown");
        let z = (f64::from(ROW) + 0.5) * V;
        let x = |col: f64| (col + 0.5) * V;
        for (k, x_m) in [x(14.0), x(14.0), x(26.0), x(26.0), x(11.0), x(17.0), x(23.0), x(29.0)].into_iter().enumerate() {
            let zk = z + if k % 2 == 0 { 0.2 } else { -0.2 };
            layer_at(&mut fauna, &world, x_m, zk, low + 0.05);
        }
        for _ in 0..300 {
            fauna.step(&world, &mut flora);
        }
        let on_each: Vec<f64> = trees.iter().map(|t| on(&fauna, *t)).collect();
        (fauna.view().larvae.clone(), on_each, clutches(&fauna))
    };
    let one = run(1);
    assert!(one.2 >= 16, "fixture: clutches were laid ({})", one.2);
    assert!(one.1[0] > 5.0 && one.1[2] > 0.0, "fixture: the end crowns took clutches: {:?}", one.1);
    for threads in [2, 8] {
        let other = run(threads);
        assert_eq!(other.2, one.2, "clutches at {threads} threads");
        assert_eq!(other.1, one.1, "larvae per crown at {threads} threads");
        assert!(other.0 == one.0, "the larva field at {threads} threads");
    }
}
