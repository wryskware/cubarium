//! APP-POST-TESTS: the independent pass's checks of the session post's cuts.
//!
//! - **The pack lane's stale buffer.** The lane now keeps both spent buffers and the loop claims
//!   the one given back last, so the other can sit spare for many versions (every version the
//!   pack ends before the loop's next period) and is claimed only when the pack holds the newer
//!   one. A buffer that old must be brought forward by exactly the changes since its own last
//!   fill: its flora must be the live layer's, and its packet the one a fresh buffer copied
//!   whole packs (the reference by construction: no journal, no reuse), across plant steps,
//!   browsing, water, a dig, Map Editor commands and a world load with both buffers of the old
//!   world spare.
//! - **The listed ground copy** against the copy it replaced (main a3b7a8240's
//!   `copy_ground_sites`, kept here verbatim) at run boundaries (1023, 1024, 1025, 2048, 2049
//!   listed sites), at either end of the layers, with one layer empty, with repeats and
//!   unsorted lists, with unlisted stale entries that must stay as they are, on 1, 2 and 8
//!   threads.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::hosted::PackLane;
use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

use super::super::super::{copy_ground, copy_ground_sites};

// ---------------------------------------------------------------------------------------------
// The lane's stale buffer.

/// The stepped world: the busy plot (a spread plant step every 40 ticks over 20 slices: births,
/// deaths, vines), two browsers grazing (their takes and deposits listed), water poured now and
/// then, a dig, and Map Editor commands: a plant cleared and planted again the next version (a
/// change made and undone, which the stale buffer must not keep), and a cell walled.
struct Sim {
    world: World,
    flora: Flora,
    fauna: Fauna,
    threads: usize,
    k: i64,
}

impl Sim {
    fn new(threads: usize, warm: u32) -> Sim {
        let (world, flora) = busy_at(20, 0.25);
        let mut fauna = Fauna::new(FaunaConfig::default());
        for x in [3, 21] {
            assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder { x, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
        }
        let mut s = Sim { world, flora, fauna, threads, k: 0 };
        for _ in 0..warm {
            s.step();
        }
        s
    }

    fn step(&mut self) {
        self.k += 1;
        let k = self.k;
        if k % 7 == 3 {
            self.world.apply(WorldCommand::AddWater { x: (k * 5) % 40, y: 3, z: (k % 12) as u32, volume_m3: 0.003 });
        }
        if k == 25 {
            self.world.apply(WorldCommand::SetMaterial { x: 30, y: 2, z: 5, material: Material::Air });
        }
        if k % 37 == 11 {
            let _ = self.flora.apply(&self.world, Command::Clear { x: 9, z: 4 });
        }
        if k % 37 == 12 {
            let wood = self.flora.config().species(Species::Springturf).wood_max;
            let _ = self.flora.apply(&self.world, Command::Seed { x: 9, z: 4, species: Species::Springturf, wood });
        }
        if k == 70 {
            self.world.apply(WorldCommand::SetMaterial { x: 12, y: 3, z: 9, material: Material::Rock });
        }
        self.world.step();
        self.flora.step_clocked(&mut self.world, self.threads);
        self.fauna.step_with(&self.world, &mut self.flora, self.threads);
    }
}

/// A packet's `Debug` text less its timings, each flora stamp (a process-wide counter shared by
/// both copiers) renumbered by its first appearance on its own side.
fn text(mut p: crate::sink::gpu::voxel::encode::Encoded, stamps: &mut Vec<u64>) -> String {
    p.laps = Default::default();
    p.mark_laps = Default::default();
    let raw = format!("{p:?}");
    let key = "FloraStamp(";
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(i) = rest.find(key) {
        let (head, tail) = rest.split_at(i + key.len());
        out.push_str(head);
        let n = tail.bytes().take_while(u8::is_ascii_digit).count();
        let v: u64 = tail[..n].parse().expect("a stamp");
        let rank = stamps.iter().position(|&s| s == v).unwrap_or_else(|| {
            stamps.push(v);
            stamps.len() - 1
        });
        out.push_str(&rank.to_string());
        rest = &tail[n..];
    }
    out.push_str(rest);
    out
}

fn first_difference(a: &str, b: &str) -> Option<usize> {
    (a != b).then(|| a.bytes().zip(b.bytes()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len())))
}

/// What the pack thread does in one loop period (a period: one sim step, then the loop's claim
/// and post, as [`crate::sink::gpu::voxel::hosted`]'s hook and pack thread):
/// - `F` fast: it ends what it holds and packs any waiting version before the claim, and packs
///   and ends the new post at once (both buffers come back before the next claim: the newer is
///   claimed, the older stays spare);
/// - `S` slow: as `F`, but it keeps holding the new post;
/// - `H` busy: it neither ends what it holds nor takes the post (the loop claims the other
///   buffer; the next period finds the slot taken and the world owed);
/// - `R` retry: it takes the waiting post while still holding its last (the light-retry wait:
///   the held buffer goes back without being ended).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pack {
    F,
    S,
    H,
    R,
}

/// Both sides of one world: the lane (copier, producer and encoder fed through the lane's
/// buffers) and the reference (a fresh buffer filled whole each post, encoded at once).
struct Sides {
    copier: SnapshotCopier,
    feed: FieldFeed,
    enc: Encoder,
    stamps: Vec<u64>,
    fresh_copier: SnapshotCopier,
    fresh_feed: FieldFeed,
    fresh_enc: Encoder,
    fresh_stamps: Vec<u64>,
}

impl Sides {
    fn new(world: &World) -> Sides {
        let cfg = encoder_config(world);
        let lib = models(world);
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
        let mut enc = Encoder::new(&cfg, lib.clone()).unwrap();
        let mut fresh_enc = Encoder::new(&cfg, lib).unwrap();
        enc.set_pool(Some(pool.clone()));
        fresh_enc.set_pool(Some(pool));
        Sides {
            copier: SnapshotCopier::new(0),
            feed: producer(),
            enc,
            stamps: Vec::new(),
            fresh_copier: SnapshotCopier::new(0),
            fresh_feed: producer(),
            fresh_enc,
            fresh_stamps: Vec::new(),
        }
    }

    /// A world load as the hook's install does it: the lane side keeps its copier and
    /// producer and resets them (`installed`, `whole_lists`); the encoders start afresh; the
    /// reference side is all new.
    fn load(self, world: &World) -> Sides {
        let Sides { mut copier, mut feed, .. } = self;
        copier.reset();
        feed.reset();
        Sides { copier, feed, ..Sides::new(world) }
    }
}

/// The driver: the lane, the buffer the pack holds, and the reference packets still to be
/// matched (in post order).
struct Driver {
    lane: PackLane<Box<PackSnapshot>>,
    held: Option<Box<PackSnapshot>>,
    waiting: bool,
    want: std::collections::VecDeque<(String, f64, String)>,
    /// Each buffer (by address) and the version it last held.
    filled: Vec<(usize, u64)>,
    generation: u64,
    version: u64,
    /// (age in versions of a reused buffer, copied by the change list) per reuse.
    reuses: Vec<(u64, bool)>,
    packed: usize,
}

impl Driver {
    fn new() -> Driver {
        Driver { lane: PackLane::default(), held: None, waiting: false, want: Default::default(), filled: Vec::new(), generation: 1, version: 0, reuses: Vec::new(), packed: 0 }
    }

    /// The pack takes the waiting post (replacing what it holds, which goes back) and packs it;
    /// its packet must be the reference's for that version.
    fn take(&mut self, sides: &mut Sides) {
        assert!(self.waiting && self.lane.wait(&mut self.held, Some(std::time::Duration::ZERO)));
        self.waiting = false;
        let snap = self.held.as_mut().expect("the post");
        let (want, now, label) = self.want.pop_front().expect("a reference for every post");
        let got = text(sides.enc.encode_snapshot(snap, now), &mut sides.stamps);
        if let Some(at) = first_difference(&got, &want) {
            let from = at.saturating_sub(200);
            panic!("{label}: the lane's packet differs from a fresh whole copy's at byte {at}:\n lane: {}\nfresh: {}", &got[from..(at + 200).min(got.len())], &want[from..(at + 200).min(want.len())]);
        }
        self.packed += 1;
    }

    fn end(&mut self) {
        if let Some(mut s) = self.held.take() {
            s.release_scene();
            self.lane.done(s);
        }
    }

    fn period(&mut self, sim: &Sim, sides: &mut Sides, pack: Pack, label: &str) {
        if matches!(pack, Pack::F | Pack::S) {
            self.end();
            if self.waiting {
                self.take(sides);
                self.end();
            }
        }
        if pack == Pack::R && self.waiting {
            self.take(sides);
        }
        // The loop's period, as the hook's post.
        if let Some(spare) = self.lane.claim() {
            self.version += 1;
            let mut snap = spare.unwrap_or_default();
            let addr = &*snap as *const PackSnapshot as usize;
            let last = self.filled.iter().position(|f| f.0 == addr);
            if snap.generation != self.generation {
                snap.drop_feed();
            }
            let view = sim.world.view();
            sides.copier.fill_live_scene(&view, &sim.flora, &sim.fauna, &mut sides.feed, &mut snap);
            snap.generation = self.generation;
            if let Some(i) = last {
                let listed = snap.copy_parts().iter().any(|p| p.0 == "copy ground listed");
                self.reuses.push((self.version - self.filled[i].1, listed));
                self.filled[i].1 = self.version;
            } else {
                self.filled.push((addr, self.version));
            }
            // The buffer's flora is the live layer's, whatever version it last held.
            {
                let (_, f, _) = snap.scene_views();
                let live = sim.flora.view();
                let age = last.map_or(0, |_| self.reuses.last().unwrap().0);
                assert!(f.ground == live.ground, "{label}: a buffer {age} versions old holds other ground than the live layer");
                assert!(f.stands == live.stands, "{label}: a buffer {age} versions old holds other stands than the live layer");
            }
            assert!(self.lane.post(snap));
            self.waiting = true;
            let mut fresh = Box::<PackSnapshot>::default();
            sides.fresh_copier.fill_live_scene(&view, &sim.flora, &sim.fauna, &mut sides.fresh_feed, &mut fresh);
            fresh.generation = self.generation;
            let now = sim.k as f64 * 0.05;
            let want = text(sides.fresh_enc.encode_snapshot(&mut fresh, now), &mut sides.fresh_stamps);
            self.want.push_back((want, now, format!("{label} version {}", self.version)));
        }
        match pack {
            Pack::F => {
                self.take(sides);
                self.end();
            }
            Pack::S if self.waiting => self.take(sides),
            _ => {}
        }
        assert!(self.filled.len() <= 2, "{label}: {} buffers made", self.filled.len());
    }
}

/// The schedule: two buffers made, then the older left spare for 0 to 60 versions before it is
/// claimed (short gaps often, so some fall between two log restarts and come forward by the
/// change list), light retries, and owed periods.
fn schedule() -> Vec<Pack> {
    use Pack::*;
    let mut p = vec![S, F];
    for gap in [0usize, 1, 3, 9, 2, 4, 30, 2, 5, 3, 60, 2, 4, 7, 2, 3] {
        p.extend(std::iter::repeat_n(F, gap));
        p.extend([S, H]);
    }
    p.extend([F, S, R, R, F, S, H, H, F, F, S, H, R, F, S, H]);
    p
}

/// **A buffer left spare for many versions is brought forward exactly**: through the lane's
/// reuse rule, every buffer claimed (one 0 to 60 versions old) holds the live flora after its
/// fill, and every packet equals the one a fresh whole copy packs, at 1, 2 and 8 sim threads.
/// Then a world load with both buffers of the old world spare: the old world's records are
/// dropped and the new world's buffers are again the live layer's, packet for packet.
#[test]
fn a_buffer_left_spare_for_many_versions_is_brought_forward_exactly() {
    for threads in [1usize, 2, 8] {
        let mut sim = Sim::new(threads, 0);
        let mut sides = Sides::new(&sim.world);
        let mut d = Driver::new();
        let plan = schedule();
        for (i, &pack) in plan.iter().enumerate() {
            sim.step();
            d.period(&sim, &mut sides, pack, &format!("threads {threads} period {i} ({pack:?}, tick {})", sim.k));
        }
        let old_ages: Vec<u64> = d.reuses.iter().map(|r| r.0).collect();
        assert!(old_ages.iter().any(|&a| a >= 60), "fixture: a buffer sat spare 60 versions ({old_ages:?})");
        assert!(old_ages.iter().filter(|&&a| (2..20).contains(&a)).count() >= 3, "fixture: buffers a few versions old ({old_ages:?})");
        if crate::sink::gpu::pack_timer::enabled() {
            let listed = d.reuses.iter().filter(|r| r.0 >= 2 && r.1).count();
            assert!(listed >= 3, "fixture: stale buffers came forward by the change list ({listed}: {:?})", d.reuses);
        }
        eprintln!("threads {threads}: {} versions, {} packed, stale reuses (age, listed) {:?}", d.version, d.packed, d.reuses.iter().filter(|r| r.0 >= 2).collect::<Vec<_>>());

        // A load while the old world's buffers are both spare (the pack ended what it held; a
        // post of the old world still waiting is refused as stale by its generation).
        d.end();
        assert!(d.waiting, "fixture: an old-world post waits at the load");
        assert!(d.lane.wait(&mut d.held, Some(std::time::Duration::ZERO)));
        d.waiting = false;
        d.want.pop_front();
        d.end();
        assert!(d.want.is_empty(), "every old-world post was matched or refused");
        let mut loaded = Sim::new(threads, 13);
        loaded.world.apply(WorldCommand::SetMaterial { x: 5, y: 2, z: 3, material: Material::Air });
        let mut sides = sides.load(&loaded.world);
        d.generation += 1;
        let before = d.version;
        for (i, &pack) in [Pack::S, Pack::H, Pack::F, Pack::F, Pack::S, Pack::H, Pack::F].iter().cycle().take(21).enumerate() {
            loaded.step();
            d.period(&loaded, &mut sides, pack, &format!("threads {threads} after the load, period {i} ({pack:?})"));
        }
        assert!(d.version - before > 12 && d.filled.len() == 2, "fixture: the old world's buffers were reused after the load");
        d.lane.quit();
    }
}

// ---------------------------------------------------------------------------------------------
// The listed ground copy.

/// Main a3b7a8240's `copy_ground_sites`, verbatim but for its count: the reference.
fn main_copy(out: &mut Vec<Ground>, flora: FloraView<'_>, touched: Option<&cubarium_voxel_flora::TouchedSince<'_>>) {
    if let Some(t) = touched.filter(|t| !t.ground_all) {
        for &site in t.ground {
            match (out.binary_search_by_key(&site, |g| g.site), flora.ground_at(site)) {
                (Ok(i), Some(g)) => copy_ground(&mut out[i], g),
                (Err(i), Some(g)) => out.insert(i, g.clone()),
                (Ok(i), None) => {
                    out.remove(i);
                }
                (Err(_), None) => {}
            }
        }
        return;
    }
    out.truncate(flora.ground.len());
    let kept = out.len();
    for (g, src) in out.iter_mut().zip(flora.ground) {
        copy_ground(g, src);
    }
    out.extend_from_slice(&flora.ground[kept..]);
}

/// Site `i` of an ordered family: `Site` orders by `x`, then `y`, then `z`, so ascending `i`
/// is ascending site.
fn site(i: u32) -> Site {
    Site { x: i / 200, y: i / 50 % 4, z: i % 50 }
}

fn ground(i: u32, v: f64) -> Ground {
    let mut g = Ground::new(site(i), v);
    g.litter = v + 1.0;
    g.film = v * 0.25;
    g.seeds = (0..(i % 3) as u64).map(|k| cubarium_voxel_flora::SeedCohort { species: Species::Springturf, organic: v + k as f64, mineral: 0.2, bin_start_tick: k }).collect();
    g
}

fn layer(mut v: Vec<Ground>) -> Vec<Ground> {
    v.sort_by_key(|g| g.site);
    v
}

/// The spare saw both sites. The previous post lost the first, then the first
/// returned and the second left. The two runs must insert and remove at the
/// same index in the shared keys, but only remove from the spare.
#[test]
fn a_returning_site_and_a_departure_share_a_key_slot_across_ground_runs() {
    let flora = Flora::new(FloraConfig::default());
    let split = super::super::super::GROUND_RUN as u32;
    let mut spare: Vec<_> = (0..=split).map(|i| ground(i, 1.0)).collect();
    let mut keys: Vec<_> = (0..=split).filter(|&i| i != split - 1).map(site).collect();
    let live: Vec<_> = (0..split).map(|i| ground(i, 2.0)).collect();
    let listed: Vec<_> = (0..=split).map(site).collect();
    let touched = cubarium_voxel_flora::TouchedSince {
        stands: std::borrow::Cow::Borrowed(&[]), ground: &listed, faces: &[], splices: None,
        ground_all: false, sight_stands: std::borrow::Cow::Borrowed(&[]), sight_ground: &[], sight_splices: None,
    };
    let view = FloraView { ground: &live, ..flora.view() };
    copy_ground_sites(&mut spare, view, Some(&touched), Some(&mut keys));
    assert_eq!(spare, live);
    assert!(keys.iter().copied().eq((0..split).map(site)));
}

/// One case: the copy before (`was`), the live layer, the list; `promise`: the copy differs
/// from the live layer only on listed sites, so the result must also be the live layer.
struct Case {
    name: String,
    was: Vec<Ground>,
    live: Vec<Ground>,
    listed: Vec<Site>,
    promise: bool,
}

fn cases() -> Vec<Case> {
    let mut v = Vec::new();
    let e = |a: u32, b: u32, val: f64| (a..b).map(|i| ground(i, val + f64::from(i))).collect::<Vec<_>>();
    // Nothing listed: unlisted stale entries stay as they are.
    v.push(Case { name: "empty list".into(), was: e(10, 40, 0.0), live: e(10, 40, 0.5), listed: vec![], promise: false });
    // One site: past the low end, past the high end, the last entry leaving, the only entry.
    v.push(Case { name: "one arrival below the first".into(), was: e(10, 20, 0.0), live: layer([e(3, 4, 0.0), e(10, 20, 0.0)].concat()), listed: vec![site(3)], promise: true });
    v.push(Case { name: "one arrival past the last".into(), was: e(10, 20, 0.0), live: e(10, 21, 0.0), listed: vec![site(20)], promise: true });
    v.push(Case { name: "the last leaves".into(), was: e(10, 20, 0.0), live: e(10, 19, 0.0), listed: vec![site(19)], promise: true });
    v.push(Case { name: "the only entry changes".into(), was: e(7, 8, 0.0), live: e(7, 8, 3.0), listed: vec![site(7)], promise: true });
    v.push(Case { name: "a site listed with nothing on either side".into(), was: e(10, 20, 0.0), live: e(10, 20, 0.0), listed: vec![site(30), site(2)], promise: true });
    for n in [1023u32, 1024, 1025, 2048, 2049] {
        // Every entry arrives into an empty copy, the list backwards with repeats.
        let mut listed: Vec<Site> = (0..n).rev().map(site).collect();
        listed.extend((0..n).step_by(5).map(site));
        v.push(Case { name: format!("{n} arrivals into an empty copy"), was: vec![], live: e(0, n, 0.0), listed: listed.clone(), promise: true });
        // Every entry leaves.
        v.push(Case { name: format!("{n} departures to an empty layer"), was: e(0, n, 0.0), live: vec![], listed, promise: true });
        // Arrivals bunched at one index across a run's boundary: the copy holds only entries
        // below and above the whole list.
        let mut was = e(0, 1, 0.0);
        was.extend(e(n + 1, n + 3, 0.0));
        let mut live = was.clone();
        live.extend(e(1, n + 1, 0.0));
        let listed: Vec<Site> = (1..=n).map(site).collect();
        v.push(Case { name: format!("{n} arrivals at one index"), was: layer(was), live: layer(live), listed, promise: true });
        // Interleaved: changed, arrived, left, untouched-but-listed, and an unlisted stale
        // entry every 97 sites (which the copy must keep as it was), list order shuffled.
        let (mut was, mut live, mut listed) = (Vec::new(), Vec::new(), Vec::new());
        let mut rng = 0x5eed_u64 ^ u64::from(n);
        let mut r = || {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (rng >> 33) as u32
        };
        for i in 0..(n * 2) {
            match i % 5 {
                0 => { was.push(ground(i, 1.0)); live.push(ground(i, 2.0)); listed.push(site(i)); }
                1 => { live.push(ground(i, 1.0)); listed.push(site(i)); }
                2 => { was.push(ground(i, 1.0)); listed.push(site(i)); }
                3 => { was.push(ground(i, 1.0)); live.push(ground(i, 1.0)); if i % 3 == 0 { listed.push(site(i)); } }
                _ => {
                    if i % 97 == 4 { was.push(ground(i, 7.0)); live.push(ground(i, 8.0)); }
                }
            }
        }
        for k in (1..listed.len()).rev() {
            let j = r() as usize % (k + 1);
            listed.swap(k, j);
        }
        listed.extend_from_within(..listed.len() / 7);
        v.push(Case { name: format!("{n}-ish interleaved, stale unlisted"), was: layer(was), live: layer(live), listed, promise: false });
    }
    v
}

/// **The listed ground copy leaves what the old copy left**, at the boundaries of its parallel
/// runs, with either layer empty, at either end, with repeats and lists in any order, and with
/// unlisted stale entries untouched, on 1, 2 and 8 threads; where the list keeps its promise,
/// that is the live layer itself. A spread step's `ground_all` still copies the layer whole.
#[test]
fn the_listed_ground_copy_matches_mains_copy_at_run_boundaries_and_any_thread_count() {
    let (_world, flora) = busy_at(20, 0.25);
    let base = flora.view();
    let pools: Vec<rayon::ThreadPool> = [1, 2, 8].iter().map(|&n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap()).collect();
    for case in cases() {
        let view = FloraView { ground: &case.live, ..base };
        for ground_all in [false, true] {
            let touched = cubarium_voxel_flora::TouchedSince { stands: std::borrow::Cow::Borrowed(&[]), ground: &case.listed, faces: &[], splices: None, ground_all, sight_stands: std::borrow::Cow::Borrowed(&[]), sight_ground: &[], sight_splices: None };
            let mut want = case.was.clone();
            main_copy(&mut want, view, Some(&touched));
            if case.promise || ground_all {
                assert!(want == case.live, "{}: fixture: the reference lands on the live layer", case.name);
            } else {
                assert!(want != case.live, "{}: fixture: an unlisted stale entry is kept", case.name);
            }
            for (pool, n) in pools.iter().zip([1, 2, 8]) {
                let mut got = case.was.clone();
                let mut keys = got.iter().map(|g| g.site).collect();
                pool.install(|| copy_ground_sites(&mut got, view, Some(&touched), Some(&mut keys)));
                assert!(keys.iter().copied().eq(case.live.iter().map(|g| g.site)));
                if got != want {
                    let at = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
                    panic!("{} (ground_all {ground_all}, {n} threads): differs from main's copy at entry {at} of {} (want {}): got {:?}, want {:?}",
                        case.name, got.len(), want.len(), got.get(at).map(|g| g.site), want.get(at).map(|g| g.site));
                }
            }
        }
    }
}
