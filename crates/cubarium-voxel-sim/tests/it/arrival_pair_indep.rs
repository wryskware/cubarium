//! **VH-PAIR (independent pass): the Veilhound arrives as one pair, and a hunter's arrival
//! counts only prey the arriving group can take grown.**
//!
//! A. When the Veilhound's arrival check passes, ONE group of `pack.arrival_size` adults
//!    arrives (0 reads as `pack_size`): an unrelated pair, each the other's mate, one pack
//!    odour, one den, able to mark; any further members are their grown young. The check's
//!    need is that group's (bodies × per-body need). With `founding_count` 1 no second group
//!    arrives while the lineage lives. Founding at start still places `pack_size` per pack.
//!    Other lineages are untouched by the knob.
//! B. A hunter's supply counts a prey lineage only if the arriving group, grown and striking
//!    together, takes a grown adult of it: prey window size (`size(body_max)` ×
//!    `adult_size_window_factor`) ≤ `prey_max_ratio` × (arriving bodies × the hunter's grown
//!    size). A hunter with no pack strikes alone. The minimum (`prey_min_body_ratio` × the
//!    hunter's own adult size, on the prey's plain size) still applies; only bodies at
//!    breeding size count.
//!
//! Every case drives [`arrival::check`] on the small authored world. Each prey lineage is set
//! by hand so its yield is worked by hand (two litters of `k` a year, `carcass_reserve` 0,
//! take share ½): one grown prey yields `½ · 2k · body_max` a year. Window edges are placed
//! by setting the hunter's `prey_max_ratio` a relative 10⁻⁶ either side of the edge worked
//! from the config's own sizes; float error there is ~10⁻¹⁶, far inside that margin.
//!
//! The per-body need is worked by hand from the budget's definition with sleep upkeep 1,
//! no movement cost and no breeding: `maintenance_per_s · body_max · bio_year_s` over the
//! hunter's carrion yield. The cases choose `maintenance_per_s` so that need is a set
//! fraction of a known supply.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::{ArrivalRecord, ArrivalState};
use cubarium_voxel_fauna::bonds::BondKind;
use cubarium_voxel_fauna::{ArrivalMode, Command, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{arrival, habitat, scene};

/// The Veilhound; its code identifier.
const VH: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;
const LJ: Founder = Founder::Lanternjaw;
const SHARE: f64 = 0.5;
const LITTERS: u32 = 2;
/// The relative step either side of an edge.
const EPS: f64 = 1e-6;

fn ground() -> World {
    scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() })
}

fn year_s() -> f64 {
    ground().config().ecology_clocks().bio_year_s
}

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    let mut world = ground();
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna)
}

/// Every founding count 0, by capacity, land as written, a check whenever made due, arrival
/// at once when ready, exactly the smallest group.
fn empty_roster() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founding.reference_land_m2 = 0.0;
    let a = &mut cfg.founding.arrival;
    a.mode = ArrivalMode::ByCapacity;
    a.hunter_take_share = SHARE;
    a.carcass_reserve = 0.0;
    a.sustain_days = 0.0;
    a.check_days = 1.0;
    a.fill = false;
    a.rearrive = false;
    cfg
}

/// Prey lineage `q`: breeding size `birth_frac · body_max`, two litters (or clutches) a year
/// of `k` young, its grown window factor 1 unless a case sets it.
fn set_prey(cfg: &mut FaunaConfig, q: Founder, birth_frac: f64, k: u32) {
    let p = &mut cfg.founders[q.index()];
    assert!(p.pack.is_none() && p.larva.is_none(), "fixture: {q:?} breeds alone");
    let bm = p.core.body_max;
    p.core.body_min = 0.05 * bm;
    p.core.birth_body = birth_frac * bm;
    let floor = p.core.body_min;
    p.core.birth_cost = p.core.birth_cost.max(floor);
    p.adult_size_window_factor = 1.0;
    let r = &mut p.core.reproduction;
    r.egg_organic = r.egg_organic.max(floor);
    r.breeds = true;
    r.litters_per_year = LITTERS;
    r.young_per_birth = k;
    r.clutch_size = k;
    r.clutch_max = k;
}

/// The Veilhound pending alone: one group of `arrival_size` (pack `pack_size`), its table
/// `prey`, the window wide open and no minimum, its need cut a billionfold (a case that
/// needs an exact need sets it with [`set_need_per_body`]).
fn hound_config(prey: &[Founder], pack_size: usize, arrival_size: usize) -> FaunaConfig {
    let mut cfg = empty_roster();
    let vh = &mut cfg.founders[VH.index()];
    vh.founding_count = 1;
    vh.founding_per_world = true;
    vh.arrival_group = 1;
    vh.core.maintenance_per_s *= 1e-9;
    vh.motor_respiration_per_s *= 1e-9;
    vh.core.reproduction.breeds = false;
    vh.catch_bellwings = false;
    let k = vh.pack.as_mut().expect("the Veilhound has a pack table");
    k.pack_size = pack_size;
    k.arrival_size = arrival_size;
    let h = vh.hunter.as_mut().expect("the Veilhound hunts");
    h.prey = [false; Founder::COUNT];
    for q in prey {
        h.prey[q.index()] = true;
    }
    h.prey_min_body_ratio = 0.0;
    h.prey_max_ratio = 1e9;
    cfg
}

/// The hunter `f`'s need per body set to `per_body` kg a year, by hand: sleep upkeep 1 and
/// no movement, so a year's spend is `maintenance · body_max · year`; no young; over the
/// carrion yield.
fn set_need_per_body(cfg: &mut FaunaConfig, f: Founder, per_body: f64, year: f64) {
    let p = &mut cfg.founders[f.index()];
    p.sleep_upkeep = 1.0;
    p.arrival_effort = 0.0;
    p.motor_respiration_per_s = 0.0;
    p.core.reproduction.breeds = false;
    let y = p.yield_for(Food::Carrion);
    assert!(y > 0.0, "fixture: {f:?} keeps some of a carcass");
    p.core.maintenance_per_s = per_body * y / (p.core.body_max * year);
}

/// One grown body of `q`'s yearly yield to the hunter: `share · 2k · body_max`.
fn per_adult(cfg: &FaunaConfig, q: Founder, k: u32) -> f64 {
    SHARE * f64::from(LITTERS * k) * cfg.founder(q).core.body_max
}

/// The plain size of a grown body of `f` (structure of its `body_max`).
fn grown_size(cfg: &FaunaConfig, f: Founder) -> f64 {
    let p = cfg.founder(f);
    p.size(p.core.body_max)
}

/// Bodies of `q` at `frac` of its `body_max`, one per x (z 2).
fn place(world: &World, fauna: &mut Fauna, q: Founder, xs: impl IntoIterator<Item = i64>, frac: f64) {
    for x in xs {
        let stores = StartingStores { body: frac, reserve: 1.0 };
        assert!(fauna.apply(world, Command::IntroduceFounder { x, z: 2, founder: q, stores, heading_rad: 0.0 }), "fixture: {q:?} placed at x {x}");
    }
}

fn ids_of(fauna: &Fauna, f: Founder) -> Vec<u64> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect()
}

fn check_now(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> arrival::Checked {
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
    arrival::check(world, flora, fauna)
}

fn close(a: f64, want: f64) -> bool {
    (a - want).abs() <= 1e-9 * want.abs()
}

fn assert_pending_alone(fauna: &Fauna, f: Founder) {
    assert_eq!(fauna.arrivals().of(f).state, ArrivalState::Pending, "fixture: {f:?} waits");
    assert!(ids_of(fauna, f).is_empty(), "fixture: no {f:?} founded");
}

/// The members of `ids` that hold a Mate bond, with their mate.
fn mates_among(fauna: &Fauna, ids: &[u64]) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    for &id in ids {
        let mates: Vec<u64> = fauna.bonds_of(id).iter().filter(|b| b.kind == BondKind::Mate).map(|b| b.peer).collect();
        assert!(mates.len() <= 1, "{id}: more than one mate {mates:?}");
        if let Some(&m) = mates.first() {
            out.push((id, m));
        }
    }
    out
}

/// Every one of `ids` shares one den and one odour (both present).
fn assert_one_group(fauna: &Fauna, ids: &[u64]) {
    let den = fauna.den_of(ids[0]);
    let odour = fauna.odour_of(ids[0]);
    assert!(den.is_some() && odour.is_some(), "a member without den or odour: {den:?} {odour:?}");
    for &id in ids {
        assert_eq!(fauna.den_of(id), den, "{id}: another den");
        assert_eq!(fauna.odour_of(id), odour, "{id}: another odour");
    }
}

// ---------------------------------------------------------------------------------------
// A. One pair arrives.
// ---------------------------------------------------------------------------------------

/// One check of the Veilhound (pack 4, arriving 2) against ONE grown frondgrazer (supply
/// `S = ½ · 6 · b_g`), its per-body need `need_frac · S`.
fn pair_against_one_grazer(need_frac: f64) -> (ArrivalRecord, Vec<u64>, arrival::Checked, f64) {
    let mut cfg = hound_config(&[GRAZER], 4, 2);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let s = per_adult(&cfg, GRAZER, 3);
    let per_body = need_frac * s;
    set_need_per_body(&mut cfg, VH, per_body, year_s());
    let (world, mut flora, mut fauna) = found(cfg);
    assert_pending_alone(&fauna, VH);
    place(&world, &mut fauna, GRAZER, [20], 1.0);
    let out = check_now(&world, &mut flora, &mut fauna);
    (*fauna.arrivals().of(VH), ids_of(&fauna, VH), out, per_body)
}

/// **The pair arrives exactly when the supply covers TWO bodies' need.** Per-body need
/// `S/2 · (1 − 10⁻⁶)`: the pair's need `S(1 − 10⁻⁶)` is covered, two hounds arrive (a need
/// of the pack of four, `2S`, would not be). Per-body need `S/2 · (1 + 10⁻⁶)`: not covered,
/// nobody arrives (a one-body need would be). The recorded need is `2 ×` the per-body need.
#[test]
fn the_pair_arrives_exactly_when_supply_covers_two_bodies_need() {
    let (r, ids, out, per_body) = pair_against_one_grazer(0.5 * (1.0 - EPS));
    assert!(close(r.need_kg_yr, 2.0 * per_body), "need {} against two bodies' {}: {r:?}", r.need_kg_yr, 2.0 * per_body);
    assert_eq!(r.group_bodies, 2.0, "{r:?}");
    assert_eq!(r.state, ArrivalState::Arrived, "the pair's need was covered: {r:?}");
    assert_eq!(ids.len(), 2, "exactly two arrive: {ids:?}");
    assert_eq!(out.arrived, vec![(VH, 2)]);
    assert_eq!((r.arrived_units, r.arrived_bodies), (1, 2), "{r:?}");

    let (r, ids, out, per_body) = pair_against_one_grazer(0.5 * (1.0 + EPS));
    assert!(close(r.need_kg_yr, 2.0 * per_body), "{r:?}");
    assert_eq!((r.state, r.ready_checks), (ArrivalState::Pending, 0), "just short of the pair's need: {r:?}");
    assert!(ids.is_empty() && out.arrived.is_empty(), "{ids:?} {:?}", out.arrived);
}

/// The Veilhound (pack 4, arriving 2, need cut) after one check against three grown
/// frondgrazers, with `fill` as given.
fn arrived_pair(fill: bool) -> (World, Flora, Fauna) {
    let mut cfg = hound_config(&[GRAZER], 4, 2);
    cfg.founding.arrival.fill = fill;
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let (world, mut flora, mut fauna) = found(cfg);
    assert_pending_alone(&fauna, VH);
    place(&world, &mut fauna, GRAZER, [10, 20, 30], 1.0);
    let out = check_now(&world, &mut flora, &mut fauna);
    assert_eq!(out.arrived, vec![(VH, 2)], "{:?}", fauna.arrivals().of(VH));
    (world, flora, fauna)
}

/// **The pair are each other's mates, unrelated, with one odour and one den, and they mark.**
/// Each holds exactly one Mate bond and it names the other; their relatedness is 0; odour and
/// den are the same and present. Stepped, the den's ground carries a fresh mark of their own
/// key (only a hound with a living mate marks).
#[test]
fn the_arrived_pair_are_mutual_unrelated_mates_with_one_odour_and_den_and_mark() {
    let (world, mut flora, mut fauna) = arrived_pair(false);
    let ids = ids_of(&fauna, VH);
    assert_eq!(ids.len(), 2);
    let (a, b) = (ids[0], ids[1]);
    assert_eq!(mates_among(&fauna, &ids), vec![(a, b), (b, a)], "mutual mates");
    assert_eq!(fauna.relatedness(a, b), Some(0.0), "the pair is unrelated");
    assert_one_group(&fauna, &ids);

    let den = fauna.den_of(a).unwrap();
    let key = fauna.odour_of(a).and_then(|o| o.key()).expect("a pack key");
    let mut marked = false;
    for _ in 0..200 {
        fauna.step_with(&world, &mut flora, 1);
        if fauna.fresh_markers_at(VH, den, &world.view()).contains(&key) {
            marked = true;
            break;
        }
    }
    assert!(marked, "the pair never marked its den's ground with its key");
}

/// **No second group arrives while the pair lives.** `fill` on and three grown prey against
/// a billionth of the need (the supply carries many groups): one group of two arrives
/// (`founding_count` 1 caps the groups), and two more checks bring nobody and leave the
/// record as it was.
#[test]
fn while_the_pair_lives_later_checks_bring_no_one() {
    let (world, mut flora, mut fauna) = arrived_pair(true);
    let first = *fauna.arrivals().of(VH);
    assert_eq!((first.arrived_units, first.arrived_bodies), (1, 2), "{first:?}");
    for k in 0..2 {
        let out = check_now(&world, &mut flora, &mut fauna);
        assert!(out.arrived.is_empty(), "check {k}: {:?}", out.arrived);
        assert_eq!(ids_of(&fauna, VH).len(), 2, "check {k}: another hound stands");
        let r = *fauna.arrivals().of(VH);
        assert_eq!((r.state, r.arrived_s, r.arrived_bodies, r.arrived_units), (first.state, first.arrived_s, 2, 1), "check {k}: {r:?}");
    }
}

/// The Veilhound (pack `pack_size`, arriving `arrival_size`) checked against three grown
/// frondgrazers with a per-body need of `S/100` set by hand: the record, the need per body
/// and the hounds that arrived.
fn group_case(pack_size: usize, arrival_size: usize) -> (Fauna, ArrivalRecord, f64, Vec<u64>) {
    let mut cfg = hound_config(&[GRAZER], pack_size, arrival_size);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let per_body = per_adult(&cfg, GRAZER, 3) / 100.0;
    set_need_per_body(&mut cfg, VH, per_body, year_s());
    let (world, mut flora, mut fauna) = found(cfg);
    assert_pending_alone(&fauna, VH);
    place(&world, &mut fauna, GRAZER, [10, 20, 30], 1.0);
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(VH);
    let ids = ids_of(&fauna, VH);
    (fauna, r, per_body, ids)
}

/// **`arrival_size` 0 reads as `pack_size`.** Pack 3, arriving 0: the need is three bodies'
/// and three arrive as one group (one den, one odour). A reading of 0 as "nobody" or as the
/// code's pair would give 0 or 2.
#[test]
fn arrival_size_zero_reads_as_pack_size() {
    let (fauna, r, per_body, ids) = group_case(3, 0);
    assert!(close(r.need_kg_yr, 3.0 * per_body), "need {} against three bodies' {}: {r:?}", r.need_kg_yr, 3.0 * per_body);
    assert_eq!(r.group_bodies, 3.0, "{r:?}");
    assert_eq!(ids.len(), 3, "{r:?}");
    assert_one_group(&fauna, &ids);
}

/// **`arrival_size` 3 brings three in ONE group, not `pack_size`.** Pack 4, arriving 3: the
/// need is three bodies', three arrive with one den and one odour; two of them are each
/// other's unrelated mates and the third is their grown young (relatedness ½ to each).
#[test]
fn arrival_size_three_brings_three_in_one_group() {
    let (fauna, r, per_body, ids) = group_case(4, 3);
    assert!(close(r.need_kg_yr, 3.0 * per_body), "{r:?}");
    assert_eq!(ids.len(), 3, "{r:?}");
    assert_one_group(&fauna, &ids);
    let mates = mates_among(&fauna, &ids);
    assert_eq!(mates.len(), 2, "exactly one mated pair: {mates:?}");
    let (a, b) = mates[0];
    assert!(mates.contains(&(b, a)), "mutual: {mates:?}");
    assert_eq!(fauna.relatedness(a, b), Some(0.0));
    let young = *ids.iter().find(|&&id| id != a && id != b).unwrap();
    assert_eq!((fauna.relatedness(young, a), fauna.relatedness(young, b)), (Some(0.5), Some(0.5)), "the third is the pair's young");
}

/// **The Veilhound's knob leaves a non-pack hunter alone.** The lanternjaw (no pack, one
/// clutch group) pending beside the Veilhound, both hunting frondgrazers. With the
/// Veilhound arriving 2 or 4, the lanternjaw's group, need and supply read the same, while
/// the Veilhound's own group bodies follow its knob (2, then 4).
#[test]
fn the_veilhound_knob_leaves_a_non_pack_hunter_alone() {
    let read = |arrival_size: usize| {
        let mut cfg = hound_config(&[GRAZER], 4, arrival_size);
        set_prey(&mut cfg, GRAZER, 0.5, 3);
        let lj = &mut cfg.founders[LJ.index()];
        lj.founding_count = 1;
        lj.arrival_group = 1;
        lj.catch_bellwings = false;
        let h = lj.hunter.as_mut().expect("the lanternjaw hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[GRAZER.index()] = true;
        h.prey_min_body_ratio = 0.0;
        h.prey_max_ratio = 1e9;
        assert!(lj.pack.is_none() && !arrival::eats_plants(lj), "fixture: a lone hunter");
        let (world, mut flora, mut fauna) = found(cfg);
        assert_pending_alone(&fauna, LJ);
        place(&world, &mut fauna, GRAZER, [10, 20, 30], 1.0);
        check_now(&world, &mut flora, &mut fauna);
        (*fauna.arrivals().of(LJ), fauna.arrivals().of(VH).group_bodies)
    };
    let (lj2, vh2) = read(2);
    let (lj4, vh4) = read(4);
    assert_eq!((vh2, vh4), (2.0, 4.0), "fixture: the Veilhound's knob took");
    assert!(lj2.supply_kg_yr > 0.0, "fixture: the lanternjaw reads its prey: {lj2:?}");
    assert_eq!(
        (lj2.group, lj2.group_bodies, lj2.need_kg_yr, lj2.supply_kg_yr),
        (lj4.group, lj4.group_bodies, lj4.need_kg_yr, lj4.supply_kg_yr),
        "the lanternjaw moved with the Veilhound's knob"
    );
}

/// **Founding at start still places `pack_size`.** Arrival at founding, one Veilhound pack
/// of 4 with an arriving size of 2, frondgrazers founded beside it: four hounds stand after
/// the founding, as one group.
#[test]
fn founding_at_start_still_places_pack_size() {
    let mut cfg = hound_config(&[GRAZER], 4, 2);
    cfg.founding.arrival.mode = ArrivalMode::AtFounding;
    cfg.founders[GRAZER.index()].founding_count = 8;
    let (_world, _flora, fauna) = found(cfg);
    assert!(!ids_of(&fauna, GRAZER).is_empty(), "fixture: prey founded");
    let ids = ids_of(&fauna, VH);
    assert_eq!(ids.len(), 4, "founding at start placed {} hounds, not pack_size 4", ids.len());
    assert_one_group(&fauna, &ids);
}

// ---------------------------------------------------------------------------------------
// B. The arrival supply counts only prey the arriving group can take grown.
// ---------------------------------------------------------------------------------------

/// The Veilhound (pack `pack_size`, arriving `arrival_size`, need cut) with table
/// {frondgrazer, lanternjaw}, the lanternjaw's grown window factor `f_j`, ratio `ratio`:
/// its supply after one check with one grown frondgrazer and one grown lanternjaw standing.
fn hound_supply(pack_size: usize, arrival_size: usize, f_j: f64, ratio: f64, with_grazer: bool) -> (f64, FaunaConfig) {
    let prey: &[Founder] = if with_grazer { &[GRAZER, LJ] } else { &[LJ] };
    let mut cfg = hound_config(prey, pack_size, arrival_size);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    set_prey(&mut cfg, LJ, 0.5, 2);
    cfg.founders[LJ.index()].adult_size_window_factor = f_j;
    cfg.founders[VH.index()].hunter.as_mut().unwrap().prey_max_ratio = ratio;
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_pending_alone(&fauna, VH);
    if with_grazer {
        place(&world, &mut fauna, GRAZER, [10], 1.0);
    }
    place(&world, &mut fauna, LJ, [40], 0.9);
    check_now(&world, &mut flora, &mut fauna);
    (fauna.arrivals().of(VH).supply_kg_yr, cfg)
}

/// The edge ratio at which `bodies` grown Veilhounds just take a grown lanternjaw counting
/// `f_j ×` its size: `f_j · s_j / (bodies · s_h)`.
fn lj_edge(f_j: f64, bodies: f64) -> (f64, FaunaConfig) {
    let cfg = FaunaConfig::default();
    let r = f_j * grown_size(&cfg, LJ) / (bodies * grown_size(&cfg, VH));
    (r, cfg)
}

/// **A prey just inside the pair's window counts; just outside it adds exactly nothing,
/// while the other lineage still sums by hand.** Lanternjaw window factor 4: its grown window
/// size `w = 4 s_j`; the pair's window is `ratio · 2 s_h`, edge at `ratio = w / (2 s_h)`. A
/// hair above: supply `½(6 b_g + 4 b_j)`. A hair below: `½ · 6 b_g` exactly. A one-body
/// window would leave the lanternjaw out above the edge too; a `pack_size` (4) window would
/// keep it below.
#[test]
fn a_prey_just_inside_the_pairs_window_counts_and_just_outside_adds_nothing() {
    let (edge, base) = lj_edge(4.0, 2.0);
    assert!(grown_size(&base, GRAZER) < 0.5 * 4.0 * grown_size(&base, LJ), "fixture: the frondgrazer is well inside the window at the edge");
    let (inside, cfg) = hound_supply(4, 2, 4.0, edge * (1.0 + EPS), true);
    let g = per_adult(&cfg, GRAZER, 3);
    let j = per_adult(&cfg, LJ, 2);
    assert!(close(inside, g + j), "just inside: supply {inside} against {}", g + j);
    let (outside, _) = hound_supply(4, 2, 4.0, edge * (1.0 - EPS), true);
    assert!(close(outside, g), "just outside: supply {outside} against the frondgrazer's alone {g}");
}

/// **The same prey counts for a bigger arriving group.** At the ratio just below the pair's
/// edge, an arriving group of 4 (and arriving 0 with pack 4, which reads as 4) has a window
/// twice the pair's: the lanternjaw counts, supply `½(6 b_g + 4 b_j)`.
#[test]
fn the_prey_just_outside_the_pair_counts_for_a_group_of_four() {
    let (edge, _) = lj_edge(4.0, 2.0);
    for arrival_size in [4, 0] {
        let (s, cfg) = hound_supply(4, arrival_size, 4.0, edge * (1.0 - EPS), true);
        let want = per_adult(&cfg, GRAZER, 3) + per_adult(&cfg, LJ, 2);
        assert!(close(s, want), "arriving {arrival_size}: supply {s} against {want}");
    }
}

/// **The window factor is applied to the prey.** The pair's window set to `2.5 s_j` (ratio
/// `2.5 s_j / (2 s_h)`), the lanternjaw alone on the table: with factor 1 it counts `s_j`
/// and is taken (supply `½ · 4 b_j`); with factor 4 it counts `4 s_j` and is not (supply 0).
#[test]
fn the_window_factor_is_applied_to_the_prey() {
    let (ratio, _) = lj_edge(2.5, 2.0);
    let (plain, cfg) = hound_supply(4, 2, 1.0, ratio, false);
    assert!(close(plain, per_adult(&cfg, LJ, 2)), "factor 1: supply {plain}");
    let (grown, _) = hound_supply(4, 2, 4.0, ratio, false);
    assert_eq!(grown, 0.0, "factor 4: the grown lanternjaw counts 4 s_j, beyond 2.5 s_j");
}

/// The lanternjaw (a hunter with no pack) pending alone, its table the frondgrazer at ratio
/// `ratio`: its supply after one check with one grown frondgrazer.
fn lone_supply(ratio: f64) -> (f64, FaunaConfig) {
    let mut cfg = empty_roster();
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let lj = &mut cfg.founders[LJ.index()];
    lj.founding_count = 1;
    lj.arrival_group = 1;
    lj.catch_bellwings = false;
    let h = lj.hunter.as_mut().expect("the lanternjaw hunts");
    h.prey = [false; Founder::COUNT];
    h.prey[GRAZER.index()] = true;
    h.prey_min_body_ratio = 0.0;
    h.prey_max_ratio = ratio;
    assert!(lj.pack.is_none() && !arrival::eats_plants(lj), "fixture: a lone hunter");
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_pending_alone(&fauna, LJ);
    place(&world, &mut fauna, GRAZER, [10], 1.0);
    check_now(&world, &mut flora, &mut fauna);
    (fauna.arrivals().of(LJ).supply_kg_yr, cfg)
}

/// **A lone hunter's window is its own body.** The lanternjaw (plain size `s_j`; its own
/// window factor is the prey's knob, not the hunter's) against a grown frondgrazer of size
/// `s_g`: edge at `ratio = s_g / s_j`. A hair above: supply `½ · 6 b_g`; a hair below: 0.
/// A window of two bodies (or of the hunter counted at its prey factor) would keep it below.
#[test]
fn a_lone_hunters_window_is_its_own_body() {
    let base = FaunaConfig::default();
    let edge = grown_size(&base, GRAZER) / grown_size(&base, LJ);
    let (inside, cfg) = lone_supply(edge * (1.0 + EPS));
    assert!(close(inside, per_adult(&cfg, GRAZER, 3)), "just inside: {inside}");
    let (outside, _) = lone_supply(edge * (1.0 - EPS));
    assert_eq!(outside, 0.0, "just outside a lone hunter's window");
}

/// **A prey below the minimum still adds nothing, with the window wide open.** The
/// frondgrazer (plain size `s_g`, grown window factor 4) against the Veilhound's minimum
/// `m · s_h`, the hunter's ONE adult body: at `m = s_g/s_h · (1 + 10⁻⁶)` supply 0; at
/// `m = s_g/s_h · (1 − 10⁻⁶)` supply `½ · 6 b_g`. A minimum against the pair's two bodies
/// would leave it out at the lower `m`; one against the grown window size (`4 s_g`) would
/// keep it at the higher.
#[test]
fn a_prey_below_the_minimum_adds_nothing_with_the_window_open() {
    let base = FaunaConfig::default();
    let edge = grown_size(&base, GRAZER) / grown_size(&base, VH);
    let supply = |m: f64| {
        let mut cfg = hound_config(&[GRAZER], 4, 2);
        set_prey(&mut cfg, GRAZER, 0.5, 3);
        cfg.founders[GRAZER.index()].adult_size_window_factor = 4.0;
        cfg.founders[VH.index()].hunter.as_mut().unwrap().prey_min_body_ratio = m;
        let (world, mut flora, mut fauna) = found(cfg.clone());
        assert_pending_alone(&fauna, VH);
        place(&world, &mut fauna, GRAZER, [10], 1.0);
        check_now(&world, &mut flora, &mut fauna);
        (fauna.arrivals().of(VH).supply_kg_yr, per_adult(&cfg, GRAZER, 3))
    };
    let (below, _) = supply(edge * (1.0 + EPS));
    assert_eq!(below, 0.0, "a frondgrazer under the minimum counted");
    let (at, want) = supply(edge * (1.0 - EPS));
    assert!(close(at, want), "a frondgrazer just over the minimum: {at} against {want}");
}
