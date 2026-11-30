//! STEP3-FLORA-TESTS: the independent pass's checks of the flora change description.
//!
//! The law (the package's brief): **for every reader, the snapshot it read before, brought
//! forward by the description, is the snapshot it reads now**, or the description says whole.
//! The oracle is the snapshot itself (a full copy of the live flora): a reader's earlier copy,
//! moved by the index map and re-read only where the description names, must equal it, and the
//! identities named removed and inserted must be the two lists' set differences. Nothing here
//! reads the implementation's own follow helper.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::super::super::{PackSnapshot, SnapshotCopier};
use super::super::*;
use super::{busy, busy_at, models, producer, tick};
use crate::voxel::stand::{Part, Stands};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command, CoveredFace, Deposit, DepositKind, Flora, Ground, Species, Splices, Stand};

/// A small fixed-seed generator (splitmix64), so every failure replays from its seed.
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
}

/// What a reader keeps of a snapshot's flora, with the two fields the change list does not
/// promise (`touched.rs`'s module note: a stand's drink receipt, a ground entry's
/// fragmentation clock) zeroed, since no drawing reads them.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    stands: Vec<Stand>,
    ground: BTreeMap<Site, Ground>,
    faces: Vec<Option<CoveredFace>>,
}

fn seen(snap: &PackSnapshot) -> Seen {
    seen_view(snap.scene_views().1)
}

fn seen_view(v: cubarium_voxel_flora::FloraView<'_>) -> Seen {
    let mut stands = v.stands.to_vec();
    for s in &mut stands {
        s.water_m3 = 0.0;
    }
    let ground = v
        .ground
        .iter()
        .map(|g| {
            let mut g = g.clone();
            g.fragmented_s = 0.0;
            (g.site, g)
        })
        .collect();
    let faces = (0..v.cover.face_count()).map(|i| v.cover.in_slot(i).copied()).collect();
    Seen { stands, ground, faces }
}

fn ascending_unique<T: Ord>(v: &[T]) -> bool {
    v.windows(2).all(|w| w[0] < w[1])
}

/// The reader's step, written from the description's contract alone: every index of the old
/// list the map keeps lands at its new index; every index the description names is re-read
/// from the snapshot; nothing else is read. `Err` says what broke.
fn bring_forward(was: &Seen, c: &StandChanges, now: &Seen) -> Result<Seen, String> {
    if c.old_len as usize != was.stands.len() || c.new_len as usize != now.stands.len() {
        return Err(format!("lengths {}→{} for lists {}→{}", c.old_len, c.new_len, was.stands.len(), now.stands.len()));
    }
    for (name, ok) in [
        ("stands", ascending_unique(&c.stands)),
        ("removed", ascending_unique(&c.removed)),
        ("inserted", ascending_unique(&c.inserted)),
        ("faces", ascending_unique(&c.faces)),
    ] {
        if !ok {
            return Err(format!("`{name}` not ascending and unique"));
        }
    }
    if let Some(&j) = c.stands.iter().find(|&&j| j >= c.new_len) {
        return Err(format!("listed index {j} past the new list's {}", c.new_len));
    }
    let mut out: Vec<Option<Stand>> = vec![None; now.stands.len()];
    for (i, s) in was.stands.iter().enumerate() {
        if let Some(j) = c.map(i as u32) {
            let slot = out.get_mut(j as usize).ok_or(format!("old {i} maps to {j}, past the new list"))?;
            if slot.is_some() {
                return Err(format!("two old indices map to {j}"));
            }
            *slot = Some(*s);
        }
    }
    for &j in &c.stands {
        out[j as usize] = Some(now.stands[j as usize]);
    }
    let stands = out
        .into_iter()
        .enumerate()
        .map(|(j, s)| s.ok_or(format!("new index {j} neither kept by the map nor listed")))
        .collect::<Result<Vec<_>, _>>()?;
    let ground = if c.ground_all {
        now.ground.clone()
    } else {
        let mut g = was.ground.clone();
        for site in &c.ground {
            match now.ground.get(site) {
                Some(e) => g.insert(*site, e.clone()),
                None => g.remove(site),
            };
        }
        g
    };
    let mut faces = was.faces.clone();
    faces.resize(now.faces.len(), None);
    for &slot in &c.faces {
        if let Some(f) = faces.get_mut(slot as usize) {
            *f = now.faces[slot as usize];
        }
    }
    Ok(Seen { stands, ground, faces })
}

/// The law for one `Changes` answer; `Err` names the first part that broke.
fn law(was: &Seen, c: &StandChanges, now: &Seen) -> Result<(), String> {
    let got = bring_forward(was, c, now)?;
    if got.stands != now.stands {
        let j = got.stands.iter().zip(&now.stands).position(|(a, b)| a != b);
        return Err(format!("stands differ, first at {j:?}"));
    }
    if got.ground != now.ground {
        let site = now.ground.keys().chain(got.ground.keys()).find(|s| got.ground.get(s) != now.ground.get(s));
        return Err(format!("ground differs, first at {site:?}"));
    }
    if got.faces != now.faces {
        return Err("face slots differ".into());
    }
    let ids = |s: &Seen| s.stands.iter().map(|s| s.id).collect::<BTreeSet<u64>>();
    let (a, b) = (ids(was), ids(now));
    let removed: Vec<u64> = a.difference(&b).copied().collect();
    let inserted: Vec<u64> = b.difference(&a).copied().collect();
    if c.removed != removed || c.inserted != inserted {
        return Err(format!("identities: removed {:?} vs {removed:?}, inserted {:?} vs {inserted:?}", c.removed, c.inserted));
    }
    Ok(())
}

/// One reader: its place, the copy it holds, and the fill it read.
#[derive(Default)]
struct Follower {
    place: FloraReader,
    was: Option<(FloraStamp, Seen)>,
}

#[derive(Default, Debug)]
struct Tally {
    reads: u32,
    changes: u32,
    whole: u32,
    same: u32,
    /// `Changes` answers with a stand list edit, with both a removal and an insertion, that
    /// listed fewer stands than the list holds (the description carries something), that
    /// spanned more than one fill, and whose base was not the copier's previous fill.
    spliced: u32,
    born_and_gone: u32,
    swapped_in_place: u32,
    sparse: u32,
    spanning: u32,
    composed: u32,
    cross_buffer: u32,
}

/// What a reader is told about `snap`, checked against the law; the tally counts what the
/// case exercised.
#[allow(clippy::too_many_arguments)]
fn read_and_check(r: &mut Follower, snap: &PackSnapshot, buf: usize, last_buf: &mut [Option<usize>; 2], who: usize, fills: &Fills, t: &mut Tally, label: &str) {
    let d = snap.flora_changes().expect("a filled snapshot carries a description");
    let now = seen(snap);
    t.reads += 1;
    let answer = r.place.read(&d);
    match answer {
        FloraSince::Whole => t.whole += 1,
        FloraSince::Same => {
            let (end, was) = r.was.as_ref().unwrap_or_else(|| panic!("{label}: a reader with no place was told `Same`"));
            assert_eq!(*end, d.end, "{label}: `Same` for another fill");
            assert!(*was == now, "{label}: `Same`, but the flora differs");
            t.same += 1;
        }
        FloraSince::Changes(c) => {
            let (end, was) = r.was.as_ref().unwrap_or_else(|| panic!("{label}: a reader with no place was told `Changes`"));
            assert_eq!(d.base, Some(*end), "{label}: changes from a base the reader did not read");
            if let Err(e) = law(was, c, &now) {
                panic!("{label}: the earlier snapshot plus the description is not this one: {e}\n{c:?}");
            }
            t.changes += 1;
            t.spliced += u32::from(c.splices.is_some());
            t.sparse += u32::from((c.stands.len() as u32) < c.new_len);
            // Coverage only: what the window held.
            let (ia, ib) = (fills.at[end], fills.at[&d.end]);
            t.spanning += u32::from(ib > ia + 1);
            t.composed += u32::from(ib > 0 && d.base != Some(fills.order[ib - 1]));
            let (wa, wb) = (&fills.ids[ia], &fills.ids[ib]);
            t.born_and_gone += u32::from((ia + 1..ib).any(|k| fills.ids[k].iter().any(|id| !wa.contains(id) && !wb.contains(id))));
            let pos = |s: &Seen| s.stands.iter().map(|s| s.id).collect::<Vec<u64>>();
            let (pa, pb) = (pos(was), pos(&now));
            t.swapped_in_place += u32::from(pa.iter().zip(&pb).any(|(x, y)| !wb.contains(x) && !wa.contains(y)));
            t.cross_buffer += u32::from(last_buf[who].is_some_and(|b| b != buf));
        }
    }
    last_buf[who] = Some(buf);
    r.was = Some((d.end, now));
}

/// Every fill in the copier's order, with its list's identities (coverage bookkeeping).
#[derive(Default)]
struct Fills {
    order: Vec<FloraStamp>,
    at: HashMap<FloraStamp, usize>,
    ids: Vec<BTreeSet<u64>>,
}

/// **The law over random sequences** (the brief's property): births, deaths and growth (spread
/// plant steps), consumer takes, deposits (some on new sites), vine visits, commands (which
/// restart the change list), copier resets; posts into three recycled snapshots, sometimes
/// refilling the one still waiting (composition), sometimes a stale one; a pack reader that
/// takes what it reads (or not), and an observer that never takes and is now and then
/// replaced by a reader made after the snapshot. Whatever the sequence, every `Changes`
/// answer brings the reader's copy exactly to the snapshot; `Same` only for the very flora
/// read; a reader with no place, or after a reset or a command, never `Changes`. Fixed seeds;
/// the label names the seed and step to replay.
#[test]
fn every_reader_brought_forward_by_its_description_reaches_the_snapshot_it_reads() {
    let mut total = Tally::default();
    for seed in [1u64, 2, 3, 4] {
        let t = run_sequence(seed, 220, seed == 3);
        eprintln!("seed {seed}: {t:?}");
        for (a, b) in [
            (&mut total.reads, t.reads),
            (&mut total.changes, t.changes),
            (&mut total.whole, t.whole),
            (&mut total.same, t.same),
            (&mut total.spliced, t.spliced),
            (&mut total.born_and_gone, t.born_and_gone),
            (&mut total.swapped_in_place, t.swapped_in_place),
            (&mut total.sparse, t.sparse),
            (&mut total.spanning, t.spanning),
            (&mut total.composed, t.composed),
            (&mut total.cross_buffer, t.cross_buffer),
        ] {
            *a += b;
        }
    }
    eprintln!("total: {total:?}");
    // The sequences must exercise what the law is about, or a green run proves nothing.
    // Whole answers are many by construction (stale buffers, a reader that never takes, new
    // readers, commands, resets); a quarter of the reads must still follow.
    assert!(total.changes * 4 >= total.reads, "reads follow: {total:?}");
    assert!(total.whole > 0 && total.same > 0, "fixture: whole and same answers occur: {total:?}");
    assert!(total.spliced > 0 && total.sparse > 0, "fixture: stand list edits, and sparse descriptions: {total:?}");
    assert!(total.spanning > 0 && total.composed > 0 && total.cross_buffer > 0, "fixture: skipped fills, composed refills, recycled buffers: {total:?}");
}

fn run_sequence(seed: u64, steps: u32, plain_fill: bool) -> Tally {
    let mut rng = Rng(seed);
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let mut feed = producer();
    let mut copier = SnapshotCopier::new(0);
    let mut bufs: Vec<PackSnapshot> = (0..3).map(|_| PackSnapshot::default()).collect();
    let mut last_filled: Option<usize> = None;
    let mut readers = [Follower::default(), Follower::default()];
    let mut last_buf = [None, None];
    let mut fills = Fills::default();
    let mut t = Tally::default();
    for step in 0..steps {
        let label = format!("seed {seed}, step {step}");
        // The world moves.
        match rng.below(100) {
            0..=44 => {
                for _ in 0..=rng.below(3) {
                    tick(&mut flora, &mut world);
                }
            }
            45..=56 => {
                let stands = flora.view().stands;
                if !stands.is_empty() {
                    let s = stands[rng.below(stands.len() as u64) as usize];
                    flora.take_foliage(s.site, s.foliage * 0.4);
                }
            }
            57..=60 => {
                let v = flora.view();
                let n = v.cover.face_count();
                if let Some(f) = (n > 0).then(|| v.cover.in_slot(rng.below(n as u64) as usize).map(|f| f.face)).flatten() {
                    flora.visit_face(f);
                }
            }
            61..=70 => {
                let litter = Deposit { kind: DepositKind::Litter, organic: 1e-4, mineral: 0.0, energy: 1e-4 };
                let site = {
                    let v = flora.view();
                    if rng.chance(50) && !v.stands.is_empty() {
                        v.stands[rng.below(v.stands.len() as u64) as usize].site
                    } else if !v.ground.is_empty() {
                        v.ground[rng.below(v.ground.len() as u64) as usize].site
                    } else {
                        Site { x: 5, y: 3, z: 3 }
                    }
                };
                flora.deposit(site, litter);
            }
            71..=72 => {
                let (x, z) = (rng.below(40) as i64, rng.below(10) as u32);
                flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 });
            }
            73 => copier.reset(),
            _ => {}
        }
        // A post: refill the waiting snapshot, or fill one of the three (perhaps stale).
        if rng.chance(50) {
            let b = match last_filled {
                Some(b) if rng.chance(45) => b,
                _ => rng.below(3) as usize,
            };
            let snap = &mut bufs[b];
            if plain_fill {
                copier.fill(&world.view(), flora.view(), fauna.view(), snap);
            } else {
                copier.fill_live_scene(&world.view(), &flora, &fauna, &mut feed, snap);
                assert_eq!(seen(snap), seen_view(flora.view()), "{label}: live render inputs");
            }
            let d = snap.flora_changes().expect("filled");
            fills.at.insert(d.end, fills.order.len());
            fills.order.push(d.end);
            fills.ids.push(flora.view().stands.iter().map(|s| s.id).collect());
            last_filled = Some(b);
        }
        // The pack reads the newest snapshot (now and then a stale one) and mostly takes it.
        if let Some(newest) = last_filled.filter(|_| rng.chance(55)) {
            let b = if rng.chance(15) { rng.below(3) as usize } else { newest };
            if bufs[b].flora_changes().is_some() {
                read_and_check(&mut readers[0], &bufs[b], b, &mut last_buf, 0, &fills, &mut t, &format!("{label}, pack reads {b}"));
                if rng.chance(75) {
                    bufs[b].take_feed();
                }
            }
        }
        // The observer reads without taking; now and then it is a new reader.
        if rng.chance(4) {
            readers[1] = Follower::default();
            last_buf[1] = None;
            if let Some(b) = last_filled {
                let d = bufs[b].flora_changes().unwrap();
                assert_eq!(readers[1].place.peek(&d), FloraSince::Whole, "{label}: a reader made after the snapshot reads it whole");
            }
        }
        if let Some(b) = last_filled.filter(|_| rng.chance(30)) {
            read_and_check(&mut readers[1], &bufs[b], b, &mut last_buf, 1, &fills, &mut t, &format!("{label}, observer reads {b}"));
        }
    }
    t
}

/// **A copier reset, a reload at an earlier tick and a command never read as unchanged**, and one
/// reader's reading never moves another's place: two readers at different bases each get the
/// answer for their own base (the lagging one whole, the current one the changes), whichever
/// reads first.
#[test]
fn a_reset_or_a_command_is_never_unchanged_and_readers_keep_their_own_places() {
    let (mut world, mut flora) = busy(20);
    let fauna = Fauna::new(FaunaConfig::default());
    let (mut feed, mut copier, mut snap) = (producer(), SnapshotCopier::new(0), PackSnapshot::default());
    let mut post = |copier: &mut SnapshotCopier, world: &World, flora: &Flora, snap: &mut PackSnapshot| {
        copier.fill_scene(&world.view(), flora.view(), fauna.view(), &mut feed, snap);
        snap.take_feed();
    };
    let (mut current, mut lagging) = (Follower::default(), Follower::default());
    let (mut lb, mut fills, mut tally) = ([None, None], Fills::default(), Tally::default());
    let log = |fills: &mut Fills, snap: &PackSnapshot, flora: &Flora| {
        let e = snap.flora_changes().unwrap().end;
        fills.at.insert(e, fills.order.len());
        fills.order.push(e);
        fills.ids.push(flora.view().stands.iter().map(|s| s.id).collect());
    };
    post(&mut copier, &world, &flora, &mut snap);
    log(&mut fills, &snap, &flora);
    read_and_check(&mut current, &snap, 0, &mut lb, 0, &fills, &mut tally, "first, current");
    read_and_check(&mut lagging, &snap, 0, &mut lb, 1, &fills, &mut tally, "first, lagging");
    assert_eq!(tally.whole, 2, "a first fill is whole to every reader");
    for k in 0..6 {
        tick(&mut flora, &mut world);
        post(&mut copier, &world, &flora, &mut snap);
        log(&mut fills, &snap, &flora);
        let d = snap.flora_changes().unwrap();
        // The lagging reader reads every other fill, before the current one.
        if k % 2 == 1 {
            assert_eq!(lagging.place.peek(&d), FloraSince::Whole, "fill {k}: a reader two fills behind on a single taken snapshot");
            read_and_check(&mut lagging, &snap, 0, &mut lb, 1, &fills, &mut tally, &format!("fill {k}, lagging"));
        }
        let before = tally.changes;
        read_and_check(&mut current, &snap, 0, &mut lb, 0, &fills, &mut tally, &format!("fill {k}, current"));
        assert_eq!(tally.changes, before + 1, "fill {k}: the current reader follows a spread tick, whoever read first");
    }

    // A copier reset (another world, or a save loaded): never `Changes` from the old place.
    tick(&mut flora, &mut world);
    copier.reset();
    post(&mut copier, &world, &flora, &mut snap);
    let d = snap.flora_changes().unwrap();
    assert!(d.changes().is_none(), "after a copier reset: {:?}", d.what);
    assert_eq!(current.place.peek(&d), FloraSince::Whole, "after a copier reset the reader reads whole");
    current.place.read(&d);

    // A world reload at an earlier tick resets the copier by itself.
    let (world0, _) = busy(20);
    assert!(world0.tick() < world.tick(), "fixture: the reloaded world is earlier");
    post(&mut copier, &world0, &flora, &mut snap);
    let d = snap.flora_changes().unwrap();
    assert!(d.changes().is_none(), "a world at an earlier tick: {:?}", d.what);
    assert_eq!(current.place.read(&d), FloraSince::Whole, "a world at an earlier tick is read whole");

    // A dig, then a seed command: the command restarts the list, so whole, never empty.
    post(&mut copier, &world, &flora, &mut snap);
    current.place.read(&snap.flora_changes().unwrap());
    world.apply(WorldCommand::SetMaterial { x: 1, y: 2, z: 1, material: Material::Air });
    assert!(flora.apply(&world, Command::Seed { x: 33, z: 5, species: Species::Bloomcrown, wood: 0.4 }));
    post(&mut copier, &world, &flora, &mut snap);
    let d = snap.flora_changes().unwrap();
    assert!(d.changes().is_none(), "after a command: {:?}", d.what);
    assert_eq!(current.place.read(&d), FloraSince::Whole);
}

/// **Marks-only work, then a stand rebuild again, draws what a fresh full rebuild draws**: the
/// marks-only passes let the stand comparison go, so the first stand rebuild after them must
/// not keep a stand by a comparison made before them. Through spread steps (births, deaths,
/// growth) and a take while marks-only, every cell's part kind, crown heart and paint equal a
/// fresh full rebuild's, and so does a control that never went marks-only.
#[test]
fn a_stand_rebuild_after_marks_only_passes_draws_as_a_fresh_full_rebuild() {
    let (mut world, mut flora) = busy_at(20, 0.25);
    let lib = models(&world);
    let incremental = || {
        let mut s = Stands::empty(0, 0, 0);
        s.set_foliage_fade_s(0.0);
        s.set_incremental(true);
        s
    };
    let (mut toggled, mut control) = (incremental(), incremental());
    toggled.rebuild_with(&world.view(), flora.view(), &lib);
    control.rebuild_with(&world.view(), flora.view(), &lib);
    let drawn_before = toggled.stamped().count();
    toggled.set_marks_only(true);
    let ids0: BTreeSet<u64> = flora.view().stands.iter().map(|s| s.id).collect();
    for k in 0..45 {
        tick(&mut flora, &mut world);
        if k == 4 {
            let s = flora.view().stands[3];
            assert!(flora.take_foliage(s.site, s.foliage * 0.9).is_some(), "fixture: a bite");
        }
        toggled.rebuild_with(&world.view(), flora.view(), &lib);
        control.rebuild_with(&world.view(), flora.view(), &lib);
    }
    let ids1: BTreeSet<u64> = flora.view().stands.iter().map(|s| s.id).collect();
    let (gone, born) = (ids0.difference(&ids1).count(), ids1.difference(&ids0).count());
    assert!(gone > 0 && born > 0, "fixture: births ({born}) and deaths ({gone}) while marks-only");
    toggled.set_marks_only(false);
    toggled.rebuild_with(&world.view(), flora.view(), &lib);

    let mut fresh = Stands::empty(0, 0, 0);
    fresh.set_foliage_fade_s(0.0);
    fresh.rebuild_with(&world.view(), flora.view(), &lib);
    assert!(drawn_before > 0 && fresh.stamped().count() > 0, "fixture: stands drawn");
    let picture = |s: &Stands| -> BTreeMap<(u32, u32, u32), (std::mem::Discriminant<Part>, bool, Option<[u32; 9]>)> {
        s.cells()
            .filter_map(|(x, y, z)| {
                let p = s.at(i64::from(x), i64::from(y), z);
                let heart = matches!(p, Part::Crown { heart: true, .. });
                let paint = s.style(p).map(|st| {
                    let c = [st.wood, st.crown, st.heart].concat();
                    std::array::from_fn(|i| c[i].to_bits())
                });
                (p != Part::None).then_some(((x, y, z), (std::mem::discriminant(&p), heart, paint)))
            })
            .collect()
    };
    let want = picture(&fresh);
    for (name, s) in [("control (never marks-only)", &control), ("after marks-only", &toggled)] {
        let got = picture(s);
        let first = want.keys().chain(got.keys()).find(|c| want.get(c) != got.get(c));
        assert!(first.is_none(), "{name}: differs from a fresh full rebuild first at {first:?}: {:?} vs {:?}", got.get(first.unwrap()), want.get(first.unwrap()));
    }
}

/// **Descriptions compose across skipped fills** (`StandChanges::then`, what a refilled waiting
/// snapshot carries), checked on hand-made lists against the law: chains of one to five edits
/// (deaths, births, re-reads in place, a new stand at a dead one's index, stocks moved with no
/// edit), each step's description first checked lawful on its own, then the chain composed
/// left to right must bring the first list to the last, with the identities removed and
/// inserted the two ends' differences (a stand born and gone inside the chain in neither).
#[test]
fn composed_descriptions_bring_the_first_list_to_the_last_through_births_deaths_and_swaps() {
    let (_, flora) = busy(20);
    let template = flora.view().stands[0];
    let stand = |id: u64, value: f64| Stand { id, foliage: value, ..template };
    let mut rng = Rng(77);
    let mut next_id = 1000u64;
    let (mut born_and_gone, mut swapped, mut checked) = (0, 0, 0);
    for chain in 0..400 {
        let n0 = rng.below(10) as usize;
        let first: Vec<Stand> = (0..n0).map(|i| stand(i as u64 + 1, 1.0)).collect();
        let mut list = first.clone();
        let mut composed: Option<StandChanges> = None;
        let mut every_id = BTreeSet::new();
        for step in 0..=rng.below(5) {
            let label = format!("chain {chain}, step {step}");
            let n = list.len();
            let old = list.clone();
            let (splices, listed): (Option<Splices>, Vec<u32>) = match rng.below(5) {
                // Deaths.
                0 if n > 0 => {
                    let gone: Vec<usize> = (0..n).filter(|_| rng.chance(30)).collect();
                    for &i in gone.iter().rev() {
                        list.remove(i);
                    }
                    (Some(Splices::removing(n, &gone)), Vec::new())
                }
                // Births.
                1 => {
                    let k = 1 + rng.below(3) as usize;
                    let mut at: Vec<usize> = Vec::new();
                    for _ in 0..k {
                        let p = rng.below(list.len() as u64 + 1) as usize;
                        list.insert(p, stand(next_id, 1.0));
                        next_id += 1;
                        for a in &mut at {
                            if *a >= p {
                                *a += 1;
                            }
                        }
                        at.push(p);
                    }
                    at.sort_unstable();
                    (Some(Splices::inserting(list.len(), &at)), at.iter().map(|&p| p as u32).collect())
                }
                // A run re-read in place: grown, or a new stand where one died.
                2 | 3 if n > 0 => {
                    let a = rng.below(n as u64) as usize;
                    let b = (a + 1 + rng.below(2) as usize).min(n);
                    for e in &mut list[a..b] {
                        if rng.chance(50) {
                            *e = stand(next_id, 1.0);
                            next_id += 1;
                        } else {
                            e.foliage += 1.0;
                        }
                    }
                    (Some(Splices::rereading(n, [a..b])), (a as u32..b as u32).collect())
                }
                // A consumer's take: stocks moved, no edit.
                _ => {
                    let touched: Vec<u32> = (0..n as u32).filter(|_| rng.chance(25)).collect();
                    for &i in &touched {
                        list[i as usize].foliage += 0.5;
                    }
                    (None, touched)
                }
            };
            let ids = |l: &[Stand]| l.iter().map(|s| s.id).collect::<BTreeSet<u64>>();
            let (a, b) = (ids(&old), ids(&list));
            every_id.extend(b.iter().copied());
            let mut stands = listed;
            stands.sort_unstable();
            stands.dedup();
            let c = StandChanges {
                splices,
                old_len: n as u32,
                new_len: list.len() as u32,
                stands,
                removed: a.difference(&b).copied().collect(),
                inserted: b.difference(&a).copied().collect(),
                ..StandChanges::default()
            };
            let as_seen = |l: &[Stand]| Seen { stands: l.to_vec(), ground: BTreeMap::new(), faces: Vec::new() };
            law(&as_seen(&old), &c, &as_seen(&list)).unwrap_or_else(|e| panic!("{label}: fixture step not lawful: {e}"));
            composed = Some(match composed {
                None => c,
                Some(acc) => acc.then(&c),
            });
            let c = composed.as_ref().unwrap();
            law(&as_seen(&first), c, &as_seen(&list)).unwrap_or_else(|e| panic!("{label}: the composed description does not reach the list: {e}\n{c:?}"));
            checked += 1;
            let (a, b) = (ids(&first), ids(&list));
            born_and_gone += usize::from(every_id.iter().any(|id| !a.contains(id) && !b.contains(id)));
            swapped += usize::from(first.iter().zip(&list).any(|(x, y)| !b.contains(&x.id) && !a.contains(&y.id)));
        }
    }
    assert!(checked > 400 && born_and_gone > 0 && swapped > 0, "fixture: {checked} compositions, {born_and_gone} with a stand born and gone, {swapped} with a swap at one index");
}
