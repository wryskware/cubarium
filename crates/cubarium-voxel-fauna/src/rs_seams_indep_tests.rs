//! RS-SEAMS-TESTS: the independent pass over the rimling/skewgaze groundwork (requirement
//! `/build/scratch/RS-SEAMS/brief.md` "Deliver" 1-5). Every expectation is hand arithmetic on a
//! fixture built here or a rule the requirement states; no shipped tuned number is read back.
//! It covers what the implementer's `pods_tests.rs` and `rs_seams_tests.rs` leave open: which
//! age bin a caught head leaves, hand-worked shares, conservation across many pods and stale
//! ids, the pod grid at the corner where both seams meet and at the reach's edge with a cell
//! size that does not divide the world, a bellwing's claim still closing to bellwings, the
//! larva cohort's zero-default dose, ids after a load, the colony clock with no bellwing
//! table, and the clutch and ground placements refusing the rimling.

use crate::larva::{Cohort, Larva, LarvaHost};
use crate::nesting::{Intrusion, Patch};
use crate::pods::{AgeBin, Parcel, PodBins, PodField, PodState, RimlingPod};
use crate::rimling_eggs::EggCohort;
use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::Site;

/// A 32 x 32 soil plain at 0.25 m (8 m a side), a torus, the day clock off; support faces at
/// `y = 2`.
fn plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 32,
        height: 12,
        depth: 32,
        voxel_m: 0.25,
        topology: Topology::Torus,
        seed: 11,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..32 {
        for x in 0..32 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A flying pod with the given heads, stores and age bins (oldest first).
fn pod_with(count: u32, stores: [f64; 5], ages: &[(u32, f64)], at: [f64; 3]) -> RimlingPod {
    let [body, reserve, mineral, energy, dose] = stores;
    RimlingPod {
        id: 0,
        pos: at,
        prev_pos: at,
        state: PodState::Flying { goal: None },
        count,
        body,
        reserve,
        mineral,
        energy,
        ages: ages.iter().map(|&(count, born_s)| AgeBin { count, born_s }).collect(),
        unfed_s: 0.0,
        lay_s: 0.0,
        dose,
        trip: Default::default(),
    }
}

/// A flying pod of `count` heads, all born at 0, at `[x, height, z]`.
fn flier(count: u32, at: [f64; 3]) -> RimlingPod {
    let n = f64::from(count);
    pod_with(count, [n * 3e-4, n * 1e-4, n * 1e-5, n * 8e-4, 0.0], &[(count, 0.0)], at)
}

/// The non-empty age bins of a pod, as `(born_s, count)`.
fn bins(p: &RimlingPod) -> Vec<(f64, u32)> {
    p.ages.iter().filter(|b| b.count > 0).map(|b| (b.born_s, b.count)).collect()
}

fn rel_close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(b.abs()).max(1e-300)
}

// ------------------------------------------------------------------ take_one

/// **One head and its exact share, off the oldest bin.** A pod of 4 holding structure 2,
/// reserve 1, mineral 0.5, energy 8 and dose 0.25 (all exact in binary) gives, by hand, a
/// quarter of each: organic 0.75, mineral 0.125, energy 2, dose 0.0625. The pod keeps the
/// rest (structure 1.5, reserve 0.75, mineral 0.375, energy 6, dose 0.1875) and 3 heads. Its
/// heads are born at 1 s (1 head), 2 s (2 heads) and 3 s (1 head), oldest first: the first
/// catch empties the 1 s bin, the next two come off the 2 s bin, and the last head (the 3 s
/// bin) takes the pod's exact remainder and deletes it. Every parcel here is the same quarter
/// (the stores are pooled evenly). A second pod in the field is never touched.
///
/// Catches: a share of `1 / (count - 1)` (the count lowered first); a head off the youngest
/// bin; the last head leaving a rounding crumb behind or an empty pod stored; a take reaching
/// the neighbouring pod.
#[test]
fn a_catch_takes_one_heads_share_off_the_oldest_bin_and_the_last_takes_the_rest() {
    let mut f = PodField::new();
    let id = f.add(pod_with(4, [2.0, 1.0, 0.5, 8.0, 0.25], &[(1, 1.0), (2, 2.0), (1, 3.0)], [1.0, 2.0, 3.0])).expect("a pod");
    let other = f.add(flier(5, [4.0, 1.0, 4.0])).expect("another pod");
    let other_before = f.get(other).cloned().expect("stored");

    let first = f.take_one(id).expect("a head");
    assert_eq!(first, Parcel { organic: 0.75, mineral: 0.125, energy: 2.0, dose: 0.0625 }, "a quarter of every store");
    let p = f.get(id).cloned().expect("three heads left");
    assert_eq!(p.count, 3);
    assert_eq!((p.body, p.reserve, p.mineral, p.energy, p.dose), (1.5, 0.75, 0.375, 6.0, 0.1875));
    assert_eq!(bins(&p), vec![(2.0, 2), (3.0, 1)], "the head left the oldest bin");

    let second = f.take_one(id).expect("a head");
    assert_eq!(bins(f.get(id).expect("two left")), vec![(2.0, 1), (3.0, 1)], "then the next oldest");
    let third = f.take_one(id).expect("a head");
    let p = f.get(id).cloned().expect("one left");
    assert_eq!(bins(&p), vec![(3.0, 1)], "the youngest head is the last");
    for c in [second, third] {
        assert!(rel_close(c.organic, 0.75, 1e-14) && rel_close(c.mineral, 0.125, 1e-14), "{c:?}");
        assert!(rel_close(c.energy, 2.0, 1e-14) && rel_close(c.dose, 0.0625, 1e-14), "{c:?}");
    }

    let last = f.take_one(id).expect("the last head");
    assert_eq!(last, Parcel { organic: p.body + p.reserve, mineral: p.mineral, energy: p.energy, dose: p.dose }, "the exact remainder");
    assert!(f.get(id).is_none(), "the empty pod is deleted");
    assert_eq!(f.pods().len(), 1);
    assert_eq!(f.get(other), Some(&other_before), "the other pod is untouched");
}

/// **Nothing is made or lost across many catches**, over five pods of uneven heads (1, 2, 7,
/// 13, 100) and uneven stores, caught round-robin with a stale id (one never issued) in the
/// turn, until every pod is gone: each `Some` lowers the field's heads by exactly one; the
/// field's organic, mineral, energy and dose plus every parcel so far stay what the field
/// held (to 1e-12 of it); no store ever goes negative; a `None` (a deleted pod, or the stale
/// id) leaves the field exactly as it was; the catches number the heads.
///
/// Catches: a share that does not add up over a pod's life; a deleted pod's id still taking;
/// an unknown id disturbing another pod; a store driven below zero by rounding.
#[test]
fn many_catches_over_many_pods_conserve_every_store() {
    // A small fixed generator: the stores are uneven but the run is the same every time.
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    let mut draw = move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        0.5 + (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut f = PodField::new();
    let mut ids = Vec::new();
    for (k, &n) in [1u32, 2, 7, 13, 100].iter().enumerate() {
        let m = f64::from(n);
        let stores = [m * 3e-4 * draw(), m * 1e-4 * draw(), m * 1e-5 * draw(), m * 8e-4 * draw(), m * 1e-6 * draw()];
        let ages = if n > 1 { vec![(n / 2, 0.0), (n - n / 2, 5.0)] } else { vec![(1, 0.0)] };
        ids.push(f.add(pod_with(n, stores, &ages, [k as f64, 1.0, 0.0])).expect("a pod"));
    }
    let stale = f.next_id + 40;
    ids.push(stale);
    let whole = [f.organic(), f.mineral(), f.energy(), f.dose()];
    let heads = f.heads();
    let mut taken = [0.0f64; 4];
    let mut catches = 0u64;
    let mut turn = 0usize;
    while !f.is_empty() {
        assert!(turn < 10_000, "the field never emptied");
        let id = ids[turn % ids.len()];
        turn += 1;
        let before = f.clone();
        let Some(c) = f.take_one(id) else {
            assert_eq!(f, before, "a take of id {id} that gave nothing changed the field");
            continue;
        };
        catches += 1;
        assert_eq!(f.heads(), before.heads() - 1, "turn {turn}: one head");
        for (t, x) in taken.iter_mut().zip([c.organic, c.mineral, c.energy, c.dose]) {
            assert!(x >= 0.0, "turn {turn}: a negative parcel {c:?}");
            *t += x;
        }
        let held = [f.organic(), f.mineral(), f.energy(), f.dose()];
        for q in 0..4 {
            assert!((held[q] + taken[q] - whole[q]).abs() <= 1e-12 * whole[q], "turn {turn}, store {q}: {} + {} != {}", held[q], taken[q], whole[q]);
        }
        for p in f.pods() {
            assert!(p.body >= 0.0 && p.reserve >= 0.0 && p.mineral >= 0.0 && p.energy >= 0.0 && p.dose >= 0.0, "pod {p:?}");
            assert_eq!(p.ages.iter().map(|b| u64::from(b.count)).sum::<u64>(), u64::from(p.count), "pod {}: ages", p.id);
        }
    }
    assert_eq!(catches, heads, "one catch a head");
    assert_eq!(f.take_one(stale), None);
}

// ------------------------------------------------------------------ PodBins

/// **The pods' grid at the corner where both seams meet.** On a 32 m torus, from
/// `(31.5, 31.5)` within 1.5 m (distances by hand, wrapped):
/// - `(0.5, 0.5)`: 1 m over each seam, sqrt(2) = 1.41 m: found;
/// - `(0.5, 31.5)`: 1 m over the x seam: found;
/// - `(31.5, 0.6)`: 1.1 m over the z seam: found;
/// - `(30.0 + 1e-9, 31.5)`: just inside the reach: found;
/// - `(30.0 - 1e-6, 31.5)`: just outside it: not found;
/// - `(1.0, 1.0)`: 1.5 m over each seam, 2.12 m: not found;
/// - `(31.5, 16.0)` flying at a height of 31.5 m: 15.5 m off on the plane (the height is not
///   a plane coordinate): not found;
/// - a settled pod at `(31.5, 31.5)` itself: found, last (the highest id); a hunter takes
///   settled rimlings too (Wrysk 2026-12-10).
///
/// The answer is the same with cells of 2 m, 3 m and 5 m (3 and 5 do not divide 32 m, so the
/// last cell before each seam is short), ids ascend, each with its stored position, and a
/// query far from every pod finds none. `out` is cleared first.
#[test]
fn the_pod_grid_finds_pods_over_both_seams_and_keeps_to_the_reach() {
    let c = VoxelConfig { width: 256, depth: 256, height: 8, voxel_m: 0.125, topology: Topology::Torus, ..VoxelConfig::default() };
    let mut f = PodField::new();
    let places = [
        [0.5, 4.0, 0.5],
        [0.5, 1.0, 31.5],
        [31.5, 2.0, 0.6],
        [30.0 + 1e-9, 1.0, 31.5],
        [30.0 - 1e-6, 1.0, 31.5],
        [1.0, 1.0, 1.0],
        [31.5, 31.5, 16.0],
    ];
    let ids: Vec<u64> = places.iter().map(|&at| f.add(flier(3, at)).expect("a pod")).collect();
    let settled = f.add(flier(3, [31.5, 1.0, 31.5])).expect("a pod");
    f.get_mut(settled).expect("it").state = PodState::Settled { host: LarvaHost::Stand(2) };
    let mut wanted: Vec<(u64, [f64; 3])> = (0..4).map(|k| (ids[k], places[k])).collect();
    wanted.push((settled, [31.5, 1.0, 31.5]));
    for bin_m in [2.0, 3.0, 5.0] {
        let grid = PodBins::build(&f, c.wrap_m(), bin_m, 9);
        assert_eq!(grid.len(), places.len() + 1, "every flier and the settled pod, cell {bin_m} m");
        let mut out = vec![(999, [0.0; 3])];
        grid.around(31.5, 31.5, 1.5, &mut out);
        assert_eq!(out, wanted, "cell {bin_m} m");
        grid.around(16.0, 8.0, 1.5, &mut out);
        assert!(out.is_empty(), "nothing near the middle, cell {bin_m} m: {out:?}");
    }
}

// ------------------------------------------------------------------ claims per lineage

/// **A bellwing's claim still closes to bellwings; a skewgaze's never does** (and the other
/// way round). The skewgaze is lent the bellwing's nest table (its own is the next package's).
/// A bellwing holds a patch around (2, 2) and a skewgaze one around (6, 6), each 1 m; a
/// seedporter (no nest table) carries a stray patch around (4, 4). In the maps built from the
/// bodies: each lineage's map holds its own disc and not the other's, and the seedporter's
/// patch is in no map. A second (female) bellwing that shuns the bellwing holder is turned away (the
/// bellwing's rule, as before) at (2, 2); one that shuns the skewgaze holder sips freely at
/// (6, 6), as the bellwing map has no disc there; the same two checks hold mirrored for a
/// second skewgaze.
#[test]
fn a_lineages_claim_closes_to_its_own_kind_only() {
    let world = plain();
    let view = world.view();
    let mut cfg = FaunaConfig::default();
    let nest = cfg.founder(Founder::Bellwing).nest.expect("the bellwing nests");
    cfg.founders[Founder::Skewgaze.index()].nest = Some(nest);
    let mut fauna = Fauna::new(cfg.clone());
    for f in [Founder::Bellwing, Founder::Skewgaze] {
        let pose = Pose { x: 4.0, z: 4.0, heading_rad: 0.0, y_m: 1.5 };
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: f, stores: StartingStores::FULL }), "{f:?} placed");
    }
    let found = |f: Founder| *fauna.animals().iter().find(|a| a.founder == Some(f)).expect("placed");
    let patch = |x: f64| Some(Patch { x_m: x, z_m: x, r_m: 1.0, low_s: 0.0, male: None, nest_at: None });
    let mut bw = found(Founder::Bellwing);
    bw.nesting.patch = patch(2.0);
    let mut sg = found(Founder::Skewgaze);
    sg.nesting.patch = patch(6.0);
    let mut stray = bw;
    stray.id = sg.id.max(bw.id) + 1;
    stray.founder = Some(Founder::Seedporter);
    stray.nesting.patch = patch(4.0);
    let maps = crate::nesting::claim_maps(&view, &cfg, [&bw, &sg, &stray], 7);
    let owner = |f: Founder, at: f64| maps.of(f).at(at, at).map(|d| d.owner);
    assert_eq!((owner(Founder::Bellwing, 2.0), owner(Founder::Bellwing, 6.0)), (Some(bw.id), None));
    assert_eq!((owner(Founder::Skewgaze, 6.0), owner(Founder::Skewgaze, 2.0)), (Some(sg.id), None));
    for f in Founder::ALL {
        assert_eq!(owner(f, 4.0), None, "{f:?}: a lineage with no nest table claims nothing");
    }

    let ring = view.config.wrap_m();
    let nobody = |_: u64| None;
    // A second body of `like`'s lineage, new to the place, shunning `holder` for a while.
    let visitor = |like: crate::Animal, holder: u64| {
        let mut v = like;
        v.id = stray.id + 1;
        v.nesting = Default::default();
        // A female: a male is let into a patch whose male seat is free, whatever it shuns.
        v.nesting.female = Some(true);
        v.nesting.shun = Some((holder, 1_000));
        v
    };
    for (own, own_at, other, other_at) in [(bw, 2.0, sg, 6.0), (sg, 6.0, bw, 2.0)] {
        let lineage = own.founder.expect("a founder");
        let map = maps.of(lineage);
        let v = visitor(own, own.id);
        let at_own = crate::nesting::intrusion(&nest, map, &v, own_at, own_at, 7, ring, nobody);
        assert_eq!(at_own, Intrusion::Shunned, "{lineage:?}: its own kind's claim still turns it away");
        let v = visitor(own, other.id);
        let at_other = crate::nesting::intrusion(&nest, map, &v, other_at, other_at, 7, ring, nobody);
        assert_eq!(at_other, Intrusion::Free, "{lineage:?}: the other lineage's ground never closes to it");
    }
}

// ------------------------------------------------------------------ saved state

/// **Old larva cohorts read a zero dose; a dosed one keeps it.** A cohort saved before the
/// dose seam (the same named fields, no `dose`) reads back with dose 0 and its other fields
/// intact; a cohort holding a dose round-trips it.
#[test]
fn a_larva_cohort_without_a_dose_reads_zero_and_a_dose_round_trips() {
    #[derive(serde::Serialize)]
    struct OldCohort {
        count: f64,
        organic: f64,
        mineral: f64,
        energy: f64,
        age_s: f64,
        unfed_s: f64,
        mother: Option<u8>,
    }
    let old = OldCohort { count: 12.5, organic: 3e-4, mineral: 2e-5, energy: 6e-3, age_s: 40.0, unfed_s: 2.0, mother: None };
    let read: Cohort = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&old)).expect("an old cohort reads");
    assert_eq!(read, Cohort { count: 12.5, organic: 3e-4, mineral: 2e-5, energy: 6e-3, age_s: 40.0, unfed_s: 2.0, mother: None, dose: 0.0 });
    let dosed = Cohort { dose: 0.375, ..read };
    let back: Cohort = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&dosed)).expect("reads");
    assert_eq!(back, dosed);
}

/// **The rimling's stocks in the totals and the save.** On a layer holding nothing of the rimling's: putting egg cohorts
/// on two faces raises the layer's organic, mineral and energy by exactly their stores; adding
/// two pods by theirs; a catch taken straight out of the field lowers them by exactly the
/// parcel (the totals read the pods as they stand). The save of that layer, holding egg cohorts
/// at two heights, two rain episodes, a flying pod with a goal and a dose and a settled one,
/// loads back equal (eggs, pods, totals); the next pod added after the load takes a fresh id,
/// never one the loaded pods hold. The same bytes tagged schema 103 are refused.
#[test]
fn eggs_and_pods_count_in_the_totals_and_survive_a_save_with_fresh_ids() {
    let mut fauna = Fauna::new(FaunaConfig::default());
    let totals = |f: &Fauna| [f.view().organic(), f.view().mineral(), f.view().energy()];
    let close3 = |a: [f64; 3], b: [f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= 1e-12 * a[k].abs().max(b[k].abs()).max(1e-12));
    let base = totals(&fauna);
    let plus = |x: [f64; 3]| [base[0] + x[0], base[1] + x[1], base[2] + x[2]];

    let e = EggCohort { count: 30, organic: 5e-4, mineral: 3e-5, energy: 1e-2, age_s: 12.0, viability: 0.75, rain_mark: 0, dose: 0.0 };
    fauna.eggs_mut().at_mut(Site { x: 3, y: 2, z: 5 }).push(e);
    fauna.eggs_mut().at_mut(Site { x: 3, y: 4, z: 5 }).push(EggCohort { count: 4, organic: 1e-4, dose: 0.02, rain_mark: 1, ..e });
    fauna.eggs_mut().note_rain(true);
    fauna.eggs_mut().note_rain(false);
    fauna.eggs_mut().note_rain(true);
    let eggs = [6e-4, 6e-5, 2e-2];
    assert!(close3(totals(&fauna), plus(eggs)), "the eggs are in the totals: {:?}", totals(&fauna));

    let a = fauna.pods_mut().add(pod_with(8, [4e-3, 2e-3, 1e-4, 9e-2, 0.04], &[(3, 0.0), (5, 6.0)], [1.0, 1.5, 2.0])).expect("a");
    fauna.pods_mut().get_mut(a).expect("a").state = PodState::Flying { goal: Some(LarvaHost::Stand(7)) };
    let b = fauna.pods_mut().add(pod_with(2, [1e-3, 1e-3, 2e-5, 2e-2, 0.0], &[(2, 1.0)], [5.0, 0.5, 6.0])).expect("b");
    fauna.pods_mut().get_mut(b).expect("b").state = PodState::Settled { host: LarvaHost::Stand(3) };
    let with_pods = [eggs[0] + 6e-3 + 2e-3, eggs[1] + 1e-4 + 2e-5, eggs[2] + 9e-2 + 2e-2];
    assert!(close3(totals(&fauna), plus(with_pods)), "the pods are in the totals: {:?}", totals(&fauna));
    let c = fauna.pods_mut().take_one(a).expect("a catch");
    let after = [with_pods[0] - c.organic, with_pods[1] - c.mineral, with_pods[2] - c.energy];
    assert!(close3(totals(&fauna), plus(after)), "the totals follow the pods as they stand");

    let bytes = fauna.save();
    let mut back = Fauna::load(&bytes).expect("a layer with eggs and pods loads");
    assert_eq!(back.eggs(), fauna.eggs());
    assert_eq!(back.eggs().rain_episodes, 2);
    assert_eq!(back.pods(), fauna.pods());
    assert_eq!(back.pods().get(a).map(|p| (p.dose, p.state)), fauna.pods().get(a).map(|p| (p.dose, p.state)));
    assert_eq!(totals(&back), totals(&fauna));
    let fresh = back.pods_mut().add(flier(1, [0.0; 3])).expect("a new pod");
    assert!(fresh > a && fresh > b, "a loaded field reuses no id: {fresh} after {a}, {b}");

    // SAVE-103: 103 now reads (Wrysk 2026-12-08); the schema before the oldest read is refused.
    let older = cubarium_voxel::statecodec::retag(&bytes, crate::READS[0] - 1).expect("a named envelope");
    assert!(Fauna::load(&older).is_err(), "a schema-102 save is refused");
}

// ------------------------------------------------------------------ the colony clock

/// **The colony clock reads whichever lineage carries the larva table.** With no lineage
/// carrying one it is still a clock (at least one tick, no panic). With the bellwing carrying
/// none and only the rimling a table of 2.5 s (50 ticks at 20 Hz), the clock is 50 ticks; the
/// same table on the lanternjaw alone gives the same; a table shorter than a tick gives one.
///
/// Catches: the clock still reading the bellwing's slot (it would stay at the fallback).
#[test]
fn the_colony_clock_reads_the_larva_table_of_any_lineage() {
    let mut none = FaunaConfig::default();
    for f in Founder::ALL {
        none.founders[f.index()].larva = None;
    }
    let fallback = crate::colony::stride_ticks(&none);
    assert!(fallback >= 1, "no larva table still gives a clock");
    let ticks_per_s = f64::from(cubarium_voxel::TICK_HZ);
    let with = |f: Founder, step_s: f64| {
        let mut c = none.clone();
        c.founders[f.index()].larva = Some(Larva { step_s, ..Larva::BELLWING });
        crate::colony::stride_ticks(&c)
    };
    let want = (2.5 * ticks_per_s).round() as u64;
    assert_ne!(want, fallback, "fixture: 2.5 s is not the fallback clock");
    assert_eq!(with(Founder::Rimling, 2.5), want, "the rimling's table");
    assert_eq!(with(Founder::Lanternjaw, 2.5), want, "the lanternjaw's table");
    assert_eq!(with(Founder::Rimling, 0.1 / ticks_per_s), 1, "at least one tick");
}

// ------------------------------------------------------------------ inert lineages

/// **No placement makes a rimling body or clutch.** On a soil plain, placing a rimling on the
/// ground, on an exact support face, or burying its eggs is refused, the id allocator does not
/// move and nothing is in the layer; the same holds with the rimling's animal rule set to lay
/// dormant buried eggs (so the clutch path's own gate would let a lineage through): a buried
/// rimling clutch would hatch an animal body. A skewgaze, an ordinary body, is placed on the
/// plain (the refusal is the rimling's alone).
#[test]
fn no_placement_makes_a_rimling_body_or_clutch() {
    let world = plain();
    let face = Site { x: 8, y: 2, z: 8 };
    let mut dormant = FaunaConfig::default();
    {
        let r = &mut dormant.founders[Founder::Rimling.index()].core.reproduction;
        r.mode = crate::BirthMode::Eggs;
        r.dormant = true;
        r.egg_organic = 1e-5;
    }
    for (what, cfg) in [("shipped", FaunaConfig::default()), ("dormant eggs", dormant)] {
        let mut fauna = Fauna::new(cfg);
        let births = fauna.view().ledger.births;
        let stores = StartingStores::FULL;
        let tries = [
            ("ground", Command::IntroduceFounder { x: 8, z: 8, founder: Founder::Rimling, stores, heading_rad: 0.0 }),
            ("face", Command::IntroduceFounderOnFace { site: face, founder: Founder::Rimling, stores, heading_rad: 0.0 }),
            ("buried eggs", Command::BuryClutch { site: face, lineage: Founder::Rimling, eggs: 3 }),
        ];
        for (how, command) in tries {
            assert!(!fauna.apply(&world, command), "{what}: a rimling placed by {how}");
        }
        assert_eq!(fauna.view().ledger.births, births, "{what}: an id was spent");
        assert!(fauna.animals().is_empty() && fauna.view().clutches.is_empty(), "{what}: something was placed");
        let pose = Pose { x: 2.0, z: 2.0, heading_rad: 0.0, y_m: 1.5 };
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: Founder::Skewgaze, stores }), "{what}: a skewgaze is placed");
    }
}
