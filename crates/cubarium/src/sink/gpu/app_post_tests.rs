//! APP-POST: the session post's two cuts held against what they replaced.
//!
//! - The listed ground copy ([`copy_ground_sites`]) now reads each listed site once, in site
//!   order, in parallel runs; the reference is the copy it replaced (every listed entry by
//!   binary search, in the list's order, repeats and all), and both must leave the live layer.
//! - The pack lane now keeps both spent buffers ([`PackLane::done`]); a post through the lane's
//!   buffers must pack, byte for byte, what a post into a fresh buffer (a whole copy, the
//!   reference by construction) packs, over a stepped world with plants growing and spreading,
//!   an animal moving, water moving and a terrain edit, at 1, 2 and 8 threads.
//! - The sim's saved bytes are the same with the posts as without them.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::hosted::PackLane;
use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores};

use super::super::super::{GroundCopied, copy_ground_sites};

/// A small fixed-seed generator (splitmix64): every failure replays from its seed.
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
}

/// The listed copy before APP-POST, kept here as the reference: each listed site in the list's
/// order (repeats included), found by binary search in both layers.
fn reference_copy(out: &mut Vec<Ground>, live: &[Ground], listed: &[Site]) {
    for &site in listed {
        match (out.binary_search_by_key(&site, |g| g.site), live.binary_search_by_key(&site, |g| g.site)) {
            (Ok(i), Ok(j)) => out[i] = live[j].clone(),
            (Err(i), Ok(j)) => out.insert(i, live[j].clone()),
            (Ok(i), Err(_)) => {
                out.remove(i);
            }
            (Err(_), Err(_)) => {}
        }
    }
}

fn entry(site: Site, v: f64, seeds: usize) -> Ground {
    let mut g = Ground::new(site, v);
    g.litter = v * 2.0;
    g.film = v * 0.5;
    g.seeds = (0..seeds as u64)
        .map(|k| cubarium_voxel_flora::SeedCohort { species: Species::Springturf, organic: v + k as f64, mineral: 0.1, bin_start_tick: k })
        .collect();
    g
}

/// **The listed ground copy leaves the copy equal to the live layer, as the old copy did**,
/// for random layers and lists: entries changed, arrived and departed (some beside each other,
/// at one index, at either end), sites listed more than once and listed with nothing on them,
/// and lists long enough to split into several parallel runs. The copy before the list is the
/// live layer of an earlier moment: it differs from the live layer only on listed sites (the
/// change list's promise); the result must be the live layer itself and the reference's.
#[test]
fn the_listed_ground_copy_lands_on_the_live_layer_as_the_old_copy_did() {
    let (world, flora) = busy_at(20, 0.25);
    let base = flora.view();
    let _ = &world;
    let mut rng = Rng(7);
    let mut shifted = 0;
    for case in 0..60u64 {
        // Up to ~6000 candidate sites; each case keeps a random subset in each layer.
        let span = [12u64, 300, 6000][(case % 3) as usize];
        let site = |i: u64| Site { x: (i % 97) as u32, y: (i / 97 % 5) as u32, z: (i / 485) as u32 };
        let mut earlier = Vec::new();
        let mut live = Vec::new();
        let mut listed = Vec::new();
        for i in 0..span {
            let s = site(i);
            let was = rng.below(100) < 70;
            // Most entries stay; some change, arrive or leave (and are then listed).
            let (now, changed) = match rng.below(100) {
                0..=79 => (was, false),
                80..=89 => (was, was),
                90..=94 => (true, !was),
                _ => (false, was),
            };
            if was {
                earlier.push(entry(s, i as f64, (i % 3) as usize));
            }
            if now {
                live.push(entry(s, if changed { i as f64 + 0.5 } else { i as f64 }, ((i + u64::from(changed)) % 3) as usize));
            }
            if changed || (now != was) {
                listed.push(s);
                if rng.below(4) == 0 {
                    listed.push(s);
                }
            } else if rng.below(50) == 0 {
                // Listed though nothing moved (a take that put it back), or nothing there.
                listed.push(s);
            }
        }
        // The list holds sites in the order they moved, not in site order.
        for k in (1..listed.len()).rev() {
            listed.swap(k, rng.below(k as u64 + 1) as usize);
        }
        let mut sorted = earlier.clone();
        sorted.sort_by_key(|g| g.site);
        live.sort_by_key(|g| g.site);
        let mut want = sorted.clone();
        reference_copy(&mut want, &live, &listed);
        assert!(want == live, "case {case}: the fixture breaks the list's promise");
        let touched = cubarium_voxel_flora::TouchedSince {
            stands: std::borrow::Cow::Borrowed(&[]),
            ground: &listed,
            faces: &[],
            splices: None,
            ground_all: false,
            sight_stands: std::borrow::Cow::Borrowed(&[]),
            sight_ground: &[],
            sight_splices: None,
        };
        let view = FloraView { ground: &live, ..base };
        let mut got = sorted;
        let mut keys = got.iter().map(|g| g.site).collect();
        let GroundCopied { shifts, .. } = copy_ground_sites(&mut got, view, Some(&touched), Some(&mut keys));
        assert!(keys.iter().copied().eq(live.iter().map(|g| g.site)));
        shifted += shifts;
        assert!(got == want, "case {case} ({span} sites, {} listed): the copy differs from the old copy's", listed.len());
    }
    assert!(shifted > 50, "fixture: arrivals and departures were copied ({shifted})");
}

#[test]
fn listed_ground_index_tracks_the_live_layer_across_alternating_buffers() {
    let flora = Flora::new(FloraConfig::default());
    let site = |x| Site { x, y: 1, z: 0 };
    let layer = |xs: &[u32], v| xs.iter().map(|&x| entry(site(x), v, 2)).collect::<Vec<_>>();
    let mut keys = Vec::new();
    let mut fill = |out: &mut Vec<Ground>, live: &[Ground], listed: Option<&[u32]>| {
        let sites = listed.unwrap_or_default().iter().copied().map(site).collect::<Vec<_>>();
        let touched = listed.map(|_| cubarium_voxel_flora::TouchedSince {
            stands: std::borrow::Cow::Borrowed(&[]), ground: &sites, faces: &[], splices: None,
            ground_all: false, sight_stands: std::borrow::Cow::Borrowed(&[]), sight_ground: &[], sight_splices: None,
        });
        let view = FloraView { ground: live, ..flora.view() };
        let stats = copy_ground_sites(out, view, touched.as_ref(), Some(&mut keys));
        assert_eq!(out.as_slice(), live);
        assert!(keys.iter().copied().eq(live.iter().map(|g| g.site)));
        stats
    };
    let mut old = Vec::new();
    fill(&mut old, &layer(&[2, 4], 1.0), None);
    let mut recent = old.clone();
    fill(&mut recent, &layer(&[1, 2, 4], 2.0), Some(&[4, 1, 2]));
    // The older buffer never saw 1. Its absence still has to remove the key.
    let stats = fill(&mut old, &layer(&[2, 4], 3.0), Some(&[1, 2, 4, 1]));
    assert_eq!(stats.shifts, 0);
    let stats = fill(&mut recent, &layer(&[2, 4], 4.0), Some(&[1, 2, 4]));
    assert_eq!(stats.shifts, 1);
    assert_eq!(stats.hits, 2);
    // An invalid cursor replaces even a same-length index. The next sparse
    // copy should find every listed record directly despite unsorted repeats.
    fill(&mut old, &layer(&[3, 7], 5.0), None);
    let stats = fill(&mut old, &layer(&[3, 7], 6.0), Some(&[7, 3, 7]));
    assert_eq!((stats.hits, stats.copied, stats.listed), (2, 2, 3));
}

/// A packet's full `Debug` text, less its timings (`laps`, `mark_laps`: measurement only),
/// with each flora stamp (a process-wide identity: two copiers in one process draw from one
/// counter) renumbered by its first appearance on its side (`stamps`).
fn text(mut p: crate::sink::gpu::voxel::encode::Encoded, stamps: &mut Vec<u64>) -> String {
    p.laps = Default::default();
    p.mark_laps = Default::default();
    let raw = format!("{p:?}");
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.as_str();
    while let Some(i) = rest.find("FloraStamp(") {
        let (head, tail) = rest.split_at(i + "FloraStamp(".len());
        out.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let n: u64 = tail[..digits].parse().expect("a stamp's number");
        let rank = stamps.iter().position(|&s| s == n).unwrap_or_else(|| {
            stamps.push(n);
            stamps.len() - 1
        });
        out.push_str(&rank.to_string());
        rest = &tail[digits..];
    }
    out.push_str(rest);
    out
}

/// Two packets' `Debug` texts the same, or a failure showing where they part.
fn same(got: &str, want: &str, label: &str) {
    if got == want {
        return;
    }
    let at = got.bytes().zip(want.bytes()).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
    let from = got[..at].rfind(" }, ").map_or(at.saturating_sub(300), |i| i.max(at.saturating_sub(300)));
    let field = got[..at].rfind(": ").and_then(|i| got[..i].rfind([' ', '{'])).map_or("", |i| &got[i..at.min(i + 40)]);
    panic!("{label}: the lane's packet differs at byte {at} (near {field:?}):\n lane: {}\nfresh: {}", &got[from..(at + 200).min(got.len())], &want[from..(at + 200).min(want.len())]);
}

/// One stepped world for the end-to-end checks: the busy plot (spread plant steps with births
/// and deaths, vines), a browser walking, water poured now and then, a dig at tick 30.
struct Stepped {
    world: World,
    flora: Flora,
    fauna: Fauna,
    threads: usize,
    k: u32,
}

impl Stepped {
    fn new(threads: usize) -> Stepped {
        let (world, flora) = busy_at(20, 0.25);
        let mut fauna = Fauna::new(FaunaConfig::default());
        for x in [3, 20] {
            assert!(fauna.apply(&world, AnimalCommand::IntroduceFounder {
                x, z: 1, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0,
            }));
        }
        Stepped { world, flora, fauna, threads, k: 0 }
    }

    fn step(&mut self) {
        self.k += 1;
        let k = i64::from(self.k);
        if k % 9 == 4 {
            self.world.apply(WorldCommand::AddWater { x: k % 40, y: 3, z: (k % 10) as u32, volume_m3: 0.004 });
        }
        if k == 30 {
            self.world.apply(WorldCommand::SetMaterial { x: 30, y: 2, z: 5, material: Material::Air });
        }
        self.world.step();
        self.flora.step_clocked(&mut self.world, self.threads);
        self.fauna.step_with(&self.world, &mut self.flora, self.threads);
    }
}

/// **Posts through the lane's buffers pack what posts into fresh buffers pack, byte for byte**:
/// the same versions, one copier and encoder each. The lane side follows the hosted loop and
/// pack thread: a post only while the slot is free (else the world stays owed), and a pack that
/// sometimes ends before the next period (the case that used to drop a spare buffer and copy
/// the next post whole), sometimes spans two. The fresh side fills a new buffer each time: the
/// whole copy, the reference by construction. Packets compare by their full `Debug` text (every
/// field, floats in round-trip form).
#[test]
fn lane_buffered_posts_pack_byte_equal_to_fresh_whole_posts_at_1_2_and_8_threads() {
    for threads in [1usize, 2, 8] {
        let mut s = Stepped::new(threads);
        let cfg = encoder_config(&s.world);
        let lib = models(&s.world);
        let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap());
        let mut enc_lane = Encoder::new(&cfg, lib.clone()).unwrap();
        let mut enc_fresh = Encoder::new(&cfg, lib.clone()).unwrap();
        for e in [&mut enc_lane, &mut enc_fresh] {
            e.set_pool(Some(pool.clone()));
        }
        let (mut feed_lane, mut feed_fresh) = (producer(), producer());
        let (mut copier_lane, mut copier_fresh) = (SnapshotCopier::new(0), SnapshotCopier::new(0));
        let lane: PackLane<Box<PackSnapshot>> = PackLane::default();
        let mut held: Option<Box<PackSnapshot>> = None;
        let mut posted = false;
        let (mut made, mut owed, mut early, mut listed_ground, mut versions) = (0, 0, 0, 0, 0);
        let mut pending: Vec<String> = Vec::new();
        let (mut stamps_lane, mut stamps_fresh) = (Vec::new(), Vec::new());
        let mut nows: Vec<f64> = Vec::new();
        let mut buffers: Vec<usize> = Vec::new();
        for k in 0..110u32 {
            s.step();
            let now = f64::from(s.k) * 0.05;
            // The pack, before this period: it ends the version it holds on most periods, and on
            // every fifth it also takes the posted one and ends it at once (done before the loop
            // claims again: both buffers come back).
            let ends = k % 3 != 2;
            if ends && let Some(mut snap) = held.take() {
                snap.release_scene();
                lane.done(snap);
            }
            if k % 5 == 0 && posted && held.is_none() {
                assert!(lane.wait(&mut held, Some(std::time::Duration::ZERO)));
                posted = false;
                let mut snap = held.take().unwrap();
                let packet = enc_lane.encode_snapshot(&mut snap, nows.remove(0));
                same(&text(packet, &mut stamps_lane), &pending.remove(0), &format!("threads {threads} post at tick {}", s.k));
                snap.release_scene();
                lane.done(snap);
                early += 1;
            }
            // The loop's period.
            match lane.claim() {
                Some(spare) => {
                    let mut snap = spare.unwrap_or_else(|| {
                        made += 1;
                        Box::default()
                    });
                    let at = &*snap as *const PackSnapshot as usize;
                    if !buffers.contains(&at) {
                        buffers.push(at);
                    }
                    copier_lane.fill_live_scene(&s.world.view(), &s.flora, &s.fauna, &mut feed_lane, &mut snap);
                    if crate::sink::gpu::pack_timer::enabled() {
                        listed_ground += usize::from(snap.copy_parts().iter().any(|p| p.0 == "copy ground listed"));
                    }
                    assert!(lane.post(snap));
                    posted = true;
                    // The reference: a fresh buffer, filled whole, encoded at once.
                    let mut fresh = Box::<PackSnapshot>::default();
                    copier_fresh.fill_live_scene(&s.world.view(), &s.flora, &s.fauna, &mut feed_fresh, &mut fresh);
                    {
                        let (_, a, _) = fresh.scene_views();
                        assert!(a.ground == s.flora.view().ground && a.stands == s.flora.view().stands, "fixture: the fresh copy is the live layer");
                    }
                    // Both encode a version on the frame clock of its post (the pack's clock
                    // is not what is compared here).
                    pending.push(text(enc_fresh.encode_snapshot(&mut fresh, now), &mut stamps_fresh));
                    nows.push(now);
                    versions += 1;
                }
                None => owed += 1,
            }
            // The pack takes the posted version when its hands are free; it may end it only at a
            // later period.
            if held.is_none() && posted {
                assert!(lane.wait(&mut held, Some(std::time::Duration::ZERO)));
                posted = false;
                let snap = held.as_mut().unwrap();
                let packet = enc_lane.encode_snapshot(snap, nows.remove(0));
                same(&text(packet, &mut stamps_lane), &pending.remove(0), &format!("threads {threads} post at tick {}", s.k));
            }
        }
        eprintln!("threads {threads}: {versions} versions, {owed} periods owed, {early} early ends, {made} buffers made, {listed_ground} listed ground copies");
        assert!(made <= 2 && buffers.len() <= 2, "threads {threads}: {made} buffers made ({} seen)", buffers.len());
        assert!(owed > 0 && early > 5 && versions > 50, "fixture: owed periods, early ends and many versions");
        // With the laps on (`CUBARIUM_PACK_LAPS=1`), the lane's copies must follow the list.
        assert!(!crate::sink::gpu::pack_timer::enabled() || listed_ground > versions / 2, "fixture: the lane's copies followed the change list");
        lane.quit();
    }
}

/// **The sim saves the same bytes with the posts as without them**: two copies of the stepped
/// world, one posted every period through the lane (its snapshots holding the sim's shared
/// cover, burrs and animal rows across steps, as the pack thread does), one never posted.
#[test]
fn the_sims_saved_bytes_are_the_same_with_the_posts() {
    let save = |s: &Stepped| {
        (s.world.save(), cubarium_voxel_flora::snapshot::encode(&s.flora), s.fauna.save())
    };
    let mut plain = Stepped::new(2);
    let mut posted = Stepped::new(2);
    let mut feed = producer();
    let mut copier = SnapshotCopier::new(0);
    let lane: PackLane<Box<PackSnapshot>> = PackLane::default();
    let mut held: Option<Box<PackSnapshot>> = None;
    let mut waiting = false;
    for k in 0..80u32 {
        plain.step();
        posted.step();
        // The pack ends what it holds every other period and takes what waits when free.
        if k % 2 == 0 && let Some(mut snap) = held.take() {
            snap.release_scene();
            lane.done(snap);
        }
        if held.is_none() && waiting {
            assert!(lane.wait(&mut held, Some(std::time::Duration::ZERO)));
            waiting = false;
        }
        if let Some(spare) = lane.claim() {
            let mut snap = spare.unwrap_or_default();
            copier.fill_live_scene(&posted.world.view(), &posted.flora, &posted.fauna, &mut feed, &mut snap);
            assert!(lane.post(snap));
            waiting = true;
        }
    }
    assert!(held.is_some() || waiting, "fixture: a snapshot held across the last steps");
    assert!(save(&plain) == save(&posted), "the posts changed what the sim saves");
}
